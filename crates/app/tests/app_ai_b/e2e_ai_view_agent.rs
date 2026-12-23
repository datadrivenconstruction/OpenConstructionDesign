// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An outside agent looks, cuts, measures and searches through the stdio forwarder; the view
//! commands it causes are played on a second window, which `reset_view` puts back.

use crate::e2e_ai_common::*;

use ddc_ai::fake::ScriptedProvider;
use ddc_ai::mcp::stdio::{self, StdioConfig};
use ddc_ai::mcp;
use ddc_ai::{MemoryStore, SecretStore};
use ddc_app::ai::mcp_bridge::McpBridge;
use ddc_app::ai::session::UiEvent;
use ddc_app::ai::view_state;
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_app::shell::EditorApp;
use serde_json::{json, Value as J};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Rig {
    ed: Editor,
    /// South, east, north, west walls of a 5 x 3 m room.
    walls: [i64; 4],
    room: i64,
    bridge: McpBridge,
    session: UiSession,
    store: Arc<dyn SecretStore>,
    screen: EditorApp,
}

impl Rig {
    fn new() -> Rig {
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.level;
        let p = [(0.0, 0.0), (5.0, 0.0), (5.0, 3.0), (0.0, 3.0)];
        let walls = std::array::from_fn(|i| add_wall(&mut ed, level, p[i], p[(i + 1) % 4]));
        let spec = ddc_model::RoomSpec { level, name: "Hall".into(), number: "1".into(), point: (2.5, 1.5), height: 2.7 };
        let room = ed.model.add_room(&spec).unwrap();
        ed.reload().unwrap();
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
        let bridge = McpBridge::start(0, store.clone()).unwrap();
        let session = start(&mut ed, cfg(ScriptedProvider::new(vec![])));
        let screen = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        Rig { ed, walls, room, bridge, session, store, screen }
    }

    /// One stdio run of the forwarder: the handshake, then the calls. Reply, error flag, size.
    fn calls(&mut self, calls: &[(&str, J)]) -> Vec<(J, bool, usize)> {
        let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "view agent", "version": "1"}}});
        let mut input = format!("{init}\n{}\n", json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        for (i, (name, args)) in calls.iter().enumerate() {
            let m = json!({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": {"name": name, "arguments": args}});
            input.push_str(&format!("{m}\n"));
        }
        let cfg = StdioConfig {
            port: self.bridge.port(),
            token: mcp::load_token(self.store.as_ref()).unwrap().unwrap(),
            compact: false,
            core: false,
        };
        let job = std::thread::spawn(move || {
            let mut out = Vec::new();
            stdio::run(&cfg, &mut input.as_bytes(), &mut out).unwrap();
            String::from_utf8(out).unwrap()
        });
        let until = Instant::now() + WAIT;
        while !job.is_finished() {
            self.bridge.pump(&mut self.session, &self.ed, None);
            self.session.pump_core(&mut self.ed);
            assert!(Instant::now() < until, "the agent got no answer");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.session.pump_core(&mut self.ed);
        for e in self.session.drain_events() {
            if let UiEvent::View(cmd) = e {
                view_state::apply(&mut self.screen, &cmd);
            }
        }
        let out = job.join().unwrap();
        let replies: Vec<J> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        (1..=calls.len())
            .map(|i| {
                let r = replies.iter().find(|r| r["id"] == i).unwrap_or_else(|| panic!("no reply {i}: {out}"));
                let text = r["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{r}"));
                let v: J = serde_json::from_str(text).unwrap_or_else(|_| json!({"text": text}));
                let failed = r["result"]["isError"].as_bool().unwrap_or(false);
                (v, failed, text.len())
            })
            .collect()
    }

    fn call(&mut self, name: &str, args: J) -> J {
        let (v, failed, size) = self.calls(&[(name, args)]).remove(0);
        assert!(!failed, "{name}: {v}");
        assert_eq!(v["untrusted"], "data", "{name}: {v}");
        assert!(size < 4000, "{name}: {size} characters");
        v
    }

    fn refused(&mut self, name: &str, args: J) -> String {
        let (v, failed, _) = self.calls(&[(name, args.clone())]).remove(0);
        assert!(failed, "{name} {args} went through: {v}");
        v.to_string()
    }

    fn wall(&self, i: usize) -> String {
        format!("wall:{}", self.walls[i])
    }
}

fn num(v: &J) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

#[test]
fn the_agent_looks_and_cuts_and_reset_view_puts_the_view_back() {
    let mut r = Rig::new();
    let before = r.screen.view.camera.clone();
    let was_3d = r.screen.view3d;
    let room = format!("room:{}", r.room);
    let v = r.call("set_3d_view", json!({"look": room, "from": "south", "section": {"box": 0.5}}));
    assert_eq!(v["framed"]["count"], 1, "{v}");
    let (lo, hi) = (&v["framed"]["min"], &v["framed"]["max"]);
    assert!((num(&hi[2]) - num(&lo[2]) - 3.0).abs() < 1e-6, "one storey of room: {v}");
    assert!(r.screen.view3d, "the person sees the 3D view");
    let cut = r.screen.view.section_box.expect("boxed");
    assert!((f64::from(cut.max.x - cut.min.x) - (num(&hi[0]) - num(&lo[0]) + 1.0)).abs() < 1e-3, "margin both sides");
    assert!((r.screen.view.camera.yaw + std::f32::consts::FRAC_PI_2).abs() < 1e-4, "eye on the south");

    let face = format!("{}@face0", r.wall(0));
    let v = r.call("set_3d_view", json!({"section": {"face": face}}));
    assert!((num(&v["section"]["cut_away"][1]) + 1.0).abs() < 1e-6, "outside face0 goes, the wall stays: {v}");
    assert!(r.screen.view.free.is_some() && r.screen.view.section_box.is_none(), "the plane replaces the box");
    for (face, k, out) in [("face1", 1, 1.0), ("top", 2, 1.0), ("bottom", 2, -1.0)] {
        let v = r.call("set_3d_view", json!({"section": {"face": format!("{}@{face}", r.wall(0))}}));
        assert!((num(&v["section"]["cut_away"][k]) - out).abs() < 1e-6, "{face}: {v}");
    }
    r.call("set_3d_view", json!({"section": {"z": 1.5}}));
    let free = r.screen.view.free.expect("cut at a height");
    assert!((free.n.z - 1.0).abs() < 1e-6 && (f64::from(free.at.z) - 1.5 + r.screen.ed.elevation).abs() < 1e-5);
    r.call("set_3d_view", json!({"look": "category=wall", "section": {"box": 0, "turn": 30}}));
    assert!((r.screen.view.turn - 30f32.to_radians()).abs() < 1e-5);
    r.call("set_3d_view", json!({"section": {"off": true}}));
    assert!(r.screen.view.free.is_none() && r.screen.view.section_box.is_none());

    r.call("set_3d_view", json!({"look": r.wall(0), "section": {"z": 1.0}}));
    r.call("reset_view", json!({}));
    let s = &r.screen;
    assert!(s.view3d == was_3d && s.view.free.is_none() && s.view.section_box.is_none() && s.view.turn == 0.0, "one step back");
    assert_eq!((s.view.camera.yaw, s.view.camera.distance), (before.yaw, before.distance));
}

#[test]
fn wrong_views_are_refused_and_move_nothing() {
    let mut r = Rig::new();
    let w = r.wall(0);
    for args in [
        json!({"look": "wall:99999"}),
        json!({"from": "below"}),
        json!({"section": {"z": 1, "off": true}}),
        json!({"section": {}}),
        json!({"section": {"box": 0.2}}),
        json!({"section": {"face": format!("{w}@middle")}}),
        json!({"section": {"face": format!("room:{}", r.room)}}),
        json!({"section": {"z": 1}, "section_box": true}),
    ] {
        r.refused("set_3d_view", args);
    }
    assert!(!view_state::active() && r.screen.view.free.is_none(), "nothing moved");
}

#[test]
fn measuring_returns_the_points_and_takes_features() {
    let mut r = Rig::new();
    let (a, c) = (r.wall(0), r.wall(2));
    let v = r.call("measure", json!({"kind": "clearance", "a": a, "b": c}));
    let (p, q) = (&v["points"][0], &v["points"][1]);
    let d = num(&v["value"]);
    assert!((2.0..3.0).contains(&d), "{v}");
    assert!(((num(&p[1]) - num(&q[1])).abs() - d).abs() < 1e-3, "the points span the gap: {v}");

    let h = r.call("measure_eval", json!({"kind": "clear", "anchors": [format!("{a}@bottom"), format!("{a}@top")]}));
    assert!((num(&h["value"]) - 3.0).abs() < 1e-6, "{h}");
    assert_eq!(h["points"].as_array().map(Vec::len), Some(2), "{h}");
    let w = r.call("measure_eval", json!({"kind": "clear", "anchors": [format!("{a}@face0"), format!("{c}@face0")]}));
    assert!((2.0..4.0).contains(&num(&w["value"])), "{w}");
    let area = r.call("measure_eval", json!({"kind": "area", "anchors": [format!("room:{}", r.room)]}));
    assert!((10.0..15.0).contains(&num(&area["value"])), "{area}");
    let angle = r.call("measure_eval", json!({"kind": "angle", "anchors": [format!("{a}@axis"), format!("{}@axis", r.wall(1))]}));
    assert!((num(&angle["value"]) - 90.0).abs() < 1e-6, "{angle}");

    r.refused("measure_eval", json!({"kind": "clear", "anchors": [format!("{a}@middle"), [0, 0, 0]]}));
    r.refused("measure", json!({"kind": "clearance", "a": "wall:99999", "b": c}));
}

#[test]
fn a_box_search_pages_and_counts_first() {
    let mut r = Rig::new();
    let all = json!({"box": {"min": [-1, -1, -10], "max": [6, 4, 20]}});
    let first = r.call("query_spatial", json!({"inside": all, "cats": ["wall"], "limit": 3}));
    assert_eq!((first["total"].as_u64(), first["returned"].as_u64()), (Some(4), Some(3)), "{first}");
    let rest = r.call("query_spatial", json!({"inside": all, "cats": ["wall"], "limit": 3, "offset": 3}));
    assert_eq!(rest["returned"].as_u64(), Some(1), "{rest}");
    r.refused("query_spatial", json!({"inside": {"box": {"min": [1, 1], "max": [2, 2]}}}));
    // the shared index is rebuilt when the model changes
    let level = r.ed.level;
    add_wall(&mut r.ed, level, (0.0, 1.0), (1.0, 1.0));
    let until = Instant::now() + WAIT;
    while r.ed.model.plan_stale(r.session.head()) {
        r.bridge.pump(&mut r.session, &r.ed, None);
        r.session.pump_core(&mut r.ed);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    let after = r.call("query_spatial", json!({"inside": all, "cats": ["wall"]}));
    assert_eq!(after["total"].as_u64(), Some(5), "{after}");
}
