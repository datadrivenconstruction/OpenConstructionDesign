// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The solids of a drawing placed in space: model space and every block insert, in metres.

use std::collections::HashMap;

use super::{record, Body};
use crate::drawing_model::{aci_rgb, true_rgb};
use crate::dxf::{Block, Common, DxfDocument, Entity, Insert, Pair};
use crate::meshx::{srgb8_to_linear, MeshSet, Part, GENERIC};
use crate::step::math::{cross, unit, Ax, Xf, V};

/// Bounds of one drawing: block nesting, copies of inserts, solids and triangles.
const MAX_DEPTH: usize = 16;
const MAX_INSERTS: usize = 200_000;
const MAX_PARTS: usize = 20_000;
const MAX_TRI: usize = 4_000_000;

/// Solids ready to import, and how many the bounds above left out.
#[derive(Debug, Default)]
pub(crate) struct Scene {
    pub set: MeshSet,
    /// Layer of every part.
    pub layers: Vec<String>,
    pub left_out: usize,
}

struct Walk<'a> {
    blocks: HashMap<String, &'a Block>,
    /// Upper-case block name to "holds a solid, itself or through its inserts".
    holds: HashMap<String, bool>,
    layers: HashMap<&'a str, [u8; 3]>,
    /// Layers the file has frozen.
    frozen: std::collections::HashSet<String>,
    inserts: usize,
    tris: usize,
    /// Named block placed in model space around the entities read now.
    block: Option<&'a str>,
    out: Scene,
}

/// Closed bodies of the drawing. `to_m`: metres per drawing unit.
pub(crate) fn scene(doc: &DxfDocument, to_m: f64) -> Scene {
    let mut w = Walk {
        blocks: doc.blocks.iter().map(|b| (b.name.to_uppercase(), b)).collect(),
        holds: HashMap::new(),
        layers: doc
            .layers
            .iter()
            .filter_map(|l| {
                let exact = l.extra.iter().find(|p| p.code == 420).and_then(|p| p.value.trim().parse().ok());
                Some((l.name.as_str(), exact.map(true_rgb).or_else(|| aci_rgb(l.color))?))
            })
            .collect(),
        frozen: crate::dxf::lower::frozen_layers(doc),
        inserts: 0,
        tris: 0,
        block: None,
        out: Scene::default(),
    };
    if to_m > 0.0 && to_m.is_finite() {
        let k = Xf { m: [[to_m, 0.0, 0.0], [0.0, to_m, 0.0], [0.0, 0.0, to_m]], t: [0.0; 3] };
        w.list(&doc.entities, &k, None, &mut vec![]);
    }
    w.out
}

fn get(rec: &[Pair], code: i32) -> Option<&str> {
    rec.iter().skip(1).find(|p| p.code == code).map(|p| p.value.trim())
}

impl<'a> Walk<'a> {
    /// `from`: the insert around these entities, for layer 0 and by-block colours.
    fn list(&mut self, list: &'a [Entity], at: &Xf, from: Option<&Common>, stack: &mut Vec<String>) {
        for e in list {
            if stack.is_empty() && crate::dxf::lower::in_paper(e) {
                continue;
            }
            if crate::dxf::lower::unseen(e, &self.frozen, from.is_some()).is_some() {
                continue;
            }
            match e {
                Entity::Insert(i) => self.insert(i, at, from, stack),
                Entity::Unknown(r) if is_block_ref(r) => {
                    for x in crate::dxf::annot::lower(r, &HashMap::new()) {
                        if let Entity::Insert(i) = &x {
                            self.insert(i, at, from, stack);
                        }
                    }
                }
                Entity::Unknown(r) if record::is_solid(r) => {
                    if let Some(Ok(b)) = record::body(r) {
                        if b.closed {
                            self.part(r, &b, at, from);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn holds(&mut self, key: &str, depth: usize) -> bool {
        if let Some(h) = self.holds.get(key) {
            return *h;
        }
        let Some(&b) = self.blocks.get(key) else { return false };
        if depth >= MAX_DEPTH {
            return false;
        }
        // also the answer for a block that reaches itself
        self.holds.insert(key.to_string(), false);
        let found = b.entities.iter().any(|e| match e {
            Entity::Insert(i) => self.holds(&i.block.to_uppercase(), depth + 1),
            Entity::Unknown(r) if is_block_ref(r) => {
                get(r, 2).is_some_and(|n| self.holds(&n.to_uppercase(), depth + 1))
            }
            Entity::Unknown(r) => record::is_solid(r),
            _ => false,
        });
        self.holds.insert(key.to_string(), found);
        found
    }

    fn insert(&mut self, i: &Insert, at: &Xf, from: Option<&Common>, stack: &mut Vec<String>) {
        let key = i.block.to_uppercase();
        if stack.len() >= MAX_DEPTH || stack.contains(&key) || !self.holds(&key, 0) {
            return;
        }
        let Some(&b) = self.blocks.get(&key) else { return };
        let x = |code: i32, d: f64| crate::dxf::extra_f(&i.common.extra, code, d);
        let frame = ocs([x(210, 0.0), x(220, 0.0), x(230, 1.0)]);
        let (cols, rows) = (x(70, 1.0).clamp(1.0, 1e6) as usize, x(71, 1.0).clamp(1.0, 1e6) as usize);
        let (dx, dy) = (x(44, 0.0), x(45, 0.0));
        let (s, c) = i.rotation.to_radians().sin_cos();
        let [sx, sy, sz] = i.scale;
        let common = merged(&i.common, from);
        stack.push(key);
        let outer = self.block;
        // names with a star are made by the drawing program
        self.block = outer.or(Some(b.name.trim()).filter(|n| !n.is_empty() && !n.starts_with('*')));
        for k in 0..cols.saturating_mul(rows) {
            self.inserts += 1;
            if self.inserts > MAX_INSERTS {
                self.out.left_out += 1;
                break;
            }
            let (ox, oy) = ((k % cols) as f64 * dx, (k / cols) as f64 * dy);
            let place = Xf {
                m: [[c * sx, -s * sy, 0.0], [s * sx, c * sy, 0.0], [0.0, 0.0, sz]],
                t: [i.pos[0] + c * ox - s * oy, i.pos[1] + s * ox + c * oy, i.pos[2]],
            };
            let base = Xf { m: Xf::ID.m, t: b.base.map(|v| -v) };
            let m = at.after(&frame).after(&place).after(&base);
            self.list(&b.entities, &m, Some(&common), stack);
        }
        self.block = outer;
        stack.pop();
    }

    fn part(&mut self, rec: &[Pair], b: &Body, at: &Xf, from: Option<&Common>) {
        let n = self.out.set.parts.len() + 1;
        if n > MAX_PARTS || self.tris + b.tri.len() > MAX_TRI {
            self.out.left_out += 1;
            return;
        }
        let det = at.det();
        if det == 0.0 || !det.is_finite() {
            self.out.left_out += 1;
            return;
        }
        self.tris += b.tri.len();
        let int = |code: i32| get(rec, code).and_then(|v| v.parse::<i32>().ok());
        let own = Common {
            layer: get(rec, 8).unwrap_or("0").to_string(),
            color: int(62),
            true_color: int(420),
            ..Common::default()
        };
        let c = merged(&own, from);
        let exact = c.true_color.map(true_rgb).or_else(|| c.color.filter(|c| (1..=255).contains(c)).and_then(aci_rgb));
        let by_layer = self.layers.get(c.layer.as_str()).copied();
        let rgb = exact.or(by_layer).unwrap_or([200, 200, 200]);
        let name = match exact.filter(|e| Some(*e) != by_layer) {
            Some([r, g, b]) => format!("{} {r:02X}{g:02X}{b:02X}", c.layer),
            None => c.layer.clone(),
        };
        // a family definition has no way to write these in a material name
        let name = name.replace(['#', '"'], " ");
        let [r, g, bl] = rgb.map(srgb8_to_linear);
        let material = Some(self.out.set.material(&name, [r, g, bl, 1.0]));
        let mut triangles = b.tri.clone();
        if det < 0.0 {
            triangles.iter_mut().for_each(|t| t.swap(1, 2));
        }
        self.out.set.push(Part {
            key: format!("solid:{n}"),
            name: self.block.map_or_else(|| format!("{} {n}", rec[0].value.trim()), str::to_string),
            category: GENERIC.into(),
            level: None,
            material,
            positions: b.pos.iter().map(|p| at.apply(*p)).collect(),
            triangles,
        });
        self.out.layers.resize(self.out.set.parts.len(), c.layer);
    }
}

fn is_block_ref(r: &[Pair]) -> bool {
    r[0].value.trim() == "ACIDBLOCKREFERENCE"
}

/// Layer 0 and by-block colour come from the insert around the entity.
fn merged(c: &Common, from: Option<&Common>) -> Common {
    let mut r = Common {
        layer: c.layer.clone(),
        color: c.color,
        true_color: c.true_color,
        ..Common::default()
    };
    if let Some(f) = from {
        if c.layer == "0" {
            r.layer = f.layer.clone();
        }
        if c.color == Some(0) {
            r.color = f.color;
            r.true_color = c.true_color.or(f.true_color);
        }
    }
    r
}

/// Object coordinate system of an extrusion direction (the arbitrary axis rule of DXF).
fn ocs(n: V) -> Xf {
    let z = unit(n).unwrap_or([0.0, 0.0, 1.0]);
    let near = z[0].abs() < 1.0 / 64.0 && z[1].abs() < 1.0 / 64.0;
    let x = cross(if near { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] }, z);
    Ax::new([0.0; 3], Some(z), Some(x)).xf()
}
