// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Big IFC files: streaming open (chunked index, lazy decode, no whole-file copy), the plan
//! built in the caller's thread with progress and cancel, then one bulk transaction.
//! A cancelled or failed job leaves the model untouched: nothing is written before the
//! plan is complete, and the commit is a single transaction (rolled back on error).

use ddc_model::source::file::{FileStamp, Stat};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_model::Model;

use super::import::{plan_into, spool, ImportError, ImportReport, Plan};
use super::reader::{OpenError, StepFile, StreamOptions};
use crate::job::{Progress, CANCELLED};

fn open_err(e: OpenError) -> ImportError {
    match e {
        OpenError::Io(s) => ImportError::Io(s),
        OpenError::Step(e) => ImportError::Step(e),
        OpenError::Cancelled => ImportError::Io(CANCELLED.into()),
    }
}

fn io(e: std::io::Error) -> ImportError {
    ImportError::Io(e.to_string())
}

fn is_zip_file(path: &Path) -> Result<bool, ImportError> {
    use std::io::Read;
    let mut head = [0u8; 4];
    let mut f = ddc_model::fs::File::open(path).map_err(io)?;
    let n = f.read(&mut head).map_err(io)?;
    Ok(super::zip::is_zip(&head[..n]))
}

/// Inflated IFCZIP member, removed when dropped (the stream reads it from disk).
struct TempIfc(PathBuf);

impl Drop for TempIfc {
    fn drop(&mut self) {
        let _ = ddc_model::fs::remove_file(&self.0);
    }
}

fn unzip_to_temp(path: &Path) -> Result<TempIfc, ImportError> {
    let bytes = ddc_model::fs::read(path).map_err(io)?;
    let member = super::zip::ifc_member(&bytes).map_err(ImportError::Io)?;
    drop(bytes);
    let nanos = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let t = TempIfc(
        ddc_model::temp_dir().join(format!("ddc-ifczip-{}-{nanos}.ifc", ddc_model::process_id())),
    );
    ddc_model::fs::write(&t.0, &member).map_err(io)?;
    Ok(t)
}

/// Reads and plans `path`, `.ifc` or IFCZIP (safe to run on a worker thread), tolerant like
/// [`super::plan_bytes`]: damaged references become report warnings. Stages: read 0–45 %,
/// plan 45–90 %.
pub fn plan_file(path: &Path, ctl: &Arc<Progress>) -> Result<Plan, ImportError> {
    let size = ddc_model::fs::metadata(path).map_err(io)?.len();
    if !crate::mem_guard::admit(ctl, crate::mem_guard::ifc_need(size, is_zip_file(path)?)) {
        return Err(why(ctl, ImportError::Io(CANCELLED.into())));
    }
    let _guard = crate::mem_guard::MemoryGuard::watch(ctl);
    read_and_plan(path, ctl).map_err(|e| why(ctl, e))
}

/// A stop of the memory guard reads as such, not as a cancel.
fn why(ctl: &Progress, e: ImportError) -> ImportError {
    match ctl.shortfall() {
        Some((need, free)) => ImportError::Io(format!(
            "the import needs about {need} MB of free memory, {free} MB is free; the project is unchanged"
        )),
        None if ctl.out_of_memory() => ImportError::Io(
            "import stopped: free memory ran low; the project is unchanged".into(),
        ),
        None => e,
    }
}

/// Decode caches in proportion to the file: the full set costs a small file more memory than
/// its own text.
fn stream_options(size: u64) -> StreamOptions {
    let full = StreamOptions::default();
    let pages = (size / (8 * full.page as u64)).clamp(8, full.pages as u64) as usize;
    let leaves = (size / 16).clamp(2 << 20, full.leaves as u64) as usize;
    StreamOptions { pages, leaves, tolerant: true, ..full }
}

fn read_and_plan(path: &Path, ctl: &Arc<Progress>) -> Result<Plan, ImportError> {
    let before = ddc_model::source::file::stat_of(path).ok();
    ctl.phase("job.stage.read", 0.0, 0.45);
    let tmp = if is_zip_file(path)? {
        Some(unzip_to_temp(path)?)
    } else {
        None
    };
    let src = tmp.as_ref().map_or(path, |t| t.0.as_path());
    let opt = stream_options(ddc_model::fs::metadata(src).map_err(io)?.len());
    let f = StepFile::open_with(src, &opt, Some(ctl.clone())).map_err(open_err)?;
    crate::ifc::laps::mark("parse");
    ctl.phase("job.stage.plan", 0.45, 0.9);
    ctl.set_total(f.len() as u64);
    // meshes stream to a disk spool while the rest is planned: the plan stays small. The browser
    // has no temp folder and no threads (both panic there), so its plan holds the geometry.
    let mut sink = if cfg!(target_arch = "wasm32") {
        None
    } else {
        Some(spool::Sink::new(spool_budget()).map_err(io)?)
    };
    let pl = plan_into(&f, sink.as_mut());
    // a cancelled decode returns no entity; whatever the planner made of that is dropped
    if ctl.is_cancelled() {
        return Err(ImportError::Io(CANCELLED.into()));
    }
    if f.decode_failures() > 0 {
        return Err(ImportError::Io(format!(
            "{}: changed on disk while importing",
            path.display()
        )));
    }
    let mut pl = pl?;
    drop(f);
    let mut head = [0u8; 4096];
    let got = std::fs::File::open(src).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).unwrap_or(0);
    pl.ours = super::import::written_here(&head[..got]);
    if let Some(s) = sink {
        pl.spool = Some(Arc::new(s.finish().map_err(io)?));
    }
    crate::ifc::laps::mark("spool");
    // identity by content: hashed here, on the worker, not in the commit
    pl.file = super::import::IfcFile::read(path, &|| ctl.is_cancelled());
    if let (Some(f), Some(b)) = (pl.file.as_mut(), before) {
        keep_as_read(&mut f.stamp, b, path);
    }
    crate::ifc::laps::mark("hash");
    Ok(pl)
}

/// A file edited while it was read keeps the stat from before the read (the watcher hashes it
/// again) and a hash no file has (an empty one would be adopted): it reads as changed.
fn keep_as_read(s: &mut FileStamp, before: Stat, path: &Path) {
    if s.stat != before {
        s.stat = before;
        s.hash = format!("moved:{}:{}", before.mtime, path.display());
    }
}

/// Bytes of mesh geometry allowed in memory between planner and spool writer: the model's
/// bulk cache budget (set from free RAM by the app), else 64 MiB.
fn spool_budget() -> u64 {
    match ddc_model::Model::bulk_cache_budget() {
        0 => 64 << 20,
        b => b,
    }
}

/// Writes a plan as one undo step inside one transaction with bulk-load pragmas; edits of a
/// re-import are snapshotted, as in [`super::import_ifc`]. Returns the completed report.
pub fn commit_plan(model: &mut Model, pl: &Plan) -> Result<ImportReport, ImportError> {
    commit_plan_with(model, pl, ddc_model::source::Policy::default())
}

/// [`commit_plan`] with a merge policy (removed elements, mass-change guard).
pub fn commit_plan_with(
    model: &mut Model,
    pl: &Plan,
    policy: ddc_model::source::Policy,
) -> Result<ImportReport, ImportError> {
    commit_policy_ctl(model, pl, policy, None)
}

/// What a re-import of a plan would delete.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gone {
    /// `(table, id)` of the imported elements the file no longer has and nobody changed here.
    pub elements: Vec<(String, i64)>,
    /// Gone from the file but changed here: they stay, as conflicts.
    pub kept_edited: usize,
}

/// Runs the re-import of `pl` with deletion on and rolls it all back: `model` is unchanged.
/// Fails as the commit would, the mass-change refusal included.
pub fn gone_by(model: &mut Model, pl: &Plan) -> Result<Gone, ImportError> {
    const DRY: &str = "dry run";
    let policy = ddc_model::source::Policy { delete_removed: true, allow_mass_change: false };
    let mut found = None;
    let run = model.batch_walls_edit_bulk::<()>("wall_import_ifc", |db, snaps| {
        let lives = |kind: &str, id: i64| -> Result<bool, ddc_model::Error> {
            Ok(db.query_row(&format!("SELECT count(*) FROM \"{kind}\" WHERE id=?1"), [id], |r| r.get::<_, i64>(0))? > 0)
        };
        let edited = || -> Result<i64, ddc_model::Error> {
            Ok(db.query_row("SELECT count(*) FROM src_conflict WHERE field='*'", [], |r| r.get(0))?)
        };
        let mut before: Vec<(String, String, String, i64)> = vec![];
        {
            let mut st = db.prepare("SELECT source, guid, kind, ref FROM ext_ref")?;
            for row in st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))? {
                let row: (String, String, String, i64) = row?;
                if ddc_model::source::DELETABLE.contains(&row.2.as_str()) && lives(&row.2, row.3)? {
                    before.push(row);
                }
            }
        }
        let conflicts = edited()?;
        super::import::commit_with_ctl(db, snaps, pl, policy, None)?;
        let mut gone = Gone { elements: vec![], kept_edited: (edited()? - conflicts).max(0) as usize };
        let mut still = db.prepare("SELECT count(*) FROM ext_ref WHERE source=?1 AND guid=?2")?;
        for (source, guid, kind, id) in before {
            let linked: i64 = still.query_row([&source, &guid], |r| r.get(0))?;
            if linked == 0 && !lives(&kind, id)? {
                gone.elements.push((kind, id));
            }
        }
        found = Some(gone);
        Err(ddc_model::Error::Invalid(DRY.into()))
    });
    match (found, run) {
        (Some(g), _) => Ok(g),
        (None, Err(e)) => Err(ImportError::Model(e.to_string())),
        (None, Ok(())) => Ok(Gone::default()),
    }
}

/// [`commit_plan`] counting written elements (N of the plan's) with their category on `ctl`;
/// a cancel rolls the whole commit back.
pub fn commit_plan_ctl(
    model: &mut Model,
    pl: &Plan,
    ctl: &Arc<Progress>,
) -> Result<ImportReport, ImportError> {
    let _guard = crate::mem_guard::MemoryGuard::watch(ctl);
    if ctl.is_cancelled() {
        return Err(why(ctl, ImportError::Io(CANCELLED.into())));
    }
    // a stop that comes after the commit must not report an unchanged project
    commit_policy_ctl(model, pl, ddc_model::source::Policy::default(), Some(ctl))
        .map_err(|e| why(ctl, e))
}

fn commit_policy_ctl(
    model: &mut Model,
    pl: &Plan,
    policy: ddc_model::source::Policy,
    ctl: Option<&Arc<Progress>>,
) -> Result<ImportReport, ImportError> {
    super::import::around(model, pl, |model| commit_batch(model, pl, policy, ctl))
}

fn commit_batch(
    model: &mut Model,
    pl: &Plan,
    policy: ddc_model::source::Policy,
    ctl: Option<&Arc<Progress>>,
) -> Result<ImportReport, ImportError> {
    let run = |model: &mut Model| {
        model.batch_walls_edit_bulk("wall_import_ifc", |db, snaps| {
            let sync = super::import::commit_with_ctl(db, snaps, pl, policy, ctl.map(|c| &**c))?;
            super::import::apply_project_info(db, snaps, pl)?;
            Ok(sync)
        })
    };
    // after the last element the model derives its tables (component bodies and more): that
    // stretch counts what it has built, and a cancel stops it
    let lang = super::import::report_lang(model);
    let done = crate::words::saying_in(&lang, || match ctl {
        Some(c) => {
            let tell = c.clone();
            let tick: ddc_model::TickFn = Arc::new(move |kind, done, total| {
                if kind == "comp" {
                    if done == 0 {
                        let (lo, hi) = tell.span();
                        tell.phase("job.stage.kernel", lo + (hi - lo) * 0.9, hi);
                        tell.set_detail("job.kind.comp");
                    }
                    tell.set_total(total);
                    tell.set(done);
                }
            });
            ddc_model::with_ticks(tick, || ddc_geom::cancel::scope(&c.token(), || run(model)))
        }
        None => run(model),
    });
    let sync = done.map_err(|e| ImportError::Model(e.to_string()))?;
    crate::ifc::laps::mark("c_tx_undo");
    let mut rep = pl.report.clone();
    sync.fill(&mut rep);
    Ok(rep)
}

/// [`plan_file`] then [`commit_plan`] (commit stage 90–100 %), under the memory guard.
pub fn import_ifc_path_ctl(
    model: &mut Model,
    path: &Path,
    ctl: &Arc<Progress>,
) -> Result<ImportReport, ImportError> {
    import_path_with(model, path, ddc_model::source::Policy::default(), ctl)
}

pub(super) fn import_path_with(
    model: &mut Model,
    path: &Path,
    policy: ddc_model::source::Policy,
    ctl: &Arc<Progress>,
) -> Result<ImportReport, ImportError> {
    let lang = super::import::report_lang(model);
    let pl = crate::words::saying_in(&lang, || plan_file(path, ctl))?;
    ctl.phase("job.stage.commit", 0.9, 1.0);
    let _guard = crate::mem_guard::MemoryGuard::watch(ctl);
    if ctl.is_cancelled() {
        return Err(why(ctl, ImportError::Io(CANCELLED.into())));
    }
    let rep = commit_policy_ctl(model, &pl, policy, Some(ctl)).map_err(|e| why(ctl, e))?;
    ctl.finish();
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ifc::{export_ifc, import_ifc};
    use ddc_model::{LayerSpec, WallSpec};
    use super::spool;

    #[test]
    fn the_decode_caches_follow_the_file_size() {
        let of = |mib: u64| {
            let o = stream_options(mib << 20);
            assert!(o.tolerant);
            (o.pages, o.leaves >> 20)
        };
        assert_eq!(of(1), (8, 2));
        assert_eq!(of(29), (8, 2));
        assert_eq!(of(128), (16, 8));
        assert_eq!(of(4096), (64, 16));
    }

    fn source() -> Model {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "masonry".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        for k in 0..8 {
            let y = k as f64 * 3.0;
            m.add_wall(&WallSpec {
                a: (0.0, y),
                b: (6.0, y),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        }
        m
    }

    fn count(m: &Model, t: &str) -> i64 {
        m.sql()
            .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn streamed_import_matches_in_memory_import() {
        let text = export_ifc(&source()).unwrap();
        let p = std::env::temp_dir().join(format!("ddc-g3-{}-big.ifc", std::process::id()));
        ddc_model::fs::write(&p, &text).unwrap();
        let mut a = Model::open(":memory:").unwrap();
        let ra = import_ifc(&mut a, text.as_bytes()).unwrap();
        let mut b = Model::open(":memory:").unwrap();
        let ctl = Progress::new();
        let rb = import_ifc_path_ctl(&mut b, &p, &ctl).unwrap();
        assert_eq!(ra, rb);
        assert_eq!(count(&a, "wall"), count(&b, "wall"));
        assert_eq!(count(&b, "wall"), 8);
        assert!((ctl.fraction() - 1.0).abs() < 1e-6);
        b.undo().unwrap();
        assert_eq!(count(&b, "wall"), 0, "one undo step");
        let _ = ddc_model::fs::remove_file(&p);
    }

    #[test]
    fn every_ifc_stage_reports_real_counts_in_order() {
        let text = export_ifc(&source()).unwrap();
        let p = std::env::temp_dir().join(format!("ddc-imp1-{}-stages.ifc", std::process::id()));
        ddc_model::fs::write(&p, &text).unwrap();
        let ctl = Progress::new();
        let pl = plan_file(&p, &ctl).unwrap();
        assert_eq!(ctl.trail(), vec!["job.stage.read", "job.stage.plan"]);
        let (d, t) = ctl.counts();
        assert!(t > 0 && d <= t, "entities decoded {d} of {t}");
        let before = ctl.fraction();
        ctl.phase("job.stage.commit", 0.9, 1.0);
        let mut m = Model::open(":memory:").unwrap();
        commit_plan_ctl(&mut m, &pl, &ctl).unwrap();
        let (d, t) = ctl.counts();
        assert_eq!(t, pl.elems.len() as u64);
        assert!(d >= 8 && d <= t, "walls counted: {d} of {t}");
        assert!(ctl.fraction() >= before);
        ctl.finish();
        assert!((ctl.fraction() - 1.0).abs() < 1e-6);
        assert_eq!(
            ctl.trail(),
            vec!["job.stage.read", "job.stage.plan", "job.stage.commit"]
        );
        let _ = ddc_model::fs::remove_file(&p);
    }

    /// After the last element the model builds the component bodies; that stretch has its own
    /// stage and counts them (it was a bar stuck at the end of the commit).
    #[test]
    fn the_derive_stretch_names_itself_and_counts_the_bodies() {
        let mut m = source();
        let l = m.add_level("Top", 9.0).unwrap();
        let mut def = String::from("family Counted\ncategory generic\nhost none\nparam Size length type 100mm\n");
        for t in 0..6 {
            def.push_str(&format!("type \"T{t}\" Size={}mm\n", 100 + t));
        }
        def.push_str("extrude Body rect(-Size, -Size, Size, Size) z(0, Size)\n");
        let fam = m.load_family(&def).unwrap();
        for (k, t) in m.comp_types(fam).unwrap().iter().enumerate() {
            m.add_component(&ddc_model::CompSpec::at(l, t.0, k as f64 * 2.0, 0.0)).unwrap();
        }
        let text = export_ifc(&m).unwrap();
        let p = std::env::temp_dir().join(format!("ddc-imp1-{}-bodies.ifc", std::process::id()));
        ddc_model::fs::write(&p, &text).unwrap();
        let ctl = Progress::new();
        let pl = plan_file(&p, &ctl).unwrap();
        ctl.phase("job.stage.commit", 0.9, 1.0);
        let mut b = Model::open(":memory:").unwrap();
        commit_plan_ctl(&mut b, &pl, &ctl).unwrap();
        assert_eq!(
            ctl.trail(),
            vec!["job.stage.read", "job.stage.plan", "job.stage.commit", "job.stage.kernel"]
        );
        assert_eq!(ctl.counts(), (6, 6), "six types, six bodies");
        let _ = ddc_model::fs::remove_file(&p);
    }

    #[test]
    fn a_cancel_during_the_commit_rolls_everything_back() {
        let text = export_ifc(&source()).unwrap();
        let p = std::env::temp_dir().join(format!("ddc-imp1-{}-cc.ifc", std::process::id()));
        ddc_model::fs::write(&p, &text).unwrap();
        let ctl = Progress::new();
        let pl = plan_file(&p, &ctl).unwrap();
        let mut m = Model::open(":memory:").unwrap();
        let head = m.change_head();
        ctl.cancel();
        let e = commit_plan_ctl(&mut m, &pl, &ctl).unwrap_err();
        assert!(e.to_string().contains(CANCELLED), "{e}");
        assert_eq!(count(&m, "wall"), 0);
        assert_eq!(count(&m, "level"), 0);
        assert_eq!(m.change_head(), head, "no change recorded");
        let _ = ddc_model::fs::remove_file(&p);
    }

    #[test]
    fn cancelled_import_leaves_the_model_untouched() {
        let text = export_ifc(&source()).unwrap();
        let p = std::env::temp_dir().join(format!("ddc-g3-{}-cancel.ifc", std::process::id()));
        ddc_model::fs::write(&p, &text).unwrap();
        let mut m = Model::open(":memory:").unwrap();
        let ctl = Progress::new();
        ctl.cancel();
        let e = import_ifc_path_ctl(&mut m, &p, &ctl).unwrap_err();
        assert!(e.to_string().contains(CANCELLED), "{e}");
        assert_eq!(count(&m, "wall"), 0);
        assert_eq!(count(&m, "level"), 0);
        let _ = ddc_model::fs::remove_file(&p);
    }

    #[test]
    fn reimport_on_the_big_path_is_one_undo_step() {
        let text = export_ifc(&source()).unwrap();
        let p = std::env::temp_dir().join(format!("ddc-g3-{}-re.ifc", std::process::id()));
        ddc_model::fs::write(&p, &text).unwrap();
        let mut a = Model::open(":memory:").unwrap();
        import_ifc(&mut a, text.as_bytes()).unwrap();
        let ra = import_ifc(&mut a, text.as_bytes()).unwrap();
        let mut b = Model::open(":memory:").unwrap();
        import_ifc_path_ctl(&mut b, &p, &Progress::new()).unwrap();
        let rb = import_ifc_path_ctl(&mut b, &p, &Progress::new()).unwrap();
        assert_eq!(ra, rb, "re-import report as on the normal path");
        assert_eq!(count(&b, "wall"), 8);
        b.undo().unwrap();
        assert_eq!(
            count(&b, "wall"),
            8,
            "undo of the re-import keeps the first import"
        );
        b.undo().unwrap();
        assert_eq!(count(&b, "wall"), 0);
        let _ = ddc_model::fs::remove_file(&p);
    }

    #[test]
    fn damaged_file_imports_with_warnings_like_the_normal_path() {
        let text = export_ifc(&source()).unwrap();
        let cut = text.rfind("ENDSEC;").unwrap();
        let bad = format!(
            "{}#999999=IFCPROPERTYSET('x',$,'P',$,(#888888));
{}",
            &text[..cut],
            &text[cut..]
        );
        let p = std::env::temp_dir().join(format!("ddc-g3-{}-bad.ifc", std::process::id()));
        ddc_model::fs::write(&p, &bad).unwrap();
        let mut a = Model::open(":memory:").unwrap();
        let ra = import_ifc(&mut a, bad.as_bytes()).unwrap();
        assert!(!ra.warnings.is_empty());
        let mut b = Model::open(":memory:").unwrap();
        let rb = import_ifc_path_ctl(&mut b, &p, &Progress::new()).unwrap();
        assert_eq!(ra, rb);
        let _ = ddc_model::fs::remove_file(&p);
    }

    #[test]
    fn an_import_that_would_exhaust_memory_stops_and_changes_nothing() {
        let file = mesh_file(20, "starved");
        let mut m = Model::open(":memory:").unwrap();
        let before = count(&m, "mesh");
        let ctl = Progress::new();
        // no machine has this much free: the smallest possible budget
        ctl.set_memory_floor(u64::MAX);
        let r = import_ifc_path_ctl(&mut m, &file, &ctl);
        assert!(r.is_err(), "the import went through");
        assert!(ctl.out_of_memory());
        assert_eq!(count(&m, "mesh"), before);
        let ctl = Progress::new();
        import_ifc_path_ctl(&mut m, &file, &ctl).unwrap();
        assert!(!ctl.out_of_memory() && count(&m, "mesh") > before);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_file_edited_while_it_was_read_reads_as_changed() {
        use ddc_model::source::file::{judge, needs_hash, SourceFile, Verdict};
        let before = Stat { size: 10, mtime: 1_000 };
        let after = Stat { size: 12, mtime: 2_000 };
        let mut s = FileStamp { hash: "new".into(), stat: after };
        keep_as_read(&mut s, before, Path::new("a.ifc"));
        let stored = SourceFile {
            content_hash: s.hash,
            size: s.stat.size,
            mtime: s.stat.mtime,
            imported_at: 5,
            ..Default::default()
        };
        assert!(needs_hash(&stored, &after));
        assert_eq!(judge(&stored, "new", after.mtime), Verdict::Changed);
    }

    #[test]
    fn every_path_import_is_refused_without_the_memory_and_changes_nothing() {
        let file = mesh_file(5, "refused");
        let mut m = Model::open(":memory:").unwrap();
        let before = count(&m, "mesh");
        // the entry the command line, the assistant, links and re-imports go through
        let r = crate::mem_guard::with_floor(u64::MAX, || {
            crate::ifc::import_ifc_path(&mut m, &file)
        });
        let e = r.expect_err("the import went through").to_string();
        assert!(e.contains("MB of free memory") && e.contains("MB is free"), "{e}");
        assert_eq!(count(&m, "mesh"), before);
        crate::ifc::import_ifc_path(&mut m, &file).unwrap();
        assert!(count(&m, "mesh") > before);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_callers_cancel_switch_stops_the_import() {
        let file = mesh_file(5, "switched");
        let mut m = Model::open(":memory:").unwrap();
        let off = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let ctl = Progress::watching(off);
        assert!(import_ifc_path_ctl(&mut m, &file, &ctl).is_err());
        assert_eq!(count(&m, "mesh"), 0);
        assert!(!ctl.out_of_memory());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn ifczip_goes_through_the_stream_and_leaves_no_temp() {
        use std::io::Write;
        let text = export_ifc(&source()).unwrap();
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        w.start_file("model.ifc", o).unwrap();
        w.write_all(text.as_bytes()).unwrap();
        let z = w.finish().unwrap().into_inner();
        let p = std::env::temp_dir().join(format!("ddc-g3-{}-z.ifczip", std::process::id()));
        ddc_model::fs::write(&p, &z).unwrap();
        let mut a = Model::open(":memory:").unwrap();
        let ra = import_ifc(&mut a, &z).unwrap();
        let mut b = Model::open(":memory:").unwrap();
        let rb = import_ifc_path_ctl(&mut b, &p, &Progress::new()).unwrap();
        assert_eq!(ra, rb);
        assert_eq!(count(&b, "wall"), 8);
        let _ = ddc_model::fs::remove_file(&p);
    }

    fn rows(m: &Model, sql: &str) -> Vec<Vec<rusqlite::types::Value>> {
        let mut st = m.sql().prepare(sql).unwrap();
        let n = st.column_count();
        st.query_map([], |r| (0..n).map(|i| r.get(i)).collect())
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// Everything an import writes that the two paths could differ in.
    fn same_model(a: &Model, b: &Model, what: &str) {
        for t in ["level", "wall", "slab", "room", "comp", "col", "beam", "mep_run", "solid"] {
            assert_eq!(count(a, t), count(b, t), "{what}: {t}");
        }
        let q = "SELECT level,category,name,positions,indices FROM mesh ORDER BY id";
        assert_eq!(rows(a, q), rows(b, q), "{what}: mesh rows");
        let q = "SELECT guid,kind FROM ext_ref ORDER BY guid,kind";
        assert_eq!(rows(a, q), rows(b, q), "{what}: links");
    }

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ifc_samples").join(name)
    }

    #[test]
    fn streamed_meshes_give_the_same_model_on_every_fixture() {
        let mut spooled = 0;
        for name in [
            "building-architecture.ifc",
            "building-hvac.ifc",
            "style_a_ifc4.ifc",
            "style_b_ifc2x3.ifc",
            "wall-with-opening-and-window.ifc",
        ] {
            let p = sample(name);
            let bytes = std::fs::read(&p).unwrap();
            let mut a = Model::open(":memory:").unwrap();
            let ra = import_ifc(&mut a, &bytes).unwrap();
            let ctl = Progress::new();
            let pl = plan_file(&p, &ctl).unwrap();
            assert!(pl.meshes.iter().all(|m| m.spooled.is_some() && m.positions.is_empty()));
            spooled += pl.meshes.len();
            let mut b = Model::open(":memory:").unwrap();
            let rb = commit_plan(&mut b, &pl).unwrap();
            assert_eq!(ra, rb, "{name}: report");
            same_model(&a, &b, name);
            b.undo().unwrap();
            assert_eq!(count(&b, "mesh"), 0, "{name}: one undo step");
        }
        assert!(spooled > 0, "no fixture streamed a mesh");
    }

    /// `n` generic meshes of 200 triangles each, exported to an IFC file.
    fn mesh_file(n: usize, tag: &str) -> PathBuf {
        use ddc_geom::math::v3;
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        for k in 0..n {
            let x = (k % 100) as f64 * 2.0;
            let y = (k / 100) as f64 * 2.0;
            let mut g = ddc_geom::mesh::Mesh::default();
            for j in 0..101u32 {
                let a = f64::from(j) * 0.0628;
                g.positions.push(v3(x + a.cos(), y + a.sin(), 0.0));
                g.positions.push(v3(x + a.cos(), y + a.sin(), 1.0));
            }
            for j in 0..100u32 {
                g.triangles.push([2 * j, 2 * j + 2, 2 * j + 1]);
                g.triangles.push([2 * j + 1, 2 * j + 2, 2 * j + 3]);
                g.face_of.extend([j, j]);
            }
            m.add_mesh(Some(l), "Proxy", &format!("m{k}"), &g).unwrap();
        }
        let p = std::env::temp_dir().join(format!("ddc-stream-{}-{tag}.ifc", std::process::id()));
        std::fs::write(&p, export_ifc(&m).unwrap()).unwrap();
        p
    }

    #[test]
    fn geometry_held_in_memory_does_not_grow_with_the_file() {
        let budget = ddc_model::Model::bulk_cache_budget();
        ddc_model::Model::set_bulk_cache_budget(16 << 20);
        let mut peaks = vec![];
        for (n, tag) in [(1500, "x1"), (3000, "x2"), (6000, "x4")] {
            let p = mesh_file(n, tag);
            let pl = plan_file(&p, &Progress::new()).unwrap();
            assert_eq!(pl.meshes.len(), n, "{tag}");
            // the plan itself keeps no geometry
            assert!(pl.meshes.iter().all(|m| m.positions.is_empty() && m.indices.is_empty()));
            peaks.push(pl.spool.as_ref().unwrap().peak_bytes());
            let _ = std::fs::remove_file(&p);
        }
        ddc_model::Model::set_bulk_cache_budget(budget);
        let (one, two, four) = (peaks[0] as f64, peaks[1] as f64, peaks[2] as f64);
        assert!(two <= one * 1.3 && four <= one * 1.3, "peaks {peaks:?}");
        // 6000 meshes are ~29 MB of geometry; held at once: the batch-and-queue bound
        assert!(peaks[2] <= 4 * spool::sizing(16 << 20).0, "{peaks:?}");
    }

    /// Work, not time (a shared runner's clock says nothing): the streamed path runs the stages of
    /// the whole plan once each, writes every mesh row once in large writes and reads it once.
    #[test]
    fn streamed_import_does_no_more_work_than_the_whole_plan() {
        use crate::ifc::laps;
        let n = 6000;
        let p = mesh_file(n, "work");
        let f = StepFile::open_with(&p, &StreamOptions { tolerant: true, ..Default::default() }, None)
            .unwrap();
        let names = |v: Vec<(&'static str, f64)>| v.into_iter().map(|s| s.0).collect::<Vec<_>>();
        laps::start();
        let pl = super::super::import::plan(&f).unwrap();
        let mut want = names(laps::take());
        want.insert(0, "parse");
        want.extend(["spool", "hash"]);
        let mut a = Model::open(":memory:").unwrap();
        commit_plan(&mut a, &pl).unwrap();

        laps::start();
        let pl = plan_file(&p, &Progress::new()).unwrap();
        assert_eq!(names(laps::take()), want, "a stage ran twice or an extra one ran");
        let mut b = Model::open(":memory:").unwrap();
        commit_plan(&mut b, &pl).unwrap();
        let _ = std::fs::remove_file(&p);
        same_model(&a, &b, "6000 meshes");

        let q = "SELECT sum(length(positions) + length(indices)) FROM mesh";
        let total: i64 = b.sql().query_row(q, [], |r| r.get(0)).unwrap();
        let (writes, reads, read_bytes) = pl.spool.as_ref().unwrap().work();
        assert_eq!(reads, n, "one read per mesh");
        assert_eq!(read_bytes, total as u64, "every byte once");
        // buffered in 1 MiB: a flush per mesh would be 6000 writes
        assert!(writes >= 1 && writes as i64 <= total / (512 << 10) + 2, "{writes} writes for {total} bytes");
    }
}
