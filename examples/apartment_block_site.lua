-- Street, trees and people around the generated apartment block.
--   ddc run block.ddc examples/apartment_block_site.lua --out block_site.ddc
local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude({{0, 0}, {x1 - x0, 0}, {x1 - x0, y1 - y0}, {0, y1 - y0}},
              vec3(x0, y0, z0), vec3(x0, y0, z1)), mat)
end
local function turn(name, pts, x, y, z, mat)
  return part(name, revolve_axis(pts, vec3(x, y, z), vec3(x, y, z + 1)), mat)
end
local function ball(name, x, y, z, r, mat, tall)
  local pts = {}
  for i = 0, 8 do
    local a = -math.pi / 2 + math.pi * i / 8
    pts[#pts + 1] = {math.max(0, r * math.cos(a)), r * (tall or 1) * math.sin(a)}
  end
  return turn(name, pts, x, y, z, mat)
end

-- ground around the footprint, a path to the door and a street
box("lawn south", -16, -9, -0.3, 52, -0.3, -0.02, "grass #7c9a4e")
box("lawn north", -16, 14.2, -0.3, 52, 30, -0.02, "grass #7c9a4e")
box("paving west", -16, -0.3, -0.3, -0.2, 14.2, -0.02, "stone #cfc8b8")
box("paving east", 36.2, -0.3, -0.3, 52, 14.2, -0.02, "stone #cfc8b8")
box("pavement", -16, -12, -0.3, 52, -9, -0.02, "stone #cfc8b8")
box("street", -16, -19, -0.3, 52, -12, -0.08, "asphalt #4a4a4c")

local function person(x, y, shirt)
  for _, dx in ipairs{-0.12, 0.12} do
    turn("leg", {{0, 0}, {0.09, 0}, {0.1, 0.82}, {0, 0.82}}, x + dx, y, -0.02, "paint #2f3a4a")
  end
  turn("body", {{0, 0.8}, {0.21, 0.82}, {0.25, 1.38}, {0.09, 1.52}, {0, 1.52}}, x, y, -0.02, shirt)
  ball("head", x, y, 1.66, 0.14, "paint #d9a98a", 1.1)
end
local shirts = {"paint #c2452f", "paint #e0b23c", "paint #2f6f8f", "paint #7a4f8a"}
for i, p in ipairs{{3, -10}, {4, -10.4}, {13, -5}, {18, -2.5}, {27, -10.8}, {33, -4}, {-6, 3}, {42, 8}} do
  person(p[1], p[2], shirts[i % #shirts + 1])
end

local greens = {"foliage #4f7f38", "foliage #6a9440", "foliage #3f6b3a", "foliage #8ba348"}
local function tree(x, y, h, leaf)
  turn("trunk", {{0, 0}, {h * 0.035, 0}, {h * 0.022, h * 0.5}, {0, h * 0.5}}, x, y, -0.1, "bark #6b5038")
  ball("crown", x, y, h * 0.66, h * 0.27, leaf, 1.05)
  ball("crown", x + h * 0.12, y + h * 0.05, h * 0.53, h * 0.19, leaf, 0.9)
  ball("crown", x - h * 0.13, y - h * 0.04, h * 0.58, h * 0.18, leaf, 0.9)
end
for i = 0, 7 do tree(-12 + i * 8.6, -7.2, 4.5, greens[i % #greens + 1]) end
for i = 0, 8 do tree(-11 + i * 7.6, 22 + (i % 2) * 3, 8 + i % 3, greens[(i + 1) % #greens + 1]) end
for i, t in ipairs{{-9, 2}, {-10, 12}, {44, 1}, {46, 12}} do tree(t[1], t[2], 6, greens[i]) end

local function car(x, y, paint)
  box("car body", x, y, 0.32, x + 4.3, y + 1.8, 0.95, paint)
  box("car cabin", x + 1.0, y + 0.1, 0.95, x + 3.2, y + 1.7, 1.5, "aluminium #9fb4c2")
  for _, w in ipairs{x + 0.8, x + 3.5} do
    for _, s in ipairs{y - 0.02, y + 1.6} do
      part("wheel", revolve_axis({{0, 0}, {0.4, 0}, {0.4, 0.22}, {0, 0.22}},
           vec3(w, s, 0.32), vec3(w, s + 1, 0.32)), "rubber #26262a")
    end
  end
end
car(-4, -14.6, "paint #b8402f")
car(12, -17.6, "paint #e8e4da")
car(31, -14.6, "paint #2f5f8f")

audit{} -- report duplicates, clashes and parts that do not reach the ground
