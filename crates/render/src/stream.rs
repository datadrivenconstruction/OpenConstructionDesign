// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Progressive upload order. Background builds finish in any order; what reaches the GPU first
//! must be what covers most of the screen from the current camera (big and near first), within a
//! per-frame byte budget. The rest stays a placeholder box until its turn. Pure functions: the
//! renderer (`Chunks::pump`) and the tests below share them.

/// Index of the ready item to upload next: the largest screen size; equal sizes keep arrival
/// order. A NaN size counts as 0. `None` for an empty queue.
pub fn best_index(ranks: impl Iterator<Item = f32>) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, r) in ranks.enumerate() {
        let r = if r.is_nan() { 0.0 } else { r };
        if best.map_or(true, |(_, b)| r > b) {
            best = Some((i, r));
        }
    }
    best.map(|(i, _)| i)
}

/// Does an item of `bytes` go in this frame? The first item always does (progress every frame);
/// later ones only while the budget `left` holds.
pub fn fits(uploaded: u64, bytes: u64, left: u64) -> bool {
    uploaded == 0 || bytes <= left
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Item {
        id: usize,
        px: f32,
        bytes: u64,
    }

    /// `n` chunks: sizes on screen spread over 3 decades, 1..=4 MB each.
    fn model(n: usize) -> Vec<Item> {
        let mut s = 12345u64;
        let mut next = move || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) as u32
        };
        (0..n)
            .map(|id| Item {
                id,
                px: 1.0 + (next() % 100_000) as f32 / 100.0,
                bytes: (1 + next() % 4) as u64 * 1_000_000,
            })
            .collect()
    }

    /// Builds finish in a scrambled order, `per_frame` of them each frame; uploads follow the
    /// renderer's rule. Returns per-frame (uploaded ids, bytes) until everything is resident.
    fn run(items: &[Item], budget: u64, per_frame: usize, ordered: bool) -> Vec<(Vec<usize>, u64)> {
        let mut arrive: Vec<usize> = (0..items.len()).collect();
        arrive.sort_by_key(|i| (i * 7919) % items.len()); // scramble
        let mut incoming = arrive.into_iter();
        let mut ready: Vec<usize> = vec![];
        let (mut frames, mut done) = (vec![], 0);
        while done < items.len() {
            for _ in 0..per_frame {
                if let Some(i) = incoming.next() {
                    ready.push(i);
                }
            }
            let (mut ids, mut up) = (vec![], 0u64);
            loop {
                let ix = if ordered {
                    best_index(ready.iter().map(|&i| items[i].px))
                } else if ready.is_empty() {
                    None
                } else {
                    Some(0)
                };
                let Some(ix) = ix else { break };
                let b = items[ready[ix]].bytes;
                if !fits(up, b, budget.saturating_sub(up)) {
                    break;
                }
                let i = ready.remove(ix);
                ids.push(i);
                up += b;
                done += 1;
            }
            frames.push((ids, up));
            assert!(frames.len() < 10_000, "no progress");
        }
        frames
    }

    #[test]
    fn best_index_takes_largest_first_arrival_on_ties_and_survives_nan() {
        assert_eq!(best_index([1.0, 5.0, 5.0, 2.0].into_iter()), Some(1));
        assert_eq!(best_index([f32::NAN, 0.5].into_iter()), Some(1));
        assert_eq!(best_index([f32::NAN, f32::NAN].into_iter()), Some(0));
        assert_eq!(best_index(std::iter::empty()), None);
    }

    #[test]
    fn first_frame_shows_the_biggest_chunks_within_a_few_uploads() {
        let items = model(2000);
        let n_first = 8; // budget 8 MB / smallest chunk 1 MB
        let ordered = run(&items, 8_000_000, 2000, true);
        let fifo = run(&items, 8_000_000, 2000, false);
        assert!(ordered[0].0.len() <= n_first, "first frame took {}", ordered[0].0.len());
        // everything was ready: the first frame holds the largest on screen
        let mut by_px: Vec<usize> = (0..items.len()).collect();
        by_px.sort_by(|&a, &b| items[b].px.total_cmp(&items[a].px));
        assert_eq!(ordered[0].0[0], by_px[0]);
        // with builds finishing scrambled, ordering also beats arrival order on coverage
        let (o, f) = (run(&items, 8_000_000, 20, true), run(&items, 8_000_000, 20, false));
        let top = |v: &Vec<usize>| v.iter().map(|&i| items[i].px).fold(0.0, f32::max);
        assert!(top(&o[0].0) >= top(&f[0].0));
        assert!(fifo[0].0.len() <= n_first);
    }

    #[test]
    fn every_chunk_is_eventually_loaded_exactly_once_and_equals_the_non_streaming_set() {
        let items = model(500);
        let streamed = run(&items, 6_000_000, 7, true);
        let mut ids: Vec<usize> = streamed.iter().flat_map(|f| f.0.clone()).collect();
        ids.sort();
        assert_eq!(ids, (0..items.len()).collect::<Vec<_>>());
        let total: u64 = streamed.iter().map(|f| f.1).sum();
        assert_eq!(total, items.iter().map(|i| i.bytes).sum::<u64>());
        // one big frame (no streaming) ends with the same set
        let mut all: Vec<usize> = run(&items, u64::MAX, 500, false)[0].0.clone();
        all.sort();
        assert_eq!(all, ids);
    }

    #[test]
    fn per_frame_upload_stays_under_budget_except_one_oversize_first_item() {
        let items = model(500);
        let budget = 5_000_000;
        for (ids, bytes) in run(&items, budget, 9, true) {
            assert!(ids.len() <= 1 || bytes <= budget, "frame took {bytes} B in {} items", ids.len());
        }
        // an item above the budget alone still goes (progress), and alone
        let big = vec![Item { id: 0, px: 9.0, bytes: 50_000_000 }, Item { id: 1, px: 1.0, bytes: 1 }];
        let f = run(&big, 5_000_000, 2, true);
        assert_eq!(f[0].0, vec![big[0].id]);
        assert_eq!(f.len(), 2);
    }

    #[test]
    fn the_first_item_of_a_frame_always_fits_and_later_ones_obey_the_budget() {
        assert!(fits(0, 99, 0));
        assert!(!fits(1, 99, 98));
        assert!(fits(1, 98, 98));
    }
}
