-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
-- Energy centre plant room: two water-to-water heat pumps, plate heat exchanger on the source side,
-- two buffer vessels, two twin pump sets, distribution headers, valves, supports and services.
-- An illustration of scripted geometry, not a checked design.
-- The whole room is built in eight steps on one project, each run adds its part
-- (versions before 2.1.3 always add and do not know --append: leave it out there):
--   ddc run --new plant_room.lua --out plant_1.ddc --allow-many
--   ddc run plant_1.ddc plant_room.lua --out plant_2.ddc --param stage=2 --append --allow-many
--   ddc run plant_2.ddc plant_room.lua --out plant_3.ddc --param stage=3 --append --allow-many
--   ddc run plant_3.ddc plant_room.lua --out plant_4.ddc --param stage=4 --append --allow-many
--   ddc run plant_4.ddc plant_room.lua --out plant_5.ddc --param stage=5 --append --allow-many
--   ddc run plant_5.ddc plant_room.lua --out plant_6.ddc --param stage=6 --append --allow-many
--   ddc run plant_6.ddc plant_room.lua --out plant_7.ddc --param stage=7 --append --allow-many
--   ddc run plant_7.ddc plant_room.lua --out plant_8.ddc --param stage=8 --append --allow-many
-- The sectioned pump on its own:
--   ddc run --new plant_room.lua --out pump_cut.ddc --param scene=1 --allow-many

-- parameters -----------------------------------------------------------------
local scene = param("scene", 0, {min = 0, max = 1}) -- 0 plant room, 1 sectioned pump
local RW = param("room_w", "13 m", {min = "13 m", max = "16 m"})
local RD = param("room_d", "8 m", {min = "8 m", max = "10 m"})
local RH = param("room_h", "4.2 m", {min = "4 m", max = "5 m"})
local seam = param("seam_spacing", "1100 mm", {min = "400 mm", max = "2000 mm"})
local buf_r = param("buffer_radius", "550 mm", {min = "450 mm", max = "560 mm"})
-- the script engine stops after 200 000 executed lines, so the room is built in seven runs
local plan = param("plan", 0, {min = 0, max = 1}) == 1 -- 1: without ceiling, trays and the extended floor, for the drawing
local stage = param("stage", 1, {min = 1, max = 8}) -- 1 room and equipment, 2 source pipes, 3 heating pipes, 4 pump sets, 5 headers, 6 supports, 7 second pump set pipes, 8 pumps
local bolts_on = param("bolts", 1, {min = 0, max = 1})

-- nominal size: pipe radius, insulated radius, flange radius, bolt circle radius, bolts, bolt radius
local DN = {
  [25] = {r = 0.0168, c = 0.045, f = 0.0575, k = 0.0425, n = 4, b = 0.006},
  [32] = {r = 0.0212, c = 0.052, f = 0.070, k = 0.050, n = 4, b = 0.008},
  [50] = {r = 0.0302, c = 0.065, f = 0.0825, k = 0.0625, n = 4, b = 0.008},
  [80] = {r = 0.0445, c = 0.086, f = 0.100, k = 0.080, n = 8, b = 0.008},
  [100] = {r = 0.057, c = 0.097, f = 0.110, k = 0.090, n = 8, b = 0.008},
  [125] = {r = 0.070, c = 0.115, f = 0.125, k = 0.105, n = 8, b = 0.008},
  [150] = {r = 0.084, c = 0.132, f = 0.1425, k = 0.120, n = 8, b = 0.010},
  [200] = {r = 0.1095, c = 0.170, f = 0.170, k = 0.1475, n = 12, b = 0.010},
}

-- materials -------------------------------------------------------------------
local function mat(name, hex, rough, metal)
  local full = name .. " " .. hex
  material{name = name, roughness = rough, metallic = metal}
  return full
end
-- names with "Paint" or "Coating" render as smooth surfaces
local ALU = mat("Coating jacket", "#d6d9db", 0.38, 0.55)
local ALUD = mat("Coating joint", "#aeb3b7", 0.3, 0.7)
local STEEL = mat("Paint dark", "#3b4650", 0.45, 0.2)
local CAST = mat("Paint pump blue", "#2b5068", 0.35, 0.25)
local MOTOR = mat("Paint motor", "#56636d", 0.4, 0.25)
local BLACK = mat("Paint black", "#1d1e20", 0.75, 0.0)
local GALV = mat("Coating galvanised", "#a9aeb2", 0.45, 0.6)
local BOLT = mat("Coating bolt", "#81878d", 0.35, 0.8)
local COPPER = mat("Paint copper", "#e0a24a", 0.35, 0.3)
local LAMIN = mat("Coating lamination", "#9aa1a7", 0.5, 0.5)
local INK_W = mat("Paint drawing", "#333333", 0.8, 0.0)
local GASKET = mat("Paint gasket", "#4f8a6c", 0.7, 0.0)
local BRASS = mat("Coating brass", "#b08f4c", 0.35, 0.8)
local WHEEL = mat("Paint red", "#9a2f24", 0.4, 0.1)
local FACE = mat("Paint dial", "#f4f3ee", 0.6, 0.0)
local INK = mat("Paint ink", "#15171a", 0.6, 0.0)
local CAB = mat("Paint cabinet", "#dadcd9", 0.4, 0.05)
local PANEL = mat("Paint machine", "#e3e5e4", 0.35, 0.05)
local PLINTH = mat("Paint concrete", "#8f918e", 0.6, 0.0)
local FLOOR = mat("Paint epoxy", "#b4b8b5", 0.28, 0.0)
local WALL = mat("Paint wall", "#d9d7d0", 0.92, 0.0)
local DOOR = mat("Paint door", "#59636b", 0.5, 0.1)
local VESSEL = mat("Paint vessel", "#c9c7c0", 0.3, 0.1)
local SECT = mat("Paint section", "#b4503a", 0.7, 0.0)
local SUP = mat("Paint flow", "#b23b2a", 0.5, 0.0)
local RET = mat("Paint return", "#2b62a3", 0.5, 0.0)
local BRN = mat("Paint source", "#35784f", 0.5, 0.0)
local YELLOW = mat("Paint yellow", "#e0ac1e", 0.5, 0.0)
local LAMP = mat("Led light", "#fff4dc", 0.2, 0.0)

-- primitives ------------------------------------------------------------------
local X, Y, Z = vec3(1, 0, 0), vec3(0, 1, 0), vec3(0, 0, 1)
local O = vec3(0, 0, 0)
local function V(x, y, z) return vec3(x, y, z) end
local function len3(v) return v:length() end

-- parts shorter than 5 mm are not built
local MIN = 0.0052
local function long(a, b)
  local L = len3(b - a)
  if L >= MIN then return a, b end
  local e = (b - a):unit() * ((MIN - L) / 2)
  return a - e, b + e
end
-- ends on a micrometre grid: the stored axis and its profile plane are then exactly square
local function snap(p)
  local function r(x) return math.floor(x * 1e6 + 0.5) / 1e6 end
  return vec3(r(p.x), r(p.y), r(p.z))
end
-- turned parts are built as many-sided prisms: the engine's own circles have too few sides for a close-up
local SIDES, ROUND = 96, {}
local function round64(r)
  local key = math.floor(r * 10000 + 0.5)
  if not ROUND[key] then
    local p = {}
    for i = 0, SIDES - 1 do p[#p + 1] = {r * math.cos(i * 2 * math.pi / SIDES), r * math.sin(i * 2 * math.pi / SIDES)} end
    ROUND[key] = profile.polygon(p)
  end
  return ROUND[key]
end
local SECTOR = {}
local function sector(ri, ro, a0, a1)
  local key = string.format("%.4f %.4f %.4f %.4f", ri, ro, a0, a1)
  if not SECTOR[key] then
    local n = math.max(1, math.ceil((a1 - a0) / (2 * math.pi) * SIDES - 0.001))
    local p = {}
    for i = 0, n do local t = a0 + (a1 - a0) * i / n p[#p + 1] = {ro * math.cos(t), ro * math.sin(t)} end
    if ri < 0.0005 then p[#p + 1] = {0, 0} else
      for i = n, 0, -1 do local t = a0 + (a1 - a0) * i / n p[#p + 1] = {ri * math.cos(t), ri * math.sin(t)} end
    end
    SECTOR[key] = profile.polygon(p)
  end
  return SECTOR[key]
end
-- the frame an extruded profile takes along an axis (x, y of the section)
local function frame(u)
  if u.z > 0.5 then return X, Y elseif u.z < -0.5 then return X, Y * -1
  elseif u.x > 0.5 then return Y, Z elseif u.x < -0.5 then return Y * -1, Z
  elseif u.y > 0.5 then return X * -1, Z end
  return X, Z
end
-- the solid of revolution of an (r, z) outline as many-sided bodies; arc = {from, to} for an opened part
local function lathe(prof, a, b, m, name, arc)
  local u = (b - a):unit()
  local zs, rmin, rmax = {}, 1e9, 0
  for _, q in ipairs(prof) do zs[#zs + 1] = q[2] rmin, rmax = math.min(rmin, q[1]), math.max(rmax, q[1]) end
  local skew = math.max(math.abs(u.x), math.abs(u.y), math.abs(u.z)) < 0.999999
  if not arc and (rmax < 0.105 or skew) then return part(name, revolve_axis(prof, a, b), m) end
  local e1, e2 = frame(u)
  if arc and (rmin < 0.0005 or arc[2] - arc[1] < 0.05) then
    -- revolve_axis starts at its own zero direction, so the opened part is turned into place
    local s = revolve_axis(prof, O, u, arc[2] - arc[1])
    local x0 = Z:cross(u)
    if x0:length() < 1e-6 then x0 = X end
    x0 = x0:unit()
    local d = e1 * math.cos(arc[1]) + e2 * math.sin(arc[1])
    return part(name, transform(s, translate(a) * rot(u, math.atan(x0:cross(d):dot(u), x0:dot(d)))), m)
  end
  table.sort(zs)
  -- the drawing variant wants one outline, not the pieces of a taper
  if plan and not arc and math.abs(u.z) > 0.999999 and zs[#zs] > 0.006 then
    return part(name, extrude(round64(rmax), V(a.x, a.y, math.min(a.z, b.z)), V(a.x, a.y, math.max(a.z, b.z))), m)
  end
  if rmin < 0.0005 then
    -- solid to its axis: cylinders and cones, each at least 5 mm thick
    local function outer(z)
      local r = 0
      for i = 1, #prof do
        local p, q = prof[i], prof[i % #prof + 1]
        if (p[2] - z) * (q[2] - z) < 0 then r = math.max(r, p[1] + (q[1] - p[1]) * (z - p[2]) / (q[2] - p[2])) end
      end
      return math.max(r, 0.012)
    end
    local z0, top = zs[1], zs[#zs]
    for k, z1 in ipairs(zs) do
      if (z1 - z0 >= MIN and top - z1 >= MIN) or (k == #zs and z1 > z0) then
        local r0, r1 = outer(z0 + 1e-6), outer(z1 - 1e-6)
        local p, q = a + u * z0, a + u * z1
        if math.abs(r1 - r0) < 5e-5 then part(name, extrude(round64(r0), p, q), m)
        else part(name, sweep(polyline{p, q}, round64(r0), {scale = r1 / r0}), m) end
        z0 = z1
      end
    end
    return
  end
  -- a hollow or opened body: its section led round the axis in one piece
  local R = (rmin + rmax) / 2
  local from, to = math.pi / 4, math.pi / 4 + 2 * math.pi
  if arc then from, to = arc[1], arc[2] end
  -- path points are stored to 0.1 mm: a deep section over a small bore needs longer steps
  local turn = (R - rmin) > 1.2 * rmin and 72 or (R - rmin) > 0.25 * rmin and SIDES or 2 * SIDES
  local n = arc and math.max(2, math.ceil((to - from) / (2 * math.pi) * turn - 0.001)) or SIDES
  -- a path that starts straight up has no left side: start from the end that lies flatter
  local function steep(t) return math.abs((e2 * math.cos(t) - e1 * math.sin(t)).z) end
  if arc and steep(from) > steep(to) then from, to = to, from end
  local step = (to - from) / n
  local pts = {}
  local function at(t, r) pts[#pts + 1] = a + (e1 * math.cos(t) + e2 * math.sin(t)) * r end
  if arc then
    -- half a step at both ends: the end faces stand square to the arc
    at(from, R)
    for i = 0, n - 1 do at(from + step * (i + 0.5), R / math.cos(step / 2)) end
    at(to, R)
  else
    for i = 0, n - 1 do at(from + step * i, R) end
  end
  -- a swept section has its x to the left of the path and its y upwards
  local t = (pts[2] - pts[1]):unit()
  local left = Z:cross(t):unit()
  local up = t:cross(left)
  local mid = arc and from or from + step / 2
  local out = (e1 * math.cos(mid) + e2 * math.sin(mid)) * (arc and 1 or math.cos(step / 2))
  local sec = {}
  for _, q in ipairs(prof) do
    local d = out * (q[1] - R) + u * q[2]
    sec[#sec + 1] = {d:dot(left), d:dot(up)}
  end
  part(name, sweep(polyline(pts, not arc), profile.polygon(sec)), m)
end
local function rev(prof, a, b, m, name) lathe(prof, snap(a), snap(b), m, name or "part") end
-- cylinder, or a tube when ri is given
-- (a band over a pipe is solid: its inside is never seen)
local function cyl(a, b, r, m, name, ri, hollow)
  if not hollow then ri = nil end
  if len3(b - a) < 0.0005 then return end
  a, b = long(a, b)
  local L = len3(b - a)
  r = math.max(r, MIN / 2)
  ri = ri or 0
  local u = (b - a):unit()
  local skew = math.max(math.abs(u.x), math.abs(u.y), math.abs(u.z)) < 0.999999
  if ri == 0 then
    if r >= 0.025 or skew then return part(name or "part", extrude(round64(r), a, b), m) end
  elseif not skew then
    part(name or "part", extrude(sector(ri, r, 0, math.pi), a, b), m)
    return part(name or "part", extrude(sector(ri, r, math.pi, 2 * math.pi), a, b), m)
  else
    return part(name or "part", extrude(profile.ring(r, ri), a, b), m)
  end
  part(name or "part", revolve_axis({{0, 0}, {r, 0}, {r, L}, {0, L}}, snap(a), snap(b)), m)
end
local function box(x0, y0, z0, x1, y1, z1, m, name)
  local cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
  if z1 - z0 < MIN then z1 = z0 + MIN end
  if x1 - x0 < MIN then x1 = x0 + MIN end
  if y1 - y0 < MIN then y1 = y0 + MIN end
  cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
  part(name or "box", extrude(profile.rect(x1 - x0, y1 - y0), V(cx, cy, z0), V(cx, cy, z1)), m)
end
-- base plates on the floor; painted lines stop short of them
local FEET = {}
local function floor_line(x0, y0, x1, y1)
  local along = x1 - x0 > y1 - y0
  local from, to = along and x0 or y0, along and x1 or y1
  local cuts = {}
  for _, f in ipairs(FEET) do
    if f[1] + 0.11 > x0 and f[1] - 0.11 < x1 and f[2] + 0.11 > y0 and f[2] - 0.11 < y1 then
      cuts[#cuts + 1] = along and f[1] or f[2]
    end
  end
  table.sort(cuts)
  cuts[#cuts + 1] = to + 0.11
  for _, c in ipairs(cuts) do
    local stop = c - 0.11
    if stop - from > 0.02 then
      if along then box(from, y0, 0, stop, y1, 0.005, YELLOW, "floor marking")
      else box(x0, from, 0, x1, stop, 0.005, YELLOW, "floor marking") end
    end
    from = math.max(from, c + 0.11)
  end
end
-- painted concrete plinth with a chamfered top edge
local function plinth(x0, y0, x1, y1, h)
  local c = 0.025
  box(x0, y0, 0, x1, y1, h - c, PLINTH, "housekeeping plinth")
  local at = V((x0 + x1) / 2, (y0 + y1) / 2, h - c)
  part("plinth chamfer", loft({{profile = profile.rect(x1 - x0, y1 - y0), at = at},
    {profile = profile.rect(x1 - x0 - 2 * c, y1 - y0 - 2 * c), at = at + V(0, 0, c)}}), PLINTH)
  -- yellow edge marking on the floor around it
  local g, w = 0.09, 0.05
  floor_line(x0 - g - w, y0 - g - w, x1 + g + w, y0 - g)
  floor_line(x0 - g - w, y1 + g, x1 + g + w, y1 + g + w)
  floor_line(x0 - g - w, y0 - g, x0 - g, y1 + g)
  floor_line(x1 + g, y0 - g, x1 + g + w, y1 + g)
end
local function bar(a, b, w, h, m, name) -- rectangular section from a to b
  a, b = long(a, b)
  w, h = math.max(w, MIN), math.max(h, MIN)
  part(name or "bar", extrude(profile.rect(w, h), a, b), m)
end
local function perp(u)
  local p = u:cross(Z)
  if p:length() < 0.5 then p = u:cross(X) end
  return p:unit()
end
-- torus segment: ring radius R, tube radius r, about axis n through c, from radial s over angle
local function torus(c, n, R, r, s, angle, m, name, sides)
  local p, N = {}, sides or 20
  if N == 36 then N = 72 end
  for i = 0, N - 1 do
    local t = i * 2 * math.pi / N
    p[#p + 1] = {R + r * math.cos(t), r * math.sin(t)}
  end
  local x0 = Z:cross(n)
  if x0:length() < 1e-6 then x0 = X end
  x0 = x0:unit()
  local phi = math.atan(x0:cross(s):dot(n), x0:dot(s))
  part(name or "torus", transform(revolve_axis(p, O, n, angle), translate(c) * rot(n, phi)), m)
end

-- a ring of round bar in straight pieces (rims, coils, ribs)
local function ring(c, n, R, r, m, name, k)
  local e1 = n:cross(math.abs(n.z) < 0.9 and Z or X):unit()
  local e2 = n:cross(e1)
  k = k or 16
  local prev = c + e1 * R
  for i = 1, k do
    local t = i * 2 * math.pi / k
    local p = c + e1 * (R * math.cos(t)) + e2 * (R * math.sin(t))
    local d = (p - prev):unit() * (r * 0.35)
    cyl(prev - d, p + d, r, m, name or "ring")
    prev = p
  end
end
local function hex(c, u, r, h, m)
  local pts = {}
  for i = 0, 5 do pts[#pts + 1] = {r * math.cos(i * math.pi / 3), r * math.sin(i * math.pi / 3)} end
  part("nut", extrude(profile.polygon(pts), c, c + u * math.max(h, MIN)), m)
end
-- a threaded end: saw-tooth profile, outer radius r, from a to b
local function thread(a, b, r, m, name)
  local u = (b - a):unit()
  -- a turned profile needs an axis along X, Y or Z
  if math.max(math.abs(u.x), math.abs(u.y), math.abs(u.z)) < 0.999999 then return cyl(a, b, r * 0.9, m, name) end
  local L = len3(b - a)
  local pitch = math.max(0.0028, r * 0.32)
  local n = math.max(2, math.floor((L - 0.001) / pitch))
  local root = r * 0.76
  local pr = {{0, 0}, {root, 0}}
  for i = 0, n - 1 do
    pr[#pr + 1] = {r, (i + 0.5) * L / n}
    pr[#pr + 1] = {root, (i + 1) * L / n}
  end
  pr[#pr + 1] = {0, L}
  rev(pr, a, b, m, name or "thread")
end
-- bolt heads, washers and nuts on a circle: front face at c looking along u, grip back to c - u*grip
local function boltring(c, u, k, n, b, grip, head_only, keep)
  if bolts_on == 0 then return end
  local e1 = perp(u)
  local e2 = u:cross(e1)
  for i = 0, n - 1 do
    local t = (i + 0.5) * 2 * math.pi / n
    local p = c + e1 * (k * math.cos(t)) + e2 * (k * math.sin(t))
    if not keep or keep(p - c) then
    cyl(p, p + u * 0.003, b * 2.0, BOLT, "washer")
    hex(p + u * 0.003, u, b * 1.7, b * 1.3, BOLT)
    thread(p + u * (0.003 + b * 0.9), p + u * (0.003 + b * 2.9), b * 0.95, BOLT, "bolt tip")
    if not head_only then
      local q = p - u * grip
      hex(q, u * -1, b * 1.7, b * 1.4, BOLT)
      thread(q - u * (b * 1.0), q - u * (b * 2.6), b * 0.95, BOLT, "stud end")
    end
    end
  end
end
-- one welding-neck flange; face at c, hub goes back along -u
local function flange(c, u, dn, m, back)
  local d = DN[dn]
  local t = 0.022
  m = m or STEEL
  cyl(c - u * t, c, d.f, m, "flange")
  rev({{0, 0}, {d.r + 0.014, 0}, {d.r + 0.003, 0.035}, {0, 0.035}}, c - u * (t - 0.0005), c - u * (t + 0.0345), m, "flange hub")
end
-- a flanged joint centred on c: two flanges, gasket, bolts
local function joint(c, u, dn, m)
  local d = DN[dn]
  flange(c - u * 0.0035, u, dn, m)
  flange(c + u * 0.0035, u * -1, dn, m)
  cyl(c - u * 0.0035, c + u * 0.0035, d.f * 0.93, GASKET, "gasket")
  boltring(c + u * 0.0255, u, d.k, d.n, d.b, 0.051)
end

local function handwheel(c, n, R, m)
  local e1 = perp(n)
  ring(c, n, R, R * 0.085, m, "handwheel", 20)
  cyl(c - n * 0.012, c + n * 0.016, R * 0.17, m, "wheel hub")
  for i = 0, 3 do
    local t = i * math.pi / 2 + 0.4
    local e = e1 * math.cos(t) + n:cross(e1) * math.sin(t)
    cyl(c, c + e * R, R * 0.06, m, "spoke")
  end
  hex(c + n * 0.016, n, R * 0.09, 0.012, BOLT)
end

-- dial gauge standing off a pipe: tap at p on the pipe surface, out along h, face looks along f
local function gauge(p, h, f, R)
  R = R or 0.05
  cyl(p, p + h * 0.05, 0.009, BRASS, "gauge socket")
  cyl(p + h * 0.05, p + h * 0.085, 0.013, BRASS, "gauge cock")
  cyl(p + h * 0.067, p + h * 0.067 + f * 0.035, 0.004, BRASS, "cock lever")
  cyl(p + h * 0.085, p + h * 0.14, 0.006, BRASS, "gauge stem")
  -- a face-on gauge sits on the stem end, a side-on one hangs its rim on it
  local c = p + h * (math.abs(h:dot(f)) > 0.7 and 0.16 or 0.14 + R * 0.9)
  cyl(c - f * 0.022, c + f * 0.012, R, GALV, "gauge case")
  ring(c + f * 0.012, f, R - 0.004, 0.0045, BOLT, "bezel", 20)
  cyl(c + f * 0.010, c + f * 0.0152, R - 0.007, FACE, "dial")
  local e1 = perp(f)
  local e2 = f:cross(e1)
  if e2.z < 0 then e2 = e2 * -1 end
  e1 = e2:cross(f)
  local o = c + f * 0.0142
  for i = 0, 10 do
    local t = math.rad(225 - i * 27)
    local d = e1 * math.cos(t) + e2 * math.sin(t)
    bar(o + d * (R * 0.80 - 0.0105), o + d * (R - 0.0105), 0.0022, 0.0012, INK, "tick")
  end
  local t = math.rad(100)
  bar(o - f * 0.0002, o + (e1 * math.cos(t) + e2 * math.sin(t)) * (R * 0.80 - 0.012), 0.003, 0.0014, WHEEL, "needle")
  cyl(o, o + f * 0.004, 0.005, INK, "needle hub")
end

-- industrial thermometer: tap at p, out along h, scale faces f, stands upright
local function thermometer(p, h, f)
  cyl(p, p + h * 0.04, 0.011, BRASS, "pocket")
  hex(p + h * 0.039, h, 0.016, 0.017, BRASS)
  local c = p + h * 0.072
  cyl(c - h * 0.018, c + h * 0.004, 0.014, BRASS, "elbow")
  cyl(c - Z * 0.015, c + Z * 0.19, 0.019, GALV, "thermometer case")
  local s = f:cross(Z):unit()
  local o = c + f * 0.019
  bar(o + Z * 0.005, o + Z * 0.172, 0.020, 0.002, FACE, "scale")
  bar(o + f * 0.0015 + Z * 0.02, o + f * 0.0015 + Z * 0.11, 0.004, 0.0015, WHEEL, "column")
  for i = 0, 7 do
    local q = o + f * 0.0015 + Z * (0.03 + i * 0.019)
    bar(q + s * 0.0052, q + s * 0.0104, 0.0016, 0.0012, INK, "mark")
  end
  cyl(c + Z * 0.19, c + Z * 0.20, 0.022, BOLT, "cap")
end

-- inline fittings ------------------------------------------------------------------
-- each returns its length along the pipe
local FIT = {}
function FIT.joint() return 0.11 end
function FIT.bfv() return 0.16 end
function FIT.gate(d) return 2 * d.f * 0.85 + 0.05 end
function FIT.check() return 0.20 end
function FIT.strainer(d) return 0.20 + d.r * 1.75 end
function FIT.flex() return 0.24 end
function FIT.plain() return 0 end

local DRAW = {}
function DRAW.joint(c, u, dn) joint(c, u, dn) end
-- fittings bolted face to face share a joint: skip = "a" (upstream) or "b" (downstream) leaves it to the neighbour
function DRAW.bfv(c, u, dn, h, skip) -- wafer butterfly valve with gear operator and handwheel
  local d = DN[dn]
  joint(c - u * 0.0565, u, dn)
  if skip ~= "b" then joint(c + u * 0.0565, u, dn) end
  cyl(c - u * 0.034, c + u * 0.034, d.f * 0.82, CAST, "bfv body")
  local n0 = c + h * (d.f * 0.7)
  cyl(n0, c + h * (d.f + 0.07), 0.022, CAST, "bfv neck")
  cyl(c + h * (d.f + 0.07), c + h * (d.f + 0.085), 0.045, CAST, "top flange")
  boltring(c + h * (d.f + 0.085), h, 0.034, 4, 0.0055, 0.015, true)
  local g = c + h * (d.f + 0.12)
  cyl(g - h * 0.035, g + h * 0.035, 0.052, STEEL, "gearbox")
  local s = u:cross(h):unit()
  if s.z < -0.5 or s.y > 0.5 then s = s * -1 end
  cyl(g, g + s * 0.12, 0.014, BOLT, "wheel shaft")
  handwheel(g + s * 0.12, s, 0.055 + d.r * 0.5, WHEEL)
  cyl(g + h * 0.035, g + h * 0.05, 0.02, FACE, "position indicator")
  cyl(c - h * (d.f * 0.8), c - h * (d.f * 0.98), 0.02, CAST, "stem boss")
end
function DRAW.gate(c, u, dn, h) -- flanged wedge gate valve, rising stem
  local d = DN[dn]
  local L = FIT.gate(d)
  joint(c - u * (L / 2), u, dn)
  joint(c + u * (L / 2), u, dn)
  -- straight ends leave room for the nuts
  rev({{0, 0}, {d.r + 0.014, 0}, {d.r + 0.014, 0.054}, {d.r * 1.35 + 0.012, L * 0.3 + 0.02}, {d.r * 1.35 + 0.012, L * 0.7 - 0.02},
       {d.r + 0.014, L - 0.054}, {d.r + 0.014, L}, {0, L}}, c - u * (L / 2), c + u * (L / 2), CAST, "gate body")
  local br = d.r * 0.95 + 0.012
  local top = c + h * (d.r * 2.0 + 0.04)
  cyl(c, top, br, CAST, "valve neck")
  cyl(top, top + h * 0.018, br + 0.028, CAST, "body flange")
  cyl(top + h * 0.018, top + h * 0.021, br + 0.018, BLACK, "gasket")
  cyl(top + h * 0.021, top + h * 0.039, br + 0.028, CAST, "bonnet flange")
  boltring(top + h * 0.039, h, br + 0.015, 8, 0.0065, 0.039)
  local t2 = top + h * (0.039 + d.r * 0.9)
  rev({{0, 0}, {br, 0}, {br * 0.55, d.r * 0.9}, {0, d.r * 0.9}}, top + h * 0.039, t2, CAST, "bonnet")
  cyl(t2, t2 + h * 0.035, 0.026, BRASS, "gland")
  cyl(t2 + h * 0.035, t2 + h * 0.045, 0.040, CAST, "gland follower")
  boltring(t2 + h * 0.045, h, 0.031, 2, 0.005, 0.02, true)
  local s = u
  local t3 = t2 + h * (d.r * 1.2 + 0.05)
  for _, k in ipairs{-1, 1} do
    bar(t2 + s * (k * 0.032), t3 + s * (k * 0.022), 0.012, 0.022, CAST, "yoke")
  end
  cyl(t3, t3 + h * 0.024, 0.032, CAST, "yoke nut")
  cyl(t2, t3 + h * 0.051, 0.010, BOLT, "stem")
  thread(t3 + h * 0.051, t3 + h * (0.09 + d.r * 0.6), 0.011, BOLT, "stem thread")
  handwheel(t3 + h * 0.035, h, 0.065 + d.r * 0.75, WHEEL)
end
function DRAW.check(c, u, dn, h, skip) -- swing check valve with bolted cover
  local d = DN[dn]
  local L = 0.20
  if skip ~= "a" then joint(c - u * (L / 2), u, dn) end
  joint(c + u * (L / 2), u, dn)
  rev({{0, 0}, {d.r + 0.012, 0}, {d.r + 0.040, L * 0.28}, {d.r + 0.040, L * 0.72},
       {d.r + 0.012, L}, {0, L}}, c - u * (L / 2), c + u * (L / 2), CAST, "check body")
  local e = c + h * (d.r + 0.055)
  cyl(c, e, d.r + 0.008, CAST, "cover neck")
  cyl(e, e + h * 0.02, d.r + 0.030, CAST, "cover")
  boltring(e + h * 0.02, h, d.r + 0.018, 6, 0.0065, 0.02, true)
  cyl(e + h * 0.02, e + h * 0.035, 0.018, CAST, "cover boss")
end
function DRAW.strainer(c, u, dn, h, skip) -- Y strainer, basket leg down and downstream
  local d = DN[dn]
  local L = FIT.strainer(d)
  joint(c - u * (L / 2), u, dn)
  if skip ~= "b" then joint(c + u * (L / 2), u, dn) end
  cyl(c - u * (L / 2), c + u * (L / 2), d.r + 0.014, CAST, "strainer body")
  local down = h
  local leg = (u + down * 1.0):unit()
  -- the leg starts far enough back to pass the flange behind it, its cover comes off below the flanges
  local a = c - u * (d.r * 1.3 + 0.012)
  local b = a + leg * (d.r * 2.6 + 0.13)
  cyl(a, b, d.r + 0.011, CAST, "strainer leg")
  cyl(b - leg * 0.001, b + leg * 0.018, d.r + 0.034, CAST, "strainer flange")
  cyl(b + leg * 0.018, b + leg * 0.038, d.r + 0.034, CAST, "strainer cap")
  boltring(b + leg * 0.038, leg, d.r + 0.024, 6, 0.0065, 0.038, true)
  hex(b + leg * 0.036, leg, 0.017, 0.020, BRASS)
end
function DRAW.flex(c, u, dn, h, skip) -- twin-sphere rubber expansion joint, limit rods on both sides along h
  local d = DN[dn]
  local L = 0.24
  local a = c - u * (L / 2)
  flange(a + u * 0.022, u, dn, GALV)
  flange(a + u * (L - 0.022), u * -1, dn, GALV)
  if skip ~= "a" then flange(a - u * 0.003, u, dn) end
  if skip ~= "b" then flange(a + u * (L + 0.003), u * -1, dn) end
  cyl(a - u * 0.003, a, d.f * 0.93, GASKET, "gasket")
  cyl(a + u * L, a + u * (L + 0.003), d.f * 0.93, GASKET, "gasket")
  boltring(a + u * 0.022, u, d.k, d.n, d.b, 0.047)
  boltring(a + u * (L - 0.022), u * -1, d.k, d.n, d.b, 0.047)
  local r0, r1 = d.r + 0.008, d.r + 0.028
  local p = {{0, 0}, {r0, 0}}
  for i = 1, 23 do
    local t = i / 24
    local w = math.abs(math.sin(t * 2 * math.pi)) ^ 1.6
    p[#p + 1] = {r0 + (r1 - r0) * w, t * (L - 0.044)}
  end
  p[#p + 1] = {r0, L - 0.044}
  p[#p + 1] = {0, L - 0.044}
  rev(p, a + u * 0.022, a + u * (L - 0.022), BLACK, "bellows")
  local e1 = h or perp(u)
  -- the lug plates stand square to the pipe, the nuts sit on them
  local lw, lh = 0.035, 0.008
  if math.abs(u.z) < 0.5 then lw, lh = lh, lw end
  for _, e in ipairs{e1, e1 * -1} do
    local q = e * (d.f + 0.024)
    cyl(a + q - u * 0.045, a + q + u * (L + 0.045), 0.007, GALV, "limit rod")
    for _, s in ipairs{0, L} do
      local k = a + u * s
      bar(k + e * (d.f * 0.8), k + e * (d.f + 0.045), lw, lh, GALV, "rod lug")
      hex(k + q + u * (s == 0 and -0.016 or 0.004), u, 0.014, 0.012, BOLT)
    end
  end
end
function DRAW.plain() end

-- flat plan symbols stand in for fittings in the drawing variant
local function symbol(c, u, kind)
  if math.abs(u.z) > 0.5 then return end
  local v = Z:cross(u):unit()
  local function tri(a, b, d)
    local function q(k) return {k.x, k.y} end
    part("valve symbol", extrude(profile.polygon({q(a), q(b), q(d)}), V(c.x, c.y, c.z + 0.12), V(c.x, c.y, c.z + 0.13)), INK_W)
  end
  local l, w = u * 0.15, v * 0.11
  if kind == "bfv" or kind == "gate" then
    tri(l + w, l - w, u * 0.008)
    tri((l + w) * -1, u * -0.008, (l - w) * -1)
    if kind == "gate" then
      bar(c + Z * 0.125, c + v * 0.19 + Z * 0.125, 0.014, 0.008, INK_W, "valve symbol")
      bar(c + v * 0.19 - u * 0.06 + Z * 0.125, c + v * 0.19 + u * 0.06 + Z * 0.125, 0.014, 0.008, INK_W, "valve symbol")
    else
      cyl(c + Z * 0.115, c + Z * 0.135, 0.035, INK_W, "valve symbol")
    end
  elseif kind == "check" then
    tri(l * -1 + w, l * -1 - w, u * 0.11)
    bar(c + u * 0.125 - w + Z * 0.125, c + u * 0.125 + w + Z * 0.125, 0.016, 0.008, INK_W, "valve symbol")
  elseif kind == "strainer" then
    tri(l * -1 + w * 0.7, l * -1 - w * 0.7, l)
  elseif kind == "flex" then
    for _, k in ipairs{-1, 0, 1} do cyl(c + u * (k * 0.06) - v * 0.11 + Z * 0.125, c + u * (k * 0.06) + v * 0.11 + Z * 0.125, 0.009, INK_W, "valve symbol") end
  end
end

-- pipes ------------------------------------------------------------------------------
local function band(p, u, R, col, w)
  cyl(p - u * (w / 2), p + u * (w / 2), R + 0.0025, col, "service band", R - 0.002)
end
-- flat flow arrow on the side of the cladding that faces f
local function arrow(p, u, R, f, col)
  local n = f - u * f:dot(u)
  if n:length() < 0.3 then return end
  n = n:unit()
  local s = n:cross(u):unit()
  local w, l = R * 0.55, R * 1.2
  local q = p + n * (R + 0.001)
  for i = 0, 5 do
    local a = q + u * (l * i / 6)
    bar(a, a + u * (l / 6), 0.004, 0.004, col, "arrow")
    local half = w * (1 - i / 6)
    bar(a + u * (l / 12) - s * half, a + u * (l / 12) + s * half, l / 6, 0.004, col, "arrow head")
  end
  bar(p - u * (l * 0.9) + n * (R + 0.001), q, 0.004, R * 0.18, col, "arrow tail")
end

local function clad_run(a, u, s0, s1, d, col, capa, capb)
  if s1 - s0 < 0.02 then return end
  local p0, p1 = a + u * s0, a + u * s1
  cyl(p0, p1, d.c, ALU, "cladding")
  -- end caps where insulation stops at a fitting
  if capa then cyl(p0 - u * 0.006, p0 + u * 0.0135, d.c + 0.004, ALUD, "end cap", d.r) end
  if capb then cyl(p1 - u * 0.012, p1 + u * 0.006, d.c + 0.004, ALUD, "end cap", d.r) end
  -- seam along the upper front, riveted; rivets round every lap joint
  local up = math.abs(u.z) > 0.7 and Y * -1 or Z
  local side = u:cross(up):unit()
  if side.y > 0.1 then side = side * -1 end
  local sn = (up + side * 0.9):unit()
  if s1 - s0 < 0.3 then return end
  cyl(p0 + sn * d.c + u * 0.012, p1 + sn * d.c - u * 0.014, 0.0045, ALUD, "long seam")
  local function rivet(p, dir) cyl(p + dir * (d.c - 0.002), p + dir * (d.c + 0.006), 0.00578, BOLT, "blind rivet") end -- the head meets the edge of the bands beside it
  local e1 = perp(u)
  local e2 = u:cross(e1)
  local function round(p)
    for k = 0, 7 do
      local t = (k + 0.3) * math.pi / 4
      rivet(p, e1 * math.cos(t) + e2 * math.sin(t))
    end
  end
  local n = math.floor((s1 - s0) / seam)
  for i = 1, n do
    local p = p0 + u * (i * (s1 - s0) / (n + 1))
    cyl(p - u * 0.008, p + u * 0.008, d.c + 0.0022, ALUD, "lap joint", d.c - 0.002)
    round(p)
  end
  local m = math.floor((s1 - s0) / 0.22)
  for i = 1, m do
    local p = p0 + u * (i * (s1 - s0) / (m + 1))
    local t = u:cross(sn):unit()
    rivet(p, (sn + t * (0.017 / d.c)):unit())
  end
end

local function elbow(P, d1, d2, d, Rb)
  local n = d1:cross(d2):unit()
  local C = P - d1 * Rb + d2 * Rb
  local s = d2 * -1
  local N = 4
  for i = 0, N - 1 do
    local a0 = i * math.pi / 2 / N
    local rad = s * math.cos(a0) + n:cross(s) * math.sin(a0)
    torus(C, n, Rb, d.c, rad, math.pi / 2 / N, ALU, "bend segment", 36)
  end
  for i = 0, N, N do
    local a0 = i * math.pi / 2 / N
    local rad = s * math.cos(a0) + n:cross(s) * math.sin(a0)
    local p = C + rad * Rb
    local t = n:cross(rad)
    cyl(p - t * 0.006, p + t * 0.006, d.c + 0.0025, ALUD, "segment joint", d.c - 0.003)
  end
end

-- drain (h down) or vent (h up) with a ball cock, tap at p on the pipe surface
local function cock(p, h, kind)
  local s = math.abs(h.y) < 0.5 and Y * -1 or X
  local function P(t) return p + h * t end
  cyl(P(0), P(0.035), 0.012, STEEL, "weld stub")
  hex(P(0.035), h, 0.019, 0.014, BRASS)
  cyl(P(0.049), P(0.087), 0.018, BRASS, "ball cock body")
  hex(P(0.087), h, 0.019, 0.012, BRASS)
  cyl(P(0.068), P(0.068) + s * 0.031, 0.008, BOLT, "cock stem")
  bar(P(0.068) + s * 0.032, P(0.068) + s * 0.032 + Z * 0.07, 0.014, 0.006, WHEEL, "cock lever")
  if kind == "drain" then
    cyl(P(0.099), P(0.135), 0.011, BRASS, "hose tail")
    for i = 0, 2 do cyl(P(0.107 + i * 0.009), P(0.112 + i * 0.009), 0.0135, BRASS, "hose barb") end
    cyl(P(0.135), P(0.152), 0.015, BLACK, "hose cap")
  else
    cyl(P(0.099), P(0.155), 0.024, BRASS, "air vent float")
    hex(P(0.155), h, 0.014, 0.012, BRASS)
    cyl(P(0.167), P(0.182), 0.007, BLACK, "vent cap")
  end
end

-- pipe{pts, dn, band, fit = {{seg, at, kind, h}}, taps = {{seg, at, kind, h, f}}}
local function pipe(o)
  local pts, d = o.pts, DN[o.dn]
  local Rb = d.c * 1.45
  local n = #pts
  for i = 1, n - 1 do
    local a, b = pts[i], pts[i + 1]
    local L = len3(b - a)
    local u = (b - a):unit()
    local s0, s1 = 0, L
    if i > 1 and (a - pts[i - 1]):unit():dot(u) < 0.5 then s0 = Rb end
    local nextu = i < n - 1 and (pts[i + 2] - b):unit() or nil
    if nextu and nextu:dot(u) < 0.5 then
      s1 = L - Rb
      elbow(b, u, nextu, d, Rb)
    end
    assert(s1 - s0 > -0.001, "pipe " .. (o.name or "?") .. " segment " .. i .. " shorter than its bends")
    local list = {}
    for _, f in ipairs(o.fit or {}) do
      if f[1] == i then list[#list + 1] = f end
    end
    local function pos(f) return f[2] < 0 and L + f[2] or f[2] end
    table.sort(list, function(p, q) return pos(p) < pos(q) end)
    local cur, capped = s0, false
    for k, f in ipairs(list) do
      local len = FIT[f[3]](d)
      local at = pos(f)
      local from, to = at - len / 2, at + len / 2
      local stub = len > 0 and 0.085 or 0
      clad_run(a, u, cur, from - stub, d, o.band, capped, true)
      local s = math.max(cur, from - stub)
      if from - s > 0.001 then cyl(a + u * s, a + u * from, d.r, STEEL, "bare stub") end
      cur, capped = to + stub, true
      local g = list[k + 1]
      local stop = math.min(cur, s1)
      if g then stop = math.min(stop, pos(g) - FIT[g[3]](d) / 2) end
      if stop - to > 0.001 then cyl(a + u * to, a + u * stop, d.r, STEEL, "bare stub") end
      if plan then symbol(a + u * at, u, f[3]) else DRAW[f[3]](a + u * at, u, o.dn, f[4], f[5]) end
    end
    clad_run(a, u, cur, s1, d, o.band, capped, false)
    for _, t in ipairs(o.taps or {}) do
      if t[1] == i and not plan then
        local at = t[2] < 0 and L + t[2] or t[2]
        local p = a + u * at + t[4] * (d.c - 0.004)
        cyl(a + u * at + t[4] * d.r, p + t[4] * 0.012, 0.029, ALUD, "tap collar")
        if t[3] == "drain" or t[3] == "vent" then cock(p + t[4] * 0.008, t[4], t[3]) elseif t[3] == "gauge" then gauge(p, t[4], t[5]) else thermometer(p, t[4], t[5]) end
      end
    end
    if o.band then
      for _, m in ipairs(o.marks or {}) do
        if m[1] == i then
          local p = a + u * (m[2] < 0 and L + m[2] or m[2])
          band(p, u, d.c, o.band, 0.07)
          band(p - u * 0.09, u, d.c, o.band, 0.022)
          arrow(p + u * 0.101, u * (o.reverse and -1 or 1), d.c, m[3], o.band)
        end
      end
    end
  end
end

-- reinforcing collar where a branch leaves a header
local function tee(p, u, header_dn, dn, out)
  local h, d = DN[header_dn], DN[dn]
  cyl(p + u * (h.c * 0.79), p + u * (h.c + (out or 0.035)), d.c + 0.012, ALUD, "tee collar", d.c - 0.004)
end

local function dished(p, u, dn)
  local c = DN[dn].c
  local z = {0, 0.012, 0.023, 0.033, 0.042, 0.050, 0.060}
  for i = 1, #z - 1 do
    local r0 = c * math.sqrt(1 - (z[i] / 0.06) ^ 2)
    local r1 = math.max(c * math.sqrt(1 - (z[i + 1] / 0.06) ^ 2), 0.012)
    part("dished end", sweep(polyline{p + u * z[i], p + u * z[i + 1]}, round64(r0), {scale = r1 / r0}), ALU)
  end
  cyl(p - u * 0.012, p + u * 0.008, c + 0.004, ALUD, "end joint", c - 0.004)
end

local function flanged_end(p, u, dn) joint(p, u, dn) end

-- supports -----------------------------------------------------------------------------
local function baseplate(x, y, z)
  box(x - 0.09, y - 0.09, z, x + 0.09, y + 0.09, z + 0.012, GALV, "base plate")
  for _, sx in ipairs{-1, 1} do
    for _, sy in ipairs{-1, 1} do
      local p = V(x + sx * 0.065, y + sy * 0.065, z + 0.012)
      cyl(p, p + Z * 0.003, 0.014, BOLT, "washer")
      hex(p + Z * 0.003, Z, 0.012, 0.01, BOLT)
      cyl(p, p + Z * 0.03, 0.006, BOLT, "anchor")
    end
  end
end
local function post(x, y, top, z) -- z: top of the plinth it stands on
  z = z or 0
  baseplate(x, y, z)
  box(x - 0.03, y - 0.03, z + 0.012, x + 0.03, y + 0.03, top, GALV, "support post")
  box(x - 0.033, y - 0.033, top, x + 0.033, y + 0.033, top + 0.006, BLACK, "end cap")
end
-- slotted channel from a to b (horizontal)
local function channel(a, b)
  local u = (b - a):unit()
  local s = u:cross(Z):unit()
  bar(a + Z * 0.0015, b + Z * 0.0015, 0.042, 0.003, GALV, "channel web")
  for _, k in ipairs{-1, 1} do
    bar(a + s * (k * 0.0195) + Z * 0.022, b + s * (k * 0.0195) + Z * 0.022, 0.003, 0.038, GALV, "channel flange")
    bar(a + s * (k * 0.014) + Z * 0.0395, b + s * (k * 0.014) + Z * 0.0395, 0.008, 0.003, GALV, "channel lip")
  end
end
-- clamp around a pipe at p with axis u, on a threaded rod up to z
local function hanger(p, u, dn, z)
  local R = DN[dn].c
  cyl(p - u * 0.022, p + u * 0.022, R + 0.006, GALV, "pipe clamp", R)
  local s = u:cross(Z):unit()
  for _, k in ipairs{-1, 1} do
    bar(p + s * (k * (R + 0.02)) - u * 0.0, p + s * (k * (R + 0.002)), 0.04, 0.008, GALV, "clamp ear")
  end
  cyl(p + Z * (R + 0.004), p + Z * (R + 0.035), 0.016, GALV, "clamp boss")
  cyl(p + Z * (R + 0.02), V(p.x, p.y, z - 0.10), 0.006, GALV, "threaded rod")
  thread(V(p.x, p.y, z - 0.10), V(p.x, p.y, z + 0.085), 0.007, GALV, "rod thread")
  hex(V(p.x, p.y, z - 0.012), Z, 0.016, 0.012, BOLT)
  hex(V(p.x, p.y, z + 0.04), Z, 0.0145, 0.012, BOLT) -- clear of the channel flanges
  cyl(V(p.x, p.y, z + 0.036), V(p.x, p.y, z + 0.04), 0.022, BOLT, "washer")
  cyl(p + Z * (R + 0.05), p + Z * (R + 0.062), 0.011, BOLT, "lock nut")
end
-- floor stand with a saddle under a pipe
local function stand(p, u, dn, r)               -- r: outer radius of a pipe that is not of the table
  local R = r or DN[dn].c
  local top = p.z - R - 0.02
  post(p.x, p.y, top - 0.012)
  box(p.x - 0.05, p.y - 0.05, top - 0.012, p.x + 0.05, p.y + 0.05, top, GALV, "saddle plate")
  cyl(p - u * 0.03, p + u * 0.03, R + 0.008, GALV, "pipe clamp", R)
  cyl(V(p.x, p.y, top), V(p.x, p.y, p.z - R), 0.018, GALV, "saddle stud")
end

-- pumps ------------------------------------------------------------------------------------
-- End-suction pump with motor on an inertia base. Shaft along +y, suction flange face at
-- y0 - 0.45, discharge flange face straight up at (x, y0 - 0.30, za + 0.30).
local ZA = 0.62
-- the two sectioned ends of an opened body: its outline as a thin plate on each
local function section_faces(prof, a, b, from, to)
  local u = (b - a):unit()
  local e1, e2 = frame(u)
  for _, e in ipairs{{to, 1}, {from, -1}} do
    local out = e1 * math.cos(e[1]) + e2 * math.sin(e[1])
    local t = u:cross(out) * e[2]
    local left = Z:cross(t)
    left = left:length() < 1e-6 and X or left:unit()
    local up = t:cross(left)
    local sec = {}
    for _, q in ipairs(prof) do
      local d = out * q[1] + u * q[2]
      sec[#sec + 1] = {d:dot(left), d:dot(up)}
    end
    part("section face", sweep(polyline{a - t * 0.0045, a + t * 0.0012}, profile.polygon(sec)), SECT)
  end
end
local function rev_cut(prof, a, b, m, name, cut)
  if not cut then return rev(prof, a, b, m, name) end
  local u = (b - a):unit()
  -- keep everything but the quadrant between +z and +x
  local ex, ey = frame(u)
  local az, ax = math.atan(Z:dot(ey), Z:dot(ex)), math.atan(X:dot(ey), X:dot(ex))
  local from, to = ax, az
  if math.abs((ax - az) % (2 * math.pi) - math.pi / 2) < 0.1 then from, to = ax, az else from, to = az, ax end
  if to <= from then to = to + 2 * math.pi end
  lathe(prof, a, b, m, name, {from, to})
  section_faces(prof, a, b, from, to)
end

-- motor cutaway: the sector facing the viewer (MLO..MHI degrees from +x towards +z) is taken out
local MLO, MHI = -38, 92
local function radial(deg) return V(math.cos(math.rad(deg)), 0, math.sin(math.rad(deg))) end
local function removed(e) local t = math.deg(math.atan(e.z, e.x)) return t > MLO and t < MHI end
local function rev_motor(prof, a, b, m, name, cut)
  if not cut then return rev(prof, a, b, m, name) end
  local ex, ey = frame((b - a):unit())
  local function ang(deg) local e = radial(deg) return math.atan(e:dot(ey), e:dot(ex)) end
  local from, to, mid = ang(MHI), ang(MLO), ang((MHI + MLO + 360) / 2)
  if (mid - from) % (2 * math.pi) > (to - from) % (2 * math.pi) then from, to = to, from end
  if to <= from then to = to + 2 * math.pi end
  lathe(prof, a, b, m, name, {from, to})
  section_faces(prof, a, b, from, to)
end

local function pump_base(x, y0, tail) -- tail: room behind the frame for the isolator post
  plinth(x - 0.34, y0 - 0.45, x + 0.34, y0 + 0.72 + tail, 0.09)
  for _, sx in ipairs{-1, 1} do
    for _, dy in ipairs{-0.30, 0.55} do
      local px, py = x + sx * 0.25, y0 + dy
      box(px - 0.06, py - 0.06, 0.09, px + 0.06, py + 0.06, 0.10, GALV, "mount plate")
      cyl(V(px, py, 0.10), V(px, py, 0.108), 0.045, BLACK, "mount pad")
      for i = 0, 5 do ring(V(px, py, 0.114 + i * 0.0093), Z, 0.032, 0.0048, STEEL, "spring", 10) end
      cyl(V(px, py, 0.165), V(px, py, 0.175), 0.045, GALV, "spring cap")
      cyl(V(px, py, 0.10), V(px, py, 0.20), 0.008, BOLT, "levelling screw")
    end
  end
  for _, sx in ipairs{-1, 1} do
    box(x + sx * 0.30 - 0.015, y0 - 0.40, 0.165, x + sx * 0.30 + 0.015, y0 + 0.66, 0.285, STEEL, "base frame side")
  end
  box(x - 0.285, y0 - 0.40, 0.165, x + 0.285, y0 - 0.37, 0.285, STEEL, "base frame end")
  box(x - 0.285, y0 + 0.63, 0.165, x + 0.285, y0 + 0.66, 0.285, STEEL, "base frame end")
  box(x - 0.283, y0 - 0.368, 0.18, x + 0.283, y0 + 0.628, 0.272, PLINTH, "inertia concrete")
  for _, sx in ipairs{-1, 1} do
    for _, dy in ipairs{-0.30, 0.55} do
      box(x + sx * 0.315 - 0.03, y0 + dy - 0.06, 0.175, x + sx * 0.315 + 0.03, y0 + dy + 0.06, 0.19, STEEL, "mount bracket")
    end
  end
  box(x - 0.19, y0 - 0.33, 0.272, x + 0.19, y0 + 0.56, 0.30, CAST, "baseplate")
end

local function pump(x, y0, cut)
  pump_base(x, y0, cut and 0 or 0.20)
  local function P(y, z) return V(x, y0 + y, ZA + (z or 0)) end
  local ax = P(-0.45)
  local function r(prof, ya, yb, m, name) rev_cut(prof, P(ya), P(yb), m, name, cut) end
  local function rm(prof, ya, yb, m, name) rev_motor(prof, P(ya), P(yb), m, name, cut) end
  local function bearing(yb, ri, ro, mo)
    local mid = (ri + ro) / 2
    mo({{ri, 0}, {ri + 0.007, 0}, {ri + 0.007, 0.026}, {ri, 0.026}}, yb, yb + 0.026, BOLT, "inner race")
    mo({{ro - 0.007, 0}, {ro, 0}, {ro, 0.026}, {ro - 0.007, 0.026}}, yb, yb + 0.026, BOLT, "outer race")
    local ball = (ro - ri - 0.012) / 2
    for k = 0, 11 do
      local t = math.rad(k * 30 + 12)              -- no ball stands across a sectioned race end
      local q = P(yb + 0.013) + V(math.cos(t), 0, math.sin(t)) * mid
      cyl(q - Y * ball, q + Y * ball, ball, GALV, "bearing ball")
    end
  end
  -- suction neck and flange
  r({{0.062, 0}, {0.11, 0}, {0.11, 0.022}, {0.080, 0.024}, {0.074, 0.09}, {0.062, 0.09}}, -0.45, -0.36, CAST, "suction nozzle")
  -- volute casing: a hollow shell of the sectional outline, then the cover
  r({{0.062, 0}, {0.175, 0}, {0.205, 0.022}, {0.215, 0.055}, {0.205, 0.09}, {0.185, 0.105},
     {0.168, 0.105}, {0.186, 0.078}, {0.192, 0.055}, {0.180, 0.030}, {0.160, 0.018}, {0.062, 0.018}},
    -0.36, -0.255, CAST, "volute casing")
  r({{0.030, 0}, {0.200, 0}, {0.200, 0.026}, {0.085, 0.034}, {0.030, 0.034}}, -0.255, -0.221, CAST, "casing cover")
  boltring(P(-0.2276), Y, 0.178, 10, 0.008, 0.029, true, cut and function(d) return d.x < 0 or d.z < 0 end)
  -- foot under the volute
  box(x - 0.11, y0 - 0.33, 0.30, x + 0.11, y0 - 0.27, 0.315, CAST, "casing foot")
  box(x - 0.025, y0 - 0.33, 0.315, x + 0.025, y0 - 0.27, ZA - 0.20, CAST, "casing foot web")
  boltring(V(x, y0 - 0.30, 0.315), Z, 0.085, 2, 0.01, 0.02, true)
  -- discharge
  if not cut then
    cyl(P(-0.30, 0.17), P(-0.30, 0.278), 0.062, CAST, "discharge nozzle")
    flange(P(-0.30, 0.30), Z, 100, CAST)
  else
    cyl(P(-0.30, 0.19), P(-0.30, 0.278), 0.062, CAST, "discharge nozzle", 0.048, true)
    cyl(P(-0.30, 0.278), P(-0.30, 0.30), 0.11, CAST, "discharge flange", 0.048, true)
  end
  if cut then
    -- impeller: back shroud, front shroud, curved vanes, hub
    r({{0.030, 0}, {0.150, 0}, {0.150, 0.008}, {0.030, 0.012}}, -0.275, -0.263, BRASS, "back shroud")
    r({{0.064, 0}, {0.150, 0.022}, {0.150, 0.030}, {0.058, 0.010}}, -0.320, -0.290, BRASS, "front shroud")
    for k = 0, 6 do
      local run = {}
      local function flush()
        if #run > 2 then
          local pts = {}
          for n = 1, #run do pts[#pts + 1] = {-(run[n].c + run[n].dc), run[n].s + run[n].ds} end
          for n = #run, 1, -1 do pts[#pts + 1] = {-(run[n].c - run[n].dc), run[n].s - run[n].ds} end
          part("vane", extrude(profile.polygon(pts), P(-0.299), P(-0.270)), BRASS)
        end
        run = {}
      end
      for i = 0, 32 do
        local rr = 0.052 + (0.146 - 0.052) * i / 32
        local t = k * 2 * math.pi / 7 + (i / 32) ^ 1.1 * 1.35
        local c, sn = rr * math.cos(t), rr * math.sin(t)
        if c > 0.004 and sn > 0.004 then flush() else
          run[#run + 1] = {c = c, s = sn, dc = -0.0042 * math.sin(t + 0.5), ds = 0.0042 * math.cos(t + 0.5)}
        end
      end
      flush()
    end
    r({{0.0, 0}, {0.020, 0}, {0.040, 0.030}, {0.040, 0.050}, {0.0, 0.050}}, -0.325, -0.265, BRASS, "impeller hub")
    hex(P(-0.337), Y, 0.018, 0.012, BOLT)
    -- mechanical seal
    cyl(P(-0.255), P(-0.232), 0.038, GALV, "seal seat")
    for i = 0, 4 do ring(P(-0.228 + i * 0.008), Y, 0.028, 0.0042, BOLT, "seal spring", 12) end
    cyl(P(-0.245), P(-0.236), 0.040, BLACK, "seal face")
  end
  -- bearing bracket with two bearings, shaft, coupling guard
  r({{cut and 0.051 or 0.02, 0}, {0.095, 0}, {0.095, 0.02}, {0.070, 0.035}, {0.066, 0.165}, {0.082, 0.18}, {0.082, 0.20}, {cut and 0.051 or 0.02, 0.20}},
    -0.221, -0.021, CAST, "bearing housing")
  if cut then
    cyl(P(-0.325), P(0.14), 0.021, GALV, "shaft")
    for _, yb in ipairs{-0.19, -0.07} do
      cyl(P(yb), P(yb + 0.026), 0.028, BOLT, "inner race", 0.021)
      for k = 0, 9 do
        local t = math.pi / 2 + k * 2 * math.pi / 13
        local q = P(yb + 0.013) + V(math.cos(t), 0, math.sin(t)) * 0.0395
        cyl(q - Y * 0.009, q + Y * 0.009, 0.0095, GALV, "bearing ball")
      end
      r({{0.043, 0}, {0.051, 0}, {0.051, 0.026}, {0.043, 0.026}}, yb, yb + 0.026, BOLT, "outer race")
    end
  end
  box(x - 0.02, y0 - 0.14, 0.30, x + 0.02, y0 - 0.06, ZA - 0.066, CAST, "bracket foot")
  box(x - 0.08, y0 - 0.15, 0.30, x + 0.08, y0 - 0.05, 0.315, CAST, "bracket sole")
  cyl(P(-0.024), P(0.02), 0.021, GALV, "shaft end")
  cyl(P(0.015), P(0.052), 0.052, BOLT, "coupling half")
  cyl(P(0.066), P(0.10), 0.052, BOLT, "coupling half")
  cyl(P(0.052), P(0.066), 0.0325, BLACK, "coupling insert")
  for k = 0, 5 do
    local e = radial(k * 60 + 15)
    cyl(P(0.052) + e * 0.040, P(0.066) + e * 0.040, 0.0095, BLACK, "coupling jaw")
    hex(P(0.015) + e * 0.038, Y * -1, 0.0075, 0.006, GALV)
  end
  if cut then
    rm({{0.079, 0}, {0.083, 0}, {0.083, 0.164}, {0.079, 0.164}}, -0.024, 0.14, GALV, "coupling guard")
    for i = 1, 5 do torus(P(-0.015 + i * 0.026), Y, 0.083, 0.0024, radial(MLO), math.rad(360 - (MHI - MLO)), BOLT, "guard rib", 10) end
  else
    cyl(P(-0.024), P(0.14), 0.082, GALV, "coupling guard", 0.079)
    for i = 1, 5 do ring(P(-0.015 + i * 0.026), Y, 0.083, 0.0022, BOLT, "guard rib", 20) end
  end
  box(x - 0.006, y0 + 0.02, 0.30, x + 0.006, y0 + 0.10, ZA - 0.078, GALV, "guard stay")
  -- motor: end shields, finned frame, terminal box, fan cowl
  rm({{cut and 0.052 or 0, 0}, {0.125, 0}, {0.125, 0.03}, {cut and 0.052 or 0, 0.045}}, 0.135, 0.18, MOTOR, "drive end shield")
  rm({{cut and 0.095 or 0, 0}, {0.112, 0}, {0.112, 0.27}, {cut and 0.095 or 0, 0.27}}, 0.18, 0.45, MOTOR, "motor frame")
  for i = 0, 31 do
    local t = (i + 0.5) * 2 * math.pi / 32
    local e = V(math.cos(t), 0, math.sin(t))
    local skip = (math.sin(t) > 0.86) or (cut and removed(e))
    if not skip then
      -- a radial blade: the section lies in the (-x, z) plane of an extrusion along +y
      local q, w = {}, V(-e.z, 0, e.x) * 0.0027
      for _, k in ipairs{{0.109, -1}, {0.133, -1}, {0.133, 1}, {0.109, 1}} do
        local v = e * k[1] + w * k[2]
        q[#q + 1] = {-v.x, v.z}
      end
      part("cooling fin", extrude(profile.polygon(q), P(0.19), P(0.44)), MOTOR)
    end
  end
  if cut then
    -- stator sectioned with its windings; rotor and shaft stay whole, as on a drawing
    for k = 0, 15 do
      local ya = 0.215 + k * 0.0126
      rm({{0.064, 0}, {0.095, 0}, {0.095, 0.0108}, {0.064, 0.0108}}, ya, ya + 0.0108, LAMIN, "stator lamination")
      rev({{0.020, 0}, {0.056, 0}, {0.056, 0.0108}, {0.020, 0.0108}}, P(ya), P(ya + 0.0108), LAMIN, "rotor lamination")
    end
    for k = 0, 23 do
      local e = radial(k * 15 + 7.5)
      cyl(P(0.212) + e * 0.056, P(0.420) + e * 0.056, 0.0038, GALV, "rotor bar")
      if not removed(e) then cyl(P(0.19) + e * 0.074, P(0.44) + e * 0.074, 0.0062, COPPER, "winding coil") end
    end
    for _, ya in ipairs{0.189, 0.201, 0.429, 0.441} do
      for _, rr in ipairs{0.0715, 0.0835} do
        torus(P(ya), Y, rr, 0.0062, radial(MLO), math.rad(360 - (MHI - MLO)), COPPER, "end winding", 20)
      end
    end
    for _, ya in ipairs{0.203, 0.4148} do
      rev({{0.020, 0}, {0.050, 0}, {0.050, 0.012}, {0.020, 0.012}}, P(ya), P(ya + 0.012), BOLT, "rotor end ring")
    end
    bearing(0.150, 0.021, 0.052, rm)
    bearing(0.462, 0.021, 0.052, rm)
    cyl(P(0.505), P(0.545), 0.036, BLACK, "fan hub")
    for k = 0, 7 do
      local e = radial(k * 45 + 10)
      bar(P(0.525) + e * 0.030, P(0.525) + e * 0.100, 0.006, 0.006, BLACK, "fan blade")
      bar(P(0.513) + e * 0.070, P(0.537) + e * 0.070, 0.024, 0.006, BLACK, "fan blade")
    end
    cyl(P(0.10), P(0.54), 0.021, BOLT, "motor shaft")
  end
  rm({{cut and 0.052 or 0, 0}, {0.125, 0}, {0.125, 0.03}, {cut and 0.052 or 0, 0.045}}, 0.45, 0.495, MOTOR, "non drive shield")
  rm({{0.105, 0}, {0.125, 0}, {0.130, 0.02}, {0.130, 0.10}, {0.105, 0.12}, {0.104, 0.115}, {0.124, 0.098}, {0.124, 0.02}},
    0.495, 0.615, STEEL, "fan cowl")
  for i = 1, 4 do ring(P(0.612), Y, i * 0.024, 0.003, STEEL, "cowl grille", 18) end
  for i = 0, 2 do
    local t = i * math.pi / 3
    bar(P(0.612) + V(math.cos(t), 0, math.sin(t)) * -0.105, P(0.612) + V(math.cos(t), 0, math.sin(t)) * 0.105, 0.005, 0.005, STEEL, "grille spoke")
  end
  box(x - 0.055, y0 + 0.24, ZA + 0.108, x + 0.055, y0 + 0.37, ZA + 0.165, MOTOR, "terminal box")
  box(x - 0.062, y0 + 0.233, ZA + 0.165, x + 0.062, y0 + 0.377, ZA + 0.177, STEEL, "terminal lid")
  for _, sx in ipairs{-1, 1} do
    for _, sy in ipairs{-1, 1} do hex(V(x + sx * 0.048, y0 + 0.305 + sy * 0.058, ZA + 0.177), Z, 0.008, 0.006, BOLT) end
  end
  cyl(V(x + 0.055, y0 + 0.30, ZA + 0.135), V(x + 0.085, y0 + 0.30, ZA + 0.135), 0.018, BRASS, "cable gland")
  for _, ya in ipairs{0.19, 0.42} do
    box(x - 0.13, y0 + ya - 0.02, 0.30, x + 0.13, y0 + ya + 0.03, 0.315, MOTOR, "motor foot")
    for _, sx in ipairs{-1, 1} do
      box(x + sx * 0.085 - 0.015, y0 + ya - 0.015, 0.315, x + sx * 0.085 + 0.015, y0 + ya + 0.025, ZA - 0.07, MOTOR, "foot web")
      hex(V(x + sx * 0.115, y0 + ya + 0.005, 0.315), Z, 0.016, 0.014, BOLT)
    end
  end
  -- nameplate and rotation arrow
  local side = cut and -1 or 1                    -- the cut takes the frame away on the other side
  box(math.min(x + side * 0.108, x + side * 0.135), y0 + 0.27, ZA - 0.035, math.max(x + side * 0.108, x + side * 0.135), y0 + 0.36, ZA + 0.025, BRASS, "nameplate")
  local _ = ax
end

-- ====================================================================== scene 1: cutaway
if scene == 1 then
  box(-3.0, -5.0, -0.2, 5.0, 2.8, 0, FLOOR, "floor")
  box(-3.3, -5.0, 0, -3.0, 2.8, 3.4, WALL, "wall")
  box(-3.3, 2.8, 0, 5.0, 3.1, 3.4, WALL, "wall")
  pump(0, 0, true)
  -- short suction and discharge spools with their flanged joints
  cyl(V(0, -0.45, ZA), V(0, -0.47, ZA), 0.11, STEEL, "counter flange", 0.062, true)
  boltring(V(0, -0.47, ZA), Y * -1, 0.09, 8, 0.008, 0.044)
  cyl(V(0, -0.47, ZA), V(0, -0.82, ZA), 0.062, STEEL, "suction spool", 0.054, true)
  cyl(V(0, -0.30, ZA + 0.30), V(0, -0.30, ZA + 0.322), 0.11, STEEL, "counter flange", 0.048, true)
  boltring(V(0, -0.30, ZA + 0.322), Z, 0.09, 8, 0.008, 0.044)
  cyl(V(0, -0.30, ZA + 0.322), V(0, -0.30, ZA + 0.62), 0.057, STEEL, "discharge spool", 0.048, true)
  gauge(V(-0.057, -0.30, ZA + 0.48), X * -1, Y * -1, 0.05)
  stand(V(0, -0.72, ZA), Y, 25, 0.062)
  return
end

-- ====================================================================== scene 0: plant room
-- layout shared by the three runs
local HPY0, HPY1, HPZ = 4.65, 6.35, 1.72
local Yce, Ycr, Ycf, Ybe, Ybf = 4.9, 5.75, 6.15, 4.9, 5.3 -- nozzle rows
local BY, BZ0, BZ1 = 7.20, 0.42, 2.45
local B1X, B2X = 6.05, 7.45
local PX0, PX1 = 1.95, 2.72 -- fixed and pressure plate faces
local TRAY_X, TRAY_Y = {0.50, 3.27, 5.18, 7.0, 9.96}, 2.99 -- tray posts: clear of the plinths and the valve wheel at x 0.75
-- goal posts: x, front y, back y; the front post at x 5.45 also carries the pipe rack beside it
local GOALS = {{1.42, 4.45, 6.53}, {3.30, 4.45, 6.53}, {5.45, 4.36, 6.53}}
for _, x in ipairs(TRAY_X) do FEET[#FEET + 1] = {x, TRAY_Y} end
for _, g in ipairs(GOALS) do
  FEET[#FEET + 1] = {g[1], g[2]}
  FEET[#FEET + 1] = {g[1], g[3]}
end
local function gully(x, y, z) -- z: top of the plinth it is set in
  z = z or 0
  box(x - 0.13, y - 0.13, z, x + 0.13, y + 0.13, z + 0.004, GALV, "gully frame")
  box(x - 0.11, y - 0.11, z + 0.004, x + 0.11, y + 0.11, z + 0.005, INK, "gully sump")
  for i = -3, 3 do box(x - 0.11, y + i * 0.03 - 0.006, z + 0.005, x + 0.11, y + i * 0.03 + 0.006, z + 0.012, GALV, "gully bar") end
end
if stage == 1 then
-- shell: floor, back and left walls, door, gully and channel
if plan then
  box(-0.3, -0.3, -0.25, RW + 0.3, RD + 0.3, 0, FLOOR, "floor slab")
else
  box(-0.3, -7, -0.25, RW + 6, RD + 0.3, -0.006, FLOOR, "floor slab")
  for i = 0, 4 do
    local y = -7 + i * 3
    box(0, y, -0.006, RW + 6, math.min(y + 2.994, RD), 0, FLOOR, "floor bay")
  end
end
local DX0, DX1, DH = 0.25, 1.35, 2.15
local WH = RH + 2
box(-0.3, RD, 0, DX0, RD + 0.3, WH, WALL, "back wall")
box(DX1, RD, 0, RW + 0.6, RD + 0.3, WH, WALL, "back wall")
box(DX0, RD, DH, DX1, RD + 0.3, WH, WALL, "door head")
box(-0.3, plan and -0.3 or -7, 0, 0, RD, WH, WALL, "left wall")
if not plan then
box(RW + 0.3, -7, 0, RW + 0.6, RD, WH, WALL, "side wall")
-- walkway line
box(0.3, 0.20, 0, RW, 0.27, 0.005, YELLOW, "floor marking")
-- ceiling beams along the back and left walls, with linear luminaires
box(0, RD - 0.34, RH + 0.12, RW + 0.3, RD, RH + 0.50, WALL, "ceiling beam")
box(0, -7, RH + 0.12, 0.34, RD - 0.34, RH + 0.50, WALL, "ceiling beam")
for i = 0, 4 do
  local x = 1.2 + i * 2.5
  box(x, RD - 0.27, RH + 0.075, x + 1.5, RD - 0.11, RH + 0.12, STEEL, "luminaire housing")
  box(x + 0.02, RD - 0.25, RH + 0.065, x + 1.48, RD - 0.13, RH + 0.075, LAMP, "luminaire diffuser")
end
end
for _, x in ipairs{DX0, DX1 - 0.05} do box(x, RD - 0.012, 0, x + 0.05, RD + 0.12, DH, STEEL, "door frame") end
box(DX0 + 0.05, RD - 0.012, DH - 0.05, DX1 - 0.05, RD + 0.12, DH, STEEL, "door frame head")
box(DX0 + 0.055, RD + 0.03, 0.008, DX1 - 0.055, RD + 0.075, DH - 0.055, DOOR, "door leaf")
box(DX0 + 0.16, RD + 0.018, 1.45, DX0 + 0.36, RD + 0.03, 1.75, GALV, "vision panel frame")
box(DX0 + 0.18, RD + 0.015, 1.47, DX0 + 0.34, RD + 0.018, 1.73, INK, "vision glass")
for _, z in ipairs{0.25, 1.1, 1.9} do cyl(V(DX1 - 0.06, RD + 0.02, z - 0.06), V(DX1 - 0.06, RD + 0.02, z + 0.06), 0.012, BOLT, "hinge") end
cyl(V(DX0 + 0.13, RD + 0.03, 1.05), V(DX0 + 0.13, RD - 0.03, 1.05), 0.012, BOLT, "handle spindle")
cyl(V(DX0 + 0.13, RD - 0.03, 1.05), V(DX0 + 0.27, RD - 0.03, 1.05), 0.010, BOLT, "lever handle")
box(DX0 + 0.08, RD + 0.02, 0.01, DX1 - 0.08, RD + 0.03, 0.22, GALV, "kick plate")
-- skirting coving
box(0, plan and 0 or -1.2, 0, 0.02, RD, 0.10, FLOOR, "coved skirting")
box(DX1, RD - 0.02, 0, RW + 0.6, RD, 0.10, FLOOR, "coved skirting")

-- drainage channel with grating in front of the pumps
box(2.9, 0.62, 0.0, 11.6, 0.80, 0.003, INK, "drain channel")
box(2.9, 0.60, 0.0, 11.6, 0.62, 0.008, GALV, "channel edge")
box(2.9, 0.80, 0.0, 11.6, 0.82, 0.008, GALV, "channel edge")
for i = 0, 173 do box(2.93 + i * 0.05, 0.62, 0.003, 2.948 + i * 0.05, 0.80, 0.008, GALV, "grating bar") end

-- heat pumps ------------------------------------------------------------------------
local function heat_pump(x, tag)
  plinth(x - 0.08, HPY0 - 0.08, x + 1.58, HPY1 + 0.08, 0.12)
  for _, px in ipairs{x + 0.12, x + 1.38} do
    for _, py in ipairs{HPY0 + 0.12, HPY1 - 0.12} do
      cyl(V(px, py, 0.12), V(px, py, 0.145), 0.07, BLACK, "anti vibration pad")
      cyl(V(px, py, 0.145), V(px, py, 0.17), 0.018, BOLT, "foot")
    end
  end
  box(x, HPY0, 0.17, x + 1.5, HPY1, 0.25, STEEL, "base rail")
  box(x + 0.012, HPY0 + 0.012, 0.25, x + 1.488, HPY1 - 0.012, HPZ - 0.02, STEEL, "inner frame")
  -- front, side and top panels with shadow joints
  local w = 1.5 / 2
  for i = 0, 1 do
    local a, b = x + i * w + 0.006, x + (i + 1) * w - 0.006
    box(a, HPY0 - 0.006, 0.262, b, HPY0 + 0.014, HPZ - 0.032, PANEL, "front door")
    local hx = i == 0 and b - 0.06 or a + 0.06
    box(hx - 0.012, HPY0 - 0.022, 0.95, hx + 0.012, HPY0 - 0.006, 1.10, BLACK, "panel latch")
  end
  for k = 0, 9 do box(x + 0.83, HPY0 - 0.010, 0.36 + k * 0.035, x + 1.40, HPY0 - 0.006, 0.374 + k * 0.035, STEEL, "louvre") end
  box(x + 0.20, HPY0 - 0.016, 1.28, x + 0.55, HPY0 - 0.006, 1.52, STEEL, "controller surround")
  box(x + 0.22, HPY0 - 0.018, 1.30, x + 0.53, HPY0 - 0.016, 1.50, INK, "controller screen")
  box(x + 0.25, HPY0 - 0.019, 1.42, x + 0.40, HPY0 - 0.018, 1.45, BRN, "screen line")
  box(x + 0.25, HPY0 - 0.019, 1.36, x + 0.48, HPY0 - 0.018, 1.37, FACE, "screen line")
  for i = 0, 1 do
    local a, b = HPY0 + 0.02 + i * 0.835, HPY0 + 0.845 + i * 0.835
    box(x + 1.488, a, 0.262, x + 1.506, b, HPZ - 0.032, PANEL, "side panel")
    box(x - 0.006, a, 0.262, x + 0.012, b, HPZ - 0.032, PANEL, "side panel")
    for _, z in ipairs{0.30, HPZ - 0.07} do
      for _, yy in ipairs{a + 0.04, b - 0.04} do cyl(V(x + 1.506, yy, z), V(x + 1.512, yy, z), 0.009, BOLT, "panel screw") end
    end
  end
  box(x - 0.01, HPY0 - 0.01, HPZ - 0.02, x + 1.51, HPY1 + 0.01, HPZ + 0.01, PANEL, "top cover")
  for _, p in ipairs{{x + 1.1, Ycf}, {x + 0.4, Ycr}, {x + 0.4, Ybf}, {x + 1.1, Ybe}} do
    cyl(V(p[1], p[2], HPZ + 0.01), V(p[1], p[2], HPZ + 0.02), 0.14, STEEL, "nozzle collar")
    cyl(V(p[1], p[2], HPZ + 0.01), V(p[1], p[2], HPZ + 0.09), DN[80].r, STEEL, "nozzle stub")
    flange(V(p[1], p[2], HPZ + 0.075), Z, 80)
  end
end
heat_pump(1.65, "HP-01")
heat_pump(3.55, "HP-02")

-- buffer vessels ---------------------------------------------------------------------
local function buffer(x)
  local c = V(x, BY, 0)
  plinth(x - buf_r - 0.08, BY - buf_r - 0.02, x + buf_r + 0.08, BY + buf_r + 0.08, 0.10)
  for i = 0, 2 do
    local t = math.rad(90 + i * 120)
    local px, py = x + math.cos(t) * (buf_r - 0.12), BY + math.sin(t) * (buf_r - 0.12)
    box(px - 0.08, py - 0.08, 0.10, px + 0.08, py + 0.08, 0.115, STEEL, "leg plate")
    box(px - 0.035, py - 0.035, 0.115, px + 0.035, py + 0.035, BZ0 + 0.05, STEEL, "vessel leg")
    hex(V(px + 0.055, py + 0.055, 0.115), Z, 0.014, 0.012, BOLT)
    hex(V(px - 0.055, py - 0.055, 0.115), Z, 0.014, 0.012, BOLT)
  end
  local p = {{0, 0}}
  for i = 1, 12 do
    local t = i / 12 * math.pi / 2
    p[#p + 1] = {buf_r * math.sin(t), 0.20 * (1 - math.cos(t))}
  end
  for i = 0, 12 do
    local t = i / 12 * math.pi / 2
    p[#p + 1] = {buf_r * math.cos(t), (BZ1 - BZ0) + 0.20 + 0.20 * math.sin(t)}
  end
  p[#p] = {0, (BZ1 - BZ0) + 0.40}
  rev(p, c + Z * BZ0, c + Z * (BZ1 + 0.40), ALU, "vessel cladding")
  for _, z in ipairs{BZ0 + 0.20, BZ0 + 0.87, BZ0 + 1.55, BZ1 + 0.20} do
    cyl(c + Z * (z - 0.012), c + Z * (z + 0.012), buf_r + 0.004, ALUD, "cladding band", buf_r - 0.003)
    local q = V(x + buf_r * math.cos(-1.2), BY + buf_r * math.sin(-1.2), z)
    box(q.x - 0.02, q.y - 0.014, q.z - 0.018, q.x + 0.02, q.y + 0.008, q.z + 0.018, BOLT, "band clasp")
  end
  -- nameplate
  local t = math.rad(-62)
  local n = V(math.cos(t), math.sin(t), 0)
  bar(c + n * (buf_r + 0.004) + Z * 1.55, c + n * (buf_r + 0.004) + Z * 1.70, 0.20, 0.008, BRASS, "nameplate")
  -- front nozzles (to the two headers), top outlet with air vent, drain cock
  for _, z in ipairs{0.62, 2.30} do
    local a = V(x, BY - buf_r + 0.03, z)
    cyl(a, a - Y * 0.09, DN[80].r, STEEL, "nozzle")
    cyl(a, a - Y * 0.045, DN[80].c + 0.015, ALUD, "nozzle collar", DN[80].r)
    joint(a - Y * 0.11, Y * -1, 80)
  end
  for _, z in ipairs{0.95, 1.95} do
    local t2 = math.rad(-58)
    local m2 = V(math.cos(t2), math.sin(t2), 0)
    thermometer(c + m2 * (buf_r - 0.004) + Z * z, m2, m2)
  end
  local top = c + Z * (BZ1 + 0.40)
  cyl(top, top + Z * 0.08, DN[100].r, STEEL, "top nozzle")
  joint(top + Z * 0.10, Z, 100)
  local v = V(x - 0.24, BY - 0.1, BZ1 + 0.35)
  cyl(v, v + Z * 0.14, 0.017, STEEL, "vent stub")
  cyl(v + Z * 0.14, v + Z * 0.24, 0.035, BRASS, "air vent")
  cyl(v + Z * 0.24, v + Z * 0.265, 0.012, BLACK, "vent cap")
  local dr = c + Z * BZ0
  cyl(dr, dr - Z * 0.12, 0.021, STEEL, "drain stub")
  cyl(dr - Z * 0.12, dr - Z * 0.17, 0.035, BRASS, "drain cock")
  bar(dr - Z * 0.145, dr - Z * 0.145 - Y * 0.11, 0.016, 0.010, WHEEL, "drain lever")
  cyl(dr - Z * 0.17, dr - Z * 0.26, 0.017, GALV, "drain tail")
  gully(x, BY - 0.02, 0.10)
end
buffer(B1X)
buffer(B2X)

-- expansion vessels
local function exp_vessel(x, y, r, h)
  local p = {{0, 0}}
  for i = 1, 12 do
    local t = i / 12 * math.pi / 2
    p[#p + 1] = {r * math.sin(t), r * 0.45 * (1 - math.cos(t))}
  end
  for i = 0, 12 do
    local t = i / 12 * math.pi / 2
    p[#p + 1] = {r * math.cos(t), h - r * 0.45 + r * 0.45 * math.sin(t)}
  end
  p[#p] = {0, h}
  local z0 = 0.30
  rev(p, V(x, y, z0), V(x, y, z0 + h), VESSEL, "expansion vessel")
  cyl(V(x, y, z0 + h / 2 - 0.012), V(x, y, z0 + h / 2 + 0.012), r + 0.008, BOLT, "vessel seam", r - 0.002)
  for i = 0, 2 do
    local t = math.rad(30 + i * 120)
    local px, py = x + math.cos(t) * r * 0.75, y + math.sin(t) * r * 0.75
    box(px - 0.022, py - 0.022, 0.012, px + 0.022, py + 0.022, z0 + r * 0.25, STEEL, "vessel leg")
    box(px - 0.05, py - 0.05, 0, px + 0.05, py + 0.05, 0.012, STEEL, "leg plate")
    hex(V(px + 0.035, py, 0.012), Z, 0.01, 0.009, BOLT)
  end
  cyl(V(x, y, z0 + h), V(x, y, z0 + h + 0.05), 0.022, BRASS, "charging valve")
  bar(V(x, y - r - 0.002, z0 + h * 0.62), V(x, y - r - 0.002, z0 + h * 0.62 + 0.12), 0.14, 0.006, FACE, "vessel label")
end
exp_vessel(8.55, 6.65, 0.30, 1.05)
exp_vessel(5.75, 1.9, 0.27, 0.90)

-- plate heat exchanger -------------------------------------------------------------------
do
  local yc, w = 3.0, 0.62
  plinth(PX0 - 0.10, yc - 0.45, PX1 + 0.45, yc + 0.45, 0.10)
  local function frame(x0, x1, name)
    box(x0, yc - w / 2, 0.22, x1, yc + w / 2, 1.78, CAST, name)
    for _, s in ipairs{-1, 1} do
      box(x0 - 0.04, yc + s * w / 2 - 0.05, 0.10, x1 + 0.04, yc + s * w / 2 + 0.05, 0.22, CAST, "frame foot")
      hex(V((x0 + x1) / 2, yc + s * (w / 2 + 0.025), 0.22), Z, 0.02, 0.016, BOLT)
    end
  end
  frame(PX0, PX0 + 0.065, "fixed frame plate")
  frame(PX1 - 0.065, PX1, "pressure plate")
  local x = PX0 + 0.068
  local i = 0
  while x < PX1 - 0.095 and not plan do
    local out = (i % 2) * 0.006
    box(x, yc - w / 2 + 0.055 - out, 0.34 - out, x + 0.0066, yc + w / 2 - 0.055 + out, 1.66 + out, GALV, "heat plate")
    box(x + 0.0066, yc - w / 2 + 0.064, 0.349, x + 0.0126, yc + w / 2 - 0.064, 1.651, BLACK, "plate gasket")
    box(x, yc - 0.03, 1.66, x + 0.0066, yc + 0.03, 1.701, GALV, "plate lug")
    box(x, yc - 0.03, 0.289, x + 0.0066, yc + 0.03, 0.341, GALV, "plate lug")
    x = x + 0.0126
    i = i + 1
  end
  box(PX0, yc - 0.04, 1.70, PX1 + 0.36, yc + 0.04, 1.755, STEEL, "carrying bar")
  box(PX0, yc - 0.03, 0.25, PX1 + 0.36, yc + 0.03, 0.29, STEEL, "guide bar")
  box(PX1 + 0.32, yc - 0.05, 0.10, PX1 + 0.40, yc + 0.05, 1.80, CAST, "support column")
  box(PX1 + 0.26, yc - 0.12, 0.10, PX1 + 0.46, yc + 0.12, 0.115, CAST, "column plate")
  for _, s in ipairs{-1, 1} do
    for _, z in ipairs{0.29, 0.78, 1.24, 1.72} do
      local y = yc + s * (w / 2 - 0.022)
      cyl(V(PX0 - 0.02, y, z), V(PX1 + 0.10, y, z), 0.012, BOLT, "tie rod")
      cyl(V(PX1, y, z), V(PX1 + 0.006, y, z), 0.032, BOLT, "washer")
      hex(V(PX1 + 0.006, y, z), X, 0.027, 0.024, BOLT)
      cyl(V(PX0 - 0.006, y, z), V(PX0, y, z), 0.032, BOLT, "washer")
      hex(V(PX0 - 0.03, y, z), X, 0.027, 0.024, BOLT)
    end
  end
  for _, q in ipairs{{2.82, 1.42}, {2.82, 0.58}, {3.20, 0.58}, {3.20, 1.42}} do
    flange(V(PX0 - 0.035, q[1], q[2]), X * -1, 100)
  end
end

end -- stage 1

-- pipework -------------------------------------------------------------------------------
local FR = Y * -1 -- the side markers and dials face
local FY, FZ, RY = 7.22, 1.32, 7.66
local S1Y, P1Y, D1Y = 1.10, 2.45, 2.15
local S2Y, P2Y = 1.10, 2.45
local P1, P2 = {3.75, 4.60}, {8.55, 9.50}
if stage == 2 then
-- source side of the plate exchanger, through the left wall
for _, q in ipairs{{1.42, false}, {0.58, true}} do
  local z, out = q[1], q[2]
  local pts = {V(0, 2.82, z), V(PX0 - 0.09, 2.82, z)}
  joint(V(PX0 - 0.05, 2.82, z), X, 100)
  cyl(V(0, 2.82, z), V(0.02, 2.82, z), DN[100].c + 0.06, GALV, "wall sleeve plate", DN[100].c)
  if out then
    pipe{pts = pts, dn = 100, band = BRN, reverse = true, fit = {{1, 0.75, "gate", Z}},
         taps = {{1, 1.45, "therm", Z, X}}, marks = {{1, 0.3, FR}}, name = "source return"}
  else
    pipe{pts = pts, dn = 100, band = BRN, fit = {{1, 0.55, "bfv", Z}, {1, 1.20, "strainer", Z * -1}},
         taps = {{1, 1.62, "gauge", Z, FR}}, marks = {{1, 0.18, FR}}, name = "source flow"}
  end
end

-- heat pump side of the exchanger: brine flow header
pipe{pts = {V(PX0 - 0.04, 3.20, 1.42), V(1.15, 3.20, 1.42), V(1.15, 3.20, 3.0), V(1.15, Ybf, 3.0), V(3.95, Ybf, 3.0)},
     dn = 100, band = BRN, fit = {{1, 0.04, "joint"}, {2, 0.9, "bfv", X}},
     marks = {{2, 0.35, FR}, {3, 1.0, X}, {4, 1.6, FR}}, taps = {{4, 0.5, "vent", Z}, {1, 0.3, "drain", Z * -1}}, name = "brine flow"}
for _, hx in ipairs{1.65, 3.55} do
  local x = hx + 0.4
  pipe{pts = {V(x, Ybf, HPZ + 0.085), V(x, Ybf, 3.0)}, dn = 80, band = BRN, reverse = true,
       fit = {{1, 0.24, "flex"}, {1, 0.62, "bfv", X}}, taps = {{1, 1.0, "therm", FR, FR}}, name = "brine branch"}
  tee(V(x, Ybf, 3.0), Z * -1, 100, 80)
end
-- brine return: header over the pumps side, down to the suction manifold of set 1
pipe{pts = {V(2.75, Ybe, 3.38), V(5.25, Ybe, 3.38), V(5.25, S1Y, 3.38), V(5.25, S1Y, ZA), V(P1[1] - 0.2, S1Y, ZA)},
     dn = 125, band = BRN, fit = {{3, 1.6, "bfv", X * -1}},
     marks = {{1, 0.8, FR}, {2, 1.3, X}, {3, 0.55, X}}, taps = {{1, 0.35, "vent", Z}, {4, 0.3, "drain", Z * -1}, {3, 2.2, "therm", X, FR}}, name = "brine return"}
for _, hx in ipairs{1.65, 3.55} do
  local x = hx + 1.1
  pipe{pts = {V(x, Ybe, HPZ + 0.085), V(x, Ybe, 3.38)}, dn = 80, band = BRN,
       fit = {{1, 0.24, "flex"}, {1, 0.7, "gate", X}}, name = "brine out"}
  tee(V(x, Ybe, 3.38), Z * -1, 125, 80)
end
joint(V(4.36, S1Y, ZA), X, 125)

-- set 1 discharge back to the exchanger
dished(V(P1[1] - 0.2, S1Y, ZA), X * -1, 125)
dished(V(P1[2] + 0.2, D1Y, 2.05), X, 100)
pipe{pts = {V(P1[2] + 0.2, D1Y, 2.05), V(1.55, D1Y, 2.05), V(1.55, 3.85, 2.05), V(1.55, 3.85, 0.58), V(1.55, 3.20, 0.58), V(PX0 - 0.04, 3.20, 0.58)},
     dn = 100, band = BRN, marks = {{1, 0.7, FR}}, fit = {{5, 0.19, "joint"}}, name = "brine to exchanger"}

end -- stage 2

if stage == 3 then
-- heat pump heating side
pipe{pts = {V(2.55, Ycf, 2.34), V(B2X + 0.2, Ycf, 2.34)}, dn = 100, band = SUP, marks = {{1, 2.8, FR}, {1, 4.1, FR}}, name = "hp flow header"}
dished(V(2.55, Ycf, 2.34), X * -1, 100)
dished(V(B2X + 0.2, Ycf, 2.34), X, 100)
dished(V(1.25, Ycr, 2.68), X * -1, 100)
pipe{pts = {V(1.25, Ycr, 2.68), V(5.25, Ycr, 2.68), V(5.25, Ycr, 0.62), V(9.02, Ycr, 0.62), V(9.02, 7.66, 0.62), V(9.3, 7.66, 0.62)},
     dn = 100, band = RET, reverse = true, fit = {{2, 1.15, "bfv", X * -1}},
     taps = {{1, 1.1, "vent", Z}, {3, 1.6, "drain", Z * -1}, {2, 0.6, "therm", X, FR}}, marks = {{1, 3.35, FR}, {2, 1.6, X}, {3, 2.95, FR}}, name = "return"}
for _, hx in ipairs{1.65, 3.55} do
  local x = hx + 1.1
  pipe{pts = {V(x, Ycf, HPZ + 0.085), V(x, Ycf, 2.34)}, dn = 80, band = SUP, fit = {{1, 0.22, "flex"}}, name = "hp flow"}
  tee(V(x, Ycf, 2.34), Z * -1, 100, 80)
  -- safety valve on the flow, discharge to a tundish and gully
  local s = V(x + 0.02, Ycf, 2.34 + DN[100].c - 0.02)
  cyl(s + X * 0.14, s + X * 0.14 + Z * 0.10, 0.022, STEEL, "safety valve stub")
  local v = s + X * 0.14 + Z * 0.10
  cyl(v, v + Z * 0.07, 0.038, BRASS, "safety valve body")
  cyl(v + Z * 0.07, v + Z * 0.17, 0.030, BRASS, "spring bonnet")
  cyl(v + Z * 0.17, v + Z * 0.20, 0.022, WHEEL, "lifting cap")
  local e = v + Z * 0.035
  local ex, ey = hx + 1.58, HPY0 - 0.43 -- down in front of the plinth
  cyl(e, V(ex, e.y, e.z), 0.017, GALV, "discharge pipe")
  cyl(V(ex, e.y, e.z), V(ex, ey, e.z), 0.017, GALV, "discharge pipe")
  cyl(V(ex, ey, e.z), V(ex, ey, 0.30), 0.017, GALV, "discharge pipe")
  for _, p in ipairs{V(ex, e.y, e.z), V(ex, ey, e.z)} do
    cyl(p - Z * 0.025, p + Z * 0.025, 0.024, GALV, "elbow")
  end
  rev({{0.022, 0}, {0.028, 0}, {0.060, 0.08}, {0.054, 0.08}}, V(ex, ey, 0.17), V(ex, ey, 0.25), GALV, "tundish")
  cyl(V(ex, ey, 0.012), V(ex, ey, 0.17), 0.022, GALV, "tundish pipe")
  gully(ex, ey)
  local xr = hx + 0.4
  pipe{pts = {V(xr, Ycr, HPZ + 0.085), V(xr, Ycr, 2.68)}, dn = 80, band = RET, reverse = true,
       fit = {{1, 0.22, "flex"}, {1, 0.571, "strainer", X}}, name = "hp return"}
  tee(V(xr, Ycr, 2.68), Z * -1, 100, 80, 0.012) -- short: the strainer bolts end just below it
end
for _, x in ipairs{B1X, B2X} do
  for _, q in ipairs{{Ycf, 2.30}, {Ycr, 0.62}} do
    -- the shut-off valve is bolted to the vessel nozzle; the insulation stops short of its bolts
    pipe{pts = {V(x, q[1], q[2]), V(x, BY - buf_r - 0.08, q[2])}, dn = 80, name = "buffer branch",
         fit = {{1, -0.0565, "bfv", X, "b"}}}
    tee(V(x, q[1], q[2]), Y, 100, 80)
  end
end
-- short rise from the tee into the upper nozzles (header 40 mm above the nozzle axis)

-- vessel connections
pipe{pts = {V(8.55, 6.65, 0.312), V(8.55, 6.65, 0.22), V(8.55, Ycr, 0.22), V(8.55, Ycr, 0.55)}, dn = 25, name = "ev2"}
pipe{pts = {V(5.75, 1.9, 0.31), V(5.75, 1.9, 0.22), V(5.75, S1Y, 0.22), V(5.25, S1Y, 0.22), V(5.25, S1Y, 0.55)}, dn = 25, name = "ev1"}

-- buffer outlets to set 2 suction
pipe{pts = {V(B1X, BY, 2.97), V(B1X, BY, 3.22), V(8.0, BY, 3.22), V(8.0, S2Y, 3.22), V(8.0, S2Y, ZA), V(P2[2] + 0.2, S2Y, ZA)},
     dn = 125, band = SUP, fit = {{4, 1.5, "bfv", X * -1}},
     marks = {{2, 0.5, FR}, {3, 4.2, X}, {4, 0.55, X}}, taps = {{2, 1.0, "vent", Z}, {5, 0.3, "drain", Z * -1}, {4, 2.1, "therm", X, FR}}, name = "buffer outlet"}
pipe{pts = {V(B2X, BY, 2.97), V(B2X, BY, 3.22)}, dn = 100, name = "buffer 2 outlet"}
tee(V(B2X, BY, 3.22), Z * -1, 125, 100)
dished(V(P2[2] + 0.2, S2Y, ZA), X, 125)

end -- stage 3

-- pump sets ------------------------------------------------------------------------------
local function pump_set(xs, y0, sy, band_col, dz)
  for i, x in ipairs(xs) do
    if stage == 8 then pump(x, y0, false) elseif stage == (band_col == BRN and 4 or 7) then
    local suction = y0 - 0.45
    -- header, strainer, valve, rubber joint, pump: flange to flange
    pipe{pts = {V(x, sy, ZA), V(x, suction - 0.003, ZA)}, dn = 100, name = "suction",
         fit = {{1, -0.3525 - FIT.strainer(DN[100]) / 2, "strainer", Z * -1, "b"}, {1, -0.296, "bfv", Z, "b"}, {1, -0.12, "flex", nil, "b"}}}
    tee(V(x, sy, ZA), Y, 125, 100)
    local dy = y0 - 0.30
    pipe{pts = {V(x, dy, ZA + 0.303), V(x, dy, dz)}, dn = 100, band = band_col, name = "discharge",
         fit = {{1, 0.12, "flex", X, "a"}, {1, 0.3395, "check", Y * -1, "a"}, {1, 0.66, "bfv", Y * -1}},
         taps = {{1, 0.88, "gauge", Y * -1, Y * -1}}}
    tee(V(x, dy, dz), Z * -1, 125, 100)
    gauge(V(x, suction - 0.3555 - FIT.strainer(DN[100]) / 2, ZA + DN[100].r + 0.012), Z, FR, 0.045) -- on the strainer body
    -- motor cable in a flexible conduit down from the tray
    end
    if stage == 6 then
    cyl(V(x + 0.085, y0 + 0.30, ZA + 0.135), V(x + 0.17, y0 + 0.30, ZA + 0.135), 0.011, MOTOR, "flexible conduit")
    cyl(V(x + 0.17, y0 + 0.30, ZA + 0.12), V(x + 0.17, y0 + 0.30, 2.62), 0.010, MOTOR, "motor cable conduit")
    -- isolator on a post beside the motor
    post(x + 0.19, y0 + 0.79, 1.30, 0.09)
    box(x + 0.13, y0 + 0.71, 1.05, x + 0.25, y0 + 0.76, 1.25, CAB, "local isolator")
    cyl(V(x + 0.19, y0 + 0.71, 1.15), V(x + 0.19, y0 + 0.685, 1.15), 0.035, WHEEL, "isolator knob")
    box(x + 0.182, y0 + 0.675, 1.12, x + 0.198, y0 + 0.69, 1.18, BLACK, "isolator grip")
    end
  end
  local dy = y0 - 0.30
  return dy
end
pump_set(P1, P1Y, S1Y, BRN, 2.05)
pump_set(P2, P2Y, S2Y, SUP, 2.02)

if stage == 5 then
-- set 2 discharge header to the flow distribution header
local D2Y = P2Y - 0.30
dished(V(P2[1] - 0.2, D2Y, 2.02), X * -1, 125)
pipe{pts = {V(P2[1] - 0.2, D2Y, 2.02), V(10.15, D2Y, 2.02), V(10.15, FY, 2.02), V(10.15, FY, FZ)},
     dn = 125, band = SUP, fit = {{2, 1.3, "gate", Z}}, taps = {{1, 0.6, "vent", Z}, {2, 2.3, "gauge", Z, X}},
     marks = {{2, 0.55, X}, {2, 3.6, X}}, name = "system flow"}
tee(V(10.15, FY, FZ), Z, 200, 125)

-- distribution headers
pipe{pts = {V(9.35, FY, FZ), V(12.45, FY, FZ)}, dn = 200, taps = {{1, 0.5, "vent", Z}, {1, 2.75, "drain", Z * -1}}, name = "flow header"}
pipe{pts = {V(9.30, RY, 0.62), V(12.60, RY, 0.62)}, dn = 200, taps = {{1, 2.9, "drain", Z * -1}}, name = "return header"}
for _, q in ipairs{{9.35, FY, FZ, -1}, {12.45, FY, FZ, 1}, {12.60, RY, 0.62, 1}} do
  local p, u = V(q[1], q[2], q[3]), X * q[4]
  rev({{0, 0}, {DN[200].c, 0}, {DN[200].c * 0.93, 0.045}, {DN[200].c * 0.6, 0.075}, {0, 0.09}}, p, p + u * 0.09, ALU, "dished end")
  cyl(p - u * 0.012, p + u * 0.008, DN[200].c + 0.004, ALUD, "end joint", DN[200].c - 0.004)
end
for i = 0, 2 do
  local xf, xr = 9.62 + i * 1.05 + (i == 0 and -0.02 or 0), 10.55 + i * 0.75
  if i == 0 then xr = 9.95 end
  if i == 1 then xf, xr = 10.75, 11.18 end
  if i == 2 then xf, xr = 11.72, 12.22 end
  cyl(V(xf, RD - 0.012, 3.28), V(xf, RD, 3.28), DN[80].c + 0.055, GALV, "wall sleeve plate")
  cyl(V(xr, RD - 0.012, 2.98), V(xr, RD, 2.98), DN[80].c + 0.055, GALV, "wall sleeve plate")
  pipe{pts = {V(xf, FY, FZ), V(xf, FY, 3.28), V(xf, RD, 3.28)}, dn = 80, band = SUP,
       fit = {{1, 0.42, "bfv", FR}, {1, 1.55, "gate", FR}},
       taps = {{1, 0.82, "therm", FR, FR}, {1, 1.12, "gauge", FR, FR}}, marks = {{2, 0.45, FR}}, name = "circuit flow"}
  tee(V(xf, FY, FZ), Z, 200, 80)
  pipe{pts = {V(xr, RY, 0.62), V(xr, RY, 2.98), V(xr, RD, 2.98)}, dn = 80, band = RET, reverse = true,
       fit = {{1, 0.5, "strainer", X}, {1, 1.95, "bfv", FR}, {1, 2.30, "check", FR}},
       taps = {{1, 1.45, "therm", FR, FR}}, marks = {{1, 1.15, FR}}, name = "circuit return"}
  tee(V(xr, RY, 0.62), Z, 200, 80)
end
for _, x in ipairs{9.42, 11.45, 12.35} do stand(V(x, FY, FZ), X, 200) end
for _, x in ipairs{9.6, 11.6} do
  box(x - 0.04, RY - 0.04, 0, x + 0.04, RY + 0.04, 0.012, GALV, "base plate")
  box(x - 0.025, RY - 0.025, 0.012, x + 0.025, RY + 0.025, 0.62 - DN[200].c, GALV, "header foot")
end

end -- stage 5

if stage == 6 then
-- supports --------------------------------------------------------------------------------
-- goal posts over the heat pump headers
local GZ = 3.68
for _, g in ipairs(GOALS) do
  local x, front, back = g[1], g[2], g[3]
  post(x, front, GZ)
  post(x, back, GZ)
  channel(V(x, x == 5.45 and 4.365 or 4.38, GZ + 0.006), V(x, 6.60, GZ + 0.006))
  for _, q in ipairs{{front, 1}, {back, -1}} do
    bar(V(x, q[1], GZ - 0.30), V(x, q[1] + q[2] * 0.30, GZ), 0.035, 0.035, GALV, "knee brace")
  end
end
for _, x in ipairs{1.42, 3.30} do
  hanger(V(x, Ybf, 3.0), X, 100, GZ)
  hanger(V(x + 1.55, Ycf, 2.34), X, 100, GZ)
end
hanger(V(3.30, Ybe, 3.38), X, 125, GZ)
hanger(V(4.6, Ybe, 3.38), X, 125, GZ)
hanger(V(1.42, Ycr, 2.68), X, 100, GZ)
hanger(V(3.30, Ycr, 2.68), X, 100, GZ)
-- goal posts carrying the long runs to the pump sets
for _, q in ipairs{{3.76, 4.95, 4.90}, {4.34, false, 5.10}} do -- the second row rests on the goal post at x 5.45
  local y = q[1]
  if q[2] then post(q[2], y, 3.68) end
  post(8.45, y, 3.68)
  channel(V(q[3], y, 3.686), V(8.50, y, 3.686))
  hanger(V(5.25, y, 3.38), Y, 125, 3.68)
  hanger(V(8.0, y, 3.22), Y, 125, 3.68)
end
for _, y in ipairs{3.3, 5.3} do stand(V(10.15, y, 2.02), Y, 125) end
stand(V(3.0, D1Y, 2.05), X, 100)
for _, x in ipairs{P1[1] - 0.0, P2[2]} do stand(V((x == P1[1]) and 4.18 or 9.02, (x == P1[1]) and S1Y or S2Y, ZA), X, 125) end
stand(V(1.0, 2.82, 0.58), X, 100)
stand(V(7.0, Ycr, 0.62), X, 100)

-- cable tray over the motors, along the left wall to the cabinet ---------------------------
local function tray(a, b, w)
  local u = (b - a):unit()
  local s = u:cross(Z):unit()
  local L = (b - a):length()
  for _, k in ipairs{-1, 1} do
    bar(a + s * (k * w / 2) + Z * 0.03, b + s * (k * w / 2) + Z * 0.03, 0.004, 0.06, GALV, "tray side")
    bar(a + s * (k * (w / 2 - 0.008)) + Z * 0.058, b + s * (k * (w / 2 - 0.008)) + Z * 0.058, 0.018, 0.004, GALV, "tray lip")
  end
  for i = 0, math.floor(L / 0.25) do
    local p = a + u * (0.04 + i * 0.25)
    if 0.04 + i * 0.25 < L then bar(p - s * (w / 2), p + s * (w / 2), 0.04, 0.008, GALV, "rung") end
  end
  for i = 0, 3 do
    local o = s * (-w / 2 + 0.06 + i * 0.045) + Z * 0.016
    cyl(a + o, b + o, 0.012, BLACK, "cable")
  end
end
local TY = P2Y + 0.30
if not plan then tray(V(0.0, TY, 2.62), V(10.2, TY, 2.62), 0.30) end
for _, x in ipairs(TRAY_X) do
  post(x, TRAY_Y, 2.60)
  channel(V(x, TY + 0.27, 2.5739), V(x, TY - 0.19, 2.5739)) -- the tray rungs rest on it
end
for _, x in ipairs{P1[1], P1[2], P2[1], P2[2]} do
  cyl(V(x + 0.17, TY, 2.62), V(x + 0.17, TY, 2.70), 0.02, BLACK, "cable gland")
end

-- control cabinet on the left wall
do
  local y0, y1 = 4.3, 5.9
  box(0, y0 - 0.02, 0, 0.45, y1 + 0.02, 0.10, STEEL, "cabinet plinth")
  box(0.01, y0, 0.10, 0.40, y1, 2.10, CAB, "control cabinet")
  for i = 0, 1 do
    local a, b = y0 + i * 0.8 + 0.006, y0 + (i + 1) * 0.8 - 0.006
    box(0.40, a, 0.13, 0.425, b, 2.07, CAB, "cabinet door")
    cyl(V(0.425, b - 0.07, 1.1), V(0.45, b - 0.07, 1.1), 0.018, BLACK, "door lock")
    box(0.445, b - 0.085, 1.02, 0.46, b - 0.055, 1.18, BLACK, "door handle")
    for _, z in ipairs{0.3, 1.1, 1.9} do cyl(V(0.427, a + 0.008, z - 0.05), V(0.427, a + 0.008, z + 0.05), 0.008, BOLT, "hinge") end
  end
  box(0.425, y0 + 0.2, 1.45, 0.432, y0 + 0.55, 1.70, INK, "operator panel")
  for i = 0, 3 do cyl(V(0.425, y0 + 1.0 + i * 0.12, 1.75), V(0.445, y0 + 1.0 + i * 0.12, 1.75), 0.022, i == 0 and BRN or FACE, "pilot lamp") end
  cyl(V(0.425, y0 + 1.25, 1.45), V(0.44, y0 + 1.25, 1.45), 0.055, BRASS, "isolator escutcheon")
  box(0.44, y0 + 1.235, 1.40, 0.47, y0 + 1.265, 1.50, WHEEL, "main switch")
end
tray(V(0.16, 0.2, 2.45), V(0.16, 7.9, 2.45), 0.28)
for _, y in ipairs{0.6, 2.0, 4.0, 5.6, 7.2} do
  box(0.0, y - 0.02, 2.40, 0.34, y + 0.02, 2.443, GALV, "wall bracket")
  bar(V(0.0, y, 2.18), V(0.28, y, 2.42), 0.02, 0.02, GALV, "bracket brace")
end
for i = 0, 5 do cyl(V(0.12 + 0.0, 4.7 + i * 0.09, 2.10), V(0.12, 4.7 + i * 0.09, 2.47), 0.012, BLACK, "cabinet cable") end

-- equipment tags: stroke lettering on a white plate, facing n
local GLYPH = {
  ["0"] = {{0, 0, 2, 0, 2, 4, 0, 4, 0, 0}}, ["1"] = {{1, 0, 1, 4, 0, 3}},
  ["2"] = {{0, 4, 2, 4, 2, 2, 0, 2, 0, 0, 2, 0}}, ["-"] = {{0.3, 2, 1.7, 2}},
  A = {{0, 0, 0, 3, 1, 4, 2, 3, 2, 0}, {0, 2, 2, 2}}, B = {{0, 0, 0, 4, 2, 4, 2, 0, 0, 0}, {0, 2, 2, 2}},
  C = {{2, 4, 0, 4, 0, 0, 2, 0}}, E = {{2, 4, 0, 4, 0, 0, 2, 0}, {0, 2, 1.5, 2}},
  H = {{0, 0, 0, 4}, {2, 0, 2, 4}, {0, 2, 2, 2}}, P = {{0, 0, 0, 4, 2, 4, 2, 2, 0, 2}},
  V = {{0, 4, 1, 0, 2, 4}}, X = {{0, 0, 2, 4}, {0, 4, 2, 0}},
}
local function tag(c, n, text, h)
  local r = Z:cross(n)
  local step, unit = h * 0.72, h / 4
  local w = step * #text + h * 0.5
  local function at(x, y, d) return c + r * x + Z * y + n * d end
  local a, b = at(-w / 2, -h * 0.78, 0), at(w / 2, h * 0.78, 0.006)
  box(math.min(a.x, b.x), math.min(a.y, b.y), a.z, math.max(a.x, b.x), math.max(a.y, b.y), b.z, FACE, "tag plate")
  for _, sx in ipairs{-1, 1} do
    cyl(at(sx * (w / 2 - h * 0.14), 0, 0.006), at(sx * (w / 2 - h * 0.14), 0, 0.012), 0.0055, BOLT, "tag screw")
  end
  for i = 1, #text do
    local x0 = -step * #text / 2 + (i - 1) * step + step * 0.18
    for _, line in ipairs(GLYPH[text:sub(i, i)]) do
      for k = 1, #line - 3, 2 do
        local a = at(x0 + line[k] * unit * 0.85, (line[k + 1] - 2) * unit, 0.008)
        local b = at(x0 + line[k + 2] * unit * 0.85, (line[k + 3] - 2) * unit, 0.008)
        local e = (b - a):unit() * (h * 0.05)
        cyl(a - e, b + e, math.max(h * 0.065, 0.004), INK, "tag stroke")
      end
    end
  end
end
for i, x in ipairs(P1) do tag(V(x, P1Y - 0.40, 0.228), FR, i == 1 and "P-01A" or "P-01B", 0.062) end
for i, x in ipairs(P2) do tag(V(x, P2Y - 0.40, 0.228), FR, i == 1 and "P-02A" or "P-02B", 0.062) end
tag(V(2.02, HPY0 - 0.006, 1.62), FR, "HP-01", 0.085)
tag(V(3.92, HPY0 - 0.006, 1.62), FR, "HP-02", 0.085)
tag(V(B1X, BY - buf_r + 0.001, 1.45), FR, "B-01", 0.09)
tag(V(B2X, BY - buf_r + 0.001, 1.45), FR, "B-02", 0.09)
tag(V(5.75, 1.9 - 0.27 + 0.001, 0.62), FR, "EV-01", 0.055)
tag(V(8.55, 6.65 - 0.30 + 0.001, 0.70), FR, "EV-02", 0.055)
tag(V(2.20, 3.0 - 0.04, 1.728), FR, "HX-01", 0.045)
tag(V(0.425, 4.75, 1.92), X, "CP-01", 0.07)

-- ventilation duct along the back wall ------------------------------------------------------
do
  local y0, y1, z0, z1, x0, x1 = RD - 0.62, RD - 0.08, 3.62, 4.02, 0.0, 9.1
  box(x0, y0, z0, x1, y1, z1, GALV, "supply duct")
  local x = x0 + 0.02
  while x < x1 do
    box(x, y0 - 0.028, z0 - 0.028, x + 0.016, y1 + 0.028, z1 + 0.028, ALUD, "duct flange")
    box(x + 0.019, y0 - 0.028, z0 - 0.028, x + 0.035, y1 + 0.028, z1 + 0.028, ALUD, "duct flange")
    for _, yy in ipairs{y0 - 0.014, y1 + 0.014} do
      for _, zz in ipairs{z0 - 0.014, z1 + 0.014} do hex(V(x - 0.008, yy, zz), X, 0.010, 0.05, BOLT) end
    end
    x = x + 1.25
  end
  box(x1 - 0.004, y0 - 0.02, z0 - 0.02, x1 + 0.02, y1 + 0.02, z1 + 0.02, ALUD, "end cap")
  for _, gx in ipairs{2.0, 5.3, 7.8} do
    box(gx - 0.32, y0 - 0.02, z0 + 0.06, gx + 0.32, y0, z1 - 0.06, CAB, "grille frame")
    for k = 0, 6 do box(gx - 0.29, y0 - 0.028, z0 + 0.09 + k * 0.033, gx + 0.29, y0 - 0.018, z0 + 0.10 + k * 0.033, STEEL, "grille blade") end
  end
  for _, sx in ipairs{0.7, 3.2, 5.7, 8.2} do
    channel(V(sx, RD, z0 - 0.075), V(sx, y0 - 0.08, z0 - 0.075))
    bar(V(sx, RD - 0.01, z0 - 0.42), V(sx, y0 + 0.02, z0 - 0.08), 0.035, 0.035, GALV, "bracket brace")
    box(sx - 0.05, RD - 0.012, z0 - 0.48, sx + 0.05, RD, z0 - 0.02, GALV, "bracket plate")
    for _, zz in ipairs{z0 - 0.45, z0 - 0.14} do hex(V(sx, RD - 0.024, zz), Y, 0.014, 0.012, BOLT) end
  end
end
end -- stage 6
