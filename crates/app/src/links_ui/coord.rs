// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The elements of the project and of its linked models as one list for coordination tests.
//! Sources are only read: the host is copied, each link is imported on its own.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ddc_io::bridge::TrustStore;
use ddc_model::coord::{coord_find, coord_link_key, CoordElem, CoordHit, CoordRef, CoordSource, CoordTest, HOST};
use ddc_model::{ClashParams, ClashSide, Model, CLASH_CATS};

use super::derive::body_in_host;
use super::load::{LoadError, LoadJob};

#[derive(Default)]
pub struct Federation {
    pub elems: Vec<CoordElem>,
    /// Source keys that were read ([`HOST`] and [`coord_link_key`]).
    pub loaded: BTreeSet<String>,
    /// Links that could not be read: (label, reason).
    pub failed: Vec<(String, String)>,
    /// Source key to the name shown.
    pub labels: BTreeMap<String, String>,
    /// Labels of the links taken from the cache instead of an import.
    pub reused: Vec<String>,
    /// Host element (clash category of its table, row id) to its place in `elems`.
    host_at: HashMap<(String, i64), usize>,
    /// Host element id to its `host_at` key and level.
    host_of: HashMap<String, (String, i64, i64)>,
}

impl Federation {
    pub fn label<'a>(&'a self, source: &'a str) -> &'a str {
        match source {
            HOST => "host",
            s => self.labels.get(s).map_or(s, String::as_str),
        }
    }
}

/// What a federation read may use.
pub struct Reads<'a> {
    /// Takes a link by (source key, label); the host is asked as ([`HOST`], "host").
    pub wanted: &'a dyn Fn(&str, &str) -> bool,
    /// The installed module of a file that needs one.
    pub module: &'a dyn Fn(&Path) -> Option<(PathBuf, TrustStore)>,
    /// Folder of the link cache; a file that has not changed is not imported again.
    pub cache: Option<PathBuf>,
    /// Told the label of each source before it is read.
    pub step: &'a mut dyn FnMut(&str),
    pub stop: &'a dyn Fn() -> bool,
}

/// The installed, trusted module that reads `path`, as the links window picks it.
pub fn installed_module(path: &Path) -> Option<(PathBuf, TrustStore)> {
    let b = crate::import::Bridges::load();
    let entries = crate::import::entries(&b.list);
    crate::import::entry_for(&entries, path).and_then(|e| e.dir.clone()).map(|d| (d, b.trust.clone()))
}

/// The clash category of an element table (`mep_run` by its domain).
fn kind_name(table: &str, domain: &str) -> String {
    match table {
        "col" => "column",
        "iso_footing" | "strip_footing" | "raft" => "footing",
        "mep_run" if domain == "cable_tray" => "tray",
        "mep_run" if !domain.is_empty() => domain,
        t => t,
    }
    .to_string()
}

/// The pair category the host clash check names an element of `table` by.
fn host_cat(table: &str, kind: &str) -> String {
    match table {
        "strip_footing" | "raft" => table.to_string(),
        _ => kind.to_string(),
    }
}

/// Reads the project and every link `reads` accepts. `levels` (name, elevation) are the host's:
/// an element gets the highest level not above its bottom, whatever its source.
pub fn federation(host: &Model, levels: &[(String, f64)], reads: &mut Reads<'_>) -> Result<Federation, String> {
    let mut levels = levels.to_vec();
    levels.sort_by(|a, b| a.1.total_cmp(&b.1));
    let level_of = |z: f64| {
        let at = levels.partition_point(|l| l.1 <= z + 0.05);
        levels.get(at.saturating_sub(1)).map(|l| l.0.clone()).unwrap_or_default()
    };
    let bottom = |b: &ddc_model::links::Body| b.pos.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
    let err = |e: ddc_model::Error| e.to_string();
    let halt = || crate::jobs::CANCELLED.to_string();
    let mut out = Federation::default();
    if (reads.wanted)(HOST, "host") {
        (reads.step)("host");
        if (reads.stop)() {
            return Err(halt());
        }
        let guids: HashMap<(String, i64), String> = host
            .sql()
            .prepare("SELECT kind, ref, guid FROM ext_ref")
            .and_then(|mut st| st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?.collect())
            .unwrap_or_default();
        let domains = super::load::domains(host).map_err(err)?;
        let type_names = super::load::type_names(host).map_err(err)?;
        let copy = Model::from_bytes(&host.to_bytes().map_err(err)?).map_err(err)?;
        let (items, bodies) = super::clash::host_bodies(copy).map_err(err)?;
        for ((sel, level), body) in items.into_iter().zip(bodies) {
            let (table, id) = super::load::host_key(sel);
            let kind = kind_name(table, domains.get(&id).copied().unwrap_or(""));
            let cat = host_cat(table, &kind);
            let own = guids.get(&(table.to_string(), id)).cloned().unwrap_or_else(|| format!("{table}#{id}"));
            out.host_at.insert((cat.clone(), id), out.elems.len());
            out.host_of.insert(own.clone(), (cat, id, level));
            out.elems.push(CoordElem {
                source: HOST.into(),
                id: own,
                kind,
                level: level_of(bottom(&body)),
                system: String::new(),
                name: super::load::shown_name(&type_names, table, id),
                body,
            });
        }
        out.loaded.insert(HOST.into());
    }
    let links = host.links().map_err(err)?;
    let mut names: HashMap<&str, usize> = HashMap::new();
    for l in &links {
        *names.entry(l.name.as_str()).or_default() += 1;
    }
    for l in &links {
        let key = coord_link_key(l);
        let label = match names[l.name.as_str()] {
            1 => l.name.clone(),
            _ => format!("{}#{}", l.name, l.id),
        };
        out.labels.insert(key.clone(), label.clone());
        if !(reads.wanted)(&key, &label) {
            continue;
        }
        (reads.step)(&label);
        let path = PathBuf::from(&l.path);
        let module = (l.format == "rvt").then(|| (reads.module)(&path)).flatten();
        let cache = reads.cache.clone().map(|dir| super::load::CacheUse { dir, rehash: false });
        let mut job = LoadJob::start(path, l.format.clone(), module, cache);
        let done = loop {
            if (reads.stop)() {
                // the worker ends at its next look; its result is dropped
                job.cancel();
                return Err(halt());
            }
            match job.poll() {
                Some(r) => break r,
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        match done {
            Ok(data) => {
                for e in data.elems.iter().filter(|e| super::bodies::clashes(e.kind)) {
                    let body = body_in_host(&e.body, &l.xf);
                    out.elems.push(CoordElem {
                        source: key.clone(),
                        id: if e.guid.is_empty() { format!("{}#{}", e.kind, e.id) } else { e.guid.clone() },
                        kind: kind_name(e.kind, e.domain),
                        level: level_of(bottom(&body)),
                        system: String::new(),
                        name: e.name.clone(),
                        body,
                    });
                }
                if data.hit {
                    out.reused.push(label);
                }
                out.loaded.insert(key);
            }
            Err(LoadError::NoModule) => out.failed.push((label, "no module for this format".into())),
            Err(LoadError::Failed(m)) => out.failed.push((label, m)),
        }
    }
    Ok(out)
}

/// Ids of the project's pairs that go into each other by design and that its clash check has no
/// category for: an opening and its wall.
fn hosted(host: &Model, fed: &Federation) -> Result<HashSet<(String, String)>, ddc_model::Error> {
    let mut st = host.sql().prepare("SELECT id, wall FROM opening")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
    let id = |kind: &str, row: i64| fed.host_at.get(&(kind.to_string(), row)).map(|&i| fed.elems[i].id.clone());
    let mut out = HashSet::new();
    for r in rows {
        let (opening, wall) = r?;
        if let (Some(a), Some(b)) = (id("opening", opening), id("wall", wall)) {
            out.insert((a, b));
        }
    }
    Ok(out)
}

/// The clashes of `test` in `fed`. Two elements of the project that cross are judged by the
/// project's own clash check, which knows joints and hosted parts; `sides` narrows that part.
pub fn find(
    host: &Model,
    fed: &Federation,
    test: &CoordTest,
    sides: Option<(ClashSide, ClashSide)>,
    progress: &dyn Fn(usize, usize) -> bool,
) -> Result<Vec<CoordHit>, ddc_model::Error> {
    let has_host = |s: &[String]| s.is_empty() || s.iter().any(|x| x == HOST);
    let inside = fed.loaded.contains(HOST) && has_host(&test.a.sources) && has_host(&test.b.sources);
    let only_host = |s: &[String]| s.len() == 1 && s[0] == HOST;
    let rules = &test.rules;
    // the project's check knows these categories; every other pair is judged here
    let known = |kind: &str| CLASH_CATS.contains(&kind);
    let done = sides.is_none()
        && only_host(&test.a.sources)
            && only_host(&test.b.sources)
            && rules.clearance == 0.0
            && fed.elems.iter().all(|e| e.source != HOST || known(&e.kind));
    let mut hits = if done { vec![] } else { coord_find(test, &fed.elems, progress)? };
    if !inside {
        return Ok(hits);
    }
    let hosted = hosted(host, fed)?;
    // refs and level also limit the pairs judged here
    let admits = |s: &ClashSide, r: &CoordRef| {
        fed.host_of.get(&r.id).is_some_and(|(cat, row, level)| {
            s.level.is_none_or(|l| l == *level)
                && s.only.as_ref().is_none_or(|o| o.iter().any(|k| k.0 == *cat && k.1 == *row))
                && (s.cats.is_empty() || s.cats.contains(&r.kind) || !known(&r.kind))
        })
    };
    hits.retain(|h| {
        if let Some((a, b)) = &sides {
            if !(admits(a, &h.a) && admits(b, &h.b) || admits(a, &h.b) && admits(b, &h.a)) {
                return false;
            }
        }
        if h.a.source == HOST && h.b.source == HOST && (hosted.contains(&(h.a.id.clone(), h.b.id.clone())) || hosted.contains(&(h.b.id.clone(), h.a.id.clone()))) {
            return false;
        }
        !(h.overlap && h.a.source == HOST && h.b.source == HOST && known(&h.a.kind) && known(&h.b.kind))
    });
    let side = |kinds: &[String]| ClashSide {
        cats: CLASH_CATS.iter().map(|c| c.to_string()).filter(|c| kinds.is_empty() || kinds.contains(c)).collect(),
        ..ClashSide::default()
    };
    let narrowed = sides.is_some();
    let (a, b) = sides.unwrap_or_else(|| (side(&test.a.kinds), side(&test.b.kinds)));
    // with refs or level, no categories named means all of them
    let all = |mut s: ClashSide| {
        if s.cats.is_empty() {
            s.cats = CLASH_CATS.iter().map(|c| c.to_string()).collect();
        }
        s
    };
    let (a, b) = if narrowed { (all(a), all(b)) } else { (a, b) };
    let input = host.clash_input(&ClashParams { a, b, tolerance: rules.tolerance, ..ClashParams::default() })?;
    let native = input.run(&|d, t| progress(d, t));
    if !progress(1, 1) || ddc_geom::cancel::requested() {
        return Err(ddc_model::Error::Cancelled);
    }
    let of = |k: &(String, i64)| match fed.host_at.get(k).map(|&i| &fed.elems[i]) {
        Some(e) => CoordRef { source: HOST.into(), id: e.id.clone(), kind: e.kind.clone(), level: e.level.clone(), system: String::new(), name: e.name.clone() },
        None => CoordRef { source: HOST.into(), id: format!("{}#{}", k.0, k.1), kind: k.0.clone(), ..CoordRef::default() },
    };
    let ignored = |x: &str, y: &str| {
        rules.ignore_kinds.iter().any(|(p, q)| (p == x && q == y) || (p == y && q == x))
    };
    for h in native {
        let (mut a, mut b) = (of(&h.a), of(&h.b));
        if ignored(&a.kind, &b.kind) || (0..3).any(|k| h.hi[k] - h.lo[k] < rules.ignore_under) {
            continue;
        }
        if b.key() < a.key() {
            std::mem::swap(&mut a, &mut b);
        }
        hits.push(CoordHit { a, b, lo: h.lo, hi: h.hi, gap: 0.0, overlap: true });
    }
    hits.sort_by_cached_key(|h| (h.a.key(), h.b.key()));
    hits.dedup_by(|x, y| x.a.key() == y.a.key() && x.b.key() == y.b.key());
    Ok(hits)
}

/// A change of the stored coordination data.
#[derive(Clone, Debug)]
pub enum Cmd {
    SaveTest(CoordTest),
    DeleteTest(String),
    /// The hits of a run and the sources read for it.
    Store { test: String, hits: Vec<CoordHit>, loaded: BTreeSet<String> },
    /// Accept (with who and why) or reopen the clashes of these pair keys.
    Status { test: String, pairs: Vec<(String, String)>, accept: bool, by: String, why: String },
    /// The person to solve them and a comment for their history.
    Review { test: String, pairs: Vec<(String, String)>, assignee: Option<String>, comment: Option<String>, by: String },
    /// Assignees and comments of the issues made from the groups.
    TakeIssues(String),
    /// Discipline name and colour of one model.
    Source { key: String, source: CoordSource },
}

/// The one way the window and the assistant write coordination data: one undo step.
pub fn apply(ed: &mut crate::editor::Editor, c: Cmd) -> Result<(), String> {
    let rec = crate::tools::Rec::new("coordination", move |m: &mut Model| {
        match &c {
            Cmd::SaveTest(t) => m.coord_save_test(t)?,
            Cmd::DeleteTest(name) => m.coord_delete_test(name)?,
            Cmd::Store { test, hits, loaded } => {
                m.coord_store(test, hits.clone(), loaded)?;
            }
            Cmd::Status { test, pairs, accept, by, why } => {
                m.coord_accept(test, pairs, *accept, by, why)?;
            }
            Cmd::Review { test, pairs, assignee, comment, by } => {
                m.coord_review(test, pairs, assignee.as_deref(), comment.as_deref(), by)?;
            }
            Cmd::TakeIssues(test) => {
                m.coord_take_issues(test)?;
            }
            Cmd::Source { key, source } => m.coord_set_source(key, source)?,
        }
        Ok(1)
    });
    ed.apply_remark(rec).map_err(|e| e.to_string())
}

pub mod window;

#[cfg(test)]
mod tests;
