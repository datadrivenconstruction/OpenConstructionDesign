// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Bracing: the pattern of a field (one diagonal, a cross, two to the middle of the top), the
//! column or beam each end of the draft will hold on to, and the field between two selected
//! columns filled in one step. Trusses over a selected row of columns.

use super::*;
use ddc_geom::{v3, V3};
use ddc_model::{Anchor, MemberHost};

/// Bracing patterns, `Opts::web` of the brace tool.
pub const PATTERN_KEYS: [&str; 3] = ["opt.brace.single", "opt.brace.cross", "opt.brace.v"];
/// A lower field takes no braces, m.
const MIN_RISE: f64 = 0.1;

fn flat(p: V3) -> V2 {
    v2(p.x, p.y)
}

/// What a brace end at a point will hold on to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hold {
    pub kind: MemberHost,
    pub id: i64,
    /// World point of the end.
    pub at: V3,
    /// World axis of the column or beam.
    pub axis: (V3, V3),
}

impl Hold {
    pub fn name_key(&self) -> &'static str {
        match self.kind {
            MemberHost::Column => "tool.column",
            MemberHost::Beam => "tool.beam",
        }
    }
}

fn reach(ed: &Editor) -> f64 {
    ed.tool.radius.max(BRACE_SNAP)
}

fn hold(ed: &Editor, level: i64, p: P3) -> Option<Hold> {
    let a = ed.model.brace_anchor(level, (p.0, p.1), p.2, reach(ed)).ok()??;
    let axis = ed.model.anchor_axis(&a).ok()??;
    Some(Hold { kind: a.host, id: a.id, at: axis.0 + (axis.1 - axis.0) * a.t, axis })
}

/// The braces of `pattern` in the field with bottom corners `b` and top corners `t`.
fn diagonals<P: Copy>(pattern: u8, b: [P; 2], t: [P; 2], middle: P) -> Vec<(P, P)> {
    match pattern {
        1 => vec![(b[0], t[1]), (b[1], t[0])],
        2 => vec![(b[0], middle), (b[1], middle)],
        _ => vec![(b[0], t[1])],
    }
}

/// The braces drawn from `s` to `e`, z from the level.
fn lines(a: &Active, s: V2, e: V2) -> Vec<(P3, P3)> {
    let Some((za, zb)) = heights(a) else { return vec![] };
    let at = |p: V2, z: f64| (p.x, p.y, z);
    // with both ends at one height every pattern is the one line
    let pattern = if (za - zb).abs() < MIN_RISE { 0 } else { a.opts.web };
    diagonals(pattern, [at(s, za), at(e, za)], [at(s, zb), at(e, zb)], at((s + e) * 0.5, zb))
}

/// The draft of the brace tool: what the next click places, in world coordinates.
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    pub lines: Vec<(V3, V3)>,
    pub holds: Vec<Hold>,
}

/// Braces from `s` to `e`, or the first end alone at `e`.
pub(crate) fn draft_of(ed: &Editor, a: &Active, s: Option<V2>, e: V2) -> Draft {
    if a.kind != Kind::Brace {
        return Draft::default();
    }
    let mut holds: Vec<Hold> = vec![];
    let mut end = |p: P3| {
        let h = hold(ed, a.level, p);
        if let Some(h) = h.filter(|h| !holds.contains(h)) {
            holds.push(h);
        }
        h.map_or(v3(p.0, p.1, p.2 + ed.elevation), |h| h.at)
    };
    let lines = match s {
        Some(s) => lines(a, s, e).into_iter().map(|(p, q)| (end(p), end(q))).collect(),
        None => {
            end((e.x, e.y, if a.flip { a.opts.height } else { a.opts.z }));
            vec![]
        }
    };
    Draft { lines, holds }
}

/// The draft with the cursor at `to`.
pub(crate) fn draft(ed: &Editor, a: &Active, to: V2) -> Draft {
    match a.pts.first() {
        Some(&p) if a.flip => draft_of(ed, a, Some(to), p),
        p => draft_of(ed, a, p.copied(), to),
    }
}

/// Marks in plan at what the ends will hold on to, with its name.
pub(crate) fn paint_holds(p: &egui::Painter, a: &Active, d: &Draft, st: Stroke, font: &egui::FontId, to_s: &dyn Fn(V2) -> Pos2) {
    for h in &d.holds {
        let at = to_s(flat(h.at));
        let thick = Stroke::new(2.0, st.color);
        if h.kind == MemberHost::Beam {
            p.line_segment([to_s(flat(h.axis.0)), to_s(flat(h.axis.1))], thick);
        }
        p.circle_stroke(at, 8.0, thick);
        p.text(at + egui::vec2(12.0, 12.0), egui::Align2::LEFT_TOP, a.t(h.name_key()), font.clone(), st.color);
    }
}

/// Braces of the tool's type from `specs`, one undo step.
fn record(a: &Active, specs: Vec<BraceSpec>) -> Rec {
    let ty = a.pick();
    Rec::new("brace", move |m| {
        let (t, n) = ty.member(m)?;
        let specs: Vec<_> = specs.iter().cloned().map(|s| BraceSpec { member_type: t, ..s }).collect();
        if let Err(e) = m.add_braces(&specs) {
            // a type made for these braces goes too: no op is left without its undo step
            for _ in 0..n {
                m.undo()?;
            }
            return Err(e);
        }
        Ok(n + 1)
    })
}

/// Braces between two points: bottom at `opts.z` (in a section, where the first point was
/// clicked), top at `opts.height` from the level; ends at columns and beams are anchored.
pub fn brace(ed: &Editor, a: &Active, s: V2, e: V2) -> Result<Rec, String> {
    let rad = reach(ed);
    Ok(record(a, lines(a, s, e).into_iter().map(|(p, q)| brace_spec(&ed.model, a.level, p, q, rad)).collect()))
}

/// Where along the axis `x` the plan point `p` is, 0..1.
fn share(p: V2, x: (V3, V3)) -> f64 {
    let (s, d) = (flat(x.0), flat(x.1) - flat(x.0));
    let l2 = d.dot(d);
    if l2 < 1e-12 {
        0.0
    } else {
        ((p - s).dot(d) / l2).clamp(0.0, 1.0)
    }
}

/// Bottom or top of a field: heights at both columns and the beam it runs on.
type Edge = ([f64; 2], Option<(i64, (V3, V3))>);

/// The pattern of the tool in the field between two columns: from the higher of their bottoms to
/// the lower of their tops, or between the selected `beams` that run past both.
pub(super) fn field(ed: &Editor, a: &Active, cols: &[i64], beams: &[i64]) -> Result<Rec, String> {
    let no = || a.t("tool.err.no_frame");
    let &[c0, c1] = cols else { return Err(no()) };
    let axis = |host: MemberHost, id: i64| ed.model.anchor_axis(&Anchor { host, id, t: 0.0 }).ok().flatten();
    let col = [axis(MemberHost::Column, c0).ok_or_else(no)?, axis(MemberHost::Column, c1).ok_or_else(no)?];
    let foot = col.map(|c| flat(c.0));
    if (foot[1] - foot[0]).len() < crate::wall_tool::MIN_LEN {
        return Err(no());
    }
    let level = ed.model.column(c0).map_err(|_| no())?.level;
    let e = crate::edit3d::grips::elev(&ed.model, level).map_err(|_| no())?;
    let low = col[0].0.z.max(col[1].0.z);
    let top = col[0].1.z.min(col[1].1.z);
    let mut runs: Vec<Edge> = vec![];
    for &b in beams {
        let x = axis(MemberHost::Beam, b).ok_or_else(no)?;
        if foot.iter().any(|f| seg_dist(*f, flat(x.0), flat(x.1)) > reach(ed)) {
            return Err(no());
        }
        runs.push((foot.map(|f| x.0.z + (x.1.z - x.0.z) * share(f, x)), Some((b, x))));
    }
    let sum = |r: &Edge| r.0[0] + r.0[1];
    runs.sort_by(|p, q| sum(p).total_cmp(&sum(q)));
    let (free_lo, free_hi): (Edge, Edge) = (([low; 2], None), ([top; 2], None));
    let (lo, hi) = match runs.as_slice() {
        [] => (free_lo, free_hi),
        [one] if sum(one) < low + top => (*one, free_hi),
        [one] => (free_lo, *one),
        [first, .., last] => (*first, *last),
    };
    if (0..2).any(|i| hi.0[i] - lo.0[i] < MIN_RISE) {
        return Err(no());
    }
    let local = |p: V3| (p.x, p.y, p.z - e);
    let corner = |i: usize, z: f64| {
        let (p, q) = col[i];
        let t = if (q.z - p.z).abs() < 1e-9 { 0.0 } else { ((z - p.z) / (q.z - p.z)).clamp(0.0, 1.0) };
        (local(p + (q - p) * t), Some(Anchor { host: MemberHost::Column, id: [c0, c1][i], t }))
    };
    let b = [corner(0, lo.0[0]), corner(1, lo.0[1])];
    let t = [corner(0, hi.0[0]), corner(1, hi.0[1])];
    // a beam past the end of a column holds it at that end
    if (0..2).any(|i| t[i].0 .2 - b[i].0 .2 < MIN_RISE) {
        return Err(no());
    }
    let middle = match hi.1 {
        Some((id, x)) => {
            let t = (share(foot[0], x) + share(foot[1], x)) * 0.5;
            (local(x.0 + (x.1 - x.0) * t), Some(Anchor { host: MemberHost::Beam, id, t }))
        }
        None => {
            let (p, q): (P3, P3) = (t[0].0, t[1].0);
            let m = ((p.0 + q.0) * 0.5, (p.1 + q.1) * 0.5, (p.2 + q.2) * 0.5);
            let on = ed.model.brace_anchor(level, (m.0, m.1), m.2, BRACE_SNAP).ok().flatten();
            let at = on.and_then(|k| ed.model.anchor_axis(&k).ok().flatten().map(|x| x.0 + (x.1 - x.0) * k.t));
            (at.map_or(m, local), on)
        }
    };
    let have = placed(ed, "SELECT ax, ay, az, bx, by, bz FROM brace WHERE level=?1", level);
    let specs: Vec<_> = diagonals(a.opts.web, b, t, middle)
        .into_iter()
        .filter(|(p, q)| !has_line(&have, p.0, q.0))
        .map(|(p, q)| BraceSpec { level, member_type: 0, a: p.0, b: q.0, start: p.1, end: q.1, rotation: 0.0 })
        .collect();
    if specs.is_empty() {
        return Err(a.t("tool.err.all_there"));
    }
    Ok(record(a, specs))
}

/// Ends of the members of `level` that `sql` reads, z from the level.
fn placed(ed: &Editor, sql: &str, level: i64) -> Vec<(P3, P3)> {
    let Ok(mut st) = ed.model.sql().prepare(sql) else { return vec![] };
    st.query_map([level], |r| Ok(((r.get(0)?, r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?, r.get(5)?))))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

fn has_line(have: &[(P3, P3)], p: P3, q: P3) -> bool {
    let near = |a: P3, b: P3| (v3(a.0, a.1, a.2) - v3(b.0, b.1, b.2)).len() < ROW_TOL;
    have.iter().any(|h| (near(h.0, p) && near(h.1, q)) || (near(h.0, q) && near(h.1, p)))
}

/// Trusses from column to column of the row `cols` stand in, but where one already is (one step).
pub(super) fn trusses_over(ed: &Editor, a: &Active, cols: &[i64]) -> Result<Rec, String> {
    let (level, at) = row(ed, a, cols, "tool.err.no_row")?;
    let have = placed(ed, "SELECT ax, ay, az, bx, by, bz FROM truss WHERE level=?1", level);
    let z = a.opts.z;
    let free = |w: &&[V2]| !has_line(&have, (w[0].x, w[0].y, z), (w[1].x, w[1].y, z));
    let specs: Vec<_> = at.windows(2).filter(free).map(|w| TrussSpec { level, ..truss_spec(a, w[0], w[1]) }).collect();
    if specs.is_empty() {
        return Err(a.t("tool.err.all_there"));
    }
    Ok(truss_rec(a, specs))
}
