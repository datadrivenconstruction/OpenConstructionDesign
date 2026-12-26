# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# measure.sh BIN SAMPLES WIDTH HEIGHT: every program and variant in turn, the second turn backwards.
# SCENE elements, TURNS turns, SHOTS frames measured per phase, ONLY names to keep.
B=$1; export WGPU_BACKEND=dx12
one() { # name program edges [switch=value ...]
  n=$1; p=$2; e=$3; shift 3
  case " ${ONLY:-$n} " in *" $n "*) ;; *) return ;; esac
  env "$@" timeout "${LIMIT:-240}" "$B/$p.exe" "$n" "${SCENE:-20000}" "$S" "$e" "$W" "$H" "${SHOTS:-2}" || echo "FRAMES $n samples=$S no result, exit $?"
}
S=$2; W=$3; H=$4
v() { one "$1" main "$3" PROBE_ALL=1 "PROBE_MESH=$B/sh/$2.wgsl"; }
list="parent first main all before gate nodepth noreads neither nothing repair join joincull joinlists parent-off first-off all-off gate-off flatseen-off oldsun-off joincull-off"
back=""; for k in $list; do back="$k $back"; done
t=0
while [ $t -lt "${TURNS:-2}" ]; do
  t=$((t+1)); if [ $((t%2)) = 1 ]; then o=$list; else o=$back; fi
  for k in $o; do case $k in
    parent|first) one $k $k 1 X=1;;
    before) one $k before 1 PROBE_ALL=1;;
    gate) one $k gate 1 PROBE_ALL=1;;
    gate-off) one $k gate 0 PROBE_ALL=1;;
    parent-off) one $k parent 0 X=1;;
    first-off) one $k first 0 X=1;;
    main) one $k main 1 X=1;;
    all) v $k base 1;;
    all-off) v $k base 0;;
    *-off) case $k in joincull-off) one $k join 0 PROBE_CULL=1;; *) v $k "${k%-off}" 0;; esac;;
    join) one $k join 1 X=1;;
    joincull) one $k join 1 PROBE_CULL=1;;
    joinlists) one $k join 1 PROBE_CULL=1 PROBE_EDGE_LISTS=1;;
    *) v $k $k 1;;
  esac; done
done
