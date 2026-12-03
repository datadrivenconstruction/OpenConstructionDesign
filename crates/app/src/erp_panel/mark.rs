// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ERP line of one selected element in Properties: only after a check, so that a project
//! without an ERP never sees it. Other parts (the ERP's answer) add a line of their own.

use ddc_model::ElKey;
use ddc_ui::widgets::Button;

use super::ready::Mark;
use super::Badge;
use crate::shell::EditorApp;

/// What Properties shows, read before its own drawing takes the editor.
pub struct View {
    pub el: ElKey,
    pub icon: &'static str,
    pub text: String,
    pub tip: String,
    pub badges: Vec<Badge>,
}

pub fn view(a: &EditorApp) -> Option<View> {
    let [sel] = a.ed.selection.as_slice() else { return None };
    let el = super::key_of(*sel)?;
    let badges: Vec<Badge> = a.erp_page.badges.iter().filter_map(|f| f(a, &el)).collect();
    let c = &a.sh.cat;
    let line = a.erp_page.report.as_ref().and_then(|r| {
        if a.erp_page.stale() {
            return Some(("warning", c.t("erp_panel.mark.stale"), c.t("erp_panel.stale")));
        }
        Some(match r.mark(&el)? {
            Mark::Ready => ("level-success", c.t("erp_panel.mark.ready"), c.t("erp_panel.mark.ready_tip")),
            Mark::Stops => ("level-error", c.t("erp_panel.mark.stops"), c.t("erp_panel.mark.stops_tip")),
            Mark::Without(l) => {
                let why = l.iter().map(|x| c.t(x.key())).collect::<Vec<_>>().join(", ");
                ("warning", c.t("erp_panel.mark.without"), why)
            }
        })
    });
    match line {
        Some((icon, text, tip)) => Some(View { el, icon, text, tip, badges }),
        None if badges.is_empty() => None,
        None => Some(View { el, icon: "", text: String::new(), tip: String::new(), badges }),
    }
}

/// Draws the line; true when it was pressed.
pub fn draw(ui: &mut egui::Ui, th: &ddc_ui::Theme, icons: &mut ddc_ui::icons::IconCache, v: &View) -> bool {
    let mut hit = false;
    ui.horizontal_wrapped(|ui| {
        if !v.text.is_empty() {
            hit |= Button::quiet(&v.text).small().tooltip(&v.tip, "").show_icon(ui, th, icons, v.icon).clicked();
        }
        for b in &v.badges {
            let col = egui::Color32::from_rgb(b.rgb[0], b.rgb[1], b.rgb[2]);
            ui.label(egui::RichText::new(b.sign).color(col));
            ui.label(ddc_ui::rtl::display(&b.text).into_owned());
        }
    });
    hit
}
