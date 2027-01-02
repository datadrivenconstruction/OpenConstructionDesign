// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the 3D measure tool does with a click: which anchor a snapped point gives.

use ddc_model::{DimRef, Error, MeasureKind, MeasureSpec, MeasureValue, Model, ViewKey};
use ddc_render::glam::{DVec3, Vec3};
use ddc_render::Scene;

use super::measure_saved::{build_spec, Anchor, Mode, Picks};
use super::pick::{Bodies, Cat, Hit3, Target};
use crate::editor::Editor;
use crate::measure_api::{self as api, Face, Why};
use crate::scene_ids::EXT_MASS;
use crate::scene_origin::SceneOrigin;
use crate::status::Severity;
use crate::tools::measure::{save, value_text};

/// Modes that measure between the points the cursor snaps to; the others read faces.
pub fn by_points(mode: Mode) -> bool {
    matches!(mode, Mode::Distance | Mode::Slope)
}

/// Whether the pin of `a` is at `p`.
fn is_at(m: &Model, a: &Anchor, p: [f64; 3]) -> bool {
    m.measure_pins(std::slice::from_ref(a)).is_ok_and(|pins| {
        pins.first()
            .is_some_and(|q| q.fallback.iter().zip(p).all(|(a, b)| (a - b).abs() < 2e-3))
    })
}

/// The wall face end or axis end at `p`, the wall under the cursor first.
fn wall_end(m: &Model, p: [f64; 3], under: Option<i64>) -> Option<Anchor> {
    // a box prefilter keeps the scan to the walls near the point (wall thickness under 1 m)
    let mut st = m
        .sql()
        .prepare_cached(
            "SELECT id FROM wall WHERE MAX(ax,bx)>=?1-1.5 AND MIN(ax,bx)<=?1+1.5 \
             AND MAX(ay,by)>=?2-1.5 AND MIN(ay,by)<=?2+1.5 ORDER BY id<>?3, id",
        )
        .ok()?;
    let ids: Vec<i64> = st
        .query_map(rusqlite::params![p[0], p[1], under.unwrap_or(0)], |r| {
            r.get(0)
        })
        .ok()?
        .flatten()
        .collect();
    ids.into_iter().find_map(|wall| {
        (0..2u8).find_map(|end| {
            [
                DimRef::WallEnd { wall, face: 0, end },
                DimRef::WallEnd { wall, face: 1, end },
                DimRef::AxisEnd { wall, end },
            ]
            .into_iter()
            .map(Anchor::Dim)
            .find(|a| is_at(m, a, p))
        })
    })
}

/// The anchor of a snapped point: a wall end, or a box corner of the wall, slab or mass under the
/// cursor, when the point is one (the measurement then follows the element), else the point itself,
/// which the label then marks as not following.
pub fn point_anchor(m: &Model, p: [f64; 3], under: Option<Target>) -> Anchor {
    let wall = under.filter(|t| t.cat == Cat::Wall).map(|t| t.id);
    if let Some(a) = wall_end(m, p, wall) {
        return a;
    }
    let kind = under.and_then(|t| match t.cat {
        Cat::Wall => Some(("wall", t.id)),
        Cat::Slab => Some(("slab", t.id)),
        Cat::Ext(c) if c == EXT_MASS => Some(("mass", t.id)),
        _ => None,
    });
    if let Some((kind, id)) = kind {
        for corner in 0..8 {
            let a = Anchor::ElemBox {
                kind: kind.into(),
                id,
                corner,
            };
            if is_at(m, &a, p) {
                return a;
            }
        }
    }
    Anchor::Point(p)
}

/// The body under the cursor as the face modes read it, in model metres.
pub struct Surface {
    pub tris: Vec<api::Tri>,
    pub at: DVec3,
    pub normal: DVec3,
    /// The section fill the click landed on: a face of the cut, not of the body.
    pub cut: Vec<api::Tri>,
}

impl Surface {
    pub fn of(bodies: &Bodies, scene: &Scene, hit: &Hit3, o: SceneOrigin) -> Surface {
        let model = |p: Vec3| DVec3::from(o.to_world(p));
        let (mut tris, mut cut) = (vec![], vec![]);
        if let Some(b) = bodies.list.get(hit.body) {
            // without the fills: a sheet across a closed body would make it "not closed"
            b.for_solid_tris(scene, |t| tris.push(t.map(model)));
            cut = b.fill_at(scene, hit).into_iter().map(|t| t.map(model)).collect();
        }
        Surface {
            tris,
            at: model(hit.point),
            normal: hit.normal.as_dvec3(),
            cut,
        }
    }

    fn face(&self) -> Result<Face, Why> {
        if self.cut.is_empty() {
            api::flat_face(&self.tris, self.at, self.normal)
        } else {
            api::cut_face(&self.cut, self.normal)
        }
    }
}

fn refuse(ed: &mut Editor, key: &str) {
    let text = crate::tr(key, &[]);
    ed.say(Severity::Refusal, text);
}

fn why(ed: &mut Editor, w: Why) {
    refuse(
        ed,
        match w {
            Why::NotFlat => "measure.not_flat",
            Why::NotParallel => "measure.not_planar",
            Why::OpenBody => "measure.open_body",
            Why::NotRound => "measure.not_round",
            Why::Degenerate => "measure.unsupported",
            Why::NoVolume => "measure.no_volume",
        },
    );
}

/// Saves every segment of the point chain as a distance, in one step. `pts` are scene points.
pub fn keep_chain(ed: &mut Editor, pts: &[Vec3]) -> Result<(), Error> {
    keep_chain_held(ed, pts, &[])
}

/// `keep_chain` with the model positions of the points that were snapped (`snap_exact::held`).
pub fn keep_chain_held(ed: &mut Editor, pts: &[Vec3], held: &[(Vec3, (f64, f64))]) -> Result<(), Error> {
    let o = ed.scene_origin();
    let at = |p: Vec3| point_anchor(&ed.model, super::snap_exact::held(held, p, o), None);
    let specs: Vec<MeasureSpec> = pts
        .windows(2)
        .filter_map(|w| {
            build_spec(
                &ed.model,
                Mode::Distance,
                ViewKey::ThreeD,
                &[at(w[0]), at(w[1])],
            )
        })
        .collect();
    if specs.is_empty() {
        return Ok(());
    }
    save(ed, specs)
}

/// A click of a mode that measures between points.
pub fn point_click(ed: &mut Editor, picks: &mut Picks, mode: Mode, a: Anchor) -> Result<(), Error> {
    match picks.click(&ed.model, mode, ViewKey::ThreeD, a) {
        Some(spec) => save(ed, vec![spec]),
        None => Ok(()),
    }
}

/// The record of points the model evaluates to `want`, else the value shown only.
fn keep(ed: &mut Editor, kind: MeasureKind, points: &[DVec3], want: f64) -> Result<(), Error> {
    let anchors: Vec<Anchor> = points
        .iter()
        .map(|p| point_anchor(&ed.model, p.to_array(), None))
        .collect();
    let spec = MeasureSpec {
        kind,
        view: ViewKey::ThreeD,
        pins: ed.model.measure_pins(&anchors).unwrap_or_default(),
        label: String::new(),
    };
    let same = matches!(ed.model.eval_measure_spec(&spec),
        MeasureValue::Ok(v) if (v - want).abs() <= 1e-3 * want.abs().max(1.0));
    if same {
        return save(ed, vec![spec]);
    }
    show(ed, kind, &api_value(want));
    Ok(())
}

fn api_value(value: f64) -> api::Reading {
    api::Reading {
        value,
        unit: "",
        points: vec![],
        approx: false,
        overlap: false,
    }
}

/// A value that is shown only: "≈" for one read off facets, and what else it must say.
fn shown_value(ed: &Editor, kind: MeasureKind, r: &api::Reading) -> String {
    let mut text = value_text(ed, kind, MeasureValue::Ok(r.value));
    if r.approx {
        text = format!("≈ {text}");
    }
    if r.overlap {
        text = format!("{text} · {}", crate::tr("measure.overlap", &[]));
    }
    format!("{text} · {}", crate::tr("measure.not_saved", &[]))
}

fn show(ed: &mut Editor, kind: MeasureKind, r: &api::Reading) {
    let text = shown_value(ed, kind, r);
    ed.say(Severity::Info, text);
}

/// Says the coordinates of a model point and its height above level zero.
pub fn say_point(ed: &mut Editor, p: [f64; 3]) {
    let r = api::point(DVec3::from(p));
    let len = |v| crate::units::display_length(v, ed.tool.units);
    let text = format!(
        "X {} · Y {} · {} {}",
        len(p[0]),
        len(p[1]),
        len(r.value),
        crate::tr("measure.level_zero", &[])
    );
    ed.say(Severity::Info, text);
}

fn say_radius(ed: &mut Editor, surface: Option<Surface>) {
    let Some(s) = surface else {
        return refuse(ed, "measure.nothing");
    };
    match api::radius(&s.tris, s.at, s.normal) {
        Ok(r) => {
            let len = |v| crate::units::display_length(v, ed.tool.units);
            let name = crate::tr("measure.radius", &[]);
            let text = format!("{name}: R {} · Ø {}", len(r.value), len(2.0 * r.value));
            ed.say(Severity::Info, text);
        }
        Err(w) => why(ed, w),
    }
}

/// A click of a face mode: an element's own feature where there is one, else the flat face or the
/// closed body under the cursor. What cannot be measured says why.
pub fn face_click(
    ed: &mut Editor,
    picks: &mut Picks,
    mode: Mode,
    feature: Option<Anchor>,
    surface: Option<Surface>,
) -> Result<(), Error> {
    if mode == Mode::Radius {
        say_radius(ed, surface);
        return Ok(());
    }
    let Some(kind) = mode.kind() else {
        return Ok(());
    };
    if mode.arity() == 1 {
        if let Some(a) = feature {
            let spec = build_spec(&ed.model, mode, ViewKey::ThreeD, &[a]);
            let spec =
                spec.filter(|s| matches!(ed.model.eval_measure_spec(s), MeasureValue::Ok(_)));
            if let Some(spec) = spec {
                return save(ed, vec![spec]);
            }
        }
        let Some(s) = surface else {
            refuse(ed, "measure.nothing");
            return Ok(());
        };
        if mode == Mode::Volume {
            match api::volume(&s.tris) {
                Ok(r) => show(ed, kind, &r),
                Err(w) => why(ed, w),
            }
            return Ok(());
        }
        return match s.face() {
            Ok(f) => {
                let r = if mode == Mode::Area {
                    api::area(&f)
                } else {
                    api::perimeter(&f)
                };
                // one outline and no holes: the record can hold it
                let ring = if f.loops.len() == 1 {
                    r.points.as_slice()
                } else {
                    &[]
                };
                if r.approx {
                    // a saved polygon would read as exact
                    show(ed, kind, &r);
                    return Ok(());
                }
                keep(ed, kind, ring, r.value)
            }
            Err(w) => {
                why(ed, w);
                Ok(())
            }
        };
    }
    let face = surface.map(|s| s.face());
    // two features: the record follows the elements
    if let (Some(a), true) = (&feature, picks.anchors.len() == 1) {
        return point_click(ed, picks, mode, a.clone());
    }
    let Some(first) = picks.face.clone() else {
        match (feature, face) {
            (Some(a), face) => {
                picks.clear();
                picks.anchors.push(a);
                picks.face = face.and_then(Result::ok);
            }
            (None, Some(Ok(f))) => {
                picks.clear();
                picks.face = Some(f);
            }
            (None, Some(Err(w))) => why(ed, w),
            (None, None) => refuse(ed, "measure.nothing"),
        }
        return Ok(());
    };
    let second = match face {
        Some(Ok(f)) => f,
        Some(Err(w)) => {
            why(ed, w);
            return Ok(());
        }
        None => {
            refuse(ed, "measure.nothing");
            return Ok(());
        }
    };
    picks.clear();
    let read = if mode == Mode::Angle {
        api::face_angle(&first, &second)
    } else {
        api::gap(&first, &second)
    };
    match read {
        // the clear distance is kept as the distance between the two points that show it
        Ok(r) if mode == Mode::Angle => keep(ed, kind, &r.points, r.value),
        Ok(r) => keep(ed, MeasureKind::Distance, &r.points, r.value),
        Err(w) => {
            why(ed, w);
            Ok(())
        }
    }
}
