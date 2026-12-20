// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The model's clock for journal times (`op.ts`), as the SQL function `ddc_now(seq)`.
//! `System`: unix milliseconds now. `Fixed`: `FIXED_EPOCH_MS + seq` seconds, so two builds of the
//! same edits, or an undo and redo, write the same rows. In-memory models (tests, scratch copies,
//! CLI builds) start Fixed, file models System; `DDC_CLOCK=fixed|system` overrides both.

use rusqlite::functions::FunctionFlags;
use rusqlite::Connection;

use crate::{Error, Model};

/// 2026-01-01T00:00:00Z.
pub const FIXED_EPOCH_MS: i64 = 1_767_225_600_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    System,
    Fixed,
}

impl Clock {
    /// The clock a model opened on `path` (`None` = in memory) starts with.
    pub fn default_for(path: Option<&str>) -> Clock {
        match std::env::var("DDC_CLOCK").ok().as_deref() {
            Some("fixed") => return Clock::Fixed,
            Some("system") => return Clock::System,
            _ => {}
        }
        if path.is_none() && !cfg!(target_arch = "wasm32") {
            Clock::Fixed
        } else {
            Clock::System
        }
    }

    pub fn at(self, seq: i64) -> i64 {
        match self {
            Clock::Fixed => FIXED_EPOCH_MS + seq.max(0) * 1000,
            Clock::System => crate::journal::now_ms(),
        }
    }
}

pub(crate) fn install(db: &Connection, c: Clock) -> Result<(), Error> {
    db.create_scalar_function("ddc_now", 1, FunctionFlags::SQLITE_UTF8, move |ctx| {
        Ok(c.at(ctx.get::<Option<i64>>(0)?.unwrap_or(0)))
    })?;
    Ok(())
}

/// SQL for the seq the next `op` row takes (INTEGER PRIMARY KEY: max + 1).
pub(crate) const NEXT_SEQ: &str = "(SELECT coalesce(max(seq),0)+1 FROM op)";

impl Model {
    /// Switches the journal clock; the app's live model keeps `System`.
    pub fn set_clock(&self, c: Clock) -> Result<(), Error> {
        install(&self.db, c)
    }
}
