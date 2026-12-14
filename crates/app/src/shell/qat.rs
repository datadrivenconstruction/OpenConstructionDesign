// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quick access toolbar of the title bar: Save, Undo, Redo, Select all, then the commands the
//! person pinned from a ribbon button's context menu (stored in prefs). Pins that do not fit
//! before the centred search field stay stored and come back in a wider window.
use super::EditorApp;
use crate::prefs::QUICK_PINS_MAX;
use ddc_ui::widgets::{layout_cards as lc, ribbon::popup_align};

/// Fixed part of the toolbar: (command, always shown). Undo and Redo never drop out.
pub const BASE: [(&str, bool); 4] = [
    ("file.save", false),
    ("edit.undo", true),
    ("edit.redo", true),
    ("edit.select_all", false),
];

/// The toolbar's commands in order: the fixed ones, then the pins that are real commands.
pub fn items(pins: &[String], known: impl Fn(&str) -> bool) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = BASE.iter().map(|(id, f)| ((*id).to_string(), *f)).collect();
    for p in pins {
        if known(p) && !v.iter().any(|(id, _)| id == p) {
            v.push((p.clone(), false));
        }
    }
    v
}

/// Which of the toolbar's buttons are drawn: the forced ones always, the others in order while
/// the buttons of width `w` that start at `x0` end before `limit`.
pub fn shown(forced: &[bool], x0: f32, w: f32, limit: f32) -> Vec<bool> {
    let must = forced.iter().filter(|f| **f).count() as f32 * w;
    let mut room = ((limit - x0) - must).max(0.0);
    forced
        .iter()
        .map(|f| {
            if *f {
                return true;
            }
            let ok = room >= w;
            if ok {
                room -= w;
            }
            ok
        })
        .collect()
}

/// Pins or unpins `id`; false when the toolbar is full or the command is a fixed one.
pub fn toggle(pins: &mut Vec<String>, id: &str, pin: bool) -> bool {
    let at = pins.iter().position(|p| p == id);
    match (pin, at) {
        (true, None) => {
            if pins.len() >= QUICK_PINS_MAX || BASE.iter().any(|(b, _)| *b == id) {
                return false;
            }
            pins.push(id.to_string());
            true
        }
        (false, Some(i)) => {
            pins.remove(i);
            true
        }
        _ => false,
    }
}

impl EditorApp {
    /// Draws the toolbar at the cursor of the title bar `bar` and takes pin requests of the ribbon.
    pub(super) fn quick_access(&mut self, ui: &mut egui::Ui, bar: egui::Rect, fire: &mut Vec<String>) {
        if let Some((id, pin)) = self.sh.ribbon.pin_ask.take() {
            if toggle(&mut self.prefs.quick_pins, &id, pin) {
                self.prefs.save();
            }
        }
        self.sh.ribbon.pins = self.prefs.quick_pins.clone();
        self.sh.ribbon.pins_max = QUICK_PINS_MAX;
        let w = self.sh.theme.d().control + 4.0 + ui.spacing().item_spacing.x;
        let list = {
            let reg = &self.sh.reg;
            items(&self.prefs.quick_pins, |id| reg.get(id).is_some_and(|c| !c.icon.is_empty()))
        };
        let forced: Vec<bool> = list.iter().map(|(_, f)| *f).collect();
        let on = shown(&forced, ui.cursor().left(), w, lc::search_room_end(bar));
        let start = ui.cursor().left();
        let rtl = self.sh.cat.lang.is_rtl();
        let unpin = self.sh.cat.t("ribbon.unpin");
        let mut unpinned = None;
        for ((id, _), draw) in list.iter().zip(on) {
            if !draw {
                continue;
            }
            let enabled = match id.as_str() {
                "edit.undo" => self.ed.can_undo(),
                "edit.redo" => self.ed.can_redo(),
                "file.save" => true,
                _ => self.sh.ribbon.enabled(&self.sh.reg, id),
            };
            let resp = self.icon_cmd_resp(ui, id, false, enabled);
            let pinned = self.prefs.quick_pins.iter().any(|p| p == id);
            if resp.clicked() {
                fire.push(id.clone());
            } else if resp.secondary_clicked() && matches!(id.as_str(), "edit.undo" | "edit.redo") {
                // right click on an arrow opens the step list: any step is a click away
                fire.push("app.history".into());
            }
            if pinned {
                egui::Popup::context_menu(&resp).align(popup_align(rtl)).show(|ui| {
                    if ui.button(ddc_ui::rtl::display(&unpin).into_owned()).clicked() { // design-lint: widget
                        unpinned = Some(id.clone());
                        ui.close();
                    }
                });
            }
        }
        if let Some(id) = unpinned {
            if toggle(&mut self.prefs.quick_pins, &id, false) {
                self.prefs.save();
            }
        }
        self.chrome.qat = Some((start, ui.cursor().left()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[(String, bool)]) -> Vec<&str> {
        v.iter().map(|(i, _)| i.as_str()).collect()
    }

    #[test]
    fn fixed_buttons_come_first_and_pins_follow_without_repeats() {
        let pins: Vec<String> = ["arch.wall", "file.save", "nope", "arch.wall"].map(String::from).to_vec();
        let v = items(&pins, |id| id != "nope");
        assert_eq!(ids(&v), ["file.save", "edit.undo", "edit.redo", "edit.select_all", "arch.wall"]);
    }

    #[test]
    fn pin_and_unpin_round_trip_and_the_cap_holds() {
        let mut p: Vec<String> = Vec::new();
        assert!(toggle(&mut p, "arch.wall", true));
        assert!(!toggle(&mut p, "arch.wall", true), "second pin is a no-op");
        assert!(!toggle(&mut p, "file.save", true), "fixed buttons are not pinned twice");
        for i in 0..QUICK_PINS_MAX {
            toggle(&mut p, &format!("c{i}"), true);
        }
        assert_eq!(p.len(), QUICK_PINS_MAX);
        assert!(!toggle(&mut p, "late", true));
        assert!(toggle(&mut p, "arch.wall", false));
        assert!(!toggle(&mut p, "arch.wall", false));
        assert_eq!(p.len(), QUICK_PINS_MAX - 1);
    }

    #[test]
    fn pins_drop_from_the_end_and_undo_redo_stay() {
        let forced = [false, true, true, false, false, false, false];
        for (room, n) in [(0.0, 2), (3.0 * 32.0, 3), (5.0 * 32.0, 5), (500.0, 7)] {
            let on = shown(&forced, 100.0, 32.0, 100.0 + room);
            assert!(on[1] && on[2], "undo and redo always");
            assert_eq!(on.iter().filter(|b| **b).count(), n, "{room}");
            // once a button is dropped, none after it comes back
            let first_off = on.iter().position(|b| !b);
            if let Some(i) = first_off {
                assert!(on[i..].iter().enumerate().all(|(k, b)| !*b || forced[i + k]));
            }
        }
    }
}
