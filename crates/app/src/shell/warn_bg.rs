// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Warnings and level totals of a model too slow for the frame (large, or with a roof), on a
//! worker over a copy of the model. One worker at a time: an edit stops the running one, and the next starts when it has ended.
use ddc_model::{ElementWarning, LevelTotals, Model};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

pub type Key = (u64, u64);

/// Edits closer together than this share one check.
const CALM: Duration = Duration::from_millis(250);
/// How soon the frame loop looks at a waiting or running check again.
const LOOK: Duration = Duration::from_millis(100);
/// Model size from which the check runs on a worker, bytes.
const LARGE: i64 = 4 << 20;

/// Under a roof every wall is measured against it: too slow for the frame in a small model too.
pub fn has_roof(m: &Model) -> bool {
    m.sql().query_row("SELECT EXISTS(SELECT 1 FROM roof)", [], |r| r.get(0)).unwrap_or(false)
}

/// What one check finds.
#[derive(Debug, PartialEq)]
pub struct Found {
    pub warnings: Vec<ElementWarning>,
    pub totals: Vec<LevelTotals>,
}

/// The one computation behind both ways: in place and on the worker. `None`: stopped.
pub fn compute(m: &Model) -> Option<Found> {
    compute_with(m, true)
}

/// [`compute`], or without the roof pass where it would hold a page that has no worker.
pub fn compute_with(m: &Model, roofs: bool) -> Option<Found> {
    let cut = if roofs { Model::cut_warnings } else { Model::cut_warnings_but_roofs };
    let mut warnings = m.wall_warnings().unwrap_or_default();
    let parts: [fn(&Model) -> Result<Vec<ElementWarning>, ddc_model::Error>; 4] = [
        cut,
        Model::ramp_warnings,
        Model::zone_warnings,
        Model::bool_warnings,
    ];
    for part in parts {
        if m.stopped() {
            return None;
        }
        warnings.extend(part(m).unwrap_or_default());
    }
    if m.stopped() {
        return None;
    }
    let totals = m.level_totals().unwrap_or_default();
    (!m.stopped()).then_some(Found { warnings, totals })
}

struct Flight {
    key: Key,
    stop: Arc<AtomicBool>,
    rx: Receiver<Option<Found>>,
}

pub struct Bg {
    /// `LARGE`; tests set it lower.
    pub large: i64,
    flight: Option<Flight>,
    /// Newest key seen and since when; its check has not been handed out yet.
    want: Option<(Key, Instant)>,
    /// Checks started and thrown away.
    pub started: usize,
    pub dropped: usize,
}

impl Default for Bg {
    fn default() -> Self {
        Self { large: LARGE, flight: None, want: None, started: 0, dropped: 0 }
    }
}

impl Drop for Bg {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Bg {
    /// A model whose check would hold the screen.
    pub fn is_large(&self, m: &Model) -> bool {
        let n = |sql: &str| m.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        n("PRAGMA page_count") * n("PRAGMA page_size") > self.large
    }

    /// Nothing is wanted any more; a running check is told to stop.
    pub fn cancel(&mut self) {
        self.want = None;
        if let Some(f) = self.flight.take() {
            f.stop.store(true, Ordering::Relaxed);
        }
    }

    /// When the frame loop should call again, if a check waits or runs.
    pub fn wake(&self) -> Option<Duration> {
        (self.want.is_some() || self.flight.is_some()).then_some(LOOK)
    }

    /// One step towards the check of `key`: its result once it is there. A result of any other
    /// key is dropped. `calm` waits for a pause between edits. `Err`: no worker could be had.
    pub fn step(&mut self, m: &Model, key: Key, calm: bool) -> Result<Option<Found>, ()> {
        let since = match self.want {
            Some((k, t)) if k == key => t,
            _ => Instant::now(),
        };
        self.want = Some((key, since));
        if let Some(f) = &self.flight {
            if f.key != key {
                f.stop.store(true, Ordering::Relaxed);
            }
            let got = match f.rx.try_recv() {
                Err(TryRecvError::Empty) => return Ok(None),
                Ok(v) => Ok(v),
                Err(TryRecvError::Disconnected) => Err(()),
            };
            let f = self.flight.take().expect("flight");
            if f.key == key && !f.stop.load(Ordering::Relaxed) {
                self.want = None;
                return match got {
                    Ok(Some(v)) => Ok(Some(v)),
                    _ => Err(()),
                };
            }
            self.dropped += 1;
        }
        if !calm || since.elapsed() >= CALM {
            self.start(m, key)?;
        }
        Ok(None)
    }

    fn start(&mut self, m: &Model, key: Key) -> Result<(), ()> {
        let copy = m.worker_copy().map_err(|_| ())?;
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, (tx, rx)) = (stop.clone(), channel());
        // the screen thread's deep stack is not a worker's default
        crate::jobs::spawn_guarded_sized(
            "ddc-warnings",
            Some(64 << 20),
            move || {
                if flag.load(Ordering::Relaxed) {
                    let _ = tx.send(None);
                    return;
                }
                let Ok(mut m) = copy.open() else { return };
                m.set_stop(Some(Arc::new(move || flag.load(Ordering::Relaxed))));
                let _ = tx.send(compute(&m));
            },
            |_| {},
        )
        .map_err(|_| ())?;
        self.started += 1;
        self.flight = Some(Flight { key, stop, rx });
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::editor::Sel;
    use crate::shell::EditorApp;

    /// A room of four walls, a room of its own and an empty zone; every check runs on a worker.
    fn app() -> (EditorApp, Vec<i64>) {
        let (ed, walls, _) = crate::room_watch::tests::square_room();
        ed.model.sql().execute("INSERT INTO zone(name) VALUES('Empty')", []).unwrap();
        let mut a = EditorApp::new(ed, None, "t".into());
        a.ed.reload().unwrap();
        a.ed.bg = true;
        a.warn_bg.large = 0;
        (a, walls)
    }

    /// Frames until the newest check is shown.
    fn settle(a: &mut EditorApp) {
        let t = Instant::now();
        loop {
            a.refresh_warnings();
            if !a.warnings_stale() {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(60), "the check never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the window shows is what a check in place finds now.
    fn same_as_in_place(a: &EditorApp) {
        let want = compute(&a.ed.model).unwrap();
        let mut ws = want.warnings;
        ws.extend(a.ed.room_watch.warnings());
        assert_eq!(a.warnings, (a.ed.cache_key(), ws));
        assert_eq!(a.level_totals, want.totals);
    }

    #[test]
    fn a_large_model_is_checked_off_the_frame_with_the_same_result() {
        let (mut a, walls) = app();
        a.refresh_warnings();
        assert_ne!(a.warnings.0, a.ed.cache_key(), "the frame does not wait for the check");
        assert!(a.warnings_stale());
        settle(&mut a);
        same_as_in_place(&a);
        assert!(a.warnings.1.iter().any(|w| w.table == "zone"), "{:?}", a.warnings.1);
        let first = a.level_totals.clone();

        a.ed.selection = vec![Sel::Wall(walls[0])];
        a.ed.delete_selection();
        settle(&mut a);
        same_as_in_place(&a);
        assert_ne!(a.level_totals, first);

        // undo right after an edit: the check of the edited state is never shown
        a.ed.undo();
        settle(&mut a);
        same_as_in_place(&a);
        assert_eq!(a.level_totals, first);
        a.ed.redo();
        a.refresh_warnings();
        a.ed.undo();
        settle(&mut a);
        same_as_in_place(&a);
        assert_eq!(a.level_totals, first);
    }

    #[test]
    fn edits_in_a_row_share_one_check_and_an_old_one_is_dropped() {
        let (mut a, _) = app();
        settle(&mut a);
        let n = a.warn_bg.started;
        for i in 0..8 {
            a.ed.model.add_level(&format!("L{i}"), 10.0 + f64::from(i)).unwrap();
            a.refresh_warnings();
        }
        settle(&mut a);
        assert_eq!(a.warn_bg.started, n + 1);
        same_as_in_place(&a);

        // an edit while the check runs
        a.ed.model.add_level("X", 30.0).unwrap();
        while a.warn_bg.started == n + 1 {
            a.refresh_warnings();
            std::thread::sleep(Duration::from_millis(5));
        }
        a.ed.model.add_level("Y", 33.0).unwrap();
        settle(&mut a);
        assert_eq!(a.warn_bg.dropped, 1);
        assert_eq!(a.warn_bg.started, n + 3);
        same_as_in_place(&a);
    }

    #[test]
    fn another_model_never_shows_the_old_warnings() {
        let (mut a, _) = app();
        settle(&mut a);
        assert!(!a.warnings.1.is_empty() && !a.level_totals.is_empty());
        a.ed.replace_model(Model::open(":memory:").unwrap()).unwrap();
        a.refresh_warnings();
        assert!(a.warnings.1.is_empty() && a.warn_uniq.is_empty() && a.level_totals.is_empty());
        settle(&mut a);
        same_as_in_place(&a);
    }

    #[test]
    fn a_click_on_a_deleted_element_selects_nothing() {
        let (mut a, walls) = app();
        settle(&mut a);
        a.ed.selection = vec![Sel::Wall(walls[0])];
        a.ed.delete_selection();
        a.ed.selection = vec![Sel::Wall(walls[1])];
        a.show_warning("wall", walls[0]);
        a.show_warning("zone", 999);
        assert_eq!(a.ed.selection, vec![Sel::Wall(walls[1])]);
        a.show_warning("wall", walls[2]);
        assert_eq!(a.ed.selection, vec![Sel::Wall(walls[2])]);
        assert!(!crate::shell::faults::alive(&a.ed, "wall", walls[0]));
        assert!(crate::shell::faults::alive(&a.ed, "no such table", 1));
    }

    #[test]
    fn a_click_on_a_deleted_element_says_that_it_is_gone() {
        let (mut a, walls) = app();
        settle(&mut a);
        let said = a.sh.cat.t("warn.gone");
        assert_ne!(said, "warn.gone");
        let fault = crate::shell::faults::Fault {
            tone: crate::shell::faults::Tone::Warning,
            table: "wall",
            id: walls[0],
            level: None,
            level_name: String::new(),
            category: String::new(),
            reason: String::new(),
        };
        a.ed.selection = vec![Sel::Wall(walls[0])];
        a.ed.delete_selection();
        a.ed.status = None;
        a.show_warning("wall", walls[0]);
        assert_eq!(a.ed.status.as_deref(), Some(said.as_str()));
        a.ed.status = None;
        a.focus_fault(&fault);
        assert_eq!(a.ed.status.as_deref(), Some(said.as_str()));
        // an element that is there is shown, and nothing says that it is gone
        a.ed.status = None;
        a.show_warning("wall", walls[1]);
        assert_ne!(a.ed.status.as_deref(), Some(said.as_str()));
        assert_eq!(a.ed.selection, vec![Sel::Wall(walls[1])]);
    }

    /// A roof over a wall that stands through it, in a model far below the size of a large one.
    pub(crate) fn roofed(ed: &mut crate::editor::Editor) -> i64 {
        let t = ed.types[1].id;
        let layer = [ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
        let slab_type = ed.model.add_slab_type("Roof probe", &layer).unwrap();
        let wall = ddc_model::WallSpec {
            a: (2.0, 2.0),
            b: (8.0, 2.0),
            level: ed.level,
            base_offset: 0.0,
            height: 5.0,
            wall_type: t,
            offset0: None,
        };
        let id = ed.model.add_wall(&wall).unwrap();
        let profile = vec![(0.0, 0.0), (11.0, 0.0)];
        let kind = ddc_model::RoofKind::Extrusion { a: (-0.5, -0.5), b: (10.5, -0.5), profile, depth: 7.0 };
        let roof = ddc_model::RoofSpec { level: ed.level, slab_type, offset: 3.0, overhang: 0.5, fascia: 0.0, kind };
        ed.model.add_roof(&roof).unwrap();
        ed.model
            .sql()
            .execute("UPDATE wall SET top_profile=NULL, top_roof=NULL, top_auto=2, top_core=NULL WHERE id=?1", [id])
            .unwrap();
        id
    }

    pub(crate) fn told(a: &EditorApp, wall: i64) -> bool {
        a.warnings.1.iter().any(|w| w.id == wall && w.message.starts_with("stands through roof"))
    }

    #[test]
    fn a_wall_through_a_roof_is_told_from_a_worker_also_in_a_small_model() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let wall = roofed(&mut ed);
        let mut a = EditorApp::new(ed, None, "t".into());
        a.ed.reload().unwrap();
        a.ed.bg = true;
        assert!(!a.warn_bg.is_large(&a.ed.model));
        a.refresh_warnings();
        assert_ne!(a.warnings.0, a.ed.cache_key(), "the frame does not wait for the check");
        settle(&mut a);
        assert!(told(&a, wall), "{:?}", a.warnings.1);
        same_as_in_place(&a);

        a.ed.selection = vec![Sel::Wall(wall)];
        a.ed.delete_selection();
        settle(&mut a);
        assert!(!told(&a, wall), "{:?}", a.warnings.1);

        // back and away again while the check of the wall is on its way: it is never shown
        a.ed.undo();
        a.refresh_warnings();
        a.ed.redo();
        settle(&mut a);
        assert!(!told(&a, wall), "{:?}", a.warnings.1);
        same_as_in_place(&a);
    }

    /// A page in the browser: the list, then frames of `ctx` until past the quiet time.
    fn page(a: &mut EditorApp, ctx: &egui::Context, held: bool) {
        let pos = egui::pos2(1.0, 1.0);
        let button = egui::PointerButton::Primary;
        let press = egui::Event::PointerButton { pos, button, pressed: held, modifiers: Default::default() };
        crate::web_files::play(true);
        for _ in 0..2 {
            ctx.begin_pass(egui::RawInput { events: vec![press.clone()], ..Default::default() });
            a.refresh_warnings();
            crate::shell::roof_pass::step(a, ctx);
            let _ = ctx.end_pass();
            std::thread::sleep(Duration::from_millis(300));
        }
        crate::web_files::play(false);
    }

    fn page_app() -> (EditorApp, i64) {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let wall = roofed(&mut ed);
        ed.model.sql().execute("INSERT INTO zone(name) VALUES('Empty')", []).unwrap();
        let mut a = EditorApp::new(ed, None, "t".into());
        a.ed.reload().unwrap();
        (a, wall)
    }

    #[test]
    fn the_browser_looks_through_the_roofs_once_the_hands_are_still() {
        let (mut a, wall) = page_app();
        let ctx = egui::Context::default();
        page(&mut a, &ctx, true);
        assert!(!told(&a, wall) && a.roof_pass.pending(), "a button is held: {:?}", a.warnings.1);
        assert!(a.warnings.1.iter().any(|w| w.table == "zone") && !a.level_totals.is_empty());
        a.ed.set_mode(crate::wall_tool::Mode::Polyline);
        page(&mut a, &ctx, false);
        assert!(!told(&a, wall), "a wall is being drawn");
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        page(&mut a, &ctx, false);
        assert!(told(&a, wall) && !a.roof_pass.pending(), "{:?}", a.warnings.1);
        assert_eq!(a.warnings.1.len(), a.warn_seen);

        // an edit takes the finding away at once, before any pass
        a.ed.selection = vec![Sel::Wall(wall)];
        a.ed.delete_selection();
        a.refresh_warnings();
        assert!(!told(&a, wall), "{:?}", a.warnings.1);
    }

    #[test]
    fn above_the_limit_the_browser_leaves_the_roofs_to_the_model_check() {
        let (mut a, wall) = page_app();
        a.warn_bg.large = 0;
        page(&mut a, &egui::Context::default(), false);
        assert!(a.roof_pass.off && !a.roof_pass.pending() && !told(&a, wall), "{:?}", a.warnings.1);
        assert!(a.warnings.1.iter().any(|w| w.table == "zone") && !a.level_totals.is_empty());
        let asked = a.ed.model.cut_warnings().unwrap();
        assert!(asked.iter().any(|w| w.id == wall && w.message.starts_with("stands through roof")), "{asked:?}");
    }

    #[test]
    fn closing_stops_the_check() {
        let m = Model::open(":memory:").unwrap();
        let mut bg = Bg::default();
        assert!(bg.step(&m, (1, 1), false).unwrap().is_none());
        let stop = bg.flight.as_ref().unwrap().stop.clone();
        drop(bg);
        assert!(stop.load(Ordering::Relaxed));
    }

    #[test]
    fn a_stopped_check_gives_no_half_result() {
        let mut m = Model::open(":memory:").unwrap();
        assert!(compute(&m).is_some());
        m.set_stop(Some(Arc::new(|| true)));
        assert_eq!(compute(&m), None);
    }

    /// With no worker the check runs in place.
    #[test]
    fn a_crashed_check_falls_back_to_the_frame() {
        let (mut a, _) = app();
        crate::jobs::inject_panic("ddc-warnings");
        settle(&mut a);
        assert_eq!(a.warn_bg.started, 1, "the worker that crashed");
        same_as_in_place(&a);
    }
}
