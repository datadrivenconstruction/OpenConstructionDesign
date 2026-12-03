// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Paste to selected levels" for every row of `FAMILIES`: the copy stands at the right height,
//! keeps its host inside the copied set and goes with one undo. What cannot have a copy on another
//! level says why and changes nothing.

use super::matrix::{ctx, op, Ctx, Probe};
use super::{Cap, Family, FAMILIES};
use crate::clip_tools::commit_n;
use crate::edit3d::scene3d::compose_with;
use ddc_model::{Clip, SkylightSpec};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

/// Height of the new floor above the fixture's level, m.
const UP: f64 = 7.0;

/// A family that never has a copy on another level.
const STAYS: [&str; 2] = ["grid", "ref_plane"];

type Items = Vec<(&'static str, i64)>;

/// Corners of one triangle, 1 mm steps, sorted.
type Tri = [[i64; 3]; 3];

fn one(c: &Ctx, sql: &str, id: i64) -> i64 {
    c.ed.model
        .sql()
        .query_row(sql, [id], |r| r.get(0))
        .unwrap_or_else(|e| panic!("{sql} {id}: {e}"))
}

/// The element with the host it lives in.
fn with_host(c: &Ctx, table: &'static str) -> Items {
    let id = c.id;
    let mut out = match table {
        "opening" => vec![("wall", one(c, "SELECT wall FROM opening WHERE id=?1", id))],
        "rebar_set" => vec![("beam", one(c, "SELECT host FROM rebar_set WHERE id=?1", id))],
        "analytical_adj" => vec![(
            "beam",
            one(c, "SELECT ref FROM analytical_adj WHERE id=?1", id),
        )],
        "zone" => vec![(
            "room",
            one(c, "SELECT room FROM zone_room WHERE zone=?1", id),
        )],
        _ => vec![],
    };
    out.push((table, id));
    out
}

/// A level `UP` above every level of the fixture, so a copied top finds its own level too.
fn floors_above(c: &mut Ctx) -> i64 {
    let all = level_rows(c);
    for (_, z) in &all {
        if !all.iter().any(|l| (l.1 - z - UP).abs() < 1e-6) {
            c.ed.model.add_level(&format!("up {z}"), z + UP).unwrap();
        }
    }
    c.ed.reload().unwrap();
    let z = c.ed.elevation + UP;
    let found = level_rows(c).into_iter().find(|l| (l.1 - z).abs() < 1e-6);
    found.expect("the level above").0
}

fn level_rows(c: &Ctx) -> Vec<(i64, f64)> {
    let mut st =
        c.ed.model
            .sql()
            .prepare("SELECT id, elevation FROM level")
            .unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn copied(c: &Ctx, items: &[(&str, i64)]) -> Arc<Clip> {
    Arc::new(c.ed.model.clip_copy_at(items, c.ed.level).unwrap())
}

fn tri_key(pos: &[[f32; 3]], t: [u32; 3]) -> Tri {
    let mut k: Tri = t.map(|i| pos[i as usize].map(|v| (f64::from(v) * 1000.0).round() as i64));
    k.sort_unstable();
    k
}

fn tris(c: &mut Ctx) -> HashMap<Tri, i64> {
    let (sc, _) = compose_with(&mut c.ed, &mut c.cache);
    let mut out = HashMap::new();
    let mut add = |pos: &[[f32; 3]], tri: &[[u32; 3]]| {
        for t in tri {
            *out.entry(tri_key(pos, *t)).or_insert(0) += 1;
        }
    };
    for m in &sc.meshes {
        add(&m.positions, &m.triangles);
    }
    for i in &sc.instanced {
        for p in i.inst.iter() {
            let at: Vec<[f32; 3]> = i
                .proto
                .positions
                .iter()
                .map(|q| p.m.transform_point3((*q).into()).into())
                .collect();
            add(&at, &i.proto.triangles);
        }
    }
    out
}

/// Lowest and highest point, m, of the triangles `a` has beyond `b`.
fn heights(a: &HashMap<Tri, i64>, b: &HashMap<Tri, i64>) -> Option<(f64, f64)> {
    let z = a
        .iter()
        .filter(|(k, n)| b.get(*k).copied().unwrap_or(0) < **n)
        .flat_map(|(k, _)| k.iter().map(|p| p[2] as f64 / 1000.0));
    z.fold(None, |acc, v| {
        let (lo, hi) = acc.unwrap_or((v, v));
        Some((f64::min(lo, v), f64::max(hi, v)))
    })
}

fn roof_heights(c: &Ctx, id: i64) -> (f64, f64) {
    let m = c.ed.model.roof_mesh(id).unwrap();
    m.positions
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), p| {
            (lo.min(p.z), hi.max(p.z))
        })
}

/// The 3D view shows the whole copied roof, nothing above it, and downpipes down to the ground.
fn roof_drawn(c: &mut Ctx, id: i64, before: &HashMap<Tri, i64>) -> Probe {
    let after = tris(c);
    let m = c.ed.model.roof_mesh(id).map_err(|e| e.to_string())?;
    let z0 = c.ed.elevation;
    let pos: Vec<[f32; 3]> = m
        .positions
        .iter()
        .map(|p| [p.x as f32, p.y as f32, (p.z - z0) as f32])
        .collect();
    let keys: Vec<Tri> = m.triangles.iter().map(|t| tri_key(&pos, *t)).collect();
    let missing = keys.iter().filter(|k| !after.contains_key(*k)).count();
    if missing > 0 {
        return Err(format!(
            "{missing} of {} faces of the copy are not drawn",
            keys.len()
        ));
    }
    let (lo, hi) = heights(&after, before).ok_or("the copy has no body")?;
    let top = roof_heights(c, id).1 - z0;
    if (hi - top).abs() > 2e-3 || !(0.0..0.3).contains(&lo) {
        return Err(format!("drawn z {lo}..{hi}, wanted the ground..{top}"));
    }
    Ok(())
}

/// What the copies must look like in the tables: their level and the host from the copied set.
fn rows_ok(c: &Ctx, f: &Family, new: i64, made: &[(String, i64)], level: i64) -> Probe {
    let made_id = |t: &str| made.iter().find(|x| x.0 == t).map(|x| x.1);
    let host = match f.table {
        "opening" => Some(("wall", "SELECT wall FROM opening WHERE id=?1")),
        "rebar_set" => Some(("beam", "SELECT host FROM rebar_set WHERE id=?1")),
        "analytical_adj" => Some(("beam", "SELECT ref FROM analytical_adj WHERE id=?1")),
        "zone" => Some(("room", "SELECT room FROM zone_room WHERE zone=?1")),
        _ => None,
    };
    if let Some((t, sql)) = host {
        let got = one(c, sql, new);
        if made_id(t) != Some(got) {
            return Err(format!("its {t} is {got}, the copies are {made:?}"));
        }
        let on = one(c, &format!("SELECT level FROM {t} WHERE id=?1"), got);
        if on != level {
            return Err(format!("its {t} is on level {on}, not {level}"));
        }
        return Ok(());
    }
    let col = match f.table {
        "anno" => "view_id",
        "toposolid" => return Ok(()),
        _ => "level",
    };
    let has: i64 =
        c.ed.model
            .sql()
            .query_row(
                "SELECT count(*) FROM pragma_table_info(?1) WHERE name=?2",
                [f.table, col],
                |r| r.get(0),
            )
            .unwrap();
    if has == 0 {
        return Err(format!(
            "no column {col}: name the level column of {}",
            f.table
        ));
    }
    let on = one(
        c,
        &format!("SELECT {col} FROM {} WHERE id=?1", f.table),
        new,
    );
    if on == level {
        Ok(())
    } else {
        Err(format!("on level {on}, not {level}"))
    }
}

fn check(f: &Family) -> Probe {
    let mut c = ctx(f.table);
    let target = floors_above(&mut c);
    let items = with_host(&c, f.table);
    let clip = copied(&c, &items);
    let hash = c.ed.model.content_hash().map_err(|e| e.to_string())?;
    let before = tris(&mut c);
    // a room alone on an empty floor has no walls around it, so no body to measure
    // a roof is measured by its own mesh: its downpipes run on to the ground from any level
    let measured = matches!(f.body3d, Cap::Yes(())) && !matches!(f.table, "room" | "zone" | "roof");
    let own = if measured {
        let gone = items.clone();
        op(&mut c.ed, move |m| m.delete_items("wall_cut", &gone))?;
        let without = tris(&mut c);
        c.ed.undo();
        Some(heights(&before, &without).ok_or("the element has no body")?)
    } else {
        None
    };
    let max = |c: &Ctx| {
        one(
            c,
            &format!("SELECT coalesce(max(id), ?1) FROM {}", f.table),
            0,
        )
    };
    let last = max(&c);
    let depth = c.ed.undo_depth();
    let Some((n, _)) = commit_n(&mut c.ed, clip, None, vec![target]) else {
        return Err(format!("refused: {:?}", c.ed.status));
    };
    if n != items.len() || c.ed.undo_depth() != depth + 1 {
        return Err(format!(
            "{n} of {} copies, status {:?}",
            items.len(),
            c.ed.status
        ));
    }
    let new = max(&c);
    if new <= last {
        return Err("no new row".into());
    }
    let made: Vec<(String, i64)> = items
        .iter()
        .map(|(t, _)| {
            let id = one(&c, &format!("SELECT coalesce(max(id), ?1) FROM {t}"), 0);
            (t.to_string(), id)
        })
        .collect();
    rows_ok(&c, f, new, &made, target)?;
    if f.table != "analytical_adj" && !f.sel(new).is_some_and(|s| c.ed.selection.contains(&s)) {
        return Err("the copy is not selected".into());
    }
    if let Some((lo, hi)) = own {
        let after = tris(&mut c);
        let (a, b) = heights(&after, &before).ok_or("the copy has no body")?;
        if (a - lo - UP).abs() > 2e-3 || (b - hi - UP).abs() > 2e-3 {
            return Err(format!("z {a}..{b}, wanted {}..{}", lo + UP, hi + UP));
        }
    }
    if f.table == "roof" {
        let of = |id| roof_heights(&c, id);
        let ((lo, hi), (a, b)) = (of(c.id), of(new));
        if (a - lo - UP).abs() > 1e-6 || (b - hi - UP).abs() > 1e-6 {
            return Err(format!("z {a}..{b}, wanted {}..{}", lo + UP, hi + UP));
        }
        roof_drawn(&mut c, new, &before)?;
    }
    c.ed.undo();
    if c.ed.model.content_hash().map_err(|e| e.to_string())? != hash {
        return Err("one undo did not restore the model".into());
    }
    if tris(&mut c) != before {
        return Err("one undo did not restore the 3D view".into());
    }
    Ok(())
}

#[test]
fn every_family_pastes_to_another_level_at_its_height() {
    let mut bad = vec![];
    for f in FAMILIES.iter().filter(|f| !STAYS.contains(&f.table)) {
        let r =
            catch_unwind(AssertUnwindSafe(|| check(f))).unwrap_or_else(|_| Err("panicked".into()));
        if let Err(why) = r {
            bad.push(format!("{}: {why}", f.table));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A paste of `items` is refused with the text `key` and changes nothing.
fn refused(c: &mut Ctx, items: &[(&str, i64)], level: i64, key: &str) {
    let clip = copied(c, items);
    let (head, depth) = (c.ed.model.change_head(), c.ed.undo_depth());
    assert_eq!(
        commit_n(&mut c.ed, clip, None, vec![level]),
        None,
        "{items:?}"
    );
    let want = crate::tr(key, &[]);
    let got = c.ed.status.clone().unwrap_or_default();
    assert!(got.contains(&want), "{items:?}: {got}");
    assert!(!got.contains("paste:"), "raw text: {got}");
    assert_eq!(
        (c.ed.model.change_head(), c.ed.undo_depth()),
        (head, depth),
        "{items:?}"
    );
}

#[test]
fn what_cannot_be_copied_alone_to_a_level_says_why() {
    for (table, key) in [
        ("grid", "clip.why.no_level"),
        ("ref_plane", "clip.why.no_level"),
        ("rebar_set", "clip.why.rebar"),
        ("analytical_adj", "clip.why.axis"),
        ("zone", "clip.why.rooms"),
        ("opening", "clip.why.opening"),
    ] {
        let mut c = ctx(table);
        let level = floors_above(&mut c);
        let items = vec![(table, c.id)];
        refused(&mut c, &items, level, key);
    }
    let mut c = ctx("wall");
    let items = vec![("wall", c.id)];
    let here = c.ed.level;
    refused(&mut c, &items, here, "clip.why.same_level");
}

#[test]
fn a_grid_among_walls_is_left_out_and_the_status_says_so() {
    let mut c = ctx("grid");
    let level = floors_above(&mut c);
    let items = vec![("grid", c.id), ("wall", c.free_wall)];
    let clip = copied(&c, &items);
    assert_eq!(commit_n(&mut c.ed, clip, None, vec![level]), Some((1, 1)));
    let status = c.ed.status.clone().unwrap_or_default();
    assert!(
        status.contains(&crate::tr("clip.why.no_level", &[])),
        "{status}"
    );
}

#[test]
fn a_skylight_goes_to_another_level_with_its_roof_only() {
    let mut c = ctx("roof");
    let sky =
        c.ed.model
            .add_skylight(&SkylightSpec {
                roof: c.id,
                center: (33.0, 1.5),
                width: 0.8,
                length: 0.8,
                curb: 0.15,
            })
            .unwrap();
    let level = floors_above(&mut c);
    refused(&mut c, &[("skylight", sky)], level, "clip.why.host");
    let items = vec![("roof", c.id), ("skylight", sky)];
    let clip = copied(&c, &items);
    assert_eq!(commit_n(&mut c.ed, clip, None, vec![level]), Some((2, 0)));
    let roof = one(&c, "SELECT max(id) FROM roof WHERE id>?1", 0);
    assert_ne!(roof, c.id);
    assert_eq!(
        one(&c, "SELECT count(*) FROM skylight WHERE roof=?1", roof),
        1
    );
}
