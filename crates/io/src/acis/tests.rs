// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::f64::consts::PI;

use super::fixture::*;
use super::token::Tok;
use super::{read, record, volume, Body, MESHED};
use crate::drawing_model::Underlay;
use crate::dxf::{self, DxfDocument, Entity, HeaderVar, Insert, Pair, RawSection};

/// Both storage forms give the same body.
fn body(s: &Shape) -> Body {
    let t = read(sat(s).as_bytes()).unwrap();
    let b = read(&sab(s)).unwrap();
    assert_eq!(t, b, "text and binary differ");
    t
}

/// A closed body whose volume is within `rel` of `want`.
fn check(s: &Shape, want: f64, rel: f64) -> Body {
    let b = body(s);
    assert!(b.closed);
    let v = volume(&b.pos, &b.tri);
    assert!((v / want - 1.0).abs() < rel, "volume {v}, expected {want}");
    b
}

fn near(a: [f64; 3], b: [f64; 3], tol: f64) {
    assert!((0..3).all(|k| (a[k] - b[k]).abs() <= tol), "{a:?} {b:?}");
}

#[test]
fn planar_bodies_are_exact() {
    let b = check(&cuboid(2.0, 3.0, 4.0), 24.0, 1e-12);
    assert_eq!((b.pos.len(), b.tri.len()), (8, 12));
    assert_eq!(b.bbox(), ([0.0; 3], [2.0, 3.0, 4.0]));
    let plan = b.plan();
    let corners: usize = plan.iter().map(|c| c.0.len()).sum();
    assert_eq!((plan.len(), corners, plan[0].1), (1, 4, true), "{plan:?}");
}

#[test]
fn round_bodies_keep_volume_and_extents() {
    let b = check(&cylinder(2.0, 1.0, 5.0, 0.0), PI * 4.0 * 5.0, 6e-3);
    near(b.bbox().0, [-2.0, -2.0, 0.0], 4e-2);
    near(b.bbox().1, [2.0, 2.0, 5.0], 4e-2);
    assert!(b.tri.len() < 1000, "{} triangles", b.tri.len());
    assert_eq!(b.plan().len(), 1, "one circle seen from above");
    check(&cylinder(2.0, 1.0, 5.0, 1.0), PI * 3.0 * 5.0, 6e-3);
    check(&cylinder(2.0, 0.5, 5.0, 0.0), PI * 2.0 * 5.0, 6e-3);
    check(&tip(3.0, 4.0), PI * 9.0 * 4.0 / 3.0, 6e-3);
    let b = check(&ball(2.0, None), 4.0 / 3.0 * PI * 8.0, 1.2e-2);
    assert!(b.tri.len() < 3_000, "{} triangles", b.tri.len());
    near(b.bbox().0, [-1.0, 0.0, 1.0], 4e-2);
    let b = check(&ring(5.0, 1.0, false), 2.0 * PI * PI * 5.0, 1.5e-2);
    assert!(b.tri.len() < 5_000, "{} triangles", b.tri.len());
    check(&ring(5.0, 1.0, true), PI * PI * 5.0 / 2.0, 1.5e-2);
    check(&quarter_spline(2.0, 3.0), PI * 3.0, 6e-3);
}

/// Round faces stored only as a curve and its motion.
#[test]
fn swept_faces_are_built_from_their_curves() {
    for kind in ["cylsur", "sumsur", "ruledsur"] {
        let b = check(&quarter_swept(kind, 2.0, 3.0), PI * 3.0, 8e-3);
        near(b.bbox().1, [2.0, 2.0, 3.0], 1e-9);
    }
    // the square of 2 + 2t(1 - t) over t
    let b = check(&barrel(6.0), PI * 6.0 * (4.0 + 8.0 / 6.0 + 4.0 / 30.0), 1.5e-2);
    assert!((b.bbox().1[0] - 2.5).abs() < 4e-2, "{:?}", b.bbox());
    // an axis elsewhere does not meet the edges: named, not built
    let mut s = barrel(6.0);
    let n = s.faces[0].0 .1.len();
    s.faces[0].0 .1[n - 7] = Tok::Num(0.5);
    let e = read(sat(&s).as_bytes()).unwrap_err();
    assert!(e.contains("surface spline rotsur"), "{e}");
}

/// Every place of the cut on the ball: around a pole of its parameters and beside them.
#[test]
fn a_cut_ball_keeps_the_right_side() {
    let r: f64 = 2.0;
    for n in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.6, 0.0, 0.8]] {
        for at in [-1.2, 0.0, 1.0, 1.9] {
            let h = r - at;
            let want = 4.0 / 3.0 * PI * r.powi(3) - PI * h * h * (3.0 * r - h) / 3.0;
            check(&ball(r, Some((n, at))), want, 2.5e-2);
        }
    }
}

#[test]
fn placement_moves_turns_mirrors_and_scales() {
    let mut s = cuboid(2.0, 3.0, 4.0);
    // quarter turn (x to y, y to -x), then twice the size, then the shift
    s.place = Some([0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, 30.0, 2.0]);
    let b = check(&s, 24.0 * 8.0, 1e-12);
    assert_eq!(b.bbox(), ([4.0, 20.0, 30.0], [10.0, 24.0, 38.0]));
    s.place = Some([-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert_eq!(check(&s, 24.0, 1e-12).bbox(), ([-2.0, 0.0, 0.0], [0.0, 3.0, 4.0]));
    s.place = Some([1.0, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert!(read(sat(&s).as_bytes()).unwrap_err().contains("placement"));
}

#[test]
fn a_region_is_an_open_face_with_its_hole() {
    let b = body(&region());
    assert!(!b.closed);
    let area: f64 = b
        .tri
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| b.pos[i as usize]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0
        })
        .sum();
    assert!((area - 15.0).abs() < 1e-12, "{area}");
    let plan = b.plan();
    assert_eq!(plan.iter().map(|c| (c.0.len(), c.1)).collect::<Vec<_>>(), vec![(4, true), (4, true)]);
}

/// The first versions have no history fields and no edge parameters and write directions as
/// numbers; an explicit record number may stand in front.
#[test]
fn older_text_without_history_fields() {
    let mut s = cuboid(1.0, 1.0, 1.0);
    s.place = Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 6.0, 7.0, 2.0]);
    let mut t = "106 0 1 0\n".to_string();
    for (k, l) in sat(&s).lines().skip(3).enumerate() {
        let l = l.replacen("$-1 -1 $-1", "$-1", 1);
        let mut w: Vec<&str> = l.split_whitespace().collect();
        if w[0] == "edge" {
            w.retain(|x| *x == "edge" || x.starts_with('$') || ["forward", "reversed", "#"].contains(x));
        }
        if ["edge", "coedge", "transform"].contains(&w[0]) {
            for x in &mut w {
                *x = match *x {
                    "forward" | "no_rotate" | "no_reflect" | "no_shear" => "0",
                    "reversed" | "rotate" | "reflect" => "1",
                    x => x,
                };
            }
        }
        let l = w.join(" ");
        t += &if l.starts_with("End") { l } else { format!("-{k} {l}\n") };
    }
    let b = read(t.as_bytes()).unwrap();
    assert!((volume(&b.pos, &b.tri) - 8.0).abs() < 1e-9);
    assert_eq!(b.bbox().0, [5.0, 6.0, 7.0]);
}

/// What is not understood refuses the body and says what it was.
#[test]
fn a_doubtful_body_is_refused_with_the_reason() {
    let why = |s: &Shape| read(sat(s).as_bytes()).unwrap_err();
    let good = cuboid(2.0, 3.0, 4.0);
    let mut s = good.clone();
    s.faces[2].0 .0 = "mystery-surface";
    assert_eq!(why(&s), "surface mystery");
    let mut s = good.clone();
    s.faces[2].0 = ("spline-surface", vec![Tok::Flag(false), Tok::Open, Tok::Word("rotsur".into()), Tok::Close]);
    assert_eq!(why(&s), "surface spline rotsur");
    let mut s = good.clone();
    s.faces.pop();
    assert_eq!(why(&s), "faces do not close the body");
    // a face that points inwards, a plane off its edges, an edge off its ends
    let mut s = good.clone();
    s.faces[0].1 = true;
    assert_eq!(why(&s), "surface plane: face loop runs the wrong way");
    let mut s = good.clone();
    s.faces[0].0 = plane([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
    assert_eq!(why(&s), "surface plane: edges leave their surface");
    let mut s = good.clone();
    s.verts[0] = [0.5, 0.5, 0.0];
    assert_eq!(why(&s), "edge ends leave their curve");
    let mut s = cylinder(2.0, 1.0, 5.0, 0.0);
    s.faces[0].1 = true;
    assert_eq!(why(&s), "surface cylinder: face loop runs the wrong way");
    // everything turned inside out at once
    let mut s = ball(2.0, None);
    s.faces[0].1 = true;
    assert_eq!(why(&s), "body turned inside out");
}

/// Damaged data is refused or still gives a sound body; it never panics.
#[test]
fn damaged_data_never_panics() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    let shapes = [
        cuboid(2.0, 3.0, 4.0),
        cylinder(2.0, 0.5, 5.0, 0.0),
        tip(3.0, 4.0),
        ball(2.0, Some(([1.0, 0.0, 0.0], 1.0))),
        ring(5.0, 1.0, true),
        quarter_spline(2.0, 3.0),
    ];
    let words = ["$0", "$5", "$-1", "$99999999999", "-1", "0", "1e308", "nan", "{", "}", "#", "reversed", "@9999999 x", "body", "ref"];
    for s in &shapes {
        let (text, bin) = (sat(s), sab(s));
        for k in 0..150 {
            let mut b = bin.clone();
            for _ in 0..1 + k % 4 {
                let at = 15 + rnd(b.len() - 15);
                b[at] = rnd(256) as u8;
            }
            if k % 5 == 0 {
                b.truncate(rnd(b.len()));
            }
            let mut t: Vec<&str> = text.split(' ').collect();
            for _ in 0..1 + k % 4 {
                let at = rnd(t.len());
                t[at] = words[rnd(words.len())];
            }
            let mut t = t.join(" ");
            if k % 5 == 0 {
                t.truncate(rnd(t.len()));
            }
            for d in [b, t.into_bytes()] {
                if let Ok(b) = read(&d) {
                    assert!(b.pos.iter().flatten().all(|c| c.is_finite()));
                    assert!(b.tri.iter().flatten().all(|i| (*i as usize) < b.pos.len()));
                    b.plan();
                }
            }
        }
    }
    for d in [&b""[..], b"ACIS BinaryFile", b"ASM BinaryFile8\x01", b"700", b"700 0 1 0\n\n\n#", b"\xff\xfe\x00"] {
        assert!(read(d).is_err());
    }
}

fn doc(entities: Vec<Entity>, blocks: Vec<dxf::Block>) -> DxfDocument {
    let unit = HeaderVar { name: "$INSUNITS".into(), values: vec![Pair::new(70, "4")] };
    DxfDocument { header: vec![unit], entities, blocks, ..Default::default() }
}

fn solid(s: &Shape) -> Entity {
    Entity::Unknown(dxf_record("3DSOLID", "S", s))
}

fn meshes(m: &ddc_model::Model) -> Vec<(Vec<[f64; 3]>, Vec<[u32; 3]>)> {
    let mut st = m.sql().prepare("SELECT positions, indices FROM mesh ORDER BY id").unwrap();
    let rows = st.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))).unwrap();
    rows.map(|r| {
        let (p, t) = r.unwrap();
        let f: Vec<f64> = p.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect();
        let i: Vec<u32> = t.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        (
            f.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            i.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
        )
    })
    .collect()
}

/// A solid of a millimetre drawing becomes a mesh in metres and its outline in plan; a mirrored
/// and scaled insert of the same solid keeps its outside out. One undo takes all of it back.
#[test]
fn solids_of_a_drawing_reach_the_model() {
    let block = dxf::Block { entities: vec![solid(&cuboid(1000.0, 2000.0, 3000.0))], ..dxf::Block::new("B") };
    let ins = Insert {
        block: "B".into(),
        pos: [10_000.0, 0.0, 500.0],
        scale: [-2.0, 1.0, 1.0],
        ..Default::default()
    };
    let d = doc(vec![solid(&cuboid(1000.0, 2000.0, 3000.0)), Entity::Insert(ins)], vec![block]);
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let rep = dxf::import_into(&mut m, &d).unwrap();
    assert_eq!((rep.solids, rep.skipped_unknown, rep.polylines), (2, 0, 2), "{rep:?}");
    let got = meshes(&m);
    let v: Vec<f64> = got.iter().map(|(p, t)| volume(p, t)).collect();
    assert!((v[0] - 6.0).abs() < 1e-9 && (v[1] - 12.0).abs() < 1e-9, "{v:?}");
    let xs = || got[1].0.iter().map(|p| p[0]);
    assert!((xs().fold(f64::MAX, f64::min) - 8.0).abs() < 1e-9);
    assert!((xs().fold(f64::MIN, f64::max) - 10.0).abs() < 1e-9);
    assert!((got[1].0.iter().map(|p| p[2]).fold(f64::MAX, f64::min) - 0.5).abs() < 1e-9);
    m.undo().unwrap();
    assert!(meshes(&m).is_empty());
    let n: i64 = m.sql().query_row("SELECT count(*) FROM d_polyline", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);

    let u = Underlay::from_dxf(&d, 0.001);
    assert!(u.unknown.is_empty(), "{:?}", u.unknown);
    let (lo, hi) = u.bbox().unwrap();
    assert!((lo.0.abs() + lo.1.abs()) < 1e-9 && (hi.0 - 10.0).abs() < 1e-9 && (hi.1 - 2.0).abs() < 1e-9);
}

#[test]
fn a_solid_the_drawing_hides_does_not_become_a_mesh() {
    let with = |code: i32, v: &str| {
        let mut s = solid(&cuboid(1000.0, 2000.0, 3000.0));
        let Entity::Unknown(r) = &mut s else { unreachable!() };
        r.retain(|p| p.code != code);
        r.insert(1, Pair::new(code, v));
        s
    };
    let mut d = doc(vec![with(8, "0"), with(60, "1"), with(8, "Off")], vec![]);
    d.layers = vec![dxf::Layer { name: "OFF".into(), flags: 1, color: 7, linetype: "CONTINUOUS".into(), extra: vec![] }];
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let rep = dxf::import_into(&mut m, &d).unwrap();
    assert_eq!((rep.solids, rep.polylines, meshes(&m).len()), (1, 1, 1), "{rep:?}");
}

/// A family made of an imported solid holds nothing but its body: it is edited in place and
/// exploded, one undo step each.
#[test]
fn a_family_of_an_imported_solid_is_edited_and_exploded() {
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    m.add_level("Ground", 0.0).unwrap();
    dxf::import_into(&mut m, &doc(vec![solid(&cuboid(1000.0, 2000.0, 3000.0))], vec![])).unwrap();
    let id: i64 = m.sql().query_row("SELECT id FROM mesh", [], |r| r.get(0)).unwrap();
    let cat = ddc_geom::component::Category::Generic;
    let (_, inst) = m.family_capture("Part", cat, &[("mesh", id)]).unwrap();
    let s = m.family_edit_begin(inst).unwrap();
    assert_eq!(s.members.len(), 1);
    m.move_mesh(s.members[0].1, (1.0, 0.0, 0.0)).unwrap();
    let top = m.op_top().unwrap();
    m.family_edit_finish(&s, &[]).unwrap();
    assert_eq!(m.op_top().unwrap(), top + 1);
    let parts = m.family_explode(inst).unwrap();
    assert_eq!((parts.len(), m.op_top().unwrap()), (1, top + 2));
    let got = meshes(&m);
    assert!((volume(&got[0].0, &got[0].1) - 6.0).abs() < 1e-9);
    let x = got[0].0.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
    assert!((x - 1.0).abs() < 1e-9, "moved by 1 m: {x}");
    m.undo().unwrap();
    assert!(meshes(&m).is_empty() && m.component(inst).is_ok());
}

/// A solid of a placed block becomes a family that has the name of the block, the layer as a
/// parameter and the material; the layer stays when the family is edited in place.
#[test]
fn a_solid_becomes_a_family_with_its_name_layer_and_material() {
    let mut s = solid(&cuboid(1000.0, 2000.0, 3000.0));
    let Entity::Unknown(r) = &mut s else { unreachable!() };
    r.iter_mut().find(|p| p.code == 8).unwrap().value = "0".into();
    r.insert(1, Pair::new(420, "16711680"));
    let block = dxf::Block { entities: vec![s], ..dxf::Block::new("Part") };
    let mut ins = Insert { block: "PART".into(), ..Default::default() };
    ins.common.layer = "Pipes #2".into();
    let d = doc(vec![Entity::Insert(ins)], vec![block]);
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    m.add_level("Ground", 0.0).unwrap();
    dxf::import_into(&mut m, &d).unwrap();
    let id: i64 = m.sql().query_row("SELECT id FROM mesh", [], |r| r.get(0)).unwrap();
    let items = [("mesh", id)];
    assert_eq!(m.drawing_body_color(id).unwrap(), Some(0xFF0000));
    m.mesh_cache_build(&mut |_, _| true).unwrap();
    assert!(m.instanced_mesh_ids().unwrap().is_empty(), "drawn in its own colour");
    assert_eq!(m.family_name_for(&items).unwrap().as_deref(), Some("Part"));
    let layer = |m: &ddc_model::Model| {
        let p = m.props("mesh", id).unwrap().into_iter().find(|p| p.0 == ddc_model::LAYER_KEY);
        format!("{:?}", p.map(|p| p.1))
    };
    assert!(layer(&m).contains("Pipes #2"));
    // a layer name that a definition cannot hold is left out of the family
    let (fam, _) = m.family_capture("Part", ddc_geom::component::Category::Generic, &items).unwrap();
    assert!(m.family(fam).unwrap().param("Layer").is_none());
    m.undo().unwrap();
    m.set_prop("mesh", id, "Layer", Some(("Pipes".to_string().into(), ""))).unwrap();
    let (fam, inst) = m.family_capture("Part", ddc_geom::component::Category::Generic, &items).unwrap();
    let f = format!("{:?}", m.family(fam).unwrap().param("Layer").map(|p| &p.default));
    assert!(f.contains("Pipes"), "{f}");
    let def = |m: &ddc_model::Model| -> String {
        m.sql().query_row("SELECT def FROM comp_family WHERE id=?1", [fam], |r| r.get(0)).unwrap()
    };
    assert!(def(&m).contains("mat(\"Pipes  2 FF0000\")"));
    let e = m.family_edit_begin(inst).unwrap();
    let part: i64 = m.sql().query_row("SELECT id FROM mesh", [], |r| r.get(0)).unwrap();
    m.move_mesh(part, (1.0, 0.0, 0.0)).unwrap();
    m.family_edit_finish(&e, &[]).unwrap();
    assert!(def(&m).contains("param Layer text type \"Pipes\""));
}

/// A solid that cannot be read is named with the reason, in both ways of opening a drawing.
#[test]
fn an_unread_solid_is_named_with_its_surface() {
    let mut s = cuboid(1.0, 1.0, 1.0);
    s.faces[2].0 .0 = "mystery-surface";
    let d = doc(vec![solid(&s)], vec![]);
    let name = "3DSOLID (surface mystery)";
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let rep = dxf::import_into(&mut m, &d).unwrap();
    assert_eq!(rep.dropped_types.get(name), Some(&1), "{rep:?}");
    assert_eq!((rep.dropped.get("solid"), rep.solids), (Some(&1), 0));
    assert_eq!(Underlay::from_dxf(&d, 1.0).unknown.get(name), Some(&1));
}

/// From version 2013 on the data lies in a section of its own.
#[test]
fn data_section_is_joined_by_handle() {
    let hex = |b: &[u8]| record::hex_pairs(b);
    let mut pairs = vec![Pair::new(70, "2"), Pair::new(0, "ACDSSCHEMA"), Pair::new(90, "0")];
    for (h, s) in [("2a", cuboid(1.0, 2.0, 3.0)), ("FF", cuboid(9.0, 9.0, 9.0))] {
        pairs.extend([Pair::new(0, "ACDSRECORD"), Pair::new(90, "1"), Pair::new(2, "AcDbDs::ID")]);
        pairs.extend([Pair::new(320, h), Pair::new(2, "ASM_Data"), Pair::new(94, "1")]);
        pairs.extend(hex(&sab(&s)));
    }
    let bare = |h: &str| Entity::Unknown(vec![Pair::new(0, "3DSOLID"), Pair::new(5, h), Pair::new(8, "0")]);
    let mut d = doc(vec![bare("2A"), bare("2B")], vec![]);
    d.other_sections.push(RawSection { name: "ACDSDATA".into(), pairs });
    record::attach(&mut d);
    let read = |e: &Entity| match e {
        Entity::Unknown(r) => record::body(r),
        _ => None,
    };
    let b = read(&d.entities[0]).unwrap().unwrap();
    assert!((volume(&b.pos, &b.tri) - 6.0).abs() < 1e-12);
    assert!(read(&d.entities[1]).is_none());
    let before = d.clone();
    record::attach(&mut d);
    assert_eq!(d, before, "joined once");
}

/// A drawing larger than the memory of read bodies: the job reads them all, the import after it
/// builds none on its own thread.
#[test]
fn bodies_read_ahead_are_not_built_again() {
    let d = doc((1..=6).map(|r| solid(&ball(r as f64, None))).collect(), vec![]);
    let of = d.clone();
    let c = crate::job::Progress::default();
    let held = std::thread::scope(|s| s.spawn(|| dxf::read_solids(&of, &c).unwrap()).join().unwrap());
    let before = MESHED.with(|n| n.get());
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    assert_eq!(dxf::import_into(&mut m, &d).unwrap().solids, 6);
    assert!(Underlay::from_dxf(&d, 0.001).unknown.is_empty());
    assert_eq!(MESHED.with(|n| n.get()), before, "a body was built by the import");
    drop(held);

    let c = crate::job::Progress::default();
    c.cancel();
    let e = dxf::read_solids(&doc(vec![solid(&ball(7.0, None))], vec![]), &c).unwrap_err();
    assert!(e.to_string().contains(crate::job::CANCELLED), "{e}");
}
