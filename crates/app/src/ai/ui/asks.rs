// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Open questions of a reply: a fenced `choices` block becomes a card of tappable answers. The
//! assistant writes the questions from the person's own description; nothing here knows a project
//! type. Lines read `? question` and `- answer | consequence`. Typing stays free all the time.

use super::kit::{space, Button};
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
    answers: Vec<String>,
    own: Vec<String>,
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

/// The questions waiting under the last reply.
pub fn waiting(log: &[Entry]) -> Vec<Ask> {
    match log.last() {
        Some(Entry::Assistant(t)) if t.contains(FENCE) => parse(t).1,
        _ => vec![],
    }
}

/// The message the answers make: one line a question, the unanswered ones left out.
fn message(asks: &[Ask], st: &AskState) -> String {
    let mut out = vec![];
    for (i, a) in asks.iter().enumerate() {
        let own = st.own[i].trim();
        let answer = if own.is_empty() { st.answers[i].as_str() } else { own };
        if !answer.is_empty() {
            out.push(format!("{} {answer}", a.question));
        }
    }
    out.join("\n")
}

/// Wrapped text in reading order, also for right-to-left scripts.
fn words(ui: &mut Ui, text: &str, font: egui::FontId, color: egui::Color32) {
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

/// The card under the last reply. One question alone is answered by one tap.
pub(super) fn card(ui: &mut Ui, st: &mut PanelUi, cx: &Cx<'_>, mode: ddc_ai::Mode, acts: &mut Vec<Action>) {
    let asks = waiting(&st.log);
    let Some(Entry::Assistant(text)) = st.log.last().filter(|_| !asks.is_empty()) else {
        return;
    };
    if st.asks.text != *text {
        st.asks = AskState {
            text: text.clone(),
            answers: vec![String::new(); asks.len()],
            own: vec![String::new(); asks.len()],
        };
    }
    let (th, cat) = (cx.th, cx.cat);
    let mut send = None;
    ui.add_space(space::XS);
    for (i, a) in asks.iter().enumerate() {
        words(ui, &a.question, th.font(Role::BodyStrong), th.c("text.primary"));
        ui.add_space(space::XS);
        for (label, note) in &a.options {
            let on = st.asks.answers[i] == *label && st.asks.own[i].trim().is_empty();
            let r = widgets::card_button(ui, th, on, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = space::XXS;
                words(ui, label, th.font(Role::Label), th.c("text.primary"));
                if !note.is_empty() {
                    words(ui, note, th.font(Role::Caption), th.c("text.secondary"));
                }
            });
            r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, label));
            if r.clicked() {
                st.asks.own[i].clear();
                st.asks.answers[i] = if on { String::new() } else { label.clone() };
                if asks.len() == 1 && !on {
                    send = Some(message(&asks, &st.asks));
                }
            }
            ui.add_space(space::XS);
        }
        let hint = cat.t("ai.ask.own");
        let r = ui.add(
            TextEdit::singleline(&mut st.asks.own[i])
                .id(egui::Id::new(("ddc.ai.ask.own", i)))
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(space::SM as i8, space::XS as i8))
                .hint_text(RichText::new(ddc_ui::rtl::display(&hint).into_owned()).color(th.c("text.secondary")))
                .font(th.font(Role::Body)),
        );
        if r.lost_focus() && ui.input(|k| k.key_pressed(egui::Key::Enter)) && asks.len() == 1 {
            send = Some(message(&asks, &st.asks));
        }
        ui.add_space(space::MD);
    }
    if let Some(t) = send.filter(|t| !t.is_empty()) {
        acts.push(Action::Send(t, mode));
    }
}

/// Sending the answers or starting without them: above the input, always in view.
pub(super) fn actions(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, mode: ddc_ai::Mode, acts: &mut Vec<Action>) {
    let asks = waiting(&st.log);
    let (th, cat) = (cx.th, cx.cat);
    let fresh = matches!(st.log.last(), Some(Entry::Assistant(t)) if *t == st.asks.text);
    let ready = if fresh { message(&asks, &st.asks) } else { String::new() };
    let mut send = None;
    ui.horizontal_wrapped(|ui| {
        // Send under the field, or Apply, stays the one primary
        if Button::secondary(&cat.t("ai.ask.send")).small().enabled(!ready.is_empty()).show(ui, th).clicked() {
            send = Some(ready.clone());
        }
        if Button::quiet(&cat.t("ai.ask.start")).small().show(ui, th).clicked() {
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
