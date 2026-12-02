// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ai.limits.*` and `ai.consent.grant`, run the way the palette runs them. They set the
//! process-wide default of the turn limits, read and write the user's connection list and write
//! the project's assistant policy without an undo step. So they live in a process of their own:
//! its user-data folder is a sandbox, and every other folder the app could take for the user's
//! is a decoy that must stay byte for byte as planted and must never supply a connection.

mod e2e_common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use ddc_ai::limits::{default_reach, set_default_reach, set_profile_reach, Reach};
use ddc_ai::profile::{
    blank, default_data_dir, load_profiles, profiles_path, save_profiles, Profile,
};
use ddc_ai::Limits;
use ddc_app::ai::ui::connect::{reach_of, MODE_KEY};
use ddc_app::editor::Editor;
use ddc_app::shell::EditorApp;

const HOST: &str = "https://assistant.example";
const DECOY: &str = "https://decoy.example";

/// The sandbox and the decoys of this process; a test holds `lock` while it uses them.
struct Place {
    data: PathBuf,
    decoy: PathBuf,
    planted: BTreeMap<PathBuf, Vec<u8>>,
    lock: Mutex<()>,
}

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files(&p));
        } else {
            let bytes = std::fs::read(&p).unwrap();
            out.insert(p, bytes);
        }
    }
    out
}

fn connection(url: &str) -> Profile {
    let mut p = blank("p".into(), "p".into());
    p.base_url = format!("{url}/v1");
    p.model = "m".into();
    p
}

fn place() -> &'static Place {
    static P: OnceLock<Place> = OnceLock::new();
    P.get_or_init(|| {
        let root = std::env::temp_dir().join(format!("ddc_ai_cmds_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (own, decoy) = (root.join("own"), root.join("decoy"));
        for d in [
            "ddc-editor",
            ".config/ddc-editor",
            "AppData/Roaming/ddc-editor",
        ] {
            let d = decoy.join(d);
            std::fs::create_dir_all(&d).unwrap();
            save_profiles(&d, &[connection(DECOY)]).unwrap();
        }
        std::env::set_var("APPDATA", &own);
        for k in ["XDG_CONFIG_HOME", "LOCALAPPDATA", "HOME", "USERPROFILE"] {
            std::env::set_var(k, &decoy);
        }
        std::env::remove_var("DDC_AI_UNLIMITED");
        let data = default_data_dir().unwrap();
        assert!(data.starts_with(&own), "{data:?}");
        std::fs::create_dir_all(&data).unwrap();
        Place {
            data,
            planted: files(&decoy),
            decoy,
            lock: Mutex::new(()),
        }
    })
}

fn reset() {
    set_default_reach(Reach::Normal);
    set_profile_reach(None);
}

/// The place held for one test, put back at the end.
struct Own {
    _held: MutexGuard<'static, ()>,
}

/// `list` as the saved connections, in the normal mode.
fn own(list: &[Profile]) -> Own {
    let p = place();
    let o = Own {
        _held: p.lock.lock().unwrap_or_else(|e| e.into_inner()),
    };
    reset();
    save_profiles(&p.data, list).unwrap();
    o
}

impl Drop for Own {
    fn drop(&mut self) {
        reset();
        let _ = std::fs::remove_file(profiles_path(&place().data));
    }
}

fn decoys_untouched(tag: &str) {
    let p = place();
    assert!(
        files(&p.decoy) == p.planted,
        "{tag}: a file outside the sandbox changed"
    );
}

fn app() -> EditorApp {
    EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into())
}

/// `f` on its own thread: the assistant panel keeps its connections per thread.
fn fresh(f: impl FnOnce() + Send + 'static) {
    let t = std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(f)
        .unwrap();
    if let Err(e) = t.join() {
        std::panic::resume_unwind(e);
    }
}

/// Runs `id`; the model may change in the `may` tables only, with no tool and, for a
/// consent command, no undo step.
fn run(a: &mut EditorApp, id: &str, may: &[&str]) {
    let before = e2e_common::dump_except(&a.ed.model, may);
    assert!(a.run(id), "{id}: run returned false");
    assert!(a.active_command().is_none(), "{id}: a tool stays active");
    // a limits command is one undo step, `a_limits_command_is_one_undo_step`
    assert!(
        id.starts_with("ai.limits.") || !a.ed.can_undo(),
        "{id}: an undo step for a setting"
    );
    let after = e2e_common::dump_except(&a.ed.model, may);
    assert!(
        after == before,
        "{id}: the model changed{}",
        e2e_common::diff(&after, &before)
    );
    decoys_untouched(id);
}

/// Steps, tool calls, tokens and seconds of one turn, written out: not read from the limit table.
fn turn(r: Reach) -> (u32, u32, u64, u32) {
    match r {
        Reach::Normal => (24, 64, 200_000, 600),
        Reach::Large => (120, 400, 2_000_000, 3600),
        Reach::Unlimited => (u32::MAX, u32::MAX, u64::MAX, u32::MAX / 2),
    }
}

fn limit_command(id: &'static str, want: Reach) {
    let _own = own(&[connection(HOST)]);
    fresh(move || {
        // it starts from another mode: a command that does nothing is seen
        let other = if want == Reach::Large {
            Reach::Normal
        } else {
            Reach::Large
        };
        set_default_reach(other);
        let mut a = app();
        a.ed.model.set_ai_policy(MODE_KEY, other.key()).unwrap();
        run(&mut a, id, &["ai_policy"]);
        assert_eq!(reach_of(&a.ed.model), want, "{id}: this project");
        assert_eq!(a.prefs.ai_reach, want.key(), "{id}: the settings");
        let saved = load_profiles(&place().data).unwrap();
        assert_eq!(saved.len(), 1, "{id}");
        assert_eq!(saved[0].reach, Some(want), "{id}: the saved connection");
        assert!(
            saved[0].base_url.starts_with(HOST),
            "{id}: {}",
            saved[0].base_url
        );
        // the connection's mode first, then the person's own last pick without it
        assert_eq!(default_reach(), want, "{id}: the connection in use");
        set_profile_reach(None);
        assert_eq!(default_reach(), want, "{id}: the process default");
        let next = reach_of(&app().ed.model);
        assert_eq!(next, want, "{id}: a project without a choice");
        let l = Limits::reach(next);
        let got = (
            l.max_steps,
            l.max_tool_calls,
            l.max_turn_tokens,
            l.max_wall_s,
        );
        assert_eq!(got, turn(want), "{id}: the turn limits");
    });
}

#[test]
fn limits_unlimited() {
    limit_command("ai.limits.unlimited", Reach::Unlimited);
}

#[test]
fn limits_large() {
    limit_command("ai.limits.large", Reach::Large);
}

#[test]
fn limits_normal() {
    limit_command("ai.limits.normal", Reach::Normal);
}

/// A limits command is one undo step, also in a project without a mode of its own: undo puts the
/// mode before it back, redo sets it again, and picking the mode it has adds no step.
#[test]
fn a_limits_command_is_one_undo_step() {
    for (id, want) in [
        ("ai.limits.unlimited", Reach::Unlimited),
        ("ai.limits.large", Reach::Large),
        ("ai.limits.normal", Reach::Normal),
    ] {
        for stored in [true, false] {
            let _own = own(&[connection(HOST)]);
            fresh(move || {
                let other = if want == Reach::Large {
                    Reach::Normal
                } else {
                    Reach::Large
                };
                set_default_reach(other);
                let mut a = app();
                if stored {
                    a.ed.model.set_ai_policy(MODE_KEY, other.key()).unwrap();
                }
                let depth = a.ed.undo_depth();
                assert!(a.run(id), "{id}");
                assert_eq!(
                    a.ed.undo_depth(),
                    depth + 1,
                    "{id}, stored {stored}: one step"
                );
                assert_eq!(reach_of(&a.ed.model), want, "{id}");
                a.ed.undo();
                assert_eq!(
                    reach_of(&a.ed.model),
                    other,
                    "{id}, stored {stored}: undone"
                );
                a.ed.redo();
                assert_eq!(reach_of(&a.ed.model), want, "{id}, stored {stored}: redone");
                assert!(a.run(id), "{id}: the same mode again");
                assert_eq!(a.ed.undo_depth(), depth + 1, "{id}: no step for nothing");
            });
        }
    }
}

fn consent(a: &EditorApp, host: &str) -> Option<String> {
    a.ed.model
        .ai_policy(&format!("egress.consent.{host}"))
        .unwrap()
}

/// Consent goes to the address of the connection in use, with one journal row, and to nothing
/// else: the decoys' connection never gets it.
#[test]
fn consent_grant() {
    let _own = own(&[connection(HOST)]);
    fresh(|| {
        let mut a = app();
        assert_eq!(consent(&a, HOST), None);
        run(&mut a, "ai.consent.grant", &["ai_policy", "ai_audit"]);
        assert_eq!(consent(&a, HOST).as_deref(), Some("1"));
        assert_eq!(consent(&a, DECOY), None);
        let rows = a.ed.model.audit_list(0, 100).unwrap();
        let rows: Vec<_> = rows
            .iter()
            .map(|r| &r.2)
            .filter(|e| e.event == "consent")
            .collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, HOST);
    });
}

/// A local connection, and no connection at all: nothing to consent to, nothing is written. With
/// an empty sandbox a read of any other folder would have found the decoys' connection.
#[test]
fn consent_grant_without_a_remote_connection_writes_nothing() {
    for list in [vec![connection("http://127.0.0.1:11434")], vec![]] {
        let _own = own(&list);
        fresh(|| run(&mut app(), "ai.consent.grant", &[]));
    }
}
