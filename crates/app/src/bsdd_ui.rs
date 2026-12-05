// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The bSDD section of the Classifications window: search classes by text, pick a dictionary,
//! assign a class to the selected elements. It calls `ddc_model::bsdd`, the functions the
//! `bsdd_search` and `bsdd_assign` AI tools call. The bundled classes show at once; the online
//! lookup runs on a worker thread and its classes join the list when they arrive.

use crate::editor::Editor;
use crate::ui_kit as kit;
use ddc_model::bsdd::{self, Hit, Op, OnlineState, Out, Refusal};
use ddc_ui::theme::space;
use ddc_ui::widgets::{self, TextField};
use ddc_ui::Catalog;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

type Reply = Result<Out, Refusal>;

/// What the section tells the person; worded when drawn, so a language change applies.
pub enum Note {
    Done { name: String, n: usize },
    Cleared { n: usize },
    OnlineFailed(String),
    Refused(Refusal),
}

/// A search running on a worker thread.
pub struct Job(Receiver<Reply>);

impl Job {
    /// Starts `f` on a thread and returns at once.
    pub fn spawn(f: impl FnOnce() -> Reply + Send + 'static) -> Job {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        Job(rx)
    }
}

#[derive(Default)]
pub struct State {
    pub text: String,
    /// Dictionary name; empty searches all.
    pub dictionary: String,
    pub hits: Vec<Hit>,
    pub searched: bool,
    pub note: Option<Note>,
    /// The online setting changed in this frame: the caller stores it.
    pub online_changed: bool,
    pub job: Option<Job>,
}

impl State {
    fn dictionary(&self) -> Option<String> {
        Some(self.dictionary.clone()).filter(|d| !d.is_empty())
    }

    /// Searches: the bundled classes now, the online ones (when the setting is on) in the
    /// background. Returns at once.
    pub fn begin(&mut self, online: bool) {
        let run: Box<dyn FnOnce() -> Reply + Send> = {
            let (t, d) = (self.text.clone(), self.dictionary());
            Box::new(move || bsdd::find(&t, d.as_deref(), bsdd::LIMIT_DEFAULT, true))
        };
        self.begin_with(online, run);
    }

    /// [`State::begin`] with the online search given (tests pass a slow one).
    pub fn begin_with(&mut self, online: bool, run: Box<dyn FnOnce() -> Reply + Send>) {
        self.job = None;
        self.searched = true;
        self.note = None;
        match bsdd::find(&self.text, self.dictionary().as_deref(), bsdd::LIMIT_DEFAULT, false) {
            Ok(Out::Found { hits, .. }) => self.hits = hits,
            Ok(_) => self.hits.clear(),
            Err(e) => {
                self.hits.clear();
                self.note = Some(Note::Refused(e));
                return;
            }
        }
        if online {
            self.job = Some(Job::spawn(run));
        }
    }

    pub fn cancel(&mut self) {
        self.job = None;
    }

    /// Takes the online answer when it has come. True while the search still runs.
    pub fn poll(&mut self) -> bool {
        let Some(Job(rx)) = &self.job else { return false };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => {}
            Ok(Ok(Out::Found { hits, online })) => {
                self.hits = hits;
                if let OnlineState::Failed(e) = online {
                    self.note = Some(Note::OnlineFailed(e));
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) => self.note = Some(Note::Refused(e)),
        }
        self.job = None;
        false
    }
}

/// The selected elements, each once.
fn targets(ed: &Editor) -> Vec<(String, i64)> {
    let mut v: Vec<(String, i64)> = vec![];
    for s in &ed.selection {
        if let Some((k, id)) = crate::phase_ui::sel_ref(*s) {
            let t = (k.to_string(), id);
            if !v.contains(&t) {
                v.push(t);
            }
        }
    }
    v
}

fn assign(st: &mut State, ed: &mut Editor, uri: &str, name: &str) {
    let ts = targets(ed);
    let n = ts.len();
    let op = Op::Assign { targets: ts, uri: uri.into(), props: Default::default() };
    st.note = Some(match bsdd::run(&mut ed.model, op) {
        Ok(_) => Note::Done { name: name.into(), n },
        Err(e) => Note::Refused(e),
    });
}

fn clear(st: &mut State, ed: &mut Editor) {
    let ts = targets(ed);
    let op = Op::Clear { targets: ts, dictionary: None };
    st.note = Some(match bsdd::run(&mut ed.model, op) {
        Ok(Out::Cleared { elements }) => Note::Cleared { n: elements },
        Ok(_) => Note::Cleared { n: 0 },
        Err(e) => Note::Refused(e),
    });
}

/// The worded text of a refusal in the person's language.
pub fn refusal_text(cat: &Catalog, r: &Refusal) -> String {
    let args: Vec<(&str, &str)> = r.args.iter().map(|(k, v)| (*k, v.as_str())).collect();
    cat.tf(&r.key(), &args)
}

fn note_text(cat: &Catalog, n: &Note) -> String {
    match n {
        Note::Done { name, n } => cat.tf("cls.bsdd.done", &[("name", name), ("n", &n.to_string())]),
        Note::Cleared { n } => cat.tf("cls.bsdd.cleared", &[("n", &n.to_string())]),
        Note::OnlineFailed(e) => cat.tf("cls.bsdd.online_failed", &[("e", e)]),
        Note::Refused(r) => refusal_text(cat, r),
    }
}

pub fn section(ui: &mut egui::Ui, st: &mut State, ed: &mut Editor, cat: &Catalog) {
    let th = ddc_ui::theme::of(ui.ctx());
    let running = st.poll();
    if running {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    ui.add_space(space::SM);
    kit::section_title(ui, cat.t("cls.bsdd.title"));
    ui.add(egui::Label::new(cat.t("cls.bsdd.lead")).wrap());
    let mut go = false;
    kit::labeled_row_id(ui, &cat.t("cls.bsdd.query"), |ui, lid| {
        let r = TextField::new(&mut st.text).labelled_by(lid, &cat.t("cls.bsdd.query")).id_salt("cls.bsdd.q").show(ui, &th);
        go = r.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    });
    ui.horizontal_wrapped(|ui| {
        if widgets::Button::quiet(&cat.t("cls.bsdd.all")).small().show(ui, &th).clicked() {
            st.dictionary.clear();
        }
        for d in bsdd::dictionaries() {
            if widgets::Button::quiet(&d.name).small().show(ui, &th).clicked() {
                st.dictionary = d.name.clone();
            }
        }
    });
    let shown = if st.dictionary.is_empty() { cat.t("cls.bsdd.all") } else { st.dictionary.clone() };
    ui.horizontal(|ui| {
        ui.label(cat.tf("cls.bsdd.in", &[("d", &shown)]));
        go |= widgets::Button::secondary(&cat.t("cls.bsdd.search")).show(ui, &th).clicked();
    });
    let mut on = bsdd::online_enabled();
    if widgets::checkbox(ui, &th, &mut on, &cat.t("cls.bsdd.online")).changed() {
        bsdd::set_online(on);
        st.online_changed = true;
    }
    if go {
        st.begin(bsdd::online_enabled());
    }
    if running {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new());
            ui.label(cat.t("cls.bsdd.searching"));
            if widgets::Button::secondary(&cat.t("dlg.cancel")).show(ui, &th).clicked() {
                st.cancel();
            }
        });
    }
    let has_sel = !targets(ed).is_empty();
    if st.searched && st.hits.is_empty() && !running {
        ui.label(cat.t("cls.bsdd.none"));
    }
    let mut pick: Option<(String, String)> = None;
    if !st.hits.is_empty() {
        let hint = if has_sel { cat.t("cls.bsdd.pick") } else { cat.t("cls.bsdd.pick_none") };
        ui.add(egui::Label::new(hint).wrap());
        kit::scroll_list(ui, "cls.bsdd.hits", 6, th.d().control, |ui| {
            for h in &st.hits {
                let c = &h.class;
                let label = format!("{} ({}) - {}", c.name, c.code, c.dictionary);
                let r = ui.add_enabled_ui(has_sel, |ui| widgets::Button::quiet(&label).small().show(ui, &th)).inner;
                if r.clicked() {
                    pick = Some((c.uri.clone(), c.name.clone()));
                }
            }
        });
    }
    if let Some((uri, name)) = pick {
        assign(st, ed, &uri, &name);
    }
    if ui.add_enabled_ui(has_sel, |ui| kit::secondary_button(ui, cat.t("cls.bsdd.clear"))).inner.clicked() {
        clear(st, ed);
    }
    if let Some(n) = &st.note {
        ui.add(egui::Label::new(note_text(cat, n)).wrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn slow(ms: u64) -> Box<dyn FnOnce() -> Reply + Send> {
        Box::new(move || {
            std::thread::sleep(Duration::from_millis(ms));
            let class = bsdd::class_of("https://identifier.buildingsmart.org/uri/buildingsmart/ifc/4.3/class/IfcWall").unwrap();
            Ok(Out::Found { hits: vec![Hit { class, source: bsdd::Source::Online }], online: OnlineState::Used })
        })
    }

    #[test]
    fn an_online_search_returns_at_once_and_its_answer_joins_the_list_later() {
        let mut st = State { text: "wall".into(), ..Default::default() };
        let t = Instant::now();
        st.begin_with(true, slow(400));
        assert!(t.elapsed() < Duration::from_millis(200), "the window must not wait for the network: {:?}", t.elapsed());
        assert!(!st.hits.is_empty(), "the bundled classes show at once");
        let at_once = st.hits.len();
        assert!(st.poll(), "the search is still running");
        assert!(st.job.is_some());
        let t = Instant::now();
        while st.poll() {
            assert!(t.elapsed() < Duration::from_secs(5), "the answer never came");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(st.job.is_none() && st.note.is_none());
        assert_eq!(st.hits.len(), 1, "the answer replaces the list ({at_once} bundled before)");
    }

    #[test]
    fn cancel_drops_the_search_and_keeps_the_bundled_classes() {
        let mut st = State { text: "wall".into(), ..Default::default() };
        st.begin_with(true, slow(300));
        let had = st.hits.len();
        st.cancel();
        assert!(!st.poll() && st.job.is_none());
        std::thread::sleep(Duration::from_millis(400));
        assert!(!st.poll());
        assert_eq!(st.hits.len(), had, "a cancelled search changes nothing");
    }

    #[test]
    fn offline_search_starts_no_job() {
        let mut st = State { text: "door".into(), ..Default::default() };
        st.begin_with(false, slow(1));
        assert!(st.job.is_none() && !st.hits.is_empty());
    }

    #[test]
    fn a_refusal_is_a_worded_key_in_every_language_not_english_text() {
        let mut st = State::default();
        st.begin_with(false, slow(1));
        let Some(Note::Refused(r)) = &st.note else { panic!("an empty text is refused") };
        assert_eq!(r.key(), "cls.bsdd.err.empty_query");
        for lang in ddc_ui::Lang::ALL {
            let cat = Catalog::new(*lang);
            for code in KEYS {
                assert!(cat.has(code), "{lang:?}: {code}");
            }
        }
    }

    const KEYS: &[&str] = &[
        "cls.bsdd.err.empty_query",
        "cls.bsdd.err.unknown_dictionary",
        "cls.bsdd.err.no_target",
        "cls.bsdd.err.too_many",
        "cls.bsdd.err.unknown_element",
        "cls.bsdd.err.unknown_uri",
        "cls.bsdd.err.unknown_property",
        "cls.bsdd.err.bad_property",
        "cls.bsdd.err.bad_value_bool",
        "cls.bsdd.err.bad_value_number",
        "cls.bsdd.err.nothing_to_clear",
        "cls.bsdd.err.write_failed",
        "cls.bsdd.searching",
    ];
}
