// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::v2;
use ddc_model::{GridSpec, LayerSpec, Model, SectionSpec, SheetDef, SolidForm, SolidFrame, SolidSection, SolidSpec, ViewKind, ViewRef, ViewportDef, WallSpec};

use super::*;
use crate::sheets::set::{compose_sheet, Ctx};
use crate::sheets::table::Table;
use crate::sheets::{mark_box, LengthUnits, Mark, GRID, LEVELS};

fn word(k: &str) -> String {
    k.to_string()
}

fn no_tables(_: &str) -> Option<Table> {
    None
}

#[test]
fn heights_are_spread_about_their_middle_and_keep_their_order() {
    assert_eq!(spread(&[0.0, 30.0, 60.0], 8.0), [0.0, 30.0, 60.0]);
    assert_eq!(spread(&[33.0, 0.0, 30.0], 8.0), [35.5, 0.0, 27.5]);
    let v = spread(&[0.0, 7.0, 9.0, 10.0], 8.0);
    assert!(v.windows(2).all(|w| w[1] - w[0] > 8.0 - 1e-9), "{v:?}");
    assert!((v.iter().sum::<f64>() - 26.0).abs() < 1e-9, "{v:?}");
}

/// Two buildings in one section: their axes meet or nearly meet, their storeys lie 0.6 m apart.
#[test]
fn marks_of_two_buildings_in_one_section_stand_clear_of_each_other() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("Ground", 0.0).unwrap();
    for (name, z) in [("First", 3.0), ("First of B", 3.6), ("Roof", 6.6)] {
        m.add_level(name, z).unwrap();
    }
    for y in [0.0, 20.0] {
        let ring = vec![v2(0.0, y), v2(12.0, y), v2(12.0, y + 8.0), v2(0.0, y + 8.0)];
        let form = SolidForm::Extrusion { profile: SolidSection::polygon(ring), start: 0.0, end: 6.6 };
        let s = SolidSpec { level, name: "form".into(), void: false, material: "stone".into(), ifc: None, frame: SolidFrame::default(), form };
        m.add_solid(&s).unwrap();
    }
    for (label, x, y) in [("1", 0.0, 0.0), ("2", 6.0, 0.0), ("3", 12.0, 0.0), ("4", 0.0, 20.0), ("5", 6.5, 20.0), ("6", 12.0, 20.0)] {
        m.add_grid(&GridSpec::line(label, (x, y - 2.0), (x, y + 10.0))).unwrap();
    }
    let s = SectionSpec { kind: ViewKind::Section, name: "A".into(), a: (-1.0, 4.0), b: (13.0, 4.0), depth: 40.0, far_clip: false, steps: vec![] };
    let view = ViewRef::View(m.add_view_def(&s).unwrap());
    let sheet = m.add_sheet(&SheetDef { paper: "A1".into(), ..SheetDef::new("A-1", "Section") }).unwrap();
    m.add_viewport(&ViewportDef { sheet, view, scale: 100.0, center: (300.0, 300.0), crop: None, title: "A".into() }).unwrap();
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &no_tables, index: None, paper: None, text: &word, refs: None };
    let marks = compose_sheet(&m, sheet, &ctx).unwrap().drawing.marks;
    let boxes = |f: &dyn Fn(&Mark) -> bool| -> Vec<[f64; 4]> { marks.iter().filter(|(v, k)| v.is_some() && f(k)).map(|(_, k)| mark_box(k)).collect() };
    let texts = boxes(&|k| matches!(k, Mark::Text { layer: LEVELS, .. }));
    assert_eq!(texts.len(), 8, "a height and a name for each level");
    for (i, a) in texts.iter().enumerate() {
        let hit = texts[i + 1..].iter().find(|b| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]);
        assert!(hit.is_none(), "{a:?} on {hit:?}");
    }
    let rings = boxes(&|k| matches!(k, Mark::Line { closed: true, layer: GRID, pts, .. } if pts.len() > 8));
    assert_eq!(rings.len(), 6);
    let r = (rings[0][2] - rings[0][0]) / 2.0;
    for (i, a) in rings.iter().enumerate() {
        for b in &rings[i + 1..] {
            let (p, q) = (middle(a), middle(b));
            assert!((p[0] - q[0]).hypot(p[1] - q[1]) > 2.0 * r - 0.05, "{a:?} on {b:?}");
        }
    }
}

/// A room 8 x 3 m whose middle is crossed by the flight behind the plane: its name moves off the
/// lines, in a shorter form where the full one has no clear place.
#[test]
fn a_room_name_in_a_section_keeps_off_the_stair() {
    use crate::sheets::{compose, SheetSpec, Viewport, TAGS};
    use ddc_model::{LineClass, PlanView, ViewPrim};
    let mut prims = vec![ViewPrim::RoomTag { room: 1, pos: (4.0, 1.5), name: "Hall".into(), number: "103".into(), area: 19.4, finish: None, cut: Some((8.0, 3.0)) }];
    // treads all over the room but for a strip under the ceiling
    let steps: Vec<((f64, f64), (f64, f64))> = (0..12).map(|k| ((0.0, 0.18 * f64::from(k)), (8.0, 0.18 * f64::from(k)))).collect();
    prims.extend(steps.iter().map(|&(a, b)| ViewPrim::Edge { table: "stair", element: 1, class: LineClass::Projection, a, b }));
    let view = PlanView { prims, bbox: [0.0, 0.0, 8.0, 3.0] };
    let dr = compose(&SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: "iso".into(),
        pens: None,
        fields: Default::default(),
        viewports: vec![Viewport { view: &view, scale: 100.0, rect: None, title: String::new() }],
        units: LengthUnits::Metric,
        area_unit: None,
        logo: None,
        words: None,
    })
    .unwrap();
    let (sc, mc, k) = dr.transforms[0];
    let names: Vec<[f64; 4]> = dr.marks.iter().filter(|(v, m)| v.is_some() && matches!(m, Mark::Text { layer: TAGS, .. })).map(|(_, m)| mark_box(m)).collect();
    assert!(!names.is_empty());
    for (a, _) in steps {
        let y = sc[1] + (a.1 - mc[1]) / k;
        assert!(names.iter().all(|b| b[1] >= y || b[3] <= y), "a tread at {y} under {names:?}");
    }
}

/// The ground of a section runs under the mark of the lowest level: its name stands above it.
#[test]
fn a_level_name_stands_clear_of_the_ground_beside_the_building() {
    use crate::sheets::{compose, SheetSpec, Viewport};
    use ddc_model::{LineClass, PlanView, ViewPrim};
    // the ground ends under the name, just short of it, or well before it
    for end in (0..=10).map(|n| 12.0 + 0.1 * n as f64) {
        let ground = [((-2.0, -0.2), (end, -0.2)), ((end, -0.2), (end, -1.0)), ((end, -1.0), (-2.0, -1.0))];
        let mut prims: Vec<ViewPrim> = ground.iter().map(|&(a, b)| ViewPrim::Edge { table: "toposolid", element: 1, class: LineClass::Projection, a, b }).collect();
        prims.extend([("Ground", 0.0), ("First", 3.0)].map(|(n, z)| ViewPrim::Level { name: n.into(), elevation: z, a: (-1.0, z), b: (12.0, z) }));
        let view = PlanView { prims, bbox: [-2.0, -1.0, 14.0, 6.0] };
        let dr = compose(&SheetSpec {
            paper: "A3".into(),
            landscape: true,
            standard: "iso".into(),
            pens: None,
            fields: Default::default(),
            viewports: vec![Viewport { view: &view, scale: 100.0, rect: None, title: String::new() }],
            units: LengthUnits::Metric,
            area_unit: None,
            logo: None,
            words: None,
        })
        .unwrap();
        let (sc, mc, k) = dr.transforms[0];
        let sheet = |p: (f64, f64)| [sc[0] + (p.0 - mc[0]) / k, sc[1] + (p.1 - mc[1]) / k];
        let drawn = ground.map(|(a, b)| [sheet(a), sheet(b)]);
        let texts: Vec<[f64; 4]> = dr.marks.iter().filter(|(v, m)| v.is_some() && matches!(m, Mark::Text { layer: LEVELS, .. })).map(|(_, m)| mark_box(m)).collect();
        assert_eq!(texts.len(), 4);
        for (i, t) in texts.iter().enumerate() {
            // the lines of the ground run along the sheet's axes
            let on = |l: &[[f64; 2]; 2]| {
                let (x, y) = ([l[0][0].min(l[1][0]), l[0][0].max(l[1][0])], [l[0][1].min(l[1][1]), l[0][1].max(l[1][1])]);
                x[0] < t[2] && x[1] > t[0] - 1.0 && y[0] < t[3] && y[1] > t[1]
            };
            assert!(!drawn.iter().any(on), "{t:?} on the ground {drawn:?}");
            assert!(texts[i + 1..].iter().all(|b| t[0] >= b[2] || b[0] >= t[2] || t[1] >= b[3] || b[1] >= t[3]), "{texts:?}");
        }
    }
}

/// Two buildings with a yard between them: no section of a set runs in the yard.
#[test]
fn the_sections_of_a_set_run_through_a_building() {
    use crate::sheets::dset::add_default_views;
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("Ground", 0.0).unwrap();
    m.add_level("Roof", 6.0).unwrap();
    // the yard is the widest bay and holds the middle of the plot
    let (a, b) = ((0.0, 9.0), (24.0, 30.0));
    for (y0, y1) in [a, b] {
        let ring = vec![v2(0.0, y0), v2(12.0, y0), v2(12.0, y1), v2(0.0, y1)];
        let form = SolidForm::Extrusion { profile: SolidSection::polygon(ring), start: 0.0, end: 6.0 };
        let s = SolidSpec { level, name: "form".into(), void: false, material: "stone".into(), ifc: None, frame: SolidFrame::default(), form };
        m.add_solid(&s).unwrap();
    }
    for (label, y) in [("A", 0.0), ("B", 9.0), ("C", 24.0), ("D", 30.0)] {
        m.add_grid(&GridSpec::line(label, (-2.0, y), (14.0, y))).unwrap();
    }
    assert!(add_default_views(&mut m).unwrap() > 0);
    let along: Vec<f64> = m.view_defs().unwrap().into_iter().map(|(_, s)| s).filter(|s| s.kind == ViewKind::Section && (s.a.1 - s.b.1).abs() < 1e-6).map(|s| s.a.1).collect();
    assert_eq!(along.len(), 1);
    assert!((along[0] - 4.5).abs() < 1e-6, "the middle bay of the larger building, not {}", along[0]);
}

/// The same two buildings turned: the yard stays open in their own axes, wide as their boxes in
/// the model's axes reach over it.
#[test]
fn the_sections_of_turned_buildings_run_through_a_building() {
    use crate::sheets::dset::add_default_views;
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("Ground", 0.0).unwrap();
    m.add_level("Roof", 6.0).unwrap();
    let wt = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let (sn, cs) = 30f64.to_radians().sin_cos();
    let at = |x: f64, y: f64| (x * cs - y * sn, x * sn + y * cs);
    for (y0, y1) in [(0.0, 8.0), (17.0, 23.0)] {
        let c = [at(0.0, y0), at(12.0, y0), at(12.0, y1), at(0.0, y1), at(0.0, y0)];
        for p in c.windows(2) {
            let s = WallSpec { a: p[0], b: p[1], level, base_offset: 0.0, height: 6.0, wall_type: wt, offset0: None };
            m.add_wall(&s).unwrap();
        }
    }
    for (label, y) in [("A", 0.0), ("B", 8.0), ("C", 17.0), ("D", 23.0)] {
        m.add_grid(&GridSpec::line(label, at(-2.0, y), at(14.0, y))).unwrap();
    }
    assert!(add_default_views(&mut m).unwrap() > 0);
    let back = |p: (f64, f64)| (p.0 * cs + p.1 * sn, p.1 * cs - p.0 * sn);
    let along: Vec<f64> = m
        .view_defs()
        .unwrap()
        .into_iter()
        .filter(|(_, s)| s.kind == ViewKind::Section && (back(s.a).1 - back(s.b).1).abs() < 1e-6)
        .map(|(_, s)| back(s.a).1)
        .collect();
    assert_eq!(along.len(), 1);
    assert!((along[0] - 4.0).abs() < 0.2, "the middle bay of the larger building, not {}", along[0]);
}
