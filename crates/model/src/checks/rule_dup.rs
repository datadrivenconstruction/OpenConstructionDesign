// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Coincident elements: identical geometry on one level, walls in one place.

use super::util::{key, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{Error, Model};

pub(super) struct Duplicates;

/// SQL itself groups identical rows: for 200k elements this is a single table pass.
fn groups(m: &Model, table: &str, sql: &str, w: &Within, s: &mut Sink<'_>) -> Result<(), Error> {
    let mut st = m.db.prepare(sql)?;
    let rows = st.query_map([], |r| r.get::<_, String>(0))?;
    for row in rows {
        let mut list: Vec<i64> = row?.split(',').filter_map(|x| x.parse().ok()).collect();
        list.sort_unstable();
        if list.len() < 2 || !list.iter().any(|id| w.has(table, *id)) {
            continue;
        }
        let copies = list.len();
        let elements = list.iter().map(|id| key(table, *id)).collect();
        let extra = list[1..].iter().map(|id| key(table, *id)).collect();
        s.add(
            Severity::Warning,
            elements,
            None,
            "ai.check.duplicate",
            vec![("table", table.to_string())],
            Fix::Delete(extra),
            Measure::count(copies, 1),
        );
    }
    Ok(())
}

impl CheckRule for Duplicates {
    fn id(&self) -> &'static str {
        "duplicates"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let same = |table: &str, cols: &str, level: &str| {
            format!(
                "SELECT group_concat(id) FROM {table} WHERE 1{} GROUP BY {cols} HAVING COUNT(*)>1 ORDER BY MIN(id)",
                w.level_sql(level)
            )
        };
        groups(
            m,
            "col",
            &same("col", "level, ROUND(x,3), ROUND(y,3)", "level"),
            &w,
            &mut s,
        )?;
        groups(m, "beam", &same("beam", "level, ROUND(ax,3), ROUND(ay,3), ROUND(az,3), ROUND(bx,3), ROUND(by,3), ROUND(bz,3)", "level"), &w, &mut s)?;
        groups(
            m,
            "comp",
            &same(
                "comp",
                // a hosted instance's x and y are measured on its host
                "level, ctype, ROUND(x,3), ROUND(y,3), ROUND(z,3), ROUND(rotation,4), \
                 IFNULL(host_wall,0), IFNULL(host_slab,0), IFNULL(host_ceiling,0), IFNULL(host_roof,0)",
                "level",
            ),
            &w,
            &mut s,
        )?;
        let rooms = format!(
            "SELECT group_concat(r.id) FROM room r JOIN room_qty q ON q.room=r.id WHERE 1{} GROUP BY r.level, q.rings HAVING COUNT(*)>1 ORDER BY MIN(r.id)",
            w.level_sql("r.level")
        );
        groups(m, "room", &rooms, &w, &mut s)?;
        let slabs = format!(
            "SELECT group_concat(id) FROM (SELECT t.id id, t.level level, \
             (SELECT group_concat(printf('%.3f,%.3f', v.x, v.y), ';') FROM (SELECT x, y FROM slab_vertex WHERE slab=t.id AND ring=0 ORDER BY idx) v) outline \
             FROM slab t WHERE 1{}) GROUP BY level, outline HAVING COUNT(*)>1 ORDER BY MIN(id)",
            w.level_sql("t.level")
        );
        groups(m, "slab", &slabs, &w, &mut s)?;
        super::rule_same_place::walls(m, &w, &mut s)?;
        s.done();
        Ok(())
    }
}
