-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
-- Long-span steel hall: welded and bolted trusses on rolled columns, purlins, bracing, crane runway,
-- sandwich cladding, glazed gable, and its joints. Geometry demonstration only, not a structural design.
--   ddc run --new examples/showcase/steel/steel_hall.lua --out hall.ddc
-- other scenes: --param scene=2 (3, 4, 5)
-- scene: 1 hall, 2 truss node on trestles, 3 column base with the foundation cut open,
--        5 beam to column end plate joint,
--        4 the node laid flat for its drawing: ddc tool --batch drawing.json --project d.ddc --out drawing.ddc

local scene   = param("scene", 1, {min = 1, max = 5})
local span    = param("span", "36 m", {min = "18 m", max = "48 m"})
local bay     = param("bay", "6 m", {min = "4 m", max = "9 m"})
local bays    = param("bays", 10, {min = 3, max = 14})
local zb      = param("bottom_chord", "10 m", {min = "7 m", max = "14 m"})
local depth   = param("eaves_depth", "2 m", {min = "1.2 m", max = "3.5 m"})
local slope   = param("roof_slope", 0.06, {min = 0.02, max = 0.2})
local panels  = param("panels", 12, {min = 6, max = 16})
local glazing = param("gable_glazed", 0.35, {min = 0, max = 1}) -- gable being glazed from the left
local roofed  = param("roof_from", 3, {min = 0, max = 14})   -- bays left open, under construction
local detail  = param("full_frames", 15, {min = 0, max = 15}) -- frames with every bolt and weld, fewer for a light model or a hall of more than ten bays

-- "coating" picks the plain paint look; the close-up studies wear a lighter primer so that edges read
local close = scene == 2 or scene == 3 or scene == 5
local function coat(rgb) return (close and "enamel " or "steel coating ") .. rgb end
material{name = "enamel", roughness = 0.45, metallic = 0.15}
material{name = "zn", roughness = 0.42, metallic = 0.6}
material{name = "cem", roughness = 0.95, metallic = 0}
material{name = "glass", opacity = 0.02, roughness = 0.02, metallic = 0}
material{name = "steel coating", roughness = 0.42, metallic = 0.2}
material{name = "zinc coating", roughness = 0.5, metallic = 0.45}
local function zinc(rgb) return (close and "zn " or "zinc coating ") .. rgb end
local PAINT, GALV = coat(scene == 1 and "#46505a" or (scene == 2 or scene == 5) and "#5d7285" or "#98a6b4"), zinc((scene == 2 or scene == 5) and "#9aa1a7" or (scene == 3 and "#a3aab0" or "#c2c7cb"))
local WASH = zinc((scene == 2 or scene == 5) and "#80878e" or "#90969c")
local CRANE = coat("#c9992c")
material{name = "weld coating", roughness = 0.42, metallic = 0.2}
local WELD = scene == 1 and "weld coating #505963" or scene == 3 and coat("#7f8c99") or close and coat("#54687a") or "weld coating #54687a"
local SKIN, CORE = "aluminium #d8d9d5", "insulation #c9b98a"
-- "coating" again: the concrete textures of 2.1.0 are too coarse for a close view
material{name = "concrete coating", roughness = 0.9, metallic = 0}
local CONC, GROUT = close and "cem #aaa79f" or "concrete coating #a9a69f", close and "cem #d6d2c6" or "grout coating #d4d1c8"
local GLASS, GASKET, BAR = "glass #b9d0da", "rubber #222326", coat("#6d5f58")

local V = vec3
local X, Y, Z = V(1, 0, 0), V(0, 1, 0), V(0, 0, 1)
local pi, cos, sin, sqrt = math.pi, math.cos, math.sin, math.sqrt

-- ------------------------------------------------------------------ geometry helpers
-- emit() makes a part, or records it while a repeated assembly is collected for place()
local record
-- class: the material of a part that is not a member of the frame, together with its IFC class
local function covering(mat, kind) return {material = mat, ifc = "IfcCovering", predefined = kind} end
local ROOFING, CLADDING, JOINT = covering(SKIN, "ROOFING"), covering(SKIN, "CLADDING"), covering(coat("#a4a7a6"), "CLADDING")
local function emit(name, form, mat, class)
  if record then record[#record + 1] = {name = name, form = form, material = mat, class = class} else part(name, form, class or mat) end
end
-- a recorded assembly placed at a point; place() would drop the classes
local function put(name, list, at)
  local m = translate(at)
  group(name, function()
    for _, f in ipairs(list) do part(f.name, transform(f.form, m), f.class or f.material) end
  end)
end
local function unit(v) return v:unit() end
local function frame(z) -- the section axes extrude() uses for direction z
  local x = Z:cross(z)
  if x:length() < 1e-9 then x = X else x = unit(x) end
  return x, z:cross(x)
end
-- prism: a planar polygon of 3D points pushed along vector w
-- hole radii for M12, M20 and M24: 14, 22 and 26 mm, a hair more so that the clearance is not under 1 mm
local HOLE12, HOLE20, HOLE24 = 0.00715, 0.01115, 0.01305
-- outline with round holes {u, v, r}: each is opened to its nearest edge by a hairline slit that
-- keeps clear of the other holes and slits
local function side(p, q, x, y) return (q[1] - p[1]) * (y - p[2]) - (q[2] - p[2]) * (x - p[1]) end
local function drilled(p, holes)
  local area, n, seg = 0, #p, close and 32 or 12
  for i = 1, n do area = area + p[i][1] * p[i % n + 1][2] - p[i % n + 1][1] * p[i][2] end
  local o, edges, done = {}, {}, {}
  for i = 1, n do o[i] = area > 0 and p[i] or p[n + 1 - i] end
  for i = 1, n do
    local a, b = o[i], o[i % n + 1]
    local len = sqrt((b[1] - a[1]) ^ 2 + (b[2] - a[2]) ^ 2)
    edges[i] = {a = a, ex = (b[1] - a[1]) / len, ey = (b[2] - a[2]) / len, len = len, cuts = {}}
  end
  local function free(e, h, t, dist)
    for _, k in ipairs(holes) do
      local x, y = k[1] - e.a[1], k[2] - e.a[2]
      if k ~= h and math.abs(x * e.ex + y * e.ey - t) < k[3] + 0.001 and y * e.ex - x * e.ey < dist then return false end
    end
    local f = {e.a[1] + e.ex * t, e.a[2] + e.ey * t}
    for _, c in ipairs(done) do
      if side(f, h, c.f[1], c.f[2]) * side(f, h, c.h[1], c.h[2]) < 0 and side(c.f, c.h, f[1], f[2]) * side(c.f, c.h, h[1], h[2]) < 0 then return false end
    end
    return true, f
  end
  for _, h in ipairs(holes) do
    local best, at
    for _, e in ipairs(edges) do
      local x, y = h[1] - e.a[1], h[2] - e.a[2]
      local dist = y * e.ex - x * e.ey
      if dist > h[3] and (not best or dist < best.dist) then
        local t = x * e.ex + y * e.ey
        if t > 0.002 and t < e.len - 0.002 then
          local ok, f = free(e, h, t, dist)
          if ok then best, at = {t = t, dist = dist, h = h, f = f}, e end
        end
      end
    end
    if not best then error("drilled: a hole has no way to an edge of its plate") end
    done[#done + 1] = best
    table.insert(at.cuts, best)
  end
  local q, g = {}, 0.00015
  for i, l in ipairs(edges) do
    q[#q + 1] = o[i]
    table.sort(l.cuts, function(a, b) return a.t < b.t end)
    for _, c in ipairs(l.cuts) do
      local r = c.h[3] / cos(pi / seg)
      local e = math.asin(g / r)
      local w, step = math.atan(-l.ex, l.ey) - e, (2 * pi - 2 * e) / seg
      q[#q + 1] = {c.f[1] - l.ex * g, c.f[2] - l.ey * g}
      for k = 0, seg do q[#q + 1] = {c.h[1] + r * cos(w - k * step), c.h[2] + r * sin(w - k * step)} end
      q[#q + 1] = {c.f[1] + l.ex * g, c.f[2] + l.ey * g}
    end
  end
  return q
end
-- holes: list of {point on the axis, radius}
local function prism(name, pts, w, mat, class, holes)
  local z = unit(w)
  local x, y = frame(z)
  local o, p = pts[1], {}
  for i = 1, #pts do
    local d = pts[i] - o
    p[i] = {d:dot(x), d:dot(y)}
  end
  if holes and #holes > 0 then
    local h = {}
    for i, k in ipairs(holes) do h[i] = {(k[1] - o):dot(x), (k[1] - o):dot(y), k[2]} end
    p = drilled(p, h)
  end
  return emit(name, extrude(profile.polygon(p), o, o + w), mat, class)
end
-- the same, given the mid plane: thickness t centred on the points
local function plate_(name, pts, n, t, mat, holes)
  local q = {}
  for i = 1, #pts do q[i] = pts[i] - n * (t / 2) end
  return prism(name, q, n * t, mat, nil, holes)
end
-- a section outline (list of {u, v}) from a to b, u towards ex, v towards ey; the profile is kept
local profiles, mirrored = {}, {}
local function bar(name, outline, a, b, ex, ey, mat, class)
  local z = unit(b - a)
  local x, y = frame(z)
  local cache, sign = profiles, 1
  if ey:dot(z:cross(ex)) < 0 then cache, sign = mirrored, -1 end
  local prof = cache[outline]
  if not prof then
    local pts = {}
    for i = 1, #outline do pts[i] = {outline[i][1], sign * outline[i][2]} end
    prof = profile.polygon(pts)
    cache[outline] = prof
  end
  return emit(name, extrude(prof, a, b, math.atan(ex:dot(y), ex:dot(x))), mat, class)
end
local function arcpts(p, cu, cv, r, a0, a1, n)
  for i = 0, n do
    local a = a0 + (a1 - a0) * i / n
    p[#p + 1] = {cu + r * cos(a), cv + r * sin(a)}
  end
end
-- rolled I / H section with the root radius r
local function isec(h, b, tw, tf, r)
  local p, hh, bb, w = {}, h / 2, b / 2, tw / 2
  p[#p + 1] = {-bb, -hh}; p[#p + 1] = {bb, -hh}; p[#p + 1] = {bb, -hh + tf}
  arcpts(p, w + r, -hh + tf + r, r, -pi / 2, -pi, 6)
  arcpts(p, w + r, hh - tf - r, r, pi, pi / 2, 6)
  p[#p + 1] = {bb, hh - tf}; p[#p + 1] = {bb, hh}; p[#p + 1] = {-bb, hh}; p[#p + 1] = {-bb, hh - tf}
  arcpts(p, -w - r, hh - tf - r, r, pi / 2, 0, 6)
  arcpts(p, -w - r, -hh + tf + r, r, 0, -pi / 2, 6)
  p[#p + 1] = {-bb, -hh + tf}
  return p
end
-- hollow square / rectangle: outer radius 2t, inner t; one hairline seam on the bottom face
-- facets per corner: two on the drawing sheet, so the corner lines are drawn
local corner = scene == 4 and 2 or 5
local function rhs(h, b, t)
  local p, ro, ri, s = {}, 2 * t, t, 0.0001
  local function ring(hh, bb, r, rev)
    local c = {{bb - r, -hh + r, -pi / 2}, {bb - r, hh - r, 0}, {-bb + r, hh - r, pi / 2}, {-bb + r, -hh + r, pi}}
    if not rev then
      p[#p + 1] = {s, -hh}
      for i = 1, 4 do arcpts(p, c[i][1], c[i][2], r, c[i][3], c[i][3] + pi / 2, corner) end
      p[#p + 1] = {-s, -hh}
    else
      p[#p + 1] = {-s, -hh}
      for i = 4, 1, -1 do arcpts(p, c[i][1], c[i][2], r, c[i][3] + pi / 2, c[i][3], corner) end
      p[#p + 1] = {s, -hh}
    end
  end
  ring(h / 2, b / 2, ro, false)
  ring(h / 2 - t, b / 2 - t, ri, true)
  return p
end
-- the same without its flanges, which are plates of their own when the column is drilled
local function isec_web(h, b, tw, tf, r)
  local p = {}
  for _, v in ipairs(isec(h, b, tw, tf, r)) do
    if math.abs(v[1]) < b / 2 - 1e-6 then p[#p + 1] = v end
  end
  return p
end
local HEA500_WEB = isec_web(0.490, 0.300, 0.012, 0.023, 0.027)
local HEA500 = isec(0.490, 0.300, 0.012, 0.023, 0.027)
local HEA200 = isec(0.190, 0.200, 0.0065, 0.010, 0.018)
local HEB360 = isec(0.360, 0.300, 0.0125, 0.0225, 0.027)
local IPE400 = isec(0.400, 0.180, 0.0086, 0.0135, 0.021)
local IPE200 = isec(0.200, 0.100, 0.0056, 0.0085, 0.012)
-- a purlin is three parts: its upper tee, the drilled web below it, and the lower flange, coped at the cleats
local STRIP = 0.030
local IPE200_TEE = {{0.0028, STRIP - 0.0005}}
for _, v in ipairs(IPE200) do
  if v[2] > 0 then IPE200_TEE[#IPE200_TEE + 1] = v end
end
IPE200_TEE[#IPE200_TEE + 1] = {-0.0028, STRIP - 0.0005}
local TOP, BOT = rhs(0.180, 0.180, 0.008), rhs(0.160, 0.160, 0.008)

local function collect(fn)
  record = {}
  fn()
  local list = record
  record = nil
  return list
end

local function repeated(name, n, step, fn)
  local c = define_component(name, collect(fn))
  for k = 0, n - 1 do place(c, step * k) end
end

-- fillet weld: triangle of leg s along a-b, legs towards u and v
local function weld(a, b, u, v, s)
  s = math.max(s, 0.008) * (scene == 3 and 1.3 or 1)
  local len = (b - a):length()
  if close and len > 0.03 then -- laid bead: rippled, run out at both ends, mostly buried in the parts
    local c = a + (u + v) * (s * (scene == 2 and 0.20 or 0.16)) -- thin gusset: the two beads must not meet inside it
    local R = math.max(s * 0.56, 0.0056)
    local function rnd(i) local v = sin(i * 12.9898 + len * 78.233) * 43758.5453; return v - math.floor(v) end
    local p, z, i = {{0, 0}, {R * 0.5, 0}}, 0.002, 0
    while z < len - 0.008 do
      local step, r = 0.003 + 0.005 * rnd(i), R * (0.92 + 0.22 * rnd(i + 0.5))
      p[#p + 1] = {math.max(r * 0.84, 0.0051), z}; p[#p + 1] = {r, z + step * 0.55}; p[#p + 1] = {r * 0.97, z + step * 0.85}
      z, i = z + step, i + 1
    end
    p[#p + 1] = {R * 0.5, len}; p[#p + 1] = {0, len}
    return emit("weld", revolve_axis(p, c, c + (b - a)), WELD)
  end
  if false then
    local p = {a, a + u * s}
    for i = 1, 5 do
      local t = i / 6
      local bulge = s * 0.14 * sin(pi * t)
      p[#p + 1] = a + u * (s * (1 - t) + bulge) + v * (s * t + bulge)
    end
    p[#p + 1] = a + v * s
    return prism("weld", p, b - a, WELD)
  end
  prism("weld", {a, a + u * s, a + v * s}, b - a, WELD)
end
-- round fillet weld about an axis (nut, rod or tube on a plate)
local function ringweld(at, n, r, s)
  emit("weld", revolve_axis({{r, 0}, {r + s, 0}, {r, s}}, at, at + n), WELD)
end

-- ------------------------------------------------------------------ fasteners
local function hexpts(c, n, af, turn)
  local x, y = frame(n)
  local R, p = af / sqrt(3), {}
  for i = 0, 5 do
    local a = i * pi / 3 + (turn or 0)
    p[i + 1] = c + x * (R * cos(a)) + y * (R * sin(a))
  end
  return p
end
-- hexagon with the 30 degree chamfer of a real head, standing on c along n
local function hex(name, c, n, af, h, turn, mat, bore)
  local cap_h = h >= 0.012 and 0.0052 or 0
  prism(name, hexpts(c, n, af, turn), n * (h - cap_h), mat, nil, bore and {{c, bore}})
  if cap_h > 0 and not bore then -- a bored nut has its chamfer on the bolt
    emit(name .. " chamfer", revolve_axis({{0, 0}, {af * 0.5, 0}, {af * 0.42, cap_h}, {0, cap_h}},
      c + n * (h - cap_h), c + n * h), mat)
  end
end
local function wash_t(d) return math.max(0.0052, d * 0.15) end
local function washer(c, n, d)
  if close then
    local x, y = frame(n)
    local p = {}
    for i = 1, 48 do local a = i * pi / 24; p[i] = c + x * (d * 0.93 * cos(a)) + y * (d * 0.93 * sin(a)) end
    return prism("washer", p, n * wash_t(d), WASH)
  end
  emit("washer", extrude(profile.ring(d * 0.93, d * 0.5), c, c + n * wash_t(d)), WASH)
end
local function thread(c, n, d, len, coarse) -- V thread rings from c along n
  local p, pitch = {{0, 0}, {d / 2, 0}}, d * (coarse or 0.125)
  local k = math.floor(len / pitch)
  for i = 0, k - 1 do
    if coarse then -- flat crest and root with steep flanks: each turn shades as its own band
      for _, v in ipairs{{0.34, 0.05}, {0.34, 0.40}, {0.5, 0.50}, {0.5, 0.90}, {0.34, 1}} do
        p[#p + 1] = {d * v[1], (i + v[2]) * pitch}
      end
    else
      p[#p + 1] = {d * 0.43, (i + 0.5) * pitch}
      p[#p + 1] = {d / 2, (i + 1) * pitch}
    end
  end
  p[#p + 1] = {d * 0.38, k * pitch + pitch * 0.6}
  p[#p + 1] = {0, k * pitch + pitch * 0.6}
  emit("thread", revolve_axis(p, c, c + n), GALV)
end
-- bolt through a grip: `at` is the face under the head, n points from head to nut
local function bolt_forms(at, n, grip, d, lod, turn)
  local af, t = d * 1.5, wash_t(d)
  if lod < 2 then
    -- head and nut are bored; one turned body carries the shank, the thread end and both chamfers
    local h, m, c, b = d * 0.65, d * 0.8, d >= 0.016 and d * 0.2 or 0, d / 2
    prism("bolt head", hexpts(at - n * (h - c), n, af, turn), n * (h - c), GALV, nil, {{at, b - 0.0002}})
    prism("nut", hexpts(at + n * grip, n, af, turn), n * (m - c), GALV, nil, {{at, b - 0.0002}})
    if c == 0 then emit("bolt shank", extrude(profile.circle(b), at - n * h, at + n * (grip + m + d * 0.2)), GALV); return end
    local e = h + grip + m
    emit("bolt shank", revolve_axis({{0, 0}, {af * 0.42, 0}, {af * 0.5, c}, {b, c}, {b, e - c}, {af * 0.5, e - c},
      {af * 0.42, e}, {b, e}, {b, e + c}, {0, e + c}}, at - n * h, at + n * (grip + m + c)), GALV)
    return
  end
  washer(at, n * -1, d)
  hex("bolt head", at - n * t, n * -1, af, d * 0.63, turn, GALV)
  emit("shank", extrude(profile.circle(d / 2), at - n * t, at + n * (grip + t)), GALV)
  washer(at + n * grip, n, d)
  hex("nut", at + n * (grip + t), n, af, d * 0.8, (turn or 0) + 0.35, GALV)
  thread(at + n * (grip + t + d * 0.8), n, d, d * ((scene == 2 or scene == 5) and 1.25 or 0.45), (scene == 2 or scene == 5) and 0.25)
end

local bolts = {} -- forms of one bolt per size and direction, moved into each hole
local function bolt(at, n, grip, d, lod)
  local key = table.concat({n.x, n.y, n.z, grip, d, lod}, " ")
  local f = bolts[key]
  if not f then
    local outer = record
    record = {}
    bolt_forms(V(0, 0, 0), n, grip, d, lod, 0.2)
    f, record = record, outer
    bolts[key] = f
  end
  local m = translate(at)
  for i = 1, #f do emit(f[i].name, transform(f[i].form, m), f[i].material) end
end

-- ------------------------------------------------------------------ truss node
-- 2D convex hull in (along, across)
local function hull(p)
  table.sort(p, function(a, b) return a[1] < b[1] or (a[1] == b[1] and a[2] < b[2]) end)
  local function cr(o, a, b) return (a[1] - o[1]) * (b[2] - o[2]) - (a[2] - o[2]) * (b[1] - o[1]) end
  local h = {}
  for pass = 1, 2 do
    local start = #h
    for i = (pass == 1 and 1 or #p), (pass == 1 and #p or 1), (pass == 1 and 1 or -1) do
      while #h >= start + 2 and cr(h[#h - 1], h[#h], p[i]) <= 0 do h[#h] = nil end
      h[#h + 1] = p[i]
    end
    h[#h] = nil
  end
  return h
end

local TG, TS = 0.012, 0.012 -- gusset and spade thickness
local SW = 0.160            -- spade width

-- half of a slotted tube end: the slot plane holds the axis, the gap takes the spade
-- hollow round section with a 0.2 mm seam, fine enough to shade round
local function pipe(r, t)
  local p = {}
  for i = 0, 96 do p[#p + 1] = {r * cos(0.002 + i * (2 * pi - 0.004) / 96), r * sin(0.002 + i * (2 * pi - 0.004) / 96)} end
  for i = 96, 0, -1 do p[#p + 1] = {(r - t) * cos(0.002 + i * (2 * pi - 0.004) / 96), (r - t) * sin(0.002 + i * (2 * pi - 0.004) / 96)} end
  return profile.polygon(p)
end
local function halftube(a, b, d, side, r, t)
  local e2, e1 = Y * side, unit(d:cross(Y))
  local g, N = TS / 2, scene == 2 and 48 or 12
  local a0, a1 = math.asin(g / r), math.asin(g / (r - t))
  local p = {}
  for i = 0, N do
    local q = a0 + (pi - 2 * a0) * i / N
    p[#p + 1] = a + e1 * (r * cos(q)) + e2 * (r * sin(q))
  end
  for i = N, 0, -1 do
    local q = a1 + (pi - 2 * a1) * i / N
    p[#p + 1] = a + e1 * ((r - t) * cos(q)) + e2 * ((r - t) * sin(q))
  end
  prism("slotted end", p, b - a, PAINT)
  local cap = {}
  for i = 0, N do cap[i + 1] = p[i + 1] end
  prism("closing plate", cap, unit(b - a) * -0.008, PAINT)
end

-- the four bolt axes of a web member at working point wp, in the gusset plane
local function web_bolts(wp, d, s0)
  local q, l = unit(d:cross(Y)), {}
  for _, s in ipairs{s0 - 0.165, s0 - 0.085} do
    for _, v in ipairs{-0.040, 0.040} do l[#l + 1] = wp + d * s + q * v end
  end
  return l
end

-- The end of a web member at working point wp: direction d (in the XZ plane), tube CHS od x t,
-- the spade welded into its slot and bolted to the gusset. Returns the point where the tube starts.
local function webend_at(wp, d, od, t, s0, lod, cut)
  local r, L = od / 2, 0.17
  local q = unit(d:cross(Y))        -- in-plane normal of the member
  local off = Y * (TG / 2 + TS / 2) -- the tube axis sits on the spade, beside the gusset
  local function P(s, v) return wp + d * s + q * v + off end
  local e = s0 - 0.21
  local holes = {}
  for _, b in ipairs(web_bolts(wp, d, s0)) do holes[#holes + 1] = {b, HOLE20} end
  plate_("spade plate", {P(e, -SW / 2 + 0.012), P(e + 0.012, -SW / 2), P(s0, -SW / 2), P(s0 + L, -r - 0.006),
    P(s0 + L, r + 0.006), P(s0, SW / 2), P(e + 0.012, SW / 2), P(e, SW / 2 - 0.012)}, Y, TS, PAINT, lod > 0 and holes)
  if lod == 0 then return P(s0, 0) end -- far frames: the tube simply takes the spade
  if not cut then halftube(P(s0, 0), P(s0 + L, 0), d, 1, r, t) end
  halftube(P(s0, 0), P(s0 + L, 0), d, -1, r, t)
  if lod > 0 then
    local g = TS / 2
    local h = sqrt(r * r - g * g) - 0.002
    for _, sv in ipairs{-1, 1} do
      for _, sy in ipairs(cut and {-1} or {-1, 1}) do
        weld(P(s0 + 0.004, sv * h) + Y * (sy * TS / 2), P(s0 + L - 0.004, sv * h) + Y * (sy * TS / 2),
          Y * sy, q * sv, scene == 2 and 0.010 or 0.006)
      end
    end
  end
  for _, b in ipairs(web_bolts(wp, d, s0)) do bolt(b - Y * (TG / 2), Y, TG + TS, 0.020, lod) end
  return P(s0 + L - 0.002, 0) -- the tube laps into the slotted piece
end

-- the part of a convex outline on the side of the plane through o that n points to
local function clipped(p, o, n)
  local q = {}
  for i = 1, #p do
    local a, b = p[i], p[i % #p + 1]
    local da, db = (a - o):dot(n), (b - o):dot(n)
    if da >= 0 then q[#q + 1] = a end
    if da * db < 0 then q[#q + 1] = a + (b - a) * (da / (da - db)) end
  end
  return q
end
local COPE = 0.016

-- each kind of web end is shaped once along x, then turned into place
local ends = {}
local function webend(wp, d, od, t, s0, lod, cut)
  local key = table.concat({od, t, s0, lod, tostring(cut)}, " ")
  local e = ends[key]
  if not e then
    local outer = record
    record = {}
    local tube = webend_at(V(0, 0, 0), X, od, t, s0, lod, cut)
    e = {parts = record, tube = tube}
    record, ends[key] = outer, e
  end
  local m = translate(wp) * rot_y(math.atan(-d.z, d.x))
  for _, f in ipairs(e.parts) do emit(f.name, transform(f.form, m), f.material) end
  return wp + d * e.tube.x + Y * e.tube.y
end

-- gusset on a chord: wp on the chord axis, `along` the chord direction, `into` towards the webs,
-- webs = {{d, s0}}; ch = chord half depth; wall = the direction off an end plate through wp, if any:
-- the gusset ends on that plate, its corner coped over the chord weld; notch = half width of the slot
-- that lets the ridge splice plates pass
local function gusset(wp, along, into, ch, webs, lod, wall, notch)
  local pts, a_min, a_max = {}, -0.11, 0.11
  for _, m in ipairs(webs) do
    local d, s0 = m[1], m[2]
    local q = unit(d:cross(Y))
    for _, v in ipairs{-SW / 2 - 0.010, SW / 2 + 0.010} do
      local c = d * (s0 - 0.055) + q * v
      pts[#pts + 1] = {c:dot(along), math.max(c:dot(into), ch)}
      local b = d * (s0 - 0.21) + q * v
      local k = b:dot(along) - (b:dot(into) - ch) * 0.25
      a_min, a_max = math.min(a_min, k), math.max(a_max, k)
    end
  end
  pts[#pts + 1] = {a_min - 0.03, ch}; pts[#pts + 1] = {a_max + 0.03, ch}
  pts[#pts + 1] = {a_min - 0.03, ch + 0.035}; pts[#pts + 1] = {a_max + 0.03, ch + 0.035}
  local h, p = hull(pts), {}
  local function add(a, b) p[#p + 1] = wp + along * a + into * b end
  for i = 1, #h do
    local v, w = h[i], h[i % #h + 1]
    add(v[1], v[2])
    if notch and v[2] < ch + 1e-6 and w[2] < ch + 1e-6 then
      local n = w[1] > v[1] and notch or -notch
      add(-n, ch); add(-n, ch + 0.045); add(n, ch + 0.045); add(n, ch)
    end
  end
  local wa, wb = wp + along * (a_min - 0.03) + into * ch, wp + along * (a_max + 0.03) + into * ch
  if wall then
    local dir = along:dot(wall) > 0 and along or along * -1
    local corner = wp + into * ch
    corner = corner - dir * ((corner - wp):dot(wall) / dir:dot(wall))
    p = clipped(clipped(p, wp, wall), corner + dir * COPE, unit(dir + into))
    local far = (wa - wb):dot(dir) > 0 and wa or wb
    wa, wb = corner + dir * (COPE * 1.5), far
    if lod > 0 then
      local down = V(0, 0, into.z < 0 and -1 or 1)
      for _, sy in ipairs{-1, 1} do
        local a = corner + down * (COPE * 1.5) + Y * (sy * TG / 2)
        weld(a, a + down * 0.070, wall, Y * sy, 0.006)
      end
    end
  end
  local holes = {}
  for _, m in ipairs(webs) do
    for _, b in ipairs(web_bolts(wp, m[1], m[2])) do holes[#holes + 1] = {b, HOLE20} end
  end
  plate_("gusset plate", p, Y, TG, PAINT, lod > 0 and holes)
  if lod > 0 then
    for _, sy in ipairs{-1, 1} do
      local a, b, leg = wa + Y * (sy * TG / 2), wb + Y * (sy * TG / 2), scene == 2 and 0.012 or 0.008
      if notch then
        local m = wp + into * ch + Y * (sy * TG / 2)
        weld(a, m - along * notch, into, Y * sy, leg)
        weld(m + along * notch, b, into, Y * sy, leg)
      else
        weld(a, b, into, Y * sy, leg)
      end
    end
  end
end

-- web member between two working points; ends prepared for the gussets
local function web(a, b, od, t, sa, sb, lod)
  local d = unit(b - a)
  local pa = webend(a, d, od, t, sa, lod)
  local pb = webend(b, d * -1, od, t, sb, lod)
  emit(od > 0.1 and "diagonal CHS 114.3x5" or "post CHS 88.9x4", extrude(profile.chs(od, t), pa, pb), PAINT)
end

local S_DIAG, S_POST = 0.52, 0.40
local TCH = 0.089 -- top chord half depth, gussets 1 mm into the welded face

-- ------------------------------------------------------------------ roof truss
local xf = span / 2 - 0.245 -- column inner face
local function ztop(x) return zb + depth + (span / 2 - math.abs(x)) * slope end
local rise = math.atan(slope)

-- column flange joint: end plate on a chord end, bolts through the flange, web stiffeners
local function endjoint(at, n, chord_half, lod, y)
  local tp, w, h = 0.020, 0.280, chord_half * 2 + 0.200
  local c = at + n * (tp / 2)
  local function q(sy, sz) return c + Y * (sy * w / 2) + Z * (sz * h / 2) end
  local holes = {}
  for _, sz in ipairs{-1, 1} do
    for _, sy in ipairs{-1, 1} do holes[#holes + 1] = {at + Y * (sy * 0.085) + Z * (sz * (chord_half + 0.055)), HOLE24} end
  end
  plate_("end plate", {q(-1, -1), q(1, -1), q(1, 1), q(-1, 1)}, n, tp, PAINT, lod > 0 and holes)
  for _, sz in ipairs{-1, 1} do
    for _, sy in ipairs{-1, 1} do
      local b = at + Y * (sy * 0.085) + Z * (sz * (chord_half + 0.055)) + n * tp
      if lod > 0 then bolt(b, n * -1, tp + 0.023, 0.024, lod, sy + sz * 2) end
    end
    if lod > 0 then -- fillet welds chord to plate, and the column web stiffener behind each flange
      local r = chord_half
      weld(at + n * tp + Z * (sz * r) - Y * (r - 0.016), at + n * tp + Z * (sz * r) + Y * (r - 0.016), n, Z * sz, 0.008)
      weld(at + n * tp + Y * (sz * r) - Z * (r - 0.016), at + n * tp + Y * (sz * r) + Z * (r - 0.016), n, Y * sz, 0.008)
    end
    for _, sy in ipairs{-1, 1} do
      local z = at.z + sz * chord_half
      -- the topmost one ends before the eaves purlin
      local x0, x1 = at.x - n.x * 0.023, at.x - n.x * (sz > 0 and at.z > zb and 0.235 or 0.467)
      local k = n.x * 0.027
      plate_("web stiffener", {V(x0, y + sy * 0.006, z), V(x1, y + sy * 0.006, z), V(x1, y + sy * 0.145, z),
        V(x0, y + sy * 0.145, z)}, Z, 0.015, PAINT)
    end
  end
end

local function truss(y, lod)
  local half = panels % 2 == 0 and panels // 2 or panels / 2
  local px = xf - 0.02
  local dx = px / half
  local P = {}
  for i = 0, panels do
    local x = -px + i * dx
    local end_ = (i == 0 or i == panels)
    P[i] = {b = V(x, y, zb), t = V(x, y, ztop(x)), x = x}
  end
  local yv = V(0, y, 0)
  -- chords
  bar("bottom chord SHS 160x8", BOT, V(-px, y, zb), V(px, y, zb), Y, Z, PAINT)
  for _, s in ipairs{-1, 1} do
    local e, m = V(s * px, y, ztop(px)), V(s * 0.015, y, ztop(0.015)) -- up to the splice plate
    local d = unit(m - e)
    local up = unit(Y:cross(d)); if up.z < 0 then up = up * -1 end
    bar("top chord SHS 180x8", TOP, e, m, Y, up, PAINT)
  end
  -- splice plates at the ridge
  for _, s in ipairs{-1, 1} do
    local x = s * 0.011
    local c = V(x, y, ztop(0))
    local function q(sy, sz) return c + Y * (sy * 0.135) + Z * (sz * 0.135) end
    local holes = {}
    for _, sy in ipairs{-1, 1} do
      for _, sz in ipairs{-1, 1} do holes[#holes + 1] = {c + Y * (sy * 0.112) + Z * (sz * 0.070), HOLE20} end
    end
    plate_("ridge splice plate", {q(-1, -1), q(1, -1), q(1, 1), q(-1, 1)}, X, 0.020, PAINT, lod > 0 and holes)
  end
  for _, sy in ipairs{-1, 1} do
    for _, sz in ipairs{-1, 1} do
      local at = V(-0.021, y + sy * 0.112, ztop(0) + sz * 0.070)
      if lod > 0 then bolt(at, X, 0.042, 0.020, lod, sy) end
    end
  end
  -- webs: a post at every inner panel point, diagonals falling towards mid span
  local diag = {}
  for i = 0, panels - 1 do
    if i < half then diag[#diag + 1] = {P[i].t, P[i + 1].b, i, i + 1, "t"}
    else diag[#diag + 1] = {P[i].b, P[i + 1].t, i, i + 1, "b"} end
  end
  local atb, att = {}, {}
  for i = 0, panels do atb[i], att[i] = {}, {} end
  for _, g in ipairs(diag) do
    local a, b, i, j = g[1], g[2], g[3], g[4]
    web(a, b, 0.1143, 0.005, S_DIAG, S_DIAG, lod)
    local d = unit(b - a)
    if g[5] == "t" then
      att[i][#att[i] + 1] = {d, S_DIAG}; atb[j][#atb[j] + 1] = {d * -1, S_DIAG}
    else
      atb[i][#atb[i] + 1] = {d, S_DIAG}; att[j][#att[j] + 1] = {d * -1, S_DIAG}
    end
  end
  for i = 1, panels - 1 do
    web(P[i].b, P[i].t, 0.0889, 0.004, S_POST, S_POST, lod)
    atb[i][#atb[i] + 1] = {Z, S_POST}
    att[i][#att[i] + 1] = {Z * -1, S_POST}
  end
  local function gussets(i) -- both chords at panel point i; the outer ones end on the end plates
    local s = P[i].x < 0 and 1 or -1
    local wall = (i == 0 or i == panels) and X * s or nil
    if i * 2 == panels then
      gusset(P[i].t, X, Z * -1, TCH + 0.004, att[i], lod, nil, 0.0225)
    elseif #att[i] > 0 then
      gusset(P[i].t, unit(V(1, 0, s * slope)), unit(V(s * slope, 0, -1)), TCH, att[i], lod, wall)
    end
    if #atb[i] > 0 then gusset(P[i].b, X, Z, 0.080, atb[i], lod, wall) end
  end
  if panels % 2 == 0 then -- the right half is the left one turned about the middle
    local outer, turned = record, translate(yv) * rot_z(pi) * translate(yv * -1)
    record = {}
    for i = 0, half - 1 do gussets(i) end
    local left = record
    record = outer
    for _, f in ipairs(left) do
      emit(f.name, f.form, f.material)
      emit(f.name, transform(f.form, turned), f.material)
    end
    gussets(half)
  else
    for i = 0, panels do gussets(i) end
  end
  for _, s in ipairs{-1, 1} do
    endjoint(V(s * xf, y, zb), V(-s, 0, 0), 0.080, lod, y)
    endjoint(V(s * xf, y, ztop(px)), V(-s, 0, 0), 0.090, lod, y)
  end
end

-- ------------------------------------------------------------------ column base and foundation
local function anchor(c, lod) -- c: on the foundation top (z = 0), plate from 0.05 to 0.09
  local d = 0.036
  if lod == 0 then
    emit("anchor bolt M36", extrude(profile.circle(d / 2), c - Z * 0.78, c + Z * 0.153), GALV)
    return
  end
  -- one turned body: the bolt and the chamfers of its four bored nuts
  local b, r0, r1, k, z = d / 2, 0.0231, 0.0275, 0.0052, 0.021 - wash_t(d)
  local p = {{0, -0.78}, {b, -0.78}, {b, -0.751 - k}, {r1, -0.751 - k}, {r0, -0.751}, {b, -0.751}, {b, z}, {r0, z}, {r1, z + k}, {b, z + k},
    {b, 0.135 - k}, {r1, 0.135 - k}, {r0, 0.135}, {b, 0.135}, {b, 0.153 - k}, {r1, 0.153 - k}, {r0, 0.153}, {0, 0.153}}
  for _, v in ipairs(p) do v[2] = v[2] + 0.78 end
  emit("anchor bolt M36", revolve_axis(p, c - Z * 0.78, c + Z * 0.153), GALV)
  -- levelling nut and washer in the grout, under the base plate
  washer(c + Z * 0.05, Z * -1, d)
  hex("levelling nut", c + Z * (0.05 - wash_t(d)), Z * -1, 0.055, 0.029, 0.1, GALV, d / 2 - 0.0002)
  local pw = 0.052
  local function q(sx, sy) return c + V(sx * pw, sy * pw, 0.090) end
  prism("washer plate", {q(-1, -1), q(1, -1), q(1, 1), q(-1, 1)}, Z * 0.016, WASH, nil, {{c + Z * 0.090, 0.0191}})
  hex("anchor nut", c + Z * 0.106, Z, 0.055, 0.029, 0.2, GALV, d / 2 - 0.0002)
  hex("lock nut", c + Z * 0.135, Z, 0.055, 0.018, 0.6, GALV, d / 2 - 0.0002)
  thread(c + Z * 0.153, Z, d, 0.070, scene == 3 and 0.2)
  -- end plate and nut anchoring the foot of the bolt
  hex("foot nut", c - Z * 0.780, Z, 0.055, 0.029, 0, BAR, d / 2 - 0.0002)
  local function f(sx, sy) return c + V(sx * 0.06, sy * 0.06, -0.751) end
  prism("anchor foot plate", {f(-1, -1), f(1, -1), f(1, 1), f(-1, 1)}, Z * 0.015, BAR, nil, {{c - Z * 0.751, 0.0191}})
end

-- HEA 500 from z0 to z1 (over c), depth direction v; holes {y, z, r} go through the flange on the v side
local function column(c, v, z0, z1, holes)
  if not holes then bar("column HEA 500", HEA500, c + Z * z0, c + Z * z1, Y, v, PAINT); return end
  bar("column HEA 500 web", HEA500_WEB, c + Z * z0, c + Z * z1, Y, v, PAINT)
  local function f(y, z, x) return c + v * (x or 0.222) + Y * y + Z * z end
  local h = {}
  for i, k in ipairs(holes) do h[i] = {f(k[1], k[2]), k[3]} end
  prism("column HEA 500 outer flange", {f(-0.150, z0, -0.245), f(0.150, z0, -0.245), f(0.150, z1, -0.245), f(-0.150, z1, -0.245)}, v * 0.023, PAINT)
  prism("column HEA 500 inner flange", {f(-0.150, z0), f(0.150, z0), f(0.150, z1), f(-0.150, z1)}, v * 0.023, PAINT, nil, h)
end

-- holes: see column()
local function base(c, sx, lod, cut, top, holes) -- c: column axis at floor level, sx: column depth direction
  local bx, by, z0, z1 = 0.390, 0.260, 0.050, 0.090
  local function q(x, y, z) return c + V(x, y, z) end
  local rods = {}
  for _, x in ipairs{-0.318, 0.318} do
    for _, y in ipairs{-0.170, 0.170} do rods[#rods + 1] = {q(x, y, z0), 0.020} end
  end
  prism("base plate 780x520x40", {q(-bx, -by, z0), q(bx, -by, z0), q(bx, by, z0), q(-bx, by, z0)},
    Z * (z1 - z0), PAINT, nil, rods)
  column(c, X * sx, z1, top, holes)
  for _, x in ipairs{-0.318, 0.318} do
    for _, y in ipairs{-0.170, 0.170} do anchor(q(x, y, 0), lod) end
  end
  for _, s in ipairs{-1, 1} do
    for _, y in ipairs{-0.085, 0.085} do -- stiffeners on both flanges
      plate_("base stiffener", {q(s * 0.245, y, z1), q(s * 0.380, y, z1), q(s * 0.380, y, z1 + 0.035),
        q(s * 0.265, y, z1 + 0.200), q(s * 0.245, y, z1 + 0.200)}, Y, 0.015, PAINT)
      if lod > 0 then
        for _, w in ipairs{-1, 1} do
          weld(q(s * 0.245, y + w * 0.0075, z1), q(s * 0.380, y + w * 0.0075, z1), Z, Y * w, 0.007)
          weld(q(s * 0.245, y + w * 0.0075, z1), q(s * 0.245, y + w * 0.0075, z1 + 0.200), X * s, Y * w, 0.007)
        end
      end
    end
  end
  if lod > 0 then
    for _, s in ipairs{-1, 1} do
      weld(q(s * 0.245, -0.150, z1), q(s * 0.245, 0.150, z1), X * s, Z, 0.009)
      weld(q(-0.195, s * 0.006, z1), q(0.195, s * 0.006, z1), Y * s, Z, 0.007)
      for _, w in ipairs{-1, 1} do
        weld(q(s * 0.222, w * 0.033, z1), q(s * 0.222, w * 0.150, z1), X * -s, Z, 0.007)
      end
    end
  end
end

-- reinforced concrete under one column; `cut` takes the quarter x>0, y<0 away
local function footing(c, cut)
  local function q(x, y, z) return c + V(x, y, z) end
  local function block(name, hx, hy, za, zz, mat)
    local p
    if cut then p = {q(-hx, -hy, za), q(0, -hy, za), q(0, 0, za), q(hx, 0, za), q(hx, hy, za), q(-hx, hy, za)}
    else p = {q(-hx, -hy, za), q(hx, -hy, za), q(hx, hy, za), q(-hx, hy, za)} end
    prism(name, p, Z * (zz - za), mat)
  end
  block("grout 50", 0.430, 0.300, 0.0, 0.050, GROUT)
  block("pedestal", 0.550, 0.450, -1.10, 0.0, CONC)
  block("foundation pad", 1.20, 1.05, -1.728, -1.10, CONC)
  local keep = cut
  cut = false
  block("foundation bed", 1.20, 1.05, -1.80, -1.728, CONC)
  block("blinding", 1.30, 1.15, -1.88, -1.80, GROUT)
  cut = keep
  -- round bar through points with bend radius rb
  local function rebar(name, pts, d, closed)
    local rb, path = 3 * d, {}
    local n = #pts
    for i = 1, n do
      local p = pts[i]
      local a, b = pts[i - 1] or (closed and pts[n]), pts[i + 1] or (closed and pts[1])
      if a and b then
        local u, v = unit(a - p), unit(b - p)
        local s, e = p + u * rb, p + v * rb
        for k = 0, 3 do
          local t = k / 3
          path[#path + 1] = s * ((1 - t) * (1 - t)) + p * (2 * t * (1 - t)) + e * (t * t)
        end
      else path[#path + 1] = p end
    end
    if closed then path[#path + 1] = path[1] end
    for i = 1, #path - 1 do
      if (path[i + 1] - path[i]):length() > 0.002 then
        emit(name, extrude(profile.circle(d / 2), path[i], path[i + 1]), BAR)
      end
    end
  end
  for _, x in ipairs{-0.48, -0.24, 0, 0.24, 0.48} do
    for _, y in ipairs{-0.38, -0.127, 0.127, 0.38} do
      if math.abs(x) > 0.47 or math.abs(y) > 0.37 then
        local ox = x >= 0 and 0.30 or -0.30
        rebar("starter bar d20", {q(x, y, -0.06), q(x, y, -1.70), q(x + ox, y, -1.70)}, 0.020)
      end
    end
  end
  for k = 0, 7 do
    local z = -0.08 - k * 0.14
    rebar("link d10", {q(0.495, -0.395, z), q(0.495, 0.395, z), q(-0.495, 0.395, z), q(-0.495, -0.395, z)}, 0.010, true)
    local at = q(0.495, -0.395, z)
    for i, u in ipairs{V(-0.22, 0.975, 0), V(-0.975, 0.22, 0)} do -- 135 degree hooks
      emit("link hook d10", extrude(profile.circle(0.005), at, at + u * 0.11 - Z * (0.008 * i)), BAR)
    end
  end
  for i = 0, 14 do
    local x = -1.10 + i * 0.16 -- clear of the starter bars
    rebar("bottom bar d16", {q(x, -0.98, -1.55), q(x, -0.98, -1.732), q(x, 0.98, -1.732), q(x, 0.98, -1.55)}, 0.016)
    rebar("top bar d12", {q(x, (cut and x > 0) and -0.05 or -0.98, -1.17), q(x, 0.98, -1.17)}, 0.012)
  end
  for i = 0, 12 do
    local y = -0.96 + i * 0.16
    rebar("bottom bar d16", {q(-1.13, y, -1.54), q(-1.13, y, -1.716), q(1.13, y, -1.716), q(1.13, y, -1.54)}, 0.016)
    rebar("top bar d12", {q(-1.13, y, -1.155), q((cut and y < 0) and 0.05 or 1.13, y, -1.155)}, 0.012)
  end
end

-- ------------------------------------------------------------------ the hall
local length = bay * bays
local col_top = ztop(span / 2 + 0.35) + 0.286 -- columns and side walls end just under the roof panels

local MEZZ_Z, MEZZ_BAYS = 3.6, 2
local BJ_Y, BJ_Z = {-0.055, 0.055}, {-0.238, -0.150, -0.060, 0.135} -- bolts of a beam end plate
local TRAY_Z = 2.55
local function flange_holes(trussed, beam_z)
  local h = trussed and {{-0.055, TRAY_Z - 0.105, HOLE12}, {0.055, TRAY_Z - 0.105, HOLE12}} or {} -- cable tray bracket
  for _, t in ipairs(trussed and {{zb, 0.135}, {ztop(xf - 0.02), 0.145}} or {}) do
    for _, sy in ipairs{-1, 1} do
      for _, sz in ipairs{-1, 1} do h[#h + 1] = {sy * 0.085, t[1] + sz * t[2], HOLE24} end
    end
  end
  for _, dz in ipairs(beam_z and BJ_Z or {}) do
    for _, y in ipairs(BJ_Y) do h[#h + 1] = {y, beam_z + dz, HOLE20} end
  end
  return h
end
-- the truss and each kind of column are built once, then placed along the hall
local function frames()
  local made = {}
  local function once(key, fn)
    made[key] = made[key] or collect(fn)
    return made[key]
  end
  for k = 0, bays do
    local lod = k < detail and 1 or 0 -- 0: members and plates only
    local at = V(0, k * bay, 0)
    place(define_component("truss " .. (k + 1), once("truss" .. lod, function() truss(0, lod) end)), at)
    for _, s in ipairs{-1, 1} do
      local beam = s < 0 and k <= MEZZ_BAYS
      place(define_component((s < 0 and "column left " or "column right ") .. (k + 1), once(s .. " " .. lod .. tostring(beam), function()
        local c = V(s * span / 2, 0, 0)
        base(c, -s, lod, false, col_top, flange_holes(true, beam and MEZZ_Z))
      end)), at)
    end
  end
end

local rail_x = span / 2 - 0.70
local rail_z = 7.0

local function crane()
  local runway_end = length + 0.03 -- clear of the glazed gable
  group("crane runway", function()
    for _, s in ipairs{-1, 1} do
      for k = 0, bays do
        local y = k * bay
        -- corbel welded to the column flange
        local a, b = V(s * xf, y, rail_z - 0.18), V(s * (xf - 0.62), y, rail_z - 0.18)
        bar("crane corbel HEB 360", HEB360, a, b, Y, Z, PAINT)
        plate_("corbel haunch", {V(s * xf, y, rail_z - 0.36), V(s * (xf - 0.45), y, rail_z - 0.36),
          V(s * xf, y, rail_z - 0.78)}, Y, 0.015, PAINT)
        for _, sy in ipairs{-1, 1} do
          weld(V(s * xf, y + sy * 0.15, rail_z), V(s * xf, y - sy * 0.15, rail_z), V(-s, 0, 0), Z, 0.009)
        end
      end
      local x = s * rail_x
      bar("runway girder HEB 360", HEB360, V(x, -0.2, rail_z + 0.18), V(x, runway_end, rail_z + 0.18), X, Z, PAINT)
      bar("crane rail 60x40", {{-0.03, 0}, {0.03, 0}, {0.03, 0.04}, {-0.03, 0.04}}, V(x, -0.2, rail_z + 0.36),
        V(x, runway_end, rail_z + 0.36), X, Z, GALV)
      for _, y in ipairs{-0.2, runway_end - 0.06} do
        bar("end stop", {{-0.08, 0}, {0.08, 0}, {0.08, 0.16}, {-0.08, 0.16}}, V(x, y, rail_z + 0.40),
          V(x, y + 0.06, rail_z + 0.40), X, Z, CRANE)
      end
    end
    -- travelling bridge: box girder, end carriages with wheels, trolley and hook
    local y, z = 2 * bay + 4.0, rail_z + 0.40
    for _, s in ipairs{-1, 1} do
      local x = s * rail_x
      for _, dy in ipairs{-1.2, 1.2} do
        emit("crane wheel", extrude(profile.circle(0.16), V(x - 0.05, y + dy, z + 0.16), V(x + 0.05, y + dy, z + 0.16)), GALV)
      end
      bar("end carriage", rhs(0.30, 0.22, 0.012), V(x, y - 1.6, z + 0.36), V(x, y + 1.6, z + 0.36), X, Z, CRANE)
    end
    bar("bridge girder", rhs(0.80, 0.42, 0.012), V(-rail_x, y, z + 0.91), V(rail_x, y, z + 0.91), Y, Z, CRANE)
    local tx = -4.5
    local function q(a, b, h) return V(tx + a, y + b, z + h) end
    for _, b in ipairs{-0.19, 0.19} do
      emit("trolley wheel", extrude(profile.circle(0.09), q(-0.3, b - 0.04, 0.42), q(-0.3, b + 0.04, 0.42)), GALV)
      emit("trolley wheel", extrude(profile.circle(0.09), q(0.3, b - 0.04, 0.42), q(0.3, b + 0.04, 0.42)), GALV)
    end
    prism("hoist body", {q(-0.42, -0.30, 0.05), q(0.42, -0.30, 0.05), q(0.42, 0.30, 0.05), q(-0.42, 0.30, 0.05)}, Z * 0.34, PAINT)
    emit("hoist drum", extrude(profile.circle(0.14), q(-0.34, 0, -0.09), q(0.34, 0, -0.09)), PAINT)
    for _, a in ipairs{-0.07, 0.07} do
      emit("wire rope", extrude(profile.circle(0.007), q(a, 0, -0.10), q(a, 0, -3.0)), GALV)
    end
    prism("hook block", {q(-0.13, -0.06, -3.32), q(0.13, -0.06, -3.32), q(0.13, -0.06, -3.0), q(-0.13, -0.06, -3.0)}, Y * 0.12, CRANE)
    local hk = {}
    for i = 0, 14 do
      local a = pi / 2 - i * (1.55 * pi) / 14
      hk[#hk + 1] = q(0.09 * cos(a), 0, -3.55 + 0.09 * sin(a))
    end
    table.insert(hk, 1, q(0, 0, -3.32))
    for i = 1, #hk - 1 do emit("hook", extrude(profile.circle(0.025), hk[i], hk[i + 1]), GALV) end
    -- service walkway on one side of the girder, cable festoon on the other
    local function deck(name, x0, y0, z0, x1, y1, z1, mat)
      prism(name, {V(x0, y0, z0), V(x1, y0, z0), V(x1, y1, z0), V(x0, y1, z0)}, Z * (z1 - z0), mat)
    end
    local xe, zw = rail_x - 0.6, z + 0.54
    deck("walkway grating", -xe, y - 0.91, zw, xe, y - 0.21, zw + 0.03, coat("#4a5058"))
    deck("toe board", -xe, y - 0.91, zw + 0.03, xe, y - 0.90, zw + 0.13, CRANE)
    for i = 0, 16 do
      local px = -xe + 0.02 + i * (2 * xe - 0.04) / 16
      emit("walkway post", extrude(profile.rect(0.04, 0.04), V(px, y - 0.87, zw + 0.03), V(px, y - 0.87, zw + 1.10)), CRANE)
    end
    for _, h in ipairs{0.60, 1.10} do
      local yr = y - (h < 1 and 0.828 or 0.87) -- the knee rail runs beside the posts, hence ecc
      emit("walkway rail", extrude(profile.circle(0.022), V(-xe, yr, zw + h), V(xe, yr, zw + h)), h < 1 and CRANE .. ";ecc" or CRANE)
    end
    deck("festoon track", -rail_x + 0.3, y + 0.21, z + 0.62, tx, y + 0.27, z + 0.68, GALV)
    local n = math.floor((tx + rail_x - 0.3) / 0.9)
    for i = 0, n - 1 do
      local x0, w = -rail_x + 0.3 + i * 0.9, (tx + rail_x - 0.3) / n
      x0 = -rail_x + 0.3 + i * w
      local prev = V(x0, y + 0.25, z + 0.62)
      for j = 1, 6 do
        local p = V(x0 + w * j / 6, y + 0.25, z + 0.62 - 0.42 * sin(pi * j / 6))
        emit("festoon cable", extrude(profile.circle(0.012), prev, p), coat("#26282b"))
        prev = p
      end
    end
    -- a floor beam on two slings, on its way up
    bar("lifted beam IPE 400", IPE400, q(-3.0, 0, -5.4), q(3.0, 0, -5.4), Y, Z, PAINT)
    for _, dx in ipairs{-2.2, 2.2} do
      emit("sling", extrude(profile.circle(0.012), q(0, 0, -3.62), q(dx, 0, -5.2)), BAR)
    end
  end)
end

local purlin_x = {}
do
  local px = xf - 0.02
  local dx = px / (panels / 2)
  for i = 0, panels / 2 - 1 do purlin_x[#purlin_x + 1] = px - i * dx end
  purlin_x[1] = span / 2 + 0.05
  purlin_x[#purlin_x + 1] = 0.22
end

local function purlins()
  local lines = {}
  for _, s in ipairs{-1, 1} do
    local up = unit(V(s * math.sin(rise), 0, math.cos(rise)))
    local u = unit(up:cross(Y))
    for _, ax in ipairs(purlin_x) do
      lines[#lines + 1] = {top = V(s * ax, 0, ztop(s * ax)) + up * 0.0895, u = u, up = up}
    end
  end
  -- each bay runs from frame to frame, the end bays 120 mm past the gable frames; holes at the bolted cleats.
  -- The two eaves purlins end at the column webs, each side on a cleat of its own
  local EAVES_GAP = 0.012
  local kinds = {}
  local function kind(first, last, h0, h1)
    local key = table.concat({tostring(first), tostring(last), tostring(h0), tostring(h1)}, " ")
    if not kinds[key] then
      kinds[key] = define_component("purlins " .. key, collect(function()
        for i, l in ipairs(lines) do
          local c = l.top + l.up * 0.100
          local eaves = i % #purlin_x == 1
          local mat = eaves and PAINT .. ";ecc" or PAINT -- ecc: beside the column axis
          local function piece(y0, y1, at)
            local a, b = c + Y * y0, c + Y * y1
            local function p(y, x, h) return c + Y * y + l.u * x + l.up * h end
            bar("purlin IPE 200 upper tee", IPE200_TEE, a, b, l.u, l.up, mat)
            local holes = {}
            for n, y in ipairs(at) do holes[n] = {c + Y * y, HOLE12} end
            plate_("purlin IPE 200 web", {p(y0, 0, -0.092), p(y1, 0, -0.092), p(y1, 0, STRIP), p(y0, 0, STRIP)}, l.u, 0.0056, mat, holes)
            -- the cleats stand on the side of l.u: there the flange is cut back to the web
            local m0, m1 = y0 < 0.5 and 0.100 or y0, y1 > bay - 0.5 and bay - 0.100 or y1
            local h, e = -0.09575, 0.0028
            local pts = m1 - m0 > 0.5 and {p(y0, -0.05, h), p(y1, -0.05, h), p(y1, e, h), p(m1, e, h), p(m1, 0.05, h), p(m0, 0.05, h), p(m0, e, h), p(y0, e, h)}
              or {p(y0, -0.05, h), p(y1, -0.05, h), p(y1, e, h), p(y0, e, h)} -- the short ends past the gable frames
            plate_("purlin IPE 200 lower flange", pts, l.up, 0.0085, mat)
          end
          local g, at = eaves and EAVES_GAP or 0, {}
          if h0 then at[1] = 0.055 end
          if h1 then at[#at + 1] = bay - 0.055 end
          if eaves then
            if first then piece(-0.12, -g, h0 and {-0.055} or {}) end
            if last then piece(bay + g, bay + 0.12, h1 and {bay + 0.055} or {}) end
            piece(g, bay - g, at)
          else
            if first and h0 then at[#at + 1] = -0.055 end
            if last and h1 then at[#at + 1] = bay + 0.055 end
            piece(first and -0.12 or 0, last and bay + 0.12 or bay, at)
          end
        end
      end))
    end
    return kinds[key]
  end
  for k = 0, bays - 1 do place(kind(k == 0, k == bays - 1, k < detail, k + 1 < detail), V(0, k * bay, 0)) end
  local function cleats(bolted)
    return function()
      for i, l in ipairs(lines) do
        local top, u, up = l.top, l.u, l.up
        local function q(a, b) return top + u * a + up * b end
        local function c(y, h) return top + u * 0.0066 + up * h + Y * y end
        local hole = function(y) return {c(y, 0.10), HOLE12} end
        if i % #purlin_x == 1 then
          for _, sy in ipairs{-1, 1} do
            plate_("purlin cleat", {c(sy * 0.006, 0), c(sy * 0.09, 0), c(sy * 0.09, 0.14), c(sy * 0.07, 0.16), c(sy * 0.006, 0.16)}, u, 0.008, PAINT, bolted and {hole(sy * 0.055)})
          end
        else
          plate_("purlin cleat", {c(-0.09, 0), c(0.09, 0), c(0.09, 0.14), c(0.07, 0.16), c(-0.07, 0.16), c(-0.09, 0.14)}, u, 0.008, PAINT, bolted and {hole(-0.055), hole(0.055)})
        end
        if bolted then
          for _, dy in ipairs{-0.055, 0.055} do bolt(top - u * 0.0026 + up * 0.10 + Y * dy, u, 0.0130, 0.012, 1) end
        end
      end
    end
  end
  local near, far = collect(cleats(true)), collect(cleats(false))
  for k = 0, bays do place(define_component("cleats " .. (k + 1), k < detail and near or far), V(0, k * bay, 0)) end
end

-- roof sandwich panels, eaves to ridge, 1 m modules, ribbed outer skin
local ROOF_H = 0.380 -- panel underside above the top chord axis: chord 0.09 + purlin 0.2 + gap
local function roof_module(light)
    local w = 1.0
    for _, s in ipairs{-1, 1} do
      local up = unit(V(s * math.sin(rise), 0, math.cos(rise)))
      local ex = span / 2 + 0.45
      local a = V(s * ex, 0, ztop(ex)) + up * 0.289
      local b = V(0, 0, ztop(0)) + up * 0.289
      local o = V(0, 0, 0)
      if light then
        bar("rooflight panel", {{0.004, 0.10}, {w - 0.004, 0.10}, {w - 0.004, 0.125}, {0.004, 0.125}}, a + o, b + o, Y, up, GLASS)
      else
        bar("inner skin", {{0.003, 0}, {w - 0.003, 0}, {w - 0.003, 0.006}, {0.003, 0.006}}, a, b, Y, up, nil, CLADDING)
        bar("core", {{0.006, 0.006}, {w - 0.006, 0.006}, {w - 0.006, 0.114}, {0.006, 0.114}}, a, b, Y, up, CORE)
        local p = {{0.001, 0.114}, {w + 0.02, 0.114}, {w + 0.02, 0.120}}
        for i = 2, 0, -1 do
          local c = 0.02 + i * 0.333 + 0.05
          p[#p + 1] = {c + 0.04, 0.120}; p[#p + 1] = {c + 0.018, 0.158}
          p[#p + 1] = {c - 0.018, 0.158}; p[#p + 1] = {c - 0.04, 0.120}
        end
        p[#p + 1] = {0.001, 0.120}
        bar("ribbed outer skin", p, a, b, Y, up, nil, ROOFING)
      end
    end
end

local function roof()
  local solid = collect(function() roof_module(false) end)
  local light = define_component("rooflight", collect(function() roof_module(true) end))
  for k = 0, math.floor(length + 0.3) - 1 do
    local y = -0.15 + k
    if y >= roofed * bay - 0.01 then
      if k % 6 == 3 then place(light, Y * y) else put("roof panel", solid, Y * y) end
    end
  end
end

local wall_x = span / 2 + 0.245
local function sidewalls()
  local list = collect(function()
    for _, s in ipairs{-1, 1} do
      local x = s * wall_x
      local out = X * s
      local z, i = 0.30, 0
      bar("plinth", {{0, 0}, {0.2, 0}, {0.2, 0.3}, {0, 0.3}}, V(x, 0.27, 0), V(x, bay - 0.27, 0), out, Z, CONC)
      for _, y in ipairs{0, bay - 0.27} do -- the plinth steps out around the base plates
        bar("plinth", {{0.16, 0}, {0.26, 0}, {0.26, 0.3}, {0.16, 0.3}}, V(x, y, 0), V(x, y + 0.27, 0), out, Z, CONC)
      end
      while z < col_top - 0.01 do
        local h = math.min(1.0, col_top - z)
        if col_top - z - h < 0.2 then h = col_top - z end
        local glazed = z > 4.2 and z < 6.2
        do
          local y0, y1 = 0.004, bay - 0.004
          if glazed then
            for j = 0, 3 do
              local a, b = y0 + j * bay / 4 + 0.03, y0 + (j + 1) * bay / 4 - 0.03
              bar("window glass", {{0.03, 0.04}, {0.054, 0.04}, {0.054, h - 0.04}, {0.03, h - 0.04}}, V(x, a, z), V(x, b, z), out, Z, GLASS)
              bar("mullion", {{0, 0}, {0.10, 0}, {0.10, h}, {0, h}}, V(x, b, z), V(x, b + 0.06, z), out, Z, PAINT)
            end
            bar("transom", {{0, 0}, {0.10, 0}, {0.10, 0.04}, {0, 0.04}}, V(x, 0, z), V(x, bay, z), out, Z, PAINT) -- runs through, joined on the column
          else
            bar("wall panel", {{0, 0}, {0.10, 0}, {0.10, h}, {0, h}}, V(x, y0, z), V(x, y1, z), out, Z, nil, CLADDING)
            bar("panel joint", {{-0.006, h - 0.014}, {0, h - 0.014}, {0, h}, {-0.006, h}}, V(x, y0, z), V(x, y1, z), out, Z, nil, JOINT)
          end
        end
        z = z + h
        i = i + 1
      end
    end
  end)
  for k = 0, bays - 1 do put("side walls", list, V(0, k * bay, 0)) end
end

local MULLION = rhs(0.14, 0.07, 0.004)
local TRANSOM = {{-0.07, -0.03}, {0.07, -0.03}, {0.07, 0.03}, {-0.07, 0.03}} -- as deep as the mullion, on its axis
local SEAL = {{0, 0}, {0.03, 0}, {0.03, 0.017}, {0, 0.017}}
local function gable()
  group("glazed gable", function()
    local y = length + 0.27
    local n = math.floor(span / 1.5 + 0.5)
    local w = (2 * wall_x) / n
    local function htop(x) return ztop(x) + 0.29 end
    for i = 0, n do
      local x = -wall_x + i * w
      bar("gable mullion", MULLION, V(x, y, 0.15), V(x, y, htop(x)), X, Y, PAINT)
      emit("pressure cap", extrude(profile.rect(0.05, 0.018), V(x, y + 0.092, 0.15), V(x, y + 0.092, htop(x))), GALV)
    end
    for i = 0, n - 1 do
      local x0, x1 = -wall_x + i * w, -wall_x + (i + 1) * w
      local zs = {0.15, 2.6, 4.9, 7.2, 9.5}
      for j = 1, #zs do
        local za = zs[j]
        local zl = zs[j + 1] and zs[j + 1] or htop(x0)
        local zr = zs[j + 1] and zs[j + 1] or htop(x1)
        local function q(x, z) return V(x, y + 0.055, z) end
        local xa, xb = x0 + 0.035, x1 - 0.035
        if i < glazing * n or j == #zs then
          prism("glazing unit", {q(xa, za + 0.045), q(xb, za + 0.045), q(xb, zr - 0.045), q(xa, zl - 0.045)}, Y * 0.028, GLASS)
        end
        bar("transom", TRANSOM, V(x0 + 0.035, y, za), V(x1 - 0.035, y, za), Y, Z, PAINT)
        bar("gasket", SEAL, V(xa, y + 0.055, za + 0.029), V(xb, y + 0.055, za + 0.029), Y, Z, GASKET)
      end
    end
    bar("gable plinth", {{0, 0}, {0.3, 0}, {0.3, 0.15}, {0, 0.15}}, V(-wall_x, length + 0.12, 0), V(wall_x, length + 0.12, 0), Y, Z, CONC)
    for i = 1, 5 do -- wind posts; ecc: they pass outside the truss, 90 mm beside its chords
      local x = -span / 2 + i * span / 6
      bar("wind post HEA 200", HEA200, V(x, length + 0.091, 0), V(x, length + 0.091, ztop(x) - 0.10), X, Y, PAINT .. ";ecc")
    end
  end)
end

-- the shop floor in use: stair, welding bay, gas trolley, a truss on stands, a personnel door
local function workshop()
  group("workshop", function()
    local function box(name, x0, y0, z0, x1, y1, z1, mat)
      prism(name, {V(x0, y0, z0), V(x1, y0, z0), V(x1, y1, z0), V(x0, y1, z0)}, Z * (z1 - z0), mat)
    end
    local function tube(name, a, b, r, mat) emit(name, extrude(profile.circle(r), a, b), mat) end
    local dark, red, green, black = coat("#3d434a"), coat("#7d4b44"), coat("#4d6055"), coat("#26282b")

    -- stair to the mezzanine
    local xr, y0 = -span / 2 + 0.245 + 4.2, 2 * bay + 0.15
    local rise_, going, n = 3.86 / 19, 0.26, 19
    for _, x in ipairs{xr - 1.05, xr - 0.04} do
      prism("stair stringer", {V(x, y0, 3.86), V(x, y0, 3.56), V(x, y0 + n * going - 0.35, 0.002),
        V(x, y0 + n * going + 0.05, 0.002), V(x, y0 + n * going + 0.05, 0.18)}, X * 0.04, PAINT)
      for i = 1, n - 1, 3 do
        local y, z = y0 + (i + 0.5) * going, 3.86 - (i + 0.5) * rise_
        emit("stair post", extrude(profile.rect(0.04, 0.04), V(x + 0.02, y, z), V(x + 0.02, y, z + 1.05)), dark)
      end
      tube("handrail", V(x + 0.02, y0 + 1.5 * going, 3.86 - 1.5 * rise_ + 1.05),
        V(x + 0.02, y0 + 16.5 * going, 3.86 - 16.5 * rise_ + 1.05), 0.024, GALV)
    end
    for i = 1, n - 1 do
      local y, z = y0 + (i - 1) * going, 3.86 - i * rise_
      box("stair tread", xr - 1.01, y, z - 0.04, xr - 0.04, y + going + 0.02, z, coat("#6d737a"))
    end

    -- welding table with vice and power source
    local tx, ty = 2.2, 13.0
    box("welding table top", tx, ty, 0.84, tx + 2.0, ty + 1.0, 0.87, dark)
    for _, x in ipairs{tx + 0.05, tx + 1.89} do
      for _, y in ipairs{ty + 0.05, ty + 0.89} do box("table leg", x, y, 0.002, x + 0.06, y + 0.06, 0.84, dark) end
    end
    box("table shelf", tx + 0.11, ty + 0.11, 0.25, tx + 1.89, ty + 0.89, 0.27, dark)
    box("vice base", tx + 1.7, ty + 0.08, 0.87, tx + 1.9, ty + 0.24, 0.93, black)
    box("vice jaw", tx + 1.72, ty + 0.05, 0.93, tx + 1.88, ty + 0.11, 1.03, black)
    box("vice jaw", tx + 1.72, ty + 0.17, 0.93, tx + 1.88, ty + 0.23, 1.03, black)
    for i = 0, 2 do
      box("offcut", tx + 0.25 + i * 0.16, ty + 0.2, 0.87, tx + 0.33 + i * 0.16, ty + 0.8, 0.91, PAINT)
    end
    box("welding source", tx + 2.35, ty + 0.2, 0.12, tx + 2.85, ty + 0.9, 0.78, red)
    box("source panel", tx + 2.40, ty + 0.19, 0.50, tx + 2.80, ty + 0.2, 0.72, black)
    for _, x in ipairs{tx + 2.35, tx + 2.81} do
      for _, y in ipairs{ty + 0.3, ty + 0.8} do
        tube("castor", V(x, y, 0.062), V(x + 0.04, y, 0.062), 0.060, black)
      end
    end

    -- gas trolley: two cylinders, regulators, hoses
    local gx, gy = 5.9, 12.4
    for i, col in ipairs{red, green} do
      local c = V(gx + (i - 1) * 0.27, gy, 0.10)
      emit("gas cylinder", revolve_axis({{0, 0}, {0.115, 0}, {0.115, 1.22}, {0.10, 1.30}, {0.06, 1.36}, {0.035, 1.38},
        {0.035, 1.44}, {0, 1.44}}, c, c + Z), col)
      tube("regulator", c + V(0, -0.07, 1.47), c + V(0, 0.03, 1.47), 0.035, GALV)
      emit("valve", revolve_axis({{0, 0}, {0.022, 0}, {0.022, 0.07}, {0, 0.07}}, c + Z * 1.44, c + Z * 2.44), GALV)
    end
    box("trolley base", gx - 0.16, gy - 0.16, 0.07, gx + 0.43, gy + 0.16, 0.10, dark)
    for _, x in ipairs{gx - 0.15, gx + 0.42} do tube("trolley post", V(x, gy + 0.14, 0.10), V(x, gy + 0.14, 1.60), 0.018, dark) end
    tube("trolley handle", V(gx - 0.15, gy + 0.14, 1.60), V(gx + 0.42, gy + 0.14, 1.60), 0.018, dark)
    box("cylinder strap", gx - 0.15, gy + 0.1145, 0.85, gx + 0.42, gy + 0.13, 0.90, dark)
    for _, x in ipairs{gx - 0.22, gx + 0.43} do tube("trolley wheel", V(x, gy + 0.08, 0.102), V(x + 0.06, gy + 0.08, 0.102), 0.10, black) end

    -- a roof truss segment being assembled on two stands
    local ya, yb, h, x0, x1 = 20.0, 21.7, 0.90, -4.5, 3.0
    bar("chord on stands", BOT, V(x0, ya, h), V(x1, ya, h), Y, Z, PAINT)
    bar("chord on stands", BOT, V(x0, yb, h), V(x1, yb, h), Y, Z, PAINT)
    for i = 0, 6 do
      local xa, xb = x0 + 0.2 + i * 1.02, x0 + 0.2 + (i + 1) * 1.02
      local p, q = V(xa, i % 2 == 0 and ya or yb, h), V(xb, i % 2 == 0 and yb or ya, h)
      tube("web on stands", p, q, 0.045, PAINT)
    end
    for _, x in ipairs{x0 + 0.9, x1 - 0.9} do
      box("stand rail", x - 0.05, ya - 0.2, h - 0.16, x + 0.05, yb + 0.2, h - 0.08, CRANE)
      for _, y in ipairs{ya - 0.18, yb + 0.12} do
        box("stand leg", x - 0.03, y, 0.002, x + 0.03, y + 0.06, h - 0.16, CRANE)
        box("stand foot", x - 0.25, y - 0.02, 0.002, x + 0.25, y + 0.08, 0.032, CRANE)
      end
    end

    -- personnel door with a vision panel and a lamp over it
    local wx = -(span / 2 + 0.245)
    local function on_wall(name, d, ya_, za, yb_, zb_, mat) box(name, wx, ya_, za, wx + d, yb_, zb_, mat) end
    on_wall("door frame", 0.08, 19.9, 0.30, 19.98, 2.50, dark)
    on_wall("door frame", 0.08, 21.02, 0.30, 21.10, 2.50, dark)
    on_wall("door frame", 0.08, 19.98, 2.42, 21.02, 2.50, dark)
    on_wall("door leaf", 0.04, 19.98, 0.30, 21.02, 2.42, green)
    box("door glazing", wx + 0.04, 20.3, 1.5, wx + 0.05, 20.7, 2.15, "glass #dfeaf0")
    box("door handle", wx + 0.04, 20.08, 1.30, wx + 0.09, 20.22, 1.34, GALV)
    box("door step", wx, 19.9, 0.002, wx + 0.45, 21.1, 0.30, CONC)
    on_wall("lamp", 0.16, 20.25, 2.66, 20.75, 2.82, "light panel #fff1d0")
  end)
end

local function yard()
  group("yard", function()
    local function box(name, x0, y0, z0, x1, y1, z1, mat)
      prism(name, {V(x0, y0, z0), V(x1, y0, z0), V(x1, y1, z0), V(x0, y1, z0)}, Z * (z1 - z0), mat)
    end
    local y0 = length + 0.42
    box("yard paving", -34, y0, -0.20, 34, y0 + 40, -0.02, "concrete paving #b9b5ac")
    local y = y0 + 16
    box("neighbour wall", -30, y, -0.02, 30, y + 0.3, 7.4, "render #a8988a")
    box("neighbour coping", -30.05, y - 0.05, 7.4, 30.05, y + 0.35, 7.55, coat("#70767c"))
    for x = -27, 27, 4.5 do
      box("neighbour pier", x - 0.2, y - 0.12, -0.02, x + 0.2, y, 7.4, "render #7f746a")
      box("neighbour window", x + 1.2, y - 0.04, 4.6, x + 3.3, y, 5.8, coat("#27333d"))
    end
    box("neighbour gate", -2.6, y - 0.05, -0.02, 2.6, y, 4.2, coat("#454c53"))
    for x = -20, 18, 0.8 do
      if x < -4 or x > 4 then box("clipped hedge", x, y - 2.2, -0.02, x + 0.8, y - 1.5, 0.95, "hedge #3f5c33") end
    end
  end)
end

local function bracing()
  group("bracing", function()
    local forks = {}
    -- tension rod from a member axis at e to a ring at the crossing m: cleat on the member face, fork, turnbuckle
    local function halfrod(e, m, n, d, face)
      local u = unit(m - e)
      local w, h, uy = u:cross(n), d * 1.6, u:dot(Y)
      local s0 = (face + math.abs(w:dot(Y)) * h) / math.abs(uy) + d * 1.4
      local function onface(v) return (face * (uy > 0 and 1 or -1) - w:dot(Y) * v) / uy end
      plate_("bracing cleat", {e + u * onface(-h) - w * h, e + u * s0 - w * h, e + u * s0 + w * h, e + u * onface(h) + w * h},
        n, d * 0.5, PAINT)
      forks[d] = forks[d] or {{-d * 0.3, -d * 1.2}, {d * 0.3, -d * 1.2}, {d * 0.3, d * 1.2}, {-d * 0.3, d * 1.2}}
      bar("rod fork", forks[d], e + u * s0, e + u * (s0 + 0.17), n, w, PAINT)
      local L = (m - e):length()
      local t = s0 + 0.17 + (L - s0) * 0.35
      emit("bracing rod", extrude(profile.circle(d / 2), e + u * (s0 + 0.15), e + u * (t - 0.13)), GALV)
      emit("turnbuckle", extrude(profile.chs(d * 2.2, d * 0.5), e + u * (t - 0.15), e + u * (t + 0.15)), GALV)
      emit("bracing rod", extrude(profile.circle(d / 2), e + u * (t + 0.13), m - u * (d * 2.6)), GALV)
      hex("ring nut", m - u * (d * 2.9), u, d * 1.5, 0.011, 0, GALV)
    end
    -- two crossing diagonals in one plane, meeting in a ring
    local function cross(a, b, c, e, d, face)
      local m = (a + b) * 0.5
      local n = unit((b - a):cross(e - c))
      for _, p in ipairs{a, b, c, e} do halfrod(p, m, n, d, face) end
      emit("bracing ring", extrude(profile.ring(d * 4, d * 3), m - n * (d * 0.7), m + n * (d * 0.7)), GALV)
    end
    local px = xf - 0.02
    local dx = px / (panels / 2)
    -- wall and roof cross bracing, the same in both braced bays
    local braced = define_component("cross bracing", collect(function()
      for _, s in ipairs{-1, 1} do
        local x = s * span / 2
        for _, z in ipairs{{0.45, rail_z - 0.8}, {rail_z + 0.3, zb - 0.1}} do
          cross(V(x, 0, z[1]), V(x, bay, z[2]), V(x, bay, z[1]), V(x, 0, z[2]), 0.030, 0.006)
        end
        for i = 0, panels / 2 - 1, 2 do
          local x0, x1 = s * (px - i * dx), s * (px - math.min(i + 2, panels / 2) * dx)
          cross(V(x0, 0, ztop(x0)), V(x1, bay, ztop(x1)), V(x0, bay, ztop(x0)), V(x1, 0, ztop(x1)), 0.024, 0.090)
        end
      end
    end))
    for _, k in ipairs{1, bays - 2} do place(braced, V(0, k * bay, 0)) end
    -- eaves struts between the column webs, bottom chord ties at the third points
    repeated("struts and ties", bays, V(0, bay, 0), function()
      for _, x in ipairs{-span / 2, span / 2} do
        for _, z in ipairs{zb, ztop(xf - 0.02)} do
          emit("eaves strut CHS 139.7x5", extrude(profile.chs(0.1397, 0.005), V(x, 0.006, z), V(x, bay - 0.006, z)), PAINT)
        end
      end
      for _, i in ipairs{-2, 2} do
        emit("bottom chord tie CHS 88.9x4", extrude(profile.chs(0.0889, 0.004), V(i * dx, 0.08, zb), V(i * dx, bay - 0.08, zb)), PAINT)
      end
    end)
  end)
end

local function fittings()
  group("racking", function()
    local x0, x1 = wall_x - 4.6, wall_x - 3.5
    local up, beamc, box_ = coat("#2b4a6f"), coat("#c4621f"), {"timber #a98154", "cardboard carton #b59a72", "enamel #5d6b63"}
    local function box(n, ax, ay, az, bx, by, bz, mat)
      prism(n, {V(ax, ay, az), V(bx, ay, az), V(bx, by, az), V(ax, by, az)}, Z * (bz - az), mat)
    end
    local made = {}
    local function rackbay(k)
      local y = 0
      for _, x in ipairs{x0, x1} do
        box("rack upright", x - 0.04, y - 0.05, 0, x + 0.04, y + 0.05, 4.6, up)
      end
      for j = 0, 3 do box("rack tie", x0 + 0.04, y - 0.02, 0.3 + j * 1.3, x1 - 0.04, y + 0.02, 0.36 + j * 1.3, up) end
      if k < 9 then
        for j = 1, 3 do
          local z = j * 1.35
          for _, x in ipairs{x0, x1} do box("rack beam", x - 0.03, y + 0.05, z, x + 0.03, y + 2.75, z + 0.10, beamc) end
        end
        for j = 0, 3 do
          local z = j == 0 and 0 or j * 1.35 + 0.10
          for i = 0, 1 do
            if (k * 7 + j * 3 + i) % 5 ~= 0 then
              local a = y + 0.18 + i * 1.3
              box("pallet deck", x0 - 0.05, a, z + 0.10, x1 + 0.05, a + 1.1, z + 0.144, "timber #b48d5e")
              for _, o in ipairs{0, 0.5, 1.0} do box("pallet block", x0 - 0.05, a + o, z, x1 + 0.05, a + o + 0.1, z + 0.10, "timber #a07a4c") end
              local hh = 0.55 + 0.15 * ((k + i + j) % 4)
              box("load", x0, a + 0.05, z + 0.144, x1, a + 1.05, z + 0.144 + hh, box_[(k + i * 2 + j) % 3 + 1])
            end
          end
        end
      end
    end
    for k = 0, 9 do
      local v = k == 9 and 9 or k % 3
      made[v] = made[v] or collect(function() rackbay(v) end)
      place(define_component("rack bay " .. (k + 1), made[v]), V(0, 12 + k * 2.8, 0))
    end
  end)
  group("cable trays", function()
    for _, side in ipairs{-1, 1} do
      local x = side * (span / 2 - 0.245)
      local z = TRAY_Z
      for _, o in ipairs{0.02, 0.32} do
        local a = x - side * o
        emit("tray rail", extrude(profile.rect(0.012, 0.07), V(a - side * 0.006, 0, z), V(a - side * 0.006, length, z)), GALV)
      end
      parts("tray rung", pattern_linear(extrude(profile.rect(0.03, 0.012), V(x - side * 0.032, 0.2, z - 0.02),
        V(x - side * 0.320, 0.2, z - 0.02)), math.floor(length / 0.4), V(0, 0.4, 0)), GALV)
      for i = 0, 3 do
        local a = x - side * (0.08 + i * 0.055)
        emit("cable", extrude(profile.circle(0.018), V(a, 0.1, z + 0.004), V(a, length - 0.1, z + 0.004)), GASKET)
      end
      repeated("tray bracket " .. (side < 0 and "left" or "right"), bays + 1, V(0, bay, 0), function() -- under both rails, on every column flange
        local function q(sy, sz) return V(x - side * 0.005, sy, z + sz) end
        plate_("tray bracket plate", {q(-0.085, -0.155), q(0.085, -0.155), q(0.085, -0.035), q(-0.085, -0.035)}, X, 0.010, GALV,
          {{q(-0.055, -0.105), HOLE12}, {q(0.055, -0.105), HOLE12}})
        emit("tray bracket arm", extrude(profile.rect(0.04, 0.05), V(x - side * 0.010, 0, z - 0.06), V(x - side * 0.345, 0, z - 0.06)), GALV)
        for _, sy in ipairs{-0.055, 0.055} do bolt(V(x + side * 0.023, sy, z - 0.105), X * -side, 0.033, 0.012, 0) end
      end)
    end
  end)
end

local function floor_()
  group("floor", function()
    local nx, ny = 6, bays
    local x0, w = -wall_x, 2 * wall_x / nx
    for i = 0, nx - 1 do
      for j = 0, ny - 1 do
        local y0 = j * bay - (j == 0 and 0.3 or 0)
        local a, b = x0 + i * w + 0.004, x0 + (i + 1) * w - 0.004
        local y1 = (j + 1) * bay - 0.004
        local function q(x, y) return V(x, y, -0.197) end
        local p = {q(a, y0 + 0.004), q(b, y0 + 0.004), q(b, y1), q(a, y1)}
        prism("floor slab 200", p, Z * 0.199, coat("#a5a299"))
      end
    end
  end)
end

local function lights()
  group("lighting", function()
    local lens = "lens coating #f4f2ea"
    for k = 1, bays - 1 do
      for _, x in ipairs{-9, 0, 9} do
        local top = V(x, k * bay, zb - 0.08)
        emit("hanger", extrude(profile.circle(0.012), top - Z * 0.55, top), GALV)
        emit("luminaire", revolve_axis({{0, 0}, {0.23, 0}, {0.22, 0.05}, {0.09, 0.16}, {0.05, 0.22}, {0, 0.22}},
          top - Z * 0.77, top), coat("#2e3237"))
        emit("lens", revolve_axis({{0, 0}, {0.19, 0}, {0.19, 0.02}, {0, 0.02}}, top - Z * 0.79, top), lens)
      end
    end
  end)
end

-- material waiting to be fixed: purlins and roof panels on timber bearers, walkway lines
local function site_stock()
  group("site stock", function()
    local function box(name, x0, y0, z0, x1, y1, z1, mat)
      prism(name, {V(x0, y0, z0), V(x1, y0, z0), V(x1, y1, z0), V(x0, y1, z0)}, Z * (z1 - z0), mat)
    end
    local x, y = -6.5, 9.0
    for level = 0, 2 do
      local z = 0.002 + level * 0.30
      for _, dy in ipairs{0.8, 3.0, 5.2} do box("bearer", x - 0.1, y + dy, z, x + 1.5, y + dy + 0.12, z + 0.10, "timber #a9875f") end
      for i = 0, 6 - level do
        local cx = x + 0.05 + level * 0.09 + i * 0.19
        bar("stacked purlin IPE 200", IPE200, V(cx, y, z + 0.20), V(cx, y + 6.0, z + 0.20), X, Z, PAINT)
      end
    end
    local px, py = 7.6, 11.0
    for _, dy in ipairs{0.5, 2.9, 5.3} do box("bearer", px, py + dy, 0.002, px + 1.0, py + dy + 0.12, 0.102, "timber #a9875f") end
    for k = 0, 6 do
      local z = 0.102 + k * 0.126
      box("stacked panel skin", px, py, z, px + 1.0, py + 6.0, z + 0.006, SKIN)
      box("stacked panel core", px + 0.004, py + 0.004, z + 0.006, px + 0.996, py + 5.996, z + 0.120, CORE)
      box("stacked panel skin", px, py, z + 0.120, px + 1.0, py + 6.0, z + 0.126, SKIN)
    end
    for _, lx in ipairs{-12.3, 12.3} do
      box("walkway", lx - 0.55, 0, 0.002, lx + 0.55, length - 0.5, 0.008, coat("#6f8a78"))
      for _, e in ipairs{-0.6, 0.6} do box("floor line", lx + e - 0.05, 0, 0.002, lx + e + 0.05, length - 0.5, 0.008, CRANE) end
    end
  end)
end

-- beam to column flange: end plate, eight M20, welds, stiffeners in the column; xa = flange face
local function beamjoint(xa, xe, y, z, lod)
  local weldz = lod == 2 and {-0.2, -0.1865, 0.1865, 0.2} or {-0.193, 0.193}
  bar("mezzanine beam IPE 400", IPE400, V(xa + 0.020, y, z), V(xe, y, z), Y, Z, PAINT)
  local function q(sy, sz) return V(xa + 0.010, y + sy * 0.10, z + sz) end
  local holes = {}
  for _, sz in ipairs(BJ_Z) do
    for _, sy in ipairs(BJ_Y) do holes[#holes + 1] = {V(xa, y + sy, z + sz), HOLE20} end
  end
  plate_("end plate", {q(-1, -0.28), q(1, -0.28), q(1, 0.24), q(-1, 0.24)}, X, 0.020, PAINT, holes)
  for _, sz in ipairs(BJ_Z) do
    for _, sy in ipairs(BJ_Y) do
      bolt(V(xa - 0.023, y + sy, z + sz), X, 0.043, 0.020, lod, sz * 30)
    end
  end
  for _, s in ipairs{-1, 1} do
    for _, wz in ipairs(weldz) do
      local dir = Z * ((wz == -0.2 or wz == 0.1865) and -1 or 1)
      if lod < 2 then dir = Z * (wz > 0 and 1 or -1) end
      weld(V(xa + 0.020, y + s * 0.0045, z + wz), V(xa + 0.020, y + s * 0.089, z + wz), X, dir, lod == 2 and 0.010 or 0.007)
    end
    for _, sf in ipairs{-0.193, 0.193} do
      if lod == 2 then
            for _, w in ipairs{-1, 1} do
              weld(V(xa - 0.023, y + s * 0.033, z + sf + w * 0.0075), V(xa - 0.023, y + s * 0.145, z + sf + w * 0.0075), X * -1, Z * w, 0.006)
              weld(V(xa - 0.040, y + s * 0.006, z + sf + w * 0.0075), V(xa - 0.450, y + s * 0.006, z + sf + w * 0.0075), Y * s, Z * w, 0.006)
            end
          end
plate_("web stiffener", {V(xa - 0.023, y + s * 0.006, z + sf), V(xa - 0.467, y + s * 0.006, z + sf),
        V(xa - 0.467, y + s * 0.145, z + sf), V(xa - 0.023, y + s * 0.145, z + sf)}, Z, 0.015, PAINT)
    end
    weld(V(xa + 0.020, y + s * 0.0043, z - 0.18), V(xa + 0.020, y + s * 0.0043, z + 0.18), X, Y * s, 0.006)
  end
end

-- office mezzanine along the left wall: beams with end plates on the columns
local function mezzanine()
  group("mezzanine", function()
    local z, xa = MEZZ_Z, -span / 2 + 0.245
    local xb = xa + 4.2
    for k = 0, MEZZ_BAYS do
      local y = k * bay
      beamjoint(xa, xb - 0.095, y, z, k == 0 and 2 or 1)
      bar("mezzanine post HEA 200", HEA200, V(xb, y, 0), V(xb, y, z + 0.20), Y, X, PAINT)
      local function f(sx, sy) return V(xb + sx * 0.17, y + sy * 0.17, 0) end
      prism("post base plate", {f(-1, -1), f(1, -1), f(1, 1), f(-1, 1)}, Z * 0.025, PAINT)
      for _, sx in ipairs{-0.13, 0.13} do
        for _, sy in ipairs{-0.13, 0.13} do hex("anchor nut", V(xb + sx, y + sy, 0.025), Z, 0.036, 0.02, 0, GALV) end
      end
    end
    for _, x in ipairs{xa + 1.4, xa + 2.8, xb} do
      for k = 0, 1 do
        bar("joist IPE 200", IPE200, V(x, k * bay + 0.10, z + 0.10), V(x, (k + 1) * bay - 0.10, z + 0.10), X, Z, PAINT .. ";ecc") -- ecc: lies on the beams
      end
    end
    local function q(x, y) return V(x, y, z + 0.20) end
    prism("floor deck", {q(xa, -0.15), q(xb + 0.15, -0.15), q(xb + 0.15, 2 * bay + 0.15), q(xa, 2 * bay + 0.15)}, Z * 0.06, "timber #b08a62")
    for i = 0, 8 do
      local y = i * bay / 4
      emit("guard post", extrude(profile.rect(0.04, 0.04), V(xb + 0.11, y, z + 0.26), V(xb + 0.11, y, z + 1.383)), PAINT .. ";ecc") -- ecc: stands on the deck edge
    end
    for _, r in ipairs{{0.80, 0.043}, {1.383, 0}} do -- mid rail beside the posts, top rail on them
      emit("guard rail", extrude(profile.circle(0.024), V(xb + 0.11 + r[2], 0, z + r[1]), V(xb + 0.11 + r[2], 2 * bay, z + r[1])), GALV)
    end
  end)
end

-- one bottom chord node of the truss: chord stub, gusset, the three web members
local function node_parts()
    local wp = V(0, 0, 0.36)
    local half = scene == 4 and 0.60 or 1.05
    bar("bottom chord SHS 160x8", BOT, wp - X * half, wp + X * half, Y, Z, PAINT)
    local dirs = {{unit(V(-0.80, 0, 0.60)), S_DIAG, 0.1143, 0.005}, {Z, S_POST, 0.0889, 0.004},
                  {unit(V(0.80, 0, 0.60)), S_DIAG, 0.1143, 0.005}}
    local webs = {}
    for _, m in ipairs(dirs) do
      local d = m[1]
            local pa = webend(wp, d, m[3], m[4], m[2], 2, false)
      local far = wp + d * (scene == 4 and 0.66 or 1.15) + Y * 0.012
      emit("web member", extrude(scene == 2 and pipe(m[3] / 2, m[4]) or profile.chs(m[3], m[4]), pa, far), PAINT)
      webs[#webs + 1] = {d, m[2]}
    end
    gusset(wp, X, Z, 0.080, webs, 2)
end

-- ------------------------------------------------------------------ scenes
if scene == 1 then
  frames(); crane(); purlins(); mezzanine(); site_stock(); roof(); sidewalls(); gable(); bracing(); floor_(); yard(); workshop(); lights(); fittings()
elseif scene == 4 then
  -- the same node laid flat for the workshop drawing: its plane becomes the plan
  local flat = translate(V(0, 0, 0.5)) * rot_x(deg(-90))
  for _, f in ipairs(collect(node_parts)) do part(f.name, transform(f.form, flat), f.material) end
elseif scene == 5 then
  -- beam to column end plate joint, stubs standing in the studio
  group("beam to column joint", function()
    column(V(-0.245, 0, 0), X, 0, 1.75, flange_holes(false, 1.05))
    beamjoint(0, 0.11, 0, 1.05, 2)
    local ground = coat("#5b5f65")
    prism("studio floor", {V(-7, -6, -0.1), V(7, -6, -0.1), V(7, 6, -0.1), V(-7, 6, -0.1)}, Z * 0.1, ground)
    prism("backdrop", {V(-7, -6, 0), V(7, -6, 0), V(7, -5.9, 0), V(-7, -5.9, 0)}, Z * 5, ground)
    prism("backdrop side", {V(-4, -5.9, 0), V(-3.9, -5.9, 0), V(-3.9, 6, 0), V(-4, 6, 0)}, Z * 5, ground)
  end)
elseif scene == 2 then
  -- one bottom chord node of the truss, set on two trestles
  group("truss node", function()
    node_parts()
    for _, x in ipairs{-0.93, 0.93} do
      prism("support block", {V(x - 0.06, -0.12, 0), V(x + 0.06, -0.12, 0), V(x + 0.06, 0.12, 0), V(x - 0.06, 0.12, 0)},
        Z * 0.28, coat("#3c4045"))
    end
    local ground = coat("#5b5f65")
    prism("studio floor", {V(-9, -5, -0.1), V(9, -5, -0.1), V(9, 7, -0.1), V(-9, 7, -0.1)}, Z * 0.1, ground)
    prism("backdrop", {V(-9, -5, 0), V(9, -5, 0), V(9, -4.9, 0), V(-9, -4.9, 0)}, Z * 5, ground)
  end)
else
  group("column base", function()
    local c = V(0, 0, 1.88) -- lifted so that the whole foundation is seen
    footing(c, true)
    base(c, 1, 2, true, 0.95)
    -- the same dark studio as the node study
    local ground = coat("#5b5f65")
    prism("studio floor", {V(-8, -8, -0.1), V(8, -8, -0.1), V(8, 8, -0.1), V(-8, 8, -0.1)}, Z * 0.1, ground)
    prism("backdrop", {V(-8, 5.9, 0), V(8, 5.9, 0), V(8, 6, 0), V(-8, 6, 0)}, Z * 8, ground)
    prism("backdrop side", {V(-6, -8, 0), V(-5.9, -8, 0), V(-5.9, 5.9, 0), V(-6, 5.9, 0)}, Z * 8, ground)
  end)
end
