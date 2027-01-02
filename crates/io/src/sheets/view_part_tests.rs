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

/// A dependent view placed by hand on a sheet of the set: the set made again leaves it alone and
/// updates its own plan, and the parts of the plan stay parts.
#[test]
fn a_dependent_view_on_a_set_sheet_is_not_the_plan_of_the_set() {
    let (mut m, _, ids) = set();
    let on = first_plan(&m, &ids);
    let (sheet, own, plan) = on[0].clone();
    let ViewRef::Plan { level, .. } = plan.view else { panic!("not a plan") };
    let parts = placed(&m).unwrap();
    let crop = [1.0, 1.0, 5.0, 4.0];
    let dep = m.add_dependent_view(level, "Stair", crop).unwrap();
    let vp = m.add_dependent_viewport(dep, &ViewportDef { center: (60.0, 60.0), title: "Stair".into(), ..plan.clone() }).unwrap();
    assert_eq!(placed(&m).unwrap(), parts, "the plan is still in the same parts");
    // the set's own viewport is gone: what is left on the sheet must not be taken for it
    m.delete_viewport(own).unwrap();
    let opt = DsetOptions { standard: "iso".into(), paper: Some("A3".into()), scale: Some(50.0), schedules: false, ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();
    let now = m.viewports(sheet).unwrap();
    let kept = now.iter().find(|v| v.0 == vp).expect("the dependent view stays on the sheet");
    assert_eq!((kept.1.crop, kept.1.center), (Some(crop), (60.0, 60.0)));
    assert_eq!(m.viewport_dependent(vp).unwrap(), Some(dep));
    assert!(now.iter().any(|v| v.0 != vp && v.1.crop == plan.crop && v.1.center == plan.center), "the set's plan is back: {now:?}");
}

/// Past the outer edge of a part its notes reach as far as the annotation crop allows; the model
/// and the match lines stay where they are.
#[test]
fn notes_of_a_part_reach_past_the_outer_edge_by_the_annotation_crop() {
    use ddc_model::{AnnoShape, AnnoView, TextNote, ViewKey};
    let (mut m, _, ids) = set();
    let on = first_plan(&m, &ids);
    let parts = placed(&m).unwrap();
    let p = *parts.iter().find(|p| p.viewport == on[0].1).unwrap().part();
    let ViewRef::Plan { level, .. } = on[0].2.view else { panic!("not a plan") };
    let side = (0..4).find(|i| p.next[*i].is_none()).expect("an outer side");
    let mid = [(p.own[0] + p.own[2]) / 2.0, (p.own[1] + p.own[3]) / 2.0];
    // `d` mm at 1:50 past the outer edge, in the middle of it
    let out = |d: f64| {
        let mut q = mid;
        q[side % 2] = p.crop[side] + d * 0.05 * if side < 2 { -1.0 } else { 1.0 };
        (q[0], q[1])
    };
    m.add_anno(AnnoView::Plan(level), &AnnoShape::Text(TextNote::new(out(12.0), "far")), None, None).unwrap();
    m.add_anno(AnnoView::Plan(level), &AnnoShape::Line { pts: vec![(mid[0], mid[1]), out(60.0)], closed: false }, None, None).unwrap();
    // how many sheets show the note, and how far past the edge drawn lines and the model reach, mm
    let seen = |m: &Model| {
        let notes: usize = on.iter().map(|v| texts(m, v.0).iter().filter(|t| *t == "far").count()).sum();
        let c = compose_sheet(m, on[0].0, &ctx()).unwrap();
        let k = m.viewports(on[0].0).unwrap().iter().position(|v| v.0 == on[0].1).unwrap();
        let (sc, mc, s) = c.drawing.transforms[k];
        let edge = sc[side % 2] + (p.crop[side] - mc[side % 2]) / s;
        let reach = |of: &[usize]| {
            let marks = c.drawing.marks.iter().filter(|(v, x)| *v == Some(k) && of.contains(&crate::sheets::mask::layer_of(x)) && !matches!(x, Mark::Text { .. }));
            marks.map(mark_reach(side, edge)).fold(0.0, f64::max)
        };
        (notes, reach(&[DETAIL, NOTES]), reach(&[crate::sheets::CUT]))
    };
    let (none, line, model) = seen(&m);
    assert!(none == 0 && line < 1e-6 && model < 1e-6, "as before: {none} {line} {model}");
    m.set_annotation_crop(ViewKey::Plan(level), Some(30.0)).unwrap();
    let (one, line, model) = seen(&m);
    assert_eq!(one, 1, "the note stands on one part");
    assert!((line - 30.0).abs() < 0.01, "the line ends at the annotation crop: {line}");
    assert!(model < 1e-6, "the model ends at the region: {model}");
}

fn mark_reach(side: usize, edge: f64) -> impl Fn(&(Option<usize>, Mark)) -> f64 {
    move |(_, x)| if side < 2 { edge - mark_box(x)[side] } else { mark_box(x)[side] - edge }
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

#[test]
fn a_copied_sheet_leaves_the_match_references_on_its_source() {
    let (mut m, _, ids) = set();
    let on = first_plan(&m, &ids);
    let (sheet, viewport, _) = on[0];
    let copy = m.duplicate_sheet(sheet, true, "copy").unwrap();
    let number = m.sheet(copy).unwrap().number;
    let (view, crop) = (on[0].2.view, on[0].2.crop);
    let copied = m.viewports(copy).unwrap().into_iter().find(|(_, d)| d.view == view && d.crop == crop).unwrap().0;
    let parts = placed(&m).unwrap();
    assert!(parts.iter().all(|p| p.refs.iter().all(|r| !r.ends_with(&number))), "a reference names the copy");
    let part = |v: i64| parts.iter().find(|p| p.viewport == v).map(|p| p.part().clone());
    assert!(part(viewport).is_some());
    assert_eq!(part(copied), part(viewport), "the copy draws another part than its source");
}

#[test]
fn a_copied_detail_sheet_frames_its_part_once() {
    let (mut m, _, _) = set();
    let level = m.add_level("T", 30.0).unwrap();
    let mut s = ddc_model::SheetDef::new("Z-1", "Details");
    s.fields.insert(ddc_model::DSET_FIELD.into(), "details:t".into());
    let sheet = m.add_sheet(&s).unwrap();
    let view = ViewRef::Plan { level, cut: 1.2 };
    let v = ViewportDef { sheet, view, scale: 20.0, center: (100.0, 100.0), crop: Some([0.0, 0.0, 2.0, 2.0]), title: "T".into() };
    m.add_viewport(&v).unwrap();
    m.duplicate_sheet(sheet, true, "copy").unwrap();
    let all = crate::sheets::dset_callout::callouts(&m).unwrap();
    let here: Vec<_> = all.iter().filter(|c| c.view == view).collect();
    assert_eq!(here.len(), 1, "the copy adds a second frame");
    assert_eq!(here[0].sheet_number, "Z-1");
}

/// An elevation moved by hand stays where it was put when the set is made again.
#[test]
fn an_elevation_moved_by_hand_keeps_its_line() {
    let (mut m, _) = building(2).unwrap();
    let opt = DsetOptions { standard: "iso".into(), schedules: false, sections: false, ..Default::default() };
    let first = plan_drawing_set(&m, &opt, &ctx()).unwrap().plan;
    m.apply_drawing_set(&first).unwrap();
    let (id, made) = m.view_defs().unwrap().into_iter().find(|v| v.1.kind == ViewKind::Elevation).unwrap();
    // shortened to a part of the front: the record says it is not the set's own line
    let (dx, dy) = (made.b.0 - made.a.0, made.b.1 - made.a.1);
    let moved = SectionSpec { b: (made.a.0 + dx / 2.0, made.a.1 + dy / 2.0), ..made.clone() };
    m.update_view_def(id, &moved).unwrap();
    let again = plan_drawing_set(&m, &opt, &ctx()).unwrap().plan;
    assert_eq!(again.views.iter().find(|v| v.name == made.name), Some(&moved));
    assert!(m.apply_drawing_set(&again).unwrap().kept > 0);
    assert_eq!(m.view_def(id).unwrap(), moved);
}

/// A sheet with the plan of one straight wall 10 m long at 1:`scale` on A3.
fn ten_metres(scale: f64) -> crate::sheets::SheetDrawing {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let wall_type = m.add_wall_type("W", &[layer]).unwrap();
    let wall = ddc_model::WallSpec { a: (0.0, 0.0), b: (10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: Some(0.0) };
    m.add_walls(&[wall]).unwrap();
    let sheet = m.add_sheet(&ddc_model::SheetDef::new("A-1", "Plan")).unwrap();
    let view = ViewRef::Plan { level, cut: 1.2 };
    m.add_viewport(&ViewportDef { sheet, view, scale, center: (200.0, 160.0), crop: None, title: "Plan".into() }).unwrap();
    compose_sheet(&m, sheet, &ctx()).unwrap().drawing
}

/// Whether some straight piece of the lines `runs` is `mm` long.
fn has_piece(runs: &[Vec<[f64; 2]>], mm: f64) -> bool {
    runs.iter().any(|r| r.windows(2).any(|w| ((w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]) - mm).abs() < 0.05))
}

#[test]
fn a_wall_of_ten_metres_measures_true_in_pdf_and_dwg() {
    use crate::dxf::Entity;
    for (scale, mm) in [(50.0, 200.0), (100.0, 100.0)] {
        let d = ten_metres(scale);
        let page: Vec<Vec<[f64; 2]>> = d
            .to_pdf_sheet()
            .items
            .into_iter()
            .flat_map(|i| match i {
                crate::pdf::Item::Polyline { mut pts, closed, .. } => {
                    if closed {
                        pts.extend(pts.first().copied());
                    }
                    vec![pts]
                }
                crate::pdf::Item::Fill { rings, .. } => rings,
                _ => vec![],
            })
            .collect();
        assert!(has_piece(&page, mm), "PDF 1:{scale}: nothing is {mm} mm long");
        let pdf = d.to_pdf().unwrap();
        let text = String::from_utf8_lossy(&pdf);
        let boxed = text.split("/MediaBox [0 0 ").nth(1).unwrap().split(']').next().unwrap();
        let size: Vec<f64> = boxed.split_whitespace().map(|v| v.parse::<f64>().unwrap() * 25.4 / 72.0).collect();
        assert!((size[0] - 420.0).abs() < 0.1 && (size[1] - 297.0).abs() < 0.1, "PDF page {size:?} mm");

        let (bytes, ..) = crate::sheets::to_dwg(&[("A-1", "Plan", &d)]).unwrap();
        let (dwg, _) = crate::dwg::read_bytes_report(&bytes).unwrap();
        let paper: Vec<Vec<[f64; 2]>> = dwg
            .blocks
            .iter()
            .filter(|b| b.name.eq_ignore_ascii_case("*Paper_Space"))
            .flat_map(|b| &b.entities)
            .filter_map(|e| match e {
                Entity::Line(l) => Some(vec![[l.start[0], l.start[1]], [l.end[0], l.end[1]]]),
                Entity::LwPolyline(p) => {
                    let mut pts: Vec<[f64; 2]> = p.vertices.iter().map(|v| [v.x, v.y]).collect();
                    if p.flags & 1 != 0 {
                        pts.extend(pts.first().copied());
                    }
                    Some(pts)
                }
                _ => None,
            })
            .collect();
        assert!(has_piece(&paper, mm), "DWG 1:{scale}: nothing is {mm} mm long");
    }
}

#[test]
fn a_dwg_text_in_another_script_takes_a_font_that_has_it() {
    let plain = ten_metres(100.0);
    let mut arabic = plain.clone();
    let s = "\u{63A}\u{631}\u{641}\u{629}".to_string();
    arabic.marks.push((None, Mark::Text { pos: [50.0, 50.0], h: 2.5, rot: 0.0, s: s.clone(), rgb: None, layer: TAGS }));
    let dxf = arabic.to_dxf();
    let style = dxf.styles.iter().find(|x| x.name == "Arabic").expect("no style for the script");
    assert_eq!(style.font, "NotoSansArabic.ttf");
    assert!(plain.to_dxf().styles.iter().all(|x| x.name != "Arabic"));
    // a later sheet brings its style along
    let (_, _, log) = crate::sheets::to_dwg(&[("A-1", "Plan", &plain), ("A-2", "Plan", &arabic)]).unwrap();
    assert!(!log.iter().any(|l| l.contains("text style")), "{log:?}");
}

#[test]
fn a_later_sheet_of_a_dwg_keeps_its_dashed_lines() {
    let plain = ten_metres(100.0);
    let mut dashed = plain.clone();
    for k in 0..4 {
        let x = 20.0 + 6.0 * f64::from(k);
        let pts = vec![[x, 30.0], [x + 4.0, 30.0]];
        dashed.marks.push((None, Mark::Line { pts, closed: false, weight: 0.25, rgb: None, layer: TAGS }));
    }
    assert!(!dashed.to_dxf().ltypes.is_empty());
    let (_, _, log) = crate::sheets::to_dwg(&[("A-1", "Plan", &plain), ("A-2", "Plan", &dashed)]).unwrap();
    assert!(!log.iter().any(|l| l.contains("linetype")), "{log:?}");
}

#[test]
fn sheets_of_two_sizes_keep_their_own_page_in_one_pdf() {
    let a3 = ten_metres(100.0);
    let mut a1 = a3.clone();
    (a1.width, a1.height) = (841.0, 594.0);
    let pdf = crate::sheets::set::to_pdf(&[a3.to_pdf_sheet(), a1.to_pdf_sheet()]).unwrap();
    let pages: Vec<Vec<f64>> = String::from_utf8_lossy(&pdf)
        .split("/MediaBox [0 0 ")
        .skip(1)
        .map(|t| t.split(']').next().unwrap().split_whitespace().map(|v| (v.parse::<f64>().unwrap() * 25.4 / 72.0).round()).collect())
        .collect();
    assert_eq!(pages, [vec![420.0, 297.0], vec![841.0, 594.0]]);
}

#[test]
fn a_dwg_line_loses_no_character_to_a_script_font() {
    let styled: [(&str, &[u8]); 5] = [
        ("\u{63A}\u{631}\u{641}\u{629}", include_bytes!("../../assets/fonts/shaping/NotoSansArabic.ttf")),
        ("\u{5D7}\u{5D3}\u{5E8}", include_bytes!("../../assets/fonts/shaping/NotoSansHebrew.ttf")),
        ("\u{E2B}\u{E49}\u{E2D}\u{E07}", include_bytes!("../../assets/fonts/shaping/NotoSansThai.ttf")),
        ("\u{915}\u{92E}\u{930}\u{93E}", include_bytes!("../../assets/fonts/shaping/NotoSansDevanagari.ttf")),
        ("\u{995}\u{995}\u{9CD}\u{9B7}", include_bytes!("../../assets/fonts/shaping/NotoSansBengali.ttf")),
    ];
    let style_of = |s: &str| {
        let mut d = ten_metres(100.0);
        d.marks = vec![(None, Mark::Text { pos: [50.0, 50.0], h: 2.5, rot: 0.0, s: s.into(), rgb: None, layer: TAGS })];
        let dxf = d.to_dxf();
        dxf.blocks[0].entities.iter().find_map(|e| match e {
            crate::dxf::Entity::Text(t) => Some(t.style.clone()),
            _ => None,
        })
    };
    for (word, font) in styled {
        assert!(style_of(word).unwrap().is_some(), "{word}: no style for the script");
        let face = ttf_parser::Face::parse(font, 0).unwrap();
        assert!(word.chars().all(|c| face.glyph_index(c).is_some()), "{word}");
        assert!(style_of(&format!("{word} {word}, {word}")).unwrap().is_some(), "{word}: a line of words");
        // the same word with a room number: the script font would drop the digits
        assert_eq!(style_of(&format!("{word} 12 A1")), Some(None), "{word}");
    }
}
