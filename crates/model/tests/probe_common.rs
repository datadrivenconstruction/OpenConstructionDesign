// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Probe only.
use std::io::Write as _;

fn report(who: &str, m: &ddc_model::Model) {
    let n = |t: &str| m.sql().query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap_or(-1);
    let mut err = std::io::stderr();
    let counts: Vec<String> = ["wall", "slab", "col", "beam", "roof", "solid"].iter().map(|t| format!("{t}={}", n(t))).collect();
    _ = writeln!(err, "BUILT {who}: {}", counts.join(" "));
    let (cut, all) = (m.probe_warnings(0), m.probe_warnings(1));
    let through = cut.iter().filter(|w| w.contains("stands through roof")).count();
    let verdict = if cut == all { "SAME" } else { "DIFF" };
    _ = writeln!(err, "BUILT {who}: WARN {verdict} total={} through={through}", cut.len());
    let found = ddc_model::checks::run_with_build(m, None, &ddc_model::checks::CheckScope::All, 100_000).unwrap();
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    let mut new = vec![];
    for f in &found {
        *kinds.entry(format!("{} {}", f.rule, f.msg_key)).or_default() += 1;
        let text = format!("{:?}", f.args);
        if (f.rule == "clashes" && f.elements.iter().all(|k| k.0 == "slab" || k.0 == "beam")) || f.msg_key.ends_with("floating") || f.msg_key.ends_with("outside_outline") || text.contains("stands through roof") {
            new.push(format!("{} {:?} {text}", f.msg_key, &f.elements[..f.elements.len().min(4)]));
        }
    }
    _ = writeln!(err, "BUILT {who}: kinds {kinds:?}");
    for line in new.iter().take(40) {
        _ = writeln!(err, "BUILT {who}:   NEW {line}");
    }
    _ = writeln!(err, "BUILT {who}: new total {}", new.len());
}
