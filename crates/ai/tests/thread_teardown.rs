// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A server left in a thread-local ends with its thread. A regression jams its whole process, so
//! the thread runs in a child process that the parent can kill.

use ddc_ai::mcp::{serve, McpConfig, McpHandle};
use ddc_ai::teardown::ThreadOwned;
use ddc_ai::Secret;
use std::net::{Ipv4Addr, TcpListener};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const CHILD: &str = "DDC_THREAD_TEARDOWN_CHILD";

thread_local! {
    static SERVER: ThreadOwned<Option<McpHandle>> = const { ThreadOwned::new(None) };
}

#[test]
fn a_server_left_in_a_thread_local_ends_with_its_thread() {
    if std::env::var_os(CHILD).is_some() {
        return child();
    }
    let mut c = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_server_left_in_a_thread_local_ends_with_its_thread", "--nocapture"])
        .env(CHILD, "1")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let mut waiter = c;
    let id = waiter.id();
    let w = std::thread::spawn(move || {
        let st = waiter.wait().unwrap();
        let _ = tx.send(st);
        waiter
    });
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(st) => {
            w.join().unwrap();
            assert!(st.success(), "the child failed: {st}");
        }
        Err(_) => {
            let _ = std::process::Command::new(if cfg!(windows) { "taskkill" } else { "kill" })
                .args(if cfg!(windows) { vec!["/F".into(), "/PID".into(), id.to_string()] } else { vec![id.to_string()] })
                .status();
            panic!("the thread that held the server never ended");
        }
    }
}

fn child() {
    let (tx, rx) = mpsc::channel();
    let token = Secret::new("thread-teardown-token");
    let t = std::thread::spawn(move || {
        let h = serve(McpConfig { port: 0, token }, tx).unwrap();
        let port = h.port();
        SERVER.with(|s| *s.borrow_mut() = Some(h));
        port
    });
    let port = t.join().unwrap();
    // the acceptor closes its listeners and drops the last sender
    assert!(
        matches!(rx.recv_timeout(Duration::from_secs(20)), Err(mpsc::RecvTimeoutError::Disconnected)),
        "the detached server kept running"
    );
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("the port is free for the next owner");
}
