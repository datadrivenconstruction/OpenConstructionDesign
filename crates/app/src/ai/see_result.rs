// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the model sees after a building tool (`author_scene`, `create_elements`) without a
//! window: the changed part of the draft as facts (box, counts by category, findings of the
//! realism rules on it: clashes, free ends, unhosted openings, whatever the rules find) and, when
//! the model reads images and the person consented, one small offscreen view framed on it. A missing picture says why.

use super::critic_hook;
use super::fmt;
use super::qspatial::{self, El};
use super::render_off;
use super::render_req::{Render3d, Target};
use super::session::Core;
use super::modify_plan::cat_of_table;
use super::rows::GEOMETRY_TABLES;
use super::sets::{ref_cat, table_of};
use crate::jobs::Progress;
use ddc_ai::ImageData;
use ddc_geom::cancel;
use ddc_model::checks::{realism, CheckScope};
use ddc_model::{ElKey, ModelDiff, RowKind};
use serde_json::{json, Value as J};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

/// Categories and rules listed; the rest are counted.
const MAX_LISTED: usize = ddc_ai::limits::SEEN_LISTED.us();
/// Changed bodies the view frames one by one; past it the view frames the whole draft.
const MAX_FRAMED: usize = ddc_ai::limits::SEEN_FRAMED.us();
/// Low resolution on purpose: building tools run often.
const SEEN_PX: u32 = 384;
/// The summary a rule adds when its cap cut its findings: not a finding of its own.
const MORE_KEY: &str = "ai.check.more";

/// Room a build step's reply keeps free for its look.
const MAX_ROOM: usize = ddc_ai::limits::SEEN_ROOM.us();
/// Steps of the look the task card counts: measure, check, picture.
const STEPS: u64 = 3;

/// What tells an element of the draft from the live model: a digest of its differing rows and, when
/// its own row differs, how. The change journal cannot say it, it keeps rows that were rolled back.
pub type Marks = HashMap<ElKey, (u64, Option<RowKind>)>;

/// Adds the rows of one diff page; the order of rows and pages does not matter.
pub fn mark_rows(d: &ModelDiff, marks: &mut Marks) {
    for r in &d.rows {
        if r.table == "meta" || r.secondary() || super::plan::left_as_it_was(r) {
            continue;
        }
        let mut h = DefaultHasher::new();
        (&r.table, r.kind as u8).hash(&mut h);
        for c in &r.cells {
            (&c.col, &c.before, &c.after).hash(&mut h);
        }
        let key = r.owner.clone().unwrap_or_else(|| (r.table.clone(), r.rowid));
        let own = key.0 == r.table && key.1 == r.rowid;
        let m = marks.entry(key).or_default();
        m.0 = m.0.wrapping_add(h.finish());
        if own {
            m.1 = Some(r.kind);
        }
    }
}

/// Elements whose marks differ, and what happened to each between the two.
fn changed_between(before: &Marks, after: &Marks) -> HashMap<ElKey, RowKind> {
    let keys = before.keys().chain(after.keys());
    keys.filter(|k| before.get(*k) != after.get(*k))
        .map(|k| {
            let was = before.get(k).and_then(|m| m.1);
            let kind = match after.get(k) {
                Some(&(_, now)) if was == Some(RowKind::Created) && now == was => RowKind::Changed,
                Some(&(_, now)) => now.unwrap_or(RowKind::Changed),
                // no longer differs from the live model: what the draft had added is gone again
                None if was == Some(RowKind::Created) => RowKind::Deleted,
                None => RowKind::Changed,
            };
            (k.clone(), kind)
        })
        .collect()
}

/// A body goes by its table or, in side tables, by the name of its kind.
fn changed_el(changed: &HashMap<ElKey, RowKind>, e: &El) -> bool {
    let kind = qspatial::body_table(e.cat).unwrap_or(e.cat);
    [table_of(e.cat), kind].iter().any(|t| changed.contains_key(&(t.to_string(), e.id)))
}

/// Rows a person sees as elements; types, materials and rules that come along are not counted.
fn is_element(table: &str) -> bool {
    table != "material" && (ref_cat(table).is_some() || GEOMETRY_TABLES.contains(&table))
}

/// Characters of a reply budget of `max` a build tool leaves for its look.
pub fn room(max: usize) -> usize {
    MAX_ROOM.min(max / 4)
}

/// Counts, largest first then by name, at most `MAX_LISTED`; `more` counts the names left out.
fn listed(by: BTreeMap<&str, usize>) -> (J, usize) {
    let mut v: Vec<(&str, usize)> = by.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let more = v.len().saturating_sub(MAX_LISTED);
    let o: serde_json::Map<String, J> = v.into_iter().take(MAX_LISTED).map(|(k, n)| (k.to_string(), json!(n))).collect();
    (J::Object(o), more)
}

/// The facts of what the call changed since `before` and, when a picture may go out, one of it.
/// Counts its steps into `ctl`. A stop met on the way leaves the step whole and only ends the look.
pub fn look(c: &mut Core, can_see: bool, last: bool, before: Option<&Marks>, ctl: &Progress, tool: &str) -> (J, Vec<ImageData>) {
    let _s = ddc_model::perf::span("ai.see_result");
    let r = look_on(c, can_see, last, before, ctl, tool);
    if !cancel::met() {
        return r;
    }
    // lists read while the stop came may be cut short: nothing kept from them is used again
    let _ = cancel::shielded(|| c.ed.reload());
    (json!({ "picture": "none: the look at the result was stopped; the step itself is whole and in the draft" }), vec![])
}

fn look_on(c: &mut Core, can_see: bool, last: bool, before: Option<&Marks>, ctl: &Progress, tool: &str) -> (J, Vec<ImageData>) {
    let step = |n: u64, key: &str| {
        ctl.set_detail(&format!("{tool}|{key}"));
        ctl.set_total(STEPS);
        ctl.set(n);
    };
    let failed = |why: &str| (json!({ "error": why, "picture": "none: the draft could not be measured" }), vec![]);
    step(0, "job.stage.plan");
    let changed = match (before, c.draft_marks()) {
        (Some(b), Some(a)) => changed_between(b, &a),
        _ => return failed("the changes of this step could not be read"),
    };
    if cancel::requested() {
        return failed("stopped");
    }
    let els = match qspatial::space_of(&c.ed) {
        Ok(sp) => sp.els,
        Err(e) => return failed(&fmt::text(&e)),
    };
    let mine: Vec<&El> = els.iter().filter(|e| changed_el(&changed, e)).collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for e in &mine {
        for k in 0..3 {
            lo[k] = lo[k].min(e.lo[k]);
            hi[k] = hi[k].max(e.hi[k]);
        }
    }
    // counted from the model's difference: deletions and bodiless elements such as rooms too
    let mut seen = json!({});
    // a door and a window share a table: a body says which it is
    let words: HashMap<(&str, i64), &str> = mine.iter().map(|e| ((table_of(e.cat), e.id), e.cat)).collect();
    for (kind, name) in [(RowKind::Created, "added"), (RowKind::Changed, "changed"), (RowKind::Deleted, "deleted")] {
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        for (key, _) in changed.iter().filter(|(e, k)| **k == kind && is_element(&e.0)) {
            let word = words.get(&(key.0.as_str(), key.1)).copied();
            *by.entry(word.unwrap_or_else(|| cat_of_table(&key.0))).or_default() += 1;
        }
        if by.is_empty() {
            continue;
        }
        let (tables, more) = listed(by);
        seen[name] = tables;
        if more > 0 {
            seen[format!("{name}_more")] = json!(more);
        }
    }
    if !mine.is_empty() {
        let size: Vec<J> = (0..3).map(|k| fmt::num(hi[k] - lo[k])).collect();
        seen["box_m"] = json!({ "min": lo.map(fmt::num), "max": hi.map(fmt::num), "size": size });
    }
    if cancel::requested() {
        return failed("stopped");
    }
    step(1, "clash.running");
    let mut rules: BTreeMap<&str, usize> = BTreeMap::new();
    if !changed.is_empty() {
        let scope = CheckScope::Elements(changed.keys().cloned().collect());
        for f in realism::faults(&c.ed.model, &scope).unwrap_or_default() {
            if f.msg_key != MORE_KEY {
                *rules.entry(f.rule).or_default() += 1;
            }
        }
    }
    let (found, found_more) = listed(rules);
    seen["findings_by_rule"] = found;
    if found_more > 0 {
        seen["findings_more"] = json!(found_more);
    }
    if cancel::requested() {
        return failed("stopped");
    }
    step(2, "ai.tool.render_3d");
    // a model that reads no images hears nothing about pictures; the person is told instead
    if !can_see {
        c.picture_skipped(true);
        ctl.set(STEPS);
        return (seen, vec![]);
    }
    let picture = if let Some(why) = critic_hook::no_picture(c) {
        Err(why)
    } else if !last {
        Err("one picture per batch: it comes with the batch's last building step".to_string())
    } else if mine.is_empty() {
        Err("nothing with a 3D body changed".to_string())
    } else {
        let target = if mine.len() <= MAX_FRAMED {
            Target::Refs(mine.iter().map(|e| format!("{}:{}", e.cat, e.id)).collect())
        } else {
            Target::All
        };
        let req = Render3d { target, yaw: Some(215.0), pitch: Some(30.0), ortho: false, max_px: SEEN_PX, picture: None };
        render_off::view3d(&c.ed, c.view.units, &req)
            .map(|r| r.out.image)
            .map_err(|e| format!("no offscreen render: {}", fmt::text(&e)))
    };
    ctl.set(STEPS);
    match picture {
        Ok(img) => {
            seen["picture"] = json!("attached: 3D from the south-west, framed on the changed part");
            (seen, vec![img])
        }
        Err(why) => {
            seen["picture"] = json!(format!("none: {why}"));
            (seen, vec![])
        }
    }
}

/// `reply` with `"key": value` as its last field when it is a JSON object; other text gets the
/// value on a line of its own.
pub fn with_object(reply: &str, key: &str, value: &J) -> String {
    let body = reply.trim_end();
    let is_object = serde_json::from_str::<J>(body).is_ok_and(|v| v.is_object());
    match body.strip_suffix('}') {
        Some(head) if is_object => {
            let sep = if head.trim_end().ends_with('{') { "" } else { "," };
            format!("{head}{sep}{}:{value}}}", J::from(key))
        }
        _ => format!("{reply}\n{key}: {value}"),
    }
}

/// `reply` with the look within `max` characters: the look gives up its parts one by one, named
/// in `cut`, and goes whole when nothing of it fits. The reply is never cut.
pub fn with_look_within(reply: &str, seen: &J, max: usize) -> String {
    let fits = |s: &str| s.chars().count() <= max;
    let whole = with_object(reply, "seen", seen);
    if fits(&whole) {
        return whole;
    }
    let mut left = seen.clone();
    let mut cut: Vec<&str> = vec![];
    for key in ["box_m", "findings_by_rule", "picture", "added", "changed", "deleted"] {
        if left.as_object_mut().and_then(|o| o.remove(key)).is_none() {
            continue;
        }
        cut.push(key);
        left["cut"] = json!(cut);
        let out = with_object(reply, "seen", &left);
        if fits(&out) {
            return out;
        }
    }
    reply.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::session::pure_exec::PureRun;
    use crate::ai::tool_progress;

    fn walls() -> J {
        json!({"title": "Walls", "cat": "wall", "items": [{"a": [100, 100], "b": [105, 100]}, {"a": [103, 100], "b": [108, 100]}]})
    }

    /// A model without images still learns what its step built and what is wrong with it.
    #[test]
    fn a_build_step_answers_with_what_it_built() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = PureRun::of_editor(&fx.ed, "see_result_text");
        let o = run.call("create_elements", &walls());
        assert!(!o.is_error, "{}", o.text);
        assert!(o.images.is_empty());
        let v: J = serde_json::from_str(&o.text).expect("one object");
        let seen = &v["seen"];
        assert_eq!(seen["added"]["wall"], 2, "{}", o.text);
        let size = &seen["box_m"]["size"];
        assert!((size[0].as_f64().unwrap() - 8.0).abs() < 0.5, "two walls from x 100 to 108: {size}");
        assert!(seen["findings_by_rule"].is_object(), "{}", o.text);
        assert!(seen["picture"].is_null(), "a model without vision hears nothing of pictures: {}", o.text);
    }

    fn wall_at(y: f64) -> J {
        json!({"title": "Wall", "cat": "wall", "items": [{"a": [100, y], "b": [105, y]}]})
    }

    fn seen_of(text: &str) -> J {
        serde_json::from_str::<J>(text).expect("one object")["seen"].clone()
    }

    /// Rows written and rolled back stay in the change journal, and so do earlier steps of the
    /// draft: neither is what this call changed.
    #[test]
    fn the_look_names_only_what_this_call_changed() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = PureRun::of_editor(&fx.ed, "see_result_own");
        let o = run.call("create_elements", &wall_at(300.0));
        assert!(!o.is_error, "{}", o.text);
        let c = run.core_mut();
        c.ed.model
            .sql()
            .execute_batch("BEGIN; SAVEPOINT s; UPDATE wall SET height=height+1; ROLLBACK TO s; RELEASE s; COMMIT;")
            .unwrap();
        let journal = c.draft_changes().ids("wall").count();
        assert!(journal > 1, "the journal keeps the rolled back rows: {journal}");
        let o = run.call("create_elements", &wall_at(400.0));
        assert!(!o.is_error, "{}", o.text);
        let seen = seen_of(&o.text);
        assert_eq!(seen["added"], json!({"wall": 1}), "{}", o.text);
        assert!(seen["changed"].is_null(), "{}", o.text);
        assert!(seen["box_m"]["min"][1].as_f64().unwrap() > 390.0, "{}", o.text);
        assert!(seen["box_m"]["size"][0].as_f64().unwrap() < 6.0, "{}", o.text);
    }

    /// An element whose table is not named like its body is seen too.
    #[test]
    fn a_column_is_seen_under_its_own_table() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.model.add_member_type("CHS 88.9x5", &ddc_geom::member::Shape::Pipe { d: 0.0889, t: 0.005 }, "S355").unwrap();
        ed.reload().unwrap();
        let mut run = PureRun::of_editor(&ed, "see_result_column");
        let o = run.call("create_elements", &json!({"title": "Columns", "cat": "column", "items": [{"at": [0, 0]}, {"at": [4, 0]}]}));
        assert!(!o.is_error, "{}", o.text);
        assert_eq!(seen_of(&o.text)["added"]["column"], 2, "{}", o.text);
    }

    /// The look runs under the call's stop: meeting it ends the look, the step stays in the draft.
    #[test]
    fn a_stop_during_the_look_ends_the_look_and_keeps_the_step() {
        let fx = crate::geom_props::tests::fixture();
        // the first call fills the form caches: only a warmed one counts like those that follow
        let o = PureRun::of_editor(&fx.ed, "see_result_warm").call("create_elements", &walls());
        assert!(!o.is_error, "{}", o.text);
        let mut whole = PureRun::of_editor(&fx.ed, "see_result_whole");
        let c0 = cancel::checks();
        let o = whole.call("create_elements", &walls());
        assert!(!o.is_error, "{}", o.text);
        let looks = cancel::checks() - c0;
        // the last checks of the call are the look's; how many the database makes may vary a little
        let told = (0..8).any(|back| {
            let mut run = PureRun::of_editor(&fx.ed, "see_result_stop");
            cancel::trip_at(Some(cancel::checks() + looks - back));
            let o = run.call("create_elements", &walls());
            cancel::trip_at(None);
            assert!(!o.is_error, "{back}: {}", o.text);
            assert_eq!(run.items(), 1, "{back}: the step stays");
            seen_of(&o.text)["picture"].as_str().is_some_and(|p| p.contains("was stopped"))
        });
        assert!(told, "a stop at the end of the call reaches the look");
    }

    #[test]
    fn the_look_counts_its_steps_on_the_running_call() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = PureRun::of_editor(&fx.ed, "see_result_steps");
        let slot = tool_progress::Slot::default();
        let ctl = tool_progress::begin(&slot, "create_elements");
        look(run.core_mut(), false, true, Some(&Marks::new()), &ctl, "create_elements");
        let v = tool_progress::view_of(&slot).expect("the call still runs");
        assert_eq!(v.counts, (STEPS, STEPS));
        assert!(v.detail.contains(": ") && !v.detail.contains("ai.tool."), "{}", v.detail);
    }

    /// Whatever the budget, the reply is one valid object within it and keeps the critic's task.
    #[test]
    fn a_small_result_budget_keeps_the_reply_valid_and_the_critics_note() {
        let fx = crate::geom_props::tests::fixture();
        for max in [500usize, 700, 1000, 1500, 6000] {
            let mut run = PureRun::of_editor(&fx.ed, "see_result_budget");
            run.core_mut().max_chars = max;
            let o = run.call("create_elements", &walls());
            assert!(!o.is_error, "{}", o.text);
            let n = o.text.chars().count();
            assert!(n <= max, "{max}: {n} chars: {}", o.text);
            let v: J = serde_json::from_str(&o.text).expect("one object");
            assert!(v["critic"].as_str().unwrap_or_default().starts_with("critic cycle 1/"), "{max}: {}", o.text);
            assert!(v["seen"].is_object(), "{max}: {}", o.text);
        }
    }

    #[test]
    fn a_look_too_long_gives_up_its_parts_by_name() {
        let seen = json!({"changed": {"wall": 2}, "box_m": {"min": [0, 0, 0]}, "findings_by_rule": {}, "picture": "none: x"});
        let reply = "{\"untrusted\":\"data\",\"item\":1}";
        let whole = with_object(reply, "seen", &seen);
        let max = whole.chars().count();
        assert_eq!(with_look_within(reply, &seen, max), whole);
        let v: J = serde_json::from_str(&with_look_within(reply, &seen, max - 1)).unwrap();
        assert_eq!(v["seen"]["cut"], json!(["box_m"]), "{v}");
        assert_eq!(v["seen"]["changed"]["wall"], 2);
        assert_eq!(with_look_within(reply, &seen, reply.len()), reply);
    }

    /// Counts are the model's difference: a deletion and a room, which have no body, are named.
    #[test]
    fn deletions_and_rooms_are_counted() {
        let row = |table: &str, rowid: i64, kind: RowKind| ddc_model::RowDiff { table: table.into(), rowid, kind, owner: None, cells: vec![] };
        let mut before = Marks::new();
        mark_rows(&ModelDiff { rows: vec![row("wall", 1, RowKind::Created)], truncated: false }, &mut before);
        let mut after = Marks::new();
        mark_rows(&ModelDiff { rows: vec![row("room", 7, RowKind::Created), row("door", 3, RowKind::Deleted)], truncated: false }, &mut after);
        let got = changed_between(&before, &after);
        assert_eq!(got[&("wall".to_string(), 1)], RowKind::Deleted);
        assert_eq!(got[&("door".to_string(), 3)], RowKind::Deleted);
        assert_eq!(got[&("room".to_string(), 7)], RowKind::Created);
    }

    #[test]
    fn a_read_tool_gets_no_look() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = PureRun::of_editor(&fx.ed, "see_result_read");
        let o = run.call("list_levels", &json!({}));
        assert!(!o.text.contains("\"seen\""), "{}", o.text);
    }

    #[test]
    fn the_look_goes_into_an_object_reply_as_its_last_field() {
        let v = json!({"changed": {"wall": 2}});
        let r = with_object("{\"untrusted\":\"data\",\"item\":1}", "seen", &v);
        let j: J = serde_json::from_str(&r).unwrap();
        assert_eq!(j["seen"], v);
        assert!(r.starts_with("{\"untrusted\":\"data\",\"item\":1,"), "{r}");
        assert_eq!(with_object("{}", "seen", &json!(1)), "{\"seen\":1}");
        assert_eq!(with_object("done", "seen", &json!(1)), "done\nseen: 1");
    }

    #[test]
    fn long_lists_name_the_largest_and_count_the_rest() {
        let by: BTreeMap<&str, usize> = (0..MAX_LISTED + 3).map(|i| (["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s", "t"][i % 20], i + 1)).collect();
        let n = by.len();
        let (o, more) = listed(by);
        assert_eq!(o.as_object().unwrap().len() + more, n);
        assert_eq!(o.as_object().unwrap().len(), n.min(MAX_LISTED));
    }
}
