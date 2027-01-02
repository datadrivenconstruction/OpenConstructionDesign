// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The layers a type window holds, outlined over the model before Apply. Nothing is written, so
//! a save, an autosave or an export meanwhile holds the old state.
//!
//! Only the shown level, at most [`MOST`] elements, those in the plan's view first. Joins are not
//! solved here. Cost: one pass over the level's walls when the draft, the model or the view
//! changes, then one band per shown wall and layer.
use crate::editor::Editor;
use crate::interact::Prim;
use ddc_geom::{v3, V2};
use ddc_model::wall_offset0_or_centred;
use std::cell::{Cell, RefCell};

/// Elements outlined at once.
pub(crate) const MOST: usize = 400;

/// The two windows that edit layers.
#[derive(Clone, Copy)]
pub(crate) enum Slot {
    Editor,
    Dialog,
}

/// Which type, with which thicknesses, is drawn over which model and view.
type Key = (i64, Vec<f64>, u64, (u64, u64), i64, [V2; 2]);

#[derive(Default)]
struct Shown {
    key: Option<Key>,
    prims: Vec<Prim>,
    of: usize,
    elements: usize,
}

thread_local! {
    static SHOWN: RefCell<[Shown; 2]> = Default::default();
    static SEEN: Cell<[V2; 2]> = Cell::new([V2::default(); 2]);
}

/// The part of the model the plan shows: two opposite corners.
pub(crate) fn seen(a: V2, b: V2) {
    SEEN.with(|s| s.set([a, b]));
}

pub(crate) fn prims() -> Vec<Prim> {
    SHOWN.with(|s| s.borrow().iter().flat_map(|x| x.prims.iter().cloned()).collect())
}

pub(crate) fn len() -> usize {
    SHOWN.with(|s| s.borrow().iter().map(|x| x.prims.len()).sum())
}

pub(crate) fn clear(slot: Slot) -> bool {
    SHOWN.with(|s| {
        let old = std::mem::take(&mut s.borrow_mut()[slot as usize]);
        !old.prims.is_empty()
    })
}

/// Shown and placed elements, when the preview leaves some out.
pub(crate) fn limited(slot: Slot) -> Option<(usize, usize)> {
    SHOWN.with(|s| {
        let x = &s.borrow()[slot as usize];
        (x.key.is_some() && x.elements < x.of).then_some((x.elements, x.of))
    })
}

fn count(ed: &Editor, table: &str, column: &str, id: i64) -> usize {
    let sql = format!("SELECT count(*) FROM {table} WHERE {column}=?1");
    ed.model.sql().query_row(&sql, [id], |r| r.get::<_, i64>(0)).map_or(0, |n| n as usize)
}

/// Stores what `make` draws for `key`; true when the picture changed.
fn keep(slot: Slot, key: Key, make: impl FnOnce() -> (Vec<Prim>, usize, usize)) -> bool {
    if SHOWN.with(|s| s.borrow()[slot as usize].key.as_ref() == Some(&key)) {
        return false;
    }
    let (prims, elements, of) = make();
    SHOWN.with(|s| s.borrow_mut()[slot as usize] = Shown { key: Some(key), prims, of, elements });
    true
}

/// Walls of `wtype` with layers of `thick`, the first on the right face. `moved` gives the
/// offset Apply would store for a wall; `tag` tells apart the ways it may move.
pub(crate) fn walls(
    ed: &Editor,
    slot: Slot,
    wtype: i64,
    thick: &[f64],
    tag: u64,
    moved: impl Fn(Option<f64>) -> Option<f64>,
) -> bool {
    let rect = SEEN.with(Cell::get);
    let key: Key = (wtype, thick.to_vec(), tag, ed.cache_key(), ed.level, rect);
    keep(slot, key, || {
        let total: f64 = thick.iter().sum();
        let (lo, hi) = (rect[0], rect[1]);
        let outside = |a: V2, b: V2| {
            a.x.max(b.x) < lo.x.min(hi.x)
                || a.x.min(b.x) > lo.x.max(hi.x)
                || a.y.max(b.y) < lo.y.min(hi.y)
                || a.y.min(b.y) > lo.y.max(hi.y)
        };
        let mut shown: Vec<_> = ed.walls.iter().filter(|w| w.wall_type == wtype).collect();
        shown.sort_by_key(|w| outside(w.a, w.b));
        shown.truncate(MOST);
        let mut prims = vec![];
        for w in &shown {
            let z = ed.elevation + w.base_offset;
            let mut at = wall_offset0_or_centred(moved(w.offset0), total);
            for &t in thick.iter().filter(|t| **t > 0.0) {
                prims.push(Prim::Band {
                    axis: [v3(w.a.x, w.a.y, z), v3(w.b.x, w.b.y, z)],
                    bulge: w.bulge,
                    width: t,
                    height: w.height,
                    justify: (at + t / 2.0) / t,
                });
                at += t;
            }
        }
        (prims, shown.len(), count(ed, "wall", "wtype", wtype))
    })
}

/// Floors of `stype` with layers of `thick`, the first on top.
pub(crate) fn slabs(ed: &Editor, slot: Slot, stype: i64, thick: &[f64]) -> bool {
    let key: Key = (stype, thick.to_vec(), 2, ed.cache_key(), ed.level, Default::default());
    keep(slot, key, || {
        let mut ids = std::collections::HashSet::new();
        if let Ok(mut st) = ed.model.sql().prepare("SELECT id FROM slab WHERE stype=?1") {
            if let Ok(rows) = st.query_map([stype], |r| r.get::<_, i64>(0)) {
                ids.extend(rows.flatten());
            }
        }
        let shown: Vec<_> = ed.slabs.iter().filter(|s| ids.contains(&s.id)).take(MOST).collect();
        let mut prims = vec![];
        for s in &shown {
            let Some(ring) = s.rings.first() else { continue };
            let mut top = ed.elevation + s.top;
            for &t in thick.iter().filter(|t| **t > 0.0) {
                prims.push(Prim::Prism { ring: ring.clone(), z0: top - t, z1: top });
                top -= t;
            }
        }
        (prims, shown.len(), count(ed, "slab", "stype", stype))
    })
}

/// What the window says while it holds unsaved layers.
pub(crate) fn note(ui: &mut egui::Ui, th: &ddc_ui::Theme, ru: bool, slot: Slot) {
    if !SHOWN.with(|s| s.borrow()[slot as usize].of > 0) {
        return;
    }
    let small = |ui: &mut egui::Ui, text: String| {
        let font = th.font(ddc_ui::theme::Role::Caption);
        ui.label(egui::RichText::new(text).font(font).color(th.c("text.secondary")));
    };
    small(ui, crate::tr_lang(ru, "type_layers.draft_note", &[]));
    if let Some((n, of)) = limited(slot) {
        let (n, of) = (n.to_string(), of.to_string());
        small(ui, crate::tr_lang(ru, "type_layers.draft_limit", &[("n", &n), ("of", &of)]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_outlines_every_layer_and_writes_nothing() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0)), ((0.0, 3.0), (6.0, 3.0))]);
        let wtype = ed.walls[0].wall_type;
        let (was, revision) = (ed.model.wall_type_layers_full(wtype).unwrap(), ed.revision);
        clear(Slot::Editor);
        assert!(walls(&ed, Slot::Editor, wtype, &[0.1, 0.2], 0, |off| off));
        assert_eq!(prims().len(), 4);
        assert!(!walls(&ed, Slot::Editor, wtype, &[0.1, 0.2], 0, |off| off), "drawn once");
        assert_eq!(limited(Slot::Editor), None);
        assert_eq!(ed.model.wall_type_layers_full(wtype).unwrap(), was);
        assert_eq!(ed.revision, revision);
        assert!(clear(Slot::Editor));
        assert!(prims().is_empty());
    }

    /// The layer window closes with OK and has no Apply.
    #[test]
    fn the_note_names_no_apply_button() {
        for &lang in ddc_ui::Lang::ALL {
            let cat = ddc_ui::Catalog::new(lang);
            let (note, apply) = (cat.t("type_layers.draft_note"), cat.t("type_dialog.typedial.apply"));
            assert!(!note.to_lowercase().contains(&apply.to_lowercase()), "{lang:?}: {note}");
        }
    }

    /// Run by hand after a release: `cargo test --release -p ddc-app a_draft_on_100k -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn a_draft_on_100k_walls() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let db = ed.model.sql();
        db.execute_batch("BEGIN; CREATE TEMP TABLE one AS SELECT * FROM wall").unwrap();
        for i in 1..100_000 {
            let (x, y) = ((i % 400) as f64 * 6.0, (i / 400) as f64 * 3.0);
            db.execute("UPDATE one SET id=id+1, ax=?1, ay=?2, bx=?1+4.0, by=?2", [x, y]).unwrap();
            db.execute("INSERT INTO wall SELECT * FROM one", []).unwrap();
        }
        db.execute_batch("COMMIT").unwrap();
        ed.reload().unwrap();
        let wtype = ed.walls[0].wall_type;
        let start = std::time::Instant::now();
        walls(&ed, Slot::Editor, wtype, &[0.1, 0.2, 0.05], 0, |off| off);
        let first = start.elapsed();
        let start = std::time::Instant::now();
        let n = prims().len();
        println!("first {first:?}, each frame {:?} for {n} bands, {:?}", start.elapsed(), limited(Slot::Editor));
    }
}
