// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pictures of the visual self-check (`ddc_ai::self_check`): after a turn that changed the model, a
//! 3D overview and the plan of each changed level; after `define_family`, one contact image of
//! every type at coarse, medium and fine detail. Small on purpose: they go to the model with the
//! request. Rendered offscreen on the scratch copy; the status bar shows the step with Cancel.

use super::render_off;
use super::render_req::{Render3d, Target};
use super::session::{encode_png, Core};
use crate::jobs::Progress;
use ddc_ai::{CancelToken, CheckView, ImageData};
use ddc_geom::component::{define, thumb, Family, FamilyType, Lod};
use serde_json::Value as J;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Longest side of a building view, pixels.
const VIEW_PX: u32 = 512;
/// One cell of the family contact image, pixels.
pub const CELL_PX: u32 = 128;
/// Plans per round; further changed levels are only counted.
const PLANS_SHOWN: usize = 4;
const FAMILIES_SHOWN: usize = 2;
/// Types per family image; further types are only counted.
pub const TYPES_SHOWN: usize = 8;
/// Changed rows read to find their levels.
const ROWS_READ: usize = 5000;
const LODS: [(Lod, &str); 3] = [(Lod::Coarse, "coarse"), (Lod::Medium, "medium"), (Lod::Fine, "fine")];
const CELL_BG: [u8; 3] = [238, 238, 234];
const CELL_FAILED: [u8; 3] = [250, 212, 212];
const GRID: [u8; 3] = [160, 160, 160];
const BODY: [u8; 3] = [176, 160, 140];

/// The views of this turn's changes; empty when cancelled or nothing could be drawn.
pub fn views(c: &mut Core, changed: &[(String, J)], cancel: &CancelToken) -> Vec<CheckView> {
    let ctl = super::tool_progress::begin(&c.tools_now, ddc_ai::self_check::TOOL);
    let tok = ctl.token();
    let out = ddc_geom::cancel::scope(&tok, || collect(c, changed, &ctl, cancel));
    super::tool_progress::end(&c.tools_now);
    if tok.is_cancelled() || cancel.is_cancelled() {
        return vec![];
    }
    out
}

fn collect(c: &mut Core, changed: &[(String, J)], ctl: &Progress, cancel: &CancelToken) -> Vec<CheckView> {
    let _s = ddc_model::perf::span("ai.self_check");
    let families = family_defs(changed);
    let building = changed.iter().any(|(n, _)| n != "define_family");
    let levels = if building { changed_levels(c) } else { vec![] };
    let shown = levels.len().min(PLANS_SHOWN);
    ctl.set_total((families.len() + usize::from(building) + shown) as u64);
    let stop = || cancel.is_cancelled() || ctl.is_cancelled();
    let mut out = vec![];
    for (name, def) in &families {
        if stop() {
            return vec![];
        }
        if let Some(f) = family_of(c, name, def) {
            let (rgba, w, h, caption) = contact(&f);
            if let Ok(png) = encode_png(&rgba, w, h) {
                out.push(CheckView { caption, image: image(png, w, h) });
            }
        }
        ctl.add(1);
    }
    if !building {
        return out;
    }
    if stop() {
        return vec![];
    }
    let units = c.view.units;
    let r = Render3d { target: Target::All, yaw: Some(35.0), pitch: Some(30.0), ortho: false, max_px: VIEW_PX };
    if let Ok(v) = render_off::view3d(&c.ed, units, &r) {
        out.push(CheckView { caption: "3D overview of the whole model".into(), image: v.out.image });
    }
    ctl.add(1);
    for (i, (id, name)) in levels.iter().take(PLANS_SHOWN).enumerate() {
        if stop() {
            return vec![];
        }
        if let Ok(p) = render_off::plan_fit(&c.ed, units, *id, VIEW_PX) {
            let more = levels.len() - shown;
            let tail = if i + 1 == shown && more > 0 { format!(" ({more} more changed levels not shown)") } else { String::new() };
            out.push(CheckView { caption: format!("plan of level {}{tail}", super::fmt::text(name)), image: p.out.image });
        }
        ctl.add(1);
    }
    out
}

fn image(png: Vec<u8>, width: u32, height: u32) -> ImageData {
    ImageData { mime: "image/png", bytes: Arc::new(png), width, height }
}

/// Families `define_family` made this turn, by name, with the definition it was given.
fn family_defs(changed: &[(String, J)]) -> Vec<(String, J)> {
    let mut seen = BTreeSet::new();
    changed
        .iter()
        .filter(|(n, _)| n == "define_family")
        .filter_map(|(_, a)| Some((a["family"]["name"].as_str()?.to_string(), a["family"].clone())))
        .filter(|(n, _)| seen.insert(n.clone()))
        .take(FAMILIES_SHOWN)
        .collect()
}

/// The family as the draft holds it, else as its definition reads.
fn family_of(c: &Core, name: &str, def: &J) -> Option<Family> {
    let m = &c.ed.model;
    let held = m.family_id(name).ok().flatten().and_then(|id| m.family(id).ok());
    held.or_else(|| {
        let d = ddc_model::family_def_from_json(&def.to_string()).ok()?;
        define::define(&d).ok().map(|a| a.family)
    })
}

/// Levels of the rows this turn's draft changed, in the order of the level list.
fn changed_levels(c: &Core) -> Vec<(i64, String)> {
    let levels = c.ed.levels();
    let ch = c.draft_changes();
    let m = &c.ed.model;
    let mut hit = BTreeSet::new();
    let mut read = 0;
    for (table, ids) in &ch.rows {
        if table == "level" {
            hit.extend(ids.iter().copied());
            continue;
        }
        // table names come from the change log; only plain names reach the SQL text
        if !table.chars().all(|x| x.is_ascii_alphanumeric() || x == '_') {
            continue;
        }
        let Ok(mut st) = m.sql().prepare(&format!("SELECT level FROM {table} WHERE id=?1")) else {
            continue;
        };
        for id in ids {
            if read >= ROWS_READ {
                break;
            }
            read += 1;
            if let Ok(l) = st.query_row([*id], |r| r.get::<_, i64>(0)) {
                hit.insert(l);
            }
        }
    }
    let all = ch.all || ch.rows.keys().any(|t| ch.whole(t));
    levels.into_iter().filter(|l| all || hit.contains(&l.0)).map(|l| (l.0, l.1)).collect()
}

/// One row per type (at most `TYPES_SHOWN`), one column per detail level; each cell is fitted on
/// its own, so the caption gives every type's size. RGBA, width, height and the caption.
pub fn contact(f: &Family) -> (Vec<u8>, u32, u32, String) {
    let default = [FamilyType { name: "default values".into(), values: vec![] }];
    let types: &[FamilyType] = if f.types.is_empty() { &default } else { &f.types };
    let rows = types.len().min(TYPES_SHOWN);
    let n = CELL_PX as usize;
    let (w, h) = (n * LODS.len(), n * rows);
    let mut img = vec![0u8; w * h * 4];
    let mut sizes = vec![];
    let mut faults = vec![];
    for (row, t) in types.iter().take(rows).enumerate() {
        let resolved = f.resolve(&t.values, &[]);
        let mut size = None;
        for (col, (lod, word)) in LODS.iter().enumerate() {
            let built = resolved.as_ref().map_err(|e| e.to_string()).and_then(|r| f.build(r, *lod).map_err(|e| e.to_string()));
            let cell = match &built {
                Ok(b) if b.mesh.triangles.is_empty() => {
                    faults.push(format!("{} at {word} detail: nothing is drawn", t.name));
                    None
                }
                Ok(b) => {
                    if *lod == Lod::Medium || size.is_none() {
                        size = extent(&b.mesh.positions);
                    }
                    Some(thumb::render(&b.mesh, CELL_PX, BODY))
                }
                Err(e) => {
                    faults.push(format!("{} at {word} detail: {}", t.name, e.chars().take(120).collect::<String>()));
                    None
                }
            };
            paint_cell(&mut img, w, (col * n, row * n), n, cell.as_deref(), built.is_err());
        }
        let size = size.map_or("not built".to_string(), |[x, y, z]| format!("{x:.3} x {y:.3} x {z:.3} m"));
        sizes.push(format!("{} ({size})", super::fmt::text(&t.name)));
    }
    let more = types.len() - rows;
    let more = if more > 0 { format!("; {more} more types not shown") } else { String::new() };
    let faults = if faults.is_empty() { String::new() } else { format!(". Problems: {}", faults.join("; ")) };
    let caption = format!(
        "family {}: one row per type, top to bottom: {}{more}; columns left to right: coarse, medium, \
         fine detail; every cell is fitted on its own, so compare shapes there and sizes here (x by y by z)\
         {faults}",
        super::fmt::text(&f.name),
        sizes.join(", ")
    );
    (img, w as u32, h as u32, caption)
}

/// Width, depth and height of the points; `None` without points.
fn extent(p: &[ddc_geom::math::V3]) -> Option<[f64; 3]> {
    let first = p.first()?;
    let (mut lo, mut hi) = (*first, *first);
    for q in p {
        lo = ddc_geom::math::v3(lo.x.min(q.x), lo.y.min(q.y), lo.z.min(q.z));
        hi = ddc_geom::math::v3(hi.x.max(q.x), hi.y.max(q.y), hi.z.max(q.z));
    }
    Some([hi.x - lo.x, hi.y - lo.y, hi.z - lo.z])
}

/// A cell: the thumbnail over the background (or the failure colour), framed by a grid line.
fn paint_cell(img: &mut [u8], w: usize, (x0, y0): (usize, usize), n: usize, cell: Option<&[u8]>, failed: bool) {
    let bg = if failed { CELL_FAILED } else { CELL_BG };
    for y in 0..n {
        for x in 0..n {
            let edge = x == 0 || y == 0 || x + 1 == n || y + 1 == n;
            let px = match cell {
                _ if edge => GRID,
                Some(c) if c.len() >= n * n * 4 && c[(y * n + x) * 4 + 3] > 0 => {
                    let i = (y * n + x) * 4;
                    [c[i], c[i + 1], c[i + 2]]
                }
                _ => bg,
            };
            let o = ((y0 + y) * w + x0 + x) * 4;
            img[o..o + 4].copy_from_slice(&[px[0], px[1], px[2], 255]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family(src: &str) -> Family {
        Family::parse(src).unwrap()
    }

    #[test]
    fn a_family_image_has_a_row_per_type_and_a_column_per_detail_level() {
        let f = family(
            "family Box\nparam L length type 2m\nextrude B rect(0, 0, L, 0.5m) z(0, 1m)\n\
             type \"Short\" L=1m\ntype \"Long\" L=3m\n",
        );
        assert_eq!(f.types.len(), 2, "{:?}", f.types);
        let (rgba, w, h, caption) = contact(&f);
        assert_eq!((w, h), (3 * CELL_PX, 2 * CELL_PX));
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        assert!(caption.contains("Short (1.000 x 0.500 x 1.000 m)") && caption.contains("Long (3.000"), "{caption}");
        assert!(caption.contains("coarse, medium, fine") && !caption.contains("Problems"), "{caption}");
        // every cell shows the body in its middle
        let n = CELL_PX as usize;
        for row in 0..2 {
            for col in 0..3 {
                let i = ((row * n + n / 2) * w as usize + col * n + n / 2) * 4;
                assert_ne!([rgba[i], rgba[i + 1], rgba[i + 2]], CELL_BG, "row {row} col {col}");
            }
        }
    }

    #[test]
    fn a_family_without_types_shows_its_defaults_and_long_lists_are_counted() {
        let f = family("family Cube\nparam S length type 1m\nextrude B rect(0, 0, S, S) z(0, S)\n");
        let (_, w, h, caption) = contact(&f);
        assert_eq!((w, h), (3 * CELL_PX, CELL_PX));
        assert!(caption.contains("default values (1.000 x 1.000 x 1.000 m)"), "{caption}");
        let mut src = "family Many\nparam S length type 1m\nextrude B rect(0, 0, S, S) z(0, S)\n".to_string();
        for i in 0..TYPES_SHOWN + 3 {
            src += &format!("type \"T{i}\" S={}m\n", i + 1);
        }
        let (_, _, h, caption) = contact(&family(&src));
        assert_eq!(h, TYPES_SHOWN as u32 * CELL_PX, "bounded height");
        assert!(caption.contains("3 more types not shown"), "{caption}");
    }

    #[test]
    fn define_family_in_a_turn_gives_one_contact_image_without_a_gpu() {
        use serde_json::json;
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "self_check");
        let def = json!({"name": "AiSelfCheck", "category": "generic", "host": "none",
            "params": [{"name": "Width", "type": "length", "scope": "type", "unit": "mm",
                        "default": 1200, "min": 400, "max": 3000}],
            "forms": [{"name": "Top", "extrude": {"rect": ["0", "0", "Width", "400mm"]}, "z": ["400mm", "450mm"]}],
            "types": [{"name": "Narrow", "values": {"Width": 800}}, {"name": "Wide", "values": {"Width": 2000}}],
            "tests": [{"Width": 800}]});
        let args = json!({"title": "Bench", "family": def});
        let o = run.call("define_family", &args);
        assert!(!o.is_error, "{}", o.text);
        let changed = vec![("define_family".to_string(), args)];
        let v = views(run.core_mut(), &changed, &CancelToken::new());
        assert_eq!(v.len(), 1, "only the family image: nothing else changed");
        assert_eq!((v[0].image.width, v[0].image.height), (3 * CELL_PX, 2 * CELL_PX));
        assert!(v[0].caption.contains("Narrow (0.800") && v[0].caption.contains("Wide (2.000"), "{}", v[0].caption);
        assert!(v[0].image.bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        // a stop before the pictures leaves none
        let stop = CancelToken::new();
        stop.cancel();
        assert!(views(run.core_mut(), &changed, &stop).is_empty());
    }
}
