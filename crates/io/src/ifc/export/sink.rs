// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Streaming export: entity lines go to an `io::Write` as they are made, so the file's size is not
//! held in memory, and the first write error stops the job. Also what was and was not exported.

use std::collections::{BTreeMap, HashMap, HashSet};
use ddc_model::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_model::Model;
use sha2::{Digest, Sha256};

use super::guids::{ext_kind, Guids};
use super::run;
use crate::ifc::plan_file;
use crate::ifc::reader::{OpenError, StepFile, StreamOptions};
use crate::ifc::schema_spec::IfcSchema;
use crate::ifc::step::{check_step_file, header, Step, EPOCH_STAMP, TRAILER};
use crate::job::{Progress, CANCELLED};

/// Destination of a streaming [`Step`]. `add` has no error path, so an error is kept here, later
/// lines are dropped, and the exporter stops at its next [`Step::alive`].
pub(crate) struct Sink {
    out: BufWriter<Box<dyn Write>>,
    err: Option<String>,
    ctl: Option<Arc<Progress>>,
    bytes: u64,
    /// First entity per quoted GlobalId, which [`Step::find_rooted`] would otherwise scan for.
    rooted: HashMap<[u8; 24], u32>,
}

impl Sink {
    pub(crate) fn new(out: Box<dyn Write>, file_name: &str, ctl: Option<Arc<Progress>>) -> Self {
        let mut s = Self {
            out: BufWriter::with_capacity(1 << 20, out),
            err: None,
            ctl,
            bytes: 0,
            rooted: HashMap::new(),
        };
        s.raw(&header(file_name, IfcSchema::Ifc4x3, EPOCH_STAMP));
        s
    }

    fn raw(&mut self, text: &str) {
        if self.err.is_some() {
            return;
        }
        match self.out.write_all(text.as_bytes()) {
            Ok(()) => self.bytes += text.len() as u64,
            Err(e) => self.err = Some(e.to_string()),
        }
    }

    pub(crate) fn line(&mut self, n: u32, first: Option<&str>, line: &str) {
        if let Some(c) = &self.ctl {
            if self.err.is_none() && c.is_cancelled() {
                self.err = Some(CANCELLED.into());
            }
            c.add(1);
        }
        if let Some(f) = first.filter(|f| f.starts_with('\'')).and_then(|f| <[u8; 24]>::try_from(f.as_bytes()).ok()) {
            self.rooted.entry(f).or_insert(n);
        }
        self.raw(line);
        self.raw("\n");
    }

    pub(crate) fn find_rooted(&self, guids: &HashSet<String>) -> HashMap<String, u32> {
        guids
            .iter()
            .filter_map(|g| {
                let k = <[u8; 24]>::try_from(g.as_bytes()).ok()?;
                self.rooted.get(&k).map(|n| (g.clone(), *n))
            })
            .collect()
    }

    pub(crate) fn stopped(&self) -> Option<&str> {
        self.err.as_deref()
    }

    /// Writes the end marker and flushes; any earlier error comes back here.
    fn finish(mut self) -> Result<u64, String> {
        self.raw(TRAILER);
        if let Some(e) = self.err.take() {
            return Err(e);
        }
        self.out.flush().map_err(|e| e.to_string())?;
        Ok(self.bytes)
    }
}

/// Model table of an element kind -> kinds the exporter gives its rows. Used only to report: a
/// table here with rows but no matching export is listed as not written.
const TRACKED: &[(&str, &[&str])] = &[
    ("wall", &["wall"]),
    ("opening", &["opening", "door", "window"]),
    ("slab", &["slab"]),
    ("room", &["space"]),
    ("curtain_wall", &["curtain"]),
    ("grid", &["grid"]),
    ("comp", &["comp"]),
    ("ceiling", &["ceiling"]),
    ("roof", &["roof"]),
    ("mesh", &["mesh"]),
    ("col", &["col"]),
    ("beam", &["beam"]),
    ("mep_run", &["mep-run"]),
    ("ramp", &["ramp"]),
    ("solid", &["solid"]),
    ("zone", &["zone"]),
    ("toposolid", &["toposolid"]),
    ("topo_pad", &["pad"]),
    ("skylight", &["skylight"]),
    ("soffit", &["soffit"]),
    ("sweep", &["sweep"]),
    ("rebar_set", &["rebar"]),
    ("iso_footing", &["iso_footing", "g6/footing"]),
    ("strip_footing", &["strip_footing", "g6/strip_footing"]),
    ("raft", &["g6/raft"]),
    ("brace", &["g6/brace"]),
    ("truss", &["g6/truss"]),
    ("beam_system", &["g6/beam_system"]),
    ("stair", &["stair"]),
    ("railing", &["railing"]),
    ("mass", &["mass"]),
];

/// Tables whose rows reach the file as generic proxies, not as their own class.
const PROXY: [&str; 3] = ["mesh", "solid", "mass"];

/// Tables whose rows reach the file but are not counted in [`ExportStats`].
const UNCOUNTED: &[(&str, &[&str])] = &[
    ("freeform", &["freeform"]),
    ("shell_elem", &["shell-roof", "shell-slab"]),
    ("gridshell", &["g6/gridshell"]),
];

/// The entities that stand for each row, by GlobalId: what a reader of the file sees of it.
pub(super) fn row_guids(model: &Model, g: &Guids) -> Result<super::RowGuids, String> {
    let table: HashMap<&str, &str> =
        TRACKED.iter().chain(UNCOUNTED).flat_map(|(t, kinds)| kinds.iter().map(move |k| (*k, *t))).collect();
    let mut out = super::RowGuids::new();
    let mut put = |table: &str, id: i64, guid: &str| out.entry((table.to_string(), id)).or_default().push(guid.to_string());
    for (kind, id, guid) in g.issued() {
        let Some((kind, id)) = normal_kind(kind, id) else { continue };
        // one wall, and one footing under it, for all the pieces of a spline wall
        if matches!(kind.as_str(), "wall_spline" | "g6/strip_footing_spline") {
            for wall in model.spline_wall_pieces(id).map_err(|e| e.to_string())? {
                if kind == "wall_spline" {
                    put("wall", wall, guid);
                    continue;
                }
                let e = |e: rusqlite::Error| format!("db: {e}");
                let mut st = model.sql().prepare_cached("SELECT id FROM strip_footing WHERE wall=?1").map_err(e)?;
                let under = st.query_map([wall], |r| r.get::<_, i64>(0)).map_err(e)?;
                for footing in under {
                    put("strip_footing", footing.map_err(e)?, guid);
                }
            }
        } else if let Some(t) = table.get(kind.as_str()) {
            put(t, id, guid);
        }
    }
    out.values_mut().for_each(|v| v.sort());
    Ok(out)
}

/// Export kind and row of a GlobalId request, for the ones that carry the row in the kind text.
fn normal_kind(kind: &str, id: i64) -> Option<(String, i64)> {
    if let Some(rest) = kind.strip_prefix("g6/") {
        let mut it = rest.split('/');
        let (k, row) = (it.next()?, it.next()?.parse().ok()?);
        return Some((format!("g6/{k}"), row));
    }
    if let Some(row) = kind.strip_prefix("rebar-") {
        return Some(("rebar".to_string(), row.parse().ok()?));
    }
    Some((kind.to_string(), id))
}

#[derive(Clone, Debug, PartialEq)]
pub struct NotExported {
    pub table: String,
    pub id: i64,
}

/// What one streaming export did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportStats {
    pub bytes: u64,
    /// Rows written, by model table.
    pub written: BTreeMap<String, u64>,
    pub elements: u64,
    pub proxies: u64,
    /// Elements under a GlobalId from an imported file / a generated one.
    pub ids_kept: u64,
    pub ids_new: u64,
    /// GlobalIds several rows claimed, resolved by generating a new id.
    pub ids_conflict: u64,
    /// Rows of tracked tables that are not in the file.
    pub not_written: Vec<NotExported>,
    pub warnings: Vec<String>,
    /// GlobalIds of the elements in `written`.
    pub element_guids: Vec<String>,
    /// Every GlobalId in the file.
    pub all_guids: Vec<String>,
}

fn table_ids(model: &Model, table: &str) -> Result<Vec<i64>, String> {
    let e = |e: rusqlite::Error| format!("db: {e}");
    let sql = model.sql();
    let has: i64 = sql
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [table],
            |r| r.get(0),
        )
        .map_err(e)?;
    if has == 0 {
        return Ok(vec![]);
    }
    let mut st = sql
        .prepare(&format!("SELECT id FROM {table} ORDER BY id"))
        .map_err(e)?;
    let ids = st
        .query_map([], |r| r.get(0))
        .map_err(e)?
        .collect::<Result<Vec<i64>, _>>()
        .map_err(e)?;
    Ok(ids)
}

/// Component -> the opening it fills.
fn fills(model: &Model) -> Result<HashMap<i64, i64>, String> {
    let e = |e: rusqlite::Error| format!("db: {e}");
    let mut st = model.sql().prepare("SELECT comp, opening FROM opening_comp").map_err(e)?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
    rows.collect::<Result<_, _>>().map_err(e)
}

impl ExportStats {
    /// The warnings with a line per kind of element that is not in the file, for a report that
    /// does not list `not_written` itself.
    pub fn said(&self) -> Vec<String> {
        [self.warnings.clone(), left_out(&self.not_written)].concat()
    }
}

/// One line per kind of element an export left out.
pub(super) fn left_out(rows: &[NotExported]) -> Vec<String> {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for r in rows {
        *count.entry(&r.table).or_default() += 1;
    }
    count.iter().map(|(t, n)| format!("{n} {} element(s) are left out of the IFC file", t.replace('_', " "))).collect()
}

/// One line per kind of element whose body in the file lacks the cut of an element or void form
/// joined to it: what every IFC export and every write into a source file reports. With `source`
/// the elements that only other sources hold are not counted.
pub fn cuts_left_out(model: &Model, source: Option<&str>) -> Result<Vec<String>, String> {
    cuts_not_in(model, source, &super::cuts::plan(model)?.failed)
}

/// An element that other sources hold and `source` does not.
pub(in crate::ifc) fn only_elsewhere(model: &Model, source: &str, kind: &str, id: i64) -> bool {
    let q = "SELECT COUNT(*) > 0 AND SUM(source = ?3) = 0 FROM ext_ref WHERE kind = ?1 AND ref = ?2";
    model.sql().query_row(q, (kind, id, source), |r| r.get(0)).unwrap_or(false)
}

/// [`cuts_left_out`] with the elements `lost` whose opening could not be made.
pub(in crate::ifc) fn cuts_not_in(model: &Model, source: Option<&str>, lost: &[(String, i64)]) -> Result<Vec<String>, String> {
    const NAMED: usize = 20;
    let cut = match model.cut_by_joins(&super::cuts::OPENED) {
        Ok(c) => [c, lost.to_vec()].concat(),
        Err(e @ ddc_model::Error::Cancelled) => return Err(e.to_string()),
        Err(e) => return Ok(vec![format!("cuts by joined elements left out of the IFC file could not be listed: {e}")]),
    };
    let mut by: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (kind, id) in cut {
        if !source.is_some_and(|s| only_elsewhere(model, s, &kind, id)) {
            by.entry(kind).or_default().push(id);
        }
    }
    let named = |ids: &[i64]| {
        let first: Vec<String> = ids.iter().take(NAMED).map(i64::to_string).collect();
        first.join(", ") + if ids.len() > NAMED { ", ..." } else { "" }
    };
    let line = |(kind, ids): (String, Vec<i64>)| {
        format!("{} {kind} element(s) are whole in the IFC file, the cut by a joined element is left out: {}", ids.len(), named(&ids))
    };
    let mut out: Vec<String> = by.into_iter().map(line).collect();
    // an export writes a solid form with its cuts; a write into the source keeps the body it finds there
    let behind = source.map_or(Ok(vec![]), |s| model.cuts_behind(s)).map_err(|e| e.to_string())?;
    if !behind.is_empty() {
        out.push(format!(
            "{} mass element(s) keep their earlier body in the IFC file, the change of a cut by a joined element is left out: {}",
            behind.len(),
            named(&behind)
        ));
    }
    Ok(out)
}

/// Rows of tracked tables that got no entity: what every IFC export, in memory or to a file, reports.
pub(super) fn not_written(model: &Model, g: &Guids) -> Result<Vec<NotExported>, String> {
    let mut out = vec![];
    each_tracked(model, g, &fills(model)?, &mut |table, id, guid| {
        if guid.is_none() {
            out.push(NotExported { table: table.to_string(), id });
        }
    })?;
    Ok(out)
}

/// Every row of the tracked tables with the GlobalId it was written under.
fn each_tracked<'g>(
    model: &Model,
    g: &'g Guids,
    fills: &HashMap<i64, i64>,
    see: &mut dyn FnMut(&'static str, i64, Option<&'g str>),
) -> Result<(), String> {
    let kinds: HashSet<&str> = TRACKED.iter().flat_map(|(_, k)| k.iter().copied()).collect();
    let mut issued: HashMap<(String, i64), &'g str> = HashMap::new();
    for (kind, id, guid) in g.issued() {
        if let Some(k) = normal_kind(kind, id).filter(|k| kinds.contains(k.0.as_str())) {
            issued.entry(k).or_insert(guid);
        }
    }
    // a void only cuts other masses, a part of a boolean is in its result: no elements
    let unwritten: HashSet<i64> = {
        let e = |e: rusqlite::Error| format!("db: {e}");
        let mut st = model.sql().prepare(concat!("SELECT id FROM mass WHERE void <> 0 UNION ", ddc_model::mass_operands_sql!())).map_err(e)?;
        let ids = st.query_map([], |r| r.get(0)).map_err(e)?;
        ids.collect::<Result<_, _>>().map_err(e)?
    };
    for (table, kinds) in TRACKED {
        for id in table_ids(model, table)? {
            if *table == "mass" && unwritten.contains(&id) {
                continue;
            }
            // the component of a door or window is in the file as that door or window
            let door = fills.get(&id).filter(|_| *table == "comp");
            if door.is_some_and(|o| ["door", "window"].iter().any(|k| issued.contains_key(&(k.to_string(), *o)))) {
                continue;
            }
            let hit = kinds.iter().find_map(|k| issued.get(&((*k).to_string(), id)));
            see(*table, id, hit.copied());
        }
    }
    Ok(())
}

fn stats_of(model: &Model, g: &Guids, bytes: u64) -> Result<ExportStats, String> {
    let mut out = ExportStats {
        bytes,
        ..Default::default()
    };
    out.all_guids.reserve_exact(g.issued().count());
    let fills = fills(model)?;
    for (kind, id, guid) in g.issued() {
        // the component of a door states its own id as a property; no entity has it
        if kind != "comp" || !fills.contains_key(&id) {
            out.all_guids.push(guid.to_string());
        }
    }
    out.all_guids.sort();
    // solids with a semantic class reach the file as that class, not as proxies
    let classed: HashSet<i64> = if table_ids(model, "solid")?.is_empty() {
        HashSet::new()
    } else {
        let e = |e: rusqlite::Error| format!("db: {e}");
        let sql = model.sql();
        let mut st = sql
            .prepare("SELECT id FROM solid WHERE ifc_class IS NOT NULL")
            .map_err(e)?;
        let ids = st.query_map([], |r| r.get(0)).map_err(e)?;
        ids.collect::<Result<_, _>>().map_err(e)?
    };
    each_tracked(model, g, &fills, &mut |table, id, guid| {
        let Some(guid) = guid else {
            out.not_written.push(NotExported { table: table.to_string(), id });
            return;
        };
        *out.written.entry(table.to_string()).or_default() += 1;
        out.elements += 1;
        if PROXY.contains(&table) && !(table == "solid" && classed.contains(&id)) {
            out.proxies += 1;
        }
        if g.is_imported(guid) {
            out.ids_kept += 1;
        } else {
            out.ids_new += 1;
        }
        out.element_guids.push(guid.to_string());
    })?;
    out.warnings = [g.warnings.clone(), cuts_not_in(model, None, &g.cuts_lost)?].concat();
    out.ids_conflict = out
        .warnings
        .iter()
        .filter(|w| w.contains("GlobalId"))
        .count() as u64;
    Ok(out)
}

/// Exports `model` to `out`. On an error whatever reached `out` is not a valid file: the caller
/// drops it. `file_name` goes into the file header.
pub fn export_ifc_to(
    model: &Model,
    out: Box<dyn Write>,
    file_name: &str,
    ctl: Option<Arc<Progress>>,
) -> Result<ExportStats, String> {
    let step = Step::streaming(Sink::new(out, file_name, ctl));
    let (step, g) = run(model, step)?;
    step.alive()?;
    let sink = step.into_sink().ok_or("export lost its sink")?;
    let sp = ddc_model::perf::span("ifc.finish");
    let bytes = sink.finish()?;
    drop(sp);
    let _sp = ddc_model::perf::span("ifc.stats");
    let mut stats = stats_of(model, &g, bytes)?;
    let lang = crate::words::model_lang(model, "en");
    stats.warnings.extend(crate::ifc::weights_unit_note(model, &lang));
    Ok(stats)
}

/// [`export_ifc_to`] a new file at `path`. The caller fsyncs and checks it.
pub fn export_ifc_file(
    model: &Model,
    path: &Path,
    file_name: &str,
    ctl: Option<Arc<Progress>>,
) -> Result<ExportStats, String> {
    let f = File::create(path).map_err(|e| e.to_string())?;
    export_ifc_to(model, Box::new(f), file_name, ctl)
}

/// [`export_ifc_file`] with the schema, element types, common property sets and header of
/// `opts`: the same result as [`super::export_ifc_with`], written to a file. No step holds the
/// file in memory: the body streams to a side file of its own, the post-pass reads it back through a
/// streamed index and writes line by line to a temp file beside `path`, which becomes `path`
/// only when it is complete and checked. `ctl` shows each step and is heard between and in them.
pub fn export_ifc_file_with(
    model: &Model,
    path: &Path,
    file_name: &str,
    ctl: Option<Arc<Progress>>,
    opts: &super::post::IfcOptions,
) -> Result<ExportStats, String> {
    export_file_steps(model, path, file_name, ctl, opts, &mut |_| {})
}

fn export_file_steps(
    model: &Model,
    path: &Path,
    file_name: &str,
    ctl: Option<Arc<Progress>>,
    opts: &super::post::IfcOptions,
    on_step: &mut dyn FnMut(&'static str),
) -> Result<ExportStats, String> {
    // behind a link the side files belong beside the real file: a rename cannot cross volumes
    let real = crate::fsutil::resolve(path)?;
    let path = real.as_path();
    crate::fsutil::sweep_leftovers(path);
    let tmp = ["part", "kept", "post", "unit"].map(|x| crate::fsutil::own_path(path, x));
    let done = post_steps(model, path, file_name, &ctl, opts, &tmp, on_step);
    for t in &tmp {
        let _ = ddc_model::fs::remove_file(t);
    }
    done
}

/// Caches of the post-pass index: a share of the file, so a small file holds little.
fn stream_opts(len: u64) -> StreamOptions {
    let d = StreamOptions::default();
    let share = |n: u64| usize::try_from(len / n).unwrap_or(usize::MAX);
    let page = d.page.min(64 << 10);
    StreamOptions {
        chunk: 1 << 20,
        page,
        pages: (share(64) / page).clamp(2, 512),
        // decoded arguments take several times their text
        leaves: d.leaves.min(share(256).max(64 << 10)),
        ..d
    }
}

fn open_index(path: &Path, ctl: &Option<Arc<Progress>>) -> Result<StepFile, String> {
    let len = ddc_model::fs::metadata(path).map_err(|e| e.to_string())?.len();
    StepFile::open_with(path, &stream_opts(len), ctl.clone()).map_err(|e| match e {
        OpenError::Cancelled => CANCELLED.to_string(),
        e => format!("post-pass: {e}"),
    })
}

fn reader(path: &Path) -> Result<BufReader<File>, String> {
    Ok(BufReader::with_capacity(1 << 20, File::open(path).map_err(|e| e.to_string())?))
}

fn post_steps(
    model: &Model,
    path: &Path,
    file_name: &str,
    ctl: &Option<Arc<Progress>>,
    opts: &super::post::IfcOptions,
    tmp: &[PathBuf; 4],
    on_step: &mut dyn FnMut(&'static str),
) -> Result<ExportStats, String> {
    let [part, kept_at, post_at, unit_at] = tmp;
    // each step: Cancel is heard, and the tasks window shows what is done (the body keeps the
    // counters of its caller)
    let mut step = |name: &'static str, what: Option<&'static str>| -> Result<(), String> {
        on_step(name);
        let Some(c) = ctl else { return Ok(()) };
        if c.is_cancelled() {
            return Err(CANCELLED.into());
        }
        if let Some(w) = what {
            c.set_detail(w);
            c.set_bytes(false);
            c.set_total(0);
            c.set(0);
        }
        Ok(())
    };
    step("body", None)?;
    // IFC2X3 (or the tessellated option) gets no advanced bodies
    let (mut stats, note) =
        super::adv::with_options(opts, || export_ifc_file(model, part, file_name, ctl.clone()))?;
    stats.warnings.extend(note);
    let salt = super::post::project_salt(model);
    let opts = &super::projinfo::with_author(model, &super::units::with_project_unit(opts, model));
    let kept = super::post::kept_types(model);
    let foreign = crate::ifc::foreign::for_schema(&crate::ifc::foreign::load(model.sql()), opts.schema);
    let file_qto = super::post::file_qto(model);
    let mut src: &Path = part.as_path();
    if !foreign.is_empty() {
        step("kept", Some("job.kind.types"))?;
        let f = open_index(part, ctl)?;
        let mut w = FilePut::create(kept_at, ctl.clone(), false)?;
        let added = super::foreign::apply_into(&f, &mut reader(part)?, &foreign, &kept, &mut w)?;
        drop(f);
        w.finish()?;
        if added {
            src = kept_at.as_path();
        }
    }
    step("index", Some("job.kind.elements"))?;
    let f = open_index(src, ctl)?;
    step("types", Some("job.kind.types"))?;
    let en = super::post::enriched(&f, opts, &salt, &kept);
    step("write", Some("job.kind.elements"))?;
    if let Some(c) = ctl {
        c.set_total(f.len() as u64);
    }
    let mut w = FilePut::create(post_at, ctl.clone(), true)?;
    let mut notes = super::post::write_into(&f, en, &mut reader(src)?, opts, file_name, &file_qto, &mut w)?;
    drop(f);
    w.finish()?;
    // the body is no longer needed: the disk holds two copies at most
    let _ = ddc_model::fs::remove_file(part);
    let _ = ddc_model::fs::remove_file(kept_at);
    let mut fin: &Path = post_at.as_path();
    let unit = opts.length_unit.unwrap_or_default();
    if unit != super::units::LengthUnit::Metre {
        step("units", Some("job.kind.elements"))?;
        let len = ddc_model::fs::metadata(post_at).map_err(|e| e.to_string())?.len();
        if let Some(c) = ctl {
            c.set_bytes(true);
            c.set_total(2 * len);
        }
        let stop = |n: u64| {
            ctl.as_ref().is_some_and(|c| {
                c.set(n);
                c.is_cancelled()
            })
        };
        let mut w = FilePut::create(unit_at, ctl.clone(), false)?;
        let why = super::units::convert_file(post_at, unit, &mut w, &stop)?;
        w.finish()?;
        match why {
            None => fin = unit_at.as_path(),
            Some(why) => notes.push(format!("length unit {unit:?} not applied, the file stays in metres: {why}")),
        }
    }
    stats.warnings.extend(notes);
    step("check", Some("job.kind.elements"))?;
    if let Some(c) = ctl {
        c.set_bytes(true);
    }
    check_step_file(fin, ctl.as_ref())?;
    crate::fsutil::commit_part(fin, path).map_err(|e| e.to_string())?;
    stats.bytes = ddc_model::fs::metadata(path).map_err(|e| e.to_string())?.len();
    Ok(stats)
}

/// A post-pass output file: text is written as it comes; a write error or Cancel stops it,
/// and [`FilePut::finish`] returns that error. `count` shows the lines written.
struct FilePut {
    out: BufWriter<File>,
    err: Option<String>,
    ctl: Option<Arc<Progress>>,
    count: bool,
    lines: u64,
}

impl FilePut {
    fn create(path: &Path, ctl: Option<Arc<Progress>>, count: bool) -> Result<Self, String> {
        let f = File::create(path).map_err(|e| e.to_string())?;
        Ok(Self {
            out: BufWriter::with_capacity(1 << 20, f),
            err: None,
            ctl,
            count,
            lines: 0,
        })
    }

    fn finish(mut self) -> Result<(), String> {
        if let Some(e) = self.err.take() {
            return Err(e);
        }
        self.out.flush().map_err(|e| e.to_string())
    }
}

impl super::post::Put for FilePut {
    fn put(&mut self, s: &str) {
        if self.err.is_some() {
            return;
        }
        if s.ends_with('\n') {
            self.lines += 1;
            if self.lines.is_multiple_of(1024) {
                if let Some(c) = &self.ctl {
                    if c.is_cancelled() {
                        self.err = Some(CANCELLED.into());
                        return;
                    }
                    if self.count {
                        c.set(self.lines);
                    }
                }
            }
        }
        if let Err(e) = self.out.write_all(s.as_bytes()) {
            self.err = Some(e.to_string());
        }
    }

    fn stopped(&self) -> bool {
        self.err.is_some()
    }
}

/// The GlobalId an IFC export gives each element row, by (model table, row): the export's own
/// run, so CSV and XLSX tables name an element as the IFC file does. Nothing is written.
pub fn element_global_ids(model: &Model) -> Result<HashMap<(String, i64), String>, String> {
    let step = Step::streaming(Sink::new(Box::new(std::io::sink()), "model.ifc", None));
    let (_, g) = run(model, step)?;
    let mut issued: HashMap<(String, i64), &str> = HashMap::new();
    for (kind, id, guid) in g.issued() {
        if let Some(k) = normal_kind(kind, id) {
            issued.entry(k).and_modify(|g| *g = (*g).min(guid)).or_insert(guid);
        }
    }
    // one row may be issued under several kinds (an opening and its door): the first tracked
    // kind wins, as in the export statistics, so the choice never depends on hash order
    let mut out = HashMap::new();
    let storey: (&str, &[&str]) = ("level", &["storey"]);
    for (table, kinds) in TRACKED.iter().chain([&storey]) {
        for ((k, row), guid) in &issued {
            if !kinds.contains(&k.as_str()) || out.contains_key(&(table.to_string(), *row)) {
                continue;
            }
            let first = kinds.iter().find(|x| issued.contains_key(&(x.to_string(), *row))).copied();
            if first == Some(k.as_str()) {
                out.insert((table.to_string(), *row), guid.to_string());
            }
        }
    }
    for (comp, opening) in fills(model)? {
        let door = ["door", "window"].iter().find_map(|k| issued.get(&(k.to_string(), opening)));
        if let Some(guid) = door {
            out.insert(("comp".to_string(), comp), guid.to_string());
        }
    }
    Ok(out)
}

/// Exports to `path` and returns each row's GlobalId, by `ext_ref` kind and row id.
pub(in crate::ifc) fn export_rows(
    model: &Model,
    path: &Path,
    file_name: &str,
    ctl: Option<Arc<Progress>>,
) -> Result<HashMap<(String, i64), String>, String> {
    let f = File::create(path).map_err(|e| e.to_string())?;
    let step = Step::streaming(Sink::new(Box::new(f), file_name, ctl));
    let (step, g) = run(model, step)?;
    step.alive()?;
    step.into_sink().ok_or("export lost its sink")?.finish()?;
    let row = |(k, i, u): (&str, i64, &str)| Some(((ext_kind(k)?.to_string(), i), u.to_string()));
    Ok(g.issued().filter_map(row).collect())
}

/// First-argument GlobalIds of a file (rooted entities), by one pass over its lines.
fn rooted_in_file(path: &Path) -> Result<HashSet<String>, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    let mut rd = std::io::BufReader::with_capacity(1 << 20, f);
    let mut buf = String::new();
    let mut out = HashSet::new();
    loop {
        buf.clear();
        if rd.read_line(&mut buf).map_err(|e| e.to_string())? == 0 {
            return Ok(out);
        }
        let Some(a) = buf.find('(') else { continue };
        let Some(first) = buf[a + 1..].split(',').next() else {
            continue;
        };
        if first.len() == 24 && first.starts_with('\'') && first.ends_with('\'') {
            out.insert(first[1..23].to_string());
        }
    }
}

/// The deep check before a file replaces an imported source: it reads back through the real
/// importer, every written element's GlobalId is in it, and nothing unknown is.
pub fn verify_ifc_over_source(
    path: &Path,
    stats: &ExportStats,
    ctl: &Arc<Progress>,
) -> Result<(), String> {
    let plan = plan_file(path, ctl).map_err(|e| e.to_string())?;
    let in_file = rooted_in_file(path)?;
    if let Some(g) = stats.element_guids.iter().find(|g| !in_file.contains(*g)) {
        return Err(format!("element {g} is not in the file"));
    }
    let known: HashSet<&str> = stats.all_guids.iter().map(String::as_str).collect();
    if let Some(e) = plan
        .elems
        .iter()
        .find(|e| crate::ifc::is_global_id(&e.guid) && !known.contains(e.guid.as_str()))
    {
        return Err(format!("unexpected element {} in the file", e.guid));
    }
    let seen = plan.walls.len()
        + plan.slabs.len()
        + plan.meshes.len()
        + plan.comps.len()
        + plan.members.len()
        + plan.elems.len();
    if stats.elements > 0 && seen == 0 {
        return Err("the file reads back with no elements".into());
    }
    Ok(())
}

/// SHA-256 of a file, lower-case hex.
pub fn file_sha256(path: &Path) -> Result<String, String> {
    file_sha256_until(path, &|| false).map(|h| h.unwrap_or_default())
}

/// Like `file_sha256`, asking `stop` before each megabyte; `Ok(None)` when it said stop.
pub fn file_sha256_until(path: &Path, stop: &dyn Fn() -> bool) -> Result<Option<String>, String> {
    let mut f =
        std::io::BufReader::with_capacity(1 << 20, File::open(path).map_err(|e| e.to_string())?);
    let mut h = Sha256::new();
    loop {
        if stop() {
            return Ok(None);
        }
        let chunk = f.fill_buf().map_err(|e| e.to_string())?;
        if chunk.is_empty() {
            break;
        }
        h.update(chunk);
        let n = chunk.len();
        f.consume(n);
    }
    let mut out = String::with_capacity(64);
    for b in h.finalize() {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ifc::{check_step, export_ifc, import_ifc};
    use ddc_model::{LayerSpec, WallSpec};
    use std::sync::Mutex;

    fn model() -> (Model, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "ext",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let w = m
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        (m, w)
    }

    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A disk with room for `left` bytes.
    struct FullDisk {
        left: usize,
    }

    impl Write for FullDisk {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if self.left == 0 {
                return Err(std::io::Error::other("no space left on device"));
            }
            let n = b.len().min(self.left);
            self.left -= n;
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn stream(m: &Model) -> (String, ExportStats) {
        let buf = Shared::default();
        let st = export_ifc_to(m, Box::new(buf.clone()), "model.ifc", None).unwrap();
        let text = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        (text, st)
    }

    #[test]
    fn streaming_gives_the_same_bytes_as_the_text_export() {
        let (m, _) = model();
        let (text, st) = stream(&m);
        assert_eq!(text, export_ifc(&m).unwrap());
        assert_eq!(st.bytes, text.len() as u64);
        check_step(&text).unwrap();
    }

    #[test]
    fn a_full_disk_fails_with_its_error_at_any_point() {
        let (m, _) = model();
        let (text, _) = stream(&m);
        // the writer buffer holds 1 MiB: a small file only fails on the final flush
        for left in [0, 1, text.len() / 2, text.len() - 1] {
            let e = export_ifc_to(&m, Box::new(FullDisk { left }), "model.ifc", None).unwrap_err();
            assert!(e.contains("no space"), "{left}: {e}");
        }
    }

    #[test]
    fn cancel_stops_the_export() {
        let (m, _) = model();
        let c = Progress::new();
        c.cancel();
        let e = export_ifc_to(&m, Box::new(Shared::default()), "x", Some(c)).unwrap_err();
        assert_eq!(e, CANCELLED);
    }

    #[test]
    fn elements_are_counted_and_kinds_without_an_exporter_are_reported() {
        let (m, w) = model();
        let (_, st) = stream(&m);
        assert_eq!(st.written.get("wall"), Some(&1));
        assert_eq!(st.elements, 1);
        assert_eq!(st.ids_new, 1);
        assert!(st.not_written.is_empty(), "{:?}", st.not_written);
        m.sql()
            .execute(
                "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('ifc:p','2kQ$9Xyz0123456789abcd','wall',?1)",
                [w],
            )
            .unwrap();
        let (_, st) = stream(&m);
        assert_eq!(
            (st.ids_kept, st.ids_new),
            (1, 0),
            "an imported id counts as kept"
        );
    }

    #[test]
    fn a_row_that_is_not_built_is_listed_and_does_not_vanish_silently() {
        let (m, _) = model();
        m.sql()
            .execute_batch(
                "INSERT INTO railing(id,level,height,post_spacing,baluster_spacing,post,baluster,
                     rail_w,rail_h,material)
                 VALUES (5,(SELECT min(id) FROM level),0.9,1.0,0.12,0.05,0.02,0.05,0.04,'Steel');",
            )
            .unwrap();
        let (_, st) = stream(&m);
        assert!(st.warnings.iter().any(|w| w.contains("railing 5")));
        assert_eq!(
            st.not_written,
            vec![NotExported {
                table: "railing".into(),
                id: 5
            }]
        );
    }

    #[test]
    fn normal_kinds_find_the_row_in_the_text() {
        assert_eq!(
            normal_kind("g6/raft/7/body", 0),
            Some(("g6/raft".into(), 7))
        );
        assert_eq!(normal_kind("g6/qto/x", 0), None);
        assert_eq!(normal_kind("rebar-12", 0), Some(("rebar".into(), 12)));
        assert_eq!(normal_kind("wall", 5), Some(("wall".into(), 5)));
    }

    #[test]
    fn the_hash_is_of_the_bytes() {
        let p = std::env::temp_dir().join(format!("ddc-o5-hash-{}.txt", std::process::id()));
        ddc_model::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            file_sha256(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_hash_stops_between_chunks_when_asked() {
        let p = std::env::temp_dir().join(format!("ddc-sv2-hash-{}.bin", std::process::id()));
        ddc_model::fs::write(&p, vec![7u8; 5 << 20]).unwrap();
        let polls = std::cell::Cell::new(0);
        let stop = || {
            polls.set(polls.get() + 1);
            polls.get() > 2
        };
        assert_eq!(file_sha256_until(&p, &stop).unwrap(), None);
        assert_eq!(polls.get(), 3, "stopped at the third chunk, not at the end");
        assert!(file_sha256_until(&p, &|| false).unwrap().is_some());
        let _ = ddc_model::fs::remove_file(&p);
    }

    fn at(schema: IfcSchema, unit: Option<super::super::units::LengthUnit>) -> super::super::post::IfcOptions {
        super::super::post::IfcOptions {
            schema,
            timestamp: Some("2026-01-01T00:00:00".into()),
            length_unit: unit,
            ..Default::default()
        }
    }

    fn temps_left(dir: &Path) -> Vec<String> {
        ddc_model::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != "m.ifc")
            .collect()
    }

    #[test]
    fn a_persons_files_beside_the_export_survive_it() {
        let (m, _) = model();
        let dir = std::env::temp_dir().join(format!("ddc-sv3-theirs-{}", std::process::id()));
        let _ = ddc_model::fs::remove_dir_all(&dir);
        ddc_model::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("m.ifc");
        let theirs = ["part", "kept", "post", "unit"].map(|x| dir.join(format!("m.ifc.{x}")));
        for f in &theirs {
            ddc_model::fs::write(f, "theirs").unwrap();
        }
        let intact = || theirs.iter().all(|f| ddc_model::fs::read_to_string(f).is_ok_and(|t| t == "theirs"));
        let o = at(IfcSchema::Ifc4, Some(super::super::units::LengthUnit::Millimetre));
        export_ifc_file_with(&m, &p, "m.ifc", None, &o).unwrap();
        assert!(intact());
        ddc_model::fs::write(&p, "old").unwrap();
        let c = Progress::new();
        export_file_steps(&m, &p, "m.ifc", Some(c.clone()), &o, &mut |s| {
            if s == "check" {
                c.cancel();
            }
        })
        .unwrap_err();
        assert_eq!(ddc_model::fs::read_to_string(&p).unwrap(), "old");
        assert!(intact());
        assert_eq!(ddc_model::fs::read_dir(&dir).unwrap().count(), 5, "nothing of the export is left");
        let _ = ddc_model::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_is_the_text_export_written_line_by_line() {
        use super::super::units::LengthUnit;
        let (m, _) = model();
        let dir = std::env::temp_dir().join(format!("ddc-sv3-eq-{}", std::process::id()));
        ddc_model::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("m.ifc");
        let data = |t: &str| t.split_once("DATA;\n").unwrap().1.to_string();
        for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
            for unit in [None, Some(LengthUnit::Millimetre), Some(LengthUnit::Foot)] {
                let o = at(schema, unit);
                let st = export_ifc_file_with(&m, &p, "m.ifc", None, &o).unwrap();
                let file = ddc_model::fs::read_to_string(&p).unwrap();
                let (mem, notes) = crate::ifc::export_ifc_with(&m, &o).unwrap();
                assert_eq!(data(&file), data(&mem), "{schema:?} {unit:?}");
                assert_eq!(st.bytes, file.len() as u64);
                assert_eq!(st.warnings.iter().filter(|w| w.contains("length unit")).count(), notes.iter().filter(|w| w.contains("length unit")).count());
                assert!(temps_left(&dir).is_empty(), "{:?}", temps_left(&dir));
            }
        }
        let _ = ddc_model::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_between_the_steps_of_a_save_leaves_no_file() {
        let (m, _) = model();
        let dir = std::env::temp_dir().join(format!("ddc-sv3-cancel-{}", std::process::id()));
        ddc_model::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("m.ifc");
        let o = at(IfcSchema::Ifc4, Some(super::super::units::LengthUnit::Millimetre));
        let c = Progress::new();
        let mut seen = vec![];
        let mut shown = vec![];
        export_file_steps(&m, &p, "m.ifc", Some(c.clone()), &o, &mut |s| {
            seen.push(s);
            shown.push(c.detail());
        })
        .unwrap();
        assert_eq!(seen, ["body", "index", "types", "write", "units", "check"]);
        // each step names what it works on, and the last one counted the bytes it checked
        assert!(shown[2..].iter().all(|d| d.starts_with("job.kind.")), "{shown:?}");
        assert_eq!(c.detail(), "job.kind.elements");
        assert!(c.counts().0 > 0 && c.is_bytes(), "{:?}", c.counts());
        ddc_model::fs::remove_file(&p).unwrap();
        for step in &seen {
            let c = Progress::new();
            let e = export_file_steps(&m, &p, "m.ifc", Some(c.clone()), &o, &mut |s| {
                if s == *step {
                    c.cancel();
                }
            })
            .unwrap_err();
            assert_eq!(e, CANCELLED, "{step}");
            assert!(!p.exists(), "{step}");
            assert!(temps_left(&dir).is_empty(), "{step}: {:?}", temps_left(&dir));
        }
        let _ = ddc_model::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_deep_check_reads_a_real_file_back() {
        let (m, _) = model();
        let p = std::env::temp_dir().join(format!("ddc-o5-deep-{}.ifc", std::process::id()));
        let st = export_ifc_file(&m, &p, "x.ifc", None).unwrap();
        verify_ifc_over_source(&p, &st, &Progress::new()).unwrap();
        let mut wrong = st.clone();
        wrong.element_guids.push("2kQ$9Xyz0123456789abcd".into());
        assert!(verify_ifc_over_source(&p, &wrong, &Progress::new()).is_err());
    }

    // ---- identity across saves, contract section 6.8 (run GlobalIds of MEP: x1's own tests)

    fn wall_guid(text: &str) -> String {
        let l = text.lines().find(|l| l.contains("=IFCWALL(")).unwrap();
        let a = l.find('\'').unwrap();
        l[a + 1..a + 23].to_string()
    }

    #[test]
    fn an_imported_element_keeps_its_id_and_export_import_export_is_stable() {
        let (src, _) = model();
        let first = export_ifc(&src).unwrap();
        let mut dst = Model::open(":memory:").unwrap();
        import_ifc(&mut dst, first.as_bytes()).unwrap();
        let second = export_ifc(&dst).unwrap();
        assert_eq!(wall_guid(&first), wall_guid(&second));
        let mut again = Model::open(":memory:").unwrap();
        import_ifc(&mut again, second.as_bytes()).unwrap();
        assert_eq!(wall_guid(&second), wall_guid(&export_ifc(&again).unwrap()));
    }

    #[test]
    fn a_new_element_has_the_same_id_in_every_save() {
        let (m, _) = model();
        assert_eq!(
            wall_guid(&export_ifc(&m).unwrap()),
            wall_guid(&export_ifc(&m).unwrap())
        );
    }

    #[test]
    fn delete_then_undo_keeps_the_id() {
        let (mut m, w) = model();
        let before = wall_guid(&export_ifc(&m).unwrap());
        m.delete_wall(w).unwrap();
        m.undo().unwrap();
        assert_eq!(before, wall_guid(&export_ifc(&m).unwrap()));
    }

    #[test]
    fn a_copy_gets_its_own_id() {
        let (mut m, w) = model();
        let g = "2kQ$9Xyz0123456789abcd";
        m.sql()
            .execute(
                "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('ifc:p',?1,'wall',?2)",
                rusqlite::params![g, w],
            )
            .unwrap();
        let copied = m
            .copy_elements(&[ddc_model::Target::Wall(w)], &[(0.0, 5.0)])
            .unwrap();
        assert_eq!(copied.len(), 1);
        let text = export_ifc(&m).unwrap();
        let ids: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("=IFCWALL("))
            .map(|l| {
                let a = l.find('\'').unwrap();
                &l[a + 1..a + 23]
            })
            .collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert!(ids.contains(&g));
    }
}
