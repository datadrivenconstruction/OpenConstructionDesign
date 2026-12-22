// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Shared mesh storage against plain storage: the same steps must leave the same triangles in
//! world space, through undo, copies, saving, an older format, a merge, a staged Add and a sweep.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ddc_geom::mesh_ops::Affine;
use ddc_geom::v3;

use super::*;
use crate::ops::Inv;
use crate::{open_project_copy, save_project_file, Target};

type Tri = [[f64; 3]; 3];

const TOL: f64 = 1e-5;
const IDX: [u32; 12] = [0, 2, 1, 0, 1, 3, 1, 2, 3, 2, 0, 3];

/// A closed four-cornered body `h` high whose lowest corner stands at `o`.
pub(crate) fn body(o: [f64; 3], h: f64) -> Vec<[f64; 3]> {
    [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.3, 0.2, h]]
        .iter()
        .map(|p| [p[0] + o[0], p[1] + o[1], p[2] + o[2]])
        .collect()
}

fn plain(world: &[[f64; 3]]) -> (Vec<u8>, Vec<u8>) {
    (
        world.iter().flatten().flat_map(|c| c.to_le_bytes()).collect(),
        IDX.iter().flat_map(|i| i.to_le_bytes()).collect(),
    )
}

/// Adds a mesh as one undo step, its geometry shared or plain.
pub(crate) fn add(m: &mut Model, name: &str, world: &[[f64; 3]], shared: bool) -> i64 {
    m.op("mesh_add", |db| {
        let (p, i) = match shared {
            true => Bodies::default().values(db, None, None, world, &IDX)?,
            false => plain(world),
        };
        db.execute(
            "INSERT INTO mesh(level,category,name,positions,indices) \
             VALUES ((SELECT min(id) FROM level),'Furniture',?1,?2,?3)",
            params![name, p, i],
        )?;
        let id = db.last_insert_rowid();
        claim_reader(db)?;
        Ok((id, id, Inv::default().delete("mesh", "id", id)))
    })
    .unwrap()
}

/// World triangles of mesh `id`.
pub(crate) fn tris(m: &Model, id: i64) -> Vec<Tri> {
    let g = m.imported_mesh(id).unwrap().mesh;
    let at = |i: u32| {
        let p = g.positions[i as usize];
        [p.x, p.y, p.z]
    };
    g.triangles.iter().map(|t| t.map(at)).collect()
}

fn want(world: &[[f64; 3]]) -> Vec<Tri> {
    IDX.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|i| world[i as usize])).collect()
}

pub(crate) fn assert_same(got: &[Tri], want: &[Tri], what: &str) {
    assert!(!want.is_empty(), "{what}: nothing to compare");
    assert_eq!(got.len(), want.len(), "{what}: triangles");
    for (a, b) in got.iter().flatten().flatten().zip(want.iter().flatten().flatten()) {
        assert!((a - b).abs() <= TOL, "{what}: {a} is not {b}");
    }
}

fn shifted(t: &[Tri], d: [f64; 3]) -> Vec<Tri> {
    t.iter().map(|t| t.map(|p| [p[0] + d[0], p[1] + d[1], p[2] + d[2]])).collect()
}

/// (positions, indices) of the row hold a token.
fn stored_shared(m: &Model, id: i64) -> (bool, bool) {
    m.db.query_row("SELECT positions, indices FROM mesh WHERE id=?1", [id], |r| {
        Ok((is_shared(&r.get::<_, Vec<u8>>(0)?), is_shared(&r.get::<_, Vec<u8>>(1)?)))
    })
    .unwrap()
}

fn bodies(m: &Model) -> i64 {
    m.db.query_row("SELECT count(*) FROM mesh_body", [], |r| r.get(0)).unwrap()
}

pub(crate) struct Dir(PathBuf);

impl Dir {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("ddc-mesh-body-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }

    pub(crate) fn file(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }

    fn model(&self, n: &str) -> Model {
        let mut m = Model::open_working(self.file(n).to_str().unwrap()).unwrap();
        m.add_level("L1", 0.0).unwrap();
        m
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Saves the project at `work` and opens the saved file on a new working copy.
fn reopen(m: Model, work: &Path, d: &Dir, tag: &str) -> (Model, PathBuf) {
    drop(m);
    let (saved, next) = (d.file(&format!("{tag}-saved.ddc")), d.file(&format!("{tag}-work.ddc")));
    save_project_file(work, &saved, &mut |_, _| Ok(())).unwrap();
    let o = open_project_copy(&saved, &next, false, &mut |_, _| Ok(())).unwrap();
    (o.model, next)
}

#[test]
fn a_moved_turned_or_mirrored_shared_mesh_keeps_its_triangles() {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L1", 0.0).unwrap();
    let w = body([3.0, 4.0, 0.5], 2.5);
    let a = add(&mut m, "a", &w, true);
    let b = add(&mut m, "b", &body([9.0, 4.0, 0.5], 2.5), true);
    assert_eq!((stored_shared(&m, a), bodies(&m)), ((true, true), 1));
    let (a0, b0) = (tris(&m, a), tris(&m, b));
    assert_same(&a0, &want(&w), "stored");
    m.move_mesh(a, (1.0, -2.0, 0.25)).unwrap();
    assert_same(&tris(&m, a), &shifted(&a0, [1.0, -2.0, 0.25]), "moved");
    assert_eq!(stored_shared(&m, a), (false, false), "the moved mesh has its own full copy");
    m.undo().unwrap();
    assert_same(&tris(&m, a), &a0, "move undone");
    assert_eq!(stored_shared(&m, a), (true, true));
    for angle in [std::f64::consts::FRAC_PI_2, 0.3] {
        m.rotate_elements(&[Target::Mesh(a)], (0.0, 0.0), angle, false).unwrap();
        let (s, c) = angle.sin_cos();
        let turned: Vec<Tri> =
            a0.iter().map(|t| t.map(|p| [c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]])).collect();
        assert_same(&tris(&m, a), &turned, "turned");
        m.undo().unwrap();
        assert_same(&tris(&m, a), &a0, "turn undone");
    }
    m.mirror_elements(&[Target::Mesh(a)], (0.0, 0.0), (0.0, 1.0), false).unwrap();
    let g = m.imported_mesh(a).unwrap().mesh;
    assert_eq!(g.triangles.len(), IDX.len() / 3);
    assert!(g.positions.iter().zip(&w).all(|(p, q)| (p.x + q[0]).abs() <= TOL && (p.y - q[1]).abs() <= TOL));
    assert!(g.volume() > 0.0, "a mirrored body keeps its faces outwards");
    m.undo().unwrap();
    assert_same(&tris(&m, a), &a0, "mirror undone");
    assert_same(&tris(&m, b), &b0, "the other copy never moved");
}

#[test]
fn an_older_release_gets_every_shared_mesh_with_its_own_geometry() {
    let d = Dir::new();
    let mut m = d.model("work.ddc");
    let a = add(&mut m, "a", &body([3.0, 4.0, 0.5], 2.5), true);
    let b = add(&mut m, "b", &body([9.0, 1.0, 0.0], 2.5), true);
    m.move_mesh(b, (0.0, 5.0, 0.0)).unwrap();
    let want = [tris(&m, a), tris(&m, b)];
    let out = d.file("old.ddc");
    let rep = m.save_for_release(&out, "1.7").unwrap();
    assert!(rep.lost().all(|x| x.table != "mesh_body"), "{:?}", rep.lines());
    assert!(rep.undo_steps_cleared > 0, "an undo step names a body the older release cannot read");
    {
        let db = Connection::open(&out).unwrap();
        assert!(!has_bodies(&db, "main").unwrap());
        let sizes: Vec<(i64, i64)> = db
            .prepare("SELECT length(positions), length(indices) FROM mesh ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(sizes, vec![(96, 48); 2], "plain bytes, as the older release reads them");
    }
    let old = Model::open(out.to_str().unwrap()).unwrap();
    assert_same(&tris(&old, a), &want[0], "a");
    assert_same(&tris(&old, b), &want[1], "b");
    assert_eq!(stored_shared(&m, a), (true, true), "the project itself is not changed");
}

#[test]
fn two_edits_and_two_undos_bring_a_shared_mesh_back_also_after_its_id_was_reused() {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L1", 0.0).unwrap();
    let a = add(&mut m, "a", &body([3.0, 4.0, 0.5], 2.5), true);
    let b = add(&mut m, "b", &body([9.0, 4.0, 0.5], 2.5), true);
    let (a0, b0, hash) = (tris(&m, a), tris(&m, b), m.content_hash().unwrap());
    m.move_mesh(b, (1.0, 0.0, 0.0)).unwrap();
    m.transform_meshes(&[b], &Affine::rotate_z(v3(0.0, 0.0, 0.0), 0.4)).unwrap();
    m.undo().unwrap();
    m.undo().unwrap();
    assert_same(&tris(&m, b), &b0, "two undos");
    assert_eq!(m.content_hash().unwrap(), hash);
    m.delete_mesh(b).unwrap();
    let c = add(&mut m, "c", &body([0.0; 3], 7.0), false);
    assert_eq!(c, b, "the highest id is used again");
    m.undo().unwrap();
    m.undo().unwrap();
    assert_same(&tris(&m, b), &b0, "after its id was used by another mesh");
    assert_same(&tris(&m, a), &a0, "the other copy");
    assert_eq!(m.content_hash().unwrap(), hash);
}

#[test]
fn a_comparison_sees_a_changed_shared_mesh_and_not_the_form_of_storage() {
    let d = Dir::new();
    let mut m = d.model("work.ddc");
    let w = body([3.0, 4.0, 0.5], 2.5);
    let a = add(&mut m, "a", &w, true);
    m.snapshot_to(d.file("before.ddc")).unwrap();
    let hash = m.content_hash().unwrap();
    let set = |m: &Model, v: (Vec<u8>, Vec<u8>)| {
        m.db.execute("UPDATE mesh SET positions=?2, indices=?3 WHERE id=?1", params![a, v.0, v.1]).unwrap();
    };
    let copy = crate::prepare_compare(&d.file("before.ddc"), &d.file("cmp")).unwrap();
    // the same shape in another place, still shared
    let v = Bodies::default().values(&m.db, None, None, &body([5.0, 4.0, 0.5], 2.5), &IDX).unwrap();
    set(&m, v);
    assert_eq!((stored_shared(&m, a), bodies(&m)), ((true, true), 1));
    assert_ne!(m.content_hash().unwrap(), hash);
    let rows = m.compare_snapshot(&d.file("before.ddc")).unwrap();
    assert!(rows.iter().any(|t| t.table == "mesh" && t.changed == 1), "{rows:?}");
    let diff = m.compare_version(&copy).unwrap();
    assert_eq!(diff.total, 1, "{diff:?}");
    assert_eq!((diff.elements[0].table.as_str(), diff.elements[0].id), ("mesh", a));
    assert!(diff.elements[0].fields.iter().any(|f| f == "positions"), "{diff:?}");
    // the same bytes stored plain are no change
    set(&m, plain(&w));
    let diff = m.compare_version(&copy).unwrap();
    assert_eq!(diff.total, 0, "{diff:?}");
}

#[test]
fn a_body_goes_only_when_no_mesh_and_no_undo_step_names_it() {
    let d = Dir::new();
    let mut m = d.model("work.ddc");
    let a = add(&mut m, "a", &body([3.0, 4.0, 0.5], 2.5), true);
    let a0 = tris(&m, a);
    let b = add(&mut m, "b", &body([0.0; 3], 1.5), true);
    let b0 = tris(&m, b);
    m.delete_mesh(b).unwrap();
    // an Add taken back: its body is named by nothing
    add(&mut m, "c", &body([0.0; 3], 3.5), true);
    m.undo().unwrap();
    assert_eq!(bodies(&m), 3);
    let (mut m, _) = reopen(m, &d.file("work.ddc"), &d, "r1");
    assert_eq!(bodies(&m), 2, "the body of the undone Add goes, the one of the undo step stays");
    m.undo().unwrap();
    assert_same(&tris(&m, b), &b0, "the delete undone after reopening");
    assert_same(&tris(&m, a), &a0, "untouched");
}

#[test]
fn a_staged_add_brings_the_bodies_and_can_be_undone_and_added_again() {
    let d = Dir::new();
    let mut m = d.model("work.ddc");
    let a = add(&mut m, "a", &body([3.0, 4.0, 0.5], 2.5), true);
    let a0 = tris(&m, a);
    let path = d.file("work.ddc");
    let out = crate::stage_path(path.to_str().unwrap());
    let marks = crate::stage_copy(path.to_str().unwrap(), &out).unwrap();
    let new = {
        let mut c = Model::open_copy(out.to_str().unwrap()).unwrap();
        c.stage_watch(&marks).unwrap();
        let id = add(&mut c, "b", &body([1.0, 2.0, 3.0], 6.0), true);
        c.stage_seal().unwrap();
        id
    };
    let b0 = want(&body([1.0, 2.0, 3.0], 6.0));
    for turn in ["added", "added again"] {
        let since = m.change_head();
        m.stage_add(&out, &marks, since, None).unwrap();
        assert_same(&tris(&m, new), &b0, turn);
        m.undo().unwrap();
        assert_eq!(m.meshes(None).unwrap(), vec![a], "{turn}, then undone");
    }
    assert_same(&tris(&m, a), &a0, "the mesh that was there");
}

/// One step of the random sequence; ids are rows of both models, which number rows alike.
#[derive(Clone, Debug)]
enum Step {
    Add([f64; 3], f64),
    Move(i64, (f64, f64, f64)),
    Turn(i64, f64),
    Stretch(i64, f64),
    Copy(i64, (f64, f64)),
    Delete(i64),
}

fn run(m: &mut Model, s: &Step, shared: bool) {
    match *s {
        Step::Add(o, h) => {
            add(m, "x", &body(o, h), shared);
        }
        Step::Move(id, v) => m.move_mesh(id, v).unwrap(),
        Step::Turn(id, a) => {
            m.rotate_elements(&[Target::Mesh(id)], (1.0, 2.0), a, false).unwrap();
        }
        Step::Stretch(id, k) => m.transform_meshes(&[id], &Affine::scale(v3(0.0, 0.0, 0.0), v3(k, 1.0, k))).unwrap(),
        Step::Copy(id, v) => {
            m.copy_elements(&[Target::Mesh(id)], &[v]).unwrap();
        }
        Step::Delete(id) => m.delete_mesh(id).unwrap(),
    }
}

fn assert_twins(shared: &Model, plain: &Model, what: &str) {
    let ids = plain.meshes(None).unwrap();
    assert_eq!(shared.meshes(None).unwrap(), ids, "{what}");
    for id in ids {
        assert_same(&tris(shared, id), &tris(plain, id), &format!("{what}, mesh {id}"));
    }
}

#[test]
fn random_edits_undos_and_reopens_match_plain_storage() {
    for seed in 1..=6u64 {
        let d = Dir::new();
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut rnd = |n: u64| {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            (r >> 11) % n
        };
        let (mut ws, mut wp) = (d.file("s0.ddc"), d.file("p0.ddc"));
        let (mut s, mut p) = (d.model("s0.ddc"), d.model("p0.ddc"));
        let (mut done, mut undone): (Vec<Step>, Vec<Step>) = (vec![], vec![]);
        let mut seen_shared = 0;
        for k in 0..150 {
            let what = format!("seed {seed}, step {k}");
            let ids = p.meshes(None).unwrap();
            let id = ids.get(rnd(ids.len().max(1) as u64) as usize).copied();
            let far = |v: u64| v as f64 * 0.37 - 9.0;
            let kind = rnd(20);
            let step = match (kind, id) {
                (0..=3, _) | (_, None) => {
                    Some(Step::Add([far(rnd(50)), far(rnd(50)), 0.1 * rnd(30) as f64], 1.0 + rnd(3) as f64))
                }
                (4..=6, Some(i)) => Some(Step::Move(i, (far(rnd(50)), far(rnd(50)), 0.5))),
                (7, Some(i)) => Some(Step::Turn(i, std::f64::consts::FRAC_PI_2)),
                (8, Some(i)) => Some(Step::Turn(i, 0.01 * rnd(300) as f64 + 0.05)),
                (9, Some(i)) => Some(Step::Stretch(i, [0.9, 1.1][rnd(2) as usize])),
                (10 | 11, Some(i)) => Some(Step::Copy(i, (far(rnd(50)), 1.0))),
                (12 | 13, Some(i)) => Some(Step::Delete(i)),
                _ => None,
            };
            if let Some(st) = step {
                run(&mut s, &st, true);
                run(&mut p, &st, false);
                done.push(st);
                undone.clear();
            } else if kind <= 16 {
                if let Some(st) = done.pop() {
                    s.undo().unwrap();
                    p.undo().unwrap();
                    undone.push(st);
                }
            } else if kind <= 18 {
                // redo runs the operation again, as the editor does
                if let Some(st) = undone.pop() {
                    run(&mut s, &st, true);
                    run(&mut p, &st, false);
                    done.push(st);
                }
            } else {
                (s, ws) = reopen(s, &ws, &d, &format!("s{k}"));
                (p, wp) = reopen(p, &wp, &d, &format!("p{k}"));
                undone.clear();
            }
            assert_twins(&s, &p, &what);
            seen_shared += s.mesh_body_totals().unwrap().1;
        }
        assert!(seen_shared > 0, "seed {seed}: the sequence never held a shared mesh");
        while done.pop().is_some() {
            s.undo().unwrap();
            p.undo().unwrap();
            assert_twins(&s, &p, &format!("seed {seed}, undo to {} steps", done.len()));
        }
        assert!(s.meshes(None).unwrap().is_empty());
        (s, _) = reopen(s, &ws, &d, "s-end");
        assert_eq!(bodies(&s), 0, "seed {seed}: nothing names a body any more");
    }
}
