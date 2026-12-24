// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The notice for what one scene origin cannot serve: parts so far from it that the f32 scene
//! rounds them. The stored f64 values are not affected.

use crate::editor::Editor;
use crate::scene_origin::SceneOrigin;
use crate::shell::EditorApp;
use ddc_ui::notify::Level;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Largest step of 3D positions that goes without a notice, metres.
const MAX_STEP: f64 = 0.001;

thread_local! {
    static SHOWN: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

/// Farthest |x| or |y| of the model from its scene origin, all storeys, metres.
fn farthest(ed: &Editor) -> f64 {
    let o = ed.plan_origin;
    crate::scene_origin::plan_bounds(&ed.model).map_or(0.0, |[lo, hi]| {
        [hi[0] - o.x, o.x - lo[0], hi[1] - o.y, o.y - lo[1]].into_iter().fold(0.0, f64::max)
    })
}

/// The same for what the window draws beside the model: underlays of all levels and links.
fn placed(a: &EditorApp) -> f64 {
    let o = a.ed.plan_origin;
    a.plan
        .drawings
        .list
        .iter()
        .filter_map(|d| d.fit_bbox())
        .flat_map(|(lo, hi)| [lo, hi])
        .fold(a.links.farthest([o.x, o.y]), |d, p| d.max((p.x - o.x).abs()).max((p.y - o.y).abs()))
}

/// Point clouds, by one point of each.
fn scanned(o: SceneOrigin) -> f64 {
    crate::pointcloud::clouds()
        .iter()
        .filter(|e| e.r.visible)
        .filter_map(|e| {
            let c = &e.data.cloud;
            let p = c.pos.first()?;
            Some(e.r.place(std::array::from_fn(|k| c.origin[k] + f64::from(p[k]))))
        })
        .fold(0.0_f64, |d, p| d.max((p[0] - o.x).abs()).max((p[1] - o.y).abs()))
}

/// Gap between neighbouring f32 values at distance `d`, metres.
fn step(d: f64) -> f64 {
    let f = d as f32;
    f64::from(f32::from_bits(f.to_bits() + 1) - f)
}

fn note(d: f64, lang: ddc_ui::i18n::Lang) -> Option<String> {
    let s = step(d);
    (d.is_finite() && s > MAX_STEP).then(|| {
        let km = format!("{:.0}", d / 1000.0);
        let mm = format!("{:.0}", s * 1000.0);
        crate::tr_in(lang, "far_origin.note", &[("km", &km), ("mm", &mm)])
    })
}

/// The notice for the model in `lang`, or `None` while 3D positions are fine to a millimetre.
pub fn text(ed: &Editor, lang: ddc_ui::i18n::Lang) -> Option<String> {
    note(farthest(ed), lang)
}

/// Whether this project file has not had the notice yet. A project without a file is new.
fn first(file: Option<&Path>) -> bool {
    file.is_none_or(|p| SHOWN.with(|s| s.borrow_mut().insert(p.to_path_buf())))
}

/// [`text`], once per project file.
pub fn once(ed: &Editor, file: Option<&Path>, lang: ddc_ui::i18n::Lang) -> Option<String> {
    let note = text(ed, lang)?;
    first(file).then_some(note)
}

fn toast(a: &mut EditorApp, d: f64) {
    if let Some(note) = note(d, a.sh.cat.lang) {
        if first(a.ed.project.path()) {
            a.sh.toasts.push(Level::Warning, note, None);
        }
    }
}

/// Another model was put in. Point clouds still listed belong to the previous one.
pub(crate) fn swapped(a: &mut EditorApp) {
    let d = farthest(&a.ed).max(placed(a));
    toast(a, d);
}

/// Something came into the open project: an import, a link, an underlay, a point cloud.
pub(crate) fn arrived(a: &mut EditorApp) {
    let d = farthest(&a.ed).max(placed(a)).max(scanned(a.ed.plan_origin));
    toast(a, d);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{LayerSpec, WallSpec};
    use ddc_ui::i18n::Lang;

    fn wall_at(off: f64) -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = [LayerSpec {
            material: "c".into(),
            thickness: 0.2,
        }];
        let wall_type = ed.model.add_wall_type("W far", &layer).unwrap();
        let level = ed.level;
        // the opposite wall keeps the scene origin at zero
        for (a, b) in [((off, off), (off + 5.0, off)), ((-off, -off), (-off - 5.0, -off)), ((0.0, 0.0), (5.0, 0.0))] {
            ed.model
                .add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
                .unwrap();
        }
        ed.reload().unwrap();
        ed
    }

    #[test]
    fn a_model_at_the_origin_gets_no_notice() {
        assert_eq!(once(&wall_at(0.0), None, Lang::En), None);
    }

    #[test]
    fn a_model_5000_km_out_gets_one_notice_with_the_true_numbers() {
        let ed = wall_at(5_000_000.0);
        let file = Path::new("far-origin-once.ddc");
        let note = once(&ed, Some(file), Lang::En).expect("a notice");
        assert!(
            note.contains("5000 km") && note.contains("500 mm"),
            "{note}"
        );
        assert_eq!(once(&ed, Some(file), Lang::En), None);
    }
}
