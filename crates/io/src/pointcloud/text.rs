// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Text clouds: XYZ/TXT/CSV/ASC (x y z [i] [r g b] or x y z r g b) and PTS (count line, x y z i r g b).
use super::{Builder, Cloud, Progress, CANCELLED};

pub(super) fn read(data: &[u8], pts: bool, prog: &mut dyn Progress) -> Result<Cloud, String> {
    let text = String::from_utf8_lossy(data);
    let total = data.len() as u64;
    let mut b = Builder::with_capacity(data.len() / 24);
    let mut done = 0u64;
    let mut vals: Vec<f64> = Vec::with_capacity(8);
    let mut first = true;
    for (n, line) in text.lines().enumerate() {
        done += line.len() as u64 + 1;
        if n % 65536 == 0 && !prog.tick(done.min(total), total) {
            return Err(CANCELLED.into());
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        vals.clear();
        let mut bad = false;
        for f in line
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .filter(|f| !f.is_empty())
        {
            // num-lint: scan file text, invariant form
            match f.parse::<f64>() {
                Ok(v) => vals.push(v),
                Err(_) => {
                    bad = true;
                    break;
                }
            }
        }
        let was_first = std::mem::replace(&mut first, false);
        // PTS count line, or a header row of a CSV
        if bad || (was_first && pts && vals.len() == 1) {
            if was_first {
                continue;
            }
            return Err(format!(
                "line {}: not a number in \"{}\"",
                n + 1,
                short(line)
            ));
        }
        if vals.len() < 3 {
            return Err(format!("line {}: expected x y z", n + 1));
        }
        let p = [vals[0], vals[1], vals[2]];
        // 5 columns (x y z i class) keep the intensity; columns past the 7th are ignored
        let (inten, rgb) = match vals.len() {
            3 => (None, None),
            4 | 5 => (Some(vals[3]), None),
            6 => (None, vals.get(3..6)),
            _ => (Some(vals[3]), vals.get(4..7)),
        };
        let rgb = rgb.map(|c| [c8(c[0]), c8(c[1]), c8(c[2])]);
        b.push(p, rgb, inten.map(|i| intensity16(i, pts)));
    }
    prog.tick(total, total);
    Ok(b.finish())
}

fn c8(v: f64) -> u8 {
    v.clamp(0.0, 255.0).round() as u8
}

/// PTS intensity is -2048..2047; other text files use 0..1, 0..255 or 0..65535.
fn intensity16(v: f64, pts: bool) -> u16 {
    let u = if pts {
        (v + 2048.0) / 4095.0
    } else if v <= 1.0 {
        v
    } else if v <= 255.0 {
        v / 255.0
    } else {
        v / 65535.0
    };
    (u.clamp(0.0, 1.0) * 65535.0).round() as u16
}

fn short(s: &str) -> String {
    s.chars().take(40).collect()
}
