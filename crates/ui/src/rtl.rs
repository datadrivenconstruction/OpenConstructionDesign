// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Display shaping for right-to-left text: egui draws glyphs left to right, one per code point, with
//! no joining and no bidi. `display` turns logical text into what egui can draw: Arabic letters
//! replaced by their contextual presentation forms (ar, fa, ur), then the Unicode bidi algorithm
//! (UAX #9, `unicode-bidi`) reorders runs so digits and Latin words stay left to right.
//! Apply once, at draw time (`Theme::rich` does); never to text that is stored, compared or searched.
use std::borrow::Cow;

use crate::rtl_table::{FORMS, LAM_ALEF};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Join {
    /// Joins both neighbours (also ZWJ).
    Dual,
    /// Joins the previous letter only (alef, dal, waw, ...).
    Right,
    /// Combining mark: ignored when looking for neighbours.
    Trans,
    None,
}

fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6DC | 0x6DF..=0x6E4 | 0x6E7 | 0x6E8
        | 0x6EA..=0x6ED | 0x8D3..=0x8FF | 0x591..=0x5BD | 0x5BF | 0x5C1 | 0x5C2 | 0x5C4 | 0x5C5 | 0x5C7)
}

fn forms(c: char) -> Option<&'static [u32; 4]> {
    FORMS.binary_search_by_key(&c, |e| e.0).ok().map(|i| &FORMS[i].1)
}

fn join_of(c: char) -> Join {
    if c == '\u{200D}' {
        return Join::Dual;
    }
    if is_mark(c) {
        return Join::Trans;
    }
    match forms(c) {
        Some(f) if f[2] != 0 || f[3] != 0 => Join::Dual,
        Some(f) if f[1] != 0 => Join::Right,
        _ => Join::None,
    }
}

/// Replaces Arabic-script letters by the isolated/final/initial/medial presentation forms and joins
/// lam+alef into its ligature. Logical order is kept; ZWJ/ZWNJ are consumed.
pub fn shape_arabic(s: &str) -> String {
    let ch: Vec<char> = s.chars().collect();
    let kinds: Vec<Join> = ch.iter().map(|c| join_of(*c)).collect();
    let prev_joins = |i: usize| {
        kinds[..i].iter().rev().find(|k| **k != Join::Trans).is_some_and(|k| *k == Join::Dual)
    };
    let next_joins = |i: usize| {
        kinds[i + 1..].iter().find(|k| **k != Join::Trans).is_some_and(|k| matches!(k, Join::Dual | Join::Right))
    };
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < ch.len() {
        let c = ch[i];
        i += 1;
        if c == '\u{200C}' || c == '\u{200D}' {
            continue;
        }
        let Some(f) = forms(c) else {
            out.push(c);
            continue;
        };
        let pj = prev_joins(i - 1);
        if c == '\u{644}' {
            if let Some(l) = ch.get(i).and_then(|a| LAM_ALEF.iter().find(|e| e.0 == *a)) {
                let g = if pj { l.1[1] } else { l.1[0] };
                out.extend(char::from_u32(g));
                i += 1;
                continue;
            }
        }
        let nj = kinds[i - 1] == Join::Dual && next_joins(i - 1);
        // index: 0 isolated, 1 final, 2 initial, 3 medial
        let want = match (pj, nj) {
            (true, true) => 3,
            (true, false) => 1,
            (false, true) => 2,
            (false, false) => 0,
        };
        let g = [f[want], f[if want == 3 { 1 } else { want }], f[0]].into_iter().find(|g| *g != 0);
        out.push(g.and_then(char::from_u32).unwrap_or(c));
    }
    out
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        '⟨' => '⟩',
        '⟩' => '⟨',
        c => c,
    }
}

/// Visual (left-to-right drawing) order of one line of logical text; `base_rtl` is the paragraph direction.
pub fn reorder_line(line: &str, base_rtl: bool) -> String {
    use unicode_bidi::{BidiInfo, Level};
    let level = if base_rtl { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(line, Some(level));
    let mut out = String::with_capacity(line.len());
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let seg = &line[run.clone()];
            if !levels[run.start].is_rtl() {
                out.push_str(seg);
                continue;
            }
            // reverse clusters, not code points. A mark has no width and is drawn where the pen
            // stands, so it goes before its base letter: after it, it would land on the next letter.
            let mut clusters: Vec<(char, String)> = Vec::new();
            for c in seg.chars() {
                match clusters.last_mut() {
                    Some(last) if is_mark(c) => last.1.push(c),
                    _ => clusters.push((mirror(c), String::new())),
                }
            }
            for (base, marks) in clusters.iter().rev() {
                out.push_str(marks);
                out.push(*base);
            }
        }
    }
    out
}

/// True when `s` has Hebrew or Arabic-script letters, i.e. needs `display`.
pub fn contains_rtl(s: &str) -> bool {
    has_rtl(s)
}

fn has_rtl(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

fn is_shaped(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0xFB50..=0xFDFF | 0xFE70..=0xFEFF))
}

/// Shapes and reorders `s` for drawing. Text without right-to-left letters is returned as is.
pub fn display_for(s: &str, base_rtl: bool) -> Cow<'_, str> {
    if !has_rtl(s) {
        return Cow::Borrowed(s);
    }
    // already shaped (a caller applied `display` earlier): reversing twice would undo it
    if is_shaped(s) {
        return Cow::Borrowed(s);
    }
    let shaped = shape_arabic(s);
    Cow::Owned(shaped.split('\n').map(|l| reorder_line(l, base_rtl)).collect::<Vec<_>>().join("\n"))
}

thread_local! {
    static RTL_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Test aid: `f` with this thread's interface direction set to `rtl`, the global language untouched.
pub fn with_rtl<R>(rtl: bool, f: impl FnOnce() -> R) -> R {
    let prev = RTL_HERE.with(|c| c.replace(Some(rtl)));
    let out = f();
    RTL_HERE.with(|c| c.set(prev));
    out
}

/// True while the interface is written right to left (this thread's `with_rtl` first).
pub fn ui_rtl() -> bool {
    RTL_HERE.with(std::cell::Cell::get).unwrap_or_else(crate::i18n::rtl)
}

/// `display_for` in the direction of the interface language.
pub fn display(s: &str) -> Cow<'_, str> {
    display_for(s, ui_rtl())
}

/// One line for a box `max` wide: the logical text is cut first (its end goes, the reading start
/// stays), then ordered. Cutting the ordered line would drop the first words of an Arabic name.
/// Text that needs no reordering comes back as it is, for the painter to cut.
pub fn display_cut(s: &str, base_rtl: bool, max: f32, mut width: impl FnMut(&str) -> f32) -> String {
    let shown = display_for(s, base_rtl);
    if matches!(shown, Cow::Borrowed(_)) || width(&shown) <= max {
        return shown.into_owned();
    }
    let ends: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    let (mut lo, mut hi) = (0, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(&display_for(&format!("{}…", &s[..ends[mid]]), base_rtl)) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    display_for(&format!("{}…", &s[..ends[lo]]), base_rtl).into_owned()
}

/// Wraps logical `s` into lines no wider than `max` (measured on the displayed line by `width`), then
/// orders each line visually, joined by `\n`. For multi-line labels: wrapping already-reordered text
/// would cut the visual line, not the logical one, and scramble the reading order.
pub fn display_wrapped(s: &str, base_rtl: bool, max: f32, mut width: impl FnMut(&str) -> f32) -> String {
    let mut lines: Vec<String> = Vec::new();
    for para in s.split('\n') {
        let mut cur = String::new();
        for word in para.split(' ') {
            let cand = if cur.is_empty() { word.to_owned() } else { format!("{cur} {word}") };
            if !cur.is_empty() && width(&display_for(&cand, base_rtl)) > max {
                lines.push(std::mem::replace(&mut cur, word.to_owned()));
            } else {
                cur = cand;
            }
        }
        lines.push(cur);
    }
    lines.iter().map(|l| display_for(l, base_rtl).into_owned()).collect::<Vec<_>>().join("\n")
}

/// Arabic-script letters still in logical form: nothing has shaped this text yet.
pub fn is_unjoined(s: &str) -> bool {
    !is_shaped(s) && s.chars().any(|c| forms(c).is_some())
}

/// Last step of a frame in a right-to-left interface. Text that reached the painter as logical
/// letters (a plain label, a hint, a table cell, a tooltip) is laid out again, joined and in visual
/// order, so no widget can draw loose letters. Only text with Arabic-script letters that no one
/// has shaped is touched (the runs of a mixed-format line are turned one by one); everything shaped earlier is left as it is.
pub fn join_painted(ctx: &egui::Context) -> Work {
    join_painted_in(ctx, crate::i18n::rtl())
}

/// Texts of `shape` (also inside grouped shapes) that no one has joined, with their place in it.
fn unjoined_texts(
    layer: egui::LayerId,
    shape: &egui::Shape,
    editing: Option<(egui::Rect, egui::Color32)>,
    path: &mut Vec<usize>,
    work: &mut Work,
    out: &mut Vec<(egui::LayerId, Vec<usize>, std::sync::Arc<egui::text::LayoutJob>)>,
) {
    work.visited += 1;
    match shape {
        egui::Shape::Text(t) => {
            // the hint of an empty field sits under the caret too, but it is no content: turn it.
            // It is drawn in the weak colour or one of its own, but always starts where the caret stands.
            let in_edit = editing.is_some_and(|(c, weak)| {
                t.fallback_color != weak
                    && (c.center().x - t.pos.x).abs() > 2.0
                    && t.visual_bounding_rect().expand(3.0).contains(c.center())
            });
            if !in_edit && is_unjoined(&t.galley.job.text) {
                out.push((layer, path.clone(), t.galley.job.clone()));
            }
        }
        egui::Shape::Vec(v) => {
            for (k, x) in v.iter().enumerate() {
                path.push(k);
                unjoined_texts(layer, x, editing, path, work, out);
                path.pop();
            }
        }
        _ => {}
    }
}

/// What a pass did: shapes it looked at, texts it laid out again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub visited: usize,
    pub relaid: usize,
}

fn shape_at<'a>(shape: &'a mut egui::Shape, path: &[usize]) -> Option<&'a mut egui::Shape> {
    match (path.split_first(), shape) {
        (None, s) => Some(s),
        (Some((k, rest)), egui::Shape::Vec(v)) => shape_at(v.get_mut(*k)?, rest),
        _ => None,
    }
}

/// `join_painted` for an explicit direction. Text inside the field being edited is left alone: its
/// cursor, selection and clicks are measured on the logical letters.
pub fn join_painted_in(ctx: &egui::Context, rtl: bool) -> Work {
    let mut work = Work::default();
    if !rtl {
        return work;
    }
    // the text field in use reports itself for the input method; any other focused widget
    // (a pane, a button) is not a field
    // and the text holding its caret is the one being edited
    let weak = ctx.style().visuals.weak_text_color();
    let editing = ctx.output(|o| o.ime.as_ref().map(|i| (i.cursor_rect, weak)));
    let mut layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    if !layers.contains(&egui::LayerId::background()) {
        layers.push(egui::LayerId::background());
    }
    let mut todo: Vec<(egui::LayerId, Vec<usize>, std::sync::Arc<egui::text::LayoutJob>)> = Vec::new();
    let mut path: Vec<usize> = Vec::new();
    ctx.graphics(|g| {
        for &layer in &layers {
            let Some(list) = g.get(layer) else { continue };
            for (i, cs) in list.all_entries().enumerate() {
                path.clear();
                path.push(i);
                unjoined_texts(layer, &cs.shape, editing, &mut path, &mut work, &mut todo);
            }
        }
    });
    if todo.is_empty() {
        return work;
    }
    work.relaid = todo.len();
    let done: Vec<_> = ctx.fonts(|f| {
        todo.into_iter()
            .map(|(layer, path, job)| {
                let mut j = (*job).clone();
                if job.sections.len() > 1 {
                    // runs of one line: the first is rightmost, each is turned on its own
                    j.text.clear();
                    j.sections = job
                        .sections
                        .iter()
                        .rev()
                        .map(|sec| {
                            let part = display_for(&job.text[sec.byte_range.clone()], true);
                            let from = j.text.len();
                            j.text.push_str(&part);
                            let mut s = sec.clone();
                            s.byte_range = from..j.text.len();
                            s
                        })
                        .collect();
                    return (layer, path, f.layout_job(j));
                }
                let fmt = job.sections[0].format.clone();
                let max = job.wrap.max_width;
                let text = if max.is_finite() {
                    display_wrapped(&job.text, true, max, |t| {
                        f.layout_no_wrap(t.to_owned(), fmt.font_id.clone(), fmt.color).size().x
                    })
                } else {
                    display_for(&job.text, true).into_owned()
                };
                j.sections[0].byte_range = 0..text.len();
                j.text = text;
                (layer, path, f.layout_job(j))
            })
            .collect()
    });
    ctx.graphics_mut(|g| {
        for (layer, path, galley) in done {
            if let Some(list) = g.get_mut(layer) {
                list.mutate_shape(egui::layers::ShapeIdx(path[0]), |cs| {
                    if let Some(egui::Shape::Text(t)) = shape_at(&mut cs.shape, &path[1..]) {
                        t.galley = galley;
                    }
                });
            }
        }
    });
    work
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(cps: &[u32]) -> String {
        cps.iter().filter_map(|c| char::from_u32(*c)).collect()
    }

    #[test]
    fn salam_takes_joined_forms() {
        // س initial, lam+alef final ligature, م isolated (alef does not join forward)
        assert_eq!(shape_arabic("سلام"), s(&[0xFEB3, 0xFEFC, 0xFEE1]));
        // no ligature: ب initial, ا final; ك medial between joiners
        assert_eq!(shape_arabic("باب"), s(&[0xFE91, 0xFE8E, 0xFE8F]));
        assert_eq!(shape_arabic("مكتب"), s(&[0xFEE3, 0xFEDC, 0xFE98, 0xFE90]));
    }

    #[test]
    fn single_letters_and_non_arabic_stay() {
        assert_eq!(shape_arabic("ب"), s(&[0xFE8F]));
        assert_eq!(shape_arabic("abc 123 ."), "abc 123 .");
    }

    #[test]
    fn lam_alef_is_one_ligature() {
        assert_eq!(shape_arabic("لا"), s(&[0xFEFB]));
        assert_eq!(shape_arabic("بلا"), s(&[0xFE91, 0xFEFC]));
    }

    #[test]
    fn marks_do_not_break_joining() {
        // ب + fatha + ل: ba is initial through the mark
        assert_eq!(shape_arabic("بَل"), s(&[0xFE91, 0x64E, 0xFEDE]));
    }

    #[test]
    fn persian_and_urdu_letters_join() {
        // گ (U+06AF) initial FB94, ی (U+06CC) final FBFD
        assert_eq!(shape_arabic("گی"), s(&[0xFB94, 0xFBFD]));
        // ے (U+06D2) is right-joining: final after ن
        assert_eq!(shape_arabic("نے"), s(&[0xFEE7, 0xFBAF]));
    }

    #[test]
    fn zwnj_breaks_and_zwj_forces_joining() {
        assert_eq!(shape_arabic("ب\u{200C}ب"), s(&[0xFE8F, 0xFE8F]));
        assert_eq!(shape_arabic("ب\u{200D}"), s(&[0xFE91]));
    }

    #[test]
    fn hebrew_is_reversed_without_shaping() {
        assert_eq!(reorder_line("שלום", true), "םולש");
    }

    #[test]
    fn numbers_and_latin_keep_left_to_right_inside_rtl() {
        let out = reorder_line("שלום 123 abc", true);
        // visual: abc, space, 123, space, reversed Hebrew
        assert_eq!(out, "abc 123 םולש");
        let out = reorder_line("abc שלום 12", false);
        // the number after a Hebrew word belongs to the right-to-left run but keeps its own digit order
        assert_eq!(out, "abc 12 םולש");
    }

    #[test]
    fn brackets_mirror_in_rtl_runs() {
        assert_eq!(reorder_line("(שלום)", true), "(םולש)");
        assert_eq!(reorder_line("א (ב)", true), "(ב) א");
    }

    #[test]
    fn display_orders_shaped_arabic_with_embedded_number() {
        let out = display_for("سلام 42", true);
        // number on the left, then the word reversed: meem, lam-alef, seen
        assert_eq!(out, format!("42 {}", s(&[0xFEE1, 0xFEFC, 0xFEB3])));
    }

    #[test]
    fn plain_and_already_shaped_text_is_untouched() {
        assert!(matches!(display_for("Open file", true), Cow::Borrowed(_)));
        let done = display_for("سلام", true).into_owned();
        assert_eq!(display_for(&done, true), done);
    }

    #[test]
    fn wrapping_cuts_the_logical_line() {
        // width = number of chars; three Hebrew words of 2 letters, max 5 -> two words per line
        let out = display_wrapped("אב גד הו", true, 5.0, |t| t.chars().count() as f32);
        assert_eq!(out, "דג בא\nוה");
    }
    fn painted(texts: &[&str], pass: Option<bool>, edit: Option<&str>) -> Vec<String> {
        fn collect(sh: &egui::Shape, out: &mut Vec<String>) {
            match sh {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(v) => v.iter().for_each(|x| collect(x, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, crate::i18n::Lang::Ar));
        let mut buf = edit.unwrap_or("").to_owned();
        let id = egui::Id::new("rtl.edit");
        let mut last = Vec::new();
        for frame in 0..4 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for t in texts {
                        ui.label(*t);
                    }
                    if edit.is_some() {
                        ui.add(egui::TextEdit::singleline(&mut buf).id(id));
                    }
                });
                if edit.is_some() && frame == 1 {
                    ctx.memory_mut(|m| m.request_focus(id));
                }
                if let Some(rtl) = pass {
                    join_painted_in(ctx, rtl);
                }
            });
            last.clear();
            out.shapes.iter().for_each(|c| collect(&c.shape, &mut last));
        }
        last
    }

    /// The work of a pass is counted, not timed: nothing in a left-to-right interface, one visit
    /// per shape and no layout at all when no text needs joining, however many rows there are.
    #[test]
    fn the_pass_does_counted_work_only() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, crate::i18n::Lang::Ar));
        const ROWS: usize = 3000;
        let (mut ltr, mut latin) = (Work::default(), Work::default());
        for frame in 0..3 {
            ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for k in 0..ROWS {
                        let g = ui.painter().layout_no_wrap(format!("row {k}"), egui::FontId::proportional(13.0), egui::Color32::WHITE);
                        let t = egui::Shape::galley(egui::pos2(0.0, k as f32), g, egui::Color32::WHITE);
                        ui.painter().add(egui::Shape::Vec(vec![t]));
                    }
                });
                if frame == 2 {
                    ltr = join_painted_in(ctx, false);
                    latin = join_painted_in(ctx, true);
                }
            });
        }
        assert_eq!(ltr, Work::default());
        assert_eq!(latin.relaid, 0, "Latin text was laid out again");
        assert!(latin.visited >= ROWS && latin.visited <= 3 * ROWS + 100, "{latin:?}");
        // the same rows with one Arabic word each: each is laid out once, and again never
        let mut ar = Work::default();
        let mut second = Work::default();
        for frame in 0..3 {
            ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for k in 0..ROWS {
                        let g = ui.painter().layout_no_wrap("\u{645}\u{644}\u{641}".to_owned(), egui::FontId::proportional(13.0), egui::Color32::WHITE);
                        ui.painter().add(egui::Shape::galley(egui::pos2(0.0, k as f32), g, egui::Color32::WHITE));
                    }
                });
                if frame == 2 {
                    ar = join_painted_in(ctx, true);
                    second = join_painted_in(ctx, true);
                }
            });
        }
        assert_eq!(ar.relaid, ROWS, "{ar:?}");
        assert_eq!(second.relaid, 0, "a text was turned twice: {second:?}");
    }

    #[test]
    fn text_inside_a_grouped_shape_is_joined_too() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, crate::i18n::Lang::Ar));
        let word = "\u{645}\u{644}\u{641}";
        let mut got = Vec::new();
        for _ in 0..2 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let g = ui.painter().layout_no_wrap(word.to_owned(), egui::FontId::proportional(14.0), egui::Color32::WHITE);
                    let t = egui::Shape::galley(egui::pos2(10.0, 10.0), g, egui::Color32::WHITE);
                    ui.painter().add(egui::Shape::Vec(vec![egui::Shape::Vec(vec![t])]));
                });
                join_painted_in(ctx, true);
            });
            got.clear();
            fn all(sh: &egui::Shape, out: &mut Vec<String>) {
                match sh {
                    egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                    egui::Shape::Vec(v) => v.iter().for_each(|x| all(x, out)),
                    _ => {}
                }
            }
            out.shapes.iter().for_each(|c| all(&c.shape, &mut got));
        }
        assert!(got.contains(&"\u{FED2}\u{FEE0}\u{FEE3}".to_owned()), "{got:?}");
    }

    #[test]
    fn painted_arabic_is_joined_and_keeps_latin_runs() {
        // (logical text, what is drawn left to right): the word is joined and turned, the Latin run,
        // path and digits keep their own order
        for (t, drawn) in [
            ("\u{645}\u{644}\u{641} IFC 4.3", "IFC 4.3 \u{FED2}\u{FEE0}\u{FEE3}"),
            ("C:/proj/a.ifc \u{645}\u{644}\u{641}", "\u{FED2}\u{FEE0}\u{FEE3} C:/proj/a.ifc"),
            ("\u{645}\u{644}\u{641} 12 \u{645}", "\u{FEE1} 12 \u{FED2}\u{FEE0}\u{FEE3}"),
        ] {
            let got = painted(&[t], Some(true), None);
            assert!(got.contains(&drawn.to_owned()), "{t:?}: wanted {drawn:?} in {got:?}");
        }
    }

    #[test]
    fn painted_text_shaped_earlier_is_not_turned_twice() {
        let shaped = "IFC 4.3 \u{FED2}\u{FEE0}\u{FEE3}".to_owned();
        let got = painted(&[&shaped], Some(true), None);
        assert!(got.contains(&shaped), "{got:?}");
    }

    #[test]
    fn painted_text_stays_as_drawn_in_a_left_to_right_interface() {
        let t = "\u{645}\u{644}\u{641}";
        let got = painted(&[t], Some(false), None);
        assert!(got.contains(&t.to_owned()), "{got:?}");
    }

    #[test]
    fn the_field_being_edited_keeps_its_logical_letters() {
        let typed = "\u{645}\u{644}\u{641}";
        let got = painted(&[], Some(true), Some(typed));
        assert!(got.contains(&typed.to_owned()), "{got:?}");
    }

    /// The hint of a focused empty field lies under the caret but is not what is being edited.
    #[test]
    fn the_hint_of_a_focused_empty_field_is_joined() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, crate::i18n::Lang::Ar));
        let hint = "\u{645}\u{644}\u{641}";
        let mut buf = String::new();
        let id = egui::Id::new("rtl.hint");
        let mut seen = Vec::new();
        for frame in 0..4 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut buf).id(id).hint_text(hint));
                });
                if frame == 1 {
                    ctx.memory_mut(|m| m.request_focus(id));
                }
                join_painted_in(ctx, true);
            });
            seen.clear();
            for c in &out.shapes {
                if let egui::Shape::Text(t) = &c.shape {
                    seen.push(t.galley.text().to_owned());
                }
            }
        }
        assert!(seen.iter().any(|x| is_shaped(x)), "{seen:?}");
        assert!(!seen.contains(&hint.to_owned()), "{seen:?}");
    }

    /// A hint in a colour of its own (as the fields of the app set) is joined too.
    #[test]
    fn a_hint_in_its_own_colour_is_joined() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, crate::i18n::Lang::Ar));
        let hint = "\u{645}\u{644}\u{641}";
        let mut buf = String::new();
        let id = egui::Id::new("rtl.hint.colour");
        let mut seen = Vec::new();
        for frame in 0..4 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let h = egui::RichText::new(hint).color(egui::Color32::from_rgb(200, 30, 30));
                    ui.add(egui::TextEdit::singleline(&mut buf).id(id).hint_text(h));
                });
                if frame == 1 {
                    ctx.memory_mut(|m| m.request_focus(id));
                }
                join_painted_in(ctx, true);
            });
            seen.clear();
            for c in &out.shapes {
                if let egui::Shape::Text(t) = &c.shape {
                    seen.push(t.galley.text().to_owned());
                }
            }
        }
        assert!(seen.iter().any(|x| is_shaped(x)), "{seen:?}");
        assert!(!seen.contains(&hint.to_owned()), "{seen:?}");
    }

    /// A mark is drawn at the pen position and takes no width: it must come right before its base
    /// letter in drawing order, or it ends up on the neighbour.
    #[test]
    fn a_vowel_mark_is_drawn_on_its_own_letter() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, crate::i18n::Lang::Ar));
        // beh + fatha, teh + damma, seen: logical order
        let logical = "\u{628}\u{64e}\u{62a}\u{64f}\u{633}";
        let shown = display_for(logical, true).into_owned();
        // fonts take effect on the next pass
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let font = egui::FontId { size: 20.0, family: crate::theme::family(crate::theme::W_REGULAR) };
            let g = ctx.fonts(|f| f.layout_no_wrap(shown.clone(), font, egui::Color32::WHITE));
            let gl = &g.rows[0].row.glyphs;
            for (k, x) in gl.iter().enumerate() {
                if is_mark(x.chr) {
                    let base = gl.get(k + 1).expect("a mark is followed by its letter");
                    assert!(!is_mark(base.chr) && (x.pos.x - base.pos.x).abs() < 0.01, "{shown:?}: mark {:?} at {} base {:?} at {}", x.chr, x.pos.x, base.chr, base.pos.x);
                }
            }
            assert_eq!(gl.iter().filter(|x| is_mark(x.chr)).count(), 2, "{shown:?}");
        });
    }

    #[test]
    fn join_painted_costs_nothing_in_a_left_to_right_interface() {
        let ctx = egui::Context::default();
        let t = std::time::Instant::now();
        for _ in 0..100_000 {
            join_painted_in(&ctx, false);
        }
        assert!(t.elapsed().as_millis() < 500, "{:?}", t.elapsed());
    }
    /// Where a click at `x` puts the cursor in a field holding Arabic, with or without the pass.
    fn click_cursor(pass: bool, x: f32) -> Option<usize> {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, crate::i18n::Lang::Ar));
        let mut buf = "\u{645}\u{644}\u{641} \u{645}\u{644}\u{641} \u{645}\u{644}\u{641}".to_owned();
        let id = egui::Id::new("rtl.click");
        let mut rect = egui::Rect::NOTHING;
        let mut events: Vec<egui::Event> = Vec::new();
        for frame in 0..6 {
            let input = egui::RawInput { events: std::mem::take(&mut events), ..Default::default() };
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    rect = ui.add(egui::TextEdit::singleline(&mut buf).id(id).desired_width(200.0)).rect;
                });
                if pass {
                    join_painted_in(ctx, true);
                }
            });
            if frame == 1 {
                let p = egui::pos2(rect.left() + x, rect.center().y);
                events.push(egui::Event::PointerMoved(p));
                events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
                events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
            }
        }
        egui::TextEdit::load_state(&ctx, id).and_then(|st| st.cursor.char_range()).map(|r| r.primary.index)
    }

    #[test]
    fn a_click_in_an_arabic_field_lands_on_the_same_letter_with_the_pass() {
        for x in [4.0, 12.0, 24.0, 40.0, 70.0] {
            let without = click_cursor(false, x);
            assert!(without.is_some(), "no cursor at {x}");
            assert_eq!(click_cursor(true, x), without, "click at {x}");
        }
    }
}
