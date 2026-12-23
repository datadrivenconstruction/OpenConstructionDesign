// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, never merged: time and peak memory of STEP reading on generated files of 50, 200 and
//! 400 MB. It fails on purpose so that the figures stay in the log.

use std::fmt::Write as _;
use std::process::Command;

use ddc_geom::gsolid::{Frame, Section};
use ddc_geom::math::v2;
use ddc_io::exact::{build, Ax3, Doc, Node, Part};
use ddc_io::step::write::{write, Schema, WriteOptions};

/// 200 plates of 20 sides with a bore each, then the data lines repeated with new numbers.
fn generate(path: &std::path::Path, bytes: usize) {
    let ring = |n: usize, r: f64| (0..n).map(|k| std::f64::consts::TAU * k as f64 / n as f64).map(|t| v2(r * t.cos(), r * t.sin())).collect::<Vec<_>>();
    let mut section = Section::polygon(ring(20, 0.1));
    section.holes.push(ddc_geom::arc::BulgeRing { pts: vec![v2(0.02, 0.0), v2(-0.02, 0.0)], bulges: vec![1.0, 1.0] });
    let body = build::extrusion(&section, 0.0, 0.05, &Frame::default()).unwrap();
    let mut doc = Doc { name: "scale".into(), parts: vec![], roots: vec![] };
    for i in 0..200 {
        let at = ddc_geom::math::v3(f64::from(i % 20) * 0.3, f64::from(i / 20) * 0.3, 0.0);
        let mut b = body.clone();
        b.verts.iter_mut().for_each(|p| *p = *p + at);
        for e in &mut b.edges {
            if let ddc_io::exact::Curve::Circle { ax, .. } = &mut e.curve {
                ax.o = ax.o + at;
            }
        }
        for f in &mut b.faces {
            match &mut f.surface {
                ddc_io::exact::Surface::Plane(ax) | ddc_io::exact::Surface::Cylinder { ax, .. } => ax.o = ax.o + at,
                _ => {}
            }
        }
        doc.parts.push(Part { name: format!("p{i}"), body: b, rgb: None });
        doc.roots.push(Node::leaf(&format!("p{i}"), Ax3::WORLD, i as usize));
    }
    let text = write(&doc, &WriteOptions { schema: Schema::Ap214, units: ddc_io::meshx::Units::Millimetre, stamp: String::new() }).unwrap();
    let start = text.find("DATA;").unwrap() + 5;
    let end = text.rfind("ENDSEC;").unwrap();
    let data: Vec<&str> = text[start..end].split_inclusive('\n').collect();
    let number = |s: &str| s.bytes().take_while(u8::is_ascii_digit).fold(0u64, |n, d| n * 10 + u64::from(d - b'0'));
    let top = data.iter().filter_map(|l| l.strip_prefix('#')).map(number).max().unwrap();
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    use std::io::Write as _;
    out.write_all(text[..start].as_bytes()).unwrap();
    let (mut written, mut copy) = (0, 0u64);
    let mut line = String::new();
    while written < bytes {
        for l in &data {
            line.clear();
            let mut rest = *l;
            while let Some(k) = rest.find('#') {
                line.push_str(&rest[..=k]);
                rest = &rest[k + 1..];
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                if digits > 0 {
                    let _ = write!(line, "{}", number(rest) + copy * top);
                    rest = &rest[digits..];
                }
            }
            line.push_str(rest);
            written += line.len();
            out.write_all(line.as_bytes()).unwrap();
        }
        copy += 1;
    }
    out.write_all(text[end..].as_bytes()).unwrap();
}

/// Peak and current resident memory, MB (Linux).
fn memory(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()))
        .map_or(0, |kb| kb / 1024)
}

#[test]
fn step_reading_at_scale() {
    if let Ok(job) = std::env::var("STEP_SCALE_JOB") {
        let (how, path) = job.split_once(' ').unwrap();
        let t = std::time::Instant::now();
        let n = match how {
            "parts" => ddc_io::step::read_file(path.as_ref(), None).map(|r| r.0.parts.len()),
            "component" => ddc_io::compimport::step::read(&std::fs::read(path).unwrap()).map(|r| r.parts.len()),
            _ => ddc_io::step::read_exact(&std::fs::read(path).unwrap()).map(|r| r.0.roots.len()),
        };
        println!("FIGURE {how}: {:.1} s, peak {} MB, held after {} MB, {n:?}", t.elapsed().as_secs_f64(), memory("VmHWM:"), memory("VmRSS:"));
        return;
    }
    if cfg!(debug_assertions) {
        let out = Command::new(env!("CARGO"))
            .args(["test", "--release", "--locked", "-p", "ddc-io", "--test", "step_scale", "--", "--nocapture"])
            .output()
            .unwrap();
        panic!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr).lines().rev().take(20).collect::<Vec<_>>().join("\n"));
    }
    let mut report = String::new();
    for mb in [50, 200, 400] {
        let path = std::env::temp_dir().join(format!("scale_{mb}.step"));
        generate(&path, mb * 1024 * 1024);
        for how in ["parts", "component", "exact"] {
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["step_reading_at_scale", "--exact", "--nocapture"])
                .env("STEP_SCALE_JOB", format!("{how} {}", path.display()))
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let line = text.lines().find(|l| l.contains("FIGURE")).map_or_else(|| format!("{how}: failed, {}", out.status), str::to_string);
            println!("{mb} MB {line}");
            let _ = writeln!(report, "{mb} MB {line}");
        }
        let _ = std::fs::remove_file(&path);
    }
    println!("{report}");
}
