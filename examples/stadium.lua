-- A sports ground with a cantilever roof over the stands: pitch, goals, players, floodlights.
--   ddc run --new examples/stadium.lua --out stadium.ddc
-- Steel cantilever trusses, a glazed cover and seating, all drawn by one loop.
local BAYS = param("bays", 40, {min = 24, max = 72})

local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude({{0, 0}, {x1 - x0, 0}, {x1 - x0, y1 - y0}, {0, y1 - y0}},
              vec3(x0, y0, z0), vec3(x0, y0, z1)), mat)
end
local function turn(name, pts, x, y, z, mat)
  return part(name, revolve_axis(pts, vec3(x, y, z), vec3(x, y, z + 1)), mat)
end

slab{outline = {{-105, -90}, {105, -90}, {105, 90}, {-105, 90}}, z = 0, thickness = 0.5,
     material = "paving #b7b1a5", role = "ground", name = "ground"}

-- stands and a cantilever roof, bay by bay around an oval
local function ring(i, a, b, z)
  local t = (i + 0.5) / BAYS * 2 * math.pi
  return vec3(a * math.cos(t), b * math.sin(t), z)
end
local ROWS = 9
for i = 0, BAYS - 1 do
  for r = 0, ROWS - 1 do
    local a, b, h = 52 + r * 1.9, 37 + r * 1.9, 1.2 + r * 1.05
    local q = {ring(i, a, b, 0), ring(i + 1, a, b, 0), ring(i + 1, a + 1.9, b + 1.9, 0), ring(i, a + 1.9, b + 1.9, 0)}
    local seats = (i % 6 == 0) and "concrete #d8d4cb" or (r % 3 == 2 and "paint #c8ced8" or "paint #2f5c9e")
    part("stand", extrude({{q[1].x, q[1].y}, {q[2].x, q[2].y}, {q[3].x, q[3].y}, {q[4].x, q[4].y}},
         vec3(0, 0, 0), vec3(0, 0, h)), seats)
  end
end

local STEEL = "paint #eef0f2"
local function rod(p, q, profile_, name)
  member{from = p, to = q, profile = profile_, material = STEEL, name = name or "truss"}
end
local function nodes(i) -- column foot, back top, back bottom, roof tip
  local back = ring(i, 74, 59, 0)
  return back, vec3(back.x, back.y, 25), vec3(back.x, back.y, 19.5), ring(i, 53, 38, 20)
end
local function mix(p, q, k) return vec3(p.x + (q.x - p.x) * k, p.y + (q.y - p.y) * k, p.z + (q.z - p.z) * k) end
for i = 0, BAYS - 1 do
  local foot, top, low, tip = nodes(i)
  local _, top2, low2, tip2 = nodes(i + 1)
  rod(foot, low, "CHS 610x16", "column")
  rod(low, top, "CHS 610x16", "column")
  local N = 4
  rod(top, tip, "CHS 273x10", "chord")
  rod(low, tip, "CHS 273x10", "chord")
  for k = 0, N - 1 do
    local t0, t1 = mix(top, tip, k / N), mix(top, tip, (k + 1) / N)
    local b0 = mix(low, tip, k / N)
    if k > 0 then rod(t0, b0, "CHS 139.7x6") end
    if k < N - 1 then rod(b0, t1, "CHS 139.7x6") end
  end
  rod(top, top2, "CHS 219.1x8", "ring beam")
  rod(low, low2, "CHS 219.1x8", "ring beam")
  rod(tip, tip2, "CHS 273x10", "front ring")
  local m1, m2 = mix(top, tip, 0.5), mix(top2, tip2, 0.5)
  rod(m1, m2, "CHS 139.7x6", "purlin")
  local function up(p) return vec3(p.x, p.y, p.z + 0.17) end
  local cover = i % 2 == 0 and "polycarbonate #d9e4ea" or "polycarbonate #c6d6e0"
  plate{outline = {up(top), up(top2), up(tip2)}, thickness = 0.04, material = cover, name = "roof cover"}
  plate{outline = {up(top), up(tip2), up(tip)}, thickness = 0.04, material = cover, name = "roof cover"}
end

-- the pitch in mown stripes, with its lines and goals
for i = 0, 11 do
  local x = -45 + i * 7.5
  box("pitch", x, -30, 0, x + 7.5, 30, 0.04 + (i % 2) * 0.002, i % 2 == 0 and "grass #4f8a35" or "grass #63a042")
end
local function line(x0, y0, x1, y1) box("line", x0, y0, 0.03, x1, y1, 0.07, "paint #ffffff") end
line(-43, -28, 43, -27.8) line(-43, 27.8, 43, 28) line(-43, -28, -42.8, 28) line(42.8, -28, 43, 28)
line(-0.1, -28, 0.1, 28)
for i = 0, 47 do
  local a, b = i * math.pi / 24, (i + 1) * math.pi / 24
  member{from = vec3(8 * math.cos(a), 8 * math.sin(a), 0.07), to = vec3(8 * math.cos(b), 8 * math.sin(b), 0.07),
         profile = "rect 200x20", material = "paint #ffffff", name = "line"}
end
for _, s in ipairs{-1, 1} do
  local x = s * 42.9
  line(math.min(x, x - s * 14), -16, math.max(x, x - s * 14), -15.8)
  line(math.min(x, x - s * 14), 15.8, math.max(x, x - s * 14), 16)
  line(x - s * 14 - 0.1, -16, x - s * 14 + 0.1, 16)
  for _, y in ipairs{-3.66, 3.66} do
    member{from = vec3(x, y, 0), to = vec3(x, y, 2.44), profile = "CHS 120x5", material = "paint #ffffff"}
  end
  member{from = vec3(x, -3.66, 2.44), to = vec3(x, 3.66, 2.44), profile = "CHS 120x5", material = "paint #ffffff"}
end

local function player(x, y, shirt)
  turn("legs", {{0, 0}, {0.18, 0}, {0.2, 0.85}, {0, 0.85}}, x, y, 0.04, "paint #222933")
  turn("body", {{0, 0.82}, {0.27, 0.85}, {0.3, 1.45}, {0, 1.6}}, x, y, 0.04, shirt)
  turn("head", {{0, 1.6}, {0.16, 1.72}, {0.14, 1.86}, {0, 1.92}}, x, y, 0.04, "paint #d9a98a")
end
for i, p in ipairs{{-36, 0}, {-22, -14}, {-24, 9}, {-12, -4}, {-9, 18}, {-3, -20}, {2, 2}, {11, 13},
                   {14, -9}, {25, 4}, {36, -1}, {6, -15}, {-16, 22}, {20, 19}} do
  player(p[1], p[2], i % 2 == 0 and "paint #d03b2f" or "paint #2456b8")
end
turn("ball", {{0, 0}, {0.3, 0.1}, {0.35, 0.3}, {0.25, 0.55}, {0, 0.6}}, 0.9, 0.4, 0.03, "paint #ffffff")

-- four floodlight masts and a ring of trees
for _, p in ipairs{{-92, -74}, {92, -74}, {92, 74}, {-92, 74}} do
  member{from = vec3(p[1], p[2], 0), to = vec3(p[1], p[2], 36), profile = "CHS 610x16", role = "column",
         material = "steel #9aa2aa"}
  local d = vec3(-p[1], -p[2], 0)
  local n = math.sqrt(d.x * d.x + d.y * d.y)
  local ux, uy = -d.y / n, d.x / n
  part("floodlight", extrude({{-3.5 * ux + 0.25 * uy, -3.5 * uy - 0.25 * ux}, {3.5 * ux + 0.25 * uy, 3.5 * uy - 0.25 * ux},
       {3.5 * ux - 0.25 * uy, 3.5 * uy + 0.25 * ux}, {-3.5 * ux - 0.25 * uy, -3.5 * uy + 0.25 * ux}},
       vec3(p[1], p[2], 36), vec3(p[1], p[2], 38)), "light panel #fff6c8")
end
local function tree(x, y, h, leaf)
  turn("trunk", {{0, 0}, {0.3, 0}, {0.2, h * 0.4}, {0, h * 0.4}}, x, y, 0, "bark #6b5038")
  turn("crown", {{0, h * 0.25}, {h * 0.3, h * 0.45}, {h * 0.33, h * 0.65}, {h * 0.2, h * 0.9}, {0, h}}, x, y, 0, leaf)
end
for x = -96, 96, 12 do
  tree(x, -84, 7 + (x % 24) / 12, "foliage #4f7f38")
  tree(x + 5, 84, 8 - (x % 24) / 12, "foliage #6a9440")
end
for y = -60, 60, 12 do
  tree(-99, y, 7, "foliage #6a9440")
  tree(99, y + 5, 8, "foliage #4f7f38")
end

audit{} -- report duplicates, clashes and parts that do not reach the ground
