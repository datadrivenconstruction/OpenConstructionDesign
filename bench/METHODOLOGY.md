# Benchmark methodology and honesty protocol

Status: draft 0.1 for the measurement part. The harness (`fix/bench-phase0`) and the task files
(`fix/bench-tasks`) are owned elsewhere; this file fixes what they must measure and how results
are reported. Code: `bench/ocd_bench/` (recorder, statistics), tests: `bench/ocd_bench/tests/`.

## 1. Declaration of interest

We build the editor that is tested, its tool catalogue, its system prompt, its checks and this
benchmark. That is a conflict of interest and it shapes what the numbers mean:

- The benchmark measures a pair, "model + our editor's tools". It does not measure a model alone.
  Fixing a tool can raise every model's score; results are comparable only inside one editor
  commit and one task-set version.
- We tune our prompts and tools only against the open part of the task set (section 6).
- A refusal caused by a missing tool feature is our failure, not the model's. It is reported
  separately (section 3) and never hidden in the model's column.
- We publish failures, crashes and budget stops with the same prominence as successes.
- The numbers on the site are rendered from the result files and from nothing else. If the site and
  the repository disagree, the repository is right.

## 2. What is measured, per run

One run is one (task, model or product, repeat). The recorder writes one JSON record per run
(schema `bench/ocd_bench/recorder.py`, `SCHEMA = 1`); all numbers below come from the harness
clock and the provider's usage counters, not from the model's own statements.

| Group | Fields | Source |
|---|---|---|
| Outcome | `status` pass / fail / crash / timeout / budget / not_run; oracles passed / total | oracles read the saved model, never the model's words |
| Tokens | input (cached part included), output, cache read, cache write, fresh input | provider usage per request; same fields as `ddc_ai::provider::Usage` |
| Cost | USD with `basis`: `server_charged` (the amount the provider reports), `price_table` or `unpriced` | price table below |
| Time | total wall clock, model latency, tool time, other (harness, waiting); `other = total - model - tool`, never negative | monotonic clock around each model request and each tool call |
| Calls | model requests, tool calls | counted by the loop |
| Rejections | tool calls rejected, split into `model` / `tool` / `unclassified`, plus counts by refusal code | refusal code from the tool spine, default split in `recorder.py` |
| Retries | repeated requests after transport or server errors, by kind | counted, not hidden; some providers bill them |
| Environment | OS, CPU, cores, RAM, Python, harness version, editor commit, task-set version, exact model id, provider, request parameters | pinned at run start; a record without them is refused |
| Integrity | `flags`, `sha256` | section 8 |

Rules that keep the numbers honest:

- Cost: the server-charged amount is the bill when the provider reports one; the price table is
  the cross-check and the fallback. A difference over 5 % is written into the record. No price
  and no charged amount means `cost.usd = null` and `unpriced = true`: a model is never shown
  as free because a price is missing. A total over runs is null as soon as one run is unpriced.
  Zero cost with output tokens is invalid unless the model is declared self-hosted.
- Price table (`bench/ocd_bench/prices.json`): per model, per million tokens, with
  `effective_from`, `source_url` and `retrieved` date. A run is priced with the entry in force on
  the run date. The table is versioned; the version is stored in every record. It ships empty:
  an entry is added only with a page we read, on the day we read it.
- Cached tokens are part of input tokens. They are priced at the entry's cache prices, or, if the
  entry has none, at the editor's published multiples (0.1 read, 1.25 write) and the record says
  `derived_cache_price`.
- Time: model latency and tool time are measured around the calls and added; if their sum exceeds
  the wall clock the run is flagged `time_overlap` and keeps both numbers. Time depends on
  provider load and region, so it is reported with the date and is a weak comparison.
- Rejection cause is a default split by refusal code (`MODEL_FAULT`, `TOOL_FAULT`); codes not in
  either list are `unclassified` and are reported as such. A reviewer audit of a sample of
  rejections per release (text read by a person) is published next to the table, because the
  split by code is a heuristic. The 03.12 audit found most rejections were "tool cannot do this";
  that is exactly why the split exists.
- Legacy rows of `bench/uq_ledger.jsonl` can be converted (`from_uq_ledger_scenario`), but they
  have no time split, no refusal causes and a masked model name; they carry the flag
  `legacy_no_time_split` and are not mixed into the new table.

## 3. Statistics

Unit of analysis is the task. Everything is computed in `bench/ocd_bench/stats.py` with a fixed
seed, standard library only.

- n: every task is run the same announced number of times per model (at least 3). All runs are
  published. Picking the best of n is forbidden; a record set with a missing repeat is invalid.
- Headline numbers: "solved" (all oracles of a task pass; mean over tasks of the per-task share
  of passing runs) and "checks passed" (share of oracles passed). Cost, time, tokens, calls and
  rejections stand beside them. There is no weighted composite score.
- Denominator: crash, timeout and budget stop count as failed runs. Only `not_run` (the harness
  never started the case) is left out, and it is reported with its count.
- Intervals: 95 % percentile cluster bootstrap, 4000 resamples, seed 20261204: resample tasks,
  then runs inside each drawn task. Intervals are shown next to every rate.
- Reliability, pass^k: the chance that k runs of a task all pass, estimated without replacement
  as C(c,k)/C(n,k) from c passes in n runs, averaged over tasks. Tasks with fewer than k runs are
  left out and their count is shown. A model with the same solved rate but a falling pass^k is
  unreliable; both are shown. "Solved in every run" is shown as a column.
- Cost per solved task: all money spent on all runs, failed ones included, divided by the runs
  that passed; with an interval. Null when nothing passed or a run is unpriced.
- Comparing two entries: paired bootstrap of the difference on the tasks both ran. If the
  interval contains zero the table says "no distinguishable difference"; we never name a winner
  on overlapping evidence. With 20 tasks one task is 5 points; small gaps are noise.
- Quality against cost: `svg_pareto` draws solved rate (with its interval) against cost per
  solved task on a log axis; the dashed line is the non-dominated set. A model without a price
  is listed under the chart, not placed on it.

## 4. Known limits

- The result is about model plus our tools plus our prompt, on our task set.
- Oracles are numeric ranges and structural checks. A plan can pass them and still be poor
  architecture. Beauty, comfort and engineering safety are not measured. No model judge and no
  human vote is part of the main score; a human pairwise track, if added, is a separate tab.
- A model's output is not reproducible: providers do not promise equal answers to equal
  requests. Re-scoring a recorded run is exactly reproducible; re-running the model is not.
- Wall time and prices change; each record carries its date.
- Rejection causes are a heuristic split (section 2).
- The task set is small at first; intervals are wide and are shown.
- Hardware matters for tool time only; it is pinned, not normalised.
- Unproven at the time of writing: a full "record, then replay without network" path on a live
  run, and running the harness without a window on Linux.

## 5. Failures and crashes

Every run of an announced batch ends in a record. A crashed process, a provider outage past the
retry limit, a timeout or a spent budget produces a record with that status and counts as a
failed run. A batch with unexplained missing records is not published as a result; it is
published as an incident with the count of runs lost. A bug in a task or an oracle is logged in
`bench/KNOWN_ISSUES.md` with date and status; corrected scores are published only under a new
task-set version, and old results stay online, marked superseded. Nothing is rescored silently.

## 6. Contamination, held-out part, rotation

- Task files carry a canary string asking that they are not used for training.
- About 30 % of tasks are held out: same templates with other numbers, plus tasks of their own.
  The repository contains only their SHA-256. Each season the previous held-out part is
  published in full and a new one is drawn.
- The table shows the score on the open part and on the held-out part side by side. A large gap
  is read as overfitting to the open part.
- Tasks are numeric templates; a fresh variant is made by changing the numbers, and the oracles
  follow. A task enters only with a reference solution that scores 100 %, an empty answer that
  scores 0, and a plausible wrong answer that fails.
- Held-out tasks are sent to the model providers when run; they are treated as semi-private.
- No tuning of prompts or tools on the held-out part. Violations are reported in the changelog.

## 7. Reproducing, submitting

Reproducing a number: check out the editor commit and task-set version named in the record,
install nothing else, and run the harness replay on the published run record:
it re-scores the saved model with the same oracles, without network and without keys, and the
score must match the file. `python -m ocd_bench verify <files>` re-checks hashes and internal
consistency; `python -m ocd_bench summary <files>` reproduces every table number.

Running the model again costs money; the table says what a run cost so that it can be budgeted.

Submitting: open a pull request with the run records (`.jsonl`), the saved models and the full
step logs. The free check re-hashes, re-validates and re-scores. A passing submission is shown
as "community, recomputed". "Official" is reserved for runs made by our own workflow with a
build attestation. Recomputation proves the score follows from the record; it does not prove the
record was made by the named model. That is stated on the page.

## 8. Result files, hashes, signatures

- One JSON object per line; `sha256` is the digest of the canonical form (sorted keys, no
  spaces, UTF-8) of the record without that field. Any edit of any number breaks it.
- A batch directory has a manifest of file digests. For official runs the manifest is covered by
  GitHub artifact attestations (signed provenance of the workflow that made it). The hash alone
  detects accidents and tampering after the fact; it does not prove who made the file.
- Records are append-only. A correction is a new batch that names the one it replaces.

## 9. Comparing other products

Two tracks, never merged in one ranking:

- Track "editor-model": our editor, one prompt, one tool catalogue, only the model changes.
- Track "external-agent": any other product or agent, run as a black box.

Neutral interface. For each task the harness gives the product a bundle in a folder and takes
back a folder; nothing else.

| Direction | File | Content |
|---|---|---|
| in | `task.md` | the task text, English, exactly as the editor receives it |
| in | `start.ifc` (when the task starts from a model) | IFC4 |
| in | `limits.json` | wall seconds, USD cap, token cap, norm-pack name |
| out | `result.ifc` | the produced building, IFC4 (IFC2x3 optional) |
| out | `run.log.jsonl` | one event per line: time, kind (model request, tool or UI action, error), short text |
| out | `usage.json` | tokens in/out/cached and USD, with `provenance` per field |
| out | `meta.json` | product name and version, configuration, model name if known |

Scoring uses only `result.ifc`, read back by our checkers (counts, quantities, classes, rule
checks, independent IFC validation). The same oracles score our editor's own export, so the
comparison between tracks is on the IFC-visible subset only. Oracles that read editor internals
(undo steps, journal rows, claim checks against the native model) do not apply to other products
and are dropped for the cross-track comparison.

What can be compared: the share of tasks solved on the IFC subset, with intervals; cost, if it is
measured the same way; total wall time; pass^k.

What cannot be compared, and is marked n/a rather than guessed:

- the rejection split, tool-call counts and model/tool time split (only our editor exposes them);
- tokens and cost reported by the product itself: shown with the label "self-reported" unless
  the run went through a metering gateway that the harness controls, then "metered";
- products that need a person at the screen: allowed only as an "assisted" entry with human time
  recorded and shown separately, never in the automatic ranking;
- the model alone: a product bundles a model, prompt and tools, and the entry is the bundle.

Fairness rules: same task text and limits for all; the vendor may set a documented
configuration once, before seeing the open tasks' scores; the same number of runs; failures and
crashes of their product are reported as ours are; they may comment on and correct their entry,
and corrections that change a score require a rerun. We state that we are a competitor.

## 10. Task set 2: why these tasks, and coverage

Task set version 2 has 40 tasks (was 90). The other 50 are kept unchanged in `bench/tasks_archive/` (the loader reads only `bench/tasks/`). Every project is international: no task is tied to a country except `OP05_accessible_door_norm`, which exists to test reading a national norm (norm pack `se`). Each task carries `units = ["metric", "imperial"]` and an `imperial_say` text: the same project is run in either unit system, it is not a second task, and the checks are unit-independent. Building types: single-family house, apartment block, small office, school, clinic, warehouse, plus shop and cafe floor finishes, kitchens, bathrooms, stairs, roofs, HVAC, plumbing, electrical, lift. Country, norm-pack and `Project location` wording was removed from every other task; the norm check (`norm_pack`) remains in `OP05` only.

### Why these

| Task | Reason |
|---|---|
| ED01_move_sofa | Moving one piece of furniture is the most common edit; tests that nothing else changes. |
| ED09_slab_thickness_level | Changing slab and storey height tests parameter edits that ripple through levels. |
| ED10_add_level | Adding a storey on top of an existing building is a daily real-world request. |
| ED12_distribute_evenly | Distributing items evenly is a typical layout fix in any room. |
| ED13_roof_pitch | Roof pitch change on a house: the most common roof edit, in degrees or ratio. |
| ED15_ambiguous_ask | An ambiguous request: the right move is to ask or act safely, worldwide. |
| FU01_bed_against_wall | A bed against a wall with clearances: every bedroom everywhere. |
| FU03_dining_table_chairs | Dining table with six chairs: the standard repeated-pattern layout. |
| FU05_kitchen_run | A kitchen run along a wall: universal kitchen fit-out. |
| IN01_rooms_names_finishes | Naming rooms and setting floor finishes: the first interiors step of any flat. |
| IN02_suspended_ceiling | A suspended ceiling with grid: standard in offices and shops on every continent. |
| MP01_bathroom_fixtures | Bathroom fixture layout: universal plumbing basics. |
| MP02_kitchen_appliances | Kitchen sink and appliance connections: domestic plumbing and gas/electric basics. |
| MP03_office_supply_duct | Supply air duct to diffusers: basic HVAC in any office. |
| MP04_rooftop_unit | Roof-top unit with duct drop: retail, warehouse and clinic HVAC. |
| MP05_radiator_loop | Heating loop to radiators: closed pipework, temperate climates. |
| MP06_stacked_bathrooms | Stacked wet rooms with risers: every apartment building. |
| MP07_electrical_flat | Sockets, lights and a board in a flat: electrical basics. |
| MP09_passenger_lift | A passenger lift in a five-storey building: standard in apartments and offices. |
| MP11_pump_room | Pump room with headers and valves: plant rooms of any larger building. |
| OP05_accessible_door_norm | Accessible door: the one task that reads a national norm, by design. |
| OP06_glazed_door_alignment | Glazed sliding door and aligned window heads: shopfronts and patio doors. |
| OP08_flat_doors_windows | Doors and windows for a given flat plan: the most common openings job. |
| RP01_wall_gap | A gap between two walls: the commonest drawing defect. |
| RP05_floating_columns | Columns not reaching their supports: structural load path. |
| RP08_duct_beam_clash | A duct clashing with a beam: the classic coordination clash. |
| RP09_furniture_collisions | Furniture collisions and items through walls: layout sanity. |
| ST03_slab_on_ground | A ground slab: the base of every building. |
| ST05_beam_grid | Beams on a column grid: concrete and steel frames. |
| ST08_straight_stair | A straight stair between two levels: the basic vertical connection. |
| ST10_gable_roof | Gable roof: the most widespread pitched roof. |
| ST14_rc_frame_3storey | Reinforced concrete frame, three storeys: the dominant mid-rise structure worldwide. |
| ST15_core_flat_slab | Core and flat slab tower: high-rise and apartment structure. |
| WH01_small_house | One-storey house of about 80 m2 (860 sq ft): the entry-level whole project. |
| WH02_two_storey_house | Two-storey family house: the most common single-family building. |
| WH04_apartment_block | Apartment block, four storeys, eight flats: dense housing. |
| WH05_office_building | Three-storey office building: small commercial. |
| WH06_primary_school | Primary school with twelve classrooms: school classroom wing. |
| WH07_steel_warehouse | Steel warehouse with dock doors: logistics and light industry. |
| WH09_medical_clinic | Single-storey clinic: health care. |

### Coverage: task by element family

`x` = the family is built, edited or repaired in the task (derived from the task text and its start model).

| Task | wall | door | window | slab/floor | column | beam | foundation | stair | roof | room | furniture | fixtures | pipe/plumbing | duct/HVAC | electrical | lift | finish |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ED01 |  |  |  |  |  |  |  |  |  |  | x |  |  |  |  |  |  |
| ED09 |  |  |  | x |  |  |  |  |  |  |  |  |  |  |  |  |  |
| ED10 | x |  |  |  |  |  |  | x |  |  |  |  |  |  |  |  |  |
| ED12 | x |  |  |  |  |  |  |  |  | x | x |  |  |  |  |  |  |
| ED13 |  |  |  |  |  |  |  |  | x |  |  |  |  |  |  |  |  |
| ED15 |  |  |  |  |  |  |  |  |  | x | x |  |  |  |  |  |  |
| FU01 | x |  |  |  |  |  |  |  |  |  | x |  |  |  |  |  |  |
| FU03 |  |  |  |  |  |  |  |  |  | x | x |  |  |  |  |  |  |
| FU05 | x |  |  |  |  |  |  |  |  |  | x | x |  |  |  |  |  |
| IN01 |  |  |  |  |  |  |  |  |  | x |  | x |  |  |  |  | x |
| IN02 | x |  |  |  |  |  |  |  |  | x |  |  |  |  |  |  | x |
| MP01 | x | x |  |  |  |  |  |  |  |  |  | x |  |  |  |  |  |
| MP02 | x |  |  |  |  |  |  |  |  |  |  | x | x |  |  |  |  |
| MP03 | x |  |  |  |  |  |  |  |  | x |  |  |  | x |  |  | x |
| MP04 |  |  |  |  |  |  |  |  | x | x |  |  |  | x |  |  |  |
| MP05 |  |  | x |  |  |  |  |  |  | x |  |  | x |  |  |  |  |
| MP06 |  |  |  |  |  |  |  |  |  | x |  | x | x |  |  |  |  |
| MP07 |  | x |  |  |  |  |  |  |  | x | x |  |  |  | x |  | x |
| MP09 |  | x |  |  |  |  |  |  |  | x |  |  |  |  |  | x |  |
| MP11 |  |  |  |  |  |  |  |  |  | x |  |  | x |  |  |  |  |
| OP05 |  | x |  |  |  |  |  |  |  | x |  |  |  |  |  |  |  |
| OP06 | x | x | x |  |  |  |  |  |  |  |  |  |  |  |  |  |  |
| OP08 | x | x | x |  |  |  |  |  |  | x | x | x |  |  |  |  |  |
| RP01 | x |  |  |  |  |  |  |  |  | x |  |  |  |  |  |  |  |
| RP05 |  |  |  | x | x | x |  |  |  |  |  |  |  |  |  |  |  |
| RP08 |  |  |  |  | x | x |  |  |  |  |  |  | x | x |  |  |  |
| RP09 | x | x |  |  |  |  |  |  |  | x | x |  |  |  |  |  |  |
| ST03 |  |  |  | x |  |  | x |  |  |  |  |  |  |  |  |  |  |
| ST05 |  |  |  |  | x | x |  |  |  |  |  |  |  |  |  |  |  |
| ST08 |  |  |  | x |  |  |  | x |  |  |  |  | x |  | x |  |  |
| ST10 | x |  |  |  |  |  |  |  | x |  |  |  |  |  |  |  |  |
| ST14 |  |  |  | x | x |  | x | x | x | x |  |  |  |  |  |  |  |
| ST15 | x |  |  | x | x |  |  | x |  | x |  |  |  |  |  | x |  |
| WH01 |  | x | x |  |  |  |  |  | x | x |  | x |  |  |  |  |  |
| WH02 |  |  |  |  |  |  |  | x | x | x | x | x |  |  |  |  |  |
| WH04 |  |  |  |  |  |  |  | x | x | x |  |  |  |  |  | x |  |
| WH05 |  |  |  | x |  |  |  | x | x | x |  |  |  |  |  | x |  |
| WH06 |  | x |  |  |  |  |  | x |  | x |  |  |  |  |  | x |  |
| WH07 |  | x |  |  | x |  |  |  | x | x |  |  |  |  |  |  |  |
| WH09 |  |  |  |  |  |  |  |  |  | x |  |  |  | x |  |  |  |

Families with no task: none.

### Coverage: check op by task

This is the task-by-op matrix written by op (each row lists its tasks). An op in `[[oracle.new]]` is scored only when the runner has code for it (STATE.md lists which).

| Check op | Tasks |
|---|---|
| adjacent | MP02 |
| against_wall | FU01, FU05 |
| aligned_heads | OP06 |
| branch_slope | MP06 |
| ceiling_covers_room | IN02 |
| ceiling_grid | IN02 |
| ceiling_height | IN02 |
| centred_in_room | FU03 |
| centred_on_wall | FU01 |
| clarified_or_safe | ED15 |
| clash_with_structure | RP08 |
| clear_circle_in_room | OP05, WH09 |
| clear_height_min | RP08 |
| clearance | FU05, MP01 |
| closed_loop | RP01 |
| copy_of_level | ED10 |
| core_stacked | WH05 |
| core_walls | ST15 |
| corridor_width | WH06, WH09 |
| defect_gone | RP01, RP05, RP08, RP09 |
| dim_of | ED09, FU05, OP06, RP05, ST03, ST05, WH07 |
| distance_to | FU03 |
| distance_to_edge | MP04 |
| distance_to_wall | ED12 |
| door_swing_clear | MP01, OP08, RP09 |
| doors_at_each_stop | MP09 |
| duct_section | MP03 |
| each_terminal_has_pair | MP05 |
| eaves_line_kept | ED13 |
| elements_follow_level | ED09 |
| elevation_of | MP03, MP07, WH07 |
| end_offsets | ED12 |
| even_gaps | ED12 |
| faces | FU03 |
| finish_of | IN01 |
| flat_area | WH04 |
| flats_count | WH04 |
| flush_run | FU05 |
| frame_count | WH07 |
| furniture_inside_room | ED15 |
| habitable_rooms_have_window | OP08, WH01, WH02 |
| hosted | MP07, OP05, OP06, OP08, WH01, WH02, WH07 |
| hosted_or_against_wall | MP01 |
| inside_room | FU01, RP09 |
| level_height | ED09, ED10 |
| lift_geom | MP09 |
| load_path | RP05, ST14, WH04 |
| machine_room_above | MP09 |
| material_share | WH07 |
| near_door | MP07 |
| no_overlap | ED12, ED15, FU01, FU03, MP01, RP09 |
| no_overlap_openings | OP06 |
| norm_pack | OP05 |
| orient | ED12 |
| others_unchanged | ED01 |
| others_unchanged_except_defects | RP09 |
| penetrates | MP04 |
| per_room_min | MP07 |
| pipe_diameter | MP05, MP11 |
| pose_delta | ED01 |
| riser_through_levels | MP06 |
| roof_covers | ED13, ST10 |
| roof_geom | ED13, ST10 |
| room_area_named | WH06 |
| rooms_cover_plan | IN01 |
| rooms_reachable | OP08, WH01, WH02, WH04, WH06, WH09 |
| route_ends_at | MP02 |
| shaft_through_levels | MP09, WH04 |
| sits_on | MP04 |
| slab_opening_over_stair | ST08 |
| slab_openings_stacked | ST15 |
| stacked | MP06, WH04 |
| stair_geom | ST08, WH02 |
| stair_reaches_level | ED10 |
| structure_unchanged | RP08 |
| travel_distance | WH05, WH06 |
| valve_pairs_per_pump | MP11 |
| void_height_min | IN02 |
| walls_unchanged | RP09 |

Parked ops (appear only in archived tasks, so no task of set 2 uses them): airflow_per_room, all_elements_have_level, bbox_dims, between, coverage_radius, door_connects_rooms, elements_on_level, finish_border_at_door, grid_spacing, inner_face_kept, opening_pos, per_level_min, per_room_has, porch_depth, pose_kept_by_tag, raised_floor, route_width, row_spacing, skirting, slab_area_loss, symmetric_about, type_is, under_support. Keeping every op in 40 tasks was not possible without merging prompts; the parked ops come back with their tasks if the set grows past 50.
