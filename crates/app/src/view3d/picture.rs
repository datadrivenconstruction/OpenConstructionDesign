// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Save picture" of the 3D view. The view is written as a saved view into a copy of the
//! project and our own program paints that copy off screen, so a large picture neither blocks
//! the window nor shares its graphics memory. Cancel ends that program.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ddc_model::ViewKey;
use ddc_ui::notify::Level;

use crate::editor::Editor;
use crate::jobs::{Progress, CANCELLED};
use crate::shell::EditorApp;
use crate::view3d::shown::Shown;

const STAGES: &[&str] = &["save.stage.snapshot", "render_pro.export_stage", "save.stage.write"];
/// Name of the view in the copy; the project itself never gets it.
const VIEW: &str = "ddc picture export";
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// What the picture is painted with besides the saved view.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shot {
    size: (u32, u32),
    dpi: u32,
    sun: Option<ddc_render::sun::SunAt>,
    sky: Option<ddc_render::SkyPreset>,
    safe: bool,
    /// Another background than the view's, `#rrggbb`.
    bg: Option<String>,
}

/// The command line of the program that paints `file` into `out`, less what `shown` hides.
fn args(file: &Path, shown: Option<&Path>, out: &Path, s: &Shot) -> Vec<std::ffi::OsString> {
    let mut v: Vec<std::ffi::OsString> = vec!["--file".into(), file.into(), "--screenshot".into(), out.into()];
    let mut put = |k: &str, x: String| {
        v.push(k.into());
        v.push(x.into());
    };
    put("--view", format!("3d:{VIEW}"));
    put("--size", format!("{}x{}", s.size.0, s.size.1));
    if let Some(a) = s.sun {
        put("--sun", format!("{},{},{}", a.latitude, a.day, a.hour));
    }
    if let Some(k) = s.sky {
        put("--sky", k.key().to_string());
    }
    if let Some(b) = &s.bg {
        put("--bg", b.clone());
    }
    if s.safe {
        v.push("--safe-graphics".into());
    }
    if let Some(p) = shown {
        v.extend(["--shown".into(), p.into()]);
    }
    v
}

/// A folder of its own for the copy, the picture and what the painting program leaves beside
/// them; gone when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Result<Self, String> {
        static N: AtomicU64 = AtomicU64::new(0);
        let ns = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let n = N.fetch_add(1, Ordering::Relaxed);
        let d = ddc_model::temp_dir().join(format!("ddc-picture-{}-{ns}-{n}", ddc_model::process_id()));
        std::fs::create_dir(&d).map_err(|e| e.to_string())?;
        Ok(Folder(d))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // Windows may hold a file of the ended program for a moment
        for _ in 0..10 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// The painting program, ended when dropped.
struct Painter(Child);

impl Drop for Painter {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs `cmd` to its end; a cancel ends it at once. Its last words are the reason of a failure.
fn run(mut cmd: Command, words: &Path, c: &Progress) -> Result<(), String> {
    let log = std::fs::File::create(words).map_err(|e| e.to_string())?;
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    let mut p = Painter(cmd.spawn().map_err(|e| e.to_string())?);
    loop {
        if c.is_cancelled() {
            return Err(CANCELLED.to_string());
        }
        match p.0.try_wait().map_err(|e| e.to_string())? {
            Some(st) if st.success() => return Ok(()),
            Some(st) => {
                let text = std::fs::read(words).unwrap_or_default();
                return Err(reason(&String::from_utf8_lossy(&text)).unwrap_or_else(|| st.to_string()));
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// The linked models the program found changed.
fn changed_links(words: &str) -> Vec<String> {
    words.lines().filter_map(|l| l.trim().strip_prefix(crate::report_shot::LINK_CHANGED)).map(str::to_string).collect()
}

/// The last `error:` line of the program, else its last line.
fn reason(words: &str) -> Option<String> {
    let mut lines = words.lines().rev().map(str::trim).filter(|l| !l.is_empty());
    let last = lines.clone().next()?;
    Some(lines.find_map(|l| l.strip_prefix("error: ")).unwrap_or(last).to_string())
}

fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, x| (0..8).fold(c ^ u32::from(*x), |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())))
}

/// `png` with its resolution written in, right after the header chunk.
fn with_dpi(mut png: Vec<u8>, dpi: u32) -> Result<Vec<u8>, String> {
    // signature 8, then the header chunk: length 4, name 4, data 13, checksum 4
    if !png.starts_with(PNG_SIGNATURE) || png.get(12..16) != Some(b"IHDR") || png.len() < 33 {
        return Err("not a PNG picture".into());
    }
    let per_metre = (f64::from(dpi) / 0.0254).round() as u32;
    let mut chunk = b"pHYs".to_vec();
    chunk.extend(per_metre.to_be_bytes());
    chunk.extend(per_metre.to_be_bytes());
    chunk.push(1);
    let crc = crc32(&chunk);
    let mut all = 9u32.to_be_bytes().to_vec();
    all.extend(chunk);
    all.extend(crc.to_be_bytes());
    png.splice(33..33, all);
    Ok(png)
}

/// On the worker: `ed` is its own copy of the project. The picture as the painting program
/// wrote it, and the linked models it found changed.
fn painted(ed: &mut Editor, (spec, shown): (&ddc_model::View3dSpec, &Shown), s: &Shot, c: &Progress) -> Result<(Vec<u8>, Vec<String>), String> {
    let dir = Folder::new()?;
    let (file, out, hides) = (dir.0.join("view.ddc"), dir.0.join("view.png"), dir.0.join("shown.json"));
    shown.write(&hides)?;
    ed.model.add_view3d(spec).map_err(|e| e.to_string())?;
    ed.model.snapshot_to(&file).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    cmd.args(args(&file, Some(&hides), &out, s));
    let words = dir.0.join("words.txt");
    run(cmd, &words, c)?;
    let changed = changed_links(&String::from_utf8_lossy(&std::fs::read(&words).unwrap_or_default()));
    c.phase(STAGES[2], 0.85, 1.0);
    let png = std::fs::read(&out).map_err(|e| e.to_string())?;
    if c.is_cancelled() {
        return Err(CANCELLED.to_string());
    }
    Ok((png, changed))
}

fn paint(ed: &mut Editor, view: (&ddc_model::View3dSpec, &Shown), s: &Shot, to: &Path, c: &Progress) -> Result<Vec<String>, String> {
    let (png, changed) = painted(ed, view, s, c)?;
    ddc_io::fsutil::replace_durably_bytes(to, &with_dpi(png, s.dpi)?)?;
    Ok(changed)
}

/// The stages [`painting`] goes through.
pub(crate) const PAINT_STAGES: &[&str] = STAGES;

/// The 3D view as it stands, ready to be painted on a worker at `size` with the background `bg`.
/// A picture narrower than the window steps the camera back, so the sides are not cut off.
pub(crate) fn painting(
    a: &EditorApp,
    size: (u32, u32),
    bg: Option<&'static str>,
    window_aspect: f32,
) -> impl FnOnce(&mut Editor, &Progress) -> Result<Vec<u8>, String> + Send + 'static {
    let mut spec = super::saved::current_spec(a, VIEW);
    spec.camera.distance *= step_back(window_aspect, size);
    let hides = Shown::of(a);
    // a chosen colour has no sky over it; "as in the view" keeps the sky, else the theme's canvas
    let (bg, sky) = match bg {
        Some(c) => (c.to_string(), None),
        None => {
            let [t, b] = ["canvas.bg.top", "canvas.bg.bottom"].map(|k| a.sh.theme.c(k));
            let mid = |x: u8, y: u8| (u16::from(x) + u16::from(y)) / 2;
            (format!("#{:02x}{:02x}{:02x}", mid(t.r(), b.r()), mid(t.g(), b.g()), mid(t.b(), b.b())), a.view.sky)
        }
    };
    let shot = Shot { size, bg: Some(bg), ..shot(&a.ed, a.view.sun, sky) };
    move |ed, c| painted(ed, (&spec, &hides), &shot, c).map(|(png, _)| png)
}

fn step_back(window_aspect: f32, (w, h): (u32, u32)) -> f64 {
    let picture = f64::from(w) / f64::from(h.max(1));
    let window = f64::from(window_aspect);
    if window > 0.0 { (window / picture).max(1.0) } else { 1.0 }
}

/// Asks where to, then paints the 3D view as it is now with the size of its properties.
pub fn ask(a: &mut EditorApp) {
    let stem = a.ed.project.path().and_then(|p| p.file_stem()).map_or_else(|| "3D".to_string(), |s| s.to_string_lossy().into_owned());
    crate::file_pick::Dlg::new()
        .add_filter("PNG", &["png"])
        .set_file_name(format!("{stem}.png"))
        .save_file_then(a, |a, path| {
            if let Some(p) = path {
                start(a, p);
            }
        });
}

/// The picture as the properties of the 3D view ask for it.
fn shot(ed: &Editor, sun: Option<ddc_render::sun::SunAt>, sky: Option<ddc_render::SkyPreset>) -> Shot {
    let r = ed.model.view_gfx(ViewKey::ThreeD).map(|s| s.effective.render).unwrap_or_default();
    Shot { size: r.export_px, dpi: r.dpi, sun, sky, bg: r.export_clear.then(|| "transparent".to_string()), safe: std::env::args().any(|s| s == "--safe-graphics") }
}

fn start(a: &mut EditorApp, mut to: PathBuf) {
    if !to.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        let mut name = to.into_os_string();
        name.push(".png");
        to = name.into();
    }
    let shot = shot(&a.ed, a.view.sun, a.view.sky);
    let (spec, hides) = (super::saved::current_spec(a, VIEW), Shown::of(a));
    let file = to.file_name().map(|n| n.to_string_lossy().into_owned());
    let shown = to.display().to_string();
    crate::export_job::start_copy(
        a,
        "job.title.export",
        STAGES,
        file,
        move |ed, c| paint(ed, (&spec, &hides), &shot, &to, c),
        move |a, done: Result<Vec<String>, String>| {
            let (level, text) = match &done {
                Ok(_) => (Level::Success, a.sh.cat.tf("render_pro.export_done", &[("path", &shown)])),
                Err(e) => (Level::Error, a.sh.cat.tf("render_pro.export_failed", &[("why", e)])),
            };
            a.sh.toasts.push(level, text, None);
            for name in done.unwrap_or_default() {
                let text = a.sh.cat.tf("links.changed_toast", &[("name", &name)]);
                a.sh.toasts.push(Level::Warning, text, None);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_painting_program_reads_back_what_the_view_asks_for() {
        let s = Shot {
            size: (3840, 2160),
            dpi: 300,
            sun: ddc_render::sun::SunAt::parse("48.1,172,15.5"),
            sky: Some(ddc_render::SkyPreset::Evening),
            safe: true,
            bg: Some("#ffffff".into()),
        };
        let mut argv = vec!["ddc-app".to_string()];
        argv.extend(args(Path::new("a b.ddc"), None, Path::new("o.png"), &s).into_iter().map(|x| x.into_string().unwrap()));
        let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
        assert_eq!((fa.file, fa.screenshot), ("a b.ddc".into(), Some("o.png".into())));
        assert_eq!(crate::report_shot::saved_view_name(&fa.view), Some(VIEW));
        assert_eq!((fa.size, fa.look.sun, fa.look.sky), (s.size, s.sun, s.sky));
        assert_eq!(fa.look.bg, Some(crate::report_shot::Bg::Rgb([255, 255, 255])));
        // the window's aspect is an f32: rounded to nearest it is off by at most 2^-24 of its value
        for (window, size, want) in [(1.6, (1920, 1200), 1.0), (1.6, (1080, 1350), 2.0), (0.0, (1, 1), 1.0)] {
            let got = step_back(window, size);
            assert!((got / want - 1.0).abs() <= f64::from(f32::EPSILON) / 2.0, "{size:?}: {got}");
        }
    }

    #[test]
    fn the_resolution_is_written_into_a_picture_that_still_reads() {
        let dir = Folder::new().unwrap();
        let p = dir.0.join("a.png");
        crate::shot::save_png(&p, (2, 1), &[1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
        let b = with_dpi(std::fs::read(&p).unwrap(), 300).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(b)).read_info().unwrap();
        let d = r.info().pixel_dims.unwrap();
        assert_eq!((d.xppu, d.yppu, d.unit), (11811, 11811, png::Unit::Meter));
        let mut px = [0; 8];
        r.next_frame(&mut px).unwrap();
        assert_eq!(px, [1, 2, 3, 255, 4, 5, 6, 255]);
        assert!(with_dpi(b"no picture".to_vec(), 300).is_err());
    }

    /// Types `text` over the number in the row `label` of the 3D view's render properties.
    fn type_into(ed: &mut Editor, label: &str, text: &str) {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut frame = |events: Vec<egui::Event>| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 4000.0));
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |c| {
                egui::CentralPanel::default().show(c, |ui| crate::render_panel::panel(ui, ed, ViewKey::ThreeD));
            });
        };
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        frame(vec![]);
        frame(vec![]);
        let pos = crate::ui_kit::probed(&ctx, label).unwrap_or_else(|| panic!("no field {label}")).center();
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        for e in [
            egui::Event::PointerMoved(pos),
            button(true),
            button(false),
            key(egui::Key::A, egui::Modifiers::COMMAND),
            egui::Event::Text(text.into()),
            key(egui::Key::Enter, egui::Modifiers::NONE),
        ] {
            frame(vec![e]);
        }
        frame(vec![]);
    }

    #[test]
    fn the_size_fields_of_the_view_change_the_saved_picture() {
        let mut ed = Editor::new_in_memory().unwrap();
        let was = shot(&ed, None, None);
        for (k, v) in [("width", "640"), ("height", "360"), ("dpi", "200")] {
            type_into(&mut ed, &crate::tr(&format!("render_pro.{k}"), &[]), v);
        }
        let s = shot(&ed, None, None);
        assert_ne!((was.size, was.dpi), (s.size, s.dpi));
        assert_eq!((s.size, s.dpi), ((640, 360), 200));

        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = Folder::new().unwrap();
        let out = dir.0.join("view.png");
        let spec = ddc_model::View3dSpec { name: VIEW.into(), style: "shaded".into(), ..Default::default() };
        ed.model.add_view3d(&spec).unwrap();
        let mut argv = vec!["ddc-app".to_string()];
        argv.extend(args(Path::new("view.ddc"), None, &out, &s).into_iter().map(|x| x.into_string().unwrap()));
        let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
        let l = crate::headless_file::Loaded { ed, drawings: crate::drawing::Drawings::new() };
        crate::report_shot::render(l, &fa, &rs, "test".into()).unwrap();
        let png = with_dpi(std::fs::read(&out).unwrap(), s.dpi).unwrap();
        let r = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        assert_eq!((r.info().width, r.info().height), (640, 360));
        assert_eq!(r.info().pixel_dims.map(|d| d.xppu), Some(7874));
    }

    #[test]
    fn a_clear_picture_keeps_the_light_and_leaves_the_sky_out() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::shot_scenes::build(&mut ed, "all3d").unwrap();
        ed.reload().unwrap();
        let sky = Some(ddc_render::SkyPreset::Evening);
        assert_eq!(shot(&ed, None, sky).bg, None);
        let clear = ddc_model::ViewRender { export_clear: true, export_px: (320, 200), ..Default::default() };
        ed.model.set_view_render(ViewKey::ThreeD, clear).unwrap();
        let s = shot(&ed, None, sky);
        assert_eq!((s.bg.as_deref(), s.sky), (Some("transparent"), sky));

        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = Folder::new().unwrap();
        let out = dir.0.join("view.png");
        // the whole building from outside, its middle in the middle: the corners are sky
        let camera = ddc_model::View3dCamera { target: [6.0, 4.0, 1.5], distance: 25.0, ..Default::default() };
        ed.model.add_view3d(&ddc_model::View3dSpec { name: VIEW.into(), style: "realistic".into(), camera, ..Default::default() }).unwrap();
        let mut argv = vec!["ddc-app".to_string()];
        argv.extend(args(Path::new("view.ddc"), None, &out, &s).into_iter().map(|x| x.into_string().unwrap()));
        let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
        let l = crate::headless_file::Loaded { ed, drawings: crate::drawing::Drawings::new() };
        crate::report_shot::render(l, &fa, &rs, "test".into()).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(std::fs::read(&out).unwrap())).read_info().unwrap();
        let mut px = vec![0; r.output_buffer_size()];
        r.next_frame(&mut px).unwrap();
        let alpha = |x: usize, y: usize| px[(y * 320 + x) * 4 + 3];
        assert_eq!((alpha(1, 1), alpha(318, 1)), (0, 0), "sky behind the model");
        assert!(px.chunks_exact(4).filter(|p| p[3] == 255).count() > 1000, "the model stays solid");
    }

    /// Two walls and a column, the same ids at every call.
    fn small() -> (EditorApp, crate::editor::Sel, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let (level, wall_type) = (ed.level, ed.current_type().unwrap().id);
        let wall = |y: f64, len: f64| ddc_model::WallSpec {
            a: (-1.0, y),
            b: (len - 1.0, y),
            level,
            base_offset: 0.0,
            height: 1.0,
            wall_type,
            offset0: None,
        };
        let w = ed.model.add_wall(&wall(0.0, 1.0)).unwrap();
        ed.model.add_wall(&wall(2.0, 3.0)).unwrap();
        let member_type = ed.model.add_catalog_member_type("R 400x400").unwrap();
        let spec = ddc_model::ColumnSpec {
            level,
            top_level: None,
            member_type,
            structural: true,
            at: (1.0, -1.0),
            base_offset: 0.0,
            top_offset: 1.0,
            rotation: 0.0,
            top_at: None,
        };
        let column = ed.model.add_column(&spec).unwrap();
        ed.reload().unwrap();
        (EditorApp::new(ed, None, "test".into()), crate::editor::Sel::Wall(w), column)
    }

    type Set = fn(&mut EditorApp, crate::editor::Sel, i64);
    /// What a person can hide in the 3D view that no saved view holds.
    const HIDES: [(&str, Set); 5] = [
        ("one wall hidden", |a, w, _| a.plan.b.vis.hide(&[w])),
        ("one wall isolated", |a, w, _| a.plan.b.vis.isolate(&a.ed, &[w])),
        ("the walls hidden as a category", |a, _, _| {
            a.view.nav.temp = Some(crate::view3d::TempCats::Hide(["wall".to_string()].into()));
        }),
        ("the column hidden as a part", |a, _, c| a.plan.b.vis.hide_parts(&[], &[(crate::grips::Kind::Column, c)])),
        ("the column hidden for good", |a, _, c| {
            a.plan.b.vis.hidden_parts.insert((crate::grips::Kind::Column, c));
        }),
    ];

    #[test]
    fn the_painting_program_hides_what_the_window_hides() {
        let dir = Folder::new().unwrap();
        for (what, set) in HIDES {
            let (mut a, w, c) = small();
            set(&mut a, w, c);
            let file = dir.0.join("shown.json");
            Shown::of(&a).write(&file).unwrap();
            let (mut b, ..) = small();
            Shown::read(file.to_str().unwrap()).unwrap().apply(&mut b);
            assert_eq!((b.plan.b.vis.key(), &b.view.nav.temp), (a.plan.b.vis.key(), &a.view.nav.temp), "{what}");
            assert_ne!(Shown::of(&b), Shown::default(), "{what}");
        }
        assert!(Shown::read("no such file").unwrap_err().contains("--shown"));
    }

    #[test]
    fn a_saved_picture_leaves_out_what_is_hidden_in_the_window() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = Folder::new().unwrap();
        let picture = |set: Set| -> Vec<u8> {
            let (mut a, w, c) = small();
            set(&mut a, w, c);
            let (file, out) = (dir.0.join("shown.json"), dir.0.join("view.png"));
            Shown::of(&a).write(&file).unwrap();
            let s = Shot { size: (320, 200), dpi: 96, ..Default::default() };
            let mut argv = vec!["ddc-app".to_string()];
            argv.extend(args(Path::new("view.ddc"), Some(&file), &out, &s).into_iter().map(|x| x.into_string().unwrap()));
            let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
            let spec = crate::view3d::saved::current_spec(&a, VIEW);
            let mut ed = small().0.ed;
            ed.model.add_view3d(&spec).unwrap();
            let l = crate::headless_file::Loaded { ed, drawings: crate::drawing::Drawings::new() };
            crate::report_shot::render(l, &fa, &rs, "test".into()).unwrap();
            let mut r = png::Decoder::new(std::io::Cursor::new(std::fs::read(&out).unwrap())).read_info().unwrap();
            let mut px = vec![0; r.output_buffer_size()];
            r.next_frame(&mut px).unwrap();
            px
        };
        let empty = picture(|a, _, _| a.plan.b.vis.temp = crate::isolate::Temp::Isolate(Default::default()));
        let ink = |set: Set| picture(set).chunks(4).zip(empty.chunks(4)).filter(|(a, b)| a != b).count();
        let all = ink(|_, _, _| {});
        assert!(all > 500, "the model covers {all} pixels");
        for (what, set) in HIDES {
            let n = ink(set);
            assert!(n > 0 && n < all - all / 50, "{what}: {n} of {all} pixels");
        }
    }

    /// A project that only links the IFC file `ifc`.
    fn linked(ifc: &Path) -> EditorApp {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.model.add_link(&ifc.to_string_lossy(), "", Default::default()).unwrap();
        ed.reload().unwrap();
        EditorApp::new(ed, None, "test".into())
    }

    type Hide = fn(&mut EditorApp, crate::isolate::LinkEl);

    /// Hides with `set`, in a window of its own, an element of the link in `ifc`: the wall on
    /// y = 0 if `near`, else the other wall. The picture loads the link anew, as another run
    /// does, from `later` if the file changed meanwhile. Returns the pixels and the report.
    fn linked_picture(rs: &crate::RenderState, ifc: &Path, set: Option<Hide>, near: bool, later: Option<&str>) -> (Vec<u8>, serde_json::Value) {
        let dir = Folder::new().unwrap();
        let mut a = linked(ifc);
        crate::report_shot::load_links(rs, &mut a).unwrap();
        let id = a.ed.model.links().unwrap()[0].id;
        let el = a.links.bodies_of(id).into_iter().find(|(_, k, [_, hi])| *k == "wall" && (hi[1] < 1.0) == near).expect("the link has the wall").0;
        match set {
            Some(set) => set(&mut a, el),
            // nothing kept of anything: the empty picture
            None => a.plan.b.vis.temp = crate::isolate::Temp::Isolate(Default::default()),
        }
        let (file, out) = (dir.0.join("shown.json"), dir.0.join("view.png"));
        Shown::of(&a).write(&file).unwrap();
        let s = Shot { size: (320, 200), dpi: 96, ..Default::default() };
        let mut argv = vec!["ddc-app".to_string()];
        argv.extend(args(Path::new("view.ddc"), Some(&file), &out, &s).into_iter().map(|x| x.into_string().unwrap()));
        let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
        let spec = crate::view3d::saved::current_spec(&a, VIEW);
        if let Some(text) = later {
            std::fs::write(ifc, text).unwrap();
        }
        let mut ed = linked(ifc).ed;
        ed.model.add_view3d(&spec).unwrap();
        let l = crate::headless_file::Loaded { ed, drawings: crate::drawing::Drawings::new() };
        let info = crate::report_shot::render(l, &fa, rs, "test".into()).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(std::fs::read(&out).unwrap())).read_info().unwrap();
        let mut px = vec![0; r.output_buffer_size()];
        r.next_frame(&mut px).unwrap();
        (px, info)
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count()
    }

    #[test]
    fn a_saved_picture_leaves_out_hidden_elements_of_a_linked_model() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = Folder::new().unwrap();
        let ifc = dir.0.join("site.ifc");
        std::fs::write(&ifc, ddc_io::ifc::export_ifc(&small().0.ed.model).unwrap()).unwrap();
        let picture = |set: Option<Hide>| linked_picture(&rs, &ifc, set, true, None).0;
        let empty = picture(None);
        let ink = |set: Hide| differing(&picture(Some(set)), &empty);
        let all = ink(|_, _| {});
        assert!(all > 500, "the linked model covers {all} pixels");
        let hides: [(&str, Hide); 3] = [
            ("hidden", |a, e| a.plan.b.vis.hide_link(e)),
            ("isolated", |a, e| a.plan.b.vis.isolate_link(e)),
            ("hidden for good", |a, e| {
                std::sync::Arc::make_mut(&mut a.plan.b.vis.hidden_links).insert(e);
            }),
        ];
        for (what, set) in hides {
            let n = ink(set);
            assert!(n > 0 && n < all - all / 50, "one linked element {what}: {n} of {all} pixels");
        }
    }

    #[test]
    fn a_changed_linked_file_never_hides_another_element() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = Folder::new().unwrap();
        let ifc = dir.0.join("site.ifc");
        let (mut source, near, _) = small();
        let before = ddc_io::ifc::export_ifc(&source.ed.model).unwrap();
        let crate::editor::Sel::Wall(near) = near else { panic!("a wall") };
        // the first wall leaves the file, so every place after it moves up
        source.ed.model.delete_wall(near).unwrap();
        let after = ddc_io::ifc::export_ifc(&source.ed.model).unwrap();
        let picture = |set: Hide, near: bool, later: Option<&str>| {
            std::fs::write(&ifc, &before).unwrap();
            linked_picture(&rs, &ifc, Some(set), near, later)
        };
        let hide: Hide = |a, e| a.plan.b.vis.hide_link(e);
        let (unhidden, _) = picture(|_, _| {}, true, Some(&after));
        let (gone, info) = picture(hide, true, Some(&after));
        assert_eq!(differing(&gone, &unhidden), 0, "nothing else is hidden for the lost wall");
        assert_eq!(info["links_changed"], serde_json::json!(["site"]));
        let (other, info) = picture(hide, false, Some(&after));
        assert!(differing(&other, &unhidden) > 0, "the other wall is still found by its GlobalId");
        assert!(info.get("links_changed").is_none(), "{info}");
    }

    #[test]
    fn the_changed_links_are_read_from_the_words_of_the_program() {
        assert_eq!(changed_links("note: x\nlink-changed: site\nlink-changed: roof plan\n"), ["site", "roof plan"]);
        assert!(changed_links("error: no\n").is_empty());
    }

    #[test]
    fn the_reason_of_a_failure_is_the_error_line() {
        assert_eq!(reason("note: x\nerror: too large\n\nbye\n").as_deref(), Some("too large"));
        assert_eq!(reason("driver gone\n").as_deref(), Some("driver gone"));
        assert_eq!(reason("\n"), None);
    }

    #[test]
    fn a_cancel_ends_the_program_and_the_folder_goes() {
        let dir = Folder::new().unwrap();
        let at = dir.0.clone();
        let cmd = if cfg!(windows) {
            let mut c = Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("60");
            c
        };
        let c = Progress::new();
        let stop = c.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stop.cancel();
        });
        let began = web_time::Instant::now();
        assert_eq!(run(cmd, &dir.0.join("words.txt"), &c), Err(CANCELLED.to_string()));
        assert!(began.elapsed() < Duration::from_secs(30));
        t.join().unwrap();
        drop(dir);
        assert!(!at.exists());
    }
}
