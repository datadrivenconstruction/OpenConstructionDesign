// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Schedules ("model + table" interface): rows per category from model quantities,
//! sorting, filtering, totals, TSV and .xlsx; cell edits go through editor commands (Ctrl+Z).

pub mod cats;
pub mod extra;
pub mod formula;
pub mod group;
pub mod linked;
pub mod multi;
pub mod multi_ui;
pub mod paint;
pub mod recipes;
pub mod room_cols;
pub mod rules;
pub mod rules_ui;
pub mod ui;
pub mod views;
pub mod xlsx_in;

use crate::editor::cw::{panel_kind_parse, panel_label_in, PANEL_KINDS};
use crate::editor::{Editor, Sel};
use crate::opening_tool::Kind as OpKind;
use crate::expr_field::Scope as ExprScope;
use crate::units::{
    area_in_units, edit_length, fmt_fixed, fmt_num, fmt_num_en, parse_edit_length,
    parse_edit_length_lang, parse_typed_signed, precision, small_volume,
    small_volume_factor, ui_decimal_mark, volume_in_units, volume_places,
    DecimalMark, InputError, NumError, Units,
};
use crate::doc_lang::AsLang;
use ddc_ui::i18n::Lang;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cat {
    Walls,
    Doors,
    Windows,
    Curtains,
    Panels,
    Slabs,
    Rooms,
    Columns,
    Beams,
    Roofs,
    Ceilings,
    Stairs,
    Railings,
    MepRuns,
    Components,
    /// Rebar bending schedule (one row per mark).
    Rebar,
    Ramps,
    Meshes,
    Footings,
    StripFootings,
    Rafts,
    Braces,
    Trusses,
    BeamSystems,
    Solids,
    Masses,
    /// Terrain: one row per terrain body (it has no level; it appears on every level).
    Topography,
    Shafts,
    Zones,
    /// Datums have no level and no phases: one row per grid or reference plane of the model.
    Grids,
    RefPlanes,
    RoomSeps,
}

impl Cat {
    pub const ALL: [Cat; 32] = [
        Cat::Walls,
        Cat::Doors,
        Cat::Windows,
        Cat::Curtains,
        Cat::Panels,
        Cat::Slabs,
        Cat::Rooms,
        Cat::Columns,
        Cat::Beams,
        Cat::Roofs,
        Cat::Ceilings,
        Cat::Stairs,
        Cat::Railings,
        Cat::MepRuns,
        Cat::Components,
        Cat::Rebar,
        Cat::Ramps,
        Cat::Meshes,
        Cat::Footings,
        Cat::StripFootings,
        Cat::Rafts,
        Cat::Braces,
        Cat::Trusses,
        Cat::BeamSystems,
        Cat::Solids,
        Cat::Masses,
        Cat::Topography,
        Cat::Shafts,
        Cat::Zones,
        Cat::Grids,
        Cat::RefPlanes,
        Cat::RoomSeps,
    ];
    /// The tab is always shown (others only if the level has elements).
    pub fn basic(self) -> bool {
        self.index() < 7
    }
    /// The table lists the elements of one level; terrain, grids and reference planes have none.
    pub fn of_level(self) -> bool {
        !matches!(self, Cat::Topography | Cat::Grids | Cat::RefPlanes)
    }
    /// Model table of rows (phases, project parameters); panels have no row of their own.
    pub fn table(self) -> Option<&'static str> {
        Some(match self {
            Cat::Walls => "wall",
            Cat::Doors | Cat::Windows => "opening",
            Cat::Curtains => "curtain_wall",
            // a zone is a group of rooms: no phase or project parameter of its own
            Cat::Panels | Cat::Rebar | Cat::Zones | Cat::Grids | Cat::RefPlanes => return None,
            Cat::Slabs => "slab",
            Cat::Rooms => "room",
            Cat::Columns => "col",
            Cat::Beams => "beam",
            Cat::Roofs => "roof",
            Cat::Ceilings => "ceiling",
            Cat::Stairs => "stair",
            Cat::Railings => "railing",
            Cat::MepRuns => "mep_run",
            Cat::Components => "comp",
            Cat::Ramps => "ramp",
            Cat::Meshes => "mesh",
            Cat::Footings => "iso_footing",
            Cat::StripFootings => "strip_footing",
            Cat::Rafts => "raft",
            Cat::Braces => "brace",
            Cat::Trusses => "truss",
            Cat::BeamSystems => "beam_system",
            Cat::Solids => "solid",
            Cat::Masses => "mass",
            Cat::Topography => "toposolid",
            Cat::Shafts => "shaft",
            Cat::RoomSeps => "room_sep",
        })
    }
    /// Binding category of project parameters (`ddc_model::PARAM_CATEGORIES`).
    pub fn param_cat(self) -> Option<&'static str> {
        Some(match self {
            Cat::Doors => "door",
            Cat::Windows => "window",
            Cat::Panels | Cat::Meshes => return None,
            c => c.table()?,
        })
    }
    /// Key of the tab title and of the `sched.cat.*` label.
    fn key(self) -> &'static str {
        match self {
            Cat::Walls => "walls",
            Cat::Doors => "doors",
            Cat::Windows => "windows",
            Cat::Curtains => "curtains",
            Cat::Panels => "panels",
            Cat::Slabs => "slabs",
            Cat::Rooms => "rooms",
            Cat::Columns => "columns",
            Cat::Beams => "beams",
            Cat::Roofs => "roofs",
            Cat::Ceilings => "ceilings",
            Cat::Stairs => "stairs",
            Cat::Railings => "railings",
            Cat::MepRuns => "mep_runs",
            Cat::Components => "components",
            Cat::Rebar => "rebar",
            Cat::Ramps => "ramps",
            Cat::Meshes => "meshes",
            Cat::Footings => "footings",
            Cat::StripFootings => "strip_footings",
            Cat::Rafts => "rafts",
            Cat::Braces => "braces",
            Cat::Trusses => "trusses",
            Cat::BeamSystems => "beam_systems",
            Cat::Solids => "solids",
            Cat::Masses => "masses",
            Cat::Topography => "topography",
            Cat::Shafts => "shafts",
            Cat::Zones => "zones",
            Cat::Grids => "grids",
            Cat::RefPlanes => "ref_planes",
            Cat::RoomSeps => "room_seps",
        }
    }
    /// Tab title in the interface language.
    pub fn title(self) -> String {
        crate::tr(&format!("sched.cat.{}", self.key()), &[])
    }
    /// Tab title in the given language.
    pub fn title_in(self, lang: impl AsLang) -> String {
        tl(lang, &format!("sched.cat.{}", self.key()))
    }
    pub fn index(self) -> usize {
        Cat::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }
}

/// Unit labels are a handful of fixed texts: each is built once per language and kept.
fn unit_text(lang: Lang, key: &'static str) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(&'static str, Lang), &'static str>>> = OnceLock::new();
    let mut m = CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *m.entry((key, lang))
        .or_insert_with(|| Box::leak(tl(lang, key).into_boxed_str()))
}

/// Column quantity: sets display, header unit, total and XLSX format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Int,
    Len,
    Area,
    Vol,
    Pct,
    /// Mass in kg; the title carries the unit. Summed.
    Mass,
    /// Number without a length unit (project parameters, formulas); summed.
    Num,
}

impl Kind {
    pub fn numeric(self) -> bool {
        self != Kind::Text
    }
    /// Additive (lengths, areas, volumes, counts): summed in totals. A unitless number
    /// (price, coefficient) is not: a sum of coefficients is meaningless.
    pub fn summed(self) -> bool {
        matches!(
            self,
            Kind::Len | Kind::Area | Kind::Vol | Kind::Int | Kind::Mass
        )
    }
    /// Unit label in the language of the interface.
    pub fn unit(self, u: Units) -> &'static str {
        self.unit_in(u, crate::ui_lang())
    }
    pub fn unit_in(self, u: Units, lang: impl AsLang) -> &'static str {
        let l = lang.lang();
        match (self, u) {
            (Kind::Len, Units::Metric) => unit_text(l, "sch.unit.mm"),
            (Kind::Len, Units::Imperial) => unit_text(l, "sch.unit.ft"),
            (Kind::Area, Units::Metric) => unit_text(l, "sch.unit.m2"),
            (Kind::Area, Units::Imperial) => "ft²",
            (Kind::Vol, Units::Metric) => unit_text(l, "sch.unit.m3"),
            (Kind::Vol, Units::Imperial) => "ft³",
            (Kind::Pct, _) => "%",
            _ => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    No,
    Text,
    Num,
    /// A choice from `Col::choices`.
    Choice,
}

#[derive(Clone, Debug)]
pub struct Col {
    pub key: String,
    pub title: String,
    pub kind: Kind,
    pub edit: Edit,
    pub width: f32,
    pub choices: Vec<String>,
}

/// Catalog string in an explicit language (the table builders get `ru` from the caller).
pub fn tl(lang: impl AsLang, key: &str) -> String {
    use ddc_ui::i18n::Catalog;
    static CAT: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
    let c = CAT.get_or_init(|| Catalog::new(Lang::En));
    c.t_in(lang.lang(), key)
}

pub fn col(key: impl Into<String>, title: impl Into<String>, kind: Kind, edit: Edit) -> Col {
    let (key, title) = (key.into(), title.into());
    let width = match (kind, edit) {
        (Kind::Int, _) => 64.0f32,
        (Kind::Text, Edit::No) => 120.0,
        (Kind::Text, _) => 150.0,
        _ => 110.0,
    };
    // the header with its unit fits entirely
    let unit = if kind.unit(Units::Metric).is_empty() {
        0
    } else {
        4
    };
    let width = width.max(((title.chars().count() + unit) as f32 * 7.6 + 18.0).round());
    Col {
        key,
        title,
        kind,
        edit,
        width,
        choices: vec![],
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    T(String),
    N(f64),
}

#[derive(Clone, Debug)]
pub struct Row {
    /// Element in plan/3D; rooms are not selectable in the view: `None`.
    pub sel: Option<Sel>,
    pub id: i64,
    /// Cell index for curtain-wall panels.
    pub sub: u32,
    pub vals: Vec<Val>,
}

#[derive(Clone, Debug)]
pub struct Table {
    pub cat: Cat,
    pub cols: Vec<Col>,
    pub rows: Vec<Row>,
    /// Row phases (per `rows`); None if the category has no phases.
    pub row_phase: Vec<Option<ddc_model::ElemPhase>>,
    /// Model phases in order: (id, label).
    pub phases: Vec<(i64, String)>,
    /// Level of each row (by element id) in a table of chosen levels; empty: the editor's level.
    pub levels: std::collections::HashMap<i64, i64>,
    /// The scope in words for a title or note; empty for a table of the editor's level.
    pub scope: String,
    /// Cell colours by condition, set by the view that shows the table.
    pub format: Vec<paint::Rule>,
    /// Formula cells that counted an empty value as zero.
    pub gaps: formula::Gaps,
}

impl Table {
    /// Column `key` is here and holds numbers.
    pub fn numeric(&self, key: &str) -> bool {
        self.cols.iter().any(|c| c.key == key && c.kind.numeric())
    }
}

pub fn wall_length(w: &crate::editor::Wall) -> f64 {
    let c = (w.b - w.a).len();
    if w.bulge == 0.0 {
        return c;
    }
    let th = 4.0 * w.bulge.atan();
    c * th / (2.0 * (th / 2.0).sin())
}

fn n(v: f64) -> Val {
    Val::N(v)
}
/// Valid panel kinds in one language, comma separated.
fn panel_kind_list(ru: bool) -> String {
    PANEL_KINDS
        .iter()
        .map(|k| panel_label_in(*k, ru))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Status for an unknown panel kind typed in the schedule.
fn panel_kind_unknown_status(ru: bool, text: &str) -> String {
    crate::tr_lang(
        ru,
        "sch.edit.no_panel_kind",
        &[("text", text), ("kinds", &panel_kind_list(ru))],
    )
}

fn t(s: impl Into<String>) -> Val {
    Val::T(s.into())
}

/// The table a row of `cat` is an element of, for its membership in a design option.
fn option_table(cat: Cat) -> Option<&'static str> {
    match cat {
        Cat::Panels => Some("curtain_wall"),
        // their rows are sums over other elements
        Cat::Zones | Cat::Rebar => None,
        c => c.table(),
    }
}

/// Whether rows of `cat` may belong to an option that is not counted ([`ddc_model::Model::not_counted`]).
fn options_apply(ed: &Editor, cat: Cat) -> bool {
    let off = ed.model.not_counted().unwrap_or_default();
    option_table(cat).is_some_and(|t| off.contains_key(t))
}

/// Row count of a category without building the table (tab counters).
pub fn count(ed: &Editor, cat: Cat) -> usize {
    if options_apply(ed, cat) {
        return build_level(ed, cat, Lang::En, ed.level).rows.len();
    }
    match cat {
        Cat::Walls => ed.walls.len(),
        Cat::Doors => ed
            .openings
            .iter()
            .filter(|o| o.kind == OpKind::Door)
            .count(),
        Cat::Windows => ed
            .openings
            .iter()
            .filter(|o| o.kind == OpKind::Window)
            .count(),
        Cat::Curtains => ed.curtains.len(),
        Cat::Panels => ed
            .curtains
            .iter()
            .map(|c| c.layout.layout.cells.len() - c.layout.joined().1.len())
            .sum(),
        Cat::Slabs => ed.slabs.len(),
        Cat::Rooms => ed
            .model
            .sql()
            .query_row(
                "SELECT COUNT(*) FROM room WHERE level=?1",
                [ed.level],
                |r| r.get::<_, i64>(0),
            )
            .map_or(0, |c| c as usize),
        c => cats::count(ed, c),
    }
}

/// Category table from the editor's current level (SI units; display via `fmt`).
pub fn build(ed: &Editor, cat: Cat) -> Table {
    build_in(ed, cat, crate::start_lang())
}

/// Same, with shared columns (phases, parameters) in the UI language (`ru`).
pub fn build_in(ed: &Editor, cat: Cat, ru: impl AsLang) -> Table {
    build_level(ed, cat, ru.lang(), ed.level)
}

/// Which levels a schedule lists. A placed schedule keeps it in its key: `walls~all`,
/// `walls~1+3`; a key without it was placed before and shows what it showed then.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Building,
    Levels(Vec<i64>),
}

/// Before the levels in the key of a placed schedule.
pub const SCOPE_MARK: char = '~';

/// `walls~1+3` → ("walls", levels 1 and 3); a key without a scope, or with one that cannot be
/// read, has none.
pub fn split_scope(key: &str) -> (&str, Option<Scope>) {
    let Some((base, s)) = key.split_once(SCOPE_MARK) else {
        return (key, None);
    };
    if s == "all" {
        return (base, Some(Scope::Building));
    }
    let ids: Result<Vec<i64>, _> = s.split('+').map(str::parse).collect();
    (base, ids.ok().map(Scope::Levels))
}

/// The key that keeps `scope`; terrain and datums have no level and keep none.
pub fn scoped_key(cat: Cat, base: &str, scope: &Scope) -> String {
    if !cat.of_level() {
        return base.to_string();
    }
    format!("{base}{SCOPE_MARK}{}", scope.suffix())
}

/// What a placed key names: without its part of the rows, its total line and its levels.
pub fn bare_key(key: &str) -> &str {
    let key = key.split('@').next().unwrap_or(key);
    let key = key.strip_suffix(ddc_io::sheets::TOTAL_KEY).unwrap_or(key);
    match split_scope(key) {
        (base, Some(_)) => base,
        _ => key,
    }
}

impl Scope {
    /// What follows the mark in a placed key.
    pub(crate) fn suffix(&self) -> String {
        match self {
            Scope::Building => "all".into(),
            Scope::Levels(ids) => ids.iter().map(i64::to_string).collect::<Vec<_>>().join("+"),
        }
    }

    /// What a schedule placed without a scope lists: rooms, doors and windows the whole
    /// building, the other categories the level the editor stands on.
    pub fn unsaid(ed: &Editor, cat: Cat) -> Scope {
        match cat {
            Cat::Rooms | Cat::Doors | Cat::Windows => Scope::Building,
            _ => Scope::Levels(vec![ed.level]),
        }
    }

    /// The levels a placed key lists when it names none, the same in the app and in `ddc` whatever
    /// level is open: the level a project opens on; the building for components and where that
    /// level would leave a bare header.
    pub fn placed(ed: &Editor, cat: Cat) -> Scope {
        let said = Scope::unsaid(ed, cat);
        if said == Scope::Building || !cat.of_level() {
            return said;
        }
        ed.placed_scope(cat, |level| Scope::placed_on(ed, cat, level))
    }

    /// [`Scope::placed`] for a project that opens on `level`.
    fn placed_on(ed: &Editor, cat: Cat, level: i64) -> Scope {
        let table = match cat {
            Cat::Panels => Some("curtain_wall"),
            c => c.table(),
        };
        let listed = match (cat, table) {
            (Cat::Components, _) => false,
            (Cat::Rebar | Cat::Zones, _) => cats::count_on(ed, cat, level) > 0,
            _ if options_apply(ed, cat) => count_on(ed, cat, level) > 0,
            (_, Some(t)) => {
                let q = format!("SELECT EXISTS(SELECT 1 FROM {t} WHERE level=?1 AND {})", ddc_model::counted_rows(t));
                ed.model.sql().query_row(&q, [level], |r| r.get(0)).unwrap_or(false)
            }
            _ => false,
        };
        match listed {
            true => Scope::Levels(vec![level]),
            false => Scope::Building,
        }
    }

    /// The scope of level `names` as the model spells them; none: the whole building.
    pub fn named(ed: &Editor, names: &[String]) -> Result<Scope, String> {
        if names.is_empty() {
            return Ok(Scope::Building);
        }
        let all = ed.levels();
        let id = |n: &String| all.iter().find(|l| l.1.trim().eq_ignore_ascii_case(n.trim())).map(|l| l.0).ok_or_else(|| {
            let have: Vec<&str> = all.iter().map(|l| l.1.as_str()).collect();
            format!("no level {n}; levels: {}", have.join(", "))
        });
        names.iter().map(id).collect::<Result<Vec<_>, _>>().map(Scope::Levels)
    }

    /// Its levels that exist, lowest first.
    pub(crate) fn levels(&self, ed: &Editor) -> Vec<i64> {
        let mut all = ed.levels();
        all.sort_by(|a, b| a.2.total_cmp(&b.2));
        let listed = |id: &i64| match self {
            Scope::Building => true,
            Scope::Levels(ids) => ids.contains(id),
        };
        all.into_iter().map(|l| l.0).filter(listed).collect()
    }

    /// The scope as a reader sees it: «whole building» or the names of the levels.
    pub fn words(&self, ed: &Editor, lang: Lang) -> String {
        if *self == Scope::Building {
            return tl(lang, "shv.scope_all");
        }
        let all = ed.levels();
        let names: Vec<String> = self.levels(ed).iter().filter_map(|id| all.iter().find(|l| l.0 == *id)).map(|l| l.1.clone()).collect();
        match names.is_empty() {
            true => "\u{2014}".into(),
            false => names.join(", "),
        }
    }
}

/// The table a sheet set carries without being told a scope.
pub fn build_building(ed: &Editor, cat: Cat) -> Table {
    build_building_in(ed, cat, crate::doc_lang::doc_lang(&ed.model))
}

/// Same, the titles and words in `lang`.
pub fn build_building_in(ed: &Editor, cat: Cat, lang: Lang) -> Table {
    build_scope(ed, cat, lang, &Scope::unsaid(ed, cat))
}

/// The category's table of the levels of `scope`, lowest first.
pub fn build_scope(ed: &Editor, cat: Cat, lang: Lang, scope: &Scope) -> Table {
    build_scope_until(ed, cat, lang, scope, &|| false)
}

/// [`build_scope`] that gives up between levels once `stop` says so: the table is then partial.
pub(crate) fn build_scope_until(ed: &Editor, cat: Cat, lang: Lang, scope: &Scope, stop: &dyn Fn() -> bool) -> Table {
    if !cat.of_level() {
        return build_level(ed, cat, lang, ed.level);
    }
    let mut all: Option<Table> = None;
    let mut seen = std::collections::HashSet::new();
    let mut levels = std::collections::HashMap::new();
    let every = matches!(cat, Cat::Walls | Cat::Doors | Cat::Windows).then(|| ed.openings_all().unwrap_or_default());
    for level in scope.levels(ed) {
        if stop() {
            break;
        }
        let t = build_level_with(ed, cat, lang, level, every.as_deref());
        let fresh: Vec<bool> = t.rows.iter().map(|r| seen.insert((r.id, r.sub))).collect();
        for (r, _) in t.rows.iter().zip(&fresh).filter(|(_, f)| **f) {
            levels.entry(r.id).or_insert(level);
        }
        match all.as_mut() {
            Some(a) => join_level(a, t, &fresh),
            None => all = Some(t),
        }
    }
    let mut t = all.unwrap_or_else(|| {
        let mut t = build_level(ed, cat, lang, ed.level);
        t.rows.clear();
        t.row_phase.clear();
        t
    });
    t.levels = levels;
    t.scope = format!("{}: {}", tl(lang, "shv.scope"), scope.words(ed, lang));
    t
}

/// Rows the category has on `level`, without building their table where the model can tell.
fn count_on(ed: &Editor, cat: Cat, level: i64) -> usize {
    if level == ed.level {
        return count(ed, cat);
    }
    if options_apply(ed, cat) {
        return build_level(ed, cat, Lang::En, level).rows.len();
    }
    let sql = match cat {
        Cat::Walls => "SELECT COUNT(*) FROM wall WHERE level=?1",
        Cat::Doors => "SELECT COUNT(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE o.kind='door' AND w.level=?1",
        Cat::Windows => "SELECT COUNT(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE o.kind='window' AND w.level=?1",
        Cat::Slabs => "SELECT COUNT(*) FROM slab WHERE level=?1",
        Cat::Rooms => "SELECT COUNT(*) FROM room WHERE level=?1",
        Cat::Curtains | Cat::Panels => return build_level(ed, cat, Lang::En, level).rows.len(),
        c => return cats::count_on(ed, c, level),
    };
    ed.model.sql().query_row(sql, [level], |r| r.get::<_, i64>(0)).map_or(0, |c| c as usize)
}

/// Rows the category has on the levels of `scope`.
pub fn count_scope(ed: &Editor, cat: Cat, scope: &Scope) -> usize {
    if !cat.of_level() {
        return count(ed, cat);
    }
    // a zone over two levels is one row, as in the table
    if cat == Cat::Zones {
        return build_scope(ed, cat, Lang::En, scope).rows.len();
    }
    scope.levels(ed).into_iter().map(|l| count_on(ed, cat, l)).sum()
}

/// The category's table of every level, once per language: a file lists the whole building,
/// not the level the editor happens to stand on.
pub fn build_all_levels<const N: usize>(ed: &mut Editor, cat: Cat, langs: [Lang; N]) -> [Table; N] {
    langs.map(|l| build_scope(ed, cat, l, &Scope::Building))
}

/// The `fresh` rows of `t` under those of `a`, value by value under the same column.
fn join_level(a: &mut Table, t: Table, fresh: &[bool]) {
    for c in &t.cols {
        if !a.cols.iter().any(|x| x.key == c.key) {
            a.cols.push(c.clone());
            a.rows.iter_mut().for_each(|r| r.vals.push(Val::T(String::new())));
        }
    }
    let from: Vec<Option<usize>> = a.cols.iter().map(|c| t.cols.iter().position(|x| x.key == c.key)).collect();
    let phases = t.row_phase;
    for (i, mut r) in t.rows.into_iter().enumerate().filter(|(i, _)| fresh[*i]) {
        r.vals = from.iter().map(|j| j.and_then(|j| r.vals.get(j).cloned()).unwrap_or(Val::T(String::new()))).collect();
        a.row_phase.push(phases.get(i).copied().flatten());
        a.rows.push(r);
    }
}

#[cfg(test)]
thread_local!(static VISITS: std::cell::Cell<u64> = Default::default());

/// Counts every type and opening the walls rows look at: the test bounds the work, not the time.
fn visit<T>(item: T) -> T {
    #[cfg(test)]
    VISITS.with(|v| v.set(v.get() + 1));
    item
}

/// The columns of the categories whose rows do not depend on the language (only titles do).
fn base_cols(cat: Cat, lang: Lang) -> Option<Vec<Col>> {
    use Edit as E;
    use Kind as K;
    Some(match cat {
        Cat::Walls => vec![
            col("id", tl(lang, "sched.col.id"), K::Int, E::No),
            col("type", tl(lang, "sched.col.type"), K::Text, E::Choice),
            col("len", tl(lang, "sched.col.length"), K::Len, E::Num),
            col("h", tl(lang, "sched.col.height"), K::Len, E::Num),
            col("th", tl(lang, "sched.col.thickness"), K::Len, E::No),
            col("plan", tl(lang, "sched.col.plan_area"), K::Area, E::No),
            col("side", tl(lang, "sched.col.side_area"), K::Area, E::No),
            col("vol", tl(lang, "sched.col.volume"), K::Vol, E::No),
            col("kg", tl(lang, "sched.col.weight"), K::Mass, E::No),
            col("ops", tl(lang, "sched.col.openings"), K::Int, E::No),
            col("net", tl(lang, "dset.area.col.net"), K::Area, E::No),
        ],
        Cat::Doors | Cat::Windows => vec![
            col("id", tl(lang, "sched.col.id"), K::Int, E::No),
            col("mark", tl(lang, "sched.col.mark"), K::Text, E::No),
            col("wall", tl(lang, "sched.col.wall"), K::Int, E::No),
            col("w", tl(lang, "sched.col.width"), K::Len, E::Num),
            col("h", tl(lang, "sched.col.height"), K::Len, E::Num),
            col("sill", tl(lang, "sched.col.sill"), K::Len, E::Num),
            col("area", tl(lang, "sched.col.opening_area"), K::Area, E::No),
            col("along", tl(lang, "sched.col.along"), K::Len, E::No),
        ],
        Cat::Slabs => vec![
            col("id", tl(lang, "sched.col.id"), K::Int, E::No),
            col("th", tl(lang, "sched.col.thickness"), K::Len, E::No),
            col("top", tl(lang, "sched.col.top_offset"), K::Len, E::No),
            col("slope", tl(lang, "sched.col.slope"), K::Pct, E::Num),
            col("area", tl(lang, "sched.col.plan_area"), K::Area, E::No),
            col("surf", tl(lang, "sched.col.surface"), K::Area, E::No),
            col("vol", tl(lang, "sched.col.volume"), K::Vol, E::No),
        ],
        Cat::Rooms => vec![
            col("id", tl(lang, "sched.col.id"), K::Int, E::No),
            col("number", tl(lang, "sched.col.number"), K::Text, E::Text),
            col("name", tl(lang, "sched.col.name"), K::Text, E::Text),
            col("h", tl(lang, "sched.col.height"), K::Len, E::Num),
            col("area", tl(lang, "sched.col.net_area"), K::Area, E::No),
            col("per", tl(lang, "sched.col.perimeter"), K::Len, E::No),
            col("vol", tl(lang, "sched.col.volume"), K::Vol, E::No),
            col("use", tl(lang, "sched.col.use"), K::Text, E::No),
        ],
        _ => return None,
    })
}

/// The English and the Russian table (the AI tools match column words in both), built once:
/// where only the titles differ the Russian one is the English rows with Russian headers;
/// phases, parameters and the other categories carry language in their cells and build twice.
pub fn build_pair(ed: &Editor, cat: Cat, scope: &Scope) -> (Table, Table) {
    let en = build_scope(ed, cat, Lang::En, scope);
    if let Some(base) = base_cols(cat, Lang::Ru) {
        if en.phases.is_empty() && en.cols.len() == base.len() {
            let mut ru = en.clone();
            for (c, mut b) in ru.cols.iter_mut().zip(base) {
                b.choices = std::mem::take(&mut c.choices);
                *c = b;
            }
            return (en, ru);
        }
    }
    let ru = build_scope(ed, cat, Lang::Ru, scope);
    (en, ru)
}

pub(crate) fn build_level(ed: &Editor, cat: Cat, lang: Lang, level: i64) -> Table {
    build_level_with(ed, cat, lang, level, None)
}

/// [`build_level`] with every opening of the model already read, for a walk over many levels.
fn build_level_with(ed: &Editor, cat: Cat, lang: Lang, level: i64, every: Option<&[crate::opening_tool::Placed]>) -> Table {
    // the editor keeps the elements of its own level loaded; another level is read for the table
    let here = level == ed.level;
    let far_walls = (!here && matches!(cat, Cat::Walls | Cat::Doors | Cat::Windows)).then(|| ed.walls_on(level).unwrap_or_default());
    let walls = far_walls.as_deref().unwrap_or(&ed.walls);
    let far_openings = far_walls.as_ref().map(|far| {
        let on: std::collections::HashSet<i64> = far.iter().map(|w| w.id).collect();
        match every {
            Some(all) => all.iter().filter(|o| on.contains(&o.wall)).cloned().collect(),
            None => {
                let mut all = ed.openings_all().unwrap_or_default();
                all.retain(|o| on.contains(&o.wall));
                all
            }
        }
    });
    let openings = far_openings.as_deref().unwrap_or(&ed.openings);
    let other = (!here && matches!(cat, Cat::Curtains | Cat::Panels | Cat::Slabs)).then(|| crate::editor::cw::load(&ed.model, level));
    let curtains = other.as_ref().map_or(ed.curtains.as_slice(), |l| l.curtains.as_slice());
    let slabs = other.as_ref().map_or(ed.slabs.as_slice(), |l| l.slabs.as_slice());
    use Edit as E;
    use Kind as K;
    let off = ed.model.not_counted().unwrap_or_default();
    let mut cols;
    let mut rows = vec![];
    match cat {
        Cat::Walls => {
            cols = base_cols(cat, lang).expect("walls have base columns");
            cols[1].choices = ed.types.iter().map(|t| t.name.clone()).collect();
            let mass = ed.wall_masses();
            // the side face less its openings: the area a finish or a paint is bought by
            let faces = ed.model.wall_face_areas().unwrap_or_default();
            // host id / type id lookups once, not a scan of all openings and types per wall
            let mut by_type = std::collections::HashMap::with_capacity(ed.types.len());
            for ty in ed.types.iter().map(visit) {
                by_type.entry(ty.id).or_insert(ty); // the first of equal ids, as `find` took it
            }
            let mut ops_of: std::collections::HashMap<i64, usize> = std::collections::HashMap::new();
            for o in openings.iter().map(visit).filter(|o| !ddc_model::left_out(&off, "opening", o.id)) {
                *ops_of.entry(o.wall).or_insert(0) += 1;
            }
            for w in walls.iter() {
                let ty = by_type.get(&w.wall_type).copied();
                let len = wall_length(w);
                let ops = ops_of.get(&w.id).copied().unwrap_or(0);
                let flat = ddc_model::WallFace { gross: len * w.height, net: len * w.height, top: w.height, ..Default::default() };
                let face = faces.get(&w.id).copied().unwrap_or(flat);
                rows.push(Row {
                    sel: Some(Sel::Wall(w.id)),
                    id: w.id,
                    sub: 0,
                    vals: vec![
                        n(w.id as f64),
                        t(ty.map_or("—".into(), |t| t.name.clone())),
                        n(len),
                        n(face.top),
                        n(ty.map_or(0.0, |t| t.thickness())),
                        n(w.plan_area),
                        n(face.gross),
                        n(w.volume),
                        mass.get(&w.id).map_or(t(String::new()), |m| n(m.kg)),
                        n(ops as f64),
                        n(face.net),
                    ],
                });
            }
        }
        Cat::Doors | Cat::Windows => {
            cols = base_cols(cat, lang).expect("openings have base columns");
            let door = cat == Cat::Doors;
            // the number as the tag and the drawing set show it ("" when none), read once
            let marks = ed.model.opening_marks().unwrap_or_default();
            let shaped = ed.model.shaped_opening_areas().unwrap_or_default();
            for o in openings
                .iter()
                .filter(|o| o.kind == if door { OpKind::Door } else { OpKind::Window })
            {
                rows.push(Row {
                    sel: Some(Sel::Opening(o.id)),
                    id: o.id,
                    sub: 0,
                    vals: vec![
                        n(o.id as f64),
                        t(marks.get(&o.id).cloned().unwrap_or_default()),
                        n(o.wall as f64),
                        n(o.width),
                        n(o.height),
                        n(o.sill),
                        n(shaped.get(&o.id).copied().unwrap_or(o.width * o.height)),
                        n(o.along),
                    ],
                });
            }
        }
        Cat::Curtains => {
            cols = vec![
                col("id", tl(lang, "sched.col.id"), K::Int, E::No),
                col("name", tl(lang, "sched.col.name"), K::Text, E::Text),
                col("len", tl(lang, "sched.col.length"), K::Len, E::No),
                col("h", tl(lang, "sched.col.height"), K::Len, E::Num),
                col("cells", tl(lang, "sched.col.cells"), K::Int, E::No),
                col("doors", tl(lang, "sched.col.doors"), K::Int, E::No),
                col("windows", tl(lang, "sched.col.windows"), K::Int, E::No),
                col("glass", tl(lang, "sched.col.glass_area"), K::Area, E::No),
                col("panel", tl(lang, "sched.col.panel_area"), K::Area, E::No),
                col("gross", tl(lang, "sched.col.gross_area"), K::Area, E::No),
                col("mull", tl(lang, "sched.col.mullion_len"), K::Len, E::No),
            ];
            for c in curtains {
                let q = &c.qty;
                rows.push(Row {
                    sel: Some(Sel::Curtain(c.id)),
                    id: c.id,
                    sub: 0,
                    vals: vec![
                        n(c.id as f64),
                        t(c.spec().name.clone()),
                        n(c.length()),
                        n(c.spec().height),
                        n(q.cells as f64),
                        n(q.doors as f64),
                        n(q.windows as f64),
                        n(q.glass_area),
                        n(q.panel_area),
                        n(q.gross_area),
                        n(q.mullion_length),
                    ],
                });
            }
        }
        Cat::Panels => {
            cols = vec![
                col("cw", tl(lang, "sched.col.curtain"), K::Int, E::No),
                col("cell", tl(lang, "sched.col.cell"), K::Text, E::No),
                col("kind", tl(lang, "sched.col.panel_kind"), K::Text, E::Choice),
                col("name", tl(lang, "sched.col.panel_type"), K::Text, E::Text),
                col("w", tl(lang, "sched.col.width"), K::Len, E::No),
                col("h", tl(lang, "sched.col.height"), K::Len, E::No),
                col("area", tl(lang, "sched.col.area"), K::Area, E::No),
            ];
            cols[2].choices = PANEL_KINDS.iter().map(|k| panel_label_in(*k, lang)).collect();
            for c in curtains {
                let (whole, taken) = c.layout.joined();
                for (k, cell) in c.layout.layout.cells.iter().enumerate() {
                    if taken.contains(&k) {
                        continue;
                    }
                    let cell = whole.get(&k).unwrap_or(cell);
                    let p = c.layout.panels.get(k).cloned().unwrap_or_default();
                    rows.push(Row {
                        sel: Some(Sel::Panel(c.id, k as u32)),
                        id: c.id,
                        sub: k as u32,
                        vals: vec![
                            n(c.id as f64),
                            t(format!("{}×{}", cell.i + 1, cell.j + 1)),
                            t(panel_label_in(p.kind, lang)),
                            t(p.name),
                            n(cell.width),
                            n(cell.height),
                            n(cell.net_area),
                        ],
                    });
                }
            }
        }
        Cat::Slabs => {
            cols = base_cols(cat, lang).expect("slabs have base columns");
            for s in slabs {
                rows.push(Row {
                    sel: Some(Sel::Slab(s.id)),
                    id: s.id,
                    sub: 0,
                    vals: vec![
                        n(s.id as f64),
                        n(s.thickness),
                        n(s.top),
                        n(s.slope_percent()),
                        n(s.area),
                        n(s.surface_area()),
                        n(s.volume),
                    ],
                });
            }
        }
        Cat::Rooms => {
            cols = base_cols(cat, lang).expect("rooms have base columns");
            let db = ed.model.sql();
            let got = db
                .prepare(
                    "SELECT r.id, r.number, r.name, r.height, q.area, q.perimeter, q.volume, \
                     COALESCE((SELECT p.value FROM prop p WHERE p.kind='room' AND p.ref=r.id AND p.key='RoomKind'), '') \
                     FROM room r LEFT JOIN room_qty q ON q.room=r.id \
                     WHERE r.level=?1 \
                     ORDER BY (SELECT elevation FROM level l WHERE l.id=r.level), r.id",
                )
                .and_then(|mut st| {
                    st.query_map(rusqlite::params![level], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, f64>(3)?,
                            r.get::<_, Option<f64>>(4)?,
                            r.get::<_, Option<f64>>(5)?,
                            r.get::<_, Option<f64>>(6)?,
                            r.get::<_, String>(7).unwrap_or_default(),
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()
                });
            for (id, num, name, h, a, p, v, kind) in got.unwrap_or_default() {
                rows.push(Row {
                    sel: Some(Sel::Room(id)),
                    id,
                    sub: 0,
                    vals: vec![
                        n(id as f64),
                        t(num),
                        t(name),
                        n(h),
                        match a.filter(|a| *a > 1e-9) {
                            Some(a) => n(a),
                            None => t(tl(lang, "room.not_enclosed")),
                        },
                        n(p.unwrap_or(0.0)),
                        n(v.unwrap_or(0.0)),
                        t(kind),
                    ],
                });
            }
        }
        c => (cols, rows) = cats::build(ed, c, lang, level),
    }
    if let Some(table) = option_table(cat) {
        rows.retain(|r: &Row| !ddc_model::left_out(&off, table, r.id));
    }
    let mut tb = Table {
        cat,
        cols,
        rows,
        row_phase: vec![], levels: Default::default(), scope: Default::default(),
        phases: vec![],
        format: vec![],
        gaps: Default::default(),
    };
    extra::extend(ed, &mut tb, lang);
    room_cols::extend(ed, &mut tb, lang, level);
    tb
}

/// Cell text as in the other panels (digit grouping, decimal comma).
pub fn fmt(v: &Val, k: Kind, u: Units) -> String {
    match v {
        Val::T(s) => s.clone(),
        Val::N(x) if x.is_nan() => "#".into(),
        Val::N(x) => match k {
            Kind::Text => fmt_num(*x, 2),
            Kind::Int => fmt_fixed(*x, 0),
            Kind::Len => edit_length(*x, u),
            Kind::Area if u == Units::Imperial => fmt_num_en(area_in_units(*x, u), precision().0),
            // one that the column's decimals would show as zero carries its own unit
            Kind::Vol if small_volume(*x, u, precision().1, crate::ui_lang()).is_some() => {
                crate::units::fmt_volume_auto(*x, u, precision().1, crate::ui_lang())
            }
            Kind::Vol if u == Units::Imperial => fmt_num_en(volume_in_units(*x, u), precision().1),
            Kind::Area => fmt_num(*x, precision().0),
            Kind::Vol => fmt_num(*x, precision().1),
            Kind::Pct | Kind::Mass => fmt_num(*x, 1),
            Kind::Num => fmt_num(*x, 2),
        },
    }
}

/// Number for XLSX/TSV in header units: mm or feet, m², m³, %.
pub fn export_num(x: f64, k: Kind, u: Units) -> f64 {
    match (k, u) {
        (Kind::Len, Units::Metric) => (x * 1000.0 * 1e6).round() / 1e6,
        (Kind::Len, Units::Imperial) => x / 0.3048,
        (Kind::Area, _) => area_in_units(x, u),
        (Kind::Vol, _) => volume_in_units(x, u),
        _ => x,
    }
}

/// The number a cell shows, in header units, and the step between two such numbers: rounded as
/// [`fmt`] writes it, so a filter compares with what is on screen.
fn shown_num(x: f64, k: Kind, u: Units) -> (f64, f64) {
    let exact = export_num(x, k, u);
    // num-lint: reads back what format! has just written
    let round = |v: f64, d: usize| format!("{v:.d$}").parse::<f64>().unwrap_or(v);
    let to = |d: usize| (round(exact, d), 0.1f64.powi(d as i32));
    match k {
        Kind::Int => to(0),
        Kind::Text | Kind::Num => to(2),
        Kind::Pct | Kind::Mass => to(1),
        Kind::Area => to(precision().0),
        Kind::Vol => match small_volume(x, u, precision().1, crate::ui_lang()) {
            Some((v, d, _)) => {
                let f = exact / v;
                (round(v, d) * f, 0.1f64.powi(d as i32) * f.abs())
            }
            None => to(precision().1),
        },
        Kind::Len if u == Units::Imperial => {
            let den = crate::units::frac_denominator() as f64;
            ((x / crate::units::INCH * den).round() / (12.0 * den), 1.0 / (12.0 * den))
        }
        Kind::Len => to(3),
    }
}

pub fn header(c: &Col, u: Units) -> String {
    header_in(c, u, crate::ui_lang())
}

/// Same, the unit in `lang` (a schedule placed on a sheet: the document language).
pub fn header_in(c: &Col, u: Units, lang: Lang) -> String {
    match c.kind.unit_in(u, lang) {
        "" => c.title.to_string(),
        un => format!("{}, {un}", c.title),
    }
}

/// Book text cell compared with an exported number: any comma counts as a decimal mark.
/// Typed cells and filters read numbers through [`typed_num`] instead.
fn num_key(s: &str) -> Option<f64> {
    let t: String = s
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}'))
        .map(|c| if c == ',' { '.' } else { c })
        .collect();
    t.parse().ok().filter(|v: &f64| v.is_finite())
}

/// A number typed in a cell or a filter, in the locale of `mark` (`1,234.5` / `1 234,5`);
/// ambiguous text (`1,5` in English) is refused as in every other numeric field.
fn typed_num(s: &str, mark: DecimalMark) -> Result<f64, NumError> {
    crate::units::parse_locale_number(s, mark)
}

/// Typed text of a numeric cell to its value; `Err(true)`: refused for an ambiguous comma.
fn cell_num(text: &str, k: Kind, u: Units, mark: DecimalMark) -> Result<f64, bool> {
    let v = match k {
        Kind::Len => parse_edit_length_lang(text, u, &ExprScope::none(), mark)
            .map_err(|e| matches!(e, InputError::CommaDecimal)),
        _ => crate::units::parse_field_number(text.trim().trim_end_matches('%'), mark)
            .map_err(|e| e == NumError::CommaDecimal),
    }?;
    if v.is_finite() {
        Ok(v)
    } else {
        Err(false)
    }
}

/// The filter word for a blank cell: the English one or the one of the interface language.
fn is_empty_word(f: &str) -> bool {
    let low = f.to_lowercase();
    f == "\"\""
        || low == "empty"
        || [true, false]
            .iter()
            .any(|ru| low == tl(*ru, "sch.filter.empty").to_lowercase())
}

/// Number part and unit word of a typed quantity: `"2,5 m²"` -> (`"2,5"`, `"m²"`).
fn split_unit(s: &str) -> (&str, &str) {
    let s = s.trim();
    let at = s
        .find(|c: char| c.is_alphabetic() || matches!(c, '%' | '²' | '³' | '\'' | '"'))
        .unwrap_or(s.len());
    (s[..at].trim(), s[at..].trim())
}

/// Factor from the unit word to the internal unit of the column kind (m, m², m³, kg, %).
/// The words are catalog lists `word=factor ...`: English, Russian and the interface language.
fn unit_factor(k: Kind, unit: &str) -> Option<f64> {
    let key = match k {
        Kind::Len => "sch.filter.units.len",
        Kind::Area => "sch.filter.units.area",
        Kind::Vol => "sch.filter.units.vol",
        Kind::Mass => "sch.filter.units.mass",
        Kind::Pct => "sch.filter.units.pct",
        _ => return None,
    };
    let want = unit.to_lowercase();
    let want = want.trim_end_matches('.');
    [tl(false, key), tl(true, key), tl(crate::ui_lang(), key)]
        .iter()
        .flat_map(|list| list.split(' '))
        .find_map(|e| {
            let (w, f) = e.split_once('=')?;
            (w.to_lowercase() == want).then(|| f.parse().ok())?
        })
        .or_else(|| (k == Kind::Vol).then(|| small_volume_factor(want, crate::ui_lang()))?)
}

/// A filter operand in the display units of the column: a bare number is already in them,
/// a number with a unit word ("3 m", "12 ft²") is converted and rounded as a cell of that size is
/// shown. `unit` stands in when the text has none (the other end of `a..b`).
fn operand(rest: &str, k: Kind, u: Units, mark: DecimalMark, unit: Option<&str>) -> Option<f64> {
    let _filter = crate::units::plain_points();
    let (num, own) = split_unit(rest);
    let word = if own.is_empty() { unit.unwrap_or("") } else { own };
    if !word.is_empty() {
        if let (Some(f), Ok(x)) = (unit_factor(k, word), typed_num(num, mark)) {
            // 21.5 * 0.001 is 0.021500000000000002 and would round up where a cell of 0.0215 does not
            let x = format!("{:.11e}", x * f).parse().unwrap_or(x * f);
            return Some(shown_num(x, k, u).0);
        }
        if k != Kind::Len {
            return None;
        }
    }
    match (k, u) {
        (Kind::Len, Units::Imperial) => {
            // a length field refuses zero and a minus, a filter compares with them
            let m = parse_edit_length(rest, u).or_else(|| parse_typed_signed(rest, u, mark).ok())?;
            Some(if word.is_empty() { m / 0.3048 } else { shown_num(m, k, u).0 })
        }
        _ => typed_num(rest.trim(), mark).ok(),
    }
}

/// Column filter: case-insensitive substring; for numbers `>5`, `<=3000`, `=2,5`
/// in display units, or with a unit word (`>2.5 m`, `<=12 ft²`); `1..10` is a closed range.
/// `!...` negates the condition, `<>...` is not-equal, and the Russian keyword for "empty" matches an empty cell.
pub fn matches(v: &Val, k: Kind, f: &str, u: Units) -> bool {
    let f = f.trim();
    if f.is_empty() {
        return true;
    }
    if let Some(rest) = f.strip_prefix('!') {
        return rest.trim().is_empty() || !matches(v, k, rest, u);
    }
    if let Some(rest) = f.strip_prefix("<>") {
        return !matches(v, k, &format!("={rest}"), u);
    }
    if is_empty_word(f) {
        return matches!(v, Val::T(s) if s.trim().is_empty() || s == "—");
    }
    if let (Val::N(x), true) = (v, k.numeric()) {
        let (shown, step) = shown_num(*x, k, u);
        // noise of a converted unit, always less than the next number a cell can show
        let slack = |w: f64| (1e-6 * w.abs().max(1.0)).min(step * 0.4);
        let mark = ui_decimal_mark();
        if !f.starts_with(['>', '<', '=']) {
            if let Some((a, b)) = f.split_once("..") {
                let (ua, ub) = (split_unit(a).1, split_unit(b).1);
                let lo = operand(a, k, u, mark, Some(ub).filter(|_| ua.is_empty()));
                let hi = operand(b, k, u, mark, Some(ua).filter(|_| ub.is_empty()));
                return match (lo, hi) {
                    (Some(l), Some(h)) => {
                        let (l, h) = if l <= h { (l, h) } else { (h, l) };
                        shown >= l - slack(l) && shown <= h + slack(h)
                    }
                    _ => false,
                };
            }
        }
        let ops: [(&str, fn(f64, f64, f64) -> bool); 5] = [
            (">=", |a, b, e| a >= b - e),
            ("<=", |a, b, e| a <= b + e),
            (">", |a, b, e| a > b + e),
            ("<", |a, b, e| a < b - e),
            ("=", |a, b, e| (a - b).abs() < e),
        ];
        for (op, cmp) in ops {
            if let Some(rest) = f.strip_prefix(op) {
                return operand(rest, k, u, mark, None).is_some_and(|w| cmp(shown, w, slack(w)));
            }
        }
    }
    let s = fmt(v, k, u).replace(['\u{a0}', '\u{202f}'], " ").to_lowercase();
    let f = f.to_lowercase();
    s.contains(&f) || (matches!(v, Val::N(_)) && ungrouped(&s, ui_decimal_mark().as_char()).contains(&f))
}

/// A displayed number without its thousands groups, as people type it: `6,000` is `6000`.
fn ungrouped(s: &str, decimal: char) -> String {
    let c: Vec<char> = s.chars().collect();
    let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    let group = |i: usize| {
        let sep = match c[i] {
            ' ' | '\u{2019}' => true,
            // a lone point may be the decimal of a feet or inch figure in any language
            '.' => decimal == ',' && c.contains(&','),
            ',' => decimal == '.',
            _ => false,
        };
        sep && i > 0 && digit(i - 1) && (1..=3).all(|n| digit(i + n)) && !digit(i + 4)
    };
    (0..c.len()).filter(|&i| !group(i)).map(|i| c[i]).collect()
}

fn cmp_val(a: &Val, b: &Val) -> Ordering {
    match (a, b) {
        (Val::N(x), Val::N(y)) => x.total_cmp(y),
        (Val::T(x), Val::T(y)) => natural(x, y),
        (Val::N(_), Val::T(_)) => Ordering::Less,
        (Val::T(_), Val::N(_)) => Ordering::Greater,
    }
}

/// "Wall 2" < "Wall 10": digit runs are compared as numbers.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (p, q) = (take(&mut x), take(&mut y));
                let (p, q) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
                let o = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// `natural` for already-lowercase strings: no allocations.
fn natural_low(a: &str, b: &str) -> Ordering {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut k) = (0, 0);
    while i < x.len() && k < y.len() {
        if x[i].is_ascii_digit() && y[k].is_ascii_digit() {
            let (si, sk) = (i, k);
            while i < x.len() && x[i].is_ascii_digit() {
                i += 1;
            }
            while k < y.len() && y[k].is_ascii_digit() {
                k += 1;
            }
            let p = std::str::from_utf8(&x[si..i])
                .unwrap_or("")
                .trim_start_matches('0');
            let q = std::str::from_utf8(&y[sk..k])
                .unwrap_or("")
                .trim_start_matches('0');
            let o = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
            if o != Ordering::Equal {
                return o;
            }
        } else {
            if x[i] != y[k] {
                // UTF-8 bytes order the same as code points
                return x[i].cmp(&y[k]);
            }
            i += 1;
            k += 1;
        }
    }
    (x.len() - i).cmp(&(y.len() - k))
}

/// Indices of visible rows: column filters, then a stable sort.
pub fn order(tb: &Table, filters: &[String], sort: Option<(usize, bool)>, u: Units) -> Vec<u32> {
    let active: Vec<(usize, &str)> = filters
        .iter()
        .enumerate()
        .filter(|(j, f)| !f.trim().is_empty() && *j < tb.cols.len())
        .map(|(j, f)| (j, f.as_str()))
        .collect();
    let mut out: Vec<u32> = (0..tb.rows.len() as u32)
        .filter(|&i| {
            let r = &tb.rows[i as usize];
            active
                .iter()
                .all(|(j, f)| matches(&r.vals[*j], tb.cols[*j].kind, f, u))
        })
        .collect();
    if let Some((j, asc)) = sort.filter(|(j, _)| *j < tb.cols.len()) {
        // strings are lowercased once, not on every comparison
        let low: Vec<Option<String>> = tb
            .rows
            .iter()
            .map(|r| match &r.vals[j] {
                Val::T(s) => Some(s.to_lowercase()),
                Val::N(_) => None,
            })
            .collect();
        out.sort_by(|&a, &b| {
            let o = match (&low[a as usize], &low[b as usize]) {
                (Some(x), Some(y)) => natural_low(x, y),
                _ => cmp_val(&tb.rows[a as usize].vals[j], &tb.rows[b as usize].vals[j]),
            };
            if asc {
                o
            } else {
                o.reverse()
            }
        });
    }
    out
}

use rules::REFS;

/// Sizes and offsets of one element: a sum of widths, heights or thicknesses says nothing, unlike
/// a sum of lengths, perimeters, areas or volumes.
const SIZES: [&str; 9] = ["h", "th", "w", "sill", "along", "top", "base", "riser", "tread"];

fn additive(c: &Col) -> bool {
    c.kind.summed() && !REFS.contains(&c.key.as_str()) && !(c.kind == Kind::Len && SIZES.contains(&c.key.as_str()))
}

/// Sum of column `j` over `rows`: `None` if the column is not additive; NaN if a value
/// is a formula error ("#..."), so the total shows "#" rather than a sum that omits it.
pub fn sum_col(tb: &Table, rows: &[u32], j: usize) -> Option<f64> {
    if !additive(&tb.cols[j]) {
        return None;
    }
    let mut s = 0.0;
    for &i in rows {
        match &tb.rows[i as usize].vals[j] {
            Val::N(x) if x.is_finite() => s += x,
            Val::N(_) => return Some(f64::NAN),
            Val::T(t) if t.starts_with('#') => return Some(f64::NAN),
            Val::T(_) => {}
        }
    }
    Some(s)
}

/// Subtotal-row text of a column without a sum: the shared value, or the word for "varies".
pub fn common_text(c: Option<&group::Common>) -> String {
    match c {
        Some(group::Common::Same(s)) => s.clone(),
        Some(group::Common::Varies) => crate::tr("elem.multi.varies", &[]),
        None => String::new(),
    }
}

/// Count, smallest and largest number of a column over some rows, in internal units
/// (display conversion is `export_num`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Agg {
    pub count: usize,
    pub min: f64,
    pub max: f64,
    /// A value is a formula error ("#..."): the figures omit it.
    pub err: bool,
}

/// [`Agg`] of column `j` over `rows`; `None` for a text or reference column and for a column
/// without a number in these rows.
pub fn agg_col(tb: &Table, rows: &[u32], j: usize) -> Option<Agg> {
    let c = &tb.cols[j];
    if !c.kind.numeric() || REFS.contains(&c.key.as_str()) {
        return None;
    }
    let mut a = Agg { count: 0, min: f64::INFINITY, max: f64::NEG_INFINITY, err: false };
    for &i in rows {
        match &tb.rows[i as usize].vals[j] {
            Val::N(x) if x.is_finite() => {
                a.count += 1;
                a.min = a.min.min(*x);
                a.max = a.max.max(*x);
            }
            Val::N(_) => a.err = true,
            Val::T(t) if t.starts_with('#') => a.err = true,
            Val::T(_) => {}
        }
    }
    (a.count > 0 || a.err).then_some(a)
}

/// [`agg_col`] of every column over the visible rows.
pub fn aggs(tb: &Table, ord: &[u32]) -> Vec<Option<Agg>> {
    (0..tb.cols.len()).map(|j| agg_col(tb, ord, j)).collect()
}

/// A sum that leaves rows out: their cell in an additive column is blank (a bar whose material
/// has no density has no weight), so the total covers `n` of `m` rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Partial {
    pub n: usize,
    pub m: usize,
    /// Ids of the rows without a value.
    pub ids: Vec<i64>,
}

impl Partial {
    /// The total as shown: `9 812.5 (3 of 4)`.
    pub fn label(&self, total: &str) -> String {
        crate::tr(
            "sch.partial_total",
            &[("total", total), ("n", &self.n.to_string()), ("m", &self.m.to_string())],
        )
    }

    /// [`Self::label`] in the language of a printed document.
    pub fn label_in(&self, total: &str, lang: Lang) -> String {
        crate::tr_in(
            lang,
            "sch.partial_total",
            &[("total", total), ("n", &self.n.to_string()), ("m", &self.m.to_string())],
        )
    }

    /// Tooltip or cell note: names the rows left out (the first twenty).
    pub fn tip(&self) -> String {
        let mut ids: Vec<String> = self.ids.iter().take(20).map(i64::to_string).collect();
        if self.ids.len() > 20 {
            ids.push("...".into());
        }
        crate::tr(
            "sch.partial_tip",
            &[("n", &self.n.to_string()), ("m", &self.m.to_string()), ("rows", &ids.join(", "))],
        )
    }
}

/// Why the formula cell `(row, col)` carries a mark: the empty values it counted as zero.
pub fn gap_tip(tb: &Table, row: usize, col: usize) -> Option<String> {
    let from = tb.gaps.get(&(row as u32, col as u32))?;
    let names: Vec<&str> = from.iter().filter_map(|&k| tb.cols.get(k as usize)).map(|c| c.title.as_str()).collect();
    Some(crate::tr("sch.f.empty_zero", &[("cols", &names.join(", "))]))
}

/// The note under an exported table: its scope, and how many of its cells counted an empty value.
pub fn closing_note(tb: &Table, rows: &[u32], cols: &[usize], lang: Lang) -> String {
    let n: usize = rows
        .iter()
        .map(|&i| cols.iter().filter(|&&j| tb.gaps.contains_key(&(i, j as u32))).count())
        .sum();
    let mut out = tb.scope.clone();
    if n > 0 {
        if !out.is_empty() {
            out.push_str(". ");
        }
        out.push_str(&crate::tr_in(lang, "sch.f.empty_note", &[("n", &n.to_string())]));
    }
    out
}

/// [`Partial`] of column `j` over `rows`; `None` for a column that is not summed or has no blank.
/// With no value at all it is `0 of m`: a bare 0 would read as a measured quantity.
pub fn partial(tb: &Table, rows: &[u32], j: usize) -> Option<Partial> {
    let c = &tb.cols[j];
    if !additive(c) {
        return None;
    }
    let ids: Vec<i64> = rows
        .iter()
        .map(|&i| &tb.rows[i as usize])
        .filter(|r| matches!(&r.vals[j], Val::T(t) if !t.starts_with('#')))
        .map(|r| r.id)
        .collect();
    (!ids.is_empty()).then(|| Partial { n: rows.len() - ids.len(), m: rows.len(), ids })
}

/// The printed text of the sum `x`: `shown`, with the rows it covers when it leaves some out.
pub fn sum_text(x: f64, shown: String, part: Option<&Partial>, lang: Lang) -> String {
    match part {
        Some(p) if x.is_finite() => p.label_in(&shown, lang),
        _ => shown,
    }
}

/// Totals over visible rows: sums of additive columns; `None` if not summable.
pub fn totals(tb: &Table, ord: &[u32]) -> Vec<Option<f64>> {
    (0..tb.cols.len()).map(|j| sum_col(tb, ord, j)).collect()
}

/// TSV for pasting into a spreadsheet: header with units, decimal-comma numbers without digit grouping.
pub fn tsv(tb: &Table, rows: &[u32], cols: &[usize], u: Units) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let comma = ui_decimal_mark() == DecimalMark::Comma;
    let mut out = cols
        .iter()
        .map(|&j| clean(&header(&tb.cols[j], u)))
        .collect::<Vec<_>>()
        .join("\t");
    for &i in rows {
        out.push('\n');
        let r = &tb.rows[i as usize];
        let line: Vec<String> = cols
            .iter()
            .map(|&j| {
                let (s, number) = plain_cell(&r.vals[j], tb.cols[j].kind, u);
                if number && comma { s.replace('.', ",") } else { clean(&s) }
            })
            .collect();
        out.push_str(&line.join("\t"));
    }
    out
}

/// `x` to at least nine decimals, never fewer than `d` written: only the float tail goes.
fn full_num(x: f64, d: usize) -> String {
    let k = 10f64.powi(d.max(9) as i32);
    let r = (x * k).round() / k;
    let r = if r.is_finite() { r + 0.0 } else { x };
    let s = r.to_string();
    match s.split_once('.').map_or(0, |p| p.1.len()) < d {
        true => fmt_fixed(r, d),
        false => s,
    }
}

/// A cell as the exports write it, numbers in full and in header units with `.` decimals; `true` for a number
/// the writer may give the reader's decimal mark. Imperial lengths keep their feet-and-inches text.
fn plain_cell(v: &Val, k: Kind, u: Units) -> (String, bool) {
    match (v, k, u) {
        (v, Kind::Len, Units::Imperial) => (fmt(v, k, u), false),
        (Val::N(x), _, _) if !x.is_finite() => ("#".into(), false),
        (Val::N(x), _, _) => {
            let d = match k {
                Kind::Int => 0,
                Kind::Len => 1,
                Kind::Area => precision().0,
                Kind::Vol => volume_places(*x, u, precision().1),
                _ => 2,
            };
            let s = match k {
                Kind::Int => fmt_fixed(*x, 0),
                _ => full_num(export_num(*x, k, u), d),
            };
            let s = if s.contains('.') && k == Kind::Len {
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            } else {
                s
            };
            (s, true)
        }
        (Val::T(s), _, _) => (s.clone(), false),
    }
}

/// The table as a .csv file, laid out like the .xlsx: header, rows (with the group heads and
/// subtotals of `lines` when there are any), the total line. Separator and decimal mark by
/// `decimal_comma` (`;` and `,`, else `,` and `.`), byte order mark, CRLF.
pub fn csv_text(tb: &Table, rows: &[u32], cols: &[usize], u: Units, lines: &[group::Line], decimal_comma: bool) -> String {
    let st = ddc_geom::csv::Style::for_decimal_comma(decimal_comma);
    let one = |v: &Val, k: Kind| {
        let (s, number) = plain_cell(v, k, u);
        if number { st.mark(s) } else { s }
    };
    let sums = |tot: &[Option<f64>], common: &[group::Common], label: String| -> Vec<String> {
        cols.iter()
            .enumerate()
            .map(|(p, &j)| match tot.get(j).copied().flatten() {
                Some(x) => one(&Val::N(x), tb.cols[j].kind),
                None if p == 0 => label.clone(),
                None => common_text(common.get(j)),
            })
            .collect()
    };
    let mut out: Vec<Vec<String>> = vec![cols.iter().map(|&j| header(&tb.cols[j], u)).collect()];
    let data = |i: u32| -> Vec<String> {
        let r = &tb.rows[i as usize];
        cols.iter().map(|&j| one(&r.vals[j], tb.cols[j].kind)).collect()
    };
    if lines.is_empty() {
        out.extend(rows.iter().map(|&i| data(i)));
    }
    for l in lines {
        out.push(match l {
            group::Line::Row(pos) => match rows.get(*pos) {
                Some(&i) => data(i),
                None => continue,
            },
            group::Line::Head { depth, text, n } => {
                let mut v = vec![String::new(); cols.len()];
                if let Some(f) = v.first_mut() {
                    *f = format!("{}{text} \u{b7} {n}", "  ".repeat(*depth as usize));
                }
                v
            }
            group::Line::Sub { depth, tot, n, common, .. } => {
                let lab = crate::tr("sch.group_total", &[("n", &n.to_string())]);
                sums(tot, common, format!("{}{lab}", "  ".repeat(*depth as usize)))
            }
        });
    }
    if !rows.is_empty() {
        let tot = totals(tb, rows);
        let lab = crate::tr("sch.total", &[("n", &rows.len().to_string())]);
        out.push(sums(&tot, &[], lab));
    }
    let mut note = |text: String| {
        let mut line = vec![String::new(); cols.len()];
        if let Some(first) = line.first_mut() {
            *first = text;
        }
        out.push(line);
    };
    // the sum stays a number; what it leaves out is told under the table
    for &j in cols {
        if let Some(p) = partial(tb, rows, j) {
            note(format!("{}: {}", tb.cols[j].title, p.tip()));
        }
    }
    let closing = closing_note(tb, rows, cols, crate::ui_lang());
    if !closing.is_empty() {
        note(closing);
    }
    ddc_geom::csv::file(out, st)
}

/// The table as a PDF of its own: header row on every page, group heads and subtotals as the
/// window shows them, the total line last; numbers as displayed (rounded for reading, the sums
/// are of the exact values). Returns the file's bytes and its page count.
pub fn pdf_bytes(
    tb: &Table,
    rows: &[u32],
    cols: &[usize],
    u: Units,
    lines: &[group::Line],
    title: &str,
    lang: Lang,
) -> Result<(Vec<u8>, usize), String> {
    use ddc_io::sheets::table_pdf::{schedule_pdf, LineKind, PdfLine};
    let header: Vec<String> = cols.iter().map(|&j| header_in(&tb.cols[j], u, lang)).collect();
    let numeric: Vec<bool> = cols.iter().map(|&j| tb.cols[j].kind.numeric()).collect();
    let shown = |v: &Val, j: usize| fmt(v, tb.cols[j].kind, u);
    let data = |i: u32| PdfLine {
        cells: cols.iter().map(|&j| shown(&tb.rows[i as usize].vals[j], j)).collect(),
        kind: LineKind::Body,
        fills: paint::fills(tb, &tb.rows[i as usize], cols, u),
    };
    let sums = |tot: &[Option<f64>], part: &[Option<Partial>], common: &[group::Common], label: String| PdfLine {
        cells: cols
            .iter()
            .enumerate()
            .map(|(p, &j)| match tot.get(j).copied().flatten() {
                Some(x) => sum_text(x, shown(&Val::N(x), j), part.get(j).and_then(Option::as_ref), lang),
                None if p == 0 => label.clone(),
                None => common_text(common.get(j)),
            })
            .collect(),
        kind: LineKind::Sum,
        fills: vec![],
    };
    let mut out: Vec<PdfLine> = vec![];
    if lines.is_empty() {
        out.extend(rows.iter().map(|&i| data(i)));
    }
    for l in lines {
        match l {
            group::Line::Row(pos) => {
                if let Some(&i) = rows.get(*pos) {
                    out.push(data(i));
                }
            }
            group::Line::Head { depth, text, n } => out.push(PdfLine {
                cells: vec![format!("{}{text} \u{b7} {n}", "  ".repeat(*depth as usize))],
                kind: LineKind::Head,
                fills: vec![],
            }),
            group::Line::Sub { depth, tot, n, common, part, .. } => {
                let lab = tl(lang, "sch.group_total").replace("{n}", &n.to_string());
                out.push(sums(tot, part, common, format!("{}{lab}", "  ".repeat(*depth as usize))));
            }
        }
    }
    if !rows.is_empty() {
        let lab = tl(lang, "sch.total").replace("{n}", &rows.len().to_string());
        let part: Vec<Option<Partial>> = (0..tb.cols.len()).map(|j| partial(tb, rows, j)).collect();
        out.push(sums(&totals(tb, rows), &part, &[], lab));
    }
    let closing = closing_note(tb, rows, cols, lang);
    // the scope is in the title already
    if closing != tb.scope {
        out.push(PdfLine { cells: vec![closing], kind: LineKind::Head, fills: vec![] });
    }
    schedule_pdf(title, &header, &numeric, &out)
}

/// Writes the table where `path` says: `.csv` makes a CSV file, `.pdf` a PDF, anything else the
/// .xlsx (with the element Id column and key sheet when the `model` is given).
pub fn export_file(
    model: Option<&ddc_model::Model>,
    tb: &Table,
    rows: &[u32],
    cols: &[usize],
    u: Units,
    path: &std::path::Path,
    lines: &[group::Line],
) -> Result<(), String> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        let text = csv_text(tb, rows, cols, u, lines, crate::units::decimal_comma(crate::ui_lang()));
        return ddc_io::fsutil::replace_durably_bytes(path, text.as_bytes());
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        let title = match tb.scope.is_empty() {
            true => tb.cat.title(),
            false => format!("{} \u{b7} {}", tb.cat.title(), tb.scope),
        };
        let (bytes, _) = pdf_bytes(tb, rows, cols, u, lines, &title, crate::ui_lang())?;
        return ddc_io::fsutil::replace_durably_bytes(path, &bytes);
    }
    match model {
        Some(m) => export_xlsx_keyed(m, tb, rows, cols, u, path, lines),
        None => export_xlsx_grouped(tb, rows, cols, u, path, lines),
    }
}

/// Export of visible rows and columns to .xlsx: numbers stay numeric in header units, totals at the bottom.
pub fn export_xlsx(
    tb: &Table,
    rows: &[u32],
    cols: &[usize],
    u: Units,
    path: &std::path::Path,
) -> Result<(), String> {
    export_xlsx_grouped(tb, rows, cols, u, path, &[])
}

/// As `export_xlsx`, with the group headers and subtotal rows the schedule shows (`lines` from
/// `group::lines`; empty: plain table).
pub fn export_xlsx_grouped(
    tb: &Table,
    rows: &[u32],
    cols: &[usize],
    u: Units,
    path: &std::path::Path,
    lines: &[group::Line],
) -> Result<(), String> {
    export_book(tb, rows, cols, u, path, lines, None)
}

/// As `export_xlsx_grouped`, with the leading Id column that `xlsx_in` reads the book back by,
/// and the hidden key sheet: project uid, change head and every exported cell of `model`.
pub fn export_xlsx_keyed(
    model: &ddc_model::Model,
    tb: &Table,
    rows: &[u32],
    cols: &[usize],
    u: Units,
    path: &std::path::Path,
    lines: &[group::Line],
) -> Result<(), String> {
    export_book(tb, rows, cols, u, path, lines, Some(model))
}

/// Spreadsheet format of a volume column: the project's decimals, more only for a value they
/// would show with fewer than two digits.
fn vol_format(d: usize) -> String {
    if d == 0 {
        return String::new();
    }
    let whole = format!("0.{}", "0".repeat(d));
    let small = 10f64.powi(1 - d as i32);
    format!("[<{small}]{whole}{};{whole}", "#".repeat(9usize.saturating_sub(d)))
}

fn export_book(
    tb: &Table,
    rows: &[u32],
    cols: &[usize],
    u: Units,
    path: &std::path::Path,
    lines: &[group::Line],
    keyed: Option<&ddc_model::Model>,
) -> Result<(), String> {
    use ddc_io::xlsx::{TableCell as C, TableLine as L};
    let headers: Vec<String> = cols.iter().map(|&j| header(&tb.cols[j], u)).collect();
    let formats: Vec<String> = cols.iter().map(|&j| rules::export_format(tb.cols[j].kind, u)).collect();
    let formats: Vec<&str> = formats.iter().map(String::as_str).collect();
    let cell = |v: &Val, k: Kind| match v {
        Val::N(x) => C::Num(export_num(*x, k, u)),
        Val::T(s) => C::Text(s.clone()),
    };
    let data: Vec<Vec<C>> = rows
        .iter()
        .map(|&i| {
            let r = &tb.rows[i as usize];
            cols.iter()
                .map(|&j| cell(&r.vals[j], tb.cols[j].kind))
                .collect()
        })
        .collect();
    let tot = totals(tb, rows);
    let trow: Vec<C> = cols
        .iter()
        .enumerate()
        .map(|(p, &j)| match tot[j] {
            Some(x) if x.is_nan() => C::Text("#".into()),
            Some(x) => match partial(tb, rows, j) {
                Some(pt) => C::Partial(export_num(x, tb.cols[j].kind, u), pt.tip()),
                None => C::Subtotal(109, export_num(x, tb.cols[j].kind, u)),
            },
            None if p == 0 => {
                let lab = crate::tr("sch.total", &[("n", "\u{1f}")]);
                let (pre, post) = lab.split_once('\u{1f}').unwrap_or((&lab, ""));
                C::CountLabel { pre: pre.into(), post: post.into(), n: rows.len() }
            }
            None => C::Text(String::new()),
        })
        .collect();
    let sheet: String = tb.cat.title().chars().take(31).collect();
    let mut out: Vec<L> = lines
        .iter()
        .map(|l| match l {
            group::Line::Row(pos) => L::Row(*pos),
            group::Line::Head { depth, text, n } => L::Head {
                text: format!("{}{text} \u{b7} {n}", "  ".repeat(*depth as usize)),
            },
            group::Line::Sub { depth, tot, n, common, part, .. } => L::Sub {
                cells: cols
                    .iter()
                    .enumerate()
                    .map(|(p, &j)| match tot.get(j).copied().flatten() {
                        Some(x) if x.is_nan() => C::Text("#".into()),
                        Some(x) => match part.get(j).and_then(Option::as_ref) {
                            Some(pt) => C::Partial(export_num(x, tb.cols[j].kind, u), pt.tip()),
                            None => C::Subtotal(109, export_num(x, tb.cols[j].kind, u)),
                        },
                        None if p == 0 => {
                            let lab = crate::tr("sch.group_total", &[("n", &n.to_string())]);
                            C::Text(format!("{}{lab}", "  ".repeat(*depth as usize)))
                        }
                        None => C::Text(common_text(common.get(j))),
                    })
                    .collect(),
            },
        })
        .collect();
    let mut fills: Vec<Vec<(usize, [u8; 3])>> =
        rows.iter().map(|&i| paint::fills(tb, &tb.rows[i as usize], cols, u)).collect();
    let (mut headers, mut formats, mut data, mut trow) = (headers, formats, data, trow);
    let closing = closing_note(tb, rows, cols, crate::ui_lang());
    if let Some(model) = keyed {
        // leading element Id: the import matches rows by it. Total and subtotal lines leave it
        // blank; a group header writes its text there and the import skips such text-only rows.
        headers.insert(0, xlsx_in::ID_HEADER.to_string());
        formats.insert(0, "0");
        for (row, &i) in data.iter_mut().zip(rows) {
            let r = &tb.rows[i as usize];
            row.insert(0, xlsx_in::id_cell(tb.cat, r.id, r.sub));
        }
        fills.iter_mut().flatten().for_each(|f| f.0 += 1);
        trow.insert(0, C::Text(String::new()));
        for l in &mut out {
            if let L::Sub { cells } = l {
                cells.insert(0, C::Text(String::new()));
            }
        }
        if out.is_empty() {
            out = (0..data.len()).map(L::Row).collect();
        }
        let key = xlsx_in::key_grid(model, &headers, &data);
        return ddc_io::xlsx::export_filled_table_lines(
            path, &sheet, &headers, &formats, &data, &out, Some(&trow), Some(&key), &closing, &fills,
        );
    }
    if lines.is_empty() {
        out = (0..data.len()).map(L::Row).collect();
    }
    ddc_io::xlsx::export_filled_table_lines(path, &sheet, &headers, &formats, &data, &out, Some(&trow), None, &closing, &fills)
}

/// Apply a cell edit via an editor command (a single undoable operation).
pub fn apply_edit(ed: &mut Editor, tb: &Table, row: usize, col: usize, text: &str) {
    let (Some(r), Some(c)) = (tb.rows.get(row), tb.cols.get(col)) else {
        return;
    };
    // the editor writes to the elements of its own level: go to the row's one and come back
    if let Some(&level) = tb.levels.get(&r.id).filter(|l| **l != ed.level) {
        let (here, selected) = (ed.level, ed.selection.clone());
        ed.set_level(level);
        if ed.level == level {
            let near = Table { cat: tb.cat, cols: vec![c.clone()], rows: vec![r.clone()], row_phase: vec![], phases: tb.phases.clone(), levels: Default::default(), scope: String::new(), format: vec![], gaps: Default::default() };
            apply_edit(ed, &near, 0, 0, text);
            ed.set_level(here);
            ed.selection = selected;
        }
        return;
    }
    if extra::apply(ed, tb, r, c, text.trim()) {
        return;
    }
    let (u, mark) = (ed.tool.units, ui_decimal_mark());
    let num = || cell_num(text, c.kind, u, mark).ok();
    let bad = |ed: &mut Editor| {
        let why = match cell_num(text, c.kind, u, mark) {
            Err(true) => crate::tr("decimal_input.comma_decimal", &[]),
            _ => crate::tr("sch.edit.not_number", &[("text", text)]),
        };
        ed.say(crate::status::Severity::Refusal, crate::units::named_reason(crate::ui_is_ru(), &c.title, &why))
    };
    let text = text.trim().to_string();
    match (tb.cat, c.key.as_str()) {
        (Cat::Walls, "type") => {
            match ed.types.iter().find(|t| t.name.eq_ignore_ascii_case(&text)) {
                Some(t) => {
                    let t = t.id;
                    ed.edit_wall(r.id, None, Some(t), None)
                }
                None => ed.say(crate::status::Severity::Refusal, crate::tr("sch.edit.no_type", &[("text", &text)])),
            }
        }
        (Cat::Walls, k @ ("len" | "h")) => match num() {
            Some(v) if k == "len" => ed.edit_wall(r.id, Some(v), None, None),
            Some(v) => ed.edit_wall(r.id, None, None, Some(ed.drawn_height(r.id, v))),
            None => bad(ed),
        },
        (Cat::Doors | Cat::Windows, k) => {
            let (Some(o), Some(v)) = (ed.opening(r.id).copied(), num()) else {
                return bad(ed);
            };
            let mut d = [o.width, o.height, o.sill];
            d[match k {
                "w" => 0,
                "h" => 1,
                _ => 2,
            }] = v;
            ed.set_opening_dims(o.id, d[0], d[1], d[2]);
        }
        (Cat::Curtains, "name") => ed.edit_curtain(r.id, |s| s.name = text),
        (Cat::Curtains, "h") => match num() {
            Some(v) if v.is_finite() && v > 0.0 => ed.edit_curtain(r.id, |s| s.height = v),
            _ => bad(ed),
        },
        (Cat::Panels, "kind") => {
            match panel_kind_parse(&text) {
                Some(k) => ed.set_panel_kind(r.id, r.sub, k),
                None => ed.say(crate::status::Severity::Refusal, panel_kind_unknown_status(crate::ui_lang_now(), &text)),
            }
        }
        (Cat::Panels, "name") => ed.set_panel(r.id, r.sub, |p| p.name = text),
        (Cat::Slabs, "slope") => match num() {
            Some(v) => ed.set_slab_slope_percent(r.id, v),
            None => bad(ed),
        },
        (Cat::Rooms, "name") => ed.edit_room(r.id, |s| s.name = text),
        (Cat::Rooms, "number") => ed.edit_room(r.id, |s| s.number = text),
        (Cat::Rooms, "h") => match num() {
            Some(v) if v.is_finite() && v > 0.0 => ed.edit_room(r.id, |s| s.height = v),
            _ => bad(ed),
        },
        _ => {}
    }
}

/// Text for the edit field: like the display text, but lengths use the input-field format.
pub fn edit_text(v: &Val, k: Kind, u: Units) -> String {
    let plain = |v: &Val| fmt(v, k, u).replace(['\u{a0}', '\u{202f}'], " ");
    let x = match v {
        Val::N(x) if !x.is_nan() => *x,
        _ => return plain(v),
    };
    let (n, d) = match k {
        Kind::Len | Kind::Int => return plain(v),
        Kind::Area => (area_in_units(x, u), precision().0),
        Kind::Vol => (volume_in_units(x, u), volume_places(x, u, precision().1)),
        Kind::Pct | Kind::Mass => (x, 1),
        Kind::Text | Kind::Num => (x, 2),
    };
    // the field keeps the value's decimals, up to six
    let held = |k: &usize| {
        let f = 10f64.powi(*k as i32);
        ((n * f).round() / f - n).abs() < 1e-9
    };
    let d = (d..6).find(held).unwrap_or(d.max(6));
    // ungrouped in English: the field shows what is typed, `typed_num` reads both back
    match crate::units::ui_decimal_mark() {
        crate::units::DecimalMark::Comma => crate::units::fmt_num_comma(n, d).replace('\u{a0}', " "),
        crate::units::DecimalMark::Point => fmt_fixed(n, d),
    }
}

/// A four-wall room for other modules' tests.
#[cfg(test)]
pub(crate) fn test_room(e: &mut Editor) {
    tests::room(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn room(e: &mut Editor) {
        use crate::wall_tool::{Event, Key};
        let typed = |e: &mut Editor, s: &str| {
            for c in s.chars() {
                e.handle(Event::Char(c));
            }
            e.handle(Event::Key(Key::Enter));
        };
        e.current_type = 1;
        e.handle(Event::Click(ddc_geom::v2(0.0, 0.0)));
        e.handle(Event::Move(ddc_geom::v2(1.0, 0.02)));
        typed(e, "6000");
        e.handle(Event::Move(ddc_geom::v2(6.03, 1.0)));
        typed(e, "4000");
        e.handle(Event::Move(ddc_geom::v2(3.0, 4.04)));
        typed(e, "6000");
        e.handle(Event::Char('C'));
    }

    #[test]
    fn rooms_table_shows_the_use_kind_and_names_the_net_area() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        let id = e
            .model
            .add_room(&ddc_model::RoomSpec { level: e.level, name: "R".into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 })
            .unwrap();
        e.model.set_prop("room", id, "RoomKind", Some((rusqlite::types::Value::Text("office".into()), ""))).unwrap();
        e.reload().unwrap();
        let tb = build_in(&e, Cat::Rooms, Lang::En);
        let kind = tb.cols.iter().position(|c| c.key == "use").expect("use column");
        let row = tb.rows.iter().find(|r| r.id == id).expect("the room row");
        assert!(matches!(&row.vals[kind], Val::T(k) if k == "office"), "{:?}", row.vals);
        let area = tb.cols.iter().find(|c| c.key == "area").unwrap();
        assert!(area.title.to_lowercase().contains("net"), "{}", area.title);
    }

    #[test]
    fn elements_of_an_option_not_chosen_are_in_no_table_and_no_count() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        let walls: Vec<i64> = e.walls.iter().map(|w| w.id).collect();
        let (main, a, b) = (walls[0], walls[1], walls[2]);
        let (set, oa) = e.model.add_option_set("Entrance", "A").unwrap();
        let ob = e.model.add_option(set, "B").unwrap();
        e.model.add_to_option(oa, &[("wall".into(), a)]).unwrap();
        e.model.add_to_option(ob, &[("wall".into(), b)]).unwrap();
        let door = ddc_model::OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        let doors: Vec<i64> = [main, a, b].iter().map(|w| e.model.add_opening(*w, &door).unwrap()).collect();
        e.reload().unwrap();
        let ids = |e: &Editor, cat: Cat, s: &Scope| build_scope(e, cat, Lang::En, s).rows.iter().map(|r| r.id).collect::<Vec<_>>();
        for scope in [Scope::Building, Scope::Levels(vec![e.level])] {
            let got = ids(&e, Cat::Walls, &scope);
            assert!(got.contains(&main) && got.contains(&a) && !got.contains(&b), "{got:?}");
            assert_eq!(ids(&e, Cat::Doors, &scope), vec![doors[0], doors[1]]);
            assert_eq!(count_scope(&e, Cat::Walls, &scope), walls.len() - 1);
            assert_eq!(count_scope(&e, Cat::Doors, &scope), 2);
        }
        e.model.set_primary_option(ob).unwrap();
        e.reload().unwrap();
        assert_eq!(ids(&e, Cat::Doors, &Scope::Building), vec![doors[0], doors[2]]);
    }

    #[test]
    fn a_zone_does_not_sum_the_rooms_of_an_option_not_chosen() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        let spec = |number: &str, x: f64| ddc_model::RoomSpec { level: e.level, name: "R".into(), number: number.into(), point: (x, 2.0), height: 3.0 };
        let (one, two) = (spec("1", 2.0), spec("2", 20.0));
        let (r1, r2) = (e.model.add_room(&one).unwrap(), e.model.add_room(&two).unwrap());
        e.model.add_zone(&ddc_model::ZoneSpec { name: "Z".into(), rooms: vec![r1, r2] }).unwrap();
        let (set, _) = e.model.add_option_set("Plan", "A").unwrap();
        let ob = e.model.add_option(set, "B").unwrap();
        e.model.add_to_option(ob, &[("room".into(), r2)]).unwrap();
        e.reload().unwrap();
        let tb = build_scope(&e, Cat::Zones, Lang::En, &Scope::Building);
        let rooms = tb.cols.iter().position(|c| c.key == "rooms").unwrap();
        assert_eq!(tb.rows[0].vals[rooms], Val::N(1.0));
        assert_eq!(count_scope(&e, Cat::Rooms, &Scope::Building), 1);
    }

    #[test]
    fn a_shaped_window_is_scheduled_and_totalled_with_the_area_of_its_hole() {
        let mut e = Editor::new_in_memory().unwrap();
        test_room(&mut e);
        let wall = e.walls[0].id;
        let spec = ddc_model::OpeningSpec { kind: "window".into(), along: 1.0, sill: 0.9, width: 1.0, height: 1.0 };
        let id = e.model.add_opening(wall, &spec).unwrap();
        e.reload().unwrap();
        // as the recompute of a round window records its hole
        let round = std::f64::consts::PI * 0.25;
        e.model.sql().execute("INSERT INTO opening_shape VALUES (?1,?2)", rusqlite::params![id, round]).unwrap();
        assert_eq!(e.model.shaped_opening_areas().unwrap().get(&id), Some(&round));
        let tb = build(&e, Cat::Windows);
        let j = tb.cols.iter().position(|c| c.key == "area").unwrap();
        let row = tb.rows.iter().find(|r| r.id == id).unwrap();
        assert_eq!(row.vals[j], Val::N(round));
        let level = e.level;
        let totals = e.model.level_totals().unwrap();
        let of = totals.iter().find(|t| t.level == level).unwrap();
        assert!((of.totals.window_area - round).abs() < 1e-9, "{}", of.totals.window_area);
    }

    #[test]
    fn walls_table_weight_column_sums_layer_mass() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        let mats: Vec<String> = {
            let mut q = e.model.sql().prepare("SELECT DISTINCT material FROM wall_qty").unwrap();
            q.query_map([], |r| r.get(0)).unwrap().flatten().collect()
        };
        for name in &mats {
            let mut s = e.model.material(name).unwrap().spec;
            s.density = Some(2000.0);
            e.model.set_material(name, &s).unwrap();
        }
        let tb = build_in(&e, Cat::Walls, Lang::En);
        let kg = tb.cols.iter().position(|c| c.key == "kg").expect("weight column");
        let vol = tb.cols.iter().position(|c| c.key == "vol").unwrap();
        assert_eq!(tb.cols[kg].kind, Kind::Mass);
        for r in &tb.rows {
            let (Val::N(m), Val::N(v)) = (&r.vals[kg], &r.vals[vol]) else { panic!("{:?}", r.vals) };
            assert!((m - v * 2000.0).abs() < 1e-6, "{m} != {v} x 2000");
        }
        let tot = totals(&tb, &order(&tb, &[], None, Units::Metric));
        assert!((tot[kg].unwrap() - e.total_volume() * 2000.0).abs() < 1e-6);
    }

    #[test]
    fn a_raft_schedule_has_a_weight_column_from_its_parts() {
        let mut e = Editor::new_in_memory().unwrap();
        let l = e.model.add_level("L0", 0.0).unwrap();
        e.level = l;
        let raft = e
            .model
            .add_raft(&ddc_model::RaftSpec {
                level: l,
                ring: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 5.0), (0.0, 5.0)],
                thickness: 0.4,
                edge_width: 0.0,
                edge_depth: 0.0,
                top_offset: 0.0,
                material: "Concrete".into(),
            })
            .unwrap();
        let mut s = e.model.material("Concrete").unwrap().spec;
        s.density = Some(2400.0);
        e.model.set_material("Concrete", &s).unwrap();
        e.reload().unwrap();
        let tb = build_in(&e, Cat::Rafts, Lang::En);
        let kg = tb.cols.iter().position(|c| c.key == "kg").expect("weight column");
        let vol = tb.cols.iter().position(|c| c.key == "vol").unwrap();
        let r = tb.rows.iter().find(|r| r.id == raft).expect("the raft row");
        let (Val::N(m), Val::N(v)) = (&r.vals[kg], &r.vals[vol]) else { panic!("{:?}", r.vals) };
        assert!(*v > 11.0 && (m - v * 2400.0).abs() < 1e-6, "{m} kg for {v} m3");
        assert!(tb.cols.iter().all(|c| c.key != "kg_by"), "nothing to say about a set density");
        // without a set density the name says it, and the row says which was used
        let mut s = e.model.material("Concrete").unwrap().spec;
        s.density = None;
        e.model.set_material("Concrete", &s).unwrap();
        e.reload().unwrap();
        let d = e.model.mass_density("Concrete").unwrap().expect("a guess");
        assert!(d.guessed);
        let tb = build_in(&e, Cat::Rafts, Lang::En);
        let r = tb.rows.iter().find(|r| r.id == raft).unwrap();
        let by = tb.cols.iter().position(|c| c.key == "kg_by").expect("the guess column");
        let (Val::N(m), Val::N(v), Val::T(note)) = (&r.vals[kg], &r.vals[vol], &r.vals[by]) else { panic!("{:?}", r.vals) };
        assert!((m - v * d.kg_m3).abs() < 1e-6, "{m} kg for {v} m3");
        assert!(note.ends_with(&format!(": {} kg/m\u{b3}", d.kg_m3.round())), "{note}");
        // a name that says nothing leaves the weight blank, not zero, and the row says so
        let other = e
            .model
            .add_raft(&ddc_model::RaftSpec {
                level: l,
                ring: vec![(10.0, 0.0), (16.0, 0.0), (16.0, 5.0), (10.0, 5.0)],
                thickness: 0.4,
                edge_width: 0.0,
                edge_depth: 0.0,
                top_offset: 0.0,
                material: "Zzqx".into(),
            })
            .unwrap();
        e.reload().unwrap();
        assert!(e.model.mass_density("Zzqx").unwrap().is_none());
        let tb = build_in(&e, Cat::Rafts, Lang::En);
        let r = tb.rows.iter().find(|r| r.id == other).unwrap();
        let by = tb.cols.iter().position(|c| c.key == "kg_by").expect("the column");
        assert!(matches!(&r.vals[kg], Val::T(t) if t.is_empty()), "{:?}", r.vals);
        assert!(matches!(&r.vals[by], Val::T(t) if t == "Not set"), "{:?}", r.vals);
    }

    #[test]
    fn walls_table_edit_sort_filter_totals_undo() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        let tb = build_in(&e, Cat::Walls, ddc_ui::i18n::Lang::Ru);
        assert_eq!(tb.rows.len(), 4, "four walls");
        let len = tb.cols.iter().position(|c| c.key == "len").unwrap();
        let ord = order(&tb, &[], Some((len, false)), Units::Metric);
        assert_eq!(tb.rows[ord[0] as usize].vals[len], Val::N(6.0));
        let mut f = vec![String::new(); tb.cols.len()];
        f[len] = ">5000".into();
        assert_eq!(order(&tb, &f, None, Units::Metric).len(), 2);
        f[len] = "4 000".into();
        assert_eq!(order(&tb, &f, None, Units::Metric).len(), 2);
        let tot = totals(&tb, &order(&tb, &[], None, Units::Metric));
        assert!((tot[len].unwrap() - 20.0).abs() < 1e-9);
        // heights and thicknesses are sizes of one wall: no sum of them
        for k in ["h", "th"] {
            assert_eq!(tot[tb.cols.iter().position(|c| c.key == k).unwrap()], None, "{k}");
        }
        // length edit: a single operation, Ctrl+Z reverts it
        let r = ord[0] as usize;
        apply_edit(&mut e, &tb, r, len, "7 000");
        let tb2 = build(&e, Cat::Walls);
        assert_eq!(tb2.rows[r].vals[len], Val::N(7.0), "{:?}", e.status);
        e.undo();
        assert_eq!(build(&e, Cat::Walls).rows[r].vals[len], Val::N(6.0));
        // type by name
        let ty = tb.cols.iter().position(|c| c.key == "type").unwrap();
        let name = tb.cols[ty].choices[0].clone();
        apply_edit(&mut e, &tb, 0, ty, &name);
        assert_eq!(build(&e, Cat::Walls).rows[0].vals[ty], Val::T(name));
        let s = tsv(&tb, &[0], &[0, len], Units::Metric);
        assert!(s.starts_with("\u{2116}\t\u{414}\u{43b}\u{438}\u{43d}\u{430}, \u{43c}\u{43c}\n"), "{s}");
    }

    #[test]
    fn num_key_rejects_non_finite() {
        assert_eq!(num_key("2,5"), Some(2.5));
        for s in ["inf", "-inf", "NaN", "infinity", "1e999"] {
            assert_eq!(num_key(s), None, "{s}");
        }
    }

    /// `f` with the decimal mark of this thread set to `mark`; the previous one comes back.
    fn with_mark<R>(mark: DecimalMark, f: impl FnOnce() -> R) -> R {
        let prev = ui_decimal_mark();
        crate::units::set_ui_decimal_mark(mark);
        let out = f();
        crate::units::set_ui_decimal_mark(prev);
        out
    }

    #[test]
    fn typed_numbers_follow_the_ui_mark() {
        let en = |s: &str| typed_num(s, DecimalMark::Point);
        let ru = |s: &str| typed_num(s, DecimalMark::Comma);
        assert_eq!(en("1,234"), Ok(1234.0), "an English comma groups thousands");
        assert_eq!(en("1,234.5"), Ok(1234.5));
        assert_eq!(en("-1,000.5"), Ok(-1000.5));
        assert_eq!(en("2.000"), Ok(2.0));
        assert_eq!(en("0"), Ok(0.0));
        assert_eq!(en("1,5"), Err(NumError::CommaDecimal), "ambiguous, never 1.5 or 15");
        assert_eq!(ru("1 234,5"), Ok(1234.5));
        assert_eq!(ru("1\u{a0}234"), Ok(1234.0));
        assert_eq!(ru("-1\u{a0}000,5"), Ok(-1000.5));
        assert_eq!(ru("2,50"), Ok(2.5));
        assert_eq!(ru("0,0"), Ok(0.0));
        assert!(en("abc").is_err() && ru("").is_err());
        // book cells keep their own rule (open question for dot-mark books)
        assert_eq!(num_key("2,5"), Some(2.5));
    }

    #[test]
    fn numeric_filter_reads_the_ui_mark() {
        let m = Units::Metric;
        with_mark(DecimalMark::Point, || {
            assert!(matches(&Val::N(1234.0), Kind::Num, "=1,234", m), "not 1.234");
            assert!(!matches(&Val::N(1.234), Kind::Num, "=1,234", m));
            assert!(matches(&Val::N(1234.5), Kind::Num, ">=1,234.5", m));
            assert!(matches(&Val::N(-5.0), Kind::Num, ">-1,000.5", m));
            assert!(matches(&Val::N(2.0), Kind::Num, "=2.000", m));
            assert!(matches(&Val::N(0.0), Kind::Num, "=0", m));
            assert!(!matches(&Val::N(1.5), Kind::Num, "=1,5", m), "refused, matches nothing");
            assert!(!matches(&Val::N(15.0), Kind::Num, "=1,5", m));
            assert!(matches(&Val::N(1234.0), Kind::Num, "<>1,000", m));
        });
        with_mark(DecimalMark::Comma, || {
            assert!(matches(&Val::N(1234.5), Kind::Num, "=1 234,5", m));
            assert!(matches(&Val::N(1234.0), Kind::Num, "=1\u{a0}234", m));
            assert!(matches(&Val::N(-5.0), Kind::Num, ">-1 000,5", m));
            assert!(matches(&Val::N(2.5), Kind::Num, "=2,50", m));
            assert!(matches(&Val::N(0.0), Kind::Num, "<=0,0", m));
        });
    }

    /// 12.3412 m² is shown as 12.34; 5.4134 m is 213.126 in, shown to the fraction as 213 1/8 in.
    #[test]
    fn an_equals_filter_finds_the_value_the_cell_shows() {
        let m = Units::Metric;
        crate::with_test_lang(false, || {
            with_mark(DecimalMark::Point, || {
                let a = Val::N(12.3412);
                assert_eq!(fmt(&a, Kind::Area, m), "12.34");
                assert!(matches(&a, Kind::Area, "=12.34", m));
                assert!(!matches(&a, Kind::Area, "<>12.34", m));
                for no in ["=12.3", "=12.35", "=12.3449", "=12.3412"] {
                    assert!(!matches(&a, Kind::Area, no, m), "{no}");
                }
                let l = Val::N(5.4134);
                let shown = fmt(&l, Kind::Len, Units::Imperial);
                assert!(matches(&l, Kind::Len, &format!("={shown}"), Units::Imperial), "{shown}");
            });
        });
        crate::with_test_lang(true, || {
            with_mark(DecimalMark::Comma, || {
                assert!(matches(&Val::N(1234.5678), Kind::Area, "=1234,57", m));
                assert!(!matches(&Val::N(1234.5678), Kind::Area, "=1234,56", m));
            });
        });
    }

    /// One number per cell for every sign: 12.346 shows 12.35, 12.3412 shows 12.34, 10 m² are
    /// 107.6391 ft² and show 107.64, 5.4133 m and 5.4134 m are 213.122 in and 213.126 in and show
    /// 213 1/8 in.
    #[test]
    fn every_comparison_uses_the_number_the_cell_shows() {
        let check = |x: f64, k: Kind, u: Units, at: &str, lo: &str, hi: &str| {
            let is = |f: String| matches(&Val::N(x), k, &f, u);
            for f in [format!("={at}"), format!(">={at}"), format!("<={at}"), format!("{at}..{hi}"), format!("{lo}..{at}"), format!(">{lo}"), format!("<{hi}")] {
                assert!(is(f.clone()), "{x} {f}");
            }
            for f in [format!("<>{at}"), format!(">{at}"), format!("<{at}"), format!("={lo}"), format!(">={hi}"), format!("<={lo}")] {
                assert!(!is(f.clone()), "{x} {f}");
            }
        };
        let (m, ft) = (Units::Metric, Units::Imperial);
        crate::with_test_lang(false, || {
            with_mark(DecimalMark::Point, || {
                check(12.346, Kind::Area, m, "12.35", "12.34", "12.36");
                check(12.3412, Kind::Area, m, "12.34", "12.33", "12.35");
                check(-12.346, Kind::Num, m, "-12.35", "-12.36", "-12.34");
                check(-12.3412, Kind::Num, m, "-12.34", "-12.35", "-12.33");
                check(10.0, Kind::Area, ft, "107.64", "107.63", "107.65");
                for x in [5.4133, 5.4134] {
                    check(x, Kind::Len, ft, "17'-9 1/8\"", "17'-9\"", "17'-9 1/4\"");
                }
                // 8.2046 litres show as 8.20 L
                check(0.0082046, Kind::Vol, m, "8.20 L", "8.19 L", "8.21 L");
            });
        });
        crate::with_test_lang(true, || {
            with_mark(DecimalMark::Comma, || {
                check(12.346, Kind::Area, m, "12,35", "12,34", "12,36");
                check(1234.5678, Kind::Area, m, "1 234,57", "1234,56", "1234,58");
            });
        });
    }

    /// 3 m are 118.11 in and show 9'-10 1/8" (118.125 in); 12 ft² are 1.1148 m² and show 1.11;
    /// 12.5 L and 21.5 L are 0.0125 and 0.0215 m³, 250 g are 0.25 kg: each a digit too long to show.
    #[test]
    fn an_operand_with_a_unit_is_rounded_like_the_cell() {
        let (m, ft) = (Units::Metric, Units::Imperial);
        crate::with_test_lang(false, || {
            with_mark(DecimalMark::Point, || {
                assert_eq!(fmt(&Val::N(3.0), Kind::Len, ft).replace('\u{a0}', " "), "9'-10 1/8\"");
                for (x, k, u, at, lo, hi) in [
                    (3.0, Kind::Len, ft, "3 m", "2 m", "4 m"),
                    (3.0, Kind::Len, ft, "118.11\"", "9'-10\"", "9'-10 1/4\""),
                    (12.0 * 0.09290304, Kind::Area, m, "12 ft²", "11 ft²", "13 ft²"),
                    (0.0125, Kind::Vol, m, "12.5 L", "11 L", "14 L"),
                    (0.0215, Kind::Vol, m, "21.5 L", "20 L", "24 L"),
                    (0.25, Kind::Mass, m, "250 g", "100 g", "400 g"),
                ] {
                    let is = |f: String| matches(&Val::N(x), k, &f, u);
                    for f in [format!("={at}"), format!(">={at}"), format!("<={at}"), format!("{at}..{hi}"), format!("{lo}..{at}"), format!(">{lo}"), format!("<{hi}")] {
                        assert!(is(f.clone()), "{x} {f}");
                    }
                    for f in [format!("<>{at}"), format!(">{at}"), format!("<{at}"), format!("={lo}"), format!(">={hi}"), format!("<={lo}")] {
                        assert!(!is(f.clone()), "{x} {f}");
                    }
                }
                for f in ["2..3 m", "3..4 m", "3 m..4"] {
                    assert!(matches(&Val::N(3.0), Kind::Len, f, ft), "{f}");
                }
            });
        });
    }

    /// -0.6096 m are -2 ft, that is -24 in.
    #[test]
    fn a_filter_in_feet_takes_zero_and_a_minus() {
        let is = |x: f64, f: &str| matches(&Val::N(x), Kind::Len, f, Units::Imperial);
        crate::with_test_lang(false, || {
            with_mark(DecimalMark::Point, || {
                for f in ["<0", "<=0", "<>0", "=-24", "=-2'", "=-2'-0\"", "<-1'-6\"", "-3'..-1'", ">-2'-6\""] {
                    assert!(is(-0.6096, f), "{f}");
                }
                for f in [">0", "=0", ">-2'", "<-2'-6\"", "0..3'"] {
                    assert!(!is(-0.6096, f), "{f}");
                }
                assert!(is(0.6096, ">0") && !is(0.6096, "<0") && is(0.0, "=0"));
            });
        });
    }

    /// 95.5 cm³, 40 mm³ and 5.83 in³ (one is 16.387064 cm³), typed as the cells show them.
    #[test]
    fn a_small_volume_is_found_by_the_unit_its_cell_shows() {
        let (m, ft) = (Units::Metric, Units::Imperial);
        crate::with_test_lang(false, || {
            with_mark(DecimalMark::Point, || {
                for (x, u, shown, n, below, above) in [
                    (95.5e-6, m, "95.5 cm³", "95.5 cm", "95.4 cm", "95.6 cm"),
                    (40e-9, m, "40.0 mm³", "40.0 mm", "39.9 mm", "40.1 mm"),
                    (5.83 * 16.387064e-6, ft, "5.83 in³", "5.83 in", "5.82 in", "5.84 in"),
                ] {
                    let v = Val::N(x);
                    assert_eq!(fmt(&v, Kind::Vol, u).replace('\u{a0}', " "), shown);
                    let is = |f: String| matches(&v, Kind::Vol, &f, u);
                    for c in ["3", "³"] {
                        assert!(is(format!("={n}{c}")) && is(format!(">{below}{c}")) && is(format!("<{above}{c}")), "{shown}");
                        assert!(is(format!("{n}{c}..{above}{c}")) && is(format!("{below}{c}..{n}{c}")), "{shown}");
                        assert!(!is(format!("={below}{c}")) && !is(format!(">{n}{c}")) && !is(format!("<{n}{c}")), "{shown}");
                    }
                }
            });
        });
    }

    #[test]
    fn a_plain_number_filter_finds_a_number_shown_in_groups() {
        let m = Units::Metric;
        crate::with_test_lang(false, || {
            with_mark(DecimalMark::Point, || {
                assert_eq!(fmt(&Val::N(6.0), Kind::Len, m), "6,000");
                assert!(matches(&Val::N(6.0), Kind::Len, "6000", m));
                assert!(matches(&Val::N(6.0), Kind::Len, "6,000", m));
                assert!(!matches(&Val::N(6.0), Kind::Len, "!6000", m));
                assert!(!matches(&Val::N(6.0), Kind::Len, "7000", m));
                assert!(matches(&Val::N(1_234_567.5), Kind::Area, "1234567.5", m));
                assert!(!matches(&Val::N(1.25), Kind::Vol, "1250", m), "1.250 is no 1250");
            });
        });
        crate::with_test_lang(true, || {
            with_mark(DecimalMark::Comma, || {
                assert!(matches(&Val::N(6.0), Kind::Len, "6000", m));
                assert!(matches(&Val::N(1234.5), Kind::Area, "1234,5", m));
                assert!(!matches(&Val::N(1.25), Kind::Vol, "1250", m));
            });
        });
        assert_eq!(ungrouped("1.234,50", ','), "1234,50");
        assert_eq!(ungrouped("12.345", ','), "12.345");
        assert_eq!(ungrouped("17'-9 1/8\"", '.'), "17'-9 1/8\"");
    }

    #[test]
    fn cell_edit_reads_the_ui_mark() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        let tb = build(&e, Cat::Walls);
        let len = tb.cols.iter().position(|c| c.key == "len").unwrap();
        let val = |e: &Editor| build(e, Cat::Walls).rows[0].vals[len].clone();
        crate::with_test_lang(false, || {
            with_mark(DecimalMark::Point, || {
                apply_edit(&mut e, &tb, 0, len, "7,000");
                assert_eq!(val(&e), Val::N(7.0), "{:?}", e.status);
                apply_edit(&mut e, &tb, 0, len, "7,250.0");
                assert_eq!(val(&e), Val::N(7.25), "{:?}", e.status);
                e.status = None;
                apply_edit(&mut e, &tb, 0, len, "7,5");
                assert_eq!(val(&e), Val::N(7.25), "ambiguous text changes nothing");
                let why = crate::tr_lang(false, "decimal_input.comma_decimal", &[]);
                let named = crate::units::named_reason(false, &tb.cols[len].title, &why);
                assert_eq!(e.status.as_deref(), Some(named.as_str()), "the column is named");
            });
        });
        crate::with_test_lang(true, || {
            with_mark(DecimalMark::Comma, || {
                apply_edit(&mut e, &tb, 0, len, "6\u{a0}500,5");
                let Val::N(v) = val(&e) else { panic!("{:?}", e.status) };
                assert!((v - 6.5005).abs() < 1e-6, "{v} {:?}", e.status);
            });
        });
        assert_eq!(cell_num("-1,000.5", Kind::Num, Units::Metric, DecimalMark::Point), Ok(-1000.5));
        assert_eq!(cell_num("12,5 %", Kind::Pct, Units::Metric, DecimalMark::Comma), Ok(12.5));
        assert_eq!(cell_num("0.00", Kind::Area, Units::Metric, DecimalMark::Point), Ok(0.0));
        assert_eq!(cell_num("1,5", Kind::Mass, Units::Metric, DecimalMark::Point), Err(true));
        assert_eq!(cell_num("x", Kind::Num, Units::Metric, DecimalMark::Point), Err(false));
    }

    #[test]
    fn a_small_volume_is_no_zero_in_a_cell_and_in_the_exports() {
        crate::with_test_lang(false, || {
            let v = Val::N(95.5e-6);
            assert_eq!(fmt(&v, Kind::Vol, Units::Metric).replace('\u{a0}', " "), "95.5 cm³");
            assert_eq!(fmt(&Val::N(0.25), Kind::Vol, Units::Metric), "0.250");
            assert_eq!(edit_text(&v, Kind::Vol, Units::Metric), "0.0000955");
        });
        assert_eq!(vol_format(3), "[<0.01]0.000######;0.000");
        assert_eq!(vol_format(1), "[<1]0.0########;0.0");
    }

    #[test]
    fn edit_text_reads_back_in_both_languages() {
        use crate::units::{set_ui_decimal_mark, DecimalMark};
        let kinds = [Kind::Area, Kind::Vol, Kind::Pct, Kind::Mass, Kind::Num, Kind::Text];
        for (mark, ru) in [(DecimalMark::Comma, true), (DecimalMark::Point, false)] {
            set_ui_decimal_mark(mark);
            crate::with_test_lang(ru, || {
                for k in kinds {
                    let t = edit_text(&Val::N(1234.5), k, Units::Metric);
                    let back = typed_num(t.trim(), mark).unwrap_or_else(|e| panic!("{t:?} {e:?}"));
                    assert!((back - 1234.5).abs() < 1.0, "{t:?} read as {back}");
                }
            });
        }
    }

    #[test]
    fn natural_order_and_filters() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        assert_eq!(natural("\u{421}\u{442}\u{435}\u{43d}\u{430} 2", "\u{421}\u{442}\u{435}\u{43d}\u{430} 10"), Ordering::Less);
        assert_eq!(natural_low("\u{441}\u{442}\u{435}\u{43d}\u{430} 2", "\u{441}\u{442}\u{435}\u{43d}\u{430} 10"), Ordering::Less);
        assert_eq!(natural_low("\u{430}", "\u{431}"), Ordering::Less);
        assert!(matches(&Val::N(2.5), Kind::Area, "=2,5", Units::Metric));
        assert!(matches(
            &Val::T("\u{41a}\u{43b}\u{430}\u{434}\u{43a}\u{430} 200".into()),
            Kind::Text,
            "\u{43a}\u{43b}\u{430}\u{434}\u{43a}\u{430}",
            Units::Metric
        ));
        assert!(!matches(&Val::N(1.0), Kind::Len, "<500", Units::Metric));
        assert!(matches(&Val::N(1.0), Kind::Len, "!<500", Units::Metric));
        assert!(matches(&Val::N(1.0), Kind::Len, "<>500", Units::Metric));
        assert!(!matches(
            &Val::T("\u{41a}\u{43b}\u{430}\u{434}\u{43a}\u{430}".into()),
            Kind::Text,
            "!\u{43a}\u{43b}\u{430}\u{434}",
            Units::Metric
        ));
        assert!(matches(
            &Val::T(String::new()),
            Kind::Text,
            "\u{43f}\u{443}\u{441}\u{442}\u{43e}",
            Units::Metric
        ));
    }

    #[test]
    fn export_xlsx_writes_file() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        let tb = build(&e, Cat::Walls);
        let ord = order(&tb, &[], None, Units::Metric);
        let p = std::env::temp_dir().join(format!("ddc_sched_{}.xlsx", std::process::id()));
        let cols: Vec<usize> = (0..tb.cols.len()).collect();
        export_xlsx(&tb, &ord, &cols, Units::Metric, &p).unwrap();
        assert!(std::fs::metadata(&p).unwrap().len() > 1000);
        let _ = std::fs::remove_file(&p);
    }

    /// (sheet xml, workbook xml) of an .xlsx.
    fn book_xml(p: &std::path::Path) -> (String, String) {
        use std::io::Read;
        let mut z = zip::ZipArchive::new(std::fs::File::open(p).unwrap()).unwrap();
        let mut rd = |n: &str| {
            let mut s = String::new();
            z.by_name(n).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        (rd("xl/worksheets/sheet1.xml"), rd("xl/workbook.xml"))
    }

    /// (formula, cached value) of every SUBTOTAL cell in document order.
    fn subtotals(sheet: &str) -> Vec<(String, String)> {
        let mut out = vec![];
        let mut rest = sheet;
        while let Some(i) = rest.find("<f>") {
            rest = &rest[i + 3..];
            let (f, tail) = rest.split_once("</f>").unwrap();
            let v = tail.split_once("<v>").map_or("", |(_, v)| v.split("</v>").next().unwrap());
            out.push((f.to_string(), v.to_string()));
        }
        out
    }

    fn export_walls(rows_of: impl Fn(&Table) -> Vec<u32>, tag: &str) -> (Table, Vec<u32>, std::path::PathBuf) {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        let tb = build(&e, Cat::Walls);
        let ord = rows_of(&tb);
        let p = std::env::temp_dir().join(format!("ddc_sched_{tag}_{}.xlsx", std::process::id()));
        let cols: Vec<usize> = (0..tb.cols.len()).collect();
        export_xlsx(&tb, &ord, &cols, Units::Metric, &p).unwrap();
        (tb, ord, p)
    }

    #[test]
    fn schedule_totals_row_is_subtotal_formula() {
        let (tb, ord, p) = export_walls(|tb| order(tb, &[], None, Units::Metric), "f");
        let (sheet, wbk) = book_xml(&p);
        let n = ord.len();
        let f = subtotals(&sheet);
        let sums: Vec<_> = f.iter().filter(|(f, _)| f.starts_with("SUBTOTAL(109,")).collect();
        let want = totals(&tb, &ord).iter().filter(|t| t.is_some()).count();
        assert!(want > 0 && sums.len() == want, "{f:?}");
        for (f, _) in &sums {
            assert!(f.contains("2:") && f.ends_with(&format!("{})", n + 1)), "{f}");
        }
        assert!(f.iter().any(|(f, _)| f.contains("SUBTOTAL(103,")), "{f:?}");
        assert!(wbk.contains("ddc_total_row"), "{wbk}");
        // totals row (sheet row n+2) stays outside the autofilter range
        assert!(sheet.contains(&format!("<c r=\"A{}\"", n + 2)));
        let af = sheet.split("<autoFilter ref=\"").nth(1).unwrap().split('"').next().unwrap();
        assert!(af.starts_with("A1:") && af.ends_with(&(n + 1).to_string()), "{af}");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn schedule_totals_cached_value_matches_ui() {
        let (tb, ord, p) = export_walls(|tb| order(tb, &[], None, Units::Metric), "c");
        let (sheet, _) = book_xml(&p);
        let mut got: Vec<f64> = subtotals(&sheet)
            .iter()
            .filter(|(f, _)| f.starts_with("SUBTOTAL(109,"))
            .map(|(_, v)| v.parse().unwrap())
            .collect();
        let mut want: Vec<f64> = totals(&tb, &ord)
            .iter()
            .enumerate()
            .filter_map(|(j, t)| t.map(|x| export_num(x, tb.cols[j].kind, Units::Metric)))
            .collect();
        got.sort_by(f64::total_cmp);
        want.sort_by(f64::total_cmp);
        assert_eq!(got.len(), want.len());
        for (a, b) in got.iter().zip(&want) {
            assert!((a - b).abs() < 1e-9, "{got:?} vs {want:?}");
        }
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn schedule_totals_empty_schedule_has_no_self_reference() {
        let (_, _, p) = export_walls(|_| vec![], "e");
        let (sheet, wbk) = book_xml(&p);
        assert!(subtotals(&sheet).is_empty(), "{sheet}");
        assert!(wbk.contains("ddc_total_row"));
        let _ = std::fs::remove_file(&p);
    }

    /// Five rows in three groups (a: 1+3, b: 2+4, c: 5), sorted by the group column.
    fn grouped_fixture(tag: &str, grouped: bool) -> (Table, Vec<u32>, Vec<group::Line>, std::path::PathBuf) {
        let cols = vec![
            col("type", "Type", Kind::Text, Edit::No),
            col("len", "Len", Kind::Len, Edit::No),
        ];
        let rows = [("b", 1.0), ("a", 2.0), ("b", 3.0), ("a", 4.0), ("c", 5.0)]
            .iter()
            .enumerate()
            .map(|(i, (t, l))| Row {
                sel: None,
                id: i as i64,
                sub: 0,
                vals: vec![Val::T((*t).into()), Val::N(*l)],
            })
            .collect();
        let tb = Table { cat: Cat::Walls, cols, rows, row_phase: vec![None; 5], levels: Default::default(), scope: Default::default(), phases: vec![], format: vec![], gaps: Default::default() };
        let mut ord: Vec<u32> = (0..5).collect();
        let by: &[usize] = if grouped { &[0] } else { &[] };
        group::sort(&tb, &mut ord, by, Units::Metric);
        let lines = group::lines(&tb, &ord, by, true, Units::Metric);
        let p = std::env::temp_dir().join(format!("ddc_sched_grp_{tag}_{}.xlsx", std::process::id()));
        export_xlsx_grouped(&tb, &ord, &[0, 1], Units::Metric, &p, &lines).unwrap();
        (tb, ord, lines, p)
    }

    #[test]
    fn grouped_export_has_group_subtotals() {
        let (_, _, lines, p) = grouped_fixture("s", true);
        assert_eq!(lines.len(), 11);
        let (sheet, wbk) = book_xml(&p);
        let f: Vec<String> = subtotals(&sheet).into_iter().map(|(f, _)| f).collect();
        for want in ["SUBTOTAL(109,B3:B4)", "SUBTOTAL(109,B7:B8)", "SUBTOTAL(109,B11:B11)"] {
            assert!(f.iter().any(|x| x == want), "{want} in {f:?}");
        }
        // header and subtotal rows are marked: 3 headers + 3 subtotals
        assert_eq!(wbk.matches("ddc_group_row_").count(), 6, "{wbk}");
        // the writer keeps cell text in the shared string table, not inline in the sheet
        let strings = {
            use std::io::Read;
            let mut z = zip::ZipArchive::new(std::fs::File::open(&p).unwrap()).unwrap();
            let mut s = String::new();
            z.by_name("xl/sharedStrings.xml").unwrap().read_to_string(&mut s).unwrap();
            s
        };
        assert!(strings.contains("a \u{b7} 2"), "{strings}");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn xlsx_group_rows_match_ui_groups() {
        let cols = vec![
            col("type", "Type", Kind::Text, Edit::No),
            col("len", "Len", Kind::Len, Edit::No),
        ];
        let rows = [("Room A", 1.0), ("room a", 2.0), ("Room B", 3.0), ("Room A", 4.0)]
            .iter()
            .enumerate()
            .map(|(i, (t, l))| Row {
                sel: None,
                id: i as i64,
                sub: 0,
                vals: vec![Val::T((*t).into()), Val::N(*l)],
            })
            .collect();
        let tb = Table { cat: Cat::Walls, cols, rows, row_phase: vec![None; 4], levels: Default::default(), scope: Default::default(), phases: vec![], format: vec![], gaps: Default::default() };
        let mut ord: Vec<u32> = (0..4).collect();
        group::sort(&tb, &mut ord, &[0], Units::Metric);
        let lines = group::lines(&tb, &ord, &[0], true, Units::Metric);
        let heads = lines.iter().filter(|l| matches!(l, group::Line::Head { .. })).count();
        assert_eq!(heads, 2);
        let p = std::env::temp_dir().join(format!("ddc_sched_grpc_{}.xlsx", std::process::id()));
        export_xlsx_grouped(&tb, &ord, &[0, 1], Units::Metric, &p, &lines).unwrap();
        let (sheet, wbk) = book_xml(&p);
        assert_eq!(wbk.matches("ddc_group_row_").count(), heads * 2, "{wbk}");
        let f: Vec<String> = subtotals(&sheet).into_iter().map(|(f, _)| f).collect();
        assert!(f.iter().any(|x| x == "SUBTOTAL(109,B3:B5)"), "{f:?}");
        assert!(f.iter().any(|x| x == "SUBTOTAL(109,B8:B8)"), "{f:?}");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn grand_total_not_double_counted() {
        let (_, _, _, p) = grouped_fixture("g", true);
        let (sheet, _) = book_xml(&p);
        let s = subtotals(&sheet);
        // one grand total over the whole data range; nested subtotals are ignored by SUBTOTAL
        let grand: Vec<_> = s.iter().filter(|(f, _)| f == "SUBTOTAL(109,B2:B12)").collect();
        assert_eq!(grand.len(), 1, "{s:?}");
        assert_eq!(grand[0].1, "15000");
        // the count label skips the group rows and reports element rows only
        let cnt = s.iter().find(|(f, _)| f.contains("SUBTOTAL(103,")).unwrap();
        assert!(cnt.0.contains("{2,5,6,9,10,12}"), "{}", cnt.0);
        assert!(sheet.contains(": 5"), "{sheet}");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn ungrouped_export_unchanged() {
        let (tb, ord, lines, p) = grouped_fixture("u", false);
        assert!(lines.is_empty());
        let plain = std::env::temp_dir().join(format!("ddc_sched_grp_plain_{}.xlsx", std::process::id()));
        export_xlsx(&tb, &ord, &[0, 1], Units::Metric, &plain).unwrap();
        let (a, wa) = book_xml(&p);
        let (b, wb) = book_xml(&plain);
        assert_eq!(a, b);
        assert_eq!(wa, wb);
        assert!(!wa.contains("ddc_group_row_") && !a.contains("ISNA"), "{a}");
        assert!(a.contains("SUBTOTAL(109,B2:B6)"), "{a}");
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&plain);
    }

    #[test]
    fn every_number_a_table_or_a_row_cannot_read_counts_as_refused() {
        let mut e = crate::geom_props::tests::fixture().ed;
        let mut seen = 0;
        for c in Cat::ALL {
            let tb = build(&e, c);
            for j in (0..tb.cols.len()).filter(|j| !tb.rows.is_empty() && tb.cols[*j].edit == Edit::Num) {
                let before = e.before_typed();
                apply_edit(&mut e, &tb, 0, j, "abc");
                assert!(e.typed_refused(before), "{c:?} {}: {:?}", tb.cols[j].key, e.status);
                seen += 1;
            }
        }
        assert!(seen > 3, "{seen}");
        for r in crate::geom_props::rows() {
            let before = e.before_typed();
            crate::geom_props::commit_many(&mut e, &r, &[], f64::NAN);
            assert!(e.typed_refused(before), "{} {}: {:?}", r.kind, r.key, e.status);
        }
    }

    #[test]
    fn every_tab_title_and_column_is_translated_in_both_languages() {
        let e = Editor::new_in_memory().unwrap();
        let cyr = |s: &str| s.chars().any(|c| (0x400..=0x4ff).contains(&(c as u32)));
        for c in Cat::ALL {
            let (en, ru) = (c.title_in(false), c.title_in(true));
            assert!(!en.starts_with("sched.") && !ru.starts_with("sched."), "{c:?}");
            assert!(!cyr(&en), "{c:?}: {en}");
            assert!(cyr(&ru), "{c:?}: {ru}");
            let tb = build_in(&e, c, false);
            for k in &tb.cols {
                assert!(!cyr(&k.title) && !k.title.contains("sched."), "{c:?}: {}", k.title);
            }
            let tb = build_in(&e, c, true);
            for k in &tb.cols {
                assert!(!k.title.contains("sched."), "{c:?}: {}", k.title);
            }
        }
    }

    #[test]
    fn a_merged_curtain_door_is_one_row_of_its_whole_size() {
        let mut e = Editor::new_in_memory().unwrap();
        e.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.0)]);
        let id = e.curtains[0].id;
        let c = e.curtain(id).unwrap();
        let cells = c.layout.layout.cells.len();
        let one = c.layout.layout.cells[0].height;
        let mut grid = crate::edit_bind::curtain_start(None, &c.layout).unwrap().1;
        grid.remove_segment((false, 1, 0)).unwrap();
        grid.set_panel((0, 0), ddc_geom::curtain_edit::PanelType::Door).unwrap();
        e.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| m.save_curtain_edit(id, &grid)))).unwrap();
        let tb = build_in(&e, Cat::Panels, false);
        assert_eq!(tb.rows.len(), cells - 1);
        let h = tb.cols.iter().position(|c| c.key == "h").unwrap();
        assert!(matches!(tb.rows[0].vals[h], Val::N(x) if x > one * 1.5), "{:?}", tb.rows[0].vals[h]);
    }

    #[test]
    fn schedule_panel_choices_localized() {
        let mut e = Editor::new_in_memory().unwrap();
        e.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.0)]);
        let id = e.curtains[0].id;
        let en = build_in(&e, Cat::Panels, false);
        let ru = build_in(&e, Cat::Panels, true);
        let kind = en.cols.iter().position(|c| c.key == "kind").unwrap();
        assert_eq!(en.cols[kind].choices.len(), PANEL_KINDS.len());
        assert!(en.cols[kind]
            .choices
            .iter()
            .all(|c| !c.chars().any(|ch| ('\u{0400}'..='\u{04FF}').contains(&ch))));
        assert_ne!(en.cols[kind].choices, ru.cols[kind].choices);
        // typed text in either language or the key sets the type
        for text in ["Door", "\u{414}\u{432}\u{435}\u{440}\u{44c}", "door"] {
            e.set_panel_kind(id, 1, ddc_model::PanelKind::Glazed);
            let tb = build_in(&e, Cat::Panels, false);
            apply_edit(&mut e, &tb, 1, kind, text);
            assert_eq!(e.curtain(id).unwrap().qty.doors, 1, "{text}");
        }
    }

    #[test]
    fn panel_kind_unknown_status_key() {
        for ru in [false, true] {
            let st = panel_kind_unknown_status(ru, "zzz");
            assert!(!st.contains("sch.edit.no_panel_kind"), "{st}");
            assert!(st.contains("zzz") && !st.contains('{'), "{st}");
            assert_ne!(st, crate::tr_lang(ru, "sch.edit.no_type", &[("text", "zzz")]));
        }
    }

    #[test]
    fn panel_kind_list_localized() {
        let cyr = |c: char| ('\u{0400}'..='\u{04FF}').contains(&c);
        let en = panel_kind_list(false);
        let ru = panel_kind_list(true);
        assert_ne!(en, ru);
        assert!(!en.chars().any(cyr));
        assert!(ru.chars().any(cyr));
        assert_eq!(en.split(", ").count(), PANEL_KINDS.len());
        assert_eq!(ru.split(", ").count(), PANEL_KINDS.len());
    }

    #[test]
    fn panel_kind_known_sets() {
        let mut e = Editor::new_in_memory().unwrap();
        e.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.0)]);
        let id = e.curtains[0].id;
        let tb = build_in(&e, Cat::Panels, false);
        let kind = tb.cols.iter().position(|c| c.key == "kind").unwrap();
        e.status = None;
        apply_edit(&mut e, &tb, 1, kind, "door");
        // a known kind is set: the panel's own done status, never the unknown-kind refusal
        assert_ne!(e.status, Some(panel_kind_unknown_status(crate::ui_lang_now(), "door")));
        assert_eq!(e.curtain(id).unwrap().qty.doors, 1);
        apply_edit(&mut e, &tb, 1, kind, "zzz");
        assert!(e.status.as_deref().unwrap_or("").contains("zzz"));
    }

    #[test]
    fn old_russian_project_reads_and_schedules() {
        let mut e = Editor::new_in_memory().unwrap();
        e.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.0)]);
        let id = e.curtains[0].id;
        let old = "\u{41d}\u{430}\u{432}\u{435}\u{441}\u{43d}\u{430}\u{44f} \u{441}\u{442}\u{435}\u{43d}\u{430}";
        e.edit_curtain(id, |s| s.name = old.into());
        e.set_panel_kind(id, 1, ddc_model::PanelKind::Door);
        e.reload().unwrap();
        assert_eq!(e.curtain(id).unwrap().spec().name, old);
        let tb = build_in(&e, Cat::Panels, true);
        let kind = tb.cols.iter().position(|c| c.key == "kind").unwrap();
        assert_eq!(tb.rows.len(), 12);
        assert_eq!(tb.rows[1].vals[kind], t("\u{414}\u{432}\u{435}\u{440}\u{44c}"));
        let en = build_in(&e, Cat::Panels, false);
        assert_eq!(en.rows[1].vals[kind], t("Door"));
    }

    #[test]
    fn filter_between_units_and_decimal_comma() {
        let m = Units::Metric;
        // 2.5 m long wall (internal metres), shown as 2500 mm
        let len = Val::N(2.5);
        with_mark(DecimalMark::Point, || {
            assert!(matches(&len, Kind::Len, "2000..3000", m), "bare numbers are mm");
            assert!(matches(&len, Kind::Len, "2..3 m", m), "unit of one end serves both");
            assert!(matches(&len, Kind::Len, "2 m..300 cm", m));
            assert!(!matches(&len, Kind::Len, "2.6..3 m", m));
            assert!(matches(&len, Kind::Len, "3 m..2", m), "ends in any order");
            assert!(matches(&len, Kind::Len, ">=2.5 m", m));
            assert!(matches(&len, Kind::Len, "<2600mm", m));
            assert!(!matches(&len, Kind::Len, ">2.5 m", m));
            assert!(matches(&len, Kind::Len, "=2500 mm", m));
            assert!(matches(&len, Kind::Len, "!3..4 m", m));
            assert!(matches(&Val::N(12.0), Kind::Area, "10..15 m²", m));
            assert!(matches(&Val::N(12.0), Kind::Area, ">120 ft²", m), "12 m² = 129 ft²");
            assert!(matches(&Val::N(0.5), Kind::Vol, "<=500 l", m));
            assert!(matches(&Val::N(1500.0), Kind::Mass, ">1 t", m));
            assert!(matches(&Val::N(7.0), Kind::Pct, "5..8 %", m));
            assert!(!matches(&Val::N(7.0), Kind::Num, "5 m..8", m), "no length unit on a number");
        });
        with_mark(DecimalMark::Comma, || {
            assert!(matches(&len, Kind::Len, "2,4..2,6 m", m));
            assert!(matches(&Val::N(1.25), Kind::Num, "1,2..1,3", m));
            assert!(matches(&Val::N(2.5), Kind::Area, "=2,5 m2", m));
        });
        with_mark(DecimalMark::Point, || {
            assert!(matches(&Val::N(1.25), Kind::Num, "1.2..1.3", m));
        });
        // imperial display: 1 ft = 0.3048 m
        assert!(matches(&Val::N(0.3048), Kind::Len, "=1 ft", Units::Imperial));
        assert!(matches(&Val::N(0.3048), Kind::Len, "300..310 mm", Units::Imperial));
    }

    #[test]
    fn aggregates_count_min_max_over_rows() {
        let mut t = Table {
            cat: Cat::Walls,
            cols: vec![
                col("type", "Type", Kind::Text, Edit::No),
                col("len", "Length", Kind::Len, Edit::No),
                col("k", "Coef.", Kind::Num, Edit::No),
            ],
            rows: vec![],
            row_phase: vec![None; 3], levels: Default::default(), scope: Default::default(),
            phases: vec![],
            format: vec![],
            gaps: Default::default(),
        };
        for (i, (l, k)) in [(2.0, 1.0), (5.0, 4.0), (3.0, 2.0)].into_iter().enumerate() {
            t.rows.push(Row {
                sel: None,
                id: i as i64,
                sub: 0,
                vals: vec![Val::T("W".into()), Val::N(l), Val::N(k)],
            });
        }
        let all = aggs(&t, &[0, 1, 2]);
        assert_eq!(all[0], None, "text is not a quantity");
        let l = all[1].unwrap();
        assert_eq!((l.count, l.min, l.max, l.err), (3, 2.0, 5.0, false));
        // a unitless number has no sum but still count, min and max
        assert_eq!(totals(&t, &[0, 1, 2])[2], None);
        let k = agg_col(&t, &[1, 2], 2).unwrap();
        assert_eq!((k.count, k.min, k.max), (2, 2.0, 4.0));
        assert_eq!(agg_col(&t, &[], 1), None);
        t.rows[1].vals[1] = Val::T("#division by 0".into());
        assert!(agg_col(&t, &[0, 1, 2], 1).unwrap().err);
    }

    #[test]
    fn csv_has_the_readers_marks_the_group_lines_and_the_total_and_never_sums_sizes() {
        let mut e = Editor::new_in_memory().unwrap();
        test_room(&mut e);
        let tb = build_in(&e, Cat::Walls, Lang::En);
        let ord = order(&tb, &[], None, Units::Metric);
        let cols: Vec<usize> = ["type", "len", "h"].iter().map(|k| tb.cols.iter().position(|c| c.key == *k).unwrap()).collect();
        let flat = csv_text(&tb, &ord, &cols, Units::Metric, &[], false);
        assert!(flat.starts_with('\u{FEFF}') && flat.contains("\r\n"), "{flat:?}");
        let lines: Vec<&str> = flat.trim_start_matches('\u{FEFF}').lines().collect();
        assert_eq!(lines.len(), 1 + ord.len() + 1, "header, rows, total: {lines:?}");
        let total: Vec<&str> = lines.last().unwrap().split(',').collect();
        assert!(total[0].contains(&ord.len().to_string()), "{total:?}");
        assert_eq!(total[1], "20000", "lengths are summed in mm");
        assert_eq!(total[2], "", "heights are never summed");
        let comma = csv_text(&tb, &ord, &cols, Units::Metric, &[], true);
        assert!(comma.lines().nth(1).unwrap().contains(';'), "{comma:?}");
        let by_type = group::lines(&tb, &ord, &[cols[0]], true, Units::Metric);
        let grouped = csv_text(&tb, &ord, &cols, Units::Metric, &by_type, false);
        assert!(grouped.lines().count() > flat.lines().count(), "group head and subtotal lines");
    }

    #[test]
    fn export_file_writes_csv_by_the_extension() {
        let mut e = Editor::new_in_memory().unwrap();
        test_room(&mut e);
        let tb = build_in(&e, Cat::Walls, Lang::En);
        let ord = order(&tb, &[], None, Units::Metric);
        let cols = [0usize, 1];
        let p = std::env::temp_dir().join(format!("ddc_sched_{}.csv", std::process::id()));
        export_file(None, &tb, &ord, &cols, Units::Metric, &p, &[]).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        assert!(text.starts_with('\u{FEFF}'), "{text:?}");
        assert!(!text.contains("<?xml"), "a csv is text, not a book");
    }

    #[test]
    fn a_schedule_pdf_is_made_by_the_extension_with_the_group_lines_and_a_total() {
        let mut e = Editor::new_in_memory().unwrap();
        test_room(&mut e);
        let tb = build_in(&e, Cat::Walls, Lang::En);
        let ord = order(&tb, &[], None, Units::Metric);
        let cols: Vec<usize> = ["type", "len", "h"].iter().map(|k| tb.cols.iter().position(|c| c.key == *k).unwrap()).collect();
        let by_type = group::lines(&tb, &ord, &[cols[0]], true, Units::Metric);
        let (bytes, pages) = pdf_bytes(&tb, &ord, &cols, Units::Metric, &by_type, "Walls", Lang::En).unwrap();
        assert!(bytes.starts_with(b"%PDF") && pages == 1, "{pages}");
        let p = std::env::temp_dir().join(format!("ddc_sched_{}.pdf", std::process::id()));
        export_file(None, &tb, &ord, &cols, Units::Metric, &p, &by_type).unwrap();
        let on_disk = std::fs::read(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        assert!(on_disk.starts_with(b"%PDF"), "a pdf, not a book");
    }
}

#[cfg(test)]
#[path = "schedule/fast_tests.rs"]
mod fast_tests;

#[cfg(test)]
mod marks_tests {
    use super::*;

    /// Two levels of nothing but what the test needs: one wall with `n` doors, every third numbered.
    fn doors(n: usize) -> (crate::editor::Editor, Vec<i64>) {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let wt: i64 = ed.model.sql().query_row("SELECT min(id) FROM wall_type", [], |r| r.get(0)).unwrap();
        let spec = ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (2.0 * n as f64 + 2.0, 0.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        };
        let wall = ed.model.add_wall(&spec).unwrap();
        let ids: Vec<i64> = (0..n)
            .map(|i| {
                let door = ddc_model::OpeningSpec { along: 1.0 + 2.0 * i as f64, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
                ed.model.add_opening(wall, &door).unwrap()
            })
            .collect();
        ed.model.sql().execute("DELETE FROM prop WHERE kind='opening' AND key='mark'", []).unwrap();
        for (i, id) in ids.iter().enumerate().step_by(3) {
            ed.model
                .sql()
                .execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES('opening',?1,'mark',?2,'')", (id, format!("D{i}")))
                .unwrap();
        }
        ed.reload().unwrap();
        (ed, ids)
    }

    #[test]
    fn a_door_schedule_reads_the_numbers_once() {
        let mut cost = vec![];
        for n in [5, 200] {
            let (mut ed, ids) = doors(n);
            ed.model.count_sql().unwrap();
            ddc_model::sql_count::take();
            let t = build(&ed, Cat::Doors);
            cost.push(ddc_model::sql_count::take().statements);
            assert_eq!(t.rows.len(), n);
            let marks = ed.model.opening_marks().unwrap();
            for id in &ids {
                let one = ed.model.mark(ddc_model::TagHost::Opening(*id)).unwrap();
                assert_eq!(marks.get(id).cloned().unwrap_or_default(), one);
            }
        }
        assert_eq!(cost[0], cost[1], "not a query per door");
    }
}
