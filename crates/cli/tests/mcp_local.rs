// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc mcp stdio --project/--out`: an AI client that starts the program gets the whole catalog
//! with no editor window, and what it did is in a file.
#![cfg(feature = "ai")]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const WALLS: &str = r#"{"title":"Walls","cat":"wall","items":[{"a":[0,0],"b":[8,0]},{"a":[8,0],"b":[8,6]},{"a":[8,6],"b":[0,6]},{"a":[0,6],"b":[0,0]}]}"#;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc_mcp_local_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(args).output().unwrap();
    (format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), o.status.code().unwrap_or(-1))
}

/// A change made in the editor: the elements in the file are a person's from here on.
fn by_hand(p: &Path) {
    let mut m = ddc_model::Model::open(p.to_str().unwrap()).unwrap();
    let n = m.level_list().unwrap().len();
    m.add_level(&format!("By hand {n}"), 40.0 + n as f64).unwrap();
}

struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    id: u64,
}

impl Client {
    fn start(args: &[&str], dir: &Path) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
            .args(["mcp", "stdio"])
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let (tx, lines) = mpsc::channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(l);
            }
        });
        let stdin = child.stdin.take().unwrap();
        Client { child, stdin, lines, id: 0 }
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params})).unwrap();
        self.stdin.flush().unwrap();
        let line = self.lines.recv_timeout(Duration::from_secs(120)).expect("the server answers");
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], self.id, "{v}");
        v["result"].clone()
    }

    fn open(&mut self) -> Value {
        self.ask("initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "outside agent", "version": "1"}}))
    }

    /// (is error, text)
    fn call(&mut self, name: &str, args: Value) -> (bool, String) {
        let r = self.ask("tools/call", json!({"name": name, "arguments": args}));
        (r["isError"].as_bool().unwrap_or(false), r["content"][0]["text"].as_str().unwrap_or_default().to_string())
    }

    fn close(mut self) {
        drop(self.stdin);
        assert!(self.child.wait().unwrap().success(), "the server ends well when its input ends");
        assert_eq!(self.lines.try_iter().count(), 0, "only answers on stdout");
    }
}

#[test]
fn an_agent_builds_with_no_window_and_the_input_is_kept() {
    let d = tmp("build");
    let base = d.join("house.ddc");
    let (o, c) = ddc(&["new", &base.to_string_lossy(), "--levels", "2", "--quiet"]);
    assert_eq!(c, 0, "{o}");
    let before = std::fs::read(&base).unwrap();
    for start in ["cold", "warm"] {
        let out = d.join(format!("{start}.ddc"));
        let t = Instant::now();
        let mut a = Client::start(&["--project", &base.to_string_lossy(), "--out", &out.to_string_lossy()], &d);
        let init = a.open();
        let answered = t.elapsed();
        assert!(init["instructions"].as_str().unwrap().contains("No editor window"), "{init}");
        let tools = a.ask("tools/list", json!({}));
        let names: Vec<&str> = tools["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        for want in ["create_elements", "get_context", "request_apply", "draft_status"] {
            assert!(names.contains(&want), "{want} of {}", names.len());
        }
        let (err, text) = a.call("project_info", json!({}));
        assert!(!err, "{text}");
        // not println: the times are wanted in the log of a passing run too
        writeln!(std::io::stderr(), "mcp_local {start} start: initialize {answered:?}, first project call {:?}, {} tools", t.elapsed(), names.len()).unwrap();
        let (err, text) = a.call("create_elements", serde_json::from_str(WALLS).unwrap());
        assert!(!err, "{text}");
        let (err, text) = a.call("request_apply", json!({}));
        assert!(!err && text.contains("applied"), "{text}");
        // written by the server itself, beside the saved file, with no command to run
        let (err, text) = a.call("export_ifc", json!({"file": format!("{start}.ifc")}));
        assert!(!err && d.join("exports").join(format!("{start}.ifc")).is_file(), "{text}");
        let (err, text) = a.call("draft_status", json!({}));
        assert!(!err && text.contains("\"state\":\"applied\""), "{text}");
        a.close();
        let (info, c) = ddc(&["info", &out.to_string_lossy(), "--json"]);
        assert_eq!(c, 0, "{info}");
        assert!(info.to_lowercase().contains("wall"), "{info}");
    }
    assert_eq!(std::fs::read(&base).unwrap(), before, "the input is never written");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_stopped_server_leaves_the_file_and_an_existing_one_is_kept() {
    let d = tmp("stop");
    let out = d.join("new.ddc");
    std::fs::write(&out, b"somebody's file").unwrap();
    let mut a = Client::start(&["--out", &out.to_string_lossy()], &d);
    a.open();
    let (err, text) = a.call("create_elements", serde_json::from_str(WALLS).unwrap());
    assert!(!err, "{text}");
    let beside = d.join("new-2.ddc");
    let t = Instant::now();
    // the name is taken by an empty file before the project is written into it
    while std::fs::metadata(&beside).map_or(true, |m| m.len() == 0) && t.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(1));
    // no goodbye: many clients just end the process
    a.child.kill().unwrap();
    let _ = a.child.wait();
    let (info, c) = ddc(&["info", &beside.to_string_lossy(), "--verify"]);
    assert_eq!(c, 0, "{info}");
    assert_eq!(std::fs::read(&out).unwrap(), b"somebody's file");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_mass_deletion_is_not_saved_without_a_person() {
    let d = tmp("mass");
    let base = d.join("base.ddc").to_string_lossy().into_owned();
    ddc(&["new", &base, "--quiet"]);
    let full = d.join("full.ddc").to_string_lossy().into_owned();
    // more walls than any mass-deletion floor
    let items: Vec<Value> = (0..60).map(|i| json!({"a": [0, i], "b": [4, i]})).collect();
    let args = json!({"title": "Walls", "cat": "wall", "items": items}).to_string();
    let (o, c) = ddc(&["tool", "create_elements", &args, "--project", &base, "--out", &full]);
    assert_eq!(c, 0, "{o}");
    by_hand(Path::new(&full));
    let out = d.join("emptied.ddc");
    let mut a = Client::start(&["--project", &full, "--out", &out.to_string_lossy()], &d);
    a.open();
    let (err, text) = a.call("delete_elements", json!({"title": "Delete walls", "target": {"filter": "category=wall"}}));
    assert!(!err, "{text}");
    let (err, text) = a.call("request_apply", json!({}));
    assert!(err && text.contains("confirm"), "{text}");
    assert!(!out.exists());
    // new walls take the freed row ids: the deletion is still counted
    let (err, text) = a.call("create_elements", serde_json::from_str(WALLS).unwrap());
    assert!(!err, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
    assert!(v["not_saved"].as_str().is_some_and(|w| w.contains("confirm")), "{text}");
    let (err, text) = a.call("request_apply", json!({}));
    assert!(err && text.contains("confirm"), "{text}");
    assert!(!out.exists());
    drop(a.stdin);
    let _ = a.child.wait();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn no_listed_tool_is_unknown() {
    let d = tmp("all");
    let mut a = Client::start(&["--out", &d.join("all.ddc").to_string_lossy()], &d);
    a.open();
    let tools = a.ask("tools/list", json!({}));
    let names: Vec<String> = tools["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str().map(String::from)).collect();
    assert!(names.len() > 100, "{}", names.len());
    let mut unknown = vec![];
    for name in &names {
        // under the server's rate limit
        std::thread::sleep(Duration::from_millis(30));
        a.id += 1;
        writeln!(a.stdin, "{}", json!({"jsonrpc": "2.0", "id": a.id, "method": "tools/call", "params": {"name": name, "arguments": {}}})).unwrap();
        let line = a.lines.recv_timeout(Duration::from_secs(120)).expect("every call is answered");
        if line.to_lowercase().contains("unknown tool") {
            unknown.push(name.clone());
        }
    }
    assert!(unknown.is_empty(), "listed but unknown: {unknown:?}");
    drop(a.stdin);
    let _ = a.child.wait();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn every_tool_listed_with_no_window_runs_there() {
    let d = tmp("headless");
    let mut a = Client::start(&["--core", "--out", &d.join("core.ddc").to_string_lossy()], &d);
    a.open();
    let core = a.ask("tools/list", json!({}));
    let core: Vec<&str> = core["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(core.len(), 10, "{core:?}");
    assert!(core.contains(&"request_apply") && !core.contains(&"ops_propose"), "{core:?}");
    let (_, found) = a.call("find_tools", json!({"query": "issue clash changeset envelope"}));
    for gone in ["create_issue", "review_clashes", "changeset_begin", "ops_propose"] {
        assert!(!found.contains(&format!("\"{gone}\"")), "{gone}: {found}");
    }
    a.close();

    let mut a = Client::start(&["--out", &d.join("all.ddc").to_string_lossy()], &d);
    let init = a.open();
    assert!(!init["instructions"].as_str().unwrap().contains("changeset_begin"), "{init}");
    let tools = a.ask("tools/list", json!({}));
    let names: Vec<String> = tools["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str().map(String::from)).collect();
    let mut refused = vec![];
    for name in &names {
        std::thread::sleep(Duration::from_millis(30));
        let (_, text) = a.call(name, json!({}));
        if ["needs the editor window", "without the editor window", "of an MCP connection only", "awaiting_confirmation"].iter().any(|w| text.contains(w)) {
            refused.push(format!("{name}: {text}"));
        }
    }
    assert!(refused.is_empty(), "listed but cannot run: {refused:#?}");
    a.close();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_bare_start_opens_a_file_the_agent_names() {
    let d = tmp("bare");
    // nothing listens here: the editor is closed
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let file = d.join("house.ddc");
    let mut a = Client::start(&["--port", &port], &d);
    a.open();
    let tools = a.ask("tools/list", json!({}));
    let names: Vec<&str> = tools["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["connection_status", "open_project_file"]);
    a.id += 1;
    let open = json!({"jsonrpc": "2.0", "id": a.id, "method": "tools/call", "params": {"name": "open_project_file", "arguments": {"path": file.to_string_lossy()}}});
    writeln!(a.stdin, "{open}").unwrap();
    let mut got = vec![];
    for _ in 0..2 {
        got.push(a.lines.recv_timeout(Duration::from_secs(120)).unwrap());
    }
    assert!(got[0].contains("No editor window") && got[1].contains("notifications/tools/list_changed"), "{got:?}");
    let list = a.ask("tools/list", json!({}));
    assert!(list["tools"].as_array().unwrap().len() > 100);
    let (err, text) = a.call("create_elements", serde_json::from_str(WALLS).unwrap());
    assert!(!err, "{text}");
    a.close();
    let (info, c) = ddc(&["info", &file.to_string_lossy(), "--verify"]);
    assert_eq!(c, 0, "{info}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_http_server_tells_a_stdio_client_the_right_command() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
        .args(["tool", "serve"])
        .env("DDC_MCP_TOKEN", "t".repeat(32))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})).unwrap();
    let ready = out.next().unwrap().unwrap();
    let answer = out.next().unwrap().unwrap();
    let (a, b) = if answer.contains("jsonrpc") { (answer, ready) } else { (ready, answer) };
    assert!(a.contains("ddc mcp stdio") && a.contains("\"id\":1") && b.contains("ready"), "{a} {b}");
    drop(stdin);
    let _ = child.wait();
}

#[test]
fn two_servers_and_a_person_never_overwrite_each_other() {
    let d = tmp("two");
    let out = d.join("house.ddc");
    let start = || {
        let mut a = Client::start(&["--out", &out.to_string_lossy()], &d);
        a.open();
        a
    };
    let (mut a, mut b) = (start(), start());
    for c in [&mut a, &mut b] {
        let (err, text) = c.call("create_elements", serde_json::from_str(WALLS).unwrap());
        assert!(!err, "{text}");
    }
    let saved_to = |c: &mut Client| {
        let (err, text) = c.call("request_apply", json!({}));
        assert!(!err, "{text}");
        PathBuf::from(serde_json::from_str::<Value>(&text).unwrap()["saved_to"].as_str().unwrap())
    };
    let (first, second) = (saved_to(&mut a), saved_to(&mut b));
    assert_ne!(first, second);
    assert!(first.is_file() && second.is_file());
    std::fs::write(&first, b"the person's own").unwrap();
    let (err, text) = a.call("create_elements", serde_json::from_str(WALLS).unwrap());
    assert!(!err, "{text}");
    let third = saved_to(&mut a);
    assert!(third != first && third != second, "{third:?}");
    a.close();
    b.close();
    assert_eq!(std::fs::read(&first).unwrap(), b"the person's own");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_project_open_in_the_editor_is_not_overwritten() {
    // spaces and letters outside ASCII in every path
    let d = tmp("open in editor \u{dc}n\u{ef} \u{5bb6}");
    let house = d.join("my house \u{5bb6}.ddc");
    let (o, c) = ddc(&["new", &house.to_string_lossy(), "--quiet"]);
    assert_eq!(c, 0, "{o}");
    let before = std::fs::read(&house).unwrap();
    let claim = ddc_model::ProjectLock::acquire(&house).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let mut a = Client::start(&["--port", &port], &d);
    a.open();
    a.id += 1;
    let open = json!({"jsonrpc": "2.0", "id": a.id, "method": "tools/call", "params": {"name": "open_project_file", "arguments": {"path": house.to_string_lossy(), "overwrite": true}}});
    writeln!(a.stdin, "{open}").unwrap();
    for _ in 0..2 {
        a.lines.recv_timeout(Duration::from_secs(120)).unwrap();
    }
    let (err, text) = a.call("create_elements", serde_json::from_str(WALLS).unwrap());
    assert!(!err, "{text}");
    let (err, text) = a.call("request_apply", json!({}));
    assert!(!err && text.contains("is left as it is") && text.contains("-agent.ddc"), "{text}");
    a.close();
    drop(claim);
    assert_eq!(std::fs::read(&house).unwrap(), before);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_folder_that_cannot_be_written_is_said() {
    let d = tmp("no folder");
    let file = d.join("a file");
    std::fs::write(&file, b"x").unwrap();
    let out = file.join("house.ddc");
    let mut a = Client::start(&["--out", &out.to_string_lossy()], &d);
    a.open();
    let (err, text) = a.call("create_elements", serde_json::from_str(WALLS).unwrap());
    assert!(err && text.contains("cannot write"), "{text}");
    drop(a.stdin);
    let _ = a.child.wait();
    let _ = std::fs::remove_dir_all(&d);
}
