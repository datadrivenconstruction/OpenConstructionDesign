// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! AI tabs on the real engine and the whole app: switching, one conversation for the tabs and
//! the quick panel, Apply and Undo from each tab, and the layout of every tab and state.

use super::modes::{self, AiMode};
use super::{put_panel, take_panel, with, Action};
use crate::ai::{with_session, SessionCfg, UiSession, ViewCtx};
use crate::layout_contract::{app_in, font_ctx, pass_on, violations, Probe};
use crate::shell::EditorApp;
use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_ui::{Catalog, Density, Lang, Theme};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);
/// The scripted model's closing words: they show wherever the conversation is drawn.
const REPLY: &str = "Drafted the house as one item; check it in the preview.";
const FRAMES: usize = 4;
/// Window sizes of the layout probes, in points.
pub(crate) const SIZES: [(f32, f32); 3] = [(1280.0, 800.0), (1440.0, 900.0), (1920.0, 1080.0)];

/// The whole app in a headless context of one size, with fonts and accessibility on.
pub(crate) struct Shell {
    pub app: EditorApp,
    pub(crate) ctx: egui::Context,
    th: Theme,
    size: (f32, f32),
    /// Probe the topmost modal window instead of the panel.
    pub(crate) on_modal: bool,
}

impl Shell {
    /// The first frame loads the panel (profiles, project chat); the fixtures go in after it,
    /// so the tests never depend on connections saved on this machine.
    pub(crate) fn new(lang: Lang, size: (f32, f32)) -> Self {
        // one app per panel state: what an earlier app of this thread left goes with it
        end_session();
        with(|st| *st = super::PanelUi::default());
        let ctx = font_ctx();
        ctx.enable_accesskit();
        let th = Theme::new(ddc_ui::Mode::Dark, Density::Compact);
        let mut s = Self { app: app_in(lang), ctx, th, size, on_modal: false };
        s.pass(vec![]);
        with(|st| {
            st.profiles.clear();
            st.profile = 0;
            st.open = false;
        });
        s
    }

    pub(crate) fn resize(&mut self, size: (f32, f32)) {
        self.size = size;
    }

    pub(crate) fn pass(&mut self, events: Vec<egui::Event>) -> Probe {
        if self.on_modal {
            // one theme for both appliers: two faces would reinstall the fonts every frame
            self.th = self.app.sh.theme.clone();
        }
        let app = &mut self.app;
        let mut id = egui::Id::new("aiux1.shell");
        if self.on_modal {
            // a modal when one is up, else the topmost dialog window (most dialogs float)
            if let Some(l) = self.ctx.memory(|m| m.top_modal_layer()) {
                id = l.id;
            } else if let Some(w) = ddc_ui::z::top_window(&self.ctx) {
                id = w;
            }
        }
        pass_on(&self.ctx, &mut self.th, id, self.size, events, &mut |x| app.ui(x, None))
    }

    pub(crate) fn settle(&mut self) -> Probe {
        for _ in 0..FRAMES - 1 {
            self.pass(vec![]);
        }
        self.pass(vec![])
    }

    /// A primary click at `at` over three frames, then the frames settle.
    pub(crate) fn click(&mut self, at: egui::Pos2) -> Probe {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.pass(vec![egui::Event::PointerMoved(at)]);
        self.pass(vec![button(true)]);
        self.pass(vec![button(false)]);
        self.settle()
    }
}

/// The session ends with its app, as the panel ends it, and not in the thread-local destructor
/// at thread exit, where the worker join does not return.
impl Drop for Shell {
    fn drop(&mut self) {
        end_session();
    }
}

/// The conversation is built with the project and then kept: a frame that puts a fresh panel in
/// its place resolves the norm packs again each time.
#[test]
fn the_panel_is_built_once_and_not_in_every_frame() {
    let built = || super::norms::BUILT.with(|b| b.get());
    let mut s = Shell::new(Lang::En, SIZES[1]);
    // the first frame builds the panel and opens the project in it, which starts its checks anew
    drop(take_panel());
    s.pass(vec![]);
    let loaded = built();
    for open in [false, true] {
        s.app.prefs.ai_panel_open = open;
        s.settle();
        s.settle();
        assert_eq!(with(|st| st.open), open);
        assert_eq!(built() - loaded, 0, "panel open: {open}");
    }
}

fn end_session() {
    let ended = with_session(|x| x.take());
    drop(ended);
}

/// A connection the panel counts as ready; no request leaves the test.
pub(crate) fn connect() {
    with(|st| st.profiles = vec![fake::profile()]);
}

/// A real `generate_project` draft from the scripted model, waiting in the session.
pub(crate) fn draft(app: &mut EditorApp) {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // the scripted model calls the generator
    let spec = serde_json::json!({"spec": {"typology": "house", "floors": 2}});
    let turns = vec![
        vec![Script::Tool { name: "generate_project".to_string(), args: spec }],
        vec![Script::Text(REPLY.to_string())],
    ];
    let cfg = SessionCfg {
        provider: ScriptedProvider::new(turns),
        profile: fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "aiux1-modes".to_string(),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = ViewCtx {
        view: "plan".to_string(),
        level: app.ed.level,
        units: app.ed.tool.units,
        ..ViewCtx::default()
    };
    let mut s = UiSession::start(&app.ed, cfg, view.clone()).unwrap();
    assert!(s.wait_idle(&mut app.ed, WAIT), "the session did not open");
    s.send_turn(&app.ed, "A two-storey house".to_string(), view, ddc_ai::Mode::Propose)
        .unwrap();
    assert!(s.wait_idle(&mut app.ed, WAIT), "the turn did not finish");
    if !s.can_apply() {
        // say why: the tool's refusal, or the checks that hold Apply
        let tools: Vec<String> = s
            .drain_events()
            .into_iter()
            .filter_map(|e| match e {
                crate::ai::UiEvent::Tool { name, ok, err, code, .. } => Some(format!("{name} ok={ok:?} {code:?} {err:?}")),
                crate::ai::UiEvent::Failed(e) => Some(format!("failed {e:?}")),
                _ => None,
            })
            .collect();
        let blocks: Option<Vec<String>> = s.plan().map(|p| {
            p.issues
                .iter()
                .chain(&p.main_issues)
                .filter(|i| i.level == crate::ai::IssueLevel::Block)
                .map(|i| format!("{} {:?}", i.text_key, i.args))
                .collect()
        });
        panic!("the scripted turn left no draft: stale={} tools={tools:?} blocks={blocks:?}", s.is_stale());
    }
    with_session(|x| *x = Some(s));
}

/// Runs `a` on the one conversation, as its own frame would.
fn act(app: &mut EditorApp, a: Action) {
    let mut st = take_panel();
    st.run(app, a);
    put_panel(st);
}

fn walls(app: &EditorApp) -> i64 {
    app.ed
        .model
        .sql()
        .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
        .unwrap()
}

fn has_text(p: &Probe, text: &str) -> bool {
    p.text.iter().any(|t| t.contains(text))
}

fn control<'a>(p: &'a Probe, label: &str) -> Option<&'a crate::layout_contract::Control> {
    p.controls.iter().find(|c| c.label == label)
}

/// The label of the card's Apply with the draft's one item checked.
fn apply_label(cat: &Catalog) -> String {
    cat.plural("ai.items.apply", 1)
}

/// Each AI tab wears its own icon from the set (chat, generate, check), drawn left of its
/// name; the three never share one mark (a hand-drawn spark on each read as "+").
#[test]
fn every_ai_tab_has_its_own_icon_from_the_set() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    let names: Vec<&str> = AiMode::ALL.iter().map(|m| m.icon()).collect();
    for n in &names {
        assert!(ddc_ui::icons::names().contains(n), "{n}: not in the icon set");
    }
    let px: Vec<Vec<egui::Color32>> = names
        .iter()
        .chain(["spark"].iter())
        .map(|n| ddc_ui::icons::rasterize(n, 16).expect("icon").pixels)
        .collect();
    for i in 0..px.len() {
        for j in i + 1..px.len() {
            assert_ne!(px[i], px[j], "icons {i} and {j} draw the same at 16 px");
        }
    }
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        let mut sh = Shell::new(lang, SIZES[1]);
        let cat = Catalog::new(lang);
        let p = sh.settle();
        let mut seen = vec![];
        for m in AiMode::ALL {
            // the tab is drawn joined, as a reader sees it
            let name = ddc_ui::rtl::display_for(&cat.t(m.label_key()), lang.is_rtl()).into_owned();
            let r = p
                .spans
                .iter()
                .filter(|(t, r)| *t == name && r.top() < SIZES[1].1 / 3.0)
                .max_by(|a, b| a.1.top().total_cmp(&b.1.top()))
                .map(|(_, r)| *r)
                .unwrap_or_else(|| panic!("{lang:?} {m:?}: no tab"));
            let icon = p.shapes.iter().find_map(|s| match s {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    let b = mesh.calc_bounds();
                    let beside = (b.center().y - r.center().y).abs() < 2.0
                        && (b.max.x <= r.min.x + 0.5 || b.min.x >= r.max.x - 0.5)
                        && (b.center().x - r.center().x).abs() < r.width() / 2.0 + 24.0;
                    beside.then_some(mesh.texture_id)
                }
                _ => None,
            });
            let icon = icon.unwrap_or_else(|| panic!("{lang:?} {m:?}: no icon beside the tab name"));
            assert!(!seen.contains(&icon), "{lang:?} {m:?}: shares an icon");
            seen.push(icon);
        }
    }
}

#[test]
fn the_build_entry_stays_in_the_menus_whatever_the_ai_setting() {
    let reg = ddc_ui::Registry::builtin();
    for id in ["ai.mode_build", "gen.rules"] {
        assert!(reg.get(id).is_some(), "{id}");
    }
    assert!(AiMode::ALL.contains(&AiMode::Build));
}

#[test]
fn tabs_open_from_the_bar_commands_and_leave_for_a_view() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    let mut sh = Shell::new(Lang::En, SIZES[1]);
    let cat = Catalog::new(Lang::En);
    let p = sh.settle();
    for m in AiMode::ALL {
        assert!(has_text(&p, &cat.t(m.label_key())), "{m:?}: no tab in the bar");
    }
    // a click on the tab in the bar: the view-tab bar is the lowest bar of the window top, under
    // the ribbon, whose tabs may carry the same word
    let at = p
        .spans
        .iter()
        .filter(|(t, r)| *t == cat.t(AiMode::Build.label_key()) && r.top() < SIZES[1].1 / 3.0)
        .max_by(|a, b| a.1.top().total_cmp(&b.1.top()))
        .map(|(_, r)| r.center())
        .expect("build tab");
    sh.click(at);
    assert_eq!(modes::current(), Some(AiMode::Build));
    // the commands, as the palette and the keys run them
    for m in AiMode::ALL {
        assert!(sh.app.run(m.command()), "{m:?}: command not registered");
        sh.settle();
        assert_eq!(modes::current(), Some(m));
        assert!(!with(|st| st.docked()), "{m:?}: the quick panel doubles the tab");
    }
    // Ctrl+J in a tab stays in it; the quick panel command goes back to the model
    sh.app.run("ai.ask");
    assert_eq!(modes::current(), Some(AiMode::Review));
    sh.app.run("ai.panel");
    sh.settle();
    assert_eq!(modes::current(), None);
    assert!(with(|st| st.docked()), "ai.panel from a tab opens the quick panel");
    // another view opening under the tab leaves it
    sh.app.run(AiMode::Chat.command());
    sh.settle();
    sh.app.view3d = true;
    sh.settle();
    assert_eq!(modes::current(), None, "3D opened: the tab gave way");
}

/// The recent-commands strip in the real Chat tab: a command does not bring it over the
/// conversation, and from the status bar's button it stands clear of the input.
#[test]
fn recent_strip_keeps_off_the_input_of_the_chat_tab() {
    for size in [(800.0, 520.0), (1000.0, 640.0), (1366.0, 768.0)] {
        for state in [State::Setup, State::Idle] {
            let mut sh = tab_in(Lang::De, AiMode::Chat, state);
            sh.app.run("view.plan");
            sh.resize(size);
            sh.settle();
            // the strip shows for a few seconds after a use it has not seen yet
            ddc_ui::frecency::note("view.zoom_fit");
            sh.settle();
            // on a low drawing area only the status bar's button brings it
            let low = sh.app.sbar.recent.low;
            assert_eq!(sh.app.sbar.recent.rect().is_none(), low, "{size:?} {state:?}: over the plan a command brings it");
            sh.app.run(AiMode::Chat.command());
            sh.settle();
            ddc_ui::frecency::note("view.zoom_all");
            for n in 0..40 {
                sh.pass(vec![]);
                let r = sh.app.sbar.recent.rect();
                assert!(n < 30 || r.is_none(), "{size:?} {state:?}: over the Chat tab at {r:?}");
            }
            let button = egui::pos2(20.0, size.1 - 14.0);
            for _ in 0..12 {
                sh.pass(vec![egui::Event::PointerMoved(button)]);
            }
            let r = sh.app.sbar.recent.rect().expect("the status bar's button brings the strip");
            let view = sh.app.chrome.fold.canvas.expect("a view area is drawn");
            assert!(view.contains_rect(r), "{size:?} {state:?}: strip {r:?} outside the view {view:?}");
            let input: Option<Option<egui::Rect>> = sh.ctx.data(|d| d.get_temp(egui::Id::new("layout.recent_input")));
            match input.flatten() {
                Some(i) => assert!(!r.intersects(i), "{size:?} {state:?}: strip {r:?} on the input {i:?}"),
                None => assert!(state == State::Setup, "{size:?}: the input is not reported"),
            }
        }
    }
}

/// The AI modes are one segmented switch before the view tabs: a single framed track
/// holds the three modes and nothing else, so they do not read as three more documents.
#[test]
fn ai_modes_are_one_segment_apart_from_the_view_tabs() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    for lang in [Lang::En, Lang::Ru] {
        let cat = Catalog::new(lang);
        let mut sh = Shell::new(lang, SIZES[1]);
        let p = sh.settle();
        let names: Vec<String> = AiMode::ALL.iter().map(|m| cat.t(m.label_key())).collect();
        let modes: Vec<egui::Rect> = names
            .iter()
            .map(|n| {
                p.controls
                    .iter()
                    .filter(|c| c.label == *n && c.rect.top() < SIZES[1].1 / 3.0)
                    .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
                    .unwrap_or_else(|| panic!("{lang:?}: no {n:?} mode"))
                    .rect
            })
            .collect();
        let all = modes.iter().fold(modes[0], |a, r| a.union(*r));
        let track = p.shapes.iter().find_map(|s| match s {
            egui::Shape::Rect(r)
                if r.stroke.width > 0.0
                    && r.rect.width() > 0.9 * all.width()
                    && r.rect.width() <= all.width() + 0.5
                    && all.expand(0.5).contains_rect(r.rect) =>
            {
                Some(r.rect)
            }
            _ => None,
        });
        let track = track.unwrap_or_else(|| panic!("{lang:?}: no framed track around the modes"));
        // the track holds only the modes: no other control of the bar starts inside it
        let others = p.controls.iter().filter(|c| {
            !names.contains(&c.label) && track.contains(c.rect.center()) && c.rect.width() > 4.0
        });
        assert_eq!(others.count(), 0, "{lang:?}: another control inside the mode track");
        for w in modes.windows(2) {
            assert!(w[1].left() - w[0].right() <= 2.0, "{lang:?}: modes are not one segment");
        }
    }
}

/// The AI switch opens the view-tab bar: the 3D tab follows the last mode on the same bar, in
/// English, German and Arabic.
#[test]
fn the_ai_modes_come_first_in_the_view_tab_bar() {
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        let cat = Catalog::new(lang);
        let mut sh = Shell::new(lang, SIZES[1]);
        let p = sh.settle();
        let in_bar = |n: &str| {
            p.controls
                .iter()
                .filter(|c| c.label == n && c.rect.top() < SIZES[1].1 / 3.0)
                .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
                .map(|c| c.rect)
        };
        let modes: Vec<egui::Rect> = AiMode::ALL
            .iter()
            .map(|m| in_bar(&cat.t(m.label_key())).unwrap_or_else(|| panic!("{lang:?} {m:?}: no tab")))
            .collect();
        // view tabs are painted text, not controls: the lowest "3D" of the window top is theirs
        let d3 = p
            .spans
            .iter()
            .filter(|(t, r)| *t == cat.t("tabs.view3d") && r.top() < SIZES[1].1 / 3.0)
            .max_by(|a, b| a.1.top().total_cmp(&b.1.top()))
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("{lang:?}: no 3D tab"));
        assert!((d3.center().y - modes[0].center().y).abs() < 2.0, "{lang:?}: 3D tab {d3:?} not in the mode bar");
        let last = modes.iter().map(|r| r.right()).fold(f32::MIN, f32::max);
        assert!(d3.left() >= last, "{lang:?}: 3D tab {d3:?} before the AI modes ending at {last}");
    }
}

/// Without a model every mode shows one and the same setup card under the panel
/// name, not three cards that each ask to connect.
#[test]
fn one_setup_card_for_the_whole_panel() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    for lang in [Lang::En, Lang::Ru] {
        let cat = Catalog::new(lang);
        let mut cards = vec![];
        for m in AiMode::ALL {
            let mut sh = tab_in(lang, m, State::Setup);
            let p = sh.settle();
            let connect = cat.t("ai_modes.setup.connect");
            let n = p.controls.iter().filter(|c| c.label == connect).count();
            assert_eq!(n, 1, "{lang:?} {m:?}: {n} connect buttons");
            assert!(has_text(&p, &cat.t("cmd.ai.panel")), "{lang:?} {m:?}: no panel name");
            assert!(!has_text(&p, &cat.t(m.title_key())) || m == AiMode::Chat);
            let keys = ["title", "lead", "1", "2", "3", "privacy"];
            let card: Vec<String> = keys.map(|k| cat.t(&format!("ai_modes.setup.{k}"))).into();
            for line in &card {
                assert!(has_text(&p, line), "{lang:?} {m:?}: the card lacks {line:?}");
            }
            cards.push(p.text.iter().filter(|t| card.contains(t)).cloned().collect::<Vec<_>>());
        }
        assert!(cards.windows(2).all(|w| w[0] == w[1]), "{lang:?}: the card differs by mode");
    }
}

/// The hosted line names what is really sent, and no language still says "only your requests".
#[test]
fn the_hosted_line_names_what_is_sent() {
    let line = Catalog::new(Lang::En).t("ai_modes.privacy.cloud");
    for part in ["messages", "project data", "pictures", "attached files"] {
        assert!(line.contains(part), "{part}: {line}");
    }
    assert!(!line.starts_with("Only"), "{line}");
    let old = [(Lang::De, "Nur Ihre Anfragen"), (Lang::Fr, "Seules vos demandes"), (Lang::Ru, "\u{442}\u{43e}\u{43b}\u{44c}\u{43a}\u{43e} \u{432}\u{430}\u{448}\u{438} \u{437}\u{430}\u{43f}\u{440}\u{43e}\u{441}\u{44b}")];
    for (lang, claim) in old {
        let t = Catalog::new(lang).t("ai_modes.privacy.cloud");
        assert!(!t.contains(claim), "{lang:?}: {t}");
    }
}

/// A connected panel says where requests go: a local model keeps them on this computer and
/// the local network, a hosted one gets what the assistant reads; the setup card has its own line.
#[test]
fn the_status_says_where_requests_go() {
    for lang in [Lang::En, Lang::Ru] {
        let cat = Catalog::new(lang);
        let (local, cloud) = (cat.t("ai_modes.privacy.local"), cat.t("ai_modes.privacy.cloud"));
        assert_ne!(local, cloud);
        let p = tab_in(lang, AiMode::Chat, State::Setup).settle();
        let shown = has_text(&p, &local) || has_text(&p, &cloud);
        assert!(!shown, "{lang:?}: a privacy line without a model");
        for m in AiMode::ALL {
            let mut sh = tab_in(lang, m, State::Idle);
            let p = sh.settle();
            assert!(has_text(&p, &local), "{lang:?} {m:?}: no line for the local model");
            assert!(!has_text(&p, &cloud), "{lang:?} {m:?}: the hosted line for a local model");
            with(|st| {
                let mut hosted = fake::profile();
                hosted.base_url = "https://models.example.com/v1".to_string();
                st.profiles = vec![hosted];
                st.profile = 0;
            });
            let p = sh.settle();
            assert!(has_text(&p, &cloud), "{lang:?} {m:?}: no line for the hosted model");
            assert!(!has_text(&p, &local), "{lang:?} {m:?}: the local line for a hosted model");
        }
    }
}

#[test]
fn one_conversation_for_every_tab_and_the_quick_panel() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    let mut sh = Shell::new(Lang::En, SIZES[2]);
    connect();
    draft(&mut sh.app);
    let log = |p: &Probe| has_text(p, REPLY);
    for m in AiMode::ALL {
        sh.app.run(m.command());
        let p = sh.settle();
        assert!(log(&p), "{m:?}: the conversation is not shown");
    }
    let n = with(|st| st.log.len());
    sh.app.run("ai.panel");
    let p = sh.settle();
    assert!(log(&p), "quick panel: not the same conversation");
    assert_eq!(with(|st| st.log.len()), n, "switching added or lost entries");
}

#[test]
fn apply_and_undo_from_each_tab_is_one_step() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    for m in AiMode::ALL {
        let mut sh = Shell::new(Lang::Ru, SIZES[2]);
        let cat = Catalog::new(Lang::Ru);
        connect();
        let before = walls(&sh.app);
        draft(&mut sh.app);
        sh.app.run(m.command());
        let p = sh.settle();
        assert_eq!(walls(&sh.app), before, "{m:?}: the draft changed the model");
        let apply = control(&p, &apply_label(&cat))
            .unwrap_or_else(|| panic!("{m:?}: no Apply in {:?}", p.text))
            .rect
            .center();
        let p = sh.click(apply);
        assert!(walls(&sh.app) > before, "{m:?}: Apply did not write the draft");
        assert_eq!(modes::current(), Some(m), "{m:?}: Apply left the tab");
        if m == AiMode::Build {
            let next = cat.t("ai_modes.build.drawings.title");
            assert!(has_text(&p, &next), "build: no drawings step after Apply");
        }
        sh.app.ed.undo();
        assert_eq!(walls(&sh.app), before, "{m:?}: one undo did not take it back");
    }
}

#[test]
fn the_build_form_reaches_the_generator_within_its_limits() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    let max = ddc_gen::project::slots::MAX_STOREYS;
    let mut f = modes::BuildForm { kind: 1, floors: max + 99, floor_h: 1.0, outputs: [true; 2] };
    let line = f.spec_line();
    assert!(line.contains("typology=apartment_section"), "{line}");
    assert!(line.contains(&format!("floors={max}")), "{line}");
    let lo = ddc_gen::project::limits::FLOOR_HEIGHT.min;
    assert!(line.contains(&format!("floor_height={lo:.2}")), "{line}");
    assert_eq!(f.output_cmds().count(), 2);
    f.outputs = [false, true];
    let ids: Vec<_> = f.output_cmds().collect();
    assert_eq!(ids, ["data.export_ifc"]);
    // every output names a command the app registers
    let app = app_in(Lang::En);
    for id in ids.iter().chain(&["data.export_pdf"]) {
        assert!(app.handlers.contains_key(*id), "{id} is not registered");
    }
}

/// The build form is one form: type, storeys and floor height start at one x with one width,
/// each label ends before the fields and the unit sits after the field.
#[test]
fn build_form_fields_share_one_column() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    use egui::accesskit::Role;
    let cat = Catalog::new(Lang::En);
    let mut sh = tab_in(Lang::En, AiMode::Build, State::Idle);
    let p = sh.settle();
    let input = |key: &str| {
        let name = cat.t(key);
        let c = p.controls.iter().find(|c| c.role == Role::TextInput && c.label == name);
        c.unwrap_or_else(|| panic!("no field {name:?}")).rect
    };
    let (floors, floor_h) = (input("ai_modes.build.floors"), input("ai_modes.build.floor_h"));
    let kind = p
        .controls
        .iter()
        .filter(|c| c.role == Role::ComboBox && c.rect.bottom() <= floors.top())
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .expect("no type list above the storeys")
        .rect;
    for r in [kind, floor_h] {
        assert!((r.left() - floors.left()).abs() <= 0.5, "{r:?} vs {floors:?}");
        assert!((r.width() - floors.width()).abs() <= 0.5, "{r:?} vs {floors:?}");
    }
    // a text on the row of `field`: its label or its unit
    let on_row = |t: &str, field: egui::Rect| {
        let hit = p.spans.iter().find(|(s, r)| s == t && (r.center().y - field.center().y).abs() < 2.0);
        hit.unwrap_or_else(|| panic!("no {t:?} on the row of {field:?}")).1
    };
    let rows = [("ai_modes.build.kind", kind), ("ai_modes.build.floors", floors), ("ai_modes.build.floor_h", floor_h)];
    for (key, field) in rows {
        let r = on_row(&cat.t(key), field);
        assert!(r.right() <= floors.left(), "label {key} at {r:?} runs into the fields");
    }
    let u = on_row(&cat.t("ai_modes.unit.m"), floor_h);
    assert!(u.left() >= floor_h.right(), "unit {u:?} inside the field {floor_h:?}");
}

#[test]
fn build_steps_follow_the_conversation() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // this scenario drives the generator
    use super::modes::{build_step, BuildStep as S};
    use super::Entry;
    let user = Entry::User("x".into());
    assert_eq!(build_step(&[], false, false, false, false), S::Brief);
    assert_eq!(build_step(&[], true, false, false, false), S::Review);
    assert_eq!(build_step(&[], false, true, false, false), S::Brief);
    // the receipt of a real Apply of a real draft
    let mut sh = Shell::new(Lang::En, SIZES[0]);
    connect();
    draft(&mut sh.app);
    sh.settle();
    act(&mut sh.app, Action::Apply);
    sh.settle();
    let step = |fresh, sheets| with(|st| build_step(&st.log, false, false, fresh, sheets));
    assert_eq!(step(false, false), S::Drawings);
    assert_eq!(step(false, true), S::Files);
    assert_eq!(step(true, true), S::Brief, "new brief");
    with(|st| st.log.push(user));
    assert_eq!(step(false, true), S::Brief, "a newer request");
}

/// Apply from the palette or its command writes only a card that is on screen; otherwise it opens
/// the card, however it was hidden, and the next call applies.
#[test]
fn apply_opens_a_card_that_is_not_on_screen_and_writes_nothing() {
    type Run = fn(&mut EditorApp);
    let ways: [Run; 3] = [
        |a| super::palette_rows::draft_pick(a, "apply"),
        |a| assert!(a.run("ai.apply")),
        // the Apply button of the badge over the drawing
        |a| {
            super::draft_badge::note(Some(super::draft_badge::Pick::Apply));
            super::draft_badge::run_picked(a);
        },
    ];
    let hidden: [Run; 4] = [
        |_| with(|st| st.open = false),
        |_| with(|st| (st.open, st.tab) = (true, 1)),
        |a| {
            with(|st| st.open = true);
            assert!(a.run(crate::shell::fold::CMD_CLEAN));
        },
        |_| {
            with(|st| {
                st.open = true;
                st.card.apply(super::card::Cmd::Collapse, 0);
            })
        },
    ];
    for (w, apply) in ways.iter().enumerate() {
        for (h, hide) in hidden.iter().enumerate() {
            let mut sh = Shell::new(Lang::En, SIZES[0]);
            connect();
            draft(&mut sh.app);
            hide(&mut sh.app);
            sh.settle();
            assert!(!super::card_on_screen(), "way {w} hidden {h}: the fixture shows the card");
            let before = sh.app.ed.model.op_top().unwrap();
            apply(&mut sh.app);
            // twice before a frame is drawn: still not seen
            apply(&mut sh.app);
            assert_eq!(sh.app.ed.model.op_top().unwrap(), before, "way {w} hidden {h}: an unseen card was applied");
            sh.settle();
            assert!(super::card_on_screen(), "way {w} hidden {h}: the card did not open");
            assert_eq!(walls(&sh.app), 0, "way {w} hidden {h}");
            apply(&mut sh.app);
            assert!(walls(&sh.app) > 0, "way {w} hidden {h}: the card on screen was not applied");
        }
    }
}

/// What one tab shows in one state, for the layout probes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum State {
    /// No connection, nothing to decide.
    Setup,
    Idle,
    /// A real draft waiting.
    Draft,
    /// The draft applied.
    Applied,
    /// The review tab after its checks ran.
    Checked,
}

/// The app on tab `m` in `state`, settled at the first size; `SIZES` resize it.
pub(crate) fn tab_in(lang: Lang, m: AiMode, state: State) -> Shell {
    let mut sh = Shell::new(lang, SIZES[0]);
    if state != State::Setup {
        connect();
    }
    if matches!(state, State::Draft | State::Applied) {
        draft(&mut sh.app);
    }
    sh.app.run(m.command());
    sh.settle();
    match state {
        State::Applied => act(&mut sh.app, Action::Apply),
        State::Checked => act(&mut sh.app, Action::CheckInReview),
        _ => {}
    }
    sh
}

/// Every tab in every state at every size: no control leaves the app window or the screen, no
/// control's text is cut, and the state's own controls are there.
pub(crate) fn contract(lang: Lang) {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // the Build tab is on offer
    let cat = Catalog::new(lang);
    let states = [State::Setup, State::Idle, State::Draft, State::Applied, State::Checked];
    let mut fails: Vec<String> = vec![];
    for m in AiMode::ALL {
        for state in states {
            if state == State::Checked && m != AiMode::Review {
                continue;
            }
            let mut sh = tab_in(lang, m, state);
            for size in SIZES {
                sh.resize(size);
                let mut p = sh.settle();
                // the whole app is drawn: its window is the screen
                p.inner = p.screen;
                let tag = format!("{lang:?} {m:?} {state:?} {}x{}", size.0, size.1);
                let bad = violations(&p, false);
                if !bad.is_empty() {
                    eprintln!("{}", crate::layout_contract::dump(&tag, &p, &bad));
                }
                fails.extend(bad.into_iter().map(|b| format!("{tag}: {b}")));
                let mut want = |ok: bool, what: &str| {
                    if !ok {
                        fails.push(format!("{tag}: no {what}"));
                    }
                };
                // before a connection the panel, not the mode, asks for a model
                let title = if state == State::Setup { "cmd.ai.panel" } else { m.title_key() };
                want(has_text(&p, &cat.t(title)), "title");
                match state {
                    State::Setup => {
                        want(control(&p, &cat.t("ai_modes.setup.connect")).is_some(), "connect");
                    }
                    State::Draft => want(control(&p, &apply_label(&cat)).is_some(), "Apply"),
                    State::Applied if m == AiMode::Build => {
                        let t = cat.t("ai_modes.build.drawings.title");
                        want(has_text(&p, &t), "drawings step");
                    }
                    State::Checked => {
                        want(has_text(&p, &cat.t("ai_modes.review.errors")), "counters");
                    }
                    State::Idle if m == AiMode::Build => {
                        let b = cat.t("ai_modes.build.generate");
                        want(control(&p, &b).is_some(), "generate");
                    }
                    _ => {}
                }
            }
        }
    }
    assert!(fails.is_empty(), "{} faults:\n{}", fails.len(), fails.join("\n"));
}

/// A question asked with no model connected: no settings window opens over the work, the question
/// stays in the chat, the connect card and a line about the kept question stand under it.
#[test]
fn a_question_without_a_model_waits_in_the_chat() {
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar] {
        let cat = Catalog::new(lang);
        let mut sh = Shell::new(lang, SIZES[0]);
        super::ask(&mut sh.app, "How many doors are there?");
        let p = sh.settle();
        with(|st| {
            assert!(!st.settings_open, "{lang:?}: the settings opened by themselves");
            assert!(st.pending.is_some(), "{lang:?}: the question is lost");
        });
        let connect = cat.t("ai.state.no_profile.action");
        let hits = p.controls.iter().filter(|c| c.label == connect).count();
        assert_eq!(hits, 1, "{lang:?}: one button that connects");
        let kept = cat.t("ai.state.no_profile.kept");
        // a wrapped right-to-left line is drawn in another order than its text
        let said = lang == Lang::Ar || p.spans.iter().any(|(s, _)| s.contains(&kept));
        assert!(said, "{lang:?}: nothing says it is kept");
    }
}

#[test]
fn snap_consent_of_a_local_provider_does_not_pass_to_a_remote_one() {
    let mut sh = Shell::new(Lang::En, SIZES[0]);
    let local = fake::profile();
    let mut remote = fake::profile();
    remote.id = "remote".to_string();
    remote.base_url = "https://api.example.com/v1".to_string();
    with(|st| st.profiles = vec![local, remote]);
    let on = || with(|st| st.snapshots.load(std::sync::atomic::Ordering::Relaxed));
    act(&mut sh.app, Action::RestartSession);
    assert!(on(), "unanswered, a local provider keeps pictures on this machine");
    act(&mut sh.app, Action::SetProfile(1));
    assert!(!on(), "the remote provider was never asked about pictures");
}

/// The cases of the card's sentence against the gate the session reads: the one-time answer
/// decides alone; else the project's switch (unset: local providers only) and the answer kept for
/// the address, which only a provider on this computer does without.
#[test]
fn snap_consent_gate_over_project_address_and_one_time_yes() {
    let mut sh = Shell::new(Lang::En, SIZES[0]);
    let local = fake::profile();
    let mut remote = fake::profile();
    remote.id = "remote".to_string();
    remote.base_url = "https://api.example.com/v1".to_string();
    let providers = [local, remote];
    with(|st| st.profiles = providers.to_vec());
    // unset first: a written policy cannot be taken back
    for project in [None, Some(true), Some(false)] {
        if let Some(on) = project {
            sh.app.ed.model.set_ai_policy("egress.snapshots", if on { "1" } else { "0" }).unwrap();
        }
        for (i, p) in providers.iter().enumerate() {
            act(&mut sh.app, Action::SetProfile(i));
            let (key, here) = super::connect::picture_key(p).unwrap();
            for saved in [None, Some(true), Some(false)] {
                for once in [None, Some(true), Some(false)] {
                    sh.app.prefs.ai_pictures.clear();
                    if let Some(a) = saved {
                        sh.app.prefs.ai_pictures.insert(key.clone(), a);
                    }
                    with(|st| st.once_pictures = None);
                    act(&mut sh.app, Action::RestartSession);
                    if let Some(snapshots) = once {
                        with(|st| st.consent = Some("api.example.com".to_string()));
                        act(&mut sh.app, Action::ConsentOnce { snapshots });
                    }
                    let want = once.unwrap_or_else(|| project.unwrap_or(here) && saved.unwrap_or(here));
                    let got = with(|st| st.snapshots.load(std::sync::atomic::Ordering::Relaxed));
                    assert_eq!(got, want, "project {project:?}, local {here}, saved {saved:?}, once {once:?}");
                }
            }
        }
    }
}

/// An app on a project file with pictures `allowed`, and a second connection to that file.
fn app_on_a_file(name: &str, allowed: bool) -> (Shell, ddc_model::Model, std::path::PathBuf) {
    let mut sh = Shell::new(Lang::En, SIZES[0]);
    let dir = std::env::temp_dir().join(format!("ddc_pictures_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("p.ddc");
    let path = file.to_str().unwrap();
    sh.app.ed = crate::editor::Editor::seeded(ddc_model::Model::open(path).unwrap()).unwrap();
    let other = ddc_model::Model::open(path).unwrap();
    other.set_ai_policy("egress.snapshots", if allowed { "1" } else { "0" }).unwrap();
    // the panel meets the new project, then its connection
    sh.pass(vec![]);
    connect();
    picture_frame(&mut sh.app);
    assert_eq!(with(|st| st.snapshots.load(std::sync::atomic::Ordering::Relaxed)), allowed);
    open_talk(&mut sh.app);
    (sh, other, dir)
}

/// The panel's look at the permission in a frame, as `show` does it.
fn picture_frame(app: &mut EditorApp) {
    app.ed.model.keep_reads();
    let mut st = take_panel();
    st.picture_frame(app);
    put_panel(st);
}

/// An open talk on the panel's own picture gate.
fn open_talk(app: &mut EditorApp) {
    let cfg = SessionCfg {
        provider: ScriptedProvider::new(vec![]),
        profile: fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "pictures-withdrawn".to_string(),
        allow_snapshots: with(|st| st.snapshots.clone()),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = ViewCtx { view: "plan".to_string(), level: app.ed.level, units: app.ed.tool.units, ..ViewCtx::default() };
    let mut s = UiSession::start(&app.ed, cfg, view).unwrap();
    assert!(s.wait_idle(&mut app.ed, WAIT), "the session did not open");
    with_session(|x| *x = Some(s));
    with(|st| {
        st.input = "a shelf on this wall".to_string();
        st.pending = Some(("a door".to_string(), ddc_ai::Mode::Propose));
    });
}

fn talk_is_open() -> bool {
    with_session(|s| s.is_some())
}

/// The talk is over, what was typed or waits is kept, and the panel says why, once.
fn assert_ended(app: &mut EditorApp) {
    assert!(!talk_is_open(), "the talk ends with the permission");
    picture_frame(app);
    picture_frame(app);
    with(|st| {
        assert_eq!(st.input, "a shelf on this wall");
        assert_eq!(st.pending.as_ref().map(|p| p.0.as_str()), Some("a door"));
        let said = st.log.iter().filter(|e| matches!(e, super::Entry::Note("ai.pictures.off"))).count();
        assert_eq!(said, 1, "said once");
    });
}

#[test]
fn snap_consent_withdrawn_for_the_address_ends_the_talk() {
    let (mut sh, other, dir) = app_on_a_file("address", true);
    let (key, _) = super::connect::picture_key(&fake::profile()).unwrap();
    act(&mut sh.app, Action::Pictures { key, allow: false });
    assert_ended(&mut sh.app);
    drop((sh, other));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snap_consent_withdrawn_in_another_window_ends_the_talk() {
    let (mut sh, other, dir) = app_on_a_file("window", true);
    picture_frame(&mut sh.app);
    assert!(talk_is_open(), "nothing changed yet");
    other.set_ai_policy("egress.snapshots", "0").unwrap();
    picture_frame(&mut sh.app);
    assert_ended(&mut sh.app);
    drop((sh, other));
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Once" for the chat's address is no saved answer: what is said about an agent, or a yes for the
/// address, takes nothing back.
#[test]
fn snap_consent_once_keeps_the_talk_until_a_no_for_its_address() {
    let mut sh = Shell::new(Lang::En, SIZES[0]);
    let mut remote = fake::profile();
    remote.base_url = "https://api.example.com/v1".to_string();
    let (key, local) = super::connect::picture_key(&remote).unwrap();
    assert!(!local);
    with(|st| {
        st.profiles = vec![remote];
        st.once_pictures = Some((key.clone(), true));
    });
    picture_frame(&mut sh.app);
    open_talk(&mut sh.app);
    let agent = crate::ai::picture_consent::agent_key("some agent");
    for (who, allow) in [(&agent, false), (&agent, true), (&key, true)] {
        act(&mut sh.app, Action::Pictures { key: who.clone(), allow });
        picture_frame(&mut sh.app);
        assert!(talk_is_open(), "{who} {allow}: nothing was taken back");
    }
    act(&mut sh.app, Action::Pictures { key, allow: false });
    assert_ended(&mut sh.app);
}

/// A project that cannot answer for a moment gives no picture away and ends nothing.
#[test]
fn snap_consent_unreadable_project_holds_pictures_and_keeps_the_talk() {
    let (mut sh, other, dir) = app_on_a_file("unread", true);
    let on = || with(|st| st.snapshots.load(std::sync::atomic::Ordering::Relaxed));
    // the profile of the tests runs on this computer, where no answer means yes
    with(|st| st.profiles[0].base_url = "https://api.example.com/v1".to_string());
    let (key, _) = with(|st| super::connect::picture_key(&st.profiles[0])).unwrap();
    act(&mut sh.app, Action::Pictures { key, allow: true });
    picture_frame(&mut sh.app);
    assert!(on() && talk_is_open());
    other.sql().execute_batch("ALTER TABLE ai_policy RENAME TO ai_policy_away").unwrap();
    picture_frame(&mut sh.app);
    assert!(!on(), "nothing can be read, no picture goes");
    assert!(talk_is_open(), "nobody took the permission back");
    other.sql().execute_batch("ALTER TABLE ai_policy_away RENAME TO ai_policy").unwrap();
    picture_frame(&mut sh.app);
    assert!(on() && talk_is_open());
    other.set_ai_policy("egress.snapshots", "0").unwrap();
    picture_frame(&mut sh.app);
    assert_ended(&mut sh.app);
    drop((sh, other));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snap_consent_given_or_another_setting_keeps_the_talk() {
    let (mut sh, other, dir) = app_on_a_file("kept", false);
    let (key, _) = super::connect::picture_key(&fake::profile()).unwrap();
    other.set_ai_policy("egress.snapshots", "1").unwrap();
    picture_frame(&mut sh.app);
    act(&mut sh.app, Action::Pictures { key, allow: true });
    picture_frame(&mut sh.app);
    assert!(with(|st| st.snapshots.load(std::sync::atomic::Ordering::Relaxed)), "pictures are allowed now");
    assert!(talk_is_open(), "a yes ends nothing");
    other.set_ai_policy("audit.keep_text", "1").unwrap();
    picture_frame(&mut sh.app);
    let agent = crate::ai::picture_consent::agent_key("some agent");
    act(&mut sh.app, Action::Pictures { key: agent, allow: false });
    picture_frame(&mut sh.app);
    assert!(talk_is_open(), "another setting and an agent's no end nothing");
    drop((sh, other));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A session whose scripted model draws a wall behind the picture gate `gate`, and that model.
fn withheld(app: &mut EditorApp, name: &str, gate: Arc<AtomicBool>) -> (UiSession, Arc<ScriptedProvider>) {
    let wall = serde_json::json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]});
    let model = ScriptedProvider::new(vec![
        vec![Script::Tool { name: "create_elements".to_string(), args: wall }],
        vec![Script::Text(REPLY.to_string())],
    ]);
    let cfg = SessionCfg {
        provider: model.clone(),
        profile: fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: name.to_string(),
        allow_snapshots: gate,
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = ViewCtx { view: "plan".to_string(), level: app.ed.level, units: app.ed.tool.units, ..ViewCtx::default() };
    let mut s = UiSession::start(&app.ed, cfg, view.clone()).unwrap();
    assert!(s.wait_idle(&mut app.ed, WAIT), "the session did not open");
    s.send_turn(&app.ed, "a wall".to_string(), view, ddc_ai::Mode::Propose).unwrap();
    assert!(s.wait_idle(&mut app.ed, WAIT), "the turn did not finish");
    assert!(s.plan().is_some_and(|p| !p.items.is_empty()), "the wall is in the draft");
    (s, model)
}

/// The panel asks about its own session's pictures only: a provider on the internet without an
/// answer gets the question, and no picture before it.
#[test]
fn snap_consent_question_stays_in_its_own_session() {
    let mut sh = Shell::new(Lang::En, SIZES[0]);
    let mut remote = fake::profile();
    remote.base_url = "https://api.example.com/v1".to_string();
    let (key, _) = super::connect::picture_key(&remote).unwrap();
    sh.app.ed.model.set_ai_policy("egress.snapshots", "1").unwrap();
    sh.app.prefs.ai_pictures.clear();
    with(|st| st.profiles = vec![remote]);
    let asked = |app: &mut EditorApp| {
        picture_frame(app);
        with(|st| (st.open, st.picture_ask.as_ref().map(|a| a.0.clone())))
    };
    let other = withheld(&mut sh.app, "pictures-other", Arc::new(AtomicBool::new(false)));
    assert_eq!(asked(&mut sh.app), (false, None), "another session's picture");
    drop(other);
    let gate = with(|st| st.snapshots.clone());
    assert!(!gate.load(std::sync::atomic::Ordering::Relaxed), "no answer, no pictures");
    let (own, model) = withheld(&mut sh.app, "pictures-own", gate);
    with_session(|x| *x = Some(own));
    assert_eq!(asked(&mut sh.app), (true, Some(key)), "its own session's picture");
    let sent = model.requests();
    let pictures = sent.iter().flat_map(|r| &r.messages).flat_map(|m| &m.parts).filter(|p| match p {
        ddc_ai::Part::Image(_) => true,
        ddc_ai::Part::ToolResult { images, .. } => !images.is_empty(),
        _ => false,
    });
    assert!(sent.len() >= 2, "the model was told what its step made");
    assert_eq!(pictures.count(), 0, "no picture goes out without an answer");
}

/// The question about pictures with a plan waiting: its title, who gets the pictures, the text
/// and both buttons are in view together, in the quick panel and in the Chat tab.
#[test]
fn snap_consent_question_is_whole_in_view_with_its_buttons() {
    let mut fails: Vec<String> = vec![];
    for lang in [Lang::En, Lang::De, Lang::El, Lang::Ar] {
        let cat = Catalog::new(lang);
        let mut sh = Shell::new(lang, SIZES[0]);
        let mut remote = fake::profile();
        remote.base_url = "https://api.example.com/v1".to_string();
        let (key, _) = super::connect::picture_key(&remote).unwrap();
        sh.app.ed.model.set_ai_policy("egress.snapshots", "1").unwrap();
        sh.app.prefs.ai_pictures.clear();
        with(|st| st.profiles = vec![remote]);
        let gate = with(|st| st.snapshots.clone());
        let (own, _) = withheld(&mut sh.app, "pictures-view", gate);
        with_session(|x| *x = Some(own));
        sh.settle();
        let shown = |t: &str| ddc_ui::rtl::display_for(t, lang.is_rtl()).into_owned();
        let (yes, no) = (cat.t("ai.pictures.allow"), cat.t("ai.consent.no"));
        let mut texts = vec![shown(&cat.t("ai.pictures.title")), shown(&key), shown(&yes), shown(&no)];
        if !lang.is_rtl() {
            // a wrapped right-to-left text is drawn in another order; it stands between the others
            texts.push(cat.tf("ai.pictures.body", &[("to", key.as_str())]));
            texts.push(cat.t("ai.pictures.kept"));
        }
        for size in [(1600.0, 1000.0), (1366.0, 768.0), crate::win_geom::MIN] {
            sh.resize(size);
            for cmd in ["ai.panel", AiMode::Chat.command()] {
                let tab = cmd != "ai.panel";
                if tab || modes::current().is_some() {
                    sh.app.run(cmd);
                }
                sh.settle();
                super::kit::probe::take_field();
                let p = sh.settle();
                let input = super::kit::probe::take_field();
                let at = format!("{lang:?} {size:?} {}", if tab { "tab" } else { "quick panel" });
                assert!(with(|st| st.picture_ask.is_some()), "{at}: nothing is asked");
                let screen = p.screen.unwrap();
                for t in &texts {
                    let whole = |l: &&crate::layout_contract::Line| {
                        !l.hidden && l.view.intersect(screen).expand(0.5).contains_rect(l.rect)
                    };
                    let drawn: Vec<_> = p.lines.iter().filter(|l| l.text == *t).collect();
                    if !drawn.iter().any(whole) {
                        let where_: Vec<_> = drawn.iter().map(|l| (l.rect, l.view, l.hidden)).collect();
                        fails.push(format!("{at}: not whole in view: {t:?} {where_:?}"));
                    }
                }
                for b in [&yes, &no] {
                    let view = p.lines.iter().find(|l| l.text == shown(b)).map(|l| l.view.intersect(screen).expand(0.5));
                    let whole = control(&p, b).is_some_and(|c| view.is_some_and(|v| v.contains_rect(c.rect)));
                    let under = std::iter::zip(&p.controls, &p.covered).any(|(c, over)| c.label == *b && *over);
                    if under {
                        fails.push(format!("{at}: something lies over the button {b:?}"));
                    }
                    if !whole {
                        fails.push(format!("{at}: button {b:?} is cut: {:?} in {view:?}", control(&p, b).map(|c| c.rect)));
                    }
                }
                let apply = control(&p, &apply_label(&cat));
                let low = size == crate::win_geom::MIN;
                if !low && input.is_none() {
                    fails.push(format!("{at}: the input waits though the window has room"));
                }
                if !apply.is_some_and(|c| low || !c.clipped_out) {
                    fails.push(format!("{at}: the plan's Apply is out of reach: {:?}", apply.map(|c| c.rect)));
                }
            }
        }
        // the answer brings the input back, also in the smallest window
        super::kit::probe::take_field();
        act(&mut sh.app, Action::Pictures { key, allow: false });
        let p = sh.settle();
        if super::kit::probe::take_field().is_none() || control(&p, &yes).is_some() {
            fails.push(format!("{lang:?}: the answer did not bring the input back"));
        }
    }
    assert!(fails.is_empty(), "{} faults:\n{}", fails.len(), fails.join("\n"));
}

/// The question over a short talk: the input stays, no key and no click beside the answers gives
/// one, and an address of many lines pushes neither itself nor the buttons out of a small window.
#[test]
fn snap_consent_question_leaves_the_input_where_there_is_room() {
    let cat = Catalog::new(Lang::En);
    let mut sh = Shell::new(Lang::En, (1600.0, 1000.0));
    sh.app.prefs.ai_pictures.clear();
    connect();
    with(|st| {
        st.log.push(super::Entry::Assistant(REPLY.to_string()));
        st.open = true;
        assert!(st.card.floating(), "the quick panel is the floating card");
    });
    sh.settle();
    sh.settle();
    let still = sh.ctx.has_requested_repaint();
    let address = "https://api.example.com".to_string();
    with(|st| st.picture_ask = Some((address.clone(), address)));
    sh.settle();
    sh.settle();
    assert!(still || !sh.ctx.has_requested_repaint(), "the open question keeps the window repainting");
    super::kit::probe::take_field();
    let p = sh.settle();
    for t in ["ai.pictures.title", "ai.pictures.allow", "ai.consent.no"].map(|k| cat.t(k)) {
        let whole = p.lines.iter().any(|l| l.text == t && !l.hidden && l.view.expand(0.5).contains_rect(l.rect));
        assert!(whole, "{t:?} is not whole in view");
    }
    assert!(super::kit::probe::take_field().is_some(), "the input is gone though the window has room");
    let open = |sh: &Shell| with(|st| st.picture_ask.is_some()) && sh.app.prefs.ai_pictures.is_empty();
    for key in [egui::Key::Enter, egui::Key::Escape] {
        let press = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        sh.pass(vec![press(true)]);
        sh.pass(vec![press(false)]);
        sh.settle();
        assert!(open(&sh), "{key:?} answered the question");
    }
    sh.click(egui::pos2(800.0, 260.0));
    assert!(open(&sh), "a click beside the window answered the question");
    let long = format!("https://api.example.com/{}", "a-long-part/".repeat(40));
    with(|st| {
        st.open = true;
        st.picture_ask = Some((long.clone(), long.clone()));
    });
    sh.resize(crate::win_geom::MIN);
    sh.settle();
    let p = sh.settle();
    let screen = p.screen.unwrap();
    for t in [long, cat.t("ai.pictures.allow"), cat.t("ai.consent.no")] {
        let whole = |l: &crate::layout_contract::Line| !l.hidden && l.view.intersect(screen).expand(0.5).contains_rect(l.rect);
        let seen: Vec<_> = p.lines.iter().filter(|l| l.text == t).map(|l| (l.rect, l.view, l.hidden)).collect();
        assert!(p.lines.iter().any(|l| l.text == t && whole(l)), "small window: {t:?} is not whole in view {seen:?}");
    }
}

/// An address without a break never widens the question, whatever its length: the window stays on
/// the screen with its text inside and both buttons in view, and nothing is allowed unread.
#[test]
fn snap_consent_question_holds_an_address_of_any_length() {
    let mut fails: Vec<String> = vec![];
    for lang in [Lang::En, Lang::Ar, Lang::He, Lang::Fa, Lang::Ur] {
        let cat = Catalog::new(lang);
        let (yes, no) = (cat.t("ai.pictures.allow"), cat.t("ai.consent.no"));
        let window = egui::Id::new("ddc.ai.pictures.window");
        for size in [(1366.0, 768.0), crate::win_geom::MIN] {
            for name in [40, 300, 2000].map(|n| format!("https://{}", "a".repeat(n))).into_iter().chain(["\u{628}".repeat(64)]) {
                let n = name.chars().count();
                let at = format!("{lang:?} {size:?} {n} characters");
                let mut sh = Shell::new(lang, size);
                sh.app.prefs.ai_pictures.clear();
                connect();
                with(|st| {
                    st.open = true;
                    st.picture_ask = Some((name.clone(), name.clone()));
                });
                sh.settle();
                sh.settle();
                let look = |sh: &mut Shell, end: bool, fails: &mut Vec<String>| {
                    super::kit::probe::take();
                    let p = sh.pass(vec![]);
                    let can = super::kit::probe::take().iter().any(|b| b.label == yes && b.enabled);
                    let screen = p.screen.unwrap();
                    let Some(w) = sh.ctx.memory(|m| m.area_rect(window)) else {
                        fails.push(format!("{at}: no question"));
                        return can;
                    };
                    if !screen.expand(0.5).contains_rect(w) {
                        let own = p.lines.iter().filter(|l| l.top == Some(egui::LayerId::new(egui::Order::Middle, window)));
                        let wide = own.max_by(|a, b| a.rect.width().total_cmp(&b.rect.width())).map(|l| (l.rect, l.rows, l.text.clone()));
                        fails.push(format!("{at}: the window {w:?} leaves the screen, its widest text: {wide:?}"));
                    }
                    let own = egui::LayerId::new(egui::Order::Middle, window);
                    for l in p.lines.iter().filter(|l| l.top == Some(own) && !l.hidden) {
                        if l.rect.left() < w.left() || l.rect.right() > w.right() {
                            fails.push(format!("{at}: text {:?} beside the window {w:?}: {:?}", l.text, l.rect));
                        }
                        let whole = l.view.expand(0.5).contains_rect(l.rect);
                        if can && !end && !whole {
                            fails.push(format!("{at}: allowed with {:?} out of view", l.text));
                        }
                    }
                    for b in [&yes, &no] {
                        if !control(&p, b).is_some_and(|c| !c.clipped_out && w.intersect(screen).expand(0.5).contains_rect(c.rect)) {
                            fails.push(format!("{at}: the button {b:?} is not in view"));
                        }
                    }
                    can
                };
                let can = look(&mut sh, false, &mut fails);
                if n < 1000 && !can {
                    fails.push(format!("{at}: an address of this length has to scroll"));
                }
                if !can {
                    let Some(w) = sh.ctx.memory(|m| m.area_rect(window)) else { continue };
                    sh.pass(vec![egui::Event::PointerMoved(w.center())]);
                    for _ in 0..30 {
                        sh.pass(vec![egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -400.0),
                            modifiers: egui::Modifiers::NONE,
                        }]);
                    }
                    sh.settle();
                    if !look(&mut sh, true, &mut fails) {
                        fails.push(format!("{at}: read to its end and still not allowed"));
                    }
                }
            }
        }
    }
    assert!(fails.is_empty(), "{} faults:\n{}", fails.len(), fails.join("\n"));
}

/// A line wider than the question is cut at its sides: nothing is allowed while it is.
#[test]
fn snap_consent_question_allows_nothing_cut_at_a_side() {
    // one row of the widest Arabic sign: no scrolling, and wider than the window unless it wraps
    let name = "\u{FDFD}".repeat(24);
    let mut sh = Shell::new(Lang::Ar, (1366.0, 768.0));
    sh.app.prefs.ai_pictures.clear();
    connect();
    with(|st| {
        st.open = true;
        st.picture_ask = Some((name.clone(), name.clone()));
    });
    sh.settle();
    sh.settle();
    super::kit::probe::take();
    let p = sh.pass(vec![]);
    let yes = Catalog::new(Lang::Ar).t("ai.pictures.allow");
    let can = super::kit::probe::take().iter().any(|b| b.label == yes && b.enabled);
    let own = egui::LayerId::new(egui::Order::Middle, egui::Id::new("ddc.ai.pictures.window"));
    let lines: Vec<_> = p.lines.iter().filter(|l| l.top == Some(own) && !l.hidden).collect();
    assert!(!lines.is_empty(), "no question");
    let cut: Vec<_> = lines.iter().filter(|l| l.rect.left() < l.view.left() - 0.5 || l.rect.right() > l.view.right() + 0.5).map(|l| (l.rect, l.view)).collect();
    assert!(!can || cut.is_empty(), "allowed with text cut at a side: {cut:?}");
}

/// At the sizes we support every line wraps inside the question, so "Allow" can be reached.
#[test]
fn snap_consent_question_allow_is_reached_at_every_supported_size() {
    let mut fails: Vec<String> = vec![];
    for lang in [Lang::En, Lang::De, Lang::Ar] {
        let cat = Catalog::new(lang);
        for size in [(800.0, 520.0), (1366.0, 768.0)] {
            for name in [format!("https://{}", "a".repeat(300)), "\u{FDFD}".repeat(24)] {
                let at = format!("{lang:?} {size:?} {} characters", name.chars().count());
                let mut sh = Shell::new(lang, size);
                sh.app.prefs.ai_pictures.clear();
                connect();
                with(|st| {
                    st.open = true;
                    st.picture_ask = Some((name.clone(), name.clone()));
                });
                sh.settle();
                let window = egui::Id::new("ddc.ai.pictures.window");
                let Some(w) = sh.ctx.memory(|m| m.area_rect(window)) else {
                    fails.push(format!("{at}: no question"));
                    continue;
                };
                sh.pass(vec![egui::Event::PointerMoved(w.center())]);
                for _ in 0..40 {
                    sh.pass(vec![egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -400.0),
                        modifiers: egui::Modifiers::NONE,
                    }]);
                }
                sh.settle();
                super::kit::probe::take();
                sh.pass(vec![]);
                let yes = cat.t("ai.pictures.allow");
                if !super::kit::probe::take().iter().any(|b| b.label == yes && b.enabled) {
                    fails.push(format!("{at}: read to its end and Allow is not reached"));
                }
            }
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// Only "Allow" waits until a text that scrolls is read: "No" never does, and a window with
/// room for the whole text frees it again.
#[test]
fn snap_consent_question_waits_only_while_there_is_more_to_read() {
    for lang in [Lang::En, Lang::Ar] {
        let cat = Catalog::new(lang);
        let mut sh = Shell::new(lang, crate::win_geom::MIN);
        sh.app.prefs.ai_pictures.clear();
        connect();
        let name = format!("https://{}", "a".repeat(if lang == Lang::En { 700 } else { 1300 }));
        with(|st| {
            st.open = true;
            st.picture_ask = Some((name.clone(), name));
        });
        for (size, free) in [(crate::win_geom::MIN, false), ((1600.0, 1000.0), true), (crate::win_geom::MIN, false), ((1920.0, 1080.0), true)] {
            sh.resize(size);
            sh.settle();
            sh.settle();
            super::kit::probe::take();
            sh.pass(vec![]);
            let seen = super::kit::probe::take();
            let on = |k: &str| seen.iter().rev().find(|b| b.label == cat.t(k)).map(|b| b.enabled);
            assert_eq!(on("ai.pictures.allow"), Some(free), "{lang:?} {size:?}: Allow");
            assert_eq!(on("ai.consent.no"), Some(true), "{lang:?} {size:?}: No");
        }
    }
}

/// The next address is read from its start, however far the one before it was scrolled.
#[test]
fn snap_consent_question_starts_the_next_address_at_its_top() {
    let cat = Catalog::new(Lang::En);
    let mut sh = Shell::new(Lang::En, crate::win_geom::MIN);
    sh.app.prefs.ai_pictures.clear();
    connect();
    let allowed = |sh: &mut Shell| {
        sh.settle();
        super::kit::probe::take();
        sh.pass(vec![]);
        super::kit::probe::take().iter().any(|b| b.label == cat.t("ai.pictures.allow") && b.enabled)
    };
    let ask = |host: &str| {
        let name = format!("https://{host}{}", "a".repeat(700));
        with(|st| {
            st.open = true;
            st.picture_ask = Some((name.clone(), name));
        });
    };
    ask("one");
    sh.settle();
    assert!(!allowed(&mut sh), "nothing is read yet");
    let w = sh.ctx.memory(|m| m.area_rect(egui::Id::new("ddc.ai.pictures.window"))).unwrap();
    sh.pass(vec![egui::Event::PointerMoved(w.center())]);
    for _ in 0..20 {
        sh.pass(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    assert!(allowed(&mut sh), "read to its end");
    ask("two");
    assert!(!allowed(&mut sh), "the next address was not read");
}

/// Messages never lie over the question: with no room beside it they wait for the answer, no
/// older for the wait, and show then.
#[test]
fn snap_consent_question_is_not_covered_by_messages() {
    let cat = Catalog::new(Lang::En);
    let mut sh = Shell::new(Lang::En, crate::win_geom::MIN);
    sh.app.prefs.ai_pictures.clear();
    connect();
    let long = format!("https://api.example.com/{}", "a-long-part/".repeat(40));
    let texts = ["The first message", "The second message"];
    for (address, waits) in [("https://api.example.com".to_string(), false), (long, true)] {
        with(|st| {
            st.open = true;
            st.picture_ask = Some((address.clone(), address.clone()));
        });
        sh.settle();
        sh.settle();
        sh.app.sh.toasts.live.clear();
        for t in &texts[..if waits { 2 } else { 1 }] {
            sh.app.sh.toasts.push(ddc_ui::notify::Level::Info, *t, None);
        }
        for _ in 0..4 {
            let p = sh.settle();
            for t in [address.clone(), cat.t("ai.pictures.allow"), cat.t("ai.consent.no")] {
                assert!(p.lines.iter().any(|l| l.text == t && !l.hidden), "waits {waits}: {t:?} is covered");
            }
            for b in ["ai.pictures.allow", "ai.consent.no"].map(|k| cat.t(k)) {
                let over = std::iter::zip(&p.controls, &p.covered).any(|(c, over)| c.label == b && *over);
                assert!(!over, "waits {waits}: a message lies over {b:?}");
            }
            assert_eq!(has_text(&p, texts[0]), !waits, "waits {waits}: the message");
        }
        act(&mut sh.app, Action::Pictures { key: address, allow: false });
        let p = sh.settle();
        assert!(control(&p, &cat.t("ai.pictures.allow")).is_none(), "the answer closes the question");
        assert!(has_text(&p, texts[0]), "waits {waits}: the message is lost");
    }
}

/// An error never waits for the answer: with room it stands beside the question, without room it
/// goes first and the question comes back when it is closed. No answer is given meanwhile.
#[test]
fn snap_consent_question_never_holds_an_error_back() {
    let cat = Catalog::new(Lang::En);
    let long = format!("https://api.example.com/{}", "a-long-part/".repeat(40));
    let error = "The first error";
    for (size, room) in [((1366.0, 768.0), true), (crate::win_geom::MIN, false)] {
        let mut sh = Shell::new(Lang::En, size);
        sh.app.prefs.ai_pictures.clear();
        connect();
        with(|st| {
            st.open = true;
            st.picture_ask = Some((long.clone(), long.clone()));
        });
        sh.settle();
        sh.settle();
        sh.app.sh.toasts.live.clear();
        for t in [error, "The second error"] {
            sh.app.sh.toasts.push(ddc_ui::notify::Level::Error, t, None);
        }
        for _ in 0..4 {
            let p = sh.settle();
            assert!(p.lines.iter().any(|l| l.text == error && !l.hidden), "{size:?}: the error waits");
            assert_eq!(control(&p, &cat.t("ai.pictures.allow")).is_some(), room, "{size:?}: the question");
            assert!(with(|st| st.picture_ask.is_some()), "{size:?}: answered by itself");
        }
        sh.app.sh.toasts.live.clear();
        let p = sh.settle();
        assert_eq!(control(&p, &cat.t("ai.pictures.allow")).is_some(), room, "{size:?}: back under a second click");
        for _ in 0..40 {
            sh.pass(vec![]);
        }
        let p = sh.settle();
        assert!(control(&p, &cat.t("ai.pictures.allow")).is_some(), "{size:?}: the question is lost");
        assert!(sh.app.prefs.ai_pictures.is_empty(), "{size:?}: an answer is stored");
    }
}

/// The quick panel asked for from an AI tab opens every time, not only the first: the layout the
/// mode under the tab kept does not close it again. A panel the person closed stays closed.
#[test]
fn the_quick_panel_opens_from_a_tab_every_time() {
    for size in [SIZES[1], crate::win_geom::MIN] {
        let mut sh = Shell::new(Lang::En, size);
        connect();
        sh.settle();
        for n in 0..3 {
            sh.app.run(AiMode::Chat.command());
            sh.settle();
            assert_eq!(modes::current(), Some(AiMode::Chat));
            sh.app.run("ai.panel");
            for _ in 0..3 {
                sh.settle();
                assert_eq!(modes::current(), None);
                assert!(with(|st| st.docked()) && sh.app.prefs.ai_panel_open, "{size:?}, time {n}: the panel is closed");
                assert!(super::panel_shown(), "{size:?}, time {n}: the panel is folded");
            }
        }
        sh.app.run("ai.panel");
        sh.settle();
        assert!(!with(|st| st.open), "{size:?}: the command closes it from the model");
        sh.app.run(AiMode::Chat.command());
        sh.settle();
        modes::leave();
        sh.settle();
        assert!(!with(|st| st.open), "{size:?}: another view opened a panel the person closed");
    }
}

/// Another window in the middle of the screen is answered first: the question waits under no
/// window and over none, gives no answer meanwhile, and comes when the other one is closed.
#[test]
fn snap_consent_question_waits_for_another_window() {
    let cat = Catalog::new(Lang::En);
    let mut sh = Shell::new(Lang::En, (1366.0, 768.0));
    sh.app.prefs.ai_pictures.clear();
    connect();
    let address = "https://api.example.com".to_string();
    with(|st| {
        st.open = true;
        st.picture_ask = Some((address.clone(), address));
    });
    let allow = cat.t("ai.pictures.allow");
    let p = sh.settle();
    assert!(control(&p, &allow).is_some(), "nothing is asked");
    with(|st| st.settings_open = true);
    let p = sh.settle();
    assert!(has_text(&p, &cat.t("cmd.ai.settings")), "the settings window is not drawn");
    assert!(control(&p, &allow).is_none(), "the question lies with another window");
    assert!(with(|st| st.picture_ask.is_some()) && sh.app.prefs.ai_pictures.is_empty(), "no answer was given");
    with(|st| st.settings_open = false);
    sh.settle();
    let p = sh.settle();
    assert!(control(&p, &allow).is_some(), "the question does not come back");
}

/// The question comes up while a turn runs: a click can still stop the turn in the smallest
/// window, where the question may lie over the chat's own Stop.
#[test]
fn snap_consent_question_leaves_a_stop_while_a_turn_runs() {
    let cat = Catalog::new(Lang::De);
    let mut sh = Shell::new(Lang::De, crate::win_geom::MIN);
    super::demo::seed(&mut sh.app, "stream").unwrap();
    sh.app.prefs.ai_pictures.clear();
    let address = "https://api.example.com".to_string();
    with(|st| st.picture_ask = Some((address.clone(), address)));
    for cmd in ["ai.panel", AiMode::Chat.command()] {
        let tab = cmd != "ai.panel";
        if tab {
            sh.app.run(cmd);
        }
        sh.settle();
        let p = sh.settle();
        assert_eq!(with_session(|s| s.as_ref().map(|s| s.is_busy())), Some(true), "{cmd}: the turn runs");
        assert!(control(&p, &cat.t("ai.pictures.allow")).is_some(), "{cmd}: nothing is asked");
        let stops = ["ai.common.stop", "ai.stream.stop"].map(|k| cat.t(k));
        // a Stop that lies under the question is none; the round button beside the input draws no word
        let screen = p.screen.unwrap();
        let free = std::iter::zip(&p.controls, &p.covered)
            .any(|(c, under)| stops.contains(&c.label) && !under && !c.clipped_out && screen.contains_rect(c.rect));
        assert!(free, "{cmd}: no Stop in view");
    }
}

/// A picture held back before the permission came, or beside a provider on this computer, opens
/// no question and no panel, and the talk stays in view.
#[test]
fn snap_consent_question_is_not_asked_where_pictures_are_allowed() {
    let mut sh = Shell::new(Lang::En, SIZES[0]);
    sh.app.prefs.ai_pictures.clear();
    connect();
    let (own, _) = withheld(&mut sh.app, "pictures-allowed", Arc::new(AtomicBool::new(false)));
    with_session(|x| *x = Some(own));
    sh.settle();
    assert!(with(|st| st.snapshots.load(std::sync::atomic::Ordering::Relaxed)), "a local provider needs no answer");
    assert!(with(|st| !st.open && st.picture_ask.is_none()), "the panel opened to ask what needs no answer");
    sh.app.run(AiMode::Chat.command());
    let p = sh.settle();
    assert!(has_text(&p, REPLY), "the talk is not shown");
}

/// Set for the process that shows the popup: what it tells is one per process, and the other
/// tests of this program run without it.
const POPUP_ALONE: &str = "DDC_TEST_POPUP_BESIDE_QUESTION";

/// The question never lies over the plan card's own Apply, on an AI tab or beside the panel.
#[test]
fn snap_consent_question_keeps_off_the_plan_apply() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // the scripted model calls the generator
    let mut fails: Vec<String> = vec![];
    for lang in [Lang::En, Lang::Ar] {
        for cmd in [AiMode::Chat.command(), "ai.panel"] {
            let cat = Catalog::new(lang);
            let mut sh = Shell::new(lang, (1366.0, 768.0));
            sh.app.prefs.ai_pictures.clear();
            connect();
            draft(&mut sh.app);
            sh.app.run(cmd);
            sh.settle();
            let name = "https://api.example.com".to_string();
            with(|st| st.picture_ask = Some((name.clone(), name.clone())));
            for _ in 0..3 {
                sh.settle();
            }
            let p = sh.settle();
            let at = format!("{lang:?} {cmd}");
            let Some(w) = sh.ctx.memory(|m| m.area_rect(egui::Id::new("ddc.ai.pictures.window"))) else {
                fails.push(format!("{at}: no question"));
                continue;
            };
            match control(&p, &apply_label(&cat)) {
                Some(c) if !w.intersects(c.rect) => {}
                c => fails.push(format!("{at}: Apply {:?} under the question {w:?}", c.map(|c| c.rect))),
            }
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// The question does not jump from under the pointer, nor while a button is held: it moves after.
#[test]
fn snap_consent_question_moves_only_with_the_hand_away() {
    let _on = ddc_ai::toolset::generator_tools_scope(true); // the scripted model calls the generator
    let button = |pressed| egui::Event::PointerButton {
        pos: egui::pos2(2.0, 766.0),
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut fails: Vec<String> = vec![];
    for held in [false, true] {
        let mut covered = 0;
        for lang in [Lang::En, Lang::Ar] {
            for cmd in [AiMode::Chat.command(), "ai.panel"] {
                let cat = Catalog::new(lang);
                let mut sh = Shell::new(lang, (1366.0, 768.0));
                sh.app.prefs.ai_pictures.clear();
                connect();
                draft(&mut sh.app);
                sh.app.run(cmd);
                sh.settle();
                if held {
                    sh.pass(vec![egui::Event::PointerMoved(egui::pos2(2.0, 766.0))]);
                    sh.pass(vec![button(true)]);
                } else {
                    sh.pass(vec![egui::Event::PointerMoved(egui::pos2(683.0, 384.0))]);
                }
                let name = "https://api.example.com".to_string();
                with(|st| st.picture_ask = Some((name.clone(), name.clone())));
                let on_apply = |sh: &mut Shell| {
                    sh.settle();
                    let p = sh.settle();
                    let w = sh.ctx.memory(|m| m.area_rect(egui::Id::new("ddc.ai.pictures.window")));
                    w.zip(control(&p, &apply_label(&cat))).is_some_and(|(w, c)| w.intersects(c.rect))
                };
                if !on_apply(&mut sh) {
                    continue;
                }
                covered += 1;
                sh.pass(vec![if held { button(false) } else { egui::Event::PointerGone }]);
                if on_apply(&mut sh) {
                    fails.push(format!("{lang:?} {cmd} held {held}: still over Apply"));
                }
            }
        }
        if covered == 0 {
            fails.push(format!("held {held}: the question never waited over Apply"));
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// The popup of a newer version never lies over the question: it stands beside it or waits, both
/// answers can be clicked, and it is there after either of them.
#[test]
fn snap_consent_question_and_the_update_popup_keep_apart() {
    if std::env::var_os(POPUP_ALONE).is_some() {
        return popup_beside_the_question();
    }
    let name = format!("{}::snap_consent_question_and_the_update_popup_keep_apart", module_path!().split_once("::").unwrap().1);
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name.as_str(), "--nocapture"])
        .env(POPUP_ALONE, "1")
        .output()
        .unwrap();
    let (said, err) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    println!("{said}");
    assert!(out.status.success() && said.contains("1 passed"), "{said}\n{err}");
}

/// The popup as the last frame drew it.
fn popup_drawn(sh: &Shell, p: &Probe) -> Option<egui::Rect> {
    let id = egui::Id::new("ddc.toasts");
    let live = sh.app.sh.toasts.live.iter().any(crate::update::is_popup);
    let seen = p.lines.iter().any(|l| l.top.is_some_and(|t| t.id == id));
    (live && seen).then(|| sh.ctx.memory(|m| m.area_rect(id))).flatten()
}

fn popup_beside_the_question() {
    let window = egui::Id::new("ddc.ai.pictures.window");
    let mut fails: Vec<String> = vec![];
    for lang in [Lang::En, Lang::Ar] {
        let cat = Catalog::new(lang);
        let (yes, no) = (cat.t("ai.pictures.allow"), cat.t("ai.consent.no"));
        for size in [(1366.0, 768.0), crate::win_geom::MIN] {
            let mut beside = 0;
            for (i, n) in [20, 200, 300, 400, 500, 600, 700, 2000].into_iter().enumerate() {
                for allow in [true, false] {
                    let at = format!("{lang:?} {size:?} {n} characters, {}", if allow { "Allow" } else { "No" });
                    let name = format!("https://{}", "a".repeat(n));
                    crate::update::demo_reset();
                    let mut sh = Shell::new(lang, size);
                    sh.app.prefs.ai_pictures.clear();
                    connect();
                    with(|st| st.open = true);
                    let ask = || with(|st| st.picture_ask = Some((name.clone(), name.clone())));
                    // either of them may be there first
                    if i % 2 == 0 {
                        crate::update::demo(&mut sh.app, "toast").unwrap();
                        sh.settle();
                        ask();
                    } else {
                        ask();
                        sh.settle();
                        crate::update::demo(&mut sh.app, "toast").unwrap();
                    }
                    sh.settle();
                    let mut stood = None;
                    for f in 0..12 {
                        let p = sh.pass(vec![]);
                        let screen = p.screen.unwrap();
                        let Some(w) = sh.ctx.memory(|m| m.area_rect(window)).filter(|_| control(&p, &no).is_some()) else {
                            fails.push(format!("{at}, frame {f}: no question"));
                            continue;
                        };
                        let popup = popup_drawn(&sh, &p);
                        if let Some(r) = popup.filter(|r| r.intersects(w)) {
                            fails.push(format!("{at}, frame {f}: the popup {r:?} lies over the question {w:?}"));
                        }
                        for b in [&yes, &no] {
                            let free = std::iter::zip(&p.controls, &p.covered)
                                .any(|(c, over)| c.label == *b && !over && !c.clipped_out && screen.contains_rect(c.rect));
                            if !free {
                                fails.push(format!("{at}, frame {f}: the button {b:?} is not free, popup {popup:?}"));
                            }
                        }
                        if f > 0 && popup.is_some() != stood.is_some() {
                            fails.push(format!("{at}, frame {f}: the popup comes and goes"));
                        }
                        stood = popup;
                    }
                    beside += usize::from(stood.is_some());
                    println!("{at}: question {:?}, popup {stood:?}", sh.ctx.memory(|m| m.area_rect(window)));
                    if allow {
                        // a long address is read to its end first
                        let w = sh.ctx.memory(|m| m.area_rect(window)).unwrap();
                        sh.pass(vec![egui::Event::PointerMoved(w.center())]);
                        for _ in 0..30 {
                            sh.pass(vec![egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, -400.0),
                                modifiers: egui::Modifiers::NONE,
                            }]);
                        }
                    }
                    let p = sh.settle();
                    let Some(c) = control(&p, if allow { &yes } else { &no }).map(|c| c.rect.center()) else {
                        fails.push(format!("{at}: nothing to click"));
                        continue;
                    };
                    sh.click(c);
                    let given = sh.app.prefs.ai_pictures.get(&name).copied();
                    if given != Some(allow) || with(|st| st.picture_ask.is_some()) {
                        fails.push(format!("{at}: the click gave {given:?}"));
                    }
                    sh.settle();
                    let p = sh.settle();
                    if popup_drawn(&sh, &p).is_none() {
                        fails.push(format!("{at}: the popup is not back after the answer"));
                    }
                }
            }
            println!("{lang:?} {size:?}: beside the question in {beside} of 16");
            if size.0 > 1000.0 && beside == 0 {
                fails.push(format!("{lang:?} {size:?}: room beside the question, and the popup never stands there"));
            }
        }
    }
    crate::update::demo_reset();
    assert!(fails.is_empty(), "{} faults:\n{}", fails.len(), fails.join("\n"));
}

/// The preview beside a tab decides whether 3D is on screen, not the view the tab opened over.
#[test]
fn a_pick_in_3d_counts_only_while_the_preview_of_a_tab_shows_3d() {
    use crate::edit3d::pick::{Cat, Target};
    use crate::view_cmds::{sel_3d, shows_3d};
    let picked = |sh: &mut Shell| {
        sh.app.view.e3.sel = vec![Target::new(Cat::Wall, 7)];
        let n = sel_3d(&sh.app).len();
        sh.app.view.e3.sel.clear();
        n
    };
    let show = |sh: &mut Shell, p: modes::Preview| {
        with(|st| st.modes.preview = p);
        sh.settle();
        assert_eq!(modes::current(), Some(AiMode::Chat));
    };
    let mut sh = Shell::new(Lang::En, SIZES[2]);
    for base_3d in [true, false] {
        modes::leave();
        sh.app.view3d = base_3d;
        sh.settle();
        assert_eq!(picked(&mut sh), usize::from(base_3d), "no tab, 3D {base_3d}");
        assert!(sh.app.run(AiMode::Chat.command()));
        show(&mut sh, modes::Preview::Plan);
        assert_eq!(picked(&mut sh), 0, "the plan beside the chat, 3D under it {base_3d}");
        show(&mut sh, modes::Preview::D3);
        assert_eq!(picked(&mut sh), 1, "3D beside the chat, 3D under it {base_3d}");
    }
    // too narrow for a preview: only the work column is drawn
    sh.resize((900.0, 700.0));
    sh.settle();
    assert_eq!(modes::current(), Some(AiMode::Chat));
    assert!(!shows_3d(&sh.app));
    sh.resize(SIZES[2]);
    sh.settle();
    assert!(shows_3d(&sh.app));
}
