// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Federation: link cache (miss, hit, stale, damaged, eviction, data safety), parallel loads,
//! own render sources (host edits leave link groups alone, moves only rewrite matrices).

use super::*;
use ddc_geom::v2;
use crate::modify_tools::tests::walls;
use ddc_model::discipline::Role;
use ddc_model::links::Body;
use std::path::Path;
use std::sync::atomic::AtomicBool;

type Segs = [((f64, f64), (f64, f64))];

fn tmp(tag: &str) -> PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let d = std::env::temp_dir().join(format!("ddc-fed-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ifc_source(p: &Path, segs: &Segs) {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, segs);
    std::fs::write(p, ddc_io::ifc::export_ifc(&ed.model).unwrap()).unwrap();
}

fn load_with(p: &Path, dir: Option<&Path>) -> load::LinkData {
    let c = dir.map(|d| load::CacheUse {
        dir: d.to_path_buf(),
        rehash: false,
    });
    let cancel = Arc::new(AtomicBool::new(false));
    load::load(p, "ifc", None, c.as_ref(), &cancel, &mut |_, _, _| {}).unwrap()
}

fn assert_same(a: &load::LinkData, b: &load::LinkData) {
    assert_eq!(a.levels, b.levels);
    assert_eq!(a.walls, b.walls);
    assert_eq!(a.elems.len(), b.elems.len());
    for (x, y) in a.elems.iter().zip(b.elems.iter()) {
        assert_eq!((x.kind, x.id, &x.guid, x.role), (y.kind, y.id, &y.guid, y.role));
        assert_eq!(x.body, y.body);
    }
    assert_eq!(a.source.shapes.len(), b.source.shapes.len());
    for (x, y) in a.source.shapes.iter().zip(&b.source.shapes) {
        assert_eq!(x.places, y.places);
        assert_eq!(x.mesh.positions, y.mesh.positions);
        assert_eq!(x.mesh.triangles, y.mesh.triangles);
    }
}

fn stamp(p: &Path) -> (Vec<u8>, SystemTime) {
    let m = std::fs::metadata(p).unwrap();
    (std::fs::read(p).unwrap(), m.modified().unwrap())
}

fn ddc_files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ddc"))
        .collect();
    v.sort();
    v
}

#[test]
fn cache_miss_then_hit_then_stale_and_source_untouched() {
    let dir = tmp("cache");
    let src = dir.join("site.ifc");
    ifc_source(&src, &[((0.0, 0.0), (5.0, 0.0)), ((5.0, 0.0), (5.0, 4.0))]);
    let before = stamp(&src);
    let cdir = cache::dir_for(&dir.join("house.ddc"));
    assert_eq!(cdir, dir.join("house.links"));
    let cold = load_with(&src, Some(&cdir));
    assert!(!cold.hit, "first open imports");
    let name = cold.cache.clone().expect("cache written");
    assert!(cdir.join(&name).is_file());
    let warm = load_with(&src, Some(&cdir));
    assert!(warm.hit, "reopen reads the cache");
    assert_eq!(warm.cache.as_deref(), Some(name.as_str()));
    assert_same(&cold, &warm);
    // the cache file is a native project: it opens as a model with the imported walls
    let m = Model::open(cdir.join(&name).to_str().unwrap()).unwrap();
    let n: i64 = m
        .sql()
        .query_row("SELECT COUNT(*) FROM wall", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 2);
    drop(m);
    // data safety: the source is never written, nothing new lands beside it but the folder
    assert_eq!(stamp(&src), before);
    let mut beside: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    beside.sort();
    assert_eq!(
        beside,
        vec!["house.links".to_string(), "site.ifc".to_string()]
    );
    // stale: other content → other key → import again
    ifc_source(
        &src,
        &[
            ((0.0, 0.0), (5.0, 0.0)),
            ((0.0, 2.0), (5.0, 2.0)),
            ((0.0, 4.0), (5.0, 4.0)),
        ],
    );
    let fresh = load_with(&src, Some(&cdir));
    assert!(!fresh.hit, "changed source is a miss");
    assert_ne!(fresh.cache.as_deref(), Some(name.as_str()));
    assert_eq!(fresh.walls.len(), 3);
    assert!(load_with(&src, Some(&cdir)).hit);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn damaged_cache_is_a_miss_and_is_rebuilt() {
    let dir = tmp("damaged");
    let src = dir.join("a.ifc");
    ifc_source(&src, &[((0.0, 0.0), (5.0, 0.0))]);
    let cdir = dir.join("p.links");
    let name = load_with(&src, Some(&cdir)).cache.unwrap();
    std::fs::write(cdir.join(&name), b"not a database").unwrap();
    let again = load_with(&src, Some(&cdir));
    assert!(!again.hit);
    assert_eq!(again.walls.len(), 1);
    assert!(load_with(&src, Some(&cdir)).hit, "rewritten whole");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remembered_hash_is_trusted_until_rehash() {
    let dir = tmp("stamp");
    let src = dir.join("a.ifc");
    std::fs::write(&src, b"ISO-10303-21; content").unwrap();
    let cdir = dir.join("p.links");
    let real = cache::hash_file(&src).unwrap();
    assert_eq!(cache::content_hash(&cdir, &src, false).unwrap(), real);
    // a forged memo with the same size and time is trusted; an explicit reload reads anew
    let st = std::fs::read_dir(&cdir)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().ends_with(".stamp"))
        .unwrap()
        .path();
    let text = std::fs::read_to_string(&st).unwrap();
    let forged = text.replace(&real, &"a".repeat(64));
    std::fs::write(&st, forged).unwrap();
    assert_eq!(
        cache::content_hash(&cdir, &src, false).unwrap(),
        "a".repeat(64)
    );
    assert_eq!(cache::content_hash(&cdir, &src, true).unwrap(), real);
    assert_eq!(cache::content_hash(&cdir, &src, false).unwrap(), real);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn eviction_deletes_oldest_cache_files_only() {
    let dir = tmp("evict");
    let names: Vec<String> = (0..4)
        .map(|i| format!("{}.{:016x}.ddc", format!("{i:x}").repeat(32), i))
        .collect();
    let t0 = SystemTime::now() - Duration::from_secs(1000);
    for (i, n) in names.iter().enumerate() {
        let p = dir.join(n);
        std::fs::write(&p, vec![0u8; 1000]).unwrap();
        let f = std::fs::File::options().append(true).open(&p).unwrap();
        f.set_modified(t0 + Duration::from_secs(i as u64 * 10))
            .unwrap();
    }
    std::fs::write(dir.join("notes.txt"), vec![0u8; 5000]).unwrap();
    // keep the oldest: the next two oldest go, down to the limit
    let gone = cache::evict(&dir, std::slice::from_ref(&names[0]), 2000);
    assert_eq!(gone, 2);
    assert_eq!(ddc_files(&dir), vec![names[0].clone(), names[3].clone()]);
    assert!(
        dir.join("notes.txt").is_file(),
        "only our cache files are deleted"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cache_is_never_written_over_the_source() {
    let dir = tmp("safety");
    let key = cache::Key {
        hash: "b".repeat(64),
        importer: 7,
    };
    // a source that happens to carry the cache file name, inside the cache folder
    let src = dir.join(key.file_name());
    std::fs::write(&src, b"SOURCE").unwrap();
    let m = Model::open(":memory:").unwrap();
    let r = cache::write(&dir, &src, &key, &m, &[], &[], 0);
    assert!(r.is_err());
    assert_eq!(std::fs::read(&src).unwrap(), b"SOURCE");
    // and a cache folder elsewhere: written there only
    let cdir = dir.join("p.links");
    let src2 = dir.join("x.ifc");
    std::fs::write(&src2, b"SOURCE2").unwrap();
    assert!(cache::write(&cdir, &src2, &key, &m, &[], &[], 0).is_ok());
    assert_eq!(std::fs::read(&src2).unwrap(), b"SOURCE2");
    assert_eq!(ddc_files(&cdir), vec![key.file_name()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parallel_loads_are_deterministic_and_share_one_cache_file() {
    let dir = tmp("parallel");
    let src = dir.join("a.ifc");
    let segs: Vec<_> = (0..12)
        .map(|i| ((i as f64 * 2.0, 0.0), (i as f64 * 2.0 + 1.5, 0.0)))
        .collect();
    ifc_source(&src, &segs);
    let cdir = dir.join("p.links");
    let base = load_with(&src, None);
    let got: Vec<load::LinkData> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..4)
            .map(|_| s.spawn(|| load_with(&src, Some(&cdir))))
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for d in &got {
        assert_same(&base, d);
    }
    assert_eq!(ddc_files(&cdir).len(), 1, "one entry per source content");
    assert!(load_with(&src, Some(&cdir)).hit);
    let _ = std::fs::remove_dir_all(&dir);
}

fn cube(at: [f64; 3]) -> load::Elem {
    let mut pos = vec![];
    for k in 0..8 {
        pos.push([
            at[0] + (k & 1) as f64,
            at[1] + ((k >> 1) & 1) as f64,
            at[2] + ((k >> 2) & 1) as f64,
        ]);
    }
    load::Elem {
        name: String::new(),
        kind: "mesh",
        id: 0,
        guid: String::new(),
        domain: "",
        role: Role::Building,
        body: Body {
            pos,
            tri: vec![
                [0, 1, 2],
                [1, 3, 2],
                [4, 6, 5],
                [5, 6, 7],
                [0, 4, 1],
                [1, 4, 5],
                [2, 3, 6],
                [3, 7, 6],
                [0, 2, 4],
                [2, 6, 4],
                [1, 5, 3],
                [3, 5, 7],
            ],
        },
    }
}

#[test]
fn source_instances_repeats_and_keeps_far_origins_exact() {
    // georeferenced link: 500 km from its origin, three equal cubes and one other body
    let far = 500_000.0;
    let mut elems: Vec<load::Elem> = (0..3)
        .map(|i| cube([far + i as f64 * 10.0, 0.0, 0.0]))
        .collect();
    let mut odd = cube([far, 50.0, 0.0]);
    odd.body.pos[7][2] += 0.5;
    elems.push(odd);
    let s = source::build(&elems);
    assert_eq!(s.instanced, 3);
    assert_eq!(s.shapes.len(), 2);
    assert_eq!(s.shapes[0].places.len(), 3);
    let xf = Transform {
        dx: -far,
        dy: 2.0,
        ..Default::default()
    };
    let gs = source::place(&s, 9, &xf, crate::scene_origin::SceneOrigin::level(0.0));
    // the far corner lands at host (20+1, 3, 1) to well under a millimetre
    let g = &gs[0];
    let q = g.inst[2].m.transform_point3(g.proto.positions[7].into());
    assert!(
        (q.x - 21.0).abs() < 1e-4 && (q.y - 3.0).abs() < 1e-4 && (q.z - 1.0).abs() < 1e-4,
        "{q}"
    );
    // the same input gives the same source
    let again = source::build(&elems);
    assert_eq!(again.shapes.len(), s.shapes.len());
    assert!(again
        .shapes
        .iter()
        .zip(&s.shapes)
        .all(|(a, b)| a.places == b.places && a.mesh.positions == b.mesh.positions));
}

/// Bodies of a linked model by their class: services, a chair and a wall.
fn classes() -> load::LinkData {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0))]);
    let b = cube([1.0, 3.0, 0.0]).body;
    let pos: Vec<u8> = b.pos.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let tri: Vec<u8> = b.tri.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    for class in ["Duct segment", "IfcValve", "Furniture", "Roof"] {
        ed.model
            .sql()
            .execute(
                "INSERT INTO mesh(level, category, name, positions, indices) VALUES (NULL,?1,'m',?2,?3)",
                rusqlite::params![class, pos, tri],
            )
            .unwrap();
    }
    load::build(std::mem::replace(&mut ed.model, Model::open(":memory:").unwrap())).unwrap()
}

#[test]
fn link_bodies_carry_their_role_and_never_share_a_shape_across_roles() {
    use crate::view3d::focus::{CAT_EQUIPMENT, CAT_SMALL};
    use ddc_render::renderer::with_cat;
    let d = classes();
    let roles: Vec<Role> = d.elems.iter().filter(|e| e.kind == "mesh").map(|e| e.role).collect();
    assert_eq!(roles, [Role::Service, Role::Service, Role::Small, Role::Building]);
    assert!(d.elems.iter().filter(|e| e.kind == "wall").all(|e| e.role == Role::Building));
    // four equal bodies: the two services are one shape, the others stay apart
    let bodies = |cat: u8| -> usize {
        let of = |s: &&source::Shape| s.mesh.tag == with_cat(LINK_TAG, cat);
        d.source.shapes.iter().filter(of).map(|s| s.places.len() * s.mesh.triangles.len()).sum()
    };
    let one = cube([0.0; 3]).body.tri.len();
    assert_eq!((bodies(CAT_EQUIPMENT), bodies(CAT_SMALL)), (2 * one, one));
    assert_eq!(bodies(0) + 3 * one, d.source.tris, "the rest is the building");
    // the cache gives the roles back
    let dir = tmp("roles");
    let src = dir.join("src.ifc");
    std::fs::write(&src, b"x").unwrap();
    let key = cache::Key { hash: "cd".repeat(32), importer: 7 };
    let m = Model::open(":memory:").unwrap();
    cache::write(&dir.join("c"), &src, &key, &m, &d.elems, &d.walls, d.levels).unwrap();
    let got = cache::read(&dir.join("c"), &key).expect("a hit");
    let all = |v: &[load::Elem]| v.iter().map(|e| e.role).collect::<Vec<_>>();
    assert_eq!(all(&got.elems), all(&d.elems));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs with their fittings and placed families of a linked project come with their role on every
/// level, into the shapes on screen and back from the cache.
#[test]
fn runs_fittings_and_families_of_a_link_carry_their_role() {
    use crate::view3d::focus::{CAT_EQUIPMENT, CAT_SMALL};
    use ddc_render::renderer::with_cat;
    let mut ed = Editor::new_in_memory().unwrap();
    crate::mep3d::demo(&mut ed).unwrap();
    let first = ed.level;
    let up = ed.model.add_level("Scene T2", ed.elevation + 5.0).unwrap();
    let mut placed = vec![];
    for (name, role) in [("Table", Role::Small), ("Centrifugal Pump", Role::Service)] {
        let fam = ed.model.load_library_family(name).unwrap();
        let t = ed.model.comp_types(fam).unwrap()[0].0;
        for (lv, z) in [(first, ed.elevation), (up, ed.elevation + 5.0)] {
            let id = ed.model.add_component(&ddc_model::CompSpec::at(lv, t, 5.0, 4.0)).unwrap();
            placed.push((id, role, z));
        }
    }
    let bodies = ed.model.mep_bodies(None).unwrap();
    let fitting = |b: &&ddc_model::MepBody| matches!(b.part, ddc_model::MepPart::Fitting(_));
    let fittings: Vec<_> = bodies.iter().filter(fitting).cloned().collect();
    assert!(!fittings.is_empty());
    let runs: std::collections::BTreeSet<i64> = bodies.iter().map(|b| b.run).collect();
    let d = load::build(std::mem::replace(&mut ed.model, Model::open(":memory:").unwrap())).unwrap();
    let find = |kind: &str, id: i64| d.elems.iter().find(|e| e.kind == kind && e.id == id).unwrap_or_else(|| panic!("no {kind} {id}"));
    for &id in &runs {
        assert_eq!(find("mep_run", id).role, Role::Service, "run {id}");
    }
    // a fitting is a part of its run
    for f in &fittings {
        let p = f.mesh.positions[0];
        assert!(find("mep_run", f.run).body.pos.contains(&[p.x, p.y, p.z]), "{:?} of run {}", f.part, f.run);
    }
    for &(id, role, z) in &placed {
        let e = find("comp", id);
        assert_eq!(e.role, role, "component {id}");
        let low = e.body.pos.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        assert!((low - z).abs() < 0.5, "component {id} stands at {low}, its level is at {z}");
    }
    assert!(d.elems.iter().filter(|e| e.kind == "wall").all(|e| e.role == Role::Building));
    let drawn = |cat: u8| -> usize {
        let of = |s: &&source::Shape| s.mesh.tag == with_cat(LINK_TAG, cat);
        d.source.shapes.iter().filter(of).map(|s| s.places.len() * s.mesh.triangles.len()).sum()
    };
    let tris = |r: Role| d.elems.iter().filter(|e| e.role == r).map(|e| e.body.tri.len()).sum::<usize>();
    assert_eq!((drawn(CAT_EQUIPMENT), drawn(CAT_SMALL)), (tris(Role::Service), tris(Role::Small)));
    let dir = tmp("runs");
    let src = dir.join("src.ifc");
    std::fs::write(&src, b"x").unwrap();
    let key = cache::Key { hash: "ef".repeat(32), importer: 7 };
    let m = Model::open(":memory:").unwrap();
    cache::write(&dir.join("c"), &src, &key, &m, &d.elems, &d.walls, d.levels).unwrap();
    let got = cache::read(&dir.join("c"), &key).expect("a hit");
    let all = |v: &[load::Elem]| v.iter().map(|e| (e.kind, e.id, e.role)).collect::<Vec<_>>();
    assert_eq!(all(&got.elems), all(&d.elems));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn services_of_a_linked_model_are_in_the_legend_of_the_services_view() {
    use crate::view3d::focus;
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    let mut st = std::mem::take(&mut a.links);
    apply(&mut st, &mut a, Act::Add("missing/site.ifc".into()));
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    st.queue.clear();
    st.loaded.insert(id, Loaded::new(classes()));
    st.rev3d += 1;
    sync(&mut st, &mut a, &ctx);
    a.links = st;
    a.scene = attach(&a.links, &a.ed, ddc_render::Scene::new(vec![]), &Default::default());
    focus::enter(&mut a.view, focus::services());
    focus::refresh(&mut a);
    let legend = &a.view.nav.focus_info.legend;
    assert_eq!(legend.len(), 1, "{legend:?}");
    assert_eq!(legend[0].1, a.sh.cat.t("v3d.focus.imported"));
    // solid in the focus, the linked building a ghost
    let t = a.view.nav.coverage_table();
    let drawn = |g: &ddc_render::Instanced| t[((g.proto.tag >> 24) & 15) as usize];
    assert!(a.scene.instanced.iter().any(|g| g.proto.tag != LINK_TAG && drawn(g) == 1.0));
}

#[test]
fn host_edit_never_touches_link_render_sources() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    walls(&mut a.ed, &[((0.0, 0.0), (5.0, 0.0))]);
    let ctx = egui::Context::default();
    let mut st = std::mem::take(&mut a.links);
    apply(&mut st, &mut a, Act::Add("missing/site.ifc".into()));
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    st.queue.clear();
    let segs: Vec<_> = (0..20)
        .map(|i| ((i as f64, 10.0), (i as f64 + 0.8, 10.0)))
        .collect();
    st.loaded.insert(id, Loaded::new(tests_link(&segs)));
    st.rev3d += 1;
    sync(&mut st, &mut a, &ctx);
    a.links = st;
    let rev3d = a.links.rev3d(&a.ed);
    let g1 = groups(&a.links, &a.ed, &Default::default());
    assert!(!g1.is_empty());
    let (b0, p0) = (source::builds(), source::placements());
    // host edits: new walls, each its own revision
    for k in 0..3 {
        walls(
            &mut a.ed,
            &[((0.0, 20.0 + k as f64), (4.0, 20.0 + k as f64))],
        );
        a.ed.revision += 1;
        let mut st = std::mem::take(&mut a.links);
        sync(&mut st, &mut a, &ctx);
        a.links = st;
        let host = ddc_render::Scene::new(vec![]);
        let sc = attach(&a.links, &a.ed, host, &Default::default());
        let g2 = &sc.instanced;
        assert_eq!(g2.len(), g1.len());
        assert!(g1.iter().zip(g2).all(|(x, y)| x.key == y.key
            && Arc::ptr_eq(&x.proto, &y.proto)
            && Arc::ptr_eq(&x.inst, &y.inst)));
    }
    assert_eq!(source::builds() - b0, 0, "0 link rebuilds on host edits");
    assert_eq!(source::placements() - p0, 0, "not even new matrices");
    assert_eq!(
        a.links.rev3d(&a.ed),
        rev3d,
        "host edits leave the link set as is"
    );
    // moving the link writes matrices only: the shapes stay the same allocations
    let mut st = std::mem::take(&mut a.links);
    let moved = Transform {
        dx: 3.0,
        ..Default::default()
    };
    apply(&mut st, &mut a, Act::Update(id, moved, true));
    sync(&mut st, &mut a, &ctx);
    a.links = st;
    let g3 = groups(&a.links, &a.ed, &Default::default());
    assert!(g1
        .iter()
        .zip(&g3)
        .all(|(x, y)| Arc::ptr_eq(&x.proto, &y.proto) && !Arc::ptr_eq(&x.inst, &y.inst)));
    assert_eq!(source::builds() - b0, 0);
    assert_eq!(source::placements() - p0, 1);
}

fn tests_link(segs: &Segs) -> load::LinkData {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, segs);
    let m = std::mem::replace(&mut ed.model, Model::open(":memory:").unwrap());
    load::build(m).unwrap()
}

#[test]
fn host_base_rebuilds_the_scene_without_composing_the_host() {
    let host = ddc_render::Scene::new(vec![ddc_render::SceneMesh {
        element: 1,
        tag: 0,
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        triangles: vec![[0, 1, 2]],
    }]);
    let b = HostBase::of(&host);
    let again = b.scene();
    assert!(Arc::ptr_eq(&host.meshes[0], &again.meshes[0]));
    assert_eq!(host.bounds.map(|x| x.max), again.bounds.map(|x| x.max));
}

/// A click finds the element under it, and what it did not touch stays the same allocation, in a
/// model with a colour of its own too.
#[test]
fn a_pick_in_a_big_link_copies_only_its_own_batch() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    let mut st = std::mem::take(&mut a.links);
    apply(&mut st, &mut a, Act::Add("missing/big.ifc".into()));
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    st.queue.clear();
    // boxes of ever other height share no shape, so they fill several batches
    let n = 6000;
    let elems: Vec<load::Elem> = (0..n)
        .map(|i| {
            let mut e = cube([(i % 100) as f64 * 2.0, (i / 100) as f64 * 2.0, 0.0]);
            let low = e.body.pos.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
            for p in e.body.pos.iter_mut().filter(|p| p[2] > low + 1e-6) {
                p[2] += i as f64 * 1e-3;
            }
            e
        })
        .collect();
    let want = 4321usize;
    let corner = elems[want].body.pos[0];
    st.loaded.insert(id, Loaded::new(load::finish(elems, vec![], 1)));
    st.colors.insert(id, 0x3b82f6);
    let vis = crate::isolate::Vis::default();
    let before = groups(&st, &a.ed, &vis);
    assert!(before.len() > 2, "{} batches", before.len());
    let p = a.ed.scene_origin().to_scene(st.list[0].xf.apply(corner));
    let hit = pick::at(&st, &a.ed, &vis, p).expect("the corner of a box is on it");
    assert_eq!(hit.1 as usize, want);
    a.ed.link_pick = Some(hit);
    let after = groups(&st, &a.ed, &vis);
    let kept = before.iter().filter(|b| after.iter().any(|x| Arc::ptr_eq(&b.proto, &x.proto) && Arc::ptr_eq(&b.inst, &x.inst))).count();
    assert_eq!(kept, before.len() - 1, "of {} batches", before.len());
    let tris = |g: &[ddc_render::Instanced]| g.iter().map(|g| g.inst.len() * g.proto.triangles.len()).sum::<usize>();
    assert_eq!(tris(&after), tris(&before), "nothing lost, nothing twice");
}

#[test]
fn big_link_plan_is_cut_off_the_ui_thread() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    let mut st = std::mem::take(&mut a.links);
    apply(&mut st, &mut a, Act::Add("missing/big.ifc".into()));
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    st.queue.clear();
    // cubes standing across the cut height: more triangles than the inline limit
    let n = INLINE_PLAN_TRIS / 4 + 100;
    let elems: Vec<load::Elem> = (0..n)
        .map(|i| cube([(i % 100) as f64 * 2.0, (i / 100) as f64 * 2.0, 0.5]))
        .collect();
    st.loaded.insert(id, Loaded::new(load::finish(elems, vec![], 1)));
    sync(&mut st, &mut a, &ctx);
    let ld = &st.loaded[&id];
    assert!(ld.plan_job.is_some(), "big link: cut runs in the background");
    let mut tries = 0;
    while st.loaded[&id].key.is_none() && tries < 500 {
        std::thread::sleep(Duration::from_millis(10));
        sync(&mut st, &mut a, &ctx);
        tries += 1;
    }
    let ld = &st.loaded[&id];
    assert!(ld.key.is_some() && ld.plan_job.is_none());
    assert!(!ld.plan.is_empty(), "the lines arrive");
    a.links = st;
}

#[test]
fn a_plan_cut_that_panics_is_said_once_and_not_retried() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    let mut st = std::mem::take(&mut a.links);
    apply(&mut st, &mut a, Act::Add("missing/big.ifc".into()));
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    st.queue.clear();
    let n = INLINE_PLAN_TRIS / 4 + 100;
    let elems: Vec<load::Elem> = (0..n)
        .map(|i| cube([(i % 100) as f64 * 2.0, (i / 100) as f64 * 2.0, 0.5]))
        .collect();
    st.loaded.insert(id, Loaded::new(load::finish(elems, vec![], 1)));
    crate::jobs::inject_panic("link-plan");
    sync(&mut st, &mut a, &ctx);
    let mut tries = 0;
    while st.loaded[&id].plan_job.is_some() && tries < 500 {
        std::thread::sleep(Duration::from_millis(10));
        sync(&mut st, &mut a, &ctx);
        tries += 1;
    }
    sync(&mut st, &mut a, &ctx);
    assert!(st.loaded[&id].plan_job.is_none() && st.loaded[&id].key.is_some(), "no wait, no retry");
    let said = a.sh.toasts.history.iter().filter(|h| crate::jobs::is_internal_error(&h.1)).count();
    assert_eq!(said, 1);
    a.links = st;
}

#[test]
fn a_new_cut_height_waits_for_the_cut_in_flight() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    let mut st = std::mem::take(&mut a.links);
    apply(&mut st, &mut a, Act::Add("missing/big.ifc".into()));
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    st.queue.clear();
    let n = INLINE_PLAN_TRIS / 4 + 100;
    let elems: Vec<load::Elem> = (0..n)
        .map(|i| cube([(i % 100) as f64 * 2.0, (i / 100) as f64 * 2.0, 0.5]))
        .collect();
    st.loaded.insert(id, Loaded::new(load::finish(elems, vec![], 1)));
    sync(&mut st, &mut a, &ctx);
    let first = st.loaded[&id].plan_job.as_ref().map(|j| j.0).expect("background cut");
    a.ed.elevation += 0.1;
    sync(&mut st, &mut a, &ctx);
    // the first is still in flight or has just been dropped; a second never ran beside it
    assert!(st.loaded[&id].plan_job.as_ref().is_none_or(|j| j.0 == first));
    let want = (st.list[0].xf, a.ed.elevation + PLAN_CUT);
    let mut tries = 0;
    while st.loaded[&id].key != Some(want) && tries < 1000 {
        std::thread::sleep(Duration::from_millis(10));
        sync(&mut st, &mut a, &ctx);
        tries += 1;
    }
    assert!(st.loaded[&id].key == Some(want) && !st.loaded[&id].plan.is_empty(), "the latest cut arrives");
    a.links = st;
}

#[test]
fn a_link_is_cut_at_the_height_of_the_plan() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    let mut st = std::mem::take(&mut a.links);
    apply(&mut st, &mut a, Act::Add("missing/x.ifc".into()));
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    st.queue.clear();
    // a high window band: from 2 m to 3 m, over the usual cut
    let z = a.ed.elevation;
    st.loaded.insert(id, Loaded::new(load::finish(vec![cube([0.0, 0.0, z + 2.0])], vec![], 1)));
    sync(&mut st, &mut a, &ctx);
    assert!(st.loaded[&id].key.is_some() && st.loaded[&id].plan.is_empty(), "nothing at 1.2 m");
    let v = ddc_model::ViewKey::Plan(a.ed.level);
    a.ed.model.set_view_range(v, ddc_model::ViewRange { cut: 2.6, ..Default::default() }).unwrap();
    sync(&mut st, &mut a, &ctx);
    assert!(!st.loaded[&id].plan.is_empty(), "the plan is cut at 2.6 m, its link is not");
    a.links = st;
}

#[test]
fn a_dropped_link_read_is_cancelled() {
    let job = load::LoadJob::start("missing/x.ifc".into(), "ifc".into(), None, None);
    let cancel = job.cancel.clone();
    drop(job);
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
}

/// A link model with a wall whose left face is on the axis (body at y in [-t, 0]), a centred one
/// 10 m further and an arc wall; the last two only when `arc` is set.
fn offset_link(arc: bool) -> (Editor, f64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let t = ed.current_type().unwrap().thickness();
    let (level, wall_type) = (ed.level, ed.current_type().unwrap().id);
    let spec = move |y: f64, off: Option<f64>| ddc_model::WallSpec {
        a: (0.0, y),
        b: (6.0, y),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: off,
    };
    if arc {
        ed.model.add_arc_wall(&spec(20.0, None), 0.5).unwrap();
    } else {
        ed.model.add_wall(&spec(0.0, Some(-t))).unwrap();
        ed.model.add_wall(&spec(10.0, None)).unwrap();
    }
    (ed, t)
}

fn built(ed: Editor) -> load::LinkData {
    let mut ed = ed;
    load::build(std::mem::replace(&mut ed.model, Model::open(":memory:").unwrap())).unwrap()
}

/// A linked wall keeps its location line: the body centre across the axis comes with the load and
/// the snap faces lie on the offset body, not at +-t/2.
#[test]
fn a_linked_wall_snaps_on_the_faces_of_its_offset_body() {
    let (ed, t) = offset_link(false);
    let d = built(ed);
    assert_eq!(d.walls.len(), 2);
    assert!((d.walls[0].mid + t / 2.0).abs() < 1e-9, "offset wall: {:?}", d.walls[0]);
    assert!(d.walls[1].mid.abs() < 1e-9, "centred wall: {:?}", d.walls[1]);
    let xf = Transform { dx: 10.0, dy: 20.0, ..Default::default() };
    let snaps = derive::snap_walls(&d.walls, &[], &xf, PLAN_CUT);
    assert_eq!(snaps.len(), 2);
    let (off, mid) = (snaps[0].faces(), snaps[1].faces());
    assert!(off[0].abs() < 1e-9 && (off[1] + t).abs() < 1e-9, "faces {off:?}");
    assert!((mid[0] - t / 2.0).abs() < 1e-9 && (mid[1] + t / 2.0).abs() < 1e-9, "faces {mid:?}");
    // the candidates of the snap code offer the far face of the offset wall
    let ctx = crate::snap::SnapCtx { walls: &snaps, draft: &[], from: None, grid: 0.0, radius: 0.05 };
    let at = v2(13.0, 20.0 - t + 0.01);
    let face = crate::snap::candidates(&ctx, at)
        .into_iter()
        .find(|s| s.kind == crate::snap::SnapKind::WallFace)
        .expect("the far face is offered");
    assert!((face.p - v2(13.0, 20.0 - t)).len() < 1e-9, "{:?}", face.p);
}

/// An arc wall of a link is not a chord: only its true ends snap, no axis, middle or faces.
#[test]
fn a_linked_arc_wall_offers_only_its_ends() {
    let (ed, _) = offset_link(true);
    let d = built(ed);
    assert_eq!(d.walls.len(), 1);
    assert!(d.walls[0].bulge != 0.0, "{:?}", d.walls[0]);
    let snaps = derive::snap_walls(&d.walls, &[], &Transform::default(), PLAN_CUT);
    assert_eq!(snaps.len(), 2, "one per end");
    assert!(snaps.iter().all(|s| s.a == s.b && s.half == 0.0), "{snaps:?}");
    let ends: Vec<_> = snaps.iter().map(|s| (s.a.x, s.a.y)).collect();
    assert!(ends.contains(&(0.0, 20.0)) && ends.contains(&(6.0, 20.0)), "{ends:?}");
}

/// The cache keeps the location line and the arc: a hit gives the same walls as the import.
#[test]
fn the_link_cache_keeps_the_location_line_and_the_arc() {
    let (ed, _) = offset_link(false);
    let (ed2, _) = offset_link(false);
    let d = built(ed);
    let dir = tmp("wall-mid");
    let src = dir.join("src.ifc");
    std::fs::write(&src, b"x").unwrap();
    let key = cache::Key { hash: "ab".repeat(32), importer: 7 };
    cache::write(&dir.join("c"), &src, &key, &ed2.model, &d.elems, &d.walls, d.levels).unwrap();
    let got = cache::read(&dir.join("c"), &key).expect("a hit");
    assert_eq!(got.walls, d.walls);
    assert!(got.walls[0].mid != 0.0, "{:?}", got.walls[0]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The model of an editor, to be loaded as a link.
fn take(ed: &mut Editor) -> Model {
    std::mem::replace(&mut ed.model, Model::open(":memory:").unwrap())
}

/// Kinds with a 3D body that are no element family, each with its element.
pub(crate) fn beside_the_families() -> Editor {
    use crate::roof_edge_tools::{exec, tests::with_roof, Cmd, Params};
    use ddc_geom::host::{Axes, Host};
    use ddc_geom::{nurbs, panelize};
    let (mut ed, _, _) = with_roof();
    assert!(exec(&mut ed, Cmd::Soffit, &Params::default()));
    let level = ed.level;
    let mut ctrl = vec![];
    for i in 0..4 {
        for j in 0..4 {
            let (a, b) = (i as f64 / 3.0, j as f64 / 3.0);
            ctrl.push(ddc_geom::v3(50.0 + 6.0 * a, 6.0 * b, 3.0 - (a - 0.5).powi(2) - (b - 0.5).powi(2)));
        }
    }
    let k = nurbs::clamped_knots(4, 3);
    let surface = nurbs::Surface::new(3, 3, k.clone(), k, 4, 4, ctrl, vec![1.0; 16]).unwrap();
    let m = &mut ed.model;
    let host = m
        .add_freeform(&ddc_model::FreeformSpec {
            level,
            name: "Canopy".into(),
            material: "Glulam".into(),
            surface: surface.clone(),
            thickness: 0.0,
            side: ddc_model::ShellSide::Normal,
            trim: nurbs::Trim::default(),
            origin: "points".into(),
        })
        .unwrap();
    m.add_panel_system(&ddc_model::PanelSystemSpec {
        host,
        name: "Glazing".into(),
        material: "Glass".into(),
        layout: ddc_model::PanelLayout {
            cols: panelize::Spacing::Equal(4),
            rows: panelize::Rows::Spacing(panelize::Spacing::Equal(4)),
            pattern: panelize::Pattern::Quad,
            limits: panelize::PanelLimits::default(),
            planarize: 0,
        },
        mullion: [0.06, 0.15],
        glass: 0.024,
    })
    .unwrap();
    m.add_shell_elem(&ddc_model::ShellElemSpec {
        level,
        kind: ddc_model::ShellKind::Roof,
        name: "Shell".into(),
        host: None,
        orphan: false,
        surface,
        trim: nurbs::Trim::default(),
        side: ddc_model::ShellSide::Normal,
        layers: vec![ddc_model::ShellLayer { name: "c".into(), material: "Concrete".into(), thickness: 0.12 }],
        openings: vec![],
    })
    .unwrap();
    let pipe = ddc_geom::member::Shape::Pipe { d: 0.0889, t: 0.005 };
    let member_type = m.add_member_type("CHS 88.9x5", &pipe, "S355").unwrap();
    m.add_gridshell(&ddc_model::GridShellSpec {
        level,
        kind: ddc_model::GridKind::Gridshell,
        host: Host::Sphere { ax: Axes::world(), r: 15.0, lon0: 0.0, lon1: std::f64::consts::TAU, lat0: 0.1, lat1: 1.1 },
        pattern: ddc_model::GridPattern::QuadBraced,
        nu: 16,
        nv: 4,
        supports: ddc_model::GridSupports::Base,
        member_type,
        edge_type: None,
        node_d: 0.0,
    })
    .unwrap();
    ed.reload().unwrap();
    ed
}

/// Every element kind of a project arrives when the project is linked, once and under its own
/// name, and the host side of the clash check has the same kinds. A new element family or 3D body
/// provider without a way into a link, or without a fixture here, fails.
#[test]
fn every_element_kind_arrives_from_a_link() {
    use crate::edit3d::scene3d;
    use std::collections::BTreeSet;
    let apart = |table: &str| bodies::NO_BODY.iter().any(|n| n.1 == table);
    let mut drew: BTreeSet<&'static str> = BTreeSet::new();
    let mut check = |ed: &mut Editor, want: &[(&'static str, Option<i64>)]| {
        scene3d::connect();
        let mut own: BTreeSet<&'static str> = BTreeSet::new();
        scene3d::each(|p| {
            if p.pick_only() || bodies::NO_BODY.iter().any(|n| n.0 == p.key()) {
                return;
            }
            for q in p.parts(ed, ed.level).iter().filter(|q| !q.is_empty()) {
                drew.insert(p.key());
                own.insert(bodies::kind_of(q.target.cat).unwrap_or_else(|| panic!("{} draws a kind without a name", p.key())));
            }
        });
        let (items, _) = clash::host_bodies_in(ed, None).unwrap();
        let host: BTreeSet<&str> = items.iter().map(|i| load::host_key(i.0).0).collect();
        let d = load::build(take(ed)).unwrap();
        for &(kind, id) in want {
            let hit: Vec<_> = d.elems.iter().filter(|e| e.kind == kind && id.is_none_or(|i| e.id == i)).collect();
            assert!(!hit.is_empty(), "{kind} does not arrive from a link");
            assert!(id.is_none() || hit.len() == 1, "{kind} arrives {} times", hit.len());
            assert!(hit.iter().all(|e| !e.body.tri.is_empty()), "{kind} arrives without a body");
        }
        let link: BTreeSet<&str> = d.elems.iter().map(|e| e.kind).collect();
        assert!(own.is_subset(&link), "drawn {own:?}, linked {link:?}");
        assert!(!link.iter().any(|k| apart(k)), "{link:?}");
        let checked: BTreeSet<&str> = link.into_iter().filter(|k| bodies::clashes(k)).collect();
        assert_eq!(host, checked, "both sides of the clash check have the same kinds");
    };
    for f in crate::elem::FAMILIES {
        if matches!(f.body3d, crate::elem::Cap::Yes(())) && !apart(f.table) {
            let mut c = crate::elem::matrix::ctx(f.table);
            check(&mut c.ed, &[(f.table, Some(c.id))]);
        }
    }
    let rest = ["freeform", "panel_system", "shell_elem", "roof_edge", "struct_rest"];
    check(&mut beside_the_families(), &rest.map(|k| (k, None)));
    // probes of other tests aside
    scene3d::each(|p| {
        let skip = p.pick_only() || p.key().starts_with("test_") || bodies::NO_BODY.iter().any(|n| n.0 == p.key());
        assert!(skip || drew.contains(p.key()), "3D provider {} has no element in this test", p.key());
    });
}

/// What the app installs at start is in the list a link load connects by itself.
#[test]
fn every_installed_3d_provider_is_in_the_connect_list() {
    use crate::edit3d::scene3d;
    let _app = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let connected = scene3d::connected();
    scene3d::each(|p| {
        let skip = p.key().starts_with("test_") || bodies::NO_BODY.iter().any(|n| n.0 == p.key());
        assert!(skip || connected.contains(&p.key()), "3D provider {} is not in scene3d::connect", p.key());
    });
}

/// Bodies the scene draws on every level, or both as a body and from its table, come once.
#[test]
fn a_linked_body_is_not_doubled() {
    for table in ["solid", "mesh", "mass"] {
        let mut c = crate::elem::matrix::ctx(table);
        assert!(c.ed.levels().len() > 1);
        let d = load::build(take(&mut c.ed)).unwrap();
        let e = d.elems.iter().find(|e| e.kind == table && e.id == c.id).unwrap();
        let tris = |e: &load::Elem| -> Vec<[[i64; 3]; 3]> {
            let at = |i: u32| e.body.pos[i as usize].map(|v| (v * 1e4).round() as i64);
            let mut all: Vec<_> = e.body.tri.iter().map(|t| t.map(at)).collect();
            all.iter_mut().for_each(|t| t.sort());
            all.sort();
            all
        };
        let own = tris(e);
        let mut once = own.clone();
        once.dedup();
        assert_eq!(once.len(), own.len(), "{table} has triangles twice");
        // nor again among the bodies without a name
        let other = d.elems.iter().filter(|e| e.kind == "join").flat_map(tris);
        assert_eq!(other.filter(|t| own.binary_search(t).is_ok()).count(), 0, "{table} is also in a filler");
    }
}

/// A linked stair through a wall of the project is a clash, and the list says which kinds of the
/// link its clashes come from.
#[test]
fn a_linked_stair_clashes_and_the_list_names_its_kind() {
    let mut c = crate::elem::matrix::ctx("stair");
    let d = load::build(take(&mut c.ed)).unwrap();
    let stair = d.elems.iter().find(|e| e.kind == "stair").expect("the stair of the link");
    let end = |k: usize, f: fn(f64, f64) -> f64, from: f64| stair.body.pos.iter().map(|p| p[k]).fold(from, f);
    let lo = [0, 1].map(|k| end(k, f64::min, f64::INFINITY));
    let hi = [0, 1].map(|k| end(k, f64::max, f64::NEG_INFINITY));
    let mid = [0, 1].map(|k| (lo[k] + hi[k]) / 2.0);
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, &[((lo[0] - 1.0, mid[1]), (hi[0] + 1.0, mid[1])), ((mid[0], lo[1] - 1.0), (mid[0], hi[1] + 1.0))]);
    let (items, host) = clash::host_bodies_in(&mut ed, None).unwrap();
    let found = clash::run(&items, &host, &d.elems, &Transform::default());
    assert!(found.rows.iter().any(|r| r.kind == "stair" && r.id == stair.id));
    let a = EditorApp::new(ed, None, "test".into());
    let t = |k: &str| a.sh.cat.t(k);
    let text = by_kind(&found, &t);
    let n = found.rows.iter().filter(|r| r.kind == "stair").count();
    assert!(text.contains(&format!("{} {n}", t("elem.stair.one"))), "{text}");
    // a cut list keeps the counts of every pair
    let cut = clash::check(&items, &host, &d.elems, &Transform::default(), 1, None).unwrap();
    assert_eq!(cut.rows, found.rows[..1]);
    assert!(found.total() > 1);
    assert_eq!(cut.kinds, found.kinds);
    let stop = crate::jobs::Progress::new();
    stop.cancel();
    let r = clash::check(&items, &host, &d.elems, &Transform::default(), 1, Some(&stop));
    assert_eq!(r, Err(crate::jobs::CANCELLED.to_string()));
    // no kind shows its code name
    let kinds = crate::elem::FAMILIES.iter().map(|f| f.table);
    for k in kinds.chain(["join", "freeform", "panel_system", "shell_elem", "roof_edge", "struct_rest"]) {
        let key = bodies::label_key(k);
        assert_ne!(t(&key), key, "{k}");
    }
}

/// Building the bodies of a link counts its levels and stops when it is cancelled.
#[test]
fn building_a_link_counts_levels_and_stops() {
    let dir = tmp("steps");
    let src = dir.join("a.ifc");
    ifc_source(&src, &[((0.0, 0.0), (5.0, 0.0))]);
    let cancel = Arc::new(AtomicBool::new(false));
    let mut seen = vec![];
    let d = load::load(&src, "ifc", None, None, &cancel, &mut |p, d, n| seen.push((p, d, n))).unwrap();
    let n = d.levels as u64 + bodies::PARTS;
    let want: Vec<_> = (0..n).map(|i| (load::Phase::Bodies, i, n)).collect();
    assert!(seen.ends_with(&want), "{seen:?}");
    let relaxed = std::sync::atomic::Ordering::Relaxed;
    let cached = load::CacheUse { dir: dir.join("c"), rehash: false };
    for at in 0..n {
        cancel.store(false, relaxed);
        let (stop, mut last) = (cancel.clone(), None);
        let r = load::load(&src, "ifc", None, Some(&cached), &cancel, &mut |p, d, _| {
            if p == load::Phase::Bodies {
                last = Some(d);
                stop.store(d == at, relaxed);
            }
        });
        assert!(r.is_err(), "step {at}");
        assert_eq!(last, Some(at), "nothing is built after the cancel");
        let key = cache::Key { hash: cache::content_hash(&cached.dir, &src, false).unwrap(), importer: cache::importer("ifc", None) };
        assert!(cache::read(&cached.dir, &key).is_none(), "a cancelled load left a cache at step {at}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Lowest point of a body over a plan point.
fn underside(b: &Body, x: f64, y: f64) -> f64 {
    let mut low = f64::INFINITY;
    for t in &b.tri {
        let [p, q, r] = t.map(|i| b.pos[i as usize]);
        let area = (q[0] - p[0]) * (r[1] - p[1]) - (r[0] - p[0]) * (q[1] - p[1]);
        if area.abs() < 1e-9 {
            continue;
        }
        let u = ((x - p[0]) * (r[1] - p[1]) - (r[0] - p[0]) * (y - p[1])) / area;
        let v = ((q[0] - p[0]) * (y - p[1]) - (x - p[0]) * (q[1] - p[1])) / area;
        if u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9 {
            low = low.min(p[2] + u * (q[2] - p[2]) + v * (r[2] - p[2]));
        }
    }
    low
}

fn low(b: &Body, k: usize) -> f64 {
    b.pos.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min)
}

fn high(b: &Body, k: usize) -> f64 {
    b.pos.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max)
}

/// A linked column and stair standing on a slab of the project are no clash; sunk into it they are.
#[test]
fn a_linked_column_and_stair_on_a_slab_clash_only_when_sunk() {
    for kind in ["col", "stair"] {
        let mut c = crate::elem::matrix::ctx(kind);
        let d = load::build(take(&mut c.ed)).unwrap();
        let e = d.elems.iter().find(|e| e.kind == kind && e.id == c.id).unwrap();
        let (x, y) = ((low(&e.body, 0) - 1.0, high(&e.body, 0) + 1.0), (low(&e.body, 1) - 1.0, high(&e.body, 1) + 1.0));
        for (sunk, want) in [(0.0, false), (0.15, true)] {
            let mut ed = Editor::new_in_memory().unwrap();
            let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
            let slab_type = ed.model.add_slab_type("Joint", &[layer]).unwrap();
            ed.model
                .add_slab(&ddc_model::SlabSpec {
                    level: ed.level,
                    slab_type,
                    offset: low(&e.body, 2) + sunk,
                    outer: vec![(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)],
                    holes: vec![],
                })
                .unwrap();
            let (items, host) = clash::host_bodies_in(&mut ed, None).unwrap();
            assert!(!host.is_empty());
            let found = clash::run(&items, &host, &d.elems, &Transform::default());
            let hit = found.rows.iter().any(|r| r.kind == kind && r.id == e.id);
            assert_eq!(hit, want, "{kind} {sunk} m into the slab");
        }
    }
}

/// A wall of the project ending 2 mm under the slope of a linked roof is no clash, though their
/// boxes overlap; a wall running into the roof is.
#[test]
fn a_linked_roof_on_a_wall_clashes_only_when_the_wall_runs_into_it() {
    let (mut ed, _, roof) = crate::roof_edge_tools::tests::with_roof();
    let d = load::build(take(&mut ed)).unwrap();
    let e = d.elems.iter().find(|e| e.kind == "roof" && e.id == roof).unwrap();
    let wall = |height: f64| {
        let mut ed = Editor::new_in_memory().unwrap();
        let wall_type = ed.current_type().unwrap().id;
        let spec = ddc_model::WallSpec {
            a: (3.0, 0.3),
            b: (7.0, 0.3),
            level: ed.level,
            base_offset: 0.0,
            height,
            wall_type,
            offset0: None,
        };
        ed.model.add_wall(&spec).unwrap();
        clash::host_bodies_in(&mut ed, None).unwrap()
    };
    // the roof falls towards y = 0: its underside is lowest over the outer face of the wall
    let (_, one) = wall(1.0);
    let top = underside(&e.body, 5.1, low(&one[0], 1)) - low(&one[0], 2);
    assert!(top.is_finite() && top > 1.0, "{top}");
    for (height, want) in [(top - 0.002, false), (top + 0.1, true)] {
        let (items, host) = wall(height);
        assert!(high(&host[0], 2) > low(&e.body, 2), "the boxes overlap");
        let found = clash::run(&items, &host, &d.elems, &Transform::default());
        assert_eq!(found.kinds.contains_key("roof"), want, "a wall {height} m high");
    }
}
