-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
-- A 30-storey office tower with a unitised curtain wall, its facade joint and a typical floor.
-- ddc run --new tower.lua --out shell.ddc --allow-many                          (the tower)
-- ddc run shell.ddc tower.lua --out tower.ddc --allow-many --param view=site    (lobby, plaza, context)
-- ddc run --new tower.lua --out joint.ddc --param view=joint                    (slab-edge facade joint, 1:1)
-- ddc run --new tower.lua --out floor.ddc --param view=plan                     (typical floor, for the drawing)
-- The building takes two passes: one script run is limited to 200 000 steps.
-- Drawing sheet of the typical floor:
-- ddc tool --batch floor_sheet.json --project floor.ddc --out sheets.ddc
-- ddc open sheets.ddc --export pdf floor.pdf

local view    = param("view", "tower")          -- tower | site | joint | plan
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
local function prism(name, pts, z0, z1, mat)
  return part(name, extrude(profile.polygon(pts), V(0, 0, z0), V(0, 0, z1)), mat)
end
local function rod(name, a, b, r, mat) return part(name, extrude(profile.circle(r), a, b), mat) end

local M = {
  glass    = "glass clear #8fb0bd",
  spandrel = "ceramic spandrel #56636b",
  frame    = "aluminium anodised #4d4a46",
  fin      = "aluminium champagne #cdbb9c",
  alu      = "aluminium mill #bfc3c7",
  steel    = "steel galvanised #878f96",
  dsteel   = "steel dark #3f444a",
  slab     = "concrete #b9b6ae",
  ceiling  = "plaster ceiling #f1ede4",
  carpet   = "carpet #77726a",
  core     = "timber oak #a97c52",
  led      = "led panel #fff0cf",
  blind    = "fabric blind #e7e2d6",
  stone    = "stone limestone #cfc8ba",
  paver    = "paving granite #b4b0a8",
  bed      = "mortar joint #6e6a63",
  timber   = "timber cedar #9b6a44",
  hedge    = "foliage hedge #56683f",
  soil     = "soil #5a4636",
  context  = "render context #dedcd7",
  asphalt  = "asphalt #5a5c60",
  rubber   = "rubber epdm #232427",
  wool     = "insulation wool #c9b16a",
  pa       = "plastic polyamide #34363a",
  red      = "paint firestop #b4553a",
  chip     = "timber chipboard #b79a72",
}
-- Facade, finishes and fittings hang off the structure: the material tag `;ecc` tells `ddc check`
-- that their ends are not frame nodes.
for k, v in pairs(M) do M[k] = v .. ";ecc" end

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

local function storey(k, z, st)
  local n = #st
  local sill, head = z + 0.15, z + FH - 0.8
  for i = 1, n do
    local p, q = st[i], st[i % n + 1]
    local nx, ny, roll = frame_at(st, i)
    local ex, ey = q[1] - p[1], q[2] - p[2]
    local el = math.sqrt(ex * ex + ey * ey)
    ex, ey = ex / el, ey / el
    local zc = (sill + head) / 2
    part("vision unit", extrude(profile.rect(0.03, head - sill - 0.02),
      V(p[1] + ex * 0.01, p[2] + ey * 0.01, zc), V(q[1] - ex * 0.01, q[2] - ey * 0.01, zc)), M.glass)
    part("mullion", extrude(profile.rect(0.064, 0.16), V(p[1] + nx * 0.01, p[2] + ny * 0.01, z + 0.012),
      V(p[1] + nx * 0.01, p[2] + ny * 0.01, z + FH - 0.012), roll), M.frame)
    part("fin", extrude(fin_profile(fin_depth_at(i, n)), V(p[1], p[2], z + 0.03), V(p[1], p[2], z + FH - 0.03), roll), M.fin)
    if rnd() < 0.2 then
      local drop = 0.5 + math.floor(rnd() * 4) * 0.45
      local ix, iy = -(ey) * 0.14, ex * 0.14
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
  plate_ring("floor slab", a, b, cx, -0.16, z, 0.26, M.slab)
  plate_ring("raised floor", a, b, cx, -0.1, z + 0.14, 0.035, M.carpet)
  plate_ring("ceiling", a, b, cx, -0.45, z + FH - 0.77, 0.03, M.ceiling)
  for _, off in ipairs{-1.4, -3.9} do
    local st = stations(superellipse(a, b, cx, off), 2.0)
    ring("light cove", st, z + FH - 0.815, 0.11, 0.02, M.led)
  end
end

local function columns(a, b, cx, z0, z1, every, off, r, mat, name)
  local st = stations(superellipse(a, b, cx, off), module_w)
  for i = 1, #st, every do rod(name, V(st[i][1], st[i][2], z0), V(st[i][1], st[i][2], z1), r, mat) end
end

-- ---- terraces ----
local function terrace(k, z, a0, b0, cx0, a1, b1, cx1)
  local low = stations(superellipse(a0, b0, cx0, 0), module_w)
  local function upper(x, y) return within(a1, b1, cx1, 0.4, x, y) end
  -- decking, glass balustrade and planters on the part of the lower roof the upper floors leave
  plate_ring("terrace roof slab", a0, b0, cx0, -0.16, z + 0.135, 0.3, M.slab)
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
  local beds = stations(superellipse(a0, b0, cx0, -1.3), 2.4)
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
    part("crown post", extrude(profile.rect(0.064, 0.16), V(p[1], p[2], z + 0.012), V(p[1], p[2], z + H - 0.2), roll), M.frame)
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
    part("lobby glass upper", extrude(profile.rect(0.036, LH - 3.95), V(p[1], p[2], (3.65 + LH - 0.3) / 2), V(q[1], q[2], (3.65 + LH - 0.3) / 2)), M.glass)
    part("lobby mullion", extrude(profile.rect(0.07, 0.26), V(p[1] + nx * 0.05, p[2] + ny * 0.05, 0), V(p[1] + nx * 0.05, p[2] + ny * 0.05, LH - 0.3), roll), M.frame)
  end
  ring("lobby plinth", glass_line, 0.03, 0.14, 0.06, M.dsteel)
  ring("lobby transom", glass_line, 3.63, 0.14, 0.07, M.frame)
  plate_ring("lobby floor", A, B, 0, -3.0, 0.02, 0.06, M.stone)
  plate_ring("lobby ceiling", A, B, 0, -3.05, LH - 0.55, 0.04, M.ceiling)
  plate_ring("level 2 slab", A, B, 0, -0.16, LH, 0.3, M.slab)
  ring("soffit edge", stations(superellipse(A, B, 0, -0.1), module_w), LH - 0.34, 0.12, 0.62, M.frame)
  -- timber soffit slats under the overhang
  local x = -A + 0.4
  while x < A - 0.4 do
    local function slat(y0, y1) if y1 - y0 > 0.3 then box("soffit slat", x - 0.05, y0, LH - 0.42, x + 0.05, y1, LH - 0.36, M.timber) end end
    local yo, yi = half_y(A, B, -0.25, x), half_y(A, B, -2.7, x)
    if yi > 0.05 then slat(-yo, -yi); slat(yi, yo) else slat(-yo, yo) end
    x = x + 0.22
  end
  local col = stations(superellipse(A, B, 0, -0.9), module_w)
  for i = 4, #col, 6 do
    local c = V(col[i][1], col[i][2], 0)
    part("column shoe", revolve_axis({{0, 0}, {0.44, 0}, {0.44, 0.04}, {0.34, 0.09}, {0, 0.09}}, c, c + V(0, 0, 1)), M.dsteel)
    rod("lobby column", c, c + V(0, 0, LH - 0.3), 0.32, M.stone)
  end
  -- core walls with lift doors, reception desk, lights
  box("lobby core", -8, -4.5, 0, 8, 4.5, LH - 0.55, M.core)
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
  -- three steps down to the street
  for i = 1, 3 do
    local z1 = -0.15 * i
    for x = X0, X1 - 2.4, 2.4 do
      box("step tread", x + 0.004, Y0 - 0.36 * i - 0.02, z1 - 0.07, x + 2.396, Y0 - 0.36 * (i - 1), z1, M.stone)
      box("step riser", x + 0.004, Y0 - 0.36 * i + 0.02, z1 - 0.15, x + 2.396, Y0 - 0.36 * (i - 1), z1 - 0.07, M.bed)
    end
  end
  box("pavement", -90, -44, -0.75, 90, Y0 - 1.08, -0.6, M.paver)
  box("kerb", -90, -44.3, -0.75, 90, -44, -0.55, M.stone)
  box("street", -90, -56, -0.9, 90, -44.3, -0.7, M.asphalt)
  box("ground", -900, -900, -1.3, 900, -56, -0.75, M.paver)
  box("ground", -900, -56, -1.3, -90, 900, -0.6, M.paver)
  box("ground", 90, -56, -1.3, 900, 900, -0.6, M.paver)
  box("ground", -90, -56, -1.3, 90, 900, -0.9, M.bed)
  box("ground north", -90, Y1, -0.9, 90, 900, -0.05, M.paver)
  box("ground west", -90, -36, -0.9, X0, Y1, -0.05, M.paver)
  box("ground east", X1, -36, -0.9, 90, Y1, -0.05, M.paver)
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
  local v = {
    {-86, 46, 26, 22, 34}, {-50, 66, 30, 20, 22}, {-8, 72, 34, 20, 46}, {38, 62, 24, 24, 28},
    {76, 42, 28, 30, 18}, {84, -6, 22, 34, 38}, {-90, -2, 24, 36, 16}, {70, 82, 30, 24, 56},
    {-74, 90, 30, 26, 62},
  }
  for _, b in ipairs(v) do
    local x, y, h = b[1] * 1.45, b[2] * 1.45, b[5] * 0.55
    box("context volume", x - b[3] / 2, y - b[4] / 2, -0.6, x + b[3] / 2, y + b[4] / 2, h, M.context)
    box("context parapet", x - b[3] / 2 + 0.6, y - b[4] / 2 + 0.6, h, x + b[3] / 2 - 0.6, y + b[4] / 2 - 0.6, h + 1.2, M.context)
  end
  -- a low pale skyline far behind closes the horizon
  for i = -9, 9 do
    for j = 0, 2 do
      local x, y = i * 62 + rnd() * 24, 190 + j * 90 + rnd() * 40
      local w, h = 24 + rnd() * 22, 8 + rnd() * 20 + j * 7
      box("context volume", x - w / 2, y - w / 2, -0.6, x + w / 2, y + w / 2, h, M.context)
    end
  end
end

local function site()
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
  for s = -1, 1, 2 do
    box("core wall", cx - 7.5, s * 4.5 - 0.15, LH, cx + 7.5, s * 4.5 + 0.15, top + 3.4, M.core)
    box("core wall", cx + s * 7.5 - 0.15, -4.35, LH, cx + s * 7.5 + 0.15, 4.35, top + 3.4, M.core)
  end
  columns(a, b, cx, LH, top, 6, -1.1, 0.3, M.slab, "perimeter column")
end

-- ---- the facade joint at a slab edge, 1:1; x along the facade, y outwards, z up ----
local function joint()
  local X0, X1, XF = -0.75, 0.42, -0.2
  local ZB, ZT = -1.45, 1.05
  local sill, head = 0.17, -0.78
  -- a bar running along the facade (cut at X1), section y0..y1 x z0..z1
  local function bar(name, x0, x1, y0, y1, z0, z1, mat)
    return part(name, extrude(profile.rect(y1 - y0, z1 - z0), V(x0, (y0 + y1) / 2, (z0 + z1) / 2), V(x1, (y0 + y1) / 2, (z0 + z1) / 2)), mat)
  end
  local function tube_x(name, x0, x1, y0, y1, z0, z1, t, mat)
    bar(name, x0, x1, y0, y0 + t, z0, z1, mat); bar(name, x0, x1, y1 - t, y1, z0, z1, mat)
    bar(name, x0, x1, y0 + t, y1 - t, z0, z0 + t, mat); bar(name, x0, x1, y0 + t, y1 - t, z1 - t, z1, mat)
  end
  local function tube_z(name, x0, x1, y0, y1, z0, z1, t, mat)
    box(name, x0, y0, z0, x1, y0 + t, z1, mat); box(name, x0, y1 - t, z0, x1, y1, z1, mat)
    box(name, x0, y0 + t, z0, x0 + t, y1 - t, z1, mat); box(name, x1 - t, y0 + t, z0, x1, y1 - t, z1, mat)
  end
  local function hex(name, c, axis, af, th, mat)
    local pts = {}
    for i = 0, 5 do pts[i + 1] = {af / math.sqrt(3) * math.cos(i * math.pi / 3), af / math.sqrt(3) * math.sin(i * math.pi / 3)} end
    part(name, extrude(profile.polygon(pts), c, c + axis * th), mat)
  end
  local function washer(c, axis, ro, ri, th)
    part("washer", extrude(profile.ring(ro, ri), c, c + axis * th), M.alu)
  end

  -- reinforced concrete slab with bars and a cast-in channel along the edge
  local function slab_piece(y0, y1, z0, z1) bar("slab", X0, X1 - 0.012, y0, y1, z0, z1, M.slab) end
  slab_piece(-1.35, -0.148, -0.25, 0); slab_piece(-0.092, 0, -0.25, 0); slab_piece(-0.148, -0.092, -0.25, -0.036)
  for _, y in ipairs{-1.2, -0.95, -0.7, -0.45, -0.2, -0.04} do
    for _, z in ipairs{-0.21, -0.055} do rod("reinforcing bar", V(X0, y, z), V(X1 - 0.01, y, z), 0.008, M.dsteel) end
  end
  -- channel: 56 x 36, 3 mm walls, lips at the top
  bar("cast-in channel", X0, X1, -0.148, -0.092, -0.036, -0.032, M.steel)
  bar("cast-in channel", X0, X1, -0.148, -0.144, -0.032, 0.001, M.steel)
  bar("cast-in channel", X0, X1, -0.096, -0.092, -0.032, 0.001, M.steel)
  bar("cast-in channel", X0, X1, -0.144, -0.131, -0.004, 0.001, M.steel)
  bar("cast-in channel", X0, X1, -0.109, -0.096, -0.004, 0.001, M.steel)
  for _, x in ipairs{-0.55, -0.15, 0.25} do
    rod("channel anchor", V(x, -0.12, -0.036), V(x, -0.12, -0.13), 0.008, M.steel)
    rod("anchor head", V(x, -0.12, -0.13), V(x, -0.12, -0.142), 0.018, M.steel)
  end

  -- bracket: shoe on the slab, gussets, hanger plate to the mullion
  local bx = 0.0
  local up, out = V(0, 0, 1), V(0, 1, 0)
  box("bracket base plate", bx - 0.11, -0.19, 0.001, bx + 0.11, 0.045, 0.013, M.steel)
  for _, x in ipairs{bx - 0.09, bx + 0.078} do
    part("bracket gusset", extrude(profile.polygon{{-0.11, 0}, {0.045, 0}, {0.045, 0.1}, {0.025, 0.1}},
      V(x, 0, 0.013), V(x + 0.012, 0, 0.013), math.pi), M.steel)
  end
  box("bracket hanger", bx - 0.11, 0.045, -0.02, bx + 0.11, 0.058, 0.115, M.steel)
  for _, x in ipairs{-0.055, 0.055} do
    -- T-head bolt in the channel, serrated washer and nut on the base plate
    box("T bolt head", bx + x - 0.02, -0.14, -0.02, bx + x + 0.02, -0.1, -0.004, M.dsteel)
    rod("T bolt", V(bx + x, -0.12, -0.012), V(bx + x, -0.12, 0.052), 0.008, M.dsteel)
    washer(V(bx + x, -0.12, 0.013), up, 0.022, 0.008, 0.006)
    hex("nut", V(bx + x, -0.12, 0.019), up, 0.026, 0.014, M.dsteel)
  end
  for _, x in ipairs{-0.07, 0.07} do
    for _, z in ipairs{0.03, 0.085} do
      washer(V(bx + x, 0.045 - 0.006, z), out, 0.015, 0.0065, 0.006)
      hex("bracket screw", V(bx + x, 0.031, z), out, 0.019, 0.008, M.dsteel)
    end
  end

  -- fire stop: mineral wool on a galvanised tray, intumescent coat, smoke seal
  bar("fire stop tray", X0, X1, 0.0, 0.118, -0.206, -0.2035, M.steel)
  bar("fire stop tray flange", X0, X1, 0.0, 0.002, -0.2035, -0.14, M.steel)
  bar("fire stop mineral wool", X0, X1, 0.002, 0.118, -0.2035, -0.05, M.wool)
  bar("intumescent coating", X0, X1, 0.002, 0.118, -0.051, -0.046, M.red)

  -- unitised split mullion: two chambered halves with a labyrinth of seals
  for s = -1, 1, 2 do
    local function xx(a, b) if s < 0 then return -b, -a else return a, b end end
    local u0, u1 = xx(0.004, 0.038)
    tube_z("mullion half", u0, u1, 0.06, 0.19, ZB, ZT, 0.0028, M.alu)
    box("mullion web", u0, 0.128, ZB, u1, 0.131, ZT, M.alu)
    local a0, a1 = xx(0.0, 0.004)
    for _, y in ipairs{0.072, 0.118, 0.172} do box("mullion seal", a0, y, ZB, a1, y + 0.009, ZT, M.rubber) end
    local b0, b1 = xx(0.008, 0.014)
    box("thermal break", b0, 0.19, ZB, b1, 0.212, ZT, M.pa)
    local c0, c1 = xx(0.028, 0.034)
    box("thermal break", c0, 0.19, ZB, c1, 0.212, ZT, M.pa)
    local n0, n1 = xx(0.008, 0.034)
    box("glazing nose", n0, 0.212, ZB, n1, 0.216, ZT, M.alu)
    local g0, g1 = xx(0.026, 0.038)
    box("inner gasket", g0, 0.216, ZB, g1, 0.221, ZT, M.rubber)
    box("outer gasket", g0, 0.255, ZB, g1, 0.261, ZT, M.rubber)
    local p0, p1 = xx(0.006, 0.042)
    box("pressure plate", p0, 0.261, ZB, p1, 0.268, ZT, M.alu)
    local k0, k1 = xx(0.005, 0.04)
    tube_z("cover cap", k0, k1, 0.268, 0.29, ZB, ZT, 0.0022, M.frame)
    local f0, f1 = xx(0.0, 0.004)
    box("interlock gasket", f0, 0.246, ZB, f1, 0.258, ZT, M.rubber)
  end
  -- extruded fin with three chambers on its own carrier
  local ZF = 0.55 -- the fin is broken off here so the mullion head and the fin chambers show
  box("fin carrier", -0.026, 0.29, ZB, 0.026, 0.298, ZT, M.alu)
  tube_z("fin chamber", -0.024, 0.024, 0.298, 0.42, ZB, ZF, 0.003, M.fin)
  tube_z("fin chamber", -0.018, 0.018, 0.42, 0.54, ZB, ZF, 0.003, M.fin)
  tube_z("fin chamber", -0.011, 0.011, 0.54, 0.64, ZB, ZF, 0.003, M.fin)

  -- transoms, glazing units and spandrel between mullions, on both sides of the mullion
  local function transom(x0, x1, zc)
    tube_x("transom box", x0, x1, 0.085, 0.19, zc - 0.032, zc + 0.032, 0.0028, M.alu)
    bar("transom screw port", x0, x1, 0.178, 0.19, zc - 0.006, zc + 0.006, M.alu)
    bar("thermal break", x0, x1, 0.19, 0.212, zc - 0.015, zc - 0.009, M.pa)
    bar("thermal break", x0, x1, 0.19, 0.212, zc + 0.009, zc + 0.015, M.pa)
    bar("glazing nose", x0, x1, 0.212, 0.216, zc - 0.015, zc + 0.015, M.alu)
    bar("insulating foam", x0, x1, 0.19, 0.212, zc - 0.009, zc + 0.009, M.wool)
    for _, dz in ipairs{-0.026, 0.02} do
      bar("inner gasket", x0, x1, 0.216, 0.221, zc + dz, zc + dz + 0.006, M.rubber)
      bar("outer gasket", x0, x1, 0.255, 0.261, zc + dz, zc + dz + 0.006, M.rubber)
    end
    bar("glazing block", x0, x1, 0.221, 0.255, zc - 0.012, zc - 0.006, M.pa)
    bar("pressure plate", x0, x1, 0.261, 0.268, zc - 0.028, zc + 0.028, M.alu)
    tube_x("cover cap", x0, x1, 0.268, 0.29, zc - 0.027, zc + 0.027, 0.0022, M.frame)
    for _, x in ipairs{x0 + 0.12, x1 - 0.12} do
      rod("pressure plate screw", V(x, 0.18, zc), V(x, 0.268, zc), 0.003, M.dsteel)
      rod("screw head", V(x, 0.268, zc), V(x, 0.274, zc), 0.006, M.dsteel)
    end
  end
  -- insulating unit: two panes, spacer with desiccant, secondary seal
  local function igu(x0, x1, z0, z1)
    bar("inner pane", x0, x1, 0.221, 0.229, z0, z1, M.glass)
    bar("outer pane", x0, x1, 0.245, 0.255, z0, z1, M.glass)
    for _, e in ipairs{{z0 + 0.008, 1}, {z1 - 0.008, -1}} do
      local a, d = e[1], e[2]
      local function zz(p, q) if d > 0 then return a + p, a + q else return a - q, a - p end end
      local l, h = zz(0.0, 0.008)
      bar("secondary seal", x0, x1, 0.229, 0.245, l, h, M.rubber)
      l, h = zz(0.008, 0.016)
      tube_x("warm edge spacer", x0, x1, 0.229, 0.245, l, h, 0.0012, M.alu)
    end
  end
  for _, r in ipairs{{X0, -0.038}, {0.038, X1}} do
    local x0, x1 = r[1], r[2]
    local g0, g1 = x0 == X0 and X0 or 0.022, x1 == X1 and X1 or -0.022
    transom(x0, x1, sill)
    transom(x0, x1, head)
    igu(g0, g1, sill + 0.012, ZT)
    igu(g0, g1, ZB, head - 0.012)
    -- spandrel: toughened pane, ventilated gap, insulated back pan
    bar("spandrel pane", g0, g1, 0.245, 0.255, head + 0.012, sill - 0.012, M.spandrel)
    bar("spandrel insulation", x0 + 0.004, x1 - 0.004, 0.123, 0.205, head + 0.036, sill - 0.036, M.wool)
    bar("back pan", x0, x1, 0.12, 0.123, head + 0.032, sill - 0.032, M.steel)
    bar("back pan flange", x0, x1, 0.123, 0.205, sill - 0.035, sill - 0.032, M.steel)
    bar("back pan flange", x0, x1, 0.123, 0.205, head + 0.032, head + 0.035, M.steel)
  end

  -- raised floor on pedestals, carpet, perimeter closer
  local x = -0.66
  for y = -1.26, -0.3, 0.6 do
    for x = -0.65, 0.3, 0.45 do
      box("pedestal base", x - 0.05, y - 0.05, 0, x + 0.05, y + 0.05, 0.006, M.steel)
      rod("pedestal stud", V(x, y, 0.006), V(x, y, 0.104), 0.01, M.steel)
      hex("pedestal nut", V(x, y, 0.06), up, 0.03, 0.01, M.steel)
      box("pedestal head", x - 0.045, y - 0.045, 0.104, x + 0.045, y + 0.045, 0.11, M.steel)
    end
  end
  -- the floor finish is cut back over the bracket so the joint below it can be read
  for y = -1.35, -0.45, 0.6 do
    bar("floor tile", X0, XF, y + 0.002, y + 0.598, 0.11, 0.143, M.chip)
    bar("carpet tile", X0, XF, y + 0.002, y + 0.598, 0.143, 0.15, M.carpet)
  end
  bar("floor tile", X0, XF, -0.148, 0.062, 0.118, 0.143, M.chip)
  bar("carpet tile", X0, XF, -0.148, 0.062, 0.143, 0.15, M.carpet)
  bar("edge seal", X0, XF, 0.062, 0.085, 0.12, 0.146, M.rubber)

  -- suspended ceiling: hangers, carrier channels, boards, shadow gap
  local cz = head - 0.03
  for _, y in ipairs{-1.2, -0.7, -0.22} do
    for _, x in ipairs{-0.45, 0.3} do
      rod("ceiling hanger", V(x, y, cz + 0.045), V(x, y, -0.25), 0.004, M.steel)
      box("hanger clip", x - 0.015, y - 0.015, -0.256, x + 0.015, y + 0.015, -0.25, M.steel)
    end
    bar("carrier channel", X0, X1, y - 0.025, y - 0.022, cz + 0.015, cz + 0.045, M.steel)
    bar("carrier channel", X0, X1, y - 0.022, y + 0.022, cz + 0.015, cz + 0.018, M.steel)
    bar("carrier channel", X0, X1, y + 0.022, y + 0.025, cz + 0.015, cz + 0.045, M.steel)
  end
  bar("ceiling board", X0, X1, -1.35, -0.075, cz, cz + 0.015, M.ceiling)
  bar("ceiling edge trim", X0, X1, -0.085, -0.075, cz, cz + 0.05, M.alu)

  -- roller blind in its box
  tube_x("blind box", X0, X1, -0.06, 0.05, head - 0.125, head - 0.035, 0.002, M.alu)
  rod("blind roller", V(X0, -0.005, head - 0.08), V(X1, -0.005, head - 0.08), 0.028, M.blind)
  bar("blind fabric", X0, X1, 0.022, 0.023, -1.27, head - 0.08, M.blind)
  bar("blind bottom bar", X0, X1, 0.012, 0.033, -1.3, -1.27, M.alu)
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
elseif view == "site" then site()
elseif view == "plan" then plan()
else tower() end
