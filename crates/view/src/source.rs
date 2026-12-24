// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one way geometry reaches a viewer: in parts, described before they are loaded.
//!
//! Coordinates are metres, z up, relative to [`SourceInfo::origin`]. Geometry is plain triangles
//! ([`SceneMesh`]), never a GPU layout.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use crate::{Aabb, Instanced, SceneMesh};

/// Element number inside one source: the value of `SceneMesh::element` and `Inst::element`.
pub type ElementId = u32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PartId(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SourceInfo {
    /// Where the source's zero is in the project, so large coordinates keep their precision.
    pub origin: [f64; 3],
    pub bounds: Aabb,
    pub elements: u64,
}

/// What is known about a part without loading it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartInfo {
    pub id: PartId,
    pub bounds: Aabb,
    pub elements: u32,
    /// Triangles and vertices of the meshes, each prototype counted once.
    pub triangles: u64,
    pub vertices: u64,
    /// Placements of the prototypes.
    pub instances: u64,
    /// Memory the loaded part takes: what [`Budget`] is charged.
    pub bytes: u64,
    /// Equal stamps of one part mean equal content: an edit reloads only the parts it changed.
    /// The loaded [`Part::stamp`] says which content actually arrived.
    pub stamp: u64,
    /// Simplification error, m; 0 is exact.
    pub error: f32,
    /// A coarse stand-in, shown while the parts that name it are not loaded.
    pub overview: bool,
    /// The overview part this one replaces. An overview part may name a coarser one (a tree);
    /// all the parts naming an overview part replace it together.
    pub stand_in: Option<PartId>,
    /// Always resident (axes, reference planes): set on overview parts that nothing replaces.
    pub pinned: bool,
}

/// A loaded part. Overview meshes keep `element` and `tag` per mesh like exact ones, so that
/// hiding, colouring, sections and picking work on stand-ins too.
#[derive(Debug, Default)]
pub struct Part {
    /// The stamp of exactly the content held here. If it differs from the [`PartInfo::stamp`]
    /// the part was asked for with, the source changed in between: keep the content under this
    /// stamp and ask for [`SceneSource::parts`] again.
    pub stamp: u64,
    pub meshes: Vec<Arc<SceneMesh>>,
    /// Repeated bodies. A prototype used by several parts is the same `Arc`, under the same key.
    pub instanced: Vec<Instanced>,
    /// Category per mesh, then per instanced group; empty: none (`Scene::cats`).
    pub cats: Vec<u8>,
    /// Every element with geometry in the part, each once, with its box.
    pub elements: Vec<(ElementId, Aabb)>,
    /// The budget the part occupies, given back when the part is dropped.
    pub held: Held,
}

/// Stop flag; clones see the same flag.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Follows a flag the host already has.
    pub fn from_flag(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Memory the loaded parts may take together; clones count into one total.
#[derive(Clone, Debug)]
pub struct Budget(Arc<BudgetState>);

#[derive(Debug)]
struct BudgetState {
    limit: u64,
    used: AtomicU64,
}

impl Budget {
    pub fn new(limit: u64) -> Self {
        Self(Arc::new(BudgetState {
            limit,
            used: AtomicU64::new(0),
        }))
    }

    pub fn limit(&self) -> u64 {
        self.0.limit
    }

    pub fn used(&self) -> u64 {
        self.0.used.load(Ordering::Relaxed)
    }

    /// Takes `bytes` of the budget, or nothing if they do not fit.
    pub fn try_hold(&self, bytes: u64) -> Option<Held> {
        self.0
            .used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(bytes).filter(|&n| n <= self.0.limit)
            })
            .ok()?;
        Some(Held {
            budget: Some(self.clone()),
            bytes,
        })
    }
}

/// A share of a [`Budget`]; the default holds nothing.
#[derive(Debug, Default)]
pub struct Held {
    budget: Option<Budget>,
    bytes: u64,
}

impl Held {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(b) = &self.budget {
            b.0.used.fetch_sub(self.bytes, Ordering::Relaxed);
        }
    }
}

/// One part asked for.
#[derive(Clone, Debug, Default)]
pub struct Want {
    pub part: PartId,
    /// Higher is loaded first.
    pub priority: f32,
    pub cancel: Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SourceError {
    Cancelled,
    OverBudget {
        need: u64,
        free: u64,
    },
    /// This part or element cannot be read; the rest of the source still can.
    Damaged(String),
    /// The source itself cannot be read any more.
    Io(String),
    NotFound,
    /// The source does not carry this kind of data.
    Unsupported,
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::OverBudget { need, free } => {
                write!(
                    f,
                    "over the memory budget: {need} bytes needed, {free} free"
                )
            }
            Self::Damaged(why) => write!(f, "damaged: {why}"),
            Self::Io(why) => write!(f, "cannot read the source: {why}"),
            Self::NotFound => f.write_str("not found"),
            Self::Unsupported => f.write_str("not carried by this source"),
        }
    }
}

impl std::error::Error for SourceError {}

/// Full-precision geometry of one element, for measuring.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExactMesh {
    /// Relative to [`SourceInfo::origin`], like all coordinates.
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Edges of the body (not of the triangulation), to snap to; may be empty.
    pub edges: Vec<[u32; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Value {
    Text(String),
    Number(f64),
    Int(i64),
    Bool(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub group: String,
    pub name: String,
    pub value: Value,
}

/// A scene that hands out its geometry in parts. All methods block and may be called from
/// several threads at once.
///
/// Changes are published in this order: the new content, then its stamp in `parts()`, then
/// `revision()`. A caller reads `revision()` before `parts()`, so a change in between shows as a
/// newer revision at the next look and is never missed.
///
/// An error of `info()`, `parts()` or `parts_of()` is about the source as a whole
/// ([`SourceError::Io`], [`SourceError::Damaged`]); a single bad part is reported by `load()`.
pub trait SceneSource: Send + Sync {
    fn info(&self) -> Result<SourceInfo, SourceError>;

    fn parts(&self) -> Result<Vec<PartInfo>, SourceError>;

    /// Never goes back, and is higher after every change of what [`SceneSource::parts`] answers.
    fn revision(&self) -> u64 {
        0
    }

    /// Calls `sink` exactly once for every want, higher priorities first as far as the storage
    /// allows. A failed or cancelled part never stops the others.
    fn load(
        &self,
        wants: &[Want],
        budget: &Budget,
        sink: &mut dyn FnMut(PartId, Result<Part, SourceError>),
    );

    /// Parts that hold geometry of an element.
    fn parts_of(&self, element: ElementId) -> Result<Vec<PartId>, SourceError>;

    /// Works whether or not the element's parts are loaded.
    fn exact(&self, _element: ElementId, _cancel: &Cancel) -> Result<Vec<ExactMesh>, SourceError> {
        Err(SourceError::Unsupported)
    }

    fn properties(
        &self,
        _element: ElementId,
        _cancel: &Cancel,
    ) -> Result<Vec<Property>, SourceError> {
        Err(SourceError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_budget_refuses_what_does_not_fit_and_takes_back_what_is_dropped() {
        let budget = Budget::new(100);
        let first = budget.try_hold(60).expect("fits");
        assert!(budget.try_hold(41).is_none());
        assert!(budget.try_hold(u64::MAX).is_none());
        assert_eq!(budget.used(), 60);
        let part = Part {
            held: budget.clone().try_hold(40).expect("fits"),
            ..Part::default()
        };
        assert_eq!(budget.used(), 100);
        drop(part);
        drop(first);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn a_cancel_is_seen_by_every_clone() {
        let cancel = Cancel::new();
        let other = cancel.clone();
        cancel.cancel();
        assert!(other.is_cancelled());
    }
}
