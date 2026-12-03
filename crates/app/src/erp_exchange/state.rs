// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an answer says about the elements: one view at a time (works, schedule, questions and
//! so on), each with a few states. Every state has a sign and a word besides its colour. An
//! element named by several lines takes the state that needs attention most.

use std::collections::HashMap;
use std::sync::Arc;

use ddc_ui::Catalog;

use super::doc::{
    Answer, Remark, RemarkKind, RemarkStatus, RequestStatus, RevStatus, Revision, Task, Verdict,
    WorkState,
};
use crate::ai::sets::Key;
use crate::ai::view_tools::{Bucket, Legend, LegendRow, EMPTY_RGB};

/// Colours that stay apart with the common kinds of colour blindness.
const RED: u32 = 0xd55e00; // design-lint: data
const AMBER: u32 = 0xe69f00; // design-lint: data
const SKY: u32 = 0x56b4e9; // design-lint: data
const BLUE: u32 = 0x0072b2; // design-lint: data
const GREEN: u32 = 0x009e73; // design-lint: data
const PINK: u32 = 0xcc79a7; // design-lint: data

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Works,
    Schedule,
    Questions,
    Requests,
    Answers,
    Changes,
    Documents,
    Products,
}

#[derive(Debug, PartialEq)]
pub struct Class {
    pub sign: &'static str,
    /// Catalog key of the word.
    pub word: &'static str,
    pub rgb: u32,
}

const fn class(sign: &'static str, word: &'static str, rgb: u32) -> Class {
    Class { sign, word, rgb }
}

impl Class {
    pub fn text(&self, c: &Catalog) -> String {
        format!("{} {}", self.sign, c.t(self.word))
    }
}

impl View {
    pub const ALL: [View; 8] = [
        View::Works,
        View::Schedule,
        View::Questions,
        View::Requests,
        View::Answers,
        View::Changes,
        View::Documents,
        View::Products,
    ];

    pub fn name(self) -> &'static str {
        match self {
            View::Works => "erp_back.view.works",
            View::Schedule => "erp_back.view.schedule",
            View::Questions => "erp_back.view.questions",
            View::Requests => "erp_back.view.requests",
            View::Answers => "erp_back.view.answers",
            View::Changes => "erp_back.view.changes",
            View::Documents => "erp_back.view.documents",
            View::Products => "erp_back.view.products",
        }
    }

    /// The states, the one that needs attention most first.
    pub fn classes(self) -> &'static [Class] {
        const WORKS: [Class; 6] = [
            class("!", "erp_back.work.blocked", RED),
            class("~", "erp_back.work.in_work", AMBER),
            class("+", "erp_back.work.ready", SKY),
            class("\u{b7}", "erp_back.work.planned", PINK),
            class("=", "erp_back.work.done", BLUE),
            class("\u{2713}", "erp_back.work.accepted", GREEN),
        ];
        const SCHEDULE: [Class; 4] = [
            class("!", "erp_back.time.late", RED),
            class("~", "erp_back.time.running", AMBER),
            class("\u{b7}", "erp_back.time.planned", PINK),
            class("\u{2713}", "erp_back.time.finished", GREEN),
        ];
        const QUESTIONS: [Class; 4] = [
            class("?", "erp_back.remark.question", RED),
            class("\u{b7}", "erp_back.remark.comment", AMBER),
            class("=", "erp_back.remark.answered", BLUE),
            class("\u{2713}", "erp_back.remark.closed", GREEN),
        ];
        const REQUESTS: [Class; 3] = [
            class("?", "erp_back.request.open", RED),
            class("\u{2713}", "erp_back.request.accepted", GREEN),
            class("\u{d7}", "erp_back.request.declined", BLUE),
        ];
        const ANSWERS: [Class; 3] = [
            class("\u{d7}", "erp_back.answer.refused", RED),
            class("~", "erp_back.answer.without", AMBER),
            class("\u{2713}", "erp_back.answer.accepted", GREEN),
        ];
        const CHANGES: [Class; 3] = [
            class("+", "erp_back.change.added", GREEN),
            class("~", "erp_back.change.changed", AMBER),
            class("\u{2212}", "erp_back.change.removed", RED),
        ];
        const DOCUMENTS: [Class; 1] = [class("+", "erp_back.has.document", BLUE)];
        const PRODUCTS: [Class; 1] = [class("+", "erp_back.has.product", BLUE)];
        match self {
            View::Works => &WORKS,
            View::Schedule => &SCHEDULE,
            View::Questions => &QUESTIONS,
            View::Requests => &REQUESTS,
            View::Answers => &ANSWERS,
            View::Changes => &CHANGES,
            View::Documents => &DOCUMENTS,
            View::Products => &PRODUCTS,
        }
    }
}

/// One line of a view: its state, its text, the elements it names.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub class: usize,
    pub text: String,
    pub keys: Vec<String>,
    /// More about it, one fact per line.
    pub more: Vec<String>,
    /// Path inside the ERP.
    pub link: Option<String>,
}

/// What a view holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Lines {
    /// The answer has no such list.
    Untold,
    Told(Vec<Line>),
}

impl Lines {
    pub fn all(&self) -> &[Line] {
        match self {
            Lines::Untold => &[],
            Lines::Told(v) => v,
        }
    }
}

fn work_class(s: WorkState) -> usize {
    match s {
        WorkState::Blocked => 0,
        WorkState::InWork => 1,
        WorkState::Ready => 2,
        WorkState::Planned => 3,
        WorkState::Done => 4,
        WorkState::Accepted => 5,
    }
}

fn remark_class(r: &Remark) -> usize {
    match (r.status, r.kind) {
        (RemarkStatus::Open, RemarkKind::Question) => 0,
        (RemarkStatus::Open, RemarkKind::Comment) => 1,
        (RemarkStatus::Answered, _) => 2,
        (RemarkStatus::Closed, _) => 3,
    }
}

fn verdict_class(v: Verdict) -> usize {
    match v {
        Verdict::Refused => 0,
        Verdict::AcceptedWithout => 1,
        Verdict::Accepted => 2,
    }
}

/// One mark per named element: the ERP's verdict, else an unanswered question, else a late
/// date, else the state of the work.
pub fn marks(a: &Answer) -> HashMap<String, (View, usize)> {
    let mut out: HashMap<String, (View, usize)> = HashMap::new();
    let mut put = |v: View, class: usize, keys: &[String]| {
        for k in keys {
            match out.get_mut(k) {
                Some(e) if e.0 == v => e.1 = e.1.max(class),
                Some(_) => {}
                None => {
                    out.insert(k.clone(), (v, class));
                }
            }
        }
    };
    for x in a.answers.iter().flatten() {
        put(
            View::Answers,
            verdict_class(x.result),
            std::slice::from_ref(&x.element_key),
        );
    }
    for r in a
        .remarks
        .iter()
        .flatten()
        .filter(|r| r.status == RemarkStatus::Open)
    {
        put(View::Questions, remark_class(r), &r.element_keys);
    }
    for t in a
        .schedule
        .iter()
        .flatten()
        .filter(|t| time_class(t, a.day()) == 0)
    {
        put(View::Schedule, 0, &t.element_keys);
    }
    for w in a.works.iter().flatten() {
        put(View::Works, work_class(w.state), &w.element_keys);
    }
    out
}

/// Late: should have been finished before the day of the answer and is not.
pub fn time_class(t: &Task, day: &str) -> usize {
    if t.actual_finish.is_some() {
        return 3;
    }
    // days are YYYY-MM-DD, so the text order is the time order
    if t.planned_finish.as_deref().is_some_and(|f| f <= day) {
        return 0;
    }
    if t.actual_start.is_some() {
        1
    } else {
        2
    }
}

/// Time of the answer as people read it; the zone stays visible.
pub fn time_text(at: &str) -> String {
    let (day, rest) = at.split_at_checked(10).unwrap_or((at, ""));
    let zone = match rest.get(9..) {
        Some(z) => z.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit()),
        None => "",
    };
    let zone = if zone.eq_ignore_ascii_case("z") {
        "UTC"
    } else {
        zone
    };
    match rest.get(1..6) {
        Some(hm) => format!("{day} {hm} {zone}").trim_end().to_string(),
        None => at.to_string(),
    }
}

fn told<T>(list: &Option<Vec<T>>, f: impl Fn(&T) -> Line) -> Lines {
    list.as_ref()
        .map_or(Lines::Told(vec![]), |v| Lines::Told(v.iter().map(f).collect()))
}

/// The lines of `view` as the answer tells them.
pub fn lines(a: &Answer, view: View, rev: Option<&Revision>, c: &Catalog) -> Lines {
    let who = |by: &Option<String>, at: &str| match by {
        Some(id) => format!("{}, {}", a.person(id), time_text(at)),
        None => time_text(at),
    };
    match view {
        View::Works => told(&a.works, |w| Line {
            class: work_class(w.state),
            text: w.text.clone(),
            keys: w.element_keys.clone(),
            more: vec![],
            link: w.link.clone(),
        }),
        View::Schedule => told(&a.schedule, |t| {
            let dates = [
                ("erp_back.more.planned", &t.planned_start, &t.planned_finish),
                ("erp_back.more.actual", &t.actual_start, &t.actual_finish),
            ];
            let mut more: Vec<String> = dates
                .into_iter()
                .filter(|(_, s, f)| s.is_some() || f.is_some())
                .map(|(k, s, f)| {
                    let day = |d: &Option<String>| d.clone().unwrap_or_else(|| "?".into());
                    c.tf(k, &[("from", &day(s)), ("to", &day(f))])
                })
                .collect();
            if let Some(p) = t.progress_percent {
                more.push(c.tf("erp_back.more.progress", &[("n", &p.to_string())]));
            }
            Line {
                class: time_class(t, a.day()),
                text: t.text.clone(),
                keys: t.element_keys.clone(),
                more,
                link: t.link.clone(),
            }
        }),
        View::Questions => told(&a.remarks, |r| {
            let mut more = vec![who(&r.by, &r.at)];
            for p in r.replies.iter().flatten() {
                more.push(format!("{}: {}", who(&p.by, &p.at), p.text));
            }
            Line {
                class: remark_class(r),
                text: r.text.clone(),
                keys: r.element_keys.clone(),
                more,
                link: r.link.clone(),
            }
        }),
        View::Requests => told(&a.requests, |r| {
            let mut more = vec![who(&r.by, &r.at)];
            if let Some(v) = &r.from {
                more.push(c.tf("erp_back.more.from", &[("v", v)]));
            }
            if let Some(v) = &r.to {
                more.push(c.tf("erp_back.more.to", &[("v", v)]));
            }
            Line {
                class: match r.status {
                    RequestStatus::Open => 0,
                    RequestStatus::Accepted => 1,
                    RequestStatus::Declined => 2,
                },
                text: r.text.clone(),
                keys: r.element_keys.clone(),
                more,
                link: r.link.clone(),
            }
        }),
        View::Answers => told(&a.answers, |x| Line {
            class: verdict_class(x.result),
            text: x.reason.clone().unwrap_or_else(|| x.element_key.clone()),
            keys: vec![x.element_key.clone()],
            more: vec![],
            link: None,
        }),
        View::Changes => changes(rev),
        View::Documents => told(&a.documents, |d| Line {
            class: 0,
            text: d.name.clone(),
            keys: d.element_keys.clone(),
            more: d
                .taken_at
                .iter()
                .map(|t| c.tf("erp_back.more.taken", &[("at", &time_text(t))]))
                .collect(),
            link: d.link.clone(),
        }),
        View::Products => told(&a.products, |p| {
            let mut more: Vec<String> = [&p.manufacturer, &p.article]
                .into_iter()
                .flatten()
                .cloned()
                .collect();
            for q in p.properties.iter().flatten() {
                let unit = q.unit.as_deref().unwrap_or("");
                more.push(
                    format!("{}: {} {unit}", q.name, q.value)
                        .trim_end()
                        .to_string(),
                );
            }
            Line {
                class: 0,
                text: p.name.clone(),
                keys: p.element_keys.clone(),
                more,
                link: p.link.clone(),
            }
        }),
    }
}

/// The view of changes without an answer: revisions read from the ERP stand alone.
pub fn changes_of(view: View, rev: Option<&Revision>) -> Lines {
    if view == View::Changes {
        changes(rev)
    } else {
        Lines::Untold
    }
}

/// Differences of one revision to the one before it: one line per element.
fn changes(rev: Option<&Revision>) -> Lines {
    let Some(r) = rev else { return Lines::Untold };
    if r.added.is_none() && r.changed.is_none() && r.removed.is_none() {
        return Lines::Untold;
    }
    let mut out = vec![];
    for (class, list) in [&r.added, &r.changed, &r.removed].into_iter().enumerate() {
        for k in list.iter().flatten() {
            out.push(Line {
                class,
                text: k.clone(),
                keys: vec![k.clone()],
                more: vec![],
                link: None,
            });
        }
    }
    Lines::Told(out)
}

pub fn rev_word(s: RevStatus) -> &'static str {
    match s {
        RevStatus::Shared => "erp_back.rev.shared",
        RevStatus::Published => "erp_back.rev.published",
        RevStatus::Rejected => "erp_back.rev.rejected",
        RevStatus::Archived => "erp_back.rev.archived",
    }
}

/// State of every named element; with several lines the most urgent wins.
pub fn by_key<'a>(lines: &'a [Line], on: &[bool]) -> HashMap<&'a str, usize> {
    let mut out: HashMap<&str, usize> = HashMap::new();
    for l in lines
        .iter()
        .filter(|l| on.get(l.class).copied().unwrap_or(true))
    {
        for k in &l.keys {
            let e = out.entry(k).or_insert(l.class);
            *e = (*e).max(l.class);
        }
    }
    out
}

/// The colours of a view: one row per state in use, then the elements it does not name.
pub fn legend(
    view: View,
    lines: &[Line],
    on: &[bool],
    present: &HashMap<String, Vec<Key>>,
    c: &Catalog,
) -> Legend {
    let of = by_key(lines, on);
    let classes = view.classes();
    let mut keys: Vec<Vec<Key>> = vec![vec![]; classes.len()];
    let mut rest: Vec<Key> = vec![];
    for (k, els) in present {
        match of.get(k.as_str()) {
            Some(&i) => keys[i].extend(els),
            None => rest.extend(els),
        }
    }
    let mut rows: Vec<LegendRow> = classes
        .iter()
        .zip(keys)
        .filter(|(_, k)| !k.is_empty())
        .map(|(cl, mut k)| {
            k.sort();
            LegendRow {
                value: cl.text(c),
                bucket: Bucket::Value,
                rgb: cl.rgb,
                keys: Arc::new(k),
            }
        })
        .collect();
    if !rest.is_empty() {
        rest.sort();
        rows.push(LegendRow {
            value: String::new(),
            bucket: Bucket::Empty,
            rgb: EMPTY_RGB,
            keys: Arc::new(rest),
        });
    }
    Legend {
        by: c.t(view.name()),
        rows,
        folded: 0,
    }
}
