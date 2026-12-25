// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A scripted conversation for `--ui-shot` (`ai-demo`): the panel's real path from the person's
//! words to the reply, a tool run and a draft, with a scripted model instead of a network call.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ddc_ai::fake::{self, Script, ScriptedProvider};

use super::{stream_status, with, Entry};
use crate::ai::{with_session, SessionCfg, UiSession, ViewCtx};
use crate::shell::EditorApp;

const WAIT: Duration = Duration::from_secs(120);

/// The turns of one demo: `chat` answers in words, `build` drafts a house and explains it, `steps`
/// drafts in two tool steps;
/// `empty` (in `seed`) is a connected panel before the first request.
fn turns(which: &str) -> Option<(&'static str, Vec<Vec<Script>>, ddc_ai::Mode)> {
    let text = |s: &str| vec![Script::Text(s.to_string())];
    match which {
        "chat" => Some((
            "What is the gross floor area of level 1, and which rooms are the largest?",
            vec![text(
                "Level 1 has a **gross floor area of 182.4 m²**.\n\nThe three largest rooms:\n\n\
                 1. Living room: 38.6 m²\n2. Kitchen: 21.2 m²\n3. Bedroom 1: 16.8 m²\n\n\
                 The corridor takes 9 % of the floor, inside the usual range.",
            )],
            ddc_ai::Mode::ReadOnly,
        )),
        "read" => Some((
            "How much wall area is on level 1, and are there any doors?",
            vec![
                vec![Script::Tool {
                    name: "query_elements".to_string(),
                    args: serde_json::json!({"filter": "cat=door"}),
                }],
                vec![Script::Tool {
                    name: "quantities".to_string(),
                    args: serde_json::json!({"target": {"filter": "cat=wall"}, "group_by": "level"}),
                }],
                text("Level 1 has **96.0 m²** of wall area. The model has no doors yet."),
            ],
            ddc_ai::Mode::ReadOnly,
        )),
        "build" => Some((
            "A two-storey family house, 140 m², three bedrooms and a gable roof",
            vec![
                vec![Script::Tool {
                    name: "generate_project".to_string(),
                    args: serde_json::json!({"spec": {"typology": "house", "floors": 2}}),
                }],
                text(
                    "Drafted the house as one item: two storeys, three bedrooms, a gable roof.\n\n\
                     Check it in the preview, then **Apply** to put it in the model.",
                ),
            ],
            ddc_ai::Mode::Propose,
        )),
        // a draft in several tool steps: the plan rows and the reveal follow the steps
        "steps" => {
            let corners = [[0.0, 0.0], [8.0, 0.0], [8.0, 6.0], [0.0, 6.0]];
            let walls: Vec<_> = (0..4)
                .map(|i| serde_json::json!({"a": corners[i], "b": corners[(i + 1) % 4]}))
                .collect();
            let cols: Vec<_> = corners
                .iter()
                .map(|p| serde_json::json!({"at": p}))
                .collect();
            let tool = |title: &str, cat: &str, items: Vec<serde_json::Value>| {
                vec![Script::Tool {
                    name: "create_elements".to_string(),
                    args: serde_json::json!({"title": title, "cat": cat, "items": items}),
                }]
            };
            Some((
                "Four walls around an 8 by 6 m room and a column at each corner",
                vec![
                    tool("Outer walls", "wall", walls),
                    tool("Corner columns", "column", cols),
                    text("Drafted the walls first, then the columns. Check them, then **Apply**."),
                ],
                ddc_ai::Mode::Propose,
            ))
        }
        "grow" => {
            // a room per step: the ghost grows while the turn runs
            let mut steps: Vec<Vec<Script>> = (0..6)
                .map(|i| {
                    let x = 6 * i;
                    vec![Script::Tool {
                        name: "create_elements".to_string(),
                        args: serde_json::json!({"title": format!("Room {}", i + 1), "cat": "wall",
                            "items": [{"a": [x, 0], "b": [x + 6, 0]}, {"a": [x + 6, 0], "b": [x + 6, 5]},
                                      {"a": [x + 6, 5], "b": [x, 5]}, {"a": [x, 5], "b": [x, 0]}]}),
                    }]
                })
                .collect();
            steps.push(text("Drafted six rooms in a row. Check them in the preview, then **Apply**."));
            Some(("Six rooms in a row, 6 by 5 m each", steps, ddc_ai::Mode::Propose))
        }
        _ => None,
    }
}

/// A description and a reply with open questions, in the interface language.
fn asking(lang: &str, long: bool) -> (String, Vec<Vec<Script>>) {
    let all: serde_json::Value = serde_json::from_str(include_str!("demo_texts.json")).unwrap_or_default();
    let d = all.get(lang).unwrap_or(&all["en"]);
    let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
    let mut reply = s("reply");
    if long {
        let word = "Level_03_Architecture_Walls_Exterior_Concrete_Insulated_Type_B_300";
        let code = format!("wall.layers = [\"{word}\", \"{word}\", \"{word}\"]");
        reply = format!("{} {word}\n\n```\n{code}\n```\n\n{reply}", s("long"));
        for _ in 0..4 {
            reply = reply.replacen("\n```choices\n", &format!("\n- {word}\n\n```choices\n"), 1);
        }
        let extra: String = (1..5).map(|i| format!("- {i}. {word} | {}\n", s("long"))).collect();
        reply = reply.replacen("\n? ", &format!("\n{extra}? "), 3).replacen(&extra, "", 1);
    }
    let prompt = if long { format!("{} {}", s("prompt"), s("long")) } else { s("prompt") };
    (prompt, vec![vec![Script::Text(reply)]])
}

/// The scripted model at a reading pace, so frames catch the turn while it runs.
struct Paced(Arc<ScriptedProvider>, Duration);

impl ddc_ai::Provider for Paced {
    fn stream(
        &self,
        req: &ddc_ai::ChatRequest<'_>,
        sink: &mut dyn FnMut(ddc_ai::StreamEvent) -> ddc_ai::Flow,
    ) -> Result<(), ddc_ai::ProviderError> {
        std::thread::sleep(self.1);
        self.0.stream(req, sink)
    }
    fn list_models(&self) -> Result<Vec<String>, ddc_ai::ProviderError> {
        self.0.list_models()
    }
}

/// `pinned:<demo>` and `collapsed:<demo>` seed the demo, then put the assistant in that mode;
/// `at<points>:<demo>` stands the card that far from its corner; a bare name leaves it there.
pub fn seed(app: &mut EditorApp, which: &str) -> Result<(), String> {
    let (mode, name) = match which.split_once(':') {
        Some(("pinned", n)) => (Some(super::card::Mode::Pinned), n),
        Some(("collapsed", n)) => (Some(super::card::Mode::Collapsed), n),
        Some((at, n)) if at.starts_with("at") => (Some(super::card::Mode::Card), n),
        _ => (None, which),
    };
    seed_in(app, name)?;
    if let Some(m) = mode {
        let at = which.strip_prefix("at").and_then(|r| r.split_once(':')).and_then(|(x, _)| x.parse().ok());
        with(|st| {
            st.card.prefs.mode = m;
            if let Some(dx) = at {
                st.card.prefs.place.dx = dx;
            }
        });
    }
    Ok(())
}

/// Sends the demo prompt through the panel and waits for the reply; `Err` names what failed.
fn seed_in(app: &mut EditorApp, which: &str) -> Result<(), String> {
    let _on = ddc_ai::toolset::generator_tools_scope(true);
    if which == "cost-warn" || which == "cost-stop" {
        return cost_demo(app, which == "cost-stop");
    }
    if which == "empty" {
        app.prefs.ai_panel_open = true;
        with(|st| {
            st.init(app);
            st.watch_project(app);
            st.open = true;
            st.profiles = vec![fake::profile()];
        });
        return Ok(());
    }
    if which == "restored" || which == "stopped" {
        // the chat a project file brings back: written to the model, then read as on open
        let (prompt, script) = asking(app.sh.cat.lang.code(), false);
        let reply = match script.first().and_then(|t| t.first()) {
            Some(Script::Text(r)) => r.clone(),
            _ => String::new(),
        };
        let mut talk = vec![("user".to_string(), prompt), ("assistant".to_string(), reply)];
        if which == "stopped" {
            // a turn that ended on a provider's English reason, read back as on open
            talk.push(("stopped".to_string(), "Provider error 429: rate limit exceeded, retry in 20 s".to_string()));
        }
        app.ed.model.chat_save(&talk).map_err(|e| e.to_string())?;
        app.prefs.ai_panel_open = true;
        with(|st| {
            st.init(app);
            st.chat_loaded = false;
            st.watch_project(app);
            st.open = true;
            st.profiles = vec![fake::profile()];
        });
        return Ok(());
    }
    let (prompt, script, mode) = match which {
        "ask" | "ask-long" => {
            let (p, s) = asking(app.sh.cat.lang.code(), which == "ask-long");
            (p, s, ddc_ai::Mode::Propose)
        }
        "stream" => {
            let (p, s) = asking(app.sh.cat.lang.code(), false);
            (p, s, ddc_ai::Mode::Propose)
        }
        "view-crop" => {
            // the plan of the active level cropped to its left part, room tags hidden there
            let view = format!("level:{}", app.ed.level);
            let tool = |name: &str, args: serde_json::Value| vec![Script::Tool { name: name.to_string(), args }];
            let s = vec![
                tool("set_view_crop", serde_json::json!({"title": "Left part", "view": view, "crop": [-0.5, -0.5, 5.5, 5.5]})),
                tool("set_view_visibility", serde_json::json!({"title": "No room tags", "view": view, "category": "room", "visible": false})),
                vec![Script::Text("Cropped the plan to the left part and hid the rooms there. **Apply** to keep it.".into())],
            ];
            ("Crop this plan to the left part and hide the rooms".to_string(), s, ddc_ai::Mode::Propose)
        }
        "section-crop" => {
            // the newest section cropped to the left half of what it draws
            let m = &app.ed.model;
            let defs = m.view_defs().map_err(|e| e.to_string())?;
            let (id, _) = defs.iter().max_by_key(|d| d.0).ok_or("section-crop: no section yet")?;
            let g = m.grid_axes(None).map_err(|e| e.to_string())?;
            let b = ddc_io::sheets::extent(&m.draw_view_def(*id, &g).map_err(|e| e.to_string())?);
            let crop = [b[0] - 0.3, b[1] - 0.3, (b[0] + b[2]) / 2.0, b[3] + 0.3];
            let args = serde_json::json!({"title": "Left half", "view": format!("view:{id}"), "crop": crop});
            let s = vec![
                vec![Script::Tool { name: "set_view_crop".to_string(), args }],
                vec![Script::Text("Cropped the section to its left half. **Apply** to keep it.".into())],
            ];
            ("Crop this section to its left half".to_string(), s, ddc_ai::Mode::Propose)
        }
        "error" => {
            let (p, _) = asking(app.sh.cat.lang.code(), true);
            let e = ddc_ai::ProviderError::Auth;
            (p, vec![vec![Script::Err(e)]], ddc_ai::Mode::Propose)
        }
        n if n.starts_with("scene:") => scene(&n["scene:".len()..])?,
        w if w.starts_with("file:") => {
            let (p, s) = from_file(&w["file:".len()..])?;
            (p, s, ddc_ai::Mode::Propose)
        }
        _ => {
            let (p, s, m) = turns(which)
                .ok_or("ai-demo chat|read|build|steps|grow|ask|ask-long|stream|error|empty|view-crop|section-crop|restored|scene:NAME|file:PATH")?;
            (p.to_string(), s, m)
        }
    };
    let prompt = prompt.as_str();
    // these run on while the script takes frames
    let grow = which == "grow" || which == "stream";
    let provider: Arc<dyn ddc_ai::Provider> = if grow {
        Arc::new(Paced(ScriptedProvider::new(script), Duration::from_millis(if which == "stream" { 20_000 } else { 700 })))
    } else {
        ScriptedProvider::new(script)
    };
    // `grow` runs on while the script takes frames (`ai-wait` with a `seq`)
    start(app, which, prompt, provider, mode, grow)
}

/// `scene:project_NAME`: a whole project of `demo_projects.json`, its calls grouped in answers as
/// a model sends them. `scene:NAME`: a building of `demo_buildings.json` or a frame of `demo_frames.json`, every call in one turn;
/// `scene:NAME+services`: with its building services laid out after it.
fn scene(name: &str) -> Result<(String, Vec<Vec<Script>>, ddc_ai::Mode), String> {
    if name.starts_with("project_") {
        let all: serde_json::Value = serde_json::from_str(include_str!("demo_projects.json")).map_err(|e| e.to_string())?;
        let p = all.get(name).ok_or_else(|| format!("ai-demo scene:NAME: no project {name:?}"))?;
        let call = |c: &serde_json::Value| Script::Tool { name: c[0].as_str().unwrap_or_default().to_string(), args: c[1].clone() };
        let mut script: Vec<Vec<Script>> =
            p["steps"].as_array().into_iter().flatten().map(|s| s.as_array().into_iter().flatten().map(call).collect()).collect();
        script.push(vec![Script::Text("Drafted the project: building, fittings, services and drawings. Check it in the preview, then **Apply**.".into())]);
        return Ok((p["prompt"].as_str().unwrap_or_default().to_string(), script, ddc_ai::Mode::Propose));
    }
    let all: serde_json::Value = serde_json::from_str(include_str!("demo_buildings.json")).map_err(|e| e.to_string())?;
    let frames: serde_json::Value = serde_json::from_str(include_str!("demo_frames.json")).map_err(|e| e.to_string())?;
    let (name, services) = name.strip_suffix("+services").map_or((name, false), |n| (n, true));
    let s = all.get(name).or_else(|| frames.get(name)).ok_or_else(|| format!("ai-demo scene:NAME: no scene {name:?}"))?;
    let mut script: Vec<Vec<Script>> = vec![];
    for c in s["turns"].as_array().into_iter().flatten().filter_map(|t| t.as_array()).flatten() {
        let name = c[0].as_str().unwrap_or_default().to_string();
        script.push(vec![Script::Tool { name, args: c[1].clone() }]);
    }
    if services {
        let args = serde_json::json!({"title": "Building services"});
        script.push(vec![Script::Tool { name: "layout_services".into(), args }]);
    }
    script.push(vec![Script::Text("Drafted the building as asked. Check it in the preview, then **Apply**.".into())]);
    Ok((s["prompt"].as_str().unwrap_or_default().to_string(), script, ddc_ai::Mode::Propose))
}

/// `file:PATH`: a scripted turn from a JSON file `{"prompt": text, "calls": [[tool, args], ...]}`,
/// one model answer per call and a closing text, as the offline end-to-end cases run it.
pub fn from_file(path: &str) -> Result<(String, Vec<Vec<Script>>), String> {
    let text = std::fs::read_to_string(path.trim()).map_err(|e| format!("{path}: {e}"))?;
    script_of(&text).map_err(|e| format!("{path}: {e}"))
}

/// The prompt and the answers of such a JSON text.
pub fn script_of(text: &str) -> Result<(String, Vec<Vec<Script>>), String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let prompt = v["prompt"].as_str().unwrap_or("Build it").to_string();
    let calls = v["calls"].as_array().ok_or("no calls list")?;
    let mut out = vec![];
    for (i, c) in calls.iter().enumerate() {
        let (Some(name), Some(args)) = (c.get(0).and_then(|n| n.as_str()), c.get(1)) else {
            return Err(format!("call {}: [tool, args]", i + 1));
        };
        out.push(vec![Script::Tool { name: name.to_string(), args: args.clone() }]);
    }
    out.push(vec![Script::Text(v["answer"].as_str().unwrap_or("Done: **Apply** to keep it.").to_string())]);
    Ok((prompt, out))
}

/// A project near its money limit (`cost-warn`: the meter turns to a warning), or at it
/// (`cost-stop`: the next question goes through the panel's own send and is not sent).
fn cost_demo(app: &mut EditorApp, stop: bool) -> Result<(), String> {
    let m = &app.ed.model;
    m.set_ai_policy(super::connect::PROJECT_COST_KEY, "5.00").map_err(|e| e.to_string())?;
    m.set_ai_policy(super::connect::SPENT_KEY, if stop { "4.50" } else { "4.20" }).map_err(|e| e.to_string())?;
    if stop {
        // two earlier turns give the project's usual turn, 0.60 to 0.90
        for c in [0.6, 0.9] {
            let e = ddc_model::AuditEntry {
                actor: "user".into(),
                event: "turn".into(),
                model: Some("scripted".into()),
                tok_in: 20_000,
                tok_out: 1_000,
                cost: Some(c),
                status: "ok".into(),
                ..ddc_model::AuditEntry::default()
            };
            m.audit_append(&e).map_err(|e| e.to_string())?;
        }
    }
    app.prefs.ai_panel_open = true;
    let (prompt, _) = asking(app.sh.cat.lang.code(), false);
    with(|st| {
        st.init(app);
        st.watch_project(app);
        st.open = true;
        st.profiles = vec![fake::profile()];
        st.session_profile = fake::profile().id;
        if stop {
            st.log.push(Entry::User(prompt.clone()));
            st.last = Some((prompt.clone(), ddc_ai::Mode::Propose));
            st.pending = st.last.clone();
            st.dispatch(app);
            st.chat_dirty = true;
        }
    });
    Ok(())
}

/// Opens a session on `provider` and sends `prompt`; `run_on` leaves the turn running.
pub(super) fn start(
    app: &mut EditorApp,
    which: &str,
    prompt: &str,
    provider: Arc<dyn ddc_ai::Provider>,
    mode: ddc_ai::Mode,
    run_on: bool,
) -> Result<(), String> {
    let cfg = SessionCfg {
        provider,
        profile: fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: format!("ui-shot-{which}"),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = ViewCtx { view: "plan".to_string(), level: app.ed.level, units: app.ed.tool.units, ..ViewCtx::default() };
    let mut s = UiSession::start(&app.ed, cfg, view.clone()).map_err(|e| format!("{e:?}"))?;
    if !s.wait_idle(&mut app.ed, WAIT) {
        return Err("the demo session did not open".into());
    }
    app.prefs.ai_panel_open = true;
    with(|st| {
        // the panel's own first-frame setup runs now, or it would reload the log over the demo
        st.init(app);
        st.watch_project(app);
        st.open = true;
        st.profiles = vec![fake::profile()];
        st.session_profile = fake::profile().id;
        st.log.push(Entry::User(prompt.to_string()));
        st.chat_dirty = true;
        st.journal = ddc_ai::TaskJournal::new(prompt);
        st.last = Some((prompt.to_string(), mode));
        stream_status::push(&mut st.stream, stream_status::Ev::Start(web_time::Instant::now()));
    });
    s.send_turn(&app.ed, prompt.to_string(), view, mode).map_err(|e| format!("{e:?}"))?;
    if !run_on && !s.wait_idle(&mut app.ed, WAIT) {
        return Err("the demo turn did not finish".into());
    }
    with_session(|x| *x = Some(s));
    Ok(())
}

/// `ai-state`: a state of the finished turn the panel shows, set on the real log and journal after
/// `ai-demo build` and `ai-apply`: `after-clean|after-error|after-remarks` (the check card under
/// the receipt), `meter` (tokens, money and the cap), `details` (the menu and the step feed).
pub fn state(app: &mut EditorApp, which: &str) -> Result<(), String> {
    use super::after_check::Report;
    use ddc_model::checks::{Finding, Fix, Severity};
    let walls: Vec<i64> = {
        let mut st = app.ed.model.sql().prepare("SELECT id FROM wall ORDER BY id LIMIT 9").map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
        rows.filter_map(Result::ok).collect()
    };
    let find = |rule: &'static str, sev: Severity, key: &'static str, ids: &[i64]| Finding {
        rule,
        severity: sev,
        elements: ids.iter().map(|i| ("wall".to_string(), *i)).collect(),
        at: Some([0.0, 0.0, 0.0]),
        measure: None,
        msg_key: key,
        args: vec![("n", "1".to_string()), ("a", "Wall".to_string()), ("b", "Beam".to_string())],
        fix: Fix::None,
    };
    let op_seq = with(|st| st.log.iter().rev().find_map(|e| if let Entry::Applied(r) = e { Some(r.op_seq) } else { None }));
    let steps = || {
        let rec = |n: u32, i: u64, c: u64, o: u64, cost: f64, tools: &[&str]| ddc_ai::StepRecord {
            n,
            role: ddc_ai::StepRole::Executor,
            model: "demo-model".into(),
            tokens_in: i,
            tokens_cached: c,
            tokens_out: o,
            cost: Some(cost),
            charged: None,
            ms: 4_200,
            tools: tools.iter().map(|t| t.to_string()).collect(),
        };
        vec![rec(1, 12_000, 9_000, 800, 0.05, &["generate_project"]), rec(2, 3_400, 0, 600, 0.02, &[])]
    };
    match which {
        "after-clean" | "after-error" | "after-remarks" => {
            let op_seq = op_seq.ok_or("ai-state after-*: no Applied card, run ai-demo build and ai-apply first")?;
            let found = match which {
                "after-clean" => vec![],
                "after-error" => vec![find("clashes", Severity::Error, "ai.check.clash", &walls[..2.min(walls.len())])],
                _ => {
                    let mut v = vec![find("clashes", Severity::Error, "ai.check.clash", &walls[..2.min(walls.len())])];
                    v.extend(walls.iter().map(|w| find("wall_free_end", Severity::Warning, "ai.check.wall_free_end", &[*w])));
                    v
                }
            };
            with(|st| {
                st.after.retain(|a| a.op_seq != op_seq);
                st.after.push(Report { op_seq, found, failed: false });
                st.chat_dirty = true;
            });
        }
        "cost-edit" => {}
        "settings-simple" | "settings-local" => with(|st| {
            let mut p = super::connect::blank_profile("shot-simple".into(), "Shot".into());
            if which == "settings-simple" {
                super::simple::VENDORS[0].apply(&mut p);
            } else {
                super::simple::LocalServer::ALL[0].apply(&mut p, "chat-8b");
                st.settings.show_found(vec![
                    super::simple::Found { server: super::simple::LocalServer::ALL[0], models: vec!["chat-3b".into(), "chat-8b".into()] },
                    super::simple::Found { server: super::simple::LocalServer::ALL[1], models: vec![] },
                ]);
            }
            st.profiles = vec![p];
            st.profile = 0;
            st.settings_open = true;
        }),
        "settings-advanced" => with(|st| st.settings_open = true),
        "cost-settings" => with(|st| {
            st.settings_open = true;
            st.settings.show_project();
        }),
        "meter" | "details" => {
            let _ = app.ed.model.set_ai_policy(super::connect::PROJECT_COST_KEY, "5.00");
            let _ = app.ed.model.set_ai_policy(super::connect::SPENT_KEY, "1.20");
            with(|st| {
                st.usage.turn = ddc_ai::Usage { input_tokens: 15_400, output_tokens: 1_400, cache_read_tokens: 9_000, ..Default::default() };
                st.usage.session = st.usage.turn;
                st.usage.cost = Some(0.07);
                st.journal.steps = steps();
                st.journal_open = which == "details";
                st.chat_dirty = true;
            });
        }
        _ => return Err("ai-state after-clean|after-error|after-remarks|meter|details|cost-settings|cost-edit|settings-simple|settings-local|settings-advanced".into()),
    }
    Ok(())
}

/// Pictures only: the person's ask level; `:pin` also makes it the project's own.
pub fn ask(app: &mut EditorApp, arg: &str) -> Result<(), String> {
    let (l, pin) = arg.split_once(':').map_or((arg, false), |(l, p)| (l, p == "pin"));
    let l = crate::ai::ask_level::AskLevel::parse(l).ok_or("ai-ask just_do|balanced|ask_more[:pin]")?;
    with(|st| st.ask_user = l);
    if pin {
        crate::ai::ask_level::set_project(&app.ed.model, Some(l)).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}
