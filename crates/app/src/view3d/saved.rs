// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Saved 3D views: viewport state ↔ the model's `View3dSpec` (camera, section box,
//! fill, style, hidden elements, category rules, level view). Coordinates in the spec are
//! model coordinates (z from the project zero); in the scene z is measured from the current level elevation.

use super::{Action, CatRule, Nav, ONCE_OTHER};
use crate::editor::{OpFn, Sel};
use crate::shell::EditorApp;
use ddc_model::{CategoryRule, View3dCamera, View3dSpec};
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, OrbitCamera, VisualStyle};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Pick element → (kind, id) for the view spec.
pub fn sel_key(s: Sel) -> Option<(String, i64)> {
    Some(match s {
        Sel::Wall(id) => ("wall".into(), id),
        Sel::Opening(id) => ("opening".into(), id),
        Sel::Curtain(id) => ("curtain".into(), id),
        Sel::Panel(id, k) => (format!("panel.{k}"), id),
        Sel::Slab(id) => ("slab".into(), id),
        Sel::Room(id) => ("room".into(), id),
        Sel::Mep(id) => ("mep".into(), id),
        Sel::Comp(id) => ("comp".into(), id),
        Sel::Body(k, id) => (k.table().into(), id),
        Sel::Mass(id) => ("mass".into(), id),
        // by name: a kind added to the lists later must not move what a view hides
        Sel::Ext(code, id) => match crate::editor::structx::kind_of(code) {
            Some(name) => (format!("ext.{name}"), id),
            None => (format!("ext.{code}"), id),
        },
        #[allow(unreachable_patterns)]
        _ => return None,
    })
}

pub fn sel_from_key(kind: &str, id: i64) -> Option<Sel> {
    Some(match kind {
        "wall" => Sel::Wall(id),
        "opening" => Sel::Opening(id),
        "curtain" => Sel::Curtain(id),
        "slab" => Sel::Slab(id),
        "room" => Sel::Room(id),
        "mep" => Sel::Mep(id),
        "comp" => Sel::Comp(id),
        "mass" => Sel::Mass(id),
        k => match (crate::editor::bodies::BodyKind::from_table(k), k.strip_prefix("ext.")) {
            (Some(b), _) => Sel::Body(b, id),
            (None, Some(name)) => Sel::Ext(crate::editor::structx::code_of(name).or_else(|| name.parse().ok())?, id),
            (None, None) => Sel::Panel(id, k.strip_prefix("panel.")?.parse().ok()?),
        },
    })
}

/// View spec from camera and navigation state; `elevation` is the scene's level elevation.
pub fn spec_of(
    name: &str,
    cam: &OrbitCamera,
    section: Option<Aabb>,
    nav: &Nav,
    hidden: impl IntoIterator<Item = Sel>,
    elevation: f64,
) -> View3dSpec {
    let lift = |v: Vec3| [v.x as f64, v.y as f64, v.z as f64 + elevation];
    let mut hidden: Vec<(String, i64)> = hidden.into_iter().filter_map(sel_key).collect();
    hidden.sort();
    hidden.dedup();
    View3dSpec {
        name: name.to_string(),
        camera: View3dCamera {
            target: lift(cam.target),
            yaw: cam.yaw as f64,
            pitch: cam.pitch as f64,
            distance: cam.distance as f64,
            fov_y: cam.fov_y as f64,
            ortho: cam.ortho,
        },
        section_box: section.map(|b| (lift(b.min), lift(b.max))),
        plane: None,
        turn: 0.0,
        cut: None,
        caps: nav.caps,
        style: nav.style.key().to_string(),
        hidden,
        categories: nav
            .rules
            .iter()
            .filter(|(_, r)| **r != CatRule::default())
            .map(|(c, r)| CategoryRule {
                category: c.clone(),
                visible: r.visible,
                transparency: r.transparency,
            })
            .chain(shown_beside_other(nav))
            .collect(),
        level: nav.level_view,
        focus: super::focus::to_saved(nav, section, elevation),
    }
}

/// Roofs, stairs and structure without a rule while "other" has one: written out, since a view
/// that does not name them is one from before and has them under "other".
fn shown_beside_other(nav: &Nav) -> impl Iterator<Item = CategoryRule> + '_ {
    let plain = move |c: &str| nav.rules.get(c).is_none_or(|r| *r == CatRule::default());
    ONCE_OTHER.into_iter().filter(move |c| plain(c) && !plain("other")).map(|c| CategoryRule {
        category: c.into(),
        visible: true,
        transparency: 0,
    })
}

/// Apply a spec to the camera and navigation (z relative to `elevation`); returns the view's hidden
/// elements (held by `Nav::view_hidden`; the plan's set is not changed).
pub fn apply_spec(
    s: &View3dSpec,
    cam: &mut OrbitCamera,
    section: &mut Option<Aabb>,
    nav: &mut Nav,
    elevation: f64,
) -> Vec<Sel> {
    let drop = |v: [f64; 3]| Vec3::new(v[0] as f32, v[1] as f32, (v[2] - elevation) as f32);
    let c = &s.camera;
    nav.anim = None;
    nav.walk = None;
    cam.target = drop(c.target);
    cam.yaw = c.yaw as f32;
    cam.pitch = (c.pitch as f32).clamp(-ddc_render::nav::PITCH_TOP, ddc_render::nav::PITCH_TOP);
    cam.distance = (c.distance as f32).max(1e-3);
    cam.fov_y = c.fov_y as f32;
    cam.ortho = c.ortho;
    *section = s.section_box.map(|(a, b)| Aabb {
        min: drop(a),
        max: drop(b),
    });
    if let Some(b) = section {
        cam.scene_radius = cam.scene_radius.max((b.max - b.min).length() * 0.5);
    }
    nav.caps = s.caps;
    nav.style = VisualStyle::parse(&s.style).unwrap_or_default();
    nav.rules = s
        .categories
        .iter()
        .map(|r| {
            (
                r.category.clone(),
                CatRule {
                    visible: r.visible,
                    transparency: r.transparency.min(100),
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    if let Some(other) = nav.rules.get("other").copied() {
        for c in ONCE_OTHER {
            nav.rules.entry(c.into()).or_insert(other);
        }
    }
    (nav.temp, nav.focus) = match &s.focus {
        Some(f) => {
            let (temp, before) = super::focus::from_saved(f, *section, elevation);
            (Some(temp), Some(before))
        }
        None => (None, None),
    };
    nav.level_view = s.level;
    s.hidden
        .iter()
        .filter_map(|(k, id)| sel_from_key(k, *id))
        .collect()
}

/// `s` with its plan positions moved by `d`: a kept view is in model coordinates, the camera
/// and the cuts in those of the scene.
fn moved(mut s: View3dSpec, d: [f64; 2]) -> View3dSpec {
    let by = |p: &mut [f64; 3]| (p[0], p[1]) = (p[0] + d[0], p[1] + d[1]);
    by(&mut s.camera.target);
    let before = s.focus.as_mut().and_then(|f| f.before.as_mut()).and_then(|b| b.section_box.as_mut());
    for b in s.section_box.as_mut().into_iter().chain(before) {
        by(&mut b.0);
        by(&mut b.1);
    }
    if let Some(c) = &mut s.cut {
        by(&mut c.at);
    }
    s
}

/// The view as it is now, under `name`.
pub(super) fn current_spec(a: &EditorApp, name: &str) -> View3dSpec {
    let mut s = spec_of(
        name,
        &a.view.camera,
        a.view.section_box,
        &a.view.nav,
        shown_hidden(a),
        a.ed.elevation,
    );
    s.plane = super::section_plane::active(&a.view).map(|f| (f.axis, f.hi));
    s.turn = f64::from(a.view.turn);
    s.cut = a.view.free.map(|p| {
        let v = |v: Vec3| [f64::from(v.x), f64::from(v.y), f64::from(v.z)];
        let mut at = v(p.at);
        at[2] += a.ed.elevation;
        ddc_model::View3dCut {
            normal: v(p.n),
            at,
            offset: f64::from(p.offset),
        }
    });
    moved(s, [a.ed.plan_origin.x, a.ed.plan_origin.y])
}

/// A model edit as a single editor undo step.
fn op(
    f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static,
) -> OpFn {
    OpFn(Arc::new(f))
}

fn msg(a: &mut EditorApp, key: &str) {
    a.ed.status = Some(a.sh.cat.t(key));
}

/// What is hidden in 3D now: the open view's set and the plan's shared set (what you see is
/// what gets saved).
fn shown_hidden(a: &EditorApp) -> Vec<Sel> {
    let v = &a.view.nav.view_hidden;
    v.iter()
        .copied()
        .chain(
            a.plan
                .b
                .vis
                .hidden
                .iter()
                .copied()
                .filter(|s| !v.contains(s)),
        )
        .chain(
            a.ed
                .model
                .view_hidden(ddc_model::ViewKey::ThreeD)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(t, id)| crate::isolate::sel_of_row(&t, id))
                .filter(|s| !v.contains(s)),
        )
        .collect()
}

/// Saved-view action (from the overlay or a command).
pub fn apply(a: &mut EditorApp, act: Action) {
    match act {
        Action::Save(name) => {
            let s = current_spec(a, &name);
            match a.ed.run_op(op(move |m| m.add_view3d(&s).map(|_| ()))) {
                Ok(()) => {
                    a.view.nav.current =
                        a.ed.model
                            .view3ds()
                            .ok()
                            .and_then(|v| v.last().map(|x| x.0));
                    msg(a, "v3d.msg.saved");
                }
                Err(err) => a.ed.status = Some(crate::said(&err)),
            }
        }
        Action::Overwrite(id) => {
            let name = a
                .view
                .nav
                .saved
                .iter()
                .find(|v| v.0 == id)
                .map(|v| v.1.clone())
                .unwrap_or_default();
            let s = current_spec(a, &name);
            match a.ed.run_op(op(move |m| m.update_view3d(id, &s))) {
                Ok(()) => {
                    a.view.nav.current = Some(id);
                    msg(a, "v3d.msg.saved");
                }
                Err(err) => a.ed.status = Some(crate::said(&err)),
            }
        }
        Action::Rename(id, name) => {
            let r = a.ed.run_op(op(move |m| {
                let mut s = m.view3d(id)?;
                if s.name == name {
                    return Ok(());
                }
                s.name = name.clone();
                m.update_view3d(id, &s)
            }));
            if let Err(err) = r {
                a.ed.status = Some(crate::said(&err));
            }
        }
        Action::Delete(id) => match a.ed.run_op(op(move |m| m.delete_view3d(id))) {
            Ok(()) => {
                let name = a
                    .view
                    .nav
                    .saved
                    .iter()
                    .find(|(v, _)| *v == id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_default();
                if a.view.nav.current == Some(id) {
                    a.view.nav.current = None;
                    a.view.nav.set_view_hidden(Default::default());
                }
                a.ed.status = Some(a.sh.cat.tf("v3d.msg.deleted_named", &[("name", &name)]));
                a.ed.offer_undo();
            }
            Err(err) => a.ed.status = Some(crate::said(&err)),
        },
        Action::Restore(id) => {
            let Ok(s) = a.ed.model.view3d(id) else {
                return;
            };
            if let Some((l, _)) = s.level {
                a.ed.set_level(l);
            }
            // the level change is already accounted for: the scene shift in `sync` is not repeated
            let e = a.ed.elevation;
            let was = a.view.nav.elevation.replace(e);
            if let Some(old) = was {
                a.view.nav.lower_places((e - old) as f32);
            }
            // moved in f64, before the cast to the scene
            let s = moved(s, [-a.ed.plan_origin.x, -a.ed.plan_origin.y]);
            let hidden = apply_spec(
                &s,
                &mut a.view.camera,
                &mut a.view.section_box,
                &mut a.view.nav,
                e,
            );
            a.view.section_plane =
                s.plane
                    .zip(a.view.section_box)
                    .map(|((axis, hi), frame)| super::section_plane::Cut {
                        face: super::boxdrag::Face { axis, hi },
                        frame,
                        saved: None,
                        saved_turn: 0.0,
                    });
            a.view.turn = s.turn as f32;
            a.view.free = s.cut.map(|c| {
                let v = |v: [f64; 3]| Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32);
                let mut p = super::free_plane::FreePlane {
                    n: v(c.normal).normalize_or(Vec3::Z),
                    at: v(c.at),
                    offset: c.offset as f32,
                };
                p.lower(e as f32);
                p
            });
            a.view.boxed.clear();
            a.view.forget_box();
            // an element isolated or hidden for a moment is no part of the opened view
            a.plan.b.vis.reset();
            // the view's own set: what is hidden on the plan is neither lost nor replaced
            a.view.nav.set_view_hidden(hidden.into_iter().collect());
            a.view.nav.current = Some(id);
            a.view.keep_camera();
            a.show_3d();
            msg(a, "v3d.msg.restored");
        }
    }
}
