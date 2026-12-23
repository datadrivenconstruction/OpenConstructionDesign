// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What of a [`SceneSource`](crate::SceneSource) is loaded and drawn: overview parts are refined by
//! screen error inside one memory budget, a coarse part stays on screen until all the parts that
//! replace it are there, and the parts of selected elements are always the exact ones.

use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::sync::Arc;

use crate::glam::{Mat4, Vec3};
use crate::{
    Aabb, Cancel, HalfSpace, Inst, Instanced, Part, PartId, PartInfo, Scene, SceneMesh,
    SourceError, Want,
};
use crate::{Budget, SceneSource};
use ddc_render::chunks::screen_size;
use ddc_render::perf::{px_per_m_near, HiZ};

/// Coarsen only below this share of the tolerance, so a camera at the limit does not flicker.
const HYSTERESIS: f32 = 0.75;
/// GPU bytes of one vertex, triangle and placement: an upper bound, the layout is the renderer's.
const GPU_VERTEX: u64 = 16;
const GPU_TRIANGLE: u64 = 12;
const GPU_PLACEMENT: u64 = 64;

/// Memory a resident part takes, in RAM and on the GPU together.
pub fn cost(p: &PartInfo) -> u64 {
    p.bytes + p.vertices * GPU_VERTEX + p.triangles * GPU_TRIANGLE + p.instances * GPU_PLACEMENT
}

#[derive(Clone, Copy)]
pub struct PagingView<'a> {
    pub view_proj: Mat4,
    pub eye: Vec3,
    pub size_px: (u32, u32),
    /// Screen error a part may show, px.
    pub tolerance_px: f32,
    /// Depth of an earlier frame: what it hides is not refined.
    pub hidden: Option<&'a HiZ>,
}

#[derive(Debug, Default)]
pub struct Plan {
    /// Parts to ask the source for, highest priority first.
    pub wants: Vec<Want>,
    /// Residents given up to stay inside the budget.
    pub dropped: Vec<PartId>,
    /// The set of drawn parts or their content changed: [`Pager::scene`] answers differently.
    pub changed: bool,
    /// Drawn parts that are not exact: what is measured on them must be read from the source.
    pub simplified: Vec<PartId>,
    /// Wanted parts that are resident, and wanted parts in all.
    pub resident: usize,
    pub wanted: usize,
    /// The budget keeps the view coarser than the tolerance asks.
    pub limited: bool,
}

struct Resident {
    part: Part,
    boxes: Vec<Aabb>,
    stamp: u64,
}

struct Ranked(f32, PartId);

impl PartialEq for Ranked {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o).is_eq()
    }
}
impl Eq for Ranked {}
impl PartialOrd for Ranked {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Ranked {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0).then_with(|| o.1.cmp(&self.1))
    }
}

pub struct Pager {
    limit: u64,
    infos: HashMap<PartId, PartInfo>,
    children: HashMap<PartId, Vec<PartId>>,
    roots: Vec<PartId>,
    resident: HashMap<PartId, Resident>,
    loading: HashMap<PartId, Cancel>,
    /// Parts that failed, by the stamp that failed: asked again only when their content changes.
    failed: HashMap<PartId, u64>,
    /// Parts the budget had no room for, until something is given up.
    full: HashSet<PartId>,
    /// What the last plan wanted to hold, and whether `full` had its second try since it changed.
    kept: HashSet<PartId>,
    retried: bool,
    open: HashSet<PartId>,
    drawn: Vec<(PartId, u64)>,
    /// Instanced rows handed out last: an unchanged group keeps its list.
    rows: BTreeMap<u64, Arc<Vec<Inst>>>,
}

impl Pager {
    pub fn new(parts: Vec<PartInfo>, limit: u64) -> Self {
        let mut p = Self {
            limit,
            infos: HashMap::new(),
            children: HashMap::new(),
            roots: vec![],
            resident: HashMap::new(),
            loading: HashMap::new(),
            failed: HashMap::new(),
            full: HashSet::new(),
            kept: HashSet::new(),
            retried: false,
            open: HashSet::new(),
            drawn: vec![],
            rows: BTreeMap::new(),
        };
        p.set_parts(parts);
        p
    }

    /// The source changed: parts with a new stamp are loaded again, the old content stays on
    /// screen meanwhile.
    pub fn set_parts(&mut self, parts: Vec<PartInfo>) {
        self.infos = parts.iter().map(|i| (i.id, *i)).collect();
        self.children.clear();
        self.roots.clear();
        for i in &parts {
            match i.stand_in.filter(|s| self.infos.contains_key(s)) {
                Some(s) => self.children.entry(s).or_default().push(i.id),
                None => self.roots.push(i.id),
            }
        }
        let infos = &self.infos;
        self.resident.retain(|id, _| infos.contains_key(id));
        self.open.retain(|id| infos.contains_key(id));
        self.full.clear();
        self.loading.retain(|id, c| {
            let keep = infos.contains_key(id);
            if !keep {
                c.cancel();
            }
            keep
        });
        self.failed
            .retain(|id, stamp| infos.get(id).is_some_and(|i| i.stamp == *stamp));
    }

    /// A part the source handed over.
    pub fn loaded(&mut self, id: PartId, part: Part) {
        self.loading.remove(&id);
        if !self.infos.contains_key(&id) {
            return;
        }
        let boxes = part.meshes.iter().map(|m| bounds_of(m)).collect();
        // the stamp of what was delivered: a newer one in `parts` asks again
        let stamp = part.stamp;
        self.resident.insert(id, Resident { part, boxes, stamp });
        self.drawn.retain(|d| d.0 != id);
    }

    /// A part the source could not give: its stand-in stays. A cancelled load is asked for
    /// again, one over the budget once something is given up, a damaged one when it changes.
    pub fn failed(&mut self, id: PartId, why: &SourceError) {
        // the answer of a load cancelled earlier: a newer one for the part may be pending
        if matches!(why, SourceError::Cancelled)
            && self.loading.get(&id).is_some_and(|c| !c.is_cancelled())
        {
            return;
        }
        self.loading.remove(&id);
        match why {
            SourceError::Cancelled => return,
            SourceError::OverBudget { .. } => {
                self.full.insert(id);
                return;
            }
            _ => {}
        }
        if let Some(i) = self.infos.get(&id) {
            self.failed.insert(id, i.stamp);
        }
    }

    /// Stops every load asked for; the next plan asks again for what it still needs.
    pub fn cancel(&mut self) {
        self.loading.drain().for_each(|(_, c)| c.cancel());
    }

    /// Loads are on their way.
    pub fn busy(&self) -> bool {
        !self.loading.is_empty()
    }

    /// The budget from now on; what no longer fits is given up by the next plan.
    pub fn set_limit(&mut self, limit: u64) {
        if limit != self.limit {
            self.limit = limit;
            self.full.clear();
        }
    }

    /// Exact parts a cutting plane passes through, as far as `room` bytes hold them: plan with
    /// them as selected, and the contour is drawn from the exact shape.
    pub fn cut_by(&self, planes: &[HalfSpace], mut room: u64) -> Vec<PartId> {
        let crosses = |b: &Aabb| {
            planes.iter().any(|h| {
                let side = |k: usize| {
                    let at = |bit: usize, lo: f32, hi: f32| if k & bit == 0 { lo } else { hi };
                    let p = Vec3::new(
                        at(1, b.min.x, b.max.x),
                        at(2, b.min.y, b.max.y),
                        at(4, b.min.z, b.max.z),
                    );
                    h.n.dot(p) - h.d
                };
                (0..8).any(|k| side(k) < 0.0) && (0..8).any(|k| side(k) > 0.0)
            })
        };
        let mut ids: Vec<&PartInfo> = self
            .infos
            .values()
            .filter(|i| i.error == 0.0 && !i.pinned && crosses(&i.bounds))
            .collect();
        ids.sort_by_key(|i| i.id);
        ids.into_iter()
            .filter(|i| {
                let fits = cost(i) <= room;
                if fits {
                    room -= cost(i);
                }
                fits
            })
            .map(|i| i.id)
            .collect()
    }

    pub fn damaged(&self) -> impl Iterator<Item = PartId> + '_ {
        self.failed.keys().copied()
    }

    /// Screen error of a part, px; `None` outside the view or hidden.
    fn error_px(&self, i: &PartInfo, v: &PagingView<'_>) -> Option<f32> {
        let px = (v.size_px.0 as f32, v.size_px.1 as f32);
        screen_size(&v.view_proj, &i.bounds, px)?;
        if v.hidden.is_some_and(|h| h.occluded(&i.bounds, v.eye)) {
            return None;
        }
        Some(i.error * px_per_m_near(&v.view_proj, &i.bounds, v.eye, px))
    }

    /// `selected`: parts that hold the selected elements (`SceneSource::parts_of`).
    pub fn plan(&mut self, v: &PagingView<'_>, selected: &[PartId]) -> Plan {
        let mut plan = Plan::default();
        // every ancestor of a selected part has to be refined
        let mut forced = HashSet::new();
        for &s in selected {
            let mut at = self.infos.get(&s).and_then(|i| i.stand_in);
            while let Some(a) = at {
                if !forced.insert(a) {
                    break;
                }
                at = self.infos.get(&a).and_then(|i| i.stand_in);
            }
        }
        // the roots are always held; then parts are refined, the worst screen error first,
        // while their children fit in the budget (ancestors stay resident as stand-ins)
        let mut keep: HashMap<PartId, f32> = self.roots.iter().map(|&r| (r, f32::MAX)).collect();
        let mut held: u64 = self.roots.iter().map(|r| cost(&self.infos[r])).sum();
        let mut open = HashSet::new();
        let mut heap = BinaryHeap::new();
        let rank = |p: &Self, id: PartId| {
            if forced.contains(&id) {
                return Some(f32::INFINITY);
            }
            let tol = if p.open.contains(&id) {
                v.tolerance_px * HYSTERESIS
            } else {
                v.tolerance_px
            };
            p.error_px(&p.infos[&id], v).filter(|&e| e > tol)
        };
        for &r in &self.roots {
            if let Some(e) = rank(self, r) {
                heap.push(Ranked(e, r));
            }
        }
        while let Some(Ranked(e, id)) = heap.pop() {
            let Some(kids) = self.children.get(&id) else {
                continue;
            };
            let more: u64 = kids.iter().map(|k| cost(&self.infos[k])).sum();
            if held + more > self.limit && !forced.contains(&id) {
                plan.limited = true;
                continue;
            }
            held += more;
            open.insert(id);
            for &k in kids {
                keep.insert(k, e.min(1e9));
                if let Some(e) = rank(self, k) {
                    heap.push(Ranked(e, k));
                }
            }
        }
        self.open = open;

        // residents no longer wanted stay as a cache while they fit
        let mut spare: Vec<PartId> = self
            .resident
            .keys()
            .copied()
            .filter(|id| !keep.contains_key(id))
            .collect();
        spare.sort();
        let mut used = held;
        for id in spare {
            let c = cost(&self.infos[&id]);
            if used + c > self.limit {
                self.resident.remove(&id);
                plan.dropped.push(id);
            } else {
                used += c;
            }
        }
        let same = keep.len() == self.kept.len() && keep.keys().all(|k| self.kept.contains(k));
        if !same {
            self.kept = keep.keys().copied().collect();
            self.retried = false;
        }
        if !same || !plan.dropped.is_empty() {
            self.full.clear();
        }
        // loads no longer wanted are stopped
        self.loading.retain(|id, c| {
            let k = keep.contains_key(id);
            if !k {
                c.cancel();
            }
            k
        });
        let mut wants: Vec<(PartId, f32)> = keep
            .iter()
            .filter(|(id, _)| {
                let stale = self
                    .resident
                    .get(id)
                    .is_none_or(|r| r.stamp != self.infos[id].stamp);
                stale
                    && !self.loading.contains_key(id)
                    && !self.failed.contains_key(id)
                    && !self.full.contains(id)
            })
            .map(|(&id, &e)| {
                (
                    id,
                    if selected.contains(&id) {
                        f32::INFINITY
                    } else {
                        e
                    },
                )
            })
            .collect();
        wants.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (part, priority) in wants {
            let cancel = Cancel::new();
            self.loading.insert(part, cancel.clone());
            plan.wants.push(Want {
                part,
                priority,
                cancel,
            });
        }
        // the budget may have been held by answers not yet taken: one more try once all is quiet
        if self.loading.is_empty() && !self.full.is_empty() && !self.retried {
            self.retried = true;
            for part in std::mem::take(&mut self.full) {
                let cancel = Cancel::new();
                self.loading.insert(part, cancel.clone());
                plan.wants.push(Want {
                    part,
                    priority: keep.get(&part).copied().unwrap_or(0.0),
                    cancel,
                });
            }
        }
        plan.wanted = keep.len();
        plan.resident = keep
            .keys()
            .filter(|id| self.resident.contains_key(id))
            .count();

        let mut drawn = vec![];
        for &r in &self.roots {
            self.collect(r, &mut drawn);
        }
        drawn.sort();
        plan.simplified = drawn
            .iter()
            .map(|d| d.0)
            .filter(|id| self.infos[id].error > 0.0)
            .collect();
        plan.changed = drawn != self.drawn;
        self.drawn = drawn;
        plan
    }

    /// An open part gives way to its children only when all of them are there.
    fn collect(&self, id: PartId, out: &mut Vec<(PartId, u64)>) {
        if let Some(kids) = self.children.get(&id).filter(|_| self.open.contains(&id)) {
            if kids.iter().all(|k| self.resident.contains_key(k)) {
                kids.iter().for_each(|&k| self.collect(k, out));
                return;
            }
        }
        if let Some(r) = self.resident.get(&id) {
            out.push((id, r.stamp));
        }
    }

    /// Source bytes of the parts held, drawn or not.
    pub fn resident_bytes(&self) -> u64 {
        self.resident.keys().map(|id| self.infos[id].bytes).sum()
    }

    pub fn drawn(&self) -> impl Iterator<Item = PartId> + '_ {
        self.drawn.iter().map(|d| d.0)
    }

    /// The drawn parts as one scene for the renderer, which re-uploads only what differs.
    pub fn scene(&mut self) -> Scene {
        let (mut meshes, mut boxes, mut cats) = (vec![], vec![], vec![]);
        let mut groups: BTreeMap<u64, (Instanced, u8, Vec<Inst>)> = BTreeMap::new();
        for (id, _) in &self.drawn {
            let Some(r) = self.resident.get(id) else {
                continue;
            };
            let n = r.part.meshes.len();
            let cat = |i: usize| r.part.cats.get(i).copied().unwrap_or(0);
            for (i, m) in r.part.meshes.iter().enumerate() {
                meshes.push(m.clone());
                boxes.push(r.boxes[i]);
                cats.push(cat(i));
            }
            // one prototype used by several parts is one group
            for (g, group) in r.part.instanced.iter().enumerate() {
                groups
                    .entry(group.key)
                    .or_insert_with(|| (group.clone(), cat(n + g), vec![]))
                    .2
                    .extend_from_slice(&group.inst);
            }
        }
        let mut rows = BTreeMap::new();
        let instanced = groups
            .into_iter()
            .map(|(key, (mut g, cat, v))| {
                let list = match self.rows.get(&key) {
                    Some(old) if **old == v => old.clone(),
                    _ => Arc::new(v),
                };
                rows.insert(key, list.clone());
                g.inst = list;
                cats.push(cat);
                g
            })
            .collect();
        self.rows = rows;
        Scene::from_parts(meshes, boxes)
            .with_instanced(instanced)
            .with_cats(cats)
    }
}

/// Loads wants on a thread of its own, so that the picture never waits for the source.
pub struct Loader {
    ask: std::sync::mpsc::Sender<Vec<Want>>,
    got: std::sync::mpsc::Receiver<(PartId, Result<Part, SourceError>)>,
}

impl Loader {
    /// Wants asked for in one call: what comes later with a higher priority waits for no more.
    const BATCH: usize = 8;

    /// `limit` is the one of the [`Pager`]; a quarter more lets an edited part load while its old
    /// content is still drawn.
    pub fn new(source: Arc<dyn SceneSource>, limit: u64) -> Self {
        let (ask, asked) = std::sync::mpsc::channel::<Vec<Want>>();
        let (give, got) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let budget = Budget::new(limit.saturating_add(limit / 4));
            let mut queue: Vec<Want> = vec![];
            loop {
                if queue.is_empty() {
                    match asked.recv() {
                        Ok(w) => queue = w,
                        Err(_) => return,
                    }
                }
                queue.extend(asked.try_iter().flatten());
                queue.sort_by(|a, b| b.priority.total_cmp(&a.priority));
                let batch: Vec<Want> = queue.drain(..queue.len().min(Self::BATCH)).collect();
                source.load(&batch, &budget, &mut |id, r| {
                    // the pager is gone: the channel closes and the loop ends
                    let _ = give.send((id, r));
                });
            }
        });
        Self { ask, got }
    }

    pub fn ask(&self, wants: Vec<Want>) {
        if !wants.is_empty() {
            let _ = self.ask.send(wants);
        }
    }

    /// Hands what has arrived to the pager; how many answers there were.
    pub fn pump(&self, pager: &mut Pager) -> usize {
        let mut n = 0;
        for (id, r) in self.got.try_iter() {
            n += 1;
            match r {
                Ok(part) => pager.loaded(id, part),
                Err(e) => pager.failed(id, &e),
            }
        }
        n
    }
}

fn bounds_of(m: &SceneMesh) -> Aabb {
    let mut b = Aabb::EMPTY;
    m.positions
        .iter()
        .for_each(|p| b.grow(Vec3::from_array(*p)));
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: u32, x: f32, error: f32, stand_in: Option<u32>) -> PartInfo {
        PartInfo {
            id: PartId(id),
            bounds: Aabb {
                min: Vec3::new(x, -5.0, -5.0),
                max: Vec3::new(x + 10.0, 5.0, 5.0),
            },
            bytes: 100,
            stamp: 1,
            error,
            stand_in: stand_in.map(PartId),
            ..PartInfo::default()
        }
    }

    /// One overview over two exact parts.
    fn tree() -> Vec<PartInfo> {
        vec![
            info(0, 0.0, 1.0, None),
            info(1, 0.0, 0.0, Some(0)),
            info(2, 5.0, 0.0, Some(0)),
        ]
    }

    fn view(distance: f32) -> PagingView<'static> {
        let eye = Vec3::new(-distance, 0.0, 0.0);
        let view_proj = Mat4::perspective_infinite_reverse_rh(1.0, 1.0, 0.1)
            * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Z);
        PagingView {
            view_proj,
            eye,
            size_px: (1000, 1000),
            tolerance_px: 2.0,
            hidden: None,
        }
    }

    fn part(element: u32) -> Part {
        let m = SceneMesh {
            element,
            tag: 0,
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]],
        };
        Part {
            meshes: vec![Arc::new(m)],
            stamp: 1,
            ..Part::default()
        }
    }

    #[test]
    fn the_section_asks_for_the_exact_parts_it_cuts() {
        let p = Pager::new(tree(), 1000);
        let at = |x: f32| [HalfSpace { n: Vec3::X, d: x }];
        assert_eq!(p.cut_by(&at(2.0), 1000), [PartId(1)]);
        assert_eq!(p.cut_by(&at(7.0), 1000), [PartId(1), PartId(2)]);
        assert_eq!(p.cut_by(&at(7.0), 100), [PartId(1)], "only what fits");
        assert!(p.cut_by(&at(40.0), 1000).is_empty());
    }

    #[test]
    fn the_loader_fills_the_pager_from_a_source() {
        let m = |e| part(e).meshes.remove(0);
        let source = Arc::new(crate::MemorySource::new(vec![
            (*m(1)).clone(),
            (*m(2)).clone(),
        ]));
        let mut p = Pager::new(source.parts().expect("parts"), 1 << 24);
        let loader = Loader::new(source, 1 << 24);
        let all = p.plan(&view(20.0), &[]);
        let n = all.wants.len();
        assert!(n > 0);
        loader.ask(all.wants);
        let mut got = 0;
        for _ in 0..1000 {
            got += loader.pump(&mut p);
            if got == n {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let after = p.plan(&view(20.0), &[]);
        assert_eq!((got, after.resident), (n, after.wanted));
        assert_eq!(p.scene().meshes.len(), 2);
    }

    #[test]
    fn a_late_cancel_keeps_the_newer_load_and_a_full_budget_is_not_asked_every_plan() {
        let mut p = Pager::new(tree(), 1 << 20);
        p.plan(&view(5000.0), &[]);
        p.cancel();
        assert_eq!(p.plan(&view(5000.0), &[]).wants.len(), 1);
        p.failed(PartId(0), &SourceError::Cancelled);
        assert!(p.plan(&view(5000.0), &[]).wants.is_empty(), "still pending");
        let full = SourceError::OverBudget { need: 2, free: 1 };
        p.failed(PartId(0), &full);
        assert_eq!(
            p.plan(&view(5000.0), &[]).wants.len(),
            1,
            "no hole is left for good"
        );
        p.failed(PartId(0), &full);
        assert!(
            p.plan(&view(5000.0), &[]).wants.is_empty(),
            "but not every frame"
        );
        assert!(!p.busy());
        assert_eq!(
            p.plan(&view(20.0), &[]).wants.len(),
            3,
            "another view asks again"
        );
    }

    fn drawn(p: &Pager) -> Vec<u32> {
        p.drawn().map(|d| d.0).collect()
    }

    #[test]
    fn the_coarse_part_stays_until_all_that_replace_it_are_there() {
        let mut p = Pager::new(tree(), 1 << 20);
        let far = p.plan(&view(5000.0), &[]);
        assert_eq!(far.wants.len(), 1, "far off the overview is enough");
        p.loaded(PartId(0), part(0));
        let near = p.plan(&view(20.0), &[]);
        assert_eq!(near.wants.len(), 2);
        assert_eq!(drawn(&p), [0]);
        assert_eq!(near.simplified, [PartId(0)]);
        p.loaded(PartId(1), part(1));
        p.plan(&view(20.0), &[]);
        assert_eq!(drawn(&p), [0], "one child is not enough");
        p.loaded(PartId(2), part(2));
        let all = p.plan(&view(20.0), &[]);
        assert_eq!(drawn(&p), [1, 2]);
        assert!(all.changed && all.simplified.is_empty() && all.wants.is_empty());
        assert_eq!(p.scene().meshes.len(), 2);
        // and back: the overview is still resident, nothing is loaded again
        let back = p.plan(&view(5000.0), &[]);
        assert_eq!((drawn(&p), back.wants.len()), (vec![0], 0));
    }

    #[test]
    fn the_budget_holds_and_a_selected_element_is_exact_all_the_same() {
        let mut p = Pager::new(tree(), 150);
        let a = p.plan(&view(20.0), &[]);
        assert!(a.limited);
        assert_eq!(a.wants.len(), 1);
        p.loaded(PartId(0), part(0));
        let b = p.plan(&view(5000.0), &[PartId(2)]);
        assert_eq!(
            b.wants.len(),
            2,
            "selection refines its ancestors at any distance"
        );
        assert_eq!(b.wants[0].part, PartId(2));
    }

    #[test]
    fn an_edit_reloads_only_its_part_and_a_damaged_one_keeps_the_stand_in() {
        let mut p = Pager::new(tree(), 1 << 20);
        p.plan(&view(20.0), &[]);
        (0..3).for_each(|i| p.loaded(PartId(i), part(i)));
        p.plan(&view(20.0), &[]);
        let mut edited = tree();
        edited[2].stamp = 2;
        p.set_parts(edited);
        let after = p.plan(&view(20.0), &[]);
        assert_eq!(
            after.wants.iter().map(|w| w.part.0).collect::<Vec<_>>(),
            [2]
        );
        assert_eq!(drawn(&p), [1, 2], "the old content stays meanwhile");
        p.failed(PartId(2), &SourceError::Damaged("test".into()));
        assert!(p.plan(&view(20.0), &[]).wants.is_empty());
        let mut q = Pager::new(tree(), 1 << 20);
        q.plan(&view(20.0), &[]);
        q.loaded(PartId(0), part(0));
        q.loaded(PartId(1), part(1));
        q.failed(PartId(2), &SourceError::Damaged("test".into()));
        q.plan(&view(20.0), &[]);
        assert_eq!(drawn(&q), [0]);
    }
}
