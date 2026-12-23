// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `levels[].repeat` of `author_scene`: a typical storey written once and built N times. The
//! description is spelled out before it is read, so copies pass every check the storey itself
//! passes. Each copy takes the next name ("Level 2", "Level 3"), the next elevation and all that
//! stands on the storey; doors that lead outside on the ground become windows above it, the
//! stair runs up to the top copy and the storey's roof goes on top of it.

use super::scene_cmd::Problem;
use serde_json::{json, Value as J};

type P = (f64, f64);

/// Most storeys one entry of `levels` may stand for.
const REPEAT_MOST: u64 = 60;
/// Storey height of a repeated level that gives none, m.
const HEIGHT: f64 = 3.0;
/// A door is on the edge of another room within this, m.
const ON: f64 = 0.02;
/// A level this high above zero is no ground floor: its outer doors lead to a deck or a balcony.
const GROUND: f64 = 1.0;
/// Sill and height of the window an outer door becomes on the copies, m.
const SILL: f64 = 0.9;
const WINDOW: f64 = 1.3;

/// A scene with its repeated storeys spelled out.
#[derive(Debug)]
pub struct Spelled {
    pub args: J,
    /// What the copies are, for the reply.
    pub made: Vec<String>,
    /// Where a copied entry comes from: list, its index, the index it repeats, its level.
    from: Vec<(&'static str, usize, usize, String)>,
}

impl Spelled {
    /// A problem or note about a copy named by the entry the model wrote.
    pub fn named(&self, text: &str) -> String {
        for (list, i, of, level) in &self.from {
            if let Some(rest) = text.strip_prefix(&format!("{list}[{i}]")) {
                return format!("{list}[{of}] as repeated on {level}{rest}");
            }
        }
        text.to_string()
    }

    /// The problems by the entries the model wrote: a copy's only when the storey has none.
    pub fn problems(&self, all: Vec<Problem>) -> Vec<Problem> {
        let copied = |p: &Problem| {
            self.from
                .iter()
                .any(|(list, i, ..)| p.0.starts_with(&format!("{list}[{i}]")))
        };
        let own: Vec<Problem> = all.iter().filter(|p| !copied(p)).cloned().collect();
        if !own.is_empty() {
            return own;
        }
        all.into_iter().map(|p| (self.named(&p.0), p.1)).collect()
    }
}

/// "Level 2" after "Level 1"; a name without a number at its end counts from 2.
fn next_name(name: &str, k: u64) -> String {
    let digits = name.chars().rev().take_while(char::is_ascii_digit).count();
    let (head, tail) = name.split_at(name.len() - digits);
    match tail.parse::<u64>() {
        Ok(n) if digits < 6 => format!("{head}{:0width$}", n + k, width = digits),
        _ => format!("{} {}", name.trim_end(), k + 1),
    }
}

fn pt(v: &J) -> Option<P> {
    Some((v.get(0)?.as_f64()?, v.get(1)?.as_f64()?))
}

fn ring(o: &J) -> Vec<P> {
    o["polygon"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(pt)
        .collect()
}

fn seg_dist(q: P, a: P, b: P) -> f64 {
    let d = (b.0 - a.0, b.1 - a.1);
    let l2 = d.0 * d.0 + d.1 * d.1;
    let t = if l2 < 1e-12 {
        0.0
    } else {
        (((q.0 - a.0) * d.0 + (q.1 - a.1) * d.1) / l2).clamp(0.0, 1.0)
    };
    (q.0 - a.0 - d.0 * t).hypot(q.1 - a.1 - d.1 * t)
}

fn inside(r: &[P], q: P) -> bool {
    let mut c = false;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a.1 > q.1) != (b.1 > q.1) && q.0 < (b.0 - a.0) * (q.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

/// Does a door of `rooms[me]` lead out of the building, with no floor of the storey beyond it?
fn leads_out(door: &J, me: usize, rings: &[Vec<P>], floors: &[Vec<P>]) -> bool {
    let r = &rings[me];
    let Some(e) = door["edge"]
        .as_u64()
        .map(|e| e as usize)
        .filter(|e| *e < r.len())
    else {
        return false;
    };
    let (a, b) = (r[e], r[(e + 1) % r.len()]);
    let l = (b.0 - a.0).hypot(b.1 - a.1);
    if l < ON {
        return false;
    }
    let s = door["offset"].as_f64().unwrap_or(l / 2.0);
    let at = (a.0 + (b.0 - a.0) * s / l, a.1 + (b.1 - a.1) * s / l);
    let shared = rings.iter().enumerate().any(|(k, o)| {
        k != me && (0..o.len()).any(|i| seg_dist(at, o[i], o[(i + 1) % o.len()]) < ON)
    });
    let n = ((b.1 - a.1) / l, (a.0 - b.0) / l);
    let off = |d: f64| (at.0 + n.0 * d, at.1 + n.1 * d);
    let beyond = if inside(r, off(0.6)) {
        off(-0.6)
    } else {
        off(0.6)
    };
    !shared && !floors.iter().any(|f| inside(f, beyond))
}

/// The room as it stands on a copy above the ground.
fn upstairs(room: &J, out: &[bool]) -> J {
    let mut r = room.clone();
    let Some(doors) = room["doors"].as_array().filter(|_| out.contains(&true)) else {
        return r;
    };
    let mut windows = room["windows"].as_array().cloned().unwrap_or_default();
    let mut kept = vec![];
    for (d, out) in doors.iter().zip(out) {
        if !out {
            kept.push(d.clone());
            continue;
        }
        let mut w = d.clone();
        w["sill"] = json!(SILL);
        w["height"] = json!(WINDOW);
        windows.push(w);
    }
    r["doors"] = J::from(kept);
    r["windows"] = J::from(windows);
    r
}

/// The scene with every `repeat` spelled out; `None` when there is none.
pub fn spelled(a: &J) -> Result<Option<Spelled>, Problem> {
    let Some(levels) = a["levels"]
        .as_array()
        .filter(|l| l.iter().any(|x| !x["repeat"].is_null()))
    else {
        return Ok(None);
    };
    let only = levels.len() == 1;
    let mut out = a.clone();
    let mut all: Vec<J> = levels.clone();
    all.iter_mut().filter_map(J::as_object_mut).for_each(|o| {
        o.remove("repeat");
    });
    let mut made = vec![];
    let mut from = vec![];
    for (i, l) in levels.iter().enumerate() {
        let n = match &l["repeat"] {
            J::Null => continue,
            v => v.as_u64().filter(|n| (1..=REPEAT_MOST).contains(n)),
        };
        let path = format!("levels[{i}]");
        let Some(n) = n else {
            return Err((
                format!("{path}.repeat"),
                format!(
                    "needs a whole number of storeys, 1 to {REPEAT_MOST}, the level itself counted"
                ),
            ));
        };
        let Some(name) = l["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(z) = l["elevation"].as_f64() else {
            return Err((
                format!("{path}.elevation"),
                "a repeated level gives its elevation in metres".into(),
            ));
        };
        let h = l["height"].as_f64().unwrap_or(HEIGHT);
        if n < 2 || !(h > 0.0) {
            continue;
        }
        let top = z + h * n as f64;
        for (k, o) in levels.iter().enumerate().filter(|x| x.0 != i) {
            if let Some(e) = o["elevation"]
                .as_f64()
                .filter(|e| *e > z + 1e-6 && *e < top - 1e-6)
            {
                return Err((
                    format!("levels[{k}].elevation"),
                    format!("{e} m stands among the {n} storeys of {name:?}, which reach {top:.2} m: give {top:.2} or more"),
                ));
            }
        }
        let here = |o: &J| match o["level"].as_str().map(str::trim) {
            Some(s) => s == name,
            None => only && o["level"].is_null(),
        };
        let names: Vec<String> = (1..n).map(|k| next_name(name, k)).collect();
        if let Some(t) = names.iter().find(|t| {
            levels
                .iter()
                .any(|x| x["name"].as_str().map(str::trim) == Some(t.as_str()))
        }) {
            return Err((
                format!("{path}.repeat"),
                format!("storey {t:?} is named in levels too: leave it out or lower repeat"),
            ));
        }
        let last = names.last().cloned().unwrap_or_default();
        // rooms above the copies need the stair to go on
        let on_top = levels.iter().any(|x| {
            x["elevation"].as_f64().is_some_and(|e| e >= top - 1e-6)
                && a["rooms"].as_array().into_iter().flatten().any(|r| {
                    r["level"].as_str().map(str::trim) == x["name"].as_str().map(str::trim)
                })
        });
        for (k, t) in names.iter().enumerate() {
            let mut c = json!({"name": t, "elevation": z + h * (k + 1) as f64, "height": h});
            if !l["stair"].is_null() && (*t != last || on_top) {
                c["stair"] = l["stair"].clone();
            }
            all.push(c);
        }
        let rooms: Vec<&J> = a["rooms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| here(r))
            .collect();
        let rings: Vec<Vec<P>> = rooms.iter().map(|r| ring(r)).collect();
        let floors: Vec<Vec<P>> = a["slabs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| here(s))
            .map(ring)
            .collect();
        let outer: Vec<Vec<bool>> = rooms
            .iter()
            .enumerate()
            .map(|(me, r)| {
                r["doors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|d| z < GROUND && leads_out(d, me, &rings, &floors))
                    .collect()
            })
            .collect();
        for (list, ptr) in [
            ("rooms", "/rooms"),
            ("walls", "/walls"),
            ("slabs", "/slabs"),
            ("structure.columns", "/structure/columns"),
            ("structure.beams", "/structure/beams"),
            ("families", "/families"),
        ] {
            let Some(src) = a.pointer(ptr).and_then(J::as_array) else {
                continue;
            };
            let Some(dst) = out.pointer_mut(ptr).and_then(J::as_array_mut) else {
                continue;
            };
            // a level left out means this one: with the copies there is more than one
            for o in dst.iter_mut().filter(|o| here(o)) {
                o["level"] = json!(name);
            }
            for t in &names {
                let mut nth = 0;
                for (of, o) in src.iter().enumerate().filter(|x| here(x.1)) {
                    // a column up to a named level goes through the copies already
                    if list == "structure.columns" && !o["top_level"].is_null() {
                        continue;
                    }
                    let mut c = if list == "rooms" {
                        upstairs(o, &outer[nth])
                    } else {
                        o.clone()
                    };
                    nth += 1;
                    c["level"] = json!(t);
                    from.push((list, dst.len(), of, t.clone()));
                    dst.push(c);
                }
            }
        }
        for r in out["roofs"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter(|r| here(r))
        {
            r["level"] = json!(last);
        }
        let moved = outer.iter().flatten().filter(|x| **x).count();
        let doors = if moved > 0 {
            format!("; {moved} outer door(s) of {name} are windows on the copies")
        } else {
            String::new()
        };
        made.push(format!(
            "{name} stands {n} times, up to {last} at {:.2} m{doors}",
            top - h
        ));
    }
    out["levels"] = J::from(all);
    Ok(Some(Spelled {
        args: out,
        made,
        from,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> J {
        json!({
            "levels": [{"name": "Level 1", "elevation": 0, "height": 3, "repeat": 4, "stair": [4.5, 1, 4.5, 5]}, {"name": "Roof", "elevation": 12}],
            "rooms": [
                {"level": "Level 1", "name": "Flat", "polygon": [[0, 0], [4, 0], [4, 6], [0, 6]], "doors": [{"edge": 1, "offset": 3}]},
                {"level": "Level 1", "name": "Stair", "polygon": [[4, 0], [7, 0], [7, 6], [4, 6]], "doors": [{"edge": 0, "offset": 1.5}]}
            ],
            "slabs": [{"level": "Level 1", "polygon": [[0, 0], [7, 0], [7, 6], [0, 6]]}],
            "roofs": [{"level": "Level 1", "polygon": [[0, 0], [7, 0], [7, 6], [0, 6]], "kind": "flat"}]
        })
    }

    #[test]
    fn a_typical_storey_stands_as_often_as_asked() {
        let s = spelled(&block()).unwrap().unwrap();
        let a = &s.args;
        let names: Vec<&str> = a["levels"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|l| l["name"].as_str())
            .collect();
        assert_eq!(names, ["Level 1", "Roof", "Level 2", "Level 3", "Level 4"]);
        assert_eq!(a["levels"][4]["elevation"], json!(9.0));
        assert_eq!(a["rooms"].as_array().unwrap().len(), 8);
        assert_eq!(a["slabs"].as_array().unwrap().len(), 4);
        // the stair climbs to the top copy, no farther: the roof level holds no rooms
        let stairs: Vec<bool> = a["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| !l["stair"].is_null())
            .collect();
        assert_eq!(stairs, [true, false, true, true, false]);
        assert_eq!(
            a["roofs"][0]["level"],
            json!("Level 4"),
            "the storey's roof goes on top"
        );
        assert!(a["levels"]
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["repeat"].is_null()));
    }

    #[test]
    fn the_entrance_is_a_window_above_the_ground_and_the_inner_door_a_door() {
        let s = spelled(&block()).unwrap().unwrap();
        let rooms = s.args["rooms"].as_array().unwrap();
        let (flat, stair) = (&rooms[2], &rooms[3]);
        assert_eq!(flat["doors"].as_array().unwrap().len(), 1);
        assert!(
            stair["doors"].as_array().unwrap().is_empty()
                && stair["windows"].as_array().unwrap().len() == 1,
            "{stair}"
        );
        assert_eq!(
            rooms[1]["doors"].as_array().unwrap().len(),
            1,
            "the ground floor keeps its entrance"
        );
        // a balcony slab beyond the door keeps it a door on every storey
        let mut b = block();
        b["slabs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"level": "Level 1", "polygon": [[4, -1.5], [7, -1.5], [7, 0], [4, 0]]}));
        let s = spelled(&b).unwrap().unwrap();
        assert_eq!(s.args["rooms"][3]["doors"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_wrong_repeat_says_what_to_give() {
        let mut a = block();
        a["levels"][0]["repeat"] = json!(0);
        assert!(spelled(&a).unwrap_err().1.contains("1 to 60"));
        a["levels"][0]["repeat"] = json!(5);
        let e = spelled(&a).unwrap_err();
        assert!(
            e.0 == "levels[1].elevation" && e.1.contains("15.00"),
            "{e:?}"
        );
        a = block();
        a["levels"][0]["repeat"] = J::Null;
        assert!(spelled(&a).unwrap().is_none());
    }

    #[test]
    fn problems_of_a_copy_are_named_by_the_storey_written() {
        let s = spelled(&block()).unwrap().unwrap();
        let p = vec![("rooms[3].doors[0].offset".to_string(), "off".to_string())];
        assert_eq!(
            s.problems(p.clone())[0].0,
            "rooms[1] as repeated on Level 2.doors[0].offset"
        );
        let both = vec![
            ("rooms[1].polygon".to_string(), "x".to_string()),
            p[0].clone(),
        ];
        assert_eq!(
            s.problems(both).len(),
            1,
            "the storey's own problem is enough"
        );
    }

    #[test]
    fn names_count_on() {
        assert_eq!(next_name("Level 1", 1), "Level 2");
        assert_eq!(next_name("L09", 1), "L10");
        assert_eq!(next_name("Typical", 1), "Typical 2");
        assert_eq!(next_name("3", 2), "5");
    }
}
