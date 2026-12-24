-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
-- paved court with two raised planting beds edged in pale stone
part("bed", extrude(profile.rect(60, 70), vec3(0, 6, -0.12), vec3(0, 6, -0.022)), "gravel #7d776d")
local tones = {"#b9b3a8", "#b3ada2", "#bfb9ae"}
for i = -24, 23 do
  for j = -34, 36 do
    local x, y = i * 1.2 + (j % 2) * 0.6 + 0.6, j * 0.6
    part("paver", extrude(profile.rect(1.19, 0.59), vec3(x, y, -0.022), vec3(x, y, 0)), "paving " .. tones[(i * 7 + j * 3) % 3 + 1])
  end
end
local function planter(x0, x1, y0, y1)
  local xm, ym, w, d, t, h = (x0 + x1) / 2, (y0 + y1) / 2, x1 - x0, y1 - y0, 0.12, 0.22
  part("edge", extrude(profile.rect(w, t), vec3(xm, y0 + t / 2, 0), vec3(xm, y0 + t / 2, h)), "Paint stone #cfc9bd")
  part("edge", extrude(profile.rect(w, t), vec3(xm, y1 - t / 2, 0), vec3(xm, y1 - t / 2, h)), "Paint stone #cfc9bd")
  part("edge", extrude(profile.rect(t, d - 2 * t), vec3(x0 + t / 2, ym, 0), vec3(x0 + t / 2, ym, h)), "Paint stone #cfc9bd")
  part("edge", extrude(profile.rect(t, d - 2 * t), vec3(x1 - t / 2, ym, 0), vec3(x1 - t / 2, ym, h)), "Paint stone #cfc9bd")
  part("soil", extrude(profile.rect(w - 2 * t, d - 2 * t), vec3(xm, ym, 0), vec3(xm, ym, 0.17)), "Paint soil #4a4038")
end
planter(-7.2, -0.9, -0.6, 3.4)
planter(0.9, 7.2, 0.6, 4.6)
planter(-9, 9, 6.0, 7.6)
-- garden wall: brick in stretcher bond on a plinth, soldier course and stone coping
local bricks = {"#a8705a", "#9d6450", "#b07c63", "#98604f"}
part("mortar", extrude(profile.rect(44.1, 0.2), vec3(0, 14.0, 0), vec3(0, 14.0, 2.325)), "Paint mortar #c3b8a8")
for row = 0, 27 do
  local z = row * 0.075 + 0.01
  local off = (row % 2) * 0.1125
  for i = 0, 194 do
    local x = -21.9 + i * 0.225 + off
    part("brick", extrude(profile.rect(0.215, 0.015), vec3(x, 13.892, z), vec3(x, 13.892, z + 0.065)), "Paint brick " .. bricks[(i * 5 + row * 3 + (i * row) % 7) % 4 + 1])
  end
end
for i = 0, 585 do
  local x = -21.95 + i * 0.075
  part("soldier", extrude(profile.rect(0.065, 0.02), vec3(x, 13.89, 2.11), vec3(x, 13.89, 2.325)), "Paint brick " .. bricks[(i * 3) % 4 + 1])
end
for i = 0, 48 do
  local x = -21.6 + i * 0.9
  part("coping", extrude(profile.rect(0.892, 0.3), vec3(x, 14.0, 2.325), vec3(x, 14.0, 2.405)), "Paint stone #cfc9bd")
end
-- benches: hardwood slats on flat-steel frames; seat top at 0.46
local function bench(cx, cy)
  for i = 0, 4 do
    local y = cy - 0.18 + i * 0.09
    part("slat", extrude(profile.rect(1.8, 0.078), vec3(cx, y, 0.425), vec3(cx, y, 0.46)), "Paint pale wood #b08a5e")
  end
  for _, dx in ipairs({-0.72, 0.72}) do
    part("rail", extrude(profile.rect(0.05, 0.43), vec3(cx + dx, cy, 0.41), vec3(cx + dx, cy, 0.425)), "Paint dark #35383a")
    for _, dy in ipairs({-0.17, 0.17}) do
      part("leg", extrude(profile.rect(0.05, 0.03), vec3(cx + dx, cy + dy, 0.012), vec3(cx + dx, cy + dy, 0.41)), "Paint dark #35383a")
    end
    part("foot", extrude(profile.rect(0.07, 0.43), vec3(cx + dx, cy, 0), vec3(cx + dx, cy, 0.012)), "Paint dark #35383a")
  end
end
bench(4.2, 0.2)
bench(-3.2, -1.05)
