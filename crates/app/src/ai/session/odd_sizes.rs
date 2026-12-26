// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sizes that read like a slip of unit, so a write that queues them can say so. Coordinates and
//! sizes are metres; nothing is converted and nothing is refused.

use ddc_model::Model;

/// (what, id, which measure, metres); straight walls are filtered by their squared length.
const ODD: &str = "SELECT 'wall', id, 'long', len2 FROM (SELECT id, (bx-ax)*(bx-ax) + (by-ay)*(by-ay) AS len2 \
    FROM wall WHERE bulge = 0 AND axis_kind = 0) WHERE len2 < 0.0025 OR len2 > 1000000 \
    UNION ALL SELECT 'wall', id, 'high', height FROM wall WHERE (height > 0 AND height < 0.05) OR height > 1000 \
    UNION ALL SELECT kind, id, 'wide', width FROM opening WHERE width < 0.02 OR width > 50 \
    UNION ALL SELECT kind, id, 'high', height FROM opening WHERE height < 0.02 OR height > 50 \
    UNION ALL SELECT 'slab type', stype, 'thick', SUM(thickness) FROM slab_type_layer GROUP BY stype \
    HAVING SUM(thickness) < 0.005 OR SUM(thickness) > 5 \
    UNION ALL SELECT 'wall type', wtype, 'thick', SUM(thickness) FROM wall_type_layer GROUP BY wtype \
    HAVING SUM(thickness) < 0.005 OR SUM(thickness) > 5";

fn say(what: &str, id: i64, side: &str, v: f64) -> String {
    let likely = if v < 1.0 { v * 1000.0 } else { v / 1000.0 };
    let (v, likely) = ((v * 1e4).round() / 1e4, (likely * 1e3).round() / 1e3);
    format!("{what} {id} is {v} m {side}: did you mean {likely} m? sizes are metres; nothing was converted")
}

/// The findings of the whole model; the caller reports those a write added.
pub fn odd_sizes(m: &Model) -> Vec<String> {
    // columns of the query: what, id, side, value
    let sized = || {
        let mut st = m.sql().prepare(ODD).ok()?;
        let all = st.query_map([], |r| {
            let (what, id, side, v): (String, i64, String, f64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            // the query gives a length squared: SQLite may lack sqrt
            Ok(say(&what, id, &side, if side == "long" { v.sqrt() } else { v }))
        });
        let all = all.ok()?.collect::<Result<Vec<_>, _>>();
        all.ok()
    };
    let arcs = || {
        let mut st = m.sql().prepare("SELECT id FROM wall WHERE bulge <> 0").ok()?;
        let all = st.query_map([], |r| r.get::<_, i64>(0));
        let all = all.ok()?.collect::<Result<Vec<_>, _>>();
        all.ok()
    };
    let shapes = || {
        let mut st = m.sql().prepare("SELECT id, shape FROM member_type").ok()?;
        let all = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)));
        let all = all.ok()?.collect::<Result<Vec<_>, _>>();
        all.ok()
    };
    let mut out: Vec<String> = sized().unwrap_or_default();
    for id in arcs().unwrap_or_default() {
        if let Ok(len) = m.wall_length(id) {
            if !(0.05..=1000.0).contains(&len) {
                out.push(say("curved wall", id, "long", len));
            }
        }
    }
    // a column or beam section: `shape b h ...`, the outer sizes first
    for (id, shape) in shapes().unwrap_or_default() {
        if shape.starts_with("poly") {
            continue;
        }
        let outer = shape.split_whitespace().skip(1).take(2).filter_map(|w| w.parse::<f64>().ok()); // num-lint: the file's own section text
        let most = outer.fold(0.0, f64::max);
        if most > 0.0 && !(0.01..=5.0).contains(&most) {
            out.push(say("column or beam type", id, "wide", most));
        }
    }
    out
}
