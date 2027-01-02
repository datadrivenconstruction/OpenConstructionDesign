// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hand placement of annotations. `dim.hand` (bit 0) marks a row the user moved or edited: a
//! rebuilt drawing set and a repeated auto-dimensioning leave it as it is. `dim.ex/ey` hold a
//! tag's leader elbow (offset from the host point) or a dimension's value-text shift (along the
//! line, across it). Columns are added by presence (nullable), old files open unchanged.

use std::collections::{BTreeMap, BTreeSet};

use ddc_geom::v2;
use rusqlite::{params, Connection, OptionalExtension};

use super::super::{read_spec, refs_text, Ctx, DimGeom, DimKind, DimRef, DimSpec, COLS, P};
use super::tag_types::Types;
use super::{host_info, plan_tags_without, tag_rows, tag_size, tag_views, TagHost, TagSpec};
use crate::ops::Inv;
use crate::{Error, Model};

/// Adds the columns of hand placement to `dim`.
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    if !crate::schema::has_col(db, "dim", "kind")? {
        return Ok(());
    }
    for (col, ty) in [("annot_hand", "INTEGER"), ("annot_ex", "REAL"), ("annot_ey", "REAL"), ("annot_rot", "INTEGER"), ("annot_src", "TEXT"), ("annot_style", "INTEGER")] {
        if !crate::schema::has_col(db, "dim", col)? {
            db.execute_batch(&format!("ALTER TABLE dim ADD COLUMN {col} {ty}"))?;
        }
    }
    super::tag_types_migrate(db)?;
    // a trigger, so that every way a hand row arrives (edit, redo, paste) makes the claim
    let claim = format!("BEGIN {}; END", claim_sql());
    let when = "WHEN NEW.kind<>'tag' AND COALESCE(NEW.annot_hand,0)&1=1";
    db.execute_batch(&format!(
        "CREATE TRIGGER IF NOT EXISTS dim_hand_new AFTER INSERT ON dim {when} {claim};
         CREATE TRIGGER IF NOT EXISTS dim_hand_set AFTER UPDATE OF annot_hand ON dim {when} {claim};"
    ))?;
    Ok(())
}

fn claim_sql() -> String {
    let v = crate::schema::HAND_READER;
    format!("UPDATE meta SET value={v} WHERE key='min_reader' AND CAST(value AS INTEGER)<{v}")
}

/// Claims [`crate::schema::HAND_READER`] for a file that already holds hand edited dimensions.
pub(crate) fn claim(db: &Connection) -> Result<(), Error> {
    db.execute(
        &format!("{} AND EXISTS(SELECT 1 FROM dim WHERE kind<>'tag' AND COALESCE(annot_hand,0)&1=1)", claim_sql()),
        [],
    )?;
    Ok(())
}

/// Tags placed by hand, every level.
pub(super) fn hand_ids(db: &Connection) -> Result<BTreeSet<i64>, Error> {
    let mut st = db.prepare_cached("SELECT id FROM dim WHERE kind='tag' AND COALESCE(annot_hand,0)&1=1")?;
    let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// By tag id: placed by hand, elbow offset, orientation.
pub(super) fn extras(db: &Connection, level: i64) -> Result<BTreeMap<i64, (bool, Option<P>, TagOrient)>, Error> {
    let mut st = db.prepare_cached(
        "SELECT id, COALESCE(annot_hand,0), annot_ex, annot_ey, COALESCE(annot_rot,0) FROM dim WHERE kind='tag' AND level=?1",
    )?;
    let rows = st.query_map([level], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, Option<f64>>(2)?,
            r.get::<_, Option<f64>>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (id, hand, ex, ey, rot) = row?;
        out.insert(id, (hand & 1 == 1, ex.zip(ey), TagOrient::of(rot)));
    }
    Ok(out)
}

impl DimSpec {
    /// Both are linear dimensions of one line by what is written in them.
    pub fn on_line_of(&self, o: &DimSpec) -> bool {
        self.kind == DimKind::Linear
            && o.kind == DimKind::Linear
            && self.level == o.level
            && (self.side < 0.0) == (o.side < 0.0)
            && (self.offset - o.offset).abs() <= 1e-9
            && self.tier == o.tier
            && (self.dir.0 - o.dir.0).abs() <= 1e-9
            && (self.dir.1 - o.dir.1).abs() <= 1e-9
            && self.refs.get(2) == o.refs.get(2)
    }
}

/// How the text of a tag stands: level, along the element it tags, or upright.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TagOrient {
    #[default]
    Horizontal,
    Along,
    Vertical,
}

impl TagOrient {
    pub(super) fn of(code: i64) -> Self {
        match code {
            1 => Self::Along,
            2 => Self::Vertical,
            _ => Self::Horizontal,
        }
    }
    fn code(self) -> i64 {
        match self {
            Self::Horizontal => 0,
            Self::Along => 1,
            Self::Vertical => 2,
        }
    }
    /// Angle of the text, rad, counter-clockwise, kept readable (between -90 and 90 degrees);
    /// `along` is the direction of the host element.
    pub fn angle(self, along: ddc_geom::V2) -> f64 {
        match self {
            Self::Horizontal => 0.0,
            Self::Vertical => std::f64::consts::FRAC_PI_2,
            Self::Along => {
                let a = along.y.atan2(along.x);
                let h = std::f64::consts::FRAC_PI_2;
                if a > h + 1e-9 {
                    a - std::f64::consts::PI
                } else if a <= -h + 1e-9 {
                    a + std::f64::consts::PI
                } else {
                    a
                }
            }
        }
    }
}

/// How tags line up on their heads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagAlign {
    Left,
    Right,
    Top,
    Bottom,
    CenterX,
    CenterY,
}

fn finite(p: P) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

fn spec_of(db: &Connection, id: i64) -> Result<DimSpec, Error> {
    let row = db
        .query_row(
            &format!("SELECT {COLS} FROM dim WHERE id=?1 AND kind<>'tag'"),
            [id],
            read_spec,
        )
        .optional()?;
    row.and_then(|r| r.1)
        .ok_or_else(|| Error::Invalid(format!("no such dimension {id}")))
}

/// Writes a whole spec into row `id`; the row counts as edited by hand, its text shift is dropped.
/// A dimension whose references change keeps the references it was made with in `dim.src`
/// ('|' between them), so that a repeated auto-dimensioning knows it has been dealt with and does
/// not make the same chain again beside the edited one.
pub(crate) fn note_source(db: &Connection, id: i64, new_refs: &str) -> Result<(), Error> {
    let row: Option<(String, Option<String>)> = db
        .query_row("SELECT refs, annot_src FROM dim WHERE id=?1 AND kind='linear'", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((old, src)) = row.filter(|r| r.0 != new_refs) else {
        return Ok(());
    };
    let mut set = src_set(src.as_deref());
    set.insert(old);
    db.execute("UPDATE dim SET annot_src=?2 WHERE id=?1", params![id, set.into_iter().collect::<Vec<_>>().join("|")])?;
    Ok(())
}

fn src_set(src: Option<&str>) -> BTreeSet<String> {
    src.unwrap_or_default().split('|').filter(|s| !s.is_empty()).map(String::from).collect()
}

/// Every reference list that a hand edited dimension of `level` stands for: its own and those it
/// was made from. `auto`: only the dimensions the auto-dimensioning made.
pub(crate) fn dealt_with(db: &Connection, level: i64, auto: i64) -> Result<BTreeSet<String>, Error> {
    let mut st = db.prepare(
        "SELECT refs, annot_src FROM dim WHERE level=?1 AND auto=?2 AND kind='linear' AND COALESCE(annot_hand,0)&1=1",
    )?;
    let rows = st.query_map(params![level, auto], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
    let mut out = BTreeSet::new();
    for row in rows {
        let (refs, src) = row?;
        out.insert(refs);
        out.extend(src_set(src.as_deref()));
    }
    Ok(out)
}

/// `second` is taken into `first`: what `second` stood for stays dealt with.
fn absorb_source(db: &Connection, first: i64, second: i64) -> Result<(), Error> {
    let row: Option<(String, Option<String>)> = db
        .query_row("SELECT refs, annot_src FROM dim WHERE id=?1", [second], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((refs, src)) = row else { return Ok(()) };
    let own: Option<String> = db.query_row("SELECT annot_src FROM dim WHERE id=?1", [first], |r| r.get(0))?;
    let mut set = src_set(own.as_deref());
    set.extend(src_set(src.as_deref()));
    set.insert(refs);
    db.execute("UPDATE dim SET annot_src=?2 WHERE id=?1", params![first, set.into_iter().collect::<Vec<_>>().join("|")])?;
    Ok(())
}

fn write_spec(db: &Connection, id: i64, s: &DimSpec) -> Result<(), Error> {
    note_source(db, id, &refs_text(&s.refs))?;
    db.execute(
        "UPDATE dim SET level=?2,kind=?3,refs=?4,dx=?5,dy=?6,side=?7,offset=?8,tier=?9,auto=CASE WHEN ?10=1 THEN max(auto,1) ELSE 0 END,
         annot_hand=COALESCE(annot_hand,0)|1,annot_ex=NULL,annot_ey=NULL WHERE id=?1",
        params![
            id,
            s.level,
            s.kind.code(),
            refs_text(&s.refs),
            s.dir.0,
            s.dir.1,
            s.side,
            s.offset,
            s.tier,
            s.auto as i64
        ],
    )?;
    Ok(())
}

impl Model {
    /// Heads of tags moved by hand (offset from the host point), one operation. A tag whose
    /// head leaves its host gets a leader. The tags count as hand placed: a rebuilt drawing
    /// set leaves them. The count of tags that changed.
    pub fn drag_tags(&mut self, moves: &[(i64, P)]) -> Result<usize, Error> {
        if moves.iter().any(|m| !finite(m.1)) {
            return Err(Error::Invalid("tag offset must be finite".into()));
        }
        let all: BTreeMap<i64, TagSpec> = tag_rows(&self.db, None)?.into_iter().collect();
        let by_hand = hand_ids(&self.db)?;
        let mut rows: Vec<(i64, P, bool)> = vec![];
        let mut types = Types::load(&self.db)?;
        types.expect(moves.iter().filter_map(|m| Some((m.0, all.get(&m.0)?.host))), &[]);
        {
            let mut cx = Ctx {
                db: &self.db,
                walls: BTreeMap::new(),
            };
            for &(id, off) in moves {
                let spec = all
                    .get(&id)
                    .ok_or_else(|| Error::Invalid(format!("no such tag {id}")))?;
                let mut info = host_info(&mut cx, spec.host)?
                    .ok_or_else(|| Error::Invalid(format!("tag {id}: its element is gone")))?;
                types.fill(&mut cx, spec.host, types.of_tag(id), &mut info)?;
                let (w, h) = tag_size(info.cat, &info.text);
                let leader = off.0.abs() > w / 2.0 || off.1.abs() > h / 2.0;
                if spec.offset == off && spec.leader == leader && by_hand.contains(&id) {
                    continue;
                }
                rows.push((id, off, leader));
            }
        }
        if rows.is_empty() {
            return Ok(0);
        }
        self.op("tag_drag", |db| {
            let mut inv = Inv::default();
            for (id, off, leader) in &rows {
                inv = inv.restore(db, "dim", "id", *id)?;
                db.execute(
                    "UPDATE dim SET dx=?2, dy=?3, side=?4, annot_hand=COALESCE(annot_hand,0)|1 WHERE id=?1 AND kind='tag'",
                    params![id, off.0, off.1, if *leader { 1.0 } else { 0.0 }],
                )?;
            }
            Ok((rows.len(), rows[0].0, inv))
        })
    }

    /// The hand offset of row `id` as stored (an elbow or a text shift); `None`: no such row.
    fn hand_pair(&self, id: i64, kind: &str) -> Result<Option<Option<P>>, Error> {
        let sql = format!("SELECT annot_ex, annot_ey FROM dim WHERE id=?1 AND {kind}");
        let row: Option<(Option<f64>, Option<f64>)> =
            self.db.query_row(&sql, [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        Ok(row.map(|(x, y)| x.zip(y)))
    }

    /// Bends the leader of tag `id` at `elbow` (offset from the host point); `None` straightens
    /// it. A bent leader is drawn, so the tag gets one.
    pub fn set_tag_elbow(&mut self, id: i64, elbow: Option<P>) -> Result<(), Error> {
        if elbow.is_some_and(|e| !finite(e)) {
            return Err(Error::Invalid("tag elbow must be finite".into()));
        }
        if self.hand_pair(id, "kind='tag'")? == Some(elbow) {
            return Ok(());
        }
        self.op("tag_elbow", |db| {
            let inv = Inv::default().restore(db, "dim", "id", id)?;
            let n = db.execute(
                "UPDATE dim SET annot_ex=?2, annot_ey=?3, annot_hand=COALESCE(annot_hand,0)|1,
                 side=CASE WHEN ?2 IS NULL THEN side ELSE 1.0 END WHERE id=?1 AND kind='tag'",
                params![id, elbow.map(|e| e.0), elbow.map(|e| e.1)],
            )?;
            if n == 0 {
                return Err(Error::Invalid(format!("no such tag {id}")));
            }
            Ok(((), id, inv))
        })
    }

    /// Straightens the leaders of several tags in one operation; the count that had an elbow.
    pub fn unbend_tags(&mut self, ids: &[i64]) -> Result<usize, Error> {
        let bent: Vec<i64> = {
            let mut st = self.db.prepare_cached("SELECT id FROM dim WHERE kind='tag' AND annot_ex IS NOT NULL")?;
            let all: BTreeSet<i64> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            ids.iter().copied().filter(|i| all.contains(i)).collect()
        };
        if bent.is_empty() {
            return Ok(0);
        }
        self.op("tag_elbow", |db| {
            let mut inv = Inv::default();
            for id in &bent {
                inv = inv.restore(db, "dim", "id", *id)?;
                db.execute("UPDATE dim SET annot_ex=NULL, annot_ey=NULL, annot_hand=COALESCE(annot_hand,0)|1 WHERE id=?1", [id])?;
            }
            Ok((bent.len(), bent[0], inv))
        })
    }

    /// Puts tags back to the place the program chooses: no hand mark, no elbow, the first
    /// free spot beside the host. One operation; the count of tags placed again.
    pub fn reset_tags(&mut self, ids: &[i64]) -> Result<usize, Error> {
        let all: BTreeMap<i64, TagSpec> = tag_rows(&self.db, None)?.into_iter().collect();
        // by level and, of level-less tags, by section
        let mut by_level: BTreeMap<(i64, Option<i64>), Vec<(i64, TagHost)>> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for id in ids {
            if let Some(s) = all.get(id).filter(|_| seen.insert(*id)) {
                by_level.entry((s.level, tag_views::view_of(&self.db, *id)?)).or_default().push((*id, s.host));
            }
        }
        let mut rows: Vec<(i64, TagSpec)> = vec![];
        for ((lv, view), list) in &by_level {
            let skip: BTreeSet<i64> = list.iter().map(|x| x.0).collect();
            let hosts: Vec<TagHost> = list.iter().map(|x| x.1).collect();
            let specs = match view {
                Some(v) => tag_views::plan(self, *v, &self.section_untagged(*v)?, &hosts, false, &skip)?,
                None => plan_tags_without(self, *lv, &hosts, false, &skip)?,
            };
            rows.extend(list.iter().map(|x| x.0).zip(specs));
        }
        // a tag already where the program puts it is not an edit
        let by_hand = hand_ids(&self.db)?;
        rows.retain(|(id, s)| {
            by_hand.contains(id) || all.get(id).is_none_or(|o| o.offset != s.offset || o.leader != s.leader)
        });
        if rows.is_empty() {
            return Ok(0);
        }
        self.op("tag_reset", |db| {
            let mut inv = Inv::default();
            for (id, s) in &rows {
                inv = inv.restore(db, "dim", "id", *id)?;
                db.execute(
                    "UPDATE dim SET dx=?2, dy=?3, side=?4, annot_hand=0, annot_ex=NULL, annot_ey=NULL WHERE id=?1 AND kind='tag'",
                    params![id, s.offset.0, s.offset.1, if s.leader { 1.0 } else { 0.0 }],
                )?;
            }
            Ok((rows.len(), rows[0].0, inv))
        })
    }

    /// Lines the tags `ids` up on their heads (edge or centre of their boxes), one operation.
    /// The count of tags that moved; fewer than two tags: nothing.
    pub fn align_tags(&mut self, ids: &[i64], how: TagAlign) -> Result<usize, Error> {
        let all: BTreeMap<i64, TagSpec> = tag_rows(&self.db, None)?.into_iter().collect();
        // (id, host point, head, box size)
        let mut items: Vec<(i64, ddc_geom::V2, ddc_geom::V2, (f64, f64))> = vec![];
        let mut types = Types::load(&self.db)?;
        types.expect(ids.iter().filter_map(|id| Some((*id, all.get(id)?.host))), &[]);
        // host points of section tags, by section
        let mut drawn: BTreeMap<i64, BTreeMap<i64, P>> = BTreeMap::new();
        {
            let mut cx = Ctx {
                db: &self.db,
                walls: BTreeMap::new(),
            };
            let mut seen = BTreeSet::new();
            for id in ids {
                let Some(spec) = all.get(id).filter(|_| seen.insert(*id)) else {
                    continue;
                };
                let view = tag_views::view_of(&self.db, *id)?;
                if let Some(mut i) = host_info(&mut cx, spec.host)? {
                    types.fill(&mut cx, spec.host, types.of_tag(*id), &mut i)?;
                    if let Some(v) = view {
                        if let std::collections::btree_map::Entry::Vacant(e) = drawn.entry(v) {
                            let tags = self.section_tags(v, &self.section_untagged(v)?)?;
                            e.insert(tags.into_iter().map(|t| (t.id, t.anchor)).collect());
                        }
                        let Some(a) = drawn.get(&v).and_then(|d| d.get(id)) else { continue };
                        i.anchor = v2(a.0, a.1);
                    }
                    let head = i.anchor + v2(spec.offset.0, spec.offset.1);
                    items.push((*id, i.anchor, head, tag_size(i.cat, &i.text)));
                }
            }
        }
        if items.len() < 2 {
            return Ok(0);
        }
        let n = items.len() as f64;
        let moves: Vec<(i64, P)> = items
            .iter()
            .map(|&(id, anchor, head, (w, h))| {
                let to = match how {
                    TagAlign::Left => {
                        let edge = items.iter().map(|i| i.2.x - i.3 .0 / 2.0).fold(f64::INFINITY, f64::min);
                        v2(edge + w / 2.0, head.y)
                    }
                    TagAlign::Right => {
                        let edge = items.iter().map(|i| i.2.x + i.3 .0 / 2.0).fold(f64::NEG_INFINITY, f64::max);
                        v2(edge - w / 2.0, head.y)
                    }
                    TagAlign::Bottom => {
                        let edge = items.iter().map(|i| i.2.y - i.3 .1 / 2.0).fold(f64::INFINITY, f64::min);
                        v2(head.x, edge + h / 2.0)
                    }
                    TagAlign::Top => {
                        let edge = items.iter().map(|i| i.2.y + i.3 .1 / 2.0).fold(f64::NEG_INFINITY, f64::max);
                        v2(head.x, edge - h / 2.0)
                    }
                    TagAlign::CenterX => v2(items.iter().map(|i| i.2.x).sum::<f64>() / n, head.y),
                    TagAlign::CenterY => v2(head.x, items.iter().map(|i| i.2.y).sum::<f64>() / n),
                };
                (id, (to.x - anchor.x, to.y - anchor.y))
            })
            .collect();
        self.drag_tags(&moves)
    }

    /// Sets how the text of the tags `ids` stands, one operation; the count that changed.
    pub fn set_tag_orient(&mut self, ids: &[i64], to: TagOrient) -> Result<usize, Error> {
        let ids: BTreeSet<i64> = {
            let mut st = self.db.prepare_cached("SELECT id FROM dim WHERE kind='tag' AND COALESCE(annot_rot,0)<>?1")?;
            let other: BTreeSet<i64> = st.query_map([to.code()], |r| r.get(0))?.collect::<Result<_, _>>()?;
            ids.iter().copied().filter(|i| other.contains(i)).collect()
        };
        if ids.is_empty() {
            return Ok(0);
        }
        self.op("tag_orient", |db| {
            let mut inv = Inv::default();
            for id in &ids {
                inv = inv.restore(db, "dim", "id", *id)?;
                db.execute("UPDATE dim SET annot_rot=?2 WHERE id=?1", params![id, to.code()])?;
            }
            Ok((ids.len(), *ids.iter().next().unwrap_or(&0), inv))
        })
    }

    /// Deletes several tags in one operation (one undo step); the count deleted.
    pub fn delete_tags(&mut self, ids: &[i64]) -> Result<usize, Error> {
        let all: BTreeSet<i64> = tag_rows(&self.db, None)?.into_iter().map(|t| t.0).collect();
        let ids: BTreeSet<i64> = ids.iter().copied().filter(|i| all.contains(i)).collect();
        if ids.is_empty() {
            return Ok(0);
        }
        self.op("tag_delete", |db| {
            let mut inv = Inv::default();
            for id in &ids {
                inv = inv.restore(db, "dim", "id", *id)?;
                db.execute("DELETE FROM dim WHERE id=?1 AND kind='tag'", [id])?;
            }
            Ok((ids.len(), *ids.iter().next().unwrap_or(&0), inv))
        })
    }

    /// Shifts the value text of dimension `id` from its place on the line (along the line,
    /// across it, in m); `None` puts it back. The value stays bound to the geometry.
    pub fn set_dim_text(&mut self, id: i64, text: Option<P>) -> Result<(), Error> {
        if text.is_some_and(|t| !finite(t)) {
            return Err(Error::Invalid("dimension text shift must be finite".into()));
        }
        if self.hand_pair(id, "kind<>'tag'")? == Some(text) {
            return Ok(());
        }
        self.op("dim_text", |db| {
            let inv = Inv::default().restore(db, "dim", "id", id)?;
            let n = db.execute(
                "UPDATE dim SET annot_ex=?2, annot_ey=?3, annot_hand=COALESCE(annot_hand,0)|1 WHERE id=?1 AND kind<>'tag'",
                params![id, text.map(|t| t.0), text.map(|t| t.1)],
            )?;
            if n == 0 {
                return Err(Error::Invalid(format!("no such dimension {id}")));
            }
            Ok(((), id, inv))
        })
    }

    /// Puts the dimension line on the other side of the measured points.
    pub fn flip_dim(&mut self, id: i64) -> Result<(), Error> {
        let mut s = spec_of(&self.db, id)?;
        s.side = if s.side < 0.0 { 1.0 } else { -1.0 };
        self.update_dim(id, &s)
    }

    /// Adds a witness point to a linear dimension: `id` is cut at `at` into two dimensions that
    /// share it and keep the line of the original. The id of the second one.
    pub fn split_dim(&mut self, id: i64, at: DimRef) -> Result<i64, Error> {
        let s = spec_of(&self.db, id)?;
        let [a, b, ..] = s.refs[..] else {
            return Err(Error::Invalid("only a linear dimension takes another point".into()));
        };
        if s.kind != DimKind::Linear {
            return Err(Error::Invalid("only a linear dimension takes another point".into()));
        }
        let pt = |m: &Model, r: &DimRef| -> Result<ddc_geom::V2, Error> {
            m.dim_ref_point(r)?
                .map(|p| v2(p.0, p.1))
                .ok_or_else(|| Error::Invalid("dimension references missing elements".into()))
        };
        let (pa, pb, pc) = (pt(self, &a)?, pt(self, &b)?, pt(self, &at)?);
        let dir = if s.dir == (0.0, 0.0) { pb - pa } else { v2(s.dir.0, s.dir.1) };
        let len = dir.len();
        if !(len > 1e-9) {
            return Err(Error::Invalid("the dimension has no length".into()));
        }
        let dir = dir * (1.0 / len);
        let span = (pb - pa).dot(dir);
        let t = (pc - pa).dot(dir);
        if !(span.abs() > 1e-9) || !((t / span) > 1e-6 && (t / span) < 1.0 - 1e-6) {
            return Err(Error::Invalid("the point lies outside the dimension".into()));
        }
        // the line stays where it is: both pieces hang on the reference that carried it
        let sg = if s.side < 0.0 { -1.0 } else { 1.0 };
        let n = v2(-dir.y * sg, dir.x * sg);
        let far = s.refs.get(2).copied().unwrap_or(if (pa - pb).dot(n) >= 0.0 { a } else { b });
        let piece = |x: DimRef, y: DimRef| DimSpec {
            refs: vec![x, y, far],
            dir: (dir.x, dir.y),
            ..s.clone()
        };
        let (s1, s2) = (piece(a, at), piece(at, b));
        self.op("dim_split", |db| {
            let inv = Inv::default().restore(db, "dim", "id", id)?;
            write_spec(db, id, &s1)?;
            let nid = super::super::insert(db, &s2)?;
            db.execute("UPDATE dim SET annot_hand=1, (annot_src,auto,annot_style)=(SELECT annot_src, auto, annot_style FROM dim WHERE id=?1) WHERE id=?2", [id, nid])?;
            Ok((nid, nid, Inv::default().delete("dim", "id", nid).then(inv)))
        })
    }

    /// Removes a witness point: two linear dimensions of one line that share a reference become
    /// one (`first` keeps its id, `second` goes). Dimensions of different lines are refused.
    pub fn merge_dims(&mut self, first: i64, second: i64) -> Result<(), Error> {
        let (s1, s2) = (spec_of(&self.db, first)?, spec_of(&self.db, second)?);
        let bad = |m: &str| Err(Error::Invalid(m.into()));
        if first == second || s1.kind != DimKind::Linear || s2.kind != DimKind::Linear {
            return bad("two different linear dimensions are needed");
        }
        let (g1, g2) = {
            let mut cx = Ctx::new(&self.db);
            (cx.resolve(&s1)?, cx.resolve(&s2)?)
        };
        let drawn = g1.as_ref().zip(g2.as_ref()).is_some_and(|(a, b)| super::super::one_line((&s1, a), (&s2, b)));
        if !drawn && !s1.on_line_of(&s2) {
            return bad("the dimensions are not on one line");
        }
        let ((a1, b1), (a2, b2)) = (
            (s1.refs.first().copied(), s1.refs.get(1).copied()),
            (s2.refs.first().copied(), s2.refs.get(1).copied()),
        );
        let (Some(a1), Some(b1), Some(a2), Some(b2)) = (a1, b1, a2, b2) else {
            return bad("the dimensions have no points");
        };
        let ends = if b1 == a2 {
            (a1, b2)
        } else if a1 == b2 {
            (a2, b1)
        } else if a1 == a2 {
            (b1, b2)
        } else if b1 == b2 {
            (a1, a2)
        } else {
            return bad("the dimensions share no point");
        };
        let mut m = s1.clone();
        m.refs = vec![ends.0, ends.1];
        m.refs.extend(s1.refs.get(2).copied());
        // the point that carried the line may be the one that goes: the line stays all the same
        if let Some(DimGeom::Linear(l)) = &g1 {
            let after = Ctx::new(&self.db).resolve(&m)?;
            if after.is_some_and(|g| !super::super::one_line((&s1, &DimGeom::Linear(*l)), (&m, &g))) {
                m.dir = (l.dir.x, l.dir.y);
                m.refs.truncate(2);
                m.refs.push(if (l.a - l.b).dot(l.n) >= 0.0 { a1 } else { b1 });
            }
        }
        self.op("dim_merge", |db| {
            let mut inv = Inv::default().restore(db, "dim", "id", first)?;
            inv = inv.restore(db, "dim", "id", second)?;
            write_spec(db, first, &m)?;
            absorb_source(db, first, second)?;
            db.execute("DELETE FROM dim WHERE id=?1", [second])?;
            Ok(((), first, inv))
        })
    }
}
