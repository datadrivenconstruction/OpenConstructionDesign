// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ways in to the same quality, on the real `ddc` binary: a picture without a window, the
//! method in the command line's own answers, and the connection check and stdio bridge that
//! answer at once when the editor is closed.
#![cfg(feature = "ai")]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-staged-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ddc(args: &[&str]) -> (String, String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc"))
        .args(args)
        .env_remove("DDC_MCP_TOKEN")
        .env_remove("DDC_MCP_PORT")
        .output()
        .unwrap();
    (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned(), o.status.code().unwrap_or(-1))
}

const WALLS: &str = r#"{"title":"Walls","cat":"wall","items":[{"a":[0,0],"b":[8,0]},{"a":[8,0],"b":[8,6]},{"a":[8,6],"b":[0,6]},{"a":[0,6],"b":[0,0]}]}"#;

/// A two-level project with four walls on the first, written by the command line itself.
fn stage_one(dir: &Path) -> String {
    let base = dir.join("base.ddc").to_string_lossy().into_owned();
    let (o, e, c) = ddc(&["new", &base, "--levels", "2", "--quiet"]);
    assert_eq!(c, 0, "{o}{e}");
    let p = dir.join("stage1.ddc").to_string_lossy().into_owned();
    let (o, e, c) = ddc(&["tool", "create_elements", WALLS, "--project", &base, "--out", &p]);
    assert_eq!(c, 0, "{o}{e}");
    p
}

fn decode(f: &Path) -> (u32, u32, Vec<u8>) {
    let mut r = png::Decoder::new(std::fs::File::open(f).unwrap()).read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    (info.width, info.height, buf[..info.buffer_size()].to_vec())
}

#[test]
fn a_saved_write_says_what_to_do_next_and_the_picture_works_without_a_window() {
    let d = tmp("pic");
    let base = d.join("base.ddc").to_string_lossy().into_owned();
    ddc(&["new", &base, "--levels", "2", "--quiet"]);
    let p = d.join("stage1.ddc").to_string_lossy().into_owned();
    let (so, se, code) = ddc(&["tool", "create_elements", WALLS, "--project", &base, "--out", &p]);
    assert_eq!(code, 0, "{so}{se}");
    assert!(so.contains("run_checks --project") && so.contains("ddc render"), "the answer of a saved write names the check and the picture: {so}");
    let (js, _, _) = ddc(&["tool", "create_elements", WALLS, "--project", &base, "--out", &d.join("j.ddc").to_string_lossy(), "--json"]);
    let v: Value = serde_json::from_str(js.trim()).unwrap();
    let next = v["next"].as_array().expect("the JSON answer has next steps");
    assert!(next.iter().any(|n| n.as_str().unwrap().contains("ddc render")), "{v}");

    // 3D
    let pic = d.join("pic.png");
    let (so, se, code) = ddc(&["render", &p, "--out", &pic.to_string_lossy(), "--size", "320"]);
    assert_eq!(code, 0, "{so}{se}");
    assert!(so.contains("colours:") && so.contains("next:"), "{so}");
    let (w, h, px) = decode(&pic);
    assert_eq!((w, h), (320, 200));
    let background = [244u8, 244, 240];
    let model = px.chunks_exact(4).filter(|c| c[..3] != background).count() as f64 / (w * h) as f64;
    assert!(model > 0.03 && model < 0.9, "the walls are drawn on part of the picture: {model}");
    let colours: std::collections::BTreeSet<[u8; 3]> = px.chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect();
    assert!(colours.len() >= 4, "light and shade, not a flat fill: {}", colours.len());

    // plan
    let plan = d.join("plan.png");
    let (so, se, code) = ddc(&["render", &p, "--plan", "Level 1", "--out", &plan.to_string_lossy(), "--size", "800"]);
    assert_eq!(code, 0, "{so}{se}");
    let (w, h, px) = decode(&plan);
    assert_eq!(w, 800);
    assert!(h > 300, "{h}");
    // the same sheet of the empty project has the frame and the title block but no walls
    let empty = d.join("empty.png");
    let (so, se, code) = ddc(&["render", &base, "--plan", "Level 1", "--out", &empty.to_string_lossy(), "--size", "800"]);
    assert_eq!(code, 0, "{so}{se}");
    let inked = |px: &[u8]| px.chunks_exact(4).filter(|c| c[0] < 200 || c[1] < 200 || c[2] < 200).count();
    let (_, _, blank) = decode(&empty);
    assert!(inked(&px) > inked(&blank) + 300, "the walls add lines to the plan: {} against {}", inked(&px), inked(&blank));

    // a level that does not exist names the ones that do; a file that is not a PNG is kept
    let (so, se, code) = ddc(&["render", &p, "--plan", "Roof garden"]);
    assert_eq!(code, 2, "{so}{se}");
    assert!(format!("{so}{se}").contains("Level 1"), "{so}{se}");
    let notes = d.join("notes.txt");
    std::fs::write(&notes, "keep me").unwrap();
    let (so, se, code) = ddc(&["render", &p, "--out", &notes.to_string_lossy()]);
    assert_eq!(code, 2, "{so}{se}");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "keep me");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_command_line_teaches_the_same_method_as_the_server() {
    let (so, _, code) = ddc(&["tool", "help", "workflow"]);
    assert_eq!(code, 0, "{so}");
    for w in ["Work in stages", "run_checks", "ddc render", "look at"] {
        assert!(so.contains(w), "{w}: {so}");
    }
    let (list, _, _) = ddc(&["tool", "list"]);
    assert!(list.starts_with("Work in stages"), "{}", &list[..list.len().min(200)]);
    let (topics, _, _) = ddc(&["tool", "help"]);
    assert!(topics.contains("workflow"), "{topics}");
    let (so, se, code) = ddc(&["tool", "render_3d", "{}"]);
    assert_ne!(code, 0);
    assert!(format!("{so}{se}").contains("ddc render"), "a window-only picture tool points to the command: {so}{se}");
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    l.local_addr().unwrap().port()
}

#[test]
fn the_connection_check_says_what_is_wrong_and_the_next_step_when_nothing_listens() {
    let port = free_port().to_string();
    let (so, se, code) = ddc(&["mcp", "check", "--port", &port]);
    assert_eq!(code, 1, "{so}{se}");
    assert!(so.contains("nothing answers") && so.contains("Next:") && so.contains("AI settings"), "{so}");
    let (js, _, code) = ddc(&["mcp", "check", "--port", &port, "--json"]);
    assert_eq!(code, 1);
    let v: Value = serde_json::from_str(js.trim()).unwrap();
    assert_eq!((v["ok"].clone(), v["verdict"].clone()), (json!(false), json!("not_running")));
    assert!(v["steps"].as_array().unwrap().len() == 1 && v["next"].as_str().unwrap().contains(&port));
}

#[test]
fn the_stdio_bridge_answers_a_client_at_once_while_the_editor_is_closed() {
    let port = free_port().to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ddc"))
        .args(["mcp", "stdio"])
        .env("DDC_MCP_PORT", &port)
        .env("DDC_MCP_TOKEN", "t".repeat(32))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(l);
        }
    });
    let mut stdin = child.stdin.take().unwrap();
    let mut ask = |m: Value| -> Value {
        writeln!(stdin, "{m}").unwrap();
        stdin.flush().unwrap();
        // the first answer also covers the start of the process; a hang is a failure here
        let line = rx.recv_timeout(Duration::from_secs(60)).expect("the bridge answers while the editor is closed");
        serde_json::from_str(&line).unwrap()
    };
    let t = std::time::Instant::now();
    let init = ask(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "loop"}}}));
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true, "{init}");
    let list = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    assert_eq!(list["result"]["tools"][0]["name"], "connection_status", "{list}");
    let status = ask(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "connection_status", "arguments": {}}}));
    let text = status["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Next:") && !text.contains(&"t".repeat(32)), "{text}");
    assert!(t.elapsed() < Duration::from_secs(60));
    drop(stdin);
    let end = child.wait().unwrap();
    assert!(end.success(), "the bridge ends when its input ends: {end:?}");
    // every line it wrote was one of the three answers: nothing else reached the protocol stream
    assert_eq!(rx.try_iter().count(), 0);
}

#[test]
fn paths_with_spaces_and_non_latin_letters_work_from_the_stage_to_the_picture() {
    let base = tmp("paths");
    let d = base.join("Мой проект 家 with spaces");
    std::fs::create_dir_all(&d).unwrap();
    let p = stage_one(&d);
    let shot = d.join("вид 3D.png");
    let (so, se, code) = ddc(&["render", &p, "--out", &shot.to_string_lossy(), "--size", "300"]);
    assert_eq!(code, 0, "{so}{se}");
    assert!(decode(&shot).0 == 300 && so.contains("вид 3D.png"), "{so}");
    let plan = d.join("план 平面.png");
    let (so, se, code) = ddc(&["render", &p, "--plan", "Level 1", "--out", &plan.to_string_lossy(), "--size", "600"]);
    assert_eq!(code, 0, "{so}{se}");
    assert_eq!(decode(&plan).0, 600);
    let (so, se, code) = ddc(&["tool", "run_checks", "--project", &p]);
    assert_eq!(code, 0, "{so}{se}");
    let _ = std::fs::remove_dir_all(&base);
}
