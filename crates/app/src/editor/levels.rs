// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Levels: the active level, create/edit/delete (undo/redo), the lower-level underlay,
//! current-level rooms for plan picking, and the 3D scene of all levels.

use crate::fault::Said as _;
use super::{footprints, Cmd, Editor};
use crate::schedule::{Cat, Scope};
use crate::status::Severity;
use crate::units::{fmt_num_lang, format_length, Units};
use ddc_geom::{v2, V2};
use ddc_model::{Annot, Clip, Error, Model, PasteReport, Tag};
use crate::modify_tools::dims::Spot;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ddc_render::Scene;

/// Scene element for bodies of inactive levels: not pickable.
pub const OTHER_LEVEL: u32 = crate::scene_ids::OTHER_LEVEL;
/// Element of site-context bodies in 3D (terrain, pads, masses): drawn, left out of zoom-to-fit.
pub const SITE: u32 = crate::scene_ids::SITE;

/// Scale the view is drawn at (its bits; None: that of the plan), feet, decimal comma.
pub(crate) type SpotKey = (Option<u64>, bool, bool);

/// Annotations read from the model under one cache key, by level.
#[derive(Default)]
pub(crate) struct AnnMemo {
    key: (u64, u64),
    tags: HashMap<i64, Arc<Vec<Tag>>>,
    dims: HashMap<i64, Arc<Vec<Annot>>>,
    /// The same at another scale than the plan's (its bits), where that moves a chain.
    scaled: HashMap<(i64, u64), Arc<Vec<Annot>>>,
    /// Places of the dimension figures by level and what they depend on besides the model.
    spots: HashMap<(i64, SpotKey), Arc<Vec<Spot>>>,
    /// Whether the plan holds notes or detail lines.
    notes: HashMap<i64, bool>,
    /// Reads of the model so far.
    #[cfg(test)]
    pub(crate) reads: usize,
}

impl AnnMemo {
    fn at(&mut self, key: (u64, u64)) -> &mut Self {
        if self.key != key {
            self.key = key;
            self.tags.clear();
            self.dims.clear();
            self.scaled.clear();
            self.spots.clear();
            self.notes.clear();
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoomItem {
    pub id: i64,
    pub name: String,
    pub number: String,
    /// [outer, holes...].
    pub rings: Vec<Vec<V2>>,
}

pub(super) fn load_rooms(m: &Model, level: i64) -> Vec<RoomItem> {
    // one statement for the whole level; a room without quantities or with unreadable rings is skipped
    let rows: Vec<(i64, String, String, String)> = m
        .sql()
        .prepare(
            "SELECT r.id, r.name, r.number, q.rings FROM room r JOIN room_qty q ON q.room=r.id \
             WHERE r.level=?1 ORDER BY r.id",
        )
        .and_then(|mut st| {
            st.query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
        })
        .unwrap_or_default();
    rows.into_iter()
        .filter_map(|(id, name, number, rings)| {
            let rings: Vec<Vec<(f64, f64)>> = serde_json::from_str(&rings).ok()?;
            let rings = rings
                .iter()
                .map(|r| r.iter().map(|&(x, y)| v2(x, y)).collect())
                .collect();
            Some(RoomItem {
                id,
                name,
                number,
                rings,
            })
        })
        .collect()
}

fn inside(p: V2, ring: &[V2]) -> bool {
    let mut c = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            c = !c;
        }
    }
    c
}

/// Level mark in project units and the language's number style, no unit suffix in metres:
/// en `+3.000`, ru `+3,000`, imperial `+9'-10 1/8"`; zero is `±`, negatives use U+2212.
pub fn elevation_mark(z: f64, units: Units, ru: bool) -> String {
    let body = match units {
        Units::Metric => fmt_num_lang(z.abs(), 3, crate::units::lang_of(ru)),
        Units::Imperial => format_length(z.abs(), units),
    };
    if z.abs() < 5e-4 {
        format!("\u{b1}{body}")
    } else if z > 0.0 {
        format!("+{body}")
    } else {
        format!("\u{2212}{body}")
    }
}

/// What `Editor::placed_scope` found under `key`.
#[derive(Default)]
pub(crate) struct PlacedMemo {
    key: Option<(u64, u64)>,
    open: Option<i64>,
    by_cat: HashMap<Cat, Scope>,
    #[cfg(test)]
    pub(crate) lookups: usize,
}

/// How far below zero the level under a new one has to stand to count as a basement, m.
const BASEMENT: f64 = 1.5;

/// The number a level name counts with: the text before it, its digits, the text after it. A number
/// at the end ("Level 2", "L02") or in front ("1. OG", "2 floor"); not the digits of an elevation
/// ("Roof +9.00") nor an English ordinal ("1st floor").
fn numbered(name: &str) -> Option<(&str, &str, &str)> {
    let decimal = |s: &str| {
        let mut c = s.chars().rev();
        matches!(c.next(), Some('.' | ',')) && c.next().is_some_and(|d| d.is_ascii_digit())
    };
    let tail = name.len() - name.bytes().rev().take_while(u8::is_ascii_digit).count();
    if tail < name.len() {
        let stem = &name[..tail];
        // "UG -1" and "+3" are heights in words, "Block-1" is a count
        let sign = stem.strip_suffix('-').is_some_and(|s| !s.ends_with(char::is_alphanumeric));
        return (!decimal(stem) && !sign && !stem.ends_with(['+', '\u{b1}'])).then_some((stem, &name[tail..], ""));
    }
    let head = name.bytes().take_while(u8::is_ascii_digit).count();
    let (n, rest) = name.split_at(head);
    let mut c = rest.chars();
    let own = match c.next() {
        Some('.' | ',') => !c.next().is_some_and(|d| d.is_ascii_digit()),
        Some(d) => !d.is_ascii_alphabetic(),
        None => false,
    };
    (head > 0 && own).then_some(("", n, rest))
}

/// The levels a storey height of level `id` moves, lowest first: all that stand above it now,
/// also when its new elevation passes some of them.
pub fn moved_by_storey(ls: &[(i64, String, f64)], id: i64) -> Vec<(i64, String, f64)> {
    let Some(at) = ls.iter().find(|l| l.0 == id).map(|l| l.2) else { return vec![] };
    let mut above: Vec<_> = ls.iter().filter(|l| l.0 != id && l.2 > at + 0.001).cloned().collect();
    above.sort_by(|a, b| a.2.total_cmp(&b.2));
    above
}

/// Name of a new level at elevation `z` among `ls`: continues the numbering of the nearest level
/// below; below all levels it is a "Basement N" name, and the first level above a basement does
/// not go on with the basement's numbers. Taken names are skipped.
pub fn next_name(ls: &[(i64, String, f64)], z: f64) -> String {
    let free = |name: &dyn Fn(u64) -> String, from: u64| -> String {
        let mut n = from;
        while ls.iter().any(|l| l.1 == name(n)) {
            n += 1;
        }
        name(n)
    };
    let below = ls.iter().filter(|l| l.2 < z).max_by(|a, b| a.2.total_cmp(&b.2));
    let Some(below) = below else {
        let name = |n: u64| crate::tr("level.auto_below", &[("n", n.to_string().as_str())]);
        return free(&name, 1);
    };
    let ground = z > -0.001;
    let continued = numbered(&below.1).filter(|_| !(ground && below.2 < -BASEMENT));
    if let Some((stem, digits, rest)) = continued {
        // a count this long is a code, and counting on from it overflows
        if let Some(k) = digits.parse::<u64>().ok().filter(|k| *k < u64::MAX / 2) {
            let width = digits.len();
            let name = |n: u64| format!("{stem}{n:0width$}{rest}");
            return free(&name, k + 1);
        }
    }
    let name = |n: u64| crate::tr("level.auto_name", &[("n", n.to_string().as_str())]);
    let storeys = ls.iter().filter(|l| l.2 < z && !(ground && l.2 < -BASEMENT)).count();
    free(&name, storeys as u64 + 1)
}

impl Editor {
    /// Key of every per-frame read cache: (revision, total_changes). Inside an open transaction
    /// each call is a new key, so nothing is cached: ROLLBACK keeps total_changes.
    pub fn cache_key(&self) -> (u64, u64) {
        static IN_TX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let db = self.model.sql();
        if db.is_autocommit() {
            (self.revision, db.total_changes())
        } else {
            (u64::MAX, IN_TX.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        }
    }

    /// Nothing but the active level changed between the cache keys `from` and `to`.
    pub(crate) fn level_only(&self, from: (u64, u64), to: (u64, u64)) -> bool {
        let (first, last) = self.level_step;
        to == last && from.1 == last.1 && (first.0..=last.0).contains(&from.0)
    }

    /// Snapshot key of a result kept over time (an XLSX preview): the revision is not one, a
    /// write whose reload failed or a level walk leaves it equal over different content.
    pub(crate) fn content_snap(&self) -> Option<ddc_model::ContentMark> {
        crate::project::content_mark(&self.model)
    }

    /// A revision no earlier connection was read under: total_changes restarts with each
    /// connection, so a reused revision could hit rows of the old model.
    pub(crate) fn fresh_revision(&mut self) {
        self.revision = self.revision.max(self.rev_top) + 1;
        self.rev_top = self.revision;
        *self.levels_memo.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
        *self.placed_memo.get_mut().unwrap_or_else(|e| e.into_inner()) = Default::default();
        self.ann_memo.get_mut().unwrap_or_else(|e| e.into_inner()).at((0, 0));
        *self.markers_memo.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Puts back a revision saved before a walk over the levels; the walk's numbers stay used.
    pub(crate) fn restore_revision(&mut self, rev: u64) {
        self.rev_top = self.rev_top.max(self.revision);
        self.revision = rev;
    }

    /// The levels a schedule of `cat` lists when its key names none, found once per cache key: the
    /// sheet tree asks every frame, and the level a project opens on scans every empty level.
    /// `find` gets that level.
    pub(crate) fn placed_scope(&self, cat: Cat, find: impl FnOnce(i64) -> Scope) -> Scope {
        let key = self.cache_key();
        let lock = || self.placed_memo.lock().unwrap_or_else(|e| e.into_inner());
        let known = {
            let mut memo = lock();
            if memo.key != Some(key) {
                memo.key = Some(key);
                memo.open = crate::bigfile::open_level(&self.model);
                memo.by_cat.clear();
                #[cfg(test)]
                {
                    memo.lookups += 1;
                }
            }
            (memo.open, memo.by_cat.get(&cat).cloned())
        };
        if let Some(s) = known.1 {
            return s;
        }
        let s = find(known.0.unwrap_or(self.level));
        lock().by_cat.insert(cat, s.clone());
        s
    }

    /// Level list, read once per cache key: the status bar and panels call it every frame.
    pub fn levels(&self) -> Vec<(i64, String, f64)> {
        let key = self.cache_key();
        let mut memo = self.levels_memo.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, v)) = memo.as_ref() {
            if *k == key {
                return v.clone();
            }
        }
        let v = self.model.level_list().unwrap_or_default();
        *memo = Some((key, v.clone()));
        v
    }

    /// Tags of `level`, read once per cache key: the selection asks for them every frame.
    pub fn tags_on(&self, level: i64) -> Result<Arc<Vec<Tag>>, Error> {
        let key = self.cache_key();
        let mut memo = self.ann_memo.lock().unwrap_or_else(|e| e.into_inner());
        let memo = memo.at(key);
        if let Some(v) = memo.tags.get(&level) {
            return Ok(v.clone());
        }
        #[cfg(test)]
        {
            memo.reads += 1;
        }
        let v = Arc::new(self.model.tags(level)?);
        memo.tags.insert(level, v.clone());
        Ok(v)
    }

    /// Dimensions of `level` as its plan shows them: the rows of a chain stand off the wall by
    /// their paper distance at the scale of the plan. Read once per cache key.
    pub fn dims_on(&self, level: i64) -> Result<Arc<Vec<Annot>>, Error> {
        let key = self.cache_key();
        let mut memo = self.ann_memo.lock().unwrap_or_else(|e| e.into_inner());
        let memo = memo.at(key);
        if let Some(v) = memo.dims.get(&level) {
            return Ok(v.clone());
        }
        #[cfg(test)]
        {
            memo.reads += 1;
        }
        let mut v = self.model.dims(level)?;
        crate::modify_tools::dims::set_out(self, level, &mut v, None);
        let v = Arc::new(v);
        memo.dims.insert(level, v.clone());
        Ok(v)
    }

    /// [`Self::dims_on`] in a view at 1:`scale`; None: the scale of the plan.
    pub fn dims_at(&self, level: i64, scale: Option<f64>) -> Result<Arc<Vec<Annot>>, Error> {
        let on = self.dims_on(level)?;
        let Some(n) = scale.filter(|_| on.iter().any(|d| d.spec.tier >= 0)) else {
            return Ok(on);
        };
        let (key, of) = (self.cache_key(), (level, n.to_bits()));
        if let Some(v) = self.ann_memo.lock().unwrap_or_else(|e| e.into_inner()).at(key).scaled.get(&of) {
            return Ok(v.clone());
        }
        let mut v = on.as_ref().clone();
        crate::modify_tools::dims::set_out(self, level, &mut v, Some(n));
        let v = Arc::new(v);
        self.ann_memo.lock().unwrap_or_else(|e| e.into_inner()).at(key).scaled.insert(of, v.clone());
        Ok(v)
    }

    /// Places of the figures of `dims_at(level, scale)`, in its order; `lay` runs once per cache key.
    pub(crate) fn dim_spots(&self, level: i64, of: SpotKey, lay: impl FnOnce(&[Annot]) -> Vec<Spot>) -> Arc<Vec<Spot>> {
        let key = self.cache_key();
        let have = {
            let mut memo = self.ann_memo.lock().unwrap_or_else(|e| e.into_inner());
            memo.at(key).spots.get(&(level, of)).cloned()
        };
        if let Some(v) = have {
            return v;
        }
        let v = Arc::new(self.dims_at(level, of.0.map(f64::from_bits)).map_or_else(|_| vec![], |d| lay(&d)));
        let mut memo = self.ann_memo.lock().unwrap_or_else(|e| e.into_inner());
        memo.at(key).spots.insert((level, of), v.clone());
        v
    }

    /// The plan of `level` holds notes or detail lines; read once per cache key.
    pub fn notes_on(&self, level: i64) -> bool {
        let key = self.cache_key();
        let mut memo = self.ann_memo.lock().unwrap_or_else(|e| e.into_inner());
        let read = || self.model.annos(ddc_model::AnnoView::Plan(level)).is_ok_and(|v| !v.is_empty());
        *memo.at(key).notes.entry(level).or_insert_with(read)
    }

    pub fn level_name(&self) -> String {
        self.levels()
            .into_iter()
            .find(|l| l.0 == self.level)
            .map_or_else(String::new, |l| l.1)
    }

    /// The active level exists in the model (after undoing a creation, the first by elevation).
    pub(super) fn ensure_level(&mut self) -> Result<(), Error> {
        let ls = self.model.level_list()?;
        if !ls.iter().any(|l| l.0 == self.level) {
            match ls.first() {
                Some(l) => self.level = l.0,
                None => self.level = self.model.add_level(&crate::tr("project_seed.seed_level", &[]), 0.0)?,
            }
        }
        Ok(())
    }

    /// Make a level active: new elements are placed on it, the plan shows it.
    pub fn set_level(&mut self, id: i64) {
        crate::dependent_ui::close();
        if id == self.level || !self.levels().iter().any(|l| l.0 == id) {
            return;
        }
        self.keep_drawn();
        // a model tool keeps its points and takes the new level itself
        if self.model_tool().is_some() {
            self.wall_draft_mut().clear_typed();
        } else {
            self.reset_draft();
        }
        // an area belongs to the plan it is drawn on, which may show no scheme on the new level
        if self.model_tool().is_some_and(|a| a.opts.scheme.is_some()) {
            crate::interact::sessions::model_tool::stop(self);
        }
        self.scheme_area = None;
        // an edit begun on this level is not finished unseen from another one
        let begun = |t: &crate::modify_tools::ModTool| !t.targets.is_empty() || !t.pts.is_empty() || !t.walls.is_empty();
        let ends = crate::interact::sessions::modify::tool(self).is_some_and(begun);
        if ends {
            crate::interact::sessions::modify::stop(self);
        }
        crate::interact::sessions::grip::stop(self);
        crate::interact::sessions::grip::drop_flags(self);
        crate::roof_edge_tools::reset();
        self.selection.clear();
        let was = self.cache_key();
        self.level = id;
        let loaded = self.reload();
        let now = self.cache_key();
        if loaded.is_ok() && was.1 == now.1 {
            let from = if self.level_step.1 == was { self.level_step.0 } else { was };
            self.level_step = (from, now);
        }
        if let Err(e) = loaded {
            self.say(Severity::Error, crate::tr("level.err_open", &[("e", &e.in_words())]));
        } else if ends {
            self.say(Severity::Info, crate::tr("modify_ops.level_ended", &[]));
        }
    }

    /// Neighboring level by elevation: +1 above, -1 below.
    pub fn step_level(&mut self, dir: i32) {
        let ls = self.levels();
        let Some(i) = ls.iter().position(|l| l.0 == self.level) else {
            return;
        };
        let j = i as i64 + dir as i64;
        if (0..ls.len() as i64).contains(&j) {
            self.set_level(ls[j as usize].0);
        } else {
            let key = if dir > 0 { "cmd_buttons.level.above_none" } else { "cmd_buttons.level.below_none" };
            self.say(crate::status::Severity::Info, crate::tr(key, &[]));
        }
    }

    /// Name and elevation of the next level: the top one + 3 m, or 10 ft in feet and inches.
    pub fn next_level_defaults(&self) -> (String, f64) {
        let top = self
            .levels()
            .iter()
            .map(|l| l.2)
            .fold(f64::NEG_INFINITY, f64::max);
        let storey = match self.tool.units {
            crate::units::Units::Metric => 3.0,
            crate::units::Units::Imperial => 3.048,
        };
        let z = if top.is_finite() { top + storey } else { 0.0 };
        (self.next_level_name(z), (z * 1000.0).round() / 1000.0)
    }

    /// Name of a new level at elevation `z`, see [`next_name`].
    pub fn next_level_name(&self, z: f64) -> String {
        next_name(&self.levels(), z)
    }

    /// A new level (becomes active); one undo.
    pub fn add_level(&mut self, name: &str, elevation: f64) -> Option<i64> {
        match self.try_add_level(name, elevation) {
            Ok(id) => Some(id),
            Err(e) => {
                self.say(Severity::Error, e);
                None
            }
        }
    }

    /// A storey put on top of level `below`, in one undo step: the levels above move up with
    /// what stands on them. With nothing above, a level one storey higher.
    pub fn insert_storey_above(&mut self, below: i64) {
        use std::sync::atomic::{AtomicI64, Ordering};
        let levels = self.levels();
        let Some(base) = levels.iter().find(|l| l.0 == below).map(|l| l.2) else { return };
        let above = moved_by_storey(&levels, below);
        let Some(next) = above.first().map(|l| l.2) else {
            let under = levels.iter().map(|l| l.2).filter(|z| *z < base - 0.001).reduce(f64::max);
            let z = base + under.map_or(3.0, |u| base - u);
            if let Err(e) = self.try_add_level(&next_name(&levels, z), z) {
                self.say(Severity::Refusal, e);
            }
            return;
        };
        let name = next_name(&levels, next);
        let before = self.model.level_elevations().unwrap_or_default();
        let made = Arc::new(AtomicI64::new(0));
        let (out, n) = (made.clone(), name.clone());
        let op = super::OpFn(Arc::new(move |m: &mut Model| -> Result<(), Error> {
            out.store(m.insert_storey(below, &n)?, Ordering::SeqCst);
            Ok(())
        }));
        if let Err(e) = self.run_op(op) {
            self.say(Severity::Refusal, crate::tr("level.err_create", &[("e", &e.in_words())]));
            return;
        }
        self.set_level(made.load(Ordering::SeqCst));
        let by = format_length(next - base, self.tool.units);
        let told = crate::tr("level.inserted", &[("name", &name), ("n", &above.len().to_string()), ("h", &by)]);
        self.status = Some(told);
        self.say_left_behind(&before);
    }

    /// As `add_level`, but a refusal comes back as text and leaves `status` alone.
    pub fn try_add_level(&mut self, name: &str, elevation: f64) -> Result<i64, String> {
        let name = name.trim();
        if name.is_empty() || !elevation.is_finite() {
            return Err(crate::tr("level.need_name", &[]));
        }
        self.level_name_free(None, name)?;
        match self.model.add_level(name, elevation) {
            Ok(id) => {
                self.push(Cmd::LevelAdd(name.into(), elevation, id));
                self.level = id;
                self.selection.clear();
                self.reset_draft();
                let stale = self.reload().err().map(|e| e.to_string());
                self.status = Some(crate::editor::stale_join(
                    crate::tr("level.created", &[("name", name)]),
                    stale.as_deref(),
                ));
                Ok(id)
            }
            Err(e) => Err(crate::tr("level.err_create", &[("e", &e.in_words())])),
        }
    }

    /// As `try_add_level`, and the plan of the new level goes on a sheet of its own: one undo step
    /// takes back both.
    pub fn try_add_level_with_sheet(&mut self, name: &str, elevation: f64, ru: bool) -> Result<i64, String> {
        let name = name.trim().to_string();
        if name.is_empty() || !elevation.is_finite() {
            return Err(crate::tr("level.need_name", &[]));
        }
        self.level_name_free(None, &name)?;
        let sheet = crate::sheet_view::new_level_sheet(self, ru, elevation);
        let made = Arc::new(std::sync::atomic::AtomicI64::new(0));
        let (out, n) = (made.clone(), name.clone());
        let add = move |m: &mut Model| -> Result<(), Error> {
            let id = m.add_level(&n, elevation)?;
            sheet.for_level(id).add_in(m)?;
            out.store(id, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        };
        self.run_op(super::OpFn(Arc::new(add)))
            .map_err(|e| crate::tr("level.err_create", &[("e", &e.in_words())]))?;
        let id = made.load(std::sync::atomic::Ordering::SeqCst);
        self.set_level(id);
        self.status = Some(crate::tr("level.created", &[("name", &name)]));
        Ok(id)
    }

    /// Two levels of one name cannot be told apart in lists and tags. A level that keeps its name
    /// passes: an imported model may hold equal ones.
    fn level_name_free(&self, id: Option<i64>, name: &str) -> Result<(), String> {
        let ls = self.levels();
        let kept = ls.iter().any(|l| Some(l.0) == id && l.1 == name);
        if !kept && ls.iter().any(|l| Some(l.0) != id && l.1 == name) {
            return Err(crate::tr("fam_part.name_taken", &[]));
        }
        Ok(())
    }

    /// A new level with a copy of what stands on level `from`: one undo step. A long copy runs
    /// behind the task card from the next frame, where it can be cancelled; `now`: the caller
    /// needs it written at once (a save).
    pub fn try_add_level_copy(&mut self, from: i64, name: &str, elevation: f64, now: bool) -> Result<(), String> {
        use std::sync::atomic::{AtomicI64, Ordering};
        let name = name.trim().to_string();
        if name.is_empty() || !elevation.is_finite() {
            return Err(crate::tr("level.need_name", &[]));
        }
        self.level_name_free(None, &name)?;
        let clip = self.model.clip_level(from);
        let clip = clip.map_err(|e| crate::tr("level.err_create", &[("e", &e.in_words())]))?;
        let Some(clip) = clip else {
            return self.try_add_level(&name, elevation).map(drop);
        };
        let long = !now && crate::ai::apply_job::long(self, clip.roots.len());
        let clip = Arc::new(clip);
        let made = Arc::new(AtomicI64::new(0));
        let report = Arc::new(Mutex::new(PasteReport::default()));
        let (from, out, slot, n) = (clip.clone(), made.clone(), report.clone(), name.clone());
        let op = super::OpFn(Arc::new(move |m: &mut Model| -> Result<(), Error> {
            let id = m.add_level(&n, elevation)?;
            if !clip.roots.is_empty() {
                let r = m.clip_paste_levels(&clip, &[id])?;
                if let Ok(mut g) = slot.lock() {
                    *g = r;
                }
            }
            out.store(id, Ordering::SeqCst);
            Ok(())
        }));
        let done = move |ed: &mut Editor, r: Result<(), Error>| -> Result<(), String> {
            r.map_err(|e| match e {
                Error::Cancelled => crate::tr("job.cancelled", &[]),
                e => crate::tr("level.err_create", &[("e", &e.in_words())]),
            })?;
            ed.set_level(made.load(Ordering::SeqCst));
            let report = report.lock().map(|g| g.clone()).unwrap_or_default();
            let mut msg = crate::tr("level.created", &[("name", &name)]);
            if let Some(more) = left_out(&from, &report) {
                msg = format!("{msg}. {more}");
            }
            ed.status = Some(msg);
            Ok(())
        };
        if long {
            let then = Box::new(move |ed: &mut Editor, r| {
                if let Err(why) = done(ed, r) {
                    ed.say(Severity::Refusal, why);
                }
            });
            crate::ai::apply_job::request_op(self, "clip.paste_action", op, then);
            return Ok(());
        }
        let r = self.run_op(op);
        done(self, r)
    }

    /// Rename and/or a new elevation; one undo.
    pub fn edit_level(&mut self, id: i64, name: &str, elevation: f64) {
        if let Err(e) = self.try_edit_level(id, name, elevation) {
            self.say(Severity::Error, e);
        }
    }

    /// As `edit_level`, but a refusal comes back as text and leaves `status` alone.
    pub fn try_edit_level(&mut self, id: i64, name: &str, elevation: f64) -> Result<(), String> {
        self.edit_level_with(id, name, elevation, Self::reload)
    }

    /// As `try_edit_level`, and the next level above comes to stand `height` over the new
    /// elevation: every level that stood above moves by the same amount, all in one undo step.
    pub fn try_edit_storey(&mut self, id: i64, name: &str, elevation: f64, height: f64) -> Result<(), String> {
        let name = name.trim().to_string();
        if name.is_empty() || !elevation.is_finite() || !height.is_finite() {
            return Err(crate::tr("level.need_name", &[]));
        }
        let mut above = moved_by_storey(&self.levels(), id);
        let Some(next) = above.first().map(|l| l.2) else {
            return self.try_edit_level(id, &name, elevation);
        };
        let rise = elevation + height - next;
        // the unmoved text of the field, rounded for display, is no move
        if rise.abs() < 1e-4 {
            return self.try_edit_level(id, &name, elevation);
        }
        self.level_name_free(Some(id), &name)?;
        for l in &mut above {
            l.2 = ((l.2 + rise) / ddc_model::LEVEL_STEP).round() * ddc_model::LEVEL_STEP;
        }
        above.insert(0, (id, name.clone(), elevation));
        let moves = move |m: &mut Model| m.update_levels(&above);
        let before = self.model.level_elevations().map_err(|e| e.to_string())?;
        self.status = None;
        self.run_op(super::OpFn(std::sync::Arc::new(moves)))
            .map_err(|e| crate::tr("level.err_edit", &[("e", &e.in_words())]))?;
        if self.status.is_none() {
            self.status = Some(crate::tr("level.edited", &[("name", &name)]));
        }
        self.say_left_behind(&before);
        Ok(())
    }

    /// The model is already changed: the command is recorded in undo even if the reload fails.
    fn edit_level_with(
        &mut self,
        id: i64,
        name: &str,
        elevation: f64,
        reload: impl FnOnce(&mut Self) -> Result<(), ddc_model::Error>,
    ) -> Result<(), String> {
        let name = name.trim();
        self.level_name_free(Some(id), name)?;
        let before = self.model.level_elevations().map_err(|e| e.to_string())?;
        if let Err(e) = self.model.update_level(id, name, elevation) {
            return Err(crate::tr("level.err_edit", &[("e", &e.in_words())]));
        }
        self.push(Cmd::LevelEdit(id, name.into(), elevation));
        self.status = Some(match reload(self) {
            Ok(()) => crate::tr("level.edited", &[("name", name)]),
            Err(e) => crate::tr("level.edited_stale", &[("name", name), ("e", &e.in_words())]),
        });
        self.say_left_behind(&before);
        Ok(())
    }

    /// Adds to the status line what a new storey height did not carry along.
    pub(crate) fn say_left_behind(&mut self, before: &ddc_model::Elevations) {
        let Some(said) = self.left_behind(before) else { return };
        self.status = Some(match self.status.take() {
            Some(s) => format!("{s}. {said}"),
            None => said,
        });
    }

    /// The words for what did not follow the storeys changed since `before`.
    pub(crate) fn left_behind(&self, before: &ddc_model::Elevations) -> Option<String> {
        let left = self.model.storey_leftovers(before).unwrap_or_default();
        if left.is_empty() {
            return None;
        }
        let mut list: Vec<String> = left
            .iter()
            .take(8)
            .map(|(table, id, ..)| {
                let category = match *table {
                    "curtain_wall" => "curtain",
                    other => other,
                };
                format!("{} {id}", crate::tr(&crate::selection::category_label_key(category), &[]))
            })
            .collect();
        if left.len() > list.len() {
            list.push("\u{2026}".into());
        }
        Some(crate::tr("level.left_behind", &[("list", &list.join(", "))]))
    }

    /// Delete an empty level; the last one and an occupied one are not deleted.
    pub fn delete_level(&mut self, id: i64) -> bool {
        let ls = self.levels();
        if ls.len() <= 1 {
            self.say(Severity::Refusal, crate::tr("level.last", &[]));
            return false;
        }
        let lost = self.model.level_attach_walls(id).unwrap_or(0);
        match self.model.delete_level(id) {
            Ok(()) => {
                self.push(Cmd::LevelDelete(id));
                if self.level == id {
                    let k = ls.iter().position(|l| l.0 == id).unwrap_or(0);
                    let other = ls.iter().filter(|l| l.0 != id).nth(k.saturating_sub(1));
                    self.level = other.map_or(self.level, |l| l.0);
                    self.selection.clear();
                }
                let stale = self.reload().err();
                let sev = if stale.is_some() { Severity::Warning } else { Severity::Info };
                let done = if lost > 0 {
                    crate::tr("lv.level.deleted_attach", &[("n", &lost.to_string())])
                } else {
                    crate::tr("level.deleted", &[])
                };
                self.say(
                    sev,
                    crate::editor::stale_join(
                        done,
                        stale.as_ref().map(|e| e.to_string()).as_deref(),
                    ),
                );
                true
            }
            Err(ddc_model::Error::Referenced { by, .. }) => {
                // a ramp can hang from this level without lying on it: name it
                let ramps: Vec<String> = by
                    .iter()
                    .filter(|b| b.0 == "ramp")
                    .map(|b| crate::tr("core_tools.browser.ramp", &[("id", b.1.to_string().as_str())]))
                    .collect();
                // the confirm window carries the summary itself: a toast saying the same
                // while it is open reads as a second, premature answer
                crate::level_ask::open(self, id, by);
                if !ramps.is_empty() {
                    let names = ramps.join(", ");
                    self.say(Severity::Refusal, crate::tr("level.blocked", &[("names", names.as_str())]));
                }
                false
            }
            Err(e) => {
                self.say(Severity::Error, crate::tr("level.err_delete", &[("e", &e.in_words())]));
                false
            }
        }
    }

    pub(super) fn level_redo(&mut self, c: &Cmd) -> Option<Result<Cmd, Error>> {
        Some(match c {
            Cmd::LevelAdd(name, z, old) => {
                let (name, z, old) = (name.clone(), *z, *old);
                self.model.add_level(&name, z).map(|new| {
                    for cmd in &mut self.redo {
                        if let Cmd::LevelEdit(id, ..) | Cmd::LevelDelete(id) = cmd {
                            if *id == old {
                                *id = new;
                            }
                        }
                    }
                    if self.level == old {
                        self.level = new;
                    }
                    let _ = self.reload();
                    Cmd::LevelAdd(name, z, new)
                })
            }
            Cmd::LevelEdit(id, name, z) => self
                .model
                .update_level(*id, name, *z)
                .and_then(|_| self.reload())
                .map(|_| c.clone()),
            Cmd::LevelDelete(id) => self
                .model
                .delete_level(*id)
                .and_then(|_| self.reload())
                .map(|_| c.clone()),
            _ => return None,
        })
    }

    /// The level immediately below the active one (by elevation).
    pub fn level_below(&self) -> Option<(i64, String, f64)> {
        let ls = self.levels();
        let i = ls.iter().position(|l| l.0 == self.level)?;
        i.checked_sub(1).map(|k| ls[k].clone())
    }

    pub(super) fn underlay_rings(&self) -> Result<Vec<Vec<Vec<V2>>>, Error> {
        if !self.underlay_on {
            return Ok(vec![]);
        }
        let Some((below, ..)) = self.level_below() else {
            return Ok(vec![]);
        };
        let ws = self.walls_on(below)?;
        // the layer flags are read once per type, not once per wall
        let strips = self.strips(&ws);
        let bulges: Vec<f64> = ws.iter().map(|w| w.bulge).collect();
        let ids: Vec<i64> = ws.iter().map(|w| w.id).collect();
        let prefs = self.model.join_prefs(&ids).unwrap_or_default();
        let mut out = footprints(&strips, &bulges, &prefs, strips.len());
        let cut = crate::plan_range::range(self).cut;
        for (i, rings) in super::crossed_outlines(&self.model, &ids, &strips, &bulges, &prefs, cut) {
            out[i] = rings;
        }
        Ok(out)
    }

    pub fn toggle_underlay(&mut self) {
        self.underlay_on = !self.underlay_on;
        self.underlay = self.underlay_rings().unwrap_or_default();
    }

    /// The body under a plan point: of several, the one with the smallest outline (furniture inside a room).
    /// A point inside the convex hull but outside the body projection (the corner of an L-shaped run) is a miss.
    /// `site` means terrain and pads only (picked after rooms), otherwise all others.
    pub fn body_pick(&self, p: V2, site: bool) -> Option<(super::bodies::BodyKind, i64)> {
        let area = |h: &[V2]| {
            (0..h.len())
                .map(|i| {
                    let (a, b) = (h[i], h[(i + 1) % h.len()]);
                    a.x * b.y - b.x * a.y
                })
                .sum::<f64>()
                .abs()
        };
        let range = crate::plan_range::drawn(self);
        self.bodies
            .iter()
            .filter(|b| b.kind != super::bodies::BodyKind::Ceiling)
            .filter(|b| {
                crate::plan_range::classify(&range, self.elevation, b.zmin, b.zmax)
                    != crate::plan_range::RangeClass::Hidden
            })
            .filter(|b| super::bodies::is_site(&b.category) == site)
            .filter(|b| super::bodies::inside_hull(p, &b.hull))
            .filter(|b| super::bodies::covers(b, p))
            .min_by(|a, b| area(&a.hull).total_cmp(&area(&b.hull)))
            .map(|b| (b.kind, b.id))
    }

    /// The ceiling under a plan point (after rooms, otherwise it would cover everything inside a room).
    pub fn ceiling_pick(&self, p: V2) -> Option<i64> {
        self.bodies
            .iter()
            .filter(|b| b.kind == super::bodies::BodyKind::Ceiling)
            .find(|b| super::bodies::inside_hull(p, &b.hull))
            .map(|b| b.id)
    }

    /// The current-level room whose outline contains the point.
    pub fn room_pick(&self, p: V2) -> Option<i64> {
        self.rooms.iter().find_map(|r| {
            let (o, hs) = r.rings.split_first()?;
            (inside(p, o) && !hs.iter().any(|h| inside(p, h))).then_some(r.id)
        })
    }

    /// The room whose painted label holds `p`; none where a door or a wall itself lies under it.
    pub fn room_label_pick(&self, p: V2) -> Option<i64> {
        let (level, boxes) = &self.room_labels;
        let id = boxes
            .iter()
            .rev()
            .find(|(_, a, b)| *level == self.level && p.x >= a.x && p.x <= b.x && p.y >= a.y && p.y <= b.y)?
            .0;
        let on_wall = self.walls.iter().any(|w| {
            let half = self.type_by_id(w.wall_type).map_or(0.05, |t| t.thickness() / 2.0);
            (w.nearest(p) - p).len() <= half
        });
        (!on_wall).then_some(id)
    }

    /// 3D of all levels: the active one is pickable (like `scene`), the others are shifted by
    /// elevation, with element `OTHER_LEVEL`.
    pub fn scene_all(&mut self) -> Scene {
        let mut sc = Scene::shared(self.level_meshes(&mut Default::default()));
        sc.exclude_from_focus(SITE);
        sc
    }

    /// Meshes of `scene_all`; only the other levels whose bodies changed since `cache` are built.
    pub(crate) fn level_meshes(&mut self, cache: &mut super::level_scenes::LevelScenes) -> Vec<std::sync::Arc<ddc_render::SceneMesh>> {
        let span = ddc_model::perf::span("compose.walls");
        let mut meshes = cache.own_bodies(self).unwrap_or_else(|| self.scene_drawn().meshes);
        drop(span);
        crate::topo::append_scene(self, &mut meshes);
        crate::site_ctx::append_scene(self, &mut meshes);
        let (cur, z0) = (self.level, self.elevation);
        // masses of every level once, relative to the current level
        crate::mass_tools::scene_meshes(&self.model, self.scene_origin(), &mut meshes);
        let others: Vec<(i64, f64)> = self
            .levels()
            .into_iter()
            .filter(|l| l.0 != cur)
            .map(|l| (l.0, l.2 - z0))
            .collect();
        if !others.is_empty() && !self.scene_one_level {
            meshes.extend(self.other_level_meshes(&others, cache));
        }
        meshes
    }
}

/// What a level copy left behind, in words: the reasons of the paste, then the kinds that were
/// not copied, each with its number.
fn left_out(clip: &Clip, r: &PasteReport) -> Option<String> {
    let mut out = vec![];
    let why = clip.skip_reasons(r);
    if !why.is_empty() {
        out.push(crate::clip_tools::why_text(why.iter().map(|x| (x.0.as_str(), x.1.as_str()))));
    }
    let mut kinds: Vec<(&str, usize)> = vec![];
    for (t, _) in &clip.unsupported {
        match kinds.iter_mut().find(|k| k.0 == t) {
            Some(k) => k.1 += 1,
            None => kinds.push((t, 1)),
        }
    }
    if !kinds.is_empty() {
        let ru = crate::ui_lang() == ddc_ui::i18n::Lang::Ru;
        let list: Vec<String> = kinds.iter().map(|k| format!("{} ({})", crate::level_ask::kind_name(ru, k.0), k.1)).collect();
        let n = r.created.len().to_string();
        out.push(crate::tr("clip.copied_partial", &[("n", &n), ("skipped", &list.join(", "))]));
    }
    (!out.is_empty()).then(|| out.join(". "))
}

#[cfg(test)]
#[path = "cache_key_tests.rs"]
mod cache_key_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{Editor, Sel};

    #[test]
    fn a_storey_inserted_above_a_level_is_one_undo_step() {
        let mut e = Editor::new_in_memory().unwrap();
        let base = e.model.add_level("Base", 100.0).unwrap();
        let top = e.model.add_level("Top", 103.0).unwrap();
        e.level = top;
        wall(&mut e, (0.0, 0.0), (5.0, 0.0));
        let before = e.levels();
        e.insert_storey_above(base);
        let made = e.level;
        let at = |e: &Editor, id| e.levels().into_iter().find(|l| l.0 == id).unwrap().2;
        assert_eq!((at(&e, made), at(&e, top)), (103.0, 106.0));
        let on: i64 = e.model.sql().query_row("SELECT level FROM wall", [], |r| r.get(0)).unwrap();
        assert_eq!(on, top, "the wall moves with its level");
        e.undo();
        assert_eq!(e.levels(), before);
    }

    #[test]
    fn the_level_editor_names_the_walls_a_raised_storey_leaves_short() {
        let mut e = Editor::new_in_memory().unwrap();
        let base = e.model.add_level("Base", 100.0).unwrap();
        let top = e.model.add_level("Top", 103.0).unwrap();
        e.level = base;
        wall(&mut e, (0.0, 0.0), (5.0, 0.0));
        e.try_edit_level(top, "Top", 103.4).unwrap();
        let named = format!("{} {}", crate::tr(&crate::selection::category_label_key("wall"), &[]), e.walls[0].id);
        assert!(e.status.as_deref().is_some_and(|s| s.contains(&named)), "{named}: {:?}", e.status);
    }

    #[test]
    fn a_raised_storey_carries_a_run_through_the_one_above() {
        use ddc_geom::mep::{Domain, Section, Shape};
        use ddc_model::{RunSpec, SystemKind};
        let mut e = Editor::new_in_memory().unwrap();
        let base = e.model.add_level("Base", 100.0).unwrap();
        let top = e.model.add_level("Top", 103.5).unwrap();
        let sa = e.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let duct = |level, pts: &[(f64, f64, f64)]| RunSpec::new(sa, level, Section::new(Domain::Duct, Shape::Round { d: 0.2 }), pts.to_vec());
        e.model.add_mep_run(&duct(top, &[(20., 0., 106.), (24., 0., 106.)])).unwrap();
        let pts = [(0., 0., 102.8), (5., 0., 102.8), (5., 0., 106.3), (9., 0., 106.3)];
        let run = e.model.add_mep_run(&duct(base, &pts)).unwrap();
        e.try_edit_storey(base, "Base", 103.0, 3.5).unwrap();
        let z: Vec<f64> = e.model.mep_run(run).unwrap().points.iter().map(|p| (p.2 * 1e6).round() / 1e6).collect();
        assert_eq!(z, [105.8, 105.8, 109.3, 109.3]);
    }

    #[test]
    fn a_level_named_with_the_largest_number_does_not_stop_the_next_one() {
        let ls = vec![(1, format!("Level {}", u64::MAX), 0.0)];
        assert_ne!(super::next_name(&ls, 3.0), ls[0].1);
    }

    #[test]
    fn elevation_mark_table() {
        let m = Units::Metric;
        let i = Units::Imperial;
        let cases = [
            (3.0, m, false, "+3.000"),
            (3.0, m, true, "+3,000"),
            (0.0, m, false, "\u{b1}0.000"),
            (0.0, m, true, "\u{b1}0,000"),
            (-0.2, m, false, "\u{2212}0.200"),
            (-0.2, m, true, "\u{2212}0,200"),
            (1234.5, m, false, "+1,234.500"),
            (1234.5, m, true, "+1\u{a0}234,500"),
            (-0.3048, i, false, "\u{2212}1'-0\""),
            (0.0, i, true, "\u{b1}0'-0\""),
        ];
        for (z, u, ru, want) in cases {
            assert_eq!(elevation_mark(z, u, ru), want, "z={z} ru={ru}");
        }
        // The fraction denominator is a process-wide setting: compare with the same helper.
        let ft = format_length(3.0, i);
        assert!(ft.contains('\''), "{ft}");
        assert_eq!(elevation_mark(3.0, i, false), format!("+{ft}"));
        assert_eq!(elevation_mark(3.0, i, true), format!("+{ft}"));
    }

    fn wall(e: &mut Editor, a: (f64, f64), b: (f64, f64)) {
        let t = e.types[1].id;
        e.model
            .add_wall(&ddc_model::WallSpec {
                a,
                b,
                level: e.level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        e.reload().unwrap();
    }

    #[test]
    fn level_op_reload_fail_keeps_undo() {
        let mut e = Editor::new_in_memory().unwrap();
        let first = e.level;
        let n = e.undo.len();
        let id = e.add_level("ZZ", 9.0).unwrap();
        assert_eq!(e.undo.len(), n + 1);
        e.reload().unwrap();
        e.model
            .sql()
            .execute_batch("ALTER TABLE wall_type_layer RENAME TO zz_layer")
            .unwrap();
        assert!(e.reload().is_err());
        assert!(e.delete_level(id), "the model delete committed");
        assert_eq!(e.undo.len(), n + 2, "undo entry kept though the view refresh failed");
        assert_ne!(e.level, 0);
        let _ = first;
    }

    fn done_status(f: impl FnOnce(&mut Editor)) -> String {
        let mut e = Editor::new_in_memory().unwrap();
        f(&mut e);
        e.status.clone().unwrap()
    }

    #[test]
    fn add_level_stale_keeps_done() {
        let ok = done_status(|e| {
            e.add_level("ZZ", 9.0).unwrap();
        });
        let stale = done_status(|e| {
            crate::editor::tests::break_views(e);
            assert!(e.add_level("ZZ", 9.0).is_some());
        });
        assert!(stale.starts_with(&ok), "{stale}");
        assert!(stale.contains(&crate::tr("edst.view_stale", &[("e", "")])), "{stale}");
    }

    #[test]
    fn delete_level_stale_keeps_done() {
        let ok = done_status(|e| {
            let id = e.add_level("ZZ", 9.0).unwrap();
            assert!(e.delete_level(id));
        });
        let stale = done_status(|e| {
            let id = e.add_level("ZZ", 9.0).unwrap();
            crate::editor::tests::break_views(e);
            assert!(e.delete_level(id));
        });
        assert!(stale.starts_with(&ok), "{stale}");
        assert!(stale.contains(&crate::tr("edst.view_stale", &[("e", "")])), "{stale}");
    }

    #[test]
    fn level_edit_stays_undoable_when_reload_fails() {
        let mut e = Editor::new_in_memory().unwrap();
        let l = e.level;
        e.edit_level_with(l, "X", 1.5, |_| {
            Err(ddc_model::Error::Invalid("injected".into()))
        })
        .unwrap();
        e.undo();
        e.reload().unwrap();
        assert_ne!(e.level_name(), "X");
    }

    #[test]
    fn delete_active_level_view_valid_undo_restores() {
        let mut e = Editor::new_in_memory().unwrap();
        let l1 = e.level;
        let l2 = e.add_level("L2", 3.0).unwrap();
        assert_eq!(e.level, l2);
        assert!(e.delete_level(l2));
        assert_eq!(e.level, l1);
        assert!(e.levels().iter().any(|l| l.0 == e.level));
        e.undo();
        assert!(e.levels().iter().any(|l| l.0 == e.level), "view level exists");
        assert!(e.levels().iter().any(|l| l.1 == "L2"), "undo restores the level");
        e.redo();
        assert_eq!(e.levels().len(), 1);
        assert!(e.levels().iter().any(|l| l.0 == e.level));
    }

    #[test]
    fn rename_level_to_taken_name_refused_unchanged() {
        let mut e = Editor::new_in_memory().unwrap();
        let l1 = e.level;
        e.add_level("L2", 3.0).unwrap();
        let before = e.levels();
        assert!(e.try_edit_level(l1, "L2", 0.0).is_err());
        assert_eq!(e.levels(), before, "refused rename writes nothing");
    }

    /// A taken name is refused in words about the name, not as a database fault, and nothing is
    /// written; the model itself says so too (an assistant or an import has no dialog).
    #[test]
    fn a_taken_level_name_is_refused_by_its_name() {
        let mut e = Editor::new_in_memory().unwrap();
        let (l1, n1) = (e.level, e.levels()[0].1.clone());
        let before = e.levels();
        let want = crate::tr("fam_part.name_taken", &[]);
        assert_eq!(e.try_add_level(&format!(" {n1} "), 6.0), Err(want.clone()));
        assert_eq!((e.levels(), e.level), (before, l1));
        let l2 = e.add_level("L2", 3.0).unwrap();
        assert_eq!(e.try_edit_level(l2, &n1, 3.0), Err(want));
        let raw = e.model.add_level("L2", 9.0).unwrap_err();
        assert!(matches!(raw, ddc_model::Error::Invalid(_)), "{raw:?}");
    }

    #[test]
    fn levels_add_edit_delete_undo_redo() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = Editor::new_in_memory().unwrap();
        let l1 = e.level;
        let (n, z) = e.next_level_defaults();
        assert_eq!((n.as_str(), z), (crate::app2_fx::fx("level_floor2").as_str(), 3.0));
        let l2 = e.add_level(&n, z).unwrap();
        assert_eq!(e.level, l2);
        e.edit_level(l2, "Roof", 6.0);
        assert_eq!(e.level_name(), "Roof");
        e.undo();
        assert_eq!(e.level_name(), crate::app2_fx::fx("level_floor2"));
        e.undo();
        assert_eq!((e.levels().len(), e.level), (1, l1));
        e.redo();
        e.redo();
        assert_eq!(e.levels().len(), 2);
        let l2 = e.levels()[1].0;
        assert_eq!(e.levels()[1].1, "Roof");
        assert!(!e.delete_level(l1) || e.levels().len() == 1);
        e.set_level(l2);
        wall(&mut e, (0.0, 0.0), (4.0, 0.0));
        assert!(!e.delete_level(l2), "occupied level stays");
    }

    /// The underlay as it was made before, one strip read per wall.
    fn underlay_wall_by_wall(e: &Editor, below: i64) -> String {
        let ws = e.walls_on(below).unwrap();
        let strips: Vec<_> = ws.iter().map(|w| e.strip(w)).collect();
        let bulges: Vec<f64> = ws.iter().map(|w| w.bulge).collect();
        let ids: Vec<i64> = ws.iter().map(|w| w.id).collect();
        let prefs = e.model.join_prefs(&ids).unwrap();
        let mut out = crate::editor::footprints(&strips, &bulges, &prefs, strips.len());
        let cut = crate::plan_range::range(e).cut;
        for (i, rings) in crate::editor::crossed_outlines(&e.model, &ids, &strips, &bulges, &prefs, cut) {
            out[i] = rings;
        }
        format!("{out:?}")
    }

    #[test]
    fn the_underlay_is_that_of_strips_read_wall_by_wall() {
        let mut e = Editor::new_in_memory().unwrap();
        let below = e.level;
        // a corner, a tee and a crossing
        for (a, b) in [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((3.0, 0.0), (3.0, 4.0)), ((1.0, 2.0), (8.0, 2.0))] {
            wall(&mut e, a, b);
        }
        let layer = |material: &str, thickness| ddc_model::LayerSpec { material: material.into(), thickness };
        let thick = e.model.add_wall_type("Three", &[layer("gypsum", 0.02), layer("concrete", 0.2), layer("brick", 0.1)]).unwrap();
        let two = e.model.add_wall_type("Two", &[layer("brick", 0.12), layer("gypsum", 0.02)]).unwrap();
        for (w, t) in [(0, thick), (1, two), (3, thick)] {
            let id = e.walls[w].id;
            e.model.sql().execute("UPDATE wall SET wtype=?1 WHERE id=?2", [t, id]).unwrap();
        }
        e.reload().unwrap();
        e.add_level("Upper", 3.0).unwrap();
        let same = |e: &Editor| {
            let mut ws = e.walls_on(below).unwrap();
            // a wall whose type is gone
            ws[2].wall_type = 987_654;
            let apart: Vec<_> = ws.iter().map(|w| e.strip(w)).collect();
            assert_eq!(format!("{:?}", e.strips(&ws)), format!("{apart:?}"));
            let got = format!("{:?}", e.underlay_rings().unwrap());
            assert_eq!(got, underlay_wall_by_wall(e, below));
            format!("{apart:?}{got}")
        };
        let flags = |e: &Editor, sql: &str| e.model.sql().execute_batch(sql).unwrap();
        // no flag table at all
        flags(&e, "DROP TABLE IF EXISTS wall_layer_flag");
        let none = same(&e);
        // the table of an older file, without the columns of the layer roles
        flags(&e, "CREATE TABLE wall_layer_flag(wtype INTEGER NOT NULL, pos INTEGER NOT NULL, core INTEGER NOT NULL, priority INTEGER, PRIMARY KEY(wtype, pos))");
        e.model.sql().execute("INSERT INTO wall_layer_flag VALUES (?1, 1, 1, 9)", [thick]).unwrap();
        assert_ne!(same(&e), none, "the flags of an older file are read");
        // the table of today
        flags(&e, "DROP TABLE wall_layer_flag");
        e.model.set_wall_layer_flags(thick, 0, true, Some(1)).unwrap();
        e.model.set_wall_layer_flags(two, 1, false, Some(7)).unwrap();
        assert_ne!(same(&e), none);
    }

    #[test]
    fn walls_go_to_active_level_and_underlay_shows_below() {
        let mut e = Editor::new_in_memory().unwrap();
        wall(&mut e, (0.0, 0.0), (5.0, 0.0));
        let l2 = e.add_level("Floor 2", 3.0).unwrap();
        assert!(e.walls.is_empty());
        assert_eq!(e.underlay.len(), 1);
        e.toggle_underlay();
        assert!(e.underlay.is_empty());
        e.toggle_underlay();
        wall(&mut e, (0.0, 2.0), (5.0, 2.0));
        assert_eq!(e.walls.len(), 1);
        let sc = e.scene_all();
        let hi = || {
            sc.meshes
                .iter()
                .filter(|m| crate::scene_ids::is_away(m.element))
                .flat_map(|m| m.positions.iter().map(|p| p[2]))
                .fold(f32::MIN, f32::max)
        };
        assert!(
            hi().abs() < 1e-3,
            "lower level under active"
        );
        assert!(sc.meshes.iter().any(|m| m.element == 0));
        assert_eq!((e.level, e.walls.len()), (l2, 1));
    }

    #[test]
    fn room_pick_inside_boundary() {
        let mut e = Editor::new_in_memory().unwrap();
        for (a, b) in [
            ((0.0, 0.0), (6.0, 0.0)),
            ((6.0, 0.0), (6.0, 4.0)),
            ((6.0, 4.0), (0.0, 4.0)),
            ((0.0, 4.0), (0.0, 0.0)),
        ] {
            wall(&mut e, a, b);
        }
        let id = e
            .model
            .add_room(&ddc_model::RoomSpec {
                level: e.level,
                name: "Kitchen".into(),
                number: "1".into(),
                point: (3.0, 2.0),
                height: 2.7,
            })
            .unwrap();
        e.reload().unwrap();
        assert_eq!(e.room_pick(v2(3.0, 2.0)), Some(id));
        assert_eq!(e.room_pick(v2(9.0, 2.0)), None);
        e.set_mode(crate::wall_tool::Mode::Select);
        e.handle(crate::wall_tool::Event::Click(v2(2.0, 1.0)));
        assert_eq!(e.selection, vec![Sel::Room(id)]);
    }

    const KEYS: [&str; 11] = [
        "level.err_open",
        "level.need_name",
        "level.created",
        "level.err_create",
        "level.err_edit",
        "level.edited",
        "level.edited_stale",
        "level.last",
        "level.deleted",
        "level.not_empty",
        "level.err_delete",
    ];

    fn has_cyr(s: &str) -> bool {
        s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c))
    }

    fn is_either(s: &str, key: &str) -> bool {
        s == crate::tr_lang(false, key, &[]) || s == crate::tr_lang(true, key, &[])
    }

    #[test]
    fn level_status_en_has_no_cyrillic() {
        for k in KEYS {
            let s = crate::tr_lang(false, k, &[("e", "x"), ("name", "n")]);
            assert_ne!(s, k, "{k} missing");
            assert!(!has_cyr(&s), "{k}: {s}");
        }
        let mut e = Editor::new_in_memory().unwrap();
        let l = e.level;
        assert!(!e.delete_level(l));
        assert!(is_either(&e.status.clone().unwrap(), "level.last"));
        assert!(e.add_level("  ", 0.0).is_none());
        assert!(is_either(&e.status.clone().unwrap(), "level.need_name"));
    }

    /// Expected texts come from the ru locale file, not from literals.
    #[test]
    fn level_status_ru_from_locale() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/data/i18n/ru/level.json");
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for k in KEYS {
            let want = v[k].as_str().unwrap_or_else(|| panic!("{k} missing in ru/level.json"));
            let want = want.replace("{e}", "x").replace("{name}", "n");
            assert_eq!(crate::tr_lang(true, k, &[("e", "x"), ("name", "n")]), want, "{k}");
        }
    }

    fn seed_names(ru: bool) -> (String, Vec<String>) {
        let mut m = Model::open(":memory:").unwrap();
        let l = Editor::seed_model_in(&mut m, ru).unwrap();
        let level = m.level_list().unwrap().into_iter().find(|x| x.0 == l).unwrap().1;
        let mut st = m.sql().prepare("SELECT name FROM wall_type ORDER BY id").unwrap();
        let types = st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect();
        (level, types)
    }

    #[test]
    fn seed_names_en_no_cyrillic() {
        let (level, types) = seed_names(false);
        assert_eq!(level, "Level 1");
        assert_eq!(types.len(), 3);
        for n in std::iter::once(&level).chain(&types) {
            assert!(!n.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)), "{n}");
        }
    }

    #[test]
    fn seed_names_ru_unchanged() {
        let (level, types) = seed_names(true);
        assert_eq!(level, "\u{42d}\u{442}\u{430}\u{436} 1");
        assert_eq!(types.len(), 3);
        let ru: Vec<String> = ["partition", "masonry", "exterior"]
            .iter()
            .map(|k| crate::tr_lang(true, &format!("project_seed.seed_wall_{k}"), &[]))
            .collect();
        assert_eq!(types, ru);
    }

    #[test]
    fn seed_keys_in_both_catalogs() {
        let cyr = |s: &str| s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c));
        for k in ["seed_level", "seed_slab", "seed_wall_partition", "seed_wall_masonry", "seed_wall_exterior"] {
            let key = format!("project_seed.{k}");
            for ru in [true, false] {
                let v = crate::tr_lang(ru, &key, &[]);
                assert_ne!(v, key, "{key} missing (ru={ru})");
                assert_eq!(cyr(&v), ru, "{key}: {v}");
            }
        }
    }

    /// Names already stored in a project stay; the default-level check accepts either language.
    #[test]
    fn stored_seed_names_not_renamed() {
        let mut m = Model::open(":memory:").unwrap();
        let l = Editor::seed_model_in(&mut m, true).unwrap();
        let before = seed_names(true);
        let name = m.level_list().unwrap().into_iter().find(|x| x.0 == l).unwrap().1;
        let ok = crate::editor::default_level(&m, l);
        assert_eq!(name, before.0);
        assert!(ok);
        let mut m2 = Model::open(":memory:").unwrap();
        let l2 = Editor::seed_model_in(&mut m2, false).unwrap();
        assert!(crate::editor::default_level(&m2, l2));
    }

    /// A file started in any language: its untouched first level is known as the default one.
    #[test]
    fn the_default_level_is_known_in_every_language() {
        use ddc_ui::i18n::Lang;
        for l in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
            let mut m = Model::open(":memory:").unwrap();
            let id = Editor::seed_model_lang(&mut m, l).unwrap();
            assert!(crate::editor::default_level(&m, id), "{l:?}");
            let own = m.add_level("Atrium", 0.0).unwrap();
            assert!(!crate::editor::default_level(&m, own), "{l:?}");
        }
    }

    #[test]
    fn level_keys_defined_once() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/data/i18n");
        for lang in ["en", "ru"] {
            let mut texts = Vec::new();
            for f in std::fs::read_dir(root.join(lang)).unwrap().flatten() {
                if f.path().extension().is_some_and(|x| x == "json") {
                    texts.push(std::fs::read_to_string(f.path()).unwrap());
                }
            }
            for k in KEYS {
                let pat = format!("\"{k}\":");
                let n: usize = texts.iter().map(|t| t.matches(&pat).count()).sum();
                assert_eq!(n, 1, "{lang}: {k} defined {n} times");
            }
        }
    }
}

#[cfg(test)]
mod storey_tests {
    use crate::editor::Editor;
    use crate::units::Units;

    #[test]
    fn the_next_level_stands_a_round_storey_above_in_either_units() {
        let mut e = Editor::new_in_memory().unwrap();
        let top = e.levels().iter().map(|l| l.2).fold(f64::NEG_INFINITY, f64::max);
        assert!((e.next_level_defaults().1 - top - 3.0).abs() < 1e-9);
        e.set_units(Units::Imperial);
        assert!((e.next_level_defaults().1 - top - 3.048).abs() < 1e-9);
    }
}
