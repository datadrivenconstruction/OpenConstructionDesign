// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Click and change: the few values that matter most for the selected kind, read over the whole
//! selection (one value, or none when they differ), and written as the assistant's own steps
//! (`ai::modify_plan::ToolStep`, run by `modify_plan::run`) in one model op: one undo step.
//! The bar over the selection (`shell/click_bar.rs`) draws what this module reads.

use crate::ai::modify_plan::{self, ModifyAct, ToolStep};
use crate::editor::{Editor, OpFn, Sel};
use crate::elem::{api, by_table, Cap};
use ddc_model::{Error, Model, ParamOrigin, Target, TypeScope};
use std::sync::Arc;

/// Above this many elements a typed value is written on Enter only, not while typing.
pub const LIVE_MAX: usize = 300;
/// Id of the context bar's area: other canvas bars keep out of it.
pub const BAR_AREA: &str = "ddc.ctxbar";
/// Value fields the bar shows at most.
pub const FIELDS_MAX: usize = 5;

/// The values each kind offers first, most used first (names of the element API list), then the
/// level where the element API moves it (an opening follows its wall, a railing its path).
const KEYS: &[(&str, &[&str])] = &[
    ("roof", &["slope", "overhang", "offset", "level"]),
    ("wall", &["height", "base_offset", "location", "level"]),
    ("opening", &["width", "height", "sill", "along"]),
    ("slab", &["offset", "level"]),
    ("stair", &["risers", "tread", "width", "landing", "top_offset", "level"]),
    ("mep_run", &["width", "height", "dn", "insulation", "level"]),
    ("room", &["name", "number", "height", "level"]),
    ("col", &["base_offset", "top_offset", "rotation", "level"]),
    ("beam", &["z_start", "z_end", "rotation", "level"]),
    ("ceiling", &["height", "level"]),
    ("curtain_wall", &["height", "base_offset", "grid_u", "grid_v", "level"]),
    ("railing", &["height", "baluster_spacing", "post_spacing", "host"]),
    ("solid", &["height", "level"]),
    ("mass", &["height", "level"]),
    ("mesh", &["height"]),
    ("toposolid", &["thickness"]),
];

/// Words of the element API a person reads as a list, not as typed text: (name, value written,
/// label key).
const CHOICES: &[(&str, &str, &str)] = &[
    ("location", "center", "opt.wall_line.centre"),
    ("location", "exterior", "wall_ext.exterior"),
    ("location", "interior", "wall_ext.interior"),
];

/// Value names whose text a person writes: shown as it stands.
pub const FREE_TEXT: &[&str] = &["name", "number"];

/// The (value, label) list of a text value that holds one of fixed words; empty for free values.
pub fn choices(name: &str) -> Vec<(&'static str, String)> {
    CHOICES.iter().filter(|c| c.0 == name).map(|c| (c.1, crate::tr(c.2, &[]))).collect()
}

/// The name of a kind of element as a person reads it, never its table name.
pub fn kind_title(table: &str) -> String {
    for key in [format!("phui.kind.{table}"), format!("elem.{table}.many")] {
        let s = crate::tr(&key, &[]);
        if s != key && !s.is_empty() {
            return s;
        }
    }
    table.replace('_', " ")
}

/// What a railing follows ("stair 5 left", "slab 2 edge", "path") in words.
pub fn host_title(value: &str) -> String {
    let mut words = value.split(' ');
    let kind = words.next().unwrap_or_default();
    match words.next() {
        Some(id) => format!("{} #{id}", crate::tr(&format!("elem.{kind}.one"), &[])),
        None => crate::tr("fam.type.path", &[]),
    }
}

/// Field kinds the bar edits in place; others stay in the properties panel.
const INLINE: &[&str] = &["length", "angle", "number", "int", "text", "level"];

/// The key value names of `table`.
pub fn keys(table: &str) -> &'static [&'static str] {
    KEYS.iter().find(|k| k.0 == table).map_or(&[], |k| k.1)
}

/// One value over the selection.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: &'static str,
    /// Element API kind: length, angle, number, int, text, level.
    pub kind: &'static str,
    /// The text every element holds (SI units, angles in degrees); `None` when they differ.
    pub value: Option<String>,
}

/// The selected elements as (table, id), each once, in selection order.
pub fn items(sel: &[Sel]) -> Vec<(&'static str, i64)> {
    let mut out: Vec<(&'static str, i64)> = Vec::with_capacity(sel.len());
    let mut seen = std::collections::HashSet::with_capacity(sel.len());
    for s in sel {
        let Some((t, id)) = crate::clip_tools::sel_item(*s) else { continue };
        let Some(f) = by_table(&t) else { continue };
        if seen.insert((f.table, id)) {
            out.push((f.table, id));
        }
    }
    out
}

/// Each kind in the selection with its count, first seen first.
pub fn kinds(items: &[(&'static str, i64)]) -> Vec<(&'static str, usize)> {
    let mut out: Vec<(&'static str, usize)> = vec![];
    for (t, _) in items {
        match out.iter_mut().find(|k| k.0 == *t) {
            Some(k) => k.1 += 1,
            None => out.push((t, 1)),
        }
    }
    out
}

/// The key values every selected element has, in the order of the first kind; a mixed
/// selection keeps the names every kind lists (level, height...).
pub fn fields(m: &Model, items: &[(&'static str, i64)]) -> Vec<Field> {
    let ks = kinds(items);
    let Some(first) = ks.first() else { return vec![] };
    let names: Vec<&'static str> =
        keys(first.0).iter().copied().filter(|n| ks.iter().all(|k| keys(k.0).contains(n))).collect();
    let by_kind: Vec<(&'static str, Vec<i64>)> =
        ks.iter().map(|k| (k.0, items.iter().filter(|i| i.0 == k.0).map(|i| i.1).collect())).collect();
    let mut out = vec![];
    'name: for name in names {
        // the level picker comes on top of the most used values
        if name != "level" && out.iter().filter(|f: &&Field| f.kind != "level").count() == FIELDS_MAX {
            continue;
        }
        let mut kind = None;
        let mut common: Option<Option<String>> = None;
        for (t, ids) in &by_kind {
            let Some((k, vals)) = api::own_values(m, t, ids, name) else { continue 'name };
            if !INLINE.contains(&k) {
                continue 'name;
            }
            kind.get_or_insert(k);
            for v in vals {
                // an element without the value leaves the field out; a roof whose sloped edges
                // differ reads "varies": no one value
                let Some(v) = v else { continue 'name };
                let v = Some(v).filter(|v| v != "varies");
                common = Some(match common {
                    None => v,
                    Some(c) if c == v => c,
                    Some(_) => None,
                });
            }
        }
        if let (Some(kind), Some(value)) = (kind, common) {
            out.push(Field { name, kind, value });
        }
    }
    // one straight wall, beam or railing: its length comes first and can be typed
    if let [(table, id)] = items {
        if let Some(run) = straight(m, table, *id) {
            out.insert(0, Field { name: LENGTH, kind: "length", value: Some(fmt_si(run.length())) });
        }
    }
    out
}

/// The typed length of a straight element; its start stays, its end moves.
pub const LENGTH: &str = "length";

/// A straight element by its two ends in plan, and how the element API writes its end.
enum Straight {
    Wall((f64, f64), (f64, f64)),
    Beam((f64, f64, f64), (f64, f64, f64)),
    Railing((f64, f64, f64), (f64, f64, f64)),
}

impl Straight {
    fn ends(&self) -> ((f64, f64), (f64, f64)) {
        match *self {
            Straight::Wall(a, b) => (a, b),
            Straight::Beam(a, b) | Straight::Railing(a, b) => ((a.0, a.1), (b.0, b.1)),
        }
    }

    fn length(&self) -> f64 {
        let (a, b) = self.ends();
        (b.0 - a.0).hypot(b.1 - a.1)
    }

    /// The (name, value) write that makes it `len` metres long in plan.
    fn end_at(&self, len: f64) -> (&'static str, String) {
        let (a, b) = self.ends();
        let k = len / self.length();
        let (x, y) = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        match *self {
            Straight::Wall(..) => ("b", serde_json::json!([x, y]).to_string()),
            Straight::Beam(_, b) => ("b", serde_json::json!([x, y, b.2]).to_string()),
            // a sloped rail keeps its slope
            Straight::Railing(a, b) => ("path", serde_json::json!([a, (x, y, a.2 + (b.2 - a.2) * k)]).to_string()),
        }
    }
}

/// `None` for arcs, bent paths, railings that follow a host and elements without a plan length.
fn straight(m: &Model, table: &str, id: i64) -> Option<Straight> {
    let s = match table {
        "wall" if m.wall_bulge(id).ok()?.abs() < 1e-9 => {
            let w = crate::edit3d::grips::wall_spec(m, id).ok()?;
            Straight::Wall(w.a, w.b)
        }
        "beam" => {
            let b = m.beam(id).ok()?;
            if b.bulge.abs() > 1e-9 {
                return None;
            }
            Straight::Beam(b.a, b.b)
        }
        "railing" if m.railing_follows(id).ok()?.is_none() => match m.railing_path(id).ok()?.as_slice() {
            &[a, b] => Straight::Railing(a, b),
            _ => return None,
        },
        _ => return None,
    };
    (s.length() > 1e-6).then_some(s)
}

/// Types the selection can take and the one they share (`None`: they differ).
#[derive(Clone, Debug, PartialEq)]
pub struct Types {
    pub options: Vec<(i64, String)>,
    pub current: Option<i64>,
}

fn current_type(m: &Model, table: &str, id: i64) -> Option<i64> {
    let row = crate::geom_props::rows()
        .into_iter()
        .find(|r| r.kind == table && matches!(r.unit, crate::geom_props::Unit::Type(_)));
    if let Some(r) = row {
        return (r.get)(m, id).ok().map(|v| v as i64);
    }
    let name = m.elem_params(table, id).ok()?.into_iter().find(|p| p.origin == ParamOrigin::Type)?.value?;
    m.elem_type_options(table, id).ok()?.into_iter().find(|t| t.name == name).map(|t| t.r.id)
}

/// The type pick of a selection of one kind whose family has types; the options every element
/// can take (doors and windows of one selection share none).
pub fn types(m: &Model, items: &[(&'static str, i64)]) -> Option<Types> {
    let ks = kinds(items);
    let [(table, _)] = ks.as_slice() else { return None };
    let Cap::Yes(_) = by_table(table)?.set_type else { return None };
    let mut options: Option<Vec<(i64, String)>> = None;
    let mut current: Option<Option<i64>> = None;
    for &(t, id) in items {
        let o: Vec<(i64, String)> = m.elem_type_options(t, id).ok()?.into_iter().map(|x| (x.r.id, x.name)).collect();
        options = Some(match options {
            None => o,
            Some(prev) => prev.into_iter().filter(|p| o.iter().any(|x| x.0 == p.0)).collect(),
        });
        let c = current_type(m, t, id);
        current = Some(match current {
            None => c,
            Some(prev) if prev == c => prev,
            Some(_) => None,
        });
    }
    let options = options?;
    (!options.is_empty()).then(|| Types { options, current: current.flatten() })
}

/// The ElemSet steps that write `value` (SI text) to `name` of every element that holds
/// another value: the very step the assistant's `elem_set` compiles to.
pub fn set_steps(m: &Model, items: &[(&'static str, i64)], name: &str, value: &str) -> Vec<ToolStep> {
    if name == LENGTH {
        let new = ddc_model::num_text::parse_stored(value).filter(|v| *v > 1e-6);
        return items
            .iter()
            .filter_map(|&(table, id)| {
                let (run, len) = (straight(m, table, id)?, new?);
                if (run.length() - len).abs() < 1e-9 {
                    return None;
                }
                let (name, value) = run.end_at(len);
                Some(ToolStep::ElemSet { table, id, name: name.to_string(), value, scope: TypeScope::Auto })
            })
            .collect();
    }
    let mut held: std::collections::HashMap<(&str, i64), Option<String>> = std::collections::HashMap::new();
    for (t, _) in kinds(items) {
        let ids: Vec<i64> = items.iter().filter(|i| i.0 == t).map(|i| i.1).collect();
        let vals = api::own_values(m, t, &ids, name).map_or_else(|| vec![None; ids.len()], |v| v.1);
        held.extend(ids.into_iter().zip(vals).map(|(id, v)| ((t, id), v)));
    }
    items
        .iter()
        .filter(|&&(t, id)| held.get(&(t, id)).and_then(Option::as_deref) != Some(value))
        .map(|&(table, id)| ToolStep::ElemSet {
            table,
            id,
            name: name.to_string(),
            value: value.to_string(),
            scope: TypeScope::Auto,
        })
        .collect()
}

/// The ElemType steps that give every element of another type type `to`.
pub fn type_steps(m: &Model, items: &[(&'static str, i64)], to: i64) -> Vec<ToolStep> {
    items
        .iter()
        .filter(|(t, id)| current_type(m, t, *id) != Some(to))
        .map(|&(table, id)| ToolStep::ElemType { table, id, to: Some(to), new_name: None })
        .collect()
}

/// The flip of the doors and windows of the selection: hinge side (`hand`) or facing.
pub fn flip_step(items: &[(&'static str, i64)], hand: bool) -> Option<ToolStep> {
    let rows: Vec<(&'static str, i64)> = items.iter().copied().filter(|r| r.0 == "opening").collect();
    if rows.is_empty() {
        return None;
    }
    let targets = rows.iter().map(|r| Target::Opening(r.1)).collect();
    Some(ToolStep::Act { targets, rows, act: ModifyAct::Flip { hand } })
}

/// A move, copy, rotate... of the whole selection as the assistant's modify step; elements the
/// modify tools do not take are left out.
pub fn act_step(items: &[(&'static str, i64)], act: ModifyAct) -> Option<ToolStep> {
    let mut targets = vec![];
    let mut rows = vec![];
    for &(t, id) in items {
        let key = crate::ai::sets::Key { cat: modify_plan::cat_of_table(t), id };
        if let Some(tg) = modify_plan::target_of(&key) {
            targets.push(tg);
            rows.push((t, id));
        }
    }
    (!targets.is_empty()).then_some(ToolStep::Act { targets, rows, act })
}

/// Runs the steps as one model op (one undo step); nothing is written when any step refuses.
/// Returns how many steps ran.
pub fn run(ed: &mut Editor, steps: Vec<ToolStep>) -> Result<usize, Error> {
    let n = steps.len();
    if n == 0 {
        return Ok(0);
    }
    let steps = Arc::new(steps);
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        m.atomic("click_edit", |m| {
            for s in steps.iter() {
                modify_plan::run(m, s)?;
            }
            Ok(())
        })
    })))?;
    Ok(n)
}

/// A preview written while the person types: the undo entry it made, taken back before the
/// next one, kept by Enter, dropped by Esc.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub field: String,
    pub entry: Option<u64>,
}

/// Takes the preview back when it is still the last step; the status line stays as it was.
pub fn drop_live(ed: &mut Editor, live: &mut Option<Live>) {
    if let Some(l) = live.take() {
        if l.entry.is_some() && ed.top_entry() == l.entry {
            let status = ed.status.clone();
            ed.drop_last_step();
            ed.status = status;
        }
    }
}

/// Writes `steps` as the preview of `field`, replacing an earlier preview of it.
pub fn preview(ed: &mut Editor, live: &mut Option<Live>, field: &str, steps: Vec<ToolStep>) -> Result<(), Error> {
    drop_live(ed, live);
    if steps.is_empty() {
        return Ok(());
    }
    let before = ed.top_entry();
    run(ed, steps)?;
    let entry = ed.top_entry().filter(|e| Some(*e) != before);
    *live = Some(Live { field: field.to_string(), entry });
    Ok(())
}

/// The selection narrowed to the elements of `table`.
pub fn keep_kind(ed: &mut Editor, table: &str) {
    ed.selection.retain(|s| crate::clip_tools::sel_item(*s).is_some_and(|(t, _)| t == table));
}

/// The text of a typed value in the units the element API reads: lengths in metres from the
/// project units, angles in degrees, numbers with the locale mark; text and levels as typed.
pub fn to_si(kind: &str, text: &str, u: crate::units::Units) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err(crate::tr("click.err.empty", &[]));
    }
    let num = |t: &str| {
        crate::units::parse_field_number(t, crate::units::ui_decimal_mark())
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| crate::tr("click.err.number", &[]))
    };
    match kind {
        "length" => crate::units::parse_edit_length(t, u)
            .filter(|v| v.is_finite())
            .map(fmt_si)
            .ok_or_else(|| crate::tr("units.err.parse", &[])),
        "angle" => num(t.trim_end_matches('\u{b0}').trim()).map(fmt_si),
        "int" => num(t).map(|v| format!("{}", v.round() as i64)),
        "number" => num(t).map(fmt_si),
        _ => Ok(t.to_string()),
    }
}

/// Shortest text that reads back to the same metres (no float noise such as 3.2000000000000002).
fn fmt_si(v: f64) -> String {
    let r = (v * 1e9).round() / 1e9;
    let s = format!("{r}");
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

/// The text of a stored value shown for editing: lengths in the project units, numbers with the
/// mark the field reads, the rest as stored.
pub fn shown(kind: &str, value: &str, u: crate::units::Units) -> String {
    match kind {
        "length" => ddc_model::num_text::parse_stored(value)
            .map_or_else(|| value.to_string(), |v| crate::units::edit_length(v, u)),
        "angle" | "number" => crate::units::field_text(value.to_string()),
        _ => value.to_string(),
    }
}

/// The per-edge slopes of a single footprint roof, degrees; `None` marks a gable edge.
pub fn roof_edges(m: &Model, items: &[(&'static str, i64)]) -> Option<Vec<Option<f64>>> {
    let [("roof", id)] = items else { return None };
    match m.roof(*id).ok()?.kind {
        ddc_model::RoofKind::Footprint { slopes, .. } => Some(slopes),
        _ => None,
    }
}

/// The overhang of each edge of a single footprint roof (None: the roof's) and the roof's overhang, m.
pub fn roof_eaves(m: &Model, items: &[(&'static str, i64)]) -> Option<(Vec<Option<f64>>, f64)> {
    let [("roof", id)] = items else { return None };
    let own = m.roof_edge_overhangs(*id).ok()?;
    Some((own, m.roof(*id).ok()?.overhang))
}

/// The ElemSet step of the per-edge overhangs of one roof (the `overhangs` list of the element API).
pub fn eaves_step(id: i64, eaves: &[Option<f64>]) -> ToolStep {
    match edges_step(id, eaves) {
        ToolStep::ElemSet { table, id, value, scope, .. } => ToolStep::ElemSet { table, id, name: "overhangs".into(), value, scope },
        s => s,
    }
}

/// The ElemSet step of the per-edge slopes of one roof (the `slopes` list of the element API).
pub fn edges_step(id: i64, slopes: &[Option<f64>]) -> ToolStep {
    let list: Vec<serde_json::Value> = slopes
        .iter()
        .map(|s| s.map_or(serde_json::Value::Null, |d| serde_json::json!((d * 1e6).round() / 1e6)))
        .collect();
    ToolStep::ElemSet {
        table: "roof",
        id,
        name: "slopes".into(),
        value: serde_json::Value::Array(list).to_string(),
        scope: TypeScope::Auto,
    }
}

/// A list the bar offers for a value of the element API: the text each option writes and its
/// label, and the option the whole selection holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub name: &'static str,
    /// (value written, label) per option.
    pub options: Vec<(String, String)>,
    /// The option every selected element holds; `None` while they differ or hold one not listed
    /// (a top held by a slab or drawn by the wall's own profile).
    pub current: Option<usize>,
}

/// Join rules of a wall end, the words of the element API's `join_a` and `join_b`.
pub const JOINS: [&str; 4] = ["butt", "miter", "square", "none"];

fn pick(m: &Model, table: &str, ids: &[i64], name: &'static str, options: Vec<(String, String)>) -> Option<Pick> {
    let (_, vals) = api::own_values(m, table, ids, name)?;
    let mut common: Option<Option<String>> = None;
    for v in vals {
        let v = Some(v?);
        common = Some(match common {
            None => v,
            Some(c) if c == v => c,
            Some(_) => None,
        });
    }
    let current = common.flatten().and_then(|c| options.iter().position(|o| o.0 == c));
    Some(Pick { name, options, current })
}

/// The lists of a selection of walls: what the top holds to (its own height, a level above,
/// a roof of their level) and how each end joins. Other selections have none.
pub fn picks(m: &Model, items: &[(&'static str, i64)]) -> Vec<Pick> {
    let ks = kinds(items);
    if let [("stair", _)] = ks.as_slice() {
        return stair_picks(m, items);
    }
    let [("wall", _)] = ks.as_slice() else { return vec![] };
    let ids: Vec<i64> = items.iter().map(|i| i.1).collect();
    let Ok(levels) = modify_plan::levels(m) else { return vec![] };
    // a failed read gives no lists, never shorter ones: a window keeps what it is given
    let Ok(specs) = ids.iter().map(|&id| crate::edit3d::grips::wall_spec(m, id)).collect::<Result<Vec<_>, _>>() else { return vec![] };
    let mut own: Vec<i64> = specs.iter().map(|s| s.level).collect();
    own.sort_unstable();
    own.dedup();
    let floor = levels.iter().filter(|l| own.contains(&l.0)).map(|l| l.2).fold(f64::MIN, f64::max);
    let mut top = vec![("none".to_string(), crate::tr("click.top.none", &[]))];
    top.extend(levels.iter().filter(|l| l.2 > floor + 1e-9).map(|l| (format!("level {}", l.1), l.1.clone())));
    let on_level = |lv: i64| -> Result<Vec<i64>, ddc_model::Error> {
        let mut st = m.sql().prepare_cached("SELECT id FROM roof WHERE level=?1 ORDER BY id")?;
        let rows = st.query_map([lv], |r| r.get::<_, i64>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    let Ok(roofs) = own.iter().map(|&lv| on_level(lv)).collect::<Result<Vec<_>, _>>() else { return vec![] };
    let roofs = roofs.concat();
    top.extend(roofs.into_iter().map(|r| (format!("roof {r}"), crate::tr("click.top.roof", &[("n", r.to_string().as_str())]))));
    let joins = || JOINS.iter().map(|j| (j.to_string(), crate::tr(&format!("click.join.{j}"), &[]))).collect::<Vec<_>>();
    [pick(m, "wall", &ids, "top", top), pick(m, "wall", &ids, "join_a", joins()), pick(m, "wall", &ids, "join_b", joins())]
        .into_iter()
        .flatten()
        .collect()
}

/// Words of the stair run the bar offers: straight, L and U (a spiral is made by `spiral`).
pub const RUNS: [&str; 3] = ["straight", "l", "u"];

/// The lists of a selection of stairs: the run and which edges carry a railing.
fn stair_picks(m: &Model, items: &[(&'static str, i64)]) -> Vec<Pick> {
    let ids: Vec<i64> = items.iter().map(|i| i.1).collect();
    let words = |all: &[&str], name: &dyn Fn(&str) -> String| all.iter().map(|w| (w.to_string(), name(w))).collect::<Vec<_>>();
    [
        pick(m, "stair", &ids, "stair_shape", words(&RUNS, &|w| crate::tr(&format!("click.run.{w}"), &[]))),
        pick(m, "stair", &ids, "railings", words(&crate::elem::fields::stair::RAILING_WORDS, &|w| crate::tr(&format!("click.railings.{w}"), &[]))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The code checks of one selected stair, read again after every change (a live preview too).
pub fn stair_checks(m: &Model, items: &[(&'static str, i64)]) -> Option<(usize, usize, f64, Vec<crate::elem::fields::stair::Check>)> {
    let [("stair", id)] = items else { return None };
    let q = m.stair_quantities(*id).ok()?;
    Some((q.risers, q.treads, q.run_length, crate::elem::fields::stair::checks(m, *id).ok()?))
}

/// The guard checks of the selected railings (one or several), read again after every change.
pub fn railing_checks(m: &Model, items: &[(&'static str, i64)]) -> Option<Vec<crate::elem::fields::stair::Check>> {
    let ids = railing_ids(items)?;
    crate::elem::fields::railing::checks(m, &ids).ok()
}

/// The elements the selected railings follow, when every selected element is a railing on a host.
pub fn railing_hosts(m: &Model, items: &[(&'static str, i64)]) -> Vec<(&'static str, i64)> {
    railing_ids(items).map(|ids| crate::elem::fields::railing::hosts(m, &ids)).unwrap_or_default()
}

fn railing_ids(items: &[(&'static str, i64)]) -> Option<Vec<i64>> {
    (!items.is_empty() && items.iter().all(|i| i.0 == "railing")).then(|| items.iter().map(|i| i.1).collect())
}

/// Selects `hosts`: the action of a railing that follows its host.
pub fn select_hosts(ed: &mut Editor, hosts: &[(&'static str, i64)]) {
    ed.selection = hosts.iter().filter_map(|&(t, id)| crate::section_view::sel_of(t, id)).collect();
}

/// A 10 x 6 m house for pictures of the bar (`--ui-shot`, `click-demo`): four walls (one higher),
/// a room and a gabled roof, then `what` selected: roof, walls, mixed (two walls and the room),
/// wall (the front wall, with a level above).
pub fn demo(ed: &mut Editor, what: &str) -> Result<(), Error> {
    use ddc_model::{LayerSpec, RoofKind, RoofSpec, RoomSpec, WallSpec};
    let (lv, wt) = (ed.level, ed.types.first().map(|t| t.id).ok_or_else(|| Error::Invalid("no wall type".into()))?);
    let m = &mut ed.model;
    let mut walls = vec![];
    for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 6.0)), ((10.0, 6.0), (0.0, 6.0)), ((0.0, 6.0), (0.0, 0.0))] {
        walls.push(m.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })?);
    }
    api::set(m, "wall", walls[1], "height", "3.6", &TypeScope::Auto)?;
    let room = m.add_room(&RoomSpec { level: lv, name: "Living".into(), number: "1".into(), point: (5.0, 3.0), height: 2.75 })?;
    let st = m.add_slab_type("Roof 250", &[LayerSpec { material: "Concrete".into(), thickness: 0.25 }])?;
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level: lv, slab_type: st, offset: 3.0, overhang: 0.5, fascia: 0.2, kind })?;
    ed.reload()?;
    ed.set_mode(crate::wall_tool::Mode::Select);
    ed.selection = match what {
        "roof" => vec![Sel::Ext(crate::editor::structx::ROOF_CODE, roof)],
        "walls" => walls.iter().map(|&w| Sel::Wall(w)).collect(),
        "mixed" => vec![Sel::Wall(walls[0]), Sel::Wall(walls[2]), Sel::Room(room)],
        // the wall editor: one wall, a level above for its top
        "wall" => {
            ed.model.add_level("Level 2", 3.2)?;
            ed.reload()?;
            vec![Sel::Wall(walls[0])]
        }
        // the stair editor: an L stair to a level above, a railing on its left
        "stair" => {
            let top = ed.model.add_level("Level 2", 3.0)?;
            let mut sp = ddc_model::StairSpec::straight(lv, top, (2.0, 1.5), 0.0);
            sp.shape = ddc_model::StairShape::L { left: true, first: None };
            let id = ed.model.add_stair(&sp)?;
            crate::elem::fields::stair::railings_set(&mut ed.model, id, "left")?;
            ed.reload()?;
            vec![Sel::Ext(crate::editor::structx::STAIR_CODE, id)]
        }
        // a door in the first wall
        "door" => {
            let id = ed.model.add_opening(walls[0], &ddc_model::OpeningSpec { along: 4.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() })?;
            ed.reload()?;
            vec![Sel::Opening(id)]
        }
        // a script solid: a tapering shaft in the middle of the house
        "solid" => {
            use ddc_geom::{arc::BulgeRing, math::v2};
            let ring = |r: f64| BulgeRing {
                pts: (0..24).map(|i| 2.0 * std::f64::consts::PI * f64::from(i) / 24.0).map(|a| v2(5.0 + r * a.cos(), 3.0 + r * a.sin())).collect(),
                bulges: vec![0.0; 24],
            };
            let id = ed.model.add_solid(&ddc_model::SolidSpec {
                level: lv,
                name: "shaft".into(),
                void: false,
                material: "Masonry".into(),
                frame: ddc_model::SolidFrame::default(),
                form: ddc_model::SolidForm::Blend { bottom: ring(1.5), top: ring(1.0), height: 4.0 },
                ifc: None,
            })?;
            ed.reload()?;
            vec![Sel::Ext(crate::scene_ids::EXT_SOLID, id)]
        }
        _ => return Err(Error::Invalid("click-demo roof|walls|mixed|wall|stair|door|solid".into())),
    };
    Ok(())
}

#[cfg(all(test, feature = "gui"))]
#[path = "click_words_tests.rs"]
mod words_tests;

#[cfg(test)]
#[path = "click_edit_tests.rs"]
mod tests;
