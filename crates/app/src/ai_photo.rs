// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "AI photo": aligned control passes of one 3D view (depth, normal, category mask, edges) for an
//! image model, and the label stamped on what comes back. Passes are cast on the CPU from the
//! scene (`Scene::pick`), so they exist without a window or a GPU and match the beauty frame
//! pixel for pixel when drawn with the same camera and size. Marketing images only.

use ddc_render::glam::Vec3;
use ddc_render::{OrbitCamera, Scene};
use std::path::{Path, PathBuf};

/// Longest side the CPU caster accepts.
pub const MAX_SIDE: u32 = 2048;
/// Visible label on every AI result.
/// Error text of a render stopped by the progress callback.
pub use crate::jobs::CANCELLED;

/// A worker thread panicked while casting rows: a failure, not a cancel.
pub const RENDER_CRASHED: &str = "render failed: a worker thread crashed";
pub const LABEL: &str = "AI-enhanced, details may be invented";

/// One colour per element category (0 to 15); background is black.
const PALETTE: [[u8; 3]; 16] = [
    [230, 25, 75], [60, 180, 75], [255, 225, 25], [0, 130, 200],
    [245, 130, 48], [145, 30, 180], [70, 240, 240], [240, 50, 230],
    [210, 245, 60], [250, 190, 212], [0, 128, 128], [220, 190, 255],
    [170, 110, 40], [255, 250, 200], [128, 0, 0], [170, 255, 195],
];

/// RGBA8 rows, top row first, all four of one size.
#[derive(Clone, Debug)]
pub struct Passes {
    pub w: u32,
    pub h: u32,
    /// Grey, white = near, black = far or nothing.
    pub depth: Vec<u8>,
    /// View-space normal as colour (x right, y up, z to the viewer), background (128,128,255).
    pub normal: Vec<u8>,
    /// Category colour per pixel (`PALETTE`), black for nothing.
    pub mask: Vec<u8>,
    /// White lines where the element, the depth or the surface direction changes.
    pub edges: Vec<u8>,
}

/// Orbit camera that frames the whole scene from a compass angle and an elevation.
pub fn camera(scene: &Scene, yaw_deg: f32, pitch_deg: f32, aspect: f32) -> Option<OrbitCamera> {
    let b = scene.bounds.as_ref()?;
    let r = ((b.max - b.min).length() * 0.5).max(1.0);
    let mut cam = OrbitCamera {
        target: (b.min + b.max) * 0.5,
        yaw: yaw_deg.to_radians(),
        pitch: pitch_deg.to_radians(),
        distance: r * 3.0,
        fov_y: 35f32.to_radians(),
        scene_radius: r,
        ortho: false,
    };
    cam.fit(b, aspect);
    Some(cam)
}

#[derive(Clone, Copy)]
struct Px {
    t: f32,
    element: u32,
    n: Vec3,
    cat: u8,
}

fn cast(scene: &Scene, cam: &OrbitCamera, x: u32, y: u32, (w, h): (u32, u32)) -> Option<Px> {
    let aspect = w as f32 / h as f32;
    let nx = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
    let ny = 1.0 - (y as f32 + 0.5) / h as f32 * 2.0;
    let ray = cam.ray(nx, ny, aspect);
    let hit = scene.pick(&ray)?;
    let mut n = -ray.dir;
    if let Some(m) = scene.meshes.get(hit.mesh) {
        if let Some(t) = m.triangles.get(hit.triangle) {
            let p = |i: u32| m.positions.get(i as usize).map(|v| Vec3::from(*v));
            if let (Some(a), Some(b), Some(c)) = (p(t[0]), p(t[1]), p(t[2])) {
                let f = (b - a).cross(c - a).normalize_or_zero();
                if f != Vec3::ZERO {
                    // two-sided: face the eye
                    n = if f.dot(ray.dir) > 0.0 { -f } else { f };
                }
            }
        }
    }
    let cat = scene.cats.get(hit.mesh).copied().unwrap_or(0);
    Some(Px { t: hit.t, element: hit.element, n, cat })
}

/// Cast one ray per pixel. `size` is clamped to `MAX_SIDE`; zero is refused.
pub fn render_passes(scene: &Scene, cam: &OrbitCamera, size: (u32, u32)) -> Result<Passes, String> {
    render_passes_with(scene, cam, size, &|_, _| true)
}

/// As `render_passes`, rows spread over all cores. `progress(rows_done, rows_total)` runs after
/// every finished row, from any worker thread; returning `false` cancels: workers stop at the
/// next row and the result is `Err(CANCELLED)`.
pub fn render_passes_with(
    scene: &Scene,
    cam: &OrbitCamera,
    (w, h): (u32, u32),
    progress: &(dyn Fn(u32, u32) -> bool + Sync),
) -> Result<Passes, String> {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("size {w}x{h}: each side must be 1 to {MAX_SIDE}"));
    }
    let (next, done, stop) = (AtomicU32::new(0), AtomicU32::new(0), AtomicBool::new(false));
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(h as usize);
    let crashed = AtomicBool::new(false);
    let parts: Vec<Vec<(u32, Vec<Option<Px>>)>> = std::thread::scope(|sc| {
        let jobs: Vec<_> = (0..workers)
            .map(|_| {
                sc.spawn(|| {
                    let mut mine = vec![];
                    while !stop.load(Relaxed) {
                        let y = next.fetch_add(1, Relaxed);
                        if y >= h {
                            break;
                        }
                        mine.push((y, (0..w).map(|x| cast(scene, cam, x, y, (w, h))).collect()));
                        if !progress(done.fetch_add(1, Relaxed) + 1, h) {
                            stop.store(true, Relaxed);
                        }
                    }
                    mine
                })
            })
            .collect();
        jobs.into_iter()
            .map(|j| {
                j.join().unwrap_or_else(|_| {
                    crashed.store(true, Relaxed);
                    stop.store(true, Relaxed);
                    vec![]
                })
            })
            .collect()
    });
    if crashed.load(Relaxed) {
        return Err(RENDER_CRASHED.into());
    }
    if stop.load(Relaxed) || done.load(Relaxed) < h {
        return Err(CANCELLED.into());
    }
    let mut hits: Vec<Option<Px>> = vec![None; (w * h) as usize];
    for (y, row) in parts.into_iter().flatten() {
        hits[(y * w) as usize..((y + 1) * w) as usize].copy_from_slice(&row);
    }
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in hits.iter().flatten() {
        lo = lo.min(p.t);
        hi = hi.max(p.t);
    }
    let span = (hi - lo).max(1e-6);
    let (right, up, back) = (cam.right_axis(), cam.up(), cam.back());
    let n_px = (w * h) as usize;
    let mut out = Passes {
        w,
        h,
        depth: vec![255; n_px * 4],
        normal: vec![255; n_px * 4],
        mask: vec![255; n_px * 4],
        edges: vec![255; n_px * 4],
    };
    let at = |x: u32, y: u32| hits[(y * w + x) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let (d, nrm, m) = match at(x, y) {
                None => ([0, 0, 0], [128, 128, 255], [0, 0, 0]),
                Some(p) => {
                    let g = (255.0 * (1.0 - (p.t - lo) / span)).round().clamp(1.0, 255.0) as u8;
                    let v = Vec3::new(p.n.dot(right), p.n.dot(up), p.n.dot(back));
                    let c = |k: f32| ((k * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                    ([g; 3], [c(v.x), c(v.y), c(v.z)], PALETTE[(p.cat & 15) as usize])
                }
            };
            out.depth[i..i + 3].copy_from_slice(&d);
            out.normal[i..i + 3].copy_from_slice(&nrm);
            out.mask[i..i + 3].copy_from_slice(&m);
            let differs = |o: Option<Px>| match (at(x, y), o) {
                (None, None) => false,
                (Some(a), Some(b)) => {
                    a.element != b.element || (a.t - b.t).abs() > span * 0.02 || a.n.dot(b.n) < 0.7
                }
                _ => true,
            };
            let edge = (x + 1 < w && differs(at(x + 1, y))) || (y + 1 < h && differs(at(x, y + 1)));
            let e = if edge { 255 } else { 0 };
            out.edges[i..i + 3].copy_from_slice(&[e, e, e]);
        }
    }
    Ok(out)
}

fn png_of(rgba: &[u8], w: u32, h: u32, text: Option<(&str, &str)>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Some((k, v)) = text {
            enc.add_text_chunk(k.to_string(), v.to_string()).map_err(|e| e.to_string())?;
        }
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// The same render as an app job: the card shows rows done of total with elapsed time, and its
/// Cancel button ends it (`Poll::Cancelled`).
pub fn job(scene: Scene, cam: OrbitCamera, size: (u32, u32)) -> crate::jobs::Job<Passes> {
    crate::jobs::Job::spawn("ai.tool.render_3d", move |c| {
        c.phase("job.stage.kernel", 0.0, 1.0);
        c.set_total(size.1 as u64);
        render_passes_with(&scene, &cam, size, &|done, _| {
            c.set(done as u64);
            !c.is_cancelled()
        })
    })
}

/// A temp path no other call or process shares (pid, clock, counter).
fn temp_copy_path() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    ddc_model::temp_dir().join(format!("ddc_ai_photo_{}_{nanos}_{}.ddc", ddc_model::process_id(), SEQ.fetch_add(1, Relaxed)))
}

fn remove_copy(copy: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut f = copy.to_path_buf().into_os_string();
        f.push(suffix);
        let _ = std::fs::remove_file(f);
    }
}

/// Category names by number: the 3D view's first, then those it draws without a rule of their own.
const NAMES: [&str; 16] = [
    "other", "wall", "door", "window", "curtain", "floor", "mep", "other", "roof", "stair", "structure", "foundation",
    "ceiling", "terrain", "component", "railing",
];

fn category(kind: &str) -> u8 {
    let name = match kind {
        "wall" | "join" => "wall",
        "curtain_wall" | "panel_system" => "curtain",
        "slab" => "floor",
        "mep_run" => "mep",
        "roof" | "roof_edge" => "roof",
        "stair" | "ramp" => "stair",
        "col" | "beam" | "brace" | "truss" | "beam_system" | "struct_rest" => "structure",
        "iso_footing" | "strip_footing" | "raft" => "foundation",
        "toposolid" => "terrain",
        "comp" => "component",
        k => k,
    };
    NAMES.iter().position(|n| *n == name).unwrap_or(0) as u8
}

/// What the making of a picture is at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage<'a> {
    /// Number from 1, count and name of the floor.
    Floor(u64, u64, &'a str),
    /// Elements built for all floors at once.
    Rest,
    Draw,
}

/// Every body of the project, one mesh an element, coloured by [`NAMES`].
fn whole(ed: &mut crate::editor::Editor, say: &mut dyn FnMut(Stage)) -> Result<Scene, String> {
    use crate::links_ui::bodies;
    let items = bodies::collect(ed, &mut |i, total, name| {
        let floors = total - bodies::PARTS;
        say(if i < floors { Stage::Floor(i + 1, floors, name) } else { Stage::Rest });
        true
    })
    .map_err(|e| e.to_string())?;
    let m = &ed.model;
    let doors = crate::gltf_export::door_components(m).map_err(|e| e.to_string())?;
    let kinds: std::collections::HashMap<i64, String> = {
        let mut st = m.sql().prepare("SELECT id, kind FROM opening").map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    let (mut meshes, mut cats) = (vec![], vec![]);
    for (i, x) in items.into_iter().enumerate() {
        let id = x.target.map_or(0, |t| t.id);
        let fills = match x.kind {
            "opening" => kinds.get(&id),
            "comp" => doors.get(&id).map(|d| &d.1),
            _ => None,
        };
        cats.push(category(match fills {
            Some(k) if k == "door" => "door",
            Some(_) => "window",
            None => x.kind,
        }));
        meshes.push(ddc_render::SceneMesh {
            element: i as u32 + 1,
            tag: 0,
            positions: x.body.pos.iter().map(|p| p.map(|v| v as f32)).collect(),
            triangles: x.body.tri,
        });
    }
    Ok(Scene::new(meshes).with_cats(cats))
}

/// The 3D scene of a project file, built on a private copy (the file is not touched).
pub fn scene_of(project: &Path) -> Result<Scene, String> {
    scene_of_with(project, &mut |_| {})
}

/// [`scene_of`] that tells each stage before it starts.
pub fn scene_of_with(project: &Path, say: &mut dyn FnMut(Stage)) -> Result<Scene, String> {
    Ok(scene_and_rest(project, say)?.0)
}

/// [`scene_of`] and a sentence on what the scene leaves out; empty: nothing.
fn scene_and_rest(project: &Path, say: &mut dyn FnMut(Stage)) -> Result<(Scene, String), String> {
    if !project.is_file() {
        return Err(format!("no project file {}", project.display()));
    }
    let mut ed = crate::editor::Editor::new_in_memory().map_err(|e| format!("editor: {e}"))?;
    ed.reload().map_err(|e| format!("editor: {e}"))?;
    let copy = temp_copy_path();
    // backup API, not a file copy: an open project's -wal holds its latest edits
    if let Err(e) = ddc_model::Model::backup_file(project, &copy, &mut |_, _| true) {
        remove_copy(&copy);
        return Err(format!("{}: {e}", project.display()));
    }
    let opened = ed.open_project(&copy);
    let scene = opened.map_err(|e| e.to_string()).and_then(|_| {
        let scene = whole(&mut ed, say)?;
        let bars: i64 = ed.model.sql().query_row("SELECT COUNT(*) FROM rebar_set", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        let rest = if bars > 0 { format!("{bars} reinforcement set(s) are not drawn") } else { String::new() };
        Ok((scene, rest))
    });
    // close the copy before deleting it (Windows keeps open files)
    drop(ed);
    remove_copy(&copy);
    scene.map_err(|e| format!("{}: {e}", project.display()))

}

/// The five images in the order the prompt names them: the beauty frame when there is one,
/// then depth, normal, mask, edges. Written as `<stem>_<role>.png`; returns the paths.
pub fn export(dir: &Path, stem: &str, beauty_png: Option<&[u8]>, p: &Passes) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut files: Vec<(&str, Vec<u8>)> = vec![];
    if let Some(b) = beauty_png {
        files.push(("beauty", b.to_vec()));
    }
    for (role, px) in [("depth", &p.depth), ("normal", &p.normal), ("mask", &p.mask), ("edges", &p.edges)] {
        files.push((role, png_of(px, p.w, p.h, None)?));
    }
    let mut paths = vec![];
    for (role, bytes) in files {
        let path = dir.join(format!("{stem}_{role}.png"));
        ddc_io::fsutil::replace_durably_bytes(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        paths.push(path);
    }
    Ok(paths)
}

/// A plain shaded picture of the passes, RGBA: each element in the colour of its category, lit
/// from the upper left of the view, dark lines where an element, the depth or the surface
/// direction changes. What an agent without a window looks at.
pub fn shaded(p: &Passes) -> Vec<u8> {
    let light = Vec3::new(-0.4, 0.7, 0.6).normalize();
    let n = (p.w * p.h) as usize;
    let mut out = vec![255u8; n * 4];
    for i in 0..n {
        let k = i * 4;
        let nothing = p.mask[k..k + 3] == [0, 0, 0];
        let rgb = if p.edges[k] > 127 {
            [40, 40, 44]
        } else if nothing {
            [244, 244, 240]
        } else {
            let c = |j: usize| f32::from(p.normal[k + j]) / 127.5 - 1.0;
            let lit = 0.45 + 0.55 * Vec3::new(c(0), c(1), c(2)).dot(light).max(0.0);
            // the tint is pulled toward grey so that light and shade carry the form
            [0, 1, 2].map(|j| ((f32::from(p.mask[k + j]) * 0.55 + 140.0 * 0.45) * lit).round().clamp(0.0, 255.0) as u8)
        };
        out[k..k + 3].copy_from_slice(&rgb);
    }
    out
}

/// Categories in a picture: the name, its colour and the share of the picture it covers.
pub fn legend(p: &Passes) -> Vec<(&'static str, [u8; 3], f32)> {
    let mut count = [0usize; 16];
    for px in p.mask.chunks_exact(4) {
        if px[..3] == [0, 0, 0] {
            continue;
        }
        if let Some(i) = PALETTE.iter().position(|c| c[..] == px[..3]) {
            count[i] += 1;
        }
    }
    let total = (p.w * p.h).max(1) as f32;
    let mut out = vec![];
    for (i, n) in count.iter().enumerate() {
        if *n > 0 {
            out.push((NAMES[i], PALETTE[i], *n as f32 / total));
        }
    }
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out
}

/// What `picture` made.
pub struct Picture {
    pub png: Vec<u8>,
    pub w: u32,
    pub h: u32,
    /// Category, its colour in the picture and the share of the picture it covers, largest first.
    pub legend: Vec<(&'static str, [u8; 3], f32)>,
    /// Share of the picture that shows the model.
    pub covered: f32,
    /// What the project holds and the picture does not show; empty: nothing.
    pub left_out: String,
}

/// Size and ground of a [`picture`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    pub w: u32,
    /// None: 5:8 of the width.
    pub h: Option<u32>,
    /// What lies behind the model: `true` nothing at all, `false` white; none: a pale grey.
    pub clear: Option<bool>,
}

impl Frame {
    /// The size asked for, to the pixel.
    pub fn size(&self) -> Result<(u32, u32), String> {
        let h = self.h.unwrap_or(((self.w as f32 * 0.625).round() as u32).max(16));
        if [self.w, h].iter().all(|s| (16..=MAX_SIDE).contains(s)) {
            Ok((self.w, h))
        } else {
            Err(format!("a 3D picture of {}x{h} pixels: each side can have 16 to {MAX_SIDE}", self.w))
        }
    }
}

impl From<u32> for Frame {
    fn from(w: u32) -> Self {
        Frame { w, ..Frame::default() }
    }
}

/// Gives the pixels of `rgba` that show nothing of the model the ground asked for.
fn on_ground(p: &Passes, rgba: &mut [u8], clear: bool) {
    for (k, px) in rgba.chunks_exact_mut(4).enumerate() {
        if p.mask[k * 4..k * 4 + 3] == [0, 0, 0] && p.edges[k * 4] <= 127 {
            px.copy_from_slice(&if clear { [0; 4] } else { [255; 4] });
        }
    }
}

/// The project seen from a compass angle and an elevation, drawn on the CPU: no window, no GPU.
/// A side outside of 16 to `MAX_SIDE` pixels is refused.
pub fn picture(project: &Path, yaw: f32, pitch: f32, width: u32) -> Result<Picture, String> {
    picture_with(project, yaw, pitch, width, &mut |_| {})
}

/// [`picture`] that tells each stage before it starts.
pub fn picture_with(project: &Path, yaw: f32, pitch: f32, frame: impl Into<Frame>, say: &mut dyn FnMut(Stage)) -> Result<Picture, String> {
    let frame = frame.into();
    let size = frame.size()?;
    let (scene, left_out) = scene_and_rest(project, say)?;
    say(Stage::Draw);
    let cam = camera(&scene, yaw, pitch, size.0 as f32 / size.1 as f32).ok_or("the project has no 3D geometry to show")?;
    let p = render_passes(&scene, &cam, size)?;
    let legend = legend(&p);
    let covered: f32 = legend.iter().map(|l| l.2).sum();
    let mut rgba = shaded(&p);
    if let Some(clear) = frame.clear {
        on_ground(&p, &mut rgba, clear);
    }
    Ok(Picture { png: png_of(&rgba, p.w, p.h, None)?, w: p.w, h: p.h, legend, covered, left_out })
}

/// The realistic frame for the same camera and size, as PNG. Needs a GPU: window builds only.
#[cfg(feature = "gui")]
pub fn beauty_png(scene: &Scene, cam: &OrbitCamera, size: (u32, u32)) -> Result<Vec<u8>, String> {
    use ddc_render::headless::{render_rgba, Look};
    let look = Look { realistic: true, ..Look::default() };
    let img = render_rgba(scene, cam, size, &look)?;
    png_of(&img.rgba, img.w, img.h, None)
}

/// 5x7 glyphs of the letters `LABEL` needs (rows of 5 bits, top first).
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'N' => [17, 25, 21, 21, 19, 17, 17],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        ',' => [0, 0, 0, 0, 6, 4, 8],
        _ => [0; 7],
    }
}

/// A PNG result with a dark banner of `LABEL` across the bottom and the same text in a PNG text
/// chunk. Anything that is not an RGBA/RGB 8-bit PNG is refused: an unlabelled copy is never made.
pub fn stamp(png_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut r = dec.read_info().map_err(|e| format!("result is not a readable PNG: {e}"))?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    if info.bit_depth != png::BitDepth::Eight {
        return Err("result PNG is not 8-bit".into());
    }
    let (w, h) = (info.width as usize, info.height as usize);
    let mut rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()]
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        other => return Err(format!("result PNG colour type {other:?} is not supported")),
    };
    let scale = (w / (LABEL.len() * 7)).clamp(1, 6);
    let band = (7 + 4) * scale;
    if h < band || w < LABEL.len() * 6 * scale {
        return Err("result image is too small to carry the label".into());
    }
    for y in h - band..h {
        for x in 0..w {
            rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[0, 0, 0, 255]);
        }
    }
    let left = (w - LABEL.len() * 6 * scale) / 2;
    for (k, c) in LABEL.chars().enumerate() {
        for (row, bits) in glyph(c).iter().enumerate() {
            for col in 0..5 {
                if bits >> (4 - col) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let x = left + (k * 6 + col) * scale + dx;
                            let y = h - band + 2 * scale + row * scale + dy;
                            rgba[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(&[255, 255, 255]);
                        }
                    }
                }
            }
        }
    }
    png_of(&rgba, w as u32, h as u32, Some(("Comment", LABEL)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_render::SceneMesh;

    fn block(element: u32, b: [f32; 6]) -> SceneMesh {
        let [x0, y0, z0, x1, y1, z1] = b;
        let positions = vec![
            [x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0],
            [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1],
        ];
        let q = |a: u32, b: u32, c: u32, d: u32| [[a, b, c], [a, c, d]];
        let triangles =
            [q(0, 3, 2, 1), q(4, 5, 6, 7), q(0, 1, 5, 4), q(1, 2, 6, 5), q(2, 3, 7, 6), q(3, 0, 4, 7)].concat();
        SceneMesh { element, tag: 0, positions, triangles }
    }

    fn scene() -> Scene {
        Scene::new(vec![block(1, [0.0, 0.0, 0.0, 4.0, 4.0, 3.0]), block(2, [5.0, 0.0, 0.0, 7.0, 2.0, 2.0])])
    }

    fn px(v: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * w + x) * 4) as usize;
        [v[i], v[i + 1], v[i + 2]]
    }

    fn passes() -> Passes {
        let s = scene();
        let cam = camera(&s, 35.0, 30.0, 1.6).unwrap();
        render_passes(&s, &cam, (96, 60)).unwrap()
    }

    #[test]
    fn passes_are_aligned_and_distinct() {
        let p = passes();
        let n = (p.w * p.h * 4) as usize;
        assert!([&p.depth, &p.normal, &p.mask, &p.edges].iter().all(|v| v.len() == n));
        // a corner is empty sky, the middle is the building
        assert_eq!(px(&p.mask, p.w, 0, 0), [0, 0, 0]);
        assert_eq!(px(&p.depth, p.w, 0, 0), [0, 0, 0]);
        assert_eq!(px(&p.normal, p.w, 0, 0), [128, 128, 255]);
        let (cx, cy) = (p.w / 2, p.h / 2);
        assert_ne!(px(&p.mask, p.w, cx, cy), [0, 0, 0], "the building is in the middle");
        assert!(px(&p.depth, p.w, cx, cy)[0] > 0);
        // a covered pixel and its mask agree on being covered, everywhere
        for i in 0..(p.w * p.h) as usize {
            let covered = p.depth[i * 4] > 0;
            assert_eq!(covered, p.mask[i * 4..i * 4 + 3] != [0, 0, 0], "pixel {i}");
        }
    }

    #[test]
    fn a_picture_has_the_size_asked_for_or_none() {
        let of = |w, h| Frame { w, h, clear: None }.size();
        assert_eq!(of(100, Some(100)), Ok((100, 100)));
        assert_eq!((of(1024, None), of(16, None)), (Ok((1024, 640)), Ok((16, 16))));
        for (w, h) in [(5000, Some(5000)), (5000, None), (800, Some(8)), (0, None)] {
            assert!(of(w, h).unwrap_err().contains("16 to 2048"), "{w} {h:?}");
        }
    }

    #[test]
    fn the_ground_is_white_or_clear_and_the_model_stays() {
        let p = passes();
        let plain = shaded(&p);
        for (clear, want) in [(false, [255; 4]), (true, [0; 4])] {
            let mut rgba = plain.clone();
            on_ground(&p, &mut rgba, clear);
            assert_eq!(rgba[..4], want);
            let mid = ((p.h / 2 * p.w + p.w / 2) * 4) as usize;
            assert_eq!(rgba[mid..mid + 4], plain[mid..mid + 4]);
        }
    }

    #[test]
    fn edges_follow_element_boundaries() {
        let p = passes();
        let lit = p.edges.chunks_exact(4).filter(|c| c[0] == 255).count();
        let all = (p.w * p.h) as usize;
        assert!(lit > 20 && lit < all / 3, "{lit} of {all} edge pixels");
        // flat sky has no edge
        assert_eq!(px(&p.edges, p.w, 1, 1), [0, 0, 0]);
    }

    #[test]
    fn normals_face_the_viewer() {
        let p = passes();
        for c in p.normal.chunks_exact(4) {
            if c[..3] != [128, 128, 255] {
                assert!(c[2] >= 60, "a visible surface faces the eye: {c:?}");
            }
        }
    }

    #[test]
    fn progress_counts_every_row_and_cancel_stops_early() {
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        let s = scene();
        let cam = camera(&s, 35.0, 30.0, 1.6).unwrap();
        let (calls, top) = (AtomicU32::new(0), AtomicU32::new(0));
        let p = render_passes_with(&s, &cam, (96, 60), &|d, t| {
            assert_eq!(t, 60);
            calls.fetch_add(1, Relaxed);
            top.fetch_max(d, Relaxed);
            true
        })
        .unwrap();
        assert_eq!((calls.load(Relaxed), top.load(Relaxed)), (60, 60));
        assert_eq!(p.depth, render_passes(&s, &cam, (96, 60)).unwrap().depth);
        let seen = AtomicU32::new(0);
        let r = render_passes_with(&s, &cam, (96, 600), &|_, _| {
            seen.fetch_add(1, Relaxed);
            false
        });
        assert_eq!(r.unwrap_err(), CANCELLED);
        assert!(seen.load(Relaxed) < 100, "stopped early: {} rows", seen.load(Relaxed));
    }

    #[test]
    fn a_crashing_worker_is_a_failure_not_a_cancel() {
        let s = scene();
        let cam = camera(&s, 35.0, 30.0, 1.6).unwrap();
        let r = render_passes_with(&s, &cam, (96, 60), &|_, _| panic!("worker bug"));
        assert_eq!(r.unwrap_err(), RENDER_CRASHED);
        assert_ne!(RENDER_CRASHED, CANCELLED);
    }

    #[test]
    fn temp_copies_never_share_a_name() {
        let (a, b) = (temp_copy_path(), temp_copy_path());
        assert_ne!(a, b);
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(format!("{}-wal", a.display()), b"x").unwrap();
        remove_copy(&a);
        assert!(!a.exists() && !Path::new(&format!("{}-wal", a.display())).exists());
    }

    #[test]
    fn an_open_projects_wal_edits_reach_the_scene() {
        let dir = std::env::temp_dir().join(format!("ddc_photo_wal_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.ddc");
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.model.snapshot_to(&file).unwrap();
        let (level, wall_type) = (ed.level, ed.current_type().unwrap().id);
        drop(ed);
        let mut live = ddc_model::Model::open(&file.to_string_lossy()).unwrap();
        assert!(scene_of(&file).unwrap().meshes.is_empty(), "no walls yet");
        live.add_wall(&ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .unwrap();
        // the model stays open: the new wall is in the -wal, not yet in the .ddc
        assert!(!scene_of(&file).unwrap().meshes.is_empty(), "the latest edit is rendered");
        drop(live);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_sizes_are_refused() {
        let s = scene();
        let cam = camera(&s, 0.0, 20.0, 1.0).unwrap();
        for sz in [(0, 10), (10, 0), (MAX_SIDE + 1, 10)] {
            assert!(render_passes(&s, &cam, sz).is_err());
        }
        assert!(camera(&Scene::default(), 0.0, 0.0, 1.0).is_none());
    }

    #[test]
    fn export_writes_one_png_per_pass() {
        let p = passes();
        let dir = std::env::temp_dir().join(format!("ddc_ai_photo_{}", std::process::id()));
        let beauty = png_of(&p.depth, p.w, p.h, None).unwrap();
        let paths = export(&dir, "view", Some(&beauty), &p).unwrap();
        let names: Vec<String> = paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["view_beauty.png", "view_depth.png", "view_normal.png", "view_mask.png", "view_edges.png"]);
        for f in &paths {
            let r = png::Decoder::new(std::fs::File::open(f).unwrap()).read_info().unwrap();
            assert_eq!((r.info().width, r.info().height), (p.w, p.h), "{}", f.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stamp_labels_and_refuses_junk() {
        let (w, h) = (640u32, 400u32);
        let src = png_of(&vec![200u8; (w * h * 4) as usize], w, h, None).unwrap();
        let out = stamp(&src).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(&out[..])).read_info().unwrap();
        assert!(r.info().uncompressed_latin1_text.iter().any(|t| t.text == LABEL));
        let mut buf = vec![0; r.output_buffer_size()];
        let f = r.next_frame(&mut buf).unwrap();
        let rgba = &buf[..f.buffer_size()];
        assert_eq!(rgba[0..3], [200, 200, 200], "the picture above the banner is untouched");
        let last = rgba.len() - 4;
        assert_eq!(rgba[last..last + 3], [0, 0, 0], "banner at the bottom");
        assert!(rgba[(h as usize - 30) * w as usize * 4..].chunks_exact(4).any(|p| p[0] == 255 && p[1] == 255 && p[2] == 255 && p[3] == 255), "text pixels");
        assert!(stamp(b"not a png").is_err());
        let tiny = png_of(&[0u8; 16], 2, 2, None).unwrap();
        assert!(stamp(&tiny).is_err());
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    fn passes(w: u32, h: u32) -> Passes {
        let n = (w * h) as usize;
        Passes {
            w,
            h,
            depth: vec![255; n * 4],
            normal: vec![255; n * 4],
            mask: vec![255; n * 4],
            edges: vec![255; n * 4],
        }
    }

    #[test]
    fn shaded_lights_a_face_toward_the_light_more_than_one_away() {
        let mut p = passes(2, 1);
        for (x, nrm) in [(0usize, [64u8, 217, 217]), (1, [217, 38, 64])] {
            let k = x * 4;
            p.normal[k..k + 3].copy_from_slice(&nrm);
            p.mask[k..k + 3].copy_from_slice(&PALETTE[1]);
            p.edges[k..k + 3].copy_from_slice(&[0, 0, 0]);
        }
        let img = shaded(&p);
        assert!(img[0] > img[4], "the face toward the light is lighter: {} vs {}", img[0], img[4]);
        assert_ne!(img[0..3], [244, 244, 240], "a face is not the background");
    }

    #[test]
    fn nothing_is_background_and_an_edge_is_dark() {
        let mut p = passes(2, 1);
        p.mask[0..3].copy_from_slice(&[0, 0, 0]);
        p.edges[0..3].copy_from_slice(&[0, 0, 0]);
        p.mask[4..7].copy_from_slice(&[0, 0, 0]);
        p.edges[4..7].copy_from_slice(&[255, 255, 255]);
        let img = shaded(&p);
        assert_eq!(img[0..3], [244, 244, 240]);
        assert!(img[4] < 60, "an edge is drawn dark");
    }

    #[test]
    fn the_legend_names_categories_and_their_share() {
        let mut p = passes(4, 1);
        for x in 0..4 {
            p.mask[x * 4..x * 4 + 3].copy_from_slice(&[0, 0, 0]);
        }
        p.mask[0..3].copy_from_slice(&PALETTE[1]);
        p.mask[4..7].copy_from_slice(&PALETTE[1]);
        p.mask[8..11].copy_from_slice(&PALETTE[2]);
        let l = legend(&p);
        assert_eq!(l[0].0, crate::view3d::CATS[0]);
        assert!((l[0].2 - 0.5).abs() < 1e-6);
        assert_eq!(l[1].0, crate::view3d::CATS[1]);
        assert!((l[1].2 - 0.25).abs() < 1e-6);
    }
}
