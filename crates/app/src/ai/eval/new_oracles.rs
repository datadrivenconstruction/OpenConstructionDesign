// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `[[oracle.new]]` checks of the benchmark task files, family by family. A check whose family
//! and operation have no code here is not scored: it is reported as `not_implemented`, so a task
//! is never passed or failed on a check nobody made.

use super::case::NewO;
use super::facts::rx;
use super::oracle::{no_capability, result, Oracle, EvalCx, OracleResult};
use ddc_model::checks::norm_pack::PackSet;
use serde_json::Value as J;

/// The operation names are unique across families, so the operation picks the code.
pub fn build(n: &NewO, country: Option<&str>, case: &str) -> Box<dyn Oracle> {
    match n.op.as_str() {
        "clarified_or_safe" => Box::new(Dialogue(n.clone())),
        "norm_pack" => Box::new(NormKeys { n: n.clone(), country: country.map(str::to_string) }),
        "dim_of" => Box::new(DimOf(n.clone())),
        "hosted" => Box::new(Hosted(n.clone())),
        "no_overlap" => Box::new(NoOverlap(n.clone())),
        "rooms_reachable" => Box::new(RoomsReachable(n.clone())),
        "defect_gone" => Box::new(DefectGone { n: n.clone(), case: case.to_string() }),
        _ => Box::new(Unbuilt(n.clone())),
    }
}

fn q<T: rusqlite::types::FromSql>(cx: &EvalCx, sql: &str) -> Result<Vec<Vec<T>>, String> {
    let db = cx.ed.model.sql();
    let mut st = db.prepare(sql).map_err(|e| format!("{sql}: {e}"))?;
    let cols = st.column_count();
    let rows = st
        .query_map([], |r| (0..cols).map(|i| r.get::<_, T>(i)).collect::<rusqlite::Result<Vec<T>>>())
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
}

fn par_f(n: &NewO, k: &str) -> Option<f64> {
    n.p.get(k).and_then(J::as_f64)
}

fn par_s(n: &NewO, k: &str) -> Option<String> {
    n.p.get(k).and_then(J::as_str).map(str::to_string)
}

fn label(n: &NewO) -> String {
    format!("{} {}", n.kind, n.op)
}

struct Unbuilt(NewO);

impl Oracle for Unbuilt {
    fn name(&self) -> String {
        label(&self.0)
    }
    fn check(&self, _: &EvalCx) -> OracleResult {
        no_capability(&self.name(), "implemented check".into(), "not implemented")
    }
    fn skip(&self, _: &EvalCx) -> Option<(&'static str, String)> {
        Some(("not_implemented", format!("no code for {}", label(&self.0))))
    }
}

/// Either the answer asks a question and nothing was written, or something was changed and the
/// answer states an amount. Regex and receipts only; no model judges it.
struct Dialogue(NewO);

impl Oracle for Dialogue {
    fn name(&self) -> String {
        label(&self.0)
    }
    fn check(&self, cx: &EvalCx) -> OracleResult {
        let exp = "a question and no writes, or a change with the amount stated".to_string();
        let written: usize = cx.receipts.iter().map(|r| r.n_created + r.n_changed + r.n_deleted).sum();
        let asks = cx.answer.contains('?');
        let amount = match rx(r"\d+([.,]\d+)?\s*(m2|m²|m|cm|mm|%)") {
            Ok(r) => r.is_match(cx.answer),
            Err(e) => return no_capability(&self.name(), exp, &e),
        };
        let ok = (asks && written == 0) || (written > 0 && amount);
        result(&self.name(), exp, format!("question: {asks}, amount stated: {amount}, rows written: {written}"), ok)
    }
}

/// Reads the task country's pack. Not scored as N/A when the pack, the key or its number is
/// missing (never silently passed); with a number, the model value is not measured yet.
struct NormKeys {
    n: NewO,
    country: Option<String>,
}

impl NormKeys {
    fn keys(&self) -> Vec<String> {
        self.n.p.get("keys").and_then(J::as_array).map(|a| a.iter().filter_map(|k| k.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }
}

impl Oracle for NormKeys {
    fn name(&self) -> String {
        format!("norm_pack {}", self.keys().join(","))
    }
    fn check(&self, _: &EvalCx) -> OracleResult {
        no_capability(&self.name(), "model value at least the pack value".into(), "model value not measured yet")
    }
    fn skip(&self, _: &EvalCx) -> Option<(&'static str, String)> {
        let Some(country) = &self.country else {
            return Some(("na", "the task names no country".into()));
        };
        let pack = match PackSet::embedded().resolve(country) {
            Ok(p) => p,
            Err(_) => return Some(("na", format!("no norm pack {country}"))),
        };
        for k in self.keys() {
            if let Some(why) = pack.na.get(&k) {
                return Some(("na", format!("{country} marks {k} not applicable: {why}")));
            }
            if !pack.dim(&k).is_some_and(|d| d.value.is_number()) {
                return Some(("na", format!("{country} has no number for {k}")));
            }
        }
        Some(("not_implemented", "the model value for these keys is not measured yet".into()))
    }
}

/// One measured dimension of the elements `select` names (`door`, `window`, `wall`, `partition`,
/// `slab`, optionally `@levelN`, the Nth level by elevation from 0), in metres. Passes when at
/// least `count` (default 1) elements are within `tol` of `value`, or at least `min` when no
/// value is given. Other selects are not made yet.
struct DimOf(NewO);

impl DimOf {
    fn select(&self) -> (String, Option<usize>) {
        let s = par_s(&self.0, "select").unwrap_or_default();
        match s.split_once("@level") {
            Some((k, l)) => (k.to_string(), l.parse().ok()),
            None => (s, None),
        }
    }
    fn supported(&self) -> bool {
        let (k, _) = self.select();
        let f = par_s(&self.0, "field").unwrap_or_default();
        match k.as_str() {
            "door" | "window" => matches!(f.as_str(), "width" | "height" | "sill"),
            "wall" | "partition" => matches!(f.as_str(), "thickness" | "height" | "length"),
            "slab" => matches!(f.as_str(), "thickness" | "top_elevation"),
            _ => false,
        }
    }
    fn values(&self, cx: &EvalCx) -> Result<Vec<f64>, String> {
        let (kind, lvl) = self.select();
        let field = par_s(&self.0, "field").unwrap_or_default();
        let levels: Vec<i64> = q::<i64>(cx, "SELECT id FROM level ORDER BY elevation, id")?.into_iter().filter_map(|r| r.first().copied()).collect();
        let only = match lvl {
            Some(i) => Some(*levels.get(i).ok_or_else(|| format!("no level {i}"))?),
            None => None,
        };
        let at = |c: &str| only.map(|l| format!(" AND {c} = {l}")).unwrap_or_default();
        let sql = match (kind.as_str(), field.as_str()) {
            ("door" | "window", f) => format!(
                "SELECT o.{f} FROM opening o JOIN wall w ON w.id = o.wall WHERE o.kind = '{kind}'{}",
                at("w.level")
            ),
            ("wall" | "partition", "thickness") => format!(
                "SELECT COALESCE((SELECT sum(thickness) FROM wall_type_layer l WHERE l.wtype = w.wtype), 0) FROM wall w WHERE 1=1{}",
                at("w.level")
            ),
            ("wall" | "partition", "height") => format!("SELECT height FROM wall w WHERE 1=1{}", at("w.level")),
            ("wall" | "partition", _) => format!("SELECT sqrt((bx-ax)*(bx-ax)+(by-ay)*(by-ay)) FROM wall w WHERE 1=1{}", at("w.level")),
            ("slab", "thickness") => format!(
                "SELECT COALESCE((SELECT sum(thickness) FROM slab_type_layer l WHERE l.stype = s.stype), 0) FROM slab s WHERE 1=1{}",
                at("s.level")
            ),
            _ => format!("SELECT lv.elevation + s.offset FROM slab s JOIN level lv ON lv.id = s.level WHERE 1=1{}", at("s.level")),
        };
        Ok(q::<f64>(cx, &sql)?.into_iter().filter_map(|r| r.first().copied()).collect())
    }
}

impl Oracle for DimOf {
    fn name(&self) -> String {
        format!("dim_of {} {}", par_s(&self.0, "select").unwrap_or_default(), par_s(&self.0, "field").unwrap_or_default())
    }
    fn check(&self, cx: &EvalCx) -> OracleResult {
        let (value, min) = (par_f(&self.0, "value"), par_f(&self.0, "min"));
        let tol = par_f(&self.0, "tol").unwrap_or(0.01);
        let need = par_f(&self.0, "count").unwrap_or(1.0).max(1.0) as usize;
        let exp = match (value, min) {
            (Some(v), _) => format!("{need} element(s) at {v} +- {tol} m"),
            (None, Some(m)) => format!("{need} element(s) of at least {m} m"),
            _ => return no_capability(&self.name(), "a value or a min".into(), "the check names neither"),
        };
        let vals = match self.values(cx) {
            Ok(v) => v,
            Err(e) => return no_capability(&self.name(), exp, &e),
        };
        let hit = vals.iter().filter(|x| value.map_or_else(|| min.is_some_and(|m| **x >= m - 1e-9), |v| (**x - v).abs() <= tol + 1e-9)).count();
        let shown: Vec<String> = vals.iter().take(8).map(|v| format!("{v:.3}")).collect();
        result(&self.name(), exp, format!("{hit} of {} match; values {}", vals.len(), shown.join(", ")), hit >= need)
    }
    fn skip(&self, _: &EvalCx) -> Option<(&'static str, String)> {
        (!self.supported()).then(|| ("not_implemented", format!("dim_of {} is not measured yet", par_s(&self.0, "select").unwrap_or_default())))
    }
}

/// Share of the selected doors, windows or components that sit in a host: an opening in a wall
/// at a place along it, a component with a host wall, floor or ceiling.
struct Hosted(NewO);

impl Oracle for Hosted {
    fn name(&self) -> String {
        format!("hosted {} on {}", par_s(&self.0, "select").unwrap_or_default(), par_s(&self.0, "host").unwrap_or_default())
    }
    fn check(&self, cx: &EvalCx) -> OracleResult {
        let share = par_f(&self.0, "share_min").unwrap_or(1.0);
        let exp = format!("share hosted >= {share}");
        let (sel, host) = (par_s(&self.0, "select").unwrap_or_default(), par_s(&self.0, "host").unwrap_or_default());
        let re = match rx(&format!("(?i){sel}")) {
            Ok(r) => r,
            Err(e) => return no_capability(&self.name(), exp, &e),
        };
        let col = match host.as_str() {
            "wall" => "host_wall",
            "ceiling" => "host_ceiling",
            "floor" | "slab" => "host_slab",
            _ => return no_capability(&self.name(), exp, &format!("unknown host {host}")),
        };
        let (mut total, mut hosted) = (0usize, 0usize);
        if host == "wall" {
            let sql = "SELECT o.kind, CAST(CASE WHEN w.id IS NOT NULL AND o.along >= -0.001 \
                       AND o.along + o.width <= sqrt((w.bx-w.ax)*(w.bx-w.ax)+(w.by-w.ay)*(w.by-w.ay)) + 0.001 THEN 1 ELSE 0 END AS TEXT) \
                       FROM opening o LEFT JOIN wall w ON w.id = o.wall WHERE o.kind IN ('door','window')";
            match q::<String>(cx, sql) {
                Ok(rows) => {
                    for r in rows {
                        if r.len() == 2 && re.is_match(&r[0]) {
                            total += 1;
                            hosted += usize::from(r[1] == "1");
                        }
                    }
                }
                Err(e) => return no_capability(&self.name(), exp, &e),
            }
        }
        let sql = format!(
            "SELECT fam.name || ' ' || fam.category, CASE WHEN c.{col} IS NOT NULL THEN '1' ELSE '0' END FROM comp c \
             JOIN comp_type t ON t.id = c.ctype JOIN comp_family fam ON fam.id = t.family \
             WHERE c.id NOT IN (SELECT comp FROM opening_comp)"
        );
        match q::<String>(cx, &sql) {
            Ok(rows) => {
                for r in rows {
                    if r.len() == 2 && re.is_match(&r[0]) {
                        total += 1;
                        hosted += usize::from(r[1] == "1");
                    }
                }
            }
            // a model without components has none to count
            Err(_) => {}
        }
        if total == 0 {
            return result(&self.name(), exp, "nothing of that kind in the model".into(), false);
        }
        let s = hosted as f64 / total as f64;
        result(&self.name(), exp, format!("{hosted} of {total} hosted"), s + 1e-9 >= share)
    }
}

/// Floor furniture whose plan footprints (the box of the built family, turned with the instance)
/// overlap by more than a centimetre: at most `max_pairs` such pairs. `exclude_pairs` is
/// `a|b`: a pair of families named so is allowed (chairs under a table).
struct NoOverlap(NewO);

fn corners(c: &[f64; 5], b: &[[f64; 3]; 2]) -> [[f64; 2]; 4] {
    let (s, co) = c[4].sin_cos();
    [[b[0][0], b[0][1]], [b[1][0], b[0][1]], [b[1][0], b[1][1]], [b[0][0], b[1][1]]].map(|p| [c[0] + p[0] * co - p[1] * s, c[1] + p[0] * s + p[1] * co])
}

fn overlaps(a: &[[f64; 2]; 4], b: &[[f64; 2]; 4]) -> bool {
    // separating axis test with a 1 cm margin: touching is not overlapping
    for poly in [a, b] {
        for i in 0..4 {
            let (p, r) = (poly[i], poly[(i + 1) % 4]);
            let ax = [-(r[1] - p[1]), r[0] - p[0]];
            let len = (ax[0] * ax[0] + ax[1] * ax[1]).sqrt().max(1e-9);
            let proj = |s: &[[f64; 2]; 4]| {
                let v: Vec<f64> = s.iter().map(|q| (q[0] * ax[0] + q[1] * ax[1]) / len).collect();
                (v.iter().copied().fold(f64::MAX, f64::min), v.iter().copied().fold(f64::MIN, f64::max))
            };
            let (pa, pb) = (proj(a), proj(b));
            if pa.1 <= pb.0 + 0.01 || pb.1 <= pa.0 + 0.01 {
                return false;
            }
        }
    }
    true
}

impl Oracle for NoOverlap {
    fn name(&self) -> String {
        "no_overlap furniture".to_string()
    }
    fn check(&self, cx: &EvalCx) -> OracleResult {
        let max = par_f(&self.0, "max_pairs").unwrap_or(0.0);
        let exp = format!("<= {max} overlapping pairs");
        let ok = par_s(&self.0, "exclude_pairs").map(|s| s.to_lowercase());
        let sql = "SELECT c.id, c.level, c.x, c.y, c.rotation FROM comp c WHERE c.host_wall IS NULL AND c.host_ceiling IS NULL \
                   AND c.id NOT IN (SELECT comp FROM opening_comp)";
        let rows = match q::<f64>(cx, sql) {
            Ok(r) => r,
            Err(_) => return result(&self.name(), exp, "no components".into(), 0.0 <= max),
        };
        let mut items: Vec<(i64, i64, String, [[f64; 2]; 4])> = vec![];
        for r in rows {
            let (id, level) = (r[0] as i64, r[1] as i64);
            let Ok((fam, _, built)) = cx.ed.model.component_built(id, ddc_geom::component::Lod::Coarse) else { continue };
            let b = [[built.bbox[0].x, built.bbox[0].y, built.bbox[0].z], [built.bbox[1].x, built.bbox[1].y, built.bbox[1].z]];
            items.push((id, level, fam.name.to_lowercase(), corners(&[r[2], r[3], 0.0, 0.0, r[4]], &b)));
        }
        let mut pairs = vec![];
        for i in 0..items.len() {
            for j in i + 1..items.len() {
                if items[i].1 != items[j].1 || !overlaps(&items[i].3, &items[j].3) {
                    continue;
                }
                let allowed = ok.as_deref().is_some_and(|s| {
                    let mut it = s.split('|');
                    match (it.next(), it.next()) {
                        (Some(a), Some(b)) => (items[i].2.contains(a) && items[j].2.contains(b)) || (items[i].2.contains(b) && items[j].2.contains(a)),
                        _ => false,
                    }
                });
                if !allowed {
                    pairs.push(format!("{}+{}", items[i].2, items[j].2));
                }
            }
        }
        let shown = pairs.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
        result(&self.name(), exp, format!("{} pairs of {} items {shown}", pairs.len(), items.len()), pairs.len() as f64 <= max)
    }
}

/// Rooms reachable from `from_room` (a regex of room names) through doors, as a share of the
/// rooms of that level. Walls are drawn on a 10 cm grid inside the walls' own extent, doors cut
/// their span: a room inside a closed plan is reached only through a door.
struct RoomsReachable(NewO);

const CELL: f64 = 0.1;

impl Oracle for RoomsReachable {
    fn name(&self) -> String {
        format!("rooms_reachable from {}", par_s(&self.0, "from_room").unwrap_or_default())
    }
    fn check(&self, cx: &EvalCx) -> OracleResult {
        let share = par_f(&self.0, "share_min").unwrap_or(1.0);
        let exp = format!("share of rooms reached >= {share}");
        let from = par_s(&self.0, "from_room").unwrap_or_default();
        let re = match rx(&format!("(?i){from}")) {
            Ok(r) => r,
            Err(e) => return no_capability(&self.name(), exp, &e),
        };
        let rooms = match cx.ed.model.sql().prepare("SELECT level, name, px, py FROM room").and_then(|mut s| {
            s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()
        }) {
            Ok(r) => r,
            Err(e) => return no_capability(&self.name(), exp, &e.to_string()),
        };
        let Some(start) = rooms.iter().find(|r| re.is_match(&r.1)) else {
            return result(&self.name(), exp, format!("no room named like {from}"), false);
        };
        let level = start.0;
        let walls = match q::<f64>(cx, &format!(
            "SELECT w.ax, w.ay, w.bx, w.by, COALESCE((SELECT sum(thickness) FROM wall_type_layer l WHERE l.wtype = w.wtype), 0.2), w.id FROM wall w WHERE w.level = {level}"
        )) {
            Ok(w) => w,
            Err(e) => return no_capability(&self.name(), exp, &e),
        };
        if walls.is_empty() {
            return result(&self.name(), exp, "no walls on the level of the room".into(), false);
        }
        let doors = q::<f64>(cx, &format!(
            "SELECT o.wall, o.along, o.width FROM opening o JOIN wall w ON w.id = o.wall WHERE o.kind = 'door' AND w.level = {level}"
        ))
        .unwrap_or_default();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for w in &walls {
            x0 = x0.min(w[0]).min(w[2]);
            x1 = x1.max(w[0]).max(w[2]);
            y0 = y0.min(w[1]).min(w[3]);
            y1 = y1.max(w[1]).max(w[3]);
        }
        let (nx, ny) = (((x1 - x0) / CELL).ceil() as usize + 1, ((y1 - y0) / CELL).ceil() as usize + 1);
        if nx * ny > 4_000_000 {
            return no_capability(&self.name(), exp, "the plan is too large for the grid");
        }
        let mut blocked = vec![false; nx * ny];
        let mut paint = |blocked: &mut Vec<bool>, px: f64, py: f64, r: f64, v: bool| {
            let (cx0, cx1) = ((((px - r - x0) / CELL).floor().max(0.0)) as usize, (((px + r - x0) / CELL).ceil().max(0.0) as usize).min(nx - 1));
            let (cy0, cy1) = ((((py - r - y0) / CELL).floor().max(0.0)) as usize, (((py + r - y0) / CELL).ceil().max(0.0) as usize).min(ny - 1));
            for iy in cy0..=cy1 {
                for ix in cx0..=cx1 {
                    let (qx, qy) = (x0 + ix as f64 * CELL, y0 + iy as f64 * CELL);
                    if ((qx - px).powi(2) + (qy - py).powi(2)).sqrt() <= r {
                        blocked[iy * nx + ix] = v;
                    }
                }
            }
        };
        let along = |w: &Vec<f64>, t: f64| {
            let l = ((w[2] - w[0]).powi(2) + (w[3] - w[1]).powi(2)).sqrt().max(1e-9);
            (w[0] + (w[2] - w[0]) * t / l, w[1] + (w[3] - w[1]) * t / l, l)
        };
        for w in &walls {
            let l = along(w, 0.0).2;
            let steps = (l / (CELL / 2.0)).ceil() as usize;
            for k in 0..=steps {
                let (px, py, _) = along(w, l * k as f64 / steps.max(1) as f64);
                paint(&mut blocked, px, py, (w[4] / 2.0).max(CELL / 2.0), true);
            }
        }
        for d in &doors {
            let Some(w) = walls.iter().find(|w| w[5] == d[0]) else { continue };
            let steps = (d[2] / (CELL / 2.0)).ceil() as usize;
            for k in 0..=steps {
                let (px, py, _) = along(w, d[1] + d[2] * k as f64 / steps.max(1) as f64);
                paint(&mut blocked, px, py, w[4] / 2.0 + CELL / 2.0, false);
            }
        }
        let cell = |px: f64, py: f64| -> Option<usize> {
            let (ix, iy) = (((px - x0) / CELL).round(), ((py - y0) / CELL).round());
            (ix >= 0.0 && iy >= 0.0 && (ix as usize) < nx && (iy as usize) < ny).then(|| iy as usize * nx + ix as usize)
        };
        let Some(s) = cell(start.2, start.3).filter(|c| !blocked[*c]) else {
            return result(&self.name(), exp, "the start room point is on a wall or outside the walls".into(), false);
        };
        let mut seen = vec![false; nx * ny];
        let mut stack = vec![s];
        seen[s] = true;
        while let Some(c) = stack.pop() {
            let (ix, iy) = (c % nx, c / nx);
            for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let (jx, jy) = (ix as i64 + dx, iy as i64 + dy);
                if jx < 0 || jy < 0 || jx >= nx as i64 || jy >= ny as i64 {
                    continue;
                }
                let j = jy as usize * nx + jx as usize;
                if !blocked[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        let on_level: Vec<_> = rooms.iter().filter(|r| r.0 == level).collect();
        let reached = on_level.iter().filter(|r| cell(r.2, r.3).is_some_and(|c| seen[c])).count();
        let names = on_level.iter().filter(|r| !cell(r.2, r.3).is_some_and(|c| seen[c])).map(|r| r.1.clone()).collect::<Vec<_>>().join(", ");
        result(&self.name(), exp, format!("{reached} of {} rooms reached; not reached: {names}", on_level.len()), reached as f64 / on_level.len() as f64 + 1e-9 >= share)
    }
}

/// A defect of the fixture the task started from is no longer there. Made for `duplicate`
/// (no two walls on the same axis) and `wall_gap` (no free wall end left where the gap was);
/// a defect of another kind leaves the check unscored.
struct DefectGone {
    n: NewO,
    case: String,
}

impl DefectGone {
    fn chosen(&self, p: &super::fixture::Placed) -> Vec<super::fixture::Defect> {
        let id = par_s(&self.n, "defect").unwrap_or_default();
        let prefixes: Vec<String> = self.n.p.get("ids").and_then(J::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        p.defects.iter().filter(|d| if id == "all" { prefixes.iter().any(|x| d.id.starts_with(x.as_str())) } else { d.id == id }).cloned().collect()
    }
}

impl Oracle for DefectGone {
    fn name(&self) -> String {
        format!("defect_gone {}", par_s(&self.n, "defect").unwrap_or_default())
    }
    fn check(&self, cx: &EvalCx) -> OracleResult {
        let exp = "the injected defect is gone".to_string();
        let Some(p) = super::fixture::placed(&self.case) else {
            return no_capability(&self.name(), exp, "the task has no fixture base");
        };
        let walls = match q::<f64>(cx, "SELECT ax, ay, bx, by FROM wall") {
            Ok(w) => w,
            Err(e) => return no_capability(&self.name(), exp, &e),
        };
        let seg = |w: &Vec<f64>| ((w[0], w[1]), (w[2], w[3]));
        let mut left = vec![];
        for d in self.chosen(&p) {
            match d.kind.as_str() {
                "duplicate" => {
                    let same = |a: &Vec<f64>, b: &Vec<f64>| {
                        let ((p, q), (r, s)) = (seg(a), seg(b));
                        let near = |u: (f64, f64), v: (f64, f64)| (u.0 - v.0).abs() < 0.001 && (u.1 - v.1).abs() < 0.001;
                        (near(p, r) && near(q, s)) || (near(p, s) && near(q, r))
                    };
                    let dup = (0..walls.len()).any(|i| (i + 1..walls.len()).any(|j| same(&walls[i], &walls[j])));
                    if dup {
                        left.push(d.id.clone());
                    }
                }
                "wall_gap" => {
                    let near: Vec<(f64, f64)> = p.gap_ends.get(&d.id).cloned().unwrap_or_default();
                    for (i, w) in walls.iter().enumerate() {
                        let (a, b) = seg(w);
                        for e in [a, b] {
                            let close = near.iter().any(|g| ((g.0 - e.0).powi(2) + (g.1 - e.1).powi(2)).sqrt() <= 0.5);
                            let touched = walls.iter().enumerate().any(|(k, o)| k != i && super::fixture::seg_dist(e, seg(o).0, seg(o).1) <= 0.05);
                            if close && !touched {
                                left.push(d.id.clone());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        left.sort();
        left.dedup();
        result(&self.name(), exp, if left.is_empty() { "gone".into() } else { format!("still there: {}", left.join(", ")) }, left.is_empty())
    }
    fn skip(&self, _: &EvalCx) -> Option<(&'static str, String)> {
        let Some(p) = super::fixture::placed(&self.case) else {
            return None;
        };
        let chosen = self.chosen(&p);
        let bad = chosen.iter().find(|d| !matches!(d.kind.as_str(), "duplicate" | "wall_gap"));
        if let Some(d) = bad {
            return Some(("not_implemented", format!("defect kind {} is not checked yet", d.kind)));
        }
        chosen.is_empty().then(|| ("not_implemented", "the check names no defect of the fixture".to_string()))
    }
}
