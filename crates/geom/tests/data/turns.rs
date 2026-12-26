// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Two times compared fairly; the timing tests of several crates include this file by `#[path]`.

/// Best seconds of each side over `rounds` rounds, always all of them. `time(second)` measures
/// one side once; the side that goes first changes every round, so a machine that slows down
/// midway costs both the same. The times are printed when the test passes too.
pub fn best_in_turns(
    what: &str,
    names: [&str; 2],
    rounds: usize,
    mut time: impl FnMut(bool) -> f64,
) -> (f64, f64) {
    let mut took = [vec![], vec![]];
    for round in 0..rounds {
        for second in [round % 2 == 1, round % 2 == 0] {
            took[usize::from(second)].push(time(second));
        }
    }
    let best = |v: &[f64]| v.iter().copied().fold(f64::INFINITY, f64::min);
    let (a, b) = (best(&took[0]), best(&took[1]));
    let ms = |v: &[f64]| v.iter().map(|s| format!("{:.2}", s * 1e3)).collect::<Vec<_>>().join(" ");
    // not eprintln!: its text is dropped when the test passes
    let _ = std::io::Write::write_fmt(
        &mut std::io::stderr(),
        format_args!(
            "TURNS {what}: {} best {:.2} ms [{}], {} best {:.2} ms [{}], second to first {:.3}\n",
            names[0], a * 1e3, ms(&took[0]), names[1], b * 1e3, ms(&took[1]), b / a
        ),
    );
    (a, b)
}
