// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

#[test]
#[ignore]
fn probe_bytes() {
    use crate::ifc::{IfcOptions, IfcSchema};
    use ddc_model::PropWrite;
    use rusqlite::types::Value;
    use sha2::{Digest, Sha256};
    let dir = std::path::PathBuf::from(std::env::var("PROBE_DIR").unwrap());
    let opts = |schema| IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    let build = |file: &str, target: i64| {
        let mut m = Model::open(dir.join(file).to_str().unwrap()).unwrap();
        let ty = types(&mut m);
        let mut k = 0;
        while count(&m) < target {
            let lv = m.add_level(&format!("L{k}"), k as f64 * STOREY).unwrap();
            storey(&mut m, lv, ty, if target > 5_000 { 50 } else { 8 }, if target > 5_000 { 45 } else { 6 });
            k += 1;
        }
        m
    };
    if std::env::var("PROBE_MAKE").is_ok() {
        build("office20k.ocd", 20_000);
        let mut m = build("props.ocd", 3_000);
        let keys: Vec<String> = (0..12).map(|i| format!("Custom_Set{}.Note{i}", i % 3)).collect();
        for kind in ["wall", "slab", "col"] {
            let ids: Vec<i64> = {
                let mut q = m.sql().prepare(&format!("SELECT id FROM \"{kind}\" ORDER BY id")).unwrap();
                let r = q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
                r
            };
            let mut sets = vec![];
            for id in ids {
                for (i, key) in keys.iter().enumerate() {
                    sets.push(PropWrite { kind, id, key, value: Some((Value::Text(format!("v{}", (id + i as i64) % 17)), "")) });
                }
                if kind == "wall" {
                    sets.push(PropWrite { kind, id, key: "Pset_WallCommon.FireRating", value: Some((Value::Text("R60".into()), "")) });
                }
            }
            m.set_props(&sets).unwrap();
        }
        if std::env::var("PROBE_PHASES").is_ok() {
            let ph: Vec<i64> = m.phases().unwrap().iter().map(|p| p.id).collect();
            for (kind, every) in [("wall", 3), ("wall", 5), ("slab", 2), ("col", 4)] {
                let ids: Vec<i64> = {
                    let mut q = m.sql().prepare(&format!("SELECT id FROM \"{kind}\" ORDER BY id")).unwrap();
                    let r = q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
                    r
                };
                let items: Vec<(&str, i64)> = ids.iter().step_by(every).map(|i| (kind, *i)).collect();
                if every == 5 {
                    m.set_element_phases(&items, Some(ph[1]), None).unwrap();
                } else {
                    m.set_element_phases(&items, Some(ph[0]), Some(Some(ph[1]))).unwrap();
                }
                let stored: Vec<PropWrite> = ids
                    .iter()
                    .step_by(7)
                    .map(|i| PropWrite { kind, id: *i, key: "Pset_WallCommon.Status", value: Some((Value::Text(if i % 2 == 0 { "NOTKNOWN" } else { "EXISTING" }.into()), "")) })
                    .collect();
                m.set_props(&stored).unwrap();
            }
        }
        if std::env::var("PROBE_PHASES").is_ok() {
            // footings and rooms carry only DDC_Phasing; OTHER is a stored status that stays on new walls
            let ph: Vec<i64> = m.phases().unwrap().iter().map(|p| p.id).collect();
            let level: i64 = m.sql().query_row("SELECT MIN(id) FROM level", [], |r| r.get(0)).unwrap();
            let step = |w: f64| ddc_model::FootingStep { w, l: w, h: 0.3 };
            let footing = m
                .add_footing(&ddc_model::FootingSpec {
                    level,
                    column: None,
                    at: (-8.0, -8.0),
                    rotation: 0.0,
                    round: false,
                    steps: vec![step(1.8), step(1.0)],
                    top_offset: 0.0,
                    material: "Concrete".into(),
                })
                .unwrap();
            let room: i64 = m.sql().query_row("SELECT MIN(id) FROM room", [], |r| r.get(0)).unwrap();
            m.set_element_phases(&[("iso_footing", footing), ("room", room)], Some(ph[0]), Some(Some(ph[1]))).unwrap();
            let walls: Vec<i64> = {
                let mut q = m.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
                let r = q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
                r
            };
            let other: Vec<PropWrite> = walls
                .iter()
                .skip(1)
                .step_by(11)
                .map(|i| PropWrite { kind: "wall", id: *i, key: "Pset_WallCommon.Status", value: Some((Value::Text("OTHER".into()), "")) })
                .collect();
            m.set_props(&other).unwrap();
        }
        // an IFC2X3 file whose BaseQuantities sets carry one quantity the exporter does not compute
        let path = dir.join("seed.ifc");
        crate::ifc::export_ifc_file_with(&m, &path, "seed.ifc", None, &opts(IfcSchema::Ifc2x3)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let (mut out, mut extra, mut next) = (String::with_capacity(text.len()), String::new(), 900_000_000u64);
        for line in text.lines() {
            match line.strip_suffix("));").filter(|l| l.contains("=IFCELEMENTQUANTITY(") && l.contains("'BaseQuantities'")) {
                Some(l) => {
                    next += 1;
                    extra.push_str(&format!("#{next}=IFCQUANTITYLENGTH('ProbeExtra',$,$,1.5);\n"));
                    out.push_str(&format!("{l},#{next}));\n"));
                }
                None => {
                    if line == "ENDSEC;" && out.contains("\nDATA;") {
                        out.push_str(&extra);
                    }
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        eprintln!("PROBE-SEED quantity sets widened: {}", next - 900_000_000);
        for (file, src) in [("imported.ocd", out.into_bytes()), ("sample2x3.ocd", include_bytes!("../../../tests/data/ifc_samples/style_b_ifc2x3.ifc").to_vec())] {
            let mut m = Model::open(dir.join(file).to_str().unwrap()).unwrap();
            crate::ifc::import_ifc(&mut m, &src).unwrap();
        }
        return;
    }
    for name in ["office20k", "props", "imported", "sample2x3"] {
        for (tag, schema) in [("4x3", IfcSchema::Ifc4x3), ("2x3", IfcSchema::Ifc2x3)] {
            let work = dir.join("work.ocd");
            std::fs::copy(dir.join(format!("{name}.ocd")), &work).unwrap();
            let m = Model::open(work.to_str().unwrap()).unwrap();
            let out = dir.join("out.ifc");
            crate::ifc::export_ifc_file_with(&m, &out, "p.ifc", None, &opts(schema)).unwrap();
            let text = std::fs::read_to_string(&out).unwrap();
            let mut h = Sha256::new();
            let (mut lines, mut extra, mut base, mut status) = (0u64, 0u64, 0u64, 0u64);
            for l in text.lines().filter(|l| !l.starts_with("FILE_NAME(")) {
                h.update(l.as_bytes());
                h.update(b"\n");
                lines += 1;
                status += u64::from(l.contains("'Status'"));
                extra += u64::from(l.contains("'ProbeExtra'"));
                base += u64::from(l.contains("=IFCELEMENTQUANTITY(") && l.contains("'BaseQuantities'"));
            }
            let h: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
            eprintln!("PROBE-SHA {name} {tag} lines={lines} bytes={} extra={extra} basesets={base} status={status} sha256={h}", text.len());
        }
    }
}
