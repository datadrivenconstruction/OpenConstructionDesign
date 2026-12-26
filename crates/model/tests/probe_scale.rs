// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Probe only: how the two new checks grow with the model.
include!("probe_common.rs");

/// `storeys` storeys of nx x ny blocks, 40 x 24 m each, side by side.
fn tower(path: &str, storeys: usize, nx: usize, ny: usize) {
    use ddc_model::*;
    let mut m = Model::open(path).unwrap();
    let layer = |t: f64| vec![LayerSpec { material: "Concrete".into(), thickness: t }];
    let wall_type = m.add_wall_type("W", &layer(0.2)).unwrap();
    let slab_type = m.add_slab_type("S", &layer(0.25)).unwrap();
    let ct = m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete").unwrap();
    let (w, d) = (40.0 * nx as f64, 24.0 * ny as f64);
    let outer = vec![(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)];
    let levels: Vec<i64> = (0..=storeys).map(|i| m.add_level(&format!("L{i}"), 3.0 * i as f64).unwrap()).collect();
    for (i, &level) in levels.iter().enumerate() {
        m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: outer.clone(), holes: vec![] }).unwrap();
        if i == storeys {
            continue;
        }
        let wall = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 2.75, wall_type, offset0: None };
        let mut walls: Vec<WallSpec> = (0..4).map(|k| wall(outer[k], outer[(k + 1) % 4])).collect();
        let mut cols = vec![];
        let mut beams = vec![];
        for (bx, by) in (0..nx).flat_map(|a| (0..ny).map(move |b| (40.0 * a as f64, 24.0 * b as f64))) {
            for k in 0..8 {
                let x = bx + 4.0 * k as f64;
                for n in 0..5 {
                    let y = by + 4.8 * n as f64;
                    walls.push(wall((x + 0.5, y + 2.4), (x + 3.5, y + 2.4)));
                    if k > 0 {
                        walls.push(wall((x, y + 0.6), (x, y + 4.2)));
                    }
                }
            }
            for a in 0..6 {
                for b in 0..4 {
                    let at = (bx + 2.0 + 7.2 * a as f64, by + 1.5 + 7.0 * b as f64);
                    cols.push(ColumnSpec { level, top_level: None, member_type: ct, structural: true, at, base_offset: 0.0, top_offset: 2.75, rotation: 0.0, top_at: None });
                }
            }
            for b in 0..4 {
                for a in 0..5 {
                    let (x, y) = (bx + 2.0 + 7.2 * a as f64, by + 1.5 + 7.0 * b as f64);
                    beams.push(BeamSpec {
                        level,
                        member_type: ct,
                        a: (x, y, 2.6),
                        b: (x + 7.2, y, 2.6),
                        bulge: 0.0,
                        yjust: Default::default(),
                        zjust: Default::default(),
                        rotation: 0.0,
                        start_ext: 0.0,
                        end_ext: 0.0,
                        join_start: BeamJoin::None,
                        join_end: BeamJoin::None,
                        top_level: None,
                    });
                }
            }
        }
        m.add_walls(&walls).unwrap();
        m.add_columns(&cols).unwrap();
        m.add_beams(&beams).unwrap();
    }
    let kind = RoofKind::Footprint { ring: outer.clone(), slopes: vec![Some(25.0), None, Some(25.0), None], mansard: None };
    m.add_roof(&RoofSpec { level: levels[storeys], slab_type, offset: 0.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
}

#[test]
fn probe_growth_of_the_new_checks() {
    use ddc_model::checks::{run_all, run_with_build, CheckScope};
    let dir = std::env::temp_dir().join(format!("ddc_scale_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let set = |name: &str, off: bool| if off { std::env::set_var(name, "1") } else { std::env::remove_var(name) };
    for (name, storeys, nx, ny) in [("x1", 12, 1, 1), ("tall4", 48, 1, 1), ("wide4", 12, 2, 2), ("tall16", 192, 1, 1), ("wide16", 12, 4, 4)] {
        let out = dir.join(format!("{name}.ddc"));
        let t = std::time::Instant::now();
        tower(out.to_str().unwrap(), storeys, nx, ny);
        _ = writeln!(std::io::stderr(), "BUILT {name}: made in {:.1?}", t.elapsed());
        let m = ddc_model::Model::open(out.to_str().unwrap()).unwrap();
        set("DDC_NO_LYING", false);
        set("DDC_NO_BUILT", false);
        _ = writeln!(std::io::stderr(), "BUILT {name}: file {} KiB", std::fs::metadata(&out).map_or(0, |f| f.len() / 1024));
        report(name, &m);
        for rep in 0..3 {
            for (label, no_lying, no_built) in [("both", false, false), ("floor-beam only", false, true), ("enclosure only", true, false), ("neither", true, true)] {
                set("DDC_NO_LYING", no_lying);
                set("DDC_NO_BUILT", no_built);
                let t = std::time::Instant::now();
                ddc_model::checks::realism::critique(&m, &CheckScope::All).unwrap();
                let critique = t.elapsed();
                let t = std::time::Instant::now();
                run_all(&m, Some(&["clashes"]), &CheckScope::All, 100_000).unwrap();
                let clashes = t.elapsed();
                let t = std::time::Instant::now();
                m.cut_warnings().unwrap();
                let cuts = t.elapsed();
                let t = std::time::Instant::now();
                run_with_build(&m, None, &CheckScope::All, 100_000).unwrap();
                _ = writeln!(std::io::stderr(), "BUILT {name} #{rep} {label}: critique {critique:.1?} clashes {clashes:.1?} cut_warnings {cuts:.1?} whole {:.1?}", t.elapsed());
            }
        }
    }
    // a floor inside the floor of level 1 and a beam 1 m along one of its beams: exactly two new clashes
    set("DDC_NO_LYING", false);
    set("DDC_NO_BUILT", false);
    let out = dir.join("doubled.ddc");
    tower(out.to_str().unwrap(), 12, 1, 1);
    let mut m = ddc_model::Model::open(out.to_str().unwrap()).unwrap();
    let pick = |m: &ddc_model::Model, sql: &str| m.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    let level = pick(&m, "SELECT id FROM level WHERE name='L1'");
    let slab_type = pick(&m, "SELECT min(id) FROM slab_type");
    let ct = pick(&m, "SELECT min(id) FROM member_type");
    {
        use ddc_model::*;
        let outer = vec![(10.0, 5.0), (20.0, 5.0), (20.0, 15.0), (10.0, 15.0)];
        m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
        m.add_beams(&[BeamSpec {
            level,
            member_type: ct,
            a: (3.0, 1.5, 2.6),
            b: (10.2, 1.5, 2.6),
            bulge: 0.0,
            yjust: Default::default(),
            zjust: Default::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::None,
            join_end: BeamJoin::None,
            top_level: None,
        }])
        .unwrap();
    }
    report("doubled", &m);
    let _ = std::fs::remove_dir_all(&dir);
}
