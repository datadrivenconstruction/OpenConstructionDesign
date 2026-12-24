# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Give the named materials of the house their built-in textures and surface values.
import json, os, subprocess, sys, shutil
D = os.environ.get("DDC", "ddc")
lua = open(os.path.join(os.path.dirname(__file__), "house.lua"), encoding="utf-8").read()
import re
names = re.findall(r'"([A-Z][A-Za-z ]+ #[0-9A-Fa-f]{6})"', lua)
def look(n):
    k = n.split(" #")[0].lower()
    if "worktop" in k: return dict(roughness=0.3, metallic=0.0)
    if "softwood" in k or "pine" in k or "paint osb" in k: return dict(roughness=0.75)
    if "silvered" in k or "weathered" in k or "honey" in k or "soffit" in k:
        return dict(roughness=0.7)
    if any(w in k for w in ("oak", "batten", "stud")):
        return dict(look="timber", texture="wood", tile=1.6, roughness=0.65)
    if "concrete" in k: return dict(look="concrete", texture="concrete", tile=1.8, roughness=0.8)
    if k == "gravel": return dict(texture="gravel", tile=0.6, roughness=0.95)
    if k == "grass": return dict(look="grass", texture="grass", tile=2.0, roughness=1.0)
    if "rock" in k: return dict(texture="stone", tile=0.8, roughness=0.95)
    if "stone" in k: return dict(texture="stone", tile=1.2, roughness=0.35)
    if k in ("coating dark", "coating flashing"): return dict(metallic=0.75, roughness=0.38)
    if k in ("coating stainless", "coating galvanised"): return dict(metallic=0.95, roughness=0.28)
    if "wool" in k and "mineral" in k: return dict(texture="insulation", tile=0.5, roughness=1.0)
    if "osb" in k: return dict(texture="wood", tile=0.35, roughness=0.8)
    return None
src = sys.argv[1]
for n in names:
    a = look(n)
    if not a: continue
    a.update(name=n, color="#" + n.split("#")[1], title="look of " + n.split(" #")[0])
    tmp = src + ".tmp"
    r = subprocess.run([D, "tool", "set_material", json.dumps(a), "--project", src, "--out", tmp, "--force"],
                       capture_output=True, text=True)
    if os.path.exists(tmp): os.replace(tmp, src)
    else: print(n, r.stdout[-200:], r.stderr[-200:])
print("done", len(names))
