// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::saved::{apply_spec, sel_from_key, sel_key, spec_of};
use super::scene::{build, cat_index, fp, on_screen, tag_category, Deco};
use super::*;
use crate::editor::Editor;
use ddc_render::glam::{Mat4, Vec3};
use ddc_render::style::is_cap;
use ddc_render::{Inst, Instanced, Scene, SceneMesh};
use std::sync::Arc;

fn cube(element: u32, tag: u32, min: [f32; 3], max: [f32; 3]) -> SceneMesh {
    let positions: Vec<[f32; 3]> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { min[0] } else { max[0] },
                if i & 2 == 0 { min[1] } else { max[1] },
                if i & 4 == 0 { min[2] } else { max[2] },
            ]
        })
        .collect();
    let q = |a, b, c, d| [[a, b, c], [a, c, d]];
    let triangles = [
        q(0, 2, 3, 1),
        q(4, 5, 7, 6),
        q(0, 1, 5, 4),
        q(2, 6, 7, 3),
        q(0, 4, 6, 2),
        q(1, 3, 7, 5),
    ]
    .concat();
    SceneMesh {
        element,
        tag,
        positions,
        triangles,
    }
}

fn aabb(min: [f32; 3], max: [f32; 3]) -> Aabb {
    Aabb {
        min: Vec3::from(min),
        max: Vec3::from(max),
    }
}

#[test]
fn category_rules_and_temporary_modes() {
    let mut n = Nav::default();
    assert!(CATS
        .iter()
        .all(|c| n.cat_visible(c) && n.cat_transparency(c) == 0));
    n.rules.insert(
        "floor".into(),
        CatRule {
            visible: false,
            transparency: 0,
        },
    );
    n.rules.insert(
        "wall".into(),
        CatRule {
            visible: true,
            transparency: 40,
        },
    );
    assert!(!n.cat_visible("floor") && n.cat_visible("wall"));
    assert_eq!(n.cat_transparency("wall"), 40);
    n.temp = Some(TempCats::Hide(["door".to_string()].into()));
    assert!(!n.cat_visible("door") && n.cat_visible("window"));
    n.temp = Some(TempCats::Isolate(
        ["wall".to_string(), "floor".to_string()].into(),
    ));
    assert!(n.cat_visible("wall") && !n.cat_visible("door"));
    // the view rule overrides isolation
    assert!(!n.cat_visible("floor"));
    // uniform coverage table: hidden — 0, 40 % transparency — 0.6, outside the rules — 1
    let t = n.coverage_table();
    assert_eq!(t[0], 1.0);
    assert_eq!(t[cat_index("floor") as usize], 0.0);
    assert_eq!(t[cat_index("door") as usize], 0.0);
    assert!((t[cat_index("wall") as usize] - 0.6).abs() < 1e-6);
    n.temp = None;
    assert_eq!(n.coverage_table()[cat_index("door") as usize], 1.0);
}

#[test]
fn style_turns_effects_off() {
    let mut n = Nav::default();
    assert_eq!(n.quality(Quality::High), Quality::High);
    for s in [
        VisualStyle::Consistent,
        VisualStyle::HiddenLine,
        VisualStyle::Wireframe,
    ] {
        n.style = s;
        assert_eq!(n.quality(Quality::High), Quality::Off);
    }
}

#[test]
fn extents_clip_to_section_box() {
    let b = aabb([0.0; 3], [10.0, 10.0, 6.0]);
    let s = aabb([2.0, -5.0, 1.0], [4.0, 20.0, 3.0]);
    let e = Nav::extents(Some(b), Some(s)).unwrap();
    assert_eq!(e, aabb([2.0, 0.0, 1.0], [4.0, 10.0, 3.0]));
    assert_eq!(Nav::extents(Some(b), None), Some(b));
    assert_eq!(Nav::extents(None, Some(s)), Some(s));
    // box outside the model — fit the box itself
    let far = aabb([50.0; 3], [60.0; 3]);
    assert_eq!(Nav::extents(Some(b), Some(far)), Some(far));
}

#[test]
fn level_box_cuts_above_level() {
    let b = aabb([-2.0, -1.0, -6.0], [12.0, 8.0, 9.0]);
    let l = level_box(b, LEVEL_CUT);
    assert!((l.max.z - LEVEL_CUT as f32).abs() < 1e-6);
    assert!((l.min.z + LEVEL_BELOW as f32).abs() < 1e-6);
    assert!(l.min.x < b.min.x && l.max.y > b.max.y);
    assert!(level_box(b, 0.0).max.z > 0.0);
}

#[test]
fn tag_categories() {
    assert_eq!(tag_category(0), "wall");
    assert_eq!(tag_category(ddc_render::TAG_DOOR), "door");
    assert_eq!(tag_category(ddc_render::TAG_WINDOW), "window");
    assert_eq!(tag_category(ddc_render::TAG_PANEL), "curtain");
    assert_eq!(tag_category(ddc_render::TAG_SLAB), "floor");
    assert_eq!(tag_category(0x4000_0000 | 0x12_3456), "mep");
    assert_eq!(tag_category(0x8000_0000), "other");
    // the category number in the tag does not change the category
    let t = ddc_render::renderer::with_cat(ddc_render::TAG_SLAB, 7);
    assert_eq!(tag_category(t), "floor");
    assert!(CATS.iter().all(|c| (1..16).contains(&cat_index(c))));
    assert_eq!(cat_index("nope"), 0);
}

#[test]
fn roofs_stairs_and_structure_have_rows_and_numbers_of_their_own() {
    use crate::editor::bodies::BodyKind;
    use crate::editor::structx::sel;
    let ed = Editor::new_in_memory().unwrap();
    for (s, cat) in [
        (sel("roof", 1).unwrap(), "roof"),
        (sel("stair", 1).unwrap(), "stair"),
        (Sel::Body(BodyKind::Column, 1), "structure"),
        (Sel::Body(BodyKind::Beam, 1), "structure"),
        (sel("footing", 1).unwrap(), "structure"),
        (sel("railing", 1).unwrap(), "other"),
        (Sel::Body(BodyKind::Ceiling, 1), "other"),
    ] {
        assert!(CATS.contains(&cat));
        assert_eq!(sel_category(&ed, s), cat, "{s:?}");
    }
    let mut numbers: Vec<u8> = CATS.iter().map(|c| cat_index(c)).collect();
    assert!(CATS.iter().all(|c| super::scene::cat_name(cat_index(c)) == Some(*c)));
    numbers.extend([focus::CAT_EQUIPMENT, focus::CAT_SMALL, focus::CAT_VOLUME]);
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), CATS.len() + 3, "no number twice");
}

/// A view saved when roofs were "other" keeps them hidden with it; one saved now tells them apart.
#[test]
fn an_older_view_that_hid_the_other_things_hides_its_roofs_too() {
    let off = CatRule { visible: false, transparency: 0 };
    let mut n = Nav::default();
    n.rules.insert("other".into(), off);
    let (mut cam, mut bx) = (OrbitCamera::default(), None);
    let new = spec_of("v", &cam, None, &n, [], 0.0);
    let mut old = new.clone();
    old.categories.retain(|r| r.category == "other");
    let mut back = Nav::default();
    apply_spec(&old, &mut cam, &mut bx, &mut back, 0.0);
    assert!(ONCE_OTHER.iter().all(|c| !back.cat_visible(c)) && back.cat_visible("floor"));
    apply_spec(&new, &mut cam, &mut bx, &mut back, 0.0);
    assert!(ONCE_OTHER.iter().all(|c| back.cat_visible(c)) && !back.cat_visible("other"));
    assert_eq!(spec_of("v", &cam, None, &back, [], 0.0).categories, new.categories);
}

#[test]
fn mep_and_components_have_categories() {
    let ed = Editor::new_in_memory().unwrap();
    assert_eq!(sel_category(&ed, Sel::Mep(1)), "mep");
    assert_eq!(sel_category(&ed, Sel::Comp(1)), "other");
}

#[test]
fn sel_keys_roundtrip() {
    for s in [
        Sel::Wall(3),
        Sel::Opening(4),
        Sel::Curtain(5),
        Sel::Panel(6, 11),
        Sel::Slab(7),
        Sel::Room(8),
        Sel::Mep(9),
        Sel::Comp(10),
    ] {
        let (k, id) = sel_key(s).unwrap();
        assert_eq!(sel_from_key(&k, id), Some(s));
    }
    assert_eq!(sel_from_key("nope", 1), None);
    assert_eq!(sel_from_key("panel.x", 1), None);
}

/// The model lets a saved view go of deleted elements: it must find the row the view means.
#[test]
fn the_model_knows_the_table_of_every_kind_a_view_hides() {
    use crate::editor::structx::{CORE_BASE, CORE_KINDS, STRUCT_BASE};
    use crate::scene_ids::{EXT_FREEFORM, EXT_REBAR, EXT_SOLID, EXT_TOPO};
    let plain = [Sel::Wall(7), Sel::Opening(7), Sel::Curtain(7), Sel::Slab(7), Sel::Room(7), Sel::Mep(7), Sel::Comp(7), Sel::Mass(7)];
    let codes = [EXT_SOLID, EXT_REBAR, EXT_TOPO, EXT_FREEFORM].into_iter();
    let codes = codes.chain((0..ddc_model::STRUCT_KINDS.len() as u16).map(|i| STRUCT_BASE + i));
    let codes = codes.chain((0..CORE_KINDS.len() as u16).map(|i| CORE_BASE + i));
    for (s, old) in plain.into_iter().map(|s| (s, None)).chain(codes.map(|c| (Sel::Ext(c, 7), Some(format!("ext.{c}"))))) {
        let want = crate::isolate::row_of(s).unwrap();
        for kind in old.into_iter().chain(sel_key(s).map(|k| k.0)) {
            assert_eq!(ddc_model::view3d_hidden_row(&kind, 7), Some((want.0.as_str(), 7)), "{kind}");
        }
    }
    let panel = sel_key(Sel::Panel(7, 2)).unwrap();
    assert_eq!(ddc_model::view3d_hidden_row(&panel.0, 7), Some(("curtain_wall", 7)));
}

/// A view holds the kind's name: its place in the kind lists moves when a kind is added.
#[test]
fn a_saved_view_names_the_kind_of_a_structural_element() {
    use crate::editor::structx::{code_of, CORE_BASE, STRUCT_BASE};
    let kind = ddc_model::STRUCT_KINDS[1];
    for name in [kind, "roof", "ref_plane"] {
        let s = Sel::Ext(code_of(name).unwrap(), 7);
        assert_eq!(sel_key(s), Some((format!("ext.{name}"), 7)));
        assert_eq!(sel_from_key(&format!("ext.{name}"), 7), Some(s));
    }
    // views saved before hold the number
    for c in [STRUCT_BASE + 1, CORE_BASE + 3] {
        assert_eq!(sel_from_key(&format!("ext.{c}"), 7), Some(Sel::Ext(c, 7)));
    }
    // a code outside the lists has no name
    let other = Sel::Ext(crate::scene_ids::EXT_FITTING, 7);
    let (k, id) = sel_key(other).unwrap();
    assert_eq!(sel_from_key(&k, id), Some(other));
    assert_eq!(sel_from_key("ext.no_such_kind", 7), None);
}

#[test]
fn saved_view_state_roundtrip_across_levels() {
    let mut cam = OrbitCamera {
        target: Vec3::new(3.0, -2.0, 1.5),
        yaw: 0.7,
        pitch: -0.2,
        distance: 25.0,
        ortho: true,
        ..Default::default()
    };
    cam.fov_y = 0.9;
    let mut n = Nav {
        style: VisualStyle::XRay,
        caps: false,
        level_view: Some((4, 1.5)),
        ..Default::default()
    };
    n.rules.insert(
        "mep".into(),
        CatRule {
            visible: true,
            transparency: 70,
        },
    );
    n.rules.insert("door".into(), CatRule::default()); // default — not saved
    let bx = aabb([-1.0, -1.0, -0.3], [5.0, 4.0, 1.5]);
    let elev = 3.0;
    let s = spec_of(
        "v",
        &cam,
        Some(bx),
        &n,
        [Sel::Wall(9), Sel::Panel(2, 1)],
        elev,
    );
    assert_eq!(s.categories.len(), 1);
    assert!((s.camera.target[2] - 4.5).abs() < 1e-6);
    assert!((s.section_box.unwrap().0[2] - 2.7).abs() < 1e-6);
    // the model stores JSON: the same view after parsing
    let s = ddc_model::View3dSpec::from_json("v", &s.to_json()).unwrap();

    // open at a level with elevation 0: scene z = model elevation
    let (mut c2, mut b2, mut n2) = (OrbitCamera::default(), None, Nav::default());
    let hidden = apply_spec(&s, &mut c2, &mut b2, &mut n2, 0.0);
    assert!((c2.target - Vec3::new(3.0, -2.0, 4.5)).length() < 1e-5);
    assert!((c2.yaw - 0.7).abs() < 1e-6 && (c2.pitch + 0.2).abs() < 1e-6);
    assert!(c2.ortho && (c2.distance - 25.0).abs() < 1e-4 && (c2.fov_y - 0.9).abs() < 1e-6);
    let b2 = b2.unwrap();
    assert!((b2.min.z - 2.7).abs() < 1e-5 && (b2.max.z - 4.5).abs() < 1e-5);
    assert_eq!(n2.style, VisualStyle::XRay);
    assert!(!n2.caps);
    assert_eq!(n2.level_view, Some((4, 1.5)));
    assert_eq!(n2.cat_transparency("mep"), 70);
    assert_eq!(hidden.len(), 2);
    assert!(hidden.contains(&Sel::Panel(2, 1)) && hidden.contains(&Sel::Wall(9)));

    // at the original level — the original scene coordinates
    let (mut c3, mut b3, mut n3) = (OrbitCamera::default(), None, Nav::default());
    apply_spec(&s, &mut c3, &mut b3, &mut n3, elev);
    assert!((c3.target - cam.target).length() < 1e-5);
    let b3 = b3.unwrap();
    assert!((b3.min - bx.min).length() < 1e-5 && (b3.max - bx.max).length() < 1e-5);
}

#[test]
fn a_scene_of_instances_only_reaches_the_view_and_can_be_unloaded() {
    let ed = Editor::new_in_memory().unwrap();
    let group = Instanced::new(
        1,
        Arc::new(cube(u32::MAX, 0, [0.0; 3], [1.0; 3])),
        vec![Inst {
            m: Mat4::IDENTITY,
            element: 5,
        }],
    );
    let full = Scene::shared(vec![]).with_instanced(vec![group]);
    let empty = Scene::shared(vec![]);
    assert_ne!(fp(&full), fp(&empty), "no flat meshes in either");
    assert_ne!(
        fp(&Scene::shared(vec![])),
        fp(&empty),
        "two empty builds are two builds"
    );
    let mut d = Deco::default();
    assert_ne!(
        Some(fp(&Scene::default())),
        d.out_fp,
        "the first frame sets the base"
    );
    d.set_base(&ed, full);
    let sc = d.output(&ed, None, &Default::default(), 0).unwrap();
    assert_eq!(sc.instanced.len(), 1);
    assert_eq!(d.out_fp, Some(fp(&sc)), "its own output is not a new base");
    d.set_base(&ed, empty);
    let sc = d.output(&ed, None, &Default::default(), 0).unwrap();
    assert!(
        sc.instanced.is_empty(),
        "unloading the model empties the view"
    );
}

fn base_scene() -> Scene {
    let wall = cube(0, 0, [0.0, 0.0, 0.0], [4.0, 0.2, 3.0]);
    let slab = cube(1, ddc_render::TAG_SLAB, [0.0, 0.0, -0.2], [4.0, 4.0, 0.0]);
    let col = Instanced::new(
        9,
        Arc::new(cube(u32::MAX, 0, [0.0; 3], [0.3, 0.3, 3.0])),
        vec![
            Inst {
                m: Mat4::from_translation(Vec3::new(1.0, 2.0, 0.0)),
                element: 5,
            },
            Inst {
                m: Mat4::from_translation(Vec3::new(3.0, 2.0, 0.0)),
                element: 6,
            },
        ],
    );
    Scene::new(vec![wall, slab]).with_instanced(vec![col])
}

#[test]
fn build_shares_meshes_keeps_instances_and_categories() {
    let base = base_scene();
    let cats = [cat_index("wall"), cat_index("floor"), cat_index("other")];
    let sc = build(&base, &cats, &|_| false, &[]);
    // the same `Arc`s (GPU chunks and the index recognise the meshes), instances are not expanded
    assert_eq!(sc.meshes.len(), 2);
    assert!(sc
        .meshes
        .iter()
        .zip(&base.meshes)
        .all(|(a, b)| Arc::ptr_eq(a, b)));
    assert_eq!(sc.instanced.len(), 1);
    assert!(Arc::ptr_eq(&sc.instanced[0].inst, &base.instanced[0].inst));
    assert_eq!(sc.bounds, base.bounds);
    assert_eq!(
        (sc.cat(0), sc.cat(1), sc.cat(2)),
        (cats[0], cats[1], cats[2])
    );
    // hidden by the view: the slab and one column; category numbers shift accordingly
    let sc = build(&base, &cats, &|e| e == 1 || e == 5, &[]);
    assert_eq!(sc.meshes.len(), 1);
    assert!(Arc::ptr_eq(&sc.meshes[0], &base.meshes[0]));
    assert_eq!(sc.instanced[0].inst.len(), 1);
    assert_eq!(sc.instanced[0].inst[0].element, 6);
    assert_eq!((sc.cat(0), sc.cat(1)), (cats[0], cats[2]));
    // the fill carries its source category
    let cap = Arc::new(cube(
        0,
        ddc_render::style::cap_tag([1, 2, 3]),
        [0.0; 3],
        [1.0, 1.0, 0.0],
    ));
    let sc = build(&base, &cats, &|_| false, &[(0, cap.clone())]);
    assert!(Arc::ptr_eq(&sc.meshes[2], &cap));
    assert_eq!(sc.cat(2), cats[0]);
    assert_eq!(sc.cat(3), cats[2]);
}

#[test]
fn caps_cached_per_box_and_scene_and_theme() {
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    let poche = [[200, 100, 50]; 7];
    // the box cuts the wall and both columns at height 1.5, but not the slab
    let bx = aabb([-1.0, -1.0, -1.0], [5.0, 5.0, 1.5]);
    let k = d.step_caps(&ed, Some(bx), poche, false);
    assert!(!d.caps_stale);
    let caps: Vec<_> = d.cached_caps().unwrap().to_vec();
    assert_eq!(caps.len(), 3);
    assert!(caps
        .iter()
        .all(|(_, m)| is_cap(m.tag) && m.tag & 0x00FF_FFFF == 0x00C8_6432));
    let wall = caps.iter().find(|(i, _)| *i == 0).unwrap();
    let area: f32 = wall
        .1
        .triangles
        .iter()
        .map(|t| {
            let p = t.map(|i| Vec3::from(wall.1.positions[i as usize]));
            (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5
        })
        .sum();
    assert!((area - 0.8).abs() < 1e-4, "{area}");
    // columns are in world coordinates, with source `meshes.len()` + group
    let cols: Vec<_> = caps.iter().filter(|(i, _)| *i == 2).collect();
    assert_eq!(cols.len(), 2);
    assert!(cols
        .iter()
        .any(|(_, m)| m.positions.iter().all(|p| p[0] >= 2.9)));
    // the same box — from the cache (same `Arc`s), the view scene is built once
    let sc = d.output(&ed, k, &Default::default(), 0).unwrap();
    assert_eq!(sc.meshes.len(), 5);
    assert!(d.output(&ed, k, &Default::default(), 0).is_none());
    d.step_caps(&ed, Some(bx), poche, false);
    assert!(Arc::ptr_eq(&d.cached_caps().unwrap()[0].1, &caps[0].1));
    assert!(d.output(&ed, k, &Default::default(), 0).is_none());
    // view-hidden elements — new scene; new theme — new fills
    assert!(d.output(&ed, k, &Default::default(), 1).is_some());
    d.step_caps(&ed, Some(bx), [[1, 2, 3]; 7], false);
    let c2 = d.cached_caps().unwrap();
    assert!(c2.iter().all(|(_, m)| m.tag & 0x00FF_FFFF == 0x0001_0203));
    // new base scene — the cache does not match; without a box there are no fills
    d.set_base(&ed, base_scene());
    let k = d.step_caps(&ed, None, poche, false);
    assert!(k.is_none() && !d.caps_stale);
    let sc = d.output(&ed, k, &Default::default(), 1).unwrap();
    assert_eq!(sc.meshes.len(), 2);
}

/// Steps the fills until they are those of the box.
fn settle(d: &mut Deco, ed: &Editor, bx: ddc_render::Aabb) {
    // bounded by steps, not by time: the background computation is waited for
    for _ in 0..2000 {
        d.step_caps(ed, Some(bx), [[9, 9, 9]; 7], false);
        if !d.caps_stale {
            return;
        }
        d.join_job();
    }
    panic!("fills never finished");
}

fn settle_cut(d: &mut Deco, ed: &Editor, cut: ddc_render::Clip) {
    for _ in 0..2000 {
        d.step_caps(ed, cut, [[9, 9, 9]; 7], false);
        if !d.caps_stale {
            return;
        }
        d.join_job();
    }
    panic!("fills never finished");
}

/// Fills lying wholly on the plane `n · p = d`.
fn caps_on(d: &Deco, n: Vec3, at: f32) -> usize {
    d.cached_caps()
        .unwrap_or_default()
        .iter()
        .filter(|(_, m)| {
            m.positions
                .iter()
                .all(|p| (n.dot(Vec3::from(*p)) - at).abs() < 1e-4)
        })
        .count()
}

#[test]
fn a_slanted_plane_is_filled_follows_a_drag_and_blanks_on_a_jump() {
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    let n = Vec3::new(30f32.to_radians().cos(), 30f32.to_radians().sin(), 0.0);
    let cut = |at: f32| ddc_render::Clip {
        bx: None,
        turn: 0.0,
        plane: Some(ddc_render::HalfSpace { n, d: at }),
    };
    settle_cut(&mut d, &ed, cut(1.0));
    let filled = caps_on(&d, n, 1.0);
    assert!(filled > 0, "the wall is cut and filled");
    // heavy: nothing of the next position fits into a frame
    d.test_budget_ms = Some(0.0);
    d.cost_ms = 100.0;
    d.step_caps(&ed, cut(1.1), [[9, 9, 9]; 7], true);
    assert!(caps_on(&d, n, 1.1) > 0, "a drag carries the fills");
    d.step_caps(&ed, cut(1.1), [[9, 9, 9]; 7], false);
    settle_cut(&mut d, &ed, cut(1.1));
    d.test_budget_ms = Some(0.0);
    d.cost_ms = 100.0;
    d.step_caps(&ed, cut(2.0), [[9, 9, 9]; 7], false);
    assert_eq!(caps_on(&d, n, 2.0), 0, "a jump shows no old shape");
}

#[test]
fn a_turned_box_is_filled_on_its_turned_faces() {
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    let cut = ddc_render::Clip {
        bx: Some(aabb([0.5, -2.0, -1.0], [2.5, 3.0, 5.0])),
        turn: 0.4,
        plane: None,
    };
    settle_cut(&mut d, &ed, cut);
    let face = cut.half_spaces().nth(1).unwrap();
    assert!(caps_on(&d, face.n, face.d) > 0, "the wall ends on the turned face");
}

fn caps_at(d: &Deco, z: f32) -> usize {
    d.cached_caps()
        .unwrap_or_default()
        .iter()
        .filter(|(_, m)| m.positions.iter().all(|p| (p[2] - z).abs() < 1e-5))
        .count()
}

#[test]
fn a_drag_over_a_heavy_model_keeps_the_fills_on_the_face() {
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    settle(&mut d, &ed, aabb([-1.0, -1.0, -1.0], [5.0, 5.0, 1.5]));
    assert_eq!(caps_at(&d, 1.5), 3);
    // heavy: nothing of the next position fits into a frame
    d.test_budget_ms = Some(0.0);
    d.cost_ms = 100.0;
    let moved = aabb([-1.0, -1.0, -1.0], [5.0, 5.0, 2.0]);
    d.step_caps(&ed, Some(moved), [[9, 9, 9]; 7], true);
    assert!(
        !d.caps_hidden(),
        "fills stay on screen while the face is dragged"
    );
    assert_eq!(
        caps_at(&d, 2.0) + caps_at(&d, 1.5),
        3,
        "the last result is kept until the next one"
    );
    settle(&mut d, &ed, moved);
    assert_eq!((caps_at(&d, 2.0), caps_at(&d, 1.5)), (3, 0));
}

#[test]
fn a_jump_of_the_box_never_shows_the_old_section_on_the_new_plane() {
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    settle(&mut d, &ed, aabb([-1.0, -1.0, -1.0], [5.0, 5.0, 1.5]));
    d.test_budget_ms = Some(0.0);
    d.cost_ms = 100.0;
    // a saved view or a typed value: no handle is held
    let far = aabb([-1.0, -1.0, -1.0], [5.0, 5.0, 2.0]);
    d.step_caps(&ed, Some(far), [[9, 9, 9]; 7], false);
    assert_eq!((caps_at(&d, 2.0), caps_at(&d, 1.5)), (0, 0));
    settle(&mut d, &ed, far);
    assert_eq!(caps_at(&d, 2.0), 3);
}

#[test]
fn only_the_moved_face_is_cut_again() {
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    settle(&mut d, &ed, aabb([0.15, -1.0, -1.0], [5.0, 5.0, 1.5]));
    let before = d.cuts;
    settle(&mut d, &ed, aabb([0.15, -1.0, -1.0], [5.0, 5.0, 2.0]));
    // the wall and the two columns under the moved face, nothing under the side face
    assert_eq!(d.cuts - before, 3);
    assert_eq!(caps_at(&d, 2.0), 3);
}

#[test]
fn the_colour_step_asks_the_model_once_per_wall_type() {
    const N: usize = 10_000;
    let mut ed = Editor::new_in_memory().unwrap();
    let wall = |i: usize| crate::editor::Wall {
        id: 1000 + i as i64,
        bulge: 0.0,
        wall_type: 1 + (i % 2) as i64,
        a: ddc_geom::v2(0.0, i as f64),
        b: ddc_geom::v2(4.0, i as f64),
        base_offset: 0.0,
        height: 3.0,
        plan_area: 0.8,
        volume: 2.4,
        top: None,
        base: None,
        lean: ddc_geom::wall_lean::Lean::PLAIN,
        offset0: None,
        top_auto: false,
    };
    ed.walls = (0..N).map(wall).collect();
    let meshes = (0..N)
        .map(|i| {
            let y = i as f32;
            cube(i as u32, 0, [0.0, y, 0.0], [4.0, y + 0.2, 3.0])
        })
        .collect();
    let mut d = Deco::default();
    d.set_base(&ed, Scene::new(meshes));
    let top = N as f32 + 1.0;
    settle(&mut d, &ed, aabb([-1.0, -1.0, -1.0], [5.0, top, 1.5]));
    assert_eq!(d.cached_caps().unwrap().len(), N);
    // two wall types: two queries, and the wall list is read once
    assert_eq!((d.paint.queries, d.paint.listed), (2, N));
}

#[test]
fn in_a_page_the_fills_are_cut_over_frames_without_a_thread() {
    crate::web_files::play(true);
    let _ = crate::jobs::threads_asked();
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    d.test_budget_ms = Some(0.0);
    let bx = aabb([-1.0, -1.0, -1.0], [5.0, 5.0, 1.5]);
    d.step_caps(&ed, Some(bx), [[9, 9, 9]; 7], false);
    assert!(d.busy(), "one body a frame: more are left");
    settle(&mut d, &ed, bx);
    let asked = crate::jobs::threads_asked();
    crate::web_files::play(false);
    assert_eq!(caps_at(&d, 1.5), 3);
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn a_crashed_computation_is_not_taken_as_nothing_to_fill() {
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    d.test_budget_ms = Some(0.0);
    crate::jobs::inject_panic("ddc-caps");
    let bx = aabb([-1.0, -1.0, -1.0], [5.0, 5.0, 1.5]);
    settle(&mut d, &ed, bx);
    assert_eq!(
        d.unfilled(),
        vec![0, 5, 6],
        "the wall and both columns are reported"
    );
    d.step_caps(&ed, None, [[9, 9, 9]; 7], false);
    assert!(d.unfilled().is_empty(), "no box, nothing to report");
}

#[test]
fn a_box_with_a_tiny_gap_is_filled_and_an_open_body_is_reported() {
    let ed = Editor::new_in_memory().unwrap();
    // one side of the box stands 0.2 mm off its corner; the sheet is a single face
    let mut gapped = cube(1, 0, [0.0, 0.0, 0.0], [4.0, 2.0, 3.0]);
    let off = gapped.positions.len() as u32;
    for k in [0, 1, 5, 4] {
        let p = gapped.positions[k];
        gapped.positions.push([p[0], p[1] + 0.0002, p[2]]);
    }
    gapped.triangles[4] = [off, off + 1, off + 2];
    gapped.triangles[5] = [off, off + 2, off + 3];
    let mut sheet = cube(2, 0, [0.0, 3.0, 0.0], [4.0, 4.0, 3.0]);
    sheet.triangles = sheet.triangles[4..6].to_vec();
    // a box without one side is a broken body
    let mut broken = cube(3, 0, [0.0, 5.0, 0.0], [4.0, 6.0, 3.0]);
    broken.triangles.drain(4..6);
    let mut d = Deco::default();
    d.set_base(&ed, Scene::new(vec![gapped, sheet, broken]));
    settle(&mut d, &ed, aabb([-1.0, -1.0, -1.0], [5.0, 5.0, 1.5]));
    let filled: Vec<u32> = d
        .cached_caps()
        .unwrap()
        .iter()
        .map(|(_, m)| m.element)
        .collect();
    assert_eq!(filled, vec![1]);
    assert_eq!(d.unfilled(), vec![3]);
    let mut nav = Nav::default();
    assert_eq!(on_screen(&nav, &ed, d.unfilled()), vec![3]);
    nav.temp = Some(TempCats::Hide(["wall".to_string()].into()));
    assert!(on_screen(&nav, &ed, d.unfilled()).is_empty());
}

#[test]
fn a_layered_wall_with_a_door_is_cut_in_the_colours_of_its_materials() {
    use ddc_model::{LayerSpec, OpeningSpec, WallSpec};
    let mut ed = Editor::new_in_memory().unwrap();
    let layer = |m: &str, thickness| LayerSpec {
        material: m.into(),
        thickness,
    };
    let wall_type = ed
        .model
        .add_wall_type(
            "Two layers",
            &[layer("brick", 0.25), layer("mineral wool", 0.15)],
        )
        .unwrap();
    let wall = ed
        .model
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .unwrap();
    let door = OpeningSpec {
        along: 2.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    };
    ed.model.add_opening(wall, &door).unwrap();
    ed.reload().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, ed.scene());
    let poche = [
        [10, 0, 0],
        [20, 0, 0],
        [30, 0, 0],
        [40, 0, 0],
        [50, 0, 0],
        [60, 0, 0],
        [70, 0, 0],
    ];
    let bx = aabb([-2.0, -2.0, -1.0], [8.0, 2.0, 1.0]);
    for _ in 0..2000 {
        d.step_caps(&ed, Some(bx), poche, false);
        if !d.caps_stale {
            break;
        }
        d.join_job();
    }
    let gfx = crate::view_gfx_ui::layer(&ed, ddc_model::ViewKey::ThreeD);
    let caps = d.cached_caps().unwrap();
    let colours: Vec<[u8; 3]> = caps
        .iter()
        .filter(|(_, m)| {
            matches!(
                ed.sel_of_element(m.element),
                Some(crate::editor::Sel::Wall(_))
            )
        })
        .map(|(_, m)| {
            let c = m.tag & 0x00FF_FFFF;
            [(c >> 16) as u8, (c >> 8) as u8, c as u8]
        })
        .collect();
    let want = |m: &str| {
        gfx.mat_color(m)
            .map_or(poche[crate::section_view::mat_class(m)], |c| {
                [c.r(), c.g(), c.b()]
            })
    };
    assert_ne!(want("brick"), want("mineral wool"));
    for m in ["brick", "mineral wool"] {
        assert!(colours.contains(&want(m)), "{m}: {colours:?}");
    }
    assert!(caps.iter().any(|(_, m)| matches!(
        ed.sel_of_element(m.element),
        Some(crate::editor::Sel::Opening(_))
    )));
}

#[test]
fn walls_of_every_level_are_cut_in_the_colour_of_their_material() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = ed.level;
    let upper = ed.model.add_level("Upper", 3.0).unwrap();
    let mut wall = |level: i64, name: &str, material: &str, y: f64| {
        let layer = ddc_model::LayerSpec {
            material: material.into(),
            thickness: 0.25,
        };
        let wall_type = ed.model.add_wall_type(name, &[layer]).unwrap();
        let spec = ddc_model::WallSpec {
            a: (0.0, y),
            b: (6.0, y),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        };
        ed.model.add_wall(&spec).unwrap();
    };
    wall(ground, "Ground", "masonry", 0.0);
    wall(upper, "Upper", "masonry", 0.0);
    // another material on the same storey: one number there, two colours
    wall(upper, "Upper concrete", "concrete", 2.0);
    let layer = ddc_model::LayerSpec {
        material: "masonry".into(),
        thickness: 0.25,
    };
    let slab_type = ed.model.add_slab_type("Upper slab", &[layer]).unwrap();
    let slab = ddc_model::SlabSpec {
        level: upper,
        slab_type,
        offset: 0.0,
        outer: vec![(0.0, 6.0), (6.0, 6.0), (6.0, 9.0), (0.0, 9.0)],
        holes: vec![],
    };
    ed.model.add_slab(&slab).unwrap();
    ed.reload().unwrap();
    let mut d = Deco::default();
    let scene = crate::mep3d::scene(&mut ed);
    d.set_base(&ed, scene);
    let poche = [[10, 0, 0], [20, 0, 0], [30, 0, 0], [40, 0, 0], [50, 0, 0], [60, 0, 0], [70, 0, 0]];
    let bx = aabb([3.0, -2.0, -1.0], [8.0, 12.0, 8.0]);
    for _ in 0..2000 {
        d.step_caps(&ed, Some(bx), poche, false);
        if !d.caps_stale {
            break;
        }
        d.join_job();
    }
    let caps = d.cached_caps().unwrap();
    // the fill of the wall at `y` on the storey that starts at `z`
    let fill = |y: f32, z: f32| -> Vec<u32> {
        let inside = |p: &[f32; 3]| (p[1] - y).abs() < 0.5 && p[2] > z - 0.01 && p[2] < z + 3.01;
        caps.iter().filter(|(_, m)| m.positions.iter().all(inside)).map(|(_, m)| m.tag).collect()
    };
    let (below, above, concrete) = (fill(0.0, 0.0), fill(0.0, 3.0), fill(2.0, 3.0));
    assert_eq!((below.len(), above.len(), concrete.len()), (1, 1, 1), "one fill per wall");
    assert_ne!(below[0], ddc_render::style::cap_tag(poche[6]), "masonry has its own fill");
    assert_eq!(above, below, "the same wall one storey up");
    assert_ne!(concrete[0], above[0], "each wall of the storey by its own material");
    let of_slab = |p: &[f32; 3]| p[1] > 5.9 && p[1] < 9.1;
    let slab: Vec<u32> = caps.iter().filter(|(_, m)| m.positions.iter().all(of_slab)).map(|(_, m)| m.tag).collect();
    assert_eq!(slab, below, "the slab of the storey");
}

#[test]
fn the_fills_end_where_the_box_ends_them() {
    let ed = Editor::new_in_memory().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, base_scene());
    let b = aabb([-1.0, -1.0, -1.0], [2.0, 5.0, 1.5]);
    settle(&mut d, &ed, b);
    let caps = d.cached_caps().unwrap();
    assert!(!caps.is_empty());
    for p in caps.iter().flat_map(|(_, m)| &m.positions) {
        assert!(p[0] <= 2.0 + 1e-3 && p[2] <= 1.5 + 1e-3, "{p:?}");
    }
}

#[test]
fn a_new_material_colour_reaches_the_fills_without_a_new_scene() {
    let mut ed = Editor::new_in_memory().unwrap();
    let layer = ddc_model::LayerSpec {
        material: "brick".into(),
        thickness: 0.25,
    };
    let wall_type = ed.model.add_wall_type("Painted", &[layer]).unwrap();
    ed.model
        .add_wall(&ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .unwrap();
    ed.reload().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, ed.scene());
    let bx = aabb([-2.0, -2.0, -1.0], [8.0, 2.0, 1.0]);
    settle(&mut d, &ed, bx);
    let mut spec = ed.model.material("brick").unwrap().spec;
    spec.color = Some(0x12_34_56);
    ed.model.set_material("brick", &spec).unwrap();
    settle(&mut d, &ed, bx);
    let tags: Vec<u32> = d
        .cached_caps()
        .unwrap()
        .iter()
        .map(|(_, m)| m.tag)
        .collect();
    assert!(
        tags.contains(&ddc_render::style::cap_tag([0x12, 0x34, 0x56])),
        "{tags:x?}"
    );
}

#[test]
fn pick_skips_hidden_categories_and_cut_away_parts() {
    let base = base_scene();
    let cats = [cat_index("wall"), cat_index("floor"), cat_index("other")];
    let sc = build(&base, &cats, &|_| false, &[]);
    let hit = |mesh: usize, z: f32| ddc_render::Hit {
        mesh,
        triangle: 0,
        element: 0,
        t: 1.0,
        point: Vec3::new(1.0, 0.1, z),
    };
    let mut n = Nav::default();
    let cov = n.coverage_table();
    assert!(pickable(&cov, &sc, None, &hit(0, 1.0)));
    n.rules.insert(
        "wall".into(),
        CatRule {
            visible: true,
            transparency: 80,
        },
    );
    let cov = n.coverage_table();
    assert!(
        !pickable(&cov, &sc, None, &hit(0, 1.0)),
        "almost transparent: picks through"
    );
    assert!(pickable(&cov, &sc, None, &hit(1, 1.0)));
    let bx = Some(aabb([-1.0; 3], [5.0, 5.0, 1.5]));
    assert!(pickable(&cov, &sc, bx, &hit(1, 1.0)));
    assert!(!pickable(&cov, &sc, bx, &hit(1, 2.0)), "cut off by the box");
}

#[test]
fn orbit_pivot_falls_back_to_target() {
    let mut n = Nav::default();
    let mut cam = OrbitCamera::default();
    cam.target = Vec3::new(1.0, 2.0, 3.0);
    cam.distance = 10.0;
    // off the model — around the camera target, not a point on the ground
    n.orbit_drag(&mut cam, egui::vec2(5.0, 0.0), None, None);
    assert_eq!(n.pivot, Some(Vec3::new(1.0, 2.0, 3.0)));
    // a hit far beyond the limit — also the target
    n.pivot = None;
    let far = cam.eye() + (cam.target - cam.eye()).normalize() * 1000.0;
    let t = cam.target;
    n.orbit_drag(&mut cam, egui::vec2(1.0, 0.0), Some(far), None);
    assert_eq!(n.pivot, Some(t));
    // a near hit — the pivot
    n.pivot = None;
    let p = cam.target + Vec3::new(0.5, 0.0, 0.0);
    n.orbit_drag(&mut cam, egui::vec2(1.0, 0.0), Some(p), None);
    assert_eq!(n.pivot, Some(p));
}

#[test]
fn view_hidden_is_own_set() {
    let mut n = Nav::default();
    let r = n.hidden_rev;
    n.set_view_hidden([Sel::Wall(1)].into());
    assert_eq!(n.hidden_rev, r + 1);
    n.set_view_hidden([Sel::Wall(1)].into());
    assert_eq!(n.hidden_rev, r + 1, "same set: no rebuild");
    assert!(!n.wants_escape());
    n.walk = Some(Walk {
        fly: false,
        mult: 1.0,
    });
    assert!(n.wants_escape());
}

#[test]
fn labels_exist_in_both_languages() {
    for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
        let c = ddc_ui::Catalog::new(lang);
        let l = Labels::load(&c);
        for k in LABEL_KEYS {
            assert_ne!(l.get(k), *k, "{lang:?}: {k}");
        }
    }
}

#[test]
fn walk_speed_is_human_and_flight_is_clamped() {
    let mut n = Nav::default();
    let small = aabb([0.0; 3], [10.0, 10.0, 3.0]);
    let huge = aabb([0.0; 3], [40000.0, 30000.0, 600.0]);
    n.walk = Some(Walk {
        fly: false,
        mult: 1.0,
    });
    // walking — human pace regardless of model size
    assert_eq!(n.walk_speed(Some(&huge)), n.walk_speed(Some(&small)));
    n.walk = Some(Walk {
        fly: true,
        mult: 1.0,
    });
    assert!(n.walk_speed(Some(&huge)) > n.walk_speed(Some(&small)));
    n.walk = Some(Walk {
        fly: true,
        mult: 1000.0,
    });
    assert!(n.walk_speed(Some(&huge)) <= ddc_render::nav::MAX_SPEED);
}

/// Ten treads of 17 cm up to a gallery that ends at x = 6 over a floor 1.7 m lower, a table on the way.
#[test]
fn a_walker_follows_stairs_and_keeps_the_height_over_a_drop() {
    let tops = |p: Vec3| -> Vec<f32> {
        let tread = if p.x > 6.0 { 0.0 } else { ((p.x - 1.0) / 0.28).ceil().clamp(0.0, 10.0) * 0.17 };
        let table = (-1.0..-0.5).contains(&p.x).then_some(0.74);
        [-3.0, 0.0, tread].into_iter().chain(table).collect()
    };
    let under = |p: Vec3| tops(p).into_iter().filter(|z| *z <= p.z).reduce(f32::max);
    let mut n = Nav::default();
    let mut cam = OrbitCamera { yaw: std::f32::consts::PI, pitch: 0.0, ..OrbitCamera::default() };
    cam.to_first_person(1.0);
    cam.stand_on(Vec3::new(-2.0, 0.0, 0.0));
    n.toggle_walk(&mut cam);
    let mut to = |x: f32| {
        for _ in 0..4000 {
            let gap = x - cam.eye().x;
            if gap.abs() < 1e-3 {
                break;
            }
            let fwd = (gap / 0.05).clamp(-1.0, 1.0);
            n.stride(&mut cam, Move { fwd, ..Move::default() }, 0.05, &under);
            n.climb(&mut cam, 0.02);
        }
        for _ in 0..200 {
            n.climb(&mut cam, 0.02);
        }
        assert!((cam.eye().x - x).abs() < 1e-2, "walked to {x}: {}", cam.eye());
        cam.eye().z - ddc_render::nav::EYE_HEIGHT
    };
    for (x, floor) in [(-0.7, 0.0), (0.5, 0.0), (2.3, 0.85), (5.0, 1.7), (2.3, 0.85), (0.5, 0.0), (5.0, 1.7), (7.0, 1.7)] {
        let z = to(x);
        assert!((z - floor).abs() < 1e-2, "at {x} the feet are at {z}, the floor at {floor}");
    }
    // a long step of the wheel climbs the same stairs
    let mut long = OrbitCamera { yaw: std::f32::consts::PI, pitch: 0.0, ..OrbitCamera::default() };
    long.to_first_person(1.0);
    long.stand_on(Vec3::new(0.0, 0.0, 0.0));
    let mut n = Nav::default();
    n.toggle_walk(&mut long);
    n.stride(&mut long, Move { fwd: 5.0, ..Move::default() }, 1.0, &under);
    for _ in 0..200 {
        n.climb(&mut long, 0.02);
    }
    assert!((long.eye().z - ddc_render::nav::EYE_HEIGHT - 1.7).abs() < 1e-2, "{}", long.eye());
}

#[test]
fn frame_target_prefers_selection() {
    let bb = |a: f32, b: f32| Aabb {
        min: Vec3::splat(a),
        max: Vec3::splat(b),
    };
    let (sel, all) = (bb(1.0, 2.0), bb(0.0, 100.0));
    assert_eq!(
        Nav::frame_target(Some(sel), None, Some(all), None),
        Some(sel)
    );
    assert_eq!(Nav::frame_target(None, None, Some(all), None), Some(all));
    assert_eq!(Nav::frame_target(None, None, None, None), None);
}

/// Two layers of wall, cut level: a strong contour round the wall, a thin one between the
/// layers, hatch, all built once and left alone while nothing moves.
fn cut_layered_wall() -> (Editor, Deco, ddc_render::Aabb) {
    use ddc_model::{LayerSpec, OpeningSpec, WallSpec};
    let mut ed = Editor::new_in_memory().unwrap();
    let layer = |m: &str, thickness| LayerSpec {
        material: m.into(),
        thickness,
    };
    let layers = [layer("brick", 0.25), layer("concrete", 0.15)];
    let wall_type = ed.model.add_wall_type("Two layers", &layers).unwrap();
    let wall = ed
        .model
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .unwrap();
    let door = OpeningSpec {
        along: 2.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    };
    ed.model.add_opening(wall, &door).unwrap();
    ed.reload().unwrap();
    let mut d = Deco::default();
    d.set_base(&ed, ed.scene());
    let bx = aabb([-2.0, -2.0, -1.0], [8.0, 2.0, 1.0]);
    settle(&mut d, &ed, bx);
    (ed, d, bx)
}

#[test]
fn the_cut_has_strong_outlines_thin_layer_lines_and_hatch_built_once() {
    use crate::view3d::cutlines::{STRONG, THIN};
    let (ed, mut d, bx) = cut_layered_wall();
    let all = || d.lines.iter().flat_map(|(_, l)| l.iter());
    assert!(all().any(|l| l.width == STRONG && l.step == [0.0; 3]));
    assert!(all().any(|l| l.width == THIN));
    assert!(all().any(|l| l.step != [0.0; 3]));
    // the wall is 0.4 wide: nothing strong runs along the face between its layers
    let ys: Vec<f32> = all()
        .filter(|l| l.width == STRONG && l.a[1] == l.b[1] && l.a[2] == 1.0)
        .map(|l| l.a[1])
        .collect();
    let on = |y: f32, at: f32| (y - at).abs() < 1e-3;
    // the door casing stands proud of the wall faces and is outlined too: look for the faces and
    // the layer face (0.05 off the axis), not for the overall extent
    assert!([-0.2, 0.2].iter().all(|f| ys.iter().any(|y| on(*y, *f))), "{ys:?}");
    assert!(!ys.iter().any(|y| on(y.abs(), 0.05)), "{ys:?}");
    assert!(all().any(|l| l.width == THIN && l.a[1] == l.b[1] && on(l.a[1].abs(), 0.05)));
    let built = d.line_builds;
    for _ in 0..10 {
        d.step_caps(&ed, Some(bx), [[9, 9, 9]; 7], false);
    }
    assert_eq!(d.line_builds, built, "nothing moved: nothing rebuilt");
}

#[test]
fn a_dragged_cut_is_outlined_and_hatched_on_release() {
    use crate::view3d::cutlines::STRONG;
    let (ed, mut d, _) = cut_layered_wall();
    let hatched = d.line_cache.hatched;
    for z in [1.1, 1.2, 1.3] {
        let bx = aabb([-2.0, -2.0, -1.0], [8.0, 2.0, z]);
        d.step_caps(&ed, Some(bx), [[9, 9, 9]; 7], true);
        d.join_job();
        d.step_caps(&ed, Some(bx), [[9, 9, 9]; 7], true);
        let all = || d.lines.iter().flat_map(|(_, l)| l.iter());
        assert!(all().any(|l| l.width == STRONG), "no outline at {z}");
        assert!(all().all(|l| l.step == [0.0; 3]), "hatch at {z}");
    }
    assert_eq!(d.line_cache.hatched, hatched, "no hatch while held");
    settle(&mut d, &ed, aabb([-2.0, -2.0, -1.0], [8.0, 2.0, 1.3]));
    assert!(d.lines.iter().any(|(_, l)| l.iter().any(|l| l.step != [0.0; 3])));
    assert!(d.line_cache.hatched > hatched);
}

/// The picture: the two materials of the wall and a dark contour at least two pixels wide.
#[test]
fn picture_of_a_layered_wall_with_a_door_cut() {
    use ddc_render::headless::{render_rgba, Look};
    let (ed, mut d, bx) = cut_layered_wall();
    // these materials have no colour of their own, so the fills are the poche given here: light,
    // or the whole cut counts as contour
    let poche = [
        [190, 190, 190],
        [200, 110, 80],
        [230, 210, 90],
        [150, 200, 230],
        [170, 120, 70],
        [120, 160, 120],
        [210, 210, 210],
    ];
    for _ in 0..2000 {
        d.step_caps(&ed, Some(bx), poche, false);
        if !d.caps_stale {
            break;
        }
        d.join_job();
    }
    let key = d.step_caps(&ed, Some(bx), poche, false);
    let mut scene = d
        .output(&ed, key, &Default::default(), 0)
        .expect("a new scene");
    assert!(!scene.cut_lines.is_empty());
    // straight down on the cut
    let mut cam = ddc_render::camera::OrbitCamera {
        pitch: std::f32::consts::FRAC_PI_2,
        yaw: -std::f32::consts::FRAC_PI_2,
        ortho: true,
        ..Default::default()
    };
    cam.fit(&aabb([0.0, -0.5, 0.0], [2.0, 0.5, 1.0]), 1.0);
    let look = Look {
        clip: Some([-2.0, -2.0, -1.0, 8.0, 2.0, 1.0]),
        ..Default::default()
    };
    let img = match render_rgba(&scene, &cam, (900, 900), &look) {
        Ok(i) => i,
        Err(e) => return eprintln!("offscreen skipped: {e}"),
    };
    // linear light: a half covered pixel counts as half
    let lum = |p: &[u8]| {
        let lin = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(p[0]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[2])
    };
    // the ink of the line at height `y` of the plan, down the column over `x`, in rows of pixels:
    // each side is measured against its own background, wherever the line falls on the pixel grid
    let ink = |rgba: &[u8], x: f32, y: f32| {
        let n = cam.project(Vec3::new(x, y, 1.0), 1.0);
        let (col, c) = (((n.x + 1.0) * 450.0) as usize, (1.0 - n.y) * 450.0);
        let at = |row: usize| lum(&rgba[(row * 900 + col) * 4..]);
        let mid = c as usize;
        let line = lum(&[29, 31, 37]);
        (mid - 3..=mid + 3)
            .map(|row| {
                let bg = at(if (row as f32 + 0.5) < c { mid - 4 } else { mid + 4 });
                ((bg - at(row)) / (bg - line)).clamp(0.0, 1.0)
            })
            .sum::<f32>()
    };
    // both faces at least half as strong again as the line between the layers, which is there,
    // and never under 1.6 rows of ink
    let strong = |rgba: &[u8], x: f32| {
        let layer = ink(rgba, x, 0.05);
        layer >= 0.7 && [0.2, -0.2].iter().all(|&y| ink(rgba, x, y) >= (1.5 * layer).max(1.6))
    };
    // the column as (first row, rows, colour): says where each line lies and how it is shaded
    let mut bands: Vec<(usize, usize, [u8; 3])> = Vec::new();
    for y in 0..900 {
        let p = &img.rgba[(y * 900 + 450) * 4..];
        let c = [p[0], p[1], p[2]];
        match bands.last_mut() {
            Some(b) if b.2 == c => b.1 += 1,
            _ => bands.push((y, 1, c)),
        }
    }
    // the hatch runs up to both faces and would count as background or ink there: the lines
    // are measured on the same picture without it
    let lines: Vec<_> = scene.cut_lines.iter().filter(|l| l.step == [0.0; 3]).copied().collect();
    assert!(lines.len() < scene.cut_lines.len(), "a hatch");
    scene.cut_lines = Arc::new(lines);
    let bare = render_rgba(&scene, &cam, (900, 900), &look).unwrap();
    let inks = [0.2, 0.05, -0.2].map(|y| ink(&bare.rgba, 1.0, y));
    assert!(strong(&bare.rgba, 1.0), "ink of face, layer line, face: {inks:?}\ncolumn with the hatch {bands:?}");
    // unbroken from the end of the wall up to the door
    for k in 1..=28 {
        let x = k as f32 * 0.05;
        assert!(strong(&bare.rgba, x), "the contour breaks at x = {x}: {:?}", [0.2, 0.05, -0.2].map(|y| ink(&bare.rgba, x, y)));
    }
    let fills: std::collections::HashSet<[u8; 3]> = (0..900)
        .map(|y| {
            let p = &img.rgba[(y * 900 + 450) * 4..];
            [p[0], p[1], p[2]]
        })
        .collect();
    assert!(fills.len() >= 3, "background and two materials: {fills:?}");
    // the measure sees a fault: an outline in the pen of the layer lines, and a face without one
    let lines = scene.cut_lines.clone();
    let thin = lines.iter().map(|l| {
        let mut l = *l;
        l.width = l.width.min(crate::view3d::cutlines::THIN);
        l
    });
    scene.cut_lines = Arc::new(thin.collect());
    let img = render_rgba(&scene, &cam, (900, 900), &look).unwrap();
    assert!(!strong(&img.rgba, 1.0), "a 1 px outline passes");
    let top = |p: &[f32; 3]| (p[1] - 0.2).abs() < 1e-3;
    scene.cut_lines = Arc::new(lines.iter().filter(|l| !(top(&l.a) && top(&l.b))).copied().collect());
    let img = render_rgba(&scene, &cam, (900, 900), &look).unwrap();
    assert!(!strong(&img.rgba, 1.0), "a face without an outline passes");
}

/// Triangles as (element, corners to 0.01 mm), in no order.
fn shapes<'a>(meshes: impl IntoIterator<Item = &'a SceneMesh>) -> Vec<(u32, Vec<[i64; 3]>)> {
    let mut out: Vec<_> = meshes
        .into_iter()
        .flat_map(|m| {
            m.triangles.iter().map(|t| {
                let mut c: Vec<[i64; 3]> = t
                    .iter()
                    .map(|&i| m.positions[i as usize].map(|v| (f64::from(v) * 1e5).round() as i64))
                    .collect();
                c.sort_unstable();
                (m.element, c)
            })
        })
        .collect();
    out.sort_unstable();
    out
}

/// `base_scene` as a part of a viewer's source.
fn viewer() -> ddc_view::Viewer {
    let base = base_scene();
    ddc_view::Viewer::from_parts(vec![ddc_view::Part {
        meshes: base.meshes.clone(),
        instanced: base.instanced.clone(),
        ..Default::default()
    }])
}

#[test]
fn the_editor_and_a_viewer_fill_the_same_sections() {
    let ed = Editor::new_in_memory().unwrap();
    let plane = ddc_render::HalfSpace::through(Vec3::new(1.1, 1.9, 1.0), Vec3::new(1.0, 0.5, 0.0));
    let bx = Some(aabb([0.1, -2.0, -1.0], [3.1, 2.1, 1.5]));
    for (turn, bx, plane) in [(0.0, bx, None), (0.4, bx, None), (0.0, None, plane), (0.0, bx, plane)] {
        let cut = ddc_render::Clip { bx, turn, plane };
        let mut d = Deco::default();
        d.set_base(&ed, base_scene());
        settle_cut(&mut d, &ed, cut);
        let mut view = viewer();
        view.cut = cut;
        let editor = shapes(d.cached_caps().unwrap_or_default().iter().map(|(_, m)| &**m));
        assert!(!editor.is_empty(), "{cut:?}");
        assert_eq!(editor, shapes(&view.caps()), "{cut:?}");
    }
}

#[test]
fn the_editor_and_a_viewer_hide_the_same_elements() {
    let base = base_scene();
    for gone in [vec![0u32], vec![5], vec![1, 6], vec![0, 1, 5, 6]] {
        let editor = build(&base, &[], &|e| gone.contains(&e), &[]);
        let mut view = viewer();
        view.hide(&gone);
        let shown = |s: &Scene| {
            let meshes: Vec<u32> = s.meshes.iter().map(|m| m.element).collect();
            let placed: Vec<u32> = s
                .instanced
                .iter()
                .flat_map(|g| g.inst.iter().map(|i| i.element))
                .collect();
            (meshes, placed)
        };
        assert_eq!(shown(&editor), shown(view.scene()), "{gone:?}");
    }
}
