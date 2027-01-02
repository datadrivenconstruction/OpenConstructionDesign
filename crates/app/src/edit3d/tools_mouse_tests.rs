// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mass, host, turning and copying tools by presses in the 3D view: each step against the model,
//! the plan tool, the drawn body, undo, redo and the reopened file.

use super::edit_mouse::{body_box, near};
use super::*;
use crate::units::{set_ui_decimal_mark, typed_reading, DecimalMark, Units};
use ddc_model::{Form, MassSpec};
use rusqlite::types::Value;

type Rows = Vec<(String, Vec<Value>)>;

const TABLES: [&str; 12] =
    ["wall", "opening", "slab", "ceiling", "roof", "stair", "ramp", "col", "beam", "comp", "mass", "curtain_wall"];

fn rows(m: &ddc_model::Model) -> Rows {
    let mut out = vec![];
    for t in TABLES {
        let mut st = m.sql().prepare(&format!("SELECT * FROM {t} ORDER BY id")).unwrap_or_else(|e| panic!("{t}: {e}"));
        let n = st.column_count();
        let got = st.query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>()).unwrap();
        out.extend(got.map(|r| (t.to_string(), r.unwrap())));
    }
    out
}

/// Numbers within 2 cm (also those written in a text), packed outlines by their length,
/// everything else alike.
fn alike(a: &Rows, b: &Rows) -> Result<(), String> {
    let numbers = |s: &str| s.split([',', ';']).map(|n| n.trim().parse::<f64>().ok()).collect::<Option<Vec<_>>>();
    let cell = |x: &Value, y: &Value| match (x, y) {
        (Value::Real(x), Value::Real(y)) => near(*x, *y, 0.02),
        (Value::Blob(x), Value::Blob(y)) => x.len() == y.len(),
        (Value::Text(x), Value::Text(y)) if x != y => match (numbers(x), numbers(y)) {
            (Some(p), Some(q)) => p.len() == q.len() && p.iter().zip(&q).all(|(p, q)| near(*p, *q, 0.02)),
            _ => false,
        },
        _ => x == y,
    };
    if a.len() != b.len() {
        return Err(format!("{} rows and {}", a.len(), b.len()));
    }
    for ((t, x), (u, y)) in a.iter().zip(b) {
        if t != u || x.len() != y.len() || !x.iter().zip(y).all(|(p, q)| cell(p, q)) {
            return Err(format!("{t} {x:?}\n{u} {y:?}"));
        }
    }
    Ok(())
}

impl Rig {
    /// One step of the model: undone, done again, saved and opened again with the same rows.
    fn proven(&mut self, what: &str, before: &Rows, steps: usize) {
        let after = rows(&self.a.ed.model);
        assert_ne!(*before, after, "{what}: nothing written, {}", self.status());
        assert_eq!(self.a.ed.undo_len(), steps + 1, "{what}: one undo step");
        self.a.ed.undo();
        self.settle();
        assert_eq!(*before, rows(&self.a.ed.model), "{what}: undone");
        self.a.ed.redo();
        self.settle();
        assert_eq!(after, rows(&self.a.ed.model), "{what}: done again");
        let dir = std::env::temp_dir().join(format!("ddc-w5-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("m.db");
        _ = std::fs::remove_file(&file);
        self.a.ed.model.backup_to(&file).unwrap();
        let again = rows(&ddc_model::Model::open(&file.to_string_lossy()).unwrap());
        _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after, again, "{what}: opened again");
    }

    /// Text as a keyboard sends it: the press of each key, then its character.
    fn spelled(&mut self, s: &str) {
        for c in s.chars() {
            let key = Key::from_name(&c.to_uppercase().to_string());
            let press = key.map(|key| Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            self.frame(press.into_iter().chain([Event::Text(c.to_string())]).collect());
        }
    }

    fn steps(&self) -> (Rows, usize) {
        (rows(&self.a.ed.model), self.a.ed.undo_len())
    }

    /// The storey three metres up, made when the project has none there.
    fn upstairs(&mut self) -> f64 {
        let z = self.a.ed.elevation + 3.0;
        let at = |r: &Rig| r.a.ed.levels().iter().find(|l| near(l.2, z, 1e-6)).map(|l| l.0);
        if at(self).is_none() {
            self.a.ed.add_level("Up", z);
        }
        let id = at(self).expect("the level above");
        self.a.ed.set_level(id);
        self.settle();
        self.look();
        z
    }

    fn cube(&mut self, z: f64) -> i64 {
        let level = self.a.ed.level;
        let form = Form::Cuboid { lo: (0.0, 0.0, z), hi: (2.0, 2.0, z + 2.0) };
        let id = self.a.ed.model.add_mass(&MassSpec { level, name: "Box".into(), void: false, inplace: false, form }).unwrap();
        self.a.ed.reload().unwrap();
        self.settle();
        id
    }

    fn volume(&self, mass: i64) -> f64 {
        self.a.ed.model.mass_body(mass).unwrap().volume()
    }
}

#[test]
fn a_length_typed_for_a_form_is_in_the_units_of_the_project() {
    for (units, text, want) in [(Units::Metric, "1500", 1.5), (Units::Metric, "1.5 m", 1.5), (Units::Imperial, "5'", 1.524), (Units::Imperial, "2'-6\"", 0.762)] {
        let mut r = Rig::new(&[]);
        r.a.ed.set_units(units);
        let m = r.cube(0.0);
        r.flat_look();
        assert!(r.a.run("mass.push_pull"));
        r.settle();
        r.lone_click([1.0, 1.0, 2.0]);
        let (before, steps) = r.steps();
        r.spelled(text);
        // the text, its unit and the length it makes stand at the cursor
        let label = r.a.ed.mass.as_ref().unwrap().typed_label().expect("a label");
        let _ = r.text_at(&label);
        assert!(label.starts_with(text) && label.contains(" = "), "{label}");
        r.key(Key::Enter);
        assert!(near(r.volume(m), 8.0 + 4.0 * want, 1e-6), "{text}: {} {}", r.volume(m), r.status());
        r.proven(text, &before, steps);
    }
}

#[test]
fn a_number_without_a_unit_too_small_to_be_meant_makes_no_form() {
    for (text, made) in [("3", false), ("3 mm", true), ("3 m", true)] {
        set_ui_decimal_mark(DecimalMark::Point);
        let mut r = Rig::new(&[]);
        let m = r.cube(0.0);
        r.flat_look();
        assert!(r.a.run("mass.push_pull"));
        r.settle();
        r.lone_click([1.0, 1.0, 2.0]);
        r.spelled(text);
        r.key(Key::Enter);
        assert_eq!(!near(r.volume(m), 8.0, 1e-6), made, "{text}: {} {}", r.volume(m), r.status());
        assert_eq!(r.a.ed.mass.as_ref().is_some_and(|t| t.input == text), !made, "{text}: a refused text stays");
    }
}

/// The label at the cursor and Enter read one text alike, with either decimal mark.
#[test]
fn a_comma_in_a_form_length_is_shown_as_enter_takes_it() {
    for (mark, text, want) in [
        (DecimalMark::Point, "1,500", Some(1.5)),
        (DecimalMark::Point, "1000,500", None),
        (DecimalMark::Comma, "1500,5", Some(1.5005)),
        (DecimalMark::Comma, "1000,500", None),
    ] {
        set_ui_decimal_mark(mark);
        let mut r = Rig::new(&[]);
        let m = r.cube(0.0);
        r.flat_look();
        assert!(r.a.run("mass.push_pull"));
        r.settle();
        r.lone_click([1.0, 1.0, 2.0]);
        r.spelled(text);
        let label = typed_reading(text, Units::Metric, mark);
        let _ = r.text_at(&label);
        assert_eq!(label.contains(" = "), want.is_some(), "{mark:?} {label}");
        r.key(Key::Enter);
        assert!(near(r.volume(m), 8.0 + 4.0 * want.unwrap_or(0.0), 1e-6), "{mark:?} {text}: {}", r.status());
        assert_eq!(r.a.ed.mass.as_ref().is_some_and(|t| t.input == text), want.is_none(), "{mark:?} {text}: a refused text stays");
    }
}

#[test]
fn a_terrain_height_is_typed_in_the_units_of_the_project() {
    for (mark, units, text, want) in [
        (DecimalMark::Point, Units::Metric, "1500", Some(1.5)),
        (DecimalMark::Point, Units::Metric, "1.5 m", Some(1.5)),
        (DecimalMark::Point, Units::Metric, "1000,500", None),
        (DecimalMark::Point, Units::Imperial, "60", Some(1.524)),
        (DecimalMark::Point, Units::Imperial, "5' 6\"", Some(1.6764)),
        (DecimalMark::Point, Units::Metric, "3", None),
        (DecimalMark::Comma, Units::Metric, "1500,5", Some(1.5005)),
        (DecimalMark::Comma, Units::Metric, "1000,500", None),
    ] {
        set_ui_decimal_mark(mark);
        let mut r = Rig::new(&[]);
        r.a.ed.set_units(units);
        crate::topo::arm(&mut r.a.ed, crate::topo::Tool::Points, ddc_ui::i18n::Lang::En);
        r.settle();
        let was = r.a.ed.topo.opts.elevation;
        let at = r.screen([2.0, 2.0, 0.0]);
        r.frame(vec![Event::PointerMoved(at)]);
        r.spelled(text);
        let _ = r.text_at(&typed_reading(text, units, mark));
        r.key(Key::Enter);
        let now = r.a.ed.topo.opts.elevation;
        assert!(near(now, want.unwrap_or(was), 1e-9), "{text}: {now} {}", r.status());
        assert_eq!(r.a.ed.topo.input.is_empty(), want.is_some(), "{text}: a refused text stays");
    }
}

#[test]
fn a_plan_tool_in_3d_shows_its_plane_its_length_and_what_is_typed() {
    fn grid(r: &Rig) -> usize {
        let col = crate::overlay::pal(r.a.view.dark).ink.gamma_multiply(0.35);
        r.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == col)).count()
    }
    let mut r = Rig::new(&[]);
    let z = r.upstairs();
    let over = |r: &mut Rig, p: [f64; 3]| {
        let at = r.screen(p);
        r.frame(vec![Event::PointerMoved(at)]);
        r.settle();
        at
    };
    _ = over(&mut r, [2.0, 2.0, z]);
    assert_eq!(grid(&r), 0, "no tool, no plane");
    assert!(r.a.run("arch.stair"));
    r.settle();
    assert_eq!(r.a.view.e3.tool, Tool::Select, "a tool of the plan");
    _ = over(&mut r, [2.0, 2.0, z]);
    assert!(grid(&r) > 30, "the plane of the level: {}", grid(&r));
    r.key(Key::Escape);
    // the place of a point element is marked under the cursor
    crate::tools::arm(&mut r.a.ed, crate::tools::Kind::Column, ddc_ui::i18n::Lang::En);
    r.settle();
    let at = over(&mut r, [1.0, 1.0, z]);
    let mark = |s: &egui::epaint::ClippedShape| {
        let b = s.shape.visual_bounding_rect();
        b.is_positive() && b.size().max_elem() < 24.0 && (b.center() - at).length() < 2.0
    };
    assert!(r.shapes.iter().any(mark), "a mark at {at:?}");
    r.key(Key::Escape);
    // the length being drawn, and the typed one with its unit
    assert!(r.a.run("str.beam"));
    r.settle();
    r.lone_click([0.0, 0.0, z]);
    _ = over(&mut r, [3.0, 0.0, z]);
    r.spelled("2500");
    r.settle();
    let _ = r.text_at(&crate::units::display_length(2.5, Units::Metric));
    let _ = r.text_at(&typed_reading("2500", Units::Metric, r.a.ed.tool.mark));
}

/// A click between four walls makes the ceiling the plan makes there; outside it makes none.
#[test]
fn a_ceiling_is_picked_between_the_walls_in_3d_as_in_the_plan() {
    use crate::wall_tool::Event as E;
    let rings = |r: &Rig| {
        let id = r.a.ed.model.sql().query_row("SELECT id FROM ceiling", [], |q| q.get::<_, i64>(0)).unwrap_or_else(|e| panic!("{e} {}", r.status()));
        r.a.ed.model.ceiling_rings(id).unwrap()
    };
    for (units, up) in [(Units::Metric, false), (Units::Metric, true), (Units::Imperial, true)] {
        let start = || {
            let mut r = Rig::new(&[]);
            r.a.ed.set_units(units);
            let z = if up { r.upstairs() } else { r.a.ed.elevation };
            r.a.ed.commit_walls(BOX.iter().map(|(a, b)| (v2(a.0, a.1), v2(b.0, b.1))).collect());
            r.a.ed.selection.clear();
            r.settle();
            assert!(r.a.run("arch.ceiling"));
            r.settle();
            assert!(r.a.ed.model_tool().is_some_and(|t| t.opts.pick), "a ceiling is picked first of all");
            (r, z)
        };
        let (mut r, z) = start();
        let (before, steps) = r.steps();
        r.lone_click([2.0, 2.0, z]);
        assert_eq!(r.count("ceiling"), 1, "up {up}: {}", r.status());
        let (mut plan, _) = start();
        plan.a.ed.handle(E::Move(v2(2.0, 2.0)));
        plan.a.ed.handle(E::Click(v2(2.0, 2.0)));
        let (a, b) = (rings(&r), rings(&plan));
        assert_eq!(a.iter().map(Vec::len).collect::<Vec<_>>(), b.iter().map(Vec::len).collect::<Vec<_>>());
        assert!(a.concat().iter().zip(&b.concat()).all(|(p, q)| near(p.0, q.0, 1e-6) && near(p.1, q.1, 1e-6)), "{a:?} {b:?}");
        r.lone_click([7.0, 2.0, z]);
        assert_eq!(r.count("ceiling"), 1, "outside the walls");
        r.key(Key::Escape);
        r.key(Key::Escape);
        r.proven("ceiling", &before, steps);
    }
}

#[test]
fn a_letter_after_a_number_is_its_unit_and_starts_no_command() {
    let mut r = Rig::new(&[((0.0, 2.0), (4.0, 2.0))]);
    r.a.view.e3.gizmo = true;
    let w = r.walls()[0];
    r.pick(Target::new(Cat::Wall, w));
    let (before, steps) = r.steps();
    let e = &r.a.view.e3;
    let o = e.gizmo_origin(e.bodies.as_ref().unwrap()).expect("a gizmo");
    let tip = gizmo::Shape::new(&Cam::new(&r.a.view.camera, e.rect.unwrap()), o).axis_end(0);
    let on = |k: f32| {
        let p = o + (tip - o) * k;
        [f64::from(p.x), f64::from(p.y), f64::from(p.z)]
    };
    let (from, to) = (r.screen(on(0.8)), r.screen(on(1.6)));
    r.frame(vec![Event::PointerMoved(from)]);
    r.mouse(from, true);
    r.frame(vec![Event::PointerMoved(from + (to - from) * 0.5)]);
    r.frame(vec![Event::PointerMoved(to)]);
    r.spelled("1.5 m");
    let left = r.ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: Key::M, .. })));
    assert!(!left, "the shell gets no M: MM is a command of its own");
    r.key(Key::Enter);
    r.mouse(to, false);
    r.settle();
    let s = &r.a.ed.walls[0];
    assert!(near(s.a.x, 1.5, 1e-6) && near(s.a.y, 2.0, 1e-6), "{:?} {}", s.a, r.status());
    r.proven("move", &before, steps);
}

#[test]
fn a_length_that_is_no_number_changes_no_form() {
    let mut r = Rig::new(&[]);
    let m = r.cube(0.0);
    r.flat_look();
    r.pick(Target::from_sel(Sel::Mass(m)).expect("a mass"));
    assert!(r.a.run("mass.shell"));
    r.settle();
    r.lone_click([1.0, 1.0, 2.0]);
    r.typed("3..5");
    r.key(Key::Enter);
    assert!(near(r.volume(m), 8.0, 1e-9) && r.a.ed.mass.is_some(), "{} {}", r.volume(m), r.status());
    // the keys belong to the command: Backspace corrects the text and deletes nothing
    (0..4).for_each(|_| r.key(Key::Backspace));
    r.typed("200");
    r.key(Key::Enter);
    assert_eq!(r.count("mass"), 1);
    assert!(near(r.volume(m), 8.0 - 1.6 * 1.6 * 1.8, 1e-6), "{} {}", r.volume(m), r.status());
}

#[test]
fn a_face_is_pulled_by_the_path_of_the_cursor() {
    for (floor, up) in [(false, false), (true, false), (false, true)] {
        let mut r = Rig::new(&[]);
        let z = if up { r.upstairs() } else { 0.0 };
        if floor {
            r.slab(0.0);
        }
        let m = r.cube(0.0);
        r.flat_look();
        assert!(r.a.run("mass.push_pull"));
        r.settle();
        r.lone_click([1.0, 1.0, z + 2.0]);
        let (before, steps) = r.steps();
        let (from, to) = (r.screen([1.0, 1.0, z + 2.0]), r.screen([1.0, 1.0, z + 3.0]));
        r.drag(from, to);
        assert!(near(r.volume(m), 12.0, 0.45), "floor {floor} up {up}: {} {}", r.volume(m), r.status());
        r.proven("pull", &before, steps);
    }
}

#[test]
fn an_outline_on_a_raised_face_is_pushed_where_it_was_drawn() {
    let mut r = Rig::new(&[]);
    let z = r.upstairs();
    let m = r.cube(0.5);
    assert!(r.a.run("mass.push_region"));
    r.settle();
    let top = z + 2.5;
    let (before, steps) = r.steps();
    for (x, y) in [(0.5, 0.5), (1.5, 0.5), (1.5, 1.5), (0.5, 1.5)] {
        r.lone_click([x, y, top]);
    }
    r.typed("500");
    r.key(Key::Enter);
    assert!(near(r.volume(m), 8.5, 0.02), "{} {}", r.volume(m), r.status());
    r.proven("outline", &before, steps);
}

/// The ribbon tools pressed on the upper storey write the same rows from the plan and from 3D.
#[test]
fn elements_of_the_upper_storey_are_the_same_from_the_plan_and_from_3d() {
    use crate::wall_tool::{Event as E, Key as K};
    let line: &[(f64, f64)] = &[(0.5, 0.5), (3.5, 0.5)];
    let ring: &[(f64, f64)] = &[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
    let mut bad = vec![];
    for units in [Units::Metric, Units::Imperial] {
        for (tool, pts) in [
            ("arch.stair", line), ("arch.ramp", line), ("str.beam", line), ("arch.column", &line[..1]),
            ("arch.floor", ring), ("str.slab", ring), ("arch.ceiling", ring), ("arch.roof", ring),
        ] {
            let start = |tool: &str| {
                let mut r = Rig::new(&[]);
                r.a.ed.set_units(units);
                let z = r.upstairs();
                // a stair climbs to the storey above
                let own = r.a.ed.level;
                r.a.ed.add_level("Top", z + 3.0);
                r.a.ed.set_level(own);
                r.settle();
                assert!(r.a.run(tool), "{tool}");
                r.settle();
                // a ceiling is first of all picked inside walls: here it is outlined
                if let Some(t) = r.a.ed.model_tool_mut() {
                    t.opts.pick = false;
                }
                (r, z)
            };
            let (mut d3, z) = start(tool);
            let (before, steps) = d3.steps();
            pts.iter().for_each(|p| d3.lone_click([p.0, p.1, z]));
            d3.key(Key::Enter);
            let (mut plan, _) = start(tool);
            for p in pts {
                plan.a.ed.handle(E::Move(v2(p.0, p.1)));
                plan.a.ed.handle(E::Click(v2(p.0, p.1)));
            }
            plan.a.ed.handle(E::Key(K::Enter));
            let (a, b) = (rows(&d3.a.ed.model), rows(&plan.a.ed.model));
            if a.len() == before.len() {
                bad.push(format!("{units:?} {tool}: nothing, {}", d3.status()));
            } else if let Err(e) = alike(&a, &b) {
                bad.push(format!("{units:?} {tool}: {e}"));
            } else {
                d3.key(Key::Escape);
                d3.key(Key::Escape);
                d3.proven(tool, &before, steps);
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_window_stands_where_the_wall_of_the_upper_storey_is_clicked() {
    let mut r = Rig::new(&[]);
    let z = r.upstairs();
    r.a.ed.commit_walls(vec![(v2(0.0, 0.0), v2(6.0, 0.0))]);
    r.a.ed.selection.clear();
    r.flat_look();
    assert!(r.a.run("arch.window"));
    r.settle();
    let (before, steps) = r.steps();
    let t = r.half();
    r.lone_click([4.0, -t, z + 2.6]);
    let o = *r.a.ed.openings.first().unwrap_or_else(|| panic!("{}", r.status()));
    assert!(near(o.along + o.width / 2.0, 4.0, 0.11), "{o:?}");
    assert!(near(o.sill, r.a.ed.otool.ty.sill, 1e-9), "{o:?}");
    r.key(Key::Escape);
    r.key(Key::Escape);
    r.proven("window", &before, steps);
}

/// A markup keeps the point of the model that was clicked, whatever level the 3D view stands on.
#[test]
fn a_markup_drawn_on_the_upper_storey_keeps_the_points_clicked() {
    use ddc_model::{MarkupKind, MarkupQuery};
    let mut r = Rig::new(&[]);
    let z = r.upstairs();
    r.flat_look();
    crate::markup_tool::arm(&mut r.a.ed, MarkupKind::Arrow, "", None);
    let want = [[1.0, 1.0, z], [3.0, 2.0, z]];
    want.iter().for_each(|p| r.lone_click(*p));
    let found = r.a.ed.model.markup_find(&MarkupQuery::default()).unwrap();
    assert_eq!(found.len(), 1, "{}", r.status());
    for (p, q) in found[0].markup.pts.iter().zip(&want) {
        assert!((0..3).all(|k| near(p[k], q[k], 0.03)), "{p:?} for {q:?}");
    }
}

/// Backspace while a markup is drawn takes back its point, not the wall picked before.
#[test]
fn backspace_in_a_markup_leaves_the_picked_wall() {
    use ddc_model::MarkupKind;
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    r.flat_look();
    let w = Target::new(Cat::Wall, r.walls()[0]);
    r.pick(w);
    crate::markup_tool::arm(&mut r.a.ed, MarkupKind::Cloud, "", None);
    r.lone_click([2.0, 2.0, 0.0]);
    r.key(Key::Backspace);
    assert_eq!(r.walls().len(), 1, "{}", r.status());
    assert!(!r.a.ed.selection.is_empty(), "the wall stays picked");
    assert!(crate::markup_tool::armed() && !crate::markup_tool::back(), "the point is gone, the tool stays");
    r.key(Key::Escape);
    assert!(!crate::markup_tool::armed());
}

#[test]
fn walls_are_attached_to_the_floor_clicked() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    r.slab(4.0);
    r.flat_look();
    let w = Target::new(Cat::Wall, r.walls()[0]);
    r.pick(w);
    assert!(r.a.run("e3d.attach_top"));
    r.settle();
    let (before, steps) = r.steps();
    r.lone_click([6.0, 2.0, 4.0]);
    assert_eq!(r.a.ed.undo_len(), steps + 1, "{}", r.status());
    let under = body_box(&r, w).max.z;
    let slab = r.a.view.e3.bodies.as_ref().unwrap().list.iter().find(|b| b.target.is_some_and(|t| t.cat == Cat::Slab)).unwrap().aabb;
    assert!((under - slab.min.z).abs() < 1e-3, "wall top {under}, floor {}", slab.min.z);
    r.a.ed.undo();
    r.settle();
    assert_eq!(before, rows(&r.a.ed.model));
    assert!((body_box(&r, w).max.z - 3.0).abs() < 1e-3);
}

#[test]
fn tab_reaches_the_wall_behind_and_the_click_takes_it() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
    r.flat_look();
    let eye = r.a.view.camera.eye();
    // a point of the far wall seen through the near one
    let far = if eye.y < 1.0 { (2.0, 0.6) } else { (0.0, 0.6) };
    let at = r.screen([2.0, far.0, far.1]);
    let sel = |r: &Rig| r.a.ed.selection.clone();
    r.click_at(at);
    let first = sel(&r);
    assert_eq!(first.len(), 1);
    for _ in 0..30 {
        r.frame(vec![]);
    }
    r.key(Key::Tab);
    let shown = r.a.view.e3.hover;
    r.mouse(at, true);
    r.mouse(at, false);
    r.settle();
    assert_ne!(sel(&r), first, "{shown:?}");
    assert_eq!(sel(&r), shown.and_then(|t| t.sel()).into_iter().collect::<Vec<_>>(), "the click takes what Tab showed");
}

#[test]
fn the_ring_turns_by_the_angle_pulled_and_by_the_angle_typed() {
    for typed in [None, Some("30")] {
        let mut r = Rig::new(&[((0.0, 2.0), (4.0, 2.0))]);
        r.a.view.e3.gizmo = true;
        let w = r.walls()[0];
        r.pick(Target::new(Cat::Wall, w));
        let (before, steps) = r.steps();
        let e = &r.a.view.e3;
        let o = e.gizmo_origin(e.bodies.as_ref().unwrap()).expect("a gizmo");
        let radius = gizmo::RING_PX * gizmo::Shape::new(&Cam::new(&r.a.view.camera, e.rect.unwrap()), o).s;
        let on = |deg: f32| {
            let a = deg.to_radians();
            [f64::from(o.x + radius * a.cos()), f64::from(o.y + radius * a.sin()), f64::from(o.z)]
        };
        let (from, to) = (r.screen(on(200.0)), r.screen(on(245.0)));
        let want: f64 = match typed {
            None => {
                r.drag(from, to);
                45.0
            }
            Some(s) => {
                r.frame(vec![Event::PointerMoved(from)]);
                r.mouse(from, true);
                r.frame(vec![Event::PointerMoved(from + (to - from) * 0.5)]);
                r.frame(vec![Event::PointerMoved(to)]);
                r.typed(s);
                r.key(Key::Enter);
                r.mouse(to, false);
                r.settle();
                30.0
            }
        };
        let s = &r.a.ed.walls[0];
        let got = (s.b.y - s.a.y).atan2(s.b.x - s.a.x).to_degrees();
        assert!(near(got, want, 0.05), "{typed:?}: {got} for {want}, {}", r.status());
        assert!(near((s.a.x + s.b.x) / 2.0, 2.0, 1e-3) && near((s.a.y + s.b.y) / 2.0, 2.0, 1e-3), "about its middle");
        r.proven("turn", &before, steps);
    }
}

#[test]
fn mirror_and_array_take_their_second_point_on_the_upper_storey() {
    for (tool, text) in [("mod.mirror", ""), ("mod.array", "3")] {
        let mut r = Rig::new(&[]);
        let z = r.upstairs();
        let c = r.column((1.0, 1.0));
        r.flat_look();
        r.pick(Target::new(Cat::Column, c));
        assert!(r.a.run(tool), "{tool}");
        r.settle();
        let (before, steps) = r.steps();
        r.lone_click([2.0, 0.0, z]);
        if text.is_empty() {
            // at (2, 3) the cursor is on an edge of the column, which a click takes
            r.lone_click([2.0, -3.0, z]);
        } else {
            // the number is the count, the click the step
            r.typed(text);
            r.key(Key::Enter);
            r.lone_click([4.0, 0.0, z]);
        }
        let at: Vec<(f64, f64)> = {
            let m = &r.a.ed.model;
            let mut st = m.sql().prepare("SELECT id FROM col ORDER BY id").unwrap();
            let ids: Vec<i64> = st.query_map([], |q| q.get(0)).unwrap().flatten().collect();
            ids.into_iter().map(|i| m.column(i).unwrap().at).collect()
        };
        let want: &[(f64, f64)] = if text.is_empty() { &[(1.0, 1.0), (3.0, 1.0)] } else { &[(1.0, 1.0), (3.0, 1.0), (5.0, 1.0)] };
        let ok = at.len() == want.len() && at.iter().zip(want).all(|(a, b)| near(a.0, b.0, 0.03) && near(a.1, b.1, 0.03));
        assert!(ok, "{tool}: {at:?} for {want:?}, {}", r.status());
        r.proven(tool, &before, steps);
    }
}

/// A copy to other storeys keeps sizes, openings and the height above its own floor.
#[test]
fn a_wall_with_a_window_is_copied_to_two_storeys() {
    let mut r = Rig::new(&[((0.0, 0.0), (6.0, 0.0))]);
    let wall = r.walls()[0];
    let spec = OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() };
    r.a.ed.model.add_opening(wall, &spec).unwrap();
    let own = r.a.ed.level;
    let z = r.a.ed.elevation;
    let levels: Vec<i64> = [30.0, 33.0].iter().map(|h| r.a.ed.add_level(&format!("+{h}"), z + h).expect("a level")).collect();
    r.a.ed.set_level(own);
    r.a.ed.reload().unwrap();
    r.settle();
    let (before, steps) = r.steps();
    let clip = Arc::new(r.a.ed.model.clip_copy(&[("wall", wall)]).unwrap());
    let made = crate::clip_tools::commit_n(&mut r.a.ed, clip, None, levels.clone());
    assert!(made.is_some(), "{}", r.status());
    assert_eq!((r.count("wall"), r.count("opening")), (3, 3));
    for l in levels {
        r.a.ed.set_level(l);
        r.settle();
        assert_eq!((r.a.ed.walls.len(), r.a.ed.openings.len()), (1, 1));
        let (w, o) = (&r.a.ed.walls[0], r.a.ed.openings[0]);
        assert!(near(w.height, 3.0, 1e-9) && near(o.sill, 0.9, 1e-9) && near(o.along, 2.0, 1e-9), "{} {o:?}", w.height);
        let b = body_box(&r, Target::new(Cat::Wall, w.id));
        assert!(b.min.z.abs() < 1e-3 && (b.max.z - 3.0).abs() < 1e-3, "{b:?}");
    }
    r.proven("copy to levels", &before, steps);
}

impl Rig {
    /// A wall in the ground storey and a longer look over it: a wall in the storey above, nearer to
    /// the eye, whose rays end in the one below. The ground storey stays active. Gives both walls,
    /// the height of the upper storey and the y of the upper wall's face.
    fn facade(&mut self) -> (i64, i64, f64, f64) {
        self.flat_look();
        let front = f64::from(self.a.view.camera.eye().y) < 2.0;
        let (near_y, far_y, out) = if front { (0.0, 4.0, -1.0) } else { (4.0, 0.0, 1.0) };
        let ground = self.a.ed.level;
        self.a.ed.commit_walls(vec![(v2(-14.0, far_y), v2(18.0, far_y))]);
        let inner = self.walls()[0];
        let z = self.upstairs();
        self.a.ed.commit_walls(vec![(v2(-2.0, near_y), v2(6.0, near_y))]);
        let outer = self.walls()[0];
        let face = near_y + out * self.half();
        self.a.ed.set_level(ground);
        self.a.ed.selection.clear();
        self.settle();
        self.flat_look();
        (inner, outer, z, face)
    }

    fn openings_by_wall(&self) -> Vec<i64> {
        let m = &self.a.ed.model;
        let mut st = m.sql().prepare("SELECT wall FROM opening ORDER BY id").unwrap();
        let ids = st.query_map([], |q| q.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    }
}

/// The wall that is seen takes the door, not the one of the active storey behind it.
#[test]
fn an_opening_goes_into_the_wall_in_sight_of_another_storey() {
    use crate::interact::Prim;
    for tool in ["arch.door", "arch.window"] {
        let mut r = Rig::new(&[]);
        let (inner, outer, z, face) = r.facade();
        let ground = r.a.ed.level;
        let up = r.a.ed.levels().into_iter().find(|l| near(l.2, z, 1e-6)).map(|l| l.1).unwrap();
        assert!(r.a.run(tool));
        r.settle();
        let at = r.screen([2.0, face, z + 1.5]);
        r.frame(vec![Event::PointerMoved(at)]);
        r.settle();
        assert!(r.status().contains(&up), "{tool}: the storey is named: {}", r.status());
        let sill = r.a.ed.otool.ty.sill;
        let shown = r.a.ed.preview_prims().0.into_iter().find_map(|p| match p {
            Prim::Band { axis, height, .. } => Some((axis[0].z, height)),
            _ => None,
        });
        let (base, height) = shown.unwrap_or_else(|| panic!("{tool}: no preview"));
        assert!(near(base, z + sill, 1e-6) && near(height, r.a.ed.otool.ty.height, 1e-9), "{tool}: {base} {height}");
        let draft = r.a.ed.preview_prims().0;
        let leaf = draft.iter().any(|p| matches!(p, Prim::Polyline { pts, .. } if near(pts[0].z, z + sill, 1e-6)));
        assert!(leaf, "{tool}: the swing or glass is drawn with the hole");
        let low = draft.iter().any(|p| matches!(p, Prim::TempDim { value, .. } if near(*value, sill, 1e-9)));
        assert_eq!(low, sill > 0.0, "{tool}: the sill height above the floor");
        let (before, steps) = r.steps();
        r.lone_click([2.0, face, z + 1.5]);
        assert_eq!(r.openings_by_wall(), vec![outer], "{tool}: {}", r.status());
        assert_eq!(r.a.ed.level, ground, "{tool}: the active storey stays");
        assert!(r.status().contains(&up), "{tool}: {}", r.status());
        // the plan goes on with the walls of its own storey
        let middle = r.a.ed.walls.iter().find(|w| w.id == inner).map(|w| (w.a + w.b) * 0.5).unwrap();
        r.a.ed.handle(crate::wall_tool::Event::Move(middle));
        assert_eq!(r.a.ed.otool.preview.as_ref().map(|p| p.wall.id), Some(inner), "{tool}: in the plan");
        r.proven(tool, &before, steps);
    }
}

/// Over a door the tool shows why it cannot place another one, on whatever storey.
#[test]
fn a_door_in_sight_refuses_a_second_opening() {
    let mut r = Rig::new(&[]);
    let (_, outer, z, face) = r.facade();
    let ground = r.a.ed.level;
    let spec = OpeningSpec { along: 3.5, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = r.a.ed.model.add_opening(outer, &spec).unwrap();
    let up = r.a.ed.levels().into_iter().find(|l| near(l.2, z, 1e-6)).map(|l| l.0).unwrap();
    for level in [up, ground] {
        r.a.ed.set_level(level);
        r.a.ed.reload().unwrap();
        r.settle();
        r.flat_look();
        assert!(r.a.run("arch.window"));
        r.settle();
        // the wall runs from x = -2, so the leaf is about x = 2
        let p = [2.0, face, z + 1.0];
        let at = r.screen(p);
        r.frame(vec![Event::PointerMoved(at)]);
        r.settle();
        let why = r.a.ed.otool.preview.as_ref().and_then(|p| p.error.clone());
        assert_eq!(why, Some(crate::opening_tool::PlaceError::Overlap { other: door }), "active level {level}");
        r.lone_click(p);
        assert_eq!(r.openings_by_wall(), vec![outer], "{}", r.status());
        assert_ne!(r.status(), crate::tr("sketch_edit.pe_nowall", &[]));
    }
}

/// Before its body is built a wall is met by its own box, and only where the view is not cut away.
#[test]
fn a_wall_just_drawn_is_met_inside_the_section_box_only() {
    use crate::interact::ViewAdapter;
    let mut r = Rig::new(&[((0.0, 2.0), (4.0, 2.0))]);
    r.flat_look();
    let out = if f64::from(r.a.view.camera.eye().y) < 2.0 { -1.0 } else { 1.0 };
    let at = r.screen([2.0, 2.0 + out * r.half(), 1.5]);
    let rect = r.a.view.e3.rect.unwrap();
    let (empty, none) = (Scene::default(), Bodies::default());
    let met = |r: &Rig| {
        let view = &r.a.view;
        let ad = adapter(&view.camera, rect, r.a.ed.elevation, &WorkPlane::level(r.a.ed.level, 0.0));
        let ray = Cam::new(&view.camera, rect).ray(at);
        view.e3.wall_in_sight(view, &r.a.ed, &none, &empty, &ray, &ad.pointer([at.x, at.y]), r.a.ed.scene_origin()).map(|s| s.1.wall.id)
    };
    let wall = r.walls()[0];
    assert_eq!(met(&r), Some(wall));
    let cut = |x0: f32, x1: f32| Some(ddc_render::Aabb { min: Vec3::new(x0, -9.0, -9.0), max: Vec3::new(x1, 9.0, 9.0) });
    r.a.view.section_box = cut(0.0, 3.0);
    assert_eq!(met(&r), Some(wall), "inside the box");
    r.a.view.section_box = cut(3.0, 9.0);
    assert_eq!(met(&r), None, "cut away");
}

#[test]
fn a_hidden_wall_takes_no_opening_in_3d() {
    let mut r = Rig::new(&[((0.0, 2.0), (4.0, 2.0))]);
    let w = r.walls()[0];
    r.flat_look();
    let out = if f64::from(r.a.view.camera.eye().y) < 2.0 { -1.0 } else { 1.0 };
    let p = [2.0, 2.0 + out * r.half(), 1.5];
    r.a.view.nav.set_view_hidden([Sel::Wall(w)].into());
    assert!(r.a.run("arch.door"));
    r.settle();
    r.lone_click(p);
    assert_eq!(r.count("opening"), 0, "{}", r.status());
    r.a.view.nav.set_view_hidden(Default::default());
    r.settle();
    r.lone_click(p);
    assert_eq!(r.count("opening"), 1, "seen again: {}", r.status());
}

#[test]
fn a_column_in_front_of_a_wall_takes_no_door_for_it() {
    let mut r = Rig::new(&[((-8.0, 2.0), (12.0, 2.0))]);
    r.flat_look();
    let eye = r.a.view.camera.eye();
    let out = if f64::from(eye.y) < 2.0 { -1.0 } else { 1.0 };
    let p = [2.0, 2.0 + out * r.half(), 1.5];
    // on the line of sight, one metre before the wall
    let (dx, dy) = (f64::from(eye.x) - p[0], f64::from(eye.y) - p[1]);
    let d = dx.hypot(dy);
    r.column((p[0] + dx / d, p[1] + dy / d));
    assert!(r.a.run("arch.door"));
    r.settle();
    r.lone_click(p);
    assert_eq!(r.count("opening"), 0, "behind the column: {}", r.status());
    r.lone_click([-2.0, p[1], 1.5]);
    assert_eq!(r.count("opening"), 1, "beside it: {}", r.status());
}

#[test]
fn a_component_hangs_on_the_wall_in_sight_of_another_storey() {
    let mut r = Rig::new(&[]);
    let (_, outer, z, face) = r.facade();
    let up = r.a.ed.levels().into_iter().find(|l| near(l.2, z, 1e-6)).map(|l| l.0).unwrap();
    let pick = crate::tools::component::Pick { family: "Socket Outlet".into(), ty: "Single".into(), def: None };
    crate::tools::component::arm_with(&mut r.a.ed, &pick, ddc_ui::i18n::Lang::En);
    crate::interact::Interaction::refresh(&mut r.a.ed);
    r.settle();
    let (before, steps) = r.steps();
    r.lone_click([2.0, face, z + 1.2]);
    let sql = "SELECT host_wall, level, x, z FROM comp";
    let row = r.a.ed.model.sql().query_row(sql, [], |q| Ok((q.get::<_, Option<i64>>(0)?, q.get::<_, i64>(1)?, q.get::<_, f64>(2)?, q.get::<_, f64>(3)?)));
    let (host, level, _, h) = row.unwrap_or_else(|e| panic!("{e} {}", r.status()));
    assert_eq!((host, level), (Some(outer), up), "{}", r.status());
    assert!(near(h, 1.2, 0.05), "above the base of its wall: {h}");
    r.proven("socket", &before, steps);
}
