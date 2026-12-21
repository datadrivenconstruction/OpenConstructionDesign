// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc-relay --ws 127.0.0.1:8790 [--tcp 0.0.0.0:8791] --tokens tokens.txt`
//! tokens.txt: one `<token> editor|viewer` per line; `#` starts a comment.

use std::sync::{Arc, Mutex};

use ddc_relay::{serve_tcp, ws::serve_ws, Hub, Role, Tokens};

fn tokens(text: &str) -> Result<Tokens, String> {
    let mut out = Tokens::new();
    for (n, l) in text.lines().enumerate() {
        let l = l.split('#').next().unwrap_or("").trim();
        if l.is_empty() {
            continue;
        }
        let mut it = l.split_whitespace();
        let (Some(t), Some(r), None) = (it.next(), it.next(), it.next()) else {
            return Err(format!("line {}: expected `<token> editor|viewer`", n + 1));
        };
        let role = match r {
            "editor" => Role::Editor,
            "viewer" => Role::Viewer,
            _ => return Err(format!("line {}: unknown role {r}", n + 1)),
        };
        out.insert(t.to_string(), role);
    }
    Ok(out)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let Some(path) = arg("--tokens") else {
        eprintln!("usage: ddc-relay --ws <addr> [--tcp <addr>] --tokens <file>");
        std::process::exit(2);
    };
    let toks = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| tokens(&t));
    let toks = match toks {
        Ok(t) if !t.is_empty() => Arc::new(t),
        Ok(_) => {
            eprintln!("{path}: no tokens");
            std::process::exit(2)
        }
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(2)
        }
    };
    let hub = Arc::new(Mutex::new(Hub::default()));
    let ws = arg("--ws").unwrap_or_else(|| "127.0.0.1:8790".into());
    match Err::<std::net::SocketAddr, String>("WebSocket off".into()).or(serve_ws(&ws, hub.clone(), toks.clone()).map(|_| ()).map_err(|e| e.to_string()).and(Err("WebSocket off".into()))) {
        Ok(a) => println!("ws listening on {a}"),
        Err(e) => {
            eprintln!("ws {ws}: {e}");
            std::process::exit(1)
        }
    }
    if let Some(tcp) = arg("--tcp") {
        match serve_tcp(&tcp, hub, toks) {
            Ok(a) => println!("tcp listening on {a}"),
            Err(e) => {
                eprintln!("tcp {tcp}: {e}");
                std::process::exit(1)
            }
        }
    }
    loop {
        std::thread::park();
    }
}
