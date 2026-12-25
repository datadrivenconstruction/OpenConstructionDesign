-- every case but 10 is a correct part; 7 and 9 hang in the air, which the checker may say
local case = param("case", 1, {min = 1, max = 10})
local V = vec3
if case == 1 then       -- turned collar, 40/60 x 8 mm: turned on a lathe, not a bent bar
  part("turned collar", revolve_axis({{0.020, 0}, {0.030, 0}, {0.030, 0.008}, {0.020, 0.008}}, V(0, 0, 0), V(0, 0, 1)), "steel")
elseif case == 2 then   -- the same collar as a ring profile pushed along its axis: accepted
  part("turned collar", extrude(profile.ring(0.030, 0.020), V(0, 0, 0), V(0, 0, 0.008)), "steel")
elseif case == 3 then   -- M20 bolt through the web of a post, tagged as a bolt
  part("post", extrude(profile.rect(0.2, 0.2), V(0, 0, 0), V(0, 0, 3)), "steel")
  part("bolt", extrude(profile.circle(0.010), V(0.09, 0.05, 1), V(0.17, 0.05, 1)), "steel;bolt=M20;hole=22")
elseif case == 4 then   -- stiffener plate on the face of a post, tagged as a plate
  part("post", extrude(profile.rect(0.2, 0.2), V(0, 0, 0), V(0, 0, 3)), "steel")
  part("stiffener", extrude(profile.rect(0.05, 0.010), V(0.125, 0, 1), V(0.125, 0, 1.2)), "steel;plate")
elseif case == 5 then   -- washer M20, 37 x 3 mm (standard thickness)
  part("washer", revolve_axis({{0.0105, 0}, {0.0185, 0}, {0.0185, 0.003}, {0.0105, 0.003}}, V(0, 0, 0), V(0, 0, 1)), "steel")
elseif case == 6 then   -- two parallel handrail bars 60 mm apart that never meet
  part("bar a", extrude(profile.circle(0.006), V(0, 0, 0.0), V(0, 0, 1)), "steel")
  part("bar b", extrude(profile.circle(0.006), V(0.03, 0, 0.0), V(0.03, 0, 1)), "steel")
elseif case == 7 then   -- beam cut back to the face of a 500 mm column; the axis lines cross exactly
  part("column", extrude(profile.rect(0.5, 0.3), V(0, 0, 0), V(0, 0, 4)), "steel")
  part("beam", extrude(profile.rect(0.16, 0.16), V(0.265, 0, 3), V(4, 0, 3)), "steel")
elseif case == 8 then   -- turned cover with a collar: an outline with an inner corner
  part("turned cover", revolve_axis({{0.020, 0}, {0.060, 0}, {0.060, 0.006}, {0.026, 0.006}, {0.026, 0.030}, {0.020, 0.030}}, V(0, 0, 0), V(0, 0, 1)), "steel")
elseif case == 9 then   -- two 40 mm lamellas of one glued beam
  part("lamella 1", extrude(profile.rect(0.16, 0.04), V(0, 0, 3), V(5, 0, 3)), "timber")
  part("lamella 2", extrude(profile.rect(0.16, 0.04), V(0, 0, 3.04), V(5, 0, 3.04)), "timber")
else                    -- a floor on nothing: a correct finding, for comparison
  part("floor", extrude(profile.rect(5, 5), V(0, 0, 7.74), V(0, 0, 8)), "concrete")
end
