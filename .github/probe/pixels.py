# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""pixels.py DIR...: every picture against the first one, and the seven pixels of the open case."""
import os, sys
import variants as V
AT = [(51, 470), (64, 476), (77, 482), (296, 583), (309, 589), (322, 595), (335, 601)]
ref = None
for d in sys.argv[1:]:
    w, h, x = V.ppm(d + "/covered_top_s4.ppm")
    ref = ref or x
    n = sum(1 for k in range(0, len(x), 3) if x[k:k + 3] != ref[k:k + 3])
    print("FORM %-24s %6d differ |" % (os.path.basename(d), n), " ".join("%d,%d,%d" % tuple(x[(b * w + a) * 3:(b * w + a) * 3 + 3]) for a, b in AT))
