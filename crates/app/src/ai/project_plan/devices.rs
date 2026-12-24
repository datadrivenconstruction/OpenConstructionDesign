// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The devices of a storey are planned as a list, and one device more moves all after it a slot
//! on. The record of each goes to the slot its device has now, so a device keeps its id, its
//! notes and its connections.

use super::*;
use std::collections::{HashMap, VecDeque};

/// A stored device: its slot in the storey, and what is known of it.
#[derive(Clone, Debug, Default)]
struct Was {
    slot: usize,
    /// Hash of its key; none when an earlier program stored none.
    name: Option<u64>,
    /// Its room and family; none when it was deleted by hand.
    place: Option<String>,
    gone: bool,
}

/// The slot of every stored device, and whether another device is planned there.
/// `new`: name and place of the planned ones by slot; `size`: slots of a storey.
fn slots_of(old: &[Was], new: &[(u64, String)], size: usize) -> Vec<(usize, bool)> {
    let mut to: Vec<Option<(usize, bool)>> = vec![None; old.len()];
    let mut taken = vec![false; size];
    let mut names: HashMap<u64, VecDeque<usize>> = HashMap::new();
    for (j, n) in new.iter().enumerate() {
        names.entry(n.0).or_default().push_back(j);
    }
    for (t, o) in to.iter_mut().zip(old) {
        if let Some(j) = o.name.and_then(|n| names.get_mut(&n)?.pop_front()) {
            *t = Some((j, false));
            taken[j] = true;
        }
    }
    // the same device in another type
    let mut places: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for (j, n) in new.iter().enumerate().filter(|(j, _)| !taken[*j]) {
        places.entry(&n.1).or_default().push_back(j);
    }
    for (t, o) in to.iter_mut().zip(old).filter(|(t, o)| t.is_none() && o.name.is_some()) {
        if let Some(j) = o.place.as_deref().and_then(|p| places.get_mut(p)?.pop_front()) {
            *t = Some((j, false));
            taken[j] = true;
        }
    }
    // the rest stay where they are, as another device of the plan or to be deleted
    for (t, o) in to.iter_mut().zip(old).filter(|(t, _)| t.is_none()) {
        if !taken[o.slot] && !(o.gone && o.name.is_some() && o.slot < new.len()) {
            *t = Some((o.slot, o.name.is_some() && o.slot < new.len()));
            taken[o.slot] = true;
        }
    }
    let (mut inner, mut outer) = (0, new.len());
    for (t, o) in to.iter_mut().zip(old).filter(|(t, _)| t.is_none()) {
        while inner < new.len() && taken[inner] {
            inner += 1;
        }
        if inner < new.len() && !o.gone {
            *t = Some((inner, true));
            taken[inner] = true;
            continue;
        }
        while outer < size && taken[outer] {
            outer += 1;
        }
        if outer < size {
            *t = Some((outer, false));
            taken[outer] = true;
        }
    }
    // a storey without a spare slot: only the mark of a device deleted by hand finds none
    to.into_iter().map(|t| t.unwrap_or((size, false))).collect()
}

/// The room of a device's key.
fn room_of(key: &str) -> &str {
    key.rsplit_once("/fx-").map_or(key, |k| k.0)
}

fn stored_as(m: &Model, slot: usize, r: &Rec) -> Result<Was, PlanError> {
    let sql = "SELECT f.name FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE c.id=?1";
    let family: Option<String> = m.sql().prepare_cached(sql)?.query_row([r.id], |x| x.get(0)).optional()?;
    let sql = "SELECT CAST(value AS TEXT) FROM prop WHERE kind='comp' AND ref=?1 AND key=?2";
    let key: Option<String> = m
        .sql()
        .prepare_cached(sql)?
        .query_row(rusqlite::params![r.id, ddc_model::KEY_PROP], |x| x.get::<_, Option<String>>(0))
        .optional()?
        .flatten();
    Ok(Was {
        slot,
        name: r.what.map(|w| w.class).or_else(|| key.as_deref().map(fnv)),
        gone: family.is_none(),
        place: key.zip(family).map(|(k, f)| format!("{}|{f}", room_of(&k))),
    })
}

/// Moves the stored records of the devices to their slots in the plan `p`. `keys`: see `key_map`.
pub(super) fn follow(m: &Model, sy: &mut Sync, p: &GProject, keys: &BTreeMap<u32, String>) -> Result<(), PlanError> {
    let size = slots::FIXTURES_PER_STOREY;
    for (k, s) in p.storeys.iter().enumerate() {
        let first = slots::fixture_base(slots::storey_block(k, p.basements.len()));
        let recs: Vec<(u32, Rec)> = sy.prev.recs.range(first..first + size).map(|(rel, r)| (*rel, r.clone())).collect();
        if recs.is_empty() || s.layout.fixtures.len() > size as usize {
            continue;
        }
        let new: Option<Vec<(u64, String)>> = (first..)
            .zip(&s.layout.fixtures)
            .map(|(rel, f)| keys.get(&rel).map(|k| (fnv(k), format!("{}|{}", room_of(k), f.family))))
            .collect();
        let Some(new) = new else { continue };
        let old = recs.iter().map(|(rel, r)| stored_as(m, (rel - first) as usize, r)).collect::<Result<Vec<_>, _>>()?;
        for (rel, _) in &recs {
            sy.prev.recs.remove(rel);
        }
        for ((_, r), (slot, other)) in recs.into_iter().zip(slots_of(&old, &new, size as usize)) {
            if other {
                sy.other.insert(r.id);
            }
            if slot < size as usize {
                sy.prev.recs.insert(first + slot as u32, r);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn was(slot: usize, name: u64, place: &str) -> Was {
        Was { slot, name: Some(name), place: Some(place.into()), gone: false }
    }

    fn plan(of: &[(u64, &str)]) -> Vec<(u64, String)> {
        of.iter().map(|n| (n.0, n.1.to_string())).collect()
    }

    #[test]
    fn a_device_more_moves_no_record_to_a_neighbour() {
        let old = [was(0, 1, "bed|lamp"), was(1, 2, "bed|air"), was(2, 3, "bath|air")];
        let new = plan(&[(1, "bed|lamp"), (9, "bed|desk"), (2, "bed|air"), (3, "bath|air")]);
        assert_eq!(slots_of(&old, &new, 8), [(0, false), (2, false), (3, false)]);
        // and one less
        let new = plan(&[(2, "bed|air"), (3, "bath|air")]);
        assert_eq!(slots_of(&old, &new, 8), [(2, false), (0, false), (1, false)]);
    }

    #[test]
    fn a_device_of_another_type_is_the_same_device() {
        let old = [was(0, 1, "bed|air"), was(1, 2, "bath|air")];
        let new = plan(&[(7, "bath|air"), (8, "bed|air")]);
        assert_eq!(slots_of(&old, &new, 8), [(1, false), (0, false)]);
    }

    #[test]
    fn a_device_the_plan_no_longer_has_becomes_another_one_and_says_so() {
        let old = [was(0, 1, "bed|lamp"), was(1, 2, "bed|air")];
        let new = plan(&[(2, "bed|air"), (9, "bath|air")]);
        assert_eq!(slots_of(&old, &new, 8), [(1, true), (0, false)]);
    }

    #[test]
    fn devices_without_names_stay_in_their_slots() {
        let old: Vec<Was> = (0..4).map(|slot| Was { slot, ..Was::default() }).collect();
        let new = plan(&[(1, "a"), (2, "b"), (3, "c")]);
        assert_eq!(slots_of(&old, &new, 8), [(0, false), (1, false), (2, false), (3, false)]);
    }

    #[test]
    fn a_device_deleted_by_hand_holds_its_own_place_and_no_other() {
        let gone = |slot, name| Was { slot, name: Some(name), place: None, gone: true };
        let old = [gone(0, 1), was(1, 2, "bed|air")];
        let new = plan(&[(9, "bed|desk"), (1, "bed|lamp"), (2, "bed|air")]);
        assert_eq!(slots_of(&old, &new, 8), [(1, false), (2, false)]);
        let new = plan(&[(9, "bed|desk"), (2, "bed|air")]);
        assert_eq!(slots_of(&old, &new, 8), [(2, false), (1, false)]);
    }
}
