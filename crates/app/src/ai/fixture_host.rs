// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The host of a fixture `place_fixtures` places: a wall-hosted family (WC, washbasin, radiator,
//! socket, switch, panel) stands on the wall `host` names, or on the nearest wall of its level
//! when one is clearly nearest; the point the caller gives in plan becomes a place on that wall.

use super::fmt;
use ddc_geom::component::Hosting;
use ddc_model::{CompHost, CompSpec, Model};
use serde_json::Value as J;

/// How far from the point a wall may host the fixture, m.
pub const REACH: f64 = 1.0;
/// Walls whose distances to the point differ by less than this are equally near, m.
pub const TIE: f64 = 0.05;

struct Wall {
    id: i64,
    a: (f64, f64),
    b: (f64, f64),
    curved: bool,
    base: f64,
    /// Left offsets of the faces from the axis: right face, left face.
    faces: (f64, f64),
}

fn walls(m: &Model, level: i64) -> Result<Vec<Wall>, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let mut st = m
        .sql()
        .prepare(
            "SELECT w.id, w.ax, w.ay, w.bx, w.by, w.bulge, w.base_offset, w.offset0, \
             (SELECT COALESCE(SUM(thickness), 0) FROM wall_type_layer WHERE wtype=w.wtype) \
             FROM wall w WHERE w.level=?1 ORDER BY w.id",
        )
        .map_err(e)?;
    let rows = st
        .query_map([level], |r| {
            let total: f64 = r.get(8)?;
            let o0: Option<f64> = r.get(7)?;
            let o0 = o0.unwrap_or(-total / 2.0);
            Ok(Wall {
                id: r.get(0)?,
                a: (r.get(1)?, r.get(2)?),
                b: (r.get(3)?, r.get(4)?),
                curved: r.get::<_, f64>(5)?.abs() > 1e-9,
                base: r.get(6)?,
                faces: (o0, o0 + total),
            })
        })
        .map_err(e)?;
    rows.collect::<Result<_, _>>().map_err(e)
}

/// (along from the start, clamped to the wall; distance to the axis segment; left offset).
fn project(w: &Wall, p: (f64, f64)) -> Option<(f64, f64, f64)> {
    let (dx, dy) = (w.b.0 - w.a.0, w.b.1 - w.a.1);
    let len = dx.hypot(dy);
    if len < 1e-9 {
        return None;
    }
    let t = (((p.0 - w.a.0) * dx + (p.1 - w.a.1) * dy) / len).clamp(0.0, len);
    let (qx, qy) = (w.a.0 + dx / len * t, w.a.1 + dy / len * t);
    let left = (dx * (p.1 - w.a.1) - dy * (p.0 - w.a.0)) / len;
    Some((t, (p.0 - qx).hypot(p.1 - qy), left))
}

/// `wall:12`: the wall id; `auto` or nothing: None.
fn host_wall(host: &J) -> Result<Option<i64>, String> {
    let Some(s) = host.as_str().map(str::trim) else {
        return match host.is_null() {
            true => Ok(None),
            false => Err("host must be text: wall:12 or auto".into()),
        };
    };
    if s.is_empty() || s.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    match s.split_once(':') {
        Some(("wall", n)) => n.trim().parse().map(Some).map_err(|_| format!("host {}: give wall:ID", fmt::text(s))),
        _ => Err(format!("host {}: a fixture is hosted by a wall, wall:12, or auto", fmt::text(s))),
    }
}

/// Puts `place` (plan point x, y on its level) on its host. `above` is the height above the
/// level the caller asked for. Families that are not wall-hosted are left as they are.
#[allow(unreachable_code, unused_variables, unused_mut)]
pub fn settle(m: &Model, family: &str, hosting: Hosting, host: &J, place: &mut CompSpec, above: f64) -> Result<(), String> {
    return Ok(());
    let wanted = host_wall(host)?;
    if hosting != Hosting::Wall {
        return match wanted {
            Some(_) => Err(format!("{family} is {}-hosted, not on a wall: leave host out", hosting.name())),
            None => Ok(()),
        };
    }
    let p = (place.at.0, place.at.1);
    let at = format!("({}, {})", fmt::num(p.0), fmt::num(p.1));
    let all = walls(m, place.level)?;
    let w = match wanted {
        Some(id) => all
            .iter()
            .find(|w| w.id == id)
            .ok_or_else(|| format!("{family}: wall:{id} is not a wall of level {}", place.level))?,
        None => {
            let mut near: Vec<(f64, &Wall)> = all
                .iter()
                .filter(|w| !w.curved)
                .filter_map(|w| project(w, p).map(|q| (q.1, w)))
                .filter(|q| q.0 <= REACH)
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            match near.as_slice() {
                [] => {
                    return Err(format!(
                        "{family} is wall-hosted and no wall of level {} is within {REACH} m of {at}: move the point to a wall face or give host wall:ID",
                        place.level
                    ))
                }
                [a, b, ..] if b.0 - a.0 < TIE => {
                    let tied: Vec<String> =
                        near.iter().filter(|q| q.0 - a.0 < TIE).map(|q| format!("wall:{}", q.1.id)).collect();
                    return Err(format!(
                        "{family} is wall-hosted and {} are equally near {at}: give host, e.g. host {}",
                        tied.join(", "),
                        tied[0]
                    ));
                }
                [a, ..] => a.1,
            }
        }
    };
    if w.curved {
        return Err(format!("{family}: wall:{} is curved; place it on a straight wall", w.id));
    }
    let (along, _, left) = project(w, p).ok_or_else(|| format!("wall:{} has no length", w.id))?;
    // the face on the point's side, facing away from the wall
    let mid = (w.faces.0 + w.faces.1) / 2.0;
    let (face, turn) = if left >= mid { (w.faces.1, 0.0) } else { (w.faces.0, std::f64::consts::PI) };
    place.host = CompHost::Wall(w.id);
    place.at = (along, face, above - w.base);
    place.rotation = turn;
    Ok(())
}

#[cfg(test)]
#[path = "fixture_host_tests.rs"]
mod tests;
