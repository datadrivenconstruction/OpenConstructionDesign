// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A fresh outside agent that knows only what `ddc guide` prints goes the whole way: connect,
//! build a small two-storey house, look, check, hand over, reopen. Every command of the guide is
//! run as written, with its placeholders filled.
#![cfg(feature = "ai")]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// What the agent was sent and how often it asked.
#[derive(Default)]
struct Cost {
    calls: usize,
    bytes: usize,
}

/// The indented command lines of the guide, words split, quotes gone.
fn commands(guide: &str) -> Vec<Vec<String>> {
    guide
        .lines()
        .filter_map(|l| l.strip_prefix("    ddc "))
        .map(|l| {
            let (mut words, mut word, mut quote) = (vec![], String::new(), None);
            for c in l.chars() {
                match quote {
                    Some(q) if c == q => quote = None,
                    None if c == '"' || c == '\'' => quote = Some(c),
                    None if c == ' ' => words.push(std::mem::take(&mut word)),
                    _ => word.push(c),
                }
            }
            words.push(word);
            words.retain(|w| !w.is_empty());
            words
        })
        .collect()
}

struct Agent {
    cost: Cost,
    folder: String,
    result: String,
}

impl Agent {
    fn fill(&self, words: &[String]) -> Vec<String> {
        let walls = r#"{"title":"Walls","cat":"wall","items":[{"a":[0,0],"b":[4,0]}]}"#;
        words
            .iter()
            .map(|w| w.replace("<folder>", &self.folder).replace("<result>", &self.result).replace("<level>", "Level 1").replace("<json>", walls))
            .collect()
    }

    /// Runs the guide's line that begins with `start`; (stdout and stderr, exit code).
    fn run(&mut self, guide: &[Vec<String>], start: &str, has: &str) -> (String, i32) {
        let line = guide
            .iter()
            .find(|c| c.join(" ").starts_with(start) && c.join(" ").contains(has))
            .unwrap_or_else(|| panic!("the guide has no `ddc {start} … {has}`"));
        let o = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
            .args(self.fill(line))
            // no editor is opened on the machine that runs the test
            .env("DDC_APP", "no-such-editor")
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        self.cost.calls += 1;
        self.cost.bytes += text.len();
        (text, o.status.code().unwrap_or(-1))
    }
}

struct Server {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    id: u64,
}

impl Server {
    fn start(args: &[String]) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
        let (tx, lines) = mpsc::channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(l);
            }
        });
        let stdin = child.stdin.take().unwrap();
        Server { child, stdin, lines, id: 0 }
    }

    fn ask(&mut self, cost: &mut Cost, method: &str, params: Value) -> Value {
        self.id += 1;
        writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params})).unwrap();
        self.stdin.flush().unwrap();
        let line = self.lines.recv_timeout(Duration::from_secs(120)).expect("the server answers");
        cost.calls += 1;
        cost.bytes += line.len();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], self.id, "{v}");
        v["result"].clone()
    }

    /// A tool the way the guide says: through `read_tool` or `use_tool`.
    fn tool(&mut self, cost: &mut Cost, name: &str, args: Value) -> String {
        let r = self.ask(cost, "tools/call", json!({"name": if ddc_ai::mcp::tools::reads(name) { "read_tool" } else { "use_tool" }, "arguments": {"name": name, "arguments": args}}));
        let text = r["content"][0]["text"].as_str().unwrap_or_default().to_string();
        assert!(!r["isError"].as_bool().unwrap_or(false), "{name}: {text}");
        text
    }
}

fn png(p: &str) {
    let b = std::fs::read(p).unwrap_or_else(|e| panic!("{p}: {e}"));
    assert!(b.starts_with(&[0x89, b'P', b'N', b'G']) && b.len() > 2000, "{p}: {} bytes", b.len());
}

#[test]
fn a_fresh_agent_goes_the_whole_way_by_the_guide() {
    let started = Instant::now();
    // spaces and letters outside ASCII: nobody promises plain paths
    let root = std::env::temp_dir().join(format!("ddc agent route \u{dc}n\u{ef} \u{5bb6} {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (work, result) = (root.join("work"), root.join("result"));
    std::fs::create_dir_all(&work).unwrap();
    let mut a = Agent { cost: Cost::default(), folder: work.to_string_lossy().into_owned(), result: result.to_string_lossy().into_owned() };

    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").arg("guide").output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    a.cost.calls += 1;
    a.cost.bytes += text.len();
    let guide = commands(&text);

    let (o, c) = a.run(&guide, "new", "base.ddc");
    assert_eq!(c, 0, "{o}");

    let line = guide.iter().find(|c| c.starts_with(&["mcp".into(), "stdio".into()])).expect("the connect line");
    let mut s = Server::start(&a.fill(line));
    s.ask(&mut a.cost, "initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "fresh agent", "version": "1"}}));
    let list = s.ask(&mut a.cost, "tools/list", json!({}));
    let names: Vec<&str> = list["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for want in ["find_tools", "describe_tool", "read_tool", "use_tool"] {
        assert!(names.contains(&want), "{want}: {names:?}");
    }
    for (name, args) in [("find_tools", json!({"query": "room walls doors windows"})), ("describe_tool", json!({"name": "create_room"}))] {
        let r = s.ask(&mut a.cost, "tools/call", json!({"name": name, "arguments": args}));
        assert!(!r["isError"].as_bool().unwrap_or(false), "{r}");
    }
    s.tool(&mut a.cost, "get_context", json!({}));
    for level in ["Level 1", "Level 2"] {
        s.tool(&mut a.cost, "create_room", json!({"title": "Living", "level": level, "name": "Living", "rect": [0, 0, 5, 6],
            "doors": [{"wall_side": "south", "preset": "entry"}], "windows": [{"wall_side": "west"}]}));
        s.tool(&mut a.cost, "create_room", json!({"title": "Bedroom", "level": level, "name": "Bedroom", "rect": [5, 0, 9, 6],
            "doors": [{"wall_side": "west"}], "windows": [{"wall_side": "east"}]}));
    }
    s.tool(&mut a.cost, "describe_category", json!({"cat": "roof"}));
    s.tool(&mut a.cost, "create_elements", json!({"title": "Roof", "cat": "roof", "level": "Level 2",
        "items": [{"ring": [[0, 0], [9, 0], [9, 6], [0, 6]], "offset": 3.0, "slope": 30, "overhang": 0.4}]}));
    let applied = s.tool(&mut a.cost, "request_apply", json!({}));
    assert!(applied.contains("applied"), "{applied}");
    drop(s.stdin);
    assert!(s.child.wait().unwrap().success());

    let (o, c) = a.run(&guide, "render", "3d.png");
    assert_eq!(c, 0, "{o}");
    png(&work.join("3d.png").to_string_lossy());
    let (o, c) = a.run(&guide, "render", "--plan");
    assert_eq!(c, 0, "{o}");
    png(&work.join("plan.png").to_string_lossy());
    let (o, c) = a.run(&guide, "check", "work.ddc");
    // findings are an answer; a file that cannot be read is not
    assert!(c == 0 || c == 1, "{o}");
    let (o, c) = a.run(&guide, "deliver", "--to");
    assert_eq!(c, 1, "delivered, the editor not opened: {o}");
    let files: std::collections::BTreeSet<String> = std::fs::read_dir(&result).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(files.into_iter().collect::<Vec<_>>(), ["house.ddc", "house.ifc", "house.pdf"]);
    let delivered = result.join("house.ddc").to_string_lossy().into_owned();
    assert!(o.trim_end().ends_with(&delivered), "{o}");
    let again = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(["info", delivered.as_str(), "--verify"]).output().unwrap();
    assert!(again.status.success(), "{}", String::from_utf8_lossy(&again.stdout));
    writeln!(std::io::stderr(), "agent_route: {} calls, {} bytes to the agent, {:.1} s", a.cost.calls, a.cost.bytes, started.elapsed().as_secs_f64()).unwrap();

    // the remaining lines of the guide, as written
    std::fs::write(Path::new(&a.folder).join("calls.json"), r#"[{"tool": "create_elements", "args": {"title": "Walls", "cat": "wall", "items": [{"a": [0, 0], "b": [3, 0]}]}}]"#).unwrap();
    for (start, has) in [("tool list", ""), ("tool show", ""), ("tool create_elements", "step1"), ("tool --batch", "step2"), ("info", "")] {
        if start == "info" && !guide.iter().any(|c| c[0] == "info") {
            continue;
        }
        let (o, c) = a.run(&guide, start, has);
        assert_eq!(c, 0, "ddc {start}: {o}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
