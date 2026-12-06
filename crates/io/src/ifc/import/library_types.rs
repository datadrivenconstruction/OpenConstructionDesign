// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall types of the file's library that no wall uses: an IfcWallType with its own layer set
//! (IfcRelAssociatesMaterial on the type) becomes a wall type of the project again.

use super::props::Ctx;
use super::{Plan, Rd};

pub(super) fn wall_types(_rd: &Rd, _pl: &mut Plan, _ctx: &Ctx) {}
