// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Background link load: .ifc by import into a separate model, .rvt via a bridge (like "Import"),
//! then element bodies by level (the same meshes the host 3D builds) and wall axes for snaps.
//! All in its own thread: the UI thread receives ready data in [`LoadJob::poll`]. With the cache (`cache`)
//! a reopen reads bodies from the cache file with no import; the render source (`source`)
//! is built here too, not on the UI thread.

use crate::fault::Said as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use ddc_io::bridge::{self, TrustStore};
use ddc_model::discipline::Role;
use ddc_model::links::Body;
use ddc_model::Model;

use super::bodies;
use crate::edit3d::pick::{Cat, Target};
use crate::editor::{Editor, Sel};

/// A link element: kind (its table, see `bodies::kind_of`; `mep_run` comes with its fittings,
/// `join` is a wall joint filler), id in the link model, source guid ('' if none), what it is
/// among the building services, body in the link world.
pub struct Elem {
    pub kind: &'static str,
    pub id: i64,
    pub guid: String,
    /// `mep_run.domain` of a run, else empty.
    pub domain: &'static str,
    /// Type name and number, for lists a person reads.
    pub name: String,
    pub role: Role,
    pub body: Body,
}

/// A link wall axis (link world): ends, bottom and top elevations, half thickness, where the
/// body lies across the axis (`mid`, as `SnapWall::mid`) and the arc bulge (0: straight).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkWall {
    /// Row of the wall in the link model.
    pub id: i64,
    pub a: (f64, f64),
    pub b: (f64, f64),
    pub z0: f64,
    pub z1: f64,
    pub half: f64,
    pub mid: f64,
    pub bulge: f64,
}

pub struct LinkData {
    /// Levels in the link model (the model itself is not kept in memory).
    pub levels: usize,
    /// Where the file says it lies; the default when it says nothing.
    pub site: ddc_model::SiteProps,
    /// Low and high corner of all bodies, link world; `None` without bodies.
    pub extent: Option<[[f64; 3]; 2]>,
    pub elems: Arc<Vec<Elem>>,
    /// Low and high corner of every element, link world: a pick looks at few bodies.
    pub boxes: Vec<[[f64; 3]; 2]>,
    pub walls: Vec<LinkWall>,
    /// Its own render source: shapes and placements, separate from the host scene.
    pub source: Arc<super::source::Source>,
    /// Cache file name in the `<project>.links` folder (None means no cache).
    pub cache: Option<String>,
    /// Read from the cache (no import).
    pub hit: bool,
}

/// Where and how to cache: the cache folder and whether to recompute the source hash.
#[derive(Clone, Debug)]
pub struct CacheUse {
    pub dir: PathBuf,
    pub rehash: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LoadError {
    /// The .rvt module is not installed or not signed.
    NoModule,
    Failed(String),
}

/// What a load is counting: the source as the bridge reads it, or levels (then the parts of all levels at once) whose bodies are built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Read,
    Bodies,
}

enum Msg {
    Progress(Phase, u64, u64),
    Done(Result<LinkData, LoadError>),
}

pub struct LoadJob {
    pub cancel: Arc<AtomicBool>,
    /// (phase, done, total); reading an .ifc has no count: (0, 0).
    pub progress: (Phase, u64, u64),
    rx: Receiver<Msg>,
}

/// Nobody can take the result any more: the thread stops reading.
impl Drop for LoadJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl LoadJob {
    pub fn start(
        path: PathBuf,
        format: String,
        module: Option<(PathBuf, TrustStore)>,
        cache: Option<CacheUse>,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let c = cancel.clone();
        let tx_panic = tx.clone();
        // reads the linked file into memory; the host model is not touched
        let _ = crate::jobs::spawn_guarded(
            "link-load",
            move || {
                let r = load(&path, &format, module, cache.as_ref(), &c, &mut |p, d, t| {
                    let _ = tx.send(Msg::Progress(p, d, t));
                });
                let _ = tx.send(Msg::Done(r));
            },
            move |msg| {
                let _ = tx_panic.send(Msg::Done(Err(LoadError::Failed(msg))));
            },
        );
        Self {
            cancel,
            progress: (Phase::Read, 0, 0),
            rx,
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Some means the thread finished.
    pub fn poll(&mut self) -> Option<Result<LinkData, LoadError>> {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Progress(p, d, t)) => self.progress = (p, d, t),
                Ok(Msg::Done(r)) => return Some(r),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return Some(Err(LoadError::Failed(crate::jobs::internal_error())))
                }
            }
        }
    }
}

fn failed(e: impl std::fmt::Display + 'static) -> LoadError {
    LoadError::Failed(e.in_words())
}

/// Reads a link (called in a background thread): from the cache if it exists and matches the
/// source content and import version, otherwise by import with a cache write.
pub fn load(
    path: &Path,
    format: &str,
    module: Option<(PathBuf, TrustStore)>,
    cache: Option<&CacheUse>,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(Phase, u64, u64),
) -> Result<LinkData, LoadError> {
    let mdir = module.as_ref().map(|m| m.0.clone());
    let key = cache.and_then(|c| {
        let hash = super::cache::content_hash(&c.dir, path, c.rehash).ok()?;
        let importer = super::cache::importer(format, mdir.as_deref());
        Some(super::cache::Key { hash, importer })
    });
    if let (Some(c), Some(k)) = (cache, &key) {
        if let Some(hit) = super::cache::read(&c.dir, k) {
            let mut d = finish(hit.elems, hit.walls, hit.levels);
            d.site = hit.site;
            d.cache = Some(k.file_name());
            d.hit = true;
            return Ok(d);
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(failed(crate::jobs::CANCELLED));
    }
    let m = import(path, format, module, cancel, &mut |d, n| progress(Phase::Read, d, n))?;
    let stop = cancel.clone();
    let mut step = |d: u64, n: u64, _: &str| {
        progress(Phase::Bodies, d, n);
        !stop.load(Ordering::Relaxed)
    };
    let (m, elems, walls, levels) = derive_all(m, &mut step).map_err(failed)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(failed(crate::jobs::CANCELLED));
    }
    let mut name = None;
    if let (Some(c), Some(k)) = (cache, &key) {
        name = super::cache::write(&c.dir, path, k, &m, &elems, &walls, levels).ok();
        if let Some(n) = &name {
            super::cache::evict(&c.dir, std::slice::from_ref(n), super::cache::limit());
        }
    }
    let site = m.site().unwrap_or_default();
    drop(m);
    let mut d = finish(elems, walls, levels);
    d.site = site;
    d.cache = name;
    Ok(d)
}

fn import(
    path: &Path,
    format: &str,
    module: Option<(PathBuf, TrustStore)>,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Model, LoadError> {
    let mut m = Model::open(":memory:").map_err(failed)?;
    match format {
        "ifc" => {
            let ctl = crate::jobs::Progress::watching(cancel.clone());
            ddc_io::ifc::import_ifc_path_ctl(&mut m, path, &ctl).map_err(failed)?;
        }
        "rvt" => {
            let Some((dir, trust)) = module else {
                return Err(LoadError::NoModule);
            };
            let o = bridge::RunOptions {
                cancel: Some(cancel.clone()),
                ..Default::default()
            };
            let frames =
                bridge::collect_trusted(&dir, &trust, path, &o, &mut |p| progress(p.done, p.total))
                    .map_err(failed)?;
            bridge::import_frames(&mut m, path, frames).map_err(failed)?;
        }
        f => return Err(failed(format!("unsupported link format '{f}'"))),
    }
    Ok(m)
}

/// Kind and id of a host element for the clash list.
pub fn host_key(s: Sel) -> (&'static str, i64) {
    let t = Target::from_sel(s);
    (t.and_then(|t| bodies::kind_of(t.cat)).unwrap_or("mesh"), t.map_or(0, |t| t.id))
}

fn link_walls(m: &Model) -> Result<Vec<LinkWall>, ddc_model::Error> {
    let mut st = m.sql().prepare(
        "SELECT w.ax, w.ay, w.bx, w.by, lv.elevation + w.base_offset, w.height, \
         COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), 0), \
         w.offset0, w.bulge, w.id FROM wall w JOIN level lv ON lv.id=w.level ORDER BY w.id",
    )?;
    let rows = st.query_map([], |r| {
        let z0: f64 = r.get(4)?;
        let h: f64 = r.get(5)?;
        let t: f64 = r.get(6)?;
        let off0: Option<f64> = r.get(7)?;
        Ok(LinkWall {
            id: r.get(9)?,
            a: (r.get(0)?, r.get(1)?),
            b: (r.get(2)?, r.get(3)?),
            z0,
            z1: z0 + h,
            half: t / 2.0,
            mid: ddc_model::wall_offset0_or_centred(off0, t) + t / 2.0,
            bulge: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn guids(m: &Model) -> HashMap<(String, i64), String> {
    m.sql()
        .prepare("SELECT kind, ref, guid FROM ext_ref")
        .and_then(|mut st| {
            st.query_map([], |r| {
                let guid = ddc_model::ifc_guid(&r.get::<_, String>(2)?).to_string();
                Ok(((r.get(0)?, r.get(1)?), guid))
            })?
            .collect()
        })
        .unwrap_or_default()
}

/// Imported bodies and components that are not the building itself.
/// Domain of every network run, by id.
pub(super) fn domains(m: &Model) -> Result<HashMap<i64, &'static str>, ddc_model::Error> {
    let mut st = m.sql().prepare("SELECT id, domain FROM mep_run")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = HashMap::new();
    for r in rows {
        let (id, d) = r?;
        out.insert(id, ddc_geom::mep::Domain::parse(&d).map_or("", |d| d.name()));
    }
    Ok(out)
}

/// Type name (or own name) by (table, id), for the tables that have one.
pub(super) fn type_names(m: &Model) -> Result<HashMap<(String, i64), String>, ddc_model::Error> {
    let mut out = HashMap::new();
    for (table, sql) in [
        ("wall", "SELECT e.id, t.name FROM wall e JOIN wall_type t ON t.id=e.wtype"),
        ("slab", "SELECT e.id, t.name FROM slab e JOIN slab_type t ON t.id=e.stype"),
        ("comp", "SELECT e.id, t.name FROM comp e JOIN comp_type t ON t.id=e.ctype"),
        ("mesh", "SELECT id, name FROM mesh"),
    ] {
        let mut st = m.sql().prepare(sql)?;
        for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            let (id, name) = r?;
            out.insert((table.to_string(), id), name);
        }
    }
    Ok(out)
}

/// What a list calls an element: its type name, when it has one, and its number.
pub(super) fn shown_name(names: &HashMap<(String, i64), String>, table: &str, id: i64) -> String {
    match names.get(&(table.to_string(), id)).map(|n| n.trim()) {
        Some(n) if !n.is_empty() => format!("{n} #{id}"),
        _ => format!("#{id}"),
    }
}

fn roles(m: &Model) -> Result<HashMap<(&'static str, i64), Role>, ddc_model::Error> {
    let mut out = HashMap::new();
    let mut st = m.sql().prepare("SELECT id, category FROM mesh")?;
    for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (id, class) = r?;
        out.insert(("mesh", id), Role::of_class(&class));
    }
    let mut family: HashMap<i64, Role> = HashMap::new();
    let mut st = m.sql().prepare("SELECT c.id, t.family FROM comp c JOIN comp_type t ON t.id=c.ctype")?;
    for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (id, f) = r?;
        let role = family
            .entry(f)
            .or_insert_with(|| m.family(f).map_or(Role::Building, |f| Role::of_family(&f)));
        out.insert(("comp", id), *role);
    }
    out.retain(|_, r| *r != Role::Building);
    Ok(out)
}

/// Link data from a model without the cache (bodies, wall axes, render source).
pub fn build(model: Model) -> Result<LinkData, ddc_model::Error> {
    let (m, elems, walls, levels) = derive_all(model, &mut |_, _, _| true)?;
    let mut d = finish(elems, walls, levels);
    d.site = m.site()?;
    Ok(d)
}

/// The render source is built here, in the background load thread.
pub(super) fn finish(elems: Vec<Elem>, walls: Vec<LinkWall>, levels: usize) -> LinkData {
    let source = Arc::new(super::source::build(&elems));
    let corners = |b: &Body| {
        b.pos.iter().fold([[f64::MAX; 3], [f64::MIN; 3]], |[lo, hi], p| {
            [std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k]))]
        })
    };
    let boxes: Vec<[[f64; 3]; 2]> = elems.iter().map(|e| corners(&e.body)).collect();
    let extent = boxes.iter().filter(|b| b[0][0] <= b[1][0]).copied().reduce(|a, b| {
        [std::array::from_fn(|k| a[0][k].min(b[0][k])), std::array::from_fn(|k| a[1][k].max(b[1][k]))]
    });
    LinkData {
        levels,
        site: Default::default(),
        extent,
        boxes,
        elems: Arc::new(elems),
        walls,
        source,
        cache: None,
        hit: false,
    }
}

type Derived = (Model, Vec<Elem>, Vec<LinkWall>, usize);

/// Element bodies across all levels of the link model (link world), wall axes, level count;
/// the model is returned for the cache write.
fn derive_all(model: Model, step: &mut dyn FnMut(u64, u64, &str) -> bool) -> Result<Derived, ddc_model::Error> {
    let walls = link_walls(&model)?;
    let ids = guids(&model);
    let roles = roles(&model)?;
    let domains = domains(&model)?;
    let names = type_names(&model)?;
    let mut le = Editor::new_in_memory()?;
    le.model = model;
    let mut elems: Vec<Elem> = vec![];
    let mut at: HashMap<(&'static str, i64, u32), usize> = HashMap::new();
    for it in bodies::collect(&mut le, step)? {
        // a curtain wall is one element with its panels
        let (id, sub) = it.target.map_or((it.level, 0), |t| (t.id, if t.cat == Cat::Panel { 0 } else { t.sub }));
        if let Some(&i) = at.get(&(it.kind, id, sub)) {
            bodies::join(&mut elems[i].body, it.body);
            continue;
        }
        at.insert((it.kind, id, sub), elems.len());
        elems.push(Elem {
            kind: it.kind,
            id,
            guid: ids.get(&(it.kind.to_string(), id)).cloned().unwrap_or_default(),
            name: shown_name(&names, it.kind, id),
            domain: domains.get(&id).copied().filter(|_| it.kind == "mep_run").unwrap_or(""),
            role: match it.kind {
                "mep_run" => Role::Service,
                k => roles.get(&(k, id)).copied().unwrap_or(Role::Building),
            },
            body: it.body,
        });
    }
    let n_levels = le.levels().len();
    let model = std::mem::replace(&mut le.model, Model::open(":memory:")?);
    Ok((model, elems, walls, n_levels))
}
