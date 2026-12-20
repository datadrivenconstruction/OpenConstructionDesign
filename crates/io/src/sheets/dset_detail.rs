// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A construction detail laid out as a detail sheet: the cut is clipped to its field, every cut
//! part carries a numbered circle (inside the part where it fits, else on a leader into free
//! space), a legend under the field names each number with its thickness and conductivity, the
//! wall layers have a dimension chain (layers thinner than a figure join their neighbour), break
//! lines end the cut at the field edges, and levels and the roof slope are marked. Nothing is
//! placed over the cut or over another mark.

use std::collections::BTreeMap;

use ddc_geom::{poly, v2};
use ddc_model::{
    LineClass, Model, SectionSpec, Side, Tag, TagCat, TagHost, TagSpec, TagText, ViewKind, ViewPrim,
};

use super::dset_content::material_name;
use super::{dset_draft, SheetError};

type P = (f64, f64);

/// Host of a numbered layer circle: drawn as a number in a circle with a dot at the end of its leader.
pub(super) const NUM: i64 = -2081;
/// Host of a plain text of a detail: drawn left-aligned, without a frame.
pub(super) const NOTE: i64 = -2082;
/// Height of the legend band under the field, paper mm.
pub(super) const LEGEND_MM: f64 = 45.0;
/// Radius of a layer circle and the text height of the detail, paper mm.
pub(super) const RADIUS_MM: f64 = 2.2;
pub(super) const TEXT_MM: f64 = 2.5;
const ROW_MM: f64 = 5.0;
/// Room kept at a field edge for the dimension chains, paper mm.
pub(super) const DIM_MM: f64 = 22.0;
/// A layer thinner than this on paper joins its neighbour in the chain, mm.
const THIN_MM: f64 = 4.0;
const BREAK_IN_MM: f64 = 1.5;
const NOTCH_MM: f64 = 2.5;

/// Paper mm to model metres at 1:`scale`.
fn kk(scale: f64) -> f64 {
    scale / 1000.0
}

/// The drawing field of crop `c`: the crop without the legend band at its foot.
pub(super) fn field(c: [f64; 4], scale: f64) -> [f64; 4] {
    [c[0], c[1] + LEGEND_MM * kk(scale), c[2], c[3]]
}

fn tag(host: i64, at: P, head: P, text: String, leader: bool) -> ViewPrim {
    ViewPrim::Tag {
        tag: Tag {
            id: 0,
            spec: TagSpec {
                level: 0,
                host: TagHost::Comp(host),
                offset: (head.0 - at.0, head.1 - at.1),
                leader,
            },
            cat: TagCat::Comp,
            anchor: at,
            head,
            text: TagText {
                mark: text,
                ..Default::default()
            },
        },
    }
}

/// Text width estimate on paper, mm, as the sheet fonts set it.
fn text_mm(s: &str) -> f64 {
    super::text_w(s, TEXT_MM)
}

/// Part of `ring` inside the box `g`.
pub(super) fn clip_ring(ring: &[P], g: [f64; 4]) -> Vec<P> {
    let frame = [
        v2(g[0], g[1]),
        v2(g[2], g[1]),
        v2(g[2], g[3]),
        v2(g[0], g[3]),
    ];
    let r: Vec<_> = ring.iter().map(|p| v2(p.0, p.1)).collect();
    let out: Vec<P> = poly::clip_convex(&r, &frame)
        .iter()
        .map(|p| (p.x, p.y))
        .collect();
    if out.len() < 3 || poly_area(&out).abs() < 1e-10 {
        return vec![];
    }
    out
}

/// Part of segment `a`-`b` inside box `g` (Liang-Barsky).
pub(super) fn clip_seg(a: P, b: P, g: [f64; 4]) -> Option<(P, P)> {
    let d = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [
        (-d.0, a.0 - g[0]),
        (d.0, g[2] - a.0),
        (-d.1, a.1 - g[1]),
        (d.1, g[3] - a.1),
    ] {
        if p.abs() < 1e-15 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let t = q / p;
        if p < 0.0 {
            t0 = t0.max(t);
        } else {
            t1 = t1.min(t);
        }
    }
    (t1 - t0 > 1e-9).then(|| {
        (
            (a.0 + d.0 * t0, a.1 + d.1 * t0),
            (a.0 + d.0 * t1, a.1 + d.1 * t1),
        )
    })
}

fn poly_area(r: &[P]) -> f64 {
    (0..r.len())
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>()
        / 2.0
}

pub(super) fn inside(p: P, r: &[P]) -> bool {
    let mut c = false;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            c = !c;
        }
    }
    c
}

pub(super) fn seg_dist(p: P, a: P, b: P) -> f64 {
    let d = (b.0 - a.0, b.1 - a.1);
    let l = d.0 * d.0 + d.1 * d.1;
    let t = if l < 1e-18 {
        0.0
    } else {
        (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l).clamp(0.0, 1.0)
    };
    (p.0 - a.0 - t * d.0).hypot(p.1 - a.1 - t * d.1)
}

/// Whether segments `a`-`b` and `c`-`d` cross properly.
pub(super) fn crosses(a: P, b: P, c: P, d: P) -> bool {
    let o = |p: P, q: P, r: P| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    o(a, b, c) * o(a, b, d) < -1e-14 && o(c, d, a) * o(c, d, b) < -1e-14
}

fn hits(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Axis of a ring: unit direction of its longest edge and the extents along it and across it.
fn band(ring: &[P]) -> Option<(P, f64, f64)> {
    let n = ring.len();
    let mut best = (0.0, (1.0, 0.0));
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let l = (b.0 - a.0).hypot(b.1 - a.1);
        if l > best.0 {
            best = (l, ((b.0 - a.0) / l, (b.1 - a.1) / l));
        }
    }
    if best.0 < 1e-9 {
        return None;
    }
    let (u, v) = (best.1, (-best.1 .1, best.1 .0));
    let span = |d: P| {
        let it = ring.iter().map(|p| p.0 * d.0 + p.1 * d.1);
        it.clone().fold(f64::NEG_INFINITY, f64::max) - it.fold(f64::INFINITY, f64::min)
    };
    Some((u, span(u), span(v)))
}

/// The name of a cut part with its size, mm: a layer its thickness, a block its two sides.
pub(super) fn part_text(material: &str, ring: &[P]) -> String {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let name = material_name(material);
    match band(ring) {
        Some((_, len, t)) if len > 2.5 * t => format!("{name} {}", mm(t)),
        _ => {
            let (x0, x1) = ring
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| {
                    (a.0.min(p.0), a.1.max(p.0))
                });
            let (y0, y1) = ring
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| {
                    (a.0.min(p.1), a.1.max(p.1))
                });
            format!("{name} {} x {}", mm(x1 - x0), mm(y1 - y0))
        }
    }
}

/// The point of `ring` farthest from its outline, and that distance.
fn pole(ring: &[P]) -> Option<(P, f64)> {
    pole_among(ring, &[])
}

/// The point of `ring` outside every ring of `others` that lies farthest from the outlines of
/// all of them, and that distance: a number on overlapping parts marks only its own.
fn pole_among(ring: &[P], others: &[&[P]]) -> Option<(P, f64)> {
    let (x0, x1) = ring
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| {
            (a.0.min(p.0), a.1.max(p.0))
        });
    let (y0, y1) = ring
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| {
            (a.0.min(p.1), a.1.max(p.1))
        });
    let mut best: Option<(P, f64)> = None;
    const N: usize = 12;
    for i in 0..=N {
        for j in 0..=N {
            let p = (
                x0 + (x1 - x0) * i as f64 / N as f64,
                y0 + (y1 - y0) * j as f64 / N as f64,
            );
            if !inside(p, ring) || others.iter().any(|o| inside(p, o)) {
                continue;
            }
            let d = std::iter::once(ring)
                .chain(others.iter().copied())
                .flat_map(|r| (0..r.len()).map(move |e| seg_dist(p, r[e], r[(e + 1) % r.len()])))
                .fold(f64::INFINITY, f64::min);
            if best.is_none_or(|b| d > b.1) {
                best = Some((p, d));
            }
        }
    }
    best
}

/// What the placer keeps clear of: the lines of the cut, the boxes of marks placed, the leaders.
struct Room {
    segs: Vec<(P, P)>,
    parts: Vec<Vec<P>>,
    boxes: Vec<[f64; 4]>,
    leaders: Vec<(P, P)>,
    /// Where a mark may stand: the field shrunk by a margin.
    within: [f64; 4],
}

impl Room {
    fn clear_of_lines(&self, q: P, r: f64) -> bool {
        self.segs.iter().all(|s| seg_dist(q, s.0, s.1) >= r)
    }
    fn in_part(&self, q: P) -> bool {
        self.parts.iter().any(|p| inside(q, p))
    }
    fn free_box(&self, b: [f64; 4]) -> bool {
        b[0] >= self.within[0]
            && b[2] <= self.within[2]
            && b[1] >= self.within[1]
            && b[3] <= self.within[3]
            && !self.boxes.iter().any(|o| hits(*o, b))
            && self.segs.iter().all(|s| !seg_box(s.0, s.1, b))
            && !self.in_part(((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0))
    }
    fn leader_ok(&self, a: P, b: P) -> bool {
        self.leaders.iter().all(|l| !crosses(a, b, l.0, l.1))
            && self.boxes.iter().all(|o| !seg_box(a, b, shrink(*o, 1e-4)))
    }
}

fn shrink(b: [f64; 4], d: f64) -> [f64; 4] {
    [b[0] + d, b[1] + d, b[2] - d, b[3] - d]
}

/// Whether segment `a`-`b` touches box `b`.
fn seg_box(a: P, b: P, x: [f64; 4]) -> bool {
    clip_seg(a, b, x).is_some()
}

/// The cut parts and seen lines of `prims` inside box `g`, with the name of each part.
fn clip_all(
    prims: &[ViewPrim],
    bands: &[dset_draft::Band],
    g: [f64; 4],
) -> (Vec<(String, Vec<P>)>, Vec<ViewPrim>) {
    let mut sized: Vec<(String, Vec<P>)> = vec![];
    let mut kept = vec![];
    for p in prims.iter().cloned() {
        match p {
            ViewPrim::SectionCut {
                table,
                element,
                material,
                rings,
                holes,
            } => {
                // a roof layer is named by its type's thickness, not by its cut slant
                let text = match bands.iter().find(|b| b.ring == rings) {
                    Some(b) => format!(
                        "{} {}",
                        material_name(&b.material),
                        (b.thickness * 1000.0).round() as i64
                    ),
                    None => part_text(&material, &rings),
                };
                let r = clip_ring(&rings, g);
                if r.is_empty() {
                    continue;
                }
                let holes: Vec<Vec<P>> = holes
                    .iter()
                    .map(|h| clip_ring(h, g))
                    .filter(|h| !h.is_empty())
                    .collect();
                sized.push((text, r.clone()));
                kept.push(ViewPrim::SectionCut {
                    table,
                    element,
                    material,
                    rings: r,
                    holes,
                });
            }
            ViewPrim::Edge {
                table,
                element,
                class,
                a,
                b,
            } => {
                if let Some((a, b)) = clip_seg(a, b, g) {
                    kept.push(ViewPrim::Edge {
                        table,
                        element,
                        class,
                        a,
                        b,
                    });
                }
            }
            _ => {}
        }
    }
    (sized, kept)
}

fn wall_boxes(prims: &[ViewPrim]) -> Vec<[f64; 4]> {
    prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut {
                table: "wall",
                rings,
                ..
            } => Some(bbox(rings)),
            _ => None,
        })
        .collect()
}

/// Lays a cut out as a detail: clips `prims` to the field of crop `c` and adds the marks.
/// `levels` are the (name, elevation) of the levels a section shows; `plan` says the cut is
/// horizontal (no levels, no roof).
pub(super) fn dress(
    m: &Model,
    prims: &mut Vec<ViewPrim>,
    levels: &[(String, f64)],
    c: [f64; 4],
    scale: f64,
    sep: &str,
) -> Result<(), SheetError> {
    let k = kk(scale);
    let g = field(c, scale);
    // a roof is cut into its layers first; they are named like any other part
    let bands = dset_draft::roof_layers(m, prims, g)?;
    // the wall chain needs a band clear of the cut: where the wall runs out, the cut stops short
    let all = std::mem::take(prims);
    let (_, first) = clip_all(&all, &bands, g);
    let side = chain(&wall_boxes(&first), g, k)
        .iter()
        .find_map(|d| match d {
            ViewPrim::Dim { side, .. } => Some(*side),
            _ => None,
        });
    let strip = DIM_MM * k;
    let gc = match side {
        Some(Side::North) => [g[0], g[1], g[2], g[3] - strip],
        Some(Side::South) => [g[0], g[1] + strip, g[2], g[3]],
        Some(Side::West) => [g[0] + strip, g[1], g[2], g[3]],
        Some(Side::East) => [g[0], g[1], g[2] - strip, g[3]],
        None => g,
    };
    let (sized, kept) = clip_all(&all, &bands, gc);
    *prims = kept;
    let mut out = vec![];
    let mut room = Room {
        segs: vec![],
        parts: sized.iter().map(|s| s.1.clone()).collect(),
        boxes: vec![],
        leaders: vec![],
        within: [
            g[0] + 1.5 * k,
            g[1] + 1.5 * k,
            g[2] - 1.5 * k,
            g[3] - 1.5 * k,
        ],
    };
    for p in prims.iter() {
        match p {
            ViewPrim::SectionCut { rings, .. } => {
                room.segs
                    .extend((0..rings.len()).map(|i| (rings[i], rings[(i + 1) % rings.len()])));
            }
            ViewPrim::Edge { a, b, .. } => room.segs.push((*a, *b)),
            _ => {}
        }
    }
    let cut: Vec<(P, P)> = prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut { rings, .. } => Some(rings),
            _ => None,
        })
        .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
        .collect();
    // the wall chain, its band kept clear
    let walls: Vec<[f64; 4]> = prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut {
                table: "wall",
                rings,
                ..
            } => Some(bbox(rings)),
            _ => None,
        })
        .collect();
    let chain = chain(&walls, gc, k);
    if side.is_some() {
        // the band between the cut and the field edge holds the chain and nothing else
        room.boxes.push(match side {
            Some(Side::North) => [g[0], gc[3], g[2], g[3]],
            Some(Side::South) => [g[0], g[1], g[2], gc[1]],
            Some(Side::West) => [g[0], g[1], gc[0], g[3]],
            _ => [gc[2], g[1], g[2], g[3]],
        });
    }
    out.extend(chain);
    // every level the cut reaches gets its mark: first on the wall's outer side, then on its
    // inner side, each time from the face outward to the first free slot; the extension line
    // runs from the face to the mark, the name is left off where only the elevation fits
    let face = walls.iter().map(|w| w[0]).fold(f64::INFINITY, f64::min);
    let back = walls.iter().map(|w| w[2]).fold(f64::NEG_INFINITY, f64::max);
    if face.is_finite() {
        for (name, z) in levels {
            if *z < gc[1] + 2.0 * k || *z > gc[3] - 2.0 * k {
                continue;
            }
            if let Some((lv, b)) = level_slot(&room, name, *z, face, back, k, scale) {
                out.push(lv);
                room.boxes.push(b);
            }
        }
    }
    let breaks = break_lines(prims, gc, k);
    for b in &breaks {
        if let ViewPrim::Edge { a, b, .. } = b {
            room.segs.push((*a, *b));
        }
    }
    out.extend(breaks);
    // the numbers: one per kind of part, outside in, and a circle on each part of that kind
    let mut kinds: Vec<String> = vec![];
    let mut order: Vec<(usize, P)> = vec![];
    for (i, (text, ring)) in sized.iter().enumerate() {
        if !kinds.contains(text) {
            kinds.push(text.clone());
        }
        let b = bbox(ring);
        order.push((i, ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)));
    }
    let first_x: BTreeMap<&str, f64> = sized.iter().fold(BTreeMap::new(), |mut acc, (t, r)| {
        let x = bbox(r)[0];
        let e = acc.entry(t.as_str()).or_insert(x);
        *e = e.min(x);
        acc
    });
    kinds.sort_by(|a, b| first_x[a.as_str()].total_cmp(&first_x[b.as_str()]));
    let number = |t: &str| kinds.iter().position(|x| x == t).map_or(0, |i| i + 1);
    let r = RADIUS_MM * k;
    let mut tagged: Vec<(usize, P)> = vec![];
    order.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0).then(b.1 .1.total_cmp(&a.1 .1)));
    for (i, _) in order {
        let (text, ring) = &sized[i];
        let n = number(text);
        let others: Vec<&[P]> = sized
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, o)| o.1.as_slice())
            .collect();
        let Some((p, d)) = pole_among(ring, &others).or_else(|| pole(ring)) else {
            continue;
        };
        if tagged
            .iter()
            .any(|(m, q)| *m == n && (q.0 - p.0).hypot(q.1 - p.1) < 40.0 * k)
        {
            continue;
        }
        let cbox = |q: P| [q.0 - r * 1.2, q.1 - r * 1.2, q.0 + r * 1.2, q.1 + r * 1.2];
        // inside its own part: clear of the cut outlines (a seen line may pass under the number)
        let own = d >= 1.35 * r
            && cut.iter().all(|s| seg_dist(p, s.0, s.1) >= 1.3 * r)
            && !room.boxes.iter().any(|o| hits(*o, cbox(p)));
        let spot = if own {
            Some((p, false))
        } else {
            let mut found = None;
            'outer: for f in [4.0, 6.0, 8.5, 11.0, 14.0, 18.0, 23.0, 30.0] {
                for a in 0..24 {
                    let t = (a as f64 * 15.0 + 45.0).to_radians();
                    let q = (p.0 + f * r * t.cos(), p.1 + f * r * t.sin());
                    if room.free_box(cbox(q))
                        && room.clear_of_lines(q, 1.25 * r)
                        && room.leader_ok(p, q)
                    {
                        found = Some((q, true));
                        break 'outer;
                    }
                }
            }
            // no free room around: the number stands in its part if it fits there at all
            found.or_else(|| {
                (d >= 1.1 * r && cut.iter().all(|s| seg_dist(p, s.0, s.1) >= 1.05 * r))
                    .then_some((p, false))
            })
        };
        let Some((q, leader)) = spot else { continue };
        room.boxes.push(cbox(q));
        if leader {
            room.leaders.push((p, q));
        }
        tagged.push((n, q));
        out.push(tag(NUM, p, q, n.to_string(), leader));
    }
    // the slope of a sloped roof, once, beside the roof
    let slope = bands
        .first()
        .and_then(|b| band(&b.ring))
        .map(|(u, _, _)| u.1.atan2(u.0).to_degrees().abs());
    if let Some(deg) = slope
        .map(|d| if d > 90.0 { 180.0 - d } else { d })
        .filter(|d| (0.5..89.0).contains(d))
    {
        let s = dset_draft::slope_text(deg, sep);
        let s = if s.contains('%') {
            s
        } else {
            format!("{s} ({:.0} %)", deg.to_radians().tan() * 100.0)
        };
        let (w, h) = (text_mm(&s) * k, TEXT_MM * 1.4 * k);
        let mut placed = false;
        for y in (0..40).map(|i| g[3] - (6.0 + i as f64 * 3.0) * k) {
            for x in (0..12).map(|i| g[2] - w - (3.0 + i as f64 * 8.0) * k) {
                let b = [x, y - h / 2.0, x + w, y + h / 2.0];
                if !placed && room.free_box(b) {
                    room.boxes.push(b);
                    out.push(tag(NOTE, (x, y), (x, y), s.clone(), false));
                    placed = true;
                }
            }
        }
    }
    out.extend(legend(m, &kinds, c, g, k)?);
    out.extend(frame(g, k));
    prims.extend(out);
    Ok(())
}

fn bbox(r: &[P]) -> [f64; 4] {
    r.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, q| [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)],
    )
}

/// The legend under the field: number, name with thickness, conductivity where the model has it.
fn legend(
    m: &Model,
    kinds: &[String],
    c: [f64; 4],
    g: [f64; 4],
    k: f64,
) -> Result<Vec<ViewPrim>, SheetError> {
    let mats = m.materials().map_err(|e| SheetError(e.to_string()))?;
    let lambda = |name: &str| -> Option<f64> {
        mats.iter()
            .filter(|x| !x.spec.name.is_empty())
            .find(|x| name.to_lowercase().starts_with(&x.spec.name.to_lowercase()))
            .and_then(|x| x.spec.conductivity)
    };
    let rows = ((g[1] - c[1]) / k / ROW_MM).floor().max(1.0) as usize - 1;
    let col_w = (g[2] - g[0]) / 2.0;
    let mut out = vec![];
    for (i, t) in kinds.iter().enumerate().take(rows * 2) {
        let x0 = g[0] + (i / rows) as f64 * col_w + 3.0 * k;
        let y = g[1] - (5.0 + (i % rows) as f64 * ROW_MM) * k;
        out.push(tag(
            NUM,
            (x0 + RADIUS_MM * k, y),
            (x0 + RADIUS_MM * k, y),
            (i + 1).to_string(),
            false,
        ));
        let x = x0 + (2.0 * RADIUS_MM + 2.5) * k;
        out.push(tag(NOTE, (x, y), (x, y), t.clone(), false));
        if let Some(l) = lambda(t) {
            let x = x0 + col_w - 18.0 * k;
            out.push(tag(NOTE, (x, y), (x, y), format!("\u{3bb} {l:.3}"), false));
        }
    }
    Ok(out)
}

/// A thin frame round the field; its foot parts the drawing from the legend.
fn frame(g: [f64; 4], k: f64) -> Vec<ViewPrim> {
    let i = 0.3 * k;
    let pts = [
        (g[0] + i, g[1]),
        (g[2] - i, g[1]),
        (g[2] - i, g[3] - i),
        (g[0] + i, g[3] - i),
    ];
    (0..4)
        .map(|n| ViewPrim::Edge {
            table: "frame",
            element: 0,
            class: LineClass::Beyond,
            a: pts[n],
            b: pts[(n + 1) % 4],
        })
        .collect()
}

/// The dimension chains of the cut wall layers `walls` (boxes): over the wall where it leaves
/// field `g` at the top, under it at the bottom, beside it where it leaves at a side (a plan).
/// A layer thinner on paper than a figure joins the next one; the last chain gives the whole wall.
pub(super) fn chain(walls: &[[f64; 4]], g: [f64; 4], k: f64) -> Vec<ViewPrim> {
    let e = 1e-6;
    // the chain stands on the edge where the wall runs out; its lines go out from there
    let (side, at, horizontal) = if walls.iter().any(|b| b[3] >= g[3] - e && b[1] < g[3]) {
        (Side::North, g[3] - e, true)
    } else if walls.iter().any(|b| b[1] <= g[1] + e && b[3] > g[1]) {
        (Side::South, g[1] + e, true)
    } else if walls.iter().any(|b| b[0] <= g[0] + e && b[2] > g[0]) {
        (Side::West, g[0] + e, false)
    } else if walls.iter().any(|b| b[2] >= g[2] - e && b[0] < g[2]) {
        (Side::East, g[2] - e, false)
    } else {
        return vec![];
    };
    // the layers the line `at` crosses, as spans along it
    let mut spans: Vec<[f64; 2]> = walls
        .iter()
        .filter(|b| {
            if horizontal {
                b[1] <= at && b[3] >= at
            } else {
                b[0] <= at && b[2] >= at
            }
        })
        .map(|b| {
            if horizontal {
                [b[0], b[2]]
            } else {
                [b[1], b[3]]
            }
        })
        .filter(|s| s[1] - s[0] > 1e-4)
        .collect();
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    spans.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6);
    let (Some(first), Some(last)) = (spans.first().copied(), spans.last().copied()) else {
        return vec![];
    };
    let mut joined: Vec<[f64; 2]> = vec![];
    let mut open: Option<f64> = None;
    for s in &spans {
        let from = open.take().unwrap_or(s[0]);
        if (s[1] - from) / k < THIN_MM {
            open = Some(from);
            continue;
        }
        joined.push([from, s[1]]);
    }
    if let Some(from) = open {
        match joined.last_mut() {
            Some(l) => l[1] = last[1],
            None => joined.push([from, last[1]]),
        }
    }
    let pt = |s: f64| if horizontal { (s, at) } else { (at, s) };
    let dim = |chain: u8, s0: f64, s1: f64| ViewPrim::Dim {
        side,
        chain,
        a: pt(s0),
        b: pt(s1),
        value: s1 - s0,
    };
    let mut out: Vec<ViewPrim> = joined.iter().map(|s| dim(0, s[0], s[1])).collect();
    if joined.len() > 1 {
        out.push(dim(1, first[0], last[1]));
    }
    out
}

/// Break lines where the cut runs out of field `g`: one across each stretch of an outline at
/// each edge, a thin line with a notch in its middle, just inside the edge.
pub(super) fn break_lines(prims: &[ViewPrim], g: [f64; 4], k: f64) -> Vec<ViewPrim> {
    let rings: Vec<&Vec<P>> = prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut { rings, .. } => Some(rings),
            _ => None,
        })
        .collect();
    let (inset, notch) = (BREAK_IN_MM * k, NOTCH_MM * k);
    let mut out = vec![];
    for (at, inward, horizontal) in [
        (g[3], -1.0, true),
        (g[1], 1.0, true),
        (g[0], 1.0, false),
        (g[2], -1.0, false),
    ] {
        // a clipped outline runs along the edge: its stretch on the line just inside is the run
        let line = at + inward * inset;
        let (lo, hi) = if horizontal {
            (g[0], g[2])
        } else {
            (g[1], g[3])
        };
        let mut runs: Vec<[f64; 2]> = vec![];
        for r in &rings {
            let touches = r
                .iter()
                .any(|p| ((if horizontal { p.1 } else { p.0 }) - at).abs() < 1e-7);
            if !touches {
                continue;
            }
            let mut xs: Vec<f64> = vec![];
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                let (pa, pb, qa, qb) = if horizontal {
                    (a.1, b.1, a.0, b.0)
                } else {
                    (a.0, b.0, a.1, b.1)
                };
                if (pa > line) != (pb > line) {
                    xs.push(qa + (line - pa) / (pb - pa) * (qb - qa));
                }
            }
            xs.sort_by(f64::total_cmp);
            runs.extend(
                xs.chunks_exact(2)
                    .map(|w| [w[0].max(lo), w[1].min(hi)])
                    .filter(|r| r[1] - r[0] > 1e-4),
            );
        }
        runs.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut merged: Vec<[f64; 2]> = vec![];
        for r in runs {
            match merged.last_mut() {
                Some(m) if r[0] <= m[1] + 1e-3 => m[1] = m[1].max(r[1]),
                _ => merged.push(r),
            }
        }
        let pt = |s: f64, o: f64| {
            if horizontal {
                (s, line + o)
            } else {
                (line + o, s)
            }
        };
        for [s0, s1] in merged {
            let (mid, w) = ((s0 + s1) / 2.0, notch * 0.5);
            let pts = [
                pt((s0 - 2.0 * k).max(lo), 0.0),
                pt(mid - w, 0.0),
                pt(mid - w / 2.0, notch),
                pt(mid + w / 2.0, -notch),
                pt(mid + w, 0.0),
                pt((s1 + 2.0 * k).min(hi), 0.0),
            ];
            for w in pts.windows(2) {
                out.push(ViewPrim::Edge {
                    table: "break",
                    element: 0,
                    class: LineClass::Beyond,
                    a: w[0],
                    b: w[1],
                });
            }
        }
    }
    out
}

/// Boxes of the marks of a dressed detail on the model, m: (kind, box) with kind "num" or "text".
/// How deep under its head a window's frame is taken for the jamb, m.
const HEAD_BAND: f64 = 0.3;

/// The frame and glass of the window whose plan lines end at jamb `j`, cut horizontally: the
/// model is cut vertically through the window's middle, the parts at its head (frame, sash,
/// glass with their real depths) are turned into the plan at the jamb, the head edge on the
/// jamb line. Returns the window's id and its parts; None where no window ends at `j`.
pub(super) fn jamb_parts(
    m: &Model,
    prims: &[ViewPrim],
    j: P,
) -> Result<Option<(i64, Vec<ViewPrim>)>, SheetError> {
    let mut boxes: BTreeMap<i64, [f64; 4]> = BTreeMap::new();
    for p in prims {
        if let ViewPrim::WindowLine { opening, a, b } = p {
            let e = boxes.entry(*opening).or_insert([
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ]);
            for q in [a, b] {
                *e = [e[0].min(q.0), e[1].min(q.1), e[2].max(q.0), e[3].max(q.1)];
            }
        }
    }
    let gap = |b: &[f64; 4]| {
        (b[0] - j.0)
            .max(j.0 - b[2])
            .max(0.0)
            .hypot((b[1] - j.1).max(j.1 - b[3]).max(0.0))
    };
    let Some((&id, b)) = boxes
        .iter()
        .filter(|(_, b)| gap(b) < 0.05)
        .min_by(|x, y| gap(x.1).total_cmp(&gap(y.1)))
    else {
        return Ok(None);
    };
    let c = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let along_x = b[2] - b[0] >= b[3] - b[1];
    // d runs along the wall from the jamb into the opening, n across the wall
    let (d, n) = if along_x {
        ((if c.0 >= j.0 { 1.0 } else { -1.0 }, 0.0), (0.0, 1.0))
    } else {
        ((0.0, if c.1 >= j.1 { 1.0 } else { -1.0 }), (1.0, 0.0))
    };
    let reach = 3.0;
    let a = (c.0 - n.0 * reach, c.1 - n.1 * reach);
    let spec = SectionSpec {
        kind: ViewKind::Section,
        name: String::new(),
        a,
        b: (c.0 + n.0 * reach, c.1 + n.1 * reach),
        depth: 0.05,
        far_clip: true,
    };
    let v = m
        .section_view(&spec, &[])
        .map_err(|e| SheetError(e.to_string()))?;
    let parts: Vec<(&str, &Vec<P>)> = v
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut {
                table: "opening",
                element,
                material,
                rings,
                ..
            } if *element == id => Some((material.as_str(), rings)),
            _ => None,
        })
        .collect();
    let Some(top) = parts
        .iter()
        .flat_map(|p| p.1.iter().map(|q| q.1))
        .reduce(f64::max)
    else {
        return Ok(None);
    };
    // the jamb along the wall from the opening's middle
    let shift = (j.0 - c.0) * d.0 + (j.1 - c.1) * d.1;
    let to_plan = |q: &P| {
        let (s, down) = (q.0, top - q.1);
        (
            a.0 + n.0 * s + d.0 * (shift + down),
            a.1 + n.1 * s + d.1 * (shift + down),
        )
    };
    let mut out = vec![];
    for (material, ring) in parts {
        let r = clip_ring(ring, [-1e9, top - HEAD_BAND, 1e9, top + 1.0]);
        if r.is_empty() {
            continue;
        }
        out.push(ViewPrim::SectionCut {
            table: "opening",
            element: id,
            material: material.to_string(),
            rings: r.iter().map(to_plan).collect(),
            holes: vec![],
        });
    }
    Ok((!out.is_empty()).then_some((id, out)))
}

/// Paper sizes of the sheet's marks as the standard prints them at detail scale, mm: level text
/// and its mark, dimension text, the first chain's distance and the step to the next, the gap
/// between a dimension line and its figure.
const LEVEL_TEXT_MM: f64 = 3.5;
const DIM_FIRST_MM: f64 = 10.0;
const DIM_STEP_MM: f64 = 8.0;
const DIM_GAP_MM: f64 = 1.0;

/// The first free place for the mark of level `z`, outside the faces `face`..`back` of the wall.
fn level_slot(
    room: &Room,
    name: &str,
    z: f64,
    face: f64,
    back: f64,
    k: f64,
    scale: f64,
) -> Option<(ViewPrim, [f64; 4])> {
    let ext = 3.0 * k;
    for dir in [-1.0, 1.0] {
        let from = if dir < 0.0 { face } else { back };
        let mut d = ext;
        while d < 120.0 * k {
            let tip = (from + dir * d, z);
            for name in [name, ""] {
                // the symbol stands at the far end of the line, its texts right of it
                let lv = ViewPrim::Level {
                    name: name.to_string(),
                    elevation: z,
                    a: (from + dir * 0.5 * k, z),
                    b: tip,
                };
                let Some(b) = level_box(&lv, scale) else {
                    continue;
                };
                if room.free_box(b) && room.leader_ok((from, z), tip) {
                    return Some((lv, b));
                }
            }
            d += 2.0 * k;
        }
    }
    None
}

/// The box a level mark takes with its texts, m; None for anything else.
fn level_box(p: &ViewPrim, scale: f64) -> Option<[f64; 4]> {
    let ViewPrim::Level {
        name, elevation, b, ..
    } = p
    else {
        return None;
    };
    let k = kk(scale);
    let th = LEVEL_TEXT_MM;
    let tri = th * 0.8;
    let e = format!("+{:.3}", elevation.abs());
    let w = super::text_w(&e, th).max(super::text_w(name, th));
    // without a name the mark sits on its line: a ground or slab top there is the level itself
    let below = if name.is_empty() { -0.05 } else { th + 0.9 };
    Some([
        b.0 - tri * k,
        b.1 - below * k,
        b.0 + (tri + 1.0 + w) * k,
        b.1 + (tri + 0.5 + th) * k,
    ])
}

/// The box of the figure of a chain dimension, m, centred on its line as the sheet sets it.
fn figure_box(side: Side, chain: u8, a: P, b: P, value: f64, k: f64) -> [f64; 4] {
    let s = format!("{}", (value * 1000.0).round() as i64);
    let (w, h) = (text_mm(&s) * k, TEXT_MM * k);
    let o = (DIM_FIRST_MM + f64::from(chain) * DIM_STEP_MM) * k;
    let g = DIM_GAP_MM * k;
    let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    match side {
        Side::North => [
            mid.0 - w / 2.0,
            a.1 + o + g,
            mid.0 + w / 2.0,
            a.1 + o + g + h,
        ],
        Side::South => [
            mid.0 - w / 2.0,
            a.1 - o + g,
            mid.0 + w / 2.0,
            a.1 - o + g + h,
        ],
        Side::West => [
            a.0 - o - g - h,
            mid.1 - w / 2.0,
            a.0 - o - g,
            mid.1 + w / 2.0,
        ],
        Side::East => [
            a.0 + o - g - h,
            mid.1 - w / 2.0,
            a.0 + o - g,
            mid.1 + w / 2.0,
        ],
    }
}

pub(super) fn mark_boxes(prims: &[ViewPrim], scale: f64) -> Vec<(&'static str, [f64; 4])> {
    let k = kk(scale);
    let r = RADIUS_MM * k;
    prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Tag { tag } if tag.spec.host == TagHost::Comp(NUM) => Some((
                "num",
                [
                    tag.head.0 - r,
                    tag.head.1 - r,
                    tag.head.0 + r,
                    tag.head.1 + r,
                ],
            )),
            ViewPrim::Tag { tag } if tag.spec.host == TagHost::Comp(NOTE) => {
                let w = text_mm(&tag.text.mark) * k;
                let h = TEXT_MM * k / 2.0;
                Some((
                    "text",
                    [tag.head.0, tag.head.1 - h, tag.head.0 + w, tag.head.1 + h],
                ))
            }
            ViewPrim::Level { .. } => level_box(p, scale).map(|b| ("level", b)),
            ViewPrim::Dim {
                side,
                chain,
                a,
                b,
                value,
            } => Some(("dim", figure_box(*side, *chain, *a, *b, *value, k))),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thin_layers_join_their_neighbour_in_the_chain() {
        // plaster 15, insulation 160, brick 175, plaster 15 at 1:10, running out at the top
        let g = [0.0, 0.0, 1.0, 1.0];
        let xs = [0.0, 0.015, 0.175, 0.35, 0.365];
        let walls: Vec<[f64; 4]> = xs.windows(2).map(|w| [w[0], -1.0, w[1], 2.0]).collect();
        let d = chain(&walls, g, 0.01);
        let v: Vec<(u8, f64)> = d
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Dim { chain, value, .. } => Some((*chain, *value)),
                _ => None,
            })
            .collect();
        let layers: Vec<f64> = v
            .iter()
            .filter(|x| x.0 == 0)
            .map(|x| (x.1 * 1000.0).round())
            .collect();
        assert_eq!(layers, [175.0, 190.0], "{v:?}");
        assert!(v
            .iter()
            .any(|x| x.0 == 1 && ((x.1 * 1000.0).round() - 365.0).abs() < 0.5));
        assert!(d.iter().all(|p| matches!(
            p,
            ViewPrim::Dim {
                side: Side::North,
                ..
            }
        )));
    }

    #[test]
    fn a_plan_wall_gets_its_chain_at_the_side() {
        let g = [0.0, 0.0, 1.0, 1.0];
        let walls = [[-1.0, 0.4, 2.0, 0.6], [-1.0, 0.6, 2.0, 0.7]];
        let d = chain(&walls, g, 0.01);
        assert!(
            d.iter().all(|p| matches!(
                p,
                ViewPrim::Dim {
                    side: Side::West,
                    ..
                }
            )),
            "{d:?}"
        );
        assert_eq!(d.len(), 3);
    }

    #[test]
    fn clipping_keeps_the_field() {
        let r = vec![(-1.0, -1.0), (2.0, -1.0), (2.0, 0.5), (-1.0, 0.5)];
        let c = clip_ring(&r, [0.0, 0.0, 1.0, 1.0]);
        assert!((poly_area(&c).abs() - 0.5).abs() < 1e-9, "{c:?}");
        assert_eq!(
            clip_seg((-1.0, 0.5), (2.0, 0.5), [0.0, 0.0, 1.0, 1.0]),
            Some(((0.0, 0.5), (1.0, 0.5)))
        );
        assert_eq!(
            clip_seg((-1.0, 2.0), (2.0, 2.0), [0.0, 0.0, 1.0, 1.0]),
            None
        );
    }

    #[test]
    fn a_part_is_named_by_its_thickness_or_its_sides() {
        let layer = vec![(0.0, 0.0), (0.16, 0.0), (0.16, 3.0), (0.0, 3.0)];
        assert_eq!(part_text("insulation", &layer), "Insulation 160");
        let block = vec![(0.0, 0.0), (0.6, 0.0), (0.6, 0.5), (0.0, 0.5)];
        assert_eq!(part_text("concrete", &block), "Concrete 600 x 500");
    }
}
