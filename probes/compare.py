# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Names every difference between the pictures written with FXC and with DXC."""
import os, sys

a, b = sys.argv[1], sys.argv[2]
for n in sorted(set(os.listdir(a)) | set(os.listdir(b))):
    pa, pb = os.path.join(a, n), os.path.join(b, n)
    if not (os.path.isfile(pa) and os.path.isfile(pb)):
        print("golden:", n, "written by one compiler only")
        continue
    x, y = open(pa, "rb").read(), open(pb, "rb").read()
    if x == y:
        print("golden:", n, "identical")
    elif n.endswith(".rgba") and len(x) == len(y):
        d = [max(abs(x[i + k] - y[i + k]) for k in range(4)) for i in range(0, len(x), 4)]
        print("golden: %s differs: mean step %.3f, max %d, %d of %d pixels differ, %d over 12" % (
            n, sum(abs(p - q) for p, q in zip(x, y)) / len(x), max(d), sum(v > 0 for v in d), len(d), sum(v > 12 for v in d)))
    else:
        print("golden:", n, "differs in bytes: %d and %d" % (len(x), len(y)))
