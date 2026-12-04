# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Per-run measurement for the benchmark.

One `RunRecorder` wraps one (task, model, repeat) run. The harness calls `model_call` after each
model request and `tool_call` after each editor tool call; the recorder keeps the totals and
`finish` returns the run record (a plain dict, JSON-serialisable, see bench/METHODOLOGY.md).

Token fields mirror `ddc_ai::provider::Usage` (input_tokens includes the cached part;
cache_read_tokens and cache_write_tokens are parts of it), so the harness copies them over
unchanged. Cost is never guessed: no price entry and no server-charged amount means
`cost.usd = null` and `cost.unpriced = true`.
"""
import hashlib
import json
import platform
import time

SCHEMA = 1

# Refusal codes of the editor tool spine (`ddc_ai::refusal`) by who is at fault. The split is a
# default; a harness that knows better passes `cause=` explicitly. Codes not listed here are
# recorded as "unclassified" and reported as such, never silently put on either side.
MODEL_FAULT = frozenset({
    "invalid_args", "unknown_target", "unknown_tool", "unknown_family", "tool_retired",
    "name_taken", "not_allowed_in_mode", "needs_confirmation", "plan_stale", "no_effect",
})
TOOL_FAULT = frozenset({
    "internal", "busy", "snapshot_unavailable", "snapshots_off", "text_too_large",
    "draft_invalid", "plan_conflict", "repair_stopped", "since_expired", "cancelled",
})
CAUSES = ("model", "tool", "unclassified")

STATUSES = ("pass", "fail", "crash", "timeout", "budget", "not_run")
# Counted in the denominator as failures: a crash or a budget stop is a result, not a skip.
# Only "not_run" (the harness never started the case) is left out, and it is reported.
COUNTS_AS_FAIL = frozenset({"fail", "crash", "timeout", "budget"})

REQUIRED_ENV = ("os", "cpu", "ram_gb", "harness_version", "editor_commit", "task_set_version",
                "model_id", "provider")


def classify_refusal(code):
    if code in MODEL_FAULT:
        return "model"
    if code in TOOL_FAULT:
        return "tool"
    return "unclassified"


def cost_of(usage, entry):
    """USD for one usage under a price entry; None when the entry has no usable price.

    Cached reads and cache writes use the entry's own prices; an entry without them falls back to
    the editor's published multiples (0.1 and 1.25 of the plain input price) and is marked
    `derived_cache_price` by the caller. Cached tokens are part of input_tokens, so they are
    taken out of the plain-price part first and can never make the plain part negative.
    """
    if not entry or entry.get("in_per_mtok") is None or entry.get("out_per_mtok") is None:
        return None
    pin, pout = entry["in_per_mtok"], entry["out_per_mtok"]
    pr = entry.get("cache_read_per_mtok")
    pw = entry.get("cache_write_per_mtok")
    pr = pin * 0.1 if pr is None else pr
    pw = pin * 1.25 if pw is None else pw
    inp = usage["input_tokens"]
    read = min(usage["cache_read_tokens"], inp)
    write = min(usage["cache_write_tokens"], inp - read)
    fresh = inp - read - write
    return (fresh * pin + read * pr + write * pw + usage["output_tokens"] * pout) / 1e6


def find_price(table, provider, model_id, on_date):
    """The entry for (provider, model_id) in force on `on_date` (ISO date): the newest
    `effective_from` not after it. None if there is none; never the nearest later one."""
    best = None
    for e in table.get("entries", []):
        if e["provider"] == provider and e["model_id"] == model_id and e["effective_from"] <= on_date:
            if best is None or e["effective_from"] > best["effective_from"]:
                best = e
    return best


def hardware():
    import os
    ram = None
    try:
        if hasattr(os, "sysconf") and "SC_PHYS_PAGES" in os.sysconf_names:
            ram = round(os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2**30, 1)
    except (OSError, ValueError):
        pass
    return {"os": platform.platform(), "cpu": platform.processor() or platform.machine(),
            "cores": os.cpu_count(), "ram_gb": ram, "python": platform.python_version()}


class RunRecorder:
    def __init__(self, task_id, repeat, env, prices=None, track="editor-model", clock=time.monotonic,
                 run_date=None):
        """`env` must carry REQUIRED_ENV; a missing or empty field is an error here, not a blank
        in the published file. `track`: "editor-model" or "external-agent"."""
        missing = [k for k in REQUIRED_ENV if env.get(k) in (None, "")]
        if missing:
            raise ValueError("env fields missing: " + ", ".join(missing))
        if track not in ("editor-model", "external-agent"):
            raise ValueError("unknown track " + str(track))
        self.task_id, self.repeat, self.env, self.track = task_id, repeat, dict(env), track
        self.prices, self.clock = prices or {"table_version": None, "entries": []}, clock
        self.run_date = run_date
        self.t0 = clock()
        self.usage = {"input_tokens": 0, "output_tokens": 0, "cache_read_tokens": 0,
                      "cache_write_tokens": 0}
        self.charged_micros = None
        self.model_s = 0.0
        self.tool_s = 0.0
        self.model_calls = 0
        self.tool_calls = 0
        self.refused = {"model": 0, "tool": 0, "unclassified": 0}
        self.refused_codes = {}
        self.retries = {}
        self.done = False

    def model_call(self, latency_s, input_tokens, output_tokens, cache_read_tokens=0,
                   cache_write_tokens=0, charged_micros=None):
        for v in (latency_s, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens):
            if v < 0:
                raise ValueError("negative measurement")
        self.model_calls += 1
        self.model_s += latency_s
        self.usage["input_tokens"] += input_tokens
        self.usage["output_tokens"] += output_tokens
        self.usage["cache_read_tokens"] += cache_read_tokens
        self.usage["cache_write_tokens"] += cache_write_tokens
        if charged_micros is not None:
            self.charged_micros = (self.charged_micros or 0) + charged_micros

    def tool_call(self, name, duration_s, refusal_code=None, cause=None):
        """One editor tool call. `refusal_code` set means the call was rejected; its cause is
        `cause` if the harness knows, else the default split of the code."""
        if duration_s < 0:
            raise ValueError("negative measurement")
        self.tool_calls += 1
        self.tool_s += duration_s
        if refusal_code is not None:
            c = cause or classify_refusal(refusal_code)
            if c not in CAUSES:
                raise ValueError("unknown cause " + str(c))
            self.refused[c] += 1
            self.refused_codes[refusal_code] = self.refused_codes.get(refusal_code, 0) + 1

    def retry(self, kind):
        """A repeated request after a transport or server error ("http_429", "timeout", ...).
        Retried requests are billed by some providers; they are counted, not hidden."""
        self.retries[kind] = self.retries.get(kind, 0) + 1

    def _cost(self):
        u = self.usage
        entry = find_price(self.prices, self.env["provider"], self.env["model_id"],
                           self.run_date or time.strftime("%Y-%m-%d", time.gmtime()))
        by_table = cost_of(u, entry)
        charged = None if self.charged_micros is None else self.charged_micros / 1e6
        out = {"price_table_version": self.prices.get("table_version"), "usd_table": by_table,
               "usd_server_charged": charged, "price_source": None, "price_date": None}
        if entry:
            out["price_source"] = entry.get("source_url")
            out["price_date"] = entry.get("retrieved")
            out["derived_cache_price"] = (entry.get("cache_read_per_mtok") is None
                                          or entry.get("cache_write_per_mtok") is None)
        # The server's amount is the bill; the table is the cross-check and the fallback.
        if charged is not None:
            out["usd"], out["basis"] = charged, "server_charged"
        elif by_table is not None:
            out["usd"], out["basis"] = by_table, "price_table"
        else:
            out["usd"], out["basis"] = None, "unpriced"
        out["unpriced"] = out["usd"] is None
        if charged is not None and by_table not in (None, 0) and abs(charged - by_table) > 0.05 * by_table:
            out["mismatch"] = "server amount and price table differ by more than 5 %"
        return out

    def finish(self, status, oracles_passed=0, oracles_total=0, note=""):
        if self.done:
            raise RuntimeError("run already finished")
        if status not in STATUSES:
            raise ValueError("unknown status " + str(status))
        self.done = True
        total = self.clock() - self.t0
        other = total - self.model_s - self.tool_s
        flags = []
        # Model and tool calls run one after another in the editor loop; if their sum exceeds the
        # wall clock the harness measured something twice. Keep the numbers and say so.
        if other < -1e-6:
            flags.append("time_overlap")
        rec = {
            "schema": SCHEMA, "task_id": self.task_id, "repeat": self.repeat, "track": self.track,
            "status": status, "note": note, "env": {**self.env, "hardware": hardware()},
            "tokens": {**self.usage,
                       "fresh_input": max(0, self.usage["input_tokens"] - self.usage["cache_read_tokens"]
                                          - self.usage["cache_write_tokens"])},
            "cost": self._cost(),
            "time_s": {"total": total, "model": self.model_s, "tool": self.tool_s,
                       "other": max(other, 0.0)},
            "calls": {"model": self.model_calls, "tool": self.tool_calls},
            "refused": {**self.refused, "total": sum(self.refused.values()),
                        "by_code": dict(sorted(self.refused_codes.items()))},
            "retries": {"total": sum(self.retries.values()), "by_kind": dict(sorted(self.retries.items()))},
            "oracles": {"passed": oracles_passed, "total": oracles_total},
            "flags": flags,
        }
        return seal(rec)


def canonical(rec):
    return json.dumps({k: v for k, v in rec.items() if k != "sha256"}, sort_keys=True,
                      separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def seal(rec):
    """Adds `sha256` over the canonical JSON of everything else."""
    rec["sha256"] = hashlib.sha256(canonical(rec)).hexdigest()
    return rec


def verify(rec):
    return rec.get("sha256") == hashlib.sha256(canonical(rec)).hexdigest()


def from_uq_ledger_scenario(s, env, status=None):
    """Adapter for the existing uq ledger: `scenarios[]` rows carry in/out/cache_read/cache_write/
    cost/ms/steps/score/max. That ledger has no tool/model time split and no refusal causes, so the
    record says so: time.model and time.tool are null and `flags` has "legacy_no_time_split"."""
    rec = {
        "schema": SCHEMA, "task_id": s["id"], "repeat": 0, "track": "editor-model",
        "status": status or ("pass" if s.get("score") == s.get("max") else "fail"), "note": "",
        "env": dict(env),
        "tokens": {"input_tokens": s["in"], "output_tokens": s["out"],
                   "cache_read_tokens": s.get("cache_read", 0), "cache_write_tokens": s.get("cache_write", 0),
                   "fresh_input": max(0, s["in"] - s.get("cache_read", 0) - s.get("cache_write", 0))},
        "cost": {"usd": s.get("cost"), "basis": "server_charged" if s.get("cost") is not None else "unpriced",
                 "unpriced": s.get("cost") is None, "price_table_version": None},
        "time_s": {"total": s["ms"] / 1000.0, "model": None, "tool": None, "other": None},
        "calls": {"model": None, "tool": s.get("steps")},
        "refused": {"model": None, "tool": None, "unclassified": None, "total": None, "by_code": {}},
        "retries": {"total": None, "by_kind": {}},
        "oracles": {"passed": s.get("score", 0), "total": s.get("max", 0)},
        "flags": ["legacy_no_time_split"],
    }
    return seal(rec)


def validate(rec):
    """Problems that make a record unfit to publish; empty list when it is fine."""
    p = []
    if not verify(rec):
        p.append("hash does not match content")
    if rec.get("status") not in STATUSES:
        p.append("bad status")
    t = rec.get("time_s", {})
    if (t.get("model") is not None and t.get("tool") is not None and "time_overlap" not in rec.get("flags", [])
            and t["total"] + 1e-6 < t["model"] + t["tool"]):
        p.append("model + tool time exceeds total")
    c = rec.get("cost", {})
    if c.get("unpriced") is False and c.get("usd") is None:
        p.append("priced run without an amount")
    if c.get("usd") == 0 and rec.get("tokens", {}).get("output_tokens", 0) > 0 and not c.get("free_model"):
        p.append("zero cost with output tokens: unpriced, not free")
    r = rec.get("refused", {})
    if r.get("total") is not None and r["total"] != r["model"] + r["tool"] + r["unclassified"]:
        p.append("refused total is not the sum of causes")
    if rec.get("track") == "external-agent" and not rec.get("provenance"):
        p.append("external-agent record without provenance of its numbers")
    return p
