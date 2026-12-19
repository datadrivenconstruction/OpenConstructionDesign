// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::family_compose::prepare_text;
use crate::Model;
use ddc_geom::component::facts::facts;
use ddc_geom::component::{Family, Lod};

#[test]
fn every_product_of_the_range_defines_and_builds_every_type() {
    let mut bad: Vec<String> = vec![];
    let mut failed: Vec<&str> = vec![];
    let mut slow: Vec<String> = vec![];
    for (key, src) in SET {
        let before = bad.len();
        let t0 = web_time::Instant::now();
        let p = prepare_text(src);
        if !p.ok() {
            bad.push(format!("{key}: {}", p.problems_text()));
            failed.push(key);
            continue;
        }
        let mut m = Model::open(":memory:").unwrap();
        let id = match m.define_family_json(&p.def.to_string()) {
            Ok(Ok((id, _))) => id,
            Ok(Err(e)) => {
                bad.push(format!("{key}: prepared but refused: {e}"));
                failed.push(key);
                continue;
            }
            Err(e) => panic!("{key}: {e}"),
        };
        let f = Family::parse(&m.family_def(id).unwrap()).unwrap();
        for c in facts(&f).check.iter().filter(|c| c.contains(" floats: ")) {
            bad.push(format!("{key}: {c}"));
        }
        if f.types.len() < 3 {
            bad.push(format!("{key}: only {} types", f.types.len()));
        }
        for t in &f.types {
            let r = match f.resolve(&t.values, &[]) {
                Ok(r) => r,
                Err(e) => {
                    bad.push(format!("{key} {}: {e}", t.name));
                    continue;
                }
            };
            for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
                match f.build(&r, lod) {
                    Ok(b) if b.volume > 0.0 && !b.mesh.triangles.is_empty() && !b.plan.is_empty() => {}
                    Ok(_) => bad.push(format!("{key} {} {lod:?}: no body or no plan", t.name)),
                    Err(e) => bad.push(format!("{key} {} {lod:?}: {e}", t.name)),
                }
            }
            if let Err(e) = f.ports(&r) {
                bad.push(format!("{key} {}: {e}", t.name));
            }
        }
        let ms = t0.elapsed().as_millis();
        if ms > 2000 {
            slow.push(format!("{key} {ms} ms"));
        }
        if bad.len() > before {
            failed.push(key);
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} products fail: {failed:?}\nslow: {slow:?}\n{}",
        failed.len(),
        SET.len(),
        bad.join("\n")
    );
}
