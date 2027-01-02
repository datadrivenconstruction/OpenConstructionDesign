# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Size budget of the browser bundle (stdlib; brotli is used when installed, else gzip -9 stands in).

usage: python tools/web/size_budget.py DIST [--budget tools/web/size_budget.json] [--write]

Start-up download = every manifest file that is not `on_demand`, compressed. A budget value of null
is not checked (the number is printed); --write stores the current sizes plus 5 % headroom.
Exit 1 when a checked size is over its budget.
"""
import gzip
import json
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
KEYS = ("wasm_bytes", "wasm_compressed_bytes", "start_compressed_bytes", "on_demand_max_bytes")


def packed(raw):
    try:
        import brotli  # MIT, optional

        return len(brotli.compress(raw, quality=11, lgwin=24)), "br"
    except ImportError:
        return len(gzip.compress(raw, 9, mtime=0)), "gz"


def tool(codec):
    """The packer and its version: sizes of two builds compare only when it is the same."""
    if codec == "gz":
        return f"gzip -9 (zlib {zlib.ZLIB_RUNTIME_VERSION})"
    import brotli

    return f"brotli {getattr(brotli, '__version__', None) or getattr(brotli, 'version', 'version unknown')}, quality 11, lgwin 24"


def sizes(dist):
    dist = Path(dist)
    files = json.loads((dist / "manifest.json").read_text(encoding="utf-8"))["files"]
    out = {"wasm_bytes": 0, "wasm_compressed_bytes": 0, "start_compressed_bytes": 0, "on_demand_max_bytes": 0}
    codec = "gz"
    for f in files:
        raw = (dist / f["path"]).read_bytes()
        if f.get("load") == "on_demand":
            out["on_demand_max_bytes"] = max(out["on_demand_max_bytes"], len(raw))
            continue
        n, codec = packed(raw)
        out["start_compressed_bytes"] += n
        if f["path"].endswith(".wasm"):
            out["wasm_bytes"], out["wasm_compressed_bytes"] = len(raw), n
    return out, codec


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    dist = args[0]
    path = Path(args[args.index("--budget") + 1]) if "--budget" in args else HERE / "size_budget.json"
    now, codec = sizes(dist)
    print(f"size budget ({codec}): " + json.dumps(now))
    print(f"packed with {tool(codec)}")
    if "--write" in args:
        path.write_text(json.dumps({k: int(v * 1.05) for k, v in now.items()} | {"codec": codec}, indent=2) + "\n", encoding="utf-8")
        print(f"wrote {path}")
        return
    budget = json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
    # a gz stand-in is bigger than br: only the codec the budget was measured with is compared
    if budget.get("codec") not in (None, codec):
        print(f"budget was measured with {budget['codec']}, this run has {codec}: compressed sizes not compared")
        keys = [k for k in KEYS if "compressed" not in k]
    else:
        keys = KEYS
    over = [f"{k}: {now[k]} > {budget[k]}" for k in keys if budget.get(k) is not None and now[k] > budget[k]]
    if over:
        print("OVER BUDGET: " + "; ".join(over), file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
