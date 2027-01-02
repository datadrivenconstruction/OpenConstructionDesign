// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lets an agent that speaks only stdio talk to the running editor.
//! Port: `--port N`, `DDC_MCP_PORT`, otherwise the one the editor stored. Token: `DDC_MCP_TOKEN`,
//! otherwise the OS key store, read again whenever the editor refuses it.
//! `--compact`: list only the core tools and find_tools, describe_tool, read_tool, use_tool.
//! `--core`: the core profile, ten tools; find_tools, read_tool and use_tool reach every other one.

use ddc_ai::mcp::check::{local_token, stored_settings};
use ddc_ai::mcp::stdio::run_following;
use std::io;
use std::process::ExitCode;

fn port_from(args: &[String]) -> Option<u16> {
    let at = args.iter().position(|a| a == "--port");
    let text = match at {
        Some(i) => args.get(i + 1).cloned(),
        None => std::env::var("DDC_MCP_PORT").ok(),
    };
    match text {
        Some(t) => t.parse().ok().filter(|p| *p != 0),
        None => Some(stored_settings().1),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(port) = port_from(&args) else {
        eprintln!("usage: ddc-mcp-stdio [--port N] [--core | --compact] (default: the port stored by the editor)");
        return ExitCode::from(2);
    };
    let compact = args.iter().any(|a| a == "--compact");
    let core = args.iter().any(|a| a == "--core");
    let stdin = io::stdin();
    let stdout = io::stdout();
    match run_following(port, compact, core, &local_token, std::io::BufReader::new(stdin), &mut stdout.lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
