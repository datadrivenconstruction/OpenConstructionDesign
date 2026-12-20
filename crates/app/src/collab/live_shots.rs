// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Two full editor windows in one live session through a local relay: each draws walls at the
//! same time, holds one, points somewhere; both windows are shot after they converge.
//! `DDC_SHOT_DIR` (default docs/design/shots/live). `cargo test -p ddc-app live_shots -- --ignored`

use std::collections::BTreeMap;
use std::time::Duration;

use ddc_model::live::{Relay, Role};
use ddc_ops::{Actor, Cat, Envelope, Group, Len, NewEl, Op, Place, Ref, P3};
use eframe::egui;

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
    let relay = Relay::start("127.0.0.1:0", BTreeMap::from([("t".to_string(), Role::Editor)])).unwrap();
    let mut apps: Vec<EditorApp> = ["Ana", "Ben"]
        .iter()
        .map(|u| {
            let ed = Editor::new_in_memory().unwrap();
            let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
            crate::collab::live_win::join(&mut app, relay.addr, "t", u, 0).unwrap();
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
    let holds = ["wall:south", "wall:north"];
    for ((app, walls), hold) in apps.iter_mut().zip(plan.iter()).zip(holds) {
        for (i, (a, b)) in walls.iter().enumerate() {
            let live = app.collab.live.live.as_mut().unwrap();
            let claims: &[&str] = if i == 0 { &[hold] } else { &[] };
            live.edit(&mut app.ed, &wall(level, *a, *b), claims).unwrap();
            sent += 1;
        }
    }
    let cursors = [([7.0, 1.0, 0.0], "wall:south"), ([1.0, 5.0, 0.0], "wall:north")];
    for (app, (c, sel)) in apps.iter_mut().zip(cursors) {
        crate::collab::live_win::session(app).unwrap().show(c, vec![sel.into()]).unwrap();
    }
    for app in apps.iter_mut() {
        let live = app.collab.live.live.as_mut().unwrap();
        live.tick(&mut app.ed, sent, Duration::from_secs(20)).unwrap();
        assert_eq!((live.applied(), live.pending()), (sent, 0));
    }
    std::thread::sleep(Duration::from_millis(300));
    let size = (1440u32, 900u32);
    for (app, name) in apps.iter_mut().zip(["ana", "ben"]) {
        app.plan.fit(&app.ed);
        render(&rs, app, size);
        let px = render(&rs, app, size);
        crate::shot::save_png(&dir.join(format!("live-{name}.png")), size, &px).unwrap();
    }
    let walls = |app: &EditorApp| app.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(walls(&apps[0]), 4);
    assert_eq!(walls(&apps[1]), 4);
}
