// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Report images of a loaded project (`--file … --screenshot … --view`): the plan of the ground
//! floor, a 3/4 view from the south-west and a vertical section through the long axis. Each is
//! the view canvas alone, cropped out of the painted app at exactly the requested size.

use crate::editor::{sec, Editor};
use crate::headless_file::{FileArgs, Loaded};
use crate::shell::EditorApp;
use crate::shot;
use ddc_geom::v2;
use ddc_model::{SectionSpec, ViewKind};
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, OrbitCamera, VisualStyle};
use egui::{self, Color32};
use crate::RenderState;
use serde_json::{json, Value};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use web_time::Instant;

/// Default image size of `--file` screenshots.
pub const SIZE: (u32, u32) = (1600, 1000);
/// `--view` values.
pub const VIEWS: [&str; 5] = ["plan", "3d", "section", "both", "all"];
/// Chrome around the canvas is measured on a first pass at this much extra room.
const PAD: (u32, u32) = (900, 600);
const STEADY_FRAMES: usize = 5;
/// Section line past the building on both ends, and the view depth past its far side, metres.
const MARGIN: f64 = 2.0;
/// The 3D camera: azimuth from the south-west, a 3/4 elevation.
const YAW_DEG: f32 = -135.0;
const PITCH_DEG: f32 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    Plan,
    View3d,
    Section,
    /// `--view section:N` / `elevation:S`: a section or elevation view the project has.
    Named,
}

impl Shot {
    pub fn key(self) -> &'static str {
        match self {
            Shot::Plan => "plan",
            Shot::View3d => "3d",
            Shot::Section => "section",
            Shot::Named => "view",
        }
    }
}

/// `section:N` or `elevation:S` split into the kind of view and its key; plain views are none.
pub fn named_view(v: &str) -> Option<(ViewKind, &str)> {
    let (kind, key) = v.split_once(':')?;
    let k = match kind {
        "section" => ViewKind::Section,
        "elevation" => ViewKind::Elevation,
        _ => return None,
    };
    Some((k, key.trim()))
}

/// A `--view` value: one of [`VIEWS`], `section:N` or `elevation:S`.
pub fn valid_view(v: &str) -> bool {
    VIEWS.contains(&v) || named_view(v).is_some_and(|(_, key)| !key.is_empty())
}

/// The saved 3D view a `--view` value names: `3d:NAME` (any name) or a bare name that is no
/// keyword (in any letter case) and has no colon. The project is asked at render time; none by that name is an error
/// that lists the ones it has.
pub fn saved_view_name(v: &str) -> Option<&str> {
    let name = match v.strip_prefix("3d:") {
        Some(n) => n,
        // a keyword in other letters (`3D`, `Plan`) is a typo, not a name: `3d:NAME` reaches a view called so
        None if v.contains(':') || VIEWS.iter().any(|k| k.eq_ignore_ascii_case(v.trim())) => return None,
        None => v,
    };
    let name = name.trim();
    (!name.is_empty()).then_some(name)
}

/// What `--file` accepts after `--view`: [`valid_view`] or a saved 3D view name.
pub fn accepts_view(v: &str) -> bool {
    valid_view(v) || saved_view_name(v).is_some()
}

/// The view `key` names among `list` (id, name): its number from 1, a compass side letter
/// (N, S, E, W) or its name.
pub fn pick_view(list: &[(i64, String)], key: &str) -> Option<i64> {
    if let Ok(n) = key.parse::<usize>() {
        return list.get(n.checked_sub(1)?).map(|x| x.0);
    }
    let side = ["N", "S", "E", "W"]
        .iter()
        .zip(ddc_model::COMPASS)
        .find(|(c, _)| c.eq_ignore_ascii_case(key))
        .map(|(_, n)| n);
    match side {
        Some(n) => list.iter().find(|x| x.1 == n).map(|x| x.0),
        None => list.iter().find(|x| x.1.eq_ignore_ascii_case(key)).map(|x| x.0),
    }
}

/// Opens the view `--view section:N` / `elevation:S` names; plain views change nothing. A view
/// the project does not have is an error; `create` first adds the four compass elevations when
/// an elevation is asked for and the project has none by that name.
pub fn open_named(app: &mut EditorApp, v: &str, create: bool) -> Result<(), String> {
    let Some((kind, key)) = named_view(v) else { return Ok(()) };
    let list = |app: &EditorApp| -> Vec<(i64, String)> {
        app.ed.views.iter().filter(|(_, s)| s.kind == kind).map(|(i, s)| (*i, s.name.clone())).collect()
    };
    let mut views = list(app);
    let mut id = pick_view(&views, key);
    if id.is_none() && create && kind == ViewKind::Elevation {
        app.ed.add_compass();
        app.ed.status = None;
        app.ed.status_sev = None;
        views = list(app);
        id = pick_view(&views, key);
    }
    let id = id.ok_or_else(|| {
        let what = if kind == ViewKind::Section { "section" } else { "elevation" };
        let have = if views.is_empty() {
            "none".to_string()
        } else {
            views.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join(", ")
        };
        format!("--view {v}: no such {what} view; the project has: {have}")
    })?;
    app.open_view(id);
    Ok(())
}

/// The images one `--view` value asks for, in painting order.
pub fn shots(view: &str) -> &'static [Shot] {
    match view {
        v if named_view(v).is_some() => &[Shot::Named],
        "3d" => &[Shot::View3d],
        v if saved_view_name(v).is_some() => &[Shot::View3d],
        "section" => &[Shot::Section],
        "both" => &[Shot::Plan, Shot::View3d],
        "all" => &[Shot::Plan, Shot::View3d, Shot::Section],
        _ => &[Shot::Plan],
    }
}

/// `out` for the first image of a multi-view request, `<stem>_3d.png` / `<stem>_section.png`
/// for the others; a single view always writes `out`.
pub fn out_path(out: &Path, view: &str, s: Shot) -> PathBuf {
    if shots(view).len() == 1 || s == Shot::Plan {
        return out.to_path_buf();
    }
    let stem = out
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    out.with_file_name(format!("{stem}_{}.png", s.key()))
}

thread_local! {
    static PAPER: Cell<Option<Color32>> = const { Cell::new(None) };
    static CUT_OUT: Cell<bool> = const { Cell::new(false) };
}

/// A picture with a see-through background is painted on this thread: no sky behind the model,
/// and its light does not follow the papers it is painted on.
pub(crate) fn cut_out() -> bool {
    CUT_OUT.with(Cell::get)
}

/// Runs `f` with the 3D ground `paper`.
pub(crate) fn on_paper<R>(paper: Color32, f: impl FnOnce() -> R) -> R {
    PAPER.with(|p| p.set(Some(paper)));
    let r = f();
    PAPER.with(|p| p.set(None));
    r
}

/// One picture with a see-through background out of two that `go` paints.
pub(crate) fn cut<E>(mut go: impl FnMut(Color32) -> Result<Vec<u8>, E>) -> Result<Vec<u8>, E> {
    CUT_OUT.with(|c| c.set(true));
    let both = go(Color32::WHITE).and_then(|w| go(Color32::BLACK).map(|b| matte(&w, &b))); // design-lint: data (matte probe papers)
    CUT_OUT.with(|c| c.set(false));
    both
}

/// The 3D ground while a report image is painted on this thread: white unless `--bg` says else.
pub fn paper() -> Option<Color32> {
    PAPER.with(Cell::get)
}

/// `--bg`: what the 3D view is painted on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bg {
    White,
    /// Painted on white and on black, the alpha worked out from the two.
    Transparent,
    Rgb([u8; 3]),
}

impl Bg {
    pub fn parse(s: &str) -> Result<Bg, String> {
        let bad = || format!("--bg {s}: expected white, transparent or #rrggbb");
        match s.to_ascii_lowercase().as_str() {
            "white" => Ok(Bg::White),
            "transparent" => Ok(Bg::Transparent),
            h => {
                let h = h.strip_prefix('#').ok_or_else(bad)?;
                let v = match h.len() {
                    3 => h.chars().flat_map(|c| [c, c]).collect::<String>(),
                    6 => h.to_string(),
                    _ => return Err(bad()),
                };
                let n = u32::from_str_radix(&v, 16).map_err(|_| bad())?;
                Ok(Bg::Rgb([(n >> 16) as u8, (n >> 8) as u8, n as u8]))
            }
        }
    }

    fn paper(self) -> Color32 {
        match self {
            Bg::Rgb([r, g, b]) => Color32::from_rgb(r, g, b),
            _ => Color32::WHITE, // design-lint: data (report paper)
        }
    }
}

/// How the 3D still of `--file --screenshot` is posed and painted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub style: Option<VisualStyle>,
    pub bg: Option<Bg>,
    /// `--camera EX,EY,EZ[:TX,TY,TZ]`: the eye and the target in model metres.
    pub camera: Option<([f64; 3], Option<[f64; 3]>)>,
    /// `--turntable N`: N frames of one turn around the model.
    pub turntable: Option<u32>,
    /// `--supersample N`: painted N times larger each way and averaged down (1 is off).
    pub supersample: u32,
    /// `--sun LAT,DAY,HOUR`: the sun of that place and moment instead of the studio light.
    pub sun: Option<ddc_render::sun::SunAt>,
    /// `--sky morning|noon|evening|overcast`: daylight of a preset in the realistic style, the
    /// sky painted behind the model; with `--sun` it keeps that sun.
    pub sky: Option<ddc_render::SkyPreset>,
    /// `--hide-cat LIST`: 3D categories ([`crate::view3d::CATS`]) left out of the image.
    pub hide: Vec<String>,
    /// `--render "k=v ..."`: render settings over the view's own, as the ui-shot `render` step.
    pub render: Option<String>,
    /// `--shown FILE`: what the window that asks for the picture hides besides the saved view.
    pub shown: Option<crate::view3d::shown::Shown>,
}

/// `--hide-cat` names to the categories of the 3D view (`wall door window curtain floor mep
/// other`, with `roof stair structure`). The networks `pipe duct tray conduit` all fall in `mep`,
/// `col beam` in `structure`, `comp room` in `other`. `other` by its own name takes roofs, stairs
/// and structure along: scripts from before these had a category count on it.
pub fn hide_cats(list: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for raw in list.split(',') {
        let c = raw.trim().to_ascii_lowercase();
        if c.is_empty() {
            continue;
        }
        let c = c.strip_suffix('s').unwrap_or(&c).to_string();
        let cat = match c.as_str() {
            "wall" | "door" | "window" | "curtain" | "roof" | "stair" | "structure" | "mep" | "other" => c.as_str(),
            "curtain_wall" => "curtain",
            "floor" | "slab" => "floor",
            "pipe" | "duct" | "tray" | "conduit" | "mep_run" => "mep",
            "col" | "column" | "beam" => "structure",
            "comp" | "component" | "room" => "other",
            _ => {
                return Err(format!(
                    "--hide-cat {raw}: expected wall, door, window, curtain, slab, pipe, duct, tray, conduit, mep, col, beam, structure, roof, stair, comp or other"
                ))
            }
        };
        let along: &[&str] = if c == "other" { &crate::view3d::ONCE_OTHER } else { &[] };
        for cat in std::iter::once(cat).chain(along.iter().copied()) {
            if !out.iter().any(|o| o == cat) {
                out.push(cat.to_string());
            }
        }
    }
    if out.is_empty() {
        return Err("--hide-cat: expected a comma list of categories, for example pipe,duct".into());
    }
    Ok(out)
}

fn xyz(t: &str) -> Option<[f64; 3]> {
    let v: Vec<f64> = t.split(',').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    <[f64; 3]>::try_from(v).ok().filter(|p| p.iter().all(|c| c.is_finite()))
}

impl Look {
    /// The look flags of the command line; `get` reads the value of a flag.
    pub fn from_args(get: &dyn Fn(&str) -> Result<Option<String>, String>) -> Result<Look, String> {
        let style = match get("--style")? {
            None => None,
            Some(k) => Some(VisualStyle::parse(&k).ok_or_else(|| {
                let all: Vec<&str> = VisualStyle::ALL.iter().map(|v| v.key()).collect();
                format!("--style {k}: expected one of {}", all.join(", "))
            })?),
        };
        let bg = get("--bg")?.map(|b| Bg::parse(&b)).transpose()?;
        let camera = match get("--camera")? {
            None => None,
            Some(c) => {
                let bad = || format!("--camera {c}: expected EX,EY,EZ or EX,EY,EZ:TX,TY,TZ in metres");
                let (e, t) = c.split_once(':').map_or((c.as_str(), None), |(e, t)| (e, Some(t)));
                let eye = xyz(e).ok_or_else(bad)?;
                let target = t.map(|t| xyz(t).ok_or_else(bad)).transpose()?;
                Some((eye, target))
            }
        };
        let turntable = match get("--turntable")? {
            None => None,
            Some(n) => Some(
                n.parse::<u32>()
                    .ok()
                    .filter(|n| (2..=720).contains(n))
                    .ok_or_else(|| format!("--turntable {n}: expected a whole number of frames from 2 to 720"))?,
            ),
        };
        let supersample = match get("--supersample")? {
            None => 1,
            Some(n) => n
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=4).contains(n))
                .ok_or_else(|| format!("--supersample {n}: expected 1 to 4"))?,
        };
        let sun = match get("--sun")? {
            None => None,
            Some(t) => Some(ddc_render::sun::SunAt::parse(&t).ok_or_else(|| {
                format!("--sun {t}: expected LAT,DAY,HOUR (latitude -90 to 90, day of the year 1 to 366, solar hour 0 to 24)")
            })?),
        };
        let sky = match get("--sky")? {
            None => None,
            Some(k) => Some(ddc_render::SkyPreset::parse(&k).ok_or_else(|| {
                let all: Vec<&str> = ddc_render::SkyPreset::ALL.iter().map(|p| p.key()).collect();
                format!("--sky {k}: expected one of {}", all.join(", "))
            })?),
        };
        let hide = get("--hide-cat")?.map(|l| hide_cats(&l)).transpose()?.unwrap_or_default();
        let render = crate::render_look::words_arg(get("--render")?.as_deref())?;
        let shown = get("--shown")?.map(|f| crate::view3d::shown::Shown::read(&f)).transpose()?;
        Ok(Look { style, bg, camera, turntable, supersample, sun, sky, hide, render, shown })
    }

    /// The flags that only the 3D view takes must not be dropped quietly by another `--view`.
    pub fn check(&self, view: &str) -> Result<(), String> {
        if shots(view).contains(&Shot::View3d) {
            return Ok(());
        }
        for (set, flag) in [
            (self.style.is_some(), "--style"),
            (self.bg.is_some(), "--bg"),
            (self.camera.is_some(), "--camera"),
            (self.turntable.is_some(), "--turntable"),
            (self.sun.is_some(), "--sun"),
            (self.sky.is_some(), "--sky"),
            (!self.hide.is_empty(), "--hide-cat"),
            (self.render.is_some(), "--render"),
            (self.shown.is_some(), "--shown"),
        ] {
            if set {
                return Err(format!("{flag} applies to the 3D view; --view {view} does not show it"));
            }
        }
        Ok(())
    }
}

/// One image to make: where, which view, how large and how painted.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub out: PathBuf,
    pub view: String,
    pub size: (u32, u32),
    pub look: Look,
}

/// Keys a `--shots` entry may hold besides `out`: the flags without their dashes.
const FRAME_KEYS: [&str; 12] = ["view", "size", "style", "bg", "camera", "turntable", "supersample", "sun", "sky", "hide-cat", "render", "out"];

/// `--view`, `--size` and the look flags, `get` giving a flag's value (`out` stays empty).
pub fn frame_args(get: &dyn Fn(&str) -> Result<Option<String>, String>) -> Result<Frame, String> {
    let view = get("--view")?.unwrap_or_else(|| "plan".into());
    if !accepts_view(&view) {
        return Err(format!(
            "--view {view}: expected plan, 3d, section, both, all, section:N, elevation:S or the name of a saved 3D view"
        ));
    }
    let look = Look::from_args(get)?;
    look.check(&view)?;
    let size = match get("--size")? {
        None => SIZE,
        Some(s) => s
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .filter(|(w, h)| *w > 0 && *h > 0)
            .ok_or_else(|| format!("--size {s}: expected WxH"))?,
    };
    Ok(Frame { out: PathBuf::new(), view, size, look })
}

/// The frames of the `--shots` list `file`; `get` reads the command line, whose flags are the
/// defaults of every entry, and `shot` names the frames that have no `out`.
pub fn frames(file: &Path, shot: &Path, get: &dyn Fn(&str) -> Result<Option<String>, String>) -> Result<Vec<Frame>, String> {
    let at = |e: String| format!("--shots {}: {e}", file.display());
    let text = std::fs::read_to_string(file).map_err(|e| at(e.to_string()))?;
    let list: Vec<serde_json::Map<String, Value>> =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| at(format!("expected a JSON array of objects: {e}")))?;
    if list.is_empty() {
        return Err(at("the list is empty".into()));
    }
    let dir = file.parent().unwrap_or(Path::new(""));
    let stem = shot.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let width = list.len().to_string().len().max(3);
    let mut out: Vec<Frame> = Vec::with_capacity(list.len());
    for (i, entry) in list.iter().enumerate() {
        let at = |e: String| format!("--shots {}: entry {}: {e}", file.display(), i + 1);
        let mut values = std::collections::HashMap::new();
        for (k, v) in entry {
            if !FRAME_KEYS.contains(&k.as_str()) {
                return Err(at(format!("unknown key \"{k}\"; keys are {}", FRAME_KEYS.join(", "))));
            }
            let v = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => return Err(at(format!("\"{k}\" must be text or a number"))),
            };
            values.insert(format!("--{k}"), v);
        }
        let of = |name: &str| match values.get(name) {
            Some(v) => Ok(Some(v.clone())),
            None => get(name),
        };
        let mut f = frame_args(&of).map_err(at)?;
        f.out = match values.get("--out") {
            Some(p) => dir.join(p),
            None => shot.with_file_name(format!("{stem}_{:0width$}.png", i + 1)),
        };
        if let Some(k) = out.iter().position(|p| p.out == f.out) {
            return Err(at(format!("writes the same file as entry {}", k + 1)));
        }
        out.push(f);
    }
    Ok(out)
}

/// The largest supersampling up to `asked` whose painted window stays within the `side` pixels an
/// image of the graphics device may have.
fn fitting_supersample(size: (u32, u32), asked: u32, side: u32) -> Result<u32, String> {
    let fits = |s: u32| size.0.saturating_mul(s).saturating_add(PAD.0) <= side && size.1.saturating_mul(s).saturating_add(PAD.1) <= side;
    (1..=asked.max(1)).rev().find(|s| fits(*s)).ok_or_else(|| {
        let (w, h) = (side.saturating_sub(PAD.0), side.saturating_sub(PAD.1));
        format!("--size {}x{} is over what this graphics device can paint, at most {w}x{h}", size.0, size.1)
    })
}

/// `src` of `dim`, each `s` by `s` block averaged into one pixel.
fn downscale(src: &[u8], dim: (u32, u32), s: u32) -> Vec<u8> {
    if s <= 1 {
        return src.to_vec();
    }
    let (w, h) = (dim.0 / s, dim.1 / s);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            for (dy, dx) in (0..s).flat_map(|dy| (0..s).map(move |dx| (dy, dx))) {
                let i = (((y * s + dy) * dim.0 + x * s + dx) * 4) as usize;
                for c in 0..4 {
                    acc[c] += u32::from(src[i + c]);
                }
            }
            out.extend(acc.map(|a| ((a + s * s / 2) / (s * s)) as u8));
        }
    }
    out
}

/// Coverage from the two paintings above which a pixel is taken as fully solid.
const SOLID_ALPHA: f32 = 0.84;

/// One image from the same view painted on white and on black: where the two differ the
/// pixel is partly see-through, and its colour is taken from the black one.
fn matte(on_white: &[u8], on_black: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(on_white.len());
    for (w, b) in on_white.chunks_exact(4).zip(on_black.chunks_exact(4)) {
        let diff: i32 = (0..3).map(|c| i32::from(w[c]) - i32::from(b[c])).sum();
        let raw = (1.0 - diff as f32 / 765.0).clamp(0.0, 1.0);
        // haze and ambient light follow the background a little: a surface that differs by
        // less than this between the two paintings is solid, not see-through
        let a = if raw >= SOLID_ALPHA { 1.0 } else { raw };
        if a < 0.004 {
            out.extend([0, 0, 0, 0]);
        } else {
            out.extend((0..3).map(|c| (f32::from(b[c]) / raw.max(0.004)).round().clamp(0.0, 255.0) as u8));
            out.push((a * 255.0).round() as u8);
        }
    }
    out
}

/// The orbit camera looking from `eye` at `target` (scene metres).
fn aim(cam: &mut OrbitCamera, eye: Vec3, target: Vec3) {
    let d = eye - target;
    let len = d.length().max(0.05);
    cam.target = target;
    cam.distance = len;
    cam.yaw = d.y.atan2(d.x);
    cam.pitch = (d.z / len).clamp(-1.0, 1.0).asin();
}

/// The 3D camera of a shot: `--camera` or the south-west 3/4 view, turned by `turn` radians.
fn camera_for(look: &Look, b: &Aabb, aspect: f32, elevation: f64, turn: f32) -> OrbitCamera {
    let mut c = camera_sw(b, aspect);
    if let Some((eye, target)) = look.camera {
        let scene = |p: [f64; 3]| Vec3::new(p[0] as f32, p[1] as f32, (p[2] - elevation) as f32);
        aim(&mut c, scene(eye), target.map_or((b.min + b.max) * 0.5, scene));
    }
    c.yaw += turn;
    c
}

/// The plan level: `pick` is a level name or a storey number counted from the ground floor
/// (0 ground, 1 the next one up, -1 the first basement); none picks the ground floor, the
/// lowest level at or above elevation 0.
pub fn plan_level(ed: &Editor, pick: Option<&str>) -> Result<i64, String> {
    let mut lv = ed.levels();
    if lv.is_empty() {
        return Err("the project has no levels".into());
    }
    lv.sort_by(|a, b| a.2.total_cmp(&b.2));
    let ground = lv.iter().position(|l| l.2 >= -0.05).unwrap_or(0);
    let Some(p) = pick.map(str::trim) else {
        return Ok(lv[ground].0);
    };
    if let Some(l) = lv.iter().find(|l| l.1.eq_ignore_ascii_case(p)) {
        return Ok(l.0);
    }
    let names = || lv.iter().map(|l| l.1.as_str()).collect::<Vec<_>>().join(", ");
    let n: i64 = p
        .parse()
        .map_err(|_| format!("--level {p}: no such level; levels: {}", names()))?;
    usize::try_from(ground as i64 + n)
        .ok()
        .and_then(|i| lv.get(i))
        .map(|l| l.0)
        .ok_or_else(|| format!("--level {p}: out of range; levels: {}", names()))
}

/// A section through the plan extent `[x0, y0, x1, y1]` along its long side at mid-depth,
/// looking north (or east when the building is deeper than wide), reaching past the far side.
pub fn long_section(bb: [f64; 4]) -> Option<SectionSpec> {
    let (cx, cy) = ((bb[0] + bb[2]) / 2.0, (bb[1] + bb[3]) / 2.0);
    let (a, b, far) = if bb[2] - bb[0] >= bb[3] - bb[1] {
        (
            v2(bb[0] - MARGIN, cy),
            v2(bb[2] + MARGIN, cy),
            v2(cx, bb[3] + MARGIN),
        )
    } else {
        (
            v2(cx, bb[3] + MARGIN),
            v2(cx, bb[1] - MARGIN),
            v2(bb[2] + MARGIN, cy),
        )
    };
    sec::spec_from("A-A", a, b, Some(far))
}

/// Perspective 3/4 view from the south-west framing the whole box.
pub fn camera_sw(b: &Aabb, aspect: f32) -> OrbitCamera {
    let mut c = OrbitCamera::default();
    c.yaw = YAW_DEG.to_radians();
    c.pitch = PITCH_DEG.to_radians();
    c.ortho = false;
    c.fit(b, aspect);
    c
}

/// Spread of the luminance (standard deviation, 0..255): near 0 for a blank image.
pub fn luma_spread(rgba: &[u8]) -> f64 {
    let n = (rgba.len() / 4).max(1) as f64;
    let (mut s, mut s2) = (0.0, 0.0);
    for p in rgba.chunks_exact(4) {
        let y = 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64;
        s += y;
        s2 += y * y;
    }
    let m = s / n;
    (s2 / n - m * m).max(0.0).sqrt()
}

/// `src` (`dim`) centred into `want`: cropped where larger, where smaller the edge pixels are
/// repeated (the margin continues the view's own background, whatever `--bg` made it).
fn fit_into(src: &[u8], dim: (u32, u32), want: (u32, u32)) -> Vec<u8> {
    if dim == want || dim.0 == 0 || dim.1 == 0 {
        return src.to_vec();
    }
    let mut out = vec![255u8; (want.0 * want.1 * 4) as usize];
    let (dx, dy) = (
        (dim.0 as i64 - want.0 as i64) / 2,
        (dim.1 as i64 - want.1 as i64) / 2,
    );
    for y in 0..want.1 as i64 {
        let sy = (y + dy).clamp(0, dim.1 as i64 - 1);
        for x in 0..want.0 as i64 {
            let sx = (x + dx).clamp(0, dim.0 as i64 - 1);
            let s = ((sy * dim.0 as i64 + sx) * 4) as usize;
            let d = ((y * want.0 as i64 + x) * 4) as usize;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

/// Pixels of `r` out of a `dim` frame.
pub(crate) fn crop(px: &[u8], dim: (u32, u32), r: egui::Rect) -> (Vec<u8>, (u32, u32)) {
    let (x0, y0) = (r.min.x.max(0.0).round() as u32, r.min.y.max(0.0).round() as u32);
    let w = (r.width().round() as u32).min(dim.0.saturating_sub(x0));
    let h = (r.height().round() as u32).min(dim.1.saturating_sub(y0));
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y0 + h {
        let s = ((y * dim.0 + x0) * 4) as usize;
        out.extend_from_slice(&px[s..s + (w * 4) as usize]);
    }
    (out, (w, h))
}

pub(crate) struct Timed {
    pub(crate) rgba: Vec<u8>,
    first_ms: f64,
    steady_ms: f64,
}

type Step<'a> = &'a mut dyn FnMut(&mut EditorApp, egui::Rect);

/// `frames` frames of the app at `dim`; the pixels of the last one and its canvas rectangle.
/// `done` frames were painted on `ctx` before: its clock goes on from there, a clock that went
/// back would replay the panel animations and slide the hidden chrome into the picture.
fn paint(
    rs: &RenderState,
    app: &mut EditorApp,
    ctx: &egui::Context,
    dim: (u32, u32),
    (done, frames): (usize, usize),
    step: Step<'_>,
) -> (Vec<u8>, Option<egui::Rect>) {
    let mut seen = None;
    let (t0, mods) = (done as f64 * 0.016, egui::Modifiers::NONE);
    let none = |_: &egui::Context, _: usize| vec![];
    let px = shot::frame_ev_at(rs, ctx, dim, 1.0, frames, t0, mods, none, |c, _| {
        if let Some(r) = seen {
            step(app, r);
        }
        // a report image shows the model, not the notes of loading it
        app.sh.toasts.live.clear();
        app.ui(c, Some(rs));
        // below the strip of view and assistant tabs: the picture is the view alone
        seen = crate::ai::session::view_rect().map(below_tabs);
    });
    (px, seen)
}

/// Paints the app until the canvas is `want`, sets the view each frame through `step` (with
/// the canvas rectangle), and returns the canvas of the last steady frame.
pub(crate) fn capture(rs: &RenderState, app: &mut EditorApp, want: (u32, u32), step: Step<'_>) -> Result<Timed, String> {
    capture_smooth(rs, app, want, 1, step)
}

/// The sub-pixel shifts of an `s` by `s` grid: the centres of the cells of one pixel.
fn nudges(s: u32) -> Vec<(f32, f32)> {
    let at = |i: u32| (i as f32 + 0.5) / s as f32 - 0.5;
    (0..s).flat_map(|y| (0..s).map(move |x| (at(x), at(y)))).collect()
}

/// Channel sums of pictures of one size.
fn mean(sum: &[u32], n: u32) -> Vec<u8> {
    sum.iter().map(|v| ((v + n / 2) / n) as u8).collect()
}

#[cfg(not(feature = "gui"))]
fn nudge(rs: &RenderState, _: (f32, f32)) {
    match *rs {}
}

#[cfg(feature = "gui")]
fn nudge(rs: &RenderState, to: (f32, f32)) {
    if let Some(r) = rs.renderer.write().callback_resources.get_mut::<ddc_render::Renderer>() {
        r.set_nudge(to.0, to.1);
    }
}

/// As [`capture`]; with `smooth` above 1 the picture is the mean of `smooth * smooth` frames of
/// the same size, each shifted by a part of a pixel.
fn capture_smooth(rs: &RenderState, app: &mut EditorApp, want: (u32, u32), smooth: u32, step: Step<'_>) -> Result<Timed, String> {
    let _one = crate::ai::render_off::one_picture();
    let _quiet = crate::ai::render_off::CaptureGuard::on();
    // the canvas alone, as the agent's pictures: without chrome it fills the window at any size
    let clean = std::mem::replace(&mut app.chrome.fold.clean, true);
    let _ = shot::take_failure();
    // a saved picture draws every edge line, the live view may not
    crate::shot::all_edges(rs, true);
    let r = capture_clean(rs, app, want, smooth, step);
    crate::shot::all_edges(rs, false);
    app.chrome.fold.clean = clean;
    match shot::take_failure() {
        Some(e) => Err(format!("offscreen rendering failed: {e}")),
        None => r,
    }
}

fn capture_clean(rs: &RenderState, app: &mut EditorApp, want: (u32, u32), smooth: u32, step: Step<'_>) -> Result<Timed, String> {
    let big = (want.0 + PAD.0, want.1 + PAD.1);
    let (_, probe) = paint(rs, app, &egui::Context::default(), big, (0, 3), &mut *step);
    let probe = probe.ok_or("the view has no canvas")?;
    let mut dim = (
        want.0 + big.0.saturating_sub(probe.width().round() as u32),
        want.1 + big.1.saturating_sub(probe.height().round() as u32),
    );
    // panels need not keep their width when the window shrinks: correct until the canvas is `want`
    for _ in 0..4 {
        let (_, r) = paint(rs, app, &egui::Context::default(), dim, (0, 3), &mut *step);
        let Some(off) = r.and_then(|r| crate::ai::render_off::canvas_off(r, want)) else { break };
        dim = (crate::ai::render_off::shifted(dim.0, off.0), crate::ai::render_off::shifted(dim.1, off.1));
    }
    let ctx = egui::Context::default();
    // the first image carries pipeline compiles and the first upload: timed apart from the
    // steady frames, the median of single painted frames (readback included)
    let t = Instant::now();
    let (mut px, mut seen) = paint(rs, app, &ctx, dim, (0, 8), &mut *step);
    let first_ms = ms(t.elapsed().as_secs_f64() * 1000.0);
    let mut steady = Vec::with_capacity(STEADY_FRAMES);
    for i in 0..STEADY_FRAMES {
        // symbols and refinements built in the background land in the saved frame
        let span = crate::shot_timing::span("settle.sleep");
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(span);
        let t = Instant::now();
        (px, seen) = paint(rs, app, &ctx, dim, (8 + i, 1), &mut *step);
        steady.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    if smooth > 1 {
        let mut sum = vec![0u32; px.len()];
        let shifts = nudges(smooth);
        for (i, &to) in shifts.iter().enumerate() {
            nudge(rs, to);
            (px, seen) = paint(rs, app, &ctx, dim, (8 + STEADY_FRAMES + i, 1), &mut *step);
            sum.iter_mut().zip(&px).for_each(|(s, p)| *s += u32::from(*p));
        }
        nudge(rs, (0.0, 0.0));
        px = mean(&sum, shifts.len() as u32);
    }
    let r = seen.ok_or("the view has no canvas")?;
    let (c, cdim) = crop(&px, dim, r);
    if cdim.0 == 0 || cdim.1 == 0 {
        return Err("empty view".into());
    }
    Ok(Timed {
        rgba: fit_into(&c, cdim, want),
        first_ms,
        steady_ms: ms(median(&mut steady)),
    })
}

/// The view panel without its strip of view and assistant tabs.
pub(crate) fn below_tabs(mut r: egui::Rect) -> egui::Rect {
    r.min.y = (r.min.y + crate::shell::panels::view_tabs_h()).min(r.max.y);
    r
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn ms(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// One image of `s` from the loaded app at `size`; `info` gets what the image shows.
/// Opens the saved 3D view `name` (case-insensitive) as the window does and returns its camera;
/// none by that name lists the ones the project has.
pub fn restore_saved(app: &mut EditorApp, name: &str) -> Result<OrbitCamera, String> {
    let views = app.ed.model.view3ds().map_err(|e| e.to_string())?;
    let Some((id, _)) = views.iter().find(|(_, s)| s.name.eq_ignore_ascii_case(name)) else {
        let have = if views.is_empty() {
            "none".to_string()
        } else {
            views.iter().map(|(_, s)| s.name.as_str()).collect::<Vec<_>>().join(", ")
        };
        return Err(format!("--view {name}: no such saved 3D view; the project has: {have}"));
    };
    crate::view3d::saved::apply(app, crate::view3d::Action::Restore(*id));
    app.ed.status = None;
    Ok(app.view.camera.clone())
}

/// `--hide-cat`: the categories are hidden in the 3D view the way "hide category" does it,
/// after a saved view has been opened (which clears any temporary hiding).
fn hide_in_view(app: &mut EditorApp, look: &Look) {
    if let Some(s) = &look.shown {
        s.apply(app);
    }
    if !look.hide.is_empty() {
        app.view.nav.temp = Some(crate::view3d::TempCats::Hide(look.hide.iter().cloned().collect()));
    }
}

/// Starts the line that names a linked model changed since the window loaded it.
pub(crate) const LINK_CHANGED: &str = "link-changed: ";

/// How long one linked model may load for a picture before the program gives up.
const LINK_LIMIT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// Calls `step` until nothing is left (`None`); an error once its count stands still for `limit`.
fn until_loaded(limit: std::time::Duration, mut step: impl FnMut() -> Option<(usize, usize)>) -> Result<(), String> {
    let (mut last, mut since) = (None, Instant::now());
    while let Some(now) = step() {
        if last != Some(now) {
            (last, since) = (Some(now), Instant::now());
        } else if since.elapsed() >= limit {
            return Err(format!("linked models: {} of {} loaded, the next one took over {} s", now.0, now.1, limit.as_secs()));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

/// Frames until the linked models of the project are in the scene; one that cannot be read is
/// left out, as in the window.
pub(crate) fn load_links(rs: &RenderState, app: &mut EditorApp) -> Result<(), String> {
    if !app.ed.model.links().is_ok_and(|l| l.iter().any(|l| l.visible)) {
        return Ok(());
    }
    let ctx = egui::Context::default();
    let mut done = 0;
    until_loaded(LINK_LIMIT, || {
        paint(rs, app, &ctx, (640, 480), (done, 1), &mut |_, _| {});
        done += 1;
        app.links.progress()
    })
}

fn paint_one(
    rs: &RenderState,
    app: &mut EditorApp,
    s: Shot,
    fa: &Frame,
    level: i64,
    turn: f32,
    info: &mut serde_json::Map<String, Value>,
) -> Result<Timed, String> {
    let size = fa.size;
    let asked = if s == Shot::View3d { 1 } else { fa.look.supersample };
    let ss = fitting_supersample(size, asked, shot::max_side(rs))?;
    if ss < asked {
        info.insert("supersample".into(), json!(ss));
    }
    let big = (size.0 * ss, size.1 * ss);
    let grab = |t: Result<Timed, String>| {
        t.map(|mut t| {
            let _span = crate::shot_timing::span("downscale");
            t.rgba = downscale(&t.rgba, big, ss);
            t
        })
    };
    match s {
        Shot::Plan => {
            app.section = None;
            app.view3d = false;
            app.ed.set_level(level);
            let name = app.ed.levels().into_iter().find(|l| l.0 == level).map(|l| l.1);
            info.insert("plan_level".into(), json!(name));
            grab(capture(rs, app, big, &mut |app, r| {
                app.plan.fit_in(&app.ed, r.size());
            }))
        }
        Shot::View3d => {
            app.section = None;
            app.view3d = true;
            let saved = saved_view_name(&fa.view).map(|n| restore_saved(app, n)).transpose()?;
            if let Some(st) = fa.look.style {
                crate::gfx_ui::pin_style(app, st);
            }
            let look = &fa.look;
            hide_in_view(app, look);
            app.view.sun = look.sun;
            app.view.sky = look.sky;
            app.view.render_words = look.render.clone();
            load_links(rs, app)?;
            if let Some(s) = &look.shown {
                let changed = s.apply_links(app);
                if !changed.is_empty() {
                    // the window that asked for the picture reads these lines
                    changed.iter().for_each(|name| eprintln!("{LINK_CHANGED}{name}"));
                    info.insert("links_changed".into(), json!(changed));
                }
            }
            let elevation = app.ed.elevation;
            // the realistic style already gathers shifted samples over its still frames
            let smooth = match app.view.nav.style {
                ddc_render::VisualStyle::Realistic => 1,
                _ => look.supersample,
            };
            let mut go = |paper: Color32| {
                let mut pose = |app: &mut EditorApp, r: egui::Rect| {
                    let aspect = r.width() / r.height().max(1.0);
                    // the saved eye turns about its own target; `--camera` still overrides it
                    if let (Some(cam), None) = (&saved, look.camera) {
                        app.view.camera = cam.clone();
                        app.view.camera.yaw += turn;
                    } else if let Some(b) = app.scene.bounds {
                        app.view.camera = camera_for(look, &b, aspect, elevation, turn);
                    }
                };
                grab(on_paper(paper, || capture_smooth(rs, app, big, smooth, &mut pose)))
            };
            let bg = look.bg.unwrap_or(Bg::White);
            if bg == Bg::Transparent {
                let mut times = None;
                let rgba = cut(|paper| {
                    let t = go(paper)?;
                    times.get_or_insert((t.first_ms, t.steady_ms));
                    Ok::<_, String>(t.rgba)
                })?;
                let (first_ms, steady_ms) = times.unwrap_or_default();
                Ok(Timed { rgba, first_ms, steady_ms })
            } else {
                go(bg.paper())
            }
        }
        Shot::Named => {
            app.view3d = false;
            open_named(app, &fa.view, true)?;
            app.sview.refit();
            grab(capture(rs, app, big, &mut |_, _| {}))
        }
        Shot::Section => {
            let bb = app
                .ed
                .model
                .plan_bbox()
                .map_err(|e| e.to_string())?
                .ok_or("nothing to cut: the project has no elements")?;
            let spec = long_section(bb).ok_or("the building has no extent to cut")?;
            let id = app.ed.add_view(&spec).ok_or("the section view was not added")?;
            app.ed.status = None;
            app.ed.status_sev = None;
            app.open_view(id);
            app.sview.refit();
            info.insert(
                "section".into(),
                json!({"name": spec.name, "a": [spec.a.0, spec.a.1], "b": [spec.b.0, spec.b.1], "depth": spec.depth}),
            );
            grab(capture(rs, app, big, &mut |_, _| {}))
        }
    }
}

/// The note for a section shot of a model with nothing to cut (no element has a plan extent):
/// the shot is skipped, the run goes on.
pub fn section_skip(plan_bbox: Option<[f64; 4]>) -> Option<Value> {
    match plan_bbox {
        Some(_) => None,
        None => Some(json!({"step": "--view section", "why": "nothing to cut: the project has no elements"})),
    }
}

/// `<stem>_007.png` for frame 7 of a turntable written for `out`; wide enough for `n` frames.
pub fn turn_path(out: &Path, f: u32, n: u32) -> PathBuf {
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let w = (n - 1).to_string().len().max(3);
    out.with_file_name(format!("{stem}_{f:0w$}.png"))
}

/// The images `fa.view` asks for, written next to `--screenshot`; returns the report's
/// `render` object (without the device timings the caller adds).
pub fn render(l: Loaded, fa: &FileArgs, rs: &RenderState, backend: String) -> Result<Value, String> {
    let out = fa.screenshot.clone().ok_or("no --screenshot path")?;
    let level = plan_level(&l.ed, fa.level.as_deref())?;
    let span = crate::shot_timing::span("app.init");
    let (rs, mut app) = {
        let _one = crate::ai::render_off::one_picture();
        let rs = shot::own_renderer(rs);
        let app = EditorApp::new(l.ed, Some(&rs), backend);
        (rs, app)
    };
    let rs = &rs;
    drop(span);
    // the window's language rule: `--lang`, the saved choice, the system language
    let argv: Vec<String> = std::env::args().collect();
    app.apply_start_lang(&argv, &crate::prefs::Prefs::load(), crate::shell::settings_win::system_lang());
    app.plan.drawings = l.drawings;
    app.prefs.theme = "light".into();
    app.ed.status = None;
    let mut info = serde_json::Map::new();
    let mut pngs = vec![];
    let mut timing = serde_json::Map::new();
    let mut skipped = vec![];
    let one = Frame { out, view: fa.view.clone(), size: fa.size, look: fa.look.clone() };
    let list = if fa.shots.is_empty() { std::slice::from_ref(&one) } else { &fa.shots };
    // what a saved view or a frame's own look leaves behind, put back before the next frame
    let start = (app.view.nav.style, app.view.gfx.pin(), app.view.camera.clone(), app.ed.level);
    for (n, frame) in list.iter().enumerate() {
    let fa = frame;
    let began = Instant::now();
    if n > 0 {
        app.view.nav.style = start.0;
        app.view.gfx.set_pin(&start.1);
        app.view.camera = start.2.clone();
        app.ed.set_level(start.3);
        (app.view.section_box, app.view.section_plane, app.view.free) = (None, None, None);
        app.view.turn = 0.0;
        app.view.boxed.clear();
        // the words of the frame before: the view reads its own settings again
        app.view.render_words = None;
        app.view.nav.reread_view();
        app.view.nav.set_view_hidden(Default::default());
        app.view.nav.current = None;
        app.view.nav.temp = None;
    }
    for &s in shots(&fa.view) {
        if s == Shot::Section {
            let bb = app.ed.model.plan_bbox().map_err(|e| e.to_string())?;
            if let Some(note) = section_skip(bb) {
                eprintln!("note: {} skipped: {}", note["step"].as_str().unwrap_or(""), note["why"].as_str().unwrap_or(""));
                skipped.push(note);
                continue;
            }
        }
        // a turntable is a numbered set of 3D frames; every other image is one file
        let turns = fa.look.turntable.filter(|_| s == Shot::View3d).unwrap_or(0);
        let k = match s {
            Shot::Plan => "plan",
            Shot::View3d => "view3d",
            Shot::Section => "section",
            Shot::Named => "view",
        };
        for f in 0..turns.max(1) {
            let base = out_path(&fa.out, &fa.view, s);
            let path = if turns > 0 { turn_path(&base, f, turns) } else { base };
            let turn = std::f32::consts::TAU * f as f32 / turns.max(1) as f32;
            let t = paint_one(rs, &mut app, s, fa, level, turn, &mut info)?;
            shot::save_png(&path, fa.size, &t.rgba)?;
            pngs.push(path.display().to_string());
            timing.insert(format!("{k}_frame_ms"), json!(t.steady_ms));
            timing.insert(format!("{k}_first_ms"), json!(t.first_ms));
        }
    }
    if list.len() > 1 {
        eprintln!("shot {}/{}: {} in {:.1} s", n + 1, list.len(), fa.out.display(), began.elapsed().as_secs_f64());
    }
    }
    let mut v = json!({
        "size": [fa.size.0, fa.size.1], "png": pngs,
        "plan_frame_ms": null, "view3d_frame_ms": null, "section_frame_ms": null,
        "plan_first_ms": null, "view3d_first_ms": null, "section_first_ms": null,
        "skipped": skipped,
    });
    if let Some(m) = v.as_object_mut() {
        m.extend(timing);
        m.extend(info);
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::plan::{compile_one, CompileCx, PlanOp};
    use crate::ai::project_plan::ProjectOp;

    #[test]
    fn supersampling_gives_way_to_the_size_the_device_can_paint() {
        assert_eq!(fitting_supersample((1600, 1000), 2, 8192), Ok(2));
        assert_eq!(fitting_supersample((3700, 2200), 2, 8192), Ok(1), "3700 px at 2x is past 8192");
        assert_eq!(fitting_supersample((2000, 1000), 4, 8192), Ok(3));
        let e = fitting_supersample((9000, 1000), 2, 8192).unwrap_err();
        assert!(e.contains("9000x1000") && e.contains("7292x7592"), "{e}");
    }

    #[test]
    fn views_and_paths() {
        let out = Path::new("d/o.png");
        assert_eq!(shots("all"), &[Shot::Plan, Shot::View3d, Shot::Section]);
        assert_eq!(out_path(out, "all", Shot::Plan), Path::new("d/o.png"));
        assert_eq!(out_path(out, "all", Shot::Section), Path::new("d/o_section.png"));
        assert_eq!(out_path(out, "both", Shot::View3d), Path::new("d/o_3d.png"));
        assert_eq!(out_path(out, "section", Shot::Section), Path::new("d/o.png"));
    }

    #[test]
    fn a_smaller_canvas_is_padded_with_its_own_edge_not_white() {
        // 1x2 black canvas into 3x4: the margin repeats black, nothing turns white
        let src = [0u8, 0, 0, 255, 0, 0, 0, 255];
        let out = fit_into(&src, (1, 2), (3, 4));
        assert!(out.chunks_exact(4).all(|p| p == [0, 0, 0, 255]), "{out:?}");
        assert_eq!(fit_into(&src, (1, 2), (1, 2)), src.to_vec());
    }

    #[test]
    fn named_views_are_found_or_refused() {
        assert!(valid_view("section:1") && valid_view("elevation:S") && valid_view("3d"));
        assert!(!valid_view("elevation:") && !valid_view("roof:1") && !valid_view("sections"));
        assert_eq!(shots("elevation:S"), &[Shot::Named]);
        let list = vec![(7, "A-A".to_string()), (8, "North".to_string()), (9, "South".to_string())];
        assert_eq!(pick_view(&list, "1"), Some(7));
        assert_eq!(pick_view(&list, "S"), Some(9));
        assert_eq!(pick_view(&list, "south"), Some(9));
        assert_eq!(pick_view(&list, "a-a"), Some(7));
        assert_eq!((pick_view(&list, "0"), pick_view(&list, "4"), pick_view(&list, "E")), (None, None, None));
    }

    #[test]
    fn a_missing_view_is_an_error_not_the_plan() {
        let mut app = EditorApp::new(small_project(), None, String::new());
        let e = open_named(&mut app, "section:3", false).unwrap_err();
        assert!(e.contains("--view section:3") && e.contains("no such section"), "{e}");
        let e = open_named(&mut app, "elevation:S", false).unwrap_err();
        assert!(e.contains("no such elevation"), "{e}");
        assert!(open_named(&mut app, "elevation:S", true).is_ok(), "the elevations are made for a file shot");
        assert!(open_named(&mut app, "plan", false).is_ok());
    }

    #[test]
    fn look_flags_parse_and_refuse() {
        let args = |v: &[(&str, &str)]| {
            let v: Vec<(String, String)> = v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
            Look::from_args(&move |f: &str| Ok(v.iter().find(|x| x.0 == f).map(|x| x.1.clone())))
        };
        let l = args(&[("--camera", "10,-20,8:0,0,3"), ("--turntable", "36"), ("--supersample", "2"), ("--bg", "#fff"), ("--style", "xray")]).unwrap();
        assert_eq!(l.camera, Some(([10.0, -20.0, 8.0], Some([0.0, 0.0, 3.0]))));
        assert_eq!((l.turntable, l.supersample, l.bg), (Some(36), 2, Some(Bg::Rgb([255, 255, 255]))));
        assert_eq!(l.style, Some(VisualStyle::XRay));
        assert_eq!(args(&[]).unwrap(), Look { supersample: 1, ..Look::default() });
        assert_eq!(args(&[("--sun", "48,172,15")]).unwrap().sun, ddc_render::sun::SunAt::parse("48,172,15"));
        assert_eq!(args(&[("--sky", "evening")]).unwrap().sky, Some(ddc_render::SkyPreset::Evening));
        for bad in [("--camera", "1,2"), ("--turntable", "1"), ("--supersample", "9"), ("--bg", "red"), ("--style", "nope"), ("--sun", "48,400,15"), ("--sky", "dusk")] {
            assert!(args(&[bad]).unwrap_err().contains(bad.0), "{bad:?}");
        }
        assert_eq!(Bg::parse("Transparent"), Ok(Bg::Transparent));
        let cam = args(&[("--camera", "1,2,3")]).unwrap();
        assert!(cam.check("plan").unwrap_err().contains("--camera"));
        assert!(cam.check("both").is_ok() && Look::default().check("plan").is_ok());
    }

    fn flags(v: &[&str]) -> Vec<String> {
        std::iter::once("ddc-app").chain(["--file", "m.ddc"]).chain(v.iter().copied()).map(String::from).collect()
    }

    #[test]
    fn view_names_hide_cat_and_turntable_parse_and_refuse() {
        assert_eq!(saved_view_name("Front"), Some("Front"));
        assert_eq!(saved_view_name("3d:Sun: east"), Some("Sun: east"));
        assert_eq!(saved_view_name("3d: A "), Some("A"));
        for none in ["plan", "3d", "both", "all", "section", "section:1", "plan:1", "3d:", "3d:  ", ""] {
            assert_eq!(saved_view_name(none), None, "{none}");
        }
        for typo in ["3D", "Plan", " BOTH ", "Section", "ALL"] {
            assert_eq!(saved_view_name(typo), None, "{typo}");
            assert!(!accepts_view(typo), "{typo} fails at parse time, not after the project is read");
        }
        assert_eq!(saved_view_name("3d:Plan"), Some("Plan"));
        assert!(accepts_view("Front") && accepts_view("3d:Front") && accepts_view("elevation:S"));
        assert!(!accepts_view("plan:1") && !accepts_view("section:"));
        assert_eq!(shots("Front"), &[Shot::View3d]);
        assert_eq!(shots("3d:Front"), &[Shot::View3d]);
        assert_eq!(hide_cats("pipe, Duct,ducts,walls").unwrap(), ["mep", "wall"]);
        assert_eq!(hide_cats("slab,roof,column,stairs,comp").unwrap(), ["floor", "roof", "structure", "stair", "other"]);
        assert_eq!(hide_cats("roof,other").unwrap(), ["roof", "other", "stair", "structure"]);
        assert!(hide_cats("pipe,teapot").unwrap_err().contains("--hide-cat teapot"));
        assert!(hide_cats(" , ").unwrap_err().contains("comma list"));

        let fa = crate::headless_file::parse(&flags(&[
            "--screenshot", "o.png", "--view", "Front", "--hide-cat", "pipe,duct", "--turntable", "4", "--sun", "48,172,15",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!((fa.view.as_str(), fa.look.turntable, fa.look.hide.as_slice()), ("Front", Some(4), ["mep".to_string()].as_slice()));
        assert!(fa.look.sun.is_some());
        let e = crate::headless_file::parse(&flags(&["--view", "plan:1"])).err().unwrap();
        assert!(e.contains("saved 3D view"), "{e}");
        let e = crate::headless_file::parse(&flags(&["--hide-cat", "teapot"])).err().unwrap();
        assert!(e.contains("--hide-cat"), "{e}");
        let e = crate::headless_file::parse(&flags(&["--hide-cat"])).err().unwrap();
        assert!(e.contains("--hide-cat"), "{e}");
        // 3D-only flags are not dropped quietly on a plan
        let e = crate::headless_file::parse(&flags(&["--view", "plan", "--hide-cat", "pipe"])).err().unwrap();
        assert!(e.contains("--hide-cat") && e.contains("3D"), "{e}");
    }

    #[test]
    fn a_linked_model_that_never_ends_loading_ends_the_picture() {
        let limit = std::time::Duration::from_millis(120);
        let e = until_loaded(limit, || Some((1, 3))).unwrap_err();
        assert!(e.contains("1 of 3"), "{e}");
        // one after the other may take longer together than the limit of one
        let mut left = 8;
        let slow = || {
            left -= 1;
            (left > 0).then_some((8 - left, 8))
        };
        assert_eq!(until_loaded(limit * 2, slow), Ok(()));
    }

    #[test]
    fn a_saved_view_is_restored_by_name_and_hide_cat_hides_in_3d() {
        let mut ed = small_project();
        let mut spec = ddc_model::View3dSpec { name: "Front Day".into(), style: "shaded".into(), ..Default::default() };
        spec.camera.target = [12.0, 7.0, 3.0];
        spec.camera.yaw = 0.5;
        spec.camera.distance = 40.0;
        ed.model.add_view3d(&spec).unwrap();
        let mut app = EditorApp::new(ed, None, String::new());
        let cam = restore_saved(&mut app, "front day").unwrap();
        assert!((cam.yaw - 0.5).abs() < 1e-6 && (cam.distance - 40.0).abs() < 1e-4, "{cam:?}");
        assert!(app.view3d, "the 3D view is open");
        let e = restore_saved(&mut app, "Back").unwrap_err();
        assert!(e.contains("--view Back") && e.contains("Front Day"), "{e}");
        // hiding: the coverage of the category goes to nothing, the others stay
        assert!(app.view.nav.cat_visible("mep") && app.view.nav.cat_visible("wall"));
        let look = Look { hide: hide_cats("pipe,duct").unwrap(), ..Look::default() };
        hide_in_view(&mut app, &look);
        assert!(!app.view.nav.cat_visible("mep") && app.view.nav.cat_visible("wall"));
        // opening a saved view clears temporary hiding; the order in `paint_one` re-applies it
        restore_saved(&mut app, "Front Day").unwrap();
        assert!(app.view.nav.cat_visible("mep"));
        // a project without saved views says so
        let mut none = EditorApp::new(small_project(), None, String::new());
        assert!(restore_saved(&mut none, "x").unwrap_err().contains("the project has: none"));
    }

    #[test]
    fn a_saved_view_with_hidden_categories_and_a_turntable_render_to_numbered_images() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = std::env::temp_dir().join(format!("ddc_cli206_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shoot = |extra: &[&str], name: &str| -> Vec<Vec<u8>> {
            let mut ed = small_project();
            let spec = ddc_model::View3dSpec { name: "Front Day".into(), style: "shaded".into(), ..Default::default() };
            ed.model.add_view3d(&spec).unwrap();
            let out = dir.join(name);
            let mut v = vec!["--screenshot", out.to_str().unwrap(), "--size", "200x120", "--view", "Front Day"];
            v.extend_from_slice(extra);
            let fa = crate::headless_file::parse(&flags(&v)).unwrap().unwrap();
            let l = Loaded { ed, drawings: crate::drawing::Drawings::new() };
            let r = render(l, &fa, &rs, "test".into()).unwrap();
            r["png"].as_array().unwrap().iter().map(|p| std::fs::read(p.as_str().unwrap()).unwrap()).collect()
        };
        let plain = shoot(&[], "a.png");
        assert_eq!(plain.len(), 1);
        let hidden = shoot(&["--hide-cat", "wall,slab,col,beam,roof,comp,door,window,curtain,mep,other"], "b.png");
        assert_ne!(plain[0], hidden[0], "hiding every category changed nothing");
        let turn = shoot(&["--turntable", "3", "--sun", "48,172,15"], "c.png");
        assert_eq!(turn.len(), 3);
        for i in 0..3 {
            assert!(dir.join(format!("c_{i:03}.png")).exists());
        }
        assert_ne!(turn[0], turn[1], "the camera did not turn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_words_light_the_still_and_can_take_the_painted_ground_away() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = std::env::temp_dir().join(format!("ddc_render_words_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shoot = |words: Option<&str>, name: &str| -> Vec<u8> {
            let out = dir.join(name);
            let mut v = vec!["--screenshot", out.to_str().unwrap(), "--size", "200x120", "--view", "3d", "--style", "realistic", "--sky", "noon"];
            if let Some(w) = words {
                v.extend_from_slice(&["--render", w]);
            }
            let fa = crate::headless_file::parse(&flags(&v)).unwrap().unwrap();
            let l = Loaded { ed: small_project(), drawings: crate::drawing::Drawings::new() };
            render(l, &fa, &rs, "test".into()).unwrap();
            let png = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).unwrap()));
            let mut reader = png.read_info().unwrap();
            let mut px = vec![0; reader.output_buffer_size()];
            reader.next_frame(&mut px).unwrap();
            px
        };
        let sum = |px: &[u8]| -> u64 { px.iter().map(|&v| u64::from(v)).sum() };
        let plain = shoot(None, "a.png");
        let off = shoot(Some("ground=off"), "b.png");
        let changed = plain.chunks(4).zip(off.chunks(4)).filter(|(a, b)| a != b).count();
        assert!(changed > plain.len() / 40, "the ground stayed: {changed} pixels differ");
        let dark = shoot(Some("ev=-3"), "c.png");
        assert!(sum(&dark) < sum(&plain), "ev=-3 did not darken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_help_names_the_view_name_hide_cat_turntable_and_generate() {
        let h = crate::headless_file::HELP;
        for w in ["<name>", "saved 3D", "by its name", "--hide-cat LIST", "--turntable <n>", "stays fixed", "--generate <spec.json>", "stderr"] {
            assert!(h.contains(w), "{w}");
        }
    }

    #[test]
    fn supersampling_averages_and_a_matte_finds_the_alpha() {
        // 2x2 block of black and white pixels averages to grey
        let px: Vec<u8> = [[0, 0, 0, 255], [255, 255, 255, 255], [255, 255, 255, 255], [0, 0, 0, 255]].concat();
        assert_eq!(downscale(&px, (2, 2), 2), vec![128, 128, 128, 255]);
        assert_eq!(downscale(&px, (2, 2), 1), px);
        // opaque red, a half see-through red, and empty
        let white = [255, 0, 0, 255, 255, 128, 128, 255, 255, 255, 255, 255];
        let black = [255, 0, 0, 255, 128, 0, 0, 255, 0, 0, 0, 255];
        let m = matte(&white, &black);
        assert_eq!(&m[0..4], &[255, 0, 0, 255]);
        assert!(m[7] > 120 && m[7] < 135 && m[4] == 255, "{m:?}");
        assert_eq!(&m[8..12], &[0, 0, 0, 0]);
        // a lit wall that haze tints by a few levels between the two paintings stays solid
        let m = matte(&[191, 188, 184, 255], &[182, 180, 176, 255]);
        assert_eq!(m[3], 255, "{m:?}");
        assert!(m[0] >= 182 && m[0] <= 195);
    }

    #[test]
    fn a_turntable_is_numbered_and_the_camera_turns() {
        assert_eq!(turn_path(Path::new("d/o.png"), 7, 36), Path::new("d/o_007.png"));
        assert_eq!(turn_path(Path::new("o.png"), 7, 2000), Path::new("o_0007.png"));
        let b = Aabb { min: Vec3::new(0.0, 0.0, 0.0), max: Vec3::new(10.0, 10.0, 6.0) };
        let look = Look { camera: Some(([30.0, 5.0, 5.0], Some([5.0, 5.0, 3.0]))), ..Look::default() };
        let c = camera_for(&look, &b, 1.5, 1.0, 0.0);
        assert!((c.eye() - Vec3::new(30.0, 5.0, 4.0)).length() < 1e-3 && (c.target - Vec3::new(5.0, 5.0, 2.0)).length() < 1e-4);
        let t = camera_for(&look, &b, 1.5, 1.0, 1.0);
        assert!((t.yaw - c.yaw - 1.0).abs() < 1e-6 && (t.distance - c.distance).abs() < 1e-6);
    }

    #[test]
    fn the_section_runs_along_the_long_side() {
        let wide = long_section([0.0, 0.0, 40.0, 12.0]).unwrap();
        assert_eq!((wide.a.1, wide.b.1), (6.0, 6.0));
        assert!(wide.a.0 < 0.0 && wide.b.0 > 40.0);
        // looks north, past the far wall
        assert!(sec::look(&wide).y > 0.99 && wide.depth > 6.0);
        let deep = long_section([0.0, 0.0, 10.0, 30.0]).unwrap();
        assert_eq!((deep.a.0, deep.b.0), (5.0, 5.0));
        assert!(sec::look(&deep).x > 0.99 && deep.depth > 5.0);
    }

    #[test]
    fn a_shot_is_the_view_without_the_tab_strip() {
        let r = below_tabs(egui::Rect::from_min_max(egui::pos2(0.0, 10.0), egui::pos2(100.0, 400.0)));
        assert_eq!(r.min.y, 10.0 + crate::shell::panels::view_tabs_h());
        assert_eq!(r.max.y, 400.0);
    }

    #[test]
    fn a_section_with_nothing_to_cut_is_a_skip_note() {
        assert!(section_skip(Some([0.0, 0.0, 1.0, 1.0])).is_none());
        let n = section_skip(None).unwrap();
        assert_eq!(n["step"], json!("--view section"));
        let mut rep = serde_json::Map::new();
        rep.insert("skipped".into(), json!([{"step": "--export-sheets"}]));
        crate::headless_file::merge_skipped(&mut rep, &json!({"skipped": [n]}));
        assert_eq!(rep["skipped"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_shot_list_takes_the_command_line_as_defaults() {
        let dir = std::env::temp_dir().join(format!("ddc_shot_list_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("list.json");
        let line = |name: &str| -> Result<Option<String>, String> { Ok(match name { "--view" => Some("3d".into()), "--size" => Some("320x200".into()), _ => None }) };
        let shot = dir.join("base.png");
        std::fs::write(&list, r#"[{}, {"out":"b.png","size":"100x80","supersample":2,"camera":"1,2,3"}]"#).unwrap();
        let f = frames(&list, &shot, &line).unwrap();
        assert_eq!((f[0].out.clone(), f[0].size, f[0].look.supersample), (dir.join("base_001.png"), (320, 200), 1));
        assert_eq!((f[1].out.clone(), f[1].size, f[1].look.supersample), (dir.join("b.png"), (100, 80), 2));
        for (text, want) in [("[]", "empty"), (r#"[{"cam":"1,2,3"}]"#, "unknown key"), (r#"[{"out":"a.png"},{"out":"a.png"}]"#, "same file"), (r#"[{"view":"plan","camera":"1,2,3"}]"#, "3D view")] {
            std::fs::write(&list, text).unwrap();
            let e = frames(&list, &shot, &line).unwrap_err();
            assert!(e.contains(want), "{text}: {e}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn listed_frames_look_as_frames_made_one_at_a_time() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = std::env::temp_dir().join(format!("ddc_shot_frames_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("list.json");
        std::fs::write(&list, r#"[{"out":"a.png"},{"out":"b.png","style":"wireframe","hide-cat":"wall","camera":"30,-40,25:0,0,3"},{"out":"c.png"}]"#).unwrap();
        let argv: Vec<String> = ["ddc-app", "--file", "m.ddc", "--screenshot", dir.join("x.png").to_str().unwrap(), "--view", "3d", "--size", "320x200", "--shots", list.to_str().unwrap()]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
        let v = render(Loaded { ed: small_project(), drawings: crate::drawing::Drawings::new() }, &fa, &rs, "test".into()).unwrap();
        assert_eq!(v["png"].as_array().unwrap().len(), 3, "{v}");
        let read = |n: &str| {
            let mut r = png::Decoder::new(std::fs::File::open(dir.join(n)).unwrap()).read_info().unwrap();
            let mut buf = vec![0; r.output_buffer_size()];
            r.next_frame(&mut buf).unwrap();
            buf
        };
        let off = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| u64::from(x.abs_diff(*y))).sum::<u64>() as f64 / a.len() as f64;
        let (a, b, c) = (read("a.png"), read("b.png"), read("c.png"));
        assert!(off(&a, &b) > 2.0, "the second frame has its own look: {}", off(&a, &b));
        assert!(off(&a, &c) < 0.5, "the third frame kept the look of the second: {}", off(&a, &c));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shifts_cover_one_pixel_and_their_mean_rounds() {
        assert_eq!(nudges(1), vec![(0.0, 0.0)]);
        assert_eq!(nudges(2), vec![(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)]);
        assert_eq!(mean(&[10, 1020, 2], 4), vec![3, 255, 1]);
    }

    #[test]
    fn a_supersampled_3d_shot_has_in_between_edge_pixels_at_its_own_size() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = std::env::temp_dir().join(format!("ddc_shot_smooth_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shoot = |ss: &str| {
            let out = dir.join(format!("s{ss}.png"));
            let argv: Vec<String> = ["ddc-app", "--file", "m.ddc", "--screenshot", out.to_str().unwrap(), "--view", "3d", "--size", "320x200", "--style", "wireframe", "--supersample", ss]
                .iter()
                .map(|s| s.to_string())
                .collect();
            let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
            render(Loaded { ed: small_project(), drawings: crate::drawing::Drawings::new() }, &fa, &rs, "test".into()).unwrap();
            let mut r = png::Decoder::new(std::fs::File::open(&out).unwrap()).read_info().unwrap();
            let mut buf = vec![0; r.output_buffer_size()];
            let i = r.next_frame(&mut buf).unwrap();
            assert_eq!((i.width, i.height), (320, 200));
            // the shaded ground has colours of its own, so the steps at the lines are counted
            let luma: Vec<i32> = buf.chunks(4).map(|p| (i32::from(p[0]) + i32::from(p[1]) + i32::from(p[2])) / 3).collect();
            let steps = |over: i32| luma.chunks(320).flat_map(|r| r.windows(2)).filter(|w| (w[0] - w[1]).abs() > over).count();
            (steps(48), steps(24), steps(8), luma.iter().sum::<i32>() as f64 / luma.len() as f64)
        };
        let (hard, soft, off) = (shoot("1"), shoot("3"), shoot("1"));
        let text = format!("steps between neighbours over 48, 24 and 8, mean grey: {hard:?} plain, {soft:?} supersampled, {off:?} with it off\n");
        // not eprintln!: the test harness swallows that of a passing test
        let _ = std::io::Write::write_all(&mut std::io::stderr(), text.as_bytes());
        // measured on the software device: 354 plain, 117 supersampled; mean grey within 0.03
        let softer = |n: usize| n * 2 < hard.0;
        assert!(hard.0 > 100 && softer(soft.0), "{text}");
        assert!(!softer(off.0), "without supersampling the picture must not pass: {text}");
        assert!((soft.3 - hard.3).abs() < 0.2, "a faded or partly blank picture has fewer steps too: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn white_and_noise_spreads() {
        assert!(luma_spread(&[255u8; 400]) < 0.01);
        let mixed: Vec<u8> = (0..100).flat_map(|i| if i % 2 == 0 { [0, 0, 0, 255] } else { [255; 4] }).collect();
        assert!(luma_spread(&mixed) > 100.0);
    }

    /// A small generated office, applied the way the assistant applies a drafted project.
    fn small_project() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        let input = json!({"typology": "office", "floors": 2, "lang": "en", "name": "Shot test"});
        let op = PlanOp::Project(ProjectOp { input, level: ed.level, slot0: 0, pid: "P1".into() });
        let mut slots = std::collections::HashMap::new();
        let sets = crate::ai::sets::Sets::default();
        let mut cx = CompileCx {
            ed: &mut ed,
            slots: &mut slots,
            sets: &sets,
            gens: &[],
            rules: &[],
            declared: Default::default(),
            skips: vec![],
        };
        compile_one(&mut cx, &op).map_err(|e| e.0).unwrap();
        ed
    }

    #[test]
    fn plan_3d_and_section_shots_of_a_generated_project() {
        let ed = small_project();
        assert!(ed.levels().len() >= 2);
        // the ground floor by default; storeys count from it
        let ground = plan_level(&ed, None).unwrap();
        assert_eq!(plan_level(&ed, Some("0")).unwrap(), ground);
        assert_ne!(plan_level(&ed, Some("1")).unwrap(), ground);
        assert!(plan_level(&ed, Some("9")).is_err());
        // the process's shared device: a second device opened and dropped beside other GPU tests
        // killed the Windows test process without a message
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let dir = std::env::temp_dir().join("ddc_report_shot");
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("model.png");
        let argv: Vec<String> = ["ddc-app", "--file", "m.ddc", "--screenshot", out.to_str().unwrap(), "--view", "all"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
        assert_eq!(fa.size, SIZE);
        let loaded = Loaded {
            ed,
            drawings: crate::drawing::Drawings::new(),
        };
        let v = render(loaded, &fa, &rs, "test".into()).unwrap();
        assert!(v["section"]["name"].is_string(), "{v}");
        let pngs: Vec<&str> = v["png"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
        assert_eq!(pngs.len(), 3, "{v}");
        for p in pngs {
            let mut r = png::Decoder::new(std::fs::File::open(p).unwrap()).read_info().unwrap();
            let mut buf = vec![0; r.output_buffer_size()];
            let info = r.next_frame(&mut buf).unwrap();
            assert_eq!((info.width, info.height), SIZE, "{p}");
            assert_eq!(info.color_type, png::ColorType::Rgba, "{p}");
            let spread = luma_spread(&buf[..info.buffer_size()]);
            assert!(spread > 6.0, "{p} looks blank: luminance spread {spread:.2}");
        }
        // DDC_KEEP_SHOTS keeps the images for a look
        if std::env::var_os("DDC_KEEP_SHOTS").is_none() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
    /// For visual review: three species close up and a 200-tree park, one 3D PNG each in the
    /// directory named by `DDC_TREE_SHOTS` (the test does nothing without it, or without a
    /// graphics adapter).
    #[test]
    fn tree_shots_for_the_owner() {
        let Some(dir) = std::env::var_os("DDC_TREE_SHOTS").map(PathBuf::from) else { return };
        let Some(rs) = crate::gfx::candidates(None, false).into_iter().find_map(|p| shot::render_state(p).ok()) else {
            return;
        };
        std::fs::create_dir_all(&dir).unwrap();
        let shoot = |name: &str, places: &[(&str, f64, f64)]| {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.reload().unwrap();
            let level = ed.model.add_level("Ground", 0.0).unwrap();
            let fam = ed.model.load_library_family("Tree").unwrap();
            let specs: Vec<ddc_model::CompSpec> = places
                .iter()
                .map(|(t, x, y)| ddc_model::CompSpec::at(level, ed.model.comp_type_id(fam, t).unwrap().unwrap(), *x, *y))
                .collect();
            ed.model.add_components(&specs).unwrap();
            ed.reload().unwrap();
            let out = dir.join(format!("{name}.png"));
            let argv: Vec<String> = ["ddc-app", "--file", "m.ddc", "--screenshot", out.to_str().unwrap(), "--view", "3d"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            let fa = crate::headless_file::parse(&argv).unwrap().unwrap();
            let loaded = Loaded { ed, drawings: crate::drawing::Drawings::new() };
            let v = render(loaded, &fa, &rs, "test".into()).unwrap();
            assert!(out.exists(), "{v}");
        };
        for t in ["Oak A", "Spruce A", "Date Palm A"] {
            shoot(&t.to_lowercase().replace(' ', "_"), &[(t, 0.0, 0.0)]);
        }
        let mix = ["Oak A", "Spruce A", "Birch A", "Linden B", "Fir A", "Maple A", "Willow A", "Poplar A", "Cypress A", "Elm B"];
        let park: Vec<(&str, f64, f64)> = (0..200).map(|k| (mix[(k * 7 + k / 10) % mix.len()], (k % 20) as f64 * 7.0, (k / 20) as f64 * 7.0)).collect();
        shoot("park_200", &park);
    }
}
