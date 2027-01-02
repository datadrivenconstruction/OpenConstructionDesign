// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A form changed and something made from it did not follow: one toast says how many and
//! offers "Select".

use crate::shell::EditorApp;
use ddc_ui::notify::Level;
use std::cell::RefCell;
use std::collections::BTreeSet;

/// Command of the toast button; the shell runs [`fire`] for it.
pub const CMD: &str = "mass.left_select";

type Item = (String, i64);

thread_local! {
    static SEEN: RefCell<BTreeSet<Item>> = const { RefCell::new(BTreeSet::new()) };
}

/// Those left behind since the last look; nothing for a change nobody made by hand.
fn fresh(now: &BTreeSet<Item>, seen: &BTreeSet<Item>, by_hand: bool) -> Vec<Item> {
    match by_hand {
        true => now.difference(seen).cloned().collect(),
        false => vec![],
    }
}

/// Called after the model changed.
pub fn after_change(a: &mut EditorApp) {
    let Ok(now) = a.ed.model.mass_left() else { return };
    let now: BTreeSet<Item> = now.into_iter().collect();
    // a model just opened has nothing to undo: what it holds was left before, not now
    let by_hand = a.ed.top_entry().is_some();
    let total = now.len().to_string();
    let new = SEEN.with(|s| {
        let new = fresh(&now, &s.borrow(), by_hand);
        *s.borrow_mut() = now;
        new
    });
    if new.is_empty() {
        return;
    }
    let text = crate::tr("status.mass.left_behind", &[("n", &total)]);
    let label = crate::tr("query.pal.select", &[]);
    a.sh.toasts.push_cmd(Level::Warning, text, label, CMD);
}

/// The toast button: selects what is left now, so an older toast is never out of date.
pub fn fire(a: &mut EditorApp) {
    let items = a.ed.model.mass_left().unwrap_or_default();
    let picked: Vec<_> = items.iter().filter_map(|(k, id)| crate::clip_tools::sel_of(k, *id)).collect();
    if !picked.is_empty() {
        a.ed.selection = picked;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_a_hand_edit_newly_left_is_offered() {
        let one: BTreeSet<Item> = [("wall".to_string(), 1)].into();
        let two: BTreeSet<Item> = [("wall".to_string(), 1), ("slab".to_string(), 2)].into();
        assert_eq!(fresh(&two, &one, true), vec![("slab".to_string(), 2)]);
        assert!(fresh(&two, &two, true).is_empty());
        assert!(fresh(&two, &one, false).is_empty());
    }
}
