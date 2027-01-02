// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Survey point window: picking, typing, storing and undoing.

use super::survey::{apply, load, Slot};
use super::*;
use crate::modify_tools::tests::walls;
use ddc_geom::v2;

fn ed() -> Editor {
    let mut e = Editor::new_in_memory().unwrap();
    e.topo.survey.open = true;
    load(&mut e);
    e
}

fn pick(e: &mut Editor, slot: Slot, x: f64, y: f64) {
    arm(e, Tool::Survey, Lang::En);
    assert_eq!(e.topo.tool, Some(Tool::Survey), "no terrain is needed");
    e.topo.survey.slot = slot;
    e.handle(Event::Move(v2(x, y)));
    e.handle(Event::Click(v2(x, y)));
}

fn buf(e: &mut Editor) -> &mut survey::Buf {
    e.topo.survey.buf.as_mut().unwrap()
}

#[test]
fn two_picked_points_with_typed_coordinates_are_one_undo_step() {
    let mut e = ed();
    walls(&mut e, &[((0.0, 0.0), (30.0, 0.0))]);
    let empty = e.model.site().unwrap();
    let axis = |e: &Editor| (e.walls[0].a, e.walls[0].b);
    let wall = axis(&e);
    pick(&mut e, Slot::First, 2.0, 5.0);
    assert_eq!(e.topo.tool, None, "one click, then the tool is put away");
    pick(&mut e, Slot::Second, 2.0, 25.0);
    let b = buf(&mut e);
    assert_eq!((b.points[0].at, b.points[1].at), ((2.0, 5.0, 0.0), (2.0, 25.0, 0.0)));
    assert_eq!(b.points[0].real, (0.0, 0.0, 0.0), "nothing is known yet");
    b.mode = 1;
    b.points[0].real = (691_000.0, 5_335_000.0, 520.0);
    b.points[1].real = (691_020.03, 5_335_000.0, 520.0);
    assert_eq!(b.check(), Err("survey.need_system"));
    b.crs.crs_name = " Site grid ".into();
    let left = b.check().unwrap();
    assert!((left.plan - 0.03).abs() < 1e-6, "{left:?}");

    apply(&mut e);
    let s = e.model.site().unwrap();
    assert_eq!(s.crs_name, "Site grid");
    assert!((s.north_deg - 90.0).abs() < 1e-9, "{}", s.north_deg);
    assert_eq!(e.model.survey_points().unwrap().len(), 2);
    assert_eq!(axis(&e), wall, "the model stays where it is");
    // the open window reads the project every frame
    load(&mut e);
    e.undo();
    assert_eq!(e.model.site().unwrap(), empty);
    assert!(e.model.survey_points().unwrap().is_empty());
    load(&mut e);
    assert_eq!(buf(&mut e).points[0], Default::default(), "the form follows the undo");
    e.redo();
    assert_eq!(e.model.survey_points().unwrap().len(), 2);
}

#[test]
fn a_click_takes_the_snap_and_the_height_of_the_level() {
    let mut e = ed();
    let upper = e.add_level("Upper", 3.0).unwrap();
    e.set_level(upper);
    walls(&mut e, &[((0.0, 0.0), (30.0, 0.0))]);
    e.tool.radius = 0.3;
    let end = e.walls[0].b;
    pick(&mut e, Slot::First, end.x + 0.05, end.y + 0.05);
    let at = buf(&mut e).points[0].at;
    let corner = (at.0 - 30.0).abs() < 0.2 && at.1.abs() < 0.2;
    assert!(corner && (at.0, at.1) != (end.x + 0.05, end.y + 0.05), "{at:?}");
    assert_eq!(at.2, 3.0);
}

#[test]
fn a_known_place_prefills_the_point_and_typed_values_stay() {
    let mut e = ed();
    let site = ddc_model::SiteProps { base: (1000.0, 2000.0, 50.0), crs_name: "Site grid".into(), ..Default::default() };
    e.model.set_site(&site).unwrap();
    load(&mut e);
    assert_eq!(buf(&mut e).points[0].real, (1000.0, 2000.0, 50.0));
    pick(&mut e, Slot::First, 10.0, 20.0);
    assert_eq!(buf(&mut e).points[0].real, (1010.0, 2020.0, 50.0));
    buf(&mut e).points[0].real.0 = 1010.5;
    pick(&mut e, Slot::First, 11.0, 20.0);
    assert_eq!(buf(&mut e).points[0].real, (1010.5, 2020.0, 50.0));
    // reading a point leaves the form alone
    let before = buf(&mut e).clone();
    pick(&mut e, Slot::Read, 5.0, 6.0);
    assert_eq!(e.topo.survey.read, Some((5.0, 6.0, 0.0)));
    assert_eq!(*buf(&mut e), before);
    e.handle(Event::Key(Key::Escape));
    assert!(e.model.survey_points().unwrap().is_empty());
}
