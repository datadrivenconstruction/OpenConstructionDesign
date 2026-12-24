// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `hole`, `thread` and `pattern`: features that keep their meaning. A hole is cut as a void body
//! and also stays a hole (axis, diameter, depth) for exporters, drawings and schedules.
//!
//! ```text
//! hole H1 cuts(Plate) at(20mm, 0, T) dir(-z) d(PinD + 0.2mm) through csink(12mm, 90deg)
//! hole H2 at(0, 0, T) dir(-z) depth(8mm) cbore(14mm, 3mm)   # d() comes from its thread
//! thread H2 M8x1.25 length(6mm)          # nominal data; add `real` for cut ridges
//! pattern Row of(H1) linear(3, 25mm, 0, 0)   # or polar(n, cx, cy[, sweep][, x|y])
//! ```

use super::expr::{self, Expr, ANGLE, LENGTH};
use super::{ex, items, repeat, solid, split_top, Axis, Family, FamilyError, Lod, Resolved, Solid};

/// Depth a through hole is cut to where no body tells it (host walls).
const THROUGH_M: f64 = 2.0;
/// Overshoot past the entry face, so that no sliver is left there.
const PAST: &str = "0.01mm";

/// Nominal thread data: diameter and pitch in m.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub d: f64,
    pub pitch: f64,
    pub length: Option<Expr>,
    pub real: bool,
    /// As written, for the hole text.
    length_src: Option<String>,
    pub left: bool,
    /// Ridge profile as written; None: depth 0.6 P, flats 0.1 P at crest and root.
    depth_src: Option<String>,
    crest_src: Option<String>,
    root_src: Option<String>,
    /// Length over which the ridges fade at the inner end of a rod thread; None: one pitch.
    runout_src: Option<String>,
    /// A rod is threaded from its first end, else from its last.
    start: bool,
    /// The radius written for the rod the thread is cut on: it has to be the thread's own.
    pub(super) rod_r: Option<Expr>,
}

/// One `hole` statement.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleDef {
    pub name: String,
    pub axis: Axis,
    /// +1 or -1: which way it goes into the material.
    pub sense: f64,
    at_src: [String; 3],
    d_src: Option<String>,
    depth_src: Option<String>,
    csink_src: Option<[String; 2]>,
    cbore_src: Option<[String; 2]>,
    /// Clauses passed to the void body as written (cuts, repeats, show).
    rest: String,
    pub at: [Expr; 3],
    pub d: Option<Expr>,
    pub depth: Option<Expr>,
    pub csink: Option<[Expr; 2]>,
    pub cbore: Option<[Expr; 2]>,
    pub thread: Option<Thread>,
}

/// A hole of one placed copy, evaluated: lengths in m, angles in rad.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleSpec {
    pub name: String,
    /// Bodies it cuts; empty: every body it meets.
    pub cuts: Vec<String>,
    /// Centre on the entry face.
    pub at: [f64; 3],
    /// Unit direction into the material.
    pub dir: [f64; 3],
    pub d: f64,
    /// None: through.
    pub depth: Option<f64>,
    /// Outer diameter and included angle.
    pub countersink: Option<(f64, f64)>,
    /// Diameter and depth.
    pub counterbore: Option<(f64, f64)>,
    pub thread: Option<ThreadSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadSpec {
    pub d: f64,
    pub pitch: f64,
    pub length: Option<f64>,
    pub real: bool,
}

const USAGE: &str = "hole <name> at(x, y, z) dir(x|y|z|-x|-y|-z) d(diameter) through | depth(d) [csink(d, angle) | cbore(d, depth)] [cuts(..), array, polar, each, when]";

fn texts<const N: usize>(w: &str, a: &str) -> Result<[String; N], String> {
    let v = split_top(a);
    for s in &v {
        ex(s)?;
    }
    v.try_into().map_err(|_| format!("{w}() takes {N} values"))
}

pub(super) fn parse(rest: &str) -> Result<HoleDef, String> {
    let it = items(rest)?;
    let Some((name, None)) = it.first().cloned() else { return Err(USAGE.into()) };
    let (mut at, mut dir, mut d, mut depth, mut csink, mut cbore) = (None, None, None, None, None, None);
    let (mut through, mut tail) = (false, String::new());
    for (w, a) in &it[1..] {
        match (w.as_str(), a) {
            ("through", None) => through = true,
            ("at", Some(a)) => at = Some(texts::<3>(w, a)?),
            ("d", Some(a)) => d = Some(texts::<1>(w, a)?),
            ("depth", Some(a)) => depth = Some(texts::<1>(w, a)?),
            ("csink", Some(a)) => csink = Some(texts::<2>(w, a)?),
            ("cbore", Some(a)) => cbore = Some(texts::<2>(w, a)?),
            ("dir", Some(a)) => {
                let t = a.trim();
                let (sense, t) = match t.strip_prefix('-') {
                    Some(t) => (-1.0, t),
                    None => (1.0, t.strip_prefix('+').unwrap_or(t)),
                };
                dir = Some((super::axis(t)?, sense));
            }
            (_, Some(a)) => tail.push_str(&format!(" {w}({a})")),
            (w, None) => return Err(format!("unexpected '{w}' ({USAGE})")),
        }
    }
    let (Some(at_src), Some((axis, sense))) = (at, dir) else { return Err(USAGE.into()) };
    if through == depth.is_some() {
        return Err(format!("hole {name}: give either through or depth(d)"));
    }
    if csink.is_some() && cbore.is_some() {
        return Err(format!("hole {name}: a countersink or a counterbore, not both"));
    }
    let one = |v: &Option<[String; 1]>| v.as_ref().map(|v| ex(&v[0])).transpose();
    let pair = |v: &[String; 2]| -> Result<[Expr; 2], String> { Ok([ex(&v[0])?, ex(&v[1])?]) };
    let two = |v: &Option<[String; 2]>| v.as_ref().map(pair).transpose();
    Ok(HoleDef {
        at: [ex(&at_src[0])?, ex(&at_src[1])?, ex(&at_src[2])?],
        d: one(&d)?,
        depth: one(&depth)?,
        csink: two(&csink)?,
        cbore: two(&cbore)?,
        name,
        axis,
        sense,
        at_src,
        d_src: d.map(|[d]| d),
        depth_src: depth.map(|[d]| d),
        csink_src: csink,
        cbore_src: cbore,
        rest: tail,
        thread: None,
    })
}

/// `thread <hole|body> M<d>x<pitch> [length(l)] [real]`.
pub(super) fn parse_thread(rest: &str) -> Result<(String, Thread), String> {
    const USE: &str = "thread <hole or body> M8x1.25 [length(l)] [real] [left] [start] [depth(h)] [crest(w)] [root(w)] [runout(l)]";
    let it = items_thread(rest);
    let [target, size, clauses @ ..] = it.as_slice() else { return Err(USE.into()) };
    // num-lint: stored family text, mm
    let num = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
    let (d, pitch) = size
        .strip_prefix('M')
        .and_then(|s| s.split_once('x'))
        .and_then(|(d, p)| Some((num(d)? / 1000.0, num(p)? / 1000.0)))
        .ok_or_else(|| format!("thread size '{size}': write the diameter and the pitch in mm, as M8x1.25"))?;
    if pitch * 2.0 >= d {
        return Err(format!("thread size '{size}': the pitch is too coarse for the diameter"));
    }
    let (mut real, mut left, mut start) = (false, false, false);
    let mut given: [Option<String>; 5] = Default::default();
    const WORDS: [&str; 5] = ["length", "depth", "crest", "root", "runout"];
    for c in clauses {
        let value = c.strip_suffix(')').and_then(|c| c.split_once('('));
        match (c.as_str(), value.and_then(|(w, v)| WORDS.iter().position(|x| *x == w).map(|k| (k, v.trim())))) {
            ("real", _) => real = true,
            ("left", _) => left = true,
            ("start", _) => start = true,
            (_, Some((k, v))) => {
                ex(v)?;
                given[k] = Some(v.to_string());
            }
            _ => return Err(format!("unexpected '{c}' ({USE})")),
        }
    }
    let [length_src, depth_src, crest_src, root_src, runout_src] = given;
    let length = length_src.as_deref().map(ex).transpose()?;
    Ok((target.clone(), Thread { d, pitch, length, real, length_src, left, depth_src, crest_src, root_src, runout_src, start, rod_r: None }))
}

/// The statements that stand for a round rod or pipe end with cut ridges.
pub(super) struct Rod {
    /// (head, rest) of the body that takes the place of the rod: the whole rod, or its thread.
    pub bodies: Vec<(&'static str, String)>,
    /// The union that carries the rod's name when a plain part stays.
    pub group: Option<String>,
    pub radius: Expr,
}

/// An outer thread on `extrude <name> circle|ring(..) z(a, b)`: the threaded length is a helical
/// sweep (closed, exact volume, plain rod away from fine detail), a plain length stays extruded
/// and the two are one body; the bore of a pipe is cut through both.
pub(super) fn rod(rest: &str, t: &Thread) -> Result<Rod, String> {
    let it = items(rest)?;
    let Some((name, None)) = it.first().cloned() else { return Err("a thread needs a named body".into()) };
    let shape = format!("thread {name}: cut ridges go on a round rod or pipe, extrude {name} circle(cx, cy, r) z(a, b)");
    let (mut round, mut range, mut dir, mut look) = (None, None, String::new(), String::new());
    for (w, a) in &it[1..] {
        match (w.as_str(), a) {
            ("circle" | "ring", Some(a)) => round = Some((w == "ring", split_top(a))),
            ("z", Some(a)) => range = Some(split_top(a)),
            ("dir", Some(a)) => dir = format!(" dir({a})"),
            ("mat" | "color" | "show" | "inside", Some(a)) => look.push_str(&format!(" {w}({a})")),
            _ => return Err(format!("{shape}; `{w}` does not go with it (copies: pattern)")),
        }
    }
    let (Some((ring, c)), Some(z)) = (round, range) else { return Err(shape) };
    if c.len() != 3 + ring as usize || z.len() != 2 {
        return Err(shape);
    }
    let radius = ex(&c[2])?;
    let (p, major) = (t.pitch * 1000.0, t.d / 2.0 * 1000.0);
    let or = |v: &Option<String>, d: f64| v.clone().unwrap_or_else(|| format!("{d}mm"));
    let (h, crest, root) = (or(&t.depth_src, 0.6 * p), or(&t.crest_src, 0.1 * p), or(&t.root_src, 0.1 * p));
    let core = format!("({major}mm - ({h}))");
    let poly = format!(
        "poly({core}, 0, {core}, ({root}) / 2, {major}mm, ({p}mm - ({crest})) / 2, {major}mm, ({p}mm + ({crest})) / 2, {core}, {p}mm - ({root}) / 2, {core}, {p}mm)"
    );
    let (a, b) = (&z[0], &z[1]);
    // the range of the ridges, and of what stays plain
    let (ridged, plain) = match &t.length_src {
        None => ((a.clone(), b.clone()), None),
        Some(l) if t.start => ((a.clone(), format!("({a}) + ({l})")), Some((format!("({a}) + ({l})"), b.clone()))),
        Some(l) => ((format!("({b}) - ({l})"), b.clone()), Some((a.clone(), format!("({b}) - ({l})")))),
    };
    let fade = match (&t.runout_src, &plain) {
        (Some(r), _) => Some(r.clone()),
        (None, Some(_)) => Some(format!("{p}mm")),
        (None, None) => None,
    };
    let fade = fade.map_or(String::new(), |r| match t.start {
        true => format!(" runout(0mm, {r})"),
        false => format!(" runout({r}, 0mm)"),
    });
    let left = if t.left { " left" } else { "" };
    let (own, ridge_name) = match plain {
        None => (None, name.clone()),
        Some(range) => (Some(range), format!("{name}_thread")),
    };
    let axis = format!("axis({}, {}){dir}", c[0], c[1]);
    let mut bodies = vec![(
        "sweep",
        format!("{ridge_name} {poly} helix({p}mm) z({}, {}) core({core}){left}{fade} {axis}{look}", ridged.0, ridged.1),
    )];
    let group = own.map(|(lo, hi)| {
        let outline = format!("{}({})", if ring { "ring" } else { "circle" }, c.join(", "));
        bodies.push(("extrude", format!("{name}_shank {outline} z({lo}, {hi}){dir}{look}")));
        format!("{name} parts({name}_shank, {name}_thread) union")
    });
    if ring {
        bodies.push(("extrude", format!("{name}_bore circle({}, {}, {}) z(({a}) - 1mm, ({b}) + 1mm){dir} void cuts({name})", c[0], c[1], c[3])));
    }
    Ok(Rod { bodies, group, radius })
}

/// Words split by space outside brackets.
fn items_thread(rest: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (vec![], String::new(), 0i32);
    for c in rest.chars() {
        depth += (c == '(') as i32 - (c == ')') as i32;
        if c.is_whitespace() && depth <= 0 {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `pattern <name> of(A, B) linear(..)|polar(..)|..`: the features repeated as one, a group
/// that joins nothing.
pub(super) fn pattern(rest: &str) -> Result<repeat::Group, String> {
    const USE: &str = "pattern <name> of(hole or body, ..) linear(n, dx, dy, dz) | polar(n, cx, cy[, sweep][, x|y]) | grid | mirror";
    let it = items(rest)?;
    let Some((name, None)) = it.first().cloned() else { return Err(USE.into()) };
    let mut text = name;
    for (w, a) in &it[1..] {
        let Some(a) = a else { return Err(format!("unexpected '{w}' ({USE})")) };
        let w = match w.as_str() {
            "of" => "parts",
            "linear" => "array",
            w => w,
        };
        text.push_str(&format!(" {w}({a})"));
    }
    repeat::group(&text)
}

impl HoleDef {
    /// The diameter text: its own, else the tap drill of its thread.
    fn diameter(&self) -> Result<String, String> {
        match (&self.d_src, &self.thread) {
            (Some(d), _) => Ok(d.clone()),
            (None, Some(t)) => Ok(format!("{}mm", (t.d - t.pitch) * 1000.0)),
            (None, None) => Err(format!("hole {}: give d(diameter) or a thread for it", self.name)),
        }
    }

    /// The void body that cuts it; `through`: the depth of a through hole, m.
    pub(super) fn solid(&self, through: f64) -> Result<Solid, String> {
        let k = match self.axis {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        };
        // the two coordinates across the axis, as a revolve takes them
        let (p, q) = [(1, 2), (0, 2), (0, 1)][k];
        let letter = ["x", "y", "z"][k];
        let s = if self.sense < 0.0 { "-" } else { "+" };
        let back = if self.sense < 0.0 { "+" } else { "-" };
        let at = &self.at_src[k];
        let h0 = format!("({at}) {back} {PAST}");
        let depth = self.depth_src.clone().unwrap_or_else(|| format!("{}mm", through * 1000.0));
        let h1 = format!("({at}) {s} ({depth})");
        let d = self.diameter()?;
        let axis = format!("axis({}, {}) dir({letter})", self.at_src[p], self.at_src[q]);
        let head = format!("{}{}", self.name, self.rest);
        if let Some(t) = self.thread.as_ref().filter(|t| t.real) {
            if self.csink_src.is_some() || self.cbore_src.is_some() {
                return Err(format!("hole {}: a real thread takes no countersink or counterbore yet; leave out `real`", self.name));
            }
            let (r, crest, pitch) = (format!("(({d}) / 2)"), t.d / 2.0 * 1000.0, t.pitch * 1000.0);
            let long = t.length_src.clone().unwrap_or(depth);
            let end = format!("({at}) {s} ({long})");
            let (lo, hi) = if self.sense < 0.0 { (end, h0) } else { (h0, end) };
            let left = if t.left { " left" } else { "" };
            let text = format!(
                "{head}{left} void poly({r}, 0, {crest}mm, {}mm, {crest}mm, {}mm, {r}, {pitch}mm) helix({pitch}mm) z({lo}, {hi}) core({r}) {axis}",
                0.45 * pitch,
                0.55 * pitch
            );
            return solid("sweep", &text);
        }
        let r = format!("(({d}) / 2)");
        let mut pts = vec![format!("0, {h0}")];
        if let Some([cd, angle]) = &self.csink_src {
            let big = format!("(({cd}) / 2)");
            let deep = format!("({at}) {s} ({big} - {r}) / tan(({angle}) / 2)");
            pts.extend([format!("{big}, {h0}"), format!("{big}, {at}"), format!("{r}, {deep}")]);
        } else if let Some([cd, down]) = &self.cbore_src {
            let big = format!("(({cd}) / 2)");
            let floor = format!("({at}) {s} ({down})");
            pts.extend([format!("{big}, {h0}"), format!("{big}, {floor}"), format!("{r}, {floor}")]);
        } else {
            pts.push(format!("{r}, {h0}"));
        }
        pts.extend([format!("{r}, {h1}"), format!("0, {h1}")]);
        solid("revolve", &format!("{head} void poly({}) {axis}", pts.join(", ")))
    }

    pub(super) fn void_solid(&self) -> Result<Solid, String> {
        self.solid(THROUGH_M)
    }
}

impl Family {
    /// The through holes as bodies reaching past everything the family builds.
    pub(super) fn through_voids(&self, r: &Resolved) -> Vec<Solid> {
        let through: Vec<&HoleDef> = self.holes.iter().filter(|h| h.depth.is_none()).collect();
        if through.is_empty() {
            return vec![];
        }
        let reach = self.body_span(r).map_or(THROUGH_M, |s| s + 1e-3);
        through.iter().filter_map(|h| h.solid(reach).ok()).collect()
    }

    /// Refuses sizes that cannot be: nothing positive, or a countersink or counterbore that does
    /// not fit its hole.
    /// Refuses sizes that cannot be: nothing positive, or a countersink or counterbore that does
    /// not fit its hole.
    /// A size that follows a copy number is left to the cut.
    pub(super) fn check_holes(&self, r: &Resolved) -> Result<(), FamilyError> {
        let val = |e: &Expr| e.eval(&|s| r.nums.get(s).copied()).ok().map(|q| q.v);
        for (name, t) in self.body_threads.iter().filter(|x| !r.hidden.contains(&x.0)) {
            let Some(written) = t.rod_r.as_ref().and_then(val) else { continue };
            if (written - t.d / 2.0).abs() > 0.05e-3 {
                let mm = |v: f64| (v * 1e6).round() / 1000.0;
                let msg = format!(
                    "thread M{}: the rod or pipe it is cut on has the radius {}mm, this one has {}mm",
                    mm(t.d),
                    mm(t.d / 2.0),
                    mm(written)
                );
                return Err(FamilyError::Geometry { solid: name.clone(), msg });
            }
        }
        for h in self.holes.iter().filter(|h| !r.hidden.contains(&h.name)) {
            let tap = h.thread.as_ref().map(|t| t.d - t.pitch);
            let Some(d) = h.d.as_ref().map_or(tap, val) else { continue };
            let depth = h.depth.as_ref().and_then(val);
            let countersink = h.csink.as_ref().and_then(|[a, b]| val(a).zip(val(b)));
            let counterbore = h.cbore.as_ref().and_then(|[a, b]| val(a).zip(val(b)));
            let bad = |msg: String| Err(FamilyError::Geometry { solid: h.name.clone(), msg });
            let mm = |v: f64| format!("{}mm", (v * 1e6).round() / 1000.0);
            if d <= 0.0 {
                return bad(format!("d({}) is a diameter above 0", mm(d)));
            }
            if let Some(x) = depth.filter(|x| *x <= 0.0) {
                return bad(format!("depth({}) is above 0", mm(x)));
            }
            let deep = |v: f64| depth.is_some_and(|x| v > x + 1e-9);
            if let Some((cd, angle)) = countersink {
                if cd <= d || angle <= 0.0 || angle >= std::f64::consts::PI {
                    return bad(format!("csink({}, ..) is wider than the hole of {}, its angle between 0 and 180deg", mm(cd), mm(d)));
                }
                let down = (cd - d) / 2.0 / (angle / 2.0).tan();
                if deep(down) {
                    return bad(format!("the countersink goes {} down, deeper than the hole of {}", mm(down), mm(depth.unwrap_or(0.0))));
                }
            }
            if let Some((cd, down)) = counterbore {
                if cd <= d || down <= 0.0 {
                    return bad(format!("cbore({}, {}) is wider than the hole of {} and deeper than 0", mm(cd), mm(down), mm(d)));
                }
                if deep(down) {
                    return bad(format!("the counterbore of {} is deeper than the hole of {}", mm(down), mm(depth.unwrap_or(0.0))));
                }
            }
        }
        Ok(())
    }

    /// Every hole of every placed copy.
    pub fn holes(&self, r: &Resolved) -> Result<Vec<HoleSpec>, FamilyError> {
        let mut out = vec![];
        for h in &self.holes {
            let Some(s) = self.solids.iter().find(|s| s.name == h.name) else { continue };
            if r.hidden.contains(&s.name) {
                continue;
            }
            for (env, tfs) in self.placements_of(s, r, Lod::Coarse)? {
                let val = |e: &Expr, d: expr::Dim, what: &str| super::build::num(e, &env, d, what);
                let at = [
                    val(&h.at[0], LENGTH, "at")?,
                    val(&h.at[1], LENGTH, "at")?,
                    val(&h.at[2], LENGTH, "at")?,
                ];
                let thread = match &h.thread {
                    Some(t) => Some(ThreadSpec {
                        d: t.d,
                        pitch: t.pitch,
                        length: t.length.as_ref().map(|l| val(l, LENGTH, "length")).transpose()?,
                        real: t.real,
                    }),
                    None => None,
                };
                let d = match &h.d {
                    Some(d) => val(d, LENGTH, "d")?,
                    None => thread.map_or(0.0, |t| t.d - t.pitch),
                };
                let depth = h.depth.as_ref().map(|e| val(e, LENGTH, "depth")).transpose()?;
                let countersink = match &h.csink {
                    Some([a, b]) => Some((val(a, LENGTH, "csink")?, val(b, ANGLE, "csink")?)),
                    None => None,
                };
                let counterbore = match &h.cbore {
                    Some([a, b]) => Some((val(a, LENGTH, "cbore")?, val(b, LENGTH, "cbore")?)),
                    None => None,
                };
                let k = h.axis as usize;
                let mut to = at;
                to[k] += h.sense;
                for tf in &tfs {
                    let a = tf.p3(crate::math::v3(at[0], at[1], at[2]));
                    let b = tf.p3(crate::math::v3(to[0], to[1], to[2]));
                    out.push(HoleSpec {
                        name: h.name.clone(),
                        cuts: s.cuts.clone().unwrap_or_default(),
                        at: [a.x, a.y, a.z],
                        dir: [b.x - a.x, b.y - a.y, b.z - a.z],
                        d,
                        depth,
                        countersink,
                        counterbore,
                        thread,
                    });
                }
            }
        }
        Ok(out)
    }
}
