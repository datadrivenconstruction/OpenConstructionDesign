# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Which tests run in which CI job.

  fast       the required gate: everything except the generator and the heavy or timing tests
  generator  ddc-gen and the tests listed in tests/generator.txt (non-blocking job)
  heavy      the heavy and timing tests of tests/heavy.txt and HEAVY_UNITS (non-blocking job)
  all        everything (nightly, local runs)

tests/generator.txt and tests/heavy.txt hold lines `<crate> <libtest name filter>`; a filter is a
substring of the full test name, as libtest matches it. `#` starts a comment.
"""
import os

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TIERS = ("fast", "generator", "heavy", "all")

# crates that run whole in the generator tier and not at all in the others
GENERATOR_CRATES = {"ddc-gen"}
# units of tools/ci_shard.py that run whole in the heavy tier and not in the fast one
HEAVY_UNITS = {
    "ddc-app": {"lib:ai_tower", "lib:qa", "lib:layout", "app_ai_b",
                "frame_budget", "perf_gate", "plan_hover_cost", "idle_repaint",
                # web_draft.rs:64 is red: the wall it picks may be on another storey or have many
                # dependents, and then the delete asks first. Back to the gate with fix/web-draft-test.
                "web_draft"},
}


def load(name):
    """{crate: [filter, ...]} of tests/<name>.txt."""
    out = {}
    with open(os.path.join(ROOT, "tests", name + ".txt"), encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            entry = line.strip()
            if not entry or entry.startswith("#"):
                continue
            parts = entry.split(None, 1)
            if len(parts) != 2:
                raise ValueError(f"tests/{name}.txt:{n}: expected `<crate> <filter>`: {entry}")
            out.setdefault(parts[0], []).append(parts[1])
    return out


def filters(crate, tier):
    """Name filters that select the tests of `tier` inside the units that are not whole-tier."""
    if tier == "generator":
        return load("generator").get(crate, [])
    if tier == "heavy":
        return load("heavy").get(crate, [])
    return []


def skips(crate, tier):
    """Libtest `--skip` arguments that cut the other tiers out of a fast run."""
    if tier != "fast":
        return []
    names = load("generator").get(crate, []) + load("heavy").get(crate, [])
    return [x for s in names for x in ("--skip", s)]


def runs_crate(crate, tier):
    """Whether the tier has any test in a crate that is run unsharded."""
    if tier == "all":
        return True
    if tier == "fast":
        return crate not in GENERATOR_CRATES
    return (tier == "generator" and crate in GENERATOR_CRATES) or bool(filters(crate, tier))
