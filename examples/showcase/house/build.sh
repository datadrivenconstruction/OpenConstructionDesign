#!/bin/sh
# usage: build.sh <view> <out.ddc> [extra ddc params]
D=${DDC:-ddc}; HERE=$(cd "$(dirname "$0")" && pwd)
view=$1; out=$2; shift 2
case $view in
joint|detail) $D run --new "$HERE/house.lua" --out $out --force --allow-many --param view=$view "$@" 2>&1 | grep -E "^ok|error|hint" ;;
*) $D run --new "$HERE/house.lua" --out $out --force --allow-many --param view=$view --param stage=1 "$@" 2>&1 | grep -E "^ok|error|hint"
   for s in 2 3 4; do rm -f step.ddc; $D run $out "$HERE/house.lua" --out step.ddc --allow-many --param view=$view --param stage=$s "$@" 2>&1 | grep -E "^ok|error|hint"; mv -f step.ddc $out; done ;;
esac
