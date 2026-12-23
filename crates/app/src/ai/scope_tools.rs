// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `scope_get`, `scope_set_intent`, `scope_set_fact`: the work wanted and the facts it needs.
//! The person's words stay as they are, a fact taken from them quotes them, and only a person
//! confirms a fact.

use super::fmt::{self, Out};
use super::modify_cmds::add_op;
use super::modify_plan::ToolAct;
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::scope::{
    evidence_in, Effective, Fact, FactSource, FactSpec, Found, Intent, IntentSpec, Known, Moment,
    Subject, GROUP, MEASURE, PLACE, PROJECT, TYPES, ZONE,
};
use ddc_model::Model;
use serde_json::{json, Value as J};
use web_time::{SystemTime, UNIX_EPOCH};

/// Most characters of this chat kept to check quotes against.
const WORDS_KEPT: usize = 40_000;

/// One change to the wanted work, fixed at the call: Apply writes what the preview showed.
#[derive(Clone, Debug, PartialEq)]
pub enum ScopeEdit {
    Intent(IntentSpec),
    /// Wanted, not here, or (`None`) as inherited.
    On {
        intent: i64,
        on: Vec<Subject>,
        wanted: Option<bool>,
    },
    Fact(FactSpec),
}

impl ScopeEdit {
    pub fn run(&self, m: &mut Model) -> Result<(), ddc_model::Error> {
        match self {
            ScopeEdit::Intent(s) => {
                m.add_intent(s)?;
            }
            ScopeEdit::On {
                intent,
                on,
                wanted: Some(w),
            } => {
                m.set_intent_on(*intent, on, *w)?;
            }
            ScopeEdit::On {
                intent,
                on,
                wanted: None,
            } => {
                m.clear_intent_on(*intent, on)?;
            }
            ScopeEdit::Fact(f) => {
                m.set_fact(f)?;
            }
        }
        Ok(())
    }
}

/// Keeps what the person wrote in this chat for the quote check, oldest dropped first.
pub fn remember(words: &mut Vec<String>, text: &str) {
    words.push(text.to_string());
    while words.len() > 1 && words.iter().map(|w| w.chars().count()).sum::<usize>() > WORDS_KEPT {
        words.remove(0);
    }
}

fn bad(path: &str, why: &str) -> String {
    format!("args.{path}: {why}")
}

fn since_epoch() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn uid(seed: &str) -> String {
    ddc_model::new_guid(&format!("{seed}{}", since_epoch().as_nanos()))
}

/// `project`, `zone:3`, `group:2`, `place:1`, `measure:4`, `wall_type:5` or an element reference,
/// with `/layer:N` or `/face:NAME` for a part.
fn subject(c: &Core, text: &str) -> Result<Subject, String> {
    let (head, part) = text.trim().split_once('/').unwrap_or((text.trim(), ""));
    if head == PROJECT {
        return Ok(Subject::part(PROJECT, 0, part));
    }
    let (word, n) = head.split_once(':').ok_or("needs project or kind:id")?;
    let kind = match word {
        "group" => Some(GROUP),
        ZONE | PLACE | MEASURE => Some(word),
        w if TYPES.contains(&w) => Some(w),
        _ => None,
    };
    let Some(k) = kind else {
        let (f, id) = super::elem_tools::elem_of(c, &json!({ "ref": head }))?;
        return Ok(Subject::part(f.table, id, part));
    };
    let id = n
        .trim()
        .parse::<i64>()
        .map_err(|_| super::elem_tools::bad_id(n))?;
    Ok(Subject::part(k, id, part))
}

/// A subject that stands in the model.
fn known(c: &Core, v: &J, path: &str) -> Result<Subject, String> {
    let text = v.as_str().ok_or_else(|| bad(path, "needs text"))?;
    let s = subject(c, text).map_err(|e| bad(path, &e))?;
    c.ed.model
        .scope_chain(&s)
        .map_err(|e| CmdError::wire(ErrorCode::NotFound, e.to_string()))?;
    Ok(s)
}

fn name(s: &Subject) -> String {
    let head = match s.kind.as_str() {
        PROJECT => PROJECT.to_string(),
        GROUP => format!("group:{}", s.id),
        k => format!("{k}:{}", s.id),
    };
    if s.part.is_empty() {
        head
    } else {
        format!("{head}/{}", fmt::text(&s.part))
    }
}

fn intent_json(f: &Found<Intent>) -> J {
    let i = &f.value;
    json!({
        "id": i.id, "text": fmt::text(&i.text), "done": i.done,
        "from": name(&f.from), "inherited": f.inherited,
    })
}

fn fact_json(f: &Found<Fact>) -> J {
    let s = &f.value.spec;
    let mut o = json!({
        "name": fmt::text(&s.name), "value": fmt::text(&s.value), "unit": fmt::text(&s.unit),
        "moment": s.moment.key(), "source": s.source.key(), "counts": f.value.counts(),
        "confirmed": f.value.confirmed_by.is_some(),
        "from": name(&f.from), "inherited": f.inherited,
    });
    if let Some((lo, hi)) = s.range {
        o["range"] = json!([lo, hi]);
    }
    if !s.evidence.is_empty() {
        o["evidence"] = json!(fmt::text(&s.evidence));
    }
    o
}

fn known_json(k: &Known) -> J {
    let layers: Vec<J> = k
        .layers
        .iter()
        .map(|l| {
            json!({
                "pos": l.pos, "material": fmt::text(&l.material),
                "thickness": l.thickness, "function": l.function,
            })
        })
        .collect();
    json!({
        "layers": layers,
        "type": k.type_table.map(|(t, i)| format!("{t}:{i}")),
        "type_uid": k.type_uid, "build_hash": k.build_hash,
        "before": k.before, "after": k.after,
        "created_phase": k.created_phase.as_deref().map(fmt::text),
        "demolished_phase": k.demolished_phase.as_deref().map(fmt::text),
    })
}

fn put_effective(o: &mut Out, e: &Effective) {
    o.list(
        "intents",
        &e.intents.iter().map(intent_json).collect::<Vec<_>>(),
    );
    o.list(
        "not_here",
        &e.excluded.iter().map(intent_json).collect::<Vec<_>>(),
    );
    o.list("facts", &e.facts.iter().map(fact_json).collect::<Vec<_>>());
    let conflicts: Vec<J> = e
        .conflicts
        .iter()
        .map(|v| J::Array(v.iter().map(fact_json).collect()))
        .collect();
    o.list("conflicts", &conflicts);
}

pub fn scope_get(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let mut o = Out::new(c.max_chars);
    if !a["on"].is_null() {
        let s = known(c, &a["on"], "on")?;
        let m = &c.ed.model;
        let e = m.scope_effective(&s).map_err(|e| e.to_string())?;
        let k = m.scope_known(&s).map_err(|e| e.to_string())?;
        o.put("on", &json!(name(&s)));
        o.put("known", &known_json(&k));
        put_effective(&mut o, &e);
        return Ok(o.finish().into());
    }
    let m = &c.ed.model;
    let rows: Vec<J> = m
        .intents()
        .map_err(|e| e.to_string())?
        .iter()
        .map(|i| {
            json!({
                "id": i.id, "text": fmt::text(&i.text), "done": i.done,
                "on": i.on.iter().map(name).collect::<Vec<_>>(),
                "not_on": i.except.iter().map(name).collect::<Vec<_>>(),
            })
        })
        .collect();
    o.put("total", &json!(rows.len()));
    o.list("intents", &rows);
    Ok(o.finish().into())
}

/// The quote stands, as it is, in what the person wrote in this chat or in work already in the
/// project. Work the assistant drafted itself does not count.
fn quoted(c: &Core, words: &str) -> Result<bool, String> {
    if c.user_words.iter().any(|t| evidence_in(t, words)) {
        return Ok(true);
    }
    let drafted: Vec<&str> = c
        .plan
        .items
        .iter()
        .filter_map(|i| match &i.op {
            PlanOp::Tool(ToolAct::Scope(ScopeEdit::Intent(s))) => Some(s.uid.as_str()),
            _ => None,
        })
        .collect();
    let all = c.ed.model.intents().map_err(|e| e.to_string())?;
    Ok(all
        .iter()
        .any(|i| !drafted.contains(&i.uid.as_str()) && evidence_in(&i.text, words)))
}

pub fn scope_set_intent(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let list = a["on"].as_array().filter(|l| !l.is_empty());
    let list = list.ok_or_else(|| bad("on", "needs at least one place"))?;
    let mut on = Vec::with_capacity(list.len());
    for (i, v) in list.iter().enumerate() {
        on.push(known(c, v, &format!("on[{i}]"))?);
    }
    let text = a["text"].as_str().map(str::trim).filter(|t| !t.is_empty());
    let edit = match (a["intent"].as_i64(), text) {
        (Some(id), None) => {
            let have = c.ed.model.intent(id).map_err(|_| {
                CmdError::wire(
                    ErrorCode::NotFound,
                    format!("no intent {id}; scope_get lists them"),
                )
            })?;
            let wanted = match a["state"].as_str().unwrap_or("wanted") {
                "wanted" => Some(true),
                "not_here" => Some(false),
                "inherit" => None,
                _ => return Err(bad("state", "needs wanted, not_here or inherit")),
            };
            if wanted != Some(true) && have.on.iter().all(|s| on.contains(s)) {
                return Err(bad(
                    "on",
                    "is the only place of this work; set another place first",
                ));
            }
            ScopeEdit::On {
                intent: id,
                on,
                wanted,
            }
        }
        (None, Some(text)) => {
            if !quoted(c, text)? {
                return Err(bad(
                    "text",
                    "must be the person's own words, copied as they wrote them",
                ));
            }
            ScopeEdit::Intent(IntentSpec {
                uid: uid(text),
                text: text.to_string(),
                lang: String::new(),
                author: cx.actor.to_string(),
                at: since_epoch().as_secs() as i64,
                on,
            })
        }
        _ => {
            return Err(bad(
                "text",
                "give either text (new work) or intent (work already there)",
            ))
        }
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Scope(edit)))
}

pub fn scope_set_fact(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let s = known(c, &a["on"], "on")?;
    let text = |k: &str| a[k].as_str().map(str::trim).unwrap_or_default().to_string();
    // the assistant never enters, draws or measures: it quotes or it assumes
    let source = match a["source"].as_str() {
        Some("extracted") => FactSource::Extracted,
        Some("assumed") => FactSource::Assumed,
        _ => return Err(bad("source", "needs extracted or assumed")),
    };
    let evidence = a["evidence"].as_str().unwrap_or_default().to_string();
    if source == FactSource::Extracted && !quoted(c, &evidence)? {
        return Err(bad(
            "evidence",
            "must be an exact quote of what the person wrote",
        ));
    }
    let range = match a["range"].as_array() {
        None => None,
        Some(v) => match (
            v.len(),
            v.first().and_then(J::as_f64),
            v.get(1).and_then(J::as_f64),
        ) {
            (2, Some(lo), Some(hi)) if lo <= hi => Some((lo, hi)),
            _ => return Err(bad("range", "needs [low, high]")),
        },
    };
    let moment = Moment::parse(a["moment"].as_str().unwrap_or_default())
        .ok_or_else(|| bad("moment", "needs before or after, or leave it out"))?;
    let (n, value, unit) = (text("name"), text("value"), text("unit"));
    // the same call on the same model gives the same id
    let key = match c.ed.model.element_key(&s.kind, s.id) {
        Ok(Some((k, _))) => k,
        _ => ddc_model::minted_key(&s.kind, s.id),
    };
    let seed = format!(
        "fact|{key}|{}|{}|{n}|{value}|{evidence}",
        s.part,
        moment.key()
    );
    let f = FactSpec {
        uid: ddc_model::new_guid(&seed),
        moment,
        range,
        source,
        evidence,
        ..FactSpec::new(s, &n, &value, &unit)
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Scope(ScopeEdit::Fact(f))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::session::pure_exec::PureRun;

    fn run_with(tag: &str, words: &str) -> (PureRun, i64) {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let level = ed.model.add_level("Scope", 30.0).unwrap();
        let layer = ddc_model::LayerSpec {
            material: "brick".into(),
            thickness: 0.2,
        };
        let wall_type = ed.model.add_wall_type("scope", &[layer]).unwrap();
        let spec = ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (5.0, 0.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        };
        let w = ed.model.add_wall(&spec).unwrap();
        ed.reload().unwrap();
        let mut run = PureRun::of_editor(&ed, tag);
        run.core_mut().user_words = vec![words.to_string()];
        (run, w)
    }

    #[test]
    fn the_persons_words_become_work_and_a_made_up_text_is_refused() {
        let (mut run, w) = run_with("scope_words", "Please repaint this wall in two coats.");
        let on = json!([format!("wall:{w}")]);
        let made_up = json!({"title": "T", "text": "Plaster the wall", "on": on});
        assert!(
            run.call("scope_set_intent", &made_up).is_error,
            "not the person's words"
        );
        let o = run.call(
            "scope_set_intent",
            &json!({"title": "T", "text": "repaint this wall", "on": on}),
        );
        assert!(!o.is_error, "{}", o.text);
        let g = run.call("scope_get", &json!({"on": format!("wall:{w}")}));
        assert!(g.text.contains("repaint this wall"), "{}", g.text);
        let gone = json!({"title": "T", "text": "repaint this wall", "on": ["wall:9999"]});
        assert!(run.call("scope_set_intent", &gone).is_error, "unknown wall");
    }

    #[test]
    fn a_fact_needs_an_exact_quote_and_is_never_confirmed_by_the_assistant() {
        let (mut run, w) = run_with("scope_fact", "Please repaint this wall in two coats.");
        let args = |source: &str, evidence: &str| {
            json!({
                "title": "T", "on": format!("wall:{w}"), "name": "coats", "value": "2",
                "source": source, "evidence": evidence,
            })
        };
        assert!(
            run.call("scope_set_fact", &args("extracted", "in three coats"))
                .is_error
        );
        assert!(run.call("scope_set_fact", &args("extracted", "")).is_error);
        for source in ["measured", "entered", "drawn", "document"] {
            assert!(
                run.call("scope_set_fact", &args(source, "two coats"))
                    .is_error,
                "{source}"
            );
        }
        let mut signed = args("extracted", "two coats");
        signed["confirmed_by"] = json!("someone");
        assert!(
            run.call("scope_set_fact", &signed).is_error,
            "no field to confirm with"
        );
        let o = run.call("scope_set_fact", &args("extracted", "two coats"));
        assert!(!o.is_error, "{}", o.text);
        let m = &run.core_mut().ed.model;
        let e = m.scope_effective(&Subject::new("wall", w)).unwrap();
        assert!(!e.facts[0].value.counts(), "waits for a person");
        assert_eq!(e.facts[0].value.confirmed_by, None);
    }

    #[test]
    fn drafted_work_is_no_source_to_quote() {
        let (mut run, w) = run_with("scope_draft", "Repaint this wall.");
        let on = json!([format!("wall:{w}")]);
        let o = run.call(
            "scope_set_intent",
            &json!({"title": "T", "text": "Repaint", "on": on}),
        );
        assert!(!o.is_error, "{}", o.text);
        run.core_mut().user_words.clear();
        let again = json!({"title": "T", "text": "Repaint", "on": on});
        assert!(run.call("scope_set_intent", &again).is_error);
    }

    #[test]
    fn the_chat_words_keep_the_newest() {
        let mut w = vec![];
        remember(&mut w, &"a".repeat(WORDS_KEPT));
        remember(&mut w, "new");
        assert_eq!(w, ["new"]);
    }
}
