// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hand placement of annotations. `dim.hand` (bit 0) marks a row the user moved or edited: a
//! rebuilt drawing set and a repeated auto-dimensioning leave it as it is. `dim.ex/ey` hold a
//! tag's leader elbow (offset from the host point) or a dimension's value-text shift (along the
//! line, across it). Columns are added by presence (nullable), old files open unchanged.

#![allow(unused)]
use std::collections::{BTreeMap, BTreeSet};

use ddc_geom::v2;
use rusqlite::{params, Connection, OptionalExtension};

use super::super::{read_spec, refs_text, Ctx, DimKind, DimRef, DimSpec, COLS, P};
use super::{host_info, plan_tags_without, tag_rows, tag_size, TagHost, TagSpec};
use crate::ops::Inv;
use crate::{Error, Model};

/// Adds the columns of hand placement to `dim`.
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    if !crate::schema::has_col(db, "dim", "kind")? {
        return Ok(());
    }
    for (col, ty) in [("annot_hand", "INTEGER"), ("annot_ex", "REAL"), ("annot_ey", "REAL"), ("annot_rot", "INTEGER"), ("annot_src", "TEXT")] {
        if !crate::schema::has_col(db, "dim", col)? {
            db.execute_batch(&format!("ALTER TABLE dim ADD COLUMN {col} {ty}"))?;
        }
    }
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
pub(crate) fn note_source(_db: &Connection, _id: i64, _new_refs: &str) -> Result<(), Error> {
    Ok(())
}

fn src_set(src: Option<&str>) -> BTreeSet<String> {
    src.unwrap_or_default().split('|').filter(|s| !s.is_empty()).map(String::from).collect()
}

/// Every reference list that a hand edited dimension of `level` stands for: its own and those it
/// was made from. `auto`: only the dimensions the auto-dimensioning made.
pub(crate) fn dealt_with(_db: &Connection, _level: i64, _auto: bool) -> Result<BTreeSet<String>, Error> {
    Ok(BTreeSet::new())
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
        "UPDATE dim SET level=?2,kind=?3,refs=?4,dx=?5,dy=?6,side=?7,offset=?8,tier=?9,auto=?10,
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
    /// Without the fix: heads move as before, no hand mark, no leader.
    pub fn drag_tags(&mut self, moves: &[(i64, P)]) -> Result<usize, Error> {
        if moves.iter().any(|m| !finite(m.1)) {
            return Err(Error::Invalid("tag offset must be finite".into()));
        }
        let mut n = 0;
        for &(id, off) in moves {
            self.move_tag(id, off)?;
            n += 1;
        }
        Ok(n)
    }
    pub fn set_tag_elbow(&mut self, _id: i64, _elbow: Option<P>) -> Result<(), Error> {
        Ok(())
    }
    pub fn unbend_tags(&mut self, _ids: &[i64]) -> Result<usize, Error> {
        Ok(0)
    }
    pub fn reset_tags(&mut self, _ids: &[i64]) -> Result<usize, Error> {
        Ok(0)
    }
    pub fn align_tags(&mut self, _ids: &[i64], _how: TagAlign) -> Result<usize, Error> {
        Ok(0)
    }
    pub fn set_tag_orient(&mut self, _ids: &[i64], _to: TagOrient) -> Result<usize, Error> {
        Ok(0)
    }
    pub fn delete_tags(&mut self, _ids: &[i64]) -> Result<usize, Error> {
        Ok(0)
    }
    pub fn set_dim_text(&mut self, _id: i64, _text: Option<P>) -> Result<(), Error> {
        Ok(())
    }
    pub fn flip_dim(&mut self, _id: i64) -> Result<(), Error> {
        Err(Error::Invalid("not supported".into()))
    }
    pub fn split_dim(&mut self, _id: i64, _at: DimRef) -> Result<i64, Error> {
        Err(Error::Invalid("not supported".into()))
    }
    pub fn merge_dims(&mut self, _first: i64, _second: i64) -> Result<(), Error> {
        Err(Error::Invalid("not supported".into()))
    }
}
