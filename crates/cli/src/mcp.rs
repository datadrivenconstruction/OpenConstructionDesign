// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc mcp check` and `ddc mcp stdio`: the connection of an AI client to the running editor.
//! The check is the same code as the button in the editor's AI settings.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use ddc_ai::mcp::check::{self, local_token, stored_settings};
use ddc_ai::mcp::stdio::run_following;

use crate::{EXIT_FAILED, EXIT_OK, EXIT_PARTIAL};

pub const USAGE: &str = "ddc mcp check [--port N] [--wait S] [--json]
ddc mcp stdio [--port N] [--core | --compact]
ddc mcp stdio (--project <in.ddc> | --out <new.ddc>) [--core | --compact]

check  Does what an AI client does when it connects to the editor, step by step: is something
       listening, is it the editor's server, does the stored token fit, the handshake, the tool
       list (count and size) and one read call through the editor window. It prints what is wrong
       and the next step. Exit 0 connected, 1 not connected, 2 bad arguments.
       --port N  the editor's port (default: the one stored by the editor, else 47621)
       --wait S  seconds the call through the window may take (default 15)
       DDC_MCP_TOKEN replaces the token of the key store; the token is never printed.
stdio  The editor's MCP server for an AI client that starts a program and speaks over stdin and
       stdout: give it the command `ddc mcp stdio`. It reads the current token itself (so a renewed
       token needs no change in the client), answers the handshake at once even while the editor
       is closed, and then offers one tool, connection_status, that says what is wrong. The tools
       of the editor appear when it runs. --core lists ten tools, --compact the core tools and
       find_tools, describe_tool, use_tool.
       With --project or --out no editor is needed: the same tools work on a copy of the project
       (--out alone: a new empty one). The handshake is answered at once, and changes are saved by
       themselves to --out (default <project>-agent.ddc beside the project). An existing file is
       never written: a free name is taken. request_apply saves at once; a mass deletion is not
       saved without the editor, where a person confirms it.
";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Check,
    Stdio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct McpArgs {
    pub action: Action,
    pub port: Option<u16>,
    pub wait: u64,
    pub compact: bool,
    pub core: bool,
    /// Either of these: no editor, the catalog works on the file in this process.
    pub project: Option<PathBuf>,
    pub out: Option<PathBuf>,
}

/// `rest` is what follows `mcp`; gives the arguments, `--json` and `--quiet`.
pub fn parse(rest: &[OsString]) -> Result<(McpArgs, bool, bool), String> {
    let mut words = rest.iter().map(|w| w.to_string_lossy().into_owned());
    let action = match words.next().as_deref() {
        Some("check") => Action::Check,
        Some("stdio") => Action::Stdio,
        _ => return Err("mcp: say what to do: ddc mcp check, or ddc mcp stdio (ddc mcp --help)".into()),
    };
    let mut a = McpArgs { action, port: None, wait: 15, compact: false, core: false, project: None, out: None };
    let (mut json, mut quiet) = (false, false);
    while let Some(w) = words.next() {
        match w.as_str() {
            "--json" => json = true,
            "--quiet" | "-q" => quiet = true,
            "--compact" if action == Action::Stdio => a.compact = true,
            "--core" if action == Action::Stdio => a.core = true,
            "--project" if action == Action::Stdio => a.project = Some(words.next().ok_or("mcp: --project needs a file")?.into()),
            "--out" | "-o" if action == Action::Stdio => a.out = Some(words.next().ok_or("mcp: --out needs a file")?.into()),
            "--port" => {
                let v = words.next().ok_or("mcp: --port needs a number")?;
                a.port = Some(
                    v.parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(|| format!("mcp: --port {v}: expected 1..65535"))?,
                );
            }
            "--wait" if action == Action::Check => {
                let v = words.next().ok_or("mcp: --wait needs a number of seconds")?;
                a.wait = v.parse::<u64>().ok().filter(|s| (1..=600).contains(s)).ok_or_else(|| format!("mcp: --wait {v}: expected 1..600"))?;
            }
            _ => return Err(format!("mcp: unknown argument {w} (ddc mcp --help)")),
        }
    }
    Ok((a, json, quiet))
}

/// The port: the flag, `DDC_MCP_PORT`, the editor's stored one.
fn port_of(a: &McpArgs) -> u16 {
    a.port
        .or_else(|| std::env::var("DDC_MCP_PORT").ok().and_then(|v| v.parse().ok()).filter(|p| *p != 0))
        .unwrap_or_else(|| stored_settings().1)
}

/// Returns (stdout text, exit code).
pub fn run(a: &McpArgs, json_out: bool, _quiet: bool) -> (String, i32) {
    let port = port_of(a);
    let rep = check::run(port, local_token().as_ref(), Duration::from_secs(a.wait));
    let (on, stored) = stored_settings();
    let code = if rep.ok() { EXIT_OK } else { EXIT_PARTIAL };
    if json_out {
        let mut v = rep.to_json();
        v["settings_file"] = serde_json::json!({"enabled": on, "port": stored});
        return (v.to_string(), code);
    }
    let mut text = rep.to_text();
    if !rep.ok() && !on {
        text += &format!("Note: the editor's settings file says MCP server is off (port {stored}): switch it on in the AI settings.\n");
    } else if rep.port != stored {
        text += &format!("Note: this check used port {}, the editor's settings file has {stored}.\n", rep.port);
    }
    (text, code)
}

/// Runs the bridge until stdin closes; nothing but protocol lines goes to stdout.
pub fn stdio(a: &McpArgs) -> i32 {
    if a.project.is_some() || a.out.is_some() {
        return crate::local::run(a);
    }
    let port = port_of(a);
    let (stdin, stdout) = (io::stdin(), io::stdout());
    match run_following(port, a.compact, a.core, &local_token, &mut stdin.lock(), &mut stdout.lock()) {
        Ok(()) => EXIT_OK,
        Err(e) => {
            eprintln!("mcp stdio: {e}");
            EXIT_FAILED
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<OsString> {
        s.split_whitespace().map(OsString::from).collect()
    }

    #[test]
    fn mcp_arguments_parse_and_refuse_what_they_must() {
        let (a, json, _) = parse(&words("check --port 4100 --wait 5 --json")).unwrap();
        assert_eq!((a.action, a.port, a.wait, json), (Action::Check, Some(4100), 5, true));
        let (a, _, _) = parse(&words("stdio --core")).unwrap();
        assert!(a.core && a.action == Action::Stdio);
        assert!(parse(&words("")).unwrap_err().contains("ddc mcp check"));
        assert!(parse(&words("check --port 0")).unwrap_err().contains("--port"));
        assert!(parse(&words("check --core")).unwrap_err().contains("unknown argument"));
        assert!(parse(&words("stdio --wait 3")).unwrap_err().contains("unknown argument"));
        assert!(parse(&words("check --wait 9999")).unwrap_err().contains("--wait"));
    }
}
