// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Self-check of the documentation against the model: rooms and openings without a tag, number,
//! mark or dimension, schedules that miss rows, references to views on no sheet, empty sheets
//! and viewports, blank title block cells, levels on no sheet, and drawings that leave the frame
//! or lie on each other. Every finding names its sheet and the command that fixes it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use ddc_model::views_axes::{building_turn, turned};
use ddc_model::{DimRef, Model, TagCat, TagHost, ViewPrim, ViewRef, DSET_FIELD};

use super::dset_blocks::{opening_types, BLOCKS, OPENING_TYPES, TOTAL};
use super::set::{view_drawing, Ctx};
use super::SheetError;

/// Kinds of finding and the command that fixes each, the worst first.
pub const FINDINGS: [(&str, &str); 19] = [
    ("no_sheets", "create_drawing_set"),
    ("empty_sheet", "create_drawing_set"),
    ("empty_view", "place_viewport"),
    ("no_data", "create_drawing_set"),
    ("rows_missing", "create_drawing_set"),
    ("ref_missing", "place_viewport"),
    ("level_missing", "create_drawing_set"),
    ("room_number", "create_drawing_set"),
    ("room_number_twice", "update_elements"),
    ("room_tag", "annotate_plans"),
    ("opening_mark", "create_drawing_set"),
    ("mark_conflict", "update_elements"),
    ("opening_tag", "annotate_plans"),
    ("opening_dim", "annotate_plans"),
    ("outside", "place_viewport"),
    ("overlap", "place_viewport"),
    ("stamp_empty", "create_drawing_set"),
    ("axis_loose", "update_elements"),
    ("build", "render_sheet"),
];

/// Names listed in one finding; the count says how many there are in all.
const NAMED: usize = 12;
type P = (f64, f64);

/// An opening edge and a dimension end are the same place, m.
const SAME: f64 = 0.02;
/// Project fields a title block has to show.
const STAMP: [&str; 3] = ["name", "number", "author"];

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub code: &'static str,
    /// Number of the sheet; empty: the set as a whole.
    pub sheet: String,
    /// What it is about: a level, a schedule, a view.
    pub at: String,
    pub count: usize,
    /// The first of them by name.
    pub names: Vec<String>,
    /// Table and id of the one element it is about, to go to it.
    pub element: Option<(&'static str, i64)>,
}

impl Finding {
    /// The command that fixes it.
    pub fn fix(&self) -> &'static str {
        FINDINGS.iter().find(|f| f.0 == self.code).map_or("", |f| f.1)
    }

    /// The finding in words (catalog `dset.audit.<code>`).
    pub fn words(&self, text: &dyn Fn(&str) -> String) -> String {
        let mut names = self.names.join(", ");
        if self.count > self.names.len() && !self.names.is_empty() {
            names.push_str(", \u{2026}");
        }
        let s = text(&format!("dset.audit.{}", self.code))
            .replace("{n}", &self.count.to_string())
            .replace("{at}", &self.at)
            .replace("{names}", &names);
        match self.sheet.is_empty() {
            true => s,
            false => format!("{}: {s}", self.sheet),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AuditReport {
    pub sheets: usize,
    /// Rooms, doors and windows the plans of the sheets were checked for.
    pub rooms: usize,
    pub openings: usize,
    pub findings: Vec<Finding>,
    /// «sheet: what» is printed empty or unresolved.
    pub unfilled: Vec<String>,
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

fn sql(e: rusqlite::Error) -> SheetError {
    SheetError(e.to_string())
}

/// Tag category and host id; doors and windows share one category.
type Tagged = (u8, i64);

struct Book {
    findings: Vec<Finding>,
}

impl Book {
    fn put(&mut self, code: &'static str, sheet: &str, at: &str, names: Vec<String>) {
        if names.is_empty() {
            return;
        }
        self.findings.push(Finding {
            code,
            sheet: sheet.into(),
            at: at.into(),
            count: names.len(),
            names: names.into_iter().take(NAMED).collect(),
            element: None,
        });
    }
}

/// A door or window in plan.
struct Opening {
    id: i64,
    mark: String,
    kind: String,
    /// Jambs on the wall axis.
    ends: [(f64, f64); 2],
}

fn openings(m: &Model, level: i64) -> Result<Vec<Opening>, SheetError> {
    let mut st = m
        .sql()
        .prepare(
            "SELECT o.id, o.kind, COALESCE((SELECT CAST(value AS TEXT) FROM prop p WHERE p.kind='opening' AND p.ref=o.id AND p.key='mark'),''),
             o.along, o.width, w.ax, w.ay, w.bx, w.by
             FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 AND o.kind IN ('door','window') ORDER BY o.id",
        )
        .map_err(sql)?;
    type Row = (i64, String, String, [f64; 6]);
    let rows: Vec<Row> = st
        .query_map([level], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, [r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?]))
        })
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    Ok(rows
        .into_iter()
        .map(|(id, kind, mark, [along, width, ax, ay, bx, by])| {
            let l = (bx - ax).hypot(by - ay).max(1e-9);
            let at = |t: f64| (ax + (bx - ax) / l * t, ay + (by - ay) / l * t);
            Opening { id, mark: mark.trim().to_string(), kind, ends: [at(along), at(along + width)] }
        })
        .collect())
}

/// Rooms of a level: id, number and name.
fn rooms(m: &Model, level: i64) -> Result<Vec<(i64, String, String)>, SheetError> {
    let mut st = m.sql().prepare("SELECT id, number, name FROM room WHERE level=?1 ORDER BY id").map_err(sql)?;
    let v = st
        .query_map([level], |r| Ok((r.get(0)?, r.get::<_, String>(1)?.trim().to_string(), r.get(2)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    Ok(v)
}

/// Openings a plan's dimensions reach: both jambs at ends of dimensions along the wall, or a
/// model dimension attached to them.
fn dimensioned(m: &Model, level: i64, prims: &[ViewPrim], all: &[Opening]) -> Result<HashSet<i64>, SheetError> {
    // the ends of every dimension and the way it measures; None: both ways
    let mut reach: Vec<(P, Option<P>)> = vec![];
    let mut out = HashSet::new();
    for p in prims {
        match p {
            ViewPrim::Dim { a, b, .. } => {
                let l = (b.0 - a.0).hypot(b.1 - a.1).max(1e-9);
                let u = ((b.0 - a.0) / l, (b.1 - a.1) / l);
                reach.extend([(*a, Some(u)), (*b, Some(u))]);
            }
            ViewPrim::Measure { a, b, .. } => reach.extend([(*a, None), (*b, None)]),
            _ => {}
        }
    }
    for d in m.dims(level).map_err(me)? {
        for r in &d.spec.refs {
            if let DimRef::OpeningEdge { opening, .. } = r {
                out.insert(*opening);
            }
        }
    }
    for o in all {
        let [a, b] = o.ends;
        let l = (b.0 - a.0).hypot(b.1 - a.1).max(1e-9);
        let v = ((b.0 - a.0) / l, (b.1 - a.1) / l);
        let has = |t: P| {
            reach.iter().any(|(q, u)| {
                u.is_none_or(|u| (u.0 * v.1 - u.1 * v.0).abs() < 1e-3) && ((q.0 - t.0) * v.0 + (q.1 - t.1) * v.1).abs() < SAME
            })
        };
        if has(a) && has(b) {
            out.insert(o.id);
        }
    }
    Ok(out)
}

/// How far a wall line or a column may stand from an axis and still be what it marks, m.
const WALL_OFF: f64 = 0.5;
const COLUMN_OFF: f64 = 1.0;

/// Axes along the sides of the building that no wall, curtain wall or beam runs on and no column stands at: the
/// building has moved out from under them and the sheets still show them.
pub fn loose_axes(m: &Model) -> Result<Vec<String>, SheetError> {
    // straight runs as [ax, ay, bx, by, bulge]
    let rows = |q: &str| -> Result<Vec<[f64; 5]>, SheetError> {
        let mut st = m.sql().prepare(q).map_err(sql)?;
        let v = st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])).map_err(sql)?;
        v.collect::<Result<_, _>>().map_err(sql)
    };
    let mut runs = vec![];
    for table in ["wall", "curtain_wall", "beam"] {
        runs.extend(rows(&format!("SELECT ax, ay, bx, by, bulge FROM {table}"))?);
    }
    let mut posts = rows("SELECT x, y, x, y, 0.0 FROM col")?;
    if runs.is_empty() && posts.is_empty() {
        return Ok(vec![]);
    }
    // a turned building is checked along its own sides
    let walls = rows("SELECT ax, ay, bx, by, bulge FROM wall WHERE bulge = 0")?;
    let turn = building_turn(walls.iter().map(|w| ((w[0], w[1]), (w[2], w[3]))));
    for r in runs.iter_mut().chain(&mut posts) {
        let (a, b) = (turned((r[0], r[1]), -turn), turned((r[2], r[3]), -turn));
        (r[0], r[1], r[2], r[3]) = (a.0, a.1, b.0, b.1);
    }
    let mut out = vec![];
    for g in m.grids().map_err(me)? {
        let (a, b) = (turned(g.spec.a, -turn), turned(g.spec.b, -turn));
        // the coordinate that stays the same along the axis
        let k = match () {
            _ if g.spec.bulge != 0.0 => continue,
            _ if (a.0 - b.0).abs() < 0.01 => 0,
            _ if (a.1 - b.1).abs() < 0.01 => 1,
            _ => continue,
        };
        let at = [a.0, a.1][k];
        let near = |v: f64, by: f64| (v - at).abs() <= by;
        // a straight run lies along the axis; an arc holds it where it ends on it or bulges to it
        let holds = |r: &[f64; 5]| {
            let [ax, ay, bx, by, bulge] = *r;
            if bulge == 0.0 {
                return near(r[k], WALL_OFF) && near(r[k + 2], WALL_OFF);
            }
            let crown = [(ax + bx) / 2.0 + (by - ay) * bulge / 2.0, (ay + by) / 2.0 - (bx - ax) * bulge / 2.0];
            [r[k], r[k + 2], crown[k]].into_iter().any(|v| near(v, WALL_OFF))
        };
        if !runs.iter().any(holds) && !posts.iter().any(|c| near(c[k], COLUMN_OFF)) {
            out.push(g.name);
        }
    }
    Ok(out)
}

/// Sheets the check covers when none are named: the drawing set, else every sheet.
fn default_sheets(m: &Model) -> Result<Vec<i64>, SheetError> {
    let all = m.sheets().map_err(me)?;
    let set: Vec<i64> = all.iter().filter(|s| s.1.fields.contains_key(DSET_FIELD)).map(|s| s.0).collect();
    Ok(match set.is_empty() {
        true => all.into_iter().map(|s| s.0).collect(),
        false => set,
    })
}

/// What lies outside, on each other or did not fit on the sheets of `drawn`.
fn layout(book: &mut Book, drawn: &super::DsetReport) {
    for (code, v) in [("outside", &drawn.outside), ("overlap", &drawn.overlaps), ("build", &drawn.warnings)] {
        let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for s in v {
            let (sheet, what) = s.split_once(": ").unwrap_or(("", s.as_str()));
            by.entry(sheet.to_string()).or_default().push(what.to_string());
        }
        for (sheet, names) in by {
            book.put(code, &sheet, "", names);
        }
    }
}

/// The layout of those sheets of `ids` that hold tables and no view: the part of the check that
/// takes no drawing of the model.
pub fn audit_tables(m: &Model, ids: &[i64], ctx: &Ctx) -> Result<Vec<Finding>, SheetError> {
    let mut on = vec![];
    for &id in ids {
        if m.viewports(id).map_err(me)?.is_empty() && !m.schedule_places(id).map_err(me)?.is_empty() {
            on.push(id);
        }
    }
    let mut book = Book { findings: vec![] };
    layout(&mut book, &super::check_set(m, &on, ctx)?);
    Ok(book.findings)
}

/// Checks sheets `ids` (empty: the drawing set, or every sheet) against the model. `progress`
/// hears (done, total) before each sheet and stops the check by returning false.
pub fn audit_set(m: &Model, ids: &[i64], ctx: &Ctx, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<AuditReport, SheetError> {
    let whole = ids.is_empty();
    // a set of the structure or the services alone has no floor plans, sections or elevations
    let floors = !whole || super::scope_of(m)?.is_none_or(|(_, of)| of.iter().any(|d| d == super::DISCIPLINES[0]));
    let ids = match ids.is_empty() {
        true => default_sheets(m)?,
        false => ids.to_vec(),
    };
    let mut book = Book { findings: vec![] };
    let mut rep = AuditReport { sheets: ids.len(), ..Default::default() };
    if ids.is_empty() {
        book.put("no_sheets", "", "", vec![String::new()]);
        rep.findings = book.findings;
        return Ok(rep);
    }
    let levels = m.level_list().map_err(me)?;
    let sets = m.sheet_sets().map_err(me)?;
    // level -> the sheet that has its plan first
    let mut plans: BTreeMap<i64, String> = BTreeMap::new();
    let mut viewed: BTreeSet<i64> = BTreeSet::new();
    // schedule -> sheet of its first part, row ranges on the sheets (None: whole)
    type Parts = (String, Vec<Option<std::ops::Range<usize>>>);
    let mut parts: BTreeMap<String, Parts> = BTreeMap::new();
    let mut blank: BTreeSet<&str> = BTreeSet::new();
    let mut project = m.project_fields().map_err(me)?;
    project.retain(|k, v| super::dset_blocks::given(k, v, ctx.text));
    let refs = super::SheetRefs::load(m)?;
    let cx = Ctx { refs: Some(&refs), ..*ctx };
    let mut drawn = super::DsetReport::default();
    for (k, &id) in ids.iter().enumerate() {
        if !progress(k, ids.len()) {
            return Err(SheetError((ctx.text)("dset.audit.stopped")));
        }
        let mut one = super::check_set(m, &[id], &cx)?;
        drawn.outside.extend(one.outside);
        rep.unfilled.extend(one.unfilled);
        drawn.overlaps.extend(one.overlaps);
        let s = m.sheet(id).map_err(me)?;
        for (table, el, words) in one.unbuilt {
            // a finding of its own, that leads to the element
            let said = format!("{}: {words}", s.number);
            one.warnings.retain(|w| *w != said);
            book.put("build", &s.number, "", vec![words]);
            if let Some(f) = book.findings.last_mut() {
                f.element = Some((table, el));
            }
        }
        drawn.warnings.extend(one.warnings);
        let vps = m.viewports(id).map_err(me)?;
        let places = m.schedule_places(id).map_err(me)?;
        if vps.is_empty() && places.is_empty() && m.legend_places(id).map_err(me)?.is_empty() {
            book.put("empty_sheet", &s.number, "", vec![s.name.clone()]);
        }
        let typical: Vec<i64> = s
            .fields
            .get(ddc_model::DSET_LEVELS)
            .map(|v| v.split(',').filter_map(|t| t.trim().parse().ok()).collect())
            .unwrap_or_default();
        let content = super::Content::of(&s);
        let floor = content.as_ref().is_none_or(|c| *c == super::Content::Floor);
        let mut empty = vec![];
        for (_, v) in &vps {
            let mut d = view_drawing(m, v)?;
            if let Some(c) = &content {
                super::dset_content::show(m, c, &v.view, v.crop, v.scale, &mut d, ctx.text, ctx.units)?;
            }
            if !d.prims.iter().any(|p| super::dset::draws_in(p, v.crop)) {
                empty.push(v.title.clone());
            }
            match v.view {
                ViewRef::View(x) => {
                    viewed.insert(x);
                }
                ViewRef::Plan { level, .. } if floor && v.crop.is_none_or(|_| s.fields.contains_key(DSET_FIELD)) => {
                    for l in std::iter::once(level).chain(typical.iter().copied().filter(|_| typical.contains(&level))) {
                        plans.entry(l).or_insert_with(|| s.number.clone());
                    }
                }
                ViewRef::Plan { .. } | ViewRef::View3d(_) => {}
            }
        }
        book.put("empty_view", &s.number, "", empty);
        for (_, p) in &places {
            let (key, rows) = super::dset::page_key(&p.schedule);
            if let Some(set) = key.strip_prefix("sheet_list:") {
                if !sets.iter().any(|x| x.0.to_string() == set) {
                    book.put("no_data", &s.number, "", vec![(ctx.text)("sheets.paper.sheet_list")]);
                }
                continue;
            }
            parts.entry(key.to_string()).or_insert_with(|| (s.number.clone(), vec![])).1.push(rows);
        }
        let own = super::stamp_cells(&s.standard, &s.paper, s.landscape)?;
        for f in STAMP {
            let cell = super::project_cells(&s.standard).into_iter().find(|c| c.1 == f).map_or(f, |c| c.0);
            let filled = |k: &str| s.fields.get(k).is_some_and(|v| !v.trim().is_empty());
            if own.iter().any(|c| c.key == cell) && !filled(cell) && !filled(f) && project.get(f).is_none_or(|v| v.trim().is_empty()) {
                blank.insert(f);
            }
        }
    }
    // every plan against the rooms and openings of its level
    let mut marks_used = false;
    for (lv, name, _) in levels.iter().filter(|_| floors) {
        if !progress(ids.len(), ids.len()) {
            return Err(SheetError((ctx.text)("dset.audit.stopped")));
        }
        let on = rooms(m, *lv)?;
        let ops = openings(m, *lv)?;
        let Some(sheet) = plans.get(lv) else {
            if whole && (!on.is_empty() || !ops.is_empty()) {
                book.put("level_missing", "", name, vec![name.clone()]);
            }
            continue;
        };
        marks_used = true;
        rep.rooms += on.len();
        rep.openings += ops.len();
        let title = |r: &(i64, String, String)| format!("{} {}", r.1, r.2).trim().to_string();
        let d = super::dset::raw_plan(m, *lv)?;
        let mut tagged: HashSet<Tagged> = HashSet::new();
        for p in &d.prims {
            match p {
                ViewPrim::RoomTag { room, .. } => {
                    tagged.insert((TagCat::Room as u8, *room));
                }
                ViewPrim::Tag { tag } => {
                    let id = match tag.spec.host {
                        TagHost::Room(id) | TagHost::Opening(id) | TagHost::Wall(id) | TagHost::Comp(id) => id,
                    };
                    let cat = if tag.cat == TagCat::Window { TagCat::Door } else { tag.cat };
                    tagged.insert((cat as u8, id));
                }
                _ => {}
            }
        }
        let no_number = on.iter().filter(|r| r.1.is_empty()).map(title).collect();
        book.put("room_number", sheet, name, no_number);
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        on.iter().filter(|r| !r.1.is_empty()).for_each(|r| *seen.entry(&r.1).or_default() += 1);
        let same = seen.into_iter().filter(|(_, n)| *n > 1).map(|(s, _)| s.to_string()).collect();
        book.put("room_number_twice", sheet, name, same);
        book.put("room_tag", sheet, name, on.iter().filter(|r| !tagged.contains(&(TagCat::Room as u8, r.0))).map(title).collect());
        let label = |o: &&Opening| match o.mark.is_empty() {
            true => format!("{} {}", o.kind, o.id),
            false => o.mark.clone(),
        };
        book.put("opening_mark", sheet, name, ops.iter().filter(|o| o.mark.is_empty()).map(|o| label(&o)).collect());
        let loose = ops.iter().filter(|o| !tagged.contains(&(TagCat::Door as u8, o.id))).map(|o| label(&o)).collect();
        book.put("opening_tag", sheet, name, loose);
        let dim = dimensioned(m, *lv, &d.prims, &ops)?;
        let free = ops.iter().filter(|o| !dim.contains(&o.id)).map(|o| label(&o)).collect();
        book.put("opening_dim", sheet, name, free);
    }
    // one mark, two sizes: the schedule and the plan disagree on what it is
    let types = opening_types(m)?;
    let mut sizes: BTreeMap<(bool, &str), usize> = BTreeMap::new();
    types.iter().filter(|t| !t.mark.is_empty()).for_each(|t| *sizes.entry((t.door, t.mark.as_str())).or_default() += 1);
    let clash = sizes.into_iter().filter(|(_, n)| *n > 1).map(|((_, k), _)| k.to_string()).collect();
    book.put("mark_conflict", "", "", clash);
    for (key, (sheet, rows)) in parts {
        let total = key.ends_with(TOTAL);
        let base = key.trim_end_matches(TOTAL);
        let (n, title) = if base == OPENING_TYPES {
            (types.len(), (ctx.text)("dset.sheet.openings"))
        } else if BLOCKS.contains(&base) || base.starts_with(super::dset_services::LISTS) {
            super::dset_blocks::block(m, base, ctx)?.map_or((0, String::new()), |t| (t.rows.len(), t.title))
        } else if base.starts_with("legend:") || base.starts_with(super::assembly::PARTS) || base == super::SHEET_LIST {
            continue;
        } else {
            let t = match base {
                super::dset_area::AREAS => Some(super::dset_area::areas(m, ctx.text, ctx.units)?),
                super::dset_area::FINISHES => Some(super::dset_area::finishes(m, ctx.text, ctx.units)?),
                super::dset_area::AREA_PLAN => Some(super::dset_area::din277(m, ctx.text, ctx.units)?),
                k if k.starts_with(super::dset_area::SCHEME) => super::dset_area::scheme(m, k, ctx.text, ctx.units)?,
                _ => (ctx.schedules)(base).map(|t| super::dset_blocks::without_total(t, ctx)),
            };
            t.map_or((0, base.to_string()), |t| (t.rows.len(), t.title))
        };
        if n == 0 {
            book.put("no_data", &sheet, "", vec![title]);
            continue;
        }
        let n = n + usize::from(total);
        if rows.iter().any(Option::is_none) {
            continue;
        }
        let shown: BTreeSet<usize> = rows.into_iter().flatten().flatten().filter(|r| *r < n).collect();
        let missing: Vec<String> = (0..n).filter(|r| !shown.contains(r)).map(|r| (r + 1).to_string()).collect();
        book.put("rows_missing", &sheet, &title, missing);
    }
    if marks_used {
        let placed = m.view_placements().map_err(me)?;
        let lost = m
            .view_defs()
            .map_err(me)?
            .into_iter()
            .filter(|(id, _)| !viewed.contains(id) && !placed.iter().any(|p| p.view == ViewRef::View(*id)))
            .map(|(_, s)| s.name)
            .collect();
        book.put("ref_missing", "", "", lost);
    }
    book.put("stamp_empty", "", "", blank.into_iter().map(|f| (ctx.text)(&format!("data_export.info.{f}"))).collect());
    layout(&mut book, &drawn);
    book.put("axis_loose", "", "", loose_axes(m)?);
    let rank = |c: &str| FINDINGS.iter().position(|f| f.0 == c).unwrap_or(usize::MAX);
    rep.findings = book.findings;
    rep.findings.sort_by_key(|f| rank(f.code));
    progress(ids.len(), ids.len());
    Ok(rep)
}
