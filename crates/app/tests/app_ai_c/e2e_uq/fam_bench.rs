// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family fidelity bench with a real model: each request of
//! `ddc_model::family_fidelity::SET` goes to the model as one chat turn (one attempt; the
//! repair loop of the tools may correct a refused draft inside it), the plan is applied, and the
//! newest family is measured with `facts::expect`. Needs `UQ_URL`, `UQ_MODEL`, `UQ_KEY` (see
//! `Live`); without them the test says SKIP and passes. `UQ_ONLY=key,key` picks requests,
//! `UQ_CAP` with `UQ_PRICES` stops the spend. `FAMBENCH_OUT` gets one json line per request and
//! `FAMBENCH_SUMMARY` a markdown table. The key is never printed.

use super::*;
use ddc_geom::component::facts::expect::{check, Score as Fit};
use ddc_geom::component::Family;
use ddc_model::family_fidelity::SET;

/// Never more requests than this, whatever the set grows to.
const MAX_REQUESTS: usize = 90;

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
    let (mut rows, mut lines, mut share_sum, mut sum) = (vec![], vec![], 0.0, Tokens::default());
    let mut stopped = None;
    let picked = SET.iter().filter(|e| only.is_empty() || only.iter().any(|o| o == e.0)).take(MAX_REQUESTS);
    for &(key, src) in picked {
        if spent_dollars() >= cap_dollars() {
            stopped = Some(format!("UQ_CAP ${:.2} reached before {key}", cap_dollars()));
            break;
        }
        let spec: J = serde_json::from_str(src).expect("the bench request parses");
        // a request whose operation is still being built waits for it
        if spec.get("pending").is_some() {
            println!("FAMBENCH {key} pending");
            continue;
        }
        let (sc, tk, ms, why) = one(key, &spec, &live);
        let cost = live.cost(tk.input, tk.cache_read, tk.cache_write, tk.output);
        let share = sc.share();
        share_sum += share;
        sum.input += tk.input;
        sum.cache_read += tk.cache_read;
        sum.cache_write += tk.cache_write;
        sum.output += tk.output;
        sum.requests += tk.requests;
        println!("FAMBENCH {key} {}/{} {:.0} % steps {} out {} {ms} ms: {}", sc.met, sc.total, share * 100.0, tk.requests, tk.output, why.join(" | "));
        lines.push(json!({"key": key, "met": sc.met, "total": sc.total, "share": share, "misses": why, "steps": tk.requests,
            "in": tk.input, "out": tk.output, "cost": cost, "ms": ms}));
        rows.push(format!("| {key} | {}/{} | {:.0} % | {} | {} |", sc.met, sc.total, share * 100.0, tk.requests, why.join("; ").replace('|', "/")));
    }
    let n = lines.len().max(1) as f64;
    let cost = live.cost(sum.input, sum.cache_read, sum.cache_write, sum.output);
    let head = format!(
        "FAMBENCH TOTAL {} requests mean {:.1} % model {} steps {} in {} out {} cost ${:.3}{}",
        lines.len(), share_sum / n * 100.0, live.profile.model, sum.requests, sum.input, sum.output,
        cost.unwrap_or(0.0), stopped.as_ref().map(|s| format!(" STOPPED {s}")).unwrap_or_default()
    );
    println!("{head}");
    if let Ok(p) = std::env::var("FAMBENCH_OUT") {
        let body: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        std::fs::write(p, body.join("\n") + "\n").expect("write FAMBENCH_OUT");
    }
    if let Ok(p) = std::env::var("FAMBENCH_SUMMARY") {
        let text = format!("{head}\n\n| request | met | share | steps | misses |\n|---|---|---|---|---|\n{}\n", rows.join("\n"));
        std::fs::write(p, text).expect("write FAMBENCH_SUMMARY");
    }
    assert!(!lines.is_empty(), "no request ran: UQ_ONLY names no key of the bench");
}
