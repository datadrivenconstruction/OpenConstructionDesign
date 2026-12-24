// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A kept version against the open model in 3D and plan: added and changed elements as tinted
//! shells, removed ones as dashed ghosts, built by the draft preview (`ai::preview`) and shown on
//! its comparison channel. Built in the background from copies; the open model is not touched.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ddc_model::{DiffKind, ElKey, Model, RowKind, VersionDiff};

use crate::ai::plan::ElemDiff;
use crate::ai::preview::{self, PreviewSet};
use crate::editor::Editor;

/// Change kinds in the order of the window's filter: added, changed, removed.
pub const KINDS: [RowKind; 3] = [RowKind::Created, RowKind::Changed, RowKind::Deleted];

pub fn row_kind(k: DiffKind) -> RowKind {
    match k {
        DiffKind::HereOnly => RowKind::Created,
        DiffKind::ThereOnly => RowKind::Deleted,
        DiffKind::Differs => RowKind::Changed,
    }
}

/// The comparison as draft rows: keys of this model, of the older one for removed elements.
pub fn elem_diffs(d: &VersionDiff) -> Vec<ElemDiff> {
    d.elements
        .iter()
        .map(|e| ElemDiff {
            key: (e.table.clone(), e.id),
            kind: row_kind(e.kind),
            item: None,
            level: e.spot.and_then(|s| s.level),
            label: String::new(),
            cells: vec![],
        })
        .collect()
}

fn editor_of(m: Model, origin: crate::scene_origin::SceneOrigin) -> Result<Editor, String> {
    let mut ed = Editor::new_in_memory().map_err(|e| e.to_string())?;
    ed.plan_origin = origin;
    ed.replace_model(m).map_err(|e| e.to_string())?;
    Ok(ed)
}

/// Shells and ghosts of `d` from copies of the open model file and the older version.
pub fn build(model_db: &Path, older: &Path, d: &VersionDiff, work: &Path, origin: crate::scene_origin::SceneOrigin) -> Result<PreviewSet, String> {
    std::fs::create_dir_all(work).map_err(|e| e.to_string())?;
    let now = Model::open_snapshot(model_db, &work.join("ghost-now.ddc")).map_err(|e| e.to_string())?;
    let was = Model::open_snapshot(older, &work.join("ghost-was.ddc")).map_err(|e| e.to_string())?;
    let (mut now, mut was) = (editor_of(now, origin)?, editor_of(was, origin)?);
    Ok(preview::build(&mut now, Some(&mut was), &elem_diffs(d)))
}

/// `set` with only the kinds `show` keeps (in [`KINDS`] order); a hidden change kind also gives
/// its live elements back to the views.
pub fn only(set: &PreviewSet, show: [bool; 3]) -> PreviewSet {
    let on = |k: RowKind| KINDS.iter().position(|x| *x == k).is_none_or(|i| show[i]);
    let mut out = set.again();
    out.meshes.retain(|m| on(m.kind));
    out.marks.retain(|m| on(m.kind));
    out.before_marks.retain(|m| on(m.kind));
    let off: HashMap<ElKey, RowKind> = set.kinds.iter().filter(|(_, k)| !on(**k)).map(|(a, b)| (a.clone(), *b)).collect();
    out.kinds.retain(|k, _| !off.contains_key(k));
    out.boxes.retain(|k, _| !off.contains_key(k));
    out.before_boxes.retain(|k, _| !off.contains_key(k));
    for key in off.keys() {
        let (sel, part) = preview::hide_of(key);
        if let Some(s) = sel {
            out.hide.remove(&s);
        }
        if let Some(p) = part {
            out.hide_parts.remove(&p);
        }
    }
    out
}

/// Shows `set` filtered by `show`, or ends the comparison's ghosts.
pub fn show(set: Option<&Arc<PreviewSet>>, show: [bool; 3], dark: bool) {
    preview::publish_compare(set.map(|s| Arc::new(only(s, show))), dark);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{LayerSpec, WallSpec};

    fn wall(m: &mut Model, y: f64, level: i64, t: i64) -> i64 {
        let spec = WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&spec).unwrap()
    }

    #[test]
    fn a_version_against_the_model_ghosts_the_removed_wall_and_shells_the_added_one() {
        let d = std::env::temp_dir().join(format!("ddc-diff-ghost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut m = Model::open(d.join("now.ddc").to_str().unwrap()).unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let t = m.add_wall_type("brick", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let gone = wall(&mut m, 0.0, level, t);
        let old = d.join("old.ddc");
        m.save_project_to(&old, &mut |_, _| Ok(())).unwrap();
        // added first: a new row after the removal would take the removed wall's id
        let added = wall(&mut m, 5.0, level, t);
        m.delete_wall(gone).unwrap();
        let copy = ddc_model::prepare_compare(&old, &d.join("cmp")).unwrap();
        let diff = m.compare_version(&copy).unwrap();
        let kinds: Vec<(i64, DiffKind)> = diff.elements.iter().filter(|e| e.table == "wall").map(|e| (e.id, e.kind)).collect();
        assert!(kinds.contains(&(added, DiffKind::HereOnly)) && kinds.contains(&(gone, DiffKind::ThereOnly)), "{kinds:?}");
        let set = build(Path::new(&m.db_path().unwrap()), &old, &diff, &d.join("g"), Default::default()).unwrap();
        let k = |id| set.kinds.get(&("wall".to_string(), id)).copied();
        assert_eq!((k(added), k(gone)), (Some(RowKind::Created), Some(RowKind::Deleted)));
        assert!(set.boxes.contains_key(&("wall".to_string(), gone)), "the removed wall has its ghost box");
        assert!(set.meshes.iter().any(|x| x.kind == RowKind::Created), "the added wall has its shell");
        // removed off: its ghost goes, the added shell stays
        let off = only(&set, [true, true, false]);
        assert!(!off.boxes.contains_key(&("wall".to_string(), gone)));
        assert!(off.meshes.iter().any(|x| x.kind == RowKind::Created));
        assert!(off.meshes.iter().all(|x| x.kind != RowKind::Deleted));
        assert_ne!(off.rev, set.rev, "a filtered set is drawn anew");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_comparison_channel_wins_over_the_draft_until_it_ends() {
        let mut set = PreviewSet::default();
        set.hide.insert(crate::editor::Sel::Wall(1));
        let set = Arc::new(set);
        preview::publish_compare(Some(set.clone()), false);
        preview::publish(None, false);
        assert!(preview::compare_shown() && preview::is_shown(), "the draft does not replace the comparison");
        preview::publish_compare(None, false);
        assert!(!preview::compare_shown() && !preview::is_shown());
    }
}
