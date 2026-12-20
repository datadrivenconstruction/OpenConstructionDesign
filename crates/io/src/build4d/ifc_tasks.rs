// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! IFC4 process entities of a plan, as STEP lines for the DATA section: `IfcTask` with its
//! `IfcTaskTime`, `IfcRelSequence` with an elapsed `IfcLagTime`, and `IfcRelAssignsToProcess`
//! from each task to the elements it builds. The caller owns the entity numbers of the
//! elements and the GlobalId source, so the lines join any IFC4 file.

use std::collections::HashMap;

use super::{format_date, DepKind, Task, Timed};

fn s(t: &str) -> String {
    // STEP string: quote doubled, backslash doubled, non-ASCII as \X2\ hex
    let mut o = String::from("'");
    for c in t.chars() {
        match c {
            '\'' => o.push_str("''"),
            '\\' => o.push_str("\\\\"),
            c if c.is_ascii() && !c.is_ascii_control() => o.push(c),
            c if c.is_ascii_control() => {}
            c => {
                let mut buf = [0u16; 2];
                o.push_str("\\X2\\");
                for u in c.encode_utf16(&mut buf) {
                    o.push_str(&format!("{u:04X}"));
                }
                o.push_str("\\X0\\");
            }
        }
    }
    o.push('\'');
    o
}

fn seq_type(k: DepKind) -> &'static str {
    match k {
        DepKind::FinishStart => ".FINISH_START.",
        DepKind::StartStart => ".START_START.",
        DepKind::FinishFinish => ".FINISH_FINISH.",
        DepKind::StartFinish => ".START_FINISH.",
    }
}

fn duration(days: i64) -> String {
    if days < 0 {
        format!("-P{}D", -days)
    } else {
        format!("P{days}D")
    }
}

/// Lines `#n=...;` numbered from `first`, and the next free number. `elements` maps element
/// ids of the tasks to their entity numbers; ids not in it are left out of the assignment.
/// `start` is the date of day 0 (days since 1970-01-01).
pub fn write_ifc_tasks(
    tasks: &[Task],
    timed: &[Timed],
    start: i64,
    first: u64,
    elements: &HashMap<String, u64>,
    guid: &mut dyn FnMut() -> String,
) -> (Vec<String>, u64) {
    let mut n = first;
    let mut lines = vec![];
    let mut task_no: HashMap<&str, u64> = HashMap::new();
    let date = |d: i64| s(&format!("{}T00:00:00", format_date(start + d)));
    for (t, tm) in tasks.iter().zip(timed) {
        let d = tm.finish - tm.start;
        let time_no = n;
        lines.push(format!(
            "#{time_no}=IFCTASKTIME($,$,$,.ELAPSEDTIME.,{dur},{st},{fi},{st},{fi},{ls},{lf},$,{tf},{crit},$,$,$,$,$,$);",
            dur = s(&duration(d)),
            st = date(tm.start),
            fi = date(tm.finish),
            ls = date(tm.start + tm.slack),
            lf = date(tm.finish + tm.slack),
            tf = s(&duration(tm.slack)),
            crit = if tm.critical() { ".T." } else { ".F." },
        ));
        let task = n + 1;
        lines.push(format!(
            "#{task}=IFCTASK({},$,{},$,$,{},$,$,$,{},$,#{time_no},.CONSTRUCTION.);",
            s(&guid()),
            s(&t.name),
            s(&t.id),
            if d == 0 { ".T." } else { ".F." },
        ));
        task_no.insert(t.id.as_str(), task);
        n += 2;
    }
    for t in tasks {
        let Some(&succ) = task_no.get(t.id.as_str()) else { continue };
        for dep in &t.deps {
            let Some(&pred) = task_no.get(dep.pred.as_str()) else { continue };
            let lag = n;
            lines.push(format!("#{lag}=IFCLAGTIME($,$,$,IFCDURATION({}),.ELAPSEDTIME.);", s(&duration(dep.lag))));
            lines.push(format!("#{}=IFCRELSEQUENCE({},$,$,$,#{pred},#{succ},#{lag},{},$);", n + 1, s(&guid()), seq_type(dep.kind)));
            n += 2;
        }
        let objs: Vec<String> = t.elements.iter().filter_map(|e| elements.get(e)).map(|no| format!("#{no}")).collect();
        if !objs.is_empty() {
            lines.push(format!("#{n}=IFCRELASSIGNSTOPROCESS({},$,$,$,({}),$,#{succ},$);", s(&guid()), objs.join(",")));
            n += 1;
        }
    }
    (lines, n)
}
