# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Manifest `ddc-web-editor/1` of the browser bundle (stdlib only).

  assets <dist> [--ui crates/ui]                    on-demand files: i18n/<code>.json (locales other than
                                                    en/ru, fragments merged) and fonts/<file> (script faces)
  write <dist> --version V --entry ddc-editor.js   every file under <dist> with size and SHA-256
  check <dist>                                      manifest.json against the schema, then each file
  release <dist> --tag vX.Y.Z [--out DIR]           release zip (files + .br/.gz) and latest-web.json feed
                                                    (`ddc-web-release/1`); .br needs `pip install brotli`
  site <release zip> <app>                          adds the zip's .br/.gz copies, packed samples and the
                                                    .htaccess that serves them to a prepared site folder;
                                                    copies left from an earlier build are removed first
  site-check <app> [--url U --version V]            every copy unpacks to its file; with --url also that the
                                                    site at U sends the files of <app>, packed once

The schema is the contract's `web-editor.schema.json` (copy beside this script); the checker
covers the keywords that schema uses.
"""
import argparse
import datetime
import gzip
import hashlib
import json
import re
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEMA = HERE / "web-editor.schema.json"
RELEASE_SCHEMA = HERE / "web-release.schema.json"
REPO = "datadrivenconstruction/OpenConstructionDesign"
PRECOMPRESS = (".wasm", ".js", ".json", ".ttf")  # the ERP serves these precompressed, it does not compress on the fly
MANIFEST = "manifest.json"
BRIDGE_MAJORS = [1]
# fetched by the page when the interface language needs them (crates/ui/src/assets.rs), not at start
ON_DEMAND = ("i18n/", "fonts/")
# compiled into the browser build: Script::always in crates/ui/src/i18n_fonts.rs, en/ru in crates/ui/build.rs
BUILT_IN_FONTS = {"NotoSansSymbols2.ttf", "NotoSansMath.ttf", "NotoSansMono.ttf", "NotoEmoji.ttf",
                  "NotoLanguageNames.ttf"}
BUILT_IN_LOCALES = {"en", "ru"}


def _is(doc, t):
    if t == "integer":
        return isinstance(doc, int) and not isinstance(doc, bool)
    if t == "number":
        return isinstance(doc, (int, float)) and not isinstance(doc, bool)
    kinds = {"object": dict, "array": list, "string": str, "boolean": bool, "null": type(None)}
    return isinstance(doc, kinds[t])


def schema_errors(doc, schema, at="", root=None):
    """Problems of `doc` under the JSON Schema subset the contract schemas use (manifest and
    bridge messages: type, const, enum, $ref, anyOf, oneOf, bounds, pattern); [] = valid."""
    root = root if root is not None else schema
    if "$ref" in schema:
        node = root
        for part in schema["$ref"].lstrip("#/").split("/"):
            node = node[part]
        return schema_errors(doc, node, at, root)
    out = []
    t = schema.get("type")
    if t is not None and not any(_is(doc, x) for x in (t if isinstance(t, list) else [t])):
        return [f"{at or '/'}: not {t}"]
    for key, need in (("anyOf", lambda n: n >= 1), ("oneOf", lambda n: n == 1)):
        if key in schema:
            n = sum(not schema_errors(doc, s, at, root) for s in schema[key])
            if not need(n):
                out.append(f"{at or '/'}: {key} matches {n} branches")
    if "const" in schema and doc != schema["const"]:
        out.append(f"{at or '/'}: must be {schema['const']!r}")
    if "enum" in schema and doc not in schema["enum"]:
        out.append(f"{at or '/'}: not one of {schema['enum']}")
    if _is(doc, "number") and doc > schema.get("maximum", doc):
        out.append(f"{at}: above {schema['maximum']}")
    if isinstance(doc, str):
        if len(doc) < schema.get("minLength", 0) or len(doc) > schema.get("maxLength", 1 << 30):
            out.append(f"{at}: length out of range")
        if "pattern" in schema and not re.search(schema["pattern"], doc):
            out.append(f"{at}: does not match {schema['pattern']}")
    if _is(doc, "number") and doc < schema.get("minimum", doc):
        out.append(f"{at}: below {schema['minimum']}")
    if isinstance(doc, list):
        if len(doc) < schema.get("minItems", 0) or len(doc) > schema.get("maxItems", 1 << 30):
            out.append(f"{at}: item count out of range")
        for i, v in enumerate(doc):
            out += schema_errors(v, schema.get("items", {}), f"{at}/{i}", root)
    if isinstance(doc, dict):
        props = schema.get("properties", {})
        for k in schema.get("required", []):
            if k not in doc:
                out.append(f"{at}/{k}: missing")
        for k, v in doc.items():
            if k in props:
                out += schema_errors(v, props[k], f"{at}/{k}", root)
            elif schema.get("additionalProperties") is False:
                out.append(f"{at}/{k}: not allowed")
    return out


def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def bundle_files(dist):
    return sorted(
        p for p in Path(dist).rglob("*") if p.is_file() and p.name != MANIFEST
    )


def assets(dist, ui):
    """Write the on-demand files into `dist`; return their paths. A locale's fragments merge in
    file-name order, later keys winning, as `i18n::load` does."""
    dist, ui = Path(dist), Path(ui)
    out = []
    for d in sorted(p for p in (ui / "data/i18n").iterdir() if p.is_dir() and p.name not in BUILT_IN_LOCALES):
        merged = {}
        for f in sorted(d.glob("*.json")):
            merged.update(json.loads(f.read_text(encoding="utf-8")))
        if not merged:
            continue
        rel = f"i18n/{d.name}.json"
        (dist / "i18n").mkdir(parents=True, exist_ok=True)
        (dist / rel).write_text(json.dumps(merged, ensure_ascii=False, separators=(",", ":"), sort_keys=True),
                                encoding="utf-8")
        out.append(rel)
    for f in sorted((ui / "assets/fonts/i18n").glob("*.ttf")):
        if f.name in BUILT_IN_FONTS:
            continue
        rel = f"fonts/{f.name}"
        (dist / "fonts").mkdir(parents=True, exist_ok=True)
        (dist / rel).write_bytes(f.read_bytes())
        out.append(rel)
    return out


def build(dist, version, entry):
    dist = Path(dist)
    files = []
    for p in bundle_files(dist):
        rel = p.relative_to(dist).as_posix()
        f = {"path": rel, "bytes": p.stat().st_size, "sha256": sha256(p)}
        if rel.startswith(ON_DEMAND):
            f["load"] = "on_demand"
        files.append(f)
    return {"schema": "ddc-web-editor/1", "version": version, "bridge": BRIDGE_MAJORS,
            "entry": entry, "files": files}


def check_files(dist, doc):
    """Problems of the files a manifest lists: each present with its size and hash."""
    out = []
    for f in doc["files"]:
        path, p = f["path"], Path(dist) / f["path"]
        if not p.is_file():
            out.append(f"{path}: missing")
        elif p.stat().st_size != f["bytes"]:
            out.append(f"{path}: {p.stat().st_size} bytes, manifest says {f['bytes']}")
        elif sha256(p) != f["sha256"]:
            out.append(f"{path}: SHA-256 differs")
    return out


def check(dist, schema=None):
    """Problems of `<dist>/manifest.json`: schema, entry listed, every file present with its size and hash."""
    dist = Path(dist)
    schema = schema or json.loads(SCHEMA.read_text(encoding="utf-8"))
    try:
        doc = json.loads((dist / MANIFEST).read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        return [f"{MANIFEST}: {e}"]
    out = schema_errors(doc, schema)
    if out:
        return out
    listed = {f["path"]: f for f in doc["files"]}
    if len(listed) != len(doc["files"]):
        out.append("/files: a path is listed twice")
    if doc["entry"] not in listed:
        out.append(f"/entry: {doc['entry']} is not among the files")
    out += check_files(dist, doc)
    on_disk = {p.relative_to(dist).as_posix() for p in bundle_files(dist)}
    for extra in sorted(on_disk - listed.keys()):
        out.append(f"{extra}: on disk but not in the manifest")
    return out


def release(dist, tag, out, repo=REPO, now=None):
    """Write `<out>/OpenConstructionDesign-<tag>-web.zip` and `<out>/latest-web.json`; return the feed."""
    dist, out = Path(dist), Path(out)
    problems = check(dist)
    if problems:
        raise ValueError("; ".join(problems))
    doc = json.loads((dist / MANIFEST).read_text(encoding="utf-8"))
    if tag != f"v{doc['version']}":
        raise ValueError(f"tag {tag} does not match manifest version {doc['version']}")
    import brotli  # MIT; only the release needs it

    out.mkdir(parents=True, exist_ok=True)
    name = f"OpenConstructionDesign-{tag}-web.zip"
    zpath = out / name
    with zipfile.ZipFile(zpath, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        z.write(dist / MANIFEST, MANIFEST)
        for f in doc["files"]:
            raw = (dist / f["path"]).read_bytes()
            z.writestr(f["path"], raw)
            if f["path"].endswith(PRECOMPRESS):
                z.writestr(f["path"] + ".br", brotli.compress(raw, quality=11, lgwin=24), zipfile.ZIP_STORED)
                z.writestr(f["path"] + ".gz", gzip.compress(raw, 9, mtime=0), zipfile.ZIP_STORED)
    base = f"https://github.com/{repo}/releases/download/{tag}/{name}"
    now = now or datetime.datetime.now(datetime.timezone.utc)
    feed = {"schema": "ddc-web-release/1", "version": doc["version"], "tag": tag, "bridge": doc["bridge"],
            "zip": {"url": base, "bytes": zpath.stat().st_size, "sha256": sha256(zpath)},
            "signature_url": base + ".minisig", "published_at": now.strftime("%Y-%m-%dT%H:%M:%SZ")}
    errors = schema_errors(feed, json.loads(RELEASE_SCHEMA.read_text(encoding="utf-8")))
    if errors:
        raise ValueError("; ".join(errors))
    (out / "latest-web.json").write_text(json.dumps(feed, indent=2) + "\n", encoding="utf-8")
    return feed


def unpack(data, encoding):
    if encoding == "br":
        import brotli

        return brotli.decompress(data)
    return gzip.decompress(data) if encoding == "gzip" else data


def site_problems(app):
    """Problems of a site folder: a file without its packed copies, a copy that is not of its file."""
    app = Path(app)
    doc = json.loads((app / "editor" / MANIFEST).read_text(encoding="utf-8"))
    out = check_files(app / "editor", doc)
    need = [app / "editor" / f["path"] for f in doc["files"] if f["path"].endswith(PRECOMPRESS)]
    need += sorted((app / "samples").glob("*.ddc"))
    want = {Path(f"{p}{ext}") for p in need for ext in (".br", ".gz")}
    have = {p for ext in (".br", ".gz") for p in app.rglob(f"*{ext}")}
    out += [f"{p.relative_to(app).as_posix()}: missing" for p in sorted(want - have)]
    for p in sorted(have):
        rel, base = p.relative_to(app).as_posix(), p.with_suffix("")
        if not base.is_file():
            out.append(f"{rel}: its file is not there")
            continue
        try:
            same = unpack(p.read_bytes(), "br" if p.suffix == ".br" else "gzip") == base.read_bytes()
        except Exception:  # each unpacker has its own error type
            same = False
        if not same:
            out.append(f"{rel}: does not unpack to its file")
    if not (app / ".htaccess").is_file():
        out.append(".htaccess: missing")
    return out


def site_plan(zpath, app):
    """What `site` is going to do with `app`: (copies to remove, copies to write). Raises before anything
    is touched unless `app` is the folder of one editor page holding the bundle of `zpath`."""
    app = Path(app).resolve()
    if app.parent == app or app == Path.home():
        raise ValueError(f"{app} is a drive or a home folder, not the folder of the editor page")
    page = app / "index.html"
    if not page.is_file() or b"editor/" not in page.read_bytes():
        raise ValueError(f"{app} has no index.html of the editor page")
    other = sorted(p.name for p in app.iterdir() if p.is_dir() and p.name not in ("editor", "samples"))
    if other:
        raise ValueError(f"{app} is not the folder of the editor page, it also holds: {', '.join(other[:5])}")
    with zipfile.ZipFile(zpath) as z:
        doc, names = json.loads(z.read(MANIFEST)), set(z.namelist())
    here = app / "editor" / MANIFEST
    if not here.is_file() or json.loads(here.read_bytes()) != doc:
        raise ValueError(f"{app}/editor is not the bundle of {zpath}")
    if not any(f["path"].endswith(".wasm") for f in doc["files"]):
        raise ValueError(f"{app}/editor has no wasm")
    problems = check_files(app / "editor", doc)
    write = [app / "editor" / (f["path"] + ext) for f in doc["files"] for ext in (".br", ".gz") if f["path"] + ext in names]
    write += [Path(f"{p}{ext}") for p in sorted((app / "samples").glob("*.ddc")) for ext in (".br", ".gz")]
    have = {p for ext in (".br", ".gz") for p in app.rglob(f"*{ext}")}
    problems += [f"{p.relative_to(app).as_posix()}: not a copy of a file packed here, remove it by hand"
                 for p in sorted(have - set(write))]
    if problems:
        raise ValueError("; ".join(problems))
    return sorted(have), write


def site(zpath, app):
    """Add the packed copies and the .htaccess to a site folder holding the same bundle in `editor/`.
    Only copies beside a file packed here are replaced; an .htaccess of another content is kept
    beside the folder."""
    import brotli

    remove, write = site_plan(zpath, app)
    app = Path(app).resolve()
    rules, ours = app / ".htaccess", (HERE / "site.htaccess").read_bytes()
    if rules.is_file() and rules.read_bytes() != ours:
        kept = app.parent / f"{app.name}.htaccess.before"
        if kept.exists():
            raise ValueError(f"{kept} is there already: the .htaccess before the last one")
        kept.write_bytes(rules.read_bytes())
    for p in remove:
        p.unlink()
    with zipfile.ZipFile(zpath) as z:
        for p in write:
            if p.parent == app / "samples":
                raw = p.with_suffix("").read_bytes()
                p.write_bytes(brotli.compress(raw, quality=11, lgwin=24) if p.suffix == ".br" else gzip.compress(raw, 9, mtime=0))
            else:
                p.write_bytes(z.read(p.relative_to(app / "editor").as_posix()))
    rules.write_bytes(ours)
    problems = site_problems(app)
    if problems:
        raise ValueError("; ".join(problems))
    return len(write)


def url_problems(app, url, version):
    """Problems of the files as the site at `url` sends them, against the folder `app`."""
    import urllib.request

    app, out = Path(app), []
    files = ["editor/ddc_web_editor_bg.wasm", "editor/ddc_web_editor.js"]
    files += [p.relative_to(app).as_posix() for p in sorted((app / "samples").glob("*.ddc"))]
    for rel in files:
        for accept in ("br, gzip", "gzip", "identity"):
            q = urllib.request.Request(f"{url}/{rel}?v={version}",
                                       headers={"Accept-Encoding": accept, "User-Agent": "ddc-site-check"})
            try:
                with urllib.request.urlopen(q, timeout=180) as r:
                    body, enc = r.read(), (r.headers.get("Content-Encoding") or "").strip().lower()
                    kind = (r.headers.get("Content-Type") or "").split(";")[0].strip().lower()
                same = enc in ("", "br", "gzip") and unpack(body, enc) == (app / rel).read_bytes()
            except Exception as e:  # network, status or unpacker
                out.append(f"{rel} [{accept}]: {e}")
                continue
            if rel.endswith(".wasm") and kind != "application/wasm":
                out.append(f"{rel} [{accept}]: sent as {kind or 'no type'}, a browser wants application/wasm")
            if enc != {"br, gzip": "br", "gzip": "gzip"}.get(accept, ""):
                out.append(f"{rel} [{accept}]: sent as {enc or 'plain'}")
            if not same:
                out.append(f"{rel} [{accept}]: {len(body)} bytes as {enc or 'plain'} are not the file")
                continue
            copy = Path(f"{app / rel}" + {"br": ".br", "gzip": ".gz"}.get(enc, ""))
            note = "" if len(body) == copy.stat().st_size else f" (the packed copy has {copy.stat().st_size}: the server packs by itself)"
            print(f"{rel} [{accept}]: {len(body)} bytes {enc or 'plain'}{note}")
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    w = sub.add_parser("write")
    w.add_argument("dist")
    w.add_argument("--version", required=True)
    w.add_argument("--entry", required=True)
    c = sub.add_parser("check")
    c.add_argument("dist")
    r = sub.add_parser("release")
    r.add_argument("dist")
    r.add_argument("--tag", required=True)
    r.add_argument("--out", default="dist/web-release")
    s = sub.add_parser("assets")
    s.add_argument("dist")
    s.add_argument("--ui", default=str(HERE.parent.parent / "crates/ui"))
    t = sub.add_parser("site")
    t.add_argument("zip")
    t.add_argument("app")
    t.add_argument("--dry", action="store_true", help="check and print what would be done, change nothing")
    k = sub.add_parser("site-check")
    k.add_argument("app")
    k.add_argument("--url")
    k.add_argument("--version", default="")
    a = ap.parse_args(argv)
    if a.cmd == "site-check":
        problems = site_problems(a.app) or (url_problems(a.app, a.url.rstrip("/"), a.version) if a.url else [])
        for p in problems:
            print(p, file=sys.stderr)
        if not problems:
            print(f"site-check ok: {a.url or a.app}")
        return 1 if problems else 0
    if a.cmd == "site":
        try:
            if a.dry:
                remove, write = site_plan(a.zip, a.app)
                for p in remove:
                    print(f"would remove {p}")
                for p in write:
                    print(f"would write {p}")
                print(f"site dry run: {len(remove)} removed, {len(write)} written, then .htaccess; nothing changed")
                return 0
            n = site(a.zip, a.app)
        except (ValueError, OSError) as e:
            print(e, file=sys.stderr)
            return 1
        print(f"site ok: {a.app}, {n} packed copies")
        return 0
    if a.cmd == "assets":
        paths = assets(a.dist, a.ui)
        size = sum((Path(a.dist) / p).stat().st_size for p in paths)
        print(f"assets ok: {len(paths)} on-demand files, {size} bytes")
        return 0
    if a.cmd == "release":
        try:
            feed = release(a.dist, a.tag, a.out)
        except (ValueError, OSError) as e:
            print(e, file=sys.stderr)
            return 1
        print(f"release ok: {feed['zip']['url'].rsplit('/', 1)[1]}, {feed['zip']['bytes']} bytes")
        return 0
    if a.cmd == "write":
        doc = build(a.dist, a.version, a.entry)
        (Path(a.dist) / MANIFEST).write_text(json.dumps(doc, indent=2) + "\n", encoding="utf-8")
    problems = check(a.dist)
    for p in problems:
        print(p, file=sys.stderr)
    if not problems:
        doc = json.loads((Path(a.dist) / MANIFEST).read_text(encoding="utf-8"))
        total = sum(f["bytes"] for f in doc["files"])
        print(f"manifest ok: {len(doc['files'])} files, {total} bytes, entry {doc['entry']}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
