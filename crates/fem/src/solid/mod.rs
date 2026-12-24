// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! EXPERIMENTAL. Stress and deflection of one solid part: linear elastic statics with ten-node
//! tetrahedra. An estimate that an engineer has to check, no proof of strength.
//!
//! - [`body`]: closed triangles to faces, sharp edges and round surfaces.
//! - [`mesher`], `delaunay`, `improve`, `size`: tetrahedra of a wanted size.
//! - [`quad`]: ten-node cells with curved sides, shape functions.
//! - [`load`]: held faces, forces, pressure, weight, end forces of a frame member.
//! - [`system`]: stiffness, conjugate gradients with a two-level preconditioner.
//! - [`stress`]: nodal stress, energy error estimate.
//! - [`study`]: the same part on finer and finer meshes, ranges instead of single numbers.
//!
//! Units: any consistent set; the callers use SI. Small displacements, one isotropic material,
//! no contact, no plastic flow, no buckling. The number of threads never changes a result: work
//! is cut into fixed pieces and summed in a fixed order.

pub mod body;
mod bvh;
mod delaunay;
mod improve;
pub mod load;
pub mod mesher;
mod par;
pub mod quad;
mod size;
pub mod stress;
pub mod study;
pub mod system;
pub mod v3;

#[cfg(test)]
mod shapes;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod verify;

pub use body::{Body, BodyFault};
pub use load::{Hold, Load};
pub use study::{study, Range, Report, Task, WIDEN};

use v3::P3;

/// What is being worked on, for a progress line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Points,
    Inside,
    Cells,
    Shapes,
    Matrix,
    Solve,
    Stress,
}

/// Progress and cancel: `report` gets the phase and its share done; false stops the work.
#[derive(Default)]
pub struct Ctl<'a> {
    report: Option<&'a mut dyn FnMut(Phase, f64) -> bool>,
}

impl<'a> Ctl<'a> {
    pub fn new(report: &'a mut dyn FnMut(Phase, f64) -> bool) -> Ctl<'a> {
        Ctl { report: Some(report) }
    }
    pub(crate) fn step(&mut self, p: Phase, done: usize, of: usize) -> Result<(), SolidError> {
        let share = (done as f64 / of.max(1) as f64).min(1.0);
        if self.report.as_mut().is_none_or(|f| f(p, share)) {
            Ok(())
        } else {
            Err(SolidError::Cancelled)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub threads: usize,
    /// Bytes the matrix, the factor and the vectors may take.
    pub memory: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        let threads = if cfg!(target_arch = "wasm32") {
            1
        } else {
            std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
        };
        let memory = if cfg!(target_arch = "wasm32") { 700 << 20 } else { 2000 << 20 };
        Limits { threads, memory }
    }
}

/// Isotropic elastic material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Elastic {
    pub e: f64,
    /// Poisson's ratio.
    pub nu: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SolidError {
    Body(BodyFault),
    /// Value names that nobody has given.
    Missing(Vec<&'static str>),
    /// A given value that can not be right.
    Value(&'static str),
    /// The held faces leave the part free to move or turn.
    NotHeld,
    /// Several bodies, apart, touching or overlapping, that are not merged into one.
    Pieces(usize),
    /// The element size asks for more points than the memory limit allows.
    TooFine {
        points: usize,
    },
    Memory {
        need: usize,
        limit: usize,
    },
    /// The surface could not be followed near this place.
    NoMesh {
        at: P3,
    },
    NoAnswer {
        steps: usize,
    },
    Cancelled,
}

impl std::fmt::Display for SolidError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mb = |b: &usize| b / (1 << 20);
        let place = |p: &P3| format!("({:.4}, {:.4}, {:.4})", p[0], p[1], p[2]);
        match self {
            SolidError::Body(BodyFault::Empty) => write!(f, "the part has no surface"),
            SolidError::Body(BodyFault::NotFinite) => {
                write!(f, "a coordinate of the part is not a number")
            }
            SolidError::Body(BodyFault::Open { edges, at }) => {
                write!(f, "the part is not closed: {edges} open edges, first at {}", place(at))
            }
            SolidError::Body(BodyFault::Unmerged { at }) => {
                write!(f, "the part consists of bodies that meet at {} ", place(at))?;
                write!(f, "and are not merged into one")
            }
            SolidError::Body(BodyFault::Twisted { at }) => {
                write!(f, "the sides of the part are turned against each other at {}", place(at))
            }
            SolidError::Body(BodyFault::Needles { at }) => {
                write!(f, "the surface has triangles without area at {}", place(at))
            }
            SolidError::Missing(v) => write!(f, "please give: {}", v.join(", ")),
            SolidError::Value(v) => write!(f, "this value can not be right: {v}"),
            SolidError::NotHeld => {
                write!(f, "the part can still move or turn: hold one more face")
            }
            SolidError::Pieces(n) => {
                write!(f, "the part consists of {n} bodies that are not merged into one")
            }
            SolidError::TooFine { points } => {
                write!(f, "the element size is too small: more than {points} points")
            }
            SolidError::Memory { need, limit } => {
                write!(f, "needs {} MB, the limit is {} MB", mb(need), mb(limit))
            }
            SolidError::NoMesh { at } => {
                write!(f, "the surface could not be divided near {}", place(at))
            }
            SolidError::NoAnswer { steps } => write!(f, "no answer after {steps} steps"),
            SolidError::Cancelled => write!(f, "stopped"),
        }
    }
}

impl std::error::Error for SolidError {}

impl From<BodyFault> for SolidError {
    fn from(e: BodyFault) -> SolidError {
        SolidError::Body(e)
    }
}
