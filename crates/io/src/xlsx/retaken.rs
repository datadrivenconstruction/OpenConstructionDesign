// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A row of a book names its element by number, and the number of a deleted last row goes to the
//! next new one. The export notes which element held each number (`gid_gen`); a row whose number
//! has passed on is not applied, and nothing is deleted for it.

use std::collections::HashMap;

use calamine::Data;
use ddc_model::Model;

use super::baseline::BVal;
use super::*;

/// The key of the note in the baseline: `table:generation`. Older builds pass over it.
pub(crate) const KEY: &str = "#gen";

/// (table, id) to generation; a number never given out again has no entry.
pub(crate) type Gens = HashMap<(String, i64), i64>;

pub(crate) fn gens(model: &Model) -> Result<Gens, String> {
    let err = |e: rusqlite::Error| e.to_string();
    let mut st = model.sql().prepare("SELECT tbl, id, gen FROM gid_gen WHERE gen<>0").map_err(err)?;
    let rows = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?))).map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

/// The model table of a fixed sheet; family sheets bring their own.
pub(crate) fn table(sheet: &str) -> Option<&'static str> {
    Some(match sheet {
        LEVELS => "level",
        TYPES => "wall_type",
        WALLS => "wall",
        OPENINGS => "opening",
        ROOMS => "room",
        SLABS => "slab",
        CURTAINS => "curtain_wall",
        COLUMNS => "col",
        BEAMS => "beam",
        ROOFS => "roof",
        CEILINGS => "ceiling",
        SLAB_TYPES => "slab_type",
        MEMBER_TYPES => "member_type",
        SOLIDS => "solid",
        MESHES => "mesh",
        _ => return None,
    })
}

/// Why the row of `id` is not the element the export wrote; None when it is, or when the element
/// is gone (the import says that itself).
pub(crate) fn why(table: &str, id: i64, note: Option<&BVal>, now: &Gens) -> Option<String> {
    let cur = now.get(&(table.to_string(), id)).copied().unwrap_or(0);
    if cur < 0 {
        return None;
    }
    match note {
        Some(BVal::S(s)) => {
            let was: i64 = s.rsplit_once(':')?.1.parse().ok()?;
            (was != cur).then(|| {
                format!("{table} {id} is not the element this row was exported from (its number went to a new one); row ignored")
            })
        }
        // a book of an older version: it cannot tell which holder of the number it means
        _ => (cur > 0).then(|| {
            format!("{table} {id}: this number has been given to more than one element and the workbook cannot tell which; export again")
        }),
    }
}

/// The id cell of a row.
pub(crate) fn cell_id(d: &Data) -> Option<i64> {
    match d {
        Data::Float(f) if f.fract() == 0.0 => Some(*f as i64),
        Data::Int(i) => Some(*i),
        Data::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use calamine::Data;
    use ddc_model::{LayerSpec, Model, WallSpec};

    use super::super::tests::{col, edit, set, tmp};
    use super::super::{export_xlsx, import_xlsx_with, ImportOptions, BASELINE, LAYERS, MATERIALS, WALLS};

    fn spec(m: &Model, y: f64) -> WallSpec {
        let one = |sql: &str| m.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        WallSpec {
            a: (0.0, y),
            b: (5.0, y),
            level: one("SELECT id FROM level"),
            base_offset: 0.0,
            height: 3.0,
            wall_type: one("SELECT id FROM wall_type"),
            offset0: None,
        }
    }

    /// Two walls, and the number of the last.
    fn model() -> (Model, i64) {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("L1", 0.0).unwrap();
        m.add_wall_type("ext", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        m.add_wall(&spec(&m, 0.0)).unwrap();
        let last = m.add_wall(&spec(&m, 4.0)).unwrap();
        (m, last)
    }

    /// The last wall deleted and drawn again, alike in everything.
    fn twin(m: &mut Model, last: i64) {
        m.delete_wall(last).unwrap();
        assert_eq!(m.add_wall(&spec(m, 4.0)).unwrap(), last, "the number is given out again");
    }

    fn height(m: &Model, id: i64) -> f64 {
        m.sql().query_row("SELECT height FROM wall WHERE id=?1", [id], |r| r.get(0)).unwrap()
    }

    fn walls(m: &Model) -> i64 {
        m.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
    }

    /// Export with the height of wall `id` changed to 4; `old`: as an older version wrote it.
    fn book(m: &Model, id: i64, name: &str, old: bool) -> std::path::PathBuf {
        let (p, q) = (tmp(&format!("retaken_{name}_a")), tmp(&format!("retaken_{name}_b")));
        export_xlsx(m, &p).unwrap();
        edit(&p, &q, |sheet, g| {
            if sheet == WALLS {
                let c = col(g, "id");
                let row = g.iter().position(|r| super::cell_id(&r[c]) == Some(id)).unwrap();
                set(g, row, "height [m]", Data::Float(4.0));
            }
            if sheet == BASELINE && old {
                for d in g.iter_mut().flatten() {
                    if matches!(d, Data::String(s) if s == super::KEY || s.starts_with("wall:")) {
                        *d = Data::Empty;
                    }
                }
            }
        });
        q
    }

    const APPLY: ImportOptions = ImportOptions { apply: true, delete_missing: false, new_params: false };

    #[test]
    fn a_row_is_not_written_into_the_element_that_took_its_number() {
        for old in [false, true] {
            let (mut m, last) = model();
            let q = book(&m, last, if old { "old" } else { "new" }, old);
            twin(&mut m, last);
            let rep = import_xlsx_with(&mut m, &q, APPLY).unwrap();
            assert_eq!(height(&m, last), 3.0, "old book {old}");
            assert!(rep.ignored.iter().any(|i| i.id == Some(last) && i.reason.contains("number")), "{:?}", rep.ignored);
            // the twin and its deletion undone: the row means its element again
            m.undo().unwrap();
            m.undo().unwrap();
            import_xlsx_with(&mut m, &q, APPLY).unwrap();
            assert_eq!(height(&m, last), 4.0, "old book {old}");
        }
    }

    #[test]
    fn a_removed_row_does_not_delete_the_element_that_took_its_number() {
        let (mut m, last) = model();
        let (p, q) = (tmp("retaken_gone_a"), tmp("retaken_gone_b"));
        export_xlsx(&m, &p).unwrap();
        edit(&p, &q, |sheet, g| {
            if sheet == WALLS {
                let c = col(g, "id");
                g.retain(|r| r.get(c).and_then(super::cell_id) != Some(last));
            }
        });
        twin(&mut m, last);
        let delete = ImportOptions { delete_missing: true, ..APPLY };
        import_xlsx_with(&mut m, &q, delete).unwrap();
        assert_eq!(walls(&m), 2);
    }

    /// Layer sheets name their type by number; materials have no generation, only a name.
    #[test]
    fn a_layer_row_is_not_written_into_the_type_that_took_its_number() {
        let (mut m, _) = model();
        let thin = [LayerSpec { material: "brick".into(), thickness: 0.1 }];
        let spare = m.add_wall_type("spare", &thin).unwrap();
        let (p, q) = (tmp("retaken_layer_a"), tmp("retaken_layer_b"));
        export_xlsx(&m, &p).unwrap();
        edit(&p, &q, |sheet, g| {
            if sheet == LAYERS {
                let c = col(g, "type_id");
                let row = g.iter().position(|r| super::cell_id(&r[c]) == Some(spare)).unwrap();
                set(g, row, "thickness [m]", Data::Float(0.5));
            }
        });
        m.delete_wall_type(spare).unwrap();
        assert_eq!(m.add_wall_type("other", &thin).unwrap(), spare, "the number is given out again");
        let rep = import_xlsx_with(&mut m, &q, APPLY).unwrap();
        let sql = "SELECT thickness FROM wall_type_layer WHERE wtype=?1";
        let now: f64 = m.sql().query_row(sql, [spare], |r| r.get(0)).unwrap();
        assert!((now - 0.1).abs() < 1e-9, "{now}");
        assert!(rep.ignored.iter().any(|i| i.sheet == LAYERS && i.reason.contains("number")), "{:?}", rep.ignored);
    }

    #[test]
    fn a_material_row_whose_name_changed_asks_before_it_writes() {
        let mut m = Model::open(":memory:").unwrap();
        let spec = ddc_model::material_defaults("alpha");
        let id = m.add_material(&spec).unwrap();
        let (p, q) = (tmp("retaken_mat_a"), tmp("retaken_mat_b"));
        export_xlsx(&m, &p).unwrap();
        edit(&p, &q, |sheet, g| {
            if sheet == MATERIALS {
                let c = col(g, "id");
                let row = g.iter().position(|r| super::cell_id(&r[c]) == Some(id)).unwrap();
                set(g, row, "density [kg/m3]", Data::Float(999.0));
            }
        });
        m.delete_material("alpha").unwrap();
        let other = ddc_model::MaterialSpec { name: "beta".into(), ..spec.clone() };
        assert_eq!(m.add_material(&other).unwrap(), id, "the number is given out again");
        let rep = import_xlsx_with(&mut m, &q, APPLY).unwrap();
        let now = m.material_rows().unwrap().into_iter().find(|r| r.id == id).unwrap().spec;
        assert_eq!(now.density, spec.density);
        assert!(rep.conflicts.iter().any(|c| c.sheet == MATERIALS), "{:?}", rep.conflicts);
    }
}
