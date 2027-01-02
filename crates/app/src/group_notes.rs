// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a step did around the instances of a group: a change that reached all of them, with "Make
//! this one its own group", and an element placed beside the group, with "Add to the group".

use crate::clip_tools::{self, Items};
use crate::shell::EditorApp;
use crate::status::Severity;
use ddc_model::{HostedTop, Model};
use ddc_ui::notify::Level;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Commands of the toast buttons; the shell runs [`fire`] for them.
pub const OWN: &str = "group_note.own";
pub const TAKE_IN: &str = "group_note.take_in";

/// An element beside instance `inst`, and which holder of its number it is.
#[derive(Clone)]
struct Beside {
    inst: i64,
    item: (String, i64),
    holder: i64,
}

#[derive(Default)]
struct Notes {
    /// The model the rest speaks of.
    model: Option<u64>,
    top: HostedTop,
    /// The newest step seen: undo and redo bring none above it.
    last: u64,
    carried: Option<u64>,
    beside: Vec<Beside>,
}

thread_local! {
    static NOTES: RefCell<Notes> = RefCell::new(Notes::default());
}

fn with<T>(f: impl FnOnce(&mut Notes) -> T) -> T {
    NOTES.with(|n| f(&mut n.borrow_mut()))
}

fn close(a: &mut EditorApp, cmd: &str) {
    a.sh.toasts.live.retain(|t| t.command.as_deref() != Some(cmd));
}

/// Still the same element, and still in no group.
fn stands(m: &Model, b: &Beside) -> bool {
    let (table, id) = (b.item.0.as_str(), b.item.1);
    let there = m.sql().query_row(&format!("SELECT EXISTS(SELECT 1 FROM \"{table}\" WHERE id=?1)"), [id], |r| r.get(0));
    there.unwrap_or(false)
        && m.id_generation(table, id).ok() == Some(b.holder)
        && matches!(m.group_of(table, id), Ok(None))
        && m.group_members(b.inst).is_ok_and(|v| !v.is_empty())
}

/// Every frame; `moved`: the model changed since the last one.
pub fn after_change(a: &mut EditorApp, moved: bool) {
    let model = Some(a.ed.project.model_no());
    let known = with(|n| n.model == model);
    if known && !moved {
        return;
    }
    let entry = a.ed.top_entry().unwrap_or(0);
    let top = a.ed.model.hosted_top().unwrap_or_default();
    let evened = std::mem::take(&mut a.ed.evened);
    if !known {
        with(|n| *n = Notes { model, top, last: entry, ..Notes::default() });
        close(a, OWN);
        close(a, TAKE_IN);
        return;
    }
    let (was, last) = with(|n| {
        let seen = (n.top, n.last);
        (n.top, n.last) = (top, entry.max(n.last));
        seen
    });
    if with(|n| n.carried.take_if(|c| *c != entry).is_some()) {
        close(a, OWN);
    }
    let mut left = with(|n| std::mem::take(&mut n.beside));
    left.retain(|b| stands(&a.ed.model, b));
    if left.is_empty() {
        close(a, TAKE_IN);
    }
    with(|n| n.beside = left);
    if entry <= last {
        return;
    }
    let names: Vec<&str> = evened.iter().filter(|e| !e.own).map(|e| e.group.as_str()).collect();
    if !names.is_empty() {
        let text = crate::tr("clip.instance_carried", &[("name", &names.join(", "))]);
        if a.ed.can_own(entry) {
            with(|n| n.carried = Some(entry));
            a.sh.toasts.push_cmd(Level::Info, text, crate::tr("clip.instance_own", &[]), OWN);
        } else {
            a.sh.toasts.push(Level::Info, text, None);
        }
    }
    // what is put on the instance under edit joins it at the end of the edit
    let edited = a.ed.model.edited_group();
    let put = a.ed.model.put_on_members(&was).unwrap_or_default();
    let put = put.into_iter().filter(|p| Some(p.0) != edited).map(|(inst, table, id)| (inst, (table, id))).collect();
    offer(a, put, "clip.beside_group");
}

/// Names elements beside a group and offers to add them; `key` says how they came there.
pub(crate) fn offer(a: &mut EditorApp, put: Vec<(i64, (String, i64))>, key: &str) {
    if put.is_empty() {
        return;
    }
    let text = crate::tr(key, &[("n", &put.len().to_string())]);
    let beside = put.into_iter().map(|(inst, item)| {
        let holder = a.ed.model.id_generation(&item.0, item.1).unwrap_or(-1);
        Beside { inst, item, holder }
    });
    let beside: Vec<Beside> = beside.collect();
    with(|n| n.beside = beside);
    close(a, TAKE_IN);
    a.sh.toasts.push_cmd(Level::Warning, text, crate::tr("clip.take_in", &[]), TAKE_IN);
}

/// A toast button.
pub fn fire(a: &mut EditorApp, cmd: &str) {
    if cmd == OWN {
        own(a);
    } else {
        take_in(a);
    }
}

fn own(a: &mut EditorApp) {
    let Some(entry) = with(|n| n.carried.take()) else { return };
    close(a, OWN);
    let Some(done) = a.ed.own_group_step(entry) else { return };
    let names: Vec<&str> = done.iter().filter(|e| e.own).map(|e| e.group.as_str()).collect();
    a.ed.say(Severity::Info, crate::tr("clip.instance_owned", &[("name", &names.join(", "))]));
}

fn take_in(a: &mut EditorApp) {
    if clip_tools::group_editing() {
        a.ed.say(Severity::Refusal, crate::tr("clip.already_editing", &[]));
        return;
    }
    let mut of: BTreeMap<i64, Items> = BTreeMap::new();
    for b in with(|n| std::mem::take(&mut n.beside)) {
        if stands(&a.ed.model, &b) {
            of.entry(b.inst).or_default().push(b.item);
        }
    }
    close(a, TAKE_IN);
    if of.is_empty() {
        return;
    }
    clip_tools::run(&mut a.ed, "clip.group_updated", move |m| {
        for (inst, add) in &of {
            let apart: Items = m.loose_hosted(*inst)?.into_iter().filter(|x| !add.contains(x)).collect();
            m.group_finish_edit(*inst, &clip_tools::refs(add), &clip_tools::refs(&apart))?;
        }
        Ok(())
    });
}

#[cfg(test)]
#[path = "group_notes_tests.rs"]
mod tests;
