// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Point clouds in the editor: the `mgr.pointcloud` window (add, progress, cancel, placement,
//! color mode, size, budget) and the points each 3D frame draws. The points stay in their files;
//! only references live here. The 3D view asks [`frame_for`] every frame; it reselects octree
//! nodes only when the camera, the section box or a setting changed enough to matter.

use std::sync::{Arc, Mutex};

use ddc_io::pointcloud::{Aabb, Cloud, ColorMode, Format, Octree, PointCloudRef};
use ddc_render::points::{PointFrame, PointVertex};

use crate::jobs::{Job, Poll};
use crate::shell::EditorApp;

/// Points one octree node keeps (one GPU-friendly batch).
pub const NODE_CAP: usize = 65_536;
/// Points drawn per frame at most, all clouds together.
pub const DEFAULT_BUDGET: usize = 2_000_000;
/// Survey coordinates further than this from the origin are shifted on import (f32 precision).
const FAR_M: f64 = 10_000.0;

/// A loaded cloud: points, octree and height range for the height colors.
pub struct Data {
    pub cloud: Cloud,
    pub tree: Octree,
    z: (f32, f32),
}

impl Data {
    pub fn new(cloud: Cloud) -> Self {
        let tree = Octree::build(&cloud.pos, NODE_CAP);
        let z = cloud.bounds().map_or((0.0, 1.0), |b| (b.min[2], b.max[2]));
        Self { cloud, tree, z }
    }
}

#[derive(Clone)]
pub struct Entry {
    pub r: PointCloudRef,
    pub data: Arc<Data>,
}

#[derive(Default)]
struct Shared {
    clouds: Vec<Entry>,
    budget: usize,
    /// Bumped by every change that alters the drawn points.
    rev: u64,
    cache: Option<(Key, PointFrame)>,
    frames: u64,
    /// Deviation colors from the last measurement; drawn instead of the color mode.
    heat: Option<Arc<Heat>>,
    /// Plan views show the level's slice of the clouds.
    slice_off: bool,
}

/// Distances of cloud points to model elements (`pointcloud_fit::measure`).
pub struct Heat {
    /// Per cloud: distance of every point, NaN where not measured.
    pub per: Vec<(Arc<Data>, Arc<Vec<f32>>)>,
    pub tol: f32,
    /// Distance drawn fully red; also the reach of the measurement.
    pub max: f32,
    pub stats: ddc_io::pointcloud::analysis::DevStats,
    /// Model elements measured against.
    pub elements: usize,
}

impl Heat {
    fn of(&self, d: &Arc<Data>) -> Option<&[f32]> {
        self.per
            .iter()
            .find(|(k, _)| Arc::ptr_eq(k, d))
            .map(|(_, v)| v.as_slice())
    }
}

/// Bumped by every change of the clouds or their placement (caches key on it).
pub fn rev() -> u64 {
    with(|s| s.rev)
}

pub fn heat() -> Option<Arc<Heat>> {
    with(|s| s.heat.clone())
}

/// Shows deviation colors, or brings back each cloud's own color mode (`None`).
pub fn set_heat(h: Option<Heat>) {
    with(|s| {
        s.heat = h.map(Arc::new);
        s.rev += 1;
    });
}

pub fn slice_on() -> bool {
    with(|s| !s.slice_off)
}

pub fn set_slice_on(on: bool) {
    with(|s| s.slice_off = !on);
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    rev: u64,
    eye: [f32; 3],
    clip: Option<([f32; 3], [f32; 3])>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

/// Tests that touch the shared cloud list take this first: one at a time.
#[cfg(test)]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut g = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(|| Shared {
        budget: DEFAULT_BUDGET,
        ..Default::default()
    });
    f(s)
}

/// The referenced clouds.
pub fn clouds() -> Vec<Entry> {
    with(|s| s.clouds.clone())
}

pub fn add(e: Entry) {
    with(|s| {
        s.clouds.push(e);
        s.rev += 1;
    });
}

pub fn remove(i: usize) {
    with(|s| {
        if i < s.clouds.len() {
            s.clouds.remove(i);
            s.rev += 1;
        }
    });
}

/// Changes the reference of cloud `i` (placement, color, size, visibility).
pub fn set_ref(i: usize, r: PointCloudRef) {
    with(|s| {
        if let Some(e) = s.clouds.get_mut(i) {
            if e.r != r {
                e.r = r;
                s.rev += 1;
            }
        }
    });
}

pub fn budget() -> usize {
    with(|s| s.budget)
}

pub fn set_budget(n: usize) {
    with(|s| {
        let n = n.clamp(100_000, 50_000_000);
        if s.budget != n {
            s.budget = n;
            s.rev += 1;
        }
    });
}

/// Cloud-local position of a project point (inverse of `PointCloudRef::place`, minus the origin).
fn to_local(r: &PointCloudRef, origin: [f64; 3], p: [f64; 3]) -> [f32; 3] {
    let (s, c) = r.rotation_deg.to_radians().sin_cos();
    let (x, y) = (p[0] - r.offset[0], p[1] - r.offset[1]);
    [
        (x * c + y * s - origin[0]) as f32,
        (-x * s + y * c - origin[1]) as f32,
        (p[2] - r.offset[2] - origin[2]) as f32,
    ]
}

/// Box around the project-space box `b` in cloud-local space (exact without rotation; the GPU
/// clips each point in project space anyway).
fn local_box(r: &PointCloudRef, origin: [f64; 3], b: ([f32; 3], [f32; 3])) -> Aabb {
    let mut out: Option<Aabb> = None;
    for k in 0..8 {
        let p = [
            if k & 1 == 0 { b.0[0] } else { b.1[0] } as f64,
            if k & 2 == 0 { b.0[1] } else { b.1[1] } as f64,
            if k & 4 == 0 { b.0[2] } else { b.1[2] } as f64,
        ];
        let l = to_local(r, origin, p);
        let o = out.get_or_insert(Aabb { min: l, max: l });
        for a in 0..3 {
            o.min[a] = o.min[a].min(l[a]);
            o.max[a] = o.max[a].max(l[a]);
        }
    }
    out.unwrap_or(Aabb {
        min: [0.0; 3],
        max: [0.0; 3],
    })
}

/// sRGB color of point `i` in `mode`.
pub fn color_of(d: &Data, mode: ColorMode, i: usize) -> [u8; 3] {
    let c = &d.cloud;
    let gray = |v: u16| {
        let g = (v >> 8) as u8;
        [g, g, g]
    };
    match mode {
        ColorMode::Rgb if !c.rgb.is_empty() => c.rgb[i],
        ColorMode::Rgb | ColorMode::Intensity if !c.intensity.is_empty() => gray(c.intensity[i]),
        ColorMode::Elevation | ColorMode::Rgb | ColorMode::Intensity => {
            let t = ((c.pos[i][2] - d.z.0) / (d.z.1 - d.z.0).max(1e-6)).clamp(0.0, 1.0);
            ramp(t)
        }
        ColorMode::Single => [214, 128, 48],
    }
}

/// Blue (low) to green to red (high).
fn ramp(t: f32) -> [u8; 3] {
    let (r, g, b) = if t < 0.5 {
        let k = t * 2.0;
        (0.0, k, 1.0 - k)
    } else {
        let k = (t - 0.5) * 2.0;
        (k, 1.0 - k, 0.0)
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

/// Points of every visible cloud for a camera at `eye` (project meters), within `budget` in all,
/// shared by point count; `clip` is the section box.
pub fn select_points(
    clouds: &[Entry],
    eye: [f32; 3],
    clip: Option<([f32; 3], [f32; 3])>,
    budget: usize,
) -> Vec<PointVertex> {
    select_colored(clouds, eye, clip, budget, None)
}

/// As `select_points`, with deviation colors where `heat` measured the cloud.
pub fn select_colored(
    clouds: &[Entry],
    eye: [f32; 3],
    clip: Option<([f32; 3], [f32; 3])>,
    budget: usize,
    heat: Option<&Heat>,
) -> Vec<PointVertex> {
    let vis: Vec<&Entry> = clouds
        .iter()
        .filter(|e| e.r.visible && !e.data.cloud.is_empty())
        .collect();
    let total: usize = vis.iter().map(|e| e.data.cloud.len()).sum();
    let mut out = Vec::with_capacity(budget.min(total));
    for e in vis {
        let (r, d) = (&e.r, &e.data);
        let share = (budget as f64 * d.cloud.len() as f64 / total.max(1) as f64) as usize;
        let o = d.cloud.origin;
        let eye_l = to_local(r, o, [eye[0] as f64, eye[1] as f64, eye[2] as f64]);
        let clip_l = clip.map(|b| local_box(r, o, b));
        let sel = d.tree.select_clipped(&d.cloud.pos, eye_l, share, clip_l.as_ref());
        let dev = heat.and_then(|h| h.of(&e.data).map(|v| (v, h.tol, h.max)));
        for i in d.tree.visible(&sel, &d.cloud.pos, clip_l.as_ref()) {
            let w = r.place(d.cloud.world(i as usize));
            let [cr, cg, cb] = match dev {
                Some((v, tol, max)) => ddc_io::pointcloud::analysis::heat(v[i as usize], tol, max),
                None => color_of(d, r.color, i as usize),
            };
            out.push(PointVertex {
                pos: [w[0] as f32, w[1] as f32, w[2] as f32],
                size_px: r.point_px.clamp(1.0, 16.0),
                rgba: [cr, cg, cb, 255],
            });
        }
    }
    out
}

/// The points of this frame; `None` when there is no visible cloud. Reselects when a setting
/// changed, the section box moved, or the eye moved by more than 2 % of the clouds' size.
pub fn frame_for(eye: [f32; 3], clip: Option<([f32; 3], [f32; 3])>) -> Option<PointFrame> {
    with(|s| {
        if !s.clouds.iter().any(|e| e.r.visible) {
            s.cache = None;
            return None;
        }
        let reach = s
            .clouds
            .iter()
            .filter_map(|e| e.data.tree.nodes.first())
            .map(|n| n.bounds.max[0] - n.bounds.min[0])
            .fold(1.0f32, f32::max);
        if let Some((k, f)) = &s.cache {
            let moved = (0..3)
                .map(|a| (k.eye[a] - eye[a]).powi(2))
                .sum::<f32>()
                .sqrt();
            if k.rev == s.rev && k.clip == clip && moved < reach * 0.02 {
                return Some(f.clone());
            }
        }
        s.frames += 1;
        let pts = select_colored(&s.clouds, eye, clip, s.budget, s.heat.as_deref());
        let f = PointFrame {
            rev: s.frames,
            points: pts.into(),
        };
        s.cache = Some((
            Key {
                rev: s.rev,
                eye,
                clip,
            },
            f.clone(),
        ));
        Some(f)
    })
}

/// Shift that brings survey coordinates near the origin, whole meters; `None` if already near.
pub fn auto_offset(c: &Cloud) -> Option<[f64; 3]> {
    let b = c.bounds()?;
    let lo = c.origin;
    let cx = lo[0] + 0.5 * (b.min[0] + b.max[0]) as f64;
    let cy = lo[1] + 0.5 * (b.min[1] + b.max[1]) as f64;
    if cx.abs() < FAR_M && cy.abs() < FAR_M {
        return None;
    }
    Some([
        -(lo[0] + b.min[0] as f64).floor(),
        -(lo[1] + b.min[1] as f64).floor(),
        0.0,
    ])
}

/// Reads and indexes a cloud file (job thread).
pub fn load(path: &std::path::Path, ctl: &crate::jobs::Progress) -> Result<Entry, String> {
    ctl.phase("pointcloud.phase.read", 0.0, 0.8);
    let mut prog = |done: u64, total: u64| {
        ctl.set_total(total);
        ctl.set(done);
        !ctl.is_cancelled()
    };
    let cloud = ddc_io::pointcloud::read_path(path, &mut prog)?;
    if ctl.is_cancelled() {
        return Err(crate::jobs::CANCELLED.into());
    }
    ctl.phase("pointcloud.phase.index", 0.8, 1.0);
    let mut r = PointCloudRef::new(&path.to_string_lossy());
    if let Some(o) = auto_offset(&cloud) {
        r.offset = o;
    }
    Ok(Entry {
        r,
        data: Arc::new(Data::new(cloud)),
    })
}

/// Window state.
#[derive(Default)]
pub struct PcUi {
    pub open: bool,
    job: Option<(String, Job<Entry>)>,
    msg: Option<String>,
    /// Deviation run of the selection against the clouds.
    measure: Option<Job<Heat>>,
    /// Deviation tolerance, mm (0: not set yet, the default).
    tol_mm: f64,
}

/// What the window asked for this frame; done with the whole app after it.
#[derive(Default)]
struct Act {
    level_at: Option<f64>,
    measure: bool,
    clear_heat: bool,
}

pub fn register(a: &mut EditorApp) {
    a.register_command("mgr.pointcloud", |a| {
        a.pointcloud.open = true;
    });
}

/// What a picked file means before reading it.
#[derive(Debug, PartialEq)]
pub enum Pick {
    Read,
    /// RCP/RCS: closed format; the user is told how to export E57.
    Closed,
    Unknown,
}

pub fn classify(p: &std::path::Path) -> Pick {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "rcp" || ext == "rcs" {
        Pick::Closed
    } else if Format::from_path(p).is_some() {
        Pick::Read
    } else {
        Pick::Unknown
    }
}

fn start(ui: &mut PcUi, path: std::path::PathBuf, cat: &ddc_ui::Catalog) {
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match classify(&path) {
        Pick::Closed => ui.msg = Some(cat.t("pointcloud.rcp_hint")),
        Pick::Unknown => ui.msg = Some(cat.tf("pointcloud.unsupported", &[("file", &file)])),
        Pick::Read => {
            ui.msg = None;
            let job = Job::spawn("job.title.pointcloud", move |ctl| load(&path, ctl));
            ui.job = Some((file, job));
        }
    }
}

pub fn window(app: &mut EditorApp, ctx: &egui::Context) {
    // a running job is polled even with the window closed
    if let Some((_, job)) = app.pointcloud.job.as_mut() {
        match job.poll() {
            Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Poll::Done(e) => {
                let n = crate::jobs::count_text(app.sh.cat.lang, e.data.cloud.len() as u64);
                let mut msg = app
                    .sh
                    .cat
                    .tf("pointcloud.loaded", &[("name", &e.r.name), ("n", &n)]);
                if e.r.offset != [0.0; 3] {
                    let (dx, dy) = (
                        format!("{:.0}", e.r.offset[0]),
                        format!("{:.0}", e.r.offset[1]),
                    );
                    msg.push(' ');
                    msg.push_str(
                        &app.sh
                            .cat
                            .tf("pointcloud.moved", &[("dx", &dx), ("dy", &dy)]),
                    );
                }
                app.ed.status = Some(msg);
                add(e);
                app.pointcloud.job = None;
                ctx.request_repaint();
            }
            Poll::Failed(e) => {
                app.pointcloud.msg = Some(e);
                app.pointcloud.job = None;
            }
            Poll::Cancelled => {
                app.pointcloud.msg = Some(app.sh.cat.t("pointcloud.cancelled"));
                app.pointcloud.job = None;
            }
        }
    }
    if let Some(job) = app.pointcloud.measure.as_mut() {
        match job.poll() {
            Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Poll::Done(h) => {
                app.ed.status = Some(dev_text(&app.sh.cat, &h));
                set_heat(Some(h));
                app.pointcloud.measure = None;
                ctx.request_repaint();
            }
            Poll::Failed(e) => {
                app.pointcloud.msg = Some(e);
                app.pointcloud.measure = None;
            }
            Poll::Cancelled => {
                app.pointcloud.msg = Some(app.sh.cat.t("pointcloud.cancelled"));
                app.pointcloud.measure = None;
            }
        }
    }
    if !app.pointcloud.open {
        return;
    }
    let th = ddc_ui::theme::of(ctx);
    let mut open = true;
    let mut pick = false;
    let mut act = Act::default();
    let floors = crate::pointcloud_fit::new_floors(&app.ed);
    let has_sel = !app.ed.selection.is_empty();
    {
        let cat = &app.sh.cat;
        let st = &mut app.pointcloud;
        crate::ui_kit::Dialog::new(
            "mgr.pointcloud",
            cat.t("pointcloud.title"),
            crate::ui_kit::DialogSize::Form,
        )
        .open(&mut open)
        .show(ctx, |ui| {
            body(ui, cat, &th, st, &mut pick);
            work(ui, cat, &th, st, &floors, has_sel, &mut act);
        });
    }
    app.pointcloud.open = open;
    if let Some(z) = act.level_at {
        let name = app.ed.next_level_name(z);
        app.ed.status = Some(match app.ed.try_add_level(&name, z) {
            Ok(_) => app.sh.cat.tf("pointcloud.level_made", &[("name", &name)]),
            Err(e) => e,
        });
    }
    if act.clear_heat {
        set_heat(None);
    }
    if act.measure {
        start_measure(app);
    }
    if pick {
        let c = &app.sh.cat;
        let mut exts: Vec<&str> = Format::EXTENSIONS.to_vec();
        exts.extend(["rcp", "rcs"]);
        if let Some(p) = crate::file_pick::Dlg::new()
            .add_filter(c.t("pointcloud.title"), &exts)
            .pick_file()
        {
            start(&mut app.pointcloud, p, &app.sh.cat);
        }
    }
}

fn body(
    ui: &mut egui::Ui,
    cat: &ddc_ui::Catalog,
    th: &ddc_ui::Theme,
    st: &mut PcUi,
    pick: &mut bool,
) {
    use ddc_ui::widgets::Button;
    let busy = st.job.is_some();
    let (add_l, add_tip, busy_tip) = (
        cat.t("pointcloud.add"),
        cat.t("pointcloud.add_tip"),
        cat.t("pointcloud.busy"),
    );
    let r = ui
        .add_enabled_ui(!busy, |ui| {
            Button::primary(&add_l).tooltip(&add_tip, "").show(ui, th)
        })
        .inner;
    if busy {
        r.on_disabled_hover_text(busy_tip);
    } else if r.clicked() {
        *pick = true;
    }
    if let Some((file, job)) = st.job.as_ref() {
        let (done, total) = job.ctl.counts();
        let lang = cat.lang;
        let text = cat.tf(
            "pointcloud.loading",
            &[
                ("file", file),
                ("done", &crate::jobs::count_text(lang, done)),
                ("total", &crate::jobs::count_text(lang, total)),
            ],
        );
        ui.add(egui::ProgressBar::new(job.fraction()).text(text));
        let (c, ct) = (cat.t("pointcloud.cancel"), cat.t("pointcloud.cancel_tip"));
        if Button::secondary(&c)
            .tooltip(&ct, "Esc")
            .show(ui, th)
            .clicked()
            || ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            job.cancel();
        }
    }
    if let Some(m) = &st.msg {
        crate::ui_kit::error_note(ui, m);
    }
    let list = clouds();
    if list.is_empty() {
        ui.label(cat.t("pointcloud.empty"));
    }
    for (i, e) in list.iter().enumerate() {
        ui.separator();
        let mut r = e.r.clone();
        let n = crate::jobs::count_text(cat.lang, e.data.cloud.len() as u64);
        ui.horizontal(|ui| {
            ui.strong(&r.name).on_hover_text(&r.path);
            ui.label(cat.tf("pointcloud.points", &[("n", &n)]));
        });
        ddc_ui::widgets::checkbox(ui, th, &mut r.visible, &cat.t("pointcloud.visible"));
        ui.label(cat.t("pointcloud.color"));
        let modes = [
            ColorMode::Rgb,
            ColorMode::Intensity,
            ColorMode::Elevation,
            ColorMode::Single,
        ];
        let names = [
            cat.t("pointcloud.color.rgb"),
            cat.t("pointcloud.color.intensity"),
            cat.t("pointcloud.color.elevation"),
            cat.t("pointcloud.color.single"),
        ];
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let cur = modes.iter().position(|m| *m == r.color).unwrap_or(0);
        if let Some(k) = ddc_ui::widgets::radio_group(ui, th, &refs, cur) {
            r.color = modes[k];
        }
        let lbl = cat.t("pointcloud.size");
        let mut px = f64::from(r.point_px);
        num(ui, th, cat, (i, "size", 0), &lbl, &mut px, 1, (1.0, 16.0));
        r.point_px = px as f32;
        let lbl = cat.t("pointcloud.offset");
        ui.label(&lbl);
        ui.horizontal(|ui| {
            for (k, v) in r.offset.iter_mut().enumerate() {
                num(ui, th, cat, (i, "offset", k), &lbl, v, 3, (-1e7, 1e7));
            }
        });
        let lbl = cat.t("pointcloud.rotation");
        num(
            ui,
            th,
            cat,
            (i, "rotation", 0),
            &lbl,
            &mut r.rotation_deg,
            2,
            (-360.0, 360.0),
        );
        set_ref(i, r);
        let (rm, rt) = (cat.t("pointcloud.remove"), cat.t("pointcloud.remove_tip"));
        if Button::quiet(&rm).tooltip(&rt, "").show(ui, th).clicked() {
            remove(i);
            break;
        }
    }
    ui.separator();
    let lbl = cat.t("pointcloud.budget");
    let mut m = budget() as f64 / 1e6;
    let before = m;
    num(
        ui,
        th,
        cat,
        (usize::MAX, "budget", 0),
        &lbl,
        &mut m,
        1,
        (0.1, 50.0),
    );
    if m != before {
        set_budget((m * 1e6) as usize);
    }
}

/// Status text of a finished deviation run.
pub fn dev_text(cat: &ddc_ui::Catalog, h: &Heat) -> String {
    let s = &h.stats;
    if s.n == 0 {
        return cat.t("pointcloud.dev_none");
    }
    let mm = |v: f64| format!("{:.0}", v * 1000.0);
    cat.tf(
        "pointcloud.dev_result",
        &[
            ("n", &crate::jobs::count_text(cat.lang, s.n as u64)),
            ("pct", &format!("{:.0}", 100.0 * s.within as f64 / s.n as f64)),
            ("tol", &mm(s.tol)),
            ("p95", &mm(s.p95)),
            ("max", &mm(s.max)),
        ],
    )
}

/// Measures the selection (every element when nothing is selected) against the visible clouds
/// in a job: triangles are taken here, distances in the job.
fn start_measure(app: &mut EditorApp) {
    let vis: Vec<Entry> = clouds().into_iter().filter(|e| e.r.visible).collect();
    let sels = app.ed.selection.clone();
    let (tris, n) = crate::pointcloud_fit::triangles(&mut app.ed, &sels);
    if tris.is_empty() || vis.is_empty() {
        app.pointcloud.msg = Some(app.sh.cat.t("pointcloud.dev_no_model"));
        return;
    }
    app.pointcloud.msg = None;
    let tol = tol_m(&app.pointcloud);
    app.pointcloud.measure = Some(Job::spawn("job.title.pointcloud_dev", move |ctl| {
        ctl.phase("pointcloud.phase.measure", 0.0, 1.0);
        let mut step = |d: u64, t: u64| {
            ctl.set_total(t);
            ctl.set(d);
            !ctl.is_cancelled()
        };
        crate::pointcloud_fit::measure(tris, n, &vis, tol, crate::pointcloud_fit::REACH, &mut step)
            .ok_or_else(|| crate::jobs::CANCELLED.to_string())
    }));
}

fn tol_m(st: &PcUi) -> f64 {
    if st.tol_mm > 0.0 {
        st.tol_mm / 1000.0
    } else {
        crate::pointcloud_fit::TOL
    }
}

/// Plan slice, floors to make levels at, and the deviation of the model from the scan.
fn work(
    ui: &mut egui::Ui,
    cat: &ddc_ui::Catalog,
    th: &ddc_ui::Theme,
    st: &mut PcUi,
    floors: &[f64],
    has_sel: bool,
    act: &mut Act,
) {
    use ddc_ui::widgets::Button;
    let any = clouds().iter().any(|e| e.r.visible);
    ui.separator();
    let mut on = slice_on();
    let (lo, hi) = crate::pointcloud_fit::BAND;
    let tip = cat.tf("pointcloud.slice_tip", &[("lo", &format!("{lo:.1}")), ("hi", &format!("{hi:.1}"))]);
    ddc_ui::widgets::checkbox(ui, th, &mut on, &cat.t("pointcloud.slice_on")).on_hover_text(tip);
    if on != slice_on() {
        set_slice_on(on);
    }
    ui.separator();
    ui.strong(cat.t("pointcloud.floors"));
    if floors.is_empty() {
        ui.label(cat.t("pointcloud.floors_none"));
    }
    for &z in floors.iter().take(12) {
        ui.horizontal(|ui| {
            ui.label(cat.tf("pointcloud.floor_at", &[("z", &format!("{z:.2}"))]));
            let (l, t) = (cat.t("pointcloud.floor_add"), cat.t("pointcloud.floor_add_tip"));
            if Button::secondary(&l).tooltip(&t, "").show(ui, th).clicked() {
                act.level_at = Some(z);
            }
        });
    }
    ui.separator();
    ui.strong(cat.t("pointcloud.dev"));
    if st.tol_mm <= 0.0 {
        st.tol_mm = crate::pointcloud_fit::TOL * 1000.0;
    }
    let lbl = cat.t("pointcloud.dev_tol");
    num(ui, th, cat, (usize::MAX, "tol", 0), &lbl, &mut st.tol_mm, 0, (1.0, 100.0));
    let busy = st.measure.is_some();
    let run = if has_sel { cat.t("pointcloud.dev_run") } else { cat.t("pointcloud.dev_run_all") };
    let tip = cat.t("pointcloud.dev_run_tip");
    let r = ui
        .add_enabled_ui(any && !busy, |ui| Button::primary(&run).tooltip(&tip, "").show(ui, th))
        .inner;
    if !any {
        r.on_disabled_hover_text(cat.t("pointcloud.dev_no_cloud"));
    } else if busy {
        r.on_disabled_hover_text(cat.t("pointcloud.busy"));
    } else if r.clicked() {
        act.measure = true;
    }
    if let Some(job) = st.measure.as_ref() {
        let (done, total) = job.ctl.counts();
        let text = cat.tf(
            "pointcloud.measuring",
            &[
                ("done", &crate::jobs::count_text(cat.lang, done)),
                ("total", &crate::jobs::count_text(cat.lang, total)),
            ],
        );
        ui.add(egui::ProgressBar::new(job.fraction()).text(text));
        let (c, ct) = (cat.t("pointcloud.cancel"), cat.t("pointcloud.dev_cancel_tip"));
        if Button::secondary(&c).tooltip(&ct, "Esc").show(ui, th).clicked()
            || ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            job.cancel();
        }
    }
    if let Some(h) = heat() {
        ui.label(dev_text(cat, &h));
        let mm = |v: f32| format!("{:.0}", v * 1000.0);
        ui.label(cat.tf("pointcloud.dev_legend", &[("tol", &mm(h.tol)), ("max", &mm(h.max))]));
        let (l, t) = (cat.t("pointcloud.dev_clear"), cat.t("pointcloud.dev_clear_tip"));
        if Button::quiet(&l).tooltip(&t, "").show(ui, th).clicked() {
            act.clear_heat = true;
        }
    }
}

/// A labelled number field; `salt` keeps fields of different clouds apart.
#[allow(clippy::too_many_arguments)]
fn num(
    ui: &mut egui::Ui,
    th: &ddc_ui::Theme,
    cat: &ddc_ui::Catalog,
    salt: (usize, &str, usize),
    label: &str,
    v: &mut f64,
    decimals: usize,
    (lo, hi): (f64, f64),
) {
    use ddc_ui::widgets::{NumberField, NumberFormat};
    ui.horizontal(|ui| {
        let id = egui::Id::new(("pointcloud", salt));
        if salt.2 == 0 && salt.1 != "offset" {
            ui.label(label);
        }
        NumberField::new(id, v, NumberFormat::for_lang(cat.lang))
            .labelled_by(id.with("lbl"), label)
            .decimals(decimals)
            .range(lo, hi)
            .width(80.0)
            .show(ui, th);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: usize, rgb: bool) -> Entry {
        let mut c = Cloud {
            origin: [100.0, 200.0, 0.0],
            ..Default::default()
        };
        for i in 0..n {
            c.pos.push([
                (i % 100) as f32 * 0.1,
                (i / 100 % 100) as f32 * 0.1,
                (i / 10_000) as f32 * 0.1,
            ]);
            if rgb {
                c.rgb.push([10, 20, 30]);
            }
        }
        Entry {
            r: PointCloudRef::new("a.las"),
            data: Arc::new(Data::new(c)),
        }
    }

    #[test]
    fn local_and_place_are_inverse() {
        let mut r = PointCloudRef::new("a.e57");
        r.offset = [5.0, -3.0, 1.0];
        r.rotation_deg = 30.0;
        let o = [100.0, 200.0, 0.0];
        let l = to_local(&r, o, [7.5, 2.25, 3.0]);
        let back = r.place([o[0] + l[0] as f64, o[1] + l[1] as f64, o[2] + l[2] as f64]);
        assert!(
            (back[0] - 7.5).abs() < 1e-4
                && (back[1] - 2.25).abs() < 1e-4
                && (back[2] - 3.0).abs() < 1e-4,
            "{back:?}"
        );
    }

    #[test]
    fn selection_keeps_the_budget_and_places_points() {
        let e = entry(50_000, true);
        let pts = select_points(std::slice::from_ref(&e), [105.0, 205.0, 10.0], None, 20_000);
        assert!(!pts.is_empty() && pts.len() <= 20_000, "{}", pts.len());
        assert!(pts
            .iter()
            .all(|p| p.pos[0] >= 100.0 && p.pos[0] < 110.0 && p.rgba == [10, 20, 30, 255]));
        let mut hidden = e.clone();
        hidden.r.visible = false;
        assert!(select_points(&[hidden], [0.0; 3], None, 20_000).is_empty());
    }

    #[test]
    fn section_box_cuts_points_in_project_space() {
        let e = entry(50_000, false);
        let b = ([101.0, 201.0, 0.0], [102.0, 202.0, 0.15]);
        let pts = select_points(
            std::slice::from_ref(&e),
            [101.5, 201.5, 5.0],
            Some(b),
            usize::MAX,
        );
        assert!(!pts.is_empty());
        assert!(pts
            .iter()
            .all(|p| (0..3).all(|k| p.pos[k] >= b.0[k] - 1e-3 && p.pos[k] <= b.1[k] + 1e-3)));
    }

    #[test]
    fn colors_fall_back_from_rgb_to_intensity_to_height() {
        let e = entry(20_000, false);
        let lo = color_of(&e.data, ColorMode::Rgb, 0);
        let hi = color_of(&e.data, ColorMode::Rgb, 19_999);
        assert!(lo[2] > lo[0] && hi[0] > hi[2], "{lo:?} {hi:?}");
        assert_eq!(color_of(&e.data, ColorMode::Single, 0), [214, 128, 48]);
        let mut c = e.data.cloud.clone();
        c.intensity = vec![65535; c.len()];
        let d = Data::new(c);
        assert_eq!(color_of(&d, ColorMode::Intensity, 3), [255, 255, 255]);
    }

    #[test]
    fn survey_coordinates_are_shifted_near_the_origin() {
        let c = Cloud {
            origin: [500_000.0, 5_400_000.0, 100.0],
            pos: vec![[0.5, 0.5, 0.0], [10.0, 10.0, 1.0]],
            ..Default::default()
        };
        assert_eq!(auto_offset(&c), Some([-500_000.0, -5_400_000.0, 0.0]));
        let near = Cloud {
            pos: vec![[1.0, 1.0, 1.0]],
            ..Default::default()
        };
        assert_eq!(auto_offset(&near), None);
    }

    #[test]
    fn closed_scanner_formats_are_explained_not_read() {
        assert_eq!(classify(std::path::Path::new("site.RCP")), Pick::Closed);
        assert_eq!(classify(std::path::Path::new("scan.rcs")), Pick::Closed);
        assert_eq!(classify(std::path::Path::new("scan.e57")), Pick::Read);
        assert_eq!(classify(std::path::Path::new("x.docx")), Pick::Unknown);
    }

    #[test]
    fn frame_is_reused_until_the_eye_moves_enough() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = Shared {
            budget: 10_000,
            ..Default::default()
        };
        s.clouds.push(entry(30_000, true));
        let mut g = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let prev = g.replace(s);
        drop(g);
        let a = frame_for([105.0, 205.0, 10.0], None).unwrap();
        let b = frame_for([105.001, 205.0, 10.0], None).unwrap();
        assert_eq!(a.rev, b.rev);
        let c = frame_for([150.0, 205.0, 10.0], None).unwrap();
        assert_ne!(a.rev, c.rev);
        let d = frame_for([150.0, 205.0, 10.0], Some(([0.0; 3], [1.0; 3]))).unwrap();
        assert_ne!(c.rev, d.rev);
        *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = prev;
    }
}
