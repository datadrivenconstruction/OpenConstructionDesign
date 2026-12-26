# Getting started

## First start

The first start asks how you want to work: with AI, BIM by hand, simple 3D or 2D drafting. You
can switch at any time; "My setup" brings back the panels and mouse you had before. In the
standard mouse navigation the left button selects, the middle one pans, Shift with it orbits around
the selection, Ctrl with it zooms, a double click of it shows everything, and the wheel zooms to the
cursor. In every view Ctrl adds to the selection and Shift removes from it. Without a middle button, hold Space and drag.
The keys `+` and `-` zoom in every view, in 3D the arrow keys turn the view and Shift with them moves it;
for a laptop touchpad there is a Touchpad setting. The mouse setting also offers a
game scheme and the old one. The project browser and properties can be docked left, right or at
the bottom, or float over the drawing.

## Open or create a model

- **Ctrl+N** creates a project, **Ctrl+O** opens a file, **Ctrl+S** saves. A project is one
  `.ddc` file (SQLite) holding the model and its full change history.
- You can open IFC, `.dwg`, `.dxf`, PDF (as an underlay), XLSX and mesh files (glTF, STEP, STL,
  OBJ) directly (`.rvt` needs an optional bridge module
  distributed separately, see [formats.md](formats.md)). The editor converts them into a
  project; the original file is never modified.
- Save as a project, or export to IFC, XLSX, glTF, STEP and other open formats (see
  [formats.md](formats.md)).

## First model in ten minutes

1. Add a level (Architecture, Level) and open its plan (Ctrl+1).
2. Draw walls with the Wall tool: click points, or type a length and angle.
3. Add a floor, a door and a window; they attach to the wall that hosts them.
4. Switch to the 3D view and orbit with the mouse.
5. Press Ctrl+K and type a command name to find any tool.

## Editing, cutting and measuring

- Dimensions, tags, level marks and grips can be moved by hand. Tags and level marks have "Back to the
  automatic place" in their menu, dimensions have "Text back on its line"; grips have no reset.
  A project with a dimension edited by hand needs 2.1.1 or newer.
- In 3D, "Section on a face" lays a section plane on the face you click. Pull it or type the offset,
  turn or flip it; the section box turns about the vertical axis. Saved views keep the plane.
- The measure tool works on any visible body in 3D: distance, angle, area, volume, point
  coordinates, radius and diameter. A saved value marked "does not follow elements" stays where it
  was measured when the model changes.
- "Building services in 3D" shows the services in the colours of their systems and the building as
  a pale ghost. Run it again to leave.
- Pipes, ducts and cables follow a device that you move or replace. This does not check for
  clashes, and copies stay unconnected.
- Display units, metric or feet and inches, are kept in the project.

The 3D picture, snapping and measuring are inexact in a model more than about 16 km from the
origin. The program warns about it and moves nothing.

## Undo and history

Every edit is one journaled step. Ctrl+Z and Ctrl+Y undo and redo; Ctrl+Shift+H shows the
history with the author of each change. Data, Compare versions shows what differs between two
versions.

## Documentation views

Plans, sections, elevations and schedules are views of the model. Place them on sheets with a
title block and export sheets to PDF or SVG.

## If something looks wrong

Start the desktop editor with `--safe-graphics`. Report bugs through the issue tracker with the
version, platform and, if you may share it, a minimal file.

More: [AI assistant](ai-assistant.md), [families](families.md),
[full user guide](../USER_GUIDE.md).
