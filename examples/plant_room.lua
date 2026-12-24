-- A heating plant room with two walls cut away: boilers, tanks, pumps, pipes and a technician.
--   ddc run --new examples/plant_room.lua --out plant_room.ddc
local function box(name, x0, y0, z0, x1, y1, z1, mat)
  return part(name, extrude({{0, 0}, {x1 - x0, 0}, {x1 - x0, y1 - y0}, {0, y1 - y0}},
              vec3(x0, y0, z0), vec3(x0, y0, z1)), mat)
end
local function turn(name, pts, x, y, z, mat)
  return part(name, revolve_axis(pts, vec3(x, y, z), vec3(x, y, z + 1)), mat)
end
local function rod(name, r, p, q, mat)
  return part(name, extrude(profile.circle(r), p, q), mat)
end
local function ball(name, p, r, mat)
  local pts = {{0, -r}}
  for i = -3, 3 do pts[#pts + 1] = {r * math.cos(i * math.pi / 8), r * math.sin(i * math.pi / 8)} end
  pts[#pts + 1] = {0, r}
  return turn(name, pts, p.x, p.y, p.z, mat)
end
-- a pipe through any number of points, with a rounded joint at each corner
local function pipe_run(r, mat, pts)
  for i = 1, #pts - 1 do rod("pipe", r, pts[i], pts[i + 1], mat) end
  for i = 2, #pts - 1 do ball("elbow", pts[i], r * 1.04, mat) end
end
local SUPPLY, RETURN, GAS, AIR = "paint #d2402f", "paint #2766b8", "paint #e8b21e", "aluminium #c5cacd"

slab{outline = {{0, 0}, {16, 0}, {16, 10}, {0, 10}}, z = 0, thickness = 0.35,
     material = "concrete #b4b1aa", role = "ground", name = "floor"}
box("back wall", -0.3, 10, 0, 16.3, 10.3, 4.6, "plaster #e9e6de")
box("side wall", -0.3, 0, 0, 0, 10, 4.6, "plaster #dedbd2")
for i = 0, 7 do box("floor line", 0.4 + i * 2, 3.3, 0, 1.6 + i * 2, 3.4, 0.012, "paint #e8b21e") end

-- two boilers on plinths with flues through the back wall
for _, x in ipairs{1.2, 4.4} do
  box("plinth", x - 0.15, 6.6, 0, x + 2.15, 9.3, 0.18, "concrete #8f8c86")
  box("boiler", x, 6.8, 0.18, x + 2, 9.1, 2.1, "paint #3b6ea5")
  box("boiler front", x + 0.15, 6.72, 0.35, x + 1.85, 6.8, 1.9, "paint #24486e")
  box("burner", x + 0.65, 6.3, 0.55, x + 1.35, 6.72, 1.15, "paint #c8462f")
  box("control panel", x + 0.55, 6.66, 1.45, x + 1.45, 6.72, 1.75, "light panel #d8f0d0")
  rod("flue", 0.22, vec3(x + 1, 8.6, 2.1), vec3(x + 1, 8.6, 3.9), AIR)
  rod("flue", 0.22, vec3(x + 1, 8.6, 3.9), vec3(x + 1, 10, 3.9), AIR)
  ball("elbow", vec3(x + 1, 8.6, 3.9), 0.23, AIR)
  pipe_run(0.09, SUPPLY, {vec3(x + 0.5, 7.4, 2.1), vec3(x + 0.5, 7.4, 3.2), vec3(x + 0.5, 5.6, 3.2)})
  pipe_run(0.09, RETURN, {vec3(x + 1.5, 7.4, 2.1), vec3(x + 1.5, 7.4, 2.85), vec3(x + 1.5, 5.1, 2.85)})
  pipe_run(0.04, GAS, {vec3(x + 1, 6.45, 0.6), vec3(x + 1, 6.45, 0.35), vec3(x + 1, 5.9, 0.35), vec3(x + 1, 5.9, 3.6)})
  ball("gas valve", vec3(x + 1, 5.9, 1.2), 0.09, GAS)
end
pipe_run(0.05, GAS, {vec3(0, 5.9, 3.6), vec3(5.4, 5.9, 3.6)})

-- two headers carry supply and return to the tanks and pumps
pipe_run(0.14, SUPPLY, {vec3(1.2, 5.6, 3.2), vec3(14.6, 5.6, 3.2)})
pipe_run(0.14, RETURN, {vec3(1.2, 5.1, 2.85), vec3(14.6, 5.1, 2.85)})

-- buffer tanks
for _, x in ipairs{8.4, 10.6} do
  turn("tank", {{0, 0.35}, {0.5, 0.4}, {0.82, 0.6}, {0.85, 0.75}, {0.85, 2.75}, {0.8, 2.92}, {0.5, 3.1}, {0, 3.16}},
       x, 8.4, 0, "steel #c9ced3")
  for _, z in ipairs{1.2, 2.3} do rod("band", 0.87, vec3(x, 8.4, z), vec3(x, 8.4, z + 0.08), "paint #d2402f") end
  for k = 0, 2 do
    local a = k * 2 * math.pi / 3 + 0.5
    rod("tank leg", 0.06, vec3(x + 0.55 * math.cos(a), 8.4 + 0.55 * math.sin(a), 0),
        vec3(x + 0.55 * math.cos(a), 8.4 + 0.55 * math.sin(a), 0.5), "steel #6c737a")
  end
  pipe_run(0.08, SUPPLY, {vec3(x - 0.3, 5.6, 3.2), vec3(x - 0.3, 5.6, 3.5), vec3(x - 0.3, 8.4, 3.5), vec3(x - 0.3, 8.4, 3.05)})
  pipe_run(0.08, RETURN, {vec3(x + 0.3, 5.1, 2.85), vec3(x + 0.3, 7.2, 2.85), vec3(x + 0.3, 7.2, 1.0), vec3(x + 0.3, 7.75, 1.0)})
end
turn("expansion vessel", {{0, 0.3}, {0.45, 0.45}, {0.55, 0.7}, {0.55, 1.4}, {0.45, 1.65}, {0, 1.8}}, 13.4, 8.8, 0, "paint #c33b2b")
rod("vessel leg", 0.12, vec3(13.4, 8.8, 0), vec3(13.4, 8.8, 0.35), "steel #6c737a")

-- three pumps in a row, each with valves and a gauge
for i, x in ipairs{9.0, 11.2, 13.4} do
  local y = 3.0
  box("pump base", x - 0.45, y - 0.55, 0, x + 0.45, y + 0.55, 0.2, "concrete #8f8c86")
  rod("motor", 0.24, vec3(x, y - 0.5, 0.46), vec3(x, y + 0.1, 0.46), "paint #2f8a5b")
  rod("casing", 0.3, vec3(x, y + 0.1, 0.46), vec3(x, y + 0.42, 0.46), "cast iron #44494f")
  box("foot", x - 0.15, y - 0.35, 0.2, x + 0.15, y + 0.3, 0.3, "cast iron #44494f")
  local mat = (i == 2) and RETURN or SUPPLY
  local z = (i == 2) and 2.85 or 3.2
  local head = (i == 2) and 5.1 or 5.6
  pipe_run(0.09, mat, {vec3(x, y + 0.3, 0.6), vec3(x, y + 0.3, 1.5), vec3(x, head, 1.5), vec3(x, head, z)})
  rod("valve", 0.14, vec3(x, y + 0.3, 0.95), vec3(x, y + 0.3, 1.15), "cast iron #44494f")
  rod("handle", 0.17, vec3(x, y + 0.12, 1.05), vec3(x, y + 0.18, 1.05), "paint #c33b2b")
  rod("gauge", 0.1, vec3(x, y + 0.17, 1.35), vec3(x, y + 0.23, 1.35), "paint #f4f4f2")
end

-- cable tray, switch cabinet, ventilation duct
box("duct", 0, 1.6, 3.7, 16, 2.4, 4.2, AIR)
for i = 0, 6 do
  box("duct joint", 0.6 + i * 2.4, 1.56, 3.66, 0.68 + i * 2.4, 2.44, 4.24, "aluminium #9ba2a7")
end
box("hanger", 0, 1.55, 3.6, 16, 1.6, 3.7, "steel #6c737a")
box("cabinet", 0, 1.2, 0, 0.55, 3.8, 2.0, "paint #9aa1a6")
for i = 0, 2 do box("cabinet door", 0.55, 1.3 + i * 0.84, 0.15, 0.58, 2.05 + i * 0.84, 1.85, "paint #b9bfc3") end
box("lamp", 0.55, 1.6, 1.6, 0.6, 1.7, 1.7, "light panel #8cf08c")

local function person(x, y, shirt)
  for _, dx in ipairs{-0.13, 0.13} do rod("leg", 0.095, vec3(x + dx, y, 0), vec3(x + dx, y, 0.9), "paint #2b3546") end
  turn("body", {{0, 0.86}, {0.22, 0.88}, {0.26, 1.42}, {0.09, 1.56}, {0, 1.56}}, x, y, 0, shirt)
  ball("head", vec3(x, y, 1.68), 0.14, "paint #d9a98a")
  turn("helmet", {{0, 1.73}, {0.18, 1.74}, {0.13, 1.86}, {0, 1.9}}, x, y, 0, "paint #f2c200")
end
person(6.4, 3.9, "paint #f07a1a")

audit{} -- report duplicates, clashes and parts that do not reach the ground
