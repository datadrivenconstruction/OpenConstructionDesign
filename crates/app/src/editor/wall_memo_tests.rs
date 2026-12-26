// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An edit builds the walls it changes and no others, and what the store gives is bit for bit
//! what a build from nothing gives. Counted in walls, never in time.

use super::{Editor, OpFn};
use crate::wall_cuts::WallCuts;
use ddc_geom::wall_edit::{rect_profile, Sweep};
use ddc_geom::wall_lean::Lean;
use ddc_model::{Edit, LayerSpec, Model, OpeningSpec, RoofKind, RoofSpec, SlabSpec, WallSpec};
use std::sync::Arc;

/// Walls per house: south, east, north, west, partition.
const PER: usize = 5;

struct Site {
    ed: Editor,
    walls: Vec<i64>,
    /// The first window of each house's south wall.
    windows: Vec<i64>,
    roofs: Vec<i64>,
}

fn at(k: usize) -> (f64, f64) {
    (8.0 * (k % 10) as f64, 14.0 * (k / 10) as f64)
}

fn window(along: f64) -> OpeningSpec {
    OpeningSpec { along, width: 0.9, sill: 0.9, height: 1.2, kind: "window".into() }
}

fn gable(level: i64, slab_type: i64, k: usize, slope: f64) -> RoofSpec {
    let (x, y) = at(k);
    let ring = vec![(x, y), (x + 6.0, y), (x + 6.0, y + 10.0), (x, y + 10.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![None, Some(slope), None, Some(slope)], mansard: None };
    RoofSpec { level, slab_type, offset: 1.2, overhang: 0.3, fascia: 0.0, kind }
}

/// `houses` houses of joined three-layer walls with windows, a gable roof on each but the last two.
fn site(houses: usize) -> Site {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let layer = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
    let wall_type = ed.model.add_wall_type("W3", &[layer("Plaster", 0.02), layer("Brick", 0.3), layer("Board", 0.02)]).unwrap();
    let slab_type = ed.model.add_slab_type("R", &[layer("Rafters", 0.2)]).unwrap();
    let mut specs = vec![];
    for k in 0..houses {
        let (x, y) = at(k);
        let p = [(x, y), (x + 6.0, y), (x + 6.0, y + 10.0), (x, y + 10.0)];
        for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[3]), (p[3], p[0]), ((x, y + 4.0), (x + 6.0, y + 4.0))] {
            specs.push(WallSpec { a, b, level, base_offset: 0.0, height: 5.0, wall_type, offset0: None });
        }
    }
    let walls = ed.model.add_walls(&specs).unwrap();
    let mut windows = vec![];
    for h in walls.chunks(PER) {
        windows.push(ed.model.add_opening(h[0], &window(1.8)).unwrap());
        ed.model.add_opening(h[0], &window(3.3)).unwrap();
        ed.model.add_opening(h[1], &window(1.5)).unwrap();
        ed.model.add_opening(h[2], &window(2.4)).unwrap();
    }
    let roofs = (0..houses - 2).map(|k| ed.model.add_roof(&gable(level, slab_type, k, 45.0)).unwrap()).collect();
    ed.reload().unwrap();
    assert!(ed.walls.iter().filter(|w| w.top.is_some()).count() >= 2 * (houses - 2), "the walls reach their roofs");
    Site { ed, walls, windows, roofs }
}

fn run(ed: &mut Editor, f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) -> bool {
    ed.run_op(OpFn(Arc::new(f))).is_ok()
}

fn reshape(m: &mut Model, id: i64, f: impl Fn(&mut WallSpec)) -> Result<(), ddc_model::Error> {
    let (mut s, bulge) = crate::query::wall_spec(m, id)?;
    f(&mut s);
    m.apply_edits(&[Edit::Wall { id, spec: s, bulge }])
}

/// Ids of the walls the next scene builds.
fn built(ed: &Editor) -> Vec<i64> {
    ed.wall_cuts.take_built();
    let _ = ed.scene();
    let mut ids: Vec<i64> = ed.wall_cuts.take_built().into_iter().map(|i| ed.walls[i].id).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn an_edit_builds_only_the_walls_it_changes() {
    let Site { mut ed, walls, windows, roofs } = site(20);
    let house = |k: usize| walls[PER * k..PER * (k + 1)].to_vec();
    assert_eq!(built(&ed).len(), walls.len(), "the first scene builds every wall");
    assert_eq!(built(&ed), Vec::<i64>::new(), "nothing changed");
    assert_eq!(ed.wall_cuts.take_read(), Vec::<i64>::new(), "plain walls are read together, not one by one");

    let w = windows[3];
    assert!(run(&mut ed, move |m| m.update_opening(w, &window(1.7))));
    assert_eq!(built(&ed), vec![walls[PER * 3]], "a window moved: its wall");
    ed.undo();
    assert_eq!(built(&ed), Vec::<i64>::new(), "taken back: every body is still known");
    ed.redo();
    assert_eq!(built(&ed), Vec::<i64>::new(), "and done again");

    // a partition moves: itself and the two walls it meets
    let p = walls[PER * 5 + 4];
    assert!(run(&mut ed, move |m| reshape(m, p, |s| (s.a.1, s.b.1) = (s.a.1 + 0.5, s.b.1 + 0.5))));
    let got = built(&ed);
    assert!(got.contains(&p) && got.iter().all(|w| house(5).contains(w)), "a partition moved: {got:?}");
    assert!(got.len() <= 3, "a partition moved: {got:?}");

    // a corner moves: the two walls that meet there, at most those joined to them
    let (a, b) = (walls[PER * 18], walls[PER * 18 + 1]);
    assert!(run(&mut ed, move |m| {
        reshape(m, a, |s| s.b.0 += 0.4)?;
        reshape(m, b, |s| (s.a.0, s.b.0) = (s.a.0 + 0.4, s.b.0 + 0.4))
    }));
    let got = built(&ed);
    assert!(got.contains(&a) && got.contains(&b), "a corner moved: {got:?}");
    assert!(got.iter().all(|w| house(18).contains(w)), "a corner moved: {got:?}");

    // a roof goes and comes back: only its own house
    let r = roofs[7];
    assert!(run(&mut ed, move |m| m.delete_roof(r)));
    let got = built(&ed);
    assert!(got.iter().all(|w| house(7).contains(w)), "a roof deleted: {got:?}");
    ed.undo();
    assert_eq!(built(&ed), Vec::<i64>::new(), "the roof is back");

    // a wall far from all others
    let (level, wall_type) = (ed.level, ed.walls[0].wall_type);
    assert!(run(&mut ed, move |m| {
        let far = WallSpec { a: (0.0, 90.0), b: (5.0, 90.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        m.add_wall(&far).map(|_| ())
    }));
    assert_eq!(built(&ed).len(), 1, "a wall drawn");

    // a sweep and a cut: from now on these walls are asked about, no others
    let (dressed, cut) = (walls[PER * 2], (walls[PER * 19 + 3], walls[PER * 19 + 4]));
    ed.wall_cuts.take_read();
    assert!(run(&mut ed, move |m| {
        m.add_wall_sweep(dressed, &rail())?;
        m.join_geometry(("wall", cut.0), ("wall", cut.1))
    }));
    built(&ed);
    assert_eq!(ed.wall_cuts.take_read(), vec![dressed, cut.0, cut.1]);
}

fn rail() -> Sweep {
    Sweep { profile: rect_profile(0.05, 0.1, 1.0, false), s0: 0.5, s1: 4.0, reveal: false, left: true }
}

type MeshBits = (u32, u32, Vec<[u32; 3]>, Vec<[u32; 3]>);

/// The scene as numbers: element, tag, position bits and triangles of each mesh in order, and
/// what the build had to say.
fn exact(ed: &Editor) -> (Vec<MeshBits>, Vec<String>) {
    let (s, issues) = ed.scene_report();
    let bits = |m: &ddc_render::SceneMesh| m.positions.iter().map(|p| p.map(f32::to_bits)).collect();
    (s.meshes.iter().map(|m| (m.element, m.tag, bits(m), m.triangles.clone())).collect(), issues)
}

/// The scene from the store equals the one built from nothing, and the walls read together have
/// what each has when asked by itself.
fn check(ed: &mut Editor, what: &str) {
    let x = ed.model.wall_extras().unwrap();
    for w in &ed.walls {
        let dressed = !ed.model.wall_sweeps(w.id).unwrap().is_empty() || ed.model.wall_stack_tiers(w.id, w.height).unwrap().is_some();
        assert_eq!(x.dressed.contains(&w.id), dressed, "{what}: sweeps and tiers of wall {}", w.id);
        assert!(x.joined.contains(&w.id) || ed.model.cutter_bodies("wall", w.id).unwrap().is_empty(), "{what}: cutters of wall {}", w.id);
        assert_eq!(x.core_tops.get(&w.id), ed.model.wall_top_core(w.id).unwrap().as_ref(), "{what}: core top of wall {}", w.id);
    }
    let kept = exact(ed);
    let mut anew = WallCuts::default();
    anew.on = false;
    let store = std::mem::replace(&mut ed.wall_cuts, Arc::new(anew));
    let fresh = exact(ed);
    ed.wall_cuts = store;
    assert_eq!(kept.1, fresh.1, "{what}: what the build says");
    assert_eq!(kept.0.len(), fresh.0.len(), "{what}: number of meshes");
    if let Some(i) = (0..kept.0.len()).find(|&i| kept.0[i] != fresh.0[i]) {
        panic!("{what}: mesh {i} of element {} differs", fresh.0[i].0);
    }
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        ((self.0 >> 33) % n as u64) as usize
    }
}

#[test]
fn the_store_gives_what_a_build_from_nothing_gives() {
    let Site { mut ed, walls, windows, roofs } = site(8);
    let ground = ed.level;
    let slab_type: i64 = ed.model.sql().query_row("SELECT id FROM slab_type WHERE name='R'", [], |r| r.get(0)).unwrap();
    // the plain houses: an arc wall, a leaning wall and a wall cut by another
    let (arc, lean, cut) = (walls[PER * 6 + 1], walls[PER * 6 + 3], (walls[PER * 7 + 3], walls[PER * 7 + 4]));
    assert!(run(&mut ed, move |m| m.set_wall_bulge(arc, 0.15)), "an arc wall");
    check(&mut ed, "arc wall");
    assert!(run(&mut ed, move |m| m.set_wall_lean(lean, Lean { angle: 0.1, top_scale: 0.8 })), "a leaning wall");
    check(&mut ed, "leaning wall");
    assert!(run(&mut ed, move |m| m.join_geometry(("wall", cut.0), ("wall", cut.1))), "a wall cut by another");
    check(&mut ed, "joined walls");
    let (dressed, stacked, wall_type) = (walls[PER * 7], walls[PER * 6], ed.walls[0].wall_type);
    let plain = exact(&ed).0.len();
    assert!(run(&mut ed, move |m| m.add_wall_sweep(dressed, &rail()).map(|_| ())), "a sweep");
    check(&mut ed, "sweep");
    assert_eq!(exact(&ed).0.len(), plain + 1, "the sweep is drawn");
    assert!(
        run(&mut ed, move |m| {
            let s = m.add_stack_type("S", &[(wall_type, Some(1.0), 0.05), (wall_type, None, 0.0)])?;
            m.set_wall_stack(stacked, Some(s))
        }),
        "a stacked wall"
    );
    check(&mut ed, "stacked wall");
    assert_ne!(exact(&ed).0.len(), plain + 1, "its tiers are drawn, not its layers");

    // the storey copied onto a new level: the same walls at another height
    let upper = ed.try_add_level("Upper", 6.0).unwrap();
    let from = walls.clone();
    assert!(
        run(&mut ed, move |m| {
            let items: Vec<(&str, i64)> = from.iter().map(|&w| ("wall", w)).collect();
            let clip = m.clip_copy(&items)?;
            m.clip_paste_levels(&clip, &[upper]).map(|_| ())
        }),
        "the storey is copied"
    );
    assert_eq!(ed.walls.len(), walls.len(), "the copy is on the upper level");
    check(&mut ed, "copied storey");
    ed.set_level(ground);
    check(&mut ed, "back on the ground floor");

    // a slab through a plain house cuts its walls
    let (x, y) = at(7);
    let outer = vec![(x - 1.0, y - 1.0), (x + 4.0, y - 1.0), (x + 4.0, y + 11.0), (x - 1.0, y + 11.0)];
    let slab = SlabSpec { level: ground, slab_type, offset: 2.5, outer, holes: vec![] };
    let meshes = exact(&ed).0;
    assert!(run(&mut ed, move |m| m.add_slab(&slab).map(|_| ())));
    check(&mut ed, "slab through walls");
    let after: std::collections::HashSet<_> = exact(&ed).0.into_iter().collect();
    let in_house = |e: u32| (PER * 7..PER * 8).contains(&(e as usize));
    assert!(meshes.iter().any(|m| in_house(m.0) && !after.contains(m)), "the slab cuts walls");
    ed.undo();
    check(&mut ed, "slab undone");
    ed.redo();
    check(&mut ed, "slab redone");

    // a roof deleted, taken back, deleted again
    let r = roofs[1];
    assert!(run(&mut ed, move |m| m.delete_roof(r)));
    check(&mut ed, "roof deleted");
    ed.undo();
    check(&mut ed, "roof deletion undone");
    ed.redo();
    check(&mut ed, "roof deletion redone");
    ed.undo();

    let mut done = [0; 11];
    for seed in [3, 20_261_225] {
        let mut rng = Rng(seed);
        for step in 0..60 {
            let kind = rng.below(done.len());
            let h = rng.below(6);
            let w = walls[PER * rng.below(8) + rng.below(PER)];
            let d = 0.1 * (rng.below(9) as f64 - 4.0);
            let ok = match kind {
                0 => {
                    let win = windows[h];
                    run(&mut ed, move |m| m.update_opening(win, &window(1.8 + d)))
                }
                1 => {
                    let win = windows[h];
                    let o = OpeningSpec { height: 1.4 + d, sill: 1.0 + d, ..window(1.2) };
                    run(&mut ed, move |m| m.update_opening(win, &o))
                }
                2 => run(&mut ed, move |m| reshape(m, w, |s| (s.a.1, s.b.1) = (s.a.1 + d, s.b.1 + d))),
                3 => run(&mut ed, move |m| reshape(m, w, |s| s.height = 5.0 + 2.0 * d)),
                4 => run(&mut ed, move |m| reshape(m, w, |s| s.base_offset = 0.5 * d)),
                5 => {
                    let (id, level) = (roofs[h], ground);
                    run(&mut ed, move |m| m.update_roof(id, &gable(level, slab_type, h, 40.0 + 20.0 * d)))
                }
                6 => ed.try_edit_storey(ground, "Ground", 0.0, 6.0 + d).is_ok(),
                7 => {
                    ed.set_level(if ed.level == ground { upper } else { ground });
                    true
                }
                8 | 9 => {
                    ed.undo();
                    true
                }
                _ => {
                    ed.redo();
                    true
                }
            };
            done[kind] += usize::from(ok);
            check(&mut ed, &format!("seed {seed} step {step} kind {kind} wall {w} house {h} d {d}"));
        }
    }
    assert!(done.iter().all(|&n| n > 0), "every kind of edit went through at least once: {done:?}");
}
