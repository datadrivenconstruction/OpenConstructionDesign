// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A source whose elements answer to the host's numbers instead of the stored ones.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ddc_render::{Inst, SceneMesh};

use crate::*;

/// `inner` with element `e` shown as `map[e]`, one of `gone` left out, any other as it is.
pub struct Renumbered {
    inner: Arc<dyn SceneSource>,
    map: HashMap<ElementId, ElementId>,
    back: HashMap<ElementId, ElementId>,
    gone: HashSet<ElementId>,
}

impl Renumbered {
    pub fn new(
        inner: Arc<dyn SceneSource>,
        map: HashMap<ElementId, ElementId>,
        gone: HashSet<ElementId>,
    ) -> Self {
        let back = map.iter().map(|(&a, &b)| (b, a)).collect();
        Self {
            inner,
            map,
            back,
            gone,
        }
    }

    fn number(&self, e: ElementId) -> Option<ElementId> {
        match self.map.get(&e) {
            Some(&n) => Some(n),
            None => (!self.gone.contains(&e)).then_some(e),
        }
    }

    fn part(&self, mut part: Part) -> Part {
        let cat = |i: usize| part.cats.get(i).copied().unwrap_or(0);
        let (mut meshes, mut cats) = (vec![], vec![]);
        for (i, m) in part.meshes.iter().enumerate() {
            if let Some(element) = self.number(m.element) {
                meshes.push(if element == m.element {
                    m.clone()
                } else {
                    Arc::new(SceneMesh {
                        element,
                        ..(**m).clone()
                    })
                });
                cats.push(cat(i));
            }
        }
        let mut instanced = vec![];
        for (g, group) in part.instanced.iter().enumerate() {
            let mut group = group.clone();
            let inst: Vec<Inst> = group
                .inst
                .iter()
                .filter_map(|i| {
                    let element = self.number(i.element)?;
                    Some(Inst { element, ..*i })
                })
                .collect();
            if !inst.is_empty() {
                cats.push(cat(part.meshes.len() + g));
                group.inst = Arc::new(inst);
                instanced.push(group);
            }
        }
        part.elements = part
            .elements
            .iter()
            .filter_map(|&(e, b)| Some((self.number(e)?, b)))
            .collect();
        (part.meshes, part.instanced, part.cats) = (meshes, instanced, cats);
        // a new content under the same stored one: the pager reloads it
        part.stamp = part.stamp.wrapping_add(1);
        part
    }
}

impl SceneSource for Renumbered {
    fn info(&self) -> Result<SourceInfo, SourceError> {
        self.inner.info()
    }

    fn parts(&self) -> Result<Vec<PartInfo>, SourceError> {
        let mut parts = self.inner.parts()?;
        parts
            .iter_mut()
            .for_each(|p| p.stamp = p.stamp.wrapping_add(1));
        Ok(parts)
    }

    fn load(
        &self,
        wants: &[Want],
        budget: &Budget,
        sink: &mut dyn FnMut(PartId, Result<Part, SourceError>),
    ) {
        self.inner.load(wants, budget, &mut |id, part| {
            sink(id, part.map(|p| self.part(p)))
        });
    }

    fn parts_of(&self, element: ElementId) -> Result<Vec<PartId>, SourceError> {
        match self.back.get(&element) {
            Some(&e) => self.inner.parts_of(e),
            // a number given away or left out stands for no stored element
            None if self.map.contains_key(&element) || self.gone.contains(&element) => Ok(vec![]),
            None => self.inner.parts_of(element),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_answer_in_the_new_numbers() {
        let tri = |element| SceneMesh {
            element,
            tag: 0,
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]],
        };
        let inner = Arc::new(MemorySource::new(vec![tri(1), tri(2), tri(3)]));
        let s = Renumbered::new(inner, HashMap::from([(1, 10)]), HashSet::from([3]));
        let wants: Vec<Want> = s
            .parts()
            .unwrap()
            .iter()
            .map(|p| Want {
                part: p.id,
                priority: 0.0,
                cancel: Cancel::new(),
            })
            .collect();
        let mut seen = vec![];
        s.load(&wants, &Budget::new(1 << 20), &mut |_, p| {
            seen.extend(p.unwrap().meshes.iter().map(|m| m.element));
        });
        seen.sort();
        assert_eq!(seen, [2, 10], "3 is left out, 2 stays");
        assert!(!s.parts_of(10).unwrap().is_empty());
        assert!(s.parts_of(1).unwrap().is_empty());
    }
}
