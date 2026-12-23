// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! kernel-trial FIRST END [drop|shift]: a line "> i" before each case and its JSON line after it.
//! tools/kernel_trial/run.py starts it again behind a case that ends or stops the process.

use kernel_trial::{cases, judge};
use std::io::Write;
use std::sync::Mutex;

static SAID: Mutex<String> = Mutex::new(String::new());

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n = cases::all().len();
    if a.is_empty() {
        println!("{n}");
        return;
    }
    let first: usize = a[0].parse().expect("first case");
    let end = a.get(1).map_or(n, |e| e.parse().expect("end")).min(n);
    let spoil = match a.get(2).map(String::as_str) {
        None => judge::Spoil::No,
        Some("drop") => judge::Spoil::Drop,
        Some("shift") => judge::Spoil::Shift,
        Some(o) => panic!("unknown fault {o}"),
    };
    std::panic::set_hook(Box::new(|p| *SAID.lock().unwrap() = p.to_string()));
    let say = |s: &str| {
        let mut o = std::io::stdout().lock();
        writeln!(o, "{s}").and_then(|()| o.flush()).expect("stdout");
    };
    // the stack the program gives its workers
    let work = move || {
        for i in first..end {
            say(&format!("> {i}"));
            match std::panic::catch_unwind(|| judge::run(i, spoil)) {
                Ok(line) => say(&line),
                Err(_) => {
                    let why: String =
                        SAID.lock().unwrap().chars().map(|c| if c == '"' || c == '\\' || c.is_control() { ' ' } else { c }).take(300).collect();
                    let c = cases::all().swap_remove(i);
                    say(&format!("{{\"i\":{i},\"group\":\"{}\",\"name\":\"{}\",\"out\":\"PANIC\",\"why\":\"{why}\"}}", c.group, c.name));
                }
            }
        }
    };
    std::thread::Builder::new().stack_size(8 << 20).spawn(work).expect("thread").join().expect("worker");
}
