// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One read of a floor for placing things on it: rooms, columns, glazing, doors, walls with
//! their free stretches, and the families that can be placed with their types.

use serde_json::{json, Value as J};

use super::session::{Core, Done};
use super::{card, fmt, rows};

/// x0, y0, x1, y1 in metres.
type Rect = [f64; 4];

/// A wall whose plan box is thinner than this share of its length runs along x or y.
const STRAIGHT: f64 = 0.25;
/// Shorter stretches take no furniture.
const MIN_FREE: f64 = 0.5;
/// Pieces this close in one line read as one run of glazing.
const JOIN: f64 = 0.3;
/// A wall that ends on another one's face touches it, give or take this.
const TOUCH: f64 = 0.02;
/// Level heights closer than this are one.
const INTO: f64 = 0.1;
/// An element of another level stands in a storey when it takes this much of its height; a wall
/// that only starts at the underside of the slab above does not.
const PASSES: f64 = 0.5;
/// Height taken for the top storey, which has no level above it.
const TOP_STOREY: f64 = 3.0;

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
        .filter(|g| g[c] <= wall[d] + TOUCH && g[d] >= wall[c] - TOUCH && g[a] < wall[b] && g[b] > wall[a])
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

fn passes(z: [f64; 2], floor: f64, ceiling: f64) -> bool {
    z[1].min(ceiling) - z[0].max(floor) >= PASSES
}

/// The other walls that may cut this one: all but a straight one along the same line (a lining, a
/// second leaf), which meets it nowhere and would take its whole length.
fn across<'a>(wall: &Rect, others: impl Iterator<Item = &'a Rect>) -> Vec<Rect> {
    let slanted = |o: &Rect| (o[2] - o[0]).min(o[3] - o[1]) > (o[2] - o[0]).max(o[3] - o[1]) * STRAIGHT;
    others.filter(|o| along_x(o) != along_x(wall) || slanted(o)).copied().collect()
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

/// The plan box of each element and the heights it spans.
fn boxes(c: &Core, keys: &[(String, i64)]) -> Result<Vec<Option<(Rect, [f64; 2])>>, String> {
    let found = c.ed.model.clash_element_bounds(keys).map_err(|e| e.to_string())?;
    Ok(found.into_iter().map(|b| b.map(|b| ([b.min.x, b.min.y, b.max.x, b.max.y], [b.min.z, b.max.z]))).collect())
}

/// Whether the ring fills its box, so that the box says all there is to say.
fn is_rectangle(ring: &[(f64, f64)], r: &Rect) -> bool {
    let twice: f64 = ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum();
    let whole = (r[2] - r[0]) * (r[3] - r[1]);
    (twice.abs() / 2.0 - whole).abs() <= whole * 0.005
}

pub(super) fn reply(c: &mut Core, level: i64, budget: Option<usize>) -> Result<Done, String> {
    let levels = c.ed.levels();
    let Some(floor) = levels.iter().find(|l| l.0 == level).map(|l| l.2) else {
        return Err(format!("no level {level}: list_levels gives the ids"));
    };
    let ceiling = levels.iter().map(|l| l.2).filter(|z| *z > floor + INTO).fold(f64::MAX, f64::min);
    let ceiling = if ceiling == f64::MAX { floor + TOP_STOREY } else { ceiling };
    let all = rows::rows(&c.ed);
    // (kind, reference, table, id)
    let mut found: Vec<(&str, String, &str, i64, bool)> = vec![];
    let mut rooms = vec![];
    for r in all.iter() {
        let here = r.level == level;
        let (kind, table) = match r.cat {
            "wall" => ("wall", "wall"),
            "door" => ("door", "opening"),
            "window" => ("glazing", "opening"),
            "curtain" => ("glazing", "curtain_wall"),
            "column" => ("column", "column"),
            "room" if here => {
                let ring = c.ed.model.room_quantities(r.id()).ok().flatten().and_then(|q| q.rings.first().cloned());
                if let Some(ring) = ring.filter(|p| !p.is_empty()) {
                    let rect = ring.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
                        [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
                    });
                    let mut v = vec![json!(rows::key_of(r).text()), json!(format!("{} {}", r.mark, r.name).trim())];
                    v.extend(numbers(&rect));
                    if !is_rectangle(&ring, &rect) {
                        v.push(ring.iter().map(|p| J::Array(numbers(&[p.0, p.1]))).collect());
                    }
                    rooms.push(J::Array(v));
                }
                continue;
            }
            _ => continue,
        };
        found.push((kind, rows::key_of(r).text(), table, r.id(), here));
    }
    // imported and generated floors carry columns and panes as solids
    let mut st = c
        .ed
        .model
        .sql()
        .prepare("SELECT id, lower(coalesce(name,'')), coalesce(ifc_class,''), level FROM solid WHERE void=0")
        .map_err(|e| e.to_string())?;
    let solids = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<i64>>(3)?)))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(|e| e.to_string())?;
    drop(st);
    for (id, name, class, on) in solids {
        let kind = if class == "IfcColumn" || name.starts_with("column") {
            "column"
        } else if class == "IfcWindow" || name.contains("vision") || name.contains("glaz") {
            "glazing"
        } else {
            continue;
        };
        found.push((kind, format!("solid:{id}"), "solid", id, on == Some(level)));
    }
    let keys: Vec<(String, i64)> = found.iter().map(|f| (f.2.to_string(), f.3)).collect();
    let rects = boxes(c, &keys)?;
    // what stands on this level, and what passes through it from another one
    let of = |kind: &str| -> Vec<(String, Rect)> {
        found
            .iter()
            .zip(&rects)
            .filter(|(f, _)| f.0 == kind)
            .filter_map(|(f, b)| b.map(|(r, z)| (f, r, z)))
            .filter(|(f, _, z)| f.4 || passes(*z, floor, ceiling))
            .map(|(f, r, _)| (f.1.clone(), r))
            .collect()
    };
    let doors = of("door");
    let glazing: Vec<Rect> = of("glazing").iter().map(|g| g.1).collect();
    let columns = of("column");
    let gaps: Vec<Rect> = doors.iter().map(|d| d.1).chain(glazing.iter().copied()).chain(columns.iter().map(|x| x.1)).collect();
    let standing = of("wall");
    let walls: Vec<J> = standing
        .iter()
        .map(|(key, r)| {
            let mut w = json!({"ref": key, "rect": numbers(r)});
            // another wall that meets this one takes its place on it too
            let mut taken = gaps.clone();
            taken.extend(across(r, standing.iter().filter(|o| o.0 != *key).map(|o| &o.1)));
            if let Some(f) = free(r, &taken) {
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
            // one string a type: a long list in one string would be cut without a count
            json!({"name": k.fam.name, "types": types})
        })
        .collect();
    // the asked budget, as the overview keeps it
    let mut o = fmt::Out::new(budget.map_or(c.max_chars, |tokens| card::budget_chars(tokens, c.max_chars)));
    if c.ed.model.old_figures() {
        o.put("note", &json!(crate::file_pick::OLD_NOTE));
    }
    o.put("level", &json!(level));
    o.put("units", &json!("metres; a box is x0, y0, x1, y1"));
    o.put("rooms_note", &json!("a list after a room's box is its outline: that room is not a rectangle"));
    o.put("free_note", &json!("free: stretches of a wall along its long side; a slanted wall or column takes its whole box"));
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
        // a partition that ends on the face of the wall
        let partition = [6.0, 0.2, 6.125, 4.0];
        assert_eq!(free(&wall, &[partition]), Some(vec![[0.0, 6.0], [6.125, 10.0]]));
        let square = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let ell = [(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (2.0, 2.0), (2.0, 4.0), (0.0, 4.0)];
        assert!(is_rectangle(&square, &[0.0, 0.0, 4.0, 4.0]));
        assert!(!is_rectangle(&ell, &[0.0, 0.0, 4.0, 4.0]));
        let lining = [0.0, 0.2, 10.0, 0.25];
        assert_eq!(across(&wall, [&lining, &partition].into_iter()), vec![partition]);
        // slanted flatter than 45 degrees: the same long side, yet it stands in the way
        let slanted = [6.0, 0.2, 9.0, 2.2];
        assert_eq!(free(&wall, &across(&wall, [&slanted].into_iter())), Some(vec![[0.0, 6.0], [9.0, 10.0]]));
        // from the slab's underside up: the wall of the storey above, not of this one
        assert!(!passes([2.7, 5.7], 0.0, 3.0));
        assert!(passes([-3.0, 6.0], 0.0, 3.0));
    }
}
