#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Checks a built package (unpacked zip or installed folder): dxcompiler.dll, no dxil.dll, its licence text.
#   bash packaging/windows/check_dxc_notices.sh <dir>
set -euo pipefail
dir="${1:?usage: check_dxc_notices.sh <dir>}"
[ -f "$dir/dxcompiler.dll" ] || { echo "$dir: dxcompiler.dll missing"; exit 1; }
[ ! -e "$dir/dxil.dll" ] || { echo "$dir: dxil.dll must not ship"; exit 1; }
need() { grep -qF "$2" "$dir/$1" || { echo "$dir/$1: '$2' missing"; exit 1; }; }
need THIRD_PARTY_LICENSES.txt "DirectX Shader Compiler, dxcompiler.dll"
# the licence's own words, not only the heading
need THIRD_PARTY_LICENSES.txt "University of Illinois/NCSA"
need THIRD_PARTY_LICENSES.txt "Redistributions in binary form must reproduce the above copyright notice"
# within the DXC section only: other packages carry the Apache text too
section=$(tr -d '\r' < "$dir/THIRD_PARTY_LICENSES.txt" | awk '/^DirectX Shader Compiler, dxcompiler.dll/{f=1} /^Lua 5/{f=0} f')
for part in "SPIRV-Tools, compiled into" "Apache License" "TERMS AND CONDITIONS FOR USE" \
    "SPIRV-Headers, compiled into" "The Khronos Group" "lib/Miniz" "Henry Spencer" "Unicode, Inc."; do
    grep -qF "$part" <<<"$section" || { echo "$dir: '$part' missing in the DXC licence section"; exit 1; }
done
need NOTICE "dxcompiler.dll"
echo "$dir: DXC library and licence text present"
