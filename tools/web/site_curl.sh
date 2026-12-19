#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Asks a web server for the editor's files with curl, as a browser with brotli, one with gzip and one
# with neither would, and compares encoding, type and content. It only reads.
#   bash tools/web/site_curl.sh <url of the editor page> <the same folder here> [version]
set -euo pipefail
URL="${1%/}"; DIR="$2"; V="${3:-1}"
PY="${PYTHON:-python3}"
W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
bad=0
head_of() { tr -d '\r' < "$W/h" | awk -F': ' -v k="$1" 'tolower($1)==k {v=$2} END {print v}'; }
get() { # path, Accept-Encoding, expected Content-Encoding, expected type
  local code enc type r=ok
  code=$(curl -sS --max-time 300 -D "$W/h" -o "$W/b" -w '%{http_code}' -H "Accept-Encoding: $2" "$URL/$1?v=$V") || code=000
  enc=$(head_of content-encoding); type=$(head_of content-type)
  [ "$code" = 200 ] || r="WRONG status"
  [ "$enc" = "$3" ] || r="WRONG encoding"
  [[ -z "$4" || "$type" == $4* ]] || r="WRONG type"
  if [ "$r" = ok ]; then
    "$PY" - "$W/b" "$DIR/$1" "$enc" <<'P' || r="WRONG content"
import gzip, sys
got, want = (open(p, "rb").read() for p in sys.argv[1:3])
if sys.argv[3] == "br":
    import brotli
    got = brotli.decompress(got)
elif sys.argv[3] == "gzip":
    got = gzip.decompress(got)
sys.exit(got != want)
P
  fi
  [ "$r" = ok ] || bad=1
  echo "$r: $1 [$2] $code, $(stat -c %s "$W/b" 2>/dev/null || echo 0) bytes, encoding '$enc', type '$type'"
}
sample=$(cd "$DIR" && ls samples/*.ddc | head -1)
for e in "br, gzip|br" "gzip|gzip" "identity|"; do
  IFS='|' read -r accept enc <<< "$e"
  get editor/ddc_web_editor_bg.wasm "$accept" "$enc" application/wasm
  get editor/ddc_web_editor.js "$accept" "$enc" "*/*javascript"
  get editor/i18n/de.json "$accept" "$enc" application/json
  get "$sample" "$accept" "$enc" ""
done
exit $bad
