// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Project XML (MSPDI schema). Durations and lags are written as elapsed days, so a plan in
//! calendar days keeps its dates in any project calendar. The task id and its element ids ride
//! in the custom fields Text1 and Text2; a file from another tool imports without them (the id
//! is then the task UID). Summary tasks are not imported: their dates follow their children.

use std::collections::HashMap;

use super::{format_date, parse_date, Dep, DepKind, Task, Timed};

const TEXT1: &str = "188743731";
const TEXT2: &str = "188743734";
/// Tenths of a minute in an elapsed day.
const EDAY: i64 = 24 * 60 * 10;

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => o.push(c),
        }
    }
    o
}

fn type_code(k: DepKind) -> u8 {
    match k {
        DepKind::FinishFinish => 0,
        DepKind::FinishStart => 1,
        DepKind::StartFinish => 2,
        DepKind::StartStart => 3,
    }
}

/// The plan as MSPDI text. `start` is the date of day 0 (days since 1970-01-01).
pub fn write_mspdi(name: &str, start: i64, tasks: &[Task], timed: &[Timed]) -> String {
    let uid: HashMap<&str, usize> = tasks.iter().enumerate().map(|(i, t)| (t.id.as_str(), i + 1)).collect();
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    x.push_str("<Project xmlns=\"http://schemas.microsoft.com/project\">\n");
    x.push_str(&format!("  <Name>{}</Name>\n  <Title>{}</Title>\n", esc(name), esc(name)));
    x.push_str(&format!("  <StartDate>{}T00:00:00</StartDate>\n", format_date(start)));
    x.push_str("  <ExtendedAttributes>\n");
    x.push_str(&format!("    <ExtendedAttribute><FieldID>{TEXT1}</FieldID><FieldName>Text1</FieldName><Alias>Task key</Alias></ExtendedAttribute>\n"));
    x.push_str(&format!("    <ExtendedAttribute><FieldID>{TEXT2}</FieldID><FieldName>Text2</FieldName><Alias>Elements</Alias></ExtendedAttribute>\n"));
    x.push_str("  </ExtendedAttributes>\n  <Tasks>\n");
    for (i, (t, tm)) in tasks.iter().zip(timed).enumerate() {
        let d = tm.finish - tm.start;
        x.push_str("    <Task>\n");
        x.push_str(&format!("      <UID>{}</UID>\n      <ID>{}</ID>\n", i + 1, i + 1));
        x.push_str(&format!("      <Name>{}</Name>\n", esc(&t.name)));
        x.push_str("      <OutlineLevel>1</OutlineLevel>\n");
        x.push_str(&format!("      <Start>{}T00:00:00</Start>\n", format_date(start + tm.start)));
        x.push_str(&format!("      <Finish>{}T00:00:00</Finish>\n", format_date(start + tm.finish)));
        x.push_str(&format!("      <Duration>PT{}H0M0S</Duration>\n      <DurationFormat>8</DurationFormat>\n", d * 24));
        x.push_str(&format!("      <Milestone>{}</Milestone>\n", u8::from(d == 0)));
        if t.cost.is_finite() && t.cost != 0.0 {
            // MSPDI costs are in cents
            x.push_str(&format!("      <Cost>{}</Cost>\n", (t.cost * 100.0).round()));
        }
        for dep in &t.deps {
            if let Some(p) = uid.get(dep.pred.as_str()) {
                x.push_str(&format!(
                    "      <PredecessorLink><PredecessorUID>{p}</PredecessorUID><Type>{}</Type><LinkLag>{}</LinkLag><LagFormat>8</LagFormat></PredecessorLink>\n",
                    type_code(dep.kind),
                    dep.lag * EDAY
                ));
            }
        }
        x.push_str(&format!("      <ExtendedAttribute><FieldID>{TEXT1}</FieldID><Value>{}</Value></ExtendedAttribute>\n", esc(&t.id)));
        if !t.elements.is_empty() {
            x.push_str(&format!(
                "      <ExtendedAttribute><FieldID>{TEXT2}</FieldID><Value>{}</Value></ExtendedAttribute>\n",
                esc(&t.elements.join(";"))
            ));
        }
        x.push_str("    </Task>\n");
    }
    x.push_str("  </Tasks>\n</Project>\n");
    x
}

/// Tasks read from MSPDI, with the start each had in the file (days from the project start).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Imported {
    pub name: String,
    /// Date of day 0, days since 1970-01-01.
    pub start: i64,
    pub tasks: Vec<Task>,
    pub starts: Vec<i64>,
    /// What was not taken over, one line each.
    pub notes: Vec<String>,
}

fn child<'a>(n: roxmltree::Node<'a, 'a>, tag: &str) -> Option<&'a str> {
    n.children().find(|c| c.tag_name().name() == tag).and_then(|c| c.text())
}

fn time_part(s: &str) -> &str {
    s.split_once('T').map(|(_, t)| t).unwrap_or("")
}

pub fn read_mspdi(xml: &str) -> Result<Imported, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if root.tag_name().name() != "Project" {
        return Err("not an MSPDI project XML file (no Project root)".into());
    }
    let mut out = Imported { name: child(root, "Name").or_else(|| child(root, "Title")).unwrap_or("").to_string(), ..Default::default() };
    let tasks_node = root.children().find(|c| c.tag_name().name() == "Tasks");
    let mut rows: Vec<(String, Task, Option<i64>, Vec<(String, DepKind, i64)>)> = vec![];
    for n in tasks_node.iter().flat_map(|t| t.children()).filter(|c| c.tag_name().name() == "Task") {
        let uid = child(n, "UID").unwrap_or("").trim().to_string();
        let name = child(n, "Name").unwrap_or("").to_string();
        if uid == "0" || child(n, "Summary") == Some("1") {
            continue;
        }
        if child(n, "IsNull") == Some("1") {
            continue;
        }
        let (mut key, mut elems) = (String::new(), vec![]);
        for ea in n.children().filter(|c| c.tag_name().name() == "ExtendedAttribute") {
            let v = child(ea, "Value").unwrap_or("");
            match child(ea, "FieldID") {
                Some(TEXT1) => key = v.trim().to_string(),
                Some(TEXT2) => elems = v.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect(),
                _ => {}
            }
        }
        let st = child(n, "Start").unwrap_or("");
        let fi = child(n, "Finish").unwrap_or("");
        let (s, f) = (parse_date(st), parse_date(fi));
        let milestone = child(n, "Milestone") == Some("1");
        let duration = match (s, f) {
            _ if milestone => 0,
            // a finish inside a day (17:00) counts that day; a finish at midnight does not
            (Some(s), Some(f)) => (f - s + i64::from(!matches!(time_part(fi), "" | "00:00:00"))).max(0),
            _ => {
                out.notes.push(format!("task {name}: no start or finish, duration 0"));
                0
            }
        };
        let cost = child(n, "Cost").and_then(|c| c.trim().parse::<f64>().ok()).map(|c| c / 100.0).unwrap_or(0.0);
        let mut preds = vec![];
        for pl in n.children().filter(|c| c.tag_name().name() == "PredecessorLink") {
            let p = child(pl, "PredecessorUID").unwrap_or("").trim().to_string();
            let kind = match child(pl, "Type").unwrap_or("1").trim() {
                "0" => DepKind::FinishFinish,
                "2" => DepKind::StartFinish,
                "3" => DepKind::StartStart,
                _ => DepKind::FinishStart,
            };
            let lag_raw: i64 = child(pl, "LinkLag").and_then(|l| l.trim().parse().ok()).unwrap_or(0);
            // elapsed formats (8, 10, ...) count 24 h days; others count 8 h working days
            let per_day = match child(pl, "LagFormat").unwrap_or("7").trim() {
                "4" | "6" | "8" | "10" | "12" | "20" => EDAY,
                _ => 8 * 60 * 10,
            };
            let lag = (lag_raw as f64 / per_day as f64).round() as i64;
            preds.push((p, kind, lag));
        }
        let id = if key.is_empty() { uid.clone() } else { key };
        rows.push((uid, Task { id, name, duration, deps: vec![], elements: elems, cost }, s, preds));
    }
    let by_uid: HashMap<String, String> = rows.iter().map(|(u, t, _, _)| (u.clone(), t.id.clone())).collect();
    let start = child(root, "StartDate").and_then(parse_date).or_else(|| rows.iter().filter_map(|r| r.2).min()).unwrap_or(0);
    out.start = start;
    for (_, mut t, s, preds) in rows {
        for (p, kind, lag) in preds {
            match by_uid.get(&p) {
                Some(pid) => t.deps.push(Dep { pred: pid.clone(), kind, lag }),
                None => out.notes.push(format!("task {}: predecessor {p} is a summary or missing, link dropped", t.name)),
            }
        }
        out.starts.push(s.map(|s| s - start).unwrap_or(0));
        out.tasks.push(t);
    }
    Ok(out)
}
