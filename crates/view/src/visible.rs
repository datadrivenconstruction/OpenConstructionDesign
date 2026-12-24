// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What is left of a scene when elements are hidden. Meshes stay the same `Arc`s, so nothing is
//! copied and chunks and indices recognise them.

use std::sync::Arc;

use ddc_render::{Aabb, Inst, Instanced, Scene, SceneMesh};

/// The shown meshes with their numbers in `base` and their boxes.
pub fn meshes<'a>(
    base: &'a Scene,
    shown: impl Fn(u32) -> bool + 'a,
) -> impl Iterator<Item = (usize, &'a Arc<SceneMesh>, Aabb)> + 'a {
    base.meshes
        .iter()
        .zip(base.boxes())
        .enumerate()
        .filter(move |(_, (m, _))| shown(m.element))
        .map(|(i, (m, b))| (i, m, *b))
}

/// The group without hidden placements; the same list if all are shown, `None` if none is.
pub fn group(group: &Instanced, shown: impl Fn(u32) -> bool) -> Option<Instanced> {
    let keep: Vec<Inst> = group
        .inst
        .iter()
        .filter(|i| shown(i.element))
        .copied()
        .collect();
    if keep.is_empty() {
        return None;
    }
    Some(if keep.len() == group.inst.len() {
        group.clone()
    } else {
        Instanced {
            inst: Arc::new(keep),
            ..group.clone()
        }
    })
}
