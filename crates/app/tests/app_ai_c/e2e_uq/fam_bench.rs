// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family fidelity bench with a real model: each of the 30 requests of
//! `ddc_model::family_fidelity::SET` goes to the model as one chat turn (one attempt; the
//! repair loop of the tools may correct a refused draft inside it), the plan is applied, and the
//! newest family is measured with `facts::expect`. Needs `UQ_URL`, `UQ_MODEL`, `UQ_KEY` (see
//! `Live`); without them the test says SKIP and passes. `UQ_ONLY=key,key` picks requests,
//! `UQ_CAP` with `UQ_PRICES` stops the spend. `FAMBENCH_OUT` gets one json line per request and
//! `FAMBENCH_SUMMARY` a markdown table. The key is never printed.
//! A refused account (key or money) ends the run red at once; that request is not scored.

use super::*;
use ddc_geom::component::facts::expect::{check, Score as Fit};
use ddc_geom::component::Family;
use ddc_model::family_fidelity::SET;

/// Never more requests than this, whatever the set grows to.
const MAX_REQUESTS: usize = 30;

fn built(ed: &Editor, before: &[i64]) -> Result<Family, String> {
    let all = ed.model.families().map_err(|e| e.to_string())?;
    let (id, _) = all.into_iter().filter(|f| !before.contains(&f.0)).max_by_key(|f| f.0).ok_or("no family was built")?;
    let text = ed.model.family_def(id).map_err(|e| e.to_string())?;
    Family::parse(&text).map_err(|e| format!("the family text does not parse: {e:?}"))
}

fn one(key: &'static str, spec: &J, live: &Live) -> (Fit, Tokens, u128, Vec<String>) {
    let t = Instant::now();
    let none = |why: String, tk: Tokens| (Fit { met: 0, total: 1, misses: vec![why.clone()] }, tk, t.elapsed().as_millis(), vec![why]);
    let prompt: &'static str = Box::leak(spec["request"].as_str().unwrap_or_default().to_string().into_boxed_str());
    let case = Case { id: key, area: "family", base: "", prompt, calls: "[]", ifc: None, intent: |_, _| Ok(()) };
    let mut ed = Editor::new_in_memory().unwrap();
    let before: Vec<i64> = ed.model.families().unwrap_or_default().into_iter().map(|f| f.0).collect();
    let (mut s, results, tokens) = match catch_unwind(AssertUnwindSafe(|| run_live(&mut ed, &case, live))) {
        Ok(x) => x,
        Err(e) => return none(format!("session: {}", panic_text(&e)), Tokens::default()),
    };
    let refused = results.iter().filter(|r| r.1).count();
    let applied = match catch_unwind(AssertUnwindSafe(|| apply(&mut s, &mut ed))) {
        Ok(r) => r,
        Err(e) => Err(panic_text(&e)),
    };
    if let Err(e) = applied {
        return none(format!("apply: {e} (refused tool calls: {refused})"), tokens);
    }
    match built(&ed, &before) {
        Ok(f) => {
            let sc = check(&f, &spec["expect"]);
            let why = sc.misses.clone();
            (sc, tokens, t.elapsed().as_millis(), why)
        }
        Err(e) => none(e, tokens),
    }
}

/// What a run of the bench found: the requests the model answered, and why it ended early.
struct Run {
    lines: Vec<J>,
    rows: Vec<String>,
    head: String,
    /// A request got no answer; it is not counted and the run is red.
    refused: Option<String>,
}

fn bench(live: &Live, only: &[String]) -> Run {
    let (mut rows, mut lines, mut share_sum, mut sum) = (vec![], vec![], 0.0, Tokens::default());
    let (mut stopped, mut refused) = (None, None);
    let picked: Vec<_> = SET.iter().filter(|e| only.is_empty() || only.iter().any(|o| o == e.0)).take(MAX_REQUESTS).collect();
    for &&(key, src) in &picked {
        if live.spent() >= live.cap {
            stopped = Some(stopped_at_cap(lines.len(), picked.len()));
            break;
        }
        let spec: J = serde_json::from_str(src).expect("the bench request parses");
        let (sc, tk, ms, why) = one(key, &spec, live);
        if let Some((what, e)) = tk.unanswered {
            sum.input += tk.input;
            sum.output += tk.output;
            // the money cap is a planned end, not a red run
            if e == AT_CAP {
                stopped = Some(stopped_at_cap(lines.len(), picked.len()));
            } else {
                let why = format!("{what} at {key}: {e}");
                (refused, stopped) = (Some(why.clone()), Some(why));
            }
            break;
        }
        let cost = live.cost(tk.input, tk.cache_read, tk.cache_write, tk.output);
        let share = sc.share();
        share_sum += share;
        sum.input += tk.input;
        sum.cache_read += tk.cache_read;
        sum.cache_write += tk.cache_write;
        sum.output += tk.output;
        sum.requests += tk.requests;
        live.say(format!("FAMBENCH {key} {}/{} {:.0} % steps {} out {} {ms} ms: {}", sc.met, sc.total, share * 100.0, tk.requests, tk.output, why.join(" | ")));
        lines.push(json!({"key": key, "met": sc.met, "total": sc.total, "share": share, "misses": why, "steps": tk.requests,
            "in": tk.input, "out": tk.output, "cost": cost, "ms": ms}));
        rows.push(format!("| {key} | {}/{} | {:.0} % | {} | {} |", sc.met, sc.total, share * 100.0, tk.requests, why.join("; ").replace('|', "/")));
    }
    // no answered request: there is no score, not a score of zero
    let mean = if lines.is_empty() { "n/a".into() } else { format!("{:.1} %", share_sum / lines.len() as f64 * 100.0) };
    let (cost, estimated) = (live.total(), live.estimated.load(std::sync::atomic::Ordering::Relaxed));
    let head = format!(
        "FAMBENCH TOTAL {} requests mean {} model {} steps {} in {} out {} cost ${:.3} ({estimated} calls estimated){}",
        lines.len(), mean, live.profile.model, sum.requests, sum.input, sum.output,
        cost.unwrap_or(0.0), stopped.as_ref().map(|s| format!(" STOPPED {s}")).unwrap_or_default()
    );
    Run { lines, rows, head, refused }
}

/// Nothing ran and the cap is not why: the head already says so when it is.
fn names_no_key(lines: &[J], head: &str) -> bool {
    lines.is_empty() && !head.contains("stopped at cap")
}

#[test]
fn family_bench_live() {
    let Some(live) = Live::from_env() else {
        println!("FAMBENCH SKIP: UQ_URL, UQ_MODEL and UQ_KEY are not all set");
        return;
    };
    let only: Vec<String> = std::env::var("UQ_ONLY")
        .unwrap_or_default()
        .split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    let Run { lines, rows, head, refused } = bench(&live, &only);
    live.say(head.clone());
    if let Ok(p) = std::env::var("FAMBENCH_OUT") {
        let body: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        std::fs::write(p, body.join("\n") + "\n").expect("write FAMBENCH_OUT");
    }
    if let Ok(p) = std::env::var("FAMBENCH_SUMMARY") {
        let text = format!("{head}\n\n| request | met | share | steps | misses |\n|---|---|---|---|---|\n{}\n", rows.join("\n"));
        std::fs::write(p, text).expect("write FAMBENCH_SUMMARY");
    }
    assert!(refused.is_none(), "FAMBENCH: {}", refused.unwrap_or_default());
    assert!(!names_no_key(&lines, &head), "no request ran: UQ_ONLY names no key of the bench");
}

#[test]
fn family_bench_stops_at_a_refused_account_and_does_not_score_it() {
    for error in [ProviderError::Auth, ProviderError::NoCredit("balance".into()), ProviderError::KeyLimit("key".into())] {
        // one request is answered, the next one meets the refusal, a third must not be made
        let fake = ScriptedProvider::new(vec![vec![Script::Text("ok".into())], vec![Script::Err(error)]]);
        let live = Live::fake(fake.clone(), None, f64::INFINITY);
        let only: Vec<String> = SET.iter().take(3).map(|e| e.0.to_string()).collect();
        let run = bench(&live, &only);
        assert_eq!(run.lines.len(), 1, "{}", run.head);
        assert!(run.refused.as_ref().is_some_and(|w| w.contains(SET[1].0)), "{:?}", run.refused);
        assert!(run.head.contains("STOPPED the account was refused"), "{}", run.head);
        assert_eq!(fake.requests().len(), 2);
    }
}

#[test]
fn family_bench_does_not_score_a_failed_request() {
    let error = ProviderError::Http { status: 400, body: "unknown model".into() };
    let fake = ScriptedProvider::new(vec![vec![Script::Text("ok".into())], vec![Script::Err(error)]]);
    let live = Live::fake(fake.clone(), None, f64::INFINITY);
    let only: Vec<String> = SET.iter().take(3).map(|e| e.0.to_string()).collect();
    let run = bench(&live, &only);
    assert_eq!(run.lines.len(), 1, "{}", run.head);
    assert!(run.refused.as_ref().is_some_and(|w| w.starts_with("a request failed") && w.contains("unknown model")), "{:?}", run.refused);
    assert_eq!(fake.requests().len(), 2);
}

#[test]
fn family_bench_reports_the_cap_and_scores_nothing_it_did_not_run() {
    let fake = ScriptedProvider::new(vec![]);
    let live = Live::fake(fake.clone(), Some([0.0, 1.0, 0.0]), 0.0);
    let only: Vec<String> = SET.iter().take(3).map(|e| e.0.to_string()).collect();
    let run = bench(&live, &only);
    assert!(run.lines.is_empty() && run.refused.is_none(), "{}", run.head);
    assert!(run.head.contains("STOPPED stopped at cap, 0 of 3 tasks done"), "{}", run.head);
    assert!(!names_no_key(&run.lines, &run.head), "{}", run.head);
    assert_eq!(fake.requests().len(), 0);
}
