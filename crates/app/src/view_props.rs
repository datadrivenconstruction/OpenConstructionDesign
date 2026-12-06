// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Properties of the active view, shown when nothing is selected: scale, zoom, detail, view
//! range, crop and template. The panel and the AI tool `set_view_props` both apply a [`Patch`]
//! through [`write`], one undo step per change.
use crate::editor::Editor;
use crate::ui_kit;
use ddc_model::{AnnoView, DetailLevel, Error, Model, SectionSpec, TemplateField, ViewKey, ViewRange};
use std::sync::Arc;

/// Drawing scales offered in the list (1:n); a stored other one is listed too.
pub const SCALES: [f64; 12] = [1.0, 2.0, 5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0];

/// What the panel shows for a view.
#[derive(Clone, Debug, PartialEq)]
pub struct Props {
    pub view: ViewKey,
    /// 1:n; 3D views have none.
    pub scale: Option<f64>,
    pub detail: DetailLevel,
    /// Plans only.
    pub range: Option<ViewRange>,
    /// Sections only: far clip and its depth.
    pub section: Option<SectionSpec>,
    pub template: Option<i64>,
    pub locked: Vec<TemplateField>,
}

/// A change of view properties; `None` keeps the value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Patch {
    pub scale: Option<f64>,
    pub detail: Option<DetailLevel>,
    pub cut: Option<f64>,
    pub bottom: Option<f64>,
    pub depth: Option<f64>,
    pub far_clip: Option<bool>,
    pub far_depth: Option<f64>,
    /// `Some(None)` unlinks the template.
    pub template: Option<Option<i64>>,
}

impl Patch {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn anno(v: ViewKey) -> Option<AnnoView> {
    match v {
        ViewKey::Plan(l) => Some(AnnoView::Plan(l)),
        ViewKey::Section(id) => Some(AnnoView::Section(id)),
        ViewKey::ThreeD => None,
    }
}

pub fn read(m: &Model, v: ViewKey) -> Result<Props, Error> {
    let st = m.view_gfx(v)?;
    let section = match v {
        ViewKey::Section(id) => m.view_defs()?.into_iter().find(|d| d.0 == id).map(|d| d.1),
        _ => None,
    };
    Ok(Props {
        view: v,
        scale: anno(v).map(|a| m.anno_scale(a)).transpose()?,
        detail: st.effective.detail,
        range: matches!(v, ViewKey::Plan(_)).then_some(st.effective.range),
        section,
        template: st.template,
        locked: st.locked,
    })
}

/// Why `p` does not fit view `v` (fields the view kind does not have), if it does not.
pub fn check(v: ViewKey, p: &Patch) -> Result<(), String> {
    let range = p.cut.is_some() || p.bottom.is_some() || p.depth.is_some();
    let far = p.far_clip.is_some() || p.far_depth.is_some();
    match v {
        ViewKey::ThreeD if p.scale.is_some() => Err("a 3D view has no drawing scale".into()),
        ViewKey::Plan(_) | ViewKey::ThreeD if far => Err("only a section has a far clip".into()),
        ViewKey::Section(_) | ViewKey::ThreeD if range => Err("only a plan has a view range".into()),
        _ if p.scale.is_some_and(|s| !(s.is_finite() && s > 0.0)) => Err("the scale needs a positive number".into()),
        _ => Ok(()),
    }
}

/// Applies `p` to view `v`: the template link first (it decides what is locked), then the scale,
/// the detail and range (refused while the template controls them) and the section's far clip.
pub fn write(m: &mut Model, v: ViewKey, p: &Patch) -> Result<(), Error> {
    // without-fix stub: the view had no properties to set
    let _ = (m, v, p);
    Ok(())
}

/// [`write`] as one undo step of the editor; a refusal goes to the status bar.
pub fn apply(ed: &mut Editor, v: ViewKey, p: Patch) -> bool {
    let _ = (ed, v, p);
    false
}

/// Zoom of the screen against the drawing scale, percent (100: paper size).
pub fn zoom_pct(denom: f64, px_per_m: f64) -> u64 {
    (denom * px_per_m.max(1e-6) * crate::plan_hud::PX_MM / 10.0).round() as u64
}

/// The view as the canvas shows it: zoom (px per metre; none in 3D) and the 3D section box.
pub struct Shown {
    pub px_per_m: Option<f64>,
    pub section_box: bool,
}

/// What the panel asks of the app that only the app can do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Fit,
    SectionBox,
}

fn tr(k: &str) -> String {
    crate::tr(k, &[])
}

/// The "View" block of the Properties panel.
pub fn panel(ui: &mut egui::Ui, ed: &mut Editor, v: ViewKey, shown: &Shown) -> Option<Act> {
    let _ = (ui, ed, v, shown);
    None
}

// ---- opening from the canvas chip ----------------------------------------------------------

fn open_id() -> egui::Id {
    egui::Id::new("view_props.open")
}

/// The scale chip was clicked: the app shows the view's properties on the next frame.
pub fn ask_open(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(open_id(), true));
}

pub fn take_open(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(open_id())).unwrap_or(false)
}

#[cfg(test)]
#[path = "view_props_tests.rs"]
mod tests;
