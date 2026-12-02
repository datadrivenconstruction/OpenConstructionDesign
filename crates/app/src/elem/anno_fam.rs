// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Annotation family in the generic grip system: a grip on every anchor of the shape (the same
//! anchors the annotation tool drags) and a move grip at their centre. Annotations belong to a
//! 2D view, so they have no 3D body and no 3D grips; every drag is one model operation.

use crate::grips::{Grip, Kind, Role};
use ddc_geom::{v2, V2};
use ddc_model::{AnnoShape, AnnoView, Error, Model};

fn bad() -> Error {
    Error::Invalid("grip does not fit the element".into())
}

fn pv((x, y): (f64, f64)) -> V2 {
    v2(x, y)
}

fn centre(pts: &[(f64, f64)]) -> V2 {
    let n = pts.len().max(1) as f64;
    pts.iter().fold(v2(0.0, 0.0), |a, p| a + pv(*p)) * (1.0 / n)
}

/// New shape of an annotation after a drag.
#[derive(Clone, Debug, PartialEq)]
pub struct AnChange(pub i64, pub AnnoShape);

pub fn grips_of(m: &Model, kind: Kind, id: i64, out: &mut Vec<Grip>) -> Result<(), Error> {
    let pts = m.anno(id)?.shape.grips();
    let put = |out: &mut Vec<Grip>, role, pos| {
        out.push(Grip {
            kind,
            id,
            role,
            pos,
            view: String::new(),
        })
    };
    if pts.len() > 1 {
        put(out, Role::Move, centre(&pts));
    }
    for (i, p) in pts.iter().enumerate() {
        put(out, Role::Vertex(i), pv(*p));
    }
    Ok(())
}

pub fn compute(m: &Model, g: &Grip, to: V2) -> Result<AnChange, Error> {
    let shape = m.anno(g.id)?.shape;
    let pts = shape.grips();
    let next = match g.role {
        Role::Move => {
            let d = to - centre(&pts);
            shape.translated((d.x, d.y))
        }
        Role::Vertex(i) if i < pts.len() => shape.with_grip(i, (to.x, to.y)),
        _ => return Err(bad()),
    };
    Ok(AnChange(g.id, next))
}

impl AnChange {
    pub fn write(&self, m: &mut Model) -> Result<(), Error> {
        m.update_anno(self.0, &self.1)
    }

    /// Live preview in plan: the anchors joined in order.
    pub fn outline(&self) -> Vec<Vec<V2>> {
        vec![self.1.grips().into_iter().map(pv).collect()]
    }
}

/// Absolute height of a plan grip: the level of a plan annotation, 0 in other views.
pub fn plan_z(m: &Model, g: &Grip, elev: &dyn Fn(i64) -> Result<f64, Error>) -> Result<f64, Error> {
    match m.anno(g.id)?.view {
        AnnoView::Plan(level) => elev(level),
        _ => Ok(0.0),
    }
}

#[cfg(test)]
mod tests {
    use crate::grips::{self, Kind, Role};
    use ddc_geom::v2;
    use ddc_model::{AnnoShape, AnnoView};

    #[test]
    fn an_annotation_line_end_and_body_drag_as_one_undo_step() {
        let mut fx = crate::geom_props::tests::fixture();
        let ed = &mut fx.ed;
        let level = ed.level;
        let line = AnnoShape::Line {
            pts: vec![(0.0, 0.0), (4.0, 0.0)],
            closed: false,
        };
        let id = ed.model.add_anno(AnnoView::Plan(level), &line, None, None).unwrap();
        let all = grips::grips(&ed.model, Kind::Anno, id).unwrap();
        let end = all.iter().find(|g| g.role == Role::Vertex(1)).unwrap().clone();
        assert_eq!(end.pos, v2(4.0, 0.0));
        grips::apply(&mut ed.model, &end, v2(5.0, 1.0)).unwrap();
        let pts = ed.model.anno(id).unwrap().shape.grips();
        assert_eq!(pts, vec![(0.0, 0.0), (5.0, 1.0)]);
        let mv = grips::grips(&ed.model, Kind::Anno, id).unwrap();
        let mv = mv.iter().find(|g| g.role == Role::Move).unwrap().clone();
        grips::apply(&mut ed.model, &mv, mv.pos + v2(1.0, 0.0)).unwrap();
        assert_eq!(ed.model.anno(id).unwrap().shape.grips(), vec![(1.0, 0.0), (6.0, 1.0)]);
        ed.model.undo().unwrap();
        assert_eq!(ed.model.anno(id).unwrap().shape.grips(), vec![(0.0, 0.0), (5.0, 1.0)]);
    }
}
