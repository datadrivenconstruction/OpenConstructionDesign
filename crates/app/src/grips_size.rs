// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Size grips of a column section and a pad footing: a side is dragged, the centre stays, so the
//! opposite side follows. A column takes its size from its type, and other members may share that
//! type: the column moves to a type of the new size, found or copied, and the old one is not touched.

use crate::grips::{Grip, Kind, Role};
use crate::temp_dims::TempDim;
use ddc_geom::{v2, V2};
use ddc_model::{Error, FootingSpec, MemberShape, Model, TypeKind, TypeRef};
use std::f64::consts::FRAC_PI_2;

/// Smallest side, m.
const MIN_SIZE: f64 = 0.01;

/// The new size of an element, with its plan place for the preview.
#[derive(Clone, Debug, PartialEq)]
pub enum SizeChange {
    Column(i64, MemberShape, Place),
    Footing(i64, FootingSpec, Place),
}

/// Centre, turn and the sizes along the two local axes; a round section has one size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    c: V2,
    turn: f64,
    size: [f64; 2],
    round: bool,
}

impl Place {
    fn dir(&self, side: u8) -> V2 {
        let a = self.turn + FRAC_PI_2 * f64::from(side);
        v2(a.cos(), a.sin())
    }

    fn sides(&self) -> std::ops::Range<u8> {
        0..if self.round { 1 } else { 4 }
    }

    fn side_pos(&self, side: u8) -> V2 {
        self.c + self.dir(side) * (self.size[usize::from(side % 2)] / 2.0)
    }

    /// The same place with `side` dragged to `to`.
    fn dragged(mut self, side: u8, to: V2) -> Result<Place, Error> {
        let v = 2.0 * (to - self.c).dot(self.dir(side));
        if !(v >= MIN_SIZE) {
            return Err(Error::Invalid("the size must be positive".into()));
        }
        self.size[usize::from(side % 2)] = v;
        if self.round {
            self.size = [v, v];
        }
        Ok(self)
    }

    fn outline(&self) -> Vec<V2> {
        if self.round {
            let r = self.size[0] / 2.0;
            return (0..=32)
                .map(|k| {
                    let a = f64::from(k) * std::f64::consts::TAU / 32.0;
                    self.c + v2(a.cos() * r, a.sin() * r)
                })
                .collect();
        }
        let (u, v) = (self.dir(0) * (self.size[0] / 2.0), self.dir(1) * (self.size[1] / 2.0));
        vec![self.c - u - v, self.c + u - v, self.c + u + v, self.c - u + v, self.c - u - v]
    }
}

fn member_row(m: &Model, id: i64) -> Result<(MemberShape, String), Error> {
    let (s, mat): (String, String) = m.sql().query_row(
        "SELECT shape, material FROM member_type WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let shape = MemberShape::parse(&s).ok_or_else(|| Error::Invalid(format!("bad section '{s}'")))?;
    Ok((shape, mat))
}

/// Place of a sizable element. None: rolled and free sections have no single side to drag, and a
/// slanted column shows no plain rectangle in plan.
fn place(m: &Model, kind: Kind, id: i64) -> Result<Option<Place>, Error> {
    match kind {
        Kind::Column => {
            let c = m.column(id)?;
            let (size, round) = match member_row(m, c.member_type)?.0 {
                MemberShape::Rect { b, h } => ([b, h], false),
                MemberShape::Circle { d } => ([d, d], true),
                _ => return Ok(None),
            };
            let flat = c.top_at.is_none_or(|t| t == c.at);
            Ok(flat.then_some(Place { c: v2(c.at.0, c.at.1), turn: c.rotation, size, round }))
        }
        Kind::Footing => {
            let s = m.footing(id)?;
            let Some(base) = s.steps.first() else {
                return Ok(None);
            };
            // the stored place follows the host column
            let (x, y, turn): (f64, f64, f64) =
                m.sql().query_row("SELECT x, y, frot FROM iso_footing WHERE id=?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
            let l = if s.round { base.w } else { base.l };
            Ok(Some(Place { c: v2(x, y), turn, size: [base.w, l], round: s.round }))
        }
        _ => Ok(None),
    }
}

pub fn grips(m: &Model, kind: Kind, id: i64, out: &mut Vec<Grip>) -> Result<(), Error> {
    if let Some(p) = place(m, kind, id)?.filter(|_| id < 0) {
        out.extend(p.sides().map(|k| Grip {
            kind,
            id,
            role: Role::Side(k),
            pos: p.side_pos(k),
            view: String::new(),
        }));
    }
    Ok(())
}

fn bad() -> Error {
    Error::Invalid("not a size grip".into())
}

fn grip_place(m: &Model, g: &Grip) -> Result<(Place, u8), Error> {
    match (place(m, g.kind, g.id)?, &g.role) {
        (Some(p), Role::Side(k)) if p.sides().contains(k) => Ok((p, *k)),
        _ => Err(bad()),
    }
}

pub fn compute(m: &Model, g: &Grip, to: V2) -> Result<SizeChange, Error> {
    let (p, k) = grip_place(m, g)?;
    let mut p = p.dragged(k, to)?;
    if g.kind == Kind::Column {
        // whole millimetres: the size is the name of the type
        p.size = p.size.map(|v| (v * 1000.0).round() / 1000.0);
        let shape = if p.round {
            MemberShape::Circle { d: p.size[0] }
        } else {
            MemberShape::Rect { b: p.size[0], h: p.size[1] }
        };
        return Ok(SizeChange::Column(g.id, shape, p));
    }
    let mut s = m.footing(g.id)?;
    let above = s.steps.get(1).copied();
    let base = s.steps.first_mut().ok_or_else(bad)?;
    base.w = p.size[0];
    if !p.round {
        base.l = p.size[1];
    }
    // the model refuses it too; here the preview says so before the drop
    if above.is_some_and(|a| a.w > base.w + 1e-12 || (!p.round && a.l > base.l + 1e-12)) {
        return Err(Error::Invalid("footing step 1: wider than the step below".into()));
    }
    Ok(SizeChange::Footing(g.id, s, p))
}

impl SizeChange {
    pub fn write(&self, m: &mut Model) -> Result<(), Error> {
        match self {
            SizeChange::Column(id, shape, _) => set_column_size(m, *id, shape),
            SizeChange::Footing(id, s, _) => m.update_footing(*id, s),
        }
    }

    pub fn outline(&self) -> Vec<V2> {
        match self {
            SizeChange::Column(_, _, p) | SizeChange::Footing(_, _, p) => p.outline(),
        }
    }
}

fn size_name(s: &MemberShape) -> String {
    let mm = |v: f64| format!("{:.0}", v * 1000.0);
    match s {
        MemberShape::Circle { d } => format!("D {}", mm(*d)),
        s => {
            let (b, h) = s.size();
            format!("R {}x{}", mm(b), mm(h))
        }
    }
}

/// Gives the column a type of section `shape` and its own material: the one of that size in the
/// model, else a copy of its type. One undo step.
pub fn set_column_size(m: &mut Model, id: i64, shape: &MemberShape) -> Result<(), Error> {
    shape.check().map_err(Error::Invalid)?;
    let old = m.column(id)?.member_type;
    let (was, material) = member_row(m, old)?;
    if was.text() == shape.text() {
        return Ok(());
    }
    let types = m.member_types()?;
    let name = size_name(shape);
    let same = |t: &&(i64, String, MemberShape, String)| t.2.text() == shape.text() && t.3 == material;
    let found = types
        .iter()
        .filter(same)
        .min_by_key(|t| (t.1 != name, t.0))
        .map(|t| TypeRef::new(TypeKind::Member, t.0));
    let mut free = name.clone();
    let mut n = 2;
    while types.iter().any(|t| t.1 == free) {
        free = format!("{name} ({n})");
        n += 1;
    }
    m.atomic("column_size", |m| {
        let t = match found {
            Some(t) => t,
            None => {
                let t = m.duplicate_type_ref(TypeRef::new(TypeKind::Member, old), &free)?;
                m.set_member_type(t.id, &free, shape, &material)?;
                t
            }
        };
        m.set_instances_type("col", &[id], t)
    })
}

/// The main temporary dimension: the whole size, from the opposite side to the dragged one.
pub fn dim(m: &Model, g: &Grip, to: V2) -> Option<TempDim> {
    let (p, k) = grip_place(m, g).ok()?;
    let p = p.dragged(k, to).ok()?;
    let b = p.side_pos(k);
    let a = p.c * 2.0 - b;
    Some(TempDim { a, b, value: (b - a).len() })
}

/// Where to drop the grip so that the main dimension `d` becomes `value`; None for other dimensions.
pub fn retarget(m: &Model, g: &Grip, d: &TempDim, value: f64) -> Option<V2> {
    let (p, k) = grip_place(m, g).ok()?;
    let main = ((d.a + d.b) * 0.5 - p.c).len() < 1e-6;
    main.then(|| p.c + p.dir(k) * (value / 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{Editor, OpFn};
    use crate::geom_props::tests::fixture;
    use crate::grips::{apply, apply_value, compute as drag, dims, grips as all, outline};
    use ddc_model::FootingStep;
    use std::sync::Arc;

    fn side(m: &Model, kind: Kind, id: i64, k: u8) -> Grip {
        all(m, kind, id)
            .unwrap()
            .into_iter()
            .find(|g| g.role == Role::Side(k))
            .unwrap_or_else(|| panic!("{kind:?}: no size grip {k}"))
    }

    fn col_size(m: &Model, id: i64) -> (f64, f64) {
        member_row(m, m.column(id).unwrap().member_type).unwrap().0.size()
    }

    #[test]
    fn a_column_side_changes_only_this_column_and_undo_gives_it_back() {
        let mut fx = fixture();
        let (id, beam) = (fx.ids["col"], fx.ids["beam"]);
        let ed = &mut fx.ed;
        let t0 = ed.model.column(id).unwrap().member_type;
        assert_eq!(ed.model.beam(beam).unwrap().member_type, t0, "the beam shares the type");
        let n = ed.model.member_types().unwrap().len();
        let pull = |ed: &mut Editor, to: V2| {
            let g = side(&ed.model, Kind::Column, id, 0);
            ed.run_op(OpFn(Arc::new(move |m: &mut Model| apply(m, &g, to)))).unwrap();
        };
        pull(ed, v2(40.25, 0.3));
        let (b, h) = col_size(&ed.model, id);
        assert!((b - 0.5).abs() < 1e-9 && (h - 0.4).abs() < 1e-9, "{b} {h}");
        assert_eq!(ed.model.beam(beam).unwrap().member_type, t0);
        assert_eq!(member_row(&ed.model, t0).unwrap().0.size(), (0.4, 0.4), "the shared type is not touched");
        assert_eq!(ed.model.column(id).unwrap().at, (40.0, 0.0), "the centre stays");
        ed.undo();
        assert_eq!(ed.model.column(id).unwrap().member_type, t0);
        assert_eq!(ed.model.member_types().unwrap().len(), n, "one step takes the new type away too");
        ed.redo();
        assert!((col_size(&ed.model, id).0 - 0.5).abs() < 1e-9);
        // back to the old size: the old type is found again, no third one is made
        pull(ed, v2(40.2, 0.0));
        assert_eq!(ed.model.column(id).unwrap().member_type, t0);
        assert_eq!(ed.model.member_types().unwrap().len(), n + 1);
    }

    #[test]
    fn sides_follow_the_turn_and_a_typed_value_is_the_whole_size() {
        let mut fx = fixture();
        let m = &mut fx.ed.model;
        let id = fx.ids["col"];
        let mut s = m.column(id).unwrap();
        s.rotation = FRAC_PI_2;
        m.update_column(id, &s).unwrap();
        let g = side(m, Kind::Column, id, 0);
        assert!((g.pos - v2(40.0, 0.2)).len() < 1e-9, "{:?}", g.pos);
        let d = dims(m, &g, g.pos).unwrap();
        assert!((d[0].value - 0.4).abs() < 1e-9);
        apply_value(m, &g, &d[0], 0.6).unwrap();
        let (b, h) = col_size(m, id);
        assert!((b - 0.6).abs() < 1e-9 && (h - 0.4).abs() < 1e-9, "{b} {h}");
        // the other three sides hold the same two sizes
        let far = side(m, Kind::Column, id, 2);
        assert!((far.pos - v2(40.0, -0.3)).len() < 1e-9);
        let o = outline(&drag(m, &far, v2(40.0, -0.4)).unwrap());
        assert_eq!(o[0].len(), 5);
        assert!(drag(m, &far, v2(40.0, 0.1)).is_err(), "past the centre");
        assert!(drag(m, &far, v2(40.0, f64::NAN)).is_err());
    }

    #[test]
    fn a_round_column_has_one_size_and_a_rolled_one_none() {
        let mut fx = fixture();
        let m = &mut fx.ed.model;
        let id = fx.ids["col"];
        set_column_size(m, id, &MemberShape::Circle { d: 0.5 }).unwrap();
        let g = side(m, Kind::Column, id, 0);
        apply(m, &g, v2(40.3, 0.0)).unwrap();
        assert_eq!(col_size(m, id).0, 0.6);
        let count = |m: &Model| {
            all(m, Kind::Column, id).unwrap().iter().filter(|g| matches!(g.role, Role::Side(_))).count()
        };
        assert_eq!(count(m), 1);
        let ipe = m.member_types().unwrap().into_iter().find(|t| t.1 == "IPE 200").unwrap().0;
        m.set_instances_type("col", &[id], TypeRef::new(TypeKind::Member, ipe)).unwrap();
        assert_eq!(count(m), 0);
    }

    #[test]
    fn a_footing_side_changes_its_base_and_never_below_the_step_above() {
        let mut fx = fixture();
        let m = &mut fx.ed.model;
        let id = fx.ids["iso_footing"];
        let mut s = m.footing(id).unwrap();
        s.steps.push(FootingStep { w: 0.8, l: 0.6, h: 0.3 });
        m.update_footing(id, &s).unwrap();
        let g = side(m, Kind::Footing, id, 1);
        apply(m, &g, g.pos + v2(0.0, 0.2)).unwrap();
        let base = m.footing(id).unwrap().steps[0];
        assert!((base.w - 1.2).abs() < 1e-9 && (base.l - 1.6).abs() < 1e-9, "{base:?}");
        m.undo().unwrap();
        assert!((m.footing(id).unwrap().steps[0].l - 1.2).abs() < 1e-9);
        assert!(drag(m, &g, v2(300.0, 0.25)).is_err(), "the upper step is 0.6 m");
    }

    #[test]
    fn a_hosted_footing_takes_its_size_grip_at_the_column() {
        let mut fx = fixture();
        let m = &mut fx.ed.model;
        let (id, col) = (fx.ids["iso_footing"], fx.ids["col"]);
        let mut s = m.footing(id).unwrap();
        (s.column, s.at) = (Some(col), (0.0, 0.0));
        m.update_footing(id, &s).unwrap();
        let g = side(m, Kind::Footing, id, 0);
        assert!((g.pos - v2(40.6, 0.0)).len() < 1e-9, "{:?}", g.pos);
        apply(m, &g, v2(41.0, 0.0)).unwrap();
        let s = m.footing(id).unwrap();
        assert!((s.steps[0].w - 2.0).abs() < 1e-9);
        assert_eq!(s.column, Some(col), "the host is kept");
    }
}
