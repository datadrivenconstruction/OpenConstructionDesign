// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D bodies of a large model off the UI thread. A worker over a copy of the model builds the
//! storeys an edit, an opening or a change of level made old, the active one first, then the
//! nearest; the window keeps the last picture until the active storey is there and then takes
//! the others in. An edit meanwhile keeps the storeys it did not reach and starts the rest
//! anew. The scene ends as the one built in place (tests below). In the browser and headless
//! (`Editor::bg` off) everything is built in place.

use super::level_scenes::{Own, Storey};
use super::{Editor, Sel};
use crate::jobs::{Job, JobView, Poll, Progress, CANCELLED};
use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// Walls and openings of the model from which the storeys are built on a worker.
const LARGE: i64 = 3000;
/// While storeys that were never shown arrive, the scene takes them in this often.
const GROW: Duration = Duration::from_millis(1000);
const STAGES: &[&str] = &["job.stage.kernel"];

/// What the 3D view does this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// What it would do anyway.
    Same,
    /// Compose the scene: new bodies are in.
    Show,
    /// Keep the picture on screen: the active storey is being built.
    Wait,
}

/// What of the picture on screen no longer says where things are.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Old {
    /// Another level or an unknown change: nothing can be picked or snapped to.
    All,
    /// These elements of the active storey and, with `others`, the storeys around it.
    Some { sels: HashSet<Sel>, others: bool },
}

enum Built {
    Own(Own),
    Storey(i64, Storey),
}

struct Flight {
    job: Job<()>,
    rx: Receiver<Built>,
    /// Storeys still to come.
    left: HashSet<i64>,
    /// The model changed under one of them: what comes is thrown away.
    lost: bool,
}

#[derive(Default)]
pub(crate) struct State {
    flight: Option<Flight>,
    /// The scene takes the bodies there are: the worker brings the rest.
    pub(super) partial: bool,
    /// Bodies came in since the last scene.
    grown: bool,
    /// Some of them belong to storeys not on screen yet.
    unseen: bool,
    shown_at: Option<Instant>,
    /// Model change and level of a build the user stopped: no new one until the next edit.
    declined: Option<(u64, i64)>,
    /// Same of a build that failed: built in place instead.
    failed: Option<(u64, i64)>,
    waiting: bool,
    /// Out of date on screen, for this model change and level.
    old: Option<((u64, i64), Old)>,
    /// `LARGE`; tests set it lower.
    pub(crate) large: Option<i64>,
    /// Workers started and stopped by a newer change.
    pub(crate) started: usize,
    pub(crate) dropped: usize,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State").field("running", &self.flight.is_some()).field("partial", &self.partial).finish()
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.stop();
    }
}

impl State {
    fn stop(&mut self) {
        if let Some(f) = self.flight.take() {
            f.job.cancel();
            self.dropped += usize::from(!f.left.is_empty());
        }
    }

    /// The model moved: the running build is of no use if it still has a changed storey to
    /// bring, or if it is not known where a changed wall stood.
    pub(super) fn changed(&mut self, stray: bool, hit: impl Fn(&i64) -> bool) {
        if let Some(f) = &mut self.flight {
            f.lost |= stray || f.left.iter().any(hit);
        }
    }
}

/// What the worker reads from the window's side besides the model.
struct Snap {
    level: i64,
    height: f64,
    origin: crate::scene_origin::SceneOrigin,
    gfx: Arc<crate::view_gfx_ui::GfxLayer>,
    tex: crate::mat_tex::Layers,
    cuts: Arc<crate::wall_cuts::WallCuts>,
}

fn build(copy: ddc_model::WorkerCopy, s: Snap, need: Vec<(i64, f64)>, c: &Progress, tx: &Sender<Built>) -> Result<(), String> {
    c.phase("job.stage.kernel", 0.0, 1.0);
    c.set_total(need.len() as u64);
    crate::mat_tex::fix_layers(s.tex);
    let mut ed = Editor::new_in_memory().map_err(crate::heavy::err_text)?;
    ed.model = copy.open().map_err(crate::heavy::err_text)?;
    (ed.height, ed.underlay_on, ed.scene_providers, ed.wall_cuts) = (s.height, false, true, s.cuts);
    ed.plan_origin = s.origin;
    for (id, dz) in need {
        ed.level = id;
        let b = if id == s.level {
            ed.reload().map_err(crate::heavy::err_text)?;
            Built::Own(Own::of(&ed))
        } else {
            Built::Storey(id, ed.storey(id, dz as f32, &s.gfx).ok_or_else(crate::jobs::internal_error)?)
        };
        // a stopped kernel loop gives half a storey
        if c.is_cancelled() {
            return Err(CANCELLED.into());
        }
        let _ = tx.send(b);
        c.add(1);
    }
    Ok(())
}

impl super::level_scenes::LevelScenes {
    pub(crate) fn take_grown(&mut self) -> bool {
        std::mem::take(&mut self.bg.grown)
    }

    /// Bodies are on their way: the 3D view calls `storeys_step` every frame.
    pub(crate) fn busy(&self) -> bool {
        self.bg.flight.is_some()
    }

    /// The picture on screen is of the model before the last change.
    pub(crate) fn waiting(&self) -> bool {
        self.bg.waiting
    }

    /// The build for the status bar.
    pub(crate) fn view(&self) -> Option<JobView> {
        self.bg.flight.as_ref().map(|f| f.job.view(STAGES, None))
    }

    /// The user stops the build; the picture stays as it is until the next edit.
    pub(crate) fn cancel(&self) {
        if let Some(f) = &self.bg.flight {
            f.job.cancel();
        }
    }

    /// The 3D view is not on screen: what is built is kept, the rest is built when it is back.
    pub(crate) fn pause(&mut self) {
        self.land();
        self.bg.stop();
    }

    pub(crate) fn unfinished(&self) -> bool {
        self.bg.partial && self.bg.declined.is_none()
    }

    /// Takes in what the worker finished; its end, once there.
    fn land(&mut self) -> Option<Poll<()>> {
        let f = self.bg.flight.as_mut()?;
        let end = f.job.poll();
        while let Ok(b) = f.rx.try_recv() {
            let id = match &b {
                Built::Own(_) => None,
                Built::Storey(id, _) => Some(*id),
            };
            if f.lost {
                continue;
            }
            self.built += 1;
            match b {
                Built::Own(o) => {
                    f.left.remove(&o.level());
                    self.own = Some(o);
                }
                Built::Storey(_, s) => {
                    let id = id.expect("storey");
                    f.left.remove(&id);
                    self.bg.unseen |= self.by.insert(id, s).is_none();
                }
            }
        }
        (end != Poll::Running).then_some(end)
    }
}

impl Editor {
    /// One frame of the 3D bodies of a large model; `want`: the view is about to compose its
    /// scene. Never waits for the worker.
    pub(crate) fn storeys_step(&mut self, want: bool) -> Step {
        let mut big = std::mem::take(&mut self.big);
        // as in the scene build: the solids come from their provider
        if !crate::edit3d::scene3d::provided("solid") {
            crate::solid_edit3d::install();
        }
        self.scene_providers = true;
        let step = self.storeys_step_in(&mut big, want);
        self.scene_providers = false;
        let built = big.built_at();
        let st = &mut big.storeys;
        st.bg.waiting = step == Step::Wait;
        self.note_old(st, built);
        self.big = big;
        step
    }

    fn storeys_step_in(&mut self, big: &mut crate::mep3d::Big, want: bool) -> Step {
        let due = big.arch_due(self);
        let st = &mut big.storeys;
        let end = st.land();
        let off = !self.bg || self.scene_one_level || !self.model.sql().is_autocommit();
        if off || !(due || st.bg.partial || st.bg.flight.is_some()) || (due && !st.bg.partial && !self.storeys_large(&st.bg)) {
            st.bg.stop();
            st.bg.partial = false;
            return Step::Same;
        }
        let stamp = (self.model.change_head(), self.level);
        match end {
            Some(Poll::Cancelled) => (st.bg.flight, st.bg.declined) = (None, Some(stamp)),
            Some(Poll::Failed(_)) => (st.bg.flight, st.bg.failed) = (None, Some(stamp)),
            Some(_) => st.bg.flight = None,
            None => {}
        }
        let gfx = st.sync(self);
        let (level, z0) = (self.level, self.elevation);
        let own = st.own.as_ref().is_some_and(|o| o.fits(self));
        if st.own.as_ref().is_some_and(|o| !own && !o.stale && o.level() == level) {
            // the worker read other lists than the window has: build in place
            st.bg.failed = Some(stamp);
        }
        let mut need: Vec<(i64, f64)> = self
            .levels()
            .into_iter()
            .filter(|l| l.0 != level && st.by.get(&l.0).is_none_or(|s| s.stale))
            .map(|l| (l.0, l.2 - z0))
            .collect();
        need.sort_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
        if !own {
            need.insert(0, (level, 0.0));
        }
        if need.is_empty() || st.bg.failed == Some(stamp) {
            st.bg.stop();
            (st.bg.partial, st.bg.grown, st.bg.unseen) = (false, true, false);
            return Step::Show;
        }
        let going = st.bg.flight.as_ref().is_some_and(|f| !f.lost && need.iter().all(|n| f.left.contains(&n.0)));
        if !going && st.bg.declined != Some(stamp) {
            st.bg.stop();
            let Ok(copy) = self.model.worker_copy() else {
                st.bg.partial = false;
                return Step::Same;
            };
            let snap = Snap {
                level,
                height: self.height,
                origin: self.plan_origin,
                gfx,
                tex: (*crate::mat_tex::layers(self)).clone(),
                cuts: self.wall_cuts.clone(),
            };
            let (tx, rx) = channel();
            let left = need.iter().map(|n| n.0).collect();
            // the window's deep stack is not a worker's default
            let job = Job::spawn_sized("job.title.view", Some(64 << 20), move |c| build(copy, snap, need, c, &tx));
            st.bg.flight = Some(Flight { job, rx, left, lost: false });
            st.bg.declined = None;
            st.bg.started += 1;
        }
        st.bg.partial = true;
        let Some(o) = st.own.as_mut().filter(|_| own) else { return Step::Wait };
        let first = !std::mem::replace(&mut o.used, true);
        let more = st.bg.unseen && st.bg.shown_at.is_none_or(|t| t.elapsed() >= GROW);
        if !(want || first || more) {
            return Step::Same;
        }
        (st.bg.grown, st.bg.unseen, st.bg.shown_at) = (true, false, Some(Instant::now()));
        Step::Show
    }

    /// A view of this model is built on a worker from its first picture on.
    pub(crate) fn large_model(&self) -> bool {
        self.storeys_large(&self.big.storeys.bg)
    }

    #[cfg(test)]
    pub(crate) fn set_large(&mut self, n: i64) {
        self.big.storeys.bg.large = Some(n);
    }

    fn storeys_large(&self, bg: &State) -> bool {
        let n = self
            .model
            .sql()
            .query_row("SELECT (SELECT COUNT(*) FROM wall)+(SELECT COUNT(*) FROM opening)", [], |r| r.get::<_, i64>(0));
        n.is_ok_and(|n| n >= bg.large.unwrap_or(LARGE))
    }

    /// Elevation the 3D picture on screen is measured from.
    pub(crate) fn scene_elevation(&self) -> f64 {
        self.scene_built().z
    }

    /// Origin the 3D picture on screen was built at.
    pub(crate) fn scene_built(&self) -> crate::scene_origin::SceneOrigin {
        match self.big.built_at() {
            Some((_, _, o)) if self.big.storeys.waiting() => {
                let [x, y, z] = o.map(f64::from_bits);
                crate::scene_origin::SceneOrigin { x, y, z }
            }
            _ => self.scene_origin(),
        }
    }

    /// What of the picture on screen is out of date; None: nothing.
    pub(crate) fn scene_old(&self) -> Option<&Old> {
        self.big.storeys.bg.old.as_ref().map(|o| &o.1)
    }

    fn note_old(&self, st: &mut super::level_scenes::LevelScenes, built: Option<(u64, i64, [u64; 3])>) {
        let others = st.bg.partial && st.by.values().any(|s| s.stale);
        let at = (self.model.change_head(), self.level);
        if !st.bg.waiting {
            st.bg.old = others.then(|| ((u64::MAX, 0), Old::Some { sels: HashSet::new(), others }));
            return;
        }
        if st.bg.old.as_ref().is_some_and(|o| o.0 == at) {
            return;
        }
        let old = match built {
            Some((h, l, o)) if (l, o) == (self.level, self.scene_origin().key()) => self.changed_sels(h),
            _ => None,
        };
        st.bg.old = Some((at, old.map_or(Old::All, |sels| Old::Some { sels, others })));
    }

    /// Walls and openings whose bodies the model's changes since `head` moved, the neighbours
    /// the joins reach with them (their quantities were written anew); None: not known.
    fn changed_sels(&self, head: u64) -> Option<HashSet<Sel>> {
        let ch = self.model.changes_since(head);
        let tables = ["wall", "opening", "wall_qty"];
        let known = |t: &String| tables.contains(&t.as_str()) || super::level_scenes::HARMLESS.contains(&t.as_str()) || crate::mep3d::NON_ARCH.contains(&t.as_str());
        if ch.all || !ch.touched("wall_qty") || tables.iter().any(|t| ch.whole(t)) || !ch.rows.keys().all(known) {
            return None;
        }
        let mut walls: HashSet<i64> = ch.ids("wall").collect();
        let db = self.model.sql();
        let mut st = db.prepare_cached("SELECT wall FROM wall_qty WHERE rowid=?1").ok()?;
        walls.extend(ch.ids("wall_qty").filter_map(|id| st.query_row([id], |r| r.get::<_, i64>(0)).ok()));
        let mut out: HashSet<Sel> = ch.ids("opening").map(Sel::Opening).collect();
        out.extend(self.openings.iter().filter(|o| walls.contains(&o.wall)).map(|o| Sel::Opening(o.id)));
        out.extend(walls.into_iter().map(Sel::Wall));
        Some(out)
    }
}

#[cfg(test)]
#[path = "storeys_bg_tests.rs"]
mod tests;
