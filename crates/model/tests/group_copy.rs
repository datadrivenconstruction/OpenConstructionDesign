// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A copied group stays a group also when its elements keep rows of their own: skylights, sweeps,
//! openings in a slab, the axis of a spline wall, profiles, soffits, insulation with its drains.

use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::sweep::SweepKind;
use ddc_geom::v2;
use ddc_geom::wall_edit::{rect_profile, Sweep};
use ddc_model::{
    standard_member_type, AnalyticalAdj, BeamJoin, BeamSpec, CompSpec, Just, LayerSpec, Model, OpeningHost, PipeMaterial,
    RoofKind, RoofSpec, RunSpec, SkylightSpec, SlabSpec, SplineWallSpec, SweepHost, SweepSpec, SystemKind, Target,
    WallSpec,
};

const FAR: (f64, f64) = (20.0, 0.0);

fn model() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    (m, level)
}

fn layer() -> [LayerSpec; 1] {
    [LayerSpec { material: "Concrete".into(), thickness: 0.2 }]
}

fn rect(x: f64, y: f64, w: f64, d: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + d), (x, y + d)]
}

/// Groups the items, copies the elements `ts` and returns the members of `kind` of the original
/// and of the copy, paired by the row of the definition they stand for.
fn pairs(m: &mut Model, items: &[(&str, i64)], ts: &[Target], kind: &str) -> Vec<(i64, i64)> {
    let (group, first) = m.group_create("G", items).unwrap();
    m.copy_elements(ts, &[FAR]).unwrap();
    let insts = m.group_instances(group).unwrap();
    assert_eq!(insts.len(), 2, "the copy of a {kind} belongs to the group");
    let (old, new) = (m.group_members(first).unwrap(), m.group_members(insts[1].id).unwrap());
    assert_eq!(new.len(), old.len());
    let of = |inst: i64| -> Vec<i64> {
        let sql = format!("SELECT ref FROM group_member WHERE inst=?1 AND kind='{kind}' ORDER BY key");
        let mut st = m.sql().prepare(&sql).unwrap();
        let v = st.query_map([inst], |r| r.get(0)).unwrap();
        v.map(|r| r.unwrap()).collect()
    };
    of(first).into_iter().zip(of(insts[1].id)).collect()
}

fn left(m: &mut Model) -> i64 {
    m.undo().unwrap();
    m.sql().query_row("SELECT count(*) FROM group_inst", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_roof_with_two_skylights() {
    let (mut m, level) = model();
    let slab_type = m.add_slab_type("Roof", &layer()).unwrap();
    let kind = RoofKind::Footprint { ring: rect(0.0, 0.0, 10.0, 8.0), slopes: vec![Some(30.0), None, None, None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    for x in [3.0, 7.0] {
        m.add_skylight(&SkylightSpec { roof, center: (x, 4.0), width: 0.8, length: 1.0, curb: 0.1 }).unwrap();
    }
    let got = pairs(&mut m, &[("roof", roof)], &[Target::Roof(roof)], "skylight");
    let at = |id: i64| m.skylight(id).unwrap().center;
    let at: Vec<_> = got.iter().map(|p| (at(p.0), at(p.1))).collect();
    assert_eq!(at.len(), 2);
    for ((x, y), (nx, ny)) in at {
        assert!((nx - x - 20.0).abs() < 1e-9 && (ny - y).abs() < 1e-9, "{x} {y} against {nx} {ny}");
    }
    assert_eq!(left(&mut m), 1);
}

#[test]
fn a_wall_with_two_sweeps() {
    let (mut m, level) = model();
    let wall_type = m.add_wall_type("W", &layer()).unwrap();
    let wall = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    for s0 in [0.0, 4.0] {
        let profile = rect_profile(0.05, 0.1, 0.0, false);
        m.add_wall_sweep(wall, &Sweep { profile, s0, s1: s0 + 2.0, reveal: false, left: true }).unwrap();
    }
    let got = pairs(&mut m, &[("wall", wall)], &[Target::Wall(wall)], "wall_sweep");
    let start = |id: i64| -> f64 { m.sql().query_row("SELECT s0 FROM wall_sweep WHERE id=?1", [id], |r| r.get(0)).unwrap() };
    let starts: Vec<_> = got.iter().map(|p| (start(p.0), start(p.1))).collect();
    assert_eq!(starts, [(0.0, 0.0), (4.0, 4.0)]);
    assert_eq!(left(&mut m), 1);
}

#[test]
fn a_slab_with_an_opening() {
    let (mut m, level) = model();
    let slab_type = m.add_slab_type("S", &layer()).unwrap();
    let slab = m
        .add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: rect(0.0, 0.0, 6.0, 4.0), holes: vec![] })
        .unwrap();
    let p: Vec<_> = rect(1.0, 1.0, 1.0, 1.0).into_iter().map(|p| v2(p.0, p.1)).collect();
    let ring = Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() };
    m.add_host_opening(OpeningHost::Slab(slab), &ring, false).unwrap();
    let got = pairs(&mut m, &[("slab", slab)], &[Target::Slab(slab)], "host_opening");
    assert_eq!(got.len(), 1);
    assert_ne!(got[0].0, got[0].1);
    assert_eq!(left(&mut m), 1);
}

/// A beam from (0, 0) to (6, 0) with its start 0.1 m along x and 0.2 m up, its end 0.3 m along y.
fn adjusted(m: &mut Model, level: i64) -> i64 {
    let (name, shape, material) = standard_member_type();
    let member_type = m.add_member_type(name, &shape, material).unwrap();
    let beam = m
        .add_beam(&BeamSpec {
            top_level: None,
            level,
            member_type,
            a: (0.0, 0.0, 3.0),
            b: (6.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        })
        .unwrap();
    let adj = AnalyticalAdj { start: (0.1, 0.0, 0.2), end: (0.0, 0.3, 0.0), ..Default::default() };
    m.set_analytical_adj("beam", &[beam], adj).unwrap();
    beam
}

fn offsets(m: &Model, beam: i64) -> [f64; 6] {
    let a = m.analytical_adj("beam", beam).unwrap().unwrap();
    [a.start.0, a.start.1, a.start.2, a.end.0, a.end.1, a.end.2]
}

fn close(got: [f64; 6], want: [f64; 6]) {
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?}, not {want:?}");
}

#[test]
fn a_beam_with_an_analytical_adjustment() {
    let (mut m, level) = model();
    let beam = adjusted(&mut m, level);
    let got = pairs(&mut m, &[("beam", beam)], &[Target::Beam(beam)], "analytical_adj");
    assert!(got.len() == 1 && got[0].0 != got[0].1, "{got:?}");
    let copy = m.sql().query_row("SELECT max(id) FROM beam", [], |r| r.get(0)).unwrap();
    close(offsets(&m, copy), [0.1, 0.0, 0.2, 0.0, 0.3, 0.0]);
    assert!(m.take_loose_groups().is_empty());
    assert_eq!(left(&mut m), 1);
}

/// A quarter turn: x becomes y, y becomes -x; heights stay. Undo puts the numbers back.
#[test]
fn analytical_offsets_turn_with_the_beam_and_with_its_copy() {
    let (mut m, level) = model();
    let beam = adjusted(&mut m, level);
    let quarter = std::f64::consts::FRAC_PI_2;
    let made = m.rotate_elements(&[Target::Beam(beam)], (0.0, 0.0), quarter, true).unwrap();
    let Target::Beam(copy) = made[0] else { panic!("{made:?}") };
    close(offsets(&m, copy), [0.0, 0.1, 0.2, -0.3, 0.0, 0.0]);
    close(offsets(&m, beam), [0.1, 0.0, 0.2, 0.0, 0.3, 0.0]);
    m.rotate_elements(&[Target::Beam(beam)], (0.0, 0.0), quarter, false).unwrap();
    close(offsets(&m, beam), [0.0, 0.1, 0.2, -0.3, 0.0, 0.0]);
    m.undo().unwrap();
    close(offsets(&m, beam), [0.1, 0.0, 0.2, 0.0, 0.3, 0.0]);
}

/// (system, flow, feeder) of the only connection of a device.
fn port(m: &Model, comp: i64) -> (Option<i64>, Option<f64>, Option<i64>) {
    let sql = "SELECT system,flow,stub FROM mep_port WHERE comp=?1";
    m.sql().query_row(sql, [comp], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
}

#[test]
fn a_device_on_a_feeder() {
    let (mut m, level) = model();
    let family = m.load_library_family("Radiator").unwrap();
    let name: String =
        m.sql().query_row("SELECT name FROM comp_type WHERE family=?1 ORDER BY id LIMIT 1", [family], |r| r.get(0)).unwrap();
    let ctype = m.comp_type_id(family, &name).unwrap().unwrap();
    let comp = m.add_component(&CompSpec::at(level, ctype, 5.0, 5.0)).unwrap();
    let system = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let pipe = RunSpec::pipe(system, level, PipeMaterial::Steel, 100, vec![(0.0, 0.0, 1.0), (3.0, 0.0, 1.0)]).unwrap();
    let run = m.add_mep_run(&pipe).unwrap();
    let row = "INSERT INTO mep_port(comp,connector,system,flow,stub) VALUES (?1,'A',?2,0.25,?3)";
    m.sql().execute(row, [comp, system, run]).unwrap();
    // alone it starts free, with the flow set by hand
    let made = m.copy_elements(&[Target::Component(comp)], &[FAR]).unwrap();
    let Target::Component(alone) = made[0] else { panic!("{made:?}") };
    assert_eq!(port(&m, alone), (None, Some(0.25), None));
    m.undo().unwrap();

    let ts = [Target::Component(comp), Target::MepRun(run)];
    let got = pairs(&mut m, &[("comp", comp), ("mep_run", run)], &ts, "mep_port");
    assert!(got.len() == 1 && got[0].0 != got[0].1, "{got:?}");
    let newest = |t: &str| -> i64 { m.sql().query_row(&format!("SELECT max(id) FROM {t}"), [], |r| r.get(0)).unwrap() };
    assert_eq!(port(&m, newest("comp")), (Some(system), Some(0.25), Some(newest("mep_run"))));
    assert_eq!(port(&m, comp), (Some(system), Some(0.25), Some(run)));
    assert_eq!(left(&mut m), 1);
    let ports: i64 = m.sql().query_row("SELECT count(*) FROM mep_port", [], |r| r.get(0)).unwrap();
    assert_eq!(ports, 1);
}

fn profile(kind: SweepKind, name: &str, host: SweepHost, z: f64) -> SweepSpec {
    SweepSpec { kind, profile: name.into(), host, side: 1, z, dx: 0.0, dy: 0.0, material: None }
}

/// Gable roof 6 x 4 m with 0.4 m overhang: each gutter runs along two eaves of 6.8 m.
#[test]
fn a_roof_with_its_soffit_and_gutters() {
    let (mut m, level) = model();
    let slab_type = m.add_slab_type("Roof", &layer()).unwrap();
    let kind = RoofKind::Footprint { ring: rect(0.0, 0.0, 6.0, 4.0), slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let soffit = m.add_soffit(roof, 0.0, 0.01, None).unwrap();
    let on = |roof: i64| SweepHost::Roof { roof, rakes: false };
    let of = [0.0, 0.1].map(|z| {
        let gutter = profile(SweepKind::Gutter, "gutter_half_round_150", on(roof), z);
        m.add_sweep(&SweepSpec { side: -1, ..gutter }).unwrap()
    });
    let items = [("roof", roof), ("soffit", soffit), ("sweep", of[0]), ("sweep", of[1])];
    let got = pairs(&mut m, &items, &[Target::Roof(roof)], "sweep");
    assert!(m.take_loose_groups().is_empty());
    assert_eq!(got.len(), 2);
    for ((old, new), z) in got.into_iter().zip([0.0, 0.1]) {
        assert_ne!(old, new);
        let spec = m.sweep(new).unwrap();
        assert!((spec.z - z).abs() < 1e-9 && spec.host != on(roof), "{spec:?}");
        assert!((m.sweep_quantities(new).unwrap().length - 13.6).abs() < 1e-9);
    }
    let members = |m: &Model| -> i64 {
        m.sql().query_row("SELECT count(DISTINCT ref) FROM group_member WHERE kind='soffit'", [], |r| r.get(0)).unwrap()
    };
    assert_eq!(members(&m), 2);
    assert_eq!(left(&mut m), 1);
    assert_eq!(members(&m), 1);
}

/// A drain belongs to the insulation, the insulation to the slab: both copies stand 20 m further.
#[test]
fn a_slab_with_insulation_and_two_drains() {
    let (mut m, level) = model();
    let slab_type = m.add_slab_type("S", &layer()).unwrap();
    let slab = m
        .add_slab(&SlabSpec { level, slab_type, offset: 3.0, outer: rect(0.0, 0.0, 6.0, 4.0), holes: vec![] })
        .unwrap();
    let taper = m.add_taper_on_slab(slab, 0.02, 0.03).unwrap();
    let drains = [1.0, 5.0].map(|x| m.add_drain(taper, (x, 2.0)).unwrap());
    let items = [("slab", slab), ("roof_taper", taper), ("roof_drain", drains[0]), ("roof_drain", drains[1])];
    let got = pairs(&mut m, &items, &[Target::Slab(slab)], "roof_drain");
    assert!(m.take_loose_groups().is_empty());
    let at = |id: i64| -> f64 { m.sql().query_row("SELECT x FROM roof_drain WHERE id=?1", [id], |r| r.get(0)).unwrap() };
    let at: Vec<_> = got.iter().map(|p| (at(p.0), at(p.1))).collect();
    assert_eq!(at, [(1.0, 21.0), (5.0, 25.0)]);
    assert_eq!(left(&mut m), 1);
}

/// Plan box of a table of points: least and greatest x and y, to 1 mm.
fn plan_box(m: &Model, table: &str, host: &str, id: i64) -> [f64; 4] {
    let sql = format!("SELECT min(x),min(y),max(x),max(y) FROM {table} WHERE {host}=?1");
    let b: [f64; 4] = m.sql().query_row(&sql, [id], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).unwrap();
    b.map(|v| (v * 1e3).round() / 1e3)
}

/// Roof 6 x 4 m with a gutter and a soffit, slab 6 x 4 m with a drain at (1, 2), one group: turned a
/// quarter about the origin, mirrored at x = 0 and lifted all of it goes along.
#[test]
fn a_group_with_gutters_and_drains_is_turned_mirrored_and_lifted() {
    let (mut m, level) = model();
    let slab_type = m.add_slab_type("Roof", &layer()).unwrap();
    let kind = RoofKind::Footprint { ring: rect(0.0, 0.0, 6.0, 4.0), slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level, slab_type, offset: 6.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let soffit = m.add_soffit(roof, 0.0, 0.01, None).unwrap();
    let gutter = profile(SweepKind::Gutter, "gutter_half_round_150", SweepHost::Roof { roof, rakes: false }, 0.0);
    let gutter = m.add_sweep(&SweepSpec { side: -1, ..gutter }).unwrap();
    let slab = m
        .add_slab(&SlabSpec { level, slab_type, offset: 3.0, outer: rect(0.0, 0.0, 6.0, 4.0), holes: vec![] })
        .unwrap();
    let taper = m.add_taper_on_slab(slab, 0.02, 0.03).unwrap();
    let drain = m.add_drain(taper, (1.0, 2.0)).unwrap();
    let items = [
        ("roof", roof),
        ("soffit", soffit),
        ("sweep", gutter),
        ("slab", slab),
        ("roof_taper", taper),
        ("roof_drain", drain),
    ];
    let (group, first) = m.group_create("G", &items).unwrap();
    let ts = [Target::Roof(roof), Target::Slab(slab)];
    let stands = |m: &Model, ring: [f64; 4], at: (f64, f64)| {
        assert_eq!(plan_box(m, "roof_vertex", "roof", roof), ring);
        assert_eq!(plan_box(m, "slab_vertex", "slab", slab), ring);
        assert_eq!(plan_box(m, "roof_drain", "id", drain), [at.0, at.1, at.0, at.1]);
        assert!((m.sweep_quantities(gutter).unwrap().length - 13.6).abs() < 1e-6);
    };
    let was = m.content_hash().unwrap();
    m.rotate_elements(&ts, (0.0, 0.0), std::f64::consts::FRAC_PI_2, false).unwrap();
    stands(&m, [-4.0, 0.0, 0.0, 6.0], (-2.0, 1.0));
    m.undo().unwrap();
    assert_eq!(m.content_hash().unwrap(), was);
    m.mirror_elements(&ts, (0.0, 0.0), (0.0, 1.0), false).unwrap();
    stands(&m, [-6.0, 0.0, 0.0, 4.0], (-1.0, 2.0));
    m.undo().unwrap();
    m.lift_elements(&ts, 0.5).unwrap();
    stands(&m, [0.0, 0.0, 6.0, 4.0], (1.0, 2.0));
    assert!((m.roof(roof).unwrap().offset - 6.5).abs() < 1e-9);
    m.undo().unwrap();
    assert_eq!(m.content_hash().unwrap(), was);

    // an instance placed turned: 4 m along x, 6 m along y, with a gutter of its own
    let turned = m.group_place_turned(group, level, 30.0, 0.0, std::f64::consts::FRAC_PI_2, false).unwrap();
    assert_ne!(turned, first);
    let of = |kind: &str| m.group_members(turned).unwrap().into_iter().find(|x| x.0 == kind).unwrap().1;
    let b = plan_box(&m, "roof_vertex", "roof", of("roof"));
    assert!((b[2] - b[0] - 4.0).abs() < 1e-6 && (b[3] - b[1] - 6.0).abs() < 1e-6, "{b:?}");
    assert!((m.sweep_quantities(of("sweep")).unwrap().length - 13.6).abs() < 1e-6);
    stands(&m, [0.0, 0.0, 6.0, 4.0], (1.0, 2.0));
}

/// One skirting along both walls of the group: 6 + 4 m of axis, on the copies too.
#[test]
fn two_walls_with_one_skirting() {
    let (mut m, level) = model();
    let wall_type = m.add_wall_type("W", &layer()).unwrap();
    let ws = [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0))].map(|(a, b)| {
        m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
    });
    let skirting = m.add_sweep(&profile(SweepKind::WallSweep, "base_100x20", SweepHost::Walls(ws.to_vec()), 0.0)).unwrap();
    let items = [("wall", ws[0]), ("wall", ws[1]), ("sweep", skirting)];
    let got = pairs(&mut m, &items, &ws.map(Target::Wall), "sweep");
    assert!(m.take_loose_groups().is_empty());
    assert_eq!(got.len(), 1);
    let SweepHost::Walls(hosts) = m.sweep(got[0].1).unwrap().host else { panic!("on walls") };
    assert_eq!(hosts.len(), 2);
    assert!(hosts.iter().all(|h| !ws.contains(h)));
    let length = |id: i64| m.sweep_quantities(id).unwrap().length;
    assert!((length(got[0].0) - length(got[0].1)).abs() < 1e-9);
    assert_eq!(left(&mut m), 1);
}

/// The skirting runs over a wall of the group and one outside it: there is no copy of it.
#[test]
fn a_copy_that_stays_loose_is_named() {
    let (mut m, level) = model();
    let wall_type = m.add_wall_type("W", &layer()).unwrap();
    let mut wall = |a: (f64, f64), b: (f64, f64)| {
        m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
    };
    let (inside, outside) = (wall((0.0, 0.0), (6.0, 0.0)), wall((6.0, 0.0), (6.0, 4.0)));
    let skirting = m
        .add_sweep(&SweepSpec {
            kind: SweepKind::WallSweep,
            profile: "base_100x20".into(),
            host: SweepHost::Walls(vec![inside, outside]),
            side: 1,
            z: 0.0,
            dx: 0.0,
            dy: 0.0,
            material: None,
        })
        .unwrap();
    let (group, _) = m.group_create("Bay", &[("wall", inside), ("sweep", skirting)]).unwrap();
    // a turn names what holds the group, not a selection that cannot be made
    let e = m.rotate_elements(&[Target::Wall(inside)], (0.0, 0.0), 1.0, false).unwrap_err().to_string();
    assert!(e.contains(&format!("sweep {skirting} stands on an element outside the group")), "{e}");
    m.copy_elements(&[Target::Wall(inside)], &[FAR]).unwrap();
    assert_eq!(m.group_instances(group).unwrap().len(), 1);
    assert_eq!(m.take_loose_groups(), ["Bay"]);
    assert!(m.take_loose_groups().is_empty());
}

/// Copying one wall of two is no copy of the group, and nothing to tell.
#[test]
fn a_copy_of_a_part_of_a_group_is_not_named() {
    let (mut m, level) = model();
    let wall_type = m.add_wall_type("W", &layer()).unwrap();
    let [a, b] = [0.0, 4.0].map(|y| {
        let spec = WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        m.add_wall(&spec).unwrap()
    });
    let (group, _) = m.group_create("Bay", &[("wall", a), ("wall", b)]).unwrap();
    m.copy_elements(&[Target::Wall(a)], &[FAR]).unwrap();
    assert_eq!(m.group_instances(group).unwrap().len(), 1);
    assert!(m.take_loose_groups().is_empty());
}

#[test]
fn a_spline_wall() {
    let (mut m, level) = model();
    let wall_type = m.add_wall_type("W", &layer()).unwrap();
    let pts = [(0.0, 0.0), (4.0, 1.0), (8.0, -1.0), (12.0, 0.0)];
    let spline = m.add_spline_wall(&SplineWallSpec::through(level, wall_type, &pts, 3.0).unwrap()).unwrap();
    let walls = m.spline_wall_pieces(spline).unwrap();
    let items: Vec<(&str, i64)> = walls.iter().map(|w| ("wall", *w)).collect();
    let ts: Vec<Target> = walls.iter().map(|w| Target::Wall(*w)).collect();
    let got = pairs(&mut m, &items, &ts, "wall_spline");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, spline);
    assert_eq!(m.spline_wall_pieces(got[0].1).unwrap().len(), walls.len());
    assert_eq!(left(&mut m), 1);
}
