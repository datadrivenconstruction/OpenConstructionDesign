// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family with parts per level of detail: plan and 3D draw the parts of their own view's
//! level, and the choice survives a save.

use ddc_model::{CompSpec, DetailLevel, Lod, Model, ViewKey};

/// One part at coarse, two at medium, three at fine.
pub const LODBOX: &str = "family LodBox\ncategory generic\nhost none\nparam W length type 1m\n\
extrude Block rect(0, 0, W, W) z(0, 1m) show(coarse)\n\
extrude FrameA rect(0, 0, W, 100mm) z(0, 1m) show(medium, fine)\n\
extrude FrameB rect(0, 900mm, W, W) z(0, 1m) show(medium, fine)\n\
extrude Glass rect(0, 400mm, W, 500mm) z(0, 1m) show(fine)\n\
type \"A\" W=1m\n";

fn tris(m: &Model, lod: Lod) -> usize {
    m.component_scene(lod, None)
        .unwrap()
        .meshes
        .iter()
        .map(|x| x.triangles.len())
        .sum()
}

fn set(m: &mut Model, v: ViewKey, d: DetailLevel) {
    m.edit_view_gfx(v, |g| g.detail = d).unwrap();
}

fn scene_tris(m: &Model) -> usize {
    tris(m, m.view_lod(ViewKey::ThreeD).unwrap())
}

fn plan_edges(m: &Model, level: i64) -> usize {
    m.components_plan(level, m.view_lod(ViewKey::Plan(level)).unwrap())
        .unwrap()
        .len()
}

fn project() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let f = m.load_family_def(LODBOX, false).unwrap().family;
    let t = m.comp_type_id(f, "A").unwrap().unwrap();
    m.add_component(&CompSpec::at(level, t, 0.0, 0.0)).unwrap();
    (m, level)
}

#[test]
fn plan_and_3d_show_the_parts_of_their_own_level() {
    let (mut m, level) = project();
    set(&mut m, ViewKey::Plan(level), DetailLevel::Coarse);
    set(&mut m, ViewKey::ThreeD, DetailLevel::Fine);
    let (c, f) = (plan_edges(&m, level), scene_tris(&m));
    assert!(c > 0 && f > 0);
    set(&mut m, ViewKey::Plan(level), DetailLevel::Medium);
    set(&mut m, ViewKey::ThreeD, DetailLevel::Coarse);
    // coarse 3D is the one block, fine 3D the three bars; medium plan the two frames
    assert_eq!(scene_tris(&m) * 3, f);
    assert_eq!(plan_edges(&m, level), 2 * c);
    set(&mut m, ViewKey::Plan(level), DetailLevel::Fine);
    set(&mut m, ViewKey::ThreeD, DetailLevel::Medium);
    assert_eq!(plan_edges(&m, level), 3 * c);
    assert_eq!(scene_tris(&m) * 3, f * 2);
}

#[test]
fn the_levels_survive_a_save() {
    let dir = std::env::temp_dir().join(format!("ddc_fam_detail_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.ddc");
    let path = path.to_str().unwrap();
    let _ = std::fs::remove_file(path);
    let level = {
        let mut m = Model::open(path).unwrap();
        let level = m.add_level("L1", 3.0).unwrap();
        let f = m.load_family_def(LODBOX, false).unwrap().family;
        let t = m.comp_type_id(f, "A").unwrap().unwrap();
        m.add_component(&CompSpec::at(level, t, 0.0, 0.0)).unwrap();
        set(&mut m, ViewKey::ThreeD, DetailLevel::Coarse);
        set(&mut m, ViewKey::Plan(level), DetailLevel::Fine);
        level
    };
    let m = Model::open(path).unwrap();
    assert_eq!(m.view_lod(ViewKey::ThreeD).unwrap(), Lod::Coarse);
    assert_eq!(m.view_lod(ViewKey::Plan(level)).unwrap(), Lod::Fine);
    assert_eq!(scene_tris(&m) * 3, tris(&m, Lod::Fine));
    let id = m.family_id("LodBox").unwrap().unwrap();
    let f = ddc_geom::component::Family::parse(&m.family_def(id).unwrap()).unwrap();
    let names: Vec<usize> = f.parts_by_level().iter().map(|p| p.1.len()).collect();
    assert_eq!(names, [1, 2, 3]);
    assert!(f.has_levels());
    drop(m);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn plan_cuts_every_part_with_its_material() {
    let fam = "family Post\ncategory generic\nhost none\nparam Core material type \"Steel\"\nparam Base material type \"Concrete\"\n\
extrude Shaft circle(0, 0, 50mm) z(0, 2m) mat(Core)\n\
extrude Plate rect(-200mm, -200mm, 200mm, 200mm) z(0, 20mm) mat(Base)\n\
type \"A\"\n";
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let f = m.load_family_def(fam, false).unwrap().family;
    let t = m.comp_type_id(f, "A").unwrap().unwrap();
    let mut s = CompSpec::at(level, t, 4.0, 2.0);
    s.rotation = 0.7;
    m.add_component(&s).unwrap();
    let cuts: Vec<_> = m
        .components_cut(level, Lod::Medium, 1.2)
        .unwrap()
        .into_iter()
        .filter_map(|p| match p {
            ddc_model::ViewPrim::SectionCut { table: "comp", material, rings, holes, .. } => Some((material, rings, holes)),
            _ => None,
        })
        .collect();
    // only the shaft reaches the cut plane; its outline is the true circle, not the inscribed polygon
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    let (mat, ring, holes) = &cuts[0];
    assert_eq!(mat, "Steel");
    assert!(holes.is_empty());
    let n = ring.len();
    let area = (0..n).map(|i| ring[i].0 * ring[(i + 1) % n].1 - ring[(i + 1) % n].0 * ring[i].1).sum::<f64>().abs() / 2.0;
    let want = std::f64::consts::PI * 0.05 * 0.05;
    assert!((area - want).abs() / want < 0.005, "{area} vs {want}");
    assert!(ring.iter().all(|p| ((p.0 - 4.0).hypot(p.1 - 2.0) - 0.05).abs() < 1e-6), "centred on the placement");
}

#[test]
fn sections_cut_components_part_by_part() {
    let fam = "family Post\ncategory generic\nhost none\nparam Core material type \"Steel\"\nparam Base material type \"Concrete\"\n\
extrude Shaft circle(0, 0, 50mm) z(0, 2m) mat(Core)\n\
extrude Plate rect(-200mm, -200mm, 200mm, 200mm) z(0, 20mm) mat(Base)\n\
type \"A\"\n";
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let f = m.load_family_def(fam, false).unwrap().family;
    let t = m.comp_type_id(f, "A").unwrap().unwrap();
    m.add_component(&CompSpec::at(level, t, 4.0, 2.0)).unwrap();
    let spec = ddc_model::SectionSpec {
        kind: ddc_model::ViewKind::Section,
        name: "1-1".into(),
        a: (4.0, -1.0),
        b: (4.0, 5.0),
        depth: 10.0,
        far_clip: false,
        steps: vec![],
    };
    let v = m.section_view(&spec, &[]).unwrap();
    let mut mats: Vec<String> = v
        .prims
        .iter()
        .filter_map(|p| match p {
            ddc_model::ViewPrim::SectionCut { table: "comp", material, .. } => Some(material.clone()),
            _ => None,
        })
        .collect();
    mats.sort();
    assert_eq!(mats, ["Concrete", "Steel"]);
}

#[test]
fn a_plan_cut_leaves_the_voids_open() {
    // a flange plate: a bore and four bolt holes through 2 m, cut at 1.2 m
    let fam = "family Flange\ncategory generic\nhost none\n\
extrude Plate circle(0, 0, 150mm) z(0, 2m)\n\
extrude Bore circle(0, 0, 60mm) z(-1mm, 2001mm) void cuts(Plate)\n\
extrude Bolt circle(-80mm, -80mm, 9mm) z(-1mm, 2001mm) void cuts(Plate) array(2, 160mm, 0, 0) array(2, 0, 160mm, 0)\n\
type \"A\"\n";
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let f = m.load_family_def(fam, false).unwrap().family;
    let t = m.comp_type_id(f, "A").unwrap().unwrap();
    m.add_component(&CompSpec::at(level, t, 0.0, 0.0)).unwrap();
    let cuts = m.components_cut(level, Lod::Medium, 1.2).unwrap();
    let [ddc_model::ViewPrim::SectionCut { rings, holes, .. }] = &cuts[..] else { panic!("{cuts:?}") };
    assert_eq!(holes.len(), 5);
    let area = |r: &[(f64, f64)]| {
        let n = r.len();
        (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>().abs() / 2.0
    };
    let got = area(rings) - holes.iter().map(|h| area(h)).sum::<f64>();
    let want = std::f64::consts::PI * (0.15 * 0.15 - 0.06 * 0.06 - 4.0 * 0.009 * 0.009);
    assert!((got - want).abs() / want < 0.005, "{got} vs {want}");
}
