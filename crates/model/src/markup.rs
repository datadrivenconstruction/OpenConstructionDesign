// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Markups (redlines): shapes drawn on a sheet, a view or the 3D model, kept on an issue.
//! The issue gives them author, status, threaded comments, linked elements and a camera, so
//! a markup is one model object with one undo step per write, and BCF carries it as a document.
//! Coordinates: a sheet in paper mm (origin bottom-left, Y up), a view in model metres of its
//! plane (x, y), the model in world metres (x, y, z).

use serde::{Deserialize, Serialize};

use crate::topics::{now_secs, Topic, TopicDoc, TopicDocFile, TopicElem};
use crate::{Error, Model};

/// File name of the markup document inside a BCF topic; other readers keep it as an attachment.
pub const MARKUP_DOC: &str = "markup.ocd.json";
/// Upper bounds that keep one issue small: shapes per issue and points per shape.
pub const MARKUP_MAX: usize = 500;
pub const MARKUP_PTS_MAX: usize = 10_000;
/// Words a stamp may carry (any other text is kept as written).
pub const STAMPS: [&str; 5] = ["approved", "rejected", "revise", "reviewed", "void"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkupKind {
    /// A revision cloud round a polygon, or round the rectangle of two corners.
    Cloud,
    /// From the first point (tail) to the second (head).
    Arrow,
    Text,
    Freehand,
    /// A measured distance between two points against the value the text states.
    DimCheck,
    Stamp,
}

impl MarkupKind {
    pub const ALL: [MarkupKind; 6] = [
        MarkupKind::Cloud,
        MarkupKind::Arrow,
        MarkupKind::Text,
        MarkupKind::Freehand,
        MarkupKind::DimCheck,
        MarkupKind::Stamp,
    ];

    pub fn word(self) -> &'static str {
        match self {
            MarkupKind::Cloud => "cloud",
            MarkupKind::Arrow => "arrow",
            MarkupKind::Text => "text",
            MarkupKind::Freehand => "freehand",
            MarkupKind::DimCheck => "dim_check",
            MarkupKind::Stamp => "stamp",
        }
    }

    pub fn parse(w: &str) -> Option<MarkupKind> {
        MarkupKind::ALL.into_iter().find(|k| k.word() == w.trim())
    }

    /// Fewest and most points the shape takes.
    fn points(self) -> (usize, usize) {
        match self {
            MarkupKind::Cloud => (2, MARKUP_PTS_MAX),
            MarkupKind::Arrow | MarkupKind::DimCheck => (2, 2),
            MarkupKind::Text | MarkupKind::Stamp => (1, 1),
            MarkupKind::Freehand => (2, MARKUP_PTS_MAX),
        }
    }
}

/// Where a markup is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "on", content = "id", rename_all = "snake_case")]
pub enum MarkupSpace {
    Sheet(i64),
    /// A section or elevation view, in its own plane.
    View(i64),
    Model,
    /// The plan of a level, in model metres.
    Plan(i64),
    /// A drafting view.
    Drafting(i64),
}

impl MarkupSpace {
    pub fn word(self) -> String {
        match self {
            MarkupSpace::Sheet(i) => format!("sheet:{i}"),
            MarkupSpace::View(i) => format!("view:{i}"),
            MarkupSpace::Model => "model".into(),
            MarkupSpace::Plan(i) => format!("plan:{i}"),
            MarkupSpace::Drafting(i) => format!("drafting:{i}"),
        }
    }

    pub fn parse(w: &str) -> Option<MarkupSpace> {
        let w = w.trim();
        if w == "model" {
            return Some(MarkupSpace::Model);
        }
        let (k, id) = w.split_once(':')?;
        let id: i64 = id.trim().parse().ok()?;
        match k.trim() {
            "sheet" => Some(MarkupSpace::Sheet(id)),
            "view" => Some(MarkupSpace::View(id)),
            "plan" => Some(MarkupSpace::Plan(id)),
            "drafting" => Some(MarkupSpace::Drafting(id)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Markup {
    pub guid: String,
    pub kind: MarkupKind,
    pub space: MarkupSpace,
    /// z is 0 on a sheet or a view.
    pub pts: Vec<[f64; 3]>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Dimension check: the value the drawing states, in the units of the space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stated: Option<f64>,
    /// Dimension check on a sheet: scale of the view it was measured on; None: bare paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    pub rgb: [u8; 3],
    /// Paper height of text and size of cloud arcs and arrow heads, in the units of the space.
    pub size: f64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub created: i64,
}

/// Guid prefix of a shape read from our own viewpoint lines.
const LINE_OURS: &str = "vpline:";

/// Shapes of an import merged into the stored ones by guid. A line read back from a viewpoint
/// is dropped when it repeats a stored shape: by our viewpoint guid (when shapes are stored)
/// or by geometry (the same segment either way, within `tol` m).
pub fn merge(stored: Vec<Markup>, incoming: Vec<Markup>, tol: f64) -> Vec<Markup> {
    let segs: Vec<([f64; 3], [f64; 3])> = stored.iter().flat_map(Markup::lines3d).collect();
    let near = |p: [f64; 3], q: [f64; 3]| dist(p, q) <= tol;
    let repeats = |m: &Markup| {
        m.kind == MarkupKind::Freehand
            && m.space == MarkupSpace::Model
            && m.pts.len() == 2
            && segs.iter().any(|(a, b)| {
                (near(*a, m.pts[0]) && near(*b, m.pts[1])) || (near(*a, m.pts[1]) && near(*b, m.pts[0]))
            })
    };
    let has_shapes = stored.iter().any(|m| !m.is_our_line());
    let mut out = stored;
    for mk in incoming {
        if out.iter().any(|x| x.guid == mk.guid) {
            for x in out.iter_mut().filter(|x| x.guid == mk.guid) {
                *x = mk.clone();
            }
            continue;
        }
        if (mk.is_our_line() && has_shapes) || repeats(&mk) {
            continue;
        }
        out.push(mk);
    }
    out
}

/// Redline red.
pub const MARKUP_RGB: [u8; 3] = [220, 30, 30];

impl Markup {
    pub fn new(kind: MarkupKind, space: MarkupSpace, pts: Vec<[f64; 3]>) -> Markup {
        Markup {
            guid: String::new(),
            kind,
            space,
            pts,
            text: String::new(),
            stated: None,
            scale: None,
            rgb: MARKUP_RGB,
            size: if matches!(space, MarkupSpace::Sheet(_)) { 5.0 } else { 0.5 },
            author: String::new(),
            created: 0,
        }
    }

    /// Checks the shape and returns it cleaned (text on one line for a stamp, a fresh guid).
    pub fn checked(&self) -> Result<Markup, Error> {
        let (lo, hi) = self.kind.points();
        if self.pts.len() < lo || self.pts.len() > hi {
            return Err(Error::Invalid(format!(
                "a {} markup takes {lo}..{hi} points, not {}",
                self.kind.word(),
                self.pts.len()
            )));
        }
        if self.pts.iter().flatten().any(|v| !v.is_finite()) {
            return Err(Error::Invalid("markup point is not a finite number".into()));
        }
        if !(self.size.is_finite() && self.size > 0.0) {
            return Err(Error::Invalid("markup size must be above zero".into()));
        }
        if self.stated.is_some_and(|v| !v.is_finite()) {
            return Err(Error::Invalid("stated dimension is not a number".into()));
        }
        if self.scale.is_some_and(|k| !(k.is_finite() && k > 0.0)) {
            return Err(Error::Invalid("the scale of a dimension check must be above zero".into()));
        }
        if matches!(self.kind, MarkupKind::Text | MarkupKind::Stamp) && self.text.trim().is_empty() {
            return Err(Error::Invalid(format!("a {} markup needs text", self.kind.word())));
        }
        if matches!(self.kind, MarkupKind::Arrow | MarkupKind::DimCheck) && dist(self.pts[0], self.pts[1]) <= 0.0 {
            return Err(Error::Invalid(format!("a {} markup needs two different points", self.kind.word())));
        }
        let mut m = self.clone();
        m.text = m.text.chars().take(4000).collect::<String>().trim().to_string();
        if m.kind == MarkupKind::Stamp {
            m.text = m.text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        if m.guid.trim().is_empty() {
            m.guid = crate::topics::fresh_guid("markup");
        }
        if m.created <= 0 {
            m.created = now_secs();
        }
        Ok(m)
    }

    /// Measured distance of a dimension check, in the units of the space.
    pub fn measured(&self) -> Option<f64> {
        (self.kind == MarkupKind::DimCheck && self.pts.len() == 2).then(|| dist(self.pts[0], self.pts[1]))
    }

    /// A dimension check agrees when the stated value is within `tol` of the measured one.
    pub fn dim_ok(&self, tol: f64) -> Option<bool> {
        Some((self.measured()? - self.stated?).abs() <= tol)
    }

    /// The strokes of the shape in its plane (x, y): what a sheet, a view or a PDF draws.
    /// Text and stamp words are drawn by the caller at `pts[0]`; a stamp gets its frame here.
    pub fn strokes(&self) -> Vec<Stroke> {
        let p2: Vec<[f64; 2]> = self.pts.iter().map(|p| [p[0], p[1]]).collect();
        match self.kind {
            MarkupKind::Cloud => {
                let ring = if p2.len() == 2 {
                    let ([x0, y0], [x1, y1]) = (p2[0], p2[1]);
                    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
                } else {
                    p2
                };
                vec![Stroke { pts: cloud(&ring, self.size), closed: true }]
            }
            MarkupKind::Arrow => {
                let (a, b) = (p2[0], p2[1]);
                let mut v = vec![Stroke { pts: vec![a, b], closed: false }];
                v.push(Stroke { pts: arrow_head(a, b, self.size), closed: false });
                v
            }
            MarkupKind::Freehand => vec![Stroke { pts: p2, closed: false }],
            MarkupKind::DimCheck => {
                let (a, b) = (p2[0], p2[1]);
                let t = tick(a, b, self.size * 0.5);
                vec![
                    Stroke { pts: vec![a, b], closed: false },
                    Stroke { pts: vec![[a[0] - t[0], a[1] - t[1]], [a[0] + t[0], a[1] + t[1]]], closed: false },
                    Stroke { pts: vec![[b[0] - t[0], b[1] - t[1]], [b[0] + t[0], b[1] + t[1]]], closed: false },
                ]
            }
            MarkupKind::Stamp => {
                let [x, y] = p2[0];
                let (w, h) = stamp_box(&self.text, self.size);
                vec![Stroke {
                    pts: vec![[x - w / 2.0, y - h / 2.0], [x + w / 2.0, y - h / 2.0], [x + w / 2.0, y + h / 2.0], [x - w / 2.0, y + h / 2.0]],
                    closed: true,
                }]
            }
            MarkupKind::Text => vec![],
        }
    }

    /// Straight 3D segments of a markup in the model, as BCF viewpoint lines carry them: the
    /// point chain (closed for a cloud of three or more points). Empty in a sheet or a view.
    pub fn lines3d(&self) -> Vec<([f64; 3], [f64; 3])> {
        if self.space != MarkupSpace::Model || self.pts.len() < 2 {
            return vec![];
        }
        let z = self.pts[0][2];
        let level = self.pts.iter().all(|p| (p[2] - z).abs() <= 1e-9);
        let mut v: Vec<_> = if self.kind == MarkupKind::Cloud && self.pts.len() > 2 && level {
            // a level ring gets its arcs, as on a sheet
            let ring: Vec<[f64; 2]> = self.pts.iter().map(|p| [p[0], p[1]]).collect();
            let c: Vec<[f64; 3]> = cloud(&ring, self.size).into_iter().map(|p| [p[0], p[1], z]).collect();
            (0..c.len()).map(|i| (c[i], c[(i + 1) % c.len()])).collect()
        } else {
            self.pts.windows(2).map(|w| (w[0], w[1])).collect()
        };
        if self.kind == MarkupKind::Cloud && self.pts.len() > 2 && !level {
            v.push((self.pts[self.pts.len() - 1], self.pts[0]));
        }
        v.retain(|(a, b)| dist(*a, *b) > 0.0);
        v
    }

    /// A markup from one viewpoint line; the guid follows the line, so the same file read
    /// twice gives the same markup. `ours`: the viewpoint is the one this program wrote for the
    /// topic, so the line repeats a stored shape.
    pub fn from_line(topic: &str, a: [f64; 3], b: [f64; 3], ours: bool) -> Markup {
        let mut m = Markup::new(MarkupKind::Freehand, MarkupSpace::Model, vec![a, b]);
        let g = crate::new_guid(&format!("markup-line|{topic}|{a:?}|{b:?}"));
        m.guid = if ours { format!("{LINE_OURS}{g}") } else { g };
        m
    }

    /// A shape made from a viewpoint line of our own viewpoint.
    pub fn is_our_line(&self) -> bool {
        self.guid.starts_with(LINE_OURS)
    }

    /// The viewpoint guid this program writes for topic `guid`.
    pub fn viewpoint_guid(guid: &str) -> String {
        crate::new_guid(&format!("viewpoint|{guid}"))
    }

    /// Metres in the drawing for one unit of a dimension check on a sheet over a view.
    pub fn real_unit(&self) -> Option<f64> {
        let on_sheet = matches!(self.space, MarkupSpace::Sheet(_)) && self.kind == MarkupKind::DimCheck;
        self.scale.filter(|_| on_sheet).map(|k| k / 1000.0)
    }

    /// The words drawn with the shape: the text, and for a dimension check the measured value
    /// against the stated one (`formatted` writes a length in the user's units).
    pub fn label(&self, formatted: impl Fn(f64) -> String) -> String {
        match (self.measured(), self.stated) {
            (Some(m), Some(s)) => {
                let mark = if self.dim_ok(1e-6 + s.abs() * 1e-3) == Some(true) { "=" } else { "≠" };
                let t = format!("{} {mark} {}", formatted(m), formatted(s));
                if self.text.is_empty() { t } else { format!("{} ({t})", self.text) }
            }
            (Some(m), None) => format!("{} {}", self.text, formatted(m)).trim().to_string(),
            _ => self.text.clone(),
        }
    }
}

/// One stroke of a markup.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub pts: Vec<[f64; 2]>,
    pub closed: bool,
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Frame of a stamp: the text at height `h` (about 0.6 h per character) with a margin.
pub fn stamp_box(text: &str, h: f64) -> (f64, f64) {
    let n = text.chars().count().max(1) as f64;
    (n * h * 0.6 + h, h * 2.0)
}

fn tick(a: [f64; 2], b: [f64; 2], half: f64) -> [f64; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = dx.hypot(dy).max(f64::MIN_POSITIVE);
    // 45° to the line, as a dimension tick
    let (ux, uy) = (dx / l, dy / l);
    let s = std::f64::consts::FRAC_1_SQRT_2 * half;
    [(ux - uy) * s, (uy + ux) * s]
}

/// Open head of an arrow pointing at `b`: two sides of length `size` at ±25°.
fn arrow_head(a: [f64; 2], b: [f64; 2], size: f64) -> Vec<[f64; 2]> {
    let ang = (a[1] - b[1]).atan2(a[0] - b[0]);
    let w = 25f64.to_radians();
    let side = |d: f64| [b[0] + size * (ang + d).cos(), b[1] + size * (ang + d).sin()];
    vec![side(w), b, side(-w)]
}

/// Points per arc of a cloud.
const ARC_STEPS: usize = 8;

/// A revision cloud round the ring: each edge split into equal chords of about `arc` length,
/// each chord replaced by a half circle bulging outward. Exact circles, sampled.
pub fn cloud(ring: &[[f64; 2]], arc: f64) -> Vec<[f64; 2]> {
    let n = ring.len();
    if n < 2 || arc.is_nan() || arc <= 0.0 {
        return ring.to_vec();
    }
    let area2: f64 = (0..n)
        .map(|i| {
            let (p, q) = (ring[i], ring[(i + 1) % n]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum();
    // counter-clockwise ring: outward is to the right of each edge
    let out = if area2 >= 0.0 { 1.0 } else { -1.0 };
    let mut pts = vec![];
    for i in 0..n {
        let (p, q) = (ring[i], ring[(i + 1) % n]);
        let len = (q[0] - p[0]).hypot(q[1] - p[1]);
        if len <= 0.0 {
            continue;
        }
        let k = (len / arc).ceil().clamp(1.0, 10_000.0) as usize;
        let (ux, uy) = ((q[0] - p[0]) / len, (q[1] - p[1]) / len);
        let r = len / k as f64 / 2.0;
        for j in 0..k {
            let c = [p[0] + ux * r * (2 * j + 1) as f64, p[1] + uy * r * (2 * j + 1) as f64];
            let a0 = (-uy).atan2(-ux);
            for s in 0..ARC_STEPS {
                let t = a0 + out * std::f64::consts::PI * s as f64 / ARC_STEPS as f64;
                pts.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
            }
        }
    }
    pts
}

/// One markup row for a list panel or the assistant.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkupRow {
    pub issue: i64,
    pub title: String,
    pub status: String,
    pub author: String,
    pub modified: i64,
    pub markup: Markup,
    pub comments: usize,
    pub elements: usize,
}

/// Filters of the markup list; `None` keeps everything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkupQuery {
    pub space: Option<MarkupSpace>,
    pub status: Option<String>,
    pub author: Option<String>,
    pub kind: Option<MarkupKind>,
    /// Words of the issue title, the markup text or a comment (any case).
    pub text: Option<String>,
}

/// What a markup asks for, as the assistant reads it to propose a change set.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MarkupRequest {
    pub issue: i64,
    pub guid: String,
    pub kind: &'static str,
    pub on: String,
    pub status: String,
    pub title: String,
    pub text: String,
    pub pts: Vec<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stated: Option<f64>,
    /// `table:id` of a local element, else its external guid.
    pub elements: Vec<String>,
    pub comments: Vec<String>,
}

/// Builds a change set from markup requests. The change-set crate code implements it; the
/// assistant calls it through [`Model::markup_requests`] so markups never depend on it.
pub trait MarkupProposer {
    type Proposal;
    fn propose(&self, m: &Model, reqs: &[MarkupRequest]) -> Result<Self::Proposal, Error>;
}

/// Markups of a topic as the BCF document that carries them.
pub fn to_doc(t: &Topic) -> Option<TopicDoc> {
    if t.markups.is_empty() {
        return None;
    }
    let data = serde_json::to_vec(&t.markups).ok()?;
    let guid = crate::new_guid(&format!("markup-doc|{}", t.guid));
    Some(TopicDoc {
        guid: guid.clone(),
        url: String::new(),
        description: "markups".into(),
        file: Some(TopicDocFile { guid, name: MARKUP_DOC.into(), data }),
    })
}

impl Topic {
    /// Copy for exchange: the markups ride as one attached document.
    pub fn with_markup_doc(mut self) -> Topic {
        if let Some(d) = to_doc(&self) {
            self.bcf.docs.retain(|d| d.file.as_ref().is_none_or(|f| f.name != MARKUP_DOC));
            self.bcf.docs.push(d);
        }
        self
    }

    /// After import: the markup document back into shapes. A document that does not read
    /// stays an attachment, so nothing is lost.
    pub fn take_markup_doc(&mut self) {
        let pos = self.bcf.docs.iter().position(|d| d.file.as_ref().is_some_and(|f| f.name == MARKUP_DOC));
        let Some(pos) = pos else { return };
        let data = &self.bcf.docs[pos].file.as_ref().map(|f| f.data.clone()).unwrap_or_default();
        if let Ok(v) = serde_json::from_slice::<Vec<Markup>>(data) {
            if v.len() <= MARKUP_MAX && v.iter().all(|m| m.checked().is_ok()) {
                self.markups = v;
                self.bcf.docs.remove(pos);
            }
        }
    }
}

/// Shapes cleaned for storage.
pub(crate) fn clean(v: &[Markup]) -> Result<Vec<Markup>, Error> {
    if v.len() > MARKUP_MAX {
        return Err(Error::Invalid(format!("an issue keeps at most {MARKUP_MAX} markups")));
    }
    v.iter().map(Markup::checked).collect()
}

impl Model {
    /// A new markup issue holding `shapes`, linked to `elements`: one undo step.
    pub fn markup_add(&self, title: &str, author: &str, shapes: &[Markup], elements: &[TopicElem]) -> Result<i64, Error> {
        if shapes.is_empty() {
            return Err(Error::Invalid("a markup needs at least one shape".into()));
        }
        let mut t = Topic::new(title);
        t.author = author.trim().to_string();
        t.source = "markup".into();
        t.elements = elements.to_vec();
        t.markups = shapes
            .iter()
            .map(|s| {
                let mut s = s.clone();
                if s.author.trim().is_empty() {
                    s.author = t.author.clone();
                }
                s
            })
            .collect();
        self.topic_add(&t)
    }

    /// Replaces the shapes of issue `id`: one undo step.
    pub fn markup_set(&self, id: i64, shapes: &[Markup]) -> Result<(), Error> {
        let v = clean(shapes)?;
        let json = (!v.is_empty()).then(|| serde_json::to_string(&v)).transpose()?;
        if !self.topic_exists(id) {
            return Err(Error::Invalid(format!("no such issue {id}")));
        }
        self.topic_group("remark_markup", "", |m| {
            let db = m.sql();
            crate::topics::snap_issue(db, id)?;
            db.execute(
                "UPDATE issue SET markup=?2, modified=?3 WHERE id=?1",
                rusqlite::params![id, json, now_secs()],
            )?;
            Ok(())
        })
    }

    /// Every markup that passes `q`, newest change first.
    pub fn markup_find(&self, q: &MarkupQuery) -> Result<Vec<MarkupRow>, Error> {
        let ids: Vec<i64> = {
            let mut st = self
                .sql()
                .prepare("SELECT id FROM issue WHERE markup IS NOT NULL ORDER BY modified DESC, id DESC")?;
            let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        let low = |s: &str| s.trim().to_lowercase();
        let mut out = vec![];
        for id in ids {
            let t = self.topic_get(id)?;
            if q.status.as_deref().is_some_and(|s| low(s) != low(&t.status)) {
                continue;
            }
            for mk in &t.markups {
                if q.space.is_some_and(|s| s != mk.space) || q.kind.is_some_and(|k| k != mk.kind) {
                    continue;
                }
                let who = if mk.author.trim().is_empty() { &t.author } else { &mk.author };
                if q.author.as_deref().is_some_and(|a| low(a) != low(who)) {
                    continue;
                }
                if let Some(w) = q.text.as_deref().map(low).filter(|w| !w.is_empty()) {
                    let hit = low(&t.title).contains(&w)
                        || low(&mk.text).contains(&w)
                        || t.comments.iter().any(|c| low(&c.text).contains(&w));
                    if !hit {
                        continue;
                    }
                }
                out.push(MarkupRow {
                    issue: id,
                    title: t.title.clone(),
                    status: t.status.clone(),
                    author: who.clone(),
                    modified: t.modified,
                    markup: mk.clone(),
                    comments: t.comments.len(),
                    elements: t.elements.len(),
                });
            }
        }
        Ok(out)
    }

    /// The open markups (status neither resolved nor closed) as requests for a change set.
    pub fn markup_requests(&self) -> Result<Vec<MarkupRequest>, Error> {
        let mut out = vec![];
        let mut last: Option<Topic> = None;
        for r in self.markup_find(&MarkupQuery::default())? {
            if matches!(r.status.as_str(), "resolved" | "closed") {
                continue;
            }
            // rows of one issue come together: read it once
            if last.as_ref().is_none_or(|t: &Topic| t.id != r.issue) {
                last = Some(self.topic_get(r.issue)?);
            }
            let t = last.clone().unwrap_or_default();
            let mk = r.markup;
            out.push(MarkupRequest {
                issue: r.issue,
                guid: mk.guid.clone(),
                kind: mk.kind.word(),
                on: mk.space.word(),
                status: r.status,
                title: t.title,
                text: mk.text.clone(),
                pts: mk.pts.clone(),
                measured: mk.measured(),
                stated: mk.stated,
                elements: t
                    .elements
                    .iter()
                    .map(|e| if e.matched() { format!("{}:{}", e.table, e.id) } else { e.guid.clone().unwrap_or_default() })
                    .collect(),
                comments: t.comments.into_iter().map(|c| format!("{}: {}", c.author, c.text)).collect(),
            });
        }
        Ok(out)
    }

    /// Hands the open markups to a change-set builder.
    pub fn markup_propose<P: MarkupProposer>(&self, p: &P) -> Result<P::Proposal, Error> {
        let reqs = self.markup_requests()?;
        p.propose(self, &reqs)
    }
}

#[cfg(test)]
#[path = "markup_tests.rs"]
mod tests;
