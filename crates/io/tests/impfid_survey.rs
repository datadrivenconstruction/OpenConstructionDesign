// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Survey of openly licensed samples: one `SURVEY {json}` line per file. Always fails so that
//! the log is kept; never part of a release branch.

use ddc_io::drawing_model::Underlay;
use ddc_io::pdf::import::{ImportOptions, PdfFile, Scale};
use ddc_model::Model;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const SETS: &[(&str, &str)] = &[
    ("ez", "https://codeload.github.com/mozman/ezdxf/zip/293ac0096775ad89042b9cd4817613a26013c492"),
    ("acs", "https://codeload.github.com/DomCR/ACadSharp/zip/ba961f0b85957d6519b3d192a8b7dbf1655b2c74"),
    ("pdf", "https://codeload.github.com/py-pdf/sample-files/zip/ef81aaf7595f8662f063375a9cd5cb6671ffb295"),
];

fn walk(d: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| {
            ["dxf", "dwg", "pdf"].contains(&x.to_string_lossy().to_ascii_lowercase().as_str())
        }) {
            out.push(p);
        }
    }
}

fn under(u: &Underlay) -> Value {
    let lines: f64 = u
        .lines
        .iter()
        .map(|l| (l.a.0 - l.b.0).hypot(l.a.1 - l.b.1))
        .sum();
    let arcs: f64 = u.arcs.iter().map(|a| a.r * (a.a1 - a.a0)).sum();
    let mut t: Vec<&str> = u.texts.iter().map(|t| t.text.as_str()).collect();
    t.sort();
    let mut texts = t.join("|");
    if texts.len() > 1500 {
        let k = (0..1500)
            .rev()
            .find(|i| texts.is_char_boundary(*i))
            .unwrap_or(0);
        texts.truncate(k);
    }
    json!({"lines": u.lines.len(), "arcs": u.arcs.len(), "len": lines + arcs, "texts": u.texts.len(),
        "fills": u.fills.len(), "pens": u.pens.len(), "bbox": u.bbox(), "paper": u.paper_skipped,
        "unknown": u.unknown, "text": texts})
}

fn one(p: &Path) -> Value {
    let ext = p
        .extension()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    let bytes = std::fs::read(p).unwrap();
    if ext == "pdf" {
        let f = match PdfFile::parse(&bytes) {
            Ok(f) => f,
            Err(e) => return json!({"error": e.to_string()}),
        };
        let pages: Vec<Value> = (0..f.page_count().min(4))
            .map(|k| match f.page(k) {
                Ok(pg) => {
                    let o = ImportOptions {
                        scale: Scale::Ratio(1000.0),
                        ..Default::default()
                    };
                    let mut v = Underlay::from_pdf(&pg, &o)
                        .map_or_else(|e| json!({"error": e.to_string()}), |u| under(&u));
                    v["shapes"] = json!(pg.shapes.len());
                    v["filled"] = json!(pg.shapes.iter().filter(|s| s.fill && !s.stroke).count());
                    v["trunc"] = json!(pg.truncated);
                    v
                }
                Err(e) => json!({"error": e.to_string()}),
            })
            .collect();
        return json!({"pages": pages});
    }
    let (doc, rep) = if ext == "dwg" {
        match ddc_io::dwg::read_bytes_report(&bytes) {
            Ok((d, r)) => (
                d,
                json!({"skipped": r.skipped, "failed": r.failed, "warnings": r.warnings, "entities": r.entities}),
            ),
            Err(e) => return json!({"error": e.to_string()}),
        }
    } else {
        match ddc_io::dxf::read_bytes(&bytes) {
            Ok(d) => (d, Value::Null),
            Err(e) => return json!({"error": e.to_string()}),
        }
    };
    let mut pic = Underlay::from_dxf(&doc, 1.0);
    let pics = pic.images.len();
    pic.load_images(p.parent(), &|_| true);
    let found = pic.images.iter().filter(|i| !i.data.is_empty()).count();
    let u = under(&Underlay::from_dxf(&doc, 1.0));
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for e in doc
        .blocks
        .iter()
        .flat_map(|b| &b.entities)
        .chain(&doc.entities)
    {
        if let ddc_io::dxf::Entity::Unknown(r) = e {
            let k = r[0].value.trim();
            if ["3DSOLID", "REGION", "BODY", "XLINE", "RAY", "IMAGE"].contains(&k) {
                *kinds.entry(k.to_string()).or_default() += 1;
            }
        }
    }
    let mut m = Model::open(":memory:").unwrap();
    let imp = match ddc_io::dxf::import_into(&mut m, &doc) {
        Ok(r) => {
            json!({"dropped": r.dropped, "types": r.dropped_types, "solids": r.solids, "unknown_inserts": r.skipped_inserts, "lines": r.lines, "pl": r.polylines,
            "arcs": r.arcs, "circles": r.circles, "texts": r.texts, "hatches": r.hatches, "inserts": r.inserts})
        }
        Err(e) => json!({"error": e.to_string()}),
    };
    let mut vols: Vec<Value> = vec![];
    let mut st = m
        .sql()
        .prepare("SELECT name, positions, indices FROM mesh ORDER BY id")
        .unwrap();
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })
        .unwrap();
    for (name, p, t) in rows.flatten().take(40) {
        let f: Vec<f64> = p
            .chunks_exact(8)
            .map(|c| f64::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let t: Vec<usize> = t
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()) as usize)
            .collect();
        let at = |i: usize| [f[3 * i], f[3 * i + 1], f[3 * i + 2]];
        let v: f64 = t
            .chunks_exact(3)
            .map(|t| {
                let [a, b, c] = [at(t[0]), at(t[1]), at(t[2])];
                (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.0
            })
            .sum();
        let mut b = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
        for q in f.chunks_exact(3) {
            for k in 0..3 {
                b[k] = b[k].min(q[k]);
                b[k + 3] = b[k + 3].max(q[k]);
            }
        }
        vols.push(json!([name, v, t.len() / 3, b]));
    }
    json!({"dwg": rep, "u": u, "edit": imp, "kinds": kinds, "vols": vols, "pics": [pics, found]})
}

#[test]
fn survey() {
    let root = std::env::temp_dir().join("impfid_survey");
    for (n, url) in SETS {
        let d = root.join(n);
        std::fs::create_dir_all(&d).unwrap();
        let z = root.join(format!("{n}.zip"));
        assert!(Command::new("curl")
            .args(["-sSL", "--retry", "4", "-o"])
            .arg(&z)
            .arg(url)
            .status()
            .unwrap()
            .success());
        assert!(
            Command::new("unzip")
                .args(["-q", "-o"])
                .arg(&z)
                .arg("-d")
                .arg(&d)
                .status()
                .unwrap()
                .code()
                < Some(3)
        );
    }
    let mut files = vec![];
    walk(&root, &mut files);
    files.sort();
    for f in &files {
        let name = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let t = std::time::Instant::now();
        let v = std::panic::catch_unwind(|| one(f)).unwrap_or_else(|_| json!({"error": "PANIC"}));
        println!(
            "SURVEY {}",
            json!({"file": name, "ms": t.elapsed().as_millis(), "r": v})
        );
    }
    panic!("survey of {} files", files.len());
}
