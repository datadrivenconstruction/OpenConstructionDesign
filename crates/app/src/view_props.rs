// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Properties of the active view, shown when nothing is selected: scale, zoom, detail, view
//! range, crop and template. The panel and the AI tool `set_view_props` both apply a [`Patch`]
//! through [`write`], one undo step per change.
use crate::fault::Said as _;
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
    /// Style of the chains the view makes itself.
    pub dims: Option<i64>,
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
    /// `Some(None)`: the chains of the view look as the drawing standard says.
    pub dims: Option<Option<i64>>,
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
        dims: st.effective.dim_style,
        template: st.template,
        locked: st.locked,
    })
}

/// Why `p` does not fit view `v` (fields the view kind does not have), if it does not.
pub fn check(v: ViewKey, p: &Patch) -> Result<(), String> {
    let range = p.cut.is_some() || p.bottom.is_some() || p.depth.is_some();
    let far = p.far_clip.is_some() || p.far_depth.is_some();
    match v {
        ViewKey::ThreeD if p.dims.is_some() => Err("a 3D view has no dimension chains".into()),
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
    check(v, p).map_err(Error::Invalid)?;
    if let Some(t) = p.template {
        m.link_view_template(t, &[v])?;
    }
    if let Some(s) = p.scale {
        let a = anno(v).ok_or_else(|| Error::Invalid("a 3D view has no drawing scale".into()))?;
        m.set_anno_scale(a, s)?;
    }
    let range_change = p.cut.is_some() || p.bottom.is_some() || p.depth.is_some();
    if p.detail.is_some() || range_change {
        let mut r = m.view_gfx(v)?.effective.range;
        r.cut = p.cut.unwrap_or(r.cut);
        r.bottom = p.bottom.unwrap_or(r.bottom);
        r.depth = p.depth.unwrap_or(r.depth);
        if r.issue().is_some() {
            return Err(Error::Invalid(format!("view range: {:?}", r.issue())));
        }
        m.edit_view_gfx(v, |g| {
            if let Some(d) = p.detail {
                g.detail = d;
            }
            g.range = r;
        })?;
    }
    if let Some(s) = p.dims {
        m.edit_view_gfx(v, |g| g.dim_style = s)?;
    }
    if p.far_clip.is_some() || p.far_depth.is_some() {
        let ViewKey::Section(id) = v else {
            return Ok(());
        };
        let mut s = m
            .view_defs()?
            .into_iter()
            .find(|d| d.0 == id)
            .map(|d| d.1)
            .ok_or_else(|| Error::Invalid(format!("no such view {id}")))?;
        s.far_clip = p.far_clip.unwrap_or(s.far_clip);
        s.depth = p.far_depth.unwrap_or(s.depth);
        m.update_view_def(id, &s)?;
    }
    Ok(())
}

/// [`write`] as one undo step of the editor; a refusal goes to the status bar.
pub fn apply(ed: &mut Editor, v: ViewKey, p: Patch) -> bool {
    if p.is_empty() {
        return false;
    }
    match ed.run_op(crate::editor::OpFn(Arc::new(move |m: &mut Model| write(m, v, &p)))) {
        Ok(()) => true,
        Err(e) => {
            ed.status = Some(crate::tr("view_props.refused", &[("why", &e.in_words())]));
            false
        }
    }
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
    panel_with(ui, ed, v, shown, |_| {})
}

/// [`panel`] with more buttons beside Fit. They stand above the range, crop and dimension rows:
/// below them a low panel would hide them.
pub fn panel_with(ui: &mut egui::Ui, ed: &mut Editor, v: ViewKey, shown: &Shown, more: impl FnOnce(&mut egui::Ui)) -> Option<Act> {
    let Ok(p) = read(&ed.model, v) else {
        return None;
    };
    let name = crate::view_gfx_ui::view_label(ed, v);
    if !ui_kit::heading(ui, &crate::tr("view_props.title", &[("name", &name)])) {
        return None;
    }
    let lock = |f: TemplateField| p.locked.contains(&f);
    let tmpl = |s: String| crate::tr("view_props.by_template", &[("value", &s)]);
    let u = ed.tool.units;
    let mut patch = Patch::default();
    let mut act = None;
    let th = ddc_ui::theme::of(ui.ctx());
    // long labels wrap instead of being cut
    ui_kit::wrapping_keys(|| {
        ui_kit::props(ui, "view_props", |ui| {
            if let Some(s) = p.scale {
                let mut list: Vec<f64> = SCALES.to_vec();
                if !list.iter().any(|x| (x - s).abs() < 1e-9) {
                    list.push(s);
                    list.sort_by(f64::total_cmp);
                }
                let labels: Vec<String> = list.iter().map(|x| format!("1:{}", x.round() as u64)).collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                let mut i = list.iter().position(|x| (x - s).abs() < 1e-9).unwrap_or(0);
                let r = ui_kit::kv_dropdown(ui, &tr("view_props.scale"), "view_props.scale", &mut i, &refs);
                r.on_hover_text(tr("view_props.scale_tip"));
                if (list[i] - s).abs() > 1e-9 {
                    patch.scale = Some(list[i]);
                }
                if let Some(px) = shown.px_per_m {
                    ui_kit::kv(ui, &tr("view_props.zoom"), format!("{} %", zoom_pct(s, px)));
                }
            }
            let detail_name = |d: DetailLevel| tr(&format!("view_gfx.detail.{}", d.key()));
            if lock(TemplateField::Detail) {
                ui_kit::kv(ui, &tr("view_props.detail"), tmpl(detail_name(p.detail)));
            } else {
                let labels: Vec<String> = DetailLevel::ALL.iter().map(|d| detail_name(*d)).collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                let mut i = DetailLevel::ALL.iter().position(|d| *d == p.detail).unwrap_or(1);
                ui_kit::kv_dropdown(ui, &tr("view_props.detail"), "view_props.detail", &mut i, &refs);
                if DetailLevel::ALL[i] != p.detail {
                    patch.detail = Some(DetailLevel::ALL[i]);
                }
            }
            let templates = ed.model.view_templates().unwrap_or_default();
            let mut labels = vec![tr("view_props.template_none")];
            labels.extend(templates.iter().map(|t| t.name.clone()));
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            let mut i = p.template.and_then(|id| templates.iter().position(|t| t.id == id)).map_or(0, |k| k + 1);
            let r = ui_kit::kv_dropdown(ui, &tr("view_props.template"), "view_props.template", &mut i, &refs);
            r.on_hover_text(tr("view_props.template_tip"));
            let picked = (i > 0).then(|| templates[i - 1].id);
            if picked != p.template {
                patch.template = Some(picked);
            }
        });
    });
    let (label, desc) = (tr("view_props.fit_label"), tr("cmd.view.zoom_fit.desc"));
    let fit = ddc_ui::widgets::Button::quiet(&label).small().tooltip(&desc, "ZF, Ctrl+0");
    ui.horizontal_wrapped(|ui| {
        if fit.show(ui, &th).clicked() {
            act = Some(Act::Fit);
        }
        more(ui);
    });
    ui_kit::wrapping_keys(|| {
        ui_kit::props(ui, "view_props.more", |ui| {
            if let Some(r) = p.range {
                let un = crate::units::unit_label(u);
                let rows = [("view_props.cut", r.cut, 0), ("view_range.bottom", r.bottom, 1), ("view_range.depth", r.depth, 2)];
                for (k, val, n) in rows {
                    if lock(TemplateField::ViewRange) {
                        ui_kit::kv(ui, &tr(k), tmpl(crate::units::display_length(val, u)));
                        continue;
                    }
                    let mut x = val;
                    let salt = egui::Id::new(("view_props.range", v, n));
                    let (lo, hi) = if n == 2 { (0.0, 100.0) } else { (-100.0, 100.0) };
                    if ui_kit::kv_field(ui, salt, &tr(k), &mut x, ui_kit::NumKind::Len(u), lo, hi, un) {
                        match n {
                            0 => patch.cut = Some(x),
                            1 => patch.bottom = Some(x),
                            _ => patch.depth = Some(x),
                        }
                    }
                }
            }
            match (&p.section, v) {
                (Some(s), _) => {
                    let mut on = s.far_clip;
                    let label = tr("view_props.far_clip");
                    let r = ui_kit::kv_widget(ui, &tr("view_props.crop"), |ui| ddc_ui::widgets::checkbox(ui, &th, &mut on, &label));
                    r.on_hover_text(tr("view_props.far_clip_tip"));
                    if on != s.far_clip {
                        patch.far_clip = Some(on);
                    }
                    let mut d = s.depth;
                    let salt = egui::Id::new(("view_props.far_depth", v));
                    let un = crate::units::unit_label(u);
                    if ui_kit::kv_field(ui, salt, &tr("view_props.far_depth"), &mut d, ui_kit::NumKind::Len(u), 0.1, 1000.0, un) {
                        patch.far_depth = Some(d);
                    }
                }
                (None, ViewKey::ThreeD) => {
                    let mut on = shown.section_box;
                    let label = tr("view_props.section_box_label");
                    let r = ui_kit::kv_widget(ui, &tr("view_props.crop"), |ui| ddc_ui::widgets::checkbox(ui, &th, &mut on, &label));
                    r.on_hover_text(tr("view_props.section_box_tip"));
                    if on != shown.section_box {
                        act = Some(Act::SectionBox);
                    }
                }
                _ => {
                    match crate::dependent_ui::crop(ed, v) {
                        Some(c) => {
                            let len = |a: f64, b: f64| crate::units::format_length(b - a, u);
                            ui_kit::kv(ui, &tr("view_props.crop"), format!("{} × {}", len(c[0], c[2]), len(c[1], c[3])));
                        }
                        None => {
                            let r = ui_kit::kv_widget(ui, &tr("view_props.crop"), |ui| ui.label(tr("view_props.crop_none")));
                            r.on_hover_text(tr("view_props.crop_plan_tip"));
                        }
                    }
                }
            }
            if v != ViewKey::ThreeD {
                let styles = ed.model.read_cached("view_props.dim_styles", 0, 0, || ed.model.dim_styles()).unwrap_or_default();
                let items = crate::dim_style_ui::choices(&styles);
                let was = items.iter().position(|i| i.0 == p.dims).unwrap_or(0);
                let mut at = was;
                let label = tr("dim_style.chains");
                if lock(TemplateField::Categories) {
                    ui_kit::kv(ui, &label, tmpl(items[was].1.clone()));
                } else {
                    let words: Vec<&str> = items.iter().map(|i| i.1.as_str()).collect();
                    // no style of its own reads in one word: the whole text would take a second row
                    let closed = items[at].0.is_none().then(|| tr("dset.dlg.auto"));
                    let r = ui_kit::kv_dropdown_whole(ui, &label, "view_props.dims", &mut at, &words, closed.as_deref());
                    r.on_hover_text(tr("dim_style.chains_tip"));
                }
                if at != was {
                    patch.dims = Some(items[at].0);
                }
            }
        });
    });
    apply(ed, v, patch);
    act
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
