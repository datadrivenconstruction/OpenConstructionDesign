// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall types of the file's library that no wall uses: an IfcWallType with its own layer set
//! (IfcRelAssociatesMaterial on the type) becomes a wall type of the project again.

use std::collections::HashSet;

use super::props::Ctx;
use super::{layer_set, PType, Plan, Rd};

pub(super) fn wall_types(rd: &Rd, pl: &mut Plan, ctx: &Ctx) {
    let used: HashSet<u32> = ctx.typed.values().copied().collect();
    for (id, ty) in rd.f.iter() {
        if ty != "IFCWALLTYPE" || used.contains(&id) {
            continue;
        }
        let Some(name) = rd
            .f
            .get(id)
            .and_then(|e| Rd::arg(e, 2).as_str().map(|s| s.trim().to_string()))
            .filter(|n| !n.is_empty())
        else {
            continue;
        };
        if pl.types.iter().any(|t| t.name == name) {
            continue;
        }
        if let Ok((_, _, _, layers, roles)) = layer_set(rd, ctx.material, ctx.typed, id) {
            pl.types.push(PType { name, layers, roles });
            if let Some(g) = rd.f.get(id).and_then(|e| Rd::arg(e, 0).as_str().map(str::to_string)) {
                pl.type_guids.push((pl.types.len() - 1, g));
            }
        }
    }
}
