// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Modifier operations a `Modify` feature runs on its input body. The timeline knows them only
//! through [`FeatureOp`]: new kernel operations (edge blends, draft, ...) become features by
//! adding one implementation to [`standard_ops`], with no change to the timeline or storage.

use std::sync::OnceLock;

use crate::component::expr::{Dim, ANGLE, LENGTH, NUMBER};
use crate::csg::Body;
use crate::mass as gm;
use crate::math::{v3, Tol, V3};

pub(crate) const TOL: Tol = Tol {
    length: 1e-7,
    angle: 1e-9,
};

/// One numeric argument: name (storage key), dimension, default expression.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArgSpec {
    pub name: &'static str,
    pub dim: Dim,
    pub default: &'static str,
}

pub trait FeatureOp: Send + Sync {
    /// Stored kind name; never change it once released.
    fn kind(&self) -> &'static str;
    fn args(&self) -> &'static [ArgSpec];
    /// Allowed number of face references (min, max).
    fn faces(&self) -> (usize, usize);
    /// Takes a point list after its fixed arguments: stored as `p{i}.x/y/z` (lengths, no gaps),
    /// passed to `build` as three values per point.
    fn points(&self) -> bool {
        false
    }
    /// New faces get tags `ftag(op, k)`; `args` follow [`FeatureOp::args`] order.
    fn build(&self, b: &Body, faces: &[u32], args: &[f64], op: u32) -> Result<Body, String>;
    /// [`FeatureOp::build`] for an operation that makes several new faces: their local numbers
    /// come from `keys` (extended in place with new ones), so a rebuild with other argument
    /// values keeps every face's tag. Operations with one fixed new face need not override it.
    fn build_keyed(
        &self,
        b: &Body,
        faces: &[u32],
        args: &[f64],
        op: u32,
        keys: &mut gm::FaceKeys,
    ) -> Result<Body, String> {
        let _ = keys;
        self.build(b, faces, args, op)
    }
}

pub struct Registry {
    ops: Vec<Box<dyn FeatureOp>>,
}

impl Registry {
    pub fn empty() -> Self {
        Registry { ops: vec![] }
    }

    /// Adds an operation; one with the same kind is replaced.
    pub fn with(mut self, op: Box<dyn FeatureOp>) -> Self {
        self.ops.retain(|o| o.kind() != op.kind());
        self.ops.push(op);
        self
    }

    pub fn get(&self, kind: &str) -> Option<&dyn FeatureOp> {
        self.ops.iter().find(|o| o.kind() == kind).map(|b| b.as_ref())
    }

    pub fn kinds(&self) -> Vec<&'static str> {
        self.ops.iter().map(|o| o.kind()).collect()
    }
}

/// Every built-in modifier.
pub fn standard_ops() -> Vec<Box<dyn FeatureOp>> {
    vec![
        Box::new(Chamfer),
        Box::new(Fillet),
        Box::new(FilletVar),
        Box::new(Shell),
        Box::new(Offset),
        Box::new(PushPull),
        Box::new(PushRegion),
        Box::new(Blend),
        Box::new(Draft),
    ]
}

/// The shared registry of built-in modifiers.
pub fn standard() -> &'static Registry {
    static R: OnceLock<Registry> = OnceLock::new();
    R.get_or_init(|| standard_ops().into_iter().fold(Registry::empty(), Registry::with))
}

/// Tolerance scaled to the input body (see [`Tol::for_extent`]).
pub(crate) fn tol(b: &Body) -> Tol {
    let d = b.bbox().map_or(0.0, |(lo, hi)| (hi - lo).len());
    Tol::for_extent(d, TOL)
}

/// Edge index argument (`t1|t2[n]`): a whole number from 0.
fn nth(x: f64) -> Result<usize, String> {
    if x.is_finite() && x >= 0.0 && x.fract() == 0.0 && x < 1e6 {
        Ok(x as usize)
    } else {
        Err("edge number must be a whole number from 0".into())
    }
}

fn err(e: gm::MassError) -> String {
    e.to_string()
}

struct Chamfer;
impl FeatureOp for Chamfer {
    fn kind(&self) -> &'static str {
        "chamfer"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[
            ArgSpec {
                name: "d",
                dim: LENGTH,
                default: "10mm",
            },
            ArgSpec {
                name: "n",
                dim: NUMBER,
                default: "0",
            },
        ]
    }
    fn faces(&self) -> (usize, usize) {
        (2, 2)
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        let e = gm::edge_nth(b, f[0], f[1], nth(a[1])?, tol(b).length).map_err(err)?;
        gm::chamfer(b, &e, a[0], op, tol(b)).map_err(err)
    }
}

struct Fillet;
impl FeatureOp for Fillet {
    fn kind(&self) -> &'static str {
        "fillet"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[
            ArgSpec {
                name: "r",
                dim: LENGTH,
                default: "10mm",
            },
            ArgSpec {
                name: "seg",
                dim: NUMBER,
                default: "8",
            },
            ArgSpec {
                name: "n",
                dim: NUMBER,
                default: "0",
            },
        ]
    }
    fn faces(&self) -> (usize, usize) {
        (2, 2)
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        if !(a[1].is_finite() && a[1] >= 2.0 && a[1] <= gm::MAX_SEG as f64) {
            return Err(format!("fillet segments must be 2..{}", gm::MAX_SEG));
        }
        let e = gm::edge_nth(b, f[0], f[1], nth(a[2])?, tol(b).length).map_err(err)?;
        gm::fillet(b, &e, a[0], a[1].round() as usize, op, tol(b)).map_err(err)
    }
}

/// Variable-radius fillet along a chain of edges (face pairs in chain order): the radius runs
/// linearly with arc length from `r0` at the chain start to `r1` at its end.
struct FilletVar;
impl FeatureOp for FilletVar {
    fn kind(&self) -> &'static str {
        "fillet_var"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[
            ArgSpec {
                name: "r0",
                dim: LENGTH,
                default: "10mm",
            },
            ArgSpec {
                name: "r1",
                dim: LENGTH,
                default: "20mm",
            },
            ArgSpec {
                name: "seg",
                dim: NUMBER,
                default: "8",
            },
        ]
    }
    fn faces(&self) -> (usize, usize) {
        (2, 512)
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        if f.len() % 2 != 0 {
            return Err("variable fillet takes faces in pairs, one pair per edge".into());
        }
        if !(a[2].is_finite() && a[2] >= 2.0 && a[2] <= gm::MAX_SEG as f64) {
            return Err(format!("fillet segments must be 2..{}", gm::MAX_SEG));
        }
        let seg = a[2].round() as usize;
        let pairs: Vec<(u32, u32)> = f.chunks(2).map(|p| (p[0], p[1])).collect();
        let chain = chain(b, &pairs)?;
        let total: f64 = chain.iter().map(|c| c.len).sum();
        let mut out = b.clone();
        for c in &chain {
            let e = gm::edge_between(&out, pairs[c.pair].0, pairs[c.pair].1, 1e-7).map_err(err)?;
            // radius at a point of this chain link, linear in arc length along the whole chain
            let at = |p: V3| -> f64 {
                let s = ((p - c.a).dot(c.dir)).clamp(0.0, c.len) + c.from;
                a[0] + (a[1] - a[0]) * s / total.max(1e-300)
            };
            out = gm::fillet_variable(&out, &e, at(e.a), at(e.b), seg, op, TOL).map_err(err)?;
        }
        Ok(out)
    }
}

/// One edge of a fillet chain on the input body, oriented along the chain.
struct Link {
    pair: usize,
    a: V3,
    dir: V3,
    len: f64,
    /// Arc length of the chain before this edge.
    from: f64,
}

/// Face pairs in the given order; each edge is turned to start where the previous one ended
/// (the first so that it ends at the second).
fn chain(b: &Body, pairs: &[(u32, u32)]) -> Result<Vec<Link>, String> {
    let mut ends = vec![];
    for &(f0, f1) in pairs {
        let e = gm::edge_between(b, f0, f1, 1e-7).map_err(err)?;
        ends.push((e.a, e.b));
    }
    let near = |p: V3, q: V3| (p - q).len() <= 1e-6;
    if let (Some(&(a0, b0)), Some(&(a1, b1))) = (ends.first(), ends.get(1)) {
        if near(a0, a1) || near(a0, b1) {
            ends[0] = (b0, a0);
        }
    }
    let mut out: Vec<Link> = vec![];
    let mut from = 0.0;
    for i in 0..ends.len() {
        let (mut p, mut q) = ends[i];
        if let Some(prev) = out.last() {
            let end = prev.a + prev.dir * prev.len;
            if near(q, end) {
                std::mem::swap(&mut p, &mut q);
            } else if !near(p, end) {
                return Err(format!("edge {} does not continue the chain", i + 1));
            }
        }
        let len = (q - p).len();
        out.push(Link {
            pair: i,
            a: p,
            dir: (q - p).normalized(),
            len,
            from,
        });
        from += len;
    }
    Ok(out)
}

struct Shell;
impl FeatureOp for Shell {
    fn kind(&self) -> &'static str {
        "shell"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[ArgSpec {
            name: "t",
            dim: LENGTH,
            default: "100mm",
        }]
    }
    fn faces(&self) -> (usize, usize) {
        (0, usize::MAX)
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        self.build_keyed(b, f, a, op, &mut vec![])
    }
    fn build_keyed(&self, b: &Body, f: &[u32], a: &[f64], op: u32, k: &mut gm::FaceKeys) -> Result<Body, String> {
        gm::shell_keyed(b, a[0], f, op, k, tol(b)).map_err(err)
    }
}

struct Offset;
impl FeatureOp for Offset {
    fn kind(&self) -> &'static str {
        "offset"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[ArgSpec {
            name: "d",
            dim: LENGTH,
            default: "100mm",
        }]
    }
    fn faces(&self) -> (usize, usize) {
        (1, usize::MAX)
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        self.build_keyed(b, f, a, op, &mut vec![])
    }
    fn build_keyed(&self, b: &Body, f: &[u32], a: &[f64], op: u32, k: &mut gm::FaceKeys) -> Result<Body, String> {
        gm::offset_faces_keyed(b, f, a[0], op, k, tol(b)).map_err(err)
    }
}

struct PushPull;
impl FeatureOp for PushPull {
    fn kind(&self) -> &'static str {
        "push_pull"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[ArgSpec {
            name: "d",
            dim: LENGTH,
            default: "100mm",
        }]
    }
    fn faces(&self) -> (usize, usize) {
        (1, 1)
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        self.build_keyed(b, f, a, op, &mut vec![])
    }
    fn build_keyed(&self, b: &Body, f: &[u32], a: &[f64], op: u32, k: &mut gm::FaceKeys) -> Result<Body, String> {
        gm::push_pull_keyed(b, f[0], a[0], op, k, tol(b)).map_err(err)
    }
}

/// Push/pull of the whole face `f[0]` or of a loop drawn on it (points `p{i}`), by `d`, up to
/// the parallel face `f[1]`, or through the body (`through` = 1). New faces are named by role
/// and loop edge: region cap `ftag(op, 1)`, side of loop edge i `ftag(op, 2 + i)`; a whole-face
/// push names its sides by the stored keys. A changed distance keeps every name.
struct PushRegion;
impl FeatureOp for PushRegion {
    fn kind(&self) -> &'static str {
        "push_region"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[
            ArgSpec {
                name: "d",
                dim: LENGTH,
                default: "100mm",
            },
            ArgSpec {
                name: "through",
                dim: NUMBER,
                default: "0",
            },
        ]
    }
    fn faces(&self) -> (usize, usize) {
        (1, 2)
    }
    fn points(&self) -> bool {
        true
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        self.build_keyed(b, f, a, op, &mut vec![])
    }
    fn build_keyed(&self, b: &Body, f: &[u32], a: &[f64], op: u32, k: &mut gm::FaceKeys) -> Result<Body, String> {
        let to = match (f.get(1), a[1] != 0.0) {
            (Some(t), _) => gm::PushTarget::Face(*t),
            (None, true) => gm::PushTarget::Through,
            (None, false) => gm::PushTarget::Dist(a[0]),
        };
        let d = gm::push_distance(b, f[0], to, tol(b)).map_err(err)?;
        let pts: Vec<V3> = a[2..].chunks(3).map(|c| v3(c[0], c[1], c[2])).collect();
        match pts.len() {
            0 => gm::push_pull_keyed(b, f[0], d, op, k, tol(b)).map_err(err),
            1 | 2 => Err("a region needs at least 3 points".into()),
            _ => {
                // the region was drawn on the face as it was built; an upstream edit that moves
                // the face along its normal carries the region with it
                let pl = gm::planar_face(b, f[0], tol(b).length).map_err(err)?;
                let pts: Vec<V3> = pts.iter().map(|q| *q - pl.n * pl.dist(*q)).collect();
                gm::push_region(b, f[0], &pts, d, op, tol(b)).map_err(err)
            }
        }
    }
}

/// Fillet (`round` = 1, `seg` steps) or chamfer of the edges between face pairs
/// (f[0], f[1]), (f[2], f[3]), ... in one step. The blend face of edge i is `ftag(op, 2 + 3i)`
/// and vertex blends follow, so names depend on the edge list, not on the size.
struct Blend;
impl FeatureOp for Blend {
    fn kind(&self) -> &'static str {
        "blend"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[
            ArgSpec {
                name: "r",
                dim: LENGTH,
                default: "10mm",
            },
            ArgSpec {
                name: "round",
                dim: NUMBER,
                default: "1",
            },
            ArgSpec {
                name: "seg",
                dim: NUMBER,
                default: "8",
            },
        ]
    }
    fn faces(&self) -> (usize, usize) {
        (2, 512)
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        if f.len() % 2 != 0 {
            return Err("blend takes faces in pairs, one pair per edge".into());
        }
        let edges: Vec<(u32, u32)> = f.chunks(2).map(|p| (p[0], p[1])).collect();
        let kind = if a[1] != 0.0 {
            gm::BlendKind::Fillet {
                r: a[0],
                seg: a[2].round().max(2.0) as usize,
            }
        } else {
            gm::BlendKind::Chamfer { d: a[0] }
        };
        gm::blend_edges(b, &edges, kind, op, tol(b)).map_err(err)
    }
}

/// Draft of faces about the neutral plane through `at` with normal `pull` by `angle`; each
/// face keeps its name.
struct Draft;
impl FeatureOp for Draft {
    fn kind(&self) -> &'static str {
        "draft"
    }
    fn args(&self) -> &'static [ArgSpec] {
        &[
            ArgSpec {
                name: "angle",
                dim: ANGLE,
                default: "3deg",
            },
            ArgSpec {
                name: "at.x",
                dim: LENGTH,
                default: "0",
            },
            ArgSpec {
                name: "at.y",
                dim: LENGTH,
                default: "0",
            },
            ArgSpec {
                name: "at.z",
                dim: LENGTH,
                default: "0",
            },
            ArgSpec {
                name: "pull.x",
                dim: NUMBER,
                default: "0",
            },
            ArgSpec {
                name: "pull.y",
                dim: NUMBER,
                default: "0",
            },
            ArgSpec {
                name: "pull.z",
                dim: NUMBER,
                default: "1",
            },
        ]
    }
    fn faces(&self) -> (usize, usize) {
        (1, 512)
    }
    fn build(&self, b: &Body, f: &[u32], a: &[f64], op: u32) -> Result<Body, String> {
        let pull = v3(a[4], a[5], a[6]);
        if pull.len() < 1e-12 {
            return Err("draft pull direction is zero".into());
        }
        gm::draft(b, f, v3(a[1], a[2], a[3]), pull, a[0], op, tol(b)).map_err(err)
    }
}
