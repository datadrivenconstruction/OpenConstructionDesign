// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Probe only.
mod showcase;
include!("probe_common.rs");

#[test]
fn probe_built_parts_on_showcase_projects() {
    showcase::each(|p, m| {
        report(p.name, &m);
        Ok(())
    });
}
