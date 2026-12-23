// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Scripted G-case builds made of model elements: what a model does with `create_level`,
//! `create_elements` and `create_geometry` (columns, beams, slabs, walls, gridshells, freeform
//! surfaces), so the case oracles read rows of the model, not labelled bodies. The numbers of a
//! build come from the case brief; the helpers here know nothing about any one case.

use ddc_ai::catalog::{MAX_CREATE_ITEMS, MAX_GEO_OPS};
use ddc_ai::fake::Script;
use serde_json::{json, Value as J};

/// One scripted answer: a list of model turns, each a list of tool calls.
pub type Steps = Vec<Vec<Script>>;

/// A turn holds this many calls; a run holds 40 turns and 120 calls (`run_case`).
const CALLS_PER_TURN: usize = 6;
const MAX_CALLS: usize = ddc_ai::limits::EVAL_RUN_CALLS.us();

/// Tool calls in the order the model makes them: levels first, then the elements on them.
#[derive(Default)]
pub struct Build {
    levels: Vec<Script>,
    calls: Vec<Script>,
    /// Slots the calls so far took (the plan numbers new elements from 1).
    taken: u32,
    /// The slab and member types made for the elements that need one: `slab_type:nK`.
    slab_type: Option<String>,
    member_type: Option<String>,
}

fn call(name: &str, args: J) -> Script {
    Script::Tool {
        name: name.into(),
        args,
    }
}

impl Build {
    pub fn new() -> Self {
        Self::default()
    }

    /// A level at `z` metres.
    pub fn level(&mut self, name: &str, z: f64) -> &mut Self {
        self.levels.push(call(
            "create_level",
            json!({"title": name, "name": name, "elevation": z}),
        ));
        self
    }

    /// `n` storeys of height `h` named `L1`..`Ln`, the first at `z0`.
    pub fn storeys(&mut self, n: usize, z0: f64, h: f64) -> &mut Self {
        for i in 0..n {
            self.level(&format!("L{}", i + 1), z0 + i as f64 * h);
        }
        self
    }

    /// Items of one element category, in calls of the most items one call takes. Returns the slot
    /// of the first item: item `i` is `cat:n{slot + i}` until the plan is applied.
    pub fn elements(&mut self, title: &str, cat: &str, mut items: Vec<J>) -> u32 {
        // a floor, roof, column or beam takes a type of the model: make one the first time
        let kind = match cat {
            "floor" | "roof" | "ceiling" => Some((
                "slab_type",
                json!({"name": "Slab 250", "thickness": 0.25, "material": "concrete"}),
            )),
            "column" | "beam" => Some((
                "member_type",
                json!({"name": "Member 400", "shape": "rect 0.4 0.4", "material": "concrete"}),
            )),
            _ => None,
        };
        if let Some((table, def)) = kind {
            let have = if table == "slab_type" {
                &mut self.slab_type
            } else {
                &mut self.member_type
            };
            if have.is_none() {
                self.taken += 1;
                *have = Some(format!("{table}:n{}", self.taken));
                self.calls.push(call(
                    "create_elements",
                    json!({"title": "Default type", "cat": table, "items": [def]}),
                ));
            }
            let r = if table == "slab_type" {
                &self.slab_type
            } else {
                &self.member_type
            };
            for it in &mut items {
                if it.get("type").is_none() {
                    it["type"] = json!(r);
                }
            }
        }
        let first = self.taken + 1;
        self.taken += items.len() as u32;
        for chunk in items.chunks(MAX_CREATE_ITEMS) {
            self.calls.push(call(
                "create_elements",
                json!({"title": title, "cat": cat, "items": chunk}),
            ));
        }
        first
    }

    /// Geometry operations in calls of the most operations one call takes. Operations that name
    /// each other's slots must be passed in one `geometry_set`.
    pub fn geometry(&mut self, title: &str, level: &str, ops: Vec<J>) -> &mut Self {
        for chunk in ops.chunks(MAX_GEO_OPS) {
            self.geometry_set(title, level, chunk.to_vec());
        }
        self
    }

    /// One geometry call (at most the operations a call takes).
    pub fn geometry_set(&mut self, title: &str, level: &str, ops: Vec<J>) -> &mut Self {
        assert!(
            ops.len() <= MAX_GEO_OPS,
            "{title}: {} operations",
            ops.len()
        );
        self.taken += ops.len() as u32;
        let lv = json!({"by": "name", "cat": "level", "name": level});
        self.calls.push(call(
            "create_geometry",
            json!({"title": title, "level": lv, "ops": ops}),
        ));
        self
    }

    pub fn steps(self) -> Steps {
        let n = self.levels.len() + self.calls.len();
        assert!(n <= MAX_CALLS, "{n} tool calls: a run takes {MAX_CALLS}");
        let mut out = vec![];
        if !self.levels.is_empty() {
            out.push(self.levels);
        }
        out.extend(self.calls.chunks(CALLS_PER_TURN).map(<[Script]>::to_vec));
        out
    }
}

/// A straight beam or brace between two points, metres.
pub fn member(a: [f64; 3], b: [f64; 3], section: &str, role: &str) -> J {
    json!({"action": "member", "unit": "m", "start": a, "end": b, "section": section, "role": role})
}

/// A flat plate (slab) on a plan outline at height `z`, holes in plan.
pub fn plate(outline: &[[f64; 2]], z: f64, thickness: f64, holes: &[Vec<[f64; 2]>]) -> J {
    let at = |r: &[[f64; 2]]| r.iter().map(|p| json!([p[0], p[1], z])).collect::<Vec<_>>();
    json!({"action": "plate", "unit": "m", "outline": at(outline), "thickness": thickness,
           "openings": holes.iter().map(|h| at(h)).collect::<Vec<_>>()})
}

/// Corners of a `w` x `d` rectangle about `c`, turned by `deg` degrees, counter-clockwise.
pub fn rect(c: [f64; 2], w: f64, d: f64, deg: f64) -> Vec<[f64; 2]> {
    let (s, k) = deg.to_radians().sin_cos();
    [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
        .iter()
        .map(|(u, v)| {
            let (x, y) = (u * w, v * d);
            [c[0] + x * k - y * s, c[1] + x * s + y * k]
        })
        .collect()
}

/// `n` points of an ellipse about `c` from angle `a0` to `a1` (radians), both ends included
/// when the arc is open.
pub fn arc(
    c: [f64; 2],
    rx: f64,
    ry: f64,
    a0: f64,
    a1: f64,
    n: usize,
    closed: bool,
) -> Vec<[f64; 2]> {
    let steps = if closed { n } else { n - 1 };
    (0..n)
        .map(|i| a0 + (a1 - a0) * i as f64 / steps as f64)
        .map(|a| [c[0] + rx * a.cos(), c[1] + ry * a.sin()])
        .collect()
}

/// Round to millimetres so the call text stays short.
pub fn mm(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Points of a ring turned by `deg` about `c`.
pub fn turned(ring: &[[f64; 2]], c: [f64; 2], deg: f64) -> Vec<[f64; 2]> {
    let (s, k) = deg.to_radians().sin_cos();
    ring.iter()
        .map(|p| {
            [
                mm(c[0] + (p[0] - c[0]) * k - (p[1] - c[1]) * s),
                mm(c[1] + (p[0] - c[0]) * s + (p[1] - c[1]) * k),
            ]
        })
        .collect()
}

/// A closed polyline's segments as beams: point `i` to point `i + 1`, the last back to the first.
pub fn loop_members(pts: &[[f64; 3]], section: &str, role: &str) -> Vec<J> {
    (0..pts.len())
        .map(|i| member(pts[i], pts[(i + 1) % pts.len()], section, role))
        .collect()
}

/// An open polyline's segments as beams.
pub fn chain_members(pts: &[[f64; 3]], section: &str, role: &str) -> Vec<J> {
    pts.windows(2)
        .map(|w| member(w[0], w[1], section, role))
        .collect()
}

/// A column item: foot at `at` on `level`, its top `h` metres above the level.
pub fn column(level: &str, at: [f64; 2], h: f64) -> J {
    json!({"level": level, "at": [mm(at[0]), mm(at[1])], "top_offset": h})
}
