// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool serve` as an agent without a shell meets it: it sees pictures, writes exports,
//! saves while it works and is never told to run a command.
#![cfg(feature = "ai")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

const TOKEN: &str = "serve-gaps-test-token-0123456789";

struct Server {
    child: Child,
    out: BufReader<ChildStdout>,
    port: u16,
}

impl Server {
    fn start(args: &[&str]) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
            .args(["tool", "serve"])
            .args(args)
            .env("DDC_MCP_TOKEN", TOKEN)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        Server { child, out, port: ready["port"].as_u64().unwrap() as u16 }
    }

    /// The `result` of one tool call.
    fn call(&self, name: &str, args: Value) -> Value {
        let version = "2026-07-28";
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args,
            "_meta": {"io.modelcontextprotocol/protocolVersion": version,
                "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
                "io.modelcontextprotocol/clientCapabilities": {}}}})
        .to_string();
        let port = self.port;
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nMCP-Protocol-Version: {version}\r\nMcp-Method: tools/call\r\n\
             Mcp-Name: {name}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        let mut reply = Vec::new();
        s.read_to_end(&mut reply).unwrap();
        let text = String::from_utf8_lossy(&reply);
        let (_, body) = text.split_once("\r\n\r\n").expect("a reply");
        let v: Value = serde_json::from_str(&body[body.find('{').unwrap()..]).unwrap_or_else(|e| panic!("{e}: {text}"));
        v["result"].clone()
    }

    /// (is error, text)
    fn text(&self, name: &str, args: Value) -> (bool, String) {
        let r = self.call(name, args);
        (r["isError"].as_bool().unwrap_or(false), r["content"][0]["text"].as_str().unwrap_or_default().to_string())
    }

    fn stop(mut self) -> (i32, String) {
        drop(self.child.stdin.take());
        let mut rest = String::new();
        self.out.read_to_string(&mut rest).unwrap();
        (self.child.wait().unwrap().code().unwrap_or(-1), rest)
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc_serve_gaps_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn an_agent_sees_exports_and_saves_without_a_shell() {
    let d = tmp("all");
    let (base, out) = (d.join("base.ddc"), d.join("house.ddc"));
    let ok = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(["new"]).arg(&base).args(["--levels", "2"]).output().unwrap();
    assert!(ok.status.success());
    let before = std::fs::read(&base).unwrap();
    let s = Server::start(&["--project", &base.to_string_lossy(), "--out", &out.to_string_lossy()]);
    let walls: Vec<Value> = [([0, 0], [8, 0]), ([8, 0], [8, 6]), ([8, 6], [0, 6]), ([0, 6], [0, 0])].iter().map(|(a, b)| json!({"a": a, "b": b})).collect();
    let (err, text) = s.text("create_elements", json!({"title": "Walls", "cat": "wall", "items": walls}));
    assert!(!err, "{text}");
    // pictures: 3D, a plan by pose and by render_plan
    for (name, args) in [("view_snapshot", json!({})), ("view_snapshot", json!({"pose": {"plan": "Level 1"}})), ("render_3d", json!({"camera": {"preset": "top"}})), ("render_plan", json!({}))] {
        let r = s.call(name, args);
        let content = r["content"].as_array().unwrap();
        assert!(content.iter().any(|c| c["type"] == "image" && c["data"].as_str().is_some_and(|d| d.len() > 1000)), "{name}: {r}");
    }
    let r = s.call("render_3d", json!({"picture": "640x300 transparent"}));
    let said = |w: &str| r["content"].as_array().unwrap().iter().any(|c| c["text"].as_str().is_some_and(|t| t.contains(w)));
    assert!(said("\"width\":640") && said("\"height\":300"), "{r}");
    let (err, text) = s.text("render_3d", json!({"picture": "blue"}));
    assert!(err && text.contains("WIDTHxHEIGHT"), "{text}");
    // saved while serving; the input is not touched
    let (err, text) = s.text("save_project", json!({}));
    assert!(!err && out.is_file(), "{text}");
    for (name, file) in [("export_ifc", "house.ifc"), ("export_ifc", "house.ifc"), ("export_pdf", "house.pdf")] {
        let (err, text) = s.text(name, json!({"file": file}));
        assert!(!err, "{name}: {text}");
    }
    for f in ["house.ifc", "house-2.ifc", "house.pdf"] {
        assert!(d.join("exports").join(f).is_file(), "{f}");
    }
    // a page per level, also after a plan picture was made
    let pdf = std::fs::read(d.join("exports").join("house.pdf")).unwrap();
    let pages = pdf.windows(12).filter(|w| w.starts_with(b"/Type /Page") && w[11] != b's').count();
    assert_eq!(pages, 2);
    let (err, text) = s.text("export_dwg", json!({"path": "house.dwg"}));
    assert!(!err, "{text}");
    assert!(std::fs::read(d.join("exports").join("house.dwg")).unwrap().starts_with(b"AC1015"));
    let (err, text) = s.text("export_dwg", json!({"sheets": ["Z-9"], "path": "none.dwg"}));
    assert!(err && text.contains("no sheet has the number Z-9") && !d.join("exports").join("none.dwg").exists(), "{text}");
    let (err, text) = s.text("export_pdf", json!({"sheets": ["Z-9"], "file": "none.pdf"}));
    assert!(err && !text.contains("editor window") && !d.join("exports").join("none.pdf").exists(), "{text}");
    // the kinds as the tool text names them
    for kind in ["workbook", "estimate"] {
        let (err, text) = s.text("export_xlsx", json!({"file": format!("{kind}.xlsx"), "kind": kind}));
        assert!(!err && d.join("exports").join(format!("{kind}.xlsx")).is_file(), "{kind}: {text}");
    }
    for (kind, next) in [("schedule:wall", "workbook"), ("nonsense", "use workbook or estimate")] {
        let (err, text) = s.text("export_xlsx", json!({"file": "x.xlsx", "kind": kind}));
        assert!(err && text.contains(next), "{kind}: {text}");
    }
    let (err, text) = s.text("export_ifc", json!({"file": "../out.ifc"}));
    assert!(err && text.contains("plain file name") && !d.join("out.ifc").exists(), "{text}");
    // nothing sends a client to a command line
    for (name, args) in [("create_elements", json!({"nonsense": 1})), ("render_sheet", json!({})), ("export_schedule", json!({})), ("family_export", json!({}))] {
        let (err, text) = s.text(name, args);
        assert!(err && !text.contains("ddc "), "{name}: {text}");
    }
    let (err, text) = s.text("create_elements", json!({"title": "More", "cat": "wall", "items": [{"a": [4, 0], "b": [4, 6]}]}));
    assert!(!err, "{text}");
    let (code, last) = s.stop();
    assert_eq!(code, 0, "the file this run saved is written again at the end: {last}");
    assert_eq!(std::fs::read(&base).unwrap(), before);
    let _ = std::fs::remove_dir_all(&d);
}

/// A change made in the editor: the elements in the file are a person's from here on.
fn by_hand(p: &std::path::Path) {
    let mut m = ddc_model::Model::open(p.to_str().unwrap()).unwrap();
    let n = m.level_list().unwrap().len();
    m.add_level(&format!("By hand {n}"), 40.0 + n as f64).unwrap();
}

#[test]
fn a_mass_deletion_waits_for_a_person() {
    let d = tmp("mass");
    let ddc = |args: &[&std::ffi::OsStr]| {
        let r = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(args).output().unwrap();
        assert!(r.status.success(), "{r:?}");
    };
    let (base, full, out) = (d.join("base.ddc"), d.join("full.ddc"), d.join("emptied.ddc"));
    ddc(&["new".as_ref(), base.as_ref()]);
    // more walls than any mass-deletion floor
    let items: Vec<Value> = (0..60).map(|i| json!({"a": [0, i], "b": [4, i]})).collect();
    let walls = json!({"title": "Walls", "cat": "wall", "items": items}).to_string();
    ddc(&["tool".as_ref(), "create_elements".as_ref(), walls.as_ref(), "--project".as_ref(), base.as_ref(), "--out".as_ref(), full.as_ref()]);
    by_hand(&full);
    let s = Server::start(&["--project", &full.to_string_lossy(), "--out", &out.to_string_lossy()]);
    let (err, text) = s.text("delete_elements", json!({"title": "Delete walls", "target": {"filter": "category=wall"}}));
    assert!(!err, "{text}");
    for name in ["request_apply", "save_project"] {
        let (err, text) = s.text(name, json!({}));
        assert!(err && text.contains("confirm") && !out.exists(), "{name}: {text}");
    }
    // the end of the run asks the same question, and the work is kept
    let (code, last) = s.stop();
    let done: Value = serde_json::from_str(last.trim().lines().last().unwrap()).unwrap();
    assert!(code != 0 && !out.exists() && done["saved"] == false, "{last}");
    let kept = PathBuf::from(done["recovery"].as_str().expect("the work is kept"));
    assert!(kept.is_file() && done["error"].as_str().unwrap().contains("confirm"), "{last}");
    let _ = std::fs::remove_dir_all(&d);
}

/// The results of `calls` over `ddc mcp stdio`.
fn over_stdio(args: &[&str], calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
        .args(["mcp", "stdio"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut stdin = child.stdin.take().unwrap();
    let mut ask = |id: usize, method: &str, params: Value| {
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        v["result"].clone()
    };
    ask(0, "initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
    let results = calls.iter().enumerate().map(|(i, (name, args))| ask(i + 1, "tools/call", json!({"name": name, "arguments": args}))).collect();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    results
}

#[test]
fn both_servers_give_the_same_picture_and_export() {
    let d = tmp("same");
    let base = d.join("base.ddc");
    let script = d.join("walls.lua");
    // a picture needs something to draw
    std::fs::write(&script, "wall{a = vec3(0, 0, 0), b = vec3(5, 0, 0), height = 3}\n").unwrap();
    let ok = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(["run", "--new"]).arg(&script).arg("--out").arg(&base).output().unwrap();
    assert!(ok.status.success(), "{ok:?}");
    let base = base.to_string_lossy().into_owned();
    let out = |way: &str| {
        std::fs::create_dir_all(d.join(way)).unwrap();
        d.join(way).join("house.ddc").to_string_lossy().into_owned()
    };
    let calls = [("view_snapshot", json!({})), ("export_ifc", json!({"file": "house.ifc"}))];
    let s = Server::start(&["--project", &base, "--out", &out("serve")]);
    let served: Vec<Value> = calls.iter().map(|(n, a)| s.call(n, a.clone())).collect();
    s.stop();
    let local = over_stdio(&["--project", &base, "--out", &out("stdio")], &calls);
    let picture = |r: &Value| {
        let c = r["content"].as_array().and_then(|c| c.iter().find(|c| c["type"] == "image"));
        c.and_then(|c| c["data"].as_str()).unwrap_or_else(|| panic!("no picture: {r}")).to_string()
    };
    assert_eq!(picture(&served[0]), picture(&local[0]));
    // the header names the file and the second it was written
    let ifc = |way: &str| {
        let text = std::fs::read_to_string(d.join(way).join("exports").join("house.ifc")).unwrap_or_else(|e| panic!("{way}: {e}: {served:?} {local:?}"));
        text.lines().filter(|l| !l.starts_with("FILE_NAME")).collect::<Vec<_>>().join("\n")
    };
    assert_eq!(ifc("serve"), ifc("stdio"));
    let _ = std::fs::remove_dir_all(&d);
}
