// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::v2;
use ddc_model::{Model, SectionSpec, SheetDef, SolidForm, SolidFrame, SolidSection, SolidSpec, ViewKind, ViewRef, ViewportDef};

use super::*;
use crate::sheets::dset::{mark_box, pack_level, pack_views, Region};
use crate::sheets::set::{compose_sheet, Ctx};
use crate::sheets::table::Table;
use crate::sheets::{arrange_level, view_foot, view_zero, LengthUnits, Mark};

fn word(k: &str) -> String {
    k.to_string()
}

fn no_tables(_: &str) -> Option<Table> {
    None
}

fn ctx() -> Ctx<'static> {
    Ctx { units: LengthUnits::Metric, schedules: &no_tables, index: None, paper: None, text: &word, refs: None }
}

/// A view at 1:100 from elevation `lo` to `hi`, 60 mm wide with 10 mm for its title.
fn view(lo: f64, hi: f64) -> (Foot, Zero) {
    let h = (hi - lo) * 10.0;
    (Foot { l: 30.0, r: 30.0, b: h / 2.0 + 10.0, t: h / 2.0 }, zero_at((lo + hi) / 2.0, 100.0))
}

fn packed(views: &[(Foot, Zero)]) -> Vec<Vec<(usize, (f64, f64))>> {
    let (feet, zeros): (Vec<Foot>, Vec<Zero>) = views.iter().copied().unzip();
    pack_level(&feet, &zeros, &Region::of("iso", "A1").unwrap())
}

#[test]
fn views_of_one_row_have_elevation_zero_at_one_height() {
    let views = [view(0.0, 9.0), view(-3.0, 6.0), view(-1.0, 14.0)];
    let p = packed(&views);
    assert_eq!(p.len(), 1);
    let zero: Vec<f64> = p[0].iter().map(|&(i, c)| c.1 + views[i].1.unwrap().1).collect();
    assert!(zero.iter().all(|z| (z - zero[0]).abs() < 1e-9), "{zero:?}");
    let reg = Region::of("iso", "A1").unwrap();
    for &(i, c) in &p[0] {
        assert!(c.1 + views[i].0.t <= reg.frame[3] && c.1 - views[i].0.b >= reg.frame[1], "view {i} stays in the frame");
    }
}

#[test]
fn views_of_other_heights_or_scales_hang_from_the_top_of_the_row() {
    let top = |views: &[(Foot, Zero)]| -> Vec<f64> {
        let p = packed(views);
        assert_eq!(p.len(), 1);
        p[0].iter().map(|&(i, c)| c.1 + views[i].0.t).collect()
    };
    let (low, high) = (view(0.0, 9.0), view(30.0, 36.0));
    let t = top(&[low, high]);
    assert!((t[0] - t[1]).abs() < 1e-9, "a part of the tower above is not hung 300 mm up: {t:?}");
    let fine = (low.0, zero_at(1.0, 50.0));
    let t = top(&[low, fine]);
    assert!((t[0] - t[1]).abs() < 1e-9, "{t:?}");
    let feet = [low.0, high.0, fine.0];
    let reg = Region::of("iso", "A1").unwrap();
    assert_eq!(pack_level(&feet, &[None; 3], &reg), pack_views(&feet, &reg), "plans are packed as before");
}

fn block(m: &mut Model, level: i64, r: [f64; 4], z: (f64, f64)) {
    let ring = vec![v2(r[0], r[1]), v2(r[2], r[1]), v2(r[2], r[3]), v2(r[0], r[3])];
    let form = SolidForm::Extrusion { profile: SolidSection::polygon(ring), start: z.0, end: z.1 };
    let s = SolidSpec { level, name: "form".into(), void: false, material: "stone".into(), ifc: None, frame: SolidFrame::default(), form };
    m.add_solid(&s).unwrap();
}

/// Two sections of one building on a sheet: one through its tower, one through a wing with a
/// cellar under it. The level marks of both stand at one height.
#[test]
fn a_storey_is_at_one_height_in_neighbouring_sections() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("Ground", 0.0).unwrap();
    block(&mut m, level, [0.0, 0.0, 8.0, 5.0], (0.0, 14.0));
    block(&mut m, level, [0.0, 10.0, 8.0, 15.0], (-3.0, 6.0));
    let sheet = SheetDef { paper: "A1".into(), ..SheetDef::new("A-1", "Sections") };
    let id = m.add_sheet(&sheet).unwrap();
    let mut views = vec![];
    for (name, y) in [("A", 2.0), ("B", 12.0)] {
        let s = SectionSpec { kind: ViewKind::Section, name: name.into(), a: (-1.0, y), b: (9.0, y), depth: 1.0, far_clip: true, steps: vec![] };
        let view = ViewRef::View(m.add_view_def(&s).unwrap());
        views.push(ViewportDef { sheet: id, view, scale: 100.0, center: (0.0, 0.0), crop: None, title: name.into() });
    }
    let feet: Vec<Foot> = views.iter().map(|v| view_foot(&m, &sheet, v, None, 0.0, &ctx()).unwrap()).collect();
    let zeros: Vec<Zero> = views.iter().map(|v| view_zero(&m, &sheet, v, None).unwrap()).collect();
    let pages = arrange_level(&m, &sheet, &feet, &zeros, &[], &word).unwrap();
    assert_eq!(pages.len(), 1);
    for &(i, center) in &pages[0].views {
        m.add_viewport(&ViewportDef { center, ..views[i].clone() }).unwrap();
    }
    let c = compose_sheet(&m, id, &ctx()).unwrap();
    let named = c.drawing.marks.iter().filter_map(|(v, k)| match k {
        Mark::Text { s, pos, .. } if v.is_some() && s == "Ground" => Some(pos[1]),
        _ => None,
    });
    let at: Vec<f64> = named.collect();
    assert_eq!(at.len(), 2, "each section names the level once: {at:?}");
    assert!((at[0] - at[1]).abs() < 1e-6, "{at:?}");
}

/// The scales of the two sections of a set of one block; both are whole, on one sheet and inside
/// its frame.
fn sections_of(size: [f64; 3]) -> Vec<f64> {
    use crate::sheets::dset::{plan_drawing_set, DsetOptions};
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("Ground", 0.0).unwrap();
    block(&mut m, level, [0.0, 0.0, size[0], size[1]], (0.0, size[2]));
    let opt = DsetOptions { standard: "iso".into(), schedules: false, elevations: false, ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    let of = |s: i64| m.viewports(s).unwrap().into_iter().map(|v| v.1).filter(|v| matches!(v.view, ViewRef::View(_))).collect::<Vec<_>>();
    let on: Vec<(i64, Vec<ViewportDef>)> = ids.iter().map(|&s| (s, of(s))).filter(|x| !x.1.is_empty()).collect();
    assert_eq!(on.len(), 1, "the sections are on one sheet: {on:?}");
    let (sheet, views) = &on[0];
    assert_eq!(views.len(), 2, "{views:?}");
    assert!(views[0].view != views[1].view && views.iter().all(|v| v.crop.is_none()), "each section once and whole: {views:?}");
    let paper = &p.plan.sheets.iter().find(|s| s.viewports.iter().any(|v| matches!(v.view, ddc_model::DsetRef::Def(_)))).unwrap().def.paper;
    let f = Region::of("iso", paper).unwrap().frame;
    let c = compose_sheet(&m, *sheet, &ctx()).unwrap();
    for (_, k) in c.drawing.marks.iter().filter(|x| x.0.is_some()) {
        let b = mark_box(k);
        assert!(b[0] >= f[0] - 1e-6 && b[1] >= f[1] - 1e-6 && b[2] <= f[2] + 1e-6 && b[3] <= f[3] + 1e-6, "{k:?} is off the frame {f:?}");
    }
    views.iter().map(|v| v.scale).collect()
}

/// Two small sections that leave most of a sheet at 1:100 empty and stand on one at 1:50 too.
#[test]
fn sections_that_leave_a_sheet_half_empty_take_the_finer_scale() {
    assert_eq!(sections_of([5.0, 4.0, 3.0]), [50.0, 50.0]);
}

/// At 1:50 the two would need a second sheet: the next scale keeps them whole on one.
#[test]
fn sections_too_wide_for_one_sheet_at_the_finer_scale_keep_the_next() {
    assert_eq!(sections_of([7.0, 6.0, 5.0]), [100.0, 100.0]);
}
