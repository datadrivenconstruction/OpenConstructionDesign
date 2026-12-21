# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""results/*.json -> one static leaderboard page (no scripts, no images, no external files).

    python bench/t2b/render_leaderboard.py [--results DIR] [--out leaderboard.html]
"""
import argparse
import html
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
GROUPS = ["building", "structure", "family", "edit"]
LABEL = {"authored": "authored script, not a model", "synthetic": "synthetic degradation", "live": "live model"}

CSS = """
:root{color-scheme:light dark;--bg:#fff;--fg:#1b1f24;--mut:#5b6570;--line:#d5dae0;--bar:#2563a8;--ok:#1a7f4b;--bad:#b3261e}
@media (prefers-color-scheme:dark){:root{--bg:#14171b;--fg:#e6e9ec;--mut:#9aa4af;--line:#2d333a;--bar:#6ea8e6;--ok:#4cc38a;--bad:#f2807a}}
body{margin:0 auto;max-width:72rem;padding:1.5rem 1rem 3rem;background:var(--bg);color:var(--fg);font:16px/1.5 system-ui,sans-serif}
h1{font-size:1.6rem;margin:0 0 .25rem}h2{font-size:1.2rem;margin:2rem 0 .5rem}p,li{max-width:62rem}.mut{color:var(--mut)}
table{border-collapse:collapse;width:100%}th,td{padding:.4rem .6rem;border-bottom:1px solid var(--line);text-align:left;vertical-align:middle}
th{font-weight:600;white-space:nowrap}td.n,th.n{text-align:right;font-variant-numeric:tabular-nums}
.bar{display:inline-block;height:.7rem;background:var(--bar);border-radius:2px;vertical-align:middle;min-width:1px}
.wrap{overflow-x:auto}.ok{color:var(--ok)}.bad{color:var(--bad)}code{font-size:.9em}
@media (prefers-reduced-motion:reduce){*{transition:none!important}}
"""


def pct(v):
    return "–" if v is None else f"{v * 100:.0f}%"


def esc(x):
    return html.escape("" if x is None else str(x))


def load(results):
    docs = []
    for f in sorted(Path(results).glob("*.json")):
        d = json.loads(f.read_text(encoding="utf-8"))
        if d.get("schema") == "t2b-results/1":
            docs.append(d)
    docs.sort(key=lambda d: -(d["summary"]["score_mean"] or 0))
    return docs


def render(docs):
    h = ["<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'>",
         "<title>Text-to-BIM benchmark</title>", f"<style>{CSS}</style>", "<body><main>",
         "<h1>Text-to-BIM benchmark</h1>",
         "<p class=mut>50 generic prompts (buildings, structures, parametric families, edits). Each response is built into a model "
         "and scored on model checks, element counts, areas and heights, clashes, IFC export validity and IDS. Time and tokens are reported, not scored.</p>"]
    h.append("<h2>Leaderboard</h2><div class=wrap><table><thead><tr><th>#<th>Model<th>Kind<th class=n>Score<th><span class=mut>bar</span>"
             "<th class=n>Fully passed<th class=n>Time, s<th class=n>Tokens in<th class=n>Tokens out</tr></thead><tbody>")
    for i, d in enumerate(docs, 1):
        s = d["summary"]
        sc = s["score_mean"] or 0
        h.append(f"<tr><td>{i}<td>{esc(d['model'])}<td>{esc(LABEL.get(d['kind'], d['kind']))}<td class=n>{pct(s['score_mean'])}"
                 f"<td><span class=bar style='width:{sc * 10:.1f}rem' role=img aria-label='{pct(sc)}'></span>"
                 f"<td class=n>{pct(s['pass_rate'])}<td class=n>{s['time_total_s']}<td class=n>{esc(s['tokens_in'] if s['tokens_in'] is not None else '–')}"
                 f"<td class=n>{esc(s['tokens_out'] if s['tokens_out'] is not None else '–')}</tr>")
    h.append("</tbody></table></div>")
    h.append("<h2>Score by prompt group</h2><div class=wrap><table><thead><tr><th>Model" + "".join(f"<th class=n>{g}" for g in GROUPS) + "</tr></thead><tbody>")
    for d in docs:
        bg = d["summary"]["by_group"]
        h.append(f"<tr><td>{esc(d['model'])}" + "".join(f"<td class=n>{pct((bg.get(g) or {}).get('score_mean'))}" for g in GROUPS) + "</tr>")
    h.append("</tbody></table></div>")
    if docs:
        top = docs[0]
        h.append(f"<h2>Prompts: {esc(top['model'])}</h2><div class=wrap><table><thead><tr><th>Id<th>Group<th class=n>Score<th>Result<th>What failed</tr></thead><tbody>")
        for r in top["prompts"]:
            h.append(f"<tr><td>{esc(r['id'])}<td>{esc(r['group'])}<td class=n>{pct(r['score'])}"
                     f"<td class={'ok' if r['passed'] else 'bad'}>{'passed' if r['passed'] else 'failed'}<td>{esc('; '.join(r['failures']))}</tr>")
        h.append("</tbody></table></div>")
    h.append("<h2>How it is scored</h2><ul>"
             "<li>Model validity 20%: the editor's model checks report no errors.</li>"
             "<li>Element counts 25%: per-category counts match the prompt.</li>"
             "<li>Areas and heights 20%: floor and room areas, top height, level count within stated tolerance.</li>"
             "<li>Clashes 10%: no clashing pairs where the prompt rules them out.</li>"
             "<li>IFC 15%: the IFC4 export is valid and carries the storeys.</li>"
             "<li>IDS 10%: the model satisfies a buildingSMART IDS file, where the prompt has one.</li></ul>"
             "<p class=mut>Rows marked as authored scripts show what the scorer can award and are not model output. "
             "A pass means every applicable check passed. Passing is not proof of code compliance.</p>")
    h.append("</main></body></html>")
    return "\n".join(h)


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--results", default=str(HERE / "results"))
    ap.add_argument("--out", default=str(HERE / "results" / "leaderboard.html"))
    a = ap.parse_args(argv)
    docs = load(a.results)
    if not docs:
        sys.exit(f"no results in {a.results}")
    Path(a.out).write_text(render(docs), encoding="utf-8")
    print(f"{len(docs)} models -> {a.out}")


if __name__ == "__main__":
    main()
