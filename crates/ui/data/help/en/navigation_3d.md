# Navigating in 3D
@tags 3D, orbit, camera, rotate, pan, zoom
@commands view.3d view.zoom_in view.zoom_out view.zoom_fit view.zoom_sel view.section_box view.style
@see views_3d section_box big_files

In the 3D view the camera orbits around a point of interest. The camera never affects the model; selection and highlighting work as in plan.

## steps
1. Open 3D: `Ctrl+3` ([[cmd:view.3d]]).
2. Orbit: hold `Shift` and drag with the middle button. The left button selects, drags a selection frame and moves elements. The view turns around the middle of the selection; with nothing selected, around the middle of the visible model. The orbit option [[cmd:view.orbit_center]] switches to the point under the cursor.
3. Pan: drag with the middle button. Without a middle button hold `Space` and drag (`Space` + `Shift` orbits). Arrow keys over the view turn it, `Shift` + arrows move it.
4. Zoom: wheel - zooms toward the point under the cursor. `Ctrl` with the middle button zooms smoothly: up is closer. Keys: `+` and `-`, held down they go on; also the buttons + and − at the edge of the view. While you draw and type numbers, use `Alt` + `+` and `Alt` + `-`.
5. Fit the model: press `F` over the view or double-click the middle button; also [[cmd:view.zoom_fit]]. With a selection `F` shows all of it; the double click always shows the whole visible model.
6. Zoom to selection: [[cmd:view.zoom_sel_3d]]; home view: [[cmd:view.home_3d]]; perspective or orthographic: [[cmd:view.projection]]; walk and fly: [[cmd:view.walk]] (`WASD`, mouse to look, `Esc` to exit).
7. To look inside, limit the model with a [[topic:section_box]] or isolate part of it ([[topic:visibility]]).

## keys
- LMB - select, frame, move
- MMB drag - pan
- `Shift` + MMB or `Space` + `Shift` + drag - orbit
- Wheel - zoom to cursor
- `+` / `-` - zoom in / out
- Arrows - turn, `Shift` + arrows - pan
- `Ctrl` + MMB drag - zoom
- `F` - zoom to fit
- `Ctrl+3` - 3D view

## tips
- Laptop touchpad: turn on Touchpad in the settings, next to the mouse navigation. Two fingers then move the view, a pinch or `Ctrl` + two fingers zooms, `Alt` + two fingers turns the 3D view.
- The mouse setting also has a game scheme (right button orbits, `WASD` moves) and the old one (left button orbits).
- Clicking an element in 3D selects it; grips (wall ends, height, levels) can be dragged right in 3D.
- For heavy models see [[topic:big_files]].
