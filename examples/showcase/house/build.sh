#!/bin/sh
# usage: build.sh <house|section|joint|detail|plan> <out.ddc> [extra ddc params]; DDC = path of ddc
D=${DDC:-ddc}; HERE=$(cd "$(dirname "$0")" && pwd)
view=$1; out=$2; shift 2
case $view in
joint|detail) stages=0 ;;
plan) stages="3 4" ;;
*) stages="1 2 3 4" ;;
esac
rm -f "$out"
for s in $stages; do
  if [ -f "$out" ]; then
    $D run "$out" "$HERE/house.lua" --out "$out.next.ddc" --allow-many --force --param view=$view --param stage=$s "$@" 2>&1 | grep -E "^ok|error|hint"
    mv -f "$out.next.ddc" "$out" || exit 1
  else
    $D run --new "$HERE/house.lua" --out "$out" --allow-many --param view=$view --param stage=$s "$@" 2>&1 | grep -E "^ok|error|hint"
  fi
done
