// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Highlight from the project browser: the elements of a family, type, system or category row
//! stand out in 3D and the rest is pale. Screen only: never stored, printed or exported.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ddc_geom::V2;
use ddc_model::Model;
use ddc_render::reveal::{ElemTint, Marked};
use egui::Color32;

use crate::editor::{Editor, Sel};
use crate::isolate::{TempMode, Vis};
use crate::shell::panels::browser::{row_hash, Act};
use crate::shell::panels::type_dialog::Fam;

mod shapes;
pub use shapes::{corners_of, Corners};

/// What the rest of the model keeps of itself, and how far it goes to the background colour.
const REST_ALPHA: f32 = 0.5;
const REST_FADE: f32 = 0.6;
/// How far a chosen element goes to the accent colour.
const CHOSEN_TINT: f32 = 0.75;
/// How long changed elements stay marked, in seconds.
const FLASH_S: f64 = 0.9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub sel: Sel,
    pub level: Option<i64>,
}

/// What the 3D view shows of a highlight. The revision has the top bit set, apart from those of
/// the show-as-built player.
#[derive(Clone)]
pub struct Look {
    pub rev: u64,
    pub marked: Arc<Marked>,
    /// Boxes of the marked elements of other levels.
    pub far: Arc<[Corners]>,
}

/// Plan meshes kept for the views side by side.
const PLANS: usize = 4;

/// Key of a plan mesh: the highlight, the state of the plan's layers, the accent and the paper.
type PlanKey = (u64, u64, [u8; 8]);

#[derive(Clone, Copy)]
enum Flash {
    /// Asked for; the clock starts with the next frame.
    Asked,
    Until(f64),
}

#[derive(Default)]
struct State {
    acts: Vec<Act>,
    label: String,
    items: Arc<[Item]>,
    revision: u64,
    next: usize,
    /// The selection the highlight goes with; another one ends it.
    selection: Vec<Sel>,
    /// "Only these" is on: the rest is hidden.
    only: bool,
    /// The marked set "Only these" was applied to.
    only_of: u64,
    /// What was hidden before "Only these".
    before: TempMode,
    /// An "Only these" whose highlight is gone: what was hidden before it has to come back.
    owes: bool,
    /// Just set: a show that plays ends.
    fresh: bool,
    /// A short mark after a change, without the header line.
    flash: Option<Flash>,
    /// Counts changes of the highlighted set, for the frame cache.
    stamp: u64,
    /// Counts looks made: their revision for the renderer.
    made: u64,
    look: Option<((u64, u64, [u8; 6]), Look)>,
    /// Plan shapes of the marked elements, for the stamp and what the plan shows.
    marks: Option<((u64, u64), Arc<[shapes::Mark]>)>,
    plans: Vec<(PlanKey, Arc<egui::Mesh>)>,
    /// Marked elements of a level, for (stamp, level).
    here: Option<((u64, i64), usize)>,
    /// The row had no elements: the arrows go on from it, nothing is shown.
    idle: bool,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|s| f(&mut s.borrow_mut()))
}

pub fn active() -> bool {
    with(|s| !s.items.is_empty())
}

/// The arrow keys of the tree take the highlight along.
pub fn follows() -> bool {
    with(|s| !s.acts.is_empty() && s.flash.is_none())
}

#[cfg(test)]
pub(crate) fn marked_items() -> Vec<Item> {
    with(|s| s.items.to_vec())
}

/// Changes with the marked set; none while nothing is marked.
pub fn stamp() -> Option<u64> {
    with(|s| (!s.items.is_empty()).then_some(s.stamp))
}

/// The marked elements are those of the rows `acts`.
pub fn shows(acts: &[Act]) -> bool {
    with(|s| !s.items.is_empty() && s.acts == acts)
}

pub fn clear() {
    with(|s| {
        *s = State {
            stamp: s.stamp.wrapping_add(1),
            made: s.made,
            owes: s.owes || s.only,
            before: std::mem::take(&mut s.before),
            ..State::default()
        }
    });
}

/// Marks the elements of the rows `acts`; a row without elements ends the highlight.
pub fn set(ed: &Editor, label: String, acts: Vec<Act>) {
    let items: Arc<[Item]> = members(&ed.model, &acts).into();
    with(|s| {
        s.stamp = s.stamp.wrapping_add(1);
        (s.acts, s.label, s.items, s.next, s.fresh) = (acts, label, items, 0, true);
        (s.revision, s.selection) = (ed.revision, ed.selection.clone());
        (s.flash, s.idle) = (None, s.items.is_empty());
        s.owes |= std::mem::take(&mut s.only);
    });
}

/// Marks the changed elements of the rows `acts` for a moment. A highlight the person set stays,
/// and with reduced motion nothing blinks.
pub fn flash(ed: &Editor, acts: Vec<Act>) {
    if active() && with(|s| s.flash.is_none()) {
        return;
    }
    set(ed, String::new(), acts);
    with(|s| s.flash = Some(Flash::Asked));
}

/// Ends the flash when its time is up.
fn run_flash(ctx: &egui::Context, flash: Flash) {
    if ddc_ui::theme::of(ctx).reduced_motion {
        return clear();
    }
    let now = ctx.input(|i| i.time);
    let until = match flash {
        Flash::Asked => now + FLASH_S,
        Flash::Until(t) => t,
    };
    if now >= until {
        clear();
        ctx.request_repaint();
    } else {
        with(|s| s.flash = Some(Flash::Until(until)));
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
    }
}

/// The elements of the rows, each once. Every table is read once, however many types the rows
/// name.
pub fn members(m: &Model, acts: &[Act]) -> Vec<Item> {
    let (mut walls, mut slabs, mut mtypes) = (HashSet::new(), HashSet::new(), HashSet::new());
    let (mut families, mut ctypes, mut systems) = (HashSet::new(), HashSet::new(), HashSet::new());
    let mut sizes = HashSet::new();
    let (mut runs, mut webs, mut solids) = (HashSet::new(), HashSet::new(), HashSet::new());
    let mut seen = HashSet::new();
    let mut out = vec![];
    for &act in acts {
        match act {
            Act::Type(Fam::Wall, t) => walls.insert(t),
            Act::Type(Fam::Slab, t) => slabs.insert(t),
            Act::Type(Fam::Member, t) => mtypes.insert(t),
            Act::Comp(family, 0) => families.insert(family),
            Act::Comp(_, t) => ctypes.insert(t),
            Act::System(id) => systems.insert(id),
            Act::Size(door, w, h) => sizes.insert((door == 1, w, h)),
            Act::Run(system, same) => runs.insert((system, same)),
            Act::Truss(web) => webs.insert(web),
            Act::Solid(name) => solids.insert(name),
            Act::Select(sel, level) => {
                if seen.insert(sel) {
                    out.push(Item { sel, level });
                }
                false
            }
            Act::Type(..) | Act::None | Act::Empty | Act::Lib(_) => false,
        };
    }
    // the rows of `sql` (id, level, then what `keep` looks at)
    let mut scan = |table: &str, sql: &str, keep: &dyn Fn(&rusqlite::Row) -> rusqlite::Result<bool>| {
        let Ok(mut st) = m.sql().prepare_cached(sql) else { return };
        let Ok(mut rows) = st.query([]) else { return };
        while let Ok(Some(r)) = rows.next() {
            let (Ok(id), Ok(level), Ok(true)) = (r.get::<_, i64>(0), r.get::<_, Option<i64>>(1), keep(r)) else {
                continue;
            };
            if let Some(sel) = sel_of(table, id) {
                if seen.insert(sel) {
                    out.push(Item { sel, level });
                }
            }
        }
    };
    use ddc_model::TypeKind;
    for (kind, ids) in [(TypeKind::Wall, &walls), (TypeKind::Slab, &slabs), (TypeKind::Member, &mtypes)] {
        if ids.is_empty() {
            continue;
        }
        for (table, column) in kind.user_tables() {
            let sql = format!("SELECT id, level, {column} FROM {table} ORDER BY id");
            scan(table, &sql, &|r| Ok(ids.contains(&r.get(2)?)));
        }
    }
    if !webs.is_empty() {
        let sql = "SELECT id, level, web FROM truss ORDER BY id";
        scan("truss", sql, &|r| Ok(webs.contains(&row_hash(r.get::<_, String>(2)?))));
    }
    if !solids.is_empty() {
        let sql = "SELECT id, level, COALESCE(ifc_class,''), CASE WHEN name='' THEN COALESCE(ifc_type,'') ELSE name END \
                   FROM solid WHERE void=0 ORDER BY id";
        scan("solid", sql, &|r| {
            let (class, name): (String, String) = (r.get(2)?, r.get(3)?);
            let known = ddc_model::SOLID_CATEGORIES.iter().any(|c| c.0 == class);
            Ok(solids.contains(&row_hash((if known { class.as_str() } else { "" }, name))))
        });
    }
    if !families.is_empty() || !ctypes.is_empty() {
        let sql = "SELECT c.id, c.level, c.ctype, t.family FROM comp c JOIN comp_type t ON c.ctype=t.id ORDER BY c.id";
        scan("comp", sql, &|r| Ok(ctypes.contains(&r.get(2)?) || families.contains(&r.get(3)?)));
    }
    if !systems.is_empty() || !runs.is_empty() {
        scan("mep_run", "SELECT id, level, system, domain, shape, w, h FROM mep_run ORDER BY id", &|r| {
            let system: i64 = r.get(2)?;
            if runs.is_empty() || systems.contains(&system) {
                return Ok(systems.contains(&system));
            }
            let (domain, shape): (String, String) = (r.get(3)?, r.get(4)?);
            let (w, h): (f64, f64) = (r.get(5)?, r.get(6)?);
            Ok(runs.contains(&(system, row_hash((domain, shape, w.to_bits(), h.to_bits())))))
        });
    }
    if !sizes.is_empty() {
        let sql = "SELECT o.id, w.level, o.kind, CAST(round(o.width*1000) AS INTEGER), \
                   CAST(round(o.height*1000) AS INTEGER) FROM opening o JOIN wall w ON w.id=o.wall ORDER BY o.id";
        scan("opening", sql, &|r| {
            let door = match r.get::<_, String>(2)?.as_str() {
                "door" => true,
                "window" => false,
                _ => return Ok(false),
            };
            Ok(sizes.contains(&(door, r.get(3)?, r.get(4)?)))
        });
        // a door or window and the family in it are one element, whatever the level
        if out.iter().any(|i| matches!(i.sel, Sel::Comp(_))) {
            let fills = fills(m);
            let twice = |s: Sel| match s {
                Sel::Comp(c) => fills.get(&c).is_some_and(|o| seen.contains(&Sel::Opening(*o))),
                _ => false,
            };
            out.retain(|i| !twice(i.sel));
        }
    }
    out
}

/// The openings of the whole project that a family fills, by its component.
fn fills(m: &Model) -> HashMap<i64, i64> {
    let read = || -> rusqlite::Result<HashMap<i64, i64>> {
        let mut st = m.sql().prepare_cached("SELECT l.comp, l.opening FROM opening_comp l JOIN opening o ON o.id=l.opening")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    };
    read().unwrap_or_default()
}

fn sel_of(table: &str, id: i64) -> Option<Sel> {
    match table {
        "mep_run" => Some(Sel::Mep(id)),
        _ => crate::section_view::sel_of(table, id),
    }
}

/// The elements as a selection, a door with its family as one on every level.
pub(crate) fn as_selection(ed: &Editor, items: &[Item]) -> Vec<Sel> {
    let mut seen = HashSet::new();
    let comps = items.iter().any(|i| matches!(i.sel, Sel::Comp(_)));
    let fills = if comps { fills(&ed.model) } else { HashMap::new() };
    let whole = |s: Sel| match s {
        Sel::Comp(c) => fills.get(&c).map_or(s, |o| Sel::Opening(*o)),
        _ => s,
    };
    items.iter().map(|i| whole(i.sel)).filter(|s| seen.insert(*s)).collect()
}

fn channels(c: Color32) -> [f32; 3] {
    let c = egui::Rgba::from(c);
    [c.r(), c.g(), c.b()]
}

/// The look of a scene where the elements of `chosen` have the accent colour and the rest is
/// half open and faded towards `back`.
pub fn paint(chosen: Vec<(u32, u32)>, accent: Color32, back: Color32) -> Marked {
    Marked {
        on: ElemTint { rgb: channels(accent), k: CHOSEN_TINT },
        rest: ElemTint { rgb: channels(back), k: REST_FADE },
        rest_alpha: REST_ALPHA,
        ranges: ddc_render::selset::merge_ranges(chosen),
    }
}

/// Numbers of the marked elements in the 3D scene. The bodies of the part providers (columns,
/// beams, structure, solids) are numbered by their place in `ext`.
fn ranges(ed: &Editor, items: &[Item], ext: &[crate::edit3d::pick::Target]) -> Vec<(u32, u32)> {
    let part = |s: &Sel| matches!(s, Sel::Body(..) | Sel::Ext(..));
    let here = items.iter().filter(|i| i.level.is_none_or(|l| l == ed.level));
    let mut out: Vec<(u32, u32)> =
        here.filter(|i| !part(&i.sel)).filter_map(|i| ed.element_range(i.sel)).collect();
    let parts: HashSet<Sel> = items.iter().map(|i| i.sel).filter(part).collect();
    if !parts.is_empty() {
        let at = |k: usize| crate::scene_ids::EXT_BASE + k as u32;
        let marked = ext.iter().enumerate().filter(|(_, t)| t.sel().is_some_and(|s| parts.contains(&s)));
        out.extend(marked.map(|(k, _)| (at(k), at(k) + 1)));
    }
    out
}

/// A picture, a print or a report never shows the highlight.
fn on_screen() -> bool {
    !crate::ai::render_off::capturing() && crate::report_shot::paper().is_none()
}

/// What the 3D view draws of the highlight; made again only for another highlight, scene or theme.
pub(crate) fn frame(
    ed: &Editor,
    vis: &Vis,
    e3: &crate::edit3d::Edit3d,
    scene: u64,
    accent: Color32,
    back: Color32,
) -> Option<Look> {
    refresh(ed);
    if !active() || !on_screen() {
        return None;
    }
    with(|s| {
        let colors = [accent.r(), accent.g(), accent.b(), back.r(), back.g(), back.b()];
        let key = (s.stamp, scene, colors);
        if s.look.as_ref().is_none_or(|(k, _)| *k != key) {
            s.made = s.made.wrapping_add(1);
            let marked = Arc::new(paint(ranges(ed, &s.items, &e3.ext), accent, back));
            let far = shapes::far(ed, vis, &e3.cache, &s.items).into();
            s.look = Some((key, Look { rev: (1 << 63) | s.made, marked, far }));
        }
        s.look.as_ref().map(|(_, l)| l.clone())
    })
}

/// Over the 3D picture: the marked elements of other levels as boxes. One mesh while the camera
/// and the highlight stay.
pub(crate) fn paint_far(v: &mut crate::viewport::Viewport, ui: &egui::Ui, rect: egui::Rect) {
    use std::hash::{Hash, Hasher};
    let Some(look) = v.dim.as_ref().filter(|d| !d.far.is_empty()).cloned() else {
        v.far_mesh = None;
        return;
    };
    let cam = crate::edit3d::math::Cam::new(&v.camera, rect);
    let accent = Color32::from_rgb(v.accent[0], v.accent[1], v.accent[2]);
    let mut h = std::hash::DefaultHasher::new();
    (look.rev, cam.vp.to_cols_array().map(f32::to_bits), v.accent).hash(&mut h);
    [rect.min.x, rect.min.y, rect.max.x, rect.max.y, ui.ctx().pixels_per_point()].map(f32::to_bits).hash(&mut h);
    if let Some(b) = v.section_box {
        [b.min.to_array(), b.max.to_array()].map(|p| p.map(f32::to_bits)).hash(&mut h);
        v.turn.to_bits().hash(&mut h);
    }
    let key = h.finish();
    if v.far_mesh.as_ref().is_none_or(|(k, _)| *k != key) {
        // what the section box cuts away stays away
        let inside = |c: &&Corners| {
            v.section_box.is_none_or(|b| {
                let mid = crate::view3d::boxdrag::turned_point(&b, -v.turn, (c[0] + c[7]) * 0.5);
                mid.cmpge(b.min).all() && mid.cmple(b.max).all()
            })
        };
        let boxes: Vec<Corners> = look.far.iter().filter(inside).copied().collect();
        let mesh = shapes::far_mesh(ui.ctx(), &cam, &boxes, rect, accent);
        v.far_mesh = Some((key, Arc::new(mesh)));
    }
    if let Some((_, mesh)) = &v.far_mesh {
        ui.painter_at(rect).add(egui::Shape::Mesh(mesh.clone()));
    }
}

/// The plan goes pale and the marked elements are drawn over it in the accent. `shown` are the
/// states of the model with what the view hides, and of the view itself: the shapes are found
/// again for another first, tessellated again for another second.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_plan(
    painter: &egui::Painter,
    ed: &Editor,
    vis: &Vis,
    to_s: &dyn Fn(V2) -> egui::Pos2,
    rect: egui::Rect,
    shown: (u64, u64),
    accent: Color32,
    paper: Color32,
) {
    refresh(ed);
    if !on_screen() {
        return;
    }
    let Some((stamp, items)) = with(|s| (!s.items.is_empty()).then(|| (s.stamp, s.items.clone()))) else {
        return;
    };
    let colors = [accent.to_array(), paper.to_array()];
    let key: PlanKey = (stamp, shown.1, std::array::from_fn(|i| colors[i / 4][i % 4]));
    let kept = with(|s| s.plans.iter().find(|(k, _)| *k == key).map(|(_, m)| m.clone()));
    let mesh = kept.unwrap_or_else(|| {
        let of = (stamp, shown.0);
        let marks = with(|s| s.marks.as_ref().filter(|(k, _)| *k == of).map(|(_, m)| m.clone()));
        let marks = marks.unwrap_or_else(|| {
            let made: Arc<[shapes::Mark]> = shapes::plan(ed, vis, &items).into();
            with(|s| s.marks = Some((of, made.clone())));
            made
        });
        let mesh = shapes::plan_mesh(painter.ctx(), painter.clip_rect(), rect, &marks, to_s, accent, paper);
        with(|s| {
            if s.plans.len() >= PLANS {
                s.plans.remove(0);
            }
            s.plans.push((key, mesh.clone()));
        });
        mesh
    });
    painter.add(egui::Shape::Mesh(mesh));
}

/// After an edit the rows name what is there now.
fn refresh(ed: &Editor) {
    let stale = with(|s| (!s.acts.is_empty() && !s.idle && s.revision != ed.revision).then(|| s.acts.clone()));
    if let Some(acts) = stale {
        let items: Arc<[Item]> = members(&ed.model, &acts).into();
        // the last element is gone: a later one of the type does not bring the highlight back
        if items.is_empty() {
            return clear();
        }
        with(|s| {
            s.stamp = s.stamp.wrapping_add(1);
            (s.items, s.revision, s.next) = (items, ed.revision, 0);
        });
    }
}

enum Press {
    All,
    Zoom,
    Next,
    Only,
    Close,
}

/// The header line above the views and the ways a highlight ends. Call before the views are laid
/// out, what is left of the window after it is them, and before [`crate::isolate::forget_gone`]:
/// that ends an "Only these" whose elements are deleted, as another command would.
pub(crate) fn bar(a: &mut crate::shell::EditorApp, ctx: &egui::Context) {
    refresh(&a.ed);
    // "Only these" was ended by another command: what is hidden now is not ours to show
    if !matches!(a.plan.b.vis.temp, crate::isolate::Temp::Isolate(_)) {
        with(|s| (s.only, s.owes, s.before) = (false, false, TempMode::default()));
    }
    if with(|s| std::mem::take(&mut s.owes)) {
        put_back(a);
    }
    let (label, items, next, only) = with(|s| (s.label.clone(), s.items.clone(), s.next, s.only));
    if let Some(flash) = with(|s| s.flash) {
        return run_flash(ctx, flash);
    }
    if items.is_empty() {
        if with(|s| s.idle) && (ctx.input(|i| i.key_pressed(egui::Key::Escape)) || moved(&a.ed)) {
            clear();
        }
        return;
    }
    // an edit changed the marked set: a new element of the family is one of these
    if only && with(|s| std::mem::replace(&mut s.only_of, s.stamp) != s.stamp) {
        isolate(a, &items);
    }
    // the highlight wins over a playing show; a show started later wins over it
    if with(|s| std::mem::take(&mut s.fresh)) {
        crate::reveal::end(a);
    } else if a.reveal.is_some() {
        clear();
        return;
    }
    let here = with(|s| {
        let key = (s.stamp, a.ed.level);
        if s.here.is_none_or(|(k, _)| k != key) {
            s.here = Some((key, items.iter().filter(|i| i.level == Some(a.ed.level)).count()));
        }
        s.here.map_or(0, |h| h.1)
    });
    let (n, here) = (items.len().to_string(), here.to_string());
    let text = crate::tr("browser.highlight.count", &[("name", &label), ("n", &n), ("here", &here)]);
    let mut press = None;
    let rtl = a.sh.cat.lang.is_rtl();
    egui::TopBottomPanel::top("browser.highlight").show(ctx, |ui| {
        let th = ddc_ui::theme::of(ui.ctx());
        let flow = if rtl { egui::Layout::right_to_left } else { egui::Layout::left_to_right };
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, flow(egui::Align::Center).with_main_wrap(true), |ui| {
            // a wrapping label starts at the left edge whatever the row's direction
            let wrap = if rtl { egui::TextWrapMode::Truncate } else { egui::TextWrapMode::Wrap };
            ui.add(egui::Label::new(text).wrap_mode(wrap));
            if only {
                ui.add(egui::Label::new(crate::tr("browser.highlight.hidden", &[])).wrap_mode(wrap));
            }
            let next = match next {
                0 => crate::tr("erp_revs.next", &[]),
                at => format!("{} {at}/{n}", crate::tr("erp_revs.next", &[])),
            };
            let only = if only { "iso.show_all" } else { "cmd.mod.isolate.short" };
            let buttons = [
                (Press::All, crate::tr("cmd.edit.select_all.short", &[])),
                (Press::Zoom, crate::tr("browser.highlight.zoom", &[])),
                (Press::Next, next),
                (Press::Only, crate::tr(only, &[])),
                (Press::Close, "\u{d7} Esc".to_string()),
            ];
            for (what, name) in buttons {
                if ddc_ui::widgets::Button::secondary(&name).show(ui, &th).clicked() {
                    press = Some(what);
                }
            }
        });
    });
    let views = ctx.available_rect();
    let beside = ctx.input(|i| {
        i.pointer.primary_clicked() && i.pointer.interact_pos().filter(|p| views.contains(*p)).is_some()
    });
    // a click in a window that floats over the views is not a click beside
    let over_window = ctx
        .input(|i| i.pointer.interact_pos())
        .and_then(|p| ctx.layer_id_at(p))
        .is_some_and(|l| l.order != egui::Order::Background);
    let beside = beside && !over_window;
    let escaped = !esc_is_taken(a, ctx) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if press.is_none() && (escaped || moved(&a.ed) || (beside && a.ed.selection.is_empty())) {
        clear();
        return;
    }
    match press {
        Some(Press::All) => a.ed.selection = as_selection(&a.ed, &items),
        Some(Press::Zoom) => zoom(a, &items),
        Some(Press::Next) => {
            let at = next % items.len();
            with(|s| s.next = at + 1);
            let item = items[at];
            if let Some(l) = item.level.filter(|l| *l != a.ed.level) {
                a.ed.set_level(l);
            }
            a.ed.selection = vec![a.ed.whole(item.sel)];
        }
        Some(Press::Only) => {
            if only {
                put_back(a);
            } else {
                with(|s| s.before = a.plan.b.vis.temp_mode());
                isolate(a, &items);
            }
            with(|s| (s.only, s.only_of) = (!only, s.stamp));
        }
        Some(Press::Close) => {
            clear();
            return;
        }
        None => return,
    }
    with(|s| s.selection = a.ed.selection.clone());
    ctx.request_repaint();
}

/// Hides all but the elements. The family in a door or window is named with its opening: on
/// another level nothing else says that it belongs to it.
fn isolate(a: &mut crate::shell::EditorApp, items: &[Item]) {
    let mut all: Vec<Sel> = items.iter().map(|i| i.sel).collect();
    if all.iter().any(|s| matches!(s, Sel::Opening(_))) {
        let on: HashSet<Sel> = all.iter().copied().collect();
        let fills = fills(&a.ed.model).into_iter().filter(|(_, o)| on.contains(&Sel::Opening(*o)));
        all.extend(fills.map(|(c, _)| Sel::Comp(c)));
    }
    a.plan.b.vis.isolate(&a.ed, &all);
}

/// Drops elements the model no longer has from what was hidden before "Only these".
pub(crate) fn forget_gone(ed: &Editor) {
    with(|s| s.before.drop_gone(ed));
}

/// Ends "Only these": what was hidden before it is hidden again, without what an edit took away.
fn put_back(a: &mut crate::shell::EditorApp) {
    a.plan.b.vis.set_temp_mode(with(|s| std::mem::take(&mut s.before)));
    a.plan.b.vis.checked = u64::MAX;
    crate::isolate::forget_gone(a);
}

/// A menu, a dialog or a running tool gets Esc first.
fn esc_is_taken(a: &crate::shell::EditorApp, ctx: &egui::Context) -> bool {
    let tools = &a.plan.b;
    a.ed.tool_armed()
        || crate::interact::sessions::owns_selection(&a.ed)
        || tools.dim.is_some()
        || tools.dist.is_some()
        || tools.mt.is_some()
        || tools.ann.is_some()
        || tools.ms.is_some()
        || ctx.wants_keyboard_input()
        || egui::Popup::is_any_open(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some())
        || ddc_ui::z::top_window(ctx).is_some()
        || !crate::ui_kit::canvas_owns_keys(ctx)
}

/// The selection is another one than the highlight goes with.
fn moved(ed: &Editor) -> bool {
    with(|s| s.selection != ed.selection)
}

/// Frames the marked elements; the selection stays as it was. With none of them on this level the
/// plan goes to the level of the first.
fn zoom(a: &mut crate::shell::EditorApp, items: &[Item]) {
    if a.view3d {
        return zoom_3d(a);
    }
    let points = |a: &crate::shell::EditorApp| -> Vec<V2> {
        shapes::plan(&a.ed, &a.plan.b.vis, items).into_iter().flat_map(|m| m.pts).collect()
    };
    let mut pts = points(a);
    if pts.is_empty() {
        let Some(l) = items.iter().find_map(|i| i.level).filter(|l| *l != a.ed.level) else { return };
        a.ed.set_level(l);
        a.ed.big.plan_sync(&a.ed.model, l);
        pts = points(a);
    }
    let Some(first) = pts.first().copied() else { return };
    let (lo, hi) = pts.iter().fold((first, first), |(lo, hi), p| {
        (ddc_geom::v2(lo.x.min(p.x), lo.y.min(p.y)), ddc_geom::v2(hi.x.max(p.x), hi.y.max(p.y)))
    });
    a.plan.center = (lo + hi) * 0.5;
    a.plan.scale = crate::open::first_view::scale_for(lo, hi);
}

fn zoom_3d(a: &mut crate::shell::EditorApp) {
    let Some(look) = a.view.dim.clone() else { return };
    let mut corners: Vec<ddc_render::glam::Vec3> = look.far.iter().flatten().copied().collect();
    if let Some(b) = a.scene.bounds_of_set(&look.marked.ranges) {
        corners.extend(corners_of(&b));
    }
    if corners.is_empty() {
        return;
    }
    let aspect = a.view.nav.aspect;
    a.view.nav.walk = None;
    a.view.nav.fit_tight_animated(&mut a.view.camera, &corners, aspect);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modify_tools::tests::walls;

    #[test]
    fn a_type_row_marks_its_elements_and_the_rest_is_pale() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
        let id = ed.walls[0].id;
        let wtype: i64 = ed
            .model
            .sql()
            .query_row("SELECT wtype FROM wall WHERE id=?1", [id], |r| r.get(0))
            .unwrap();
        clear();
        set(&ed, "Wall".into(), vec![Act::Type(Fam::Wall, wtype)]);
        let found = members(&ed.model, &[Act::Type(Fam::Wall, wtype), Act::Type(Fam::Wall, wtype)]);
        assert_eq!(found.len(), 2, "each element once");
        assert_eq!(found[0].sel, Sel::Wall(id));
        assert_eq!(found[0].level, Some(ed.level));
        assert!(active());

        let f = paint(vec![(3, 9), (1, 2), (8, 11)], Color32::RED, Color32::WHITE);
        assert_eq!(f.ranges, [(1, 2), (3, 11)]);
        assert_eq!((f.rest_alpha, f.rest.k, f.on.k), (REST_ALPHA, REST_FADE, CHOSEN_TINT));
        assert_eq!((f.on.rgb, f.rest.rgb), (channels(Color32::RED), channels(Color32::WHITE)));
        clear();
        assert!(!active());
    }

    fn column(ed: &mut Editor, level: i64, mt: i64, x: f64) -> i64 {
        ed.model
            .add_column(&ddc_model::ColumnSpec {
                level,
                top_level: None,
                member_type: mt,
                structural: true,
                at: (x, 5.0),
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap()
    }

    fn look(ed: &Editor, e3: &crate::edit3d::Edit3d, scene: u64) -> Option<Look> {
        frame(ed, &Vis::default(), e3, scene, Color32::RED, Color32::WHITE)
    }

    #[test]
    fn the_3d_look_marks_the_numbers_of_the_real_scene() {
        use crate::edit3d::{pick::{Cat, Target}, scene3d::compose_with, Edit3d};
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let lv = ed.level;
        let up = ed.model.add_level("L2", 3.0).unwrap();
        let (one, two) = (
            ed.model.add_member_type("R 400x400", &ddc_geom::member::Shape::Rect { b: 0.4, h: 0.4 }, "Steel").unwrap(),
            ed.model.add_member_type("R 300x300", &ddc_geom::member::Shape::Rect { b: 0.3, h: 0.3 }, "Steel").unwrap(),
        );
        let (a, b) = (column(&mut ed, lv, one, 1.0), column(&mut ed, lv, two, 3.0));
        column(&mut ed, up, one, 1.0);
        ed.reload().unwrap();
        let mut e3 = Edit3d::default();
        let (scene, ext) = compose_with(&mut ed, &mut e3.cache);
        let number = |id| {
            let k = ext.iter().position(|t| *t == Target::new(Cat::Column, id)).expect("the column is in the scene");
            crate::scene_ids::EXT_BASE + k as u32
        };
        let (a, b) = (number(a), number(b));
        assert!(scene.meshes.iter().any(|m| m.element == a));
        e3.set_ext(ext);

        clear();
        set(&ed, "R 400x400".into(), vec![Act::Type(Fam::Member, one)]);
        let l = look(&ed, &e3, 1).expect("a look");
        let on = |l: &Look, n: u32| l.marked.ranges.iter().any(|r| r.0 <= n && n < r.1);
        assert!(on(&l, a) && !on(&l, b), "{:?}", l.marked.ranges);
        assert_eq!(l.far.len(), 1, "the column upstairs has its box");
        // an idle frame takes the same look, another scene a new one
        let again = look(&ed, &e3, 1).unwrap();
        assert!(Arc::ptr_eq(&l.marked, &again.marked) && l.rev == again.rev);
        assert_ne!(look(&ed, &e3, 2).unwrap().rev, l.rev);

        let wtype: i64 = ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        set(&ed, "Wall".into(), vec![Act::Type(Fam::Wall, wtype)]);
        let l = look(&ed, &e3, 2).unwrap();
        let wall = ed.element_range(Sel::Wall(ed.walls[0].id)).unwrap();
        assert!(on(&l, wall.0) && !on(&l, a) && l.far.is_empty());
        clear();
        assert!(look(&ed, &e3, 2).is_none());
    }

    #[test]
    fn a_row_with_elements_on_another_level_only_still_pales_the_view() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let up = ed.model.add_level("L2", 3.0).unwrap();
        ed.reload().unwrap();
        ed.set_level(up);
        let wtype: i64 = ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        clear();
        set(&ed, "Wall".into(), vec![Act::Type(Fam::Wall, wtype)]);
        let l = look(&ed, &Default::default(), 1).expect("the rest is pale");
        assert!(l.marked.ranges.is_empty());
        assert_eq!(l.far.len(), 1);
        let b = &l.far[0];
        assert!((b[0].x - 0.0).abs() < 1e-3 && (b[7].x - 4.0).abs() < 1e-3, "{b:?}");
        assert!((b[0].z + 3.0).abs() < 1e-3, "one storey below: {b:?}");
        clear();
    }

    #[test]
    fn a_door_is_marked_at_its_place_in_the_wall() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let door = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        let id = ed.model.add_opening(ed.walls[0].id, &door).unwrap();
        ed.reload().unwrap();
        let items = members(&ed.model, &[Act::Size(1, 900, 2100)]);
        assert_eq!(items, [Item { sel: Sel::Opening(id), level: Some(ed.level) }]);
        let marks = shapes::plan(&ed, &Vis::default(), &items);
        assert_eq!(marks.len(), 1);
        let xs = || marks[0].pts.iter().map(|p| p.x);
        let (lo, hi) = (xs().fold(f64::MAX, f64::min), xs().fold(f64::MIN, f64::max));
        assert!((lo - 1.0).abs() < 1e-6 && (hi - 1.9).abs() < 1e-6, "{lo} to {hi}");
    }

    #[test]
    fn a_wall_drawn_by_its_face_is_marked_where_its_body_is() {
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.4 };
        let wall_type = ed.model.add_wall_type("Thick", &[layer]).unwrap();
        let spec = ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (4.0, 0.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: Some(0.0),
        };
        let wall = ed.model.add_wall(&spec).unwrap();
        let door = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        ed.model.add_opening(wall, &door).unwrap();
        let up = ed.model.add_level("L2", 3.0).unwrap();
        ed.reload().unwrap();
        let middle = |ys: Vec<f64>| ys.iter().sum::<f64>() / ys.len() as f64;
        let marks = shapes::plan(&ed, &Vis::default(), &members(&ed.model, &[Act::Size(1, 900, 2100)]));
        assert!((middle(marks[0].pts.iter().map(|p| p.y).collect()) - 0.2).abs() < 1e-6, "the door mark");
        ed.set_level(up);
        for act in [Act::Type(Fam::Wall, wall_type), Act::Size(1, 900, 2100)] {
            let far = shapes::far(&ed, &Vis::default(), &Default::default(), &members(&ed.model, &[act]));
            let y = middle(far[0].iter().map(|c| f64::from(c.y)).collect());
            assert!((y - 0.2).abs() < 1e-4, "the box of {act:?} stands at {y}");
        }
    }

    #[test]
    fn a_size_of_a_system_marks_the_runs_of_that_size() {
        use ddc_geom::mep::{Domain, Section, Shape, SystemKind};
        let mut ed = Editor::new_in_memory().unwrap();
        let sys = ed.model.add_mep_system("Cold", SystemKind::ColdWater).unwrap();
        let mut run = |d: f64, y: f64| {
            let sec = Section::new(Domain::Pipe, Shape::Round { d });
            let path = vec![(0.0, y, 1.0), (4.0, y, 1.0)];
            ed.model.add_mep_run(&ddc_model::RunSpec::new(sys, ed.level, sec, path)).unwrap()
        };
        let (thin, thick) = (run(0.05, 1.0), run(0.1, 2.0));
        let same: (String, String, f64, f64) = ed
            .model
            .sql()
            .query_row("SELECT domain, shape, w, h FROM mep_run WHERE id=?1", [thin], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap();
        let key = row_hash((same.0.as_str(), same.1.as_str(), same.2.to_bits(), same.3.to_bits()));
        let found = |act| members(&ed.model, &[act]).iter().map(|i| i.sel).collect::<Vec<_>>();
        assert_eq!(found(Act::Run(sys, key)), [Sel::Mep(thin)]);
        assert_eq!(found(Act::System(sys)), [Sel::Mep(thin), Sel::Mep(thick)]);
    }

    #[test]
    fn a_flash_ends_by_itself_and_leaves_a_set_highlight_alone() {
        let (ctx, _) = crate::layout_contract::driven_ctx();
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        walls(&mut a.ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wtype: i64 = a.ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        let row = vec![Act::Type(Fam::Wall, wtype)];
        let at = |time| egui::RawInput { time: Some(time), ..Default::default() };
        clear();
        flash(&a.ed, row.clone());
        let _ = ctx.run(at(10.0), |cx| bar(&mut a, cx));
        assert!(active());
        let _ = ctx.run(at(10.5), |cx| bar(&mut a, cx));
        assert!(active());
        let _ = ctx.run(at(11.0), |cx| bar(&mut a, cx));
        assert!(!active());
        set(&a.ed, "Wall".into(), row.clone());
        flash(&a.ed, vec![]);
        assert!(shows(&row));
        clear();
    }

    #[test]
    fn escape_that_closes_an_open_list_keeps_the_highlight() {
        let (ctx, _) = crate::layout_contract::driven_ctx();
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        walls(&mut a.ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wtype: i64 = a.ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        clear();
        set(&a.ed, "Wall".into(), vec![Act::Type(Fam::Wall, wtype)]);
        let mut frame = |list: bool, esc: bool| {
            let events = if esc {
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]
            } else {
                vec![]
            };
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |cx| {
                crate::ui_kit::keys_frame_begin(cx, false);
                if list {
                    crate::ui_kit::hold_esc(cx);
                }
                bar(&mut a, cx);
            });
            active()
        };
        assert!(frame(true, false));
        assert!(frame(false, true), "the list takes this Esc");
        assert!(frame(false, false));
        assert!(!frame(false, true), "with no list the highlight ends");
        clear();
    }

    #[test]
    fn the_strip_starts_on_the_right_in_arabic() {
        for (lang, rtl) in [(ddc_ui::i18n::Lang::En, false), (ddc_ui::i18n::Lang::Ar, true)] {
            let (ctx, _) = crate::layout_contract::driven_ctx();
            let mut a = crate::layout_contract::app_in(lang);
            walls(&mut a.ed, &[((0.0, 0.0), (4.0, 0.0))]);
            let wtype: i64 = a.ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
            clear();
            set(&a.ed, "Zq".into(), vec![Act::Type(Fam::Wall, wtype)]);
            let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
            let out = ctx.run(Default::default(), |cx| bar(&mut a, cx));
            let at = |has: &str| {
                out.shapes.iter().find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(has) => Some(t.pos.x),
                    _ => None,
                })
            };
            let (name, close) = (at("Zq").expect("the name"), at("\u{d7}").expect("the close button"));
            assert_eq!(close < name, rtl, "{lang:?}: close {close}, name {name}");
        }
        clear();
    }

    #[test]
    fn escape_goes_to_a_running_tool_first() {
        let (ctx, _) = crate::layout_contract::driven_ctx();
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        walls(&mut a.ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wtype: i64 = a.ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        clear();
        set(&a.ed, "Wall".into(), vec![Act::Type(Fam::Wall, wtype)]);
        assert!(!esc_is_taken(&a, &ctx));
        a.plan.b.ms = Some(crate::tools::measure::MeasureTool::new(crate::edit3d::measure_saved::Mode::Clear));
        let esc = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(esc(), |cx| bar(&mut a, cx));
        assert!(active(), "the tool takes the first Esc");
        a.plan.b.ms = None;
        let _ = ctx.run(esc(), |cx| bar(&mut a, cx));
        assert!(!active());
    }

    #[test]
    fn only_these_ends_with_its_highlight() {
        let (ctx, _) = crate::layout_contract::driven_ctx();
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        walls(&mut a.ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wtype: i64 = a.ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        let row = vec![Act::Type(Fam::Wall, wtype)];
        for by_next_row in [false, true] {
            clear();
            set(&a.ed, "Wall".into(), row.clone());
            let all: Vec<Sel> = members(&a.ed.model, &row).iter().map(|i| i.sel).collect();
            a.plan.b.vis.isolate(&a.ed, &all);
            with(|s| s.only = true);
            assert!(a.plan.b.vis.any());
            if by_next_row {
                set(&a.ed, "Wall".into(), row.clone());
            } else {
                clear();
            }
            let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
            assert!(!a.plan.b.vis.any(), "by_next_row {by_next_row}");
        }
        clear();
    }

    #[test]
    fn only_these_follows_the_model_and_leaves_a_later_hiding_alone() {
        let (ctx, _) = crate::layout_contract::driven_ctx();
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        walls(&mut a.ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wtype: i64 = a.ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        clear();
        with(|s| s.owes = false);
        a.ed.selection.clear();
        set(&a.ed, "Wall".into(), vec![Act::Type(Fam::Wall, wtype)]);
        a.plan.b.vis.isolate(&a.ed, &[Sel::Wall(a.ed.walls[0].id)]);
        with(|s| (s.only, s.only_of) = (true, s.stamp));
        walls(&mut a.ed, &[((0.0, 2.0), (4.0, 2.0))]);
        a.ed.selection.clear();
        let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
        let ids: Vec<i64> = a.ed.walls.iter().map(|w| w.id).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| a.plan.b.vis.visible(&a.ed, Sel::Wall(*id))), "the new wall is one of these");
        // another command ends the isolation and hides a wall: closing the highlight keeps that
        a.plan.b.vis.hide(&[Sel::Wall(ids[0])]);
        let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
        clear();
        let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
        assert!(!a.plan.b.vis.visible(&a.ed, Sel::Wall(ids[0])));
    }

    /// Under one heading stand the sizes of the windows and the families that fill them.
    #[test]
    fn a_window_and_its_family_are_one_element_on_every_level() {
        let (ctx, _) = crate::layout_contract::driven_ctx();
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        walls(&mut a.ed, &[((0.0, 0.0), (8.0, 0.0))]);
        let m = &mut a.ed.model;
        let wall_type: i64 = m.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        let level = m.add_level("Above", 3.0).unwrap();
        let (from, to) = ((0.0, 0.0), (8.0, 0.0));
        let above = ddc_model::WallSpec { a: from, b: to, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let hosts = [a.ed.walls[0].id, m.add_wall(&above).unwrap()];
        let spec = ddc_model::OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() };
        let openings = hosts.map(|wall| m.add_opening(wall, &spec).unwrap());
        m.migrate_openings_to_components().unwrap();
        let comps = openings.map(|o| m.opening_component(o).unwrap().unwrap());
        let mut families = comps.map(|c| crate::fam_params_ui::family_of(m, c).unwrap()).to_vec();
        families.dedup();
        a.ed.reload().unwrap();
        let of_family: Vec<Act> = families.iter().map(|f| Act::Comp(*f, 0)).collect();
        let heading: Vec<Act> = [Act::Size(0, 1200, 1400)].into_iter().chain(of_family.clone()).collect();
        let whole = openings.map(Sel::Opening);
        for (acts, name) in [(heading.clone(), "the heading"), (of_family, "the family")] {
            let found = members(&a.ed.model, &acts);
            assert_eq!(found.len(), 2, "{name} counts each window once");
            let mut picked = as_selection(&a.ed, &found);
            picked.sort_by_key(|s| whole.iter().position(|w| w == s));
            assert_eq!(picked, whole, "{name}");
        }
        clear();
        set(&a.ed, "Windows".into(), heading);
        isolate(&mut a, &with(|s| s.items.clone()));
        for c in comps {
            assert!(a.plan.b.vis.visible_hosted(&a.ed, Sel::Comp(c), &|_| None), "the family shows with its window");
        }
        a.plan.b.vis.reset();
        clear();
        let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
    }

    #[test]
    fn a_highlight_whose_last_element_is_gone_does_not_come_back() {
        let (ctx, _) = crate::layout_contract::driven_ctx();
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        walls(&mut a.ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wall = a.ed.walls[0].id;
        let wtype: i64 = a.ed.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        clear();
        a.ed.selection.clear();
        set(&a.ed, "Wall".into(), vec![Act::Type(Fam::Wall, wtype)]);
        let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
        assert!(active());
        a.ed.model.delete_wall(wall).unwrap();
        a.ed.reload().unwrap();
        let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
        assert!(!active() && !follows(), "nothing is left to mark");
        walls(&mut a.ed, &[((0.0, 2.0), (4.0, 2.0))]);
        a.ed.selection.clear();
        assert_eq!(members(&a.ed.model, &[Act::Type(Fam::Wall, wtype)]).len(), 1, "one of the type again");
        let _ = ctx.run(Default::default(), |cx| bar(&mut a, cx));
        assert!(!active(), "a new wall does not bring the highlight back");
        clear();
    }

    #[test]
    fn a_size_row_marks_the_doors_of_that_size() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (8.0, 0.0))]);
        let wall = ed.walls[0].id;
        let door = |along: f64, width: f64| ddc_model::OpeningSpec {
            along,
            width,
            sill: 0.0,
            height: 2.1,
            kind: "door".into(),
        };
        let mut add = |spec| ed.model.add_opening_typed(wall, &spec, ddc_model::Swing::default(), None).unwrap();
        let a = add(door(1.0, 0.9));
        add(door(3.0, 1.2));
        ed.reload().unwrap();
        let found: Vec<Sel> = members(&ed.model, &[Act::Size(1, 900, 2100)]).iter().map(|i| i.sel).collect();
        assert_eq!(found, [Sel::Opening(a.0)]);
    }
}
