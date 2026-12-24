#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Runs bin/p210.exe (v2.1.0), bin/p211.exe (2.1.1) and bin/p212.exe (this branch) for one style.
#   bash first_cut_probe.sh plain|real
style="${1:?plain|real}"
mkdir -p out
backends=vulkan
[ "$RUNNER_OS" = Windows ] && backends=dx12
for backend in $backends; do
  for round in cold warm; do
    for label in v2.1.0 2.1.1 2.1.2; do
      exe=bin/p212.exe
      [ $label = v2.1.0 ] && exe=bin/p210.exe
      [ $label = 2.1.1 ] && exe=bin/p211.exe
      env PROBE_LABEL=$label PROBE_ROUND=$round PROBE_STYLE="$style" WGPU_BACKEND=$backend \
        "$exe" --nocapture --test-threads=1 2>&1 | grep -E "^probe|panicked|error" | tee -a "out/$style.txt"
    done
  done
done
