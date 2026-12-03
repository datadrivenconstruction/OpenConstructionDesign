// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The answer an ERP gives back for one revision (`ddc-erp-return/1`,
//! `data/erp_return/erp-return.schema.json`): strict reading. Anything the format does not
//! name refuses the whole file, so a half-understood answer is never shown.

use ddc_ui::Catalog;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

const FAMILY: &str = "ddc-erp-return/";
pub const VERSION: &str = "1";
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
const LIST: usize = 20_000;

/// Why a file was not taken.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    Unreadable(String),
    TooBig,
    /// Not an answer file at all.
    Foreign,
    /// An answer of a version this editor does not read.
    Version(String),
    /// An answer of the right version with something wrong in it.
    Broken(String),
    OtherProject,
    /// The kept answer is newer: kept number, number of the file.
    Older(u64, u64),
    /// The same number with other content.
    Changed(u64),
}

impl Refusal {
    pub fn text(&self, c: &Catalog) -> String {
        match self {
            Refusal::Unreadable(e) => c.tf("erp_back.no.unreadable", &[("e", e)]),
            Refusal::TooBig => c.t("erp_back.no.too_big"),
            Refusal::Foreign => c.t("erp_back.no.foreign"),
            Refusal::Version(v) => c.tf("erp_back.no.version", &[("v", v), ("mine", VERSION)]),
            Refusal::Broken(e) => c.tf("erp_back.no.broken", &[("e", e)]),
            Refusal::OtherProject => c.t("erp_back.no.project"),
            Refusal::Older(have, got) => c.tf(
                "erp_back.no.older",
                &[("have", &have.to_string()), ("got", &got.to_string())],
            ),
            Refusal::Changed(n) => c.tf("erp_back.no.changed", &[("n", &n.to_string())]),
        }
    }
}

/// A field that may be left out but not be `null`.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Designer,
    Site,
    Manager,
    Viewer,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkState {
    Planned,
    Ready,
    InWork,
    Done,
    Accepted,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemarkKind {
    Comment,
    Question,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemarkStatus {
    Open,
    Answered,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    Type,
    Quantity,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Open,
    Accepted,
    Declined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Accepted,
    AcceptedWithout,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevStatus {
    Shared,
    Published,
    Rejected,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Media {
    #[serde(rename = "application/pdf")]
    Pdf,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "text/plain")]
    Text,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub role: Role,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub id: String,
    pub text: String,
    pub state: WorkState,
    pub element_keys: Vec<String>,
    #[serde(default, deserialize_with = "given")]
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub text: String,
    pub element_keys: Vec<String>,
    #[serde(default, deserialize_with = "given")]
    pub planned_start: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub planned_finish: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub actual_start: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub actual_finish: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub progress_percent: Option<u8>,
    #[serde(default, deserialize_with = "given")]
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub text: String,
    pub at: String,
    #[serde(default, deserialize_with = "given")]
    pub by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Remark {
    pub id: String,
    pub kind: RemarkKind,
    pub status: RemarkStatus,
    pub text: String,
    pub at: String,
    #[serde(default, deserialize_with = "given")]
    pub by: Option<String>,
    pub element_keys: Vec<String>,
    #[serde(default, deserialize_with = "given")]
    pub point: Option<[f64; 3]>,
    #[serde(default, deserialize_with = "given")]
    pub replies: Option<Vec<Reply>>,
    #[serde(default, deserialize_with = "given")]
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    pub kind: RequestKind,
    pub status: RequestStatus,
    pub text: String,
    pub at: String,
    #[serde(default, deserialize_with = "given")]
    pub by: Option<String>,
    pub element_keys: Vec<String>,
    #[serde(default, deserialize_with = "given")]
    pub from: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub to: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub id: String,
    pub name: String,
    pub media_type: Media,
    pub bytes: u64,
    pub sha256: String,
    pub element_keys: Vec<String>,
    #[serde(default, deserialize_with = "given")]
    pub taken_at: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Property {
    pub name: String,
    pub value: String,
    #[serde(default, deserialize_with = "given")]
    pub unit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Product {
    pub id: String,
    pub name: String,
    #[serde(default, deserialize_with = "given")]
    pub manufacturer: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub article: Option<String>,
    pub element_keys: Vec<String>,
    #[serde(default, deserialize_with = "given")]
    pub properties: Option<Vec<Property>>,
    #[serde(default, deserialize_with = "given")]
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElementAnswer {
    pub element_key: String,
    pub result: Verdict,
    #[serde(default, deserialize_with = "given")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub held_by: String,
    pub expires_at: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub revision_id: String,
    pub number: u32,
    pub status: RevStatus,
    pub created_at: String,
    #[serde(default, deserialize_with = "given")]
    pub message: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub by: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub decided_at: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub comment: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub added: Option<Vec<String>>,
    #[serde(default, deserialize_with = "given")]
    pub changed: Option<Vec<String>>,
    #[serde(default, deserialize_with = "given")]
    pub removed: Option<Vec<String>>,
}

/// A missing list says nothing; an empty list says there is none.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub schema: String,
    pub return_id: String,
    pub project_id: String,
    pub revision_id: String,
    pub revision_number: u32,
    pub seq: u64,
    pub as_of: String,
    #[serde(default, deserialize_with = "given")]
    pub people: Option<Vec<Person>>,
    #[serde(default, deserialize_with = "given")]
    pub works: Option<Vec<Work>>,
    #[serde(default, deserialize_with = "given")]
    pub schedule: Option<Vec<Task>>,
    #[serde(default, deserialize_with = "given")]
    pub remarks: Option<Vec<Remark>>,
    #[serde(default, deserialize_with = "given")]
    pub requests: Option<Vec<Request>>,
    #[serde(default, deserialize_with = "given")]
    pub documents: Option<Vec<Document>>,
    #[serde(default, deserialize_with = "given")]
    pub products: Option<Vec<Product>>,
    #[serde(default, deserialize_with = "given")]
    pub answers: Option<Vec<ElementAnswer>>,
    /// Outer `None`: not told; inner `None`: nobody holds the project.
    #[serde(default, deserialize_with = "given")]
    pub lock: Option<Option<Lock>>,
    #[serde(default, deserialize_with = "given")]
    pub history: Option<Vec<Revision>>,
}

impl Answer {
    /// The day of `as_of`: "late" is measured against it, never against this computer's clock.
    pub fn day(&self) -> &str {
        self.as_of.get(..10).unwrap_or("")
    }

    /// Name of the person `id`; the id itself when the answer does not list them.
    pub fn person<'a>(&'a self, id: &'a str) -> &'a str {
        let mut people = self.people.iter().flatten();
        people.find(|p| p.id == id).map_or(id, |p| p.name.as_str())
    }
}

#[derive(Deserialize)]
struct Head {
    schema: String,
}

/// Reads an answer. The version is looked at first, so a newer file is named as such and not
/// as a broken one.
pub fn parse(bytes: &[u8]) -> Result<Answer, Refusal> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Refusal::TooBig);
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let head: Head = serde_json::from_slice(bytes).map_err(|_| Refusal::Foreign)?;
    let version = head.schema.strip_prefix(FAMILY).ok_or(Refusal::Foreign)?;
    if version != VERSION {
        return Err(Refusal::Version(version.chars().take(20).collect()));
    }
    let broken = |e: serde_json::Error| Refusal::Broken(e.to_string());
    let v: Value = serde_json::from_slice(bytes).map_err(broken)?;
    shape(&v).map_err(Refusal::Broken)?;
    let a: Answer = serde_json::from_slice(bytes).map_err(broken)?;
    check(&a).map_err(Refusal::Broken)?;
    Ok(a)
}

/// serde also reads an object written as a list and a word written as an object; the format
/// knows neither. Objects stand only in lists and as `lock`.
fn shape(v: &Value) -> Check {
    match v {
        Value::Object(m) => m.iter().try_for_each(|(k, x)| {
            let lock = k == "lock";
            if x.is_object() && !lock || x.is_array() && lock {
                return Err(format!("{k}: not the right kind of value"));
            }
            shape(x)
        }),
        Value::Array(a) => a.iter().try_for_each(|x| {
            if x.is_array() {
                return Err("a list inside a list".into());
            }
            shape(x)
        }),
        _ => Ok(()),
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn num(s: &str, at: std::ops::Range<usize>) -> Option<u32> {
    s.get(at).filter(|x| digits(x)).and_then(|x| x.parse().ok())
}

/// `2026-11-20`, a day that exists.
pub fn is_day(s: &str) -> bool {
    if s.len() != 10 || s.as_bytes()[4] != b'-' || s.as_bytes()[7] != b'-' {
        return false;
    }
    let (Some(y), Some(m), Some(d)) = (num(s, 0..4), num(s, 5..7), num(s, 8..10)) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let last = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=last).contains(&d)
}

/// `2026-11-20T08:00:00Z`, with an optional fraction and `Z` or an offset.
pub fn is_time(s: &str) -> bool {
    if !s.is_ascii()
        || s.len() < 20
        || !is_day(&s[..10])
        || !matches!(s.as_bytes()[10], b'T' | b't')
    {
        return false;
    }
    let (Some(h), Some(m), Some(sec)) = (num(s, 11..13), num(s, 14..16), num(s, 17..19)) else {
        return false;
    };
    if s.as_bytes()[13] != b':' || s.as_bytes()[16] != b':' || h > 23 || m > 59 || sec > 60 {
        return false;
    }
    let mut rest = &s[19..];
    if let Some(f) = rest.strip_prefix('.') {
        let n = f.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return false;
        }
        rest = &f[n..];
    }
    if matches!(rest, "Z" | "z") {
        return true;
    }
    rest.len() == 6
        && matches!(rest.as_bytes()[0], b'+' | b'-')
        && rest.as_bytes()[3] == b':'
        && num(rest, 1..3).is_some_and(|h| h < 24)
        && num(rest, 4..6).is_some_and(|m| m < 60)
}

fn hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_uuid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && hex(p))
}

/// A path inside the ERP: never another host.
pub fn is_link(s: &str) -> bool {
    let mut c = s.chars();
    c.next() == Some('/')
        && c.next().is_some_and(|x| x != '/' && x != '\\')
        && s.chars().count() <= 500
        && !s.chars().any(char::is_control)
}

/// Money never comes in, not even as a unit of a product property.
fn is_money(unit: &str) -> bool {
    const CODES: [&str; 26] = [
        "EUR", "USD", "GBP", "CHF", "JPY", "CNY", "INR", "BRL", "CAD", "AUD", "SEK", "NOK", "DKK",
        "PLN", "CZK", "HUF", "RON", "TRY", "AED", "SAR", "ZAR", "MXN", "KRW", "SGD", "ILS", "NZD",
    ];
    unit.chars()
        .any(|c| matches!(c, '$' | '\u{a2}'..='\u{a5}' | '\u{20a0}'..='\u{20cf}'))
        || unit
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| CODES.contains(&w.to_ascii_uppercase().as_str()))
}

type Check = Result<(), String>;

fn len(at: &str, s: &str, max: usize) -> Check {
    match s.chars().count() {
        0 => Err(format!("{at}: empty")),
        n if n > max => Err(format!("{at}: {n} characters, at most {max}")),
        _ => Ok(()),
    }
}

fn count(at: &str, n: usize, max: usize) -> Check {
    if n > max {
        return Err(format!("{at}: {n} entries, at most {max}"));
    }
    Ok(())
}

fn when(at: &str, s: &str, ok: fn(&str) -> bool) -> Check {
    if ok(s) {
        return Ok(());
    }
    Err(format!("{at}: not a date"))
}

fn opt(v: &Option<String>, f: impl Fn(&str) -> Check) -> Check {
    v.as_deref().map_or(Ok(()), f)
}

fn keys(at: &str, v: &[String], max: usize) -> Check {
    count(at, v.len(), max)?;
    v.iter().try_for_each(|k| len(at, k, 200))
}

fn link(at: &str, v: &Option<String>) -> Check {
    opt(v, |s| {
        if is_link(s) {
            Ok(())
        } else {
            Err(format!("{at}: not a path inside the ERP"))
        }
    })
}

/// Entry of a list as an error names it: `works[3]`.
fn each<T>(name: &str, list: &Option<Vec<T>>, max: usize, f: impl Fn(&str, &T) -> Check) -> Check {
    let Some(v) = list else { return Ok(()) };
    count(name, v.len(), max)?;
    v.iter()
        .enumerate()
        .try_for_each(|(i, x)| f(&format!("{name}[{i}]"), x))
}

fn check(a: &Answer) -> Check {
    for (at, id) in [
        ("return_id", &a.return_id),
        ("project_id", &a.project_id),
        ("revision_id", &a.revision_id),
    ] {
        if !is_uuid(id) {
            return Err(format!("{at}: not a UUID"));
        }
    }
    if a.revision_number == 0 || a.seq == 0 {
        return Err("revision_number and seq start at 1".into());
    }
    when("as_of", &a.as_of, is_time)?;
    each("people", &a.people, 500, |at, p| {
        len(at, &p.id, 80).and(len(at, &p.name, 200))
    })?;
    each("works", &a.works, LIST, |at, w| {
        item(at, &w.id, &w.text, &w.element_keys, &w.link)
    })?;
    each("schedule", &a.schedule, LIST, |at, t| {
        item(at, &t.id, &t.text, &t.element_keys, &t.link)?;
        for d in [
            &t.planned_start,
            &t.planned_finish,
            &t.actual_start,
            &t.actual_finish,
        ] {
            opt(d, |s| when(at, s, is_day))?;
        }
        match t.progress_percent {
            Some(p) if p > 100 => Err(format!("{at}: progress_percent over 100")),
            _ => Ok(()),
        }
    })?;
    each("remarks", &a.remarks, LIST, |at, r| {
        item(at, &r.id, &r.text, &r.element_keys, &r.link)?;
        when(at, &r.at, is_time)?;
        opt(&r.by, |s| len(at, s, 80))?;
        each(at, &r.replies, 200, |at, p| {
            len(at, &p.text, 2000)?;
            when(at, &p.at, is_time)?;
            opt(&p.by, |s| len(at, s, 80))
        })
    })?;
    each("requests", &a.requests, LIST, |at, r| {
        item(at, &r.id, &r.text, &r.element_keys, &r.link)?;
        when(at, &r.at, is_time)?;
        opt(&r.by, |s| len(at, s, 80))?;
        opt(&r.from, |s| len(at, s, 200))?;
        opt(&r.to, |s| len(at, s, 200))
    })?;
    each("documents", &a.documents, LIST, |at, d| {
        item(at, &d.id, &d.name, &d.element_keys, &d.link)?;
        len(at, &d.name, 200)?;
        if d.sha256.len() != 64 || !hex(&d.sha256) {
            return Err(format!("{at}: not a SHA-256"));
        }
        if d.bytes > 1 << 30 {
            return Err(format!("{at}: file over 1 GiB"));
        }
        opt(&d.taken_at, |s| when(at, s, is_time))
    })?;
    each("products", &a.products, LIST, |at, p| {
        item(at, &p.id, &p.name, &p.element_keys, &p.link)?;
        len(at, &p.name, 200)?;
        opt(&p.manufacturer, |s| len(at, s, 200))?;
        opt(&p.article, |s| len(at, s, 200))?;
        each(at, &p.properties, 200, |at, q| {
            len(at, &q.name, 200).and(len(at, &q.value, 200))?;
            opt(&q.unit, |u| {
                len(at, u, 20)?;
                if is_money(u) {
                    return Err(format!("{at}: money is not taken"));
                }
                Ok(())
            })
        })
    })?;
    let mut seen = std::collections::HashSet::new();
    each("answers", &a.answers, 100_000, |at, x| {
        len(at, &x.element_key, 200)?;
        opt(&x.reason, |s| len(at, s, 2000))
    })?;
    for x in a.answers.iter().flatten() {
        if !seen.insert(x.element_key.as_str()) {
            return Err(format!("answers: two answers for {}", x.element_key));
        }
    }
    if let Some(Some(l)) = &a.lock {
        len("lock", &l.held_by, 200)?;
        when("lock", &l.expires_at, is_time)?;
    }
    each("history", &a.history, 1000, |at, r| {
        if !is_uuid(&r.revision_id) || r.number == 0 {
            return Err(format!("{at}: revision_id or number"));
        }
        when(at, &r.created_at, is_time)?;
        opt(&r.decided_at, |s| when(at, s, is_time))?;
        for text in [&r.message, &r.comment] {
            opt(text, |s| {
                if s.is_empty() {
                    Ok(())
                } else {
                    len(at, s, 2000)
                }
            })?;
        }
        opt(&r.by, |s| len(at, s, 80))?;
        [&r.added, &r.changed, &r.removed]
            .into_iter()
            .flatten()
            .try_for_each(|v| keys(at, v, 100_000))
    })
}

fn item(at: &str, id: &str, text: &str, els: &[String], path: &Option<String>) -> Check {
    len(at, id, 80)?;
    len(at, text, 2000)?;
    keys(at, els, 5000)?;
    link(at, path)
}
