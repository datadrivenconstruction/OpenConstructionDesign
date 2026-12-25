#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Makes crates/geom/src/top.rs print one line per fitted wall body (APPLY) and per exact cut (CUT):
nanoseconds and a hash of the input, so repeated work shows as equal hashes."""
import sys

p = sys.argv[1]
s = open(p, encoding="utf-8").read()
for old, new in (("\nfn cut_above(", "\nfn cut_above_inner("), ("\npub fn apply(", "\nfn apply_inner(")):
    assert s.count(old) == 1, old
    s = s.replace(old, new)
s += """
fn told(what: &str, key: Vec<u64>, t: std::time::Instant) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let ns = t.elapsed().as_nanos();
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    eprintln!("{what} {ns} {:x}", h.finish());
}

pub fn apply(mesh: &mut Mesh, a: V2, dir: V2, base: f64, height: f64, top: &[(f64, f64)]) {
    let key = memo_key(mesh, a, dir, base, height, top);
    let t = std::time::Instant::now();
    apply_inner(mesh, a, dir, base, height, top);
    told("APPLY", key, t);
}

#[allow(clippy::too_many_arguments)]
fn cut_above(mesh: &mut Mesh, top_v: &[bool], a: V2, dir: V2, base: f64, height: f64, top: &[(f64, f64)], cuts: &[f64], eps: f64) -> bool {
    let key = memo_key(mesh, a, dir, base, height, top);
    let t = std::time::Instant::now();
    let done = cut_above_inner(mesh, top_v, a, dir, base, height, top, cuts, eps);
    told("CUT", key, t);
    done
}
"""
open(p, "w", encoding="utf-8", newline="\n").write(s)
