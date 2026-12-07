// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family piece the AI places without naming a host takes the host, place and turn the
//! Component tool gives it at the same plan point.
use super::*;
use crate::tools::component::{spec_for, HostHint};
use ddc_model::{CompHost, LayerSpec};
use serde_json::json;

const PENDANT: &str =
    "family Pendant\ncategory furniture\nhost ceiling\nparam H length type 200mm\n\
extrude Body rect(0, 0, 100mm, 100mm) z(0, H)\ntype \"Hanging\" H=200mm\n";
const PLUG: &str = "family Plug\ncategory furniture\nhost face\nparam H length type 80mm\n\
extrude Body rect(0, 0, 80mm, 40mm) z(0, H)\ntype \"Outlet\" H=80mm\n";

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let m = &mut ed.model;
    m.load_family(PENDANT).unwrap();
    m.load_family(PLUG).unwrap();
    let layer = [LayerSpec {
        material: "Concrete".into(),
        thickness: 0.2,
    }];
    let st = m.add_slab_type("Deck", &layer).unwrap();
    let sq = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    m.add_slab(&ddc_model::SlabSpec {
        level: lv,
        slab_type: st,
        offset: 0.0,
        outer: sq.clone(),
        holes: vec![],
    })
    .unwrap();
    m.add_ceiling(&ddc_model::CeilingSpec {
        level: lv,
        slab_type: st,
        height: 2.7,
        outer: sq,
        holes: vec![],
    })
    .unwrap();
    ed.reload().unwrap();
    let mut r = PureRun::of_editor(&ed, "comp_host_wall");
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "wall", "items": [{"a": [0, 0], "b": [8, 0]}]}),
    );
    assert!(!o.is_error, "{}", o.text);
    r.apply(
        &mut ed,
        &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000),
    )
    .unwrap();
    ed
}

/// Host, plan place and turn of the newest component.
fn last(ed: &Editor) -> (CompHost, f64, f64, f64) {
    let sql = "SELECT x, y, rotation, host_wall, host_slab, host_ceiling FROM comp ORDER BY id DESC LIMIT 1";
    ed.model
        .sql()
        .query_row(sql, [], |r| {
            let host = match (
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, Option<i64>>(5)?,
            ) {
                (Some(w), _, _) => CompHost::Wall(w),
                (_, Some(s), _) => CompHost::Floor(s),
                (_, _, Some(c)) => CompHost::Ceiling(c),
                _ => CompHost::None,
            };
            Ok((host, r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap()
}

#[test]
fn a_piece_placed_without_a_host_takes_the_component_tools_host() {
    let mut ed = editor();
    // ceiling family under the ceiling; face family by a wall, then in the open over the slab
    for (fam, ty, q) in [
        ("Pendant", "Hanging", (3.0, 3.0)),
        ("Plug", "Outlet", (2.0, 0.2)),
        ("Plug", "Outlet", (4.0, 3.0)),
    ] {
        let ui = spec_for(
            &ed,
            ed.level,
            0.0,
            ddc_geom::v2(q.0, q.1),
            fam,
            HostHint::Auto,
        )
        .unwrap();
        assert!(
            !matches!(ui.host, CompHost::None),
            "{fam} at {q:?}: the tool finds a host"
        );
        let mut r = PureRun::of_editor(&ed, "comp_host_place");
        let o = r.call(
            "create_elements",
            &json!({"title": "t", "cat": "comp", "items": [{"type": ty, "at": [q.0, q.1, 0.3]}]}),
        );
        assert!(!o.is_error, "{fam}: {}", o.text);
        r.apply(
            &mut ed,
            &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000),
        )
        .unwrap();
        let (host, x, y, rot) = last(&ed);
        assert_eq!(host, ui.host, "{fam} at {q:?}");
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(
            near(x, ui.at.0) && near(y, ui.at.1) && near(rot, ui.rotation),
            "{fam} at {q:?}: {x} {y} {rot} vs {:?}",
            ui
        );
    }
}
