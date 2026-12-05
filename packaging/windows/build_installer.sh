#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
# build_installer.sh <version> <dir with ddc-app.exe and ddc.exe> <out dir>  (Git Bash on Windows, Inno Setup 6)
set -e
export MSYS2_ARG_CONV_EXCL='*'
iscc=$(command -v ISCC.exe || true)
[ -n "$iscc" ] || iscc="/c/Program Files (x86)/Inno Setup 6/ISCC.exe"
[ -x "$iscc" ] || { choco install innosetup -y --no-progress > /dev/null; iscc="/c/Program Files (x86)/Inno Setup 6/ISCC.exe"; }
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$3"
src=$(cd "$2" && pwd); out=$(cd "$3" && pwd)
"$iscc" "/DAppVersion=$1" "/DSourceDir=$(cygpath -w "$src")" "/DOutDir=$(cygpath -w "$out")" "$(cygpath -w "$here/ddc.iss")"
