// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a user waits for in a large model: eight office storeys of joined walls, doors, windows,
//! rooms, columns and slabs, about 100 000 elements, driven through the real window frame.
//! Per action one `BIG` line: the longest time the window stands still (the blocking call or a
//! frame), both of them, the time until the
//! window is at rest, and the slowest phases. Run by `perf.yml` with `big=true`.
//! `DDC_BIG_LEVELS` sets the storeys. No GPU: a frame is the application's own share.

use crate::editor::{Editor, OpFn, Sel};
use crate::shell::EditorApp;
use ddc_model::{ColumnSpec, LayerSpec, Model, OpeningSpec, RoomSpec, SectionSpec, SlabSpec, Swing, ViewKind, WallSpec};
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// Room cells of a storey along x and y, and the cell size, m.
pub(crate) const NX: usize = 50;
pub(crate) const NY: usize = 45;
const CX: f64 = 6.0;
const CY: f64 = 5.0;
const STOREY: f64 = 3.5;

/// Adds one storey; returns its walls.
pub(crate) fn storey(m: &mut Model, level: i64, types: (i64, i64, i64), nx: usize, ny: usize) -> Vec<i64> {
    storey_marked(m, level, types, nx, ny, &mut |_| {})
}

/// [`storey`] that says when each kind of element is in.
pub(crate) fn storey_marked(
    m: &mut Model,
    level: i64,
    types: (i64, i64, i64),
    nx: usize,
    ny: usize,
    done: &mut dyn FnMut(&'static str),
) -> Vec<i64> {
    let (wt, st, mt) = types;
    let wall = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 3.2, wall_type: wt, offset0: None };
    let at = |i: usize, j: usize| (i as f64 * CX, j as f64 * CY);
    let (mut walls, mut inner) = (vec![], vec![]);
    for j in 0..=ny {
        for i in 0..nx {
            walls.push(wall(at(i, j), at(i + 1, j)));
            inner.push(j > 0 && j < ny);
        }
    }
    for i in 0..=nx {
        for j in 0..ny {
            walls.push(wall(at(i, j), at(i, j + 1)));
            inner.push(i > 0 && i < nx);
        }
    }
    let ids = m.add_walls(&walls).unwrap();
    done("walls");
    let open = |along, width, sill, height, kind: &str| OpeningSpec { along, width, sill, height, kind: kind.into() };
    let ops: Vec<_> = ids
        .iter()
        .zip(&inner)
        .enumerate()
        .filter(|(k, (_, inner))| !**inner || k % 2 == 0)
        .map(|(_, (w, inner))| {
            let o = if *inner { open(2.0, 0.9, 0.0, 2.1, "door") } else { open(1.5, 1.8, 0.9, 1.5, "window") };
            (*w, o, Swing::default())
        })
        .collect();
    m.add_openings_with(&ops).unwrap();
    done("openings");
    let cols: Vec<_> = (0..=nx)
        .flat_map(|i| (0..=ny).map(move |j| (i, j)))
        .map(|(i, j)| ColumnSpec {
            level,
            top_level: None,
            member_type: mt,
            structural: true,
            at: (i as f64 * CX + 0.8, j as f64 * CY + 0.8),
            base_offset: 0.0,
            top_offset: 3.2,
            rotation: 0.0,
            top_at: None,
        })
        .collect();
    m.add_columns(&cols).unwrap();
    done("columns");
    let (w, h) = at(nx, ny);
    m.add_slab(&SlabSpec { level, slab_type: st, offset: 0.0, outer: vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)], holes: vec![] })
        .unwrap();
    done("slab");
    let rooms: Vec<_> = (0..nx)
        .flat_map(|i| (0..ny).map(move |j| (i, j)))
        .map(|(i, j)| RoomSpec {
            level,
            name: "Office".into(),
            number: format!("{level}.{}", i * ny + j + 1),
            point: ((i as f64 + 0.5) * CX, (j as f64 + 0.5) * CY),
            height: 3.0,
        })
        .collect();
    m.add_rooms(&rooms).unwrap();
    done("rooms");
    ids
}

/// The types every storey uses.
pub(crate) fn types(m: &mut Model) -> (i64, i64, i64) {
    let l = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
    (
        m.add_wall_type("Bench W", &[l("gypsum", 0.0125), l("concrete", 0.15), l("gypsum", 0.0125)]).unwrap(),
        m.add_slab_type("Bench S", &[l("concrete", 0.25)]).unwrap(),
        m.add_catalog_member_type("R 400x400").unwrap(),
    )
}

pub(crate) fn count(m: &Model) -> i64 {
    ["wall", "opening", "col", "slab", "room"]
        .iter()
        .filter_map(|t| m.sql().query_row(&format!("SELECT COUNT(*) FROM \"{t}\""), [], |r| r.get::<_, i64>(0)).ok())
        .sum()
}

pub(crate) fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

pub(crate) struct Bench {
    pub(crate) a: EditorApp,
    pub(crate) ctx: egui::Context,
    pub(crate) t: f64,
}

/// Memory the process holds now, MB.
fn held() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = s.lines().find_map(|l| l.strip_prefix("VmRSS:")).and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
    kb.unwrap_or(0) >> 10
}

impl Bench {
    /// Half a minute in which nothing is done: the memory that stays.
    fn idle(&mut self, name: &str) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(30) {
            self.frame();
            std::thread::sleep(Duration::from_millis(250));
        }
        println!("BIG idle 30 s {name}: {} MB held", held());
    }

    /// One window frame: its time and whether the window asked for another one soon.
    pub(crate) fn frame(&mut self) -> (f64, bool) {
        self.t += 0.016;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(self.t),
            ..Default::default()
        };
        let t = Instant::now();
        let out = self.ctx.run(input, |c| self.a.ui(c, None));
        let soon = out.viewport_output.values().any(|v| v.repaint_delay < Duration::from_millis(400));
        // painting is part of the frame
        let _ = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        (ms(t), soon)
    }

    /// Frames of a turning camera: the middle and the slowest one.
    fn orbit(&mut self, name: &str) {
        let mut v: Vec<f64> = (0..20)
            .map(|_| {
                self.a.view.camera.yaw += 0.03;
                self.frame().0
            })
            .collect();
        v.sort_by(f64::total_cmp);
        println!("BIG {name}: median frame {:.1} ms, slowest {:.1} ms", v[10], v[19]);
    }

    /// Runs `act`, then frames until the window is at rest.
    fn step<R>(&mut self, name: &str, act: impl FnOnce(&mut EditorApp) -> R) -> R {
        ddc_model::perf::take();
        let t = Instant::now();
        let r = act(&mut self.a);
        let call = ms(t);
        let (first, _) = self.frame();
        let (mut worst, mut frames, mut quiet) = (first, 1, 0);
        while quiet < 3 && t.elapsed() < Duration::from_secs(240) {
            let (f, soon) = self.frame();
            worst = worst.max(f);
            frames += 1;
            quiet = if soon || self.a.warnings_stale() { 0 } else { quiet + 1 };
            std::thread::sleep(Duration::from_millis(2));
        }
        let rest = ms(t);
        // at rest every further frame is the price of moving the mouse
        let mut still: Vec<f64> = (0..5).map(|_| self.frame().0).collect();
        still.sort_by(f64::total_cmp);
        let mut ph = ddc_model::perf::take();
        ph.sort_by(|a, b| b.ms.total_cmp(&a.ms));
        let ph: Vec<String> = ph.iter().enumerate().filter(|(i, p)| *i < 9 || p.name == "compose.anchor").map(|(_, p)| format!("{} {:.0}x{}", p.name, p.ms, p.calls)).collect();
        println!(
            "BIG {name}: longest standstill {:.0} ms, call {call:.0} ms, first frame {first:.0} ms, worst frame {worst:.0} ms, at rest {rest:.0} ms in {frames} frames, idle frame {:.1} ms, held {} MB, peak {} MB | {}",
            call.max(worst),
            still[2],
            held(),
            crate::headless_file::peak_memory().unwrap_or(0) >> 20,
            ph.join("; ")
        );
        r
    }
}

fn set_heights(ids: Vec<i64>, h: f64) -> OpFn {
    let row = crate::geom_props::rows().into_iter().find(|r| r.kind == "wall" && r.key == "geom.height").expect("wall height row");
    let set = row.set;
    OpFn(Arc::new(move |m: &mut Model| ids.iter().try_for_each(|id| set(m, *id, h))))
}

#[test]
#[ignore = "heavy, release: perf.yml with big=true"]
fn big_model_actions() {
    let dir = std::env::temp_dir().join(format!("ddc_big_model_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("APPDATA", &dir);
    std::env::set_var("XDG_DATA_HOME", &dir);
    let levels: usize = std::env::var("DDC_BIG_LEVELS").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
    let file = dir.join("big.ddc");

    let t = Instant::now();
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let mut per = vec![];
    for k in 0..levels {
        let lv = m.add_level(&format!("L{k}"), k as f64 * STOREY).unwrap();
        per.push((lv, storey(&mut m, lv, ty, NX, NY)));
        println!("BIG build: storey {k} at {:.0} ms", ms(t));
    }
    let mid = NY as f64 * CY / 2.0 + 0.3;
    let sec = m
        .add_view_def(&SectionSpec { kind: ViewKind::Section, name: "S1".into(), a: (-2.0, mid), b: (NX as f64 * CX + 2.0, mid), depth: 12.0, far_clip: true, steps: vec![] })
        .unwrap();
    let n = count(&m);
    let t = Instant::now();
    m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
    println!("BIG save: {n} elements, {:.0} ms, {} MB", ms(t), std::fs::metadata(&file).unwrap().len() >> 20);
    drop(m);

    crate::update::set_freq(crate::update::Freq::Never);
    ddc_model::perf::enable(true);
    let t = Instant::now();
    let m = Model::open(file.to_str().unwrap()).unwrap();
    let model_ms = ms(t);
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "bench".into());
    a.ed.bg = true;
    a.view3d = false;
    let mut b = Bench { a, ctx: egui::Context::default(), t: 0.0 };
    for _ in 0..5 {
        b.frame();
    }
    println!("BIG open.file: {model_ms:.0} ms");
    b.step("open plan", |a| a.ed.replace_model(m).unwrap());
    b.idle("after opening");
    let (lv, ws) = per[levels / 2].clone();
    b.step("change level", |a| {
        a.ed.level = lv;
        a.ed.reload().unwrap();
    });
    let (w1, w2) = (ws[ws.len() / 4], ws[ws.len() / 4 + 4]);
    b.step("plan: edit one wall", |a| a.ed.run_op(set_heights(vec![w1], 3.0)).unwrap());
    b.step("plan: edit one wall again", |a| a.ed.run_op(set_heights(vec![w2], 3.0)).unwrap());
    b.step("plan: undo one wall", |a| a.ed.undo());
    b.step("plan: select one", |a| a.ed.selection = vec![Sel::Wall(w1)]);
    let many: Vec<Sel> = {
        let ed = &b.a.ed;
        let w = ed.walls.iter().map(|w| Sel::Wall(w.id));
        let o = ed.openings.iter().map(|o| Sel::Opening(o.id));
        w.chain(o).chain(ed.rooms.iter().map(|r| Sel::Room(r.id))).take(10_000).collect()
    };
    println!("BIG selection holds {}, the level has {} walls", many.len(), b.a.ed.walls.len());
    b.step("plan: select 10k", |a| a.ed.selection = many.clone());
    b.step("plan: clear selection", |a| a.ed.selection.clear());
    b.step("3D: first frame", |a| a.view3d = true);
    b.orbit("3D: orbit");
    b.step("3D: edit one wall", |a| a.ed.run_op(set_heights(vec![w1], 2.9)).unwrap());
    b.step("3D: edit one wall again", |a| a.ed.run_op(set_heights(vec![w2], 2.9)).unwrap());
    b.step("3D: undo one wall", |a| a.ed.undo());
    b.step("3D: select one", |a| a.ed.selection = vec![Sel::Wall(w1)]);
    b.step("3D: select 10k", |a| a.ed.selection = many);
    b.orbit("3D: orbit with 10k selected");
    b.step("3D: clear selection", |a| a.ed.selection.clear());
    b.step("3D: change level", |a| {
        a.ed.level = per[0].0;
        a.ed.reload().unwrap();
    });
    b.step("3D: change level back", |a| {
        a.ed.level = lv;
        a.ed.reload().unwrap();
    });
    let all = ws.clone();
    // the properties panel's own paths: walls go as one batch, columns element by element
    b.step("3D: edit a storey of walls", |a| assert!(crate::shell::panels::edit_walls(&mut a.ed, &all, None, Some(3.1))));
    b.step("3D: undo a storey of walls", |a| a.ed.undo());
    let cols: Vec<i64> = {
        let mut st = b.a.ed.model.sql().prepare("SELECT id FROM col WHERE level=?1 ORDER BY id").unwrap();
        let ids = st.query_map([lv], |r| r.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    };
    let top = crate::geom_props::rows().into_iter().find(|r| r.kind == "col" && r.key == "geom.top_offset").expect("column top row");
    // the first hundred: without one shared recompute a whole storey takes many minutes
    let some = cols[..100].to_vec();
    b.step("3D: edit 100 columns", |a| assert_eq!(crate::geom_props::commit_many(&mut a.ed, &top, &some, 3.0), 100));
    b.step("3D: undo 100 columns", |a| a.ed.undo());
    b.step("section: open", |a| a.open_view(sec));
    b.step("section: edit one wall", |a| a.ed.run_op(set_heights(vec![w1], 2.8)).unwrap());
    b.step("section: edit one wall again", |a| a.ed.run_op(set_heights(vec![w2], 2.8)).unwrap());
    b.step("section: first picture again", |a| {
        a.sview = Default::default();
        a.open_view(sec);
    });
    // the same file once more, edited in the first second after opening; then the file as
    // another version would leave it
    b.idle("at the end of the session");
    for (name, other) in [("edit right after opening", false), ("edit right after opening, file of another version", true)] {
        let m = Model::open(file.to_str().unwrap()).unwrap();
        if other {
            m.sql().execute_batch("PRAGMA user_version=0").unwrap();
        }
        let m = if other { Model::from_bytes(&m.to_bytes().unwrap()).unwrap() } else { m };
        b.a.view3d = false;
        b.a.section = None;
        b.a.ed.replace_model(m).unwrap();
        for _ in 0..5 {
            b.frame();
        }
        b.step(name, |a| {
            let w = a.ed.walls[0].id;
            a.ed.run_op(set_heights(vec![w], 3.0)).unwrap();
        });
        b.idle("after it");
    }
    let t = Instant::now();
    b.a.ed.model.save_project_to(&dir.join("again.ddc"), &mut |_, _| Ok(())).unwrap();
    println!("BIG save again: {:.0} ms", ms(t));
    let _ = std::fs::remove_dir_all(&dir);
}
