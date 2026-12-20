// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::collections::BTreeMap;

use ddc_model::{DsetRef, GridSpec, LayerSpec, Model, WallSpec, DSET_LEVELS};
use serde_json::Value;

use super::dset::{flow_tables, page_key, page_table, plan_drawing_set, DsetOptions, Region};
use super::dset_check::check_set;
use super::dset_fixture::{building, typical_building, Made};
use super::set::{compose_sheet, export_sheets_pdf, Ctx};
use super::table::Table;
use super::LengthUnits;
use crate::dxf;
use crate::pdf::import::PdfFile;

pub(super) fn catalog(lang: &str) -> BTreeMap<String, String> {
    macro_rules! bundle {
        ($l:literal) => {
            [
                include_str!(concat!("../../../ui/data/i18n/", $l, "/dset.json")),
                include_str!(concat!("../../../ui/data/i18n/", $l, "/dset_docs.json")),
                include_str!(concat!("../../../ui/data/i18n/", $l, "/type_dialog.json")),
                include_str!(concat!("../../../ui/data/i18n/", $l, "/data_export.json")),
                include_str!(concat!("../../../ui/data/i18n/", $l, "/sheets_issue.json")),
                include_str!(concat!("../../../ui/data/i18n/", $l, "/sched_columns.json")),
                include_str!(concat!("../../../ui/data/i18n/", $l, "/doc_text.json")),
            ]
        };
    }
    let src = match lang {
        "ar" => bundle!("ar"),
        "de" => bundle!("de"),
        "es" => bundle!("es"),
        "ja" => bundle!("ja"),
        "ru" => bundle!("ru"),
        _ => bundle!("en"),
    };
    let mut out = BTreeMap::new();
    for s in src {
        let v: Value = serde_json::from_str(s).unwrap();
        for (k, v) in v.as_object().unwrap() {
            out.insert(k.clone(), v.as_str().unwrap_or_default().to_string());
        }
    }
    out
}

pub(super) fn schedule(key: &str, n: usize) -> Table {
    Table {
        title: key.to_string(),
        header: vec!["Mark".into(), "Name".into(), "Size".into(), "Count".into()],
        rows: (0..n)
            .map(|i| {
                vec![
                    format!("{key}{i}"),
                    "Item".into(),
                    "1500 x 1500".into(),
                    "1".into(),
                ]
            })
            .collect(),
        swatches: vec![],
    }
}

/// Model schedules as the editor gives them: one row an element.
fn tables(made: &Made) -> impl Fn(&str) -> Option<Table> {
    let (r, d, w) = (made.rooms, made.doors, made.windows);
    move |k: &str| match k {
        "rooms" => Some(schedule(k, r)),
        "doors" => Some(schedule(k, d)),
        "windows" => Some(schedule(k, w)),
        _ => None,
    }
}

/// A table is never split so that one row stands alone, before or after the cut.
#[test]
fn a_split_table_keeps_two_rows_on_each_part() {
    let reg = Region::of("iso", "A3").unwrap();
    let text = |k: &str| k.to_string();
    let t = |n: usize| Table { title: "T".into(), header: vec!["A".into()], rows: (0..n).map(|i| vec![i.to_string()]).collect(), swatches: vec![] };
    for n in 2..140 {
        let flow = vec![("big".to_string(), t(90)), ("t".to_string(), t(n))];
        for p in flow_tables(&flow, &reg, &text) {
            if let (_, Some(r)) = page_key(&p.key) {
                assert!(r.len() >= 2, "{n}: {}", p.key);
            }
        }
    }
}

/// A stop at any check ends the planning with no plan; without one the plan is the same as ever.
#[test]
fn a_stop_ends_the_planning_of_a_set_at_the_next_view() {
    use ddc_geom::cancel;
    let m = building(2).unwrap().0;
    let none = |_: &str| -> Option<Table> { None };
    let text = |k: &str| k.to_string();
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let plan = |at: Option<u64>| {
        let c0 = cancel::checks();
        cancel::trip_at(at.map(|n| c0 + n));
        let r = cancel::scope(&cancel::Token::new(), || plan_drawing_set(&m, &DsetOptions::default(), &ctx));
        cancel::trip_at(None);
        (r.map(|p| p.plan.sheets.len()).map_err(|e| e.0), cancel::checks() - c0)
    };
    let (whole, all) = plan(None);
    assert!(whole.unwrap() > 3 && all > 10, "{all} checks");
    for at in [1, all / 4, all / 2, all - 1, all] {
        let (r, seen) = plan(Some(at));
        assert_eq!(r.unwrap_err(), "cancelled", "stopped at check {at} of {all}");
        assert!(seen <= all);
    }
}

struct Run {
    m: Model,
    made: Made,
    ids: Vec<i64>,
    paper: String,
    scale: f64,
}

fn run(lang: &str, floors: usize, opt: &DsetOptions) -> Run {
    let (mut m, made) = building(floors).unwrap();
    let cat = catalog(lang);
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let ctx = Ctx {
        units: LengthUnits::Metric,
        schedules: &sched,
        index: None,
        paper: None,
        text: &text,
        refs: None,
    };
    let lv = super::dset::tag_levels(&m).unwrap();
    assert_eq!(lv.len(), floors);
    assert!(m.tag_for_drawings(&lv, &pfx()).unwrap() > 0);
    let p = plan_drawing_set(&m, opt, &ctx).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let a = m.apply_drawing_set(&p.plan).unwrap();
    Run {
        m,
        made,
        ids: a.sheets,
        paper: p.paper,
        scale: p.plan_scale,
    }
}

pub(super) fn ctx_for<'a>(
    text: &'a dyn Fn(&str) -> String,
    sched: &'a dyn Fn(&str) -> Option<Table>,
) -> Ctx<'a> {
    Ctx {
        units: LengthUnits::Metric,
        schedules: sched,
        index: None,
        paper: None,
        text,
        refs: None,
    }
}

#[test]
fn page_keys_and_parts() {
    assert_eq!(page_key("doors@3-9"), ("doors", Some(3..9)));
    assert_eq!(page_key("doors"), ("doors", None));
    assert_eq!(page_key("a@b"), ("a@b", None));
    let t = schedule("doors", 10);
    let p = page_table(t.clone(), Some(4..7), &|_| "cont.".into());
    assert_eq!(p.rows.len(), 3);
    assert_eq!(p.rows[0][0], "doors4");
    assert!(p.title.contains("cont."), "{}", p.title);
    assert_eq!(page_table(t, Some(0..3), &|_| "x".into()).title, "doors");
}

#[test]
fn long_schedules_flow_over_sheets_without_loss() {
    // six 50 mm columns of about 48 and 37 rows fill an A3; 500 rows need a second sheet
    let reg = Region::of("gost", "A3").unwrap();
    let flow = vec![
        ("rooms".to_string(), schedule("rooms", 300)),
        ("doors".to_string(), schedule("doors", 200)),
    ];
    let parts = flow_tables(&flow, &reg, &|k| k.to_string());
    assert!(parts.iter().any(|p| p.page > 0), "A3 cannot hold 500 rows");
    let mut rows = BTreeMap::new();
    for p in &parts {
        let (k, r) = page_key(&p.key);
        let r = r.unwrap_or(0..flow.iter().find(|f| f.0 == k).unwrap().1.rows.len());
        *rows.entry(k.to_string()).or_insert(0) += r.len();
        // every part inside the frame and clear of the title block
        let (x, y) = p.pos;
        assert!(
            y - p.h >= reg.frame[1] - 1e-6 && y <= reg.frame[3] + 1e-6,
            "{p:?}"
        );
        assert!(x >= reg.frame[0] - 1e-6, "{p:?}");
    }
    assert_eq!(rows["rooms"], 300);
    assert_eq!(rows["doors"], 200);
}

/// The GOST title block these tests check (form 3, its fields and its decimal comma); a new set
/// takes the country's, ISO without one.
fn gost_options() -> DsetOptions {
    DsetOptions { standard: "gost".into(), ..Default::default() }
}

#[test]
fn three_storey_set_is_complete_and_clean() {
    let r = run("ru", 3, &gost_options());
    // cover + 3 plans + sections + elevations (+ schedule overflow)
    assert!(r.ids.len() >= 6, "{} sheets", r.ids.len());
    let cat = catalog("ru");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    let rep = check_set(&r.m, &r.ids, &ctx).unwrap();
    assert!(rep.outside.is_empty(), "outside: {:?}", rep.outside);
    assert!(rep.overlaps.is_empty(), "overlaps: {:?}", rep.overlaps);
    assert_eq!(rep.tag_overlaps, 0);
    // 3 plans, 2 sections, 4 elevations
    assert_eq!(rep.views, 9, "{rep:?}");
    let has = |s: &str| rep.texts.iter().any(|t| t == s);
    let has_in = |s: &str| rep.texts.iter().any(|t| t.contains(s));
    // dimensions as built: bays 6000, windows 1500, overall on the faces or the axes
    assert!(has("6000") && has("1500"), "dims");
    assert!(has("18000") || has("18380"), "overall");
    // level marks of every storey on sections and elevations, cut materials hatched
    for (m, mm) in [("3", "300"), ("6", "600"), ("9", "900")] {
        let mark = |sep: &str| format!("+{m}{sep}{mm}");
        assert!(has(&mark(".")) || has(&mark(",")), "level mark +{m}.{mm}");
    }
    assert!(
        rep.level_marks >= 6 * 4,
        "{} level mark texts",
        rep.level_marks
    );
    assert!(rep.hatches > 0, "section cuts are hatched");
    // tags: room numbers and opening marks
    assert!(has_in("101") && has_in("W1") && has_in("D11"), "tags");
    // titles and the title block, in Russian
    let sec = "\u{0420}\u{0430}\u{0437}\u{0440}\u{0435}\u{0437}";
    assert!(
        has_in(&format!("{sec} 1-1")) && has_in(&format!("{sec} 2-2")),
        "sections"
    );
    let elev = "\u{0424}\u{0430}\u{0441}\u{0430}\u{0434} ";
    let elevs = rep.texts.iter().filter(|t| t.starts_with(elev)).count();
    assert!(
        elevs >= 4 && has_in("1\u{2013}4") && has_in("A\u{2013}C"),
        "elevations {elevs}"
    );
    let plan = "\u{041f}\u{043b}\u{0430}\u{043d}: Level 1";
    let first = "\u{0410}\u{0420}-1";
    let author = "\u{0420}\u{0430}\u{0437}\u{0440}\u{0430}\u{0431}.";
    assert!(has_in(plan) && has(first) && has(author), "stamp");
    assert!(
        has("Office building") && has("2026-11-OB"),
        "project fields"
    );
    // schedules: every element once across parts
    let mut rows = BTreeMap::new();
    for &id in &r.ids {
        for (_, p) in r.m.schedule_places(id).unwrap() {
            let (k, range) = page_key(&p.schedule);
            let n = match range {
                Some(x) => x.len(),
                None => sched(k).map(|t| t.rows.len()).unwrap_or(0),
            };
            *rows.entry(k.to_string()).or_insert(0) += n;
        }
    }
    assert_eq!(rows.get("rooms"), Some(&r.made.rooms));
    assert_eq!(rows.get("doors"), Some(&r.made.doors));
    assert_eq!(rows.get("windows"), Some(&r.made.windows));
    assert!((r.scale - 100.0).abs() < 1e-9, "1:{}", r.scale);
    assert!(!r.paper.is_empty());
}

/// Texts of one layer on a composed sheet.
pub(super) fn layer_texts(c: &super::set::Composed, layer: usize) -> Vec<String> {
    c.drawing
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            super::Mark::Text { s, layer: l, .. } if *l == layer => Some(s.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn plans_carry_axes_both_sides_three_chains_and_floor_level() {
    let r = run("ru", 2, &gost_options());
    let cat = catalog("ru");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    // sheets 2 and 3: plans of the ground and the first floor
    for (k, mark) in [(1, "\u{b1}0,000"), (2, "+3,300")] {
        let c = compose_sheet(&r.m, r.ids[k], &ctx).unwrap();
        // axis marks in circles at both ends of every axis
        let grid = layer_texts(&c, super::GRID);
        for l in ["1", "2", "3", "4", "A", "B", "C"] {
            let n = grid.iter().filter(|t| *t == l).count();
            assert_eq!(n, 2, "sheet {k}: axis {l} marked {n} times");
        }
        // three chains outside: openings, axis to axis, overall, on all four sides
        let dims = layer_texts(&c, super::DIMS);
        let bays = dims.iter().filter(|t| *t == "6000").count();
        assert!(bays >= 3 * 2 + 2 * 2, "sheet {k}: {bays} bay sizes");
        let overall = |s: &str| dims.iter().filter(|t| *t == s).count();
        assert!(
            overall("18000") + overall("18380") >= 2,
            "sheet {k}: overall x"
        );
        assert!(
            overall("12000") + overall("12380") >= 2,
            "sheet {k}: overall y"
        );
        assert!(dims.iter().any(|t| t == "1500"), "sheet {k}: opening chain");
        // finished floor level relative to +-0.000, in its frame beside the title
        let lv = layer_texts(&c, super::LEVELS);
        assert!(lv.iter().any(|t| t == mark), "sheet {k}: {lv:?}");
    }
}

#[test]
fn set_prints_to_pdf_and_dxf() {
    let r = run("en", 3, &DsetOptions::default());
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    let pdf = export_sheets_pdf(&r.m, &r.ids, &ctx).unwrap();
    if let Ok(dir) = std::env::var("DDC_DSET_OUT") {
        std::fs::write(format!("{dir}/dset_en.pdf"), &pdf).unwrap();
    }
    let f = PdfFile::parse(&pdf).unwrap();
    assert_eq!(f.page_count(), r.ids.len());
    let p0 = f.page(0).unwrap();
    let all: Vec<&str> = p0.texts.iter().map(|t| t.string.as_str()).collect();
    assert!(all.iter().any(|s| s.contains("A-1")), "{all:?}");
    assert!(all.iter().any(|s| s.contains("Sheet list")), "{all:?}");
    let p1 = f.page(1).unwrap();
    assert!(p1.texts.iter().any(|t| t.string.contains("Level 1 plan")));
    for &id in &r.ids[..2] {
        let c = compose_sheet(&r.m, id, &ctx).unwrap();
        let s = dxf::write_string(&c.drawing.to_dxf());
        let doc = dxf::read_str(&s).unwrap();
        // views in model space, the title block and the sheet list in paper space
        let paper = doc
            .blocks
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case("*Paper_Space"))
            .expect("paper space");
        let texts: Vec<&str> = doc
            .entities
            .iter()
            .chain(&paper.entities)
            .filter_map(|e| match e {
                dxf::Entity::Text(t) => Some(t.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.len() > 10, "{} texts", texts.len());
        assert!(texts.iter().any(|t| t.contains("A-")), "{texts:?}");
    }
}

/// Marks by type, tags and the set run inside an outer transaction (an AI plan's Apply, the
/// command's step), as one undo step; a mark typed by hand is never touched.
#[test]
fn set_runs_inside_an_outer_atomic_step() {
    let (mut m, made) = super::dset_fixture::unmarked_building(2).unwrap();
    let wins = openings(&m, "window");
    let hand = ddc_model::TagHost::Opening(wins[0]);
    m.set_mark(hand, "W7").unwrap();
    let lv = super::dset::tag_levels(&m).unwrap();
    let unmarked = m.unmarked_openings(&lv).unwrap();
    assert_eq!(unmarked, made.doors + made.windows - 1);
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let before = m.sheets().unwrap().len();
    let n = m
        .atomic("outer", |m| {
            let lv = super::dset::tag_levels(m).map_err(|e| ddc_model::Error::Invalid(e.0))?;
            m.tag_for_drawings(&lv, &pfx())?;
            let ctx = ctx_for(&text, &sched);
            let p = plan_drawing_set(m, &DsetOptions::default(), &ctx)
                .map_err(|e| ddc_model::Error::Invalid(e.0))?;
            Ok(m.apply_drawing_set(&p.plan)?.sheets.len())
        })
        .unwrap();
    assert!(n >= 5);
    assert_eq!(m.unmarked_openings(&lv).unwrap(), 0);
    assert_eq!(m.mark(hand).unwrap(), "W7");
    m.undo().unwrap();
    assert_eq!(m.sheets().unwrap().len(), before, "one undo step");
    assert!(
        m.tags(made.levels[0]).unwrap().is_empty(),
        "tags undone too"
    );
    assert_eq!(
        m.unmarked_openings(&lv).unwrap(),
        unmarked,
        "marks undone too"
    );
    assert_eq!(m.mark(hand).unwrap(), "W7");
}

#[test]
fn regeneration_keeps_the_sheets() {
    let mut r = run("en", 2, &DsetOptions::default());
    let first = r.ids.clone();
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    let p = plan_drawing_set(&r.m, &DsetOptions::default(), &ctx).unwrap();
    let again = r.m.apply_drawing_set(&p.plan).unwrap();
    assert_eq!(again.sheets, first);
    let views = r.m.view_defs().unwrap().len();
    // a change to the model: one more storey on top
    let lv = r.made.levels[2];
    let wt = r.made.wall_type;
    r.m.add_walls(&[ddc_model::WallSpec {
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    }])
    .unwrap();
    let p = plan_drawing_set(&r.m, &DsetOptions::default(), &ctx).unwrap();
    let third = r.m.apply_drawing_set(&p.plan).unwrap();
    assert_eq!(third.sheets[0], first[0], "cover kept");
    assert_eq!(&third.sheets[1..3], &first[1..3], "plans kept");
    assert_eq!(third.sheets.len(), first.len() + 1);
    assert_eq!(r.m.view_defs().unwrap().len(), views, "views reused");
    assert_eq!(r.m.drawing_set_sheets().unwrap().len(), third.sheets.len());
}

#[test]
fn options_pick_sheets_paper_and_iso() {
    let opt = DsetOptions {
        sections: false,
        elevations: false,
        schedules: false,
        scale: Some(200.0),
        paper: Some("A2".into()),
        standard: "iso".into(),
        ..Default::default()
    };
    let r = run("en", 2, &opt);
    // cover with the sheet list, two plans
    assert_eq!(r.ids.len(), 3);
    assert_eq!(r.paper, "A2");
    for &id in &r.ids {
        let s = r.m.sheet(id).unwrap();
        assert_eq!((s.paper.as_str(), s.standard.as_str()), ("A2", "iso"));
    }
    let vps = r.m.viewports(r.ids[1]).unwrap();
    assert_eq!(vps.len(), 1);
    assert!((vps[0].1.scale - 200.0).abs() < 1e-9);
}

/// Mark prefixes of the test sets.
pub(super) fn pfx() -> ddc_model::MarkPrefix {
    ddc_model::MarkPrefix {
        door: "D".into(),
        window: "W".into(),
    }
}

fn floor_mark(z: f64) -> String {
    if z.abs() < 1e-9 {
        "\u{b1}0,000".into()
    } else {
        format!("+{z:.3}").replace('.', ",")
    }
}

/// Levels each plan sheet stands for: the typical floor field, else its viewport's level.
fn plan_levels(s: &ddc_model::DsetSheet) -> Vec<i64> {
    match s.def.fields.get(DSET_LEVELS) {
        Some(v) => v.split(',').map(|x| x.parse().unwrap()).collect(),
        None => s
            .viewports
            .iter()
            .filter_map(|v| match v.view {
                DsetRef::Plan { level, .. } => Some(level),
                _ => None,
            })
            .collect(),
    }
}

/// Floors that draw alike share one typical floor plan sheet, titled by its level range and
/// marked with every floor level it stands for; each floor is on exactly one plan.
#[test]
fn alike_floors_make_one_typical_floor_plan() {
    let (mut m, made) = typical_building(5).unwrap();
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let ctx = ctx_for(&text, &sched);
    let lv = super::dset::tag_levels(&m).unwrap();
    m.tag_for_drawings(&lv, &pfx()).unwrap();
    let p = plan_drawing_set(&m, &gost_options(), &ctx).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let plans: Vec<&ddc_model::DsetSheet> = p
        .plan
        .sheets
        .iter()
        .filter(|s| s.key.starts_with("plan:"))
        .collect();
    assert!(
        plans.len() < 5,
        "{} plan sheets for 5 alike floors",
        plans.len()
    );
    let mut covered: Vec<i64> = plans.iter().flat_map(|s| plan_levels(s)).collect();
    covered.sort();
    assert_eq!(covered, made.levels[..5].to_vec());
    let typ: Vec<&&ddc_model::DsetSheet> = plans
        .iter()
        .filter(|s| s.def.fields.contains_key(DSET_LEVELS))
        .collect();
    assert_eq!(typ.len(), 1, "one typical floor");
    let t = typ[0];
    let ids = plan_levels(t);
    assert!(ids.len() >= 2);
    assert_eq!(t.key, format!("plan:{}", ids[0]));
    let first = made.levels.iter().position(|&l| l == ids[0]).unwrap() + 1;
    let last = made
        .levels
        .iter()
        .position(|&l| l == ids[ids.len() - 1])
        .unwrap()
        + 1;
    let want = format!("Typical floor plan (Level {first}\u{2013}{last})");
    assert_eq!(t.def.name, want);
    // applied and drawn: the typical plan marks every floor level it stands for
    let a = m.apply_drawing_set(&p.plan).unwrap();
    let k = p.plan.sheets.iter().position(|s| s.key == t.key).unwrap();
    let c = compose_sheet(&m, a.sheets[k], &ctx).unwrap();
    let marks = layer_texts(&c, super::LEVELS);
    for id in &ids {
        let i = made.levels.iter().position(|l| l == id).unwrap();
        let z = i as f64 * super::dset_fixture::STOREY;
        assert!(
            marks.contains(&floor_mark(z)),
            "{} not in {marks:?}",
            floor_mark(z)
        );
    }
    let rep = check_set(&m, &a.sheets, &ctx).unwrap();
    assert!(rep.outside.is_empty(), "outside: {:?}", rep.outside);
    assert!(rep.overlaps.is_empty(), "overlaps: {:?}", rep.overlaps);
    assert_eq!(rep.tag_overlaps, 0, "{rep:?}");
}

/// A typical floor plan shows no room number of one floor only: the part every floor
/// shares (".01") and a note that reads it back to the first and the last floor's numbers.
#[test]
fn typical_floor_room_numbers_hold_for_every_floor() {
    for lang in ["en", "ru"] {
        let (mut m, made) = typical_building(5).unwrap();
        let cat = catalog(lang);
        let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
        let sched = tables(&made);
        let ctx = ctx_for(&text, &sched);
        let lv = super::dset::tag_levels(&m).unwrap();
        m.tag_for_drawings(&lv, &pfx()).unwrap();
        let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
        let k = p
            .plan
            .sheets
            .iter()
            .position(|s| s.def.fields.contains_key(DSET_LEVELS))
            .expect("a typical floor");
        let ids = plan_levels(&p.plan.sheets[k]);
        let a = m.apply_drawing_set(&p.plan).unwrap();
        let c = compose_sheet(&m, a.sheets[k], &ctx).unwrap();
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        let numbers = |lv: i64| -> Vec<String> {
            let mut q = m
                .sql()
                .prepare("SELECT number FROM room WHERE level=?1 ORDER BY number")
                .unwrap();
            q.query_map([lv], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let all: Vec<String> = ids.iter().flat_map(|&l| numbers(l)).collect();
        assert!(all.len() >= 2 * made.rooms / 5, "{all:?}");
        let words: Vec<String> = layer_texts(&c, super::TAGS)
            .iter()
            .flat_map(|t| t.split_whitespace().map(str::to_string).collect::<Vec<_>>())
            .collect();
        for n in &all {
            assert!(
                !words.contains(n),
                "{lang}: room number {n} of one floor on the plan"
            );
        }
        assert!(words.iter().any(|w| w == ".01"), "{lang}: {words:?}");
        let (first, last) = (numbers(ids[0]), numbers(ids[ids.len() - 1]));
        let note = text("dset.note.room_numbers");
        let head = note.split('{').next().unwrap();
        let titles = layer_texts(&c, super::TITLES);
        let line = titles
            .iter()
            .find(|t| t.starts_with(head))
            .unwrap_or_else(|| panic!("{lang}: no room note in {titles:?}"));
        let names = |ns: &[String]| ns.iter().any(|n| line.contains(n.as_str()));
        assert!(names(&first) && names(&last), "{line}");
        let rep = check_set(&m, &a.sheets, &ctx).unwrap();
        assert!(rep.outside.is_empty(), "outside: {:?}", rep.outside);
        assert!(rep.overlaps.is_empty(), "overlaps: {:?}", rep.overlaps);
    }
}

/// Ids of the openings of `kind`, in the order the fixture made them.
fn openings(m: &Model, kind: &str) -> Vec<i64> {
    let mut st = m
        .sql()
        .prepare("SELECT id FROM opening WHERE kind=?1 ORDER BY id")
        .unwrap();
    let ids = st.query_map([kind], |r| r.get(0)).unwrap();
    ids.map(Result::unwrap).collect()
}

/// Doors and windows without a mark take their type's mark on the levels a set tags: a type
/// marked by hand keeps that mark, others the prefix and the first free number.
#[test]
fn unmarked_openings_take_their_type_mark() {
    let (mut m, made) = super::dset_fixture::unmarked_building(2).unwrap();
    let (doors, wins) = (openings(&m, "door"), openings(&m, "window"));
    m.set_mark(ddc_model::TagHost::Opening(wins[0]), "W7")
        .unwrap();
    let mark = |m: &Model, id: i64| m.mark(ddc_model::TagHost::Opening(id)).unwrap();
    m.tag_for_drawings(&made.levels[..1], &pfx()).unwrap();
    // the fixture's first floor: 10 windows and 7 doors, each of one size
    assert!(wins[..10].iter().all(|&w| mark(&m, w) == "W7"));
    assert!(doors[..7].iter().all(|&d| mark(&m, d) == "D1"));
    assert!(
        wins[10..].iter().all(|&w| mark(&m, w).is_empty()),
        "other levels stay"
    );
    let lv = made.levels[..1].to_vec();
    assert_eq!(m.mark_by_type(&lv, &pfx()).unwrap(), 0);
}

/// An unmarked building's set: no tag text on another text of a view (section heads beyond
/// the dimension chains, tags clear of dimension figures, axes and areas), no tag without
/// a mark, and room areas in the unit of the sheet's language.
#[test]
fn set_texts_stay_clear_of_each_other() {
    let (en_unit, ru_unit) = ("m\u{b2}", "\u{43c}\u{b2}");
    for (lang, unit, other) in [("en", en_unit, ru_unit), ("ru", ru_unit, en_unit)] {
        let (mut m, made) = super::dset_fixture::unmarked_building(3).unwrap();
        let cat = catalog(lang);
        let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
        let sched = tables(&made);
        let ctx = ctx_for(&text, &sched);
        let prefix = super::dset::mark_prefix(&text);
        let lv = super::dset::tag_levels(&m).unwrap();
        m.tag_for_drawings(&lv, &prefix).unwrap();
        let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
        let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
        let rep = check_set(&m, &ids, &ctx).unwrap();
        assert_eq!(rep.tag_overlaps, 0, "{lang}: {:?}", rep.tag_pairs);
        assert!(rep.outside.is_empty(), "{lang}: {:?}", rep.outside);
        assert!(rep.overlaps.is_empty(), "{lang}: {:?}", rep.overlaps);
        assert!(
            !rep.texts.iter().any(|t| t == "?"),
            "{lang}: a tag without a mark"
        );
        let (door, win) = (format!("{}1", prefix.door), format!("{}1", prefix.window));
        assert!(
            rep.texts.contains(&door) && rep.texts.contains(&win),
            "{lang}"
        );
        assert!(rep.texts.iter().any(|t| t.ends_with(unit)), "{lang}: areas");
        assert!(
            !rep.texts.iter().any(|t| t.contains(other)),
            "{lang}: area unit"
        );
    }
}

/// A 40 storey building: the plans stay at 1:100 on their paper while the tall sections and
/// elevations alone go coarser; the middle floors are one typical floor plan.
#[test]
fn a_tall_building_keeps_its_plans_at_one_to_one_hundred() {
    let (mut m, made) = typical_building(40).unwrap();
    let cat = catalog("ru");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let ctx = ctx_for(&text, &sched);
    let lv = super::dset::tag_levels(&m).unwrap();
    m.tag_for_drawings(&lv, &pfx()).unwrap();
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    assert!(
        (p.plan_scale - 100.0).abs() < 1e-9,
        "plans 1:{}",
        p.plan_scale
    );
    assert!(p.view_scale > p.plan_scale, "views 1:{}", p.view_scale);
    let plans: Vec<&ddc_model::DsetSheet> = p
        .plan
        .sheets
        .iter()
        .filter(|s| s.key.starts_with("plan:"))
        .collect();
    assert!(plans.len() <= 4, "{} plan sheets", plans.len());
    let longest = plans.iter().map(|s| plan_levels(s).len()).max().unwrap();
    assert!(longest >= 37, "typical floor of {longest} levels");
    let typical = "\u{041f}\u{043b}\u{0430}\u{043d} \u{0442}\u{0438}\u{043f}\u{043e}\u{0432}";
    assert!(plans.iter().any(|s| s.def.name.starts_with(typical)));
    for s in &p.plan.sheets {
        for v in &s.viewports {
            let want = match v.view {
                DsetRef::Plan { .. } => p.plan_scale,
                _ => p.view_scale,
            };
            assert!((v.scale - want).abs() < 1e-9, "{}: 1:{}", v.title, v.scale);
        }
    }
    let a = m.apply_drawing_set(&p.plan).unwrap();
    let rep = check_set(&m, &a.sheets, &ctx).unwrap();
    assert!(rep.outside.is_empty(), "outside: {:?}", rep.outside);
    assert!(rep.overlaps.is_empty(), "overlaps: {:?}", rep.overlaps);
    assert_eq!(rep.tag_overlaps, 0, "{rep:?}");
}

/// A ten storey building in each language the sheets are shown in: a plan per level, two
/// sections, four elevations, the schedules and the title blocks, every view clear of the
/// others and no text of a view on another one (dimension figures, tags, axes, levels, titles).
#[test]
fn a_ten_storey_set_keeps_every_text_clear_in_each_language() {
    for lang in ["en", "de", "es", "ar", "ja", "ru"] {
        let r = run(lang, 10, &DsetOptions::default());
        let cat = catalog(lang);
        let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
        let sched = tables(&r.made);
        let ctx = ctx_for(&text, &sched);
        if let Ok(dir) = std::env::var("DDC_DSET_OUT") {
            let pdf = export_sheets_pdf(&r.m, &r.ids, &ctx).unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(format!("{dir}/dset10_{lang}.pdf"), &pdf).unwrap();
        }
        let rep = check_set(&r.m, &r.ids, &ctx).unwrap();
        assert!(rep.outside.is_empty(), "{lang}: {:?}", rep.outside);
        assert!(rep.overlaps.is_empty(), "{lang}: {:?}", rep.overlaps);
        assert_eq!(rep.tag_overlaps, 0, "{lang}: {:?}", rep.tag_pairs);
        assert_eq!(rep.text_overlaps, 0, "{lang}: {:?}", rep.text_pairs);
        assert_eq!(rep.bubble_hits, 0, "{lang}: {:?}", rep.bubble_pairs);
        assert!(rep.views >= 10 + 2 + 4, "{lang}: {} views", rep.views);
        assert!(rep.schedules >= 3, "{lang}: {} schedules", rep.schedules);
        assert!(
            rep.hatches > 0 && rep.level_marks > 0,
            "{lang}: hatches {} level marks {}",
            rep.hatches,
            rep.level_marks
        );
    }
}

/// Three storeys without marks as a model drawn without them comes, in each language: no
/// text of a view on another one.
#[test]
fn a_three_storey_set_keeps_every_text_clear_in_each_language() {
    for lang in ["en", "de", "es", "ar", "ja", "ru"] {
        let (mut m, made) = super::dset_fixture::unmarked_building(3).unwrap();
        let cat = catalog(lang);
        let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
        let sched = tables(&made);
        let ctx = ctx_for(&text, &sched);
        let prefix = super::dset::mark_prefix(&text);
        let lv = super::dset::tag_levels(&m).unwrap();
        m.tag_for_drawings(&lv, &prefix).unwrap();
        let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
        let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
        if let Ok(dir) = std::env::var("DDC_DSET_OUT") {
            let pdf = export_sheets_pdf(&m, &ids, &ctx).unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(format!("{dir}/dset3_{lang}.pdf"), &pdf).unwrap();
        }
        let rep = check_set(&m, &ids, &ctx).unwrap();
        assert_eq!(rep.tag_overlaps, 0, "{lang}: {:?}", rep.tag_pairs);
        assert_eq!(rep.text_overlaps, 0, "{lang}: {:?}", rep.text_pairs);
        assert_eq!(rep.bubble_hits, 0, "{lang}: {:?}", rep.bubble_pairs);
        assert!(rep.outside.is_empty(), "{lang}: {:?}", rep.outside);
        assert!(rep.overlaps.is_empty(), "{lang}: {:?}", rep.overlaps);
    }
}

/// The routine a person or the assistant runs without the drawing set: dimensions and tags of
/// every level of a ten storey building, then a plan sheet per level. No text of a plan lies
/// on another one: dimension figures, tags of doors, windows and rooms, axes.
#[test]
fn own_plan_sheets_of_ten_storeys_keep_dimensions_and_tags_apart() {
    use ddc_model::{SheetDef, TagCat};
    let (mut m, made) = building(10).unwrap();
    let cats = [TagCat::Room, TagCat::Door, TagCat::Window];
    // the top level is the roof line, with no walls to dimension
    let plans = &made.levels[..10];
    for &lv in plans {
        assert!(!m.auto_dimension(lv).unwrap().is_empty());
        assert!(!m.tag_all(lv, &cats, true).unwrap().is_empty());
    }
    let mut tpl = SheetDef::new("A-101", "Plan");
    tpl.paper = "A1".into();
    let (_, ids) = m
        .add_plan_sheet_set("Plans", &tpl, plans, 100.0, (380.0, 330.0))
        .unwrap();
    assert_eq!(ids.len(), 10);
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let ctx = ctx_for(&text, &sched);
    if let Ok(dir) = std::env::var("DDC_DSET_OUT") {
        let pdf = export_sheets_pdf(&m, &ids[..2], &ctx).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/own10_en.pdf"), &pdf).unwrap();
    }
    let rep = check_set(&m, &ids, &ctx).unwrap();
    assert!(rep.outside.is_empty(), "{:?}", rep.outside);
    assert_eq!(rep.tag_overlaps, 0, "{:?}", rep.tag_pairs);
    assert_eq!(rep.text_overlaps, 0, "{:?}", rep.text_pairs);
    assert_eq!(rep.bubble_hits, 0, "{:?}", rep.bubble_pairs);
    for k in 0..2 {
        let c = compose_sheet(&m, ids[k], &ctx).unwrap();
        let n = |layer: usize| text_rects(&c, &[layer]).len();
        assert!(n(super::DIMS) >= 10 && n(super::TAGS) >= 17, "sheet {k}");
    }
}

#[test]
fn level_ranges_name_the_shared_words_once() {
    use super::dset::level_range;
    assert_eq!(level_range("Level 2", "Level 40"), "Level 2\u{2013}40");
    assert_eq!(level_range("Level 12", "Level 13"), "Level 12\u{2013}13");
    let floor = "\u{042d}\u{0442}\u{0430}\u{0436} ";
    assert_eq!(
        level_range(&format!("{floor}2"), &format!("{floor}40")),
        format!("{floor}2\u{2013}40")
    );
    assert_eq!(level_range("Ground", "Roof"), "Ground \u{2013} Roof");
}

/// Axes lettered in Cyrillic (GOST 21.101): elevations read by their end axes, as seen.
#[test]
fn elevations_are_titled_by_cyrillic_end_axes() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("1", 0.0).unwrap();
    m.add_level("2", 3.3).unwrap();
    let layer = LayerSpec {
        material: "brick".into(),
        thickness: 0.38,
    };
    let wt = m.add_wall_type("Brick 380", &[layer]).unwrap();
    let pts = [(0.0, 0.0), (18.0, 0.0), (18.0, 12.0), (0.0, 12.0)];
    let specs: Vec<WallSpec> = (0..4)
        .map(|k| WallSpec {
            a: pts[k],
            b: pts[(k + 1) % 4],
            level: lv,
            base_offset: 0.0,
            height: 3.3,
            wall_type: wt,
            offset0: None,
        })
        .collect();
    m.add_walls(&specs).unwrap();
    for (n, x) in ["1", "2", "3", "4"].iter().zip([0.0, 6.0, 12.0, 18.0]) {
        m.add_grid(&GridSpec::line(n, (x, -2.5), (x, 14.5)))
            .unwrap();
    }
    let rows = ["\u{0410}", "\u{0411}", "\u{0412}", "\u{0413}"];
    for (n, y) in rows.iter().zip([0.0, 4.0, 8.0, 12.0]) {
        m.add_grid(&GridSpec::line(n, (-2.5, y), (20.5, y)))
            .unwrap();
    }
    let cat = catalog("ru");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = |_: &str| None::<Table>;
    let ctx = ctx_for(&text, &sched);
    let opt = DsetOptions {
        sections: false,
        schedules: false,
        ..Default::default()
    };
    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    let elev = "\u{0424}\u{0430}\u{0441}\u{0430}\u{0434} ";
    let titles: Vec<String> = p
        .plan
        .sheets
        .iter()
        .flat_map(|s| s.viewports.iter().map(|v| v.title.clone()))
        .filter(|t| t.starts_with(elev))
        .collect();
    assert_eq!(titles.len(), 4, "{titles:?}");
    let (a, g) = (rows[0], rows[3]);
    for ends in [
        "1\u{2013}4".to_string(),
        "4\u{2013}1".to_string(),
        format!("{a}\u{2013}{g}"),
        format!("{g}\u{2013}{a}"),
    ] {
        assert!(
            titles.contains(&format!("{elev}{ends}")),
            "{ends}: {titles:?}"
        );
    }
}

// ---- documentation: internal dimensions, area and finishes schedules, the whole set ----

/// Texts of the layers of one composed sheet as (rect, string).
fn text_rects(c: &super::set::Composed, layers: &[usize]) -> Vec<([f64; 4], String)> {
    c.drawing
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            super::Mark::Text { pos, h, rot, s, layer } if layers.contains(layer) => {
                Some((super::annot::text_rect(*pos, *h, *rot, s), s.clone()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn plans_dimension_partitions_and_rooms_and_no_text_overlaps() {
    let r = run("en", 2, &DsetOptions::default());
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    for (k, &lv) in r.made.levels[..2].iter().enumerate() {
        // the model gives internal chains on every plan: the partition openings and the rooms
        let v = r
            .m
            .plan_view(&ddc_model::PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] })
            .unwrap();
        let inner: Vec<f64> = v
            .prims
            .iter()
            .filter_map(|p| match p {
                ddc_model::ViewPrim::Dim { chain, value, .. } if *chain >= ddc_model::INNER_CHAIN => {
                    Some(*value)
                }
                _ => None,
            })
            .collect();
        let doors = inner.iter().filter(|v| (**v - 0.9).abs() < 1e-9).count();
        assert_eq!(doors, 7, "level {k}: one size per partition door");
        // six rooms, each crossed once each way
        let clear = inner.iter().filter(|v| **v > 5.7).count();
        assert!(clear >= 12, "level {k}: {clear} clear room sizes in {inner:?}");

        // on the sheet: the sizes are there and no two texts of dimensions and tags touch
        let c = compose_sheet(&r.m, r.ids[k + 1], &ctx).unwrap();
        let ts = text_rects(&c, &[super::DIMS, super::TAGS]);
        let sizes = |s: &str| ts.iter().filter(|t| t.1 == s).count();
        assert!(sizes("900") >= 7, "sheet {k}: {} door sizes drawn", sizes("900"));
        assert!(sizes("5750") >= 4, "sheet {k}: room sizes");
        // the tag of every room names its finish at the plan scale of the set
        let carpet = ts.iter().filter(|t| t.1 == "Carpet tile").count();
        assert!(carpet >= 5, "sheet {k}: {carpet} finishes on tags");
        let rects: Vec<[f64; 4]> = ts.iter().map(|t| t.0).collect();
        let over = ddc_geom::label::total_overlap(&rects);
        assert!(over < 1e-6, "sheet {k}: texts overlap by {over} mm2");
    }
}

fn number(cell: &str) -> f64 {
    cell.replace(',', ".").parse().unwrap_or(f64::NAN)
}

#[test]
fn area_schedule_equals_the_model_areas_by_each_method() {
    let floors = 3;
    let (mut m, made) = building(floors).unwrap();
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    // rooms as the model measures them: the stair hall of each storey and five offices
    let mut hall = 0.0;
    let mut offices = 0.0;
    for lv in &made.levels[..floors] {
        let ids: Vec<i64> = m
            .plan_view(&ddc_model::PlanViewSpec { level: *lv, cut_height: 1.2, grids: vec![] })
            .unwrap()
            .prims
            .iter()
            .filter_map(|p| match p {
                ddc_model::ViewPrim::RoomTag { room, .. } => Some(*room),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 6);
        for (n, id) in ids.iter().enumerate() {
            let a = m.room_quantities(*id).unwrap().unwrap().area;
            if n == 0 { hall += a } else { offices += a }
        }
    }
    let net = hall + offices;
    // outer walls 0.38 on the 18 x 12 rectangle
    let (outer, inner) = (18.38 * 12.38, 17.62 * 11.62);
    for (pack, want) in [
        ("generic", net),
        ("ru", net),
        ("de", offices),
        ("uk", floors as f64 * inner),
        ("us", floors as f64 * outer),
    ] {
        m.set_norm_locale(&ddc_model::checks::NormLocale { pack: pack.into(), ..Default::default() })
            .unwrap();
        let t = super::dset_area::areas(&m, &text).unwrap();
        let last = t.rows.last().unwrap();
        let got = number(last.last().unwrap());
        assert!((got - want).abs() < 0.006 * floors as f64, "{pack}: table {got} vs model {want}");
        // every storey has its rows and a storey total
        for lv in 1..=floors {
            let name = format!("Level {lv}");
            assert!(
                t.rows.iter().any(|r| r[0] == name && r[1] == "Storey total"),
                "{pack}: no total for {name}"
            );
        }
        assert!(t.title.contains(pack), "{}", t.title);
    }
}

#[test]
fn drawing_set_has_every_storey_section_elevation_and_the_new_schedules() {
    let r = run("en", 3, &DsetOptions::default());
    let names: Vec<String> = r.m.sheets().unwrap().into_iter().map(|s| s.1.name).collect();
    for lv in 1..=3 {
        assert!(
            names.iter().any(|n| n.contains(&format!("Level {lv} plan"))),
            "no plan of Level {lv}: {names:?}"
        );
    }
    assert!(names.iter().any(|n| n.contains("Section")), "{names:?}");
    assert!(names.iter().any(|n| n.contains("elevation") || n.contains("Elevation")), "{names:?}");
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let areas = super::dset_area::areas(&r.m, &text).unwrap();
    let fin = super::dset_area::finishes(&r.m, &text).unwrap();
    assert_eq!(fin.rows.len(), r.made.rooms, "a finishes row per room");
    // every row of both schedules is on some sheet, once
    let mut rows = BTreeMap::new();
    for &id in &r.ids {
        for (_, p) in r.m.schedule_places(id).unwrap() {
            let (k, range) = page_key(&p.schedule);
            let whole = match k {
                "areas" => areas.rows.len(),
                "finishes" => fin.rows.len(),
                _ => 0,
            };
            *rows.entry(k.to_string()).or_insert(0) += range.map_or(whole, |x| x.len());
        }
    }
    assert_eq!(rows.get("areas"), Some(&areas.rows.len()), "{rows:?}");
    assert_eq!(rows.get("finishes"), Some(&fin.rows.len()), "{rows:?}");
}

/// A draft gone wrong: a small house, a hall a hundred kilometres wide beside it, axes as long and
/// a dozen storeys. The set is planned and drawn with as many marks as sheets hold, not as many as
/// the extent asks for.
#[test]
fn a_model_kilometres_wide_is_drawn_with_few_marks() {
    let (mut m, made) = building(1).unwrap();
    let (lv, wt) = (made.levels[0], made.wall_type);
    let pts = [(1e3, 0.0), (1e5, 0.0), (1e5, 1e5), (1e3, 1e5)];
    let walls: Vec<WallSpec> = (0..4)
        .map(|k| WallSpec { a: pts[k], b: pts[(k + 1) % 4], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .collect();
    m.add_walls(&walls).unwrap();
    m.add_room(&ddc_model::RoomSpec { level: lv, name: "Hall".into(), number: "1".into(), point: (2e3, 2e3), height: 2.5 }).unwrap();
    m.add_grid(&GridSpec::line("Z", (500.0, -1e5), (500.0, 1e5))).unwrap();
    for k in 0..12 {
        m.add_level(&format!("Upper {k}"), 10.0 + 3.0 * f64::from(k)).unwrap();
    }
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let ctx = ctx_for(&text, &sched);
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    for id in m.apply_drawing_set(&p.plan).unwrap().sheets {
        let n = compose_sheet(&m, id, &ctx).unwrap().drawing.marks.len();
        assert!(n < 60_000, "{}: {n} marks", m.sheet(id).unwrap().name);
    }
}

fn form(m: &mut Model, lv: i64, r: [f64; 4], z: (f64, f64)) {
    use ddc_geom::v2;
    use ddc_model::{SolidForm, SolidFrame, SolidSection, SolidSpec};
    let ring = vec![v2(r[0], r[1]), v2(r[2], r[1]), v2(r[2], r[3]), v2(r[0], r[3])];
    m.add_solid(&SolidSpec {
        level: lv,
        name: "form".into(),
        void: false,
        material: "stone".into(),
        ifc: None,
        frame: SolidFrame::default(),
        form: SolidForm::Extrusion { profile: SolidSection::polygon(ring), start: z.0, end: z.1 },
    })
    .unwrap();
}

#[test]
fn a_model_of_forms_alone_gets_plan_sections_and_elevations() {
    // a bridge-like model: piers, a deck and parapets, one level, no walls or rooms
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("Level 1", 0.0).unwrap();
    for x in [0.0, 14.0, 28.0] {
        form(&mut m, lv, [x, 0.0, x + 2.0, 6.0], (0.0, 4.0));
    }
    form(&mut m, lv, [0.0, 0.0, 30.0, 6.0], (4.0, 5.0));
    for y in [0.0, 5.7] {
        form(&mut m, lv, [0.0, y, 30.0, y + 0.3], (5.0, 6.1));
    }
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = |_: &str| None;
    let ctx = ctx_for(&text, &sched);
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    let vps: Vec<&ddc_model::DsetViewport> =
        p.plan.sheets.iter().flat_map(|s| &s.viewports).collect();
    assert!(vps.iter().any(|v| v.view == DsetRef::Plan { level: lv, cut: ddc_model::DEFAULT_CUT }));
    let kinds: Vec<ddc_model::ViewKind> = vps
        .iter()
        .filter_map(|v| match v.view {
            DsetRef::Def(k) => Some(p.plan.views[k].kind),
            _ => None,
        })
        .collect();
    assert!(kinds.contains(&ddc_model::ViewKind::Section), "{kinds:?}");
    assert!(kinds.contains(&ddc_model::ViewKind::Elevation), "{kinds:?}");
    // the views span the whole model, not a wall extent
    for s in p.plan.views.iter().filter(|s| s.kind == ddc_model::ViewKind::Elevation) {
        let len = ((s.b.0 - s.a.0).powi(2) + (s.b.1 - s.a.1).powi(2)).sqrt();
        assert!(len >= 6.0, "{} spans {len}", s.name);
    }
    let a = m.apply_drawing_set(&p.plan).unwrap();
    assert!(!a.sheets.is_empty());
}

#[test]
fn a_model_with_nothing_to_draw_says_what_to_add() {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("Level 1", 0.0).unwrap();
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = |_: &str| None;
    let e = plan_drawing_set(&m, &DsetOptions::default(), &ctx_for(&text, &sched)).unwrap_err();
    assert!(e.0.contains("place elements on a level"), "{}", e.0);
}

#[test]
fn stamp_options_reach_every_sheet_of_the_set() {
    let opt = DsetOptions {
        stamp: [("name", "House, working drawings"), ("author", "A. Smith")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into(),
        ..gost_options()
    };
    let r = run("en", 1, &opt);
    assert!(!r.ids.is_empty());
    for id in &r.ids {
        let f = r.m.sheet(*id).unwrap().fields;
        assert_eq!(f.get("object").map(String::as_str), Some("House, working drawings"));
        assert_eq!(f.get("developer").map(String::as_str), Some("A. Smith"));
    }
    // the project information stays untouched
    assert_ne!(r.m.project_fields().unwrap().get("name").map(String::as_str), Some("House, working drawings"));
}

/// Level marks of sections and elevations keep their labels inside the viewport: a long level
/// name ("Attic", "Basement") reaches past the line end by more than the plain margin.
#[test]
fn level_labels_stay_inside_their_viewport() {
    let r = run("ru", 3, &DsetOptions::default());
    let cat = catalog("ru");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let (made, ctx_t) = (tables(&r.made), &text);
    let ctx = ctx_for(ctx_t, &made);
    let mut seen = 0;
    for id in &r.ids {
        let c = super::set::compose_sheet(&r.m, *id, &ctx).unwrap();
        for (k, p) in c.placed.iter().enumerate() {
            let q = p.rect;
            for (vp, m) in &c.drawing.marks {
                if *vp != Some(k) || !matches!(m, super::Mark::Text { layer, .. } if *layer == super::LEVELS) {
                    continue;
                }
                seen += 1;
                let b = super::dset::mark_box(m);
                assert!(b[2] <= q[0] + q[2] + 1e-6, "label {m:?} ends at {} past viewport {q:?}", b[2]);
            }
        }
    }
    assert!(seen > 0, "no level labels on the sheets");
}

/// A set put again over its own unchanged drawings leaves every row of every table as it was.
#[test]
fn a_reapplied_set_changes_no_content() {
    let mut r = run("en", 2, &DsetOptions::default());
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    let base = std::env::temp_dir().join(format!("dset_same_{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&base);
    r.m.snapshot_to(&base).unwrap();
    let mut put = |m: &mut Model| {
        let lv = super::dset::tag_levels(m).unwrap();
        m.tag_for_drawings(&lv, &pfx()).unwrap();
        let p = plan_drawing_set(m, &DsetOptions::default(), &ctx).unwrap();
        m.apply_drawing_set(&p.plan).unwrap();
        m.same_content(&base).unwrap()
    };
    let again = put(&mut r.m);
    // the control: a drawing changed by hand
    let id = r.m.sheets().unwrap()[0].0;
    r.m.sql().execute("UPDATE sheet SET name = name || 'x' WHERE id = ?1", [id]).unwrap();
    let edited = r.m.same_content(&base).unwrap();
    let _ = std::fs::remove_file(&base);
    assert!(again && !edited, "{again} {edited}");
}

/// `ddc` prints JSON for scripts: the drawing-set code writes nothing to the terminal itself.
#[test]
fn drawing_set_code_prints_no_debug_lines() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/sheets");
    let mut hits = vec![];
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.contains("tests") {
            continue;
        }
        let src = std::fs::read_to_string(&p).unwrap();
        for (i, l) in src.lines().enumerate() {
            if ["eprintln!(", "println!(", "dbg!("].iter().any(|m| l.contains(m)) {
                hits.push(format!("{name}:{}: {}", i + 1, l.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "debug output in the drawing-set code:\n{}", hits.join("\n"));
}

/// A flat solid of `material` over `r` (x0, y0, x1, y1), 0.3 m deep under the level.
fn ground(m: &mut Model, lv: i64, r: [f64; 4], material: &str) {
    use ddc_geom::v2;
    use ddc_model::{SolidForm, SolidFrame, SolidSection, SolidSpec};
    let ring = vec![v2(r[0], r[1]), v2(r[2], r[1]), v2(r[2], r[3]), v2(r[0], r[3])];
    m.add_solid(&SolidSpec {
        level: lv,
        name: "site".into(),
        void: false,
        material: material.into(),
        ifc: None,
        frame: SolidFrame::default(),
        form: SolidForm::Extrusion { profile: SolidSection::polygon(ring), start: -0.3, end: 0.0 },
    })
    .unwrap();
}

/// The office on a 600 m lawn with a bed of planting soil 380 m off (#70): every view frames
/// the building, so the plans stay at 1:100 and no view leaves the frame.
#[test]
fn a_building_on_a_large_site_is_drawn_without_the_site() {
    let (mut m, made) = building(2).unwrap();
    let lv = m.level_list().unwrap()[0].0;
    ground(&mut m, lv, [-300.0, -300.0, 300.0, 300.0], "Grass");
    ground(&mut m, lv, [380.0, 0.0, 400.0, 20.0], "Planting soil");
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let ctx = ctx_for(&text, &sched);
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert!((p.plan_scale - 100.0).abs() < 1e-9, "plans 1:{}", p.plan_scale);
    assert!(p.view_scale <= 200.0, "sections and elevations 1:{}", p.view_scale);
    // the ground floor plan, sections and elevations show the site and are cut to the building;
    // the upper plans show none of it
    let mut cut = 0;
    for v in p.plan.sheets.iter().flat_map(|s| &s.viewports) {
        if let Some(c) = v.crop {
            assert!(c[2] - c[0] < 100.0 && c[3] - c[1] < 100.0, "{}: crop {c:?}", v.title);
            cut += 1;
        }
        let first = matches!(v.view, DsetRef::Plan { level, .. } if level == lv);
        assert!(v.crop.is_some() || !(first || matches!(v.view, DsetRef::Def(_))), "{}: not cut to the building", v.title);
    }
    assert!(cut >= 7, "{cut} views cut");
    let a = m.apply_drawing_set(&p.plan).unwrap();
    let rep = check_set(&m, &a.sheets, &ctx).unwrap();
    assert!(rep.outside.is_empty(), "outside: {:?}", rep.outside);
    assert!(rep.overlaps.is_empty(), "overlaps: {:?}", rep.overlaps);
}

/// Paving, gravel paths and an asphalt car park around the building are its site, as a lawn is:
/// the plans stay at 1:100 and every view is cut to the building.
#[test]
fn paving_gravel_and_asphalt_around_the_building_are_its_site() {
    let (mut m, made) = building(2).unwrap();
    let lv = m.level_list().unwrap()[0].0;
    ground(&mut m, lv, [-150.0, -150.0, 150.0, 150.0], "Paving");
    ground(&mut m, lv, [-250.0, -20.0, -150.0, 20.0], "Gravel");
    ground(&mut m, lv, [150.0, -60.0, 300.0, 60.0], "Asphalt");
    let site = m.site_elements().unwrap();
    assert_eq!(site.iter().filter(|s| s.0 == "solid").count(), 3, "{site:?}");
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx_for(&text, &sched)).unwrap();
    assert!((p.plan_scale - 100.0).abs() < 1e-9, "plans 1:{}", p.plan_scale);
    assert!(p.view_scale <= 200.0, "sections and elevations 1:{}", p.view_scale);
}

/// The labels alone give the same room numbers as the whole plan they are read from.
#[test]
fn plan_tags_are_the_labels_of_the_plan() {
    let (m, _) = building(2).unwrap();
    for (level, ..) in m.level_list().unwrap() {
        let whole = m.plan_view(&ddc_model::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap();
        let labels = ddc_model::PlanView { prims: m.plan_tags(level).unwrap(), bbox: [0.0; 4] };
        let of = super::dset_rooms::room_numbers;
        assert_eq!(format!("{:?}", of(&labels)), format!("{:?}", of(&whole)));
    }
}

/// Paving slabs and lawns of the library about the building are its site as well.
#[test]
fn paving_components_around_the_building_are_its_site() {
    let (mut m, _) = building(2).unwrap();
    let lv = m.level_list().unwrap()[0].0;
    let h = m.building_bbox().unwrap().unwrap();
    let mut specs = vec![];
    for family in ["Paving Slab", "Lawn"] {
        let f = m.load_library_family(family).unwrap();
        let t: i64 = m.sql().query_row("SELECT id FROM comp_type WHERE family = ?1 ORDER BY id LIMIT 1", [f], |r| r.get(0)).unwrap();
        specs.push(ddc_model::CompSpec::at(lv, t, h[2] + 40.0, h[1]));
    }
    let ids = m.add_components(&specs).unwrap();
    let site = m.site_elements().unwrap();
    for id in ids {
        assert!(site.contains(&("comp", id)), "{id} of {site:?}");
    }
}

/// The bubble of an axis stands outside every dimension chain of its side, so no dimension
/// line runs through the axis name.
#[test]
fn axis_bubbles_stand_outside_the_dimension_chains() {
    let (mut m, made) = building(2).unwrap();
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let ctx = ctx_for(&text, &sched);
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    let mut seen = 0;
    for id in ids {
        let c = super::set::compose_sheet(&m, id, &ctx).unwrap();
        let boxes = |layer: usize, ring: bool| -> Vec<[f64; 4]> {
            let of = |(v, k): &(Option<usize>, super::Mark)| match k {
                super::Mark::Line { pts, closed, layer: l, .. } if v.is_some() && *l == layer && *closed == ring && (!ring || pts.len() > 8) => {
                    Some(super::dset::mark_box(k))
                }
                _ => None,
            };
            c.drawing.marks.iter().filter_map(of).collect()
        };
        let (bubbles, lines) = (boxes(super::GRID, true), boxes(super::DIMS, false));
        for b in &bubbles {
            seen += 1;
            let hit = lines.iter().find(|l| l[0] < b[2] && b[0] < l[2].max(l[0] + 1e-9) && l[1] < b[3] && b[1] < l[3].max(l[1] + 1e-9));
            assert!(hit.is_none(), "{}: a dimension line {hit:?} runs through the bubble {b:?}", m.sheet(id).unwrap().number);
        }
    }
    assert!(seen > 8, "{seen} bubbles");
}

/// A view alone on a sheet stands in the middle of the room beside the title block, full
/// height, not in the middle of the whole sheet (#72).
#[test]
fn a_lone_view_is_centred_beside_the_title_block() {
    let reg = Region::of("iso", "A1").unwrap();
    let f = super::dset::Foot { l: 100.0, r: 100.0, b: 80.0, t: 80.0 };
    let c = super::dset::pack_views(&[f], &reg)[0][0].1;
    // frame margin 5 mm, gap to the title block 12 mm
    let (left, beside) = (reg.frame[0] + 5.0, reg.stamp[0] - 12.0);
    assert!((c.0 - (left + beside) / 2.0).abs() < 1e-6, "{c:?} in {reg:?}");
    assert!((c.1 - (reg.frame[1] + reg.frame[3]) / 2.0).abs() < 1e-6, "{c:?} in {reg:?}");
}

/// A 100 m by 10 m block on A3 (#75): the long views need 1:400, the short ones fit 1:100,
/// and each view takes the finest scale it fits, inside the frame.
#[test]
fn each_view_takes_the_finest_scale_it_fits() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("Level 1", 0.0).unwrap();
    form(&mut m, lv, [0.0, 0.0, 100.0, 10.0], (0.0, 9.0));
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = |_: &str| None;
    let ctx = ctx_for(&text, &sched);
    let opt = DsetOptions { paper: Some("A3".into()), standard: "iso".into(), ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    let elev: Vec<(f64, f64)> = p
        .plan
        .sheets
        .iter()
        .flat_map(|s| &s.viewports)
        .filter_map(|v| match v.view {
            DsetRef::Def(k) if p.plan.views[k].kind == ddc_model::ViewKind::Elevation => {
                let s = &p.plan.views[k];
                Some((((s.b.0 - s.a.0).powi(2) + (s.b.1 - s.a.1).powi(2)).sqrt(), v.scale))
            }
            _ => None,
        })
        .collect();
    assert_eq!(elev.len(), 4, "{elev:?}");
    let long = elev.iter().filter(|e| e.0 > 50.0).map(|e| e.1).fold(0.0, f64::max);
    let short = elev.iter().filter(|e| e.0 < 50.0).map(|e| e.1).fold(f64::INFINITY, f64::min);
    assert!(short < long, "short elevations 1:{short}, long ones 1:{long}");
    assert!((p.view_scale - long).abs() < 1e-9, "set 1:{}", p.view_scale);
    let a = m.apply_drawing_set(&p.plan).unwrap();
    let rep = check_set(&m, &a.sheets, &ctx).unwrap();
    assert!(rep.outside.is_empty(), "outside: {:?}", rep.outside);
    assert!(rep.overlaps.is_empty(), "overlaps: {:?}", rep.overlaps);
}

/// A level with only the lawn on it and one with nothing get no plan (#75), unless asked.
#[test]
fn levels_of_the_site_alone_get_no_plan_unless_asked() {
    let mut m = Model::open(":memory:").unwrap();
    let bank = m.add_level("River Bank", -3.0).unwrap();
    let lv = m.add_level("Level 1", 0.0).unwrap();
    m.add_level("Top of Cornice", 30.0).unwrap();
    form(&mut m, lv, [0.0, 0.0, 20.0, 12.0], (0.0, 6.0));
    ground(&mut m, bank, [-40.0, -40.0, 60.0, 50.0], "Lawn");
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = |_: &str| None;
    let ctx = ctx_for(&text, &sched);
    let plans = |empty_levels: bool| -> Vec<i64> {
        let opt = DsetOptions { sections: false, elevations: false, empty_levels, ..Default::default() };
        let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
        p.plan
            .sheets
            .iter()
            .flat_map(|s| &s.viewports)
            .filter_map(|v| match v.view {
                DsetRef::Plan { level, .. } => Some(level),
                _ => None,
            })
            .collect()
    };
    assert_eq!(plans(false), vec![lv]);
    assert_eq!(plans(true), vec![bank, lv]);
}

/// A tower of solids made on the ground level (#71): each platform level above it gets a plan
/// that cuts the body rising through it.
#[test]
fn a_solid_rising_through_levels_is_cut_on_their_plans() {
    let mut m = Model::open(":memory:").unwrap();
    let ground_lv = m.add_level("Ground", 0.0).unwrap();
    let first = m.add_level("First Platform", 57.6).unwrap();
    let second = m.add_level("Second Platform", 115.7).unwrap();
    // legs to the top, one to the first platform, one stub: no two plans alike
    for (x, top) in [(0.0, 120.0), (30.0, 120.0), (60.0, 60.0), (90.0, 10.0)] {
        form(&mut m, ground_lv, [x, 0.0, x + 4.0, 4.0], (0.0, top));
    }
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = |_: &str| None;
    let opt = DsetOptions { sections: false, elevations: false, ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx_for(&text, &sched)).unwrap();
    let levels: Vec<i64> = p
        .plan
        .sheets
        .iter()
        .flat_map(|s| &s.viewports)
        .filter_map(|v| match v.view {
            DsetRef::Plan { level, .. } => Some(level),
            _ => None,
        })
        .collect();
    assert_eq!(levels, vec![ground_lv, first, second]);
    for (lv, n) in [(first, 3), (second, 2)] {
        let d = m.solids_plan(lv, ddc_model::DEFAULT_CUT).unwrap();
        let cuts = d.iter().filter(|p| matches!(p, ddc_model::ViewPrim::SectionCut { .. })).count();
        assert_eq!(cuts, n, "level {lv}");
    }
}

/// Glazing drawn as curtain walls gets its schedule in the set beside the windows (#74).
#[test]
fn curtain_walls_are_scheduled_with_the_windows() {
    let (m, made) = building(1).unwrap();
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let base = tables(&made);
    let sched = |k: &str| match k {
        "curtains" => Some(schedule("CW", 3)),
        _ => base(k),
    };
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx_for(&text, &sched)).unwrap();
    let keys: Vec<&str> = p.plan.sheets.iter().flat_map(|s| &s.schedules).map(|s| page_key(&s.key).0).collect();
    let at = |k: &str| keys.iter().position(|x| *x == k).unwrap_or_else(|| panic!("no {k} in {keys:?}"));
    assert!(at("windows") < at("curtains"), "{keys:?}");
}

/// Planting within the building is the building's (review of #70): an atrium tree and a green
/// roof stay in the plans and the extent; a lawn and a tree far off are the site.
#[test]
fn planting_within_the_building_stays_on_its_plans() {
    let (mut m, made) = building(2).unwrap();
    let levels = m.level_list().unwrap();
    let (lv, top) = (levels[0].0, levels[levels.len() - 1].0);
    let h = m.building_bbox().unwrap().unwrap();
    let mid = ((h[0] + h[2]) / 2.0, (h[1] + h[3]) / 2.0);
    let f = m.load_library_family("Tree").unwrap();
    let t = m.comp_type_id(f, "Oak A Autumn").unwrap().unwrap();
    let trees = m
        .add_components(&[
            ddc_model::CompSpec::at(lv, t, mid.0, mid.1),
            ddc_model::CompSpec::at(lv, t, h[2] + 200.0, mid.1),
        ])
        .unwrap();
    ground(&mut m, top, [h[0] + 0.5, h[1] + 0.5, h[2] - 0.5, h[3] - 0.5], "Grass");
    ground(&mut m, lv, [-300.0, -300.0, 300.0, 300.0], "Lawn");
    let solids: Vec<i64> = m.sql().prepare("SELECT id FROM solid ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    let (roof, lawn) = (solids[solids.len() - 2], solids[solids.len() - 1]);
    let site = m.site_elements().unwrap();
    assert!(site.contains(&("comp", trees[1])) && site.contains(&("solid", lawn)), "{site:?}");
    assert!(!site.contains(&("comp", trees[0])), "the atrium tree is the building's: {site:?}");
    assert!(!site.contains(&("solid", roof)), "the green roof is the building's: {site:?}");
    let b = m.building_bbox().unwrap().unwrap();
    assert!(b[2] < h[2] + 1.0 && b[0] > h[0] - 1.0, "extent {b:?} against {h:?}");
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx_for(&text, &sched)).unwrap();
    let top_plan = p.plan.sheets.iter().flat_map(|s| &s.viewports).find(|v| matches!(v.view, DsetRef::Plan { level, .. } if level == top));
    let top_plan = top_plan.unwrap_or_else(|| panic!("no plan of the roof level"));
    assert!(top_plan.crop.is_none(), "the green roof is drawn whole: {:?}", top_plan.crop);
}

/// The levels a set leaves without a plan are named, so a reply can say why (#75).
#[test]
fn the_levels_left_without_a_plan_are_named() {
    let mut m = Model::open(":memory:").unwrap();
    let bank = m.add_level("River Bank", -3.0).unwrap();
    let lv = m.add_level("Level 1", 0.0).unwrap();
    m.add_level("Top of Cornice", 30.0).unwrap();
    form(&mut m, lv, [0.0, 0.0, 20.0, 12.0], (0.0, 6.0));
    ground(&mut m, bank, [-40.0, -40.0, 60.0, 50.0], "Lawn");
    assert_eq!(super::levels_without_plan(&m).unwrap(), vec!["River Bank".to_string(), "Top of Cornice".to_string()]);
}

/// Every sheet of the set: a hatch, a door swing, a piece of furniture or a dimension line stops
/// at the figures and tags standing on it.
#[test]
fn no_line_runs_through_a_tag_or_a_figure() {
    let r = run("en", 2, &DsetOptions::default());
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    let mut seen = 0;
    for &id in &r.ids {
        let c = compose_sheet(&r.m, id, &ctx).unwrap();
        for (vp, t) in &c.drawing.marks {
            let super::Mark::Text { pos, h, rot, s, layer } = t else { continue };
            if vp.is_none() || ![super::TAGS, super::DIMS].contains(layer) || *rot != 0.0 || s.trim().is_empty() {
                continue;
            }
            seen += 1;
            // the heart of the text, clear of its margins
            let w = super::annot::text_width(s, *h);
            let b = [pos[0] + 0.1, pos[1] + 0.1, pos[0] + w - 0.1, pos[1] + 0.6 * h];
            for (v, m) in &c.drawing.marks {
                let super::Mark::Line { pts, layer, .. } = m else { continue };
                let background = [super::HATCH, super::OPEN, super::PROJ, super::BEYOND, super::DIMS].contains(layer);
                if v != vp || !background {
                    continue;
                }
                for g in pts.windows(2) {
                    assert!(!super::declutter::crosses(&(g[0], g[1]), b), "sheet {id}: a line of layer {layer} runs through {s:?}");
                }
            }
        }
    }
    assert!(seen > 50, "{seen} texts");
}

/// A duct and the garden are the background of a plan: thin, grey, drawn under the building.
#[test]
fn services_and_the_site_stand_back_on_the_plans() {
    use ddc_geom::mep::{Domain, Section, Shape};
    use ddc_model::{RunSpec, SystemKind};
    let (mut m, made) = building(1).unwrap();
    let lv = made.levels[0];
    ground(&mut m, lv, [-3.0, -3.0, 33.0, 18.0], "Grass");
    let sys = m.add_mep_system("Exhaust air", SystemKind::ExhaustAir).unwrap();
    let s = Section::new(Domain::Duct, Shape::Rect { w: 0.4, h: 0.2 });
    m.add_mep_run(&RunSpec::new(sys, lv, s, vec![(2.0, 2.0, 2.6), (8.0, 2.0, 2.6)])).unwrap();
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&made);
    let ctx = ctx_for(&text, &sched);
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    let a = m.apply_drawing_set(&p.plan).unwrap();
    let plan = a
        .sheets
        .iter()
        .copied()
        .find(|&id| m.sheet(id).unwrap().fields.get(ddc_model::DSET_FIELD).is_some_and(|k| k.starts_with("plan:")))
        .expect("a plan sheet");
    let c = compose_sheet(&m, plan, &ctx).unwrap();
    let grey = |m: &super::Mark| matches!(m, super::Mark::Line { rgb: Some([150, 150, 150]), .. });
    let back: Vec<usize> = (0..c.drawing.marks.len()).filter(|&k| grey(&c.drawing.marks[k].1)).collect();
    assert!(!back.is_empty(), "no background lines on the plan");
    let cut = c.drawing.marks.iter().position(|(_, m)| matches!(m, super::Mark::Line { layer: super::CUT, .. })).unwrap();
    let thin = super::pen_weights(None, &m.sheet(plan).unwrap().standard, 100.0).unwrap().thin;
    for k in back {
        let super::Mark::Line { weight, .. } = &c.drawing.marks[k].1 else { unreachable!() };
        assert!(*weight <= thin + 1e-9 && k < cut, "line {k} of weight {weight}, the first wall is {cut}");
    }
}

/// The building's contour on an elevation is drawn heavier than the edges within it.
#[test]
fn elevations_have_a_heavy_contour() {
    let r = run("en", 2, &DsetOptions::default());
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    let mut views = 0;
    for &id in &r.ids {
        let key = r.m.sheet(id).unwrap().fields.get(ddc_model::DSET_FIELD).cloned().unwrap_or_default();
        if !key.starts_with("elevations") {
            continue;
        }
        let c = compose_sheet(&r.m, id, &ctx).unwrap();
        let mut w: Vec<f64> = c
            .drawing
            .marks
            .iter()
            .filter_map(|(v, m)| match m {
                super::Mark::Line { weight, layer: super::PROJ, .. } if v.is_some() => Some(*weight),
                _ => None,
            })
            .collect();
        w.sort_by(f64::total_cmp);
        assert!(w[w.len() - 1] >= 1.4 * w[w.len() / 2], "sheet {id}: {} over {}", w[w.len() - 1], w[w.len() / 2]);
        views += 1;
    }
    assert!(views > 0);
}

/// Sections and elevations dimension their axes and their overall width under the building,
/// and an elevation's level lines run from its sides to the marks, never across the facade.
#[test]
fn sections_and_elevations_dimension_their_axes_and_keep_levels_off_the_facade() {
    let r = run("en", 2, &DsetOptions::default());
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let sched = tables(&r.made);
    let ctx = ctx_for(&text, &sched);
    let (mut sections, mut elevations) = (0, 0);
    for &id in &r.ids {
        let kinds: Vec<ddc_model::ViewKind> = r
            .m
            .viewports(id)
            .unwrap()
            .into_iter()
            .filter_map(|(_, v)| match v.view {
                ddc_model::ViewRef::View(d) => Some(r.m.view_def(d).unwrap().kind),
                _ => None,
            })
            .collect();
        if kinds.is_empty() {
            continue;
        }
        let c = compose_sheet(&r.m, id, &ctx).unwrap();
        let dims = layer_texts(&c, super::DIMS);
        let n = |s: &str| dims.iter().filter(|t| *t == s).count();
        // the fixture's bays are 6 m: two bays at least under every view, and an overall width
        assert!(n("6000") >= 2 * kinds.len(), "sheet {id}: {dims:?}");
        let wide = dims.iter().filter_map(|t| t.parse::<f64>().ok()).filter(|v| *v >= 12000.0).count();
        assert!(wide >= kinds.len(), "sheet {id}: {dims:?}");
        sections += kinds.iter().filter(|k| **k == ddc_model::ViewKind::Section).count();
        let elev = kinds.iter().filter(|k| **k == ddc_model::ViewKind::Elevation).count();
        elevations += elev;
        if elev == 0 {
            continue;
        }
        // the facade contours of the sheet and its level lines
        let mut fronts = vec![];
        let mut levels = vec![];
        for (_, m) in &c.drawing.marks {
            match m {
                super::Mark::Line { pts, closed: true, layer, .. } if *layer == super::PROJ => {
                    let b = pts.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
                        [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]
                    });
                    fronts.push(b);
                }
                super::Mark::Line { pts, layer, .. } if *layer == super::LEVELS && pts.len() == 2 && (pts[0][1] - pts[1][1]).abs() < 1e-6 => {
                    levels.push(pts.clone());
                }
                _ => {}
            }
        }
        assert!(fronts.len() >= elev, "sheet {id}: {} contours", fronts.len());
        assert!(!levels.is_empty(), "sheet {id}: no level lines");
        for l in &levels {
            let (x0, x1, y) = (l[0][0].min(l[1][0]), l[0][0].max(l[1][0]), l[0][1]);
            for f in &fronts {
                let inside = y > f[1] + 1e-3 && y < f[3] - 1e-3 && x1 > f[0] + 1e-3 && x0 < f[2] - 1e-3;
                assert!(!inside, "sheet {id}: level line {l:?} crosses the facade {f:?}");
            }
        }
    }
    assert!(sections >= 2 && elevations >= 4, "{sections} sections, {elevations} elevations");
}
