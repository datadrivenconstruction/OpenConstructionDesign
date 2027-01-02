// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The notice for a model far from the origin: the 3D scene holds world coordinates in f32,
//! so there they are rounded. The stored f64 values are not affected.

use crate::editor::Editor;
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

/// Plan coordinates of every storey, by table.
const COLUMNS: [(&str, &str); 22] = [
    ("wall", "ax,ay,bx,by"),
    ("curtain_wall", "ax,ay,bx,by"),
    ("beam", "ax,ay,bx,by"),
    ("brace", "ax,ay,bx,by"),
    ("truss", "ax,ay,bx,by"),
    ("grid", "ax,ay,bx,by"),
    ("strip_footing", "ax,ay,bx,by"),
    ("col", "x,y"),
    ("comp", "x,y"),
    ("stair", "x,y"),
    ("iso_footing", "x,y"),
    ("topo_point", "x,y"),
    ("slab_vertex", "x,y"),
    ("ceiling_vertex", "x,y"),
    ("roof_vertex", "x,y"),
    ("railing_vertex", "x,y"),
    ("shaft_vertex", "x,y"),
    ("beam_system_vertex", "x,y"),
    ("raft_vertex", "x,y"),
    ("room", "px,py"),
    ("comp_qty", "x0,y0,x1,y1"),
    ("solid_qty", "x0,y0,x1,y1"),
];

/// Largest |x| or |y| of the model, all storeys, metres.
fn farthest(ed: &Editor) -> f64 {
    let db = ed.model.sql();
    let mut d = 0.0_f64;
    for (table, columns) in COLUMNS {
        let abs: Vec<String> = columns.split(',').map(|c| format!("ABS({c})")).collect();
        let sql = format!("SELECT MAX(MAX({})) FROM {table}", abs.join(","));
        if let Ok(Some(v)) = db.query_row(&sql, [], |r| r.get::<_, Option<f64>>(0)) {
            d = d.max(v);
        }
    }
    // pipe and duct runs: "x y z;x y z"
    if let Ok(mut st) = db.prepare("SELECT points FROM mep_run") {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
            for points in rows.flatten() {
                for p in points.split(';') {
                    let xy = p.split_whitespace().take(2);
                    d = xy.filter_map(ddc_model::parse_invariant).fold(d, |d, v| d.max(v.abs()));
                }
            }
        };
    }
    // imported meshes: the first vertex is enough, a body is small beside such a distance
    if let Ok(mut st) = db.prepare("SELECT substr(positions, 1, 16) FROM mesh") {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, Vec<u8>>(0)) {
            for blob in rows.flatten() {
                for v in blob.chunks_exact(8) {
                    let mut b = [0u8; 8];
                    b.copy_from_slice(v);
                    d = d.max(f64::from_le_bytes(b).abs());
                }
            }
        };
    }
    d
}

/// The same for what the window draws beside the model: underlays of all levels and links.
fn placed(a: &EditorApp) -> f64 {
    a.plan
        .drawings
        .list
        .iter()
        .filter_map(|d| d.fit_bbox())
        .flat_map(|(lo, hi)| [lo, hi])
        .fold(a.links.farthest(), |d, p| d.max(p.x.abs()).max(p.y.abs()))
}

/// Point clouds, by one point of each.
fn scanned() -> f64 {
    crate::pointcloud::clouds()
        .iter()
        .filter(|e| e.r.visible)
        .filter_map(|e| {
            let c = &e.data.cloud;
            let p = c.pos.first()?;
            Some(e.r.place(std::array::from_fn(|k| c.origin[k] + f64::from(p[k]))))
        })
        .fold(0.0_f64, |d, p| d.max(p[0].abs()).max(p[1].abs()))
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
    let d = farthest(&a.ed).max(placed(a)).max(scanned());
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

    #[test]
    fn the_notice_says_what_an_import_keeps_of_the_map_position() {
        let note = note(5_000_000.0, Lang::En).expect("a notice");
        assert!(note.contains("move the model near zero") && note.contains("(IfcMapConversion)"), "{note}");
    }
}
