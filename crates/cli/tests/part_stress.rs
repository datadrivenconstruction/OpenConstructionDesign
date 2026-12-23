// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc part-stress`: off without the setting, then an answer with its note.

use std::process::{Command, Output};

use ddc_model::{Form, MassSpec, MatMech, Model};

fn ddc(args: &[&str], on: bool) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ddc"));
    c.args(args).arg("--quiet").env_remove("DDC_EXPERIMENTAL");
    if on {
        c.env("DDC_EXPERIMENTAL", "part-stress");
    }
    c.output().unwrap()
}

#[test]
fn part_stress_is_off_by_default_and_answers_when_switched_on() {
    let dir = std::env::temp_dir().join(format!("ddc-cli-part-stress-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let project = dir.join("bar.ddc");
    let id = {
        let mut m = Model::open(project.to_str().unwrap()).unwrap();
        let level = m.add_level("Ground", 0.0).unwrap();
        let form = Form::Cuboid { lo: (0.0, 0.0, 0.0), hi: (0.06, 0.012, 0.006) };
        let spec = MassSpec { level, name: "Bar".into(), void: false, inplace: true, form };
        let mech = MatMech { e: Some(69e9), nu: Some(0.33), fy: Some(200e6), ..MatMech::default() };
        m.set_material_mech("steel", &mech).unwrap();
        m.add_mass(&spec).unwrap()
    };
    let question = dir.join("question.json");
    let q = format!(
        r#"{{"element": "mass:{id}", "material": "steel", "held": ["left"],
            "loads": [{{"on": "right", "force_n": [0, 0, -20]}}]}}"#
    );
    std::fs::write(&question, &q).unwrap();
    let picture = dir.join("bar.svg");
    let args = [
        "part-stress",
        project.to_str().unwrap(),
        question.to_str().unwrap(),
        "--json",
        "--picture",
        picture.to_str().unwrap(),
    ];
    let off = ddc(&args, false);
    assert_eq!(off.status.code(), Some(2));
    assert!(!picture.exists());
    let help = String::from_utf8(ddc(&["--help"], true).stdout).unwrap();
    assert!(!help.contains("part-stress"), "an experiment is not in the help");

    let on = ddc(&args, true);
    let err = String::from_utf8_lossy(&on.stderr).into_owned();
    assert_eq!(on.status.code(), Some(0), "{err}");
    let v: serde_json::Value = serde_json::from_slice(&on.stdout).unwrap();
    assert!(v["note"].as_str().unwrap().contains("no proof"));
    // a new project fills in the density of its steel by itself
    let open = "Density 7850 kg/m3 equals the program's typical value for steel, please confirm";
    assert_eq!(v["please_confirm"], open);
    let mm = v["movement_m"]["value"].as_f64().unwrap() * 1e3;
    assert!((mm / 0.0966 - 1.0).abs() < 0.02, "{mm} mm");
    assert!(std::fs::read_to_string(&picture).unwrap().contains("no proof"));
    // an existing picture is kept
    assert_eq!(ddc(&args, true).status.code(), Some(2));
    // the same values from the question count as given, a wrong unit is refused
    let with = |values: &str| {
        std::fs::write(&question, q.replacen('{', &format!("{{\"values\": {values}, "), 1))
            .unwrap();
        ddc(&args[..4], true)
    };
    let given = with(r#"{"density_kg_m3": 7850, "yield_mpa": 355, "source": "certificate 7"}"#);
    let v: serde_json::Value = serde_json::from_slice(&given.stdout).unwrap();
    assert_eq!(v["please_confirm"], serde_json::Value::Null);
    assert_eq!(v["material"]["yield_pa"], 355e6);
    assert_eq!(v["material"]["from"]["yield_mpa"]["source"], "certificate 7");
    let wrong = with(r#"{"yield_mpa": 355000000}"#);
    assert_ne!(wrong.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&[wrong.stdout, wrong.stderr].concat()).contains("not plausible")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
