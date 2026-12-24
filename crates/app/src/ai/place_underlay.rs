// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `place_underlay`: an attached picture (png, jpg, or the scan of a PDF page) placed under the
//! plan of a level at a known scale, so the plan can be shown over it and compared. It is view
//! data like every underlay: the model is not changed.

use super::modify_cmds::add_op;
use super::modify_plan::ToolAct;
use super::plan::PlanOp;
use super::session::{Core, Done, FromWorker};
use super::view_tools::ViewCmd;
use ddc_ai::CallCx;
use ddc_io::drawing_model::{UImage, Underlay};
use ddc_io::attach::Kind;
use serde_json::{json, Value as J};
use std::sync::Arc;

/// A picture placed on a level, in metres.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub name: String,
    pub level: i64,
    pub underlay: Underlay,
}

/// The four corners (below left, below right, above right, above left) of a picture of `px`
/// pixels at `m_per_px`, turned by `rot_deg` about its pixel `anchor` (from the upper left),
/// with that pixel put at `at`.
pub fn corners(px: (u32, u32), m_per_px: f64, rot_deg: f64, anchor: (f64, f64), at: (f64, f64)) -> [(f64, f64); 4] {
    let (w, h) = (f64::from(px.0) * m_per_px, f64::from(px.1) * m_per_px);
    let pin = (anchor.0 * m_per_px, h - anchor.1 * m_per_px);
    let (s, c) = rot_deg.to_radians().sin_cos();
    let at_ = |p: (f64, f64)| {
        let (dx, dy) = (p.0 - pin.0, p.1 - pin.1);
        (at.0 + dx * c - dy * s, at.1 + dx * s + dy * c)
    };
    [at_((0.0, 0.0)), at_((w, 0.0)), at_((w, h)), at_((0.0, h))]
}

/// The underlay of one picture; `name` is shown in the underlay list.
pub fn raster_underlay(name: &str, bytes: Arc<Vec<u8>>, corners: [(f64, f64); 4]) -> Underlay {
    Underlay {
        images: vec![UImage { layer: "0".into(), corners, uv: [(0.0, 0.0), (1.0, 1.0)], path: name.to_string(), data: bytes }],
        ..Underlay::default()
    }
}

fn pair(a: &J, k: &str) -> Result<Option<(f64, f64)>, String> {
    match &a[k] {
        J::Null => Ok(None),
        v => {
            let r: Vec<f64> = v.as_array().map(|r| r.iter().filter_map(J::as_f64).collect()).unwrap_or_default();
            if r.len() == 2 && r.iter().all(|x| x.is_finite()) {
                Ok(Some((r[0], r[1])))
            } else {
                Err(format!("{k} must be [x, y]"))
            }
        }
    }
}

/// Metres per pixel from `width_m`, or from `calibrate` ([x1, y1, x2, y2] pixels) with `length_m`.
fn m_per_px(a: &J, px: (u32, u32)) -> Result<f64, String> {
    let num = |k: &str| a[k].as_f64().filter(|x| x.is_finite() && *x > 0.0);
    let m = match (num("width_m"), a["calibrate"].as_array(), num("length_m")) {
        (Some(w), None, _) => w / f64::from(px.0),
        (None, Some(c), Some(len)) => {
            let c: Vec<f64> = c.iter().filter_map(J::as_f64).collect();
            if c.len() != 4 {
                return Err("calibrate must be [x1, y1, x2, y2] in picture pixels".into());
            }
            let d = ((c[2] - c[0]).powi(2) + (c[3] - c[1]).powi(2)).sqrt();
            if d < 1.0 {
                return Err("calibrate: the two points are the same pixel".into());
            }
            len / d
        }
        (None, Some(_), None) => return Err("calibrate needs length_m, the real distance between its two points".into()),
        (Some(_), Some(_), _) => return Err("give width_m or calibrate with length_m, not both".into()),
        (None, None, _) => return Err("the scale is unknown: pass width_m (picture width in metres) or calibrate [x1,y1,x2,y2] with length_m".into()),
    };
    if m.is_finite() && m > 0.0 {
        Ok(m)
    } else {
        Err("the scale must be positive".into())
    }
}

/// The picture's bytes: a png or jpg attachment as it is, a PDF page as its scan.
pub(super) fn picture(f: &super::attach::AttachData, page: usize) -> Result<Arc<Vec<u8>>, String> {
    match f.kind {
        Kind::Image => f.bytes.clone().ok_or_else(|| "the picture is not kept".to_string()),
        Kind::Pdf => {
            let bytes = f.bytes.clone().ok_or("the PDF is not kept")?;
            super::plan_read::scan_picture_page(&bytes, page - 1)
                .map(Arc::new)
                .ok_or_else(|| format!("page {page} of {} has no scanned picture; a vector page is placed with the Import drawing form", f.name))
        }
        _ => Err("only a png, jpg or a scanned PDF page can be placed as a picture".into()),
    }
}

/// `p` as it goes beside the drawings `held` (name, level, drawing) without replacing one: under
/// its own name, or a numbered one when that is taken. None when the very picture already lies there.
pub(super) fn beside<'a>(held: impl Iterator<Item = (&'a str, i64, &'a Underlay)> + Clone, p: &Placed) -> Option<Placed> {
    let same = |u: &Underlay| {
        u.images.first().zip(p.underlay.images.first()).is_some_and(|(a, b)| {
            a.data == b.data && a.corners.iter().zip(&b.corners).all(|(x, y)| (x.0 - y.0).hypot(x.1 - y.1) < 1e-3)
        })
    };
    if held.clone().any(|h| h.1 == p.level && same(h.2)) {
        return None;
    }
    let taken = |n: &str| held.clone().any(|h| h.1 == p.level && h.0 == n);
    let name = std::iter::once(p.name.clone()).chain((2..).map(|k| format!("{} ({k})", p.name))).find(|n| !taken(n))?;
    Some(Placed { name, level: p.level, underlay: p.underlay.clone() })
}

pub fn place_underlay(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    lay(c, a, cx, None)
}

/// `draft` is the title of the draft the picture belongs to: it then comes with Apply.
pub(super) fn lay(c: &mut Core, a: &J, cx: &CallCx<'_>, draft: Option<&str>) -> Result<Done, String> {
    let f = super::attach::shared(c, super::attach::id_of(a)?)?;
    let page = a["page"].as_u64().unwrap_or(1).max(1) as usize;
    let bytes = picture(&f, page)?;
    let (w, h, _) = crate::mat_tex::decode_image(&bytes).ok_or("the picture does not decode (png or jpg)")?;
    let m = m_per_px(a, (w, h))?;
    let level = match &a["level"] {
        J::Null => c.ed.levels().first().map(|l| l.0).ok_or("the project has no levels")?,
        v => super::render_req::resolve_level(v, &c.ed.levels())?,
    };
    let rot = a["rotation"].as_f64().filter(|r| r.is_finite()).unwrap_or(0.0);
    let compare = a["compare"].as_bool().unwrap_or(false);
    let mut read = if compare { super::plan_compare::read_picture(c, &bytes, m) } else { Err(String::new()) };
    if let Ok(r) = &mut read {
        r.turn(rot);
    }
    let (anchor_px, mut at) = match &a["anchor"] {
        J::Null => ((0.0, f64::from(h)), (0.0, 0.0)),
        v => (
            pair(v, "px")?.ok_or("anchor needs px: [x, y] in picture pixels")?,
            pair(v, "at")?.ok_or("anchor needs at: [x, y] in metres")?,
        ),
    };
    // a comparison without an anchor finds where the picture's walls lie on ours
    let mut aligned = !a["anchor"].is_null();
    if compare && a["anchor"].is_null() {
        let walls = super::plan_compare::flat(&super::plan_compare::model_walls(c, level)?);
        if let Some(s) = read.as_ref().ok().and_then(|r| super::plan_compare::shift_between(&r.walls, &walls, 0.3)) {
            at = s;
            aligned = true;
        }
    }
    // where the picture's lower left corner lands, its anchor turned with it
    let (s, co) = rot.to_radians().sin_cos();
    let pin = (anchor_px.0 * m, (f64::from(h) - anchor_px.1) * m);
    let shift = (at.0 - (pin.0 * co - pin.1 * s), at.1 - (pin.0 * s + pin.1 * co));
    let name = if f.kind == Kind::Pdf { format!("{} p{page}", f.name) } else { f.name.clone() };
    let u = raster_underlay(&name, bytes, corners((w, h), m, rot, anchor_px, at));
    let mut placed = Placed { name: name.clone(), level, underlay: u };
    // a comparison and a draft never take another drawing's place; a plain placing renews its own
    let keeps = compare || draft.is_some();
    let mut there = false;
    if keeps {
        let (ds, _) = crate::drawing::Drawings::for_model(&c.ed.model, 1, Default::default());
        let stored = ds.list.iter().map(|d| (d.name.as_str(), d.level, &d.u));
        match beside(stored.chain(c.placed.iter().map(|p| (p.name.as_str(), p.level, &p.underlay))), &placed) {
            Some(p) => placed = p,
            None => there = true,
        }
    }
    let renamed = placed.name != name;
    let name = placed.name.clone();
    let placed = Arc::new(placed);
    match draft {
        _ if there => {}
        Some(title) => {
            let act = ToolAct::Picture(placed.clone());
            let item = json!({"title": format!("{title}: the picture under the plan")});
            add_op(c, &item, cx, PlanOp::Tool(act))?;
        }
        None => {
            c.placed.retain(|p| p.name != name || p.level != level);
            c.placed.push(placed.clone());
            let cmd = if keeps { ViewCmd::PlaceBeside(placed.clone()) } else { ViewCmd::PlaceUnderlay(placed.clone()) };
            c.send(FromWorker::View(cmd));
        }
    }
    let mut o = super::fmt::Out::new(c.max_chars);
    o.put("underlay", &json!(name));
    if draft.is_some() && !there {
        o.put("with_apply", &json!("the picture is a line of the draft: it is placed when the draft is applied, not before"));
    }
    if renamed {
        o.put("kept", &json!("an underlay of that name was already there and is kept; this one goes beside it under its own name"));
    }
    o.put("level", &json!(level));
    o.put("picture_px", &json!([w, h]));
    o.put("size_m", &json!([(f64::from(w) * m * 1000.0).round() / 1000.0, (f64::from(h) * m * 1000.0).round() / 1000.0]));
    if !compare {
        o.put("note", &json!("render_plan with underlay true shows the plan over it"));
        return Ok(o.finish().into());
    }
    // without a reading or an anchor, walls that met nowhere leave nothing to measure against
    let lost = !aligned && !a["plan"].is_object();
    let report = super::plan_compare::compare(c, level, &a["plan"], read.ok(), shift, a["tolerance"].as_f64())?;
    let unmatched = report.unmatched.or(lost.then_some("the walls of the picture were not met, so no differences are listed: give anchor"));
    match unmatched {
        Some(why) => {
            o.put("not_matched", &json!(why));
        }
        None => {
            o.put("difference_count", &json!(report.differences.len()));
            o.list("differences", &report.rows());
            if !report.not_compared.is_empty() {
                o.put("not_compared", &json!(report.not_compared));
            }
        }
    }
    o.put("px_per_m", &json!((1000.0 / m).round() / 1000.0));
    if !aligned {
        o.put("aligned", &json!("no: the walls of the picture were not met, so it may lie shifted; give anchor"));
    }
    // a picture goes only to a model that takes pictures, with the person's permission
    let mut images = vec![];
    if c.images && c.allow_snapshots.load(std::sync::atomic::Ordering::Relaxed) {
        let at: Vec<(f64, f64)> = report.differences.iter().map(|d| d.at).collect();
        let (tiles, places) = super::plan_overlay::tiles(c, &placed, m, &at)?;
        o.put("tiles", &J::from(places));
        o.put("look_before_done", &json!(super::plan_overlay::LOOK));
        images = tiles;
    } else {
        o.put("not_compared_by_eye", &json!(super::plan_overlay::NOT_BY_EYE));
    }
    Ok(Done { reply: o.finish(), images })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) {
        assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9, "{a:?} vs {b:?}");
    }

    #[test]
    fn a_picture_sits_with_its_lower_left_at_the_anchor_and_keeps_its_size() {
        let c = corners((200, 100), 0.05, 0.0, (0.0, 100.0), (3.0, 4.0));
        close(c[0], (3.0, 4.0));
        close(c[1], (13.0, 4.0));
        close(c[2], (13.0, 9.0));
        close(c[3], (3.0, 9.0));
    }

    #[test]
    fn a_pixel_anchor_lands_on_its_point_and_the_turn_is_about_it() {
        // pixel (100, 50) is the middle of a 200 x 100 picture
        let c = corners((200, 100), 0.1, 90.0, (100.0, 50.0), (0.0, 0.0));
        let mid = ((c[0].0 + c[2].0) / 2.0, (c[0].1 + c[2].1) / 2.0);
        close(mid, (0.0, 0.0));
        // the bottom edge (20 m long) now runs upward
        close((c[1].0 - c[0].0, c[1].1 - c[0].1), (0.0, 20.0));
    }

    #[test]
    fn the_scale_comes_from_the_width_or_from_a_known_distance() {
        assert!((m_per_px(&json!({"width_m": 129.0}), (1290, 800)).unwrap() - 0.1).abs() < 1e-12);
        // 600 px along x are a 19.25 m bay
        let m = m_per_px(&json!({"calibrate": [100, 50, 700, 50], "length_m": 19.25}), (1290, 800)).unwrap();
        assert!((m - 19.25 / 600.0).abs() < 1e-12);
        for bad in [json!({}), json!({"calibrate": [0, 0, 1, 1]}), json!({"calibrate": [5, 5, 5, 5], "length_m": 3}), json!({"width_m": -1}), json!({"width_m": 3, "calibrate": [0, 0, 9, 9], "length_m": 2})] {
            assert!(m_per_px(&bad, (10, 10)).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_underlay_holds_one_picture_inside_its_bounds() {
        let u = raster_underlay("scan.png", Arc::new(vec![1]), corners((10, 10), 1.0, 0.0, (0.0, 10.0), (0.0, 0.0)));
        assert_eq!(u.images.len(), 1);
        let (lo, hi) = u.bbox().expect("the picture has bounds");
        assert_eq!((lo, hi), ((0.0, 0.0), (10.0, 10.0)));
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut to = e.write_header().unwrap();
        to.write_image_data(&vec![90; (w * h * 4) as usize]).unwrap();
        to.finish().unwrap();
        out
    }

    fn run_with_scan() -> super::super::session::pure_exec::PureRun {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = super::super::session::pure_exec::PureRun::of_editor(&ed, "place_underlay");
        let d = super::super::attach::from_bytes("scan.png", png(200, 100), 1).unwrap();
        run.core_mut().attachments = vec![Arc::new(d)];
        run
    }

    #[test]
    fn the_tool_places_an_attached_png_at_the_given_width_and_tells_the_view() {
        let mut run = run_with_scan();
        let o = run.call("place_underlay", &json!({"id": 1, "width_m": 20.0}));
        assert!(!o.is_error, "{}", o.text);
        let placed = run.core_mut().placed.clone();
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].name, "scan.png");
        assert_eq!(placed[0].underlay.bbox(), Some(((0.0, 0.0), (20.0, 10.0))));
        let sent = run.sent();
        assert!(sent.iter().any(|m| matches!(m, super::super::session::FromWorker::View(ViewCmd::PlaceUnderlay(_)))));
        // the same picture on the same level replaces the older placing
        let o = run.call("place_underlay", &json!({"id": 1, "width_m": 40.0}));
        assert!(!o.is_error, "{}", o.text);
        let placed = run.core_mut().placed.clone();
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].underlay.bbox(), Some(((0.0, 0.0), (40.0, 20.0))));
    }

    #[test]
    fn the_tool_refuses_without_a_scale_or_a_shared_attachment() {
        let mut run = run_with_scan();
        let o = run.call("place_underlay", &json!({"id": 1}));
        assert!(o.is_error && o.text.contains("scale"), "{}", o.text);
        let o = run.call("place_underlay", &json!({"id": 9, "width_m": 5.0}));
        assert!(o.is_error && o.text.contains("attachments_list"), "{}", o.text);
        assert!(run.core_mut().placed.is_empty());
    }

    #[test]
    fn the_view_shows_the_picture_on_its_level_once() {
        let mut app = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
        let level = app.ed.level;
        let u = raster_underlay("scan.png", Arc::new(png(20, 10)), corners((20, 10), 1.0, 0.0, (0.0, 10.0), (5.0, 5.0)));
        let cmd = ViewCmd::PlaceUnderlay(Arc::new(Placed { name: "scan.png".into(), level, underlay: u }));
        assert!(super::super::view_state::apply(&mut app, &cmd).is_empty());
        assert!(super::super::view_state::apply(&mut app, &cmd).is_empty());
        let list = &app.plan.drawings.list;
        assert_eq!(list.len(), 1, "a second placing replaces the first");
        assert_eq!((list[0].level, list[0].name.as_str()), (level, "scan.png"));
        let (lo, hi) = list[0].bbox().expect("the picture has bounds");
        assert_eq!(((lo.x, lo.y), (hi.x, hi.y)), ((5.0, 5.0), (25.0, 15.0)));
    }

    #[test]
    fn the_placed_picture_is_saved_in_the_project_and_follows_undo_and_redo() {
        let mut app = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
        let level = app.ed.level;
        let file = Arc::new(png(20, 10));
        let u = raster_underlay("scan.png", file.clone(), corners((20, 10), 1.0, 0.0, (0.0, 10.0), (0.0, 0.0)));
        let cmd = ViewCmd::PlaceUnderlay(Arc::new(Placed { name: "scan.png".into(), level, underlay: u }));
        super::super::view_state::apply(&mut app, &cmd);
        app.plan.drawings.sync_undo(&mut app.ed);
        assert_eq!(app.plan.drawings.list.len(), 1);
        // one undo step takes it away and redo brings it back
        app.ed.undo();
        app.plan.drawings.sync_undo(&mut app.ed);
        assert!(app.plan.drawings.list.is_empty(), "undo removes the picture");
        app.ed.redo();
        app.plan.drawings.sync_undo(&mut app.ed);
        assert_eq!(app.plan.drawings.list.len(), 1, "redo places it again");
        // the next save writes it into the project, pixels included
        app.plan.drawings.persist(&mut app.ed.model).unwrap();
        let (back, notes) = crate::drawing::Drawings::for_model(&app.ed.model, 1, Default::default());
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(back.list.len(), 1);
        assert_eq!(back.list[0].u.images[0].data, file);
        assert_eq!(back.list[0].level, level);
    }
}
