// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the model sees after a building tool (`author_scene`, `create_elements`) without a
//! window: the changed part of the draft as facts (box, counts by category, findings of the
//! realism rules on it: clashes, free ends, unhosted openings, whatever the rules find) and, when
//! the model reads images, one small offscreen view framed on it. A missing picture says why.

use super::critic_hook;
use super::fmt;
use super::qspatial::{self, El};
use super::render_off;
use super::render_req::{Render3d, Target};
use super::session::Core;
use ddc_ai::ImageData;
use ddc_model::checks::{realism, CheckScope};
use ddc_model::Changes;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

/// Categories and rules listed; the rest are counted.
const MAX_LISTED: usize = ddc_ai::limits::SEEN_LISTED.us();
/// Changed bodies the view frames one by one; past it the view frames the whole draft.
const MAX_FRAMED: usize = ddc_ai::limits::SEEN_FRAMED.us();
/// Low resolution on purpose: building tools run often.
const SEEN_PX: u32 = 384;
/// The summary a rule adds when its cap cut its findings: not a finding of its own.
const MORE_KEY: &str = "ai.check.more";

fn changed_el(changed: &Changes, e: &El) -> bool {
    let table = qspatial::body_table(e.cat).unwrap_or(e.cat);
    changed.all || changed.whole(table) || changed.rows.get(table).is_some_and(|r| r.contains(&e.id))
}

/// Counts, largest first then by name, at most `MAX_LISTED`; `more` counts the names left out.
fn listed(by: BTreeMap<&str, usize>) -> (J, usize) {
    let mut v: Vec<(&str, usize)> = by.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let more = v.len().saturating_sub(MAX_LISTED);
    let o: serde_json::Map<String, J> = v.into_iter().take(MAX_LISTED).map(|(k, n)| (k.to_string(), json!(n))).collect();
    (J::Object(o), more)
}

/// The facts of the changed part and, when `can_see`, its picture.
pub fn look(c: &mut Core, can_see: bool) -> (J, Vec<ImageData>) {
    if true {
        let _ = (&c, can_see);
        return (json!({}), vec![]);
    }
    let _s = ddc_model::perf::span("ai.see_result");
    let changed = c.draft_changes();
    let els = match qspatial::space_of(&c.ed) {
        Ok(sp) => sp.els,
        Err(e) => return (json!({ "error": fmt::text(&e), "picture": "none: the draft could not be measured" }), vec![]),
    };
    let mine: Vec<&El> = els.iter().filter(|e| changed_el(&changed, e)).collect();
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for e in &mine {
        *by.entry(e.cat).or_default() += 1;
        for k in 0..3 {
            lo[k] = lo[k].min(e.lo[k]);
            hi[k] = hi[k].max(e.hi[k]);
        }
    }
    let (cats, cats_more) = listed(by);
    let mut seen = json!({ "changed": cats });
    if cats_more > 0 {
        seen["changed_more"] = json!(cats_more);
    }
    if !mine.is_empty() {
        seen["box_m"] = json!({
            "min": lo.map(fmt::num),
            "max": hi.map(fmt::num),
            "size": [0, 1, 2].map(|k| fmt::num(hi[k] - lo[k])),
        });
    }
    let scope = if changed.all {
        CheckScope::All
    } else {
        CheckScope::Elements(changed.rows.iter().flat_map(|(t, ids)| ids.iter().map(move |id| (t.clone(), *id))).collect())
    };
    let mut rules: BTreeMap<&str, usize> = BTreeMap::new();
    if !changed.is_empty() {
        for f in realism::critique(&c.ed.model, &scope).unwrap_or_default() {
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
    let picture = if !can_see {
        Err("the model in use reads no images; these facts stand for the view".to_string())
    } else if !critic_hook::flag(c, critic_hook::POLICY_SNAP) {
        Err(format!("pictures after a step are off in this project ({})", critic_hook::POLICY_SNAP))
    } else if mine.is_empty() {
        Err("nothing with a 3D body changed".to_string())
    } else {
        let target = if mine.len() <= MAX_FRAMED {
            Target::Refs(mine.iter().map(|e| format!("{}:{}", e.cat, e.id)).collect())
        } else {
            Target::All
        };
        let req = Render3d { target, yaw: Some(215.0), pitch: Some(30.0), ortho: false, max_px: SEEN_PX };
        render_off::view3d(&c.ed, c.view.units, &req)
            .map(|r| r.out.image)
            .map_err(|e| format!("no offscreen render: {}", fmt::text(&e)))
    };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::session::pure_exec::PureRun;

    fn walls() -> J {
        json!({"title": "Walls", "cat": "wall", "items": [{"a": [100, 100], "b": [105, 100]}, {"a": [103, 100], "b": [108, 100]}]})
    }

    /// A model without images still learns what its step built and what is wrong with it.
    #[test]
    fn a_build_step_answers_with_what_it_built_and_why_there_is_no_picture() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = PureRun::of_editor(&fx.ed, "see_result_text");
        let o = run.call("create_elements", &walls());
        assert!(!o.is_error, "{}", o.text);
        assert!(o.images.is_empty());
        let v: J = serde_json::from_str(&o.text).expect("one object");
        let seen = &v["seen"];
        assert_eq!(seen["changed"]["wall"], 2, "{}", o.text);
        let size = &seen["box_m"]["size"];
        assert!((size[0].as_f64().unwrap() - 8.0).abs() < 0.5, "two walls from x 100 to 108: {size}");
        assert!(seen["findings_by_rule"].is_object(), "{}", o.text);
        assert!(seen["picture"].as_str().unwrap().starts_with("none: the model in use reads no images"), "{}", o.text);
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
