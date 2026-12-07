// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! DXF of a [`MeshSet`]: plan cuts and vertical sections as LINEs, the bodies as `3DFACE`s,
//! one layer per category (`<category>` for cut lines, `3D-<category>` for faces). Views sit
//! side by side to the right of the model so they never overlap the 3D faces.

use std::collections::BTreeMap;
use std::path::Path;

use crate::dxf::{emit, DxfDocument, Entity, Line, Pair};
use crate::meshx::{linear_to_srgb8, MeshSet, Units};

/// Horizontal cut: everything crossing `z` (m), drawn in plan.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanCut {
    pub name: String,
    pub z: f64,
}

/// Vertical cut through `origin` along `dir` (plan, unit or not): drawn as (along, z).
#[derive(Clone, Debug, PartialEq)]
pub struct SectionCut {
    pub name: String,
    pub origin: [f64; 2],
    pub dir: [f64; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct DxfOptions {
    pub plans: Vec<PlanCut>,
    pub sections: Vec<SectionCut>,
    pub faces: bool,
    pub units: Units,
    /// Bodies that repeat (same shape, only moved) become one block and an INSERT each.
    /// Off in [`DxfOptions::standard`]: fixtures that count faces stay flat.
    pub blocks: bool,
}

/// Height of a plan cut above its level (m).
pub const PLAN_CUT: f64 = 1.2;

impl DxfOptions {
    /// One plan per level (`(name, elevation)`) at [`PLAN_CUT`], a section along X and one
    /// along Y through the middle of the set, and the 3D faces. Without levels: one plan at
    /// [`PLAN_CUT`] above the lowest point.
    pub fn standard(set: &MeshSet, levels: &[(String, f64)], units: Units) -> Self {
        let (lo, hi) = set.bbox().unwrap_or(([0.0; 3], [0.0; 3]));
        let mut plans: Vec<PlanCut> = levels
            .iter()
            .map(|(n, e)| PlanCut {
                name: n.clone(),
                z: e + PLAN_CUT,
            })
            .collect();
        if plans.is_empty() {
            plans.push(PlanCut {
                name: "Plan".into(),
                z: lo[2] + PLAN_CUT,
            });
        }
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        DxfOptions {
            plans,
            sections: vec![
                SectionCut {
                    name: "Section X".into(),
                    origin: c,
                    dir: [1.0, 0.0],
                },
                SectionCut {
                    name: "Section Y".into(),
                    origin: c,
                    dir: [0.0, 1.0],
                },
            ],
            faces: true,
            units,
            blocks: false,
        }
    }

    /// The product's export: repeated bodies as blocks.
    pub fn with_blocks(mut self) -> Self {
        self.blocks = true;
        self
    }
}

/// What went into the drawing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DxfStats {
    pub lines: usize,
    pub faces: usize,
    pub layers: usize,
    pub views: usize,
    /// Closed cut outlines filled with a hatch.
    pub hatches: usize,
    /// Dimension entities (two per view).
    pub dims: usize,
    /// Blocks made of repeated bodies, and the INSERTs that place them.
    pub blocks: usize,
    pub inserts: usize,
}

/// Layer names may not hold `<>/\":;?*|=,` or a backquote.
pub fn layer_name(s: &str) -> String {
    let t: String = s
        .trim()
        .chars()
        .map(|c| if "<>/\\\":;?*|=,`".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    if t.is_empty() {
        "Generic".into()
    } else {
        t
    }
}

/// Segment where the triangle crosses the plane `d(p) = 0`. A corner exactly on the plane
/// counts as above: an edge lying in the plane comes from one triangle only, a touching
/// corner gives two equal points and no segment.
fn cut_tri(d: [f64; 3], p: [[f64; 3]; 3]) -> Option<([f64; 3], [f64; 3])> {
    let up = d.map(|x| x >= 0.0);
    if up[0] == up[1] && up[1] == up[2] {
        return None;
    }
    let mut pts = vec![];
    for (a, b) in [(0, 1), (1, 2), (2, 0)] {
        if up[a] != up[b] {
            let t = d[a] / (d[a] - d[b]);
            pts.push([0, 1, 2].map(|k| p[a][k] + t * (p[b][k] - p[a][k])));
        }
    }
    match pts.as_slice() {
        [a, b] if a != b => Some((*a, *b)),
        _ => None,
    }
}

/// Pens (1/100 mm): cut outlines, hatches, dimensions and titles, and the 3D faces.
const LW_CUT: i32 = 50;
const LW_HATCH: i32 = 13;
const LW_DIM: i32 = 18;
const LW_TITLE: i32 = 25;
const LW_FACE: i32 = 9;

type Seg = (String, Option<[u8; 3]>, [f64; 2], [f64; 2]);

/// Closed outlines of a set of cut segments (metres); a chain that does not close is dropped.
fn closed_rings(segs: &[([f64; 2], [f64; 2])]) -> Vec<Vec<[f64; 2]>> {
    let key = |p: [f64; 2]| ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64);
    let mut at: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    for (i, (a, b)) in segs.iter().enumerate() {
        if key(*a) == key(*b) {
            continue;
        }
        at.entry(key(*a)).or_default().push(i);
        at.entry(key(*b)).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut rings = vec![];
    for s in 0..segs.len() {
        if used[s] || key(segs[s].0) == key(segs[s].1) {
            continue;
        }
        used[s] = true;
        let start = key(segs[s].0);
        let mut ring = vec![segs[s].0];
        let mut cur = segs[s].1;
        let closed = loop {
            if key(cur) == start {
                break true;
            }
            ring.push(cur);
            let next = at.get(&key(cur)).and_then(|v| v.iter().copied().find(|j| !used[*j]));
            let Some(j) = next else { break false };
            used[j] = true;
            cur = if key(segs[j].0) == key(cur) { segs[j].1 } else { segs[j].0 };
        };
        if closed && ring.len() >= 3 {
            rings.push(ring);
        }
    }
    rings
}

fn face_entity(layer: &str, c: [[f64; 3]; 3]) -> Entity {
    let mut pairs = vec![
        Pair::new(0, "3DFACE"),
        Pair::new(100, "AcDbEntity"),
        Pair::new(8, layer),
        Pair::new(370, LW_FACE.to_string()),
        Pair::new(100, "AcDbFace"),
    ];
    for (j, v) in [c[0], c[1], c[2], c[2]].iter().enumerate() {
        for (a, x) in v.iter().enumerate() {
            pairs.push(Pair::new(10 + 10 * a as i32 + j as i32, format!("{x}")));
        }
    }
    Entity::Unknown(pairs)
}

/// What a layer is drawn with.
struct LayerSpec {
    rgb: Option<[u8; 3]>,
    lw: i32,
}

/// Bodies that repeat (same category, same shape, only moved) as `(origin, part indices)`:
/// the first part's lower corner is the origin of its block.
fn repeats(set: &MeshSet) -> Vec<Vec<usize>> {
    let mut by: BTreeMap<Vec<i64>, Vec<usize>> = BTreeMap::new();
    for (i, p) in set.parts.iter().enumerate() {
        let Some((lo, _)) = p.bbox() else { continue };
        let q = |x: f64| (x * 1e6).round() as i64;
        let mut k: Vec<i64> = p.category.bytes().map(i64::from).collect();
        k.push(-1);
        k.push(p.material.map_or(-1, |m| m as i64));
        for t in &p.triangles {
            for &v in t {
                let c = p.positions[v as usize];
                k.extend([q(c[0] - lo[0]), q(c[1] - lo[1]), q(c[2] - lo[2])]);
            }
        }
        by.entry(k).or_default().push(i);
    }
    by.into_values().collect()
}

/// The drawing; errors when the set is empty.
pub fn build(set: &MeshSet, o: &DxfOptions) -> Result<(DxfDocument, DxfStats), String> {
    let Some((lo, hi)) = set.bbox() else {
        return Err("nothing to export: the selection has no triangles".into());
    };
    let k = o.units.per_metre();
    let mut doc = DxfDocument::default();
    let insunits = match o.units {
        Units::Metre => 6,
        Units::Millimetre => 4,
    };
    let mut stats = DxfStats::default();
    let mut layers: BTreeMap<String, LayerSpec> = BTreeMap::new();
    let colour = |p: &crate::meshx::Part| -> Option<[u8; 3]> {
        let m = set.materials.get(p.material?)?;
        Some(m.rgba.map(linear_to_srgb8)).map(|c| [c[0], c[1], c[2]])
    };
    let s = |v: [f64; 3]| v.map(|x| x * k);
    let shown = |m: f64| match o.units {
        Units::Millimetre => format!("{:.0}", m * k),
        Units::Metre => format!("{:.2}", m),
    };

    let gap = ((hi[0] - lo[0]).max(hi[1] - lo[1]) * 0.25).max(2.0);
    let mut x0 = hi[0] + gap;
    let title_h = (gap * 0.1).max(0.25);
    let (mut ext_lo, mut ext_hi) = ([lo[0], lo[1]], [hi[0], hi[1]]);
    let mut view = |doc: &mut DxfDocument,
                    layers: &mut BTreeMap<String, LayerSpec>,
                    stats: &mut DxfStats,
                    title: &str,
                    segs: Vec<Seg>| {
        if segs.is_empty() {
            return;
        }
        let (mut a, mut b) = ([f64::MAX; 2], [f64::MIN; 2]);
        for (_, _, p, q) in &segs {
            for v in [p, q] {
                for i in 0..2 {
                    a[i] = a[i].min(v[i]);
                    b[i] = b[i].max(v[i]);
                }
            }
        }
        let shift = [x0 - a[0], lo[1] - a[1]];
        let at = |p: [f64; 2]| s([p[0] + shift[0], p[1] + shift[1], 0.0]);
        for (layer, rgb, p, q) in &segs {
            layers.entry(layer.clone()).or_insert(LayerSpec { rgb: *rgb, lw: LW_CUT });
            doc.entities.push(Entity::Line(Line {
                common: crate::dxf::Common::on_layer(layer),
                start: at(*p),
                end: at(*q),
            }));
            stats.lines += 1;
        }
        // cut material: every closed outline of a layer is hatched
        let mut names: Vec<&String> = segs.iter().map(|g| &g.0).collect();
        names.sort();
        names.dedup();
        let spacing = 0.1 * k;
        for name in names {
            let own: Vec<([f64; 2], [f64; 2])> = segs.iter().filter(|g| &g.0 == name).map(|g| (g.2, g.3)).collect();
            let rgb = segs.iter().find(|g| &g.0 == name).and_then(|g| g.1);
            let rings: Vec<Vec<[f64; 2]>> = closed_rings(&own)
                .into_iter()
                .map(|r| r.into_iter().map(|p| { let v = at(p); [v[0], v[1]] }).collect())
                .collect();
            let hl = format!("HATCH-{name}");
            if let Some(h) = emit::hatch(&hl, &rings, &emit::Fill::Lines { spacing }, rgb, LW_HATCH) {
                layers.entry(hl).or_insert(LayerSpec { rgb, lw: LW_HATCH });
                doc.entities.push(h);
                stats.hatches += rings.len();
            }
        }
        // overall width above the view, overall height at its left
        let (w, h) = (b[0] - a[0], b[1] - a[1]);
        let off = (w.max(h) * 0.06).max(0.4);
        let th = off * 0.4;
        layers.entry("VIEW-DIMS".into()).or_insert(LayerSpec { rgb: None, lw: LW_DIM });
        let tl = at([a[0], b[1]]);
        let bl = at([a[0], a[1]]);
        let br = at([b[0], b[1]]);
        for (vertical, p, q, off, text) in [(false, tl, br, off, shown(w)), (true, bl, tl, -off, shown(h))] {
            let (e, blk) = emit::linear_dim(
                "VIEW-DIMS",
                doc.blocks.len() + 1,
                [p[0], p[1]],
                [q[0], q[1]],
                vertical,
                off * k,
                th * k,
                &text,
            );
            doc.entities.push(e);
            doc.blocks.push(blk);
            stats.dims += 1;
        }
        layers.entry("VIEW-TITLES".into()).or_insert(LayerSpec { rgb: None, lw: LW_TITLE });
        let tp = s([x0, lo[1] - 2.0 * title_h, 0.0]);
        doc.entities.extend(emit::text_lines(
            "VIEW-TITLES",
            [tp[0], tp[1]],
            title_h * k,
            0.0,
            title,
            &crate::dxf::Common::default(),
        ));
        stats.views += 1;
        for v in [bl, tl, br] {
            ext_lo = [ext_lo[0].min(v[0] / k - off), ext_lo[1].min(v[1] / k - 3.0 * title_h)];
            ext_hi = [ext_hi[0].max(v[0] / k + off), ext_hi[1].max(v[1] / k + off + th)];
        }
        x0 += (b[0] - a[0]) + gap;
    };

    for pc in &o.plans {
        let mut segs = vec![];
        for p in &set.parts {
            let layer = layer_name(&p.category);
            for t in &p.triangles {
                let c = t.map(|i| p.positions[i as usize]);
                if let Some((a, b)) = cut_tri(c.map(|v| v[2] - pc.z), c) {
                    segs.push((layer.clone(), colour(p), [a[0], a[1]], [b[0], b[1]]));
                }
            }
        }
        view(&mut doc, &mut layers, &mut stats, &format!("Plan {}", pc.name), segs);
    }
    for sc in &o.sections {
        let l = (sc.dir[0] * sc.dir[0] + sc.dir[1] * sc.dir[1]).sqrt();
        if !(l > 0.0 && l.is_finite()) {
            return Err(format!("section `{}`: the direction has no length", sc.name));
        }
        let u = [sc.dir[0] / l, sc.dir[1] / l];
        // the cut plane holds `u` and Z; its normal is `u` turned a quarter left
        let n = [-u[1], u[0]];
        let mut segs = vec![];
        for p in &set.parts {
            let layer = layer_name(&p.category);
            for t in &p.triangles {
                let c = t.map(|i| p.positions[i as usize]);
                let d = c.map(|v| (v[0] - sc.origin[0]) * n[0] + (v[1] - sc.origin[1]) * n[1]);
                if let Some((a, b)) = cut_tri(d, c) {
                    let along = |v: [f64; 3]| (v[0] - sc.origin[0]) * u[0] + (v[1] - sc.origin[1]) * u[1];
                    segs.push((layer.clone(), colour(p), [along(a), a[2]], [along(b), b[2]]));
                }
            }
        }
        view(&mut doc, &mut layers, &mut stats, &sc.name, segs);
    }
    if o.faces {
        let groups: Vec<Vec<usize>> = if o.blocks {
            repeats(set)
        } else {
            (0..set.parts.len()).map(|i| vec![i]).collect()
        };
        let mut seq = 0usize;
        for g in groups {
            let first = &set.parts[g[0]];
            let layer = format!("3D-{}", layer_name(&first.category));
            layers.entry(layer.clone()).or_insert(LayerSpec { rgb: colour(first), lw: LW_FACE });
            stats.faces += g.iter().map(|i| set.parts[*i].triangles.len()).sum::<usize>();
            let Some((glo, _)) = first.bbox() else { continue };
            if g.len() < 2 {
                for t in &first.triangles {
                    doc.entities.push(face_entity(&layer, t.map(|i| s(first.positions[i as usize]))));
                }
                continue;
            }
            // one block of the shape at its own corner, one INSERT per body
            seq += 1;
            let name = format!("{layer}-{seq}");
            let mut blk = crate::dxf::Block::new(name.clone());
            for t in &first.triangles {
                blk.entities.push(face_entity(&layer, t.map(|i| {
                    let c = first.positions[i as usize];
                    s([c[0] - glo[0], c[1] - glo[1], c[2] - glo[2]])
                })));
            }
            doc.blocks.push(blk);
            stats.blocks += 1;
            for i in g {
                let Some((plo, _)) = set.parts[i].bbox() else { continue };
                let at = s(plo);
                doc.entities.push(Entity::Insert(crate::dxf::Insert {
                    common: crate::dxf::Common::on_layer(&layer),
                    block: name.clone(),
                    pos: at,
                    scale: [1.0; 3],
                    rotation: 0.0,
                    attribs: vec![],
                }));
                stats.inserts += 1;
            }
        }
    }
    for (name, spec) in &layers {
        doc.layers.push(emit::layer(name, spec.rgb, spec.lw, false));
    }
    // layers without a colour of their own cycle through the standard ones
    let mut cycle = 0;
    for l in doc.layers.iter_mut().filter(|l| l.color == 7) {
        l.color = 1 + (cycle % 9);
        cycle += 1;
    }
    emit::add_styles(&mut doc);
    emit::set_header(&mut doc, insunits, [ext_lo[0] * k, ext_lo[1] * k], [ext_hi[0] * k, ext_hi[1] * k]);
    stats.layers = doc.layers.len();
    Ok((doc, stats))
}

pub fn write_string(set: &MeshSet, o: &DxfOptions) -> Result<(String, DxfStats), String> {
    let (doc, st) = build(set, o)?;
    Ok((crate::dxf::write_string(&doc), st))
}

pub fn write_file(set: &MeshSet, o: &DxfOptions, path: &Path) -> Result<DxfStats, String> {
    let (text, st) = write_string(set, o)?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshx::tests::two_cubes;

    fn layer_lines(doc: &DxfDocument, layer: &str) -> usize {
        doc.entities
            .iter()
            .filter(|e| matches!(e, Entity::Line(l) if l.common.layer == layer))
            .count()
    }

    #[test]
    fn opens_in_our_reader_with_layers_cuts_and_faces() {
        let mut s = two_cubes();
        s.parts[1].category = "wall".into();
        let o = DxfOptions {
            plans: vec![PlanCut { name: "L1".into(), z: 1.5 }],
            sections: vec![SectionCut { name: "S".into(), origin: [0.0, 0.5], dir: [1.0, 0.0] }],
            faces: true,
            units: Units::Millimetre,
            blocks: false,
        };
        let (text, st) = write_string(&s, &o).unwrap();
        let back = crate::dxf::read_str(&text).unwrap();
        assert_eq!(back.insunits(), 4);
        // plan at 1.5 cuts the upper cube (4 sides x 2 triangles); section y=0.5 cuts both
        assert_eq!(layer_lines(&back, "box"), 8);
        assert_eq!(layer_lines(&back, "wall"), 16);
        let faces = back
            .entities
            .iter()
            .filter(|e| matches!(e, Entity::Unknown(p) if p[0].value == "3DFACE"))
            .count();
        assert_eq!(faces, 24);
        assert_eq!(st.faces, 24);
        assert_eq!(st.views, 2);
        let names: Vec<&str> = back.layers.iter().map(|l| l.name.as_str()).collect();
        for want in ["box", "wall", "3D-box", "3D-wall", "VIEW-TITLES"] {
            assert!(names.contains(&want), "{want} missing in {names:?}");
        }
        let lines = back.entities.iter().filter(|e| matches!(e, Entity::Line(_))).count();
        assert_eq!(lines, st.lines);
        let len = |layer: &str| -> f64 {
            back.entities
                .iter()
                .filter_map(|e| match e {
                    Entity::Line(l) if l.common.layer == layer => {
                        Some(((l.end[0] - l.start[0]).powi(2) + (l.end[1] - l.start[1]).powi(2)).sqrt())
                    }
                    _ => None,
                })
                .sum()
        };
        // perimeters in mm: box only in the section, wall in plan and section
        assert!((len("box") - 4000.0).abs() < 1e-6, "{}", len("box"));
        assert!((len("wall") - 8000.0).abs() < 1e-6, "{}", len("wall"));
    }

    #[test]
    fn plan_outline_of_a_cube_is_its_perimeter() {
        let s = two_cubes();
        let o = DxfOptions {
            plans: vec![PlanCut { name: "low".into(), z: 0.5 }],
            sections: vec![],
            faces: false,
            units: Units::Metre,
            blocks: false,
        };
        let (doc, st) = build(&s, &o).unwrap();
        assert_eq!(st.views, 1);
        let len: f64 = doc
            .entities
            .iter()
            .filter_map(|e| match e {
                Entity::Line(l) => Some(((l.end[0] - l.start[0]).powi(2) + (l.end[1] - l.start[1]).powi(2)).sqrt()),
                _ => None,
            })
            .sum();
        assert!((len - 4.0).abs() < 1e-9, "{len}");
    }

    #[test]
    fn corner_on_the_plane_and_empty_set() {
        assert_eq!(cut_tri([0.0, 1.0, 1.0], [[0.0; 3]; 3]), None);
        let p = [[0.0, 0.0, 0.0], [1.0, 0.0, 1.0], [1.0, 0.0, -1.0]];
        let (a, b) = cut_tri([0.0, 1.0, -1.0], p).unwrap();
        assert_eq!((a, b), ([1.0, 0.0, 0.0], [0.0, 0.0, 0.0]));
        let e = build(&MeshSet::default(), &DxfOptions::standard(&MeshSet::default(), &[], Units::Metre)).unwrap_err();
        assert!(e.contains("nothing to export"), "{e}");
        assert_eq!(layer_name("a/b:c"), "a_b_c");
    }
}
