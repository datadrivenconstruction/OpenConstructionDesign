// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `meta.min_reader` in undo comparisons, shared by the random tests of the model and the editor.
//! `Model::update_dim` is the operation that raises it (58 -> 64: a dimension edited by hand), and
//! undo leaves it raised because redo can put the edit back. Nothing else may outlive an undo.

use ddc_model::Model;

/// The row of `meta` that a comparison leaves out, in the `{:?}` cells the dumps use.
pub fn is_claim_row(table: &str, row: &str) -> bool {
    table == "meta" && row.starts_with("Text(\"min_reader\")")
}

/// Follows the claim from step to step.
pub struct ReaderClaim(i64);

impl ReaderClaim {
    pub fn of(m: &Model) -> Self {
        Self(read(m))
    }

    /// It never falls, never passes this program's format, and rises only by a dimension edit.
    pub fn step(&mut self, m: &Model, dim_edit: bool, ctx: &str) {
        let (was, now) = (self.0, read(m));
        assert!(
            now == was || (dim_edit && now > was && now <= ddc_model::SCHEMA_VERSION),
            "{ctx}: min_reader {was} -> {now}"
        );
        self.0 = now;
    }
}

fn read(m: &Model) -> i64 {
    m.sql()
        .query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key='min_reader'", [], |r| r.get(0))
        .unwrap()
}
