// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D bodies of the storeys that are not active, kept between scene builds. Building one needs a
//! reload of the storey and all its walls, so an edit rebuilds only the storeys whose walls or
//! openings it changed; a change of any table not known to be harmless rebuilds them all. The
//! scene is the same as the one built without the cache (`scoped_fuzz` compares them). On a large
//! model `storeys_bg` builds the missing bodies on a worker and hands them in here.

use super::levels::{OTHER_LEVEL, SITE};
use super::{Editor, Sel};
use crate::scene_ids::{away_wall, is_away};
use crate::view_gfx_ui::GfxLayer;
use ddc_model::Changes;
use ddc_render::{anchor::AnchorSet, SceneMesh};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Tables besides `mep3d::NON_ARCH` that shape no wall, opening, slab or curtain wall by
/// themselves: what they drive (wall rows, the view's paint) is followed on its own.
pub(super) const HARMLESS: &[&str] = &["prop", "pparam_val", "join_cache"];

/// What every storey's bodies depend on besides the model rows.
#[derive(Debug, PartialEq)]
struct Basis {
    levels: Vec<(i64, u64)>,
    rules: ddc_geom::detail::rules::DetailRules,
    height: u64,
    providers: bool,
    textures: u64,
    origin: [u64; 3],
}

#[derive(Debug)]
pub(super) struct Storey {
    dz: f32,
    meshes: Vec<Arc<SceneMesh>>,
    /// Heights before the shift by `dz`, mesh by mesh: another active level shifts them again
    /// without a rounding step.
    z: Vec<f32>,
    /// The wall or slab behind each mesh, with its [`body_key`]: in the scene they carry
    /// `OTHER_LEVEL` or a number that is not selectable.
    of: Vec<Option<(u64, Sel)>>,
    /// The element behind each mesh, then what it stands in: hiding asks for them.
    own: Vec<[Option<Sel>; 2]>,
    walls: HashSet<i64>,
    openings: HashSet<i64>,
    /// What finishes the reveals of its layered walls, which have a number each (`away_wall`).
    anchors: AnchorSet,
    /// Heights of its openings before the shift by `dz`.
    mids: Vec<f32>,
    /// The model moved on: shown only until a worker brings the new bodies.
    pub(super) stale: bool,
}

/// Bodies of the active storey as `Editor::scene` gives them, numbered by the editor's lists.
#[derive(Debug)]
pub(super) struct Own {
    level: i64,
    /// Ids of those lists, in order: the bodies serve only an editor with the same ones.
    ids: Vec<i64>,
    walls: HashSet<i64>,
    openings: HashSet<i64>,
    meshes: Vec<Arc<SceneMesh>>,
    pub(super) stale: bool,
    /// A scene already shows them.
    pub(super) used: bool,
}

impl Own {
    pub(super) fn of(ed: &Editor) -> Own {
        Own {
            level: ed.level,
            ids: list_ids(ed),
            walls: ed.walls.iter().map(|w| w.id).collect(),
            openings: ed.openings.iter().map(|o| o.id).collect(),
            meshes: ed.scene_drawn().meshes,
            stale: false,
            used: false,
        }
    }

    pub(super) fn level(&self) -> i64 {
        self.level
    }

    pub(super) fn fits(&self, ed: &Editor) -> bool {
        !self.stale && self.level == ed.level && self.ids == list_ids(ed)
    }
}

/// The numbering of `Editor::scene`: every list in order, each behind its length.
fn list_ids(ed: &Editor) -> Vec<i64> {
    let mut v = vec![ed.walls.len() as i64, ed.openings.len() as i64, ed.curtains.len() as i64, ed.slabs.len() as i64, ed.bodies.len() as i64];
    v.extend(ed.walls.iter().map(|w| w.id));
    v.extend(ed.openings.iter().map(|o| o.id));
    v.extend(ed.curtains.iter().map(|c| c.id));
    v.extend(ed.slabs.iter().map(|s| s.id));
    v
}

impl Storey {
    fn place(&mut self, dz: f32) {
        if self.dz.to_bits() == dz.to_bits() {
            return;
        }
        self.dz = dz;
        for (o, z) in self.anchors.openings.iter_mut().zip(&self.mids) {
            o.at[2] = z + dz;
        }
        let mut z = self.z.iter();
        for (m, of) in self.meshes.iter_mut().zip(&mut self.of) {
            let mut own = (**m).clone();
            for (p, z) in own.positions.iter_mut().zip(&mut z) {
                p[2] = z + dz;
            }
            if let Some(of) = of {
                of.0 = body_key(&own);
            }
            *m = Arc::new(own);
        }
    }
}

#[derive(Debug, Default)]
pub struct LevelScenes {
    head: Option<u64>,
    basis: Option<Basis>,
    gfx: Option<Arc<GfxLayer>>,
    pub(super) by: HashMap<i64, Storey>,
    /// Storeys built so far (tests and budgets read it).
    pub built: u64,
    pub(super) own: Option<Own>,
    pub(super) bg: super::storeys_bg::State,
}

/// What `ch` can change.
struct Dirty {
    levels: HashSet<i64>,
    /// A wall or opening no kept storey knows: where it stood before is not known.
    stray: bool,
}

/// Storeys whose bodies `ch` can change; None: any of them.
fn dirty(ed: &Editor, by: &HashMap<i64, Storey>, own: Option<&Own>, ch: &Changes) -> Option<Dirty> {
    let known = |t: &String| {
        matches!(t.as_str(), "wall" | "opening") || HARMLESS.contains(&t.as_str()) || crate::mep3d::NON_ARCH.contains(&t.as_str())
    };
    if ch.all || ch.whole("wall") || ch.whole("opening") || !ch.rows.keys().all(known) {
        return None;
    }
    let mut out = HashSet::new();
    let mut stray = false;
    let mut was = |out: &mut HashSet<i64>, has: &dyn Fn(&HashSet<i64>, &HashSet<i64>) -> bool| {
        let n = by.iter().filter(|(_, s)| has(&s.walls, &s.openings)).map(|(l, _)| out.insert(*l)).count();
        let o = own.filter(|o| has(&o.walls, &o.openings)).map(|o| out.insert(o.level)).is_some();
        stray |= n == 0 && !o;
    };
    let db = ed.model.sql();
    if ch.touched("wall") {
        let mut level = db.prepare_cached("SELECT level FROM wall WHERE id=?1").ok()?;
        // a wall whose body cuts another element may cut one of another storey
        let mut cuts = db.prepare_cached("SELECT 1 FROM geom_join WHERE winner_kind='wall' AND winner=?1").ok()?;
        for id in ch.ids("wall") {
            if cuts.exists([id]).ok()? {
                return None;
            }
            out.extend(level.query_row([id], |r| r.get::<_, i64>(0)).ok());
            was(&mut out, &|w, _| w.contains(&id));
        }
    }
    if ch.touched("opening") {
        let mut level = db
            .prepare_cached("SELECT w.level FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1")
            .ok()?;
        for id in ch.ids("opening") {
            out.extend(level.query_row([id], |r| r.get::<_, i64>(0)).ok());
            was(&mut out, &|_, o| o.contains(&id));
        }
    }
    Some(Dirty { levels: out, stray })
}

/// A body by its vertices: the scene may show an equal mesh of an earlier build.
pub(crate) fn body_key(m: &SceneMesh) -> u64 {
    m.positions.iter().flatten().fold(m.triangles.len() as u64, |h, v| {
        (h.rotate_left(5) ^ u64::from(v.to_bits())).wrapping_mul(0x517c_c1b7_2722_0a95)
    })
}

/// Walls and slabs of the storeys that are not active, by the address of their bodies and by
/// [`body_key`].
#[derive(Debug, Default)]
pub(crate) struct Sources {
    at: HashMap<usize, Sel>,
    key: HashMap<u64, Sel>,
}

impl Sources {
    /// Vertices are read only for a body the scene kept from an earlier build.
    pub(crate) fn of(&self, m: &Arc<SceneMesh>) -> Option<Sel> {
        let at = self.at.get(&(Arc::as_ptr(m) as usize));
        at.or_else(|| self.key.get(&body_key(m))).copied()
    }
}

impl LevelScenes {
    /// Addresses in `scene` of the bodies whose element, with what it stands in, passes `want`.
    /// The scene may keep an equal body of an earlier build in place of the one here: those are
    /// matched by [`body_key`]. `parts` are the bodies known not to come from here.
    pub(crate) fn bodies_of(&self, scene: &[Arc<SceneMesh>], parts: &HashSet<usize>, want: impl Fn(&[Option<Sel>; 2]) -> bool) -> HashSet<usize> {
        let at = |m: &Arc<SceneMesh>| Arc::as_ptr(m) as usize;
        let all = || self.by.values().flat_map(|s| s.meshes.iter().zip(&s.own));
        let wanted = || all().filter(|(_, own)| own[0].is_some() && want(own)).map(|(m, _)| m);
        let mut out: HashSet<usize> = wanted().map(at).collect();
        let known: HashSet<usize> = all().map(|(m, _)| at(m)).collect();
        let kept: Vec<_> = scene
            .iter()
            .filter(|m| is_away(m.element) && !known.contains(&at(m)) && !parts.contains(&at(m)))
            .collect();
        if !out.is_empty() && !kept.is_empty() {
            let keys: HashSet<u64> = wanted().map(|m| body_key(m)).collect();
            out.extend(kept.into_iter().filter(|m| keys.contains(&body_key(m))).map(at));
        }
        out
    }

    /// Texture frames and finishes of the layered walls of these storeys.
    pub(crate) fn anchors(&self) -> impl Iterator<Item = &AnchorSet> {
        self.by.values().map(|s| &s.anchors)
    }

    pub(crate) fn sources(&self) -> Sources {
        let mut out = Sources::default();
        for (m, of) in self.by.values().flat_map(|s| s.meshes.iter().zip(&s.of)) {
            if let Some((key, sel)) = *of {
                out.at.insert(Arc::as_ptr(m) as usize, sel);
                out.key.insert(key, sel);
            }
        }
        out
    }

    /// Marks the bodies the model left behind since the last call; returns the 3D paint.
    /// Before any level switch: the graphics cache is tied to the revision.
    /// See `Big::rebase`.
    pub(crate) fn rebase(&mut self, head: u64) {
        if self.head.is_some() {
            self.head = Some(head);
        }
    }

    /// Another project: the storeys kept of the old one, handed out to be freed by the caller.
    /// The new model's change head may equal the old one, so nothing may be kept by it.
    pub(crate) fn release(&mut self) -> impl Send + 'static {
        self.bg.forget();
        (self.head, self.basis, self.gfx) = (None, None, None);
        (std::mem::take(&mut self.by), self.own.take())
    }

    pub(super) fn sync(&mut self, ed: &Editor) -> Arc<GfxLayer> {
        let gfx = crate::view_gfx_ui::layer(ed, ddc_model::ViewKey::ThreeD);
        let basis = Basis {
            levels: ed.levels().into_iter().map(|l| (l.0, l.2.to_bits())).collect(),
            rules: ed.detail,
            height: ed.height.to_bits(),
            providers: ed.scene_providers,
            textures: crate::mat_tex::layers(ed).fingerprint(),
            origin: ed.plan_origin.key(),
        };
        let head = ed.model.change_head();
        // a draft inside a transaction may roll back and the journal would not say so
        let quiet = ed.model.sql().is_autocommit();
        let same = quiet && self.basis.as_ref() == Some(&basis) && self.gfx.as_ref().is_some_and(|g| g.same_paint(&gfx));
        let d = match self.head {
            Some(h) if same && h == head => Some(Dirty { levels: HashSet::new(), stray: false }),
            Some(h) if same => dirty(ed, &self.by, self.own.as_ref(), &ed.model.changes_since(h)),
            _ => None,
        };
        let hit = |l: &i64| d.as_ref().is_none_or(|d| d.levels.contains(l));
        self.by.iter_mut().filter(|(l, _)| hit(l)).for_each(|(_, s)| s.stale = true);
        self.own.iter_mut().filter(|o| hit(&o.level)).for_each(|o| o.stale = true);
        self.bg.changed(d.as_ref().is_none_or(|d| d.stray), hit);
        (self.basis, self.gfx) = (Some(basis), Some(gfx.clone()));
        self.head = quiet.then_some(head);
        gfx
    }

    /// Bodies of the active storey a worker built for the model as it is now; kept while other
    /// storeys are still to come.
    pub(super) fn own_bodies(&mut self, ed: &Editor) -> Option<Vec<Arc<SceneMesh>>> {
        self.own.as_ref()?;
        self.sync(ed);
        if self.bg.partial {
            return self.own.as_ref().filter(|o| o.fits(ed)).map(|o| o.meshes.clone());
        }
        self.own.take().filter(|o| o.fits(ed)).map(|o| o.meshes)
    }
}

impl Editor {
    /// Bodies of `others` (level, height above the active level) in that order, element
    /// `OTHER_LEVEL` or `away_wall`; the editor's lists, revision and selection are as before the call.
    pub(super) fn other_level_meshes(&mut self, others: &[(i64, f64)], cache: &mut LevelScenes) -> Vec<Arc<SceneMesh>> {
        let gfx = cache.sync(self);
        // a partial scene shows what there is: a worker brings the rest (`storeys_bg`)
        if !cache.bg.partial {
            cache.by.retain(|_, s| !s.stale);
        }
        if !cache.bg.partial && others.iter().any(|o| !cache.by.contains_key(&o.0)) {
            let (cur, sel, rev, under) = (self.level, self.selection.clone(), self.revision, self.underlay_on);
            self.underlay_on = false;
            for &(id, dz) in others {
                if cache.by.contains_key(&id) {
                    continue;
                }
                self.level = id;
                let _span = ddc_model::perf::span("compose.storey");
                if let Some(s) = self.storey(id, dz as f32, &gfx) {
                    cache.by.insert(id, s);
                    cache.built += 1;
                }
            }
            self.level = cur;
            self.underlay_on = under;
            let _ = self.reload();
            self.selection = sel;
            self.restore_revision(rev);
        }
        let mut out = vec![];
        for (id, dz) in others {
            if let Some(s) = cache.by.get_mut(id) {
                s.place(*dz as f32);
                out.extend(s.meshes.iter().cloned());
            }
        }
        out
    }

    /// The bodies of level `id`, now active; None: it could not be read.
    pub(super) fn storey(&mut self, id: i64, dz: f32, gfx: &GfxLayer) -> Option<Storey> {
        self.reload().ok()?;
        let mut s = Storey {
            dz,
            meshes: vec![],
            z: vec![],
            of: vec![],
            own: vec![],
            walls: self.walls.iter().map(|w| w.id).collect(),
            openings: self.openings.iter().map(|o| o.id).collect(),
            anchors: AnchorSet::default(),
            mids: vec![],
            stale: false,
        };
        if self.walls.is_empty()
            && self.slabs.is_empty()
            && self.curtains.is_empty()
            && self.bodies.is_empty()
            && (self.scene_providers || !crate::roof_edge_tools::level_has_bodies(&self.model, id))
        {
            return Some(s);
        }
        s.anchors = crate::mat_anchor::of_level(self, |id| Some(away_wall(id)).filter(|e| *e != OTHER_LEVEL));
        s.mids = s.anchors.openings.iter().map(|o| o.at[2]).collect();
        s.anchors.openings.iter_mut().for_each(|o| o.at[2] += dz);
        let framed: HashSet<u32> = s.anchors.items.iter().map(|i| i.0).collect();
        for m in self.scene().meshes {
            let sel = self.sel_of_element(m.element);
            let Some(tag) = gfx.level_tag(sel, m.tag) else { continue };
            // a colour set in the view stays: the finish would be drawn over it
            let wall = match sel {
                Some(Sel::Wall(id)) if tag == m.tag => Some(away_wall(id)).filter(|e| framed.contains(e)),
                _ => None,
            };
            let mut m = Arc::try_unwrap(m).unwrap_or_else(|a| (*a).clone());
            m.element = if m.element == SITE { SITE } else { wall.unwrap_or(OTHER_LEVEL) };
            m.tag = tag;
            for p in &mut m.positions {
                s.z.push(p[2]);
                p[2] += dz;
            }
            let of = sel.filter(|s| matches!(s, Sel::Wall(_) | Sel::Slab(_)));
            let host = match sel {
                Some(Sel::Opening(id)) => self.opening(id).map(|o| Sel::Wall(o.wall)),
                Some(Sel::Panel(id, _)) => Some(Sel::Curtain(id)),
                _ => None,
            };
            s.own.push([sel, host]);
            s.of.push(of.map(|sel| (body_key(&m), sel)));
            s.meshes.push(Arc::new(m));
        }
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::{Editor, OpFn};
    use ddc_model::{LayerSpec, Model, OpeningSpec, SlabSpec, WallSpec};
    use ddc_render::SceneMesh;
    use std::sync::Arc;

    const STOREYS: usize = 4;

    /// Storeys of a four-wall room with a door; returns the levels and the walls of each.
    fn house() -> (Editor, Vec<i64>, Vec<Vec<i64>>) {
        let mut ed = Editor::new_in_memory().unwrap();
        let wt = ed.model.add_wall_type("W st", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
        let mut levels = vec![ed.level];
        for k in 1..STOREYS {
            levels.push(ed.model.add_level(&format!("St{k}"), k as f64 * 3.3).unwrap());
        }
        let walls = levels
            .iter()
            .map(|&level| {
                let p = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
                let specs: Vec<WallSpec> = (0..4)
                    .map(|i| WallSpec { a: p[i], b: p[(i + 1) % 4], level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
                    .collect();
                let ids = ed.model.add_walls(&specs).unwrap();
                ed.model.add_opening(ids[0], &door(1.0)).unwrap();
                ids
            })
            .collect();
        ed.reload().unwrap();
        (ed, levels, walls)
    }

    fn door(along: f64) -> OpeningSpec {
        OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }
    }

    fn exact(ms: &[Arc<SceneMesh>]) -> Vec<String> {
        ms.iter().map(|m| format!("{} {} {:?} {:?}", m.element, m.tag, m.positions, m.triangles)).collect()
    }

    /// The bodies with the cache equal the ones built anew, in the same order; returns how many
    /// storeys the cache built for it.
    fn check(ed: &mut Editor, cache: &mut super::LevelScenes, what: &str) -> u64 {
        let before = cache.built;
        let (rev, lists) = (ed.revision, (ed.level, ed.walls.len(), ed.openings.len(), ed.selection.clone()));
        let got = exact(&ed.level_meshes(cache));
        assert_eq!(rev, ed.revision, "{what}");
        assert_eq!(lists, (ed.level, ed.walls.len(), ed.openings.len(), ed.selection.clone()), "{what}");
        let fresh = exact(&ed.level_meshes(&mut Default::default()));
        assert!(got == fresh, "{what}: cached bodies differ");
        cache.built - before
    }

    fn run(ed: &mut Editor, f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) {
        ed.run_op(OpFn(Arc::new(f))).unwrap();
    }

    #[test]
    fn an_edit_builds_only_the_storeys_it_changed() {
        let (mut ed, levels, walls) = house();
        let mut c = super::LevelScenes::default();
        assert_eq!(check(&mut ed, &mut c, "first"), STOREYS as u64 - 1);
        assert_eq!(check(&mut ed, &mut c, "nothing changed"), 0);
        let w = walls[0][1];
        run(&mut ed, move |m| m.set_wall_axis(w, (6.0, 0.0), (6.0, 4.2)));
        assert_eq!(check(&mut ed, &mut c, "a wall of the active storey"), 0);
        ed.undo();
        assert_eq!(check(&mut ed, &mut c, "its undo"), 0);
        let w = walls[2][1];
        run(&mut ed, move |m| m.set_wall_axis(w, (6.0, 0.0), (6.0, 4.2)));
        assert_eq!(check(&mut ed, &mut c, "a wall of another storey"), 1);
        let w = walls[3][2];
        run(&mut ed, move |m| m.add_opening(w, &door(2.0)).map(|_| ()));
        assert_eq!(check(&mut ed, &mut c, "a door of another storey"), 1);
        ed.undo();
        assert_eq!(check(&mut ed, &mut c, "the door taken back"), 1);
        ed.undo();
        assert_eq!(check(&mut ed, &mut c, "the wall taken back"), 1);
        ed.redo();
        assert_eq!(check(&mut ed, &mut c, "the wall again"), 1);
        // the storey left is built once, the others are only shifted
        ed.level = levels[1];
        ed.reload().unwrap();
        assert_eq!(check(&mut ed, &mut c, "another active storey"), 1);
        ed.level = levels[0];
        ed.reload().unwrap();
        assert_eq!(check(&mut ed, &mut c, "back again"), 0);
    }

    /// The renderer draws a reveal in the finish of its side only where it is told the finishes of
    /// the wall by the wall's own number: so on the storeys that are not active too.
    #[test]
    fn a_layered_wall_of_another_storey_is_finished_like_one_of_the_active_storey() {
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = |m: &str, thickness| LayerSpec { material: m.into(), thickness };
        let layers = [layer("render", 0.01), layer("insulation", 0.1), layer("masonry", 0.25), layer("plaster", 0.02)];
        let wt = ed.model.add_wall_type("Outer 380", &layers).unwrap();
        let low = ed.level;
        let up = ed.model.add_level("Up", 3.0).unwrap();
        let far = 500_000.0;
        let ids: Vec<i64> = [low, up]
            .into_iter()
            .map(|level| {
                let s = WallSpec { a: (far, 0.0), b: (far + 10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
                let w = ed.model.add_wall(&s).unwrap();
                ed.model.add_opening(w, &OpeningSpec { along: 2.0, width: 1.8, sill: 0.9, height: 1.4, kind: "window".into() }).unwrap();
                w
            })
            .collect();
        ed.plan_origin = crate::scene_origin::SceneOrigin { x: far, y: 0.0, z: 0.0 };
        ed.reload().unwrap();
        let mut c = super::LevelScenes::default();
        let meshes = ed.level_meshes(&mut c);
        let el = crate::scene_ids::away_wall(ids[1]);
        assert_eq!(meshes.iter().filter(|m| m.element == el).count(), 4, "a body for each layer");
        let own = crate::mat_anchor::of_level(&ed, |id| Some(id as u32));
        let there: Vec<_> = c.anchors().collect();
        assert_eq!((own.finishes.len(), there.len(), there[0].finishes.len()), (1, 1, 1));
        // 0.38 m about the axis has its middle on the axis; the first layer is the render
        let (e, mid, tags) = there[0].finishes[0];
        assert!(e == el && mid.abs() < 1e-6, "{e:x} {mid}");
        assert_eq!(tags, own.finishes[0].2);
        assert_eq!(tags[0], ddc_render::tag_rgb([0xe6, 0xe0, 0xd4], false));
        // the frame starts at the wall in the scene, not 500 km beside it
        assert_eq!((there[0].items[0].1, own.items[0].1), ([0.0; 3], [0.0; 3]));
    }

    /// Three openings 1 m wide and 1.4 m high in a wall 0.38 m thick, on both storeys: a window with its
    /// frame 20 mm behind the outer face, a plain hole and a window without a component. The last stands
    /// also in walls drawn by one face, whose axis is no measure of the middle.
    #[test]
    fn a_reveal_parts_at_the_frame_on_every_storey() {
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = |m: &str, thickness| LayerSpec { material: m.into(), thickness };
        let layers = [layer("render", 0.01), layer("insulation", 0.1), layer("masonry", 0.25), layer("plaster", 0.02)];
        let wt = ed.model.add_wall_type("Outer 380", &layers).unwrap();
        let low = ed.level;
        let up = ed.model.add_level("Up", 3.0).unwrap();
        let mut ids = vec![];
        for level in [low, up] {
            let s = WallSpec { a: (0.0, 0.0), b: (10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            let w = ed.model.add_wall(&s).unwrap();
            let o = [(1.0, "window"), (4.0, "void"), (7.0, "window")].map(|(along, kind)| {
                ed.model.add_opening(w, &OpeningSpec { along, width: 1.0, sill: 0.9, height: 1.4, kind: kind.into() }).unwrap()
            });
            let near = ddc_model::OpeningReveal { from: Some(ddc_model::DepthFrom::Layer(0)), offset: 0.02, ..Default::default() };
            ed.model.set_opening_reveal(o[0], Some(&near)).unwrap();
            ids.push(o);
            for (y, offset0) in [(20.0, 0.0), (40.0, -0.38)] {
                let s = WallSpec { a: (0.0, y), b: (10.0, y), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(offset0) };
                let w = ed.model.add_wall(&s).unwrap();
                ed.model.add_opening(w, &OpeningSpec { along: 3.0, width: 1.0, sill: 0.9, height: 1.4, kind: "window".into() }).unwrap();
            }
        }
        for returns in [false, true] {
            if returns {
                let mut s = ed.model.wall_structure(wt, 3.0).unwrap();
                (s.wraps, s.core) = (vec![true, false, false, true], (2, 3));
                s.at_inserts = ddc_geom::wall_edit::Wrap::Both;
                ed.model.set_wall_structure(wt, &s).unwrap();
            }
            ed.reload().unwrap();
            let mut c = super::LevelScenes::default();
            ed.level_meshes(&mut c);
            let own = crate::mat_anchor::of_level(&ed, |id| Some(id as u32)).openings;
            let there = c.anchors().next().unwrap().openings.clone();
            // -0.19 + 0.02 + half of the frame; the hole follows the wall
            let frame = ed.model.opening_frame_place(ids[0][0]).unwrap().unwrap().frame;
            assert!(frame > 0.0);
            for (set, z) in [(&own, 1.6), (&there, 4.6)] {
                assert_eq!(set.len(), if returns { 5 } else { 1 }, "without a component only the layers that return are told");
                let near = set.iter().find(|p| (p.at[0] - 1.5).abs() < 1e-6).unwrap();
                assert!((f64::from(near.line) - (frame / 2.0 - 0.17)).abs() < 1e-6, "{near:?}");
                assert!(near.at[1].abs() < 1e-6 && (near.at[2] - z).abs() < 1e-5 && near.half == [0.5, 0.7], "{near:?}");
                assert_eq!(near.built, [returns; 2], "the layers that return are drawn as they are");
                for (x, y, middle) in [(4.5, 0.0, 0.0), (7.5, 0.0, 0.0), (3.5, 20.0, 0.19), (3.5, 40.0, -0.19)] {
                    let p = set.iter().find(|p| (p.at[0] - x).abs() < 1e-6 && (p.at[1] - y).abs() < 1e-4);
                    let told = p.map(|p| ((p.line - middle).abs() < 1e-5, p.built));
                    assert_eq!(told, returns.then_some((true, [true; 2])), "{x} {y}: {p:?}");
                }
            }
        }
    }

    #[test]
    fn what_can_reach_every_storey_builds_them_all() {
        let (mut ed, levels, walls) = house();
        let mut c = super::LevelScenes::default();
        let all = STOREYS as u64 - 1;
        check(&mut ed, &mut c, "first");
        let st = ed.model.add_slab_type("S st", &[LayerSpec { material: "concrete".into(), thickness: 0.25 }]).unwrap();
        let lv = levels[2];
        run(&mut ed, move |m| {
            let outer = vec![(-1.0, -1.0), (7.0, -1.0), (7.0, 5.0), (-1.0, 5.0)];
            m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: 0.0, outer, holes: vec![] }).map(|_| ())
        });
        assert_eq!(check(&mut ed, &mut c, "a slab cuts the walls below it"), all);
        run(&mut ed, move |m| m.update_level(lv, "St2", 6.9));
        assert_eq!(check(&mut ed, &mut c, "a level moved"), all);
        ed.undo();
        assert_eq!(check(&mut ed, &mut c, "the level back"), all);
        // deleted walls are no longer in the model: their storey is known from the cache
        let w = walls[1][3];
        run(&mut ed, move |m| m.delete_wall(w));
        check(&mut ed, &mut c, "a wall of another storey deleted");
        ed.undo();
        check(&mut ed, &mut c, "and back");
        let (mut other, ..) = house();
        std::mem::swap(&mut ed.model, &mut other.model);
        ed.level = levels[0];
        ed.reload().unwrap();
        assert_eq!(check(&mut ed, &mut c, "another model"), all);
    }

    /// A draft inside a transaction may roll back without a journal record: nothing of it is kept.
    #[test]
    fn a_rolled_back_transaction_leaves_nothing_in_the_cache() {
        let (mut ed, _, walls) = house();
        let mut c = super::LevelScenes::default();
        check(&mut ed, &mut c, "first");
        ed.model.sql().execute_batch("BEGIN").unwrap();
        ed.model.sql().execute("UPDATE wall SET height=2.2 WHERE id=?1", [walls[2][1]]).unwrap();
        check(&mut ed, &mut c, "inside");
        ed.model.sql().execute_batch("ROLLBACK").unwrap();
        check(&mut ed, &mut c, "after");
    }
}
