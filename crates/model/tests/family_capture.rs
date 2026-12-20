// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Make family from the selection, explode, and edit in place.

use ddc_geom::component::{Category, Shape};
use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, v3};
use ddc_model::{
    CompSpec, Form, LayerSpec, Lod, MassSpec, MeshScope, Model, ParamValue, Placement, SolidForm,
    SolidFrame, SolidSection, SolidSpec, WallSpec,
};

type Bounds = ([f64; 3], [f64; 3], f64);

struct Fx {
    m: Model,
    level: i64,
    /// Table, chair, chair of a project-only type, chair on the upper level.
    comps: Vec<i64>,
    /// Instances, then a mass with a painted top, a solid and a mesh.
    items: Vec<(&'static str, i64)>,
}

fn ctype(m: &mut Model, family: &str, ty: &str) -> i64 {
    let f = m.load_library_family(family).unwrap();
    m.comp_type_id(f, ty).unwrap().unwrap()
}

/// Closed tetrahedron with outward faces, corner at `o`, legs of 1 m.
fn tetra(o: (f64, f64, f64)) -> Mesh {
    let p = |x: f64, y: f64, z: f64| v3(o.0 + x, o.1 + y, o.2 + z);
    Mesh {
        positions: vec![p(0., 0., 0.), p(1., 0., 0.), p(0., 1., 0.), p(0., 0., 1.)],
        triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        face_of: vec![0; 4],
    }
}

fn add_tetra(m: &mut Model, level: i64, o: (f64, f64, f64), mat: &str) -> i64 {
    let id = m.add_mesh(Some(level), "furniture", "Lamp", &tetra(o)).unwrap();
    m.set_mesh_material(MeshScope::Element, &[id.to_string()], Some(mat)).unwrap();
    id
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let upper = m.add_level("L2", 6.0).unwrap();
    let table = ctype(&mut m, "Table", "1600x800");
    let chair = ctype(&mut m, "Chair", "450x500");
    let cf = m.family_id("Chair").unwrap().unwrap();
    let wide = m
        .add_comp_type(cf, "Wide", &[("Width".into(), ParamValue::Num(0.6))])
        .unwrap();
    let mut specs = vec![
        CompSpec::at(level, table, 2.0, 1.0),
        CompSpec::at(level, chair, 2.0, 0.2),
        CompSpec::at(level, wide, 2.5, 1.9),
        CompSpec::at(upper, chair, 1.0, 1.0),
    ];
    specs[0].rotation = 0.25;
    specs[1].rotation = 1.1;
    specs[2].rotation = -2.0;
    specs[3].at.2 = 0.4;
    let comps = m.add_components(&specs).unwrap();
    let ring = vec![(4.0, 0.0), (5.0, 0.0), (5.0, 1.0), (4.0, 1.0)];
    let mass = m
        .add_mass(&MassSpec {
            level,
            name: "Plinth".into(),
            void: false,
            inplace: false,
            form: Form::Extrude { ring, z0: 0.0, h: 0.5, ids: vec![] },
        })
        .unwrap();
    let top = m
        .mass_faces(mass)
        .unwrap()
        .into_iter()
        .find(|f| f.normal.2 > 0.9)
        .unwrap()
        .tag;
    m.paint_face(mass, top, Some("Glass")).unwrap();
    let solid = m
        .add_solid(&SolidSpec {
            level: upper,
            name: "Shelf".into(),
            void: false,
            material: "Concrete".into(),
            frame: SolidFrame::default(),
            form: SolidForm::Extrusion {
                profile: SolidSection::polygon(vec![
                    v2(0.0, 2.0),
                    v2(1.2, 2.0),
                    v2(1.2, 2.4),
                    v2(0.0, 2.4),
                ]),
                start: 0.0,
                end: 0.8,
            },
            ifc: None,
        })
        .unwrap();
    let mesh = add_tetra(&mut m, level, (6.0, 0.0, 3.0), "Steel");
    let mut items: Vec<(&'static str, i64)> = comps.iter().map(|i| ("comp", *i)).collect();
    items.extend([("mass", mass), ("solid", solid), ("mesh", mesh)]);
    Fx { m, level, comps, items }
}

fn signed_volume(pts: &[[f64; 3]], tris: &[[u32; 3]]) -> f64 {
    tris.iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| pts[i as usize]);
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]))
                / 6.0
        })
        .sum()
}

fn bounds(pts: &[[f64; 3]], vol: f64) -> Bounds {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for w in pts {
        for k in 0..3 {
            lo[k] = lo[k].min(w[k]);
            hi[k] = hi[k].max(w[k]);
        }
    }
    (lo, hi, vol)
}

/// World bounding box and volume of an element's body.
fn world(m: &Model, kind: &str, id: i64) -> Bounds {
    let mesh = match kind {
        "comp" => {
            let s = m.component(id).unwrap();
            let (_, _, b) = m.component_built(id, Lod::Medium).unwrap();
            let elev: f64 = m
                .sql()
                .query_row("SELECT elevation FROM level WHERE id=?1", [s.level], |r| r.get(0))
                .unwrap();
            let pl = Placement { origin: s.at, rotation: s.rotation, mirror: s.mirror, tilt: s.tilt };
            let pts: Vec<[f64; 3]> = b
                .mesh
                .positions
                .iter()
                .map(|p| {
                    let w = pl.apply((p.x, p.y, p.z));
                    [w.0, w.1, w.2 + elev]
                })
                .collect();
            return bounds(&pts, b.volume);
        }
        "mass" => m.mass_body(id).unwrap().to_mesh(),
        "solid" => m.solid_mesh(id).unwrap(),
        "mesh" => m.imported_mesh(id).unwrap().mesh,
        k => panic!("{k}"),
    };
    let pts: Vec<[f64; 3]> = mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let v = signed_volume(&pts, &mesh.triangles);
    bounds(&pts, v)
}

fn union(m: &Model, items: &[(&str, i64)]) -> Bounds {
    let (mut lo, mut hi, mut v) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0.0);
    for (k, id) in items {
        let (a, b, w) = world(m, k, *id);
        for j in 0..3 {
            lo[j] = lo[j].min(a[j]);
            hi[j] = hi[j].max(b[j]);
        }
        v += w;
    }
    (lo, hi, v)
}

fn inst(m: &Model, id: i64) -> Bounds {
    world(m, "comp", id)
}

fn same(a: Bounds, b: Bounds) {
    for k in 0..3 {
        assert!((a.0[k] - b.0[k]).abs() < 1e-9, "{a:?} vs {b:?}");
        assert!((a.1[k] - b.1[k]).abs() < 1e-9, "{a:?} vs {b:?}");
    }
    assert!((a.2 - b.2).abs() < 1e-9, "{a:?} vs {b:?}");
}

fn count(m: &Model, table: &str) -> i64 {
    m.sql()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn def_lines(m: &Model, family: i64, head: &str) -> Vec<String> {
    let def: String = m
        .sql()
        .query_row("SELECT def FROM comp_family WHERE id=?1", [family], |r| r.get(0))
        .unwrap();
    def.lines().filter(|l| l.starts_with(head)).map(str::to_string).collect()
}

/// Materials of the family's mesh bodies, sorted.
fn body_materials(m: &Model, family: i64) -> Vec<String> {
    let f = m.family(family).unwrap();
    let mut v: Vec<String> = f
        .solids
        .iter()
        .filter(|s| matches!(s.shape, Shape::Mesh { .. }))
        .map(|s| format!("{:?}", s.material))
        .collect();
    v.sort();
    v
}

#[test]
fn selection_to_family_replaces_with_one_instance() {
    let Fx { mut m, level, items, comps } = fx();
    let before = union(&m, &items);
    let top = m.op_top().unwrap();
    let (fam, inst_id) = m.family_capture("Dining set", Category::Furniture, &items).unwrap();
    assert_eq!(m.components(None).unwrap(), vec![inst_id]);
    assert_eq!((count(&m, "mass"), count(&m, "solid"), count(&m, "mesh")), (0, 0, 0));
    assert_eq!(m.component(inst_id).unwrap().level, level, "the lowest level is the base");
    assert_eq!(m.family(fam).unwrap().ext.nests.len(), 4);
    let mats = body_materials(&m, fam);
    assert_eq!(mats.len(), 4, "painted and unpainted mass faces, the solid, the mesh: {mats:?}");
    for want in ["Glass", "Concrete", "Steel"] {
        assert!(mats.iter().any(|x| x.contains(want)), "{want} in {mats:?}");
    }
    same(inst(&m, inst_id), before);
    assert_eq!(m.op_top().unwrap(), top + 1, "one undo step");
    m.undo().unwrap();
    assert_eq!(m.components(None).unwrap(), comps);
    assert_eq!((count(&m, "mass"), count(&m, "solid"), count(&m, "mesh")), (1, 1, 1));
    assert!(m.family_id("Dining set").unwrap().is_none());
    same(union(&m, &items), before);
}

#[test]
fn capture_refuses_system_elements_voids_and_mirrored_instances() {
    let Fx { mut m, level, comps, items } = fx();
    let wt = m
        .add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }])
        .unwrap();
    let wall = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (4.0, 0.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    let mut sel = items.clone();
    sel.push(("wall", wall));
    let e = m.family_capture("Mixed", Category::Generic, &sel).unwrap_err().to_string();
    assert!(e.contains("wall") && e.contains("Group"), "{e}");
    let void = m
        .add_mass(&MassSpec {
            level,
            name: "Cut".into(),
            void: true,
            inplace: false,
            form: Form::Extrude {
                ring: vec![(9.0, 0.0), (10.0, 0.0), (10.0, 1.0)],
                z0: 0.0,
                h: 1.0,
                ids: vec![],
            },
        })
        .unwrap();
    let mut sel = items.clone();
    sel.push(("mass", void));
    let e = m.family_capture("Voided", Category::Generic, &sel).unwrap_err().to_string();
    assert!(e.contains("void"), "{e}");
    let top = m.op_top().unwrap();
    let mirrored = comps[1];
    let mut s = m.component(mirrored).unwrap();
    s.mirror = true;
    m.update_component(mirrored, &s).unwrap();
    let e = m.family_capture("Mirrored", Category::Generic, &items).unwrap_err().to_string();
    assert!(e.contains("mirrored"), "{e}");
    assert_eq!(m.op_top().unwrap(), top + 1, "a refused capture writes nothing");
    assert_eq!(m.components(None).unwrap(), comps);
}

#[test]
fn explode_and_capture_again_keep_geometry_and_parameters() {
    let Fx { mut m, comps, items, .. } = fx();
    let specs: Vec<CompSpec> = comps.iter().map(|i| m.component(*i).unwrap()).collect();
    let before = union(&m, &items);
    let (fam, inst_id) = m.family_capture("Dining set", Category::Furniture, &items).unwrap();
    let lines = def_lines(&m, fam, "nest ");
    let mats = body_materials(&m, fam);
    let parts = m.family_explode(inst_id).unwrap();
    assert_eq!(parts.len(), 8, "4 instances and 4 mesh bodies: {parts:?}");
    assert!(m.component(inst_id).is_err(), "the instance is gone");
    same(union(&m, &parts), before);
    let ids: Vec<i64> = parts.iter().filter(|p| p.0 == "comp").map(|p| p.1).collect();
    let mut got: Vec<CompSpec> = ids.iter().map(|i| m.component(*i).unwrap()).collect();
    let key = |s: &CompSpec| (s.ctype, (s.at.0 * 1e6) as i64, (s.at.1 * 1e6) as i64);
    got.sort_by_key(key);
    let mut want = specs.clone();
    want.sort_by_key(key);
    for (g, w) in got.iter().zip(&want) {
        assert_eq!(g.ctype, w.ctype, "the project type comes back");
        assert_eq!(g.values, w.values);
        assert!((g.rotation - w.rotation).abs() < 1e-12);
        assert!((g.at.0 - w.at.0).abs() < 1e-12 && (g.at.1 - w.at.1).abs() < 1e-12);
    }
    let (fam2, inst2) = m.family_capture("Dining set 2", Category::Furniture, &parts).unwrap();
    same(inst(&m, inst2), before);
    assert_eq!(def_lines(&m, fam2, "nest "), lines, "the same nests, types and values");
    assert_eq!(body_materials(&m, fam2), mats, "the same bodies and materials");
}

#[test]
fn edit_in_place_updates_all_instances_one_undo() {
    let Fx { mut m, level, items, .. } = fx();
    let (fam, a) = m.family_capture("Dining set", Category::Furniture, &items).unwrap();
    let ct = m.component(a).unwrap().ctype;
    let mut s = CompSpec::at(level, ct, 20.0, 5.0);
    s.rotation = 0.5;
    let b = m.add_component(&s).unwrap();
    let def0 = def_lines(&m, fam, "nest ");
    let (wb0, wa0) = (inst(&m, b), inst(&m, a));
    let ses = m.family_edit_begin(a).unwrap();
    assert_eq!(ses.members.len(), 8);
    assert!(m.component(a).is_ok(), "the instance stays while editing");
    let moved = ses.members.iter().find(|x| x.0 == "comp").unwrap().1;
    let mut ms = m.component(moved).unwrap();
    ms.at.0 += 1.5;
    m.update_component(moved, &ms).unwrap();
    // a part drawn while editing goes into the family without being selected
    let added = add_tetra(&mut m, level, (8.0, 3.0, 3.0), "Steel");
    let mut parts = ses.members.clone();
    parts.push(("mesh", added));
    let editing = union(&m, &parts);
    let top = m.op_top().unwrap();
    let a2 = m.family_edit_finish(&ses, &[]).unwrap();
    assert_eq!(a2, a, "the instance keeps its id");
    assert_eq!(m.op_top().unwrap(), top + 1, "finishing is one undo step");
    let wb1 = inst(&m, b);
    assert!((wb1.2 - wb0.2 - 1.0 / 6.0).abs() < 1e-9, "the added body is in every instance");
    assert!(wb1.0 != wb0.0 || wb1.1 != wb0.1, "the other instance follows the edit");
    assert_ne!(def_lines(&m, fam, "nest "), def0);
    assert_eq!(m.components(None).unwrap(), vec![a, b], "the parts go back into the family");
    assert_eq!(count(&m, "mesh"), 0);
    same(inst(&m, a), editing);
    m.undo().unwrap();
    assert_eq!(m.op_top().unwrap(), top);
    assert_eq!(def_lines(&m, fam, "nest "), def0, "the definition comes back");
    same(inst(&m, b), wb0);
    same(union(&m, &parts), editing);
    m.family_edit_cancel(&ses).unwrap();
    assert_eq!(m.components(None).unwrap(), vec![a, b]);
    assert_eq!(count(&m, "mesh"), 0);
    same(inst(&m, a), wa0);
}

/// Nothing nested in the family: editing in place and explode give back the bodies alone.
#[test]
fn a_family_of_bodies_only_is_edited_and_exploded() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let items = [
        ("mesh", add_tetra(&mut m, level, (6.0, 0.0, 3.0), "Steel")),
        ("mesh", add_tetra(&mut m, level, (9.0, 2.0, 3.5), "Glass")),
    ];
    let before = union(&m, &items);
    let (fam, a) = m.family_capture("Lamps", Category::Furniture, &items).unwrap();
    let wa0 = inst(&m, a);
    same(wa0, before);

    let ses = m.family_edit_begin(a).unwrap();
    assert_eq!(ses.members.iter().map(|x| x.0).collect::<Vec<_>>(), ["mesh", "mesh"]);
    same(union(&m, &ses.members), before);
    m.move_mesh(ses.members[1].1, (1.5, 0.0, 0.0)).unwrap();
    let top = m.op_top().unwrap();
    assert_eq!(m.family_edit_finish(&ses, &[]).unwrap(), a);
    assert_eq!(m.op_top().unwrap(), top + 1, "finishing is one undo step");
    assert_eq!(count(&m, "mesh"), 0);
    let wa1 = inst(&m, a);
    assert!((wa1.1[0] - wa0.1[0] - 1.5).abs() < 1e-9, "{wa0:?} {wa1:?}");
    m.undo().unwrap();
    same(inst(&m, a), wa0);
    m.family_edit_cancel(&ses).unwrap();

    let top = m.op_top().unwrap();
    let parts = m.family_explode(a).unwrap();
    assert_eq!(m.op_top().unwrap(), top + 1, "explode is one undo step");
    assert_eq!(parts.iter().map(|x| x.0).collect::<Vec<_>>(), ["mesh", "mesh"]);
    assert!(m.component(a).is_err());
    same(union(&m, &parts), before);
    m.undo().unwrap();
    assert_eq!((count(&m, "mesh"), m.components(None).unwrap()), (0, vec![a]));
    let mats = body_materials(&m, fam).join(" ");
    assert!(mats.contains("Steel") && mats.contains("Glass"), "{mats}");
}

#[test]
fn edit_in_place_cancel_restores_the_model() {
    let Fx { mut m, items, .. } = fx();
    let (fam, a) = m.family_capture("Dining set", Category::Furniture, &items).unwrap();
    let def0 = def_lines(&m, fam, "nest ");
    let top = m.op_top().unwrap();
    let ses = m.family_edit_begin(a).unwrap();
    let c = ses.members.iter().find(|x| x.0 == "comp").unwrap().1;
    m.delete_component(c).unwrap();
    m.family_edit_cancel(&ses).unwrap();
    assert_eq!(m.op_top().unwrap(), top);
    assert_eq!(m.components(None).unwrap(), vec![a]);
    assert_eq!(count(&m, "mesh"), 0);
    assert_eq!(def_lines(&m, fam, "nest "), def0);
}

#[test]
fn edit_in_place_asks_all_or_only_this_one_as_a_new_type() {
    use ddc_model::{Error, PartScope};
    let Fx { mut m, level, items, .. } = fx();
    let (fam, a) = m.family_capture("Dining set", Category::Furniture, &items).unwrap();
    let ct = m.component(a).unwrap().ctype;
    let b = m.add_component(&CompSpec::at(level, ct, 20.0, 5.0)).unwrap();
    let (def0, wb0) = (def_lines(&m, fam, "nest "), inst(&m, b));
    let ses = m.family_edit_begin(a).unwrap();
    assert_eq!(m.family_edit_users(&ses).unwrap(), 2);
    let added = add_tetra(&mut m, level, (8.0, 3.0, 3.0), "Steel");
    let e = m.family_edit_finish_as(&ses, &[], &PartScope::Ask).unwrap_err();
    assert!(matches!(e, Error::SharedType { users: 2, .. }), "{e}");
    let top = m.op_top().unwrap();
    let a2 = m.family_edit_finish_as(&ses, &[], &PartScope::ThisAsNewType("Dining set B".into())).unwrap();
    assert_eq!(a2, a);
    assert_eq!(m.op_top().unwrap(), top + 1, "one undo step");
    let nf = m.family_id("Dining set B").unwrap().expect("the new type");
    let nct = m.component(a).unwrap().ctype;
    assert_eq!(m.comp_types(nf).unwrap().iter().filter(|t| t.0 == nct).count(), 1, "only this one moved");
    assert_eq!(m.component(b).unwrap().ctype, ct);
    assert_eq!(def_lines(&m, fam, "nest "), def0, "the family of the others stays");
    same(inst(&m, b), wb0);
    assert_eq!(count(&m, "mesh"), 0, "the parts went into the new type");
    m.undo().unwrap();
    assert_eq!(m.family_id("Dining set B").unwrap(), None);
    assert_eq!(m.component(a).unwrap().ctype, ct);
    assert!(m.sql().query_row("SELECT count(*) FROM mesh WHERE id=?1", [added], |r| r.get::<_, i64>(0)).unwrap() == 1);
}

#[test]
fn only_the_drawing_layer_stays_out_of_the_way_of_edit_in_place() {
    let Fx { mut m, items, .. } = fx();
    let (fam, inst) = m.family_capture("Dining set", Category::Furniture, &items).unwrap();
    let def: String = m.sql().query_row("SELECT def FROM comp_family WHERE id=?1", [fam], |r| r.get(0)).unwrap();
    assert!(def.contains("host none\n"), "{def}");
    let mut opens = |param: &str| {
        let with = def.replacen("host none\n", &format!("host none\n{param}\n"), 1);
        m.sql().execute("UPDATE comp_family SET def=?1 WHERE id=?2", rusqlite::params![with, fam]).unwrap();
        let ses = m.family_edit_begin(inst);
        if let Ok(s) = &ses {
            m.family_edit_cancel(s).unwrap();
        }
        ses.map_err(|e| e.to_string())
    };
    assert_eq!(opens("param Layer text type \"A-1\"").err(), None);
    let e = opens("param Layer length type 1m").unwrap_err();
    assert!(e.contains("has parameters"), "a length of the user would be lost on finish: {e}");
}
