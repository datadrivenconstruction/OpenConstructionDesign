-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
-- Hillside house: two storeys on a gentle slope. Concrete base, timber box above with a
-- cantilever, flat gravel roof, glazed living room, terrace on joists, open stair.
-- view = "house" (all), "section" (cut at section_y, looking north), "joint" (wall, window
-- head and roof edge, layer by layer), "sill" (sill, frame profile and floor edge), "detail"
-- (the roof joint as one flat slice), "plan".
-- One run has a fixed operation budget, so the model is built in stages. All in one command:
--   sh build.sh house house.ddc            (also: section, joint, sill, detail, plan)
-- which is the same as, with the released ddc:
--   ddc run --new house.lua --out house.ddc --allow-many --param stage=1
--   ddc run house.ddc house.lua --out house2.ddc --allow-many --param stage=2   ... up to stage=6
local view = param("view", "house")
local section_y = param("section_y", "3.1 m", {min = "-0.5 m", max = "7 m"})
local door_open = param("door_open", "2.3 m", {min = "0 m", max = "2.4 m"})
local board = param("board", "95 mm", {min = "60 mm", max = "180 mm"})
local gap = param("gap", "8 mm", {min = "3 mm", max = "20 mm"})

local X0, X1, Y0, Y1 = 1.0, 16.0, -0.8, 8.0 -- upper box, outer faces
local UF, CLAD_LO, CLAD_HI = 3.2, 2.74, 6.56
local flat = view == "detail" -- the slice laid flat: plan x = house y, plan y = height

-- the house view stands one metre up, clear of the viewer's own ground plane at zero
if view == "house" then
  local up, raw_extrude, raw_sweep, raw_revolve = vec3(0, 0, 1.0), extrude, sweep, revolve_axis
  extrude = function(p, a, b) return raw_extrude(p, a + up, b + up) end
  revolve_axis = function(rz, a, b) return raw_revolve(rz, a + up, b + up) end
end

-- materials ----------------------------------------------------------------------------------
local M = {
  larch = "Paint silvered #a1998c", larch2 = "Paint silvered light #aba395",
  larch3 = "Paint silvered dark #968e81", soffit = "Paint soffit #b3a590",
  batten = "Paint pine batten #bc9c74", stud = "Paint softwood #d2b488",
  oak = "Paint honey #b79e7b", oak2 = "Paint honey light #c1a988", deck = "Paint weathered #8b8175",
  conc = "Formed concrete #a9a59d", conc2 = "Formed concrete shade #9f9b93",
  core = "Concrete #b4b1aa", screed = "Screed #c2bdb2", stone = "Worktop stone #4a4845",
  alu = "Coating dark #35312d", steel = "Coating galvanised #6d7276", inox = "Coating stainless #b9bcbd",
  glass = "Glass pane #5a6a70", gask = "EPDM gasket #1c1c1e", memb = "Breather membrane #3c4a57",
  vb = "Vapour barrier #5f8a8b", roofm = "Roof membrane #2b2d30", wool = "Mineral wool #d9c27a",
  pir = "PIR insulation #d8cfa6", fibre = "Wood fibre board #8d6b47", osb = "Paint OSB #b5935f",
  gyp = "Gypsum board #e8e4dc", paint = "Painted lining #ece8e1", gravel = "Gravel #9d968a",
  pebble = "Pebble #b0a898", pebble2 = "Pebble dark #857e73", soil = "Soil #5e4a38",
  water = "Water #34525a", trunk = "Bark trunk #5b5048", frond1 = "Frond light #7d9157", frond2 = "Frond #62784a",
  frond3 = "Frond shade #4c5f3b", reed = "Reed straw #b3a473", reed2 = "Reed sage #818c5f",
  grass = "Paint lawn #5c6a3c", zinc = "Coating flashing #7b8086", front = "Kitchen front #d8d3c8",
  carcass = "Kitchen carcass #5b5650", fabric = "Linen fabric #c9bda9",
  fabric2 = "Chair cloth #8a7f70", rug = "Woven rug #b7a78f", lamp = "Amber shade #e9b26a",
  white = "White ceramic #efedE8", black = "Coating black #222224", foam = "Sealing tape #34343a",
  alum = "Coating aluminium #aeb4ba", poly = "Paint polyamide #b8622f",
  corten = "Paint weathering steel #8a5230", mulch = "Gravel mulch #8c857a", rock = "Stone rock #8f8b82",
  rock2 = "Stone rock dark #7d7970", bark = "Paint bark #6b5341",
}

-- clipping -----------------------------------------------------------------------------------
local clip = {x0 = -99, x1 = 99, y0 = -99, y1 = 99, z0 = -99, z1 = 99}
if view == "section" then clip.y0 = section_y end
if view == "plan" then clip.z0, clip.z1 = -0.06, 2.6 end -- the ground storey alone
local joint = view == "joint" or view == "detail" or view == "sill"
if joint then
  clip = {x0 = 5.0, x1 = 5.9, y0 = -1.0, y1 = 0.45, z0 = 4.95, z1 = 6.75}
  if view == "detail" then clip.x0, clip.x1 = 5.4, 5.5 end
  if view == "sill" then clip = {x0 = 5.0, x1 = 5.9, y0 = -1.0, y1 = 1.34, z0 = 2.6, z1 = 4.25} end
end
-- in the exploded joint each wall layer stops a step earlier than the one outside it
local peel = {}
local function peeled(layer) return view == "joint" and peel[layer] or clip.x1 end

-- the flat slice is 1.5 m thick so the plan cut goes through it
local function lie(y, z) return vec3(y, z, 0) end
local function slab_of(name, mat, pts, top)
  part(name, extrude(profile.polygon(pts), vec3(0, 0, 0), vec3(0, 0, top or 1.5)), mat)
end

local function inside(x0, y0, z0, x1, y1, z1)
  x0, x1 = math.max(x0, clip.x0), math.min(x1, clip.x1)
  y0, y1 = math.max(y0, clip.y0), math.min(y1, clip.y1)
  z0, z1 = math.max(z0, clip.z0), math.min(z1, clip.z1)
  if x1 - x0 < 5e-4 or y1 - y0 < 5e-4 or z1 - z0 < 5e-4 then return nil end
  return x0, y0, z0, x1, y1, z1
end

local function box(name, mat, x0, y0, z0, x1, y1, z1)
  if view == "sill" and peel[name] then x1 = math.min(x1, peel[name]) end
  x0, y0, z0, x1, y1, z1 = inside(x0, y0, z0, x1, y1, z1)
  if not x0 then return end
  if flat then
    return slab_of(name, mat, {{y0, z0}, {y1, z0}, {y1, z1}, {y0, z1}})
  end
  -- extrude along the longest side: a sheet may be thinner than the shortest part
  local dx, dy, dz = x1 - x0, y1 - y0, z1 - z0
  local cx, cy, cz = (x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2
  local f
  if dz >= dx and dz >= dy then
    f = extrude(profile.rect(dx, dy), vec3(cx, cy, z0), vec3(cx, cy, z1))
  elseif dx >= dy then
    f = extrude(profile.rect(dy, dz), vec3(x0, cy, cz), vec3(x1, cy, cz))
  else
    f = extrude(profile.rect(dx, dz), vec3(cx, y0, cz), vec3(cx, y1, cz))
  end
  part(name, f, mat)
end

local function seen(x, y, z)
  return x >= clip.x0 and x <= clip.x1 and y >= clip.y0 and y <= clip.y1
    and z >= clip.z0 and z <= clip.z1
end

-- round bar or tube between two points
local function rod(name, mat, a, b, r, ri)
  local m = (a + b) * 0.5
  if not seen(m.x, m.y, m.z) then return end
  if flat then a, b = lie(a.y, a.z) + vec3(0, 0, 0.75), lie(b.y, b.z) + vec3(0, 0, 0.75) end
  part(name, extrude(ri and profile.ring(r, ri) or profile.circle(r), a, b), mat)
end

-- prism along X from a {y, z} outline
local function prism_x(name, mat, x0, x1, pts)
  x0, x1 = math.max(x0, clip.x0), math.min(x1, clip.x1)
  if x1 - x0 < 5e-4 then return end
  local ys = 0
  for _, p in ipairs(pts) do ys = ys + p[1] / #pts end
  if ys < clip.y0 or ys > clip.y1 then return end
  local zs = 0
  for _, p in ipairs(pts) do zs = zs + p[2] / #pts end
  if zs < clip.z0 or zs > clip.z1 then return end
  if flat then return slab_of(name, mat, pts) end
  part(name, extrude(profile.polygon(pts), vec3(x0, 0, 0), vec3(x1, 0, 0)), mat)
end

local function prism_z(name, mat, z0, z1, pts)
  if flat then return end
  if view == "section" then
    local q, deep = {}, false
    for _, p in ipairs(pts) do
      deep = deep or p[2] > clip.y0 + 0.02
      local v, last = {p[1], math.max(p[2], clip.y0)}, q[#q]
      if not last or math.abs(last[1] - v[1]) + math.abs(last[2] - v[2]) > 1e-3 then q[#q + 1] = v end
    end
    while #q > 1 and math.abs(q[1][1] - q[#q][1]) + math.abs(q[1][2] - q[#q][2]) <= 1e-3 do q[#q] = nil end
    if not deep or #q < 3 then return end
    pts = q
  end
  if not seen(pts[1][1], pts[1][2], (z0 + z1) / 2) then return end
  part(name, extrude(profile.polygon(pts), vec3(0, 0, z0), vec3(0, 0, z1)), mat)
end

-- prism along Y from an {x, z} outline
local function prism_y(name, mat, y0, y1, pts)
  y0, y1 = math.max(y0, clip.y0), math.min(y1, clip.y1)
  if y1 - y0 < 5e-4 or pts[1][1] < clip.x0 or pts[1][1] > clip.x1 then return end
  local zs = 0
  for _, p in ipairs(pts) do zs = zs + p[2] / #pts end
  if zs < clip.z0 or zs > clip.z1 then return end
  local q = {}
  for i, p in ipairs(pts) do q[i] = {-p[1], p[2]} end
  part(name, extrude(profile.polygon(q), vec3(0, y0, 0), vec3(0, y1, 0)), mat)
end

-- rounded rectangle outline
local function rrect(x0, y0, x1, y1, r)
  local pts = {}
  local c = {{x1 - r, y1 - r, 0}, {x0 + r, y1 - r, 1}, {x0 + r, y0 + r, 2}, {x1 - r, y0 + r, 3}}
  for _, k in ipairs(c) do
    for i = 0, 4 do
      local a = (k[3] + i / 4) * math.pi / 2
      pts[#pts + 1] = {k[1] + r * math.cos(a), k[2] + r * math.sin(a)}
    end
  end
  return pts
end

-- a rectangle in (u, z) minus openings, as a list of rectangles
local function cut_rects(u0, u1, z0, z1, holes)
  local list = {{u0, u1, z0, z1}}
  for _, h in ipairs(holes) do
    local out = {}
    for _, r in ipairs(list) do
      if h[2] <= r[1] or h[1] >= r[2] or h[4] <= r[3] or h[3] >= r[4] then
        out[#out + 1] = r
      else
        local a, b = math.max(r[1], h[1]), math.min(r[2], h[2])
        if a > r[1] then out[#out + 1] = {r[1], a, r[3], r[4]} end
        if b < r[2] then out[#out + 1] = {b, r[2], r[3], r[4]} end
        if h[3] > r[3] then out[#out + 1] = {a, b, r[3], h[3]} end
        if h[4] < r[4] then out[#out + 1] = {a, b, h[4], r[4]} end
      end
    end
    list = out
  end
  return list
end

-- facade sides: u runs along the wall, d inwards from the outer face
local sides = {
  S = {u0 = X0, u1 = X1, at = function(u, d) return u, Y0 + d end, n = {0, -1}},
  N = {u0 = X0, u1 = X1, at = function(u, d) return u, Y1 - d end, n = {0, 1}},
  W = {u0 = Y0, u1 = Y1, at = function(u, d) return X0 + d, u end, n = {-1, 0}},
  E = {u0 = Y0, u1 = Y1, at = function(u, d) return X1 - d, u end, n = {1, 0}},
}
local function wbox(s, name, mat, u0, u1, d0, d1, z0, z1)
  local ax, ay = s.at(u0, d0)
  local bx, by = s.at(u1, d1)
  box(name, mat, math.min(ax, bx), math.min(ay, by), z0, math.max(ax, bx), math.max(ay, by), z1)
end

-- upper storey openings: u0, u1, z0, z1
local holes = {
  S = {{3.2, 8.4, 3.95, 5.45}, {10.4, 15.2, 3.22, 5.6}},
  E = {{0.4, 5.8, 3.55, 5.55}},
  N = {{3.0, 4.2, 4.3, 5.5}, {8.0, 10.4, 4.3, 5.5}},
  W = {{2.0, 3.2, 4.1, 5.5}},
}

-- the timber wall of the upper storey -------------------------------------------------------
local function timber_wall(key)
  local s, h = sides[key], holes[key]
  local function span(d0, d1) -- butt the corners layer by layer
    if key == "S" or key == "N" then return s.u0 + d0, s.u1 - d0 end
    return s.u0 + d1, s.u1 - d1
  end
  local function layer(name, mat, d0, d1, z0, z1, grow)
    local a, b = span(d0, d1)
    b = math.min(b, peeled(name))
    local hs = {}
    for i, o in ipairs(h) do
      local g = grow or 0
      hs[i] = {o[1] - g, o[2] + g, o[3] - g, o[4] + g}
    end
    for _, r in ipairs(cut_rects(a, b, z0, z1, hs)) do
      wbox(s, key .. " " .. name, mat, r[1], r[2], d0, d1, r[3], r[4])
    end
  end

  -- boards: vertical larch, three tones, each screwed to every batten
  local a, b = span(0, 0.022)
  local tones = {M.larch, M.larch2, M.larch, M.larch3, M.larch}
  local rows = {2.82, 3.45, 4.1, 4.75, 5.4, 5.95, 6.46}
  local i, u = 0, a
  while u < b - 0.02 do
    local v = math.min(u + board, b)
    local show = v <= peeled("board") + 1e-6
    if show then
      for _, r in ipairs(cut_rects(u, v, CLAD_LO, CLAD_HI, h)) do
        local cut = 3.3 + (i * 0.73) % 2.8 -- staggered board ends
        if view ~= "joint" and view ~= "detail" and cut > r[3] + 0.3 and cut < r[4] - 0.3 then
          wbox(s, key .. " board", tones[i % #tones + 1], r[1], r[2], 0, 0.022, r[3], cut - 0.002)
          wbox(s, key .. " board", tones[(i + 2) % #tones + 1], r[1], r[2], 0, 0.022, cut + 0.002, r[4])
        else
          wbox(s, key .. " board", tones[i % #tones + 1], r[1], r[2], 0, 0.022, r[3], r[4])
        end
        for _, z in ipairs(rows) do
          if z > r[3] + 0.04 and z < r[4] - 0.04 and r[2] - r[1] > 0.04 then
            local um = (r[1] + r[2]) / 2
            local px, py = s.at(um, -0.0015)
            local qx, qy = s.at(um, 0.012)
            rod("screw", M.inox, vec3(px, py, z), vec3(qx, qy, z), 0.0045)
          end
        end
      end
    end
    u, i = u + board + gap, i + 1
  end

  for _, z in ipairs(rows) do
    layer("batten", M.batten, 0.022, 0.052, z - 0.025, z + 0.025, 0.004)
  end
  a, b = span(0.052, 0.077)
  local c = a
  while c < b - 0.05 do
    local v = math.min(c + 0.05, b)
    if v <= peeled("counter") + 1e-6 then
      for _, r in ipairs(cut_rects(c, v, CLAD_LO, CLAD_HI, h)) do
        wbox(s, key .. " counter batten", M.stud, r[1], r[2], 0.052, 0.077, r[3], r[4])
      end
    end
    c = c + 0.6
  end
  layer("membrane", M.memb, 0.077, 0.079, CLAD_LO, CLAD_HI)
  layer("sheathing", M.fibre, 0.079, 0.094, CLAD_LO, 6.5)

  -- frame: studs at 600, plates, jambs and lintels; mineral wool between
  local d0, d1 = 0.094, 0.289
  a, b = span(d0, d1)
  b = math.min(b, peeled("stud"))
  local posts = {}
  local p = a
  while p < b - 0.045 do
    posts[#posts + 1] = {p, p + 0.045}
    p = p + 0.6
  end
  posts[#posts + 1] = {b - 0.045, b}
  local members = {}
  for _, o in ipairs(h) do
    members[#members + 1] = {o[1] - 0.05, o[1] - 0.005, o[3] - 0.05, o[4] + 0.005}
    members[#members + 1] = {o[2] + 0.005, o[2] + 0.05, o[3] - 0.05, o[4] + 0.005}
    members[#members + 1] = {o[1] - 0.05, o[2] + 0.05, o[4] + 0.005, o[4] + 0.2} -- lintel
    members[#members + 1] = {o[1] - 0.005, o[2] + 0.005, o[3] - 0.05, o[3] - 0.005}
  end
  local taken = {}
  for i, o in ipairs(h) do taken[i] = {o[1] - 0.05, o[2] + 0.05, o[3] - 0.05, o[4] + 0.2} end
  local plates = {{a, b, 3.08, 3.125}, {a, b, 6.45, 6.5}}
  for _, m in ipairs(members) do
    if m[2] > a and m[1] < b then
      wbox(s, key .. " frame", M.stud, math.max(m[1], a), math.min(m[2], b), d0, d1, m[3], m[4])
    end
  end
  for _, q in ipairs(plates) do
    for _, r in ipairs(cut_rects(q[1], q[2], q[3], q[4], taken)) do
      wbox(s, key .. " plate", M.stud, r[1], r[2], d0, d1, r[3], r[4])
    end
  end
  for i, q in ipairs(posts) do
    for _, r in ipairs(cut_rects(q[1], q[2], 3.125, 6.45, taken)) do
      wbox(s, key .. " stud", M.stud, r[1], r[2], d0, d1, r[3], r[4])
    end
    local n = posts[i + 1]
    if n and n[1] - q[2] > 0.02 then
      for _, r in ipairs(cut_rects(q[2], n[1], 3.125, 6.45, taken)) do
        wbox(s, key .. " mineral wool", M.wool, r[1], r[2], d0 + 0.002, d1, r[3], r[4])
      end
    end
  end
  layer("vapour", M.vb, 0.289, 0.291, 3.08, 5.9)
  for _, z in ipairs({3.3, 3.9, 4.5, 5.1, 5.68}) do
    layer("service", M.batten, 0.291, 0.319, z - 0.022, z + 0.022, 0.004)
  end
  layer("gypsum", M.gyp, 0.319, 0.332, 3.2, 5.86)
  -- insect mesh at the foot of the ventilated gap
  a, b = span(0.022, 0.077)
  wbox(s, key .. " insect mesh", M.black, a, math.min(b, peeled("batten")), 0.02, 0.079,
       CLAD_LO - 0.004, CLAD_LO)
end

-- window of the upper storey: reveal lining, aluminium frame, triple glazing, flashings
local function window(key, o, parts_n)
  local s = sides[key]
  local u0, u1, z0, z1 = o[1], o[2], o[3], o[4]
  local u1p = math.min(u1, peeled("window"))
  local function b(name, mat, a, c, d0, d1, za, zb)
    wbox(s, key .. " " .. name, mat, a, math.min(c, u1p), d0, d1, za, zb)
  end
  -- metal reveal lining, standing 30 mm proud of the cladding
  b("reveal head", M.alu, u0, u1, -0.03, 0.15, z1 - 0.004, z1)
  b("reveal sill", M.alu, u0, u1, -0.03, 0.15, z0, z0 + 0.004)
  b("reveal jamb", M.alu, u0, u0 + 0.004, -0.03, 0.15, z0 + 0.004, z1 - 0.004)
  b("reveal jamb", M.alu, u1 - 0.004, u1, -0.03, 0.15, z0 + 0.004, z1 - 0.004)
  b("reveal head nose", M.alu, u0, u1, -0.03, -0.026, z1 - 0.028, z1 - 0.004)
  local f = 0.06
  local w = (u1 - u0 - 0.008) / parts_n
  for i = 0, parts_n - 1 do
    local a, c = u0 + 0.004 + i * w, u0 + 0.004 + (i + 1) * w
    local za, zb = z0 + 0.012, z1 - 0.012
    -- frame: outer shell, thermal break, inner shell
    for _, k in ipairs({{0.15, 0.172, M.alu}, {0.172, 0.192, M.gask}, {0.192, 0.225, M.alu}}) do
      if not joint then
        b("frame head", k[3], a, c, k[1], k[2], zb - f, zb)
        b("frame sill", k[3], a, c, k[1], k[2], za, za + f)
      end
      b("frame jamb", k[3], a, a + f, k[1], k[2], za + f, zb - f)
      b("frame jamb", k[3], c - f, c, k[1], k[2], za + f, zb - f)
    end
    -- in the joint views head and sill are true profiles: chambers, polyamide bars, rebate, bead
    if joint then
      local function member(zb0, up)
        local function m(name, mat, d0, d1, h0, h1)
          local p, q = zb0 + up * h0, zb0 + up * h1
          b(name, mat, a, c, d0, d1, math.min(p, q), math.max(p, q))
        end
        local H, t = f - 0.012, 0.005
        for _, sh in ipairs({{0.15, 0.172}, {0.192, 0.225}}) do
          m("frame wall", M.alum, sh[1], sh[2], 0, t)
          m("frame wall", M.alum, sh[1], sh[2], H - t, H)
          m("frame wall", M.alum, sh[1], sh[1] + t, t, H - t)
          m("frame wall", M.alum, sh[2] - t, sh[2], t, H - t)
          m("frame web", M.alum, sh[1] + t, sh[2] - t, H * 0.46, H * 0.46 + t)
        end
        for _, z in ipairs({0.009, 0.033}) do m("polyamide bar", M.poly, 0.172, 0.192, z, z + 0.006) end
        m("thermal break foam", M.pir, 0.172, 0.192, 0.015, 0.033)
        m("glazing lip", M.alum, 0.15, 0.153, H, f)
        m("outer gasket", M.gask, 0.153, 0.158, H + 0.002, f)
        m("glazing bead", M.alum, 0.213, 0.225, H, f)
        m("inner gasket", M.gask, 0.208, 0.213, H, f)
        m("setting block", M.poly, 0.158, 0.208, H, H + 0.005)
        for _, d in ipairs({0.164, 0.186}) do
          m("spacer bar", M.inox, d, d + 0.016, H + 0.012, H + 0.019)
          m("butyl seal", M.gask, d, d + 0.016, H + 0.005, H + 0.012)
        end
      end
      member(za, 1)
      member(zb, -1)
    end
    for _, d in ipairs(view == "house" and {0.180} or {0.158, 0.180, 0.202}) do
      b("glass pane", M.glass, a + f - 0.012, c - f + 0.012, d, d + 0.006, za + f - (joint and 0.007 or 0.012),
        zb - f + (joint and 0.007 or 0.012))
    end
    for _, d in ipairs(joint and {} or {0.164, 0.186}) do
      b("glazing spacer", M.gask, a + f - 0.012, c - f + 0.012, d, d + 0.016, zb - f, zb - f + 0.012)
      b("glazing spacer", M.gask, a + f - 0.012, c - f + 0.012, d, d + 0.016, za + f - 0.012, za + f)
    end
    if not joint then
      b("glazing gasket", M.gask, a + f, c - f, 0.146, 0.158, zb - f - 0.008, zb - f)
      b("glazing gasket", M.gask, a + f, c - f, 0.146, 0.158, za + f, za + f + 0.008)
    end
    b("fixing bracket", M.steel, (a + c) / 2 - 0.04, (a + c) / 2 + 0.04, 0.225, 0.262, zb, zb + 0.005)
    b("fixing bracket", M.steel, (a + c) / 2 - 0.04, (a + c) / 2 + 0.04, 0.225, 0.230,
      zb - 0.05, zb)
  end
  b("sealing tape", M.foam, u0, u1, 0.15, 0.225, z1 - 0.012, z1 - 0.004)
  b("sealing tape", M.foam, u0, u1, 0.15, 0.225, z0 + 0.004, z0 + 0.012)
  b("inner lining head", M.paint, u0, u1, 0.225, 0.332, z1 - 0.012, z1 + 0.006)
  b("window board", M.oak, u0, u1, 0.225, 0.36, z0 - 0.008, z0 + 0.018)
  local um = u0 + (u1 - u0) * 0.17
  while um < u1 - 0.2 do
    b("sill packer", M.black, um, um + 0.08, 0.152, 0.22, z0 + 0.004, z0 + 0.012)
    b("sill anchor strap", M.steel, um + 0.1, um + 0.14, 0.225, 0.262, z0 - 0.013, z0 - 0.008)
    um = um + (u1 - u0) / 5
  end
  -- head flashing: up behind the membrane, out with a fall, down to a drip
  local function flash(name, pts)
    if key == "S" or key == "N" then
      local q = {}
      for i, p in ipairs(pts) do
        local _, y = s.at(0, p[1])
        q[i] = {y, p[2]}
      end
      prism_x(key .. " " .. name, M.zinc, u0 - 0.02, math.min(u1 + 0.02, u1p), q)
    else
      local q = {}
      for i, p in ipairs(pts) do
        local x = s.at(0, p[1])
        q[i] = {x, p[2]}
      end
      prism_y(key .. " " .. name, M.zinc, u0 - 0.02, u1 + 0.02, q)
    end
  end
  flash("head flashing upstand", {{0.0755, z1 + 0.018}, {0.077, z1 + 0.018}, {0.077, z1 + 0.11},
    {0.0755, z1 + 0.11}})
  flash("head flashing", {{-0.04, z1 + 0.004}, {0.077, z1 + 0.018}, {0.077, z1 + 0.0195},
    {-0.04, z1 + 0.0055}})
  flash("head drip", {{-0.04, z1 - 0.012}, {-0.0385, z1 - 0.012}, {-0.0385, z1 + 0.004},
    {-0.04, z1 + 0.004}})
  flash("sill flashing", {{-0.045, z0 - 0.02}, {0.15, z0 - 0.002}, {0.15, z0}, {-0.045, z0 - 0.018}})
  flash("sill drip", {{-0.045, z0 - 0.045}, {-0.0435, z0 - 0.045}, {-0.0435, z0 - 0.02},
    {-0.045, z0 - 0.02}})
end

-- floor of the upper storey: steel beams, joists, deck, soffit ------------------------------
local stair = {x0 = 1.5, x1 = 6.0, y0 = 6.6, y1 = 7.68}
local function upper_floor()
  -- slab edge: rim joist, edge insulation in the wall plane, airtight tape up the joint
  box("rim joist 60x250", M.stud, X0 + 0.332, Y0 + 0.272, 2.83, X1 - 0.332, Y0 + 0.332, 3.08)
  box("slab edge insulation", M.wool, X0 + 0.332, Y0 + 0.094, 2.83, X1 - 0.332, Y0 + 0.272, 3.08)
  box("airtight tape", M.foam, X0 + 0.332, Y0 + 0.332, 3.082, X1 - 0.332, Y0 + 0.34, 3.18)
  for _, y in ipairs({1.2, 4.5, 7.8}) do
    local x0, x1 = 1.35, 15.66
    for _, p in ipairs({{y - 0.11, y + 0.11, 2.83, 2.846}, {y - 0.006, y + 0.006, 2.846, 3.044},
        {y - 0.11, y + 0.11, 3.044, 3.06}}) do
      box("steel beam HEB 230", M.steel, x0, p[1], p[3], x1, p[2], p[4])
    end
  end
  local bays = {{Y0 + 0.332, 1.085}, {1.315, 4.385}, {4.615, 7.668}}
  local x = X0 + 0.332
  while x < X1 - 0.36 do
    for _, b in ipairs(bays) do
      local yb = b[2]
      if x + 0.06 > stair.x0 and x < stair.x1 then yb = math.min(yb, stair.y0) end
      box("floor joist 60x230", M.stud, x, b[1], 2.83, x + 0.06, yb, 3.06)
      box("acoustic wool", M.wool, x + 0.06, b[1], 2.83,
          math.min(x + 0.6, X1 - 0.332), yb, 2.93)
    end
    x = x + 0.6
  end
  for _, r in ipairs(cut_rects(X0 + 0.332, X1 - 0.332, Y0 + 0.332, Y1 - 0.332,
      {{stair.x0, stair.x1, stair.y0, stair.y1}})) do
    box("OSB deck", M.osb, r[1], r[3], 3.06, r[2], r[4], 3.082)
    box("impact insulation", M.pir, r[1], r[3], 3.082, r[2], r[4], 3.112)
    box("screed", M.screed, r[1], r[3], 3.112, r[2], r[4], 3.18)
  end
  -- oak boards
  local y, row = Y0 + 0.34, 0
  while y < Y1 - 0.34 do
    local yb = math.min(y + 0.16, Y1 - 0.34)
    local xa = X0 + 0.34
    local joints = {xa + 1.3 + (row % 3) * 0.9, xa + 5.1 + (row % 4) * 0.7,
                    xa + 9.4 + (row % 5) * 0.5, X1 - 0.34}
    for _, xb in ipairs(joints) do
      for _, r in ipairs(cut_rects(xa, xb - 0.002, y, yb - 0.002,
          {{stair.x0, stair.x1, stair.y0, stair.y1}})) do
        box("oak board", row % 2 == 0 and M.oak or M.oak2, r[1], r[3], 3.18, r[2], r[4], 3.2)
      end
      xa = xb
    end
    y, row = y + 0.16, row + 1
  end
  -- soffit under the cantilevers: larch boards on battens, over wood fibre
  local function soffit(x0, x1, y0, y1)
    box("soffit board backing", M.fibre, x0, y0, 2.802, x1, y1, 2.83)
    local xs = x0
    while xs < x1 - 0.01 do
      box("soffit batten", M.black, xs, y0, 2.77, math.min(xs + 0.05, x1), y1, 2.802)
      xs = xs + 0.6
    end
    local ys = y0
    while ys < y1 - 0.01 do
      box("soffit board", M.soffit, x0, ys, 2.748, x1, math.min(ys + 0.095, y1), 2.77)
      ys = ys + 0.103
    end
  end
  soffit(X0 + 0.03, X1 - 0.03, Y0 + 0.03, 1.08)
  soffit(13.02, X1 - 0.03, 1.08, Y1 - 0.03)
  -- ceiling boards inside the living room
  for _, r in ipairs(cut_rects(0.33, 12.7, 1.32, 7.68, {{stair.x0, stair.x1, stair.y0, stair.y1}})) do
    box("ceiling board", M.paint, r[1], r[3], 2.77, r[2], r[4], 2.8)
  end
  for _, x in ipairs({2.0, 4.4, 6.8, 9.2, 11.6}) do
    for _, yy in ipairs({2.2, 6.2}) do
      rod("downlight trim", M.black, vec3(x, yy, 2.755), vec3(x, yy, 2.77), 0.055, 0.04)
      rod("downlight lens", M.lamp, vec3(x, yy, 2.762), vec3(x, yy, 2.77), 0.04)
    end
  end
end

-- flat roof: joists, deck, vapour barrier, insulation to fall, membrane, gravel, parapet ----
local function roof_edge(key)
  local s = sides[key]
  local a, b = s.u0, s.u1
  local function run(name, mat, pts)
    if key == "S" or key == "N" then
      local q = {}
      for i, p in ipairs(pts) do
        local _, y = s.at(0, p[1])
        q[i] = {y, p[2]}
      end
      prism_x(key .. " " .. name, mat, a, math.min(b, peeled(name)), q)
    else
      local q = {}
      for i, p in ipairs(pts) do
        local x = s.at(0, p[1])
        q[i] = {x, p[2]}
      end
      prism_y(key .. " " .. name, mat, a + 0.33, b - 0.33, q)
    end
  end
  -- parapet capping board cut to fall inwards, then the folded metal coping with two drips
  run("parapet plate", M.stud, {{0.0, 6.56}, {0.34, 6.56}, {0.34, 6.595}, {0.0, 6.62}})
  run("separation layer", M.foam, {{0.0, 6.622}, {0.34, 6.597}, {0.34, 6.599}, {0.0, 6.624}})
  run("coping", M.zinc, {{-0.035, 6.627}, {0.37, 6.598}, {0.37, 6.601}, {-0.035, 6.63}})
  run("coping drip outer", M.zinc, {{-0.035, 6.575}, {-0.032, 6.575}, {-0.032, 6.627}, {-0.035, 6.627}})
  run("coping kick", M.zinc, {{-0.047, 6.563}, {-0.045, 6.561}, {-0.032, 6.575}, {-0.035, 6.576}})
  run("coping drip inner", M.zinc, {{0.367, 6.555}, {0.37, 6.555}, {0.37, 6.598}, {0.367, 6.598}})
  run("coping clip", M.inox, {{0.0, 6.6}, {-0.028, 6.58}, {-0.028, 6.578}, {0.0, 6.597}})
  run("membrane upturn", M.roofm, {{0.332, 6.37}, {0.336, 6.37}, {0.336, 6.594}, {0.332, 6.594}})
  run("angle fillet", M.wool, {{0.336, 6.37}, {0.386, 6.37}, {0.336, 6.42}})
end

local function roof()
  local x = X0 + 0.332
  while x < X1 - 0.36 do
    box("roof joist 60x220", M.stud, x, Y0 + 0.332, 5.88, x + 0.06, Y1 - 0.332, 6.1)
    box("roof wool", M.wool, x + 0.06, Y0 + 0.332, 5.9, math.min(x + 0.6, X1 - 0.332),
        Y1 - 0.332, 6.02)
    x = x + 0.6
  end
  local x0, x1, y0, y1 = X0 + 0.332, X1 - 0.332, Y0 + 0.332, Y1 - 0.332
  local function sheet(name, mat, z0, z1)
    box(name, mat, x0, y0, z0, math.min(x1, peeled(name)), y1, z1)
  end
  sheet("ceiling gypsum", M.paint, 5.86, 5.875)
  sheet("ceiling vapour barrier", M.vb, 5.877, 5.88)
  sheet("roof deck OSB", M.osb, 6.1, 6.125)
  sheet("roof vapour barrier", M.vb, 6.125, 6.129)
  sheet("insulation lower", M.pir, 6.129, 6.245)
  sheet("insulation to fall", M.pir, 6.247, 6.355)
  sheet("roof membrane", M.roofm, 6.355, 6.362)
  sheet("protection fleece", M.memb, 6.362, 6.37)
  if view ~= "joint" and view ~= "detail" then
    for _, r in ipairs(cut_rects(x0 + 0.06, x1 - 0.06, y0 + 0.06, y1 - 0.06, {{13.2, 13.8, 6.2, 6.8}})) do
      box("gravel", M.gravel, r[1], r[3], 6.37, r[2], r[4], 6.42)
    end
  else
    box("gravel bed", M.gravel, x0 + 0.06, y0 + 0.06, 6.37, math.min(x1, peeled("gravel")), y1, 6.385)
  end
  -- loose pebbles: along the edge, or across the whole slice of the joint
  local n = 0
  local px0, px1, py0, py1 = x0 + 0.07, x1 - 0.07, y0 + 0.07, y0 + 0.5
  if joint then px0, px1, py1 = clip.x0, peeled("gravel"), clip.y1 end
  local step = joint and 0.033 or 0.11
  local gy = py0
  while gy < py1 - 0.02 do
    local gx = px0 + 0.015
    while gx < px1 - 0.015 do
      n = n + 1
      local h = math.abs(math.sin(n * 12.9898) * 43758.5453) % 1
      local k = math.abs(math.sin(n * 78.233) * 24634.6345) % 1
      local r = step * (0.32 + 0.18 * h)
      local cx, cy = gx + (k - 0.5) * step * 0.4, gy + (h - 0.5) * step * 0.4
      local z = (joint and 6.385 or 6.42) - 0.004
      local pts = {}
      for i = 0, 6 do
        local an = i * math.pi * 2 / 7 + h * 3
        local rr = r * (0.8 + 0.35 * (math.abs(math.sin(n * 3.1 + i * 7.7)) % 1))
        pts[#pts + 1] = {cx + rr * math.cos(an), cy + rr * math.sin(an)}
      end
      prism_z("pebble", h > 0.5 and M.pebble or M.pebble2, z, z + r * (0.7 + 0.6 * k), pts)
      gx = gx + step
    end
    gy = gy + step * 0.9
  end
  -- roof outlet: flange, gully pipe and a leaf guard of bars
  local c = vec3(13.5, 6.5, 6.355)
  rod("outlet flange", M.inox, c, c + vec3(0, 0, 0.012), 0.19, 0.06)
  rod("outlet pipe", M.black, c - vec3(0, 0, 0.3), c, 0.06, 0.054)
  for i = 0, 17 do
    local a = i * math.pi / 9
    local d = vec3(math.cos(a), math.sin(a), 0)
    rod("leaf guard bar", M.inox, c + d * 0.13 + vec3(0, 0, 0.012), c + d * 0.09 + vec3(0, 0, 0.11), 0.004)
  end
  rod("leaf guard cap", M.inox, c + vec3(0, 0, 0.11), c + vec3(0, 0, 0.118), 0.098)
  for _, key in ipairs({"S", "N", "W", "E"}) do roof_edge(key) end
end

-- ground storey: board-marked concrete, insulation, lining ---------------------------------
local function board_face(name, x0, y0, x1, y1, z0, z1, axis, out)
  -- thin shutter boards of 120 mm, each a little proud or shy, on the concrete core
  local z, i = z0, 0
  while z < z1 - 0.01 do
    local zt = math.min(z + 0.117, z1)
    local t = 0.012 + ((i * 7) % 5) * 0.0022
    local mat = (i * 3) % 4 == 0 and M.conc2 or M.conc
    if axis == "x" then
      box(name, mat, x0, out > 0 and y0 or y0 - t, z, x1, out > 0 and y0 + t or y0, zt)
    else
      box(name, mat, out > 0 and x0 or x0 - t, y0, z, out > 0 and x0 + t or x0, y1, zt)
    end
    z, i = z + 0.12, i + 1
  end
end

local function base()
  box("ground slab", M.core, 0, 1.3, -0.4, 12.7, 7.7, -0.12)
  box("floor insulation", M.pir, 0.3, 1.32, -0.12, 12.7, 7.7, -0.07)
  box("floor screed", M.screed, 0.3, 1.32, -0.07, 12.7, 7.7, -0.02)
  local y, row = 1.32, 0
  while y < 7.68 do
    local yb = math.min(y + 0.18, 7.7)
    local xa = 0.3
    for _, xb in ipairs({1.9 + (row % 3) * 0.8, 6.0 + (row % 4) * 0.6, 9.7 + (row % 5) * 0.4, 12.7}) do
      if view ~= "plan" then box("oak board", row % 2 == 0 and M.oak or M.oak2, xa, y, -0.02, xb - 0.002, yb - 0.002, 0) end
      xa = xb
    end
    y, row = y + 0.18, row + 1
  end
  box("footing", M.core, -0.1, -0.1, -0.9, 3.1, 0.4, -0.4)
  -- walls: concrete core 250, shutter boards outside, lined inside
  box("west wall core", M.core, 0.016, 0.016, -0.4, 0.27, 7.984, 2.8)
  box("north wall core", M.core, 0.27, 7.73, -0.4, 12.73, 7.984, 2.8)
  box("east wall core", M.core, 12.73, 4.6, -0.4, 12.984, 7.984, 2.8)
  box("south wall core", M.core, 0.27, 0.016, -0.4, 2.984, 0.27, 2.8)
  box("south return core", M.core, 2.73, 0.27, -0.4, 2.984, 1.3, 2.8)
  box("west roof slab", M.core, 0.016, 0.27, 2.8, 0.98, 7.984, 2.98)
  box("west roof coping", M.zinc, -0.04, -0.04, 2.98, 0.99, 8.04, 2.995)
  board_face("shutter board S", 0, 0.016, 3.0, 0.016, -0.4, 2.98, "x", -1)
  board_face("shutter board W", 0.016, 0.016, 0.016, 7.984, -0.4, 2.98, "y", -1)
  board_face("shutter board E", 12.984, 4.6, 12.984, 7.984, -0.4, 2.77, "y", 1)
  board_face("shutter board return", 2.984, 0.016, 2.984, 1.3, -0.4, 2.75, "y", 1)
  for _, z in ipairs({0.3, 1.5, 2.7}) do -- tie holes
    for _, x in ipairs({0.6, 1.8}) do
      rod("tie hole plug", M.black, vec3(x, -0.008, z), vec3(x, 0.01, z), 0.018)
    end
  end
  box("west lining", M.paint, 0.27, 0.27, 0, 0.3, 7.73, 2.77)
  box("north lining", M.paint, 0.3, 7.7, 0, 12.7, 7.73, 2.77)
  box("east lining", M.paint, 12.7, 4.6, 0, 12.73, 7.7, 2.77)
  box("south lining", M.paint, 0.3, 0.27, 0, 2.7, 0.3, 2.77)
  box("return lining", M.paint, 2.7, 0.3, 0, 2.73, 1.3, 2.77)
  -- entrance door in the concrete gable
  box("entrance door frame", M.alu, 0.78, -0.012, 0, 2.02, 0.004, 2.36)
  box("entrance door leaf", M.larch3, 0.84, -0.03, 0.03, 1.96, -0.012, 2.3)
  for i = 1, 9 do box("door groove", M.black, 0.84 + i * 0.112, -0.032, 0.03, 0.845 + i * 0.112, -0.03, 2.3) end
  rod("door pull", M.inox, vec3(1.82, -0.075, 0.8), vec3(1.82, -0.075, 1.6), 0.016)
  for _, z in ipairs({0.88, 1.52}) do rod("door pull post", M.inox, vec3(1.82, -0.075, z), vec3(1.82, -0.03, z), 0.009) end
end

-- sliding glazing: three leaves on two tracks, threshold with drainage slot -----------------
local function leaf(name, a, c, y, z0, z1)
  local f = 0.055
  for _, k in ipairs({{y, y + 0.02, M.alu}, {y + 0.02, y + 0.035, M.gask}, {y + 0.035, y + 0.06, M.alu}}) do
    box(name .. " rail", k[3], a, k[1], z1 - f, c, k[2], z1)
    box(name .. " rail", k[3], a, k[1], z0, c, k[2], z0 + 0.075)
    box(name .. " stile", k[3], a, k[1], z0 + 0.075, a + f, k[2], z1 - f)
    box(name .. " stile", k[3], c - f, k[1], z0 + 0.075, c, k[2], z1 - f)
  end
  for _, d in ipairs(view == "house" and {0.027} or {0.012, 0.042}) do
    box(name .. " glass", M.glass, a + f - 0.01, y + d, z0 + 0.065, c - f + 0.01, y + d + 0.006, z1 - f + 0.01)
  end
  rod(name .. " handle", M.inox, vec3(c - 0.03, y - 0.045, 0.85), vec3(c - 0.03, y - 0.045, 1.25), 0.012)
  for _, z in ipairs({0.9, 1.2}) do
    rod(name .. " handle post", M.inox, vec3(c - 0.03, y - 0.045, z), vec3(c - 0.03, y, z), 0.007)
  end
end

local function sliding_doors()
  local x0, x1 = 3.0, 12.72
  box("threshold", M.alu, x0, 1.14, -0.11, x1, 1.34, -0.012)
  for _, y in ipairs({1.165, 1.245}) do
    box("track", M.inox, x0 + 0.05, y + 0.024, -0.012, x1 - 0.05, y + 0.036, 0.006)
  end
  box("drain slot grating", M.black, x0, 1.07, -0.035, x1, 1.14, -0.03)
  for i = 0, 190 do
    box("grating bar", M.inox, x0 + 0.02 + i * 0.051, 1.07, -0.03, x0 + 0.032 + i * 0.051, 1.14, -0.018)
  end
  box("door head", M.alu, x0, 1.15, 2.66, x1, 1.33, 2.748)
  box("door jamb", M.alu, x0, 1.15, -0.012, x0 + 0.06, 1.33, 2.66)
  box("door jamb", M.alu, x1 - 0.06, 1.15, -0.012, x1, 1.33, 2.66)
  local w = (x1 - x0 - 0.12) / 3
  local a = x0 + 0.06
  leaf("fixed leaf", a, a + w + 0.03, 1.245, 0.008, 2.66)
  leaf("sliding leaf", a + w - 0.03 - door_open, a + 2 * w - door_open, 1.165, 0.008, 2.66)
  leaf("fixed leaf east", a + 2 * w - 0.03, x1 - 0.06, 1.245, 0.008, 2.66)
  box("corner pier", M.core, 12.73, 1.15, -0.4, 12.95, 1.33, 2.75)
  -- east side of the living room: full-height fixed glazing
  for _, p in ipairs({{1.33, 2.97}, {2.97, 4.6}}) do
    for _, q in ipairs({{-0.012, 0.06}, {2.68, 2.748}}) do
      box("east frame rail", M.alu, 12.8, p[1], q[1], 12.88, p[2], q[2])
    end
    box("east frame stile", M.alu, 12.8, p[1], 0.06, 12.88, p[1] + 0.05, 2.68)
    box("east frame stile", M.alu, 12.8, p[2] - 0.05, 0.06, 12.88, p[2], 2.68)
    for _, x in ipairs(view == "house" and {12.835} or {12.815, 12.855}) do
      box("east glass", M.glass, x, p[1] + 0.04, 0.05, x + 0.006, p[2] - 0.04, 2.69)
    end
  end
end

-- terrace: larch decking on joists on adjustable pads ---------------------------------------
local function terrace()
  local x0, x1, y0, y1 = 3.05, 14.2, -3.6, 1.06
  local x = x0 + 0.02
  local jx = {}
  while x < x1 - 0.05 do
    jx[#jx + 1] = x
    if view ~= "plan" then box("deck joist 45x145", M.batten, x, y0 + 0.04, -0.2, x + 0.045, y1, -0.055) end
    for _, y in ipairs(view == "plan" and {} or {y0 + 0.3, -1.7, y1 - 0.3}) do
      rod("pedestal base", M.black, vec3(x + 0.022, y, -0.36), vec3(x + 0.022, y, -0.345), 0.09)
      rod("pedestal thread", M.black, vec3(x + 0.022, y, -0.345), vec3(x + 0.022, y, -0.215), 0.022)
      rod("pedestal head", M.black, vec3(x + 0.022, y, -0.215), vec3(x + 0.022, y, -0.2), 0.065)
    end
    x = x + 0.45
  end
  local y, i = y0, 0
  while y < y1 - 0.05 do
    local w = math.min(0.14, y1 - y)
    box("deck board", i % 3 == 1 and M.larch3 or M.deck, x0, y, -0.055, x1, y + w, -0.027)
    for _, j in ipairs(view == "plan" and {} or jx) do
      for _, dy in ipairs({0.028, w - 0.028}) do
        rod("deck screw", M.inox, vec3(j + 0.022, y + dy, -0.04), vec3(j + 0.022, y + dy, -0.0262), 0.0045)
      end
    end
    y, i = y + 0.146, i + 1
  end
  box("deck fascia", M.deck, x0, y0 - 0.025, -0.24, x1, y0 - 0.003, -0.027)
  box("deck fascia side", M.deck, x1 + 0.003, y0 - 0.025, -0.24, x1 + 0.025, y1, -0.027)
  box("gravel bed", M.gravel, x0 - 0.3, y0 - 0.45, -0.46, x1 + 0.4, 1.3, -0.36)
end

-- open stair: oak treads on a steel spine, frameless glass held by clamps --------------------
local function stairs()
  local n, rise = 17, 3.2 / 17
  local going = 0.27
  local sx = stair.x0 + 0.02
  local y0, y1 = 6.66, 7.68
  for i = 1, n - 1 do
    local x, z = sx + (i - 1) * going, i * rise
    prism_z("oak tread", M.oak, z - 0.05, z, rrect(x, y0, x + going + 0.02, y1, 0.008))
    box("tread saddle", M.black, x + 0.06, 7.07, z - 0.075, x + 0.2, 7.27, z - 0.05)
  end
  local a, b = vec3(sx + 0.05, 7.17, 0.03), vec3(sx + (n - 1) * going + 0.05, 7.17, 3.2 - 0.17)
  if seen(3.7, 7.17, 1.5) then
    part("stair spine 200x100", extrude(profile.rhs(0.2, 0.1, 0.008), a, b), M.black)
  end
  -- glass in three panels along the open edge, clamped to every third tread
  local m = rise / going
  local function zl(x) return (x - sx) * m end
  local seg = (n - 1) * going / 3
  for k = 0, 2 do
    local xa, xb = sx + k * seg + 0.008, sx + (k + 1) * seg - 0.008
    prism_y("balustrade glass", M.glass, 6.628, 6.644,
      {{xa, zl(xa) - 0.14}, {xb, zl(xb) - 0.14}, {xb, zl(xb) + 1.08}, {xa, zl(xa) + 1.08}})
    for _, f in ipairs({0.2, 0.8}) do
      local x = xa + f * (xb - xa)
      local z = (math.floor((x - sx) / going) + 1) * rise - 0.025
      rod("clamp stand-off", M.inox, vec3(x, 6.644, z), vec3(x, 6.66, z), 0.018)
      rod("clamp disc", M.inox, vec3(x, 6.614, z), vec3(x, 6.628, z), 0.028)
      rod("clamp screw", M.black, vec3(x, 6.608, z), vec3(x, 6.614, z), 0.007)
    end
  end
  local h0, h1 = vec3(sx, 6.636, zl(sx) + 1.1), vec3(sx + (n - 1) * going, 6.636, zl(sx + (n - 1) * going) + 1.1)
  if seen(3.7, 6.636, 2.5) then part("handrail", extrude(profile.circle(0.024), h0, h1), M.oak) end
  -- guard at the well upstairs
  prism_y("well guard glass", M.glass, 6.57, 6.586, {{stair.x0, 3.1}, {stair.x1 - 0.3, 3.1}, {stair.x1 - 0.3, 4.3}, {stair.x0, 4.3}})
  for _, x in ipairs({1.8, 2.8, 3.8, 4.8}) do
    box("guard clamp", M.inox, x, 6.55, 3.2, x + 0.08, 6.606, 3.29)
  end
end

-- furniture -----------------------------------------------------------------------------------
local function bar_handle(x0, x1, y, z)
  rod("handle bar", M.black, vec3(x0, y - 0.032, z), vec3(x1, y - 0.032, z), 0.006)
  for _, x in ipairs({x0 + 0.02, x1 - 0.02}) do
    rod("handle post", M.black, vec3(x, y - 0.032, z), vec3(x, y, z), 0.005)
  end
end

local function kitchen()
  local y, yb = 7.06, 7.68
  box("plinth", M.carcass, 6.5, y + 0.06, 0, 10.7, yb, 0.1)
  box("carcass", M.carcass, 6.5, y + 0.02, 0.1, 10.7, yb, 0.87)
  for i = 0, 6 do
    local x = 6.5 + i * 0.6
    if i % 3 == 1 then -- drawer stack
      for _, r in ipairs({{0.103, 0.39}, {0.393, 0.63}, {0.633, 0.868}}) do
        box("drawer front", M.front, x + 0.002, y, r[1], x + 0.598, y + 0.019, r[2])
        bar_handle(x + 0.18, x + 0.42, y, r[2] - 0.045)
      end
    else
      box("door front", M.front, x + 0.002, y, 0.103, x + 0.598, y + 0.019, 0.868)
      bar_handle(x + 0.18, x + 0.42, y, 0.82)
    end
  end
  -- worktop in four pieces round the sink
  local top = 0.9
  box("worktop", M.stone, 6.48, y - 0.02, 0.87, 7.4, yb, top)
  box("worktop", M.stone, 8.1, y - 0.02, 0.87, 10.72, yb, top)
  box("worktop", M.stone, 7.4, y - 0.02, 0.87, 8.1, y + 0.09, top)
  box("worktop", M.stone, 7.4, y + 0.49, 0.87, 8.1, yb, top)
  box("sink bottom", M.inox, 7.4, y + 0.09, 0.71, 8.1, y + 0.49, 0.714)
  for _, r in ipairs({{7.4, y + 0.09, 7.403, y + 0.49}, {8.097, y + 0.09, 8.1, y + 0.49},
      {7.403, y + 0.09, 8.097, y + 0.093}, {7.403, y + 0.487, 8.097, y + 0.49}}) do
    box("sink wall", M.inox, r[1], r[2], 0.714, r[3], r[4], 0.897)
  end
  if seen(7.75, 7.6, 1.1) then
    part("tap", sweep(polyline({vec3(7.75, 7.6, top), vec3(7.75, 7.6, 1.2), vec3(7.75, 7.57, 1.25),
      vec3(7.75, 7.5, 1.265), vec3(7.75, 7.43, 1.24), vec3(7.75, 7.41, 1.19)}), profile.circle(0.013)), M.inox)
  end
  box("tap lever", M.inox, 7.765, 7.585, 1.0, 7.84, 7.61, 1.012)
  box("hob glass", M.black, 9.3, y + 0.08, top, 10.1, y + 0.56, top + 0.006)
  for _, c in ipairs({{9.5, y + 0.2}, {9.9, y + 0.2}, {9.5, y + 0.44}, {9.9, y + 0.44}}) do
    rod("hob ring", M.steel, vec3(c[1], c[2], top + 0.002), vec3(c[1], c[2], top + 0.008), 0.09, 0.085)
  end
  box("splashback", M.stone, 6.48, 7.68, top, 10.72, 7.7, 1.5)
  box("open shelf", M.oak, 6.5, 7.45, 1.78, 9.0, 7.7, 1.81)
  for i = 0, 7 do
    local x = 6.7 + i * 0.3
    rod("jar", i % 2 == 0 and M.white or M.stone, vec3(x, 7.57, 1.81), vec3(x, 7.57, 1.93 + (i % 3) * 0.04), 0.055, 0.048)
  end
  box("extractor hood", M.black, 9.25, 7.35, 1.6, 10.15, 7.7, 1.66)
  box("extractor duct", M.black, 9.55, 7.5, 1.66, 9.85, 7.7, 2.77)
  -- tall units with oven
  box("tall carcass", M.carcass, 10.72, y + 0.02, 0, 12.5, yb, 2.3)
  for i, x in ipairs({10.72, 11.32, 11.92}) do
    if i == 2 then
      box("tall front low", M.front, x + 0.002, y, 0.1, x + 0.578, y + 0.019, 0.7)
      box("oven fascia", M.black, x + 0.002, y, 0.703, x + 0.578, y + 0.019, 1.3)
      bar_handle(x + 0.08, x + 0.5, y, 1.22)
      box("tall front high", M.front, x + 0.002, y, 1.303, x + 0.578, y + 0.019, 2.298)
    else
      box("tall front", M.front, x + 0.002, y, 0.1, x + 0.578, y + 0.019, 2.298)
      bar_handle(x + 0.14, x + 0.44, y, 1.1)
    end
  end
  -- island with waterfall ends
  box("island plinth", M.carcass, 7.36, 5.26, 0, 9.64, 5.94, 0.1)
  box("island carcass", M.carcass, 7.34, 5.22, 0.1, 9.66, 6.04, 0.87)
  for i = 0, 3 do
    local x = 7.34 + i * 0.58
    box("island front", M.larch2, x + 0.002, 5.2, 0.103, x + 0.578, 5.219, 0.868)
    bar_handle(x + 0.17, x + 0.41, 5.2, 0.82)
  end
  box("island top", M.stone, 7.28, 5.0, 0.87, 9.72, 6.08, 0.91)
  box("waterfall end", M.stone, 7.28, 5.0, 0, 7.32, 6.08, 0.87)
  box("waterfall end", M.stone, 9.68, 5.0, 0, 9.72, 6.08, 0.87)
  for _, x in ipairs({7.8, 8.5, 9.2}) do
    rod("stool seat", M.oak, vec3(x, 4.8, 0.63), vec3(x, 4.8, 0.67), 0.17)
    for i = 0, 3 do
      local an = i * math.pi / 2 + math.pi / 4
      local d = vec3(math.cos(an), math.sin(an), 0)
      rod("stool leg", M.black, vec3(x, 4.8, 0.0) + d * 0.19, vec3(x, 4.8, 0.63) + d * 0.12, 0.012)
    end
    rod("stool foot ring", M.black, vec3(x, 4.8, 0.24), vec3(x, 4.8, 0.252), 0.17, 0.158)
  end
end

local function chair(x, y, dir) -- dir: +1 faces north, -1 faces south
  local function b(name, mat, a0, b0, z0, a1, b1, z1)
    box(name, mat, x + a0, y + math.min(b0 * dir, b1 * dir), z0, x + a1, y + math.max(b0 * dir, b1 * dir), z1)
  end
  for _, lx in ipairs({-0.22, 0.185}) do
    b("chair leg", M.oak, lx, -0.22, 0, lx + 0.035, -0.185, 0.86)
    b("chair leg", M.oak, lx, 0.18, 0, lx + 0.035, 0.215, 0.43)
    b("chair side rail", M.oak, lx + 0.005, -0.185, 0.38, lx + 0.03, 0.18, 0.43)
  end
  b("chair seat", M.fabric2, -0.23, -0.19, 0.43, 0.23, 0.23, 0.47)
  b("chair back rail", M.oak, -0.185, -0.215, 0.74, 0.185, -0.19, 0.86)
  b("chair back rail", M.oak, -0.185, -0.215, 0.58, 0.185, -0.19, 0.62)
end

local function pendant(x, y, z)
  rod("lamp cord", M.black, vec3(x, y, z + 0.2), vec3(x, y, 2.77), 0.003)
  rod("ceiling rose", M.black, vec3(x, y, 2.75), vec3(x, y, 2.77), 0.045)
  if seen(x, y, z) then
    part("lamp shade", revolve_axis({{0.02, 0.2}, {0.06, 0.19}, {0.15, 0.1}, {0.19, 0.0}, {0.183, 0.0},
      {0.144, 0.096}, {0.055, 0.183}, {0.02, 0.192}}, vec3(x, y, z), vec3(x, y, z + 1)), M.lamp)
  end
  rod("lamp bulb", M.white, vec3(x, y, z + 0.06), vec3(x, y, z + 0.13), 0.035)
end

local function living()
  -- dining table by the glazing
  prism_z("table top", M.oak, 0.715, 0.75, rrect(7.3, 2.5, 10.1, 3.55, 0.09))
  for _, p in ipairs({{7.45, 2.65}, {9.89, 2.65}, {7.45, 3.34}, {9.89, 3.34}}) do
    box("table leg", M.oak, p[1], p[2], 0, p[1] + 0.06, p[2] + 0.06, 0.715)
  end
  box("table apron", M.oak, 7.51, 2.665, 0.64, 9.89, 2.69, 0.715)
  box("table apron", M.oak, 7.51, 3.355, 0.64, 9.89, 3.38, 0.715)
  for _, x in ipairs({7.85, 8.7, 9.55}) do chair(x, 2.35, 1) chair(x, 3.72, -1) end
  for _, x in ipairs({7.9, 8.7, 9.5}) do pendant(x, 3.02, 1.55) end
  rod("bowl", M.white, vec3(8.7, 3.02, 0.75), vec3(8.7, 3.02, 0.82), 0.16, 0.145)
  -- sitting area: rug, sofa with cushions, low table, floor lamp
  prism_z("rug", M.rug, 0, 0.012, rrect(3.35, 2.0, 6.3, 4.75, 0.05))
  for _, x in ipairs({3.5, 6.0}) do
    for _, y in ipairs({4.05, 4.8}) do box("sofa foot", M.black, x, y, 0, x + 0.06, y + 0.06, 0.1) end
  end
  prism_z("sofa base", M.fabric, 0.1, 0.3, rrect(3.45, 3.98, 6.15, 4.9, 0.06))
  for i = 0, 2 do
    local x = 3.66 + i * 0.77
    prism_z("seat cushion", M.fabric, 0.3, 0.46, rrect(x, 3.99, x + 0.755, 4.66, 0.07))
    prism_x("back cushion", M.fabric, x + 0.01, x + 0.745,
      {{4.5, 0.47}, {4.68, 0.46}, {4.84, 0.86}, {4.81, 0.92}, {4.72, 0.93}, {4.66, 0.88}})
  end
  prism_z("sofa arm", M.fabric, 0.3, 0.62, rrect(3.45, 3.98, 3.65, 4.9, 0.08))
  prism_z("sofa arm", M.fabric, 0.3, 0.62, rrect(5.98, 3.98, 6.15, 4.9, 0.08))
  box("sofa back", M.fabric, 3.65, 4.84, 0.3, 5.98, 4.9, 0.8)
  prism_z("coffee table top", M.larch3, 0.32, 0.355, rrect(4.2, 2.7, 5.5, 3.4, 0.3))
  for _, p in ipairs({{4.4, 2.85}, {5.3, 2.85}, {4.4, 3.25}, {5.3, 3.25}}) do
    rod("coffee table leg", M.black, vec3(p[1], p[2], 0.012), vec3(p[1], p[2], 0.32), 0.016)
  end
  box("book", M.stone, 4.55, 2.9, 0.355, 4.85, 3.12, 0.385)
  box("book", M.front, 4.57, 2.92, 0.385, 4.82, 3.1, 0.41)
  rod("floor lamp foot", M.black, vec3(3.3, 4.9, 0), vec3(3.3, 4.9, 0.025), 0.14)
  rod("floor lamp stem", M.black, vec3(3.3, 4.9, 0.025), vec3(3.3, 4.9, 1.55), 0.011)
  rod("floor lamp shade", M.lamp, vec3(3.3, 4.9, 1.45), vec3(3.3, 4.9, 1.75), 0.17, 0.165)
  -- oak bookcase with books and two framed pieces on the west wall
  for _, y in ipairs({2.0, 2.9, 3.8, 4.7}) do box("bookcase upright", M.oak, 0.3, y, 0, 0.62, y + 0.03, 2.2) end
  local shades = {M.fabric2, M.front, M.stone, M.larch3, M.fabric, M.carcass}
  for level = 0, 5 do
    local z = 0.06 + level * 0.42
    box("bookcase shelf", M.oak, 0.3, 2.03, z, 0.62, 2.9, z + 0.025)
    box("bookcase shelf", M.oak, 0.3, 2.93, z, 0.62, 3.8, z + 0.025)
    box("bookcase shelf", M.oak, 0.3, 3.83, z, 0.62, 4.7, z + 0.025)
    if level < 5 then
      local y, n = 2.08, level * 3
      while y < 4.6 do
        local t = 0.028 + (n % 4) * 0.008
        local h = 0.22 + ((n * 7) % 5) * 0.022
        local clear = y + t < 2.88 or (y > 2.95 and y + t < 3.78) or y > 3.85
        if clear and (n % 11) < 8 then
          box("book spine", shades[n % #shades + 1], 0.36, y, z + 0.025, 0.56, y + t - 0.003, z + 0.025 + h)
        end
        y, n = y + t, n + 1
      end
    end
  end
  for _, f in ipairs({{5.15, 5.95, 0.95, 2.0}, {6.1, 6.6, 1.3, 1.95}}) do
    box("picture frame", M.black, 0.3, f[1], f[3], 0.325, f[2], f[4])
    box("picture mount", M.white, 0.325, f[1] + 0.03, f[3] + 0.03, 0.331, f[2] - 0.03, f[4] - 0.03)
    box("picture print", M.fabric2, 0.331, f[1] + 0.12, f[3] + 0.14, 0.337, f[2] - 0.12, f[4] - 0.14)
  end
  -- sideboard on the east wall
  box("sideboard", M.larch3, 12.25, 4.9, 0.14, 12.7, 6.7, 0.66)
  for i = 0, 2 do
    box("sideboard front", M.larch2, 12.232, 4.9 + i * 0.6 + 0.002, 0.143, 12.25, 4.9 + i * 0.6 + 0.598, 0.657)
  end
  for _, y in ipairs({4.95, 6.6}) do box("sideboard leg", M.black, 12.3, y, 0, 12.34, y + 0.04, 0.14) end
end

local function upstairs()
  -- partitions with lining, a bed, a desk and a wardrobe
  for _, x in ipairs({6.3, 10.0}) do
    box("partition", M.paint, x, Y0 + 0.332, 3.2, x + 0.1, 4.6, 5.86)
  end
  box("bed base", M.oak, 11.4, 2.6, 3.32, 13.4, 4.8, 3.52)
  prism_z("mattress", M.white, 3.52, 3.72, rrect(11.45, 2.65, 13.35, 4.75, 0.08))
  prism_z("duvet", M.fabric, 3.72, 3.8, rrect(11.42, 2.6, 13.38, 4.1, 0.1))
  for _, x in ipairs({11.6, 12.5}) do
    prism_z("pillow", M.white, 3.72, 3.84, rrect(x, 4.2, x + 0.7, 4.65, 0.14))
  end
  box("headboard", M.larch3, 11.2, 4.8, 3.2, 13.6, 4.87, 4.3)
  box("desk top", M.oak, 4.0, 0.0, 3.92, 5.8, 0.7, 3.95)
  for _, x in ipairs({4.05, 5.71}) do box("desk side", M.oak, x, 0.05, 3.2, x + 0.04, 0.65, 3.92) end
  chair(4.9, 1.0, -1)
  for i = 0, 3 do
    box("wardrobe door", M.front, 6.4 + i * 0.6, 4.0, 3.25, 6.4 + i * 0.6 + 0.596, 4.02, 5.6)
    bar_handle(6.9 + i * 0.6, 6.92 + i * 0.6, 4.0, 4.3)
  end
  box("wardrobe carcass", M.carcass, 6.4, 4.02, 3.2, 8.8, 4.6, 5.62)
  if view == "house" then -- linen curtains behind the upper windows
    for _, c in ipairs({{3.3, 4.2}, {7.4, 8.3}, {10.5, 11.6}, {14.0, 15.1}}) do
      local x = c[1]
      while x < c[2] do
        local yy = Y0 + 0.5 + 0.04 * math.sin(x * 41)
        rod("curtain fold", M.fabric, vec3(x, yy, 3.21), vec3(x, yy, 5.72), 0.043)
        x = x + 0.072
      end
      box("curtain track", M.alu, c[1] - 0.05, Y0 + 0.45, 5.73, c[2] + 0.05, Y0 + 0.55, 5.76)
    end
  end
end

-- assembly ------------------------------------------------------------------------------------
-- stage 1..4 builds one share of the house, so each run stays inside the script limits
-- garden: soft slope, walls, paving, water, planting and the facade fittings ------------------
local seed = 7
local function rnd(a, b)
  seed = (seed * 16807) % 2147483647
  return a + (b - a) * (seed / 2147483647)
end
local slope = {{-200, -0.9}, {-40, -0.85}, {-18, -0.68}, {-10, -0.56}, {-5, -0.47}, {-2, -0.38}, {1, -0.2}, {4, 0.15},
  {7, 0.62}, {10, 1.02}, {14, 1.36}, {20, 1.52}, {40, 1.6}, {200, 1.7}}
local function height(y)
  for i = 2, #slope do
    local a, b = slope[i - 1], slope[i]
    if y <= b[1] then return a[2] + (b[2] - a[2]) * (y - a[1]) / (b[1] - a[1]) end
  end
  return slope[#slope][2]
end
local function profile_between(y0, y1)
  local pts = {{y0, -1.3}, {y1, -1.3}, {y1, height(y1)}}
  for i = #slope, 1, -1 do
    local p = slope[i]
    if p[1] > y0 and p[1] < y1 then pts[#pts + 1] = {p[1], p[2]} end
  end
  pts[#pts + 1] = {y0, height(y0)}
  return pts
end

local function ground()
  local turf = M.grass
  prism_x("ground", turf, -220, -0.55, profile_between(-200, 200))
  prism_x("ground", turf, 14.85, 240, profile_between(-200, 200))
  prism_x("ground", turf, -0.55, 14.85, profile_between(-200, -5))
  prism_x("ground", turf, -0.55, 14.85, profile_between(8.65, 200))
  box("ground", M.soil, -0.55, -5, -1.3, 14.85, 8.65, -0.47)
  box("gravel margin", M.gravel, -0.35, 0.02, -0.47, 2.7, 8.45, -0.42)
  box("gravel margin north", M.gravel, 2.7, 8.0, -0.47, 14.65, 8.45, -0.42)
  box("gravel margin east", M.gravel, 13.0, 1.3, -0.47, 14.65, 8.0, -0.42)
  -- retaining walls in formed concrete, stepping with the slope
  for _, x in ipairs({-0.55, 14.65}) do
    local y = -3.0
    while y < 8.6 do
      local y1 = math.min(y + 1.45, 8.65)
      local top = math.max(height(y1) + 0.12, -0.3)
      box("retaining wall", M.conc, x, y + 0.006, -0.9, x + 0.2, y1 - 0.006, top)
      box("retaining wall cap", M.core, x - 0.02, y + 0.006, top, x + 0.22, y1 - 0.006, top + 0.06)
      y = y1
    end
  end
  local x = -0.35
  while x < 14.65 do
    local x1 = math.min(x + 1.5, 14.65)
    box("retaining wall", M.conc, x + 0.006, 8.45, -0.9, x1 - 0.006, 8.65, height(8.65) + 0.14)
    box("retaining wall cap", M.core, x + 0.006, 8.43, height(8.65) + 0.14, x1 - 0.006, 8.67, height(8.65) + 0.2)
    x = x1
  end
end

local function paving()
  -- entrance forecourt and a gravel band in front of the terrace
  for i = 0, 5 do
    local x = -0.35 + i * 0.55
    local y = -5.0 + (i % 2) * 0.3
    while y < -0.15 do
      box("forecourt paver", (i + math.floor(y * 3)) % 3 == 0 and M.core or M.screed, x, y, -0.47,
        x + 0.542, math.min(y + 0.9, -0.04) - 0.008, -0.415)
      y = y + 0.9
    end
  end
  box("gravel band", M.gravel, 3.0, -4.9, -0.47, 14.6, -3.65, -0.43)
  for i = 1, 260 do
    local px, py = rnd(3.05, 14.55), rnd(-4.85, -3.7)
    rod("pebble", i % 2 == 0 and M.pebble or M.pebble2, vec3(px, py, -0.43), vec3(px, py, -0.412), rnd(0.02, 0.045))
  end
  -- steps off the deck
  for i = 1, 2 do
    box("deck step", M.deck, 8.0, -3.6 - i * 0.34, -0.027 - i * 0.14 - 0.04, 11.6, -3.6 - (i - 1) * 0.34 - 0.012,
      -0.027 - i * 0.14)
    box("deck step carrier", M.black, 8.05, -3.6 - i * 0.34 + 0.02, -0.47, 11.55, -3.6 - i * 0.34 + 0.07,
      -0.067 - i * 0.14)
  end
  -- reflecting water strip with a stone rim
  local x0, x1, y0, y1 = 4.0, 13.6, -6.3, -5.05
  box("water", M.water, x0 + 0.14, y0 + 0.14, -0.47, x1 - 0.14, y1 - 0.14, -0.415)
  box("water rim", M.stone, x0, y0, -0.47, x1, y0 + 0.14, -0.37)
  box("water rim", M.stone, x0, y1 - 0.14, -0.47, x1, y1, -0.37)
  box("water rim", M.stone, x0, y0 + 0.14, -0.47, x0 + 0.14, y1 - 0.14, -0.37)
  box("water rim", M.stone, x1 - 0.14, y0 + 0.14, -0.47, x1, y1 - 0.14, -0.37)
end

local function tuft(x, y, z, h, n, mat)
  if view == "section" and y < section_y then return end
  for _ = 1, n do
    local a, r = rnd(0, 6.283), rnd(0.02, 0.14)
    local base = vec3(x + r * math.cos(a), y + r * math.sin(a), z)
    local out = rnd(0.08, 0.4) * h
    local tip = base + vec3(out * math.cos(a), out * math.sin(a), h * rnd(0.6, 1.1))
    part("grass blade", extrude(profile.rect(0.012, 0.005), base, tip), mat)
  end
end

local function curtains()
  for _, c in ipairs({{3.1, 4.0}, {11.6, 12.65}}) do
    local x = c[1]
    while x < c[2] do
      rod("curtain fold", M.fabric, vec3(x, 1.45 + 0.05 * math.sin(x * 37), 0.02), vec3(x, 1.45 + 0.05 * math.sin(x * 37), 2.68), 0.045)
      x = x + 0.075
    end
    box("curtain track", M.alu, c[1] - 0.05, 1.42, 2.69, c[2] + 0.05, 1.48, 2.72)
  end
  for i = 0, 7 do
    box("stepping stone", M.core, 2.3 - i * 0.05, -5.5 - i * 0.75, -0.47, 3.4 - i * 0.05, -4.95 - i * 0.75, height(-5.2 - i * 0.75) + 0.04)
  end
end

local function planting()
  -- grasses in bands: south of the water, beside the forecourt, along the walls
  for i = 0, 27 do
    tuft(3.9 + i * 0.36 + rnd(-0.1, 0.1), -6.75 + rnd(-0.3, 0.2), -0.52, rnd(0.35, 0.6), 24,
      i % 3 == 0 and M.reed or M.reed2)
  end
  for i = 0, 16 do
    local y = -6.0 + i * 0.4
    tuft(-1.1 + rnd(-0.3, 0.3), y, height(y) - 0.04, rnd(0.4, 0.75), 24, i % 4 == 0 and M.reed or M.reed2)
    tuft(15.5 + rnd(-0.3, 0.5), y + 0.2, height(y + 0.2) - 0.04, rnd(0.4, 0.8), 24, i % 3 == 0 and M.reed or M.reed2)
  end
  -- planters on the deck
  for _, p in ipairs({{13.1, -3.3}, {3.45, -3.3}}) do
    box("planter", M.alu, p[1], p[2], -0.027, p[1] + 0.9, p[2] + 0.45, 0.42)
    box("planter soil", M.soil, p[1] + 0.03, p[2] + 0.03, 0.42, p[1] + 0.87, p[2] + 0.42, 0.43)
    for i = 0, 2 do tuft(p[1] + 0.2 + i * 0.25, p[2] + 0.22, 0.43, 0.5, 28, M.reed) end
  end
end

local function fittings()
  -- loggia screen: larch slats in steel shoes, west end of the terrace
  local function slat(x, y)
    box("screen slat", M.larch2, x, y, 0.02, x + 0.045, y + 0.07, 2.73)
    box("screen shoe", M.black, x - 0.004, y - 0.004, -0.027, x + 0.049, y + 0.074, 0.02)
  end
  for i = 0, 13 do slat(3.06, -0.74 + i * 0.13) end
  for i = 1, 9 do slat(3.06 + i * 0.13, -0.74) end
  -- deep window surrounds in folded aluminium
  for _, o in ipairs({holes.S[1], holes.S[2]}) do
    local u0, u1, z0, z1 = o[1], o[2], o[3], o[4]
    box("surround head", M.alu, u0 - 0.04, Y0 - 0.3, z1, u1 + 0.04, Y0 - 0.03, z1 + 0.03)
    box("surround sill", M.alu, u0 - 0.04, Y0 - 0.3, z0 - 0.03, u1 + 0.04, Y0 - 0.03, z0)
    box("surround jamb", M.alu, u0 - 0.04, Y0 - 0.3, z0, u0 - 0.008, Y0 - 0.03, z1)
    box("surround jamb", M.alu, u1 + 0.008, Y0 - 0.3, z0, u1 + 0.04, Y0 - 0.03, z1)
  end
  -- sliding sun screen of vertical slats on a track, west bedroom window
  box("screen track", M.alu, 2.9, Y0 - 0.38, 5.56, 9.0, Y0 - 0.34, 5.62)
  box("screen track guide", M.alu, 2.9, Y0 - 0.38, 3.8, 9.0, Y0 - 0.34, 3.84)
  for _, x in ipairs({3.0, 5.9, 8.8}) do
    box("track bracket", M.steel, x, Y0 - 0.38, 5.62, x + 0.05, Y0 - 0.02, 5.628)
    box("track bracket", M.steel, x, Y0 - 0.38, 3.792, x + 0.05, Y0 - 0.02, 3.8)
  end
  for i = 0, 17 do
    box("shutter slat", M.larch2, 3.0 + i * 0.105, Y0 - 0.385, 3.84, 3.06 + i * 0.105, Y0 - 0.335, 5.56)
  end
  -- stove flue with storm collar and cap, roof light
  rod("flue", M.inox, vec3(13.6, 5.2, 6.3), vec3(13.6, 5.2, 7.75), 0.14, 0.12)
  rod("flue collar", M.zinc, vec3(13.6, 5.2, 6.6), vec3(13.6, 5.2, 6.68), 0.2, 0.14)
  rod("flue cap", M.zinc, vec3(13.6, 5.2, 7.82), vec3(13.6, 5.2, 7.85), 0.24)
  for _, dx in ipairs({-0.13, 0.13}) do rod("cap stay", M.inox, vec3(13.6 + dx, 5.2, 7.7), vec3(13.6 + dx, 5.2, 7.82), 0.008) end
  -- downpipe with brackets and shoe at the east corner
  local px, py = X1 - 0.25, Y0 - 0.07
  rod("downpipe", M.zinc, vec3(px, py, 2.6), vec3(px, py, 6.45), 0.04, 0.036)
  for _, z in ipairs({2.9, 4.6, 6.3}) do
    rod("pipe clip", M.steel, vec3(px, py, z), vec3(px, py, z + 0.035), 0.048, 0.04)
    box("pipe bracket", M.steel, px - 0.008, py + 0.048, z, px + 0.008, Y0, z + 0.02)
  end
  -- entrance: canopy on two ties, wall light, house number
  box("entrance canopy", M.alu, 0.55, -0.85, 2.5, 2.25, -0.03, 2.56)
  for _, x in ipairs({0.62, 2.18}) do rod("canopy tie", M.inox, vec3(x, -0.8, 2.56), vec3(x, -0.03, 2.95), 0.008) end
  box("wall light body", M.alu, 2.28, -0.07, 1.75, 2.38, -0.014, 2.05)
  box("wall light lens", M.lamp, 2.29, -0.074, 1.76, 2.37, -0.07, 1.86)
  box("number plate", M.alu, 0.35, -0.02, 1.55, 0.65, -0.012, 1.8)
  for _, b in ipairs({{0.43, 1.73, 0.57, 1.75}, {0.55, 1.67, 0.57, 1.73}, {0.52, 1.6, 0.54, 1.67}}) do
    box("house number", M.inox, b[1], -0.028, b[2], b[3], -0.02, b[4])
  end
  -- outdoor table and a second chair
  box("terrace table top", M.deck, 10.2, -2.6, 0.7, 11.9, -1.8, 0.74)
  for _, p in ipairs({{10.27, -2.53}, {11.79, -2.53}, {10.27, -1.91}, {11.79, -1.91}}) do
    box("table leg", M.black, p[1], p[2], -0.027, p[1] + 0.04, p[2] + 0.04, 0.7)
  end
  chair(10.6, -2.75, 1)
  chair(11.45, -1.55, -1)
end

-- garden rooms: paths, beds, seat wall, fire bowl, firewood, lounge furniture ------------------
-- a flat piece laid on the slope, split where the slope breaks
local function laid(name, mat, x0, x1, y0, y1, lo, hi)
  local cuts = {y0}
  for _, p in ipairs(slope) do
    if p[1] > y0 and p[1] < y1 then cuts[#cuts + 1] = p[1] end
  end
  cuts[#cuts + 1] = y1
  for i = 2, #cuts do
    local a, b = cuts[i - 1], cuts[i]
    if b - a > 0.02 then
      prism_x(name, mat, x0, x1, {{a, height(a) + lo}, {b, height(b) + lo}, {b, height(b) + hi}, {a, height(a) + hi}})
    end
  end
end

local function stone_block(name, mat, x, y, z, w, d, h, jag)
  local function j() return rnd(-jag, jag) end
  prism_z(name, mat, z, z + h, {{x + j(), y + j()}, {x + w * 0.5, y - jag * rnd(0, 1)}, {x + w + j(), y + j()},
    {x + w + jag * rnd(0, 1), y + d * 0.5}, {x + w + j(), y + d + j()}, {x + w * 0.45, y + d + jag * rnd(0, 1)},
    {x + j(), y + d + j()}, {x - jag * rnd(0, 1), y + d * 0.5}})
end

local function walk()
  -- stone setts across the foreground, each one its own piece
  for row = 0, 5 do
    local x = -7.0 + (row % 2) * 0.17
    while x < 21.0 do
      local w = rnd(0.24, 0.42)
      local y = -8.9 + row * 0.2
      laid("path sett", row % 3 == 0 and M.conc2 or M.core, x, x + w - 0.014, y, y + 0.186, 0, rnd(0.028, 0.038))
      x = x + w
    end
  end
  -- weathering-steel edging on both sides of the walk and of the front bed
  for _, y in ipairs({-8.93, -7.69, -11.6}) do
    local x = -7.0
    while x < 21.0 do
      laid("steel edging", M.corten, x, x + 2.0 - 0.008, y, y + 0.012, -0.02, 0.09)
      x = x + 2.0
    end
  end
  -- front bed: bark mulch with loose pebbles and a few boulders
  for i = 0, 13 do laid("bed mulch", M.mulch, -7.0 + i * 2.0, -5.0 + i * 2.0, -11.588, -8.93, 0, 0.02) end
  for _ = 1, 420 do
    local x, y, r = rnd(-6.9, 20.9), rnd(-11.45, -9.05), rnd(0.015, 0.04)
    rod("pebble", M.pebble, vec3(x, y, height(y) + 0.02), vec3(x, y, height(y) + 0.02 + r * 0.7), r)
  end
  for _, b in ipairs({{-4.2, -10.6, 0.8}, {-3.3, -10.1, 0.45}, {7.6, -10.9, 0.6}, {17.4, -10.0, 0.9}, {18.4, -10.7, 0.5}}) do
    local x, y, k = b[1], b[2], b[3]
    stone_block("boulder", M.rock, x, y, height(y) - 0.04, k, k * 0.75, k * 0.34, k * 0.1)
    stone_block("boulder top", M.rock, x + k * 0.14, y + k * 0.1, height(y) - 0.04 + k * 0.34, k * 0.68, k * 0.5, k * 0.18, k * 0.09)
  end
  -- bollard lights: post, gap with the lens, cap
  for i = 0, 6 do
    local x, y = -5.6 + i * 4.1, -7.55
    local z = height(y) - 0.03
    rod("bollard post", M.alu, vec3(x, y, z), vec3(x, y, z + 0.5), 0.05)
    rod("bollard lens", M.lamp, vec3(x, y, z + 0.5), vec3(x, y, z + 0.57), 0.04)
    rod("bollard cap", M.alu, vec3(x, y, z + 0.57), vec3(x, y, z + 0.595), 0.065)
  end
end

local function seat_places()
  -- dry stone seat wall with a plank seat, east of the terrace
  for course = 0, 2 do
    local y = -6.2 + (course % 2) * 0.1
    while y < -1.4 do
      local d = math.min(rnd(0.22, 0.5), -1.2 - y)
      stone_block("seat wall stone", course % 2 == 0 and M.rock or M.rock2, 15.9, y, height(y + d / 2) - 0.03 + course * 0.135,
        rnd(0.36, 0.42), d - 0.02, 0.135, 0.012)
      y = y + d
    end
  end
  for i = 0, 3 do
    laid("seat plank", M.oak, 15.9 + i * 0.105, 15.995 + i * 0.105, -6.2, -1.2, 0.375, 0.42)
  end
  -- fire bowl on a gravel circle, with three log stools
  local fx, fy = 18.3, -4.0
  local z = height(fy)
  rod("fire court", M.gravel, vec3(fx, fy, z - 0.2), vec3(fx, fy, z + 0.03), 1.5)
  rod("fire bowl foot", M.corten, vec3(fx, fy, z + 0.03), vec3(fx, fy, z + 0.14), 0.18)
  rod("fire bowl", M.corten, vec3(fx, fy, z + 0.14), vec3(fx, fy, z + 0.34), 0.45, 0.42)
  rod("fire bowl floor", M.corten, vec3(fx, fy, z + 0.14), vec3(fx, fy, z + 0.17), 0.42)
  for i = 0, 4 do
    local a = i * math.pi / 5
    local d = vec3(math.cos(a) * 0.3, math.sin(a) * 0.3, 0)
    local c = vec3(fx, fy, z + 0.21 + i * 0.012)
    rod("log", M.bark, c - d, c + d, 0.04)
  end
  for _, p in ipairs({{17.3, -3.3}, {18.1, -5.15}, {19.35, -4.4}}) do
    rod("log stool", M.bark, vec3(p[1], p[2], z - 0.02), vec3(p[1], p[2], z + 0.4), 0.19)
    rod("log stool top", M.oak, vec3(p[1], p[2], z + 0.4), vec3(p[1], p[2], z + 0.43), 0.18)
  end
  -- stacked firewood in a steel rack against the base wall
  for _, x in ipairs({-0.62, -0.06}) do
    box("rack upright", M.black, x, 2.0, -0.45, x + 0.03, 2.04, 1.5)
    box("rack upright", M.black, x, 3.96, -0.45, x + 0.03, 4.0, 1.5)
  end
  box("rack floor", M.black, -0.62, 2.0, -0.36, -0.03, 4.0, -0.33)
  for row = 0, 10 do
    local n = 0
    local y = 2.13 + (row % 2) * 0.07
    while y < 3.9 do
      local r = 0.074 + 0.009 * ((n + row) % 3)
      local zz = -0.33 + 0.083 + row * 0.157
      rod("firewood", M.bark, vec3(-0.56, y, zz), vec3(-0.1, y, zz), r)
      rod("firewood end", (n + row) % 2 == 0 and M.oak or M.oak2, vec3(-0.575, y, zz), vec3(-0.56, y, zz), r - 0.01)
      y, n = y + 0.172, n + 1
    end
  end
end

local function lounge()
  local z = -0.027
  -- outdoor rug, slatted lounge bench with cushions, side table and lanterns on the deck
  box("outdoor rug", M.rug, 4.3, -2.9, z, 7.6, -0.7, z + 0.008)
  local f = z + 0.008
  for _, x in ipairs({4.5, 6.82}) do
    box("bench side frame", M.black, x, -1.55, f, x + 0.05, -1.5, f + 0.56)
    box("bench side frame", M.black, x, -0.85, f, x + 0.05, -0.8, f + 0.66)
    box("bench arm", M.oak, x - 0.01, -1.58, f + 0.56, x + 0.06, -0.85, f + 0.59)
    box("bench side rail", M.black, x + 0.01, -1.5, f + 0.2, x + 0.04, -0.85, f + 0.24)
  end
  for i = 0, 6 do
    box("bench slat", M.oak, 4.55, -1.55 + i * 0.105, f + 0.24, 6.82, -1.465 + i * 0.105, f + 0.265)
  end
  for i = 0, 2 do
    local x = 4.57 + i * 0.75
    prism_z("lounge cushion", M.fabric, f + 0.265, f + 0.38, rrect(x, -1.54, x + 0.73, -0.98, 0.07))
    prism_x("lounge back", M.fabric, x + 0.015, x + 0.715,
      {{-1.08, f + 0.38}, {-0.94, f + 0.38}, {-0.86, f + 0.74}, {-0.89, f + 0.79}, {-0.98, f + 0.8}, {-1.02, f + 0.75}})
  end
  rod("side table top", M.stone, vec3(5.6, -2.3, f + 0.36), vec3(5.6, -2.3, f + 0.39), 0.34)
  rod("side table stem", M.black, vec3(5.6, -2.3, f + 0.02), vec3(5.6, -2.3, f + 0.36), 0.03)
  rod("side table foot", M.black, vec3(5.6, -2.3, f), vec3(5.6, -2.3, f + 0.02), 0.22)
  rod("cup", M.white, vec3(5.5, -2.25, f + 0.39), vec3(5.5, -2.25, f + 0.48), 0.04, 0.034)
  rod("cup", M.white, vec3(5.72, -2.38, f + 0.39), vec3(5.72, -2.38, f + 0.48), 0.04, 0.034)
  rod("carafe", M.glass, vec3(5.65, -2.16, f + 0.39), vec3(5.65, -2.16, f + 0.6), 0.05, 0.045)
  for _, p in ipairs({{4.2, -3.25, 0.42}, {4.5, -3.35, 0.3}, {7.9, -0.3, 0.42}}) do
    local x, y, h = p[1], p[2], p[3]
    box("lantern base", M.black, x - 0.09, y - 0.09, z, x + 0.09, y + 0.09, z + 0.03)
    rod("lantern candle", M.lamp, vec3(x, y, z + 0.03), vec3(x, y, z + h * 0.6), 0.04)
    for _, dx in ipairs({-0.085, 0.073}) do
      for _, dy in ipairs({-0.085, 0.073}) do
        box("lantern bar", M.black, x + dx, y + dy, z + 0.03, x + dx + 0.012, y + dy + 0.012, z + h)
      end
    end
    box("lantern cap", M.black, x - 0.1, y - 0.1, z + h, x + 0.1, y + 0.1, z + h + 0.025)
    rod("lantern ring", M.inox, vec3(x, y, z + h + 0.025), vec3(x, y, z + h + 0.055), 0.04, 0.032)
  end
end

local stage = param("stage", 0, {min = 0, max = 6})
local function on(k) return stage == 0 or stage == k end
if view == "sill" then
  peel = {board = 5.29, batten = 5.36, counter = 5.36, membrane = 5.43, sheathing = 5.5, stud = 5.6,
          vapour = 5.66, service = 5.71, gypsum = 5.77, window = 5.9, ["oak board"] = 5.45,
          screed = 5.55, ["impact insulation"] = 5.65, ["OSB deck"] = 5.75, ["ceiling board"] = 5.6}
  timber_wall("S")
  window("S", holes.S[1], 3)
  upper_floor()
elseif joint then
  if view == "joint" then
    peel = {board = 5.29, batten = 5.36, counter = 5.36, membrane = 5.43, sheathing = 5.5,
            stud = 5.6, vapour = 5.66, service = 5.71, gypsum = 5.77,
            gravel = 5.42, ["roof membrane"] = 5.6, ["protection fleece"] = 5.52,
            ["insulation to fall"] = 5.66, ["insulation lower"] = 5.72,
            ["roof vapour barrier"] = 5.78, ["roof deck OSB"] = 5.84,
            coping = 5.29, ["coping drip outer"] = 5.29, ["coping kick"] = 5.29,
            ["coping drip inner"] = 5.29, ["coping clip"] = 5.36, ["separation layer"] = 5.45}
  end
  timber_wall("S")
  window("S", holes.S[1], 3)
  roof()
else
  if on(1) then
    for _, k in ipairs({"S", "N", "W", "E"}) do timber_wall(k) end
    window("S", holes.S[1], 3)
    window("S", holes.S[2], 3)
    window("E", holes.E[1], 3)
    window("N", holes.N[1], 1)
    window("N", holes.N[2], 2)
    window("W", holes.W[1], 1)
  end
  if on(2) then upper_floor() roof() end
  if on(3) then base() sliding_doors() stairs()
    if view ~= "plan" then ground() end end
  if on(4) then kitchen() living() upstairs() terrace() end
  if view == "house" or view == "section" then
    if on(5) then paving() fittings() planting() curtains() end
    if view == "house" and on(6) then walk() seat_places() lounge() end
  end
end
