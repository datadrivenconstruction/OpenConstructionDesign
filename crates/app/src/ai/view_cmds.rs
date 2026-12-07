// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! View settings the person makes by hand, as plan items: a category shown or hidden in one
//! view (`set_view_category_visible`, the visibility window) and a view's crop region
//! (`set_view_crop`, view properties and the crop frame on the plan).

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
    if now.effective.categories.get(category).map_or(true, |g| g.visible) == visible {
        let state = if visible { "shown" } else { "hidden" };
        return Err(CmdError::wire(ErrorCode::NoEffect, format!("{category} is {state} in that view already")));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ViewVisibility { view, category, visible }))
}

/// `set_view_crop`: a view's crop region set or cleared, as view properties and the frame on the
/// canvas do, and a section's far clip depth, as the V/V window sets it.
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
    let now = c.ed.model.view_crop(view).map_err(|e| e.to_string())?;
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
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ViewCrop { view, crop, far }))
}
