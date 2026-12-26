// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Probe only.
include!("../../model/tests/probe_common.rs");

/// 12 storeys of 40 x 24 m: walls, columns, beams, a floor on every level and a pitched roof.
fn tower(path: &str) {
    use ddc_model::*;
    let mut m = Model::open(path).unwrap();
    let layer = |t: f64| vec![LayerSpec { material: "Concrete".into(), thickness: t }];
    let wall_type = m.add_wall_type("W", &layer(0.2)).unwrap();
    let slab_type = m.add_slab_type("S", &layer(0.25)).unwrap();
    let ct = m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete").unwrap();
    let outer = vec![(0.0, 0.0), (40.0, 0.0), (40.0, 24.0), (0.0, 24.0)];
    let levels: Vec<i64> = (0..=12).map(|i| m.add_level(&format!("L{i}"), 3.0 * i as f64).unwrap()).collect();
    for (i, &level) in levels.iter().enumerate() {
        m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: outer.clone(), holes: vec![] }).unwrap();
        if i == 12 {
            continue;
        }
        let wall = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 2.75, wall_type, offset0: None };
        let mut walls: Vec<WallSpec> = (0..4).map(|k| wall(outer[k], outer[(k + 1) % 4])).collect();
        for k in 0..8 {
            let x = 4.0 * k as f64;
            for n in 0..5 {
                let y = 4.8 * n as f64;
                walls.push(wall((x + 0.5, y + 2.4), (x + 3.5, y + 2.4)));
                if k > 0 {
                    walls.push(wall((x, y + 0.6), (x, y + 4.2)));
                }
            }
        }
        m.add_walls(&walls).unwrap();
        let spots: Vec<(f64, f64)> = (0..6).flat_map(|a| (0..4).map(move |b| (2.0 + 7.2 * a as f64, 1.5 + 7.0 * b as f64))).collect();
        let cols: Vec<ColumnSpec> = spots
            .iter()
            .map(|&at| ColumnSpec { level, top_level: None, member_type: ct, structural: true, at, base_offset: 0.0, top_offset: 2.75, rotation: 0.0, top_at: None })
            .collect();
        m.add_columns(&cols).unwrap();
        let beams: Vec<BeamSpec> = (0..4)
            .flat_map(|b| (0..5).map(move |a| (2.0 + 7.2 * a as f64, 1.5 + 7.0 * b as f64)))
            .map(|(x, y)| BeamSpec {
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
            })
            .collect();
        m.add_beams(&beams).unwrap();
    }
    let kind = RoofKind::Footprint { ring: outer.clone(), slopes: vec![Some(25.0), None, Some(25.0), None], mansard: None };
    m.add_roof(&RoofSpec { level: levels[12], slab_type, offset: 0.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
}

#[test]
fn probe_built_parts_on_examples() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let dir = std::env::temp_dir().join(format!("ddc_probe_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["small_house.lua", "family_house.lua", "four_variants.lua", "stadium.lua", "timber_pavilion.lua", "apartment_block.json", "tower12"] {
        let src = root.join(name);
        let out = dir.join(format!("{name}.ddc"));
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ddc"));
        if name.ends_with(".json") {
            cmd.args(["gen", "--brief"]).arg(&src).arg("--out").arg(&out);
        } else {
            cmd.arg("run").arg(&src).arg("--new").arg("--out").arg(&out).args(["--allow-many", "--quiet"]);
        }
        let got = (name != "tower12").then(|| cmd.output().unwrap());
        if name == "tower12" {
            tower(out.to_str().unwrap());
        }
        if !out.is_file() {
            _ = writeln!(std::io::stderr(), "BUILT {name}: not built: {:?} {:?}", got.as_ref().map(|g| String::from_utf8_lossy(&g.stdout)), got.as_ref().map(|g| String::from_utf8_lossy(&g.stderr)));
            continue;
        }
        let m = ddc_model::Model::open(out.to_str().unwrap()).unwrap();
        report(name, &m);
        let time = |off: bool| {
            if off {
                std::env::set_var("DDC_NO_LYING", "1");
            } else {
                std::env::remove_var("DDC_NO_LYING");
            }
            let t = std::time::Instant::now();
            ddc_model::checks::run_all(&m, Some(&["clashes"]), &ddc_model::checks::CheckScope::All, 100_000).unwrap();
            let rule = t.elapsed();
            let t = std::time::Instant::now();
            ddc_model::checks::run_with_build(&m, None, &ddc_model::checks::CheckScope::All, 100_000).unwrap();
            (rule, t.elapsed())
        };
        let built = |off: bool| {
            if off {
                std::env::set_var("DDC_NO_BUILT", "1");
            } else {
                std::env::remove_var("DDC_NO_BUILT");
            }
            let t = std::time::Instant::now();
            ddc_model::checks::realism::critique(&m, &ddc_model::checks::CheckScope::All).unwrap();
            let critic = t.elapsed();
            let t = std::time::Instant::now();
            ddc_model::checks::run_with_build(&m, None, &ddc_model::checks::CheckScope::All, 100_000).unwrap();
            (critic, t.elapsed())
        };
        built(false);
        for _ in 0..3 {
            let (with, without) = (built(false), built(true));
            _ = writeln!(std::io::stderr(), "BUILT {name}: built parts (critique, whole check) with {with:.1?} without {without:.1?}");
        }
        std::env::remove_var("DDC_NO_BUILT");
        time(false);
        for _ in 0..3 {
            let (with, without) = (time(false), time(true));
            _ = writeln!(std::io::stderr(), "BUILT {name}: clashes rule, whole check with {with:.1?} without {without:.1?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
