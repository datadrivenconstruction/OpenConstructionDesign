#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Runs bin/p210.exe and bin/p211.exe (also with every program from the start) for one style.
#   bash first_cut_probe.sh plain|real
style="${1:?plain|real}"
mkdir -p out
for backend in dx12 vulkan; do
  for round in cold warm; do
    for label in v2.1.0 2.1.1 2.1.1-full; do
      exe=bin/p211.exe
      [ $label = v2.1.0 ] && exe=bin/p210.exe
      full=()
      [ $label = 2.1.1-full ] && full=(PROBE_FULL=1)
      env "${full[@]}" PROBE_LABEL=$label PROBE_ROUND=$round PROBE_STYLE="$style" WGPU_BACKEND=$backend \
        "$exe" --nocapture --test-threads=1 2>&1 | grep -E "^probe|panicked|error" | tee -a "out/$style.txt"
    done
  done
done
