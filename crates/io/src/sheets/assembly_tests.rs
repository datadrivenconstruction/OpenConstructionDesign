// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::collections::BTreeMap;

use ddc_model::{ElKey, Model, ViewKind, SCALES};

use super::assembly::{
    assembly_key, family_keys, make_assembly_sheet, parse_assembly_key, plan_assembly, AssemblyOptions, PARTS,
};
use super::dset_fixture::building;
use super::dset_tests::{catalog, ctx_for};
use super::set::compose_sheet;
use super::table::Table;

fn words() -> impl Fn(&str) -> String {
    let mut cat: BTreeMap<String, String> = catalog("en");
    let own = [
        include_str!("../../../ui/data/i18n/en/assembly_sheet.json"),
        include_str!("../../../ui/data/i18n/en/materials.json"),
        include_str!("../../../ui/data/i18n/en/view_gfx.json"),
    ];
    for text in own {
        let file: serde_json::Value = serde_json::from_str(text).unwrap();
        for (k, v) in file.as_object().unwrap() {
            cat.insert(k.clone(), v.as_str().unwrap().to_string());
        }
    }
    move |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string())
}

fn ids(m: &Model, table: &str) -> Vec<ElKey> {
    let mut st = m.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id")).unwrap();
    let v: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    v.into_iter().map(|i| (table.to_string(), i)).collect()
}

fn none(_: &str) -> Option<Table> {
    None
}

#[test]
fn keys_are_sorted_without_repeats_and_read_back() {
    let k: Vec<ElKey> = vec![("wall".into(), 12), ("comp".into(), 3), ("wall".into(), 12)];
    assert_eq!(assembly_key(&k), "comp.3,wall.12");
    assert_eq!(parse_assembly_key("wall.12, comp.3").unwrap(), vec![("comp".to_string(), 3), ("wall".to_string(), 12)]);
    for bad in ["", "wall", "wall.x", "Wall.1", ".4", "wall.1;drop"] {
        assert!(parse_assembly_key(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_wall_gets_four_views_dimensions_a_parts_list_and_fits_its_paper() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let before = m.sheets().unwrap().len();
    let (id, p) = make_assembly_sheet(&mut m, &[wall], &AssemblyOptions::default(), &ctx).unwrap();
    assert_eq!(m.sheets().unwrap().len(), before + 1);
    assert!(SCALES.contains(&p.scale), "1:{}", p.scale);
    assert_eq!(m.sheet(id).unwrap().paper, p.paper);
    assert_eq!(m.sheet(id).unwrap().fields.get(ddc_model::ASSEMBLY_FIELD), Some(&p.key));
    assert!(!m.sheet(id).unwrap().fields.contains_key(ddc_model::DSET_FIELD), "a drawing set run must not take it");
    assert_eq!(m.viewports(id).unwrap().len(), 5, "plan, two elevations, section and the 3D view");
    let kinds: Vec<ViewKind> = m.view_defs().unwrap().into_iter().map(|v| v.1.kind).collect();
    assert_eq!(kinds.iter().filter(|k| **k == ViewKind::Elevation).count(), 2);
    assert_eq!(kinds.iter().filter(|k| **k == ViewKind::Section).count(), 1);
    let places = m.schedule_places(id).unwrap();
    assert_eq!(places.len(), 1);
    assert!(places[0].1.schedule.starts_with(PARTS));
    // a width and a height on each of the three views
    for (vid, _) in m.view_defs().unwrap() {
        assert_eq!(m.annos(ddc_model::AnnoView::Section(vid)).unwrap().len(), 2);
    }
    let c = compose_sheet(&m, id, &ctx).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
}

#[test]
fn the_parts_list_names_materials_and_gives_a_mass() {
    let (m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let table = super::assembly::parts_table(&m, &assembly_key(&[wall]), &ctx).unwrap();
    assert_eq!(table.rows.len(), 1, "{:?}", table.rows);
    let r = &table.rows[0];
    assert_eq!(r[0], "Brick 380");
    assert_eq!(r[1], "Brick");
    assert_eq!(r[2], "1");
    assert!(r[3].parse::<f64>().unwrap() > 0.0, "volume {r:?}");
    assert!(r[4].parse::<f64>().unwrap() > 0.0, "mass {r:?}");
    // two walls of one type are one row with a count of two and twice the mass
    let mut st = m
        .sql()
        .prepare("SELECT id FROM wall WHERE wtype=(SELECT wtype FROM wall ORDER BY id LIMIT 1) ORDER BY id LIMIT 2")
        .unwrap();
    let two: Vec<ElKey> = st.query_map([], |r| r.get::<_, i64>(0)).unwrap().map(|r| ("wall".to_string(), r.unwrap())).collect();
    assert_eq!(two.len(), 2);
    let both = super::assembly::parts_table(&m, &assembly_key(&two), &ctx).unwrap();
    assert_eq!(both.rows[0][2], "2", "{:?}", both.rows);
}

#[test]
fn made_again_it_is_updated_in_place_and_one_undo_takes_it_away() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let o = AssemblyOptions::default();
    let (a, _) = make_assembly_sheet(&mut m, &[wall.clone()], &o, &ctx).unwrap();
    let (sheets, views) = (m.sheets().unwrap().len(), m.view_defs().unwrap().len());
    let (b, _) = make_assembly_sheet(&mut m, &[wall], &o, &ctx).unwrap();
    assert_eq!(a, b);
    assert_eq!((m.sheets().unwrap().len(), m.view_defs().unwrap().len()), (sheets, views));
    for (vid, _) in m.view_defs().unwrap().into_iter().rev().take(3) {
        assert_eq!(m.annos(ddc_model::AnnoView::Section(vid)).unwrap().len(), 2, "no dimension twice");
    }
    assert_eq!(m.view3ds().unwrap().len(), 1, "the 3D view is the same one");
    m.undo().unwrap();
    assert_eq!(m.sheets().unwrap().len(), sheets, "the second run was one step");
    m.undo().unwrap();
    assert_eq!(m.sheets().unwrap().len(), sheets - 1, "the first run was one step");
    assert!(m.view_defs().unwrap().is_empty() || m.view_defs().unwrap().len() < views);
}

#[test]
fn a_bigger_group_takes_a_coarser_scale_or_a_larger_paper() {
    let (m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let walls = ids(&m, "wall");
    let o = AssemblyOptions::default();
    let one = plan_assembly(&m, &walls[..1], &o, &ctx).unwrap();
    let all = plan_assembly(&m, &walls, &o, &ctx).unwrap();
    assert!(all.scale > one.scale || all.paper != one.paper, "1:{} {} vs 1:{} {}", one.scale, one.paper, all.scale, all.paper);
    let fixed = AssemblyOptions { scale: Some(50.0), paper: Some("A1".into()), ..AssemblyOptions::default() };
    let p = plan_assembly(&m, &walls[..1], &fixed, &ctx).unwrap();
    assert_eq!((p.scale, p.paper.as_str()), (50.0, "A1"));
    let tiny = AssemblyOptions { scale: Some(1.0), paper: Some("A3".into()), ..AssemblyOptions::default() };
    assert!(plan_assembly(&m, &walls, &tiny, &ctx).is_err(), "18 m at 1:1 cannot fit an A3");
}

#[test]
fn what_has_no_geometry_or_no_instance_is_refused() {
    let (m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let o = AssemblyOptions::default();
    assert!(plan_assembly(&m, &[("wall".into(), 99_999)], &o, &ctx).is_err());
    assert!(plan_assembly(&m, &[], &o, &ctx).is_err());
    assert!(family_keys(&m, "No such family").is_err());
}

#[test]
fn any_kind_of_element_the_model_can_measure_gets_a_sheet() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    for table in ["slab", "col", "beam", "stair", "opening"] {
        let Some(k) = ids(&m, table).into_iter().next() else { continue };
        let r = make_assembly_sheet(&mut m, &[k], &AssemblyOptions::default(), &ctx);
        assert!(r.is_ok(), "{table}: {:?}", r.err());
    }
}

/// The element a drawing primitive belongs to, where it belongs to a wall or a body.
fn owner(p: &ddc_model::ViewPrim) -> Option<(String, i64)> {
    use ddc_model::ViewPrim::{Cut, Edge, SectionCut};
    match p {
        Cut { wall, .. } => Some(("wall".into(), *wall)),
        Edge { table, element, .. } | SectionCut { table, element, .. } => Some((table.to_string(), *element)),
        _ => None,
    }
}

#[test]
fn every_view_shows_only_the_chosen_elements_and_the_plan_is_dimensioned() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let (id, _) = make_assembly_sheet(&mut m, &[wall.clone()], &AssemblyOptions::default(), &ctx).unwrap();
    let plain = m.add_sheet(&ddc_model::SheetDef::new("Z-1", "Plain")).unwrap();
    let vps = m.viewports(id).unwrap();
    let mine = m.with_dependents(&[wall.clone()].into_iter().collect()).unwrap();
    assert!(matches!(vps[4].1.view, ddc_model::ViewRef::View3d(_)), "the 3D view is the last");
    for (_, v) in &vps {
        let d = super::set::view_drawing(&m, v).unwrap();
        assert!(!d.prims.is_empty(), "{:?} draws nothing", v.view);
        for p in &d.prims {
            if let Some(o) = owner(p) {
                assert!(mine.contains(&o), "{:?} shows {o:?}", v.view);
            }
        }
        // the same view on a sheet that is not an assembly shows the building
        if matches!(v.view, ddc_model::ViewRef::Plan { .. }) {
            let whole = super::set::view_drawing(&m, &ddc_model::ViewportDef { sheet: plain, ..v.clone() }).unwrap();
            let who: std::collections::BTreeSet<_> = whole.prims.iter().filter_map(owner).collect();
            assert!(who.len() > 1, "{who:?}");
            let dims: Vec<f64> = d
                .prims
                .iter()
                .filter_map(|p| match p {
                    ddc_model::ViewPrim::Dim { chain: 0, value, .. } => Some(*value),
                    _ => None,
                })
                .collect();
            assert_eq!(dims.len(), 2, "width and depth of the element: {dims:?}");
            assert!(dims.iter().all(|v| *v > 0.0));
        }
    }
}

#[test]
fn what_is_hosted_by_the_chosen_element_is_shown_with_it_by_the_reference_table() {
    let (m, _) = building(1).unwrap();
    for wall in ids(&m, "wall") {
        let hosted = ids_where(&m, "opening", "wall", wall.1);
        let mine = m.with_dependents(&[wall.clone()].into_iter().collect()).unwrap();
        assert!(mine.contains(&wall));
        assert!(hosted.iter().all(|o| mine.contains(o)), "{hosted:?} of {wall:?}: {mine:?}");
        let other = ids(&m, "wall").into_iter().find(|w| *w != wall).unwrap();
        assert!(!mine.contains(&other));
    }
    let n: usize = ids(&m, "wall").iter().map(|w| ids_where(&m, "opening", "wall", w.1).len()).sum();
    assert!(n > 0, "the fixture has openings in its walls");
}

#[test]
fn the_plan_of_an_isolated_wall_draws_its_openings() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall").into_iter().find(|w| !ids_where(&m, "opening", "wall", w.1).is_empty()).expect("a wall with openings");
    let hosted = ids_where(&m, "opening", "wall", wall.1);
    let (id, _) = make_assembly_sheet(&mut m, &[wall.clone()], &AssemblyOptions::default(), &ctx).unwrap();
    let plan = m.viewports(id).unwrap().into_iter().find(|v| matches!(v.1.view, ddc_model::ViewRef::Plan { .. })).unwrap().1;
    let d = super::set::view_drawing(&m, &plan).unwrap();
    let drawn: std::collections::BTreeSet<ElKey> = d
        .prims
        .iter()
        .filter_map(|p| match p {
            ddc_model::ViewPrim::DoorLeaf { opening, .. }
            | ddc_model::ViewPrim::DoorSwing { opening, .. }
            | ddc_model::ViewPrim::WindowLine { opening, .. } => Some(("opening".to_string(), *opening)),
            _ => None,
        })
        .collect();
    for o in &hosted {
        assert!(drawn.contains(o), "{o:?} of {wall:?} is not drawn: {drawn:?}");
    }
}

#[test]
fn the_overall_dimensions_of_the_plan_are_drawn_on_the_sheet_with_their_figures() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let [x0, y0, _, x1, y1, _] = m.assembly_box(&[wall.clone()]).unwrap().unwrap();
    let (id, _) = make_assembly_sheet(&mut m, &[wall], &AssemblyOptions::default(), &ctx).unwrap();
    let c = compose_sheet(&m, id, &ctx).unwrap();
    let plan = m.viewports(id).unwrap().iter().position(|v| matches!(v.1.view, ddc_model::ViewRef::Plan { .. })).unwrap();
    let texts: Vec<&str> = c
        .drawing
        .marks
        .iter()
        .filter(|(vp, _)| *vp == Some(plan))
        .filter_map(|(_, mk)| match mk {
            super::Mark::Text { s, .. } => Some(s.as_str()),
            _ => None,
        })
        .collect();
    // the figures are the drawn extent of the cut (joints add the thickness), in mm
    let figures: Vec<f64> = texts.iter().filter_map(|t| t.parse().ok()).collect();
    for len in [x1 - x0, y1 - y0] {
        assert!(figures.iter().any(|f| (f - len * 1000.0).abs() <= 500.0), "no figure near {len} m on the plan: {texts:?}");
    }
}

fn ids_where(m: &Model, table: &str, col: &str, v: i64) -> Vec<ElKey> {
    let mut st = m.sql().prepare(&format!("SELECT id FROM {table} WHERE {col}=?1")).unwrap();
    let v: Vec<i64> = st.query_map([v], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    v.into_iter().map(|i| (table.to_string(), i)).collect()
}

#[test]
fn the_3d_view_is_drawn_of_the_elements_alone_and_fitted_on_the_paper() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let p = plan_assembly(&m, &[wall.clone()], &AssemblyOptions::default(), &ctx).unwrap();
    let iso = p.iso.as_ref().expect("a wall draws in 3D");
    let all: std::collections::BTreeSet<ElKey> = ids(&m, "wall").into_iter().collect();
    let one = m.draw_view3d_spec(&iso.spec, Some(&[wall.clone()].into_iter().collect())).unwrap();
    let every = m.draw_view3d_spec(&iso.spec, Some(&all)).unwrap();
    assert!(every.prims.len() > one.prims.len() && !one.prims.is_empty());
    let (id, _) = make_assembly_sheet(&mut m, &[wall], &AssemblyOptions::default(), &ctx).unwrap();
    let c = compose_sheet(&m, id, &ctx).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let views = c.placed.iter().filter(|p| matches!(p.kind, super::set::PlacedKind::Viewport(_))).count();
    assert_eq!(views, 5, "plan, two elevations, section and the 3D view");
}

#[test]
fn the_views_of_an_assembly_sheet_follow_the_detail_level_with_the_chosen_element_only() {
    const BOX: &str = "family LodBox\ncategory generic\nhost none\nparam W length type 1m\n\
extrude Block rect(0, 0, W, W) z(0, 1m) show(coarse)\n\
extrude FrameA rect(0, 0, W, 100mm) z(0, 1m) show(medium, fine)\n\
extrude FrameB rect(0, 900mm, W, W) z(0, 1m) show(medium, fine)\n\
extrude Glass rect(0, 400mm, W, 500mm) z(0, 1m) show(fine)\n\
type \"A\" W=1m\n";
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let family = m.load_family_def(BOX, false).unwrap().family;
    let ctype = m.comp_type_id(family, "A").unwrap().unwrap();
    let other = m.add_component(&ddc_model::CompSpec::at(level, ctype, 3.0, 1.0)).unwrap();
    let chosen = m.add_component(&ddc_model::CompSpec::at(level, ctype, 3.0, 5.0)).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let key: ElKey = ("comp".into(), chosen);
    let (sheet, _) = make_assembly_sheet(&mut m, &[key], &AssemblyOptions::default(), &ctx).unwrap();
    let views: Vec<_> = m.viewports(sheet).unwrap().into_iter().filter(|(_, v)| matches!(v.view, ddc_model::ViewRef::View(_))).collect();
    assert_eq!(views.len(), 3, "two elevations and the section");
    let mut lines = |detail: ddc_model::DetailLevel| {
        let mut n = 0;
        for (_, v) in &views {
            let ddc_model::ViewRef::View(id) = v.view else { continue };
            m.edit_view_gfx(ddc_model::ViewKey::Section(id), |g| g.detail = detail).unwrap();
            for p in &super::set::view_drawing(&m, v).unwrap().prims {
                if let Some((table, element)) = owner(p) {
                    assert_eq!((table.as_str(), element), ("comp", chosen), "{detail:?}: {other} is not chosen");
                    n += 1;
                }
            }
        }
        n
    };
    let (coarse, fine) = (lines(ddc_model::DetailLevel::Coarse), lines(ddc_model::DetailLevel::Fine));
    assert!(coarse > 0 && fine > coarse, "{coarse} lines coarse, {fine} fine");
}

#[test]
fn the_parts_list_says_whose_density_the_mass_comes_from() {
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let wall = ids(&m, "wall")[0].clone();
    let note = |m: &Model| super::assembly::parts_table(m, &assembly_key(&[wall.clone()]), &ctx).unwrap().rows[0][5].clone();
    let before = note(&m);
    assert!(!before.is_empty() && !before.contains("(own)"), "{before}");
    let set = ddc_model::MatSet { key: ddc_model::MatKey::Density, si: Some(1234.0), source: "certificate 7".into() };
    m.set_material_values("brick", &[set]).unwrap();
    let after = note(&m);
    assert_eq!(after, "1234 kg/m³ (own): certificate 7");
}

#[test]
fn a_free_solid_gets_a_sheet_with_its_material_and_volume() {
    use ddc_geom::v2;
    use ddc_model::{SolidForm, SolidFrame, SolidSection, SolidSpec};
    let (mut m, _) = building(1).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let level = m.level_list().unwrap()[0].0;
    let square = SolidSection::polygon(vec![v2(0.0, 0.0), v2(0.5, 0.0), v2(0.5, 0.5), v2(0.0, 0.5)]);
    let id = m
        .add_solid(&SolidSpec {
            level,
            name: "block".into(),
            void: false,
            material: "steel;plate".into(),
            ifc: None,
            frame: SolidFrame::default(),
            form: SolidForm::Extrusion { profile: square, start: 0.0, end: 2.0 },
        })
        .unwrap();
    let key: ElKey = ("solid".into(), id);
    let (sheet, _) = make_assembly_sheet(&mut m, &[key.clone()], &AssemblyOptions::default(), &ctx).unwrap();
    assert_eq!(m.viewports(sheet).unwrap().len(), 5);
    let parts = m.assembly_parts(&[key]).unwrap();
    assert_eq!((parts[0].label.as_str(), parts[0].material.as_str()), ("block", "steel"));
    assert!((parts[0].volume - 0.5).abs() < 1e-9, "{}", parts[0].volume);
}
