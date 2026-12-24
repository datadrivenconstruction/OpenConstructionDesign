// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Two full editor windows in one live session through a local relay: each draws walls at the
//! same time, holds one, points somewhere; both windows are shot after they converge.
//! `DDC_SHOT_DIR` (default docs/design/shots/live). `cargo test -p ddc-app live_shots -- --ignored`

use std::collections::BTreeMap;
use std::time::Duration;

use ddc_model::live::Role;
use ddc_ops::{Actor, Cat, Envelope, Group, Len, NewEl, Op, Place, Ref, P3};

use crate::editor::Editor;
use crate::shell::EditorApp;

fn wall(level: i64, a: (f64, f64), b: (f64, f64)) -> Envelope {
    let at = |p: (f64, f64)| Place::At { p: P3::m(p.0, p.1, 0.0) };
    let mut e = Envelope::new(Actor::User, "wall");
    e.groups.push(Group {
        id: 1,
        title: "Walls".into(),
        ops: vec![Op::Create {
            slot: 1,
            el: NewEl::Wall {
                level: Ref::Id { cat: Cat::Level, id: level },
                a: at(a),
                b: at(b),
                height: Len::m(3.0),
                top: None,
                ty: None,
                fields: vec![],
            },
        }],
        depends_on: vec![],
        why: String::new(),
    });
    e
}

fn wall_y(app: &EditorApp, id: i64) -> Option<f64> {
    app.ed.model.sql().query_row("SELECT ay FROM wall WHERE id=?1 AND ay=\"by\"", [id], |r| r.get(0)).ok()
}

fn level_env(name: &str, z: f64) -> Envelope {
    let mut e = Envelope::new(Actor::User, "level");
    e.groups.push(Group {
        id: 1,
        title: "Levels".into(),
        ops: vec![Op::Level(ddc_ops::LevelOp::Create { slot: 1, name: name.into(), elevation: Len::m(z) })],
        depends_on: vec![],
        why: String::new(),
    });
    e
}

fn render(rs: &crate::RenderState, app: &mut EditorApp, size: (u32, u32)) -> Vec<u8> {
    let ctx = egui::Context::default();
    crate::shot::frame(rs, &ctx, size, 1.0, 8, None, |c, _| app.ui(c, Some(rs)))
}

#[test]
#[ignore]
fn live_shots() {
    let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
        .expect("graphics adapter");
    let rs = crate::shot::render_state(pick).unwrap();
    let dir = std::env::var("DDC_SHOT_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/shots/live")
    });
    std::fs::create_dir_all(&dir).unwrap();
    // the relay of the ddc-relay binary, on WebSocket; both windows join through the form
    let tokens = std::sync::Arc::new(BTreeMap::from([("t".to_string(), Role::Editor)]));
    let hub = std::sync::Arc::new(std::sync::Mutex::new(ddc_relay::Hub::default()));
    let url = format!("ws://{}", ddc_relay::ws::serve_ws("127.0.0.1:0", hub, tokens).unwrap());
    // one project at both: a session refuses anything else
    let project = Editor::new_in_memory().unwrap().model.to_bytes().unwrap();
    let mut apps: Vec<EditorApp> = [("Ana", 5), ("Ben", 1)]
        .iter()
        .map(|(u, slot)| {
            let ed = Editor::seeded(ddc_model::Model::from_bytes(&project).unwrap()).unwrap();
            let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
            crate::collab::live_win::fill_join(&mut app, &url, "t", u, *slot);
            crate::collab::live_win::press_join(&mut app).unwrap();
            app
        })
        .collect();
    let level = apps[0].ed.level;
    // at the same time: Ana draws the south and east walls, Ben the north and west ones
    let plan = [
        vec![((0.0, 0.0), (8.0, 0.0)), ((8.0, 0.0), (8.0, 6.0))],
        vec![((8.0, 6.0), (0.0, 6.0)), ((0.0, 6.0), (0.0, 0.0))],
    ];
    let mut sent = 0;
    for (app, walls) in apps.iter_mut().zip(plan.iter()) {
        for (a, b) in walls {
            let live = app.collab.live.live.as_mut().unwrap();
            live.edit(&mut app.ed, &wall(level, *a, *b), &[]).unwrap();
            sent += 1;
        }
    }
    for app in apps.iter_mut() {
        let live = app.collab.live.live.as_mut().unwrap();
        live.tick(&mut app.ed, sent, Duration::from_secs(20)).unwrap();
    }
    // each holds one wall (south for Ana, north for Ben) with an edit that names it
    let ids: Vec<i64> = {
        let db = apps[0].ed.model.sql();
        let mut st = db.prepare("SELECT id FROM wall ORDER BY id").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(ids.len(), 4);
    let south = ids.iter().copied().find(|id| wall_y(&apps[0], *id) == Some(0.0)).unwrap();
    let north = ids.iter().copied().find(|id| wall_y(&apps[0], *id) == Some(6.0)).unwrap();
    for ((app, held), (z, name)) in apps.iter_mut().zip([south, north]).zip([(3.0, "Upper"), (6.0, "Roof")]) {
        let key = format!("wall:{held}");
        let live = app.collab.live.live.as_mut().unwrap();
        live.edit(&mut app.ed, &level_env(name, z), &[key.as_str()]).unwrap();
        sent += 1;
        app.ed.selection = vec![crate::editor::Sel::Wall(held)];
    }
    let cursors = [(7.0, 1.0), (1.0, 5.0)];
    for app in apps.iter_mut() {
        let live = app.collab.live.live.as_mut().unwrap();
        live.tick(&mut app.ed, sent, Duration::from_secs(20)).unwrap();
        assert_eq!((live.applied(), live.pending()), (sent, 0));
    }
    // frames send each own cursor and selection; a few rounds let both sides hear the other
    let size = (1440u32, 900u32);
    for _ in 0..4 {
        for (app, c) in apps.iter_mut().zip(cursors) {
            app.plan.fit(&app.ed);
            render(&rs, app, size);
            app.plan.cursor = Some(ddc_geom::v2(c.0, c.1));
            render(&rs, app, size);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    std::thread::sleep(Duration::from_millis(300));
    for (app, name) in apps.iter_mut().zip(["ana", "ben"]) {
        render(&rs, app, size);
        let px = render(&rs, app, size);
        crate::shot::save_png(&dir.join(format!("live-{name}.png")), size, &px).unwrap();
    }
    let walls = |app: &EditorApp| app.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(walls(&apps[0]), 4);
    assert_eq!(walls(&apps[1]), 4);
    assert!(!crate::collab::live_win::held_outline(&apps[0], &format!("wall:{north}")).is_empty());
    assert!(!crate::collab::live_win::held_outline(&apps[1], &format!("wall:{south}")).is_empty());
}
