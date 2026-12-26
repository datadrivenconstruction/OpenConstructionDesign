// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Four whole buildings for documentation tests and pictures: a house, an apartment block, an
//! office and a hall, each with layered walls and floors, a roof, footings, a site, a structure
//! and services where the building has them. Rooms have no number and openings no mark.

use ddc_model::{
    BeamSpec, CeilingSpec, ColumnSpec, Error, FootingSpec, FootingStep, LayerSpec, MemberShape, MepDomain, MepSection,
    MepShape, Model, OpeningSpec, ProjectInfo, RoofKind, RoofSpec, RoomSpec, RunSpec, SlabSpec, StairSpec,
    StripFootingSpec, Swing, SystemKind, TopoSpec, WallSpec,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    House,
    Block,
    Office,
    Hall,
    /// Not in `ALL`: the four of `ALL` are what the set tests walk; the school is for pictures.
    School,
}

impl Sample {
    pub const ALL: [Sample; 4] = [Sample::House, Sample::Block, Sample::Office, Sample::Hall];

    pub fn key(self) -> &'static str {
        match self {
            Sample::House => "house",
            Sample::Block => "block",
            Sample::Office => "office",
            Sample::Hall => "hall",
            Sample::School => "school",
        }
    }

    pub fn parse(s: &str) -> Option<Sample> {
        Self::ALL.into_iter().chain([Sample::School]).find(|x| x.key() == s)
    }
}

type P = (f64, f64);

/// Storey plan: the first four walls are the outer rectangle, counter-clockwise.
struct Plan {
    size: P,
    inner: Vec<(P, P)>,
    /// Wall index, kind, distance along the wall, width, height.
    openings: Vec<(usize, &'static str, f64, f64, f64)>,
    rooms: Vec<(&'static str, P)>,
    stair: Option<P>,
}

struct Types {
    outer: i64,
    inner: i64,
    floor: i64,
    roof: i64,
    ceiling: i64,
}

fn layers(v: &[(&str, f64)]) -> Vec<LayerSpec> {
    v.iter().map(|(m, t)| LayerSpec { material: (*m).into(), thickness: *t }).collect()
}

fn types(m: &mut Model) -> Result<Types, Error> {
    Ok(Types {
        outer: m.add_wall_type("Outer wall 365", &layers(&[("plaster", 0.015), ("insulation", 0.16), ("brick", 0.175), ("plaster", 0.015)]))?,
        inner: m.add_wall_type("Partition 115", &layers(&[("brick", 0.115)]))?,
        floor: m.add_slab_type("Floor 290", &layers(&[("screed", 0.06), ("insulation", 0.04), ("concrete", 0.19)]))?,
        roof: m.add_slab_type("Roof 240", &layers(&[("tile", 0.02), ("insulation", 0.2), ("wood", 0.02)]))?,
        ceiling: m.add_slab_type("Suspended ceiling", &layers(&[("gypsum", 0.0125)]))?,
    })
}

/// Level "Level n" at `z`, the one already there when the project has it.
fn level(m: &mut Model, n: usize, z: f64) -> Result<i64, Error> {
    let name = format!("Level {n}");
    let have = m.level_list()?;
    if let Some(l) = have.iter().find(|l| (l.2 - z).abs() < 1e-9) {
        return Ok(l.0);
    }
    let name = if have.iter().any(|l| l.1 == name) { format!("{name}*") } else { name };
    m.add_level(&name, z)
}

fn rect(w: f64, d: f64, by: f64) -> Vec<P> {
    vec![(-by, -by), (w + by, -by), (w + by, d + by), (-by, d + by)]
}

/// One storey of `p`; the outer walls.
fn storey(m: &mut Model, t: &Types, p: &Plan, lv: i64, top: Option<i64>, h: f64, k: usize) -> Result<Vec<i64>, Error> {
    let (w, d) = p.size;
    let mut lines = vec![((0.0, 0.0), (w, 0.0)), ((w, 0.0), (w, d)), ((w, d), (0.0, d)), ((0.0, d), (0.0, 0.0))];
    lines.extend(&p.inner);
    let specs: Vec<WallSpec> = lines
        .into_iter()
        .enumerate()
        .map(|(i, (a, b))| WallSpec {
            a,
            b,
            level: lv,
            base_offset: 0.0,
            height: h,
            wall_type: if i < 4 { t.outer } else { t.inner },
            offset0: None,
        })
        .collect();
    let ids = m.add_walls(&specs)?;
    for &(i, kind, along, width, height) in &p.openings {
        let sill = if kind == "door" { 0.0 } else { 0.9 };
        // only the ground floor has doors in the outer walls
        let kind = if k > 0 && i < 4 { "window" } else { kind };
        let (sill, height) = if kind == "window" && sill == 0.0 { (0.9, height - 0.9) } else { (sill, height) };
        m.add_opening_with(ids[i], &OpeningSpec { along, width, sill, height, kind: kind.into() }, Swing::default())?;
    }
    m.add_slab(&SlabSpec { level: lv, slab_type: t.floor, offset: 0.0, outer: rect(w, d, 0.0), holes: vec![] })?;
    for &(name, point) in &p.rooms {
        m.add_room(&RoomSpec { level: lv, name: name.into(), number: String::new(), point, height: h - 0.3 })?;
    }
    if let (Some(at), Some(top)) = (p.stair, top) {
        let mut s = StairSpec::straight(lv, top, at, std::f64::consts::FRAC_PI_2);
        // a high storey needs the steeper flight to stay in its room
        if h > 3.1 {
            (s.max_riser, s.tread) = (0.19, Some(0.26));
        }
        m.add_stair(&s)?;
    }
    Ok(ids[..4].to_vec())
}

fn site(m: &mut Model, w: f64, d: f64) -> Result<(), Error> {
    let e = 8.0;
    m.add_toposolid(&TopoSpec {
        name: "Site".into(),
        thickness: 0.5,
        material: "earth".into(),
        points: vec![(-e, -e, -0.3), (w + e, -e, -0.3), (w + e, d + e, -0.1), (-e, d + e, -0.1)],
        ..Default::default()
    })?;
    Ok(())
}

fn strips(m: &mut Model, lv: i64, walls: &[i64], p: P) -> Result<(), Error> {
    let (w, d) = p;
    let ends = [((0.0, 0.0), (w, 0.0)), ((w, 0.0), (w, d)), ((w, d), (0.0, d)), ((0.0, d), (0.0, 0.0))];
    let v: Vec<StripFootingSpec> = walls
        .iter()
        .zip(ends)
        .map(|(&wall, (a, b))| StripFootingSpec {
            level: lv,
            wall: Some(wall),
            a,
            b,
            bulge: 0.0,
            width: 0.6,
            depth: 0.5,
            ecc: 0.0,
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .collect();
    m.add_strip_footings(&v)?;
    Ok(())
}

fn roof(m: &mut Model, t: &Types, lv: i64, p: P, slope: Option<f64>) -> Result<(), Error> {
    m.add_roof(&RoofSpec {
        level: lv,
        slab_type: t.roof,
        offset: 0.0,
        overhang: if slope.is_some() { 0.5 } else { 0.0 },
        fascia: 0.0,
        kind: RoofKind::Footprint {
            ring: rect(p.0, p.1, 0.0),
            slopes: vec![slope.or(Some(2.0)), None, slope.or(Some(2.0)), None],
            mansard: None,
        },
    })?;
    Ok(())
}

/// Columns on a grid with a pad footing each on the ground and beams along the rows.
fn frame(m: &mut Model, levels: &[i64], xs: &[f64], ys: &[f64], h: f64, steel: bool) -> Result<(), Error> {
    let (c, b) = match steel {
        true => (
            m.add_member_type("HEA 300", &MemberShape::I { h: 0.29, b: 0.3, tw: 0.0085, tf: 0.014 }, "Steel")?,
            m.add_member_type("IPE 400", &MemberShape::I { h: 0.4, b: 0.18, tw: 0.0086, tf: 0.0135 }, "Steel")?,
        ),
        false => (
            m.add_member_type("RC 300x300", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete")?,
            m.add_member_type("RC 250x400", &MemberShape::Rect { b: 0.25, h: 0.4 }, "Concrete")?,
        ),
    };
    for (k, w) in levels.windows(2).enumerate() {
        let (mut cols, mut beams) = (vec![], vec![]);
        for &x in xs {
            for &y in ys {
                cols.push(ColumnSpec {
                    level: w[0],
                    top_level: Some(w[1]),
                    member_type: c,
                    structural: true,
                    at: (x, y),
                    base_offset: 0.0,
                    top_offset: 0.0,
                    rotation: 0.0,
                    top_at: None,
                });
            }
            for y in ys.windows(2) {
                beams.push(BeamSpec { level: w[0], member_type: b, a: (x, y[0], h - 0.3), b: (x, y[1], h - 0.3), ..Default::default() });
            }
        }
        let ids = m.add_columns(&cols)?;
        m.add_beams(&beams)?;
        if k == 0 {
            let pads: Vec<FootingSpec> = ids
                .into_iter()
                .map(|id| FootingSpec {
                    level: w[0],
                    column: Some(id),
                    at: (0.0, 0.0),
                    rotation: 0.0,
                    round: false,
                    steps: vec![FootingStep { w: 1.4, l: 1.4, h: 0.5 }],
                    top_offset: 0.0,
                    material: "Concrete".into(),
                })
                .collect();
            m.add_footings(&pads)?;
        }
    }
    Ok(())
}

fn run(m: &mut Model, kind: SystemKind, name: &str, lv: i64, d: f64, pts: Vec<(f64, f64, f64)>) -> Result<(), Error> {
    let sys = match m.mep_systems()?.into_iter().find(|s| s.name == name) {
        Some(s) => s.id,
        None => m.add_mep_system(name, kind)?,
    };
    let dom = kind.domains()[0];
    let mut sec = MepSection::new(dom, MepShape::Round { d });
    if dom == MepDomain::Pipe {
        sec.wall = 0.003;
    }
    m.add_mep_run(&RunSpec::new(sys, lv, sec, pts))?;
    Ok(())
}

fn ceilings(m: &mut Model, t: &Types, lv: i64, rings: &[[f64; 4]]) -> Result<(), Error> {
    for r in rings {
        let outer = vec![(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])];
        m.add_ceiling(&CeilingSpec { level: lv, slab_type: t.ceiling, height: 2.5, outer, holes: vec![] })?;
    }
    Ok(())
}

fn house() -> Plan {
    Plan {
        size: (10.0, 8.0),
        inner: vec![((6.0, 0.0), (6.0, 8.0)), ((0.0, 4.0), (6.0, 4.0)), ((6.0, 5.4), (10.0, 5.4))],
        openings: vec![
            (0, "window", 1.6, 2.0, 1.5),
            (0, "door", 6.5, 1.0, 2.1),
            (1, "window", 6.2, 0.8, 1.2),
            (2, "window", 5.6, 1.5, 1.5),
            (3, "window", 5.2, 1.5, 1.5),
            (4, "door", 1.2, 0.9, 2.1),
            (4, "door", 4.2, 0.9, 2.1),
            (6, "door", 0.4, 0.8, 2.1),
        ],
        rooms: vec![("Living room", (2.0, 2.0)), ("Kitchen", (2.0, 6.0)), ("Hall", (7.0, 2.0)), ("Bathroom", (8.0, 6.8))],
        stair: Some((9.2, 0.5)),
    }
}

fn block() -> Plan {
    let mut p = Plan {
        size: (24.0, 13.0),
        inner: vec![((0.0, 5.5), (24.0, 5.5)), ((0.0, 7.5), (24.0, 7.5))],
        openings: vec![(3, "door", 6.0, 1.0, 2.1)],
        rooms: vec![("Corridor", (12.0, 6.5))],
        stair: Some((1.2, 8.0)),
    };
    for x in [6.0, 12.0, 18.0] {
        p.inner.push(((x, 0.0), (x, 5.5)));
        p.inner.push(((x, 7.5), (x, 13.0)));
    }
    let low = ["Living room", "Kitchen", "Bathroom", "Bedroom"];
    let high = ["Stair", "Bedroom", "Kitchen", "Living room"];
    for k in 0..4 {
        let x = 6.0 * k as f64;
        p.openings.push((0, "window", x + 2.2, 1.5, 1.5));
        p.openings.push((2, "window", x + 2.2, 1.5, 1.5));
        p.openings.push((4, "door", x + 4.0, 0.9, 2.1));
        p.openings.push((5, "door", x + 4.0, 0.9, 2.1));
        p.rooms.push((low[k], (x + 3.0, 2.5)));
        p.rooms.push((high[k], (x + 3.0, 10.5)));
    }
    p
}

fn office() -> Plan {
    Plan {
        size: (18.0, 12.0),
        inner: vec![
            ((0.0, 5.0), (18.0, 5.0)),
            ((0.0, 7.0), (18.0, 7.0)),
            ((6.0, 0.0), (6.0, 5.0)),
            ((12.0, 0.0), (12.0, 5.0)),
            ((3.0, 7.0), (3.0, 12.0)),
            ((9.0, 7.0), (9.0, 12.0)),
        ],
        openings: vec![
            (3, "door", 5.4, 1.2, 2.1),
            (0, "window", 2.0, 2.0, 1.5),
            (0, "window", 8.0, 2.0, 1.5),
            (0, "window", 14.0, 2.0, 1.5),
            (2, "window", 3.5, 2.0, 1.5),
            (2, "window", 11.0, 2.0, 1.5),
            (1, "window", 5.4, 1.2, 1.5),
            (4, "door", 2.0, 0.9, 2.1),
            (4, "door", 8.0, 0.9, 2.1),
            (4, "door", 14.0, 0.9, 2.1),
            (5, "door", 1.8, 0.9, 2.1),
            (5, "door", 5.0, 0.9, 2.1),
            (5, "door", 13.0, 0.9, 2.1),
        ],
        rooms: vec![
            ("Corridor", (9.0, 6.0)),
            ("Office", (3.0, 2.5)),
            ("Office", (9.0, 2.5)),
            ("Office", (15.0, 2.5)),
            ("Stair", (2.2, 10.8)),
            ("WC", (6.0, 9.5)),
            ("Office", (13.5, 9.5)),
        ],
        stair: Some((0.9, 7.3)),
    }
}

fn school() -> Plan {
    let mut inner = vec![((0.0, 5.5), (30.0, 5.5)), ((0.0, 8.5), (30.0, 8.5))];
    for x in [7.5, 15.0, 22.5] {
        inner.push(((x, 0.0), (x, 5.5)));
    }
    for x in [7.5, 15.0, 22.5] {
        inner.push(((x, 8.5), (x, 14.0)));
    }
    let mut openings = vec![(3, "door", 7.0, 1.5, 2.1)];
    let mut rooms = vec![("Corridor", (15.0, 7.0))];
    for x in [3.75, 11.25, 18.75, 26.25] {
        openings.push((0, "window", x, 2.4, 1.5));
        openings.push((2, "window", x, 2.4, 1.5));
        openings.push((4, "door", x, 0.9, 2.1));
        openings.push((5, "door", x, 0.9, 2.1));
        rooms.push(("Classroom", (x, 2.75)));
        rooms.push(("Classroom", (x, 11.25)));
    }
    Plan { size: (30.0, 14.0), inner, openings, rooms, stair: None }
}

fn hall() -> Plan {
    Plan {
        size: (36.0, 18.0),
        inner: vec![((6.0, 0.0), (6.0, 6.0)), ((6.0, 6.0), (0.0, 6.0)), ((0.0, 3.0), (6.0, 3.0))],
        openings: vec![
            (1, "door", 7.0, 4.0, 4.5),
            (0, "door", 7.0, 1.0, 2.1),
            (0, "window", 14.0, 3.0, 1.5),
            (0, "window", 26.0, 3.0, 1.5),
            (2, "window", 10.0, 3.0, 1.5),
            (2, "window", 22.0, 3.0, 1.5),
            (0, "window", 2.0, 1.5, 1.5),
            (4, "door", 1.0, 0.9, 2.1),
            (4, "door", 4.2, 0.9, 2.1),
        ],
        rooms: vec![("Warehouse", (20.0, 10.0)), ("Office", (3.0, 1.5)), ("WC", (3.0, 4.5))],
        stair: None,
    }
}

/// The whole building turned in plan by `deg` about the origin: every body and its hosted parts.
pub fn turn(m: &mut Model, deg: f64) -> Result<(), Error> {
    use ddc_model::Target as T;
    let kinds: [(&str, fn(i64) -> T); 17] = [
        ("wall", T::Wall),
        ("curtain_wall", T::Curtain),
        ("slab", T::Slab),
        ("room", T::Room),
        ("room_sep", T::RoomSep),
        ("comp", T::Component),
        ("mep_run", T::MepRun),
        ("col", T::Column),
        ("beam", T::Beam),
        ("ceiling", T::Ceiling),
        ("ramp", T::Ramp),
        ("roof", T::Roof),
        ("grid", T::Grid),
        ("iso_footing", T::Footing),
        ("strip_footing", T::StripFooting),
        ("stair", T::Stair),
        ("toposolid", T::Topo),
    ];
    let mut all = vec![];
    for (table, of) in kinds {
        let mut q = m.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id"))?;
        for id in q.query_map([], |r| r.get(0))? {
            all.push(of(id?));
        }
    }
    m.rotate_elements(&all, (0.0, 0.0), deg.to_radians(), false)?;
    Ok(())
}

/// The sample building in `m`, beside what is there; its levels, the roof level last.
pub fn sample_into(m: &mut Model, s: Sample) -> Result<Vec<i64>, Error> {
    let t = types(m)?;
    let (plan, floors, h, name) = match s {
        Sample::House => (house(), 2, 3.0, "Family house"),
        Sample::Block => (block(), 4, 3.0, "Apartment block"),
        Sample::Office => (office(), 3, 3.3, "Office building"),
        Sample::Hall => (hall(), 1, 7.0, "Storage hall"),
        Sample::School => (school(), 2, 3.6, "School"),
    };
    let mut levels = vec![];
    for k in 0..=floors {
        levels.push(level(m, k + 1, k as f64 * h)?);
    }
    let mut ground = vec![];
    for k in 0..floors {
        let walls = storey(m, &t, &plan, levels[k], (k + 1 < floors).then(|| levels[k + 1]), h, k)?;
        if k == 0 {
            ground = walls;
        }
    }
    let (w, d) = plan.size;
    strips(m, levels[0], &ground, plan.size)?;
    roof(m, &t, levels[floors], plan.size, (s == Sample::House).then_some(35.0))?;
    site(m, w, d)?;
    match s {
        Sample::House | Sample::School => {}
        Sample::Block => {
            for (k, &lv) in levels[..floors].iter().enumerate() {
                let z = k as f64 * h + 0.2;
                run(m, SystemKind::ColdWater, "Cold water", lv, 0.032, vec![(8.0, 4.8, z), (16.5, 4.8, z)])?;
                ceilings(m, &t, lv, &[[12.2, 0.4, 17.8, 5.3]])?;
            }
        }
        Sample::Office => {
            frame(m, &levels, &[3.0, 9.0, 15.0], &[5.0, 7.0], h, false)?;
            for (k, &lv) in levels[..floors].iter().enumerate() {
                let z = k as f64 * h + 2.8;
                run(m, SystemKind::SupplyAir, "Supply air", lv, 0.25, vec![(1.0, 6.0, z), (17.0, 6.0, z)])?;
                run(m, SystemKind::Heating, "Heating", lv, 0.032, vec![(1.0, 5.4, z - 0.1), (17.0, 5.4, z - 0.1)])?;
                ceilings(m, &t, lv, &[[0.4, 5.2, 17.6, 6.8], [3.2, 7.2, 8.8, 11.6]])?;
            }
        }
        Sample::Hall => {
            frame(m, &levels, &[6.5, 12.0, 18.0, 24.0, 30.0], &[0.5, 17.5], h, true)?;
            run(m, SystemKind::Sprinkler, "Sprinkler", levels[0], 0.08, vec![(7.0, 9.0, 5.8), (34.0, 9.0, 5.8)])?;
        }
    }
    m.set_project_info(&ProjectInfo {
        name: name.into(),
        number: format!("2026-{}", s.key().to_uppercase()),
        address: "1 Sample Street".into(),
        client: "Riverside Estates".into(),
        author: "A. Miller".into(),
        checker: "J. Stone".into(),
        ..Default::default()
    })?;
    Ok(levels)
}

#[cfg(test)]
mod school_tests {
    use super::*;

    #[test]
    fn the_school_has_two_storeys_of_classrooms_around_a_corridor_and_is_found_by_its_key() {
        assert_eq!(Sample::parse("school"), Some(Sample::School));
        assert!(!Sample::ALL.contains(&Sample::School), "the set tests walk ALL");
        let mut m = Model::open(":memory:").unwrap();
        let levels = sample_into(&mut m, Sample::School).unwrap();
        assert_eq!(levels.len(), 3, "two storeys and the roof level");
        for lv in &levels[..2] {
            let n: i64 = m.sql().query_row("SELECT count(*) FROM room WHERE level=?1", [lv], |r| r.get(0)).unwrap();
            assert_eq!(n, 9, "eight classrooms and the corridor");
        }
    }
}
