// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The thin face an exact kernel shows to the program, so that it can be exchanged.

use crate::hist::{Hist, Op, Tool};
use crate::vec::*;

/// Why an exact body could not be made: the caller takes the mesh path.
#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// The kernel says it cannot do this.
    Unsupported(String),
    /// The kernel tried and could not finish, or refused its own result.
    Refused(String),
}

/// Triangles on shared points.
#[derive(Clone, Debug, Default)]
pub struct Tris {
    pub p: Vec<P>,
    pub t: Vec<[u32; 3]>,
}

/// Straight-flanked helical groove or ridge about the z axis of the body.
#[derive(Clone, Copy, Debug)]
pub struct Screw {
    /// Radius of the wall it is cut into or stands on, and of its floor or crest.
    pub wall: f64,
    pub tip: f64,
    /// Half widths along the axis at `wall` and at `tip`.
    pub at_wall: f64,
    pub at_tip: f64,
    pub pitch: f64,
    pub from: f64,
    pub turns: f64,
    pub left: bool,
}

/// Two face names whose common edges are meant.
pub type Pair = (&'static str, &'static str);

pub trait ExactSolid: Sized {
    fn tool(t: &Tool, name: &str) -> Result<Self, Fail>;
    fn combine(&self, o: &Self, op: Op) -> Result<Self, Fail>;
    fn round(&self, edges: &[Pair], r: f64) -> Result<Self, Fail>;
    fn chamfer(&self, edges: &[Pair], d: f64) -> Result<Self, Fail>;
    /// Hollowed inward, open at the named faces.
    fn shell(&self, open: &[&str], wall: f64) -> Result<Self, Fail>;
    fn screw(&self, s: &Screw, op: Op) -> Result<Self, Fail>;
    fn volume(&self) -> f64;
    fn area(&self) -> f64;
    fn centre(&self) -> P;
    fn faces(&self) -> usize;
    /// What the kernel's own checker finds wrong.
    fn faults(&self) -> Vec<String>;
    /// Triangles within `linear` of the body, turning at most `angular` over one of them.
    fn tris(&self, linear: f64, angular: f64) -> Result<Tris, Fail>;
    /// The whole body as bytes, to compare machines bit by bit.
    fn bytes(&self) -> Vec<u8>;
}

/// Tools are named t0, t1, ... in the order of the history.
pub fn build<S: ExactSolid>(h: &Hist) -> Result<S, Fail> {
    let mut s = S::tool(&h.base, "t0")?;
    for (i, (op, t)) in h.steps.iter().enumerate() {
        s = s.combine(&S::tool(t, &format!("t{}", i + 1))?, *op)?;
    }
    Ok(s)
}
