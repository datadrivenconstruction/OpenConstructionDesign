// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The guides after the lessons, on the whole app without an AI model: the house guide is walked
//! with the editor's own tools only; the delivery guide counts files that were really written.
use super::tour_state;
use super::tutorial::{self, Check, Snap, Tour, Wrote, GUIDES, HOUSE};
use crate::ai::ui::modes::{self, AiMode};
use crate::ai::ui::tests_modes::{tab_in, Shell, State};
use crate::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_ui::{Catalog, Lang};

fn point(sh: &mut Shell, x: f64, y: f64) {
    sh.app.ed.handle(Event::Move(v2(x, y)));
    sh.app.ed.handle(Event::Click(v2(x, y)));
}

fn ring(sh: &mut Shell) {
    for (x, y) in [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)] {
        point(sh, x, y);
    }
    sh.app.ed.handle(Event::Key(Key::Enter));
}

/// The card moved on to step `n` (from 1) after the last action.
fn at(sh: &mut Shell, n: usize) {
    sh.settle();
    let (open, lesson, step, _) = tour_state();
    assert!(open && lesson == HOUSE, "the house guide is on screen");
    assert_eq!(step + 1, n, "status {:?}", sh.app.ed.status);
}

#[test]
fn without_a_model_the_card_leads_to_a_house_drawn_by_hand() {
    let mut sh = tab_in(Lang::En, AiMode::Build, State::Setup);
    let p = sh.settle();
    let label = Catalog::new(Lang::En).t("ai_modes.setup.house");
    let button = p.controls.iter().find(|c| c.label == label).expect("the button of the card");
    sh.click(button.rect.center());
    assert_eq!(modes::current(), None, "the guide is worked on the plan");
    assert!(!sh.app.view3d);
    at(&mut sh, 1);

    assert!(sh.app.run("arch.wall_room"));
    at(&mut sh, 2);
    sh.app.ed.handle(Event::Move(v2(0.0, 0.0)));
    sh.app.ed.handle(Event::Press(v2(0.0, 0.0)));
    sh.app.ed.handle(Event::Move(v2(10.0, 8.0)));
    sh.app.ed.handle(Event::Release(v2(10.0, 8.0)));
    at(&mut sh, 3);
    assert!(sh.app.run("arch.floor"));
    at(&mut sh, 4);
    ring(&mut sh);
    at(&mut sh, 5);
    assert!(sh.app.run("arch.door"));
    at(&mut sh, 6);
    point(&mut sh, 5.0, 0.0);
    at(&mut sh, 7);
    assert!(sh.app.run("arch.window"));
    at(&mut sh, 8);
    point(&mut sh, 2.5, 8.0);
    at(&mut sh, 8);
    point(&mut sh, 7.5, 8.0);
    at(&mut sh, 9);
    assert!(sh.app.run("arch.roof"));
    ring(&mut sh);
    at(&mut sh, 10);
    assert!(sh.app.run("view.3d"));
    sh.settle();
    assert!(tour_state().3, "the guide is finished");

    let n = Snap::counts(&sh.app.ed.model, sh.app.ed.level);
    use tutorial::Field::{Doors, Roofs, Slabs, Walls, Windows};
    for (f, want) in [(Walls, 4), (Slabs, 1), (Doors, 1), (Windows, 2), (Roofs, 1)] {
        assert_eq!(n[f as usize], want, "{f:?}");
    }
}

/// The house guide, closed at "Point at a wall" and opened again.
#[test]
fn the_house_guide_starts_again_in_an_empty_project() {
    use tutorial::Field::{Slabs, Walls};
    let at = |walls: i64, active: Option<&str>| {
        let mut t = Tour::default();
        t.open();
        t.go(HOUSE, 5);
        t.open_house();
        let mut now = Snap { active: active.map(String::from), ..Default::default() };
        now.set(Walls, walls);
        now.set(Slabs, walls.min(1));
        t.resume(&now);
        t.tick(&now);
        assert_eq!(t.lesson, HOUSE);
        // later frames leave the step alone
        now.set(Walls, 0);
        t.resume(&now);
        t.step + 1
    };
    assert_eq!(at(0, None), 1, "no walls: from the start");
    assert_eq!(at(0, Some("arch.door")), 1);
    assert_eq!(at(4, Some("arch.door")), 6, "the same house: where it was left");
    assert_eq!(at(4, None), 5, "the door tool is off: it is asked for first");
}

#[test]
fn the_browser_asks_for_the_pdf_and_save_steps() {
    // the page downloads the PDF and the project, so the frames leave both steps as on the desktop
    crate::web_files::play(true);
    let mut sh = tab_in(Lang::En, AiMode::Build, State::Setup);
    for step in [2, 4] {
        super::with(|s| {
            s.tour.open = true;
            s.tour.go(HOUSE + 1, step);
        });
        sh.settle();
        let (_, lesson, now, finished) = tour_state();
        assert_eq!((lesson, now, finished), (HOUSE + 1, step, false), "step {step} waits in the page");
    }
    crate::web_files::play(false);
}

/// Whoever draws in feet is not told metres.
#[test]
fn the_rectangle_step_names_no_unit() {
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
        let text = Catalog::new(lang).t_in(lang, "tut.house.2");
        assert!(!text.chars().any(char::is_numeric), "{lang:?}: {text}");
    }
}

#[test]
fn the_delivery_guide_counts_written_files() {
    let mut t = Tour::default();
    t.go(HOUSE + 1, 2);
    let mut now = Snap { files: [3, 5, 7], ..Default::default() };
    assert!(!t.tick(&now), "a file written before the step does not count");
    for w in [Wrote::Sheets, Wrote::Ifc, Wrote::Project] {
        let k = t.step;
        now.files[w as usize] += 1;
        assert!(t.tick(&now), "{w:?}");
        assert_eq!(t.step, k + 1);
        t.tick(&now);
    }
    assert!(t.finished());
    let before = tutorial::file_counts();
    tutorial::note_wrote(Wrote::Ifc);
    assert!(tutorial::file_counts()[1] > before[1]);
}

#[test]
fn guide_progress_survives_a_restart() {
    let mut t = Tour::default();
    t.go(HOUSE, 4);
    t.done = 0b1_0000_0011;
    let s = tutorial::encode(&t);
    assert_eq!(tutorial::decode_all(&s), Some((HOUSE, 4, 0b1_0000_0011)));
    // an older version reads the lessons of the same file
    assert_eq!(tutorial::decode(&s), Some((0, 0, 0b11)));
    assert_eq!(tutorial::decode_all("3 2 5"), Some((3, 2, 5)));
    let all = (1u16 << (HOUSE + GUIDES.len())) - 1;
    let last = GUIDES[1].steps.len();
    assert_eq!(tutorial::decode_all("0 0 0 99 99 65535"), Some((HOUSE + 1, last, all)));
}

/// Every step has its own text, and a step that starts a tool names the tool as its button does.
#[test]
fn guide_texts_name_the_tools_as_the_ribbon_does() {
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
        let c = Catalog::new(lang);
        for g in &GUIDES {
            let title = format!("tut.{}.title", g.id);
            assert_ne!(c.t_in(lang, &title), title);
            for (i, s) in g.steps.iter().enumerate() {
                let k = format!("tut.{}.{}", g.id, i + 1);
                let text = c.t_in(lang, &k);
                assert_ne!(text, k, "{lang:?}");
                if let Check::Active(id) = s.check {
                    let name = c.t(&format!("cmd.{id}"));
                    assert!(text.contains(&name), "{lang:?} {k}: {text:?} without {name:?}");
                }
            }
        }
    }
}
