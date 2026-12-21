// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Participant numbers. New elements are numbered in the blocks of their participant, so two copies
//! of a project must never number as one participant at the same time. A number stays
//! with its copy of the project, connected or not, until that copy says that every edit it made
//! was answered; only then another copy gets it.

use std::collections::BTreeMap;

/// Numbers handed out: `1..=LAST`; 0 stands for "none" (viewers).
pub const LAST: u16 = 1023;

struct Held {
    /// The saved copy of the project the edits are kept in.
    copy: String,
    /// The running program or browser tab that has it open.
    tab: String,
    /// Connection using the number now.
    conn: Option<usize>,
    /// Newest edit of this copy that was ordered or refused.
    answered: u64,
}

#[derive(Default)]
pub struct Slots {
    held: BTreeMap<u16, Held>,
}

impl Slots {
    /// The number of `copy` for connection `conn`; `None` when all are taken. The same copy open
    /// in a second tab counts as another participant.
    pub fn join(&mut self, copy: &str, tab: &str, conn: usize) -> Option<u16> {
        let find = |f: &dyn Fn(&Held) -> bool| self.held.iter().find(|(_, h)| h.copy == copy && f(h)).map(|(n, _)| *n);
        // the tab that had it first, then a number the copy left behind
        let n = find(&|h| h.tab == tab).or_else(|| find(&|h| h.conn.is_none()));
        if let Some(n) = n {
            let h = self.held.get_mut(&n)?;
            (h.tab, h.conn) = (tab.to_string(), Some(conn));
            return Some(n);
        }
        let n = (1..=LAST).find(|n| !self.held.contains_key(n))?;
        self.held.insert(n, Held { copy: copy.into(), tab: tab.into(), conn: Some(conn), answered: 0 });
        Some(n)
    }

    /// Edit `local` of the participant on `conn` was ordered or refused.
    pub fn answered(&mut self, conn: usize, local: u64) {
        if let Some(h) = self.held.values_mut().find(|h| h.conn == Some(conn)) {
            h.answered = h.answered.max(local);
        }
    }

    /// The participant is done and `last` is the newest edit it ever made: the number is free,
    /// unless an edit of it was not answered yet.
    pub fn done(&mut self, conn: usize, last: u64) -> bool {
        let n = self.held.iter().find(|(_, h)| h.conn == Some(conn) && last < u64::MAX && h.answered < u64::MAX).map(|(n, _)| *n);
        n.is_some_and(|n| self.held.remove(&n).is_some())
    }

    /// The connection ended; the number stays with the copy.
    pub fn left(&mut self, conn: usize) {
        for h in self.held.values_mut().filter(|h| h.conn == Some(conn)) {
            h.conn = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_stays_with_its_copy_until_every_edit_was_answered() {
        let mut s = Slots::default();
        let a = s.join("a", "t1", 1).unwrap();
        s.answered(1, 2);
        s.left(1);
        assert_ne!(s.join("b", "t9", 2), Some(a), "a dropped connection frees nothing");
        // opened again from its file, days later
        assert_eq!(s.join("a", "t2", 3), Some(a));
        assert!(!s.done(3, 5), "edits 3 to 5 were never answered");
        s.left(3);
        assert_ne!(s.join("c", "t10", 4), Some(a));
        assert_eq!(s.join("a", "t2", 5), Some(a));
        s.answered(5, 5);
        assert!(s.done(5, 5));
        assert_eq!(s.join("d", "t11", 6), Some(a), "everything answered: given to the next one");
    }

    #[test]
    fn two_tabs_of_one_copy_are_two_participants_and_a_reconnect_is_not() {
        let mut s = Slots::default();
        let one = s.join("p", "t1", 1).unwrap();
        let two = s.join("p", "t2", 2).unwrap();
        assert_ne!(one, two);
        // the first tab is back before the relay saw its old connection end
        assert_eq!(s.join("p", "t1", 3), Some(one));
        s.left(1);
        assert_eq!(s.join("p", "t3", 4), Some(3), "the old connection ending takes nothing from the new one");
        s.left(2);
        assert_eq!(s.join("p", "t2", 5), Some(two));
    }

    #[test]
    fn more_participants_than_numbers_over_the_life_of_a_project() {
        let mut s = Slots::default();
        for i in 0..5000usize {
            let n = s.join(&format!("copy {i}"), "t", i).unwrap();
            assert!((1..=LAST).contains(&n));
            s.answered(i, 1);
            assert!(s.done(i, 1));
        }
        for i in 0..usize::from(LAST) {
            assert!(s.join(&format!("away {i}"), "t", i).is_some());
            s.left(i);
        }
        assert_eq!(s.join("one more", "t", 9000), None, "refused rather than given twice");
        assert!(s.join("away 7", "t", 9001).is_some());
    }
}
