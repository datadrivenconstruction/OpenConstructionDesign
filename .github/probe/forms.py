# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""forms.py MAIN GATE OUT: the same edge shader in several forms, to find which one moves a pixel."""
import os, re, sys
import variants as V
main, gate = (open(t + "/crates/render/src/mesh.wgsl", encoding="utf-8", newline="").read().replace("\r\n", "\n") for t in sys.argv[1:3])
fewer = V.repair(main)
CALL = "    if (i.clip.z >= gate) { o.depth = line_depth(i, px); }\n"
END = "    if (o.depth <= 0.0) { discard; } else { o.color = line_ink_at(i, px_m); }\n"
def path(s):
    a = s.index("fn line_depth("); b = s.index("\n}\n", a); n = [0]
    def one(m):
        n[0] += 1
        return "path = %du; return " % n[0]
    s = s[:a] + "var<private> path: u32 = 0u;\n" + re.sub(r"return (?=[0-9mz])", one, s[a:b]) + s[b:]
    assert n[0] == 6, n
    c = "vec4<f32>(f32(path & 1u), f32((path >> 1u) & 1u), f32(path >> 2u), 1.0)"
    return V.sub(s, "o.color = line_ink_at(i, px_m);", "o.color = %s;" % c)
f = {"main": main, "fewer": fewer, "gate": gate}
f["gate_read_only"] = V.sub(gate, CALL, "    o.depth = line_depth(i, px);\n    if (gate > 2.0) { o.depth = 0.0; }\n")
f["gate_after"] = V.sub(gate, CALL, "    o.depth = line_depth(i, px);\n    if (i.clip.z < gate) { o.depth = 0.0; }\n")
f["gate_nested"] = V.sub(V.sub(gate, CALL, "    if (i.clip.z < gate) { discard; } else {\n    o.depth = line_depth(i, px);\n"), END, END + "    }\n")
f["fewer_ink_first"] = V.sub(V.sub(fewer, "    o.depth = line_depth(i, px);\n", "    o.color = line_ink_at(i, px_m);\n    o.depth = line_depth(i, px);\n"), " else { o.color = line_ink_at(i, px_m); }", "")
f["gate_ink_first"] = V.sub(V.sub(gate, CALL, "    o.color = line_ink_at(i, px_m);\n" + CALL), " else { o.color = line_ink_at(i, px_m); }", "")
f["path_fewer"], f["path_gate"] = path(fewer), path(gate)
os.makedirs(sys.argv[3], exist_ok=True)
for k, s in f.items():
    open("%s/%s.wgsl" % (sys.argv[3], k), "w", encoding="utf-8", newline="\n").write(s)
