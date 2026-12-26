// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's tool calls report through the shared progress reporter, as a file job does:
//! the worker enters the tool's stage when a call starts and leaves it when the call ends; a
//! tool that counts its work (sheets, levels, elements) counts into [`current`]. The status bar
//! and the task card show a call that runs past the calm delay; Cancel stops the turn.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use web_time::Instant;

use crate::jobs::{JobView, Progress, Watch};
use crate::shell::EditorApp;

pub const STAGES: &[&str] = &["job.stage.ai_tool"];

/// The call running now, shared by a session's worker and its UI side.
pub type Slot = Arc<Calls>;

/// The running call and how long the session's calls took.
#[derive(Default)]
pub struct Calls {
    now: Mutex<Option<Watch>>,
    times: Mutex<Times>,
    /// Plans after which the next layout of services ends as if its time were over.
    plans: Mutex<Option<usize>>,
}

impl Calls {
    pub(super) fn lock(&self) -> std::sync::LockResult<std::sync::MutexGuard<'_, Option<Watch>>> {
        self.now.lock()
    }
}

#[derive(Default)]
struct Times {
    running: Option<(String, String, Instant, Duration)>,
    tools: BTreeMap<String, ToolTime>,
    log: Vec<CallTime>,
}

/// One finished call: its time next to the limit it had.
#[derive(Clone, Debug, PartialEq)]
pub struct CallTime {
    pub tool: String,
    pub took: Duration,
    pub limit: Duration,
    /// It did no work: a refusal, a Cancel or a stop by its time.
    pub refused: bool,
}

impl CallTime {
    /// `connect_members 118.2 s of 120 s, 1.8 s to spare`.
    pub fn line(&self) -> String {
        let (took, limit) = (self.took.as_secs_f64(), self.limit.as_secs_f64());
        let room = match limit - took {
            m if m >= 0.0 => format!("{m:.1} s to spare"),
            m => format!("{:.1} s past it", -m),
        };
        let end = if self.refused { ", refused or stopped" } else { "" };
        format!("{} {took:.1} s of {limit:.0} s, {room}{end}", self.tool)
    }
}

/// Finished calls kept per session, the oldest go first.
const LOG_KEPT: usize = 500;
/// A call that used this share of its limit is told on stderr by a test run.
const TOLD: u32 = 10;

/// The finished calls of this session in order.
pub fn log(slot: &Slot) -> Vec<CallTime> {
    slot.times.lock().map(|t| t.log.clone()).unwrap_or_default()
}

static TELL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(cfg!(test));

/// A test run says on stderr which calls came near their limits, so a red run explains itself.
pub fn tell_times() {
    TELL.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// What is left of the running call's limit, and the limit.
pub fn time_left(slot: &Slot) -> Option<(Duration, Duration)> {
    let t = slot.times.lock().ok()?;
    t.running.as_ref().map(|r| (r.3.saturating_sub(r.2.elapsed()), r.3))
}

/// How long one tool took in a session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolTime {
    pub calls: u32,
    pub total: Duration,
    pub longest: Duration,
    /// The start of the arguments of the longest call.
    pub args: String,
    /// Time in all of the calls that did no work: a refusal, a Cancel or a stop by its time.
    pub refused: Duration,
}

/// The start of a call's arguments, kept with its time.
const ARGS_KEPT: usize = 400;

/// What the running call was given, for the time table.
pub fn note_args(slot: &Slot, args: &serde_json::Value) {
    if let Ok(mut t) = slot.times.lock() {
        if let Some(r) = t.running.as_mut() {
            r.1 = args.to_string().chars().take(ARGS_KEPT).collect();
        }
    }
}

/// Time per tool in this session.
pub fn times(slot: &Slot) -> BTreeMap<String, ToolTime> {
    slot.times.lock().map(|t| t.tools.clone()).unwrap_or_default()
}

/// A test cannot wait for a clock: the next `layout_services` ends after `plans` routing plans,
/// the later ones of the session when they are done.
pub fn end_layout_after(slot: &Slot, plans: usize) {
    if let Ok(mut p) = slot.plans.lock() {
        *p = Some(plans);
    }
}

pub(super) fn layout_plans(slot: &Slot) -> Option<usize> {
    let mut p = slot.plans.lock().ok()?;
    p.is_some().then(|| p.replace(usize::MAX)).flatten()
}

/// The time box of a call: [`time_of`], or that of a big tool where a test ends the layout itself.
pub(super) fn box_of(slot: &Slot, tool: &str) -> Duration {
    let by_plans = tool == "layout_services" && slot.plans.lock().is_ok_and(|p| p.is_some());
    if by_plans { CALL_MAX_BIG } else { time_of(tool) }
}

/// The running call with its time so far: what a turn that does not end waits for.
pub fn running(slot: &Slot) -> Option<(String, Duration, String)> {
    let t = slot.times.lock().ok()?;
    t.running.as_ref().map(|(n, a, t0, _)| (n.clone(), t0.elapsed(), a.clone()))
}

/// A tool call starts on the worker: the reporter it may count into.
pub fn begin(slot: &Slot, tool: &str) -> Arc<Progress> {
    let p = Progress::new();
    p.phase("job.stage.ai_tool", 0.0, 1.0);
    p.set_detail(tool);
    if let Ok(mut g) = slot.lock() {
        *g = Some(Watch::new("job.title.ai", p.clone()));
    }
    let limit = box_of(slot, tool);
    if let Ok(mut t) = slot.times.lock() {
        t.running = Some((tool.to_string(), String::new(), Instant::now(), limit));
    }
    p
}

#[cfg(test)]
type BeforeEnd = Box<dyn FnOnce(&ddc_geom::cancel::Token, &Progress)>;

#[cfg(test)]
thread_local! {
    static BEFORE_END: std::cell::RefCell<Option<BeforeEnd>> = const { std::cell::RefCell::new(None) };
}

/// Test hook: `f` runs once, after the work of the next call on this thread and before its end.
#[cfg(test)]
pub fn before_end(f: BeforeEnd) {
    BEFORE_END.with(|h| *h.borrow_mut() = Some(f));
}

#[cfg(test)]
pub fn run_before_end(tok: &ddc_geom::cancel::Token, ctl: &Progress) {
    if let Some(f) = BEFORE_END.with(|h| h.borrow_mut().take()) {
        f(tok, ctl);
    }
}

/// A call longer than this is stopped: the turn goes on with the reason, the draft stays (#57).
pub const CALL_MAX: Duration = ddc_ai::limits::TOOL_TIME.dur();
/// The same for [`BIG`] tools.
pub const CALL_MAX_BIG: Duration = ddc_ai::limits::TOOL_TIME_BIG.dur();

/// Tools whose honest work is a whole building, a project, a set of files or a new draft of
/// every item of the plan.
const BIG: &[&str] = &[
    "author_scene", "check_ids", "check_layout", "clash", "compare_variants", "compare_versions", "create_drawing_set",
    "create_elements", "create_geometry", "create_views", "deliver_project", "design_plant", "drop_item", "export_dwg",
    "export_ids_report", "generate_block", "generate_options", "generate_project", "ids_to_issues", "norms_check", "plan_station",
    "render_3d", "repeat_storey", "replan_items", "restore_version", "revise_project", "save_version", "route_mep", "run_checks", "run_generator", "run_modal_analysis", "run_script",
];

thread_local! {
    static HERE: std::cell::RefCell<Option<(Arc<Progress>, String)>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` as the work of the `tool` call that counts into `ctl`: [`step`] reaches it from
/// code that has no session at hand.
pub fn counting<R>(ctl: &Arc<Progress>, tool: &str, f: impl FnOnce() -> R) -> R {
    struct Back(Option<(Arc<Progress>, String)>);
    impl Drop for Back {
        fn drop(&mut self) {
            HERE.with(|h| *h.borrow_mut() = self.0.take());
        }
    }
    let _back = Back(HERE.with(|h| h.borrow_mut().replace((ctl.clone(), tool.to_string()))));
    f()
}

/// The running call is at `done` of `total` in `phase` (a catalog key); nothing outside a call.
pub fn step(phase: &str, done: usize, total: usize) {
    HERE.with(|h| {
        if let Some((p, tool)) = h.borrow().as_ref() {
            p.set_detail(&format!("{tool}|{phase}"));
            p.set_total(total as u64);
            p.set(done as u64);
        }
    });
}

/// The time one call of `tool` may take.
pub fn time_of(tool: &str) -> Duration {
    match BIG.contains(&tool) {
        true => CALL_MAX_BIG,
        false => CALL_MAX,
    }
}

/// Cancels `tok` once `after` has passed, unless [`TimeBox::stop`] came first.
pub struct TimeBox {
    done: std::sync::mpsc::Sender<()>,
    fired: Arc<std::sync::atomic::AtomicBool>,
}

impl TimeBox {
    /// The step is over; `true` when the time box had stopped it.
    pub fn stop(self) -> bool {
        let _ = self.done.send(());
        self.fired.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// `None` where there are no threads (browser build): the task card's Cancel stays.
pub fn time_box(tok: &ddc_geom::cancel::Token, after: Duration) -> Option<TimeBox> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let (done, rx) = std::sync::mpsc::channel::<()>();
    let fired = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (t, f) = (tok.clone(), fired.clone());
    crate::jobs::spawn_guarded(
        "ai-step-time-box",
        move || {
            if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(after) {
                f.store(true, std::sync::atomic::Ordering::Relaxed);
                t.expire();
            }
        },
        |_| {},
    )
    .ok()?;
    Some(TimeBox { done, fired })
}

/// What the model is told when the time box stopped a call; plants point at the Tree family.
pub fn time_box_text(tool: &str) -> String {
    let split = match tool {
        "connect_members" => "Call it in parts: one `level` at a time, or a list of `members`.".to_string(),
        _ => format!("Split the work into smaller calls with simpler shapes. {PLANT_HINT}"),
    };
    format!(
        "{tool} was stopped after {} minutes on this computer: the step is too heavy (too many or too \
         detailed solids). Nothing of this call is in the draft; the draft before it is kept. {split}",
        time_of(tool).as_secs() / 60
    )
}

/// Trees, shrubs and planting: the bundled family, not modelled solids.
pub const PLANT_HINT: &str = "For trees and plants use the bundled family \"Tree\" (65 species as its \
     types; family_find with query \"Tree\" lists them) placed with create_elements, not lofted or \
     revolved solids.";

/// The call is over: nothing shows any more.
pub fn end(slot: &Slot) {
    end_as(slot, false);
}

/// [`end`]; `refused`: the call did no work.
pub fn end_as(slot: &Slot, refused: bool) {
    if let Ok(mut g) = slot.lock() {
        *g = None;
    }
    if let Ok(mut t) = slot.times.lock() {
        if let Some((tool, args, t0, limit)) = t.running.take() {
            let took = t0.elapsed();
            let call = CallTime { tool: tool.clone(), took, limit, refused };
            if TELL.load(std::sync::atomic::Ordering::Relaxed) && took * TOLD >= limit {
                // past the test's output capture; a closed stderr is no reason to stop
                let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("tool time: {}\n", call.line()).as_bytes());
            }
            if t.log.len() >= LOG_KEPT {
                t.log.remove(0);
            }
            t.log.push(call);
            let e = t.tools.entry(tool).or_default();
            e.calls += 1;
            e.total += took;
            if refused {
                e.refused += took;
            }
            if took >= e.longest {
                (e.longest, e.args) = (took, args);
            }
        }
    }
}

/// The reporter of the running call, for a tool that counts its work.
pub fn current(slot: &Slot) -> Option<Arc<Progress>> {
    slot.lock().ok()?.as_ref().map(|w| w.ctl.clone())
}

/// The running call of `slot` as the task card shows it, the tool named in the interface language.
pub fn view_of(slot: &Slot) -> Option<JobView> {
    let mut v = slot.lock().ok()?.as_ref().map(|w| w.view(STAGES, None))?;
    // `tool|phase`: the phase is a catalog key of its own
    let (tool, phase) = match v.detail.split_once('|') {
        Some((t, p)) => (t.to_string(), Some(p.to_string())),
        None => (v.detail.clone(), None),
    };
    let key = super::ui::logic::tool_key(&tool);
    let name = crate::tr(&key, &[]);
    let name = if name != key { name } else { tool };
    v.detail = match phase {
        Some(p) => format!("{name}: {}", crate::tr(&p, &[])),
        None => name,
    };
    Some(v)
}

/// Shows the stages of checking a family on `p`: its types, connectors, tests and limits.
pub fn family_stage(p: Arc<Progress>) -> impl Fn(&'static str, usize, usize) + 'static {
    move |stage, done, total| {
        p.set_detail(&format!("define_family|ai.stage.family_{stage}"));
        p.set_total(total as u64);
        p.set(done as u64);
    }
}

/// The call of the open session, for the status bar and the task card.
pub fn view(_a: &EditorApp) -> Option<JobView> {
    super::session::with_session(|s| s.as_ref().and_then(|u| u.tool_now()))
}

/// Cancel on the card: the call stops at its next check and the turn ends with it.
pub fn cancel(_a: &mut EditorApp) {
    super::session::with_session(|s| {
        if let Some(u) = s.as_ref() {
            u.cancel_tool();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check of a family says where it is, and Cancel ends it there.
    #[test]
    fn checking_a_family_names_its_stage_and_stops_on_cancel() {
        use ddc_geom::cancel;
        use std::cell::RefCell;
        use std::rc::Rc;
        let def = serde_json::json!({
            "name": "Stage Plate", "category": "generic", "host": "floor",
            "params": [{"name": "W", "type": "length", "unit": "mm", "default": 400, "min": 200, "max": 800}],
            "types": [{"name": "A", "values": {"W": 400}}, {"name": "B", "values": {"W": 600}}],
            "forms": [{"name": "Plate", "extrude": {"rect": [0, 0, "W", "300mm"]}, "z": [0, "20mm"]}],
            "tests": [{"W": 300}]
        });
        let def = ddc_model::family_def_from_json(&def.to_string()).unwrap();
        let slot = Slot::default();
        let p = begin(&slot, "define_family");
        let seen: Rc<RefCell<Vec<(String, (u64, u64))>>> = Rc::default();
        let (say, log, s2) = (family_stage(p.clone()), seen.clone(), slot.clone());
        let tell = move |a: &'static str, b: usize, c: usize| {
            say(a, b, c);
            let v = view_of(&s2).expect("the call shows");
            assert!(v.cancellable);
            log.borrow_mut().push((v.detail, v.counts));
        };
        cancel::listen(tell, || ddc_geom::component::define::define(&def)).unwrap();
        let seen = seen.borrow();
        let detail = |k: &str| crate::tr(k, &[]);
        for (stage, n) in [("types", 2), ("connectors", 2), ("tests", 1), ("limits", 1)] {
            let key = format!("ai.stage.family_{stage}");
            assert_ne!(detail(&key), key, "{key} has no text");
            let of: Vec<_> = seen.iter().filter(|x| x.0.ends_with(&detail(&key))).collect();
            assert_eq!(of.len(), n, "{stage}: {seen:?}");
            assert_eq!(of[0].1, (0, n as u64), "{stage}");
        }
        // Cancel while the types are checked: the same check of a changed family ends there
        let mut other = def.clone();
        other.name = "Stage Plate 2".into();
        let token = cancel::Token::new();
        let press = token.clone();
        let stop = move |stage: &'static str, _: usize, _: usize| {
            if stage == "types" {
                press.cancel();
            }
        };
        let _ = cancel::scope(&token, || cancel::listen(stop, || ddc_geom::component::define::define(&other)));
        assert!(token.heard(), "the check goes on after Cancel");
    }

    #[test]
    fn a_tool_call_shows_while_it_runs_and_counts_on_the_shared_reporter() {
        let slot = Slot::default();
        assert!(view_of(&slot).is_none(), "no call: nothing shows");
        let p = begin(&slot, "create_drawing_set");
        p.set_total(12);
        p.set(3);
        let v = view_of(&slot).expect("the running call shows");
        assert_eq!((v.title, v.stage), ("job.title.ai", "job.stage.ai_tool"));
        assert_eq!(v.counts, (3, 12));
        assert!(v.cancellable && !v.detail.is_empty());
        assert!(current(&slot).is_some_and(|c| Arc::ptr_eq(&c, &p)));
        p.set_detail("layout_services|mep.kind.supply_air");
        let d = view_of(&slot).expect("still shows").detail;
        assert!(d.contains(": ") && !d.contains('|') && !d.contains("mep.kind"), "{d}");
        end(&slot);
        assert!(view_of(&slot).is_none() && current(&slot).is_none());
        begin(&slot, "create_drawing_set");
        std::thread::sleep(Duration::from_millis(2));
        end_as(&slot, true);
        let t = times(&slot)["create_drawing_set"].clone();
        assert_eq!(t.calls, 2);
        let all = log(&slot);
        assert_eq!(all.iter().map(|c| c.refused).collect::<Vec<_>>(), [false, true]);
        assert!(all.iter().all(|c| c.limit == CALL_MAX_BIG), "{all:?}");
        assert!(t.refused >= Duration::from_millis(2) && t.refused <= t.total, "{t:?}");
    }
}

#[cfg(test)]
mod time_box_tests {
    use super::*;

    #[test]
    fn every_tool_has_a_time_and_the_big_ones_are_tools() {
        for t in BIG {
            assert!(ddc_ai::catalog::find(t).is_some(), "no tool {t}");
            assert_eq!(time_of(t), Duration::from_secs(600));
        }
        assert_eq!(time_of("join_elements"), Duration::from_secs(120));
        assert!(time_box_text("join_elements").contains("after 2 minutes"));
    }

    #[test]
    fn a_finished_call_tells_its_time_and_the_margin_to_its_limit() {
        let s = Duration::from_secs_f64;
        let c = |took: f64, refused| CallTime { tool: "x".into(), took: s(took), limit: s(120.0), refused };
        assert_eq!(c(118.2, false).line(), "x 118.2 s of 120 s, 1.8 s to spare");
        assert_eq!(c(121.0, true).line(), "x 121.0 s of 120 s, 1.0 s past it, refused or stopped");
        let slot = Slot::default();
        assert_eq!(time_left(&slot), None);
        begin(&slot, "connect_members");
        let (left, all) = time_left(&slot).expect("a call runs");
        assert!(all == CALL_MAX && left <= all && left > all / 2, "{left:?} of {all:?}");
    }

    #[test]
    fn a_step_past_its_time_is_cancelled_and_says_so() {
        let tok = ddc_geom::cancel::Token::new();
        let b = time_box(&tok, Duration::from_millis(20)).expect("a thread");
        let t0 = web_time::Instant::now();
        while !tok.is_cancelled() && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(tok.is_cancelled() && b.stop(), "the box stopped the step");
        let text = time_box_text("run_script");
        assert!(text.contains("run_script") && text.contains("10 minutes") && text.contains("\"Tree\""), "{text}");
    }

    #[test]
    fn a_step_in_time_is_not_touched() {
        let tok = ddc_geom::cancel::Token::new();
        let b = time_box(&tok, Duration::from_secs(60)).expect("a thread");
        assert!(!b.stop() && !tok.is_cancelled());
    }
}
