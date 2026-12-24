// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Open time of big IFC files the way the app opens them (streamed plan, one bulk commit,
//! default views, mesh cache), stage by stage; the times go to the test log.

use super::*;
use crate::ifc::laps;
use crate::job::Progress;
use ddc_model::{LayerSpec, OpeningSpec, WallSpec};
use web_time::Instant;

/// A foreign file of `n` products: every 4th a wall (extruded rectangle), the others furniture
/// placed from one shared representation map, each with a property set.
fn foreign(n: usize) -> String {
    foreign_with(n, 0)
}

/// [`foreign`] with `extra` colour records, a class that is no product.
fn foreign_with(n: usize, extra: usize) -> String {
    let mut b = B::new();
    for k in 0..extra {
        b.add(&format!("IFCCOLOURRGB('c{k}',0.1,0.2,0.3)"));
    }
    let t = b.tri_cube();
    let mr = b.rep("Body", "Tessellation", &[t]);
    let mo = b.axis3([0.0; 3], None, None);
    let map = b.add(&format!("IFCREPRESENTATIONMAP(#{mo},#{mr})"));
    for k in 0..n {
        let at = [(k % 300) as f64 * 6.0, (k / 300) as f64 * 2.0, 0.0];
        if k % 4 == 0 {
            let pr = b.rect([2.5, 0.0], 5.0, 0.3);
            let pos = b.axis3([0.0; 3], None, None);
            let x = b.extrude(pr, pos, 3.0);
            b.body("IFCWALL", "w", at, &[x], ",$,$");
        } else {
            let o = b.point(&[0.0, 0.0, 0.0]);
            let op = b.add(&format!(
                "IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#{o},$,$)"
            ));
            let mi = b.add(&format!("IFCMAPPEDITEM(#{map},#{op})"));
            let e = b.body("IFCFURNISHINGELEMENT", "f", at, &[mi], ",$,$");
            let pv = b.add(&format!("IFCPROPERTYSINGLEVALUE('Mark',$,IFCLABEL('m{k}'),$)"));
            let g = b.guid();
            let ps = b.add(&format!("IFCPROPERTYSET({g},$,'Pset_F',$,(#{pv}))"));
            let g = b.guid();
            b.add(&format!(
                "IFCRELDEFINESBYPROPERTIES({g},$,$,$,(#{e}),#{ps})"
            ));
        }
    }
    b.finish("IFC4")
}

/// Our own export of `walls` walls on two levels, every wall with a door and a window.
fn round_trip(walls: usize) -> String {
    let mut m = Model::open(":memory:").unwrap();
    let levels = [
        m.add_level("L1", 0.0).unwrap(),
        m.add_level("L2", 3.0).unwrap(),
    ];
    let t = m
        .add_wall_type(
            "W",
            &[LayerSpec {
                material: "masonry".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    for k in 0..walls {
        let (x, y) = ((k % 50) as f64 * 7.0, (k / 100) as f64 * 3.0);
        let w = m
            .add_wall(&WallSpec {
                a: (x, y),
                b: (x + 6.0, y),
                level: levels[(k / 50) % 2],
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        for (along, sill, h, kind) in [(1.0, 0.0, 2.1, "door"), (3.5, 0.9, 1.2, "window")] {
            m.add_opening(
                w,
                &OpeningSpec {
                    along,
                    width: 1.0,
                    sill,
                    height: h,
                    kind: kind.into(),
                },
            )
            .unwrap();
        }
    }
    crate::ifc::export_ifc(&m).unwrap()
}

struct Opened {
    model: Model,
    elems: usize,
    laps: Vec<(&'static str, f64)>,
    /// Model spans of the commit (`ddc_model::perf`), slowest first in the report.
    spans: Vec<ddc_model::perf::Phase>,
}

/// Opens `src` from disk as the app does and records the stages.
fn open(name: &str, src: &str) -> Opened {
    let p = std::env::temp_dir().join(format!("ddc-open-time-{}-{name}.ifc", std::process::id()));
    ddc_model::fs::write(&p, src).unwrap();
    let o = open_path(&p);
    let _ = ddc_model::fs::remove_file(&p);
    o
}

fn open_path(p: &std::path::Path) -> Opened {
    let ctl = Progress::new();
    let mut m = Model::open(":memory:").unwrap();
    laps::start();
    let pl = crate::ifc::plan_file(p, &ctl).unwrap();
    let elems = pl.elems.len();
    let (r, spans) = ddc_model::perf::scoped(|| crate::ifc::commit_plan_ctl(&mut m, &pl, &ctl));
    r.unwrap();
    drop(pl);
    laps::mark("drop_plan");
    crate::sheets::add_default_views(&mut m).unwrap();
    laps::mark("views");
    m.mesh_cache_build(&mut |_, _| true).unwrap();
    laps::mark("mesh_cache");
    let laps = laps::take();
    Opened {
        model: m,
        elems,
        laps,
        spans,
    }
}

/// Stage → phase of the report.
fn phase(stage: &str) -> &'static str {
    match stage {
        "parse" | "hash" => "parse",
        "index" | "i_rels" | "i_ddc" => "index",
        "views" | "mesh_cache" => "ui_ready",
        s if s.starts_with("c_") || s == "drop_plan" => "model",
        _ => "geometry",
    }
}

const PHASES: [&str; 5] = ["parse", "index", "geometry", "model", "ui_ready"];

/// Seconds per phase, in [`PHASES`] order, and the total; the whole trail goes to stderr
/// (written past the test harness capture, so it shows in the CI log).
fn report(name: &str, mb: f64, o: &Opened) -> ([f64; 5], f64) {
    use std::io::Write as _;
    let mut sums = [0.0; 5];
    for (s, dt) in &o.laps {
        let i = PHASES.iter().position(|p| *p == phase(s)).unwrap();
        sums[i] += dt;
    }
    let total: f64 = sums.iter().sum();
    let line = PHASES
        .iter()
        .zip(sums)
        .map(|(p, s)| format!("{p} {s:.2}"))
        .collect::<Vec<_>>()
        .join(" | ");
    let trail = o
        .laps
        .iter()
        .map(|(s, dt)| format!("{s} {dt:.2}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut sp: Vec<_> = o.spans.iter().filter(|p| p.ms >= 10.0).collect();
    sp.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    let sp = sp.iter().map(|p| format!("{} {:.2}x{}", p.name, p.ms / 1000.0, p.calls)).collect::<Vec<_>>().join(", ");
    let _ = writeln!(std::io::stderr(), "OPEN-TIME {name} commit spans: {sp}");
    let _ = writeln!(
        std::io::stderr(),
        "OPEN-TIME {name}: {mb:.1} MB, {} plan elements | {line} | total {total:.2} s\nOPEN-TIME {name} stages: {trail}",
        o.elems
    );
    (sums, total)
}

#[test]
fn open_time_of_big_files_per_stage_within_budget() {
    let t = Instant::now();
    let src = foreign(100_000);
    let gen = t.elapsed().as_secs_f64();
    let o = open("foreign100k", &src);
    let (sums, total) = report("foreign100k", src.len() as f64 / 1e6, &o);
    let rows = ["wall", "mesh", "comp"].map(|t| count(&o.model, t));
    // save as the app does (VACUUM INTO a sibling temp file, fsync, rename)
    let dst = std::env::temp_dir().join(format!("ddc-open-time-{}.ddc", std::process::id()));
    let t = Instant::now();
    o.model.snapshot_to(&dst).unwrap();
    let save = t.elapsed().as_secs_f64();
    let mb = ddc_model::fs::metadata(&dst).map_or(0.0, |m| m.len() as f64 / 1e6);
    let _ = ddc_model::fs::remove_file(&dst);
    {
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), "OPEN-TIME foreign100k save {save:.2} s, {mb:.1} MB");
    }
    {
        // timing probe, not for merging: Save and autosave of an existing project without the stamp
        let dir = std::env::temp_dir().join(format!("ddc-save-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (user, work) = (dir.join("user.ddc"), dir.join("work.ddc"));
        let t = Instant::now();
        o.model.save_project_to(&user, &mut |_, _| Ok(())).unwrap();
        let first = t.elapsed().as_secs_f64();
        Model::open(user.to_str().unwrap())
            .unwrap()
            .sql()
            .execute_batch("DELETE FROM meta WHERE key IN ('writer_stamp', 'finite_seal')")
            .unwrap();
        let m = ddc_model::open_project_copy(&user, &work, false, &mut |_, _| Ok(())).map_err(|_| "open").unwrap().model;
        let (mut save, mut auto) = (vec![], vec![]);
        for _ in 0..3 {
            let t = Instant::now();
            ddc_model::save_project_file(&work, &user, &mut |_, _| Ok(())).unwrap();
            save.push(t.elapsed().as_secs_f64());
            let t = Instant::now();
            ddc_model::autosave_file(&work, &user, 1).unwrap();
            auto.push(t.elapsed().as_secs_f64());
        }
        save.sort_by(f64::total_cmp);
        auto.sort_by(f64::total_cmp);
        use std::io::Write as _;
        let _ = writeln!(
            std::io::stderr(),
            "OPEN-TIME probe first-save {first:.2} s, existing-save {:.2} s, autosave {:.2} s",
            save[1], auto[1]
        );
        drop(m);
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(
        rows.iter().sum::<i64>() >= 100_000,
        "walls, meshes, components: {rows:?}"
    );
    drop((src, o));
    // regression guard, generous for a debug build on a shared runner (measured: model 23 s,
    // whole open 56 s; runners differ by a third); a release build is several times faster
    let (model_max, total_max) = if cfg!(debug_assertions) { (45.0, 150.0) } else { (10.0, 30.0) };
    assert!(
        sums[3] <= model_max,
        "100k products: model build took {:.1} s, budget {model_max} s",
        sums[3]
    );
    assert!(total <= total_max, "100k products: open took {total:.1} s, budget {total_max} s");

    let t = Instant::now();
    let src = round_trip(2_000);
    let gen2 = t.elapsed().as_secs_f64();
    let o = open("roundtrip2k", &src);
    report("roundtrip2k", src.len() as f64 / 1e6, &o);
    assert_eq!(count(&o.model, "wall"), 2_000);
    assert_eq!(count(&o.model, "opening"), 4_000);
    use std::io::Write as _;
    let _ = writeln!(
        std::io::stderr(),
        "OPEN-TIME fixtures generated in {gen:.2} s and {gen2:.2} s; foreign rows (wall, mesh, comp) {rows:?}"
    );
}

/// Import of a generated 100k-product file, save as `.ddc`, checksum check and reopen; one
/// `SPEED-BENCH` line for tools/speed_bench.py, which also reads the peak RSS of this process.
#[test]
#[ignore = "run by tools/speed_bench.py"]
fn speed_bench_big_ddc() {
    let src = foreign(100_000);
    let t = Instant::now();
    let o = open("speedbench", &src);
    let import = t.elapsed().as_secs_f64();
    drop(src);
    let dst = std::env::temp_dir().join(format!("ddc-speed-bench-{}.ddc", std::process::id()));
    let t = Instant::now();
    o.model.snapshot_to(&dst).unwrap();
    let save = t.elapsed().as_secs_f64();
    drop(o);
    let t = Instant::now();
    ddc_model::verify_file(&dst).unwrap();
    let verify = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let m = Model::open(dst.to_str().unwrap()).unwrap();
    let reopen = t.elapsed().as_secs_f64();
    assert!(count(&m, "wall") >= 25_000, "walls after reopen");
    drop(m);
    let _ = std::fs::remove_file(&dst);
    use std::io::Write as _;
    let _ = writeln!(
        std::io::stderr(),
        "SPEED-BENCH import_s={import:.4} save_s={save:.4} verify_s={verify:.4} reopen_s={reopen:.4}"
    );
}

/// A real file given by `DDC_OPEN_TIME_IFC`, stage by stage; such files are not in the tree.
#[test]
#[ignore = "needs DDC_OPEN_TIME_IFC"]
fn open_time_of_a_local_file_per_stage() {
    let p = std::env::var("DDC_OPEN_TIME_IFC").expect("DDC_OPEN_TIME_IFC");
    let p = std::path::Path::new(&p);
    // streamed from disk: a file of hundreds of MB, in any 8-bit encoding
    let mb = ddc_model::fs::metadata(p).unwrap().len() as f64 / 1e6;
    let o = open_path(p);
    report("local", mb, &o);
}

/// Leaf reads of planning `src` from disk, as the app streams it.
fn plan_reads(name: &str, src: &str) -> u64 {
    let p = std::env::temp_dir().join(format!("ddc-open-reads-{}-{name}.ifc", std::process::id()));
    ddc_model::fs::write(&p, src).unwrap();
    let opt = crate::ifc::StreamOptions {
        tolerant: true,
        ..Default::default()
    };
    let f = crate::ifc::StepFile::open_with(&p, &opt, None).unwrap();
    plan(&f).unwrap();
    let n = f.leaf_reads();
    drop(f);
    let _ = ddc_model::fs::remove_file(&p);
    n
}

#[test]
fn records_of_a_class_that_is_no_product_are_not_read_one_by_one() {
    // the class answers once: a big file's styles, quantities and curves are not decoded again
    let base = plan_reads("base", &foreign_with(200, 0));
    let more = plan_reads("more", &foreign_with(200, 20_000));
    assert!(base > 0, "the file is streamed");
    assert!(more - base < 100, "20000 colour records cost {} more leaf reads", more - base);
}

/// Real family texts of the repository (revolves, lofts, parameters), placed round-robin.
const FAMILIES: [&str; 13] = [
    include_str!("../../../../../../tests/shots/family-look/fam/bench.ddcf"),
    include_str!("../../../../../../tests/shots/family-look/fam/bollard.ddcf"),
    include_str!("../../../../../../tests/shots/family-look/fam/cabinet.ddcf"),
    include_str!("../../../../../../tests/shots/family-look/fam/floor_lamp.ddcf"),
    include_str!("../../../../../../tests/shots/family-look/fam/kettle.ddcf"),
    include_str!("../../../../../../tests/shots/family-look/fam/planter.ddcf"),
    include_str!("../../../../../../tests/shots/family-look/fam/stool.ddcf"),
    include_str!("../../../../../../tests/shots/family-look/fam/vase.ddcf"),
    include_str!("../../../../../../tests/shots/ops2/fam/bolt.ddcf"),
    include_str!("../../../../../../tests/shots/ops2/fam/bracket.ddcf"),
    include_str!("../../../../../../tests/shots/ops2/fam/fan.ddcf"),
    include_str!("../../../../../../tests/shots/ops2/fam/panel.ddcf"),
    include_str!("../../../../../../tests/shots/ops2/fam/plate.ddcf"),
];

/// Our own export of `units` groups: 2 extruded solids with properties, a void solid through
/// the group's wall, a family instance (real families, round-robin) and a wall with a door, as
/// a model written by the app holds them.
fn own_export(units: usize) -> String {
    use ddc_geom::{v2, V2};
    use ddc_model::{PropWrite, SolidForm, SolidFrame, SolidSection, SolidSpec};
    use rusqlite::types::Value as V;
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("W", &[LayerSpec { material: "masonry".into(), thickness: 0.2 }]).unwrap();
    let rect = |x: f64, y: f64, w: f64| -> Vec<V2> { vec![v2(x, y), v2(x + w, y), v2(x + w, y + 1.0), v2(x, y + 1.0)] };
    let mut bad: Vec<String> = vec![];
    m.with_derived_held(|m| {
        for k in 0..units {
            let (x, y) = ((k % 40) as f64 * 8.0, (k / 40) as f64 * 8.0);
            for (s, void) in [(0usize, false), (1, false), (2, true)] {
                let spec = SolidSpec {
                    level: l,
                    name: format!("s{k}_{s}"),
                    void,
                    material: "steel".into(),
                    ifc: None,
                    frame: SolidFrame::default(),
                    form: SolidForm::Extrusion {
                        profile: SolidSection::polygon(rect(x + s as f64 * 1.5, y + 4.6, 1.0)),
                        start: 0.0,
                        end: 2.0,
                    },
                };
                match m.add_solid(&spec) {
                    Ok(id) if !void => {
                        let vals = [format!("m{k}"), format!("n{s}")];
                        let sets: Vec<_> = ["Pset_Own.Mark", "Pset_Own.Note"]
                            .iter()
                            .zip(&vals)
                            .map(|(key, v)| PropWrite { kind: "solid", id, key, value: Some((V::Text(v.clone()), "")) })
                            .collect();
                        if let Err(e) = m.set_props(&sets) {
                            bad.push(format!("props: {e}"));
                        }
                    }
                    Ok(_) => {}
                    Err(e) => bad.push(format!("solid void={void}: {e}")),
                }
            }
            // every group has its own copy of a family, so every group has a body of its own
            let text = FAMILIES[k % FAMILIES.len()].replacen("family ", &format!("family G{k}x"), 1);
            let ct = match m.load_family(&text) {
                Ok(fam) => m.comp_types(fam).map(|t| t[0].0),
                Err(e) => Err(e),
            };
            match ct.and_then(|ct| m.add_component(&ddc_model::CompSpec::at(l, ct, x + 7.0, y + 3.0))) {
                Ok(_) => {}
                Err(e) => bad.push(format!("comp: {e}")),
            }
            match m.add_wall(&WallSpec { a: (x, y + 5.0), b: (x + 6.0, y + 5.0), level: l, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None }) {
                Ok(w) => {
                    if let Err(e) = m.add_opening(w, &OpeningSpec { along: 1.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() }) {
                        bad.push(format!("opening: {e}"));
                    }
                }
                Err(e) => bad.push(format!("wall: {e}")),
            }
        }
        Ok(())
    })
    .unwrap();
    bad.sort();
    bad.dedup();
    {
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), "OPEN-TIME fixture errors ({units} units): {:?}", &bad[..bad.len().min(6)]);
    }
    crate::ifc::export_ifc(&m).unwrap()
}

/// Open time of our own export at three sizes: the stage times must grow in step with the size.
#[test]
fn open_time_of_big_files_per_stage_own_export_scaling() {
    use std::io::Write as _;
    for units in [100usize, 200, 400] {
        let t = Instant::now();
        let src = own_export(units);
        let gen = t.elapsed().as_secs_f64();
        let name = format!("own{units}");
        let o = open(&name, &src);
        let _ = writeln!(std::io::stderr(), "OPEN-TIME {name} fixture {gen:.2} s");
        report(&name, src.len() as f64 / 1e6, &o);
    }
}
