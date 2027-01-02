// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Grid set" dialog: two families of grid lines from a count, spacing and first label, an angle
//! and an origin. One Create is one undo step; a label that already exists refuses it.

use crate::editor::{Editor, OpFn};
use crate::grid_set::{lines, Family, GridSet, Line};
use crate::ui_kit as kit;
use ddc_model::GridSpec;
use ddc_ui::theme::space;
use ddc_ui::widgets::TextField;
use std::cell::RefCell;
use std::sync::Arc;

/// The spacing a new window starts with: a bare number is millimetres in metric projects.
const METRIC_STEP: &str = "6000";
const IMPERIAL_STEP: &str = "20'";

pub struct State {
    pub open: bool,
    pub x_count: String,
    pub x_step: String,
    pub x_start: String,
    pub y_count: String,
    pub y_step: String,
    pub y_start: String,
    pub angle: String,
    pub ox: String,
    pub oy: String,
    pub error: Option<String>,
    /// The fields as they started, or as last created or cancelled: nothing to ask about.
    settled: [String; 9],
}

impl State {
    fn texts(&self) -> [String; 9] {
        [
            &self.x_count, &self.x_step, &self.x_start, &self.y_count, &self.y_step, &self.y_start,
            &self.angle, &self.ox, &self.oy,
        ]
        .map(|t| t.trim().to_string())
    }

    /// An untouched spacing follows the units of the project.
    fn fit_units(&mut self, u: crate::units::Units) {
        let (from, to) = match u {
            crate::units::Units::Metric => (IMPERIAL_STEP, METRIC_STEP),
            crate::units::Units::Imperial => (METRIC_STEP, IMPERIAL_STEP),
        };
        for (text, k) in [(&mut self.x_step, 1), (&mut self.y_step, 4)] {
            if *text == from && self.settled[k] == from {
                *text = to.into();
                self.settled[k] = to.into();
            }
        }
    }
}

impl Default for State {
    fn default() -> Self {
        let s = |t: &str| t.to_string();
        State {
            open: false,
            x_count: s("4"),
            x_step: s(METRIC_STEP),
            x_start: s("1"),
            y_count: s("3"),
            y_step: s(METRIC_STEP),
            y_start: s("A"),
            angle: s("0"),
            ox: s("0"),
            oy: s("0"),
            error: None,
            settled: ["4", METRIC_STEP, "1", "3", METRIC_STEP, "A", "0", "0", "0"].map(s),
        }
    }
}

thread_local! {
    static WIN: RefCell<State> = RefCell::new(State::default());
}

pub fn register(app: &mut crate::shell::EditorApp) {
    app.register_command("arch.grid_set", |_| open());
}

/// Opens the window; it draws from the next frame on.
pub fn open() {
    WIN.with(|w| w.borrow_mut().open = true);
}

/// 1 while the fields hold values that no grid was made from.
pub(crate) fn draft_count() -> usize {
    WIN.with(|w| {
        let w = w.borrow();
        usize::from(w.texts() != w.settled)
    })
}

pub(crate) fn discard_drafts() {
    WIN.with(|w| {
        let open = w.borrow().open;
        *w.borrow_mut() = State { open, ..State::default() };
    });
}

/// Creates the typed grid; false when it is refused: the window opens and says why.
pub(crate) fn save_drafts(ed: &mut Editor) -> bool {
    if draft_count() == 0 {
        return true;
    }
    let mut st = WIN.with(|w| std::mem::take(&mut *w.borrow_mut()));
    st.fit_units(ed.tool.units);
    let ok = match lines_of(&st, ed.tool.units) {
        Ok(ls) if ls.is_empty() => true,
        Ok(ls) => {
            st.error = create(ed, &ls).err();
            st.error.is_none()
        }
        // the window names the wrong field by itself
        Err(_) => false,
    };
    if ok {
        (st.open, st.settled) = (false, st.texts());
    } else {
        st.open = true;
    }
    WIN.with(|w| *w.borrow_mut() = st);
    ok
}

#[cfg(test)]
pub(crate) fn seed_draft_for_test() {
    WIN.with(|w| w.borrow_mut().x_count = "9".into());
}

fn number(s: &str) -> Option<f64> {
    crate::units::parse_locale_number(s.trim(), crate::units::ui_decimal_mark())
        .ok()
        .filter(|x| x.is_finite())
}

fn family(count: &str, step: &str, start: &str, u: crate::units::Units) -> Result<Family, String> {
    let n = count.trim().parse::<usize>().map_err(|_| "count".to_string())?;
    if n == 0 {
        return Ok(Family::new(0, 1.0, start.trim()));
    }
    let (gaps, row) = spacing_row(step, u).ok_or_else(|| "spacing".to_string())?;
    let mut f = Family::new(if row { gaps.len() + 1 } else { n }, gaps[0], start.trim());
    f.spacing = gaps;
    Ok(f)
}

/// The gaps typed in a spacing field: one length, or a row such as `3x6000 4500` or
/// `3x20'; 12' 6"`. True for a row, which then decides the number of lines.
fn spacing_row(text: &str, u: crate::units::Units) -> Option<(Vec<f64>, bool)> {
    // a space groups thousands only in a length a grid can have: "600 750" is two gaps
    let whole = |t: &str| {
        crate::units::parse_edit_length(t, u).filter(|g| {
            u == crate::units::Units::Imperial || *g <= 100.0 || !t.trim().contains(char::is_whitespace)
        })
    };
    if let Some(gap) = whole(text) {
        return Some((vec![gap], false));
    }
    let gap = |t: &str| whole(t).filter(|g| *g >= crate::units::MIN_BARE - 1e-9);
    // the multiplication sign and the Cyrillic letter read like x, with or without spaces
    let mut t = text.replace(['X', '\u{d7}', '\u{445}', '\u{425}'], "x");
    while t.contains(" x") || t.contains("x ") {
        t = t.replace(" x", "x").replace("x ", "x");
    }
    let mut out = vec![];
    let mut put = |times: &str, len: f64| {
        let times = times.parse::<usize>().ok().filter(|n| (1..=crate::grid_set::MAX_FAMILY).contains(n))?;
        out.extend(std::iter::repeat_n(len, times));
        (out.len() <= crate::grid_set::MAX_FAMILY).then_some(())
    };
    for item in t.split(';').map(str::trim).filter(|i| !i.is_empty()) {
        if let Some(len) = gap(item) {
            put("1", len)?;
            continue;
        }
        // one count and one length: "3x12' 6\"" or "3x6 500"
        if let Some((n, rest)) = item.split_once('x') {
            if let Some(len) = gap(rest) {
                put(n, len)?;
                continue;
            }
        }
        // feet stay with the inches that follow them
        let mut words: Vec<String> = vec![];
        for word in item.split_whitespace() {
            match words.last_mut() {
                Some(w) if w.contains('\'') && !w.contains('"') && !word.contains(['x', '\'']) => {
                    w.push(' ');
                    w.push_str(word);
                }
                _ => words.push(word.to_string()),
            }
        }
        for word in &words {
            let (n, len) = word.split_once('x').unwrap_or(("1", word));
            put(n, gap(len)?)?;
        }
    }
    (!out.is_empty()).then_some((out, true))
}

/// The lines the fields describe; `Err` is the key of the field that is wrong or the
/// generator's own text.
pub fn lines_of(st: &State, u: crate::units::Units) -> Result<Vec<Line>, String> {
    let set = GridSet {
        origin: (
            crate::units::parse_typed_signed(&st.ox, u, crate::units::ui_decimal_mark()).map_err(|_| "origin")?,
            crate::units::parse_typed_signed(&st.oy, u, crate::units::ui_decimal_mark()).map_err(|_| "origin")?,
        ),
        angle: number(&st.angle).ok_or("angle")?,
        overhang: 1.5,
        x: family(&st.x_count, &st.x_step, &st.x_start, u)?,
        y: family(&st.y_count, &st.y_step, &st.y_start, u)?,
    };
    lines(&set)
}

/// Adds every line as one undo step; a name already in the model refuses all of them.
pub fn create(ed: &mut Editor, ls: &[Line]) -> Result<(), String> {
    let taken: Vec<String> = ed
        .model
        .grids()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|g| g.name)
        .collect();
    if let Some(l) = ls.iter().find(|l| taken.contains(&l.name)) {
        return Err(format!("clash:{}", l.name));
    }
    let specs: Vec<GridSpec> = ls.iter().map(|l| GridSpec::line(&l.name, l.a, l.b)).collect();
    ed.run_op(OpFn(Arc::new(move |m| {
        for s in &specs {
            m.add_grid(s)?;
        }
        Ok(())
    })))
    .map_err(|e| e.to_string())
}

fn problem(key: &str, ru: bool) -> String {
    match key.split_once(':') {
        Some(("clash", name)) => crate::tr_lang(ru, "gridset.err.clash", &[("name", name)]),
        None if ["count", "spacing", "angle", "origin"].contains(&key) => {
            crate::tr_lang(ru, &format!("gridset.err.{key}"), &[])
        }
        _ => crate::tr_lang(ru, "gridset.err.other", &[("text", key)]),
    }
}

fn field(ui: &mut egui::Ui, th: &ddc_ui::Theme, id: &str, buf: &mut String, ru: bool) {
    let lbl = crate::tr_str(ru, "gridset.field");
    TextField::new(buf)
        .labelled_by(egui::Id::new(("gridset.lbl", id)), lbl)
        .id_salt(id)
        .show(ui, th);
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(text).wrap());
}

/// Dialog body (apart from the frame, so layout probes can run it). `true`: close the dialog.
pub fn body(ui: &mut egui::Ui, st: &mut State, ed: &mut Editor, ru: bool) -> bool {
    let th = ddc_ui::theme::of(ui.ctx());
    let tr = |k: &'static str| crate::tr_str(ru, k);
    let u = ed.tool.units;
    for id in ["x", "y"] {
        kit::section_title(ui, tr(if id == "x" { "gridset.x" } else { "gridset.y" }));
        let (count, step, start) = if id == "x" {
            (&mut st.x_count, &mut st.x_step, &mut st.x_start)
        } else {
            (&mut st.y_count, &mut st.y_step, &mut st.y_start)
        };
        if let Some((gaps, true)) = spacing_row(step, u) {
            *count = (gaps.len() + 1).to_string();
        }
        kit::labeled_row(ui, tr("gridset.count"), |ui| field(ui, &th, &format!("{id}c"), count, ru));
        kit::labeled_row(ui, tr("gridset.spacing"), |ui| field(ui, &th, &format!("{id}s"), step, ru));
        kit::labeled_row(ui, tr("gridset.start"), |ui| field(ui, &th, &format!("{id}l"), start, ru));
        ui.add_space(space::XS);
    }
    kit::section_title(ui, tr("gridset.frame"));
    kit::labeled_row(ui, tr("gridset.angle"), |ui| field(ui, &th, "ang", &mut st.angle, ru));
    kit::labeled_row(ui, tr("gridset.origin_x"), |ui| field(ui, &th, "ox", &mut st.ox, ru));
    kit::labeled_row(ui, tr("gridset.origin_y"), |ui| field(ui, &th, "oy", &mut st.oy, ru));
    let preview = lines_of(st, u);
    match &preview {
        Ok(ls) => note(ui, &crate::tr_lang(ru, "gridset.total", &[("n", &ls.len().to_string())])),
        Err(e) => note(ui, &problem(e, ru)),
    }
    if let Some(e) = &st.error {
        note(ui, &problem(e, ru));
    }
    let (mut go, mut cancel) = (false, false);
    let blocked = match &preview {
        Ok(ls) if !ls.is_empty() => None,
        _ => Some(tr("gridset.nothing")),
    };
    kit::dialog_footer(ui, |ui| {
        go = kit::primary_action(ui, tr("gridset.create"), blocked);
        cancel = kit::cancel_button(ui, crate::tr_lang(ru, "dlg.cancel", &[])).clicked();
    });
    if go {
        if let Ok(ls) = preview {
            match create(ed, &ls) {
                Ok(()) => {
                    st.error = None;
                    return true;
                }
                Err(e) => st.error = Some(e),
            }
        }
    }
    cancel
}

pub fn is_open() -> bool {
    WIN.with(|w| w.borrow().open)
}

/// Called every frame.
pub fn window(ctx: &egui::Context, ed: &mut Editor, ru: bool) {
    let mut st = WIN.with(|w| std::mem::take(&mut *w.borrow_mut()));
    if !st.open {
        WIN.with(|w| *w.borrow_mut() = st);
        return;
    }
    st.fit_units(ed.tool.units);
    let (mut open, mut done) = (true, false);
    kit::Dialog::new("grid_set", crate::tr_str(ru, "gridset.title"), kit::DialogSize::Tool)
        .open(&mut open)
        .scroll_body()
        .show(ctx, |ui| done = body(ui, &mut st, ed, ru));
    st.open = open && !done;
    if done {
        st.error = None;
        st.settled = st.texts();
    }
    WIN.with(|w| *w.borrow_mut() = st);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Units;

    #[test]
    fn typed_grid_values_are_there_when_the_window_opens_again() {
        use crate::layout_contract::{driven_ctx, pass_on};
        let mut ed = Editor::new_in_memory().unwrap();
        open();
        WIN.with(|w| w.borrow_mut().x_count = "9".into());
        let (ctx, mut th) = driven_ctx();
        let id = egui::Id::new(("ddc.dialog", "grid_set"));
        let mut draw = |c: &egui::Context| window(c, &mut ed, false);
        for _ in 0..3 {
            pass_on(&ctx, &mut th, id, (853.0, 480.0), vec![], &mut draw);
        }
        let esc = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        pass_on(&ctx, &mut th, id, (853.0, 480.0), vec![esc], &mut draw);
        assert!(WIN.with(|w| !w.borrow().open), "Esc closes the window");
        open();
        pass_on(&ctx, &mut th, id, (853.0, 480.0), vec![], &mut draw);
        assert_eq!(WIN.with(|w| w.borrow().x_count.clone()), "9");
        WIN.with(|w| *w.borrow_mut() = State::default());
    }

    #[test]
    fn a_typed_grid_is_asked_about_and_created_on_exit() {
        let mut ed = Editor::new_in_memory().unwrap();
        discard_drafts();
        assert_eq!(draft_count(), 0, "the values it starts with are no edit");
        WIN.with(|w| w.borrow_mut().x_count = "many".into());
        assert_eq!(draft_count(), 1);
        assert!(!save_drafts(&mut ed), "no number");
        assert!(is_open() && draft_count() == 1, "the window shows what is wrong");
        WIN.with(|w| w.borrow_mut().x_count = "5".into());
        let before = ed.model.grids().unwrap().len();
        assert!(save_drafts(&mut ed));
        assert_eq!(ed.model.grids().unwrap().len(), before + 8);
        assert_eq!(draft_count(), 0);
        // the same names again are refused by the model
        WIN.with(|w| w.borrow_mut().x_step = "7".into());
        assert!(!save_drafts(&mut ed));
        assert!(WIN.with(|w| w.borrow().error.is_some()));
        discard_drafts();
        assert_eq!(draft_count(), 0);
        WIN.with(|w| *w.borrow_mut() = State::default());
    }

    #[test]
    fn defaults_make_seven_lines_and_one_undo_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let ls = lines_of(&State::default(), Units::Metric).unwrap();
        assert_eq!(ls.len(), 7);
        let before = ed.model.grids().unwrap().len();
        create(&mut ed, &ls).unwrap();
        assert_eq!(ed.model.grids().unwrap().len(), before + 7);
        ed.undo();
        assert_eq!(ed.model.grids().unwrap().len(), before);
    }

    #[test]
    fn a_taken_label_refuses_everything() {
        let mut ed = Editor::new_in_memory().unwrap();
        let ls = lines_of(&State::default(), Units::Metric).unwrap();
        create(&mut ed, &ls).unwrap();
        let n = ed.model.grids().unwrap().len();
        let e = create(&mut ed, &ls).unwrap_err();
        assert!(e.starts_with("clash:"), "{e}");
        assert_eq!(ed.model.grids().unwrap().len(), n);
    }

    #[test]
    fn a_new_window_spaces_lines_in_project_units() {
        use crate::layout_contract::{driven_ctx, pass_on};
        for (u, want) in [(Units::Imperial, 20.0 * crate::units::FOOT), (Units::Metric, 6.0)] {
            WIN.with(|w| *w.borrow_mut() = State::default());
            let mut ed = Editor::new_in_memory().unwrap();
            ed.tool.units = u;
            open();
            let (ctx, mut th) = driven_ctx();
            let id = egui::Id::new(("ddc.dialog", "grid_set"));
            let mut draw = |c: &egui::Context| window(c, &mut ed, false);
            pass_on(&ctx, &mut th, id, (853.0, 480.0), vec![], &mut draw);
            let ls = WIN.with(|w| lines_of(&w.borrow(), u)).unwrap();
            assert!((ls[1].a.0 - ls[0].a.0 - want).abs() < 1e-9, "{u:?}: {}", ls[1].a.0 - ls[0].a.0);
            assert_eq!(draft_count(), 0, "the units alone are no edit");
        }
        WIN.with(|w| *w.borrow_mut() = State::default());
    }

    #[test]
    fn a_row_of_spacings_gives_its_own_lines() {
        let mut st = State::default();
        st.x_step = "2 x 6000 4500".into();
        st.y_count = "0".into();
        let ls = lines_of(&st, Units::Metric).unwrap();
        let at: Vec<f64> = ls.iter().map(|l| l.a.0).collect();
        assert_eq!(at, [0.0, 6.0, 12.0, 16.5]);
        let f = crate::units::FOOT;
        let (gaps, row) = spacing_row("2x20'; 12' 6\"", Units::Imperial).unwrap();
        assert!(row && gaps.len() == 3, "{gaps:?}");
        assert!((gaps[1] - 20.0 * f).abs() < 1e-9 && (gaps[2] - 12.5 * f).abs() < 1e-9, "{gaps:?}");
        for bad in ["0x6000", "3x", "x6000", "1000000x1", "6000 up"] {
            assert!(spacing_row(bad, Units::Metric).is_none(), "{bad}");
        }
        assert_eq!(spacing_row("6000", Units::Metric), Some((vec![6.0], false)));
    }

    #[test]
    fn feet_with_inches_and_grouped_thousands_stay_one_gap_in_a_row() {
        let f = crate::units::FOOT;
        for text in ["3x12' 6\"", "2x12' 6\" 12' 6\""] {
            let (gaps, _) = spacing_row(text, Units::Imperial).unwrap();
            assert!(gaps.len() == 3 && gaps.iter().all(|g| (g - 12.5 * f).abs() < 1e-9), "{text}: {gaps:?}");
        }
        assert_eq!(spacing_row("3x6 500", Units::Metric), Some((vec![6.5; 3], true)));
        assert_eq!(spacing_row("600 750", Units::Metric), Some((vec![0.6, 0.75], true)));
        for bad in ["3x6 500 4500", "2x6 4500", "6000; 5"] {
            assert!(spacing_row(bad, Units::Metric).is_none(), "{bad}");
        }
    }

    #[test]
    fn bad_fields_name_themselves() {
        let mut st = State::default();
        st.x_count = "many".into();
        assert_eq!(lines_of(&st, Units::Metric).unwrap_err(), "count");
        let mut st = State::default();
        st.angle = "up".into();
        assert_eq!(lines_of(&st, Units::Metric).unwrap_err(), "angle");
        let mut st = State::default();
        st.y_step = "-".into();
        assert_eq!(lines_of(&st, Units::Metric).unwrap_err(), "spacing");
    }
}
