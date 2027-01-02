// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The message for a file of a newer version: it was not opened and not changed, and where to get
//! the version that opens it.

use ddc_ui::Catalog;

use super::{message, primary, right_to_left, Notice};
use crate::shell::EditorApp;

pub(super) struct Newer {
    title: String,
    body: String,
}

/// A page has nothing to download: it is loaded again.
pub(super) fn notice(c: &Catalog, found: i64, supported: i64) -> Notice {
    let title = c.t("project.newer.title");
    if crate::web_files::in_browser() {
        return Notice::Plain { title, body: c.t("project.newer.page") };
    }
    let (found, supported) = (found.to_string(), supported.to_string());
    let body = c.tf("project.newer.body", &[("found", found.as_str()), ("supported", supported.as_str())]);
    Notice::Newer(Newer { title, body })
}

pub(super) fn window(a: &mut EditorApp, ctx: &egui::Context, n: Newer) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let enter = crate::ui_kit::free_enter(ctx);
    let (mut close, mut page) = (false, false);
    let resp = super::notice_modal(ctx, |ui| {
        message(ui, th, &n.title, &n.body);
        right_to_left(ui, |ui| {
            close = primary(ui, th, c.t("project.btn.ok")).clicked() || enter;
            page = crate::ui_kit::secondary_button(ui, c.t("update_check.up.open")).clicked();
        });
    });
    if page {
        crate::update::run_card(a, crate::update::CardAct::Download);
    } else if !close && !resp.should_close() {
        a.project_ui.notice = Some(Notice::Newer(n));
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{app, wait_for_job};
    use super::super::{notice_window, start_open};
    use super::*;

    /// `m` as the next version would write it, with the claim that this one may read it.
    pub(in crate::project_ui) fn claim_newer(m: &ddc_model::Model) {
        let (next, own) = (ddc_model::SCHEMA_VERSION + 1, ddc_model::SCHEMA_VERSION);
        let sql = format!(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', {next}), ('min_reader', {own}), ('min_reader_for', {next})"
        );
        m.sql().execute_batch(&sql).unwrap();
    }

    fn texts(s: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => {}
        }
    }

    fn frame(a: &mut EditorApp, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
        let out = ctx.run(egui::RawInput { screen_rect, events, ..Default::default() }, |c| notice_window(a, c));
        let mut all = vec![];
        out.shapes.iter().for_each(|s| texts(&s.shape, &mut all));
        all
    }

    #[test]
    fn a_file_of_a_newer_version_stays_as_it_is_and_the_download_page_is_offered() {
        let (mut a, d) = app("newerfile");
        let p = d.join("house.ddc");
        crate::editor::Editor::new_in_memory().unwrap().save_project_as(&p).unwrap();
        claim_newer(&ddc_model::Model::open(p.to_str().unwrap()).unwrap());
        let before = std::fs::read(&p).unwrap();
        start_open(&mut a, p.clone(), false);
        wait_for_job(&mut a);
        assert!(matches!(a.project_ui.notice, Some(Notice::Newer(_))));
        assert!(a.ed.project.path().is_none(), "nothing was opened");

        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let label = a.sh.cat.t("update_check.up.open");
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let shown = frame(&mut a, &ctx, vec![]);
        let at = shown.iter().find(|t| t.0 == label).unwrap_or_else(|| panic!("no button: {shown:?}")).1.center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        crate::update::OPENED.with(|o| o.borrow_mut().clear());
        frame(&mut a, &ctx, vec![egui::Event::PointerMoved(at)]);
        frame(&mut a, &ctx, vec![press(true)]);
        frame(&mut a, &ctx, vec![press(false)]);
        let opened = crate::update::OPENED.with(|o| o.borrow().clone());
        assert_eq!(opened.len(), 1, "one click, one page");
        assert!(opened[0].starts_with("https://"), "{opened:?}");
        assert!(a.project_ui.notice.is_none());
        assert_eq!(std::fs::read(&p).unwrap(), before, "the file is as it was");
        let _ = std::fs::remove_dir_all(d);
    }
}
