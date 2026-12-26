// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Open questions of a reply: a fenced `choices` block becomes a card of tappable answers. The
//! assistant writes the questions from the person's own description; nothing here knows a project
//! type. Lines read `? question` and `- answer | consequence`. Typing stays free all the time.

use crate::off_why::Why as _;
use super::kit::{self, space, Button};
use super::{Action, Cx, Entry, PanelUi};
use ddc_ui::theme::Role;
use ddc_ui::widgets;
use egui::{self, RichText, TextEdit, Ui};

const FENCE: &str = "```choices";
const MAX_ASKS: usize = ddc_ai::limits::ASK_COUNT.us();
const MAX_OPTIONS: usize = ddc_ai::limits::ASK_OPTIONS.us();

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Ask {
    pub question: String,
    /// The answer as it is sent, and what it means for the result.
    pub options: Vec<(String, String)>,
}

/// What the person picked or typed so far, for the reply `text` it belongs to.
#[derive(Default)]
pub struct AskState {
    text: String,
    pub(super) answers: Vec<String>,
    own: Vec<String>,
    /// The question in view.
    at: usize,
}

/// The reply without its block, and the questions of the block. A block still being written has
/// no questions yet: its lines stay out of sight until the reply ends.
pub fn parse(text: &str) -> (String, Vec<Ask>) {
    let mut asks: Vec<Ask> = vec![];
    let mut prose: Vec<&str> = vec![];
    let mut inside = false;
    for line in text.lines() {
        let l = line.trim();
        if !inside && l == FENCE {
            inside = true;
        } else if inside && l == "```" {
            inside = false;
        } else if !inside {
            prose.push(line);
        } else if let Some(q) = l.strip_prefix('?') {
            asks.push(Ask { question: q.trim().to_string(), options: vec![] });
        } else if let Some(o) = l.strip_prefix('-') {
            let (a, note) = o.split_once('|').unwrap_or((o, ""));
            if let Some(ask) = asks.last_mut().filter(|k| k.options.len() < MAX_OPTIONS) {
                if !a.trim().is_empty() {
                    ask.options.push((a.trim().to_string(), note.trim().to_string()));
                }
            }
        }
    }
    asks.retain(|a| !a.question.is_empty());
    asks.truncate(MAX_ASKS);
    (prose.join("\n").trim_end().to_string(), if inside { vec![] } else { asks })
}

/// The reply as the conversation shows it: an answered question stays readable as a plain line.
pub fn shown(text: &str, open: bool) -> String {
    if !text.contains(FENCE) {
        return text.to_string();
    }
    let (mut out, asks) = parse(text);
    if !open {
        for a in &asks {
            out.push_str(&format!("\n\n**{}**", a.question));
        }
    }
    out
}

impl AskState {
    fn fresh(text: &str, asks: &[Ask]) -> AskState {
        AskState {
            text: text.to_string(),
            answers: vec![String::new(); asks.len()],
            own: vec![String::new(); asks.len()],
            at: 0,
        }
    }

    /// What Send sends: a question the person left alone takes its recommended (first) answer.
    fn with_defaults(&self, asks: &[Ask]) -> AskState {
        let answers = asks.iter().enumerate().map(|(i, a)| {
            let mine = self.answers.get(i).cloned().unwrap_or_default();
            let own = self.own.get(i).is_some_and(|o| !o.trim().is_empty());
            match a.options.first() {
                Some(best) if mine.is_empty() && !own => best.0.clone(),
                _ => mine,
            }
        });
        AskState { text: self.text.clone(), answers: answers.collect(), own: self.own.clone(), at: self.at }
    }
}

/// What Send sends for `text` when the person keeps the recommended answers.
pub fn default_reply(text: &str, go: &str) -> String {
    let (_, asks) = parse(text);
    with_go(message(&asks, &AskState::fresh(text, &asks).with_defaults(&asks)), go)
}

/// The answers and the request to plan with them now: no second round of questions.
fn with_go(answers: String, go: &str) -> String {
    if answers.is_empty() {
        answers
    } else {
        format!("{answers}\n{go}")
    }
}

/// The questions waiting under the last reply.
pub fn waiting(log: &[Entry]) -> Vec<Ask> {
    match log.last() {
        Some(Entry::Assistant(t)) if t.contains(FENCE) => parse(t).1,
        _ => vec![],
    }
}

/// The message the answers make: one line a question, the unanswered ones left out. A picked
/// answer carries its meaning: the reply may reach a chat that never saw the question.
fn message(asks: &[Ask], st: &AskState) -> String {
    let mut out = vec![];
    for (i, a) in asks.iter().enumerate() {
        let own = st.own[i].trim();
        let answer = if own.is_empty() { st.answers[i].as_str() } else { own };
        let meaning = a.options.iter().find(|o| own.is_empty() && o.0 == answer).map_or("", |o| o.1.as_str());
        if !answer.is_empty() && !meaning.is_empty() {
            out.push(format!("{} {answer}: {meaning}", a.question));
        } else if !answer.is_empty() {
            out.push(format!("{} {answer}", a.question));
        }
    }
    out.join("\n")
}

/// Wrapped text in reading order, also for right-to-left scripts.
pub(super) fn words(ui: &mut Ui, text: &str, font: egui::FontId, color: egui::Color32) {
    let rtl = ddc_ui::i18n::rtl();
    let w = ui.available_width();
    ui.with_layout(egui::Layout::top_down(ddc_ui::i18n::text_align()), |ui| {
        let shaped = ddc_ui::rtl::contains_rtl(text).then(|| {
            ddc_ui::rtl::display_wrapped(text, rtl, w, |t| {
                ui.fonts(|f| f.layout_no_wrap(t.to_owned(), font.clone(), color).size().x)
            })
        });
        let label = egui::Label::new(
            RichText::new(shaped.as_deref().unwrap_or(text)).font(font.clone()).color(color),
        )
        .selectable(false);
        ui.add(if shaped.is_some() { label.extend() } else { label.wrap() });
    });
}

/// The card under the last reply: one question at a time. One question alone is answered by one
/// tap; of several, each answer is picked and the button under the card goes on.
pub(super) fn card(ui: &mut Ui, st: &mut PanelUi, cx: &Cx<'_>, mode: ddc_ai::Mode, acts: &mut Vec<Action>) {
    let asks = waiting(&st.log);
    let Some(Entry::Assistant(text)) = st.log.last().filter(|_| !asks.is_empty()) else {
        return;
    };
    if st.asks.text != *text {
        st.asks = AskState::fresh(text, &asks);
    }
    let (th, cat) = (cx.th, cx.cat);
    let go = cat.t("ai.ask.go_msg");
    let mut send = None;
    let i = st.asks.at.min(asks.len() - 1);
    let a = &asks[i];
    ui.add_space(space::XS);
    if asks.len() > 1 {
        kit::caption(ui, th, &cat.tf(
            "drawing_kit.n_of_m",
            &[("n", &(i + 1).to_string()), ("m", &asks.len().to_string())],
        ));
    }
    words(ui, &a.question, th.font(Role::BodyStrong), th.c("text.primary"));
    ui.add_space(space::XS);
    let digit = if st.card.in_card { typed_digit(ui, st.card.tool_types) } else { None };
    let mut ids = Vec::with_capacity(a.options.len());
    for (k, (label, note)) in a.options.iter().enumerate() {
        let own_empty = st.asks.own[i].trim().is_empty();
        let picked = st.asks.answers[i] == *label;
        // nothing picked yet: the recommended answer is the one Send takes, so it shows marked
        let on = own_empty && (picked || (k == 0 && st.asks.answers[i].is_empty()));
        let best = k == 0 && a.options.len() > 1;
        let cap = st.card.in_card.then_some(k).filter(|k| *k < 9);
        let by_key = digit == Some(k);
        let (clicked, oid) = option_row(ui, cx, (i, k), on, label, note, best, cap);
        ids.push(oid);
        if clicked || by_key {
            st.asks.own[i].clear();
            // one question alone: a tap answers it, also on the answer already marked
            if asks.len() == 1 {
                st.asks.answers[i] = label.clone();
                send = Some(with_go(message(&asks, &st.asks), &go));
            } else {
                st.asks.answers[i] = if picked { String::new() } else { label.clone() };
            }
        }
        ui.add_space(space::XS);
    }
    if st.card.in_card && !ui.ctx().wants_keyboard_input() {
        // arrows walk the answers, Enter on the focused one picks it
        if let Some(at) = ids.iter().position(|id| ui.memory(|m| m.has_focus(*id))) {
            for (key, down) in [(egui::Key::ArrowDown, true), (egui::Key::ArrowUp, false)] {
                if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                    ui.memory_mut(|m| m.request_focus(ids[super::card::next_option(ids.len(), at, down)]));
                }
            }
        }
    }
    let hint = cat.t("ai.ask.own");
    let r = ui.add(
        TextEdit::singleline(&mut st.asks.own[i])
            .id(egui::Id::new(("ddc.ai.ask.own", i)))
            .desired_width(f32::INFINITY)
            .horizontal_align(ddc_ui::i18n::text_align())
            .margin(egui::Margin::symmetric(space::MD as i8, space::SM as i8))
            .hint_text(RichText::new(ddc_ui::rtl::display(&hint).into_owned()).color(th.c("text.secondary")))
            .font(th.font(Role::Body)),
    );
    if r.lost_focus() && ui.input(|k| k.key_pressed(egui::Key::Enter)) {
        if asks.len() == 1 {
            send = Some(with_go(message(&asks, &st.asks), &go));
        } else {
            st.asks.at = (i + 1).min(asks.len() - 1);
        }
    }
    ui.add_space(space::SM);
    if let Some(t) = send.filter(|t| !t.is_empty()) {
        acts.push(Action::Send(t, mode));
    }
}

/// An answer to pick: a round mark that fills when picked, the answer, what it means.
#[allow(clippy::too_many_arguments)]
fn option_row(
    ui: &mut Ui,
    cx: &Cx<'_>,
    id: (usize, usize),
    on: bool,
    label: &str,
    note: &str,
    best: bool,
    cap: Option<usize>,
) -> (bool, egui::Id) {
    let (th, cat) = (cx.th, cx.cat);
    let rtl = ddc_ui::i18n::rtl();
    let r = ui
        .push_id(("ddc.ai.ask", id), |ui| {
            widgets::card_button(ui, th, on, |ui| {
                ui.set_width(ui.available_width());
                let side = MARK + space::SM;
                let full = ui.available_rect_before_wrap();
                let mut inner = full;
                if rtl {
                    inner.max.x -= side;
                } else {
                    inner.min.x += side;
                }
                // room for the key cap at the other end
                if cap.is_some() {
                    if rtl {
                        inner.min.x += KEY + space::SM;
                    } else {
                        inner.max.x -= KEY + space::SM;
                    }
                }
                let used = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                        ui.spacing_mut().item_spacing.y = space::XXS;
                        words(ui, label, th.font(Role::BodyStrong), th.c("text.primary"));
                        if !note.is_empty() {
                            words(ui, note, th.font(Role::Caption), th.c("text.secondary"));
                        }
                        if best {
                            kit::say(ui, th, &cat.t("ai.ask.best"), Role::Caption, "accent");
                        }
                    })
                    .response
                    .rect;
                let x = if rtl { full.right() - MARK / 2.0 } else { full.left() + MARK / 2.0 };
                let c = egui::pos2(x, used.top() + MARK / 2.0);
                let line = th.c(if on { "accent" } else { "border.control" });
                ui.painter().circle_stroke(c, MARK / 2.0 - 1.0, egui::Stroke::new(1.5, line));
                if on {
                    ui.painter().circle_filled(c, MARK / 2.0 - 4.5, line);
                }
                if let Some(n) = cap {
                    let x = if rtl { full.left() } else { full.right() - KEY };
                    let r = egui::Rect::from_min_size(egui::pos2(x, used.top()), egui::vec2(KEY, KEY));
                    ui.painter().rect_stroke(r, th.radius("sm"), egui::Stroke::new(1.0, th.c("border.control")), egui::StrokeKind::Inside);
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, (n + 1).to_string(), th.font(Role::Keycap), th.c("text.secondary"));
                }
            })
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, label));
    if r.has_focus() {
        let ring = egui::Stroke::new(2.0, th.c("accent"));
        ui.painter().rect_stroke(r.rect, th.radius("lg"), ring, egui::StrokeKind::Inside);
    }
    (r.clicked(), r.id)
}

/// Side of the round mark in front of an answer.
const MARK: f32 = 16.0;
/// Side of the key cap that names an answer's digit.
const KEY: f32 = 16.0;

const DIGITS: [egui::Key; 9] = [
    egui::Key::Num1,
    egui::Key::Num2,
    egui::Key::Num3,
    egui::Key::Num4,
    egui::Key::Num5,
    egui::Key::Num6,
    egui::Key::Num7,
    egui::Key::Num8,
    egui::Key::Num9,
];

/// Index of a digit key pressed this frame, when the keys are the card's: focus is on the card
/// (or nowhere, the pointer is over it and no tool takes typed values: `tool_types`) and not in
/// a text field.
fn typed_digit(ui: &Ui, tool_types: bool) -> Option<usize> {
    if ui.ctx().wants_keyboard_input() {
        return None;
    }
    let mine = match kit::focus_inside(ui, ui.max_rect()) {
        Some(b) => b,
        None if tool_types => false,
        None => super::card::cover()
            .zip(ui.input(|i| i.pointer.hover_pos()))
            .is_some_and(|(c, p)| c.contains(p)),
    };
    if !mine {
        return None;
    }
    DIGITS.iter().position(|k| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, *k)))
}

/// Going on, back, or starting without answers: above the input, always in view. `main` when
/// nothing else on the panel is the one thing to press.
pub(super) fn actions(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    mode: ddc_ai::Mode,
    main: bool,
    acts: &mut Vec<Action>,
) {
    let asks = waiting(&st.log);
    let (th, cat) = (cx.th, cx.cat);
    let fresh = matches!(st.log.last(), Some(Entry::Assistant(t)) if *t == st.asks.text);
    let ready = if fresh { message(&asks, &st.asks.with_defaults(&asks)) } else { String::new() };
    let go = cat.t("ai.ask.go_msg");
    let at = if fresh { st.asks.at.min(asks.len().saturating_sub(1)) } else { 0 };
    let last = at + 1 >= asks.len();
    let mut send = None;
    kit::row_wrapped(ui, |ui| {
        let label = if last { cat.t("ai.ask.send") } else { cat.t("onb.next") };
        let b = if main { Button::primary(&label) } else { Button::secondary(&label) };
        let on = !last || !ready.is_empty();
        let tip = cat.t(if !on { "ai.ask.send_off" } else if last { "ai.ask.send_tip" } else { "ai.ask.next_tip" });
        if b.enabled(on).tooltip(&tip, "").show(ui, th).why_text(&tip).clicked() {
            if last {
                send = Some(with_go(ready.clone(), &go));
            } else {
                st.asks.at = at + 1;
            }
        }
        if at > 0 && Button::quiet(&cat.t("onb.back")).show(ui, th).clicked() {
            st.asks.at = at - 1;
        }
        let start_tip = cat.t("ai.ask.start_tip");
        if Button::quiet(&cat.t("ai.ask.start")).tooltip(&start_tip, "").show(ui, th).clicked() {
            let go = cat.t("ai.ask.start_msg");
            send = Some(if ready.is_empty() { go } else { format!("{ready}\n{go}") });
        }
    });
    if let Some(t) = send.filter(|t| !t.is_empty()) {
        acts.push(Action::Send(t, mode));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &str = "Two storeys, 140 m².\n\n```choices\n? How detailed?\n- Simple | walls and rooms\n- Normal\n? Roof?\n- Gable\n```";

    #[test]
    fn a_block_becomes_questions_and_leaves_the_prose() {
        let (p, a) = parse(REPLY);
        assert_eq!(p, "Two storeys, 140 m².");
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].options[0], ("Simple".to_string(), "walls and rooms".to_string()));
        assert_eq!(a[1].options, [("Gable".to_string(), String::new())]);
        let old = shown(REPLY, false);
        assert!(old.contains("**How detailed?**") && !old.contains("```"), "{old}");
        assert_eq!(shown("plain ```rust\nx\n```", true), "plain ```rust\nx\n```");
    }

    #[test]
    fn a_half_written_block_shows_nothing_and_asks_nothing() {
        let (p, a) = parse("Hello\n```choices\n? How");
        assert!(a.is_empty() && p == "Hello");
    }

    #[test]
    fn too_many_questions_and_answers_are_cut() {
        let mut t = String::from("```choices\n");
        for i in 0..9 {
            t.push_str(&format!("? q{i}\n"));
            (0..20).for_each(|k| t.push_str(&format!("- a{k}\n")));
        }
        t.push_str("```");
        let (_, a) = parse(&t);
        assert_eq!(a.len(), MAX_ASKS);
        assert!(a.iter().all(|x| x.options.len() == MAX_OPTIONS));
    }

    #[test]
    fn own_words_win_and_an_open_question_is_left_out() {
        let (_, a) = parse(REPLY);
        let st = AskState {
            text: String::new(),
            answers: vec!["Simple".into(), String::new()],
            own: vec!["very detailed".into(), String::new()],
            at: 0,
        };
        assert_eq!(message(&a, &st), "How detailed? very detailed");
    }

    #[test]
    fn only_the_last_reply_waits_for_an_answer() {
        let r = Entry::Assistant(REPLY.into());
        assert_eq!(waiting(std::slice::from_ref(&r)).len(), 2);
        assert!(waiting(&[r, Entry::User("go".into())]).is_empty());
    }
}
