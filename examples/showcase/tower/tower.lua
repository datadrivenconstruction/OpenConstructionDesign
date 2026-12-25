-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
-- A 30-storey office tower with a unitised curtain wall, its facade joint and a typical floor.
-- ddc run --new tower.lua --out shell.ddc --allow-many                          (the tower with its core and columns)
-- ddc run shell.ddc tower.lua --out tower.ddc --allow-many --append --param view=site  (lobby, plaza, context)
-- ddc run --new tower.lua --out joint.ddc --param view=joint                    (slab-edge facade joint, 1:1)
-- ddc run --new tower.lua --out sample.ddc --param view=sample  (split mullion cut sample)
-- ddc run --new tower.lua --out floor.ddc --param view=plan                     (typical floor, for the drawing)
-- The building takes two passes: one script run is limited to 200 000 steps. The second run adds to the first
-- (versions before 2.1.3 always add and do not know --append: leave it out there).
-- Drawing sheet of the typical floor:
-- ddc tool --batch floor_sheet.json --project floor.ddc --out sheets.ddc
-- ddc open sheets.ddc --export pdf floor.pdf

local view    = param("view", "tower")          -- tower | site | joint | sample | plan
local floors  = param("office_floors", 28, {min = 3, max = 40})
local FH      = param("floor_height", "4 m", {min = "3.4 m", max = "5 m"})
local LH      = param("lobby_height", "8 m", {min = "6 m", max = "10 m"})
local A       = param("half_length", "23 m", {min = "15 m", max = "40 m"})
local B       = param("half_width", "15.5 m", {min = "10 m", max = "30 m"})
local round_n = param("plan_squareness", 2.7, {min = 2.0, max = 5.0})
local module_w = param("facade_module", "1500 mm", {min = "1200 mm", max = "2400 mm"})
local fin_max = param("fin_depth", "450 mm", {min = "200 mm", max = "700 mm"})

local V = vec3
local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude(profile.rect(x1 - x0, y1 - y0), V((x0 + x1) / 2, (y0 + y1) / 2, z0), V((x0 + x1) / 2, (y0 + y1) / 2, z1)), mat)
end
-- four walls of thickness t around a rectangle, open at the ends
local function shell(name, x0, y0, z0, x1, y1, z1, t, mat)
  return part(name, extrude(profile.rhs(x1 - x0, y1 - y0, t), V((x0 + x1) / 2, (y0 + y1) / 2, z0), V((x0 + x1) / 2, (y0 + y1) / 2, z1)), mat)
end
local function prism(name, pts, z0, z1, mat)
  return part(name, extrude(profile.polygon(pts), V(0, 0, z0), V(0, 0, z1)), mat)
end
local function rod(name, a, b, r, mat) return part(name, extrude(profile.circle(r), a, b), mat) end

-- "Paint" and "Coating" names render as plain surfaces in the colour after "#"
local M = {
  glass    = "glass clear #a9c9d1",
  spandrel = "Paint spandrel #56636b",
  frame    = "Coating anodised #4d4a46",
  fin      = "Coating champagne #a8a093",
  alu      = "Coating mill #bfc3c7",
  steel    = "Coating galvanised #878f96",
  dsteel   = "Coating dark #3f444a",
  slab     = "Paint concrete #b9b6ae",
  ceiling  = "Paint ceiling #f1ede4",
  carpet   = "Paint carpet #77726a",
  core     = "Paint oak #a97c52",
  led      = "Paint led #fff0cf",
  blind    = "Paint blind #e7e2d6",
  stone    = "Paint limestone #cfc8ba",
  paver    = "Paint granite #b4b0a8",
  bed      = "Paint mortar #6e6a63",
  timber   = "Paint cedar #9b6a44",
  hedge    = "Paint foliage #56683f",
  soil     = "Paint soil #5a4636",
  context  = "Paint context #d9d6cf",
  asphalt  = "Paint asphalt #66696e",
  rubber   = "Paint rubber #232427",
  wool     = "Paint wool #c9b16a",
  pa       = "Paint polyamide #34363a",
  red      = "Paint firestop #b4553a",
  lit      = "Paint lit ceiling #ffd9a0",
  wood     = "Paint desk oak #b88a5c",
  chip     = "Paint chipboard #b79a72",
  cglass   = "Paint context glazing #6f808c",
  context2 = "Paint context warm #c6b9a9",
  context3 = "Paint context cool #b4bac0",
  foam     = "Paint foam #2e3033",
  sealant  = "Paint sealant #26272a",
  butyl    = "Paint butyl #111214",
  spacer   = "Coating spacer #d9dcdf",
  desiccant= "Paint desiccant #c29a5b",
  gedge    = "Paint glass edge #7aab9d",
  block    = "Paint setting block #34443c",
  stainless= "Coating stainless #cfd2d4",
  galv     = "Coating zinc galvanised #a3aab0",
  bracket  = "Coating bracket #7c858e",
  rebar    = "Paint rebar #6a5446",
  foil     = "Coating foil #dfe2e4",
  nfin     = "Coating fin satin #9ea3a7",
  screed   = "Paint screed #c9c5bb",
  gypsum   = "Paint gypsum #d8d3c6",
}

-- ---- plan outline ----
local function sgn(x) return x < 0 and -1 or 1 end
local memo = {}
local function superellipse(a, b, cx, off)
  local key = string.format("%g %g %g %g", a, b, cx, off or 0)
  if memo[key] then return memo[key] end
  -- dense points of |x/a|^n + |y/b|^n = 1, then offset outwards by `off`
  local N, pts = 192, {}
  for i = 0, N - 1 do
    local t = 2 * math.pi * i / N
    local c, s = math.cos(t), math.sin(t)
    pts[i + 1] = {cx + a * sgn(c) * math.abs(c) ^ (2 / round_n), b * sgn(s) * math.abs(s) ^ (2 / round_n)}
  end
  if off and off ~= 0 then
    local out = {}
    for i = 1, N do
      local p, q = pts[(i - 2) % N + 1], pts[i % N + 1]
      local dx, dy = q[1] - p[1], q[2] - p[2]
      local l = math.sqrt(dx * dx + dy * dy)
      out[i] = {pts[i][1] + off * dy / l, pts[i][2] - off * dx / l}
    end
    pts = out
  end
  memo[key] = pts
  return pts
end

-- point inside the outline grown by `off` (close enough for placing pavers and slats)
local function within(a, b, cx, off, x, y)
  return math.abs((x - cx) / (a + off)) ^ round_n + math.abs(y / (b + off)) ^ round_n < 1
end
local function half_y(a, b, off, x)
  local u = 1 - math.abs(x / (a + off)) ^ round_n
  return u > 0 and (b + off) * u ^ (1 / round_n) or 0
end

-- equal chords along a closed polyline: the facade stations
local smemo = setmetatable({}, {__mode = "k"})
local function stations(dense, step)
  smemo[dense] = smemo[dense] or {}
  if smemo[dense][step] then return smemo[dense][step] end
  local acc, total = {0}, 0
  local n = #dense
  for i = 1, n do
    local p, q = dense[i], dense[i % n + 1]
    total = total + math.sqrt((q[1] - p[1]) ^ 2 + (q[2] - p[2]) ^ 2)
    acc[i + 1] = total
  end
  local count = math.floor(total / step + 0.5)
  local out, j = {}, 1
  for k = 0, count - 1 do
    local s = total * k / count
    while acc[j + 1] < s do j = j + 1 end
    local p, q = dense[j], dense[j % n + 1]
    local u = (s - acc[j]) / (acc[j + 1] - acc[j])
    out[k + 1] = {p[1] + (q[1] - p[1]) * u, p[2] + (q[2] - p[2]) * u}
  end
  smemo[dense][step] = out
  return out
end

-- outward normal and roll of a vertical profile at station i (profile +y points out)
local frames = setmetatable({}, {__mode = "k"})
local function frame_at(st, i)
  local f = frames[st]
  if not f then
    f = {}; frames[st] = f
    for j = 1, #st do
      local p, q = st[(j - 2) % #st + 1], st[j % #st + 1]
      local dx, dy = q[1] - p[1], q[2] - p[2]
      local l = math.sqrt(dx * dx + dy * dy)
      f[j] = {dy / l, -dx / l, math.atan(-dx / l, dy / l) - math.pi / 2}
    end
  end
  return f[i][1], f[i][2], f[i][3]
end

-- a band of width w and height h centred on the outline: two half rings extruded upwards
local bands = setmetatable({}, {__mode = "k"})
local function band(st, w)
  bands[st] = bands[st] or {}
  if bands[st][w] then return bands[st][w] end
  local n, halves = #st, {}
  local half = math.floor(n / 2)
  for _, r in ipairs{{1, half + 1}, {half + 1, n + 1}} do
    local out, back = {}, {}
    for i = r[1], r[2] do
      local j = (i - 1) % n + 1
      local nx, ny = frame_at(st, j)
      out[#out + 1] = {st[j][1] + nx * w / 2, st[j][2] + ny * w / 2}
      back[#back + 1] = {st[j][1] - nx * w / 2, st[j][2] - ny * w / 2}
    end
    for i = #back, 1, -1 do out[#out + 1] = back[i] end
    halves[#halves + 1] = out
  end
  bands[st][w] = halves
  return halves
end
local function ring(name, st, z, w, h, mat)
  for _, pts in ipairs(band(st, w)) do prism(name, pts, z - h / 2, z + h / 2, mat) end
end

local function plate_ring(name, a, b, cx, off, z, th, mat)
  local st = stations(superellipse(a, b, cx, off), 1.2)
  return slab{outline = st, z = z, thickness = th, material = mat, name = name}
end

local seed = 7
local function rnd() seed = (seed * 16807) % 2147483647; return seed / 2147483647 end

-- the upper floors step back on the east end and leave two terraces
local function footprint(k)
  if k > floors - 2 then return A - 7, B - 1.2, -7 end
  if k > floors - 6 then return A - 3.5, B, -3.5 end
  return A, B, 0
end

-- ---- curtain wall of one storey ----
local fins = {}
local function fin_profile(d)
  fins[d] = fins[d] or profile.polygon{{-0.022, 0.085}, {0.022, 0.085}, {0.016, 0.085 + d * 0.72},
    {0.008, 0.085 + d}, {-0.008, 0.085 + d}, {-0.016, 0.085 + d * 0.72}}
  return fins[d]
end

local function fin_depth_at(i, n)
  local s = (i - 1) / n
  return fin_max * (0.42 + 0.58 * (0.5 + 0.5 * math.cos(4 * math.pi * s + 0.7)) ^ 1.4)
end

-- plan position of glass, mullion and fin at every station, worked out once per outline
local plans = setmetatable({}, {__mode = "k"})
local function bays_of(st)
  if plans[st] then return plans[st] end
  local out, n = {}, #st
  for i = 1, n do
    local p, q = st[i], st[i % n + 1]
    local nx, ny, roll = frame_at(st, i)
    local ex, ey = q[1] - p[1], q[2] - p[2]
    local el = math.sqrt(ex * ex + ey * ey)
    ex, ey = ex / el, ey / el
    out[i] = {x = p[1], y = p[2], ex = ex, ey = ey, roll = roll, fin = fin_profile(fin_depth_at(i, n)),
      gx0 = p[1] + ex * 0.016, gy0 = p[2] + ey * 0.016, gx1 = q[1] - ex * 0.016, gy1 = q[2] - ey * 0.016,
      mx = p[1] + nx * 0.01, my = p[2] + ny * 0.01}
  end
  plans[st] = out
  return out
end

local function storey(k, z, st)
  local n = #st
  local sill, head = z + 0.15, z + FH - 0.8
  local zc, zg = (sill + head) / 2, head - sill - 0.02
  local units = bays_of(st)
  for i = 1, n do
    local u = units[i]
    part("vision unit", extrude(profile.rect(0.03, zg), V(u.gx0, u.gy0, zc), V(u.gx1, u.gy1, zc)), M.glass)
    part("mullion", extrude(profile.rect(0.064, 0.16), V(u.mx, u.my, z + 0.012), V(u.mx, u.my, z + FH - 0.012), u.roll), M.frame)
    part("fin", extrude(u.fin, V(u.x, u.y, z + 0.03), V(u.x, u.y, z + FH - 0.03), u.roll), M.fin)
    if rnd() < 0.2 then
      local drop = 0.5 + math.floor(rnd() * 4) * 0.45
      local p, q, ex, ey = st[i], st[i % n + 1], u.ex, u.ey
      local ix, iy = -ey * 0.14, ex * 0.14
      part("blind", extrude(profile.rect(0.008, drop),
        V(p[1] + ix + ex * 0.06, p[2] + iy + ey * 0.06, head - drop / 2),
        V(q[1] + ix - ex * 0.06, q[2] + iy - ey * 0.06, head - drop / 2)), M.blind)
    end
  end
  ring("spandrel panel", st, z + FH - 0.325, 0.034, 0.95 - 0.02, M.spandrel)
  ring("transom sill", st, sill, 0.11, 0.06, M.frame)
  ring("transom head", st, head, 0.11, 0.06, M.frame)
  ring("stack joint cap", st, z, 0.12, 0.035, M.fin)
end

local function interior(k, z, a, b, cx)
  plate_ring("floor slab", a, b, cx, -0.18, z, 0.26, M.slab)
  plate_ring("raised floor", a, b, cx, -0.1, z + 0.14, 0.035, M.carpet)
  plate_ring("ceiling", a, b, cx, -0.45, z + FH - 0.77, 0.03, M.ceiling)
  for _, off in ipairs{-1.4, -3.9} do
    local st = stations(superellipse(a, b, cx, off), 2.0)
    ring("light cove", st, z + FH - 0.815, 0.11, 0.02, M.led)
  end
end

local function columns(a, b, cx, z0, z1, every, off, r, mat, name)
  local st = stations(superellipse(a, b, cx, off), module_w)
  for i = 4, #st, every do rod(name, V(st[i][1], st[i][2], z0), V(st[i][1], st[i][2], z1), r, mat) end
end

-- ---- terraces ----
local function terrace(k, z, a0, b0, cx0, a1, b1, cx1)
  local low = stations(superellipse(a0, b0, cx0, 0), module_w)
  local function upper(x, y) return within(a1, b1, cx1, 0.4, x, y) end
  -- decking, glass balustrade and planters on the part of the lower roof the upper floors leave
  plate_ring("terrace roof slab", a0, b0, cx0, -0.18, z + 0.135, 0.3, M.slab)
  local rail = stations(superellipse(a0, b0, cx0, -0.25), 1.5)
  for i = 1, #rail do
    local p, q = rail[i], rail[i % #rail + 1]
    if not upper(p[1], p[2]) and not upper(q[1], q[2]) then
      part("balustrade glass", extrude(profile.rect(0.02, 1.0), V(p[1], p[2], z + 0.72), V(q[1], q[2], z + 0.72)), M.glass)
      part("handrail", extrude(profile.rect(0.08, 0.05), V(p[1], p[2], z + 1.25), V(q[1], q[2], z + 1.25)), M.alu)
      rod("baluster post", V(p[1], p[2], z + 0.14), V(p[1], p[2], z + 1.25), 0.025, M.alu)
    end
  end
  local y = -b0
  while y < b0 do
    local x = -a0 + cx0
    while x < a0 + cx0 do
      if within(a0, b0, cx0, -0.6, x + 0.6, y + 0.3) and not (upper(x + 0.6, y + 0.3) or upper(x, y) or upper(x + 1.2, y + 0.6)
          or upper(x, y + 0.6) or upper(x + 1.2, y)) then
        box("terrace paver", x + 0.005, y + 0.005, z + 0.14, x + 1.195, y + 0.595, z + 0.19, M.paver)
      end
      x = x + 1.2
    end
    y = y + 0.6
  end
  local beds = stations(superellipse(a0, b0, cx0, -1.32), 2.4)
  for i = 1, #beds, 2 do
    local p, q = beds[i], beds[i % #beds + 1]
    if not upper(p[1], p[2]) and not upper(q[1], q[2]) then
      part("terrace planter", extrude(profile.rect(0.6, 0.55), V(p[1], p[2], z + 0.465), V(q[1], q[2], z + 0.465)), M.stone)
      part("terrace hedge", extrude(profile.rect(0.48, 0.42), V(p[1], p[2], z + 0.93), V(q[1], q[2], z + 0.93)), M.hedge)
    end
  end
end

-- ---- crown with plant screen ----
local function crown(z, a, b, cx)
  local st = stations(superellipse(a, b, cx, 0), module_w)
  local n = #st
  local H = 6.4
  for i = 1, n do
    local p = st[i]
    local nx, ny, roll = frame_at(st, i)
    part("crown post", extrude(profile.rect(0.064, 0.16), V(p[1] + nx * 0.01, p[2] + ny * 0.01, z + 0.012),
      V(p[1] + nx * 0.01, p[2] + ny * 0.01, z + H - 0.2), roll), M.frame)
    part("crown fin", extrude(fin_profile(fin_depth_at(i, n)), V(p[1], p[2], z + 0.03), V(p[1], p[2], z + H), roll), M.fin)
  end
  ring("crown parapet", st, z + 0.55, 0.1, 1.1, M.spandrel)
  ring("crown coping", st, z + 1.13, 0.22, 0.06, M.fin)
  ring("crown rail", st, z + H - 0.35, 0.12, 0.16, M.frame)
  local lv = stations(superellipse(a, b, cx, -1.6), module_w)
  for i = 0, 17 do ring("plant screen louvre", lv, z + 0.5 + i * 0.27, 0.13, 0.035, M.alu) end
  for i = 1, #lv, 2 do rod("screen post", V(lv[i][1], lv[i][2], z), V(lv[i][1], lv[i][2], z + 5.3), 0.05, M.dsteel) end
  -- air handling units on plinths, with panel joints and fan cowls
  for u = -1, 1 do
    local x = cx + u * 6.2
    box("plant plinth", x - 2.3, -3.9, z, x + 2.3, 3.9, z + 0.25, M.slab)
    for j = 0, 3 do
      box("air handling section", x - 2.1, -3.7 + j * 1.86, z + 0.25, x + 2.1, -3.7 + j * 1.86 + 1.82, z + 3.0, M.alu)
    end
    for j = -1, 1, 2 do
      local c = V(x, j * 1.8, z + 3.0)
      part("fan cowl", extrude(profile.ring(0.7, 0.62), c, c + V(0, 0, 0.5)), M.dsteel)
      rod("fan hub", c, c + V(0, 0, 0.3), 0.16, M.dsteel)
    end
    rod("duct", V(x + 2.6, -3, z + 0.9), V(x + 2.6, 3, z + 0.9), 0.35, M.alu)
  end
end

-- ---- lobby, canopy ----
local function lobby()
  local outer = superellipse(A, B, 0, 0)
  local glass_line = stations(superellipse(A, B, 0, -3.0), 2.4)
  local n = #glass_line
  for i = 1, n do
    local p, q = glass_line[i], glass_line[i % n + 1]
    local nx, ny, roll = frame_at(glass_line, i)
    part("lobby glass", extrude(profile.rect(0.036, 3.55), V(p[1], p[2], 1.83), V(q[1], q[2], 1.83)), M.glass)
    part("lobby glass upper", extrude(profile.rect(0.036, LH - 3.91), V(p[1], p[2], (3.65 + LH - 0.26) / 2), V(q[1], q[2], (3.65 + LH - 0.26) / 2)), M.glass)
    part("lobby mullion", extrude(profile.rect(0.07, 0.26), V(p[1] + nx * 0.05, p[2] + ny * 0.05, 0), V(p[1] + nx * 0.05, p[2] + ny * 0.05, LH - 0.26), roll), M.frame)
  end
  ring("lobby plinth", glass_line, 0.03, 0.14, 0.06, M.dsteel)
  ring("lobby transom", glass_line, 3.63, 0.14, 0.07, M.frame)
  plate_ring("lobby floor", A, B, 0, -3.0, 0.02, 0.06, M.stone)
  plate_ring("lobby ceiling", A, B, 0, -3.05, LH - 0.55, 0.04, M.ceiling)
  ring("soffit edge", stations(superellipse(A, B, 0, -0.1), module_w), LH - 0.34, 0.12, 0.62, M.frame)
  -- timber soffit slats under the overhang
  local x = -A + 0.4
  while x < A - 0.4 do
    local function slat(y0, y1) if y1 - y0 > 0.3 then box("soffit slat", x - 0.05, y0, LH - 0.42, x + 0.05, y1, LH - 0.36, M.timber) end end
    local yo, yi = half_y(A, B, -0.25, x), half_y(A, B, -2.7, x)
    if yi > 0.05 then slat(-yo, -yi); slat(yi, yo) else slat(-yo, yo) end
    x = x + 0.22
  end
  -- oak lining around the core walls, with lift doors, reception desk, lights
  for s = -1, 1, 2 do
    box("lobby core lining", -8, s * 4.475 - 0.025, 0, 8, s * 4.475 + 0.025, LH - 0.55, M.core)
    box("lobby core lining", s * 7.975 - 0.025, -4.45, 0, s * 7.975 + 0.025, 4.45, LH - 0.55, M.core)
  end
  for i = -2, 2 do
    box("lift portal", i * 2.6 - 0.75, -4.56, 0, i * 2.6 + 0.75, -4.5, 2.7, M.dsteel)
    box("lift door", i * 2.6 - 0.6, -4.59, 0.02, i * 2.6 - 0.01, -4.56, 2.45, M.alu)
    box("lift door", i * 2.6 + 0.01, -4.59, 0.02, i * 2.6 + 0.6, -4.56, 2.45, M.alu)
  end
  box("reception desk", -4, -9.2, 0, 4, -8.3, 1.05, M.stone)
  box("reception top", -4.1, -9.35, 1.05, 4.1, -8.2, 1.11, M.timber)
  for i = -6, 6 do
    for j = -1, 1, 2 do
      rod("downlight", V(i * 2.4, j * 8.6, LH - 0.57), V(i * 2.4, j * 8.6, LH - 0.55), 0.14, M.led)
    end
    box("lobby light line", i * 1.4 - 0.04, -10.5, LH - 0.6, i * 1.4 + 0.04, -5.2, LH - 0.58, M.led)
  end
end

local function canopy()
  local x0, x1, y0, y1, z = -8.4, 8.4, -B - 4.2, -B + 2.9, 4.0
  box("canopy fascia front", x0, y0, z, x1, y0 + 0.09, z + 0.36, M.frame)
  box("canopy fascia back", x0, y1 - 0.09, z, x1, y1, z + 0.36, M.frame)
  for i = 0, 6 do
    local x = x0 + i * (x1 - x0) / 6
    box("canopy beam", x - 0.045, y0 + 0.09, z + 0.1, x + 0.045, y1 - 0.09, z + 0.3, M.frame)
  end
  for i = 0, 5 do
    local x = x0 + i * (x1 - x0) / 6
    box("canopy roof panel", x + 0.02, y0 + 0.1, z + 0.3, x + (x1 - x0) / 6 - 0.02, y1 - 0.1, z + 0.33, M.alu)
  end
  local yc, columns = y0 + 0.55, {-7.4, -2.5, 2.5, 7.4}
  for _, y in ipairs{y0 + 0.18, yc, (y0 + y1) / 2, y1 - 0.35} do
    box("canopy rail", x0, y - 0.07, z + 0.06, x1, y + 0.07, z + 0.1, M.frame)
  end
  local x = x0 + 0.12
  while x < x1 - 0.08 do
    local cut = false
    for _, cx in ipairs(columns) do cut = cut or math.abs(x + 0.045 - cx) < 0.14 end
    for _, r in ipairs(cut and {{y0 + 0.11, yc - 0.1}, {yc + 0.1, y1 - 0.11}} or {{y0 + 0.11, y1 - 0.11}}) do
      box("canopy soffit slat", x, r[1], z + 0.02, x + 0.09, r[2], z + 0.06, M.timber)
    end
    x = x + 0.14
  end
  for _, cx in ipairs(columns) do
    local c = V(cx, y0 + 0.55, 0)
    box("canopy base plate", cx - 0.17, y0 + 0.38, 0, cx + 0.17, y0 + 0.72, 0.025, M.steel)
    for sx = -1, 1, 2 do for sy = -1, 1, 2 do
      rod("anchor bolt", V(cx + sx * 0.12, y0 + 0.55 + sy * 0.12, 0.025), V(cx + sx * 0.12, y0 + 0.55 + sy * 0.12, 0.07), 0.016, M.dsteel)
    end end
    part("canopy column", extrude(profile.chs(mm(168), mm(10)), c, c + V(0, 0, z + 0.06)), M.frame)
  end
end

-- ---- plaza ----
local function bench(x, y, along_x)
  local function b(name, u0, v0, z0, u1, v1, z1, mat)
    if along_x then box(name, x + u0, y + v0, z0, x + u1, y + v1, z1, mat)
    else box(name, x + v0, y + u0, z0, x + v1, y + u1, z1, mat) end
  end
  for _, u in ipairs{-1.25, 1.1} do b("bench support", u, -0.27, 0, u + 0.15, 0.27, 0.39, M.stone) end
  for j = 0, 4 do b("bench slat", -1.4, -0.29 + j * 0.12, 0.39, 1.4, -0.29 + j * 0.12 + 0.1, 0.45, M.timber) end
end

local function planter(x0, y0, x1, y1)
  local t = 0.16
  box("planter wall", x0, y0, 0, x1, y0 + t, 0.55, M.stone)
  box("planter wall", x0, y1 - t, 0, x1, y1, 0.55, M.stone)
  box("planter wall", x0, y0 + t, 0, x0 + t, y1 - t, 0.55, M.stone)
  box("planter wall", x1 - t, y0 + t, 0, x1, y1 - t, 0.55, M.stone)
  box("planter soil", x0 + t, y0 + t, 0, x1 - t, y1 - t, 0.48, M.soil)
  -- clipped hedge blocks with narrow gaps
  local x = x0 + t + 0.08
  while x + 0.55 < x1 - t do
    box("hedge", x, y0 + t + 0.07, 0.48, x + 0.55, y1 - t - 0.07, 1.02 + rnd() * 0.1, M.hedge)
    x = x + 0.6
  end
end

local function plaza()
  local X0, X1, Y0, Y1 = -42, 42, -36, 30
  local W, D = 1.8, 0.9
  local row, y = 0, Y0
  while y < Y1 - 0.01 do
    local x = X0 - (row % 2) * W / 2
    while x < X1 - 0.01 do
      local u0, u1 = math.max(x, X0), math.min(x + W, X1)
      if u1 - u0 > 0.1 and not within(A, B, 0, -3.0, (u0 + u1) / 2, y + D / 2) then
        box("paving slab", u0 + 0.006, y + 0.006, -0.06, u1 - 0.006, y + D - 0.006, 0, M.paver)
      end
      x = x + W
    end
    y = y + D
    row = row + 1
  end
  box("paving bed", X0, Y0, -0.45, X1, Y1, -0.06, M.bed)
  for x = -39, 39, 2.0 do
    if math.abs(x) > 9.5 then
      local c = V(x, Y0 + 0.6, 0)
      part("bollard", revolve_axis({{0, 0}, {0.085, 0}, {0.085, 0.86}, {0.07, 0.9}, {0, 0.91}}, c, c + V(0, 0, 1)), M.dsteel)
    end
  end
  planter(-36, -30, -24, -27.6); planter(-19, -30, -11, -27.6)
  planter(11, -30, 19, -27.6); planter(24, -30, 36, -27.6)
  planter(-37, -16, -34.6, 6); planter(34.6, -16, 37, 6)
  bench(-30, -26.6, true); bench(-15, -26.6, true); bench(15, -26.6, true); bench(30, -26.6, true)
  bench(-33.6, -5, false); bench(33.6, -5, false)
end

local function context()
  local PX0, PX1, PY0, PY1 = -46, 46, -44, 34
  local function flat(name, x0, y0, x1, y1, top, mat) box(name, x0, y0, -0.3, x1, y1, top, mat) end
  -- pavement ring of the tower block
  flat("pavement", PX0, PY0, PX1, -36, 0.03, M.paver)
  flat("pavement", PX0, 30, PX1, PY1, 0.03, M.paver)
  flat("pavement", PX0, -36, -42, 30, 0.03, M.paver)
  flat("pavement", 42, -36, PX1, 30, 0.03, M.paver)
  -- carriageway base around it
  flat("street", -900, -420, 900, PY0, 0.02, M.asphalt)
  flat("street", -900, PY1, 900, 1000, 0.02, M.asphalt)
  flat("street", -900, PY0, PX0, PY1, 0.02, M.asphalt)
  flat("street", PX1, PY0, 900, PY1, 0.02, M.asphalt)
  local SX, SY, W = 14, 14, PX1 - PX0
  local D = PY1 - PY0
  for i = -7, 7 do
    for j = -3, 9 do
      local x0, y0 = PX0 + i * (W + SX), PY0 + j * (D + SY)
      local x1, y1 = x0 + W, y0 + D
      -- lane lines in the streets left of and below the block
      if math.abs(i) <= 2 and j <= 2 then
        for x = x0 + 2, x1 - 5, 8 do box("lane line", x, y0 - SY / 2 - 0.1, 0.02, x + 3.5, y0 - SY / 2 + 0.1, 0.035, M.context) end
        for y = y0 + 2, y1 - 5, 8 do box("lane line", x0 - SX / 2 - 0.1, y, 0.02, x0 - SX / 2 + 0.1, y + 3.5, 0.035, M.context) end
      end
      if i ~= 0 or j ~= 0 then
        flat("pavement", x0, y0, x1, y1, 0.09, M.paver)
        local near = math.abs(i) <= 2 and j >= -2 and j <= 2
        local nx = near and 2 or 1
        for n = 0, nx - 1 do
          for m = 0, 1 do
            local bw, bd = (W - 8) / nx - 4, (D - 8) / 2 - 4
            local bx, by = x0 + 6 + n * (bw + 4), y0 + 6 + m * (bd + 4)
            local nf
            if j < 0 and i <= 0 then nf = 2
            elseif j < 0 then nf = 2 + math.floor(rnd() * 3)
            else nf = 4 + math.floor(rnd() * 8) end
            local tone = ({M.context, M.context2, M.context3})[1 + math.floor(rnd() * 3)]
            if near then
              local top = 0.09 + nf * 3.6
              for k = 0, nf - 1 do
                local z = 0.09 + k * 3.6
                shell("context glazing", bx + 0.35, by + 0.35, z, bx + bw - 0.35, by + bd - 0.35, z + 2.3, 0.06, M.cglass)
                box("context storey band", bx, by, z + 2.3, bx + bw, by + bd, z + 3.6, tone)
              end
              -- piers turn the bands into windows
              local px, py = math.floor(bw / 3.6), math.floor(bd / 3.6)
              for q = 0, px do
                local x = bx + q * (bw - 0.5) / px
                box("context pier", x, by - 0.05, 0.09, x + 0.5, by + 0.3, top, tone)
                box("context pier", x, by + bd - 0.3, 0.09, x + 0.5, by + bd + 0.05, top, tone)
              end
              for q = 1, py - 1 do
                local y = by + q * (bd - 0.5) / py
                box("context pier", bx - 0.05, y, 0.09, bx + 0.3, y + 0.5, top, tone)
                box("context pier", bx + bw - 0.3, y, 0.09, bx + bw + 0.05, y + 0.5, top, tone)
              end
              box("context attic", bx + 0.6, by + 0.6, top, bx + bw - 0.6, by + bd - 0.6, top + 0.9, tone)
              box("context plant room", bx + bw * 0.25, by + bd * 0.3, top + 0.9, bx + bw * 0.6, by + bd * 0.7, top + 3.2, M.context)
              for q = 0, 2 do
                local x = bx + bw * 0.65 + q * 1.6
                if x + 1.2 < bx + bw - 1 then box("context roof unit", x, by + bd * 0.3, top + 0.9, x + 1.2, by + bd * 0.55, top + 1.9, M.context3) end
              end
            else
              local top = 0.09 + nf * 3.4
              shell("context walls", bx, by, 0.09, bx + bw, by + bd, top - 0.3, 0.3, tone)
              box("context roof", bx, by, top - 0.3, bx + bw, by + bd, top, tone)
            end
          end
        end
      end
    end
  end
end

-- floors in use: a warm ceiling band and desks with chairs along the glass
local function occupied()
  for _, k in ipairs{2, 3, 6, 11, 12, 17, 21, 24} do
    if k <= floors then
      local z, a, b, cx = LH + (k - 1) * FH, footprint(k)
      plate_ring("lit ceiling", a - 0.25, b - 0.25, cx, -2.6, z + FH - 0.8, 0.012, M.lit)
      local st = stations(superellipse(a, b, cx, -1.3), 3.0)
      for i = 1, #st do
        if rnd() < 0.7 then
          local nx, ny, roll = frame_at(st, i)
          local x, y, f = st[i][1], st[i][2], z + 0.14
          local function at(out, up) return V(x + nx * out, y + ny * out, f + up) end
          part("desk top", extrude(profile.rect(0.75, 0.04), at(0, 0.72), at(0, 0.72) + V(-ny * 1.5, nx * 1.5, 0)), M.wood)
          part("desk screen", extrude(profile.rect(0.03, 0.36), at(0.12, 0.92), at(0.12, 0.92) + V(-ny * 0.55, nx * 0.55, 0)), M.dsteel)
          rod("desk leg", at(0, 0), at(0, 0.7), 0.035, M.alu)
          rod("chair stem", at(-0.65, 0), at(-0.65, 0.45), 0.03, M.dsteel)
          rod("chair seat", at(-0.65, 0.45), at(-0.65, 0.52), 0.25, M.dsteel)
          part("chair back", extrude(profile.rect(0.06, 0.45), at(-0.87, 0.74) - V(-ny * 0.22, nx * 0.22, 0),
            at(-0.87, 0.74) + V(-ny * 0.22, nx * 0.22, 0)), M.dsteel)
        end
      end
    end
  end
end

local function site()
  occupied()
  plaza()
  context()
  lobby()
  canopy()
end

local function tower()
  local top = LH + floors * FH
  for k = 1, floors do
    local z = LH + (k - 1) * FH
    local a, b, cx = footprint(k)
    storey(k, z, stations(superellipse(a, b, cx, 0), module_w))
    interior(k, z, a, b, cx)
    if k > 1 then
      local a0, b0, cx0 = footprint(k - 1)
      if a0 ~= a then terrace(k, z, a0, b0, cx0, a, b, cx) end
    end
  end
  local a, b, cx = footprint(floors)
  plate_ring("roof slab", a, b, cx, -0.16, top, 0.3, M.slab)
  crown(top, a, b, cx)
  -- the core stands on the ground and rises through every floor; the plant enclosure stands on the roof
  for s = -1, 1, 2 do
    box("core wall", -7.95, s * 4.3 - 0.15, 0, 7.95, s * 4.3 + 0.15, top - 0.3, M.core)
    box("core wall", s * 7.8 - 0.15, -4.15, 0, s * 7.8 + 0.15, 4.15, top - 0.3, M.core)
    box("plant enclosure", cx - 7.5, s * 4.5 - 0.15, top, cx + 7.5, s * 4.5 + 0.15, top + 3.4, M.core)
    box("plant enclosure", cx + s * 7.5 - 0.15, -4.35, top, cx + s * 7.5 + 0.15, 4.35, top + 3.4, M.core)
  end
  -- columns follow the outline: lobby, then one lift up to each terrace and one to the roof
  local low = stations(superellipse(A, B, 0, -0.9), module_w)
  for i = 4, #low, 6 do
    local c = V(low[i][1], low[i][2], 0)
    part("column shoe", revolve_axis({{0, 0}, {0.44, 0}, {0.44, 0.04}, {0.34, 0.09}, {0, 0.09}}, c, c + V(0, 0, 1)), M.dsteel)
    rod("lobby column", c, c + V(0, 0, LH - 0.26), 0.32, M.stone)
  end
  local k0 = 1
  for k = 2, floors + 1 do
    local p, q, r = footprint(k0)
    if k > floors or footprint(k) ~= p then
      columns(p, q, r, LH + (k0 - 1) * FH, LH + (k - 1) * FH - 0.3, 6, -0.9, 0.3, M.slab, "perimeter column")
      k0 = k
    end
  end
end

-- ---- the curtain wall node: every part of the joint at its real section ----
-- x runs along the facade, y outwards, z up; the section plane is x = X1
local function node_kit(X0, X1, ZB, ZT)
  local K = {}
  local mm = 0.001
  local function pts(list, mirror)
    local o = {}
    for i, p in ipairs(list) do o[i] = {mirror and -p[1] * mm or p[1] * mm, p[2] * mm} end
    return o
  end
  -- vertical extrusion: outline in mm as {x, y}
  -- cover: predefined type of a part that only covers the frame, so that it is not taken for a member
  local function opts(mat, cover) return cover and {material = mat, ifc = "IfcCovering", predefined = cover} or mat end
  function K.vert(name, list, mat, s, z0, z1, cover)
    return part(name, extrude(profile.polygon(pts(list, (s or 1) < 0)), V(0, 0, z0 or ZB), V(0, 0, z1 or ZT)), opts(mat, cover))
  end
  -- extrusion along the facade: outline in mm as {y, z}, z measured from zc
  function K.horiz(name, list, mat, zc, x0, x1, cover)
    return part(name, extrude(profile.polygon(pts(list)), V(x0, 0, zc or 0), V(x1, 0, zc or 0)), opts(mat, cover))
  end
  function K.rect(u0, v0, u1, v1) return {{u0, v0}, {u1, v0}, {u1, v1}, {u0, v1}} end
  -- screw port: a slotted tube, opening toward angle a (degrees), run into the walls beside it
  function K.port(cu, cv, a)
    local o, n = {}, 14
    for i = 0, n do
      local t = math.rad(a + 35 + 290 * i / n)
      o[#o + 1] = {cu + 5.5 * math.cos(t), cv + 5.5 * math.sin(t)}
    end
    for i = n, 0, -1 do
      local t = math.rad(a + 35 + 290 * i / n)
      o[#o + 1] = {cu + 3 * math.cos(t), cv + 3 * math.sin(t)}
    end
    return o
  end
  return K
end

local function mullion_parts(K, ZB, ZT, o)
  local R = K.rect
  for s = -1, 1, 2 do
    local function v(name, list, mat, z0, z1, cover) return K.vert(name, list, mat, s, z0, z1, cover) end
    -- inner half: two chambers, screw ports, a claw groove for each thermal strip
    v("mullion half, outer web", {{4, 60}, {38, 60}, {38, 63}, {7, 63}, {7, 187}, {38, 187}, {38, 190}, {4, 190}}, M.alu)
    v("mullion half, side wall", R(35, 63, 38, 187), M.alu)
    v("mullion half, chamber web", R(7, 118, 35, 121), M.alu)
    v("screw port", K.port(29.7, 68.3, 225), M.alu)
    v("screw port", K.port(12.3, 112.7, 45), M.alu)
    v("screw port", K.port(29.7, 181.7, 135), M.alu)
    v("stiffener nib", R(7, 90, 10, 94), M.alu)
    v("stiffener nib", R(32, 150, 35, 154), M.alu)
    -- wedge seals and bulbs across the 8 mm joint between the two halves
    for _, y in ipairs{68, 104, 170} do
      v("mullion seal", {{4, y}, {2.5, y + 1}, {0, y}, {0, y + 9}, {2.5, y + 8}, {4, y + 9}}, M.rubber)
    end
    for _, x in ipairs{8, 28} do
      local w = x == 28 and 10 or 9.5            -- the outer claw meets the transom end
      -- polyamide strip with dovetail heads rolled into the aluminium
      v("thermal break strip", {{x, 190}, {x + 7, 190}, {x + 5, 193}, {x + 5, 209}, {x + 7, 212}, {x, 212}, {x + 2, 209}, {x + 2, 193}}, M.pa)
      v("rolled claw", {{x - 2.5, 190}, {x, 190}, {x + 2, 193}, {x - 2.5, 193}}, M.alu)
      v("rolled claw", {{x + 7, 190}, {x + w, 190}, {x + w, 193}, {x + 5, 193}}, M.alu)
      v("rolled claw", {{x - 2.5, 209}, {x + 2, 209}, {x, 212}, {x - 2.5, 212}}, M.alu)
      v("rolled claw", {{x + 5, 209}, {x + w, 209}, {x + w, 212}, {x + 7, 212}}, M.alu)
    end
    v("insulating foam", R(17.5, 193, 26, 209), M.foam)
    v("glazing nose", R(5.5, 212, 40, 217), M.alu)
    v("screw channel wall", R(17, 205, 19.5, 212), M.alu)
    v("screw channel wall", R(24, 205, 27, 212), M.alu)
    -- glazing gaskets with a foot and two sealing lips
    v("inner gasket", {{27, 217}, {39, 217}, {39, 218.5}, {37, 219}, {38, 221}, {34, 220}, {32, 220}, {28, 221}, {29, 219}, {27, 218.5}}, M.rubber)
    v("outer gasket", {{27, 261}, {39, 261}, {39, 259.5}, {37, 258}, {38, 255}, {34, 257}, {32, 257}, {28, 255}, {29, 258}, {27, 259.5}}, M.rubber)
    -- pressure plate with drainage groove, then the snap-on cover cap
    v("pressure plate", {{6, 261}, {42, 261}, {42, 268}, {26, 268}, {25, 265}, {19, 265}, {18, 268}, {6, 268}}, M.alu, ZB, o.plate_top)
    v("interlock gasket", {{0, 247}, {6, 246}, {9, 250}, {6, 251}, {4, 249}, {4, 259}, {0, 259}}, M.rubber)
    local capz = (s > 0 and o.cap_top) or ZT
    v("cover cap", {{5, 268}, {8, 268}, {8, 287}, {37, 287}, {37, 268}, {40, 268}, {40, 290}, {5, 290}}, M.frame, ZB, capz, "CLADDING")
    v("cap snap hook", {{8, 275}, {12, 275}, {10, 278}, {8, 278}}, M.frame, ZB, capz)
    v("cap snap hook", {{37, 275}, {33, 275}, {35, 278}, {37, 278}}, M.frame, ZB, capz)
    for _, z in ipairs(o.screws) do
      local x = s * 0.0215
      rod("pressure plate screw", V(x, 0.196, z), V(x, 0.268, z), 0.0027, M.stainless)
      rod("sealing washer", V(x, 0.268, z), V(x, 0.273, z), 0.0068, M.rubber)
      part("screw head", extrude(profile.ring(0.0056, 0.0022), V(x, 0.273, z), V(x, 0.278, z)), M.stainless)
    end
  end
end

-- edge of an insulating unit at height z (glass edge), d = +1 when the unit is above it
local function unit_edge(K, z, d, x0, x1)
  local function h(name, y0, a, y1, b, mat)
    local p, q = z + d * a * 0.001, z + d * b * 0.001
    K.horiz(name, K.rect(y0, math.min(p, q) * 1000, y1, math.max(p, q) * 1000), mat, 0, x0, x1)
  end
  h("secondary sealant", 229, 0, 245, 6, M.sealant)
  h("primary butyl seal", 229, 6, 230.5, 15, M.butyl)
  h("primary butyl seal", 243.5, 6, 245, 15, M.butyl)
  h("spacer bar", 230.5, 6, 243.5, 7.2, M.spacer)
  h("spacer bar", 230.5, 7.2, 231.7, 14, M.spacer)
  h("spacer bar", 242.3, 7.2, 243.5, 14, M.spacer)
  h("spacer bar", 230.5, 14, 236, 15.2, M.spacer)
  h("spacer bar", 238, 14, 243.5, 15.2, M.spacer)
  h("desiccant", 231.7, 7.2, 242.3, 12.5, M.desiccant)
end

local function glass_unit(K, x0, x1, z0, z1, low, high)
  local function pane(name, y0, y1, mat) K.horiz(name, K.rect(y0, z0 * 1000, y1, z1 * 1000), mat, 0, x0, x1 - 0.005) end
  pane("inner pane 8 mm", 221, 229, M.glass)
  pane("outer pane 10 mm", 245, 255, M.glass)
  -- the ground edge of each pane reads as a darker green line
  for _, y in ipairs{{221, 229}, {245, 255}} do
    K.horiz("glass edge", K.rect(y[1], z0 * 1000, y[2], z1 * 1000), M.gedge, 0, x1 - 0.005, x1)
  end
  if low then unit_edge(K, z0, 1, x0, x1) end
  if high then unit_edge(K, z1, -1, x0, x1) end
end

local function joint()
  local X0, X1 = -0.62, 0.3
  local ZB, ZT = -1.45, 0.95
  local sill, head = 0.17, -0.78
  local K = node_kit(X0, X1, ZB, ZT)
  local R = K.rect
  local up, out = V(0, 0, 1), V(0, 1, 0)
  local function bar(name, x0, x1, y0, y1, z0, z1, mat)
    return part(name, extrude(profile.rect(y1 - y0, z1 - z0), V(x0, (y0 + y1) / 2, (z0 + z1) / 2), V(x1, (y0 + y1) / 2, (z0 + z1) / 2)), mat)
  end
  local function hex(name, c, axis, af, th, mat)
    local p = {}
    for i = 0, 5 do p[i + 1] = {af / math.sqrt(3) * math.cos(i * math.pi / 3), af / math.sqrt(3) * math.sin(i * math.pi / 3)} end
    part(name, extrude(profile.polygon(p), c, c + axis * th), mat)
  end
  local function washer(c, axis, ro, ri, th, mat)
    part("washer", extrude(profile.ring(ro, ri), c, c + axis * th), mat or M.stainless)
  end

  mullion_parts(K, ZB, ZT, {screws = {-1.2, -0.9, -0.45, -0.15, 0.45, 0.75}})

  -- transoms: chambered box, thermal strips, gaskets, pressure plate, screws, cap
  local function transom(x0, x1, zc)
    local function h(name, list, mat, cover) K.horiz(name, list, mat, zc, x0, x1, cover) end
    h("transom back wall", R(85, -32, 88, 32), M.alu)
    h("transom flange", {{88, -32}, {190, -32}, {190, -29}, {88, -29}}, M.alu)
    h("transom flange", {{88, 29}, {190, 29}, {190, 32}, {88, 32}}, M.alu)
    h("transom front wall", R(187, -29, 190, 29), M.alu)
    h("transom web", R(136, -29, 139, 29), M.alu)
    h("screw port", K.port(93.3, -23.7, 45), M.alu)
    h("screw port", K.port(93.3, 23.7, -45), M.alu)
    h("screw port", K.port(144.3, -23.7, 45), M.alu)
    h("screw port", K.port(181.7, 23.7, 225), M.alu)
    for _, v in ipairs{-15, 8} do
      h("thermal break strip", {{190, v}, {193, v + 2}, {209, v + 2}, {212, v}, {212, v + 7}, {209, v + 5}, {193, v + 5}, {190, v + 7}}, M.pa)
      h("rolled claw", {{190, v - 2.5}, {193, v - 2.5}, {193, v + 2}, {190, v}}, M.alu)
      h("rolled claw", {{190, v + 7}, {193, v + 5}, {193, v + 9.5}, {190, v + 9.5}}, M.alu)
      h("rolled claw", {{209, v - 2.5}, {212, v - 2.5}, {212, v}, {209, v + 2}}, M.alu)
      h("rolled claw", {{209, v + 5}, {212, v + 7}, {212, v + 9.5}, {209, v + 9.5}}, M.alu)
    end
    h("insulating foam", R(193, -7.5, 209, 7.5), M.foam)
    h("glazing nose", R(212, -18, 217, 18), M.alu)
    h("screw channel wall", R(205, -5.5, 212, -2.6), M.alu)
    h("screw channel wall", R(205, 2.6, 212, 5.5), M.alu)
    for _, s in ipairs{-1, 1} do
      local function m(list) local o = {}; for i, p in ipairs(list) do o[i] = {p[1], p[2] * s} end return o end
      h("inner gasket", m{{217, 15}, {217, 27}, {218.5, 27}, {219, 25}, {221, 26}, {220, 22}, {220, 20}, {221, 16}, {219, 17}, {218.5, 15}}, M.rubber)
      h("outer gasket", m{{261, 15}, {261, 27}, {259.5, 27}, {258, 25}, {255, 26}, {257, 22}, {257, 20}, {255, 16}, {258, 17}, {259.5, 15}}, M.rubber)
    end
    h("pressure plate", {{261, -28}, {268, -28}, {268, -6}, {265, -5}, {265, 5}, {268, 6}, {268, 28}, {261, 28}}, M.alu)
    h("cover cap", {{268, -27}, {290, -27}, {290, 27}, {268, 27}, {268, 24}, {287, 24}, {287, -24}, {268, -24}}, M.frame, "CLADDING")
    h("cap snap hook", {{275, -24}, {275, -20}, {278, -22}, {278, -24}}, M.frame)
    h("cap snap hook", {{275, 24}, {275, 20}, {278, 22}, {278, 24}}, M.frame)
    for _, x in ipairs{x0 + 0.07, x1 - 0.022} do
      rod("pressure plate screw", V(x, 0.196, zc), V(x, 0.265, zc), 0.0027, M.stainless)
      rod("sealing washer", V(x, 0.265, zc), V(x, 0.27, zc), 0.0068, M.rubber)
      part("screw head", extrude(profile.ring(0.0056, 0.0022), V(x, 0.27, zc), V(x, 0.275, zc)), M.stainless)
    end
  end

  for _, r in ipairs{{X0, -0.038}, {0.038, X1}} do
    local x0, x1 = r[1], r[2]
    local g0, g1 = x0 == X0 and X0 or 0.022, x1 == X1 and X1 or -0.022
    for _, zc in ipairs{sill, head} do
      transom(x0, x1, zc)
      -- glass support bridge and setting block under the unit above
      local b0, b1 = g1 - 0.16, g1
      if x1 == X1 then b0, b1 = X1 - 0.11, X1 end
      K.horiz("glass support bridge", {{217, 2}, {256, 2}, {256, 6}, {217, 6}}, M.stainless, zc, b0, b1)
      K.horiz("setting block", R(220, 6, 256, 12), M.block, zc, b0, b1)
    end
    glass_unit(K, g0, g1, sill + 0.012, ZT, true, false)
    glass_unit(K, g0, g1, ZB, head - 0.012, false, true)
    -- spandrel: enamelled toughened unit, ventilated cavity, insulated back pan
    local a, b = head + 0.012, sill - 0.012
    K.horiz("spandrel pane, enamelled", R(245, a * 1000, 255, b * 1000), M.spandrel, 0, g0, g1 - 0.005)
    K.horiz("spandrel pane edge", R(245, a * 1000, 255, b * 1000), M.gedge, 0, g1 - 0.005, g1)
    K.horiz("spandrel edge spacer", R(221, a * 1000, 245, a * 1000 + 14), M.sealant, 0, g0, g1)
    K.horiz("spandrel edge spacer", R(221, b * 1000 - 14, 245, b * 1000), M.sealant, 0, g0, g1)
    -- back pan: one folded tray screwed to the transoms
    local p, q = (head + 0.033) * 1000, (sill - 0.033) * 1000
    K.horiz("steel back pan 2 mm", {{120, p}, {205, p}, {205, p + 3}, {123, p + 3}, {123, q - 3}, {205, q - 3}, {205, q}, {120, q}}, M.steel, 0, x0, x1)
    K.horiz("mineral wool 80 mm", R(123, p + 3, 203, q - 3), M.wool, 0, x0, x1)
    K.horiz("foil facing", R(203, p + 3, 205, q - 3), M.foil, 0, x0, x1)
    for _, z in ipairs{head + 0.22, sill - 0.22} do
      for _, x in ipairs{x0 + 0.1, x1 - 0.06} do
        rod("insulation pin", V(x, 0.123, z), V(x, 0.206, z), 0.002, M.stainless)
        rod("pin washer", V(x, 0.205, z), V(x, 0.21, z), 0.018, M.stainless)
      end
    end
    for _, z in ipairs{p * 0.001 + 0.02, q * 0.001 - 0.03} do
      rod("back pan screw", V(x1 - 0.05, 0.113, z), V(x1 - 0.05, 0.12, z), 0.006, M.stainless)
    end
    -- vapour control membrane lapped from the transom onto the back pan
    K.horiz("EPDM membrane", {{85, sill * 1000 - 32}, {83.5, sill * 1000 - 32}, {83.5, sill * 1000 - 52}, {120, q - 12}, {120, q - 10}, {85, sill * 1000 - 50}}, M.rubber, 0, x0, x1, "MEMBRANE")
  end

  -- reinforced concrete slab; the bars and links are drawn on the section face
  local XS = X1 - 0.012
  local function slab_piece(y0, y1, z0, z1) bar("concrete slab", X0, XS, y0, y1, z0, z1, M.slab) end
  slab_piece(-1.05, -0.148, -0.25, 0); slab_piece(-0.092, 0, -0.25, 0); slab_piece(-0.148, -0.092, -0.25, -0.036)
  for _, y in ipairs{-0.94, -0.74, -0.54, -0.34, -0.17, -0.04} do
    for _, z in ipairs{-0.209, -0.056} do rod("reinforcing bar", V(X0, y, z), V(XS + 0.005, y, z), 0.008, M.rebar) end
  end
  bar("distribution bar", XS, XS + 0.005, -1.03, -0.022, -0.048, -0.041, M.rebar)
  bar("distribution bar", XS, XS + 0.005, -1.03, -0.022, -0.224, -0.217, M.rebar)
  for _, y in ipairs{-0.64, -0.24, -0.026} do bar("shear link", XS, XS + 0.005, y, y + 0.006, -0.217, -0.048, M.rebar) end
  -- cast-in anchor channel 56 x 36 with foam-free throat and two welded anchors
  local function ch(list) K.horiz("anchor channel", list, M.galv, 0, X0, X1) end
  ch{{-148, -36}, {-92, -36}, {-92, 1}, {-107, 1}, {-107, -4}, {-96, -4}, {-96, -31}, {-144, -31}, {-144, -4}, {-133, -4}, {-133, 1}, {-148, 1}}
  for _, x in ipairs{-0.4, 0.14} do
    rod("channel anchor", V(x, -0.12, -0.036), V(x, -0.12, -0.132), 0.007, M.galv)
    rod("anchor head", V(x, -0.12, -0.132), V(x, -0.12, -0.144), 0.017, M.galv)
  end
  K.horiz("anchor in section", {{-127, -36}, {-113, -36}, {-113, -132}, {-103, -132}, {-103, -144}, {-137, -144}, {-137, -132}, {-127, -132}}, M.galv, 0, XS, XS + 0.005)

  -- bracket: slotted base plate on the channel, gussets, slotted hanger, mullion bolts
  local function stadium(cx, y0, y1, r)
    local o = {}
    for i = 0, 8 do local t = math.rad(180 + 180 * i / 8); o[#o + 1] = V(cx + r * math.cos(t), y0 + r * math.sin(t), 0) end
    for i = 0, 8 do local t = math.rad(180 * i / 8); o[#o + 1] = V(cx + r * math.cos(t), y1 + r * math.sin(t), 0) end
    return o
  end
  slab{outline = {V(-0.14, -0.2, 0), V(0.14, -0.2, 0), V(0.14, 0.045, 0), V(-0.14, 0.045, 0)},
    holes = {stadium(-0.085, -0.15, -0.085, 0.0095), stadium(0.085, -0.15, -0.085, 0.0095)},
    z = 0.015, thickness = 0.014, material = M.bracket, name = "bracket base plate, slotted"}
  for _, x in ipairs{-0.135, 0.123} do
    part("bracket gusset", extrude(profile.polygon{{-0.06, 0}, {0.045, 0}, {0.045, 0.1}, {0.022, 0.1}},
      V(x, 0, 0.015), V(x + 0.012, 0, 0.015), math.pi), M.bracket)
  end
  -- hanger plate with two horizontal slots on each side of the mullion centre
  local function hb(x0, x1, z0, z1) box("bracket hanger, slotted", x0, 0.045, z0, x1, 0.058, z1, M.bracket) end
  hb(-0.14, 0.14, -0.012, 0.022); hb(-0.14, 0.14, 0.04, 0.074); hb(-0.14, 0.14, 0.092, 0.118)
  for _, z in ipairs{0.022, 0.074} do
    hb(-0.14, -0.078, z, z + 0.018); hb(-0.028, 0.028, z, z + 0.018); hb(0.078, 0.14, z, z + 0.018)
  end
  for _, x in ipairs{-0.085, 0.085} do
    local y = -0.108
    box("T-head bolt", x - 0.022, y - 0.009, -0.014, x + 0.022, y + 0.009, -0.004, M.dsteel)
    rod("T bolt M16", V(x, y, -0.008), V(x, y, 0.064), 0.008, M.stainless)
    box("serrated plate washer", x - 0.024, y - 0.022, 0.015, x + 0.024, y + 0.022, 0.021, M.stainless)
    for i = 0, 6 do rod("serration", V(x - 0.02 + i * 0.0066, y - 0.02, 0.021), V(x - 0.02 + i * 0.0066, y + 0.02, 0.021), 0.0017, M.dsteel) end
    washer(V(x, y, 0.0227), up, 0.017, 0.008, 0.005)
    hex("nut M16", V(x, y, 0.0277), up, 0.026, 0.014, M.dsteel)
  end
  for _, x in ipairs{-0.053, 0.053} do
    for _, z in ipairs{0.031, 0.083} do
      box("square washer", x - 0.016, 0.039, z - 0.013, x + 0.016, 0.045, z + 0.013, M.stainless)
      hex("mullion bolt M12", V(x, 0.03, z), out, 0.019, 0.009, M.dsteel)
      rod("mullion bolt M12", V(x, 0.045, z), V(x, 0.064, z), 0.006, M.stainless)
    end
  end

  -- fire stop: compressed mineral wool on a tray, intumescent coat, smoke seal
  K.horiz("fire stop tray", {{0, -210}, {118, -210}, {118, -198}, {115.5, -198}, {115.5, -207.5}, {2.5, -207.5}, {2.5, -140}, {0, -140}}, M.galv, 0, X0, X1)
  bar("fire stop mineral wool", X0, X1, 0.0025, 0.1155, -0.2075, -0.052, M.wool)
  bar("intumescent coating", X0, X1, 0.0025, 0.1155, -0.052, -0.046, M.red)
  K.horiz("smoke seal", {{0, -46}, {16, -46}, {0, -32}}, M.red, 0, X0, X1)
  for _, x in ipairs{-0.45, -0.15, 0.15} do rod("tray fixing", V(x, 0.0025, -0.17), V(x, 0.008, -0.17), 0.007, M.stainless) end

  -- raised floor: pedestals, calcium sulphate panels, stone tiles
  for y = -0.99, -0.2, 0.36 do
    for _, x in ipairs{-0.45, -0.12, 0.2} do
      box("pedestal base plate", x - 0.05, y - 0.05, 0.001, x + 0.05, y + 0.05, 0.006, M.galv)
      rod("pedestal tube", V(x, y, 0.006), V(x, y, 0.056), 0.014, M.galv)
      hex("levelling nut", V(x, y, 0.056), up, 0.034, 0.008, M.dsteel)
      rod("threaded stud", V(x, y, 0.064), V(x, y, 0.1), 0.008, M.galv)
      for i = 0, 2 do rod("thread", V(x, y, 0.069 + i * 0.01), V(x, y, 0.075 + i * 0.01), 0.0095, M.galv) end
      box("pedestal head", x - 0.045, y - 0.045, 0.1, x + 0.045, y + 0.045, 0.106, M.galv)
      box("head gasket", x - 0.04, y - 0.04, 0.106, x + 0.04, y + 0.04, 0.111, M.rubber)
    end
  end
  for i = 0, 2 do
    local y = -1.05 + i * 0.36
    local y1 = math.min(y + 0.358, 0.0)
    bar("floor panel, calcium sulphate", X0, X1, y, y1, 0.111, 0.14, M.screed)
    bar("panel underside sheet", X0, X1, y, y1, 0.106, 0.111, M.galv)
    bar("stone tile 12 mm", X0, X1, y, y1, 0.14, 0.152, M.stone)
  end
  bar("perimeter strip", X0, X1, 0.002, 0.03, 0.14, 0.152, M.rubber)
  bar("sill closer angle", X0, X1, 0.03, 0.085, 0.149, 0.152, M.alu)

  -- suspended ceiling: nonius hangers, carrier channels, two boards, shadow gap
  local cz = head - 0.02
  for _, y in ipairs{-0.9, -0.55, -0.22} do
    for _, x in ipairs{-0.36, 0.2} do
      box("hanger anchor", x - 0.012, y - 0.012, -0.256, x + 0.012, y + 0.012, -0.25, M.galv)
      rod("threaded hanger", V(x, y, cz + 0.07), V(x, y, -0.256), 0.0035, M.galv)
      box("hanger clip", x - 0.004, y - 0.024, cz + 0.045, x + 0.004, y + 0.024, cz + 0.07, M.galv)
    end
    K.horiz("carrier channel", {{y * 1000 - 25, 45}, {y * 1000 - 25, 18}, {y * 1000 + 25, 18}, {y * 1000 + 25, 45}, {y * 1000 + 23, 45}, {y * 1000 + 23, 20}, {y * 1000 - 23, 20}, {y * 1000 - 23, 45}}, M.galv, cz, X0, X1)
  end
  for _, x in ipairs{-0.5, -0.1, X1 - 0.03} do bar("furring channel", x, x + 0.03, -1.05, -0.09, cz + 0.001, cz + 0.018, M.galv) end
  bar("gypsum board 12.5 mm", X0, X1, -1.05, -0.09, cz - 0.0125, cz + 0.001, M.gypsum)
  bar("gypsum board 12.5 mm", X0, X1, -1.05, -0.09, cz - 0.025, cz - 0.0125, M.ceiling)
  K.horiz("shadow gap trim", {{-90, -25}, {-78, -25}, {-78, -22}, {-87, -22}, {-87, 40}, {-90, 40}}, M.alu, cz, X0, X1)

  -- roller blind: cassette, tube, fabric, weighted bar
  local bz = (head - 0.04) * 1000
  K.horiz("blind cassette", {{-70, bz}, {20, bz}, {20, bz - 30}, {17, bz - 30}, {17, bz - 3}, {-67, bz - 3}, {-67, bz - 87}, {20, bz - 87}, {20, bz - 90}, {-70, bz - 90}}, M.alu, 0, X0, X1)
  rod("blind tube", V(X0, -0.024, head - 0.086), V(X1, -0.024, head - 0.086), 0.022, M.galv)
  rod("rolled fabric", V(X0, -0.024, head - 0.086), V(X1 - 0.004, -0.024, head - 0.086), 0.031, M.blind)
  bar("blind fabric", X0, X1, 0.007, 0.009, head - 0.42, head - 0.086, M.blind)
  bar("blind bottom bar", X0, X1, -0.002, 0.018, head - 0.45, head - 0.42, M.alu)

  -- slim anodised fin with two chambers, on two stub brackets over the mullion cap
  local z0, z1 = head - 0.22, sill + 0.34
  local function f(name, list, mat) K.vert(name, list, mat, 1, z0, z1) end
  f("fin wall", {{-12, 310}, {-9.5, 310}, {-5.5, 408}, {-8, 408}}, M.nfin)
  f("fin wall", {{12, 310}, {9.5, 310}, {5.5, 408}, {8, 408}}, M.nfin)
  f("fin back", R(-9.5, 310, 9.5, 313), M.nfin)
  f("fin web", R(-8, 356, 8, 358.5), M.nfin)
  f("fin nose", {{-8, 408}, {8, 408}, {5, 416}, {0, 419}, {-5, 416}}, M.nfin)
  for _, z in ipairs{z0 + 0.1, z1 - 0.1} do
    box("fin stub bracket", -0.006, 0.29, z - 0.03, 0.006, 0.31, z + 0.03, M.stainless)
    box("fin bracket foot", -0.018, 0.29, z - 0.04, 0.018, 0.293, z + 0.04, M.stainless)
    for _, x in ipairs{-0.0125, 0.0125} do hex("fin screw", V(x, 0.293, z), out, 0.009, 0.006, M.dsteel) end
  end
end

-- a showroom sample of the split mullion: one horizontal cut, every chamber seen from above
local function sample()
  local ZB, ZT = 0, 0.11
  local K = node_kit(-0.2, 0.2, ZB, ZT)
  mullion_parts(K, ZB, ZT, {screws = {0.085}, cap_top = 0.055})
  for _, s in ipairs{-1, 1} do
    local x0, x1 = s < 0 and -0.095 or 0.022, s < 0 and -0.022 or 0.095
    local function v(name, y0, y1, mat, a, b) box(name, a or x0, y0, ZB, b or x1, y1, ZT, mat) end
    v("inner pane 8 mm", 0.221, 0.229, M.glass)
    v("outer pane 10 mm", 0.245, 0.255, M.glass)
    -- unit edge inside the glazing rebate
    local function e(name, a, y0, b, y1, mat)
      local p, q = s * (0.022 + a * 0.001), s * (0.022 + b * 0.001)
      box(name, math.min(p, q), y0 * 0.001, ZB, math.max(p, q), y1 * 0.001, ZT, mat)
    end
    e("secondary sealant", 0, 229, 6, 245, M.sealant)
    e("primary butyl seal", 6, 229, 15, 230.5, M.butyl)
    e("primary butyl seal", 6, 243.5, 15, 245, M.butyl)
    e("spacer bar", 6, 230.5, 7.2, 243.5, M.spacer)
    e("spacer bar", 7.2, 230.5, 14, 231.7, M.spacer)
    e("spacer bar", 7.2, 242.3, 14, 243.5, M.spacer)
    e("spacer bar", 14, 230.5, 15.2, 236, M.spacer)
    e("spacer bar", 14, 238, 15.2, 243.5, M.spacer)
    e("desiccant", 7.2, 231.7, 12.5, 242.3, M.desiccant)
  end
end

-- ---- typical floor as BIM elements, for the drawing ----
local function plan()
  local st = stations(superellipse(A, B, 0, 0), module_w)
  local n = #st
  for i = 1, n do
    local p, q = st[i], st[i % n + 1]
    local nx, ny, roll = frame_at(st, i)
    part("vision unit", extrude(profile.rect(0.04, 3.1), V(p[1], p[2], 1.7), V(q[1], q[2], 1.7)), M.glass)
    part("mullion", extrude(profile.rect(0.064, 0.16), V(p[1], p[2], 0), V(p[1], p[2], 3.2), roll), M.frame)
    part("fin", extrude(fin_profile(fin_depth_at(i, n)), V(p[1], p[2], 0), V(p[1], p[2], 3.2), roll), M.fin)
  end
  local col = stations(superellipse(A, B, 0, -1.1), module_w)
  for i = 1, #col, 6 do
    part("column", extrude(profile.circle(0.3), V(col[i][1], col[i][2], 0), V(col[i][1], col[i][2], 3.2)), M.slab)
  end
  local function w(x0, y0, x1, y1) return wall{a = V(x0, y0, 0), b = V(x1, y1, 0), height = 3.2} end
  local s = w(-8, -4.5, 8, -4.5)
  local nn = w(-8, 4.5, 8, 4.5)
  local we = w(-8, -4.5, -8, 4.5)
  local ea = w(8, -4.5, 8, 4.5)
  local mid = w(-8, 0, 8, 0)
  local v1 = w(-4.8, -4.5, -4.8, 0)
  local v2 = w(4.8, -4.5, 4.8, 0)
  local v3 = w(-4.8, 0, -4.8, 4.5)
  local v4 = w(4.8, 0, 4.8, 4.5)
  local v5 = w(-1.6, -4.5, -1.6, 0)
  local v6 = w(1.6, -4.5, 1.6, 0)
  local v7 = w(0, 0, 0, 4.5)
  -- lifts open north into the lobby corridor, stairs and toilets
  door{wall = s, at = 1.6, width = 1.0}
  door{wall = s, at = 14.4, width = 1.0}
  door{wall = mid, at = 4.8, width = 1.1}
  door{wall = mid, at = 6.8, width = 1.1}
  door{wall = mid, at = 9.2, width = 1.1}
  door{wall = mid, at = 11.2, width = 1.1}
  door{wall = we, at = 6.7, width = 1.0}
  door{wall = ea, at = 6.7, width = 1.0}
  door{wall = v1, at = 2.2, width = 0.9}
  door{wall = v2, at = 2.2, width = 0.9}
  -- stair flights: treads in both stair halls
  for _, x0 in ipairs{-7.85, 4.95} do
    for i = 0, 9 do
      box("stair tread", x0, -3.6 + i * 0.28, i * 0.17, x0 + 1.35, -3.6 + (i + 1) * 0.28, (i + 1) * 0.17, M.slab)
      box("stair tread", x0 + 1.55, -3.6 + i * 0.28, (9 - i) * 0.17, x0 + 2.9, -3.6 + (i + 1) * 0.28, (10 - i) * 0.17, M.slab)
    end
  end
  room{at = V(-6.4, -3.95, 0), name = "Stair A", number = "05"}
  room{at = V(6.4, -3.95, 0), name = "Stair B", number = "06"}
  room{at = V(-3.2, -2, 0), name = "Toilets", number = "07"}
  room{at = V(3.2, -2, 0), name = "Toilets", number = "08"}
  room{at = V(0, -2, 0), name = "Risers", number = "09"}
  room{at = V(-6.4, 2, 0), name = "Pantry", number = "02"}
  room{at = V(6.4, 2, 0), name = "Store", number = "04"}
  room{at = V(-2.4, 2, 0), name = "Lifts", number = "01"}
  room{at = V(2.4, 2, 0), name = "Lift lobby", number = "03"}
  -- meeting rooms at both ends, open office around the core
  local m1 = w(-15.5, -6, -15.5, 6)
  local m2 = w(15.5, -6, 15.5, 6)
  local function meet(x0, x1, host)
    w(x0, -6, x1, -6); w(x0, 6, x1, 6); w(x0, 0, x1, 0)
    door{wall = host, at = 4.6, width = 1.0}
    door{wall = host, at = 7.4, width = 1.0}
  end
  local e1 = w(-20.5, -6, -20.5, 6)
  local e2 = w(20.5, -6, 20.5, 6)
  meet(-20.5, -15.5, m1)
  meet(15.5, 20.5, m2)
  room{at = V(-18, 3, 0), name = "Meeting", number = "11"}
  room{at = V(-18, -3, 0), name = "Meeting", number = "12"}
  room{at = V(18, 3, 0), name = "Meeting", number = "13"}
  room{at = V(18, -3, 0), name = "Meeting", number = "14"}
  -- desks with chairs
  local function desks(x, y)
    for i = 0, 1 do
      for j = 0, 1 do
        local dx, dy = x + i * 1.62, y + j * 0.82
        box("desk", dx, dy, 0.71, dx + 1.6, dy + 0.8, 0.74, M.timber)
        local cy = j == 0 and dy - 0.55 or dy + 0.85
        box("chair", dx + 0.55, cy, 0.42, dx + 1.05, cy + 0.5, 0.48, M.dsteel)
      end
    end
  end
  for _, x in ipairs{-13, -8, -3, 2, 7, 11.5} do desks(x, -11.3); desks(x, 9.3) end
  for _, x in ipairs{-13.8, 10.5} do
    for _, y in ipairs{-2.2, 1.0} do desks(x, y) end
  end
  -- meeting tables with chairs
  for _, x in ipairs{-18, 18} do
    for _, y in ipairs{-3.6, 3.6} do
      box("meeting table", x - 0.6, y - 1.2, 0.71, x + 0.6, y + 1.2, 0.74, M.timber)
      for _, dy in ipairs{-0.8, 0, 0.8} do
        for _, dx in ipairs{-1.05, 0.65} do box("chair", x + dx, y + dy - 0.2, 0.42, x + dx + 0.4, y + dy + 0.2, 0.48, M.dsteel) end
      end
    end
  end
  -- lift cars in their shafts, crossed as drawn on plans
  for i = 0, 2 do
    local x0, x1, y0, y1 = -4.5 + i * 1.52, -3.2 + i * 1.52, 2.6, 4.2
    box("lift car", x0, y0, 0, x1, y0 + 0.05, 1.0, M.dsteel); box("lift car", x0, y1 - 0.05, 0, x1, y1, 1.0, M.dsteel)
    box("lift car", x0, y0, 0, x0 + 0.05, y1, 1.0, M.dsteel); box("lift car", x1 - 0.05, y0, 0, x1, y1, 1.0, M.dsteel)
    rod("car diagonal", V(x0, y0, 0.5), V(x1, y1, 0.5), 0.012, M.dsteel)
    rod("car diagonal", V(x0, y1, 0.5), V(x1, y0, 0.5), 0.012, M.dsteel)
  end
end

if view == "joint" then joint()
elseif view == "sample" then sample()
elseif view == "site" then site()
elseif view == "plan" then plan()
else tower() end
