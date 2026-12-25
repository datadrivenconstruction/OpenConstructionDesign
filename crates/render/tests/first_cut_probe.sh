#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Runs v2.1.1, join 3 and this branch in turn, the order reversed every other round.
#   bash first_cut_probe.sh plain|real
style="${1:?plain|real}"
mkdir -p out
backend=vulkan
[ "$RUNNER_OS" = Windows ] && backend=dx12
for round in 1 2 3 4 5 6; do
  order="v2.1.1 join3 native"
  [ $((round % 2)) = 0 ] && order="native join3 v2.1.1"
  for label in $order; do
    exe=bin/native.exe
    [ $label = v2.1.1 ] && exe=bin/p211.exe
    [ $label = join3 ] && exe=bin/join3.exe
    env PROBE_LABEL=$label PROBE_ROUND=r$round PROBE_STYLE="$style" WGPU_BACKEND=$backend \
      "$exe" --nocapture --test-threads=1 2>&1 | grep -E "^probe|panicked|error" | tee -a "out/$style.txt"
  done
done
