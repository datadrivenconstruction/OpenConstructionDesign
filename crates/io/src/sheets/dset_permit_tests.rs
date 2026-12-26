// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A drawing set for a permit on three buildings, sheet by sheet: a plan per level with a tag on
//! every room (number, name, area), door and window, axis bubbles, overall and chain dimensions;
//! four elevations and two sections with level marks; room, door and window schedules; the title
//! block filled from the project information; consecutive sheet numbers; every view inside its
//! frame and no two texts on each other. The buildings differ in what they come with: axes,
//! marks and room numbers (office), none of them (L-shaped house), no project information
//! (cottage, named by the set's stamp option).

use std::collections::BTreeSet;

use ddc_model::{LayerSpec, Model, OpeningSpec, ProjectInfo, RoomSpec, Swing, TagCat, WallSpec};

use super::dset::{page_key, plan_drawing_set, DsetOptions};
use super::dset_check::check_set;
use super::dset_fixture::building;
use super::dset_tests::{catalog, ctx_for, layer_texts, pfx, schedule};
use super::set::compose_sheet;
use super::table::Table;
use super::{Mark, DIMS, GRID, TAGS};

/// What a fixture holds per floor.
#[derive(Clone, Copy)]
struct Counts {
    rooms: usize,
    doors: usize,
    windows: usize,
}

/// A rectilinear building: wall axes, openings `(wall, kind, along)`, rooms `(name, point)`.
struct Layout {
    walls: Vec<((f64, f64), (f64, f64))>,
    openings: Vec<(usize, &'static str, f64)>,
    rooms: Vec<(&'static str, (f64, f64))>,
    thick: f64,
}

fn opening(kind: &str, along: f64) -> OpeningSpec {
    let door = kind == "door";
    OpeningSpec {
        along,
        width: if door { 0.9 } else { 1.5 },
        sill: if door { 0.0 } else { 0.9 },
        height: if door { 2.1 } else { 1.5 },
        kind: kind.into(),
    }
}

/// `floors` storeys of `lay` of 3 m, and a roof level above; rooms get no number, openings no
/// mark. Returns the levels with walls.
fn build_layout(m: &mut Model, floors: usize, lay: &Layout) -> (Vec<i64>, Counts) {
    let wt = m
        .add_wall_type("Wall", &[LayerSpec { material: "brick".into(), thickness: lay.thick }])
        .unwrap();
    let mut levels = vec![];
    for f in 0..=floors {
        let (name, z) = (format!("Level {}", f + 1), f as f64 * 3.0);
        let taken = m.level_list().unwrap();
        let id = match taken.iter().find(|l| l.1 == name && (l.2 - z).abs() < 1e-9) {
            Some(l) => l.0,
            None => m.add_level(&name, z).unwrap(),
        };
        levels.push(id);
    }
    let mut c = Counts { rooms: 0, doors: 0, windows: 0 };
    for (fi, &lv) in levels[..floors].iter().enumerate() {
        let specs: Vec<WallSpec> = lay
            .walls
            .iter()
            .map(|&(a, b)| WallSpec {
                a,
                b,
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .collect();
        let ids = m.add_walls(&specs).unwrap();
        c = Counts { rooms: 0, doors: 0, windows: 0 };
        for &(w, kind, along) in &lay.openings {
            m.add_opening_with(ids[w], &opening(kind, along), Swing::default()).unwrap();
            if kind == "door" {
                c.doors += 1;
            } else {
                c.windows += 1;
            }
        }
        for &(name, point) in &lay.rooms {
            m.add_room(&RoomSpec {
                level: lv,
                // floors that differ in a name are no typical floor, so each has its own plan
                name: if fi == 0 { name.into() } else { format!("{name} up") },
                number: String::new(),
                point,
                height: 2.7,
            })
            .unwrap();
            c.rooms += 1;
        }
    }
    (levels[..floors].to_vec(), c)
}

/// An L of 12 x 8 m with a 6 x 4 m corner left out, three rooms, three doors, seven windows.
fn l_house(floors: usize) -> (Model, Vec<i64>, Counts) {
    let lay = Layout {
        walls: vec![
            ((0.0, 0.0), (12.0, 0.0)),
            ((12.0, 0.0), (12.0, 4.0)),
            ((12.0, 4.0), (6.0, 4.0)),
            ((6.0, 4.0), (6.0, 8.0)),
            ((6.0, 8.0), (0.0, 8.0)),
            ((0.0, 8.0), (0.0, 0.0)),
            ((6.0, 0.0), (6.0, 4.0)),
            ((0.0, 4.0), (6.0, 4.0)),
        ],
        openings: vec![
            (0, "door", 3.0),
            (0, "window", 9.0),
            (1, "window", 2.0),
            (2, "window", 3.0),
            (3, "window", 2.0),
            (4, "window", 3.0),
            (5, "window", 2.0),
            (5, "window", 6.0),
            (6, "door", 2.0),
            (7, "door", 3.0),
        ],
        rooms: vec![("Living", (3.0, 2.0)), ("Kitchen", (9.0, 2.0)), ("Bedroom", (3.0, 6.0))],
        thick: 0.38,
    };
    let mut m = Model::open(":memory:").unwrap();
    let (levels, c) = build_layout(&mut m, floors, &lay);
    m.set_project_info(&ProjectInfo {
        name: "L house".into(),
        number: "2026-LH".into(),
        organization: "Bureau".into(),
        author: "Author".into(),
        ..Default::default()
    })
    .unwrap();
    (m, levels, c)
}

/// A one-storey cottage of 9 x 7 m, three rooms, three doors, six windows; the project has no
/// information at all.
fn cottage() -> (Model, Vec<i64>, Counts) {
    let lay = Layout {
        walls: vec![
            ((0.0, 0.0), (9.0, 0.0)),
            ((9.0, 0.0), (9.0, 7.0)),
            ((9.0, 7.0), (0.0, 7.0)),
            ((0.0, 7.0), (0.0, 0.0)),
            ((5.0, 0.0), (5.0, 7.0)),
            ((0.0, 3.5), (5.0, 3.5)),
        ],
        openings: vec![
            (0, "door", 2.5),
            (0, "window", 7.0),
            (1, "window", 3.5),
            (2, "window", 2.0),
            (2, "window", 6.5),
            (3, "window", 1.75),
            (3, "window", 5.25),
            (4, "door", 1.75),
            (4, "door", 5.25),
        ],
        rooms: vec![("Kitchen", (2.5, 1.75)), ("Living", (2.5, 5.25)), ("Bedroom", (7.0, 3.5))],
        thick: 0.25,
    };
    let mut m = Model::open(":memory:").unwrap();
    let (levels, c) = build_layout(&mut m, 1, &lay);
    (m, levels, c)
}

fn all_texts(c: &super::set::Composed) -> Vec<String> {
    c.drawing
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Text { s, .. } => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// What the title blocks carry and the overall size of the plan in m (the walls' thickness
/// `t` added or not).
struct Expect {
    name: &'static str,
    number: &'static str,
    size: (f64, f64, f64),
}

/// Sets the set up as the editor does, applies it and audits every sheet.
fn audit(label: &str, mut m: Model, levels: &[i64], per_floor: Counts, lang: &str, opt: &DsetOptions, want: Expect) {
    let (name, number, size) = (want.name, want.number, want.size);
    let cat = catalog(lang);
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let (rooms, doors, windows) = (
        per_floor.rooms * levels.len(),
        per_floor.doors * levels.len(),
        per_floor.windows * levels.len(),
    );
    let sched = move |k: &str| match k.trim_end_matches("~all") {
        "rooms" => Some(schedule(k, rooms)),
        "doors" => Some(schedule(k, doors)),
        "windows" => Some(schedule(k, windows)),
        _ => None::<Table>,
    };
    let ctx = ctx_for(&text, &sched);
    let lv = super::dset::tag_levels(&m).unwrap();
    assert_eq!(lv, levels, "{label}: levels with walls");
    m.tag_for_drawings(&lv, &pfx()).unwrap();
    let p = plan_drawing_set(&m, opt, &ctx).unwrap();
    assert!(p.warnings.is_empty(), "{label}: {:?}", p.warnings);
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;

    // axes: the model has them now, one name each
    let axes: Vec<String> = m.grids().unwrap().into_iter().map(|g| g.name).collect();
    assert!(axes.len() >= 4, "{label}: axes {axes:?}");

    // tags: every room, door and window of every level has one, none blank
    for (k, &l) in levels.iter().enumerate() {
        let tags = m.tags(l).unwrap();
        let n = |c: TagCat| tags.iter().filter(|t| t.cat == c).count();
        assert_eq!(n(TagCat::Room), per_floor.rooms, "{label}: room tags, level {k}");
        assert_eq!(n(TagCat::Door), per_floor.doors, "{label}: door tags, level {k}");
        assert_eq!(n(TagCat::Window), per_floor.windows, "{label}: window tags, level {k}");
        for t in &tags {
            assert!(!t.text.mark.trim().is_empty(), "{label}: a {:?} tag without a mark", t.cat);
        }
    }

    // views and texts: inside the frames, apart, no tag or dimension text on another text
    let mut bad: Vec<String> = vec![];
    macro_rules! check {
        ($c:expr, $($a:tt)*) => {
            if !$c {
                bad.push(format!($($a)*));
            }
        };
    }
    let rep = check_set(&m, &ids, &ctx).unwrap();
    check!(rep.outside.is_empty(), "{label} outside: {:?}", rep.outside);
    check!(rep.overlaps.is_empty(), "{label} overlaps: {:?}", rep.overlaps);
    check!(rep.tag_overlaps == 0, "{label} tags: {:?}", rep.tag_pairs);
    check!(rep.text_overlaps == 0, "{label} texts: {:?}", rep.text_pairs);
    check!(rep.bubble_hits == 0, "{label} bubbles: {:?}", rep.bubble_pairs);
    // a plan per level, two sections, four elevations
    check!(rep.views == levels.len() + 6, "{label}: {rep:?}");
    check!(rep.level_marks >= 6 * levels.len(), "{label}: {} level marks", rep.level_marks);
    check!(rep.hatches > 0, "{label}: cut walls are hatched");

    // sheet numbers: one prefix, 1..n in sheet order, none twice
    let numbers: Vec<String> = ids.iter().map(|&i| m.sheet(i).unwrap().number).collect();
    let prefix = text("dset.prefix");
    let consecutive: Vec<String> = (1..=ids.len()).map(|n| format!("{prefix}{n}")).collect();
    check!(numbers == consecutive, "{label}: sheet numbers");

    let mut plan_sheets = 0;
    let mut door_rows = 0;
    for &id in &ids {
        let s = m.sheet(id).unwrap();
        let c = compose_sheet(&m, id, &ctx).unwrap();
        check!(c.warnings.is_empty(), "{label} {}: {:?}", s.number, c.warnings);
        let texts = all_texts(&c);
        let has = |t: &str| texts.iter().any(|x| x == t);
        // the title block of every sheet: project, its number, the sheet's own number
        check!(has(name), "{label} {}: project name {name:?} missing", s.number);
        check!(has(number), "{label} {}: project number {number:?} missing", s.number);
        if opt.standard == "iso" {
            check!(texts.iter().any(|x| x.contains(&s.number)), "{label} {}: own number missing", s.number);
        }
        check!(texts.iter().any(|x| x.contains(&s.name)), "{label} {}: sheet name {:?} missing", s.number, s.name);
        for (_, pl) in m.schedule_places(id).unwrap() {
            let (k, range) = page_key(&pl.schedule);
            if k.trim_end_matches("~all") == "doors" {
                door_rows += range.map(|r| r.len()).unwrap_or(doors);
            }
        }
        let key = s.fields.get("dset").cloned().unwrap_or_default();
        let Some(level) = key.strip_prefix("plan:").and_then(|l| l.parse::<i64>().ok()) else {
            continue;
        };
        plan_sheets += 1;
        let tag_texts = layer_texts(&c, TAGS);
        let dim_texts = layer_texts(&c, DIMS);
        let grid_texts = layer_texts(&c, GRID);
        // axis bubbles at both ends of every axis
        for a in &axes {
            let n = grid_texts.iter().filter(|t| *t == a).count();
            check!(n == 2, "{label} {}: axis {a} marked {n} times", s.number);
        }
        // a tag per room (number and name, area), door and window
        let tags = m.tags(level).unwrap();
        for t in tags.iter().filter(|t| t.cat == TagCat::Room) {
            let line = format!("{} {}", t.text.mark, t.text.name);
            check!(tag_texts.iter().any(|x| *x == line.trim()), "{label} {}: tag {line:?} in {tag_texts:?}", s.number);
        }
        let areas = tag_texts.iter().filter(|x| x.chars().next().is_some_and(|c| c.is_ascii_digit()) && x.contains('m') && x.contains(' ')).count();
        check!(areas >= per_floor.rooms, "{label} {}: {areas} room areas", s.number);
        for cat in [TagCat::Door, TagCat::Window] {
            let marks: BTreeSet<&str> = tags.iter().filter(|t| t.cat == cat).map(|t| t.text.mark.as_str()).collect();
            for mk in marks {
                let want = tags.iter().filter(|t| t.cat == cat && t.text.mark == mk).count();
                let got = tag_texts.iter().filter(|x| *x == mk).count();
                check!(got >= want, "{label} {}: {cat:?} tag {mk} drawn {got} of {want}", s.number);
            }
        }
        // overall size on both axes and a chain of openings
        let seen = |v: f64| {
            let (a, b) = (format!("{:.0}", v * 1000.0), format!("{:.0}", (v + size.2) * 1000.0));
            dim_texts.iter().filter(|t| **t == a || **t == b).count()
        };
        check!(seen(size.0) >= 2, "{label} {}: overall {} in {dim_texts:?}", s.number, size.0);
        check!(seen(size.1) >= 2, "{label} {}: overall {} in {dim_texts:?}", s.number, size.1);
        check!(dim_texts.iter().any(|t| t == "1500"), "{label} {}: opening chain", s.number);
        check!(dim_texts.iter().any(|t| t == "900"), "{label} {}: door sizes", s.number);
    }
    check!(plan_sheets == levels.len(), "{label}: plan sheets");
    // the door schedule lists every door once
    check!(door_rows == doors, "{label}: door schedule rows");
    assert!(bad.is_empty(), "{label}: {} problems:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn an_office_with_axes_marks_and_numbers_gets_a_clean_permit_set() {
    let (m, made) = building(2).unwrap();
    let per = Counts { rooms: made.rooms / 2, doors: made.doors / 2, windows: made.windows / 2 };
    let want = Expect { name: "Office building", number: "2026-11-OB", size: (18.0, 12.0, 0.38) };
    audit("office", m, &made.levels[..2], per, "en", &DsetOptions::default(), want);
}

#[test]
fn an_l_shaped_house_without_axes_marks_or_numbers_gets_them_and_a_clean_set() {
    let (m, levels, per) = l_house(2);
    assert!(m.grids().unwrap().is_empty(), "no axes to start with");
    let opt = DsetOptions { standard: "iso".into(), ..Default::default() };
    let want = Expect { name: "L house", number: "2026-LH", size: (12.0, 8.0, 0.38) };
    audit("l-house", m, &levels, per, "en", &opt, want);
}

#[test]
fn a_cottage_with_no_project_information_takes_the_stamp_of_the_options() {
    let (m, levels, per) = cottage();
    let mut opt = DsetOptions { standard: "iso".into(), ..Default::default() };
    opt.stamp.insert("name".into(), "Cottage".into());
    opt.stamp.insert("number".into(), "2026-C1".into());
    let want = Expect { name: "Cottage", number: "2026-C1", size: (9.0, 7.0, 0.25) };
    audit("cottage", m, &levels, per, "de", &opt, want);
}

#[test]
fn rooms_without_a_number_are_numbered_by_level_and_never_print_a_question_mark() {
    let (mut m, levels, per) = l_house(2);
    assert_eq!(m.number_rooms(&levels).unwrap(), 2 * per.rooms);
    let mut got = vec![];
    for &l in &levels {
        m.tag_for_drawings(&[l], &pfx()).unwrap();
        let mut of_level: Vec<String> =
            m.tags(l).unwrap().into_iter().filter(|t| t.cat == TagCat::Room).map(|t| t.text.mark).collect();
        of_level.sort();
        got.extend(of_level);
    }
    assert_eq!(got, ["101", "102", "103", "201", "202", "203"]);
    assert_eq!(m.number_rooms(&levels).unwrap(), 0, "numbered once");
}

#[test]
fn axes_follow_the_wall_lines_of_a_model_with_none_and_leave_one_with_axes_alone() {
    let (mut m, levels, _) = l_house(2);
    assert_eq!(m.add_auto_grids(&levels).unwrap(), 6);
    let mut axes: Vec<(String, (f64, f64), (f64, f64))> =
        m.grids().unwrap().into_iter().map(|g| (g.name, g.spec.a, g.spec.b)).collect();
    axes.sort_by(|a, b| a.0.cmp(&b.0));
    let names: Vec<&str> = axes.iter().map(|a| a.0.as_str()).collect();
    assert_eq!(names, ["1", "2", "3", "A", "B", "C"]);
    // 1, 2, 3 stand at x = 0, 6, 12 and run 2.5 m past the walls; A, B, C at y = 0, 4, 8
    for (a, x) in axes[..3].iter().zip([0.0, 6.0, 12.0]) {
        assert!((a.1 .0 - x).abs() < 1e-9 && (a.2 .0 - x).abs() < 1e-9, "{a:?}");
        assert!((a.1 .1 + 2.5).abs() < 1e-9 && (a.2 .1 - 10.5).abs() < 1e-9, "{a:?}");
    }
    for (a, y) in axes[3..].iter().zip([0.0, 4.0, 8.0]) {
        assert!((a.1 .1 - y).abs() < 1e-9 && (a.2 .1 - y).abs() < 1e-9, "{a:?}");
        assert!((a.1 .0 + 2.5).abs() < 1e-9 && (a.2 .0 - 14.5).abs() < 1e-9, "{a:?}");
    }
    assert_eq!(m.add_auto_grids(&levels).unwrap(), 0, "axes stay once made");
    let (mut office, made) = building(1).unwrap();
    let before = office.grids().unwrap().len();
    assert_eq!(office.add_auto_grids(&made.levels[..1]).unwrap(), 0);
    assert_eq!(office.grids().unwrap().len(), before);
    // a skewed building gets none: no wall runs along x or y
    let mut skew = Model::open(":memory:").unwrap();
    let lay = Layout { walls: vec![((0.0, 0.0), (5.0, 3.0)), ((5.0, 3.0), (2.0, 7.0))], openings: vec![], rooms: vec![], thick: 0.2 };
    let (lv, _) = build_layout(&mut skew, 1, &lay);
    assert_eq!(skew.add_auto_grids(&lv).unwrap(), 0);
}
