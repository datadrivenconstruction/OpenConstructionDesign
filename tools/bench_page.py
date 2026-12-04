# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Static results page from benchmark result files (draft).

python tools/bench_page.py RESULTS_DIR OUT_DIR [BENCH_DIR]   (BENCH_DIR adds the task gallery)

Reads every *.json of RESULTS_DIR (schema bench/schema/result.schema.json), writes
OUT_DIR/index.html. Only the files are read: the page holds no number of its own. Models are
listed alphabetically, never ranked, and there is no weighted total. Runs of different task
sets or editor commits sit in separate tables because they do not compare.
"""
import html
import json
import os
import sys

FREE_MODES = ("reference", "empty")
REQUIRED = ("schema", "schema_version", "run", "model", "task_set", "summary", "tasks")


def check(j, name="result"):
    """Raises ValueError naming the first thing a result file lacks."""
    if not isinstance(j, dict):
        raise ValueError(f"{name}: not an object")
    for k in REQUIRED:
        if k not in j:
            raise ValueError(f"{name}: missing {k}")
    if j["schema"] != "ddc-bench-result" or j["schema_version"] != 1:
        raise ValueError(f"{name}: not a ddc-bench-result version 1")
    for k in ("name", "provider"):
        if not j["model"].get(k):
            raise ValueError(f"{name}: model.{k} is empty")
    s = j["summary"]
    if s["solved_fully"] > s["ran"] or s["checks_passed"] > s["checks_total"]:
        raise ValueError(f"{name}: summary counts do not add up")
    if len(j["tasks"]) != s["tasks"]:
        raise ValueError(f"{name}: summary.tasks differs from the task list")
    return j


def load_results(folder):
    out = []
    for f in sorted(os.listdir(folder)):
        if f.endswith(".json"):
            with open(os.path.join(folder, f), encoding="utf-8") as fh:
                out.append(check(json.load(fh), f))
    return out


def e(x):
    return html.escape(str(x), quote=True)


def usd(x):
    return f"{x:.3f}"


def cell(t):
    if t["status"] == "not_run":
        return '<td class="nr" title="not run">n/r</td>'
    cls = "ok" if t["solved"] else ("part" if t["checks_passed"] else "bad")
    mark = "solved" if t["solved"] else f'{t["checks_passed"]}/{t["checks_total"]}'
    if not t.get("complete", True):
        mark += "*"
    tip = "; ".join(f'{c["name"]}: expected {c["expected"]}, measured {c["measured"]}' for c in t.get("failed_checks", []))
    return f'<td class="{cls}" title="{e(tip)}">{e(mark)}</td>'


def table(runs):
    runs = sorted(runs, key=lambda r: (r["model"]["name"].lower(), r["run"]["id"]))
    head = "".join(f'<th scope="col">{e(r["model"]["name"])}<br><small>{e(r["run"]["id"])}</small></th>' for r in runs)
    ids = sorted({t["id"] for r in runs for t in r["tasks"]})
    rows = []
    for tid in ids:
        meta = next(t for r in runs for t in r["tasks"] if t["id"] == tid)
        cells = []
        for r in runs:
            t = next((t for t in r["tasks"] if t["id"] == tid), None)
            cells.append(cell(t) if t else '<td class="nr">-</td>')
        rows.append(f'<tr><th scope="row">{e(tid)} <small>v{e(meta["version"])} · {e(meta.get("discipline", ""))} · level {e(meta.get("difficulty", ""))}</small></th>{"".join(cells)}</tr>')
    summ = []
    for label, f in (
        ("Tasks solved fully", lambda s: f'{s["solved_fully"]} of {s["ran"]}'),
        ("Checks passed", lambda s: f'{s["checks_passed"]} of {s["checks_total"]}'),
        ("Cost per task (USD)", lambda s: usd(s["usd_per_task"])),
        ("Tool refusals", lambda s: s.get("refusals_total", 0)),
        ("Not run", lambda s: s["not_run"]),
        ("Checks not scored (N/A or not implemented)", lambda s: s.get("checks_na", 0) + s.get("checks_not_implemented", 0)),
    ):
        summ.append(f'<tr><th scope="row">{e(label)}</th>' + "".join(f"<td>{e(f(r['summary']))}</td>" for r in runs) + "</tr>")
    return (
        '<div class="scroll"><table><thead><tr><th></th>' + head + "</tr></thead><tbody>"
        + "".join(summ) + "".join(rows) + "</tbody></table></div>"
    )


CSS = """
:root{--bg:#fff;--fg:#1c2230;--mut:#5b6475;--line:#d8dce5;--ok:#d9f2e3;--part:#fdf0c9;--bad:#f9d9d6}
@media (prefers-color-scheme:dark){:root:not([data-theme=light]){--bg:#14171f;--fg:#e6e9f0;--mut:#9aa3b5;--line:#2e3442;--ok:#1d3a2b;--part:#40371a;--bad:#43211f}}
body{margin:0;background:var(--bg);color:var(--fg);font:16px/1.5 system-ui,sans-serif}
main{max-width:1100px;margin:0 auto;padding:16px}
.scroll{overflow-x:auto}table{border-collapse:collapse;width:100%}
th,td{border:1px solid var(--line);padding:6px 10px;text-align:left;vertical-align:top}
td.ok{background:var(--ok)}td.part{background:var(--part)}td.bad{background:var(--bad)}td.nr{color:var(--mut)}
figure{margin:0;display:flex;gap:10px}.cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(300px,1fr));gap:12px}
small,.note{color:var(--mut)}
@media (prefers-reduced-motion:reduce){*{animation:none!important;transition:none!important}}
"""


def page(results, extra=""):
    groups = {}
    free = []
    for r in results:
        (free if r["run"]["mode"] in FREE_MODES else groups.setdefault((r["task_set"]["hash"], r["run"]["commit"]), [])).append(r)
    parts = []
    for (h, commit), runs in sorted(groups.items()):
        ts = runs[0]["task_set"]
        parts.append(
            f'<section><h2>Task set {e(ts["name"])}, {e(ts["tasks"])} tasks</h2>'
            f'<p class="note">Editor commit {e(commit)}, task-set hash {e(h[:12])}. Models in alphabetical order, not ranked. '
            "Each cell is solved or checks passed; * marks a task with checks the runner cannot make yet. Hover for the failed checks.</p>" + table(runs) + "</section>"
        )
    if not parts:
        parts.append("<p>No model runs yet.</p>")
    if free:
        parts.append(
            '<section><h2>Checks of the tasks themselves</h2><p class="note">A reference solution must solve every task and an empty model none. These rows are not models.</p>'
            + table(free) + "</section>"
        )
    return (
        '<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">'
        f"<title>Benchmark results</title><style>{CSS}</style></head><body><main><h1>Benchmark results</h1>"
        '<p class="note">Scores are computed by checks on the saved model, never by a person or another model. '
        "The result is for a model together with this editor's tools, comparable only within one editor commit and task set. "
        "There is no combined score.</p>" + "".join(parts) + extra + "</main></body></html>"
    )


def gallery(bench):
    """One card per task: thumbnail and the one-line description, from bench/tasks and bench/thumbs."""
    import tomllib
    cards = []
    for f in sorted(os.listdir(os.path.join(bench, "tasks"))):
        if f.endswith(".toml") and f != "split.toml":
            with open(os.path.join(bench, "tasks", f), "rb") as fh:
                t = tomllib.load(fh)
            cards.append(
                f'<figure><img src="thumbs/{e(t["id"])}.svg" alt="" width="150" height="150" loading="lazy">'
                f'<figcaption><b>{e(t["title"])}</b><br><small>{e(t.get("description", ""))}</small></figcaption></figure>'
            )
    return '<section><h2>The tasks</h2><div class="cards">' + "".join(cards) + "</div></section>"


def main(argv):
    if len(argv) not in (3, 4):
        print(__doc__)
        return 2
    results = load_results(argv[1])
    os.makedirs(argv[2], exist_ok=True)
    with open(os.path.join(argv[2], "index.html"), "w", encoding="utf-8") as f:
        f.write(page(results, gallery(argv[3]) if len(argv) == 4 else ""))
    if len(argv) == 4:
        import shutil
        shutil.copytree(os.path.join(argv[3], "thumbs"), os.path.join(argv[2], "thumbs"), dirs_exist_ok=True)
    print(f"{len(results)} result files -> {argv[2]}/index.html")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
