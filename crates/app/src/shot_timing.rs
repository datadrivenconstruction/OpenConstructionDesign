// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `--timing [--timing-json FILE]`: where a shot spends its time, step by step. Off by default;
//! a span then costs one atomic load. Spans nest, a dot in the name says inside what.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use web_time::Instant;

static ON: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());
static ADAPTER: Mutex<Option<Adapter>> = Mutex::new(None);

/// What painted: with a software renderer `frame.gpu_wait` is the processor drawing.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Adapter {
    pub name: String,
    pub backend: String,
    pub software: bool,
}

pub fn set_adapter(name: &str, backend: String, software: bool) {
    *ADAPTER.lock().unwrap_or_else(|p| p.into_inner()) = Some(Adapter { name: name.into(), backend, software });
}

const SOFTWARE_NOTE: &str = "software renderer: no graphics card, frame.gpu_wait is the processor drawing";

fn document(rows: &[Row], total_ms: f64, adapter: Option<&Adapter>) -> serde_json::Value {
    let mut v = serde_json::json!({"total_ms": total_ms, "adapter": adapter, "steps": json(rows)});
    if adapter.is_some_and(|a| a.software) {
        v["note"] = SOFTWARE_NOTE.into();
    }
    v
}

/// Recording from now on.
pub fn start() {
    ON.store(true, Ordering::Relaxed);
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

pub struct Span(Option<(&'static str, Instant)>);

/// Measures from here to the drop of the returned value.
pub fn span(name: &'static str) -> Span {
    Span(on().then(|| (name, Instant::now())))
}

pub fn add(name: &'static str, ms: f64) {
    if on() {
        LOG.lock().unwrap_or_else(|p| p.into_inner()).push((name, ms));
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((name, t)) = self.0.take() {
            add(name, t.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

/// One line per step name, in the order of first appearance.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub step: &'static str,
    pub count: usize,
    pub total_ms: f64,
    pub max_ms: f64,
}

pub fn rows(log: &[(&'static str, f64)]) -> Vec<Row> {
    let mut out: Vec<Row> = vec![];
    for &(step, ms) in log {
        match out.iter_mut().find(|r| r.step == step) {
            Some(r) => {
                r.count += 1;
                r.total_ms += ms;
                r.max_ms = r.max_ms.max(ms);
            }
            None => out.push(Row { step, count: 1, total_ms: ms, max_ms: ms }),
        }
    }
    out
}

pub fn json(rows: &[Row]) -> serde_json::Value {
    let r = |v: f64| (v * 100.0).round() / 100.0;
    serde_json::Value::Array(
        rows.iter()
            .map(|x| serde_json::json!({"step": x.step, "count": x.count, "total_ms": r(x.total_ms), "max_ms": r(x.max_ms)}))
            .collect(),
    )
}

/// The table on stderr and, with `file`, the same as JSON; `total_ms` is the whole run.
pub fn report(file: Option<&str>, total_ms: f64) -> Result<(), String> {
    if !on() {
        return Ok(());
    }
    let rows = rows(&LOG.lock().unwrap_or_else(|p| p.into_inner()));
    let adapter = ADAPTER.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(a) = &adapter {
        eprintln!("timing: adapter {} ({})", a.name, a.backend);
        if a.software {
            eprintln!("timing: {SOFTWARE_NOTE}");
        }
    }
    eprintln!("timing: step, count, total ms, longest ms");
    for r in &rows {
        eprintln!("timing: {:<18} {:>6} {:>10.1} {:>10.1}", r.step, r.count, r.total_ms, r.max_ms);
    }
    eprintln!("timing: {:<18} {:>6} {total_ms:>10.1}", "whole run", 1);
    if let Some(f) = file {
        let v = document(&rows, total_ms, adapter.as_ref());
        std::fs::write(f, v.to_string()).map_err(|e| format!("{f}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_sum_by_step_in_first_seen_order() {
        let r = rows(&[("open", 5.0), ("frame.ui", 2.0), ("frame.ui", 3.0)]);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].step, r[0].count), ("open", 1));
        assert_eq!(r[1], Row { step: "frame.ui", count: 2, total_ms: 5.0, max_ms: 3.0 });
        assert_eq!(json(&r)[1]["total_ms"], 5.0);
    }

    #[test]
    fn the_file_says_when_the_renderer_is_software() {
        let a = |software| Adapter { name: "a".into(), backend: "Dx12".into(), software };
        let v = document(&[], 1.0, Some(&a(true)));
        assert_eq!(v["adapter"]["software"], true);
        assert!(v["note"].as_str().is_some_and(|n| n.contains("software renderer")), "{v}");
        assert!(document(&[], 1.0, Some(&a(false))).get("note").is_none());
    }
}
