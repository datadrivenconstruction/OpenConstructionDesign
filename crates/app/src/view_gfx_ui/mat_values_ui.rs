// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Material card section with the values calculations need: stiffness, Poisson's ratio, yield
//! stress and where they come from. An empty field stays empty; a density that equals the
//! program's typical one asks to be confirmed. Every change is one undo step through `run`.

use std::cell::RefCell;

use ddc_model::{MatKey, MatSet, MatValue};

use super::materials_win::{num_text, parse_num};
use super::{run, t};
use crate::editor::Editor;
use crate::ui_kit;
use crate::units::{ui_decimal_mark, DecimalMark};

/// Rows of the section; the density has its row in the card above.
const ROWS: [(MatKey, &str, &str); 3] = [
    (MatKey::E, "materials.mat.stiffness", "materials.unit.gpa"),
    (MatKey::Poisson, "materials.mat.poisson", ""),
    (MatKey::Yield, "materials.mat.yield", "materials.unit.mpa"),
];

#[derive(Default)]
struct St {
    name: String,
    /// The stored values the texts were made from.
    seen: Vec<MatValue>,
    text: [String; 3],
    source: String,
    /// The user has typed in the source box, also if it now reads as before.
    typed: bool,
    error: Option<String>,
    /// The decimal mark the texts are written in.
    mark: Option<DecimalMark>,
}

thread_local! {
    static ST: RefCell<St> = RefCell::new(St::default());
    /// Frames left in which the card scrolls to this section.
    static SEEK: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// The card shows this section for the next frames.
pub(super) fn seek() {
    SEEK.with(|s| s.set(12));
}

fn texts(v: &[MatValue]) -> [String; 3] {
    ROWS.map(|(k, ..)| num_text(v[k as usize].si.map(|x| k.shown(x))))
}

/// Every source of the given values once.
fn sources(v: &[MatValue]) -> String {
    let mut out: Vec<&str> = vec![];
    for s in v.iter().map(|v| v.source.as_str()).filter(|s| !s.is_empty()) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out.join("; ")
}

fn sync(st: &mut St, ed: &Editor, name: &str) {
    let now: Vec<MatValue> = ed.model.material_values(name).map(Vec::from).unwrap_or_default();
    let mark = Some(ui_decimal_mark());
    if st.name != name || st.seen != now || st.mark != mark {
        let text = if now.is_empty() { Default::default() } else { texts(&now) };
        *st = St { name: name.into(), text, source: sources(&now), seen: now, typed: false, error: None, mark };
    }
}

/// The source box counts for a new number only while the user's own typing is in it.
fn typed_source(st: &St) -> String {
    match !st.typed && st.source == sources(&st.seen) {
        true => String::new(),
        false => st.source.clone(),
    }
}

/// The user's click: what the agent entered becomes the user's, with the source shown beside it.
fn confirm_agent(ed: &mut Editor, st: &mut St) {
    let set: Vec<_> = (st.seen.iter().filter(|v| v.agent))
        .map(|v| MatSet { key: v.key, si: v.si, source: v.source.clone() })
        .collect();
    write(ed, st, set);
}

/// What the agent entered, each value with its source.
fn agent_list(v: &[MatValue]) -> Option<String> {
    let one = |v: &MatValue| {
        let label = ROWS.iter().find(|r| r.0 == v.key).map_or("view_gfx.mat.density", |r| r.1);
        let source = if v.source.is_empty() { t("materials.mat.source_none") } else { v.source.clone() };
        let number = num_text(v.si.map(|x| v.key.shown(x)));
        format!("{} {number} ({source})", t(label))
    };
    let list: Vec<String> = v.iter().filter(|v| v.agent).map(one).collect();
    (!list.is_empty()).then(|| list.join("; "))
}

fn write(ed: &mut Editor, st: &mut St, set: Vec<MatSet>) {
    let name = st.name.clone();
    st.error = if run(ed, move |m| m.set_material_values(&name, &set)) { None } else { ed.status.clone() };
}

/// The text of row `i` becomes the value; an unchanged text writes nothing.
fn commit(ed: &mut Editor, st: &mut St, i: usize) {
    let (key, label, _) = ROWS[i];
    if st.seen.is_empty() || st.text[i] == texts(&st.seen)[i] {
        return;
    }
    let Ok(v) = parse_num(&st.text[i]) else {
        st.error = Some(t("view_gfx.mat.bad_number"));
        return;
    };
    let si = v.map(|v| v * key.scale());
    if let Some(Err(ddc_model::Error::Field(e))) = si.map(|x| key.check(x)) {
        let shown = |v: String| ddc_model::num_text::parse_invariant(&v).map_or(v, |x| num_text(Some(x)));
        let args: Vec<_> = e.args().into_iter().map(|(k, v)| (k, shown(v))).collect();
        let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        st.error = Some(format!("{}: {}", t(label), crate::tr(e.key(), &args)));
        return;
    }
    let source = typed_source(st);
    write(ed, st, vec![MatSet { key, si, source }]);
}

/// The source text goes to every value that is given.
fn commit_source(ed: &mut Editor, st: &mut St) {
    if st.source == sources(&st.seen) {
        return;
    }
    let given = st.seen.iter().filter(|v| v.given);
    let set: Vec<_> = given.map(|v| MatSet { key: v.key, si: v.si, source: st.source.clone() }).collect();
    if !set.is_empty() {
        write(ed, st, set);
    }
}

/// Stored density that equals the program's own typical value and that nobody confirmed.
fn to_confirm(st: &St) -> Option<f64> {
    let v = st.seen.get(MatKey::Density as usize).filter(|v| !v.given)?;
    v.si.filter(|d| ddc_model::typical_density_class(&st.name, *d).is_some())
}

/// The values the frame calculation takes now, each marked as typical or the person's own.
fn used(ed: &Editor, material: &str) -> String {
    let Ok(Some([e, g, density])) = ed.model.frame_material(material) else {
        return t("materials.mat.calc_none");
    };
    let gpa = |v: f64| format!("{} {}", num_text(Some((v / 1e6).round() / 1e3)), t("materials.unit.gpa"));
    let typical = ed.model.frame_material_typical(material).unwrap_or([true; 3]);
    let values = ed.model.material_values(material).ok();
    let mark_of = |v: String, typical: bool, keys: &[MatKey]| {
        let from: Vec<&MatValue> = values.iter().flatten().filter(|v| keys.contains(&v.key)).collect();
        if from.iter().any(|v| v.agent) {
            return crate::tr("materials.mat.value_agent", &[("value", &v)]);
        }
        if from.iter().any(|v| v.catalogue) {
            return crate::tr("materials.mat.value_catalogue", &[("value", &v)]);
        }
        if typical {
            return crate::tr("materials.mat.value_typical", &[("value", &v)]);
        }
        // "own" is the person's word only; what merely stands in the project has no source
        if !from.iter().any(|v| v.given) {
            return crate::tr("materials.mat.value_unsourced", &[("value", &v)]);
        }
        let own = crate::tr("materials.mat.value_own", &[("value", &v)]);
        match from.iter().any(|v| v.given && v.source.is_empty()) {
            true => crate::tr("materials.mat.value_unsourced", &[("value", &own)]),
            false => own,
        }
    };
    let kg = match density > 0.0 {
        true => mark_of(
            format!("{} {}", num_text(Some(density)), t("view_gfx.unit.density")),
            typical[2],
            &[MatKey::Density],
        ),
        false => t("materials.mat.density_none"),
    };
    let (e, g) = (mark_of(gpa(e), typical[0], &[MatKey::E]), mark_of(gpa(g), typical[1], &[MatKey::E, MatKey::Poisson]));
    let line = crate::tr("materials.mat.calc_now", &[("e", &e), ("g", &g), ("density", &kg)]);
    match typical.contains(&true) {
        true => format!("{line} {}", t("materials.mat.typical_check")),
        false => line,
    }
}

/// The source over the whole width of the card; a longer one wraps, so all of it can be read.
fn source_field(ui: &mut egui::Ui, text: &mut String) -> egui::Response {
    let th = ddc_ui::theme::of(ui.ctx());
    let label = ui.weak(t("materials.mat.value_source"));
    let field = ddc_ui::widgets::text_area(text, &th)
        .id_salt("materials.mat.value_source")
        .desired_rows(1)
        .desired_width(f32::INFINITY)
        .return_key(None::<egui::KeyboardShortcut>);
    let r = ui.add(field).labelled_by(label.id);
    if r.changed() {
        *text = text.replace(['\r', '\n'], " ");
    }
    r
}

pub(super) fn section(ui: &mut egui::Ui, ed: &mut Editor, material: &str) {
    ST.with(|s| {
        let st = &mut *s.borrow_mut();
        sync(st, ed, material);
        ui_kit::section_title(ui, t("materials.mat.calc_title"));
        if SEEK.with(|s| s.replace(s.get().saturating_sub(1))) > 0 {
            ui.scroll_to_cursor_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
            ui.ctx().request_repaint();
        }
        ui.add(egui::Label::new(egui::RichText::new(t("materials.mat.calc_use")).weak()).wrap());
        if ddc_calc::part_stress::switched_on(std::env::var(ddc_calc::part_stress::SWITCH).ok().as_deref()) {
            ui.add(egui::Label::new(egui::RichText::new(t("materials.mat.calc_use_strength")).weak()).wrap());
        }
        ui.add(egui::Label::new(egui::RichText::new(used(ed, material)).weak()).wrap());
        let mut row = None;
        ui_kit::props(ui, "materials.mat.calc", |ui| {
            for (i, (_, key, unit)) in ROWS.into_iter().enumerate() {
                let (name, unit) = (t(key), if unit.is_empty() { String::new() } else { t(unit) });
                let r = ui_kit::kv_text(ui, &name, &mut st.text[i], &unit, &name, "", egui::Align::Max);
                if r.lost_focus() {
                    row = Some(i);
                }
            }
        });
        let r = source_field(ui, &mut st.source);
        st.typed |= r.changed();
        let source = r.lost_focus() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
        if let Some(i) = row {
            commit(ed, st, i);
        }
        if source {
            commit_source(ed, st);
        }
        if let Some(e) = &st.error {
            ui_kit::error_note(ui, e);
        }
        if let Some(list) = agent_list(&st.seen) {
            ui_kit::warn_note(ui, crate::tr("materials.mat.agent_note", &[("list", &list)]));
            if ui_kit::secondary_button(ui, t("materials.mat.confirm_agent")).clicked() {
                confirm_agent(ed, st);
            }
        }
        if let Some(d) = to_confirm(st).filter(|_| !st.seen.iter().any(|v| v.agent && v.key == MatKey::Density)) {
            let (value, unit) = (num_text(Some(d)), t("view_gfx.unit.density"));
            ui_kit::warn_note(ui, crate::tr("materials.mat.density_typical", &[("value", &value), ("unit", &unit)]));
            if ui_kit::secondary_button(ui, t("materials.mat.confirm")).clicked() {
                let set = MatSet { key: MatKey::Density, si: Some(d), source: typed_source(st) };
                write(ed, st, vec![set]);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(name: &str) -> (Editor, St) {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.model.add_material(&ddc_model::material_defaults(name)).unwrap();
        let mut st = St::default();
        sync(&mut st, &ed, name);
        (ed, st)
    }

    #[test]
    fn a_typed_value_is_stored_as_given_and_undone_in_one_step() {
        let (mut ed, mut st) = opened("Zz Steel");
        assert_eq!(st.text, ["", "", ""], "nothing is filled in");
        st.source = "certificate 7".into();
        st.text[2] = "235".into();
        commit(&mut ed, &mut st, 2);
        assert_eq!(st.error, None);
        sync(&mut st, &ed, "Zz Steel");
        let v = &st.seen[MatKey::Yield as usize];
        assert_eq!((v.si, v.given, v.source.as_str()), (Some(235e6), true, "certificate 7"));
        st.source = "certificate 8".into();
        commit_source(&mut ed, &mut st);
        sync(&mut st, &ed, "Zz Steel");
        assert_eq!(st.source, "certificate 8");
        ed.undo();
        sync(&mut st, &ed, "Zz Steel");
        assert_eq!((st.text[2].as_str(), st.source.as_str()), ("235", "certificate 7"));
        ed.undo();
        sync(&mut st, &ed, "Zz Steel");
        assert_eq!(st.text, ["", "", ""]);
    }

    #[test]
    fn numbers_are_shown_and_read_with_the_decimal_mark_of_the_language() {
        crate::units::set_ui_decimal_mark(DecimalMark::Comma);
        let (mut ed, mut st) = opened("Timber Zz");
        assert!(used(&ed, "Timber Zz").contains("0,688 "), "{}", used(&ed, "Timber Zz"));
        st.text[1] = "0,35".into();
        commit(&mut ed, &mut st, 1);
        assert_eq!(st.error, None);
        sync(&mut st, &ed, "Timber Zz");
        assert_eq!((st.seen[1].si, st.text[1].as_str()), (Some(0.35), "0,35"));
        let rev = ed.revision;
        commit(&mut ed, &mut st, 1);
        assert_eq!(ed.revision, rev, "leaving the field writes nothing");
        st.text[1] = "0,75".into();
        commit(&mut ed, &mut st, 1);
        assert!(st.error.take().is_some_and(|e| e.contains("0,75") && !e.contains("0.")));
        crate::units::set_ui_decimal_mark(DecimalMark::Point);
        sync(&mut st, &ed, "Timber Zz");
        assert_eq!(st.text[1], "0.35", "the text follows a change of language");
    }

    #[test]
    fn a_long_source_is_shown_whole() {
        let ctx = ddc_ui::theme::headless_ctx();
        ctx.set_fonts(ddc_ui::theme::font_definitions());
        // a panel takes its whole window: the window is as wide as the card
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 900.0));
        let height = |text: &str| {
            let (mut text, mut h) = (text.to_string(), 0.0);
            for _ in 0..2 {
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let _ = ctx.run(input, |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        let r = source_field(ui, &mut text);
                        assert!(screen.contains_rect(r.rect), "{:?}", r.rect);
                        h = r.rect.height();
                    });
                });
            }
            h
        };
        let long = "Certificate 7 of the supplier, page 12, table of the mean values, ".repeat(4);
        assert!(height(&long) > 2.5 * height("Certificate 7"), "it wraps over several lines");
    }

    #[test]
    fn a_source_never_moves_to_another_number() {
        let (mut ed, mut st) = opened("Steel plate Zz");
        let yields = MatKey::Yield as usize;
        st.source = "certificate 12".into();
        st.text[2] = "235".into();
        commit(&mut ed, &mut st, 2);
        sync(&mut st, &ed, "Steel plate Zz");
        st.text[2] = "355".into();
        commit(&mut ed, &mut st, 2);
        sync(&mut st, &ed, "Steel plate Zz");
        assert_eq!(st.seen[yields].source, "", "the certificate was for 235");
        st.text[0] = "210".into();
        st.source = "certificate 13".into();
        commit(&mut ed, &mut st, 0);
        sync(&mut st, &ed, "Steel plate Zz");
        assert_eq!(st.seen[MatKey::E as usize].source, "certificate 13", "typed with the number");
        let d = to_confirm(&st).expect("the program filled it in");
        let set = MatSet { key: MatKey::Density, si: Some(d), source: typed_source(&st) };
        write(&mut ed, &mut st, vec![set]);
        sync(&mut st, &ed, "Steel plate Zz");
        let v = &st.seen[MatKey::Density as usize];
        assert_eq!((v.given, v.source.as_str()), (true, ""));
    }

    #[test]
    fn a_figure_nobody_gave_is_never_called_the_persons_own() {
        let (mut ed, _) = opened("Steel Zz");
        let spec = ddc_model::MaterialSpec { density: Some(1234.0), ..ddc_model::material_defaults("Steel Zz") };
        ed.model.set_material("Steel Zz", &spec).unwrap();
        let line = used(&ed, "Steel Zz");
        let kg = format!("1234 {}", t("view_gfx.unit.density"));
        assert!(!line.contains(&crate::tr("materials.mat.value_own", &[("value", &kg)])), "{line}");
        assert!(line.contains(&crate::tr("materials.mat.value_unsourced", &[("value", &kg)])), "{line}");
    }

    #[test]
    fn what_the_agent_entered_is_the_users_only_after_the_click() {
        let (mut ed, mut st) = opened("Zz Steel");
        let set = MatSet { key: MatKey::E, si: Some(200e9), source: "sheet 2".into() };
        ed.model.set_material_values_by_agent("Zz Steel", &[set]).unwrap();
        sync(&mut st, &ed, "Zz Steel");
        assert!(!st.seen[0].given && agent_list(&st.seen).is_some_and(|l| l.contains("sheet 2")));
        let value = format!("200 {}", t("materials.unit.gpa"));
        let marked = crate::tr("materials.mat.value_agent", &[("value", &value)]);
        assert!(used(&ed, "Zz Steel").contains(&marked), "{}", used(&ed, "Zz Steel"));
        confirm_agent(&mut ed, &mut st);
        sync(&mut st, &ed, "Zz Steel");
        assert!(st.seen[0].given && !st.seen[0].agent && st.seen[0].source == "sheet 2");
        assert_eq!(agent_list(&st.seen), None);
    }

    #[test]
    fn a_value_in_the_wrong_unit_stays_in_the_field_with_its_reason() {
        let (mut ed, mut st) = opened("Zz Steel");
        let rev = ed.revision;
        for (i, text) in [(0, "210000"), (1, "0.7"), (2, "abc")] {
            st.text[i] = text.into();
            commit(&mut ed, &mut st, i);
            assert!(st.error.take().is_some(), "{text}");
            sync(&mut st, &ed, "Zz Steel");
            assert_eq!(st.text[i], text);
        }
        assert_eq!(ed.revision, rev, "nothing is written");
    }

    #[test]
    fn the_card_names_the_values_the_frame_takes() {
        let (mut ed, mut st) = opened("Timber Zz");
        let line = used(&ed, "Timber Zz");
        assert!(line.contains("11 ") && line.contains("0.688 "), "{line}");
        let own = |v: &str| crate::tr("materials.mat.value_own", &[("value", v)]);
        let e = |v: &str| own(&format!("{v} {}", t("materials.unit.gpa")));
        assert!(!line.contains(&e("11")) && line.ends_with(&t("materials.mat.typical_check")), "{line}");
        st.text[0] = "22".into();
        commit(&mut ed, &mut st, 0);
        let line = used(&ed, "Timber Zz");
        assert!(line.contains(&e("22")) && line.contains("1.375 ") && !line.contains(&e("1.375")), "{line}");
        let spec = ddc_model::MaterialSpec { density: None, ..ddc_model::material_defaults("Steel Zz") };
        ed.model.add_material(&spec).unwrap();
        let line = used(&ed, "Steel Zz");
        assert!(line.contains(&t("materials.mat.density_none")) && !line.contains("0 kg"), "{line}");
        assert_eq!(used(&ed, "Zz stuff"), t("materials.mat.calc_none"));
    }

    #[test]
    fn the_typical_density_asks_until_it_is_confirmed() {
        let (mut ed, mut st) = opened("Steel plate Zz");
        let d = to_confirm(&st).expect("the program filled it in");
        write(&mut ed, &mut st, vec![MatSet { key: MatKey::Density, si: Some(d), source: String::new() }]);
        sync(&mut st, &ed, "Steel plate Zz");
        assert_eq!(to_confirm(&st), None);
        assert_eq!(ed.model.material("Steel plate Zz").unwrap().spec.density, Some(d));
    }
}
