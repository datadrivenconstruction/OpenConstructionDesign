// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Probe only.
include!("../../model/tests/probe_common.rs");

#[test]
fn probe_built_parts_on_examples() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let dir = std::env::temp_dir().join(format!("ddc_probe_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["small_house.lua", "family_house.lua", "four_variants.lua", "stadium.lua", "timber_pavilion.lua", "apartment_block.json"] {
        let src = root.join(name);
        let out = dir.join(format!("{name}.ddc"));
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ddc"));
        if name.ends_with(".json") {
            cmd.args(["gen", "--brief"]).arg(&src).arg("--out").arg(&out);
        } else {
            cmd.arg("run").arg(&src).arg("--new").arg("--out").arg(&out).args(["--allow-many", "--quiet"]);
        }
        let got = cmd.output().unwrap();
        if !out.is_file() {
            _ = writeln!(std::io::stderr(), "BUILT {name}: not built: {} {}", String::from_utf8_lossy(&got.stdout), String::from_utf8_lossy(&got.stderr));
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
        time(false);
        for _ in 0..3 {
            let (with, without) = (time(false), time(true));
            _ = writeln!(std::io::stderr(), "BUILT {name}: clashes rule, whole check with {with:.1?} without {without:.1?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
