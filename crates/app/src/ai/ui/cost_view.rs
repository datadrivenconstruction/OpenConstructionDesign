// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tokens, money and time of the assistant as the editor shows them: the display level, the
//! live usage text, the costliest step of a request, and the project's journal of turns with
//! its CSV and JSON export.

use ddc_ai::{StepRecord, Usage, UsageTotals};
use ddc_model::Model;
use ddc_ui::Catalog;

/// Project policy key of the display level.
pub const POLICY_KEY: &str = "ai.show_cost";

/// How much of the cost and time the panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Off,
    Brief,
    Detailed,
}

impl Detail {
    pub const ALL: [Detail; 3] = [Detail::Off, Detail::Brief, Detail::Detailed];

    /// An unset or unknown value is the default: brief.
    pub fn parse(v: Option<&str>) -> Detail {
        match v.map(str::trim) {
            Some("off") => Detail::Off,
            Some("detailed") => Detail::Detailed,
            _ => Detail::Brief,
        }
    }

    pub fn value(self) -> &'static str {
        match self {
            Detail::Off => "off",
            Detail::Brief => "brief",
            Detail::Detailed => "detailed",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Detail::Off => "ai.cost.show.off",
            Detail::Brief => "ai.cost.show.brief",
            Detail::Detailed => "ai.cost.show.detailed",
        }
    }
}

pub fn detail_of(m: &Model) -> Detail {
    Detail::parse(m.ai_policy(POLICY_KEY).ok().flatten().as_deref())
}

/// The usage text and whether the server's price and the estimate disagree by more than a tenth.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageText {
    pub text: String,
    pub diverges: bool,
}

/// What the live row adds: seconds since the request began and the writing speed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    pub secs: Option<u64>,
    pub rate: Option<u64>,
    pub step: Option<u32>,
}

fn tokens(cat: &Catalog, n: u64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    format!("{}k", crate::units::fmt_num_lang(n as f64 / 1000.0, 1, cat.lang))
}

thread_local! {
    static CURRENCY: std::cell::RefCell<String> =
        std::cell::RefCell::new(super::connect::DEFAULT_CURRENCY.to_string());
}

/// The currency of the active connection's prices, set by the panel each frame.
pub fn set_currency(code: &str) {
    CURRENCY.with(|c| {
        if *c.borrow() != code {
            *c.borrow_mut() = code.to_string();
        }
    });
}

/// An amount with the currency of the prices it was computed from.
pub(super) fn money(cat: &Catalog, v: f64) -> String {
    in_currency(cat, &crate::units::fmt_num_lang(v, 2, cat.lang))
}

/// An amount or a range of amounts, with the currency named once.
fn in_currency(cat: &Catalog, amount: &str) -> String {
    CURRENCY.with(|c| cat.tf("ai.money", &[("amount", amount), ("currency", c.borrow().as_str())]))
}

/// Brief: tokens and one price (the charged one when the server reported it). Detailed: tokens
/// in, out and cached, the estimate and the charged price apart, time, speed and step number.
/// The server's charge and the estimate differ by more than a tenth and at least half a cent.
pub fn diverges(charged: Option<f64>, estimate: Option<f64>) -> bool {
    match (charged, estimate) {
        (Some(c), Some(e)) => (c - e).abs() > 0.1 * c.max(e) && (c - e).abs() >= 0.005,
        _ => false,
    }
}

pub fn usage_text(cat: &Catalog, detail: Detail, u: &UsageTotals, live: Live) -> Option<UsageText> {
    let s = &u.session;
    if detail == Detail::Off || s.total() == 0 {
        return None;
    }
    let charged = s.charged();
    let cost = u.cost.filter(|_| !u.estimated && !u.unpriced);
    let diverges = diverges(charged, cost);
    let fmt_t = |n: u64| tokens(cat, n);
    let mut parts: Vec<String> = Vec::new();
    if detail == Detail::Brief {
        let about = if u.estimated { "\u{2248} " } else { "" };
        parts.push(format!("{about}{}", cat.tf("ai.usage.tokens", &[("n", &fmt_t(s.total()))])));
        match (charged, cost) {
            (Some(c), _) => parts.push(cat.tf("ai.cost.charged", &[("cost", &money(cat, c))])),
            (None, Some(e)) => parts.push(cat.tf("ai.usage.cost", &[("cost", &money(cat, e))])),
            _ => {}
        }
        if u.unpriced && charged.is_none() {
            parts.push(cat.t("ai.cost.no_price"));
        }
        if let Some(secs) = live.secs {
            parts.push(cat.tf("ai.stream.secs", &[("n", &secs.to_string())]));
        }
    } else {
        parts.push(cat.tf(
            "ai.cost.tokens_split",
            &[
                ("in", &fmt_t(s.input_tokens)),
                ("out", &fmt_t(s.output_tokens)),
                ("cache", &fmt_t(s.cache_read_tokens)),
            ],
        ));
        if let Some(e) = cost {
            parts.push(cat.tf("ai.usage.cost", &[("cost", &money(cat, e))]));
        }
        if let Some(c) = charged {
            parts.push(cat.tf("ai.cost.charged", &[("cost", &money(cat, c))]));
        }
        if let Some(secs) = live.secs {
            parts.push(cat.tf("ai.stream.secs", &[("n", &secs.to_string())]));
        }
        if let Some(r) = live.rate {
            parts.push(cat.tf("ai.stream.rate", &[("n", &r.to_string())]));
        }
        if let Some(n) = live.step {
            parts.push(cat.tf("ai.cost.step_no", &[("n", &n.to_string())]));
        }
    }
    Some(UsageText { text: parts.join(" \u{b7} "), diverges })
}

/// A step's money: the server's charge when it reported one, else the estimate at its prices.
fn step_money(s: &StepRecord) -> Option<f64> {
    s.charged.or(s.cost)
}

/// The turn's meter: the tokens the provider reported, in, out and read from its cache (where it
/// tells), and the money of the steps so far. It grows with every reported step.
pub fn meter(cat: &Catalog, turn: &Usage, steps: &[StepRecord]) -> Option<String> {
    if turn.total() == 0 {
        return None;
    }
    let t = |n: u64| tokens(cat, n);
    let mut parts =
        vec![cat.tf("ai_meter.tokens", &[("in", &t(turn.input_tokens)), ("out", &t(turn.output_tokens))])];
    if turn.cache_read_tokens > 0 {
        parts.push(cat.tf("ai_meter.cache", &[("n", &t(turn.cache_read_tokens))]));
    }
    // one step without a price and the turn has no sum, only tokens
    let cost = steps.iter().map(step_money).collect::<Option<Vec<f64>>>().filter(|c| !c.is_empty()).map(|c| c.iter().sum::<f64>());
    if let Some(c) = cost {
        parts.push(cat.tf("ai_meter.cost", &[("cost", &money(cat, c))]));
    }
    Some(parts.join(" \u{b7} "))
}

/// The whole chat's tokens and money, once it holds more than the turn shown beside it.
pub fn chat_total(cat: &Catalog, u: &UsageTotals) -> Option<String> {
    let s = &u.session;
    if s.total() <= u.turn.total() {
        return None;
    }
    let mut text = cat.tf("ai.cost.chat_total", &[("n", &tokens(cat, s.total()))]);
    let money_of = s.charged().or(u.cost.filter(|_| !u.estimated && !u.unpriced));
    if let Some(c) = money_of {
        text = format!("{text} \u{b7} {}", money(cat, c));
    } else if u.unpriced {
        text = format!("{text} \u{b7} {}", cat.t("ai.cost.no_price"));
    }
    Some(text)
}

/// One line per step of the turn: what the meter adds up.
pub fn meter_tip(cat: &Catalog, steps: &[StepRecord]) -> String {
    let t = |n: u64| tokens(cat, n);
    steps
        .iter()
        .map(|s| {
            let cost = step_money(s).map(|c| money(cat, c)).unwrap_or_else(|| cat.t("ai.cost.no_price"));
            cat.tf(
                "ai_meter.step",
                &[
                    ("n", &s.n.to_string()),
                    ("model", &s.model),
                    ("in", &t(s.tokens_in)),
                    ("out", &t(s.tokens_out)),
                    ("cache", &t(s.tokens_cached)),
                    ("cost", &cost),
                    ("tools", &s.tools.join(", ")),
                ],
            )
            .trim_end_matches([' ', ':', '\u{b7}'])
            .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the project's money cap leaves, and whether one step at most could pass it.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitView {
    pub text: String,
    pub over: bool,
}

/// `step_max`: the costliest step at the connection's price table, known before the run.
/// `spent`: the project's spending so far, the running turn included. No cap, nothing to say.
pub fn limit_view(cat: &Catalog, step_max: Option<f64>, cap: Option<f64>, spent: f64) -> Option<LimitView> {
    let cap = cap?;
    let left = (cap - spent).max(0.0);
    let over = step_max.is_some_and(|s| s > left);
    let text = match step_max.filter(|_| over) {
        Some(s) => cat.tf("ai_meter.over", &[("step", &money(cat, s)), ("left", &money(cat, left))]),
        None => cat.tf("ai_meter.left", &[("left", &money(cat, left)), ("cap", &money(cat, cap))]),
    };
    Some(LimitView { text, over })
}

/// The display level as a three-way choice; a pick is stored in the project at once.
pub fn picker(ui: &mut egui::Ui, th: &ddc_ui::Theme, cat: &Catalog, m: &Model) {
    let now = detail_of(m);
    ui.horizontal(|ui| {
        ui.label(cat.t("ai.cost.show")).on_hover_text(cat.t("ai.cost.show_tip"));
        let names: Vec<String> = Detail::ALL.iter().map(|d| cat.t(d.label_key())).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let sel = Detail::ALL.iter().position(|d| *d == now).unwrap_or(1);
        if let Some(i) = ddc_ui::widgets::segmented(ui, th, &refs, sel) {
            if i != sel {
                let _ = m.set_ai_policy(POLICY_KEY, Detail::ALL[i].value());
            }
        }
    });
}

/// The plan card's total: what the request that made the plan took, and per element.
pub fn plan_total_line(cat: &Catalog, j: &ddc_ai::TaskJournal, elements: usize) -> Option<String> {
    let t = j.totals();
    if t.steps == 0 {
        return None;
    }
    let mut parts = vec![cat.tf("ai.cost.plan_tokens", &[("n", &tokens(cat, t.tokens_in + t.tokens_out))])];
    if let Some(c) = t.cost {
        parts.push(cat.tf("ai.cost.plan_cost", &[("cost", &money(cat, c))]));
    }
    if let Some(c) = t.charged {
        parts.push(cat.tf("ai.cost.charged", &[("cost", &money(cat, c))]));
    }
    let secs = t.ms / 1000;
    parts.push(if secs >= 60 {
        cat.tf("ai.cost.plan_time", &[("m", &(secs / 60).to_string()), ("s", &(secs % 60).to_string())])
    } else {
        cat.tf("ai.stream.secs", &[("n", &secs.to_string())])
    });
    if elements > 0 {
        parts.push(cat.tf("ai.cost.plan_elements", &[("n", &elements.to_string())]));
        if let Some(c) = t.charged.or(t.cost).filter(|c| *c > 0.0) {
            let each = crate::units::fmt_num_lang(c / elements as f64, 4, cat.lang);
            parts.push(cat.tf("ai.cost.plan_each", &[("cost", &each)]));
        }
    }
    Some(parts.join(" \u{b7} "))
}

/// The costliest step of a request: by the server's charge, else the estimate, else tokens. A single
/// step has nothing to be compared with.
pub fn costliest(steps: &[StepRecord]) -> Option<usize> {
    if steps.len() < 2 {
        return None;
    }
    let key = |s: &StepRecord| (s.charged.or(s.cost).unwrap_or(0.0), s.tokens_in + s.tokens_out);
    steps
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            let (x, y) = (key(a), key(b));
            x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal).then(x.1.cmp(&y.1))
        })
        .map(|(i, _)| i)
}

/// One finished or running turn of the project, from the assistant log.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnRow {
    /// Unix seconds.
    pub ts: i64,
    pub model: String,
    pub tok_in: u64,
    pub tok_out: u64,
    pub cost: Option<f64>,
    pub status: String,
    /// How long the turn ran, when the log kept it.
    pub ms: Option<u64>,
}

/// Every turn the project's log still holds, oldest first.
pub fn turn_rows(m: &Model) -> Vec<TurnRow> {
    let mut out = Vec::new();
    let mut after = 0;
    while let Ok(page) = m.audit_list(after, 500) {
        let Some(last) = page.last().map(|r| r.0) else {
            break;
        };
        after = last;
        out.extend(page.into_iter().filter(|(_, _, e)| e.event == "turn").map(|(_, ts, e)| TurnRow {
            ts,
            model: e.model.unwrap_or_default(),
            tok_in: e.tok_in,
            tok_out: e.tok_out,
            cost: e.cost,
            ms: e.plan.as_deref().and_then(|p| p.strip_prefix("ms=")).and_then(|n| n.parse().ok()),
            status: e.status,
        }));
    }
    out
}

/// What a turn of this project usually takes: the middle half of the finished ones (all of
/// them when there are few), so one odd turn does not set the range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanEstimate {
    pub cost: Option<(f64, f64)>,
    pub secs: Option<(u64, u64)>,
    pub turns: usize,
}

fn middle<T: Copy + PartialOrd>(mut v: Vec<T>) -> Option<(T, T)> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    Some(if n >= 4 { (v[n / 4], v[(3 * n) / 4]) } else { (v[0], v[n - 1]) })
}

/// From at least two earlier turns that ended normally or at a limit; nothing to say otherwise.
pub fn plan_estimate(rows: &[TurnRow]) -> Option<PlanEstimate> {
    let done: Vec<&TurnRow> = rows
        .iter()
        .filter(|r| (r.status == "ok" || r.status == "limit") && r.tok_in + r.tok_out > 0)
        .collect();
    if done.len() < 2 {
        return None;
    }
    let cost = middle(done.iter().filter_map(|r| r.cost).filter(|c| *c > 0.0).collect());
    let secs = middle(done.iter().filter_map(|r| r.ms).map(|m| m / 1000).collect());
    (cost.is_some() || secs.is_some()).then_some(PlanEstimate { cost, secs, turns: done.len() })
}

fn duration(cat: &Catalog, secs: u64) -> String {
    if secs >= 60 {
        cat.tf("ai.cost.plan_time", &[("m", &(secs / 60).to_string()), ("s", &(secs % 60).to_string())])
    } else {
        cat.tf("ai.stream.secs", &[("n", &secs.to_string())])
    }
}

fn range(cat: &Catalog, a: String, b: String) -> String {
    if a == b {
        a
    } else {
        cat.tf("ai.cost.range", &[("a", &a), ("b", &b)])
    }
}

/// The line shown before a long request: money and time of the project's usual turn.
pub fn estimate_text(cat: &Catalog, e: &PlanEstimate) -> String {
    let mut parts = Vec::new();
    if let Some((a, b)) = e.cost {
        let num = |v: f64| crate::units::fmt_num_lang(v, 2, cat.lang);
        let r = in_currency(cat, &range(cat, num(a), num(b)));
        parts.push(cat.tf("ai.cost.plan_cost", &[("cost", &r)]));
    }
    if let Some((a, b)) = e.secs {
        parts.push(range(cat, duration(cat, a), duration(cat, b)));
    }
    cat.tf("ai.cost.estimate", &[("what", &parts.join(" \u{b7} ")), ("n", &e.turns.to_string())])
}

/// Tokens and money over `rows`; the money is `None` when no row has a price.
pub fn totals(rows: &[TurnRow]) -> (u64, Option<f64>) {
    let tokens = rows.iter().map(|r| r.tok_in + r.tok_out).sum();
    let cost = rows.iter().filter_map(|r| r.cost).fold(None, |a: Option<f64>, c| Some(a.unwrap_or(0.0) + c));
    (tokens, cost)
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Header and one line per turn; a price that is unknown is an empty cell, not zero.
pub fn rows_csv(rows: &[TurnRow]) -> String {
    let mut out = String::from("time_unix,model,tokens_in,tokens_out,cost,status,seconds\n");
    for r in rows {
        let cost = r.cost.map(|c| format!("{c:.6}")).unwrap_or_default();
        out.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            r.ts,
            csv_cell(&r.model),
            r.tok_in,
            r.tok_out,
            cost,
            csv_cell(&r.status),
            r.ms.map(|m| (m / 1000).to_string()).unwrap_or_default()
        ));
    }
    out
}

pub fn rows_json(rows: &[TurnRow]) -> String {
    let turns: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "time_unix": r.ts, "model": r.model, "tokens_in": r.tok_in,
                "tokens_out": r.tok_out, "cost": r.cost, "status": r.status,
                "seconds": r.ms.map(|m| m / 1000),
            })
        })
        .collect();
    let (tokens, cost) = totals(rows);
    serde_json::to_string_pretty(&serde_json::json!({
        "version": 1, "turns": turns, "totals": { "tokens": tokens, "cost": cost },
    }))
    .unwrap_or_default()
}

/// Saves the project's turns as CSV or JSON, by the extension the person picks. `Ok(false)`:
/// the dialog was closed.
pub fn export_turns(app: &crate::shell::EditorApp) -> Result<bool, String> {
    let rows = turn_rows(&app.ed.model);
    let Some(path) = crate::file_pick::Dlg::new()
        .add_filter("CSV", &["csv"])
        .add_filter("JSON", &["json"])
        .set_file_name(format!("{}.csv", app.sh.cat.t("ai.cost.file")))
        .save_file()
    else {
        return Ok(false);
    };
    let json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let text = if json { rows_json(&rows) } else { rows_csv(&rows) };
    ddc_io::fsutil::replace_durably_bytes(&path, text.as_ref())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ai::{StepRole, Usage};
    use ddc_ui::Lang;

    /// M3: the cost estimate names its currency: the connection's, US dollars when none is set.
    #[test]
    fn the_cost_estimate_names_its_currency() {
        use super::super::{chat::usage_line, connect};
        for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar] {
            let cat = Catalog::new(lang);
            set_currency(connect::DEFAULT_CURRENCY);
            let line = usage_line(&cat, 1200, Some(0.5));
            assert!(line.contains("USD"), "{lang:?}: {line}");
            assert!(line.contains(&crate::units::fmt_num_lang(0.5, 2, lang)), "{lang:?}: {line}");
            set_currency("EUR");
            let line = usage_line(&cat, 1200, Some(0.5));
            assert!(line.contains("EUR") && !line.contains("USD"), "{lang:?}: {line}");
            assert!(money(&cat, 1.5).contains("EUR"), "{lang:?}");
        }
        set_currency(connect::DEFAULT_CURRENCY);
        assert_eq!(connect::currency_code(" eur "), Some("EUR".to_string()));
        for bad in ["EURO", "\u{20ac}", "12$", "E U", "US"] {
            assert_eq!(connect::currency_code(bad), None, "{bad}");
            assert_eq!(connect::currency_err(bad), Some("ai.currency.bad"), "{bad}");
        }
        assert_eq!(connect::currency_err(" "), None, "empty is the default");
        let mut list = vec![];
        connect::set_currency_of(&mut list, "p1", Some("CHF".to_string()));
        connect::set_currency_of(&mut list, "p2", Some("USD".to_string()));
        assert_eq!(connect::parse_currencies(&connect::currencies_text(&list)), list);
        assert_eq!(connect::currency_for(&list, "p1"), "CHF");
        assert_eq!(connect::currency_for(&list, "p2"), "USD");
        connect::set_currency_of(&mut list, "p1", None);
        assert!(list.is_empty());
    }

    fn step(n: u32, cost: Option<f64>, tin: u64) -> StepRecord {
        StepRecord {
            n,
            role: StepRole::Planner,
            model: "m".into(),
            tokens_in: tin,
            tokens_cached: 0,
            tokens_out: 10,
            cost,
            charged: None,
            ms: 1,
            tools: vec![],
            loaded: 0,
            fixed: 0,
        }
    }

    fn totals_of(charged: Option<u64>, est: Option<f64>) -> UsageTotals {
        let session = Usage {
            input_tokens: 90_000,
            output_tokens: 1_300,
            cache_read_tokens: 60_000,
            charged_micros: charged,
            ..Usage::default()
        };
        UsageTotals { session, turn: session, cost: est, estimated: false, unpriced: false }
    }

    #[test]
    fn the_level_defaults_to_brief_and_off_hides_everything() {
        assert_eq!(Detail::parse(None), Detail::Brief);
        assert_eq!(Detail::parse(Some("junk")), Detail::Brief);
        for d in Detail::ALL {
            assert_eq!(Detail::parse(Some(d.value())), d);
        }
        let cat = Catalog::new(Lang::En);
        assert_eq!(usage_text(&cat, Detail::Off, &totals_of(None, Some(1.0)), Live::default()), None);
    }

    #[test]
    fn brief_prefers_the_charged_price_and_detailed_shows_both() {
        let cat = Catalog::new(Lang::En);
        let u = totals_of(Some(380_000), Some(0.9));
        let b = usage_text(&cat, Detail::Brief, &u, Live::default()).unwrap();
        assert!(b.text.contains("0.38") && !b.text.contains("0.9"), "{}", b.text);
        assert!(b.diverges, "a price far from the estimate is flagged");
        let d = usage_text(
            &cat,
            Detail::Detailed,
            &u,
            Live { secs: Some(12), rate: Some(40), step: Some(3) },
        )
        .unwrap();
        for want in ["0.38", "0.9", "40", "12", "3"] {
            assert!(d.text.contains(want), "{want} in {}", d.text);
        }
        let near = usage_text(&cat, Detail::Brief, &totals_of(Some(100_000), Some(0.104)), Live::default()).unwrap();
        assert!(!near.diverges);
        let none = usage_text(&cat, Detail::Brief, &totals_of(None, None), Live::default()).unwrap();
        assert!(none.text.starts_with("tokens: "));
    }

    fn rec(n: u32, i: u64, c: u64, o: u64, cost: Option<f64>, charged: Option<f64>) -> StepRecord {
        StepRecord {
            n,
            role: StepRole::Executor,
            model: "m".into(),
            tokens_in: i,
            tokens_cached: c,
            tokens_out: o,
            cost,
            charged,
            ms: 10,
            tools: vec!["create_walls".into()],
            loaded: 0,
            fixed: 0,
        }
    }

    #[test]
    fn the_meter_shows_reported_tokens_and_the_steps_money() {
        let cat = Catalog::new(Lang::En);
        assert_eq!(meter(&cat, &Usage::default(), &[]), None, "nothing reported, no meter");
        let steps = [rec(1, 12_000, 9_000, 800, Some(0.05), Some(0.04)), rec(2, 3_000, 0, 200, Some(0.01), None)];
        let turn = Usage { input_tokens: 15_400, output_tokens: 1_500, cache_read_tokens: 9_200, ..Usage::default() };
        let m = meter(&cat, &turn, &steps).unwrap();
        assert!(m.contains("15.4k") && m.contains("1.5k") && m.contains("9.2k"), "{m}");
        assert!(m.contains("0.05"), "charge 0.04 plus estimate 0.01: {m}");
        let no_cache = Usage { cache_read_tokens: 0, ..turn };
        let plain = meter(&cat, &no_cache, &[]).unwrap();
        assert!(!plain.contains("9.2k") && !plain.contains("0.0"), "no cache, no price: {plain}");
        let holed = [rec(1, 12_000, 0, 800, Some(0.05), None), rec(2, 3_000, 0, 200, None, None)];
        let part = meter(&cat, &no_cache, &holed).unwrap();
        assert!(!part.contains("0.05"), "a step without a price: tokens only, got {part}");
        let tip = meter_tip(&cat, &steps);
        assert_eq!(tip.lines().count(), 2);
        assert!(tip.contains("create_walls") && tip.contains("0.04"), "{tip}");
        for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
            let c = Catalog::new(lang);
            for k in ["ai_meter.tokens", "ai_meter.cache", "ai_meter.cost", "ai_meter.step", "ai_meter.left", "ai_meter.over"] {
                assert_ne!(c.t_in(lang, k), k, "{k} in {lang:?}");
            }
        }
    }

    #[test]
    fn the_cap_is_weighed_against_the_costliest_step_before_a_run() {
        let cat = Catalog::new(Lang::En);
        assert_eq!(limit_view(&cat, Some(1.0), None, 5.0), None, "no cap");
        let ok = limit_view(&cat, Some(0.5), Some(10.0), 4.0).unwrap();
        assert!(!ok.over && ok.text.contains('6') && ok.text.contains("10"), "{}", ok.text);
        let over = limit_view(&cat, Some(0.5), Some(10.0), 9.8).unwrap();
        assert!(over.over && over.text.contains("0.5") && over.text.contains("0.2"), "{}", over.text);
        let spent = limit_view(&cat, None, Some(3.0), 7.0).unwrap();
        assert!(!spent.over && spent.text.contains('0'), "{}", spent.text);
    }

    #[test]
    fn the_plan_total_names_tokens_money_time_and_elements() {
        let cat = Catalog::new(Lang::En);
        let mut j = ddc_ai::TaskJournal::new("t");
        assert_eq!(plan_total_line(&cat, &j, 5), None);
        let mut a = step(1, Some(1.5), 1000);
        a.ms = 125_000;
        j.steps.push(a);
        let line = plan_total_line(&cat, &j, 3).unwrap();
        for want in ["1.0k", "1.5", "2 min 5 s", "3 elements", "0.5"] {
            assert!(line.contains(want), "{want} in {line}");
        }
        assert!(!plan_total_line(&cat, &j, 0).unwrap().contains("per element"));
    }

    #[test]
    fn the_costliest_step_is_found_by_price_then_tokens() {
        assert_eq!(costliest(&[step(1, Some(1.0), 5)]), None);
        let s = [step(1, Some(0.1), 5), step(2, Some(0.9), 5), step(3, Some(0.2), 5)];
        assert_eq!(costliest(&s), Some(1));
        let s = [step(1, None, 5), step(2, None, 900), step(3, None, 7)];
        assert_eq!(costliest(&s), Some(1));
    }

    #[test]
    fn the_project_journal_exports_csv_and_json() {
        let rows = vec![
            TurnRow { ts: 10, model: "a, b".into(), tok_in: 100, tok_out: 5, cost: Some(0.25), status: "ok".into(), ms: Some(61_500) },
            TurnRow { ts: 20, model: "m".into(), tok_in: 1, tok_out: 1, cost: None, status: "limit".into(), ms: None },
        ];
        let csv = rows_csv(&rows);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[1], "10,\"a, b\",100,5,0.250000,ok,61");
        assert_eq!(lines[2], "20,m,1,1,,limit,");
        let v: serde_json::Value = serde_json::from_str(&rows_json(&rows)).unwrap();
        assert_eq!(v["totals"]["tokens"], 107);
        assert_eq!(v["totals"]["cost"], 0.25);
        assert!(v["turns"][1]["cost"].is_null());
    }

    #[test]
    fn the_estimate_is_the_middle_of_earlier_turns() {
        let cat = Catalog::new(Lang::En);
        let row = |cost: f64, ms: u64, status: &str| TurnRow {
            ts: 0,
            model: String::new(),
            tok_in: 10,
            tok_out: 5,
            cost: Some(cost),
            status: status.into(),
            ms: Some(ms),
        };
        assert_eq!(plan_estimate(&[row(1.0, 1000, "ok")]), None, "one turn is no basis");
        let rows: Vec<TurnRow> = [(0.1, 10_000), (1.0, 60_000), (2.0, 120_000), (3.0, 130_000), (90.0, 900_000)]
            .iter()
            .map(|(c, m)| row(*c, *m, "ok"))
            .chain([row(50.0, 1, "failed")])
            .collect();
        let e = plan_estimate(&rows).unwrap();
        assert_eq!((e.turns, e.cost, e.secs), (5, Some((1.0, 3.0)), Some((60, 130))));
        let t = estimate_text(&cat, &e);
        for want in ["1.00 to 3.00", "1 min 0 s to 2 min 10 s", "5"] {
            assert!(t.contains(want), "{want} in {t}");
        }
        let few = plan_estimate(&[row(2.0, 5000, "ok"), row(2.0, 5000, "limit")]).unwrap();
        assert!(!estimate_text(&cat, &few).contains(" to "), "equal ends read as one value");
    }

    #[test]
    fn turns_come_from_the_assistant_log() {
        let m = Model::open(":memory:").unwrap();
        let mk = |event: &str, tin: u64, cost: Option<f64>| ddc_model::AuditEntry {
            actor: "user".into(),
            event: event.into(),
            model: Some("x/y".into()),
            tok_in: tin,
            tok_out: 2,
            cost,
            status: "ok".into(),
            plan: (tin == 50).then(|| "ms=1500".to_string()),
            ..ddc_model::AuditEntry::default()
        };
        m.audit_append(&mk("turn", 50, Some(0.5))).unwrap();
        m.audit_append(&mk("plan", 0, None)).unwrap();
        m.audit_append(&mk("turn", 70, None)).unwrap();
        let rows = turn_rows(&m);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].tok_in, rows[0].cost, rows[1].tok_in), (50, Some(0.5), 70));
        assert_eq!(totals(&rows), (124, Some(0.5)));
        assert_eq!((rows[0].ms, rows[1].ms), (Some(1500), None), "the length rides with the turn");
    }

    #[test]
    fn every_key_exists_in_en_and_ru() {
        for k in [
            "ai.cost.show.off",
            "ai.cost.show.brief",
            "ai.cost.show.detailed",
            "ai.cost.charged",
            "ai.cost.tokens_split",
            "ai.cost.step_no",
            "ai.cost.file",
            "ai.cost.export_project",
            "ai.cost.show",
            "ai.cost.show_tip",
            "ai.cost.costliest",
            "ai.cost.plan_tokens",
            "ai.cost.plan_cost",
            "ai.cost.plan_time",
            "ai.cost.plan_elements",
            "ai.cost.plan_each",
            "ai.cost.range",
            "ai.cost.estimate",
        ] {
            for l in [Lang::En, Lang::Ru] {
                assert_ne!(crate::tr_in(l, k, &[]), k, "{k}");
            }
        }
    }
}
