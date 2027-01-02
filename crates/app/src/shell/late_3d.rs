// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D commands pressed from another view. The scene is composed only while 3D is on screen, so a
//! command that needs it opens 3D first and runs on the first frame that shows the model framed.
//! In 3D it waits one frame when the model has changed since the last one.
use super::EditorApp;

/// Commands that read the scene or move the camera.
const NEED_SCENE: [&str; 6] = [
    "view.section_box",
    "view.section_box_fit",
    "view.section_plane",
    "view.zoom_sel_3d",
    "view.level_3d",
    "view.home_3d",
];

#[derive(Default)]
pub(crate) struct Late {
    /// The command that waits for the scene.
    id: Option<&'static str>,
    /// It can run on the next frame; else parts of the model still come and ask for frames themselves.
    soon: bool,
    running: bool,
    /// What was selected at the press.
    sel: Vec<crate::editor::Sel>,
    /// The status line that says it waits, while it does.
    told: Option<String>,
    /// The last command was pressed with 3D out of sight.
    pub away: bool,
    /// 3D is drawn beside the plan or in the preview.
    pub beside: bool,
}

impl Late {
    pub fn drop_waiting(&mut self) {
        self.id = None;
    }

    #[cfg(test)]
    pub fn waiting(&self) -> bool {
        self.id.is_some()
    }

    /// The 3D view is drawn: `true` while one more frame is needed. A person who moves the camera
    /// or clicks meanwhile has gone on, and the camera is not taken away from them.
    pub fn waits(&mut self, ui: &egui::Ui, resp: &egui::Response) -> bool {
        let wheel = resp.hovered() && ui.input(crate::nav_cursor::wheel_moved);
        if resp.dragged() || resp.clicked() || wheel {
            self.id = None;
        }
        self.id.is_some() && self.soon && resp.rect.width() > 1.0
    }
}

fn part_row(p: crate::isolate::Part) -> Option<(&'static str, i64)> {
    Some((crate::view_gfx_ui::kind_table(p.0)?, p.1))
}

impl EditorApp {
    /// A 3D view is drawn, alone, beside the plan or in a pane.
    fn d3_in_sight(&self) -> bool {
        if crate::sheet_view::active().is_some() || crate::drafting_view::active().is_some() {
            return false;
        }
        if self.panes.on {
            self.panes.shows_3d()
        } else {
            self.view3d || self.view.nav.late.beside
        }
    }

    fn nothing_selected(&self) -> bool {
        let e3 = &self.view.e3;
        let there = e3.has_selection_of(&self.ed) && !e3.sel.is_empty();
        self.ed.selection.is_empty() && self.ed.highlight_all().is_empty() && !there
    }

    /// What is selected but not drawn in 3D, all of it hidden there: how to bring it back.
    pub(crate) fn selection_hidden_3d(&self) -> Option<String> {
        use crate::edit3d::{pick::Target, scene3d::part_shown};
        use crate::view3d::sel_category;
        let (ed, nav, sel) = (&self.ed, &self.view.nav, &self.ed.selection);
        let first = *sel.first()?;
        // as the next 3D frame will filter it: hiding is shared with the plan, the rest is its own
        let mut vis = self.plan.b.vis.clone();
        vis.phase = crate::phase_ui::layer_3d(ed);
        vis.gfx = crate::view_gfx_ui::layer(ed, ddc_model::ViewKey::ThreeD);
        vis.range = None;
        vis.hidden.extend(nav.view_hidden.iter().copied());
        let own = |s| Target::from_sel(s).and_then(|t| part_shown(&vis, ed, t));
        let drawn = |s| own(s).unwrap_or_else(|| vis.visible(ed, s)) && nav.cat_visible(sel_category(ed, s));
        if sel.iter().any(|s| drawn(*s)) {
            return None;
        }
        let row = crate::phase_ui::sel_ref(first);
        let host = match first {
            crate::editor::Sel::Opening(id) => ed.opening(id).map(|o| crate::editor::Sel::Wall(o.wall)),
            _ => None,
        };
        let by_hand = [Some(first), host].iter().flatten().any(|s| vis.gfx.by_hand.contains(s));
        let cmd = if nav.rule_hidden().contains(&sel_category(ed, first)) {
            "view.vg_3d"
        } else if by_hand {
            "view.reveal_3d"
        } else if row.is_some_and(|(t, id)| vis.gfx.paint.hidden(t, id)) {
            "view.filters"
        } else if vis.phase.hide.contains(&first) || row.is_some_and(|r| vis.phase.parts.iter().any(|p| part_row(*p) == Some(r))) {
            "mgr.phases"
        } else {
            "view.reveal_3d"
        };
        Some(self.sh.cat.tf("v3d.msg.sel_hidden", &[("cmd", self.label(cmd).as_str())]))
    }

    /// `id` would go round what is selected or frame it, and all of that is hidden: says so instead.
    pub(super) fn refused_hidden_3d(&mut self, id: &str) -> bool {
        let off = match id {
            "view.section_box" => self.view.section_box.is_some(),
            "view.section_plane" => self.view.section_plane.is_some() || self.view.free.is_some(),
            "view.section_box_fit" | "view.zoom_sel_3d" => false,
            _ => return false,
        };
        // in sight, a cut that is on goes off whatever is selected
        if off && self.d3_in_sight() {
            return false;
        }
        let Some(why) = self.selection_hidden_3d() else { return false };
        self.ed.say(crate::status::Severity::Info, why);
        true
    }

    /// Before any command: notes where it was pressed. `true`: `id` waits for the 3D scene.
    pub(super) fn put_off_3d(&mut self, id: &str) -> bool {
        if std::mem::take(&mut self.view.nav.late.running) {
            return false;
        }
        let away = !self.d3_in_sight();
        (self.view.nav.late.id, self.view.nav.late.away) = (None, away);
        let Some(id) = NEED_SCENE.iter().copied().find(|x| *x == id) else {
            return false;
        };
        let current = match self.host_base {
            Some(_) => self.scene_rev == self.ed.revision && self.view.e3.follows(&self.ed, &self.scene),
            None => !away || self.scene.bounds.is_some(),
        };
        if (current && !(away && self.view.needs_fit())) || (id == "view.zoom_sel_3d" && self.nothing_selected()) {
            return false;
        }
        if away {
            self.show_3d();
            self.section = None;
        }
        self.view.nav.late.sel = self.ed.selection.clone();
        (self.view.nav.late.id, self.view.nav.late.soon) = (Some(id), true);
        true
    }

    /// While parts of a large model still come, the status line says that the command waits; the
    /// line goes with it.
    pub(super) fn tell_late_3d(&mut self) {
        let late = &self.view.nav.late;
        match (late.id.filter(|_| !late.soon), late.told.is_some()) {
            (Some(id), false) => {
                let line = self.sh.cat.tf("v3d.msg.waits", &[("name", self.label(id).as_str())]);
                self.ed.say(crate::status::Severity::Info, line);
                self.view.nav.late.told = self.ed.status.clone();
            }
            (None, true) => {
                let line = self.view.nav.late.told.take();
                if self.ed.status == line {
                    self.ed.status = None;
                }
            }
            _ => {}
        }
    }

    /// The scene of this frame is composed: the command that waited for it runs once the model
    /// was framed, so that the first fit does not take its camera back.
    pub(super) fn run_late_3d(&mut self) {
        let Some(id) = self.view.nav.late.id else {
            return;
        };
        if self.view.nav.late.sel != self.ed.selection {
            // another selection: the person has gone on
            return self.view.nav.late.drop_waiting();
        }
        let loading = self.loading_3d();
        let built = self.host_base.is_some()
            && self.scene_rev == self.ed.revision
            && self.view.e3.follows(&self.ed, &self.scene);
        let framed = self.scene.bounds.is_none() || !self.view.needs_fit();
        let found = !loading
            || match self.nothing_selected() {
                true => self.scene.bounds.is_some(),
                false => crate::view_cmds::selection_box(self).is_some(),
            };
        let late = &mut self.view.nav.late;
        late.soon = !loading;
        if built && framed && found {
            // `away` stays as it was at the press
            (late.id, late.running) = (None, true);
            self.run(id);
            self.view.nav.late.running = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_that_waits_for_a_large_model_says_so_until_it_goes() {
        let mut a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.ed.status = None;
        let wait = |a: &mut EditorApp, soon| {
            (a.view.nav.late.id, a.view.nav.late.soon) = (Some("view.section_box"), soon);
            a.tell_late_3d();
        };
        wait(&mut a, true);
        assert_eq!(a.ed.status, None, "it runs on the next frame");
        wait(&mut a, false);
        let line = a.ed.status.clone().unwrap();
        assert!(line.contains(&a.label("view.section_box")) && line.contains("Esc"), "{line}");
        a.view.nav.late.drop_waiting();
        a.tell_late_3d();
        assert_eq!(a.ed.status, None, "the line goes with the command");
        wait(&mut a, false);
        a.ed.status = Some("other".into());
        wait(&mut a, false);
        a.view.nav.late.drop_waiting();
        a.tell_late_3d();
        assert_eq!(a.ed.status.as_deref(), Some("other"), "another line is not touched");
    }
}
