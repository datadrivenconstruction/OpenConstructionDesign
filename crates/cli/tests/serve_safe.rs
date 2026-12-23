// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool serve` never replaces a file unasked and never loses queued work: a bad `--out` is
//! refused at the start, a failed save and a killed process leave the work in a second file.

#![cfg(feature = "ai")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use ddc_model::Model;
use serde_json::{json, Value as J};

const TOKEN: &str = "serve-safe-test-token-0123456789";

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-serve-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn command(out: &Path, more: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ddc"));
    c.args(["tool", "serve", "--out"])
        .arg(out)
        .args(more)
        .env("DDC_MCP_TOKEN", TOKEN);
    c
}

/// A run that gets no call: its exit code and everything it printed.
fn idle(out: &Path, more: &[&str]) -> (Option<i32>, String) {
    let o = command(out, more).stdin(Stdio::null()).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.code(), text)
}

struct Server {
    child: Child,
    out: BufReader<ChildStdout>,
    port: u16,
    ready: J,
}

impl Server {
    fn start(out: &Path) -> Server {
        let mut child = command(out, &[])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let ready: J = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        let port = ready["port"].as_u64().unwrap() as u16;
        Server {
            child,
            out: reader,
            port,
            ready,
        }
    }

    fn wall(&self, y: u32) {
        let version = "2026-07-28";
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "create_elements",
            "arguments": {"title": "Wall", "cat": "wall", "items": [{"a": [0, y * 4], "b": [5, y * 4]}]},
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
             Mcp-Name: create_elements\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        let mut reply = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = s.read(&mut buf).unwrap();
            reply.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&reply);
            let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                let len = head.lines().find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")?
                        .trim()
                        .parse::<usize>()
                        .ok()
                });
                len.is_some_and(|l| body.len() >= l)
            });
            if n == 0 || whole {
                assert!(
                    text.starts_with("HTTP/1.1 200") && !text.contains("\"isError\":true"),
                    "{text}"
                );
                return;
            }
        }
    }

    /// Closes stdin: the exit code and the last line.
    fn stop(mut self) -> (Option<i32>, J) {
        drop(self.child.stdin.take());
        let mut rest = String::new();
        self.out.read_to_string(&mut rest).unwrap();
        let code = self.child.wait().unwrap().code();
        (
            code,
            serde_json::from_str(rest.trim().lines().last().unwrap_or("null")).unwrap(),
        )
    }
}

fn walls(p: &Path) -> i64 {
    let m = Model::open(p.to_str().unwrap()).unwrap();
    m.sql()
        .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn serve_keeps_an_existing_out_unless_forced() {
    let d = tmp("exists");
    let out = d.join("report.docx");
    std::fs::write(&out, "precious").unwrap();
    let (code, text) = idle(&out, &[]);
    assert_ne!(code, Some(0), "{text}");
    assert!(text.contains("--force"), "{text}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "precious");
    let (code, text) = idle(&out, &["--force"]);
    assert_eq!(code, Some(0), "{text}");
}

#[test]
fn serve_refuses_at_the_start_an_out_it_could_not_write() {
    let d = tmp("unwritable");
    let locked = d.join("locked.ddc");
    std::fs::write(&locked, "precious").unwrap();
    let mut p = std::fs::metadata(&locked).unwrap().permissions();
    p.set_readonly(true);
    std::fs::set_permissions(&locked, p).unwrap();
    for out in [locked, d.join("no-such-folder").join("out.ddc"), d.clone()] {
        let (code, text) = idle(&out, &["--force"]);
        assert_ne!(code, Some(0), "{}: {text}", out.display());
        assert!(text.contains("cannot write"), "{text}");
        assert!(!text.contains("\"ready\":true"), "{text}");
    }
}

#[test]
fn serve_keeps_the_work_when_the_folder_of_out_is_gone() {
    let d = tmp("gone");
    let sub = d.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let s = Server::start(&sub.join("serve-safe-gone.ddc"));
    s.wall(0);
    std::fs::remove_dir_all(&sub).unwrap();
    let (code, done) = s.stop();
    assert_ne!(code, Some(0), "{done}");
    assert_eq!(done["saved"], json!(false), "{done}");
    let kept = PathBuf::from(
        done["recovery"]
            .as_str()
            .unwrap_or_else(|| panic!("no recovery file: {done}")),
    );
    assert!(
        done["error"]
            .as_str()
            .unwrap()
            .contains(&*kept.to_string_lossy()),
        "{done}"
    );
    assert_eq!(walls(&kept), 1, "{done}");
    let _ = std::fs::remove_file(&kept);
}

#[test]
fn a_killed_serve_leaves_the_work_in_the_second_file() {
    let d = tmp("killed");
    let out = d.join("out.ddc");
    let mut s = Server::start(&out);
    let kept = PathBuf::from(
        s.ready["autosave"]
            .as_str()
            .unwrap_or_else(|| panic!("no autosave: {}", s.ready)),
    );
    for y in 0..6 {
        s.wall(y);
    }
    let until = Instant::now() + Duration::from_secs(60);
    while !kept.is_file() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    // the copy after the fifth write is made before the sixth call is taken
    s.child.kill().unwrap();
    s.child.wait().unwrap();
    assert!(!out.exists(), "a killed run never writes --out");
    assert!(walls(&kept) >= 5, "{}", kept.display());
}

#[test]
fn a_token_file_is_replaced_only_when_it_holds_a_token() {
    let d = tmp("token");
    let out = d.join("out.ddc");
    let f = d.join("token.txt");
    let start = || {
        let o = command(&out, &["--token-file", f.to_str().unwrap()])
            .env_remove("DDC_MCP_TOKEN")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        o.status.code()
    };
    for theirs in ["", "hunter2", "one-long-word-that-is-not-a-token"] {
        std::fs::write(&f, theirs).unwrap();
        assert_ne!(start(), Some(0), "{theirs:?}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), theirs);
    }
    std::fs::remove_file(&f).unwrap();
    assert_eq!(start(), Some(0));
    let first = std::fs::read_to_string(&f).unwrap();
    assert_eq!(start(), Some(0), "an earlier token is replaced");
    assert_ne!(std::fs::read_to_string(&f).unwrap(), first);
}
