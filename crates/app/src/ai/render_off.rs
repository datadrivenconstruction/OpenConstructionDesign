// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Offscreen renders for `render_plan` and `render_3d`: the real app UI is painted headless on a
//! private copy of the scratch model (`shot::frame`), then the canvas is cropped out. Nothing
//! reaches the person's screen or the live model.

use super::render_req::{self as rq, Legend, PlanReq, Render3d, Size, Target};
use super::session::{encode_png, open_editor, view_rect, NO_FACE};
use crate::editor::{Editor, Sel};
use crate::shell::EditorApp;
use crate::units::Units;
#[cfg(feature = "gui")]
use crate::gfx;
use crate::shot;
use ddc_ai::ImageData;
use ddc_geom::v2;
use ddc_render::glam::Vec3;
use ddc_render::Aabb;
use ddc_ui::i18n_fonts::Faces;
use egui::{self, Align2, Color32, FontId};
use crate::RenderState;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Chrome around the canvas is measured on a first pass at this much extra room.
const PAD: (u32, u32) = (900, 600);
static COPY_SEQ: AtomicU64 = AtomicU64::new(0);

thread_local! {
    // never dropped: at thread exit the wgpu thread-locals may already be gone, and dropping
    // a handle then aborts the process. It is a clone of the one shared device, not a device:
    // a device per thread leaked the whole device with every assistant session.
    static GPU: std::mem::ManuallyDrop<RefCell<Option<(u64, Rc<RenderState>)>>> =
        const { std::mem::ManuallyDrop::new(RefCell::new(None)) };
}

/// The one offscreen device of the process, and where its errors land instead of a panic.
#[cfg(feature = "gui")]
struct Shared {
    rs: RenderState,
    flag: gfx::LostFlag,
    gen: u64,
}

#[cfg(feature = "gui")]
static SHARED: std::sync::Mutex<Option<Shared>> = std::sync::Mutex::new(None);
#[cfg(feature = "gui")]
static GEN: AtomicU64 = AtomicU64::new(1);
/// One offscreen picture at a time: the egui renderer of the shared device is not per picture.
static PAINTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Held for a whole offscreen picture. Every capture on the shared device takes it: the font
/// atlas of one picture would replace that of another. Not reentrant.
pub(crate) fn one_picture() -> std::sync::MutexGuard<'static, ()> {
    PAINTING.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(feature = "gui")]
fn shared() -> Result<(u64, RenderState), String> {
    let mut s = SHARED.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(sh) = s.as_ref() {
        return Ok((sh.gen, sh.rs.clone()));
    }
    let mut last = "no graphics adapter".to_string();
    for pick in gfx::candidates(None, false) {
        match shot::render_state(pick) {
            Ok(rs) => {
                let flag = gfx::LostFlag::default();
                let f = flag.clone();
                rs.device.set_device_lost_callback(move |reason, msg| {
                    if reason != eframe::egui_wgpu::wgpu::DeviceLostReason::Destroyed {
                        f.mark(format!("device lost: {msg}"));
                    }
                });
                let f = flag.clone();
                // out of memory and the like fail the picture, never the assistant's thread
                rs.device.on_uncaptured_error(Box::new(move |e| f.mark(format!("device error: {e}"))));
                let gen = GEN.fetch_add(1, Ordering::Relaxed);
                *s = Some(Shared { rs: rs.clone(), flag, gen });
                return Ok((gen, rs));
            }
            Err(e) => last = e,
        }
    }
    Err(format!("offscreen rendering unavailable: {last}"))
}

/// A device error since the last picture: the shared device is let go, the next call opens
/// a fresh one.
#[cfg(feature = "gui")]
fn take_device_error() -> Option<String> {
    let mut s = SHARED.lock().unwrap_or_else(|p| p.into_inner());
    let e = s.as_ref()?.flag.take()?;
    *s = None;
    Some(e)
}

#[cfg(not(feature = "gui"))]
fn take_device_error() -> Option<String> {
    None
}

/// The generation of the shared device, 0 when none is open.
#[cfg(feature = "gui")]
fn shared_gen() -> u64 {
    SHARED.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map_or(0, |s| s.gen)
}

pub struct Out {
    pub image: ImageData,
    pub legend: Vec<Legend>,
    pub cut: usize,
}

pub struct PlanOut {
    pub out: Out,
    pub size: Size,
    /// The area the image really shows, metres.
    pub region: [f64; 4],
}

pub struct View3dOut {
    pub out: Out,
    pub legend_scope: String,
}

#[cfg(not(feature = "gui"))]
pub(crate) fn gpu() -> Result<Rc<RenderState>, String> {
    Err("offscreen rendering unavailable: this build has no window or GPU".into())
}

#[cfg(feature = "gui")]
pub(crate) fn gpu() -> Result<Rc<RenderState>, String> {
    GPU.with(|g| {
        if let Some((gen, rs)) = g.borrow().as_ref() {
            if *gen == shared_gen() {
                return Ok(rs.clone());
            }
        }
        let (gen, rs) = shared()?;
        let rs = Rc::new(rs);
        *g.borrow_mut() = Some((gen, rs.clone()));
        Ok(rs)
    })
}

/// The shared device for one app, see `shot::own_renderer`.
fn own_gpu() -> Result<Rc<RenderState>, String> {
    // the picture ahead may lose the device: asked for only once it is done
    let _one = one_picture();
    let rs = gpu()?;
    Ok(Rc::new(shot::own_renderer(&rs)))
}

/// A private editor over a copy of the scratch model, so the render cannot touch the original.
/// Stops with `cancelled` between chunks of the copy and between opening steps once the work on
/// this thread is asked to stop.
pub fn copy_of(src: &Editor, units: Units) -> Result<Editor, String> {
    copy_at(src, units).map(|(ed, _)| ed)
}

/// The file of a render copy, removed with its sidecars when dropped (after its editor: Windows
/// keeps an open file).
struct CopyFile(std::path::PathBuf);

impl Drop for CopyFile {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut f = self.0.clone().into_os_string();
            f.push(suffix);
            let _ = std::fs::remove_file(f);
        }
    }
}

thread_local! {
    /// Copies made on this thread, for tests.
    static COPIES_MADE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Model copies made for pictures on this thread so far.
pub fn copies_made() -> u64 {
    COPIES_MADE.with(std::cell::Cell::get)
}

fn copy_at(src: &Editor, units: Units) -> Result<(Editor, CopyFile), String> {
    let stop = || ddc_geom::cancel::check().map_err(|e| e.to_string());
    stop()?;
    COPIES_MADE.with(|c| c.set(c.get() + 1));
    let file = CopyFile(ddc_model::temp_dir().join(format!(
        "ddc_render_{}_{}.db",
        ddc_model::process_id(),
        COPY_SEQ.fetch_add(1, Ordering::Relaxed)
    )));
    let copied = src.model.backup_to_while(&file.0, &mut || !ddc_geom::cancel::requested());
    stop()?;
    copied.map_err(|e| e.to_string())?;
    let ed = open_editor(&file.0, units).map_err(|e| format!("{e:?}"))?;
    stop()?;
    Ok((ed, file))
}

/// One private copy of the model for several pictures.
pub struct Shots {
    rs: Rc<RenderState>,
    app: EditorApp,
    _file: CopyFile,
}

impl Shots {
    pub fn open(src: &Editor, units: Units) -> Result<Shots, String> {
        let rs = own_gpu()?;
        let (ed, file) = copy_at(src, units)?;
        let app = app_for(ed, &rs);
        Ok(Shots { rs, app, _file: file })
    }

    pub fn view3d(&mut self, req: &Render3d) -> Result<View3dOut, String> {
        view3d_on(&self.rs, &mut self.app, req)
    }

    /// The whole level with its longer side in `side` pixels.
    pub fn plan_fit(&mut self, level: i64, side: u32) -> Result<PlanOut, String> {
        plan_on(&self.rs, &mut self.app, level, None, &[], |r| {
            f64::from(side) / (r[2] - r[0]).max(r[3] - r[1]).max(0.01)
        })
    }
}

/// A private editor over an already open model (file copy or in-memory), for callers that
/// built their own database.
pub fn editor_over(m: ddc_model::Model, units: Units) -> Result<Editor, String> {
    let mut ed = Editor::seeded(m).map_err(|e| e.to_string())?;
    ed.set_units(units);
    Ok(ed)
}

thread_local! {
    static CAPTURING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True while an image is being painted for the agent: app overlays that are notes to the
/// person at the screen (marks, hints, badges of other modules) must not draw then.
pub fn capturing() -> bool {
    CAPTURING.with(std::cell::Cell::get)
}

/// Runs `f` as while a picture is painted (tests: no graphics device).
#[doc(hidden)]
pub fn as_captured<R>(f: impl FnOnce() -> R) -> R {
    let _quiet = CaptureGuard::on();
    f()
}

pub(crate) struct CaptureGuard;

impl CaptureGuard {
    pub(crate) fn on() -> CaptureGuard {
        CAPTURING.with(|c| c.set(true));
        CaptureGuard
    }
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        CAPTURING.with(|c| c.set(false));
    }
}

fn app_for(ed: Editor, rs: &RenderState) -> EditorApp {
    // error scopes belong to the device: programs built beside a picture would mix theirs with its own
    let _one = one_picture();
    // the offscreen pictures never drew rooms, whatever the person at the window prefers
    let mut app = EditorApp::with_rooms(ed, Some(rs), "offscreen".to_string(), false);
    app.prefs.theme = "light".into();
    app
}

/// Paints frames with the app UI, returns the canvas pixels (`view_rect`) cropped out, and their size.
fn capture(
    rs: &RenderState,
    app: &mut EditorApp,
    want: (u32, u32),
    mut step: impl FnMut(&mut EditorApp, &egui::Context, usize, egui::Rect),
) -> Result<(Vec<u8>, (u32, u32)), String> {
    let _one = one_picture();
    // an error left by an earlier picture is not this one's
    let _ = (take_device_error(), crate::shot::take_failure());
    crate::shot::all_edges(rs, true);
    let r = capture_now(rs, app, want, &mut step);
    crate::shot::all_edges(rs, false);
    match take_device_error().or_else(crate::shot::take_failure) {
        Some(e) => Err(format!("offscreen rendering failed: {e}")),
        None => r,
    }
}

fn capture_now(
    rs: &RenderState,
    app: &mut EditorApp,
    want: (u32, u32),
    mut step: impl FnMut(&mut EditorApp, &egui::Context, usize, egui::Rect),
) -> Result<(Vec<u8>, (u32, u32)), String> {
    let _quiet = CaptureGuard::on();
    // a picture of the model is the canvas alone: without chrome it fills the window at any size
    let clean = std::mem::replace(&mut app.chrome.fold.clean, true);
    let r = capture_clean(rs, app, want, &mut step);
    app.chrome.fold.clean = clean;
    r
}

fn capture_clean(
    rs: &RenderState,
    app: &mut EditorApp,
    want: (u32, u32),
    mut step: &mut impl FnMut(&mut EditorApp, &egui::Context, usize, egui::Rect),
) -> Result<(Vec<u8>, (u32, u32)), String> {
    // a picture of the model carries no question marks
    let _marks = super::ui::point_marks::hide();
    let stop = || ddc_geom::cancel::check().map_err(|e| e.to_string());
    stop()?;
    let lost = std::cell::Cell::new(false);
    let canvas = |app: &mut EditorApp, dim: (u32, u32), frames: usize, step: &mut dyn FnMut(&mut EditorApp, &egui::Context, usize, egui::Rect)| {
        let ctx = egui::Context::default();
        let mut seen = None;
        let px = shot::frame(rs, &ctx, dim, 1.0, frames, None, |c, i| {
            app.ui(c, Some(rs));
            // below the strip of view and assistant tabs: the picture is the view alone
            if let Some(r) = view_rect().map(crate::report_shot::below_tabs) {
                step(app, c, i, r);
                seen = Some(r);
            }
        });
        lost.set(ddc_ui::i18n_fonts::faces(&ctx) != Faces::Ready);
        (px, seen)
    };
    let big = (want.0 + PAD.0, want.1 + PAD.1);
    let (_, probe) = canvas(app, big, 3, &mut |_, _, _, _| {});
    stop()?;
    let probe = probe.ok_or("the view has no canvas")?;
    let chrome = (
        big.0.saturating_sub(probe.width() as u32),
        big.1.saturating_sub(probe.height() as u32),
    );
    let mut dim = (want.0 + chrome.0, want.1 + chrome.1);
    let (mut px, mut seen) = canvas(app, dim, 8, &mut step);
    // panels need not keep their width when the window shrinks: correct until the canvas is `want`
    for _ in 0..4 {
        let Some(off) = seen.and_then(|r| canvas_off(r, want)) else { break };
        stop()?;
        dim = (shifted(dim.0, off.0), shifted(dim.1, off.1));
        (px, seen) = canvas(app, dim, 8, &mut step);
    }
    if lost.get() {
        return Err(NO_FACE.into());
    }
    let r = seen.ok_or("the view has no canvas")?;
    let (x0, y0) = (r.min.x.max(0.0) as u32, r.min.y.max(0.0) as u32);
    let w = (r.width() as u32).min(dim.0.saturating_sub(x0));
    let h = (r.height() as u32).min(dim.1.saturating_sub(y0));
    if w == 0 || h == 0 {
        return Err("empty view".into());
    }
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y0 + h {
        let s = ((y * dim.0 + x0) * 4) as usize;
        out.extend_from_slice(&px[s..s + (w * 4) as usize]);
    }
    Ok((out, (w, h)))
}

/// How far the canvas `r` is from `want` in whole pixels, `None` when it is `want`.
pub(crate) fn canvas_off(r: egui::Rect, want: (u32, u32)) -> Option<(i64, i64)> {
    let off = (
        i64::from(want.0) - r.width().round() as i64,
        i64::from(want.1) - r.height().round() as i64,
    );
    (off != (0, 0)).then_some(off)
}

/// A window side `v` grown by `by` pixels, at least one.
pub(crate) fn shifted(v: u32, by: i64) -> u32 {
    (i64::from(v) + by).clamp(1, i64::from(u32::MAX)) as u32
}

fn image(rgba: &[u8], (w, h): (u32, u32)) -> Result<ImageData, String> {
    Ok(ImageData {
        mime: "image/png",
        bytes: Arc::new(encode_png(rgba, w, h)?),
        width: w,
        height: h,
    })
}

fn badge(ctx: &egui::Context, at: egui::Pos2, label: &str) {
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("render_legend"),
    ));
    p.circle_filled(at, 9.0, Color32::from_rgb(200, 40, 40)); // design-lint: data
    p.text(
        at,
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.0), // design-lint: data
        Color32::WHITE, // design-lint: data
    );
}

fn level_elev(ed: &Editor, id: i64) -> f64 {
    ed.levels()
        .into_iter()
        .find(|l| l.0 == id)
        .map_or(0.0, |l| l.2)
}

/// `wall:N` boxes (metres) on the editor's current level.
fn wall_box(ed: &Editor, w: &crate::editor::Wall) -> Aabb {
    let z0 = level_elev(ed, ed.level) + w.base_offset;
    let pad = 0.1;
    Aabb {
        min: Vec3::new(
            (w.a.x.min(w.b.x) - pad) as f32,
            (w.a.y.min(w.b.y) - pad) as f32,
            z0 as f32,
        ),
        max: Vec3::new(
            (w.a.x.max(w.b.x) + pad) as f32,
            (w.a.y.max(w.b.y) + pad) as f32,
            (z0 + w.height.max(0.1)) as f32,
        ),
    }
}

/// The bodies a 3D render frames besides those already in `have`: every one for the whole model,
/// else the asked refs.
fn frame_els<'a>(
    els: &'a [super::qspatial::El],
    refs: Option<&[String]>,
    have: &[String],
) -> Vec<(String, &'static str, [f64; 3], [f64; 3])> {
    els.iter()
        .map(|e| (format!("{}:{}", e.cat, e.id), e))
        .filter(|(k, _)| !have.contains(k) && !refs.is_some_and(|r| !r.contains(k)))
        .map(|(k, e)| (k, e.cat, e.lo, e.hi))
        .collect()
}

fn union(a: Aabb, b: Aabb) -> Aabb {
    Aabb {
        min: a.min.min(b.min),
        max: a.max.max(b.max),
    }
}

pub fn plan(src: &Editor, units: Units, req: &PlanReq) -> Result<PlanOut, String> {
    plan_with(src, units, req, &[])
}

/// `plan` with the pictures `place_underlay` put under the plan; those of other levels are left out.
pub fn plan_with(src: &Editor, units: Units, req: &PlanReq, placed: &[Arc<super::place_underlay::Placed>]) -> Result<PlanOut, String> {
    let mut s = Shots::open(src, units)?;
    plan_on(&s.rs, &mut s.app, req.level, req.region, placed, |_| req.scale)
}

/// The plan area drawn without an explicit region: the walls of the editor's current level (set
/// it to `level` first), else the plan bounds of every element body on `level`, a metre of margin.
pub fn plan_region(ed: &Editor, level: i64) -> Result<[f64; 4], String> {
    let mut pts: Vec<_> = ed.walls.iter().flat_map(|w| [w.a, w.b]).collect();
    if pts.is_empty() {
        // no walls (a frame, a site): the plan bounds of every element body on the level
        let sp = super::qspatial::space_of(ed)?;
        for e in sp.els.iter().filter(|e| e.level == level) {
            pts.push(ddc_geom::v2(e.lo[0], e.lo[1]));
            pts.push(ddc_geom::v2(e.hi[0], e.hi[1]));
        }
    }
    if pts.is_empty() {
        return Err("nothing to draw on this level: no element has a body; pass an explicit region".into());
    }
    let f = |g: fn(f64, f64) -> f64, k: fn(&ddc_geom::V2) -> f64, init| {
        pts.iter().map(k).fold(init, |a, b| g(a, b))
    };
    Ok([
        f(f64::min, |p| p.x, f64::MAX) - 1.0,
        f(f64::min, |p| p.y, f64::MAX) - 1.0,
        f(f64::max, |p| p.x, f64::MIN) + 1.0,
        f(f64::max, |p| p.y, f64::MIN) + 1.0,
    ])
}

fn plan_on(
    rs: &RenderState,
    app: &mut EditorApp,
    level: i64,
    region: Option<[f64; 4]>,
    placed: &[Arc<super::place_underlay::Placed>],
    scale_of: impl Fn(&[f64; 4]) -> f64,
) -> Result<PlanOut, String> {
    app.ed.set_level(level);
    let placed: Vec<_> = placed.iter().filter(|p| p.level == level).collect();
    let ed = &app.ed;
    let elev = level_elev(ed, level);
    let region = match region {
        Some(r) => r,
        None if ed.walls.is_empty() && !placed.is_empty() => {
            // no walls: the pictures placed under the plan frame the view, with any element bodies
            let b = placed.iter().filter_map(|p| p.underlay.bbox()).reduce(|a, b| {
                ((a.0 .0.min(b.0 .0), a.0 .1.min(b.0 .1)), (a.1 .0.max(b.1 .0), a.1 .1.max(b.1 .1)))
            });
            match (b, plan_region(ed, level)) {
                (Some((lo, hi)), Ok(r)) => [r[0].min(lo.0 - 1.0), r[1].min(lo.1 - 1.0), r[2].max(hi.0 + 1.0), r[3].max(hi.1 + 1.0)],
                (Some((lo, hi)), Err(_)) => [lo.0, lo.1, hi.0, hi.1],
                (None, r) => r?,
            }
        }
        None => plan_region(ed, level)?,
    };
    let size = rq::plan_size(region[2] - region[0], region[3] - region[1], scale_of(&region));
    let (cx, cy) = ((region[0] + region[2]) / 2.0, (region[1] + region[3]) / 2.0);
    let items = ed
        .walls
        .iter()
        .filter(|w| {
            let (x0, x1) = (w.a.x.min(w.b.x), w.a.x.max(w.b.x));
            let (y0, y1) = (w.a.y.min(w.b.y), w.a.y.max(w.b.y));
            x1 >= region[0] && x0 <= region[2] && y1 >= region[1] && y0 <= region[3]
        })
        .map(|w| {
            (
                format!("wall:{}", w.id),
                "wall".to_string(),
                [(w.a.x + w.b.x) / 2.0, (w.a.y + w.b.y) / 2.0, elev],
            )
        })
        .collect();
    let (legend, cut) = rq::build_legend(items);
    app.view3d = false;
    let scale = size.scale;
    let marks = legend.clone();
    // the pictures are underlays of the offscreen app for this one capture
    let kept = app.plan.drawings.list.len();
    for p in &placed {
        app.plan.drawings.add_underlay(p.underlay.clone(), 1.0, &p.name, None, level, crate::drawing::Origin::AsIs, v2(0.0, 0.0));
    }
    let shot = capture(rs, app, (size.w, size.h), |app, ctx, _, r| {
        app.plan.center = v2(cx, cy);
        app.plan.scale = scale;
        let c = r.center();
        for m in &marks {
            let at = egui::pos2(
                c.x + ((m.at[0] - cx) * scale) as f32,
                c.y - ((m.at[1] - cy) * scale) as f32,
            );
            if r.contains(at) {
                badge(ctx, at, &m.label);
            }
        }
    });
    while app.plan.drawings.list.len() > kept {
        let k = app.plan.drawings.list.len() - 1;
        app.plan.drawings.remove(k);
    }
    let (rgba, dim) = shot?;
    let shown = [
        cx - dim.0 as f64 / scale / 2.0,
        cy - dim.1 as f64 / scale / 2.0,
        cx + dim.0 as f64 / scale / 2.0,
        cy + dim.1 as f64 / scale / 2.0,
    ];
    Ok(PlanOut {
        out: Out {
            image: image(&rgba, dim)?,
            legend,
            cut,
        },
        size,
        region: shown,
    })
}

/// One drawing sheet as the sheet canvas paints it, fitted to its paper's shape.
pub fn sheet(src: &Editor, units: Units, req: &rq::SheetReq) -> Result<ImageData, String> {
    let rs = own_gpu()?;
    let ed = copy_of(src, units)?;
    let size = rq::sheet_size(crate::sheet_view::paper_mm(&ed, req.sheet), req.max_px);
    let mut app = app_for(ed, &rs);
    app.view3d = false;
    crate::sheet_view::open(req.sheet);
    let shot = capture(&rs, &mut app, size, |_, _, _, _| {});
    crate::sheet_view::release();
    let (rgba, dim) = shot?;
    image(&rgba, dim)
}

pub fn view3d(src: &Editor, units: Units, req: &Render3d) -> Result<View3dOut, String> {
    Shots::open(src, units)?.view3d(req)
}

fn view3d_on(rs: &RenderState, app: &mut EditorApp, req: &Render3d) -> Result<View3dOut, String> {
    let ed = &app.ed;
    let level = ed.level;
    let refs = match &req.target {
        Target::All => None,
        Target::Refs(r) => Some(r.clone()),
    };
    let mut target: Option<Aabb> = None;
    let mut items = vec![];
    for w in &ed.walls {
        let key = format!("wall:{}", w.id);
        if refs.as_ref().is_some_and(|r| !r.contains(&key)) {
            continue;
        }
        let b = wall_box(ed, w);
        target = Some(target.map_or(b, |t| union(t, b)));
        let z = (b.min.z + b.max.z) as f64 / 2.0;
        items.push((
            key,
            "wall".to_string(),
            [(w.a.x + w.b.x) / 2.0, (w.a.y + w.b.y) / 2.0, z],
        ));
    }
    for key in refs.iter().flatten() {
        let Some(id) = key.strip_prefix("comp:").and_then(|s| s.parse::<i64>().ok()) else { continue };
        let Ok(q) = ed.model.component_quantities(id) else { continue };
        let [a, z] = q.bbox.map(|p| Vec3::new(p.0 as f32, p.1 as f32, p.2 as f32));
        let b = Aabb { min: a, max: z };
        target = Some(target.map_or(b, |t| union(t, b)));
        let at = [0, 1, 2].map(|k| (a[k] + z[k]) as f64 / 2.0);
        items.push((key.clone(), "comp".to_string(), at));
    }
    // every other body (all levels, curtain walls, slabs, runs, new draft pieces) frames too
    if let Ok(sp) = super::qspatial::space_of(ed) {
        let have: Vec<String> = items.iter().map(|i| i.0.clone()).collect();
        for (key, cat, lo, hi) in frame_els(&sp.els, refs.as_deref(), &have) {
            let b = Aabb { min: Vec3::new(lo[0] as f32, lo[1] as f32, lo[2] as f32), max: Vec3::new(hi[0] as f32, hi[1] as f32, hi[2] as f32) };
            target = Some(target.map_or(b, |t| union(t, b)));
            if refs.is_some() {
                items.push((key, cat.to_string(), [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0)));
            }
        }
    }
    if let Some(r) = &refs {
        if let Some(bad) = r
            .iter()
            .find(|k| !items.iter().any(|i: &(String, String, [f64; 3])| &i.0 == *k))
        {
            return Err(format!(
                "cannot frame {bad}: it has no 3D body in the model or the draft (all frames the whole model)"
            ));
        }
    }
    // boxes and legend are in model metres, the scene's zero is at the current level
    let floor = ed.elevation as f32;
    let target = target.map(|b| Aabb { min: b.min - Vec3::Z * floor, max: b.max - Vec3::Z * floor });
    let (legend, cut) = rq::build_legend(items);
    app.view3d = true;
    let want = req.picture.map_or_else(|| rq::size_3d(req.max_px), |p| (p.w, p.h));
    let (legend, cut) = if req.picture.is_some() { (vec![], 0) } else { (legend, cut) };
    let marks = legend.clone();
    let req = req.clone();
    let picture = req.picture;
    let mut pose = |app: &mut EditorApp, ctx: &egui::Context, i: usize, r: egui::Rect| {
        if i < 1 {
            return;
        }
        let aspect = r.width() / r.height().max(1.0);
        let b = target.or(app.scene.focus).or(app.scene.bounds);
        if let Some(b) = b {
            app.view.camera = rq::camera_for(&req, &b, (r.width() as u32, r.height() as u32));
            for m in &marks {
                let n = app
                    .view
                    .camera
                    .project(Vec3::new(m.at[0] as f32, m.at[1] as f32, m.at[2] as f32 - floor), aspect);
                if n.x.abs() <= 1.0 && n.y.abs() <= 1.0 {
                    let at = egui::pos2(
                        r.min.x + (n.x + 1.0) / 2.0 * r.width(),
                        r.min.y + (1.0 - n.y) / 2.0 * r.height(),
                    );
                    badge(ctx, at, &m.label);
                }
            }
        }
    };
    let mut dim = want;
    let mut paint = |app: &mut EditorApp| -> Result<Vec<u8>, String> {
        let (rgba, d) = capture(rs, app, want, &mut pose)?;
        dim = d;
        Ok(rgba)
    };
    let rgba = match picture {
        None => paint(app)?,
        Some(p) if p.clear => crate::report_shot::cut(|paper| crate::report_shot::on_paper(paper, || paint(app)))?,
        Some(_) => crate::report_shot::on_paper(Color32::WHITE, || paint(app))?, // design-lint: data (report paper)
    };
    Ok(View3dOut {
        out: Out {
            image: image(&rgba, dim)?,
            legend,
            cut,
        },
        legend_scope: format!("walls on level {level}"),
    })
}

/// What a pose image carries besides the drawing: elements shown selected, and numbered
/// badges at image pixels `(px, py, text)`.
pub struct Overlay<'a> {
    pub select: &'a [Sel],
    pub marks: &'a [(f64, f64, String)],
}

fn badges(ctx: &egui::Context, r: egui::Rect, ov: &Overlay<'_>) {
    for (x, y, t) in ov.marks {
        let at = egui::pos2(r.min.x + *x as f32, r.min.y + *y as f32);
        if r.contains(at) {
            badge(ctx, at, t);
        }
    }
}

/// The plan of `level` as the screen draws it, `centre` metres in the middle of an image of
/// `want` pixels at `scale` pixels per metre. Returns the image and its real size.
pub fn plan_pose(
    src: &Editor,
    units: Units,
    level: i64,
    centre: (f64, f64),
    scale: f64,
    want: (u32, u32),
    ov: &Overlay<'_>,
) -> Result<(ImageData, (u32, u32)), String> {
    plan_pose_on(copy_of(src, units)?, level, centre, scale, want, ov)
}

/// `plan_pose` on an editor the caller owns and may change: no second copy of the database.
pub fn plan_pose_on(
    mut ed: Editor,
    level: i64,
    centre: (f64, f64),
    scale: f64,
    want: (u32, u32),
    ov: &Overlay<'_>,
) -> Result<(ImageData, (u32, u32)), String> {
    let rs = own_gpu()?;
    ed.set_level(level);
    ed.selection = ov.select.to_vec();
    let mut app = app_for(ed, &rs);
    app.view3d = false;
    let (rgba, dim) = capture(&rs, &mut app, want, |app, ctx, _, r| {
        app.plan.center = v2(centre.0, centre.1);
        app.plan.scale = scale;
        badges(ctx, r, ov);
    })?;
    Ok((image(&rgba, dim)?, dim))
}

/// Section or elevation view `view` as the screen draws it, `centre` = (distance along the
/// line, height) in the middle of the image.
pub fn section_pose(
    src: &Editor,
    units: Units,
    view: i64,
    centre: (f64, f64),
    scale: f64,
    want: (u32, u32),
    ov: &Overlay<'_>,
) -> Result<(ImageData, (u32, u32)), String> {
    section_pose_on(copy_of(src, units)?, view, centre, scale, want, ov)
}

/// `section_pose` on an editor the caller owns and may change.
pub fn section_pose_on(
    mut ed: Editor,
    view: i64,
    centre: (f64, f64),
    scale: f64,
    want: (u32, u32),
    ov: &Overlay<'_>,
) -> Result<(ImageData, (u32, u32)), String> {
    let rs = own_gpu()?;
    ed.selection = ov.select.to_vec();
    let mut app = app_for(ed, &rs);
    app.open_view(view);
    let (rgba, dim) = capture(&rs, &mut app, want, |app, ctx, _, r| {
        app.sview.pin(view, v2(centre.0, centre.1), scale);
        badges(ctx, r, ov);
    })?;
    Ok((image(&rgba, dim)?, dim))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::render_req::{parse_3d, MAX_PIXELS, MAX_SIDE};
    use serde_json::json;

    fn scene() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::shot_scenes::build(&mut ed, "all3d").unwrap();
        ed.reload().unwrap();
        ed
    }

    /// Needs a graphics adapter; without one the case is skipped, or fails where CI has one.
    fn have_gpu() -> bool {
        ddc_render::test_env::gpu_or_skip(gpu()).is_some()
    }

    // Seen live: every assistant session ran on a new thread with its own device, never freed,
    // until the GPU ran out of memory and the panic ended the session
    #[cfg(feature = "gui")]
    #[test]
    fn sessions_on_new_threads_share_one_device() {
        if !have_gpu() {
            return;
        }
        let ed = scene();
        let req = parse_3d(&json!({"max_px": 160})).unwrap();
        view3d(&ed, Units::default(), &req).unwrap();
        let first = shared_gen();
        for _ in 0..6 {
            let g = std::thread::spawn(|| {
                let ed = scene();
                let req = parse_3d(&json!({"max_px": 160})).unwrap();
                view3d(&ed, Units::default(), &req).map(|_| shared_gen())
            })
            .join()
            .expect("a render on a session thread must not panic");
            assert_eq!(g.unwrap(), first, "a new thread opened its own device");
        }
    }

    #[cfg(feature = "gui")]
    #[test]
    fn a_device_error_fails_the_picture_and_reopens_the_device() {
        if !have_gpu() {
            return;
        }
        let before = shared_gen();
        SHARED.lock().unwrap().as_ref().unwrap().flag.mark("device error: Not enough memory left".into());
        assert!(take_device_error().is_some_and(|e| e.contains("memory")));
        let ed = scene();
        let r = view3d(&ed, Units::default(), &parse_3d(&json!({"max_px": 160})).unwrap());
        assert!(r.is_ok(), "{:?}", r.err());
        assert_ne!(shared_gen(), before);
    }

    #[test]
    fn a_stop_inside_the_copy_leaves_no_copy_and_no_file() {
        use ddc_geom::cancel::{checks, scope, trip_at, Token};
        let ed = scene();
        // the first check is before the copy, the second inside it, the third before opening
        for n in 1..=3 {
            let at = COPY_SEQ.load(Ordering::Relaxed);
            trip_at(Some(checks() + n));
            let r = scope(&Token::new(), || copy_of(&ed, Units::default()));
            trip_at(None);
            assert_eq!(r.err().as_deref(), Some("cancelled"), "check {n}");
            let mine = format!("ddc_render_{}_{at}.db", std::process::id());
            // other tests copy too: only this thread's first name is looked for
            if n > 1 && COPY_SEQ.load(Ordering::Relaxed) == at + 1 {
                assert!(!std::env::temp_dir().join(&mine).exists(), "{mine} left behind");
            }
        }
        assert!(copy_of(&ed, Units::default()).is_ok());
    }

    #[test]
    fn several_pictures_share_one_copy_and_look_like_single_ones() {
        if !have_gpu() {
            return;
        }
        let ed = scene();
        let before = copies_made();
        let mut s = Shots::open(&ed, Units::default()).unwrap();
        let level = ed.levels()[0].0;
        let r = parse_3d(&json!({"max_px": 200})).unwrap();
        s.view3d(&r).unwrap();
        let shared = s.plan_fit(level, 200).unwrap();
        s.view3d(&r).unwrap();
        assert_eq!(copies_made(), before + 1);
        let req = PlanReq { level, region: None, scale: shared.size.scale };
        let alone = plan(&ed, Units::default(), &req).unwrap();
        assert_eq!(copies_made(), before + 2);
        assert_eq!((shared.out.image.width, shared.out.image.height), (alone.out.image.width, alone.out.image.height));
        assert!(shared.out.image.bytes == alone.out.image.bytes, "a plan after a 3D view is the plan itself");
    }

    #[test]
    fn offscreen_plan_png_size_and_legend() {
        if !have_gpu() {
            return;
        }
        let ed = scene();
        let levels = ed.levels();
        let req = rq::parse_plan(&json!({"level": levels[0].0, "scale": 40}), &levels).unwrap();
        let r = plan(&ed, Units::default(), &req).unwrap();
        let img = &r.out.image;
        assert!(img.bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(img.width <= MAX_SIDE && img.height <= MAX_SIDE);
        assert!(img.width as u64 * img.height as u64 <= MAX_PIXELS);
        assert!(!r.out.legend.is_empty());
        assert!(r.out.legend.iter().all(|l| l.reference.starts_with("wall:")));
        assert!(r.size.scale > 0.0);
    }

    /// Share of strongly red pixels of a PNG.
    fn red_share(png: &[u8]) -> f64 {
        let (w, h, px) = crate::mat_tex::decode_image(png).expect("the plan is a picture");
        let red = px.chunks_exact(4).filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count();
        red as f64 / f64::from(w * h)
    }

    /// A red scan 400 m wide under the plan: its pixels are in the image of its level only.
    fn scan_under_the_plan(rs_ok: bool) {
        use super::super::place_underlay::{corners, raster_underlay, Placed};
        if !rs_ok {
            return;
        }
        let ed = scene();
        let levels = ed.levels();
        let req = rq::parse_plan(&json!({"level": levels[0].0, "scale": 20}), &levels).unwrap();
        let mut file = vec![];
        let mut e = png::Encoder::new(&mut file, 8, 8);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut to = e.write_header().unwrap();
        let red: Vec<u8> = (0..64).flat_map(|_| [255, 0, 0, 255]).collect();
        to.write_image_data(&red).unwrap();
        to.finish().unwrap();
        let u = raster_underlay("scan.png", Arc::new(file), corners((8, 8), 50.0, 0.0, (4.0, 4.0), (0.0, 0.0)));
        let on = |level| vec![Arc::new(Placed { name: "scan.png".into(), level, underlay: u.clone() })];
        let plain = plan(&ed, Units::default(), &req).unwrap().out.image.bytes;
        let over = plan_with(&ed, Units::default(), &req, &on(levels[0].0)).unwrap().out.image.bytes;
        let other = plan_with(&ed, Units::default(), &req, &on(levels[0].0 + 1000)).unwrap().out.image.bytes;
        assert!(red_share(&plain) < 0.01, "no scan, no red: {}", red_share(&plain));
        assert!(red_share(&over) > 0.5, "the scan fills the plan: {}", red_share(&over));
        assert!(red_share(&other) < 0.01, "a scan of another level is not drawn: {}", red_share(&other));
    }

    #[test]
    fn a_placed_scan_is_drawn_under_the_plan_of_its_level_only() {
        scan_under_the_plan(have_gpu());
    }

    /// A Windows runner has a DirectX adapter (WARP at least): there the picture must be taken.
    #[cfg(windows)]
    #[test]
    fn a_placed_scan_is_drawn_under_the_plan_on_a_real_adapter() {
        gpu().expect("a Windows runner has an adapter");
        scan_under_the_plan(true);
    }

    /// Two sessions draw in turn: opening the second must not take the model out of the first one's pictures.
    #[test]
    fn a_picture_keeps_its_model_when_another_one_is_opened() {
        if !have_gpu() {
            return;
        }
        let r = parse_3d(&json!({"max_px": 200})).unwrap();
        let shoot = |s: &mut Shots| {
            let png = s.view3d(&r).unwrap().out.image.bytes;
            let mut d = png::Decoder::new(std::io::Cursor::new(&png[..])).read_info().unwrap();
            let mut px = vec![0u8; d.output_buffer_size()];
            d.next_frame(&mut px).unwrap();
            px
        };
        let mut a = Shots::open(&scene(), Units::default()).unwrap();
        let before = shoot(&mut a);
        assert!(before.chunks(4).any(|p| p != &before[..4]), "the first picture is one flat colour");
        let _b = Shots::open(&Editor::new_in_memory().unwrap(), Units::default()).unwrap();
        let after = shoot(&mut a);
        assert_eq!(before.len(), after.len());
        let apart = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| u64::from(x.abs_diff(*y))).sum::<u64>() as f64 / a.len() as f64;
        let off = apart(&before, &after);
        assert!(off < 0.5, "the second picture lost the model: {off}");
        // two pictures without the model are alike too
        {
            let _one = one_picture();
            crate::shell::install_renderer(&a.rs, &ddc_render::Scene::new(vec![]));
        }
        let gone = shoot(&mut a);
        assert_eq!(before.len(), gone.len());
        let seen = apart(&before, &gone);
        assert!(seen > 0.5, "the first picture had no model: {seen}");
    }

    /// The same without pictures: other tests may put a model back in time, or reopen the device.
    #[cfg(feature = "gui")]
    #[test]
    fn two_sessions_never_share_a_renderer() {
        if !have_gpu() {
            return;
        }
        let open = || Shots::open(&Editor::new_in_memory().unwrap(), Units::default()).unwrap();
        for _ in 0..5 {
            let gen = shared_gen();
            let (x, y) = (open(), open());
            if gen == 0 || shared_gen() != gen {
                continue; // another test dropped the device between the two
            }
            assert!(!std::sync::Arc::ptr_eq(&x.rs.renderer, &y.rs.renderer), "two sessions share one renderer");
            return;
        }
        panic!("the shared device was reopened in each of five tries");
    }

    #[test]
    fn render_3d_renders_the_whole_model_and_a_target() {
        if !have_gpu() {
            return;
        }
        let ed = scene();
        let id = ed.walls[0].id;
        for a in [json!({"max_px": 320}), json!({"target": {"refs": [format!("wall:{id}")]}, "max_px": 320})] {
            let r = view3d(&ed, Units::default(), &parse_3d(&a).unwrap()).unwrap();
            assert!(r.out.image.width > 0 && r.out.image.width <= 320);
        }
        let bad = parse_3d(&json!({"target": {"refs": ["door:1"]}})).unwrap();
        assert!(view3d(&ed, Units::default(), &bad).err().expect("bad ref must fail").contains("door:1"));
    }

    #[test]
    fn a_picture_has_its_size_no_labels_and_a_clear_ground() {
        if !have_gpu() {
            return;
        }
        let ed = scene();
        for (words, alpha) in [("480x200 white", 255), ("480x200 transparent", 0)] {
            let r = view3d(&ed, Units::default(), &parse_3d(&json!({ "picture": words })).unwrap()).unwrap();
            assert_eq!((r.out.image.width, r.out.image.height, r.out.legend.len()), (480, 200, 0), "{words}");
            let mut d = png::Decoder::new(std::io::Cursor::new(r.out.image.bytes.to_vec())).read_info().unwrap();
            let mut px = vec![0; d.output_buffer_size()];
            d.next_frame(&mut px).unwrap();
            assert_eq!(px[3], alpha, "{words}");
            assert!(alpha == 0 || px[..3] == [255; 3], "{words}: {:?}", &px[..3]);
            assert!(px.chunks_exact(4).filter(|p| p[3] == 255 && p[..3] != [255; 3]).count() > 500, "{words}: no model");
        }
    }

    // the window dropped to one sample (recovery rung, weak adapter) while the offscreen pass keeps 4
    #[cfg(feature = "gui")]
    #[test]
    fn render_3d_with_a_single_sample_window_matches_the_offscreen_msaa_pass() {
        if !have_gpu() {
            return;
        }
        let was = crate::gfx::window_samples();
        crate::gfx::set_window_samples(1);
        let ed = scene();
        let r = view3d(&ed, Units::default(), &parse_3d(&json!({"camera": {"preset": "iso"}, "max_px": 320})).unwrap());
        crate::gfx::set_window_samples(was);
        let r = r.expect("render_3d must not fail on a sample count mismatch");
        assert!(r.out.image.bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    /// One wall on a level `floor` metres up, that level current.
    fn one_wall(floor: f64) -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        if floor != 0.0 {
            let level = ed.model.add_level("Upper", floor).unwrap();
            ed.reload().unwrap();
            ed.set_level(level);
        }
        ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0))]);
        ed.reload().unwrap();
        assert_eq!((ed.walls.len(), ed.elevation), (1, floor));
        ed
    }

    #[test]
    fn render_3d_of_an_upper_level_frames_its_wall_like_on_the_ground() {
        if !have_gpu() {
            return;
        }
        let shot = |floor: f64| {
            let ed = one_wall(floor);
            let a = json!({"target": {"refs": [format!("wall:{}", ed.walls[0].id)]}, "max_px": 320});
            let r = view3d(&ed, Units::default(), &parse_3d(&a).unwrap()).unwrap();
            let mut png = png::Decoder::new(std::io::Cursor::new(&r.out.image.bytes[..])).read_info().unwrap();
            let mut buf = vec![0; png.output_buffer_size()];
            png.next_frame(&mut buf).unwrap();
            buf
        };
        let (a, b) = (shot(0.0), shot(3.0));
        let off = a.iter().zip(&b).filter(|(x, y)| x.abs_diff(**y) > 24).count();
        assert!(off * 100 < a.len() * 2, "{off} of {} values differ", a.len());
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    use super::super::qspatial::El;

    fn el(cat: &'static str, id: i64, level: i64, z: f64) -> El {
        El { cat, id, level, lo: [0.0, 0.0, z], hi: [1.0, 1.0, z + 3.0], axis: None }
    }

    #[test]
    fn a_render_frames_every_level_and_the_asked_glazing() {
        let els = [el("wall", 1, 1, 0.0), el("curtain", 7, 2, 3.0), el("floor", 9, 3, 6.0)];
        let all = frame_els(&els, None, &["wall:1".to_string()]);
        assert_eq!(all.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["curtain:7", "floor:9"], "upper levels frame too");
        let asked = ["curtain:7".to_string()];
        let one = frame_els(&els, Some(&asked), &[]);
        assert_eq!((one.len(), one[0].1, one[0].3[2]), (1, "curtain", 6.0));
    }
}
