# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""What a wasm module is made of: code per crate and function, data per embedded file, each with its
brotli size.  wasm_size.py report <module.wasm> <out.json> [--root R] [--out-dirs D]
             wasm_size.py diff <old.json> <new.json>
The module needs its name section (cargo profile `strip = "none"`), so run it on cargo's own output."""
import argparse
import json
import re
import sys
from collections import defaultdict
from pathlib import Path


def leb(b, i):
    n = s = 0
    while True:
        c = b[i]
        i += 1
        n |= (c & 127) << s
        s += 7
        if c < 128:
            return n, i


def sections(b):
    if b[:4] != b"\0asm":
        raise ValueError("not a wasm module")
    i = 8
    while i < len(b):
        k = b[i]
        n, i = leb(b, i + 1)
        yield k, i, i + n
        i += n


def skip_expr(b, i):
    """End of the constant offset expression of a data segment (i32.const n, end)."""
    if b[i] != 0x41:
        raise ValueError("data offset is not a constant")
    _, i = leb(b, i + 1)
    return i + 1


def parse(b):
    imported, bodies, names, data, sizes = 0, [], {}, [], {}
    for k, i, end in sections(b):
        label = str(k)
        if k == 0:
            n, j = leb(b, i)
            label = b[j:j + n].decode()
            j += n
            while label == "name" and j < end:
                sub = b[j]
                n, j = leb(b, j + 1)
                stop = j + n
                if sub == 1:
                    count, j = leb(b, j)
                    for _ in range(count):
                        f, j = leb(b, j)
                        n, j = leb(b, j)
                        names[f] = b[j:j + n].decode("utf-8", "replace")
                        j += n
                j = stop
        elif k == 2:
            count, j = leb(b, i)
            for _ in range(count):
                for _ in range(2):
                    n, j = leb(b, j)
                    j += n
                kind = b[j]
                j += 1
                if kind == 0:
                    imported += 1
                    _, j = leb(b, j)
                else:  # table: type and limits, memory: limits, global: type and mutability
                    j += {1: 1, 2: 0, 3: 2}[kind]
                    if kind in (1, 2):
                        flags = b[j]
                        _, j = leb(b, j + 1)
                        if flags & 1:
                            _, j = leb(b, j)
        elif k == 10:
            count, j = leb(b, i)
            for _ in range(count):
                n, j = leb(b, j)
                bodies.append((j, j + n))
                j += n
        elif k == 11:
            count, j = leb(b, i)
            for _ in range(count):
                mode, j = leb(b, j)
                if mode == 2:
                    _, j = leb(b, j)
                if mode != 1:
                    j = skip_expr(b, j)
                n, j = leb(b, j)
                data.append((j, j + n))
                j += n
        sizes[label] = sizes.get(label, 0) + end - i
    return imported, bodies, names, data, sizes


def crate(name):
    """The crate a mangled function belongs to; a library generic made for one of ours counts as ours."""
    ours = re.search(r"\d(ddc_[a-z_]+?)(?=\d|[.$]|$)|(ddc_[a-z_]+)\.\.", name)
    if ours:
        return ours[1] or ours[2]
    m = re.match(r"_ZN(\d+)", name)
    if m:
        s = name[m.end():m.end() + int(m[1])]
        g = re.match(r"_?\$LT\$(?:\$RF\$|mut\$u20\$|dyn\$u20\$|\$LP\$)*([a-z_][a-z0-9_]*)\.\.", s)
        return g[1] if g else s
    m = re.search(r"C(?:s[0-9A-Za-z]*_)?(\d+)_?([a-z][a-z0-9_]*)", name) if name.startswith("_R") else None
    return m[2][:int(m[1])] if m else "C and runtime"


def plain(name):
    """A readable path without the hash, so two builds compare."""
    name = re.sub(r"17h[0-9a-f]{16}E?(\.llvm\.\d+)?$", "", name)
    if name.startswith("_ZN"):
        parts, i = [], 3
        while m := re.match(r"\d+", name[i:]):
            i += m.end()
            parts.append(name[i:i + int(m[0])])
            i += int(m[0])
        name = "::".join(parts)
    for a, b in (("$LT$", "<"), ("$GT$", ">"), ("$u20$", " "), ("$RF$", "&"), ("$C$", ","), ("$LP$", "("), ("$RP$", ")"),
                 ("$u7b$", "{"), ("$u7d$", "}"), ("$BP$", "*"), ("..", "::")):
        name = name.replace(a, b)
    return re.sub(r"s[0-9A-Za-z]{8,}_", "", name)


def packed(chunks):
    import brotli
    return len(brotli.compress(b"".join(chunks), quality=9, lgwin=24)) if chunks else 0


def embedded(blob, root, out_dirs):
    """(file, bytes) of the repository and build-script files that lie in the data as they are."""
    dirs = [p for p in (root / "crates", root / "skills") if p.is_dir()]
    dirs += [p for d in out_dirs for p in Path(d).glob("**/build/ddc-*/out")]
    seen, taken = [], set()
    for f in sorted(p for d in dirs for p in d.rglob("*") if p.is_file()):
        n = f.stat().st_size
        if f.suffix == ".rs" or not 256 <= n < 20_000_000 or "tests" in f.parts:
            continue
        body = f.read_bytes()
        at = blob.find(body)
        if at >= 0 and at not in taken:
            taken.add(at)
            seen.append((f.relative_to(root).as_posix() if f.is_relative_to(root) else "/".join(f.parts[-3:]), at, n))
    return seen


def report(path, root, out_dirs):
    b = Path(path).read_bytes()
    imported, bodies, names, data, sizes = parse(b)
    code, funcs = defaultdict(list), defaultdict(int)
    for k, (i, j) in enumerate(bodies):
        n = names.get(k + imported, "")
        code[crate(n)].append(b[i:j])
        funcs[f"{crate(n)} | {plain(n)}"[:200]] += j - i
    blob = b"\n".join(b[i:j] for i, j in data)
    files, dirs = embedded(blob, root, out_dirs), defaultdict(list)
    for rel, at, n in files:
        dirs[rel.rsplit("/", 1)[0]].append(blob[at:at + n])
    rest, end = [], 0
    for _, at, n in sorted(files, key=lambda x: x[1]):
        rest.append(blob[end:at])
        end = max(end, at + n)
    dirs["(tables and texts of the code)"] = rest + [blob[end:]]
    row = lambda v: [sum(map(len, v)), packed(v), len(v)]  # noqa: E731
    return {"module": len(b), "packed": packed([b]), "sections": sizes, "named": len(names),
            "code": {k: row(v) for k, v in code.items()}, "data": {k: row(v) for k, v in dirs.items()},
            "functions": dict(sorted(funcs.items(), key=lambda x: -x[1])[:20000])}


def table(title, new, old, col, top):
    keys = set(new) | set(old)
    get = lambda d, k: (d.get(k) or [0, 0, 0])[col] if isinstance(next(iter(new.values()), 0), list) else d.get(k, 0)  # noqa: E731
    rows = sorted(((get(new, k) - get(old, k), get(new, k), k) for k in keys), key=lambda r: (-r[0], -r[1]) if old else -r[1])
    print(f"== {title}: " + ("growth, now" if old else "now"))
    for g, n, k in rows[:top]:
        print(f"{g:+10,} {n:10,}  {k}" if old else f"{n:10,}  {k}")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("report")
    r.add_argument("module")
    r.add_argument("out")
    r.add_argument("--root", default=str(Path(__file__).resolve().parents[2]))
    r.add_argument("--out-dirs", nargs="*", default=[])
    d = sub.add_parser("diff")
    d.add_argument("old")
    d.add_argument("new")
    d.add_argument("--top", type=int, default=25)
    a = ap.parse_args(argv)
    if a.cmd == "report":
        new, old, top = report(a.module, Path(a.root), a.out_dirs), {}, 25
        Path(a.out).write_text(json.dumps(new), encoding="utf-8")
    else:
        old, new = (json.loads(Path(p).read_text(encoding="utf-8")) for p in (a.old, a.new))
        top = a.top
        print(f"module {new['module'] - old['module']:+,}, brotli {new['packed'] - old['packed']:+,}")
    print(f"module {new['module']:,}, brotli {new['packed']:,}, {new['named']} function names")
    table("code per crate, brotli", new["code"], old.get("code", {}), 1, top)
    table("data, brotli", new["data"], old.get("data", {}), 1, top)
    table("functions, bytes", new["functions"], old.get("functions", {}), 0, top)
    return 0


if __name__ == "__main__":
    sys.exit(main())
