// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Networks: runs (duct, pipe, tray, conduit) — a chain of points, Enter or a click on a network;
//! elbows and tees are placed by the model; fixtures — library components connected to a system;
//! connect/disconnect; auto-route. Each action is a single `run_op`.

use crate::fault::Said as _;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;

use super::ui::num;
use super::{component, Active, Kind, Opts};
use crate::editor::{Editor, OpFn};
use ddc_geom::{v2, V2};
use ddc_model::{
    routed_points, CompCategory, DeviceSpec, MepDomain, MepHit, MepSection, MepShape, MepSnapSet,
    Model, PipeMaterial, RouteEnd, RouteSpec, RunSpec, SystemKind, WorldPort,
};
use super::mep_color::{active_theme, system_dropdown, system_items, Mark, SWATCH_PX};
use crate::units::{fmt_num_lang, Units};
use ddc_ui::i18n::{Catalog, Lang};
use ddc_ui::theme::control;
use ddc_ui::widgets;
use egui::{self, Color32};

/// Network tool state.
#[derive(Default)]
pub struct MepTool {
    /// Snapshot of pick points for a model revision.
    snap: Option<(u64, Arc<MepSnapSet>)>,
    /// What is under the cursor.
    pub hit: Option<MepHit>,
    first: Option<MepHit>,
    last: Option<MepHit>,
    /// System to connect to; None — the fixture is placed unconnected.
    pub system: Option<i64>,
    /// The user's own size and the one taken from the run the chain starts on.
    lent: Option<(Size, Size)>,
    /// The user's own elevation above the level and that of the network the chain starts on.
    lent_z: Option<(f64, f64)>,
    /// Per point of the chain, absolute: its elevation and the one the options had after it.
    zs: Vec<(f64, f64)>,
}

/// Width, depth, round, nominal size, pipe material, insulation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Size(f64, f64, bool, u32, u8, f64);

impl Size {
    pub(crate) fn of(o: &Opts) -> Size {
        Size(o.width, o.depth, o.duct_round, o.dn, o.pipe_mat, o.insulation)
    }

    pub(crate) fn put(self, o: &mut Opts) {
        (o.width, o.depth, o.duct_round, o.dn, o.pipe_mat, o.insulation) = (self.0, self.1, self.2, self.3, self.4, self.5);
    }
}

impl MepTool {
    /// The options hold what a network lent for one run: not the user's choice to remember.
    pub fn lends(&self) -> bool {
        self.lent.is_some() || self.lent_z.is_some()
    }
    pub fn clear_path(&mut self) {
        self.first = None;
        self.last = None;
    }
    pub fn drop_last(&mut self) {
        self.last = None;
    }
    /// Elevation of the network the chain starts on.
    pub fn start_z(&self) -> Option<f64> {
        self.first.as_ref().map(|h| h.at().2)
    }
}

/// Domain a run tool draws.
fn tool_domain(kind: Kind) -> MepDomain {
    match kind {
        Kind::Duct => MepDomain::Duct,
        Kind::Pipe => MepDomain::Pipe,
        _ => MepDomain::CableTray,
    }
}

/// Name key and kind of the system created when the user picked none.
fn default_system(kind: Kind) -> (&'static str, SystemKind) {
    match kind {
        Kind::Duct => ("mep.sys.duct", SystemKind::SupplyAir),
        Kind::Pipe => ("mep.sys.pipe", SystemKind::ColdWater),
        _ => ("mep.sys.tray", SystemKind::Power),
    }
}

/// Name of the system a run tool makes when none is picked.
pub(crate) fn new_system_name(kind: Kind, cat: &ddc_ui::Catalog) -> String {
    cat.t(default_system(kind).0)
}

/// Systems of the model the tool can draw into.
pub(crate) fn fitting_systems(ed: &Editor, kind: Kind) -> Vec<ddc_model::MepSystem> {
    let d = tool_domain(kind);
    ed.model
        .mep_systems()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.kind.domains().contains(&d))
        .collect()
}

/// System the run is drawn into: the picked one, else the default for the tool (created by name).
fn system(ed: &Editor, a: &Active) -> (String, SystemKind) {
    let picked = a
        .mep
        .system
        .and_then(|id| fitting_systems(ed, a.kind).into_iter().find(|s| s.id == id));
    match picked {
        Some(s) => (s.name, s.kind),
        None => {
            let (key, kind) = default_system(a.kind);
            (a.t(key), kind)
        }
    }
}

/// Pipe material chosen in the options bar.
pub fn material(o: &Opts) -> PipeMaterial {
    PipeMaterial::ALL
        .get(o.pipe_mat as usize)
        .copied()
        .unwrap_or(PipeMaterial::Steel)
}

/// Duct section from the options: round when `duct_round` (width is the diameter), else rectangle.
fn duct_shape(o: &Opts) -> MepShape {
    if o.duct_round {
        MepShape::Round { d: o.width }
    } else {
        MepShape::Rect {
            w: o.width,
            h: o.depth,
        }
    }
}

/// The family categories a point tool places.
pub fn categories(kind: Kind) -> &'static [CompCategory] {
    match kind {
        Kind::Terminal => &[CompCategory::AirTerminal],
        Kind::Fixture => &[CompCategory::Plumbing],
        Kind::Light => &[CompCategory::Lighting],
        Kind::Equipment => &[CompCategory::Equipment],
        _ => &[CompCategory::Electrical, CompCategory::Equipment],
    }
}

/// "Family : Type" labels for the point tools, the first is the default: the tool's own category
/// before the others it takes, in each the types of the project before the rest.
pub fn device_labels(ed: &Editor, kind: Kind) -> Vec<String> {
    let wanted = categories(kind);
    let place = |c: CompCategory| wanted.iter().position(|w| *w == c).unwrap_or(wanted.len());
    let mut out: Vec<((usize, bool), String)> = vec![];
    for f in ddc_model::library().unwrap_or_default().iter().filter(|f| wanted.contains(&f.category)) {
        out.extend(f.types.iter().map(|t| ((place(f.category), true), format!("{} : {}", f.name, t.name))));
    }
    for it in crate::fam_pick::list(
        &ed.model,
        ed.cache_key(),
        crate::fam_pick::Scope::Cats(wanted),
    )
    .iter()
    {
        let (label, rank) = (it.label(), (place(it.category), it.type_id.is_none()));
        match out.iter_mut().find(|x| x.1 == label) {
            Some(x) => x.0 = rank,
            None => out.push((rank, label)),
        }
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

/// Height above its level at which a run or route tool draws: of the network the chain starts
/// on, else the elevation of the options.
pub fn height(a: &Active) -> Option<f64> {
    let draws = a.kind.is_run() || a.kind == Kind::Route;
    if a.kind.is_run() && (a.pts.len() > 1 || changed(a)) {
        return Some(a.opts.z);
    }
    draws.then(|| a.mep.start_z().map_or(a.opts.z, |z| z - a.elevation))
}

/// Outer section size in plan (preview band width), m.
pub fn plan_width(a: &Active) -> f64 {
    match a.kind {
        Kind::Pipe => material(&a.opts).by_dn(a.opts.dn).map_or(0.06, |s| s.od),
        Kind::Conduit => a.opts.dn as f64 / 1000.0,
        _ => a.opts.width,
    }
}

pub fn run(a: &Active, sys: i64, pts: &[V2]) -> Result<RunSpec, ddc_model::Error> {
    let z = a.elevation + a.opts.z;
    let p3: Vec<(f64, f64, f64)> = pts.iter().map(|p| (p.x, p.y, z)).collect();
    let rect = MepShape::Rect {
        w: a.opts.width,
        h: a.opts.depth,
    };
    let round = MepShape::Round {
        d: a.opts.dn as f64 / 1000.0,
    };
    let mut r = match a.kind {
        Kind::Pipe => RunSpec::pipe(sys, a.level, material(&a.opts), a.opts.dn, p3)?,
        Kind::Duct => RunSpec::new(
            sys,
            a.level,
            MepSection::new(MepDomain::Duct, duct_shape(&a.opts)),
            p3,
        ),
        Kind::Conduit => RunSpec::new(sys, a.level, MepSection::new(MepDomain::Conduit, round), p3),
        _ => RunSpec::new(
            sys,
            a.level,
            MepSection::new(MepDomain::CableTray, rect),
            p3,
        ),
    };
    r.slope = a.opts.slope;
    r.section.insulation = a.opts.insulation;
    Ok(r)
}

fn op(
    ed: &mut Editor,
    a: &Active,
    f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static,
) -> bool {
    match ed.run_op(OpFn(Arc::new(f))) {
        Ok(()) => {
            ed.status = Some(if a.kind == Kind::Disconnect {
                a.t("mep.disconnected")
            } else {
                a.cat.tf(
                    "tool.done",
                    &[("what", &a.t(&format!("tool.{}", a.kind.key())))],
                )
            });
            ed.tool.layer.sync(&ed.model, ed.level, ed.revision, ed.hosted);
            true
        }
        Err(e) => {
            ed.status = Some(format!(
                "{}: {}",
                a.t("tool.err.model"),
                crate::mep_browser::err_text(&a.cat, &e)
            ));
            false
        }
    }
}

/// More runs and elements near a new run than this are not checked: the click would wait.
const CLASH_AT_ONCE: usize = 1500;

/// What the status line says about the structure and the run just written: (message, count).
pub(crate) fn crossing(ed: &Editor, run: i64) -> Vec<(&'static str, Option<usize>)> {
    let mut say = vec![];
    match ed.model.mep_run_clashes(run, 1e-4, CLASH_AT_ONCE) {
        Ok(Some(n)) if n > 0 => say.push(("clash.title", Some(n))),
        Ok(Some(_)) => {}
        _ => say.push(("mep.clash.skipped", None)),
    }
    if ed.model.links().is_ok_and(|l| !l.is_empty()) {
        say.push(("mep.clash.links", None));
    }
    say
}

/// One more thing the status line says after what was done.
pub(crate) fn add_status(ed: &mut Editor, more: &str) {
    let done = ed.status.take();
    ed.status = Some(done.map_or_else(|| more.to_string(), |s| format!("{s} \u{b7} {more}")));
}

/// Cursor snap to a network: connection, segment end, point on the axis of its own network kind.
pub fn snap(ed: &Editor, a: &mut Active, p: V2) {
    a.mep.hit = None;
    if !a.kind.snaps_network() {
        return;
    }
    let set = match &a.mep.snap {
        Some((rev, s)) if *rev == ed.revision => s.clone(),
        _ => {
            let Ok(s) = ed.model.mep_snap_set() else {
                return;
            };
            let s = Arc::new(s);
            a.mep.snap = Some((ed.revision, s.clone()));
            s
        }
    };
    let kind = a.kind;
    let want = a.mep.first.as_ref().and_then(MepHit::system);
    let keep = move |d: MepDomain, sys: Option<i64>| {
        let fits = match kind {
            Kind::Duct => d == MepDomain::Duct,
            Kind::Pipe => d == MepDomain::Pipe,
            Kind::Tray | Kind::Conduit => {
                matches!(d, MepDomain::CableTray | MepDomain::Conduit)
            }
            _ => true,
        };
        fits && (sys.is_none() || want.is_none() || sys == want)
    };
    // a network below the floor (drainage) is also pickable from the level plan
    let zs = (a.elevation - 1.0, a.above.map_or(f64::INFINITY, |l| l.1));
    let (x, y) = (p.x, p.y);
    a.mep.hit = set.pick((x, y), ed.tool.radius, zs, &keep);
    if let Some(h) = &a.mep.hit {
        let (hx, hy, _) = h.at();
        a.cur = v2(hx, hy);
    }
}

/// The last point was taken back.
pub(crate) fn taken_back(a: &mut Active) {
    if a.pts.is_empty() {
        end_chain(a);
    } else {
        a.mep.drop_last();
    }
}

/// The elevation was changed after the last point: a riser stands there.
pub(crate) fn changed(a: &Active) -> bool {
    let last = a.pts.len().checked_sub(1).and_then(|i| a.mep.zs.get(i));
    a.kind.is_run() && last.is_some_and(|z| (a.elevation + a.opts.z - z.1).abs() > 1e-6)
}

/// Elevation above the level of the last point.
pub(crate) fn last_z(a: &Active) -> Option<f64> {
    let i = a.pts.len().checked_sub(1)?;
    a.mep.zs.get(i).map(|z| z.0 - a.elevation)
}

/// The whole chain moves by what the elevation was changed after its last point. A start on a
/// network stays there, the riser stands at it.
pub(crate) fn lift(a: &mut Active) {
    let now = a.elevation + a.opts.z;
    let Some(dz) = a.pts.len().checked_sub(1).and_then(|i| a.mep.zs.get(i)).map(|z| now - z.1) else { return };
    let held = a.mep.first.is_some();
    for (i, z) in a.mep.zs.iter_mut().enumerate() {
        if i > 0 || !held {
            z.0 += dz;
        }
        z.1 += dz;
    }
}

/// Axis of the chain through `pts`, absolute z: each leg at the elevation its end was placed with,
/// a point past the chain at that of the options, a riser where two elevations meet.
fn axis(a: &Active, pts: &[V2]) -> Vec<(f64, f64, f64)> {
    let z = |i: usize| a.mep.zs.get(i).filter(|_| i < a.pts.len()).map_or(a.elevation + a.opts.z, |z| z.0);
    let mut out: Vec<(f64, f64, f64)> = vec![];
    for (i, p) in pts.iter().enumerate() {
        if let Some(&(x, y, was)) = out.last() {
            if (was - z(i)).abs() > 1e-6 {
                out.push((x, y, z(i)));
            }
        }
        out.push((p.x, p.y, z(i)));
    }
    out
}

/// Axis of the draft with the cursor at `to`, z above the level.
pub(crate) fn draft(a: &Active, to: V2) -> Vec<(f64, f64, f64)> {
    let pts: Vec<V2> = a.pts.iter().copied().chain([to]).collect();
    axis(a, &pts).into_iter().map(|p| (p.0, p.1, p.2 - a.elevation)).collect()
}

/// The chain is written or dropped: the user's own size and elevation are back, unless others were
/// chosen for it.
pub(crate) fn end_chain(a: &mut Active) {
    a.mep.clear_path();
    a.mep.zs.clear();
    if let Some((own, taken)) = a.mep.lent_z.take() {
        if a.opts.z == taken {
            a.opts.z = own;
        }
    }
    if let Some((own, taken)) = a.mep.lent.take() {
        if Size::of(&a.opts) == taken {
            own.put(&mut a.opts);
        }
    }
}

/// The run of the tool's own kind the chain starts on: a tray on a conduit has no size to take.
fn start_run(ed: &Editor, a: &Active) -> Option<RunSpec> {
    let Some(MepHit::RunEnd { run, .. } | MepHit::RunMid { run, .. }) = a.mep.first else { return None };
    let own = match a.kind {
        Kind::Duct => MepDomain::Duct,
        Kind::Pipe => MepDomain::Pipe,
        Kind::Conduit => MepDomain::Conduit,
        Kind::Tray => MepDomain::CableTray,
        _ => return None,
    };
    ed.model.mep_run(run).ok().filter(|r| r.section.domain == own)
}

/// The option bar shows the size of the run or connector the chain starts on.
fn take_size(ed: &Editor, a: &mut Active) {
    let own = Size::of(&a.opts);
    if let Some(MepHit::Port(p)) = &a.mep.first {
        if !port_size(&mut a.opts, a.kind, p) {
            return;
        }
    } else {
        let Some(r) = start_run(ed, a) else { return };
        size_from(&mut a.opts, &r);
        if a.kind == Kind::Conduit {
            a.opts.dn = (r.section.shape.wh().0 * 1000.0).round() as u32;
        }
    }
    a.mep.lent = Some((own, Size::of(&a.opts)));
}

/// The size of connector `p` in the options of the run tool `kind`; false: it says none for it.
pub(crate) fn port_size(o: &mut Opts, kind: Kind, p: &WorldPort) -> bool {
    let mm = (p.size * 1000.0).round() as u32;
    match (kind, p.domain) {
        (Kind::Duct, MepDomain::Duct) | (Kind::Tray, MepDomain::CableTray) => match p.height {
            Some(h) => (o.width, o.depth, o.duct_round) = (p.size, h, false),
            None if kind == Kind::Duct => (o.width, o.duct_round) = (p.size, true),
            None => return false,
        },
        (Kind::Pipe, MepDomain::Pipe) => {
            let Some(size) = material(o).sizes().into_iter().find(|s| s.dn >= mm) else { return false };
            o.dn = size.dn;
        }
        (Kind::Conduit, MepDomain::Conduit) => o.dn = mm,
        _ => return false,
    }
    true
}

/// The option bar shows the elevation of the run the chain starts on; a connection keeps the user's
/// own, unless a vertical joint to it has no room.
fn take_z(a: &mut Active) {
    let Some(h) = &a.mep.first else { return };
    let own = a.opts.z;
    let z = h.at().2 - a.elevation;
    let room = || run(a, 0, &[]).map_or(0.0, |r| r.min_leg());
    if matches!(h, MepHit::Port(_)) && (z - own).abs() >= room() {
        return;
    }
    a.opts.z = z;
    a.mep.lent_z = Some((own, z));
}

/// Chain click before a point is added; true — a point on a network finishes the run.
pub fn on_point(ed: &Editor, a: &mut Active) -> bool {
    let hit = a.mep.hit.clone();
    let ends = hit.is_some() && !a.pts.is_empty();
    if a.pts.is_empty() {
        a.mep.first = hit.clone();
        take_size(ed, a);
        take_z(a);
    }
    let z = a.elevation + a.opts.z;
    let at = a.mep.start_z().filter(|_| a.pts.is_empty()).unwrap_or(z);
    a.mep.zs.truncate(a.pts.len());
    a.mep.zs.push((at, z));
    a.mep.last = hit;
    ends
}

/// Write the run. Ends on a network set the system and elevation: the system comes from the segment,
/// a start on a segment carries the run at its elevation; a port or another elevation, also one set
/// between two points, makes a vertical joint. The section is that of the start run, unless another size was chosen.
pub fn draw(ed: &mut Editor, a: &mut Active, pts: &[V2]) -> bool {
    let (first, last) = (a.mep.first.clone(), a.mep.last.clone());
    let (name, kind) = draw_system(ed, a, [first.as_ref(), last.as_ref()]);
    let mut spec = match run(a, 0, pts) {
        Ok(s) => s,
        Err(e) => {
            ed.status = Some(format!("{}: {e}", a.t("tool.err.model"), e = e.in_words()));
            return false;
        }
    };
    let min_leg = spec.min_leg();
    if a.mep.lent.is_some_and(|(_, taken)| taken == Size::of(&a.opts)) {
        if let Some(r) = start_run(ed, a) {
            (spec.section, spec.material, spec.dn, spec.bend) = (r.section, r.material, r.dn, r.bend);
        }
    }
    spec.points = axis(a, pts);
    if changed(a) {
        let end = pts.last().map(|p| (p.x, p.y, a.elevation + a.opts.z));
        spec.points.extend(end);
    }
    if first.is_some() || last.is_some() {
        spec.points = sloped(&spec.points, a.opts.slope);
        spec.slope = 0.0;
        if let Some(h) = &last {
            meet(&mut spec.points, h.at().2, min_leg);
        }
    }
    let apart = unfit(kind, [first.as_ref(), last.as_ref()]) || elsewhere(ed, &name, [first.as_ref(), last.as_ref()]);
    let new = Arc::new(AtomicI64::new(0));
    let written = new.clone();
    let done = op(ed, a, move |m| {
        written.store(m.mep_draw(&name, kind, &spec)?, Ordering::Relaxed);
        Ok(())
    });
    if done {
        if apart {
            add_status(ed, &a.t("mep.err.wrong_system"));
        }
        for (key, n) in crossing(ed, new.load(Ordering::Relaxed)) {
            add_status(ed, &n.map_or_else(|| a.t(key), |n| format!("{}: {n}", a.t(key))));
        }
        end_chain(a);
    }
    done
}

/// System a drawn run goes into: the network at an end, else the picked or default one.
pub(crate) fn draw_system(ed: &Editor, a: &Active, ends: [Option<&MepHit>; 2]) -> (String, SystemKind) {
    let on_net = ends.into_iter().flatten().find_map(MepHit::system);
    let found = on_net.and_then(|id| {
        let all = ed.model.mep_systems().unwrap_or_default();
        all.into_iter().find(|s| s.id == id)
    });
    match found {
        Some(s) => (s.name, s.kind),
        None => port_system(ed, a, ends).unwrap_or_else(|| system(ed, a)),
    }
}

/// The system the connector at an end is already linked to.
fn linked_system(ed: &Editor, hit: &MepHit) -> Option<ddc_model::MepSystem> {
    let MepHit::Port(p) = hit else { return None };
    let links = ed.model.mep_port_links(None).ok()?;
    let id = links.into_iter().find(|l| l.comp == p.comp && l.connector == p.name)?.system?;
    let found = ed.model.mep_systems().ok()?.into_iter().find(|s| s.id == id)?;
    found.kind.domains().contains(&p.domain).then_some(found)
}

/// A connector at an end belongs to another system than the run: it is not moved to the run's.
pub(crate) fn elsewhere(ed: &Editor, system: &str, ends: [Option<&MepHit>; 2]) -> bool {
    ends.into_iter().flatten().any(|h| linked_system(ed, h).is_some_and(|s| s.name != system))
}

/// The system the connector at an end asks for: the one it is linked to, else the picked one if it
/// is of that kind, else the first of the model, else a new one named after the kind.
fn port_system(ed: &Editor, a: &Active, ends: [Option<&MepHit>; 2]) -> Option<(String, SystemKind)> {
    if let Some(s) = ends.into_iter().flatten().find_map(|h| linked_system(ed, h)) {
        return Some((s.name, s.kind));
    }
    let want = ends.into_iter().flatten().find_map(|h| match h {
        MepHit::Port(p) => p.system,
        _ => None,
    })?;
    let picked = system(ed, a);
    if picked.1 == want {
        return Some(picked);
    }
    let found = ed.model.mep_systems().unwrap_or_default().into_iter().find(|s| s.kind == want);
    Some(found.map_or_else(|| (a.t(&format!("mep.kind.{}", want.name())), want), |s| (s.name, s.kind)))
}

/// A connector at an end does not take a system of this kind: the run is written, not joined there.
pub(crate) fn unfit(kind: SystemKind, ends: [Option<&MepHit>; 2]) -> bool {
    ends.into_iter().flatten().any(|h| match h {
        MepHit::Port(p) => !(kind.domains().contains(&p.domain) && p.system.is_none_or(|k| k == kind)),
        _ => false,
    })
}

/// Run drawn in 3D: with `first.1` the section of the run it starts on, else the tool options;
/// axis points as given (absolute z) with the slope of the options. An end on a network at another elevation gets a vertical joint (as in plan).
pub(crate) fn spec_3d(
    ed: &Editor,
    a: &Active,
    (first, own): (Option<&MepHit>, bool),
    last: Option<&MepHit>,
    pts: &[(f64, f64, f64)],
) -> Result<(String, SystemKind, RunSpec), ddc_model::Error> {
    let (name, kind) = draw_system(ed, a, [first, last]);
    let from_run = match first {
        Some(MepHit::RunEnd { run, .. } | MepHit::RunMid { run, .. }) if own => ed.model.mep_run(*run).ok(),
        _ => None,
    };
    let mut spec = match from_run {
        Some(r) => RunSpec {
            level: a.level,
            slope: 0.0,
            caps: (false, false),
            ..r
        },
        None => run(a, 0, &[])?,
    };
    // a run that ends on a network takes the fall first, so that its end meets the network
    let ends = last.is_some();
    let mut p = if ends { sloped(pts, a.opts.slope) } else { pts.to_vec() };
    if let Some(h) = last {
        meet(&mut p, h.at().2, spec.min_leg());
    }
    spec.points = p;
    spec.slope = if ends { 0.0 } else { a.opts.slope };
    Ok((name, kind, spec))
}

/// The last leg of `p` ends at elevation `e`: with a vertical joint, or tilted when it has no room.
fn meet(p: &mut Vec<(f64, f64, f64)>, e: f64, min_leg: f64) {
    let [.., prev, end] = p[..] else { return };
    if (e - end.2).abs() > 1e-9 {
        let plan = [(prev.0, prev.1), (end.0, end.1)];
        let tail = routed_points(&plan, end.2, 0.0, None, Some(e), min_leg);
        p.pop();
        p.extend(tail.into_iter().skip(1));
    }
}

/// Axis points with the fall of `pct` percent along the way, as the model writes them.
pub(crate) fn sloped(pts: &[(f64, f64, f64)], pct: f64) -> Vec<(f64, f64, f64)> {
    if pct == 0.0 {
        return pts.to_vec();
    }
    let p: Vec<_> = pts.iter().map(|p| ddc_geom::v3(p.0, p.1, p.2)).collect();
    ddc_geom::mep::apply_slope(&p, pct).into_iter().map(|p| (p.x, p.y, p.z)).collect()
}

/// The size, material and insulation of `r` in the options.
pub(crate) fn size_from(o: &mut Opts, r: &RunSpec) {
    (o.width, o.depth) = r.section.shape.wh();
    o.duct_round = matches!(r.section.shape, MepShape::Round { .. });
    o.insulation = r.section.insulation;
    if let Some(dn) = r.dn {
        o.dn = dn;
    }
    if let Some(i) = r.material.and_then(|m| PipeMaterial::ALL.iter().position(|x| *x == m)) {
        o.pipe_mat = i as u8;
    }
}

/// Point-tool click: fixture, connect, disconnect.
pub fn click_point(ed: &mut Editor, a: &mut Active, q: V2) {
    match a.kind {
        Kind::Connect => connect(ed, a),
        Kind::Disconnect => disconnect(ed, a),
        _ => place(ed, a, q),
    }
}

fn place(ed: &mut Editor, a: &mut Active, q: V2) {
    let label = a.type_name().to_string();
    let Some((family, ty)) = label.split_once(" : ") else {
        ed.status = Some(a.t("tool.err.no_library"));
        return;
    };
    if place_waits(ed, a, q, family, ty) {
        return;
    }
    let at = match component::tool_spec(ed, a, q, family) {
        Ok(s) => s,
        Err(m) => {
            ed.status = Some(m);
            return;
        }
    };
    let d = DeviceSpec {
        family: family.to_string(),
        ty: ty.to_string(),
        place: at,
        system: a.mep.system,
        flow: None,
    };
    // at the storey's own height a click on a pipe means the pipe above it
    let plan = d.place.at.2.abs() < 1e-9;
    let own = crate::fam_pick::list(
        &ed.model,
        ed.cache_key(),
        crate::fam_pick::Scope::Cats(categories(a.kind)),
    )
    .iter()
    .find(|i| i.family == d.family)
    .and_then(|i| i.def.clone());
    let apart = Arc::new(AtomicBool::new(false));
    let said_apart = apart.clone();
    if op(ed, a, move |m| {
        if let Some(def) = &own {
            crate::fam_pick::ensure_family(m, &d.family, def)?;
        }
        let placed = m.mep_place_on(&d, plan)?;
        said_apart.store(d.system.is_some() && placed.linked.is_empty(), Ordering::Relaxed);
        Ok(())
    }) {
        if apart.load(Ordering::Relaxed) {
            add_status(ed, &a.t("mep.err.wrong_system"));
        }
        crate::fam_pick::note_used(family, ty);
    }
}

/// A click with a library device that is still checked: `true`, the device follows by itself.
fn place_waits(ed: &Editor, a: &Active, q: V2, family: &str, ty: &str) -> bool {
    let Some((def, checks)) = component::unloaded(ed, family) else { return false };
    let Some(spot) = component::Spot::of(ed, a, q, family) else { return false };
    let (z, system, what) = (a.opts.z, a.mep.system, format!("tool.{}", a.kind.key()));
    let (fam, ty) = (family.to_string(), ty.to_string());
    let mut rows = spot.rows().to_vec();
    rows.extend(system.map(|s| ("mep_system", s)));
    crate::family_load::later_on(&ed.model, &rows, family, checks, move |ed| {
        let mut place = spot.spec(ed, &fam, &ty);
        place.at.2 = z;
        let plan = z.abs() < 1e-9;
        let d = DeviceSpec { family: fam.clone(), ty: ty.clone(), place, system, flow: None };
        let op = OpFn(Arc::new(move |m: &mut Model| {
            crate::fam_pick::ensure_family(m, &d.family, &def)?;
            m.mep_place_on(&d, plan).map(|_| ())
        }));
        let made = ed.run_op(op).map_err(|e| {
            let cat = Catalog::new(ddc_ui::i18n::current());
            format!("{}: {}", crate::tr("tool.err.model", &[]), crate::mep_browser::err_text(&cat, &e))
        });
        if made.is_ok() {
            crate::fam_pick::note_used(&fam, &ty);
        }
        component::said(ed, made, &what);
    })
}

fn connect(ed: &mut Editor, a: &mut Active) {
    let system = a.mep.system;
    match a.mep.hit.clone() {
        Some(MepHit::Port(p)) => {
            op(ed, a, move |m| {
                m.mep_attach(p.comp, &p.name, system).map(|_| ())
            });
        }
        Some(MepHit::RunEnd { run, end, .. }) => {
            op(ed, a, move |m| m.mep_connect_end(run, end, None));
        }
        _ => ed.status = Some(a.t("mep.err.no_target")),
    }
}

fn disconnect(ed: &mut Editor, a: &mut Active) {
    match a.mep.hit.clone() {
        Some(MepHit::Port(p)) => {
            op(ed, a, move |m| m.mep_detach(p.comp, &p.name));
        }
        Some(MepHit::RunEnd { run, end, .. }) => {
            op(ed, a, move |m| m.mep_detach_end(run, end));
        }
        _ => ed.status = Some(a.t("mep.err.no_target")),
    }
}

/// Section of a free auto-route from the selected system's network kind and the options.
fn template(ed: &Editor, a: &Active) -> Option<RunSpec> {
    let id = a.mep.system?;
    let kind = ed
        .model
        .mep_systems()
        .ok()?
        .into_iter()
        .find(|s| s.id == id)?
        .kind;
    let mut spec = match kind.domains()[0] {
        MepDomain::Pipe => {
            RunSpec::pipe(0, a.level, material(&a.opts), a.opts.dn, vec![]).ok()?
        }
        MepDomain::Duct => RunSpec::new(
            0,
            a.level,
            MepSection::new(MepDomain::Duct, duct_shape(&a.opts)),
            vec![],
        ),
        _ => RunSpec::new(
            0,
            a.level,
            MepSection::new(
                MepDomain::Conduit,
                MepShape::Round {
                    d: a.opts.dn as f64 / 1000.0,
                },
            ),
            vec![],
        ),
    };
    spec.section.insulation = a.opts.insulation;
    Some(spec)
}

/// Auto-route: first click is the start, second the end; ends on a network give the system and section.
pub fn route_click(ed: &mut Editor, a: &mut Active, q: V2) {
    let Some(&p0) = a.pts.first() else {
        a.mep.first = a.mep.hit.clone();
        a.pts.push(q);
        return;
    };
    let free = |p: V2| RouteEnd::Free { x: p.x, y: p.y };
    let from = a.mep.first.as_ref().map_or(free(p0), MepHit::route_end);
    let to = a.mep.hit.as_ref().map_or(free(q), MepHit::route_end);
    // only a segment supplies the system: a connection has none
    let on_run = matches!(from, RouteEnd::Run { .. }) || matches!(to, RouteEnd::Run { .. });
    if !on_run && a.mep.system.is_none() {
        ed.status = Some(a.t("mep.err.no_system"));
        return;
    }
    let spec = RouteSpec {
        from,
        to,
        z: a.elevation + a.opts.z,
        slope: a.opts.slope,
        level: a.level,
        system: a.mep.system,
        template: template(ed, a),
    };
    if op(ed, a, move |m| m.mep_route(&spec).map(|_| ())) {
        a.pts.clear();
        a.mep.clear_path();
    }
}

/// Option bar for tools without their own block in `ui::options_row`.
pub fn options(
    ui: &mut egui::Ui,
    ed: &Editor,
    kind: Kind,
    cat: &Catalog,
    o: &mut Opts,
    t: &mut MepTool,
    m: &str,
    paper: Color32,
) {
    if kind == Kind::Conduit {
        ui.label(cat.t("mep_units.diameter"));
        size_dropdown(ui, cat, ed.tool.units, "tool_conduit", &mut o.dn, &CONDUIT_DN);
    }
    if !matches!(kind, Kind::Connect | Kind::Disconnect) {
        num(ui, &cat.t("opt.z"), &mut o.z, m, (-5.0, 30.0), ed.tool.units);
    }
    if kind == Kind::Route {
        num(ui, &cat.t("opt.slope_pct"), &mut o.slope, " %", (0.0, 10.0), ed.tool.units);
    }
    if matches!(kind, Kind::Conduit | Kind::Disconnect) {
        return;
    }
    let systems = ed.model.mep_systems().unwrap_or_default();
    if t.system
        .is_some_and(|id| !systems.iter().any(|s| s.id == id))
    {
        t.system = None;
    }
    let rows = system_items(&systems, &cat.t("mep_units.system.none"), Mark::Dash);
    system_label(ui, cat.t("mep.system"));
    let th = active_theme(ui);
    ddc_ui::widgets::field::in_row_named(&cat.t("mep.system"), || system_dropdown(ui, &th, "tool_mep_system", &mut t.system, &rows, paper));
    if kind != Kind::Route {
        return;
    }
    // the size of a free route, by what its system carries
    let picked = t.system.and_then(|id| systems.iter().find(|s| s.id == id));
    match picked.map(|s| s.kind.domains()[0]) {
        Some(MepDomain::Duct) => section_options(ui, cat, o, true, m, ed.tool.units),
        Some(MepDomain::Pipe) => pipe_options(ui, cat, o, ed.tool.units),
        Some(_) => {
            ui.label(cat.t("mep_units.diameter"));
            size_dropdown(ui, cat, ed.tool.units, "tool_conduit", &mut o.dn, &CONDUIT_DN);
        }
        None => {}
    }
}

/// Duct or tray size: width and depth, or the diameter of a round duct.
pub(super) fn section_options(ui: &mut egui::Ui, cat: &Catalog, o: &mut Opts, duct: bool, m: &str, u: Units) {
    if duct {
        let th = ddc_ui::theme::of(ui.ctx());
        widgets::checkbox(ui, &th, &mut o.duct_round, &cat.t("mep.round"));
    }
    if duct && o.duct_round {
        num(ui, &cat.t("mep3d.diameter"), &mut o.width, m, (0.05, 3.0), u);
    } else {
        num(ui, &cat.t("opt.width"), &mut o.width, m, (0.05, 3.0), u);
        num(ui, &cat.t("opt.depth"), &mut o.depth, m, (0.03, 2.0), u);
    }
}

/// System picker of the duct, pipe and tray tools: the model's own systems of the right kind;
/// the first entry draws into a new system with the default name.
pub fn run_system(
    ui: &mut egui::Ui,
    ed: &Editor,
    kind: Kind,
    cat: &Catalog,
    t: &mut MepTool,
    paper: Color32,
) {
    let systems = fitting_systems(ed, kind);
    if t.system.is_some_and(|id| !systems.iter().any(|s| s.id == id)) {
        t.system = None;
    }
    let rows = system_items(&systems, &cat.t("mep_units.system.new"), Mark::Plus);
    system_label(ui, cat.t("mep.system"));
    let th = active_theme(ui);
    ddc_ui::widgets::field::in_row_named(&cat.t("mep.system"), || system_dropdown(ui, &th, "tool_run_system", &mut t.system, &rows, paper));
}

/// The system label; in a wrapping row it starts a new line together with its fixed-width
/// dropdown when the line has no room for both.
fn system_label(ui: &mut egui::Ui, text: String) {
    field_label(ui, text, control::DROPDOWN_W + SWATCH_PX + ddc_ui::theme::space::XS);
}

/// A label with a field `need` wide after it: in a wrapping row both start a new line when
/// the rest of the line has no room for them.
fn field_label(ui: &mut egui::Ui, text: String, need: f32) {
    let g = egui::WidgetText::from(text.as_str()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let row = g.size().x + 2.0 * ui.spacing().item_spacing.x + need;
    // a wrapping Ui reports the whole line as available; what is left is before the wrap
    let started = !crate::ui_kit::at_row_start(ui);
    let room = ui.available_rect_before_wrap();
    if ui.layout().main_wrap && started && room.max.x - room.min.x < row {
        ui.end_row();
    }
    ui.label(text);
}

/// Kit dropdown at the height of the options-bar row it sits in.
fn bar_dropdown(ui: &mut egui::Ui, id: &str, sel: &mut usize, items: &[&str], w: Option<f32>) -> bool {
    let th = active_theme(ui);
    let row_h = ui.spacing().interact_size.y;
    widgets::field::dropdown_h(ui, &th, id, sel, items, w, Some(row_h)).changed()
}

/// Nominal sizes of the conduit tool, mm.
const CONDUIT_DN: [u32; 7] = [16, 20, 25, 32, 40, 50, 63];

/// Size text in the project units: "20 mm" or "0.79 in", the number in the catalog language.
pub(crate) fn size_label(dn: u32, units: Units, cat: &Catalog) -> String {
    let num = |v: f64, d: usize| fmt_num_lang(v, d, cat.lang);
    match units {
        Units::Metric => format!("{}\u{a0}{}", num(f64::from(dn), 0), cat.t("mep_units.unit.mm")),
        Units::Imperial => format!("{}\u{a0}{}", num(f64::from(dn) / 25.4, 2), cat.t("mep_units.unit.in")),
    }
}

/// Size list texts in the order of `dns`.
pub(crate) fn size_items(dns: &[u32], units: Units, cat: &Catalog) -> Vec<String> {
    dns.iter().map(|&d| size_label(d, units, cat)).collect()
}

/// Kit dropdown over `dns` (mm); a current size missing from the list is kept in it.
fn size_dropdown(
    ui: &mut egui::Ui,
    cat: &Catalog,
    units: Units,
    id: &str,
    dn: &mut u32,
    dns: &[u32],
) -> bool {
    let mut list = dns.to_vec();
    if !list.contains(dn) {
        list.push(*dn);
        list.sort_unstable();
    }
    let items = size_items(&list, units, cat);
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut sel = list.iter().position(|d| d == dn).unwrap_or(0);
    let changed = ddc_ui::widgets::field::in_row_named(&cat.t("mep_units.dn"), || bar_dropdown(ui, id, &mut sel, &refs, Some(control::DROPDOWN_W * 0.6)));
    if changed {
        *dn = list[sel];
    }
    changed
}

/// Pipe material and DN from the catalog of that material.
pub fn pipe_options(ui: &mut egui::Ui, cat: &Catalog, o: &mut Opts, units: Units) {
    let cur = material(o);
    field_label(ui, cat.t("mep.material"), control::DROPDOWN_W);
    let labels: Vec<String> = PipeMaterial::ALL
        .iter()
        .map(|m| cat.t(&format!("mep.mat.{}", m.name())))
        .collect();
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut sel = PipeMaterial::ALL.iter().position(|m| *m == cur).unwrap_or(0);
    let changed = ddc_ui::widgets::field::in_row_named(&cat.t("mep.material"), || bar_dropdown(ui, "tool_pipe_mat", &mut sel, &refs, None));
    if changed {
        o.pipe_mat = sel as u8;
        o.dn = ddc_model::nearest_dn(PipeMaterial::ALL[sel], o.dn).unwrap_or(o.dn);
    }
    field_label(ui, cat.t("mep_units.dn"), control::DROPDOWN_W * 0.6);
    let dns: Vec<u32> = material(o).sizes().iter().map(|s| s.dn).collect();
    size_dropdown(ui, cat, units, "tool_dn", &mut o.dn, &dns);
}

#[cfg(test)]
mod tests {
    use super::*;

    const NBSP: char = '\u{a0}';

    #[test]
    fn size_items_follow_the_unit_setting_and_language() {
        let en = Catalog::new(Lang::En);
        let ru = Catalog::new(Lang::Ru);
        assert_eq!(size_items(&[16, 20], Units::Metric, &en), vec![format!("16{NBSP}mm"), format!("20{NBSP}mm")]);
        assert_eq!(size_label(20, Units::Metric, &ru), format!("20{NBSP}{}", ru.t("mep_units.unit.mm")));
        assert_ne!(ru.t("mep_units.unit.mm"), en.t("mep_units.unit.mm"));
        assert_eq!(size_label(25, Units::Imperial, &en), format!("0.98{NBSP}in"));
        assert_eq!(size_label(25, Units::Imperial, &ru), format!("0,98{NBSP}{}", ru.t("mep_units.unit.in")));
    }

    #[test]
    fn size_list_order_is_stable() {
        let en = Catalog::new(Lang::En);
        let a = size_items(&CONDUIT_DN, Units::Metric, &en);
        assert_eq!(a, size_items(&CONDUIT_DN, Units::Metric, &en));
        assert_eq!(a.len(), CONDUIT_DN.len());
        assert!(CONDUIT_DN.windows(2).all(|w| w[0] < w[1]));
        assert!(a[0].starts_with("16") && a[6].starts_with("63"));
    }

    #[test]
    fn the_bar_texts_come_from_the_catalog_in_both_languages() {
        for lang in [Lang::En, Lang::Ru] {
            let c = Catalog::new(lang);
            for k in [
                "mep_units.unit.mm",
                "mep_units.unit.in",
                "mep_units.dn",
                "mep_units.diameter",
                "mep_units.system.new",
                "mep_units.system.none",
            ] {
                assert_ne!(c.t(k), k, "{k} missing in {lang:?}");
            }
        }
    }

    #[test]
    fn the_bar_holds_no_raw_widget_and_no_literal_text() {
        let src = include_str!("mep.rs");
        let code = &src[..src.find("#[cfg(test)]").expect("test module")];
        assert!(!code.contains("egui::ComboBox"), "raw ComboBox in the bar");
        assert!(!code.contains("ComboBox::"), "raw ComboBox in the bar");
        for pat in [".width(", "ui.label(\""] {
            assert!(!code.contains(pat), "{pat} in tools/mep.rs");
        }
        assert!(code.contains("widgets::field::dropdown"));
        assert!(code.contains("control::DROPDOWN_W"));
    }

    /// Each point tool starts with a type of its own category, a type of the project first.
    #[test]
    fn a_point_tool_starts_with_a_type_of_its_own_category() {
        let mut ed = Editor::new_in_memory().unwrap();
        let lib = ddc_model::library().unwrap();
        let of = |label: &str| lib.iter().find(|f| label.starts_with(&format!("{} : ", f.name))).expect("a library family").category;
        for (kind, own) in [
            (Kind::Terminal, CompCategory::AirTerminal),
            (Kind::Fixture, CompCategory::Plumbing),
            (Kind::Light, CompCategory::Lighting),
            (Kind::Device, CompCategory::Electrical),
            (Kind::Equipment, CompCategory::Equipment),
        ] {
            let a = Active::new(kind, &ed, Lang::En);
            assert!(of(a.type_name()) == own, "{kind:?}: {}", a.type_name());
        }
        let all = device_labels(&ed, Kind::Device);
        assert!(all.iter().any(|l| l.starts_with("Radiator : ")), "equipment stays in the list");
        // equipment in the project does not come before the electrical types, a board of its own does
        for (family, first) in [("Radiator", all[0].as_str()), ("Distribution Board", "Distribution Board : ")] {
            ed.model.load_library_family(family).unwrap();
            ed.reload().unwrap();
            let now = device_labels(&ed, Kind::Device);
            assert!(now[0].starts_with(first), "{family}: {}", now[0]);
            assert_eq!(now.len(), all.len(), "{family}: no type twice");
        }
    }

    /// A library family placed at the origin, or at the face of a wall when it hangs on one, and
    /// the plan point of one of its connectors.
    fn connector(ed: &mut Editor, family: &str, name: &str) -> ddc_model::WorldPort {
        let lib = ddc_model::library().unwrap();
        let def = lib.iter().find(|f| f.name == family).expect("a library family");
        let (ty, hung) = (def.types[0].name.clone(), def.hosting == ddc_geom::component::Hosting::Wall);
        let mut place = ddc_model::CompSpec::at(ed.level, 0, 0.0, 0.0);
        if hung {
            let (level, wall_type) = (ed.level, ed.types[1].id);
            let wall = ddc_model::WallSpec { a: (-2.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            place.host = ddc_model::CompHost::Wall(ed.model.add_wall(&wall).unwrap());
            place.at = (2.0, 0.1, 0.0);
        }
        let device = DeviceSpec {
            family: family.into(),
            ty,
            place,
            system: None,
            flow: None,
        };
        let comp = ed.model.mep_place_on(&device, false).unwrap().comp;
        ed.reload().unwrap();
        let ports = ed.model.mep_snap_set().unwrap().ports;
        ports.into_iter().find(|p| p.comp == comp && p.name == name).expect("the connector")
    }

    /// Two clicks and Enter: a run from a connector, three metres along x. The run written.
    fn run_from(ed: &mut Editor, kind: Kind, p: &ddc_model::WorldPort) -> RunSpec {
        use crate::wall_tool::{Event, Key};
        super::super::arm(ed, kind, Lang::En);
        for q in [v2(p.at.0, p.at.1), v2(p.at.0 + 3.0, p.at.1)] {
            ed.handle(Event::Move(q));
            ed.handle(Event::Click(q));
        }
        ed.handle(Event::Key(Key::Enter));
        let id = *ed.model.mep_runs(None).unwrap().last().expect("a run");
        ed.model.mep_run(id).unwrap()
    }

    #[test]
    fn a_run_from_a_connector_takes_its_system_and_is_joined() {
        for (family, name, kind, want) in [
            ("WC", "Waste", Kind::Pipe, SystemKind::Sanitary),
            ("Air Handling Unit", "Return", Kind::Duct, SystemKind::ReturnAir),
        ] {
            let mut ed = Editor::new_in_memory().unwrap();
            let p = connector(&mut ed, family, name);
            let run = run_from(&mut ed, kind, &p);
            let system = ed.model.mep_systems().unwrap().into_iter().find(|s| s.id == run.system).unwrap();
            assert_eq!(system.kind, want, "{family}: {:?}", ed.status);
            let links = ed.model.mep_port_links(Some(run.system)).unwrap();
            assert!(links.iter().any(|l| l.comp == p.comp && l.connector == name), "{family}: not joined");
            let got = run.dn.map_or_else(|| run.section.shape.wh().0, |dn| f64::from(dn) / 1000.0);
            assert!((got - p.size).abs() < 1e-3, "{family}: {got} on a connector of {}", p.size);
        }
    }

    #[test]
    fn a_terminal_that_cannot_join_the_picked_system_says_so() {
        use crate::wall_tool::Event;
        let mut ed = Editor::new_in_memory().unwrap();
        let water = ed.model.add_mep_system("CW", SystemKind::ColdWater).unwrap();
        super::super::arm(&mut ed, Kind::Terminal, Lang::En);
        ed.model_tool_mut().unwrap().mep.system = Some(water);
        ed.handle(Event::Move(v2(2.0, 2.0)));
        ed.handle(Event::Click(v2(2.0, 2.0)));
        let why = Catalog::new(Lang::En).t("mep.err.wrong_system");
        assert!(ed.status.as_deref().is_some_and(|s| s.contains(&why)), "{:?}", ed.status);
        assert!(ed.model.mep_port_links(None).unwrap().is_empty());
    }

    #[test]
    fn a_run_through_a_wall_is_reported_when_it_is_drawn() {
        use crate::wall_tool::{Event, Key};
        let mut ed = Editor::new_in_memory().unwrap();
        let wall_type = ed.types[0].id;
        let wall = ddc_model::WallSpec {
            a: (1.5, -2.0),
            b: (1.5, 2.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        };
        ed.model.add_wall(&wall).unwrap();
        ed.reload().unwrap();
        let title = Catalog::new(Lang::En).t("clash.title");
        for (y, through) in [(0.0, true), (6.0, false)] {
            super::super::arm(&mut ed, Kind::Duct, Lang::En);
            ed.model_tool_mut().unwrap().opts.z = 2.0;
            for q in [v2(0.0, y), v2(3.0, y)] {
                ed.handle(Event::Move(q));
                ed.handle(Event::Click(q));
            }
            ed.handle(Event::Key(Key::Enter));
            let said = ed.status.clone().unwrap_or_default();
            assert_eq!(said.contains(&format!("{title}: 1")), through, "{said}");
            ed.set_mode(crate::wall_tool::Mode::Select);
        }
    }

    #[test]
    fn a_run_from_a_linked_connector_goes_into_its_system_and_moves_nothing() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.model.add_mep_system("Return 1", SystemKind::ReturnAir).unwrap();
        let second = ed.model.add_mep_system("Return 2", SystemKind::ReturnAir).unwrap();
        let lib = ddc_model::library().unwrap();
        let ty = lib.iter().find(|f| f.name == "Air Handling Unit").expect("a library family").types[0].name.clone();
        let device = DeviceSpec {
            family: "Air Handling Unit".into(),
            ty,
            place: ddc_model::CompSpec::at(ed.level, 0, 0.0, 0.0),
            system: Some(second),
            flow: None,
        };
        let comp = ed.model.mep_place_on(&device, false).unwrap().comp;
        ed.reload().unwrap();
        let ports = ed.model.mep_snap_set().unwrap().ports;
        let p = ports.into_iter().find(|p| p.comp == comp && p.name == "Return").expect("the connector");
        let run = run_from(&mut ed, Kind::Duct, &p);
        assert_eq!(run.system, second, "{:?}", ed.status);
        let links = ed.model.mep_port_links(None).unwrap();
        let link = links.iter().find(|l| l.comp == comp && l.connector == "Return").unwrap();
        assert_eq!(link.system, Some(second));
    }

    /// A start on a network taken back frees the tool of that network's system and height.
    #[test]
    fn a_start_taken_back_leaves_no_network_behind() {
        use crate::wall_tool::{Event, Key};
        let mut ed = Editor::new_in_memory().unwrap();
        let sys = ed.model.add_mep_system("CW", SystemKind::ColdWater).unwrap();
        let pts = vec![(0.0, 0.0, 1.0), (4.0, 0.0, 1.0)];
        let run = RunSpec::pipe(sys, ed.level, PipeMaterial::Steel, 50, pts).unwrap();
        ed.model.add_mep_run(&run).unwrap();
        ed.reload().unwrap();
        for undo in [false, true] {
            super::super::arm(&mut ed, Kind::Pipe, Lang::En);
            ed.handle(Event::Move(v2(4.0, 0.0)));
            ed.handle(Event::Click(v2(4.0, 0.0)));
            assert_eq!(ed.model_tool().unwrap().mep.start_z(), Some(1.0));
            if undo {
                ed.reset_draft();
            } else {
                ed.handle(Event::Key(Key::Backspace));
            }
            let a = ed.model_tool().unwrap();
            assert!(a.pts.is_empty());
            assert_eq!(a.mep.start_z(), None, "undo {undo}");
        }
    }

    #[test]
    fn a_route_offers_the_size_of_what_its_system_carries() {
        let mut ed = Editor::new_in_memory().unwrap();
        let air = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let water = ed.model.add_mep_system("CW", SystemKind::ColdWater).unwrap();
        let cat = Catalog::new(Lang::En);
        let shown = |system: Option<i64>| {
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let (mut o, mut t) = (Opts::for_kind(Kind::Route, 3.0), MepTool { system, ..Default::default() });
            let out = ctx.run(egui::RawInput::default(), |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    options(ui, &ed, Kind::Route, &cat, &mut o, &mut t, " m", Color32::WHITE);
                });
            });
            fn walk(s: &egui::Shape, out: &mut Vec<String>) {
                match s {
                    egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                    _ => {}
                }
            }
            let mut texts = vec![];
            out.shapes.iter().for_each(|s| walk(&s.shape, &mut texts));
            let has = |k: &str| texts.contains(&cat.t(k));
            (has("opt.width"), has("mep_units.dn"))
        };
        assert_eq!(shown(None), (false, false));
        assert_eq!(shown(Some(air)), (true, false));
        assert_eq!(shown(Some(water)), (false, true));
    }

    #[test]
    fn material_index_falls_back_to_steel() {
        let mut o = Opts::for_kind(Kind::Pipe, 3.0);
        assert_eq!(material(&o), PipeMaterial::Steel);
        o.pipe_mat = 1;
        assert_eq!(material(&o), PipeMaterial::Copper);
        o.pipe_mat = 200;
        assert_eq!(material(&o), PipeMaterial::Steel);
    }

    #[test]
    fn duct_shape_follows_the_round_switch() {
        let mut o = Opts::for_kind(Kind::Duct, 3.0);
        assert!(matches!(duct_shape(&o), MepShape::Rect { .. }));
        o.duct_round = true;
        o.width = 0.315;
        assert_eq!(duct_shape(&o), MepShape::Round { d: 0.315 });
    }
}
