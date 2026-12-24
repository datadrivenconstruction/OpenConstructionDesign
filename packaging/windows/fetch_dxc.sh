#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Puts dxcompiler.dll and dxil.dll of the pinned official release into <dir>; any checksum mismatch fails.
#   bash packaging/windows/fetch_dxc.sh <dir>
set -euo pipefail
dir="${1:?usage: fetch_dxc.sh <dir>}"
url="https://github.com/microsoft/DirectXShaderCompiler/releases/download/v1.10.2611/dxc_2026_11_26.zip"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
curl -sSfL --retry 3 -o "$tmp/dxc.zip" "$url"
echo "c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113 *$tmp/dxc.zip" | sha256sum -c --quiet
7z e -y "$tmp/dxc.zip" -o"$tmp/x" bin/x64/dxcompiler.dll bin/x64/dxil.dll > /dev/null
(cd "$tmp/x" && sha256sum -c --quiet <<SUMS
518cca724267f5d89e1ab5610b70cdcb29311ed65bb9f20ce956f451e7245238 *dxcompiler.dll
5f85c590a2580c261c8969d1667b8ffeb9bd4bb4e983e067ec880ae4e7039b85 *dxil.dll
SUMS
)
mkdir -p "$dir"
cp "$tmp/x/dxcompiler.dll" "$tmp/x/dxil.dll" "$dir/"
