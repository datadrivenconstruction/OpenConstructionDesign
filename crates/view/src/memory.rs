// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A source over meshes already in memory: for hosts that read their own format whole.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ddc_render::scene::mesh_box;

use crate::{
    Aabb, Budget, Cancel, ElementId, ExactMesh, Part, PartId, PartInfo, Property, SceneMesh,
    SceneSource, SourceError, SourceInfo, Want,
};

/// One part (number 0) holding every mesh.
#[derive(Default)]
pub struct MemorySource {
    meshes: Vec<Arc<SceneMesh>>,
    properties: HashMap<ElementId, Vec<Property>>,
}

impl MemorySource {
    pub fn new(meshes: Vec<SceneMesh>) -> Self {
        Self {
            meshes: meshes.into_iter().map(Arc::new).collect(),
            properties: HashMap::new(),
        }
    }

    pub fn set_properties(&mut self, element: ElementId, properties: Vec<Property>) {
        self.properties.insert(element, properties);
    }

    fn boxes(&self) -> BTreeMap<ElementId, Aabb> {
        let mut out = BTreeMap::new();
        for m in &self.meshes {
            out.entry(m.element)
                .or_insert(Aabb::EMPTY)
                .union(&mesh_box(m));
        }
        out
    }

    fn part_info(&self) -> PartInfo {
        let mut bounds = Aabb::EMPTY;
        self.boxes().values().for_each(|b| bounds.union(b));
        let triangles: u64 = self.meshes.iter().map(|m| m.triangles.len() as u64).sum();
        let vertices: u64 = self.meshes.iter().map(|m| m.positions.len() as u64).sum();
        PartInfo {
            bounds,
            elements: self.boxes().len() as u32,
            triangles,
            vertices,
            bytes: (triangles + vertices) * std::mem::size_of::<[f32; 3]>() as u64,
            ..PartInfo::default()
        }
    }
}

impl SceneSource for MemorySource {
    fn info(&self) -> Result<SourceInfo, SourceError> {
        let p = self.part_info();
        Ok(SourceInfo {
            origin: [0.0; 3],
            bounds: p.bounds,
            elements: p.elements.into(),
        })
    }

    fn parts(&self) -> Result<Vec<PartInfo>, SourceError> {
        Ok(vec![self.part_info()])
    }

    fn load(
        &self,
        wants: &[Want],
        budget: &Budget,
        sink: &mut dyn FnMut(PartId, Result<Part, SourceError>),
    ) {
        for want in wants {
            let part = if want.cancel.is_cancelled() {
                Err(SourceError::Cancelled)
            } else if want.part != PartId(0) {
                Err(SourceError::NotFound)
            } else {
                let need = self.part_info().bytes;
                match budget.try_hold(need) {
                    Some(held) => Ok(Part {
                        meshes: self.meshes.clone(),
                        elements: self.boxes().into_iter().collect(),
                        held,
                        ..Part::default()
                    }),
                    None => Err(SourceError::OverBudget {
                        need,
                        free: budget.limit().saturating_sub(budget.used()),
                    }),
                }
            };
            sink(want.part, part);
        }
    }

    fn parts_of(&self, element: ElementId) -> Result<Vec<PartId>, SourceError> {
        Ok(if self.meshes.iter().any(|m| m.element == element) {
            vec![PartId(0)]
        } else {
            vec![]
        })
    }

    fn exact(&self, element: ElementId, cancel: &Cancel) -> Result<Vec<ExactMesh>, SourceError> {
        if cancel.is_cancelled() {
            return Err(SourceError::Cancelled);
        }
        let out: Vec<ExactMesh> = self
            .meshes
            .iter()
            .filter(|m| m.element == element)
            .map(|m| ExactMesh {
                positions: m.positions.iter().map(|p| p.map(f64::from)).collect(),
                triangles: m.triangles.clone(),
                edges: vec![],
            })
            .collect();
        if out.is_empty() {
            Err(SourceError::NotFound)
        } else {
            Ok(out)
        }
    }

    fn properties(
        &self,
        element: ElementId,
        cancel: &Cancel,
    ) -> Result<Vec<Property>, SourceError> {
        if cancel.is_cancelled() {
            return Err(SourceError::Cancelled);
        }
        Ok(self.properties.get(&element).cloned().unwrap_or_default())
    }
}
