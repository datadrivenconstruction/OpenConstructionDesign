// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_model::{LayerFn, LayerSpec, Model, OpeningSpec, SlabSpec, WallSpec};

use super::*;
#[cfg(feature = "link")]
use crate::elements_parquet::{collect, GeoMap};

fn layer(m: &str, t: f64) -> LayerSpec {
    LayerSpec {
        material: m.into(),
        thickness: t,
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn wall_model(with_door: bool) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("EG", 0.0).unwrap();
    let t = m
        .add_wall_type_with_roles(
            "ext",
            &[
                layer("plaster", 0.02),
                layer("brick", 0.2),
                layer("insulation", 0.1),
            ],
            &[Some(LayerFn::Finish1), Some(LayerFn::Structure), Some(LayerFn::Insulation)],
        )
        .unwrap();
    let w = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (5.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap();
    if with_door {
        m.add_opening(
            w,
            &OpeningSpec {
                along: 1.0,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
        )
        .unwrap();
    }
    m
}

#[test]
fn a_layered_wall_gives_one_row_per_layer_with_net_area_and_volume() {
    let mut m = wall_model(false);
    let l = collect_layers(&mut m).unwrap();
    let rows: Vec<&LayerRow> = l.iter().map(|x| &x.1).collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    for (r, (mat, t)) in rows
        .iter()
        .zip([("plaster", 0.02), ("brick", 0.2), ("insulation", 0.1)])
    {
        assert_eq!(r.material, mat);
        assert!(near(r.thickness_m, t));
        assert!(near(r.area_net_m2, 15.0), "{r:?}");
        assert!(near(r.volume_m3, 15.0 * t), "{r:?}");
    }
    assert_eq!(
        rows.iter().map(|r| r.layer_index).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(rows[1].function.as_deref(), Some("structure"));
    assert_eq!(rows[2].function.as_deref(), Some("insulation"));
    assert!(
        rows[1].mass_kg.is_some_and(|k| k > 0.0),
        "brick has a class density"
    );
}

fn word_and_source(m: &mut Model) -> Vec<(Option<String>, Option<String>)> {
    collect_layers(m).unwrap().into_iter().map(|(_, r)| (r.function, r.function_source)).collect()
}

fn pair(w: &str, src: &str) -> (Option<String>, Option<String>) {
    (Some(w.into()), Some(src.into()))
}

fn wall_of(specs: &[LayerSpec], roles: &[Option<LayerFn>]) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("EG", 0.0).unwrap();
    let wall_type = m.add_wall_type_with_roles("t", specs, roles).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    m.add_wall(&w).unwrap();
    m
}

#[test]
fn a_stored_role_beats_the_material_and_is_marked_stored() {
    let specs = [layer("concrete", 0.1), layer("brick", 0.1), layer("timber", 0.1), layer("brick", 0.1)];
    let roles = [Some(LayerFn::Insulation), Some(LayerFn::Membrane), Some(LayerFn::Substrate), Some(LayerFn::Finish2)];
    let mut m = wall_of(&specs, &roles);
    let want = [pair("insulation", "stored"), pair("membrane", "stored"), pair("other", "stored"), (None, None)];
    assert_eq!(word_and_source(&mut m), want);
    let json = collect_layers(&mut m).unwrap()[0].1.to_json();
    assert_eq!(json["function_source"], "stored");
}

#[test]
fn a_role_nobody_stored_is_guessed_and_marked_so() {
    let specs = [layer("brick", 0.2), layer("insulation", 0.1), layer("plaster", 0.02), layer("glass", 0.02), layer("xyz", 0.1)];
    let mut m = wall_of(&specs, &[]);
    let want = [pair("structure", "guessed"), pair("insulation", "guessed"), (None, None), (None, None), (None, None)];
    assert_eq!(word_and_source(&mut m), want);
    assert!(!has_table(&m, "wall_layer_flag"), "nothing was written for a type without roles");
}

#[test]
fn a_slab_role_is_guessed_and_marked_so() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("EG", 0.0).unwrap();
    let slab_type = m.add_slab_type("s", &[layer("concrete", 0.2), layer("xyz", 0.1)]).unwrap();
    let outer = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 5.0), (0.0, 5.0)];
    m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    assert_eq!(word_and_source(&mut m), [pair("structure", "guessed"), (None, None)]);
}

#[test]
fn a_kept_guess_is_not_exported_as_stored() {
    let mut m = wall_of(&[layer("concrete", 0.2)], &[Some(LayerFn::Insulation)]);
    assert_eq!(word_and_source(&mut m), [pair("insulation", "stored")]);
    m.sql().execute("UPDATE wall_layer_flag SET function=NULL, function_guess='structure'", []).unwrap();
    assert_eq!(word_and_source(&mut m), [pair("structure", "guessed")]);
}

#[test]
fn an_older_file_without_the_role_column_still_exports() {
    let mut m = wall_of(&[layer("brick", 0.2), layer("insulation", 0.1)], &[]);
    m.sql()
        .execute_batch(
            "CREATE TABLE wall_layer_flag(wtype INTEGER NOT NULL, pos INTEGER NOT NULL,              core INTEGER NOT NULL DEFAULT 0, priority INTEGER, PRIMARY KEY(wtype, pos));              INSERT INTO wall_layer_flag(wtype,pos,core) SELECT id, 1, 1 FROM wall_type;",
        )
        .unwrap();
    assert_eq!(word_and_source(&mut m), [pair("structure", "guessed"), pair("structure", "stored")]);
}

#[test]
fn a_door_opening_reduces_the_net_area_of_every_layer() {
    let mut m = wall_model(true);
    let l = collect_layers(&mut m).unwrap();
    assert_eq!(l.len(), 3);
    for (_, r) in &l {
        assert!(near(r.area_net_m2, 15.0 - 0.9 * 2.1), "{r:?}");
        assert!(near(r.volume_m3, r.area_net_m2 * r.thickness_m), "{r:?}");
    }
}

#[cfg(feature = "link")]
#[test]
fn slab_layers_are_rows_and_travel_in_the_element_props() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("EG", 0.0).unwrap();
    let st = m
        .add_slab_type("floor", &[layer("screed", 0.05), layer("concrete", 0.2)])
        .unwrap();
    m.add_slab(&SlabSpec {
        level: lv,
        slab_type: st,
        offset: 0.0,
        outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 5.0), (0.0, 5.0)],
        holes: vec![],
    })
    .unwrap();
    let l = collect_layers(&mut m).unwrap();
    assert_eq!(l.len(), 2);
    assert!(
        near(l[0].1.area_net_m2, 20.0) && near(l[0].1.volume_m3, 1.0),
        "{:?}",
        l[0]
    );
    assert!(near(l[1].1.volume_m3, 4.0), "{:?}", l[1]);
    assert_eq!(l[1].1.element_type, "Slab");
    let c = collect(&mut m, &GeoMap::new()).unwrap();
    let slab = c.rows.iter().find(|r| r.element_type == "Slab").unwrap();
    let props: serde_json::Value = serde_json::from_str(slab.props.as_deref().unwrap()).unwrap();
    let ls: serde_json::Value = serde_json::from_str(props[LAYERS_PROP].as_str().unwrap()).unwrap();
    assert_eq!(ls.as_array().unwrap().len(), 2);
    assert_eq!(ls[1]["material"], "concrete");
    // the element row itself keeps its contract columns and its thickest-layer material
    assert_eq!(slab.material.as_deref(), Some("concrete"));
}

#[test]
fn the_cost_map_picks_the_code_in_the_name_before_common_words() {
    let t = CostTable::builtin();
    // the words say brick, the code says plaster: the code wins
    let m = t.find(&["Brick wall 09.24.10"]).unwrap();
    assert_eq!((m.item.code.as_str(), m.by), ("09.24.10", MatchBy::Code));
    // a code in a later text still beats words of an earlier one
    let m = t.find(&["Brick wall", "ext 03.30.10"]).unwrap();
    assert_eq!((m.item.code.as_str(), m.by), ("03.30.10", MatchBy::Code));
    let m = t.find(&["Brick wall"]).unwrap();
    assert_eq!((m.item.unit.as_str(), m.by), ("m3", MatchBy::Words));
    assert_eq!(m.item.name, "Brick masonry");
    assert!(t.find(&["Zzz"]).is_none());
    // a code is a whole word, not a prefix of a longer number
    assert!(t.find(&["part 03.30.101"]).is_none());
}

#[test]
fn the_unit_of_the_item_picks_the_quantity() {
    assert_eq!(quantity_for_unit("m2", Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)), Some(1.0));
    assert_eq!(quantity_for_unit("m3", Some(1.0), Some(2.0), None, None, None), Some(2.0));
    assert_eq!(quantity_for_unit("kg", Some(1.0), Some(2.0), None, None, None), None);
    assert!(CostTable::parse("{\"version\":1,\"items\":[{\"code\":\"x\",\"name\":\"n\",\"unit\":\"ft\"}]}").is_err());
}

#[cfg(feature = "link")]
#[test]
fn layers_and_elements_carry_the_suggested_item_and_its_quantity() {
    let mut m = wall_model(false);
    let l = collect_layers(&mut m).unwrap();
    let plaster = &l[0].1;
    let c = plaster.cost.as_ref().unwrap();
    assert_eq!((c.code.as_str(), c.unit.as_str(), c.by.as_str()), ("09.24.10", "m2", "words"));
    assert!(near(c.qty.unwrap(), 15.0));
    let brick = l[1].1.cost.as_ref().unwrap();
    assert_eq!(brick.unit, "m3");
    assert!(near(brick.qty.unwrap(), l[1].1.volume_m3));
    // the element row of a wall's door carries no cost item
    let mut m = wall_model(true);
    let c = collect(&mut m, &GeoMap::new()).unwrap();
    let door = c.rows.iter().find(|r| r.element_type == "Door").unwrap();
    let p: serde_json::Value = serde_json::from_str(door.props.as_deref().unwrap()).unwrap();
    assert!(p.get("DDC_CostCode").is_none(), "{p}");
    assert!(p.get("DDC_CostUnit").is_none(), "{p}");
    assert!(p.get("DDC_CostQty").is_none(), "{p}");
}

#[test]
fn rates_give_an_offline_estimate_and_name_what_is_unpriced() {
    use ddc_model::MaterialRate;
    let mut m = wall_model(true);
    m.set_material_rate("brick", Some(&MaterialRate { value: 200.0, unit: "m3".into() })).unwrap();
    m.set_material_rate("plaster", Some(&MaterialRate { value: 12.0, unit: "m2".into() })).unwrap();
    // a rate per piece cannot price a layer: the material is listed, not silently zero
    m.set_material_rate("insulation", Some(&MaterialRate { value: 5.0, unit: "pcs".into() })).unwrap();
    let layers: Vec<LayerRow> = collect_layers_ro(&m).unwrap().into_iter().map(|x| x.1).collect();
    let e = estimate(&m, &layers).unwrap();
    assert_eq!(e.lines.len(), 2);
    let net = 15.0 - 0.9 * 2.1;
    assert!(near(e.lines[0].cost, net * 12.0), "{:?}", e.lines[0]);
    assert!(near(e.lines[1].cost, layers[1].volume_m3 * 200.0), "{:?}", e.lines[1]);
    assert!(near(e.total, e.lines[0].cost + e.lines[1].cost));
    assert_eq!(e.unpriced, ["insulation"]);
    // the gap carries its quantity and the total says it is partial
    assert!(!e.complete());
    assert_eq!(e.gaps.len(), 1);
    assert_eq!(e.gaps[0].reason, GapReason::UnitNotAvailable("pcs".into()));
    assert!(near(e.gaps[0].volume_m3, layers[2].volume_m3), "{:?}", e.gaps[0]);
    assert!(near(e.volume_m3, e.priced_volume_m3 + layers[2].volume_m3));
    assert!(e.priced_percent() < 100.0);
    let note = e.note("en").unwrap();
    assert!(note.contains("insulation") && note.contains("INCOMPLETE"), "{note}");
    assert!(near(e.by_storey_material()[&("EG".to_string(), "brick".to_string())], e.lines[1].cost));
}

#[test]
fn the_estimate_workbook_has_three_sheets_with_numbers_as_numbers() {
    use calamine::{open_workbook, Data, Reader, Xlsx};
    use ddc_model::MaterialRate;
    let mut m = wall_model(true);
    m.set_material_rate("brick", Some(&MaterialRate { value: 200.0, unit: "m3".into() })).unwrap();
    let dir = std::env::temp_dir().join(format!("ddc-est-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("estimate.xlsx");
    let est = write_estimate_xlsx(&m, &p).unwrap();
    let mut wb: Xlsx<_> = open_workbook(&p).unwrap();
    assert_eq!(wb.sheet_names(), ["Summary", "Quantities", "Layers"]);
    let layers = wb.worksheet_range("Layers").unwrap();
    assert_eq!(layers.height(), 4, "header and three layers");
    let area = layers.get((1, 8)).unwrap();
    assert!(matches!(area, Data::Float(x) if near(*x, 15.0 - 0.9 * 2.1)), "{area:?}");
    let cost = layers.get((2, 17)).unwrap();
    assert!(matches!(cost, Data::Float(x) if near(*x, est.total)), "{cost:?}");
    let q = wb.worksheet_range("Quantities").unwrap();
    assert!(matches!(q.get((1, 2)), Some(Data::Float(_))), "{:?}", q.get((1, 2)));
    let s = wb.worksheet_range("Summary").unwrap();
    assert_eq!(s.get((4, 0)).map(|d| d.to_string()).as_deref(), Some("Total cost"));
    assert!(matches!(s.get((4, 1)), Some(Data::Float(x)) if near(*x, est.total)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_layer_without_a_rate_shows_as_no_rate_and_flags_the_total() {
    use calamine::{open_workbook, Data, Reader, Xlsx};
    use ddc_model::MaterialRate;
    let mut m = wall_model(true);
    m.set_material_rate("brick", Some(&MaterialRate { value: 200.0, unit: "m3".into() })).unwrap();
    let dir = std::env::temp_dir().join(format!("ddc-est-gap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("estimate.xlsx");
    let est = write_estimate_xlsx(&m, &p).unwrap();
    assert!(!est.complete());
    assert_eq!(est.gaps.iter().map(|g| g.material.as_str()).collect::<Vec<_>>(), ["insulation", "plaster"]);
    assert!(est.gaps.iter().all(|g| g.reason == GapReason::NoRate && g.volume_m3 > 0.0 && g.area_m2 > 0.0));
    let mut wb: Xlsx<_> = open_workbook(&p).unwrap();
    let cell = |wb: &mut Xlsx<_>, sheet: &str, r: usize, c: usize| {
        wb.worksheet_range(sheet).unwrap().get((r, c)).map(|d| d.to_string()).unwrap_or_default()
    };
    // plaster is layer row 1, insulation row 3: the rate and cost cells say so, brick is a number
    for r in [1, 3] {
        assert_eq!(cell(&mut wb, "Layers", r, 15), "no rate");
        assert_eq!(cell(&mut wb, "Layers", r, 17), "no rate");
    }
    assert!(matches!(wb.worksheet_range("Layers").unwrap().get((2, 17)), Some(Data::Float(_))));
    // the total sits next to its warning, the status row and the share priced follow the old rows
    let sum = cell(&mut wb, "Summary", 4, 2);
    assert!(sum.contains("INCOMPLETE") && sum.contains("plaster") && sum.contains("insulation"), "{sum}");
    assert_eq!(cell(&mut wb, "Summary", 7, 0), "Estimate status");
    assert!(cell(&mut wb, "Summary", 7, 1).starts_with("INCOMPLETE"));
    let pct: f64 = cell(&mut wb, "Summary", 8, 1).parse().unwrap();
    assert!(pct > 0.0 && pct < 100.0, "{pct}");
    // quantities keep the unpriced material with its quantity and the word instead of a zero cost
    let q = wb.worksheet_range("Quantities").unwrap();
    let rows: Vec<Vec<String>> = q.rows().skip(1).map(|r| r.iter().map(|d| d.to_string()).collect()).collect();
    let ins = rows.iter().find(|r| r[1] == "insulation").unwrap();
    assert_eq!(ins[5], "no rate");
    assert!(ins[3].parse::<f64>().unwrap() > 0.0, "{ins:?}");
    let brick = rows.iter().find(|r| r[1] == "brick").unwrap();
    assert!(brick[5].parse::<f64>().unwrap() > 0.0 && brick.get(6).map_or(true, |n| n.is_empty()), "{brick:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn layers_carry_their_classification_code_and_the_estimate_sums_by_code() {
    use calamine::{open_workbook, Data, Reader, Xlsx};
    use ddc_model::{MaterialRate, PVal, ParamSet, ParamSpec, ParamType};
    let mut m = wall_model(true);
    m.set_material_rate("brick", Some(&MaterialRate { value: 200.0, unit: "m3".into() })).unwrap();
    let q = |m: &Model, sql: &str| -> i64 { m.sql().query_row(sql, [], |r| r.get(0)).unwrap() };
    let (level, wt) = (q(&m, "SELECT level FROM wall"), q(&m, "SELECT id FROM wall_type WHERE name='ext'"));
    let st = m.add_slab_type("deck", &[layer("concrete", 0.2)]).unwrap();
    let outer = vec![(0.0, 1.0), (4.0, 1.0), (4.0, 4.0), (0.0, 4.0)];
    m.add_slab(&SlabSpec { level, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    let spec = ParamSpec {
        name: "Classification.DIN276".into(),
        ptype: ParamType::Text,
        per_type: true,
        unit: String::new(),
        group: "Classification".into(),
        guid: None,
        categories: vec!["wall".into()],
    };
    let p = m.add_param(&spec).unwrap();
    m.set_param_values(&[ParamSet { param: p, kind: "wall_type".into(), id: wt, value: Some(PVal::Text("331".into())) }]).unwrap();
    let dir = std::env::temp_dir().join(format!("ddc-est-class-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("estimate.xlsx");
    let est = write_estimate_xlsx(&m, &path).unwrap();
    let mut wb: Xlsx<_> = open_workbook(&path).unwrap();
    assert_eq!(wb.sheet_names(), ["Summary", "Quantities", "Layers", "Classification"]);
    let layers = wb.worksheet_range("Layers").unwrap();
    assert_eq!(layers.get((0, 18)).map(|d| d.to_string()).as_deref(), Some("Classification.DIN276"));
    let rows: Vec<Vec<String>> = layers.rows().skip(1).map(|r| r.iter().map(|d| d.to_string()).collect()).collect();
    for r in &rows {
        let want = if r[1] == "Wall" { "331" } else { "" };
        assert_eq!(r.get(18).map(String::as_str).unwrap_or(""), want, "{r:?}");
    }
    let c = wb.worksheet_range("Classification").unwrap();
    let by: Vec<Vec<String>> = c.rows().skip(1).map(|r| r.iter().map(|d| d.to_string()).collect()).collect();
    assert_eq!(by.iter().map(|r| (r[0].as_str(), r[1].as_str(), r[6].as_str())).collect::<Vec<_>>(), [("DIN276", "", "1"), ("DIN276", "331", "3")]);
    let wall_area: f64 = rows.iter().filter(|r| r[1] == "Wall").map(|r| r[8].parse::<f64>().unwrap()).sum();
    assert!(matches!(c.get((2, 2)), Some(Data::Float(x)) if near(*x, wall_area)), "{:?}", c.get((2, 2)));
    assert!(matches!(c.get((2, 5)), Some(Data::Float(x)) if near(*x, est.total)), "the wall's code carries the priced brick");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_estimate_without_classification_parameters_keeps_its_three_sheets() {
    use calamine::{open_workbook, Reader, Xlsx};
    let m = wall_model(false);
    let dir = std::env::temp_dir().join(format!("ddc-est-noclass-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("estimate.xlsx");
    write_estimate_xlsx(&m, &path).unwrap();
    let mut wb: Xlsx<_> = open_workbook(&path).unwrap();
    assert_eq!(wb.sheet_names(), ["Summary", "Quantities", "Layers"]);
    assert_eq!(wb.worksheet_range("Layers").unwrap().width(), 18);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_complete_estimate_says_so_and_a_model_in_german_gets_german_words() {
    use calamine::{open_workbook, Reader, Xlsx};
    use ddc_model::MaterialRate;
    let mut m = wall_model(false);
    for (mat, unit) in [("plaster", "m2"), ("brick", "m3"), ("insulation", "m3")] {
        m.set_material_rate(mat, Some(&MaterialRate { value: 10.0, unit: unit.into() })).unwrap();
    }
    let layers: Vec<LayerRow> = collect_layers_ro(&m).unwrap().into_iter().map(|x| x.1).collect();
    let e = estimate(&m, &layers).unwrap();
    assert!(e.complete() && e.note("en").is_none());
    assert!(near(e.priced_percent(), 100.0));
    let dir = std::env::temp_dir().join(format!("ddc-est-de-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("estimate.xlsx");
    write_estimate_xlsx(&m, &p).unwrap();
    let status = |p: &std::path::Path| {
        let mut wb: Xlsx<_> = open_workbook(p).unwrap();
        wb.worksheet_range("Summary").unwrap().get((7, 1)).map(|d| d.to_string()).unwrap_or_default()
    };
    assert!(status(&p).starts_with("complete"), "{}", status(&p));
    // the same model with one rate gone, written in German
    m.set_material_rate("insulation", None).unwrap();
    m.set_document_lang(Some("de")).unwrap();
    write_estimate_xlsx(&m, &p).unwrap();
    let s = status(&p);
    assert!(s.starts_with("UNVOLLSTÄNDIG") && s.contains("insulation"), "{s}");
    for lang in ["en", "de", "es", "ar", "ja", "ru"] {
        let n = crate::words::text(lang, "io.w.est_incomplete");
        assert!(n.contains("{n}") && n.contains("{list}") && n.contains("{pct}"), "{lang}: {n}");
        assert_ne!(crate::words::text(lang, "io.w.est_no_rate"), "io.w.est_no_rate");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_role_an_older_release_stored_is_marked_stored_only_when_it_differs_from_the_guess() {
    let specs = [layer("concrete", 0.2), layer("brick", 0.1), layer("insulation", 0.1)];
    let mut m = wall_of(&specs, &[Some(LayerFn::Structure), Some(LayerFn::Membrane), Some(LayerFn::Insulation)]);
    let chosen = [pair("structure", "stored"), pair("membrane", "stored"), pair("insulation", "stored")];
    assert_eq!(word_and_source(&mut m), chosen);
    m.sql().execute_batch("ALTER TABLE wall_layer_flag DROP COLUMN function_guess").unwrap();
    let old = [pair("structure", "guessed"), pair("membrane", "stored"), pair("insulation", "guessed")];
    assert_eq!(word_and_source(&mut m), old);
}

#[test]
fn a_piece_volume_turns_layer_volume_into_pieces_and_members_are_priced() {
    use ddc_model::MaterialRate;
    let mut m = wall_model(false);
    let rate = |v: f64, u: &str| MaterialRate { value: v, unit: u.into() };
    // 0.25 x 0.12 x 0.065 m brick with its joint: 0.00195 m3 a piece
    m.set_material_piece("brick", Some(0.00195)).unwrap();
    m.set_material_rate("brick", Some(&rate(0.5, "pcs"))).unwrap();
    let layers: Vec<LayerRow> = collect_layers_ro(&m).unwrap().into_iter().map(|x| x.1).collect();
    let brick = layers.iter().find(|l| l.material == "brick").unwrap();
    let e = estimate(&m, &layers).unwrap();
    let line = e.lines.iter().find(|l| l.layer.material == "brick").expect("brick priced");
    assert_eq!(line.unit, "pcs");
    assert!(near(line.qty, brick.volume_m3 / 0.00195), "{line:?}");
    assert!(near(line.cost, line.qty * 0.5));
    // without a piece volume the same rate stays a gap
    m.set_material_piece("brick", None).unwrap();
    let e = estimate(&m, &layers).unwrap();
    assert!(e.unpriced.contains(&"brick".to_string()));

    // a steel member: priced by kg from volume times density, by m from its length, by pcs as one
    m.set_material_rate("steel", Some(&rate(1.2, "kg"))).unwrap();
    let steel = m.material("steel").unwrap().spec.density.expect("steel has a density");
    let beam = MemberQty {
        element_key: "beam:1".into(),
        element_type: "Beam".into(),
        storey: Some("EG".into()),
        type_name: "W14x426".into(),
        material: "steel".into(),
        length_m: Some(6.0),
        surface_m2: 9.0,
        volume_m3: 0.05,
    };
    let e = estimate_with(&m, &[], std::slice::from_ref(&beam)).unwrap();
    assert!(e.complete(), "{:?}", e.gaps);
    assert!(near(e.lines[0].qty, 0.05 * steel) && near(e.total, 0.05 * steel * 1.2), "{:?}", e.lines[0]);
    m.set_material_rate("steel", Some(&rate(3.0, "m"))).unwrap();
    assert!(near(estimate_with(&m, &[], std::slice::from_ref(&beam)).unwrap().total, 18.0));
    m.set_material_rate("steel", Some(&rate(100.0, "pcs"))).unwrap();
    assert!(near(estimate_with(&m, &[], std::slice::from_ref(&beam)).unwrap().total, 100.0));
    // no length: a rate per m is a named gap, not a zero
    let flat = MemberQty { length_m: None, ..beam };
    m.set_material_rate("steel", Some(&rate(3.0, "m"))).unwrap();
    let e = estimate_with(&m, &[], &[flat]).unwrap();
    assert_eq!(e.gaps[0].reason, GapReason::UnitNotAvailable("m".into()));
}
