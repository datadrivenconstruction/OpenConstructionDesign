// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc ai "<request>" --project in.ddc --out out.ddc --profile p.json [--budget-usd N] [--apply]`:
//! the editor's assistant on a project without the window. It runs the panel's own session
//! (`ddc_app::ai::headless`); the plan is printed, and written to `--out` only with `--apply`.
//! The key comes from DDC_AI_KEY, else from the system key store under the profile id.

use std::ffi::OsString;
use std::path::PathBuf;

use ddc_ai::{build_provider, consent_key, AuthKind, EgressGuard, Profile, Secret};
use ddc_app::ai::headless::{self, Report, Request};
use serde_json::json;
use web_time::Duration;

use crate::ai_profile::{number, value, KEY_ENV};
use crate::{progress, EXIT_COST_LIMIT, EXIT_FAILED, EXIT_OK, EXIT_PARTIAL, LOG_SCHEMA};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AiArgs {
    pub prompt: String,
    pub project: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub force: bool,
    /// A profile file (the JSON of one connection), or the id or name of a stored one.
    pub profile: String,
    pub budget_usd: Option<f64>,
    /// The project's money limit for this run (0: none); unset keeps the project's own, and a
    /// project without one gets the default.
    pub project_cap_usd: Option<f64>,
    /// Per-turn token and time limits; unset keeps the stock ones.
    pub max_tokens: Option<u64>,
    pub max_time_s: Option<u32>,
    /// Lifts steps, calls, tokens, time and plan size for the run (also `DDC_AI_UNLIMITED=1`).
    pub unlimited: bool,
    /// Turns that go on by themselves after a stop at steps, calls, tokens or time.
    pub auto_continue: u32,
    /// Applies a plan that a limit cut short; otherwise it is printed and kept.
    pub apply_partial: bool,
    pub apply: bool,
    pub allow_large: bool,
    /// Loads the family drafts of the run, and with the second flag also their unasked changes.
    pub accept_family: bool,
    pub accept_unasked: bool,
    pub timeout_s: u64,
    /// How much the assistant asks before it acts; `None`: the project's, else balanced.
    pub ask_level: Option<ddc_app::ai::ask_level::AskLevel>,
}

pub const USAGE: &str = "\
  ddc ai \"<request>\" --profile <file|id|name> [--project <in.ddc>] [--out <out.ddc>]
      [--budget-usd <N>] [--project-cap-usd <N>] [--max-tokens <N>] [--max-time-s <N>] [--ai-unlimited]
      [--auto-continue <N>] [--apply] [--force] [--apply-partial] [--allow-large] [--timeout-s <N>]
      [--accept-family] [--accept-unasked] [--ask-level just_do|balanced|ask_more]
      The editor's assistant without the window. The plan is printed; with --apply it is applied
      as one undo step and the project saved to --out (the input is never overwritten; an
      existing --out is kept unless --force).
      --profile: a connection file (as in ai_profiles.json) or a stored connection
      (ddc ai-profile list). The key: DDC_AI_KEY, else the system key store.
      --budget-usd stops the run when its cost at the connection prices reaches N.
      --project-cap-usd is the most this project may spend on the assistant in all (default
      5.00, 0 turns it off); the money already spent travels with the project file saved to --out. A request
      that would pass it is not sent: nothing is asked of the provider, the message says what
      was spent, the limit and the usual cost of a turn, and the exit code is 3.
      --max-tokens and --max-time-s bound one turn; a turn that hits
      a limit says which and how to raise it.
      --ai-unlimited (or DDC_AI_UNLIMITED=1) lifts steps, calls, tokens, time and plan size;
      the --budget-usd cap and the confirmation of mass deletes stay.
      --auto-continue N goes on up to N times after a stop at a limit. A plan that a limit cut
      short is not applied unless --apply-partial is given.
      --accept-family loads a family the assistant drafted; its changes are listed. Changes to
      types, parameters or bodies the request does not name are refused without --accept-unasked.
      With --apply the assistant can take back its own last change; what came back is listed.
      Before the run the cost of one step at most and the balance (when the server reports it)
      are printed.
      --ask-level: just_do asks nothing (a reply that only asks gets one more turn that decides
      with defaults); balanced asks only for a required value without a safe default; ask_more
      asks about ambiguities first. Without it the project's level holds, else balanced.
      --apply is the confirm at every level.
";

/// `rest` is what follows `ai`; gives the command, `--json` and `--quiet`.
pub fn parse(rest: &[OsString]) -> Result<(AiArgs, bool, bool), String> {
    let (mut json, mut quiet, mut force) = (false, false, false);
    let mut a = AiArgs {
        timeout_s: 1800,
        ..AiArgs::default()
    };
    let mut words: Vec<String> = vec![];
    let mut it = rest.iter().map(|s| s.to_string_lossy().into_owned());
    let it: &mut dyn Iterator<Item = String> = &mut it;
    while let Some(w) = it.next() {
        match w.as_str() {
            "--json" => json = true,
            "--quiet" | "-q" => quiet = true,
            "--force" | "--overwrite" => force = true,
            "--project" => a.project = Some(value(it, "--project")?.into()),
            "--out" | "-o" => a.out = Some(value(it, "--out")?.into()),
            "--profile" => a.profile = value(it, "--profile")?,
            "--budget-usd" => a.budget_usd = Some(number(it, "--budget-usd")?),
            "--project-cap-usd" => a.project_cap_usd = Some(number(it, "--project-cap-usd")?),
            "--max-tokens" => a.max_tokens = Some(number(it, "--max-tokens")? as u64),
            "--max-time-s" => a.max_time_s = Some(number(it, "--max-time-s")? as u32),
            "--ai-unlimited" => a.unlimited = true,
            "--auto-continue" => a.auto_continue = number(it, "--auto-continue")? as u32,
            "--apply-partial" => a.apply_partial = true,
            "--apply" => a.apply = true,
            "--allow-large" => a.allow_large = true,
            "--accept-family" => a.accept_family = true,
            "--accept-unasked" => a.accept_unasked = true,
            "--timeout-s" => a.timeout_s = number(it, "--timeout-s")? as u64,
            "--ask-level" => {
                let v = value(it, "--ask-level")?;
                let l = ddc_app::ai::ask_level::AskLevel::parse(&v);
                a.ask_level = Some(l.ok_or(format!("--ask-level takes just_do, balanced or ask_more, not {v}"))?);
            }
            f if f.starts_with("--") => return Err(format!("unknown option {f} for ai")),
            _ => words.push(w),
        }
    }
    a.prompt = words.join(" ").trim().to_string();
    if a.prompt.is_empty() {
        return Err(format!("ai needs a request\n{USAGE}"));
    }
    if a.profile.is_empty() {
        return Err("ai needs --profile".into());
    }
    if a.apply && a.out.is_none() {
        return Err("--apply needs --out: the input project is never overwritten".into());
    }
    if a.accept_family && a.out.is_none() {
        return Err("--accept-family needs --out: the input project is never overwritten".into());
    }
    if a.accept_unasked && !a.accept_family {
        return Err("--accept-unasked needs --accept-family".into());
    }
    if a.budget_usd.is_some_and(|b| b.is_nan() || b <= 0.0) {
        return Err("--budget-usd needs a positive number".into());
    }
    if a.project_cap_usd.is_some_and(|b| b.is_nan() || b < 0.0) {
        return Err("--project-cap-usd needs a number, 0 or more".into());
    }
    if a.max_tokens == Some(0) || a.max_time_s == Some(0) {
        return Err("--max-tokens and --max-time-s need a positive number".into());
    }
    if a.project.is_some() && a.project == a.out {
        return Err("--out must differ from --project".into());
    }
    // before the run: a paid answer must not end on a file that is replaced or cannot be written
    if let Some(o) = a.out.as_deref().filter(|_| a.apply || a.accept_family) {
        crate::export::check_new(o, &[], force)?;
        crate::serve::can_write(o)?;
    }
    a.force = force;
    Ok((a, json, quiet))
}

/// The connection: a profile file, else a stored one by id or name.
pub fn load_profile(which: &str) -> Result<Profile, String> {
    let path = std::path::Path::new(which);
    if path.is_file() {
        let t = crate::read_json_text(path).map_err(|e| format!("{which}: {e}"))?;
        return serde_json::from_str(&t).map_err(|e| format!("{which}: not a connection: {e}"));
    }
    let dir = crate::ai_profile::data_dir()?;
    let list =
        ddc_ai::profile::load_profiles(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    list.into_iter()
        .find(|p| p.id == which || p.name == which)
        .ok_or(format!("no connection file or stored connection {which}"))
}

/// The key from `env`, else from the store; none for a connection without a key.
pub fn key_for(
    p: &Profile,
    env: Option<String>,
    store: &dyn ddc_ai::SecretStore,
) -> Result<Option<Secret>, String> {
    if p.auth == AuthKind::None {
        return Ok(None);
    }
    if let Some(k) = env.filter(|k| !k.trim().is_empty()) {
        return Ok(Some(Secret::new(k.trim())));
    }
    match store.get(&p.id) {
        Ok(Some(k)) => Ok(Some(k)),
        _ => Err(format!("set {KEY_ENV} to the key of this connection")),
    }
}

/// The request as the command line gives it, with the provider already built.
pub fn request(
    a: &AiArgs,
    profile: Profile,
    provider: std::sync::Arc<dyn ddc_ai::Provider>,
) -> Request {
    Request {
        prompt: a.prompt.clone(),
        provider,
        profile,
        budget: a.budget_usd,
        apply: a.apply,
        allow_large: a.allow_large,
        turn_timeout: Duration::from_secs(a.timeout_s.max(10)),
        max_tokens: a.max_tokens,
        max_time_s: a.max_time_s,
        unlimited: a.unlimited,
        auto_continue: a.auto_continue,
        apply_partial: a.apply_partial,
    }
}

fn money(v: f64) -> String {
    format!("{v:.2}")
}

/// What is printed before the run: the step estimate and the balance.
pub fn estimate_lines(r: &Report, budget: Option<f64>) -> Vec<String> {
    let mut out = vec![];
    if let Some(s) = r.estimate.step_max {
        out.push(format!(
            "one step costs at most {} at the connection prices",
            money(s)
        ));
    }
    if let Some(b) = r.estimate.balance {
        if let Some(a) = b.account {
            out.push(format!("balance on the account: {}", money(a)));
        }
        if let Some(k) = b.key {
            out.push(format!("left under the key's limit: {}", money(k)));
        }
        if let (Some(left), Some(cap)) = (b.spendable(), budget) {
            if left < cap {
                out.push(format!(
                    "note: the budget {} is more than what is left",
                    money(cap)
                ));
            }
        }
    }
    out
}

/// The exit code of a report: done, a plan shown but not applied, or nothing done.
pub fn exit_of(r: &Report, apply: bool) -> i32 {
    if r.cost_stop.is_some() {
        EXIT_COST_LIMIT
    } else if r.failed.is_some() {
        EXIT_FAILED
    } else if (apply && !r.changed()) || r.over_budget || r.limit.is_some() || r.held_partial {
        EXIT_PARTIAL
    } else {
        EXIT_OK
    }
}

/// Which limit ended the turn, its value, and the flag that raises it.
pub fn limit_line(a: &AiArgs, what: &str) -> String {
    let d = ddc_ai::Limits::default();
    match what {
        "tokens" => format!(
            "stopped: the token limit per turn ({}) was reached; the work so far is in the plan above; raise it with --max-tokens N, or use --ai-unlimited",
            a.max_tokens.unwrap_or(d.max_turn_tokens)
        ),
        "wall" => format!(
            "stopped: the time limit per turn ({} s) was reached; the work so far is in the plan above; raise it with --max-time-s N, or use --ai-unlimited",
            a.max_time_s.unwrap_or(d.max_wall_s)
        ),
        "cost" => "stopped: the cost limit was reached; raise it with --budget-usd N (this run) or --project-cap-usd N (the project)".to_string(),
        "output" => "stopped: the model's answer kept hitting its output limit; raise it with --max-output N (ddc ai-profile)".to_string(),
        "steps" | "tool_calls" => format!(
            "stopped: the {} limit per turn was reached; the work so far is in the plan above; go on with --auto-continue N, or lift it with --ai-unlimited",
            if what == "steps" { "step" } else { "tool call" }
        ),
        other => format!("stopped: limit '{other}' was reached; narrow the request or ask again to continue"),
    }
}

/// The stop before the request: the numbers and the flag that raises the limit.
pub fn cost_stop_line(s: &ddc_app::ai::cost_guard::Stop) -> String {
    let est = s
        .estimate
        .map(|e| format!(", and a turn like this one costs about {}", money(e)))
        .unwrap_or_default();
    format!(
        "stopped before the request: this project has spent {} of its AI limit of {}{est}; nothing was sent to the provider; raise the limit with --project-cap-usd {} (0 turns it off)",
        money(s.spent),
        money(s.cap),
        money(s.raise_to)
    )
}

pub fn render(a: &AiArgs, r: &Report, lang: &str) -> String {
    let mut t = String::new();
    if let Some(s) = &r.cost_stop {
        t.push_str(&cost_stop_line(s));
        t.push('\n');
        return t;
    }
    for l in estimate_lines(r, a.budget_usd) {
        t.push_str(&l);
        t.push('\n');
    }
    if !r.answer.trim().is_empty() {
        t.push_str(r.answer.trim());
        t.push('\n');
    }
    if !r.items.is_empty() {
        t.push_str(&format!("plan: {} item(s)\n", r.items.len()));
        for i in &r.items {
            t.push_str(&format!("  - {i}\n"));
        }
    }
    for b in headless::issue_lines(r, lang) {
        t.push_str(&format!("blocked: {b}\n"));
    }
    for o in headless::open_run_lines(r, lang) {
        t.push_str(&format!("open: {o}\n"));
    }
    let cost = r
        .cost
        .map(|c| format!(", cost {}", money(c)))
        .unwrap_or_default();
    t.push_str(&format!(
        "tokens: {} in, {} out{cost}\n",
        r.tokens_in, r.tokens_out
    ));
    if r.over_budget {
        t.push_str("stopped: the budget was reached\n");
    }
    if let Some(l) = r.limit {
        t.push_str(&limit_line(a, l));
        t.push('\n');
    }
    for d in &r.drafts {
        t.push_str(&format!("family draft {}\n", d.name));
        for l in &d.diff {
            t.push_str(&format!("  {l}\n"));
        }
        for u in &d.unasked {
            t.push_str(&format!("  not asked for: {u}\n"));
        }
    }
    match (&r.failed, r.changed().then_some(()), &a.out) {
        (Some(e), _, _) => t.push_str(&crate::error_line("ai", &ddc_ai::secret::scrub_known(e))),
        (None, Some(_), Some(out)) => {
            t.push_str(&format!("ok: saved {}\n", out.display()))
        }
        (None, None, _) if r.held_partial => t.push_str(
            "not applied: the plan is incomplete, a limit stopped the run; add --auto-continue N, raise the limit or use --ai-unlimited, or --apply-partial to apply it as it is
",
        ),
        (None, None, _) if !r.items.is_empty() => {
            t.push_str("not applied: add --apply --out <file> to apply\n")
        }
        _ => {}
    }
    t
}

pub fn report_json(a: &AiArgs, r: &Report, code: i32) -> serde_json::Value {
    json!({
        "schema": LOG_SCHEMA, "command": "ai", "exit": code,
        "estimate": {"step_max": r.estimate.step_max,
                     "balance": r.estimate.balance.map(|b| json!({"account": b.account, "key": b.key}))},
        "answer": r.answer, "items": r.items,
        "blocked": headless::issue_lines(r, "en"),
        "open_runs": headless::open_run_lines(r, "en"),
        "tokens_in": r.tokens_in, "tokens_out": r.tokens_out, "cost": r.cost,
        "result": r.result, "undone": r.undone,
        "drafts": r.drafts.iter().map(|d| json!({"name": d.name, "diff": d.diff, "unasked": d.unasked,
            "accepted": d.accepted, "refused": d.refused})).collect::<Vec<_>>(),
        "cost_stop": r.cost_stop.map(|s| json!({"spent": s.spent, "cap": s.cap, "estimate": s.estimate, "raise_to": s.raise_to})),
        "ask_level": r.ask_level.key(), "waits": r.waits,
        "over_budget": r.over_budget, "limit": r.limit, "partial_held": r.held_partial, "applied": r.applied.is_some(),
        "out": r.saved_to.as_ref().or(a.out.as_ref().filter(|_| r.changed())).map(|p| p.to_string_lossy().into_owned()),
        "error": r.failed.as_deref().map(ddc_ai::secret::scrub_known),
    })
}

pub fn run(a: &AiArgs, json_out: bool, quiet: bool) -> (String, i32) {
    let fail = |e: String| -> (String, i32) {
        let e = ddc_ai::secret::scrub_known(&e);
        if json_out {
            (
                json!({"schema": LOG_SCHEMA, "command": "ai", "exit": EXIT_FAILED, "error": e})
                    .to_string(),
                EXIT_FAILED,
            )
        } else {
            (crate::error_line("ai", &e), EXIT_FAILED)
        }
    };
    let profile = match load_profile(&a.profile) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    let store = ddc_ai::secret::default_store();
    let key = match key_for(&profile, std::env::var(KEY_ENV).ok(), &*store) {
        Ok(k) => k,
        Err(e) => return fail(e),
    };
    // naming the connection on the command line is the consent to send there
    let host = match consent_key(&profile.base_url) {
        Ok(h) => h,
        Err(e) => return fail(e.to_string()),
    };
    let guard = EgressGuard {
        local_only: false,
        consented_host: Some(host),
    };
    let provider = match build_provider(&profile, key, guard) {
        Ok(p) => p,
        Err(e) => return fail(e.to_string()),
    };
    progress(
        quiet,
        &format!("asking {} ({})", profile.name, profile.model),
    );
    let req = request(a, profile, provider);
    let r = headless::run_project_cap(
        a.project.as_deref(),
        a.out.as_deref().filter(|_| a.apply || a.accept_family),
        &req,
        headless::Extras { accept_family: a.accept_family, accept_unasked: a.accept_unasked, ask_level: a.ask_level, keep_existing: !a.force },
        a.project_cap_usd,
    );
    let code = exit_of(&r, a.apply);
    if json_out {
        return (report_json(a, &r, code).to_string(), code);
    }
    let lang = std::env::var("LANG").unwrap_or_else(|_| "en".into());
    (render(a, &r, &lang), code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ai::gateway::Balance;
    use ddc_ai::MemoryStore;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_unlimited_flags_reach_the_request_and_a_cut_plan_is_held() {
        let (a, _, _) = parse(&os(&[
            "draw", "--profile", "p", "--ai-unlimited", "--auto-continue", "3", "--apply", "--out", "o.ddc",
        ]))
        .unwrap();
        assert!(a.unlimited && a.auto_continue == 3 && !a.apply_partial);
        let (b, _, _) = parse(&os(&["draw", "--profile", "p", "--apply-partial"])).unwrap();
        assert!(b.apply_partial && !b.unlimited);
        let held = Report { held_partial: true, items: vec!["wall".into()], limit: Some("tool_calls"), ..Report::default() };
        assert_eq!(exit_of(&held, true), EXIT_PARTIAL);
        let text = render(&a, &held, "en");
        assert!(text.contains("not applied: the plan is incomplete"), "{text}");
        assert!(text.contains("--auto-continue"), "{text}");
        assert!(report_json(&a, &held, EXIT_PARTIAL)["partial_held"].as_bool().unwrap());
    }

    #[test]
    fn the_help_of_ai_names_every_limit_and_the_accept_step_needs_an_output() {
        let p = crate::args::parse(&os(&["ai", "--help"])).unwrap();
        let crate::args::Cmd::Usage(t) = p.cmd else {
            panic!("ai --help shows its own help");
        };
        for f in ["--max-tokens", "--max-time-s", "--accept-family", "--accept-unasked"] {
            assert!(t.contains(f) && crate::help().contains(f), "{f}");
        }
        assert!(parse(&os(&["x", "--profile", "p", "--accept-family"])).is_err());
        assert!(parse(&os(&["x", "--profile", "p", "--accept-unasked"])).is_err());
        let (a, _, _) = parse(&os(&["x", "--profile", "p", "--accept-family", "--out", "o.ddc"])).unwrap();
        assert!(a.accept_family && !a.accept_unasked && !a.apply);
    }

    #[test]
    fn the_ask_level_flag_reaches_the_run_and_a_wrong_value_is_refused() {
        use ddc_app::ai::ask_level::AskLevel;
        let (a, _, _) = parse(&os(&["draw", "--profile", "p"])).unwrap();
        assert_eq!(a.ask_level, None);
        for (v, l) in [("just_do", AskLevel::JustDo), ("balanced", AskLevel::Balanced), ("ask-more", AskLevel::AskMore)] {
            let (a, _, _) = parse(&os(&["draw", "--profile", "p", "--ask-level", v])).unwrap();
            assert_eq!(a.ask_level, Some(l), "{v}");
        }
        let e = parse(&os(&["draw", "--profile", "p", "--ask-level", "often"])).unwrap_err();
        assert!(e.contains("just_do"), "{e}");
        assert!(parse(&os(&["draw", "--profile", "p", "--ask-level"])).is_err());
        let r = Report { ask_level: AskLevel::JustDo, waits: Some(false), ..Report::default() };
        let j = report_json(&a, &r, EXIT_OK);
        assert_eq!((j["ask_level"].as_str(), j["waits"].as_bool()), (Some("just_do"), Some(false)));
        let p = crate::args::parse(&os(&["ai", "--help"])).unwrap();
        let crate::args::Cmd::Usage(t) = p.cmd else {
            panic!("ai --help shows its own help");
        };
        assert!(t.contains("--ask-level") && crate::help().contains("--ask-level"));
    }

    #[test]
    fn parse_takes_the_request_and_guards_the_input() {
        let (a, json, _) = parse(&os(&[
            "draw",
            "a wall",
            "--profile",
            "p.json",
            "--project",
            "in.ddc",
            "--out",
            "o.ddc",
            "--apply",
            "--budget-usd",
            "0.5",
            "--json",
        ]))
        .unwrap();
        assert_eq!(a.prompt, "draw a wall");
        assert_eq!((a.apply, a.budget_usd, json), (true, Some(0.5), true));
        assert!(
            parse(&os(&["x", "--profile", "p", "--apply"])).is_err(),
            "apply needs out"
        );
        assert!(parse(&os(&[
            "x",
            "--profile",
            "p",
            "--project",
            "a.ddc",
            "--out",
            "a.ddc"
        ]))
        .is_err());
        assert!(
            parse(&os(&["--profile", "p"])).is_err(),
            "a request is needed"
        );
        assert!(parse(&os(&["x"])).is_err(), "a profile is needed");
        assert!(parse(&os(&["x", "--profile", "p", "--budget-usd", "-1"])).is_err());
    }

    #[test]
    fn the_key_comes_from_the_environment_then_the_store() {
        let mut p = ddc_ai::fake::profile();
        let store = MemoryStore::new();
        assert_eq!(
            key_for(&p, None, &store).unwrap(),
            None,
            "no key for a keyless connection"
        );
        p.auth = AuthKind::Bearer;
        assert!(key_for(&p, None, &store).unwrap_err().contains(KEY_ENV));
        ddc_ai::SecretStore::set(&store, &p.id, Secret::new("stored")).unwrap();
        assert_eq!(
            key_for(&p, None, &store).unwrap(),
            Some(Secret::new("stored"))
        );
        assert_eq!(
            key_for(&p, Some("env".into()), &store).unwrap(),
            Some(Secret::new("env"))
        );
    }

    #[test]
    fn turn_limits_parse_and_a_stop_names_the_limit() {
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        let (a, _, _) = parse(&os(&["x", "--profile", "p", "--max-tokens", "900000", "--max-time-s", "1800"])).unwrap();
        assert_eq!((a.max_tokens, a.max_time_s), (Some(900_000), Some(1800)));
        assert!(parse(&os(&["x", "--profile", "p", "--max-tokens", "0"])).is_err());
        let mut r = Report::default();
        r.limit = Some("tokens");
        let t = render(&a, &r, "en");
        assert!(t.contains("900000") && t.contains("--max-tokens"), "{t}");
        assert_eq!(exit_of(&r, false), EXIT_PARTIAL);
        r.limit = Some("wall");
        assert!(render(&AiArgs::default(), &r, "en").contains("600 s"));
    }

    #[test]
    fn a_run_left_unconnected_is_in_the_text_and_the_json() {
        use ddc_app::ai::validate::{IssueLevel, PlanIssue};
        let mut r = Report::default();
        r.open_runs = vec![PlanIssue { level: IssueLevel::Warn, item: None, el: None, text_key: "ai.issue.torn_gone", args: vec!["7".into(), "Level 2".into(), "Outlet #9".into()], names: vec![] }];
        let line = &headless::open_run_lines(&r, "en")[0];
        assert!(line.contains('7') && line.contains("Level 2") && line.contains("Outlet #9"), "{line}");
        assert!(render(&AiArgs::default(), &r, "en").contains(&format!("open: {line}")));
        assert_eq!(report_json(&AiArgs::default(), &r, 0)["open_runs"][0], line.as_str());
    }

    #[test]
    fn estimate_and_balance_are_said_before_the_plan() {
        let mut r = Report::default();
        r.estimate.step_max = Some(0.25);
        r.estimate.balance = Some(Balance {
            account: Some(3.0),
            key: Some(0.5),
        });
        let lines = estimate_lines(&r, Some(1.0));
        assert!(lines[0].contains("0.25"));
        assert!(
            lines.iter().any(|l| l.contains("3.00")) && lines.iter().any(|l| l.contains("0.50"))
        );
        assert!(
            lines.iter().any(|l| l.starts_with("note:")),
            "a budget over the balance is said"
        );
        r.items = vec!["Wall".into()];
        let a = AiArgs {
            prompt: "x".into(),
            ..AiArgs::default()
        };
        let t = render(&a, &r, "en");
        assert!(t.find("0.25").unwrap() < t.find("plan:").unwrap(), "{t}");
        assert!(t.contains("not applied"));
        assert_eq!(exit_of(&r, false), EXIT_OK);
        assert_eq!(exit_of(&r, true), EXIT_PARTIAL);
        r.failed = Some("account balance used up: x".into());
        assert_eq!(exit_of(&r, false), EXIT_FAILED);
    }

    #[test]
    fn the_project_cap_flag_parses_and_the_stop_has_its_own_exit_code() {
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        let (a, _, _) = parse(&os(&["x", "--profile", "p", "--project-cap-usd", "7.5"])).unwrap();
        assert_eq!(a.project_cap_usd, Some(7.5));
        let (z, _, _) = parse(&os(&["x", "--profile", "p", "--project-cap-usd", "0"])).unwrap();
        assert_eq!(z.project_cap_usd, Some(0.0), "zero turns the limit off");
        assert!(parse(&os(&["x", "--profile", "p", "--project-cap-usd", "-1"])).is_err());
        assert!(USAGE.contains("--project-cap-usd"));
        let r = Report {
            cost_stop: Some(ddc_app::ai::cost_guard::Stop { spent: 5.5, cap: 5.0, estimate: Some(0.8), raise_to: 10.0 }),
            ..Report::default()
        };
        assert_eq!(exit_of(&r, false), crate::EXIT_COST_LIMIT);
        assert_eq!(exit_of(&r, true), crate::EXIT_COST_LIMIT);
        assert_ne!(crate::EXIT_COST_LIMIT, EXIT_FAILED);
        let t = render(&a, &r, "en");
        assert!(t.contains("5.50") && t.contains("5.00") && t.contains("0.80") && t.contains("--project-cap-usd 10.00"), "{t}");
        assert!(t.contains("nothing was sent"), "{t}");
        assert_eq!(report_json(&a, &r, 3)["cost_stop"]["raise_to"], 10.0);
        let diverted = Report { saved_to: Some("out.new-1.ddc".into()), ..Report::default() };
        assert_eq!(report_json(&a, &diverted, 1)["out"], "out.new-1.ddc");
    }

    #[test]
    fn a_project_at_its_limit_is_not_asked_and_a_raised_cap_on_the_command_line_asks() {
        use ddc_ai::fake::{Script, ScriptedProvider};
        use ddc_app::ai::ui::connect::{PROJECT_COST_KEY, SPENT_KEY};
        let dir = std::env::temp_dir().join(format!("ddc-ai-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.ddc");
        let mut ed = ddc_app::editor::Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        ed.model.set_ai_policy(PROJECT_COST_KEY, "2").unwrap();
        ed.model.set_ai_policy(SPENT_KEY, "2.5").unwrap();
        ed.save_project_as(&file).unwrap();
        let mut a = AiArgs { prompt: "draw a wall".into(), project: Some(file.clone()), profile: "p".into(), ..AiArgs::default() };
        let first = ScriptedProvider::new(vec![vec![Script::Text("ok".into())]]);
        let r = headless::run_project_with(
            a.project.as_deref(),
            None,
            &request(&a, ddc_ai::fake::profile(), first.clone()),
            headless::Extras::default(),
        );
        assert!(first.requests().is_empty(), "nothing is asked of the provider");
        assert_eq!(exit_of(&r, false), crate::EXIT_COST_LIMIT);
        let t = render(&a, &r, "en");
        assert!(t.contains("2.50") && t.contains("2.00") && t.contains("--project-cap-usd 4.00"), "{t}");
        // the flag raises the project's limit for this run
        a.project_cap_usd = Some(10.0);
        let second = ScriptedProvider::new(vec![vec![Script::Text("ok".into())]]);
        let r = headless::run_project_cap(
            a.project.as_deref(),
            None,
            &request(&a, ddc_ai::fake::profile(), second.clone()),
            headless::Extras::default(),
            a.project_cap_usd,
        );
        assert!(r.cost_stop.is_none(), "{r:?}");
        assert!(!second.requests().is_empty(), "the raised cap lets the run ask");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
