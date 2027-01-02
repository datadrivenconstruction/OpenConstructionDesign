// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Forward replay of the journal: the stored envelopes of entries after a given seq are applied,
//! oldest first, onto another model that holds the same state as this one at that seq. Each
//! replayed entry keeps its actor, title and why. Replay stops at the first entry it cannot
//! repeat exactly (no stored envelope, or the target refuses it): skipping one would diverge.

use crate::{Error, Model};

/// Why a replay ended before the newest entry.
#[derive(Clone, Debug, PartialEq)]
pub enum ReplayStop {
    /// The entry was written without forward ops (an edit not yet on envelopes).
    NoSource { seq: i64, kind: String },
    /// The target model refused the entry's envelope; nothing of it was written.
    Rejected { seq: i64, reason: String },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JournalReplay {
    /// `(source seq, target seq)` per applied entry, oldest first.
    pub applied: Vec<(i64, i64)>,
    pub stop: Option<ReplayStop>,
}

impl Model {
    /// Seqs and kinds of the entries after `after`, oldest first.
    pub fn journal_after(&self, after: i64) -> Result<Vec<(i64, String)>, Error> {
        let mut st = self
            .db
            .prepare("SELECT seq, kind FROM op WHERE seq>?1 ORDER BY seq")?;
        let rows = st.query_map([after], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Applies this model's entries after `after` onto `into`, one journal entry (one undo step)
    /// per source entry.
    pub fn replay_into(&self, after: i64, into: &mut Model) -> Result<JournalReplay, Error> {
        self.replay_kept(after, into, &crate::access::Access::default())
    }

    /// [`Model::replay_into`] stopping at an entry that changes a kind `access` forbids.
    pub fn replay_kept(&self, after: i64, into: &mut Model, access: &crate::access::Access) -> Result<JournalReplay, Error> {
        let mut out = JournalReplay::default();
        for (seq, kind) in self.journal_after(after)? {
            let Some(env) = self.journal_src(seq)? else {
                out.stop = Some(ReplayStop::NoSource { seq, kind });
                break;
            };
            match into.apply_envelope_kept(access, &env, &mut |_, _| {}, |_, _| Ok(())) {
                Ok((r, ())) => out.applied.push((seq, r.journal_seq)),
                Err(e) => {
                    out.stop = Some(ReplayStop::Rejected { seq, reason: e.to_string() });
                    break;
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
