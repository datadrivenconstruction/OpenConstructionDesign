// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plan selection: "window" box (left-to-right, fully inside only) and
//! "crossing" box (right-to-left, any touch), Ctrl adds, Shift removes, Tab cycles
//! candidates under the cursor ("2 of 3"), category filter with counters, "Select similar".
//! Pure functions over `Editor`; input and drawing live in `plan_view`.

use crate::editor::{by_id, Editor, Sel};
use crate::opening_tool::Kind;
use ddc_geom::{v2, V2};
pub use ddc_view::select::{combine, BoxMode};
use std::collections::{HashMap, HashSet};

/// Element outlines in the plan (world, m).
pub fn outlines(ed: &Editor, s: Sel) -> Vec<Vec<V2>> {
    match s {
        Sel::Wall(id) => crate::editor::wall_index(&ed.walls, id)
            .and_then(|i| ed.plan.get(i).cloned())
            .unwrap_or_default(),
        Sel::Opening(id) => opening_quad(ed, id).into_iter().collect(),
        Sel::Slab(id) => by_id(&ed.slabs, id, |x| x.id)
            .and_then(|x| x.rings.first().cloned())
            .into_iter()
            .collect(),
        Sel::Room(id) => by_id(&ed.rooms, id, |x| x.id)
            .and_then(|x| x.rings.first().cloned())
            .into_iter()
            .collect(),
        Sel::Curtain(id) | Sel::Panel(id, _) => ed
            .curtain_lines
            .iter()
            .filter(|l| l.0 == id)
            .map(|&(_, a, b)| quad(a, b, 0.05))
            .collect(),
        Sel::Mass(id) => by_id(&ed.mass_plan, id, |m| m.0)
            .map(|m| m.1.clone())
            .unwrap_or_default(),
        Sel::Mep(_) | Sel::Comp(_) => ed.big.outlines(s),
        Sel::Ext(c, id) => ed.struct_fp.rings(c, id).to_vec(),
        Sel::Anno(id) => crate::annot_text::outlines(ed, id),
        Sel::Body(k, id) => ed
            .bodies
            .iter()
            .find(|b| b.kind == k && b.id == id)
            .map(|b| b.hull.clone())
            .into_iter()
            .collect(),
    }
}

fn quad(a: V2, b: V2, half: f64) -> Vec<V2> {
    let d = b - a;
    let l = d.len().max(1e-12);
    let n = v2(-d.y / l * half, d.x / l * half);
    vec![a + n, b + n, b - n, a - n]
}

/// An opening as a rectangle within the host's thickness; on an arc wall square to its own chord.
fn opening_quad(ed: &Editor, id: i64) -> Option<Vec<V2>> {
    // asked for every element of a frame: ids are in order, so look them up
    let o = match ed.openings.binary_search_by_key(&id, |o| o.id) {
        Ok(i) => &ed.openings[i],
        Err(_) => ed.opening(id)?,
    };
    let w = &ed.walls[crate::editor::wall_index(&ed.walls, o.wall)?];
    Some(opening_ring(&ed.host(w), o.along, o.width))
}

/// The same for an opening whose host is at hand.
pub(crate) fn opening_ring(host: &crate::opening_tool::HostWall, along: f64, width: f64) -> Vec<V2> {
    let h = host.flat(along, width);
    quad(h.at(along, h.mid), h.at(along + width, h.mid), h.half + 0.02)
}

/// A selection box may start on `p`: nothing there but unselected areas (rooms, zones,
/// floors, ceilings, terrain), which fill the plan and are never dragged before they are selected.
pub fn box_start(ed: &Editor, p: V2, r: f64, visible: impl Fn(Sel) -> bool) -> bool {
    let zone = crate::editor::structx::code_of("zone");
    let area = |s: &Sel| {
        matches!(
            s,
            Sel::Room(_) | Sel::Slab(_) | Sel::Body(crate::editor::bodies::BodyKind::Ceiling, _)
        ) || matches!(s, Sel::Ext(c, _) if *c == crate::scene_ids::EXT_TOPO || Some(*c) == zone)
    };
    // point editing of a terrain or a slab takes its own presses
    ed.topo.tool.is_none()
        && ed.shape.is_none()
        && crate::grips::hit(ed, p).is_none()
        && ed.view_grip_at(p).is_none()
        && candidates(ed, p, r, visible)
            .iter()
            .flatten()
            .all(|s| area(s) && !ed.selection.contains(s))
}

#[cfg(test)]
thread_local! {
    /// Walks [`kept`] has made.
    pub(crate) static WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What `make` reads off a selection, made again only for another selection or `key`: a panel
/// asks in every frame.
pub(crate) fn kept<K, T>(ui: &egui::Ui, id: &str, key: K, sels: &[Sel], make: impl FnOnce() -> T) -> std::sync::Arc<T>
where
    K: PartialEq + Send + Sync + 'static,
    T: Send + Sync + 'static,
{
    type Slot<K, T> = std::sync::Arc<(K, Vec<Sel>, std::sync::Arc<T>)>;
    let id = egui::Id::new(("ddc.kept", id));
    if let Some(s) = ui.data(|d| d.get_temp::<Slot<K, T>>(id)).filter(|s| s.0 == key && s.1 == sels) {
        return s.2.clone();
    }
    #[cfg(test)]
    WALKS.with(|c| c.set(c.get() + 1));
    let made = std::sync::Arc::new(make());
    ui.data_mut(|d| d.insert_temp::<Slot<K, T>>(id, std::sync::Arc::new((key, sels.to_vec(), made.clone()))));
    made
}

/// All elements of the view (order: walls, openings, curtain walls, slabs, rooms, shapes in
/// the plan cut).
pub fn all(ed: &Editor) -> Vec<Sel> {
    let mut v: Vec<Sel> = ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
    v.extend(ed.openings.iter().map(|o| Sel::Opening(o.id)));
    v.extend(ed.curtains.iter().map(|c| Sel::Curtain(c.id)));
    v.extend(ed.slabs.iter().map(|s| Sel::Slab(s.id)));
    v.extend(ed.rooms.iter().map(|r| Sel::Room(r.id)));
    v.extend(ed.mass_plan.iter().map(|m| Sel::Mass(m.0)));
    v.extend(ed.big.plan_sels(ed.level));
    v.extend(ed.struct_fp.sels());
    v.extend(ed.bodies.iter().map(|b| Sel::Body(b.kind, b.id)));
    v
}

pub fn inside_poly(p: V2, poly: &[V2]) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
    }
    c
}

fn seg_cross(a: V2, b: V2, c: V2, d: V2) -> bool {
    let o = |p: V2, q: V2, r: V2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
}

/// Elements in the box `a`-`b` (world). Window: all vertices inside; crossing: any touch.
pub fn in_box(ed: &Editor, a: V2, b: V2, mode: BoxMode, visible: impl Fn(Sel) -> bool) -> Vec<Sel> {
    let (lo, hi) = (
        v2(a.x.min(b.x), a.y.min(b.y)),
        v2(a.x.max(b.x), a.y.max(b.y)),
    );
    let inr = |p: V2| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y;
    let r = [lo, v2(hi.x, lo.y), hi, v2(lo.x, hi.y)];
    // bounds from the plan index: outlines are computed only for elements touching the box
    let near: std::collections::HashSet<Sel> = ed
        .big
        .plan_index(ed)
        .rect(lo, hi, 1e-9)
        .into_iter()
        .collect();
    all(ed)
        .into_iter()
        .filter(|s| near.contains(s))
        // annotations are not in the plan index: their bounds are already in the view cache
        .chain(crate::annot_text::plan_ids(ed).into_iter().map(Sel::Anno))
        .filter(|&s| visible(s))
        .filter(|&s| {
            let os = outlines(ed, s);
            if os.is_empty() {
                return false;
            }
            // a box inside a terrain must not take the terrain: only its outline counts
            let fill = !matches!(s, Sel::Ext(c, _) if c == crate::scene_ids::EXT_TOPO);
            match mode {
                BoxMode::Window => os.iter().flatten().all(|&p| inr(p)),
                BoxMode::Crossing => os.iter().any(|o| {
                    o.iter().any(|&p| inr(p))
                        || (fill && r.iter().any(|&c| inside_poly(c, o)))
                        || (0..o.len()).any(|i| {
                            let (p, q) = (o[i], o[(i + 1) % o.len()]);
                            (0..4).any(|k| seg_cross(p, q, r[k], r[(k + 1) % 4]))
                        })
                }),
            }
        })
        .collect()
}

/// Walls connected end-to-end to wall `id` (a chain), including it.
pub fn wall_chain(ed: &Editor, id: i64) -> Vec<Sel> {
    const TOL: f64 = 1e-3;
    // ends by cell of the tolerance: a scan of all walls per chain member is quadratic
    let cell = |p: V2| ((p.x / TOL).floor() as i64, (p.y / TOL).floor() as i64);
    let mut ends: HashMap<(i64, i64), Vec<(usize, V2)>> = HashMap::new();
    let mut at: HashMap<i64, usize> = HashMap::new();
    for (k, w) in ed.walls.iter().enumerate() {
        at.insert(w.id, k);
        for e in [w.a, w.b] {
            ends.entry(cell(e)).or_default().push((k, e));
        }
    }
    let mut seen = vec![id];
    let mut known = HashSet::from([id]);
    let mut i = 0;
    while i < seen.len() {
        let Some(w) = at.get(&seen[i]).map(|&k| &ed.walls[k]) else {
            break;
        };
        let mut next = vec![];
        for p in [w.a, w.b] {
            let (x, y) = cell(p);
            for c in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (x + dx, y + dy))) {
                let here = ends.get(&c).into_iter().flatten();
                next.extend(here.filter(|e| (e.1 - p).len() < TOL).map(|e| e.0));
            }
        }
        // the order of the wall list
        next.sort_unstable();
        seen.extend(next.into_iter().map(|k| ed.walls[k].id).filter(|&n| known.insert(n)));
        i += 1;
    }
    seen.into_iter().map(Sel::Wall).collect()
}

/// Walls whose outline or ends come within `r` of `p`, with a margin of one metre for half
/// the thickness: the hosts of every opening that can be hit there.
fn walls_near(ed: &Editor, p: V2, r: f64) -> HashSet<i64> {
    let pad = r + 1.0;
    let near = ed.walls.iter().zip(&ed.plan).filter(|(w, o)| {
        // with no outline only the ends are known, and an arc goes far beyond them
        if o.is_empty() && w.bulge != 0.0 {
            return true;
        }
        let (mut lo, mut hi) = (v2(w.a.x.min(w.b.x), w.a.y.min(w.b.y)), v2(w.a.x.max(w.b.x), w.a.y.max(w.b.y)));
        for q in o.iter().flatten() {
            lo = v2(lo.x.min(q.x), lo.y.min(q.y));
            hi = v2(hi.x.max(q.x), hi.y.max(q.y));
        }
        p.x >= lo.x - pad && p.x <= hi.x + pad && p.y >= lo.y - pad && p.y <= hi.y + pad
    });
    near.map(|(w, _)| w.id).collect()
}

/// Tab candidates under the cursor: element -> wall chain -> host -> enclosing (room,
/// slab). `r` is the pick radius, m.
pub fn candidates(ed: &Editor, p: V2, r: f64, visible: impl Fn(Sel) -> bool) -> Vec<Vec<Sel>> {
    let hit = |s: Sel| {
        // a roof is picked by its edges only, as by a click
        let edge_only = matches!(s, Sel::Ext(c, _) if crate::editor::structx::edge_only(c));
        outlines(ed, s).iter().any(|o| {
            (!edge_only && inside_poly(p, o))
                || (0..o.len()).any(|i| {
                    let (a, b) = (o[i], o[(i + 1) % o.len()]);
                    (crate::snap::closest_on_segment(p, a, b).0 - p).len() <= r
                })
        })
    };
    let mut v: Vec<Vec<Sel>> = vec![];
    for id in crate::annot_text::hits(ed, p, r) {
        if visible(Sel::Anno(id)) {
            v.push(vec![Sel::Anno(id)]);
        }
    }
    // walls by the point first: visibility and outlines of every opening and wall of the
    // level on each pick are quadratic
    let near = walls_near(ed, p, r);
    for o in &ed.openings {
        let s = Sel::Opening(o.id);
        if near.contains(&o.wall) && visible(s) && hit(s) {
            v.push(vec![Sel::Opening(o.id)]);
            v.push(vec![Sel::Wall(o.wall)]);
        }
    }
    for w in &ed.walls {
        let s = Sel::Wall(w.id);
        if near.contains(&w.id) && visible(s) && hit(s) {
            if !v.contains(&vec![s]) {
                v.push(vec![s]);
            }
            let ch = wall_chain(ed, w.id);
            if ch.len() > 1 && !v.contains(&ch) {
                v.push(ch);
            }
        }
    }
    for s in all(ed) {
        let kind = matches!(
            s,
            Sel::Curtain(_)
                | Sel::Room(_)
                | Sel::Slab(_)
                | Sel::Mass(_)
                | Sel::Mep(_)
                | Sel::Comp(_)
                | Sel::Ext(..)
                | Sel::Body(..)
        );
        if kind && visible(s) && hit(s) {
            v.push(vec![s]);
        }
    }
    v
}

/// Tab cycle: the point where it started and the current index.
#[derive(Clone, Debug, Default)]
pub struct Cycle {
    pub at: Option<V2>,
    pub list: Vec<Vec<Sel>>,
    pub idx: usize,
}

impl Cycle {
    /// Next candidate; a new point (farther than `r`) restarts the cycle.
    pub fn next(
        &mut self,
        ed: &Editor,
        p: V2,
        r: f64,
        visible: impl Fn(Sel) -> bool,
    ) -> Option<&[Sel]> {
        if self.at.is_none_or(|a| (a - p).len() > r) {
            self.list = candidates(ed, p, r, visible);
            self.at = Some(p);
            self.idx = 0;
        } else if !self.list.is_empty() {
            self.idx = (self.idx + 1) % self.list.len();
        }
        self.list.get(self.idx).map(|v| v.as_slice())
    }
    /// "2 of 3" (1-based); None if fewer than two candidates.
    pub fn label(&self) -> Option<(usize, usize)> {
        (self.list.len() > 1).then_some((self.idx + 1, self.list.len()))
    }
    pub fn current(&self) -> Option<&[Sel]> {
        self.list.get(self.idx).map(|v| v.as_slice())
    }
}

/// Filter category key.
pub fn category(ed: &Editor, s: Sel) -> &'static str {
    match s {
        Sel::Wall(_) => "wall",
        Sel::Opening(id) => match ed.opening(id).map(|o| o.kind) {
            Some(Kind::Void) => "opening",
            Some(Kind::Window) => "window",
            _ => "door",
        },
        Sel::Curtain(_) | Sel::Panel(..) => "curtain",
        Sel::Slab(_) => "floor",
        Sel::Room(_) => "room",
        Sel::Mass(_) => "mass",
        Sel::Mep(_) => "mep",
        Sel::Comp(_) => "comp",
        Sel::Anno(_) => "anno",
        Sel::Ext(c, _) => crate::editor::structx::category_of(c),
        Sel::Body(k, _) => crate::editor::bodies::category_key(k),
    }
}

/// Catalog key of a category's name; a door and a window share theirs with the context menu.
pub fn name_key(category: &str) -> String {
    match category {
        "door" | "window" => format!("quick.cat.{category}"),
        _ => format!("selcat.{category}"),
    }
}

pub const CATEGORIES: [&str; 25] = [
    "wall",
    "door",
    "window",
    "opening",
    "curtain",
    "floor",
    "room",
    "imported",
    "column",
    "beam",
    "ceiling",
    "mass",
    "mep",
    "comp",
    "anno",
    crate::editor::structx::CATEGORY,
    "ramp",
    "room_sep",
    "zone",
    "roof",
    "stair",
    "railing",
    "shaft",
    "grid",
    "ref_plane",
];

/// Catalog key of a category's name: the filter's own word where it has one (doors and windows have
/// no other), else the selection's.
pub fn category_label_key(category: &str) -> String {
    match category {
        "wall" | "door" | "window" | "curtain" | "floor" | "room" | "mass" | "mep" | "comp" | "anno" | "structure" => {
            format!("flt.cat.{category}")
        }
        _ => format!("selcat.{category}"),
    }
}

/// Selection categories with counts (non-empty only, in `CATEGORIES` order).
pub fn counts(ed: &Editor, sel: &[Sel]) -> Vec<(&'static str, usize)> {
    CATEGORIES
        .iter()
        .map(|&c| (c, sel.iter().filter(|&&s| category(ed, s) == c).count()))
        .filter(|x| x.1 > 0)
        .collect()
}

/// Keep only the checked categories.
pub fn filter(ed: &Editor, sel: &[Sel], keep: &HashSet<&str>) -> Vec<Sel> {
    sel.iter()
        .copied()
        .filter(|&s| keep.contains(category(ed, s)))
        .collect()
}

/// Every instance of the type of `s` (any typed category); None when `s` has no type.
pub fn typed_instances(ed: &Editor, s: Sel) -> Option<Vec<Sel>> {
    let fam = crate::elem::of_sel(s)?;
    let t = ed.model.type_ref(fam.table, sel_id(s)?).ok().flatten()?;
    let rows = ed.model.instances_of(t).ok()?;
    // only the source's own table: a column type is also a beam type
    Some(
        rows.into_iter()
            .filter(|(table, _)| *table == fam.table)
            .filter_map(|(table, id)| crate::elem::by_table(table).and_then(|f| f.sel(id)))
            .collect(),
    )
}

fn sel_id(s: Sel) -> Option<i64> {
    match s {
        Sel::Wall(i) | Sel::Opening(i) | Sel::Curtain(i) | Sel::Slab(i) | Sel::Room(i) => Some(i),
        Sel::Mass(i) | Sel::Mep(i) | Sel::Comp(i) | Sel::Anno(i) => Some(i),
        Sel::Ext(_, i) | Sel::Body(_, i) => Some(i),
        Sel::Panel(..) => None,
    }
}

/// "Select similar": same type (walls by type, openings by kind and size) in the view or in the
/// whole project (all model levels).
/// Solids of the same material and form kind as solid `id` (this level, or the project).
fn similar_solids(ed: &Editor, id: i64, project: bool) -> Vec<i64> {
    let Ok(me) = ed.model.solid(id) else {
        return vec![];
    };
    let all = ed.model.solids(if project { None } else { Some(ed.level) });
    all.unwrap_or_default()
        .into_iter()
        .filter(|(_, s)| {
            s.material == me.material
                && s.void == me.void
                && std::mem::discriminant(&s.form) == std::mem::discriminant(&me.form)
        })
        .map(|(i, _)| i)
        .collect()
}

/// Solids of the level as selections (Select all in 3D).
pub fn level_solids(ed: &Editor) -> Vec<Sel> {
    let c = crate::scene_ids::EXT_SOLID;
    let all = ed.model.solids(Some(ed.level)).unwrap_or_default();
    all.into_iter().map(|(i, _)| Sel::Ext(c, i)).collect()
}

pub fn similar(ed: &Editor, s: Sel, project: bool, visible: impl Fn(Sel) -> bool) -> Vec<Sel> {
    if project
        && matches!(
            s,
            Sel::Opening(_) | Sel::Slab(_) | Sel::Room(_) | Sel::Curtain(_)
        )
    {
        return crate::query::same_type_project(ed, s);
    }
    match s {
        Sel::Wall(id) => {
            let Some(ty) = ed.walls.iter().find(|w| w.id == id).map(|w| w.wall_type) else {
                return vec![];
            };
            if project {
                let mut st = match ed
                    .model
                    .sql()
                    .prepare("SELECT id FROM wall WHERE wtype=?1 ORDER BY id")
                {
                    Ok(st) => st,
                    Err(_) => return vec![],
                };
                let ids = st.query_map([ty], |r| r.get::<_, i64>(0));
                return ids
                    .map(|it| it.flatten().map(Sel::Wall).collect())
                    .unwrap_or_default();
            }
            ed.walls
                .iter()
                .filter(|w| w.wall_type == ty)
                .map(|w| Sel::Wall(w.id))
                .filter(|&s| visible(s))
                .collect()
        }
        Sel::Opening(id) => {
            let Some(o) = ed.opening(id).copied() else {
                return vec![];
            };
            // the same door or window type; without one, the same size
            let ty = |id| ed.model.opening_type(id).ok().flatten();
            let mine = ty(id);
            ed.openings
                .iter()
                .filter(|q| {
                    let sized = (q.width - o.width).abs() < 1e-6 && (q.height - o.height).abs() < 1e-6;
                    q.kind == o.kind && ty(q.id) == mine && (mine.is_some() || sized)
                })
                .map(|q| Sel::Opening(q.id))
                .filter(|&s| project || visible(s))
                .collect()
        }
        Sel::Anno(_) => crate::annot_text::plan_ids(ed)
            .into_iter()
            .map(Sel::Anno)
            .filter(|&x| project || visible(x))
            .collect(),
        Sel::Ext(c, id) if c == crate::scene_ids::EXT_SOLID => similar_solids(ed, id, project)
            .into_iter()
            .map(|i| Sel::Ext(c, i))
            .filter(|&x| project || visible(x))
            .collect(),
        Sel::Ext(c, _) => all(ed)
            .into_iter()
            .filter(|&x| matches!(x, Sel::Ext(k, _) if k == c))
            .filter(|&x| project || visible(x))
            .collect(),
        // any other typed element: every instance of its type, through the type store
        other if typed_instances(ed, other).is_some() => typed_instances(ed, other)
            .unwrap_or_default()
            .into_iter()
            .filter(|&x| project || visible(x))
            .collect(),
        other => all(ed)
            .into_iter()
            .filter(|&x| std::mem::discriminant(&x) == std::mem::discriminant(&other))
            .filter(|&x| project || visible(x))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modify_tools::tests::walls;

    #[test]
    fn outlines_of_a_large_selection_do_not_walk_the_walls() {
        use crate::editor::{WALL_LOOKUPS, WALL_SCANS};
        let mut ed = Editor::new_in_memory().unwrap();
        let lines: Vec<_> = (0..300).map(|k| ((0.0, f64::from(k)), (3.0, f64::from(k)))).collect();
        walls(&mut ed, &lines);
        let sel: Vec<Sel> = ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        WALL_LOOKUPS.with(|c| c.set(0));
        WALL_SCANS.with(|c| c.set(0));
        assert!(sel.iter().all(|&s| !outlines(&ed, s).is_empty()));
        assert_eq!((WALL_LOOKUPS.with(|c| c.get()), WALL_SCANS.with(|c| c.get())), (300, 0));
    }

    #[test]
    fn a_selection_is_walked_once_while_it_stays() {
        let ctx = egui::Context::default();
        WALKS.with(|c| c.set(0));
        let mut sels = vec![Sel::Wall(1), Sel::Wall(2)];
        let ask = |key: u64, sels: &[Sel]| {
            let mut n = 0;
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| n = *kept(ui, "t", key, sels, || sels.len()));
            });
            n
        };
        assert_eq!((ask(1, &sels), ask(1, &sels), WALKS.with(|c| c.get())), (2, 2, 1));
        sels.pop();
        assert_eq!((ask(1, &sels), ask(2, &sels), WALKS.with(|c| c.get())), (1, 1, 3));
    }

    #[test]
    fn window_needs_whole_element_crossing_touches() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 0.0), (4.0, 0.0)), ((6.0, 0.0), (10.0, 0.0))],
        );
        let all = |_| true;
        let w = in_box(&ed, v2(-1.0, -1.0), v2(5.0, 1.0), BoxMode::Window, all);
        assert_eq!(w, vec![Sel::Wall(ed.walls[0].id)]);
        let c = in_box(&ed, v2(-1.0, -1.0), v2(7.0, 1.0), BoxMode::Crossing, all);
        assert_eq!(c.len(), 2);
        // a box fully inside a wall: crossing catches it, window does not
        let inner = (v2(1.0, -0.01), v2(2.0, 0.01));
        assert_eq!(
            in_box(&ed, inner.0, inner.1, BoxMode::Crossing, all).len(),
            1
        );
        assert!(in_box(&ed, inner.0, inner.1, BoxMode::Window, all).is_empty());
        assert_eq!(BoxMode::from_drag(10.0, 2.0), BoxMode::Crossing);
    }

    #[test]
    fn ctrl_adds_shift_removes() {
        let (a, b, c) = (Sel::Wall(1), Sel::Wall(2), Sel::Wall(3));
        assert_eq!(combine(&[a], &[b], true, false), vec![a, b]);
        assert_eq!(combine(&[a, b], &[b, c], false, true), vec![a]);
        assert_eq!(combine(&[a], &[c], false, false), vec![c]);
    }

    #[test]
    fn tab_cycles_wall_chain_and_counts() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0))],
        );
        let mut cy = Cycle::default();
        let first = cy.next(&ed, v2(2.0, 0.0), 0.1, |_| true).unwrap().to_vec();
        assert_eq!(first, vec![Sel::Wall(ed.walls[0].id)]);
        assert_eq!(cy.label(), Some((1, 2)));
        let second = cy.next(&ed, v2(2.0, 0.0), 0.1, |_| true).unwrap().to_vec();
        assert_eq!(second.len(), 2);
        assert_eq!(cy.label(), Some((2, 2)));
        cy.next(&ed, v2(2.0, 0.0), 0.1, |_| true);
        assert_eq!(cy.label(), Some((1, 2)));
    }

    #[test]
    fn a_pick_asks_only_about_what_is_at_the_point() {
        let mut ed = Editor::new_in_memory().unwrap();
        let rows: Vec<_> = (0..40).map(|i| ((0.0, 3.0 * i as f64), (4.0, 3.0 * i as f64))).collect();
        walls(&mut ed, &rows);
        let asked = std::cell::Cell::new(0);
        let found = candidates(&ed, v2(2.0, 30.0), 0.1, |_| {
            asked.set(asked.get() + 1);
            true
        });
        assert_eq!(found, vec![vec![Sel::Wall(ed.walls[10].id)]]);
        assert!(asked.get() <= 3, "asked about {} elements", asked.get());
    }

    #[test]
    fn a_curved_wall_without_an_outline_stays_a_host() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (10.0, 0.0))]);
        ed.walls[0].bulge = 1.0;
        ed.plan[0].clear();
        for y in [-5.0, 5.0] {
            assert!(walls_near(&ed, v2(5.0, y), 0.1).contains(&ed.walls[0].id));
        }
    }

    #[test]
    fn a_chain_is_listed_in_the_order_it_is_walked() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((8.0, 0.0), (12.0, 0.0)), ((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (8.0, 0.0)), ((0.0, 9.0), (4.0, 9.0))],
        );
        let id: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
        let want = [id[1], id[2], id[0]].map(Sel::Wall).to_vec();
        assert_eq!(wall_chain(&ed, id[1]), want);
    }

    /// Prints the time of one pick among 4 000 walls with 400 doors (the number to compare
    /// with a run of this test on the earlier code).
    #[test]
    fn timing_of_a_pick_among_four_thousand_walls() {
        let mut ed = Editor::new_in_memory().unwrap();
        let ty = ed.current_type().unwrap().id;
        let level = ed.level;
        let specs: Vec<ddc_model::WallSpec> = (0..4000)
            .map(|i| {
                let (x, y) = ((i % 50) as f64 * 3.0, (i / 50) as f64 * 4.0);
                ddc_model::WallSpec { a: (x, y), b: (x + 3.0, y), level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None }
            })
            .collect();
        let ids = ed.model.add_walls(&specs).unwrap();
        for &w in ids.iter().step_by(10) {
            let door = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
            ed.model.add_opening(w, &door).unwrap();
        }
        ed.reload().unwrap();
        let p = v2(76.5, 160.0);
        let started = std::time::Instant::now();
        let mut found = vec![];
        for _ in 0..5 {
            found = candidates(&ed, p, 0.1, |_| true);
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0 / 5.0;
        eprintln!("TIMING pick among 4000 walls, 400 doors: {ms:.2} ms");
        assert!(found.contains(&vec![Sel::Wall(ids[2025])]));
    }

    #[test]
    fn filter_and_similar() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))],
        );
        let s = all(&ed);
        assert_eq!(counts(&ed, &s), vec![("wall", 2)]);
        let keep: HashSet<&str> = ["door"].into();
        assert!(filter(&ed, &s, &keep).is_empty());
        let sim = similar(&ed, s[0], false, |_| true);
        assert_eq!(sim.len(), 2);
        assert_eq!(similar(&ed, s[0], true, |_| true).len(), 2);
        assert_eq!(similar(&ed, s[0], false, |x| x != s[1]).len(), 1);
    }
}

#[cfg(test)]
mod category_name_tests {
    #[test]
    fn every_category_has_a_name_in_every_language() {
        for &lang in ddc_ui::Lang::ALL {
            let cat = ddc_ui::Catalog::new(lang);
            for c in super::CATEGORIES {
                let key = super::category_label_key(c);
                assert_ne!(cat.t(&key), key, "{lang:?} {c}");
            }
        }
    }
}
