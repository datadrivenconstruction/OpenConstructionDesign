// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an underlay was before hand edits, so that an exchange for a newer version of its file
//! can carry them over. Stored beside the layer states; a file without it opens as before.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use ddc_geom::V2;
use ddc_io::drawing_model::{blob, Affine2, Pick, Underlay};
use serde_json::{json, Value};

use super::same::{self, add_to, count, layer, near, same_shape, whole, Index, Kind, NEAR, P};
use super::{Drawing, Drawings};

/// Content of a file as it was placed.
pub(super) struct Base {
    pub u: Underlay,
    pub unit: f64,
    pub offset: V2,
    pub rot: f64,
}

impl Base {
    pub fn of(d: &Drawing) -> Base {
        Base { u: d.u.clone(), unit: d.unit, offset: d.offset, rot: d.rot }
    }

    /// The content where drawing `d` is now.
    pub fn placed(&self, d: &Drawing) -> Underlay {
        self.placed_at(d.unit, d.offset, d.rot)
    }

    pub fn placed_at(&self, unit: f64, offset: V2, rot: f64) -> Underlay {
        let mut u = self.u.clone();
        let o = (self.offset.x, self.offset.y);
        let k = unit / self.unit;
        if (k - 1.0).abs() > 1e-12 {
            u.scale(o, k);
        }
        let (turn, s) = (rot - self.rot, offset - self.offset);
        if turn != 0.0 || s.len() > 0.0 {
            u.transform(o, turn, (s.x, s.y));
        }
        u
    }
}

#[derive(Clone, Default)]
pub struct Kept {
    /// Content before the first hand edit; empty while there is none.
    pub(super) base: OnceLock<Arc<Base>>,
    /// Opened from a file that does not say whether there were hand edits.
    pub(super) unknown: bool,
    /// Page of the PDF, from 0.
    pub page: Option<usize>,
    /// The version the last exchange of this session replaced, as it was shown.
    pub(super) prev: Option<Arc<Base>>,
}

/// Hand edits: the pieces of `b` (before) and `c` (now) that differ.
#[derive(Default)]
pub(super) struct Edits {
    gone: Vec<(Kind, usize)>,
    changed: Vec<(Kind, usize, usize)>,
    added: Vec<(Kind, usize)>,
}

impl Edits {
    pub fn is_empty(&self) -> bool {
        self.gone.is_empty() && self.changed.is_empty() && self.added.is_empty()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= NEAR
}

/// Piece `j` of `c` may be the edited piece `i` of `b`.
fn akin(b: &Underlay, k: Kind, i: usize, c: &Underlay, j: usize) -> bool {
    if same_shape(b, k, i, c, j) {
        return true;
    }
    match k {
        Kind::Line => {
            let (p, q) = (&b.lines[i], &c.lines[j]);
            let d = |a: P, b: P| (b.0 - a.0, b.1 - a.1);
            let (v, w) = (d(p.a, p.b), d(q.a, q.b));
            let (lv, lw) = (v.0.hypot(v.1), w.0.hypot(w.1));
            let off = |x: P| {
                let s = d(p.a, x);
                ((v.0 * s.1 - v.1 * s.0) / lv.max(1e-12)).abs() <= 10.0 * NEAR
            };
            near(p.a, q.a) || near(p.b, q.b) || close(lv, lw) || off(q.a) && off(q.b)
        }
        Kind::Arc => near(b.arcs[i].c, c.arcs[j].c) || close(b.arcs[i].r, c.arcs[j].r),
        Kind::Text => b.texts[i].text == c.texts[j].text || near(b.texts[i].pos, c.texts[j].pos),
        Kind::Ring => b.closed[i].pts.len() == c.closed[j].pts.len(),
        Kind::Fill => b.fills[i].pattern == c.fills[j].pattern,
    }
}

/// How `c` differs from `b`. Edits keep the order of the pieces, so a changed piece stands
/// between the same neighbours as before.
pub(super) fn edits(b: &Underlay, c: &Underlay) -> Edits {
    /// Pieces ahead looked at for the one a piece became.
    const AHEAD: usize = 64;
    let mut ix = Index::new(c);
    let twins: Vec<Vec<Option<usize>>> = Kind::ALL
        .iter()
        .map(|&k| (0..count(b, k)).map(|i| ix.take_same(c, k, b, i, true)).collect())
        .collect();
    let rest = ix.rest();
    let mut e = Edits::default();
    for (&k, twin) in Kind::ALL.iter().zip(&twins) {
        let free: Vec<usize> = rest.iter().filter(|r| r.0 == k).map(|r| r.1).collect();
        let mut used = vec![false; free.len()];
        let (mut i, mut after) = (0, 0);
        while i < twin.len() {
            if let Some(j) = twin[i] {
                after = j + 1;
                i += 1;
                continue;
            }
            let from = i;
            while i < twin.len() && twin[i].is_none() {
                i += 1;
            }
            let until = twin.get(i).copied().flatten().unwrap_or(count(c, k));
            let mut at = free.partition_point(|&j| j < after);
            let end = free.partition_point(|&j| j < until);
            // fewer pieces than before: the nearest belong together
            if i - from <= AHEAD && end.saturating_sub(at) < i - from {
                let far = |n: usize, q: usize| {
                    let (p, r) = (same::at(b, k, n), same::at(c, k, free[q]));
                    (p.0 - r.0).hypot(p.1 - r.1)
                };
                let mut all: Vec<(f64, usize, usize)> = (from..i)
                    .flat_map(|n| (at..end).map(move |q| (n, q)))
                    .filter(|&(n, q)| akin(b, k, n, c, free[q]))
                    .map(|(n, q)| (far(n, q), n, q))
                    .collect();
                all.sort_by(|x, y| x.0.total_cmp(&y.0));
                let mut done = vec![false; i - from];
                for (_, n, q) in all {
                    if !done[n - from] && !used[q] {
                        (done[n - from], used[q]) = (true, true);
                        e.changed.push((k, n, free[q]));
                    }
                }
                e.gone.extend((from..i).filter(|n| !done[n - from]).map(|n| (k, n)));
                continue;
            }
            for n in from..i {
                match (at..end.min(at + AHEAD)).find(|&q| !used[q] && akin(b, k, n, c, free[q])) {
                    Some(q) => {
                        e.changed.push((k, n, free[q]));
                        used[q] = true;
                        at = q + 1;
                    }
                    None => e.gone.push((k, n)),
                }
            }
        }
        e.added.extend(free.iter().zip(&used).filter(|u| !u.1).map(|u| (k, *u.0)));
    }
    e
}

pub(super) fn map_all(u: &mut Underlay, xf: &Affine2) {
    let all = whole(u);
    u.transform_pick_affine(&all, xf, false);
}

/// The map that takes `a`-`b` to `c`-`d`, as a turn or as a mirror.
fn map_of(a: P, b: P, c: P, d: P, mirror: bool) -> Option<Affine2> {
    let (v, w) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
    let v = if mirror { (v.0, -v.1) } else { v };
    let l2 = v.0 * v.0 + v.1 * v.1;
    let (p, q) = ((w.0 * v.0 + w.1 * v.1) / l2, (w.1 * v.0 - w.0 * v.1) / l2);
    let m = if mirror { [p, q, q, -p] } else { [p, -q, q, p] };
    let t = (c.0 - m[0] * a.0 - m[1] * a.1, c.1 - m[2] * a.0 - m[3] * a.1);
    let k = p.hypot(q);
    ((1e-3..1e3).contains(&k) && t.0.is_finite() && t.1.is_finite()).then_some(Affine2 { m, t })
}

fn back(xf: &Affine2) -> Option<Affine2> {
    let d = xf.det();
    if d.abs() <= 1e-12 || !d.is_finite() {
        return None;
    }
    let m = [xf.m[3] / d, -xf.m[1] / d, -xf.m[2] / d, xf.m[0] / d];
    Some(Affine2 { m, t: (-m[0] * xf.t.0 - m[1] * xf.t.1, -m[2] * xf.t.0 - m[3] * xf.t.1) })
}

/// Pieces `pk` of `u`, with its pens and layers.
fn only(u: &Underlay, pk: &Pick) -> Underlay {
    fn some<T: Clone>(v: &[T], ix: &[usize]) -> Vec<T> {
        ix.iter().filter_map(|&i| v.get(i).cloned()).collect()
    }
    Underlay {
        lines: some(&u.lines, &pk.lines),
        arcs: some(&u.arcs, &pk.arcs),
        texts: some(&u.texts, &pk.texts),
        closed: some(&u.closed, &pk.closed),
        fills: some(&u.fills, &pk.fills),
        pens: u.pens.clone(),
        layers: u.layers.clone(),
        ..Default::default()
    }
}

/// How the drawing as a whole was mirrored or moved piece by piece: `None` while most pieces of
/// `b` are still where they were, or when no one map explains most of `c`.
pub(super) fn whole_map(b: &Underlay, c: &Underlay) -> Option<Affine2> {
    const ASK: usize = 64;
    let mut pk = Pick::default();
    for k in Kind::ALL {
        let n = count(b, k);
        (0..n).step_by(n.div_ceil(ASK).max(1)).for_each(|i| add_to(&mut pk, k, i));
    }
    let some = only(b, &pk);
    let n = pk.len();
    let ix = Index::new(c);
    let score = |xf: Option<&Affine2>| {
        let mut s = some.clone();
        if let Some(xf) = xf {
            map_all(&mut s, xf);
        }
        Kind::ALL.iter().map(|&k| (0..count(&s, k)).filter(|&i| ix.has(c, k, &s, i)).count()).sum::<usize>()
    };
    let stay = score(None);
    if stay * 2 >= n {
        return None;
    }
    let mut tries = vec![];
    if let (Some((lo, hi)), Some((lo2, hi2))) = (b.bbox(), c.bbox()) {
        let (dx, dy) = (lo2.0 - lo.0, lo2.1 - lo.1);
        tries.push(Affine2 { m: [-1.0, 0.0, 0.0, 1.0], t: (lo.0 + hi2.0, dy) });
        tries.push(Affine2 { m: [1.0, 0.0, 0.0, -1.0], t: (dx, lo.1 + hi2.1) });
    }
    let less = b.lines.len().saturating_sub(c.lines.len());
    for &i in pk.lines.iter().take(12) {
        let p = &b.lines[i];
        for j in [Some(i), i.checked_sub(less).filter(|_| less > 0)].into_iter().flatten() {
            let Some(q) = c.lines.get(j) else { continue };
            tries.extend([true, false].iter().filter_map(|&m| map_of(p.a, p.b, q.a, q.b, m)));
        }
    }
    let mut best: Option<(usize, Affine2)> = None;
    for xf in tries {
        let s = score(Some(&xf));
        if best.as_ref().is_none_or(|b| s > b.0) {
            best = Some((s, xf));
            if s * 10 >= n * 9 {
                break;
            }
        }
    }
    best.filter(|(s, _)| *s * 2 > n && *s > stay).map(|b| b.1)
}

/// Copies pieces of one underlay into another: pens and layers go along.
struct Copier<'a> {
    from: &'a Underlay,
    pens: HashMap<u32, u32>,
    layers: HashMap<String, String>,
}

impl<'a> Copier<'a> {
    fn new(from: &'a Underlay, to: &Underlay) -> Self {
        let layers = to.layers.iter().map(|l| (l.name.to_uppercase(), l.name.clone())).collect();
        Copier { from, pens: HashMap::new(), layers }
    }

    fn pen(&mut self, to: &mut Underlay, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        let want = self.from.pen(k);
        *self.pens.entry(k).or_insert_with(|| {
            if let Some(n) = to.pens.iter().position(|p| *p == want) {
                return n as u32;
            }
            if to.pens.is_empty() {
                to.pens.push(Default::default());
            }
            to.pens.push(want);
            to.pens.len() as u32 - 1
        })
    }

    fn layer(&mut self, to: &mut Underlay, name: &str) -> String {
        if let Some(n) = self.layers.get(&name.to_uppercase()) {
            return n.clone();
        }
        to.layers.extend(self.from.layers.iter().find(|l| l.name == name).cloned());
        self.layers.insert(name.to_uppercase(), name.to_string());
        name.to_string()
    }

    /// Piece `i` in the place of piece `t`, or added.
    fn put(&mut self, to: &mut Underlay, k: Kind, i: usize, t: Option<usize>) {
        fn set<T>(v: &mut Vec<T>, t: Option<usize>, x: T) {
            match t.and_then(|t| v.get_mut(t)) {
                Some(p) => *p = x,
                None => v.push(x),
            }
        }
        let name = self.layer(to, layer(self.from, k, i));
        if k == Kind::Text {
            let style = self.from.texts[i].fmt.style.as_ref();
            let has = |u: &Underlay| u.text_styles.iter().position(|s| Some(&s.name) == style);
            if let (Some(n), None) = (has(self.from), has(to)) {
                to.text_styles.push(self.from.text_styles[n].clone());
            }
        }
        macro_rules! piece {
            ($v:ident) => {{
                let mut x = self.from.$v[i].clone();
                x.layer = name;
                x
            }};
        }
        macro_rules! with_pen {
            ($v:ident) => {{
                let mut x = piece!($v);
                x.pen = self.pen(to, x.pen);
                set(&mut to.$v, t, x);
            }};
        }
        match k {
            Kind::Line => with_pen!(lines),
            Kind::Arc => with_pen!(arcs),
            Kind::Text => with_pen!(texts),
            Kind::Fill => with_pen!(fills),
            Kind::Ring => {
                let x = piece!(closed);
                set(&mut to.closed, t, x);
            }
        }
    }
}

/// Both ends of line `q` are on line `p`.
fn on_line(p: (P, P), q: (P, P)) -> bool {
    let v = (p.1 .0 - p.0 .0, p.1 .1 - p.0 .1);
    let l = v.0.hypot(v.1).max(1e-12);
    [q.0, q.1].iter().all(|x| {
        let s = (x.0 - p.0 .0, x.1 - p.0 .1);
        let (u, h) = ((s.0 * v.0 + s.1 * v.1) / l, (s.1 * v.0 - s.0 * v.1) / l);
        h.abs() <= 10.0 * NEAR && u >= -NEAR && u <= l + NEAR
    })
}

/// The edits `e` between `b` and `c` made on the new version `n` where it still has the same
/// piece. Returns how many found none and were left out.
pub(super) fn merge(n: &mut Underlay, b: &Underlay, c: &Underlay, e: &Edits) -> usize {
    let mut ix = Index::new(n);
    let (mut set, mut add, mut out) = (vec![], vec![], Pick::default());
    // lines of `b` the new version lacks: (line, counted)
    let mut lost: Vec<(usize, bool)> = vec![];
    let mut left_out = 0;
    for &(k, i, j) in &e.changed {
        if let Some(t) = ix.take_same(n, k, b, i, false) {
            set.push((k, j, t));
            continue;
        }
        // the new version may have the same change
        if ix.take_same(n, k, c, j, false).is_none() && k != Kind::Ring {
            left_out += 1;
        }
        if k == Kind::Line {
            lost.push((i, true));
        }
    }
    for &(k, i) in &e.gone {
        match ix.take_same(n, k, b, i, false) {
            Some(t) => add_to(&mut out, k, t),
            None if k == Kind::Line => lost.push((i, false)),
            None => {}
        }
    }
    let ends = |u: &Underlay, i: usize| (u.lines[i].a, u.lines[i].b);
    let few = lost.len().saturating_mul(e.added.len()) < 20_000_000;
    for &(k, j) in &e.added {
        if ix.take_same(n, k, c, j, false).is_some() {
            continue;
        }
        // the rest of a cut line goes with the line
        let of = if k == Kind::Line && few {
            lost.iter().position(|l| on_line(ends(b, l.0), ends(c, j)))
        } else {
            None
        };
        match of {
            Some(l) => left_out += usize::from(!std::mem::replace(&mut lost[l].1, true)),
            None => add.push((k, j)),
        }
    }
    let mut copy = Copier::new(c, n);
    for (k, j, t) in set {
        copy.put(n, k, j, Some(t));
    }
    for (k, j) in add {
        copy.put(n, k, j, None);
    }
    n.remove_pick(&out);
    left_out
}

impl Drawings {
    /// The pages (file, page from 1, pages) the drawings placed from `from` on were read from.
    pub(crate) fn note_pages(&mut self, from: usize, pages: &[(String, usize, usize)]) {
        for d in self.list.iter_mut().skip(from) {
            d.kept.page = pages.iter().find(|p| p.0 == d.name).map(|p| p.1 - 1);
        }
    }
}

fn code(k: Kind) -> usize {
    k as usize
}

impl Kept {
    /// Call before an edit: the first one keeps what the file brought.
    pub(super) fn before_edit(&self, d: &Drawing) {
        self.base.get_or_init(|| Arc::new(Base::of(d)));
    }

    /// The record for the project file; `None` when nothing is known.
    pub(super) fn to_json(&self, d: &Drawing) -> Option<Value> {
        if self.unknown {
            return None;
        }
        let mut v = json!({ "page": self.page });
        let Some(base) = self.base.get() else {
            return Some(v);
        };
        let mut b = base.placed(d);
        let map = whole_map(&b, &d.u);
        if let Some(xf) = &map {
            map_all(&mut b, xf);
        }
        let e = edits(&b, &d.u);
        if e.is_empty() && map.is_none() {
            return Some(v);
        }
        let mut old = Pick::default();
        let before = e.changed.iter().map(|x| (x.0, x.1)).chain(e.gone.iter().copied());
        // the order of `old` within a kind is that of `now`
        let mut now: Vec<(usize, i64)> = vec![];
        for (k, i) in before {
            add_to(&mut old, k, i);
        }
        now.extend(e.changed.iter().map(|x| (code(x.0), x.2 as i64)));
        now.extend(e.gone.iter().map(|x| (code(x.0), -1)));
        let hex: String = blob::encode(&only(&b, &old)).iter().map(|b| format!("{b:02x}")).collect();
        let added: Vec<(usize, usize)> = e.added.iter().map(|x| (code(x.0), x.1)).collect();
        v["edits"] = json!({
            "map": map.map(|m| [m.m[0], m.m[1], m.m[2], m.m[3], m.t.0, m.t.1]),
            "old": hex,
            "now": now,
            "added": added,
        });
        Some(v)
    }

    /// What `to_json` wrote for drawing content `u`; anything unreadable counts as not known.
    pub(super) fn from_json(v: Option<&Value>, u: &Underlay, unit: f64, offset: V2, rot: f64) -> Kept {
        let Some(v) = v else {
            return Kept { unknown: true, ..Default::default() };
        };
        let page = v.get("page").and_then(Value::as_u64).map(|p| p as usize);
        let kept = Kept { page, ..Default::default() };
        if let Some(e) = v.get("edits") {
            match before(e, u) {
                Some(u) => {
                    let _ = kept.base.set(Arc::new(Base { u, unit, offset, rot }));
                }
                None => return Kept { unknown: true, ..kept },
            }
        }
        kept
    }
}

/// Content `u` with the recorded edits taken back.
fn before(e: &Value, u: &Underlay) -> Option<Underlay> {
    let hex = e.get("old")?.as_str()?.as_bytes();
    let digit = |c: u8| (c as char).to_digit(16);
    let bytes: Option<Vec<u8>> =
        hex.chunks(2).map(|p| Some((digit(p[0])? * 16 + digit(*p.get(1)?)?) as u8)).collect();
    let old = blob::decode(&bytes?).ok()?;
    let mut b = u.clone();
    let mut copy = Copier::new(&old, &b);
    let mut seen = [0usize; 5];
    for x in e.get("now")?.as_array()? {
        let k = *Kind::ALL.get(x.get(0)?.as_u64()? as usize)?;
        let t = x.get(1)?.as_i64()?;
        let i = seen[code(k)];
        seen[code(k)] += 1;
        if i >= count(&old, k) || t >= count(u, k) as i64 {
            return None;
        }
        copy.put(&mut b, k, i, usize::try_from(t).ok());
    }
    let mut out = Pick::default();
    for x in e.get("added")?.as_array()? {
        let (k, i) = (*Kind::ALL.get(x.get(0)?.as_u64()? as usize)?, x.get(1)?.as_u64()? as usize);
        add_to(&mut out, k, i);
    }
    b.remove_pick(&out);
    if let Some(m) = e.get("map").and_then(Value::as_array) {
        let n = m.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>()?;
        let [a, b2, c, d, x, y] = n[..] else { return None };
        map_all(&mut b, &back(&Affine2 { m: [a, b2, c, d], t: (x, y) })?);
    }
    Some(b)
}

