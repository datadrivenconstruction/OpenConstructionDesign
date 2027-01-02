// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawn 3D bodies of rooms and room separators. A room is a thin translucent pad over its
//! boundary with a post at its room point whose height is a fraction of the room height; the
//! full volume stays a pick-only body (`scene3d::rooms`). A separator is a low bar on its line.
//! Both are drawn only with "rooms in 3D" on: they stand for spaces, not for anything built.
//! While rooms or separators are placed, the separators show as lines all the same.

use super::pick::{bar, elev, prism, Cat, Target};
use super::scene3d::Part;
use crate::editor::structx::code_of;
use crate::editor::Editor;
use crate::interact::{Prim, Style};
use crate::tools::Kind;
use ddc_geom::v3;
use ddc_render::glam::Vec3;

const ROOM_RGB: [u8; 3] = [0x4f, 0xa3, 0x6b];
const SEP_RGB: [u8; 3] = [0xd9, 0x5f, 0x3b];
/// Thickness of the pad and half width of the post, m.
const PAD: f64 = 0.01;
const POST: f64 = 0.06;
/// The post never grows past this, m.
const POST_MAX: f64 = 0.6;

/// A see-through body that stands for a space, not for glass: no part of a ghosted building.
pub(super) fn volume_tag(rgb: [u8; 3]) -> u32 {
    ddc_render::renderer::with_cat(ddc_render::tag_rgb(rgb, true), crate::view3d::focus::CAT_VOLUME)
}

pub(super) fn pads(ed: &Editor, level: i64) -> Vec<Part> {
    if level != ed.level || !ed.rooms3d_pref {
        return vec![];
    }
    let m = &ed.model;
    let mut out = vec![];
    for r in &ed.rooms {
        let (at, h): ((f64, f64), f64) = m
            .sql()
            .query_row("SELECT px,py,height FROM room WHERE id=?1", [r.id], |x| {
                Ok(((x.get(0)?, x.get(1)?), x.get(2)?))
            })
            .unwrap_or(((0.0, 0.0), 2.7));
        let rings: Vec<Vec<(f64, f64)>> = r
            .rings
            .iter()
            .map(|ring| ring.iter().map(|p| (p.x, p.y)).collect())
            .collect();
        let mut p = Part::new(
            Target::new(Cat::Room, r.id),
            volume_tag(ROOM_RGB),
        );
        if let Some(mesh) = prism(&rings, PAD, PAD) {
            p.push(&mesh, ed.plan_origin);
        }
        let post = vec![vec![
            (at.0 - POST, at.1 - POST),
            (at.0 + POST, at.1 - POST),
            (at.0 + POST, at.1 + POST),
            (at.0 - POST, at.1 + POST),
        ]];
        if let Some(mesh) = prism(&post, 0.0, (h * 0.2).min(POST_MAX)) {
            p.push(&mesh, ed.plan_origin);
        }
        if !p.is_empty() {
            out.push(p);
        }
    }
    out
}

pub(super) fn seps(ed: &Editor, level: i64) -> Vec<Part> {
    let Some(code) = code_of("room_sep").filter(|_| ed.rooms3d_pref) else {
        return vec![];
    };
    let m = &ed.model;
    let z = (elev(m, level) - ed.elevation) as f32 + 0.05;
    let mut out = vec![];
    for (id, s) in m.room_seps(level).unwrap_or_default() {
        let a = ed.plan_origin.at(s.a.0, s.a.1, z);
        let b = ed.plan_origin.at(s.b.0, s.b.1, z);
        let (pos, tris) = bar(a, b, 0.06, 0.1, Vec3::Z);
        let mut p = Part::new(
            Target::new(Cat::Ext(code), id),
            volume_tag(SEP_RGB),
        );
        p.pos = pos;
        p.tris = tris;
        out.push(p);
    }
    out
}

pub(super) const SEP_LINE: egui::Color32 = egui::Color32::from_rgb(SEP_RGB[0], SEP_RGB[1], SEP_RGB[2]);

/// Separators of the active level as lines over the picture while rooms or separators are being
/// placed; empty when their bodies stand in the scene already.
pub(super) fn sep_lines(ed: &Editor) -> Vec<Prim> {
    let armed = ed.model_tool().is_some_and(|a| matches!(a.kind, Kind::Room | Kind::RoomSep));
    if !armed || ed.rooms3d_pref {
        return vec![];
    }
    let z = elev(&ed.model, ed.level);
    let line = |s: ddc_model::SepSpec| {
        let pts = [s.a, s.b].map(|p| v3(p.0, p.1, z)).to_vec();
        Prim::Polyline { pts, closed: false, style: Style::Line }
    };
    ed.model.room_seps(ed.level).unwrap_or_default().into_iter().map(|(_, s)| line(s)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{LayerSpec, RoomSpec, WallSpec};

    fn boxed_room() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.level;
        let wt = ed
            .model
            .add_wall_type("W", &[LayerSpec { material: "B".into(), thickness: 0.2 }])
            .unwrap();
        let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let walls: Vec<WallSpec> = (0..4)
            .map(|k| WallSpec {
                a: c[k],
                b: c[(k + 1) % 4],
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: Some(0.0),
            })
            .collect();
        ed.model.add_walls(&walls).unwrap();
        let room = RoomSpec { level: lv, name: "R".into(), number: "1".into(), point: (3.0, 2.0), height: 2.7 };
        ed.model.add_room(&room).unwrap();
        ed.reload().unwrap();
        ed
    }

    #[test]
    fn room_pads_are_off_in_3d_until_asked() {
        let mut ed = boxed_room();
        assert!(!ed.rooms.is_empty());
        assert!(pads(&ed, ed.level).is_empty(), "off by default");
        ed.rooms3d_pref = true;
        assert_eq!(pads(&ed, ed.level).len(), ed.rooms.len());
    }

    #[test]
    fn room_separators_are_off_in_3d_until_asked() {
        let mut ed = boxed_room();
        let level = ed.level;
        ed.model.add_room_sep(&ddc_model::SepSpec { level, a: (4.0, 0.0), b: (4.0, 4.0) }).unwrap();
        ed.reload().unwrap();
        assert!(seps(&ed, level).is_empty(), "off by default");
        ed.rooms3d_pref = true;
        assert_eq!(seps(&ed, level).len(), 1);
    }

    #[test]
    fn rooms_in_3d_switches_the_view_without_a_model_edit() {
        let mut ed = boxed_room();
        let level = ed.level;
        ed.model.add_room_sep(&ddc_model::SepSpec { level, a: (4.0, 0.0), b: (4.0, 4.0) }).unwrap();
        ed.reload().unwrap();
        let mut cache = super::super::scene3d::Cache::default();
        let mut count = |ed: &mut Editor, on: bool| {
            ed.rooms3d_pref = on;
            let (scene, _) = super::super::scene3d::compose_with(ed, &mut cache);
            let drawn = |rgb| scene.meshes.iter().filter(|m| m.tag == volume_tag(rgb)).count();
            (drawn(ROOM_RGB) > 0, drawn(SEP_RGB) > 0)
        };
        assert_eq!(count(&mut ed, false), (false, false));
        assert_eq!(count(&mut ed, true), (true, true));
        assert_eq!(count(&mut ed, false), (false, false));
    }

    /// A room with a separator across it and a shaft: the drawn bodies that stand for a space.
    fn volumes() -> Vec<Part> {
        let mut ed = boxed_room();
        ed.rooms3d_pref = true;
        let level = ed.level;
        ed.model.add_room_sep(&ddc_model::SepSpec { level, a: (4.0, 0.0), b: (4.0, 4.0) }).unwrap();
        let top = ed.model.add_level("Top", 3.0).unwrap();
        ed.model
            .add_shaft(&ddc_model::ShaftSpec {
                level: ed.level,
                top_level: top,
                base_offset: 0.0,
                top_offset: 0.0,
                ring: vec![(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0)],
            })
            .unwrap();
        ed.reload().unwrap();
        let shafts = super::super::zone_shaft3d::shafts(&ed, ed.level);
        assert_eq!(shafts.len(), 1);
        let seps = seps(&ed, ed.level);
        assert!(!seps.is_empty());
        let mut out = pads(&ed, ed.level);
        assert!(!out.is_empty());
        out.extend(seps);
        out.extend(shafts);
        out
    }

    #[test]
    fn hiding_other_leaves_room_and_shaft_volumes() {
        use crate::view3d::{focus, scene::cat_index, CatRule, Nav, TempCats};
        let all = volumes();
        let hidden = |set: &dyn Fn(&mut Nav)| {
            let mut v = crate::viewport::Viewport::new();
            set(&mut v.nav);
            let t = v.nav.coverage_table();
            assert!(t[cat_index("other") as usize] < 1.0);
            for p in &all {
                let cat = (p.tag >> 24) & 15;
                assert_eq!(cat, u32::from(focus::CAT_VOLUME), "{:?}", p.target);
                assert_eq!(t[cat as usize], 1.0, "{:?}", p.target);
            }
        };
        hidden(&|n: &mut Nav| drop(n.rules.insert("other".into(), CatRule { visible: false, transparency: 0 })));
        hidden(&|n: &mut Nav| drop(n.rules.insert("other".into(), CatRule { visible: true, transparency: 50 })));
        hidden(&|n: &mut Nav| n.temp = Some(TempCats::Hide(["other".to_string()].into())));
        hidden(&|n: &mut Nav| n.temp = Some(TempCats::Isolate(["wall".to_string()].into())));
        assert_eq!(crate::view3d::scene::cat_name(focus::CAT_VOLUME), None);
    }

    #[test]
    fn room_and_shaft_volumes_stay_out_of_the_services_view() {
        use crate::view3d::focus;
        let all = volumes();
        let mut v = crate::viewport::Viewport::new();
        let plain = v.nav.coverage_table();
        focus::enter(&mut v, focus::services());
        let t = v.nav.coverage_table();
        for p in &all {
            assert!(ddc_render::scene::is_translucent(p.tag));
            let cat = ((p.tag >> 24) & 15) as usize;
            assert_eq!((plain[cat], t[cat]), (1.0, 0.0), "{:?}", p.target);
        }
    }

    fn drawn(ed: &Editor) -> Vec<(i64, Vec<[i64; 3]>)> {
        pads(ed, ed.level)
            .into_iter()
            .map(|p| {
                let mm = |v: &Vec3| v.to_array().map(|c| (c * 1000.0).round() as i64);
                (p.target.id, p.pos.iter().map(mm).collect())
            })
            .collect()
    }

    #[test]
    fn shown_rooms_follow_every_transform_in_3d() {
        use ddc_model::{Spacing, Target as T};
        type Act = fn(&mut ddc_model::Model, &[T]);
        let acts: [(&str, Act); 5] = [
            ("move", |m, t| m.move_elements(t, (0.5, 0.25)).unwrap()),
            ("copy", |m, t| drop(m.copy_elements(t, &[(0.5, 0.25)]).unwrap())),
            ("rotate", |m, t| drop(m.rotate_elements(t, (2.0, 2.0), 0.5, false).unwrap())),
            ("mirror", |m, t| drop(m.mirror_elements(t, (2.5, 0.0), (2.5, 1.0), false).unwrap())),
            ("array", |m, t| drop(m.array_linear(t, 3, Spacing::Step((0.5, 0.25))).unwrap())),
        ];
        for (name, act) in acts {
            let mut ed = boxed_room();
            ed.rooms3d_pref = true;
            let before = drawn(&ed);
            let id = ed.rooms[0].id;
            act(&mut ed.model, &[T::Room(id)]);
            ed.reload().unwrap();
            assert_ne!(drawn(&ed), before, "{name} left 3D as it was");
            ed.model.undo().unwrap();
            ed.reload().unwrap();
            assert_eq!(drawn(&ed), before, "{name}: one undo");
        }
    }

    #[test]
    fn a_hidden_room_still_has_an_outline_to_select_in_3d() {
        let ed = boxed_room();
        assert!(pads(&ed, ed.level).is_empty());
        let id = ed.rooms[0].id;
        let bodies = super::super::scene3d::parts(&ed, ed.level, false, true);
        let (body, _) = bodies
            .iter()
            .find(|(p, _)| p.target == Target::new(Cat::Room, id))
            .expect("a pick body");
        let tris: Vec<[Vec3; 3]> = body
            .tris
            .iter()
            .map(|t| t.map(|i| body.pos[i as usize]))
            .collect();
        assert!(!super::super::pick::feature_edges(&tris).edges.is_empty());
    }
}
