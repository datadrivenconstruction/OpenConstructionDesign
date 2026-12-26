// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Section/elevation view (2D, model s-z coordinates): section fill by material class,
//! projection and "beyond the plane" lines by line-weight tokens, levels with elevations, grids, height chain;
//! zoom/pan; element selection is shared with plan, 3D and the table. View marks on the plan: `plan_marks`.

use crate::editor::sec::{self, display_name, Grip};
use crate::editor::{Editor, Sel};
use crate::ui_kit::Tokens;
use crate::units::format_length;
use ddc_geom::{v2, V2};
use ddc_model::cut_join::{CutEdge, Joined};
use ddc_model::{LineClass, PlanView as Drawing, SectionSpec, ViewKind, ViewPrim};
use egui::{self, Color32, Pos2, Sense, Stroke, Vec2};

#[derive(Default)]
pub struct SectionView {
    pub center: V2,
    /// Pixels per metre.
    pub scale: f64,
    /// View the scale was fitted for.
    fitted: Option<i64>,
    /// (level of a plan or none, view, editor revision, drawing).
    cache: Option<(Option<i64>, i64, u64, Drawing)>,
    /// Shows the plan of this level read-only (a view pane on a level that is not active).
    pub plan_level: Option<i64>,
    /// Tags of the plan level: (level, editor revision, tags).
    tags: Option<(i64, u64, Vec<ddc_model::Tag>)>,
    /// Cursor of the last frame in model coordinates (`interact::SectionAdapter`); none over a plan.
    pub pointer: Option<crate::interact::Pointer>,
    /// "Level" tool: a click places a new level at the cursor elevation.
    pub level_tool: bool,
    /// Section the tool is enabled in; it turns off in any other view.
    pub level_tool_at: Option<i64>,
    /// What an empty card asks of the shell this frame; the shell takes it.
    pub act: Option<crate::section_hud::SvAct>,
    /// Rebuild of the drawing on a worker; the stale drawing shows meanwhile.
    regen: Option<Regen>,
    /// (plan level, view) whose last rebuild took longer than [`SLOW_REGEN`].
    slow: Option<(Option<i64>, i64)>,
    /// A rebuild the user cancelled: not started again until the next edit or another view.
    skip: Option<RegenKey>,
    /// Grip or move drag of the selected elements.
    edit: crate::section_edit::SectionEdit,
    /// Selection frame: the press and the pointer on screen.
    frame: Option<(Pos2, Pos2)>,
    /// Tab cycle over what lies under the cursor.
    tab: crate::plan_cycle::PlanCycle,
    /// The section's crop region: frame, drag and the clip of what is drawn.
    crop: crate::plan_crop::CropUi,
    /// Tags and dimensions of a plan view, edited by hand.
    ann: crate::modify_tools::ann_edit::AnnEdit,
    /// Level marks, grid bubbles and room tags of a section or elevation, placed by hand.
    marks: crate::modify_tools::ann_edit::MarkSel,
    /// The cuts of the section as they meet, with the primitives they were joined from.
    joined: Option<(Vec<ViewPrim>, Joined)>,
}

/// (level of a plan or none, view, editor revision).
type RegenKey = (Option<i64>, i64, u64);

struct Regen {
    key: RegenKey,
    job: crate::jobs::Job<Drawing>,
}

/// A rebuild in place slower than this moves to a worker next time, s.
pub const SLOW_REGEN: f64 = 0.15;

/// Material class for fill (index into `Tokens::mat`).
pub fn mat_class(m: &str) -> usize {
    ddc_model::material_look::look_of(m).map_or(5, |l| ddc_model::material_hatch::poche_class(l.key))
}

/// Drawing element -> editor selection. The model names most drawn elements by their table and
/// the structural bodies by their kind ("footing").
pub fn sel_of(table: &str, element: i64) -> Option<Sel> {
    match crate::elem::by_table(table) {
        Some(f) => f.sel(element),
        None => crate::editor::structx::sel(table, element),
    }
}

fn selected(ed: &Editor, table: &str, element: i64) -> bool {
    if ed.selection.is_empty() {
        return false;
    }
    let own = sel_of(table, element);
    ed.selection.iter().any(|s| match *s {
        Sel::Panel(i, _) => table == "curtain_wall" && i == element,
        s => own == Some(s),
    })
}

/// Bounding box of all drawing primitives.
fn extent(d: &Drawing) -> Option<[f64; 4]> {
    let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut add = |p: (f64, f64)| {
        bb = [
            bb[0].min(p.0),
            bb[1].min(p.1),
            bb[2].max(p.0),
            bb[3].max(p.1),
        ];
    };
    for p in &d.prims {
        match p {
            ViewPrim::SectionCut { rings, .. } => rings.iter().for_each(|&q| add(q)),
            ViewPrim::Edge { a, b, .. }
            | ViewPrim::Level { a, b, .. }
            | ViewPrim::Grid { a, b, .. }
            | ViewPrim::Dim { a, b, .. } => {
                add(*a);
                add(*b);
            }
            _ => {}
        }
    }
    (bb[0] < bb[2]).then_some(bb)
}

/// Even-odd fill of rings (with holes) using trapezoids between height breakpoints: exact and
/// seamless; a single mesh without anti-aliasing, the outline is drawn on top.
/// Fill colour of a cut of `material`: the view's own, the network's, else its class colour.
pub fn cut_color(material: &str, gfx: &crate::view_gfx_ui::GfxLayer, t: &Tokens) -> Color32 {
    gfx.mat_color(material)
        .or_else(|| crate::mep3d::cut_fill(material))
        .unwrap_or(t.mat[mat_class(material)])
}

/// A cut region filled and hatched by its material, the same in sections and plans.
pub fn paint_material_cut(
    painter: &egui::Painter,
    rings: &[Vec<Pos2>],
    material: &str,
    gfx: &crate::view_gfx_ui::GfxLayer,
    fill: Color32,
    hatch: Stroke,
) {
    fill_even_odd(painter, rings, fill);
    if !gfx.coarse() {
        let h = gfx.mat_hatch(material);
        let step = if h == "cross" { 9.0 } else { 6.0 };
        crate::view_gfx_ui::paint_hatch(painter, rings, h, step, hatch);
    }
}

pub fn fill_even_odd(painter: &egui::Painter, rings: &[Vec<Pos2>], col: Color32) {
    let mesh = even_odd_mesh(rings, col);
    if !mesh.is_empty() {
        painter.add(mesh);
    }
}

/// Mesh of the same fill: for callers that tessellate a shape once and draw it over many frames.
pub fn even_odd_mesh(rings: &[Vec<Pos2>], col: Color32) -> egui::Mesh {
    let edges: Vec<(Pos2, Pos2)> = rings
        .iter()
        .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
        .filter(|(a, b)| (a.y - b.y).abs() > 1e-4)
        .collect();
    let mut ys: Vec<f32> = rings.iter().flatten().map(|p| p.y).collect();
    ys.sort_by(f32::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    let x_at = |(a, b): (Pos2, Pos2), y: f32| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
    let mut mesh = egui::Mesh::default();
    for w in ys.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        let ym = (y0 + y1) / 2.0;
        let mut xs: Vec<(f32, (Pos2, Pos2))> = edges
            .iter()
            .filter(|(a, b)| (a.y.min(b.y) <= ym) && (a.y.max(b.y) >= ym))
            .map(|&e| (x_at(e, ym), e))
            .collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in xs.chunks_exact(2) {
            let (l, r) = (pair[0].1, pair[1].1);
            let i = mesh.vertices.len() as u32;
            for p in [
                egui::pos2(x_at(l, y0), y0),
                egui::pos2(x_at(r, y0), y0),
                egui::pos2(x_at(r, y1), y1),
                egui::pos2(x_at(l, y1), y1),
            ] {
                mesh.colored_vertex(p, col);
            }
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i, i + 2, i + 3);
        }
    }
    mesh
}

fn inside(p: V2, rings: &[(f64, f64)], holes: &[Vec<(f64, f64)>]) -> bool {
    let mut c = false;
    for r in std::iter::once(rings).chain(holes.iter().map(|h| h.as_slice())) {
        for i in 0..r.len() {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            if (a.1 > p.y) != (b.1 > p.y) && p.x < a.0 + (b.0 - a.0) * (p.y - a.1) / (b.1 - a.1) {
                c = !c;
            }
        }
    }
    c
}

/// The elements of a section in the frame `a`-`b`: a window takes those wholly inside, a crossing
/// frame those it touches.
fn framed(d: &Drawing, a: V2, b: V2, mode: crate::selection::BoxMode) -> Vec<Sel> {
    use crate::selection::BoxMode;
    let (lo, hi) = (v2(a.x.min(b.x), a.y.min(b.y)), v2(a.x.max(b.x), a.y.max(b.y)));
    let within = |p: (f64, f64)| p.0 >= lo.x && p.0 <= hi.x && p.1 >= lo.y && p.1 <= hi.y;
    // the part of the segment inside the frame, by clipping against the four sides
    let crosses = |p: (f64, f64), q: (f64, f64)| {
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
        for (k, e) in [(-dx, p.0 - lo.x), (dx, hi.x - p.0), (-dy, p.1 - lo.y), (dy, hi.y - p.1)] {
            if k == 0.0 {
                if e < 0.0 {
                    return false;
                }
            } else if k < 0.0 {
                t0 = t0.max(e / k);
            } else {
                t1 = t1.min(e / k);
            }
        }
        t0 <= t1
    };
    // per element, in drawing order: all its points inside, any part touched
    let mut seen: Vec<(Sel, bool, bool)> = vec![];
    let mut at: std::collections::HashMap<Sel, usize> = Default::default();
    let mut note = |s: Sel, whole: bool, touched: bool| {
        let i = *at.entry(s).or_insert_with(|| {
            seen.push((s, true, false));
            seen.len() - 1
        });
        seen[i].1 &= whole;
        seen[i].2 |= touched;
    };
    for p in &d.prims {
        match p {
            ViewPrim::SectionCut { table, element, rings, holes, .. } => {
                let Some(s) = sel_of(table, *element) else { continue };
                let n = rings.len();
                let touched = (0..n).any(|i| crosses(rings[i], rings[(i + 1) % n])) || inside(lo, rings, holes);
                note(s, rings.iter().all(|&q| within(q)), touched);
            }
            ViewPrim::Edge { table, element, a, b, .. } => {
                let Some(s) = sel_of(table, *element) else { continue };
                note(s, within(*a) && within(*b), crosses(*a, *b));
            }
            _ => {}
        }
    }
    seen.into_iter()
        .filter(|x| if mode == BoxMode::Window { x.1 } else { x.2 })
        .map(|x| x.0)
        .collect()
}

fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t - p).length()
}

/// The view id `show` takes for a level plan: no section has it.
pub const PLAN_ID: i64 = 0;

/// The screen draws annotations from `annot_text::items`; otherwise a deep copy every frame.
fn screen_drawing(mut d: Drawing) -> Drawing {
    d.prims.retain(|p| !matches!(p, ViewPrim::Anno { .. }));
    d
}

/// A view rebuild on a worker over an in-memory copy of the model (the connection stays on
/// this thread); the input that needs the editor is read here.
fn spawn_regen(ed: &Editor, pl: Option<i64>, id: i64) -> Option<crate::jobs::Job<Drawing>> {
    let copy = ed.model.worker_copy().ok()?;
    let input = match pl {
        Some(level) => Ok((level, level_grids(ed, level))),
        None => Err(ed.view_spec(id)?.clone()),
    };
    Some(crate::jobs::Job::spawn_sized("job.title.view", Some(64 << 20), move |c| {
        c.phase("job.stage.kernel", 0.0, 1.0);
        let m = copy.open().map_err(crate::heavy::err_text)?;
        let d = match input {
            Ok((level, grids)) => m
                .plan_view_ranged(level, grids)
                .map(crate::view_panes::plan_as_drawing),
            Err(spec) => m.section_view(&spec, &[]),
        };
        d.map(screen_drawing).map_err(crate::heavy::err_text)
    }))
}

/// Grid axes of the model as the plan of `level` shows them.
fn level_grids(ed: &Editor, level: i64) -> Vec<ddc_model::GridAxis> {
    let axes = ed.model.plan_grid_axes(level).unwrap_or_default();
    axes.into_iter().map(|g| g.0).collect()
}

impl SectionView {
    /// Re-fit the scale on the next frame.
    /// The section `id` as a view adapter; `c` is the canvas center on screen.
    pub fn adapter(&self, id: i64, spec: &SectionSpec, c: Pos2) -> Option<crate::interact::SectionAdapter> {
        let (a, b) = sec::ends(spec);
        crate::interact::SectionAdapter::new(id, a, b, self.center, self.scale, [c.x as f64, c.y as f64])
    }

    /// The model was replaced: the selected tags, dimension and mark were the old one's.
    pub(crate) fn drop_annotations(&mut self) {
        self.ann = Default::default();
        self.marks = Default::default();
    }

    pub fn refit(&mut self) {
        self.fitted = None;
    }

    /// The drawn drawing (cached by view and model revision).
    fn drawing(&mut self, ed: &Editor, id: i64) -> Option<&Drawing> {
        let pl = self.plan_level;
        let key: RegenKey = (pl, id, ed.revision);
        let fresh = matches!(&self.cache, Some((l, i, r, _)) if (*l, *i, *r) == key);
        if !fresh {
            self.rebuild(ed, key);
        }
        // a stale drawing of the same view stands in while a worker rebuilds it
        match &self.cache {
            Some((l, i, _, d)) if (*l, *i) == (pl, id) => Some(d),
            _ => None,
        }
    }

    /// Brings the drawing to `key`: in place, or on a worker for a view that was slow and for
    /// the first picture of a large model (latest wins: a new key drops the old rebuild).
    fn rebuild(&mut self, ed: &Editor, key: RegenKey) {
        if let Some(r) = &mut self.regen {
            if r.key == key {
                match r.job.poll() {
                    crate::jobs::Poll::Running => return,
                    crate::jobs::Poll::Done(d) => {
                        self.slow = (r.job.elapsed() > SLOW_REGEN).then_some((key.0, key.1));
                        self.cache = Some((key.0, key.1, key.2, d));
                    }
                    // the stale drawing stays
                    _ => {}
                }
                self.regen = None;
                return;
            }
            r.job.cancel();
            self.regen = None;
        }
        if self.skip == Some(key) {
            return;
        }
        let (pl, id, _) = key;
        let first = !matches!(&self.cache, Some((l, i, ..)) if (*l, *i) == (pl, id));
        if ed.bg && (self.slow == Some((pl, id)) || (first && ed.large_model())) {
            if let Some(job) = spawn_regen(ed, pl, id) {
                self.regen = Some(Regen { key, job });
                return;
            }
        }
        let t0 = web_time::Instant::now();
        let d = match pl {
            Some(level) => ed
                .model
                .plan_view_ranged(level, level_grids(ed, level))
                .ok()
                .map(crate::view_panes::plan_as_drawing),
            None => ed.draw_view(id),
        };
        self.slow = (t0.elapsed().as_secs_f64() > SLOW_REGEN).then_some((pl, id));
        self.cache = d.map(|d| (pl, id, key.2, screen_drawing(d)));
    }

    /// The running rebuild for the status bar.
    pub fn regen_view(&self) -> Option<crate::jobs::JobView> {
        self.regen.as_ref().map(|r| r.job.view(&["job.stage.kernel"], None))
    }

    /// Stops the running rebuild; the drawing on screen stays until the next edit.
    pub fn cancel_regen(&mut self) {
        if let Some(r) = &self.regen {
            r.job.cancel();
            self.skip = Some(r.key);
        }
    }

    /// Tags of `level`, read again after a model edit.
    fn plan_tags(&mut self, ed: &Editor, level: i64) -> &[ddc_model::Tag] {
        let fresh = matches!(&self.tags, Some((l, r, _)) if *l == level && *r == ed.revision);
        if !fresh {
            self.tags = Some((level, ed.revision, ed.model.tags(level).unwrap_or_default()));
        }
        self.tags.as_ref().map_or(&[], |c| c.2.as_slice())
    }

    /// Shows the plan of `level` at `center` and `scale` (the live plan handing its place over).
    pub fn place_plan(&mut self, level: i64, center: V2, scale: f64) {
        self.plan_level = Some(level);
        self.center = center;
        self.scale = scale;
        self.fitted = Some(PLAN_ID);
    }

    /// Shows the plan of `level` (or the view again with `None`); the scale is fitted anew.
    pub fn set_plan(&mut self, level: Option<i64>) {
        if self.plan_level != level {
            self.plan_level = level;
            self.fitted = None;
        }
    }

    /// Fixes the zoom and the centre of view `id`, so a caller knows the pixel of every point.
    pub fn pin(&mut self, id: i64, center: V2, scale: f64) {
        self.center = center;
        self.scale = scale;
        self.fitted = Some(id);
    }

    pub fn fit(&mut self, ed: &Editor, id: i64, size: Vec2) {
        let Some(bb) = self.drawing(ed, id).and_then(extent) else {
            return;
        };
        let (w, h) = ((bb[2] - bb[0]).max(1.0), (bb[3] - bb[1]).max(1.0));
        // left: dimension chain, right: level marks, top: grid bubbles
        let sx = (size.x as f64 - 220.0).max(80.0) / w;
        let sy = (size.y as f64 - 160.0).max(80.0) / h;
        self.scale = sx.min(sy).clamp(4.0, 600.0);
        self.center = v2(
            (bb[0] + bb[2]) / 2.0 - 10.0 / self.scale,
            (bb[1] + bb[3]) / 2.0,
        );
        self.fitted = Some(id);
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ed: &mut Editor,
        id: i64,
        t: &Tokens,
        vis: &crate::isolate::Vis,
        ms: &mut Option<crate::tools::measure::MeasureTool>,
    ) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        crate::shell::pane_focus::canvas_role(ui.ctx(), &resp);
        if self.fitted != Some(id) || self.scale <= 0.0 {
            self.fit(ed, id, rect.size());
        }
        // navigation: middle/left drag on empty space pans, wheel zooms to the cursor
        let s = self.scale;
        let old_left = resp.dragged_by(egui::PointerButton::Primary)
            && !resp.drag_started_by(egui::PointerButton::Primary)
            && !crate::annot_text::dragging()
            && !self.edit.dragging()
            && !self.crop.dragging()
            && !self.ann.active()
            && !self.marks.active();
        // a section with nothing to fit has no scale yet: nothing to pan or zoom by
        if s > 0.0 {
            let nav = crate::nav_cursor::nav_2d(&resp, ui, old_left, crate::nav_cursor::scroll_zoom(0.0025));
            (self.center, self.scale) = nav.apply(self.center, s, rect.center(), (4.0, 3000.0));
        }
        if resp.double_clicked_by(egui::PointerButton::Middle) {
            self.fitted = None;
            ui.ctx().request_repaint();
        }
        let hover = resp.hover_pos();
        let c0 = rect.center();
        if ui.input(|i| i.key_pressed(egui::Key::Escape))
            && crate::ui_kit::canvas_owns_keys(ui.ctx())
            && !ui.ctx().wants_keyboard_input()
        {
            if self.edit.dragging() {
                self.edit.cancel();
            } else if self.frame.take().is_some() {
            } else if self.level_tool {
                self.level_tool = false;
            } else if let Some(m) = ms.as_mut().filter(|_| self.plan_level.is_none()) {
                if matches!(m.escape(), crate::tools::measure::MeasureOut::Exit) {
                    *ms = None;
                }
            } else {
                ed.selection.clear();
            }
        }
        if let Some(m) = ms.as_mut().filter(|_| self.plan_level.is_none()) {
            if crate::ui_kit::canvas_owns_keys(ui.ctx()) && !ui.ctx().wants_keyboard_input() {
                for e in ui.input(|i| i.events.clone()) {
                    match e {
                        egui::Event::Copy => {
                            if let Some(value) = m.selected_text(ed) {
                                crate::tools::measure::copy(ui.ctx(), ed, &value);
                            }
                        }
                        egui::Event::Key { key: egui::Key::Delete | egui::Key::Backspace, pressed: true, .. } => {
                            m.delete_selected(ed);
                        }
                        _ => {}
                    }
                }
            }
        }
        let level_tool = self.level_tool && self.plan_level.is_none();
        let plan_level = self.plan_level;
        let (cx, cy, s) = (self.center.x, self.center.y, self.scale);
        let to_s = move |p: (f64, f64)| {
            Pos2::new(
                c0.x + ((p.0 - cx) * s) as f32,
                c0.y - ((p.1 - cy) * s) as f32,
            )
        };
        let to_w = move |p: Pos2| v2(cx + (p.x - c0.x) as f64 / s, cy - (p.y - c0.y) as f64 / s);
        let full = ui.painter_at(rect);
        full.rect_filled(rect, 0.0, t.paper);
        // a cropped section or elevation is drawn only inside its region; the frame stays whole
        let to_v = move |p: V2| to_s((p.x, p.y));
        let crop = match plan_level {
            None => self.crop.crop(ed, ddc_model::ViewKey::Section(id)).map(|c| crate::plan_crop::screen(c, &to_v)),
            Some(_) => None,
        };
        if let Some(r) = crop {
            self.crop.paint(&full, r, t);
        }
        let painter = match crop {
            Some(r) => full.with_clip_rect(r.intersect(rect)),
            None => full,
        };
        let spec = ed.view_spec(id).cloned();
        self.pointer = match (&spec, hover, plan_level) {
            (Some(sp), Some(h), None) => self.adapter(id, sp, c0).map(|a| {
                use crate::interact::ViewAdapter;
                a.pointer([h.x, h.y])
            }),
            _ => None,
        };
        let units = ed.tool.units;
        let drawing = self.drawing(ed, id).cloned();
        let kind = spec.as_ref().map_or(ViewKind::Section, |s| s.kind);
        let hud_name = match plan_level {
            Some(l) => ed.levels().into_iter().find(|x| x.0 == l).map(|x| x.1).unwrap_or_default(),
            None => spec.as_ref().map(display_name).unwrap_or_default(),
        };
        // a sheet with nothing to fit keeps scale 0: the bar needs a real one
        let hud_scale = if self.scale > 0.0 { self.scale } else { 50.0 };
        let anno = plan_level.map_or(ddc_model::AnnoView::Section(id), ddc_model::AnnoView::Plan);
        let denom = ed.model.anno_scale(anno).unwrap_or(100.0);
        let hud = drawing
            .is_some()
            .then(|| crate::section_hud::parts(&painter, rect, &hud_name, denom, hud_scale, units, t));
        let mut fit_hot = false;
        if let Some(h) = hud.as_ref().filter(|h| crate::plan_hud::shown(h.hud.fit)) {
            let r = ui.interact(h.hud.fit, resp.id.with("hud.fit"), Sense::click());
            let label = h.fit.clone();
            r.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.clone())
            });
            fit_hot = r.hovered();
            if r.clicked() {
                self.refit();
                ui.ctx().request_repaint();
            }
            r.on_hover_text(crate::tr("cmd.view.zoom_fit.desc", &[]));
        }
        let stopped = self.skip == Some((plan_level, id, ed.revision));
        if drawing.is_none() && (spec.is_some() || plan_level.is_some()) && (self.regen.is_some() || stopped) {
            let title = crate::tr(if stopped { "job.cancelled" } else { "job.title.view" }, &[]);
            if stopped {
                let font = ddc_ui::theme::of(ui.ctx()).font(ddc_ui::theme::Role::Body);
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, title, font, t.text_dim);
            } else {
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ddc_ui::widgets::loading_state(ui, &ddc_ui::theme::of(ui.ctx()), &title);
                });
            }
            return;
        }
        if let Some(k) = crate::section_hud::section_empty_kind(drawing.as_ref(), kind) {
            if let Some(h) = &hud {
                crate::section_hud::paint(&painter, h, fit_hot, t);
            }
            let card = egui::Rect::from_min_max(
                Pos2::new(rect.left() + 12.0, rect.center().y - 72.0),
                Pos2::new(rect.right() - 12.0, rect.bottom() - 48.0),
            );
            let ru = crate::ui_lang_now();
            let clicked = ui
                .scope_builder(egui::UiBuilder::new().max_rect(card), |ui| {
                    ui.set_clip_rect(card.intersect(rect));
                    crate::ui_kit::empty_state_lang(ui, ru, k.what(), true)
                })
                .inner;
            if clicked {
                self.act = Some(k.action());
            }
            return;
        }
        let Some(mut d) = drawing else {
            return;
        };

        vis.filter_drawing(ed, &mut d);
        // parts hidden on screen give their place back, so the cuts join after the filter
        let mut lines = vec![];
        if plan_level.is_none() {
            if self.joined.as_ref().is_none_or(|j| j.0 != d.prims) {
                let j = ddc_model::cut_join::join(&d.prims);
                self.joined = Some((d.prims.clone(), j));
            }
            if let Some((_, j)) = &self.joined {
                d.prims.clone_from(&j.prims);
                lines.clone_from(&j.lines);
            }
        }
        let key = plan_level.map_or(ddc_model::ViewKey::Section(id), ddc_model::ViewKey::Plan);
        let gfx = crate::view_gfx_ui::layer(ed, key);
        gfx.paint.retain_prims(&mut d.prims);
        if plan_level.is_none() {
            // the marks stand where the user put them (the sheet's copy gets the same shifts)
            let _ = ed.model.place_view_hands(key, &mut d.prims);
        }
        // selection: the section under the cursor, else the nearest edge (5 px)
        let pick = |p: Pos2| -> Option<(&'static str, i64)> {
            let w = to_w(p);
            d.prims
                .iter()
                .rev()
                .find_map(|q| match q {
                    ViewPrim::SectionCut {
                        table,
                        element,
                        rings,
                        holes,
                        ..
                    } if inside(w, rings, holes) => Some((*table, *element)),
                    _ => None,
                })
                .or_else(|| {
                    d.prims
                        .iter()
                        .filter_map(|q| match q {
                            ViewPrim::Edge {
                                table,
                                element,
                                a,
                                b,
                                ..
                            } => Some((seg_dist(p, to_s(*a), to_s(*b)), *table, *element)),
                            _ => None,
                        })
                        .filter(|x| x.0 <= 5.0)
                        .min_by(|x, y| x.0.total_cmp(&y.0))
                        .map(|x| (x.1, x.2))
                })
        };
        // everything under the pointer, the click target first (Tab goes through it)
        let under = |p: Pos2| -> Vec<Sel> {
            let w = to_w(p);
            let mut near: Vec<(f32, &'static str, i64)> = vec![];
            let mut v: Vec<(&'static str, i64)> = vec![];
            for q in d.prims.iter().rev() {
                match q {
                    ViewPrim::SectionCut { table, element, rings, holes, .. } if inside(w, rings, holes) => v.push((*table, *element)),
                    ViewPrim::Edge { table, element, a, b, .. } => near.push((seg_dist(p, to_s(*a), to_s(*b)), *table, *element)),
                    _ => {}
                }
            }
            near.retain(|x| x.0 <= 5.0);
            near.sort_by(|x, y| x.0.total_cmp(&y.0));
            v.extend(near.into_iter().map(|x| (x.1, x.2)));
            let mut out: Vec<Sel> = vec![];
            for s in v.into_iter().filter_map(|(t, e)| sel_of(t, e)) {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
            out
        };
        let pro = crate::nav_scheme::is_pro();
        if let Some(h) = hover.filter(|_| pro) {
            self.tab.moved(h.x, h.y);
            let idle = plan_level.is_none() && !level_tool && !ed.opening_mode && ms.is_none();
            if idle && crate::ui_kit::canvas_owns_keys(ui.ctx()) && !ui.ctx().wants_keyboard_input() {
                if let Some(back) = crate::plan_view::idle_tab(ui) {
                    self.tab.step(h.x, h.y, back, || under(h));
                }
            }
        } else {
            self.tab.reset();
        }
        let chosen = self.tab.chosen();
        let hot = match chosen {
            Some(c) => d.prims.iter().find_map(|q| match q {
                ViewPrim::SectionCut { table, element, .. } | ViewPrim::Edge { table, element, .. } if sel_of(table, *element) == Some(c) => Some((*table, *element)),
                _ => None,
            }),
            None => hover.and_then(pick),
        };
        let anno_view = plan_level.map_or(ddc_model::AnnoView::Section(id), ddc_model::AnnoView::Plan);
        let anno_used = crate::annot_text::view_input(ui, &resp, ed, anno_view, &to_w);
        // a hosted family places on the wall under the section pointer
        let hosted = ed.opening_mode && plan_level.is_none() && self.pointer.is_some();
        let frame = spec.as_ref().filter(|_| plan_level.is_none()).and_then(|sp| {
            let (a, b) = sec::ends(sp);
            crate::section_edit::Frame::new(id, a, b, ed.elevation)
        });
        if let (true, Some(p)) = (hosted, self.pointer) {
            use crate::interact::{Btn, Input};
            ed.input(Input::Move(p));
            if resp.clicked() {
                ed.input(Input::Click(p, Btn::Left));
            }
        }
        // the measure tool picks points of the cut plane (the same record the plan saves)
        let measuring = ms.is_some() && plan_level.is_none();
        // on the click only: a pointer passing over the pane keeps the plan's tool and its picks
        if let Some(m) = ms.as_mut().filter(|_| measuring && resp.clicked()) {
            m.fit_section();
        }
        // distances are between points of the drawing: the pointer goes to the one near it
        let by_points = |m: &crate::tools::measure::MeasureTool| {
            use crate::edit3d::measure_saved::Mode;
            // a face mode turns into Distance on the click, so it snaps as one
            !matches!(m.mode, Mode::Point | Mode::Radius | Mode::Chain)
        };
        let measure_snap = match (ms.as_ref().filter(|m| measuring && by_points(m)), hover) {
            (Some(_), Some(h)) if !ed.tool.no_snap => {
                let w = to_w(h);
                crate::tools::measure::section_snap(&d.prims, (w.x, w.y), 12.0 / s)
            }
            _ => None,
        };
        if let (Some(sn), Some(sp)) = (measure_snap, &spec) {
            let at = to_s((sn.p.x, sn.p.y));
            self.pointer = self.adapter(id, sp, c0).map(|a| {
                use crate::interact::ViewAdapter;
                a.pointer([at.x, at.y])
            });
        }
        // a click while the number field is open belongs to the field, not to the cut
        let field_open = ms.as_ref().is_some_and(|m| m.edit.is_some());
        if let (true, true, Some(m)) = (measuring && !field_open, resp.clicked(), ms.as_mut()) {
            use crate::tools::measure::MeasureOut as O;
            // a click on a value picks it, unless a point is wanted there
            let on_value = m.picks.is_empty()
                && measure_snap.is_none()
                && match (&spec, resp.interact_pointer_pos()) {
                    (Some(sp), Some(at)) => self.adapter(id, sp, c0).is_some_and(|ad| {
                        let to_screen = |q: [f64; 3]| crate::tools::measure::section_screen(&ad, q);
                        m.select_on(ed, ddc_model::ViewKey::Section(id), at, &to_screen, 12.0)
                    }),
                    _ => false,
                };
            if on_value {
                let value = m.selected_text(ed).unwrap_or_default();
                crate::tools::measure::copy(ui.ctx(), ed, &value);
            }
            let out = match self.pointer.filter(|_| !on_value).and_then(|p| p.point()) {
                Some(q) => m.click_point(ed, ddc_model::ViewKey::Section(id), [q.x, q.y, q.z]),
                None => O::Nothing,
            };
            match out {
                O::Exit => *ms = None,
                O::Refused(m) => ed.say(crate::status::Severity::Refusal, m),
                O::Error(m) => ed.say(crate::status::Severity::Error, m),
                O::Done | O::Nothing => {}
            }
        }
        let crop_took = plan_level.is_none()
            && !level_tool
            && !measuring
            && self.crop.input(ui, &resp, ed, ddc_model::ViewKey::Section(id), &to_v, &to_w);
        let free = !crop_took && !level_tool && !hosted && !measuring && !crate::annot_text::dragging();
        let ann_took = free
            && match plan_level {
                Some(l) => {
                    let (r, to_m) = (crate::overlay::GRIP_HIT_PX as f64 / s, |p: Pos2| to_w(p));
                    self.ann.input(ui, &resp, ed, l, l, 0.0, &to_m, r)
                }
                None if spec.is_some() => {
                    let handles = crate::modify_tools::ann_edit::mark_handles(&d.prims);
                    let r = crate::overlay::GRIP_HIT_PX as f64 / s;
                    self.marks.input(ui, &resp, ed, key, &handles, &|p| to_w(p), r)
                }
                None => false,
            };
        let editing = free && !ann_took && !(crate::nav_scheme::key_nav(ui) && ui.input(|i| i.pointer.primary_down()));
        let mut took = false;
        match &frame {
            Some(f) if editing => {
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                        let r = (crate::overlay::GRIP_HIT_PX as f64) / s;
                        let body = pick(p).and_then(|(tb, el)| sel_of(tb, el));
                        took = self.edit.press(ed, f, to_w(p), r, body);
                    }
                }
                if let Some(p) = resp.interact_pointer_pos() {
                    self.edit.drag_to(ed, f, to_w(p), ui.input(|i| i.modifiers.shift));
                }
                if resp.drag_stopped_by(egui::PointerButton::Primary) {
                    self.edit.release(ed);
                } else if !resp.dragged_by(egui::PointerButton::Primary) {
                    self.edit.cancel();
                }
            }
            _ => self.edit.cancel(),
        }
        if !editing {
            self.frame = None;
        } else if pro && !took && resp.drag_started_by(egui::PointerButton::Primary) {
            self.frame = ui.input(|i| i.pointer.press_origin()).map(|p| (p, p));
        }
        if let Some((from, _)) = self.frame {
            let to = resp.interact_pointer_pos().or(hover).unwrap_or(from);
            let mode = crate::selection::BoxMode::from_drag(from.x, to.x);
            if resp.drag_stopped_by(egui::PointerButton::Primary) {
                self.frame = None;
                let found = framed(&d, to_w(from), to_w(to), mode);
                let m = ui.input(|i| i.modifiers);
                ed.selection = crate::selection::combine(&ed.selection, &found, m.command, m.shift);
            } else if resp.dragged_by(egui::PointerButton::Primary) {
                self.frame = Some((from, to));
            } else {
                self.frame = None;
            }
        }
        if resp.clicked() && !crop_took && !level_tool && !anno_used && !hosted && !measuring && !ann_took {
            let m = if pro { ui.input(|i| i.modifiers) } else { egui::Modifiers::NONE };
            let new: Vec<Sel> = chosen
                .or_else(|| resp.interact_pointer_pos().and_then(pick).and_then(|(tb, el)| sel_of(tb, el)))
                .into_iter()
                .collect();
            ed.selection = crate::selection::combine(&ed.selection, &new, m.command, m.shift);
            self.tab.reset();
        }
        if hot.is_some() && !resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        // layer 1: grids and levels (under the drawing), 2: projections, 3: sections, 4: labels
        let anno = t.projected;
        let lw = t.lw;
        let small = egui::FontId::new(
            ddc_ui::theme::type_size::CAPTION,
            ddc_ui::theme::family(ddc_ui::theme::W_REGULAR),
        );
        let strong = egui::FontId::new(
            ddc_ui::theme::type_size::LABEL,
            ddc_ui::theme::family(ddc_ui::theme::W_SEMIBOLD),
        );
        for p in &d.prims {
            if let ViewPrim::Grid { label, a, b, .. } = p {
                let (pa, pb) = (to_s(*a), to_s(*b));
                let (lo, hi) = if pa.y > pb.y { (pa, pb) } else { (pb, pa) };
                let st = Stroke::new(lw[3], anno.gamma_multiply(0.8));
                dash_dot(&painter, lo, hi, st);
                let r = 11.0;
                let c = hi - Vec2::new(0.0, r);
                painter.circle(c, r, t.paper, Stroke::new(lw[3], anno));
                painter.text(
                    c,
                    egui::Align2::CENTER_CENTER,
                    label,
                    strong.clone(),
                    t.text,
                );
            }
        }
        let rx = d
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Level { b, .. } => Some(to_s(*b).x),
                _ => None,
            })
            .fold(f32::MIN, f32::max);
        for p in &d.prims {
            if let ViewPrim::Level {
                name, elevation, a, ..
            } = p
            {
                let (pa, pb) = (to_s(*a), egui::pos2(rx, to_s(*a).y));
                let st = Stroke::new(lw[3], anno);
                painter.extend(egui::Shape::dashed_line(&[pa, pb], st, 14.0, 4.0));
                // elevation symbol: triangle with its apex on the line, a flag with elevation and name
                let tip = pb + Vec2::new(10.0, 0.0);
                painter.line_segment([pb, tip + Vec2::new(70.0, 0.0)], st);
                painter.add(egui::Shape::convex_polygon(
                    vec![tip, tip + Vec2::new(-6.0, -9.0), tip + Vec2::new(6.0, -9.0)],
                    t.paper,
                    Stroke::new(lw[3], t.text),
                ));
                painter.line_segment(
                    [tip + Vec2::new(0.0, -9.0), tip + Vec2::new(0.0, -26.0)],
                    st,
                );
                painter.line_segment(
                    [tip + Vec2::new(0.0, -26.0), tip + Vec2::new(70.0, -26.0)],
                    st,
                );
                painter.text(
                    tip + Vec2::new(6.0, -27.0),
                    egui::Align2::LEFT_BOTTOM,
                    crate::editor::levels::elevation_mark(
                        *elevation,
                        units,
                        crate::ui_is_ru(),
                    ),
                    strong.clone(),
                    t.text,
                );
                painter.text(
                    tip + Vec2::new(6.0, -12.0),
                    egui::Align2::LEFT_BOTTOM,
                    name,
                    small.clone(),
                    t.text_dim,
                );
            }
        }
        let col_of = |tb: &str, el: i64, base: Color32| {
            if selected(ed, tb, el) {
                t.accent
            } else if hot.is_some_and(|h| h.0 == tb && h.1 == el) {
                t.ov().hover
            } else {
                base
            }
        };
        for p in &d.prims {
            if let ViewPrim::Edge {
                table,
                element,
                class,
                a,
                b,
            } = p
            {
                let (w, base) = match class {
                    LineClass::Projection => (lw[1], t.cut),
                    LineClass::Beyond | LineClass::Overhead => (lw[2], t.beyond),
                };
                let base = gfx.line_at(table, *element, base);
                let col = col_of(table, *element, base);
                let w = gfx.width_at(table, *element, if col == base { w } else { w + 0.5 });
                painter.line_segment([to_s(*a), to_s(*b)], Stroke::new(w, col));
            }
        }
        let hatch_st = Stroke::new(0.6, t.cut.gamma_multiply(0.35));
        for (i, p) in d.prims.iter().enumerate() {
            if let ViewPrim::SectionCut {
                table,
                element,
                material,
                rings,
                holes,
            } = p
            {
                let mut all: Vec<Vec<Pos2>> = vec![rings.iter().map(|&q| to_s(q)).collect()];
                all.extend(holes.iter().map(|h| h.iter().map(|&q| to_s(q)).collect()));
                let k = mat_class(material);
                let sel = selected(ed, table, *element);
                let is_hot = hot == Some((*table, *element));
                let base = gfx.fill_at(table, *element, cut_color(material, &gfx, t));
                let fill = t.ov().state_fill(sel, base);
                paint_material_cut(&painter, &all, material, &gfx, fill, hatch_st);
                let w = gfx.width_at(
                    table,
                    *element,
                    if k == 3 || k == 4 { lw[1] } else { lw[0] },
                );
                let line = gfx.line_at(table, *element, t.cut);
                let st = |w: f32| t.ov().state(sel, is_hot, Stroke::new(w, line));
                let Some(own) = lines.get(i).filter(|_| !sel && !is_hot) else {
                    for r in all {
                        painter.add(egui::Shape::closed_line(r, st(w)));
                    }
                    continue;
                };
                for l in own {
                    let w = match l.kind {
                        CutEdge::Outer => w,
                        CutEdge::Joint | CutEdge::Ground => w.min(lw[1]),
                        CutEdge::Layer => w.min(lw[2]),
                    };
                    let pts = l.pts.iter().map(|&q| to_s(q)).collect();
                    let shape = if l.closed { egui::Shape::closed_line(pts, st(w)) } else { egui::Shape::line(pts, st(w)) };
                    painter.add(shape);
                }
            }
        }
        // storey height chain on the left: extension lines, 45-degree ticks, text along the line
        for p in &d.prims {
            if let ViewPrim::Dim {
                chain, a, b, value, ..
            } = p
            {
                let off = 28.0 + 22.0 * *chain as f32;
                let (pa, pb) = (to_s(*a), to_s(*b));
                let x = pa.x - off;
                let (da, db) = (egui::pos2(x, pa.y), egui::pos2(x, pb.y));
                let st = Stroke::new(lw[3], anno);
                for (g, q) in [(pa, da), (pb, db)] {
                    painter.line_segment([g - Vec2::new(4.0, 0.0), q - Vec2::new(4.0, 0.0)], st);
                    painter.line_segment([q + Vec2::new(-4.0, 4.0), q + Vec2::new(4.0, -4.0)], st);
                }
                painter.line_segment([da, db], st);
                let g = painter.layout_no_wrap(
                    format_length(*value, units),
                    egui::FontId::new(
                        ddc_ui::theme::type_size::CAPTION,
                        ddc_ui::theme::family(ddc_ui::theme::W_REGULAR),
                    ),
                    t.text,
                );
                let mid = egui::pos2(x - 3.0, (da.y + db.y) / 2.0 + g.size().x / 2.0);
                painter.add(
                    egui::epaint::TextShape::new(mid - Vec2::new(g.size().y, 0.0), g, t.text)
                        .with_angle(-std::f32::consts::FRAC_PI_2),
                );
            }
        }
        for p in &d.prims {
            if let ViewPrim::RoomTag {
                pos, name, number, ..
            } = p
            {
                let label = if number.is_empty() {
                    name.clone()
                } else {
                    format!("{number} · {name}")
                };
                let c = to_s(*pos);
                let g = painter.layout_no_wrap(label, small.clone(), t.text_dim);
                let r = egui::Rect::from_center_size(c, g.size()).expand2(Vec2::new(4.0, 2.0));
                painter.rect_filled(r, ddc_ui::theme::radius::SM, t.paper.gamma_multiply(0.9));
                painter.galley(r.min + Vec2::new(4.0, 2.0), g, t.text_dim);
            }
        }
        let anno_to_s = |q: V2| to_s((q.x, q.y));
        if let Some(l) = plan_level {
            // dimensions and tags of that level as its live plan draws them
            crate::modify_tools::dims::draw_level(&painter, ed, l, &anno_to_s, t);
            let tags = self.plan_tags(ed, l);
            crate::modify_tools::tags::draw_tag_list(&painter, tags, &anno_to_s, t, None);
            self.ann.draw(ed, &painter, &|q| to_s((q.x, q.y)), t);
        } else if spec.is_some() {
            let handles = crate::modify_tools::ann_edit::mark_handles(&d.prims);
            self.marks.draw(&painter, &handles, &|q| to_s((q.x, q.y)), t);
        }
        crate::annot_text::draw(ui, &painter, rect, ed, t, &anno_to_s, anno_view);
        // tool preview (session, else the wall draft of the plan) as its cut by this view
        let ad = spec.as_ref().filter(|_| plan_level.is_none()).and_then(|sp| self.adapter(id, sp, c0));
        if let Some(ad) = ad {
            let prims = ed.preview_prims();
            if !prims.0.is_empty() {
                let draws = crate::interact::preview::draws(&prims.0, &ad);
                crate::overlay::paint_preview(&painter, &draws, t.ov(), &|v| {
                    crate::units::display_length(v, units)
                });
            }
        }
        // view title
        if let Some(sp) = &spec {
            let kind = match sp.kind {
                ViewKind::Section => crate::tr("edit_panels.sv.section", &[]),
                ViewKind::Elevation => crate::tr("edit_panels.sv.elevation", &[]),
            };
            let name = display_name(sp);
            let kind_other = match sp.kind {
                ViewKind::Section => crate::tr_lang(!crate::ui_lang_now(), "edit_panels.sv.section", &[]),
                ViewKind::Elevation => crate::tr_lang(!crate::ui_lang_now(), "edit_panels.sv.elevation", &[]),
            };
            let title = if name.starts_with(&kind)
                || name.starts_with(&kind_other)
                || name.to_lowercase().contains(&kind.to_lowercase())
            {
                name
            } else {
                format!("{kind} · {name}")
            };
            let g = painter.layout_no_wrap(title, strong, t.text);
            let r = egui::Rect::from_min_size(rect.min + Vec2::new(16.0, 12.0), g.size())
                .expand2(Vec2::new(8.0, 4.0));
            painter.rect(
                r,
                4.0,
                t.panel,
                Stroke::new(1.0, t.border),
                egui::StrokeKind::Inside,
            );
            painter.galley(rect.min + Vec2::new(16.0, 12.0), g, t.text);
        }
        if let Some((a, b)) = self.frame {
            crate::overlay::rubber_band(&painter, egui::Rect::from_two_pos(a, b), b.x < a.x, &t.ov());
        }
        match plan_level {
            Some(l) => crate::wp_views::paint_level(&painter, ed, l, rect, &to_s, &to_w, t),
            None => crate::wp_views::paint_section(&painter, ed, id, rect, &to_s, &to_w, t),
        }
        if let (None, Some(sp)) = (plan_level, &spec) {
            if let Some(ad) = self.adapter(id, sp, c0) {
                let to_screen = |q: [f64; 3]| crate::tools::measure::section_screen(&ad, q);
                crate::tools::measure::draw_section(&painter, ed, id, &to_screen, t);
                if let Some(m) = ms.as_ref().filter(|_| measuring) {
                    let picks: Vec<_> = m.picks.points(&ed.model).into_iter().filter_map(to_screen).collect();
                    crate::tools::measure::paint_picks(&painter, &picks, ui.ctx().pointer_hover_pos(), t);
                }
            }
        }
        if let Some(sn) = measure_snap {
            crate::plan_view::snap_marker(&painter, &to_v, sn, &[sn], 0, None, &t.ov());
        }
        if let Some(f) = frame.as_ref().filter(|_| editing) {
            let ghost = Stroke::new(1.5, t.ov().preview);
            if let Some(v) = self.edit.body_ghost() {
                let at = |q: (f64, f64)| to_s((q.0 + v.x, q.1 + v.y));
                for p in &d.prims {
                    match p {
                        ViewPrim::Edge { table, element, a, b, .. } if selected(ed, table, *element) => {
                            painter.line_segment([at(*a), at(*b)], ghost);
                        }
                        ViewPrim::SectionCut { table, element, rings, .. } if selected(ed, table, *element) => {
                            painter.add(egui::Shape::closed_line(rings.iter().map(|q| at(*q)).collect(), ghost));
                        }
                        _ => {}
                    }
                }
            }
            let to_screen = |q: V2| to_s((q.x, q.y));
            self.edit.paint(&painter, ed, f, &to_screen, hover, t.ov());
        }
        if let Some(h) = &hud {
            crate::section_hud::paint(&painter, h, fit_hot, t);
        }
        if level_tool {
            crate::tools::level_overlay(&painter, rect, t, ed, hover.map(|h| (h, to_w(h).y)));
            if let Some(q) = resp
                .clicked()
                .then(|| resp.interact_pointer_pos())
                .flatten()
            {
                crate::tools::level_place(ed, to_w(q).y);
            }
        }
        if let (true, Some(mode)) = (measuring, ms.as_ref().map(|m| m.mode)) {
            use crate::edit3d::measure_saved::Mode;
            use crate::tools::measure as tm;
            let view = ddc_model::ViewKey::Section(id);
            let any = !tm::shown(ed, &[view]).is_empty();
            let at = rect.left_top() + Vec2::new(12.0, 52.0);
            let modes = [Mode::Distance, Mode::Angle, Mode::Slope];
            match tm::strip(ui.ctx(), "section", at, mode, &modes, false, any) {
                Some(tm::StripAct::Mode(m)) => *ms = Some(tm::MeasureTool::new(m)),
                Some(tm::StripAct::DeleteAll) => {
                    let ids = tm::shown(ed, &[view]).iter().map(|i| i.id).collect();
                    tm::delete(ed, ids);
                }
                Some(tm::StripAct::Keep) | None => {}
            }
            tm::list(ui.ctx(), ed, "section", &[view]);
            let zoom = tm::take_zoom(ui.ctx(), "section");
            if let (Some(q), Some(sp)) = (zoom, &spec) {
                let screen = self.adapter(id, sp, c0).and_then(|ad| tm::section_screen(&ad, q));
                if let Some(screen) = screen {
                    self.center = to_w(screen);
                }
            }
        }
    }
}

fn dash_dot(p: &egui::Painter, a: Pos2, b: Pos2, st: Stroke) {
    let len = (b - a).length();
    if len < 1.0 {
        return;
    }
    let d = (b - a) / len;
    let mut x = 0.0;
    while x < len {
        let e = (x + 16.0).min(len);
        p.line_segment([a + d * x, a + d * e], st);
        let dot = x + 20.0;
        if dot < len {
            p.line_segment([a + d * dot, a + d * (dot + 1.5).min(len)], st);
        }
        x += 24.0;
    }
}

/// Short view label in a mark: section number or compass-side letter.
pub fn mark_label(s: &SectionSpec) -> String {
    match s.name.as_str() {
        "North" => crate::tr("edit_panels.sv.mark.north", &[]),
        "South" => crate::tr("edit_panels.sv.mark.south", &[]),
        "East" => crate::tr("edit_panels.sv.mark.east", &[]),
        "West" => crate::tr("edit_panels.sv.mark.west", &[]),
        n => n
            .rsplit(' ')
            .next()
            .filter(|w| !w.is_empty() && w.chars().count() <= 3)
            .unwrap_or("?")
            .to_string(),
    }
}

/// Section and elevation marks on the plan; handles on the view under the cursor or being dragged;
/// the draft of the "Section" tool is drawn in the preview colour.
pub fn plan_marks(
    painter: &egui::Painter,
    ed: &Editor,
    to_s: &impl Fn(V2) -> Pos2,
    t: &Tokens,
    px: f64,
    cursor: Option<V2>,
    preview: Color32,
) {
    let near = |s: &SectionSpec| {
        cursor.is_some_and(|c| {
            let (a, b) = sec::ends(s);
            seg_dist(to_s(c), to_s(a), to_s(b)) < 36.0
                || sec::grips(s, px)
                    .iter()
                    .any(|(_, q)| (to_s(*q) - to_s(c)).length() < 24.0)
        })
    };
    for (id, _) in &ed.views {
        let Some(s) = ed.live_view(*id) else { continue };
        let dragging = ed.vdrag.as_ref().is_some_and(|d| d.id == *id);
        let col = if dragging { t.accent } else { t.cut };
        draw_mark(painter, s, to_s, t, col);
        if let Some(l) = crate::sheet_view::xref_label(ed, *id) {
            painter.text(
                to_s(sec::ends(s).1) + Vec2::new(10.0, -14.0),
                egui::Align2::LEFT_BOTTOM,
                l,
                ddc_ui::typo::font(ddc_ui::theme::Role::CanvasLabel),
                t.text_dim,
            );
        }
        if dragging || (!ed.tool_armed() && near(s)) {
            draw_grips(painter, s, to_s, t, px);
        }
    }
    if let Some(tl) = ed.section_tool() {
        if let (Some(a), Some(c)) = (tl.a, tl.cursor) {
            painter.circle_filled(to_s(a), 3.0, preview);
            painter.circle_filled(to_s(c), 3.0, preview);
        }
        if let Some(s) = ed.section_preview() {
            draw_mark(painter, &s, to_s, t, preview);
        }
    }
}

fn draw_mark(
    painter: &egui::Painter,
    s: &SectionSpec,
    to_s: &impl Fn(V2) -> Pos2,
    t: &Tokens,
    col: Color32,
) {
    let (a, b) = sec::ends(s);
    let n = sec::look(s);
    let line: Vec<Pos2> = ddc_model::section_steps::path(s).into_iter().map(|p| to_s(v2(p.0, p.1))).collect();
    let (Some(&pa), Some(&pb)) = (line.first(), line.last()) else { return };
    let dir = to_s(b) - to_s(a);
    let len = dir.length();
    if len < 2.0 {
        return;
    }
    let dir = dir / len;
    let nn = (to_s(a + n) - pa).normalized();
    let label = mark_label(s);
    let font = egui::FontId::new(
        ddc_ui::theme::type_size::CAPTION,
        ddc_ui::theme::family(ddc_ui::theme::W_SEMIBOLD),
    );
    match s.kind {
        ViewKind::Section => {
            // view depth: thin dashed line
            let deep = to_s(a + n * s.depth) - to_s(a);
            let far = [pa + deep, pb + deep];
            let faint = Stroke::new(1.0, col.gamma_multiply(0.28));
            painter.extend(egui::Shape::dashed_line(
                &[pa, far[0], far[1], pb],
                faint,
                5.0,
                4.0,
            ));
            // line: thin dash-dot, thickened dashes at the ends
            for w in line.windows(2) {
                dash_dot(painter, w[0], w[1], Stroke::new(1.0, col));
            }
            // every corner of a jog is a thick angle
            for w in line.windows(3) {
                for to in [w[0], w[2]] {
                    let l = (to - w[1]).length();
                    if l > 0.5 {
                        painter.line_segment([w[1], w[1] + (to - w[1]) * (10.0f32.min(l / 2.0) / l)], Stroke::new(2.6, col));
                    }
                }
            }
            let end = 18.0f32.min(line[0].distance(line[1]) / 2.0).min(line[line.len() - 1].distance(line[line.len() - 2]) / 2.0);
            painter.line_segment([pa, pa + dir * end], Stroke::new(2.6, col));
            painter.line_segment([pb, pb - dir * end], Stroke::new(2.6, col));
            for (p, out) in [(pa, -dir), (pb, dir)] {
                // viewing arrow at the end and a numbered circle behind it
                let base = p + out * 4.0;
                painter.add(egui::Shape::convex_polygon(
                    vec![base + nn * 14.0, base - out * 5.0, base + out * 5.0],
                    col,
                    Stroke::NONE,
                ));
                let c = p + out * 16.0;
                painter.circle(c, 10.0, t.paper, Stroke::new(1.4, col));
                painter.text(c, egui::Align2::CENTER_CENTER, &label, font.clone(), col);
            }
        }
        ViewKind::Elevation => {
            let m = to_s((a + b) * 0.5);
            let faint = Stroke::new(1.0, col.gamma_multiply(0.22));
            painter.extend(egui::Shape::dashed_line(&[pa, pb], faint, 3.0, 5.0));
            // elevation mark: a circle with a letter and a filled wedge toward the view direction
            let r = 11.0;
            let tip = m + nn * (r + 9.0);
            let side = nn.rot90() * (r * 0.75);
            painter.add(egui::Shape::convex_polygon(
                vec![tip, m + side, m - side],
                col,
                Stroke::NONE,
            ));
            painter.circle(m, r, t.paper, Stroke::new(1.4, col));
            painter.text(m, egui::Align2::CENTER_CENTER, &label, font, col);
        }
    }
}

fn draw_grips(
    painter: &egui::Painter,
    s: &SectionSpec,
    to_s: &impl Fn(V2) -> Pos2,
    t: &Tokens,
    px: f64,
) {
    use crate::overlay::{self, Grip as Shape};
    let ov = t.ov();
    let cursor = painter.ctx().input(|i| i.pointer.hover_pos());
    for (g, q) in sec::grips(s, px) {
        let p = to_s(q);
        let hot = cursor.is_some_and(|h| h.distance(p) < overlay::GRIP_HIT_PX);
        match g {
            Grip::A | Grip::B => {
                if s.kind == ViewKind::Section {
                    overlay::grip(painter, p, Shape::Square, hot, ov);
                }
            }
            Grip::Depth => {
                if s.kind == ViewKind::Section {
                    overlay::grip(painter, p, Shape::Diamond, hot, ov);
                }
            }
            // flip: a double arrow across the line
            Grip::Flip => {
                let dir = to_s(q + sec::look(s)) - p;
                overlay::grip(painter, p, Shape::Arrows(dir), hot, ov);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first picture of a large model comes from a worker, also after an edit and an undo
    /// in between, and is the one drawn in place; stopped, it does not start again by itself.
    #[test]
    fn the_first_section_of_a_large_model_comes_from_a_worker() {
        use crate::elem::big_model::{storey, types};
        let mut ed = Editor::new_in_memory().unwrap();
        let ty = types(&mut ed.model);
        let lv = ed.level;
        let w = storey(&mut ed.model, lv, ty, 3, 2);
        let spec = SectionSpec { kind: ViewKind::Section, name: "S".into(), a: (-2.0, 2.5), b: (30.0, 2.5), depth: 12.0, far_clip: true, steps: vec![] };
        let id = ed.model.add_view_def(&spec).unwrap();
        ed.reload().unwrap();
        ed.bg = true;
        ed.set_large(0);
        let mut v = SectionView::default();
        assert!(v.drawing(&ed, id).is_none() && v.regen.is_some(), "nothing is drawn in place");
        assert!(crate::shell::panels::edit_walls(&mut ed, &w[..2], None, Some(2.6)));
        v.drawing(&ed, id);
        ed.undo();
        assert!(crate::shell::panels::edit_walls(&mut ed, &w[1..3], None, Some(2.7)));
        let t = web_time::Instant::now();
        let want = screen_drawing(ed.draw_view(id).unwrap());
        while v.drawing(&ed, id).is_none() || v.regen.is_some() {
            assert!(t.elapsed().as_secs() < 120, "the section never came");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!want.prims.is_empty());
        assert_eq!(v.drawing(&ed, id), Some(&want));
        let mut v = SectionView::default();
        v.drawing(&ed, id);
        v.cancel_regen();
        while v.regen.is_some() {
            v.drawing(&ed, id);
            assert!(t.elapsed().as_secs() < 120);
        }
        assert!(v.drawing(&ed, id).is_none() && v.regen.is_none(), "stopped until the next edit");
    }

    #[test]
    fn material_classes() {
        assert_eq!(mat_class("Concrete"), 0);
        assert_eq!(mat_class("masonry"), 1);
        assert_eq!(mat_class("insulation"), 2);
        assert_eq!(mat_class("Glass"), 3);
        assert_eq!(mat_class("Door"), 4);
        assert_eq!(mat_class("gypsum"), 5);
    }

    /// Every element a cut through the whole fixture draws is selected by a click and shows it.
    #[test]
    fn every_drawn_kind_is_selectable_in_a_section() {
        let fx = crate::geom_props::tests::fixture();
        let mut ed = fx.ed;
        let [x0, y0, x1, y1] = ed.model.plan_bbox().unwrap().unwrap();
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let spec = |a, b, depth| ddc_model::SectionSpec {
            kind: ddc_model::ViewKind::Section,
            name: "S".into(),
            a,
            b,
            depth,
            far_clip: false,
            steps: vec![],
        };
        let mut drawn = std::collections::BTreeMap::new();
        for s in [
            spec((x0 - 1.0, y0 - 1.0), (x1 + 1.0, y0 - 1.0), y1 - y0 + 2.0),
            spec((x0 - 1.0, my), (x1 + 1.0, my), y1 - y0),
            spec((mx, y0 - 1.0), (mx, y1 + 1.0), x1 - x0),
        ] {
            for p in ed.model.section_view(&s, &[]).unwrap().prims {
                if let ViewPrim::SectionCut { table, element, .. } | ViewPrim::Edge { table, element, .. } = p {
                    drawn.insert(table, element);
                }
            }
        }
        // the kinds a click used to miss are really in the drawing
        for t in ["col", "beam", "stair", "roof", "footing"] {
            assert!(drawn.contains_key(t), "{t} is not drawn: {:?}", drawn.keys());
        }
        for (t, id) in drawn {
            let s = sel_of(t, id).unwrap_or_else(|| panic!("{t} cannot be selected in a section"));
            ed.selection = vec![s];
            assert!(selected(&ed, t, id), "{t}: the selected element is not marked");
            let f = crate::elem::of_sel(s).map(|f| f.table);
            assert_eq!(f, Some(if t == "footing" { "iso_footing" } else { t }), "{t}");
            ed.selection.clear();
            assert!(!selected(&ed, t, id), "{t}");
        }
        ed.selection = vec![Sel::Panel(5, 0)];
        assert!(selected(&ed, "curtain_wall", 5) && !selected(&ed, "curtain_wall", 6));
    }

    /// One frame of the view with these events.
    fn frame(v: &mut SectionView, ed: &mut Editor, id: i64, ctx: &egui::Context, events: Vec<egui::Event>) {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let raw = egui::RawInput { screen_rect: Some(rect), events, ..Default::default() };
        let (t, vis) = (crate::ui_kit::light(), crate::isolate::Vis::default());
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| v.show(ui, ed, id, &t, &vis, &mut None));
        });
    }

    fn mouse_drag(v: &mut SectionView, ed: &mut Editor, id: i64, ctx: &egui::Context, a: Pos2, b: Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(v, ed, id, ctx, vec![egui::Event::PointerMoved(a)]);
        frame(v, ed, id, ctx, vec![button(a, true)]);
        for k in 1..=4 {
            let p = a + (b - a) * (k as f32 / 4.0);
            frame(v, ed, id, ctx, vec![egui::Event::PointerMoved(p)]);
        }
        frame(v, ed, id, ctx, vec![button(b, false)]);
    }

    #[test]
    fn a_drag_in_a_section_edits_the_selected_wall_and_pans_elsewhere() {
        // this is the classic scheme: the left drag on empty paper pans
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Classic);
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
        let wall_type = ed.model.add_wall_type("W section", &layer).unwrap();
        let spec = ddc_model::WallSpec {
            a: (4.0, 0.0),
            b: (4.0, 4.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        };
        let wall = ed.model.add_wall(&spec).unwrap();
        let sec = sec::spec_from("S", v2(0.0, 1.0), v2(10.0, 1.0), None).unwrap();
        let id = ed.model.add_view_def(&sec).unwrap();
        ed.reload().unwrap();
        let ctx = ddc_ui::theme::headless_ctx();
        let mut v = SectionView::default();
        for _ in 0..3 {
            frame(&mut v, &mut ed, id, &ctx, vec![]);
        }
        let now = |ed: &Editor| crate::edit3d::grips::wall_spec(&ed.model, wall).unwrap();
        let z = ed.elevation;
        let at = |v: &SectionView, x: f64, z: f64| {
            Pos2::new(
                400.0 + ((x - v.center.x) * v.scale) as f32,
                300.0 - ((z - v.center.y) * v.scale) as f32,
            )
        };
        // nothing selected: the drag pans and the wall stays
        let c = v.center;
        let (p, q) = (at(&v, 4.0, z + 1.5), at(&v, 5.0, z + 1.5));
        mouse_drag(&mut v, &mut ed, id, &ctx, p, q);
        assert!((v.center - c).len() > 0.1, "the drawing did not pan");
        assert_eq!(now(&ed).a, (4.0, 0.0));
        ed.selection = vec![Sel::Wall(wall)];
        let c = v.center;
        let (p, q) = (at(&v, 4.0, z + 1.5), at(&v, 5.0, z + 1.5));
        mouse_drag(&mut v, &mut ed, id, &ctx, p, q);
        assert!((now(&ed).a.0 - 5.0).abs() < 1e-5, "{:?}", now(&ed));
        assert_eq!(v.center, c, "a wall drag panned the drawing");
        let (p, q) = (at(&v, 5.0, z + 3.0), at(&v, 5.0, z + 3.5));
        mouse_drag(&mut v, &mut ed, id, &ctx, p, q);
        assert!((now(&ed).height - 3.5).abs() < 1e-5, "{:?}", now(&ed));
        ed.undo();
        assert!((now(&ed).height - 3.0).abs() < 1e-5);
    }

    /// A drag of `button` (with Space held when `space`) from `a` to `b` in four steps.
    fn drag_with(v: &mut SectionView, ed: &mut Editor, id: i64, ctx: &egui::Context, button: egui::PointerButton, space: bool, a: Pos2, b: Pos2) -> String {
        let mut seen = String::new();
        let btn = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Space,
            physical_key: Some(egui::Key::Space),
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(v, ed, id, ctx, vec![egui::Event::PointerMoved(a)]);
        if space {
            frame(v, ed, id, ctx, vec![key(true)]);
        }
        frame(v, ed, id, ctx, vec![btn(a, true)]);
        for k in 1..=4 {
            let p = a + (b - a) * (k as f32 / 4.0);
            frame(v, ed, id, ctx, vec![egui::Event::PointerMoved(p)]);
            let held = ctx.input(|i| (i.key_down(egui::Key::Space), i.pointer.button_down(button)));
            seen += &format!("[space, button, dragged] {held:?} {:?}; ", ctx.dragged_id());
        }
        frame(v, ed, id, ctx, vec![btn(b, false)]);
        if space {
            frame(v, ed, id, ctx, vec![key(false)]);
        }
        seen
    }

    /// The default scheme: the left button on empty paper does not pan (it is for selecting and
    /// frames); the middle button pans, and so does Space + left for a mouse without a middle button;
    /// a double middle click fits the drawing again.
    #[test]
    fn in_a_section_only_the_middle_button_or_space_pans() {
        use egui::PointerButton::{Middle, Primary};
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
        let mut ed = Editor::new_in_memory().unwrap();
        // a wall the section line crosses: the drawing has something to fit
        let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
        let wall_type = ed.model.add_wall_type("W section", &layer).unwrap();
        let spec = ddc_model::WallSpec {
            a: (4.0, 0.0),
            b: (4.0, 4.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        };
        ed.model.add_wall(&spec).unwrap();
        let sec = sec::spec_from("S", v2(0.0, 1.0), v2(10.0, 1.0), None).unwrap();
        let id = ed.model.add_view_def(&sec).unwrap();
        ed.reload().unwrap();
        let ctx = ddc_ui::theme::headless_ctx();
        let mut v = SectionView::default();
        for _ in 0..3 {
            frame(&mut v, &mut ed, id, &ctx, vec![]);
        }
        let (p, q) = (Pos2::new(300.0, 250.0), Pos2::new(380.0, 290.0));
        let finite = |c: V2| c.x.is_finite() && c.y.is_finite();
        assert!(v.scale > 0.0, "the section was not fitted");
        let c = v.center;
        drag_with(&mut v, &mut ed, id, &ctx, Primary, false, p, q);
        assert_eq!(v.center, c, "the left drag panned the drawing");
        drag_with(&mut v, &mut ed, id, &ctx, Middle, false, p, q);
        assert!(finite(v.center) && (v.center - c).len() > 0.01, "the middle drag did not pan");
        let c = v.center;
        let seen = drag_with(&mut v, &mut ed, id, &ctx, Primary, true, p, q);
        assert!(finite(v.center) && (v.center - c).len() > 0.01, "Space + left did not pan: {seen}");
        let moved = v.center;
        let btn = |pressed| egui::Event::PointerButton { pos: p, button: Middle, pressed, modifiers: Default::default() };
        frame(&mut v, &mut ed, id, &ctx, vec![egui::Event::PointerMoved(p)]);
        for _ in 0..2 {
            frame(&mut v, &mut ed, id, &ctx, vec![btn(true)]);
            frame(&mut v, &mut ed, id, &ctx, vec![btn(false)]);
        }
        for _ in 0..2 {
            frame(&mut v, &mut ed, id, &ctx, vec![]);
        }
        assert_ne!(v.center, moved, "a double middle click did not fit the drawing");

        let mut ed = Editor::new_in_memory().unwrap();
        let id = ed.model.add_view_def(&sec::spec_from("E", v2(0.0, 1.0), v2(10.0, 1.0), None).unwrap()).unwrap();
        ed.reload().unwrap();
        let mut v = SectionView::default();
        for _ in 0..3 {
            frame(&mut v, &mut ed, id, &ctx, vec![]);
        }
        drag_with(&mut v, &mut ed, id, &ctx, Middle, false, p, q);
        assert!(finite(v.center), "a drag in an empty section lost the centre: {:?}", (v.center.x, v.center.y));
    }

    /// Two walls the section line crosses, at x = 2 and x = 6.
    fn two_cut_walls() -> (Editor, SectionView, egui::Context, i64, [Sel; 2]) {
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
        let wall_type = ed.model.add_wall_type("W section", &layer).unwrap();
        let level = ed.level;
        let ids = [2.0, 6.0].map(|x| {
            let spec = ddc_model::WallSpec { a: (x, 0.0), b: (x, 4.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            Sel::Wall(ed.model.add_wall(&spec).unwrap())
        });
        let sec = sec::spec_from("S", v2(0.0, 1.0), v2(10.0, 1.0), None).unwrap();
        let id = ed.model.add_view_def(&sec).unwrap();
        ed.reload().unwrap();
        ed.selection.clear();
        let ctx = ddc_ui::theme::headless_ctx();
        let mut v = SectionView::default();
        for _ in 0..3 {
            frame(&mut v, &mut ed, id, &ctx, vec![]);
        }
        (ed, v, ctx, id, ids)
    }

    fn at(v: &SectionView, x: f64, z: f64) -> Pos2 {
        Pos2::new(400.0 + ((x - v.center.x) * v.scale) as f32, 300.0 - ((z - v.center.y) * v.scale) as f32)
    }

    fn held(v: &mut SectionView, ed: &mut Editor, id: i64, ctx: &egui::Context, modifiers: egui::Modifiers, events: Vec<egui::Event>) {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut raw = egui::RawInput { screen_rect: Some(rect), events, modifiers, ..Default::default() };
        // as the window does before egui reads the frame
        crate::plan_view::idle_tab_strip(ctx, &mut raw.events);
        let (t, vis) = (crate::ui_kit::light(), crate::isolate::Vis::default());
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| v.show(ui, ed, id, &t, &vis, &mut None));
        });
    }

    /// The left button from `a` to `b` with `m` held; the same point twice is a click.
    fn left(v: &mut SectionView, ed: &mut Editor, id: i64, ctx: &egui::Context, m: egui::Modifiers, a: Pos2, b: Pos2) {
        let btn = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
        held(v, ed, id, ctx, m, vec![egui::Event::PointerMoved(a)]);
        held(v, ed, id, ctx, m, vec![btn(a, true)]);
        if a != b {
            for k in 1..=4 {
                held(v, ed, id, ctx, m, vec![egui::Event::PointerMoved(a + (b - a) * (k as f32 / 4.0))]);
            }
        }
        held(v, ed, id, ctx, m, vec![btn(b, false)]);
        for _ in 0..30 {
            held(v, ed, id, ctx, egui::Modifiers::NONE, vec![]);
        }
    }

    const CTRL: egui::Modifiers = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE };

    #[test]
    fn in_a_section_ctrl_adds_and_shift_removes_by_clicks() {
        let (mut ed, mut v, ctx, id, [a, b]) = two_cut_walls();
        let z = ed.elevation + 1.2;
        let (pa, pb, none) = (at(&v, 2.0, z), at(&v, 6.0, z), at(&v, 4.0, z));
        let mut click = |ed: &mut Editor, m, p| left(&mut v, ed, id, &ctx, m, p, p);
        click(&mut ed, egui::Modifiers::NONE, pa);
        assert_eq!(ed.selection, vec![a]);
        click(&mut ed, CTRL, pb);
        assert_eq!(ed.selection, vec![a, b]);
        click(&mut ed, CTRL, none);
        assert_eq!(ed.selection, vec![a, b], "Ctrl on empty paper");
        click(&mut ed, egui::Modifiers::SHIFT, pa);
        assert_eq!(ed.selection, vec![b]);
        click(&mut ed, egui::Modifiers::NONE, none);
        assert!(ed.selection.is_empty());
    }

    #[test]
    fn in_a_section_the_left_drag_frames_and_moves_neither_view_nor_wall() {
        let (mut ed, mut v, ctx, id, [a, b]) = two_cut_walls();
        let (z, c, pushes) = (ed.elevation, v.center, ed.pushes);
        let drag = |v: &mut SectionView, ed: &mut Editor, m, p: (f64, f64), q: (f64, f64)| {
            let (p, q) = (at(v, p.0, z + p.1), at(v, q.0, z + q.1));
            left(v, ed, id, &ctx, m, p, q);
        };
        let plain = egui::Modifiers::NONE;
        // rightwards around both, over the middle of the first only, and leftwards over it
        drag(&mut v, &mut ed, plain, (1.0, 3.6), (7.0, -0.6));
        assert_eq!(ed.selection, vec![a, b], "the window");
        drag(&mut v, &mut ed, plain, (1.0, 2.0), (3.0, 1.0));
        assert!(ed.selection.is_empty(), "a window took a wall it only crosses: {:?}", ed.selection);
        drag(&mut v, &mut ed, plain, (3.0, 2.0), (1.0, 1.0));
        assert_eq!(ed.selection, vec![a], "the crossing frame");
        drag(&mut v, &mut ed, CTRL, (7.0, 2.0), (5.0, 1.0));
        assert_eq!(ed.selection, vec![a, b], "Ctrl adds");
        drag(&mut v, &mut ed, egui::Modifiers::SHIFT, (3.0, 2.0), (1.0, 1.0));
        assert_eq!(ed.selection, vec![b], "Shift removes");
        assert_eq!((v.center, ed.pushes), (c, pushes));
        // Esc takes the frame back and the release selects nothing
        let (p, q) = (at(&v, 3.0, z + 2.0), at(&v, 1.0, z + 1.0));
        let btn = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: plain };
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: plain };
        for e in [egui::Event::PointerMoved(p), btn(p, true), egui::Event::PointerMoved(p + (q - p) * 0.5)] {
            frame(&mut v, &mut ed, id, &ctx, vec![e]);
        }
        assert!(v.frame.is_some(), "no frame");
        for e in [esc, egui::Event::PointerMoved(q), btn(q, false)] {
            frame(&mut v, &mut ed, id, &ctx, vec![e]);
        }
        assert!(v.frame.is_none());
        assert_eq!(ed.selection, vec![b], "the cancelled frame changed the selection");
    }

    /// A wall seen behind the cut one: Tab goes to it, Shift+Tab back, a click takes it.
    #[test]
    fn in_a_section_tab_goes_through_what_lies_under_the_cursor() {
        let (mut ed, mut v, ctx, id, [a, _]) = two_cut_walls();
        let wall_type = match a {
            Sel::Wall(w) => crate::edit3d::grips::wall_spec(&ed.model, w).unwrap().wall_type,
            _ => unreachable!(),
        };
        // one on each side of the line: whichever way the section looks, one is seen
        for y in [0.4, 3.0] {
            let spec = ddc_model::WallSpec { a: (1.0, y), b: (3.0, y), level: ed.level, base_offset: 0.0, height: 2.0, wall_type, offset0: None };
            ed.model.add_wall(&spec).unwrap();
        }
        ed.reload().unwrap();
        let none = egui::Modifiers::NONE;
        for _ in 0..3 {
            held(&mut v, &mut ed, id, &ctx, none, vec![]);
        }
        let tab = |v: &mut SectionView, ed: &mut Editor, m: egui::Modifiers| {
            let e = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: m };
            held(v, ed, id, &ctx, m, vec![e]);
        };
        // inside the cut wall, where the top edge of the lower one behind it ends
        let p = at(&v, 2.09, ed.elevation + 2.0);
        held(&mut v, &mut ed, id, &ctx, none, vec![egui::Event::PointerMoved(p)]);
        held(&mut v, &mut ed, id, &ctx, none, vec![]);
        assert_eq!(v.tab.chosen(), None);
        tab(&mut v, &mut ed, none);
        let second = v.tab.chosen().expect("Tab found nothing behind the cut wall");
        assert_ne!(second, a, "Tab stayed on the click target");
        tab(&mut v, &mut ed, egui::Modifiers::SHIFT);
        assert_eq!(v.tab.chosen(), Some(a), "Shift+Tab did not go back");
        assert!(!ctx.wants_keyboard_input(), "Tab moved the focus");
        while v.tab.chosen() != Some(second) {
            tab(&mut v, &mut ed, none);
        }
        left(&mut v, &mut ed, id, &ctx, none, p, p);
        assert_eq!(ed.selection, vec![second]);
        assert_eq!(v.tab.chosen(), None, "the cycle outlived the click");
        // the next click takes what is in front again
        left(&mut v, &mut ed, id, &ctx, none, p, p);
        assert_eq!(ed.selection, vec![a]);
    }

    /// The old scheme pans on the left drag and knows no frame.
    #[test]
    fn the_old_scheme_has_no_frame_in_a_section() {
        let (mut ed, mut v, ctx, id, _) = two_cut_walls();
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Classic);
        let (c, z) = (v.center, ed.elevation);
        let (p, q) = (at(&v, 3.0, z + 2.0), at(&v, 1.0, z + 1.0));
        left(&mut v, &mut ed, id, &ctx, egui::Modifiers::NONE, p, q);
        assert!(ed.selection.is_empty() && (v.center - c).len() > 0.1);
    }

    #[test]
    fn even_odd_inside_respects_holes() {
        let r = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let h = vec![vec![(1.0, 1.0), (1.0, 3.0), (3.0, 3.0), (3.0, 1.0)]];
        assert!(inside(v2(0.5, 0.5), &r, &h));
        assert!(!inside(v2(2.0, 2.0), &r, &h));
    }

    #[test]
    fn mark_labels() {
        let name = "\u{420}\u{430}\u{437}\u{440}\u{435}\u{437} 12";
        let mut s = sec::spec_from(name, v2(0.0, 0.0), v2(1.0, 0.0), None).unwrap();
        assert_eq!(mark_label(&s), "12");
        s.name = "South".into();
        // the cardinal mark follows the UI language of this thread, set explicitly
        assert_eq!(crate::with_test_lang(true, || mark_label(&s)), "\u{42e}");
        assert_eq!(crate::with_test_lang(false, || mark_label(&s)), "S");
    }
}
