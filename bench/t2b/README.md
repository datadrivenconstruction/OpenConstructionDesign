# Text-to-BIM benchmark (t2b)

An open benchmark for "prompt in, building model out". 50 generic prompts in four groups:
20 buildings, 8 structural frames, 8 parametric families, 14 edits of an existing model. Written from scratch.

Every response is a list of calls to the editor's own tools (`ddc tool --batch`). The runner builds
the model and scores it from the saved project; nothing is judged by a model.

| Part | Weight | Measured with |
|---|---|---|
| Model validity | 20% | `ddc check`: no errors |
| Element counts | 25% | `quantities` by category, against the prompt (edits: relative to the base model) |
| Edit change | gate | `query_elements` boxes: shifted, copied, final positions; a miss scores the edit 0 |
| Areas, heights | 20% | floor and room area, top of the bounding box, level count, within stated tolerance |
| Clashes | 10% | `clash` between named categories, at most the allowed number |
| IFC export | 15% | `ddc open --export ifc4`, `tools/validate_ifc.py` with ifcopenshell (falls back to a structural check only when it is not installed; the page says which ran); storeys present |
| IDS | 10% | `check_ids` with `ids/*.ids`, share of passing specifications |

A part that a prompt does not specify is left out and the rest are re-weighted. A prompt "passes" when every
applicable check passes. Time (of the build) and tokens are reported, not scored. A failed build scores 0 with the reason.

## Offline (free, CI)

    cargo build -p ddc-cli
    python bench/t2b/run_bench.py --ddc target/debug/ddc --model reference
    python bench/t2b/render_leaderboard.py          # results/leaderboard.html, one static file

Cassettes in `cassettes/` hold the recorded responses (`{"responses": {"B01": {"calls": [...], "usage": null}}}`).
`reference` is hand-authored (the ceiling the scorer can award) and `truncated` stops after the first call; neither
is model output and the page labels them so. Rebuild suite and cassettes with `python bench/t2b/gen_suite.py`
(a test fails if the files drift from the generator). `python -m unittest discover -s bench/t2b` tests the harness
without a build.

## Live (paid, never run by CI)

Asks a real model through `ddc ai` with your own connection profile (`ddc ai-profile`) and scores the saved project the same way:

    T2B_LIVE=1 python bench/t2b/run_bench.py --ddc ddc --live --profile <file|id> --budget-usd 2 --label "<model name>" --yes-paid

The budget is per prompt (50 prompts). Tokens come from the run report. Live rows go into `results/` beside the offline
ones. A live run is scored directly and is not replayable; to add a model to the offline set, write its tool calls as a cassette.

## Real-editor numbers

`crates/cli/tests/t2b_bench.rs` replays both cassettes on the built `ddc`, installs ifcopenshell and requires it (reference at least 95%, truncated at most 50% and at most 10% on edits). Last measured (ddc 2.0.8, CI run 50740352576): reference 100% (50 of 50), truncated 3.9% (edits 0%). `sample/` holds those results and the page.

Edits are scored on the asked change in numbers (moved, copied, final positions, counts); an edit that misses it scores 0, so doing nothing earns nothing.

## Adding prompts

Add a builder in `gen_suite.py`: prompt text and spec are computed from the same numbers. Categories in a spec use the
editor's category keys (`floor` also counts `slab`). Passing is not proof of code compliance.
