// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A colour set on a material is the colour its elements wear in 3D, whatever the material is
//! called and whatever class of element carries it.

use crate::edit3d::scene3d::{compose_with, Cache};
use crate::editor::Editor;
use ddc_model::{
    BeamJoin, BeamSpec, CeilingSpec, ColumnSpec, Just, LayerSpec, MaterialSpec, RailingHost,
    RailingSpec, RoofKind, RoofSpec, SlabSpec, StairSpec, WallSpec,
};

const PROBE: u32 = 0x1F_9A_3C;
const RING: [(f64, f64); 4] = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];

fn layer(material: &str) -> [LayerSpec; 1] {
    [LayerSpec { material: material.into(), thickness: 0.2 }]
}

fn paint(ed: &mut Editor, name: &str) {
    let spec = MaterialSpec {
        name: name.into(),
        color: Some(PROBE),
        hatch: "none".into(),
        density: None,
        conductivity: None,
        specific_heat: None,
        note: String::new(),
    };
    let row = ed.model.material(name).ok().map(|r| MaterialSpec { color: Some(PROBE), ..r.spec });
    match row {
        Some(s) => ed.model.set_material(name, &s).map(drop),
        None => ed.model.add_material(&spec).map(drop),
    }
    .unwrap();
}

/// Whether any face of the 3D scene is drawn in the probe colour by the flat styles.
fn drawn(ed: &mut Editor) -> bool {
    ed.reload().unwrap();
    let (scene, _) = compose_with(ed, &mut Cache::default());
    let texl = crate::mat_tex::layers(ed);
    let probe = [0x1F, 0x9A, 0x3C];
    scene.meshes.iter().any(|m| texl.flat_rgb(m.tag) == Some(probe))
        || scene.instanced.iter().any(|i| texl.flat_rgb(i.proto.tag) == Some(probe))
}

/// `add` puts one element of material `name` into an empty model.
fn wears_its_colour(name: &str, add: impl FnOnce(&mut Editor, &str)) {
    let mut ed = Editor::new_in_memory().unwrap();
    add(&mut ed, name);
    assert!(!drawn(&mut ed), "{name}: the probe colour before it is set");
    paint(&mut ed, name);
    assert!(drawn(&mut ed), "{name}: the set colour does not show");
}

#[test]
fn a_wall_wears_its_material_colour() {
    for name in ["Probe", "render", "brick"] {
        wears_its_colour(name, |ed, name| {
            let wall_type = ed.model.add_wall_type("W", &layer(name)).unwrap();
            let level = ed.level;
            let wall = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            ed.model.add_wall(&wall).unwrap();
        });
    }
}

#[test]
fn a_wall_of_a_see_through_material_is_drawn_see_through() {
    let mut ed = Editor::new_in_memory().unwrap();
    let wall_type = ed.model.add_wall_type("W", &layer("brick")).unwrap();
    let level = ed.level;
    ed.model.add_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    paint(&mut ed, "brick");
    let clear = |ed: &mut Editor| {
        ed.reload().unwrap();
        compose_with(ed, &mut Cache::default()).0.meshes.iter().filter(|m| ddc_render::is_translucent(m.tag)).count()
    };
    assert_eq!(clear(&mut ed), 0, "an opaque material stays opaque");
    let mut surface = ed.model.material_surface("brick").unwrap();
    surface.opacity = Some(0.4);
    ed.model.set_material_surface("brick", &surface).unwrap();
    assert!(clear(&mut ed) > 0, "the wall takes the transparency of its material");
}

#[test]
fn a_slab_wears_its_material_colour() {
    wears_its_colour("Probe", |ed, name| {
        let slab_type = ed.model.add_slab_type("S", &layer(name)).unwrap();
        let slab = SlabSpec { level: ed.level, slab_type, offset: 0.0, outer: RING.to_vec(), holes: vec![] };
        ed.model.add_slab(&slab).unwrap();
    });
}

#[test]
fn a_ceiling_wears_its_material_colour() {
    wears_its_colour("Probe", |ed, name| {
        let slab_type = ed.model.add_slab_type("C", &layer(name)).unwrap();
        let ceiling = CeilingSpec { level: ed.level, slab_type, height: 2.7, outer: RING.to_vec(), holes: vec![] };
        ed.model.add_ceiling(&ceiling).unwrap();
    });
}

#[test]
fn a_roof_wears_its_material_colour() {
    for name in ["Probe", "membrane", "roofing"] {
        wears_its_colour(name, |ed, name| {
            let slab_type = ed.model.add_slab_type("R", &layer(name)).unwrap();
            let slopes = vec![Some(30.0), None, Some(30.0), None];
            let kind = RoofKind::Footprint { ring: RING.to_vec(), slopes, mansard: None };
            let roof = RoofSpec { level: ed.level, slab_type, offset: 3.0, overhang: 0.3, fascia: 0.0, kind };
            ed.model.add_roof(&roof).unwrap();
        });
    }
}

#[test]
fn a_column_and_a_beam_wear_their_material_colour() {
    for beam in [false, true] {
        let mut ed = Editor::new_in_memory().unwrap();
        let member_type = ed.model.add_catalog_member_type("R 400x400").unwrap();
        let level = ed.level;
        if beam {
            let spec = BeamSpec {
                top_level: None,
                level,
                member_type,
                a: (0.0, 0.0, 2.7),
                b: (6.0, 0.0, 2.7),
                bulge: 0.0,
                yjust: Just::Center,
                zjust: Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            };
            ed.model.add_beam(&spec).unwrap();
        } else {
            let spec = ColumnSpec {
                level,
                top_level: None,
                member_type,
                structural: true,
                at: (0.0, 0.0),
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            };
            ed.model.add_column(&spec).unwrap();
        }
        let used = ed.model.element_materials().unwrap();
        let name = used[0].2.clone();
        paint(&mut ed, &name);
        assert!(drawn(&mut ed), "beam {beam}: {name}: the set colour does not show");
    }
}

#[test]
fn a_stair_wears_its_material_colour() {
    wears_its_colour("Probe", |ed, name| {
        let top = ed.model.add_level("Top", 3.0).unwrap();
        ed.model.add_stair(&StairSpec::straight(ed.level, top, (0.0, 0.0), 0.0)).unwrap();
        ed.model.sql().execute("UPDATE stair SET material=?1", [name]).unwrap();
    });
}

#[test]
fn a_railing_wears_its_material_colour() {
    wears_its_colour("Probe", |ed, name| {
        let path = RailingHost::Path(vec![(0.0, 0.0, 0.0), (6.0, 0.0, 0.0)]);
        ed.model.add_railing(&RailingSpec::new(ed.level, path)).unwrap();
        ed.model.sql().execute("UPDATE railing SET material=?1", [name]).unwrap();
    });
}

fn colour(i: u32) -> u32 {
    0x30_0000 | (i * 3) << 8 | i
}

fn paint_as(ed: &mut Editor, name: &str, c: u32) {
    let spec = MaterialSpec {
        name: name.into(),
        color: Some(c),
        hatch: "none".into(),
        density: None,
        conductivity: None,
        specific_heat: None,
        note: String::new(),
    };
    ed.model.add_material(&spec).unwrap();
}

fn drawn_colours(ed: &mut Editor) -> std::collections::HashSet<[u8; 3]> {
    ed.reload().unwrap();
    let (scene, _) = compose_with(ed, &mut Cache::default());
    let texl = crate::mat_tex::layers(ed);
    let meshes = scene.meshes.iter().map(|m| m.tag);
    meshes.chain(scene.instanced.iter().map(|i| i.proto.tag)).filter_map(|t| texl.flat_rgb(t)).collect()
}

/// The shader's table holds 64 layers: the materials past it keep their own plain colour.
#[test]
fn eighty_painted_materials_all_show_their_own_colour() {
    for walls in [false, true] {
        let mut ed = Editor::new_in_memory().unwrap();
        for i in 0..80u32 {
            let name = format!("Paint {i}");
            paint_as(&mut ed, &name, colour(i));
            let y = f64::from(i) * 6.0;
            let level = ed.level;
            if walls {
                let wall_type = ed.model.add_wall_type(&name, &layer(&name)).unwrap();
                let wall = WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
                ed.model.add_wall(&wall).unwrap();
            } else {
                let slab_type = ed.model.add_slab_type(&name, &layer(&name)).unwrap();
                let outer = RING.iter().map(|p| (p.0, p.1 + y)).collect();
                ed.model.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
            }
        }
        let seen = drawn_colours(&mut ed);
        let lost: Vec<u32> = (0..80)
            .filter(|&i| !seen.contains(&[(colour(i) >> 16) as u8, (colour(i) >> 8) as u8, colour(i) as u8]))
            .collect();
        assert!(lost.is_empty(), "walls {walls}: materials without their colour: {lost:?}");
    }
}

/// A thin top over a thicker layer: each shows its own colour, textured lower layer or not.
#[test]
fn a_layered_slab_wears_the_top_layers_colour_on_top() {
    for textured in [false, true] {
        let mut ed = Editor::new_in_memory().unwrap();
        paint_as(&mut ed, "Top", colour(1));
        paint_as(&mut ed, "Core", colour(2));
        if textured {
            let brick = ddc_model::MaterialTexture::builtin("brick", 0.6);
            ed.model.set_material_texture("Core", Some((brick, None))).unwrap();
        }
        let layers = [
            LayerSpec { material: "Top".into(), thickness: 0.05 },
            LayerSpec { material: "Core".into(), thickness: 0.2 },
        ];
        let slab_type = ed.model.add_slab_type("S", &layers).unwrap();
        let level = ed.level;
        ed.model.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: RING.to_vec(), holes: vec![] }).unwrap();
        let seen = drawn_colours(&mut ed);
        for i in [1, 2] {
            let c = colour(i);
            assert!(seen.contains(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]), "textured {textured}: layer {i}: {seen:?}");
        }
    }
}

#[test]
fn a_component_wears_its_material_colour() {
    let mut ed = Editor::new_in_memory().unwrap();
    let family = ed.model.load_library_family("Sink").unwrap();
    let ctype = ed.model.comp_types(family).unwrap()[0].0;
    let level = ed.level;
    let id = ed.model.add_component(&ddc_model::CompSpec::at(level, ctype, 0.0, 0.0)).unwrap();
    assert!(!drawn(&mut ed), "the probe colour before it is set");
    let used = ed.model.material_uses().unwrap();
    let names: Vec<String> = used.into_iter().filter(|u| u.0 == "comp" && u.1 == id).map(|u| u.2).collect();
    assert!(!names.is_empty(), "the sink names its material");
    for name in names {
        paint(&mut ed, &name);
    }
    assert!(drawn(&mut ed), "the set colour does not show");
}

fn slab_on(ed: &mut Editor, material: &str, y: f64) -> i64 {
    let name = format!("{material} {y}");
    let slab_type = ed.model.add_slab_type(&name, &layer(material)).unwrap();
    let outer = RING.iter().map(|p| (p.0, p.1 + y)).collect();
    ed.model.add_slab(&SlabSpec { level: ed.level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap()
}

/// A material nobody painted keeps the class colour, even when a painted one looks the same.
#[test]
fn an_unpainted_material_never_takes_the_colour_of_a_twin_look() {
    let mut ed = Editor::new_in_memory().unwrap();
    let c = ed.model.material_look("Concrete C25").unwrap().expect("a look by name").rgb;
    let twin = [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    paint_as(&mut ed, "Concrete C30", c);
    let plain = slab_on(&mut ed, "Concrete C25", 0.0);
    let painted = slab_on(&mut ed, "Concrete C30", 6.0);
    ed.reload().unwrap();
    let texl = crate::mat_tex::layers(&ed);
    let tag = 0;
    let colour_of = |id| texl.flat_rgb(texl.elem("slab", id, tag));
    assert_eq!(colour_of(painted), Some(twin));
    assert_eq!(colour_of(plain), None);
}

/// Colours are read once: more layer rows cost no more queries.
#[test]
fn texture_tables_cost_the_same_queries_for_any_number_of_slabs() {
    use ddc_model::sql_count;
    let statements = |slabs: u32| {
        let mut ed = Editor::new_in_memory().unwrap();
        paint_as(&mut ed, "Top", colour(1));
        let layers = [
            LayerSpec { material: "Top".into(), thickness: 0.05 },
            LayerSpec { material: "Concrete".into(), thickness: 0.2 },
        ];
        for i in 0..slabs {
            let slab_type = ed.model.add_slab_type(&format!("S{i}"), &layers).unwrap();
            let outer = RING.iter().map(|p| (p.0, p.1 + f64::from(i) * 6.0)).collect();
            ed.model.add_slab(&SlabSpec { level: ed.level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
        }
        ed.reload().unwrap();
        ed.model.count_sql().unwrap();
        sql_count::take();
        crate::mat_tex::layers(&ed);
        sql_count::take().statements
    };
    let few = statements(2);
    assert!(few > 0, "nothing was counted");
    assert_eq!(statements(40), few);
}

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

fn gable_roof(ed: &mut Editor, layers: &[LayerSpec]) {
    let slab_type = ed.model.add_slab_type("R", layers).unwrap();
    let slopes = vec![Some(30.0), None, Some(30.0), None];
    let kind = RoofKind::Footprint { ring: RING.to_vec(), slopes, mansard: None };
    let roof = RoofSpec { level: ed.level, slab_type, offset: 3.0, overhang: 0.3, fascia: 0.0, kind };
    ed.model.add_roof(&roof).unwrap();
}

fn colours_with(ed: &mut Editor, cache: &mut Cache) -> std::collections::HashSet<[u8; 3]> {
    ed.reload().unwrap();
    let (scene, _) = compose_with(ed, cache);
    let texl = crate::mat_tex::layers(ed);
    scene.meshes.iter().filter_map(|m| texl.flat_rgb(m.tag)).collect()
}

/// The roof is kept between frames: a colour set afterwards has to rebuild it.
#[test]
fn a_roof_painted_after_the_view_was_built_takes_the_colour() {
    let mut ed = Editor::new_in_memory().unwrap();
    gable_roof(&mut ed, &layer("membrane"));
    let mut cache = Cache::default();
    assert!(!colours_with(&mut ed, &mut cache).contains(&rgb(PROBE)));
    paint(&mut ed, "membrane");
    assert!(colours_with(&mut ed, &mut cache).contains(&rgb(PROBE)));
}

#[test]
fn a_roof_shows_a_painted_layer_under_an_unpainted_finish() {
    let mut ed = Editor::new_in_memory().unwrap();
    paint_as(&mut ed, "Core", colour(2));
    let layers = [
        LayerSpec { material: "membrane".into(), thickness: 0.01 },
        LayerSpec { material: "Core".into(), thickness: 0.2 },
    ];
    gable_roof(&mut ed, &layers);
    let seen = drawn_colours(&mut ed);
    assert!(seen.contains(&rgb(colour(2))), "{seen:?}");
    assert!(seen.contains(&crate::editor::opening_fill::STEEL), "the gutters stay metal: {seen:?}");
    paint(&mut ed, "membrane");
    let seen = drawn_colours(&mut ed);
    assert!(seen.contains(&rgb(PROBE)) && seen.contains(&crate::editor::opening_fill::STEEL), "{seen:?}");
}

#[test]
fn a_view_colour_on_another_level_goes_before_the_material_colour() {
    const BLUE: u32 = 0x1122EE;
    let mut ed = Editor::new_in_memory().unwrap();
    let path = RailingHost::Path(vec![(0.0, 0.0, 0.0), (6.0, 0.0, 0.0)]);
    ed.model.add_railing(&RailingSpec::new(ed.level, path)).unwrap();
    paint_as(&mut ed, "Probe", PROBE);
    ed.model.sql().execute("UPDATE railing SET material='Probe'", []).unwrap();
    ed.level = ed.model.add_level("Top", 3.0).unwrap();
    assert!(drawn_colours(&mut ed).contains(&rgb(PROBE)));
    let view = ddc_model::ViewKey::ThreeD;
    let over = ddc_model::GfxOverride { fill: Some(BLUE), ..Default::default() };
    let cat = ddc_model::CatGfx { visible: true, over };
    ed.model.edit_view_gfx(view, |g| g.set_category(view, "railing", cat)).unwrap();
    let seen = drawn_colours(&mut ed);
    assert!(seen.contains(&rgb(BLUE)) && !seen.contains(&rgb(PROBE)), "{seen:?}");
}

/// The exported file shows the finish layer's colour, not that of the thickest layer.
#[test]
fn gltf_takes_the_set_colour_of_the_finish_layer() {
    for roof in [false, true] {
        let mut ed = Editor::new_in_memory().unwrap();
        paint_as(&mut ed, "Finish", PROBE);
        let layers = [
            LayerSpec { material: "Finish".into(), thickness: 0.02 },
            LayerSpec { material: "Concrete".into(), thickness: 0.2 },
        ];
        if roof {
            gable_roof(&mut ed, &layers);
        } else {
            let wall_type = ed.model.add_wall_type("W", &layers).unwrap();
            let level = ed.level;
            let wall = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            ed.model.add_wall(&wall).unwrap();
        }
        ed.reload().unwrap();
        let g = crate::gltf_export::build(&mut ed, "t").unwrap().gltf;
        assert!(g.materials.iter().any(|m| m.name.ends_with("#1f9a3c")), "roof {roof}: {:?}", g.materials.iter().map(|m| &m.name).collect::<Vec<_>>());
    }
}
