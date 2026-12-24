-- A curved timber gridshell pavilion in a park, with a deck, a pond and people under it.
--   ddc run --new examples/timber_pavilion.lua --out pavilion.ddc
-- The shell is one function of (u, v): change a number and the whole lattice follows.
local LENGTH = param("length", "26 m", {min = "14 m", max = "40 m"})
local WIDTH = param("width", "13 m", {min = "8 m", max = "20 m"})
local HEIGHT = param("height", "5.6 m", {min = "3.5 m", max = "9 m"})

local function shell(u, v)
  local half = WIDTH / 2 + 2 * math.cos(u * 2 * math.pi)
  local y = (v - 0.5) * 2 * half + 1.6 * math.sin(u * 2 * math.pi)
  local lift = 0.78 + 0.22 * math.cos(u * 3 * math.pi)
  return vec3((u - 0.5) * LENGTH, y, HEIGHT * math.sin(math.pi * v) * lift + 0.02)
end
surface_grid{surface = shell, nu = 22, nv = 14, pattern = "diagrid", member = "rect 80x140",
             edge = "CHS 193.7x8", material = "timber #d29b5c", name = "gridshell"}

local function disc(name, x, y, rx, ry, z0, z1, mat)
  local pts = {}
  for i = 0, 47 do
    local a = i * math.pi / 24
    pts[#pts + 1] = {rx * math.cos(a), ry * math.sin(a)}
  end
  return part(name, extrude(pts, vec3(x, y, z0), vec3(x, y, z1)), mat)
end
local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude({{0, 0}, {x1 - x0, 0}, {x1 - x0, y1 - y0}, {0, y1 - y0}},
              vec3(x0, y0, z0), vec3(x0, y0, z1)), mat)
end
local function turn(name, pts, x, y, z, mat)
  return part(name, revolve_axis(pts, vec3(x, y, z), vec3(x, y, z + 1)), mat)
end

slab{outline = {{-42, -34}, {42, -34}, {42, 34}, {-42, 34}}, z = 0, thickness = 0.4,
     material = "grass #76994a", role = "ground", name = "park"}
disc("deck", 0, 0, LENGTH / 2 + 3, WIDTH / 2 + 3.5, 0, 0.03, "timber #9c7653")
disc("pond rim", 17, -16, 10, 6.6, 0, 0.05, "stone #c9c2b4")
disc("pond", 17, -16, 9.3, 5.9, 0, 0.08, "water #4d88a3")
for i = 0, 27 do -- a winding gravel path to the front
  local x, y = -34 + i * 1.3, -20 + 7 * math.sin(i / 7)
  disc("path", x, y, 1.5, 1.5, 0, 0.012 + (i % 2) * 0.004, "gravel #d5ccb8")
end

local function person(x, y, shirt, h)
  h = h or 1
  turn("legs", {{0, 0}, {0.17, 0}, {0.19, 0.9 * h}, {0, 0.9 * h}}, x, y, 0, "paint #2f3a4a")
  turn("body", {{0, 0.82 * h}, {0.22, 0.85 * h}, {0.26, 1.4 * h}, {0.08, 1.55 * h}, {0, 1.55 * h}}, x, y, 0.03, shirt)
  turn("head", {{0, 1.53 * h}, {0.13, 1.6 * h}, {0.14, 1.72 * h}, {0.08, 1.82 * h}, {0, 1.84 * h}}, x, y, 0.03,
       "paint #d9a98a")
end
local shirts = {"paint #c2452f", "paint #e0b23c", "paint #2f6f8f", "paint #7a4f8a", "paint #f1ede4"}
for i, p in ipairs{{-8, -1}, {-7, -1.6}, {-2, 2}, {3, -3}, {4, -2.4}, {8.5, 1}, {0, -9}, {-13, -9},
                   {11, -9.5}, {-18, -15}} do
  person(p[1], p[2], shirts[i % #shirts + 1], (i == 2 or i == 5) and 0.68 or 1)
end
for _, p in ipairs{{-5, 2.6}, {2, 2.6}, {6, -0.5}} do
  box("bench seat", p[1], p[2], 0.38, p[1] + 2, p[2] + 0.55, 0.46, "timber #7b5535")
  for _, dx in ipairs{0.15, 1.7} do
    box("bench leg", p[1] + dx, p[2] + 0.05, 0, p[1] + dx + 0.15, p[2] + 0.5, 0.4, "concrete #9d9a93")
  end
end

local greens = {"foliage #4f7f38", "foliage #6f9a42", "foliage #3f6b3a", "foliage #94a84a", "foliage #c98a35"}
local function tree(x, y, h, leaf)
  turn("trunk", {{0, 0}, {h * 0.035, 0}, {h * 0.022, h * 0.45}, {0, h * 0.45}}, x, y, 0, "bark #6b5038")
  turn("crown", {{0, h * 0.3}, {h * 0.2, h * 0.36}, {h * 0.3, h * 0.55}, {h * 0.26, h * 0.76},
                 {h * 0.13, h * 0.93}, {0, h}}, x, y, 0, leaf)
end
-- a deterministic scatter, denser towards the back of the park
for i = 1, 90 do
  local x = ((i * 37.7) % 80) - 40
  local y = ((i * 23.3) % 64) - 30
  local clear = (x / (LENGTH / 2 + 8)) ^ 2 + (y / (WIDTH / 2 + 8)) ^ 2
  local front = y < 0 and math.abs(x) < 30
  local pond = ((x - 17) / 12) ^ 2 + ((y + 16) / 9) ^ 2
  if clear > 1.1 and pond > 1.2 and not front then
    tree(x, y, 4.5 + (i % 7) * 0.7, greens[i % #greens + 1])
  end
end
for _, p in ipairs{{-33, -26, 7}, {-27, -29, 5}, {34, -28, 8}, {37, -6, 6}} do
  tree(p[1], p[2], p[3], greens[p[3] % #greens + 1])
end

audit{} -- report duplicates, clashes and parts that do not reach the ground
