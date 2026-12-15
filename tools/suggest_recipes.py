# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""F3: draft recipes for families that have none, from the works DB; output is a review queue.

usage: py -3 -I tools/suggest_recipes.py <library.ddcf> <works.sqlite[,more.sqlite]> <queue.jsonl>
           [--top 3] [--families "A,B"] [--min 0.45 with --embed, else 0.5] [--embed] [--loose]

Per family without a recipe a work is a candidate only if all of these hold:
  1. name gate: every significant word of the family name (or one synonym phrase) is in the work name/section;
  2. unit gate: the work unit is the family `CostUnit` (unit multiplier 1; pcs/each aliases are folded);
  3. class gate: the work text contains a word of the IFC class domain (`DOMAIN`), when the class has one;
  4. the work has resource rows (a recipe with no resources is not useful).
Score = BM25 over the work text, normalised by the best possible score of the query (0..1), averaged with
the cosine of a small multilingual embedding model when `--embed` is given (fastembed, ~240 MB, local).
A candidate below `--min` is dropped. `--loose` turns gates 1-3 off (the old plain BM25 behaviour, for comparison).
Each candidate becomes a `recipe ... draft` text (ids `cwicr:<code>`, no prices) and one JSON line, status `draft`.
Nothing is written into the library: a person or the automatic checks (tools/check_recipe_ids.py, cargo library tests)
move a draft to `checked`.
"""
import json, math, re, sqlite3, sys
from collections import Counter
from itertools import combinations

PCS = {"pcs", "u", "ud", "un", "cad", "buah", "unit", "ea", "each", "nr", "no", "stk", "pz", "adet", "unid", "uni", "шт", "个", "只", "台", "口"}
SET = {"set", "компл", "套", "kit"}
KIND = {"labor": "labour", "labour": "labour", "material": "material", "machine": "machine"}
TOK = re.compile(r"[^\W\d_]{2,}", re.U)
STOP = {"unit", "generic", "type", "the", "and", "for", "with", "box", "assembly", "system", "element"}

# family name (lower case) -> alternative phrases; a phrase matches when all its words are in the work text
SYN = {
    "wc": ["toilet", "water closet", "wc", "lavatory pan"], "washbasin": ["washbasin", "wash basin", "lavatory basin", "hand basin"],
    "sink": ["sink"], "urinal": ["urinal"], "bathtub": ["bathtub", "bath tub", "bath"], "shower tray": ["shower tray", "shower base"],
    "vav box": ["variable air volume", "vav"], "fan coil unit": ["fan coil"], "air handling unit": ["air handling"],
    "socket outlet": ["socket", "power outlet"], "light switch": ["light switch", "lighting switch", "switch"],
    "distribution board": ["distribution board", "switchboard", "panel board", "consumer unit"],
    "kitchen counter": ["kitchen counter", "kitchen worktop", "worktop"], "cooker hood": ["cooker hood", "range hood", "extractor hood"],
    "ceiling light": ["ceiling light", "ceiling luminaire", "luminaire", "light fitting"], "supply diffuser": ["diffuser"],
    "exhaust grille": ["grille", "grill"], "radiator": ["radiator"], "floor drain": ["floor drain", "floor gully", "gully"],
    "refrigerator": ["refrigerator", "fridge"], "platform lift": ["platform lift", "lift platform"],
}

# IFC class -> words of the work text that put the work in the right domain (class without an entry: no gate)
DOMAIN = {
    "IfcFurniture": r"furnit|furnish|joiner|carpent|equip|fitting|fixture|bench|seat|cabinet|storage|shelf|shelv|bed|desk|table|chair|sofa|wardrobe|locker|rack|board|counter|mobili|arred|mueble|mobiliario",
    "IfcSanitaryTerminal": r"sanit|toilet|wc|basin|bath|shower|urinal|sink|lavator|plumb|bidet|fixture|apparecch|aparato|sanitar|cistern|flush",
    "IfcElectricAppliance": r"appliance|electr|cook|oven|fridge|refrigerat|wash|dish|hood|kitchen|equip|household|elettrodom|electrodom",
    "IfcWindow": r"window|glaz|infisso|ventana|carpinter|fenest|curtain",
    "IfcDoor": r"door|porta|puerta|gate|shutter|infisso|carpinter",
    "IfcLightFixture": r"light|lamp|luminair|lighting|illumin|fixture|apparecch|luminaria",
    "IfcAirTerminal": r"air|diffus|grille|vent|duct|hvac|terminal|conditioning|climat",
    "IfcAirTerminalBox": r"air|vav|duct|hvac|terminal|conditioning|climat",
    "IfcUnitaryEquipment": r"air|hvac|unit|conditioning|fan|cooling|heating|ventil|climat",
    "IfcSpaceHeater": r"radiator|heater|heating|convector|riscald|calefac",
    "IfcValve": r"valve|cock|tap|valvul|rubinet",
    "IfcPump": r"pump|pompa|bomba",
    "IfcElectricDistributionBoard": r"board|panel|switchgear|distribution|cabinet|quadro|cuadro",
    "IfcOutlet": r"socket|outlet|plug|receptacle|presa|enchufe",
    "IfcSwitchingDevice": r"switch|breaker|interrupt|isolat",
    "IfcBeam": r"beam|girder|joist|lintel|trave|viga",
    "IfcColumn": r"column|pillar|pier|pilastr|pilar|post",
    "IfcSlab": r"slab|floor|paving|solaio|losa|deck|pavement",
    "IfcRailing": r"rail|balustr|barrier|guard|handrail|ringhiera|barandilla",
    "IfcCovering": r"covering|ceiling|cladd|panel|facade|floor|paving|finish|rivest|revest",
    "IfcGeographicElement": r"tree|shrub|plant|hedge|lawn|turf|grass|seed|garden|landscap|green|vegeta",
    "IfcTransportElement": r"lift|elevator|escalat|stair|hoist|conveyor|ascens",
    "IfcTank": r"tank|cistern|reservoir|serbatoi|deposit",
    "IfcHeatExchanger": r"exchanger|boiler|heat|scambiat|intercambiad",
    "IfcWasteTerminal": r"drain|gully|waste|sewer|scarico|desag|trap",
    "IfcMedicalDevice": r"medical|hospital|gas|clinic|ospedal|hospital",
    "IfcFireSuppressionTerminal": r"fire|sprink|hydrant|extinguish|antincend|incendi",
    "IfcShadingDevice": r"shade|shading|blind|shutter|awning|louv|brise|tend",
}

def words(s):
    out = []
    for t in TOK.findall((s or "").lower()):
        if t.endswith("ies") and len(t) > 4:
            t = t[:-3] + "y"
        elif t.endswith("s") and not t.endswith("ss") and len(t) > 3:
            t = t[:-1]
        out.append(t)
    return out

def unit_canon(u):
    """-> (canonical unit, multiplier) e.g. '100m2' -> ('m2', 100), 'cad' -> ('pcs', 1)."""
    m = re.match(r"^(\d+)?\s*(.*)$", (u or "").strip().lower())
    mult, sym = int(m.group(1) or 1), m.group(2)
    if sym in PCS: return "pcs", mult
    if sym in SET: return "set", mult
    if sym == "ml": sym = "m"
    return sym, mult

def families(path):
    """name, texts, CostUnit, IFC class and category of every family block that has no recipe line."""
    out, cur = [], None
    for line in open(path, encoding="utf-8"):
        line = line.rstrip("\n")
        if line.startswith("family "):
            cur = {"name": line[7:].strip(), "text": [line[7:].strip()], "unit": None, "recipes": 0, "ifc": None, "category": None}
            out.append(cur)
        elif cur is not None:
            if line.startswith("recipe "):
                cur["recipes"] += 1
            elif line.startswith("ifc "):
                cur["ifc"] = line.split()[1]
            elif line.startswith("category "):
                cur["category"] = line.split()[1]
            m = re.match(r"\s*(?:type)\s+\"?([^\"=]*[^\W\d_][^\"=]*)", line)
            if m and not re.match(r"^[\d.x ]+$", m.group(1)):
                cur["text"].append(m.group(1))
            m = re.search(r"CostUnit\s+text\s+\S+\s+\"(\w+)\"", line)
            if m:
                cur["unit"] = unit_canon(m.group(1))[0]
    return [f for f in out if f["recipes"] == 0]

def load(dbs):
    docs = []
    for db in dbs:
        con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        for r in con.execute("""select work_id,rate_code,coalesce(nullif(name_final,''),name_original),unit_norm,coalesce(subsection_name,section_name,''),
                coalesce(department_name,''),coalesce(collection_name,'') from work where coalesce(is_abstract,0)=0 and n_norm_rows>0"""):
            if r[2]:
                docs.append({"db": db, "id": r[0], "code": r[1], "name": r[2], "unit": unit_canon(r[3]), "sub": r[4], "dept": r[5], "coll": r[6],
                             "tf": Counter(words(r[2] + " " + r[4]))})
    df = Counter(t for d in docs for t in d["tf"])
    avg = sum(sum(d["tf"].values()) for d in docs) / max(len(docs), 1)
    return docs, df, avg

def required(fam):
    """alternative word sets of which one must be fully inside the work name/section; None = family too generic."""
    key = fam["name"].lower()
    if key in SYN:
        return [set(words(p)) for p in SYN[key]]
    ws = [w for w in words(fam["name"]) if w not in STOP and len(w) >= 3]
    if len(ws) > 2:  # long names: the head noun plus half of the words is enough ("Kitchen Sink Double Bowl")
        return [{ws[-1]} | set(c) for c in combinations(ws[:-1], math.ceil(len(ws) / 2) - 1)]
    return [set(ws)] if ws else None

def bm25(q, d, n, df, avg):
    ln, s = sum(d["tf"].values()), 0.0
    for t in q & d["tf"].keys():
        idf = math.log(1 + (n - df[t] + 0.5) / (df[t] + 0.5))
        s += idf * d["tf"][t] * 2.2 / (d["tf"][t] + 1.2 * (0.25 + 0.75 * ln / avg))
    return s

def bm25_max(q, n, df):
    return sum(math.log(1 + (n - df.get(t, 0) + 0.5) / (df.get(t, 0) + 0.5)) * 2.2 / (1 + 1.2 * 0.25) for t in q) or 1.0

def candidates(fam, docs, df, avg, loose=False):
    q = set(words(" ".join(fam["text"])))
    n = len(docs)
    req = None if loose else required(fam)
    if not loose and req is None:
        return []
    dom = None if loose or fam["ifc"] not in DOMAIN else re.compile(DOMAIN[fam["ifc"]], re.I)
    top = bm25_max(q, n, df)
    out = []
    for d in docs:
        s = bm25(q, d, n, df, avg)
        if not s:
            continue
        if not loose:
            if not any(r <= d["tf"].keys() for r in req):
                continue
            if fam["unit"] and (d["unit"][0] != fam["unit"] or d["unit"][1] != 1):
                continue
            if dom and not dom.search(" ".join((d["name"], d["sub"], d["dept"], d["coll"])).lower()):
                continue
        elif fam["unit"] and d["unit"][0] == fam["unit"]:
            s *= 1.5
        out.append((min(s / top, 1.0), d))
    return out

_model = None
def embed(texts):
    global _model
    if _model is None:
        from fastembed import TextEmbedding
        _model = TextEmbedding("sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2")
    out = []
    for v in _model.embed(texts):
        n = math.sqrt(sum(x * x for x in v)) or 1.0
        out.append([x / n for x in v])
    return out

def recipe_text(cons, fam, d):
    u = d["unit"][0]
    if u not in ("pcs", "m", "m2", "m3", "kg", "t", "l", "h", "set") or d["unit"][1] != 1:
        return None
    var = d["name"][:60].strip().replace('"', "'")
    lines = [f'recipe "{var}" draft {u} 1', f'work "{var}" cwicr:{d["code"]} {u} 1']
    for q, rc, kind, ru in cons[d["db"]].execute(
        "select n.qty_per_unit,r.resource_code,r.kind,r.unit_norm from norm n join resource r using(resource_id) where n.work_id=? and n.qty_per_unit>0 order by n.line_no", (d["id"],)):
        ruc = unit_canon(ru)
        if KIND.get(kind) and ruc[1] == 1 and ruc[0] in ("pcs", "m", "m2", "m3", "kg", "t", "l", "h", "set"):
            lines.append(f'resource "{var}" cwicr:{rc} {KIND[kind]} {ruc[0]} {q:g}')
    return "\n".join(lines)

def main(argv):
    lib, dbs, queue = argv[:3]
    arg = lambda k, d=None: argv[argv.index(k) + 1] if k in argv else d
    top = int(arg("--top", 3))
    only = set(arg("--families").split(",")) if "--families" in argv else None
    use_emb, loose = "--embed" in argv, "--loose" in argv
    mn = float(arg("--min", 0.45 if use_emb else 0.5))
    dbs = dbs.split(",")
    docs, df, avg = load(dbs)
    cons = {db: sqlite3.connect(f"file:{db}?mode=ro", uri=True) for db in dbs}
    n = 0
    with open(queue, "w", encoding="utf-8") as out:
        for f in families(lib):
            if only and f["name"] not in only:
                continue
            cand = candidates(f, docs, df, avg, loose)
            cand.sort(key=lambda x: -x[0])
            cand = cand[:30]
            if use_emb and cand:
                ft = f'{f["name"]}, {(f["ifc"] or "").replace("Ifc", "")}, {f["category"] or ""}'
                vs = embed([ft] + [c[1]["name"] + ", " + c[1]["sub"] for c in cand])
                cand = [((s + sum(a * b for a, b in zip(vs[0], vs[i + 1]))) / 2, d) for i, (s, d) in enumerate(cand)]
                cand.sort(key=lambda x: -x[0])
            for score, d in [c for c in cand if loose or c[0] >= mn][:top]:
                text = recipe_text(cons, f, d)
                if text:
                    out.write(json.dumps({"family": f["name"], "work_id": d["id"], "work": d["name"], "score": round(score, 3), "status": "draft", "recipe": text}, ensure_ascii=False) + "\n")
                    n += 1
    print(f"{n} draft recipes queued in {queue}")

if __name__ == "__main__":
    main(sys.argv[1:])
