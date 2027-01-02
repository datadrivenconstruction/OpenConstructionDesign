// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quantity and schedule requests as the chat makes them, offline, on small models whose
//! numbers are worked out by hand: openings deducted, units, rounding, the schedule as a real
//! view, the file the card writes.
use super::{FromWorker, ToolOutcome};
use crate::ai::session::pure_exec::PureRun;
use crate::editor::Editor;
use ddc_model::{
    BeamJoin, BeamSpec, Just, LayerSpec, MemberShape, OpeningSpec, PVal, ParamSet, ParamSpec, ParamType, RoomSpec, SlabSpec,
    Swing, WallSpec,
};
use serde_json::{json, Value as J};

fn val(o: &ToolOutcome) -> J {
    assert!(!o.is_error, "{}", o.text);
    serde_json::from_str(&o.text).unwrap_or_else(|e| panic!("{e}: {}", o.text))
}

fn call(ed: &Editor, tag: &str, name: &str, args: J) -> (J, Vec<FromWorker>) {
    let mut r = PureRun::of_editor(ed, tag);
    let v = val(&r.call(name, &args));
    (v, r.sent())
}

fn near(got: &J, want: f64, what: &str) {
    let g = got.as_f64().unwrap_or_else(|| panic!("{what}: not a number: {got}"));
    assert!((g - want).abs() < 0.0051, "{what}: got {g}, want {want}");
}

fn group<'a>(v: &'a J, key: &str) -> &'a J {
    v["groups"].as_array().unwrap().iter().find(|g| g["key"] == key).unwrap_or_else(|| panic!("no group {key}: {v}"))
}

fn total<'a>(v: &'a J, col: &str) -> &'a J {
    v["totals"].as_array().unwrap().iter().find(|t| t["col"] == col).unwrap_or_else(|| panic!("no total {col}: {v}"))
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

fn wall(ed: &mut Editor, lv: i64, wt: i64, a: (f64, f64), b: (f64, f64)) -> i64 {
    ed.model.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap()
}

fn open(ed: &mut Editor, wall: i64, along: f64, width: f64, sill: f64, height: f64, kind: &str) -> i64 {
    let o = OpeningSpec { along, width, sill, height, kind: kind.into() };
    ed.model.add_opening_with(wall, &o, Swing::default()).unwrap()
}

fn text(s: &str) -> Option<(rusqlite::types::Value, &str)> {
    Some((rusqlite::types::Value::Text(s.into()), ""))
}

/// Two levels, one floor type (concrete 200 + screed 50); L0 slab 10 x 8 with a 2 x 2 hole,
/// L1 slab 6 x 5.
fn slabs() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let l0 = ed.model.add_level("L0", 0.0).unwrap();
    let l1 = ed.model.add_level("L1", 3.0).unwrap();
    let ty = ed
        .model
        .add_slab_type(
            "Floor 250",
            &[LayerSpec { material: "Concrete C30".into(), thickness: 0.2 }, LayerSpec { material: "Screed".into(), thickness: 0.05 }],
        )
        .unwrap();
    let s = |level, outer, holes| SlabSpec { level, slab_type: ty, offset: 0.0, outer, holes };
    ed.model.add_slab(&s(l0, rect(0.0, 0.0, 10.0, 8.0), vec![rect(4.0, 3.0, 6.0, 5.0)])).unwrap();
    ed.model.add_slab(&s(l1, rect(0.0, 0.0, 6.0, 5.0), vec![])).unwrap();
    ed.level = l0;
    ed.reload().unwrap();
    ed
}

/// W200: 10 m wall (door 0.9 x 2.1, window 1.5 x 1.2); W300: 6 m wall (doors 1.0, 1.2, 0.8
/// wide, all 2.1 high). Fire ratings: the 0.9 and 1.0 doors EI30, the 1.2 door EI60.
fn doors() -> (Editor, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let w2 = ed.model.add_wall_type("W200", &[LayerSpec { material: "masonry".into(), thickness: 0.2 }]).unwrap();
    let w3 = ed.model.add_wall_type("W300", &[LayerSpec { material: "masonry".into(), thickness: 0.3 }]).unwrap();
    let a = wall(&mut ed, lv, w2, (0.0, 0.0), (10.0, 0.0));
    let b = wall(&mut ed, lv, w3, (0.0, 20.0), (6.0, 20.0));
    let d1 = open(&mut ed, a, 1.0, 0.9, 0.0, 2.1, "door");
    open(&mut ed, a, 5.0, 1.5, 0.9, 1.2, "window");
    let d2 = open(&mut ed, b, 1.0, 1.0, 0.0, 2.1, "door");
    let d3 = open(&mut ed, b, 3.0, 1.2, 0.0, 2.1, "door");
    let d4 = open(&mut ed, b, 4.5, 0.8, 0.0, 2.1, "door");
    ed.level = lv;
    ed.reload().unwrap();
    (ed, vec![d1, d2, d3, d4])
}

fn rate(ed: &mut Editor, ids: &[i64]) {
    for (id, v) in ids.iter().zip(["EI30", "EI30", "EI60"]) {
        ed.model.set_prop("opening", *id, "Pset_DoorCommon.FireRating", text(v)).unwrap();
    }
    ed.reload().unwrap();
}

/// Rectangle 10 x 4 (axes) with partitions at x = 4 and x = 7, 200 thick: three rooms of
/// 3.8 x 3.8, 2.8 x 3.8 and 2.8 x 3.8 m net.
fn rooms() -> (Editor, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let wt = ed.model.add_wall_type("W200", &[LayerSpec { material: "masonry".into(), thickness: 0.2 }]).unwrap();
    for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 4.0)), ((10.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0)), ((4.0, 0.0), (4.0, 4.0)), ((7.0, 0.0), (7.0, 4.0))] {
        wall(&mut ed, lv, wt, a, b);
    }
    let mut ids = vec![];
    for (i, x) in [2.0, 5.5, 8.5].into_iter().enumerate() {
        let r = RoomSpec { level: lv, name: format!("R{}", i + 1), number: format!("{}", i + 1), point: (x, 2.0), height: 3.0 };
        ids.push(ed.model.add_room(&r).unwrap());
    }
    ed.level = lv;
    ed.reload().unwrap();
    (ed, ids)
}

/// Section IPE-A 200 x 400 (beams of 6 and 4 m) and HEB-B 300 x 300 (one of 5 m), steel.
fn steel() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let ta = ed.model.add_member_type("IPE-A", &MemberShape::Rect { b: 0.2, h: 0.4 }, "Steel").unwrap();
    let tb = ed.model.add_member_type("HEB-B", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Steel").unwrap();
    for (ty, y, len) in [(ta, 0.0, 6.0), (ta, 3.0, 4.0), (tb, 6.0, 5.0)] {
        ed.model
            .add_beam(&BeamSpec {
                top_level: None,
                level: lv,
                member_type: ty,
                a: (0.0, y, 0.0),
                b: (len, y, 0.0),
                bulge: 0.0,
                yjust: Just::Center,
                zjust: Just::Pos,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            })
            .unwrap();
    }
    ed.level = lv;
    ed.reload().unwrap();
    ed
}

#[test]
fn concrete_in_the_slabs_per_level_is_net_of_holes_and_of_the_screed() {
    let ed = slabs();
    let (v, _) = call(&ed, "qto_slab_lvl", "quantities", json!({"target": "slab", "group_by": "level"}));
    let (a, b) = (group(&v, "L0"), group(&v, "L1"));
    // L0: 80 - 4 = 76 m2; 76 x 0.25 = 19 m3, of which concrete 76 x 0.2 = 15.2
    near(&a["area"], 76.0, "L0 area");
    near(&a["volume"], 19.0, "L0 volume");
    near(&a["concrete_volume"], 15.2, "L0 concrete");
    // L1: 30 m2; 7.5 m3, concrete 6
    near(&b["area"], 30.0, "L1 area");
    near(&b["volume"], 7.5, "L1 volume");
    near(&b["concrete_volume"], 6.0, "L1 concrete");
    assert_eq!((a["count"].as_i64(), b["count"].as_i64()), (Some(1), Some(1)));
    assert_eq!(v["total"], 2);
}

#[test]
fn slab_volume_by_material_adds_up_to_the_levels() {
    let ed = slabs();
    let (v, _) = call(&ed, "qto_slab_mat", "quantities", json!({"target": "slab", "group_by": "material"}));
    near(&group(&v, "Concrete C30")["volume"], 21.2, "concrete");
    near(&group(&v, "Screed")["volume"], 5.3, "screed");
}

#[test]
fn wall_areas_by_type_are_the_face_less_its_openings() {
    let (ed, _) = doors();
    let (v, _) = call(&ed, "qto_wall_type", "quantities", json!({"target": "wall", "group_by": "type"}));
    // W200: 10 x 3 = 30, less 0.9 x 2.1 + 1.5 x 1.2 = 3.69 -> 26.31; volume 26.31 x 0.2
    near(&group(&v, "W200")["area"], 26.31, "W200 area");
    near(&group(&v, "W200")["volume"], 5.262, "W200 volume");
    // W300: 6 x 3 = 18, less 2.1 + 2.52 + 1.68 = 6.3 -> 11.7; volume 11.7 x 0.3
    near(&group(&v, "W300")["area"], 11.7, "W300 area");
    near(&group(&v, "W300")["volume"], 3.51, "W300 volume");
}

#[test]
fn the_wall_schedule_carries_the_net_face_beside_the_gross_one() {
    let (ed, _) = doors();
    let (v, sent) = call(
        &ed,
        "qto_wall_sched",
        "create_schedule",
        json!({"cat": "wall", "columns": ["type", "len", "side", "net area"], "group_by": ["type"], "title": "Walls by type"}),
    );
    assert_eq!((v["rows"].as_i64(), v["of"].as_i64(), v["groups"].as_i64()), (Some(2), Some(2), Some(2)), "{v}");
    near(&total(&v, "net")["total"], 38.01, "net total");
    near(&total(&v, "side")["total"], 48.0, "gross total");
    // lengths are millimetres in the header and the figure
    near(&total(&v, "len")["total"], 16000.0, "length total");
    assert!(total(&v, "len")["header"].as_str().unwrap().contains("mm"), "{v}");
    assert!(total(&v, "net")["header"].as_str().unwrap().contains("m"), "{v}");
    assert!(v["note"].as_str().unwrap().contains("net"), "the reply says which face is which: {v}");
    assert!(sent.iter().any(|m| matches!(m, FromWorker::ScheduleMade(_))), "the card is offered");
}

#[test]
fn door_schedule_with_sizes_and_fire_rating_from_properties() {
    let (mut ed, ids) = doors();
    rate(&mut ed, &ids);
    let (v, _) = call(
        &ed,
        "qto_door_prop",
        "create_schedule",
        json!({"cat": "door", "columns": ["id", "w", "h", "area", "fire rating"], "group_by": ["fire rating"]}),
    );
    assert_eq!((v["rows"].as_i64(), v["of"].as_i64()), (Some(4), Some(4)), "{v}");
    let heads = v["group_list"].as_array().unwrap();
    let rows_of = |g: &str| {
        heads.iter().find(|h| h["group"].as_str().is_some_and(|t| t.ends_with(g))).map(|h| h["rows"].as_i64().unwrap())
    };
    assert_eq!((rows_of("EI30"), rows_of("EI60")), (Some(2), Some(1)), "{v}");
    assert_eq!(heads.len(), 3, "the door without a rating is a group of its own: {v}");
    // a schedule totals counts, areas and volumes, never door widths or heights
    for col in ["w", "h"] {
        assert!(total(&v, col).get("total").is_none(), "no total of {col}: {v}");
    }
    // areas 1.89 + 2.1 + 2.52 + 1.68
    near(&total(&v, "area")["total"], 8.19, "area total");
}

#[test]
fn door_schedule_reads_a_fire_rating_parameter_the_same_way() {
    let (mut ed, ids) = doors();
    let p = ed
        .model
        .add_param(&ParamSpec {
            name: "Fire rating".into(),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["door".into()],
        })
        .unwrap();
    for (id, v) in ids.iter().zip(["EI30", "EI30", "EI60"]) {
        ed.model.set_param_values(&[ParamSet { param: p, kind: "opening".into(), id: *id, value: Some(PVal::Text(v.into())) }]).unwrap();
    }
    ed.reload().unwrap();
    let (v, _) = call(&ed, "qto_door_param", "create_schedule", json!({"cat": "door", "columns": ["w", "h", "Fire rating"], "group_by": ["Fire rating"]}));
    let heads = v["group_list"].as_array().unwrap();
    let head = |g: &str, n: i64| heads.iter().any(|h| h["group"].as_str().is_some_and(|t| t.ends_with(g)) && h["rows"] == n);
    assert!(head("Fire rating: EI30", 2) && head("Fire rating: EI60", 1), "{v}");
}

#[test]
fn steel_tonnage_by_profile() {
    let ed = steel();
    let (v, _) = call(&ed, "qto_steel_q", "quantities", json!({"target": "beam", "group_by": "type"}));
    // IPE-A: 0.2 x 0.4 x 10 m = 0.8 m3 x 7850 = 6280 kg; HEB-B: 0.3 x 0.3 x 5 m = 0.45 m3 -> 3532.5 kg
    near(&group(&v, "IPE-A")["volume"], 0.8, "A volume");
    near(&group(&v, "IPE-A")["weight_kg"], 6280.0, "A kg");
    // the weight is given in whole kilograms
    let b = group(&v, "HEB-B")["weight_kg"].as_f64().unwrap();
    assert!((b - 3532.5).abs() <= 0.5, "B kg: {b}");
    near(&group(&v, "IPE-A")["length"], 10.0, "A length");
}

#[test]
fn a_tonnage_by_a_guessed_density_says_so() {
    let mut ed = steel();
    let ask = |ed: &Editor, by: &str| call(ed, "qto_steel_guess", "quantities", json!({"target": "beam", "group_by": by})).0;
    assert!(group(&ask(&ed, "type"), "IPE-A").get("weight_by").is_none());
    for m in ed.model.materials().unwrap() {
        ed.model.set_material(&m.spec.name, &ddc_model::MaterialSpec { density: None, ..m.spec.clone() }).unwrap();
    }
    ed.reload().unwrap();
    let v = ask(&ed, "type");
    near(&group(&v, "IPE-A")["weight_kg"], 6280.0, "A kg");
    assert!(group(&v, "IPE-A")["weight_by"].is_string(), "{v}");
    assert!(ask(&ed, "material")["groups"][0]["weight_by"].is_string());
}

#[test]
fn the_beam_schedule_has_a_weight_column_that_adds_up_to_the_tonnage() {
    let ed = steel();
    let (v, _) = call(
        &ed,
        "qto_steel_sched",
        "create_schedule",
        json!({"cat": "beam", "columns": ["type", "len", "vol", "kg"], "group_by": ["type"]}),
    );
    near(&total(&v, "kg")["total"], 9812.5, "kg total");
    near(&total(&v, "vol")["total"], 1.25, "volume total");
    near(&total(&v, "len")["total"], 15000.0, "length total, mm");
}

#[test]
fn a_beam_without_density_makes_the_weight_total_partial_and_is_named() {
    let mut ed = steel();
    let lv = ed.level;
    let tc = ed.model.add_member_type("MYSTERY", &MemberShape::Rect { b: 0.1, h: 0.1 }, "Unobtainium").unwrap();
    let id = ed
        .model
        .add_beam(&BeamSpec {
            top_level: None,
            level: lv,
            member_type: tc,
            a: (0.0, 9.0, 0.0),
            b: (3.0, 9.0, 0.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        })
        .unwrap();
    ed.reload().unwrap();
    let (v, _) = call(&ed, "qto_partial", "create_schedule", json!({"cat": "beam", "columns": ["id", "type", "kg", "vol"]}));
    let kg = total(&v, "kg");
    near(&kg["total"], 9812.5, "kg of the rows that have a density");
    assert!(kg["partial"].as_str().unwrap().contains("3 of 4"), "{v}");
    assert_eq!(kg["rows_without_value"], json!([id]), "{v}");
    assert!(total(&v, "vol").get("partial").is_none(), "volume is complete: {v}");
    // the schedule's own total row and the file say the same
    let tb = crate::schedule::build_in(&ed, crate::schedule::Cat::Beams, false);
    let ord: Vec<u32> = (0..tb.rows.len() as u32).collect();
    let j = tb.cols.iter().position(|c| c.key == "kg").unwrap();
    let pt = crate::schedule::partial(&tb, &ord, j).expect("partial");
    assert_eq!((pt.n, pt.m, pt.ids.clone()), (3, 4, vec![id]));
    assert!(pt.label("9 812.5").contains("9 812.5 (3 of 4)"), "{}", pt.label("9 812.5"));
    assert!(pt.tip().contains(&id.to_string()), "{}", pt.tip());
    let cols: Vec<usize> = (0..tb.cols.len()).collect();
    let file = std::env::temp_dir().join(format!("ddc-qto-partial-{}.xlsx", std::process::id()));
    crate::schedule::export_xlsx_grouped(&tb, &ord, &cols, ed.tool.units, &file, &[]).unwrap();
    let mut z = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
    let mut notes = String::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        if f.name().is_ok_and(|n| n.contains("comments")) {
            std::io::Read::read_to_string(&mut f, &mut notes).unwrap();
        }
    }
    assert!(notes.contains("Partial total") && notes.contains(&id.to_string()), "{notes}");
    let _ = std::fs::remove_file(&file);
}

#[test]
fn room_areas_by_use_count_the_net_floor() {
    let (mut ed, ids) = rooms();
    for (id, k) in ids.iter().zip(["office", "ward", "ward"]) {
        ed.model.set_prop("room", *id, "RoomKind", text(k)).unwrap();
    }
    ed.reload().unwrap();
    let (v, _) = call(&ed, "qto_room_use", "quantities", json!({"target": "room", "group_by": "use"}));
    near(&group(&v, "office")["area"], 14.44, "office");
    near(&group(&v, "ward")["area"], 21.28, "ward");
    assert_eq!(group(&v, "ward")["count"], 2);
}

#[test]
fn room_schedule_groups_by_department_with_subtotals() {
    let (mut ed, ids) = rooms();
    for (id, k) in ids.iter().zip(["Admin", "Care", "Care"]) {
        ed.model.set_prop("room", *id, "Department", text(k)).unwrap();
    }
    ed.reload().unwrap();
    let (v, _) = call(
        &ed,
        "qto_room_dept",
        "create_schedule",
        json!({"cat": "room", "columns": ["number", "name", "area"], "group_by": ["department"]}),
    );
    assert_eq!(v["rows"], 3, "{v}");
    let heads = v["group_list"].as_array().unwrap();
    let head = |g: &str, n: i64| heads.iter().any(|h| h["group"].as_str().is_some_and(|t| t.ends_with(g)) && h["rows"] == n);
    assert!(head("Department: Care", 2) && head("Department: Admin", 1), "{v}");
    near(&total(&v, "area")["total"], 35.72, "area total");
}

#[test]
fn export_to_xlsx_writes_the_laid_out_schedule_with_its_numbers() {
    use calamine::{open_workbook, Reader, Xlsx};
    let (ed, _) = doors();
    let args = json!({"cat": "wall", "columns": ["type", "len", "net"], "group_by": ["type"], "path": "out/walls.xlsx", "title": "Walls"});
    let (v, sent) = call(&ed, "qto_xlsx", "export_schedule", args);
    assert_eq!((v["status"].as_str(), v["total"].as_i64()), (Some("offered"), Some(2)), "{v}");
    let offer = sent
        .into_iter()
        .find_map(|m| match m {
            FromWorker::ExportOffer { opts, .. } => Some(opts),
            _ => None,
        })
        .expect("the card is offered");
    assert_eq!(offer.path.as_deref(), Some("out/walls.xlsx"));
    let preset = offer.preset.expect("the layout travels with the offer");
    // what the card does on confirm
    let tb = crate::schedule::build_in(&ed, preset.cat, false);
    let laid = preset.lay(&tb, ed.tool.units);
    let dir = std::env::temp_dir().join(format!("ddc-qto-xlsx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("walls.xlsx");
    crate::schedule::export_xlsx_grouped(&tb, &laid.ord, &laid.cols, ed.tool.units, &file, &laid.lines).unwrap();
    let mut wb: Xlsx<_> = open_workbook(&file).unwrap();
    let name = wb.sheet_names()[0].clone();
    let cells: Vec<String> = wb.worksheet_range(&name).unwrap().rows().flat_map(|r| r.iter().map(|c| c.to_string())).collect();
    let has = |x: f64| cells.iter().any(|c| c.parse::<f64>().is_ok_and(|n| (n - x).abs() < 1e-6));
    assert!(has(26.31) && has(11.7), "net faces of both types: {cells:?}");
    assert!(has(10000.0) && has(6000.0), "lengths in millimetres: {cells:?}");
    assert!(cells.iter().any(|c| c.starts_with("Net area") && c.contains('m')), "header with unit: {cells:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_schedule_card_becomes_a_real_view_whose_rows_match_the_reply() {
    let (mut ed, ids) = doors();
    rate(&mut ed, &ids);
    let (v, sent) = call(
        &ed,
        "qto_view",
        "create_schedule",
        json!({"cat": "door", "title": "Doors", "columns": ["id", "w", "h", "fire rating"], "group_by": ["fire rating"]}),
    );
    let made = sent
        .into_iter()
        .find_map(|m| match m {
            FromWorker::ScheduleMade(m) => Some(m),
            _ => None,
        })
        .expect("the card");
    assert_eq!(made.rows as i64, v["rows"].as_i64().unwrap());
    assert_eq!(made.title, "Doors");
    // Open: the same function as the table's Save as schedule
    let tb = crate::schedule::build_in(&ed, made.preset.cat, false);
    let def = crate::schedule::views::def_of_preset(&made.preset, &tb, &made.title);
    let created = crate::schedule::views::create(&mut ed, def).unwrap();
    assert_eq!(crate::schedule::views::list(&ed).len(), 1);
    let back = crate::schedule::views::preset_of_def(&created).expect("a table view");
    assert_eq!((&back.columns, &back.group, back.cat), (&made.preset.columns, &made.preset.group, made.preset.cat));
    let laid = back.lay(&crate::schedule::build_in(&ed, back.cat, false), ed.tool.units);
    assert_eq!(laid.ord.len(), made.rows, "the view lists what the reply counted");
}

#[test]
fn a_slab_schedule_covers_the_building_unless_levels_are_named() {
    let ed = slabs();
    let (v, _) = call(&ed, "qto_scope", "create_schedule", json!({"cat": "slab", "columns": ["area", "vol"]}));
    assert_eq!((v["rows"].as_i64(), v["of"].as_i64()), (Some(2), Some(2)), "{v}");
    assert_eq!(v["scope"]["covers"], "building", "{v}");
    near(&total(&v, "area")["total"], 106.0, "area of both levels");
    let (v, _) = call(&ed, "qto_scope_l1", "create_schedule", json!({"cat": "slab", "columns": ["area"], "levels": ["L1"]}));
    assert_eq!((v["rows"].as_i64(), v["scope"]["levels"][0].as_str()), (Some(1), Some("L1")), "{v}");
    near(&total(&v, "area")["total"], 30.0, "area of L1");
    let (v, _) = call(&ed, "qto_scope_q", "schedule", json!({"cat": "slab", "levels": ["L1"]}));
    assert_eq!((v["total"].as_i64(), v["scope"]["covers"].as_str()), (Some(1), Some("levels")), "{v}");
    // a call saved before `levels` existed
    let (v, _) = call(&ed, "qto_scope_old", "schedule", json!({"cat": "slab"}));
    assert_eq!((v["total"].as_i64(), v["scope"]["covers"].as_str()), (Some(2), Some("building")), "{v}");
    // named levels say how many there are elsewhere; under a filter the number is of its matches
    for (id, args, name) in [
        ("qto_scope_x1", json!({"cat": "slab", "levels": ["L1"]}), "in_model"),
        ("qto_scope_x2", json!({"cat": "slab", "levels": ["L1"], "filter": "thickness>0"}), "matching_in_model"),
        ("qto_scope_x3", json!({"cat": "slab", "levels": ["L1"], "sort": {"col": "area"}}), "in_model"),
        ("qto_scope_x4", json!({"cat": "slab", "levels": ["L1"], "filters": {"area": ">10"}}), "matching_in_model"),
    ] {
        let (v, _) = call(&ed, id, "export_schedule", args);
        assert_eq!((v["total"].as_i64(), v["scope"][name].as_i64()), (Some(1), Some(2)), "{v}");
        let other = if name == "in_model" { "matching_in_model" } else { "in_model" };
        assert!(v["scope"][other].is_null(), "{v}");
        assert!(v["scope"]["note"].as_str().is_some_and(|n| n.contains("1 of 2")), "{v}");
    }
    let (v, sent) = call(&ed, "qto_scope_xlsx", "export_schedule", json!({"cat": "slab"}));
    assert_eq!(v["total"].as_i64(), Some(2), "{v}");
    assert!(sent.iter().any(|m| matches!(m, FromWorker::ExportOffer { opts, .. } if opts.scope == crate::schedule::Scope::Building)));
}

#[test]
fn a_slab_filter_reads_the_area_and_names_a_column_slabs_lack() {
    let ed = slabs();
    let (v, _) = call(&ed, "qto_slab_area", "schedule", json!({"cat": "slab", "filter": "area>40"}));
    assert_eq!(v["total"].as_i64(), Some(1), "{v}");
    let (v, _) = call(&ed, "qto_slab_vol", "schedule", json!({"cat": "slab", "filter": "volume>1"}));
    assert_eq!(v["total"].as_i64(), Some(2), "{v}");
    // a column slabs lack refuses only an answer that would be empty
    for (id, filter, total) in [("qto_slab_ne", "sill!=1", 2), ("qto_slab_or", "area>40 or sill>0", 1)] {
        let (v, _) = call(&ed, id, "schedule", json!({"cat": "slab", "filter": filter}));
        assert_eq!(v["total"].as_i64(), Some(total), "{filter}: {v}");
    }
    let o = PureRun::of_editor(&ed, "qto_slab_sill").call("schedule", &json!({"cat": "slab", "filter": "sill>0"}));
    assert!(o.is_error && o.text.contains("unknown filter column") && o.text.contains("sill"), "{}", o.text);
}

/// Runs one write tool as the chat makes it and applies it to `ed`.
fn write(ed: &mut Editor, tag: &str, name: &str, args: J) {
    let mut r = PureRun::of_editor(ed, tag);
    let o = r.call(name, &args);
    assert!(!o.is_error, "{}", o.text);
    r.apply(ed, &ddc_model::ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
}

#[test]
fn a_member_schedule_has_a_weight_column_in_kg() {
    let ed = steel();
    let (v, _) = call(&ed, "qto_w_sched", "schedule", json!({"cat": "beam", "columns": ["type", "length", "weight"]}));
    let col = v["cols"].as_array().unwrap().iter().position(|c| c == "weight").unwrap_or_else(|| panic!("{v}"));
    let kg: Vec<f64> = v["rows"].as_array().unwrap().iter().map(|r| r[col].as_f64().unwrap_or_else(|| panic!("null weight: {v}"))).collect();
    let total: f64 = kg.iter().sum();
    assert!((total - 9812.5).abs() < 1.0, "{kg:?}");
}

#[test]
fn steel_members_are_priced_once_the_material_has_a_rate() {
    let mut ed = steel();
    let (v, _) = call(&ed, "qto_cost0", "quantities", json!({"target": "beam", "group_by": "cost"}));
    assert_eq!(v["status"], "no_rates", "{v}");
    assert_eq!(v["layers"], 3, "the three beams are rows of the estimate: {v}");
    write(&mut ed, "qto_cost_set", "set_material", json!({"title": "Steel price", "name": "Steel", "rate": 1.2, "rate_unit": "kg"}));
    let (v, _) = call(&ed, "qto_cost1", "quantities", json!({"target": "beam", "group_by": "cost"}));
    assert_eq!(v["status"], "priced", "{v}");
    near(&v["total"], 9812.5 * 1.2, "cost");
    let m = &v["by_material"][0];
    assert_eq!(m["unit"], "kg", "{v}");
    near(&m["qty"], 9812.5, "priced kg");
}

#[test]
fn a_piece_size_gives_a_brick_count_and_bad_prices_are_refused() {
    let mut ed = slabs();
    write(
        &mut ed,
        "qto_piece",
        "set_material",
        json!({"title": "Brick", "name": "brick", "unit_size": [0.25, 0.12, 0.065], "joint": 0.01, "rate": 0.4, "rate_unit": "pcs"}),
    );
    let piece = ed.model.material_piece("brick").unwrap().expect("piece volume");
    assert!((piece - 0.26 * 0.13 * 0.075).abs() < 1e-12, "{piece}");
    assert_eq!(ed.model.material_rate("brick").unwrap().unwrap().unit, "pcs");
    let mut r = PureRun::of_editor(&ed, "qto_bad_rate");
    for bad in [
        json!({"title": "t", "name": "brick", "rate": 1.0}),
        json!({"title": "t", "name": "brick", "rate": -1.0, "rate_unit": "kg"}),
        json!({"title": "t", "name": "brick", "rate": 1.0, "rate_unit": "ft"}),
        json!({"title": "t", "name": "brick", "unit_size": [0.25, 0.0, 0.065]}),
    ] {
        assert!(r.call("set_material", &bad).is_error, "{bad}");
    }
}

#[test]
fn columns_are_priced_per_metre_by_their_axis_length() {
    let mut ed = steel();
    let lv = ed.level;
    let tc = ed.model.add_member_type("COL-S", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Steel").unwrap();
    for x in [0.0, 5.0] {
        ed.model
            .add_columns(&[ddc_model::ColumnSpec {
                level: lv,
                top_level: None,
                member_type: tc,
                structural: true,
                at: (x, 10.0),
                base_offset: 0.0,
                top_offset: 3.5,
                rotation: 0.0,
                top_at: None,
            }])
            .unwrap();
    }
    ed.reload().unwrap();
    write(&mut ed, "qto_col_rate", "set_material", json!({"title": "Steel per m", "name": "Steel", "rate": 2.0, "rate_unit": "m"}));
    let (v, _) = call(&ed, "qto_col_cost", "quantities", json!({"target": "column", "group_by": "cost"}));
    assert_eq!(v["status"], "priced", "{v}");
    near(&v["total"], 2.0 * 3.5 * 2.0, "cost of two 3.5 m columns");
    near(&v["by_material"][0]["qty"], 7.0, "metres");
}

/// A file of a schedule lists the building: every level lowest first, each element once, whatever
/// level the editor stands on, and leaves the level and the selection as they were.
#[test]
fn a_schedule_of_every_level_lists_the_whole_building_once() {
    use crate::schedule::{build_all_levels, build_in, Cat};
    use ddc_ui::i18n::Lang;
    let mut ed = slabs();
    let home = ed.level;
    let picked = vec![crate::editor::Sel::Slab(1)];
    ed.selection = picked.clone();
    let own = build_in(&ed, Cat::Slabs, false).rows.len();
    let [en, ru] = build_all_levels(&mut ed, Cat::Slabs, [Lang::En, Lang::Ru]);
    assert_eq!((own, en.rows.len(), ru.rows.len()), (1, 2, 2));
    assert!(en.rows.iter().all(|r| r.vals.len() == en.cols.len()) && en.row_phase.len() == 2);
    assert_eq!((ed.level, &ed.selection), (home, &picked));
    let mut empty = Editor::new_in_memory().unwrap();
    assert!(build_all_levels(&mut empty, Cat::Slabs, [Lang::En])[0].rows.is_empty());
}

/// Totals of one schedule column, in m, m2, m3.
fn listed(ed: &Editor, cat: crate::schedule::Cat, key: &str) -> f64 {
    let tb = crate::schedule::build_in(ed, cat, ddc_ui::i18n::Lang::En);
    let j = tb.cols.iter().position(|c| c.key == key).unwrap_or_else(|| panic!("no column {key}"));
    let number = |v: &crate::schedule::Val| match v {
        crate::schedule::Val::N(x) => *x,
        other => panic!("{key}: {other:?}"),
    };
    tb.rows.iter().map(|r| number(&r.vals[j])).sum()
}

/// Sum of the area or volume quantity `name` over the IFC file of the model.
fn filed(ifc: &str, kind: &str, name: &str) -> f64 {
    let head = format!("IFCQUANTITY{kind}('{name}',");
    let value = |l: &str| l.split(',').nth(3).and_then(|v| v.parse::<f64>().ok()).unwrap_or_else(|| panic!("{l}"));
    ifc.lines().filter(|l| l.contains(&head)).map(value).sum()
}

fn same(schedule: f64, ifc: f64, by_hand: f64, what: &str) {
    assert!((schedule - by_hand).abs() < 0.0051, "{what}: schedule {schedule}, by hand {by_hand}");
    assert!((ifc - by_hand).abs() < 0.0051, "{what}: IFC {ifc}, by hand {by_hand}");
}

#[test]
fn walls_doors_and_windows_agree_in_schedule_panel_and_ifc() {
    use crate::schedule::Cat;
    let (ed, _) = doors();
    let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    // 10 x 3 and 6 x 3 m faces; less 0.9 x 2.1 + 1.5 x 1.2, and 3.0 m of doors 2.1 high
    same(listed(&ed, Cat::Walls, "side"), filed(&ifc, "AREA", "GrossSideArea"), 48.0, "gross side");
    same(listed(&ed, Cat::Walls, "net"), filed(&ifc, "AREA", "NetSideArea"), 38.01, "net side");
    let volume = 26.31 * 0.2 + 11.7 * 0.3;
    same(listed(&ed, Cat::Walls, "vol"), filed(&ifc, "VOLUME", "NetVolume"), volume, "wall volume");
    let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    let panel = crate::shell::prop_rows::WallVals::build(&ed, &ids, crate::units::Units::Metric).volume;
    assert!((panel - volume).abs() < 0.0051, "panel {panel}");
    let openings = listed(&ed, Cat::Doors, "area") + listed(&ed, Cat::Windows, "area");
    same(openings, filed(&ifc, "AREA", "Area"), 3.9 * 2.1 + 1.5 * 1.2, "openings");
}

#[test]
fn slabs_and_rooms_agree_in_schedule_and_ifc() {
    use crate::schedule::Cat;
    let mut ed = slabs();
    let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    // level L0 is shown: 10 x 8 less 2 x 2; L1 has 6 x 5; both 250 thick
    let here = listed(&ed, Cat::Slabs, "vol");
    ed.level = ed.model.sql().query_row("SELECT id FROM level WHERE name='L1'", [], |r| r.get(0)).unwrap();
    ed.reload().unwrap();
    same(here + listed(&ed, Cat::Slabs, "vol"), filed(&ifc, "VOLUME", "NetVolume"), 106.0 * 0.25, "slab volume");
    assert!((filed(&ifc, "AREA", "NetArea") - 106.0).abs() < 0.0051);

    let (ed, _) = rooms();
    let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    let floor = 3.8 * 3.8 + 2.0 * 2.8 * 3.8;
    same(listed(&ed, Cat::Rooms, "area"), filed(&ifc, "AREA", "NetFloorArea"), floor, "room area");
}

#[test]
fn beams_and_columns_agree_in_schedule_and_ifc() {
    use crate::schedule::Cat;
    let mut ed = steel();
    let tc = ed.model.add_member_type("COL-S", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Steel").unwrap();
    let column = ddc_model::ColumnSpec {
        level: ed.level,
        top_level: None,
        member_type: tc,
        structural: true,
        at: (0.0, 10.0),
        base_offset: 0.0,
        top_offset: 3.5,
        rotation: 0.0,
        top_at: None,
    };
    ed.model.add_columns(&[column]).unwrap();
    ed.reload().unwrap();
    let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    let beams = 0.2 * 0.4 * 10.0 + 0.3 * 0.3 * 5.0;
    let column = 0.3 * 0.3 * 3.5;
    let (b, c) = (listed(&ed, Cat::Beams, "vol"), listed(&ed, Cat::Columns, "vol"));
    assert!((b - beams).abs() < 0.0051 && (c - column).abs() < 0.0051, "{b} {c}");
    assert!((filed(&ifc, "VOLUME", "NetVolume") - beams - column).abs() < 0.0051);
}

// the properties panel states no area or volume of a roof, ceiling or foundation
#[test]
fn a_ceiling_and_a_roof_agree_in_schedule_and_ifc() {
    use crate::schedule::Cat;
    let mut ed = Editor::new_in_memory().unwrap();
    let l0 = ed.model.add_level("L0", 0.0).unwrap();
    let l1 = ed.model.add_level("L1", 3.0).unwrap();
    let thin = ed.model.add_slab_type("C20", &[LayerSpec { material: "Gypsum".into(), thickness: 0.02 }]).unwrap();
    let ceiling = ddc_model::CeilingSpec {
        level: l0,
        slab_type: thin,
        height: 2.7,
        outer: rect(0.0, 0.0, 10.0, 8.0),
        holes: vec![rect(4.0, 3.0, 6.0, 5.0)],
    };
    ed.model.add_ceiling(&ceiling).unwrap();
    let shaft = ddc_model::ShaftSpec { level: l0, top_level: l1, base_offset: 0.0, top_offset: 0.0, ring: rect(1.0, 1.0, 2.0, 2.0) };
    ed.model.add_shaft(&shaft).unwrap();
    ed.level = l0;
    ed.reload().unwrap();
    let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    // 10 x 8 less the 2 x 2 hole and the 1 x 1 shaft
    same(listed(&ed, Cat::Ceilings, "area"), filed(&ifc, "AREA", "NetArea"), 75.0, "ceiling area");
    assert!((listed(&ed, Cat::Ceilings, "vol") - 1.5).abs() < 0.0051);

    let mut ed = Editor::new_in_memory().unwrap();
    let l0 = ed.model.add_level("L0", 0.0).unwrap();
    let roofing = ed.model.add_slab_type("R200", &[LayerSpec { material: "Timber".into(), thickness: 0.2 }]).unwrap();
    let hip = ddc_model::RoofKind::Footprint { ring: rect(0.0, 0.0, 10.0, 8.0), slopes: vec![Some(30.0); 4], mansard: None };
    ed.model
        .add_roof(&ddc_model::RoofSpec { level: l0, slab_type: roofing, offset: 3.0, overhang: 0.0, fascia: 0.0, kind: hip })
        .unwrap();
    ed.level = l0;
    ed.reload().unwrap();
    let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    // equal slopes: the sloped surface is the plan over cos 30
    let surface = 80.0 / 30f64.to_radians().cos();
    same(listed(&ed, Cat::Roofs, "area"), filed(&ifc, "AREA", "NetArea"), surface, "roof area");
    assert!((listed(&ed, Cat::Roofs, "vol") - surface * 0.2).abs() < 0.0051);
}

#[test]
fn foundations_agree_in_schedule_and_ifc() {
    use crate::schedule::Cat;
    let mut ed = Editor::new_in_memory().unwrap();
    let l0 = ed.model.add_level("L0", 0.0).unwrap();
    ed.model
        .add_footing(&ddc_model::FootingSpec {
            level: l0,
            column: None,
            at: (20.0, 20.0),
            rotation: 0.0,
            round: false,
            steps: vec![ddc_model::FootingStep { w: 2.0, l: 1.5, h: 0.5 }],
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .unwrap();
    ed.model
        .add_strip_footings(&[ddc_model::StripFootingSpec {
            level: l0,
            wall: None,
            a: (0.0, 30.0),
            b: (4.0, 30.0),
            bulge: 0.0,
            width: 0.6,
            depth: 0.5,
            ecc: 0.0,
            top_offset: 0.0,
            material: "Concrete".into(),
        }])
        .unwrap();
    ed.model
        .add_raft(&ddc_model::RaftSpec {
            level: l0,
            ring: rect(0.0, 0.0, 6.0, 5.0),
            thickness: 0.3,
            edge_width: 0.0,
            edge_depth: 0.0,
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .unwrap();
    ed.level = l0;
    ed.reload().unwrap();
    let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    let volume: f64 = [Cat::Footings, Cat::StripFootings, Cat::Rafts].iter().map(|c| listed(&ed, *c, "vol")).sum();
    same(volume, filed(&ifc, "VOLUME", "NetVolume"), 2.0 * 1.5 * 0.5 + 4.0 * 0.6 * 0.5 + 6.0 * 5.0 * 0.3, "footing volume");
    same(listed(&ed, Cat::Rafts, "area"), filed(&ifc, "AREA", "GrossArea"), 30.0, "raft area");
}
