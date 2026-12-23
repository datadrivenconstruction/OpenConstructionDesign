// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Work in fixed pieces on any number of threads: the pieces never depend on the thread count,
//! so neither do the results.

/// `f(0..n)` in order of the index.
pub fn map<T: Send>(threads: usize, n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = if cfg!(target_arch = "wasm32") { 1 } else { threads.min(n) };
    if threads < 2 {
        return (0..n).map(f).collect();
    }
    let f = &f;
    let mut parts: Vec<std::vec::IntoIter<T>> = std::thread::scope(|s| {
        let run: Vec<_> = (0..threads)
            .map(|t| s.spawn(move || (t..n).step_by(threads).map(f).collect::<Vec<T>>()))
            .collect();
        run.into_iter()
            .map(|h| match h.join() {
                Ok(v) => v.into_iter(),
                Err(e) => std::panic::resume_unwind(e),
            })
            .collect()
    });
    (0..n).filter_map(|i| parts[i % threads].next()).collect()
}

/// Cuts `y` at `cuts` (first 0, last its length) and lets `f(piece number, piece)` fill each part.
pub fn fill(threads: usize, y: &mut [f64], cuts: &[usize], f: impl Fn(usize, &mut [f64]) + Sync) {
    let mut parts = Vec::with_capacity(cuts.len());
    let mut rest = y;
    for (i, w) in cuts.windows(2).enumerate() {
        let (a, b) = std::mem::take(&mut rest).split_at_mut(w[1] - w[0]);
        parts.push((i, a));
        rest = b;
    }
    let threads = if cfg!(target_arch = "wasm32") { 1 } else { threads.min(parts.len()) };
    if threads < 2 {
        parts.into_iter().for_each(|(i, a)| f(i, a));
        return;
    }
    let mut lots: Vec<Vec<(usize, &mut [f64])>> = (0..threads).map(|_| vec![]).collect();
    for (i, a) in parts {
        lots[i % threads].push((i, a));
    }
    let f = &f;
    std::thread::scope(|s| {
        for lot in lots {
            s.spawn(move || lot.into_iter().for_each(|(i, a)| f(i, a)));
        }
    });
}
