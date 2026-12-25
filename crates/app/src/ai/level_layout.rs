// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One read of a floor for placing things on it: rooms, columns, glazing, doors, walls with
//! their free stretches, and the families that can be placed with their types.

use serde_json::{json, Value as J};

use super::session::{Core, Done};
use super::{fmt, rows};

/// x0, y0, x1, y1 in metres.
type Rect = [f64; 4];

/// A wall whose plan box is thinner than this share of its length runs along x or y.
const STRAIGHT: f64 = 0.25;
/// Shorter stretches take no furniture.
const MIN_FREE: f64 = 0.5;
/// Pieces this close in one line read as one run of glazing.
const JOIN: f64 = 0.3;

fn along_x(r: &Rect) -> bool {
    r[2] - r[0] >= r[3] - r[1]
}

/// The pieces of one line joined, so a glazed side reads as one run and not as every pane.
fn joined(mut rects: Vec<Rect>) -> Vec<Rect> {
    let line = |r: &Rect| {
        let x = along_x(r);
        let across = if x { r[1] } else { r[0] };
        (x, (across * 10.0).round() as i64)
    };
    let start = |r: &Rect| if along_x(r) { r[0] } else { r[1] };
    rects.sort_by(|a, b| line(a).cmp(&line(b)).then(start(a).total_cmp(&start(b))));
    let mut out: Vec<Rect> = vec![];
    for r in rects {
        if let Some(last) = out.last_mut() {
            let end = if along_x(last) { last[2] } else { last[3] };
            if line(last) == line(&r) && start(&r) <= end + JOIN {
                *last = [last[0].min(r[0]), last[1].min(r[1]), last[2].max(r[2]), last[3].max(r[3])];
                continue;
            }
        }
        out.push(r);
    }
    out
}

/// The stretches of a straight wall that no gap takes, as positions on its long axis;
/// `None` for a wall at an angle.
fn free(wall: &Rect, gaps: &[Rect]) -> Option<Vec<[f64; 2]>> {
    let x = along_x(wall);
    let (a, b) = if x { (0, 2) } else { (1, 3) };
    let (c, d) = if x { (1, 3) } else { (0, 2) };
    if wall[d] - wall[c] > (wall[b] - wall[a]) * STRAIGHT {
        return None;
    }
    let mut cuts: Vec<(f64, f64)> = gaps
        .iter()
        .filter(|g| g[c] <= wall[d] && g[d] >= wall[c] && g[a] < wall[b] && g[b] > wall[a])
        .map(|g| (g[a], g[b]))
        .collect();
    cuts.sort_by(|p, q| p.0.total_cmp(&q.0));
    cuts.push((wall[b], wall[b]));
    let (mut at, mut out) = (wall[a], vec![]);
    for (from, to) in cuts {
        if from - at >= MIN_FREE {
            out.push([at, from]);
        }
        at = at.max(to);
    }
    Some(out)
}

fn numbers(r: &[f64]) -> Vec<J> {
    r.iter().map(|v| fmt::num(*v)).collect()
}

/// `[ref, x0, y0, x1, y1]`.
fn row(head: &str, r: &Rect) -> J {
    let mut v = vec![json!(head)];
    v.extend(numbers(r));
    J::Array(v)
}

fn boxes(c: &Core, keys: &[(String, i64)]) -> Result<Vec<Option<Rect>>, String> {
    let found = c.ed.model.clash_element_bounds(keys).map_err(|e| e.to_string())?;
    Ok(found.into_iter().map(|b| b.map(|b| [b.min.x, b.min.y, b.max.x, b.max.y])).collect())
}

pub(super) fn reply(c: &mut Core, level: i64) -> Result<Done, String> {
    if !c.ed.levels().into_iter().any(|l| l.0 == level) {
        return Err(format!("no level {level}: list_levels gives the ids"));
    }
    let all = rows::rows(&c.ed);
    // (kind, reference, table, id)
    let mut found: Vec<(&str, String, &str, i64)> = vec![];
    let mut rooms = vec![];
    for r in all.iter().filter(|r| r.level == level) {
        let (kind, table) = match r.cat {
            "wall" => ("wall", "wall"),
            "door" => ("door", "opening"),
            "window" => ("glazing", "opening"),
            "curtain" => ("glazing", "curtain_wall"),
            "column" => ("column", "column"),
            "room" => {
                let ring = c.ed.model.room_quantities(r.id()).ok().flatten().and_then(|q| q.rings.first().cloned());
                if let Some(ring) = ring.filter(|p| !p.is_empty()) {
                    let rect = ring.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
                        [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
                    });
                    let mut v = vec![json!(rows::key_of(r).text()), json!(format!("{} {}", r.mark, r.name).trim())];
                    v.extend(numbers(&rect));
                    rooms.push(J::Array(v));
                }
                continue;
            }
            _ => continue,
        };
        found.push((kind, rows::key_of(r).text(), table, r.id()));
    }
    // imported and generated floors carry columns and panes as solids
    let solids = rows::sql_rows(
        &c.ed.model,
        &format!("SELECT id, lower(coalesce(name,'')), coalesce(ifc_class,'') FROM solid WHERE level={level} AND void=0"),
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
    );
    for (id, name, class) in solids {
        let kind = if class == "IfcColumn" || name.starts_with("column") {
            "column"
        } else if class == "IfcWindow" || name.contains("vision") || name.contains("glaz") {
            "glazing"
        } else {
            continue;
        };
        found.push((kind, format!("solid:{id}"), "solid", id));
    }
    let keys: Vec<(String, i64)> = found.iter().map(|f| (f.2.to_string(), f.3)).collect();
    let rects = boxes(c, &keys)?;
    let of = |kind: &str| -> Vec<(String, Rect)> {
        found.iter().zip(&rects).filter(|(f, _)| f.0 == kind).filter_map(|(f, r)| r.map(|r| (f.1.clone(), r))).collect()
    };
    let doors = of("door");
    let glazing: Vec<Rect> = of("glazing").iter().map(|g| g.1).collect();
    let columns = of("column");
    let gaps: Vec<Rect> = doors.iter().map(|d| d.1).chain(glazing.iter().copied()).chain(columns.iter().map(|x| x.1)).collect();
    let walls: Vec<J> = of("wall")
        .iter()
        .map(|(key, r)| {
            let mut w = json!({"ref": key, "rect": numbers(r)});
            if let Some(f) = free(r, &gaps) {
                w["free"] = f.iter().map(|s| J::Array(numbers(s))).collect();
            }
            w
        })
        .collect();
    let families: Vec<J> = super::fam_find::known(&c.ed.model, crate::complib::user_dir().as_deref())
        .iter()
        .map(|k| {
            let types: Vec<&str> = if k.types.is_empty() {
                k.fam.types.iter().map(|t| t.name.as_str()).collect()
            } else {
                k.types.iter().map(|t| t.1.as_str()).collect()
            };
            json!(format!("{}: {}", k.fam.name, types.join(", ")))
        })
        .collect();
    let mut o = super::tools_read::out(c);
    o.put("level", &json!(level));
    o.put("units", &json!("metres; a row ends with x0, y0, x1, y1; free: stretches of a wall along its long side"));
    o.list("rooms", &rooms);
    o.list("columns", &columns.iter().map(|(k, r)| row(k, r)).collect::<Vec<_>>());
    o.list("glazing_runs", &joined(glazing).iter().map(|r| J::Array(numbers(r))).collect::<Vec<_>>());
    o.list("doors", &doors.iter().map(|(k, r)| row(k, r)).collect::<Vec<_>>());
    o.list("walls", &walls);
    o.list("families", &families);
    Ok(o.finish().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_in_one_line_are_one_run_and_a_door_splits_a_wall() {
        let pane = |x: f64| [x, 0.0, x + 1.25, 0.125];
        assert_eq!(joined(vec![pane(3.0), pane(0.0), pane(1.5), pane(9.0)]), vec![[0.0, 0.0, 4.25, 0.125], pane(9.0)]);
        let wall = [0.0, 0.0, 10.0, 0.2];
        let door = [4.0, -0.1, 5.0, 0.3];
        assert_eq!(free(&wall, &[door]), Some(vec![[0.0, 4.0], [5.0, 10.0]]));
        assert_eq!(free(&[0.0, 0.0, 5.0, 4.0], &[]), None, "a wall at an angle");
    }
}
