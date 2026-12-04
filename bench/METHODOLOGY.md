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
