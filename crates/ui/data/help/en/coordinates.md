# Coordinates and georeferencing
@tags coordinates, georeference, origin, true north
@context mgr.coords
@commands mgr.coords mgr.project_info site.survey_point
@see linked_models topography units

Coordinates tie the project to the outside world: shared origin, rotation to north, position on the site. They are needed for links and exchange.

## steps
1. Open `GC` ([[cmd:mgr.coords]]).
2. Set the project origin and the rotation angle relative to north.
3. Enter coordinates and elevation of the base point (in metres or project units).
4. Confirm: background models and underlays shift according to the setup.
5. For linked models use the same origin: [[topic:linked_models]].
6. Project information (name, address) - [[cmd:mgr.project_info]].
7. Known points: [[cmd:site.survey_point]]. Pick a point of the model, type its real easting, northing and height, then give the angle to north or a second point; the window shows the remaining error. The model stays where it is, and IFC carries the points.
8. A linked file with other coordinates says how far it is from its place; "Align by coordinates" moves it there.

## keys
- `GC` - coordinates
- `Esc` - close the window
- `Ctrl+Z` - undo

## tips
- Set georeferencing before you start working: a later shift affects all links.
- Units and precision: [[topic:units]].
- Coordinates are taken into account on IFC export.
