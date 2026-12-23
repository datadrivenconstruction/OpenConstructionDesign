-- A family house on a sloped garden plot: terrace, trees, a car and people for scale.
--   ddc run --new examples/family_house.lua --out house.ddc
-- Walls, doors, windows and rooms are building elements; the rest are solids.
-- Add --param roof=false to lift the roof off and look inside.
local ROOF = param("roof", true)
-- and --param site=false to keep the house alone, for a clean floor plan.
local SITE = param("site", true)
local H = 3.0 -- ceiling height
local PITCH = math.rad(32)

local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude({{0, 0}, {x1 - x0, 0}, {x1 - x0, y1 - y0}, {0, y1 - y0}},
              vec3(x0, y0, z0), vec3(x0, y0, z1)), mat)
end
-- a cross-section drawn in (y, z), extruded along x
local function prism(name, pts, x0, x1, mat)
  return part(name, extrude(pts, vec3(x0, 0, 0), vec3(x1, 0, 0)), mat)
end
local function turn(name, pts, x, y, z, mat)
  return part(name, revolve_axis(pts, vec3(x, y, z), vec3(x, y, z + 1)), mat)
end
local function ball(name, x, y, z, r, mat, squash)
  local pts = {{0, -r * squash}}
  for i = -3, 3 do
    local a = i * math.pi / 8
    pts[#pts + 1] = {r * math.cos(a), r * squash * math.sin(a)}
  end
  pts[#pts + 1] = {0, r * squash}
  return turn(name, pts, x, y, z, mat)
end

-- the ground: falls to the street in front, rises behind the house
local function ground(y)
  if y <= -12 then return -1.5 elseif y <= -4 then return -1.5 + (y + 12) / 8 * 1.5 - 0.05
  elseif y <= 10 then return -0.05 elseif y <= 17 then return (y - 10) / 7 * 2 - 0.05
  else return 1.95 end
end
if SITE then
  prism("garden", {{-16, -3}, {22, -3}, {22, 1.95}, {17, 1.95}, {10, -0.05}, {-4, -0.05},
                   {-12, -1.5}, {-16, -1.5}}, -14, 27, "grass #7c9a4e")
  prism("street", {{-17.6, -3}, {-16, -3}, {-16, -1.52}, {-17.6, -1.52}}, -14, 27, "asphalt #4a4b4e")
  prism("drive", {{-16, -1.49}, {-12, -1.49}, {-4, -0.02}, {0, -0.02}, {0, -0.4}, {-4, -0.4}, {-12, -1.8}, {-16, -1.8}},
        15.4, 19.0, "paving #b9b2a4")
  for i = 0, 11 do -- stepping stones down to the street
    local y = -4.2 - i * 0.95
    box("step", 6.6, y - 0.6, ground(y - 0.3) - 0.1, 7.8, y, ground(y - 0.3) + 0.07, "stone #cfc8b8")
  end
  -- garden walls close the plot
  local function garden(x0, y0, x1, y1, h) wall{a = vec3(x0, y0, 0), b = vec3(x1, y1, 0), height = h} end
  garden(-13.6, -15.6, 26.6, -15.6, 0.15) -- a kerb along the street
  garden(-13.6, -15.6, -13.6, 10, 0.9)
  garden(26.6, -15.6, 26.6, 10, 0.9)
  garden(-13.6, 10, -13.6, 21.6, 2.8)
  garden(26.6, 10, 26.6, 21.6, 2.8)
  garden(-13.6, 21.6, 26.6, 21.6, 2.8)
end

-- ground floor: walls, openings, rooms
box("floor slab", -0.2, -0.2, -0.3, 12.2, 8.2, 0, "concrete #cfcac0")
local function wall2(x0, y0, x1, y1) return wall{a = vec3(x0, y0, 0), b = vec3(x1, y1, 0), height = H} end
local south = wall2(0, 0, 12, 0)
local east = wall2(12, 0, 12, 8)
local north = wall2(12, 8, 0, 8)
local west = wall2(0, 8, 0, 0)
window{wall = south, at = 2.6, width = 3.6, height = 2.4, sill = 0.1}
door{wall = south, at = 6.0, width = 1.1, height = 2.3}
window{wall = south, at = 9.4, width = 3.0, height = 2.4, sill = 0.1}
window{wall = east, at = 2.2, width = 2.0, height = 1.4, sill = 0.9}
window{wall = east, at = 6.0, width = 1.4, height = 1.4, sill = 0.9}
window{wall = north, at = 2.4, width = 1.8, height = 1.3, sill = 0.9}
window{wall = north, at = 6.2, width = 0.9, height = 0.9, sill = 1.4}
window{wall = north, at = 9.8, width = 2.0, height = 1.3, sill = 0.9}
window{wall = west, at = 2.0, width = 1.8, height = 1.3, sill = 0.9}
window{wall = west, at = 5.8, width = 2.4, height = 1.4, sill = 0.9}

local mid = wall2(0, 4.6, 12, 4.6)
door{wall = mid, at = 4.4}
door{wall = mid, at = 6.3, width = 0.8}
door{wall = mid, at = 8.4}
wall2(4.9, 4.6, 4.9, 8)
wall2(7.3, 4.6, 7.3, 8)
local hall = wall2(7.3, 0, 7.3, 4.6)
door{wall = hall, at = 3.6}

room{at = vec3(3.4, 2.3, 0), name = "Living and dining", number = "1"}
room{at = vec3(9.6, 2.3, 0), name = "Kitchen", number = "2"}
room{at = vec3(2.4, 6.3, 0), name = "Bedroom", number = "3"}
room{at = vec3(6.1, 6.3, 0), name = "Bathroom", number = "4"}
room{at = vec3(9.6, 6.3, 0), name = "Child's room", number = "5"}

-- furniture
box("rug", 0.9, 1.0, 0, 3.9, 3.4, 0.02, "paint #b4533f")
box("sofa", 0.5, 1.1, 0, 1.4, 3.3, 0.45, "paint #3f6277")
box("sofa back", 0.5, 1.1, 0.45, 0.75, 3.3, 0.95, "paint #3f6277")
box("coffee table", 2.1, 1.7, 0, 2.8, 2.7, 0.4, "timber #9a6b3f")
box("dining table", 4.6, 1.5, 0, 6.0, 3.3, 0.78, "timber #b98252")
for _, c in ipairs{{4.2, 1.8}, {4.2, 2.7}, {6.0, 1.8}, {6.0, 2.7}} do
  box("chair", c[1], c[2], 0, c[1] + 0.4, c[2] + 0.4, 0.48, "timber #6e4a2c")
end
box("counter", 11.1, 0.5, 0, 11.75, 4.0, 0.9, "stone #e8e4da")
box("island", 8.7, 1.4, 0, 9.5, 3.2, 0.9, "timber #b98252")
for _, b in ipairs{{0.4, 5.6, 2.4, 7.7}, {9.6, 5.6, 11.1, 7.7}} do
  box("bed", b[1], b[2], 0, b[3], b[4], 0.45, "paint #e9e4d8")
  box("blanket", b[1], b[2], 0.45, b[3], b[2] + 1.4, 0.52, "paint #7d9a8c")
end
box("bath", 5.2, 7.0, 0, 7.0, 7.8, 0.55, "paint #f4f4f2")
box("basin", 5.2, 5.2, 0, 5.9, 5.7, 0.85, "paint #f4f4f2")

-- gable roof, gable ends clad in timber, chimney
if ROOF then
  local rise = 4.0 * math.tan(PITCH)
  prism("ceiling", {{-0.2, H}, {8.2, H}, {8.2, H + 0.12}, {-0.2, H + 0.12}}, -0.2, 12.2, "plaster #eeeae0")
  for _, x in ipairs{-0.19, 11.99} do
    prism("gable", {{0, H + 0.12}, {8, H + 0.12}, {4, H + 0.12 + rise}}, x, x + 0.2, "timber #b98252")
  end
  local drop = 0.7 * math.tan(PITCH)
  local top = H + 0.12 + rise
  prism("roof south", {{-0.7, H + 0.12 - drop}, {4, top}, {4, top + 0.24}, {-0.7, H + 0.36 - drop}},
        -0.5, 12.5, "slate #3d4148")
  prism("roof north", {{8.7, H + 0.12 - drop}, {8.7, H + 0.36 - drop}, {4, top + 0.24}, {4, top}},
        -0.5, 12.5, "slate #3d4148")
  box("ridge", -0.5, 3.88, top + 0.16, 12.5, 4.12, top + 0.3, "aluminium #2c2f35")
  box("chimney", 0.2, 3.6, 0, 0.9, 4.4, H + 3.8, "brick #a35a44") -- over the fireplace
end

if SITE then
  -- terrace with a pergola
  box("terrace", -0.2, -3.6, -0.3, 16.0, -0.2, -0.02, "timber #a8764a")
  for _, p in ipairs{{12.6, -3.3}, {15.6, -3.3}, {12.6, -0.6}, {15.6, -0.6}} do
    box("post", p[1], p[2], -0.02, p[1] + 0.12, p[2] + 0.12, 2.5, "timber #6e4a2c")
  end
  for _, y in ipairs{-3.3, -0.6} do box("beam", 12.4, y, 2.38, 15.8, y + 0.12, 2.5, "timber #6e4a2c") end
  for i = 0, 8 do
    box("rafter", 12.45 + i * 0.4, -3.5, 2.5, 12.55 + i * 0.4, -0.4, 2.62, "timber #8a5f3a")
  end
  box("garden table", 13.4, -2.4, -0.02, 14.8, -1.4, 0.72, "timber #d2b48c")
  for _, x in ipairs{12.9, 14.9} do box("seat", x, -2.2, -0.02, x + 0.45, -1.7, 0.45, "paint #f0ede6") end
end

if SITE then
  local function person(x, y, z, shirt)
    for _, dx in ipairs{-0.12, 0.12} do
      turn("leg", {{0, 0}, {0.09, 0}, {0.1, 0.82}, {0, 0.82}}, x + dx, y, z, "paint #2f3a4a")
    end
    turn("body", {{0, 0.8}, {0.21, 0.82}, {0.25, 1.38}, {0.09, 1.52}, {0, 1.52}}, x, y, z, shirt)
    ball("head", x, y, z + 1.68, 0.14, "paint #d9a98a", 1.1)
  end
  person(5.2, -1.8, -0.02, "paint #c2452f")
  person(14.0, -3.0, -0.02, "paint #e0b23c")
  person(7.2, -9.0, ground(-9), "paint #2f6f8f")
  person(-3.5, 2.0, ground(2), "paint #7a4f8a")

  local function tree(x, y, h, leaf)
    local z = ground(y)
    turn("trunk", {{0, 0}, {h * 0.035, 0}, {h * 0.022, h * 0.5}, {0, h * 0.5}}, x, y, z - 0.1, "bark #6b5038")
    ball("crown", x, y, z + h * 0.66, h * 0.27, leaf, 1.05)
    ball("crown", x + h * 0.12, y + h * 0.05, z + h * 0.53, h * 0.19, leaf, 0.9)
    ball("crown", x - h * 0.13, y - h * 0.04, z + h * 0.58, h * 0.18, leaf, 0.9)
  end
  local greens = {"foliage #4f7f38", "foliage #6a9440", "foliage #3f6b3a", "foliage #8ba348"}
  for i, t in ipairs{{-9, -8, 5}, {-10, 4, 7}, {-7, 13, 6}, {-1, 15, 8}, {6, 19, 7}, {13, 15, 8},
                     {20, 17, 6}, {23, 7, 7}, {22, -6, 5}, {-11, 19, 9}, {25, 20, 9}, {1.5, -10, 3.5}} do
    tree(t[1], t[2], t[3], greens[i % #greens + 1])
  end
  for i = 0, 13 do
    ball("shrub", -0.6 + (i % 7) * 0.75 + (i > 6 and 14 or 0), 9.6, 0.25, 0.42, greens[i % 3 + 1], 0.85)
  end
  box("retaining wall", -12, 10.0, -0.1, 25, 10.35, 0.6, "stone #a49c8c")

  -- the car on the drive
  local function car(x, y, z, paint)
    local side = {{0, 0.35}, {4.4, 0.35}, {4.4, 0.95}, {3.4, 1.05}, {2.8, 1.55}, {1.2, 1.55}, {0.5, 1.05}, {0, 0.95}}
    local pts = {}
    for _, p in ipairs(side) do pts[#pts + 1] = {y + p[1], z + p[2]} end
    prism("car body", pts, x, x + 1.85, paint)
    for _, dy in ipairs{0.8, 3.5} do
      for _, dx in ipairs{-0.06, 1.69} do
        part("wheel", extrude(profile.circle(0.36), vec3(x + dx, y + dy, z + 0.36),
             vec3(x + dx + 0.22, y + dy, z + 0.36)), "rubber #222326")
      end
    end
  end
  car(16.2, -3.9, -0.02, "paint #b8322c")
end

audit{} -- report duplicates, clashes and parts that do not reach the ground
