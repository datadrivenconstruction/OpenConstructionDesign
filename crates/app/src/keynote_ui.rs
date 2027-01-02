// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Properties panel: the keynote (classification code) of the selected elements. One code in the
//! project keynote table is picked for the whole selection; mixed codes read "Varies". It runs
//! the same `assign_keynote` as the `edit_keynotes` tool, one undo step.

use crate::fault::Said as _;
use crate::editor::{Editor, OpFn};
use crate::ui_kit as kit;
use ddc_model::KEYNOTE_TABLES;
use std::sync::Arc;

/// What the selection carries.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    None,
    Same(String),
    Varies,
}

/// The panel's data: the keynote table and what the selected elements carry.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub table: Vec<(String, String)>,
    pub shown: Shown,
    pub n: usize,
}

/// Selected elements that take a keynote.
pub fn targets(ed: &Editor) -> Vec<(&'static str, i64)> {
    ed.selection
        .iter()
        .filter_map(|s| crate::phase_ui::sel_ref(*s))
        .filter(|(t, _)| KEYNOTE_TABLES.contains(t))
        .collect()
}

/// Codes of the targets folded into one value.
pub fn fold(codes: impl IntoIterator<Item = Option<String>>) -> Shown {
    let mut it = codes.into_iter();
    let Some(first) = it.next() else { return Shown::None };
    if it.any(|c| c != first) {
        return Shown::Varies;
    }
    first.map_or(Shown::None, Shown::Same)
}

pub fn read(ed: &Editor) -> Option<State> {
    let ts = targets(ed);
    if ts.is_empty() {
        return None;
    }
    let shown = fold(ts.iter().map(|(t, id)| ed.model.keynote_of(t, *id).ok().flatten()));
    Some(State { table: ed.model.keynotes().unwrap_or_default(), shown, n: ts.len() })
}

/// Gives every keynote-capable selected element `code`, or clears it with `None`.
pub fn assign(ed: &mut Editor, code: Option<&str>) -> bool {
    let items = targets(ed);
    let code = code.map(str::to_string);
    let r = ed.run_op(OpFn(Arc::new(move |m| m.assign_keynote(&items, code.as_deref()).map(|_| ()))));
    if let Err(e) = &r {
        ed.status = Some(format!("{}: {e}", crate::tr("keynote.props", &[]), e = e.in_words()));
    }
    r.is_ok()
}

pub fn props(ui: &mut egui::Ui, ed: &mut Editor, ru: bool) {
    let sig = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        targets(ed).hash(&mut h);
        h.finish()
    };
    let ck = egui::Id::new("ddc.props.keynote");
    let rk = (ed.cache_key(), sig);
    let hit = ui.data(|d| d.get_temp::<(((u64, u64), u64), Option<State>)>(ck)).filter(|c| c.0 == rk);
    let st = match hit {
        Some(c) => c.1,
        None => {
            let v = read(ed);
            ui.data_mut(|d| d.insert_temp(ck, (rk, v.clone())));
            v
        }
    };
    let Some(st) = st else { return };
    let t = |k: &'static str| crate::tr_str(ru, k);
    let Some(mut rows_ui) = kit::section(ui, t("keynote.props")) else { return };
    let ui = rows_ui.ui();
    if st.table.is_empty() {
        kit::hint(ui, t("keynote.empty"));
        return;
    }
    let none = t("keynote.none");
    let labels: Vec<String> = std::iter::once(none.to_string())
        .chain(st.table.iter().map(|(c, x)| format!("{c}  {x}")))
        .collect();
    let items: Vec<&str> = labels.iter().map(String::as_str).collect();
    let cur = match &st.shown {
        Shown::None => 0,
        Shown::Same(c) => st.table.iter().position(|k| &k.0 == c).map_or(usize::MAX, |i| i + 1),
        Shown::Varies => usize::MAX,
    };
    let mut sel = cur;
    let closed = match &st.shown {
        Shown::Varies => Some(t("keynote.varies")),
        // a code that is no longer in the table: shown as it is
        Shown::Same(c) if cur == usize::MAX => Some(c.as_str()),
        _ => None,
    };
    kit::props(ui, "sel.keynote", |ui| {
        kit::kv_dropdown_shown(ui, t("keynote.row"), "sel.keynote.pick", &mut sel, &items, closed);
    });
    if sel != cur && sel < items.len() {
        let code = sel.checked_sub(1).map(|i| st.table[i].0.clone());
        assign(ed, code.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Sel;

    fn two_walls() -> (Editor, i64, i64) {
        let mut e = Editor::new_in_memory().unwrap();
        crate::schedule::test_room(&mut e);
        let (a, b) = (e.walls[0].id, e.walls[1].id);
        e.run_op(OpFn(Arc::new(|m| m.set_keynote("09.21", Some("Gypsum board"))))).unwrap();
        e.run_op(OpFn(Arc::new(|m| m.set_keynote("03.30", Some("Cast in place"))))).unwrap();
        (e, a, b)
    }

    #[test]
    fn panel_shows_the_code_of_the_selected_wall() {
        let (mut e, a, _) = two_walls();
        e.selection = vec![Sel::Wall(a)];
        assert_eq!(read(&e).unwrap().shown, Shown::None);
        assert!(assign(&mut e, Some("09.21")));
        let st = read(&e).unwrap();
        assert_eq!(st.shown, Shown::Same("09.21".into()));
        assert_eq!(st.table.len(), 2);
    }

    #[test]
    fn multi_select_shows_common_or_varies_and_assigns_all_in_one_undo() {
        let (mut e, a, b) = two_walls();
        e.selection = vec![Sel::Wall(a), Sel::Wall(b)];
        assert!(assign(&mut e, Some("09.21")));
        assert_eq!(read(&e).unwrap().shown, Shown::Same("09.21".into()));
        e.selection = vec![Sel::Wall(a)];
        assert!(assign(&mut e, Some("03.30")));
        e.selection = vec![Sel::Wall(a), Sel::Wall(b)];
        let st = read(&e).unwrap();
        assert_eq!((st.shown, st.n), (Shown::Varies, 2));
        assert!(assign(&mut e, None));
        assert_eq!(read(&e).unwrap().shown, Shown::None);
        e.undo();
        assert_eq!(read(&e).unwrap().shown, Shown::Varies);
    }

    #[test]
    fn rooms_take_no_keynote() {
        let (mut e, ..) = two_walls();
        e.selection = vec![Sel::Room(1)];
        assert!(read(&e).is_none());
    }

    #[test]
    fn panel_draws_without_panic() {
        let (mut e, a, b) = two_walls();
        e.selection = vec![Sel::Wall(a), Sel::Wall(b)];
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| props(ui, &mut e, false));
        });
    }
}
