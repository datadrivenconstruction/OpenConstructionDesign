// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A deleted element takes its notes with it, whatever its kind and whatever path deletes it:
//! SQLite gives the highest freed id to the next element, which must start clean. One table of
//! every deletable kind; undo of the delete brings the rows back under their rowid.
//! `ext_ref` and `issue_elem` are not covered here.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};

use ddc_geom::gsolid::Frame;
use ddc_geom::member::Just;
use ddc_geom::nurbs::{self, Trim};
use ddc_geom::panelize::{PanelLimits, Pattern, Rows, Spacing};
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::steel::{ConnKind, Params};
use ddc_geom::sweep::SweepKind;
use ddc_geom::{v2, v3};
use rusqlite::params;
use rusqlite::types::Value;
use serde_json::json;

use crate::analytical::ADJ_KINDS;
use crate::walls::{LayerSpec, OpeningSpec, WallSpec};
use crate::{
    member_key, panel_key, AnOverride, AnalyticalAdj, AnnoShape, AnnoView, BeamJoin, BeamLayout, BeamSpec,
    BeamSystemSpec, BraceSpec, CeilingSpec, CircuitKind, CircuitSpec, ColumnSpec, ConstraintKind, ConstraintSpec, ConvertRequest, ConvertTo, CompHost, CompSpec, CurtainSpec,
    DimKind, DimRef, DimSpec, Discipline, Edit, Entity, Error, FootingSpec, FootingStep, Form, FreeformSpec,
    GridLines, GridSpec, MassSpec, MemberShape, Model, MullionSection, OpeningHost, PadSpec, PanelLayout,
    PanelSystemSpec, PVal, ParamSpec, ParamType, PipeMaterial, RaftSpec, RailingHost, RailingSpec, RampSpec, RebarHook, RebarLayout, RebarPath,
    RebarSetSpec, RoofKind, RoofSpec, RoomSpec, RunSpec, SectionSpec, SepSpec, ShaftSpec, SheetDef, ShellKind,
    ShellLayer, ShellSide, SkylightSpec, SlabSpec, SolidForm, SolidSection, SolidSpec, SplineWallSpec, SrcKind,
    StairSpec, SteelConnSpec, StripFootingSpec, SweepHost, SweepSpec, SystemKind, TagHost, TopoSpec, TrussChord,
    TrussSpec, TrussWeb, ValueSrc, Vertex, ViewKind, ZoneSpec,
};

/// Surroundings the made elements stand on.
struct Cx {
    m: Model,
    lv: i64,
    l2: i64,
    wt: i64,
    st: i64,
    mt: i64,
    wall: i64,
    slab: i64,
    roof: i64,
    room: i64,
    topo: i64,
    sys: i64,
    layer: i64,
}

type R = Result<i64, Error>;
type Make = fn(&mut Cx) -> R;
type Del = fn(&mut Cx, i64) -> Result<(), Error>;

fn ring(x: f64, y: f64, w: f64, h: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

fn wall_at(c: &Cx, y: f64) -> WallSpec {
    WallSpec {
        a: (0.0, y),
        b: (10.0, y),
        level: c.lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: c.wt,
        offset0: None,
    }
}

fn beam_at(c: &Cx, y: f64) -> BeamSpec {
    BeamSpec {
        level: c.lv,
        member_type: c.mt,
        a: (30.0, y, 3.0),
        b: (34.0, y, 3.0),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Pos,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
    }
}

fn slab_at(c: &Cx, y: f64) -> SlabSpec {
    SlabSpec { level: c.lv, slab_type: c.st, offset: 0.0, outer: ring(0.0, y, 5.0, 5.0), holes: vec![] }
}

fn roof_at(c: &Cx, y: f64) -> RoofSpec {
    RoofSpec {
        level: c.l2,
        slab_type: c.st,
        offset: 0.0,
        overhang: 0.3,
        fascia: 0.2,
        kind: RoofKind::Footprint { ring: ring(40.0, y, 6.0, 6.0), slopes: vec![Some(30.0); 4], mansard: None },
    }
}

fn column_at(c: &Cx, y: f64) -> ColumnSpec {
    ColumnSpec {
        level: c.lv,
        top_level: None,
        member_type: c.mt,
        structural: true,
        at: (20.0, y),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    }
}

fn room_at(c: &Cx, point: (f64, f64)) -> RoomSpec {
    RoomSpec { level: c.lv, name: "R".into(), number: "1".into(), point, height: 3.0 }
}

fn topo_spec() -> TopoSpec {
    let mut points: Vec<(f64, f64, f64)> = ring(100.0, 0.0, 10.0, 10.0).iter().map(|p| (p.0, p.1, 0.0)).collect();
    points.push((105.0, 5.0, 0.3));
    TopoSpec { name: "T".into(), thickness: 1.0, material: "Soil".into(), points, ..Default::default() }
}

fn cx() -> Cx {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let lay = |material: &str, thickness: f64| [LayerSpec { material: material.into(), thickness }];
    let wt = m.add_wall_type("W200", &lay("Brick", 0.2)).unwrap();
    let st = m.add_slab_type("S250", &lay("Concrete", 0.25)).unwrap();
    let mt = m.add_member_type("C400", &MemberShape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
    let layer = m.add_layer("notes", 7, "Continuous", 0.25).unwrap();
    let sys = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let mut c = Cx { m, lv, l2, wt, st, mt, layer, sys, wall: 0, slab: 0, roof: 0, room: 0, topo: 0 };
    let p = ring(0.0, 0.0, 10.0, 8.0);
    for i in 0..4 {
        let s = WallSpec { a: p[i], b: p[(i + 1) % 4], ..wall_at(&c, 0.0) };
        let w = c.m.add_wall(&s).unwrap();
        c.wall = if c.wall == 0 { w } else { c.wall };
    }
    let s = slab_at(&c, -10.0);
    c.slab = c.m.add_slab(&s).unwrap();
    let s = roof_at(&c, 0.0);
    c.roof = c.m.add_roof(&s).unwrap();
    let s = room_at(&c, (5.0, 4.0));
    c.room = c.m.add_room(&s).unwrap();
    c.topo = c.m.add_toposolid(&topo_spec()).unwrap();
    c
}

fn library_type(c: &mut Cx, family: &str) -> R {
    let f = c.m.load_library_family(family)?;
    Ok(c.m.comp_types(f)?[0].0)
}

fn comp_on(c: &mut Cx, host: CompHost) -> R {
    let t = library_type(c, "Distribution Board")?;
    let mut s = CompSpec::at(c.lv, t, 5.0, 0.1);
    s.host = host;
    c.m.add_component(&s)
}

fn opening(c: &mut Cx) -> R {
    let s = wall_at(c, 30.0);
    let w = c.m.add_wall(&s)?;
    c.m.add_opening(w, &OpeningSpec { along: 5.0, width: 1.2, sill: 0.9, height: 1.2, kind: "window".into() })
}

fn curtain(c: &mut Cx) -> R {
    let sec = MullionSection::Rect { w: 0.05, d: 0.15 };
    c.m.add_curtain_wall(&CurtainSpec {
        level: c.lv,
        name: "CW".into(),
        a: (70.0, 0.0),
        b: (76.0, 0.0),
        bulge: 0.0,
        base_offset: 0.0,
        height: 3.0,
        u: GridLines::Spacing(1.5),
        v: GridLines::Spacing(1.0),
        interior: sec,
        border: sec,
        lines: Default::default(),
        top: vec![],
    })
}

fn facade(c: &mut Cx) -> R {
    c.m.add_freeform(&FreeformSpec {
        level: c.lv,
        name: "Dome".into(),
        material: String::new(),
        surface: nurbs::dome(v3(0.0, 0.0, 0.0), 2.0, 2.0).unwrap(),
        thickness: 0.0,
        side: ShellSide::Normal,
        trim: Trim::default(),
        origin: "points".into(),
    })
}

fn mesh(c: &mut Cx) -> R {
    let g = ddc_geom::mesh::Mesh {
        positions: vec![v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 2.0)],
        triangles: vec![[0, 1, 2]],
        face_of: vec![0],
    };
    c.m.add_mesh(Some(c.lv), "Generic", "x", &g)
}

fn solid(c: &mut Cx) -> R {
    c.m.add_solid(&SolidSpec {
        level: c.lv,
        name: "s".into(),
        void: false,
        material: "S355".into(),
        ifc: None,
        frame: Frame::default(),
        form: SolidForm::Extrusion {
            profile: SolidSection::polygon(ring(0.0, 0.0, 1.0, 1.0).iter().map(|p| v2(p.0, p.1)).collect()),
            start: 0.0,
            end: 1.0,
        },
    })
}

fn steel_conn(c: &mut Cx) -> R {
    let old = c.m.member_types()?.into_iter().find(|t| t.1 == "IPE 200").map(|t| t.0);
    let t = match old {
        Some(t) => t,
        None => c.m.add_member_type("IPE 200", &MemberShape::I { h: 0.2, b: 0.1, tw: 0.0056, tf: 0.0085 }, "S355")?,
    };
    let s = ColumnSpec { member_type: t, ..column_at(c, 40.0) };
    let col = c.m.add_column(&s)?;
    c.m.add_steel_conn(&SteelConnSpec {
        level: c.lv,
        kind: ConnKind::BasePlate,
        members: vec![("column".into(), col)],
        params: Params::default(),
    })
}

fn rebar(c: &mut Cx) -> R {
    let rtype = c.m.rebar_types()?.into_iter().find(|t| (t.d * 1000.0).round() == 8.0).unwrap().id;
    let layout = RebarLayout::Stirrup { rule: RebarPath::MaxSpacing(0.2), hook: RebarHook::H135 };
    let s = beam_at(c, 12.0);
    let host = c.m.add_beam(&s)?;
    let s = RebarSetSpec { host_kind: "beam".into(), host, rtype, layout, mark: None };
    Ok(c.m.add_rebar_sets(&[s])?[0])
}

fn truss(c: &mut Cx) -> R {
    c.m.add_truss(&TrussSpec {
        level: c.lv,
        web: TrussWeb::Pratt,
        chord: TrussChord::Flat,
        a: (0.0, 80.0, 3.0),
        b: (12.0, 80.0, 3.0),
        height: 2.0,
        heel: 0.0,
        panels: 4,
        chord_type: c.mt,
        web_type: c.mt,
    })
}

fn beam_system(c: &mut Cx) -> R {
    c.m.add_beam_system(&BeamSystemSpec {
        level: c.lv,
        member_type: c.mt,
        ring: ring(0.0, 90.0, 8.0, 6.0),
        holes: vec![],
        start_edge: None,
        z: 3.0,
        angle: 0.0,
        spacing: 1.5,
        layout: BeamLayout::FixedStart,
        end_gap: 0.01,
        zjust: Just::Pos,
    })
}

fn pad(c: &mut Cx) -> R {
    c.m.add_pad(&PadSpec {
        topo: c.topo,
        name: "P".into(),
        elevation: 0.5,
        slope: 0.0,
        thickness: 0.3,
        material: "Concrete".into(),
        outline: ring(102.0, 2.0, 3.0, 3.0),
    })
}

fn gridshell(c: &mut Cx) -> R {
    let s = crate::GridShellSpec {
        level: c.lv,
        kind: crate::GridKind::Diagrid,
        host: ddc_geom::host::Host::Sphere {
            ax: ddc_geom::host::Axes::world(),
            r: 15.0,
            lon0: 0.0,
            lon1: std::f64::consts::TAU,
            lat0: 0.1,
            lat1: 1.1,
        },
        pattern: crate::GridPattern::Diagrid,
        nu: 16,
        nv: 4,
        supports: crate::GridSupports::Base,
        member_type: c.mt,
        edge_type: None,
        node_d: 0.0,
    };
    c.m.add_gridshell(&s)
}

fn insert(c: &mut Cx) -> R {
    let b: Option<i64> = c.m.sql().query_row("SELECT max(id) FROM d_block", [], |r| r.get(0))?;
    let b = match b {
        Some(b) => b,
        None => c.m.add_block("B", (0.0, 0.0), &[])?,
    };
    c.m.add_insert(c.layer, b, (0.0, 0.0), (1.0, 1.0), 0.0, &[])
}

/// The element `id` was made on: deleting it takes `id` along.
fn parent(c: &Cx, sql: &str, id: i64) -> R {
    Ok(c.m.sql().query_row(sql, [id], |r| r.get(0))?)
}

struct Case {
    table: &'static str,
    make: Make,
    /// Delete operations of this kind, host cascades included.
    dels: Vec<(&'static str, Del)>,
    /// Whether the selection delete (`delete_items`) takes the kind. It leaves alone what the
    /// clipboard registry does not know (freeform, shell_elem, panel_system).
    items: bool,
}

/// Every kind that can be deleted.
fn cases() -> Vec<Case> {
    let mut v: Vec<Case> = vec![];
    let mut add = |table, items, make: Make, dels: &[(&'static str, Del)]| {
        v.push(Case { table, make, dels: dels.to_vec(), items });
    };
    add("wall", true, |c| { let s = wall_at(c, 30.0); c.m.add_wall(&s) }, &[
        ("delete_wall", |c, i| c.m.delete_wall(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::Delete { table: "wall", id: i }])),
    ]);
    add("opening", true, opening, &[
        ("delete_opening", |c, i| c.m.delete_opening(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::Delete { table: "opening", id: i }])),
        ("with its wall", |c, i| { let w = parent(c, "SELECT wall FROM opening WHERE id=?1", i)?; c.m.delete_wall(w) }),
    ]);
    add("wall_spline", false, |c| {
        let s = SplineWallSpec::through(c.lv, c.wt, &[(0.0, 60.0), (5.0, 61.0), (10.0, 60.0)], 3.0)?;
        c.m.add_spline_wall(&s)
    }, &[("delete_spline_wall", |c, i| c.m.delete_spline_wall(i))]);
    add("curtain_wall", true, curtain, &[
        ("delete_curtain_wall", |c, i| c.m.delete_curtain_wall(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::DeleteCurtain(i)])),
    ]);
    add("slab", true, |c| { let s = slab_at(c, -20.0); c.m.add_slab(&s) }, &[
        ("delete_slab", |c, i| c.m.delete_slab(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::Delete { table: "slab", id: i }])),
    ]);
    add("room", true, |c| { let s = room_at(c, (200.0, 200.0)); c.m.add_room(&s) }, &[
        ("delete_room", |c, i| c.m.delete_room(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::DeleteRoom(i)])),
    ]);
    add("room_sep", true, |c| c.m.add_room_sep(&SepSpec { level: c.lv, a: (1.0, 4.0), b: (9.0, 4.0) }), &[
        ("delete_room_sep", |c, i| c.m.delete_room_sep(i)),
    ]);
    add("zone", true, |c| c.m.add_zone(&ZoneSpec { name: "Z".into(), rooms: vec![c.room] }), &[
        ("delete_zone", |c, i| c.m.delete_zone(i)),
    ]);
    add("col", true, |c| { let s = column_at(c, 30.0); c.m.add_column(&s) }, &[
        ("delete_column", |c, i| c.m.delete_column(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::DeleteColumn(i)])),
    ]);
    add("beam", true, |c| { let s = beam_at(c, 30.0); c.m.add_beam(&s) }, &[
        ("delete_beam", |c, i| c.m.delete_beam(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::DeleteBeam(i)])),
    ]);
    add("brace", true, |c| c.m.add_brace(&BraceSpec {
        level: c.lv, member_type: c.mt, a: (0.0, 70.0, 0.0), b: (4.0, 70.0, 3.0), start: None, end: None, rotation: 0.0,
    }), &[("delete_struct", |c, i| c.m.delete_struct("brace", i))]);
    add("truss", true, truss, &[("delete_struct", |c, i| c.m.delete_struct("truss", i))]);
    add("beam_system", true, beam_system, &[("delete_struct", |c, i| c.m.delete_struct("beam_system", i))]);
    add("gridshell", false, gridshell, &[("delete_struct", |c, i| c.m.delete_struct("gridshell", i))]);
    add("iso_footing", true, |c| c.m.add_footing(&FootingSpec {
        level: c.lv, column: None, at: (0.0, 110.0), rotation: 0.0, round: false,
        steps: vec![FootingStep { w: 1.8, l: 1.8, h: 0.3 }], top_offset: 0.0, material: "Concrete".into(),
    }), &[("delete_struct", |c, i| c.m.delete_struct("footing", i))]);
    add("strip_footing", true, |c| Ok(c.m.add_strip_footings(&[StripFootingSpec {
        level: c.lv, wall: None, a: (0.0, 120.0), b: (6.0, 120.0), bulge: 0.0, width: 0.6, depth: 0.3, ecc: 0.0,
        top_offset: 0.0, material: "Concrete".into(),
    }])?[0]), &[("delete_struct", |c, i| c.m.delete_struct("strip_footing", i))]);
    add("raft", true, |c| c.m.add_raft(&RaftSpec {
        level: c.lv, ring: ring(0.0, 130.0, 6.0, 4.0), thickness: 0.4, edge_width: 0.0, edge_depth: 0.0,
        top_offset: 0.0, material: "Concrete".into(),
    }), &[("delete_struct", |c, i| c.m.delete_struct("raft", i))]);
    add("rebar_set", true, rebar, &[
        ("delete_rebar", |c, i| c.m.delete_rebar(&[i])),
        ("with its host", |c, i| { let h = parent(c, "SELECT host FROM rebar_set WHERE id=?1", i)?; c.m.delete_beam(h) }),
    ]);
    add("steel_conn", false, steel_conn, &[("delete_steel_conn", |c, i| c.m.delete_steel_conn(i))]);
    add("ceiling", true, |c| c.m.add_ceiling(&CeilingSpec {
        level: c.lv, slab_type: c.st, height: 2.7, outer: ring(0.0, 20.0, 4.0, 4.0), holes: vec![],
    }), &[("delete_ceiling", |c, i| c.m.delete_ceiling(i))]);
    add("roof", true, |c| { let s = roof_at(c, 30.0); c.m.add_roof(&s) }, &[("delete_roof", |c, i| c.m.delete_roof(i))]);
    add("skylight", true, |c| {
        let s = roof_at(c, 30.0);
        let roof = c.m.add_roof(&s)?;
        c.m.add_skylight(&SkylightSpec { roof, center: (43.0, 31.5), width: 0.6, length: 0.6, curb: 0.1 })
    }, &[
        ("delete_skylight", |c, i| c.m.delete_skylight(i)),
        ("with its roof", |c, i| { let r = parent(c, "SELECT roof FROM skylight WHERE id=?1", i)?; c.m.delete_roof(r) }),
    ]);
    add("soffit", true, |c| c.m.add_soffit(c.roof, 0.2, 0.05, None), &[("delete_soffit", |c, i| c.m.delete_soffit(i))]);
    add("sweep", true, |c| c.m.add_sweep(&SweepSpec {
        kind: SweepKind::Fascia, profile: "fascia_200".into(), host: SweepHost::Roof { roof: c.roof, rakes: false },
        side: -1, z: 0.0, dx: 0.0, dy: 0.0, material: None,
    }), &[("delete_sweep", |c, i| c.m.delete_sweep(i))]);
    add("roof_taper", true, |c| c.m.add_taper_on_slab(c.slab, 0.02, 0.05), &[
        ("delete_taper", |c, i| c.m.delete_taper(i)),
    ]);
    add("host_opening", true, |c| {
        let p: Vec<_> = ring(1.0, -9.0, 1.0, 1.0).iter().map(|p| v2(p.0, p.1)).collect();
        let curves = (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
        c.m.add_host_opening(OpeningHost::Slab(c.slab), &Sketch { curves }, false)
    }, &[("delete_host_opening", |c, i| c.m.delete_host_opening(i))]);
    add("stair", true, |c| c.m.add_stair(&StairSpec::straight(c.lv, c.l2, (50.0, 30.0), 0.0)), &[
        ("delete_stair", |c, i| c.m.delete_stair(i)),
    ]);
    add("railing", true, |c| {
        let stair = c.m.add_stair(&StairSpec::straight(c.lv, c.l2, (50.0, 30.0), 0.0))?;
        c.m.add_railing(&RailingSpec::new(c.lv, RailingHost::Stair { stair, side: 0 }))
    }, &[
        ("delete_railing", |c, i| c.m.delete_railing(i)),
    ]);
    add("ramp", false, |c| c.m.add_ramp(&RampSpec::new(c.lv, Some(c.l2), vec![(0.0, 140.0), (60.0, 140.0)])), &[
        ("delete_ramp", |c, i| c.m.delete_ramp(i)),
    ]);
    add("shaft", true, |c| c.m.add_shaft(&ShaftSpec {
        level: c.lv, top_level: c.l2, base_offset: 0.0, top_offset: 0.0, ring: ring(1.0, 1.0, 1.0, 1.0),
    }), &[("delete_shaft", |c, i| c.m.delete_shaft(i))]);
    add("comp", true, |c| {
        let t = library_type(c, "Sink")?;
        c.m.add_component(&CompSpec::at(c.lv, t, 80.0, 0.0))
    }, &[("delete_component", |c, i| c.m.delete_component(i))]);
    // hosted by a wall: the cascade deletes it
    add("comp", false, |c| {
        let s = wall_at(c, 30.0);
        let w = c.m.add_wall(&s)?;
        comp_on(c, CompHost::Wall(w))
    }, &[("with its wall", |c, i| { let w = parent(c, "SELECT host_wall FROM comp WHERE id=?1", i)?; c.m.delete_wall(w) })]);
    add("mep_system", false, |c| c.m.add_mep_system("HW", SystemKind::HotWater), &[
        ("delete_mep_system", |c, i| c.m.delete_mep_system(i)),
    ]);
    add("mep_run", true, |c| {
        let s = RunSpec::pipe(c.sys, c.lv, PipeMaterial::Copper, 15, vec![(60.0, 0.0, 1.0), (62.0, 0.0, 1.0)])?;
        c.m.add_mep_run(&s)
    }, &[("delete_mep_run", |c, i| c.m.delete_mep_run(i))]);
    add("elec_circuit", false, |c| {
        let panel = comp_on(c, CompHost::Wall(c.wall))?;
        c.m.add_circuit(&CircuitSpec::new(panel, CircuitKind::Power, vec![]))
    }, &[
        ("delete_circuit", |c, i| c.m.delete_circuit(i)),
        ("with its panel", |c, i| {
            let p = parent(c, "SELECT panel FROM elec_circuit WHERE id=?1", i)?;
            c.m.delete_component(p)
        }),
    ]);
    add("toposolid", true, |c| c.m.add_toposolid(&topo_spec()), &[("delete_toposolid", |c, i| c.m.delete_toposolid(i))]);
    add("topo_region", true, |c| c.m.add_topo_region(c.topo, "G", "Grass", &ring(102.0, 2.0, 2.0, 2.0)), &[
        ("delete_topo_region", |c, i| c.m.delete_topo_region(i)),
    ]);
    add("topo_pad", true, pad, &[("delete_pad", |c, i| c.m.delete_pad(i))]);
    add("grid", true, |c| c.m.add_grid(&GridSpec::line("Q", (0.0, -5.0), (0.0, 20.0))), &[
        ("delete_grid", |c, i| c.m.delete_grid(i)),
    ]);
    add("ref_plane", true, |c| c.m.add_ref_plane("RP", (0.0, 0.0), (5.0, 0.0)), &[
        ("delete_ref_plane", |c, i| c.m.delete_ref_plane(i)),
    ]);
    add("level", false, |c| c.m.add_level("L9", 30.0), &[("delete_level", |c, i| c.m.delete_level(i))]);
    add("mesh", true, mesh, &[
        ("delete_mesh", |c, i| c.m.delete_mesh(i)),
        ("delete_imported", |c, i| c.m.delete_imported(&[("mesh", i)])),
    ]);
    add("solid", true, solid, &[("delete_solid", |c, i| c.m.delete_solid(i))]);
    add("mass", true, |c| c.m.add_mass(&MassSpec {
        level: c.lv, name: "M".into(), void: false, inplace: false,
        form: Form::Cuboid { lo: (0.0, 150.0, 0.0), hi: (2.0, 152.0, 2.0) },
    }), &[("delete_mass", |c, i| c.m.delete_mass(i))]);
    add("freeform", false, facade, &[("delete_freeform", |c, i| c.m.delete_freeform(i))]);
    add("shell_elem", false, |c| {
        let h = facade(c)?;
        let layers = vec![ShellLayer { name: "Cover".into(), material: "Cover".into(), thickness: 0.2 }];
        let s = c.m.shell_on_host(h, ShellKind::Roof, layers, ShellSide::Normal, vec![], "Dome roof")?;
        c.m.add_shell_elem(&s)
    }, &[("delete_shell_elem", |c, i| c.m.delete_shell_elem(i))]);
    add("panel_system", false, |c| {
        let host = facade(c)?;
        let layout = PanelLayout {
            cols: Spacing::Equal(4), rows: Rows::Spacing(Spacing::Equal(4)), pattern: Pattern::Quad,
            limits: PanelLimits::default(), planarize: 0,
        };
        c.m.add_panel_system(&PanelSystemSpec {
            host, name: "CW".into(), material: "Glass".into(), layout, mullion: [0.06, 0.15], glass: 0.024,
        })
    }, &[
        ("delete_panel_system", |c, i| c.m.delete_panel_system(i)),
        ("with its host", |c, i| {
            let h = parent(c, "SELECT host FROM panel_system WHERE id=?1", i)?;
            c.m.delete_freeform(h)
        }),
    ]);
    add("view_def", true, |c| c.m.add_view_def(&SectionSpec {
        kind: ViewKind::Section, name: "1-1".into(), a: (3.0, -1.0), b: (3.0, 5.0), depth: 10.0, far_clip: false,
    }), &[("delete_view_def", |c, i| c.m.delete_view_def(i))]);
    add("sheet", false, |c| c.m.add_sheet(&SheetDef::new("A-9", "Plan")), &[("delete_sheet", |c, i| c.m.delete_sheet(i))]);
    add("dim", true, |c| {
        let refs = vec![DimRef::WallEnd { wall: c.wall, face: 0, end: 0 }, DimRef::WallEnd { wall: c.wall, face: 0, end: 1 }];
        c.m.add_dim(&DimSpec {
            level: c.lv, kind: DimKind::Linear, refs, dir: (0.0, 0.0), side: 1.0, offset: 0.0, tier: -1, auto: false,
        })
    }, &[("delete_dim", |c, i| c.m.delete_dim(i))]);
    // a tag is a row of `dim` too, with its own delete and a cascade from its element
    add("dim", true, |c| {
        let s = wall_at(c, 30.0);
        let w = c.m.add_wall(&s)?;
        c.m.tag_element(c.lv, TagHost::Wall(w), false)
    }, &[
        ("delete_tag", |c, i| c.m.delete_tag(i)),
        ("tag with its wall", |c, i| { let w = parent(c, "SELECT max(id) FROM wall WHERE ?1>0", i)?; c.m.delete_wall(w) }),
    ]);
    add("anno", false, |c| {
        let s = AnnoShape::Line { pts: vec![(0.0, 0.0), (1.0, 0.0)], closed: false };
        c.m.add_anno(AnnoView::Plan(c.lv), &s, None, None)
    }, &[("delete_annos", |c, i| c.m.delete_annos(&[i]))]);
    add("d_line", true, |c| c.m.add_line(c.layer, None, (0.0, 0.0), (1.0, 0.0)), &[
        ("delete_entity", |c, i| c.m.delete_entity(Entity::Line, i)),
    ]);
    add("d_polyline", true, |c| {
        let v = |x: f64| Vertex { x, y: 0.0, bulge: 0.0 };
        c.m.add_polyline(c.layer, None, false, &[v(0.0), v(1.0)])
    }, &[("delete_entity", |c, i| c.m.delete_entity(Entity::Polyline, i))]);
    add("d_arc", true, |c| c.m.add_arc(c.layer, None, (0.0, 0.0), 1.0, 0.0, 1.0), &[
        ("delete_entity", |c, i| c.m.delete_entity(Entity::Arc, i)),
    ]);
    add("d_text", true, |c| c.m.add_text(c.layer, None, (0.0, 0.0), 0.25, 0.0, "t"), &[
        ("delete_entity", |c, i| c.m.delete_entity(Entity::Text, i)),
    ]);
    add("d_insert", true, insert, &[("delete_entity", |c, i| c.m.delete_entity(Entity::Insert, i))]);
    v
}

/// The positive control: the shared row sweep of every operation cleans it.
const CONTROL: &str = "pparam_val";
const SIDE: [&str; 5] = ["prop", "value_src", "elem_depth", "an_override", "analytical_adj"];

/// Name of `table` in the analytical model.
fn adj_kind(table: &str) -> Option<&'static str> {
    ADJ_KINDS.into_iter().find(|k| k.1 == table).map(|k| k.0)
}

fn target(table: &str, id: i64) -> Option<String> {
    adj_kind(table).map(|k| match k {
        "wall" | "slab" => panel_key(k, id),
        _ => member_key(k, id),
    })
}

/// Element kinds that get properties outside the tests: from the IFC import, the generator, or
/// the key a publish mints on every drawn body.
const WITH_PROPS: [&str; 33] = [
    "wall", "opening", "curtain_wall", "slab", "room", "grid", "room_sep", "comp", "mep_run", "roof", "ceiling",
    "iso_footing", "strip_footing", "stair", "railing", "ramp", "solid", "mesh", "col", "beam", "brace", "raft",
    "level", "wall_spline", "shaft", "elec_circuit", "freeform", "mass", "truss", "beam_system", "sweep", "soffit",
    "skylight",
];
/// Kinds the IFC import makes: the only place outside the tests that writes `elem_depth`.
const IMPORTED: [&str; 19] = [
    "wall", "opening", "curtain_wall", "slab", "room", "grid", "room_sep", "comp", "mep_run", "roof", "ceiling",
    "iso_footing", "strip_footing", "stair", "railing", "ramp", "solid", "col", "beam",
];

/// Whether the product writes rows of side table `s` for the kind. A row nobody can write is
/// not lost: those are printed apart and fail nothing.
fn reachable(s: &str, table: &str) -> bool {
    match s {
        "prop" => WITH_PROPS.contains(&table),
        "value_src" => !categories(table).is_empty(),
        "elem_depth" => IMPORTED.contains(&table),
        // `set_an_override` has no caller outside the tests yet
        "an_override" => false,
        _ => true,
    }
}

/// Categories of a project parameter for the kind (doors and windows are both openings).
fn categories(table: &str) -> Vec<String> {
    crate::params::CATEGORIES.iter().filter(|c| c.1 == table).map(|c| c.0.to_string()).collect()
}

fn fire(table: &str, id: i64) -> Edit {
    Edit::ParamValue { param: "Note".into(), kind: table.into(), id, value: Some(PVal::Text("EI60".into())) }
}

/// One row in every side table that takes the kind, through the public operations.
fn annotate(m: &mut Model, table: &'static str, id: i64) {
    let cats = categories(table);
    if !cats.is_empty() {
        m.add_param(&ParamSpec {
            name: "Note".into(),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: cats,
        })
        .unwrap();
        m.apply_edits(&[fire(table, id)]).unwrap();
    }
    m.set_prop(table, id, "Note", Some((Value::Text("old".into()), ""))).unwrap();
    let src = ValueSrc { kind: SrcKind::Ai, at: 1, session: None, request: None, prompt: None, verified_at: None };
    m.record_value_src(&[(table, id, "Note")], &src).unwrap();
    if Discipline::of_table(table).is_some() {
        m.set_elem_depth(&[(table, id)], 5, None).unwrap();
    }
    if let (Some(k), Some(t)) = (adj_kind(table), target(table, id)) {
        let role = if t.starts_with("p:") { "excluded" } else { "truss" };
        m.set_an_override(&AnOverride {
            id: 0,
            target: t,
            field: "role".into(),
            value: json!(role),
            anchor: None,
            locked: false,
            src: "manual".into(),
            why: None,
        })
        .unwrap();
        m.set_analytical_adj(k, &[id], AnalyticalAdj { start: (0.1, 0.0, 0.0), ..Default::default() }).unwrap();
    }
}

fn n(m: &Model, sql: &str) -> i64 {
    m.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Rows of the element in side table `s`: the rowid first, then every column.
fn rows(m: &Model, s: &str, table: &str, id: i64) -> Vec<String> {
    if n(m, &format!("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='{s}'")) == 0 {
        return vec![];
    }
    let (w, k) = match s {
        "prop" => ("kind=?1 AND ref=?2 AND key='Note'", table.to_string()),
        "value_src" => ("tbl=?1 AND id=?2 AND name='Note'", table.to_string()),
        "elem_depth" => ("tbl=?1 AND id=?2", table.to_string()),
        "pparam_val" => ("kind=?1 AND ref=?2", table.to_string()),
        "an_override" => ("target=?1 AND ?2=?2", target(table, id).unwrap_or_default()),
        _ => ("kind=?1 AND ref=?2", adj_kind(table).unwrap_or_default().to_string()),
    };
    let mut st = m.sql().prepare(&format!("SELECT rowid, * FROM {s} WHERE {w} ORDER BY rowid")).unwrap();
    let cols = st.column_count();
    let v = st
        .query_map(params![k, id], |r| {
            let mut t = String::new();
            for i in 0..cols {
                t += &format!("{:?}|", r.get::<_, Value>(i)?);
            }
            Ok(t)
        })
        .unwrap();
    v.map(Result::unwrap).collect()
}

fn all_rows(m: &Model, table: &str, id: i64) -> Vec<(&'static str, Vec<String>)> {
    SIDE.iter().chain([&CONTROL]).map(|s| (*s, rows(m, s, table, id))).filter(|x| !x.1.is_empty()).collect()
}

fn names(v: &[(&'static str, Vec<String>)]) -> Vec<&'static str> {
    v.iter().map(|x| x.0).collect()
}

fn alive(m: &Model, table: &str, id: i64) -> bool {
    n(m, &format!("SELECT count(*) FROM {table} WHERE id={id}")) > 0
}

/// Makes the element and its rows, deletes it: what the checks start from.
struct Deleted {
    c: Cx,
    id: i64,
    /// The rows before the delete.
    had: Vec<(&'static str, Vec<String>)>,
    /// Journal length before the batch that came before the delete.
    top: i64,
}

fn delete_one(k: &Case, del: Option<Del>) -> Result<Deleted, String> {
    let mut c = cx();
    let id = (k.make)(&mut c).map_err(|e| format!("cannot be made: {e}"))?;
    annotate(&mut c.m, k.table, id);
    let had = all_rows(&c.m, k.table, id);
    let want = 2 + usize::from(!categories(k.table).is_empty()) + usize::from(Discipline::of_table(k.table).is_some()) + 2 * usize::from(adj_kind(k.table).is_some());
    assert_eq!(had.len(), want, "the setup writes every side table of the kind: {:?}", names(&had));
    let top = c.m.op_top().unwrap();
    // a later batch write (an import): its undo deletes the rows above its watermark
    c.m.batch_in("wall_import", &SIDE, |db, _| {
        db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('probe',1,'Note','batch','')", [])?;
        db.execute("INSERT INTO value_src(tbl,id,name,kind,at) VALUES ('probe',1,'Note','ai',1)", [])?;
        db.execute("INSERT INTO elem_depth(tbl,id,depth,discipline) VALUES ('probe',1,1,'arch')", [])?;
        db.execute("INSERT INTO an_override(target,field,value) VALUES ('probe','role','1')", [])?;
        db.execute("INSERT INTO analytical_adj(kind,ref) VALUES ('probe',1)", [])?;
        Ok(())
    })
    .map_err(|e| format!("batch: {e}"))?;
    match del {
        Some(d) => d(&mut c, id),
        None => c.m.delete_items("wall_cut", &[(k.table, id)]),
    }
    .map_err(|e| format!("cannot be deleted: {e}"))?;
    if alive(&c.m, k.table, id) {
        return Err("the row is still there after the delete".into());
    }
    Ok(Deleted { c, id, had, top })
}

/// Runs `f` (the side tables that still hold rows, or what is wrong with the path itself) over
/// every kind and delete path and prints the verdict of every cell (kind, path, side table).
/// Returns the failures that count and the number of clean control cells.
fn over_every_kind(f: impl Fn(&Case, Option<Del>) -> Result<Vec<&'static str>, String>) -> (Vec<String>, usize) {
    let (mut bad, mut control) = (vec![], 0);
    let mut sum: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut kinds: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for k in cases() {
        let mut paths: Vec<(&str, Option<Del>)> = k.dels.iter().map(|d| (d.0, Some(d.1))).collect();
        if k.items {
            paths.push(("delete_items", None));
        }
        for (name, del) in paths {
            let left = match catch_unwind(AssertUnwindSafe(|| f(&k, del))) {
                Ok(Ok(left)) => left,
                Ok(Err(e)) => {
                    bad.push(format!("{} / {name}: {e}", k.table));
                    continue;
                }
                Err(p) => {
                    let m = p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string()));
                    bad.push(format!("{} / {name}: SETUP {}", k.table, m.unwrap_or_default()));
                    continue;
                }
            };
            let has = [
                (SIDE[0], true),
                (SIDE[1], true),
                (SIDE[2], Discipline::of_table(k.table).is_some()),
                (SIDE[3], adj_kind(k.table).is_some()),
                (SIDE[4], adj_kind(k.table).is_some()),
                (CONTROL, !categories(k.table).is_empty()),
            ];
            for (s, _) in has.into_iter().filter(|x| x.1) {
                let v = match (left.contains(&s), reachable(s, k.table)) {
                    (false, _) => "clean",
                    (true, true) => "LEFT",
                    (true, false) => "left, no writer",
                };
                *sum.entry((s, v)).or_default() += 1;
                kinds.entry((s, v)).or_default().insert(k.table);
                println!("cell {} / {name} / {s}: {v}", k.table);
                if v == "LEFT" {
                    bad.push(format!("{} / {name}: {s} is left", k.table));
                }
                control += usize::from(s == CONTROL && v == "clean");
            }
        }
    }
    for (c, k) in kinds {
        println!("{} {}: {} paths, {} kinds {k:?}", c.0, c.1, sum[&c], k.len());
    }
    (bad, control)
}

/// The table of kinds is complete: whatever carries a depth, a phase, an analytical adjustment
/// or an arm in the selection delete is in it, so a new kind cannot come without its case.
#[test]
fn every_deletable_kind_has_a_case() {
    let have: BTreeSet<&str> = cases().iter().map(|k| k.table).collect();
    let mut want: BTreeSet<String> = crate::depth::TABLES.iter().map(|t| t.0.to_string()).collect();
    want.extend(crate::phases::PHASED.iter().map(|t| t.to_string()));
    want.extend(ADJ_KINDS.iter().map(|k| k.1.to_string()));
    let src = include_str!("clip.rs");
    let body = &src[src.find("fn delete_one(").unwrap()..src.find("fn delete_registered(").unwrap()];
    for line in body.lines() {
        // the arm of the kinds only, not the SQL or the kind names in its body
        let Some((arm, _)) = line.split_once("=>") else { continue };
        want.extend(arm.split('"').skip(1).step_by(2).map(str::to_string));
    }
    let missing: Vec<&String> = want.iter().filter(|t| !have.contains(t.as_str())).collect();
    assert!(missing.is_empty(), "kinds without a case: {missing:?}");
    assert!(want.len() > 35, "the arms were read: {want:?}");
}

/// The check can pass: paths that clean their rows are seen as clean by the same code.
#[test]
fn control_paths_that_clean_their_rows_pass_the_check() {
    let passes = |table: &str, path: &str, side: &str| {
        let k = cases().into_iter().find(|k| k.table == table).unwrap();
        let del = k.dels.iter().find(|d| d.0 == path).unwrap().1;
        let Deleted { mut c, id, had, .. } = delete_one(&k, Some(del)).unwrap();
        assert!(names(&had).contains(&side), "{table}: {side} was there before");
        let new = (k.make)(&mut c).unwrap();
        assert_eq!(new, id, "{table}: the freed id was used again");
        assert!(rows(&c.m, side, table, id).is_empty(), "{table} / {side}: gone with the delete");
        c.m.undo().unwrap();
        c.m.undo().unwrap();
        assert_eq!(rows(&c.m, side, table, id), had.iter().find(|h| h.0 == side).unwrap().1, "{table} / {side}: undo");
    };
    passes("mesh", "delete_imported", "prop");
    passes("wall", "delete_wall", "analytical_adj");
    passes("slab", "delete_slab", "analytical_adj");
    passes("brace", "delete_struct", "analytical_adj");
    passes("room", "delete_room", CONTROL);
    passes("comp", "delete_component", CONTROL);
    // a solid turned into a mesh takes its properties along
    let mut c = cx();
    let id = solid(&mut c).unwrap();
    c.m.set_prop("solid", id, "Note", Some((Value::Text("old".into()), ""))).unwrap();
    let had = rows(&c.m, "prop", "solid", id);
    assert_eq!(had.len(), 1);
    c.m.convert_kind(&ConvertRequest::new("solid", id, ConvertTo::Mesh)).unwrap();
    assert!(!alive(&c.m, "solid", id) && rows(&c.m, "prop", "solid", id).is_empty());
    c.m.undo().unwrap();
    assert_eq!(rows(&c.m, "prop", "solid", id), had);
    // the rules of a wall go with it
    let mut c = cx();
    let s = wall_at(&c, 40.0);
    let w = c.m.add_wall(&s).unwrap();
    c.m.add_constraint(&ConstraintSpec { kind: ConstraintKind::LockLength, walls: vec![w], value: None }).unwrap();
    assert_eq!(n(&c.m, "SELECT count(*) FROM constraint_rule"), 1);
    c.m.delete_wall(w).unwrap();
    assert_eq!(n(&c.m, "SELECT count(*) FROM constraint_rule"), 0);
}

/// The next element on the freed id starts with nothing of the deleted one.
#[test]
fn a_new_element_on_a_freed_id_has_nothing_of_the_deleted_one() {
    let (bad, control) = over_every_kind(|k, del| {
        let Deleted { mut c, id, .. } = delete_one(k, del)?;
        let new = (k.make)(&mut c).map_err(|e| format!("SETUP cannot be made again: {e}"))?;
        assert_eq!(new, id, "the freed id was not used again, the case proves nothing");
        let left = names(&all_rows(&c.m, k.table, new));
        // does the old badge show on a value the person gives the new element?
        if !categories(k.table).is_empty() {
            c.m.apply_edits(&[fire(k.table, new)]).unwrap();
            let shown = c.m.value_src(k.table, new, "Note").unwrap().is_some();
            println!("badge {}: {}", k.table, if shown { "SHOWN" } else { "hidden" });
        }
        Ok(left)
    });
    assert!(control > 0, "the control cells were read");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The rows go with the delete, undo brings each back under its rowid, and then the undo of the
/// batch before the delete takes its own rows only.
#[test]
fn undo_of_a_delete_brings_every_row_back_under_its_rowid() {
    let (bad, control) = over_every_kind(|k, del| {
        let Deleted { mut c, id, had, top } = delete_one(k, del)?;
        let left = names(&all_rows(&c.m, k.table, id));
        c.m.undo().map_err(|e| format!("OTHER FAULT, undo of the delete: {e}"))?;
        if !alive(&c.m, k.table, id) {
            return Err("undo did not bring the element back".into());
        }
        let back = all_rows(&c.m, k.table, id);
        if back != had {
            return Err(format!("undo of the delete: {back:?}, had {had:?}"));
        }
        c.m.undo().map_err(|e| format!("undo of the batch: {e}"))?;
        assert_eq!(c.m.op_top().unwrap(), top, "one undo per step");
        let probes: i64 = SIDE
            .iter()
            .zip(["kind", "tbl", "tbl", "target", "kind"])
            .map(|(s, col)| n(&c.m, &format!("SELECT count(*) FROM {s} WHERE {col}='probe'")))
            .sum();
        if probes > 0 {
            return Err(format!("undo of the batch left {probes} of its rows"));
        }
        let back = all_rows(&c.m, k.table, id);
        if back != had {
            return Err(format!("undo of the earlier batch took rows: {back:?}, had {had:?}"));
        }
        Ok(left)
    });
    assert!(control > 0, "the control cells were read");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
