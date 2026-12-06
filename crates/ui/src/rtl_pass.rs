// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The net under `rtl::display`: at the end of every pass, text painted by plain egui calls (a
//! label, a tooltip, a painter string) that still holds Arabic letters in logical order is laid
//! out again shaped and reordered. Without it such text comes out unjoined and mirrored.
use std::sync::Arc;

use egui::epaint::text::{Fonts, LayoutJob, LayoutSection};
use egui::layers::ShapeIdx;
use egui::{Context, Galley, LayerId, Shape};

/// Arabic letters as typed: egui draws them unjoined and left to right.
pub fn unshaped(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x621..=0x63A | 0x641..=0x64A))
}

/// Hooks the pass into `ctx` once.
pub fn install(ctx: &Context) {
    let id = egui::Id::new("ddc.rtl_pass");
    if ctx.data(|d| d.get_temp::<bool>(id)).is_some() {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, true));
    ctx.on_end_pass("ddc.rtl", Arc::new(shape_pass));
}

/// The paragraph runs right to left when its first strong letter does (UAX #9 P2).
fn first_strong_rtl(s: &str) -> bool {
    s.chars()
        .find(|c| crate::rtl::contains_rtl(c.encode_utf8(&mut [0; 4])) || c.is_alphabetic())
        .is_some_and(|c| crate::rtl::contains_rtl(c.encode_utf8(&mut [0; 4])))
}

struct Todo {
    layer: LayerId,
    idx: usize,
    path: Vec<usize>,
    job: Arc<LayoutJob>,
    rows: usize,
}

fn find(shape: &Shape, path: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, Arc<LayoutJob>, usize)>) {
    match shape {
        Shape::Text(t) if unshaped(t.galley.text()) => {
            out.push((path.clone(), t.galley.job.clone(), t.galley.rows.len()));
        }
        Shape::Vec(v) => {
            for (i, s) in v.iter().enumerate() {
                path.push(i);
                find(s, path, out);
                path.pop();
            }
        }
        _ => {}
    }
}

fn put(shape: &mut Shape, path: &[usize], galley: Arc<Galley>) {
    match (shape, path.split_first()) {
        (Shape::Text(t), None) => t.galley = galley,
        (Shape::Vec(v), Some((i, rest))) => {
            if let Some(s) = v.get_mut(*i) {
                put(s, rest, galley);
            }
        }
        _ => {}
    }
}

/// `job` with its text shaped and in visual order; a wrapped paragraph is broken into lines
/// first, as `rtl::display_wrapped` does.
fn shaped_job(job: &LayoutJob, rows: usize, fonts: &Fonts) -> LayoutJob {
    let mut out = job.clone();
    let rtl = crate::i18n::rtl() || first_strong_rtl(&job.text);
    let same = job.sections.windows(2).all(|w| w[0].format == w[1].format);
    if same {
        let Some(first) = job.sections.first().cloned() else { return out };
        let text = if rows > 1 && job.wrap.max_width.is_finite() {
            let (font, color) = (first.format.font_id.clone(), first.format.color);
            crate::rtl::display_wrapped(&job.text, rtl, job.wrap.max_width, |s| {
                fonts.layout_no_wrap(s.to_owned(), font.clone(), color).size().x
            })
        } else {
            crate::rtl::display_for(&job.text, rtl).into_owned()
        };
        out.sections = vec![LayoutSection { byte_range: 0..text.len(), ..first }];
        out.text = text;
        return out;
    }
    // differently styled runs: each shaped on its own, in the paragraph's order
    let mut parts: Vec<(String, LayoutSection)> = job
        .sections
        .iter()
        .map(|s| {
            let t = job.text.get(s.byte_range.clone()).unwrap_or_default();
            (crate::rtl::display_for(t, rtl).into_owned(), s.clone())
        })
        .collect();
    if rtl {
        parts.reverse();
    }
    out.text.clear();
    out.sections.clear();
    for (t, s) in parts {
        let start = out.text.len();
        out.text.push_str(&t);
        out.sections.push(LayoutSection { byte_range: start..out.text.len(), ..s });
    }
    out
}

fn shape_pass(ctx: &Context) {
    let mut layers: Vec<LayerId> = ctx.memory(|m| m.layer_ids().collect());
    layers.push(LayerId::background());
    layers.extend(ctx.viewport(|v| v.this_pass.widgets.layer_ids().collect::<Vec<_>>()));
    let mut seen = Vec::with_capacity(layers.len());
    layers.retain(|l| {
        let new = !seen.contains(l);
        seen.push(*l);
        new
    });
    let mut todo: Vec<Todo> = vec![];
    ctx.graphics(|g| {
        for &layer in &layers {
            let Some(list) = g.get(layer) else { continue };
            for (idx, cs) in list.all_entries().enumerate() {
                let mut found = vec![];
                find(&cs.shape, &mut vec![], &mut found);
                todo.extend(found.into_iter().map(|(path, job, rows)| Todo { layer, idx, path, job, rows }));
            }
        }
    });
    if todo.is_empty() {
        return;
    }
    let laid: Vec<Arc<Galley>> =
        ctx.fonts(|f| todo.iter().map(|t| f.layout_job(shaped_job(&t.job, t.rows, f))).collect());
    ctx.graphics_mut(|g| {
        for (t, galley) in todo.into_iter().zip(laid) {
            if let Some(list) = g.get_mut(t.layer) {
                list.mutate_shape(ShapeIdx(t.idx), |cs| put(&mut cs.shape, &t.path, galley));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(out: &egui::FullOutput) -> Vec<String> {
        fn walk(s: &Shape, out: &mut Vec<String>) {
            match s {
                Shape::Text(t) => out.push(t.galley.text().to_owned()),
                Shape::Vec(v) => v.iter().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        let mut v = vec![];
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut v));
        v
    }

    #[test]
    fn plain_labels_panels_and_areas_come_out_shaped() {
        let ctx = crate::theme::headless_ctx();
        install(&ctx);
        install(&ctx);
        let hint = "اسحب: تدوير · F: ملاءمة الكل";
        // an area shows from its second pass (the first one only measures it)
        let mut out = Default::default();
        for _ in 0..2 {
            out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.label("سلام");
                    ui.label(egui::RichText::new("مكتب").strong());
                });
                egui::Area::new(egui::Id::new("t")).show(ctx, |ui| {
                    ui.label(hint);
                    ui.label("Level 1");
                });
            });
        }
        let got = texts(&out);
        let bad: Vec<&String> = got.iter().filter(|t| unshaped(t)).collect();
        assert!(bad.is_empty(), "unshaped: {bad:?}");
        for want in ["سلام", "مكتب", hint] {
            let w = crate::rtl::display_for(want, true).into_owned();
            assert!(got.contains(&w), "{want:?} not drawn as {w:?}: {got:?}");
        }
        assert!(got.iter().any(|t| t == "Level 1"), "latin text stays: {got:?}");
    }

    #[test]
    fn text_shaped_by_its_caller_is_left_alone() {
        let ctx = crate::theme::headless_ctx();
        install(&ctx);
        let done = crate::rtl::display_for("سلام", true).into_owned();
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| ui.label(done.clone()));
        });
        assert_eq!(texts(&out).iter().filter(|t| **t == done).count(), 1);
    }
}
