// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plan semantics read back from a model: a generated project reads back as it was built, a
//! building drawn by hand without the generator reads by its room names, and the tools that
//! make rooms by hand store the kind the importer reads.

use crate::e2e_ai_common;

use ddc_app::ai::{gen_arcs, gen_import, project_plan};
use ddc_app::editor::Editor;
use ddc_gen::project::{GProject, PStorey};
use e2e_ai_common::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::io::Read;

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

type Tally = BTreeMap<String, usize>;

fn tally<'a>(words: impl Iterator<Item = &'a str>) -> Tally {
    let mut t = Tally::new();
    for w in words {
        *t.entry(w.to_string()).or_default() += 1;
    }
    t
}

/// Room kinds, wall roles and shaft kinds of every storey, then of every basement.
fn semantics(p: &GProject) -> Vec<(Tally, Tally, Tally)> {
    let one = |s: &PStorey| {
        (
            tally(s.rooms.iter().map(|r| r.kind.key())),
            tally(s.layout.walls.iter().map(|w| w.role.key())),
            tally(s.layout.shafts.iter().map(|h| h.kind.key())),
        )
    };
    p.storeys.iter().chain(&p.basements).map(one).collect()
}

/// The trapezoid office of the run corpus, generated and applied, reads back storey by storey
/// with the same room kinds, wall roles and shaft kinds; the reading is the same every time.
#[test]
fn a_generated_project_reads_back_as_it_was_built() {
    let mut ed = editor();
    let spec = json!({"typology": "office", "floors": 3, "footprint": {"polygon": [[0, 0], [36, 0], [30, 16], [6, 16]]}});
    let (mut s, provider) = run(
        &mut ed,
        vec![tool("generate_project", json!({ "spec": spec }))],
    );
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut ed);
    let input = project_plan::stored(&ed.model)
        .unwrap()
        .last()
        .expect("a stored project")
        .1["input"]
        .clone();
    let built = project_plan::build_on(&ed.model, &input).unwrap();
    let (want, _) = gen_arcs::merge(&built.project);

    let got = gen_import::import(&ed.model).unwrap();
    assert_eq!(
        got.project.storeys.len(),
        want.storeys.len(),
        "{}",
        gen_import::to_json(&got)
    );
    assert_eq!(got.project.basements.len(), want.basements.len());
    assert!(got.roof_level.is_some(), "the roof level is found");
    assert_eq!(
        semantics(&got.project),
        semantics(&want),
        "kinds, roles and shafts per storey"
    );
    assert!(
        got.unresolved.is_empty(),
        "every kind is stored: {:?}",
        got.unresolved
    );
    assert_eq!(
        got.kind_source.get("property").copied(),
        Some(want.storeys.iter().map(|s| s.rooms.len()).sum::<usize>())
    );
    assert_eq!(
        gen_import::import(&ed.model).unwrap(),
        got,
        "the import is deterministic"
    );

    // the tool answers the same reading
    let (_s, provider) = run(
        &mut ed,
        vec![tool("plan_semantics", json!({"title": "dump"}))],
    );
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    let j = parsed(&r[0].0);
    assert_eq!(j["floors"], json!(want.storeys.len()), "{j}");
}

pub(crate) fn hand_office() -> ddc_model::Model {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/s1_hand_office.zip");
    let file = std::fs::File::open(path).unwrap();
    let mut z = zip::ZipArchive::new(file).unwrap();
    let mut bytes = vec![];
    z.by_name("s1.ddc")
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    ddc_model::Model::from_bytes(&bytes).unwrap()
}

/// A two-storey office the assistant drew with editor tools, no generator and no kind
/// properties, room names in Russian: two storeys and the roof, every room a space, the kinds
/// from the room name lists (data, not code), the walls on the slab edge exterior.
#[test]
fn a_hand_drawn_building_reads_by_its_room_names() {
    let m = hand_office();
    let got = gen_import::import(&m).unwrap();
    let j = gen_import::to_json(&got);
    assert_eq!(got.project.storeys.len(), 2, "{j}");
    assert!(got.roof_level.is_some(), "{j}");
    assert_eq!(j["spaces"], json!(23), "{j}");
    assert!(got.unresolved.len() <= 3, "{j}");
    let kinds = tally(
        got.project
            .storeys
            .iter()
            .flat_map(|s| s.rooms.iter().map(|r| r.kind.key())),
    );
    let want: Tally = [
        ("office", 8),
        ("lobby", 2),
        ("corridor", 2),
        ("stair", 2),
        ("technical", 2),
        ("wc", 4),
        ("storage", 2),
        ("meeting", 1),
    ]
    .into_iter()
    .map(|(k, n)| (k.to_string(), n))
    .collect();
    assert_eq!(kinds, want, "{j}");
    for s in &got.project.storeys {
        let roles = tally(s.layout.walls.iter().map(|w| w.role.key()));
        assert!(
            roles.get("exterior").copied().unwrap_or(0) >= 4,
            "{}: {roles:?}",
            s.name
        );
        assert!(s.stair_room.is_some(), "{}", s.name);
        assert!(
            s.rooms
                .iter()
                .zip(&s.layout.rooms)
                .all(|(_, g)| g.polygon.len() >= 3),
            "{}",
            s.name
        );
    }
    assert_eq!(
        gen_import::import(&m).unwrap(),
        got,
        "the import is deterministic"
    );
}

/// The rooms of a closed box, placed by hand with a kind, store it as their `RoomKind`.
#[test]
fn rooms_made_by_hand_store_their_kind() {
    let box_editor = || {
        let mut ed = editor();
        let level = ed.level;
        for (a, b) in [
            ((0.0, 0.0), (10.0, 0.0)),
            ((10.0, 0.0), (10.0, 6.0)),
            ((10.0, 6.0), (0.0, 6.0)),
            ((0.0, 6.0), (0.0, 0.0)),
        ] {
            add_wall(&mut ed, level, a, b);
        }
        ed
    };
    let kind_of = |ed: &Editor| {
        let id: i64 = ed
            .model
            .sql()
            .query_row("SELECT id FROM room", [], |r| r.get(0))
            .unwrap();
        ed.model
            .props("room", id)
            .unwrap()
            .into_iter()
            .find(|p| p.0 == gen_import::ROOM_KIND)
            .map(|p| p.1)
    };
    let text = |s: &str| Some(rusqlite::types::Value::Text(s.to_string()));

    let mut ed = box_editor();
    let level = format!("level:{}", ed.level);
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "place_rooms",
            json!({"title": "Rooms", "level": level, "kind": "office"}),
        )],
    );
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut ed);
    assert_eq!(kind_of(&ed), text("office"));

    let mut ed = box_editor();
    let level = ed.level;
    let room = json!({"title": "WC", "cat": "room", "items": [{"level": level, "point": [5.0, 3.0], "name": "WC", "kind": "wc"}]});
    let bad = json!({"title": "X", "cat": "room", "items": [{"level": level, "point": [5.0, 3.0], "name": "X", "kind": "spaceship"}]});
    let (mut s, provider) = run(
        &mut ed,
        vec![tool("create_elements", bad), tool("create_elements", room)],
    );
    let r = tool_results(&provider);
    assert!(
        r[0].1 && r[0].0.contains("spaceship"),
        "an unknown kind is refused: {}",
        r[0].0
    );
    assert!(!r[1].1, "{}", r[1].0);
    apply_and_check(&mut s, &mut ed);
    assert_eq!(kind_of(&ed), text("wc"));
    let got = gen_import::import(&ed.model).unwrap();
    assert_eq!(
        got.kind_source.get("property"),
        Some(&1),
        "{}",
        gen_import::to_json(&got)
    );
}
