// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_model::{SectionSpec, ViewKind, ViewportDef};

use super::*;
use crate::sheets::dset::{plan_drawing_set, DsetOptions, Region};
use crate::sheets::dset_fixture::building;
use crate::sheets::set::compose_sheet;
use crate::sheets::table::Table;
use crate::sheets::LengthUnits;

fn words(k: &str) -> String {
    match k {
        "dset.part.title" => "{name} {n} of {total}".into(),
        "dset.part.match" => "Match line {ref}".into(),
        "dset.note.parts" => "{view} {scale} in {n}".into(),
        _ => k.to_string(),
    }
}

fn no_tables(_: &str) -> Option<Table> {
    None
}

fn ctx() -> Ctx<'static> {
    Ctx { units: LengthUnits::Metric, schedules: &no_tables, index: None, paper: None, text: &words, refs: None }
}

/// A building of 18 x 12 m asked for at 1:50 on A3, where no plan of it fits whole.
fn set() -> (Model, Vec<String>, Vec<i64>) {
    let (mut m, _) = building(2).unwrap();
    let opt = DsetOptions { standard: "iso".into(), paper: Some("A3".into()), scale: Some(50.0), schedules: false, ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    (m, p.warnings, ids)
}

/// The viewports of the first plan's parts, with their sheets.
fn first_plan(m: &Model, ids: &[i64]) -> Vec<(i64, i64, ViewportDef)> {
    let all: Vec<_> = ids.iter().flat_map(|&s| m.viewports(s).unwrap().into_iter().map(move |(v, d)| (s, v, d))).collect();
    let view = all.iter().find(|v| matches!(v.2.view, ViewRef::Plan { .. })).unwrap().2.view;
    all.into_iter().filter(|v| v.2.view == view).collect()
}

fn texts(m: &Model, sheet: i64) -> Vec<String> {
    let c = compose_sheet(m, sheet, &ctx()).unwrap();
    let on = c.drawing.marks.into_iter();
    on.filter_map(|(v, k)| match k {
        Mark::Text { s, .. } if v.is_some() => Some(s),
        _ => None,
    })
    .collect()
}

#[test]
fn a_plan_too_large_for_its_sheet_is_drawn_in_parts_of_one_scale() {
    let (m, notes, ids) = set();
    let on = first_plan(&m, &ids);
    assert!(on.len() > 1, "the plan is not in parts");
    assert!(on.iter().all(|v| (v.2.scale - 50.0).abs() < 1e-9 && v.2.center == on[0].2.center), "one scale, one place on the sheet");
    assert!(!notes.iter().any(|n| n == "dset.warn.too_big"), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("1:50 in")), "{notes:?}");
    // sections and elevations keep the scale as well
    for &s in &ids {
        assert!(m.viewports(s).unwrap().iter().all(|v| (v.1.scale - 50.0).abs() < 1e-9));
    }
}

#[test]
fn nothing_of_a_part_runs_off_the_sheet() {
    let (m, _, ids) = set();
    let f = Region::of("iso", "A3").unwrap().frame;
    for (s, ..) in first_plan(&m, &ids) {
        let c = compose_sheet(&m, s, &ctx()).unwrap();
        for (_, k) in c.drawing.marks.iter().filter(|x| x.0.is_some()) {
            let b = mark_box(k);
            assert!(b[0] >= f[0] - 1e-6 && b[1] >= f[1] - 1e-6 && b[2] <= f[2] + 1e-6 && b[3] <= f[3] + 1e-6, "{k:?} is off the frame {f:?}");
        }
    }
}

#[test]
fn each_room_is_named_once_and_each_part_names_its_neighbour() {
    let (m, _, ids) = set();
    let on = first_plan(&m, &ids);
    let shown: Vec<Vec<String>> = on.iter().map(|v| texts(&m, v.0)).collect();
    for r in ["101", "102", "103", "104", "105", "106"] {
        let n = shown.iter().flatten().filter(|s| s.split(' ').any(|w| w == r)).count();
        assert_eq!(n, 1, "room {r} is named {n} times");
    }
    for (k, v) in on.iter().enumerate() {
        let own = m.sheet(v.0).unwrap().number;
        let to: Vec<&String> = shown[k].iter().filter(|s| s.starts_with("Match line ")).collect();
        assert!(!to.is_empty(), "part {} has no match line", k + 1);
        for t in to {
            let other = on.iter().any(|o| o.0 != v.0 && t.ends_with(&m.sheet(o.0).unwrap().number));
            assert!(other && !t.ends_with(&format!("/{own}")), "{t} on sheet {own}");
        }
    }
}

#[test]
fn a_renumbered_sheet_changes_the_match_label() {
    let (mut m, _, ids) = set();
    let on = first_plan(&m, &ids);
    let mut s = m.sheet(on[1].0).unwrap();
    s.number = "Z-77".into();
    m.update_sheet(on[1].0, &s).unwrap();
    assert!(texts(&m, on[0].0).iter().any(|t| t.starts_with("Match line ") && t.ends_with("Z-77")));
}

#[test]
fn a_view_that_fits_is_left_whole() {
    let (mut m, _) = building(2).unwrap();
    let opt = DsetOptions { standard: "iso".into(), ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    assert!(!p.warnings.iter().any(|n| n.contains(" in ")), "{:?}", p.warnings);
    m.apply_drawing_set(&p.plan).unwrap();
    assert!(placed(&m).unwrap().is_empty());
}

#[test]
fn an_elevation_is_marked_on_one_part_and_a_section_on_all_it_cuts() {
    let part = |own: [f64; 4], next: [Option<usize>; 4]| Part { own, crop: own, next };
    let (w, e) = (part([0.0, 0.0, 10.0, 8.0], [None, None, Some(1), None]), part([10.0, 0.0, 20.0, 8.0], [Some(0), None, None, None]));
    let v = |kind| SectionSpec { kind, name: "1".into(), a: (0.0, -3.0), b: (18.0, -3.0), depth: 0.0, far_clip: false, steps: vec![] };
    let on = |s: &SectionSpec| [w, e].map(|p| super::super::output::on_part(s, &p));
    assert_eq!(on(&v(ViewKind::Elevation)), [true, false]);
    assert_eq!(on(&v(ViewKind::Section)), [true, true]);
}

#[test]
fn a_stepped_section_shows_its_jogs_on_the_plan() {
    let (mut m, made) = building(1).unwrap();
    let s = SectionSpec { kind: ViewKind::Section, name: "J".into(), a: (-1.0, 3.0), b: (19.0, 3.0), depth: 5.0, far_clip: true, steps: vec![(8.0, 4.0)] };
    m.add_view_def(&s).unwrap();
    let sheet = m
        .add_sheet(&ddc_model::SheetDef { number: "1".into(), name: "P".into(), paper: "A1".into(), landscape: true, standard: "iso".into(), fields: Default::default() })
        .unwrap();
    let v = ViewportDef { sheet, view: ddc_model::ViewRef::Plan { level: made.levels[0], cut: 1.2 }, scale: 100.0, center: (300.0, 300.0), crop: None, title: "P".into() };
    m.add_viewport(&v).unwrap();
    let dr = compose_sheet(&m, sheet, &ctx()).unwrap().drawing;
    let (sc, mc, k) = dr.transforms[0];
    let at = |p: (f64, f64)| [sc[0] + (p.0 - mc[0]) / k, sc[1] + (p.1 - mc[1]) / k];
    for c in [at((7.0, 3.0)), at((7.0, 7.0))] {
        let corner = dr.marks.iter().any(|(_, x)| match x {
            Mark::Line { pts, closed: false, layer, .. } if *layer == TAGS && pts.len() == 3 => (pts[1][0] - c[0]).hypot(pts[1][1] - c[1]) < 1e-6,
            _ => false,
        });
        assert!(corner, "no corner at {c:?}");
    }
}

/// Views of a block 26 x 8 m and 9.35 m high at 1:50 on A3.
fn block() -> (Model, Vec<i64>) {
    form((26.0, 8.0), Some("A3"), Some(50.0))
}

/// The set of a block `w` x `d` m with an axis at each quarter of its length.
fn form((w, d): (f64, f64), paper: Option<&str>, scale: Option<f64>) -> (Model, Vec<i64>) {
    use ddc_model::{GridSpec, SolidForm, SolidFrame, SolidSection, SolidSpec};
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    for k in 1..3 {
        m.add_level(&format!("L{k}"), 3.0 * f64::from(k)).unwrap();
    }
    let v = ddc_geom::v2;
    let ring = vec![v(0.0, 0.0), v(w, 0.0), v(w, d), v(0.0, d)];
    let form = SolidForm::Extrusion { profile: SolidSection::polygon(ring), start: 0.0, end: 9.35 };
    let s = SolidSpec { level, name: "form".into(), void: false, material: "stone".into(), ifc: None, frame: SolidFrame::default(), form };
    m.add_solid(&s).unwrap();
    for (k, x) in [0.0, 0.25, 0.5, 0.75, 1.0].map(|t| t * w).into_iter().enumerate() {
        m.add_grid(&GridSpec::line(&format!("{}", k + 1), (x, -2.0), (x, d + 2.0))).unwrap();
    }
    let opt = DsetOptions { standard: "iso".into(), paper: paper.map(String::from), scale, schedules: false, sections: false, ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    (m, ids)
}

/// The sheets of each elevation in parts.
fn elevations(m: &Model, ids: &[i64]) -> Vec<Vec<i64>> {
    let mut out: Vec<(ViewRef, Vec<i64>)> = vec![];
    for (s, v) in ids.iter().flat_map(|&s| m.viewports(s).unwrap().into_iter().map(move |v| (s, v.1))) {
        if !matches!(v.view, ViewRef::View(_)) {
            continue;
        }
        match out.iter_mut().find(|o| o.0 == v.view) {
            Some(o) => o.1.push(s),
            None => out.push((v.view, vec![s])),
        }
    }
    out.into_iter().map(|o| o.1).filter(|o| o.len() > 1).collect()
}

#[test]
fn an_elevation_is_cut_no_finer_than_its_paper_asks_and_its_height_is_given_once() {
    let (m, ids) = block();
    let on = elevations(&m, &ids);
    let all: Vec<_> = ids.iter().flat_map(|&s| m.viewports(s).unwrap()).map(|(_, v)| (v.view, v.scale, v.crop, v.title)).collect();
    assert!(on.len() >= 2, "the long elevations are in parts: {all:?}");
    for sheets in on {
        assert!(sheets.len() <= 4, "520 x 187 mm of building on {} sheets of A3", sheets.len());
        let n = sheets.iter().flat_map(|&s| texts(&m, s)).filter(|t| t == "+9.350").count();
        assert_eq!(n, 1, "the height of the roof is given {n} times");
    }
}

#[test]
fn a_match_line_on_an_axis_leaves_its_bubble_clear() {
    let (m, ids) = block();
    let mut seen = 0;
    for s in elevations(&m, &ids).into_iter().flatten() {
        let marks = compose_sheet(&m, s, &ctx()).unwrap().drawing.marks;
        let boxes = |f: &dyn Fn(&Mark) -> bool| -> Vec<[f64; 4]> { marks.iter().filter(|(v, k)| v.is_some() && f(k)).map(|(_, k)| mark_box(k)).collect() };
        let lines = boxes(&|k| matches!(k, Mark::Line { closed: false, layer: TITLES, weight, .. } if *weight == WEIGHT));
        assert!(!lines.is_empty());
        for b in boxes(&|k| matches!(k, Mark::Line { closed: true, layer: GRID, pts, .. } if pts.len() > 8)) {
            seen += 1;
            let (c, r) = ([(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0], (b[2] - b[0]) / 2.0);
            let near = |l: &&[f64; 4]| (c[0] - c[0].clamp(l[0], l[2])).hypot(c[1] - c[1].clamp(l[1], l[3])) < r;
            assert_eq!(lines.iter().find(near), None, "a match line runs through the bubble {b:?}");
        }
    }
    assert!(seen > 4, "{seen} bubbles");
}

/// Most of a length, mm, that `n` parts show where each has `room`: they overlap at each cut.
fn reach(n: usize, room: f64) -> f64 {
    match n {
        1 => room,
        n => 2.0 * (room - LAP) + (n - 2) as f64 * (room - 2.0 * LAP),
    }
}

#[test]
fn a_view_is_in_the_fewest_parts_its_paper_allows() {
    let r = Region::of("iso", "A3").unwrap();
    // drawing room above the title block and beside it, 5 mm off the frame and the block
    let above = (r.frame[2] - r.frame[0] - 10.0, r.frame[3] - r.stamp[1] - 10.0);
    let beside = (r.stamp[0] - r.frame[0] - 10.0, r.frame[3] - r.frame[1] - 10.0);
    let mut cut = 0;
    for size in [(18.0, 10.0), (36.0, 18.0), (60.0, 14.0), (24.0, 30.0)] {
        let (m, ids) = form(size, Some("A3"), Some(100.0));
        let on = first_plan(&m, &ids);
        let all = placed(&m).unwrap();
        let Some(p) = all.iter().find(|p| p.viewport == on[0].1) else {
            assert_eq!(on.len(), 1);
            continue;
        };
        cut += 1;
        let (mut whole, mut around) = ([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], [0.0f64; 2]);
        for (k, v) in on.iter().enumerate() {
            let c = p.parts[k].crop;
            whole = [whole[0].min(c[0]), whole[1].min(c[1]), whole[2].max(c[2]), whole[3].max(c[3])];
            let marks = compose_sheet(&m, v.0, &ctx()).unwrap().drawing.marks;
            let b = marks.iter().filter(|x| x.0 == Some(0)).map(|x| mark_box(&x.1)).fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |a, b| {
                [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
            });
            for x in 0..2 {
                around[x] = around[x].max(b[x + 2] - b[x] - (c[x + 2] - c[x]) * 10.0);
            }
        }
        let long = [(whole[2] - whole[0]) * 10.0, (whole[3] - whole[1]) * 10.0];
        for n in 1..on.len() {
            for nx in (1..=n).filter(|nx| n % nx == 0) {
                for room in [above, beside] {
                    let fits = reach(nx, room.0 - around[0]) >= long[0] && reach(n / nx, room.1 - around[1]) >= long[1];
                    assert!(!fits, "{size:?}: {} parts where {nx} x {} do: {long:?} with {around:?} around, {room:?} free", on.len(), n / nx);
                }
            }
        }
    }
    assert!(cut >= 2, "{cut} plans in parts");
}

/// A hall of 36 x 18 m at 1:100 with its chains, axes and section marks: two sheets of A3 across
/// and two down, level by rows and flush by columns.
#[test]
fn a_hall_takes_four_sheets_and_not_six() {
    use crate::sheets::dset_samples::{sample_into, Sample};
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, Sample::Hall).unwrap();
    let opt = DsetOptions { standard: "iso".into(), paper: Some("A3".into()), scale: Some(100.0), schedules: false, ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    let on = first_plan(&m, &ids);
    assert_eq!(on.len(), 4);
    let c: Vec<(f64, f64)> = on.iter().map(|v| v.2.center).collect();
    assert!((c[0].1 - c[1].1).abs() < 1e-6 && (c[2].1 - c[3].1).abs() < 1e-6, "rows stand level: {c:?}");
    assert!((c[0].0 - c[2].0).abs() < 1e-6 && (c[1].0 - c[3].0).abs() < 1e-6, "columns stand flush: {c:?}");
}

#[test]
fn a_larger_paper_comes_before_parts() {
    let (m, ids) = form((36.0, 18.0), None, None);
    assert!(placed(&m).unwrap().is_empty());
    assert!(first_plan(&m, &ids).iter().all(|v| v.2.scale <= 100.0));
}

/// A tower whose plans stand on A3 and whose elevations fit A3 at no scale: they take a larger
/// paper whole.
#[test]
fn a_tower_too_tall_for_the_paper_of_its_plans_takes_a_larger_one() {
    use ddc_model::{SolidForm, SolidFrame, SolidSection, SolidSpec};
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let v = ddc_geom::v2;
    let ring = vec![v(0.0, 0.0), v(16.0, 0.0), v(16.0, 10.0), v(0.0, 10.0)];
    let form = SolidForm::Extrusion { profile: SolidSection::polygon(ring), start: 0.0, end: 150.0 };
    let s = SolidSpec { level, name: "form".into(), void: false, material: "stone".into(), ifc: None, frame: SolidFrame::default(), form };
    m.add_solid(&s).unwrap();
    let opt = DsetOptions { standard: "iso".into(), schedules: false, sections: false, ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    assert!(!p.warnings.iter().any(|n| n == "dset.warn.too_big"), "{:?}", p.warnings);
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    assert!(placed(&m).unwrap().is_empty(), "no view is in parts");
    let mut seen = 0;
    for &s in &ids {
        if !m.viewports(s).unwrap().iter().any(|v| matches!(v.1.view, ViewRef::View(_))) {
            continue;
        }
        let c = compose_sheet(&m, s, &ctx()).unwrap();
        let paper = &p.plan.sheets[ids.iter().position(|x| *x == s).unwrap()].def.paper;
        let f = Region::of("iso", paper).unwrap().frame;
        for (_, k) in c.drawing.marks.iter().filter(|x| x.0.is_some()) {
            let b = mark_box(k);
            assert!(b[0] >= f[0] - 1e-6 && b[1] >= f[1] - 1e-6 && b[2] <= f[2] + 1e-6 && b[3] <= f[3] + 1e-6, "{k:?} is off the frame of {paper}");
        }
        seen += 1;
    }
    assert!(seen > 0);
}

#[test]
fn what_lies_beyond_a_match_line_is_pale() {
    let (m, ids) = block();
    let all = placed(&m).unwrap();
    let mut seen = 0;
    for s in elevations(&m, &ids).into_iter().flatten() {
        let dr = compose_sheet(&m, s, &ctx()).unwrap().drawing;
        for (k, (id, _)) in m.viewports(s).unwrap().iter().enumerate() {
            let Some(p) = all.iter().find(|p| p.viewport == *id) else { continue };
            let (sc, mc, f) = dr.transforms[k];
            for (_, x) in dr.marks.iter().filter(|x| x.0 == Some(k)) {
                let Mark::Line { pts, layer, rgb, weight, .. } = x else { continue };
                if [TAGS, DIMS, GRID, LEVELS, TITLES].contains(layer) || pts.len() < 2 {
                    continue;
                }
                let mid = [0, 1].map(|i| mc[i] + ((pts[0][i] + pts[1][i]) / 2.0 - sc[i]) * f);
                if !p.part().faces((mid[0], mid[1])) {
                    seen += 1;
                    assert!(*rgb == Some([PALE; 3]) && *weight <= PALE_LINE, "{x:?}");
                }
            }
        }
    }
    assert!(seen > 0, "nothing beyond the match lines");
}

#[test]
fn the_key_names_sheets_and_no_sizes() {
    let (m, _, ids) = set();
    for v in first_plan(&m, &ids) {
        let marks = compose_sheet(&m, v.0, &ctx()).unwrap().drawing.marks;
        let small: Vec<String> = marks
            .iter()
            .filter_map(|(k, x)| match x {
                Mark::Text { s, h, layer, .. } if k.is_some() && *layer == TITLES && *h <= KEY_H => Some(s.clone()),
                _ => None,
            })
            .collect();
        let numbers: Vec<String> = first_plan(&m, &ids).iter().map(|o| m.sheet(o.0).unwrap().number).collect();
        for n in &numbers {
            assert!(small.contains(n), "{n} in {small:?}");
        }
        assert!(!small.iter().any(|s| s.len() > 3 && s.chars().all(|c| c.is_ascii_digit())), "a size in the key: {small:?}");
    }
}

/// A section line moved by hand stays where it was put when the set is made again; one left off
/// the building is placed anew.
#[test]
fn a_section_moved_by_hand_keeps_its_line() {
    let (mut m, _) = building(2).unwrap();
    let opt = DsetOptions { standard: "iso".into(), schedules: false, elevations: false, ..Default::default() };
    let first = plan_drawing_set(&m, &opt, &ctx()).unwrap().plan;
    m.apply_drawing_set(&first).unwrap();
    let (id, made) = m.view_defs().unwrap().into_iter().find(|v| v.1.name == "1-1").unwrap();
    let to = |s: &SectionSpec, d: f64| {
        let (u, l) = ((s.b.0 - s.a.0, s.b.1 - s.a.1), (s.b.0 - s.a.0).hypot(s.b.1 - s.a.1));
        let off = (-u.1 / l * d, u.0 / l * d);
        SectionSpec { a: (s.a.0 + off.0, s.a.1 + off.1), b: (s.b.0 + off.0, s.b.1 + off.1), ..s.clone() }
    };
    let moved = SectionSpec { depth: 2.5, far_clip: true, ..to(&made, 1.3) };
    m.update_view_def(id, &moved).unwrap();
    let again = plan_drawing_set(&m, &opt, &ctx()).unwrap().plan;
    assert_eq!(again.views.iter().find(|v| v.name == "1-1"), Some(&moved));
    assert_eq!(again.views.iter().find(|v| v.name == "2-2"), first.views.iter().find(|v| v.name == "2-2"));
    m.apply_drawing_set(&again).unwrap();
    assert_eq!(m.view_def(id).unwrap(), moved);
    m.update_view_def(id, &to(&made, 500.0)).unwrap();
    let off = plan_drawing_set(&m, &opt, &ctx()).unwrap().plan;
    assert_eq!(off.views.iter().find(|v| v.name == "1-1"), Some(&made));
}
