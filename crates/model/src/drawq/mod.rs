// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing quality: plan view range (top, cut, bottom, depth), pens in mm per scale with separate
//! cut and projection styles and halftone, line patterns and hatch families (own libraries).
//! Settings live in the `drawq_style` key/value table, created on first use (additive, no schema
//! step); every write is one `op`, so one user action is one undo step.

mod bands;
mod hatch;
mod pattern;
mod pens;
mod range;
mod unify;

use std::collections::HashMap;

use ddc_geom::arc::CHORD_SAG;
use ddc_geom::Tol;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value as J;

use crate::ops::Inv;
use crate::phases::ViewKey;
use crate::views::{GridAxis, LineClass, PlanView, PlanViewSpec, ViewPrim};
use crate::{Error, Model};

pub use bands::{ElemBand, Extent};
pub use hatch::{HatchError, HatchFamily, HatchLib, HatchPattern};
pub use pattern::{LinePattern, PatternLib, Seg};
pub use pens::{
    default_style, halftone, resolve, screen_px, LineStyle, Pen, PenTable, ResolvedLine,
    StyleMap, StyleOverride, MAX_MM, MIN_MM,
};
pub use range::{Band, Plane, ViewRange};
pub(crate) use unify::migrate_legacy_range;

/// Share of the way to the paper colour that halftone lines are blended.
pub const HALFTONE_K: f32 = 0.55;

/// Pens, libraries and category styles of one view, loaded once for a renderer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawLook {
    pub pens: PenTable,
    pub patterns: PatternLib,
    pub hatches: HatchLib,
    pub styles: StyleMap,
}

impl DrawLook {
    /// Nothing customised: renderers keep their own weights and dashes.
    pub fn is_default(&self) -> bool {
        self.pens == PenTable::default()
            && self.patterns.user.is_empty()
            && self.hatches.user.is_empty()
            && self.styles.is_empty()
    }

    /// Weight, pattern name, colour and halftone of a line of `category` in `band` at `1:denom`.
    pub fn line(&self, category: &str, band: Band, denom: u32) -> ResolvedLine {
        resolve(&self.pens, self.styles.get(category), band, denom)
    }
}

const DDL: &str = "CREATE TABLE IF NOT EXISTS drawq_style(key TEXT PRIMARY KEY, spec TEXT NOT NULL)";
const PENS: &str = "pens";
const PATTERNS: &str = "patterns";
const HATCHES: &str = "hatches";

fn get(db: &Connection, key: &str) -> Result<Option<J>, Error> {
    db.execute_batch(DDL)?;
    let s: Option<String> = db
        .query_row("SELECT spec FROM drawq_style WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(s.and_then(|s| serde_json::from_str(&s).ok()))
}

/// A stored key, null where there is none; a model that never stored one is not written to.
pub(crate) fn stored(db: &Connection, key: &str) -> Option<J> {
    let s: Option<String> = db.query_row("SELECT spec FROM drawq_style WHERE key=?1", [key], |r| r.get(0)).ok();
    s.and_then(|s| serde_json::from_str(&s).ok())
}

/// [`put`] for the parts of a view other modules keep here.
pub(crate) fn store(db: &Connection, key: &str, val: Option<&J>) -> Result<Inv, Error> {
    put(db, key, val)
}

/// Writes (or with `None` removes) a key; the returned inverse puts the old row back.
fn put(db: &Connection, key: &str, val: Option<&J>) -> Result<Inv, Error> {
    db.execute_batch(DDL)?;
    let old: Option<String> = db
        .query_row("SELECT spec FROM drawq_style WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    let k = Value::Text(key.into());
    let inv = match old {
        Some(o) => Inv::default().sql(
            "INSERT OR REPLACE INTO drawq_style(key,spec) VALUES (?1,?2)",
            vec![k, Value::Text(o)],
        ),
        None => Inv::default().sql("DELETE FROM drawq_style WHERE key=?1", vec![k]),
    };
    match val {
        Some(v) => db.execute(
            "INSERT OR REPLACE INTO drawq_style(key,spec) VALUES (?1,?2)",
            rusqlite::params![key, v.to_string()],
        )?,
        None => db.execute("DELETE FROM drawq_style WHERE key=?1", [key])?,
    };
    Ok(inv)
}

fn style_key(v: ViewKey) -> String {
    let (k, r) = v.parts();
    format!("ov:{k}:{r}")
}

impl Model {
    /// View range of a plan as four planes, read through the plan's stored view range
    /// ([`Model::plan_view_range`]); an open top reads as an infinite `top`.
    pub fn plan_range(&self, level: i64) -> Result<ViewRange, Error> {
        Ok(ViewRange::from_plan(self.plan_view_range(level)))
    }

    /// The range a plan is drawn with: [`Model::plan_range`] with an open top closed at
    /// [`Model::plan_default_top`], so nothing far above the level (roof framing, upper
    /// floors) lands on the plan.
    pub fn plan_range_drawn(&self, level: i64) -> Result<ViewRange, Error> {
        let mut r = self.plan_range(level)?;
        if r.top.is_infinite() {
            r.top = self.plan_default_top(level, r.cut)?;
        }
        Ok(r)
    }

    /// Top of a plan range that stores none, above the level elevation: the next level above
    /// the cut plane, else the cut plus the storey height below the level (3 m on a single
    /// level). A level between floor and cut (a landing, a ramp top) cannot end the range.
    pub fn plan_default_top(&self, level: i64, cut: f64) -> Result<f64, Error> {
        self.read_cached("plan_default_top", level, cut.to_bits() as i64, || {
            let mut st = self.db.prepare_cached("SELECT id, elevation FROM level")?;
            let lv: Vec<(i64, f64)> = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let Some(&(_, el)) = lv.iter().find(|l| l.0 == level) else {
                return Err(Error::Invalid(format!("level {level} not found")));
            };
            let els = || lv.iter().map(|l| l.1);
            let above = els().filter(|e| *e > el + cut + 1e-6).fold(f64::INFINITY, f64::min);
            let below = els().filter(|e| *e < el - 1e-6).fold(f64::NEG_INFINITY, f64::max);
            let top = if above.is_finite() {
                above - el
            } else if below.is_finite() {
                cut + (el - below)
            } else {
                cut + 3.0
            };
            Ok(top.max(cut))
        })
    }

    /// The range of a level when it differs from the default one (set here, in the view
    /// graphics window or by a view template).
    pub fn plan_range_saved(&self, level: i64) -> Result<Option<ViewRange>, Error> {
        let r = self.plan_view_range(level);
        Ok((r != crate::ViewRange::default()).then(|| ViewRange::from_plan(r)))
    }

    /// One undo step, written to the plan's view range. Fails (nothing written) when the planes
    /// are out of order, the level is unknown or a view template controls the range.
    pub fn set_plan_range(&mut self, level: i64, r: ViewRange) -> Result<(), Error> {
        r.check()?;
        let n: i64 = self
            .db
            .query_row("SELECT count(*) FROM level WHERE id=?1", [level], |x| x.get(0))?;
        if n == 0 {
            return Err(Error::Invalid(format!("level {level} not found")));
        }
        self.set_view_range(ViewKey::Plan(level), r.to_plan())
    }

    /// Back to the default range (one undo step).
    pub fn reset_plan_range(&mut self, level: i64) -> Result<(), Error> {
        self.set_view_range(ViewKey::Plan(level), crate::ViewRange::default())
    }

    /// Plan of a level drawn with its view range: the cut plane is `range.cut`; elements above it up
    /// to the top are overhead (dashed), those below it down to the bottom are seen, down to the
    /// depth are beyond, and the rest is left out. Walls, openings, curtain walls and stairs are
    /// sorted; every other kind is sorted by [`Model::plan_bands`] for the live plan.
    pub fn plan_view_ranged(&self, level: i64, grids: Vec<GridAxis>) -> Result<PlanView, Error> {
        let r = self.plan_range_drawn(level)?;
        let mut v = self.plan_view(&PlanViewSpec {
            level,
            cut_height: r.cut,
            grids,
        })?;
        let db = &self.db;
        let bands: HashMap<(&'static str, i64), Band> = self
            .plan_bands(level, &r)?
            .into_iter()
            .map(|b| ((b.table, b.id), b.band))
            .collect();
        v.prims.retain_mut(|p| match p {
            // its top may lie under its base, so the range says nothing about it
            ViewPrim::Edge { class: LineClass::Unbuilt, .. } => true,
            ViewPrim::Edge {
                table,
                element,
                class,
                ..
            } => match bands.get(&(*table, *element)) {
                None => true,
                Some(b) if *table == "wall" => match b.line_class() {
                    Some(c) => {
                        *class = c;
                        true
                    }
                    None => false,
                },
                Some(Band::Hidden) => false,
                Some(Band::Overhead) => {
                    *class = LineClass::Overhead;
                    true
                }
                // hidden in its closed wall: dashed below the cut as above it
                Some(Band::Beyond) if *table != "opening" => {
                    *class = LineClass::Beyond;
                    true
                }
                Some(_) => true,
            },
            ViewPrim::DoorLeaf { opening, .. }
            | ViewPrim::DoorSwing { opening, .. }
            | ViewPrim::WindowLine { opening, .. } => {
                bands.get(&("opening", *opening)) != Some(&Band::Hidden)
            }
            ViewPrim::CurtainLine { curtain, .. } => {
                bands.get(&("curtain_wall", *curtain)) != Some(&Band::Hidden)
            }
            _ => true,
        });
        let over: Vec<i64> = bands
            .iter()
            .filter(|((t, _), b)| *t == "wall" && **b == Band::Overhead)
            .map(|((_, id), _)| *id)
            .collect();
        if !over.is_empty() {
            let elev: f64 = db.query_row("SELECT elevation FROM level WHERE id=?1", [level], |x| {
                x.get(0)
            })?;
            let (walls, joined, crossed) = crate::views::load_walls(db, level, elev, Tol::default())?;
            for (i, w) in walls.iter().enumerate() {
                if !over.contains(&w.id) {
                    continue;
                }
                let rings = joined.rings[i].iter().enumerate();
                let rings = rings.flat_map(|(l, ps)| ps.iter().map(move |p| (l, p.tessellate(CHORD_SAG))));
                for ring in rings.flat_map(|(l, r)| ddc_geom::crossing::outline_through(&r, l, &crossed[i])) {
                    for k in 0..ring.len() {
                        let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                        v.prims.push(ViewPrim::Edge {
                            table: "wall",
                            element: w.id,
                            class: LineClass::Overhead,
                            a: (a.x, a.y),
                            b: (b.x, b.y),
                        });
                    }
                }
            }
        }
        Ok(v)
    }

    /// The project pen table (the built-in one until edited).
    pub fn drawq_pens(&self) -> Result<PenTable, Error> {
        Ok(get(&self.db, PENS)?.map_or_else(PenTable::default, |j| PenTable::from_json(&j)))
    }

    pub fn set_drawq_pens(&mut self, t: &PenTable) -> Result<(), Error> {
        if !t.check() {
            return Err(Error::Invalid("bad pen table".into()));
        }
        let j = t.to_json();
        self.op("drawq_pens", move |db| {
            Ok(((), 0, put(db, PENS, Some(&j))?))
        })
    }

    pub fn drawq_patterns(&self) -> Result<PatternLib, Error> {
        Ok(get(&self.db, PATTERNS)?.map_or_else(PatternLib::default, |j| PatternLib::from_json(&j)))
    }

    pub fn set_drawq_patterns(&mut self, l: &PatternLib) -> Result<(), Error> {
        if !l.user.iter().all(LinePattern::check) {
            return Err(Error::Invalid("bad line pattern".into()));
        }
        let j = l.to_json();
        self.op("drawq_patterns", move |db| {
            Ok(((), 0, put(db, PATTERNS, Some(&j))?))
        })
    }

    pub fn drawq_hatches(&self) -> Result<HatchLib, Error> {
        Ok(get(&self.db, HATCHES)?.map_or_else(HatchLib::default, |j| HatchLib::from_json(&j)))
    }

    pub fn set_drawq_hatches(&mut self, l: &HatchLib) -> Result<(), Error> {
        if !l.user.iter().all(HatchPattern::check) {
            return Err(Error::Invalid("bad hatch pattern".into()));
        }
        let j = l.to_json();
        self.op("drawq_hatches", move |db| {
            Ok(((), 0, put(db, HATCHES, Some(&j))?))
        })
    }

    /// Pens, libraries and category styles of a view in one read.
    pub fn drawq_look(&self, v: ViewKey) -> Result<DrawLook, Error> {
        Ok(DrawLook {
            pens: self.drawq_pens()?,
            patterns: self.drawq_patterns()?,
            hatches: self.drawq_hatches()?,
            styles: self.view_styles(v)?,
        })
    }

    /// Cut and projection overrides of a view by category.
    pub fn view_styles(&self, v: ViewKey) -> Result<StyleMap, Error> {
        let Some(j) = get(&self.db, &style_key(v))? else {
            return Ok(StyleMap::new());
        };
        Ok(j.as_object()
            .map(|o| {
                o.iter()
                    .map(|(k, s)| (k.clone(), StyleOverride::from_json(s)))
                    .filter(|(_, s)| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Sets (or with `None` or an empty override clears) the override of one category in a view.
    pub fn set_view_style(
        &mut self,
        v: ViewKey,
        category: &str,
        ov: Option<StyleOverride>,
    ) -> Result<(), Error> {
        let mut map = self.view_styles(v)?;
        match ov.filter(|o| !o.is_empty()) {
            Some(o) => map.insert(category.to_string(), o),
            None => map.remove(category),
        };
        self.set_view_styles(v, &map)
    }

    /// Replaces all category overrides of a view in one undo step. Empty overrides are dropped; an
    /// unknown category writes nothing.
    pub fn set_view_styles(&mut self, v: ViewKey, styles: &StyleMap) -> Result<(), Error> {
        for k in styles.keys() {
            if !crate::view_gfx::GFX_CATEGORIES.iter().any(|(c, _)| c == k) {
                return Err(Error::Invalid(format!("unknown category {k}")));
            }
        }
        let map: StyleMap = styles
            .iter()
            .filter(|(_, s)| !s.is_empty())
            .map(|(k, s)| (k.clone(), s.clone()))
            .collect();
        let j: J = J::Object(map.iter().map(|(k, s)| (k.clone(), s.to_json())).collect());
        let key = style_key(v);
        let val = if map.is_empty() { None } else { Some(j) };
        self.op("drawq_style", move |db| {
            Ok(((), 0, put(db, &key, val.as_ref())?))
        })
    }

    /// Crop region of a plan or section view: [x0, y0, x1, y1] in view coordinates, m (on a
    /// plan the world x and y); None when the view shows everything.
    pub fn view_crop(&self, v: ViewKey) -> Result<Option<[f64; 4]>, Error> {
        Ok(get(&self.db, &crop_key(v))?.as_ref().and_then(region))
    }

    /// Sets (with `None` clears) the crop region of a view in one undo step; the corners may
    /// come in any order. Refused: a 3D view, an unknown view, a box under 0.1 m a side.
    pub fn set_view_crop(&mut self, v: ViewKey, crop: Option<[f64; 4]>) -> Result<(), Error> {
        let sql = match v {
            ViewKey::Plan(_) => "SELECT count(*) FROM level WHERE id=?1",
            ViewKey::Section(_) => "SELECT count(*) FROM view_def WHERE id=?1",
            ViewKey::ThreeD => return Err(Error::Invalid("a 3D view has no crop region".into())),
        };
        let n: i64 = self.db.query_row(sql, [v.parts().1], |r| r.get(0))?;
        if n == 0 {
            return Err(Error::Invalid(format!("no such view {} {}", v.parts().0, v.parts().1)));
        }
        let crop = match crop {
            Some(c) => {
                let b = [c[0].min(c[2]), c[1].min(c[3]), c[0].max(c[2]), c[1].max(c[3])];
                if !c.iter().all(|x| x.is_finite()) || b[2] - b[0] < MIN_CROP || b[3] - b[1] < MIN_CROP {
                    return Err(Error::Invalid("a crop region is a box at least 0.1 m a side".into()));
                }
                Some(b)
            }
            None => None,
        };
        let key = crop_key(v);
        let val = crop.map(|b| serde_json::json!(b));
        self.op("drawq_style", move |db| Ok(((), 0, put(db, &key, val.as_ref())?)))
    }

    /// The annotation crop of a view: how far, in mm of paper, dimensions, tags, axes, levels and
    /// notes reach past its crop region. `None`: they end at the region, as the model does.
    pub fn annotation_crop(&self, v: ViewKey) -> Result<Option<f64>, Error> {
        Ok(get(&self.db, &anno_crop_key(v))?.and_then(|j| j.as_f64()))
    }

    /// Sets (with `None` clears) the annotation crop of a plan or section, one undo step.
    pub fn set_annotation_crop(&mut self, v: ViewKey, mm: Option<f64>) -> Result<(), Error> {
        if v == ViewKey::ThreeD {
            return Err(Error::Invalid("a 3D view has no crop region".into()));
        }
        if mm.is_some_and(|x| !(x.is_finite() && (0.0..=MAX_ANNO_CROP).contains(&x))) {
            return Err(Error::Invalid("the annotation crop is 0 to 200 mm on paper".into()));
        }
        let (key, val) = (anno_crop_key(v), mm.map(|x| serde_json::json!(x)));
        self.op("drawq_style", move |db| Ok(((), 0, put(db, &key, val.as_ref())?)))
    }
}

/// Largest annotation crop, mm on paper.
pub const MAX_ANNO_CROP: f64 = 200.0;

fn anno_crop_key(v: ViewKey) -> String {
    let (k, r) = v.parts();
    format!("acrop:{k}:{r}")
}

/// The crop regions of a deleted view go with it: a later one may take its id.
pub(crate) fn drop_crops(db: &Connection, mut inv: Inv, v: ViewKey) -> Result<Inv, Error> {
    for key in [crop_key(v), anno_crop_key(v)] {
        if stored(db, &key).is_some() {
            inv = inv.then(put(db, &key, None)?);
        }
    }
    Ok(inv)
}

fn region(j: &J) -> Option<[f64; 4]> {
    let a = j.as_array()?;
    let mut c = [0.0; 4];
    for (i, x) in a.iter().take(4).enumerate() {
        c[i] = x.as_f64()?;
    }
    (a.len() == 4).then_some(c)
}

/// The crop region of a plan, read inside an operation.
pub(crate) fn plan_crop(db: &Connection, level: i64) -> Option<[f64; 4]> {
    region(&stored(db, &crop_key(ViewKey::Plan(level)))?)
}

pub(crate) fn put_plan_crop(db: &Connection, level: i64, c: [f64; 4]) -> Result<Inv, Error> {
    put(db, &crop_key(ViewKey::Plan(level)), Some(&serde_json::json!(c)))
}

/// Smallest side of a crop region, m.
pub const MIN_CROP: f64 = 0.1;

fn crop_key(v: ViewKey) -> String {
    let (k, r) = v.parts();
    format!("crop:{k}:{r}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, WallSpec};

    /// Five parallel walls 5 m long, 2 m apart, with the given (base_offset, height).
    fn walls(zs: &[(f64, f64)]) -> (Model, i64, Vec<i64>) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "Brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let specs: Vec<WallSpec> = zs
            .iter()
            .enumerate()
            .map(|(i, (b, h))| WallSpec {
                a: (0.0, 2.0 * i as f64),
                b: (5.0, 2.0 * i as f64),
                level: lv,
                base_offset: *b,
                height: *h,
                wall_type: wt,
                offset0: None,
            })
            .collect();
        let ids = m.add_walls(&specs).unwrap();
        (m, lv, ids)
    }

    fn classes(v: &PlanView, id: i64) -> Vec<LineClass> {
        let mut c: Vec<LineClass> = v
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Edge {
                    table: "wall",
                    element,
                    class,
                    ..
                } if *element == id => Some(*class),
                _ => None,
            })
            .collect();
        c.dedup();
        c
    }

    #[test]
    fn range_default_set_undo_and_reset() {
        let (mut m, lv, _) = walls(&[(0.0, 3.0)]);
        // an untouched plan reads the stored default: open top, no depth below the bottom
        let unset = ViewRange::from_plan(crate::ViewRange::default());
        assert_eq!(m.plan_range(lv).unwrap(), unset);
        assert_eq!(m.plan_range_saved(lv).unwrap(), None);
        let r = ViewRange {
            top: 4.0,
            cut: 1.5,
            bottom: 0.25,
            depth: -1.0,
        };
        m.set_plan_range(lv, r).unwrap();
        assert_eq!(m.plan_range(lv).unwrap(), r);
        assert_eq!(m.plan_view_range(lv), r.to_plan(), "one stored range");
        m.undo().unwrap();
        assert_eq!(m.plan_range(lv).unwrap(), unset, "one undo step");
        m.set_plan_range(lv, r).unwrap();
        m.reset_plan_range(lv).unwrap();
        assert_eq!(m.plan_range(lv).unwrap(), unset);
        m.undo().unwrap();
        assert_eq!(m.plan_range(lv).unwrap(), r);
    }

    #[test]
    fn bad_range_or_level_writes_nothing() {
        let (mut m, lv, _) = walls(&[(0.0, 3.0)]);
        let bad = ViewRange {
            top: 0.0,
            cut: 1.0,
            bottom: 0.0,
            depth: 0.0,
        };
        assert!(m.set_plan_range(lv, bad).is_err());
        assert!(m.set_plan_range(9999, ViewRange::default()).is_err());
        assert_eq!(m.plan_range_saved(lv).unwrap(), None);
    }

    #[test]
    fn plan_bands_by_range() {
        // cut 1.2; walls: through the cut, overhead, seen, beyond, hidden
        let (mut m, lv, ids) = walls(&[
            (0.0, 3.0),
            (2.0, 0.5),
            (0.0, 1.0),
            (0.0, 0.4),
            (0.0, 0.1),
        ]);
        m.set_plan_range(
            lv,
            ViewRange {
                top: 3.0,
                cut: 1.2,
                bottom: 0.5,
                depth: 0.2,
            },
        )
        .unwrap();
        let v = m.plan_view_ranged(lv, vec![]).unwrap();
        assert_eq!(classes(&v, ids[0]), vec![], "cut walls come as sections, not edges");
        assert_eq!(classes(&v, ids[1]), vec![LineClass::Overhead]);
        assert_eq!(classes(&v, ids[2]), vec![LineClass::Projection]);
        assert_eq!(classes(&v, ids[3]), vec![LineClass::Beyond]);
        assert_eq!(classes(&v, ids[4]), vec![], "below the depth is not drawn");
        assert!(v.count(|p| matches!(p, ViewPrim::Cut { wall, .. } if *wall == ids[0])) > 0);
    }

    #[test]
    fn narrow_top_hides_overhead() {
        let (mut m, lv, ids) = walls(&[(2.0, 0.5)]);
        m.set_plan_range(
            lv,
            ViewRange {
                top: 1.8,
                cut: 1.2,
                bottom: 0.0,
                depth: -0.5,
            },
        )
        .unwrap();
        let v = m.plan_view_ranged(lv, vec![]).unwrap();
        assert_eq!(classes(&v, ids[0]), vec![]);
    }

    #[test]
    fn pens_patterns_hatches_persist_with_one_undo_each() {
        let (mut m, _, _) = walls(&[(0.0, 3.0)]);
        assert_eq!(m.drawq_pens().unwrap(), PenTable::default());
        let mut t = PenTable::default();
        t.set(Pen {
            name: "mine".into(),
            columns: vec![(50, 0.33)],
        });
        m.set_drawq_pens(&t).unwrap();
        assert_eq!(m.drawq_pens().unwrap(), t);
        m.undo().unwrap();
        assert_eq!(m.drawq_pens().unwrap(), PenTable::default());
        assert!(m.set_drawq_pens(&PenTable { pens: vec![] }).is_err());

        let mut pl = PatternLib::default();
        pl.set(LinePattern {
            name: "mine".into(),
            segs: vec![Seg::Dash(5.0), Seg::Gap(2.0)],
        });
        m.set_drawq_patterns(&pl).unwrap();
        assert_eq!(m.drawq_patterns().unwrap(), pl);
        let bad = PatternLib {
            user: vec![LinePattern {
                name: "".into(),
                segs: vec![],
            }],
        };
        assert!(m.set_drawq_patterns(&bad).is_err());

        let mut hl = HatchLib::default();
        let mut h = hl.get("cross").unwrap();
        h.name = "mine".into();
        hl.set(h);
        m.set_drawq_hatches(&hl).unwrap();
        assert_eq!(m.drawq_hatches().unwrap(), hl);
        m.undo().unwrap();
        assert_eq!(m.drawq_hatches().unwrap(), HatchLib::default());
        assert_eq!(m.drawq_patterns().unwrap(), pl, "undo touched only the last step");
    }

    #[test]
    fn view_style_overrides_per_category() {
        let (mut m, lv, _) = walls(&[(0.0, 3.0)]);
        let v = ViewKey::Plan(lv);
        assert!(m.view_styles(v).unwrap().is_empty());
        let ov = StyleOverride {
            cut: Some(LineStyle::new("heavy", "solid")),
            projection: Some(LineStyle::new("hair", "dash")),
            halftone: true,
        };
        m.set_view_style(v, "wall", Some(ov.clone())).unwrap();
        assert_eq!(m.view_styles(v).unwrap().get("wall"), Some(&ov));
        assert!(m.view_styles(ViewKey::ThreeD).unwrap().is_empty());
        assert!(m.set_view_style(v, "nonsense", Some(ov)).is_err());
        m.set_view_style(v, "wall", Some(StyleOverride::default()))
            .unwrap();
        assert!(m.view_styles(v).unwrap().is_empty(), "empty override clears");
        m.undo().unwrap();
        assert!(m.view_styles(v).unwrap().contains_key("wall"));
    }

    #[test]
    fn resolved_weight_follows_scale() {
        let t = PenTable::default();
        let a = resolve(&t, None, Band::Cut, 20);
        let b = resolve(&t, None, Band::Cut, 500);
        assert!(a.mm > b.mm);
    }

    #[test]
    fn look_is_default_until_something_is_set() {
        let (mut m, lv, _) = walls(&[(0.0, 3.0)]);
        let v = ViewKey::Plan(lv);
        assert!(m.drawq_look(v).unwrap().is_default());
        m.set_view_style(
            v,
            "wall",
            Some(StyleOverride {
                halftone: true,
                ..Default::default()
            }),
        )
        .unwrap();
        let look = m.drawq_look(v).unwrap();
        assert!(!look.is_default());
        assert!(look.line("wall", Band::Cut, 100).halftone);
        assert!(!look.line("slab", Band::Cut, 100).halftone, "other categories keep their look");
        m.undo().unwrap();
        assert!(m.drawq_look(v).unwrap().is_default());
    }

    #[test]
    fn ranged_plan_keeps_openings_of_hidden_walls_out() {
        // a wall wholly above the top plane is outside the range: no edges, no overhead dashes
        let (mut m, lv, ids) = walls(&[(0.0, 3.0), (5.0, 3.0)]);
        m.set_plan_range(lv, ViewRange::default()).unwrap();
        let v = m.plan_view_ranged(lv, vec![]).unwrap();
        assert!(classes(&v, ids[1]).is_empty());
        assert!(!classes(&v, ids[0]).is_empty() || v.count(|p| matches!(p, ViewPrim::Cut { .. })) > 0);
    }

    #[test]
    fn an_annotation_crop_is_stored_per_view_and_undone_in_one_step() {
        let mut m = Model::open(":memory:").unwrap();
        let v = ViewKey::Plan(m.add_level("L", 0.0).unwrap());
        assert_eq!(m.annotation_crop(v).unwrap(), None, "a file without one keeps its look");
        m.set_annotation_crop(v, Some(15.0)).unwrap();
        assert_eq!(m.annotation_crop(v).unwrap(), Some(15.0));
        m.undo().unwrap();
        assert_eq!(m.annotation_crop(v).unwrap(), None);
        for bad in [-1.0, f64::NAN, MAX_ANNO_CROP + 1.0] {
            assert!(m.set_annotation_crop(v, Some(bad)).is_err(), "{bad}");
        }
        assert!(m.set_annotation_crop(ViewKey::ThreeD, Some(5.0)).is_err());
    }

    #[test]
    fn a_crop_region_is_stored_per_view_in_one_undo_step_and_a_bad_one_is_refused() {
        let (mut m, lv, _) = walls(&[(0.0, 3.0)]);
        let v = ViewKey::Plan(lv);
        assert_eq!(m.view_crop(v).unwrap(), None);
        m.set_view_crop(v, Some([4.0, 3.0, -1.0, -2.0])).unwrap();
        assert_eq!(m.view_crop(v).unwrap(), Some([-1.0, -2.0, 4.0, 3.0]), "corners in any order");
        m.undo().unwrap();
        assert_eq!(m.view_crop(v).unwrap(), None, "one undo step takes it off");
        assert!(m.set_view_crop(v, Some([0.0, 0.0, 0.05, 2.0])).is_err(), "too thin");
        assert!(m.set_view_crop(v, Some([0.0, 0.0, f64::NAN, 2.0])).is_err());
        assert!(m.set_view_crop(ViewKey::ThreeD, Some([0.0, 0.0, 1.0, 1.0])).is_err());
        assert!(m.set_view_crop(ViewKey::Plan(lv + 99), Some([0.0, 0.0, 1.0, 1.0])).is_err());
        m.set_view_crop(v, Some([0.0, 0.0, 2.0, 2.0])).unwrap();
        m.set_view_crop(v, None).unwrap();
        assert_eq!(m.view_crop(v).unwrap(), None, "cleared");
    }
}
