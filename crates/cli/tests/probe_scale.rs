// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Probe only: how the two new checks grow with the model.
include!("../../model/tests/probe_common.rs");

/// `storeys` storeys of nx x ny blocks, 40 x 24 m each, side by side.
fn tower(path: &str, storeys: usize, nx: usize, ny: usize, high: f64) {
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
        let wall = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: high, wall_type, offset0: None };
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

/// Two flat roofs at different heights; walls from a lower storey, short ones and one under each.
fn stepped(dir: &std::path::Path) {
    use ddc_model::*;
    let mut m = Model::open(dir.join("stepped.ddc").to_str().unwrap()).unwrap();
    let layer = |t: f64| vec![LayerSpec { material: "Concrete".into(), thickness: t }];
    let wall_type = m.add_wall_type("W", &layer(0.2)).unwrap();
    let slab_type = m.add_slab_type("S", &layer(0.25)).unwrap();
    let below = m.add_level("B1", -3.0).unwrap();
    let ground = m.add_level("L0", 0.0).unwrap();
    for (x, offset) in [(0.0, 3.0), (20.0, 6.0)] {
        let profile = vec![(0.0, 0.0), (11.0, 0.0)];
        let kind = RoofKind::Extrusion { a: (x - 0.5, -0.5), b: (x + 10.5, -0.5), profile, depth: 7.0 };
        m.add_roof(&RoofSpec { level: ground, slab_type, offset, overhang: 0.5, fascia: 0.0, kind }).unwrap();
    }
    for x in [0.0, 20.0] {
        for (i, (level, height)) in [(below, 7.0), (below, 10.0), (below, 2.0), (ground, 2.0), (ground, 5.0), (ground, 8.0)].into_iter().enumerate() {
            let y = 0.5 + i as f64;
            let w = WallSpec { a: (x + 2.0, y), b: (x + 8.0, y), level, base_offset: 0.0, height, wall_type, offset0: None };
            let id = m.add_wall(&w).unwrap();
            m.sql().execute("UPDATE wall SET top_profile=NULL, top_roof=NULL, top_auto=2 WHERE id=?1", [id]).unwrap();
        }
    }
    report("stepped", &m);
    for line in m.probe_warnings(0) {
        _ = writeln!(std::io::stderr(), "BUILT stepped W {line}");
    }
}

#[test]
fn probe_growth_of_the_new_checks() {
    use ddc_model::checks::CheckScope;
    let dir = std::env::temp_dir().join(format!("ddc_scale_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let set = |name: &str, off: bool| if off { std::env::set_var(name, "1") } else { std::env::remove_var(name) };
    for (name, storeys, nx, ny, high) in [("tall4", 48, 1, 1, 2.75), ("wide4", 12, 2, 2, 2.75), ("low", 1, 6, 5, 2.75), ("low-flush", 1, 6, 5, 3.0), ("low-over", 1, 6, 5, 3.3), ("tall16", 192, 1, 1, 2.75)] {
        let out = dir.join(format!("{name}.ddc"));
        tower(out.to_str().unwrap(), storeys, nx, ny, high);
        _ = writeln!(std::io::stderr(), "BUILT x1 SIZE {name} {}", std::fs::metadata(&out).unwrap().len());
        let m = ddc_model::Model::open(out.to_str().unwrap()).unwrap();
        for (label, off) in [("warm", false), ("built", false), ("no-built", true)] {
            set("DDC_NO_BUILT", off);
            set("DDC_PROF", label != "warm");
            _ = writeln!(std::io::stderr(), "BUILT x1 PROF == {name} {label}");
            let t = std::time::Instant::now();
            ddc_model::checks::realism::critique(&m, &CheckScope::All).unwrap();
            _ = writeln!(std::io::stderr(), "BUILT x1 PROF {name} {label} critique {:.1?}", t.elapsed());
        }
        set("DDC_PROF", false);
        set("DDC_NO_BUILT", false);
        for round in 0..3 {
            for (label, mode) in [("warn cut", 0u8), ("warn all-walls", 1), ("warn no-pass", 2)] {
                let t = std::time::Instant::now();
                let n = m.probe_warnings(mode).len();
                _ = writeln!(std::io::stderr(), "BUILT x1 WARN {name} #{round} {label}: {:.1?} n={n}", t.elapsed());
            }
        }
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let _copy = m.worker_copy().unwrap();
            _ = writeln!(std::io::stderr(), "BUILT x1 WARN {name} worker copy {:.1?}", t.elapsed());
        }
        report(name, &m);
        for round in 0..if name == "tall16" { 2 } else { 0 } {
            for (label, no_built, no_lying) in [("both", false, false), ("enclosure only", false, true), ("neither", true, true)] {
                set("DDC_NO_BUILT", no_built);
                set("DDC_NO_LYING", no_lying);
                let t = std::time::Instant::now();
                ddc_model::checks::run_with_build(&m, None, &CheckScope::All, 100_000).unwrap();
                _ = writeln!(std::io::stderr(), "BUILT x1 WHOLE {name} #{round} {label}: {:.2?}", t.elapsed());
            }
        }
        set("DDC_NO_BUILT", false);
        set("DDC_NO_LYING", false);
    }
    stepped(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}
