// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! After a draft step the realism critic runs on the scratch copy. Its findings go back to the
//! model as tasks (at most `max_cycles()` per turn), and, when the project allows snapshots,
//! small views of the draft go along so the model can look at what it built.

use super::render_off;
use super::render_req::{Render3d, Target};
use super::session::Core;
use super::validate::{IssueLevel, PlanIssue};
use ddc_ai::ImageData;
use ddc_model::checks::{realism, CheckScope, Finding};
use ddc_model::{Changes, ElKey};
use super::sanity::SanityError;
use ddc_ui::{Catalog, Lang};
use std::sync::atomic::Ordering;

/// Review cycles per turn (`limits::CRITIC_CYCLES`, a setting).
pub fn max_cycles() -> u8 {
    ddc_ai::limits::CRITIC_CYCLES.get().min(u64::from(u8::MAX)) as u8
}
/// Findings listed per cycle; the rest are counted.
const MAX_LISTED: usize = ddc_ai::limits::CRITIC_LISTED.us();
/// Tools after which the draft has changed shape: the critic runs and views are taken.
pub const DRAFT_TOOLS: [&str; 5] = [
    "create_geometry",
    "define_family",
    "update_elements",
    "generate_project",
    "revise_project",
];
/// Building tools checked after each call like the draft tools, without views: they run often.
pub const BUILD_TOOLS: [&str; 2] = ["author_scene", "create_elements"];
/// Low resolution on purpose: three views per step must stay cheap.
const SNAP_PX: u32 = 384;

/// Share of a turn's budget (tool calls, tokens, money left) past which no new self-check round
/// starts: the rest is kept for finishing, so a draft is never left unapplied for checks (#46).
pub const SPEND_SHARE: f64 = 0.5;

/// The cycle cap with the spend taken into account: past `SPEND_SHARE` no new round starts.
pub fn cap_by_spend(cap: u8, done: u8, share: f64) -> u8 {
    if share >= SPEND_SHARE {
        cap.min(done)
    } else {
        cap
    }
}

/// One more refinement cycle is allowed while fewer than `max_cycles()` have run this turn.
pub fn may_cycle(done: u8) -> bool {
    done < max_cycles()
}

/// Reviews of one turn that may bring only new findings without using up a cycle, per cycle of
/// the setting: a building made in many steps meets new findings at each, a loop still ends.
const FREE_ROUNDS: u8 = 2;

/// The cycles that count against the cap: a review that found something not told before is about
/// new work, so it takes the place of the last cycle instead of a further one.
pub fn cycles_spent(done: u8, rounds: u8, fresh: bool) -> u8 {
    if fresh && rounds < max_cycles().saturating_mul(FREE_ROUNDS) {
        done.min(max_cycles()).saturating_sub(1)
    } else {
        done
    }
}

pub fn is_draft_tool(name: &str) -> bool {
    DRAFT_TOOLS.contains(&name)
}

/// The critic and the plan checks answer this tool's call in its reply.
pub fn is_checked_tool(name: &str) -> bool {
    is_draft_tool(name) || BUILD_TOOLS.contains(&name)
}

/// The draft's findings (on elements it changed, or naming none) and the count of the others,
/// which were there before; `capped` when a rule's cap cut the list. Unknown changes keep all.
pub fn split_older(all: Vec<Finding>, changed: &Changes) -> (Vec<Finding>, usize, bool) {
    if changed.all {
        return (all, 0, false);
    }
    let mut capped = false;
    let mut older = 0;
    let mut mine = vec![];
    for f in all {
        if f.msg_key == MORE_KEY {
            capped = true;
        } else if f.elements.is_empty() || f.elements.iter().any(|(t, id)| is_changed(changed, t, *id)) {
            mine.push(f);
        } else {
            older += 1;
        }
    }
    (mine, older, capped)
}

fn is_changed(changed: &Changes, table: &str, id: i64) -> bool {
    changed.whole(table) || changed.rows.get(table).is_some_and(|r| r.contains(&id))
}

/// The summary a rule adds when its cap cut the findings (`checks::util::Sink::done`).
const MORE_KEY: &str = "ai.check.more";

/// The line about findings the draft did not cause; `None` when there are none.
pub fn older_line(older: usize, capped: bool) -> Option<String> {
    (older > 0 || capped).then(|| {
        let plus = if capped { "+" } else { "" };
        format!(
            "{older}{plus} older findings on elements this turn did not change are not listed: they were there before; leave them unless the user asks"
        )
    })
}

/// One English line per finding; the model reads English whatever the UI language is.
pub fn task_lines(list: &[Finding], cat: &Catalog) -> Vec<String> {
    list.iter()
        .take(MAX_LISTED)
        .map(|f| {
            let els: Vec<String> = f.elements.iter().map(|e| format!("{}#{}", e.0, e.1)).collect();
            let text = super::ui::logic::finding_text(cat, f);
            format!("- [{}] {} ({})", f.rule, text, els.join(", "))
        })
        .collect()
}

/// What one review of the draft concluded.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    Clean,
    /// Findings go back to the model as cycle `cycle` of `cap`.
    Fix { cycle: u8, lines: Vec<String>, count: usize },
    /// The cap is spent and `count` findings remain.
    Spent { count: usize },
    /// The last cycle changed none of the `count` findings: more cycles would not either.
    Stalled { count: usize },
}

/// One English line per plan issue (validation or a rule), blockers first.
pub fn issue_lines(list: &[PlanIssue], cat: &Catalog) -> Vec<String> {
    let mut sorted: Vec<&PlanIssue> = list.iter().collect();
    sorted.sort_by_key(|i| i.level != IssueLevel::Block);
    sorted
        .into_iter()
        .map(|i| {
            let text = super::ui::logic::issue_text(cat, i);
            let tag = if i.level == IssueLevel::Block { "check, blocks Apply" } else { "check" };
            match &i.el {
                Some((t, id)) => format!("- [{tag}] {text} ({t}#{id})"),
                None => format!("- [{tag}] {text}"),
            }
        })
        .collect()
}

/// Realism findings and plan checks judged together; `done` cycles already ran this turn.
pub fn review(realism: &[Finding], checks: &[PlanIssue], done: u8, cap: u8, cat: &Catalog) -> Verdict {
    review_all(realism, checks, &[], false, done, cap, cat)
}

/// [`review`] with the sanity errors; `stalled` when the findings are those the last cycle had.
pub fn review_all(
    realism: &[Finding],
    checks: &[PlanIssue],
    sanity: &[SanityError],
    stalled: bool,
    done: u8,
    cap: u8,
    cat: &Catalog,
) -> Verdict {
    let count = realism.len() + checks.len() + sanity.len();
    if count == 0 {
        return Verdict::Clean;
    }
    if done >= cap {
        return Verdict::Spent { count };
    }
    if stalled {
        return Verdict::Stalled { count };
    }
    let mut lines = issue_lines(checks, cat);
    lines.extend(sanity.iter().map(SanityError::line));
    lines.extend(task_lines(realism, cat));
    lines.truncate(MAX_LISTED);
    if count > lines.len() {
        lines.push(format!("- and {} more", count - lines.len()));
    }
    Verdict::Fix { cycle: done + 1, lines, count }
}

/// Findings by rule, message and elements.
pub type Seen = std::collections::HashSet<(&'static str, &'static str, Vec<ElKey>)>;

fn seen_key(f: &Finding) -> (&'static str, &'static str, Vec<ElKey>) {
    (f.rule, f.msg_key, f.elements.clone())
}

fn sanity_key(e: &SanityError) -> (&'static str, &'static str, Vec<ElKey>) {
    ("sanity", e.code, vec![e.el.clone()])
}

fn sanity_now(c: &mut Core) -> Vec<SanityError> {
    let _s = ddc_model::perf::span("ai.critic.sanity");
    super::sanity::check(&mut c.ed.model, true)
}

fn check_key(i: &PlanIssue) -> (&'static str, &'static str, Vec<ElKey>) {
    ("plan check", i.text_key, i.el.iter().cloned().collect())
}

/// The whole-model critique and the plan checks; what they found is kept by the change head
/// they were taken at.
fn critique_all(c: &mut Core) -> (Vec<Finding>, Vec<PlanIssue>) {
    let all = {
        let _s = ddc_model::perf::span("ai.critic.realism");
        realism::faults(&c.ed.model, &CheckScope::All).unwrap_or_default()
    };
    let checks = {
        let _s = ddc_model::perf::span("ai.critic.checks");
        c.check_issues()
    };
    let seen = all.iter().map(seen_key).chain(checks.iter().map(check_key)).collect();
    c.critic_seen = Some((c.ed.model.change_head(), seen));
    (all, checks)
}

/// Before the first checked step of a request: what the model already had, by the critic or the
/// plan checks, is not the model's task.
/// The last critique is reused while the model has not changed since it.
pub fn remember_before(c: &mut Core) {
    if c.critic_before.is_some() || !flag(c, POLICY_CRITIC) {
        return;
    }
    let head = c.ed.model.change_head();
    let cached = c.critic_seen.as_ref().filter(|x| x.0 == head).map(|x| x.1.clone());
    let had = match cached {
        Some(seen) => seen,
        None => {
            critique_all(c);
            c.critic_seen.as_ref().map(|x| x.1.clone()).unwrap_or_default()
        }
    };
    let mut had = had;
    had.extend(sanity_now(c).iter().map(sanity_key));
    c.critic_before = Some(had);
}

/// The findings the request made, and the count of those it found already there.
fn not_before(c: &Core, mut mine: Vec<Finding>) -> (Vec<Finding>, usize) {
    let n = mine.len();
    if let Some(had) = &c.critic_before {
        mine.retain(|f| !had.contains(&seen_key(f)));
    }
    let gone = n - mine.len();
    (mine, gone)
}

/// The text appended to the tool reply, or `None` when the draft is clean or the critic is off.
pub fn critic_note(c: &mut Core) -> Option<String> {
    if !flag(c, POLICY_CRITIC) {
        return None;
    }
    let _s = ddc_model::perf::span("ai.critic");
    let changed = c.draft_changes();
    let (all, checks) = critique_all(c);
    let (realism, older) = {
        let (mine, older, capped) = split_older(all, &changed);
        let whole = changed.rows.keys().any(|t| changed.whole(t));
        let mine = if capped && !whole {
            // a cap may have cut this draft's findings behind older ones: ask for them alone
            let _s = ddc_model::perf::span("ai.critic.realism.mine");
            let keys = changed.rows.iter().flat_map(|(t, ids)| ids.iter().map(move |id| (t.clone(), *id)));
            realism::faults(&c.ed.model, &CheckScope::Elements(keys.collect())).unwrap_or(mine)
        } else {
            mine
        };
        // what an earlier request of this draft left is older too
        let (mine, earlier) = not_before(c, mine);
        (mine, older_line(older + earlier, capped))
    };
    let mut checks = checks;
    if let Some(had) = &c.critic_before {
        checks.retain(|i| !had.contains(&check_key(i)));
    }
    let mut sanity = sanity_now(c);
    if let Some(had) = &c.critic_before {
        sanity.retain(|e| !had.contains(&sanity_key(e)));
    }
    let now: Seen = realism
        .iter()
        .map(seen_key)
        .chain(checks.iter().map(check_key))
        .chain(sanity.iter().map(sanity_key))
        .collect();
    let stalled = c.critic_cycles > 0 && c.critic_last.as_ref() == Some(&now);
    let fresh = now.iter().any(|k| !c.critic_told.contains(k));
    let cat = Catalog::new(Lang::En);
    let done = cycles_spent(c.critic_cycles, c.critic_rounds, fresh);
    let cap = cap_by_spend(max_cycles(), done, c.spent_share());
    let v = review_all(&realism, &checks, &sanity, stalled, done, cap, &cat);
    if matches!(v, Verdict::Fix { .. }) {
        c.critic_rounds = c.critic_rounds.saturating_add(1);
        c.critic_told.extend(now.iter().cloned());
    }
    c.critic_last = Some(now);
    note(c, v, older, cap < max_cycles())
}

/// Characters of a reply budget of `max` kept free for the critic's note.
pub fn note_room(max: usize) -> usize {
    const MOST: usize = 2_000;
    MOST.min(max / 3)
}

/// The reply with the critic's note: a JSON object reply stays one valid object, the note in its
/// `critic` field (fields keep their order); any other reply gets the note on a line of its own.
/// The whole stays within `max` characters: a longer reply would be cut in the middle and no
/// longer read as JSON, so the note loses its last lines and says how many.
pub fn with_note(reply: &str, note: &str, max: usize) -> String {
    let fits = |s: &String| s.chars().count() <= max;
    let whole = join_note(reply, note);
    if fits(&whole) {
        return whole;
    }
    let lines: Vec<&str> = note.lines().collect();
    (1..lines.len())
        .rev()
        .map(|n| join_note(reply, &format!("{}\n({} more lines did not fit)", lines[..n].join("\n"), lines.len() - n)))
        .chain([join_note(reply, "critic: findings remain that did not fit into this reply")])
        .find(fits)
        .unwrap_or_else(|| reply.to_string())
}

fn join_note(reply: &str, note: &str) -> String {
    let body = reply.trim_end();
    let is_object = serde_json::from_str::<serde_json::Value>(body).is_ok_and(|v| v.is_object());
    match body.strip_suffix('}') {
        Some(head) if is_object => {
            let sep = if head.trim_end().ends_with('{') { "" } else { "," };
            format!("{head}{sep}\"critic\":{}}}", serde_json::Value::from(note))
        }
        _ => format!("{reply}\n{note}"),
    }
}

/// Keeps the card's self-check line in step with the verdict and words the reply.
fn note(c: &mut Core, v: Verdict, older: Option<String>, by_spend: bool) -> Option<String> {
    let text = match v {
        Verdict::Clean => {
            c.critic_left = 0;
            return older.map(|o| format!("critic: nothing to fix in what you changed; {o}"));
        }
        Verdict::Spent { count } if by_spend => {
            c.critic_left = count;
            Some(format!(
                "critic: {count} findings remain; over half of this turn's budget is used, so no more \
                 refinement cycles: finish the draft as it is and tell the user what is left"
            ))
        }
        Verdict::Spent { count } => {
            c.critic_left = count;
            Some(format!(
                "critic: {count} findings remain after {} refinement cycles (limit `critic_cycles`,                  adjustable in Settings > AI); stop correcting and tell the user what is left",
                c.critic_cycles
            ))
        }
        Verdict::Stalled { count } => {
            c.critic_left = count;
            Some(format!(
                "critic: no progress, the same {count} findings as after cycle {}; stop correcting and tell the user what is left",
                c.critic_cycles
            ))
        }
        Verdict::Fix { cycle, lines, count } => {
            c.critic_cycles = cycle;
            c.critic_left = count;
            Some(format!(
                "critic cycle {cycle}/{}: fix these before you answer
{}",
                max_cycles(),
                lines.join("
")
            ))
        }
    };
    text.map(|t| match older {
        Some(o) => format!("{t}\n- {o}"),
        None => t,
    })
}

/// The card line: rounds run this turn and what is still open; `None` before the first round.
pub fn self_check(c: &Core) -> Option<SelfCheck> {
    (c.critic_cycles > 0).then_some(SelfCheck {
        rounds: c.critic_rounds.max(c.critic_cycles),
        left: c.critic_left,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelfCheck {
    pub rounds: u8,
    pub left: usize,
}

fn view(yaw: f64, pitch: f64, ortho: bool) -> Render3d {
    Render3d {
        target: Target::All,
        yaw: Some(yaw),
        pitch: Some(pitch),
        ortho,
        max_px: SNAP_PX,
        picture: None,
    }
}

/// Why no picture of the model may go out after a step; `None` when one may. A missing consent is
/// also told to the window, which asks or says so.
pub(super) fn no_picture(c: &Core) -> Option<String> {
    if !flag(c, POLICY_SNAP) {
        return Some(format!("pictures after a step are off in this project ({POLICY_SNAP})"));
    }
    if !c.allow_snapshots.load(Ordering::Relaxed) {
        c.picture_skipped(false);
        return Some("pictures are off by the person's consent (egress.snapshots); render_plan answers with facts".into());
    }
    None
}

/// Two 3D angles of the draft; empty when pictures are off or no GPU is at hand.
pub fn snapshots(c: &mut Core) -> Vec<ImageData> {
    if no_picture(c).is_some() {
        return vec![];
    }
    let _s = ddc_model::perf::span("ai.critic.snapshots");
    let mut out = vec![];
    for (yaw, pitch) in [(35.0, 30.0), (215.0, 30.0)] {
        if let Ok(r) = render_off::view3d(&c.ed, c.view.units, &view(yaw, pitch, false)) {
            out.push(r.out.image);
        }
    }
    out
}

pub const POLICY_CRITIC: &str = "ai.critic";
pub const POLICY_SNAP: &str = "ai.auto_snapshots";

/// Both are on unless the project turned them off (the cost setting).
fn flag(c: &Core, key: &str) -> bool {
    super::ui::connect::policy_flag(&c.ed.model, key, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Critique spans of one call, the baseline's and the step's alike.
    fn critiques(run: &mut crate::ai::session::pure_exec::PureRun, args: &serde_json::Value) -> u64 {
        let (o, phases) = ddc_model::perf::scoped(|| run.call("create_geometry", args));
        assert!(!o.is_error, "{}", o.text);
        phases.iter().filter(|p| p.name.starts_with("ai.critic.realism") || p.name == "ai.critic.before").map(|p| p.calls).sum()
    }

    #[test]
    fn a_second_request_on_an_unchanged_model_reuses_the_last_critique() {
        use serde_json::json;
        let fx = crate::geom_props::tests::fixture();
        let lv: i64 = fx.ed.model.sql().query_row("SELECT id FROM level ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
        let rect = json!({"shape": "rect", "w": {"v": 2.0, "unit": "m"}, "h": {"v": 1.0, "unit": "m"}});
        let solid = |z: f64| {
            json!({"title": "A box", "ops": [{"action": "solid", "level": {"by": "id", "cat": "level", "id": lv},
                "form": {"kind": "extrude", "profile": rect,
                    "frame": {"origin": {"x": 0, "y": 0, "z": 0, "unit": "m"}, "x": {"x": 1, "y": 0, "z": 0}, "z": {"x": 0, "y": 0, "z": 1}},
                    "start": {"v": z, "unit": "m"}, "end": {"v": z + 2.0, "unit": "m"}}}]})
        };
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "critic_cache");
        // the first request has nothing to reuse: the baseline and the step's review
        assert_eq!(critiques(&mut run, &solid(50.0)), 2);
        // a new request on the model the last review saw: only the step's review runs
        let c = run.core_mut();
        c.critic_cycles = 0;
        c.critic_before = None;
        assert_eq!(critiques(&mut run, &solid(60.0)), 1);
    }

    #[test]
    fn sanity_errors_go_back_coded_and_a_repeat_is_no_progress() {
        let e = SanityError { code: "wall_overlap", el: ("wall".into(), 4), msg: "stands 2.000 m inside wall #3".into() };
        match review_all(&[], &[], std::slice::from_ref(&e), false, 0, 3, &en()) {
            Verdict::Fix { lines, count, cycle } => {
                assert_eq!((count, cycle), (1, 1));
                assert_eq!(lines, vec!["- [wall_overlap] wall#4: stands 2.000 m inside wall #3".to_string()]);
            }
            v => panic!("{v:?}"),
        }
        assert_eq!(review_all(&[], &[], std::slice::from_ref(&e), true, 1, 3, &en()), Verdict::Stalled { count: 1 });
        assert_eq!(review_all(&[], &[], std::slice::from_ref(&e), true, 3, 3, &en()), Verdict::Spent { count: 1 }, "the cap wins");
        assert_eq!(review_all(&[], &[], &[], true, 1, 3, &en()), Verdict::Clean);
    }

    /// The loop end to end on the scratch copy: the build step hears the coded error, the same
    /// findings once more end the loop instead of spending the cycles.
    #[test]
    fn overlapping_walls_reach_the_model_and_an_unchanged_draft_stops_the_loop() {
        use serde_json::json;
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "critic_sanity");
        let args = json!({"title": "Walls", "cat": "wall", "items": [{"a": [100, 100], "b": [105, 100]}, {"a": [103, 100], "b": [108, 100]}]});
        let o = run.call("create_elements", &args);
        assert!(!o.is_error, "{}", o.text);
        assert!(o.text.contains("[wall_overlap] wall#"), "{}", o.text);
        assert!(o.text.contains("critic cycle 1/"), "{}", o.text);
        let c = run.core_mut();
        let again = critic_note(c).unwrap_or_default();
        assert!(again.contains("no progress"), "{again}");
        assert!(c.critic_left >= 1 && c.critic_cycles == 1, "{} {}", c.critic_left, c.critic_cycles);
    }

    /// A tool the critic does not follow names the fault it made, and only that one.
    #[test]
    fn a_move_that_lays_one_wall_in_another_says_so_in_its_reply() {
        use serde_json::json;
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "move_sanity");
        let args = json!({"title": "Walls", "cat": "wall", "items": [{"a": [100, 100], "b": [105, 100]}, {"a": [100, 103], "b": [105, 103]}]});
        let o = run.call("create_elements", &args);
        assert!(!o.is_error, "{}", o.text);
        let target = json!({"refs": ["wall:n2"]});
        let clear = run.call("move_elements", &json!({"title": "Aside", "target": target, "by": [0.0, 1.0, 0.0]}));
        assert!(!clear.is_error, "{}", clear.text);
        assert!(!clear.text.contains("[wall_overlap]"), "{}", clear.text);
        let o = run.call("move_elements", &json!({"title": "Onto", "target": target, "by": [2.0, -4.0, 0.0]}));
        assert!(!o.is_error, "{}", o.text);
        assert!(o.text.contains("[wall_overlap] wall:"), "{}", o.text);
    }

    #[test]
    fn a_reply_names_the_level_the_free_stretch_and_the_room_left_open() {
        use serde_json::json;
        let fx = crate::geom_props::tests::storey_fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "reply_facts");
        let walls = json!({"title": "Walls", "cat": "wall", "items": [
            {"start": [100, 100], "end": [105, 100]}, {"a": [105, 100], "b": [105, 105]},
            {"a": [105, 105], "b": [100, 105]}, {"a": [100, 105], "b": [100, 100]}]});
        let o = run.call("create_elements", &walls);
        assert!(!o.is_error, "{}", o.text);
        assert!(o.text.contains("\"on_level\":["), "{}", o.text);
        assert!(o.text.contains("`start` read as `a`"), "{}", o.text);
        let o = run.call("create_elements", &json!({"title": "Room", "cat": "room", "items": [{"point": [102, 102], "name": "Office"}]}));
        assert!(!o.is_error, "{}", o.text);
        let door = json!({"title": "Door", "cat": "door", "items": [{"host": "wall:n1", "along": 4.5, "width": 1.0, "height": 2.1}]});
        let o = run.call("create_elements", &door);
        // past the end of the wall: refused, and the answer says where it would go
        assert!(o.is_error && o.text.contains("opening fits at along 0.000 to 4.000"), "{}", o.text);
        // the next call of the same turn takes the far end of that range
        let again = json!({"title": "Door", "cat": "door", "items": [{"host": "wall:n1", "along": 4.0, "width": 1.0, "height": 2.1}]});
        let o = run.call("create_elements", &again);
        assert!(!o.is_error && o.text.contains("door:n"), "{}", o.text);
        let o = run.call("delete_elements", &json!({"title": "Open", "target": {"refs": ["wall:n3"]}}));
        assert!(!o.is_error, "{}", o.text);
        assert!(o.text.contains("is left open"), "{}", o.text);
    }

    #[test]
    fn new_findings_take_no_further_cycle_and_a_loop_still_ends() {
        let max = max_cycles();
        assert_eq!(cycles_spent(0, 0, true), 0);
        assert_eq!(cycles_spent(max, max, false), max, "a finding told before uses the cycles up");
        assert_eq!(cycles_spent(max, max, true), max.saturating_sub(1), "a new one is still told");
        assert_eq!(cycles_spent(max, max.saturating_mul(FREE_ROUNDS), true), max, "but not without end");
    }

    /// Six steps, each with a fault of its own: all six are told.
    #[test]
    fn a_building_made_in_many_steps_hears_the_fault_of_every_step() {
        use serde_json::json;
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "critic_steps");
        for i in 0..6 {
            let y = 100 + 10 * i;
            let args = json!({"title": "Walls", "cat": "wall", "items": [{"a": [100, y], "b": [105, y]}, {"a": [103, y], "b": [108, y]}]});
            let o = run.call("create_elements", &args);
            assert!(!o.is_error, "{}", o.text);
            assert!(o.text.contains("[wall_overlap] wall#"), "step {i}: {}", o.text);
        }
    }

    #[test]
    fn a_json_reply_stays_one_object_with_the_note() {
        let note = "critic cycle 1/3: fix these\n- [check] \"a\"";
        let r = with_note("{\"untrusted\":\"data\",\"item\":1}\n", note, 6000);
        let v: serde_json::Value = serde_json::from_str(&r).unwrap();
        assert_eq!(v["critic"], note);
        assert!(r.starts_with("{\"untrusted\":\"data\",\"item\":1,"), "{r}");
        let v: serde_json::Value = serde_json::from_str(&with_note("{}", note, 6000)).unwrap();
        assert_eq!(v["critic"], note);
        assert_eq!(with_note("done", note, 6000), format!("done\n{note}"));
        assert_eq!(with_note("[1]", note, 6000), format!("[1]\n{note}"));
    }

    #[test]
    fn a_long_note_leaves_the_reply_whole_within_its_limit() {
        let reply = format!("{{\"item\":1,\"why\":\"{}\"}}", "x".repeat(300));
        let note = format!("critic cycle 1/3: fix these\n{}", vec!["- [check] comp lies \"low\""; 40].join("\n"));
        for max in [420, 500, 700] {
            let r = with_note(&reply, &note, max);
            assert!(r.chars().count() <= max, "{max}: {r}");
            let v: serde_json::Value = serde_json::from_str(&r).unwrap();
            assert_eq!(v["item"], 1);
            let said = v["critic"].as_str().unwrap();
            let kept = said.lines().filter(|l| l.starts_with("- ")).count();
            assert!(kept < 40 && said.ends_with(&format!("({} more lines did not fit)", 40 - kept)), "{max}: {said}");
        }
        assert_eq!(with_note(&reply, &note, 320), reply, "no room at all: the reply alone");
    }

    #[test]
    fn refinement_stops_after_three_cycles() {
        let mut done = 0;
        while may_cycle(done) {
            done += 1;
            assert!(done <= 10);
        }
        assert_eq!(done, 3);
    }

    #[test]
    fn only_draft_tools_trigger_the_critic() {
        assert!(is_draft_tool("create_geometry"));
        assert!(is_draft_tool("generate_project") && is_draft_tool("revise_project"));
        assert!(!is_draft_tool("measure"));
        assert!(!is_draft_tool("render_3d"));
    }

    #[test]
    fn building_tools_are_checked_without_views() {
        assert!(is_checked_tool("author_scene") && is_checked_tool("create_elements"));
        assert!(is_checked_tool("update_elements") && is_checked_tool("create_geometry"));
        assert!(!is_draft_tool("author_scene") && !is_draft_tool("create_elements"));
        assert!(!is_checked_tool("measure") && !is_checked_tool("list_levels"));
    }

    fn on(table: &str, id: i64) -> Finding {
        let mut f = finding("x");
        f.elements = vec![(table.to_string(), id)];
        f
    }

    #[test]
    fn a_renovation_lists_what_the_draft_touched_and_counts_the_rest() {
        let mut changed = Changes::default();
        changed.rows.entry("opening".to_string()).or_default().insert(7);
        let mut loose = finding("loose");
        loose.elements.clear();
        let (mine, older, capped) = split_older(vec![on("opening", 7), on("opening", 3), on("wall", 7), loose], &changed);
        let kept: Vec<_> = mine.iter().map(|f| f.elements.clone()).collect();
        assert_eq!(kept, vec![vec![("opening".to_string(), 7)], vec![]]);
        assert_eq!((older, capped), (2, false));
        let line = older_line(older, capped).unwrap();
        assert!(line.starts_with("2 older findings") && line.contains("unless the user asks"), "{line}");
        assert_eq!(older_line(0, false), None);
        // a cut list is said to be cut
        let mut more = finding("more");
        more.msg_key = MORE_KEY;
        more.elements.clear();
        let (mine, older, capped) = split_older(vec![more, on("wall", 1)], &changed);
        assert!(mine.is_empty() && older == 1 && capped);
        assert!(older_line(older, capped).unwrap().starts_with("1+ older"));
        // unknown changes: every finding is the draft's
        let unknown = Changes { all: true, ..Default::default() };
        let (mine, older, capped) = split_older(vec![on("wall", 1), on("opening", 3)], &unknown);
        assert_eq!((mine.len(), older, capped), (2, 0, false));
    }

    #[test]
    fn task_lines_are_english_and_numbered_by_position() {
        use ddc_model::checks::{Fix, Severity};
        let f = Finding {
            rule: "realism",
            severity: Severity::Warning,
            elements: vec![],
            at: None,
            measure: None,
            msg_key: "ai.realism.tiny_part",
            args: vec![("name", "solid:4".to_string()), ("size", "3".to_string())],
            fix: Fix::None,
        };
        let cat = Catalog::new(Lang::En);
        let lines = task_lines(&[f], &cat);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("solid:4") && lines[0].contains("3 mm"), "{}", lines[0]);
        assert!(!lines[0].contains('{'));
    }

    /// Named slots reach the critic too: a clash task names both elements.
    #[test]
    fn a_clash_task_names_both_elements() {
        use ddc_model::checks::{Fix, Severity};
        let f = Finding {
            rule: "clash",
            severity: Severity::Error,
            elements: vec![],
            at: None,
            measure: None,
            msg_key: "ai.check.clash",
            args: vec![("a", "wall:7".to_string()), ("b", "duct:9".to_string())],
            fix: Fix::None,
        };
        let line = &task_lines(&[f], &Catalog::new(Lang::En))[0];
        assert!(line.contains("wall:7") && line.contains("duct:9") && !line.contains('{'), "{line}");
    }

    fn finding(name: &str) -> Finding {
        use ddc_model::checks::{Fix, Severity};
        Finding {
            rule: "realism",
            severity: Severity::Warning,
            elements: vec![("solid".to_string(), 4)],
            at: None,
            measure: None,
            msg_key: "ai.realism.tiny_part",
            args: vec![("name", name.to_string()), ("size", "3".to_string())],
            fix: Fix::None,
        }
    }

    fn check(level: IssueLevel, id: i64) -> PlanIssue {
        PlanIssue {
            level,
            item: None,
            el: Some(("walls".to_string(), id)),
            text_key: "ai.issue.integrity",
            args: vec!["walls".to_string(), id.to_string(), "dangling host".to_string()],
            names: vec![],
        }
    }

    fn en() -> Catalog {
        Catalog::new(Lang::En)
    }

    #[test]
    fn clean_draft_says_nothing() {
        assert_eq!(review(&[], &[], 0, 3, &en()), Verdict::Clean);
        assert_eq!(review(&[], &[], 3, 3, &en()), Verdict::Clean, "clean beats a spent cap");
    }

    #[test]
    fn a_seeded_check_becomes_a_task_with_its_element() {
        let v = review(&[], &[check(IssueLevel::Warn, 7)], 0, 3, &en());
        let Verdict::Fix { cycle, lines, count } = v else { panic!("{v:?}") };
        assert_eq!((cycle, count), (1, 1));
        assert!(lines[0].starts_with("- [check]") && lines[0].contains("walls#7"), "{}", lines[0]);
        assert!(lines[0].contains("dangling host") && !lines[0].contains('{'), "{}", lines[0]);
    }

    #[test]
    fn realism_and_checks_share_one_task_list_blockers_first() {
        let v = review(
            &[finding("solid:4")],
            &[check(IssueLevel::Warn, 1), check(IssueLevel::Block, 2)],
            1,
            3,
            &en(),
        );
        let Verdict::Fix { cycle, lines, count } = v else { panic!("{v:?}") };
        assert_eq!((cycle, count, lines.len()), (2, 3, 3));
        assert!(lines[0].contains("blocks Apply") && lines[0].contains("walls#2"), "{lines:?}");
        assert!(lines[1].contains("walls#1"));
        assert!(lines[2].starts_with("- [realism]"));
    }

    #[test]
    fn the_cap_stops_the_loop_and_counts_what_is_left() {
        let checks = [check(IssueLevel::Block, 1)];
        assert_eq!(
            review(&[finding("a")], &checks, 3, 3, &en()),
            Verdict::Spent { count: 2 }
        );
        assert_eq!(review(&[], &checks, 0, 0, &en()), Verdict::Spent { count: 1 }, "cap 0 never cycles");
    }

    /// #46: past half of the turn's budget no new round starts, so the cap is not spent on checks.
    #[test]
    fn spend_past_half_the_budget_stops_new_rounds() {
        assert_eq!(cap_by_spend(3, 1, 0.49), 3);
        assert_eq!(cap_by_spend(3, 1, 0.5), 1);
        assert_eq!(cap_by_spend(3, 0, 0.9), 0, "not even a first round");
        assert_eq!(cap_by_spend(2, 3, 0.9), 2, "never above the setting");
        let checks = [check(IssueLevel::Block, 1)];
        assert_eq!(review(&[], &checks, 1, cap_by_spend(3, 1, 0.7), &en()), Verdict::Spent { count: 1 });
    }

    /// The share is the largest of tool calls, tokens and money, the money counted from the turn's start.
    #[test]
    fn a_turns_spend_is_its_largest_share_of_a_limit() {
        let link = crate::ai::session::StepLink::default();
        let l = ddc_ai::Limits { max_tool_calls: 10, max_turn_tokens: 1000, max_cost: Some(2.0), ..Default::default() };
        link.set_limits(&l);
        link.turn_begin();
        for _ in 0..3 {
            link.begin();
        }
        assert!((link.spent_share() - 0.3).abs() < 1e-9, "{}", link.spent_share());
        let use_of = |out: u64, cost: f64| ddc_ai::UsageTotals {
            turn: ddc_ai::Usage { output_tokens: out, ..Default::default() },
            cost: Some(cost),
            ..Default::default()
        };
        link.usage(use_of(600, 0.2));
        assert!((link.spent_share() - 0.6).abs() < 1e-9, "{}", link.spent_share());
        link.turn_begin();
        link.usage(use_of(10, 1.8));
        assert!((link.spent_share() - 0.8).abs() < 1e-9, "money since the turn began: {}", link.spent_share());
    }

    #[test]
    fn long_lists_are_cut_and_the_rest_counted() {
        let checks: Vec<PlanIssue> = (0..MAX_LISTED as i64 + 4).map(|i| check(IssueLevel::Warn, i)).collect();
        let Verdict::Fix { lines, count, .. } = review(&[], &checks, 0, 3, &en()) else { panic!() };
        assert_eq!(count, MAX_LISTED + 4);
        assert_eq!(lines.len(), MAX_LISTED + 1);
        assert_eq!(lines.last().unwrap(), "- and 4 more");
    }

    #[test]
    fn two_steps_fix_then_clear() {
        // step one finds a problem, the model fixes it, step two is clean
        let first = review(&[], &[check(IssueLevel::Block, 3)], 0, 3, &en());
        let Verdict::Fix { cycle, .. } = first else { panic!("{first:?}") };
        assert_eq!(review(&[], &[], cycle, 3, &en()), Verdict::Clean);
    }

    #[test]
    fn self_check_line_reads_rounds_and_what_is_left() {
        let cat = en();
        let open = super::super::ui::logic::self_check_text(&cat, SelfCheck { rounds: 2, left: 1 });
        assert!(open.contains('2') && open.contains('1') && !open.contains('{'), "{open}");
        let clear = super::super::ui::logic::self_check_text(&cat, SelfCheck { rounds: 3, left: 0 });
        assert!(clear.contains('3') && clear.contains("fixed"), "{clear}");
        let ru = super::super::ui::logic::self_check_text(&Catalog::new(Lang::Ru), SelfCheck { rounds: 2, left: 4 });
        assert!(ru.contains("Самопроверка") && ru.contains('4'), "{ru}");
    }
}
