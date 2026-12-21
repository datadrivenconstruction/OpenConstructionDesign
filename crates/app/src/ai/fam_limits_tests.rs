// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family of hundreds of bodies with bores and joined parts is made in one call.

use serde_json::{json, Value as J};

/// A bored tube with `n` loops of nested parts, each with a flange of joined and cut plates.
pub fn header(name: &str, n: usize, types: usize) -> J {
    let flange = json!({"name": "Flange unit", "category": "equipment",
        "params": [{"name": "Bore", "type": "length", "unit": "mm", "default": 14, "min": 10, "max": 20},
            {"name": "Drop", "type": "length", "unit": "mm", "default": 90, "min": 60, "max": 200}],
        "forms": [
            {"name": "Tail", "extrude": {"ring": [0, 0, "Bore / 2 + 3mm", "Bore / 2"]}, "z": ["-Drop", "-10mm"], "material": "Steel"},
            {"name": "Trim", "extrude": {"circle": [0, 0, "14mm"]}, "z": ["-20mm", "20mm"], "dir": "x", "void": true, "cuts": ["Tail"]},
            {"name": "Disc", "extrude": {"circle": [0, 0, "22mm"]}, "z": ["-Drop - 6mm", "-Drop"], "material": "Steel"},
            {"name": "Hub", "extrude": {"circle": [0, 0, "14mm"]}, "z": ["-Drop - 14mm", "-Drop - 3mm"], "material": "Steel"},
            {"name": "Eye", "extrude": {"circle": [0, 0, "Bore / 2"]}, "z": ["-Drop - 20mm", "-Drop + 1mm"], "material": "Steel"},
            {"name": "BoltHole", "extrude": {"circle": ["18mm", 0, "2mm"]}, "z": ["-Drop - 8mm", "-Drop + 1mm"], "pattern": "polar(6, 0, 0)", "void": true, "cuts": ["Disc"]},
            {"name": "Bolt", "extrude": {"circle": ["18mm", 0, "1.9mm"]}, "z": ["-Drop - 8mm", "-Drop + 1mm"], "pattern": "polar(6, 0, 0)", "material": "Steel"},
            {"name": "Seal", "extrude": {"ring": [0, 0, "13mm", "Bore / 2"]}, "z": ["-Drop - 16mm", "-Drop - 14mm"], "material": "Rubber"}],
        "groups": [{"name": "Joined", "parts": ["Hub", "Eye"], "pattern": "OP"}]});
    let mut flange = flange;
    flange.as_object_mut().unwrap().remove("groups");
    flange["forms"][4]["void"] = json!(true);
    flange["forms"][4]["cuts"] = json!(["Hub", "Disc"]);
    let place = "each(i, Loops) move((i - (Loops - 1) / 2) * Pitch, 0, 0)";
    let rows: Vec<J> = (0..types).map(|k| json!({"name": format!("L{}", n - k), "values": {"Loops": n - k}})).collect();
    json!({"name": name, "category": "equipment",
        "params": [
            {"name": "Loops", "type": "int", "default": n, "min": 1, "max": n},
            {"name": "Pitch", "type": "length", "unit": "mm", "default": 60, "min": 50, "max": 120},
            {"name": "Gap", "type": "length", "unit": "mm", "default": 200, "min": 150, "max": 300},
            {"name": "Half", "type": "length", "formula": "Loops * Pitch / 2"}],
        "families": [flange],
        "forms": [
            {"name": "TubeA", "extrude": {"ring": [0, "Gap", "20mm", "16mm"]}, "z": ["-Half", "Half"], "dir": "x", "material": "Steel"},
            {"name": "PortsA", "extrude": {"circle": [0, 0, "7mm"]}, "z": ["Gap - 22mm", "Gap"], "void": true, "cuts": ["TubeA"], "pattern": place},
            {"name": "TubeB", "extrude": {"ring": [0, 0, "20mm", "16mm"]}, "z": ["-Half", "Half"], "dir": "x", "material": "Steel"},
            {"name": "PortsB", "extrude": {"circle": [0, 0, "7mm"]}, "z": ["-22mm", 0], "void": true, "cuts": ["TubeB"], "pattern": place}],
        "nests": [
            {"name": "LoopA", "family": "Flange unit", "at": [0, 0, "Gap"], "pattern": place},
            {"name": "LoopB", "family": "Flange unit", "at": [0, 0, 0], "pattern": place}],
        "types": rows})
}

#[test]
fn fam_limits_probe() {
    let t = |what: &str, t0: web_time::Instant| eprintln!("FAMLIM {what} {:.2} s", t0.elapsed().as_secs_f64());
    let j = header("Header", 12, 8);
    let now = web_time::Instant::now;
    let t0 = now();
    let def = ddc_model::family_def_from_json(&j.to_string()).unwrap();
    let a = match ddc_geom::component::define::define(&def) {
        Ok(a) => a,
        Err(e) => panic!("{e:?}"),
    };
    t("define", t0);
    use ddc_geom::component::Lod;
    for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
        let r = a.family.resolve(&a.family.types[0].values, &[]).unwrap();
        let t0 = now();
        let b = a.family.build_check(&r, lod).unwrap();
        t(&format!("check {lod:?} parts {} tris {}", b.parts.len(), b.mesh.triangles.len()), t0);
        let t0 = now();
        a.family.build(&r, lod).unwrap();
        t(&format!("measure {lod:?}"), t0);
        let t0 = now();
        let b = a.family.build_shown(&r, lod).unwrap();
        t(&format!("shown {lod:?} tris {}", b.mesh.triangles.len()), t0);
    }
    let t0 = now();
    let f = ddc_geom::component::facts::facts(&a.family);
    t(&format!("facts skipped {:?} check {:?}", f.skipped, f.check), t0);
    let fx = crate::geom_props::tests::fixture();
    let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "fam_lim");
    let t0 = now();
    let o = run.call("define_family", &json!({"title": "Header", "family": j}));
    t(&format!("tool err {} {}", o.is_error, &o.text.chars().take(300).collect::<String>()), t0);
}
