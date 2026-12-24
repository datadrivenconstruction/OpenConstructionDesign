// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The workshop sheet of a family of several parts, drawn from the family itself: front, side
//! and top views, a section, an isometric and an exploded view with balloons, the parts list,
//! the holes, the tolerances and chains. Lines are those of the hidden-line projection, and the
//! marks go into the same sheet as any other, so every export carries them.

use std::collections::BTreeMap;

use ddc_geom::component::ext::Cons;
use ddc_geom::component::expr::Expr;
use ddc_geom::component::placed::{Hole, PlacedPart};
use ddc_geom::component::tol::{self, Link, Tolerance};
use ddc_geom::component::{Axis, Family, Lod, Resolved};
use ddc_geom::csg::Body;
use ddc_geom::section::axon::{axon_lines, ViewDir};
use ddc_geom::{v2, v3, Tol, V3};
use ddc_model::{DsetSheet, ElKey, Model, SheetDef};

use super::assembly::{parse_assembly_key, AssemblyOptions, AssemblyPlan, ISO_PITCH, ISO_YAW};
use super::dset_blocks::given;
use super::family_place::{Rect, Taken};
use super::output::stamp_from_project;
use super::set::Ctx;
use super::table::{wrap, Layout, Table};
use super::{LengthUnits, Mark, Pen, SheetArea, SheetError, CUT, DIMS, HATCH, NOTES, SCHED, TITLES};

/// Sheet field of a family's assembly sheet: "auto", or the scale the person chose.
pub const FAMILY_FIELD: &str = "assembly_family";
/// Sheet field: how far the exploded view draws the parts apart, 1 by default.
pub const EXPLODE_FIELD: &str = "assembly_explode";

/// Drawing scales from 10:1 to 1:500, as denominators.
const SCALE_LIST: [f64; 12] = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0];
const TEXT: f64 = 2.5;
const TITLE: f64 = 3.5;
const TABLE_W: f64 = 175.0;
/// Paper kept around a view inside its cell, mm: dimensions, balloons and the title.
const ROOM: (f64, f64) = (36.0, 30.0);

pub(super) struct Subject {
    family: Family,
    r: Resolved,
    parts: Vec<PlacedPart>,
}

fn me(e: impl std::fmt::Display) -> SheetError {
    SheetError(e.to_string())
}

/// A family drawn part by part: it says how its parts are put together or checked, or it has
/// more than one of them.
fn for_the_workshop(f: &Family) -> bool {
    !f.ext.mates.is_empty() || !f.ext.marks.is_empty() || f.ext.nests.len() >= 2
}

/// The family `keys` stand for: instances of one family drawn part by part. `None` for
/// anything else.
pub(super) fn subject(m: &Model, keys: &[ElKey]) -> Result<Option<Subject>, SheetError> {
    let Some((_, id)) = keys.first() else { return Ok(None) };
    if keys.iter().any(|k| k.0 != "comp") {
        return Ok(None);
    }
    let (family, r, _) = m.component_built(*id, Lod::Coarse).map_err(me)?;
    let all = m.family_instances(&family.name).map_err(me)?;
    if !for_the_workshop(&family) || !keys.iter().all(|k| all.contains(k)) {
        return Ok(None);
    }
    let parts = family.placed_parts(&r).map_err(me)?;
    if parts.is_empty() {
        return Err(SheetError(format!("the family '{}' has no bodies to draw", family.name)));
    }
    Ok(Some(Subject { family, r, parts }))
}

/// The assembly sheet of a family as data: no model views, the drawing is composed with the
/// sheet, so it follows the family. The smallest paper that holds it at 1:2 or finer, else the
/// one with the finest scale.
pub(super) fn plan(m: &Model, s: &Subject, key: String, opt: &AssemblyOptions, ctx: &Ctx) -> Result<AssemblyPlan, SheetError> {
    let forced = match opt.scale {
        Some(v) if !(v > 0.0 && v.is_finite()) => return Err(SheetError(format!("scale 1:{v} is not a scale"))),
        v => v,
    };
    let mut project = m.project_fields().map_err(me)?;
    project.retain(|k, v| given(k, v, ctx.text));
    project.extend(opt.stamp.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.clone(), v.trim().to_string())));
    let name = match opt.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => (ctx.text)("asm.sheet").replace("{what}", &s.family.name),
    };
    let papers: Vec<&str> = match &opt.paper {
        Some(p) => vec![p.as_str()],
        None => vec!["A3", "A2", "A1", "A0"],
    };
    let mut chosen: Option<(SheetDef, Drawn)> = None;
    for paper in papers {
        let mut def = SheetDef {
            number: String::new(),
            name: name.clone(),
            paper: paper.to_string(),
            landscape: true,
            standard: opt.standard.clone(),
            fields: stamp_from_project(&opt.standard, &project),
        };
        let area = SheetArea::of_def(m, &def)?;
        let drawn = draw(&mut vec![], s, area, m, ctx, 1.0, forced)?;
        if !drawn.fits || chosen.as_ref().is_some_and(|c| c.1.scale <= drawn.scale) {
            continue;
        }
        def.fields.insert(FAMILY_FIELD.into(), forced.map_or_else(|| "auto".into(), |v| v.to_string()));
        def.fields.insert("scale".into(), scale_label(drawn.scale));
        let readable = drawn.scale <= 2.0;
        chosen = Some((def, drawn));
        if readable {
            break;
        }
    }
    let Some((def, drawn)) = chosen else {
        return Err(SheetError(format!("the family '{}' does not fit on the sheet", s.family.name)));
    };
    Ok(AssemblyPlan {
        key,
        views: vec![],
        dims: vec![],
        scale: drawn.scale,
        paper: def.paper.clone(),
        sheet: DsetSheet { key: "assembly".into(), def, viewports: vec![], schedules: vec![] },
        parts: drawn.rows,
        iso: None,
        warnings: [drawn.warnings, drawn.states].concat(),
    })
}

/// Draws the family sheet `def` into `marks`, from the family as it is now.
pub(super) fn redraw(
    marks: &mut Vec<(Option<usize>, Mark)>,
    m: &Model,
    def: &SheetDef,
    ctx: &Ctx,
) -> Result<Vec<String>, SheetError> {
    let (Some(how), Some(key)) = (def.fields.get(FAMILY_FIELD), def.fields.get(ddc_model::ASSEMBLY_FIELD)) else {
        return Ok(vec![]);
    };
    let there = m.components(None).map_err(me)?;
    let keys: Vec<ElKey> = parse_assembly_key(key)?.into_iter().filter(|k| there.contains(&k.1)).collect();
    let Some(s) = subject(m, &keys)? else { return Ok(vec![]) };
    let spread = def
        .fields
        .get(EXPLODE_FIELD)
        .and_then(|v| ddc_model::parse_stored(v))
        .filter(|v| v.is_finite() && (0.0..=10.0).contains(v))
        .unwrap_or(1.0);
    let area = SheetArea::of_def(m, def)?;
    Ok(draw(marks, &s, area, m, ctx, spread, how.parse().ok())?.warnings)
}

impl Subject {
    /// Items of the parts list: indices of the parts alike, in the order they first appear.
    fn items(&self) -> Vec<Vec<usize>> {
        let mut out: Vec<Vec<usize>> = vec![];
        for (k, p) in self.parts.iter().enumerate() {
            match out.iter_mut().find(|i| self.parts[i[0]].key == p.key) {
                Some(i) => i.push(k),
                None => out.push(vec![k]),
            }
        }
        out
    }
}

fn bounds(pts: &[V3]) -> [V3; 2] {
    let mut b = [v3(f64::MAX, f64::MAX, f64::MAX), v3(f64::MIN, f64::MIN, f64::MIN)];
    for p in pts {
        b[0] = v3(b[0].x.min(p.x), b[0].y.min(p.y), b[0].z.min(p.z));
        b[1] = v3(b[1].x.max(p.x), b[1].y.max(p.y), b[1].z.max(p.z));
    }
    b
}

fn mid(b: [V3; 2]) -> V3 {
    (b[0] + b[1]) * 0.5
}

/// Where the exploded view moves each part: away from what it is mated to, along the way the
/// mate holds, part after part from the first; a part with no mate moves out from the middle.
fn explode(s: &Subject, spread: f64) -> Result<Vec<V3>, SheetError> {
    let report = s.family.ext.mate_report(&s.family, &s.r).map_err(me)?;
    let boxes: Vec<[V3; 2]> = s.parts.iter().map(|p| bounds(&p.mesh.positions)).collect();
    let all = bounds(&boxes.iter().flatten().copied().collect::<Vec<_>>());
    let centre = mid(all);
    let biggest = (all[1] - all[0]).len().max(1e-3);
    let mut moved: Vec<Option<V3>> = vec![None; s.parts.len()];
    moved[0] = Some(v3(0.0, 0.0, 0.0));
    let find = |n: &Option<String>| n.as_ref().and_then(|n| s.parts.iter().position(|p| &p.name == n));
    loop {
        let mut any = false;
        for (a, b, u) in &report.joins {
            let (ka, kb) = (find(a), find(b));
            let (child, from) = match (ka, kb) {
                (Some(x), Some(y)) if moved[x].is_some() && moved[y].is_none() => (y, Some(x)),
                (Some(x), Some(y)) if moved[y].is_some() && moved[x].is_none() => (x, Some(y)),
                (Some(x), None) if a.is_some() && b.is_none() && moved[x].is_none() => (x, None),
                (None, Some(y)) if a.is_none() && moved[y].is_none() => (y, None),
                _ => continue,
            };
            let base = from.map_or(centre, |k| mid(boxes[k]));
            let side = (mid(boxes[child]) - base).dot(*u);
            let sign = if side < -1e-9 { -1.0 } else { 1.0 };
            let size = (boxes[child][1] - boxes[child][0]).dot(v3(u.x.abs(), u.y.abs(), u.z.abs()));
            let start = from.and_then(|k| moved[k]).unwrap_or(v3(0.0, 0.0, 0.0));
            moved[child] = Some(start + *u * (sign * spread * (size + 0.2 * biggest)));
            any = true;
            break;
        }
        if !any {
            break;
        }
    }
    Ok(moved
        .into_iter()
        .enumerate()
        .map(|(k, m)| {
            m.unwrap_or_else(|| {
                let d = mid(boxes[k]) - centre;
                if d.len() > 1e-6 * biggest {
                    d * spread
                } else {
                    v3(0.0, 0.0, 0.4 * biggest * spread)
                }
            })
        })
        .collect())
}

/// A view in its own drawing coordinates (m).
struct View {
    dir: ViewDir,
    lines: Vec<([f64; 2], [f64; 2])>,
    bb: [f64; 4],
}

fn view(bodies: &[Body], yaw: f64, pitch: f64) -> Result<View, SheetError> {
    let dir = ViewDir::orbit(yaw, pitch).ok_or_else(|| SheetError("no view direction".into()))?;
    let lines: Vec<([f64; 2], [f64; 2])> = axon_lines(bodies, &dir).into_iter().map(|l| ([l.a.x, l.a.y], [l.b.x, l.b.y])).collect();
    let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in lines.iter().flat_map(|l| [l.0, l.1]) {
        bb = [bb[0].min(p[0]), bb[1].min(p[1]), bb[2].max(p[0]), bb[3].max(p[1])];
    }
    if lines.is_empty() {
        bb = [0.0; 4];
    }
    Ok(View { dir, lines, bb })
}

fn size(v: &View) -> (f64, f64) {
    (v.bb[2] - v.bb[0], v.bb[3] - v.bb[1])
}

/// The finest scale at which every view fits its cell.
fn scale_for(views: &[&View], cell: (f64, f64)) -> f64 {
    let fits = |s: f64| {
        views.iter().all(|v| {
            let (w, h) = size(v);
            w * 1000.0 / s <= cell.0 - ROOM.0 && h * 1000.0 / s <= cell.1 - ROOM.1
        })
    };
    SCALE_LIST.into_iter().find(|&s| fits(s)).unwrap_or(SCALE_LIST[SCALE_LIST.len() - 1])
}

pub(super) fn scale_label(s: f64) -> String {
    if s < 1.0 {
        format!("{}:1", (1.0 / s).round())
    } else {
        format!("1:{s}")
    }
}

/// A view set on the sheet: drawing point (m) to paper (mm).
#[derive(Clone, Copy)]
struct Place {
    scale: f64,
    at: [f64; 2],
    mid: [f64; 2],
}

impl Place {
    fn new(v: &View, scale: f64, cell: [f64; 4]) -> Place {
        Place {
            scale,
            at: [(cell[0] + cell[2]) / 2.0, (cell[1] + cell[3]) / 2.0],
            mid: [(v.bb[0] + v.bb[2]) / 2.0, (v.bb[1] + v.bb[3]) / 2.0],
        }
    }
    fn p(&self, q: [f64; 2]) -> [f64; 2] {
        let k = 1000.0 / self.scale;
        [self.at[0] + (q[0] - self.mid[0]) * k, self.at[1] + (q[1] - self.mid[1]) * k]
    }
}

struct Words<'a> {
    text: &'a dyn Fn(&str) -> String,
    imperial: bool,
    sep: String,
}

impl Words<'_> {
    fn t(&self, k: &str) -> String {
        (self.text)(k)
    }
    fn number(&self, v: f64, digits: usize) -> String {
        let s = format!("{v:.digits$}");
        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
        let s = if s == "-0" { "0" } else { s };
        s.replace('.', &self.sep)
    }
    /// A length in mm, or in inches with their mark.
    fn len(&self, m: f64) -> String {
        if self.imperial {
            format!("{}\"", self.number(m / 0.0254, 4))
        } else {
            self.number(m * 1000.0, 3)
        }
    }
    fn dev(&self, m: f64) -> String {
        let s = self.len(m);
        if m > 0.0 {
            format!("+{s}")
        } else {
            s
        }
    }
    /// `±0.1`, or `+0.021/0 H7`.
    fn tolerance(&self, t: &Tolerance) -> String {
        let mut s = if t.upper > 0.0 && (t.upper + t.lower).abs() < 1e-12 {
            format!("±{}", self.len(t.upper))
        } else {
            format!("{}/{}", self.dev(t.upper), self.dev(t.lower))
        };
        if let Some(f) = &t.fit {
            s.push(' ');
            s.push_str(f);
        }
        s
    }
}

fn lines(pen: &mut Pen, v: &View, at: Place) {
    for (a, b) in &v.lines {
        pen.line(vec![at.p(*a), at.p(*b)], false, 0.35, CUT);
    }
}

fn title(pen: &mut Pen, cell: [f64; 4], s: &str, scale: f64) {
    let s = format!("{s}  {}", scale_label(scale));
    let x = (cell[0] + cell[2] - super::text_w(&s, TITLE)) / 2.0;
    pen.text([x, cell[1] + 2.0], TITLE, 0.0, &s, TITLES);
}

fn arrow(pen: &mut Pen, tip: [f64; 2], dir: [f64; 2]) {
    let (l, w) = (2.0, 0.45);
    let back = [tip[0] - dir[0] * l, tip[1] - dir[1] * l];
    let n = [-dir[1] * w, dir[0] * w];
    pen.fill(vec![vec![tip, [back[0] + n[0], back[1] + n[1]], [back[0] - n[0], back[1] - n[1]]]], 0, DIMS);
}

/// A horizontal dimension from `x0` to `x1` at height `y`, its witness lines from `from`.
fn dim_across(pen: &mut Pen, x0: f64, x1: f64, from: f64, y: f64, s: &str) -> Rect {
    for x in [x0, x1] {
        pen.line(vec![[x, from - 1.0], [x, y - 1.5]], false, 0.18, DIMS);
    }
    pen.line(vec![[x0, y], [x1, y]], false, 0.18, DIMS);
    arrow(pen, [x0, y], [-1.0, 0.0]);
    arrow(pen, [x1, y], [1.0, 0.0]);
    let w = super::text_w(s, TEXT);
    pen.text([(x0 + x1 - w) / 2.0, y + 0.8], TEXT, 0.0, s, DIMS);
    let over = ((w - (x1 - x0)) / 2.0).max(0.5);
    [x0 - over, y - 1.0, x1 + over, y + 0.8 + TEXT]
}

/// The same upright, on the line `x`.
fn dim_up(pen: &mut Pen, y0: f64, y1: f64, from: f64, x: f64, s: &str) -> Rect {
    for y in [y0, y1] {
        pen.line(vec![[from - 1.0, y], [x - 1.5, y]], false, 0.18, DIMS);
    }
    pen.line(vec![[x, y0], [x, y1]], false, 0.18, DIMS);
    arrow(pen, [x, y0], [0.0, -1.0]);
    arrow(pen, [x, y1], [0.0, 1.0]);
    let w = super::text_w(s, TEXT);
    pen.text([x - 0.8, (y0 + y1 - w) / 2.0], TEXT, 90.0, s, DIMS);
    let over = ((w - (y1 - y0)) / 2.0).max(0.5);
    [x - 0.8 - TEXT, y0 - over, x + 1.0, y1 + over]
}

/// The sizes of the family that have their own tolerance and hold two planes apart, along `axis`:
/// (from, to) as coordinates of the drawing, and the text.
fn toleranced(s: &Subject, w: &Words, axis: Axis, origin: f64) -> Vec<(f64, f64, String)> {
    s.family
        .ext
        .cons
        .iter()
        .filter_map(|c| {
            let Cons::Dim { value: Expr::Var(n), a, b } = c else { return None };
            let t = s.family.ext.marks.tolerances.iter().find(|t| t.param.as_deref() == Some(n.as_str()))?;
            let plane = |name: &str| {
                (plane_axis(s, None, name) == Some(axis)).then(|| s.r.num(name)).flatten()
            };
            let (x, y) = (plane(a)? - origin, plane(b)? - origin);
            Some((x.min(y), x.max(y), format!("{} {}", w.len((y - x).abs()), w.tolerance(t))))
        })
        .collect()
}

/// What a leader carries.
enum Note {
    Text(String),
    /// A datum letter in its box, on a filled triangle at the face.
    Datum(String),
    /// A geometric tolerance frame: symbol, zone width and datums, each in a cell.
    Frame { kind: String, value: String, datums: Vec<String> },
}

fn towards(from: [f64; 2], to: [f64; 2]) -> [f64; 2] {
    let d = [to[0] - from[0], to[1] - from[1]];
    let l = d[0].hypot(d[1]).max(1e-9);
    [d[0] / l, d[1] / l]
}

fn boxed(pen: &mut Pen, [x, y]: [f64; 2], w: f64, h: f64) {
    pen.line(vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]], true, 0.18, NOTES);
}

/// The sign of a kind of `tol::KINDS`, drawn about `c` within 5 by 4 mm.
fn symbol(pen: &mut Pen, c: [f64; 2], kind: &str) {
    let lines: &[&[[f64; 2]]] = match kind {
        "straightness" => &[&[[-2.0, 0.0], [2.0, 0.0]]],
        "flatness" => &[&[[-2.0, -1.1], [1.0, -1.1], [2.0, 1.1], [-1.0, 1.1], [-2.0, -1.1]]],
        "cylindricity" => &[&[[-2.1, -1.6], [-0.6, 1.6]], &[[0.6, -1.6], [2.1, 1.6]]],
        "parallelism" => &[&[[-1.6, -1.6], [0.0, 1.6]], &[[0.0, -1.6], [1.6, 1.6]]],
        "perpendicularity" => &[&[[-1.8, -1.5], [1.8, -1.5]], &[[0.0, -1.5], [0.0, 1.6]]],
        "angularity" => &[&[[1.8, -1.5], [-1.8, -1.5], [1.2, 1.5]]],
        "position" => &[&[[-2.1, 0.0], [2.1, 0.0]], &[[0.0, -2.1], [0.0, 2.1]]],
        "symmetry" => &[&[[-1.2, 1.1], [1.2, 1.1]], &[[-2.0, 0.0], [2.0, 0.0]], &[[-1.2, -1.1], [1.2, -1.1]]],
        _ => &[],
    };
    for l in lines {
        pen.line(l.iter().map(|p| [c[0] + p[0], c[1] + p[1]]).collect(), false, 0.25, NOTES);
    }
    let circles: &[f64] = match kind {
        "roundness" => &[1.6],
        "cylindricity" => &[1.0],
        "position" => &[1.3],
        "concentricity" => &[1.7, 0.8],
        _ => &[],
    };
    for &r in circles {
        pen.out.push((pen.vp, Mark::Arc { c, r, a0: 0.0, a1: 360.0, weight: 0.25, rgb: None, layer: NOTES }));
    }
}

/// Callouts of one view, each beside the outline near its point. One with no clear place left
/// is stacked in the upper left of the cell.
fn callouts(pen: &mut Pen, taken: &mut Taken, view: Rect, cell: Rect, notes: &[([f64; 2], Note)]) {
    let mut top = cell[3] - 3.0;
    for (p, note) in notes {
        let size = match note {
            Note::Text(s) => (super::text_w(s, TEXT), TEXT + 1.0),
            Note::Datum(_) => (5.0, 5.0),
            Note::Frame { value, datums, .. } => {
                (6.0 + super::text_w(value, TEXT) + 2.0 + 5.0 * datums.len() as f64, 5.0)
            }
        };
        let underlined = matches!(note, Note::Text(_));
        let ([x, y, x1, _], from) = taken.place(view, cell, *p, size, underlined).unwrap_or_else(|| {
            let (x, y) = (cell[0] + 2.0, top - size.1);
            top = y - 1.5;
            let from = [x + size.0, if underlined { y } else { y + size.1 / 2.0 }];
            let b = [x, y, x + size.0, y + size.1];
            taken.keep(b, from, *p);
            (b, from)
        });
        match note {
            Note::Text(s) => {
                pen.text([x, y + 0.8], TEXT, 0.0, s, NOTES);
                let other = if from[0] > x + 0.1 { x } else { x1 };
                pen.line(vec![[other, y], from, *p], false, 0.13, NOTES);
                arrow(pen, *p, towards(from, *p));
            }
            Note::Datum(letter) => {
                boxed(pen, [x, y], 5.0, 5.0);
                pen.text([x + 2.5 - super::text_w(letter, TEXT) / 2.0, y + 1.3], TEXT, 0.0, letter, NOTES);
                let d = towards(from, *p);
                let base = |side: f64| [p[0] - d[1] * side, p[1] + d[0] * side];
                let apex = [p[0] - d[0] * 2.0, p[1] - d[1] * 2.0];
                pen.fill(vec![vec![base(1.2), apex, base(-1.2)]], 0, NOTES);
                pen.line(vec![from, apex], false, 0.13, NOTES);
            }
            Note::Frame { kind, value, datums } => {
                let cells = [6.0, super::text_w(value, TEXT) + 2.0].into_iter().chain(datums.iter().map(|_| 5.0));
                let mut at = x;
                for (i, w) in cells.enumerate() {
                    boxed(pen, [at, y], w, 5.0);
                    match i {
                        0 => symbol(pen, [at + w / 2.0, y + 2.5], kind),
                        1 => pen.text([at + 1.0, y + 1.3], TEXT, 0.0, value, NOTES),
                        _ => {
                            let l = &datums[i - 2];
                            pen.text([at + 2.5 - super::text_w(l, TEXT) / 2.0, y + 1.3], TEXT, 0.0, l, NOTES);
                        }
                    }
                    at += w;
                }
                pen.line(vec![from, *p], false, 0.13, NOTES);
                arrow(pen, *p, towards(from, *p));
            }
        }
    }
}

/// View (0 front, 1 side, 2 top) and point for `<part>.<name>` or a plane of the family: the
/// face of the part the plane names, or the mouth of its hole of that name.
fn face_of(s: &Subject, at: &str) -> Option<(usize, V3)> {
    let (part, name) = match at.split_once('.') {
        Some((p, n)) => (Some(p), n),
        None => (None, at),
    };
    let p = match part {
        Some(p) => s.parts.iter().find(|x| x.name == p),
        None => s.parts.first(),
    }?;
    let b = bounds(&p.mesh.positions);
    let c = mid(b);
    Some(match plane_axis(s, part.map(|_| p.family.as_str()), name) {
        Some(Axis::Z) => (0, v3(c.x, c.y, b[1].z)),
        Some(Axis::X) => (0, v3(b[1].x, c.y, c.z)),
        Some(Axis::Y) => (2, v3(c.x, b[1].y, c.z)),
        None => {
            let h = p.holes.iter().find(|h| h.name == name)?;
            (hole_view(h.axis), h.at)
        }
    })
}

/// The view that looks along a hole.
fn hole_view(axis: V3) -> usize {
    if axis.z.abs() > 0.5 { 2 } else if axis.y.abs() > 0.5 { 0 } else { 1 }
}

/// Balloons in a column at either side of the cell, in the order of their points' heights, so no
/// two overlap.
fn balloons(pen: &mut Pen, cell: [f64; 4], marks: &[([f64; 2], usize)]) {
    const R: f64 = 3.2;
    let centre = (cell[0] + cell[2]) / 2.0;
    for left in [true, false] {
        let mut side: Vec<&([f64; 2], usize)> = marks.iter().filter(|m| (m.0[0] < centre) == left).collect();
        side.sort_by(|a, b| b.0[1].total_cmp(&a.0[1]));
        let step = (2.0 * R + 1.0).min((cell[3] - cell[1] - 10.0) / side.len().max(1) as f64);
        let x = if left { cell[0] + R + 1.0 } else { cell[2] - R - 1.0 };
        let mut y = cell[3] - R - 1.0;
        for (p, n) in side {
            y = y.min(p[1] + step);
            let at = [x, y.max(cell[1] + 8.0)];
            let d = [p[0] - at[0], p[1] - at[1]];
            let l = d[0].hypot(d[1]).max(1e-9);
            pen.line(vec![[at[0] + d[0] / l * R, at[1] + d[1] / l * R], *p], false, 0.18, NOTES);
            pen.out.push((pen.vp, Mark::Arc { c: at, r: R, a0: 0.0, a1: 360.0, weight: 0.25, rgb: None, layer: NOTES }));
            let s = n.to_string();
            pen.text([at[0] - super::text_w(&s, TEXT) / 2.0, at[1] - TEXT / 2.0], TEXT, 0.0, &s, NOTES);
            y = at[1] - step;
        }
    }
}

/// 45° hatching of the triangles of `body` that lie in the plane y = `cy`.
fn hatch(pen: &mut Pen, body: &Body, cy: f64, dir: &ViewDir, at: Place, flip: bool) {
    let mesh = body.to_mesh();
    let step = 2.0;
    let sign = if flip { -1.0 } else { 1.0 };
    for t in &mesh.triangles {
        let p = t.map(|i| mesh.positions[i as usize]);
        if p.iter().any(|q| (q.y - cy).abs() > 1e-6) {
            continue;
        }
        let q = p.map(|q| {
            let d = dir.project(q);
            at.p([d.x, d.y])
        });
        let f = q.map(|p| p[0] + sign * p[1]);
        let lo = f.iter().copied().fold(f64::MAX, f64::min);
        let hi = f.iter().copied().fold(f64::MIN, f64::max);
        let mut c = (lo / step).ceil() * step;
        while c < hi {
            let mut cut = vec![];
            for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                if (f[i] <= c) != (f[j] <= c) {
                    let k = (c - f[i]) / (f[j] - f[i]);
                    cut.push([q[i][0] + (q[j][0] - q[i][0]) * k, q[i][1] + (q[j][1] - q[i][1]) * k]);
                }
            }
            if cut.len() == 2 {
                pen.line(cut, false, 0.13, HATCH);
            }
            c += step;
        }
    }
}

/// Holes alike, with how many there are and the first of them.
fn hole_groups<'a>(holes: &[(usize, &'a Hole)]) -> Vec<(usize, &'a Hole)> {
    let mut out: Vec<(usize, &Hole)> = vec![];
    for (_, h) in holes {
        match out.iter_mut().find(|g| {
            (g.1.diameter - h.diameter).abs() < 1e-9
                && g.1.through == h.through
                && (h.through || (g.1.depth - h.depth).abs() < 1e-9)
                && (g.1.axis - h.axis).len() < 1e-9
        }) {
            Some(g) => g.0 += 1,
            None => out.push((1, h)),
        }
    }
    out
}

fn material_of(m: &Model, name: &str) -> Option<f64> {
    if name.trim().is_empty() {
        return None;
    }
    m.material(name).ok().and_then(|x| x.spec.density).or_else(|| ddc_model::density(name))
}

fn parts_list(s: &Subject, m: &Model, w: &Words) -> Table {
    let lb = 2.204_622_621_8;
    let mut rows = vec![];
    for (n, item) in s.items().iter().enumerate() {
        let p = &s.parts[item[0]];
        let mut materials: Vec<String> = vec![];
        for (name, _) in &p.bodies {
            let shown = super::dset_content::material_name(name);
            if !shown.is_empty() && !materials.contains(&shown) {
                materials.push(shown);
            }
        }
        // the net volume shared out over the bodies by their gross volumes
        let gross: f64 = p.bodies.iter().map(|b| b.1).sum();
        let mass = p
            .bodies
            .iter()
            .try_fold(0.0, |sum, (name, v)| material_of(m, name).map(|d| sum + d * v))
            .filter(|_| gross > 0.0)
            .map(|kg| kg * p.volume / gross);
        let what = match &p.ty {
            Some(t) => format!("{} {t}", p.family),
            None => p.family.clone(),
        };
        rows.push(vec![
            (n + 1).to_string(),
            what,
            item.len().to_string(),
            materials.join(", "),
            p.size.map(|v| w.len(v)).join(" × "),
            mass.map_or_else(String::new, |kg| w.number(if w.imperial { kg * lb } else { kg }, 3)),
        ]);
    }
    Table {
        title: w.t("fsheet.parts"),
        header: vec![
            "#".into(),
            w.t("fsheet.part"),
            w.t("dset.col.count"),
            w.t("dset.col.material"),
            w.t("fsheet.size"),
            format!("{}, {}", w.t("dset.col.mass"), if w.imperial { "lb" } else { "kg" }),
        ],
        rows,
        swatches: vec![],
    }
}

fn hole_list(s: &Subject, w: &Words, zero: V3) -> Option<Table> {
    let items = s.items();
    let mut rows = vec![];
    for (n, item) in items.iter().enumerate() {
        for &k in item {
            for h in &s.parts[k].holes {
                let at = h.at - zero;
                rows.push(vec![
                    (n + 1).to_string(),
                    w.len(at.x),
                    w.len(at.y),
                    w.len(at.z),
                    format!("Ø{}", w.len(h.diameter)),
                    if h.through { w.t("fsheet.through") } else { w.len(h.depth) },
                ]);
            }
        }
    }
    (!rows.is_empty()).then(|| Table {
        title: w.t("fsheet.holes"),
        header: vec!["#".into(), "X".into(), "Y".into(), "Z".into(), "Ø".into(), w.t("fsheet.depth")],
        rows,
        swatches: vec![],
    })
}

fn tolerance_list(s: &Subject, w: &Words) -> Option<Table> {
    let rows: Vec<Vec<String>> = s
        .family
        .ext
        .marks
        .tolerances
        .iter()
        .filter_map(|t| {
            let n = t.param.as_ref()?;
            let fit = t.fit.as_ref().map_or_else(String::new, |f| format!(" {f}"));
            let shown = s.family.labels.iter().find(|l| &l.0 == n).map_or(n.as_str(), |l| l.1.as_str());
            Some(vec![format!("{shown}{fit}"), w.len(s.r.num(n)?), w.dev(t.upper), w.dev(t.lower)])
        })
        .collect();
    (!rows.is_empty()).then(|| Table {
        title: w.t("fsheet.tolerances"),
        header: vec![String::new(), w.t("fsheet.size"), "+".into(), "-".into()],
        rows,
        swatches: vec![],
    })
}

/// The notes under the tables: the general tolerance, each chain with its formula, and what the
/// mates leave open or say twice.
fn notes(s: &Subject, w: &Words) -> Result<(Vec<String>, Vec<String>), SheetError> {
    let mut out = vec![];
    let marks = &s.family.ext.marks;
    if let Some(t) = marks.general() {
        out.push(w.t("fsheet.general").replace("{t}", &w.tolerance(t)));
    }
    for c in &marks.stacks {
        let links: Vec<Link> = c
            .chain
            .iter()
            .filter_map(|(n, sign)| {
                let t = marks.of(n)?;
                Some(Link { name: n.clone(), sign: *sign, nominal: s.r.num(n)?, upper: t.upper, lower: t.lower })
            })
            .collect();
        let r = tol::stack(links);
        let sum: String = r
            .links
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let op = if l.sign < 0.0 { " - " } else if i > 0 { " + " } else { "" };
                format!("{op}{}", l.name)
            })
            .collect();
        out.push(format!("{} = {sum} = {}", c.name, w.len(r.nominal)));
        out.push(format!("  {}: {} / {}   (ES = ΣES(+) - ΣEI(-), EI = ΣEI(+) - ΣES(-))", w.t("fsheet.worst"), w.dev(r.worst.0), w.dev(r.worst.1)));
        out.push(format!("  {}: {} ± {}   (T = sqrt(Σ((ES-EI)/2)²))", w.t("fsheet.statistical"), w.dev(r.middle), w.len(r.rss)));
    }
    let report = s.family.ext.mate_report(&s.family, &s.r).map_err(me)?;
    let mut states = vec![];
    for (part, slide, turns) in &report.free {
        let mut axes: Vec<&str> = ["X", "Y", "Z"].into_iter().zip(slide).filter(|a| *a.1).map(|a| a.0).collect();
        if *turns {
            axes.push("R(Z)");
        }
        states.push(w.t("fsheet.free").replace("{part}", part).replace("{axes}", &axes.join(", ")));
    }
    for (mate, earlier) in &report.redundant {
        states.push(w.t("fsheet.repeats").replace("{mate}", mate).replace("{earlier}", &earlier.join("; ")));
    }
    out.extend(states.iter().cloned());
    Ok((out, states))
}

/// What drawing the sheet found.
pub(super) struct Drawn {
    /// Scale denominator of the orthographic views.
    pub scale: f64,
    pub rows: usize,
    /// Everything stands inside the frame and clear of the title block.
    pub fits: bool,
    pub warnings: Vec<String>,
    /// What the mates leave open or say twice: printed with the notes, told to whoever makes
    /// the sheet, and no warning of the sheet itself.
    pub states: Vec<String>,
}

/// Draws the sheet of `s` into `marks` within `area`.
pub(super) fn draw(
    marks: &mut Vec<(Option<usize>, Mark)>,
    s: &Subject,
    area: SheetArea,
    m: &Model,
    ctx: &Ctx,
    spread: f64,
    forced: Option<f64>,
) -> Result<Drawn, SheetError> {
    let w = Words { text: ctx.text, imperial: ctx.units == LengthUnits::Imperial, sep: (ctx.text)("dset.area.decimal") };
    let mut pen = Pen { out: marks, vp: None };
    let [fx0, fy0, fx1, fy1] = area.frame;
    let tables_x = (fx1 - TABLE_W - 2.0).min(area.stamp[0]);
    let cell_w = (tables_x - 4.0 - fx0) / 2.0;
    let cell_h = (fy1 - fy0) / 3.0;
    let cell = |col: usize, row: usize| {
        let x = fx0 + 2.0 + col as f64 * cell_w;
        let y = fy1 - (row + 1) as f64 * cell_h;
        [x, y, x + cell_w, y + cell_h]
    };

    let bodies: Vec<Body> = s.parts.iter().enumerate().map(|(k, p)| Body::from_mesh(&p.mesh, k as u32)).collect();
    let all = bounds(&s.parts.iter().flat_map(|p| p.mesh.positions.iter().copied()).collect::<Vec<_>>());
    let holes: Vec<(usize, &Hole)> = s.parts.iter().enumerate().flat_map(|(k, p)| p.holes.iter().map(move |h| (k, h))).collect();
    let flat = std::f64::consts::FRAC_PI_2;
    let front = view(&bodies, -flat, 0.0)?;
    let side = view(&bodies, std::f64::consts::PI, 0.0)?;
    let top = view(&bodies, -flat, flat)?;
    // the section goes through the first upright or level hole, else through the middle
    let cy = holes.iter().find(|h| h.1.axis.y.abs() < 0.5).map_or(mid(all).y, |h| h.1.at.y);
    let keep = ddc_geom::mass::extrude(
        &[v2(all[0].x - 1.0, cy), v2(all[1].x + 1.0, cy), v2(all[1].x + 1.0, all[1].y + 1.0), v2(all[0].x - 1.0, all[1].y + 1.0)],
        all[0].z - 1.0,
        all[1].z - all[0].z + 2.0,
    );
    let cut: Vec<Body> = bodies.iter().map(|b| b.intersect(&keep, Tol::default())).collect();
    let section = view(&cut, -flat, 0.0)?;
    let iso = view(&bodies, ISO_YAW, ISO_PITCH)?;
    let offsets = explode(s, spread)?;
    let apart: Vec<Body> = s
        .parts
        .iter()
        .zip(&offsets)
        .enumerate()
        .map(|(k, (p, o))| {
            let mut mesh = p.mesh.clone();
            mesh.positions.iter_mut().for_each(|q| *q = *q + *o);
            Body::from_mesh(&mesh, k as u32)
        })
        .collect();
    let exploded = view(&apart, ISO_YAW, ISO_PITCH)?;
    if ddc_geom::cancel::requested() {
        return Err(SheetError("cancelled".into()));
    }

    let inner = (cell_w, cell_h);
    let ortho = [&front, &side, &top, &section, &iso];
    let scale = forced.unwrap_or_else(|| scale_for(&ortho, inner));
    let apart_scale = scale_for(&[&exploded], inner).max(scale);
    let at_front = Place::new(&front, scale, cell(0, 0));
    let at_side = Place::new(&side, scale, cell(1, 0));
    let at_top = Place::new(&top, scale, cell(0, 1));
    let at_iso = Place::new(&iso, scale, cell(1, 1));
    let at_section = Place::new(&section, scale, cell(0, 2));
    let at_apart = Place::new(&exploded, apart_scale, cell(1, 2));

    for (v, at) in [(&front, at_front), (&side, at_side), (&top, at_top), (&iso, at_iso), (&section, at_section), (&exploded, at_apart)] {
        lines(&mut pen, v, at);
    }
    title(&mut pen, cell(0, 0), &w.t("fsheet.front"), scale);
    title(&mut pen, cell(1, 0), &w.t("fsheet.side"), scale);
    title(&mut pen, cell(0, 1), &w.t("fsheet.top"), scale);
    title(&mut pen, cell(1, 1), &w.t("fsheet.iso"), scale);
    title(&mut pen, cell(0, 2), &w.t("dset.title.section").replace("{name}", "A-A"), scale);
    title(&mut pen, cell(1, 2), &w.t("fsheet.exploded"), apart_scale);

    for (k, b) in cut.iter().enumerate() {
        hatch(&mut pen, b, cy, &section.dir, at_section, k % 2 == 1);
    }
    // where the section is taken, on the top view
    let line = top.dir.project(v3(all[0].x, cy, 0.0));
    let y = at_top.p([line.x, line.y])[1];
    let (x0, x1) = (at_top.p([top.bb[0], 0.0])[0] - 5.0, at_top.p([top.bb[2], 0.0])[0] + 5.0);
    let mut x = x0;
    while x < x1 {
        pen.line(vec![[x, y], [(x + 4.0).min(x1), y]], false, 0.25, NOTES);
        x += 6.0;
    }
    let mut taken = Taken::default();

    // overall sizes, then the toleranced ones further out
    for (v, at, across, up, across_axis, up_axis) in [
        (&front, at_front, all[1].x - all[0].x, all[1].z - all[0].z, Some((Axis::X, all[0].x)), Some((Axis::Z, all[0].z))),
        (&side, at_side, all[1].y - all[0].y, all[1].z - all[0].z, None, None),
        (&top, at_top, all[1].x - all[0].x, all[1].y - all[0].y, None, Some((Axis::Y, all[0].y))),
    ] {
        let lo = at.p([v.bb[0], v.bb[1]]);
        let hi = at.p([v.bb[2], v.bb[3]]);
        taken.busy.push(dim_across(&mut pen, lo[0], hi[0], lo[1], lo[1] - 5.0, &w.len(across)));
        taken.busy.push(dim_up(&mut pen, lo[1], hi[1], lo[0], lo[0] - 5.0, &w.len(up)));
        let k = 1000.0 / at.scale;
        if let Some((axis, zero)) = across_axis {
            for (i, (a, b, text)) in toleranced(s, &w, axis, zero).into_iter().enumerate() {
                let y = lo[1] - 9.5 - i as f64 * 4.5;
                taken.busy.push(dim_across(&mut pen, lo[0] + a * k, lo[0] + b * k, lo[1], y, &text));
            }
        }
        if let Some((axis, zero)) = up_axis {
            for (i, (a, b, text)) in toleranced(s, &w, axis, zero).into_iter().enumerate() {
                let x = lo[0] - 9.5 - i as f64 * 4.5;
                taken.busy.push(dim_up(&mut pen, lo[1] + a * k, lo[1] + b * k, lo[0], x, &text));
            }
        }
    }

    // the letters of the section stand clear of the dimensions
    let size = (super::text_w("A", TITLE), TITLE);
    for (from, step) in [(x0 - 3.0, -1.0), (x1 + 1.0, 1.0)] {
        let x = taken.clear_x(from, step, y - TITLE / 2.0, size);
        pen.text([x, y - TITLE / 2.0], TITLE, 0.0, "A", NOTES);
    }

    // hole callouts on the view that looks along the hole, surface callouts where the face is an edge
    let mut on: [Vec<([f64; 2], Note)>; 3] = Default::default();
    let views = [(&front, at_front), (&side, at_side), (&top, at_top)];
    let spot = |k: usize, p: V3| {
        let q = views[k].0.dir.project(p);
        views[k].1.p([q.x, q.y])
    };
    for (count, h) in hole_groups(&holes) {
        let k = hole_view(h.axis);
        let depth = if h.through { w.t("fsheet.through") } else { format!("{} {}", w.t("fsheet.depth"), w.len(h.depth)) };
        let times = if count > 1 { format!("{count} × ") } else { String::new() };
        let text = format!("{times}Ø{} {depth}", w.len(h.diameter));
        on[k].push((spot(k, h.at), Note::Text(text)));
    }
    let mut seen: BTreeMap<&str, (usize, usize, [f64; 2])> = BTreeMap::new();
    let mut unknown: Vec<String> = vec![];
    for c in &s.family.ext.marks.surfaces {
        let Some((k, point)) = face_of(s, &c.at) else {
            unknown.push(c.at.clone());
            continue;
        };
        let e = seen.entry(c.text.as_str()).or_insert((0, k, spot(k, point)));
        e.0 += 1;
    }
    for (text, (count, k, p)) in seen {
        let times = if count > 1 { format!("{count} × ") } else { String::new() };
        on[k].push((p, Note::Text(format!("{times}{text}"))));
    }
    let entered = &s.family.ext.marks;
    let datums = entered.datums.iter().map(|d| (&d.at, Note::Datum(d.letter.clone())));
    let frames = entered.frames.iter().map(|g| {
        (&g.at, Note::Frame { kind: g.kind.clone(), value: w.len(g.value), datums: g.datums.clone() })
    });
    for (at, note) in datums.chain(frames) {
        match face_of(s, at) {
            Some((k, point)) => on[k].push((spot(k, point), note)),
            None => unknown.push(at.clone()),
        }
    }
    for (k, c) in [cell(0, 0), cell(1, 0), cell(0, 1)].into_iter().enumerate() {
        let (v, at) = views[k];
        let (lo, hi) = (at.p([v.bb[0], v.bb[1]]), at.p([v.bb[2], v.bb[3]]));
        // the title under the view
        let inside = [c[0], c[1] + TITLE + 3.0, c[2], c[3]];
        callouts(&mut pen, &mut taken, [lo[0], lo[1], hi[0], hi[1]], inside, &on[k]);
    }

    let marks_at: Vec<([f64; 2], usize)> = s
        .items()
        .iter()
        .enumerate()
        .map(|(n, item)| {
            let k = item[0];
            let c = mid(bounds(&s.parts[k].mesh.positions)) + offsets[k];
            let q = exploded.dir.project(c);
            (at_apart.p([q.x, q.y]), n + 1)
        })
        .collect();
    balloons(&mut pen, cell(1, 2), &marks_at);

    // tables and notes down the right side, above the title block
    let floor = area.stamp[3] + 2.0;
    let mut y = fy1 - 2.0;
    let mut fits = ortho.iter().all(|v| {
        let (vw, vh) = size(v);
        vw * 1000.0 / scale <= cell_w - ROOM.0 + 1e-9 && vh * 1000.0 / scale <= cell_h - ROOM.1 + 1e-9
    });
    let parts = parts_list(s, m, &w);
    let rows = parts.rows.len();
    let tables = [Some(parts), hole_list(s, &w, all[0]), tolerance_list(s, &w)];
    for t in tables.into_iter().flatten() {
        let layout = Layout::new(&t, &t.title, TEXT, TABLE_W, y - floor);
        let height: f64 = layout.heights.iter().sum::<f64>() + layout.head_h();
        fits &= height <= y - floor && layout.clipped == 0;
        let n = layout.heights.len();
        let rect = layout.part(&mut pen, [tables_x, y], &t.swatches, 0..n, &t.title, SCHED);
        y = rect[1] - 4.0;
    }
    let (lines, states) = notes(s, &w)?;
    let mut warnings: Vec<String> = vec![];
    warnings.extend(unknown.iter().map(|at| w.t("fsheet.noface").replace("{at}", at)));
    for note in lines {
        for line in wrap(&note, TEXT, TABLE_W) {
            y -= TEXT * 1.5;
            pen.text([tables_x, y], TEXT, 0.0, &line, NOTES);
        }
    }
    fits &= y >= floor;
    Ok(Drawn { scale, rows, fits, warnings, states })
}

/// The axis a named plane lies across, in the family (`part` `None`) or in a nested family.
fn plane_axis(s: &Subject, part: Option<&str>, name: &str) -> Option<Axis> {
    let f: &Family = match part {
        Some(p) => s.family.ext.child(p)?,
        None => &s.family,
    };
    f.refs
        .iter()
        .map(|p| (&p.name, p.axis))
        .chain(f.ext.free_refs.iter().map(|p| (&p.name, p.axis)))
        .find(|p| p.0 == name)
        .map(|p| p.1)
}
