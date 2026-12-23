-- One function, four buildings: only the numbers in the table differ.
--   ddc run --new examples/four_variants.lua --out variants.ddc
local VARIANTS = {
  {floors = 6, w = 22, d = 16, twist = 0, taper = 0, color = "render #e8cfa8"},
  {floors = 10, w = 18, d = 18, twist = 0, taper = 0.45, color = "brick #b5684f"},
  {floors = 14, w = 17, d = 17, twist = 75, taper = 0, color = "paint #eef0ee"},
  {floors = 18, w = 17, d = 13, twist = 160, taper = 0.3, color = "paint #3f7f86"},
}
local H = 3.4

local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude({{0, 0}, {x1 - x0, 0}, {x1 - x0, y1 - y0}, {0, y1 - y0}},
              vec3(x0, y0, z0), vec3(x0, y0, z1)), mat)
end
local function turn(name, pts, x, y, z, mat)
  return part(name, revolve_axis(pts, vec3(x, y, z), vec3(x, y, z + 1)), mat)
end

local function building(v, cx)
  local function floor_plan(k, grow)
    local a = math.rad(v.twist * k / v.floors)
    local s = 1 - v.taper * k / v.floors
    local pts = {}
    for _, c in ipairs{{-1, -1}, {1, -1}, {1, 1}, {-1, 1}} do
      local x, y = c[1] * (v.w / 2 * s + grow), c[2] * (v.d / 2 * s + grow)
      pts[#pts + 1] = {x * math.cos(a) - y * math.sin(a), x * math.sin(a) + y * math.cos(a)}
    end
    return pts
  end
  local function layer(name, pts, z0, z1, mat)
    part(name, extrude(pts, vec3(cx, 0, z0), vec3(cx, 0, z1)), mat)
  end
  for k = 0, v.floors - 1 do
    layer("floor", floor_plan(k, 0.5), k * H, k * H + 0.5, v.color)
    layer("glazing", floor_plan(k + 0.5, -0.15), k * H + 0.5, (k + 1) * H, "aluminium #7d9db3")
  end
  layer("roof", floor_plan(v.floors, 0.5), v.floors * H, v.floors * H + 0.7, v.color)
  layer("roof plant", floor_plan(v.floors, -v.w * 0.22), v.floors * H + 0.7, v.floors * H + 2.6, "aluminium #9aa1a8")
end

slab{outline = {{-30, -34}, {150, -34}, {150, 30}, {-30, 30}}, z = 0, thickness = 0.4,
     material = "paving #c3beb3", role = "ground", name = "square"}
box("lawn", -26, 16, 0, 146, 27, 0.08, "grass #76994a")
box("street", -30, -31, 0, 150, -22, 0.04, "asphalt #55565a")
for i, v in ipairs(VARIANTS) do building(v, (i - 1) * 40) end

local function tree(x, y, h, leaf)
  turn("trunk", {{0, 0}, {0.2, 0}, {0.15, h * 0.45}, {0, h * 0.45}}, x, y, 0, "bark #6b5038")
  turn("crown", {{0, h * 0.3}, {h * 0.22, h * 0.4}, {h * 0.3, h * 0.6}, {h * 0.2, h * 0.86}, {0, h}}, x, y, 0, leaf)
end
for i = 0, 17 do
  tree(-22 + i * 9.8, 21.5, 6 + (i % 3), i % 2 == 0 and "foliage #4f7f38" or "foliage #7ea447")
end
for i = 0, 8 do tree(-20 + i * 20, -16, 4.5, "foliage #6a9440") end
local paints = {"paint #b8322c", "paint #e8e6e1", "paint #2c5f8a", "paint #e0a926"}
for i = 0, 7 do
  local x = -22 + i * 22
  box("car", x, -28.5, 0.3, x + 4.4, -26.6, 1.0, paints[i % 4 + 1])
  box("cabin", x + 1.1, -28.35, 1.0, x + 3.2, -26.75, 1.55, "aluminium #3d4a55")
  for _, k in ipairs{0.5, 3.2} do box("wheels", x + k, -28.55, 0, x + k + 0.7, -26.55, 0.62, "rubber #222326") end
end
for i = 0, 15 do
  local x, y = -18 + i * 10.4, -12 - (i % 3) * 2
  turn("person", {{0, 0}, {0.2, 0}, {0.27, 1.4}, {0, 1.55}}, x, y, 0, paints[i % 4 + 1])
  turn("head", {{0, 1.5}, {0.17, 1.66}, {0, 1.85}}, x, y, 0, "paint #d9a98a")
end

audit{} -- report duplicates, clashes and parts that do not reach the ground
