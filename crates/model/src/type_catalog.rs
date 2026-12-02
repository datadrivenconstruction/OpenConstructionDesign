// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type catalog over every type table: list with use counts and swatches, and
//! "replace type". Rename, duplicate and assignment live in the type facade (`types.rs`).

use crate::{Error, Model, TypeKind, TypeRef};

/// One row of the catalog.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeEntry {
    pub kind: TypeKind,
    pub id: i64,
    pub name: String,
    /// The family a component type belongs to; empty for system types.
    pub family: String,
    /// Instances placed with this type.
    pub uses: usize,
}

fn bad<T>(m: &str) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

impl Model {
    /// Every type of `kind` with its use count, ordered by family and name.
    pub fn type_catalog(&self, kind: TypeKind) -> Result<Vec<TypeEntry>, Error> {
        let mut out = vec![];
        for t in self.types_of(kind, None)? {
            let family = match t.family {
                Some(f) => {
                    self.db
                        .query_row("SELECT name FROM comp_family WHERE id=?1", [f], |r| {
                            r.get(0)
                        })?
                }
                None => String::new(),
            };
            let uses = self.type_use_count(t.r)?;
            out.push(TypeEntry {
                kind,
                id: t.r.id,
                name: t.name,
                family,
                uses,
            });
        }
        out.sort_by(|a, b| (&a.family, &a.name, a.id).cmp(&(&b.family, &b.name, b.id)));
        Ok(out)
    }

    /// What a thumbnail draws: (material, thickness) bands of a layered type, one band
    /// of the section material for a member; empty for component, stair, railing and curtain wall types.
    pub fn type_swatch(&self, kind: TypeKind, id: i64) -> Result<Vec<(String, f64)>, Error> {
        let sql = match kind {
            TypeKind::Wall => {
                "SELECT material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos"
            }
            TypeKind::Slab => {
                "SELECT material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos"
            }
            TypeKind::Member => "SELECT material, 1.0 FROM member_type WHERE id=?1",
            // stair, railing and curtain wall types carry no material of their own yet
            TypeKind::Comp | TypeKind::Stair | TypeKind::Railing | TypeKind::Curtain => {
                return Ok(vec![])
            }
        };
        let mut st = self.db.prepare(sql)?;
        let rows = st
            .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every instance of type `from` takes type `to`; the number moved. Goes through
    /// [`Model::set_instances_type`] (family rule, derived values); one undo step however
    /// many instance tables use the type (columns and beams, slabs and roofs).
    pub fn replace_type(&mut self, kind: TypeKind, from: i64, to: i64) -> Result<usize, Error> {
        if from == to {
            return bad("the two types are the same");
        }
        let (f, t) = (TypeRef::new(kind, from), TypeRef::new(kind, to));
        if self.type_info(f)?.is_none() || self.type_info(t)?.is_none() {
            return bad("no such type");
        }
        let inst = self.instances_of(f)?;
        if inst.is_empty() {
            return bad("the type has no instances");
        }
        self.step(|m| {
            let mut moved = 0;
            for (table, _) in kind.instance_tables() {
                let ids: Vec<i64> = inst.iter().filter(|r| r.0 == table).map(|r| r.1).collect();
                if !ids.is_empty() {
                    m.set_instances_type(table, &ids, t)?;
                    moved += ids.len();
                }
            }
            Ok(moved)
        })
        .map(|(n, _)| n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, WallSpec};

    fn ls() -> Vec<LayerSpec> {
        vec![LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        }]
    }

    #[test]
    fn replace_type_moves_all_instances_one_undo() {
        let mut m = Model::open(":memory:").unwrap();
        let lvl = m.add_level("L1", 0.0).unwrap();
        let a = m.add_wall_type("A", &ls()).unwrap();
        let b = m.add_wall_type("B", &ls()).unwrap();
        for i in 0..3 {
            let y = f64::from(i) * 3.0;
            m.add_wall(&WallSpec {
                a: (0.0, y),
                b: (4.0, y),
                level: lvl,
                base_offset: 0.0,
                height: 3.0,
                wall_type: a,
                offset0: None,
            })
            .unwrap();
        }
        assert_eq!(
            m.type_use_count(TypeRef::new(TypeKind::Wall, a)).unwrap(),
            3
        );
        let before = m.journal_len().unwrap();
        assert_eq!(m.replace_type(TypeKind::Wall, a, b).unwrap(), 3);
        assert_eq!(m.journal_len().unwrap(), before + 1, "one journal step");
        assert_eq!(
            m.type_use_count(TypeRef::new(TypeKind::Wall, a)).unwrap(),
            0
        );
        assert_eq!(
            m.type_use_count(TypeRef::new(TypeKind::Wall, b)).unwrap(),
            3
        );
        m.undo().unwrap();
        assert_eq!(
            m.type_use_count(TypeRef::new(TypeKind::Wall, a)).unwrap(),
            3
        );
        assert_eq!(
            m.type_use_count(TypeRef::new(TypeKind::Wall, b)).unwrap(),
            0
        );
        assert!(m.replace_type(TypeKind::Wall, a, a).is_err());
    }

    #[test]
    fn catalog_counts_uses_per_type() {
        let mut m = Model::open(":memory:").unwrap();
        let lvl = m.add_level("L1", 0.0).unwrap();
        let a = m.add_wall_type("A", &ls()).unwrap();
        let b = m.add_wall_type("B", &ls()).unwrap();
        for ty in [a, a, b] {
            m.add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: lvl,
                base_offset: 0.0,
                height: 3.0,
                wall_type: ty,
                offset0: None,
            })
            .unwrap();
        }
        let uses: Vec<(String, usize)> = m
            .type_catalog(TypeKind::Wall)
            .unwrap()
            .into_iter()
            .map(|t| (t.name, t.uses))
            .collect();
        assert!(
            uses.contains(&("A".into(), 2)) && uses.contains(&("B".into(), 1)),
            "{uses:?}"
        );
    }

    #[test]
    fn replace_component_type_updates_geometry_and_stays_in_family() {
        use crate::CompSpec;
        let mut m = Model::open(":memory:").unwrap();
        let lvl = m.add_level("L1", 3.0).unwrap();
        let f = m.load_library_family("Table").unwrap();
        let ts = m.types_of(TypeKind::Comp, Some(f)).unwrap();
        let (a, b) = (ts[0].r.id, ts[1].r.id);
        let ids = m
            .add_components(&[0.0, 3.0].map(|x| CompSpec::at(lvl, a, x, 0.0)))
            .unwrap();
        let chair = m.load_library_family("Chair").unwrap();
        let ct = m.types_of(TypeKind::Comp, Some(chair)).unwrap()[0].r.id;
        let before = m.component_quantities(ids[0]).unwrap().bbox;
        assert_eq!(m.replace_type(TypeKind::Comp, a, b).unwrap(), 2);
        assert_ne!(
            m.component_quantities(ids[0]).unwrap().bbox,
            before,
            "derived values follow"
        );
        let e = m.type_catalog(TypeKind::Comp).unwrap();
        assert_eq!(e.iter().find(|t| t.id == b).unwrap().uses, 2);
        assert!(!e.iter().find(|t| t.id == b).unwrap().family.is_empty());
        assert!(
            m.replace_type(TypeKind::Comp, b, ct).is_err(),
            "other family refused"
        );
        m.undo().unwrap();
        assert_eq!(
            m.type_use_count(TypeRef::new(TypeKind::Comp, a)).unwrap(),
            2
        );
    }

    #[test]
    fn replace_type_used_in_several_tables_is_one_undo_step() {
        use crate::{BeamSpec, ColumnSpec, MemberShape};
        let mut m = Model::open(":memory:").unwrap();
        let lvl = m.add_level("L1", 0.0).unwrap();
        let top = m.add_level("L2", 3.0).unwrap();
        let sh = MemberShape::Rect { b: 0.4, h: 0.4 };
        let a = m.add_member_type("A", &sh, "Concrete").unwrap();
        let b = m.add_member_type("B", &sh, "Steel").unwrap();
        m.add_column(&ColumnSpec {
            level: lvl,
            top_level: Some(top),
            member_type: a,
            structural: true,
            at: (0.0, 0.0),
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
        m.add_beam(&BeamSpec {
            level: top,
            member_type: a,
            a: (0.0, 0.0, 0.0),
            b: (4.0, 0.0, 0.0),
            bulge: 0.0,
            yjust: Default::default(),
            zjust: Default::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: Default::default(),
            join_end: Default::default(),
        })
        .unwrap();
        let before = m.journal_len().unwrap();
        assert_eq!(m.replace_type(TypeKind::Member, a, b).unwrap(), 2);
        assert_eq!(
            m.journal_len().unwrap(),
            before + 1,
            "one journal step for every table"
        );
        m.undo().unwrap();
        assert_eq!(
            m.type_use_count(TypeRef::new(TypeKind::Member, a)).unwrap(),
            2
        );
        assert_eq!(
            m.type_use_count(TypeRef::new(TypeKind::Member, b)).unwrap(),
            0
        );
    }
}
