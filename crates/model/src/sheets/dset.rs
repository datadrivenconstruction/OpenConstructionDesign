// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing set as data: sheets with stable keys (sheet field `dset`), section and elevation
//! views to ensure (matched by kind and name), viewports, schedule parts and levels to tag.
//! Applying a plan again updates the sheets of the earlier run in place (same ids): one undo step.

use std::collections::BTreeSet;

use rusqlite::types::Value;

use super::*;
use crate::{AnnoShape, AnnoView, GridSpec, SectionSpec, TagCat, TagSpec, View3dSpec};

/// Sheet field holding the stable key of a generated sheet.
pub const DSET_FIELD: &str = "dset";
/// Sheet field of a typical floor plan: the ids of the levels it stands for, comma separated;
/// their floor levels are marked on the plan.
pub const DSET_LEVELS: &str = "dset_levels";
/// Sheet field naming the pen set the sheet draws with; empty or missing: its title block's own.
/// A drawing set run never carries it over from the old sheet: the run's choice stands.
pub const PENS_FIELD: &str = "pens";
/// Sheet field saying what part of a level its plan shows (site, roof, ceiling, structure or
/// one building service); missing: the floor plan itself.
pub const DSET_CONTENT: &str = "dset_content";
/// Field of the cover holding the stage and disciplines the set was made for, so a later run
/// that names none makes the same set.
pub const DSET_SCOPE: &str = "dset_scope";
/// Set on a copy of a generated sheet: it draws as its source, and a later run leaves it alone.
pub const DSET_COPY: &str = "dset_copy";
/// Token in a schedule key, replaced by the id of the drawing set's sheet set.
pub const DSET_SET: &str = "{set}";

/// Sheet field marking that the run records what it placed on the sheet, and the prefix of the
/// records: `dset_at:<viewport>` holds the centre the run gave it.
const DSET_AT: &str = "dset_at";
/// The same for schedules: `dset_tab:<place>` holds the corner the run gave a table.
const DSET_TAB: &str = "dset_tab";

/// The sheet field recording the line a run gave the section or elevation `s`, and its value: a
/// view that no longer matches its record was moved by hand.
pub fn dset_line(s: &SectionSpec) -> (String, String) {
    (format!("dset_line:{:?}:{}", s.kind, s.name), format!("{:?}", (s.a, s.b, s.depth, s.far_clip, &s.steps)))
}

/// What a generated viewport shows: a level plan or the n-th view of `DsetPlan::views`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DsetRef {
    Plan { level: i64, cut: f64 },
    Def(usize),
    /// The n-th 3D view of `DsetPlan::views3d`.
    View3d(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DsetViewport {
    pub view: DsetRef,
    pub scale: f64,
    /// Centre on the sheet, mm from the lower left corner.
    pub center: (f64, f64),
    /// Model box the viewport shows (as `ViewportDef::crop`); None: the whole view.
    pub crop: Option<[f64; 4]>,
    pub title: String,
}

/// `key` as a sheet stores it: rooms, doors and windows of a set list the building and say so.
fn said_levels(key: &str) -> String {
    let at = key.find(['#', '@']).unwrap_or(key.len());
    match &key[..at] {
        "rooms" | "doors" | "windows" => format!("{}~all{}", &key[..at], &key[at..]),
        _ => key.to_string(),
    }
}

/// A schedule part: `key` as on the sheet (`doors@0-24` for rows 0..24), `pos` its top left,
/// `max_h` the column height, mm (0: up to the frame).
#[derive(Clone, Debug, PartialEq)]
pub struct DsetSchedule {
    pub key: String,
    pub pos: (f64, f64),
    pub max_h: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DsetSheet {
    /// Stable across runs: `cover`, `plan:<level>`, `sections:1`, `schedules:2`, ...
    pub key: String,
    pub def: SheetDef,
    pub viewports: Vec<DsetViewport>,
    pub schedules: Vec<DsetSchedule>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DsetPlan {
    pub set_name: String,
    pub views: Vec<SectionSpec>,
    /// 3D views to ensure, matched by name: one already there keeps its camera and style.
    pub views3d: Vec<View3dSpec>,
    pub sheets: Vec<DsetSheet>,
    /// Tags the set moves clear of the sheet's texts and marks, by host.
    pub tags: Vec<TagSpec>,
    /// The revision the sheets are issued with; a sheet whose last revision has this mark
    /// keeps it, so a second run does not issue it twice.
    pub issue: Option<Revision>,
}

/// Mark prefixes of doors and windows in the drawings' language (`D1`, `W1`; GOST 21.501
/// uses its own letters); an opening without a mark gets the prefix and its type's number.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkPrefix {
    pub door: String,
    pub window: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DsetApplied {
    pub sheets: Vec<i64>,
    pub set: i64,
    pub views: Vec<i64>,
    /// Sheets of an earlier run the plan no longer has.
    pub removed: usize,
    /// Views, viewports and drawings placed by hand that the run left as they were.
    pub kept: usize,
}

impl Model {
    /// Sheets made by an earlier drawing set: (id, stable key), in sheet order.
    pub fn drawing_set_sheets(&self) -> Result<Vec<(i64, String)>, Error> {
        Ok(self
            .sheets()?
            .into_iter()
            .filter(|(_, s)| !s.fields.contains_key(DSET_COPY))
            .filter_map(|(id, s)| s.fields.get(DSET_FIELD).map(|k| (id, k.clone())))
            .collect())
    }

    /// Writes a drawing set plan as one undo step; see the module note. A step, not a
    /// transaction: it runs inside an AI plan's or a command's own `atomic`.
    pub fn apply_drawing_set(&mut self, p: &DsetPlan) -> Result<DsetApplied, Error> {
        self.step(|m| apply(m, p)).map(|(v, _)| v)
    }

    /// [`Model::tag_for_drawings`], with the axes only when `axes` is on: a model whose axes
    /// were removed on purpose keeps none.
    pub fn tag_for_drawings_with(&mut self, levels: &[i64], prefix: &MarkPrefix, axes: bool) -> Result<usize, Error> {
        self.step(|m| {
            m.number_rooms(levels)?;
            m.mark_by_type(levels, prefix)?;
            if axes {
                m.add_auto_grids(levels)?;
            }
            let mut n = 0;
            for &lv in levels {
                for cat in [TagCat::Room, TagCat::Door, TagCat::Window] {
                    n += m.tag_all(lv, &[cat], false)?.len();
                }
            }
            Ok(n)
        })
        .map(|(n, _)| n)
    }

    /// Tags for drawings on `levels`: rooms first, so door and window tags keep clear of them;
    /// tags already there stay. Rooms without a number are numbered ([`Model::number_rooms`]),
    /// doors and windows without a mark are marked by type ([`Model::mark_by_type`]), and a model
    /// with no axes gets them ([`Model::add_auto_grids`]), so no tag goes out blank and the plans
    /// carry axis bubbles. One undo step (none when nothing is new), nestable as above; the
    /// count of new tags.
    pub fn tag_for_drawings(
        &mut self,
        levels: &[i64],
        prefix: &MarkPrefix,
    ) -> Result<usize, Error> {
        self.tag_for_drawings_with(levels, prefix, true)
    }
}

fn apply(m: &mut Model, p: &DsetPlan) -> Result<DsetApplied, Error> {
    let mut out = DsetApplied::default();
    let have = m.view_defs()?;
    let mut made = vec![];
    for spec in &p.views {
        let found = have
            .iter()
            .find(|(_, s)| s.kind == spec.kind && s.name == spec.name);
        made.push(found.is_none_or(|(_, s)| s != spec));
        let id = match found {
            Some((id, s)) => {
                if s != spec {
                    m.update_view_def(*id, spec)?;
                }
                *id
            }
            None => m.add_view_def(spec)?,
        };
        out.views.push(id);
    }
    let mut views3d = vec![];
    for spec in &p.views3d {
        let found = m.view3ds()?.into_iter().find(|(_, s)| s.name == spec.name);
        views3d.push(match found {
            Some((id, mut s)) => {
                // what it leaves out follows the model; how it is turned stays the person's
                if (&s.hidden, &s.categories) != (&spec.hidden, &spec.categories) {
                    (s.hidden, s.categories) = (spec.hidden.clone(), spec.categories.clone());
                    m.update_view3d(id, &s)?;
                }
                id
            }
            None => m.add_view3d(spec)?,
        });
    }
    let old: Vec<(i64, SheetDef)> = m
        .sheets()?
        .into_iter()
        .filter(|(_, s)| s.fields.contains_key(DSET_FIELD) && !s.fields.contains_key(DSET_COPY))
        .collect();
    // numbers of sheets the run leaves alone (added by hand, copies): a set sheet steps past them
    let mut taken: BTreeSet<String> = m
        .sheets()?
        .into_iter()
        .filter(|(id, _)| !old.iter().any(|o| o.0 == *id))
        .map(|(_, s)| s.number)
        .collect();
    let planned: BTreeSet<&str> = p.sheets.iter().map(|s| s.def.number.as_str()).collect();
    // numbers may move between sheets of the set: park them first
    for (id, s) in &old {
        let mut t = s.clone();
        t.number = format!("~dset~{id}");
        m.update_sheet(*id, &t)?;
    }
    for sh in &p.sheets {
        let mut def = sh.def.clone();
        def.fields.insert(DSET_FIELD.into(), sh.key.clone());
        if taken.contains(&def.number) {
            while taken.contains(&def.number) || planned.contains(def.number.as_str()) {
                def.number = crate::increment_number(&def.number);
            }
            taken.insert(def.number.clone());
        }
        let prev = old
            .iter()
            .find(|(id, s)| s.fields.get(DSET_FIELD) == Some(&sh.key) && !out.sheets.contains(id));
        let id = match prev {
            Some((id, s)) => {
                // a stamp value typed by hand on the sheet stays where the plan has none
                for (k, v) in s.fields.iter().filter(|(k, _)| ![DSET_LEVELS, PENS_FIELD, DSET_CONTENT, DSET_SCOPE, "document_lang"].contains(&k.as_str())) {
                    let e = def.fields.entry(k.clone()).or_default();
                    if e.is_empty() {
                        e.clone_from(v);
                    }
                }
                m.update_sheet(*id, &def)?;
                *id
            }
            None => m.add_sheet(&def)?,
        };
        out.sheets.push(id);
    }
    for (id, _) in &old {
        if !out.sheets.contains(id) {
            m.delete_sheet(*id)?;
            out.removed += 1;
        }
    }
    let sets = m.sheet_sets()?;
    out.set = match sets.into_iter().find(|s| s.1 == p.set_name) {
        Some((id, ..)) => {
            m.update_sheet_set(id, &p.set_name, &out.sheets)?;
            id
        }
        None => m.add_sheet_set(&p.set_name, &out.sheets)?,
    };
    for (sh, &id) in p.sheets.iter().zip(&out.sheets) {
        out.kept += place_views(m, id, sh, &out.views, &views3d, None)?;
        let mut def = m.sheet(id)?;
        let mut changed = false;
        for v in &sh.viewports {
            let DsetRef::Def(i) = v.view else { continue };
            let Some(spec) = p.views.get(i) else { continue };
            let (key, line) = dset_line(spec);
            if made[i] {
                changed |= def.fields.insert(key, line.clone()) != Some(line);
            } else if def.fields.get(&key).is_some_and(|r| *r != line) {
                out.kept += 1;
            }
        }
        if changed {
            m.update_sheet(id, &def)?;
        }
        out.kept += place_schedules(m, id, sh, out.set)?;
    }
    // the set reads in plan order after any sheet drawn by hand
    let mut order: Vec<i64> = m
        .sheets()?
        .into_iter()
        .map(|s| s.0)
        .filter(|i| !out.sheets.contains(i))
        .collect();
    order.extend(&out.sheets);
    m.reorder_sheets(&order)?;
    m.place_tags(&p.tags)?;
    if let Some(rev) = &p.issue {
        let mut due = vec![];
        for &id in &out.sheets {
            let last = m.sheet_revision_rows(id)?.pop();
            let issued = last.is_some_and(|l| match rev.mark.trim() {
                "" => l.date == rev.date && l.description == rev.description,
                mark => l.mark == mark,
            });
            if !issued {
                due.push(id);
            }
        }
        if !due.is_empty() {
            m.issue_revision(&due, rev)?;
        }
    }
    Ok(out)
}

/// An opening's type for marking: kind and size to the millimetre.
type OpeningType = (String, i64, i64, i64);

/// Openings on `levels`: id, type, mark ("" when none).
fn openings_on(m: &Model, levels: &[i64]) -> Result<Vec<(i64, OpeningType, String)>, Error> {
    let mut st = m.db.prepare(
        "SELECT o.id, o.kind, o.width, o.height, o.sill, \
         (SELECT CAST(value AS TEXT) FROM prop WHERE kind='opening' AND ref=o.id AND key='mark') \
         FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 ORDER BY o.id",
    )?;
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let mut out = vec![];
    for &lv in levels {
        let rows = st.query_map([lv], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        for row in rows {
            let (id, kind, w, h, sill, mark) = row?;
            let mark = mark.unwrap_or_default().trim().to_string();
            out.push((id, (kind, mm(w), mm(h), mm(sill)), mark));
        }
    }
    Ok(out)
}

impl Model {
    /// Doors and windows on `levels` without a mark: what [`Model::mark_by_type`] would mark.
    pub fn unmarked_openings(&self, levels: &[i64]) -> Result<usize, Error> {
        Ok(openings_on(self, levels)?
            .iter()
            .filter(|o| o.2.is_empty())
            .count())
    }

    /// Rooms on `levels` without a number: what [`Model::number_rooms`] would number.
    pub fn unnumbered_rooms(&self, levels: &[i64]) -> Result<usize, Error> {
        let mut n = 0;
        for &lv in levels {
            let k: i64 = self.db.query_row("SELECT count(*) FROM room WHERE level=?1 AND TRIM(number)=''", [lv], |r| r.get(0))?;
            n += k as usize;
        }
        Ok(n)
    }

    /// Numbers the rooms on `levels` that have none: the storey, counted from the level nearest
    /// to zero, and two digits (101, 102, ... on the ground floor, 201 above it, 001 in the
    /// basement), three digits on a storey of a hundred rooms or more; the first number no room
    /// uses, so no tag prints a "?". One operation; the count numbered.
    pub fn number_rooms(&mut self, levels: &[i64]) -> Result<usize, Error> {
        let mut used: BTreeSet<String> = {
            let mut st = self.db.prepare("SELECT number FROM room")?;
            let v = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            v.into_iter().map(|s| s.trim().to_string()).collect()
        };
        let mut heights = vec![];
        for &lv in levels {
            let z: f64 = self.db.query_row("SELECT elevation FROM level WHERE id=?1", [lv], |r| r.get(0))?;
            heights.push(z);
        }
        let ground = heights
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map_or(0, |(i, _)| i as i64);
        let mut set: Vec<(i64, String)> = vec![];
        for (k, &lv) in levels.iter().enumerate() {
            let mut st = self.db.prepare("SELECT id FROM room WHERE level=?1 AND TRIM(number)='' ORDER BY id")?;
            let ids = st.query_map([lv], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
            let storey = match k as i64 - ground {
                up if up >= 0 => (up + 1).to_string(),
                -1 => "0".to_string(),
                down => (down + 1).to_string(),
            };
            let digits = if ids.len() >= 100 { 3 } else { 2 };
            let mut n = 0;
            for id in ids {
                let number = loop {
                    n += 1;
                    let s = format!("{storey}{n:0digits$}");
                    if used.insert(s.clone()) {
                        break s;
                    }
                };
                set.push((id, number));
            }
        }
        if set.is_empty() {
            return Ok(0);
        }
        self.op("room_number", |db| {
            let mut inv = Inv::default();
            for (id, number) in &set {
                inv = inv.restore(db, "room", "id", *id)?;
                db.execute("UPDATE room SET number=?2 WHERE id=?1", params![id, number])?;
            }
            Ok((set.len(), set[0].0, inv))
        })
    }

    /// Axes for a model that has none, so the plans of a drawing set carry axis bubbles: a line
    /// through every straight wall line of `levels` that runs along x or y and is long enough
    /// (2 m of wall on it, half a metre for the outermost), numbered 1, 2, ... left to right and A, B, ...
    /// bottom to top, 2.5 m past the walls. Columns get lines too where no wall line is within a
    /// metre. A model with axes, or with no such wall, is left
    /// alone. One operation; the count added.
    pub fn add_auto_grids(&mut self, levels: &[i64]) -> Result<usize, Error> {
        if crate::datum::has_grids(&self.db)? {
            return Ok(0);
        }
        let mut walls: Vec<[f64; 4]> = vec![];
        for &lv in levels {
            let mut st = self
                .db
                .prepare("SELECT ax, ay, bx, by FROM wall WHERE level=?1 AND bulge=0 ORDER BY id")?;
            let v = st
                .query_map([lv], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?
                .collect::<Result<Vec<[f64; 4]>, _>>()?;
            walls.extend(v);
        }
        let mut posts: Vec<(f64, f64)> = vec![];
        for &lv in levels {
            let mut st = self.db.prepare("SELECT x, y FROM col WHERE level=?1 ORDER BY id")?;
            let v = st.query_map([lv], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<(f64, f64)>, _>>()?;
            posts.extend(v);
        }
        // a building turned on its plot gets axes along its own sides
        let turn = crate::views_axes::building_turn(walls.iter().map(|w| ((w[0], w[1]), (w[2], w[3]))));
        if turn != 0.0 {
            let own = |x: f64, y: f64| crate::views_axes::turned((x, y), -turn);
            for w in &mut walls {
                let (a, b) = (own(w[0], w[1]), own(w[2], w[3]));
                *w = [a.0, a.1, b.0, b.1];
            }
            for p in &mut posts {
                *p = own(p.0, p.1);
            }
        }
        let spots: Vec<[f64; 4]> = posts.iter().map(|p| [p.0, p.1, p.0, p.1]).collect();
        let Some(bb) = walls.iter().chain(&spots).fold(None, |b: Option<[f64; 4]>, w| {
            let b = b.unwrap_or([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY]);
            Some([b[0].min(w[0]).min(w[2]), b[1].min(w[1]).min(w[3]), b[2].max(w[0]).max(w[2]), b[3].max(w[1]).max(w[3])])
        }) else {
            return Ok(0);
        };
        const OVER: f64 = 2.5;
        let along_y: Vec<(f64, f64)> = walls
            .iter()
            .filter(|w| (w[0] - w[2]).abs() < 0.01 && (w[1] - w[3]).abs() > 0.01)
            .map(|w| ((w[0] + w[2]) / 2.0, (w[1] - w[3]).abs()))
            .collect();
        let along_x: Vec<(f64, f64)> = walls
            .iter()
            .filter(|w| (w[1] - w[3]).abs() < 0.01 && (w[0] - w[2]).abs() > 0.01)
            .map(|w| ((w[1] + w[3]) / 2.0, (w[0] - w[2]).abs()))
            .collect();
        // walls askew to each other have no frame to stand in
        if turn != 0.0 && (along_x.is_empty() || along_y.is_empty()) {
            return Ok(0);
        }
        let mut specs = vec![];
        let (xs, ys): (Vec<f64>, Vec<f64>) = posts.into_iter().unzip();
        for (k, x) in with_posts(axis_lines(&along_y), &xs).into_iter().enumerate() {
            specs.push(GridSpec::line(&(k + 1).to_string(), (x, bb[1] - OVER), (x, bb[3] + OVER)));
        }
        let mut name = String::new();
        for y in with_posts(axis_lines(&along_x), &ys) {
            name = if name.is_empty() { "A".into() } else { ddc_geom::datum::next_name(&name).unwrap_or_else(|| format!("{name}-1")) };
            specs.push(GridSpec::line(&name, (bb[0] - OVER, y), (bb[2] + OVER, y)));
        }
        if specs.is_empty() {
            return Ok(0);
        }
        for s in &mut specs {
            (s.a, s.b) = (crate::views_axes::turned(s.a, turn), crate::views_axes::turned(s.b, turn));
        }
        let n = specs.len();
        self.step(|m| {
            for s in &specs {
                m.add_grid(s)?;
            }
            Ok(n)
        })
        .map(|(n, _)| n)
    }

    /// Marks doors and windows on `levels` that have none, by type (kind and size): a type
    /// some opening already marks with one mark keeps it, others get the prefix and the next
    /// number no opening of the model uses ("D3"). One operation; the count marked.
    pub fn mark_by_type(&mut self, levels: &[i64], prefix: &MarkPrefix) -> Result<usize, Error> {
        let ops = openings_on(self, levels)?;
        if ops.iter().all(|o| !o.2.is_empty()) {
            return Ok(0);
        }
        let used: BTreeSet<String> = {
            let mut st = self.db.prepare(
                "SELECT CAST(value AS TEXT) FROM prop WHERE kind='opening' AND key='mark'",
            )?;
            let v = st
                .query_map([], |r| r.get::<_, Option<String>>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            v.into_iter()
                .flatten()
                .map(|s| s.trim().to_string())
                .collect()
        };
        let mut by_type: BTreeMap<&OpeningType, BTreeSet<&str>> = BTreeMap::new();
        for (_, t, mark) in &ops {
            let e = by_type.entry(t).or_default();
            if !mark.is_empty() {
                e.insert(mark.as_str());
            }
        }
        let mut taken = used;
        let mut mark_of: BTreeMap<&OpeningType, String> = BTreeMap::new();
        // types in a fixed order (kind, then size), so the same model numbers alike
        for (t, marks) in &by_type {
            if !ops.iter().any(|o| &o.1 == *t && o.2.is_empty()) {
                continue;
            }
            let mark = match marks.iter().next() {
                Some(m) if marks.len() == 1 => m.to_string(),
                _ => {
                    let p = if t.0 == "door" {
                        &prefix.door
                    } else {
                        &prefix.window
                    };
                    let n = (1..)
                        .find(|n| !taken.contains(&format!("{p}{n}")))
                        .unwrap_or(1);
                    format!("{p}{n}")
                }
            };
            taken.insert(mark.clone());
            mark_of.insert(*t, mark);
        }
        let marks: Vec<(i64, String)> = ops
            .iter()
            .filter(|o| o.2.is_empty())
            .filter_map(|o| mark_of.get(&o.1).map(|m| (o.0, m.clone())))
            .collect();
        self.op("tag_mark", |db| {
            let mut inv = Inv::default();
            for (id, mark) in &marks {
                inv = inv.sql(
                    "DELETE FROM prop WHERE kind='opening' AND ref=?1 AND key='mark'",
                    vec![Value::Integer(*id)],
                );
                db.execute(
                    "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) \
                     VALUES ('opening',?1,'mark',?2,'')",
                    params![id, mark],
                )?;
            }
            Ok((marks.len(), marks[0].0, inv))
        })
    }
}

/// `lines` and the lines through columns at `at` that stand a metre or more from every one of
/// them (closer, two axis bubbles would cover each other). Ascending.
fn with_posts(mut lines: Vec<f64>, at: &[f64]) -> Vec<f64> {
    let room = 20usize.saturating_sub(lines.len());
    let posts: Vec<(f64, f64)> = at.iter().filter(|p| lines.iter().all(|l| (*l - **p).abs() >= 1.0)).map(|p| (*p, 2.0)).collect();
    lines.extend(axis_lines(&posts).into_iter().take(room));
    lines.sort_by(f64::total_cmp);
    lines
}

/// Positions of the axes through wall lines `(position, length)`: lines within 0.15 m are one,
/// at the length-weighted position; a line stays with 2 m of wall on it, the outermost of its
/// side with half a metre, at most 20 by weight. Ascending.
fn axis_lines(lines: &[(f64, f64)]) -> Vec<f64> {
    let mut v: Vec<(f64, f64)> = lines.to_vec();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    // (weighted sum, weight, first position)
    let mut groups: Vec<(f64, f64, f64)> = vec![];
    for (p, w) in v {
        match groups.last_mut() {
            Some(g) if p - g.2 < 0.15 => {
                g.0 += p * w;
                g.1 += w;
            }
            _ => groups.push((p * w, w, p)),
        }
    }
    let last = groups.len().saturating_sub(1);
    let mut keep: Vec<(usize, f64, f64)> = groups
        .iter()
        .enumerate()
        .filter(|(i, g)| g.1 >= 2.0 || ((*i == 0 || *i == last) && g.1 >= 0.5))
        .map(|(i, g)| (i, g.1, g.0 / g.1))
        .collect();
    if keep.len() > 20 {
        keep.sort_by(|a, b| (b.0 == 0 || b.0 == last).cmp(&(a.0 == 0 || a.0 == last)).then(b.1.total_cmp(&a.1)));
        keep.truncate(20);
    }
    let mut out: Vec<f64> = keep.into_iter().map(|k| k.2).collect();
    out.sort_by(f64::total_cmp);
    out
}

/// A position as a record holds it.
fn at(c: (f64, f64)) -> String {
    format!("{:?} {:?}", c.0, c.1)
}

/// The schedules of set sheet `id`: placed as planned, but a table moved by hand keeps its place
/// and one added by hand is left alone. Returns how many the hand kept.
fn place_schedules(m: &mut Model, id: i64, sh: &DsetSheet, set: i64) -> Result<usize, Error> {
    let mut sheet = m.sheet(id)?;
    let before = sheet.fields.clone();
    // a sheet of an earlier version has no records: all its tables are the run's
    let recorded = before.contains_key(DSET_TAB);
    let record_of = |pid: i64| format!("{DSET_TAB}:{pid}");
    // the parts of one table differ in their rows only
    let table = |k: &str| k.split('@').next().unwrap_or(k).to_string();
    let (mut mine, mut kept) = (vec![], 0);
    for (pid, p) in m.schedule_places(id)? {
        let ran = before.get(&record_of(pid)).is_some_and(|r| r.split('|').nth(1) == Some(table(&p.schedule).as_str()));
        if recorded && !ran {
            kept += 1;
            continue;
        }
        let max_h = m.schedule_split(pid)?.max_h;
        mine.push((pid, p.schedule, p.pos, max_h));
    }
    let moved: Vec<(&str, (f64, f64))> = mine
        .iter()
        .filter_map(|h| before.get(&record_of(h.0)).filter(|r| r.split('|').next() != Some(at(h.2).as_str())).map(|r| (r.as_str(), h.2)))
        .collect();
    let mut want = vec![];
    let mut parts: BTreeMap<String, usize> = BTreeMap::new();
    for s in &sh.schedules {
        let key = said_levels(&s.key.replace(DSET_SET, &set.to_string()));
        // a split table has several parts: each keeps its own place
        let n = parts.entry(table(&key)).or_insert(0);
        let part = format!("|{}|{n}", table(&key));
        *n += 1;
        let (pos, record) = match moved.iter().find(|x| x.0.ends_with(&part)) {
            Some(&(record, pos)) => {
                kept += 1;
                (pos, record.to_string())
            }
            None => (s.pos, format!("{}{part}", at(s.pos))),
        };
        want.push((key, pos, s.max_h, record));
    }
    // placed again they would get new ids, and a set already as asked would read as changed
    let same = mine.iter().map(|h| (&h.1, h.2, h.3)).eq(want.iter().map(|w| (&w.0, w.1, w.2)));
    let mut ids: Vec<i64> = mine.iter().map(|h| h.0).collect();
    if !same {
        for pid in ids.drain(..) {
            m.delete_schedule_place(pid)?;
        }
        for (key, pos, max_h, _) in &want {
            let pid = m.add_schedule_place(&SchedulePlace { sheet: id, schedule: key.clone(), pos: *pos })?;
            if *max_h > 0.0 {
                m.set_schedule_split(pid, ScheduleSplit { max_h: *max_h, gap: DEFAULT_COLUMN_GAP })?;
            }
            ids.push(pid);
        }
    }
    for h in &mine {
        sheet.fields.remove(&record_of(h.0));
    }
    sheet.fields.insert(DSET_TAB.into(), "1".into());
    for (pid, w) in ids.iter().zip(want) {
        sheet.fields.insert(record_of(*pid), w.3);
    }
    if sheet.fields != before {
        m.update_sheet(id, &sheet)?;
    }
    Ok(kept)
}

/// Viewports of an earlier run are updated in order (their ids stay); extras go, new ones add.
/// A dependent view placed by hand is not one of them: it keeps its place and region. Neither
/// is a viewport the run did not record ([`DSET_AT`]), and a place, scale or crop given by hand
/// stays while it shows the same view. Returns how many the hand kept.
fn place_views(m: &mut Model, id: i64, sh: &DsetSheet, views: &[i64], views3d: &[i64], extra: Option<ViewportDef>) -> Result<usize, Error> {
    let mut sheet = m.sheet(id)?;
    let before = sheet.fields.clone();
    // a sheet of an earlier version has no records: all its viewports are the run's
    let recorded = before.contains_key(DSET_AT);
    let key_of = |vid: i64| format!("{DSET_AT}:{vid}");
    let mut old = vec![];
    let mut kept = 0;
    for v in m.viewports(id)? {
        if m.viewport_dependent(v.0)?.is_some() {
            continue;
        }
        let ran = before.get(&key_of(v.0)).is_some_and(|r| r.split('|').nth(1) == Some(format!("{:?}", v.1.view).as_str()));
        if recorded && !ran {
            kept += 1;
            continue;
        }
        old.push(v);
    }
    let mut defs: Vec<ViewportDef> = vec![];
    for v in &sh.viewports {
        let view = match v.view {
            DsetRef::Plan { level, cut } => ViewRef::Plan { level, cut },
            DsetRef::Def(i) => ViewRef::View(
                *views
                    .get(i)
                    .ok_or_else(|| Error::Invalid(format!("drawing set: no view {i}")))?,
            ),
            DsetRef::View3d(i) => ViewRef::View3d(
                *views3d
                    .get(i)
                    .ok_or_else(|| Error::Invalid(format!("drawing set: no 3D view {i}")))?,
            ),
        };
        defs.push(ViewportDef {
            sheet: id,
            view,
            scale: v.scale,
            center: v.center,
            crop: v.crop,
            title: v.title.clone(),
        });
    }
    defs.extend(extra.map(|e| ViewportDef { sheet: id, ..e }));
    sheet.fields.insert(DSET_AT.into(), "1".into());
    for (k, def) in defs.iter().enumerate() {
        let mut def = def.clone();
        // what the run gave: place, view, scale, crop
        let mut said = [at(def.center), format!("{:?}", def.view), format!("{:?}", def.scale), format!("{:?}", def.crop)];
        let vid = match old.get(k) {
            Some((vid, d)) => {
                if let Some(r) = before.get(&key_of(*vid)).filter(|_| d.view == def.view) {
                    let was: Vec<&str> = r.split('|').collect();
                    // differs from what the run gave: given by hand
                    let hand = |i: usize, now: String| was.get(i).filter(|w| **w != now).map(|w| w.to_string());
                    let (place, scale, crop) = (hand(0, at(d.center)), hand(2, format!("{:?}", d.scale)), hand(3, format!("{:?}", d.crop)));
                    if place.is_some() || scale.is_some() || crop.is_some() {
                        kept += 1;
                    }
                    if let Some(w) = place {
                        def.center = d.center;
                        said[0] = w;
                    }
                    if let Some(w) = scale {
                        def.scale = d.scale;
                        said[2] = w;
                    }
                    if let Some(w) = crop {
                        def.crop = d.crop;
                        said[3] = w;
                    }
                }
                if *d != def {
                    m.update_viewport(*vid, &def)?;
                }
                *vid
            }
            None => m.add_viewport(&def)?,
        };
        sheet.fields.insert(key_of(vid), said.join("|"));
    }
    for (vid, _) in old.iter().skip(defs.len()) {
        m.delete_viewport(*vid)?;
        sheet.fields.remove(&key_of(*vid));
    }
    if sheet.fields != before {
        m.update_sheet(id, &sheet)?;
    }
    Ok(kept)
}

/// Sheet field holding the key of the elements an assembly sheet was made for.
pub const ASSEMBLY_FIELD: &str = "assembly";

impl Model {
    /// The assembly sheet of the elements named by `key`, as one undo step: `views` are ensured
    /// (matched by kind and name), `dims` are the dimensions of each of those views (replacing
    /// the ones an earlier run made; their text is sized for 1:`scale`), the sheet is the one that carries `key` in its field
    /// [`ASSEMBLY_FIELD`], updated in place, or a new one numbered next. The sheets of a
    /// drawing set are left alone. Returns the sheet.
    pub fn apply_assembly_sheet(
        &mut self,
        key: &str,
        scale: f64,
        views: &[SectionSpec],
        dims: &[(usize, AnnoShape)],
        sh: &DsetSheet,
        iso: Option<(&View3dSpec, (f64, f64), &str)>,
    ) -> Result<i64, Error> {
        if key.trim().is_empty() {
            return Err(Error::Invalid("assembly sheet: no elements".into()));
        }
        self.step(|m| apply_assembly(m, key, scale, views, dims, sh, iso)).map(|(v, _)| v)
    }
}

fn apply_assembly(
    m: &mut Model,
    key: &str,
    scale: f64,
    views: &[SectionSpec],
    dims: &[(usize, AnnoShape)],
    sh: &DsetSheet,
    iso: Option<(&View3dSpec, (f64, f64), &str)>,
) -> Result<i64, Error> {
    let have = m.view_defs()?;
    let mut ids = vec![];
    for spec in views {
        let found = have.iter().find(|(_, s)| s.kind == spec.kind && s.name == spec.name);
        let id = match found {
            Some((id, s)) => {
                if s != spec {
                    m.update_view_def(*id, spec)?;
                }
                *id
            }
            None => m.add_view_def(spec)?,
        };
        ids.push(id);
    }
    for (k, &id) in ids.iter().enumerate() {
        let view = AnnoView::Section(id);
        m.set_anno_scale(view, scale)?;
        let old: Vec<i64> = m.annos(view)?.into_iter().map(|a| a.id).collect();
        if !old.is_empty() {
            m.delete_annos(&old)?;
        }
        for (_, shape) in dims.iter().filter(|d| d.0 == k) {
            m.add_anno(view, shape, None, None)?;
        }
    }
    let mut def = sh.def.clone();
    def.fields.insert(ASSEMBLY_FIELD.into(), key.to_string());
    let prev = m
        .sheets()?
        .into_iter()
        .find(|(_, s)| s.fields.get(ASSEMBLY_FIELD).map(String::as_str) == Some(key));
    let id = match prev {
        Some((id, s)) => {
            def.number = s.number.clone();
            for (k, v) in s.fields.iter().filter(|(k, _)| k.as_str() != ASSEMBLY_FIELD) {
                let e = def.fields.entry(k.clone()).or_default();
                if e.is_empty() {
                    e.clone_from(v);
                }
            }
            m.update_sheet(id, &def)?;
            id
        }
        None => {
            if def.number.trim().is_empty() {
                def.number = m.next_sheet_number()?;
            }
            m.add_sheet(&def)?
        }
    };
    let extra = match iso {
        Some((spec, center, title)) => {
            let at = m.view3ds()?.into_iter().find(|(_, s)| s.name == spec.name);
            let v3 = match at {
                Some((v3, s)) => {
                    if s != *spec {
                        m.update_view3d(v3, spec)?;
                    }
                    v3
                }
                None => m.add_view3d(spec)?,
            };
            Some(ViewportDef { sheet: id, view: ViewRef::View3d(v3), scale, center, crop: None, title: title.to_string() })
        }
        None => None,
    };
    place_views(m, id, sh, &ids, &[], extra)?;
    for (sid, _) in m.schedule_places(id)? {
        m.delete_schedule_place(sid)?;
    }
    for s in &sh.schedules {
        let pid = m.add_schedule_place(&SchedulePlace { sheet: id, schedule: said_levels(&s.key), pos: s.pos })?;
        if s.max_h > 0.0 {
            m.set_schedule_split(pid, ScheduleSplit { max_h: s.max_h, gap: DEFAULT_COLUMN_GAP })?;
        }
    }
    Ok(id)
}
