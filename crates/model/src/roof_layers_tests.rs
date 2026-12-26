// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every layer of a wall under a roof ends at its own line in a section, on arcs too.

use ddc_geom::top::height_at;

use crate::{material_defaults, LayerSpec, MaterialSpec, Model, RoofKind, RoofSpec, SectionSpec, ViewKind, ViewPrim, WallSpec};

/// Highest point of the cut of each wall material at x = 5.
fn cut_tops(m: &Model) -> [f64; 2] {
    let spec = SectionSpec { kind: ViewKind::Section, name: "1".into(), a: (5.0, -2.0), b: (5.0, 10.0), depth: 1.0, far_clip: false, steps: vec![] };
    let v = m.section_view(&spec, &[]).unwrap();
    ["Brick", "Plaster"].map(|want| {
        v.prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::SectionCut { material, rings, .. } if material == want => Some(rings),
                _ => None,
            })
            .flatten()
            .fold(f64::MIN, |z, q| z.max(q.1))
    })
}

#[test]
fn a_section_cuts_each_wall_layer_at_its_own_top() {
    for bulge in [0.0, 0.2, -0.2] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
        let slab_type = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15), layer("Board", 0.06)]).unwrap();
        let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2), layer("Plaster", 0.02)]).unwrap();
        let spec = WallSpec { a: (2.0, 2.0), b: (8.0, 2.0), level, base_offset: 0.0, height: 6.0, wall_type, offset0: None };
        let w = if bulge == 0.0 { m.add_wall(&spec) } else { m.add_arc_wall(&spec, bulge) }.unwrap();
        let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
        let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset: 2.5, overhang: 0.4, fascia: 0.0, kind }).unwrap();
        let mid = m.wall_length(w).unwrap() / 2.0;
        let core = height_at(&m.wall_top_core(w).unwrap().expect("a core line of its own"), mid);
        let finish = height_at(&m.wall_top_profile(w).unwrap().unwrap(), mid);
        assert!(core > finish + 0.05, "bulge {bulge}: {core} over {finish}");
        let [brick, plaster] = cut_tops(&m);
        assert!((brick - core).abs() < 2e-3, "bulge {bulge}: the core is cut at {brick}, its top is {core}");
        assert!((plaster - finish).abs() < 2e-3, "bulge {bulge}: the finish is cut at {plaster}, its top is {finish}");
    }
}

/// A covering as thick as the lining or thicker is no structure: the wall ends under the lining.
#[test]
fn a_wall_does_not_run_through_the_insulation_of_a_roof() {
    let thin = [("tile", 0.02), ("insulation", 0.2), ("wood", 0.02)];
    // the pitched roof of the generator
    let rafters = [
        ("Roof Tiles On Battens", 0.04),
        ("Roofing Underlay Membrane", 0.001),
        ("Mineral Wool Between Rafters Insulation", 0.2),
        ("Polyethylene Vapour Membrane", 0.0002),
        ("Gypsum Board", 0.0125),
    ];
    for layers in [&thin[..], &rafters[..]] {
        let lift = core_over_finish(layers);
        assert!(lift.abs() < 1e-6, "{layers:?}: the core stands {lift} m inside the roof");
    }
}

/// A layer that carries is structure, also when its name has a word of a covering.
#[test]
fn a_waterproof_slab_is_the_structure_of_its_roof() {
    // the layers of a roof and what lies below its structure
    let cases = [
        (&[("Roofing membrane", 0.01), ("Concrete", 0.18), ("Insulation", 0.1), ("Gypsum Board", 0.0125)][..], 0.1125),
        (&[("Roofing membrane", 0.01), ("Mineral Wool", 0.2), ("Waterproof Concrete", 0.18)][..], 0.0),
        (&[("Roofing membrane", 0.01), ("Mineral Wool", 0.2), ("Waterproof Plywood", 0.022)][..], 0.0),
        (&[("Hollow Clay Tile Slab", 0.2), ("Gypsum Board", 0.0125)][..], 0.0125),
    ];
    for (layers, below) in cases {
        let want = below / 30f64.to_radians().cos();
        let lift = core_over_finish(layers);
        assert!((lift - want).abs() < 1e-6, "{layers:?}: the core ends {lift} m above the finish, {want} expected");
    }
}

/// An imported material has a row without values; its class still tells insulation.
#[test]
fn insulation_whose_row_has_no_conductivity_is_no_structure() {
    let layers = [("Roofing membrane", 0.01), ("Mineral Wool", 0.2), ("Concrete", 0.18)];
    let mut m = Model::open(":memory:").unwrap();
    for (name, _) in layers {
        m.add_material(&MaterialSpec { conductivity: None, ..material_defaults(name) }).unwrap();
    }
    let lift = core_over_finish_in(m, &layers);
    assert!(lift.abs() < 1e-6, "the core stands {lift} m above the underside of the slab");
}

/// How far the core of a wall under a hipped roof of these layers stands above its finish.
fn core_over_finish(roof: &[(&str, f64)]) -> f64 {
    core_over_finish_in(Model::open(":memory:").unwrap(), roof)
}

fn core_over_finish_in(mut m: Model, roof: &[(&str, f64)]) -> f64 {
    let level = m.add_level("L0", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let slab_type = m.add_slab_type("Roof", &roof.iter().map(|l| layer(l.0, l.1)).collect::<Vec<_>>()).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2), layer("Plaster", 0.02)]).unwrap();
    let w = m.add_wall(&WallSpec { a: (2.0, 2.0), b: (8.0, 2.0), level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
    m.add_roof(&RoofSpec { level, slab_type, offset: 2.5, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let finish = m.wall_top_profile(w).unwrap().unwrap();
    let core = m.wall_top_core(w).unwrap().unwrap_or_else(|| finish.clone());
    height_at(&core, 3.0) - height_at(&finish, 3.0)
}

const LINED: [(&str, f64); 3] = [("Roofing membrane", 0.01), ("Concrete", 0.18), ("Gypsum Board", 0.0125)];

/// A model with a roof of 30 degrees on every side over 10 x 8 m, its underside 2.5 m above `z`.
fn lined_roof(m: &mut Model, z: f64, x: f64) -> i64 {
    let level = m.add_level(&format!("L{z} {x}"), z).unwrap();
    let layers: Vec<_> = LINED.iter().map(|l| LayerSpec { material: l.0.into(), thickness: l.1 }).collect();
    let slab_type = m.add_slab_type(&format!("Roof {z} {x}"), &layers).unwrap();
    let ring = vec![(x, 0.0), (x + 10.0, 0.0), (x + 10.0, 8.0), (x, 8.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
    m.add_roof(&RoofSpec { level, slab_type, offset: 2.5, overhang: 0.4, fascia: 0.0, kind }).unwrap()
}

fn brick_type(m: &mut Model) -> i64 {
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    m.add_wall_type("W", &[layer("Brick", 0.2), layer("Plaster", 0.02)]).unwrap()
}

/// Plan area of the cores of all walls, m2, with the infill of their joints.
fn cores(m: &Model) -> f64 {
    m.db.query_row("SELECT total(plan_area) FROM wall_qty WHERE material='Brick'", [], |r| r.get(0)).unwrap()
}

/// The lining of `roof` lacks `plan` m2 seen from above, the layers over it lack nothing.
fn lining_lacks(m: &Model, roof: i64, plan: f64, what: &str) {
    let q = m.roof_quantities(roof).unwrap();
    let whole = q.geom.area;
    for (material, t, area, volume) in &q.layers {
        let want = if material == "Gypsum Board" { whole - plan / 30f64.to_radians().cos() } else { whole };
        assert!((area - want).abs() < 1e-6, "{what}: {material} has {area} m2, {want} expected");
        assert!((volume - area * t).abs() < 1e-9, "{what}: {material} has {volume} m3 on {area} m2");
    }
    body_holds_the_quantities(m, roof, what);
}

/// The drawn body of a roof holds what its quantities say.
fn body_holds_the_quantities(m: &Model, roof: i64, what: &str) {
    let counted: f64 = m.roof_quantities(roof).unwrap().layers.iter().map(|l| l.3).sum();
    let drawn = m.roof_mesh(roof).unwrap().volume();
    assert!((drawn - counted).abs() < 1e-4 * counted, "{what}: {drawn} m3 drawn, {counted} m3 counted");
}

/// The core stands in the lining up to the structure: the lining stops at it and is not counted there.
#[test]
fn the_lining_is_not_counted_where_the_core_of_a_wall_stands() {
    let mut m = Model::open(":memory:").unwrap();
    let roof = lined_roof(&mut m, 0.0, 0.0);
    lining_lacks(&m, roof, 0.0, "no wall");
    let level = m.roof(roof).unwrap().level;
    let wall_type = brick_type(&mut m);
    let hub = (5.0, 4.0);
    let mut walls = vec![];
    // the third wall leaves an infill between the cores
    for b in [(9.0, 4.0), (3.0, 1.0), (3.0, 7.0)] {
        walls.push(m.add_wall(&WallSpec { a: hub, b, level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap());
        assert!(m.wall_top_core(walls[walls.len() - 1]).unwrap().is_some(), "a core line of its own");
        lining_lacks(&m, roof, cores(&m), &format!("{} walls", walls.len()));
    }
    m.set_wall_axis(walls[0], hub, (8.0, 4.5)).unwrap();
    lining_lacks(&m, roof, cores(&m), "after a move");
    let near = m.roof_quantities(roof).unwrap().layers;
    crate::regen::full(&m.db).unwrap();
    for (a, b) in near.iter().zip(&m.roof_quantities(roof).unwrap().layers) {
        assert!((a.2 - b.2).abs() < 1e-9, "an edit gives {} m2, a full recompute {}", a.2, b.2);
    }
    m.delete_walls(&walls).unwrap();
    lining_lacks(&m, roof, 0.0, "the walls are gone");
}

/// Only the roof whose lining the core reaches loses area, along the part under that roof.
#[test]
fn a_wall_takes_the_lining_only_from_the_roof_it_ends_at() {
    let mut m = Model::open(":memory:").unwrap();
    let low = lined_roof(&mut m, 0.0, 0.0);
    let high = lined_roof(&mut m, 6.0, 0.0);
    let level = m.roof(high).unwrap().level;
    let wall_type = brick_type(&mut m);
    m.add_wall(&WallSpec { a: (3.0, 4.0), b: (7.0, 4.0), level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    lining_lacks(&m, low, 0.0, "the roof below the wall");
    lining_lacks(&m, high, cores(&m), "the roof over the wall");
}

/// A curved wall takes its own footprint from the lining too.
#[test]
fn a_curved_wall_takes_its_footprint_from_the_lining() {
    let mut m = Model::open(":memory:").unwrap();
    let roof = lined_roof(&mut m, 0.0, 0.0);
    let level = m.roof(roof).unwrap().level;
    let wall_type = brick_type(&mut m);
    m.add_arc_wall(&WallSpec { a: (2.0, 2.0), b: (8.0, 2.0), level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }, 0.2).unwrap();
    let lining = m.roof_quantities(roof).unwrap();
    let lacks = (lining.geom.area - lining.layers[2].2) * 30f64.to_radians().cos();
    // the chords of the footprint are finer than a millimetre
    assert!((lacks - cores(&m)).abs() < 5e-3, "the lining lacks {lacks} m2, the core stands on {}", cores(&m));
    body_holds_the_quantities(&m, roof, "a curved wall");
}

/// Two roofs side by side share a curved wall: each lacks the part under it, together the core once.
#[test]
fn a_curved_wall_under_two_roofs_takes_from_each_what_stands_under_it() {
    let mut m = Model::open(":memory:").unwrap();
    // with their overhangs of 0.4 m the two meet at x = 10.4
    let roofs = [lined_roof(&mut m, 0.0, 0.0), lined_roof(&mut m, 0.0, 10.8)];
    let level = m.roof(roofs[0]).unwrap().level;
    let wall_type = brick_type(&mut m);
    m.add_arc_wall(&WallSpec { a: (8.0, 4.0), b: (13.0, 4.0), level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }, 0.2).unwrap();
    let lacks = roofs.map(|r| {
        let q = m.roof_quantities(r).unwrap();
        body_holds_the_quantities(&m, r, "two roofs");
        (q.geom.area - q.layers[2].2) * 30f64.to_radians().cos()
    });
    assert!(lacks.iter().all(|l| *l > 0.3), "each roof has a part of the wall: {lacks:?} m2");
    let sum: f64 = lacks.iter().sum();
    assert!((sum - cores(&m)).abs() < 0.02, "the linings lack {lacks:?} m2, the core stands on {}", cores(&m));
}

/// An opening up to the top of the core leaves nothing of it in the lining there.
#[test]
fn the_lining_stays_over_an_opening_that_reaches_it() {
    let mut m = Model::open(":memory:").unwrap();
    let roof = lined_roof(&mut m, 0.0, 0.0);
    let level = m.roof(roof).unwrap().level;
    let wall_type = brick_type(&mut m);
    let w = m.add_wall(&WallSpec { a: (3.0, 2.0), b: (7.0, 2.0), level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    let core = height_at(&m.wall_top_core(w).unwrap().unwrap(), 2.0);
    let whole = cores(&m);
    lining_lacks(&m, roof, whole, "no opening");
    // up to the finish only, then to the top of the core
    m.set_sql_opening(w, core - 0.5);
    lining_lacks(&m, roof, whole, "an opening below the lining");
    m.set_sql_opening(w, core);
    lining_lacks(&m, roof, whole - 0.2, "an opening one metre wide up to the structure");
}

impl Model {
    /// One opening of the wall, 1 m wide from 1.5 m on; written past the checks of the wall's nominal height.
    fn set_sql_opening(&mut self, wall: i64, head: f64) {
        self.db.execute("DELETE FROM opening WHERE wall=?1", [wall]).unwrap();
        self.db
            .execute("INSERT INTO opening(wall,along,width,sill,height,kind) VALUES (?1,1.5,1.0,0.5,?2,'void')", rusqlite::params![wall, head - 0.5])
            .unwrap();
        crate::regen::full(&self.db).unwrap();
    }
}

/// While the wall stands it takes its part of the lining; once it is demolished the lining is whole.
#[test]
fn a_demolished_wall_takes_nothing_from_the_lining() {
    let mut m = Model::open(":memory:").unwrap();
    let roof = lined_roof(&mut m, 0.0, 0.0);
    let level = m.roof(roof).unwrap().level;
    let wall_type = brick_type(&mut m);
    let w = m.add_wall(&WallSpec { a: (3.0, 4.0), b: (7.0, 4.0), level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    let plan = cores(&m);
    lining_lacks(&m, roof, plan, "standing");
    let last = m.phases().unwrap().last().unwrap().id;
    m.demolish(&[("wall", w)], last).unwrap();
    lining_lacks(&m, roof, 0.0, "demolished");
    m.undo().unwrap();
    lining_lacks(&m, roof, plan, "standing again");
    m.demolish(&[("wall", w), ("roof", roof)], last).unwrap();
    lining_lacks(&m, roof, plan, "demolished together with the roof");
}

/// A joint of wall and roof made by hand already takes the shared part out of one of them.
#[test]
fn a_joined_wall_does_not_take_the_lining_twice() {
    let mut m = Model::open(":memory:").unwrap();
    let roof = lined_roof(&mut m, 0.0, 0.0);
    let level = m.roof(roof).unwrap().level;
    let wall_type = brick_type(&mut m);
    let w = m.add_wall(&WallSpec { a: (3.0, 4.0), b: (7.0, 4.0), level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    m.join_geometry(("wall", w), ("roof", roof)).unwrap();
    let q = m.roof_quantities(roof).unwrap();
    assert!((q.layers[2].2 - q.geom.area).abs() < 1e-6, "{} m2 of {}", q.layers[2].2, q.geom.area);
}
