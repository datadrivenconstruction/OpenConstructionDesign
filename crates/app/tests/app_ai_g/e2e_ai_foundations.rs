// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Foundations and rebar made or deleted by the assistant end where the footing, strip, raft
//! tools and the rebar Delete leave a twin; a column or wall that has its foundation already
//! is refused as the tools skip it.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::Editor;
use ddc_app::tools::{structx, Active, Kind};
use ddc_geom::member::Shape;
use ddc_geom::v2;
use ddc_model::{ColumnSpec, RaftSpec, RebarFaces, RebarLayout, RebarSetSpec};
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

/// Where the column of `with_column` stands.
const COL_AT: (f64, f64) = (4.0, 3.0);

/// `walls()` with a pipe column at `COL_AT` whose base is 0.5 m above the level.
fn with_column() -> Editor {
    let mut ed = walls();
    let level = ed.level;
    let m = &mut ed.model;
    let t = m.add_member_type("CHS 168x8", &Shape::Pipe { d: 0.1683, t: 0.008 }, "S355").unwrap();
    let spec = ColumnSpec {
        level,
        top_level: None,
        member_type: t,
        structural: true,
        at: COL_AT,
        base_offset: 0.5,
        top_offset: 3.2,
        rotation: 0.0,
        top_at: None,
    };
    m.add_columns(&[spec]).unwrap();
    ed.reload().unwrap();
    ed
}

fn first(ed: &Editor, table: &str) -> i64 {
    ed.model.sql().query_row(&format!("SELECT min(id) FROM {table}"), [], |r| r.get(0)).unwrap()
}

/// `walls()` with a strip footing under the first wall, as the strip tool leaves it.
fn with_strip() -> Editor {
    let mut ed = walls();
    let w = first(&ed, "wall");
    ed.model.strip_footings_under_walls(&[w], 0.6, 0.5, structx::CONCRETE).unwrap();
    ed.reload().unwrap();
    ed
}

/// `walls()` with a raft and a mesh of bars in it.
fn with_rebar() -> Editor {
    let mut ed = walls();
    let level = ed.level;
    let m = &mut ed.model;
    let ring = vec![(0.0, 10.0), (6.0, 10.0), (6.0, 16.0), (0.0, 16.0)];
    let spec = RaftSpec {
        level,
        ring,
        thickness: 0.3,
        edge_width: 0.0,
        edge_depth: 0.0,
        top_offset: 0.0,
        material: structx::CONCRETE.into(),
    };
    let raft = m.add_raft(&spec).unwrap();
    let rtype = m.add_rebar_type("T12 mesh", 0.012, "B500", 0.048).unwrap();
    let layout = RebarLayout::Area { faces: RebarFaces::Both, angle: 0.0, spacing: 0.2, minor_type: rtype, minor_spacing: 0.2 };
    m.add_rebar_sets(&[RebarSetSpec { host_kind: "raft".into(), host: raft, rtype, layout, mark: None }]).unwrap();
    ed.reload().unwrap();
    ed
}

fn armed(ed: &Editor, kind: Kind) -> Active {
    Active::new(kind, ed, Lang::En)
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(fixture: fn() -> Editor, name: &str, args: J, hand: impl Fn(&mut Editor)) {
    let mut ed = fixture();
    let before = live_hash(&ed.model);
    let undo = ed.undo_len();
    let (mut s, provider) = run(&mut ed, vec![tool(name, args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(ed.undo_len(), undo + 1, "{name}: Apply is one undo step");
    let mut twin = fixture();
    let untouched = live_hash(&twin.model);
    hand(&mut twin);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
}

/// The call is refused with `why` in its text; no item, the model untouched.
fn refused(fixture: fn() -> Editor, name: &str, args: J, why: &str) {
    let mut ed = fixture();
    let before = live_hash(&ed.model);
    let (s, provider) = run(&mut ed, vec![tool(name, args.clone())]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{args}: {results:?}");
    assert!(results[0].1 && results[0].0.contains(why), "{args}: {}", results[0].0);
    assert!(s.plan().is_none_or(|p| p.items.is_empty()), "{args}: no item stays");
    assert_eq!(live_hash(&ed.model), before, "{args}");
}

/// A footing on a column takes its top from the column base, as a click of the footing tool on
/// the column; a column that has one already gets no second.
#[test]
fn a_footing_on_a_column_matches_the_footing_click() {
    let col = first(&with_column(), "col");
    let args = json!({"title": "Footing", "cat": "iso_footing", "items": [{"column": format!("column:{col}")}]});
    same_as_hand(with_column, "create_elements", args.clone(), |ed| {
        let a = armed(ed, Kind::Footing);
        let rec = structx::footing(ed, &a, v2(COL_AT.0, COL_AT.1)).unwrap();
        ed.apply_ext(rec).unwrap();
    });
    fn footed() -> Editor {
        let mut ed = with_column();
        let col = first(&ed, "col");
        let a = armed(&ed, Kind::Footing);
        let rec = structx::footing(&ed, &a, v2(COL_AT.0, COL_AT.1)).unwrap();
        ed.apply_ext(rec).unwrap();
        assert_eq!(ed.model.footings_of_column(col).unwrap().len(), 1);
        ed
    }
    refused(footed, "create_elements", args, "has a footing already");
}

/// A strip under a wall runs along its mid-thickness with the strip tool's call; a wall that has
/// one already gets no second.
#[test]
fn a_strip_under_a_wall_matches_the_strip_tool() {
    let w = first(&walls(), "wall");
    let item = json!({"wall": format!("wall:{w}"), "width": 0.6, "depth": 0.5});
    let args = json!({"title": "Strip", "cat": "strip_footing", "items": [item]});
    same_as_hand(walls, "create_elements", args.clone(), |ed| {
        let a = armed(ed, Kind::StripFooting);
        let rec = structx::strip_walls(ed, &a, &[w]).unwrap();
        ed.apply_ext(rec).unwrap();
    });
    refused(with_strip, "create_elements", args, "has a strip footing already");
    let item = json!({"wall": format!("wall:{w}"), "a": [0.0, 0.0], "b": [1.0, 0.0]});
    let args = json!({"title": "Strip", "cat": "strip_footing", "items": [item]});
    refused(walls, "create_elements", args, "takes its axis and top from the wall");
}

/// A raft drawn clockwise with an edge beam is stored as the raft tool stores it.
#[test]
fn a_raft_matches_the_raft_tool() {
    let cw = [(0.0, 10.0), (0.0, 16.0), (8.0, 16.0), (8.0, 10.0)];
    let ring: Vec<[f64; 2]> = cw.iter().map(|p| [p.0, p.1]).collect();
    let item = json!({"ring": ring, "thickness": 0.3, "edge_width": 0.6, "edge_depth": 0.3});
    let args = json!({"title": "Raft", "cat": "raft", "items": [item]});
    same_as_hand(walls, "create_elements", args, |ed| {
        let mut a = armed(ed, Kind::Raft);
        a.opts.ty = a.types.iter().position(|t| t == "300").expect("raft type 300");
        (a.opts.width, a.opts.height, a.opts.base_off) = (0.6, 0.3, 0.0);
        let pts: Vec<_> = cw.iter().map(|p| v2(p.0, p.1)).collect();
        let rec = structx::raft(&a, &pts).unwrap();
        ed.apply_ext(rec).unwrap();
    });
}

/// Deleting a bar set is the rebar Delete.
#[test]
fn deleting_rebar_matches_the_rebar_delete() {
    let set = first(&with_rebar(), "rebar_set");
    let args = json!({"title": "No bars", "target": {"refs": [format!("rebar_set:{set}")]}});
    same_as_hand(with_rebar, "delete_elements", args, |ed| {
        ed.model.delete_rebar(&[set]).unwrap();
    });
}
