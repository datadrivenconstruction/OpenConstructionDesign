# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
import copy
import unittest

from ocd_bench import recorder as R

ENV = {"os": "test-os", "cpu": "x", "ram_gb": 16, "harness_version": "h1", "editor_commit": "abc",
       "task_set_version": "0.1", "model_id": "m-1", "provider": "p"}
TABLE = {"table_version": "t1", "entries": [
    {"provider": "p", "model_id": "m-1", "effective_from": "2026-01-01", "in_per_mtok": 3.0,
     "out_per_mtok": 15.0, "cache_read_per_mtok": 0.3, "cache_write_per_mtok": 3.75,
     "source_url": "https://example.test/prices", "retrieved": "2026-12-01"},
    {"provider": "p", "model_id": "m-1", "effective_from": "2026-12-01", "in_per_mtok": 1.0,
     "out_per_mtok": 2.0, "source_url": "https://example.test/prices2", "retrieved": "2026-12-01"}]}


class Clock:
    def __init__(self):
        self.t = 0.0

    def __call__(self):
        return self.t


def rec(clock=None, table=TABLE, date="2026-06-01", **kw):
    c = clock or Clock()
    return c, R.RunRecorder("t1", 0, ENV, prices=table, clock=c, run_date=date, **kw)


class RecorderTests(unittest.TestCase):
    def test_tokens_cost_and_time_split(self):
        c, r = rec()
        r.model_call(2.0, 1_000_000, 100_000, cache_read_tokens=400_000, cache_write_tokens=100_000)
        r.tool_call("add_wall", 0.5)
        c.t = 3.0
        out = r.finish("pass", 5, 5)
        self.assertEqual(out["tokens"]["input_tokens"], 1_000_000)
        self.assertEqual(out["tokens"]["fresh_input"], 500_000)
        # 0.5M*3 + 0.4M*0.3 + 0.1M*3.75 + 0.1M*15 = 1.5 + 0.12 + 0.375 + 1.5
        self.assertAlmostEqual(out["cost"]["usd"], 3.495, places=6)
        self.assertEqual(out["cost"]["basis"], "price_table")
        self.assertEqual(out["cost"]["price_source"], "https://example.test/prices")
        self.assertEqual(out["cost"]["price_table_version"], "t1")
        t = out["time_s"]
        self.assertAlmostEqual(t["model"] + t["tool"] + t["other"], t["total"])
        self.assertEqual((t["model"], t["tool"], t["total"]), (2.0, 0.5, 3.0))
        self.assertEqual(out["calls"], {"model": 1, "tool": 1})

    def test_price_in_force_on_the_run_date(self):
        _, r = rec(date="2026-12-04")
        r.model_call(0, 1_000_000, 1_000_000)
        # newer entry: 1 + 2, cache prices derived from the plain price
        self.assertAlmostEqual(r.finish("pass")["cost"]["usd"], 3.0)
        _, r = rec(date="2025-06-01")
        r.model_call(0, 1_000_000, 0)
        out = r.finish("fail")
        self.assertTrue(out["cost"]["unpriced"], "no entry in force before the first one")

    def test_unpriced_is_not_free(self):
        _, r = rec(table={"table_version": "0", "entries": []})
        r.model_call(1, 10, 10)
        out = r.finish("fail")
        self.assertIsNone(out["cost"]["usd"])
        self.assertTrue(out["cost"]["unpriced"])
        self.assertEqual(R.validate(out), [])
        out["cost"].update(usd=0.0, unpriced=False)
        out = R.seal(out)
        self.assertTrue(any("unpriced, not free" in p for p in R.validate(out)))

    def test_server_charged_amount_wins_and_mismatch_is_flagged(self):
        _, r = rec()
        r.model_call(0, 1_000_000, 0, charged_micros=2_000_000)
        out = r.finish("pass")
        self.assertEqual((out["cost"]["usd"], out["cost"]["basis"]), (2.0, "server_charged"))
        self.assertIn("mismatch", out["cost"])  # table says 3.0

    def test_cache_cannot_exceed_input(self):
        self.assertAlmostEqual(R.cost_of({"input_tokens": 100, "output_tokens": 0,
                                          "cache_read_tokens": 500, "cache_write_tokens": 500},
                                         {"in_per_mtok": 10.0, "out_per_mtok": 1.0}), 100 * 1.0 / 1e6)

    def test_refusals_split_by_cause(self):
        _, r = rec()
        r.tool_call("a", 0.1, refusal_code="invalid_args")
        r.tool_call("b", 0.1, refusal_code="internal")
        r.tool_call("c", 0.1, refusal_code="brand_new_code")
        r.tool_call("d", 0.1, refusal_code="invalid_args", cause="tool")  # harness knows better
        r.tool_call("e", 0.1)
        out = r.finish("fail")
        self.assertEqual({k: out["refused"][k] for k in ("model", "tool", "unclassified", "total")},
                         {"model": 1, "tool": 2, "unclassified": 1, "total": 4})
        self.assertEqual(out["refused"]["by_code"]["invalid_args"], 2)
        self.assertEqual(out["calls"]["tool"], 5)
        self.assertEqual(R.validate(out), [])
        with self.assertRaises(ValueError):
            r2 = rec()[1]
            r2.tool_call("x", 0, refusal_code="invalid_args", cause="nobody")

    def test_retries_counted_by_kind(self):
        _, r = rec()
        r.retry("http_429")
        r.retry("http_429")
        r.retry("timeout")
        out = r.finish("pass")
        self.assertEqual(out["retries"], {"total": 3, "by_kind": {"http_429": 2, "timeout": 1}})

    def test_missing_environment_is_refused(self):
        for k in R.REQUIRED_ENV:
            env = dict(ENV)
            env[k] = ""
            with self.assertRaises(ValueError, msg=k):
                R.RunRecorder("t", 0, env)
        env = dict(ENV)
        del env["model_id"]
        with self.assertRaises(ValueError):
            R.RunRecorder("t", 0, env)

    def test_overlapping_times_are_flagged_not_hidden(self):
        c, r = rec()
        r.model_call(5.0, 1, 1)
        r.tool_call("x", 5.0)
        c.t = 6.0
        out = r.finish("pass")
        self.assertIn("time_overlap", out["flags"])
        self.assertEqual(out["time_s"]["other"], 0.0)
        self.assertEqual(out["time_s"]["model"], 5.0)

    def test_negative_and_double_finish_rejected(self):
        _, r = rec()
        with self.assertRaises(ValueError):
            r.model_call(-1, 1, 1)
        with self.assertRaises(ValueError):
            r.tool_call("x", -0.1)
        r.finish("fail")
        with self.assertRaises(RuntimeError):
            r.finish("fail")
        with self.assertRaises(ValueError):
            rec()[1].finish("maybe")

    def test_hash_detects_any_edit(self):
        _, r = rec()
        r.model_call(1, 5, 5)
        out = r.finish("pass")
        self.assertTrue(R.verify(out))
        for path, val in ((("status",), "fail"), (("tokens", "output_tokens"), 4),
                          (("cost", "usd"), 0.0), (("env", "model_id"), "other")):
            bad = copy.deepcopy(out)
            d = bad
            for p in path[:-1]:
                d = d[p]
            d[path[-1]] = val
            self.assertFalse(R.verify(bad), path)
            self.assertTrue(R.validate(bad))

    def test_external_agent_needs_provenance(self):
        _, r = rec(track="external-agent")
        out = r.finish("pass")
        self.assertTrue(any("provenance" in p for p in R.validate(out)))
        out["provenance"] = {"tokens": "self-reported", "time": "measured-by-harness"}
        self.assertEqual(R.validate(R.seal(out)), [])

    def test_legacy_ledger_row_says_what_it_lacks(self):
        row = {"id": "flat_70", "in": 97519, "out": 9107, "cache_read": 81467, "cache_write": 16036,
               "cost": 0.139, "ms": 93937, "steps": 7, "score": 9, "max": 10}
        out = R.from_uq_ledger_scenario(row, ENV)
        self.assertEqual(out["status"], "fail")
        self.assertIsNone(out["time_s"]["model"])
        self.assertIn("legacy_no_time_split", out["flags"])
        self.assertEqual(out["tokens"]["fresh_input"], 97519 - 81467 - 16036)
        self.assertEqual(R.validate(out), [])


if __name__ == "__main__":
    unittest.main()
