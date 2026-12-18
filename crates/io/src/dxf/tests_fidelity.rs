// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a drawing holds must arrive, or be named in the report.
use super::*;
use crate::drawing_model::Underlay;

fn raw(kind: &str, pairs: &[(i32, &str)]) -> Entity {
    let mut v = vec![Pair::new(0, kind), Pair::new(8, "L")];
    v.extend(pairs.iter().map(|(c, s)| Pair::new(*c, *s)));
    Entity::Unknown(v)
}

fn doc(entities: Vec<Entity>, blocks: Vec<Block>) -> DxfDocument {
    DxfDocument { entities, blocks, ..Default::default() }
}

fn import(d: &DxfDocument) -> (ddc_model::Model, ImportReport) {
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let rep = import_into(&mut m, d).unwrap();
    assert_eq!(rep.dropped.values().sum::<usize>(), rep.skipped_unknown);
    assert_eq!(rep.dropped_types.values().sum::<usize>(), rep.skipped_unknown);
    (m, rep)
}

fn num(m: &ddc_model::Model, sql: &str) -> f64 {
    m.sql().query_row(&format!("SELECT CAST(({sql}) AS REAL)"), [], |r| r.get(0)).unwrap()
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} vs {b}");
}

fn seg(x: f64) -> Entity {
    Entity::Line(Line { common: Common::on_layer("0"), start: [0.0; 3], end: [x, 0.0, 0.0] })
}

fn block(name: &str, entities: Vec<Entity>) -> Block {
    let mut b = Block::new(name);
    b.entities = entities;
    b
}

fn ins(name: &str) -> Insert {
    Insert { common: Common::on_layer("0"), block: name.into(), ..Default::default() }
}

/// Layer "0" with the extrusion CAD leaves after a mirror.
fn mirrored() -> Common {
    let mut c = Common::on_layer("0");
    c.extra = vec![Pair::new(210, "0"), Pair::new(220, "0"), Pair::new(230, "-1")];
    c
}

#[test]
fn old_polylines_and_solids_are_imported() {
    let (m, rep) = import(&doc(
        vec![
            raw("POLYLINE", &[(66, "1"), (70, "1")]),
            raw("VERTEX", &[(10, "0"), (20, "0")]),
            raw("VERTEX", &[(10, "4"), (20, "0")]),
            raw("VERTEX", &[(10, "4"), (20, "3")]),
            raw("SEQEND", &[]),
            raw(
                "SOLID",
                &[(10, "0"), (20, "0"), (11, "1"), (21, "0"), (12, "0"), (22, "1"), (13, "1"), (23, "1")],
            ),
        ],
        vec![],
    ));
    assert_eq!((rep.polylines, rep.hatches, rep.skipped_unknown), (1, 1, 0), "{rep:?}");
    near(num(&m, "SELECT count(*) FROM d_vertex v JOIN d_polyline p ON p.id=v.polyline WHERE p.hatch IS NULL OR p.hatch=''"), 3.0);
    near(num(&m, "SELECT count(*) FROM d_polyline WHERE hatch='SOLID'"), 1.0);
}

#[test]
fn a_dimension_comes_as_its_picture_or_is_named() {
    let d = doc(
        vec![raw("DIMENSION", &[(2, "*D1")]), raw("DIMENSION", &[(2, "*D9")])],
        vec![block("*D1", vec![seg(2.0)]), block("*D2", vec![seg(9.0)])],
    );
    let (m, rep) = import(&d);
    assert_eq!((rep.inserts, rep.blocks), (1, 1), "only the used picture: {rep:?}");
    near(num(&m, "SELECT max(x2) FROM d_line"), 2.0);
    assert_eq!(rep.dropped.get("dimension"), Some(&1));
}

#[test]
fn copies_of_dynamic_blocks_are_imported_and_names_ignore_case() {
    let d = doc(
        vec![Entity::Insert(ins("*u7")), Entity::Insert(ins("DOOR"))],
        vec![block("*U7", vec![seg(1.0)]), block("Door", vec![seg(2.0)]), block("*Model_Space", vec![])],
    );
    let (_, rep) = import(&d);
    assert_eq!((rep.inserts, rep.skipped_inserts, rep.blocks), (2, 0, 2), "{rep:?}");
}

#[test]
fn a_block_that_holds_itself_through_a_dimension_is_cut() {
    let d = doc(
        vec![Entity::Insert(ins("A"))],
        vec![block("A", vec![raw("DIMENSION", &[(2, "*D1")])]), block("*D1", vec![Entity::Insert(ins("a"))])],
    );
    let (_, rep) = import(&d);
    assert!(rep.cyclic_inserts > 0, "{rep:?}");
}

#[test]
fn mirrored_objects_land_where_they_are_drawn() {
    let v = |x, bulge| LwVertex { x, y: 0.0, bulge, ..Default::default() };
    let mut i = ins("B");
    (i.common, i.pos) = (mirrored(), [5.0, 1.0, 0.0]);
    let d = doc(
        vec![
            Entity::Arc(Arc {
                common: mirrored(),
                center: [3.0, 0.0, 0.0],
                radius: 1.0,
                start_angle: 0.0,
                end_angle: 90.0,
            }),
            Entity::LwPolyline(LwPolyline { common: mirrored(), flags: 0, vertices: vec![v(7.0, 0.5), v(8.0, 0.0)] }),
            Entity::Insert(i),
        ],
        vec![block("B", vec![seg(1.0)])],
    );
    let (m, _) = import(&d);
    near(num(&m, "SELECT cx FROM d_arc"), -3.0);
    let a0 = num(&m, "SELECT a0 FROM d_arc");
    near(a0.sin(), 1.0);
    near(num(&m, "SELECT min(x) FROM d_vertex"), -8.0);
    near(num(&m, "SELECT bulge FROM d_vertex WHERE idx=0"), -0.5);
    near(num(&m, "SELECT x FROM d_insert"), -5.0);
    near(num(&m, "SELECT sx FROM d_insert"), -1.0);
}

#[test]
fn mirrored_texts_of_an_underlay_land_where_they_are_drawn() {
    let t = Text { common: mirrored(), pos: [3.0, 2.0, 0.0], height: 1.0, text: "A".into(), ..Default::default() };
    let mt = MText { common: mirrored(), pos: [4.0, 2.0, 0.0], height: 1.0, text: "M".into(), ..Default::default() };
    let d = doc(
        vec![Entity::Text(t), Entity::Insert(ins("B"))],
        vec![block("B", vec![Entity::MText(mt)])],
    );
    let u = Underlay::from_dxf(&d, 1.0);
    let x = |s: &str| u.texts.iter().find(|t| t.text == s).unwrap().pos.0;
    near(x("A"), -3.0);
    near(x("M"), 4.0);
}

#[test]
fn a_block_array_gives_every_copy() {
    let mut i = ins("B");
    i.rotation = 90.0;
    i.common.extra = vec![Pair::new(70, "3"), Pair::new(71, "2"), Pair::new(44, "10"), Pair::new(45, "5")];
    let (m, rep) = import(&doc(vec![Entity::Insert(i)], vec![block("B", vec![seg(1.0)])]));
    assert_eq!(rep.inserts, 6);
    near(num(&m, "SELECT max(y) FROM d_insert"), 20.0);
    near(num(&m, "SELECT min(x) FROM d_insert"), -5.0);
}

#[test]
fn a_multiline_draws_each_of_its_elements() {
    let mut p = vec![(70, "0"), (71, "1"), (72, "2"), (73, "2")];
    for x in ["0", "6"] {
        p.extend([(11, x), (21, "0"), (12, "1"), (22, "0"), (13, "0"), (23, "1")]);
        p.extend([(74, "2"), (41, "0.1"), (41, "0"), (75, "0"), (74, "1"), (41, "-0.1"), (75, "0")]);
    }
    let (m, rep) = import(&doc(vec![raw("MLINE", &p)], vec![]));
    assert_eq!((rep.polylines, rep.skipped_unknown), (2, 0), "{rep:?}");
    near(num(&m, "SELECT max(y) FROM d_vertex"), 0.1);
    near(num(&m, "SELECT min(y) FROM d_vertex"), -0.1);
    near(num(&m, "SELECT max(x) FROM d_vertex"), 6.0);
}

#[test]
fn faces_and_meshes_come_as_their_visible_edges() {
    let tri = [(10, "0"), (20, "0"), (11, "1"), (21, "0"), (12, "0"), (22, "1"), (13, "0"), (23, "1")];
    let mut open = tri.to_vec();
    open.push((70, "8"));
    let mut none = tri.to_vec();
    none.push((70, "15"));
    let mut mesh = vec![(91, "0"), (92, "6")];
    for (x, y) in [("0", "0"), ("1", "0"), ("2", "0"), ("0", "1"), ("1", "1"), ("2", "1")] {
        mesh.extend([(10, x), (20, y), (30, "0")]);
    }
    mesh.push((93, "10"));
    mesh.extend(["4", "0", "1", "4", "3", "4", "1", "2", "5", "4"].map(|v| (90, v)));
    let (_, rep) = import(&doc(vec![raw("3DFACE", &tri)], vec![]));
    assert_eq!((rep.polylines, rep.lines, rep.skipped_unknown), (1, 0, 0), "{rep:?}");
    let (_, rep) = import(&doc(vec![raw("3DFACE", &open), raw("3DFACE", &none)], vec![]));
    assert_eq!((rep.polylines, rep.lines, rep.skipped_unknown), (0, 2, 0), "{rep:?}");
    let (_, rep) = import(&doc(vec![raw("MESH", &mesh)], vec![]));
    assert_eq!((rep.lines, rep.skipped_unknown), (7, 0), "a shared edge once: {rep:?}");
}

#[test]
fn what_is_left_out_is_named() {
    let mut x = block("SITE", vec![]);
    x.flags = 4;
    let mut d = doc(
        vec![seg(1.0), raw("POINT", &[(8, "DEFPOINTS")]), raw("XLINE", &[]), Entity::Insert(ins("GONE"))],
        vec![x],
    );
    let Entity::Unknown(p) = &mut d.entities[1] else { panic!() };
    p.remove(1); // the helper's own layer
    d.unread.insert("SHAPE".into(), 2);
    let (_, rep) = import(&d);
    let want: Vec<(String, usize)> = vec![("SHAPE".into(), 2), ("XLINE".into(), 1), ("XREF SITE".into(), 1)];
    assert_eq!(rep.dropped_types.into_iter().collect::<Vec<_>>(), want);
    assert_eq!(rep.skipped_inserts, 1);
    let u = Underlay::from_dxf(&d, 1.0);
    assert_eq!(u.unknown.get("SHAPE"), Some(&2), "{:?}", u.unknown);
    assert_eq!(u.unknown.get("XREF SITE"), Some(&1), "{:?}", u.unknown);
    assert_eq!(u.unknown.get("INSERT (block not in the file)"), Some(&1), "{:?}", u.unknown);
    assert!(!u.unknown.contains_key("POINT"), "{:?}", u.unknown);
}

#[test]
fn paper_layout_objects_stay_out_of_the_model_and_are_counted() {
    let line = |paper: &str, x: &str| format!("0\nLINE\n8\n0\n{paper}10\n0\n20\n0\n11\n{x}\n21\n0\n");
    let file = |body: String| format!("0\nSECTION\n2\nENTITIES\n{body}0\nENDSEC\n0\nEOF\n");
    let d = read_str(&file(line("", "3") + &line("67\n1\n", "400"))).unwrap();
    let (m, rep) = import(&d);
    assert_eq!((rep.lines, rep.paper), (1, 1), "{rep:?}");
    near(num(&m, "SELECT max(x2) FROM d_line"), 3.0);
    // a file drawn only on paper still opens
    let (_, rep) = import(&read_str(&file(line("67\n1\n", "400"))).unwrap());
    assert_eq!((rep.lines, rep.paper), (1, 0), "{rep:?}");
}

#[test]
fn a_block_of_hatches_alone_cannot_pass_the_coordinate_limit() {
    let ring = |x: f64| vec![(0.0, 0.0), (x, 0.0), (x, x), (0.0, x)];
    let hatch = super::lower::hatch_record(&Common::on_layer("0"), &[ring(1e6)], "SOLID");
    let solid = raw(
        "SOLID",
        &[(10, "0"), (20, "0"), (11, "1e6"), (21, "0"), (12, "0"), (22, "1e6"), (13, "1e6"), (23, "1e6")],
    );
    for (what, e) in [("hatch", Entity::Unknown(hatch)), ("solid", solid)] {
        // the scale itself is allowed: only the content at 1e6 m times 1e6 is out of reach
        let mut far = ins("B");
        far.scale = [1e6, 1e6, 1.0];
        let d = doc(vec![Entity::Insert(far), Entity::Insert(ins("B"))], vec![block("B", vec![e])]);
        let (_, rep) = import(&d);
        assert_eq!((rep.hatches, rep.inserts, rep.skipped_unknown), (1, 1, 1), "{what}: {rep:?}");
    }
}

#[test]
fn all_block_arrays_share_one_limit() {
    let array = |cols: &str| {
        let mut i = ins("B");
        i.common.extra = vec![Pair::new(70, cols), Pair::new(44, "2")];
        Entity::Insert(i)
    };
    let d = doc(
        vec![array("6"), array("6"), array("4"), Entity::Insert(ins("B"))],
        vec![block("B", vec![seg(1.0)])],
    );
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let rep = super::bridge::import_with(&mut m, &d, 10).unwrap();
    assert_eq!((rep.inserts, rep.array_limit), (6 + 4 + 1, 6), "{rep:?}");
    // a count past any sane drawing is refused as a whole, not cut short
    let (_, rep) = import(&doc(vec![array("20000000")], vec![block("B", vec![seg(1.0)])]));
    assert_eq!((rep.inserts, rep.array_limit), (0, 20_000_000), "{rep:?}");
}

#[test]
fn an_old_polyline_on_paper_is_one_object_and_its_vertices_stay_out() {
    let d = doc(
        vec![
            raw("POLYLINE", &[(67, "1"), (66, "1")]),
            raw("VERTEX", &[(10, "0"), (20, "0")]),
            raw("VERTEX", &[(10, "9"), (20, "0")]),
            raw("SEQEND", &[]),
            seg(1.0),
        ],
        vec![],
    );
    let (_, rep) = import(&d);
    assert_eq!((rep.polylines, rep.lines, rep.paper, rep.skipped_unknown), (0, 1, 1, 0), "{rep:?}");
}
