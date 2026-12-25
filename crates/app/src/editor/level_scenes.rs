// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D bodies of the storeys that are not active, kept between scene builds. Building one needs a
//! reload of the storey and all its walls, so an edit rebuilds only the storeys whose walls or
//! openings it changed; a change of any table not known to be harmless rebuilds them all. The
//! scene is the same as the one built without the cache (`scoped_fuzz` compares them). On a large
//! model `storeys_bg` builds the missing bodies on a worker and hands them in here.

use super::levels::{OTHER_LEVEL, SITE};
use super::Editor;
use crate::view_gfx_ui::GfxLayer;
use ddc_model::Changes;
use ddc_render::SceneMesh;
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
    walls: HashSet<i64>,
    openings: HashSet<i64>,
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
        let mut z = self.z.iter();
        for m in &mut self.meshes {
            let mut own = (**m).clone();
            for (p, z) in own.positions.iter_mut().zip(&mut z) {
                p[2] = z + dz;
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

impl LevelScenes {
    /// Marks the bodies the model left behind since the last call; returns the 3D paint.
    /// Before any level switch: the graphics cache is tied to the revision.
    /// See `Big::rebase`.
    pub(crate) fn rebase(&mut self, head: u64) {
        if self.head.is_some() {
            self.head = Some(head);
        }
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
    /// `OTHER_LEVEL`; the editor's lists, revision and selection are as before the call.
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
            walls: self.walls.iter().map(|w| w.id).collect(),
            openings: self.openings.iter().map(|o| o.id).collect(),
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
        for m in self.scene().meshes {
            let Some(tag) = gfx.level_tag(self.sel_of_element(m.element), m.tag) else { continue };
            let mut m = Arc::try_unwrap(m).unwrap_or_else(|a| (*a).clone());
            m.element = if m.element == SITE { SITE } else { OTHER_LEVEL };
            m.tag = tag;
            for p in &mut m.positions {
                s.z.push(p[2]);
                p[2] += dz;
            }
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
