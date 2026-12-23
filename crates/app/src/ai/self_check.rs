// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pictures of the visual self-check (`ddc_ai::self_check`): after a turn that changed the model, a
//! 3D overview and the plan of each changed level; after `define_family`, one contact image of
//! every type at coarse, medium and fine detail. Small on purpose: they go to the model with the
//! request. The building's pictures share one private copy of the draft; a model over
//! `MODEL_MAX_MIB` is not drawn and the step says so. The status bar shows the step with Cancel.

use super::render_off;
use super::render_req::{Render3d, Target};
use super::session::{encode_png, Core};
use crate::jobs::Progress;
use ddc_ai::self_check::FAMILY_TOOL;
use ddc_ai::{CancelToken, CheckView, CheckViews, ImageData};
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
const LODS: [(Lod, &str); 3] = [
    (Lod::Coarse, "coarse"),
    (Lod::Medium, "medium"),
    (Lod::Fine, "fine"),
];
const CELL_BG: [u8; 3] = [238, 238, 234];
const CELL_FAILED: [u8; 3] = [250, 212, 212];
const GRID: [u8; 3] = [160, 160, 160];
const BODY: [u8; 3] = [176, 160, 140];

/// A model file bigger than this is not copied and rendered for the check.
const MODEL_MAX_MIB: u64 = ddc_ai::limits::SELF_CHECK_MODEL.n();
const TOO_BIG: &str = "model too big for the picture check: ";
const NO_VIEW: &str = "no picture of the building: ";
/// The person has not allowed pictures of the model.
pub const NO_CONSENT: &str = "pictures of the model are off";

/// The views of this turn's changes, or why there are none; nothing at all when cancelled.
pub fn views(c: &mut Core, changed: &[(String, J)], cancel: &CancelToken) -> CheckViews {
    views_within(c, changed, cancel, MODEL_MAX_MIB << 20)
}

fn views_within(
    c: &mut Core,
    changed: &[(String, J)],
    cancel: &CancelToken,
    max_bytes: u64,
) -> CheckViews {
    let ctl = super::tool_progress::begin(&c.tools_now, ddc_ai::self_check::TOOL);
    // Stop sets the turn's flag, Cancel on the card sets both: the copy and the kernel watch it
    let tok = ddc_geom::cancel::Token::from_flag(cancel.flag());
    let out = ddc_geom::cancel::scope(&tok, || collect(c, changed, &ctl, cancel, max_bytes));
    super::tool_progress::end(&c.tools_now);
    if ctl.is_cancelled() || cancel.is_cancelled() {
        return CheckViews::default();
    }
    out
}

/// Bytes of the model's file or memory; 0 when unknown.
fn model_bytes(m: &ddc_model::Model) -> u64 {
    let get = |q: &str| {
        m.sql()
            .query_row(q, [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as u64
    };
    get("PRAGMA page_count").saturating_mul(get("PRAGMA page_size"))
}

/// The reason line of a skipped check in the interface language; `None` for any other failure.
pub fn skip_text(cat: &ddc_ui::Catalog, err: &str) -> Option<String> {
    if let Some(rest) = err.strip_prefix(TOO_BIG) {
        let mut n = rest
            .split(|x: char| !x.is_ascii_digit())
            .filter(|x| !x.is_empty());
        let (size, max) = (n.next()?, n.next()?);
        return Some(cat.tf("ai.step.why.check_too_big", &[("n", size), ("max", max)]));
    }
    if err == NO_CONSENT {
        return Some(cat.t("ai.step.why.check_no_consent"));
    }
    err.starts_with(NO_VIEW)
        .then(|| cat.t("ai.step.why.check_no_view"))
}

fn collect(
    c: &mut Core,
    changed: &[(String, J)],
    ctl: &Progress,
    cancel: &CancelToken,
    max_bytes: u64,
) -> CheckViews {
    let _s = ddc_model::perf::span("ai.self_check");
    let families = family_defs(changed);
    let building = changed.iter().any(|(n, _)| n != FAMILY_TOOL);
    let size = if building {
        model_bytes(&c.ed.model)
    } else {
        0
    };
    let fits = size <= max_bytes;
    let levels = if building && fits {
        changed_levels(c)
    } else {
        vec![]
    };
    let shown = levels.len().min(PLANS_SHOWN);
    // the copy of the model counts as one step
    let steps = families.len() + if building && fits { 2 + shown } else { 0 };
    ctl.set_total(steps as u64);
    let stop = || cancel.is_cancelled() || ctl.is_cancelled();
    let mut out = CheckViews::default();
    for (name, def) in &families {
        if stop() {
            return CheckViews::default();
        }
        if let Some(f) = family_of(c, name, def) {
            let (rgba, w, h, caption) = contact(&f);
            if let Ok(png) = encode_png(&rgba, w, h) {
                out.views.push(CheckView {
                    caption,
                    image: image(png, w, h),
                });
            }
        }
        ctl.add(1);
    }
    if !building || stop() {
        return out;
    }
    if !fits {
        out.skipped = Some(format!(
            "{TOO_BIG}{} MB, limit {} MB",
            size.div_ceil(1 << 20),
            max_bytes >> 20
        ));
        return out;
    }
    let mut shots = match render_off::Shots::open(&c.ed, c.view.units) {
        Ok(s) => s,
        Err(e) => {
            out.skipped = Some(format!("{NO_VIEW}{e}"));
            return out;
        }
    };
    ctl.add(1);
    let mut failed = None;
    let before = out.views.len();
    let r = Render3d {
        target: Target::All,
        yaw: Some(35.0),
        pitch: Some(30.0),
        ortho: false,
        max_px: VIEW_PX,
    };
    match shots.view3d(&r) {
        Ok(v) => out.views.push(CheckView {
            caption: "3D overview of the whole model".into(),
            image: v.out.image,
        }),
        Err(e) => failed = Some(e),
    }
    ctl.add(1);
    for (i, (id, name)) in levels.iter().take(PLANS_SHOWN).enumerate() {
        if stop() {
            return CheckViews::default();
        }
        match shots.plan_fit(*id, VIEW_PX) {
            Ok(p) => {
                let more = levels.len() - shown;
                let tail = if i + 1 == shown && more > 0 {
                    format!(" ({more} more changed levels not shown)")
                } else {
                    String::new()
                };
                let caption = format!("plan of level {}{tail}", super::fmt::text(name));
                out.views.push(CheckView {
                    caption,
                    image: p.out.image,
                });
            }
            Err(e) => {
                failed.get_or_insert(e);
            }
        }
        ctl.add(1);
    }
    if out.views.len() == before {
        out.skipped = Some(format!("{NO_VIEW}{}", failed.unwrap_or_default()));
    }
    out
}

fn image(png: Vec<u8>, width: u32, height: u32) -> ImageData {
    ImageData {
        mime: "image/png",
        bytes: Arc::new(png),
        width,
        height,
    }
}

/// Families `define_family` made this turn, by name, with the definition it was given.
fn family_defs(changed: &[(String, J)]) -> Vec<(String, J)> {
    let mut seen = BTreeSet::new();
    changed
        .iter()
        .filter(|(n, _)| n == FAMILY_TOOL)
        .filter_map(|(_, a)| {
            Some((
                a["family"]["name"].as_str()?.to_string(),
                a["family"].clone(),
            ))
        })
        .filter(|(n, _)| seen.insert(n.clone()))
        .take(FAMILIES_SHOWN)
        .collect()
}

/// The family as the draft holds it, else as its definition reads.
fn family_of(c: &Core, name: &str, def: &J) -> Option<Family> {
    let m = &c.ed.model;
    let held = m
        .family_id(name)
        .ok()
        .flatten()
        .and_then(|id| m.family(id).ok());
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
        let Ok(mut st) = m
            .sql()
            .prepare(&format!("SELECT level FROM {table} WHERE id=?1"))
        else {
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
    levels
        .into_iter()
        .filter(|l| all || hit.contains(&l.0))
        .map(|l| (l.0, l.1))
        .collect()
}

/// One row per type (at most `TYPES_SHOWN`), one column per detail level; each cell is fitted on
/// its own, so the caption gives every type's size. RGBA, width, height and the caption.
pub fn contact(f: &Family) -> (Vec<u8>, u32, u32, String) {
    let default = [FamilyType {
        name: "default values".into(),
        values: vec![],
    }];
    let types: &[FamilyType] = if f.types.is_empty() {
        &default
    } else {
        &f.types
    };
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
            let built = resolved
                .as_ref()
                .map_err(|e| e.to_string())
                .and_then(|r| f.build(r, *lod).map_err(|e| e.to_string()));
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
                    faults.push(format!(
                        "{} at {word} detail: {}",
                        t.name,
                        e.chars().take(120).collect::<String>()
                    ));
                    None
                }
            };
            paint_cell(
                &mut img,
                w,
                (col * n, row * n),
                n,
                cell.as_deref(),
                built.is_err(),
            );
        }
        let size = size.map_or("not built".to_string(), |[x, y, z]| {
            format!("{x:.3} x {y:.3} x {z:.3} m")
        });
        sizes.push(format!("{} ({size})", super::fmt::text(&t.name)));
    }
    let more = types.len() - rows;
    let more = if more > 0 {
        format!("; {more} more types not shown")
    } else {
        String::new()
    };
    let faults = if faults.is_empty() {
        String::new()
    } else {
        format!(". Problems: {}", faults.join("; "))
    };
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
pub(super) fn paint_cell(
    img: &mut [u8],
    w: usize,
    (x0, y0): (usize, usize),
    n: usize,
    cell: Option<&[u8]>,
    failed: bool,
) {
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
        assert!(
            caption.contains("Short (1.000 x 0.500 x 1.000 m)") && caption.contains("Long (3.000"),
            "{caption}"
        );
        assert!(
            caption.contains("coarse, medium, fine") && !caption.contains("Problems"),
            "{caption}"
        );
        // every cell shows the body in its middle
        let n = CELL_PX as usize;
        for row in 0..2 {
            for col in 0..3 {
                let i = ((row * n + n / 2) * w as usize + col * n + n / 2) * 4;
                assert_ne!(
                    [rgba[i], rgba[i + 1], rgba[i + 2]],
                    CELL_BG,
                    "row {row} col {col}"
                );
            }
        }
    }

    #[test]
    fn a_family_without_types_shows_its_defaults_and_long_lists_are_counted() {
        let f = family("family Cube\nparam S length type 1m\nextrude B rect(0, 0, S, S) z(0, S)\n");
        let (_, w, h, caption) = contact(&f);
        assert_eq!((w, h), (3 * CELL_PX, CELL_PX));
        assert!(
            caption.contains("default values (1.000 x 1.000 x 1.000 m)"),
            "{caption}"
        );
        let mut src =
            "family Many\nparam S length type 1m\nextrude B rect(0, 0, S, S) z(0, S)\n".to_string();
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
        let shot = views(run.core_mut(), &changed, &CancelToken::new());
        assert_eq!(shot.skipped, None);
        let v = shot.views;
        assert_eq!(v.len(), 1, "only the family image: nothing else changed");
        assert_eq!(
            (v[0].image.width, v[0].image.height),
            (3 * CELL_PX, 2 * CELL_PX)
        );
        assert!(
            v[0].caption.contains("Narrow (0.800") && v[0].caption.contains("Wide (2.000"),
            "{}",
            v[0].caption
        );
        assert!(v[0].image.bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        // a stop before the pictures leaves none
        let stop = CancelToken::new();
        stop.cancel();
        assert_eq!(
            views(run.core_mut(), &changed, &stop),
            CheckViews::default()
        );
    }

    #[test]
    fn define_family_tells_the_model_an_edge_size_was_cut_to_fit() {
        use serde_json::json;
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "self_check");
        let def = |edges: serde_json::Value| {
            json!({"title": "Slab", "family": {"name": "AiEdgeSlab", "category": "generic", "host": "none",
                "forms": [{"name": "Top", "extrude": {"rect": ["0", "0", "600mm", "400mm"]}, "z": ["0", "30mm"], "edges": edges}]}})
        };
        let o = run.call(
            "define_family",
            &def(json!({"chamfer": ["20mm", "50mm"], "on": ["top"]})),
        );
        assert!(!o.is_error, "{}", o.text);
        assert!(
            o.text.contains("\"warnings\"") && o.text.contains("Top: end edge 20 mm cut to"),
            "{}",
            o.text
        );
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "self_check");
        let o = run.call(
            "define_family",
            &def(json!({"round": "5mm", "on": ["top"]})),
        );
        assert!(
            !o.is_error && !o.text.contains("\"warnings\""),
            "{}",
            o.text
        );
    }

    /// Five levels of wall grids, `k` by `k` rooms each.
    fn grid(k: usize) -> crate::editor::Editor {
        use ddc_model::WallSpec;
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let (first, wt) = (ed.level, ed.types[0].id);
        let mut levels = vec![first];
        for i in 1..5 {
            levels.push(
                ed.model
                    .add_level(&format!("Grid {i}"), 100.0 + 3.5 * i as f64)
                    .unwrap(),
            );
        }
        let mut walls = vec![];
        for level in levels {
            for i in 0..=k {
                for j in 0..k {
                    let (c, a, b) = (i as f64 * 6.0, j as f64 * 6.0, (j + 1) as f64 * 6.0);
                    for (a, b) in [((a, c), (b, c)), ((c, a), (c, b))] {
                        walls.push(WallSpec {
                            a,
                            b,
                            level,
                            base_offset: 0.0,
                            height: 3.5,
                            wall_type: wt,
                            offset0: None,
                        });
                    }
                }
            }
        }
        ed.model.add_walls(&walls).unwrap();
        ed.reload().unwrap();
        ed
    }

    fn building_change() -> Vec<(String, J)> {
        vec![("create_elements".to_string(), J::Null)]
    }

    /// Writes past the test harness, which keeps the output of a passing test to itself.
    fn say(line: &str) {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{line}");
    }

    #[test]
    fn a_building_check_makes_one_copy_or_says_why_not() {
        let mut run =
            crate::ai::session::pure_exec::PureRun::of_editor(&grid(3), "self_check_building");
        let c = run.core_mut();
        let (level, wt) = (c.ed.levels()[1].clone(), c.ed.types[0].id);
        let wall = ddc_model::WallSpec {
            a: (1.0, 1.0),
            b: (5.0, 1.0),
            level: level.0,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        };
        c.ed.model.add_walls(&[wall]).unwrap();
        assert_eq!(
            changed_levels(c),
            [(level.0, level.1.clone())],
            "only the level of the new wall"
        );
        let copies = render_off::copies_made();
        let shot = views(c, &building_change(), &CancelToken::new());
        let made = render_off::copies_made() - copies;
        if render_off::gpu().is_ok() {
            assert_eq!((shot.skipped.as_deref(), made), (None, 1));
            assert!(
                shot.views[0].caption.starts_with("3D overview"),
                "{:?}",
                shot.views[0].caption
            );
            assert_eq!(shot.views.len(), 2);
            assert!(
                shot.views[1].caption.contains(&level.1),
                "{:?}",
                shot.views[1].caption
            );
            assert!(shot
                .views
                .iter()
                .all(|v| v.image.width.max(v.image.height) <= VIEW_PX + 1));
        } else {
            ddc_render::test_env::gpu_skipped("the pictures of the self-check");
            assert!(shot.views.is_empty() && made == 0);
            let why = shot.skipped.expect("the step says why there is no picture");
            assert!(
                skip_text(&ddc_ui::Catalog::new(ddc_ui::Lang::En), &why).is_some(),
                "{why}"
            );
        }
        // over the size limit nothing is copied, and the person reads both numbers
        let shot = views_within(c, &building_change(), &CancelToken::new(), 0);
        let why = shot.skipped.expect("a big model is skipped with a reason");
        assert!(shot.views.is_empty() && render_off::copies_made() - copies == made);
        let mut step = crate::ai::ui::steps::Step::start(ddc_ai::self_check::TOOL, 0);
        assert!(why.starts_with(TOO_BIG), "{why}");
        step.finish(false, Some(&format!("{TOO_BIG}120 MB, limit 64 MB")), 1);
        for lang in ddc_ui::Lang::ALL.iter().copied() {
            let t = crate::ai::ui::steps::step_reason(&ddc_ui::Catalog::new(lang), &step);
            assert!(
                t.contains("120") && t.contains("64") && !t.contains('{') && !t.contains("ai.step"),
                "{lang:?}: {t}"
            );
        }
    }

    /// The figures behind `SELF_CHECK_MODEL`: the copy and each picture of big wall grids.
    #[test]
    fn the_check_of_a_big_model_is_measured() {
        let gpu = render_off::gpu().is_ok();
        for k in [10, 30] {
            let ed = grid(k);
            let mb = model_bytes(&ed.model) as f64 / (1 << 20) as f64;
            let walls = 5 * 2 * k * (k + 1);
            let units = crate::units::Units::default();
            let ms = |t: web_time::Instant| t.elapsed().as_millis();
            let t = web_time::Instant::now();
            let copy = render_off::copy_of(&ed, units).unwrap();
            let copied = ms(t);
            assert_eq!(copy.levels().len(), ed.levels().len());
            drop(copy);
            let mut line =
                format!("self-check cost: {walls} walls, {mb:.1} MiB, copy+open {copied} ms");
            if gpu {
                let t = web_time::Instant::now();
                let mut s = render_off::Shots::open(&ed, units).unwrap();
                line += &format!(", shared open {} ms", ms(t));
                let r = Render3d {
                    target: Target::All,
                    yaw: Some(35.0),
                    pitch: Some(30.0),
                    ortho: false,
                    max_px: VIEW_PX,
                };
                let t = web_time::Instant::now();
                s.view3d(&r).unwrap();
                line += &format!(", 3D {} ms", ms(t));
                for l in ed
                    .levels()
                    .into_iter()
                    .filter(|l| l.0 == ed.level || l.1.starts_with("Grid"))
                    .take(PLANS_SHOWN)
                {
                    let t = web_time::Instant::now();
                    s.plan_fit(l.0, VIEW_PX).unwrap();
                    line += &format!(", plan {} ms", ms(t));
                }
            } else {
                line += ", no graphics adapter: pictures not measured";
            }
            say(&line);
        }
    }
}
