// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A new element of any kind, saved over the IFC it was added to, is in the file or named as not
//! written. The list of tables is held against the model in `ifc::patch` (`new_kind_tests`).

use std::f64::consts::FRAC_PI_2;
use std::fs;

use ddc_geom::joint::{JFrame, JointKind};
use ddc_geom::nurbs::{self, Trim};
use ddc_geom::member::Shape;
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::steel::ConnKind;
use ddc_geom::wall_edit::Sweep;
use ddc_geom::{v2, v3};
use ddc_io::ifc::patch::{
    base_rebase, check_patched, has_changes, patch_file, PatchError, PatchOutput, REASON_EXPORT, REASON_HOLES, REASON_KIND,
};
use ddc_io::ifc::{export_ifc, export_ifc_with, import_ifc, import_ifc_file, import_ifc_file_with, IfcOptions, ImportReport, LengthUnit};
use ddc_model::source::{Conflict, Pick, Policy};
use ddc_model::{
    BeamLayout, BeamSystemSpec, BraceSpec, CableTrace, CircuitDevice, CircuitKind, CircuitSpec, ColumnSpec, CompHost, CompSpec, DeviceSpec, FootingSpec, FootingStep, FreeformSpec, JointSpec, Just, LayerSpec, Model, OpeningHost, OpeningSpec, PasteOpts, PlaceLevel, RaftSpec,
    RoofKind, RoofSpec, RoomSpec, ShaftSpec, ShellKind, ShellLayer, ShellSide, SkylightSpec, SlabSpec, SolidForm, SolidFrame, SolidSection,
    SolidSpec, SteelConnSpec, StripFootingSpec, SystemKind, TaperSpec, TopoSpec, TrussChord, TrussSpec, TrussWeb, WallSpec,
    ZoneSpec,
};

const REASON_CIRCUITS: &str = "ifc_patch.reason.circuits";
const REASON_ZONE: &str = "ifc_patch.reason.zone";

fn ring(x: f64, y: f64, w: f64, l: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + l), (x, y + l)]
}

fn one(m: &Model, q: &str) -> i64 {
    m.sql().query_row(q, [], |r| r.get(0)).unwrap()
}

fn level(m: &Model) -> i64 {
    one(m, "SELECT id FROM level ORDER BY elevation LIMIT 1")
}

fn wall(m: &mut Model, x: f64) {
    let layer = LayerSpec { material: "brick".into(), thickness: 0.2 };
    let wall_type = one(m, "SELECT COALESCE(MIN(id), 0) FROM wall_type");
    let wall_type = if wall_type > 0 { wall_type } else { m.add_wall_type("W", &[layer]).unwrap() };
    let level = level(m);
    m.add_wall(&WallSpec { a: (x, 20.0), b: (x + 4.0, 20.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
}

fn roof(m: &mut Model, x: f64) {
    let slab_type = m.add_slab_type(&format!("Roof {x}"), &[LayerSpec { material: "deck".into(), thickness: 0.2 }]).unwrap();
    let kind = RoofKind::Footprint { ring: ring(x, 0.0, 10.0, 6.0), slopes: vec![Some(30.0); 4], mansard: None };
    let level = level(m);
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.5, fascia: 0.0, kind }).unwrap();
}

fn vault(m: &mut Model) -> i64 {
    let surface = nurbs::vault(v3(0.0, 0.0, 0.0), v3(6.0, 0.0, 0.0), 4.0, 1.0).unwrap();
    let level = level(m);
    m.add_freeform(&FreeformSpec {
        level,
        name: "Vault".into(),
        material: String::new(),
        surface,
        thickness: 0.0,
        side: ShellSide::Normal,
        trim: Trim::default(),
        origin: "preset".into(),
    })
    .unwrap()
}

fn square(x: f64, side: f64) -> Sketch {
    let p = [v2(x, 0.5), v2(x + side, 0.5), v2(x + side, 0.5 + side), v2(x, 0.5 + side)];
    Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() }
}

/// A square opening in the first roof.
fn opening(m: &mut Model, x: f64) {
    let sk = square(x, 1.0);
    let roof = one(m, "SELECT MIN(id) FROM roof");
    m.add_host_opening(OpeningHost::Roof(roof), &sk, false).unwrap();
}

fn drained(m: &mut Model) {
    let level = level(m);
    let (ring, axis) = (ring(0.0, 0.0, 6.0, 4.0), (1.0, 0.0));
    let t = TaperSpec { level, slab: None, ring, offset: 0.0, slope: 0.02, t_min: 0.05, axis, material: None };
    let t = m.add_taper(&t).unwrap();
    m.add_drain(t, (3.0, 2.0)).unwrap();
}

fn room(m: &mut Model) {
    room_at(m, 40.0, "1");
}

/// A room of its own four walls, 5 by 4 m on their axes: 4.8 by 3.8 m inside.
fn room_at(m: &mut Model, x: f64, number: &str) {
    let level = level(m);
    room_on(m, level, x, number);
}

fn room_on(m: &mut Model, level: i64, x: f64, number: &str) {
    let wall_type = one(m, "SELECT MIN(id) FROM wall_type");
    let p = ring(x, 0.0, 5.0, 4.0);
    for k in 0..4 {
        let (a, b) = (p[k], p[(k + 1) % 4]);
        m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    }
    m.add_room(&RoomSpec { level, name: "R".into(), number: number.into(), point: (x + 2.0, 2.0), height: 2.7 }).unwrap();
}

fn two_sinks(m: &mut Model) {
    let family = m.load_library_family("Sink").unwrap();
    let ctype = m.comp_types(family).unwrap()[0].0;
    let level = level(m);
    for x in [30.0, 32.0] {
        m.add_component(&CompSpec::at(level, ctype, x, 0.0)).unwrap();
    }
}

/// A joint between the two sinks.
fn joined(m: &mut Model) {
    let (a, b) = (one(m, "SELECT MIN(id) FROM comp"), one(m, "SELECT MAX(id) FROM comp"));
    let frame = JFrame::new([30.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).unwrap();
    m.joint_add(&JointSpec { name: String::new(), kind: JointKind::Rigid, a, b: Some(b), frame, rot: None, slide: None }).unwrap();
}

type Build = fn(&mut Model);

/// Kinds the patch has no entity for.
const NAMED: &[(&str, Build)] = &[
    ("iso_footing", |m| {
        let level = level(m);
        m.add_footing(&FootingSpec {
            level,
            column: None,
            at: (1.0, 2.0),
            rotation: 0.0,
            round: false,
            steps: vec![FootingStep { w: 1.5, l: 1.2, h: 0.4 }],
            top_offset: 0.0,
            material: "concrete".into(),
        })
        .unwrap();
    }),
    ("strip_footing", |m| {
        let level = level(m);
        m.add_strip_footings(&[StripFootingSpec {
            level,
            wall: None,
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            bulge: 0.0,
            width: 0.6,
            depth: 0.3,
            ecc: 0.0,
            top_offset: 0.0,
            material: "concrete".into(),
        }])
        .unwrap();
    }),
    ("raft", |m| {
        let level = level(m);
        m.add_raft(&RaftSpec {
            level,
            ring: ring(0.0, 0.0, 8.0, 6.0),
            thickness: 0.3,
            edge_width: 0.6,
            edge_depth: 0.3,
            top_offset: 0.0,
            material: "concrete".into(),
        })
        .unwrap();
    }),
    ("brace", |m| {
        let level = level(m);
        let member_type = m.add_catalog_member_type("L 100x100x10").unwrap();
        let (a, b) = ((0.0, 0.0, 0.0), (4.0, 0.0, 3.0));
        m.add_brace(&BraceSpec { level, member_type, a, b, start: None, end: None, rotation: 0.0 }).unwrap();
    }),
    ("truss", |m| {
        let level = level(m);
        let chord_type = m.add_catalog_member_type("SHS 200x200x10").unwrap();
        let web_type = m.add_catalog_member_type("L 100x100x10").unwrap();
        m.add_truss(&TrussSpec {
            level,
            web: TrussWeb::Warren,
            chord: TrussChord::Flat,
            a: (0.0, 0.0, 6.0),
            b: (12.0, 0.0, 6.0),
            height: 1.5,
            heel: 0.0,
            panels: 6,
            chord_type,
            web_type,
        })
        .unwrap();
    }),
    ("beam_system", |m| {
        let level = level(m);
        let member_type = m.add_catalog_member_type("SHS 200x200x10").unwrap();
        m.add_beam_system(&BeamSystemSpec {
            level,
            member_type,
            ring: ring(0.0, 5.0, 6.0, 4.0),
            holes: vec![],
            start_edge: None,
            z: 3.0,
            angle: FRAC_PI_2,
            spacing: 1.5,
            layout: BeamLayout::FixedStart,
            end_gap: 0.01,
            zjust: Just::Pos,
        })
        .unwrap();
    }),
    ("toposolid", |m| {
        let at = |k: i32| (f64::from(k / 5) * 4.0, f64::from(k % 5) * 5.0);
        m.add_toposolid(&TopoSpec {
            name: "Ground".into(),
            thickness: 1.5,
            material: "earth".into(),
            points: (0..30).map(|k| (at(k).0, at(k).1, 0.05 * at(k).0)).collect(),
            breaklines: vec![],
            boundary: vec![],
        })
        .unwrap();
    }),
    ("skylight", |m| {
        let roof = one(m, "SELECT id FROM roof");
        m.add_skylight(&SkylightSpec { roof, center: (5.0, 1.0), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
    }),
    ("soffit", |m| {
        let roof = one(m, "SELECT id FROM roof");
        m.add_soffit(roof, 0.2, 0.02, Some("timber")).unwrap();
    }),
    ("roof_taper", |m| {
        let level = level(m);
        m.add_taper(&TaperSpec {
            level,
            slab: None,
            ring: ring(0.0, 0.0, 6.0, 4.0),
            offset: 0.0,
            slope: 0.02,
            t_min: 0.05,
            axis: (1.0, 0.0),
            material: None,
        })
        .unwrap();
    }),
    ("shaft", |m| {
        let (level, top_level) = (level(m), one(m, "SELECT id FROM level ORDER BY elevation DESC LIMIT 1"));
        m.add_shaft(&ShaftSpec { level, top_level, base_offset: 0.0, top_offset: 0.0, ring: ring(1.0, 1.0, 1.0, 1.0) }).unwrap();
    }),
    ("solid", |m| {
        let level = level(m);
        m.add_solid(&SolidSpec {
            level,
            name: "Block".into(),
            void: false,
            material: "steel".into(),
            ifc: None,
            frame: SolidFrame::default(),
            form: SolidForm::Extrusion {
                profile: SolidSection::polygon(vec![v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)]),
                start: 0.0,
                end: 0.5,
            },
        })
        .unwrap();
    }),
    ("freeform", |m| {
        vault(m);
    }),
    ("shell_elem", |m| {
        let host = vault(m);
        let layers = vec![ShellLayer { name: "Structure".into(), material: "Concrete".into(), thickness: 0.15 }];
        let s = m.shell_on_host(host, ShellKind::Slab, layers, ShellSide::Reverse, vec![], "Shell").unwrap();
        m.add_shell_elem(&s).unwrap();
    }),
    ("host_opening", |m| opening(m, 2.0)),
    ("wall_sweep", |m| {
        let wall = one(m, "SELECT MIN(id) FROM wall");
        let profile = vec![v2(0.0, 0.0), v2(0.05, 0.0), v2(0.05, 0.1), v2(0.0, 0.1)];
        m.add_wall_sweep(wall, &Sweep { profile, s0: 0.0, s1: 4.0, reveal: false, left: true }).unwrap();
    }),
    ("roof_drain", drained),
    ("mep_system", |m| {
        m.add_mep_system("SA-1", SystemKind::SupplyAir).unwrap();
    }),
];

/// What a save over the source did with row `id` of `table`.
#[derive(Debug, PartialEq)]
enum Fate {
    Written,
    Named,
    /// The source is left alone and the project is written whole beside it.
    Refused,
    Silent,
}

fn fate(table: &str, build: Build) -> Fate {
    fate_on(table, |_| {}, build)
}

/// The same with `more` in the file the project came from.
fn fate_on(table: &str, more: Build, build: Build) -> Fate {
    let dir = std::env::temp_dir().join(format!("ddc-new-kind-{table}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    let mut base = Model::open(":memory:").unwrap();
    base.add_level("L1", 0.0).unwrap();
    base.add_level("L2", 3.0).unwrap();
    wall(&mut base, 0.0);
    roof(&mut base, 0.0);
    more(&mut base);
    fs::write(&src, export_ifc(&base).unwrap()).unwrap();

    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    assert!(!has_changes(&m, &key, &src).unwrap(), "{table}: a fresh import has nothing to save");
    let rows = format!("SELECT count(*) FROM {table}");
    // the table of wall sweeps comes with the first of them
    let known = one(&m, &format!("SELECT count(*) FROM sqlite_master WHERE name='{table}'")) > 0;
    let before = if known { one(&m, &rows) } else { 0 };
    build(&mut m);
    assert_eq!(one(&m, &rows), before + 1, "{table}: the fixture adds one row");
    let id = one(&m, &format!("SELECT MAX(id) FROM {table}"));

    let changed = has_changes(&m, &key, &src).unwrap();
    let p = match patch_file(&m, &key, &src, &out, None) {
        Err(PatchError::Doubt { .. }) if changed => return Fate::Refused,
        p => p.unwrap(),
    };
    let named = p.will_not.iter().enumerate().any(|(i, w)| w.0 == table && p.rows.get(&i) == Some(&id));
    let linked = p.linked.iter().any(|l| l.0 == table && l.1 == id);
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, &fs::read(&out).unwrap()).unwrap();
    let there = linked && one(&back, &rows) == before + 1;
    let _ = fs::remove_dir_all(&dir);
    match (changed && !p.no_changes, there, named) {
        (true, true, _) => Fate::Written,
        (true, false, true) => Fate::Named,
        _ => Fate::Silent,
    }
}

#[test]
fn a_new_element_of_any_kind_is_in_the_source_or_named_as_not_written() {
    let mut wrong = vec![];
    let written: [(&str, Build); 2] = [("wall", |m| wall(m, 10.0)), ("roof", |m| roof(m, 20.0))];
    for (table, build) in written {
        case(&mut wrong, table, || {
            let f = fate(table, build);
            hold(f == Fate::Written, format!("{f:?}, not in the file"))
        });
    }
    for &(table, build) in NAMED {
        case(&mut wrong, table, || {
            let f = fate(table, build);
            hold(f == Fate::Named, format!("{f:?}, not named"))
        });
    }
    case(&mut wrong, "asm_joint", || {
        let f = fate_on("asm_joint", two_sinks, joined);
        hold(f == Fate::Named, format!("{f:?}, not named"))
    });
    // of a room the file has, and of a new one
    case(&mut wrong, "zone", || {
        let f = fate_on("zone", room, |m| {
            let room = one(m, "SELECT id FROM room");
            m.add_zone(&ZoneSpec { name: "Fire 1".into(), rooms: vec![room] }).unwrap();
        });
        hold(f == Fate::Named, format!("{f:?}, not named"))
    });
    case(&mut wrong, "room", || {
        let f = fate("room", room);
        hold(f == Fate::Written, format!("{f:?}, not in the file"))
    });
    case(&mut wrong, "zone of a new room", || {
        let f = fate("zone", |m| {
            room(m);
            let room = one(m, "SELECT id FROM room");
            m.add_zone(&ZoneSpec { name: "Fire 1".into(), rooms: vec![room] }).unwrap();
        });
        hold(f == Fate::Named, format!("{f:?}, not named"))
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn skylight(m: &mut Model) {
    let roof = one(m, "SELECT MIN(id) FROM roof");
    m.add_skylight(&SkylightSpec { roof, center: (3.0, 1.0), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
}

/// Pasted in place: alone, a skylight stays on the roof it was copied from.
fn copied(m: &mut Model, table: &str) {
    let id = one(m, &format!("SELECT MIN(id) FROM {table}"));
    let clip = m.clip_copy(&[(table, id)]).unwrap();
    let r = m.clip_paste(&clip, &PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Same }).unwrap();
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
}

#[test]
fn a_pasted_copy_of_an_imported_skylight_is_named() {
    assert_eq!(fate_on("skylight", skylight, |m| copied(m, "skylight")), Fate::Named);
}

#[test]
fn an_opening_saved_with_its_new_roof_is_not_named_later() {
    let dir = std::env::temp_dir().join(format!("ddc-new-kind-held-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    let mut base = Model::open(":memory:").unwrap();
    base.add_level("L1", 0.0).unwrap();
    wall(&mut base, 0.0);
    fs::write(&src, export_ifc(&base).unwrap()).unwrap();
    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    roof(&mut m, 0.0);
    opening(&mut m, 2.0);

    let p = patch_file(&m, &key, &src, &out, None).unwrap();
    assert!(!p.will_not.iter().any(|w| w.0 == "host_opening"), "{:?}", p.will_not);
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, &fs::read(&out).unwrap()).unwrap();
    assert_eq!(one(&back, "SELECT count(*) FROM host_opening"), 1);
    let plan = m.plan_source_rebase(&key, &p.unwritten, &p.linked).unwrap();
    m.apply_source_rebase(&key, &plan).unwrap();
    assert!(m.openings_not_in_source(&key).unwrap().is_empty());

    opening(&mut m, 5.0);
    let new = one(&m, "SELECT MAX(id) FROM host_opening");
    let roof = one(&m, "SELECT id FROM roof");
    assert_eq!(m.openings_not_in_source(&key).unwrap(), [(new, "roof".to_string(), roof)]);
    let _ = fs::remove_dir_all(&dir);
}

/// Runs one case; what goes wrong in it, a panic too, joins `wrong`, so no case hides the next.
fn case(wrong: &mut Vec<String>, what: &str, run: impl FnOnce() -> Result<(), String>) {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => wrong.push(format!("{what}: {e}")),
        Err(e) => {
            let text = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|t| t.to_string()));
            wrong.push(format!("{what}: panic: {}", text.unwrap_or_default()));
        }
    }
}

fn hold(ok: bool, told: String) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(told)
    }
}

struct Saved {
    changed: bool,
    /// Rows named for their openings.
    named: Vec<(String, i64)>,
    /// The source is left alone and the project is written whole beside it.
    refused: bool,
    /// The written file read back: the source with the edits, or the whole project.
    back: Model,
}

/// What a save over the source did after `edit` on a project read from a file with `more` in it.
fn saved(tag: &str, more: Build, edit: Build) -> Saved {
    let dir = std::env::temp_dir().join(format!("ddc-new-kind-cut-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    let mut base = Model::open(":memory:").unwrap();
    base.add_level("L1", 0.0).unwrap();
    base.add_level("L2", 3.0).unwrap();
    more(&mut base);
    fs::write(&src, export_ifc(&base).unwrap()).unwrap();
    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    assert!(!has_changes(&m, &key, &src).unwrap(), "{tag}: a fresh import has nothing to save");
    edit(&mut m);
    let changed = has_changes(&m, &key, &src).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    let p = match patch_file(&m, &key, &src, &out, None) {
        Err(PatchError::Doubt { .. }) => {
            import_ifc(&mut back, export_ifc(&m).unwrap().as_bytes()).unwrap();
            let _ = fs::remove_dir_all(&dir);
            return Saved { changed, named: vec![], refused: true, back };
        }
        p => p.unwrap(),
    };
    let named = p.will_not.iter().enumerate().filter(|(_, w)| w.1 == REASON_HOLES);
    let named = named.map(|(i, w)| (w.0.clone(), p.rows[&i])).collect();
    import_ifc(&mut back, &fs::read(&out).unwrap()).unwrap();
    let _ = fs::remove_dir_all(&dir);
    Saved { changed: changed && !p.no_changes, named, refused: false, back }
}

/// The change is told: the roof is named and the rest is in the source.
fn roof_named(s: &Saved) -> Result<(), String> {
    let ok = s.changed && !s.refused && s.named.len() == 1 && s.named[0].0 == "roof";
    hold(ok, format!("changed {} refused {} named {:?}", s.changed, s.refused, s.named))
}

fn widen(m: &mut Model) {
    let id = one(m, "SELECT id FROM roof");
    let mut spec = m.roof(id).unwrap();
    spec.overhang = 0.8;
    m.update_roof(id, &spec).unwrap();
}

fn overhang(m: &Model) -> f64 {
    m.roof(one(m, "SELECT id FROM roof")).unwrap().overhang
}

fn window(along: f64, width: f64) -> OpeningSpec {
    OpeningSpec { along, width, sill: 0.9, height: 1.2, kind: "window".into() }
}

fn slab(m: &mut Model, holes: Vec<Vec<(f64, f64)>>) -> i64 {
    let slab_type = m.add_slab_type("Floor", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let level = level(m);
    m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: ring(0.0, 0.0, 10.0, 6.0), holes }).unwrap()
}

#[test]
fn an_opening_of_an_imported_roof_deleted_moved_or_resized_is_named() {
    const ID: &str = "SELECT id FROM host_opening";
    let edits: [(&str, Build); 3] = [
        ("delete", |m| m.delete_host_opening(one(m, ID)).unwrap()),
        ("move", |m| m.update_host_opening(one(m, ID), &square(5.0, 1.0)).unwrap()),
        ("resize", |m| m.update_host_opening(one(m, ID), &square(2.0, 0.8)).unwrap()),
    ];
    let with: Build = |m| {
        roof(m, 0.0);
        opening(m, 2.0);
    };
    let mut wrong = vec![];
    for (what, edit) in edits {
        case(&mut wrong, what, || roof_named(&saved(&format!("roof-{what}"), with, edit)));
    }
    let with: Build = |m| {
        roof(m, 0.0);
        skylight(m);
    };
    case(&mut wrong, "skylight", || {
        roof_named(&saved("roof-skylight", with, |m| m.delete_skylight(one(m, "SELECT id FROM skylight")).unwrap()))
    });
    // the new shape brings the openings of the roof along, and that of the skylight is gone
    case(&mut wrong, "skylight deleted, roof changed", || {
        let s = saved("roof-skylight-shape", with, |m| {
            m.delete_skylight(one(m, "SELECT id FROM skylight")).unwrap();
            widen(m);
        });
        let (left, wide) = (one(&s.back, "SELECT count(*) FROM skylight"), overhang(&s.back));
        let ok = s.changed && s.refused && left == 0 && (wide - 0.8).abs() < 1e-6;
        hold(ok, format!("changed {} refused {} named {:?} skylights {left} overhang {wide}", s.changed, s.refused, s.named))
    });
    case(&mut wrong, "skylight moved, roof changed", || {
        let s = saved("roof-skylight-moved", with, |m| {
            let id = one(m, "SELECT id FROM skylight");
            let mut k = m.skylight(id).unwrap();
            k.center.0 = 5.0;
            m.update_skylight(id, &k).unwrap();
            widen(m);
        });
        if !s.refused {
            return roof_named(&s);
        }
        let there = one(&s.back, "SELECT count(*) FROM skylight WHERE abs(x - 5.0) < 1e-6");
        let wide = overhang(&s.back);
        hold(s.changed && there == 1 && (wide - 0.8).abs() < 1e-6, format!("refused, skylights {there} overhang {wide}"))
    });
    fn lantern(m: &mut Model, x: f64) {
        let roof = one(m, "SELECT id FROM roof");
        m.add_skylight(&SkylightSpec { roof, center: (x, 1.0), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
    }
    let with: Build = |m| {
        roof(m, -5.0);
        lantern(m, -2.5);
    };
    // "2.5 1 .." is a part of "-2.5 1 ..", yet another skylight
    case(&mut wrong, "a new skylight", || {
        let s = saved("roof-skylight-new", with, |m| lantern(m, 2.5));
        hold(s.changed && !s.refused && s.named.is_empty(), format!("changed {} refused {} named {:?}", s.changed, s.refused, s.named))
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_opening_of_an_imported_wall_or_slab_deleted_moved_or_resized_is_in_the_source() {
    const ID: &str = "SELECT id FROM opening";
    let walls: [(&str, Build, Option<(f64, f64)>); 3] = [
        ("delete", |m| m.delete_opening(one(m, ID)).unwrap(), None),
        ("move", |m| m.update_opening(one(m, ID), &window(2.5, 0.8)).unwrap(), Some((2.5, 0.8))),
        ("resize", |m| m.update_opening(one(m, ID), &window(1.0, 1.2)).unwrap(), Some((1.0, 1.2))),
    ];
    let with: Build = |m| {
        wall(m, 0.0);
        m.add_opening(one(m, "SELECT id FROM wall"), &window(1.0, 0.8)).unwrap();
    };
    let mut wrong = vec![];
    for (what, edit, want) in walls {
        case(&mut wrong, &format!("wall {what}"), || {
            let Saved { changed, named, refused, back } = saved(&format!("wall-{what}"), with, edit);
            let mut st = back.sql().prepare("SELECT along, width FROM opening").unwrap();
            let got: Vec<(f64, f64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect();
            let same = got.len() == want.iter().len() && got.iter().zip(&want).all(|(a, b)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
            hold(changed && !refused && named.is_empty() && same, format!("{changed} {refused} {named:?} {got:?}"))
        });
    }

    fn cut(m: &mut Model, holes: &[Vec<(f64, f64)>]) {
        let id = one(m, "SELECT id FROM slab");
        m.set_slab_boundary(id, &ring(0.0, 0.0, 10.0, 6.0), holes).unwrap();
    }
    let slabs: [(&str, Build, f64); 3] = [
        ("delete", |m| cut(m, &[]), 0.0),
        ("move", |m| cut(m, &[ring(5.0, 1.0, 1.0, 1.0)]), 5.0),
        ("resize", |m| cut(m, &[ring(2.0, 1.0, 1.5, 1.5)]), 2.0),
    ];
    let with: Build = |m| {
        slab(m, vec![ring(2.0, 1.0, 1.0, 1.0)]);
    };
    for (what, edit, x) in slabs {
        case(&mut wrong, &format!("slab {what}"), || {
            let Saved { changed, named, refused, back } = saved(&format!("slab-{what}"), with, edit);
            let q = "SELECT COALESCE(MIN(x), 0.0), COALESCE(MAX(x) - MIN(x), 0.0) FROM slab_vertex WHERE ring=1";
            let got: (f64, f64) = back.sql().query_row(q, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            let wide = [("delete", 0.0), ("move", 1.0), ("resize", 1.5)].iter().find(|w| w.0 == what).unwrap().1;
            let same = (got.0 - x).abs() < 1e-6 && (got.1 - wide).abs() < 1e-6;
            hold(changed && !refused && named.is_empty() && same, format!("{changed} {refused} {named:?} {got:?}"))
        });
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_opening_saved_with_its_slab_is_named_once_deleted_moved_or_resized() {
    let dir = std::env::temp_dir().join(format!("ddc-new-kind-slab-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    let mut base = Model::open(":memory:").unwrap();
    base.add_level("L1", 0.0).unwrap();
    wall(&mut base, 0.0);
    fs::write(&src, export_ifc(&base).unwrap()).unwrap();
    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    let host = slab(&mut m, vec![]);
    // the slab as another office has it: without the opening
    let plain = dir.join("plain.ifc");
    patch_file(&m, &key, &src, &plain, None).unwrap();
    let cut = m.add_host_opening(OpeningHost::Slab(host), &square(2.0, 1.0), false).unwrap();
    let p = patch_file(&m, &key, &src, &out, None).unwrap();
    let plan = m.plan_source_rebase(&key, &p.unwritten, &p.linked).unwrap();
    m.apply_source_rebase(&key, &plan).unwrap();
    assert!(m.openings_not_in_source(&key).unwrap().is_empty());
    assert!(m.hosts_with_changed_openings(&key).unwrap().is_empty());

    let named = [("slab".to_string(), host)];
    m.update_host_opening(cut, &square(5.0, 1.0)).unwrap();
    assert_eq!(m.hosts_with_changed_openings(&key).unwrap(), named);
    m.update_host_opening(cut, &square(2.0, 0.8)).unwrap();
    assert_eq!(m.hosts_with_changed_openings(&key).unwrap(), named);
    m.update_host_opening(cut, &square(2.0, 1.0)).unwrap();
    assert!(m.hosts_with_changed_openings(&key).unwrap().is_empty());
    // the saved file read again keeps what it holds: a deletion after that is still told
    fs::copy(&out, &src).unwrap();
    let written = ddc_model::source::file::hash_bytes(&fs::read(&src).unwrap());
    m.sql().execute("UPDATE src_file SET written_hash=?1", [written]).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    m.delete_host_opening(cut).unwrap();
    assert_eq!(m.hosts_with_changed_openings(&key).unwrap(), named);
    assert!(has_changes(&m, &key, &src).unwrap());

    // a file without the opening read: the next save has to name it
    m.undo().unwrap();
    fs::copy(&plain, &src).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    assert_eq!(m.openings_not_in_source(&key).unwrap(), [(cut, "slab".to_string(), host)]);
    let _ = fs::remove_dir_all(&dir);
}

fn steel_column(m: &mut Model) {
    let level = level(m);
    let member_type = m.add_member_type("CHS 168x8", &Shape::Pipe { d: 0.1683, t: 0.008 }, "S355").unwrap();
    m.add_columns(&[ColumnSpec {
        level,
        top_level: None,
        member_type,
        structural: true,
        at: (10.0, 10.0),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    }])
    .unwrap();
}

#[test]
fn a_new_joint_on_an_imported_column_is_named() {
    let fate = fate_on("steel_conn", steel_column, |m| {
        let level = level(m);
        let column = one(m, "SELECT MIN(id) FROM col");
        let members = vec![("column".into(), column)];
        m.add_steel_conn(&SteelConnSpec { level, kind: ConnKind::FootPlate, members, params: Default::default() }).unwrap();
    });
    assert_eq!(fate, Fate::Named);
}

/// A project read from a file, saved over it again and again.
struct Over {
    dir: std::path::PathBuf,
    key: String,
    m: Model,
}

impl Over {
    fn new(tag: &str, more: Build) -> Self {
        Self::written(tag, more, |m| export_ifc(m).unwrap())
    }

    fn written(tag: &str, more: Build, write: fn(&Model) -> String) -> Self {
        let dir = std::env::temp_dir().join(format!("ddc-new-kind-over-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut base = Model::open(":memory:").unwrap();
        base.add_level("L1", 0.0).unwrap();
        more(&mut base);
        fs::write(dir.join("a.ifc"), write(&base)).unwrap();
        let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
        import_ifc_file(&mut m, &dir.join("a.ifc")).unwrap();
        let key = m.sources().unwrap().remove(0).source;
        let o = Over { dir, key, m };
        assert!(!o.changed(), "{tag}: a fresh import has nothing to save");
        o
    }

    fn changed(&self) -> bool {
        has_changes(&self.m, &self.key, &self.dir.join("a.ifc")).unwrap()
    }

    fn patch(&self) -> PatchOutput {
        patch_file(&self.m, &self.key, &self.dir.join("a.ifc"), &self.dir.join("out.ifc"), None).unwrap()
    }

    /// The save as the program does it: the new file takes the place of the source.
    fn save(&self) -> PatchOutput {
        let p = self.patch();
        let (src, out) = (self.dir.join("a.ifc"), self.dir.join("out.ifc"));
        check_patched(&out, p.expect.as_ref().unwrap(), None).unwrap();
        let r = base_rebase(&self.m, &self.key, &p).unwrap();
        fs::copy(&out, &src).unwrap();
        let hash = ddc_model::source::file::hash_file(&src, &|| false).unwrap();
        assert!(self.m.note_source_written(&self.key, &hash).unwrap());
        self.m.apply_source_rebase(&self.key, &r).unwrap();
        p
    }

    fn read_again(&mut self) -> ImportReport {
        import_ifc_file(&mut self.m, &self.dir.join("a.ifc")).unwrap()
    }

    /// Another program writes `new` for `old` in the only line of the file with all of `has`.
    fn rewrite(&self, has: &[&str], old: &str, new: &str) {
        let text = self.text();
        let lines: Vec<&str> = text.lines().filter(|l| has.iter().all(|h| l.contains(h))).collect();
        assert_eq!(lines.len(), 1, "{has:?}: {lines:?}");
        assert_eq!(lines[0].matches(old).count(), 1, "{old} in {}", lines[0]);
        fs::write(self.dir.join("a.ifc"), text.replacen(lines[0], &lines[0].replace(old, new), 1)).unwrap();
    }

    /// Another program puts just these rooms into the only zone of the file.
    fn rezone(&self, numbers: &[&str]) {
        let text = self.text();
        let id = |has: &[&str]| {
            let l = text.lines().find(|l| has.iter().all(|h| l.contains(h))).unwrap_or_else(|| panic!("no {has:?}"));
            l.split('=').next().unwrap().to_string()
        };
        let rooms: Vec<String> = numbers.iter().map(|n| id(&["=IFCSPACE(", &format!("'{n}'")])).collect();
        let tail = format!(",{});", id(&["=IFCZONE("]));
        let line = text.lines().find(|l| l.contains("=IFCRELASSIGNSTOGROUP(") && l.ends_with(&tail)).unwrap();
        let from = line.find("(#").unwrap();
        let to = from + line[from..].find(')').unwrap() + 1;
        self.rewrite(&["=IFCRELASSIGNSTOGROUP(", &tail], &line[from..to], &format!("({})", rooms.join(",")));
    }

    fn conflicts(&self) -> Vec<Conflict> {
        self.m.conflicts(Some(&self.key)).unwrap()
    }

    fn text(&self) -> String {
        fs::read_to_string(self.dir.join("a.ifc")).unwrap()
    }

    /// The file as another project reads it.
    fn read_new(&self) -> Model {
        let mut m = Model::open(":memory:").unwrap();
        import_ifc(&mut m, self.text().as_bytes()).unwrap();
        m
    }
}

impl Drop for Over {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// (kind, row) of what `p` names as not written for `reason`.
fn named_for(p: &PatchOutput, reason: &str) -> Vec<(String, i64)> {
    let named = p.will_not.iter().enumerate().filter(|(_, w)| w.1 == reason);
    named.map(|(i, w)| (w.0.clone(), p.rows[&i])).collect()
}

#[test]
fn a_new_room_is_put_into_its_storey_and_saved_once() {
    let mut o = Over::new("room", |m| wall(m, 0.0));
    let count = |o: &Over, class: &str| o.text().matches(&format!("={class}(")).count();
    let wholes = count(&o, "IFCRELAGGREGATES");
    room(&mut o.m);
    let p = o.save();
    assert!(!p.will_not.iter().any(|w| w.0 == "room"), "{:?}", p.will_not);
    assert!(!o.changed(), "the second save has nothing to do");
    assert_eq!(count(&o, "IFCSPACE"), 1);
    assert_eq!(count(&o, "IFCRELAGGREGATES"), wholes + 1, "a relation of its own");
    let back = o.read_new();
    let q = "SELECT count(*) FROM room r JOIN level l ON l.id=r.level WHERE r.name='R' AND r.number='1' AND l.name='L1'";
    assert_eq!(one(&back, q), 1);
    // inside 4.8 by 3.8: 18.24 m2, 17.2 m around, 2.7 high
    let r = back.room_quantities(one(&back, "SELECT id FROM room")).unwrap().unwrap();
    let off = [r.area - 18.24, r.perimeter - 17.2, r.volume - 49.248];
    assert!(off.iter().all(|d| d.abs() < 1e-6), "{r:?}");
    // and out of it again
    let id = one(&o.m, "SELECT id FROM room");
    o.m.delete_room(id).unwrap();
    o.save();
    assert_eq!(count(&o, "IFCSPACE"), 0);
    assert_eq!(count(&o, "IFCRELAGGREGATES"), wholes);
}

#[test]
fn a_joint_of_imported_components_is_named() {
    let mut o = Over::new("joint", two_sinks);
    joined(&mut o.m);
    let id = one(&o.m, "SELECT id FROM asm_joint");
    assert!(o.changed());
    assert_eq!(named_for(&o.patch(), REASON_EXPORT), [("asm_joint".to_string(), id)]);
}

/// Plan area after all cuts: outer rings run counter-clockwise, holes clockwise.
fn net_area(m: &Model, slab: i64) -> f64 {
    let turn = |r: &Vec<(f64, f64)>| (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>();
    m.slab_view_rings(slab).unwrap().iter().map(|r| turn(r) / 2.0).sum()
}

#[test]
fn an_opening_saved_with_its_slab_stays_one_opening_when_the_file_is_read_again() {
    let mut o = Over::new("slab-again", |m| {
        slab(m, vec![ring(7.0, 1.0, 1.0, 1.0)]);
    });
    let host = one(&o.m, "SELECT id FROM slab");
    let cut = o.m.add_host_opening(OpeningHost::Slab(host), &square(2.0, 1.0), false).unwrap();
    // a new outline takes the opening into the file
    o.m.set_slab_boundary(host, &ring(0.0, 0.0, 10.0, 7.0), &[ring(7.0, 1.0, 1.0, 1.0)]).unwrap();
    let p = o.save();
    assert!(p.will_not.is_empty(), "{:?}", p.will_not);
    assert!(!o.changed());
    // 10 by 7 less the hole and the opening, 1 m2 each
    let area = |o: &Over, want: f64| assert!((net_area(&o.m, host) - want).abs() < 1e-6, "{} m2, not {want}", net_area(&o.m, host));
    area(&o, 68.0);
    let back = o.read_new();
    assert!((net_area(&back, one(&back, "SELECT id FROM slab")) - 68.0).abs() < 1e-6);
    o.read_again();
    assert_eq!(o.m.slab_rings(host).unwrap().len(), 2, "the outline and the hole of the slab itself");
    assert_eq!(o.m.slab_cut_rings(host).unwrap().len(), 1, "the opening");
    area(&o, 68.0);
    assert!(!o.changed(), "reading the file again changes nothing");

    o.m.delete_host_opening(cut).unwrap();
    area(&o, 69.0);
    let named = [("slab".to_string(), host)];
    assert_eq!(named_for(&o.patch(), REASON_HOLES), named);
    // nor does the next reading bring it back
    o.read_again();
    area(&o, 69.0);
    assert_eq!(named_for(&o.patch(), REASON_HOLES), named);
}

/// A wall with a panel and three sockets; two ways feed a socket each.
fn wired(m: &mut Model) {
    wall(m, 0.0);
    let (level, host) = (level(m), one(m, "SELECT id FROM wall"));
    let mut put = |family: &str, ty: &str, x: f64| {
        let mut place = CompSpec::at(level, 0, x, 0.0);
        place.host = CompHost::Wall(host);
        place.at.2 = 1.2;
        m.mep_place(&DeviceSpec { family: family.into(), ty: ty.into(), place, system: None, flow: None }).unwrap().comp
    };
    let panel = put("Distribution Board", "400x600", 0.5);
    let sockets = [1.5, 2.5, 3.5].map(|x| put("Socket Outlet", "Single", x));
    for (k, load) in [(0, Some(300.0)), (1, None)] {
        let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![fed(sockets[k], load)]);
        c.number = k as u32 + 1;
        c.name = format!("Way {}", k + 1);
        c.trace = vec![CableTrace { level, points: vec![(0.5, 20.0, 2.8), (1.5 + k as f64, 20.0, 2.8)] }];
        m.add_circuit(&c).unwrap();
    }
}

fn fed(comp: i64, load: Option<f64>) -> CircuitDevice {
    CircuitDevice { comp, connector: "Power".into(), load }
}

#[test]
fn circuits_changed_on_an_imported_panel_are_named() {
    let edits: [(&str, Build); 4] = [
        ("renamed", |m| {
            let mut c = m.circuits(None).unwrap().remove(0);
            c.spec.name = "Kitchen".into();
            m.update_circuit(c.id, &c.spec).unwrap();
        }),
        ("cable moved", |m| {
            let id = m.circuits(None).unwrap()[0].id;
            let q = "UPDATE elec_cable SET points='0.5 20.0 2.8;1.75 20.0 2.8' WHERE circuit=?1";
            assert_eq!(m.sql().execute(q, [id]).unwrap(), 1);
        }),
        ("load", |m| {
            let mut c = m.circuits(None).unwrap().remove(0);
            c.spec.devices[0].load = Some(450.0);
            m.update_circuit(c.id, &c.spec).unwrap();
        }),
        ("cable deleted", |m| {
            let id = m.circuits(None).unwrap()[0].id;
            assert_eq!(m.sql().execute("DELETE FROM elec_cable WHERE circuit=?1", [id]).unwrap(), 1);
        }),
    ];
    let mut wrong = vec![];
    for (what, edit) in edits {
        case(&mut wrong, what, || {
            let mut o = Over::new(&format!("circuit-{}", what.replace(' ', "-")), wired);
            let id = o.m.circuits(None).unwrap()[0].id;
            edit(&mut o.m);
            let named = named_for(&o.patch(), REASON_CIRCUITS);
            hold(o.changed() && named == [("elec_circuit".to_string(), id)], format!("changed {} named {named:?}", o.changed()))?;
            // the file still says the old, and a save or another reading does not hide it
            o.save();
            o.read_again();
            let left = named_for(&o.patch(), REASON_CIRCUITS);
            hold(left == [("elec_circuit".to_string(), id)], format!("read again: {left:?}"))
        });
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_circuit_added_to_an_imported_panel_or_deleted_is_named() {
    let mut o = Over::new("circuit-new", wired);
    let ways = o.m.circuits(None).unwrap();
    assert_eq!(ways.len(), 2);
    let panel = ways[0].spec.panel;
    let loads: Vec<Option<f64>> = ways.iter().map(|w| w.spec.devices[0].load).collect();
    assert_eq!(loads, [Some(300.0), None]);
    // 0.5 to 1.5 and 0.5 to 2.5 along the wall
    let run = |k: usize| ways[k].spec.trace[0].points[1].0 - ways[k].spec.trace[0].points[0].0;
    assert!((run(0) - 1.0).abs() < 1e-9 && (run(1) - 2.0).abs() < 1e-9, "{ways:?}");
    o.read_again();
    assert!(!o.changed(), "the same file again");

    let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![]);
    c.number = 3;
    let new = o.m.add_circuit(&c).unwrap();
    assert!(o.changed());
    assert_eq!(named_for(&o.patch(), REASON_KIND), [("elec_circuit".to_string(), new)]);
    o.m.undo().unwrap();
    assert!(!o.changed());

    o.m.delete_circuit(ways[1].id).unwrap();
    assert!(o.changed());
    assert_eq!(named_for(&o.patch(), REASON_CIRCUITS), [("comp".to_string(), panel)]);
    o.m.undo().unwrap();
    assert!(!o.changed());

    // both at once, and still so after a save: the file has the old two ways
    o.m.delete_circuit(ways[1].id).unwrap();
    let new = o.m.add_circuit(&c).unwrap();
    for _ in 0..2 {
        let p = o.save();
        assert_eq!(named_for(&p, REASON_KIND), [("elec_circuit".to_string(), new)]);
        assert_eq!(named_for(&p, REASON_CIRCUITS), [("comp".to_string(), panel)]);
        assert_eq!(o.text().matches("=IFCDISTRIBUTIONCIRCUIT(").count(), 2);
    }
}

#[test]
fn a_room_put_into_a_zone_of_the_file_or_taken_out_is_named() {
    let mut o = Over::new("zone", |m| {
        wall(m, 0.0);
        room_at(m, 40.0, "1");
        room_at(m, 50.0, "2");
        let first = one(m, "SELECT id FROM room WHERE number='1'");
        m.add_zone(&ZoneSpec { name: "Fire 1".into(), rooms: vec![first] }).unwrap();
    });
    let id = |o: &Over, number: &str| one(&o.m, &format!("SELECT id FROM room WHERE number='{number}'"));
    let (a, b, zone) = (id(&o, "1"), id(&o, "2"), one(&o.m, "SELECT id FROM zone"));
    let put = |o: &mut Over, rooms: &[i64]| o.m.update_zone(zone, &ZoneSpec { name: "Fire 1".into(), rooms: rooms.to_vec() }).unwrap();
    let named = |p: &PatchOutput| {
        let mut rooms: Vec<i64> = named_for(p, REASON_ZONE).into_iter().map(|(kind, id)| if kind == "room" { id } else { -1 }).collect();
        rooms.sort();
        rooms
    };
    o.read_again();
    assert!(!o.changed(), "the same file again");

    put(&mut o, &[a, b]);
    assert!(o.changed());
    assert_eq!(named(&o.patch()), [b]);
    o.m.undo().unwrap();
    assert!(!o.changed());

    put(&mut o, &[b]);
    let mut both = vec![a, b];
    both.sort();
    assert_eq!(named(&o.patch()), both);
    o.m.undo().unwrap();

    o.m.delete_zone(zone).unwrap();
    assert_eq!(named(&o.patch()), [a]);
    o.m.undo().unwrap();
    assert!(!o.changed());

    // a new room goes into the file without its zone, and that is told at every save
    room_at(&mut o.m, 60.0, "3");
    let c = id(&o, "3");
    put(&mut o, &[a, c]);
    for _ in 0..2 {
        assert_eq!(named(&o.save()), [c]);
        assert!(o.changed());
    }
    let back = o.read_new();
    assert_eq!((one(&back, "SELECT count(*) FROM room"), one(&back, "SELECT count(*) FROM zone_room")), (3, 1));
    // 4.8 by 3.8 m a room: one in the zone of the file, two in the zone here
    let there = back.zone_area(one(&back, "SELECT id FROM zone")).unwrap();
    let here = o.m.zone_area(zone).unwrap();
    assert!((there - 18.24).abs() < 1e-6 && (here - 36.48).abs() < 1e-6, "{there} {here}");
}

/// Where the only room of the file stands in the project, in the units of the file.
fn room_stands(text: &str) -> [f64; 3] {
    let line = |id: &str| text.lines().find(|l| l.starts_with(&format!("{id}="))).unwrap_or_else(|| panic!("no {id}"));
    let inside = |l: &str| l[l.find('(').unwrap() + 1..l.rfind(')').unwrap()].to_string();
    let space = text.lines().find(|l| l.contains("=IFCSPACE(")).unwrap();
    let mut place = inside(space).split(',').nth(5).unwrap().to_string();
    let mut at = [0.0; 3];
    while place != "$" {
        let args = inside(line(&place));
        let (on, axis) = args.split_once(',').unwrap();
        let point = inside(line(axis)).split(',').next().unwrap().to_string();
        let xyz = inside(line(&point));
        for (a, v) in at.iter_mut().zip(xyz.trim_matches(|c: char| c == '(' || c == ')').split(',')) {
            *a += v.parse::<f64>().unwrap();
        }
        place = on.to_string();
    }
    at
}

fn in_millimetres(m: &Model) -> String {
    export_ifc_with(m, &IfcOptions { length_unit: Some(LengthUnit::Millimetre), ..Default::default() }).unwrap().0
}

/// The new room R of 4.8 by 3.8 m, 2.7 high, on the storey `level`, drawn around x 42, y 2.
fn new_room_is_in(o: &Over, level: &str, elevation: f64, unit: f64) {
    let back = o.read_new();
    let q = format!(
        "SELECT count(*) FROM room r JOIN level l ON l.id=r.level WHERE r.name='R' AND r.number='1' AND l.name='{level}' \
         AND abs(l.elevation - {elevation}) < 1e-6 AND abs(r.px - 42.0) < 1e-6 AND abs(r.py - 2.0) < 1e-6 AND abs(r.height - 2.7) < 1e-6"
    );
    assert_eq!(one(&back, &q), 1);
    let r = back.room_quantities(one(&back, "SELECT id FROM room")).unwrap().unwrap();
    let off = [r.area - 18.24, r.perimeter - 17.2, r.volume - 49.248];
    assert!(off.iter().all(|d| d.abs() < 1e-6), "{r:?}");
    let (at, want) = (room_stands(&o.text()), [42.0 * unit, 2.0 * unit, elevation * unit]);
    assert!(at.iter().zip(want).all(|(a, w)| (a - w).abs() < 1e-6 * unit), "{at:?}, not {want:?}");
}

#[test]
fn a_new_room_goes_into_a_file_in_millimetres_at_its_size() {
    let mut o = Over::written("room-mm", |m| wall(m, 0.0), in_millimetres);
    assert!(o.text().contains(".LENGTHUNIT.,.MILLI.,.METRE."));
    room(&mut o.m);
    let p = o.save();
    assert!(!p.will_not.iter().any(|w| w.0 == "room"), "{:?}", p.will_not);
    assert!(!o.changed());
    new_room_is_in(&o, "L1", 0.0, 1000.0);
}

#[test]
fn a_new_room_on_a_raised_storey_stands_on_it() {
    let base: Build = |m| {
        m.add_level("L2", 3.5).unwrap();
        wall(m, 0.0);
    };
    let writers: [(&str, fn(&Model) -> String, f64); 2] = [("m", |m| export_ifc(m).unwrap(), 1.0), ("mm", in_millimetres, 1000.0)];
    let mut wrong = vec![];
    for (unit, write, k) in writers {
        case(&mut wrong, unit, || {
            let mut o = Over::written(&format!("room-raised-{unit}"), base, write);
            let level = one(&o.m, "SELECT id FROM level WHERE name='L2'");
            room_on(&mut o.m, level, 40.0, "1");
            let p = o.save();
            hold(!p.will_not.iter().any(|w| w.0 == "room"), format!("{:?}", p.will_not))?;
            new_room_is_in(&o, "L2", 3.5, k);
            Ok(())
        });
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Two rooms, the first in the zone Fire 1.
fn zoned(m: &mut Model) {
    wall(m, 0.0);
    room_at(m, 40.0, "1");
    room_at(m, 50.0, "2");
    let first = one(m, "SELECT id FROM room WHERE number='1'");
    m.add_zone(&ZoneSpec { name: "Fire 1".into(), rooms: vec![first] }).unwrap();
}

fn number(m: &Model, number: &str) -> i64 {
    one(m, &format!("SELECT id FROM room WHERE number='{number}'"))
}

/// Rooms of the model and the zone each is in, by number.
fn zones_of(m: &Model) -> Vec<(String, String)> {
    let q = "SELECT r.number, z.name FROM zone_room x JOIN room r ON r.id=x.room JOIN zone z ON z.id=x.zone ORDER BY r.number";
    let mut st = m.sql().prepare(q).unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(|r| r.unwrap()).collect()
}

fn pairs(want: &[(&str, &str)]) -> Vec<(String, String)> {
    want.iter().map(|w| (w.0.to_string(), w.1.to_string())).collect()
}

/// The first room gets another name in the file.
fn renamed_room(o: &Over) {
    o.rewrite(&["=IFCSPACE(", "'1'"], "'R'", "'Hall'");
}

#[test]
fn a_room_put_into_a_zone_here_stays_in_it_when_the_changed_file_is_read_again() {
    let mut o = Over::new("zone-kept", zoned);
    let (a, b, zone) = (number(&o.m, "1"), number(&o.m, "2"), one(&o.m, "SELECT id FROM zone"));
    o.m.update_zone(zone, &ZoneSpec { name: "Fire 1".into(), rooms: vec![a, b] }).unwrap();
    assert_eq!(named_for(&o.save(), REASON_ZONE), [("room".to_string(), b)]);
    renamed_room(&o);
    let r = o.read_again();
    assert_eq!(one(&o.m, "SELECT count(*) FROM room WHERE name='Hall'"), 1, "the change of the file is here");
    assert_eq!(zones_of(&o.m), pairs(&[("1", "Fire 1"), ("2", "Fire 1")]));
    assert_eq!((r.kept_local, r.conflicts), (1, 0), "{:?}", r.warnings);
    // the file still has it in no zone
    assert_eq!(named_for(&o.patch(), REASON_ZONE), [("room".to_string(), b)]);

    o.m.undo().unwrap();
    assert_eq!(zones_of(&o.m), pairs(&[("1", "Fire 1"), ("2", "Fire 1")]));
    assert_eq!(one(&o.m, "SELECT count(*) FROM room WHERE name='Hall'"), 0);
}

#[test]
fn a_zone_deleted_here_stays_deleted_when_the_changed_file_is_read_again() {
    let mut o = Over::new("zone-gone", zoned);
    let zone = one(&o.m, "SELECT id FROM zone");
    o.m.delete_zone(zone).unwrap();
    o.save();
    renamed_room(&o);
    let r = o.read_again();
    assert_eq!((one(&o.m, "SELECT count(*) FROM zone"), zones_of(&o.m)), (0, vec![]));
    assert_eq!((r.kept_local, r.conflicts), (1, 0));
    let a = number(&o.m, "1");
    assert_eq!(named_for(&o.patch(), REASON_ZONE), [("room".to_string(), a)]);
    // the file puts the other room into it as well: that room is in it here too
    o.rezone(&["1", "2"]);
    o.read_again();
    assert_eq!(zones_of(&o.m), pairs(&[("2", "Fire 1")]));
}

#[test]
fn a_room_the_file_moves_in_or_out_of_a_zone_follows_the_file() {
    let mut o = Over::new("zone-file", zoned);
    let zone = one(&o.m, "SELECT id FROM zone");
    for (rooms, want) in [
        (&["1", "2"][..], &[("1", "Fire 1"), ("2", "Fire 1")][..]),
        (&["2"][..], &[("2", "Fire 1")][..]),
    ] {
        let was = zones_of(&o.m);
        o.rezone(rooms);
        let r = o.read_again();
        assert_eq!(zones_of(&o.m), pairs(want));
        assert_eq!((r.kept_local, r.conflicts), (0, 0));
        assert_eq!(one(&o.m, "SELECT id FROM zone"), zone, "the same zone");
        assert!(!o.changed());
        o.m.undo().unwrap();
        assert_eq!(zones_of(&o.m), was);
        o.read_again();
        assert_eq!(zones_of(&o.m), pairs(want));
    }
}

#[test]
fn a_room_moved_here_and_in_the_file_is_a_conflict() {
    let mut o = Over::new("zone-both", zoned);
    let b = number(&o.m, "2");
    o.m.add_zone(&ZoneSpec { name: "Own".into(), rooms: vec![b] }).unwrap();
    o.rezone(&["1", "2"]);
    let here = pairs(&[("1", "Fire 1"), ("2", "Own")]);
    let r = o.read_again();
    assert_eq!(r.conflicts, 1);
    assert_eq!(zones_of(&o.m), here, "nothing is decided");
    // and the question stays while it is not answered
    o.read_again();
    assert_eq!(zones_of(&o.m), here);
    let c = o.conflicts();
    assert_eq!(c.iter().map(|c| (c.kind.as_str(), c.element, c.field.as_str())).collect::<Vec<_>>(), [("room", b, "~zone")]);
    assert_eq!([&c[0].base, &c[0].mine, &c[0].theirs].map(ddc_model::source::show), ["", "Own", "Fire 1"]);

    o.m.resolve_conflicts(&[(c[0].id, Pick::Theirs)]).unwrap();
    assert_eq!(zones_of(&o.m), pairs(&[("1", "Fire 1"), ("2", "Fire 1")]));
    o.m.undo().unwrap();
    assert_eq!((zones_of(&o.m), o.conflicts().len()), (here.clone(), 1));

    o.m.resolve_conflicts(&[(c[0].id, Pick::Mine)]).unwrap();
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.kept_local, o.conflicts().len()), (here, 1, 0));
}

/// Number and name of the circuits.
fn ways(m: &Model) -> Vec<(u32, String)> {
    m.circuits(None).unwrap().into_iter().map(|c| (c.spec.number, c.spec.name)).collect()
}

fn named_ways(want: &[(u32, &str)]) -> Vec<(u32, String)> {
    want.iter().map(|w| (w.0, w.1.to_string())).collect()
}

/// A circuit gets another name in the file.
fn renamed_way(o: &Over, old: &str, new: &str) {
    o.rewrite(&["=IFCDISTRIBUTIONCIRCUIT(", &format!("'{old}'")], &format!("'{old}'"), &format!("'{new}'"));
}

#[test]
fn a_circuit_deleted_here_stays_deleted_when_the_changed_file_is_read_again() {
    let mut o = Over::new("way-kept", wired);
    let second = o.m.circuits(None).unwrap().remove(1);
    o.m.delete_circuit(second.id).unwrap();
    let panel = [("comp".to_string(), second.spec.panel)];
    assert_eq!(named_for(&o.save(), REASON_CIRCUITS), panel);
    // another program changes the other circuit
    renamed_way(&o, "Way 1", "Lights");
    let r = o.read_again();
    assert_eq!(ways(&o.m), named_ways(&[(1, "Lights")]));
    assert_eq!((r.kept_local, r.conflicts), (1, 0), "{:?}", r.warnings);
    assert_eq!(named_for(&o.patch(), REASON_CIRCUITS), panel, "the file still has it");

    o.m.undo().unwrap();
    assert_eq!(ways(&o.m), named_ways(&[(1, "Way 1")]));
}

#[test]
fn a_circuit_changed_only_in_the_file_follows_the_file() {
    let mut o = Over::new("way-file", wired);
    let was = o.m.circuits(None).unwrap();
    renamed_way(&o, "Way 2", "Sockets");
    let r = o.read_again();
    assert_eq!(ways(&o.m), named_ways(&[(1, "Way 1"), (2, "Sockets")]));
    assert_eq!((r.kept_local, r.conflicts), (0, 0));
    let now = o.m.circuits(None).unwrap();
    assert_eq!(now[1].id, was[1].id, "the same circuit");
    assert_eq!((&now[1].spec.devices, &now[1].spec.trace), (&was[1].spec.devices, &was[1].spec.trace));
    assert_eq!(now[0], was[0]);
    assert!(!o.changed());
    o.m.undo().unwrap();
    assert_eq!(o.m.circuits(None).unwrap(), was);

    // no circuit any more: deleted here where the reading may delete
    o.rewrite(&["=IFCDISTRIBUTIONCIRCUIT(", "'Sockets'"], "IFCDISTRIBUTIONCIRCUIT", "IFCDISTRIBUTIONSYSTEM");
    o.read_again();
    assert_eq!(ways(&o.m), named_ways(&[(1, "Way 1"), (2, "Way 2")]));
    let policy = Policy { delete_removed: true, ..Default::default() };
    import_ifc_file_with(&mut o.m, &o.dir.join("a.ifc"), policy).unwrap();
    assert_eq!(ways(&o.m), named_ways(&[(1, "Way 1")]));
    o.m.undo().unwrap();
    assert_eq!(o.m.circuits(None).unwrap(), was);
}

#[test]
fn a_circuit_changed_here_and_in_the_file_is_a_conflict() {
    let edits: [(&str, Build, &[(u32, &str)]); 2] = [
        (
            "renamed",
            |m| {
                let mut c = m.circuits(None).unwrap().remove(1);
                c.spec.name = "Kitchen".into();
                m.update_circuit(c.id, &c.spec).unwrap();
            },
            &[(1, "Way 1"), (2, "Kitchen")],
        ),
        (
            "deleted",
            |m| {
                let id = m.circuits(None).unwrap()[1].id;
                m.delete_circuit(id).unwrap();
            },
            &[(1, "Way 1")],
        ),
    ];
    let mut wrong = vec![];
    for (what, edit, here) in edits {
        case(&mut wrong, what, || {
            let mut o = Over::new(&format!("way-both-{what}"), wired);
            let panel = o.m.circuits(None).unwrap()[0].spec.panel;
            edit(&mut o.m);
            renamed_way(&o, "Way 2", "Sockets");
            let r = o.read_again();
            hold(r.conflicts == 1 && ways(&o.m) == named_ways(here), format!("{} conflicts, {:?}", r.conflicts, ways(&o.m)))?;
            // and the question stays while it is not answered
            o.read_again();
            let c = o.conflicts();
            let told: Vec<_> = c.iter().map(|c| (c.kind.as_str(), c.element, c.field.as_str())).collect();
            hold(told == [("comp", panel, "~circuits:2")], format!("{told:?}"))?;

            // the file's is taken with the next reading, as child rows are
            let st = o.m.resolve_conflicts(&[(c[0].id, Pick::Theirs)]).unwrap();
            hold(st.deferred == 1, format!("{st:?}"))?;
            o.read_again();
            let taken = named_ways(&[(1, "Way 1"), (2, "Sockets")]);
            hold(ways(&o.m) == taken && o.conflicts().is_empty(), format!("taken: {:?}", ways(&o.m)))?;
            o.m.undo().unwrap();
            o.m.undo().unwrap();
            hold(ways(&o.m) == named_ways(here) && o.conflicts().len() == 1, format!("undone: {:?}", ways(&o.m)))?;

            o.m.resolve_conflicts(&[(c[0].id, Pick::Mine)]).unwrap();
            let r = o.read_again();
            let ok = ways(&o.m) == named_ways(here) && o.conflicts().is_empty() && r.kept_local == 1;
            hold(ok, format!("kept: {:?}, {} local", ways(&o.m), r.kept_local))
        });
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The project as version 2.1.5 or older read it: nothing noted of zones and circuits.
fn older(o: &Over) {
    let notes = "UPDATE src_base SET vals=json_remove(CAST(vals AS TEXT), '$.\"~zone\"', '$.\"~circuits\"')";
    o.m.sql().execute(notes, []).unwrap();
    o.m.sql().execute("DELETE FROM src_base WHERE kind='zone'", []).unwrap();
}

fn told_older(r: &ImportReport) -> usize {
    r.warnings.iter().filter(|w| w.contains("older version")).count()
}

/// Every open conflict decided for one side, in one step.
fn decide_all(o: &mut Over, side: Pick) {
    let all: Vec<(i64, Pick)> = o.conflicts().iter().map(|c| (c.id, side)).collect();
    o.m.resolve_conflicts(&all).unwrap();
}

#[test]
fn an_older_project_keeps_its_zones_and_lists_what_differs_from_the_file() {
    let mut o = Over::new("zone-older", zoned);
    let (a, b, zone) = (number(&o.m, "1"), number(&o.m, "2"), one(&o.m, "SELECT id FROM zone"));
    o.m.update_zone(zone, &ZoneSpec { name: "Escape".into(), rooms: vec![a, b] }).unwrap();
    older(&o);
    renamed_room(&o);
    let here = pairs(&[("1", "Escape"), ("2", "Escape")]);
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.conflicts, told_older(&r)), (here.clone(), 2, 1), "{:?}", r.warnings);
    assert_eq!(one(&o.m, "SELECT count(*) FROM room WHERE name='Hall'"), 1, "the change of the file is here");
    let mut told: Vec<_> = o.conflicts().iter().map(|c| [&c.base, &c.mine, &c.theirs].map(ddc_model::source::show)).collect();
    told.sort();
    assert_eq!(told, [["", "Escape", ""], ["", "Escape", "Fire 1"]], "the earlier value is not known");

    o.m.undo().unwrap();
    assert_eq!((zones_of(&o.m), o.conflicts().len()), (here.clone(), 0), "one step back");
    o.read_again();
    decide_all(&mut o, Pick::Theirs);
    assert_eq!((zones_of(&o.m), o.conflicts().len()), (pairs(&[("1", "Fire 1")]), 0));
    o.m.undo().unwrap();
    assert_eq!((zones_of(&o.m), o.conflicts().len()), (here.clone(), 2), "one decision, one step");

    decide_all(&mut o, Pick::Mine);
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.kept_local, o.conflicts().len(), told_older(&r)), (here, 2, 0, 0));
}

#[test]
fn an_older_project_keeps_its_circuits_and_lists_what_differs_from_the_file() {
    let mut o = Over::new("way-older", wired);
    let circuits = o.m.circuits(None).unwrap();
    let mut first = circuits[0].spec.clone();
    first.name = "Kitchen".into();
    o.m.update_circuit(circuits[0].id, &first).unwrap();
    o.m.delete_circuit(circuits[1].id).unwrap();
    older(&o);
    let here = named_ways(&[(1, "Kitchen")]);
    let r = o.read_again();
    assert_eq!((ways(&o.m), r.conflicts, told_older(&r)), (here.clone(), 2, 1), "{:?}", r.warnings);
    let mut fields: Vec<String> = o.conflicts().into_iter().map(|c| c.field).collect();
    fields.sort();
    assert_eq!(fields, ["~circuits:1", "~circuits:2"]);

    decide_all(&mut o, Pick::Theirs);
    o.read_again();
    assert_eq!((ways(&o.m), o.conflicts().len()), (named_ways(&[(1, "Way 1"), (2, "Way 2")]), 0));
    o.m.undo().unwrap();
    o.m.undo().unwrap();
    assert_eq!((ways(&o.m), o.conflicts().len()), (here.clone(), 2));

    decide_all(&mut o, Pick::Mine);
    let r = o.read_again();
    assert_eq!((ways(&o.m), r.kept_local, o.conflicts().len()), (here, 2, 0));
}

/// Twelve rooms, eleven of them moved by the other program: one question with one answer for all.
#[test]
fn many_changes_of_the_file_in_an_older_project_are_taken_with_one_decision() {
    let mut o = Over::new("zone-older-many", |m| {
        zoned(m);
        for k in 3..=12 {
            room_at(m, 30.0 + 10.0 * k as f64, &k.to_string());
        }
    });
    let numbers: Vec<String> = (1..=12).map(|k| k.to_string()).collect();
    o.rezone(&numbers.iter().map(String::as_str).collect::<Vec<_>>());
    older(&o);
    let r = o.read_again();
    assert_eq!((r.conflicts, told_older(&r), zones_of(&o.m)), (11, 1, pairs(&[("1", "Fire 1")])));
    decide_all(&mut o, Pick::Theirs);
    assert_eq!(one(&o.m, "SELECT count(*) FROM zone_room"), 12);
    let r = o.read_again();
    assert_eq!((r.conflicts, r.kept_local, told_older(&r)), (0, 0, 0));
}

#[test]
fn an_older_project_like_its_file_has_no_question() {
    for (tag, build) in [("zone-older-same", zoned as Build), ("way-older-same", wired as Build)] {
        let mut o = Over::new(tag, build);
        older(&o);
        let r = o.read_again();
        assert_eq!((r.conflicts, told_older(&r)), (0, 0), "{tag}: {:?}", r.warnings);
    }
}

#[test]
fn a_zone_renamed_here_or_in_the_file_is_merged_like_any_name() {
    let mut o = Over::new("zone-name", zoned);
    let (a, zone) = (number(&o.m, "1"), one(&o.m, "SELECT id FROM zone"));
    // only the file
    o.rewrite(&["=IFCZONE("], "'Fire 1'", "'Fire 2'");
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.kept_local, r.conflicts), (pairs(&[("1", "Fire 2")]), 0, 0));
    // only here
    o.m.update_zone(zone, &ZoneSpec { name: "Escape".into(), rooms: vec![a] }).unwrap();
    assert!(o.changed());
    let named: Vec<_> = o.save().will_not.into_iter().map(|w| w.0).collect();
    assert_eq!(named, ["zone"], "a save says that the file keeps the old name");
    renamed_room(&o);
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.kept_local, r.conflicts), (pairs(&[("1", "Escape")]), 1, 0));
    // on both sides
    o.rewrite(&["=IFCZONE("], "'Fire 2'", "'Fire 3'");
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.conflicts), (pairs(&[("1", "Escape")]), 1));
    let c = o.conflicts();
    assert_eq!([&c[0].base, &c[0].mine, &c[0].theirs].map(ddc_model::source::show), ["Fire 2", "Escape", "Fire 3"]);
    decide_all(&mut o, Pick::Theirs);
    assert_eq!(zones_of(&o.m), pairs(&[("1", "Fire 3")]));
    o.m.undo().unwrap();
    assert_eq!((zones_of(&o.m), o.conflicts().len()), (pairs(&[("1", "Escape")]), 1));
}

/// The file without the lines that have one of `gone`.
fn without(o: &Over, gone: &[&str]) {
    let kept: String = o.text().split_inclusive('\n').filter(|l| !gone.iter().any(|g| l.contains(g))).collect();
    assert!(kept.len() < o.text().len());
    fs::write(o.dir.join("a.ifc"), kept).unwrap();
}

#[test]
fn a_zone_the_file_empties_is_empty_here_unless_its_room_was_moved_here() {
    let mut o = Over::new("zone-emptied", zoned);
    without(&o, &["=IFCRELASSIGNSTOGROUP("]);
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.conflicts), (vec![], 0));
    assert_eq!(one(&o.m, "SELECT count(*) FROM zone"), 1, "the zone is still in the file");
    o.m.undo().unwrap();
    assert_eq!(zones_of(&o.m), pairs(&[("1", "Fire 1")]));

    let a = number(&o.m, "1");
    o.m.add_zone(&ZoneSpec { name: "Own".into(), rooms: vec![a] }).unwrap();
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.conflicts), (pairs(&[("1", "Own")]), 1));
    // a zone the file does not have at all says nothing of its room
    let mut o = Over::new("zone-dropped", zoned);
    without(&o, &["=IFCRELASSIGNSTOGROUP(", "=IFCZONE("]);
    let r = o.read_again();
    assert_eq!((zones_of(&o.m), r.conflicts), (pairs(&[("1", "Fire 1")]), 0));
}
