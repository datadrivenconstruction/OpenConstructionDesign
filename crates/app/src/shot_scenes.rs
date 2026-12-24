// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Acceptance screenshot scenes (`--scene all3d|topo|struct|roof_edges|solids|ifc|tower`): one scene per line.

use ddc_geom::footing::Step;
use ddc_geom::gsolid::{Form, Frame, Section};
use ddc_geom::sweep::SweepKind;
use ddc_geom::{v2, v3};
use ddc_model::{
    BeamJoin, BeamSpec, BraceSpec, ColumnSpec, FootingSpec, Just, LayerSpec, MemberShape, Model,
    PadSpec, RaftSpec, RoofKind, RoofSpec, SkylightSpec, SolidSpec, SweepHost, SweepSpec, TopoSpec,
    WallSpec,
};

use crate::editor::Editor;

/// Elements of an ordinary size for the assembly sheet shots: a 6 m wall with a window and a door,
/// a 0.4 m column, and a second wall; the selection is the wall, the column, or all three.
fn assembly_parts(ed: &mut Editor, name: &str) -> Result<(), String> {
    use crate::editor::{bodies::BodyKind, Sel};
    use ddc_model::OpeningSpec;
    let e = |e: ddc_model::Error| e.to_string();
    let (level, wall_type) = (ed.level, ed.types[0].id);
    let m = &mut ed.model;
    let wall = |m: &mut Model, a, b| m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None });
    let w1 = wall(m, (0.0, 0.0), (6.0, 0.0)).map_err(e)?;
    let w2 = wall(m, (6.0, 0.0), (6.0, 4.0)).map_err(e)?;
    let opening = |along: f64, width: f64, sill: f64, height: f64, kind: &str| OpeningSpec { along, width, sill, height, kind: kind.into() };
    m.add_opening_with(w1, &opening(1.0, 1.5, 0.9, 1.5, "window"), Default::default()).map_err(e)?;
    m.add_opening_with(w1, &opening(3.8, 0.9, 0.0, 2.1, "door"), Default::default()).map_err(e)?;
    let ct = m.add_member_type("C 400x400", &MemberShape::Rect { b: 0.4, h: 0.4 }, "Concrete").map_err(e)?;
    let col = column(m, level, ct, (8.0, 2.0)).map_err(e)?;
    ed.reload().map_err(e)?;
    ed.selection = match name {
        "assembly_wall" => vec![Sel::Wall(w1)],
        "assembly_column" => vec![Sel::Body(BodyKind::Column, col)],
        _ => vec![Sel::Wall(w1), Sel::Wall(w2), Sel::Body(BodyKind::Column, col)],
    };
    Ok(())
}

/// One instance of a family of several parts, selected for the assembly sheet shots.
fn assembly_family(ed: &mut Editor, text: &str) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let level = ed.level;
    let fid = ed.model.load_family(text).map_err(e)?;
    let ct = ed.model.comp_types(fid).map_err(e)?.first().ok_or("no type")?.0;
    let id = ed.model.add_component(&ddc_model::CompSpec::at(level, ct, 0.0, 0.0)).map_err(e)?;
    ed.reload().map_err(e)?;
    ed.selection = vec![crate::editor::Sel::Comp(id)];
    Ok(())
}

/// The sheet of the selected family with its parts drawn half as far apart.
fn assembly_half(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let id = match ed.selection.first() {
        Some(crate::editor::Sel::Comp(id)) => *id,
        _ => return Err("no family selected".into()),
    };
    let sheet = crate::sheet_view::assembly::make(ed, &[("comp".to_string(), id)], None, None)?;
    let mut def = ed.model.sheet(sheet).map_err(e)?;
    def.fields.insert(ddc_io::sheets::EXPLODE_FIELD.into(), "0.5".into());
    ed.model.update_sheet(sheet, &def).map_err(e)?;
    ed.reload().map_err(e)
}

/// Seeded model text in the run language, from the same catalog as the app demo seed.
/// Two asymmetric family doors on three walls: as placed, hand flipped, side flipped.
fn door_flip(ed: &mut Editor) -> Result<(), String> {
    use ddc_model::Swing;
    const HANDLE: &str = "ddcf 4\nfamily Handle door\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\nextrude Leaf rect(-450mm, -20mm, 450mm, 20mm) z(10mm, Height)\nextrude Handle rect(250mm, 20mm, 400mm, 110mm) z(1000mm, 1100mm)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(0, Height)\ntype \"Standard\"\n";
    const SLIDING: &str = "ddcf 4\nfamily Sliding leaf\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\nextrude Leaf rect(-450mm, 20mm, 50mm, 60mm) z(10mm, Height)\nextrude Grip rect(-20mm, 60mm, 20mm, 120mm) z(800mm, 1300mm)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(0, Height)\ntype \"Standard\"\n";
    let e = |x: ddc_model::Error| x.to_string();
    let level = ed.level;
    let m = &mut ed.model;
    let wt = m.add_wall_type("W100", &[LayerSpec { material: "Concrete".into(), thickness: 0.1 }]).map_err(e)?;
    let mut types = vec![];
    for def in [HANDLE, SLIDING] {
        let f = m.load_family(def).map_err(e)?;
        types.push(m.comp_types(f).map_err(e)?[0].0);
    }
    let flips = [Swing::default(), Swing { side: false, hinge: true }, Swing { side: true, hinge: false }];
    for (row, swing) in flips.into_iter().enumerate() {
        let y = -3.0 * row as f64;
        let wall = m
            .add_wall(&WallSpec { a: (0.0, y), b: (5.0, y), level, base_offset: 0.0, height: 2.4, wall_type: wt, offset0: None })
            .map_err(e)?;
        for (k, ctype) in types.iter().enumerate() {
            let (o, _) = m.add_opening_component(wall, *ctype, 1.2 + 2.4 * k as f64, Swing::default()).map_err(e)?;
            m.set_opening_swing(o, swing).map_err(e)?;
        }
    }
    ed.reload().map_err(e)
}

/// A plan sheet of one wall: family swing door, family sliding door, family window, plain door.
fn door_symbol(ed: &mut Editor) -> Result<(), String> {
    use ddc_model::{OpeningSpec, SheetDef, Swing, ViewRef, ViewportDef};
    let e = |x: ddc_model::Error| x.to_string();
    let level = ed.level;
    let m = &mut ed.model;
    let wt = m.add_wall_type("W200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).map_err(e)?;
    let wall = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .map_err(e)?;
    for (name, x) in [("Single Swing Door", 1.2), ("Sliding Door", 3.8), ("Casement Window 1 Light", 6.4)] {
        let f = m.load_library_family(name).map_err(e)?;
        let ctype = m.comp_types(f).map_err(e)?[0].0;
        m.add_opening_component(wall, ctype, x, Swing::default()).map_err(e)?;
    }
    m.add_opening(wall, &OpeningSpec { along: 8.2, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }).map_err(e)?;
    let mut def = SheetDef::new("A-01", "Plan");
    def.paper = "A4".into();
    let sheet = m.add_sheet(&def).map_err(e)?;
    let view = ViewRef::Plan { level, cut: 1.2 };
    m.add_viewport(&ViewportDef { sheet, view, scale: 50.0, center: (148.0, 110.0), crop: None, title: "Plan".into() }).map_err(e)?;
    ed.reload().map_err(e)
}

fn t(key: &str) -> String {
    crate::tr(key, &[])
}

const W: f64 = 12.0;
const D: f64 = 8.0;

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

fn gable(m: &mut Model, level: i64, offset: f64, x0: f64) -> Result<i64, ddc_model::Error> {
    let st = m.add_slab_type(
        "Roof",
        &[LayerSpec {
            material: "roofing".into(),
            thickness: 0.2,
        }],
    )?;
    m.add_roof(&RoofSpec {
        level,
        slab_type: st,
        offset,
        overhang: 0.5,
        fascia: 0.2,
        kind: RoofKind::Footprint {
            ring: rect(x0, 0.0, W, D),
            slopes: vec![Some(25.0), None, Some(25.0), None],
            mansard: None,
        },
    })
}

fn boxed(ed: &mut Editor, h: f64) -> Result<Vec<i64>, ddc_model::Error> {
    let (level, wall_type) = (ed.level, ed.types[0].id);
    [
        ((0.0, 0.0), (W, 0.0)),
        ((W, 0.0), (W, D)),
        ((W, D), (0.0, D)),
        ((0.0, D), (0.0, 0.0)),
    ]
    .iter()
    .map(|&(a, b)| {
        ed.model.add_wall(&WallSpec {
            a,
            b,
            level,
            base_offset: 0.0,
            height: h,
            wall_type,
            offset0: None,
        })
    })
    .collect()
}

fn column(m: &mut Model, level: i64, t: i64, at: (f64, f64)) -> Result<i64, ddc_model::Error> {
    m.add_column(&ColumnSpec {
        level,
        top_level: None,
        member_type: t,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset: 3.3,
        rotation: 0.0,
        top_at: None,
    })
}

/// Office tower for the render shots: ten storeys of concrete floors behind glazed curtain
/// walls on all four sides (mullions every 1.5 m, a transom at every floor).
fn tower(ed: &mut Editor) -> Result<(), String> {
    use ddc_model::{CurtainSpec, GridLines, MullionSection, SlabSpec};
    let e = |e: ddc_model::Error| e.to_string();
    let lv = ed.level;
    let (w, d, storey, n) = (24.0, 16.0, 3.6, 10);
    let m = &mut ed.model;
    let floor = LayerSpec { material: "concrete".into(), thickness: 0.3 };
    let st = m.add_slab_type("Floor", &[floor]).map_err(e)?;
    for k in 0..=n {
        let outer = rect(0.0, 0.0, w, d);
        m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: f64::from(k) * storey, outer, holes: vec![] })
            .map_err(e)?;
    }
    let mull = MullionSection::Rect { w: 0.06, d: 0.15 };
    for (a, b) in [((0.0, 0.0), (w, 0.0)), ((w, 0.0), (w, d)), ((w, d), (0.0, d)), ((0.0, d), (0.0, 0.0))] {
        m.add_curtain_wall(&CurtainSpec {
            level: lv,
            name: String::new(),
            a,
            b,
            bulge: 0.0,
            base_offset: 0.0,
            height: f64::from(n) * storey,
            u: GridLines::Spacing(1.5),
            v: GridLines::Spacing(storey),
            interior: mull,
            border: mull,
            lines: Default::default(),
            top: vec![],
        })
        .map_err(e)?;
    }
    ed.reload().map_err(e)?;
    ed.selection.clear();
    Ok(())
}

/// Layered walls with windows and doors: a long one made of three pieces, one across, an arc.
fn wall_finish(ed: &mut Editor) -> Result<(), String> {
    use ddc_model::OpeningSpec;
    let e = |e: ddc_model::Error| e.to_string();
    let lv = ed.level;
    let m = &mut ed.model;
    let ls = [("facade render", 0.02), ("mineral wool", 0.16), ("brick", 0.24), ("plaster", 0.015)]
        .map(|(n, thickness)| LayerSpec { material: n.into(), thickness });
    let wt = m.add_wall_type("Finish wall", &ls).map_err(e)?;
    let spec = |a, b| WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.2, wall_type: wt, offset0: None };
    let mut ids = vec![];
    for (a, b) in [((0.0, 0.0), (7.0, 0.0)), ((7.0, 0.0), (13.0, 0.0)), ((13.0, 0.0), (20.0, 0.0)), ((0.0, 8.0), (0.0, 0.0))] {
        ids.push(m.add_wall(&spec(a, b)).map_err(e)?);
    }
    ids.push(m.add_arc_wall(&spec((20.0, 0.0), (27.0, 7.0)), 0.41).map_err(e)?);
    for id in ids {
        for (along, width, sill, height, kind) in [(1.0, 1.2, 0.9, 1.4, "window"), (2.9, 1.0, 0.0, 2.2, "door"), (4.5, 1.2, 0.9, 1.4, "window")] {
            m.add_opening(id, &OpeningSpec { along, width, sill, height, kind: kind.into() }).map_err(e)?;
        }
    }
    ed.reload().map_err(e)?;
    ed.selection.clear();
    Ok(())
}

/// A long street front: layered walls, three rows of windows and a door in every third bay.
fn street(ed: &mut Editor) -> Result<(), String> {
    use ddc_model::{OpeningSpec, SlabSpec};
    let e = |e: ddc_model::Error| e.to_string();
    let lv = ed.level;
    let (w, d, storey, bays) = (48.0, 11.0, 3.2, 16);
    let m = &mut ed.model;
    let ls = [("facade render", 0.02), ("mineral wool", 0.16), ("brick", 0.24), ("plaster", 0.015)]
        .map(|(n, thickness)| LayerSpec { material: n.into(), thickness });
    let wt = m.add_wall_type("Street front", &ls).map_err(e)?;
    let st = m.add_slab_type("Floor", &[LayerSpec { material: "concrete".into(), thickness: 0.25 }]).map_err(e)?;
    for k in 0..=3 {
        let outer = rect(0.0, 0.0, w, d);
        m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: f64::from(k) * storey, outer, holes: vec![] })
            .map_err(e)?;
    }
    let c = [(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)];
    let mut front = None;
    for k in 0..4 {
        let (a, b) = (c[k], c[(k + 1) % 4]);
        let height = 3.0 * storey + 0.6;
        let id = m
            .add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height, wall_type: wt, offset0: None })
            .map_err(e)?;
        front.get_or_insert(id);
    }
    let bay = w / f64::from(bays);
    for k in 0..bays * 3 {
        let (row, col) = (k / bays, k % bays);
        let door = row == 0 && col % 3 == 1;
        let width = if door { 1.1 } else { 1.4 };
        let o = OpeningSpec {
            along: (f64::from(col) + 0.5) * bay - width * 0.5,
            width,
            sill: f64::from(row) * storey + if door { 0.0 } else { 0.9 },
            height: if door { 2.3 } else { 1.6 },
            kind: if door { "door" } else { "window" }.into(),
        };
        m.add_opening(front.unwrap_or_default(), &o).map_err(e)?;
    }
    ed.reload().map_err(e)?;
    ed.selection.clear();
    Ok(())
}

/// A 3 x 3 m steel frame with a connection at every node: plates, bolts and welds in 3D.
fn welds(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let l0 = ed.level;
    let m = &mut ed.model;
    let col_t = m.add_member_type("CHS 168x8", &MemberShape::Pipe { d: 0.1683, t: 0.008 }, "S355").map_err(e)?;
    let ring_t = m
        .add_member_type("IPE 200", &MemberShape::I { h: 0.2, b: 0.1, tw: 0.0056, tf: 0.0085 }, "S355")
        .map_err(e)?;
    let corners = [(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)];
    let cs: Vec<ColumnSpec> = corners
        .iter()
        .map(|&at| ColumnSpec {
            level: l0,
            top_level: None,
            member_type: col_t,
            structural: true,
            at,
            base_offset: 0.0,
            top_offset: 3.2,
            rotation: 0.0,
            top_at: None,
        })
        .collect();
    m.add_columns(&cs).map_err(e)?;
    let beam = |a: (f64, f64, f64), b: (f64, f64, f64)| BeamSpec {
        top_level: None,
        level: l0,
        member_type: ring_t,
        a,
        b,
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::None,
        join_end: BeamJoin::None,
    };
    let bs: Vec<BeamSpec> = (0..4)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            beam((a.0, a.1, 2.4), (b.0, b.1, 2.4))
        })
        .collect();
    m.add_beams(&bs).map_err(e)?;
    let all = m.steel_conn_candidates(None, Some(l0)).map_err(e)?;
    m.add_steel_conns(&all).map_err(e)?;
    ed.reload().map_err(e)?;
    ed.selection.clear();
    Ok(())
}

/// Walls, roof, columns and MEP together; two walls removed and the roof covers half the plan
/// so the MEP is visible.
fn all3d(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    crate::mep3d::demo(ed)?;
    let level = ed.level;
    let open: Vec<i64> = ed.walls.iter().take(2).map(|w| w.id).collect();
    ed.model.delete_walls(&open).map_err(e)?;
    let m = &mut ed.model;
    let t = m
        .add_member_type(
            "C 300x300",
            &MemberShape::Rect { b: 0.3, h: 0.3 },
            "Concrete",
        )
        .map_err(e)?;
    for at in [(0.0, 0.0), (6.0, 0.0), (W, 0.0), (W, 4.0), (W, D)] {
        column(m, level, t, at).map_err(e)?;
    }
    gable(m, level, 3.6, W / 2.0).map_err(e)?;
    ed.reload().map_err(e)?;
    ed.selection.clear();
    Ok(())
}

fn topo(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let hill = |x: f64, y: f64| {
        let d = ((x - 20.0).powi(2) + (y - 22.0).powi(2)) / 180.0;
        3.0 * (-d).exp() + 0.05 * x
    };
    let mut points = vec![];
    for j in 0..13 {
        for i in 0..13 {
            let (x, y) = (i as f64 * 3.0, j as f64 * 3.0);
            points.push((x, y, hill(x, y)));
        }
    }
    let m = &mut ed.model;
    let id = m
        .add_toposolid(&TopoSpec {
            name: t("shot_scenes.site"),
            thickness: 2.0,
            material: "earth".into(),
            points,
            ..Default::default()
        })
        .map_err(e)?;
    m.add_topo_region(id, &t("shot_scenes.lawn"), "grass", &rect(24.0, 3.0, 34.0, 12.0))
        .map_err(e)?;
    m.add_pad(&PadSpec {
        topo: id,
        name: t("shot_scenes.pad"),
        elevation: 1.0,
        slope: 0.0,
        thickness: 0.3,
        material: "gravel".into(),
        outline: rect(6.0, 6.0, 15.0, 13.0),
    })
    .map_err(e)?;
    ed.reload().map_err(e)
}

/// Round brick columns on flat ground beside water: pictures on round bodies, ripples and mist.
fn round_water(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let level = ed.level;
    let m = &mut ed.model;
    let points = (0..5).flat_map(|j| (0..5).map(move |i| (f64::from(i) * 12.0 - 8.0, f64::from(j) * 12.0 - 8.0, 0.0))).collect();
    let id = m
        .add_toposolid(&TopoSpec { name: t("shot_scenes.site"), thickness: 2.0, material: "earth".into(), points, ..Default::default() })
        .map_err(e)?;
    m.add_topo_region(id, &t("shot_scenes.pad"), "water", &rect(-2.0, 6.0, 30.0, 34.0)).map_err(e)?;
    let brick = m.add_member_type("Brick D1600", &MemberShape::Circle { d: 1.6 }, "Brick").map_err(e)?;
    for x in [2.0, 7.0, 12.0] {
        m.add_column(&ColumnSpec {
            level,
            top_level: None,
            member_type: brick,
            structural: true,
            at: (x, 2.0),
            base_offset: 0.0,
            top_offset: 4.0 + x / 4.0,
            rotation: 0.0,
            top_at: None,
        })
        .map_err(e)?;
    }
    ed.reload().map_err(e)
}

/// Flat ground for the picture scenes, water beyond `shore` when given.
fn flat_ground(m: &mut Model, shore: Option<f64>) -> Result<(), ddc_model::Error> {
    let points = (0..5).flat_map(|j| (0..5).map(move |i| (f64::from(i) * 20.0 - 30.0, f64::from(j) * 20.0 - 40.0, 0.0))).collect();
    let id = m.add_toposolid(&TopoSpec { name: t("shot_scenes.site"), thickness: 2.0, material: "earth".into(), points, ..Default::default() })?;
    if let Some(y) = shore {
        m.add_topo_region(id, &t("shot_scenes.pad"), "water", &rect(-28.0, -38.0, 48.0, y))?;
    }
    Ok(())
}

/// A body of revolution about an axis leaning `lean` radians: rings of (radius, height).
fn lathe(at: (f64, f64), lean: f64, rings: &[(f64, f64)]) -> ddc_geom::mesh::Mesh {
    const N: u32 = 48;
    let mut positions = vec![];
    for &(r, z) in rings {
        for k in 0..N {
            let a = std::f64::consts::TAU * f64::from(k) / f64::from(N);
            let (x, y) = (r * a.cos(), r * a.sin());
            positions.push(v3(at.0 + x * lean.cos() + z * lean.sin(), at.1 + y, z * lean.cos() - x * lean.sin()));
        }
    }
    let mut triangles = vec![];
    for i in 0..rings.len() as u32 - 1 {
        for k in 0..N {
            let (p, q) = (i * N + k, i * N + (k + 1) % N);
            triangles.extend([[p, q, q + N], [p, q + N, p + N]]);
        }
    }
    let face_of = vec![0; triangles.len()];
    ddc_geom::mesh::Mesh { positions, triangles, face_of }
}

/// Round things to judge the pictures on: brick and tile columns (the tiles turned 30 degrees),
/// a tiled pipe, a sphere, a vase and a leaning cylinder of brick.
fn judge_round(ed: &mut Editor) -> Result<(), String> {
    use ddc_model::{MaterialTexture, MepDomain, MepSection, MepShape, MeshScope, PipeMaterial, RunSpec, SystemKind};
    let e = |e: ddc_model::Error| e.to_string();
    let level = ed.level;
    let m = &mut ed.model;
    flat_ground(m, None).map_err(e)?;
    let brick = m.add_member_type("Brick D1600", &MemberShape::Circle { d: 1.6 }, "Brick").map_err(e)?;
    let tiled = m.add_member_type("Tiled D1200", &MemberShape::Circle { d: 1.2 }, "Ceramic").map_err(e)?;
    column(m, level, brick, (0.0, 0.0)).map_err(e)?;
    column(m, level, tiled, (2.4, 0.0)).map_err(e)?;
    // the same tiles not turned: rows level, joints upright
    let straight = m.add_member_type("Level D1200", &MemberShape::Circle { d: 1.2 }, "Ceramic level").map_err(e)?;
    column(m, level, straight, (-2.4, 0.0)).map_err(e)?;
    m.set_material_texture("Ceramic level", Some((MaterialTexture::builtin("tile", 0.5), None))).map_err(e)?;
    let mut turned = MaterialTexture::builtin("tile", 0.5);
    turned.rotation_deg = 30.0;
    m.set_material_texture("Ceramic", Some((turned, None))).map_err(e)?;
    let sys = m.add_mep_system("s", SystemKind::ColdWater).map_err(e)?;
    let mut run = RunSpec::new(sys, level, MepSection::new(MepDomain::Pipe, MepShape::Round { d: 0.6 }), vec![(4.4, 0.0, 0.0), (4.4, 0.0, 3.3)]);
    run.material = Some(PipeMaterial::ALL[0]);
    m.add_mep_run(&run).map_err(e)?;
    m.set_material_texture(PipeMaterial::ALL[0].name(), Some((MaterialTexture::builtin("tile", 0.3), None))).map_err(e)?;
    let ball: Vec<(f64, f64)> = (0..=24).map(|i| {
        let a = std::f64::consts::PI * f64::from(i) / 24.0;
        (0.9 * a.sin().max(0.01), 0.9 - 0.9 * a.cos())
    }).collect();
    let vase: Vec<(f64, f64)> = (0..=24).map(|i| {
        let t = f64::from(i) / 24.0;
        (0.6 + 0.3 * (t * std::f64::consts::TAU).sin(), 3.0 * t)
    }).collect();
    for (name, mesh) in [
        ("sphere", lathe((6.4, 0.0), 0.0, &ball)),
        ("vase", lathe((8.8, 0.0), 0.0, &vase)),
        ("leaning", lathe((10.6, 0.0), 0.45, &[(0.55, 0.0), (0.55, 1.1), (0.55, 2.2), (0.55, 3.3)])),
    ] {
        let id = m.add_mesh(Some(level), "generic", name, &mesh).map_err(e)?;
        m.set_mesh_material(MeshScope::Element, &[id.to_string()], Some("Brick")).map_err(e)?;
    }
    ed.reload().map_err(e)
}

/// A brick house with windows right at the water.
fn judge_water(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let level = ed.level;
    let m = &mut ed.model;
    flat_ground(m, Some(-1.0)).map_err(e)?;
    let wall_type = m.add_wall_type("Brick wall", &[LayerSpec { material: "Brick".into(), thickness: 0.3 }]).map_err(e)?;
    let (w, d) = (14.0, 8.0);
    for (k, (a, b)) in [((0.0, 0.0), (w, 0.0)), ((w, 0.0), (w, d)), ((w, d), (0.0, d)), ((0.0, d), (0.0, 0.0))].into_iter().enumerate() {
        let wall = m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).map_err(e)?;
        if k == 0 {
            for i in 0..4 {
                let o = ddc_model::OpeningSpec { along: 2.0 + 3.3 * f64::from(i), width: 1.4, sill: 1.0, height: 1.6, kind: "window".into() };
                m.add_opening(wall, &o).map_err(e)?;
            }
        }
    }
    ed.reload().map_err(e)
}

/// The mortar joints of the built-in brick as a relief map, made here from its heights.
fn joint_relief(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let px = ddc_render::texture::LAYER_PX;
    let brick = ddc_render::texture::TexLayer::builtin("brick", None, 0.0).ok_or("no brick")?;
    let height = |x: u32, y: u32| f32::from(brick.rgba[(((y % px) * px + x % px) * 4 + 3) as usize]) / 255.0;
    let mut data = Vec::with_capacity((px * px * 4) as usize);
    for y in 0..px {
        for x in 0..px {
            let dx = height(x + 1, y) - height(x + px - 1, y);
            let dy = height(x, y + 1) - height(x, y + px - 1);
            let byte = |v: f32| (128.0 + 127.0 * (v * 2.5).clamp(-0.8, 0.8)) as u8;
            // up in the picture is against y
            data.extend([byte(-dx), byte(dy), 220, 255]);
        }
    }
    let mut bytes = vec![];
    {
        let mut enc = png::Encoder::new(&mut bytes, px, px);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().and_then(|mut w| w.write_image_data(&data)).map_err(|e| e.to_string())?;
    }
    let tex = ddc_model::MaterialTexture::builtin("brick", 0.6);
    ed.model.set_material_texture("Brick", Some((tex, None))).map_err(e)?;
    ed.model.set_material_map("Brick", ddc_model::SurfaceMap::Normal, Some(bytes)).map_err(e)?;
    ed.reload().map_err(e)
}

/// Frame: columns on pad footings, beams, bracing, pile-cap slab.
fn structure(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let level = ed.level;
    let m = &mut ed.model;
    let ct = m
        .add_member_type(
            "C 400x400",
            &MemberShape::Rect { b: 0.4, h: 0.4 },
            "Concrete",
        )
        .map_err(e)?;
    let bt = m
        .add_member_type(
            "B 250x450",
            &MemberShape::Rect { b: 0.25, h: 0.45 },
            "Steel",
        )
        .map_err(e)?;
    let br = m
        .add_member_type(
            "X 120x120",
            &MemberShape::Rect { b: 0.12, h: 0.12 },
            "Steel",
        )
        .map_err(e)?;
    let spots = [
        (0.0, 0.0),
        (6.0, 0.0),
        (12.0, 0.0),
        (0.0, 6.0),
        (6.0, 6.0),
        (12.0, 6.0),
    ];
    for at in spots {
        let c = column(m, level, ct, at).map_err(e)?;
        m.add_footing(&FootingSpec {
            level,
            column: Some(c),
            at,
            rotation: 0.0,
            round: false,
            steps: vec![
                Step {
                    w: 2.0,
                    l: 2.0,
                    h: 0.4,
                },
                Step {
                    w: 1.2,
                    l: 1.2,
                    h: 0.4,
                },
            ],
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .map_err(e)?;
    }
    let beam = |a: (f64, f64), b: (f64, f64)| BeamSpec {
        top_level: None,
        level,
        member_type: bt,
        a: (a.0, a.1, 3.6),
        b: (b.0, b.1, 3.6),
        bulge: 0.0,
        yjust: Just::default(),
        zjust: Just::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::default(),
        join_end: BeamJoin::default(),
    };
    for (a, b) in [
        ((0.0, 0.0), (6.0, 0.0)),
        ((6.0, 0.0), (12.0, 0.0)),
        ((0.0, 6.0), (6.0, 6.0)),
        ((6.0, 6.0), (12.0, 6.0)),
        ((0.0, 0.0), (0.0, 6.0)),
        ((12.0, 0.0), (12.0, 6.0)),
    ] {
        m.add_beam(&beam(a, b)).map_err(e)?;
    }
    for (a, b) in [
        ((0.0, 0.0, 0.3), (6.0, 0.0, 3.3)),
        ((6.0, 0.0, 0.3), (0.0, 0.0, 3.3)),
        ((12.0, 0.0, 0.3), (12.0, 6.0, 3.3)),
    ] {
        m.add_brace(&BraceSpec {
            level,
            member_type: br,
            a,
            b,
            start: None,
            end: None,
            rotation: 0.0,
        })
        .map_err(e)?;
    }
    m.add_raft(&RaftSpec {
        level,
        ring: rect(16.0, -1.0, 24.0, 7.0),
        thickness: 0.4,
        edge_width: 0.6,
        edge_depth: 0.4,
        top_offset: 0.0,
        material: "Concrete".into(),
    })
    .map_err(e)?;
    ed.reload().map_err(e)
}

fn roof_edges(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    boxed(ed, 3.0).map_err(e)?;
    let level = ed.level;
    let m = &mut ed.model;
    let roof = gable(m, level, 3.0, 0.0).map_err(e)?;
    for (kind, profile, rakes) in [
        (SweepKind::Fascia, "fascia_200", true),
        (SweepKind::Gutter, "gutter_half_round_150", false),
    ] {
        m.add_sweep(&SweepSpec {
            kind,
            profile: profile.into(),
            host: SweepHost::Roof { roof, rakes },
            side: 1,
            z: 0.0,
            dx: 0.0,
            dy: 0.0,
            material: None,
        })
        .map_err(e)?;
    }
    m.add_skylight(&SkylightSpec {
        roof,
        center: (4.0, 2.0),
        width: 1.2,
        length: 1.6,
        curb: 0.15,
    })
    .map_err(e)?;
    ed.reload().map_err(e)
}

/// Stones before and after their edges are worked: sharp, chamfered, rounded, one with an opening.
fn edged_stones(ed: &mut Editor) -> Result<(), String> {
    let level = ed.level;
    let rect = |x0: f64, y0: f64, w: f64, h: f64| vec![v2(x0, y0), v2(x0 + w, y0), v2(x0 + w, y0 + h), v2(x0, y0 + h)];
    for (i, cut) in [None, Some(true), Some(false), Some(true)].into_iter().enumerate() {
        let mut profile = Section::polygon(rect(0.0, 0.0, 0.6, 0.4));
        if i == 3 {
            profile.holes = vec![Section::polygon(rect(0.15, 0.1, 0.3, 0.2)).outer];
        }
        let form = match cut {
            None => Form::Extrusion { profile, start: 0.0, end: 0.25 },
            Some(chamfer) => Form::Edged {
                profile,
                start: 0.0,
                end: 0.25,
                edges: ddc_geom::gsolid::EdgeCut { chamfer, size: 0.025, top: true, bottom: false, sides: true, along: None },
            },
        };
        ed.model
            .add_solid(&SolidSpec {
                level,
                name: t("shot_scenes.block"),
                void: false,
                material: "Concrete".into(),
                ifc: None,
                frame: Frame { o: v3(i as f64 * 0.8, 0.0, 0.0), ..Frame::default() },
                form,
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Solids and voids: a cube with a prism void cut by its host, a wall with a void.
fn solids(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let level = ed.level;
    let wall_type = ed.types[0].id;
    let m = &mut ed.model;
    let square = |x0: f64, y0: f64, s: f64| {
        Section::polygon(vec![
            v2(x0, y0),
            v2(x0 + s, y0),
            v2(x0 + s, y0 + s),
            v2(x0, y0 + s),
        ])
    };
    let solid = |name: &str, void: bool, profile: Section, start: f64, end: f64| SolidSpec {
        level,
        name: name.into(),
        void,
        material: "Concrete".into(),
        ifc: None,
        frame: Frame::default(),
        form: Form::Extrusion {
            profile,
            start,
            end,
        },
    };
    let body = m
        .add_solid(&solid(&t("shot_scenes.block"), false, square(0.0, 0.0, 4.0), 0.0, 3.0))
        .map_err(e)?;
    let hole = m
        .add_solid(&solid(&t("shot_scenes.void"), true, square(1.2, 1.2, 1.6), 1.0, 4.0))
        .map_err(e)?;
    m.set_solid_hosts(hole, &[("solid".to_string(), body)])
        .map_err(e)?;
    m.add_solid(&SolidSpec {
        frame: Frame {
            o: v3(8.0, 0.0, 0.0),
            ..Frame::default()
        },
        ..solid(&t("shot_scenes.tower"), false, square(0.0, 0.0, 2.0), 0.0, 5.0)
    })
    .map_err(e)?;
    let w = m
        .add_wall(&WallSpec {
            a: (0.0, 6.0),
            b: (10.0, 6.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .map_err(e)?;
    let cut = m
        .add_solid(&solid(&t("shot_scenes.wall_void"), true, square(4.0, 5.2, 1.6), 0.8, 2.4))
        .map_err(e)?;
    m.set_solid_hosts(cut, &[("wall".to_string(), w)])
        .map_err(e)?;
    ed.reload().map_err(e)
}

/// Sample project via exchange: export and import into an empty model.
fn ifc(ed: &mut Editor) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let src = crate::help::sample::build(false).map_err(e)?;
    let text = ddc_io::ifc::export_ifc(&src).map_err(|e| e.to_string())?;
    ddc_io::ifc::import_ifc(&mut ed.model, text.as_bytes()).map_err(|e| e.to_string())?;
    if let Some(l) = crate::help::sample::first_level(&ed.model) {
        ed.level = l;
    }
    ed.reload().map_err(e)
}

/// false — the name is not in this list.
/// Ids made by the `elems` scene, for `--select-elem`.
pub static ELEMS: std::sync::Mutex<Vec<(&'static str, i64)>> = std::sync::Mutex::new(Vec::new());

/// Roof, stair, railing, shaft, grid and a bent duct run (one fitting) for the selection shots.
fn elems(ed: &mut Editor) -> Result<(), String> {
    use ddc_model::*;
    let e = |e: ddc_model::Error| e.to_string();
    let (lv, wt) = (ed.level, ed.types[0].id);
    let top = ed.model.add_level(&t("sketch_edit.seed_level2"), 3.0).map_err(e)?;
    let m = &mut ed.model;
    for (a, b) in [((0.0, 0.0), (W, 0.0)), ((W, 0.0), (W, D)), ((W, D), (0.0, D)), ((0.0, D), (0.0, 0.0))] {
        m.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
            .map_err(e)?;
    }
    let mut ids = vec![("roof", gable(m, lv, 3.0, 0.0).map_err(e)?)];
    let mut st = StairSpec::straight(lv, top, (1.0, 1.0), 0.0);
    st.stringer = Some((0.05, 0.3));
    ids.push(("stair", m.add_stair(&st).map_err(e)?));
    let r = m.add_railing(&RailingSpec::new(lv, RailingHost::Path(vec![(5.0, 1.0, 0.0), (9.0, 1.0, 0.0), (9.0, 4.0, 0.0)])))
        .map_err(e)?;
    ids.push(("railing", r));
    let sh = m.add_shaft(&ShaftSpec {
        level: lv,
        top_level: top,
        base_offset: 0.0,
        top_offset: 0.0,
        ring: rect(9.0, 5.0, 11.0, 7.0),
    })
    .map_err(e)?;
    ids.push(("shaft", sh));
    ids.push(("grid", m.add_grid(&GridSpec::line("A", (-1.0, -2.0), (-1.0, D + 2.0))).map_err(e)?));
    let sys = m.add_mep_system("s", SystemKind::SupplyAir).map_err(e)?;
    let mut duct = MepSection::new(MepDomain::Duct, MepShape::Rect { w: 0.5, h: 0.25 });
    duct.wall = 0.001;
    m.add_mep_run(&RunSpec::new(sys, lv, duct, vec![(2.0, 6.0, 2.6), (6.0, 6.0, 2.6), (6.0, 7.5, 2.6)]))
        .map_err(e)?;
    *ELEMS.lock().unwrap() = ids;
    ed.reload().map_err(e)
}

/// Railings round a floor and its opening, along a ramp and up two spiral stairs; with `edited`
/// the hosts are reshaped after the railings were made. The stairs are left selected.
fn hosted_rails(ed: &mut Editor, edited: bool) -> Result<(), String> {
    use ddc_model::*;
    let e = |e: ddc_model::Error| e.to_string();
    let lv = ed.level;
    let top = ed.model.add_level(&t("sketch_edit.seed_level2"), 3.0).map_err(e)?;
    let m = &mut ed.model;
    let st = m.add_slab_type("Slab", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).map_err(e)?;
    let hole = |x: f64| vec![rect(x, 2.0, x + 2.0, 4.0)];
    let slab = SlabSpec { level: lv, slab_type: st, offset: 0.0, outer: rect(0.0, 0.0, 8.0, 6.0), holes: hole(3.0) };
    let slab = m.add_slab(&slab).map_err(e)?;
    let mut rs = RampSpec::new(lv, None, vec![(0.0, -3.0), (8.0, -3.0)]);
    rs.top_offset = 0.6;
    m.fit_ramp(&mut rs).map_err(e)?;
    let ramp = m.add_ramp(&rs).map_err(e)?;
    let mut stairs = vec![];
    for (y, post) in [(1.0, true), (5.5, false)] {
        let mut s = StairSpec::straight(lv, top, (12.0, y), 0.0);
        s.shape = StairShape::Spiral { radius: 1.4, core: 0.1, turn: std::f64::consts::TAU };
        s.post = post;
        stairs.push((m.add_stair(&s).map_err(e)?, s));
    }
    for (line, ends) in [(0, Some([(0.0, 3.0), (8.0, 3.0)])), (1, None)] {
        let host = m.railing_edge("slab", slab, line, ends).map_err(e)?;
        m.add_railing(&RailingSpec::new(lv, host)).map_err(e)?;
    }
    m.add_side_railings("ramp", ramp, &RailingSpec::new(lv, RailingHost::Path(vec![]))).map_err(e)?;
    for (id, _) in &stairs {
        let side = m.railing_side("stair", *id).map_err(e)?;
        let host = m.railing_edge("stair", *id, side, None).map_err(e)?;
        m.add_railing(&RailingSpec::new(lv, host)).map_err(e)?;
    }
    if edited {
        let outer = [(0.0, 0.0), (6.0, -1.5), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
        m.set_slab_boundary(slab, &outer, &hole(5.0)).map_err(e)?;
        rs.path = vec![(-2.0, -4.0), (5.0, -4.0), (5.0, -9.0)];
        rs.width = 1.8;
        m.fit_ramp(&mut rs).map_err(e)?;
        m.update_ramp(ramp, &rs).map_err(e)?;
        for (id, s) in &mut stairs {
            s.shape = StairShape::Spiral { radius: 1.9, core: 0.1, turn: 0.75 * std::f64::consts::TAU };
            m.update_stair(*id, s).map_err(e)?;
        }
    }
    ed.reload().map_err(e)?;
    ed.selection = stairs.iter().filter_map(|s| crate::editor::structx::sel("stair", s.0)).collect();
    Ok(())
}

/// Outline of the spiked floor: a 45-degree run out to a tip and nearly straight back.
fn spiked_ring() -> Vec<(f64, f64)> {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let c = 4.0 - s * 1.5;
    [(1., 1.), (4., 4.), (c, c + 1e-15), (0., 3.)].map(|(x, y)| (x + 3.0, y + 2.0)).to_vec()
}

/// The `elems` scene plus a floor saved with a spike, written past the check as an old file
/// holds it, so the Clean up outline preview can be shot (`--select-elem floor`). The `elems`
/// scene itself stays as it was.
fn elems_floor(ed: &mut Editor) -> Result<(), String> {
    elems(ed)?;
    let s = spiked_floor(ed)?;
    ELEMS.lock().unwrap().push(("floor", s));
    Ok(())
}

fn spiked_floor(ed: &mut Editor) -> Result<i64, String> {
    let e = |e: ddc_model::Error| e.to_string();
    let q = |e: rusqlite::Error| e.to_string();
    let lv = ed.level;
    let m = &mut ed.model;
    let layer = LayerSpec { material: "concrete".into(), thickness: 0.2 };
    let st = m.add_slab_type("Floor", &[layer]).map_err(e)?;
    let spec = ddc_model::SlabSpec {
        level: lv,
        slab_type: st,
        offset: 0.0,
        outer: rect(3.0, 2.0, 7.0, 6.0),
        holes: vec![],
    };
    let s = m.add_slab(&spec).map_err(e)?;
    let db = m.sql();
    db.execute("DELETE FROM slab_vertex WHERE slab=?1", [s]).map_err(q)?;
    for (i, p) in spiked_ring().iter().enumerate() {
        let row = rusqlite::params![s, i as i64, p.0, p.1];
        db.execute("INSERT INTO slab_vertex VALUES (?1,0,?2,?3,?4)", row).map_err(q)?;
    }
    ed.reload().map_err(e)?;
    Ok(s)
}

const DOOR_DEF: &str = "family Door\ncategory generic\nhost wall\nparam Width length type 900mm\nparam Depth length type 200mm\nparam Height length type 2100mm\nparam Leaf material type \"Oak\"\nref Left x = -Width / 2\nref Right x = Width / 2\nref Front y = -Depth / 2\nref Back y = Depth / 2\ntype \"EI30\" Width=1000mm\nextrude Panel rect(Left, Front, Right, Back) z(0, Height) mat(Leaf) show(3d, elev)\nsymbol rect(Left, Front, Right, Back)\n";
const TREE_DEF: &str = "family Tree\ncategory generic\nhost floor\nparam Trunk length type 300mm\nparam Crown length type 3000mm\nparam Height length type 5000mm\nparam Bark material type \"Wood\"\nref Left x = -Trunk / 2\nref Right x = Trunk / 2\nref Front y = -Trunk / 2\nref Back y = Trunk / 2\ntype \"Oak\" Height=6000mm\nextrude Stem rect(Left, Front, Right, Back) z(0, Height - Crown) mat(Bark) show(medium, fine, 3d, elev)\nextrude Top rect(-Crown / 2, -Crown / 2, Crown / 2, Crown / 2) z(Height - Crown, Height) mat(Bark) show(3d, elev)\nsymbol rect(-Crown / 2, -Crown / 2, Crown / 2, Crown / 2)\n";

/// Component library shot: a walled room with a door in the south wall, a table and chairs and a
/// tree placed through the same call as a drop from the library window.
fn complib(ed: &mut Editor) -> Result<(), String> {
    use crate::tools::component::{place, HostHint, Pick};
    let e = |e: ddc_model::Error| e.to_string();
    let (lv, wt) = (ed.level, ed.types[0].id);
    for (a, b) in [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))] {
        ed.model
            .add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
            .map_err(e)?;
    }
    ed.reload().map_err(e)?;
    let lib = |n: &str| ddc_model::library_sources().into_iter().find(|s| s.contains(&format!("family {n}\n"))).map(|s| std::sync::Arc::<str>::from(s));
    let items: [(&str, &str, Option<std::sync::Arc<str>>, (f64, f64)); 6] = [
        ("Door", "EI30", Some(DOOR_DEF.into()), (2.0, 0.0)),
        ("Table", "", lib("Table"), (3.0, 2.0)),
        ("Chair", "", lib("Chair"), (2.2, 2.0)),
        ("Chair", "", lib("Chair"), (3.8, 2.0)),
        ("Sofa", "", lib("Sofa"), (1.5, 3.3)),
        ("Tree", "Oak", Some(TREE_DEF.into()), (7.5, 2.0)),
    ];
    for (fam, ty, def, q) in items {
        let ty = if ty.is_empty() {
            crate::complib::family_of(&ed.model, fam)
                .or_else(|| def.as_deref().and_then(|d| ddc_geom::component::Family::parse(d).ok()))
                .and_then(|f| f.types.first().map(|t| t.name.clone()))
                .unwrap_or_default()
        } else {
            ty.to_string()
        };
        let pick = Pick { family: fam.into(), ty, def };
        place(ed, &pick, v2(q.0, q.1), HostHint::Auto)?;
    }
    Ok(())
}

/// Site shot: every type of the library tree family in a row, a walled block for scale and a
/// grove cycling the same types, so species and neighbours can be compared.
fn trees(ed: &mut Editor) -> Result<(), String> {
    use crate::tools::component::{place, HostHint, Pick};
    let e = |e: ddc_model::Error| e.to_string();
    let (lv, wt) = (ed.level, ed.types[0].id);
    for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 8.0)), ((10.0, 8.0), (0.0, 8.0)), ((0.0, 8.0), (0.0, 0.0))] {
        ed.model
            .add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 6.0, wall_type: wt, offset0: None })
            .map_err(e)?;
    }
    ed.reload().map_err(e)?;
    let src = ddc_model::library_sources()
        .into_iter()
        .find(|s| s.contains("family Tree\n"))
        .map(std::sync::Arc::<str>::from)
        .ok_or("no Tree family in the library")?;
    let fam = ddc_geom::component::Family::parse(&src).map_err(|x| x.to_string())?;
    let names: Vec<String> = fam.types.iter().map(|t| t.name.clone()).collect();
    let put = |ed: &mut Editor, k: usize, x: f64, y: f64| {
        let pick = Pick { family: "Tree".into(), ty: names[k % names.len()].clone(), def: Some(src.clone()) };
        place(ed, &pick, v2(x, y), HostHint::Auto)
    };
    for k in 0..names.len().min(16) {
        put(ed, k, -4.0 + 7.0 * (k % 8) as f64, -9.0 - 8.0 * (k / 8) as f64)?;
    }
    // four species in the four seasons, one row each
    for (r, sp) in ["Oak A", "Birch A", "Cherry A", "Maple A"].iter().enumerate() {
        for (c, suf) in ["", " Autumn", " Bare", " Spring"].iter().enumerate() {
            if let Some(k) = names.iter().position(|n| *n == format!("{sp}{suf}")) {
                put(ed, k, -4.0 + 7.0 * c as f64, -26.0 - 8.0 * r as f64)?;
            }
        }
    }
    for i in 0..8 {
        for j in 0..8 {
            let (jx, jy) = (((i * 7 + j * 3) % 5) as f64 * 0.3, ((i * 5 + j * 11) % 7) as f64 * 0.25);
            put(ed, i * 3 + j * 5 + i * j, 16.0 + 6.0 * i as f64 + jx, -2.0 + 6.0 * j as f64 + jy)?;
        }
    }
    Ok(())
}

/// The area plan scene: a 12 x 8 m storey of four closed rooms, one DIN 277 category each,
/// named by their category in the UI language; the level shown as an area plan. Returns the rooms.
pub fn area_floor(ed: &mut Editor) -> Result<Vec<i64>, String> {
    use ddc_model::{Din277, RoomSpec};
    let e = |x: ddc_model::Error| x.to_string();
    let (level, wall_type) = (ed.level, ed.types[0].id);
    let lines = [
        ((0.0, 0.0), (12.0, 0.0)),
        ((12.0, 0.0), (12.0, 8.0)),
        ((12.0, 8.0), (0.0, 8.0)),
        ((0.0, 8.0), (0.0, 0.0)),
        ((0.0, 5.0), (12.0, 5.0)),
        ((6.0, 0.0), (6.0, 5.0)),
        ((9.0, 0.0), (9.0, 5.0)),
    ];
    let specs: Vec<WallSpec> = lines
        .iter()
        .map(|&(a, b)| WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .collect();
    ed.model.add_walls(&specs).map_err(e)?;
    let rooms = [
        ("1", (3.0, 2.5), Din277::Nuf2),
        ("2", (7.5, 2.5), Din277::Nuf4),
        ("3", (10.5, 2.5), Din277::Tf),
        ("4", (6.0, 6.5), Din277::Vf),
    ];
    let mut ids = vec![];
    for (number, point, cat) in rooms {
        let name = crate::tr(&cat.label_key(), &[]);
        let spec = RoomSpec { level, name, number: number.into(), point, height: 3.0 };
        ids.push(ed.model.add_room(&spec).map_err(e)?);
    }
    ed.reload().map_err(e)?;
    for (id, (_, _, cat)) in ids.iter().zip(rooms) {
        ed.selection = vec![crate::editor::Sel::Room(*id)];
        ed.set_area_category(Some(cat)).map_err(e)?;
    }
    ed.selection.clear();
    if ed.area_plan.is_none() {
        ed.toggle_area_plan().map_err(e)?;
    }
    Ok(ids)
}

/// Curved walls bending both ways and a wide one, each with built-in and family openings.
fn arc_openings(ed: &mut Editor) -> Result<(), String> {
    use ddc_model::{OpeningSpec, Swing};
    let e = |e: ddc_model::Error| e.to_string();
    let (level, wall_type) = (ed.level, ed.types[1].id);
    let m = &mut ed.model;
    for (a, b, bulge) in [((0.0, 0.0), (5.0, 0.0), 0.6), ((9.0, 0.0), (14.0, 0.0), -0.6), ((0.0, 14.0), (14.0, 14.0), 0.15)] {
        let s = WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let w = m.add_arc_wall(&s, bulge).map_err(e)?;
        let o = |along, width, kind: &str| {
            let (sill, height) = if kind == "window" { (0.9, 1.4) } else { (0.0, 2.1) };
            OpeningSpec { along, width, sill, height, kind: kind.into() }
        };
        m.add_opening_with(w, &o(0.5, 1.0, "door"), Swing::default()).map_err(e)?;
        m.add_opening_with(w, &o(2.2, 1.5, "window"), Swing::default()).map_err(e)?;
        m.add_opening_typed(w, &o(4.4, 1.0, "door"), Swing { side: true, hinge: true }, None).map_err(e)?;
    }
    ed.reload().map_err(e)
}

/// The sample house with what a set of text documents speaks of: project data, strip footings,
/// water, drainage and heating, properties of walls and doors, and facts a person gave.
pub fn doc_house(ed: &mut Editor, lang: ddc_ui::i18n::Lang) -> Result<(), String> {
    use ddc_model::{
        DocTexts, MepDomain, MepSection, MepShape, OwnDoc, ProjectInfo, RunSpec, Stated, StripFootingSpec, SystemKind,
    };
    let e = |e: ddc_model::Error| e.to_string();
    let mut m = crate::help::sample::build_in(lang).map_err(e)?;
    let levels: Vec<i64> = m.level_list().map_err(e)?.into_iter().map(|l| l.0).collect();
    let l1 = *levels.first().ok_or("no level")?;
    m.set_project_info(&ProjectInfo {
        name: "House 12 × 9".into(),
        number: "2026-014".into(),
        address: "14 Mill Lane".into(),
        client: "J. Miller".into(),
        organization: "Studio North".into(),
        author: "A. Planner".into(),
        issue_date: "2026-12-09".into(),
        ..Default::default()
    })
    .map_err(e)?;
    let (w, d) = crate::help::sample::SIZE;
    let ring = rect(0.0, 0.0, w, d);
    let strips: Vec<StripFootingSpec> = (0..4)
        .map(|k| StripFootingSpec {
            level: l1,
            wall: None,
            a: ring[k],
            b: ring[(k + 1) % 4],
            bulge: 0.0,
            width: 0.6,
            depth: 0.4,
            ecc: 0.0,
            top_offset: -0.4,
            material: "concrete".into(),
        })
        .collect();
    m.add_strip_footings(&strips).map_err(e)?;
    let runs: [(SystemKind, f64, &[(f64, f64, f64)]); 3] = [
        (SystemKind::ColdWater, 0.025, &[(6.5, 8.6, 0.3), (11.5, 8.6, 0.3), (11.5, 5.5, 0.3)]),
        (SystemKind::Sanitary, 0.11, &[(6.5, 8.3, 0.2), (11.2, 8.3, 0.1)]),
        (SystemKind::Heating, 0.02, &[(0.5, 0.5, 0.1), (11.5, 0.5, 0.1), (11.5, 4.5, 0.1)]),
    ];
    for (kind, dia, path) in runs {
        let name = crate::tr_in(lang, &format!("mep.kind.{}", kind.name()), &[]);
        let sys = m.add_mep_system(&name, kind).map_err(e)?;
        let section = MepSection::new(MepDomain::Pipe, MepShape::Round { d: dia });
        m.add_mep_run(&RunSpec::new(sys, l1, section, path.to_vec())).map_err(e)?;
    }
    let mut texts = DocTexts::default();
    for (id, value) in [("site.plot", "214/7"), ("structure.strength", "C25/30"), ("structure.loads", "2.0 kN/m²")] {
        texts.stated.insert(id.into(), Stated { label: String::new(), value: value.into() });
    }
    if lang == ddc_ui::i18n::Lang::En {
        // a document nobody foresaw, as the assistant makes it
        let chapters = ["building", "Fire safety", "Access", "openings"].map(String::from).to_vec();
        texts.documents.insert("doc:permit".into(), OwnDoc { title: "Permit report".into(), chapters });
        let prose = "The house has {building.storeys} storeys and a net area of {areas.net}. The stair is the only \
                     way out of the upper storey.";
        texts.texts.insert("Fire safety".into(), prose.into());
    }
    m.set_doc_texts(&texts).map_err(e)?;
    ed.adopt_untitled(m, Some(l1)).map_err(e)
}

pub fn build(ed: &mut Editor, name: &str) -> Result<bool, String> {
    match name {
        "complib" => complib(ed)?,
        "trees" => trees(ed)?,
        "all3d" => all3d(ed)?,
        "topo" => topo(ed)?,
        "struct" => structure(ed)?,
        "roof_edges" => roof_edges(ed)?,
        "solids" => solids(ed)?,
        "edged_stones" => edged_stones(ed)?,
        "ifc" => ifc(ed)?,
        "elems" => elems(ed)?,
        "elems_floor" => elems_floor(ed)?,
        "tower" => tower(ed)?,
        "round_water" => round_water(ed)?,
        "judge_round" => judge_round(ed)?,
        "judge_water" => judge_water(ed)?,
        "judge_relief" => {
            judge_water(ed)?;
            joint_relief(ed)?
        }
        "street" => street(ed)?,
        "wall_finish" => wall_finish(ed)?,
        "door_flip" => door_flip(ed)?,
        "door_symbol" => door_symbol(ed)?,
        "welds" => welds(ed)?,
        "hosted_rails" => hosted_rails(ed, false)?,
        "hosted_rails_edited" => hosted_rails(ed, true)?,
        "arc_openings" => arc_openings(ed)?,
        "assembly_wall" | "assembly_column" | "assembly_group" => assembly_parts(ed, name)?,
        "assembly_jig" => assembly_family(ed, include_str!("../../../tests/shots/assembly212/jig.ddcf"))?,
        "assembly_stack" => {
            assembly_family(ed, include_str!("../../../tests/shots/assembly212/stack.ddcf"))?;
            assembly_half(ed)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_house_has_services_structure_and_a_roof() {
        use ddc_io::sheets as io;
        let mut ed = Editor::new_in_memory().unwrap();
        doc_house(&mut ed, ddc_ui::i18n::Lang::En).unwrap();
        let text = |k: &str| crate::tr_in(ddc_ui::i18n::Lang::En, k, &[]);
        let d = io::document(&ed.model, io::DESCRIPTION, io::LengthUnits::Metric, &text).unwrap();
        for id in ["construction.roof", "structure.columns", "structure.beams", "structure.strips", "site.plot"] {
            let row = d.sections.iter().flat_map(|s| &s.rows).find(|r| r.id == id);
            assert!(matches!(row.map(|r| &r.fact), Some(io::Fact::Known(_) | io::Fact::Stated(_))), "{id}: {row:?}");
        }
        let services = d.sections.iter().find(|s| s.id == "services").unwrap();
        assert!(services.rows.iter().filter(|r| r.id.starts_with("services.system.")).count() >= 4);
        assert!(d.unsourced.is_empty(), "{:?}", d.unsourced);
        for k in io::documents(&ed.model).unwrap() {
            assert!(crate::doc_export::pdf(&ed, &[k.as_str()]).unwrap().starts_with(b"%PDF"), "{k}");
            assert!(crate::doc_export::docx(&ed, &[k.as_str()]).unwrap().starts_with(b"PK"), "{k}");
        }
    }

    fn cyr(s: &str) -> bool {
        s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c))
    }

    fn level_names(ru: bool) -> Vec<String> {
        crate::with_test_lang(ru, || {
            let mut ed = Editor::new_in_memory().unwrap();
            elems(&mut ed).unwrap();
            ed.model.level_list().unwrap().into_iter().map(|l| l.1).collect()
        })
    }

    #[test]
    fn scene_levels_follow_demo_seed_language() {
        for ru in [false, true] {
            let want = vec![
                crate::tr_lang(ru, "project_seed.seed_level", &[]),
                crate::tr_lang(ru, "sketch_edit.seed_level2", &[]),
            ];
            assert_eq!(level_names(ru), want, "ru={ru}");
        }
    }

    #[test]
    fn ru_scene_has_no_english_seed_names() {
        let en = level_names(false);
        for n in level_names(true) {
            assert!(cyr(&n) && !en.contains(&n), "{n}");
        }
        for k in ["site", "lawn", "pad", "block", "void", "tower", "wall_void"] {
            let key = format!("shot_scenes.{k}");
            for ru in [false, true] {
                let v = crate::tr_lang(ru, &key, &[]);
                assert_ne!(v, key, "{key} missing (ru={ru})");
                assert_eq!(cyr(&v), ru, "{key}: {v}");
            }
        }
    }

    /// `elems_floor` adds one spiked floor the Clean up outline preview finds; the `elems` scene
    /// does not call it, so its shots do not change.
    #[test]
    fn elems_floor_scene_offers_a_cleanup() {
        let mut ed = Editor::new_in_memory().unwrap();
        elems(&mut ed).unwrap();
        let before = ed.slabs.len();
        let id = spiked_floor(&mut ed).unwrap();
        assert_eq!(ed.slabs.len(), before + 1, "one floor more, nothing else");
        let sel = crate::editor::Sel::Slab(id);
        let host = crate::outline_cleanup::Host::of(sel).expect("a floor host");
        let p = crate::outline_cleanup::prepare(&ed, host).unwrap().expect("a spike to clean");
        assert_eq!(p.spikes, 1);
        assert_eq!(p.before[0], spiked_ring(), "the preview shows the saved outline");
    }

    #[test]
    fn struct_scene_has_every_kind_in_3d() {
        let mut ed = Editor::new_in_memory().unwrap();
        structure(&mut ed).unwrap();
        let parts = ed.model.struct_meshes(Some(ed.level)).unwrap();
        for kind in ["footing", "raft", "brace"] {
            assert!(
                parts
                    .iter()
                    .any(|p| p.0 == kind && !p.2.triangles.is_empty()),
                "{kind}: {:?}",
                parts
                    .iter()
                    .map(|p| (p.0, p.2.triangles.len()))
                    .collect::<Vec<_>>()
            );
        }
        crate::edit3d::struct3d::register();
        let (sc, targets) = crate::edit3d::scene3d::compose(&mut ed);
        let ext = targets
            .iter()
            .filter(|t| matches!(t.cat, crate::edit3d::pick::Cat::Ext(_)))
            .count();
        assert!(
            ext >= parts.len(),
            "{ext} of {} ({} meshes)",
            parts.len(),
            sc.meshes.len()
        );
    }
}

/// Object `k` (1-based) of the family coverage set alone, in its second type (its only one
/// otherwise): wall-hosted ones in a wall cut to their size, ceiling-hosted ones at 2.7 m.
pub fn coverage_family(ed: &mut Editor, k: usize) -> Result<(), String> {
    use ddc_model::family_coverage::SET;
    let (_, json) = SET.get(k.wrapping_sub(1)).ok_or(format!("coverage-demo 1..{}", SET.len()))?;
    one_family(ed, json)
}

/// Product `k` (1-based) of the family range set alone, placed the same way.
pub fn range_family(ed: &mut Editor, k: usize) -> Result<(), String> {
    use ddc_model::family_range::SET;
    let (_, json) = SET.get(k.wrapping_sub(1)).ok_or(format!("range-demo 1..{}", SET.len()))?;
    let p = ddc_model::family_compose::prepare_text(json);
    if !p.ok() {
        return Err(p.problems_text());
    }
    one_family(ed, &p.def.to_string())
}

/// Request `k` (1-based) of the fidelity bench: its family alone, placed the same way.
pub fn fidelity_family(ed: &mut Editor, k: usize) -> Result<(), String> {
    use ddc_model::family_fidelity::SET;
    let (_, src) = SET.get(k.wrapping_sub(1)).ok_or(format!("fidelity-demo 1..{}", SET.len()))?;
    let v: serde_json::Value = serde_json::from_str(src).map_err(|e| e.to_string())?;
    let p = ddc_model::family_compose::prepare(&v["family"]);
    if !p.ok() {
        return Err(p.problems_text());
    }
    one_family(ed, &p.def.to_string())
}

fn one_family(ed: &mut Editor, json: &str) -> Result<(), String> {
    use ddc_geom::component::{Family, Hosting, Lod};
    use ddc_model::{CompHost, CompSpec, Swing};
    let e = |x: ddc_model::Error| x.to_string();
    let (fid, _) = ed.model.define_family_json(json).map_err(e)?.map_err(|r| r.to_string())?;
    let types = ed.model.comp_types(fid).map_err(e)?;
    let (ctype, ty) = types.get(1).or(types.first()).cloned().ok_or("no type")?;
    let f = Family::parse(&ed.model.family_def(fid).map_err(e)?).map_err(|x| x.to_string())?;
    let r = f.resolve(f.type_values(&ty).unwrap_or(&[]), &[]).map_err(|x| x.to_string())?;
    let bb = f.build(&r, Lod::Medium).map_err(|x| x.to_string())?.bbox;
    let level = ed.level;
    let mut s = CompSpec::at(level, ctype, 0.0, 0.0);
    match f.hosting {
        Hosting::Wall => {
            let sill = f.param("Sill").and(r.num("Sill")).unwrap_or(0.0);
            let len = (bb[1].x - bb[0].x) + 0.8;
            let wall_type = ed.types[0].id;
            let half = ed.types[0].layers.iter().sum::<f64>() / 2.0;
            let door = f.param("Width").is_some() && f.param("Height").is_some();
            // the room side of the wall (left of its axis) faces the camera
            let x = if door { -len / 2.0 } else { len / 2.0 };
            let w = ed
                .model
                .add_wall(&WallSpec {
                    a: (x, 0.0),
                    b: (-x, 0.0),
                    level,
                    base_offset: 0.0,
                    height: sill + bb[1].z + 0.3,
                    wall_type,
                    offset0: None,
                })
                .map_err(e)?;
            if door {
                ed.model.add_opening_component(w, ctype, len / 2.0, Swing::default()).map_err(e)?;
                return ed.reload().map_err(e);
            }
            s.at = (len / 2.0, half, 0.0);
            s.host = CompHost::Wall(w);
        }
        Hosting::Ceiling => s.at.2 = 2.7,
        _ => {}
    }
    ed.model.add_component(&s).map_err(e)?;
    ed.reload().map_err(e)
}

/// The families of `tests/shots/family-look`: smooth, bevelled, in several materials, with
/// details that show only at the finer levels.
pub const LOOK_SET: [(&str, &str); 12] = [
    ("Floor Lamp", include_str!("../../../tests/shots/family-look/fam/floor_lamp.ddcf")),
    ("Stool", include_str!("../../../tests/shots/family-look/fam/stool.ddcf")),
    ("Kettle", include_str!("../../../tests/shots/family-look/fam/kettle.ddcf")),
    ("Vase", include_str!("../../../tests/shots/family-look/fam/vase.ddcf")),
    ("Planter", include_str!("../../../tests/shots/family-look/fam/planter.ddcf")),
    ("Bollard", include_str!("../../../tests/shots/family-look/fam/bollard.ddcf")),
    ("Cabinet", include_str!("../../../tests/shots/family-look/fam/cabinet.ddcf")),
    ("Bench", include_str!("../../../tests/shots/family-look/fam/bench.ddcf")),
    ("Edge Table", include_str!("../../../tests/shots/edges/fam/table_top.ddcf")),
    ("Edge Column", include_str!("../../../tests/shots/edges/fam/column.ddcf")),
    ("Edge Handle", include_str!("../../../tests/shots/edges/fam/handle.ddcf")),
    ("Edge Frame", include_str!("../../../tests/shots/edges/fam/frame_ring.ddcf")),
];

/// Curved sweeps of `tests/shots/sweep-look`: a spline handle, a bent pipe, a helix spring and a
/// tapered arm.
pub const SWEEP_SET: [(&str, &str); 4] = [
    ("Curved Handle", include_str!("../../../tests/shots/sweep-look/fam/curved_handle.ddcf")),
    ("Bent Pipe", include_str!("../../../tests/shots/sweep-look/fam/bent_pipe.ddcf")),
    ("Helix Spring", include_str!("../../../tests/shots/sweep-look/fam/helix_spring.ddcf")),
    ("Tapered Arm", include_str!("../../../tests/shots/sweep-look/fam/tapered_arm.ddcf")),
];

/// A family of `LOOK_SET`, `SKIN_SET`, `OPS_SET`, `SWEEP_SET` or of the library alone on the floor, its first type, with the 3D
/// view at detail `lod` (`coarse`, `medium` or `fine`).
pub fn look_family(ed: &mut Editor, name: &str, lod: &str) -> Result<(), String> {
    use ddc_model::{CompSpec, DetailLevel, ViewKey};
    let e = |x: ddc_model::Error| x.to_string();
    let level = DetailLevel::from_key(lod).ok_or(format!("detail coarse|medium|fine, not {lod}"))?;
    let fid = match LOOK_SET.iter().chain(&SKIN_SET).chain(&OPS_SET).chain(&CUT_SET).chain(&SWEEP_SET).chain(&THREAD_SET).find(|(n, _)| *n == name) {
        Some((_, text)) => ed.model.load_family(text).map_err(e)?,
        None => ed.model.load_library_family(name).map_err(e)?,
    };
    let (ctype, _) = ed.model.comp_types(fid).map_err(e)?.first().cloned().ok_or("no type")?;
    ed.model.add_component(&CompSpec::at(ed.level, ctype, 0.0, 0.0)).map_err(e)?;
    ed.model.edit_view_gfx(ViewKey::ThreeD, |g| g.detail = level).map_err(e)?;
    ed.reload().map_err(e)
}

/// The families of `tests/shots/skins`: lofts, revolves and thick sheets on the surface kernel.
pub const SKIN_SET: [(&str, &str); 7] = [
    ("Skin Vase", include_str!("../../../tests/shots/skins/fam/vase.ddcf")),
    ("Skin Basin", include_str!("../../../tests/shots/skins/fam/basin.ddcf")),
    ("Skin Baluster", include_str!("../../../tests/shots/skins/fam/baluster.ddcf")),
    ("Skin Canopy", include_str!("../../../tests/shots/skins/fam/canopy.ddcf")),
    ("Skin Ring", include_str!("../../../tests/shots/skins/fam/ring.ddcf")),
    ("Skin Horn", include_str!("../../../tests/shots/skins/fam/horn.ddcf")),
    ("Skin Hood", include_str!("../../../tests/shots/skins/fam/hood.ddcf")),
];

/// The family of `tests/shots/family-cut`: a pier of nested rings and a bracket, four materials.
pub const CUT_SET: [(&str, &str); 1] = [("Cut Pier", include_str!("../../../tests/shots/family-cut/fam/pier.ddcf"))];
/// The families of `tests/shots/threads`: a bolt in half a nut, tapped holes, worm, pipe end, spring.
pub const THREAD_SET: [(&str, &str); 3] = [
    ("Thread Mates", include_str!("../../../tests/shots/threads/fam/mates.ddcf")),
    ("Thread Tapped Plate", include_str!("../../../tests/shots/threads/fam/tapped.ddcf")),
    ("Thread Forms", include_str!("../../../tests/shots/threads/fam/forms.ddcf")),
];

/// The families of `tests/shots/ops2`: boolean groups, arrays, mirror, lettering, a helix thread.
pub const OPS_SET: [(&str, &str); 5] = [
    ("Ops Bolt", include_str!("../../../tests/shots/ops2/fam/bolt.ddcf")),
    ("Ops Perforated Panel", include_str!("../../../tests/shots/ops2/fam/panel.ddcf")),
    ("Ops Mirrored Bracket", include_str!("../../../tests/shots/ops2/fam/bracket.ddcf")),
    ("Ops Engraved Plate", include_str!("../../../tests/shots/ops2/fam/plate.ddcf")),
    ("Ops Radial Fan", include_str!("../../../tests/shots/ops2/fam/fan.ddcf")),
];
