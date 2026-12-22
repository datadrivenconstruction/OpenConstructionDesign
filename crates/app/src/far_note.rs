// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The notice for a model far from the origin: the 3D scene holds world coordinates in f32,
//! so there they are rounded. The stored f64 values are not affected.

use crate::editor::Editor;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Largest step of 3D positions that goes without a notice, metres.
const MAX_STEP: f64 = 0.001;

thread_local! {
    static SHOWN: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

/// Largest |x| or |y| of the open level's outlines and of all components, metres.
fn farthest(ed: &Editor) -> f64 {
    let outlines = ed
        .walls
        .iter()
        .flat_map(|w| [w.a, w.b])
        .chain(ed.curtain_lines.iter().flat_map(|l| [l.1, l.2]))
        .chain(
            ed.slabs
                .iter()
                .flat_map(|s| s.rings.first().cloned().unwrap_or_default()),
        )
        .chain(ed.bodies.iter().flat_map(|b| b.hull.iter().copied()))
        .chain(crate::solid_tools::plan_points(ed))
        .fold(0.0_f64, |d, p| d.max(p.x.abs()).max(p.y.abs()));
    let comps = ed
        .model
        .sql()
        .query_row(
            "SELECT MAX(MAX(ABS(x0), ABS(y0), ABS(x1), ABS(y1))) FROM comp_qty",
            [],
            |r| r.get::<_, Option<f64>>(0),
        )
        .ok()
        .flatten();
    comps.map_or(outlines, |c| outlines.max(c))
}

/// Gap between neighbouring f32 values at distance `d`, metres.
fn step(d: f64) -> f64 {
    let f = d as f32;
    f64::from(f32::from_bits(f.to_bits() + 1) - f)
}

/// The notice in `lang`, or `None` while 3D positions are fine to a millimetre.
pub fn text(ed: &Editor, lang: ddc_ui::i18n::Lang) -> Option<String> {
    let d = farthest(ed);
    let s = step(d);
    (d.is_finite() && s > MAX_STEP).then(|| {
        let km = format!("{:.0}", d / 1000.0);
        let mm = format!("{:.0}", s * 1000.0);
        crate::tr_in(lang, "far_origin.note", &[("km", &km), ("mm", &mm)])
    })
}

/// [`text`], once per project file. A project without a file yet (a fresh import) is new.
pub fn once(ed: &Editor, file: Option<&Path>, lang: ddc_ui::i18n::Lang) -> Option<String> {
    let note = text(ed, lang)?;
    let new = file.is_none_or(|p| SHOWN.with(|s| s.borrow_mut().insert(p.to_path_buf())));
    new.then_some(note)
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
        ed.model
            .add_wall(&WallSpec {
                a: (off, off),
                b: (off + 5.0, off),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type,
                offset0: None,
            })
            .unwrap();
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
