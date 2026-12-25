// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the assistant did, row by row, for a file: the model calls of the last request with the
//! tokens the provider reported, then the tools, Applies and checks of the dialog in order.
//! Built from the same records the dialog and the cost limit read; nothing is estimated here.

use super::after_check::Report;
use super::Entry;
use ddc_ai::TaskJournal;

#[derive(Clone, Debug, PartialEq)]
pub struct Act {
    /// `model`, `tool`, `apply`, `undo` or `check`.
    pub kind: &'static str,
    pub name: String,
    pub ok: Option<bool>,
    pub ms: Option<u64>,
    pub tokens_in: Option<u64>,
    pub tokens_cached: Option<u64>,
    pub tokens_out: Option<u64>,
    /// The server's charge when it reported one, else the estimate at the connection prices.
    pub cost: Option<f64>,
    pub detail: String,
}

impl Act {
    fn new(kind: &'static str, name: String) -> Act {
        Act {
            kind,
            name,
            ok: None,
            ms: None,
            tokens_in: None,
            tokens_cached: None,
            tokens_out: None,
            cost: None,
            detail: String::new(),
        }
    }
}

pub fn collect(log: &[Entry], j: &TaskJournal, after: &[Report]) -> Vec<Act> {
    let mut out: Vec<Act> = j
        .steps
        .iter()
        .map(|s| Act {
            ok: Some(true),
            ms: Some(s.ms),
            tokens_in: Some(s.tokens_in),
            tokens_cached: Some(s.tokens_cached),
            tokens_out: Some(s.tokens_out),
            cost: s.charged.or(s.cost),
            detail: s.tools.join(" "),
            ..Act::new("model", s.model.clone())
        })
        .collect();
    for e in log {
        match e {
            Entry::Tool(s) => out.push(Act {
                ok: s.ok,
                ms: s.ms.map(u64::from),
                detail: s.err.clone().unwrap_or_default(),
                ..Act::new("tool", s.name.clone())
            }),
            Entry::Applied(r) => {
                let cats: Vec<String> = r.cats.iter().map(|(c, n)| format!("{c}:{n}")).collect();
                out.push(Act {
                    ok: Some(true),
                    detail: cats.join(" "),
                    ..Act::new(if r.undone { "undo" } else { "apply" }, r.op_seq.to_string())
                });
                if let Some(a) = after.iter().find(|a| a.op_seq == r.op_seq) {
                    let mut rules: Vec<&str> = a.found.iter().map(|f| f.rule).collect();
                    rules.dedup();
                    out.push(Act {
                        ok: Some(!a.failed && a.found.is_empty()),
                        detail: format!("{} {}", a.count(), rules.join(" ")).trim_end().to_string(),
                        ..Act::new("check", r.op_seq.to_string())
                    });
                }
            }
            _ => {}
        }
    }
    out
}

fn cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn opt<T: ToString>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_default()
}

/// Header and one line per act; what is unknown is an empty cell, never zero.
pub fn to_csv(acts: &[Act]) -> String {
    let mut s = String::from("n,kind,name,ok,ms,tokens_in,tokens_cached,tokens_out,cost,detail\n");
    for (i, a) in acts.iter().enumerate() {
        s.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            i + 1,
            a.kind,
            cell(&a.name),
            opt(a.ok),
            opt(a.ms),
            opt(a.tokens_in),
            opt(a.tokens_cached),
            opt(a.tokens_out),
            a.cost.map(|c| format!("{c:.6}")).unwrap_or_default(),
            cell(&a.detail)
        ));
    }
    s
}

pub fn to_json(acts: &[Act]) -> serde_json::Value {
    acts.iter()
        .map(|a| {
            serde_json::json!({
                "kind": a.kind, "name": a.name, "ok": a.ok, "ms": a.ms,
                "tokens_in": a.tokens_in, "tokens_cached": a.tokens_cached,
                "tokens_out": a.tokens_out, "cost": a.cost, "detail": a.detail,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{receipt, steps};
    use ddc_model::checks::{Finding, Fix, Severity};

    fn step(ok: Option<bool>, err: Option<&str>) -> steps::Step {
        steps::Step {
            name: "create_walls".into(),
            ok,
            started_ms: 0,
            ms: ok.map(|_| 40),
            err: err.map(str::to_string),
            seq: 1,
        }
    }

    fn rec(undone: bool) -> receipt::Receipt {
        receipt::Receipt {
            op_seq: 5,
            stamp: 1,
            n: 4,
            cats: vec![("wall".into(), 4)],
            ids: vec![],
            undone,
            drafts: vec![],
            keep: vec![],
        }
    }

    #[test]
    fn the_log_lists_calls_tools_applies_and_checks_with_reported_tokens() {
        let mut j = TaskJournal::new("a house");
        j.steps.push(ddc_ai::StepRecord {
            n: 1,
            role: ddc_ai::StepRole::Executor,
            model: "m1".into(),
            tokens_in: 12_000,
            tokens_cached: 9_000,
            tokens_out: 800,
            cost: Some(0.05),
            charged: Some(0.04),
            ms: 900,
            tools: vec!["create_walls".into(), "add_doors".into()],
            loaded: 0,
            fixed: 0,
        });
        let r = rec(false);
        let f = Finding {
            rule: "wall_free_end",
            severity: Severity::Warning,
            elements: vec![("wall".into(), 1)],
            at: None,
            measure: None,
            msg_key: "ai.check.wall_free_end",
            args: vec![],
            fix: Fix::None,
        };
        let after = [Report { op_seq: 5, found: vec![f], failed: false }];
        let log = vec![
            Entry::User("a house".into()),
            Entry::Tool(step(Some(true), None)),
            Entry::Tool(step(Some(false), Some("no level, \"L9\""))),
            Entry::Applied(r),
        ];
        let acts = collect(&log, &j, &after);
        let kinds: Vec<&str> = acts.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, ["model", "tool", "tool", "apply", "check"]);
        assert_eq!(acts[0].cost, Some(0.04), "the server's charge before the estimate");
        assert_eq!((acts[0].tokens_in, acts[0].tokens_cached, acts[0].tokens_out), (Some(12_000), Some(9_000), Some(800)));
        assert_eq!(acts[4].detail, "1 wall_free_end");
        let csv = to_csv(&acts);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[1], "1,model,m1,true,900,12000,9000,800,0.040000,create_walls add_doors");
        assert_eq!(lines[3], "3,tool,create_walls,false,40,,,,,\"no level, \"\"L9\"\"\"");
        assert_eq!(lines[4], "4,apply,5,true,,,,,,wall:4");
        let json = to_json(&acts);
        assert_eq!(json[1]["tokens_in"], serde_json::Value::Null, "a tool has no tokens of its own");
        assert_eq!(json[0]["tokens_cached"], 9000);
        let undone = [Entry::Applied(rec(true))];
        assert_eq!(collect(&undone, &TaskJournal::new(""), &[])[0].kind, "undo");
    }
}
