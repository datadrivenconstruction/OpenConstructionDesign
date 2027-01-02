// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tags of saved sections and elevations, and "tag all" of one view. A section tag is a `dim` row
//! like a plan tag, with `annot_view` naming the saved view and level 0, which no level has: the
//! plans, also those of an older build, leave it out. Its host point is the middle of what the view
//! draws of the host, so the tag follows the element in the view.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ddc_geom::{v2, V2};
use rusqlite::{params, Connection};

use super::super::{Ctx, P};
use super::bins::Obstacles;
use super::tag_types::Types;
use super::{hand, host_info, insert, paper_k, tag_rows, tag_size, Tag, TagCat, TagHost, TagSpec};
use crate::ops::Inv;
use crate::phases::ViewKey;
use crate::{AnnoView, Error, LineClass, Model, ViewPrim};

/// `dim.level` of a tag that belongs to a saved section.
pub(super) const NO_LEVEL: i64 = 0;

/// What a view draws of a host: the box of its cut parts, else of all its lines.
#[derive(Clone, Copy)]
struct Spot {
    lo: V2,
    hi: V2,
    cut: bool,
}

impl Spot {
    fn mid(&self) -> V2 {
        (self.lo + self.hi) * 0.5
    }
    fn half(&self) -> V2 {
        (self.hi - self.lo) * 0.5
    }
}

/// Hosts the prims show. A door or window is its opening, also when a component fills it.
fn spots(db: &Connection, prims: &[ViewPrim]) -> Result<BTreeMap<TagHost, Spot>, Error> {
    let filled: HashMap<i64, i64> = {
        let mut st = db.prepare_cached("SELECT comp, opening FROM opening_comp")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        v
    };
    let host = |table: &str, id: i64| match table {
        "wall" => Some(TagHost::Wall(id)),
        "opening" => Some(TagHost::Opening(id)),
        "comp" => Some(filled.get(&id).map_or(TagHost::Comp(id), |o| TagHost::Opening(*o))),
        _ => None,
    };
    let mut out: BTreeMap<TagHost, Spot> = BTreeMap::new();
    let mut add = |h: Option<TagHost>, pts: &[P], cut: bool| {
        let Some(h) = h else { return };
        for p in pts.iter().filter(|p| p.0.is_finite() && p.1.is_finite()) {
            let p = v2(p.0, p.1);
            let s = out.entry(h).or_insert(Spot { lo: p, hi: p, cut });
            if cut && !s.cut {
                *s = Spot { lo: p, hi: p, cut };
            } else if cut == s.cut {
                s.lo = v2(s.lo.x.min(p.x), s.lo.y.min(p.y));
                s.hi = v2(s.hi.x.max(p.x), s.hi.y.max(p.y));
            }
        }
    };
    for p in prims {
        match p {
            ViewPrim::SectionCut { table, element, rings, .. } => add(host(table, *element), rings, true),
            ViewPrim::Edge { table, element, a, b, .. } => add(host(table, *element), &[*a, *b], false),
            ViewPrim::Pane { table, element, ring } => add(host(table, *element), ring, false),
            ViewPrim::RoomTag { room, pos, cut, .. } => {
                let (w, h) = cut.unwrap_or_default();
                add(Some(TagHost::Room(*room)), &[(pos.0 - w / 2.0, pos.1 - h / 2.0), (pos.0 + w / 2.0, pos.1 + h / 2.0)], true);
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Ids of the tags of section `view`.
fn ids_of(db: &Connection, view: i64) -> Result<BTreeSet<i64>, Error> {
    if !super::tag_types::there(db)? {
        return Ok(BTreeSet::new());
    }
    let mut st = db.prepare_cached("SELECT id FROM dim WHERE kind='tag' AND annot_view=?1")?;
    let v = st.query_map([view], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// The section the tag `id` belongs to; None: a plan.
pub(super) fn view_of(db: &Connection, id: i64) -> Result<Option<i64>, Error> {
    if !super::tag_types::there(db)? {
        return Ok(None);
    }
    Ok(db.prepare_cached("SELECT annot_view FROM dim WHERE id=?1")?.query_row([id], |r| r.get(0))?)
}

/// The tags of a deleted section go with it.
pub(crate) fn drop_view(db: &Connection, mut inv: Inv, view: i64) -> Result<Inv, Error> {
    for id in ids_of(db, view)? {
        inv = inv.restore(db, "dim", "id", id)?;
        db.execute("DELETE FROM dim WHERE id=?1", [id])?;
    }
    Ok(inv)
}

/// The first place clear of the other tags: the middle of the element, above, below, beside it,
/// then rings further out. The flags: the tag stands off its element; it stands far from it.
fn place(spot: &Spot, (w, h): (f64, f64), obs: &Obstacles) -> (V2, (V2, V2), bool, bool) {
    let (c, half, gap) = (spot.mid(), spot.half(), 0.15);
    let (up, side) = (half.y + h / 2.0 + gap, half.x + w / 2.0 + gap);
    let mut cands = vec![(v2(0.0, 0.0), false, false)];
    cands.extend([v2(0.0, up), v2(0.0, -up), v2(side, 0.0), v2(-side, 0.0)].map(|o| (o, true, false)));
    let step = w.max(h) + 0.2;
    for k in 1..=6 {
        for j in 0..12 {
            let a = std::f64::consts::PI * j as f64 / 6.0;
            cands.push((v2(a.sin(), a.cos()) * (step * (1.0 + 0.5 * k as f64)), true, true));
        }
    }
    let rect = |o: V2| (c + o - v2(w / 2.0, h / 2.0), c + o + v2(w / 2.0, h / 2.0));
    let mut buf = vec![];
    let free = cands.iter().find(|(o, ..)| {
        let (lo, hi) = rect(*o);
        obs.clear_of_tags(lo, hi, &mut buf)
    });
    let (o, off, far) = free.copied().unwrap_or(cands[0]);
    (o, rect(o), off, far)
}

/// Where new tags of `new` stand in section `view`, whose drawing is `prims`; the tags `skip`
/// are being placed again. A host the view does not show is an error.
pub(super) fn plan(
    m: &Model,
    view: i64,
    prims: &[ViewPrim],
    new: &[TagHost],
    leader: bool,
    skip: &BTreeSet<i64>,
) -> Result<Vec<TagSpec>, Error> {
    let db = &m.db;
    let k = paper_k(m, AnnoView::Section(view))?;
    let at = spots(db, prims)?;
    let mut types = Types::load(db)?;
    let own = ids_of(db, view)?;
    let mut rows = tag_rows(db, Some(NO_LEVEL))?;
    rows.retain(|r| own.contains(&r.0));
    types.expect(rows.iter().map(|(id, s)| (*id, s.host)), new);
    let mut cx = Ctx { db, walls: BTreeMap::new() };
    let mut obs = Obstacles::new(vec![]);
    let mut again: BTreeMap<TagHost, i64> = BTreeMap::new();
    for (id, s) in rows {
        if skip.contains(&id) {
            again.insert(s.host, id);
            continue;
        }
        if let (Some(mut i), Some(p)) = (host_info(&mut cx, s.host)?, at.get(&s.host)) {
            types.fill(&mut cx, s.host, types.of_tag(id), &mut i)?;
            let (w, h) = tag_size(i.cat, &i.text);
            let (c, half) = (p.mid() + v2(s.offset.0, s.offset.1), v2(w, h) * (k / 2.0));
            obs.add_box((c - half, c + half));
        }
    }
    let mut out = vec![];
    for &h in new {
        let gone = || Error::Invalid(format!("tag: {} {} is not in the view", h.table(), h.id()));
        let mut i = host_info(&mut cx, h)?.ok_or_else(gone)?;
        let ty = match again.get(&h) {
            Some(id) => types.of_tag(*id),
            None => types.default_of(i.cat),
        };
        types.fill(&mut cx, h, ty, &mut i)?;
        let (tw, th) = tag_size(i.cat, &i.text);
        let (o, b, off, far) = place(at.get(&h).ok_or_else(gone)?, (tw * k, th * k), &obs);
        obs.add_box(b);
        out.push(TagSpec { level: NO_LEVEL, host: h, offset: (o.x, o.y), leader: leader || far || off && again.contains_key(&h) });
    }
    Ok(out)
}

impl Model {
    /// The tags of the saved section `view` on its drawing `prims`; a tag whose host the view
    /// does not show now is left out and comes back with it.
    pub fn section_tags(&self, view: i64, prims: &[ViewPrim]) -> Result<Vec<Tag>, Error> {
        let db = &self.db;
        let own = ids_of(db, view)?;
        if own.is_empty() {
            return Ok(vec![]);
        }
        let at = spots(db, prims)?;
        let mut types = Types::load(db)?;
        let mut rows = tag_rows(db, Some(NO_LEVEL))?;
        rows.retain(|(id, s)| own.contains(id) && at.contains_key(&s.host));
        types.expect(rows.iter().map(|(id, s)| (*id, s.host)), &[]);
        let extra = hand::extras(db, NO_LEVEL)?;
        let mut cx = Ctx { db, walls: BTreeMap::new() };
        let mut out = vec![];
        for (id, spec) in rows {
            let Some(p) = at.get(&spec.host) else { continue };
            let Some(mut i) = host_info(&mut cx, spec.host)? else { continue };
            types.fill(&mut cx, spec.host, types.of_tag(id), &mut i)?;
            let a = p.mid();
            let e = extra.get(&id).copied().unwrap_or_default();
            // the view is upright: "along" the element is level here
            let orient = e.2;
            out.push(Tag {
                id,
                spec,
                cat: i.cat,
                anchor: (a.x, a.y),
                head: (a.x + spec.offset.0, a.y + spec.offset.1),
                text: i.text,
                hand: e.0,
                elbow: e.1.map(|o| (a.x + o.0, a.y + o.1)),
                orient,
                angle: orient.angle(v2(1.0, 0.0)),
            });
        }
        Ok(out)
    }

    /// Puts the section's tags on its drawing; a tagged room loses its built-in label.
    pub(crate) fn add_section_tags(&self, view: i64, prims: &mut Vec<ViewPrim>) -> Result<(), Error> {
        let tags = self.section_tags(view, prims)?;
        let rooms: BTreeSet<i64> = tags.iter().filter(|t| matches!(t.spec.host, TagHost::Room(_))).map(|t| t.spec.host.id()).collect();
        prims.retain(|p| !matches!(p, ViewPrim::RoomTag { room, .. } if rooms.contains(room)));
        prims.extend(tags.into_iter().map(|tag| ViewPrim::Tag { tag }));
        Ok(())
    }

    /// The drawing of section `view` with no tags, hidden elements left out.
    pub(super) fn section_untagged(&self, view: i64) -> Result<Vec<ViewPrim>, Error> {
        let mut v = self.section_view_annotated(view, &self.grid_axes(None)?)?;
        self.hide_in_drawing(ViewKey::Section(view), &mut v.prims)?;
        Ok(v.prims)
    }

    /// Hosts of categories `cats` a view shows that have no tag in it: on a plan the elements of
    /// its level and the walls and openings of lower levels it cuts, in a section what it cuts or
    /// sees. Elements hidden in the view are left out.
    pub fn untagged_in(&self, view: ViewKey, cats: &[TagCat]) -> Result<Vec<TagHost>, Error> {
        match view {
            ViewKey::Plan(level) => {
                let new = self.untagged(level, cats)?;
                // the rule that hides elements works on drawn parts: one stands for each host
                let mut parts: Vec<ViewPrim> = new
                    .iter()
                    .map(|h| ViewPrim::Edge { table: h.table(), element: h.id(), class: LineClass::Projection, a: (0.0, 0.0), b: (0.0, 0.0) })
                    .collect();
                self.hide_in_drawing(view, &mut parts)?;
                let shown: BTreeSet<(&str, i64)> = parts.iter().filter_map(crate::view_gfx::prim_ref).collect();
                Ok(new.into_iter().filter(|h| shown.contains(&(h.table(), h.id()))).collect())
            }
            ViewKey::Section(id) => Ok(self.untagged_on(id, &self.section_untagged(id)?, cats)?),
            ViewKey::ThreeD => Ok(vec![]),
        }
    }

    /// [`Model::untagged_in`] counted by category.
    pub fn untagged_counts(&self, view: ViewKey, cats: &[TagCat]) -> Result<BTreeMap<TagCat, usize>, Error> {
        let mut out = BTreeMap::new();
        for h in self.untagged_in(view, cats)? {
            if let Some(c) = super::tag_types::cat_of(&self.db, h)? {
                *out.entry(c).or_insert(0) += 1;
            }
        }
        Ok(out)
    }

    /// Whether the saved section `view` has tags, shown now or not.
    pub fn has_section_tags(&self, view: i64) -> Result<bool, Error> {
        Ok(!ids_of(&self.db, view)?.is_empty())
    }

    fn untagged_on(&self, view: i64, prims: &[ViewPrim], cats: &[TagCat]) -> Result<Vec<TagHost>, Error> {
        let own = ids_of(&self.db, view)?;
        let have: BTreeSet<TagHost> = tag_rows(&self.db, Some(NO_LEVEL))?.into_iter().filter(|t| own.contains(&t.0)).map(|t| t.1.host).collect();
        let mut cx = Ctx { db: &self.db, walls: BTreeMap::new() };
        let mut out = vec![];
        for h in spots(&self.db, prims)?.into_keys().filter(|h| !have.contains(h)) {
            if host_info(&mut cx, h)?.is_some_and(|i| cats.contains(&i.cat)) {
                out.push(h);
            }
        }
        Ok(out)
    }

    /// "Tag all" of one view ([`Model::untagged_in`]), without overlaps, in one operation.
    pub fn tag_all_in(&mut self, view: ViewKey, cats: &[TagCat], leader: bool) -> Result<Vec<i64>, Error> {
        match view {
            ViewKey::Plan(_) => {
                let new = self.untagged_in(view, cats)?;
                self.tag_hosts_in(view, &new, leader)
            }
            ViewKey::Section(id) => {
                let prims = self.section_untagged(id)?;
                let new = self.untagged_on(id, &prims, cats)?;
                self.tag_on_section(id, &prims, &new, leader)
            }
            ViewKey::ThreeD => Err(Error::Invalid("a 3D view takes no tags".into())),
        }
    }

    /// Tags `hosts` in one view, clear of each other, in one operation.
    pub fn tag_hosts_in(&mut self, view: ViewKey, hosts: &[TagHost], leader: bool) -> Result<Vec<i64>, Error> {
        if hosts.is_empty() {
            return Ok(vec![]);
        }
        match view {
            ViewKey::Plan(level) => {
                let specs = super::plan_tags(self, level, hosts, leader)?;
                self.add_tags(&specs)
            }
            ViewKey::Section(id) => self.tag_in_section(id, hosts, leader),
            ViewKey::ThreeD => Err(Error::Invalid("a 3D view takes no tags".into())),
        }
    }

    /// Tags `hosts` in the saved section `view`, one operation.
    pub fn tag_in_section(&mut self, view: i64, hosts: &[TagHost], leader: bool) -> Result<Vec<i64>, Error> {
        let prims = self.section_untagged(view)?;
        self.tag_on_section(view, &prims, hosts, leader)
    }

    fn tag_on_section(&mut self, view: i64, prims: &[ViewPrim], hosts: &[TagHost], leader: bool) -> Result<Vec<i64>, Error> {
        let specs = plan(self, view, prims, hosts, leader, &BTreeSet::new())?;
        if specs.is_empty() {
            return Ok(vec![]);
        }
        self.op("tag_add", |db| {
            let mut inv = Inv::default();
            let mut ids = vec![];
            for s in &specs {
                let id = insert(db, s)?;
                db.execute("UPDATE dim SET annot_view=?2 WHERE id=?1", params![id, view])?;
                inv = inv.delete("dim", "id", id);
                ids.push(id);
            }
            let first = ids[0];
            Ok((ids, first, inv))
        })
    }
}
