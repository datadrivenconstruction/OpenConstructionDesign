// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use std::collections::HashMap;

use super::*;

fn task(id: &str, d: i64, deps: &[(&str, DepKind, i64)], cost: f64) -> Task {
    Task {
        id: id.into(),
        name: format!("Task {id}"),
        duration: d,
        deps: deps.iter().map(|(p, k, l)| Dep { pred: (*p).into(), kind: *k, lag: *l }).collect(),
        elements: vec![format!("e-{id}")],
        cost,
    }
}

use DepKind::*;

fn plan() -> Vec<Task> {
    vec![
        task("found", 5, &[], 1000.0),
        task("walls", 10, &[("found", FinishStart, 2)], 5000.0),
        task("mep", 4, &[("walls", StartStart, 3)], 800.0),
        task("roof", 3, &[("walls", FinishStart, 0)], 600.0),
        task("handover", 0, &[("roof", FinishStart, 0), ("mep", FinishStart, 0)], 0.0),
    ]
}

#[test]
fn critical_path_dates_and_float() {
    let t = schedule(&plan()).unwrap();
    let get = |id: &str| t.iter().find(|x| x.id == id).unwrap().clone();
    assert_eq!((get("found").start, get("found").finish), (0, 5));
    assert_eq!((get("walls").start, get("walls").finish), (7, 17));
    assert_eq!((get("mep").start, get("mep").finish), (10, 14));
    assert_eq!((get("roof").start, get("roof").finish), (17, 20));
    assert_eq!((get("handover").start, get("handover").finish), (20, 20));
    assert_eq!(get("mep").slack, 6);
    for id in ["found", "walls", "roof", "handover"] {
        assert!(get(id).critical(), "{id} must be critical");
    }
}

#[test]
fn finish_finish_and_start_finish_links() {
    let t = schedule(&[task("a", 4, &[], 0.0), task("b", 2, &[("a", FinishFinish, 1)], 0.0), task("c", 3, &[("a", StartFinish, 5)], 0.0)]).unwrap();
    assert_eq!((t[1].start, t[1].finish), (3, 5));
    assert_eq!((t[2].start, t[2].finish), (2, 5));
    // a lead never moves a task before day 0
    let t = schedule(&[task("a", 2, &[], 0.0), task("b", 2, &[("a", FinishStart, -9)], 0.0)]).unwrap();
    assert_eq!(t[1].start, 0);
}

#[test]
fn bad_plans_are_refused_with_the_task_named() {
    let e = schedule(&[task("a", 1, &[("b", FinishStart, 0)], 0.0), task("b", 1, &[("a", FinishStart, 0)], 0.0)]).unwrap_err();
    assert!(e.contains("cycle"), "{e}");
    let e = schedule(&[task("a", 1, &[("zz", FinishStart, 0)], 0.0)]).unwrap_err();
    assert!(e.contains("zz"), "{e}");
    let e = schedule(&[task("a", 1, &[], 0.0), task("a", 1, &[], 0.0)]).unwrap_err();
    assert!(e.contains("duplicate"), "{e}");
    assert!(schedule(&[task("a", -1, &[], 0.0)]).is_err());
    assert!(schedule(&[]).unwrap().is_empty());
}

#[test]
fn ten_thousand_tasks_in_a_chain_schedule() {
    let mut ts = vec![task("0", 1, &[], 1.0)];
    for i in 1..10_000 {
        let p = (i - 1).to_string();
        ts.push(task(&i.to_string(), 1, &[(p.as_str(), FinishStart, 0)], 1.0));
    }
    let t = schedule(&ts).unwrap();
    assert_eq!(t.last().unwrap().finish, 10_000);
    assert!(t.iter().all(Timed::critical));
    let cf = cash_flow(&ts, &t);
    assert_eq!(cf.len(), 10_000);
    assert!((cf.last().unwrap().cumulative - 10_000.0).abs() < 1e-6);
}

#[test]
fn element_states_follow_the_day() {
    let mut p = plan();
    p[1].elements.push("shared".into());
    p[3].elements.push("shared".into());
    let t = schedule(&p).unwrap();
    let on = |day| element_states(&p, &t, day);
    assert_eq!(on(0)["e-found"], BuildState::UnderConstruction);
    assert_eq!(on(0)["e-walls"], BuildState::Future);
    assert_eq!(on(5)["e-found"], BuildState::Built);
    assert_eq!(on(18)["shared"], BuildState::UnderConstruction);
    assert_eq!(on(19)["e-handover"], BuildState::Future);
    assert_eq!(on(20)["shared"], BuildState::Built);
    assert_eq!(on(20)["e-handover"], BuildState::Built);
}

#[test]
fn link_rule_by_storey_category_zone() {
    let e = |id: &str, s: &str, c: &str, z: &str| ElemInfo { id: id.into(), storey: s.into(), category: c.into(), zone: z.into() };
    let elems = [e("1", "Level 1", "Wall", "A"), e("2", "Level 1", "Slab", "A"), e("3", "Level 2", "Wall", "B")];
    let r = LinkRule { storey: " level 1 ".into(), category: "wall".into(), zone: String::new() };
    assert_eq!(r.select(&elems), vec!["1"]);
    assert_eq!(LinkRule::default().select(&elems).len(), 3);
    assert!(LinkRule { zone: "C".into(), ..Default::default() }.select(&elems).is_empty());
}

#[test]
fn cash_flow_spreads_cost_and_sums_to_total() {
    let p = plan();
    let t = schedule(&p).unwrap();
    let cf = cash_flow(&p, &t);
    assert_eq!(cf.first().unwrap().day, 0);
    assert_eq!(cf.len(), 21, "days 0..20 with the milestone day");
    assert!((cf[0].spent - 200.0).abs() < 1e-9);
    assert!((cf[10].spent - (500.0 + 200.0)).abs() < 1e-9);
    assert!((cf.last().unwrap().cumulative - 7400.0).abs() < 1e-6);
    assert!(cf.windows(2).all(|w| w[1].cumulative >= w[0].cumulative));
    assert!(cash_flow(&[], &[]).is_empty());
}

#[test]
fn dates_round_trip() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(parse_date("2028-02-29"), Some(days_from_civil(2028, 2, 29)));
    assert_eq!(parse_date("2027-02-29"), None);
    assert_eq!(parse_date("2027-13-01"), None);
    assert_eq!(parse_date("2027-01-04T08:00:00").map(format_date).as_deref(), Some("2027-01-04"));
    for z in [-800_000, -1, 0, 19_000, 2_000_000] {
        assert_eq!(days_from_civil(civil_from_days(z).0, civil_from_days(z).1, civil_from_days(z).2), z);
    }
}

#[test]
fn mspdi_round_trip_keeps_links_lags_costs_and_elements() {
    let mut p = plan();
    p[0].name = "Found & <base> \"A\"".into();
    p[1].elements = vec!["g1".into(), "g2".into()];
    let t = schedule(&p).unwrap();
    let start = parse_date("2027-03-01").unwrap();
    let xml = write_mspdi("Site <1>", start, &p, &t);
    let back = read_mspdi(&xml).unwrap();
    assert_eq!(back.name, "Site <1>");
    assert_eq!(back.start, start);
    assert!(back.notes.is_empty(), "{:?}", back.notes);
    assert_eq!(back.tasks, p);
    let starts: Vec<i64> = t.iter().map(|x| x.start).collect();
    assert_eq!(back.starts, starts);
    assert_eq!(schedule(&back.tasks).unwrap(), t);
}

#[test]
fn mspdi_from_a_planning_tool_counts_working_finish_and_skips_summaries() {
    let xml = r#"<?xml version="1.0"?>
<Project xmlns="http://schemas.microsoft.com/project"><Name>P</Name><StartDate>2027-01-04T08:00:00</StartDate>
<Tasks>
<Task><UID>0</UID><Name>P</Name><Summary>1</Summary></Task>
<Task><UID>1</UID><Name>Phase</Name><Summary>1</Summary><Start>2027-01-04T08:00:00</Start><Finish>2027-01-12T17:00:00</Finish></Task>
<Task><UID>2</UID><Name>Dig</Name><Start>2027-01-04T08:00:00</Start><Finish>2027-01-08T17:00:00</Finish><Cost>150000</Cost></Task>
<Task><UID>3</UID><Name>Pour</Name><Start>2027-01-11T08:00:00</Start><Finish>2027-01-12T17:00:00</Finish>
<PredecessorLink><PredecessorUID>2</PredecessorUID><Type>1</Type><LinkLag>4800</LinkLag><LagFormat>7</LagFormat></PredecessorLink>
<PredecessorLink><PredecessorUID>1</PredecessorUID><Type>1</Type></PredecessorLink></Task>
</Tasks></Project>"#;
    let r = read_mspdi(xml).unwrap();
    assert_eq!(r.tasks.len(), 2);
    assert_eq!((r.tasks[0].id.as_str(), r.tasks[0].duration, r.tasks[0].cost), ("2", 5, 1500.0));
    assert_eq!(r.tasks[1].duration, 2);
    assert_eq!(r.tasks[1].deps, vec![Dep { pred: "2".into(), kind: FinishStart, lag: 1 }]);
    assert_eq!(r.starts, vec![0, 7]);
    assert_eq!(r.notes.len(), 1, "the link to the summary task is reported");
    assert!(read_mspdi("<NotProject/>").is_err());
    assert!(read_mspdi("not xml").is_err());
}

#[test]
fn ifc_tasks_lines_are_well_formed() {
    let mut p = plan();
    p[0].name = "Fundament Süd 'A'".into();
    let t = schedule(&p).unwrap();
    let elems: HashMap<String, u64> = [("e-found".to_string(), 40u64), ("e-walls".to_string(), 41)].into();
    let mut k = 0;
    let mut guid = || {
        k += 1;
        format!("0000000000000000000{k:03}")
    };
    let (lines, next) = write_ifc_tasks(&p, &t, parse_date("2027-03-01").unwrap(), 100, &elems, &mut guid);
    assert_eq!(lines.iter().filter(|l| l.contains("=IFCTASK(")).count(), 5);
    assert_eq!(lines.iter().filter(|l| l.contains("=IFCRELSEQUENCE(")).count(), 5);
    assert_eq!(lines.iter().filter(|l| l.contains("=IFCRELASSIGNSTOPROCESS(")).count(), 2);
    assert!(lines.iter().any(|l| l.contains("'Fundament S\\X2\\00FC\\X0\\d ''A'''")));
    assert!(lines.iter().any(|l| l.contains(".START_START.")));
    assert!(lines.iter().any(|l| l.contains("IFCDURATION('P2D')")));
    assert!(lines.iter().any(|l| l.contains("'2027-03-08T00:00:00'")), "walls start on day 7");
    // numbers are consecutive and every #ref points to a line written here or to an element
    let nos: Vec<u64> = lines.iter().map(|l| l[1..l.find('=').unwrap()].parse().unwrap()).collect();
    assert_eq!(nos, (100..next).collect::<Vec<_>>());
    for l in &lines {
        assert!(l.ends_with(");"), "{l}");
        for r in l[l.find('=').unwrap()..].split('#').skip(1) {
            let no: u64 = r.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap();
            assert!((100..next).contains(&no) || no == 40 || no == 41, "{l}");
        }
    }
}

#[test]
fn price_csv_with_semicolons_decimal_comma_and_bad_rows() {
    let csv = "\u{feff}Code;Bezeichnung;Einheit;Einheitspreis;Währung\r\n\
               C30;\"Beton C30/37; Ortbeton\";m³;\"1.234,50\";\r\n\
               W1;Mauerwerk;qm;85,5;chf\r\n\
               ;kein Code;m2;1;\r\n\
               X;falsche Einheit;Haufen;1;\r\n\
               Y;kein Preis;m;abc;\r\n\
               \r\n";
    let l = read_price_csv(csv, "eur", "DE").unwrap();
    assert_eq!(l.items.len(), 2);
    assert_eq!(l.items[0], Price { code: "C30".into(), name: "Beton C30/37; Ortbeton".into(), unit: "m3".into(), rate: 1234.5, currency: "EUR".into(), region: "DE".into() });
    assert_eq!((l.items[1].unit.as_str(), l.items[1].rate, l.items[1].currency.as_str()), ("m2", 85.5, "CHF"));
    let rows: Vec<usize> = l.skipped.iter().map(|s| s.row).collect();
    assert_eq!(rows, vec![4, 5, 6]);
    assert!(l.skipped[1].reason.contains("Haufen"));
    assert_eq!(l.find("c30").map(|p| p.rate), Some(1234.5));
    assert!(read_price_csv("a,b\n1,2\n", "", "").is_err());
}

#[test]
fn numbers_and_units() {
    for (s, v) in [("1,234.50", 1234.5), ("1.234,50", 1234.5), ("1 234,5", 1234.5), ("12,5", 12.5), ("1,234,567", 1_234_567.0), ("7", 7.0)] {
        assert_eq!(parse_number(s), Some(v), "{s}");
    }
    assert_eq!(parse_number(""), None);
    assert_eq!(parse_number("NaN"), None);
    for (u, n) in [("m²", "m2"), ("SQM", "m2"), ("cu.m", "m3"), ("Stk", "pcs"), ("ea", "pcs"), ("lfm", "m"), ("psch", "ls")] {
        assert_eq!(normalize_unit(u), Some(n), "{u}");
    }
    assert_eq!(normalize_unit("bucket"), None);
}

#[test]
fn price_xlsx_and_plan_xlsx_round_trip() {
    use calamine::{Data, Reader, Xlsx};
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    for (c, h) in ["Item code", "Description", "Unit", "Unit price"].iter().enumerate() {
        ws.write_string(0, c as u16, *h).unwrap();
    }
    ws.write_string(1, 0, "D-01").unwrap();
    ws.write_string(1, 1, "Door").unwrap();
    ws.write_string(1, 2, "each").unwrap();
    ws.write_number(1, 3, 420.25).unwrap();
    let bytes = wb.save_to_buffer().unwrap();
    let l = read_price_xlsx(&bytes, "USD", "US").unwrap();
    assert_eq!(l.items.len(), 1);
    assert_eq!((l.items[0].unit.as_str(), l.items[0].rate, l.items[0].currency.as_str()), ("pcs", 420.25, "USD"));

    let p = plan();
    let t = schedule(&p).unwrap();
    let out = write_plan_xlsx(&p, &t, parse_date("2027-03-01").unwrap(), "EUR").unwrap();
    let mut wb: Xlsx<_> = Xlsx::new(std::io::Cursor::new(out)).unwrap();
    let tasks = wb.worksheet_range("Tasks").unwrap();
    assert_eq!(tasks.rows().count(), 6);
    assert_eq!(tasks.get_value((0, 9)), Some(&Data::String("Cost EUR".into())));
    assert_eq!(tasks.get_value((2, 2)), Some(&Data::String("2027-03-08".into())));
    let cf = wb.worksheet_range("CashFlow").unwrap();
    assert_eq!(cf.get_value((21, 3)), Some(&Data::Float(7400.0)));
}
