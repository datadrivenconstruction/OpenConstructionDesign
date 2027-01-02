// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a person pastes into their AI client to connect it to the editor, one text per client.

use serde_json::{json, Value as J};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SERVER: &str = "ddc-editor";

/// Formats checked against each client's own documentation on 2026-12-30.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Client {
    #[default]
    ClaudeCode,
    ClaudeDesktop,
    Cursor,
    VsCode,
    Other,
}

/// The command a client starts: the `ddc` shipped with this editor and the words before `mcp`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Program {
    pub file: String,
    pub before: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Setup {
    pub text: String,
    /// The text holds the access token.
    pub secret: bool,
}

impl Client {
    /// The clients that can be set up: the desktop one reads no address, only a program.
    pub fn offered(program: bool) -> Vec<Client> {
        use Client::*;
        [ClaudeCode, ClaudeDesktop, Cursor, VsCode, Other].into_iter().filter(|c| program || *c != ClaudeDesktop).collect()
    }

    /// A product name, the same in every language; `None`: the caller says "other".
    pub fn name(self) -> Option<&'static str> {
        match self {
            Client::ClaudeCode => Some("Claude Code"),
            Client::ClaudeDesktop => Some("Claude Desktop"),
            Client::Cursor => Some("Cursor"),
            Client::VsCode => Some("VS Code"),
            Client::Other => None,
        }
    }

    /// The file the text goes into; `None`: it is a command, or the client's own place.
    pub fn file(self) -> Option<&'static str> {
        match self {
            Client::ClaudeDesktop if cfg!(windows) => Some("%APPDATA%\\Claude\\claude_desktop_config.json"),
            Client::ClaudeDesktop if cfg!(target_os = "macos") => Some("~/Library/Application Support/Claude/claude_desktop_config.json"),
            Client::ClaudeDesktop => Some("~/.config/Claude/claude_desktop_config.json"),
            Client::Cursor => Some("~/.cursor/mcp.json"),
            Client::VsCode => Some("~/.copilot/mcp-config.json"),
            Client::ClaudeCode | Client::Other => None,
        }
    }

    /// `None`: the client needs a program and none is shipped here, or needs the token and there is
    /// none. A client that starts the program never gets the token: the program reads it itself.
    pub fn setup(self, program: Option<&Program>, url: &str, token: Option<&str>) -> Option<Setup> {
        let url = format!("{url}?tools=compact");
        if let Some(p) = program.filter(|_| self != Client::Other) {
            let mut args = p.before.clone();
            args.extend(["mcp", "stdio", "--compact"].map(String::from));
            let text = match self {
                Client::ClaudeCode => {
                    format!("claude mcp add --scope user --transport stdio {SERVER} -- \"{}\" {}", p.file, args.join(" "))
                }
                Client::ClaudeDesktop => entry(json!({"command": p.file, "args": args})),
                Client::Cursor => entry(json!({"type": "stdio", "command": p.file, "args": args})),
                Client::VsCode => entry(json!({"type": "stdio", "command": p.file, "args": args, "tools": ["*"]})),
                Client::Other => return None,
            };
            return Some(Setup { text, secret: false });
        }
        let token = token?;
        let auth = format!("Bearer {token}");
        let text = match self {
            Client::ClaudeCode => {
                format!("claude mcp add --scope user --transport http {SERVER} \"{url}\" --header \"Authorization: {auth}\"")
            }
            Client::ClaudeDesktop => return None,
            Client::Cursor => entry(json!({"url": url, "headers": {"Authorization": auth}})),
            Client::VsCode => entry(json!({"type": "http", "url": url, "headers": {"Authorization": auth}, "tools": ["*"]})),
            Client::Other => super::mcp_bridge::client_config(&url, token),
        };
        Some(Setup { text, secret: true })
    }
}

fn entry(server: J) -> String {
    serde_json::to_string_pretty(&json!({"mcpServers": {SERVER: server}})).unwrap_or_default()
}

/// The `ddc` of this installation, if it is there.
pub fn program() -> Option<&'static Program> {
    static FOUND: OnceLock<Option<Program>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            program_at(&exe, std::env::var_os("APPIMAGE").map(PathBuf::from), std::env::var_os("APPDIR").map(PathBuf::from))
        })
        .as_ref()
}

fn program_at(exe: &Path, appimage: Option<PathBuf>, appdir: Option<PathBuf>) -> Option<Program> {
    // inside an AppImage the unpacked files vanish with the run: the image itself is the command
    if let (Some(image), Some(dir)) = (appimage, appdir) {
        if exe.starts_with(&dir) {
            return Some(Program { file: image.to_str()?.to_string(), before: vec!["ddc".into()] });
        }
    }
    let dir = exe.parent()?;
    let name = if cfg!(windows) { "ddc.exe" } else { "ddc" };
    // beside the editor, or in Resources of a macOS bundle
    let bundled = dir.parent().map(|p| p.join("Resources").join(name));
    let file = [Some(dir.join(name)), bundled].into_iter().flatten().find(|p| p.is_file())?;
    Some(Program { file: file.to_str()?.to_string(), before: vec![] })
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:47621/mcp";

    fn ddc() -> Program {
        Program { file: "C:\\Program Files\\x\\ddc.exe".into(), before: vec![] }
    }

    #[test]
    fn a_client_that_starts_the_program_gets_no_token() {
        for c in Client::offered(true).into_iter().filter(|c| *c != Client::Other) {
            let s = c.setup(Some(&ddc()), URL, Some("tok-secret")).unwrap();
            assert!(!s.secret && !s.text.contains("tok-secret"), "{c:?}");
            assert!(s.text.contains("--compact"), "{c:?}");
            if c != Client::ClaudeCode {
                let v: J = serde_json::from_str(&s.text).unwrap();
                assert_eq!(v["mcpServers"][SERVER]["command"], ddc().file, "{c:?}");
                assert_eq!(v["mcpServers"][SERVER]["args"], json!(["mcp", "stdio", "--compact"]), "{c:?}");
            }
        }
        let code = Client::ClaudeCode.setup(Some(&ddc()), URL, None).unwrap().text;
        assert!(code.ends_with("-- \"C:\\Program Files\\x\\ddc.exe\" mcp stdio --compact"), "{code}");
    }

    #[test]
    fn over_the_address_the_token_is_needed_and_said() {
        for c in Client::offered(false) {
            assert!(c.setup(None, URL, None).is_none(), "{c:?}");
            let s = c.setup(None, URL, Some("tok-secret")).unwrap();
            assert!(s.secret && s.text.contains("tok-secret") && s.text.contains("?tools=compact"), "{c:?}");
        }
        assert!(!Client::offered(false).contains(&Client::ClaudeDesktop));
        assert!(Client::Other.setup(Some(&ddc()), URL, Some("t")).unwrap().secret);
    }

    #[test]
    fn no_entry_without_the_program_file() {
        let dir = std::env::temp_dir().join(format!("ddc-mcp-program-{}", std::process::id()));
        let exe = dir.join("Contents").join("MacOS").join("app");
        assert_eq!(program_at(&exe, None, None), None);
        let name = if cfg!(windows) { "ddc.exe" } else { "ddc" };
        let file = dir.join("Contents").join("Resources").join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"").unwrap();
        assert_eq!(program_at(&exe, None, None).unwrap().file, file.to_str().unwrap());
        let image = program_at(&exe, Some(PathBuf::from("/a/x.AppImage")), Some(dir.clone())).unwrap();
        assert_eq!((image.file.as_str(), image.before), ("/a/x.AppImage", vec!["ddc".to_string()]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
