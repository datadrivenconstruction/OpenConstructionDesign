// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Notify-only update check. One anonymous GET to GitHub's "latest release" endpoint of this
//! project: no version, system or install kind is sent, the user agent is a bare product name.
//! It never downloads or installs anything and has no telemetry. Of the answer only the tag, the
//! release page (on github.com/<repo>/releases/) and the lines under "What is new" are used.
//! On unless the user switched it off; the Help command works whatever the setting is.
use crate::shell::EditorApp;
use crate::ui_kit as kit;
use ddc_ui::notify::{Level, Toast, ToastAction, Toasts};
use ddc_ui::theme::{icon_size, space, Role};
use ddc_ui::widgets::surface::spinner;
use ddc_ui::widgets::{with_icons, Button, Tone};
use ddc_ui::{Catalog, Theme};
use egui::{self, RichText};
use std::cmp::Ordering;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const ENDPOINT: &str =
    "https://api.github.com/repos/datadrivenconstruction/OpenConstructionDesign/releases/latest";
/// Every release page this build opens starts with this.
pub const RELEASES: &str = "https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/";
/// Administrators set this (1, true, yes, on) to keep every build of an image off the network.
pub const DISABLE_ENV: &str = "DDC_DISABLE_UPDATE_CHECK";
/// GitHub refuses a request without a user agent; this one carries no version or machine name.
const USER_AGENT: &str = "OpenConstructionDesign";
const DAY: u64 = 86_400;
/// An automatic check waits this long after the first frame: nothing goes out at launch.
pub const AUTO_DELAY_SECS: u64 = 60;
const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BODY: u64 = 256 * 1024;
const MAX_TEXT: usize = 600;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Freq {
    Startup,
    Daily,
    Weekly,
    Never,
}

impl Freq {
    pub const ALL: [Freq; 4] = [Freq::Startup, Freq::Daily, Freq::Weekly, Freq::Never];

    pub fn key(self) -> &'static str {
        match self {
            Freq::Startup => "startup",
            Freq::Daily => "daily",
            Freq::Weekly => "weekly",
            Freq::Never => "never",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Freq::Startup => "update_check.freq.startup",
            Freq::Daily => "update_check.freq.daily",
            Freq::Weekly => "update_check.freq.weekly",
            Freq::Never => "update_check.freq.never",
        }
    }

    pub fn parse(s: &str) -> Option<Freq> {
        Freq::ALL.into_iter().find(|f| f.key() == s)
    }
}

/// Stored in `update.txt` next to the other user files, not in a project.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub freq: Freq,
    /// Unix seconds of the last check that got an answer.
    pub last: u64,
    /// Newest version already announced (an automatic check or the dialog).
    pub seen: String,
    /// Version the user chose to skip: no popup and no pill for it.
    pub skip: String,
    /// Version of the last run; empty on a fresh install.
    pub ran: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            freq: Freq::Never,
            last: 0,
            seen: String::new(),
            skip: String::new(),
            ran: String::new(),
        }
    }
}

fn ver_field(v: &str) -> String {
    v.trim().chars().take(40).collect()
}

impl Settings {
    pub fn parse(s: &str) -> Self {
        let mut p = Settings::default();
        for line in s.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k.trim() {
                "freq" => p.freq = Freq::parse(v.trim()).unwrap_or(p.freq),
                "last" => p.last = v.trim().parse().unwrap_or(0),
                "seen" => p.seen = ver_field(v),
                "skip" => p.skip = ver_field(v),
                "ran" => p.ran = ver_field(v),
                _ => {}
            }
        }
        p
    }

    pub fn text(&self) -> String {
        format!(
            "freq={}\nlast={}\nseen={}\nskip={}\nran={}\n",
            self.freq.key(),
            self.last,
            self.seen.replace(['\n', '\r'], " "),
            self.skip.replace(['\n', '\r'], " "),
            self.ran.replace(['\n', '\r'], " ")
        )
    }
}

/// The file the Windows installer leaves beside the program: `freq=never` or `freq=startup`.
const PRESET_FILE: &str = "update-default.txt";

fn preset_in(text: &str) -> Option<Freq> {
    let lines = text.trim_start_matches('\u{feff}').lines();
    lines.filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == "freq").and_then(|(_, v)| Freq::parse(v.trim()))
}

/// The starting value of this installation; no file or one that cannot be read: none.
fn preset() -> Option<Freq> {
    let exe = std::env::current_exe().ok()?;
    preset_in(&std::fs::read_to_string(exe.parent()?.join(PRESET_FILE)).ok()?)
}

/// The user's own choice wins. Without one the installer's starting value, else on: a stored
/// "never" counts only as a choice.
fn starting(stored: Freq, asked: bool, preset: Option<Freq>) -> Freq {
    match preset {
        _ if asked => stored,
        Some(p) => p,
        None if stored == Freq::Never => Freq::Startup,
        None => stored,
    }
}

fn settings_path() -> Option<std::path::PathBuf> {
    crate::gfx::data_dir().map(|d| d.join("update.txt"))
}

fn load_settings() -> Settings {
    settings_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| Settings::parse(&s))
        .unwrap_or_default()
}

fn save_settings(s: &Settings) {
    if let Some(p) = settings_path() {
        let _ = crate::safe_file::write_atomic_mkdir(&p, s.text().as_bytes());
    }
}

/// The last newer release seen, kept so the pill and the after-update "What's new" can show
/// its notes without asking the server again.
fn release_path() -> Option<std::path::PathBuf> {
    crate::gfx::data_dir().map(|d| d.join("update_notes.json"))
}

pub fn release_text(r: &Release) -> String {
    serde_json::json!({
        "version": r.version,
        "date": r.date,
        "summary": r.summary,
        "url": r.url,
    })
    .to_string()
}

/// Reads a cached release with the same limits as a server reply.
pub fn release_parse(s: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(s).ok()?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("");
    let version = clean(text("version"));
    parse_ver(&version)?;
    Some(Release {
        version,
        date: clean(text("date")).chars().take(32).collect(),
        summary: clean(text("summary")),
        url: safe_release_url(text("url")).unwrap_or_default(),
    })
}

fn load_release() -> Option<Release> {
    release_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| release_parse(&s))
}

fn clear_release() {
    if let Some(p) = release_path() {
        let _ = std::fs::remove_file(p);
    }
}

fn save_release(r: &Release) {
    if let Some(p) = release_path() {
        let _ = crate::safe_file::write_atomic_mkdir(&p, release_text(r).as_bytes());
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub date: String,
    pub summary: String,
    /// Empty when the reply gave no page on our own host.
    pub url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// No usable answer. Never shown as "up to date".
    Unknown(String),
    Current,
    Newer(Release),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub status: Status,
    /// Minimum recommended version when this build is below it.
    pub unfit_below: Option<String>,
}

fn unknown(why: &str) -> Outcome {
    Outcome {
        status: Status::Unknown(why.to_string()),
        unfit_below: None,
    }
}

struct Ver {
    nums: Vec<u64>,
    pre: Option<String>,
}

/// `v1.2.3`, `1.2.3-beta.1`, `1.2.3+build`: up to four numeric parts, an optional pre-release.
fn parse_full(v: &str) -> Option<Ver> {
    let t = v.trim().trim_start_matches(['v', 'V']);
    let t = t.split('+').next()?;
    let (core, pre) = match t.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (t, None),
    };
    if pre.as_deref().is_some_and(str::is_empty) {
        return None;
    }
    let nums: Option<Vec<u64>> = core
        .split('.')
        .map(|p| {
            (!p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
                .then(|| p.parse().ok())
                .flatten()
        })
        .collect();
    let nums = nums.filter(|n| !n.is_empty() && n.len() <= 4)?;
    Some(Ver { nums, pre })
}

/// Numeric dotted version; a `-suffix` is ignored.
fn parse_ver(v: &str) -> Option<Vec<u64>> {
    parse_full(v).map(|v| v.nums)
}

/// Pre-release identifiers by the usual rule: numbers before words, numbers by value, a
/// shorter list before a longer one that starts the same.
fn cmp_pre(a: &str, b: &str) -> Ordering {
    let (x, y): (Vec<&str>, Vec<&str>) = (a.split('.').collect(), b.split('.').collect());
    for (p, q) in x.iter().zip(&y) {
        let o = match (p.parse::<u64>(), q.parse::<u64>()) {
            (Ok(m), Ok(n)) => m.cmp(&n),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            _ => p.cmp(q),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    x.len().cmp(&y.len())
}

/// Compares two versions; `1.7.0-beta.1` is older than `1.7.0`.
pub fn cmp_ver(a: &str, b: &str) -> Option<Ordering> {
    let (x, y) = (parse_full(a)?, parse_full(b)?);
    let n = x.nums.len().max(y.nums.len());
    let (mut p, mut q) = (x.nums.clone(), y.nums.clone());
    p.resize(n, 0);
    q.resize(n, 0);
    Some(p.cmp(&q).then_with(|| match (&x.pre, &y.pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(m), Some(n)) => cmp_pre(m, n),
    }))
}

fn bidi(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| (!c.is_control() || *c == '\n') && !bidi(*c))
        .take(MAX_TEXT)
        .collect()
}

/// A release page is opened only when it is an https page under this project's releases.
pub fn safe_release_url(u: &str) -> Option<String> {
    let ok = u.len() <= 300
        && u.starts_with(RELEASES)
        && !u.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| u.to_string())
}

/// The day of GitHub's `published_at` (`2026-12-03T15:00:46Z`), read strictly; empty otherwise.
fn release_day(s: &str) -> String {
    let b = s.as_bytes();
    let shape = b.len() == 20
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[19] == b'Z'
        && b.iter().enumerate().all(|(i, c)| matches!(i, 4 | 7 | 10 | 13 | 16 | 19) || c.is_ascii_digit());
    if !shape {
        return String::new();
    }
    let n = |a: usize, z: usize| s[a..z].parse::<u32>().unwrap_or(99);
    let (y, m, d, hh, mm, ss) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19));
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    };
    if (2000..=2999).contains(&y) && (1..=days).contains(&d) && hh < 24 && mm < 60 && ss < 61 {
        s[..10].to_string()
    } else {
        String::new()
    }
}

const NEWS_LINES: usize = 8;
const NEWS_LINE_MAX: usize = 160;

/// A heading `## What is new` (or `What's new`), any case.
fn is_news_heading(t: &str) -> bool {
    if !t.starts_with("##") {
        return false;
    }
    let h = t.trim_start_matches('#').trim().to_lowercase().replace('\u{2019}', "'");
    matches!(h.as_str(), "what is new" | "what's new")
}

/// One line of release notes as plain text: no tags, no link targets, no web addresses.
fn plain_line(line: &str) -> String {
    let mut s = String::new();
    let mut in_tag = false;
    for c in plain_md(line).chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if in_tag => {}
            '>' => {}
            _ if c.is_control() || bidi(c) => {}
            _ => s.push(c),
        }
    }
    let words: Vec<&str> = s
        .split_whitespace()
        .filter(|w| !(w.starts_with("http://") || w.starts_with("https://") || w.starts_with("www.")))
        .collect();
    let text = words.join(" ");
    if text.chars().count() > NEWS_LINE_MAX {
        let cut: String = text.chars().take(NEWS_LINE_MAX - 1).collect();
        format!("{}\u{2026}", cut.trim_end())
    } else {
        text
    }
}

/// The lines under the "What is new" heading of the release text, as plain bullets, up to the
/// next heading of its level. Empty when the text has no such heading.
pub fn whats_new(body: &str) -> String {
    let mut out: Vec<String> = vec![];
    let mut on = false;
    for l in body.lines() {
        let t = l.trim();
        if !on {
            on = is_news_heading(t);
            continue;
        }
        // a sub-heading (###) stays inside the section; a heading of its own level ends it
        if t.starts_with("###") {
            continue;
        }
        if t.starts_with('#') || out.len() >= NEWS_LINES {
            break;
        }
        let t = ["- ", "* ", "+ ", "\u{2022} "]
            .iter()
            .find_map(|m| t.strip_prefix(m))
            .unwrap_or(t);
        let p = plain_line(t);
        if !p.is_empty() {
            out.push(format!("- {p}"));
        }
    }
    clean(&out.join("\n"))
}

/// Reads GitHub's answer (`tag_name`, `html_url`, `body`; `draft` and `prerelease` refuse).
pub fn evaluate(current: &str, body: &str) -> Outcome {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return unknown("malformed reply");
    };
    let flag = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
    if flag("draft") || flag("prerelease") {
        return unknown("no stable release");
    }
    let Some(tag) = v.get("tag_name").and_then(|x| x.as_str()) else {
        return unknown("malformed reply");
    };
    // a tag such as v1.6.2-web.1 belongs to another build and never counts
    let Some(ver) = parse_full(tag).filter(|p| p.pre.is_none()) else {
        return unknown("not a desktop release");
    };
    let latest = ver.nums.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
    let Some(ord) = cmp_ver(&latest, current) else {
        return unknown("unreadable version");
    };
    let status = if ord == Ordering::Greater {
        Status::Newer(Release {
            version: latest,
            date: v
                .get("published_at")
                .and_then(|x| x.as_str())
                .map(release_day)
                .unwrap_or_default(),
            summary: v
                .get("body")
                .and_then(|x| x.as_str())
                .map(whats_new)
                .unwrap_or_default(),
            url: v
                .get("html_url")
                .and_then(|x| x.as_str())
                .and_then(safe_release_url)
                .unwrap_or_else(|| format!("{RELEASES}latest")),
        })
    } else {
        Status::Current
    };
    Outcome {
        status,
        unfit_below: None,
    }
}

/// What the server said to one request.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Fresh { body: String, etag: String },
    NotModified,
}

/// url, ETag of the stored answer (empty: none) -> reply.
pub type Fetch<'a> = &'a dyn Fn(&str, &str) -> Result<Reply, String>;

/// The stored newer release read again against this build: a `304` repeats the old answer.
fn from_cache(current: &str, cached: Option<&Release>) -> Outcome {
    let status = match cached {
        Some(r) if cmp_ver(&r.version, current) == Some(Ordering::Greater) => Status::Newer(r.clone()),
        _ => Status::Current,
    };
    Outcome {
        status,
        unfit_below: None,
    }
}

/// One request; any failure is `Unknown`, never `Current`. Also the answer's new ETag, if any.
pub fn check(
    fetch: Fetch,
    current: &str,
    memo: &Memo,
    cached: Option<&Release>,
) -> (Outcome, Option<String>) {
    // an ETag is sent only while the stored answer can be rebuilt from what is on disk
    let etag = if cached.is_some() || memo.current { memo.etag.as_str() } else { "" };
    match fetch(ENDPOINT, etag) {
        Ok(Reply::Fresh { body, etag }) => (evaluate(current, &body), Some(etag)),
        Ok(Reply::NotModified) => (from_cache(current, cached), None),
        Err(e) => (unknown(&clean(&e)), None),
    }
}

/// What the network layer remembers between runs (`update_net.txt`): the ETag of the last
/// answer and when it was last asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memo {
    pub etag: String,
    pub tried: u64,
    /// The last answer was "nothing newer".
    pub current: bool,
}

impl Memo {
    pub fn parse(s: &str) -> Self {
        let mut m = Memo::default();
        for line in s.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "etag" if v.len() <= 120 && v.bytes().all(|b| (0x20..0x7f).contains(&b)) => {
                    m.etag = v.to_string()
                }
                "tried" => m.tried = v.parse().unwrap_or(0),
                "current" => m.current = v == "1",
                _ => {}
            }
        }
        m
    }

    pub fn text(&self) -> String {
        format!(
            "etag={}\ntried={}\ncurrent={}\n",
            self.etag.replace(['\n', '\r'], ""),
            self.tried,
            u8::from(self.current)
        )
    }

    /// An automatic check may go out: never asked, or a day after the last attempt, answered or
    /// not. A clock set back by less than a day is no new day.
    pub fn due(&self, now: u64) -> bool {
        self.tried == 0 || now.abs_diff(self.tried) >= DAY
    }

    /// Notes one finished request.
    pub fn done(&mut self, o: &Outcome, etag: Option<String>, now: u64) {
        self.tried = now;
        match &o.status {
            Status::Unknown(_) => {}
            s => {
                self.current = matches!(s, Status::Current);
                if let Some(e) = etag {
                    self.etag = e;
                }
            }
        }
    }
}

fn memo_path() -> Option<std::path::PathBuf> {
    crate::gfx::data_dir().map(|d| d.join("update_net.txt"))
}

fn load_memo() -> Memo {
    memo_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| Memo::parse(&s))
        .unwrap_or_default()
}

fn save_memo(m: &Memo) -> bool {
    memo_path().is_some_and(|p| crate::safe_file::write_atomic_mkdir(&p, m.text().as_bytes()).is_ok())
}

/// Takes the one automatic request of the day. The attempt is on disk before it goes out, so a
/// failure, a closed program or a second window asks no sooner; one that cannot be noted stays.
fn take_day(st: &mut State, now: u64) -> bool {
    let mut m = load_memo();
    let due = m.due(now);
    if due {
        m.tried = now;
    }
    let ok = due && save_memo(&m);
    st.memo = Some(m);
    ok
}

/// The user made a choice, in Settings or in the question older versions asked.
fn asked_path() -> Option<std::path::PathBuf> {
    crate::gfx::data_dir().map(|d| d.join("update_ask.txt"))
}

fn load_asked() -> bool {
    // a choice that cannot be read or kept is never taken for consent
    asked_path().is_none_or(|p| p.try_exists().unwrap_or(true))
}

fn save_asked() {
    if let Some(p) = asked_path() {
        let _ = crate::safe_file::write_atomic_mkdir(&p, b"1\n");
    }
}

/// The user was told once that this program asks for new versions.
fn told_path() -> Option<std::path::PathBuf> {
    crate::gfx::data_dir().map(|d| d.join("update_told.txt"))
}

fn load_told() -> bool {
    told_path().is_some_and(|p| p.exists())
}

fn env_flag_on(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

/// Whether this build may use the network for updates at all: not in the browser, not in a
/// scripted run, not when an administrator switched it off.
#[cfg(target_arch = "wasm32")]
pub fn enabled() -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let off = std::env::var(DISABLE_ENV).is_ok_and(|v| env_flag_on(&v));
        let argv: Vec<String> = std::env::args().collect();
        !off && !crate::headless_file::no_recovery(&argv)
    })
}

#[cfg(target_arch = "wasm32")]
fn http_get(_url: &str, _etag: &str) -> Result<Reply, String> {
    // the browser build is updated with the ERP, never by itself
    Err("no update check in the browser".into())
}

#[cfg(not(target_arch = "wasm32"))]
fn http_get(url: &str, etag: &str) -> Result<Reply, String> {
    let tls = native_tls::TlsConnector::new().map_err(|e| format!("tls: {e}"))?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .redirects(0)
        .timeout(TIMEOUT)
        .timeout_connect(TIMEOUT)
        .https_only(true)
        .user_agent(USER_AGENT)
        .build();
    let mut req = agent.get(url).set("Accept", "application/vnd.github+json");
    if !etag.is_empty() {
        req = req.set("If-None-Match", etag);
    }
    match req.call() {
        Ok(r) if r.status() == 304 => Ok(Reply::NotModified),
        Ok(r) => {
            let etag = r.header("etag").unwrap_or("").to_string();
            let mut body = String::new();
            r.into_reader()
                .take(MAX_BODY + 1)
                .read_to_string(&mut body)
                .map_err(|e| e.to_string())?;
            if body.len() as u64 > MAX_BODY {
                return Err("answer too large".into());
            }
            Ok(Reply::Fresh { body, etag })
        }
        Err(ureq::Error::Status(304, _)) => Ok(Reply::NotModified),
        Err(ureq::Error::Status(c, _)) => Err(format!("HTTP {c}")),
        Err(e) => Err(e.to_string()),
    }
}

fn span(freq: Freq) -> Option<u64> {
    match freq {
        Freq::Startup => Some(0),
        Freq::Daily => Some(DAY),
        Freq::Weekly => Some(7 * DAY),
        Freq::Never => None,
    }
}

/// (run an automatic check, run a manual check). The manual one ignores the frequency.
pub fn decide(freq: Freq, last: u64, now: u64, started: bool, manual: bool) -> (bool, bool) {
    let auto = !started
        && span(freq).is_some_and(|s| last == 0 || now < last || now - last >= s);
    (auto && !manual, manual)
}

/// As `decide`, `up` seconds after the first frame: the automatic check is held back until
/// `AUTO_DELAY_SECS`; a manual one is not.
pub fn decide_at(freq: Freq, last: u64, now: u64, started: bool, manual: bool, up: u64) -> (bool, bool) {
    let waited = up >= AUTO_DELAY_SECS;
    decide(freq, last, now, started || !waited, manual)
}

#[derive(Debug, PartialEq)]
pub enum Note {
    Newer(String),
    Unfit { version: String, floor: String },
}

/// What an automatic check says out loud: nothing unless there is news the user did not skip.
pub fn notes(o: &Outcome, seen: &str, unfit_told: bool, current: &str, skip: &str) -> Vec<Note> {
    let mut n = vec![];
    if let Status::Newer(r) = &o.status {
        if r.version != seen && r.version != skip {
            n.push(Note::Newer(r.version.clone()));
        }
    }
    if let (Some(f), false) = (&o.unfit_below, unfit_told) {
        n.push(Note::Unfit {
            version: current.to_string(),
            floor: f.clone(),
        });
    }
    n
}

/// Version the pill offers: a newer one already announced and not skipped.
pub fn pending(seen: &str, skip: &str, current: &str) -> Option<String> {
    (!seen.is_empty() && seen != skip && cmp_ver(seen, current) == Some(Ordering::Greater))
        .then(|| seen.to_string())
}

/// Whether this run shows "What's new": the build is newer than the last run and the notes of
/// exactly this version were cached. A fresh install (no last run) never does.
pub fn whats_new_due(ran: &str, current: &str, cached: Option<&str>) -> bool {
    !ran.is_empty()
        && cmp_ver(current, ran) == Some(Ordering::Greater)
        && cached.is_some_and(|c| cmp_ver(c, current) == Some(Ordering::Equal))
}

const HIGHLIGHT_MAX: usize = 90;

/// `[text](url)` keeps the text; emphasis and code marks go.
fn plain_md(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let link = tail
            .find("](")
            .and_then(|j| tail[j..].find(')').map(|k| (j, j + k)));
        match link {
            Some((j, k)) => {
                out.push_str(&tail[..j]);
                rest = &tail[k + 1..];
            }
            None => {
                out.push('[');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace(['`', '*'], "").trim().to_string()
}

/// One plain line for the toast: the first bullet of the notes, else their first text line;
/// a long line ends in an ellipsis.
pub fn highlight(summary: &str) -> String {
    let lines: Vec<&str> = summary.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let bullet = |l: &str| -> Option<String> {
        ["- ", "* ", "+ ", "\u{2022} "]
            .iter()
            .find_map(|m| l.strip_prefix(m))
            .map(str::to_string)
    };
    let line = lines
        .iter()
        .find_map(|l| bullet(l))
        .or_else(|| lines.iter().find(|l| !l.starts_with('#')).map(|l| l.to_string()))
        .unwrap_or_default();
    let plain = plain_md(&line);
    if plain.chars().count() > HIGHLIGHT_MAX {
        let cut: String = plain.chars().take(HIGHLIGHT_MAX - 1).collect();
        format!("{}\u{2026}", cut.trim_end())
    } else {
        plain
    }
}

/// Whether a request may go out: only from the program window a person opened, never from a
/// script, a picture, a test or a build server.
fn may_send(st: &State) -> bool {
    let ci = std::env::var("CI").is_ok_and(|v| env_flag_on(&v));
    st.rehearsal || (st.window && !ci && enabled())
}

pub fn sends() -> bool {
    with(|st| may_send(st))
}

/// The program window opens: the one place that lets update checks out.
pub fn window_opened() {
    with(|st| st.window = true);
}

/// A person's window whose requests start but never leave (tests).
#[doc(hidden)]
pub fn rehearse() {
    with(|st| st.rehearsal = true);
}

/// Toast commands; the shell hands any id with this prefix to [`fire`].
pub const CMD_PREFIX: &str = "update.";
pub const CMD_NEWS: &str = "update.whats_new";
pub const CMD_DOWNLOAD: &str = "update.download";
pub const CMD_SETTINGS: &str = "update.settings";
pub const CMD_NOTE: &str = "update.note_settings";

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ToastAct {
    News,
    Download,
    Settings,
}

pub fn toast_act(cmd: &str) -> Option<ToastAct> {
    match cmd {
        CMD_NEWS => Some(ToastAct::News),
        CMD_DOWNLOAD => Some(ToastAct::Download),
        CMD_SETTINGS | CMD_NOTE => Some(ToastAct::Settings),
        _ => None,
    }
}

/// The choices of the "new version" popup, primary first; its cross hides it for this run.
pub fn toast_actions(c: &Catalog) -> Vec<ToastAction> {
    vec![
        ToastAction::new(c.t("update_check.toast.news"), CMD_NEWS, true),
        ToastAction::new(c.t("update_check.card.download"), CMD_DOWNLOAD, false),
        ToastAction::new(c.t("settings.title"), CMD_SETTINGS, false),
    ]
}

/// Whether `t` is the popup of a newer version.
pub fn is_popup(t: &Toast) -> bool {
    t.actions.iter().any(|a| a.command == CMD_DOWNLOAD)
}

#[cfg(not(test))]
pub fn open_url(url: &str) -> std::io::Result<()> {
    let tool = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(tool)
        .arg(url)
        .spawn()
        .map(|_| ())
}

/// Whether `t` tells a new user about the check at start.
pub fn is_note(t: &Toast) -> bool {
    t.actions.iter().any(|a| a.command == CMD_NOTE)
}

type Slot = Arc<Mutex<Option<(Outcome, Option<String>)>>>;

struct State {
    settings: Option<Settings>,
    started: bool,
    want_manual: bool,
    job: Option<Slot>,
    job_manual: bool,
    dialog: bool,
    result: Option<Outcome>,
    unfit_told: bool,
    /// Newest release known (this run's check or the cache): what the pill opens.
    release: Option<Release>,
    /// Minimum version the last answer named, when this build is below it.
    floor: Option<String>,
    /// The after-update "What's new" dialog of this run.
    news: Option<Release>,
    booted: bool,
    /// The program window is open (`window_opened`).
    window: bool,
    memo: Option<Memo>,
    /// The user was told about the check at start, in this run or an earlier one.
    told: Option<bool>,
    /// The start screen tells it in this run.
    telling: bool,
    /// The same line stands in the corner of the editor, or was closed there.
    note: bool,
    note_here: bool,
    note_closed: bool,
    /// Requests start but never leave (tests).
    rehearsal: bool,
    /// The user chose a frequency at some time.
    asked: Option<bool>,
    /// A tool is running: the editor mark stays away.
    quiet: bool,
    /// A manual check found a newer version although checking is off.
    fresh: bool,
    /// Screenshot scenes: show the notice whatever the settings say.
    forced: bool,
    /// Screenshot scene of the start card: as after a manual check while checks are off.
    card_forced: bool,
    /// First frame of this run: the automatic check counts its delay from here.
    first_frame: Option<f64>,
    /// The frame before this one, while the delay counts.
    last_frame: Option<f64>,
    /// Version of the popup on screen.
    popup: Option<String>,
    /// Version whose popup was closed or used: back at the next start.
    popup_hidden: Option<String>,
    /// Version written to the messages in this run.
    popup_told: Option<String>,
}

const FRESH: State = State {
    settings: None,
    started: false,
    want_manual: false,
    job: None,
    job_manual: false,
    dialog: false,
    result: None,
    unfit_told: false,
    release: None,
    floor: None,
    news: None,
    booted: false,
    window: false,
    told: None,
    telling: false,
    note: false,
    note_here: false,
    note_closed: false,
    rehearsal: false,
    memo: None,
    asked: None,
    quiet: false,
    fresh: false,
    forced: false,
    card_forced: false,
    first_frame: None,
    last_frame: None,
    popup: None,
    popup_hidden: None,
    popup_told: None,
};

static ST: Mutex<State> = Mutex::new(FRESH);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut g)
}

fn settings(st: &mut State) -> &mut Settings {
    if st.settings.is_none() {
        let mut s = load_settings();
        s.freq = starting(s.freq, *st.asked.get_or_insert_with(load_asked), preset());
        st.settings = Some(s);
    }
    st.settings.get_or_insert_with(Settings::default)
}

pub fn freq() -> Freq {
    with(|s| settings(s).freq)
}

pub fn set_freq(f: Freq) {
    with(|s| {
        let s_asked = *s.asked.get_or_insert_with(load_asked);
        let c = settings(s);
        // `settings` has read the mark
        if choose(c, f, s_asked) {
            save_settings(c);
        }
        mark_asked(s);
    });
}

/// Takes the choice; true when it has to be written. The first one is written even when it
/// equals what is shown: the file may hold an older value behind the installer's starting one.
fn choose(s: &mut Settings, f: Freq, asked: bool) -> bool {
    let write = !asked || s.freq != f;
    s.freq = f;
    write
}

fn mark_asked(st: &mut State) {
    if st.asked != Some(true) {
        st.asked = Some(true);
        save_asked();
    }
}

fn memo(st: &mut State) -> &mut Memo {
    st.memo.get_or_insert_with(load_memo)
}

/// A person's window where the check at start is on.
fn tells(st: &mut State) -> bool {
    (st.forced || st.rehearsal || st.window && enabled()) && settings(st).freq == Freq::Startup
}

/// The user made no choice and was never told: the first automatic request waits for that.
fn untold(st: &mut State) -> bool {
    tells(st) && !chose(st) && !*st.told.get_or_insert_with(load_told)
}

fn chose(st: &mut State) -> bool {
    *st.asked.get_or_insert_with(load_asked)
}

/// The quiet line about the check at start is due. The first-start steps show it while that
/// check is on; the start screen in the one run that tells it, until the first check has run.
pub fn start_line_due(wizard: bool) -> bool {
    with(|st| if wizard { tells(st) } else { untold(st) || (st.telling && tells(st) && !chose(st)) })
}

/// Draws the line; `clear`: nothing stands over it, so whoever sees the window sees it.
pub fn start_line(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, clear: bool) {
    let text = th.rich(Role::Caption, &cat.t("update_check.start_line")).color(th.c("text.secondary"));
    let r = ui.add(egui::Label::new(text).wrap());
    if clear && ui.clip_rect().contains_rect(r.rect) {
        with(|st| {
            if untold(st) {
                st.telling = true;
                mark_told(st);
            }
        });
    }
}

fn mark_told(st: &mut State) {
    st.told = Some(true);
    if !st.forced {
        if let Some(p) = told_path() {
            let _ = crate::safe_file::write_atomic_mkdir(&p, b"1\n");
        }
    }
}

/// The Help command: works on every frequency, including "never".
pub fn request_manual() {
    with(|s| s.want_manual = true);
}

pub fn register(app: &mut EditorApp) {
    app.register_command("help.check_update", |_| request_manual());
}

/// Opens the dialog on the newest known release; without one it checks.
fn open_release(st: &mut State) {
    let Some(r) = st.release.clone() else {
        st.want_manual = true;
        return;
    };
    st.dialog = true;
    st.popup_hidden = Some(r.version.clone());
    st.result = Some(Outcome {
        status: Status::Newer(r),
        unfit_below: st.floor.clone(),
    });
}

/// "Skip this version": no popup, no pill for `v` until a newer one comes.
fn skip_version(st: &mut State, v: &str) {
    let s = settings(st);
    s.skip = v.to_string();
    save_settings(s);
    st.dialog = false;
}

/// The newer release to tell about, from this run's answer or the stored one: not hidden,
/// not for a user who said no, not where the check is off.
fn notice_in(st: &mut State) -> Option<Release> {
    if !st.forced && !enabled() {
        return None;
    }
    if !st.booted {
        boot(st);
    }
    let (freq, skip) = {
        let s = settings(st);
        (s.freq, s.skip.clone())
    };
    if freq == Freq::Never && !st.fresh && !st.forced {
        return None;
    }
    let hidden = |v: &str| !skip.is_empty() && cmp_ver(v, &skip) != Some(Ordering::Greater);
    st.release
        .clone()
        .filter(|r| cmp_ver(&r.version, env!("CARGO_PKG_VERSION")) == Some(Ordering::Greater))
        .filter(|r| !hidden(&r.version))
}

pub fn notice() -> Option<Release> {
    with(notice_in)
}

/// The popup tells about a newer version in this run, also while it steps aside or once it is
/// closed. Not where checks are off: there only a manual check finds one.
fn popup_tells(st: &mut State) -> bool {
    !st.card_forced && (st.forced || settings(st).freq != Freq::Never)
}

/// The start screen shows the card: a newer version is known and the popup does not tell it.
pub fn card_due() -> bool {
    with(|st| notice_in(st).is_some() && !popup_tells(st))
}

/// The version the editor mark and the start card offer, if any.
pub fn pending_version() -> Option<String> {
    notice().map(|r| r.version)
}

/// A tool is running: the mark keeps its place but stays empty.
pub fn quiet() -> bool {
    with(|st| st.quiet && !st.forced)
}

/// The release page of the notice, falling back to the project's releases.
fn notice_url() -> String {
    with(|st| {
        let u = notice_in(st).map(|r| r.url).unwrap_or_default();
        if u.is_empty() { format!("{RELEASES}latest") } else { u }
    })
}

/// Runs a toast command (`CMD_PREFIX`); false for an id that is not ours.
pub fn fire(app: &mut EditorApp, cmd: &str) -> bool {
    let Some(a) = toast_act(cmd) else {
        return false;
    };
    match a {
        ToastAct::News => with(open_release),
        ToastAct::Download => run_card(app, CardAct::Download),
        ToastAct::Settings => app.open_settings(crate::shell::settings_win::PAGE_ABOUT),
    }
    app.sh.toasts.dismiss_command(cmd);
    true
}

/// The start window shows the update dialog (none while a check runs): it owns Escape.
pub fn dialog_open() -> bool {
    with(|st| st.dialog && st.job.is_none())
}

/// Whether a request is under way.
pub fn checking() -> bool {
    with(|st| st.job.is_some())
}

/// Forgets this run as a restart does; the stored files stay (tests).
#[doc(hidden)]
pub fn restart() {
    with(|st| *st = FRESH);
}

/// Hands in the answer of a check as its worker does (tests: no request).
#[doc(hidden)]
pub fn finish(o: Outcome, manual: bool) {
    with(|st| {
        (st.dialog, st.job_manual) = (st.dialog || manual, manual);
        st.job = Some(Arc::new(Mutex::new(Some((o, None)))));
    });
}

/// What the popup needs free to come, more than it takes.
pub(crate) const POPUP_ROOM: egui::Vec2 =
    egui::vec2(ddc_ui::theme::layout::TOAST_W + 2.0 * space::MD, 2.0 * ddc_ui::widgets::toasts::CARD_H);

/// A dialog stands over the window, or a window in the corner of the messages. Not the question
/// about pictures where the popup is the only message: its real size decides beside that one.
fn corner_taken(app: &EditorApp, ctx: &egui::Context) -> bool {
    let screen = ctx.screen_rect();
    // not the place of the messages: that one moves with the popup, which would come and go
    let room = POPUP_ROOM + egui::vec2(space::MD, app.chrome.tasks.popup_base);
    let max = egui::pos2(app.popup_edge(ctx), screen.max.y);
    let corner = egui::Rect::from_min_max(max - room, max);
    let question = app.sh.toasts.live.is_empty().then(crate::ai::ui::picture_window_id);
    let windows: Vec<egui::Id> = ctx.memory(|m| {
        if m.top_modal_layer().is_some() {
            return vec![];
        }
        let over = |l: &egui::LayerId| m.area_rect(l.id).is_some_and(|r| r.intersects(corner));
        m.areas().visible_layer_ids().into_iter().filter(over).map(|l| l.id).filter(|w| Some(*w) != question).collect()
    });
    ctx.memory(|m| m.top_modal_layer().is_some()) || windows.iter().any(|w| ddc_ui::z::is_window(ctx, *w))
}

/// Keeps the popup of a newer version last among the messages, from the first frame of every
/// run until it is closed or used; it steps aside while `in_use` or a dialog needs the room.
fn popup(app: &mut EditorApp, ctx: &egui::Context, in_use: bool) {
    let live = app.sh.toasts.live.iter().any(is_popup);
    app.sh.toasts.live.retain(|t| !is_popup(t));
    let shot = crate::ai::render_off::capturing();
    let held = shot || in_use || corner_taken(app, ctx);
    let due = with(|st| {
        if shot && !live {
            // a private copy of the window: the person's popup is not its to touch
            return None;
        }
        if let Some(v) = st.popup.take().filter(|_| !live) {
            st.popup_hidden = Some(v);
        }
        let r = notice_in(st)?;
        let wanted = popup_tells(st);
        if held || st.dialog || !wanted || st.popup_hidden.as_ref() == Some(&r.version) {
            return None;
        }
        st.popup = Some(r.version.clone());
        let first = st.popup_told != st.popup;
        st.popup_told = st.popup.clone();
        Some((r, first))
    });
    if let Some((r, first)) = due {
        push_popup(&mut app.sh.toasts, &app.sh.cat, &r, first);
    }
}

/// Built anew each frame: it follows the language and lets passing messages go first.
fn push_popup(q: &mut Toasts, c: &Catalog, r: &Release, first: bool) {
    let text = ddc_ui::notify::sentence_case(c.tf("update_check.toast.title", &[("v", r.version.as_str())]));
    if first {
        q.record(Level::Info, text.clone());
    }
    q.live.push(Toast {
        text,
        level: Level::Info,
        action: None,
        command: None,
        count: 1,
        left: f64::INFINITY,
        details: Some(format!("{}\n{}", highlight(&r.summary), c.t("update_check.toast.off")).trim_start().to_string()),
        entry: None,
        step: false,
        actions: toast_actions(c),
        also: None,
    });
}

/// The line for a new user who opened a file and saw no start screen: once, in the corner,
/// until it is closed. It steps aside as the popup does, and for the card of an empty model.
fn note(app: &mut EditorApp, ctx: &egui::Context, in_use: bool) {
    let live = app.sh.toasts.live.iter().any(is_note);
    app.sh.toasts.live.retain(|t| !is_note(t));
    let shot = crate::ai::render_off::capturing();
    // no message is drawn over the question about pictures: told is only what can be seen
    let asked = crate::ai::ui::picture_question(ctx).is_some();
    let held = shot || in_use || asked || app.plan.welcome || corner_taken(app, ctx);
    let due = with(|st| {
        if shot && !live {
            return None;
        }
        st.note_closed |= std::mem::take(&mut st.note) && !live;
        let new = untold(st);
        if held || st.dialog || st.note_closed || !(new || st.note_here && tells(st) && !chose(st)) {
            return None;
        }
        if new {
            mark_told(st);
        }
        (st.note, st.note_here) = (true, true);
        Some(new)
    });
    let Some(new) = due else { return };
    let c = &app.sh.cat;
    let (text, line) = (c.t("update_check.title"), c.t("update_check.start_line"));
    if new {
        app.sh.toasts.record(Level::Info, line.clone());
        // the first check counts its delay from the next frame
        ctx.request_repaint();
    }
    app.sh.toasts.live.push(Toast {
        text,
        level: Level::Info,
        action: None,
        command: None,
        count: 1,
        left: f64::INFINITY,
        details: Some(line),
        entry: None,
        step: false,
        actions: vec![ToastAction::new(c.t("settings.title"), CMD_NOTE, false)],
        also: None,
    });
}

/// Per frame of the start window: the popup and the dialog it opens. Checks run in the editor.
pub fn start_frame(app: &mut EditorApp, ctx: &egui::Context) {
    note(app, ctx, true);
    popup(app, ctx, false);
    let view = with(|st| (st.dialog && st.job.is_none()).then(|| st.result.clone()));
    if let Some(result) = view {
        dialog(app, ctx, false, result);
    }
}

/// Pill geometry, every value a token on the 4-pt grid: a small control's height centred in the
/// tab strip, the dot one grid step from the label, the label starting on the grid.
pub mod pill {
    use ddc_ui::theme::{control, ribbon, space};
    pub const H: f32 = control::HIT_MIN;
    pub const INSET_Y: f32 = (ribbon::TAB_H - H) / 2.0;
    pub const PAD_START: f32 = space::SM;
    pub const DOT: f32 = space::SM;
    pub const GAP: f32 = space::XS;
    pub const TEXT_X: f32 = PAD_START + DOT + GAP;
    pub const PAD_END: f32 = space::MD;
    pub const RADIUS: f32 = H / 2.0;

    /// Width for a label `text_w` points wide, whole points so the edges land on pixels.
    pub fn width(text_w: f32) -> f32 {
        TEXT_X + text_w.ceil() + PAD_END
    }
}

/// One physical pixel in points: hairlines stay crisp at 1x, 1.25x, 1.5x and 2x.
fn hairline(ctx: &egui::Context) -> f32 {
    hairline_at(ctx.pixels_per_point())
}

pub fn hairline_at(ppp: f32) -> f32 {
    1.0 / ppp.max(0.5)
}

/// Fill and text colour of the pill: accent on its subtle tint, the theme's hover and press
/// overlays on top.
pub fn pill_colors(th: &Theme, hover: f32, pressed: bool) -> (egui::Color32, egui::Color32, egui::Color32) {
    let over = if pressed {
        th.pressed_fill()
    } else {
        th.hover_fill().gamma_multiply(hover.clamp(0.0, 1.0))
    };
    // the press overlay is the strongest: its text steps to the pressed accent to keep 4.5:1
    let fg = if pressed {
        th.c("accent.pressed")
    } else {
        th.c("accent").lerp_to_gamma(th.c("accent.hover"), hover.clamp(0.0, 1.0))
    };
    (th.c("accent.subtle"), over, fg)
}

/// Quiet pill "Update {v}" for the end of the tab row (or a rail): drawn only while a newer,
/// not skipped version is known. A click (or Enter/Space when focused) opens the release
/// notes; true when clicked. Place it in a row `ribbon::TAB_H` tall: it centres itself.
pub fn badge(ui: &mut egui::Ui, th: &Theme, cat: &Catalog) -> bool {
    let Some(v) = pending_version() else {
        return false;
    };
    let text = cat.tf("update_check.badge", &[("v", v.as_str())]);
    let g = ui
        .painter()
        .layout_no_wrap(text.clone(), th.font(Role::Label), egui::Color32::PLACEHOLDER);
    let quiet = quiet();
    let sense = if quiet { egui::Sense::hover() } else { egui::Sense::click() };
    let (r, resp) = ui.allocate_exact_size(egui::vec2(pill::width(g.size().x), pill::H), sense);
    if quiet {
        return false;
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &text));
    // eases over the theme's 120 ms, which is zero with reduced motion
    let t = ui.ctx().animate_bool_with_time(
        resp.id.with("ri12.badge.hover"),
        resp.hovered() || resp.has_focus(),
        ui.style().animation_time,
    );
    let (bg, over, fg) = pill_colors(th, t, resp.is_pointer_button_down_on());
    let p = ui.painter();
    let r = p.round_rect_to_pixels(r);
    p.rect_filled(r, pill::RADIUS, bg);
    p.rect_filled(r, pill::RADIUS, over);
    // the dot leads the reading direction
    let (dot_c, text_x) = if ddc_ui::i18n::rtl() {
        (r.right() - pill::PAD_START - pill::DOT / 2.0, r.right() - pill::TEXT_X - g.size().x)
    } else {
        (r.left() + pill::PAD_START + pill::DOT / 2.0, r.left() + pill::TEXT_X)
    };
    p.circle_filled(p.round_pos_to_pixels(egui::pos2(dot_c, r.center().y)), pill::DOT / 2.0, fg);
    let at = p.round_pos_to_pixels(egui::pos2(text_x, r.center().y - g.size().y / 2.0));
    p.galley_with_override_text_color(at, g, fg);
    let clicked = resp
        .on_hover_text(cat.tf("update_check.badge.tip", &[("v", v.as_str())]))
        .clicked();
    if clicked {
        with(open_release);
    }
    clicked
}

/// Lines the start card shows of the release notes, and the longest of them.
pub const CARD_LINES: usize = 4;
const CARD_LINE_MAX: usize = 110;

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let c: String = s.chars().take(max - 1).collect();
        format!("{}\u{2026}", c.trim_end())
    } else {
        s.to_string()
    }
}

/// Up to [`CARD_LINES`] plain lines of the notes, one idea each, long ones ending in an ellipsis.
pub fn card_lines(summary: &str) -> Vec<String> {
    summary
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            ["- ", "* ", "+ ", "\u{2022} "]
                .iter()
                .find_map(|m| l.strip_prefix(m))
                .unwrap_or(l)
        })
        .map(plain_line)
        .filter(|l| !l.is_empty())
        .take(CARD_LINES)
        .map(|l| cut(&l, CARD_LINE_MAX))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardAct {
    Download,
    Hide,
}

/// A row that starts at the reading side of the current language.
fn row_layout() -> egui::Layout {
    if ddc_ui::i18n::rtl() {
        egui::Layout::right_to_left(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    }
}

fn card_frame(ui: &egui::Ui, th: &Theme) -> egui::Frame {
    egui::Frame::new()
        .fill(th.c("accent.subtle"))
        .stroke(egui::Stroke::new(hairline(ui.ctx()), th.c("border.subtle")))
        .corner_radius(th.radius("lg"))
        .inner_margin(egui::Margin::same(space::MD as i8))
}

fn card_icon(ui: &mut egui::Ui, th: &Theme) {
    let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(icon_size::LG), egui::Sense::hover());
    let col = th.c("accent");
    let ctx = ui.ctx().clone();
    with_icons(&ctx, |ic| ic.paint(ui, "level-info", icon_size::LG as u32, r, col));
    ui.add_space(space::SM);
}

fn card_text(ui: &mut egui::Ui, th: &Theme, role: Role, color: &str, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(th.font(role)).color(th.c(color))).wrap());
}

/// The start-window card of a newer version: what it is, what is new in up to four plain
/// lines, Download and Hide. Quiet: it takes its room when the window opens and moves nothing
/// later. Draws nothing when there is no notice.
pub fn card(ui: &mut egui::Ui, th: &Theme, cat: &Catalog) -> Option<CardAct> {
    let r = notice()?;
    let mut act = None;
    let align = ddc_ui::i18n::text_align();
    let lines = card_lines(&r.summary);
    card_frame(ui, th).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.with_layout(row_layout(), |ui| {
            card_icon(ui, th);
            ui.with_layout(egui::Layout::top_down(align), |ui| {
                ui.set_width(ui.available_width());
                let title = cat.tf("update_check.card.title", &[("v", r.version.as_str())]);
                card_text(ui, th, Role::BodyStrong, "text.primary", &title);
                if lines.is_empty() {
                    card_text(ui, th, Role::Body, "text.secondary", &cat.t("update_check.card.nolines"));
                }
                for l in &lines {
                    ui.with_layout(row_layout(), |ui| {
                        let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 16.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 2.0, th.c("accent"));
                        card_text(ui, th, Role::Body, "text.primary", l);
                    });
                }
                ui.add_space(space::SM);
                crate::ai::ui::kit::row_wrapped(ui, |ui| {
                    let dl = cat.t("update_check.card.download");
                    let name = cat.tf("update_check.card.download.name", &[("v", r.version.as_str())]);
                    let resp = Button::primary(&dl).show(ui, th);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
                    if resp.on_hover_text(cat.t("update_check.card.download.tip")).clicked() {
                        act = Some(CardAct::Download);
                    }
                    let hide = cat.t("update_check.card.hide");
                    let name = cat.tf("update_check.card.hide.name", &[("v", r.version.as_str())]);
                    let resp = Button::secondary(&hide).show(ui, th);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
                    if resp.on_hover_text(cat.t("update_check.card.hide.tip")).clicked() {
                        act = Some(CardAct::Hide);
                    }
                });
            });
        });
    });
    act
}

/// Carries out a card button: Download opens the release page, Hide hides this version until a
/// newer one comes out.
pub fn run_card(app: &mut EditorApp, a: CardAct) {
    match a {
        CardAct::Download => {
            let url = notice_url();
            if open_url(&url).is_err() {
                let msg = format!("{} {url}", app.sh.cat.t("update_check.open_failed"));
                app.sh.toasts.push(Level::Warning, msg, None);
            }
        }
        CardAct::Hide => with(|st| {
            let v = st.release.as_ref().map(|r| r.version.clone());
            if let Some(v) = v {
                skip_version(st, &v);
            }
        }),
    }
}

fn start(st: &mut State, ctx: &egui::Context, manual: bool) {
    if st.job.is_some() {
        st.dialog |= manual;
        return;
    }
    if manual {
        st.dialog = true;
        st.result = None;
    }
    if !may_send(st) {
        // switched off for this build: nothing goes out, the dialog says why
        if manual {
            st.result = Some(unknown("update checks are switched off for this installation"));
        }
        return;
    }
    st.job_manual = manual;
    let (memo_now, cached) = (memo(st).clone(), st.release.clone());
    let slot: Slot = Arc::new(Mutex::new(None));
    st.job = Some(slot.clone());
    if st.rehearsal {
        return;
    }
    let ctx = ctx.clone();
    let (slot_w, slot_p, ctx_p) = (slot.clone(), slot.clone(), ctx.clone());
    let spawned = crate::jobs::spawn_guarded(
        "ri12-update",
        move || {
            let r = check(&http_get, env!("CARGO_PKG_VERSION"), &memo_now, cached.as_ref());
            *slot_w.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
            ctx.request_repaint();
        },
        move |msg| {
            *slot_p.lock().unwrap_or_else(|e| e.into_inner()) = Some((unknown(&msg), None));
            ctx_p.request_repaint();
        },
    );
    if spawned.is_err() {
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((unknown("no worker thread"), None));
    }
}

enum Act {
    Close,
    Check,
    Open(String),
    Skip(String),
}

const NOTES_MAX_H: f32 = 168.0;
const NOTES_SLOT: usize = 5_050;

/// What the dialog shows: one designed state per phase.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Idle,
    Checking,
    Current,
    Newer,
    Error,
}

pub fn phase(busy: bool, result: Option<&Outcome>) -> Phase {
    if busy {
        return Phase::Checking;
    }
    match result.map(|o| &o.status) {
        None => Phase::Idle,
        Some(Status::Current) => Phase::Current,
        Some(Status::Newer(_)) => Phase::Newer,
        Some(Status::Unknown(_)) => Phase::Error,
    }
}

/// Icon name, tone, title key, body key of a phase.
pub fn update_view(p: Phase) -> (&'static str, Tone, &'static str, &'static str) {
    match p {
        Phase::Idle => ("level-info", Tone::Neutral, "update_check.up.idle.title", "update_check.up.idle.body"),
        Phase::Checking => ("level-info", Tone::Accent, "update_check.up.checking.title", "update_check.up.checking.body"),
        Phase::Current => ("level-success", Tone::Success, "update_check.up.current.title", "update_check.up.current.body"),
        Phase::Newer => ("level-info", Tone::Accent, "update_check.up.newer.title", "update_check.up.newer.body"),
        Phase::Error => ("level-error", Tone::Danger, "update_check.up.error.title", "update_check.up.error.body"),
    }
}

/// Title and muted body of a phase, with the version, date and reason filled in.
pub fn phase_text(c: &Catalog, p: Phase, o: Option<&Outcome>) -> (String, String) {
    let (_, _, tk, bk) = update_view(p);
    let ver = env!("CARGO_PKG_VERSION");
    match (p, o.map(|o| &o.status)) {
        (Phase::Current, _) => (c.tf(tk, &[("v", ver)]), c.t(bk)),
        (Phase::Newer, Some(Status::Newer(r))) => {
            let body = if r.date.is_empty() {
                c.t("update_check.up.newer.nodate")
            } else {
                c.tf("update_check.date", &[("d", r.date.as_str())])
            };
            (c.tf(tk, &[("v", r.version.as_str())]), body)
        }
        (Phase::Error, Some(Status::Unknown(e))) => (c.t(tk), c.tf(bk, &[("e", e.as_str())])),
        _ => (c.t(tk), c.t(bk)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Primary {
    Check,
    Retry,
    Open,
    Close,
}

/// The one primary action of a phase; none while a check runs.
pub fn primary_for(p: Phase) -> Option<Primary> {
    match p {
        Phase::Idle => Some(Primary::Check),
        Phase::Checking => None,
        Phase::Current => Some(Primary::Close),
        Phase::Newer => Some(Primary::Open),
        Phase::Error => Some(Primary::Retry),
    }
}

pub fn primary_key(p: Primary) -> &'static str {
    match p {
        Primary::Check => "update_check.up.check",
        Primary::Retry => "update_check.up.retry",
        Primary::Open => "update_check.up.open",
        Primary::Close => "update_check.close",
    }
}

/// Status mark (icon or spinner), a title and a muted body.
fn state_row(ui: &mut egui::Ui, th: &Theme, p: Phase, title: &str, body: &str) {
    let (icon, tone, _, _) = update_view(p);
    ui.horizontal_top(|ui| {
        if p == Phase::Checking {
            spinner(ui, th);
        } else {
            let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(icon_size::LG), egui::Sense::hover());
            let col = tone.foreground(th.sem());
            let ctx = ui.ctx().clone();
            with_icons(&ctx, |ic| ic.paint(ui, icon, icon_size::LG as u32, r, col));
        }
        ui.add_space(space::SM);
        crate::ui_kit::column(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .font(th.font(Role::BodyStrong))
                        .color(th.c("text.primary")),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(body)
                        .font(th.font(Role::Body))
                        .color(th.c("text.secondary")),
                )
                .wrap(),
            );
        });
    });
}

/// First pass of a run: picks the after-update notes and remembers this version.
fn boot(st: &mut State) {
    st.booted = true;
    let cur = env!("CARGO_PKG_VERSION");
    let cached = load_release();
    let ran = settings(st).ran.clone();
    if whats_new_due(&ran, cur, cached.as_ref().map(|r| r.version.as_str())) {
        st.news = cached.clone();
    }
    st.release = cached.filter(|r| cmp_ver(&r.version, cur) == Some(Ordering::Greater));
    if ran != cur {
        let s = settings(st);
        s.ran = cur.to_string();
        save_settings(s);
    }
}

/// Release notes in a hairline box that scrolls past `NOTES_MAX_H`.
fn notes_box(ui: &mut egui::Ui, th: &Theme, cx: &crate::ai::ui::Cx, salt: &str, text: &str) {
    egui::Frame::new()
        .stroke(egui::Stroke::new(hairline(ui.ctx()), th.c("border.subtle")))
        .corner_radius(th.radius("md"))
        .inner_margin(egui::Margin::symmetric(space::MD as i8, space::SM as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt(salt)
                .max_height(NOTES_MAX_H)
                .show(ui, |ui| {
                    crate::ai::ui::md::answer(ui, cx, text, NOTES_SLOT);
                });
        });
}

/// Per frame: starts due checks, collects the answer, draws the update and "What's new" windows.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context) {
    let now = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let cur = env!("CARGO_PKG_VERSION");
    // a drawing tool is armed or a command runs: the mark in the editor stays away
    let quiet = {
        let select_on = !app.ed.tool_armed() && !app.ed.opening_mode;
        !(select_on && app.active_command().is_none())
    };
    let mut said: Vec<Note> = vec![];
    let (view, news) = with(|st| {
        if !st.booted {
            boot(st);
        }
        st.quiet = quiet;
        let (freq, last) = {
            let s = settings(st);
            (s.freq, s.last)
        };
        // whoever never chose is told first; the delay counts from then
        let up = if untold(st) {
            st.first_frame = None;
            0
        } else if crate::ai::render_off::capturing() {
            // a picture for the assistant has a clock of its own
            0
        } else {
            let t = ctx.input(|i| i.time);
            let last = st.last_frame.replace(t).unwrap_or(t);
            let first = st.first_frame.unwrap_or(t);
            // only the time counts in which the line in the corner could be read
            let hidden = st.note_here && !st.note && !st.note_closed && !chose(st);
            let first = if hidden { first + (t - last).max(0.0) } else { first };
            st.first_frame = Some(first);
            (t - first) as u64
        };
        let (auto, manual) = decide_at(freq, last, now, st.started, st.want_manual, up);
        if up >= AUTO_DELAY_SECS {
            st.started = true;
        } else if !st.started && freq != Freq::Never && may_send(st) {
            // an idle window draws no frames: wake once the delay is over
            ctx.request_repaint_after(Duration::from_secs(AUTO_DELAY_SECS - up));
        }
        st.want_manual = false;
        // an automatic check also waits for its day
        let go = auto && may_send(st) && take_day(st, now);
        if go || manual {
            start(st, ctx, manual);
        }
        let done = st
            .job
            .as_ref()
            .and_then(|j| j.lock().unwrap_or_else(|e| e.into_inner()).take());
        if let Some((o, etag)) = done {
            st.job = None;
            let m = memo(st);
            m.done(&o, etag, now);
            save_memo(m);
            if !matches!(o.status, Status::Unknown(_)) {
                settings(st).last = now;
                st.telling = false;
                st.floor = o.unfit_below.clone();
            }
            match &o.status {
                Status::Newer(r) => {
                    save_release(r);
                    st.release = Some(r.clone());
                    st.fresh |= st.job_manual;
                }
                Status::Current => {
                    // nothing newer any more: an older stored answer must not keep talking
                    st.release = None;
                    clear_release();
                }
                Status::Unknown(_) => {}
            }
            if st.job_manual {
                // the dialog announced it: the mark stays
                if let Status::Newer(r) = &o.status {
                    settings(st).seen = r.version.clone();
                    st.popup_hidden = Some(r.version.clone());
                }
                st.result = Some(o);
            } else {
                let (seen, skip) = {
                    let s = settings(st);
                    (s.seen.clone(), s.skip.clone())
                };
                said = notes(&o, &seen, st.unfit_told, cur, &skip);
                for n in &said {
                    match n {
                        Note::Newer(v) => settings(st).seen = v.clone(),
                        Note::Unfit { .. } => st.unfit_told = true,
                    }
                }
            }
            save_settings(settings(st));
        }
        (
            st.dialog.then(|| (st.job.is_some(), st.result.clone())),
            st.news.clone(),
        )
    });
    for n in said {
        if let Note::Unfit { version, floor } = n {
            let msg = app.sh.cat.tf(
                "update_check.toast.unfit",
                &[("v", version.as_str()), ("f", floor.as_str())],
            );
            app.sh.toasts.push(Level::Warning, msg, None);
        }
    }
    if let Some(r) = news {
        news_dialog(app, ctx, &r);
    }
    note(app, ctx, quiet);
    popup(app, ctx, quiet);
    if let Some((busy, result)) = view {
        dialog(app, ctx, busy, result);
    }
}

fn dialog(app: &mut EditorApp, ctx: &egui::Context, busy: bool, result: Option<Outcome>) {
    let cur = env!("CARGO_PKG_VERSION");
    let mut act: Option<Act> = None;
    let mut skip_hit = false;
    let mut open = true;
    let ph = phase(busy, result.as_ref());
    {
        let th = &app.sh.theme;
        let c = &app.sh.cat;
        let cx = crate::ai::ui::Cx {
            th,
            cat: c,
            ed: &app.ed,
            view3d: false,
            palette_open: false,
        };
        let title = c.t("update_check.dialog.title");
        kit::Dialog::new("ri12.update", title, kit::DialogSize::Form)
            .open(&mut open)
            .show(ctx, |ui| {
                let (head, sub) = phase_text(c, ph, result.as_ref());
                state_row(ui, th, ph, &head, &sub);
                let newer = match result.as_ref().map(|o| &o.status) {
                    Some(Status::Newer(r)) => Some(r),
                    _ => None,
                };
                if let Some(r) = newer.filter(|r| !r.summary.is_empty()) {
                    ui.add_space(space::MD);
                    notes_box(ui, th, &cx, "ux50e.notes", &r.summary);
                }
                if let Some(f) = result.as_ref().and_then(|o| o.unfit_below.as_ref()) {
                    ui.add_space(space::MD);
                    let text = c.tf("update_check.unfit", &[("v", cur), ("f", f.as_str())]);
                    kit::banner::banner(ui, th, Tone::Warning, |ui| {
                        // the banner is a row: the text wraps in a column beside its icon
                        ui.with_layout(egui::Layout::top_down(ddc_ui::i18n::text_align()), |ui| {
                            ui.set_width(ui.available_width());
                            card_text(ui, th, Role::Body, "text.primary", &text);
                        });
                    });
                }
                ui.add_space(space::SM);
                match newer {
                    Some(r) if ph == Phase::Newer => {
                        kit::dialog_footer_split(
                            ui,
                            |ui| {
                                // tertiary: a quiet text button away from the primary
                                skip_hit = Button::quiet(&c.t("update_check.skip")).show(ui, th).clicked();
                            },
                            |ui| {
                                let dl = c.tf("update_check.up.download", &[("v", r.version.as_str())]);
                                if Button::primary(&dl).show(ui, th).clicked() {
                                    act = Some(Act::Open(r.url.clone()));
                                }
                                if Button::secondary(&c.t("update_check.later")).show(ui, th).clicked() {
                                    act = Some(Act::Close);
                                }
                            },
                        );
                    }
                    _ => {
                        let prim = primary_for(ph);
                        kit::dialog_footer(ui, |ui| {
                            if let Some(p) = prim {
                                let label = c.t(primary_key(p));
                                if Button::primary(&label).show(ui, th).clicked() {
                                    act = Some(match (p, newer) {
                                        (Primary::Open, Some(r)) => Act::Open(r.url.clone()),
                                        (Primary::Close, _) => Act::Close,
                                        _ => Act::Check,
                                    });
                                }
                            }
                            if prim != Some(Primary::Close)
                                && Button::secondary(&c.t("update_check.close")).show(ui, th).clicked()
                            {
                                act = Some(Act::Close);
                            }
                        });
                    }
                }
            });
    }
    if skip_hit {
        if let Some(Status::Newer(r)) = result.as_ref().map(|o| &o.status) {
            act = Some(Act::Skip(r.version.clone()));
        }
    }
    if !open {
        act = Some(Act::Close);
    }
    match act {
        Some(Act::Check) => with(|st| start(st, ctx, true)),
        Some(Act::Close) => with(|st| st.dialog = false),
        Some(Act::Skip(v)) => with(|st| skip_version(st, &v)),
        Some(Act::Open(url)) => {
            if open_url(&url).is_err() {
                let msg = format!("{} {url}", app.sh.cat.t("update_check.open_failed"));
                app.sh.toasts.push(Level::Warning, msg, None);
            }
        }
        None => {}
    }
}

/// Once after an update: this version's notes, calm, one button.
fn news_dialog(app: &mut EditorApp, ctx: &egui::Context, r: &Release) {
    let mut open = true;
    let mut done = false;
    {
        let th = &app.sh.theme;
        let c = &app.sh.cat;
        let cx = crate::ai::ui::Cx {
            th,
            cat: c,
            ed: &app.ed,
            view3d: false,
            palette_open: false,
        };
        let v = r.version.as_str();
        let title = c.tf("update_check.news.title", &[("v", v)]);
        kit::Dialog::new("ri12.news", title, kit::DialogSize::Form)
            .open(&mut open)
            .show(ctx, |ui| {
                let sub = if r.date.is_empty() {
                    c.tf("update_check.news.body", &[("v", v)])
                } else {
                    format!(
                        "{} {}",
                        c.tf("update_check.news.body", &[("v", v)]),
                        c.tf("update_check.date", &[("d", r.date.as_str())])
                    )
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(sub)
                            .font(th.font(Role::Body))
                            .color(th.c("text.secondary")),
                    )
                    .wrap(),
                );
                ui.add_space(space::MD);
                notes_box(ui, th, &cx, "ri12.news.notes", &r.summary);
                ui.add_space(space::SM);
                kit::dialog_footer(ui, |ui| {
                    if Button::primary(&c.t("update_check.news.done")).show(ui, th).clicked() {
                        done = true;
                    }
                });
            });
    }
    if !open || done {
        with(|st| st.news = None);
    }
}

/// The release the screenshot scenes and the layout probe show.
fn demo_release() -> Release {
    Release {
        version: "9.0.0".into(),
        date: "2026-11-20".into(),
        summary: "- **AI** in 45 languages\n- Drawings in your language\n- Faster section views on large models\n- Fixes in IFC export".into(),
        url: String::new(),
    }
}

/// The once-after-update notes of the demo release, drawn alone (layout contract).
#[cfg(test)]
pub(crate) fn news_layout_frame(app: &mut EditorApp, ctx: &egui::Context) {
    news_dialog(app, ctx, &demo_release());
}

/// Screenshot scene of a newer release: `toast`, `start` (the popup on the start screen), `dialog`, `news`, `card` (start card and
/// `mark` (the editor corner), `hidden` (after Hide), `first` or `note` (a new user on
/// the start screen or with a file, no release); ui-shot `update-demo`; start, card, hidden and first open the start window.
pub fn demo(app: &mut EditorApp, scene: &str) -> Result<(), String> {
    if !["toast", "start", "dialog", "news", "card", "mark", "hidden", "first", "note"].contains(&scene) {
        return Err("update-demo toast|start|dialog|news|card|mark|hidden|first|note".into());
    }
    let rel = demo_release();
    with(|st| {
        st.started = true;
        st.booted = true;
        st.forced = true;
        st.card_forced = scene == "card";
        let skip = if scene == "hidden" { "9.0.0" } else { "" };
        st.settings = Some(Settings { seen: "9.0.0".into(), skip: skip.into(), ..Settings::default() });
        let new_user = ["first", "note"].contains(&scene);
        if new_user {
            st.settings = Some(Settings { freq: Freq::Startup, ..Settings::default() });
            (st.asked, st.told) = (Some(false), Some(false));
        }
        st.release = (!new_user).then(|| rel.clone());
        st.dialog = scene == "dialog";
        st.result = Some(Outcome { status: Status::Newer(rel.clone()), unfit_below: Some("2.0.0".into()) });
        st.news = (scene == "news").then(|| rel.clone());
        (st.popup, st.popup_hidden) = (None, None);
    });
    // start, card, hidden and first are the start window; mark is the editor corner
    if ["start", "card", "hidden", "first"].contains(&scene) {
        app.prefs.onboarded = true;
        app.open_start();
    }
    Ok(())
}

/// Clears what [`demo`] seeded.
pub fn demo_reset() {
    with(|st| {
        (st.dialog, st.result, st.news, st.release) = (false, None, None, None);
        (st.forced, st.card_forced, st.asked, st.told) = (false, false, None, None);
        (st.telling, st.note, st.note_here, st.note_closed) = (false, false, false, false);
        (st.popup, st.popup_hidden, st.popup_told) = (None, None, None);
    });
}

#[cfg(test)]
thread_local!(pub(crate) static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) });

/// Tests start no browser: the address is noted.
#[cfg(test)]
pub fn open_url(url: &str) -> std::io::Result<()> {
    OPENED.with(|o| o.borrow_mut().push(url.to_string()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A GitHub "latest release" answer.
    fn gh(tag: &str, notes: &str) -> String {
        serde_json::json!({
            "tag_name": tag,
            "html_url": format!("{RELEASES}tag/{tag}"),
            "body": notes,
            "published_at": "2026-11-01T09:30:00Z",
            "draft": false,
            "prerelease": false,
        })
        .to_string()
    }

    #[test]
    fn the_installers_starting_value_holds_until_the_user_chooses() {
        let off = preset_in("\u{feff}freq=never\r\n");
        assert_eq!(off, Some(Freq::Never));
        assert_eq!(starting(Freq::Never, false, off), Freq::Never);
        assert_eq!(starting(Freq::Startup, false, off), Freq::Never);
        let asks = decide_at(starting(Freq::Never, false, off), 0, 100, false, false, AUTO_DELAY_SECS);
        assert_eq!(asks, (false, false), "unticked: no request");
        assert_eq!(starting(Freq::Weekly, true, off), Freq::Weekly, "the user's own choice wins");
        assert_eq!(starting(Freq::Never, true, preset_in("freq=startup")), Freq::Never);
        assert_eq!(starting(Freq::Never, false, None), Freq::Startup);
        assert_eq!(preset_in("nonsense"), None);
        let mut s = Settings { freq: Freq::Never, ..Settings::default() };
        assert!(choose(&mut s, Freq::Never, false), "the first choice is written though nothing moved");
        assert!(!choose(&mut s, Freq::Never, true));
        assert!(choose(&mut s, Freq::Daily, true) && s.freq == Freq::Daily);
    }

    #[test]
    fn unreachable_is_unknown_not_current() {
        let down = |_: &str, _: &str| Err::<Reply, String>("connection refused".into());
        let (o, etag) = check(&down, "1.2.3", &Memo::default(), None);
        assert!(matches!(o.status, Status::Unknown(_)));
        assert_ne!(o.status, Status::Current);
        assert_eq!(etag, None);
        let web = gh("v1.6.2-web.1", "");
        for body in ["", "not json", "{}", r#"{"tag_name":"x.y"}"#, web.as_str()] {
            let o = evaluate("1.2.3", body);
            assert!(matches!(o.status, Status::Unknown(_)), "{body}");
        }
    }

    #[test]
    fn a_floor_in_an_outcome_still_warns() {
        let o = Outcome { status: Status::Current, unfit_below: Some("1.3.0".into()) };
        let n = notes(&o, "", false, "1.2.3", "");
        assert!(matches!(n.as_slice(), [Note::Unfit { .. }]));
        assert!(evaluate("1.2.3", &gh("v2.0.0", "")).unfit_below.is_none(), "GitHub names no floor");
    }

    #[test]
    fn request_names_nothing_but_the_project() {
        let seen = RefCell::new(vec![]);
        let f = |u: &str, e: &str| {
            seen.borrow_mut().push((u.to_string(), e.to_string()));
            Err::<Reply, String>("x".into())
        };
        let memo = Memo { etag: "W/\"abc\"".into(), current: true, ..Memo::default() };
        check(&f, "1.2.3", &memo, None);
        check(&f, "1.2.3", &Memo { etag: "W/\"abc\"".into(), ..Memo::default() }, None);
        let seen = seen.borrow();
        assert_eq!(seen[0].0, ENDPOINT);
        assert!(!ENDPOINT.contains('?'), "no query: no version, system or install kind");
        assert!(ENDPOINT.starts_with("https://api.github.com/repos/datadrivenconstruction/OpenConstructionDesign/"));
        assert_eq!(seen[0].1, "W/\"abc\"", "the stored answer is asked about again");
        assert_eq!(seen[1].1, "", "no ETag without an answer to repeat");
        assert!(!USER_AGENT.chars().any(|c| c.is_ascii_digit()), "bare agent: no version");
    }

    #[test]
    fn not_modified_repeats_the_stored_answer() {
        let r = Release { version: "1.3.0".into(), date: String::new(), summary: "- a".into(), url: String::new() };
        let f = |_: &str, _: &str| Ok::<Reply, String>(Reply::NotModified);
        assert_eq!(check(&f, "1.2.3", &Memo::default(), Some(&r)).0.status, Status::Newer(r.clone()));
        assert_eq!(check(&f, "1.3.0", &Memo::default(), Some(&r)).0.status, Status::Current);
        assert_eq!(check(&f, "1.2.3", &Memo::default(), None).0.status, Status::Current);
    }

    #[test]
    fn newer_reply_has_release_details() {
        let b = gh("v1.3.0", "# Release\n## What is new\n- Faster **drawings**\n- [Fixes](https://evil.test/x) in <b>IFC</b>\n## Downloads\n- not this");
        let Status::Newer(r) = evaluate("1.2.3", &b).status else {
            panic!("expected newer");
        };
        assert_eq!((r.version.as_str(), r.date.as_str()), ("1.3.0", "2026-11-01"));
        assert_eq!(r.url, format!("{RELEASES}tag/v1.3.0"));
        assert_eq!(r.summary, "- Faster drawings\n- Fixes in IFC");
        assert_eq!(evaluate("1.3.0", &b).status, Status::Current, "same version shows nothing");
        assert_eq!(evaluate("1.10.0", &b).status, Status::Current, "downgrade never offered");
        assert!(matches!(evaluate("1.2.3", &gh("1.3.0", "")).status, Status::Newer(r) if r.version == "1.3.0"));
    }

    #[test]
    fn only_stable_desktop_releases_count() {
        for (tag, extra) in [
            ("v1.6.2-web.1", ""),
            ("v1.7.0-beta.1", ""),
            ("nightly", ""),
            ("v1.7.0", r#","draft":true"#),
            ("v1.7.0", r#","prerelease":true"#),
        ] {
            let b = format!(r#"{{"tag_name":"{tag}"{extra}}}"#);
            assert!(matches!(evaluate("1.6.2", &b).status, Status::Unknown(_)), "{tag}{extra}");
        }
        // a build that is itself a pre-release is offered the final release of its line
        assert!(matches!(evaluate("1.7.0-beta.1", &gh("v1.7.0", "")).status, Status::Newer(_)));
        assert_eq!(evaluate("1.7.0", &gh("v1.7.0", "")).status, Status::Current);
    }

    #[test]
    fn versions_compare_with_pre_release_rules() {
        use Ordering::*;
        for (a, b, o) in [
            ("1.7.0", "1.7.0-beta.1", Greater),
            ("1.7.0-beta.2", "1.7.0-beta.10", Less),
            ("1.7.0-beta", "1.7.0-beta.1", Less),
            ("1.7.0-1", "1.7.0-beta", Less),
            ("1.7.0+x", "1.7.0", Equal),
            ("v1.7", "1.7.0", Equal),
            ("1.10.0", "1.9.9", Greater),
        ] {
            assert_eq!(cmp_ver(a, b), Some(o), "{a} {b}");
        }
        for bad in ["", "v", "1..2", "1.2.3.4.5", "1.2.x", "+1.2", "1.2-", "99999999999.1"] {
            assert_eq!(cmp_ver(bad, "1.0.0"), None, "{bad}");
        }
    }

    #[test]
    fn notes_are_plain_short_and_only_from_the_news_heading() {
        assert_eq!(whats_new("no heading\n- a"), "");
        let long = format!("## What's new\n- {}", "word ".repeat(60));
        let w = whats_new(&long);
        assert!(w.chars().count() <= 2 + NEWS_LINE_MAX && w.ends_with('\u{2026}'));
        let many: String = (0..30).map(|i| format!("- n{i}\n")).collect();
        assert_eq!(whats_new(&format!("## What is new\n{many}")).lines().count(), NEWS_LINES);
        let w = whats_new("## What is new\n- <script>alert(1)</script>x \u{202e}rtl https://evil.test/a www.evil.test ok\r\n");
        assert!(!w.contains(['<', '>', '\u{202e}']) && !w.contains("evil"), "{w}");
        assert_eq!(card_lines("- one\n\n# h\n- two\n- three\n- four\n- five"), ["one", "two", "three", "four"]);
        let c = card_lines(&format!("- {}", "x".repeat(300)));
        assert_eq!(c[0].chars().count(), CARD_LINE_MAX);
        assert!(card_lines("").is_empty());
    }

    #[test]
    fn release_page_stays_on_our_releases() {
        for bad in [
            "http://github.com/datadrivenconstruction/OpenConstructionDesign/releases/tag/v1",
            "https://github.com/evil/OpenConstructionDesign/releases/tag/v1",
            "https://github.com.evil.test/datadrivenconstruction/OpenConstructionDesign/releases/",
            "https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/tag/a b",
            "https://github.com/datadrivenconstruction/OpenConstructionDesign/issues/1",
            "javascript:alert(1)",
        ] {
            assert_eq!(safe_release_url(bad), None, "{bad}");
        }
        assert!(safe_release_url(&format!("{RELEASES}tag/v1.7.0")).is_some());
        let b = r#"{"tag_name":"v9.0.0","html_url":"https://evil.test/x"}"#;
        let Status::Newer(r) = evaluate("1.2.3", b).status else { panic!() };
        assert_eq!(r.url, format!("{RELEASES}latest"));
    }

    #[test]
    fn net_memo_waits_a_day_after_an_answer_and_after_a_failure() {
        let mut m = Memo::default();
        assert!(m.due(5), "never asked");
        let ok = evaluate("1.2.3", &gh("v1.2.3", ""));
        m.done(&ok, Some("W/\"e\"".into()), 1_000);
        assert!(!m.due(1_000 + DAY - 1) && m.due(1_000 + DAY));
        assert_eq!((m.etag.as_str(), m.current), ("W/\"e\"", true));
        let bad = unknown("x");
        let t = 10 * DAY;
        for n in 0..8 {
            m.done(&bad, None, t);
            assert!(!m.due(t + 1) && !m.due(t + 3_600) && !m.due(t + DAY - 1) && m.due(t + DAY), "failure {n}");
        }
        assert!(!m.due(t - 1) && !m.due(t - DAY + 1), "a clock set back a little is no new day");
        assert!(m.due(t - DAY), "a clock that was far ahead does not end the checks for good");
        assert_eq!(m.etag, "W/\"e\"", "a failure keeps the stored answer");
        assert_eq!(Memo::parse(&m.text()), m);
        assert_eq!(Memo::parse("etag=\u{1}bad\ntried=x\nfails=2\n"), Memo::default(), "a file of an older version");
    }

    #[test]
    fn env_switch_spellings() {
        for on in ["1", "true", "YES", " on "] {
            assert!(env_flag_on(on), "{on}");
        }
        for off in ["", "0", "false", "no"] {
            assert!(!env_flag_on(off), "{off}");
        }
    }

    #[test]
    fn the_automatic_check_waits_a_minute_after_launch() {
        assert_eq!(decide_at(Freq::Startup, 0, 100, false, false, 0), (false, false), "nothing at launch");
        assert_eq!(decide_at(Freq::Daily, 0, 100, false, false, AUTO_DELAY_SECS - 1).0, false);
        assert_eq!(decide_at(Freq::Startup, 0, 100, false, false, AUTO_DELAY_SECS), (true, false));
        assert_eq!(decide_at(Freq::Never, 0, 100, false, false, 600), (false, false), "off stays off");
        assert_eq!(decide_at(Freq::Never, 0, 100, false, true, 0), (false, true), "Help > Check now is at once");
        assert!(AUTO_DELAY_SECS >= 60);
    }

    #[test]
    fn frequency_and_manual_rules() {
        let day = DAY;
        assert_eq!(decide(Freq::Never, 0, 100, false, false), (false, false));
        assert_eq!(decide(Freq::Never, 0, 100, false, true), (false, true));
        assert_eq!(decide(Freq::Startup, 50, 60, false, false), (true, false));
        assert_eq!(decide(Freq::Startup, 50, 60, true, false), (false, false));
        assert_eq!(decide(Freq::Daily, 1000, 1000 + day - 1, false, false).0, false);
        assert_eq!(decide(Freq::Daily, 1000, 1000 + day, false, false).0, true);
        assert_eq!(decide(Freq::Weekly, 1000, 1000 + 6 * day, false, false).0, false);
        assert_eq!(decide(Freq::Weekly, 0, 5, false, false).0, true);
        assert_eq!(decide(Freq::Daily, 9000, 10, false, false).0, true);
    }

    #[test]
    fn silent_when_nothing_new() {
        let cur = evaluate("1.2.3", &gh("v1.2.3", ""));
        assert!(notes(&cur, "", false, "1.2.3", "").is_empty());
        let down = unknown("offline");
        assert!(notes(&down, "", false, "1.2.3", "").is_empty());
        let new = evaluate("1.2.3", &gh("v1.3.0", ""));
        assert_eq!(notes(&new, "", false, "1.2.3", ""), vec![Note::Newer("1.3.0".into())]);
        assert!(notes(&new, "1.3.0", false, "1.2.3", "").is_empty());
    }

    #[test]
    fn settings_round_trip_and_default_off() {
        assert_eq!(Settings::default().freq, Freq::Never);
        let s = Settings {
            freq: Freq::Weekly,
            last: 77,
            seen: "1.3.0".into(),
            skip: "1.3.0".into(),
            ran: "1.2.3".into(),
        };
        assert_eq!(Settings::parse(&s.text()), s);
        assert_eq!(Settings::parse("freq=hourly\nlast=x\njunk").freq, Freq::Never);
        // a file written before skip/ran existed still loads
        let old = Settings::parse("freq=weekly\nlast=77\nseen=1.3.0\n");
        assert_eq!((old.freq, old.last, old.seen.as_str()), (Freq::Weekly, 77, "1.3.0"));
        assert!(old.skip.is_empty() && old.ran.is_empty());
    }

    #[test]
    fn skipped_version_is_not_announced_and_has_no_pill() {
        let new = evaluate("1.2.3", &gh("v1.3.0", ""));
        assert!(notes(&new, "", false, "1.2.3", "1.3.0").is_empty());
        let newer = evaluate("1.2.3", &gh("v1.4.0", ""));
        assert_eq!(notes(&newer, "1.3.0", false, "1.2.3", "1.3.0"), vec![Note::Newer("1.4.0".into())]);
        assert_eq!(pending("1.3.0", "", "1.2.3").as_deref(), Some("1.3.0"));
        assert_eq!(pending("1.3.0", "1.3.0", "1.2.3"), None);
        assert_eq!(pending("1.3.0", "", "1.3.0"), None, "gone once updated");
        assert_eq!(pending("", "", "1.2.3"), None);
    }

    #[test]
    fn whats_new_only_after_an_upgrade_with_cached_notes() {
        assert!(!whats_new_due("", "1.3.0", Some("1.3.0")), "fresh install");
        assert!(whats_new_due("1.2.3", "1.3.0", Some("1.3.0")), "upgrade");
        assert!(!whats_new_due("1.3.0", "1.3.0", Some("1.3.0")), "same version");
        assert!(!whats_new_due("1.2.3", "1.3.0", None), "no notes cached");
        assert!(!whats_new_due("1.2.3", "1.3.0", Some("1.4.0")), "notes of another version");
        assert!(!whats_new_due("1.4.0", "1.3.0", Some("1.3.0")), "downgrade");
    }

    #[test]
    fn cached_release_round_trips_and_stays_on_our_host() {
        let r = Release {
            version: "1.3.0".into(),
            date: "2026-11-01".into(),
            summary: "- Faster\n- Fixes".into(),
            url: format!("{RELEASES}tag/v1.3.0"),
        };
        assert_eq!(release_parse(&release_text(&r)), Some(r.clone()));
        let bad = Release { url: "https://evil.test/x".into(), ..r };
        assert_eq!(release_parse(&release_text(&bad)).unwrap().url, "");
        assert_eq!(release_parse("{}"), None);
        assert_eq!(release_parse("junk"), None);
    }

    #[test]
    fn toast_line_is_the_first_bullet_in_plain_text() {
        assert_eq!(highlight("## 1.3\n- **AI** in [45 languages](https://x)\n- b"), "AI in 45 languages");
        assert_eq!(highlight("Faster drawings.\n\n- later"), "later");
        assert_eq!(highlight("# Title\nFaster `drawings`."), "Faster drawings.");
        assert_eq!(highlight(""), "");
        let long = highlight(&format!("- {}", "word ".repeat(40)));
        assert!(long.chars().count() <= HIGHLIGHT_MAX && long.ends_with('\u{2026}'));
    }

    #[test]
    fn toast_actions_dispatch_to_their_choices() {
        for c in cats() {
            let a = toast_actions(&c);
            assert_eq!(a.iter().filter(|a| a.primary).count(), 1);
            assert!(a[0].primary, "What's new leads");
            let acts: Vec<_> = a.iter().map(|a| toast_act(&a.command)).collect();
            assert_eq!(acts, [Some(ToastAct::News), Some(ToastAct::Download), Some(ToastAct::Settings)]);
            for x in &a {
                assert!(x.command.starts_with(CMD_PREFIX));
                assert!(!x.label.is_empty() && !x.label.starts_with("update_check"), "{}", x.label);
            }
        }
        assert_eq!(toast_act("update.other"), None);
        assert_eq!(toast_act("edit.undo"), None);
    }

    fn on_grid(v: f32) -> bool {
        v > 0.0 && (v / ddc_ui::theme::space::XS).fract() == 0.0
    }

    /// `over` (premultiplied, as egui keeps it) composited on opaque `under`.
    fn over(under: egui::Color32, top: egui::Color32) -> egui::Color32 {
        let k = 1.0 - top.a() as f32 / 255.0;
        let ch = |u: u8, t: u8| (t as f32 + u as f32 * k).round().min(255.0) as u8;
        egui::Color32::from_rgb(ch(under.r(), top.r()), ch(under.g(), top.g()), ch(under.b(), top.b()))
    }

    #[test]
    fn pill_metrics_are_tokens_on_the_4pt_grid() {
        use ddc_ui::theme::{control, ribbon, space};
        for v in [pill::H, pill::INSET_Y, pill::PAD_START, pill::DOT, pill::GAP, pill::TEXT_X, pill::PAD_END] {
            assert!(on_grid(v), "{v} off the 4-pt grid");
        }
        assert_eq!(pill::H, control::HIT_MIN, "a full pointer target");
        assert_eq!(pill::INSET_Y * 2.0 + pill::H, ribbon::TAB_H, "centred in the tab strip");
        assert_eq!(pill::RADIUS * 2.0, pill::H, "fully round ends");
        assert_eq!(pill::TEXT_X, pill::PAD_START + pill::DOT + pill::GAP);
        assert_eq!(pill::width(41.3), pill::TEXT_X + 42.0 + pill::PAD_END, "whole points");
        assert!(pill::PAD_END > pill::PAD_START - space::XS, "text side not tighter than the dot side");
        assert_eq!(NOTES_MAX_H % space::XS, 0.0);
    }

    #[test]
    fn pill_reads_in_both_themes_at_rest_hover_and_press() {
        for mode in [ddc_ui::Mode::Light, ddc_ui::Mode::Dark] {
            let th = Theme::new(mode, ddc_ui::Density::Compact);
            for (hover, pressed) in [(0.0, false), (1.0, false), (1.0, true)] {
                let (bg, top, fg) = pill_colors(&th, hover, pressed);
                let fill = over(bg, top);
                let r = ddc_ui::theme::contrast(fg, fill);
                assert!(r >= 4.5, "{mode:?} hover={hover} pressed={pressed}: {r:.2}");
                // the pill stands apart from the panel it sits on
                assert_ne!(fill, th.c("bg.panel"));
            }
        }
    }

    #[test]
    fn hairline_is_one_device_pixel() {
        for ppp in [1.0f32, 1.25, 1.5, 2.0] {
            assert!((hairline_at(ppp) * ppp - 1.0).abs() < 1e-6, "{ppp}");
        }
    }

    /// Light/dark at 1x and 2x into `update_shots` of the temp folder (run with --ignored).
    #[cfg(feature = "gui")]
    #[test]
    #[ignore]
    fn shots_update() {
        let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
            .expect("graphics adapter");
        let rs = crate::shot::render_state(pick).unwrap();
        let dir = std::env::temp_dir().join("update_shots");
        std::fs::create_dir_all(&dir).unwrap();
        let rel = Release {
            version: "9.0.0".into(),
            date: "2026-11-20".into(),
            summary: "- **AI** in 45 languages\n- Drawings in your language\n- Faster section views on large models\n- Fixes in IFC export".into(),
            url: String::new(),
        };
        for theme in ["light", "dark"] {
            for scale in [1.0f32, 2.0] {
                for scene in ["toast", "dialog", "news"] {
                    with(|st| {
                        st.started = true;
                        st.booted = true;
                        st.forced = true;
                        st.settings = Some(Settings { seen: "9.0.0".into(), ..Settings::default() });
                        st.release = Some(rel.clone());
                        st.dialog = scene == "dialog";
                        st.result = Some(Outcome { status: Status::Newer(rel.clone()), unfit_below: Some("2.0.0".into()) });
                        st.news = (scene == "news").then(|| rel.clone());
                    });
                    let ed = crate::editor::Editor::new_in_memory().unwrap();
                    let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
                    app.prefs.theme = theme.into();
                    let ctx = egui::Context::default();
                    let size = ((1200.0 * scale) as u32, (720.0 * scale) as u32);
                    let px = crate::shot::frame(&rs, &ctx, size, scale, 8, None, |c, _| {
                        app.ui(c, Some(&rs));
                        // the shell owner places the pill at the tab row's end; shown here
                        egui::Area::new(egui::Id::new("shot.pill"))
                            .fixed_pos(egui::pos2(720.0, 40.0 + pill::INSET_Y))
                            .order(egui::Order::Foreground)
                            .show(c, |ui| badge(ui, &app.sh.theme, &app.sh.cat));
                    });
                    let name = format!("{scene}_{theme}_{scale}x.png");
                    crate::shot::save_png(&dir.join(name), size, &px).unwrap();
                }
            }
        }
        with(|st| *st = FRESH);
    }

    /// The notice in every state: start card, question card and editor mark, light and dark,
    /// en/de/es/ar, 320 to 1920 points wide, into `update_notice_shots` of the temp folder.
    #[cfg(feature = "gui")]
    #[test]
    #[ignore]
    fn shots_notice() {
        use ddc_ui::Lang;
        let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
            .expect("graphics adapter");
        let rs = crate::shot::render_state(pick).unwrap();
        let dir = std::env::temp_dir().join("update_notice_shots");
        std::fs::create_dir_all(&dir).unwrap();
        for (lang, code) in [(Lang::En, "en"), (Lang::De, "de"), (Lang::Es, "es"), (Lang::Ar, "ar")] {
            for theme in ["light", "dark"] {
                for w in [320u32, 480, 768, 1280, 1920] {
                    for scene in ["card", "mark", "hidden"] {
                        let ed = crate::editor::Editor::new_in_memory().unwrap();
                        let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
                        app.prefs.theme = theme.into();
                        app.prefs.onboarded = true;
                        app.set_lang(lang);
                        demo(&mut app, scene).unwrap();
                        let ctx = egui::Context::default();
                        let size = (w, if w < 500 { 900 } else { 800 });
                        let px = crate::shot::frame(&rs, &ctx, size, 1.0, 8, None, |c, _| {
                            app.ui(c, Some(&rs));
                        });
                        crate::shot::save_png(&dir.join(format!("{scene}_{code}_{theme}_{w}.png")), size, &px).unwrap();
                        demo_reset();
                    }
                }
            }
        }
    }

    #[test]
    fn new_strings_exist_in_both_languages() {
        for c in cats() {
            for k in [
                "update_check.toast.title",
                "update_check.badge",
                "update_check.badge.tip",
                "update_check.up.download",
                "update_check.news.title",
                "update_check.news.body",
            ] {
                let t = c.tf(k, &[("v", "9.9.9")]);
                assert!(t.contains("9.9.9") && !t.contains('{'), "{k}: {t}");
            }
            for k in ["update_check.later", "update_check.skip", "update_check.news.done"] {
                assert_ne!(c.t(k), k);
            }
        }
    }

    fn newer_outcome() -> Outcome {
        evaluate("1.2.3", &gh("v1.3.0", "## What is new\n- Fixes"))
    }

    fn cats() -> [Catalog; 2] {
        [Catalog::new(ddc_ui::Lang::En), Catalog::new(ddc_ui::Lang::Ru)]
    }

    #[test]
    fn phase_follows_job_and_result() {
        assert_eq!(phase(false, None), Phase::Idle);
        assert_eq!(phase(true, None), Phase::Checking);
        assert_eq!(phase(true, Some(&newer_outcome())), Phase::Checking);
        assert_eq!(phase(false, Some(&newer_outcome())), Phase::Newer);
        assert_eq!(phase(false, Some(&unknown("x"))), Phase::Error);
        let cur = evaluate("1.2.3", &gh("v1.2.3", ""));
        assert_eq!(phase(false, Some(&cur)), Phase::Current);
    }

    #[test]
    fn every_phase_renders_text_in_both_languages() {
        let feed = gh(&format!("v{}", env!("CARGO_PKG_VERSION")), "");
        let cur = evaluate(env!("CARGO_PKG_VERSION"), &feed);
        let cases = [
            (Phase::Idle, None),
            (Phase::Checking, None),
            (Phase::Current, Some(cur)),
            (Phase::Newer, Some(newer_outcome())),
            (Phase::Error, Some(unknown("connection refused"))),
        ];
        for c in cats() {
            for (p, o) in &cases {
                let (_, _, tk, bk) = update_view(*p);
                let (title, body) = phase_text(&c, *p, o.as_ref());
                assert!(!title.is_empty() && !body.is_empty(), "{p:?}");
                assert_ne!(title, tk, "missing title {tk}");
                assert_ne!(body, bk, "missing body {bk}");
                assert!(!title.contains('{') && !body.contains('{'), "{p:?}");
            }
        }
        let [en, ru] = cats();
        let o = newer_outcome();
        let (t_en, b_en) = phase_text(&en, Phase::Newer, Some(&o));
        let (t_ru, _) = phase_text(&ru, Phase::Newer, Some(&o));
        assert!(t_en.contains("1.3.0") && t_ru.contains("1.3.0"));
        assert!(b_en.contains("2026-11-01"));
        assert_ne!(t_en, t_ru);
    }

    #[test]
    fn error_shows_reason_and_retry() {
        let o = unknown("connection refused");
        for c in cats() {
            let (_, body) = phase_text(&c, Phase::Error, Some(&o));
            assert!(body.contains("connection refused"));
            assert!(!c.t(primary_key(Primary::Retry)).contains("update_check"));
        }
        assert_eq!(primary_for(Phase::Error), Some(Primary::Retry));
    }

    #[test]
    fn one_primary_per_state() {
        assert_eq!(primary_for(Phase::Checking), None);
        assert_eq!(primary_for(Phase::Newer), Some(Primary::Open));
        assert_eq!(primary_for(Phase::Current), Some(Primary::Close));
        assert_eq!(primary_for(Phase::Idle), Some(Primary::Check));
        for p in [Primary::Check, Primary::Retry, Primary::Open, Primary::Close] {
            for c in cats() {
                let t = c.t(primary_key(p));
                assert!(!t.is_empty() && t != primary_key(p), "{p:?}");
            }
        }
    }

    #[test]
    fn dialog_closes_on_escape() {
        let src = include_str!("update.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        assert!(code.contains("DialogSize::Form") && code.contains(".open(&mut open)"));
    }

    #[test]
    fn dialog_uses_kit_only() {
        let src = include_str!("update.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        for bad in [
            "ui.checkbox(",
            "egui::Button::new",
            "add_space(1",
            "add_space(2",
            "add_space(4",
            "add_space(6",
            "add_space(8",
            "set_width(420",
            "ui.spinner(",
            "shell_kit::",
        ] {
            assert!(!code.contains(bad), "raw widget left: {bad}");
        }
    }

    #[test]
    fn the_day_is_read_strictly() {
        for (s, want) in [
            ("2026-12-03T15:00:46Z", "2026-12-03"),
            ("2024-02-29T00:00:00Z", "2024-02-29"),
            ("2026-02-29T00:00:00Z", ""),
            ("2026-13-01T00:00:00Z", ""),
            ("2026-12-03 15:00:46", ""),
            ("2026-12-03T15:00:46+01:00", ""),
            ("2026-12-03T25:00:46Z", ""),
            ("26-12-03T15:00:46Z", ""),
            ("2026-12-0\u{0661}T15:00:46Z", ""),
            ("", ""),
        ] {
            assert_eq!(release_day(s), want, "{s}");
        }
        let mut v: serde_json::Value = serde_json::from_str(&gh("v1.3.0", "")).unwrap();
        v["published_at"] = "yesterday".into();
        let Status::Newer(r) = evaluate("1.2.3", &v.to_string()).status else { panic!() };
        assert_eq!(r.date, "", "no date when it does not parse");
    }

    /// A saved copy of the public `/releases/latest` answer (v1.6.2, 2026-12-03).
    const REAL: &str = include_str!("../testdata/github_latest_v1_6_2.json");

    #[test]
    fn a_real_github_answer_is_read() {
        assert_eq!(evaluate("1.6.2", REAL).status, Status::Current);
        assert_eq!(evaluate("1.7.0", REAL).status, Status::Current);
        let Status::Newer(r) = evaluate("1.6.1", REAL).status else { panic!("newer expected") };
        assert_eq!((r.version.as_str(), r.date.as_str()), ("1.6.2", "2026-12-03"));
        assert_eq!(r.url, format!("{RELEASES}tag/v1.6.2"));
        let lines: Vec<&str> = r.summary.lines().collect();
        assert!(!lines.is_empty() && lines.len() <= 8, "{lines:?}");
        assert!(lines.iter().all(|l| l.starts_with("- ") && !l.contains("http") && !l.contains('<') && !l.contains('`')));
        assert!(!r.summary.contains("Which file to download"), "only the What is new part");
        assert!(lines[0].contains("assistant"), "{lines:?}");
    }

    #[test]
    fn a_real_answer_as_draft_prerelease_or_web_tag_gives_no_notice() {
        let base: serde_json::Value = serde_json::from_str(REAL).unwrap();
        for (k, v) in [
            ("draft", serde_json::json!(true)),
            ("prerelease", serde_json::json!(true)),
            ("tag_name", serde_json::json!("v1.6.3-web.1")),
            ("tag_name", serde_json::json!("v1.7.0-beta.1")),
        ] {
            let mut x = base.clone();
            x[k] = v;
            let o = evaluate("1.6.1", &x.to_string());
            assert!(matches!(o.status, Status::Unknown(_)), "{k}");
            assert!(notes(&o, "", false, "1.6.1", "").is_empty(), "{k}");
        }
        assert!(matches!(evaluate("1.6.1", &base.to_string()).status, Status::Newer(_)));
    }

    #[test]
    fn a_page_says_that_it_does_not_check_for_updates() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        with(|s| s.want_manual = false);
        crate::web_files::play(true);
        a.run("help.check_update");
        crate::web_files::play(false);
        assert_eq!(a.ed.status, Some(a.sh.cat.t(crate::web_files::DESKTOP)));
        assert!(!with(|s| s.want_manual));
    }
}
