// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The net under `rtl::display`: at the end of every pass, text painted by plain egui calls (a
//! label, a tooltip, a painter string) that still holds Arabic letters in logical order is laid
//! out again shaped and reordered. Without it such text comes out unjoined and mirrored. Text a
//! caller ordered first and egui wrapped after (`Theme::rich` in a label) is broken again: its
//! rows stand in reverse.
use std::collections::BTreeSet;
use std::sync::Arc;

use egui::epaint::text::{Fonts, LayoutJob, LayoutSection};
use egui::layers::ShapeIdx;
use egui::{Context, Galley, LayerId, Shape};

/// Arabic letters as typed: egui draws them unjoined and left to right.
pub fn unshaped(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x621..=0x63A | 0x641..=0x64A))
}

/// One paragraph in visual order that egui broke into rows: the first words ended up in the last one.
fn broken_visual(g: &Galley) -> bool {
    let t = g.text();
    crate::i18n::rtl()
        && g.rows.len() > 1
        && !g.elided
        && !t.contains('\n')
        && t.chars().any(|c| matches!(c as u32, 0xFB50..=0xFDFF | 0xFE70..=0xFEFC))
        && g.job.wrap.max_width.is_finite()
}

/// Rows of visual-order text: its first words are at the right end, so the rows fill from there.
fn break_visual(s: &str, max: f32, mut width: impl FnMut(&str) -> f32) -> String {
    let (mut lines, mut cur) = (Vec::new(), String::new());
    for word in s.split(' ').rev() {
        let cand = if cur.is_empty() { word.to_owned() } else { format!("{word} {cur}") };
        if !cur.is_empty() && width(&cand) > max {
            lines.push(std::mem::replace(&mut cur, word.to_owned()));
        } else {
            cur = cand;
        }
    }
    lines.push(cur);
    lines.join("\n")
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
pub(crate) fn first_strong_rtl(s: &str) -> bool {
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

fn find(shape: &Shape, path: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, Arc<LayoutJob>, usize)>, letters: &mut BTreeSet<char>) {
    if let Shape::Text(t) = shape {
        if !t.galley.text().is_ascii() {
            letters.extend(t.galley.text().chars().filter(|c| crate::i18n_fonts::foreign(*c)));
        }
    }
    match shape {
        Shape::Text(t) if unshaped(t.galley.text()) || broken_visual(&t.galley) => {
            out.push((path.clone(), t.galley.job.clone(), t.galley.rows.len()));
        }
        Shape::Vec(v) => {
            for (i, s) in v.iter().enumerate() {
                path.push(i);
                find(s, path, out, letters);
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
            let width = |s: &str| fonts.layout_no_wrap(s.to_owned(), font.clone(), color).size().x;
            if unshaped(&job.text) {
                crate::rtl::display_wrapped(&job.text, rtl, job.wrap.max_width, width)
            } else {
                break_visual(&job.text, job.wrap.max_width, width)
            }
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
    let mut letters = BTreeSet::new();
    ctx.graphics(|g| {
        for &layer in &layers {
            let Some(list) = g.get(layer) else { continue };
            for (idx, cs) in list.all_entries().enumerate() {
                let mut found = vec![];
                find(&cs.shape, &mut vec![], &mut found, &mut letters);
                todo.extend(found.into_iter().map(|(path, job, rows)| Todo { layer, idx, path, job, rows }));
            }
        }
    });
    crate::i18n_fonts::miss(ctx, &letters);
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

    /// Text ordered before it was wrapped reads from its first row on.
    #[test]
    fn rows_of_ordered_text_start_with_its_first_words() {
        let text = "اسحب لتدوير المشهد ثم اضغط لملاءمة الكل في النافذة الرئيسية";
        let ctx = crate::theme::headless_ctx();
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let shown = crate::rtl::display_for(text, true).into_owned();
        let word = |w: &str| crate::rtl::display_for(w, true).into_owned();
        let out = ctx.fonts(|f| {
            let g = f.layout(shown.clone(), egui::FontId::proportional(13.0), egui::Color32::BLACK, 120.0);
            assert!(g.rows.len() > 1 && !unshaped(g.text()), "egui wrapped ordered text");
            shaped_job(&g.job, g.rows.len(), f).text
        });
        let rows: Vec<&str> = out.split('\n').collect();
        assert!(rows.len() > 1 && rows[0].ends_with(&word("اسحب")), "{rows:?}");
        assert!(rows[rows.len() - 1].starts_with(&word("الرئيسية")), "{rows:?}");
        let mut back: Vec<&str> = rows.iter().flat_map(|r| r.split(' ').rev()).collect();
        back.reverse();
        assert_eq!(back.join(" "), shown, "no word is lost");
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
