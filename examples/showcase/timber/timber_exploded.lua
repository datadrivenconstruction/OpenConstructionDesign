-- Reading hall in glued laminated timber: tree columns branching into a coffered roof.
-- An architectural study model; it has not been structurally designed or verified.
local scene = param("scene", "exploded")           -- "hall", "node" (one tree) or "exploded" (its joint)
local bays = param("bays", 4, {min = 2, max = 8})           -- tree columns per row
local module_ = param("module", "1.8 m", {min = "1.5 m", max = "2.2 m"}) -- coffer grid
local zn = param("node_height", "3.5 m", {min = "3 m", max = "4.2 m"})   -- top of the trunk
local soffit = param("soffit", "6.3 m", {min = "5.8 m", max = "7 m"})     -- underside of the roof beams
local explode = param("explode", "0.55 m", {min = "0 m", max = "1.5 m"})

local M = module_
local nx, ny = 4 * bays, 8                     -- coffer cells
local L, W = nx * M, ny * M
local UP = vec3(0, 0, 1)

local TA, TB = "glulam light #d6ad7b", "glulam shade #b4824f"
-- upright lamellas take a plain finish: the wood texture would run its grain across them
local VA, VB = "paint larch light #c8955f", "paint larch shade #ad7a48"
local BOARD_A, BOARD_B = "timber boards #d2ab7c", "timber boards shade #c79e6f"
local STEEL = "steel dark #43474d"
local BRIGHT = "steel zinc #9aa1a8"
local WELD = "steel weld #383b40"
local PLUG = "timber plug #8d6238"
local STONE_A, STONE_B = "render stone #c4beb1", "render stone shade #bab3a5"
local BED = "concrete screed #77726a"
local GLASS = "glass #b7cbd3"
local ALU = "aluminium dark #55595f"
local OAK, OAK_B = "oak table #9a6b41", "oak table shade #8e603a"
local LAMP = "light panel #fff0d4"
local SHADE = "steel shade #2f3236"

local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude(profile.polygon{{x0, y0}, {x1, y0}, {x1, y1}, {x0, y1}},
    vec3(0, 0, z0), vec3(0, 0, z1)), mat)
end
local function cyl(name, a, b, r, mat) return part(name, extrude(profile.circle(r), a, b), mat) end
local function ring(name, a, b, ro, ri, mat) return part(name, extrude(profile.ring(ro, ri), a, b), mat) end
local function hex(name, a, b, r, mat)
  local p = {}
  for i = 0, 5 do p[#p + 1] = {r * math.cos(i * math.pi / 3), r * math.sin(i * math.pi / 3)} end
  return part(name, extrude(profile.polygon(p), a, b), mat)
end
-- washer and hex nut (or head) on a face at p, pointing along the unit vector n
local function nut(p, n, d)
  ring("washer", p, p + n * mm(6), d * 1.35, d * 0.55, BRIGHT)
  hex("nut", p + n * mm(6), p + n * (mm(6) + d * 0.8), d * 0.9, BRIGHT)
  cyl("thread", p + n * (mm(6) + d * 0.8), p + n * (mm(6) + d * 1.3), d * 0.5, BRIGHT)
end
local function bolt(a, b, d, pull)           -- a, b: the two timber faces
  local n = (b - a):unit()
  local o = n * (pull or 0)
  cyl("bolt shank", a + o, b + o, d / 2, BRIGHT)
  ring("washer", a + o - n * mm(6), a + o, d * 1.35, d * 0.55, BRIGHT)
  hex("bolt head", a + o - n * (mm(6) + d * 0.7), a + o - n * mm(6), d * 0.9, BRIGHT)
  nut(b + o, n, d)
end
local function dowel(a, b, d, pull)          -- steel dowel, ends covered by timber plugs
  local n = (b - a):unit()
  local o = n * (pull or 0)
  cyl("dowel", a + n * mm(14) + o, b - n * mm(14) + o, d / 2, BRIGHT)
  local po = (pull and pull ~= 0) and n * (math.abs(pull) * 0.45) * (pull > 0 and 1 or -1) or vec3(0, 0, 0)
  cyl("plug", a - n * mm(1) + o + po, a + n * mm(13) + o + po, d / 2 + mm(3), PLUG)
  cyl("plug", b - n * mm(13) + o + po, b + n * mm(1) + o + po, d / 2 + mm(3), PLUG)
end
-- vertical steel plate in the plane spanned by the horizontal unit e and z; pts are {r, z}
local function fin(name, o, e, pts, t, mat)
  local n = e:cross(UP)
  return part(name, extrude(profile.polygon(pts), o - n * (t / 2), o + n * (t / 2)), mat or STEEL)
end

-- glued laminated member: lamellas stacked across the profile y axis, alternating two shades.
-- x0..x1 is the part of the width this piece covers (profile x), chamfer trims the outer lamellas.
local function glulam(name, role, a, b, x0, x1, h, chamfer)
  local upright = math.abs((b - a):unit().z) > 0.9
  local n = math.max(1, math.floor(h / mm(40) + 0.5))
  local t = h / n
  for k = 0, n - 1 do
    local y0, y1 = -h / 2 + k * t, -h / 2 + (k + 1) * t
    local l, r, l2, r2 = x0, x1, x0, x1
    if chamfer and k == 0 then l, r = x0 + chamfer, x1 - chamfer end
    if chamfer and k == n - 1 then l2, r2 = x0 + chamfer, x1 - chamfer end
    member{from = a, to = b, role = role, name = name,
      profile = profile.polygon{{l, y0}, {r, y0}, {r2, y1}, {l2, y1}},
      material = (k % 2 == 0) and (upright and VA or TA) or (upright and VB or TB)}
  end
end

-- ---- tree column ----
local TW = 0.36                                 -- trunk section
local BW, SLOT = 0.20, 0.013                    -- branch section, slot for the steel plate
local ZO = zn + 0.15                            -- where the branch axes meet
local FOOT = 0.20                               -- underside of the trunk above the floor

local function foot(cx, cy)
  local c = vec3(cx, cy, 0)
  box("base plate", cx - 0.19, cy - 0.19, 0, cx + 0.19, cy + 0.19, 0.022, STEEL)
  for _, s in ipairs{{-1, -1}, {1, -1}, {1, 1}, {-1, 1}} do
    nut(vec3(cx + s[1] * 0.145, cy + s[2] * 0.145, 0.022), UP, mm(20))
  end
  local ex = vec3(1, 0, 0)
  local ey = vec3(0, 1, 0)
  -- two cheek plates in the y-z plane, pin along x, one tongue between them
  for _, s in ipairs{-1, 1} do
    fin("foot cheek", c + ex * (s * 0.020), ey,
      {{-0.11, 0.022}, {0.11, 0.022}, {0.05, 0.135}, {-0.05, 0.135}}, mm(14))
    cyl("weld", vec3(cx + s * 0.028, cy - 0.11, 0.023), vec3(cx + s * 0.028, cy + 0.11, 0.023), mm(5), WELD)
    ring("pin cap", vec3(cx + s * 0.027, cy, 0.092), vec3(cx + s * 0.039, cy, 0.092), mm(30), mm(17), BRIGHT)
    cyl("pin end", vec3(cx + s * 0.039, cy, 0.092), vec3(cx + s * 0.050, cy, 0.092), mm(12), BRIGHT)
  end
  cyl("pin", vec3(cx - 0.027, cy, 0.092), vec3(cx + 0.027, cy, 0.092), mm(17), BRIGHT)
  fin("foot tongue", c, ey, {{-0.045, 0.060}, {0.045, 0.060}, {0.10, FOOT - 0.018}, {-0.10, FOOT - 0.018}}, mm(24))
  box("foot head plate", cx - 0.17, cy - 0.17, FOOT - 0.018, cx + 0.17, cy + 0.17, FOOT, STEEL)
end

local function trunk(cx, cy)
  local bottom, top = FOOT, zn
  local za, zb = bottom + 0.55, top - 0.50
  local function seg(z0, z1, x0, x1)
    glulam("trunk", "column", vec3(cx, cy, z0), vec3(cx, cy, z1), x0, x1, TW, 0.012)
  end
  seg(bottom, za, -TW / 2, -SLOT / 2); seg(bottom, za, SLOT / 2, TW / 2)
  seg(za, zb, -TW / 2, TW / 2)
  seg(zb, top, -TW / 2, -SLOT / 2); seg(zb, top, SLOT / 2, TW / 2)
  local ey = vec3(0, 1, 0)
  fin("trunk knife plate", vec3(cx, cy, 0), ey,
    {{-0.12, FOOT}, {0.12, FOOT}, {0.12, za - 0.02}, {-0.12, za - 0.02}}, mm(12))
  fin("trunk knife plate", vec3(cx, cy, 0), ey,
    {{-0.12, zb + 0.02}, {0.12, zb + 0.02}, {0.12, zn}, {-0.12, zn}}, mm(12))
  for _, z in ipairs{FOOT + 0.14, FOOT + 0.29, FOOT + 0.44, zn - 0.36, zn - 0.22, zn - 0.09} do
    for _, dy in ipairs{-0.07, 0.07} do
      dowel(vec3(cx - TW / 2, cy + dy, z), vec3(cx + TW / 2, cy + dy, z), mm(16))
    end
  end
end

-- the four branches and the steel node; ex = explode distance
local function crown(cx, cy, ex)
  local lift = ex * 0.55
  local O = vec3(cx, cy, ZO)
  box("node base plate", cx - 0.18, cy - 0.18, zn + lift, cx + 0.18, cy + 0.18, zn + 0.022 + lift, STEEL)
  for _, s in ipairs{{-1, -1}, {1, -1}, {1, 1}, {-1, 1}} do
    nut(vec3(cx + s[1] * 0.14, cy + s[2] * 0.14, zn + 0.022 + lift), UP, mm(16))
  end
  local core0, core1 = zn + 0.022 + lift * 1.6, ZO + 0.45 + lift * 1.6
  ring("node core", vec3(cx, cy, core0), vec3(cx, cy, core1), mm(84), mm(72), STEEL)
  cyl("node cap", vec3(cx, cy, core1), vec3(cx, cy, core1 + 0.016), mm(96), STEEL)
  part("weld", revolve_axis({{mm(83), 0}, {mm(96), 0}, {mm(84), mm(12)}}, vec3(cx, cy, core0), vec3(cx, cy, core0 + 1)), WELD)
  part("weld", revolve_axis({{mm(83), -mm(10)}, {mm(95), 0}, {mm(83), 0}}, vec3(cx, cy, core1), vec3(cx, cy, core1 + 1)), WELD)

  local zt = soffit - 0.10
  for _, s in ipairs{{1, 1}, {-1, 1}, {-1, -1}, {1, -1}} do
    local T = vec3(cx + s[1] * M, cy + s[2] * M, zt)
    local d = (T - O):unit()
    local len = (T - O):length()
    local e = vec3(s[1], s[2], 0):unit()
    local side = UP:cross(d):unit()           -- normal of the branch plane (profile x)
    local up = d:cross(side)                  -- profile y
    local shift = d * ex
    local function P(q) return O + d * q + shift end
    local s0, s1 = 0.36, len - 0.11
    local sa, sb = s0 + 0.52, s1 - 0.50
    local function seg(a, b, x0, x1) glulam("branch", "brace", P(a), P(b), x0, x1, BW, 0.008) end
    seg(s0, sa, -BW / 2, -SLOT / 2); seg(s0, sa, SLOT / 2, BW / 2)
    seg(sa, sb, -BW / 2, BW / 2)
    seg(sb, s1, -BW / 2, -SLOT / 2); seg(sb, s1, SLOT / 2, BW / 2)

    -- lower fin plate, welded to the core
    local c, sn = d:dot(e), d.z
    local function rz(q, off)                 -- point of the branch plane at axis q, offset across
      return {q * c - off * sn, ZO + q * sn + off * c}
    end
    local function low(p) return {p[1], p[2] + lift * 1.6} end
    local far = ex > 0 and 0.45 * ex or 0
    fin("node fin", vec3(cx, cy, 0), e, {
      low{0.080, zn + 0.035}, low{0.17, zn + 0.035},
      low(rz(sa - 0.03 + far, -0.062)), low(rz(sa - 0.03 + far, 0.062)),
      low(rz(s0 + far, 0.085)), low{0.080, ZO + 0.40}}, mm(12))
    cyl("weld", vec3(cx, cy, zn + 0.04 + lift * 1.6) + e * 0.086, vec3(cx, cy, ZO + 0.39 + lift * 1.6) + e * 0.086, mm(6), WELD)

    -- fasteners through both timber leaves and the plate
    local pull = ex * 0.9
    for i, q in ipairs{s0 + 0.14, s0 + 0.28, s0 + 0.42} do
      for j, off in ipairs{-0.045, 0.045} do
        local p = P(q) + up * off
        if i ~= 2 then dowel(p - side * (BW / 2), p + side * (BW / 2), mm(16), (j == 1) and pull or pull * 1.0)
        else bolt(p - side * (BW / 2), p + side * (BW / 2), mm(16), pull * 1.25) end
      end
    end

    -- bearing shoe under the roof grid
    local up_ex = ex * 0.35
    local so = vec3(0, 0, up_ex) + shift
    local R = M * math.sqrt(2)
    local sx, sy = cx + s[1] * M, cy + s[2] * M
    box("shoe plate", sx - 0.15 + shift.x, sy - 0.15 + shift.y, soffit - 0.020 + so.z,
      sx + 0.15 + shift.x, sy + 0.15 + shift.y, soffit + so.z, STEEL)
    for _, k in ipairs{{-1, -1}, {1, -1}, {1, 1}, {-1, 1}} do
      nut(vec3(sx + k[1] * 0.11, sy + k[2] * 0.11, soffit - 0.020) + so, UP * -1, mm(12))
    end
    local lo = rz(s1 - 0.46, -0.06)
    local hi = rz(s1 - 0.46, 0.06)
    local function mv(p) return {p[1] + ex * c, p[2] + ex * sn + up_ex} end
    fin("shoe fin", vec3(cx, cy, 0), e, {
      mv(lo), mv{R + 0.05, soffit - 0.10}, mv{R + 0.11, soffit - 0.020},
      mv{R - 0.14, soffit - 0.020}, mv(hi)}, mm(12))
    for _, q in ipairs{s1 - 0.36, s1 - 0.22, s1 - 0.09} do
      local p = P(q)
      dowel(p - side * (BW / 2), p + side * (BW / 2), mm(16), pull * 0.8)
    end
  end

  -- tie ring: rods with turnbuckles between neighbouring branches
  local q = 2.05
  local dirs = {{1, 1}, {-1, 1}, {-1, -1}, {1, -1}}
  local function axis(s)
    local d = (vec3(cx + s[1] * M, cy + s[2] * M, zt) - O):unit()
    return O + d * (q + ex), d
  end
  for i = 1, 4 do
    local p1, d1 = axis(dirs[i])
    local p2, d2 = axis(dirs[i % 4 + 1])
    local run = (p2 - p1):unit()
    local a, b = p1 + run * 0.20, p2 - run * 0.20
    local mid = (a + b) * 0.5
    cyl("tie rod", a, mid - run * 0.14, mm(9), BRIGHT)
    cyl("tie rod", mid + run * 0.14, b, mm(9), BRIGHT)
    local off = run:cross(UP):unit() * mm(19)
    for _, k in ipairs{-1, 1} do
      cyl("turnbuckle bar", mid - run * 0.11 + off * k, mid + run * 0.11 + off * k, mm(7), BRIGHT)
    end
    for _, k in ipairs{-1, 1} do
      hex("turnbuckle boss", mid + run * (k * 0.105), mid + run * (k * 0.145), mm(24), BRIGHT)
      hex("lock nut", mid + run * (k * 0.165), mid + run * (k * 0.182), mm(17), BRIGHT)
    end
    for _, end_ in ipairs{{p1, a, run}, {p2, b, run * -1}} do
      local p, tip, r = end_[1], end_[2], end_[3]
      cyl("rod fork", tip - r * 0.02, tip + r * 0.05, mm(15), STEEL)
      cyl("rod lug", p + r * 0.09, tip, mm(12), STEEL)
    end
  end
  -- strap collar round each branch where the tie rods take hold
  for _, s in ipairs(dirs) do
    local p, d = axis(s)
    local side = UP:cross(d):unit()
    local up = d:cross(side)
    local a, b = p - d * 0.06, p + d * 0.06
    local h, w, t = BW / 2, BW / 2, mm(10)
    for _, pl in ipairs{
      {{-w - t, -h - t}, {w + t, -h - t}, {w + t, -h}, {-w - t, -h}},
      {{-w - t, h}, {w + t, h}, {w + t, h + t}, {-w - t, h + t}},
      {{-w - t, -h}, {-w, -h}, {-w, h}, {-w - t, h}},
      {{w, -h}, {w + t, -h}, {w + t, h}, {w, h}}} do
      part("collar", extrude(profile.polygon(pl), a, b), STEEL)
    end
    for _, off in ipairs{-0.05, 0.05} do
      nut(p + up * off + side * (w + t), side, mm(12))
      nut(p + up * off - side * (w + t), side * -1, mm(12))
    end
  end
end

local function tree(cx, cy, ex)
  foot(cx, cy)
  trunk(cx, cy)
  crown(cx, cy, ex)
end

-- ---- roof ----
local RB, RH = 0.14, 0.40                       -- coffer beam section
local function roof_beams(i0, i1, j0, j1)
  local zc = soffit + RH / 2
  for j = j0, j1 do
    glulam("roof beam", "beam", vec3(i0 * M - RB / 2, j * M, zc), vec3(i1 * M + RB / 2, j * M, zc), -RB / 2, RB / 2, RH)
  end
  for i = i0, i1 do
    for j = j0, j1 - 1 do
      glulam("roof joist", "beam", vec3(i * M, j * M + RB / 2 + mm(2), zc), vec3(i * M, (j + 1) * M - RB / 2 - mm(2), zc),
        -RB / 2, RB / 2, RH)
    end
  end
end

if scene == "node" or scene == "exploded" then
  local ex = scene == "exploded" and explode or 0
  local c = 2 * M
  tree(c, c, ex)
  if scene == "node" then
    roof_beams(0, 4, 0, 4)
    for i = 0, 3 do
      for j = 0, 3 do
        for k = 0, 7 do
          local y = j * M + mm(3) + k * (M / 8)
          box("ceiling board", i * M + mm(3), y, soffit + RH, (i + 1) * M - mm(3), y + M / 8 - mm(6), soffit + RH + 0.03,
            (k % 2 == 0) and BOARD_A or BOARD_B)
        end
      end
    end
    box("floor", 0, 0, -0.10, 4 * M, 4 * M, 0, STONE_A)
  end
  return
end

-- ---- hall ----
local rows = {2 * M, 6 * M}
for b = 0, bays - 1 do
  for _, y in ipairs(rows) do tree((2 + 4 * b) * M, y, 0) end
end
roof_beams(0, nx, 0, ny)

local function ceiling(x0, y0, z)               -- eight boards with open joints over one coffer
  for k = 0, 1 do
    local y = y0 + mm(3) + k * (M / 8)
    local form = extrude(profile.polygon{{x0 + mm(3), y}, {x0 + M - mm(3), y}, {x0 + M - mm(3), y + M / 8 - mm(6)},
      {x0 + mm(3), y + M / 8 - mm(6)}}, vec3(0, 0, z), vec3(0, 0, z + 0.03))
    parts("ceiling board", pattern_linear(form, 4, vec3(0, M / 4, 0)), (k == 0) and BOARD_A or BOARD_B)
  end
end
local function skylight(i, j) return (j == 3 or j == 4) and i % 2 == 1 end
local holes = {}
for i = 0, nx - 1 do
  for j = 0, ny - 1 do
    local x0, y0 = i * M, j * M
    local z = soffit + RH
    if skylight(i, j) then
      local a, b, c, d = x0 + RB / 2, y0 + RB / 2, x0 + M - RB / 2, y0 + M - RB / 2
      holes[#holes + 1] = {{a, b}, {c, b}, {c, d}, {a, d}}
      local top = z + 0.34
      box("skylight curb", a - 0.04, b - 0.04, z, c + 0.04, b, top, BOARD_A)
      box("skylight curb", a - 0.04, d, z, c + 0.04, d + 0.04, top, BOARD_A)
      box("skylight curb", a - 0.04, b, z, a, d, top, BOARD_B)
      box("skylight curb", c, b, z, c + 0.04, d, top, BOARD_B)
      box("skylight frame", a - 0.06, b - 0.06, top, c + 0.06, b - 0.01, top + 0.05, ALU)
      box("skylight frame", a - 0.06, d + 0.01, top, c + 0.06, d + 0.06, top + 0.05, ALU)
      box("skylight frame", a - 0.06, b - 0.01, top, a - 0.01, d + 0.01, top + 0.05, ALU)
      box("skylight frame", c + 0.01, b - 0.01, top, c + 0.06, d + 0.01, top + 0.05, ALU)
      box("skylight glass", a - 0.01, b - 0.01, top + 0.012, c + 0.01, d + 0.01, top + 0.036, GLASS)
    else
      ceiling(x0, y0, z)
    end
  end
end
slab{outline = {{-0.45, -0.45}, {L + 0.45, -0.45}, {L + 0.45, W + 0.45}, {-0.45, W + 0.45}},
  z = soffit + RH + 0.20, thickness = 0.17, holes = holes, name = "roof build-up", role = "roof", material = "roofing membrane #5b5e63"}
for _, s in ipairs{{-0.47, -0.47, L + 0.47, -0.45}, {-0.47, W + 0.45, L + 0.47, W + 0.47},
    {-0.47, -0.45, -0.45, W + 0.45}, {L + 0.45, -0.45, L + 0.47, W + 0.45}} do
  box("fascia", s[1], s[2], soffit + RH - 0.04, s[3], s[4], soffit + RH + 0.24, ALU)
end

-- ---- floor: structure, screed bed and stone flags in running bond ----
box("ground slab", -0.5, -0.5, -0.55, L + 0.5, W + 0.5, -0.20, "concrete base #9c978e")
box("insulation", -0.3, -0.3, -0.20, L + 0.3, W + 0.3, -0.09, "insulation #d8c98d")
box("screed", -0.3, -0.3, -0.09, L + 0.3, W + 0.3, -0.032, BED)
do
  local fl, fw, j = 1.2, 0.6, mm(2)
  local nr = math.floor((W + 0.3) / fw + 0.5)
  for r = 0, nr - 1 do
    local y0 = -0.15 + r * fw
    local y1 = math.min(y0 + fw, W + 0.15)
    local x = -0.15 - ((r % 2 == 1) and fl / 2 or 0)
    local k = 0
    while x < L + 0.15 do
      local a, b = math.max(x, -0.15), math.min(x + fl, L + 0.15)
      if b - a > 0.05 then
        box("stone flag", a + j, y0 + j, -0.032, b - j, y1 - j, 0, ((k * 7 + r * 3) % 5 < 2) and STONE_B or STONE_A)
      end
      x, k = x + fl, k + 1
    end
  end
end

-- ---- glazed perimeter: slender glulam mullions on steel shoes, transoms, panes, pressure caps ----
local function facade(a, b, out)                -- a, b: ends on the grid line, out: outward unit
  local run = (b - a):unit()
  local len = (b - a):length()
  local n = math.floor(len / (M / 2) + 0.5)
  local step = len / n
  local function at(s, o, z) return a + run * s + out * o + vec3(0, 0, z) end
  local function slab_(name, s0, s1, o0, o1, z0, z1, mat)
    local p, q = at(s0, o0, 0), at(s1, o1, 0)
    box(name, math.min(p.x, q.x), math.min(p.y, q.y), z0, math.max(p.x, q.x), math.max(p.y, q.y), z1, mat)
  end
  slab_("kerb", -0.1, len + 0.1, -0.10, 0.12, -0.03, 0.12, "concrete kerb #a7a299")
  slab_("drip sill", -0.1, len + 0.1, 0.12, 0.17, 0.105, 0.118, ALU)
  for i = 0, n do
    local s = i * step
    slab_("mullion shoe", s - 0.02, s + 0.02, -0.06, 0.02, 0.12, 0.17, STEEL)
    slab_("mullion", s - 0.028, s + 0.028, -0.12, 0.04, 0.17, soffit, (i % 2 == 0) and VA or VB)
    slab_("pressure cap", s - 0.025, s + 0.025, 0.068, 0.085, 0.12, soffit, ALU)
  end
  local zs = {0.12, 2.45, 4.40, soffit}
  for i = 0, n - 1 do
    local s0, s1 = i * step + 0.028, (i + 1) * step - 0.028
    for k = 1, 3 do
      local z0, z1 = zs[k], zs[k + 1]
      if k > 1 then
        slab_("transom", s0, s1, -0.08, 0.04, z0 - 0.028, z0 + 0.028, TB)
        slab_("cap transom", s0, s1, 0.068, 0.082, z0 - 0.022, z0 + 0.022, ALU)
      end
      slab_("glass pane", s0 - 0.012, s1 + 0.012, 0.042, 0.066, z0 + 0.03, z1 - 0.03, GLASS)
      slab_("gasket", s0 - 0.001, s0 + 0.008, 0.036, 0.042, z0 + 0.03, z1 - 0.03, "rubber #232427")
      slab_("gasket", s1 - 0.008, s1 + 0.001, 0.036, 0.042, z0 + 0.03, z1 - 0.03, "rubber #232427")
    end
  end
end
facade(vec3(0, 0, 0), vec3(L, 0, 0), vec3(0, -1, 0))
facade(vec3(0, W, 0), vec3(L, W, 0), vec3(0, 1, 0))
facade(vec3(0, 0, 0), vec3(0, W, 0), vec3(-1, 0, 0))
facade(vec3(L, 0, 0), vec3(L, W, 0), vec3(1, 0, 0))

-- ---- reading tables, benches and table lamps down the middle aisle ----
local mid = W / 2
local function table_(x0, len)
  local yc = mid
  for k = 0, 4 do
    local y = yc - 0.55 + k * 0.22
    box("table top board", x0, y + mm(1), 0.71, x0 + len, y + 0.22 - mm(1), 0.75, (k % 2 == 0) and OAK or OAK_B)
  end
  box("table stretcher", x0 + 0.3, yc - 0.03, 0.20, x0 + len - 0.3, yc + 0.03, 0.28, OAK_B)
  for _, x in ipairs{x0 + 0.35, x0 + len / 2, x0 + len - 0.35} do
    box("trestle head", x - 0.03, yc - 0.45, 0.68, x + 0.03, yc + 0.45, 0.71, STEEL)
    box("trestle foot", x - 0.035, yc - 0.45, 0, x + 0.035, yc + 0.45, 0.035, STEEL)
    for _, dy in ipairs{-0.30, 0.30} do box("trestle leg", x - 0.02, yc + dy - 0.03, 0.035, x + 0.02, yc + dy + 0.03, 0.68, STEEL) end
    box("trestle tie", x - 0.02, yc - 0.27, 0.22, x + 0.02, yc + 0.27, 0.26, STEEL)
  end
  -- lamp rail on two stems
  for _, x in ipairs{x0 + 0.9, x0 + len - 0.9} do
    cyl("lamp foot", vec3(x, yc, 0.75), vec3(x, yc, 0.765), 0.07, SHADE)
    cyl("lamp stem", vec3(x, yc, 0.765), vec3(x, yc, 1.12), mm(9), SHADE)
  end
  box("lamp shade", x0 + 0.55, yc - 0.06, 1.12, x0 + len - 0.55, yc + 0.06, 1.14, "copper brass #b4935c")
  box("lamp diffuser", x0 + 0.57, yc - 0.04, 1.108, x0 + len - 0.57, yc + 0.04, 1.12, LAMP)
  for _, dy in ipairs{-0.88, 0.88} do
    for k = 0, 2 do
      local y = yc + dy - 0.17 + k * 0.118
      box("bench slat", x0 + 0.15, y, 0.43, x0 + len - 0.15, y + 0.104, 0.46, (k == 1) and OAK_B or OAK)
    end
    for _, x in ipairs{x0 + 0.5, x0 + len / 2, x0 + len - 0.5} do
      box("bench bearer", x - 0.03, yc + dy - 0.17, 0.39, x + 0.03, yc + dy + 0.17, 0.43, STEEL)
      for _, o in ipairs{-0.13, 0.13} do box("bench leg", x - 0.02, yc + dy + o - 0.02, 0, x + 0.02, yc + dy + o + 0.02, 0.39, STEEL) end
    end
  end
end
local tl = 4.8
local x = 5.6
while x + tl < L - 2 do
  table_(x, tl)
  x = x + tl + 2.2
end

-- ---- pendant lamps over the aisle, hung from the roof grid ----
for i = 2, nx - 2, 2 do
  for _, j in ipairs{3, 5} do
    local px, py = i * M, j * M
    cyl("lamp cord", vec3(px, py, 4.25), vec3(px, py, soffit), mm(4), SHADE)
    cyl("lamp rose", vec3(px, py, soffit - 0.03), vec3(px, py, soffit), 0.045, SHADE)
    part("lamp bell", revolve_axis({{0, 0.22}, {0.05, 0.22}, {0.20, 0.0}, {0.188, 0.0}, {0.046, 0.205}, {0, 0.205}},
      vec3(px, py, 4.04), vec3(px, py, 5.04)), SHADE)
    cyl("lamp glow", vec3(px, py, 4.07), vec3(px, py, 4.09), 0.15, LAMP)
  end
end

-- ---- book stacks between the facade and the columns ----
local BOOKS = {"paint linen #d6cdbb", "paint slate #4b5661", "paint ochre #a98347", "paint sage #76806f", "paint clay #8d5b48"}
local seed = 7
local function rnd(n) seed = (seed * 1103 + 12345) % 100000; return seed % n end
local function stack(cx, y0, y1)
  local d = 0.60
  for _, y in ipairs{y0, y1} do box("shelf end", cx - d / 2, y - 0.02, 0.0, cx + d / 2, y + 0.02, 1.62, OAK) end
  box("shelf back", cx - mm(6), y0 + 0.02, 0.08, cx + mm(6), y1 - 0.02, 1.58, OAK_B)
  box("shelf plinth", cx - d / 2 + 0.03, y0 + 0.02, 0, cx + d / 2 - 0.03, y1 - 0.02, 0.08, SHADE)
  box("shelf cap", cx - d / 2 - 0.02, y0 - 0.04, 1.62, cx + d / 2 + 0.02, y1 + 0.04, 1.66, OAK)
  for lvl = 0, 3 do
    local z = 0.08 + lvl * 0.375
    for _, sd in ipairs{-1, 1} do
      local xa, xb = cx + sd * mm(6), cx + sd * d / 2
      box("shelf board", math.min(xa, xb), y0 + 0.02, z, math.max(xa, xb), y1 - 0.02, z + 0.025, OAK)
      local y = y0 + 0.03
      while y < y1 - 0.10 do
        local n = 5 + rnd(5)
        local col = BOOKS[1 + rnd(#BOOKS)]
        local w, h = 0.022 + rnd(4) * 0.008, 0.23 + rnd(8) * 0.012
        n = math.min(n, math.floor((y1 - 0.03 - y) / w))
        if n > 0 then
          local ba, bb = cx + sd * 0.05, cx + sd * (0.245 + rnd(3) * 0.008)
          local x0, x1 = math.min(ba, bb), math.max(ba, bb)
          local form = extrude(profile.polygon{{x0, y}, {x1, y}, {x1, y + w - mm(2)}, {x0, y + w - mm(2)}},
            vec3(0, 0, z + 0.025), vec3(0, 0, z + 0.025 + h - rnd(3) * 0.008))
          parts("book", pattern_linear(form, n, vec3(0, w, 0)), col)
          y = y + n * w
        end
        y = y + 0.01 + ((rnd(5) == 0) and 0.12 or 0)
      end
    end
  end
end
for i = 1, nx / 2 - 1 do
  stack(i * 2 * M, 0.45, 2.45)
  stack(i * 2 * M, W - 2.45, W - 0.45)
end

-- ---- walled reading garden: stone paving and a coursed limestone wall round the hall ----
local G = 4.5                                   -- facade to garden wall
box("garden paving", -G - 0.4, -G - 0.4, -0.55, L + G + 0.4, -0.5, -0.03, "render paving #aaa59b")
box("garden paving", -G - 0.4, W + 0.5, -0.55, L + G + 0.4, W + G + 0.4, -0.03, "render paving #aaa59b")
box("garden paving", -G - 0.4, -0.5, -0.55, -0.5, W + 0.5, -0.03, "render paving #aaa59b")
box("garden paving", L + 0.5, -0.5, -0.55, L + G + 0.4, W + 0.5, -0.03, "render paving #aaa59b")
local function stone_wall(a, b)
  local run = (b - a):unit()
  local side = UP:cross(run)
  local len = (b - a):length()
  local bl, bh, courses = 1.2, 0.3, 9
  local function block(name, s0, s1, half, z0, z1, mat)
    local p, q = a + run * s0 - side * half, a + run * s1 + side * half
    box(name, math.min(p.x, q.x), math.min(p.y, q.y), z0, math.max(p.x, q.x), math.max(p.y, q.y), z1, mat)
  end
  for r = 0, courses - 1 do
    local s, k = -((r % 2 == 1) and bl / 2 or 0), 0
    while s < len do
      local s0, s1 = math.max(s, 0), math.min(s + bl, len)
      if s1 - s0 > 0.1 then
        block("wall stone", s0, s1 - mm(8), 0.14, -0.03 + r * bh, -0.03 + (r + 1) * bh - mm(8),
          ((k * 5 + r * 3) % 7 < 3) and "render wall #cbc3b2" or "render wall shade #bfb6a4")
      end
      s, k = s + bl, k + 1
    end
    block("wall bed", 0, len, 0.12, -0.03 + (r + 1) * bh - mm(8), -0.03 + (r + 1) * bh, "render mortar #8f887a")
  end
  block("wall coping", -0.05, len + 0.05, 0.18, -0.03 + courses * bh, 0.06 + courses * bh, "render coping #a9a294")
end
stone_wall(vec3(-G, -G, 0), vec3(L + G, -G, 0))
stone_wall(vec3(-G, W + G, 0), vec3(L + G, W + G, 0))
stone_wall(vec3(-G, -G + 0.2, 0), vec3(-G, W + G - 0.2, 0))
stone_wall(vec3(L + G, -G + 0.2, 0), vec3(L + G, W + G - 0.2, 0))
