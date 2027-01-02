// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! View settings the person makes by hand, as plan items: a category shown or hidden in one
//! view (`set_view_category_visible`, the visibility window) and a view's crop region
//! (`set_view_crop`, view properties and the crop frame on the plan), and the saved 3D views
//! (`save_view3d`, the 3D view's Save, Overwrite and Delete).

use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::{ViewKey, GFX_CATEGORIES};
use serde_json::Value as J;

use super::modify_cmds::{add_op, bad, finite};
use super::modify_plan::{levels, with_far, ToolAct};
use super::plan::PlanOp;
use super::session::{Core, Done};

fn not_found(why: String) -> String {
    CmdError::wire(ErrorCode::NotFound, why)
}

/// `3d`, a level name or `level:ID` (its plan), a section or elevation name or `view:ID`.
pub(super) fn view_arg(c: &Core, a: &J) -> Result<ViewKey, String> {
    let s = a["view"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| bad("view", "needs a view name"))?;
    if s.eq_ignore_ascii_case("3d") {
        return Ok(ViewKey::ThreeD);
    }
    let m = &c.ed.model;
    let lv = levels(m).map_err(|e| e.to_string())?;
    let defs = m.view_defs().map_err(|e| e.to_string())?;
    let id = |p: &str| s.strip_prefix(p).and_then(|n| n.trim().parse::<i64>().ok());
    if let Some(l) = id("level:").filter(|i| lv.iter().any(|l| l.0 == *i)) {
        return Ok(ViewKey::Plan(l));
    }
    if let Some(v) = id("view:").filter(|i| defs.iter().any(|d| d.0 == *i)) {
        return Ok(ViewKey::Section(v));
    }
    if let Some(l) = lv.iter().find(|l| l.1 == s) {
        return Ok(ViewKey::Plan(l.0));
    }
    if let Some(d) = defs.iter().find(|d| d.1.name == s) {
        return Ok(ViewKey::Section(d.0));
    }
    let names: Vec<String> = std::iter::once("3d".to_string())
        .chain(lv.iter().map(|l| l.1.clone()))
        .chain(defs.iter().map(|d| d.1.name.clone()))
        .take(30)
        .collect();
    Err(not_found(format!("no view {}; the views: {}", super::fmt::text(s), names.join(", "))))
}

/// `set_view_visibility`: one category shown or hidden in one view, as the visibility window does.
pub fn set_view_visibility(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let view = view_arg(c, a)?;
    let cat = a["category"].as_str().map(str::trim).ok_or_else(|| bad("category", "needs a category key"))?;
    let Some(&(category, _)) = GFX_CATEGORIES.iter().find(|(k, _)| *k == cat) else {
        let keys: Vec<&str> = GFX_CATEGORIES.iter().map(|(k, _)| *k).collect();
        let why = format!("no category {}; the categories: {}", super::fmt::text(cat), keys.join(", "));
        return Err(not_found(why));
    };
    let visible = a["visible"].as_bool().ok_or_else(|| bad("visible", "needs true or false"))?;
    let now = c.ed.model.view_gfx(view).map_err(|e| e.to_string())?;
    if now.effective.category(view, category).visible == visible {
        let state = if visible { "shown" } else { "hidden" };
        return Err(CmdError::wire(ErrorCode::NoEffect, format!("{category} is {state} in that view already")));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ViewVisibility { view, category, visible }))
}

/// The stored name of a target key: the reverse of `cat_of_table`.
fn row_of_key(cat: &str, id: i64) -> (String, i64) {
    let table = match cat {
        "floor" => "slab",
        "column" => "col",
        "curtain" => "curtain_wall",
        "mep" => "mep_run",
        "imported" => "mesh",
        "door" | "window" => "opening",
        other => other,
    };
    (table.to_string(), id)
}

#[cfg(test)]
mod key_tests {
    #[test]
    fn a_target_key_names_a_row_the_view_can_hide() {
        for cat in ["roof", "stair", "railing", "floor", "column", "curtain", "mep", "imported", "door"] {
            let (t, id) = super::row_of_key(cat, 7);
            assert!(crate::isolate::sel_of_row(&t, id).is_some(), "{cat} -> {t}");
        }
        assert_eq!(super::row_of_key("roof", 7), ("roof".to_string(), 7));
        assert_eq!(super::row_of_key("floor", 7), ("slab".to_string(), 7));
    }
}

/// `set_view_hidden`: what "Apply to view" and "show all" do, for one view.
pub fn set_view_hidden(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let view = view_arg(c, a)?;
    let show_all = a["show_all"].as_bool() == Some(true);
    if show_all != a["target"].is_null() {
        return Err(bad("target", "give the elements to hide, or show_all: true"));
    }
    let now: std::collections::HashSet<(String, i64)> =
        c.ed.model.view_hidden(view).map_err(|e| e.to_string())?.into_iter().collect();
    let mut rows = vec![];
    if !show_all {
        let keys = super::view_tools::hits(c, &a["target"])?.keys;
        rows = keys.into_iter().map(|k| row_of_key(k.cat, k.id)).collect();
        rows.retain(|r| !now.contains(r));
    }
    if (show_all && now.is_empty()) || (!show_all && rows.is_empty()) {
        return Err(CmdError::wire(ErrorCode::NoEffect, "the view shows that already".to_string()));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ViewHidden { view, rows }))
}

/// `set_view_crop`: a view's crop region set or cleared, as view properties and the frame on the
/// canvas do (of a plan on screen through a dependent view: that view's region), and a section's far clip depth, as the V/V window sets it.
pub fn set_view_crop(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let view = view_arg(c, a)?;
    if view == ViewKey::ThreeD {
        return Err(bad("view", "a 3D view has no crop region; name a plan or a section"));
    }
    let clear = match &a["clear"] {
        J::Null => false,
        v => v.as_bool().ok_or_else(|| bad("clear", "needs true or false"))?,
    };
    let far = match &a["far"] {
        J::Null => None,
        v => match (v.as_f64().filter(|f| f.is_finite() && *f >= 0.0), view) {
            (None, _) => return Err(bad("far", "needs a depth in metres, 0 to turn the far clip off")),
            (Some(_), ViewKey::Plan(_)) => return Err(bad("far", "only a section or elevation has a far clip")),
            (Some(f), _) => Some(f),
        },
    };
    let crop = match (&a["crop"], clear) {
        (J::Null, true) => Some(None),
        (J::Null, false) if far.is_some() => None,
        (J::Null, false) => return Err(bad("crop", "give crop [x0, y0, x1, y1] in metres, clear: true or far")),
        (_, true) => return Err(bad("clear", "give crop or clear, not both")),
        (v, false) => {
            let n: Option<Vec<f64>> = v.as_array().and_then(|x| x.iter().map(finite).collect());
            match n.as_deref() {
                Some(&[x0, y0, x1, y1]) => {
                    let b = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
                    if b[2] - b[0] < ddc_model::drawq::MIN_CROP || b[3] - b[1] < ddc_model::drawq::MIN_CROP {
                        return Err(bad("crop", "needs a box at least 0.1 m a side"));
                    }
                    Some(Some(b))
                }
                _ => return Err(bad("crop", "needs [x0, y0, x1, y1] in metres")),
            }
        }
    };
    // on screen that plan is shown through its open dependent view: the region is that one's
    let part = c.view.part.and_then(|id| c.ed.model.dependent_view(id).ok()).filter(|d| view == ViewKey::Plan(d.level));
    if let (Some(d), Some(None)) = (&part, &crop) {
        let why = format!("the open dependent view {} always has a crop region; give crop, or open the plan itself", super::fmt::text(&d.name));
        return Err(bad("clear", &why));
    }
    let now = match &part {
        Some(d) => Some(d.crop),
        None => c.ed.model.view_crop(view).map_err(|e| e.to_string())?,
    };
    let far_same = match (far, view) {
        (Some(f), ViewKey::Section(id)) => {
            let s = c.ed.model.view_def(id).map_err(|e| e.to_string())?;
            with_far(s.clone(), f) == s
        }
        _ => true,
    };
    if crop.is_none_or(|x| x == now) && far_same {
        return Err(CmdError::wire(ErrorCode::NoEffect, "that view has that crop region and far clip already"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ViewCrop { view, part: part.map(|d| d.id), crop, far }))
}

/// `save_view3d`: a named 3D view saved with its camera, style and section box, or deleted, through
/// the model calls the 3D view's Save, Overwrite and Delete actions make.
pub fn save_view3d(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let name = a["name"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| bad("name", "needs a view name"))?;
    let flag = |k: &str| match &a[k] {
        J::Null => Ok(None),
        v => v.as_bool().map(Some).ok_or_else(|| bad(k, "needs true or false")),
    };
    let saved = c.ed.model.view3ds().map_err(|e| e.to_string())?;
    let same = saved.iter().find(|v| v.1.name == name);
    if flag("delete")? == Some(true) {
        let Some((id, _)) = same else {
            return Err(not_found(format!("no saved 3D view {}; saved: {}", super::fmt::text(name), view_names(&saved))));
        };
        return add_op(c, a, cx, PlanOp::Tool(ToolAct::View3dDelete(*id)));
    }
    let nums = |k: &str, n: usize| -> Result<Option<Vec<f64>>, String> {
        match &a[k] {
            J::Null => Ok(None),
            v => match v.as_array().and_then(|x| x.iter().map(finite).collect::<Option<Vec<f64>>>()) {
                Some(x) if x.len() == n => Ok(Some(x)),
                _ => Err(bad(k, &format!("needs {n} numbers in metres"))),
            },
        }
    };
    let num = |k: &str, d: f64| match &a[k] {
        J::Null => Ok(d),
        v => finite(v).ok_or_else(|| bad(k, "needs a number")),
    };
    let t = nums("target", 3)?.ok_or_else(|| bad("target", "give target [x, y, z] in metres, the point the camera looks at"))?;
    let distance = num("distance", 12.0)?;
    if distance <= 0.0 {
        return Err(bad("distance", "needs a distance above 0 metres"));
    }
    let pitch = num("pitch", 30.0)?;
    if !(-89.0..=89.0).contains(&pitch) {
        return Err(bad("pitch", "needs degrees from -89 to 89"));
    }
    let style = match a["style"].as_str() {
        None if a["style"].is_null() => ddc_render::VisualStyle::ShadedEdges,
        Some(s) => ddc_render::VisualStyle::parse(s.trim()).ok_or_else(|| {
            let keys: Vec<&str> = ddc_render::VisualStyle::ALL.iter().map(|v| v.key()).collect();
            bad("style", &format!("one of: {}", keys.join(", ")))
        })?,
        None => return Err(bad("style", "needs a style key")),
    };
    let section_box = match nums("section_box", 6)? {
        None => None,
        Some(b) if (0..3).all(|k| b[k] < b[k + 3]) => Some(([b[0], b[1], b[2]], [b[3], b[4], b[5]])),
        Some(_) => return Err(bad("section_box", "needs [x0, y0, z0, x1, y1, z1] with each min below its max")),
    };
    let spec = ddc_model::View3dSpec {
        name: name.to_string(),
        camera: ddc_model::View3dCamera {
            target: [t[0], t[1], t[2]],
            yaw: num("yaw", -125.0)?.to_radians(),
            pitch: pitch.to_radians(),
            distance,
            fov_y: f64::from(ddc_render::OrbitCamera::default().fov_y),
            ortho: flag("ortho")?.unwrap_or(false),
        },
        section_box,
        // the tool sets no plane or turn: those of an overwritten view stay, the axis plane only
        // while its box is the same
        plane: same.filter(|v| v.1.section_box == section_box).and_then(|v| v.1.plane),
        turn: same.map_or(0.0, |v| v.1.turn),
        cut: same.and_then(|v| v.1.cut),
        caps: flag("caps")?.unwrap_or(false),
        style: style.key().to_string(),
        // what the tool cannot set stays as the person left it
        hidden: same.map(|v| v.1.hidden.clone()).unwrap_or_default(),
        categories: same.map(|v| v.1.categories.clone()).unwrap_or_default(),
        level: same.and_then(|v| v.1.level),
        // a storey is shown by the box: with another box only the highlight is left
        focus: same.and_then(|v| {
            let f = v.1.focus.clone()?;
            let kept = v.1.section_box == section_box;
            Some(if kept { f } else { ddc_model::View3dFocus { categories: f.categories, ..Default::default() } })
        }),
    };
    if same.is_some_and(|(_, old)| *old == spec) {
        return Err(CmdError::wire(ErrorCode::NoEffect, "that saved view is as given already"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::View3dSave(Box::new(spec))))
}

fn view_names(saved: &[(i64, ddc_model::View3dSpec)]) -> String {
    let n: Vec<&str> = saved.iter().take(30).map(|v| v.1.name.as_str()).collect();
    if n.is_empty() { "none".into() } else { n.join(", ") }
}
