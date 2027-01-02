// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Draft editors whose edits stay outside the model until applied: family tabs, the open line
//! pattern or hatch entry, the view range line styles, the view graphics window (view, filter,
//! object styles), the material card, the type dialog, the parameter editor, the project
//! information window, the project parameter form and the tag type window. Text typed in the other
//! windows and sections is listed in [`WINDOWS`]. Close, New and Open ask about all of them
//! through the one unsaved-changes question.
//!
//! The last model check (`crate::ai::ui::checks::last`) is kept per thread too, but it is a
//! result the checks can make again, not an edit: Close, New and Open ask nothing about it.
//! The AI status (`crate::ai::ui::status::latest`) is per thread as well: it reads the state of
//! each frame and holds no edit, so it asks nothing either.
//! The project units dialog (`crate::shell::units_win::is_open`) keeps the unit picked until
//! its OK: one click to pick again, so Close, New and Open drop it with the dialog.

use ddc_model::Model;
use ddc_ui::{Catalog, Lang};

use crate::editor::Editor;
use crate::shell::EditorApp;

/// One editor holding edits the project file does not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Draft {
    Family(String),
    Line(String),
    Styles,
    /// Planes of the view range not applied yet.
    ViewRange,
    /// Pen weights not applied yet.
    Pens,
    /// View template details, by the stored template name.
    Template(String),
    /// View graphics of the named view.
    View(String),
    /// Filter rule editor; an empty name is a new filter not named yet.
    Filter(String),
    ObjectStyles,
    /// Material card, by the stored material name.
    Material(String),
    /// Type dialog, by the stored type name.
    Type(String),
    /// Parameter editor, by family name.
    Params(String),
    /// Project information window with typed values.
    ProjectInfo,
    /// Form of the project parameters window, by the typed name; may be empty.
    ProjectParam(String),
    /// Schedules window: staged cells and the unsaved definition form, counted.
    Schedules(usize),
    /// Circuits window: circuits with values not applied, counted.
    Circuits(usize),
    /// Typed text of one of [`WINDOWS`]: the catalog key of its name and how many entries.
    Window(&'static str, usize),
}

/// A window or panel section whose typed text waits outside the model.
struct Window {
    title: &'static str,
    count: fn(&EditorApp) -> usize,
    /// Stores the text; false when it was refused: the window is shown with the reason.
    save: fn(&mut EditorApp) -> bool,
    discard: fn(&mut EditorApp),
}

/// The one list of typed text: a new window with fields adds its line here.
static WINDOWS: [Window; 9] = [
    Window {
        title: "issues.issues.title",
        count: crate::issues_ui::draft_count,
        save: crate::issues_ui::save_drafts,
        discard: |_| crate::issues_ui::discard_drafts(),
    },
    Window {
        title: "links.coord.title",
        count: |a| crate::links_ui::coord::window::draft_count(&a.links.coord),
        save: |a| crate::links_ui::coord::window::save_drafts(&mut a.ed, &mut a.links.coord),
        discard: |a| crate::links_ui::coord::window::discard_drafts(&mut a.links.coord),
    },
    Window {
        title: "dlg.level.title",
        count: |a| usize::from(a.level_edit.as_ref().is_some_and(|l| l.typed)),
        save: EditorApp::save_level_edit,
        discard: |a| a.level_edit = None,
    },
    Window {
        title: "phui.title",
        count: |a| crate::phase_ui::draft_count(&a.ed.model),
        save: |a| crate::phase_ui::save_drafts(&mut a.ed),
        discard: |_| crate::phase_ui::discard_drafts(),
    },
    Window {
        title: "struct_loads.title",
        count: |a| crate::loads_ui::draft_count(&a.ed),
        save: |a| crate::loads_ui::save_drafts(&mut a.ed, &a.sh.cat),
        discard: |_| crate::loads_ui::discard_drafts(),
    },
    Window {
        title: "rebar.title",
        count: |_| crate::rebar_ui::draft_count(),
        save: crate::rebar_ui::save_drafts,
        discard: |_| crate::rebar_ui::discard_drafts(),
    },
    Window {
        title: "scope.window",
        count: |a| crate::scope_ui::draft_count(&a.ed.model),
        save: |a| crate::scope_ui::save_drafts(&mut a.ed),
        discard: |_| crate::scope_ui::discard_drafts(),
    },
    Window {
        title: "gridset.title",
        count: |_| crate::grid_set_ui::draft_count(),
        save: |a| crate::grid_set_ui::save_drafts(&mut a.ed),
        discard: |_| crate::grid_set_ui::discard_drafts(),
    },
    Window {
        title: "find_replace.title",
        count: |_| crate::find_replace::draft_count(),
        save: |_| crate::find_replace::save_drafts(),
        discard: |_| crate::find_replace::discard_drafts(),
    },
];

/// Typed text put aside when another element, row or test is shown, by what it was typed for.
pub(crate) struct Held<K, T>(Vec<(K, T)>);

impl<K, T> Default for Held<K, T> {
    fn default() -> Self {
        Held(vec![])
    }
}

impl<K: PartialEq, T> Held<K, T> {
    pub fn put(&mut self, k: K, t: T) {
        self.0.push((k, t));
    }

    /// The text left last for `k`.
    pub fn take(&mut self, k: &K) -> Option<T> {
        let at = self.0.iter().rposition(|x| x.0 == *k)?;
        Some(self.0.remove(at).1)
    }

    pub fn pop(&mut self) -> Option<(K, T)> {
        self.0.pop()
    }

    pub fn iter(&self) -> impl Iterator<Item = &(K, T)> {
        self.0.iter()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Every draft: families in tab order, the library entry, the line styles, then the view
/// graphics, material, type, parameter and project information windows.
pub fn list(m: &Model, ru: bool) -> Vec<Draft> {
    let info = crate::data_ui::info_draft(m);
    collect(ru, crate::shell::panels::browser::drafts(m), info)
}

/// `list` with the model-reading checks given (type, parameters, project information); the
/// rest is memory.
fn collect(ru: bool, (ty, params): (Option<String>, Option<String>), info: bool) -> Vec<Draft> {
    let mut v: Vec<Draft> = crate::family_editor::draft_names()
        .into_iter()
        .map(Draft::Family)
        .collect();
    v.extend(crate::family_inplace::draft_name().map(Draft::Family));
    let (line, styles) = crate::range_ui::drafts(ru);
    v.extend(line.map(Draft::Line));
    if styles {
        v.push(Draft::Styles);
    }
    let (range, pens) = crate::range_ui::drafts_plan();
    if range {
        v.push(Draft::ViewRange);
    }
    if pens {
        v.push(Draft::Pens);
    }
    v.extend(crate::view_gfx_ui::template_win::draft_name().map(Draft::Template));
    let (view, filter, objects) = crate::view_gfx_ui::vv_win::drafts(ru);
    v.extend(view.map(Draft::View));
    v.extend(filter.map(Draft::Filter));
    if objects {
        v.push(Draft::ObjectStyles);
    }
    v.extend(crate::view_gfx_ui::materials_win::draft_name().map(Draft::Material));
    v.extend(ty.map(Draft::Type));
    v.extend(params.map(Draft::Params));
    if info {
        v.push(Draft::ProjectInfo);
    }
    v.extend(crate::modify_tools::tag_types_ui::draft_name().map(Draft::Type));
    v.extend(crate::params_ui::draft_name().map(Draft::ProjectParam));
    let sched = crate::schedule::multi_ui::draft_count();
    if sched > 0 {
        v.push(Draft::Schedules(sched));
    }
    let circuits = crate::circuit_edit::draft_count();
    if circuits > 0 {
        v.push(Draft::Circuits(circuits));
    }
    v
}

/// How many drafts; asked every frame (title, close checks), so the model-reading part is
/// remembered per `Editor::cache_key` and draft value.
pub fn count(ed: &Editor) -> usize {
    let (ty, params) = crate::shell::panels::browser::drafts_at(ed);
    let info = crate::data_ui::info_draft_at(&ed.model, ed.cache_key());
    collect(false, (ty, params), info).len()
}

fn windows(a: &EditorApp) -> impl Iterator<Item = Draft> + '_ {
    WINDOWS.iter().map(move |w| Draft::Window(w.title, (w.count)(a))).filter(|d| !matches!(d, Draft::Window(_, 0)))
}

/// [`count`] with the typed text of [`WINDOWS`].
pub fn count_all(a: &EditorApp) -> usize {
    count(&a.ed) + windows(a).count()
}

/// [`labels`] with the typed text of [`WINDOWS`].
pub fn labels_all(a: &EditorApp) -> Vec<String> {
    let c = &a.sh.cat;
    let mut v = labels(c, &a.ed.model);
    v.extend(windows(a).map(|d| label(c, &d)));
    v
}

/// The typed text of [`WINDOWS`] goes: discarded, or it belonged to the model just closed.
pub fn discard_windows(a: &mut EditorApp) {
    for w in &WINDOWS {
        (w.discard)(a);
    }
}

pub fn label(c: &Catalog, d: &Draft) -> String {
    let named = |k: &str, n: &str| c.tf(k, &[("name", n)]);
    match d {
        Draft::Family(n) => named("drafts.draft.family", n),
        Draft::Line(n) => named("drafts.draft.line", n),
        Draft::Styles => c.t("drafts.draft.styles"),
        Draft::ViewRange => c.t("draw_quality.tab.range"),
        Draft::Pens => c.t("draw_quality.tab.pens"),
        Draft::Template(n) => format!("{}: {n}", c.t("view_gfx.tpl.title")),
        Draft::View(n) => named("drafts.draft.view", n),
        Draft::Filter(n) if n.is_empty() => c.t("drafts.draft.filter_new"),
        Draft::Filter(n) => named("drafts.draft.filter", n),
        Draft::ObjectStyles => c.t("drafts.draft.object_styles"),
        Draft::Material(n) => named("drafts.draft.material", &material_name(c, n)),
        Draft::Type(n) => named("drafts.draft.type", n),
        Draft::Params(n) => named("drafts.draft.params", n),
        Draft::ProjectInfo => c.t("drafts.draft.info"),
        Draft::ProjectParam(n) if n.is_empty() => c.t("sketch_edit.p_project_parameters"),
        Draft::ProjectParam(n) => format!("{}: {n}", c.t("sketch_edit.p_project_parameters")),
        Draft::Schedules(n) => c.tf("schm.ui.draft_item", &[("n", &n.to_string())]),
        Draft::Circuits(n) => format!("{}: {n}", c.t("ce.title")),
        Draft::Window(k, n) => format!("{}: {n}", c.t(k)),
    }
}

/// A built-in material shows its catalog name, an own one its name as typed.
fn material_name(c: &Catalog, n: &str) -> String {
    let key = format!("mat.{n}");
    let s = c.t(&key);
    if s == key {
        n.to_owned()
    } else {
        s
    }
}

/// The drafts as lines of the question, in the catalog's language.
pub fn labels(c: &Catalog, m: &Model) -> Vec<String> {
    list(m, c.lang == Lang::Ru).iter().map(|d| label(c, d)).collect()
}

/// Discard: every draft goes, as Discard in its own window would drop it; [`discard_windows`]
/// does the same for typed text.
pub fn discard_all() {
    crate::family_editor::discard_drafts();
    crate::range_ui::discard_drafts();
    crate::view_gfx_ui::vv_win::discard_drafts();
    crate::view_gfx_ui::materials_win::discard_drafts();
    crate::view_gfx_ui::template_win::discard_drafts();
    crate::shell::panels::browser::discard_drafts();
    crate::data_ui::discard_drafts();
    crate::schedule::multi_ui::discard_drafts();
    crate::modify_tools::tag_types_ui::discard_drafts();
    crate::params_ui::discard_drafts();
    crate::circuit_edit::discard_drafts();
}

/// After Save all wrote the project (or had nothing to write): drops what cannot be stored.
pub fn saved() {
    crate::family_editor::drop_sketches();
}

/// Save: every draft goes into the model first, so the project save writes it. False when one
/// was refused; that editor is shown and the rest stay drafts. Sketches stay until `saved`.
pub fn save_all(a: &mut EditorApp) -> bool {
    // first: it may have to ask, and then nothing else was applied yet
    if !crate::family_inplace::save_draft(a) {
        return false;
    }
    let (ed, cat) = (&mut a.ed, &a.sh.cat);
    crate::family_editor::save_drafts(ed, cat)
        && crate::range_ui::save_drafts(ed)
        && crate::view_gfx_ui::vv_win::save_drafts(ed)
        && crate::view_gfx_ui::materials_win::save_drafts(ed)
        && crate::view_gfx_ui::template_win::save_drafts(ed)
        && crate::shell::panels::browser::save_drafts(ed, cat)
        && crate::data_ui::save_drafts(ed)
        && crate::schedule::multi_ui::save_drafts(ed)
        && crate::modify_tools::tag_types_ui::save_drafts(ed)
        && crate::params_ui::save_drafts(ed, cat.lang == Lang::Ru)
        && crate::circuit_edit::save_drafts(a)
        && WINDOWS.iter().all(|w| (w.save)(a))
}
