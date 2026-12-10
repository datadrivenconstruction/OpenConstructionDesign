#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Scan the packages of a GitHub release with ClamAV (and VirusTotal when VT_API_KEY is set)
# and upload AV-SCAN.txt to the release. Needs: gh, clamav, jq, curl, sha256sum.
# Usage: tools/av_scan_release.sh <tag> [repo]     env: GH_TOKEN, VT_API_KEY (optional)
# A clean file is uploaded only when nothing was found. On a finding any older AV-SCAN.txt
# is removed from the release and the script exits 1.
set -uo pipefail
TAG=${1:?tag}; REPO=${2:-${GITHUB_REPOSITORY:-datadrivenconstruction/OpenConstructionDesign}}
W=$(mktemp -d); D="$W/pkg"; mkdir -p "$D"; OUT="$W/AV-SCAN.txt"
gh release download "$TAG" -R "$REPO" -D "$D" --pattern '*' --skip-existing || { echo "download failed"; exit 1; }
rm -f "$D/AV-SCAN.txt"
[ -n "$(ls -A "$D")" ] || { echo "release $TAG has no files"; exit 1; }
if ! command -v clamscan >/dev/null; then sudo apt-get update -qq && sudo apt-get install -y -qq clamav >/dev/null; fi
sudo systemctl stop clamav-freshclam 2>/dev/null || true
sudo freshclam --quiet || { echo "freshclam failed"; exit 1; }
VER=$(clamscan --version)
clamscan -r --infected --no-summary "$D" > "$W/clam.log" 2>&1; rc=$?
cat "$W/clam.log"
# rc 0 clean, 1 infected, anything else is a scan error: never report either as clean
case $rc in 0) result=clean;; 1) result=INFECTED;; *) result=ERROR;; esac
{
  echo "OCD-AV-SCAN 1"
  echo "tag: $TAG"
  echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "clamav: $VER"
  echo "result: $result"
} > "$OUT"
vt_any=0
for f in "$D"/*; do
  n=$(basename "$f"); h=$(sha256sum "$f" | cut -d' ' -f1)
  if grep -qF "$f:" "$W/clam.log"; then r="FOUND"; else r=OK; fi
  line="file: $n | clamav=$r | sha256=$h"
  if [ -n "${VT_API_KEY:-}" ]; then
    a="x-apikey: $VT_API_KEY"; api=https://www.virustotal.com/api/v3
    code=$(curl -sS -o "$W/vt.json" -w '%{http_code}' -H "$a" "$api/files/$h")
    if [ "$code" = 404 ]; then
      url=$(curl -sS -H "$a" "$api/files/upload_url" | jq -r .data)
      id=$(curl -sS -H "$a" --form "file=@$f" "$url" | jq -r .data.id)
      if [ -n "$id" ] && [ "$id" != null ]; then
        for _ in $(seq 1 40); do
          st=$(curl -sS -H "$a" "$api/analyses/$id" | jq -r .data.attributes.status); [ "$st" = completed ] && break; sleep 30
        done
        code=$(curl -sS -o "$W/vt.json" -w '%{http_code}' -H "$a" "$api/files/$h")
      fi
    fi
    if [ "$code" = 200 ] && jq -e '.data.attributes.last_analysis_stats' "$W/vt.json" >/dev/null; then
      m=$(jq '.data.attributes.last_analysis_stats | .malicious + .suspicious' "$W/vt.json")
      t=$(jq '.data.attributes.last_analysis_stats | .malicious + .suspicious + .harmless + .undetected' "$W/vt.json")
      line="$line | vt=$m/$t | vt_url=https://www.virustotal.com/gui/file/$h"
      vt_any=1
    else
      line="$line | vt=unavailable"
    fi
  fi
  echo "$line" >> "$OUT"
done
echo "virustotal: $([ $vt_any = 1 ] && echo yes || echo no)" >> "$OUT"
cat "$OUT"
if [ "$result" != clean ]; then
  gh release delete-asset "$TAG" AV-SCAN.txt -R "$REPO" -y 2>/dev/null || true
  echo "AV scan result: $result. No AV-SCAN.txt published."; exit 1
fi
gh release upload "$TAG" "$OUT" -R "$REPO" --clobber
