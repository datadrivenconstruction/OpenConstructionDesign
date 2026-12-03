# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""One task: a model file and a log of every command sent to it. HT_BIN is the ddc program."""
import json, os, shutil, subprocess
BIN, W = os.environ["HT_BIN"], os.environ["HT_W"]


class P:
    def __init__(s, name, src=None):
        s.n, s.cur, s.log = name, os.path.join(W, name + ".ddc"), os.path.join(W, f"log_{name}.jsonl")
        if src:
            shutil.copy(os.path.join(W, src), s.cur)

    def call(s, tool, args, write=None, show=0):
        fa, out = os.path.join(W, s.n + "_args.json"), os.path.join(W, s.n + "_next.ddc")
        with open(fa, "w", encoding="utf8") as f:
            json.dump(args, f)
        c = [BIN, "tool", tool, "@" + fa, "--project", s.cur, "--json"]
        if write if write is not None else "title" in args:
            c += ["--out", out, "--force"]
        try:
            r = subprocess.run(c, capture_output=True, text=True, encoding="utf8", errors="replace", timeout=180)
            so, rc = r.stdout, r.returncode
            try:
                j = json.loads(so)
            except ValueError:
                j = {"result": so[:3000] + r.stderr[-800:]}
        except subprocess.TimeoutExpired:
            j, rc = {"result": "TIMEOUT"}, 99
        saved = bool(j.get("saved"))
        if saved and os.path.exists(out):
            os.replace(out, s.cur)
        res = j.get("result")
        t = res if isinstance(res, str) else json.dumps(res, ensure_ascii=False)
        with open(s.log, "a", encoding="utf8") as f:
            f.write(json.dumps({"title": args.get("title"), "tool": tool, "args": args, "rc": rc, "saved": saved, "res": t[:6000]}, ensure_ascii=False) + "\n")
        s.last = j
        return res
