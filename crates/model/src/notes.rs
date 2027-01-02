// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the operations noted for the status line, set aside around a step that may be taken back.

use crate::{FloorFollow, MepIssue, Model, Stayed};

/// Everything noted until now, see [`Model::notes_aside`].
#[derive(Default)]
pub struct Notes {
    follow: Vec<(i64, MepIssue)>,
    railings: Vec<i64>,
    left: Vec<(i64, Stayed)>,
    floor: FloorFollow,
    let_go: usize,
    groups: Vec<String>,
    copies: Vec<String>,
}

impl Model {
    /// Takes the notes made so far, so that those of the next step can be told from them.
    pub fn notes_aside(&mut self) -> Notes {
        Notes {
            follow: crate::take_follow_problems(),
            railings: crate::take_loose_railings(),
            left: crate::take_left_open(),
            floor: self.take_floor_follow(),
            let_go: self.take_let_go(),
            groups: self.take_loose_groups(),
            copies: self.take_loose_copies(),
        }
    }

    /// Puts `older` back; what was noted since stays behind it, or goes when its step was taken back.
    pub fn notes_back(&mut self, older: Notes, taken_back: bool) {
        let new = self.notes_aside();
        for n in [Some(older), (!taken_back).then_some(new)].into_iter().flatten() {
            crate::mep::note_problems(n.follow);
            crate::edge_host::note_loose(n.railings);
            crate::modify::note_left(&n.left);
            self.add_floor_follow(n.floor);
            self.let_go += n.let_go;
            self.loose_groups.extend(n.groups);
            self.loose_copies.extend(n.copies);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind of note: `k` tells one round of them from another.
    fn note(m: &mut Model, k: i64) {
        crate::mep::note_problems(vec![(k, MepIssue::NoFlow)]);
        crate::edge_host::note_loose(vec![k]);
        crate::modify::note_left(&[(k, Stayed::Curved)]);
        m.add_floor_follow(FloorFollow { moved: vec![k], ..Default::default() });
        m.let_go += 1;
        m.loose_groups.push(k.to_string());
        m.loose_copies.push(k.to_string());
    }

    #[test]
    fn only_the_notes_of_the_step_taken_back_are_dropped() {
        let mut m = Model::open(":memory:").unwrap();
        m.notes_aside();
        for (taken_back, want) in [(true, vec![1]), (false, vec![1, 2])] {
            note(&mut m, 1);
            let older = m.notes_aside();
            note(&mut m, 2);
            m.notes_back(older, taken_back);
            let n = m.notes_aside();
            let names: Vec<String> = want.iter().map(i64::to_string).collect();
            assert_eq!(n.follow.iter().map(|x| x.0).collect::<Vec<_>>(), want);
            assert_eq!(n.left.iter().map(|x| x.0).collect::<Vec<_>>(), want);
            assert_eq!((n.railings, n.floor.moved, n.let_go), (want.clone(), want.clone(), want.len()));
            assert_eq!((n.groups, n.copies), (names.clone(), names));
        }
    }
}
