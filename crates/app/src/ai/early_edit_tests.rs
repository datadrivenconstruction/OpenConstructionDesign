// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An edit right after a large model was opened, then a question: the chat and a connected agent
//! read the quantities of the model as edited. Neither passes a command of the window.

use crate::ai::session::{SessionCfg, UiSession, CONFIRM_TTL};
use crate::editor::Editor;
use crate::elem::big_model::{storey, types};
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Part;
use ddc_model::Model;
use serde_json::{json, Value as J};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(120);

fn ask() -> J {
    json!({"target": {"filter": "wall"}, "group_by": "cat"})
}

/// The file opened as the window opens it, some frames, one edit. Not `large`: a file without
/// the mark, so its edit recomputes the whole model directly.
fn edited(path: &str, lv: i64, walls: &[i64], large: bool) -> Editor {
    if !large {
        Model::open(path)
            .unwrap()
            .sql()
            .execute_batch("PRAGMA user_version=0")
            .unwrap();
    }
    let mut ed = Editor::new_in_memory().unwrap();
    ed.swap_model(Model::open(path).unwrap(), Some(lv)).unwrap();
    if large {
        ed.bg = true;
        ed.set_large(0);
        for _ in 0..4 {
            ed.index_step();
        }
    }
    assert!(crate::shell::panels::edit_walls(
        &mut ed,
        &walls[..4],
        None,
        Some(2.8)
    ));
    ed
}

fn session(ed: &mut Editor, p: Arc<ScriptedProvider>) -> UiSession {
    let cfg = SessionCfg {
        provider: p,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "early-edit".into(),
        allow_snapshots: Default::default(),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = crate::ai::headless::plain_view(ed);
    let mut s = UiSession::start(ed, cfg, view).unwrap();
    assert!(s.wait_idle(ed, WAIT), "the session did not open");
    s
}

fn by_chat(ed: &mut Editor) -> String {
    let p = ScriptedProvider::new(vec![
        vec![Script::Tool {
            name: "quantities".into(),
            args: ask(),
        }],
        vec![Script::Text("done".into())],
    ]);
    let mut s = session(ed, p.clone());
    let view = crate::ai::headless::plain_view(ed);
    s.send_turn(ed, "how much wall".into(), view, ddc_ai::Mode::Propose)
        .unwrap();
    assert!(s.wait_idle(ed, WAIT));
    s.end();
    let all = p.requests();
    let parts = all.iter().flat_map(|r| &r.messages).flat_map(|m| &m.parts);
    let got = parts.filter_map(|p| match p {
        Part::ToolResult {
            content, is_error, ..
        } => {
            assert!(!is_error, "{content}");
            Some(content.clone())
        }
        _ => None,
    });
    got.last().expect("the tool answered")
}

fn by_agent(ed: &mut Editor) -> String {
    let mut s = session(ed, ScriptedProvider::new(vec![]));
    let (tx, rx) = std::sync::mpsc::channel();
    s.mcp_call(
        ed,
        ddc_ai::mcp::McpCall::new("agent", "quantities", ask(), tx),
        None,
    );
    assert!(s.wait_idle(ed, WAIT));
    s.end();
    let o = rx.try_recv().expect("the agent got its answer");
    assert!(!o.is_error, "{}", o.text);
    o.text
}

#[test]
fn a_question_after_an_early_edit_is_answered_from_the_edited_model() {
    let dir = std::env::temp_dir().join(format!("ddc-early-edit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let (lv, walls) = {
        let mut m = Model::open(&file("a.ddc")).unwrap();
        let ty = types(&mut m);
        let lv = m.add_level("L0", 0.0).unwrap();
        (lv, storey(&mut m, lv, ty, 4, 3))
    };
    for n in ["b.ddc", "c.ddc", "d.ddc"] {
        std::fs::copy(file("a.ddc"), file(n)).unwrap();
    }
    type Ask = fn(&mut Editor) -> String;
    for (who, ask, early, direct) in [
        ("chat", by_chat as Ask, "a.ddc", "b.ddc"),
        ("agent", by_agent as Ask, "c.ddc", "d.ddc"),
    ] {
        let got = ask(&mut edited(&file(early), lv, &walls, true));
        let want = ask(&mut edited(&file(direct), lv, &walls, false));
        assert!(want.contains("volume"), "{want}");
        assert_eq!(got, want, "{who}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
