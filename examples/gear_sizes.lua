-- A spur gear with hub, spokes and keyway, built three times from a size table.
--   ddc run --new examples/gear_sizes.lua --out gears.ddc
-- Add a row to the table and you have one more size. Dimensions are in metres.
local SIZES = {
  -- module, teeth, face width, bore radius, number of spokes
  {m = 0.010, z = 20, width = 0.040, bore = 0.022, spokes = 4},
  {m = 0.012, z = 32, width = 0.050, bore = 0.032, spokes = 5},
  {m = 0.014, z = 48, width = 0.064, bore = 0.045, spokes = 6},
}

local function polar(r, a, x, y) return {x + r * math.cos(a), y + r * math.sin(a)} end

local function teeth(g)
  local rp = g.m * g.z / 2
  local pts, p = {}, 2 * math.pi / g.z
  for t = 0, g.z - 1 do
    for _, q in ipairs{{rp - 1.25 * g.m, -0.34}, {rp, -0.25}, {rp + g.m, -0.14}, {rp + g.m, 0.14},
                       {rp, 0.25}, {rp - 1.25 * g.m, 0.34}} do
      pts[#pts + 1] = polar(q[1], t * p + q[2] * p, 0, 0)
    end
  end
  return pts, rp - 1.25 * g.m
end

-- a flat ring as one outline: round the outside, through a hairline slit, back round the inside
local function ring(outer, inner)
  local pts = {}
  for _, q in ipairs(outer) do pts[#pts + 1] = q end
  for i = #inner, 1, -1 do pts[#pts + 1] = inner[i] end
  return pts
end

local function arc(r, a0, a1, n)
  local pts = {}
  for i = 0, n do pts[#pts + 1] = polar(r, a0 + (a1 - a0) * i / n, 0, 0) end
  return pts
end

local function gear(g, cx)
  local outline, root = teeth(g)
  local function solid(name, pts, z0, z1, mat)
    return part(name, extrude(pts, vec3(cx, 0, z0), vec3(cx, 0, z1)), mat)
  end
  local rim_r, hub_r = root * 0.82, g.bore * 1.9
  local start = -0.34 * 2 * math.pi / g.z
  solid("rim", ring(outline, arc(rim_r, start + 0.0005, start + 2 * math.pi - 0.004, 96)), 0, g.width,
        "steel #aeb6be")
  for i = 0, g.spokes - 1 do
    local a = i * 2 * math.pi / g.spokes + 0.4
    local c, s, w = math.cos(a), math.sin(a), g.bore * 0.42
    local r0, r1 = hub_r * 0.96, rim_r * 1.02
    solid("spoke", {{r0 * c + w * s, r0 * s - w * c}, {r1 * c + w * 0.8 * s, r1 * s - w * 0.8 * c},
                    {r1 * c - w * 0.8 * s, r1 * s + w * 0.8 * c}, {r0 * c - w * s, r0 * s + w * c}},
          g.width * 0.25, g.width * 0.75, "steel #98a1ab")
  end
  -- hub with a bore and a keyway
  local half = math.asin(0.28)
  local bore = arc(g.bore, math.pi / 2 + half, math.pi / 2 - half + 2 * math.pi, 48)
  bore[#bore + 1] = {g.bore * 0.28, g.bore * 1.3}
  bore[#bore + 1] = {-g.bore * 0.28, g.bore * 1.3}
  local seam = math.pi / 2 + half
  solid("hub", ring(arc(hub_r, seam, seam + 2 * math.pi - 0.004, 64), bore), 0, g.width * 1.5, "steel #7e8892")
  solid("key", {{-g.bore * 0.28, g.bore * 0.97}, {g.bore * 0.28, g.bore * 0.97},
                {g.bore * 0.28, g.bore * 1.3}, {-g.bore * 0.28, g.bore * 1.3}}, 0, g.width * 1.5,
        "copper #c98a4a")
end

local x = 0
for i, g in ipairs(SIZES) do
  local r = g.m * (g.z / 2 + 1)
  x = x + (i == 1 and 0 or r + 0.06)
  gear(g, x)
  x = x + r
end
slab{outline = {{-0.3, -0.55}, {x + 0.2, -0.55}, {x + 0.2, 0.55}, {-0.3, 0.55}}, z = 0, thickness = 0.04,
     material = "timber #b08257", role = "ground", name = "bench"}

audit{} -- report duplicates, clashes and parts that do not reach the ground
