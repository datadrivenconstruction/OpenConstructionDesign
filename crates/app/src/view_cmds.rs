// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! View commands of the shell:
//! - `view.tabs`: the view tab strip stays on top even with only the plan and 3D open;
//! - `view.tile`: plan beside 3D (or beside the open section) in any layout;
//! - `view.sync_sel`: a selection made in one shown view frames itself in the other shown views
//!   (level of the plan, plan centre and scale, 3D camera);
//! - `view.goto`: a searchable list of every view (plans, 3D, sections, elevations, drafting
//!   views, sheets); Enter or a click opens one;
//! - `view.section_here`: a section through the current viewpoint (plan centre looking north,
//!   3D target looking along the camera, across an open section), one undo step, opened in a tab.
//!
//! Toggles live for the session. Strings come from the `view_cmds.*` catalog keys.

use std::cell::RefCell;

use crate::editor::sec::{display_name, MIN_DEPTH};
use crate::editor::{Editor, Sel};
use crate::shell::EditorApp;
use crate::ui_kit::{cancel_button, dialog_footer, empty_note, primary_click, Dialog, DialogSize};
use ddc_geom::{v2, V2};
use ddc_model::{SectionSpec, ViewKind};
use ddc_ui::i18n::Catalog;
use ddc_ui::theme::space;
use ddc_ui::widgets::type_pick::{fold, key_step};
use ddc_ui::widgets::TextField;

#[derive(Default)]
struct St {
    tabs: bool,
    tile: bool,
    split: bool,
    sync: bool,
    /// Selection seen last frame (sync reacts to a change).
    last_sel: Vec<Sel>,
    /// Plan and 3D rectangles drawn last frame; `NOTHING` when not shown.
    plan: Option<egui::Rect>,
    d3: Option<egui::Rect>,
    /// The preview beside an assistant tab was a rail last frame.
    preview_folded: bool,
    goto: GotoUi,
}

#[derive(Default)]
struct GotoUi {
    open: bool,
    focus: bool,
    query: String,
    /// Highlighted row among the filtered ones.
    hi: usize,
}

thread_local! {
    static ST: RefCell<St> = RefCell::new(St::default());
}

fn with<R>(f: impl FnOnce(&mut St) -> R) -> R {
    ST.with(|s| f(&mut s.borrow_mut()))
}

/// The tab strip is shown even without open sections (`view.tabs`).
pub fn tabs_always() -> bool {
    with(|s| s.tabs)
}

/// Plan beside 3D or the open section (`view.tile`).
pub fn tiled() -> bool {
    with(|s| s.tile)
}

/// Selection sync between the shown views is on (`view.sync_sel`).
pub fn sync_on() -> bool {
    with(|s| s.sync)
}

/// The workspace itself splits the view area, plan on the left (from `panel_views`).
pub(crate) fn note_split(on: bool) {
    with(|s| s.split = on);
}

/// Two views share the area: the plan and the one beside it.
pub(crate) fn halves() -> bool {
    with(|s| s.tile || s.split)
}

/// An open section stands beside the plan, not over it, as `panel_views` lays them out.
pub(crate) fn section_beside_plan(a: &EditorApp) -> bool {
    !a.view3d && !a.panes.on && with(|s| s.tile || s.split)
}

/// Where the plan and the 3D view were drawn this frame (from `panel_views`).
pub fn note_rects(plan: egui::Rect, d3: egui::Rect) {
    with(|s| {
        s.plan = plan.is_positive().then_some(plan);
        s.d3 = d3.is_positive().then_some(d3);
    });
}

/// Whether the preview beside an assistant tab had room this frame (from `panel_views`).
pub(crate) fn note_preview(shown: bool) {
    with(|s| s.preview_folded = !shown);
}

/// 3D is on screen, as `panel_views` decides it: the preview of an assistant tab in place of the
/// view under it, a pane, the 3D view itself or its half of a split.
pub(crate) fn shows_3d(a: &EditorApp) -> bool {
    use crate::ai::ui::modes::{base_of, preview_over, Preview};
    let base = base_of(a);
    if let Some(p) = preview_over(base) {
        return p == Preview::D3 && !with(|s| s.preview_folded);
    }
    if base.sheet.is_some() || base.drafting.is_some() {
        return false;
    }
    if a.panes.on {
        return a.panes.shows_3d();
    }
    a.view3d || with(|s| s.plan.is_some() && s.d3.is_some())
}

/// What is picked in 3D while 3D is on screen: a hidden view keeps the pick it was left with.
pub(crate) fn sel_3d(a: &EditorApp) -> &[crate::edit3d::pick::Target] {
    if shows_3d(a) {
        &a.view.e3.sel
    } else {
        &[]
    }
}

/// A plan is on screen.
pub(crate) fn plan_shown() -> bool {
    with(|s| s.plan.is_some())
}

/// The plan and 3D areas noted this frame.
#[cfg(test)]
pub(crate) fn shown_rects() -> (Option<egui::Rect>, Option<egui::Rect>) {
    with(|s| (s.plan, s.d3))
}

fn say(a: &mut EditorApp, key: &str) {
    a.ed.status = Some(crate::tr(key, &[]));
}

fn h_tabs(a: &mut EditorApp) {
    let on = with(|s| {
        s.tabs = !s.tabs;
        s.tabs
    });
    say(a, if on { "view_cmds.tabs.on" } else { "view_cmds.tabs.off" });
}

fn h_tile(a: &mut EditorApp) {
    let split_layout = matches!(
        a.workspace().views,
        ddc_ui::workspace::ViewArrangement::SplitPlan3d { .. }
    );
    // a sheet, a drafting view or the view panes take the whole area: the press shows the views
    let covered = a.panes.on || crate::sheet_view::active().is_some() || crate::drafting_view::active().is_some();
    if covered {
        a.panes.on = false;
        crate::sheet_view::deactivate();
        crate::drafting_view::deactivate();
    }
    if split_layout && !tiled() {
        return say(a, "view_cmds.tile.layout");
    }
    let on = with(|s| {
        s.tile = covered || !s.tile;
        s.tile
    });
    // the plan pane changes size: frame the model now and again at the new pane size if cut
    a.plan.fit(&a.ed);
    a.plan.fit_if_cut = true;
    say(a, if on { "view_cmds.tile.on" } else { "view_cmds.tile.off" });
}

fn h_sync(a: &mut EditorApp) {
    let sel = a.ed.selection.clone();
    let on = with(|s| {
        s.sync = !s.sync;
        // the selection already made is not a new one
        s.last_sel = sel;
        s.sync
    });
    say(a, if on { "view_cmds.sync.on" } else { "view_cmds.sync.off" });
}

fn h_goto(_: &mut EditorApp) {
    with(|s| {
        s.goto = GotoUi {
            open: true,
            focus: true,
            ..GotoUi::default()
        };
    });
}

fn h_section_here(a: &mut EditorApp) {
    let Some((at, dir)) = viewpoint(a) else {
        return say(a, "view_cmds.here.no_view");
    };
    let bb = a.ed.model.plan_bbox().ok().flatten();
    let name = a.ed.next_section_name();
    let Some(s) = section_through(bb, at, dir, &name) else {
        return say(a, "view_cmds.here.no_view");
    };
    if let Some(id) = a.ed.add_view(&s) {
        a.open_view(id);
    }
}

/// `view.zoom_sel`: the plan frames what the selection draws there (rooms and slabs included),
/// 3D frames the selected solids.
fn h_zoom_sel(a: &mut EditorApp) {
    if a.ed.selection.is_empty() && a.ed.highlight().is_none() && !(a.view3d && !a.view.e3.sel.is_empty()) {
        return say(a, "v3d.msg.no_sel");
    }
    if a.view3d {
        if let Some(why) = a.selection_hidden_3d() {
            a.ed.say(crate::status::Severity::Info, why);
        } else if selection_box(a).is_some() {
            a.run("view.zoom_sel_3d");
        } else {
            say(a, "cmd_buttons.zoom_sel.no_shape");
        }
    } else if !crate::open::summary::frame_plan(a) {
        say(a, "cmd_buttons.zoom_sel.no_shape");
    }
}

/// One entry of the view tab strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewTab {
    Plan,
    D3,
    Section(i64),
    Drafting(i64),
    Sheet(i64),
}

/// The tabs in strip order and the one shown now.
pub(crate) fn view_tabs(a: &EditorApp) -> (Vec<ViewTab>, ViewTab) {
    let mut v = vec![ViewTab::Plan, ViewTab::D3];
    v.extend(
        a.tabs
            .iter()
            .copied()
            .filter(|id| a.ed.view_spec(*id).is_some())
            .map(ViewTab::Section),
    );
    let sheet = crate::sheet_view::active();
    let drafting = crate::drafting_view::current(&a.ed).filter(|_| sheet.is_none());
    if let Some(d) = drafting {
        v.push(ViewTab::Drafting(d));
    }
    if let Some(s) = sheet.filter(|s| a.ed.model.sheet(*s).is_ok()) {
        v.push(ViewTab::Sheet(s));
    }
    let cur = match (sheet, drafting) {
        (Some(s), _) => ViewTab::Sheet(s),
        (None, Some(d)) => ViewTab::Drafting(d),
        _ if a.view3d => ViewTab::D3,
        _ if a.panes.on => a.panes.active_view().map_or(ViewTab::Plan, ViewTab::Section),
        _ => a.section.map_or(ViewTab::Plan, ViewTab::Section),
    };
    (v, cur)
}

fn show_tab(a: &mut EditorApp, t: ViewTab) {
    match t {
        ViewTab::Plan => {
            a.show_plan();
        }
        ViewTab::D3 => {
            a.show_3d();
        }
        ViewTab::Section(id) => a.open_view(id),
        // a drafting view or a sheet is only listed while it is the open one
        ViewTab::Drafting(_) | ViewTab::Sheet(_) => {}
    }
}

/// The plan canvas is on screen: the open view, or drawn beside 3D or the section.
pub(crate) fn plan_on_screen(a: &EditorApp) -> bool {
    match view_tabs(a).1 {
        ViewTab::Sheet(_) | ViewTab::Drafting(_) => false,
        ViewTab::Plan => true,
        ViewTab::D3 | ViewTab::Section(_) => with(|s| s.plan.is_some()),
    }
}

/// Tools whose clicks are points of the plan or of 3D: a section gives them none.
pub(crate) const NEEDS_PLAN_POINT: &[&str] = &[
    "mod.rotate",
    "mod.mirror",
    "mod.mirror_draw",
    "mod.array",
    "mod.offset",
    "mod.trim",
    "mod.extend",
    "mod.split",
    "mod.divide",
    "mod.align",
    "mod.scale",
    "mod.distribute",
    "mod.match_type",
    "mod.match",
    "mod.group_place",
    "edit.paste",
];

/// The views command `id` works in, by name, when none of them is shown: it would act on a view
/// hidden behind the open one.
pub(crate) fn not_here(a: &EditorApp, id: &str) -> Option<String> {
    // several selected are matched to the first one at once, without a click
    let at_once = id == "mod.match" && a.ed.selection.len() > 1
        // copied notes go into any 2D view
        || id == "edit.paste" && crate::clip_tools::notes_view(a).is_some();
    if NEEDS_PLAN_POINT.contains(&id) && !at_once {
        let blind = matches!(view_tabs(a).1, ViewTab::Section(_)) && !plan_on_screen(a);
        return blind.then(|| format!("{}, {}", crate::tr("view_cmds.goto.kind.plan", &[]), crate::tr("view_cmds.goto.kind.3d", &[])));
    }
    let kinds: &[&str] = match id {
        "view.underlay" => &["view_cmds.goto.kind.plan"],
        "view.zoom_sel" => &["view_cmds.goto.kind.plan", "view_cmds.goto.kind.3d"],
        "view.filters" | "view.template" | "view.detail_level" | "view.thin_lines" | "view.hide_cat" | "view.level_up" | "view.level_down" => {
            &["view_cmds.goto.kind.plan", "view_cmds.goto.kind.3d", "view_cmds.goto.kind.section", "view_cmds.goto.kind.elevation"]
        }
        _ => return None,
    };
    none_shown(a, kinds)
}

/// `name` is drawn in the plan and in 3D, and neither is on screen: what to say.
pub(crate) fn unseen_here(a: &EditorApp, name: &str) -> Option<String> {
    let views = none_shown(a, &["view_cmds.goto.kind.plan", "view_cmds.goto.kind.3d"])?;
    Some(crate::tr("view_cmds.not_here", &[("name", name), ("views", &views)]))
}

fn none_shown(a: &EditorApp, kinds: &[&str]) -> Option<String> {
    let ok = match view_tabs(a).1 {
        ViewTab::Sheet(_) | ViewTab::Drafting(_) => false,
        ViewTab::Plan => true,
        ViewTab::D3 => kinds.len() > 1 || plan_on_screen(a),
        ViewTab::Section(_) => kinds.len() > 2 || plan_on_screen(a),
    };
    (!ok).then(|| kinds.iter().map(|k| crate::tr(k, &[])).collect::<Vec<_>>().join(", "))
}

/// `view.next`: the tab after the shown one, the last wraps to the plan.
fn h_next(a: &mut EditorApp) {
    let (tabs, cur) = view_tabs(a);
    let i = tabs.iter().position(|t| *t == cur).unwrap_or(0);
    show_tab(a, tabs[(i + 1) % tabs.len()]);
}

/// `view.close`: closes the shown section, elevation, drafting view or sheet; the plan and
/// 3D tabs stay.
fn h_close(a: &mut EditorApp) {
    match view_tabs(a).1 {
        ViewTab::Section(id) => a.close_view(id),
        ViewTab::Drafting(_) => crate::drafting_view::deactivate(),
        ViewTab::Sheet(_) => crate::sheet_view::deactivate(),
        ViewTab::Plan | ViewTab::D3 => say(a, "cmd_buttons.close.base"),
    }
}

/// Registration in the shell (`shell::REGISTER`).
pub fn register(app: &mut EditorApp) {
    app.register_command("view.zoom_sel", h_zoom_sel);
    app.register_command("view.next", h_next);
    app.register_command("view.close", h_close);
    app.register_command("view.tabs", h_tabs);
    app.register_command("view.tile", h_tile);
    app.register_command("view.sync_sel", h_sync);
    app.register_command("view.goto", h_goto);
    app.register_command("view.section_here", h_section_here);
}

// ---------- section here ----------

/// Point and horizontal look direction (unit) of the shown view; `None` on a sheet or a
/// drafting view, which have no model viewpoint.
fn viewpoint(a: &EditorApp) -> Option<(V2, V2)> {
    if crate::sheet_view::active().is_some() || crate::drafting_view::current(&a.ed).is_some() {
        return None;
    }
    if a.view3d {
        let c = &a.view.camera;
        let (sy, cy) = c.yaw.sin_cos();
        // the camera looks against `back()`; its yaw gives the horizontal part even top-down
        let dir = v2(-f64::from(cy), -f64::from(sy));
        let [x, y, _] = a.ed.scene_origin().to_world(c.target);
        return Some((v2(x, y), dir));
    }
    if let Some(s) = a.section.and_then(|id| a.ed.view_spec(id)) {
        // across the open section: through the middle of its depth, looking along its line
        let (p, q) = crate::editor::sec::ends(s);
        let d = q - p;
        let l = d.len();
        if l < 1e-9 {
            return None;
        }
        let n = crate::editor::sec::look(s);
        let half = if s.kind == ViewKind::Section { s.depth / 2.0 } else { 0.0 };
        return Some(((p + q) * 0.5 + n * half, d * (1.0 / l)));
    }
    Some((a.plan.center, v2(0.0, 1.0)))
}

/// Margin around the model on both ends of the line and beyond the far side, m.
const HERE_MARGIN: f64 = 1.0;
/// Half length of the line when the model is empty, m.
const HERE_HALF: f64 = 5.0;

/// Section through `at` looking along `dir` (unit, horizontal): the line spans the plan box `bb`
/// across the look with a margin, the depth reaches its far side. Without a box (empty model) or
/// with the model behind, a 10 m line with the default depth.
pub(crate) fn section_through(
    bb: Option<[f64; 4]>,
    at: V2,
    dir: V2,
    name: &str,
) -> Option<SectionSpec> {
    let l = dir.len();
    if !(l > 1e-9) || !at.x.is_finite() || !at.y.is_finite() {
        return None;
    }
    let d = dir * (1.0 / l);
    // the look is to the left of a->b: u = (d.y, -d.x) gives left(u) = d
    let u = v2(d.y, -d.x);
    let corners = bb.map(|b| [v2(b[0], b[1]), v2(b[2], b[1]), v2(b[2], b[3]), v2(b[0], b[3])]);
    let dot = |p: V2, w: V2| (p - at).x * w.x + (p - at).y * w.y;
    let (t0, t1, depth) = match corners {
        Some(cs) => {
            let ts: Vec<f64> = cs.iter().map(|c| dot(*c, u)).collect();
            let far = cs.iter().map(|c| dot(*c, d)).fold(f64::MIN, f64::max);
            let t0 = ts.iter().copied().fold(f64::MAX, f64::min).min(-HERE_HALF / 5.0);
            let t1 = ts.iter().copied().fold(f64::MIN, f64::max).max(HERE_HALF / 5.0);
            let depth = if far > 0.0 {
                far + HERE_MARGIN
            } else {
                crate::editor::sec::DEFAULT_DEPTH
            };
            (t0 - HERE_MARGIN, t1 + HERE_MARGIN, depth)
        }
        None => (-HERE_HALF, HERE_HALF, crate::editor::sec::DEFAULT_DEPTH),
    };
    let (a, b) = (at + u * t0, at + u * t1);
    Some(SectionSpec {
        kind: ViewKind::Section,
        name: name.into(),
        a: (a.x, a.y),
        b: (b.x, b.y),
        depth: depth.max(MIN_DEPTH),
        far_clip: true,
        steps: vec![],
    })
}

// ---------- selection sync ----------

/// Bounding box of the selection in the 3D scene (from its origin), every selected range.
pub(crate) fn selection_box(a: &EditorApp) -> Option<ddc_render::Aabb> {
    let ranges = a.ed.highlight_all();
    // the bodies picked in 3D are of the selection only while 3D is on screen
    if a.view3d {
        crate::view3d::box_of(a, &ranges)
    } else {
        a.scene.bounds_of_set(&ranges)
    }
}

/// The one level all selected elements are on, when it is not the shown one.
fn other_level(ed: &Editor) -> Option<i64> {
    let rows = crate::query::plain_rows(ed);
    let chosen: std::collections::HashSet<_> = ed.selection.iter().collect();
    let mut lv = rows
        .iter()
        .filter(|r| chosen.contains(&r.sel))
        .map(|r| r.level);
    let first = lv.next()?;
    (lv.all(|l| l == first) && first != ed.level).then_some(first)
}

/// Frames a new selection in the shown views it was not made in: `pointer` over a view marks
/// it as the origin; from elsewhere (table, browser, palette) every shown view follows.
fn sync(a: &mut EditorApp, pointer: Option<egui::Pos2>) {
    let sel = a.ed.selection.clone();
    let (on, changed, plan, d3) = with(|s| {
        let changed = s.last_sel != sel;
        if changed {
            s.last_sel = sel.clone();
        }
        (s.sync, changed, s.plan, s.d3)
    });
    if !on || !changed || sel.is_empty() {
        return;
    }
    let inside = |r: Option<egui::Rect>| r.zip(pointer).is_some_and(|(r, p)| r.contains(p));
    if plan.is_some() && !inside(plan) {
        if let Some(l) = other_level(&a.ed) {
            a.ed.set_level(l);
            a.ed.selection = sel.clone();
        }
        match selection_box(a) {
            Some(b) => {
                let o = a.ed.scene_origin();
                let [lo, hi] = [b.min, b.max].map(|p| o.to_world(p)).map(|p| v2(p[0], p[1]));
                a.plan.center = (lo + hi) * 0.5;
                a.plan.scale = crate::open::first_view::scale_for(lo, hi);
            }
            None => {
                crate::open::summary::frame_plan(a);
            }
        }
    }
    if d3.is_some() && !inside(d3) {
        if let Some(b) = selection_box(a) {
            let aspect = a.view.nav.aspect;
            a.view.nav.end_walk(&mut a.view.camera);
            a.view.nav.fit_animated(&mut a.view.camera, Some(b), aspect);
        }
    }
    with(|s| s.last_sel = a.ed.selection.clone());
}

// ---------- go to view ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dest {
    Plan(i64),
    D3,
    View(i64),
    Drafting(i64),
    Sheet(i64),
}

/// One row of the list: where it goes, its name and the kind word.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub dest: Dest,
    pub name: String,
    pub kind: String,
}

/// Every view of the project in browser order.
pub(crate) fn items(ed: &Editor, c: &Catalog) -> Vec<Item> {
    let mut v = vec![];
    let plan = c.t("browser.plan");
    for (id, name, _) in ed.levels() {
        v.push(Item {
            dest: Dest::Plan(id),
            name: format!("{plan} \u{b7} {name}"),
            kind: c.t("view_cmds.goto.kind.plan"),
        });
    }
    v.push(Item {
        dest: Dest::D3,
        name: c.t("cmd.view.3d"),
        kind: c.t("view_cmds.goto.kind.3d"),
    });
    for (id, s) in &ed.views {
        let kind = match s.kind {
            ViewKind::Section => "view_cmds.goto.kind.section",
            _ => "view_cmds.goto.kind.elevation",
        };
        v.push(Item {
            dest: Dest::View(*id),
            name: display_name(s),
            kind: c.t(kind),
        });
    }
    for d in ed.model.draftings().unwrap_or_default() {
        v.push(Item {
            dest: Dest::Drafting(d.id),
            name: d.name,
            kind: c.t("view_cmds.goto.kind.drafting"),
        });
    }
    for (id, s) in ed.model.sheets().unwrap_or_default() {
        v.push(Item {
            dest: Dest::Sheet(id),
            name: format!("{} {}", s.number, s.name),
            kind: c.t("view_cmds.goto.kind.sheet"),
        });
    }
    v
}

/// Rows whose name or kind matches the query (case and spaces ignored).
pub(crate) fn filtered(items: &[Item], query: &str) -> Vec<usize> {
    let q = fold(query);
    items
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            q.is_empty() || fold(&it.name).contains(&q) || fold(&it.kind).contains(&q)
        })
        .map(|(i, _)| i)
        .collect()
}

/// The view shown now, for marking its row.
fn current(a: &EditorApp) -> Dest {
    if let Some(s) = crate::sheet_view::active() {
        return Dest::Sheet(s);
    }
    if let Some(d) = crate::drafting_view::current(&a.ed) {
        return Dest::Drafting(d);
    }
    if a.view3d {
        return Dest::D3;
    }
    a.section.map_or(Dest::Plan(a.ed.level), Dest::View)
}

/// Shows `d` in the view area, as the browser and the tabs do.
pub(crate) fn go(a: &mut EditorApp, d: Dest) {
    match d {
        Dest::Plan(l) => {
            a.ed.set_level(l);
            a.show_plan();
        }
        Dest::D3 => {
            a.show_3d();
            a.section = None;
        }
        Dest::View(id) => a.open_view(id),
        Dest::Drafting(id) => crate::drafting_view::open(id),
        Dest::Sheet(id) => crate::sheet_view::open(id),
    }
}

/// Search glyph and text offsets of the filter field, as in the find window.
const SEARCH_ICON_X: f32 = space::XS;
const SEARCH_TEXT_X: f32 = space::XS + ddc_ui::theme::icon_size::SM + space::SM;

fn goto_body(
    ui: &mut egui::Ui,
    c: &Catalog,
    st: &mut GotoUi,
    items: &[Item],
    cur: Dest,
    pick: &mut Option<Dest>,
    close: &mut bool,
) {
    let th = ddc_ui::theme::of(ui.ctx());
    let (hint, clear) = (c.t("view_cmds.goto.search"), c.t("find_replace.find_clear"));
    let out = TextField::new(&mut st.query)
        .id_salt("cmd1.goto.query")
        .labelled_by(egui::Id::new("cmd1.goto.query").with("lbl"), &hint)
        .hint(&hint)
        .search("find", SEARCH_ICON_X, SEARCH_TEXT_X, &clear)
        .width(ui.available_width())
        .show(ui, &th);
    if std::mem::take(&mut st.focus) {
        out.response.request_focus();
    }
    if out.changed {
        st.hi = 0;
    }
    let shown = filtered(items, &st.query);
    let (up, down, enter) = ui.input_mut(|i| {
        let none = egui::Modifiers::NONE;
        (
            i.consume_key(none, egui::Key::ArrowUp),
            i.consume_key(none, egui::Key::ArrowDown),
            i.key_pressed(egui::Key::Enter),
        )
    });
    if up {
        st.hi = key_step(st.hi, shown.len(), -1);
    }
    if down {
        st.hi = key_step(st.hi, shown.len(), 1);
    }
    st.hi = st.hi.min(shown.len().saturating_sub(1));
    ui.add_space(space::XS);
    if shown.is_empty() {
        empty_note(ui, c.t("view_cmds.goto.none"), Some(c.t("view_cmds.goto.none_hint").as_str()));
    } else {
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 2.0 * space::XS;
        let height = (ui.available_height() - crate::ui_kit::footer_room(ui)).max(row_h * 3.0);
        egui::ScrollArea::vertical()
            .id_salt("cmd1.goto.list")
            .auto_shrink([false, false])
            .max_height(height)
            .show_rows(ui, row_h, shown.len(), |ui, range| {
                for k in range {
                    let it = &items[shown[k]];
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_h),
                        egui::Sense::click(),
                    );
                    let on = k == st.hi || it.dest == cur;
                    let fg = ddc_ui::widgets::paint_state(ui, &th, rect, &resp, on);
                    let inner = rect.shrink2(egui::vec2(space::SM, 0.0));
                    let kind = ui.painter().text(
                        inner.right_center(),
                        egui::Align2::RIGHT_CENTER,
                        &it.kind,
                        th.font(ddc_ui::theme::Role::Small),
                        th.c("text.secondary"),
                    );
                    let room = (inner.width() - kind.width() - space::MD).max(1.0);
                    let g = ddc_ui::widgets::elide(
                        ui,
                        &it.name,
                        th.font(ddc_ui::theme::Role::Body),
                        fg,
                        room,
                    );
                    let y = inner.center().y - g.size().y / 2.0;
                    ui.painter().galley(egui::pos2(inner.left(), y), g, fg);
                    if k == st.hi && (up || down) {
                        ui.scroll_to_rect(rect, None);
                    }
                    if resp.clicked() {
                        *pick = Some(it.dest);
                    }
                }
            });
    }
    if enter && !shown.is_empty() {
        *pick = Some(items[shown[st.hi]].dest);
    }
    dialog_footer(ui, |ui| {
        let blocked = shown.is_empty().then(|| c.t("view_cmds.goto.none"));
        if primary_click(ui, c.t("view_cmds.goto.open"), blocked.as_deref()) && !shown.is_empty() {
            *pick = Some(items[shown[st.hi]].dest);
        }
        if cancel_button(ui, c.t("find_replace.close")).clicked() {
            *close = true;
        }
    });
}

fn goto_frame(a: &mut EditorApp, ctx: &egui::Context) {
    let mut st = with(|s| std::mem::take(&mut s.goto));
    if !st.open {
        with(|s| s.goto = st);
        return;
    }
    let items = items(&a.ed, &a.sh.cat);
    let cur = current(a);
    let (mut pick, mut close, mut open) = (None, false, true);
    {
        let c = &a.sh.cat;
        Dialog::new("view_cmds.goto", c.t("cmd.view.goto"), DialogSize::Tool)
            .open(&mut open)
            .show(ctx, |ui| goto_body(ui, c, &mut st, &items, cur, &mut pick, &mut close));
    }
    st.open = open && !close && pick.is_none();
    with(|s| s.goto = st);
    if let Some(d) = pick {
        go(a, d);
    }
}

/// Per frame from the shell, after the views were drawn.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    sync(a, ctx.pointer_latest_pos());
    goto_frame(a, ctx);
}

/// Fresh go-to window for the layout probes.
#[cfg(test)]
pub(crate) fn open_goto_for_layout(query: &str) {
    with(|s| {
        s.goto = GotoUi {
            open: true,
            query: query.into(),
            ..GotoUi::default()
        };
    });
}

#[cfg(test)]
#[path = "view_cover_tests.rs"]
mod cover_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use ddc_ui::Lang;

    fn reset() {
        with(|s| *s = St::default());
    }

    fn app() -> EditorApp {
        reset();
        crate::shot_press::set_screenshot_mode(true);
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.prefs.path = None;
        a
    }

    fn wall(a: &mut EditorApp, x0: f64, y0: f64, x1: f64, y1: f64) {
        let spec = ddc_model::WallSpec {
            a: (x0, y0),
            b: (x1, y1),
            level: a.ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: a.ed.types[0].id,
            offset0: None,
        };
        a.ed.model.add_wall(&spec).unwrap();
        a.ed.reload().unwrap();
    }

    #[test]
    fn toggles_flip_and_say_so() {
        let mut a = app();
        assert!(!tabs_always() && !tiled() && !sync_on());
        assert!(a.run("view.tabs"));
        assert!(tabs_always());
        assert_eq!(a.ed.status.as_deref(), Some(crate::tr("view_cmds.tabs.on", &[]).as_str()));
        assert!(a.run("view.tabs"));
        assert!(!tabs_always());
        assert!(a.run("view.tile"));
        assert!(tiled());
        assert!(a.run("view.tile"));
        assert!(!tiled());
        assert!(a.run("view.sync_sel"));
        assert!(sync_on());
        assert_eq!(a.ed.status.as_deref(), Some(crate::tr("view_cmds.sync.on", &[]).as_str()));
    }

    #[test]
    fn section_through_spans_the_model_and_looks_along_the_direction() {
        let bb = Some([0.0, 0.0, 10.0, 6.0]);
        let s = section_through(bb, v2(5.0, 1.0), v2(0.0, 1.0), "S").unwrap();
        let n = crate::editor::sec::look(&s);
        assert!((n.x).abs() < 1e-9 && (n.y - 1.0).abs() < 1e-9, "looks north: {n:?}");
        let (xa, xb) = (s.a.0.min(s.b.0), s.a.0.max(s.b.0));
        assert!(xa <= -1.0 + 1e-9 && xb >= 11.0 - 1e-9, "line spans the model: {s:?}");
        assert!((s.a.1 - 1.0).abs() < 1e-9 && (s.b.1 - 1.0).abs() < 1e-9);
        assert!((s.depth - 6.0).abs() < 1e-9, "far side 5 m ahead + 1 m: {}", s.depth);
        // the model behind the cut: default depth, never below the minimum
        let s = section_through(bb, v2(5.0, 9.0), v2(0.0, 1.0), "S").unwrap();
        assert_eq!(s.depth, crate::editor::sec::DEFAULT_DEPTH);
        // empty model: a 10 m line through the point
        let s = section_through(None, v2(2.0, 3.0), v2(1.0, 0.0), "S").unwrap();
        let (p, q) = crate::editor::sec::ends(&s);
        assert!(((q - p).len() - 10.0).abs() < 1e-9);
        assert!((((p + q) * 0.5) - v2(2.0, 3.0)).len() < 1e-9);
        let n = crate::editor::sec::look(&s);
        assert!((n.x - 1.0).abs() < 1e-9, "looks east: {n:?}");
        assert!(section_through(bb, v2(0.0, 0.0), v2(0.0, 0.0), "S").is_none());
    }

    #[test]
    fn section_here_adds_one_undoable_view_and_opens_it() {
        let mut a = app();
        wall(&mut a, 0.0, 0.0, 8.0, 0.0);
        wall(&mut a, 0.0, 5.0, 8.0, 5.0);
        a.plan.center = v2(4.0, 2.0);
        let before = a.ed.views.len();
        assert!(a.run("view.section_here"));
        assert_eq!(a.ed.views.len(), before + 1);
        let (id, s) = a.ed.views.last().cloned().unwrap();
        assert_eq!(a.section, Some(id));
        assert!(a.tabs.contains(&id));
        assert!(s.a.1 == 2.0 && s.b.1 == 2.0, "through the plan centre: {s:?}");
        assert!(s.depth > 3.0, "reaches the far wall: {}", s.depth);
        // from the open section: across it
        assert!(a.run("view.section_here"));
        let (_, s2) = a.ed.views.last().cloned().unwrap();
        let n = crate::editor::sec::look(&s2);
        assert!(n.y.abs() < 1e-9, "looks along the first section's line: {n:?}");
        a.run("edit.undo");
        a.run("edit.undo");
        assert_eq!(a.ed.views.len(), before);
    }

    #[test]
    fn section_here_through_a_lone_component_cuts_it() {
        let mut a = app();
        crate::shot_scenes::look_family(&mut a.ed, "Floor Lamp", "fine").unwrap();
        // a fitted plan is centred on the lamp, so the section through its middle meets it
        a.plan.fit(&a.ed);
        assert!(a.plan.center.len() < 0.1, "{:?}", a.plan.center);
        assert!(a.run("view.section_here"));
        let (id, _) = a.ed.views.last().cloned().unwrap();
        let d = a.ed.draw_view(id);
        assert_eq!(crate::section_hud::section_empty_kind(d.as_ref(), ddc_model::ViewKind::Section), None);
        let cuts = d.unwrap().prims.iter().filter(|p| matches!(p, ddc_model::ViewPrim::SectionCut { table: "comp", .. })).count();
        assert!(cuts > 0, "the lamp is cut");
    }

    #[test]
    fn section_here_in_3d_follows_the_camera() {
        let mut a = app();
        a.view3d = true;
        a.view.camera.target = ddc_render::glam::Vec3::new(3.0, 4.0, 1.0);
        a.view.camera.yaw = std::f32::consts::PI; // eye to the west, looking east
        assert!(a.run("view.section_here"));
        let (_, s) = a.ed.views.last().cloned().unwrap();
        let n = crate::editor::sec::look(&s);
        assert!((n.x - 1.0).abs() < 1e-6 && n.y.abs() < 1e-6, "{n:?}");
        let (p, q) = crate::editor::sec::ends(&s);
        assert!((((p + q) * 0.5).x - 3.0).abs() < 1e-6);
        assert!(!a.view3d && a.section.is_some(), "the new section is opened");
    }

    /// Far from zero the 3D scene has an origin of its own; sections and plans stay in the world.
    #[test]
    fn a_far_model_is_cut_and_framed_where_it_stands() {
        let mut a = app();
        wall(&mut a, 500_000.0, 0.0, 500_008.0, 0.0);
        a.ed.plan_origin = crate::scene_origin::SceneOrigin { x: 500_000.0, y: 0.0, z: 0.0 };
        a.scene = a.ed.scene_all();
        note_rects(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)),
            egui::Rect::NOTHING,
        );
        a.run("view.sync_sel");
        a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
        assert!(selection_box(&a).unwrap().max.x < 10.0, "the scene is near its origin");
        sync(&mut a, None);
        assert!((a.plan.center - v2(500_004.0, 0.0)).len() < 0.5, "{:?}", a.plan.center);

        a.view3d = true;
        a.view.camera.target = ddc_render::glam::Vec3::new(3.0, 0.0, 1.0);
        a.view.camera.yaw = std::f32::consts::PI;
        assert!(a.run("view.section_here"));
        let (_, s) = a.ed.views.last().cloned().unwrap();
        let (p, q) = crate::editor::sec::ends(&s);
        assert!((((p + q) * 0.5).x - 500_003.0).abs() < 1e-3, "{s:?}");
    }

    #[test]
    fn tiling_brings_the_views_out_from_under_a_sheet_and_the_panes() {
        let mut a = app();
        let sheet = a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-1", "Plan")).unwrap();
        assert!(a.run("view.tile"));
        crate::sheet_view::open(sheet);
        assert!(a.run("view.tile"));
        assert!(crate::sheet_view::active().is_none() && tiled(), "shown, not switched off unseen");
        a.panes.on = true;
        assert!(a.run("view.tile"));
        assert!(!a.panes.on && tiled());
        assert!(a.run("view.tile"));
        assert!(!tiled(), "in sight it goes off");
    }

    #[test]
    fn goto_lists_every_view_filters_and_opens() {
        let mut a = app();
        let l2 = a.ed.add_level("Roof", 6.0).unwrap();
        let s = section_through(None, v2(0.0, 0.0), v2(0.0, 1.0), "Cut A").unwrap();
        let sec = a.ed.add_view(&s).unwrap();
        for lang in [Lang::En, Lang::Ru] {
            let c = Catalog::new(lang);
            let it = items(&a.ed, &c);
            assert!(it.iter().any(|i| i.dest == Dest::Plan(l2)));
            assert!(it.iter().any(|i| i.dest == Dest::D3));
            assert!(it.iter().any(|i| i.dest == Dest::View(sec) && i.name == "Cut A"));
            assert!(it.iter().all(|i| !i.kind.is_empty() && !i.kind.starts_with("view_cmds.")));
            let f = filtered(&it, "cut a");
            assert_eq!(f.len(), 1);
            assert_eq!(it[f[0]].dest, Dest::View(sec));
        }
        assert!(a.run("view.goto"));
        assert!(with(|s| s.goto.open));
        go(&mut a, Dest::View(sec));
        assert_eq!(a.section, Some(sec));
        go(&mut a, Dest::Plan(l2));
        assert_eq!((a.ed.level, a.section, a.view3d), (l2, None, false));
        go(&mut a, Dest::D3);
        assert!(a.view3d);
    }

    #[test]
    fn sync_frames_the_plan_on_a_selection_made_elsewhere() {
        let mut a = app();
        wall(&mut a, 100.0, 100.0, 104.0, 100.0);
        let w = a.ed.walls[0].id;
        a.plan.center = v2(0.0, 0.0);
        note_rects(
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0)),
            egui::Rect::NOTHING,
        );
        // off: nothing moves
        a.ed.selection = vec![Sel::Wall(w)];
        sync(&mut a, None);
        assert_eq!(a.plan.center, v2(0.0, 0.0));
        a.ed.selection.clear();
        a.run("view.sync_sel");
        // made with the pointer over the plan: the plan stays
        a.ed.selection = vec![Sel::Wall(w)];
        sync(&mut a, Some(egui::pos2(10.0, 10.0)));
        assert_eq!(a.plan.center, v2(0.0, 0.0));
        // made elsewhere (browser, table, palette): the plan frames it
        a.ed.selection.clear();
        sync(&mut a, None);
        a.ed.selection = vec![Sel::Wall(w)];
        sync(&mut a, Some(egui::pos2(900.0, 10.0)));
        assert!((a.plan.center - v2(102.0, 100.0)).len() < 3.0, "{:?}", a.plan.center);
    }

    fn room_app() -> (EditorApp, i64) {
        let mut a = app();
        // the app opens in Select; the fixture draws its four walls with the wall tool
        a.ed.set_mode(crate::wall_tool::Mode::Polyline);
        crate::schedule::test_room(&mut a.ed);
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        if a.ed.rooms.is_empty() {
            let spec = ddc_model::RoomSpec {
                level: a.ed.level,
                name: "R".into(),
                number: "1".into(),
                point: (3.0, 2.0),
                height: 3.0,
            };
            a.ed.model.add_room(&spec).unwrap();
            a.ed.reload().unwrap();
        }
        let id = a.ed.rooms[0].id;
        (a, id)
    }

    /// In a section Move and Copy start there; a tool that needs a plan point says where it works
    /// and arms nothing behind the section.
    #[test]
    fn modify_buttons_in_a_section_work_there_or_say_where() {
        let (mut a, _) = room_app();
        a.section = Some(1);
        let wall = Sel::Wall(a.ed.walls[0].id);
        a.ed.selection = vec![wall];
        for cmd in NEEDS_PLAN_POINT {
            a.ed.status = None;
            assert!(a.run(cmd), "{cmd}");
            let said = a.ed.status.clone().unwrap_or_default();
            assert!(said.ends_with(&not_here(&a, cmd).unwrap()), "{cmd}: {said}");
            assert_eq!((a.active_command(), a.ed.selection.clone()), (None, vec![wall]), "{cmd}");
            assert!(!a.ed.tool_armed() && crate::clip_tools::armed_command(&a.ed).is_none(), "{cmd}");
        }
        for (cmd, tool) in [("mod.move", "move"), ("mod.copy", "copy")] {
            assert!(a.run(cmd));
            assert_eq!(a.active_command(), Some(cmd));
            assert_eq!(a.step_hint(), Some((tool.into(), "first".into())));
            assert!(a.sview.takes_value() && !crate::interact::sessions::modify::running(&a.ed));
        }
        a.run("view.zoom_fit");
        assert_eq!(a.active_command(), Some("mod.copy"), "a zoom keeps the tool");
        a.section = Some(2);
        a.sync_level_tool();
        assert!(!a.sview.takes_value(), "another section");
        // the same in a pane of the split screen
        use crate::view_panes::Src;
        (a.section, a.panes.on) = (None, true);
        a.panes.focus(Src::View(1));
        let slot = a.panes.active;
        a.panes.sviews_mut()[slot].start_shift(&mut a.ed, 1, false);
        a.sync_level_tool();
        assert!(a.typed_view().takes_value(), "digits and signs belong to the pane");
        assert_eq!(a.active_command(), Some("mod.move"));
        assert_eq!(a.step_hint(), Some(("move".into(), "first".into())));
        a.panes.focus(Src::Plan(a.ed.level));
        a.sync_level_tool();
        assert!(!a.panes.sviews()[slot].takes_value(), "another pane");
        a.panes.on = false;
        a.section = Some(2);
        // beside the plan they are the plan's tools
        let r = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
        note_rects(r, egui::Rect::NOTHING);
        assert!(a.run("mod.rotate") && crate::interact::sessions::modify::running(&a.ed));
        note_rects(egui::Rect::NOTHING, egui::Rect::NOTHING);
    }

    /// Over a sheet, and in a section without the plan beside it, a view tool leaves the hidden
    /// view alone and says once where it works.
    #[test]
    fn view_tools_leave_a_view_that_is_not_shown_alone_and_say_where_they_work() {
        let (mut a, id) = room_app();
        a.ed.selection = vec![Sel::Room(id)];
        let up = a.ed.model.add_level("Up", 3.0).unwrap();
        a.ed.reload().unwrap();
        let plan = ddc_model::ViewKey::Plan(a.ed.level);
        let state = |a: &EditorApp| {
            let g = a.ed.model.view_gfx(plan).unwrap().effective;
            (g.detail, a.ed.view_thin.len(), a.ed.underlay_on, a.ed.level, a.plan.center, a.ed.undo_len())
        };
        let sheet = a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-1", "Plan")).unwrap();
        crate::sheet_view::open(sheet);
        let before = state(&a);
        for cmd in ["view.detail_level", "view.thin_lines", "view.hide_cat", "view.underlay", "view.zoom_sel", "view.level_up", "view.filters"] {
            a.ed.status = None;
            assert!(a.run(cmd), "{cmd}");
            assert!(state(&a) == before, "{cmd} changed the plan behind the sheet");
            let said = a.ed.status.clone().unwrap_or_default();
            assert!(said.ends_with(&not_here(&a, cmd).unwrap()), "{cmd}: {said}");
        }
        crate::sheet_view::deactivate();

        a.section = Some(1);
        assert!(not_here(&a, "view.detail_level").is_none(), "a section has a detail level");
        assert_eq!(not_here(&a, "view.underlay"), Some(crate::tr("view_cmds.goto.kind.plan", &[])));
        let r = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
        note_rects(r, egui::Rect::NOTHING);
        assert!(not_here(&a, "view.underlay").is_none(), "the plan stands beside the section");
        // the assistant crops the dependent view shown there, and the plan when none is shown
        let level = a.ed.level;
        let part = crate::dependent_ui::create(&mut a.ed, level).unwrap();
        assert_eq!(crate::dependent_ui::shown(&a), Some(part));
        (a.section, a.view3d) = (None, true);
        assert_eq!(crate::dependent_ui::shown(&a), Some(part), "beside 3D");
        note_rects(egui::Rect::NOTHING, r);
        assert_eq!(crate::dependent_ui::shown(&a), None, "3D alone");
        crate::dependent_ui::close();
        (a.section, a.view3d) = (Some(1), false);
        note_rects(egui::Rect::NOTHING, egui::Rect::NOTHING);

        a.section = None;
        assert!(a.run("view.underlay") && a.run("view.detail_level") && a.run("view.level_up"));
        let now = state(&a);
        assert!(now.0 != before.0 && now.2 != before.2 && now.3 == up, "in the plan they work");
    }

    #[test]
    fn zoom_sel_frames_a_selected_room_in_the_plan() {
        let (mut a, id) = room_app();
        a.ed.selection = vec![Sel::Room(id)];
        a.plan.center = v2(500.0, 500.0);
        a.plan.scale = 3.0;
        assert!(a.run("view.zoom_sel"));
        let ring = &a.ed.rooms[0].rings[0];
        let (lo, hi) = ring.iter().fold((ring[0], ring[0]), |(lo, hi), p| {
            (v2(lo.x.min(p.x), lo.y.min(p.y)), v2(hi.x.max(p.x), hi.y.max(p.y)))
        });
        assert!((a.plan.center - (lo + hi) * 0.5).len() < 0.5, "{:?}", a.plan.center);
        assert!(a.plan.scale > 10.0, "the room fills the view: {}", a.plan.scale);
        assert_ne!(a.ed.status.as_deref(), Some(crate::tr("v3d.msg.no_sel", &[]).as_str()));
    }

    /// 3 m in 17 risers: the run is 16 x (0.63 - 6 / 17) = 4.43294 m. A ramp up 0.5 m at 1:12 runs 6 m.
    #[test]
    fn zoom_sel_and_a_warning_frame_a_stair_and_a_ramp() {
        let mut a = app();
        let (lv, z) = (a.ed.level, a.ed.elevation);
        let top = a.ed.model.add_level("Upper", z + 9.0).unwrap();
        let s = ddc_model::StairSpec { top_offset: -6.0, ..ddc_model::StairSpec::straight(lv, top, (100.0, 50.0), 0.0) };
        let stair = a.ed.model.add_stair(&s).unwrap();
        let mut r = ddc_model::RampSpec::new(lv, None, vec![(200.0, 50.0), (206.0, 50.0)]);
        r.top_offset = 0.5;
        let ramp = a.ed.model.add_ramp(&r).unwrap();
        a.ed.reload().unwrap();
        let run = 16.0 * (0.63 - 6.0 / 17.0);
        a.ed.selection = vec![crate::editor::structx::sel("stair", stair).unwrap()];
        assert!(a.run("view.zoom_sel"));
        let c = a.plan.center;
        assert!((c.x - (100.0 + run / 2.0)).abs() < 1e-6 && (c.y - 50.0).abs() < 0.61, "{c:?}");
        assert!((a.plan.scale - 600.0 / run).abs() < 1e-6, "{}", a.plan.scale);
        a.show_warning("ramp", ramp);
        assert!((a.plan.center - v2(203.0, 50.0)).len() < 1e-6, "{:?}", a.plan.center);
        a.show_warning("stair", stair);
        assert!((a.plan.center.x - c.x).abs() < 1e-6, "{:?}", a.plan.center);
    }

    #[test]
    fn zoom_sel_without_a_selection_says_so_and_keeps_the_view() {
        let (mut a, _) = room_app();
        a.ed.selection.clear();
        a.plan.center = v2(7.0, 8.0);
        assert!(a.run("view.zoom_sel"));
        assert_eq!(a.plan.center, v2(7.0, 8.0));
        assert_eq!(a.ed.status.as_deref(), Some(crate::tr("v3d.msg.no_sel", &[]).as_str()));
    }

    #[test]
    fn next_walks_the_tabs_and_close_closes_the_open_section() {
        let mut a = app();
        wall(&mut a, 0.0, 0.0, 8.0, 0.0);
        a.plan.center = v2(4.0, 2.0);
        assert!(a.run("view.section_here"));
        let first = a.section.unwrap();
        assert!(a.run("view.section_here"));
        let second = a.section.unwrap();
        assert_eq!(view_tabs(&a).0.len(), 4, "plan, 3D and two sections");
        // from the second section the strip wraps to the plan, then 3D, then the sections
        assert!(a.run("view.next"));
        assert_eq!((a.section, a.view3d), (None, false));
        assert!(a.run("view.next"));
        assert!(a.view3d);
        // from 3D the next tab is the first section, which leaves 3D
        assert!(a.run("view.next"));
        assert_eq!((a.section, a.view3d), (Some(first), false));
        assert!(a.run("view.next"));
        assert_eq!(a.section, Some(second));
        // close drops the open one and leaves the other tab
        assert!(a.run("view.close"));
        assert!(!a.tabs.contains(&second) && a.tabs.contains(&first));
        assert_ne!(a.section, Some(second));
        // the plan has nothing to close: it says so and stays
        a.section = None;
        let tabs = a.tabs.clone();
        assert!(a.run("view.close"));
        assert_eq!(a.tabs, tabs);
        assert_eq!(a.ed.status.as_deref(), Some(crate::tr("cmd_buttons.close.base", &[]).as_str()));
    }

    #[test]
    fn tile_frames_the_plan_again() {
        let mut a = app();
        wall(&mut a, 0.0, 0.0, 8.0, 0.0);
        a.plan.center = v2(900.0, 900.0);
        assert!(a.run("view.tile"));
        assert!((a.plan.center - v2(4.0, 0.0)).len() < 1.0, "{:?}", a.plan.center);
    }
}
