// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room tool, numbering along a path: click through the rooms, Enter writes the numbers in the
//! order the path enters them. One record, one undo step.

use super::{commit, shown, Active, Rec};
use crate::editor::Editor;
use ddc_geom::{v2, V2};
use ddc_model::{Error, Model, RoomSpec};
use egui::{self, Pos2, Stroke, Vec2};

/// Rooms of `level`: id, what it is, its contours (outer and holes).
type Rooms = Vec<(i64, RoomSpec, Vec<Vec<V2>>)>;

/// What numbering reads: the rooms of the level and the numbers held on other levels. Kept while
/// the model does not change, so a mouse move reads nothing.
pub(super) struct Read {
    key: (u64, u64),
    rooms: Rooms,
    elsewhere: Vec<String>,
}

fn read(m: &Model, level: i64, key: (u64, u64)) -> Result<Read, Error> {
    let found: Vec<(i64, RoomSpec)> = m
        .sql()
        .prepare("SELECT id,name,number,px,py,height FROM room WHERE level=?1 ORDER BY id")?
        .query_map([level], |r| {
            let spec = RoomSpec { level, name: r.get(1)?, number: r.get(2)?, point: (r.get(3)?, r.get(4)?), height: r.get(5)? };
            Ok((r.get(0)?, spec))
        })?
        .collect::<Result<_, _>>()?;
    let rooms = found
        .into_iter()
        .map(|(id, spec)| {
            let rings = m.room_quantities(id)?.map_or(vec![], |q| q.rings);
            let rings = rings.into_iter().map(|r| r.into_iter().map(|p| v2(p.0, p.1)).collect()).collect();
            Ok((id, spec, rings))
        })
        .collect::<Result<_, Error>>()?;
    let elsewhere = m
        .sql()
        .prepare("SELECT number FROM room WHERE level<>?1")?
        .query_map([level], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(Read { key, rooms, elsewhere })
}

fn inside(p: V2, rings: &[Vec<V2>]) -> bool {
    let mut odd = false;
    for ring in rings {
        for (i, &a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                odd = !odd;
            }
        }
    }
    odd
}

/// Distance along `path` at which it is first inside the contours; `None`: it never is.
fn entry(path: &[V2], rings: &[Vec<V2>]) -> Option<f64> {
    if path.first().is_some_and(|&p| inside(p, rings)) {
        return Some(0.0);
    }
    let mut done = 0.0;
    for w in path.windows(2) {
        let d = w[1] - w[0];
        let mut cuts = vec![0.0, 1.0];
        for ring in rings {
            for (i, &a) in ring.iter().enumerate() {
                let e = ring[(i + 1) % ring.len()] - a;
                let den = d.cross(e);
                if den.abs() > 1e-12 {
                    let (t, u) = ((a - w[0]).cross(e) / den, (a - w[0]).cross(d) / den);
                    if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                        cuts.push(t);
                    }
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        let first = cuts.windows(2).find(|c| c[1] - c[0] > 1e-9 && inside(w[0] + d * ((c[0] + c[1]) / 2.0), rings));
        if let Some(c) = first {
            return Some(done + c[0] * d.len());
        }
        done += d.len();
    }
    None
}

/// What to number and how: the first number, the step, the text before the number and the word
/// an automatic room name starts with.
#[derive(Clone)]
struct Rule {
    from: String,
    step: usize,
    prefix: String,
    base: String,
    per_level: bool,
}

impl Rule {
    fn of(a: &Active) -> Rule {
        Rule {
            from: a.opts.number_from.trim().to_string(),
            step: a.opts.number_step.max(1),
            prefix: a.opts.number_prefix.clone(),
            base: a.t("tool.room.name"),
            per_level: a.opts.number_per_level,
        }
    }

    /// The first number as the text before its digits, the count and the width a leading zero
    /// keeps ("A-01"); None: it does not end in digits. Empty counts from 1.
    fn first(&self) -> Option<(&str, usize, usize)> {
        if self.from.is_empty() {
            return Some(("", 1, 0));
        }
        let head = self.from.trim_end_matches(|c: char| c.is_ascii_digit());
        let digits = &self.from[head.len()..];
        let width = if digits.starts_with('0') { digits.len() } else { 0 };
        Some((head, digits.parse().ok()?, width))
    }
}

/// The rooms the path enters, in that order, as they will be. A number a room outside the path
/// holds is passed over.
fn plan(read: &Read, path: &[V2], rule: &Rule) -> Result<Vec<(i64, RoomSpec, String)>, Error> {
    let all = &read.rooms;
    let mut hit: Vec<(f64, usize)> = all.iter().enumerate().filter_map(|(k, r)| entry(path, &r.2).map(|d| (d, k))).collect();
    hit.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut taken: Vec<&str> = all
        .iter()
        .enumerate()
        .filter(|(k, _)| !hit.iter().any(|h| h.1 == *k))
        .map(|(_, r)| r.1.number.trim())
        .collect();
    if !rule.per_level {
        taken.extend(read.elsewhere.iter().map(|n| n.trim()));
    }
    let (head, mut n, width) = rule.first().ok_or_else(|| Error::Invalid("room numbers: the first number has no digits".into()))?;
    let mut out = vec![];
    for (_, k) in hit {
        let number = loop {
            let s = format!("{}{head}{n:0width$}", rule.prefix);
            let next = n.checked_add(rule.step).ok_or_else(|| Error::Invalid("room numbers: too large".into()))?;
            n = next;
            if !taken.contains(&s.trim()) {
                break s;
            }
        };
        let (id, mut spec, _) = all[k].clone();
        let old = std::mem::replace(&mut spec.number, number);
        // a name made from the number follows it
        if spec.name == format!("{} {old}", rule.base) {
            spec.name = format!("{} {}", rule.base, spec.number);
        }
        out.push((id, spec, old));
    }
    Ok(out)
}

/// What the preview shows: each room of the path, the leg to the cursor with it, and its number.
pub(super) fn refresh(ed: &Editor, a: &mut Active) {
    a.numbers.clear();
    if !a.opts.renumber {
        a.pts.clear();
        return;
    }
    let mut path = a.pts.clone();
    path.push(shown(ed, a));
    let key = ed.cache_key();
    if a.read.as_ref().is_none_or(|r| r.key != key) {
        a.read = read(&ed.model, a.level, key).ok();
    }
    let rule = Rule::of(a);
    let list = a.read.as_ref().map_or(Ok(vec![]), |r| plan(r, &path, &rule)).unwrap_or_default();
    a.numbers = list.into_iter().map(|r| (v2(r.1.point.0, r.1.point.1), r.1.number)).collect();
}

/// Enter: the numbers of the rooms along the clicked points are written.
pub(super) fn finish(ed: &mut Editor, a: &mut Active) {
    if a.pts.is_empty() {
        return;
    }
    let (level, path, rule) = (a.level, a.pts.clone(), Rule::of(a));
    if rule.first().is_none() {
        ed.status = Some(a.t("room_number.first"));
        return;
    }
    let n = match read(&ed.model, level, (0, 0)).and_then(|r| plan(&r, &path, &rule)) {
        Ok(list) => list.len(),
        Err(e) => {
            ed.status = Some(crate::constraints_ui::report(&e));
            return;
        }
    };
    if n == 0 {
        ed.status = Some(a.t("room_number.none"));
        return;
    }
    let rec = Rec::new("room_number", move |m| {
        let mut wrote = 0;
        for (id, spec, old) in plan(&read(m, level, (0, 0))?, &path, &rule)? {
            if spec.number != old {
                m.update_room(id, &spec)?;
                wrote += 1;
            }
        }
        Ok(wrote)
    });
    if commit(ed, a, Ok(rec)) {
        ed.status = Some(a.cat.tf("room_number.done", &[("n", &n.to_string())]));
        a.pts.clear();
        a.numbers.clear();
    }
}

pub(super) fn preview(p: &egui::Painter, a: &Active, st: Stroke, to_s: &dyn Fn(V2) -> Pos2) {
    let mut line: Vec<Pos2> = a.pts.iter().map(|q| to_s(*q)).collect();
    let font = egui::FontId::proportional(ddc_ui::theme::type_size::BODY);
    if line.is_empty() {
        let at = to_s(a.cur) + Vec2::new(12.0, 12.0);
        p.text(at, egui::Align2::LEFT_TOP, a.t("room_number.hint"), font.clone(), st.color);
    } else {
        line.push(to_s(a.cur));
        p.add(egui::Shape::line(line, st));
    }
    for (at, number) in &a.numbers {
        let at = to_s(*at);
        p.circle_filled(at, 3.0, st.color);
        p.text(at - Vec2::new(0.0, 6.0), egui::Align2::CENTER_BOTTOM, number, font.clone(), st.color);
    }
}

/// The fields of the options row.
pub(super) fn options(ui: &mut egui::Ui, cat: &ddc_ui::i18n::Catalog, o: &mut super::Opts) {
    super::opt_field::toggle(ui, &cat.t("room_number.along"), &mut o.renumber);
    if !o.renumber {
        return;
    }
    ui.label(cat.t("sheet_num.first"));
    ui.add(egui::TextEdit::singleline(&mut o.number_from).desired_width(60.0).hint_text("1"));
    super::opt_field::count(ui, &cat.t("sheet_num.step"), &mut o.number_step, (1, 1000));
    ui.label(cat.t("tagt.prefix"));
    ui.add(egui::TextEdit::singleline(&mut o.number_prefix).desired_width(60.0));
    super::opt_field::toggle(ui, &cat.t("room_number.per_level"), &mut o.number_per_level);
}

#[cfg(test)]
mod tests {
    use super::super::{arm, Kind};
    use super::*;
    use crate::wall_tool::{Event, Key};

    /// Three rooms in a row, 5 m each, numbered 1, 2, 3 from the left.
    fn row() -> Editor {
        let mut e = Editor::new_in_memory().unwrap();
        let t = e.types[1].id;
        for k in 0..3 {
            let x0 = 5.0 * f64::from(k);
            let p = [(x0, 0.0), (x0 + 5.0, 0.0), (x0 + 5.0, 4.0), (x0, 4.0)];
            for i in 0..if k == 0 { 4 } else { 3 } {
                let (a, b) = (p[i], p[(i + 1) % 4]);
                e.model
                    .add_wall(&ddc_model::WallSpec { a, b, level: e.level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None })
                    .unwrap();
            }
        }
        for (k, x) in [2.5, 7.5, 12.5].into_iter().enumerate() {
            let number = (k + 1).to_string();
            let spec = RoomSpec { level: e.level, name: "Office".into(), number, point: (x, 2.0), height: 3.0 };
            e.model.add_room(&spec).unwrap();
        }
        e.reload().unwrap();
        arm(&mut e, Kind::Room, crate::ui_lang());
        e
    }

    fn numbers(e: &Editor) -> Vec<String> {
        read(&e.model, e.level, (0, 0)).unwrap().rooms.into_iter().map(|r| r.1.number).collect()
    }

    #[test]
    fn a_path_numbers_the_rooms_it_crosses_in_one_step() {
        let mut e = row();
        {
            let a = e.model_tool_mut().unwrap();
            a.opts.renumber = true;
            (a.opts.number_from, a.opts.number_step, a.opts.number_prefix) = ("01".into(), 2, "B-".into());
        }
        let steps = e.undo_len();
        // from the right room leftwards to the middle one: the left room is not touched
        e.handle(Event::Click(v2(13.0, 1.0)));
        e.handle(Event::Move(v2(7.0, 1.0)));
        let shown: Vec<String> = e.model_tool().unwrap().numbers.iter().map(|n| n.1.clone()).collect();
        assert_eq!(shown, ["B-01", "B-03"], "seen before the end");
        assert_eq!(numbers(&e), ["1", "2", "3"]);
        e.handle(Event::Click(v2(7.0, 1.0)));
        e.handle(Event::Key(Key::Enter));
        assert_eq!(numbers(&e), ["1", "B-03", "B-01"]);
        assert_eq!(e.undo_len(), steps + 1);
        e.undo();
        assert_eq!(numbers(&e), ["1", "2", "3"]);
    }

    #[test]
    fn a_number_held_outside_the_path_is_passed_over() {
        let mut e = row();
        let up = e.model.add_level("Upper", 3.0).unwrap();
        e.model.add_room(&RoomSpec { level: up, name: "Store".into(), number: "2".into(), point: (2.5, 2.0), height: 3.0 }).unwrap();
        let got = |per_level, from: &str| {
            let rule = Rule { from: from.into(), step: 1, prefix: String::new(), base: "Room".into(), per_level };
            let read = read(&e.model, e.level, (0, 0)).unwrap();
            let got = plan(&read, &[v2(12.5, 2.0), v2(7.5, 2.0)], &rule);
            got.map(|g| g.into_iter().map(|r| r.1.number).collect::<Vec<_>>())
        };
        // "1" is held on this level, "2" on the one above
        assert_eq!(got(false, "1").unwrap(), ["3", "4"]);
        assert_eq!(got(true, "1").unwrap(), ["2", "3"]);
        assert_eq!(got(false, "A-09").unwrap(), ["A-09", "A-10"]);
        assert!(got(false, "A").is_err(), "no digits to count from");
    }
}
