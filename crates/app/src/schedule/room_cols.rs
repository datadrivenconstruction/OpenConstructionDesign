// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! From room / To room of doors and windows: the leaf opens into the second. Both are read from
//! the model each time, so they follow a moved wall, a flipped leaf and a renamed room.

use super::{col, tl, Cat, Edit, Kind, Table, Val};
use crate::editor::Editor;
use ddc_ui::i18n::Lang;
use std::collections::HashMap;

pub const KEYS: [&str; 2] = ["from_room", "to_room"];

/// Finishes of each room and the wall area they cover: whole, openings, what is left.
fn finishes(ed: &Editor, tb: &mut Table, lang: Lang, level: i64) {
    let rows = match tb.rows.is_empty() {
        true => vec![],
        false => ed.model.project_room_finishes(level).unwrap_or_default(),
    };
    let by_room: HashMap<i64, _> = rows.into_iter().map(|f| (f.room, f)).collect();
    let name = |id: &str| {
        let key = format!("dset.finish.{id}");
        let t = tl(lang, &key);
        Val::T(if t == key { id.to_string() } else { t })
    };
    for r in &mut tb.rows {
        match by_room.get(&r.id) {
            Some(f) => r.vals.extend([
                name(&f.floor),
                name(&f.walls),
                name(&f.ceiling),
                Val::N(f.walls_perimeter),
                Val::N(f.wall_area),
                Val::N(f.openings_area),
                Val::N(f.wall_area - f.openings_area),
            ]),
            None => r.vals.extend([(); 7].map(|_| Val::T(String::new()))),
        }
    }
    for (key, title, kind) in [
        ("finish_floor", "dset.finish.col.floor", Kind::Text),
        ("finish_walls", "dset.finish.col.walls", Kind::Text),
        ("finish_ceiling", "dset.finish.col.ceiling", Kind::Text),
        ("walls_perimeter", "sched.col.walls_perimeter", Kind::Len),
        ("walls_gross", "sched.col.walls_gross", Kind::Area),
        ("walls_openings", "sched.col.walls_openings", Kind::Area),
        ("walls_net", "sched.col.walls_net", Kind::Area),
    ] {
        tb.cols.push(col(key, tl(lang, title), kind, Edit::No));
    }
}

/// Appends the two columns; the cells are empty on a side without a room.
pub(super) fn extend(ed: &Editor, tb: &mut Table, lang: Lang, level: i64) {
    if tb.cat == Cat::Rooms {
        return finishes(ed, tb, lang, level);
    }
    if !matches!(tb.cat, Cat::Doors | Cat::Windows) {
        return;
    }
    let pairs = match tb.rows.is_empty() {
        true => HashMap::new(),
        false => ed.model.opening_rooms(level).unwrap_or_default(),
    };
    let names = match pairs.is_empty() {
        true => HashMap::new(),
        false => names(ed, level),
    };
    let text = |id: Option<i64>| Val::T(id.and_then(|id| names.get(&id).cloned()).unwrap_or_default());
    for r in &mut tb.rows {
        let (from, to) = pairs.get(&r.id).copied().unwrap_or_default();
        r.vals.push(text(from));
        r.vals.push(text(to));
    }
    tb.cols.push(col(KEYS[0], tl(lang, "sched.col.from_room"), Kind::Text, Edit::No));
    tb.cols.push(col(KEYS[1], tl(lang, "sched.col.to_room"), Kind::Text, Edit::No));
}

/// "Number name" of the level's rooms; a room without either shows as #id.
fn names(ed: &Editor, level: i64) -> HashMap<i64, String> {
    let read = || -> rusqlite::Result<HashMap<i64, String>> {
        let mut st = ed.model.sql().prepare("SELECT id, number, name FROM room WHERE level=?1")?;
        let rows = st.query_map([level], |r| {
            let (id, number, name): (i64, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let s = format!("{} {}", number.trim(), name.trim());
            Ok((id, match s.trim() {
                "" => format!("#{id}"),
                s => s.to_string(),
            }))
        })?;
        rows.collect()
    };
    read().unwrap_or_default()
}

#[cfg(test)]
#[path = "room_cols_tests.rs"]
mod tests;
