// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A session left in the thread-local ends with its thread, whatever its worker does. A regression
//! jams its whole process, so the thread runs in a child process that the parent can kill.

#[path = "e2e_ai_common/mod.rs"]
mod e2e_ai_common;
mod e2e_common;

use ddc_ai::fake::ScriptedProvider;
use ddc_app::ai::with_session;
use ddc_app::editor::Editor;
use e2e_ai_common::*;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CHILD: &str = "DDC_SESSION_TEARDOWN_CHILD";

#[test]
fn a_session_left_in_the_thread_local_ends_with_its_thread() {
    if std::env::var_os(CHILD).is_some() {
        return child();
    }
    let mut c = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_session_left_in_the_thread_local_ends_with_its_thread",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(st) = c.try_wait().unwrap() {
            assert!(st.success(), "the child failed: {st}");
            return;
        }
        if Instant::now() > until {
            c.kill().unwrap();
            c.wait().unwrap();
            panic!("the thread that held the session never ended");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Twice in one process: the worker the first thread let go must not be in the way of the next.
fn child() {
    for _ in 0..2 {
        std::thread::spawn(|| {
            let mut ed = Editor::new_in_memory().unwrap();
            let s = start(&mut ed, cfg(ScriptedProvider::new(vec![])));
            with_session(|x| *x = Some(s));
        })
        .join()
        .unwrap();
    }
}
