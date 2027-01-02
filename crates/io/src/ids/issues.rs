// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Issues (BCF topics) from a failed IDS check: one per failing specification, linking its
//! failing elements, so a re-export of the same check updates the issue and never doubles it.

use ddc_model::{ElKey, Topic, TopicElem, Viewpoint};

use super::report::Labels;
use super::{Card, Report, SpecResult};

/// `Topic::source` of every issue made here.
pub const SOURCE: &str = "check:ids";
/// Elements one issue links.
pub const ELEMS_MAX: usize = 500;
/// Reasons written into one issue's description.
pub const REASONS_MAX: usize = 20;

/// The identity of a specification inside its source: stable across checks of the same IDS.
pub fn source_key(s: &SpecResult) -> String {
    format!("{}|{}", s.name, s.applies_to)
}

fn priority(c: Card) -> &'static str {
    match c {
        Card::Prohibited => "critical",
        Card::Required => "high",
        Card::Optional => "normal",
    }
}

fn description(s: &SpecResult, source_name: &str, l: &Labels) -> String {
    let mut d: Vec<String> = vec![];
    if !s.instructions.is_empty() {
        d.push(s.instructions.clone());
    }
    d.push(format!(
        "{}: {} | {}: {} | {}: {}",
        l.applicable,
        s.applicable.len(),
        l.passed,
        s.passed(),
        l.failing,
        s.fails.len()
    ));
    d.push(format!("{}: {}", l.source, source_name));
    match s.card {
        Card::Required if s.applicable.is_empty() => d.push(l.none_required.clone()),
        Card::Prohibited if !s.applicable.is_empty() => d.push(l.prohibited_found.clone()),
        _ => {}
    }
    for f in s.fails.iter().take(REASONS_MAX) {
        let why: Vec<String> = f.reasons.iter().map(|r| l.reason_text(r)).collect();
        d.push(format!("{}: {}", f.label, why.join("; ")));
    }
    if s.fails.len() > REASONS_MAX {
        let more = (s.fails.len() - REASONS_MAX).to_string();
        d.push(l.more.replace("{n}", &more));
    }
    d.join("\n")
}

/// One topic per specification that does not pass. `view` gives the camera framing the linked
/// elements (the app has the model for it); `None` leaves the topic without a camera.
pub fn topics(
    r: &Report,
    source_name: &str,
    view: &dyn Fn(&[ElKey]) -> Option<Viewpoint>,
) -> Vec<Topic> {
    topics_with(r, source_name, &Labels::default(), view)
}

pub fn topics_with(
    r: &Report,
    source_name: &str,
    l: &Labels,
    view: &dyn Fn(&[ElKey]) -> Option<Viewpoint>,
) -> Vec<Topic> {
    let mut out = vec![];
    for s in r.specs.iter().filter(|s| !s.ok()) {
        let mut keys: Vec<ElKey> = vec![];
        let mut seen = std::collections::HashSet::new();
        for f in &s.fails {
            if keys.len() == ELEMS_MAX {
                break;
            }
            if seen.insert(f.key.clone()) {
                keys.push(f.key.clone());
            }
        }
        let name = if s.name.is_empty() { l.unnamed.as_str() } else { s.name.as_str() };
        let mut t = Topic::new(name);
        t.description = description(s, source_name, l);
        t.priority = priority(s.card).to_string();
        t.source = SOURCE.to_string();
        t.source_key = source_key(s);
        t.elements = keys.iter().map(|k| TopicElem::local(&k.0, k.1)).collect();
        if !keys.is_empty() {
            t.viewpoint = view(&keys);
        }
        out.push(t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{Fail, Reason, Report, SpecResult};

    fn spec(name: &str, card: Card, fails: usize) -> SpecResult {
        SpecResult {
            name: name.to_string(),
            description: String::new(),
            instructions: "Do it".to_string(),
            card,
            applies_to: "IfcWall".to_string(),
            applicable: (0..3).map(|i| ("wall".to_string(), i)).collect(),
            fails: (0..fails)
                .map(|i| Fail {
                    key: ("wall".to_string(), i as i64 + 1),
                    label: format!("W{i}"),
                    reasons: vec![Reason { code: "missing", facet: "Pset.X".to_string(), found: vec![] }],
                })
                .collect(),
            unknown: vec![],
        }
    }

    #[test]
    fn one_topic_per_failing_spec_with_stable_key() {
        let r = Report {
            title: String::new(),
            specs: vec![spec("ok", Card::Optional, 0), spec("bad", Card::Required, 2)],
            elements: 3,
            unread: vec![],
        };
        let vp = Viewpoint { dir: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0], fov: 45.0, ..Viewpoint::default() };
        let v2 = vp.clone();
        let t = topics(&r, "a.ids", &move |_| Some(v2.clone()));
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].title, "bad");
        assert_eq!(t[0].source, "check:ids");
        assert_eq!(t[0].source_key, "bad|IfcWall");
        assert_eq!(t[0].priority, "high");
        assert_eq!(t[0].elements.len(), 2);
        assert_eq!(t[0].viewpoint, Some(vp));
        assert!(t[0].description.contains("W0: missing Pset.X"));
        let again = topics(&r, "a.ids", &|_| None);
        assert_eq!(again[0].source_key, t[0].source_key);
        assert!(again[0].viewpoint.is_none());
    }

    #[test]
    fn elements_are_capped() {
        let r = Report { title: String::new(), specs: vec![spec("many", Card::Prohibited, ELEMS_MAX + 40)], elements: 0, unread: vec![] };
        let t = topics(&r, "a.ids", &|_| None);
        assert_eq!(t[0].elements.len(), ELEMS_MAX);
        assert_eq!(t[0].priority, "critical");
    }
}
