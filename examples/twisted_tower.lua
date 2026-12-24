-- A twisting tower in a city block: neighbours, streets, cars and trees give it scale.
--   ddc run --new examples/twisted_tower.lua --out tower.ddc
local FLOORS = param("floors", 34, {min = 8, max = 60})
local TWIST = param("twist", 100, {min = 0, max = 180}) -- degrees from street to roof

local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude({{0, 0}, {x1 - x0, 0}, {x1 - x0, y1 - y0}, {0, y1 - y0}},
              vec3(x0, y0, z0), vec3(x0, y0, z1)), mat)
end
local function turn(name, pts, x, y, z, mat)
  return part(name, revolve_axis(pts, vec3(x, y, z), vec3(x, y, z + 1)), mat)
end

-- the tower: every floor is the same square, turned and narrowed a little
local H = 3.6
local function corners(k, half)
  local a = math.rad(TWIST * k / FLOORS)
  local r = half * (1 - 0.28 * k / FLOORS)
  local pts = {}
  for _, c in ipairs{{1, 0.72}, {0.72, 1}, {-0.72, 1}, {-1, 0.72}, {-1, -0.72}, {-0.72, -1}, {0.72, -1}, {1, -0.72}} do
    pts[#pts + 1] = {r * (c[1] * math.cos(a) - c[2] * math.sin(a)), r * (c[1] * math.sin(a) + c[2] * math.cos(a))}
  end
  return pts
end
for k = 0, FLOORS - 1 do
  local z = k * H
  part("floor", extrude(corners(k, 14), vec3(0, 0, z), vec3(0, 0, z + 0.45)), "paint #f1f0ec")
  part("glazing", extrude(corners(k + 0.5, 13.3), vec3(0, 0, z + 0.45), vec3(0, 0, z + H)),
       k % 2 == 0 and "aluminium #7fa9c0" or "aluminium #94bccf")
end
part("roof", extrude(corners(FLOORS, 14), vec3(0, 0, FLOORS * H), vec3(0, 0, FLOORS * H + 0.6)), "paint #f1f0ec")
part("crown", extrude(corners(FLOORS, 9), vec3(0, 0, FLOORS * H + 0.6), vec3(0, 0, FLOORS * H + 4)),
     "aluminium #8d969e")

-- streets, pavements and the neighbours around the square
slab{outline = {{-112, -112}, {112, -112}, {112, 112}, {-112, 112}}, z = 0, thickness = 0.4,
     material = "asphalt #55565a", role = "ground", name = "streets"}
local blocks = {-78, -26, 26, 78}
local walls = {"render #e8d9c0", "brick #b5705a", "render #d5d8d6", "stone #cbbfa6", "render #c9a98a"}
local function house(cx, cy, w, d, floors, wall)
  box("ground floor", cx - w / 2, cy - d / 2, 0.18, cx + w / 2, cy + d / 2, 4, "concrete #7b7973")
  for f = 0, floors - 1 do
    local z = 4 + f * 3.2
    box("band", cx - w / 2 - 0.15, cy - d / 2 - 0.15, z, cx + w / 2 + 0.15, cy + d / 2 + 0.15, z + 1.3, wall)
    box("windows", cx - w / 2, cy - d / 2, z + 1.3, cx + w / 2, cy + d / 2, z + 3.2, "aluminium #5d7589")
    for x = -w / 2, w / 2 - 0.5, (w - 0.5) / 5 do
      for _, y in ipairs{-d / 2 - 0.08, d / 2 - 0.12} do
        box("pier", cx + x, cy + y, z + 1.3, cx + x + 0.5, cy + y + 0.2, z + 3.2, wall)
      end
    end
    for y = -d / 2, d / 2 - 0.5, (d - 0.5) / 4 do
      for _, x in ipairs{-w / 2 - 0.08, w / 2 - 0.12} do
        box("pier", cx + x, cy + y, z + 1.3, cx + x + 0.2, cy + y + 0.5, z + 3.2, wall)
      end
    end
  end
  local top = 4 + floors * 3.2
  box("parapet", cx - w / 2, cy - d / 2, top, cx + w / 2, cy + d / 2, top + 0.6, "concrete #a9a69f")
  box("plant", cx - 3, cy - 2, top + 0.6, cx + 3, cy + 2, top + 2.4, "aluminium #b4b9bd")
end
for i, x in ipairs(blocks) do
  for j, y in ipairs(blocks) do
    box("pavement", x - 21, y - 21, 0, x + 21, y + 21, 0.18, "paving #bdb8ad")
    local centre = (i == 2 or i == 3) and (j == 2 or j == 3)
    if not centre then
      local n = i * 5 + j * 3
      local floors = 3 + (n % 4) + ((j > 2) and 3 or 0)
      house(x, y + 7.5, 32, 17, floors, walls[n % #walls + 1])
      house(x - 7.5, y - 10, 17, 14, floors - 1 - n % 2, walls[(n + 2) % #walls + 1])
    end
  end
end
for _, y in ipairs{-52, 0, 52} do
  for x = -104, 100, 8 do box("road marking", x, y - 0.12, 0, x + 3.5, y + 0.12, 0.03, "paint #e9e6dc") end
end

local function tree(x, y, h, leaf)
  turn("trunk", {{0, 0}, {0.22, 0}, {0.16, h * 0.45}, {0, h * 0.45}}, x, y, 0.1, "bark #6b5038")
  turn("crown", {{0, h * 0.3}, {h * 0.22, h * 0.4}, {h * 0.3, h * 0.6}, {h * 0.2, h * 0.86}, {0, h}}, x, y, 0.1, leaf)
end
-- the square around the tower
box("garden west", -44, -44, 0.18, -22, 44, 0.3, "grass #6f9447")
box("garden east", 22, -44, 0.18, 44, 44, 0.3, "grass #6f9447")
for y = -40, 40, 10 do
  tree(-38, y, 6.5, "foliage #4f7f38") tree(-28, y + 4, 5, "foliage #7ea447")
  tree(30, y + 2, 6, "foliage #6a9440") tree(39, y - 3, 7, "foliage #3f6b3a")
end
local function car(x, y, along_x, paint)
  local dx, dy = along_x and 4.4 or 1.9, along_x and 1.9 or 4.4
  box("car", x, y, 0.25, x + dx, y + dy, 0.95, paint)
  box("cabin", x + dx * (along_x and 0.25 or 0.08), y + dy * (along_x and 0.08 or 0.25), 0.95,
      x + dx * (along_x and 0.72 or 0.92), y + dy * (along_x and 0.92 or 0.72), 1.5, "aluminium #3d4a55")
  for _, k in ipairs{0.12, 0.7} do
    if along_x then box("wheels", x + dx * k, y - 0.05, 0, x + dx * k + 0.7, y + dy + 0.05, 0.6, "rubber #222326")
    else box("wheels", x - 0.05, y + dy * k, 0, x + dx + 0.05, y + dy * k + 0.7, 0.6, "rubber #222326") end
  end
end
local paints = {"paint #b8322c", "paint #e8e6e1", "paint #2c5f8a", "paint #2f3236", "paint #e0a926"}
for i = 0, 17 do
  car(-100 + i * 11.3, -55 + (i % 2) * 4, true, paints[i % 5 + 1])
  car(-104 + i * 12, 49 + (i % 2) * 4, true, paints[(i + 2) % 5 + 1])
  car(-55 + (i % 2) * 4, -96 + i * 10.7, false, paints[(i + 1) % 5 + 1])
  car(49 + (i % 2) * 4, -100 + i * 11.1, false, paints[(i + 3) % 5 + 1])
end

audit{} -- report duplicates, clashes and parts that do not reach the ground
