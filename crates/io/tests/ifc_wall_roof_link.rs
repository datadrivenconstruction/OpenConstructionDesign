// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls that follow a roof still do after our own IFC file is imported.

use ddc_geom::{mesh_fit::Fit, v2};
use ddc_io::ifc::{export_ifc_with, import_ifc, import_plan, plan_bytes, IfcOptions, IfcSchema};
use ddc_model::{LayerSpec, Model, OpeningSpec, RoofKind, RoofSpec, WallSpec};

const SCHEMAS: [IfcSchema; 2] = [IfcSchema::Ifc4, IfcSchema::Ifc2x3];

/// Profile, core, mode and place of its roof among the roofs, per wall.
type Link = (Option<String>, Option<String>, i64, Option<usize>);

fn links(m: &Model) -> Vec<Link> {
    let mut st = m.sql().prepare("SELECT id FROM roof ORDER BY id").unwrap();
    let roofs: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let mut st = m.sql().prepare("SELECT top_profile, top_core, top_auto, top_roof FROM wall ORDER BY id").unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, Option<i64>>(3)?))).unwrap();
    rows.map(Result::unwrap)
        .map(|(top, core, auto, roof)| (top, core, auto, roof.map(|r| roofs.iter().position(|x| *x == r).expect("its roof"))))
        .collect()
}

fn linked(m: &Model) -> usize {
    links(m).iter().filter(|l| l.3.is_some()).count()
}

fn text(m: &Model, schema: IfcSchema) -> String {
    let opts = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    export_ifc_with(m, &opts).unwrap().0
}

fn read(text: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, text.as_bytes()).unwrap();
    m
}

fn slopes(deg: f64) -> RoofKind {
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    RoofKind::Footprint { ring, slopes: vec![Some(deg), None, Some(deg), None], mansard: None }
}

/// Four walls under a gable roof, a window in one gable; with `lined` the core ends above the finish.
fn house(lined: bool) -> (Model, Vec<i64>, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.5).unwrap();
    let layer = |n: &str, thickness| LayerSpec { material: n.into(), thickness };
    let mut roof = vec![layer("Tiles", 0.05), layer("Rafters", 0.15)];
    let mut wall = vec![layer("Brick", 0.2)];
    if lined {
        roof.push(layer("Board", 0.02));
        wall.push(layer("Plaster", 0.02));
    }
    let slab_type = m.add_slab_type("Roof", &roof).unwrap();
    let wall_type = m.add_wall_type("W", &wall).unwrap();
    let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let walls: Vec<i64> = (0..4)
        .map(|i| {
            let s = WallSpec { level, wall_type, a: p[i], b: p[(i + 1) % 4], base_offset: 0.0, height: 3.0, offset0: None };
            m.add_wall(&s).unwrap()
        })
        .collect();
    let o = OpeningSpec { along: 3.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() };
    m.add_opening(walls[1], &o).unwrap();
    let s = RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind: slopes(35.0) };
    let roof = m.add_roof(&s).unwrap();
    assert!(linked(&m) >= 2, "the gables follow the roof: {:?}", links(&m));
    assert_eq!(links(&m).iter().any(|l| l.1.is_some()), lined, "own core top");
    (m, walls, roof)
}

/// Moves the first entity of `class` up by `dz` through its placement, as another program would.
fn raise(text: &str, class: &str, dz: f64) -> String {
    let line = text.lines().find(|l| l.contains(&format!("={class}("))).expect("an entity");
    let head = format!("{}=IFCLOCALPLACEMENT(", line.split(',').nth(5).expect("a placement"));
    let mut moved = false;
    let mut out = String::new();
    for line in text.lines() {
        match line.strip_prefix(&head).and_then(|r| r.split_once(',')) {
            Some((parent, axis)) => {
                moved = true;
                let axis = axis.trim_end_matches(");");
                out += &format!("#9000000=IFCCARTESIANPOINT((0.,0.,{dz:?}));\n#9000001=IFCAXIS2PLACEMENT3D(#9000000,$,$);\n");
                out += &format!("#9000002=IFCLOCALPLACEMENT({parent},#9000001);\n{head}#9000002,{axis});\n");
            }
            None => {
                out += line;
                out.push('\n');
            }
        }
    }
    assert!(moved, "no placement");
    out
}

#[test]
fn walls_follow_the_same_roof_after_a_trip() {
    for lined in [false, true] {
        let (m, ..) = house(lined);
        for schema in SCHEMAS {
            let back = read(&text(&m, schema));
            assert_eq!(links(&back), links(&m), "{schema:?} lined {lined}, first trip");
            let again = read(&text(&back, schema));
            assert_eq!(links(&again), links(&m), "{schema:?} lined {lined}, second trip");
        }
    }
}

#[test]
fn a_steeper_roof_takes_its_walls_along_after_a_trip() {
    for schema in SCHEMAS {
        let (mut m, _, roof) = house(true);
        let mut back = read(&text(&m, schema));
        let was = links(&back);
        for (m, id) in [(&mut m, roof), (&mut back, 0)] {
            let id = if id == 0 { m.sql().query_row("SELECT id FROM roof", [], |r| r.get(0)).unwrap() } else { id };
            let mut s = m.roof(id).unwrap();
            s.kind = slopes(45.0);
            m.update_roof(id, &s).unwrap();
        }
        assert_ne!(links(&back), was, "{schema:?}: the walls moved");
        assert_eq!(links(&back), links(&m), "{schema:?}");
    }
}

#[test]
fn a_choice_made_by_hand_survives_the_trip() {
    let (mut m, walls, roof) = house(false);
    m.detach_wall_top(walls[1]).unwrap();
    m.attach_wall_top(walls[3], roof).unwrap();
    let want = links(&m);
    assert_eq!((want[1].2, want[1].3), (2, None), "released");
    assert_eq!((want[3].2, want[3].3), (0, Some(0)), "attached by hand");
    for schema in SCHEMAS {
        assert_eq!(links(&read(&text(&m, schema))), want, "{schema:?}");
    }
}

#[test]
fn a_file_without_our_properties_keeps_fixed_tops() {
    let (m, ..) = house(true);
    for schema in SCHEMAS {
        let back = read(&text(&m, schema).replace("'DDC_", "'XXX_"));
        assert!(links(&back).iter().all(|l| l.1.is_none() && l.2 == 0 && l.3.is_none()), "{schema:?}: {:?}", links(&back));
        assert!(links(&back).iter().any(|l| l.0.is_some()), "{schema:?}: tops come from the bodies");
    }
}

#[test]
fn a_body_changed_elsewhere_is_not_linked() {
    let (m, ..) = house(false);
    assert!(links(&m)[0].3.is_some(), "the first wall follows the roof");
    for schema in SCHEMAS {
        let t = text(&m, schema);
        assert_eq!(linked(&read(&raise(&t, "IFCROOF", 1.0))), 0, "{schema:?}: the roof was moved");
        let wall = if t.contains("=IFCWALL(") { "IFCWALL" } else { "IFCWALLSTANDARDCASE" };
        assert_eq!(linked(&read(&raise(&t, wall, 0.3))), linked(&m) - 1, "{schema:?}: one wall was moved");
    }
}

#[test]
fn importing_again_neither_loses_nor_revives_a_link() {
    for schema in SCHEMAS {
        let (mut m, walls, _) = house(true);
        let t = text(&m, schema);
        let mut back = read(&t);
        import_ifc(&mut back, t.as_bytes()).unwrap();
        assert_eq!(links(&back), links(&m), "{schema:?}: the same file again");

        // another program changed one wall and dropped what it states: its body stands alone
        let was = links(&m);
        m.set_wall_top_profile(walls[1], Some(&[(0.0, 2.6), (8.0, 2.8)])).unwrap();
        import_ifc(&mut back, text(&m, schema).replace("'DDC_WallTop'", "'XXX_WallTop'").as_bytes()).unwrap();
        let now = links(&back);
        assert_ne!(now[1].0, was[1].0, "{schema:?}: the changed wall");
        assert_eq!((&now[1].1, now[1].2, now[1].3), (&None, 0, None), "{schema:?}: the changed wall");
        assert_eq!((&now[0], &now[2], &now[3]), (&was[0], &was[2], &was[3]), "{schema:?}: the others");

        // released here: the unchanged file does not attach it again
        let mut back = read(&t);
        let id: i64 = back.sql().query_row("SELECT id FROM wall ORDER BY id LIMIT 1 OFFSET 1", [], |r| r.get(0)).unwrap();
        back.detach_wall_top(id).unwrap();
        let want = links(&back);
        import_ifc(&mut back, t.as_bytes()).unwrap();
        assert_eq!(links(&back), want, "{schema:?}: released by hand");
    }
}

fn again(m: &mut Model, text: &str) {
    import_ifc(m, text.as_bytes()).unwrap();
}

/// As [`again`], and what the file no longer has is deleted.
fn again_deleting(m: &mut Model, text: &str) {
    let policy = ddc_model::source::Policy { delete_removed: true, ..Default::default() };
    import_plan(m, plan_bytes(text.as_bytes()).unwrap(), policy).unwrap();
}

/// A file as another program or an earlier version would write it: it states no wall links.
fn silent(text: &str) -> String {
    // unhooked from the walls, not renamed: a set of another name would be new properties of the wall
    let ends: Vec<String> =
        text.lines().filter(|l| l.contains("'DDC_WallTop'")).filter_map(|l| Some(format!(",{});", l.split('=').next()?))).collect();
    let hook = |l: &str| l.contains("=IFCRELDEFINESBYPROPERTIES(") && ends.iter().any(|e| l.trim_end().ends_with(e.as_str()));
    let kept: Vec<&str> = text.lines().filter(|l| !hook(l)).collect();
    assert_eq!(text.lines().count() - kept.len(), ends.len(), "every set was tied to its wall");
    assert!(!ends.is_empty(), "the file states links");
    kept.join("\n") + "\n"
}

fn release_second(m: &mut Model) {
    let id: i64 = m.sql().query_row("SELECT id FROM wall ORDER BY id LIMIT 1 OFFSET 1", [], |r| r.get(0)).unwrap();
    m.detach_wall_top(id).unwrap();
}

#[test]
fn a_silent_file_in_between_does_not_revive_a_released_wall() {
    for schema in SCHEMAS {
        let t = text(&house(true).0, schema);
        for first in [silent(&t), t.clone()] {
            let mut back = read(&first);
            release_second(&mut back);
            let want = links(&back)[1].clone();
            assert_eq!((&want.0, want.2, want.3), (&None, 2, None));
            again(&mut back, &silent(&t));
            assert_eq!(links(&back)[1], want, "{schema:?}: the silent file");
            again(&mut back, &t);
            assert_eq!(links(&back)[1], want, "{schema:?}: the file with links");
        }
    }
}

#[test]
fn a_silent_file_keeps_a_link_only_until_the_body_changes() {
    for schema in SCHEMAS {
        let (mut m, walls, _) = house(true);
        let t = text(&m, schema);
        let mut back = read(&t);
        again(&mut back, &silent(&t));
        assert_eq!(links(&back), links(&m), "{schema:?}: the same bodies");
        m.set_wall_top_profile(walls[1], Some(&[(0.0, 2.6), (8.0, 2.8)])).unwrap();
        again(&mut back, &silent(&text(&m, schema)));
        let now = &links(&back)[1];
        assert_eq!((&now.1, now.2, now.3), (&None, 0, None), "{schema:?}: another body");
    }
}

#[test]
fn no_wall_follows_a_roof_that_the_second_import_replaced() {
    for schema in SCHEMAS {
        let t = text(&house(true).0, schema);
        for moved in [raise(&t, "IFCROOF", 1.0), silent(&raise(&t, "IFCROOF", 1.0))] {
            let mut back = read(&t);
            again(&mut back, &moved);
            // also fails on a link to a roof that is gone
            assert_eq!(linked(&back), 0, "{schema:?}: the roof was moved");
            assert!(links(&back).iter().all(|l| l.2 == 0), "{schema:?}: {:?}", links(&back));
            again(&mut back, &t);
            assert_eq!(linked(&back), linked(&read(&t)), "{schema:?}: the roof is back");
        }
    }
}

fn roof_of(m: &Model) -> i64 {
    m.sql().query_row("SELECT id FROM roof ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap()
}

/// The same file with another GlobalId for its roof: the roof known so far is not in it.
fn other_roof(text: &str) -> String {
    let line = text.lines().find(|l| l.contains("=IFCROOF(")).expect("a roof");
    let guid = line.split('\'').nth(1).unwrap();
    let last = if guid.ends_with('0') { '1' } else { '0' };
    text.replace(guid, &format!("{}{last}", &guid[..guid.len() - 1]))
}

#[test]
fn walls_stay_on_a_pinned_roof() {
    for schema in SCHEMAS {
        let t = text(&house(true).0, schema);
        let moved = raise(&t, "IFCROOF", 1.0);
        for file in [silent(&moved), moved] {
            let mut back = read(&t);
            let (roof, before) = (roof_of(&back), links(&back));
            assert!(linked(&back) > 0, "{schema:?}: linked at first");
            back.pin(&[("roof", roof)]).unwrap();
            again(&mut back, &file);
            assert_eq!(roof_of(&back), roof, "{schema:?}: the pinned roof stays");
            assert_eq!(links(&back), before, "{schema:?}");
        }
    }
}

#[test]
fn walls_stay_on_a_roof_edited_here_that_the_file_no_longer_has() {
    for schema in SCHEMAS {
        let t = text(&house(true).0, schema);
        let mut back = read(&t);
        let (roof, before) = (roof_of(&back), links(&back));
        assert!(linked(&back) > 0, "{schema:?}: linked at first");
        back.sql().execute("UPDATE roof SET fascia=0.1 WHERE id=?1", [roof]).unwrap();
        again_deleting(&mut back, &silent(&other_roof(&t)));
        assert_eq!(roof_of(&back), roof, "{schema:?}: the edited roof stays");
        assert_eq!(links(&back), before, "{schema:?}");
    }
}

#[test]
fn walls_stay_on_a_roof_made_here_from_a_mesh() {
    for schema in SCHEMAS {
        // two slopes in one body, moved off what the file states of them: no roof is read from it
        let t = text(&house(false).0, schema);
        let as_mesh = raise(&t, "IFCROOF", 1.0);
        let mut back = read(&as_mesh);
        assert_eq!(linked(&back), 0, "{schema:?}: the roof is a mesh");
        let meshes = back.mesh_ids(None, None).unwrap();
        assert_eq!(meshes.len(), 1, "{schema:?}: the roof is a mesh");
        let ring = vec![v2(-0.4, -0.4), v2(10.4, -0.4), v2(10.4, 8.4), v2(-0.4, 8.4)];
        let fit = Fit::Roof { ring, eave: 0, slope_deg: 20.0, base_z: 4.5, thickness: 0.2 };
        let made = back.convert_meshes(&[(meshes[0], fit)], false).unwrap();
        assert_eq!(made.done.first().map(|c| c.table), Some("roof"), "{schema:?}: {:?}", made.failed);
        let roof = made.done[0].id;
        let walls: Vec<i64> = {
            let mut st = back.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
            let ids = st.query_map([], |r| r.get(0)).unwrap();
            ids.map(Result::unwrap).collect()
        };
        for w in [walls[1], walls[3]] {
            back.attach_wall_top(w, roof).unwrap();
        }
        let want = links(&back);
        // the roof as a mesh again, then as a roof, each also from a program that states no links
        for (i, file) in [&as_mesh, &as_mesh, &silent(&as_mesh), &t, &t, &silent(&t)].into_iter().enumerate() {
            again(&mut back, file);
            assert_eq!(roof_of(&back), roof, "{schema:?}, import {i}: the converted roof stays");
            for w in [1, 3] {
                let now = &links(&back)[w];
                assert_eq!(now, &want[w], "{schema:?}, import {i}, wall {w}");
            }
        }
    }
}

#[test]
fn a_top_kept_against_the_file_keeps_its_roof() {
    for schema in SCHEMAS {
        let (mut m, walls, _) = house(false);
        let mut back = read(&text(&m, schema));
        let roof = roof_of(&back);
        let mut s = back.roof(roof).unwrap();
        s.kind = slopes(45.0);
        back.update_roof(roof, &s).unwrap();
        let want = links(&back)[1].clone();
        assert!(want.3.is_some(), "{schema:?}: linked at first");
        // another program changed the body of the same wall
        m.set_wall_top_profile(walls[1], Some(&[(0.0, 2.6), (8.0, 2.8)])).unwrap();
        again(&mut back, &silent(&text(&m, schema)));
        assert_eq!(links(&back)[1], want, "{schema:?}");
    }
}

#[test]
fn a_roof_missing_from_the_file_stays_with_its_walls() {
    for schema in SCHEMAS {
        let t = text(&house(true).0, schema);
        let mut back = read(&t);
        assert!(linked(&back) > 0, "{schema:?}: linked at first");
        let before = links(&back);
        again(&mut back, &silent(&other_roof(&t)));
        assert_eq!(links(&back), before, "{schema:?}: reported only");
        // an import deletes no roof, also when told to delete what is missing
        again_deleting(&mut back, &silent(&other_roof(&t)));
        assert_eq!(links(&back), before, "{schema:?}: told to delete");
        again(&mut back, &t);
        assert_eq!(links(&back), before, "{schema:?}: the roof is back");
    }
}

#[test]
fn a_roof_deleted_here_takes_no_wall_when_it_is_imported_again() {
    for schema in SCHEMAS {
        let (mut m, walls, roof) = house(true);
        m.attach_wall_top(walls[1], roof).unwrap();
        let t = text(&m, schema);
        let mut back = read(&t);
        let here = roof_of(&back);
        let spec = back.roof(here).unwrap();
        back.delete_roof(here).unwrap();
        // a wall the file brings back under the deleted roof
        let third: i64 = back.sql().query_row("SELECT id FROM wall ORDER BY id LIMIT 1 OFFSET 2", [], |r| r.get(0)).unwrap();
        back.sql().execute("DELETE FROM ext_ref WHERE kind='wall' AND ref=?1", [third]).unwrap();
        for round in 0..2 {
            again(&mut back, &t);
            let roofs: i64 = back.sql().query_row("SELECT count(*) FROM roof", [], |r| r.get(0)).unwrap();
            assert_eq!(roofs, 0, "{schema:?}, import {round}: the roof stays deleted");
            let held: i64 = back.sql().query_row("SELECT count(*) FROM wall WHERE top_roof IS NOT NULL", [], |r| r.get(0)).unwrap();
            assert_eq!(held, 0, "{schema:?}, import {round}: a link to no roof");
        }
        // a roof far from the walls takes none of them, whatever id it gets
        let ring = vec![(50.0, 50.0), (60.0, 50.0), (60.0, 58.0), (50.0, 58.0)];
        let kind = RoofKind::Footprint { ring, slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None };
        back.add_roof(&RoofSpec { kind, ..spec }).unwrap();
        assert_eq!(linked(&back), 0, "{schema:?}: the new roof");
    }
}

#[test]
fn a_wall_deleted_here_stays_deleted_without_a_conflict() {
    for schema in SCHEMAS {
        let t = text(&house(true).0, schema);
        for file in [t.clone(), silent(&t)] {
            for wall in [0, 1] {
                let mut back = read(&t);
                assert!(links(&back)[wall].3.is_some(), "{schema:?}, wall {wall}: linked at first");
                let id: i64 =
                    back.sql().query_row("SELECT id FROM wall ORDER BY id LIMIT 1 OFFSET ?1", [wall as i64], |r| r.get(0)).unwrap();
                back.delete_wall(id).unwrap();
                for round in 0..2 {
                    let r = import_ifc(&mut back, file.as_bytes()).unwrap();
                    assert_eq!(links(&back).len(), 3, "{schema:?}, wall {wall}, import {round}");
                    let what: Vec<String> = {
                        let mut st = back.sql().prepare("SELECT kind || ' ' || field || ': ' || theirs FROM src_conflict").unwrap();
                        let rows = st.query_map([], |r| r.get(0)).unwrap();
                        rows.map(Result::unwrap).collect()
                    };
                    assert_eq!(r.conflicts, 0, "{schema:?}, wall {wall}, import {round}: {what:?}");
                }
            }
        }
    }
}

#[test]
fn a_model_without_a_roof_exports_no_wall_links() {
    let (mut m, _, roof) = house(false);
    assert!(text(&m, IfcSchema::Ifc4).contains("'DDC_WallTop'"));
    m.delete_roof(roof).unwrap();
    assert!(!text(&m, IfcSchema::Ifc4).contains("'DDC_WallTop'"));
}

#[test]
fn the_link_is_no_property_of_the_wall() {
    for schema in SCHEMAS {
        let back = read(&text(&house(true).0, schema));
        let mut st = back.sql().prepare("SELECT key || ' = ' || value FROM prop WHERE key || value LIKE '%WallTop%'").unwrap();
        let left: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert!(left.is_empty(), "{schema:?}: {left:?}");
    }
}
