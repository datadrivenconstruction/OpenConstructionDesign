// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! IFC round trip of one mixed building in IFC4 and IFC2X3: every element class keeps its count,
//! wall types survive, and two different models never share a project GlobalId.

use ddc_io::ifc::{export_ifc_with, import_ifc, IfcOptions, IfcSchema};
use ddc_model::{
    BeamJoin, BeamSpec, ColumnSpec, Just, LayerSpec, MemberShape, Model, OpeningSpec, RoofKind,
    RoofSpec, SlabSpec, StairSpec, WallSpec,
};

fn lay(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec {
        material: material.into(),
        thickness,
    }
}

fn building() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.5).unwrap();
    let ext = m
        .add_wall_type("Ext 300", &[lay("brick", 0.2), lay("insulation", 0.1)])
        .unwrap();
    let int = m.add_wall_type("Int 100", &[lay("gypsum", 0.1)]).unwrap();
    let st = m.add_slab_type("S250", &[lay("concrete", 0.25)]).unwrap();
    let p = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let mut w = vec![];
    for k in 0..4 {
        w.push(
            m.add_wall(&WallSpec {
                a: p[k],
                b: p[(k + 1) % 4],
                level: l1,
                base_offset: 0.0,
                height: 3.0,
                wall_type: ext,
                offset0: None,
            })
            .unwrap(),
        );
    }
    m.add_wall(&WallSpec {
        a: (4.0, 0.0),
        b: (4.0, 6.0),
        level: l1,
        base_offset: 0.0,
        height: 3.0,
        wall_type: int,
        offset0: None,
    })
    .unwrap();
    let op = |kind: &str, along: f64| OpeningSpec {
        along,
        width: 0.9,
        sill: if kind == "door" { 0.0 } else { 0.9 },
        height: if kind == "door" { 2.1 } else { 1.2 },
        kind: kind.into(),
    };
    m.add_opening(w[0], &op("door", 1.0)).unwrap();
    m.add_opening(w[1], &op("window", 2.0)).unwrap();
    m.add_opening(w[2], &op("window", 2.0)).unwrap();
    m.add_slab(&SlabSpec {
        level: l1,
        slab_type: st,
        offset: 0.0,
        outer: p.to_vec(),
        holes: vec![],
    })
    .unwrap();
    let roof = m
        .add_roof(&RoofSpec {
            level: l1,
            slab_type: st,
            offset: 3.0,
            overhang: 0.3,
            fascia: 0.0,
            kind: RoofKind::Footprint {
                ring: p.to_vec(),
                slopes: vec![Some(30.0), None, Some(30.0), None],
                mansard: None,
            },
        })
        .unwrap();
    // gable ends: every outer wall top follows the roof underside
    for &wall in &w {
        m.attach_wall_top(wall, roof).unwrap();
    }
    let col = m
        .add_member_type("C30", &MemberShape::Rect { b: 0.3, h: 0.3 }, "concrete")
        .unwrap();
    let beam = m
        .add_member_type(
            "I300",
            &MemberShape::I {
                h: 0.3,
                b: 0.15,
                tw: 0.007,
                tf: 0.01,
            },
            "steel",
        )
        .unwrap();
    for at in [(2.0, 3.0), (6.0, 3.0)] {
        m.add_column(&ColumnSpec {
            level: l1,
            top_level: Some(l2),
            member_type: col,
            structural: true,
            at,
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    }
    for (a, b) in [((2.0, 3.0), (6.0, 3.0)), ((2.0, 1.0), (2.0, 5.0))] {
        m.add_beam(&BeamSpec {
            level: l1,
            member_type: beam,
            a: (a.0, a.1, 3.0),
            b: (b.0, b.1, 3.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Butt,
            join_end: BeamJoin::Butt,
        })
        .unwrap();
    }
    // a vertical hanger is still a beam
    m.add_beam(&BeamSpec {
        level: l1,
        member_type: beam,
        a: (7.0, 5.0, 0.5),
        b: (7.0, 5.0, 2.5),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Center,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Butt,
        join_end: BeamJoin::Butt,
    })
    .unwrap();
    m.add_stair(&StairSpec::straight(l1, l2, (5.0, 1.0), 0.0))
        .unwrap();
    m
}

fn count(m: &Model, sql: &str) -> i64 {
    m.sql()
        .query_row(sql, [], |r| r.get(0))
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

const CLASSES: &[(&str, &str)] = &[
    ("wall", "SELECT count(*) FROM wall"),
    ("wall type", "SELECT count(DISTINCT wtype) FROM wall"),
    ("slab", "SELECT count(*) FROM slab"),
    ("roof", "SELECT count(*) FROM roof"),
    ("beam", "SELECT count(*) FROM beam"),
    ("column", "SELECT count(*) FROM col"),
    ("door", "SELECT count(*) FROM opening WHERE kind='door'"),
    ("window", "SELECT count(*) FROM opening WHERE kind='window'"),
    ("stair", "SELECT count(*) FROM stair"),
    ("mesh", "SELECT count(*) FROM mesh"),
    (
        "wall volume, l",
        "SELECT CAST(round(sum(volume) * 1000) AS INTEGER) FROM wall_qty",
    ),
    // whole litres: tessellation noise stays below, a changed roof shape does not
    (
        "roof volume, l",
        "SELECT CAST(round(sum(volume) * 1000) AS INTEGER) FROM roof_qty",
    ),
];

fn counts(m: &Model) -> Vec<(&'static str, i64)> {
    CLASSES.iter().map(|(n, q)| (*n, count(m, q))).collect()
}

/// (wall type name, layer count, total thickness) of every wall, sorted.
fn wall_types(m: &Model) -> Vec<String> {
    let mut st = m
        .sql()
        .prepare(
            "SELECT t.name, (SELECT count(*) FROM wall_type_layer y WHERE y.wtype=t.id),              (SELECT round(sum(thickness), 4) FROM wall_type_layer y WHERE y.wtype=t.id)              FROM wall w JOIN wall_type t ON t.id=w.wtype",
        )
        .unwrap();
    let mut v: Vec<String> = st
        .query_map([], |r| {
            Ok(format!(
                "{} {} {}",
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, f64>(2)?
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    v.sort();
    v
}

fn opts(schema: IfcSchema) -> IfcOptions {
    IfcOptions {
        schema,
        timestamp: Some("2026-01-01T00:00:00".into()),
        ..Default::default()
    }
}

fn round_trip(schema: IfcSchema) {
    let m = building();
    let before = counts(&m);
    let (text, _) = export_ifc_with(&m, &opts(schema)).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, text.as_bytes()).unwrap();
    let after = counts(&back);
    assert_eq!(
        wall_types(&m),
        wall_types(&back),
        "{schema:?}: wall types of the walls changed"
    );
    assert_eq!(
        before,
        after,
        "{schema:?}: per-class counts changed; not native: {:?}; warnings: {:?}",
        rep.not_native(),
        rep.warnings
    );
}

#[test]
fn round_trip_ifc4_keeps_every_class() {
    round_trip(IfcSchema::Ifc4);
}

#[test]
fn round_trip_ifc2x3_keeps_every_class() {
    round_trip(IfcSchema::Ifc2x3);
}

fn project_guid(text: &str) -> String {
    let at = text.find("=IFCPROJECT('").expect("IFCPROJECT") + 13;
    text[at..at + 22].to_string()
}

#[test]
fn different_models_get_different_project_guids() {
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let a = building();
        let b = building();
        let ta = export_ifc_with(&a, &opts(schema)).unwrap().0;
        let ta2 = export_ifc_with(&a, &opts(schema)).unwrap().0;
        let tb = export_ifc_with(&b, &opts(schema)).unwrap().0;
        assert_eq!(
            project_guid(&ta),
            project_guid(&ta2),
            "{schema:?}: re-export must keep the id"
        );
        assert_ne!(
            project_guid(&ta),
            project_guid(&tb),
            "{schema:?}: two models share one id"
        );
    }
}

/// A file from another program has no exact member data: beams and columns are read from their
/// tessellated prisms and keep their class, a vertical beam included.
#[test]
fn members_from_geometry_keep_their_class() {
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let m = building();
        let (text, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert!(
            text.contains("'DDC_Member'"),
            "{schema:?}: fixture layout changed"
        );
        let text = text.replace("'DDC_Member'", "'Other_Member'");
        let mut back = Model::open(":memory:").unwrap();
        let rep = import_ifc(&mut back, text.as_bytes()).unwrap();
        for (class, q) in [
            ("beam", "SELECT count(*) FROM beam"),
            ("column", "SELECT count(*) FROM col"),
            (
                "vertical beam",
                "SELECT count(*) FROM beam WHERE abs(az - bz) > 1",
            ),
        ] {
            assert_eq!(
                count(&m, q),
                count(&back, q),
                "{schema:?}: {class} count changed; not native: {:?}",
                rep.not_native()
            );
        }
    }
}

/// A foreign proxy comes back as a mesh; exported again, the mesh still names its material.
#[test]
fn a_mesh_is_exported_with_its_material() {
    use ddc_model::{MeshScope, SolidForm, SolidFrame, SolidSection, SolidSpec};
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let sq = vec![
        ddc_geom::v2(0.0, 0.0),
        ddc_geom::v2(1.0, 0.0),
        ddc_geom::v2(1.0, 1.0),
        ddc_geom::v2(0.0, 1.0),
    ];
    m.add_solid(&SolidSpec {
        level: l,
        name: "body".into(),
        void: false,
        material: "oak".into(),
        ifc: None,
        frame: SolidFrame::default(),
        form: SolidForm::Extrusion {
            profile: SolidSection::polygon(sq),
            start: 0.0,
            end: 2.0,
        },
    })
    .unwrap();
    let (text, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    // without our own body data the proxy is another program's: it is read as a mesh
    assert!(
        text.contains("'DDC_GenericSolid'"),
        "fixture layout changed"
    );
    let text = text.replace("'DDC_GenericSolid'", "'Other_Body'");
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    let id: i64 = count(&back, "SELECT min(id) FROM mesh");
    back.set_mesh_material(MeshScope::Element, &[id.to_string()], Some("oak"))
        .unwrap();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (t, _) = export_ifc_with(&back, &opts(schema)).unwrap();
        let ent = |needle: &str| {
            t.lines()
                .find(|x| x.contains(needle))
                .unwrap_or_else(|| panic!("{schema:?}: no {needle}"))
                .split('=')
                .next()
                .unwrap()
                .to_string()
        };
        let (proxy, mat) = (ent("=IFCBUILDINGELEMENTPROXY("), ent("=IFCMATERIAL('oak'"));
        assert!(
            t.lines().any(|x| x.contains("=IFCRELASSOCIATESMATERIAL(")
                && x.contains(&format!("({proxy})"))
                && x.contains(&format!(",{mat});"))),
            "{schema:?}: the mesh proxy is not linked to its material"
        );
    }
}
