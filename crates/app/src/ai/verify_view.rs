// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The verification view: how the assistant sees the result of its own work. An offscreen render
//! of the model goes to the model with measured facts (how much is drawn, where, how many
//! colours, what the model holds).

use super::session::Core;
use ddc_ai::ImageData;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

/// Renders of the model itself always reach the model in use (owner's decision): they show
/// only the project the assistant already reads as data. Screen snapshots, which can show other
/// windows, still need the person's consent (`egress.snapshots`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Full,
}

pub fn decide(_snapshots: bool, _local_model: bool, _rule: Option<&str>) -> Option<Access> {
    Some(Access::Full)
}

pub fn access(_c: &Core) -> Result<Access, String> {
    Ok(Access::Full)
}

fn decode(png_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut r = png::Decoder::new(png_bytes).read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err("the render is not 8-bit RGBA".into());
    }
    buf.truncate(info.buffer_size());
    Ok((buf, info.width, info.height))
}

/// Facts read from the pixels of a render: the share drawn on the background, the box they
/// span (0..1 of the image), how many distinct colours there are, and whether it is blank.
pub fn metrics(png_bytes: &[u8]) -> Result<J, String> {
    let (px, w, h) = decode(png_bytes)?;
    let bg = [px[0], px[1], px[2]];
    let far = |p: &[u8]| (0..3).any(|k| p[k].abs_diff(bg[k]) > 12);
    let (mut n, mut x0, mut y0, mut x1, mut y1) = (0usize, w, h, 0, 0);
    let mut colours = std::collections::HashSet::new();
    for (i, p) in px.chunks_exact(4).enumerate() {
        if far(p) {
            let (x, y) = (i as u32 % w, i as u32 / w);
            n += 1;
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            colours.insert((p[0] >> 5, p[1] >> 5, p[2] >> 5));
        }
    }
    let share = n as f64 / (w as f64 * h as f64).max(1.0);
    let r = |v: f64| (v * 1000.0).round() / 1000.0;
    let bbox = if n == 0 {
        J::Null
    } else {
        json!([
            r(x0 as f64 / w as f64),
            r(y0 as f64 / h as f64),
            r((x1 + 1) as f64 / w as f64),
            r((y1 + 1) as f64 / h as f64)
        ])
    };
    Ok(json!({"pixels": [w, h], "drawn_share": r(share), "drawn_box": bbox,
              "colours": colours.len(), "blank": share < 0.0005}))
}

/// What a render sends on: the pictures and the facts, by access.
pub fn deliver(acc: Access, img: ImageData) -> Result<(Vec<ImageData>, J), String> {
    let m = metrics(&img.bytes)?;
    Ok(match acc {
        Access::Full => (vec![img], m),
    })
}

/// What the model holds, by category: the check that a script made what it was meant to.
pub fn model_facts(c: &Core) -> J {
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for r in super::rows::rows(&c.ed).iter() {
        let k = json!(r.cat).as_str().unwrap_or("?").to_string();
        *by.entry(k).or_default() += 1;
    }
    json!({"elements_by_category": by})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square_png(w: u32, h: u32, side: u32) -> ImageData {
        let mut px = vec![255u8; (w * h * 4) as usize];
        for y in 10..10 + side {
            for x in 20..20 + side {
                let i = ((y * w + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[200, 30, 30, 255]);
            }
        }
        ImageData {
            mime: "image/png",
            bytes: std::sync::Arc::new(super::super::session::encode_png(&px, w, h).unwrap()),
            width: w,
            height: h,
        }
    }

    #[test]
    fn renders_of_the_model_always_reach_the_model() {
        for (snaps, local, rule) in [(false, false, None), (false, false, Some("metrics")), (false, false, Some("off")), (true, false, None)] {
            assert_eq!(decide(snaps, local, rule), Some(Access::Full), "{snaps} {local} {rule:?}");
        }
    }

    #[test]
    fn metrics_measure_what_is_drawn_and_a_blank_view_says_so() {
        let m = metrics(&square_png(200, 100, 40).bytes).unwrap();
        assert_eq!(m["pixels"], json!([200, 100]));
        let share = m["drawn_share"].as_f64().unwrap();
        assert!((share - 1600.0 / 20000.0).abs() < 1e-3, "{share}");
        assert_eq!(m["drawn_box"], json!([0.1, 0.1, 0.3, 0.5]));
        assert_eq!(m["blank"], json!(false));
        let blank = metrics(&square_png(200, 100, 0).bytes).unwrap();
        assert_eq!(blank["blank"], json!(true));
        assert_eq!(blank["drawn_box"], J::Null);
    }

    #[test]
    fn a_render_is_sent_whole_with_its_facts() {
        let img = square_png(800, 400, 100);
        let (full, facts) = deliver(Access::Full, img).unwrap();
        assert_eq!(full[0].width, 800);
        assert!(facts.get("picture").is_none());
    }
}
