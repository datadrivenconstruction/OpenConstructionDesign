// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the model holds, in the words of a floor plan and its room schedule, so that it can be
//! compared with the drawing: door hands, room areas against the schedule, element counts.

use super::fmt;
use ddc_model::Model;
use serde_json::{json, Value as J};

const MOST: usize = 120;
/// Square metres an area may differ from the schedule unless the call says otherwise.
const TOLERANCE: f64 = 0.05;

struct Room {
    level: i64,
    name: String,
    number: String,
    area: f64,
}

fn rooms(m: &Model, level: Option<i64>) -> Result<Vec<Room>, String> {
    let err = |e: &dyn std::fmt::Display| e.to_string();
    let mut st = m.sql().prepare("SELECT id, level, name, number FROM room ORDER BY level, number, id").map_err(|e| err(&e))?;
    let rows: Vec<(i64, i64, String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|e| err(&e))?
        .collect::<Result<_, _>>()
        .map_err(|e| err(&e))?;
    let mut out = vec![];
    for (id, lv, name, number) in rows {
        if level.is_none_or(|l| l == lv) {
            let area = m.room_quantities(id).map_err(|e| err(&e))?.map_or(0.0, |q| q.area);
            out.push(Room { level: lv, name, number, area });
        }
    }
    Ok(out)
}

/// The schedule's rows against the rooms, one line per difference.
fn differences(rooms: &[Room], expect: &[J], tolerance: f64) -> Result<(Vec<String>, f64), String> {
    let (mut out, mut total, mut seen) = (vec![], 0.0, vec![false; rooms.len()]);
    for (i, e) in expect.iter().enumerate() {
        let word = match &e["room"] {
            J::String(s) => s.trim().to_string(),
            J::Number(n) => n.to_string(),
            _ => return Err(format!("expect[{i}].room needs a room number or name")),
        };
        let area = e["area"].as_f64().ok_or_else(|| format!("expect[{i}].area needs square metres"))?;
        total += area;
        let low = word.to_lowercase();
        let found = (0..rooms.len()).find(|&k| !seen[k] && (rooms[k].number == word || rooms[k].name.to_lowercase() == low));
        match found {
            None => out.push(format!("no room {}: expected {area:.2} m2", fmt::text(&word))),
            Some(k) => {
                seen[k] = true;
                let d = rooms[k].area - area;
                if d.abs() > tolerance {
                    out.push(format!("{}: {:.2} m2, expected {area:.2} ({d:+.2})", fmt::text(&word), rooms[k].area));
                }
            }
        }
    }
    for (r, _) in rooms.iter().zip(&seen).filter(|x| !*x.1) {
        out.push(format!("not in the schedule: {} {} {:.2} m2", fmt::text(&r.number), fmt::text(&r.name), r.area));
    }
    Ok((out, total))
}

/// A list of at most `MOST` lines, with the total named when some are left out.
fn cut(out: &mut Vec<(&'static str, J)>, key: &'static str, total: &'static str, lines: Vec<String>) {
    out.push((key, json!(lines.iter().take(MOST).collect::<Vec<_>>())));
    if lines.len() > MOST {
        out.push((total, json!(format!("{} in all, the first {MOST} listed: ask by level for the rest", lines.len()))));
    }
}

/// The extra fields of a `check_layout` answer: `inventory` and `expect`.
pub fn fields(m: &Model, level: Option<i64>, a: &J) -> Result<Vec<(&'static str, J)>, String> {
    let mut out = vec![];
    let inventory = a["inventory"].as_bool().unwrap_or(false);
    let expect = a["expect"].as_array();
    if !inventory && expect.is_none() {
        return Ok(out);
    }
    let rooms = rooms(m, level)?;
    let sum: f64 = rooms.iter().map(|r| r.area).sum();
    out.push(("total_area_m2", json!((sum * 100.0).round() / 100.0)));
    if let Some(expect) = expect {
        let tolerance = a["tolerance"].as_f64().filter(|t| *t >= 0.0).unwrap_or(TOLERANCE);
        let (lines, expected) = differences(&rooms, expect, tolerance)?;
        out.push(("expected_area_m2", json!((expected * 100.0).round() / 100.0)));
        cut(&mut out, "differences", "differences_total", lines);
    }
    if !inventory {
        return Ok(out);
    }
    let lines: Vec<String> = rooms
        .iter()
        .map(|r| format!("{} {} {:.2} m2", fmt::text(&r.number), fmt::text(&r.name), r.area))
        .collect();
    cut(&mut out, "rooms", "rooms_total", lines);
    let site = super::hand::site(m)?;
    let on: Vec<(i64, i64, bool)> = super::hand::openings(m).into_iter().filter(|o| level.is_none_or(|l| l == o.1)).collect();
    let hands: Vec<String> = on
        .iter()
        .filter(|o| o.2)
        .filter_map(|o| super::hand::words(m, &site, o.0).map(|w| format!("door:{} {w}", o.0)))
        .collect();
    let mut counts = serde_json::Map::new();
    for (id, name, _) in super::modify_plan::levels(m).map_err(|e| e.to_string())? {
        if level.is_some_and(|l| l != id) {
            continue;
        }
        let count = |table: &str| -> i64 {
            let q = format!("SELECT count(*) FROM {table} WHERE level=?1");
            m.sql().query_row(&q, [id], |r| r.get(0)).unwrap_or(0)
        };
        counts.insert(
            fmt::text(&name),
            json!({
                "doors": on.iter().filter(|o| o.1 == id && o.2).count(),
                "windows": on.iter().filter(|o| o.1 == id && !o.2).count(),
                "furniture_and_fixtures": count("comp"),
                "stairs": count("stair"),
            }),
        );
    }
    out.push(("counts", J::Object(counts)));
    cut(&mut out, "doors", "doors_total", hands);
    Ok(out)
}
