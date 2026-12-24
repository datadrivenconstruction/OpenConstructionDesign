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
