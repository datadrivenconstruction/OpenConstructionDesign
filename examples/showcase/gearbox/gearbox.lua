-- SPDX-License-Identifier: AGPL-3.0-only
-- Two-stage helical gear reducer: involute teeth, stepped shafts, rolling bearings,
-- lip seals, split cast housing. Geometry only: no strength calculation is made or implied.
--   ddc run --new examples/showcase/gearbox/gearbox.lua --out gearbox.ddc
-- `ddc check` reports its building-member rules on these machine parts: washers, cages and screws
-- under 5 mm (tiny_part), swept and revolved rings (bent_straight, axis_miss). They are intended.

local explode = param("explode", 0, {min = 0, max = 1})
local cutaway = param("cutaway", 1, {min = 0, max = 1})
local floor = param("floor", 1, {min = 0, max = 1}) -- studio floor under the unit, for pictures
local mn1 = param("module_1", "2 mm")
local mn2 = param("module_2", "3 mm")
local z1 = param("teeth_1", 19)
local z2 = param("teeth_2", 73)
local z3 = param("teeth_3", 20)
local z4 = param("teeth_4", 61)
local a1 = param("centre_distance_1", "96 mm")
local a2 = param("centre_distance_2", "126 mm")
local b1 = param("face_width_1", "32 mm")
local b2 = param("face_width_2", "50 mm")
local jt = param("backlash", "0.12 mm")

-- all lengths below are in millimetres
local function mm_(v) return v / 1000 end
mn1, mn2, a1, a2, b1, b2, jt = mn1 * 1000, mn2 * 1000, a1 * 1000, a2 * 1000, b1 * 1000, b2 * 1000, jt * 1000
local PI = math.pi
local function rad(a) return a * PI / 180 end
local TAU = 2 * PI
local function V(x, y, z) return vec3(x / 1000, y / 1000, z / 1000) end

local beta1 = math.acos(mn1 * (z1 + z2) / (2 * a1))
local beta2 = math.acos(mn2 * (z3 + z4) / (2 * a2))

local Zs = 140                      -- split plane, also the shaft plane
local Y1, Y2, Y3 = 0, a1, a1 + a2   -- shaft axes
local XW, XB, XO = 66, 76, 92       -- inner wall, outer wall, bearing boss face
local XCUT = -18                    -- upper cover removed beyond this x in the cutaway

local STEEL = "Coating ground #c3c7ca"
local GEAR = "Coating gear #aab0b5"
local BEAR = "Coating race #d4d7da"
local CAST = "Paint enamel #4f5d66"
local CAP = "Coating machined #7b858c"
local BRASS = "Coating yellow #b89a5e"
local BLACK = "Coating oxide #34373a"
local RUBBER = "Paint seal #1f2022"
local CUT = "Paint cut #a9503a"
local GLASS = "Paint clear #8fb0bd"
local function mname(s) return (s:gsub(" #%x+$", "")) end
material{name = mname(STEEL), roughness = 0.24, metallic = 1}
material{name = mname(GEAR), roughness = 0.32, metallic = 1}
material{name = mname(BEAR), roughness = 0.14, metallic = 1}
material{name = mname(CAST), roughness = 0.55, metallic = 0.25}
material{name = mname(CAP), roughness = 0.42, metallic = 0.7}
material{name = mname(BRASS), roughness = 0.3, metallic = 1}
material{name = mname(BLACK), roughness = 0.38, metallic = 0.85}
material{name = mname(RUBBER), roughness = 0.75, metallic = 0}
material{name = mname(CUT), roughness = 0.6, metallic = 0}
material{name = mname(GLASS), roughness = 0.05, metallic = 0, opacity = 0.45}

-- exploded view: move a part along its shaft (dx) and lift it (dz)
local off = {0, 0, 0}
local function shift(dx, dy, dz) off = {dx * explode, dy * explode, dz * explode} end
local function P(name, form, mat)
  if explode > 0 then form = transform(form, translate(V(off[1], off[2], off[3]))) end
  return part(name, form, mat)
end

-- ---- basic forms ----
local function poly(pts) -- {u, v} in mm
  local t = {}
  for i = 1, #pts do t[i] = {pts[i][1] / 1000, pts[i][2] / 1000} end
  return profile.polygon(t)
end
-- outline in (y, z) about the split plane, extruded from x0 to x1
local function slabx(pts, x0, x1)
  local q = {}
  for i = 1, #pts do q[i] = {pts[i][1], pts[i][2] - Zs} end
  return extrude(poly(q), V(x0, 0, Zs), V(x1, 0, Zs))
end
-- outline in (x, y) plan, extruded from z0 to z1
local function slabz(pts, z0, z1)
  return extrude(poly(pts), V(0, 0, z0), V(0, 0, z1))
end
-- a thin horizontal sheet: an oblique two-section loft with both sections in place
function sheet(name, pts, z0, z1, mat)
  local q = {}
  for i = 1, #pts do q[i] = {pts[i][1] - 20, pts[i][2]} end
  P(name, loft({{profile = poly(pts), at = V(0, 0, z0)}, {profile = poly(q), at = V(20, 0, z1)}}), mat)
end
-- outline in (x, z), extruded from y0 to y1
local function slaby(pts, y0, y1)
  local q = {}
  for i = 1, #pts do q[i] = {-pts[i][1], pts[i][2]} end
  return extrude(poly(q), V(0, y0, 0), V(0, y1, 0))
end
local function arcpts(t, cu, cv, r, a0, a1_, n)
  for i = 0, n do
    local a = a0 + (a1_ - a0) * i / n
    t[#t + 1] = {cu + r * math.cos(a), cv + r * math.sin(a)}
  end
  return t
end
local function sector(cu, cv, ri, ro, a0, a1_, n)
  local t = arcpts({}, cu, cv, ro, a0, a1_, n)
  return arcpts(t, cu, cv, ri, a1_, a0, n)
end
local function segments(r)
  if r > 40 then return 120 elseif r > 14 then return 80 elseif r > 6 then return 48 elseif r > 3 then return 32 end
  return 20
end
-- Solid of revolution as a sweep round a polygonal circle, so that round parts stay round in the
-- view: prof {r, a} (a along the axis d from p), angles a0..a1 (degrees) from e1 about d.
local function ring(prof, p, d, a0, a1_, name, mat, e1)
  e1 = e1 or (math.abs(d[1]) > 0.9 and {0, 1, 0} or {1, 0, 0})
  local e2 = {d[2] * e1[3] - d[3] * e1[2], d[3] * e1[1] - d[1] * e1[3], d[1] * e1[2] - d[2] * e1[1]}
  local rmax = 0
  for _, q in ipairs(prof) do rmax = math.max(rmax, q[1]) end
  local rmin = 1e9
  for _, q in ipairs(prof) do rmin = math.min(rmin, q[1]) end
  local closed = not a0
  -- the swept ring is finer than a revolve but only holds for thin rings; the rest revolve
  if rmin < 0.6 * rmax or rmin < 6 then
    local t = {}
    for i, q in ipairs(prof) do t[i] = {q[1] / 1000, q[2] / 1000} end
    local pa = V(p[1], p[2], p[3])
    local pb = V(p[1] + 100 * d[1], p[2] + 100 * d[2], p[3] + 100 * d[3])
    if closed then return P(name, revolve_axis(t, pa, pb), mat) end
    local span, dir = a1_ - a0, d[1]
    local f = revolve_axis(t, pa, pb, deg(dir > 0 and -span or span))
    local turn = dir > 0 and a1_ or (a0 + 180)
    return P(name, transform(f, translate(V(0, p[2], p[3])) * rot_x(deg(turn)) * translate(V(0, -p[2], -p[3]))), mat)
  end
  local s0, span = rad(a0 or 0), rad((a1_ or 360) - (a0 or 0))
  local n = math.max(3, math.ceil(segments(rmax) * span / TAU))
  local step = span / n
  local c = math.cos(step / 2)
  local Rp = rmax
  local function at(a, rr)
    local ca, sa = math.cos(a), math.sin(a)
    return {p[1] + rr * (e1[1] * ca + e2[1] * sa), p[2] + rr * (e1[2] * ca + e2[2] * sa), p[3] + rr * (e1[3] * ca + e2[3] * sa)}
  end
  local pts = {}
  if closed then
    for i = 0, n - 1 do pts[#pts + 1] = at(s0 + i * step, Rp) end
  else
    pts[1] = at(s0, Rp * c)
    for i = 0, n - 1 do pts[#pts + 1] = at(s0 + (i + 0.5) * step, Rp) end
    pts[#pts + 1] = at(s0 + span, Rp * c)
  end
  -- the frame the sweep gives its profile, taken from the first segment
  local d1 = {pts[2][1] - pts[1][1], pts[2][2] - pts[1][2], pts[2][3] - pts[1][3]}
  local L = math.sqrt(d1[1] ^ 2 + d1[2] ^ 2 + d1[3] ^ 2)
  d1 = {d1[1] / L, d1[2] / L, d1[3] / L}
  local xf = {-d1[2], d1[1], 0}
  local lx = math.sqrt(xf[1] ^ 2 + xf[2] ^ 2)
  if lx < 1e-6 then xf = {1, 0, 0} else xf = {xf[1] / lx, xf[2] / lx, 0} end
  local yf = {d1[2] * xf[3] - d1[3] * xf[2], d1[3] * xf[1] - d1[1] * xf[3], d1[1] * xf[2] - d1[2] * xf[1]}
  if closed then s0 = s0 + step / 2 end
  local er = {e1[1] * math.cos(s0) + e2[1] * math.sin(s0), e1[2] * math.cos(s0) + e2[2] * math.sin(s0), e1[3] * math.cos(s0) + e2[3] * math.sin(s0)}
  local uv = {}
  for i, q in ipairs(prof) do
    local rr, a = q[1], q[2]
    local off_r = (rr - Rp) * c -- corner radius rr after the mitre
    local w = {d[1] * a + er[1] * off_r, d[2] * a + er[2] * off_r, d[3] * a + er[3] * off_r}
    uv[i] = {(w[1] * xf[1] + w[2] * xf[2] + w[3] * xf[3]) / 1000, (w[1] * yf[1] + w[2] * yf[2] + w[3] * yf[3]) / 1000}
  end
  local path = {}
  for i, q in ipairs(pts) do path[i] = V(q[1], q[2], q[3]) end
  return P(name, sweep(polyline(path, closed), profile.polygon(uv)), mat)
end
-- about an axis parallel to x through (y, z): profile {r, u}, u from x0 towards dir
local function rev(name, mat, prof, x0, y, z, dir, a0, a1_)
  local q = {}
  for i, v in ipairs(prof) do q[i] = {v[1], v[2] * dir} end
  return ring(q, {x0, y, z}, {1, 0, 0}, a0, a1_, name, mat)
end
local function tube(name, mat, ro, ri, x0, x1, y, z, c)
  c = c or 0.5
  local L = x1 - x0
  return rev(name, mat, {{ri, c}, {ri + c, 0}, {ro - c, 0}, {ro, c}, {ro, L - c}, {ro - c, L},
    {ri + c, L}, {ri, L - c}}, x0, y, z, 1)
end
-- point frame for fasteners along any axis
local function cyl(r, a, b)
  local t, n = {}, segments(r)
  for i = 0, n - 1 do t[#t + 1] = {r / 1000 * math.cos(TAU * i / n), r / 1000 * math.sin(TAU * i / n)} end
  return extrude(profile.polygon(t), a, b)
end
local function hexpts(s, turn)
  local t, R = {}, s / math.sqrt(3)
  for i = 0, 5 do t[#t + 1] = {R * math.cos(i * PI / 3 + turn), R * math.sin(i * PI / 3 + turn)} end
  return t
end
-- thin ring or disc: from p along unit d, k0..k1 (revolved, so any thickness)
local function disc(name, p, d, ro, ri, k0, k1, mat)
  ring({{ri, k0}, {ro, k0}, {ro, k1}, {ri, k1}}, p, d, nil, nil, name, mat)
end
-- hex bolt head or nut with washer, seated at p (mm), pointing along unit d
local function hexhead(name, p, d, s, h, turn)
  local function at(k) return V(p[1] + d[1] * k, p[2] + d[2] * k, p[3] + d[3] * k) end
  disc(name .. " washer", p, d, s * 0.66, s * 0.33, 0, 1.6, STEEL)
  P(name, extrude(poly(hexpts(s, turn or 0.3)), at(1.6), at(1.6 + h)), BLACK)
  disc(name .. " end", p, d, s * 0.29, 0, 1.6 + h, 1.6 + h + 2.2, BLACK)
end
-- socket head cap screw: chamfered head with a real hexagon socket
local function shcs(name, x, y, z, dir, d)
  local R, H = d * 0.8, d
  local p, u = {x, y, z}, {dir, 0, 0}
  disc(name .. " washer", p, u, R * 1.12, d / 2, 0, 1.2, STEEL)
  local ri, top = d * 0.45, 1.2 + H
  ring({{ri, 1.2}, {R, 1.2}, {R, top - 0.6}, {R - 0.6, top}, {ri + 0.3, top}, {ri, top - 0.3}}, p, u, nil, nil, name, BLACK)
  P(name .. " socket", extrude(poly(hexpts(d * 0.74, 0.2)), V(x + dir * (top - 7), y, z), V(x + dir * (top - 1.6), y, z)), RUBBER)
  disc(name .. " floor", p, u, ri, 0, 1.2, top - 2.6, BLACK)
end

-- ---- involute helical gears ----
local function inv(a) return math.tan(a) - a end
-- one tooth as {radius, angle from the tooth centre}, from the leading root to the trailing root
local function tooth_flank(z, mn, beta)
  local mt = mn / math.cos(beta)
  local at = math.atan(math.tan(deg(20)) / math.cos(beta))
  local r = mt * z / 2
  local rb, ra, rf = r * math.cos(at), r + mn, r - 1.25 * mn
  local half = (PI * mt / 2 - jt / 2) / (2 * r)
  local function h(rho)
    if rho < rb then rho = rb end
    return half + inv(at) - inv(math.acos(rb / rho))
  end
  local fil = 0.32 * mn
  local r0 = rf + fil
  local side = {}
  for i = 0, 5 do -- root fillet
    local t = i / 5 * PI / 2
    local rho = r0 - fil * math.cos(t)
    local a = h(r0) + fil * (1 - math.sin(t)) / rf
    side[#side + 1] = {rho, a}
  end
  local top = ra - 0.12 * mn
  for i = 1, 10 do
    local rho = r0 + (top - r0) * (i / 10)
    side[#side + 1] = {rho, h(rho)}
  end
  side[#side + 1] = {ra, h(ra) - 0.12 * mn / ra} -- tip chamfer
  return side, {r = r, rb = rb, ra = ra, rf = rf, mt = mt, at = at}
end

-- toothed ring along x from x0 to x1 in two halves; phase = angle of a tooth centre at xref
local function toothed(name, z, mn, beta, hand, y, x0, x1, r_in, phase, xref, mat)
  local side, g = tooth_flank(z, mn, beta)
  local b = x1 - x0
  local twist = hand * b * math.tan(beta) / g.r
  local a_start = phase - twist * (xref - x0) / b
  local pitch = TAU / z
  local n1 = math.floor(z / 2)
  for half = 1, 2 do
    local k0, k1 = 0, n1 - 1
    if half == 2 then k0, k1 = n1, z - 1 end
    local pts = {}
    local function add(rho, a) pts[#pts + 1] = {rho * math.cos(a), rho * math.sin(a)} end
    add(g.rf, a_start + (k0 - 0.5) * pitch)
    for k = k0, k1 do
      local c = a_start + k * pitch
      for i = 1, #side do add(side[i][1], c - side[i][2]) end
      for i = #side, 1, -1 do add(side[i][1], c + side[i][2]) end
      add(g.rf, c + 0.5 * pitch)
    end
    local e0, e1 = a_start + (k0 - 0.5) * pitch, a_start + (k1 + 0.5) * pitch
    local n = math.max(12, math.floor((e1 - e0) * 30))
    for i = 0, n do add(r_in, e1 - (e1 - e0) * i / n) end
    local path = {}
    for s = 0, 8 do path[#path + 1] = V(x0 + b * s / 8, y, Zs) end
    P(name, sweep(polyline(path), poly(pts), {twist = math.floor(twist * 10000 + 0.5) / 10000}), mat)
  end
  return g
end

local function keyway_half(r, w, t2, upper, r_out)
  -- half of a hub cross-section, bore r, outside r_out; keyway at the top of the upper half
  local t = {}
  if upper then
    arcpts(t, 0, 0, r_out, 0, PI, 40)
    local a = math.asin(w / 2 / r)
    arcpts(t, 0, 0, r, PI, PI / 2 + a, 18)
    t[#t + 1] = {-w / 2, r + t2}
    t[#t + 1] = {w / 2, r + t2}
    arcpts(t, 0, 0, r, PI / 2 - a, 0, 18)
  else
    arcpts(t, 0, 0, r_out, PI, TAU, 40)
    arcpts(t, 0, 0, r, TAU, PI, 40)
  end
  return t
end

-- keyed gear wheel: hub with keyway, web with six lightening holes, toothed rim
local function wheel(name, z, mn, beta, hand, y, x0, x1, bore, kw, t2, r_hub, phase, xref)
  local r = mn / math.cos(beta) * z / 2
  local r_rim = r - 1.25 * mn - 2.4 * mn
  local g = toothed(name .. " rim", z, mn, beta, hand, y, x0, x1, r_rim, phase, xref, GEAR)
  for i, up in ipairs({true, false}) do
    P(name .. " hub", slabx((function()
      local t = keyway_half(bore, kw, t2, up, r_hub)
      for _, p in ipairs(t) do p[1], p[2] = p[1] + y, p[2] + Zs end
      return t
    end)(), x0, x1), GEAR)
  end
  local xm, tw = (x0 + x1) / 2, (x1 - x0) * 0.3
  local rh = (r_rim + r_hub) / 2
  local hr = math.min((r_rim - r_hub) * 0.3, rh * 0.36)
  local half_hole = 2 * math.asin(hr / (2 * rh))
  for i = 0, 5 do
    local c0, c1 = i * PI / 3 + PI / 6, (i + 1) * PI / 3 + PI / 6
    local t = {}
    -- outer arc, down the next radial edge round half a hole, inner arc, back up
    arcpts(t, y, Zs, r_rim, c0, c1, 16)
    local function halfhole(c, from_outer)
      local hy, hz = y + rh * math.cos(c), Zs + rh * math.sin(c)
      if from_outer then arcpts(t, hy, hz, hr, c, c - PI, 14)
      else arcpts(t, hy, hz, hr, c + PI, c, 14) end
    end
    halfhole(c1, true)
    arcpts(t, y, Zs, r_hub, c1, c0, 10)
    halfhole(c0, false)
    P(name .. " web", slabx(t, xm - tw / 2, xm + tw / 2), GEAR)
  end
  return g
end

-- ---- shafts ----
-- segments {x0, x1, r}; steps get a 1 mm chamfer
-- stepped shaft: one n-gon prism or frustum per length, so it stays round
-- stepped shaft: one 96-gon length per step so it stays round; the two ends are chamfered
local function turned(name, y, segs, mat)
  for i, sg in ipairs(segs) do
    local x0, x1, r = sg[1], sg[2], sg[3]
    local c = 1.0
    if x1 - x0 < 5 then
      disc(name, {x0, y, Zs}, {1, 0, 0}, r, 0, 0, x1 - x0, mat or STEEL)
    else
      local taper = math.floor((r - c) / r * 10000 + 0.5) / 10000
      if i == 1 and x1 - x0 > 7 then
        disc(name, {x0, y, Zs}, {1, 0, 0}, r - c / 2, 0, 0, c, mat or STEEL)
        x0 = x0 + c
      end
      if i == #segs and x1 - x0 > 7 then
        disc(name, {x1 - c, y, Zs}, {1, 0, 0}, r - c / 2, 0, 0, c, mat or STEEL)
        x1 = x1 - c
      end
      P(name, extrude(ngon(r, 96), V(x0, y, Zs), V(x1, y, Zs)), mat or STEEL)
    end
  end
end
-- shaft length with a keyway on top, and its key with rounded ends
local function keyed(name, y, x0, x1, r, w, t1, h)
  local a = math.asin(w / 2 / r)
  local t = {}
  arcpts(t, y, Zs, r, PI / 2 + a, PI / 2 - a + TAU, 72)
  t[#t + 1] = {y + w / 2, Zs + r - t1}
  t[#t + 1] = {y - w / 2, Zs + r - t1}
  P(name, slabx(t, x0, x1), STEEL)
  local k = {}
  arcpts(k, x1 - 1.5 - w / 2, y, w / 2, -PI / 2, PI / 2, 12)
  arcpts(k, x0 + 1.5 + w / 2, y, w / 2, PI / 2, 3 * PI / 2, 12)
  local ox, oy, oz = off[1], off[2], off[3]
  shift(0, 0, 0)
  off = {ox, oy, oz + 34 * explode}
  P(name .. " key", slabz(k, Zs + r - t1, Zs + r - t1 + h), BLACK)
  off = {ox, oy, oz}
end
local function circlip(name, y, x, r_groove, r_out)
  local gap = 34
  rev(name, BLACK, {{r_groove, 0}, {r_out, 0}, {r_out, 1.7}, {r_groove, 1.7}}, x, y, Zs, 1, 90 + gap / 2, 450 - gap / 2)
  for _, s in ipairs({-1, 1}) do
    local a = PI / 2 + s * (deg(gap) / 2 + 0.09)
    local cy, cz = y + (r_out + 1.4) * math.cos(a), Zs + (r_out + 1.4) * math.sin(a)
    disc(name .. " lug", {x, cy, cz}, {1, 0, 0}, 2.6, 1, 0, 1.7, BLACK)
  end
end

-- ---- bearings ----
function ngon(r, n)
  local t = {}
  for i = 0, n - 1 do t[#t + 1] = {r / 1000 * math.cos(TAU * i / n), r / 1000 * math.sin(TAU * i / n)} end
  return profile.polygon(t)
end
local function ball_bearing(name, x0, y, d, D, B, nb, db, open)
  local rp = (d + D) / 4
  local ri_o, ro_i = rp - db * 0.27, rp + db * 0.27
  local gr = db * 0.52
  local half = math.acos((rp - ri_o) / gr)
  local um = B / 2
  local c = 1.0
  local inner = {{d / 2, c}, {d / 2 + c, 0}, {ri_o - 0.5, 0}, {ri_o, 0.5}}
  for i = 0, 12 do
    local a = -half + 2 * half * i / 12
    inner[#inner + 1] = {rp - gr * math.cos(a), um + gr * math.sin(a)}
  end
  for _, p in ipairs({{ri_o, B - 0.5}, {ri_o - 0.5, B}, {d / 2 + c, B}, {d / 2, B - c}}) do inner[#inner + 1] = p end
  local outer = {{D / 2, c}, {D / 2 - c, 0}, {ro_i + 0.5, 0}, {ro_i, 0.5}}
  for i = 0, 12 do
    local a = -half + 2 * half * i / 12
    outer[#outer + 1] = {rp + gr * math.cos(a), um + gr * math.sin(a)}
  end
  for _, p in ipairs({{ro_i, B - 0.5}, {ro_i + 0.5, B}, {D / 2 - c, B}, {D / 2, B - c}}) do outer[#outer + 1] = p end
  rev(name .. " inner ring", BEAR, inner, x0, y, Zs, 1)
  if open then rev(name .. " outer ring", BEAR, outer, x0, y, Zs, 1, 180, 450)
  else rev(name .. " outer ring", BEAR, outer, x0, y, Zs, 1) end
  local rb = db / 2
  for k = 0, nb - 1 do
    local a = TAU * k / nb + PI / 2
    local cy, cz = y + rp * math.cos(a), Zs + rp * math.sin(a)
    local secs = {}
    for i = 0, 16 do
      local t = math.pi * (0.07 + 0.86 * i / 16)
      local t2 = {}
      for j = 0, 31 do
        local w = TAU * j / 32
        t2[#t2 + 1] = {rb * math.sin(t) * math.cos(w) / 1000, rb * math.sin(t) * math.sin(w) / 1000}
      end
      secs[#secs + 1] = {profile = profile.polygon(t2), at = V(x0 + um, cy, cz - rb * math.cos(t))}
    end
    P(name .. " ball", loft(secs), BEAR)
    local am = a + PI / nb
    local py, pz = y + rp * math.cos(am), Zs + rp * math.sin(am)
    P(name .. " cage rivet", cyl(1.0, V(x0 + um - rb - 0.3, py, pz), V(x0 + um + rb + 0.3, py, pz)), BRASS)
  end
  for _, u in ipairs({um - rb - 1.1, um + rb + 0.3}) do
    tube(name .. " cage", BRASS, rp + 1.3, rp - 1.3, x0 + u, x0 + u + 0.8, y, Zs, 0.2)
  end
end

-- tapered roller bearing; dir = +1 when the small roller ends point towards +x
local function taper_bearing(name, xin, y, d, D, T, nr, dir, open)
  local h = (D - d) / 2
  local k = h / 18.5
  local function ro(u) return d / 2 + (15.0 - (u - 3.5) * 2.8 / 11 / k) * k end
  local function ri(u) return d / 2 + (5.0 - (u - 3.5) * 1.2 / 11 / k) * k end
  local ua, ub = 3.3 * T / 18.25, 14.8 * T / 18.25
  local cone = {{d / 2, 1}, {d / 2 + 1, 0}, {ri(ua) + 3.0 * k, 0}, {ri(ua) + 3.0 * k, ua - 0.3},
    {ri(ua), ua}, {ri(ub), ub}, {ri(ub) + 1.8 * k, ub + 0.2}, {ri(ub) + 1.8 * k, T - 1.4},
    {ri(ub) + 0.6 * k, T - 1.2}, {d / 2 + 1, T - 1.2}, {d / 2, T - 2.2}}
  local cup = {{ro(ua), ua}, {D / 2 - 1.5, ua}, {D / 2, ua + 1.5}, {D / 2, T - 1.5}, {D / 2 - 1.5, T}, {ro(T), T}}
  rev(name .. " cone", BEAR, cone, xin, y, Zs, dir)
  if open then
    local a0, a1_ = 180, 450
    rev(name .. " cup", BEAR, cup, xin, y, Zs, dir, a0, a1_)
  else
    rev(name .. " cup", BEAR, cup, xin, y, Zs, dir)
  end
  local u0, u1 = ua + 0.25, ub - 0.25
  local r0, r1 = (ro(u0) - ri(u0)) / 2 * 0.985, (ro(u1) - ri(u1)) / 2 * 0.985
  local c0, c1 = (ro(u0) + ri(u0)) / 2, (ro(u1) + ri(u1)) / 2
  local L = math.sqrt((u1 - u0) ^ 2 + (c1 - c0) ^ 2)
  local taper = math.floor(r1 / r0 * 10000 + 0.5) / 10000
  for i = 0, nr - 1 do
    local a = TAU * i / nr + PI / 2
    local ca, sa = math.cos(a), math.sin(a)
    P(name .. " roller", sweep(polyline({V(xin + dir * u0, y + c0 * ca, Zs + c0 * sa),
      V(xin + dir * u1, y + c1 * ca, Zs + c1 * sa)}), ngon(r0, 32), {scale = taper}), BEAR)
    local am = a + PI / nr
    local cm, sm = math.cos(am), math.sin(am)
    P(name .. " cage bar", cyl(0.9 * k, V(xin + dir * (u0 - 0.6), y + (c0 + 1.2 * k) * cm, Zs + (c0 + 1.2 * k) * sm),
      V(xin + dir * (u1 + 0.6), y + (c1 + 1.2 * k) * cm, Zs + (c1 + 1.2 * k) * sm)), BRASS)
  end
  for _, e in ipairs({{u0 - 1.0, c0}, {u1 + 0.2, c1}}) do
    local rc = e[2] + 1.2 * k
    rev(name .. " cage", BRASS, {{rc - 1.1 * k, 0}, {rc + 1.1 * k, 0}, {rc + 1.1 * k, 0.9}, {rc - 1.1 * k, 0.9}},
      xin + dir * e[1], y, Zs, dir)
  end
end

-- ---- end covers, shims, seals ----
-- cover on the boss face at x = side * XO; spigot reaches the bearing outer ring at |x| = xb
local function cover(name, side, y, D, rb, xb, shaft_r, half_open, dx)
  local face = XO + 0.6
  local open = shaft_r ~= nil
  local a0, a1_
  if half_open then a0, a1_ = 180, 360 end
  local function turn(prof, x, mat, nm)
    rev(nm, mat, prof, x, y, Zs, side, a0, a1_)
    if half_open and mat ~= BRASS then
      for _, w in ipairs({1, -1}) do
        local q = {}
        for i = 1, #prof do q[i] = {x + side * prof[i][2], y + w * math.max(prof[i][1], 0.05)} end
        sheet(nm .. " section", q, Zs - 0.1, Zs + 0.3, CUT)
      end
    end
  end
  shift(dx, 0, 0)
  local s = side
  local shim = {{D / 2 + 0.2, 0}, {rb - 1.5, 0}, {rb - 1.5, 0.6}, {D / 2 + 0.2, 0.6}}
  rev(name .. " shim", BRASS, shim, s * XO, y, Zs, s, a0, a1_)
  shift(dx + (dx > 0 and 34 or -34), 0, 0)
  local ri_sp = D / 2 - 5
  local spl = xb - face -- negative: spigot points inwards
  local fr = rb - 1
  local prof
  if open then
    local seal_ro = math.min(shaft_r + 11, D / 2 - 6.5)
    prof = {{ri_sp, spl}, {D / 2 - 1.2, spl}, {D / 2 - 0.05, spl + 1.2}, {D / 2 - 0.05, 0},
      {fr - 1.5, 0}, {fr, 1.5}, {fr, 8}, {fr - 2, 10}, {seal_ro + 6, 10}, {seal_ro + 4, 13},
      {seal_ro - 2, 13}, {seal_ro - 2, 11}, {seal_ro, 11}, {seal_ro, 2}, {ri_sp, 2}}
    turn(prof, s * face, CAP, name)
    shift(dx + (dx > 0 and 92 or -92), 0, 0)
    local sx = face + 2.4
    turn({{seal_ro - 1.4, 0}, {seal_ro - 0.02, 0}, {seal_ro - 0.02, 8}, {seal_ro - 1.4, 8}}, s * sx, RUBBER, name .. " seal case")
    turn({{shaft_r + 0.05, 5.4}, {shaft_r + 1.4, 4.2}, {shaft_r + 4.8, 1.5}, {seal_ro - 1.4, 0},
      {seal_ro - 1.4, 2}, {shaft_r + 5.6, 3.2}, {shaft_r + 3.4, 6.8}, {shaft_r + 1.2, 7.4},
      {shaft_r + 0.05, 6.4}}, s * sx, RUBBER, name .. " seal lip")
    local tor = {}
    for i = 0, 11 do
      local a = TAU * i / 12
      tor[#tor + 1] = {shaft_r + 2.6 + 1.0 * math.cos(a), 5.8 + 1.0 * math.sin(a)}
    end
    turn(tor, s * sx, BRASS, name .. " garter spring")
  else
    prof = {{0, 4}, {ri_sp - 1, 4}, {ri_sp, 3}, {ri_sp, spl}, {D / 2 - 1.2, spl}, {D / 2 - 0.05, spl + 1.2},
      {D / 2 - 0.05, 0}, {fr - 1.5, 0}, {fr, 1.5}, {fr, 8}, {fr - 2, 10}, {D / 2 - 8, 10}, {D / 2 - 10, 8}, {0, 8}}
    turn(prof, s * face, CAP, name)
  end
  shift(dx + (dx > 0 and 140 or -140), 0, 0)
  local pcd = (D / 2 + rb) / 2 + 0.3
  for i = 0, 5 do
    local a = PI / 6 + i * PI / 3
    if not (half_open and math.sin(a) > 0) then
      shcs(name .. " screw", s * (face + 10), y + pcd * math.cos(a), Zs + pcd * math.sin(a), s, 6.4)
    end
  end
  shift(0, 0, 0)
end

-- =================== gear train ===================
local lift = 150 -- height of the shafts above the housing in the exploded view
local open_x = cutaway > 0 and explode == 0

local x1a, x1b = -36 - b1 / 2 - 2, -36 + b1 / 2 + 2 -- input pinion
local x2a, x2b = -36 - b1 / 2, -36 + b1 / 2         -- wheel 1
local x3a, x3b = 24 - b2 / 2 - 3, 24 + b2 / 2 + 2   -- pinion 2
local x4a, x4b = 24 - b2 / 2, 24 + b2 / 2           -- wheel 2
local r1 = mn1 / math.cos(beta1) * z1 / 2
local r3 = mn2 / math.cos(beta2) * z3 / 2
local rin1, rin3 = r1 - 1.25 * mn1 - 2, r3 - 1.25 * mn2 - 3

-- phases: at the reference plane a pinion tooth and a wheel space lie on the line of centres
shift(0, 0, lift)
toothed("Pinion z1", z1, mn1, beta1, 1, Y1, x1a, x1b, rin1, 0, -36, GEAR)
shift(-70, 0, lift)
wheel("Wheel z2", z2, mn1, beta1, -1, Y2, x2a, x2b, 21, 12, 3.3, 32, PI + PI / z2, -36)
shift(0, 0, lift)
toothed("Pinion z3", z3, mn2, beta2, 1, Y2, x3a, x3b, rin3, 0, 24, GEAR)
shift(-95, 0, lift)
wheel("Wheel z4", z4, mn2, beta2, -1, Y3, x4a, x4b, 30, 18, 4.4, 47, PI + PI / z4, 24)

-- input shaft
shift(0, 0, lift)
turned("Input shaft", Y1, {{-104, -80 - 2.2, 14}, {-82.2, -80.4, 13.2}, {-80.4, -64, 15}, {-64, x1a, 18},
  {x1a, x1b, rin1}, {x1b, -10, 18}, {-10, 64, 16}, {64, 80, 15}, {80, 82, 13}})
keyed("Input shaft end", Y1, -150, -104, 12, 8, 4, 7)
-- intermediate shaft
turned("Intermediate shaft", Y2, {{-82.25, -64, 17.5}, {-64, x2a, 20}})
keyed("Intermediate seat", Y2, x2a, x2b, 21, 12, 5, 8)
turned("Intermediate shaft collar", Y2, {{x2b, x3a - 6, 26}, {x3a - 6, x3a, 22}, {x3a, x3b, rin3},
  {x3b, 64, 21}, {64, 82.25, 17.5}})
-- output shaft
turned("Output shaft", Y3, {{-85.75, -64, 25}, {-64, x4a, 27.5}})
keyed("Output seat", Y3, x4a, x4b, 30, 18, 7, 11)
turned("Output shaft collar", Y3, {{x4b, 58, 36}, {58, 64, 30}, {64, 85.75, 25}, {85.75, 112, 24}, {112, 116, 22}})
keyed("Output shaft end", Y3, 116, 180, 21, 12, 5, 8)

-- spacers
shift(-135, 0, lift)
tube("Spacer sleeve", STEEL, 26, 20.05, -64, x2a, Y2, Zs)
shift(-165, 0, lift)
tube("Spacer sleeve", STEEL, 33, 27.55, -64, x4a, Y3, Zs)

-- bearings
shift(-70, 0, lift); ball_bearing("Bearing 6206", -80, Y1, 30, 62, 16, 9, 9.5, false)
shift(70, 0, lift); ball_bearing("Bearing 6206", 64, Y1, 30, 62, 16, 9, 9.5, open_x)
shift(-190, 0, lift); taper_bearing("Bearing 30207", -64, Y2, 35, 72, 18.25, 17, -1, false)
shift(75, 0, lift); taper_bearing("Bearing 30207", 64, Y2, 35, 72, 18.25, 17, 1, open_x)
shift(-225, 0, lift); taper_bearing("Bearing 30210", -64, Y3, 50, 90, 21.75, 19, -1, false)
shift(75, 0, lift); taper_bearing("Bearing 30210", 64, Y3, 50, 90, 21.75, 19, 1, open_x)
shift(-105, 0, lift)
circlip("Circlip", Y1, -82.1, 13.2, 17)

-- bores: axis y, bearing outside diameter, boss radius, bearing outer face |x|
local bores = {{Y1, 62, 45, 80}, {Y2, 72, 49, 82.25}, {Y3, 90, 59, 85.75}}

-- covers: -x side (input shaft goes out), +x side (output shaft goes out)
local function cov(i, side, shaft_r, half, dx)
  local b = bores[i]
  off = {0, 0, lift * explode}
  cover("Cover " .. i .. (side > 0 and "B" or "A"), side, b[1], b[2], b[3], b[4], shaft_r, half, dx)
end
-- cover() sets its own offsets; keep them at shaft height
local plain_shift = shift
shift = function(dx, dy, dz) off = {dx * explode, 0, lift * explode} end
cov(1, -1, 14, false, -150); cov(2, -1, nil, false, -240); cov(3, -1, nil, false, -270)
cov(1, 1, nil, open_x, 110); cov(2, 1, nil, open_x, 120); cov(3, 1, 24, open_x, 120)
shift = plain_shift
shift(0, 0, 0)

-- =================== housing ===================
local CY = {{Y1, 0}, {Y2, 0}, {Y3, 0}}
-- upper envelope of three circles about the shaft axes, left to right in (y, z)
local function envelope(R, t)
  local pts = {}
  for i, c in ipairs(CY) do
    for k = 0, 90 do
      local a = PI * k / 90
      pts[#pts + 1] = {c[1] + (R[i] + t) * math.cos(a), Zs + (R[i] + t) * math.sin(a)}
    end
  end
  table.sort(pts, function(p, q) return p[1] < q[1] or (p[1] == q[1] and p[2] < q[2]) end)
  local h = {}
  for _, p in ipairs(pts) do
    while #h >= 2 do
      local o, a = h[#h - 1], h[#h]
      if (a[1] - o[1]) * (p[2] - o[2]) - (a[2] - o[2]) * (p[1] - o[1]) >= -1e-7 then h[#h] = nil else break end
    end
    if #h == 0 or math.abs(p[1] - h[#h][1]) > 0.05 or math.abs(p[2] - h[#h][2]) > 0.05 then h[#h + 1] = p end
  end
  if h[1][2] > Zs + 0.01 then table.insert(h, 1, {h[1][1], Zs}) else h[1][2] = Zs end
  if h[#h][2] > Zs + 0.01 then h[#h + 1] = {h[#h][1], Zs} else h[#h][2] = Zs end
  return h
end
local R = {44, 86, 108}
local WT = 9
local inner, outer = envelope(R, 0), envelope(R, WT)
local yi0, yi1 = inner[1][1], inner[#inner][1]
local yo0, yo1 = outer[1][1], outer[#outer][1]
local GAP = 0

-- upper cover
shift(0, 0, 360)
local xe = XB
if open_x then xe = XCUT end
local band = {}
for i = 1, #outer do band[#band + 1] = {outer[i][1], outer[i][2] + GAP} end
for i = #inner, 1, -1 do band[#band + 1] = {inner[i][1], inner[i][2] + GAP} end
P("Upper cover shell", slabx(band, -XB, xe), CAST)
if open_x then
  -- section face of the shell: short pieces along its middle line
  local mid = envelope(R, WT / 2)
  local from = mid[1]
  for i = 2, #mid do
    local q = mid[i]
    local L = math.sqrt((q[1] - from[1]) ^ 2 + (q[2] - from[2]) ^ 2)
    if L >= 7 or (i == #mid and L >= 5.05) then
      P("Upper cover section", extrude(profile.rect(mm_(0.6), mm_(WT)), V(xe + 0.3, from[1], from[2] + GAP), V(xe + 0.3, q[1], q[2] + GAP)), CUT)
      from = q
    end
  end
end

local function endwall_up()
  local t = {}
  t[#t + 1] = {yi0, Zs + GAP}
  for _, b in ipairs(bores) do arcpts(t, b[1], Zs + GAP, b[2] / 2, PI, 0, 28) end
  for i = #inner, 1, -1 do
    if inner[i][2] > Zs + 0.01 then t[#t + 1] = {inner[i][1], inner[i][2] + GAP} end
  end
  t[#t + 1] = nil
  t[#t + 1] = {inner[#inner - 1][1], inner[#inner - 1][2] + GAP}
  return t
end
local function endwall_outline()
  local t = {{yi0, Zs + GAP}}
  for _, b in ipairs(bores) do arcpts(t, b[1], Zs + GAP, b[2] / 2, PI, 0, 28) end
  t[#t + 1] = {yi1, Zs + GAP}
  for i = #inner - 1, 2, -1 do t[#t + 1] = {inner[i][1], inner[i][2] + GAP} end
  return t
end
for _, s in ipairs({-1, 1}) do
  if not (open_x and s > 0) then
    P("Upper end wall", slabx(endwall_outline(), math.min(s * XW, s * XB), math.max(s * XW, s * XB)), CAST)
    for _, b in ipairs(bores) do
      P("Upper bearing boss", slabx(sector(b[1], Zs + GAP, b[2] / 2, b[3], 0, PI, 40),
        math.min(s * XB, s * XO), math.max(s * XB, s * XO)), CAST)
      rev("Boss face", CAP, {{b[2] / 2, 0}, {b[3] - 1.2, 0}, {b[3] - 1.2, 0.4}, {b[2] / 2, 0.4}},
        s * XO, b[1], Zs + GAP, s, 0, 180)
    end
  end
end

-- split flange: side strips and end strips between the bores
local FT, FW = 12, 24
local fy0, fy1 = yo0 - FW, yo1 + FW
local function rrect(x0, x1, y0, y1, r, corners)
  local t = {}
  arcpts(t, x1 - r, y1 - r, r, 0, PI / 2, 8)
  arcpts(t, x0 + r, y1 - r, r, PI / 2, PI, 8)
  arcpts(t, x0 + r, y0 + r, r, PI, 3 * PI / 2, 8)
  arcpts(t, x1 - r, y0 + r, r, 3 * PI / 2, TAU, 8)
  return t
end
local function side_strip(y0, y1)
  local t = {}
  if y0 < (fy0 + fy1) / 2 then
    arcpts(t, -XO + 14, y0 + 14, 14, PI, 3 * PI / 2, 8)
    arcpts(t, XO - 14, y0 + 14, 14, 3 * PI / 2, TAU, 8)
    t[#t + 1] = {XO, y1}; t[#t + 1] = {-XO, y1}
  else
    t[#t + 1] = {-XO, y0}; t[#t + 1] = {XO, y0}
    arcpts(t, XO - 14, y1 - 14, 14, 0, PI / 2, 8)
    arcpts(t, -XO + 14, y1 - 14, 14, PI / 2, PI, 8)
  end
  return t
end
local function flange(z0, z1, dz)
  shift(0, 0, dz)
  P("Split flange", slabz(side_strip(fy0, yi0), z0, z1), CAST)
  P("Split flange", slabz(side_strip(yi1, fy1), z0, z1), CAST)
  local cuts = {yi0}
  for _, b in ipairs(bores) do cuts[#cuts + 1] = b[1] - b[2] / 2; cuts[#cuts + 1] = b[1] + b[2] / 2 end
  cuts[#cuts + 1] = yi1
  for _, s in ipairs({-1, 1}) do
    for i = 1, #cuts, 2 do
      if cuts[i + 1] - cuts[i] > 0.5 and not (open_x and s > 0 and dz > 0 and i > 1 and i < #cuts - 1) then
        local x0, x1 = math.min(s * XW, s * XO), math.max(s * XW, s * XO)
        P("Split flange", slabz({{x0, cuts[i]}, {x1, cuts[i]}, {x1, cuts[i + 1]}, {x0, cuts[i + 1]}}, z0, z1), CAST)
      end
    end
  end
end
flange(Zs + GAP, Zs + GAP + FT, 360)
flange(Zs - FT, Zs, 0)

-- flange bolts, dowels
local bolts = {}
for _, y in ipairs({fy0 + 11, fy1 - 11}) do
  for _, x in ipairs({-72, -24, 24, 72}) do bolts[#bolts + 1] = {x, y} end
end
for _, s in ipairs({-1, 1}) do
  bolts[#bolts + 1] = {s * 84, (Y2 + 49 + Y3 - 59) / 2}
end
for i, b in ipairs(bolts) do
  if not (open_x and b[1] == 84) then
  shift(0, 0, 440)
  hexhead("Flange bolt", {b[1], b[2], Zs + GAP + FT}, {0, 0, 1}, 16, 7, 0.2 + i * 0.37)
  shift(0, 0, 0)
  P("Flange bolt shank", cyl(4.9, V(b[1], b[2], Zs - FT), V(b[1], b[2], Zs + GAP + FT)), BLACK)
  hexhead("Flange nut", {b[1], b[2], Zs - FT}, {0, 0, -1}, 16, 8, 0.5 + i * 0.21)
  end
end
shift(0, 0, 440)
for _, d in ipairs({{48, fy0 + 11}, {-48, fy1 - 11}}) do
  local x, y = d[1], d[2]
  ring({{0, 0}, {3.4, 0}, {4, 0.8}, {4, 16}, {3.2, 17.5}, {0, 17.5}}, {x, y, Zs + GAP + FT - 12}, {0, 0, 1}, nil, nil, "Dowel pin", STEEL)
end

-- lower housing: U wall, bottom, end walls
shift(0, 0, 0)
local ZB, ZF = 12, 22
local function lower_u()
  local t = {{yo0, Zs - FT}}
  arcpts(t, yo0 + 24, ZB + 24, 24, PI, 3 * PI / 2, 14)
  arcpts(t, yo1 - 24, ZB + 24, 24, 3 * PI / 2, TAU, 14)
  t[#t + 1] = {yo1, Zs - FT}
  t[#t + 1] = {yi1, Zs - FT}
  arcpts(t, yi1 - 15, ZF + 15, 15, TAU, 3 * PI / 2, 14)
  arcpts(t, yi0 + 15, ZF + 15, 15, 3 * PI / 2, PI, 14)
  t[#t + 1] = {yi0, Zs - FT}
  return t
end
P("Lower housing wall", slabx(lower_u(), -XB, XB), CAST)
for _, s in ipairs({-1, 1}) do
  local t = {}
  arcpts(t, yi0 + 15, ZF + 15, 15, PI, 3 * PI / 2, 14)
  arcpts(t, yi1 - 15, ZF + 15, 15, 3 * PI / 2, TAU, 14)
  t[#t + 1] = {yi1, Zs}
  for i = #bores, 1, -1 do
    local b = bores[i]
    arcpts(t, b[1], Zs, b[2] / 2, 0, -PI, 28)
  end
  t[#t + 1] = {yi0, Zs}
  P("Lower end wall", slabx(t, math.min(s * XW, s * XB), math.max(s * XW, s * XB)), CAST)
  for _, b in ipairs(bores) do
    P("Lower bearing boss", slabx(sector(b[1], Zs, b[2] / 2, b[3], PI, TAU, 40),
      math.min(s * XB, s * XO), math.max(s * XB, s * XO)), CAST)
    rev("Boss face", CAP, {{b[2] / 2, 0}, {b[3] - 1.2, 0}, {b[3] - 1.2, 0.4}, {b[2] / 2, 0.4}},
      s * XO, b[1], Zs, s, 180, 360)
    -- rib from the base up into the boss
    local top = Zs - b[3] + 4
    P("Boss rib", slaby({{s * XB, ZF}, {s * (XB + 5), ZF}, {s * (XO - 2), top}, {s * XB, top}}, b[1] - 5, b[1] + 5), CAST)
  end
  -- base ledge
  P("Base ledge", slabz({{s * XB, yo0 + 20}, {s * (XB + 6), yo0 + 24}, {s * (XB + 6), yo1 - 24}, {s * XB, yo1 - 20}}, ZB + 2, ZF + 2), CAST)
end
-- feet with open slots, and their gussets
for _, s in ipairs({-1, 1}) do
  local yw = s < 0 and yo0 or yo1
  local out = yw + s * 40
  for _, xc in ipairs({-48, 48}) do
    local t = {{xc - 24, yw - s * 8}, {xc + 24, yw - s * 8}}
    arcpts(t, xc + 16, out - s * 8, 8, 0, s * PI / 2, 6)
    t[#t + 1] = {xc + 6.5, out}
    arcpts(t, xc, out - s * 17, 6.5, 0, -s * PI, 16)
    t[#t + 1] = {xc - 6.5, out}
    arcpts(t, xc - 16, out - s * 8, 8, s * PI / 2, s * PI, 6)
    P("Mounting foot", slabz(t, 0, 18), CAST)
    disc("Spot face", {xc, out - s * 17, 18}, {0, 0, 1}, 13, 6.6, 0, 0.6, CAP)
    for _, gx in ipairs({-20, 13}) do
      local x0 = xc + gx
      local q = {{yw - s * 2, 18}, {yw + s * 24, 18}, {yw - s * 2, 58}}
      P("Foot gusset", extrude(poly(q), V(x0, 0, 0), V(x0 + 7, 0, 0)), CAST)
    end
  end
end

-- oil sight glass and drain plug on the near side wall
local function along_y(ro, ri, x, z, y0, y1, mat, name)
  disc(name, {x, y0, z}, {0, -1, 0}, ro, ri, 0, y0 - y1, mat)
end
along_y(22, 12, 30, 64, yo0 + 1, yo0 - 6, CAST, "Sight glass boss")
along_y(19, 13, 30, 64, yo0 - 6, yo0 - 11, BRASS, "Sight glass bezel")
along_y(13, 0, 30, 64, yo0 - 6, yo0 - 9, GLASS, "Sight glass")
along_y(13, 0, 30, 64, yo0 - 4.5, yo0 - 5, BEAR, "Sight glass reflector")
along_y(1.8, 0, 30, 64, yo0 - 9, yo0 - 9.3, CUT, "Oil level mark")
for i = 0, 2 do
  local a = PI / 2 + i * TAU / 3
  along_y(2.2, 0.9, 30 + 16 * math.cos(a), 64 + 16 * math.sin(a), yo0 - 11, yo0 - 13, BLACK, "Bezel screw")
end
along_y(15, 0, -34, 36, yo0 + 1, yo0 - 4, CAST, "Drain boss")
hexhead("Drain plug", {-34, yo0 - 4, 36}, {0, -1, 0}, 17, 8, 0.1)

-- inspection cover on the sloping top, with gasket, screws and breather
shift(0, 0, 440)
do
  -- flat pad raised out of the sloping top
  local ny, nz = 0, 1
  local slope = ((R[2] + WT) - (R[3] + WT)) / (Y3 - Y2)
  local up = math.sqrt(1 - slope * slope)
  local py = (Y2 + Y3) / 2 + (R[2] + R[3] + 2 * WT) / 2 * slope
  local pz = Zs + GAP + (R[2] + R[3] + 2 * WT) / 2 * up + 41 * math.abs(slope) / up
  local x = -46
  local function at(k, du, dv)
    du, dv = du or 0, dv or 0
    return V(x + du, py + ny * k + nz * dv, pz + nz * k - ny * dv)
  end
  local function plate_(w, h, r, k0, k1, mat, name)
    P(name, extrude(poly(rrect(-w / 2, w / 2, -h / 2, h / 2, r)), at(k0), at(k1)), mat)
  end
  plate_(52, 82, 9, -17, 3, CAST, "Inspection boss")
  plate_(51.4, 81.4, 8.8, -2, 4, RUBBER, "Inspection gasket")
  plate_(52, 82, 9, 4, 10, CAP, "Inspection cover")
  plate_(34, 60, 7, 6, 11.5, CAP, "Inspection cover pad")
  for _, du in ipairs({-19, 19}) do
    for _, dv in ipairs({-34, 34}) do
      disc("Cover screw washer", {x + du, py + dv, pz}, {0, 0, 1}, 5.6, 3, 10, 11, STEEL)
      P("Cover screw", extrude(poly(hexpts(9, du * 0.1)), at(9, du, dv), at(15, du, dv)), BLACK)
    end
  end
  P("Breather seat", extrude(poly(hexpts(20, 0.2)), at(11.5), at(17)), BRASS)
  P("Breather neck", cyl(6, at(17), at(24)), BRASS)
  ring({{0, 0}, {12, 0}, {13, 1}, {13, 7}, {10, 10.5}, {5, 12}, {0, 12}}, {x, py, pz + 23}, {0, 0, 1}, nil, nil, "Breather cap", BLACK)
end
-- lifting eyes
for _, e in ipairs({{-46, Y1, R[1] + WT}, {-46, Y3 + 16, math.sqrt((R[3] + WT) ^ 2 - 16 ^ 2)}}) do
  local x, y, z = e[1], e[2], Zs + GAP + e[3]
  ring({{0, 0}, {13, 0}, {13, 4}, {11, 6}, {0, 6}}, {x, y, z - 2}, {0, 0, 1}, nil, nil, "Lifting eye boss", CAST)
  P("Lifting eye collar", cyl(9.5, V(x, y, z + 2), V(x, y, z + 8)), BLACK)
  local tor = {}
  for i = 0, 15 do
    local a = TAU * i / 16
    tor[#tor + 1] = {11 + 3.6 * math.cos(a), 3.6 * math.sin(a)}
  end
  ring(tor, {x, y, z + 19}, {0, 1, 0}, nil, nil, "Lifting eye", BLACK)
end

if floor == 1 then
  part("Studio floor", extrude(profile.rect(12, 12), vec3(0, 0.14, -0.02), vec3(0, 0.14, 0)), "Paint backdrop #9b9fa3")
  material{name = "Paint backdrop", roughness = 0.9, metallic = 0}
end

print(string.format("GEOM beta1=%.3f beta2=%.3f ratio=%.3f", beta1 * 180 / PI, beta2 * 180 / PI, z2 / z1 * z4 / z3))
