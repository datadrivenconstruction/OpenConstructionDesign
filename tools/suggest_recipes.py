# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""F3: draft recipes for families that have none, from the works DB; output is a review queue.

usage: py -3 -I tools/suggest_recipes.py <library.ddcf> <works.sqlite> <queue.jsonl> [--top 3] [--families "A,B"]

Per family without a recipe: candidate works ranked by BM25 over the work name and section against
the family name, type names and classification titles, boosted when the work's unit matches
`CostUnit`. Each candidate becomes a `recipe ... draft` text (work and resources, ids `cwicr:<code>`,
no prices) and one JSON line in the queue, status `draft`. Nothing is written into the library:
a person or the automatic checks move a draft to `checked` (tools/check_recipe_ids.py and the
cargo library tests run on the result). Ranking is lexical; an embedding score can replace `score`.
"""
import json, math, re, sqlite3, sys
from collections import Counter

UNIT = {"u": "pcs", "ud": "pcs", "ml": "m", "m": "m", "m2": "m2", "m3": "m3", "kg": "kg", "t": "t", "l": "l", "h": "h", "pcs": "pcs", "set": "set"}
KIND = {"labor": "labour", "labour": "labour", "material": "material", "machine": "machine"}
TOK = re.compile(r"[^\W\d_]{3,}", re.U)

def tokens(s):
    return [t.lower() for t in TOK.findall(s or "")]

def families(path):
    """name, texts and CostUnit of every family block that has no recipe line."""
    out, cur = [], None
    for line in open(path, encoding="utf-8"):
        line = line.rstrip("\n")
        if line.startswith("family "):
            cur = {"name": line[7:].strip(), "text": [line[7:].strip()], "unit": None, "recipes": 0}
            out.append(cur)
        elif cur is not None:
            if line.startswith("recipe "):
                cur["recipes"] += 1
            m = re.match(r"\s*(?:type|param)\s+(.*)", line)
            if m:
                cur["text"].append(m.group(1))
            m = re.search(r"CostUnit\s+\S*\s*\"?(\w+)\"?", line)
            if m and m.group(1) in UNIT:
                cur["unit"] = UNIT[m.group(1)]
    return [f for f in out if f["recipes"] == 0]

def index(con):
    rows = con.execute("select work_id,rate_code,coalesce(name_final,name_original),unit_norm,coalesce(subsection_name,'') from work where coalesce(is_abstract,0)=0").fetchall()
    docs = [(r, Counter(tokens(r[2] + " " + r[4]))) for r in rows]
    df = Counter(t for _, c in docs for t in c)
    avg = sum(sum(c.values()) for _, c in docs) / max(len(docs), 1)
    return docs, df, avg

def rank(q, unit, docs, df, avg, top):
    n = len(docs)
    qs = set(q)
    best = []
    for r, c in docs:
        ln = sum(c.values())
        s = 0.0
        for t in qs & c.keys():
            idf = math.log(1 + (n - df[t] + 0.5) / (df[t] + 0.5))
            s += idf * c[t] * 2.2 / (c[t] + 1.2 * (0.25 + 0.75 * ln / avg))
        if s and unit and UNIT.get(r[3]) == unit:
            s *= 1.5
        if s:
            best.append((s, r))
    best.sort(key=lambda x: -x[0])
    return best[:top]

def recipe_text(con, fam, cand):
    wid, code, name, unit, _ = cand
    u = UNIT.get(unit)
    if not u:
        return None
    var = f"{name[:60].strip()}".replace('"', "'")
    lines = [f'recipe "{var}" draft {u} 1', f'work "{var}" cwicr:{code} {u} 1']
    for q, rc, kind, ru in con.execute(
        "select n.qty_per_unit,r.resource_code,r.kind,r.unit_norm from norm n join resource r using(resource_id) where n.work_id=? and n.qty_per_unit>0 order by n.line_no", (wid,)):
        if KIND.get(kind) and UNIT.get(ru):
            lines.append(f'resource "{var}" cwicr:{rc} {KIND[kind]} {UNIT[ru]} {q:g}')
    return "\n".join(lines)

def main(argv):
    lib, db, queue = argv[:3]
    top = int(argv[argv.index("--top") + 1]) if "--top" in argv else 3
    only = set(argv[argv.index("--families") + 1].split(",")) if "--families" in argv else None
    con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    docs, df, avg = index(con)
    n = 0
    with open(queue, "a", encoding="utf-8") as out:
        for f in families(lib):
            if only and f["name"] not in only:
                continue
            for score, cand in rank(tokens(" ".join(f["text"])), f["unit"], docs, df, avg, top):
                text = recipe_text(con, f, cand)
                if text:
                    out.write(json.dumps({"family": f["name"], "work_id": cand[0], "score": round(score, 3), "status": "draft", "recipe": text}, ensure_ascii=False) + "\n")
                    n += 1
    print(f"{n} draft recipes queued in {queue}")

if __name__ == "__main__":
    main(sys.argv[1:])
