# Changelog

What changed in each release, newest first. Downloads and the notes of every release:
[GitHub releases](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases).

## 2.1.3 (unreleased)

- Ctrl+Z while something is dragged in 3D drops the drag instead of undoing the step before it.
- Hide and isolate category on a column, beam or roof take that kind only, not everything without a category.
- Hiding, isolating and showing elements leaves the 3D camera where it is.
- The right button ends a wall or outline chain drawn in 3D, as on the plan.
- Restoring a saved 3D view from another level no longer moves the home view.
- In 3D a typed rotation angle turns the way the ring is pulled, as a typed distance goes the way of its arrow.
- Hide and isolate work in 3D for columns, beams, ceilings and imported meshes selected on the plan, and for a single curtain panel; saved 3D views keep such elements hidden.
- In 3D a hidden or isolated-away room is no longer picked by a click or a selection box.
- In 3D a mistyped length is said and nothing is written; before, Enter could close the outline as it stood. A typed distance counts with the cursor outside the view, and a dimension box closes with its selection.
- In 3D a typed opening size that does not fit is refused as in plan instead of being cut to the wall, and a refused drag or a move that a hosted railing cannot follow says why.
||||||| d4228a1a2
||||||| 4fe9f8913
- The sun and its shadows now follow true north when the project is turned.
||||||| 4fe9f8913
- The 3D view no longer offers picture width, height and resolution, which no export read.
||||||| 4fe9f8913
- A plan no longer shows the constraint marks of walls it does not show (another storey, hidden, outside the view range or the crop region); a click there could delete the constraint.
- The constraint marks of walls can be switched off per plan view (Visibility/Graphics, "Constraint marks"). On by default; the marks of selected walls stay.
- Walls that run through each other are no longer counted twice: quantities, 3D, plans, sections and IFC export give the shared space to one wall. The layer of higher priority stays, then the higher wall, then the one drawn first, over the height both have. Wall volumes of such projects become smaller. Walls taken out of the joints, leaning walls and stacked wall types are not cut.
- Where three or more walls meet at a point, the piece between them follows the raised or lowered bottom of its wall, and under a lined roof the top of its layer. Net wall volumes at such points change slightly in existing projects, also where no walls cross.
- An opening in the wall that stays is open through the wall it crosses; an opening in the other wall no longer cuts the one that stays.
- **Side areas of walls under a roof get smaller in existing projects.** The side area is now the area of the built wall, under its trimmed top and above a raised bottom, in the summary, the wall schedule, the estimate, the elements for the ERP, the IFC quantities and the answers of the assistant. Before, it was the length times the drawn height, up to several times too much for walls drawn high and trimmed by the roof. An opening is taken out only where it lies inside the wall. Check estimates that price such walls by area. Walls without a trimmed top or raised bottom keep their numbers.
- The wall schedule shows the real height of a trimmed wall, member sizing takes its real weight, and the building height in the building data and in the description is that of the built walls and roofs.
- **The area of walls in the quantities summary of the workbook (xlsx) is now their side area without openings**; before, it was the area they take in plan, about a fifteenth of it for a common wall. A book exported by an earlier version lists these cells as differences when it is imported; nothing in the project changes.
- The volume of a stair counts its landings, stringers and post once in the stair schedule, in the elements for the ERP and in the volumes of a demolition phase; before, they were added twice, which doubled a spiral stair. These volumes get smaller in existing projects. IFC, the quantities by material and the drawings had the right volume.
- IFC: the gross volume of a wall with a trimmed top or raised bottom is that of the built wall. Before, it came from the drawn height, and on gable walls it could be smaller than the net volume.
- **Net volumes of walls with columns change in existing projects, and with joined columns they get larger.** A column joined to a wall was taken out of the wall's volume twice; now it comes off once, joined or not, and only up to the trimmed top of a wall under a roof, in the schedules, the estimate, the workbook, the elements for the ERP and IFC. The figures change with the first recalculation or edit.
- **A wall joined with a beam, a slab or another element keeps its real shape in existing projects.** Its core under a lined roof ended at the lining, and a raised or lowered bottom was ignored, so its 3D body was wrong and its net volume slightly off. The volume now also follows when the slab under the wall gets a slope.
- A schedule on a sheet that names no level now lists the same level in the app and in `ddc`, whichever level is open, and its title says which; component schedules list all levels.
- A colour set on a material now shows in 3D on walls, slabs, ceilings, roofs, stairs, columns, beams and railings, in the shaded styles too, and in glTF export. Ducts and pipes keep their system colour.
- Room separators are no longer drawn in 3D as red bars along floors unless "rooms in 3D" is on.
- Switching "rooms in 3D" now updates the 3D view at once.
- Roofs with the default roofing or membrane finish are a lighter grey in 3D and no longer look black.
- A realistic view at rest now gathers all its samples, in the window and in scripted screenshots: smoother edges and shadows without the fine dot pattern. Before, the swaying of the crowns restarted the picture at every frame; the crowns now sway while something in the view moves and stand still while it rests.
- Moving a grid line takes the beam, brace and truss ends, deck and raft corners and free footings on its crossings along, and railings on a deck edge with them. A move that would leave a member without length or a deck crossing itself is refused as a whole and names the elements.
- Footings, rafts, braces and trusses are in the quantities by material, so their concrete is in the concrete total. Sizing a raft under a slab on grade says that the two overlap.
- The IFC export gives beams and columns the net volume of the model, so concrete shared with a slab is no longer counted twice in their quantities. The bodies are unchanged.
- In a layered wall new reinforcement is placed in the concrete layer, with the cover counted from its faces, and is designed for its thickness. A wall with several separate concrete layers gets no automatic bars and is named. Bars already in a project stay where they are.
- Member sizing answers with the moments, shear forces, axial forces, support reactions and elastic deflections per group, with units and the load case. Deflection of concrete members is not calculated.
- A plan of the assistant names the beams it leaves without a support at an end, and the free railings, shafts and slab holes that stood on a moved grid line and did not follow.
- Member, footing and bar sizing takes the permanent, imposed and snow loads stored on slabs, and line loads on beams and walls, in place of its assumed values; what it cannot carry is named in tonnes. A project without load cases is sized as before; with load cases the own weight of a slab comes from the densities of its layers, as in the frame calculation. A line load on a wall is counted among the loads on walls.
- A deleted element takes its loads with it and undo brings both back; copy, mirrored copy, array and copy to storeys carry the loads, and a split shares them between the parts without changing their sum. Cut and paste carries them too; in another project a load goes to the load case of the same name, else it is named as left out. A placed group copy gets the loads of its group; an update of the group brings added, changed and deleted loads of the edited copy to the others, except to a copy whose loads were changed by hand, and sizing names where copies differ.
- Loads entered on a filter now act in member, footing and bar sizing and in the modal analysis; before, they were left out without a word. Projects with such loads get larger members: sizes from earlier versions must be run again and checked by an engineer. A filter that cannot be resolved or hits nothing stops the calculation and says which load.
- Loads of slabs, walls, beams, columns and braces are shown in the properties of the selection, where they can be added, changed and deleted. Load cases have their own list with totals and the slabs without a load, and a view switch draws the values in plan and 3D.
- A clash jog is applied only when it leaves fewer clashes and runs into nothing new; moving a riser moves the whole column, which stays vertical.
- IFC: duct and pipe fittings carry ports and join the segments through them.
- The assistant's check results count clashes by pair of kinds, list them by cause and page with `offset`; a generated project reports the air flows and service clashes of the built model.
- The assistant refuses a family value that breaks the family's own rule, no longer reads one new element of a plan as another of the same number, and names the drawings of a large project in its answer.
- Texts of several paragraphs in a drawing become notes with the same line breaks.

### AI agents (MCP and `ddc`)

- `ddc mcp stdio` works with no editor window: it serves the whole tool list on a copy of the project, answers the handshake before the project is loaded, saves changes by itself, never over an existing file, and does not save a mass deletion.
- Over MCP without a window an agent can take plan and 3D pictures, export IFC, PDF, XLSX and energy files and save the project.
- `ddc deliver` hands over one project file and the named exports into a result folder, all or nothing, and names the views to look at. A project that fails its own check is not handed over; `ddc check --pictures` draws the same views.
- `ddc guide` explains how an agent connects, builds, looks, checks and hands over; the download carries it as AGENTS.md.
- Refused tool calls show a shape that is accepted. An opening sized in millimetres is answered with the value in metres, a pattern spacing may be a plain length, check results can list errors or warnings only, and a room made without a number gets the next free one.

### Realistic view

- Material pictures now wrap round upright round bodies (columns, pipes, towers, domes, arc walls) by arc and height, and are blended by direction on other curved faces. **Existing projects look different there on purpose:** the stretched stripes and hard seams of the old projection are gone. Flat faces look as before.
- View settings: haze by distance and by height, ripples on water, and optional relief and roughness pictures per material. All are off unless set; old files look as before.

### Families

- A door or sliding part with a joint can be moved to look at it: a slider with limits and a typed value in the family editor and in Properties, a handle in 3D, and Play. It is a preview, with contacts from the last path check marked, until "Set as position" saves it on that one part. While shown moved, the part is drawn over the model: what stands in front of it does not hide it.

### Scripts

- Running a script again with new values now updates the walls, doors, windows, rooms, roofs, family instances, pipes and ducts it made instead of adding them a second time: they keep their ids, locks and notes, new ones are added, and the ones the script no longer makes are listed before they are removed. A wall or door you changed by hand is left as you made it, and a wall carrying your own door or family is not removed. A pipe, duct or device joined to something you drew is left where it is. A script made with an earlier version cannot be rerun over its walls and doors: run it again as a new one and delete the old elements.
- A script can turn any body in any direction, and a turned extrusion can cut: a window in a wall no longer has to be drawn upright.
- Revolved, swept and lofted bodies can cut and be cut, in any direction. A cut that would remove nothing is refused.
- Running an earlier script again can give a different body than before. Tilting a sweep along straight segments now turns its cross-section with it, and turning a sweep that has a leg straight up or down now turns the cross-section too (before, the section stayed facing the x direction).
- A revolve whose axis leaves the plane of its profile by up to 0.2 mm is accepted and the profile is laid through the axis; before it was refused.
- Saved projects do not change when they are opened: bodies are stored as built, scripts are not run again.
- A project holding a tilted loft of three or more sections, a tilted twisted upright sweep, a cut made with a revolved, swept or holed body, or a revolved or swept mass form, cannot be opened by 2.1 and older; all other projects still can.

### Materials and calculation

- The material card takes stiffness, Poisson's ratio and yield strength with their source, and names the values the frame calculation works with, each marked as typical or own. Typical values have to be checked for the real product.
- **The frame calculation can give other results when it is run again:** a Poisson's ratio given without a stiffness was ignored and now sets the shear modulus. Timber with its own stiffness keeps the typical ratio of shear modulus to stiffness of its class; before, it got the formula for isotropic materials, about six times too stiff in shear.
- Changing stiffness or Poisson's ratio in the card drops a shear modulus stored on its own, because it belonged to the old values. Undo brings it back.
- A density that is not set no longer passes silently: the card, the result window, the report and the IFC file say that own weight is not counted.
- **Check older modal results:** before 2.1.1 the modal analysis counted a member material without a density as weightless and did not say so. The mass was too small, so the periods were too short and the base shear as a rule too low: such results were too favourable. Set the density and run the analysis again.
- Aluminium now has a typical density of 2700 kg/m³, marked as typical like the one of steel or concrete; the card asks to confirm it. Weights and masses of projects with aluminium change where the material has no entry of its own in the project. A density you entered, or left empty in an existing material, stays as it is.
- A stored result is never recalculated by itself. When the material values are different now, or the result was stored without them, the window, the report and the IFC file say so.

### Structural sizing: floors find their supports

- A long wall under several floors carried only the floor its middle stood under, and the load of the others was lost or went elsewhere. Every floor now counts the wall along its length. Run the sizing commands again.
- A floor over a lowest storey without columns or walls was taken as lying on the ground, and its load was silently left out. It is now named. A floor on the terrain or on a foundation slab is reported as resting on the ground.
- `brace_frame` names a floor or roof that finds no support.

### Sheet files from the command line

- PDF and SVG carry open markups and DWG carries the schedules in the document language, as from the window; content a sheet leaves unresolved now exits 1, an empty table is only a warning.

### Importing IFC files

- An IFC import that does not fit into free memory is refused before it starts, with the amount it needs and the amount that is free; one that runs low on the way stops. The project stays as it was. This covers opening, importing into a project, links, re-imports, the command line and the assistant.

### STEP exchange of families

- A family's extrusions and revolutions leave STEP export with true circles and arcs, and its round holes, countersinks and straight pockets as analytic faces. A body that cannot be written exactly is written from facets, and `ddc family-export` says which and why.
- STEP and glTF export of a family now cut its voids out of the bodies; before, they wrote the bodies whole.
- A component imported from a STEP assembly places every part where the assembly puts it, each use of a part once.

### Building services

- A radiator or other piece along a wall now stands where its pipes can rise to the mains past doors and windows; a room where none can is named in the reply.
- The reply of the services layout tells the site connections before its long lists.
- Where a main from an air unit finds no way for all its grilles or diffusers, a square section is tried as well; air that still does not arrive is named in the reply by room, with the volume and the reason.

- Files written by the command line for other 3D programs (OBJ, STL, STEP, DXF, 3MF, GLB) now hold every body of the 3D view: footings and other foundations, braces, trusses, stairs, railings, ramps, roof edges, panel systems, shells, terrain, components with the doors and windows built from them, and pipe fittings. What a file still leaves out (leaves and panes of plain openings, reinforcement) is named when it is written.
- The picture drawn by the command line shows the whole project: slabs, roofs, stairs, structure and everything else on all levels. Before, it showed only walls and their openings on one level. While a large building is being drawn, the command says which floor it is at.
- A tall building with many columns and beams is built in 3D and in the picture of the command line much faster: they are worked out once for the whole building, not again for each column and beam.
- An IFC export and a save into the original IFC file name every wall, slab, roof, column, beam and curtain wall that stands whole in the file although a void form or a joined element cuts it in the project. Before, the cut was left out without a word. The assistant's IFC export passes on everything the file lacks too.
- Mass forms are written to IFC with their body and name, as marked proxy elements. Opening such a file here makes them mass forms again; proxies of other programs are read as before. Conceptual masses carry no quantities. A mass that another element cuts, or that another program moved or reshaped, comes back as a plain body, and a note says so; opened again without the cut, it is one mass form, not two elements.
- An IFC export names every element it leaves out, also when it is started from the command line or for publishing. Before, only the save window listed them.
- A leaning or tapering wall leans in exported 3D files and in sections and elevations, with its doors and windows. Before, it was written and drawn upright.
- The volume of a room under a sloping, dormer or curved roof now ends at the underside of the roof; before, it was the floor area times the room height and went through the roof. Such volumes become smaller in schedules, reports and exports, and everything counted from them, such as the ventilation air of a room, changes with them; in IFC the space has the same body and the same volume. The floor area stays the full area. An existing project shows the new volumes as soon as it is opened.
- The wall area of a room under a roof in the finishes schedule now ends at the underside of the roof; before, it was the perimeter times the room height. Such areas become smaller, also in existing projects.
### Known limits
- Where two roofs overlap and are not joined, the lower one ends the room, even where it runs on inside the house.
- Importing a file again no longer slows down with the square of the number of elements.
- A flat or vaulted roof, a roof with openings or dormers, a joined roof and a roof with skylights now come back as such from our own IFC file.
- When the roof body in an IFC file differs from the roof our properties state, the body is kept and the import says so.
- A vaulted roof, or one with skylights or openings, in a file written by 2.1.x now comes in as an editable mesh with a warning: such files do not state these parts.
- A roof join you removed by hand stays removed when the file is imported again; one removed before 2.1.3 may come back once.
- A wall that follows a roof still follows it after our own IFC file is imported, and a wall released from its roof by hand stays released. Files from other programs and from earlier versions keep fixed wall tops, as before.
- A wall deleted in the project together with its windows, doors or other parts no longer comes up as a conflict when the same IFC file is imported again.
- The same holds for a slab deleted together with the components on it: they stay deleted, and none is left without its slab. A component that the file moves to a wall or slab deleted in the project stays where it is, and the import says so.
- After an IFC file was read again, an element deleted in the project could come back, and undo followed by another import could make a second copy of it. A new element of the file could also be mistaken for the deleted one and take its values or be removed. Each now stays what it is, also when another project is read again through a bridge.
- An element drawn in a later step than the deletion of an imported one could take the changes the file made to the deleted one at the next import. It no longer does.
- A new element of an IFC file could get another GlobalId when the project was exported, if an element had been deleted before. It now keeps its own.
- An imported element that was deleted and brought back by merging another copy of the project could lose its link to the IFC file and get another GlobalId. It now stays the element of the file.
- Undoing a repeated import of an IFC file could make the project, site, building and levels lose their link to the file and get other GlobalIds in the next export. They now keep them.
- Undoing the import of an IFC file left its zones in the project, and undoing a repeated import kept the changed name and rooms of a zone. Both are now taken back.
- Undoing the import of an IFC file also left its stairs, railings, ramps, footings and braces in the project, so another import of the file made a second one of each. Undo now takes them back. What an older version left behind stays until you delete it.
- Undoing a repeated import of an IFC file left the window or door part the changed file had given to an older opening. Undo now takes it off again.
- Undoing a repeated import of an IFC file now also brings back the content of the file kept for the next export, the floor edge a railing was put on and the layer functions of wall types.
- Importing an IFC file again whose wall or floor type had changed made one more copy of that type each time ("Wall (2)", "Wall (3)" and so on). The copy made first is now used again.
- Importing an IFC file again removed the properties added here to its railings and moved those railings to the current phase. Both are now kept, also when a railing is put on a floor edge or taken off it.
- A railing put on a floor edge lost that edge when its IFC file was imported again. It now stays on it and goes with the floor, unless the file itself moved the railing off that edge; a warning then names it.
- Taking the file's version of a deleted window or door could put it on a new wall, if that wall had got the number of the old one. It now waits for its own wall.
- In projects from 2.1.2 or earlier where a new element took the number of a deleted imported one, not every mix-up can be told apart afterwards: an imported element edited there may no longer follow its IFC file, the next import can still change a grid, zone, room separator, system or mesh that was drawn there, and rolling back an old AI step that deleted a mesh or grid brings it back without its link to the file.
- In a section, a cut column, beam, roof, stair, solid or imported body hides what stands behind it. Before, lines behind it were drawn across its cut face.
## 2.1.2 (2026-12-25)

**Straight walls under pitched roofs are trimmed to the roof; exceptions are listed below.** In an existing project the thin spikes are gone without any edit. A wall gets a new top when it or its roof is edited, for example when you move the wall or change the slope or overhang of the roof, or when a new wall joins it at a corner; one undo takes it back. A top you set by hand stays, and one attached by hand still follows its roof.

- Straight walls under a pitched roof no longer shoot up in thin spikes through the roof at their ends and around windows.
- Straight walls that meet at a corner under a pitched roof follow it to the outer edge of the corner.
- A straight wall thicker than the pitched roof above it no longer comes out of the roof on its low face.
- A thick wall under a pitched roof now ends below the roof surface at its outer face too, so its top can be lower than in 2.1.1. This happens at ordinary roof angles too, when the wall is thick and the roof is thin (measured: 116 mm for a 0.5 m wall under a 0.10 m roof at 45 degrees), and it can be more on steeper roofs. A window or door whose head is within that strip is reported as "opening above wall top", and the model cannot be published to the ERP until you lower the opening or raise the roof. A project from 2.1.1 is affected only after the wall or its roof is edited or a new wall joins it at a corner.
- The free end of a straight inner wall that runs out from under a pitched roof now follows the roof instead of standing above it. The top of a straight wall that runs out past the eave in line with a gable wall comes down to the height of the roof edge too, unless most of that line lies outside the roof, other walls go on from its end or another building stands beside it; in an existing project, change the roof's "Offset from level" a little and set it back by hand (not with Undo) to bring such walls to it. Any other wall near the edge of the roof keeps its height past it. Where a door, window or opening in the part outside the roof would no longer fit, that part keeps its height.
- A straight wall that touches the edge of a pitched roof from outside is trimmed by it when the wall or the roof is drawn or edited, if the other walls of its house stand under that roof. A facade behind a lower annex, a fire wall, parapets and a top released by hand stay. With a door, window or opening that would no longer fit, the whole wall keeps its height.
- A parapet higher than a flat roof keeps its height when the roof is drawn to its axis. In an existing project, change the roof's "Offset from level" a little and set it back by hand (not with Undo), and such walls get their height back.
- Copings and rainwater pipes no longer float above a pitched roof whose walls it trims.
- Moving a wall under a finished roof trims the walls that follow it again; before, a gable wall kept the old place of its peak and stood out of the roof.
- The model check names a straight wall that rises above the roof it is attached to.
- A wall under a pitched roof keeps the slope of its top in the corners when the project is exported to IFC and read back.
- Calls of the assistant and of connected AI programs are faster on a level with many walls.
- On a computer without a graphics card, the live view draws edges of repeated parts smaller than two pixels on screen with fewer lines.
- On the start screen the update cards are only as tall as their content; before, the row of buttons stretched down the rest of the window. In the update dialog the warning text now stands beside its icon, not over it.

### Known limits

- In rare cases the exact cut of a wall under a roof fails, and a part of the wall can still show above the roof.
- The section box does not cut the model in the browser edition yet. The desktop app is affected only where it has to draw with software OpenGL (for example a virtual machine without Vulkan or DirectX 12).
- A wall that passes under a plain opening in a roof can still stand up through it.
- Publishing a storey takes longer when its walls are cut by a roof. Measured against 2.1.1 on GitHub runners, medians of six: a storey of 10 test houses 1.2 s → 1.5 s on Windows and 0.29 s → 0.46 s on Ubuntu; 40 houses 2.4 s → 3.7 s and 0.53 s → 1.20 s. Without cut walls the time is unchanged.

- Several IFC or IFCZIP files read at the same moment no longer stop each other or mix, in rare cases; the same holds for temporary copies while projects are saved, published to the ERP or opened by `ddc ai`, and the last ones are now removed.
## 2.1.1 (2026-12-24)

**Please check members, foundations and reinforcement that were sized with 2.0.7, 2.0.8 or 2.1.0.** Sections and footings could come out too small, and reinforcement too weak. This concerns timber beams and columns, steel beams without a slab on them, inner columns under beams that run over supports and their footings, round concrete columns, pads, strip and combined footings, pile caps, rafts, and the stirrups and top bars of concrete beams. The update changes no size and no bar that is already in a project. To redo them, delete the old foundations and reinforcement, then run member sizing, foundation sizing and reinforcement again: columns and walls that have a foundation, and elements that have bars, are skipped. Have the result checked by an engineer.

### Structure: modal analysis and frame loads

- Correction to 2.1.0 (and preview 1.5.0-preview.11): modal analysis left the own weight of slabs out of the mass, so periods were too short and base shear too small. The own weight of all slab layers and the permanent load cases are now counted, each once. Modal results made before are marked as out of date in the window, the report, the IFC file and the assistant's answers: run the analysis again and have the result checked by an engineer.
- Variable loads and walls are not in the mass. Every result says so and gives the tonnes of slabs and loads that do not rest on the frame.
- The weight of a layered slab is the sum of its layers. Before, the density of the thickest layer was used for the whole thickness, also in the static part of the modal analysis.
- A slab without edge beams now rests on the columns under it, each with the area nearest to it. The same holds for the part of a slab beside an edge beam that is too short. Before, such loads were lost in the frame calculation without a warning, or only with a line in the list of warnings. The frame does not calculate the slab itself, nor punching. No released version had a place to enter load cases, so projects made with the app hold no static results to run again.
- A slab with a full edge beam or wall still goes to that edge, even when other columns stand under it. Those columns get too little load, so the result is marked as one to check and names the slab.
- A slab or load that finds no support marks the result as one to check, with the tonnes that are missing. Materials without a density are named with the result.

### Structural sizing: sizes grow when it runs again

- Floor loads were shared among beams, columns and walls on a coarse grid, and a piece as near to two of them went to one of them: on regular column grids of 5 to 9 m a single column could get clearly too little or too much load (2.0.7 to 2.1.0). Delete footings and bars sized with those versions first, then run the three commands again.
- A column at a slab corner that points to +x and +y, on the corner or just outside it, could be left out of the slab load: it, its footing and its bars came out for its own weight only, and its neighbours too large. All sides now count the same. Delete those footings and bars first, then run `size_members`, `size_foundations` and `reinforce_members` again on models sized with 2.1.0 or older.
- `size_members` and `size_foundations` now give larger sections and deeper footings than before for the same model: each member carries the weight of the section it gets, timber is taken more cautiously, a steel beam without a slab on it is checked for lateral buckling, pads, combined footings (along and across) and pile caps are deepened until a simple shear and punching check passes, and a round concrete column gets the steel of its round area. A footing that would pass 2.5 m is refused with the reason. Nothing that is already placed changes by itself.
- `size_foundations` says how many columns and walls it skipped because they have foundations, and the card warns when something is too small for its load.
- A floor or roof that finds no support is named with its load, and what stands under it is marked to be checked.
- `reinforce_members` says how many elements it skipped because they already have bars, and warns of beams too small for their load.
- This is preliminary sizing, not a structural check. Deflection and punching of slabs, creep of timber, fire, stability against wind and moments at edge and corner columns are not checked; flat slabs on columns are warned about.

### Walls

- A layered wall with a partition ending flush with its free end, or flush with the inner face of a corner, disappeared from 3D and the plan; quantities and IFC still had it, uncut.

### First start and interface
- The first start asks how you want to work: with AI, BIM by hand, simple 3D or 2D drafting. You can switch at any time, and "My setup" brings back your own panels and mouse.
- **The mouse works differently now**, also on existing profiles: the left button selects, the middle one pans, Shift with it orbits. Without a middle button, hold Space and drag. A card says so once; a game scheme and the old one are in the settings. After the update the standard scheme is on, and the left button no longer moves a sheet; to go back, choose Mouse navigation, Old: left button orbits, in the settings.
- A double click on a ribbon tab folds the ribbon to the tab names; another double click opens it again.
- The project browser and properties dock left, right, bottom or afloat. The selection bar can be pinned to the top or bottom edge or slimmed to its actions.
- On a window narrower than 1500 points a new profile starts with the project browser as a rail that opens over the drawing, narrower Properties and lower title and option rows. Saved settings keep their layout; reset the panels or pick a work style to get the new one.
- A long label in Properties gets a row of its own, with the field below.
- The icon styles Solid and Lines now draw Check model, Assembly sheet, Export gbXML, Export IDF, ERP check and Reset mode layout; these six still showed the older two-colour icons.

### Editing
- Pulling the end of a wall at a corner takes the joined wall along, in plan, in 3D and for the assistant. A wall that must stay, because it is pinned, may not join there or would cut an opening, is named and the corner stays open.
- Dimensions, tags, level marks and grips are edited by hand, along the direction held, with keys and a menu: tags can be aligned and their leaders straightened, dimension points added or removed.
- The Level window also takes the floor height; the levels above move by the same amount.
- Editing the outline from the selection bar now works for ceilings, roofs and shafts, not only floors.
- An axis added while the 3D view hides axes says where to switch them on.
- In the browser, the 3D view goes on being built while the mouse does not move.

### 3D section
- Click a face to lay a section plane on it, then pull it or type the offset, turn it by the handle or by an angle, or flip it. The section box can also be turned about the vertical axis. Every change of the cut is one undo step.
- A cut is filled in the colours of the materials, with its outline, the lines between wall layers and the material hatch. Small gaps are closed; elements that cannot be filled are counted and can be selected.
- Saved views and BCF issues keep the plane and the turn. Older versions show only the box.
- Picking, box selection, snaps, point clouds, drawings of saved views and AI pictures follow the cut.

### Measuring
- Any visible body is measured in 3D: distance and slope between snapped points, gap and angle between flat faces, area, volume, point coordinates, radius and diameter. When something cannot be measured, the program says why.
- Snaps in 3D no longer take points hidden behind a face or on hidden and see-through categories. Plan and section measure from the object snaps.
- Saved measurements are listed, picked, deleted and copied, also as a table. One that cannot follow its elements is marked "does not follow elements".
- Area and volume are shown in the project units.

### Building services and electrical
- A button shows the building services in 3D in the colours of their systems, with the building as a pale ghost, one storey at a time.
- Replacing or resizing a device or fitting, or editing its family, now takes the joined pipes, ducts and cables along, as moving does. A valve or pump turned end for end keeps each pipe on its side. When the assistant revises a generated project, a run you drew by hand to a generated device does not follow that device, as in 2.1.0: check such connections after a revision.
- A unit with two connectors in line cuts the run it is put on. A standing unit takes only a run near the height of its connectors, and the status line names the run that was cut. A pump, fan or check valve follows the flow of the system, or asks you to check it.
- Replacing a type on many devices is one step with progress and Cancel.
- Following does not check for clashes, and copies stay unconnected.
- A plan of the assistant goes through where a run cannot follow one of its steps, and names the runs left open; an Apply that would leave a run too large for its connector fails and is rolled back.
- A move by the assistant that a connected duct or pipe cannot follow is now proposed with a warning that names the open run, instead of being refused; a move by hand is still refused.
- A clash fix that moves a run around an obstacle (a jog) is now refused, with the reason, when the new route cannot be built. The checks report a route already saved in that state, and `ddc info --verify` can answer "unbuildable" for such a file and exit with a failing code.
- Generated and planned circuits are sized for the circuits that share their tray or conduit, or run close beside them, by the program's own thermal model: each circuit at its breaker rating, its neighbours at their design current (grouping factors held by a project count the circuits instead). **Cable sizes of regenerated buildings can grow** where many circuits leave a board in one tray. Cables you chose stay, and the finding names the size that would hold, or says that none does. An electrical engineer has to confirm the results.
- In generated schools some lighting and socket cables are now larger, because circuits that share a run warm each other. Saved projects keep their cables; a school generated by an earlier version may now be reported as having circuits whose cable does not hold the breaker beside the others.

### Clashes and linked models
- The clash check covers braces, footings, stairs, railings, roofs, ceilings and family elements, and tests walls, beams and columns by their shape. The window shows progress and can be cancelled. By default it checks runs, walls, slabs, columns and beams; other kinds are chosen by hand.
- Linked models bring every element kind, including runs, fittings, families, stairs, railings and ramps; a plan shows what its cut plane goes through. The list gives the clashes by kind of linked element.
- Because more is checked, clash counts of an existing project can change.

### Drawings, sheets and units
- A view larger than its paper is drawn in parts with match lines, neighbouring sections stand level, a section line may jog, cut parts are drawn joined as they meet, and family windows and doors appear on elevations at the detail level of the view.
- Sheets of an existing project can look different when a set is made again: in sections, room names keep off the stairs, and a sheet of sections and elevations that was less than half filled can take a larger scale, such as 1:50 instead of 1:100, when you did not set the scale.
- Making a set of drawings stops on Cancel also in the middle of one large view, and its card counts the views done. Planning a set is faster.
- Sheets of a drawing set now follow edits made on other storeys.
- The project keeps its display units, metric or feet and inches, and the editor, sheets, DWG and the command line follow them. A US sheet standard with ANSI and ARCH papers is in the sheet dialogs.
- **Angles given in radians are applied as given.** An angle given in radians by a script, a connected agent or the assistant could be applied 57.3 times too large, or was refused, as with roof slopes in scripts; small twists of swept bodies, below about 12.5 degrees, were 57.3 times too large. Elements already placed this way are not changed, so please check their rotation. Family parameters in feet or inches whose default names no unit now keep their size too.
- **Number fields read numbers the way the interface language writes them.** In German, Italian, Spanish, Dutch and other languages that write 1.234,5, a typed 1.200 mm could be stored as 1.2 mm and 1,125 as 1125; it is now 1200 and 1.125. Values saved earlier are not altered, so please check sizes typed this way. The command line, expressions, family values, filters and imported workbooks read numbers as before: there 1.200 still means 1.2.
- XLSX export can be limited to roofs, stairs and grids as well.
- Files that already exist are kept when the assistant delivers documents: the new file gets a free name, unless you tick Replace.

### Families
- Sweeps along arcs, splines and helices, including real screw threads and coils; chosen edges rounded or chamfered; lofts along a guide; thin-walled lofts, revolved shapes and meshes.
- Names can be written in any script. Parts keep their own colours in 3D, glTF and IFC, and connectors are shown in 3D and travel as IFC ports.
- A family is checked for every type and switch, and the answer names where a parameter range breaks. The check is limited by the work of building the family, not by a half-second clock, shows how far it is and can be cancelled.
- Cancelling while a feature-built family was drawn could leave it half built in later views until restart; a stopped step is no longer kept.
- Small volumes are written in L or cm³ instead of showing zero.
- Volumes and facets of bent `round` sweeps are computed on the exact path, so figures can differ slightly from 2.1.0.
- A family exported as STEP or glTF now contains its holes and cuts; export files made earlier again. Where they cannot be cut, the export says so and writes no file.

### Realistic view and pictures
- Glass looks the same from any side of crossing panes (from the Balanced quality up), the sun casts finer shadows near the camera, and glow and mirrors stay while the view moves, as far as the quality level allows.
- Edges of the model can be switched on, off or left to the view style.
- Built-in textures such as brick, tile and stone take their relief from their own joints and laps, and follow the slope of a pitched face.
- The 3D view can be saved as a .glb for rendering programs, with materials, camera and sun, also with repeated parts as instances. Linked models and clash colours are not in the file, and the section box is not applied.

### Structure tools of the assistant
- A wind load you give sizes braces, outer columns and pads, and uplift lifts light roofs. No wind map or shape factor is built in; with no wind given, none is assumed and the answer says so.
- Strip footings get a bottom mesh, pile caps a bottom mesh sized for the ties to all piles, and piles a round cage when you give their steel share. The results stay preliminary and an engineer has to check them.

### AI assistant and connection
- The AI settings have a **Check connection** button, and `ddc mcp check` does the same on the command line: it says what is wrong and what to do.
- `ddc mcp stdio` is the bridge for clients that start a program. It answers the handshake while the editor is closed and follows a renewed token.
- A call the editor window does not take is answered after 10 seconds with the reason, and a port that cannot be bound can be changed in the settings.
- A heavy call of the assistant, such as connecting many steel members, runs to its end again, as in 2.1.0, and Cancel during a call always takes back what that call put into the draft.
- With the compact tool list (`--compact` or `?tools=compact`) connected AI programs can send up to 50 independent calls in one request. Connected AI programs can also write the sheets as PDF and an .xlsx without replacing files, set the display units, and offer to save the project; saving waits for your click.
- Queries on large imported models filter by the properties of the file and by IFC GlobalId, and can show and colour what they find.
- A long answer of a tool is shortened so that it stays readable for the AI.
- Pictures of the model go to the assistant or to a connected program only after your saved consent.
- A re-import started by the AI does not delete by itself: for IFC, what the file no longer has is offered as a separate deletion; for other formats it stays and you remove it yourself in Origin. That deletion is treated like any other deletion of the assistant: under "Just do it" a small one applies without a click, and the AI cannot allow a mass change.
- `ddc tool serve` keeps an existing output file unless `--force` is given and no longer loses queued work; `ddc ai` refuses an existing output file.

### IFC and quantities
- Weights and masses of IFC files written in grams or tonnes are read in kilograms and written back in the file's unit. Import such a file again to correct the values; until then their weights are not written back. The export and the source panel say when weights may be in the file's unit.
- A new IFC export declares the kilogram as its mass unit and links ceilings to their rooms.
- Scaled, cut, split or merged imported meshes no longer keep the file's quantities, which no longer fit.

### Large models
- After a wall change only the changed walls of a plan are rebuilt, a plain sheet is composed again only when something it shows changed, and renaming a level no longer rebuilds bodies.
- Picking and hovering on large bodies use a search tree built in the background.
- The desktop program writes the meshes of an IFC file to disk while it reads it.

### Building generator
- A brief with a terrain gets it as ground in the model.
- Generating a building from an older brief again can move sprinkler heads, risers and pipes, and change their number; where a stair breaks off on the way down, the number of stairs can change too. A saved model stays as it is until it is generated again.
- Sprinkler risers keep clear of the slab edge, and a room whose outline or columns leave a spot without a head gets a denser grid.
- Where one main under the ground slab cannot serve every riser, hot water, cold water and drains get several, each with its own inlet or outlet. Risers left without a main are counted in the findings.
- A stair counts as an exit only when its flights go on without a break to the exit storey.

### Projects and older versions
- A project that holds a dimension edited by hand asks for 2.1.1 or newer: 2.1.0 says it is from a newer version and leaves it unchanged. The first opening keeps a copy of the old file next to it (.bak).
- A project with sheets on the US title block or on ARCH paper opens in 2.1.0 and older, but those versions cannot draw, print or edit those sheets.
- Files saved by 2.1.1 carry a new content checksum: `ddc info --verify` of 2.1.0 and older reports "no checksum" for them.
- A project of an older release that holds an infinite number opens again, with a warning that names the element.

### Known limits
- A model more than about 16 km from the origin gets a warning. 3D positions are rounded there, so the picture may shake and 3D snapping, measuring and the glTF export are inexact. **Nothing is moved and the 3D precision is not fixed yet.** Stored coordinates and the IFC export are unchanged.
- In stepped-back buildings (ziggurat form) the longest escape route of a generated plan can be longer than in 2.1.0. Check the escape routes of such plans.
- On computers without a graphics card, showing the edges of the model is still slow, though faster than in 2.1.0.
- On computers without a graphics card, for example virtual machines or remote desktop, the 3D view may pause at the first section cut and when shadows are switched on: for a few seconds in the plain style, for up to about 20 seconds in the realistic style.
- On Windows, the first picture in the realistic style can take noticeably longer than in 2.1.0; after that, section cuts and shadows work without a pause on a computer with a graphics card.
- Walls that reach the eaves of a pitched roof or go higher can show spikes above the roof at the corners in 3D.
- Building services, cable sizes, structure and sprinklers from the program or the assistant are preliminary and need a qualified engineer.

## 2.1.0 (2026-12-23)

### Site and surroundings
- The Site window offers 619 coordinate systems, found by name, code or zone, with the national shift and height grids of many countries. A grid is downloaded once when it is needed, and its source is credited in the window and in exports.
- Show on map: type an address or coordinates in the Site window, and the ground heights, a picture of the ground and the neighbouring buildings and roads are loaded into the model. The data comes from OpenStreetMap and open elevation tiles, only when you press the button; heights, buildings and roads are kept on your computer and can be used again offline, the picture of the ground is not. The sources are named in plan and 3D views, on sheets and in the exported files.
- The address search and the map picture can be turned off in the settings, or taken from another service.
- Neighbouring buildings and terrain can also be read from GeoJSON, CityJSON and GeoTIFF files.
- The Site window measures the distance to the nearest neighbour and the sunlit hours of a point on a chosen day, with the shadows of the neighbours. The assistant reads the same figures.

### Families and parts
- STEP, glTF and OBJ files of single parts load into the library as a family, with a progress bar and Cancel. The STEP reader now takes sphere, torus and cone faces.
- One type of a family can be saved as GLB or STEP, from the library card, the chat or the command line (`ddc family-export`).
- Bodies of a family can be united, subtracted and intersected into one, and lettering can be engraved.
- Shape history: a fillet whose radius changes along the edges, and an edge number for faces that meet along several edges. Features of very small and very large bodies use a tolerance that fits their size.

### Checking, issues and versions
- IDS: requirements can be made and changed in the Checks tab and saved as an .ids file. Results can be filtered, coloured in the model, saved as an HTML, XLSX or PDF report and turned into issues. The reader is checked against the official buildingSMART test cases.
- Markups: cloud, arrow, text, freehand, dimension check and stamp are drawn on sheets, plans, sections and in 3D. They belong to an issue, travel with BCF and print on a PDF layer of their own.
- Versions: a version can carry a name and a message, and a new project can branch off it. A comparison shows changed quantities and costs, draws the differences in 3D and saves a report as XLSX or PDF.

### Structure and energy
- The assistant says in its answers about structural runs and heating loads whether an engineer has checked the result.
- Run modal analysis: natural periods, shares of the mass in motion and moving mode shapes of the frame in 3D. The masses come from the members and the permanent load cases; the own weight of slabs was missing (corrected in 2.1.1). **A qualified engineer has to check the result.**
- An engineer can mark structural runs and heating loads as checked, with a name. The mark falls when the result changes, and it stands in reports and IFC.
- The energy model can be saved as gbXML and EnergyPlus IDF. Values the model does not have, such as the U-value of a window, are not guessed: the program lists what to enter, and the IDF file is not written until it is there.

### Values of standards
- Cable currents are now calculated by the program's own thermal model, so breaker and voltage drop checks work without entering tables; own values stay optional.
- Results may differ from 2.0.8: the project keeps its cables and shows the calculated size beside them. An electrical engineer must confirm the values.
- Projects whose cables follow PUE now show lower currents at 30 °C: about 6 % lower in air and 16 % lower in the ground, because the conductor limit of 65 °C of these tables is respected. Cables already chosen stay as they are; the program shows where a thicker one is needed.
- Water pipes, waste pipes, light levels, occupant numbers, exits and sprinklers of generated buildings are now sized from openly published sources, so their figures may differ from 2.0.8. They are general recommendations and no proof of compliance with a standard.
- Checks of occupants, escape routes and fresh air use new general values where a country pack has none of its own, so existing projects can get other findings. An office now counts 10 m² per person instead of 13.9. Three values are slightly less strict: homes 20 m² and storage 30 m² per person, and 50 instead of 49 people for a single exit. Spain now uses the values of DB-SI, except for the single exit and the stair width per person.
- When a building with wings (L, U or courtyard) made by an earlier version is generated again, its stairs can move to another wing, because each wing now gets its own stair.

### Quantities
- Columns and beams are priced by weight, length or piece, and masses, solids and freeform bodies count in the quantities. IFC carries the weight of columns and beams.
- Dimensions of several US W shapes were wrong and are corrected, and heavy W14, W33 and W36 shapes are added. **Weights and drawings of existing projects with these shapes can change.**

### Drawings and documents
- An assembly sheet for any chosen elements is made with one command: plan, two elevations, a section, an isometric view, dimensions and a parts list.
- Saved 3D views can be placed on sheets as line drawings.
- Drawing sets get a legend of hatches and lines, and sheet numbers in the US discipline style as an option. A schedule that grows keeps clear of the others. **Refreshed drawing sets of existing projects can change.**
- Documents can be saved as OpenDocument text (.odt), a drawing register is made from the sheets, and packs of titles and texts fill a document in several languages.
- Text in PDF files and sheet pictures is shaped properly for Arabic, Bengali, Devanagari, Hebrew and Thai, with ligatures and in the right order; copied text keeps its letters. Table columns have one alignment each.

### AI generation
- The assistant plans the services of a whole building in one step: terminals by room use and load, plant, risers, and routed and sized systems. Sizing is preliminary, and a services engineer has to check it. With the US norm pack or the en-US locale this is off by default. In a very large model the layout ends within the time of one call, keeps what is laid and names the systems left; the next call goes on with them.
- The assistant places an attached picture (PNG or JPG) or a scanned PDF page under the plan at a known scale.
- Floor plans can be made from a list of rooms with sizes.
- Furniture and devices are placed by what is around them: against a wall, facing a door, around a table, in rows. Two things in one place are refused, and the answer names the free spot.
- What the AI builds is checked for elements without thickness, openings outside their wall, storeys at one height and walls on top of each other, and the AI gets the errors back to repair them. It stops when repairs bring nothing new.
- Other AI programs can connect with a short list of ten tools (`/mcp?tools=core`) and read the edit journal.
- A benchmark with 50 building tasks and its scoring is in the repository (`bench/t2b`). It was run on recorded answers only, not on a live model.

### IFC
- Import builds each distinct component body once, on all processor cores that are free.
- The progress shows the geometry stage with its count, and the import can be stopped during it.
- A file imported again gives the same slab and roof outlines and the same export.
- Families are written as exact extrusions, revolutions and swept bodies where they have such a form. The rest stays faceted.
- Import keeps the class, type and material of elements that have only a body, and IFC4X3 roads, bridges, railways and marine facilities with their parts.
- Export reads rooms and openings once per storey and wall flags once per file, not once per element.

### Realistic 3D view
- Exposure, white balance, tone curve, sun, haze, lens and shadows can be set for each view and are saved with it.
- Bars, pipes and studs inside a solid no longer show through from afar.
- A still shaded view casts the sun's shadow on the ground, also on computers without a graphics card.

### Interface
- The ribbon starts with the Solid icon style, drawn with volume. An icon style chosen earlier stays, and Lines and Classic are in the settings.
- Setting names of the realistic view that wrap to two lines stand level with their fields.
- Building axes no longer show in 3D unless Grids is switched on.
- A fourth density, Touch, with larger rows and icons. F1 opens the help of the field, tool or panel under the pointer, and a short tour shows the screen to new users.
- The project browser stays whole on laptop screens 1366 pixels wide.

### ERP link
- Work status, cost and dates of elements from a linked OpenConstructionERP colour the model, with a slider over the dates. This needs an ERP version that sends the status.
- A package carries quantities by classification code when the linked ERP accepts them. Other ERP versions get the package without them, and the message after sending says so. A package made while the ERP cannot be reached waits and goes first the next time.

### Browser
- The AI panel, which works only in the desktop program, now links to it and to the pages where AI keys are made.
- Clicking an element of another storey in 3D selects it and makes its storey active.
- For your own web pages, the browser package brings a read-only share link that carries the model itself, and opening an IFC file inside the browser; nothing is uploaded.

### For developers
- A Python package in the folder `python/` gives scripts and notebooks the same commands as the assistant; `ddc tool serve` runs them without a window. It is installed from the repository.
- `ddc replay` applies the edit journal of one project to another.

### Drawings
- Families cut by a plan or section show their parts filled and hatched by material.
- Schedules on sheets keep one row per element, print their totals as a footer and sort numbers in their natural order.

### Checking
- IDS reports in PDF keep every line inside the margins, and issues made from results are written in the program's language.

### Known limits
- The response to earthquakes is calculated only when the project states the spectrum values. Values of the countries' norms are not included.
- Loading the surroundings needs an internet connection and depends on public services, which can be slow or refuse a request. Heights and buildings are as good as the open data at the place.
- IFC export: wall volumes and areas are computed from the model again and can differ from those of an imported file.

## 2.0.8 (2026-12-20)

### Models and quantities
- Doors and windows in curved walls stand in their holes, and the opening volume of a curved wall is now exactly the hole that is cut. **Saved projects with curved walls may show opening volumes up to about 5 % different.**
- Cuts with many holes in a family stay fast (a test builds a family with 200 voids within a time budget).
- A family in a door or window is drawn alone in the 3D view, and the opening is picked through it.
- Families made only of bodies can be edited in place and exploded.
- Opening a command window no longer writes to the project; only its button does.
- Norm packs are parsed once, and plan badges are read once per change.
- A family cuts its host wall, floor or roof with a void that names the host: round and arched door and window holes are cut as drawn, also in IFC export.

### Large models
- The first edit after opening a large file is complete at once, background builds need less memory, and the first plan shows before the index is built.

### 3D view
- Realistic view: finished reveals on curved walls, wood grain the right way round.

### Drawings and documents
- Drawing import keeps more solids with their names, layers and colours, and its pictures. Reference drawings can be shown on sheets and in print, with one switch per drawing.
- What a view draws is bounded by its sheet, not by the model's extent: a model kilometres wide no longer slows a drawing set.
- Sheets of a set take the paper their content needs and use it up to 5 mm from the title block; a split table keeps at least two rows on each part. **Refreshed drawing sets of existing projects can change.**
- Construction details are drafted like detail sheets: hatch symbols per material class, level marks outside the wall, break lines on the real outlines.
- Drawings follow the graphic standard of the project's country: line weights, line types and dimension terminators. **Refreshed drawing sets of existing projects can change.**
- Text documents are saved in the background with progress and a stop button; their pictures keep plans at a readable scale, and right-to-left Word files keep dates and page numbers in order.

### AI generation
- Frame braces that pass a beam are split on it, each piece with its own gusset.
- Families: what was built is measured and reported; lofts of different outlines and joined outlines close; parts can carry lettering. Checked on a set of 43 everyday products.
- Families: the AI states what the request measures and the build checks it; every miss is named for repair. On the family bench, fidelity rose from 46.9 % to 96.7 %.
- Families can loft between outlines of any kind, revolve about any axis, and form thin sheets (thick, side, cap, open outlines); large round meshes shade smoothly.
- A manual workflow runs the family bench against a real model (needs a key; not run in this release).

### Browser
- Unsaved work is kept in the browser and offered after a reload; chosen files are released after use.

## 2.0.7 (2026-12-19)

### Drawings
- Plans, sections and elevations of real buildings: what stands behind a wall is hidden, including ducts and pipes; plans print columns, roofs and slab edges; elevations have a heavy outer contour; services and the site are thin and grey under the building.
- In drawing sets, room tags and sizes are placed in one pass: a tag stays in its room clear of walls, and of furniture where it can; a room too small for its tag gets it outside with a leader. Sizes step aside, and lines stop at the text standing on them. Axis bubbles stand outside the dimension chains, levels at one height share one mark, and every plan of a set has a north arrow.
- Sections of a drawing set step up to 1.5 m off a wall running along them, and a stair also shows on the level it arrives at, on the sheet and in the plan view.
- **Drawing sets of existing projects change in these places when they are refreshed.** Compare a refreshed set with the issued one before you send it out.
- Paving, gravel, asphalt, lawns, cars and people around a building no longer shrink its views.
- Large sheets compose faster, on all processor cores. Solids beyond 3 million triangles are drawn but hide nothing, and the sheet says how many. An element far away from the model does not hang a sheet.

### Drawing sets and documents
- A drawing set is made by stage and discipline. A permit set adds site and roof plans, notes, building data, wall and floor build-ups and schedule totals. A construction set adds ceiling plans, enlarged wet rooms and stairs, details with the material and thickness of every layer, door and window types, quantities, structure and services.
- Frames on plans and sections name the sheet that draws the part larger. The sheets can be checked against the model, from the dialog and from the chat; each finding names its fix, and the check can be stopped.
- Schedules of a drawing set keep clear of each other, also when a table grows wider later. Schedule sums are marked when some rows have no value.
- A design description and an outline specification written from the model stand on sheets as tables and save as one PDF in the project's document language. Their figures follow the model. What is unknown is marked and listed at the end by chapter; "the model has none" is told apart from "nobody said".
- Sheets can be edited from the chat in one request: views, sections through an element, enlarged rooms, schedules, scales, paper, title block and numbers. The answer shows a picture.
- Right-to-left documents end at the margin and read in the right order.

### AI generation
- The assistant works on a whole frame, one call for each step: it sizes beams and columns, braces the frame, places foundations for the soil, joins the members and adds reinforcement. Loads you do not give are assumed; the app shows them under the step and marks the result as preliminary. Wind, earthquake and crane loads are not considered, and the joints are detailed, not calculated. An engineer has to check the result.
- Known limit: in a roof with purlins at the level of the bracing, the braces of a frame made by the assistant can touch or pass through the purlins. Sizes are not affected. The clash check does not cover braces yet, so look at these places in the 3D view.
- It creates railings on ramps, stairs and floor edges, and defines a family with a whole size table and all its types in one call.
- Wrong or endless input is refused at once, with the allowed range. In the desktop program a step may take 2 minutes, 10 for listed large tools such as generating a project, a drawing set or a clash check, and Stop in the chat reaches the running step. In the browser editor there is no time limit and Stop acts after the running step. A stopped step takes back all it did.
- Stop also works while a drawing set is being planned; a stopped set leaves no plan.
- Checking very large models before Apply needs less memory.
- Rare tools load only when they are needed. Command names in the request, the selection and attached drawings bring their tools at once, so a request sends fewer tokens.

### Families and railings
- Size tables: a formula reads a row of catalogue data by one or more keys, with the exact, nearest lower, nearest higher or interpolated value. The Tables tab of the family editor takes CSV and pasted spreadsheet cells and makes parameters from columns and types from rows; types made again keep values set by hand. At most 5,000 types.
- A column with an unknown unit is read as plain numbers with a warning. A fraction in a column of whole numbers is refused with its row.
- Railings follow the ramp, stair or floor edge they stand on. One undo takes the host and its railings back. Deleting the host removes its railings; when only the edge is gone, the railing stays, is set free and the program says so.
- A railing on a spiral stair runs on the outer side. The centre post of spiral stairs is a check box, also for several stairs at once.

### Import
- DXF and DWG: solids, regions and bodies are read into checked meshes; a body that cannot be read is named with its surface type. The editable import places closed solids as 3D meshes and draws their edges in plan.
- A family made only of such solids can be edited in place and taken apart, each with one undo step.
- DXF and DWG: old polylines, dimensions, multilines, faces, meshes, dynamic blocks, block arrays and mirrored objects come in as editable lines. Endless lines end at the extent of the drawing. PNG and JPEG pictures beside an attached drawing are shown under it with size, rotation and a rectangular clip; without the file, and in the editable import, the frame and the name stay.
- The report names each skipped object type, unread records, external references and objects on paper layouts. One import makes at most 200,000 copies from block arrays and says when it stops there.
- PDF: colours, line weights, dashes, fills with holes and hidden layers are kept, and content is cut at viewports. Pictures, shadings, pattern fills, annotations and unreadable text are counted in the report.
- IFC: `ddc info` and the open report list the elements that became meshes or were skipped, with the reason. Braces and strip footings at corners come back as what they were.

### Doors and windows
- **Door and window counts change in some projects.** A door or window placed as a component was counted twice, once as the opening and once as the component. IFC, glTF and mesh exports, schedules, statistics, tags and the import summary now take it once, so counts and quantities fall to the correct values. Check lists and prices made from the old counts.
- IFC writes it as the element that fills the opening, with the family's body, type and properties. The import reads the component back from it, and files with doubled doors read as one.

### Speed of large models
- In 3D an edit of walls, doors or windows rebuilds only the storeys it changed; edits of slabs, columns, levels or types still rebuild all. An edit of many elements recomputes the project once. On a test model of 92,672 elements the first 3D picture after one wall edit takes 0.6 s instead of 5.0 s, and the calculation after editing 100 columns 0.5 s instead of 6.9 s; its 3D picture still takes about 4.6 s.

### Realistic 3D view
- Rooms take daylight from their own windows, open ground lies at the site level, contact shadows are darker and evening shadows stay readable on the meadow. Axes and the grid stay out of the picture.
- Welds look like steel.

### Interface
- Short windows and narrow panels: design values and the empty schedule scroll or wrap, so every button is reachable.
- Reveal hidden no longer asks for a selection and says when nothing is hidden. A waiting paste or match stops when another project opens.
- Every web link in the program is a link for screen readers.

### Reliability
- Known limit: the command Room loads calculates and stores the heating and cooling loads of the rooms at once, before its window Design values asks for anything. One undo takes it back.
- An IFC save goes on to the end when a new project is opened meanwhile; before, the save could fail and leave no file.
- The same holds for exports, spreadsheets, prints, deliveries and the save of the project itself: each finishes with the project it was started for. Before, a print or delivery under way could go on with the sheets of the new project.
- Browser editor: the page says when the editor has stopped, in the chosen language, asks before unsaved work is left and reminds you to save. An AI request that failed or hit a rate limit is asked again after its wait.
- Browser editor: a copy of unsaved work is kept in the browser, at least once a minute while you edit, and offered after a reload or a stop, to open or discard. The last edits before a crash can be missing. If the browser keeps no copy, the editor says so. Nothing leaves the computer.
- Browser editor: the program file is about 16 MB smaller and opens about as fast as before.
- Browser editor: the assistant panel is built once and not in every frame. In a measurement on one machine a frame took 13.3 ms instead of 43.4 ms.
- Browser editor: autosave, an open sheet and the end of an AI session no longer stop the page (already in 2.0.6-web.2).

## 2.0.6 (2026-12-18)

### AI generation
- The AI builds families in one call from a description: tables of sizes, nested families, hollow profiles, bends, axis turns, plan symbols, voids that cut the display, rectangular connectors, a thickness taken from the host wall, and every problem reported at once (at most 30 written). Parts without a unit in a formula are accepted.
- A family drawn in the 3D view gets size-aware facets, chamfers and a material per role; very large families are simplified in the view only (the export stays exact) and the status line says so.
- Complex elements from the chat: spiral stairs with railings, ramps, balcony edges, curved curtain walls, mansard, sawtooth and vault roofs, and domes. Older projects are unchanged; the IFC export keeps spiral treads as flights with quantities.
- A family and its placements come in one request: the family is defined, its types get their own values, and the instances are placed by family and type name. Unticking the family in the review takes its instances off, and one undo removes everything.
- Plan to model: a vector PDF without a printed scale takes it from its dimension numbers, rooms come from closed spaces, wall thicknesses are clustered, and the chat says where the scale came from.
- Members placed from the chat meet their supports; a column foot snaps to a grid node only within 0.1 m.
- Visual self-check: after an answer that changed the model, the model looks at pictures of what it built. It works on one copy of the model per round, a model over 16 MiB is skipped with the reason in the step, a failure of the provider is shown, and for building edits it is off by default. Its quality has not been measured; the AI tests use recorded answers, so no quality is promised.
- Ten chat routes for services are scored on family connectors, routes end on connectors at their size, and fan coils take chilled water. Furnishing keeps the rest of a row when one item is skipped and reports overlaps.
- Requests for a north or south facade follow the project's true north, also on rotated buildings and curved walls.
- Design checks from the chat give located findings (name, level, point on the plan): egress from the far corner, occupancy, wheelchair doors. Facades are found from the outside of each wall, including walled yards.
- Quantities and schedules: wall net area and face, bar weight, fire rating or department columns; group headings are listed in the reply; totals say when blank cells were left out and show partial totals in the total row and in xlsx.
- AI photo (command line): `ddc ai-photo` writes aligned depth, normal, mask and edge pictures of a view and shows what would be sent. Sending needs `--send --yes` and your own provider key in `DDC_AI_PHOTO_KEY`; nothing is sent otherwise. The result is labelled "AI-enhanced, details may be invented" and is for marketing, not for drawings.

### Realistic 3D view
- Still frames average up to 64 samples; daylight comes from an analytic sky with fair-weather clouds and a bluer zenith; glass reflects the sky and the model; open ground takes the sun's shadow; bloom spreads light only. Shots of a house, an office tower and an interior are available in every sky preset.

### Quantities
- The volume of an old family whose cut runs partly outside its body changes: only the material really removed is subtracted, so quantities of existing families with such cuts may go up (now correct).

### Drawings and clashes
- Drawing sets number rooms without a number (101, 102, ...) and add axes. Sheet tools keep one title-block rule, space dimension chains for the coarsest scale and report a view centred over another view.
- Clash lists name runs by kind (duct, pipe, tray, conduit) as pills that select the run. Bulk clash fixing uses the ceiling of the storey only.

### Interface
- Commands that change nothing say why, with step hints for Rotate, Array, Split, Roof, Slab and Section, in every language.
- Sending to and opening from an ERP show phase, count and time with Cancel; a Cancel after the upload was accepted says the revision exists.
- Some family and role names are plainer; old projects open unchanged.

### Reliability
- IFC save holds far less memory: the post-pass runs from file to file instead of holding the whole file, Cancel works between steps and no temporary files are left. Very large models still need memory for their elements.
- DXF and DWG import skips entities beyond 1e9 m and no longer limits angles or bulges by length.
- An AI crash draft is dated by the newer of work.db and its log; the command line refuses a --view keyword in other letters at parse time.

## 2.0.5 (2026-12-18)

### AI generation
- Buildings from chat: roofs sit on the frame, beams run under floors, storeys reach through roofs, lower roofs and annexes are placed correctly, and the build audit catches more defects.
- The AI builds parametric families from a description: parameters and type sizes, formulas, visibility and detail levels, pipe, duct and cable connectors checked for size and direction, revolve about any axis, and parts rotated by a parameter.
- Rooms are furnished by use (office, meeting for N seats, kitchen, bedroom, living) or with a row of named families along a wall; sprinklers, lights and diffusers are laid on an even grid per room, clear of walls and of what already hangs on the ceiling. One fill is capped at 5000 items, with a hint to raise the spacing.
- Solid members: straight extrusions get an axis, convert to beam, brace or column keeping material, and move their ends onto work points, as one undo step.
- Sheets: place_viewport moves, rescales or centres a view on its sheet; dimension_view adds height and width chains to sections and elevations. create_drawing_set gives each view its own scale, frames the building instead of the site, skips plans of site-only levels and rounds schedule lengths to the millimetre.
- Apply on large models no longer stalls: the AI worker stops relisting the whole model.
- Clearer refusals: a refused section shape names the grammar with examples and the nearest valid text; query_elements on a large model points to query_spatial; an unknown load_tools group names the nearest groups.
- The chat trims its context by budget (images of older turns dropped, the oldest turns shrunk). A provider error stays in the chat as a "Stopped" line with its reason, also after reopening the project, and key-like text is masked in it.
- "Back to before this step" asks first, with the number of changes. "Continue from here" applies its plan under "Just do it" without a review.
- Chat attachment chips scroll inside two rows.

### Point clouds
- Scans open in the 3D view from E57, LAS, LAZ, PLY, PTS and XYZ/TXT/CSV files. They stay in their files; an octree draws an even sample within a point budget, on the GPU, depth-tested with the model and cut by the section box.
- A Point clouds window adds a file with progress and cancel, and sets placement, colour mode, point size and budget; Esc closes it and a running job goes on in the status bar. Survey coordinates shift to the project origin; a shifted cloud rotates about its own corner.
- The plan shows a slice of the scan. The wall tool snaps to scan points and to wall faces fitted through the scan. Floors and ceilings found in the scan become levels with one click or a pick in 3D, as background jobs with progress and cancel.
- Signed deviation of the selection from the scan, green to red; mirrored instances keep faces outward. A raised level draws, picks, snaps and measures the scan at the same height as level 0.
- Safe on big and odd files: text files with five or more columns read without a panic, LAZ and E57 are thinned to a point cap, and clouds are kept with the project and cleared with it. A cloud moved by hand gets a pivot.
- AI tools pointcloud_list, pointcloud_place, pointcloud_toggle and pointcloud_deviation, with undo; the AI sees clouds.

### Drawings
- Drawing sets: views frame the building, each at its own scale; planting within the building stays on its plans; curtain walls appear beside windows in schedules.

### Clashes
- Clashes are fixed in bulk by system and type names: sleeves sized by rule (25 mm clear for pipes to DN50, else 50 mm) and give-way jogs where the lower-priority run (drain, duct, pipe, tray) moves inside the ceiling void; no room is refused with the reason.

### Command line
- ddc renders saved 3D views by name, hides categories in stills (--hide-cat) and shows progress while generating.

### Reliability
- After a crash the newer AI draft is always restored, with no orphaned drafts; runaway draw loops are bounded and the work copy is given back.
- IFC files with NaN, infinite or absurd coordinates no longer break import or export.

### Generator
- The brief check reports service_gaps (why heating and cooling, power or appliances are missing, dedicated-room HVAC worded apart). Massing beside a footprint is ignored with a note instead of refused.

## 2.0.4 (2026-12-16)

### Clashes
- Repeated clashes are grouped by system and type; "Fix all like this" fixes a group as one step.
- A touch is a warning, a penetration is measured by its length; MEP pipes jog around each other.

### AI
- 12 more hand-tool commands work as assistant tools, among them join, cut and lock edits.
- Drafts survive exit and limits; a cut plan applies under "Just do it".
- A refusal stops a tool only when the same call repeats; self-checks stop at half the budget.
- Clash and create accept category aliases; lists report true totals when capped.
- attachments_read opens a region of a picture or PDF page at full resolution; render_3d frames the whole building or any asked element.
- Every tool has a display name in the chat steps.

### Library
- Draft recipe suggestions from the works database, with an optional local multilingual score.
- Recipes export as IfcCostItem and construction resources; the family card shows recipe status, live quantities and cost.

### ERP
- See what a revision does to the ERP estimate, and compare estimates of other revisions side by side.

### Modelling
- Roofs: per-edge overhang in properties and form presets with numbers.
- Swap a nested part on one instance without changing its type.
- Curtain walls: a mullion and frame material.
- Properties show a keynote row for the selection.
- Room use kind in schedules and quantities; net concrete and labelled area bases.

### Generator
- Refusals give the fix in numbers; twist combined with level rotations, or on a circle, is refused with the reason.
- No wall devices on bare stretches of a room side.
- A large meeting room takes tables of six; a room with unmet needs tries other orders.
- Headless runs reveal all levels, hide categories and generate from a spec into a project.

## 2.0.3 (2026-12-15)

### Icons
- Badge discs for the + and x modifiers, centred plus and close icons, a paper clip for AI attachments.

### Modelling
- Replace the family of a component or door, not only its type.
- Wall weight by layers: in properties, in the wall schedule and in AI quantities.
- Edit the footprint of an existing roof with its own slopes and overhangs.
- A roof of slope 0 is flat.

### Library
- The library card shows the detail level, finish colours, files and similar families.

### AI
- AI tools for keynotes, zones and the build state.
- A replanned door or window keeps its library type.
- list_types pages long lists.
- Group drafts compare by content; a model name inside a group is masked.

### Generator
- A bathroom is at least 1.7 m wide.
- Basements have their own mark series (B-D01); core stairs leave by a protected passage, also over basements.
- Floor plates: a room the stair passage cuts in two becomes two rooms; nested stores are left out.
- Fire sprinkler trunks stay clear of main joints; the lawn grid starts at the hedge line.
- Lattice towers keep automatic joints off; lift keys are counted per building.

### Import and export
- PDF sets carry the project author and issue date.
- IFC export warns about a room that is not enclosed or lies outside every wall.
- Arabic vowel marks are drawn on their own letter, in the UI and in PDF.

## 2.0.2 (2026-12-14)

### Ribbon
- The new ribbon R: panels named by the goal of the work, large buttons with 32 px icons, one AI entry point.
- Quick access toolbar with pins you choose.
- Type previews in the Wall, Door and Window carets.
- Options bar presets and view settings when no tool is active.
- Mirrored for Arabic, with all texts in 37 locales.

### Icons
- Three icon styles: Lines, Solid and Classic. Pick one in onboarding or in settings.
- Commands for the three choices, also for the AI and scripts.

### Library
- 58 new families: openings, kitchen, lighting, steel, ceilings, roof lights, stairs, railings, coverings and sanitary.
- Library files in ddcf 3 carry recipes, licence and provenance.
- A detail card in the library window with Simple and Advanced modes.
- Strip footing and raft types, also in IFC.

### AI
- Messages API version 2026-10-21.
- Named provider presets in the add menu of the AI settings, refreshed from the providers' docs.
- Variants of a house with a fixed width and depth stay distinct.

### Import and export
- XLSX export makes one IFC pass for the GlobalId columns of a book.

### Fixes
- The macOS app is signed ad hoc, so Gatekeeper offers Open Anyway.

## 2.0.1 (2026-12-13)

### Languages
- Full translations for every interface language.

### Doors and windows
- Door and window types from the library, written to IFC as IfcDoorType and IfcWindowType; the AI keeps the library type when it places doors and windows.

### Norms
- Norm values not yet checked against their source say so in the HVAC values window and in the AI's norm answers.

### AI
- Steel connections: realistic connection checks, eave end plate bolts under the bolt lines, column-top seats found level-wide.
- Library types for doors and windows, and a change of type by its name.
- Wall side (external or interior) reads the same in every query.

### Import and export
- IFC property sets with many parameters export and import much faster.

### Issues
- Issues have a due date, an assignee and a status, with undo, filters and sorting.

### Fixes
- The ERP merge offer is queued for the model it was made for.
- Several timing-sensitive tests made stable.

## 2.0.0 (2026-12-12)

Version 2.0 brings a whole project from one description, an AI that can use every editor command, a two-way ERP link and a new start screen. Projects made with 1.x open as before.

### AI
- A whole house from one description: a room program per storey becomes one plan with a shared footprint, a hall with stacked stairs, doors to every room, windows on outer walls, a slab per storey and the roof on the top one.
- A series of variants: ask for several, each one is planned and scored with one line in the reply; the one you name is built, otherwise the best by score.
- House checks (room sizes, stairs, a stair to every storey) show on the plan card before Apply.
- Every editor command is reachable by the AI through the same commands as the tools; the list of commands without an AI route is now empty. New in this release: groups, boundary links of outlines, tags and numbering, find and replace across the model, dormers, leader notes, dimensions and dimension chains, barrel and extruded roofs, phase and phase filter of a view, saved 3D views, value locks, a drawing as detail lines, IFC source re-import, own title blocks, levels renamed or raised through any edit command.
- Ask level beside the composer: Just do it, Balanced or Ask me; saved per person, can be pinned per project, also `ddc ai --ask-level`.
- Rarely used tools load only when named, which frees schema room in every request; cached input counts at its price toward the turn token limit, so long requests stop less often.
- Quality fixes from the construction benchmark: grouped schedules with a count column, plastic pipes named by outside diameter, braces and trusses using a member type made earlier in the plan, steel ridges of two pitched rafters spliced by end plates, level elevations from the AI read the same in every interface language.

### ERP 2.0
- Selection both ways: keys selected in the ERP are framed in the model; the status line says found of asked and how many are missing; a selection without model elements says so.
- The ERP page shows the status of the last revision: sent time and sender, decision time and the ERP's comment; Check status re-reads it without sending anything.
- Publish in three presses: Review before sending starts a missing or stale check and opens the list when it is clean.

### Editor
- The measured point of a linear dimension has a grip: drop it on a wall end or anywhere, one undo step.
- Sections and elevations get a crop frame dragged by its edges and a far clip depth in Visibility/Graphics.
- Walls whose top meets the next level are bound to it and follow when the level moves; walls the AI makes without a height reach the level above.
- The wall tool bar sets the location line, offset and chain; snaps and plan strips follow the location line.
- Room tags keep the number whole; the name gives way beside it.
- Automatic plan sheets pick scale and centre from the plan extent.
- The clash check passes X and T junctions of walls and pairs joined by hand.

### Documents
- Area plans per DIN 277: rooms carry a category (NUF 1-7, TF, VF), totals NUF, NRF, KGF and BGF per storey, colour fill on screen and on sheets, a DIN 277 schedule for sheets; a room separator on an area plan splits the area in one undo step.
- Own title blocks: templates of cells (field, text, logo, revision rows) kept in the project, drawn on sheets, PDF and DXF, with checks in words and JSON import and export.

### IFC and data
- Project parameters with a property set group are written into that set (for example Pset_WallCommon), merged with stored properties, and read back on import.
- CSV and XLSX element exports carry the GlobalId that the IFC export writes; in XLSX it is a read-only column.
- XLSX rows keep wall heights as given.

### First run 2.0
- New start screen rows: First project in 4 steps (a room, a door, a window and 3D, each one checked and skippable) and Open from ERP for a `.ddclink` file (the editor asks before it connects).
- A What's new in 2.0 help page, linked from the start screen.

### Speed and stability
- A big drawing turned into detail lines goes in as several parts with one undo step.
- Snaps find a wall by its body, not only by its axis, and follow its location line and offset.
- The AI sends fewer tool descriptions per request (see AI), so long requests run further within the token limit.

## 1.7.6 (2026-12-10)

### AI
- The assistant checks a house it built in one request: room sizes, stair riser, going and headroom, a stair to every storey with rooms.
- A house can start from a room program: rooms first, then the storey layout.
- 17 more model edits have an assistant tool, among them repeat_storey: one storey copied onto new levels as Paste to levels does.
- Nine more model edits have an assistant form, among them walls and floors made from a mass as edit_mass actions.
- AI panel: one primary button per state, clear icons for composer, header and steps, state marks that screen readers announce.; a running step is announced as Running.

### Fixes
- Quieter start: file associations and the ERP link go through the registry API (no reg.exe), and the automatic update check waits 60 s after the first frame.

### Release
- Every release package is scanned with ClamAV; the result is attached as AV-SCAN.txt.

## 1.7.5 (2026-12-10)

### ERP
- In the ERP the browser editor opens as the full editor under one top bar: undo, redo, import, the command palette, settings and help sit in the ERP bar.
- The editor's AI chat answers through the ERP's own AI settings; the ERP's theme and language follow into the editor.

### AI
- New assistant tools: rename a view, convert meshes, join geometry, clean outlines; ramps, railings on a path and beam systems start from the tools' defaults; fixtures are hosted on floors and ceilings like the MEP tools.
- check_layout finds overlapping rooms, rooms without a door, free wall ends and storeys without a stair.

### Import and export
- IFC: standard base quantities for walls, slabs, columns and beams, DIN 276 and Uniclass codes written once, the file header names the software and its version.
- ERP export rows for skylights, trusses, beam systems, grid shells, sweeps, soffits, shafts, shells and freeforms.

### Fixes
- The ERP check and the drawing set work off the UI thread; notes keep their line breaks.

## 1.7.4 (2026-12-09)

### AI
- The assistant edits a CAD-BIM model the way a person does: walls, slabs, roofs, stairs, railings, curtain walls, terrain, foundations, openings and MEP runs and fittings go through the same steps as the tools and the properties panel.
- New assistant tools: create views (elevations, sheet copies, plan sheets per level, drafting views, sheet lists), demolish elements, distribute openings, room heating and cooling loads, project length units.
- A vector or scanned PDF plan becomes walls, doors, windows and rooms (underlay trace, plan from image).
- A draft can be applied or rejected on the canvas; Ctrl+Z rejects a shown draft; applied results show Changed and Checks tabs.
- A per-project AI cost limit, on by default, is checked before a turn is sent.
- The MCP endpoint offers a compact tool list with find, describe and use_tool.

### Editing
- Click an element and change it in place from a bar over the selection.
- Wall, stair, railing and roof editors: constraints, layers, joins, edge overhangs and slopes, live code checks in the context bar.
- Slab tools: Finish and Cancel buttons, slope arrow grip, islands inside holes become slabs of their own.
- A version history of the project file, with restore, in the editor.
- Touch sheets: select, edit properties and add a remark on tablets and phones.

### ERP and estimates
- The estimate workbook carries classification codes and sums by code; schedules group by a classification system in one click.
- Company rules can check plot limits (zoning).

### Import and export
- IDS 1.0 files check the model; IFC export in another length unit; IFC2X3 keeps georeference and valid base quantities; failed geometry keeps GUID and properties with a fallback body.
- glTF GPU instancing becomes parts; binary DXF is read.
- `ddc check --fail-on`; every CLI command has its own help and one error format.

### Fixes
- The web editor keeps unsaved work locally and checks packages in the background with progress and Cancel.
- A splash with progress while the editor starts.

## 1.7.3 (2026-12-07)

### Editing
- Railing and stair defaults follow the project country: height, infill gap, riser, going and the step rule come from that country's norms. The ramp tool takes its slope, landings and run length from them too.
- Adding a dormer on a level without a roof is refused with the reason.
- Revision clouds belong to a revision from the project's list and show in the sheet's revision table; the plan tool uses the latest revision.
- Print, PDF export and revision issue in a project without sheets offer plan sheets or a new sheet. Plan sheets open on the first plan sheet.

### AI
- The assistant can merge a colleague's copy of the project and add revision clouds.
- Applying an AI plan shows a task card with the stage, the rows done and the time left, and can be cancelled: the model goes back to how it was.
- Assistant tool calls show their progress in the status bar.

### Import and export
- glTF, STL, OBJ, STEP and 3MF exports run in the background with stages, counts and Cancel; in the browser they use the same save card.
- The drawing set, BCF import, the ERP check and link clashes run on the task card; the drawing set preview no longer freezes the window.
- A colleague's copy of a project that shares no history with yours can be merged, element by element by GlobalId.
- IFC export checks every entity and type name it writes against the IFC 4.3 schema.

### Fixes
- Progress counts use the thousands separator of the language, and progress bars fill from the right in right-to-left languages.
- A security update of a JSON library.

## 1.7.2 (2026-12-07)

### Assistant
- One edit path for people and the assistant: materials, sheets, viewports, views, analytical axes, component joints, mass parameters, a run's system, a bar type and a rebar host can all be set through the assistant, and a sweep test keeps every property a person edits reachable by it.
- Unsafe bulk targets and silently wrong names are refused. Read questions are answered in one read-only request, and a missing family is named once with its ways out.
- Design notes name only what the scene call built, and only findings with a number or a verified rule. A checkpoint comparison no longer clears a finding with a rule that did not run.
- Undo and redo toasts name the category and the action; Ctrl+Z steps a running tool; imports are undo steps.
- Plan cards count a group head only for elements of its own kind; clash findings name their elements.
- The chat opens a new draft at the model's closing words, in every tab.

### Views and plans
- Per-view visibility and a crop region, one command for hand and assistant.
- Level plans and sheets draw MEP runs as the plan canvas does: outlines, a thin axis and risers.
- Schedules are project views: they show in the browser and on sheets, can be closed and shown in the model. Schedule tabs scroll instead of cutting their names.
- Dimension tool: live joins on every move, temporary dimensions for openings, and picks.
- Walls move along their own axis the whole way; joined walls follow a moved wall.
- Pen sets: line weights per scale for drawing set sheets.
- Table windows may use 95 percent of the screen height.

### Export and import
- A native DWG (AC1015, R2000) writer: File > Export, the sheets window and the assistant. Layouts per sheet, right-to-left text shaped for display, checked by an independent reader on every branch check.
- DWG export in the browser: an in-memory snapshot and a download; a desktop export reads a snapshot of the model taken at its start.
- COBie gets a Contact sheet from the project information and the issue people.
- IFC4X3 entities come from the vendored EXPRESS schema. IFC import commits through the statement cache, so large files open faster.
- Georeference: scale, name-only coordinate systems and one edit function; a set_georef tool. Map scale is schema step 59, with texts in all 45 languages.
- PDF export embeds script subsets and shapes right-to-left text.
- Estimates show a layer without a rate as "no rate" instead of dropping it.
- Country type libraries are norm-pack data.

### Interface
- Every panel collapses and expands from one shared control; the floating assistant and the window size are restored.
- The ribbon reads right to left in Arabic, shows whole menu names, and keeps an open tab open.
- Properties: Edit type is a button beside the type picker. Rooms: the label is edited in place, with volume and finishes in the panel.
- Library: family files load off the UI thread, and family refusals name the closest family.
- The palette and Where is share one vocabulary; loose matches are shown as a guess.

### Install and speed
- An unsigned Windows installer, a macOS dmg and a winget template; the uninstaller removes its empty key.
- Offline generator tests run only with the generator feature.

## 1.7.1 (2026-12-05)

### Assistant
- After each Apply the touched elements are checked; findings show under the receipt, grouped, with zoom-to. New build rules: free wall ends, rooms without a door, components off their wall, plan sheets without dimensions.
- Undo, redo and recent steps are tools of the assistant. Picking in 3D works through the assistant's drafts and their translucent shells.
- Scene building refuses overlapping rooms, reports gaps (rooms without a door, storeys no stair joins, levels without a slab) and says which tools are off.
- A turn meter shows tokens and cost per step, and a project cap is weighed against the costliest step. The journal export adds the action log as JSON or CSV.
- Fixtures and shafts are placed on their level, and a reply names elements that are not. Texts longer than the stored limit are refused instead of cut; moves and copies beyond the typed-length limit are refused.
- Plan cards group their steps with a tri-state box that pulls in dependencies.

### Plans and sheets
- Dimensions and tags come from one tool for the assistant and the ribbon.
- Chain figures and labels keep off axis bubbles and other texts; the drawing set check counts every text on another text of a view.
- Sheets draw every built-in material hatch as the screen does (steel, glass, stone, earth, water, stipple were blank).

### Stairs
- A stair cuts its well in the floor, once, in one undo step; the same well comes from the hand tool and the assistant, and a spiral stair gets one round opening.
- A new opening never reuses a deleted shaft id. New checks: flight rise, stair outside its shaft, shaft that cuts nothing.
- A stair is fitted to the riser, tread and width of the project's country.

### Editing
- Walls: joined runs and lifted devices drag the runs they join; locked storey runs stay in place.
- Services: end-stretch grips, a typed end angle and typed run length, with hover texts in every language; cable pieces follow device connectors.
- A project revision may change the kind of a system it made itself, and never moves hand edits of a run to another run.
- Family part sizes ask before they change other instances.
- Furniture placement takes rotation in degrees and puts hostless floor pieces on the slab top.

### Export and import
- IFC export writes base quantities for roofs, ceilings, stair flights and MEP segments, types for ceilings, pipes, ducts and cable carriers, colours for elements without a material, standard property sets, and wall corner joins.
- An IFC patch measures reshaped stair and ramp parts again and keeps the line, class, name and unit of a kept quantity.
- IFC import keeps layer functions and builds native runs for foreign MEP segments.

### Speed
- Model bodies are built in one pass per table; exports of models with many columns and walls no longer slow down quadratically.
- The gate builds test binaries once per system and runs them in shards.

### Updates
- The program asks GitHub releases for a newer version, shows a card at start and a mark in the editor, and asks once before it connects.

## 1.7.0 (2026-12-04)

### First start
- The ribbon draws no second command search while the title bar holds one, and a new project suggests the Documents folder for the first save.
- A first window that would reach under the taskbar is made to fit and moved inside the free screen area (Windows).
- A question asked without an AI model waits in the chat and is sent once the assistant is connected; the settings window no longer opens by itself.
- A connection to a model on this computer finds its models by itself and takes the first one that can chat; models for search, sorting and speech and the cloud models of a local server are passed over.
- Menus, hints and shortcuts say Cmd on a Mac, and German ones say Strg.
- The language of the system is also found on a Mac and through more of the Linux language settings; when none is found, the program uses English.
- The first step of the first start asks for the language and the units, and changing the language keeps the start screen.
- First steps has guides for a house drawn by hand and for its sheet, PDF, IFC and save steps. In the browser the PDF and save steps are passed over.
- An empty new sheet offers the ready drawing set, and the rule for AI families stands in the AI assistant settings.
- The browser editor keeps the project name of the host page after each load.
- Start texts and help window links are up to date in the regional languages, French and Portuguese.
- The start card holds its lines in every language; Arabic, Persian, Hebrew and Urdu lines stand on the right.
- Every language name in the language list is readable, whatever the interface language.
- Help texts and the key editor name the Mac keys on a Mac.
- A drawing tool that the user picks hides the start card.

### Walls and layers
- The role of a wall layer (structure, insulation, finish and so on) follows its layer when layers are added, removed, reordered or copied.
- A role guessed from the material stays marked as a guess: it is not stored as chosen when a type is saved, and the element export says stored or guessed for each layer.
- The assistant can give each layer a role when it creates a wall type.

### Services
- A riser goes on to the end of the riser of the next storey, so storeys without slabs form one network.
- Routes prefer to stay inside the house, and level air ducts prefer to run above the ceiling, or above head height where there is none; the answer gives the metres where they do not.
- A Design values window, opened from Systems, gives heating, ventilation and cooling values for 17 countries, each with its source, clause and start date. Values without a checked source stay empty with a link, and your own values win. No lawyer has checked the values.
- The Systems window shows cfm, gpm, ft/min and inch sizes in inch projects.
- Routing refuses when no route reaches a target, or when a pipe or duct cannot keep its fixed size, and says which. A route without named targets passes over the devices already connected.
- A new project sizes cables by IEC 60364-5-52; a file without the setting stays on PUE. Copper goes up to 120 mm2, soil temperature and grouping are counted for cables in the ground, and the circuit form says what is assumed and marks numbers with one source as low confidence.
- By IEC, three-phase cables in the ground are refused.
- Routes keep supply from extract and flow from return. A route over both sides, or one that cannot tell them apart, is refused and names the connectors; a route that starts at a pipe or duct stays in its system.
- The model checks list the faults of duct and pipe networks, with the run, device and system of each.
- The assistant reads a duct or pipe network, makes a system and sizes a whole network. A size that the bends cannot hold is refused, with the run and both sizes.
- Each design value taken from a law says to check it against the text in force, and the Design values window is mirrored in Arabic.

### Editing
- Grips change the size of a column section, a pad footing and the jambs of a door or window. A column takes a type of the new size, so other columns of the old type keep theirs.
- Floors, roofs, plates and footings add no length to the model summary.
- Split, trim, extend, offset and align work on beams, braces, pipes and ducts, railings, strip footings, curtain walls, room separators, grids, reference planes and ramps too. A refused click says why.
- In a section, every kind that is drawn can be selected. A selected element can be moved and changed with grips there; heights snap to levels.
- A click on a solid or on a shown analytical axis selects it.
- A locked element keeps its axis and its heights, and an attempt to lift it is refused.
- In a large model the warnings are checked in the background (the status bar says Checking), and the first click on a wall is faster.

### AI assistant
- The snapshot tool is offered only while pictures are allowed.
- A family name that is not exact is answered with the near names.
- A refused bolt size lists the series, an H section written as one text is read when both sides are equal, and planned steel connections can be checked.
- Help of a tool group lists its tools.
- Points of members, vaults, plates and openings are read without a unit, and a level given by name needs no category.
- The area column of a wall schedule is the area of the side face.
- The assistant can trim, extend and align lines (walls and line elements).
- The assistant gives the angle of a stair and the turn of a spiral stair in degrees; filters list every kind of element, and rebar, annotations and dimensions can be created.

### Sheets
- The ISO title block is the default in every language; the GOST block stays in the list. A new drawing set takes the title block that the project's sheets use most.

### Download
- The release has a Linux ARM64 package (beta).

## 1.6.2 (2026-12-03)

### AI assistant
- The assistant can create, move and delete elements of every kind the model holds, and raise every kind that has a height (a kind without one is refused). This includes railings, ramps, footings, rafts, braces, trusses, beam systems, zones, separators and reference planes.
- It can change the stored properties of an element: shapes, levels, materials, names and choices. A property that cannot be set on its own is refused with the reason and what to do instead. A slab outline, a roof slope, a pipe slope and a stair material are changed in place, and the element keeps its id.
- A length with a unit, such as 500 mm or 6", is read in every length field. A sign is kept, and a text such as 1,5 that could mean two things is refused instead of guessed.
- A long conversation sends fewer tokens: old results shrink, and the context limit follows what the server reports.
- Refusals say what would be accepted: the largest bolt that fits a moment connection, the span and the wall size for an opening outside its wall, and a pointer to quantities by level for a schedule level column.
- Bar sets of reinforcement (each value only on the kind of set that has it), the roof a wall top is attached to and the radius, core and turn of a spiral stair can be changed; a refusal names the cause.
- A device moved by the assistant takes its pipe or duct along, and joining two devices takes the runs of the moved one along too. A move the run cannot follow is refused with a sentence, and the answer names the network problems the move caused.

### Services
- Drains are re-sloped from the outlet upwards, and drains joined to a repaired drain follow it. In three test models 11 of 17 drain findings were fixed, and no finding grew. A drain is refused, with the reason, when no height is left for its fall or when it would climb against the flow.

### Element export
- The weight of a layered element is the sum of its layers (volume times density). When a layer has no density, the weight stays empty with the reason no_density, and the layer record names the layer that stops it.

### ERP package
- The package sent to the ERP carries model data only; the element rows hold no cost columns, and your own model file keeps its material rates.

### Command line
- `ddc tool list` shows every tool with a one-line description (also as JSON), `ddc tool show <name>` shows its arguments, and `ddc tool --help` explains the element filter with examples. A wrong tool or argument is refused before a project is opened and names the valid ones.

### Interface
- Arabic letters are joined in the properties panel, the project tree, the top bar, section headings and the status bar.
- Labels of the wall side, demolition, key figures and the save state are no longer cut off.
- In plan and section views the corner cards, key hints and recent commands stay off the bottom row, and the key hints stay inside the view.
- Enter in a number field commits it and starts no command.
- The two IFC copy commands have names of their own.

### Browser editor
- Exports come as a download: IFC, glTF, STL, OBJ, STEP and 3MF. PDF and XLSX rows are greyed and say why, and so does any menu row that is greyed.
- Autosave no longer takes a step of your undo, and the status line says saved only after the host has stored the draft.
- A page never opens a system file dialog; a command that would says so in the status line.

### First start and help
- Start texts promise only what the program has: a new project has one level and basic types and no template; print sheets save PDF or SVG files and use no printer; the empty project points to First steps, which works without an AI model.
- AI settings open on the privacy switches with fine tuning folded, and the depth rows name disciplines in full.
- The help window says when its topics are still in English, and the status bar says what its message count counts.
- When no language is set, the program uses English. A new section, and a new level made while importing a drawing, get a name in the interface language.
- Help no longer calls working commands missing or postponed (60 lines corrected), and What's new names the running version, 1.6.0 and 1.6.1.

### Downloads
- The download buttons name no file size. The release page says which file is for which computer, what to do when Windows or macOS warns, and what is new, taken from this changelog.

### Spreadsheet
- A spreadsheet reading library with a known vulnerability (RUSTSEC-2026-0628) is replaced.
- In an imported workbook, every cell of an array formula counts as a formula: its value is shown in the report and the model is not changed.

### Known limits
- The drain slope repair does not fix every case; see Services.
- Work wanted is not sent to the ERP yet; publishing says so.

## 1.6.1 (2026-12-03)

### Work wanted
- Write down what you want done in your own words on the project, a zone, a group, a type or an element; elements inherit it. A list window finds elements without work.
- Facts carry their source; assumed and extracted facts wait for a person to confirm them.
- The assistant can add work and facts, and its quotes are checked against what you wrote.
- The properties panel keeps its width with the work section open, and right-to-left text in hints, lists and headings is joined and ordered.

### Element export
- Every empty quantity says why it is empty.
- Volume is measured from the closed body when the model holds none, and weight follows where the density of the material is known.
- Rebar sets are rows with bar count, total length, volume and weight.

### AI assistant
- Doors and windows move along their wall; one level can serve all items of a create call; members still in the plan can be used in joints.
- Rooms can be named by kind, such as bathroom.
- Refusals for fixtures, columns, joints and snapshots say what to do instead.

### Services
- A repair is refused when it would crowd a run of another system.

### Spreadsheet
- Reloading a workbook hands its result out once, so a second read always gives an error.

### Known limits
- The drain slope repair still fixes nothing.
- The weight of layered walls is still empty, with the reason no_density.
- Work wanted is not sent to the ERP yet; publishing says so.

## 1.6.0 (2026-12-03)

### AI assistant
- The chat starts from free words: one input, one settings entry, questions as tappable answers and a plan written in words.
- Each AI profile has a thinking depth setting (auto, low, medium, high), with texts in five languages.
- A run without a window reports the real result from the model, can undo the assistant's own last change and accepts family drafts.
- A large plan applies in parts with progress and one undo step.
- The AI can look at drawing sheets and check blocked door leaves, rooms not linked to an entrance and narrow rooms.
- Tools refuse with a reason and a field, and check that a step really did what was asked.
- AI-made families from a phrase arrive as a draft in the model with Place or Open in the family editor.
- Values from AI drafts are marked as unverified; the AI can lock levels as well as elements.
- The receipt can replay the build with the camera following, and Apply highlights what it created or changed.

### Families and types
- Make a family from the selection and edit a family in place.
- Families have parameters and a Types section, a types table with paste from a spreadsheet, formulas, a Show if condition and reference planes.
- Family parts carry a level of detail, and views and IFC export follow it.
- Values can carry a source (link, page, quote); precise mode refuses unsourced dimensions.
- Types for stairs, railings, curtain walls and IFC type objects; doors and windows are typed components.
- Assign a classifier code to element types.

### 3D view and plans
- Move, rotate, scale and mirror work in the 3D view; delete, hide, isolate and zoom work on solids.
- Two-finger scroll pans and pinch zooms on a touchpad.
- A Lite graphics mode for integrated GPUs; rooms are no longer drawn as green pads in 3D by default.
- Plans draw bodies above the cut plane; section views hide lines by depth across all bodies.
- The wall tool snaps to grid axes and reference planes; the detail line takes typed lengths and angles.

### Services and generator
- Services routing follows rules by country, with sources, and a check against them.
- Pipes and routes go round equipment and stairs; risers reach the layer of the storey below.
- The generator takes country norms from the brief and reports a budget verdict.
- The offline generator is off by default and hidden from the AI.

### Command line and scripting
- `ddc tool` runs one catalog tool on a project without a window.
- `ddc open` takes `--view plan:<level>`, writes pdf and glb, and adds plan sheets with `--auto-sheets`.
- `ddc info` reports units, extent and per-level categories; existing outputs are kept unless you pass `--force`.
- Lua reads the model with `model.levels()` and `model.elements{}`, builds end plate, fin plate and gusset nodes, and gives plain errors with the script line.
- Scripts and JSON inputs may be UTF-8 with BOM or UTF-16.

### Import and export
- The Meshes sheet and solid and mesh rows are in the spreadsheet export; the element export (Parquet) carries a row per material layer of walls, slabs, roofs and ceilings, and the exterior/interior wall flag is a column.
- IFC keeps GlobalIds and Tag on a round trip, and writes the material of a column or beam.
- IFC import counts every class without a native category and lists losses as warnings.

### Interface
- Right-to-left layouts are mirrored in chat and the ribbon; long texts wrap or are cut with the whole text on hover.
- Settings are found again after a restart even when the system config folder variables are empty.
- Materials are shown in the interface language, and swatches show a lit sphere.

## 1.4.1 (2026-11-29)

### Interface
- Right-to-left languages show empty states, toasts, the command palette and pickers in the right order.

### 3D view
- The 3D view builds component meshes once and a one-level scene places only that level; a latticed member resting on the ground is lifted onto it.
- A view snapshot that is too large shrinks further before it gives up, and keeps when it was drawn.

### Command line
- Command line frames take a camera, turntable, background and visual style, and render sections and elevations by name.
- Screenshot scripts can assert element and selection counts and fail with the script line.

### Export
- IFC export no longer writes placements that no element uses (MEP runs, roof edges, spline-wall pieces).

### Editor
- Undo is checked on 500 random edits: every step returns to the exact earlier model.

## 1.4.0 (2026-11-29)

### Command line
- `ddc run` without `--level` places the model on the level at elevation 0 and warns when there is none.
- `ddc ai --apply` no longer applies a plan cut short by a limit; pass `--apply-partial` to apply it anyway.
- Release builds include `ddc gen` and `ddc publish`; the ERP link builds without the GUI.
- `ddc new` creates an empty project; `ddc run --new` runs a script without an input file.
- `ddc run` applies large scripts in linear time and prints `applying N/total`.
- `ddc ai` runs the AI assistant without a window, with a cost estimate and `--budget-usd`.
- `ddc ai-profile add|list|remove` manages the same AI profiles as the app; keys stay in the OS keychain.
- Usage errors are one line with a hint instead of the whole help.
- An option never takes the next `--flag` as its value; `ddc --json` without a command returns a JSON error.
- `ddc run` reports level read errors instead of hiding them.

### Scripting
- Lua builds lattice girders, double-angle members, shells and roofs as model elements.
- Lua `member{}` and `slab{}` blocks.
- The lattice audit joins members crossing at a node instead of reporting clashes, and names ids and points.
- Lua `place_family{}` places components and `pipe{}` lays MEP runs; the 80 limit on part names counts characters, not bytes.

### Video and frames
- Reveal frames are anti-aliased (8 samples by default, `--reveal-aa N` sets 1 to 64), so thin edges no longer crawl in videos.
- `--reveal-order zones` builds the model zone by zone across the plan; `--reveal-seek N` opens the window paused on frame N, and the player steps frame by frame.
- `--reveal-out` always runs headless; `--reveal all` includes script-made elements, built bottom-up.
- Camera choice for reveals: `fixed`, `orbit`, `follow`.
- Sections and plans work for models made only of members; screenshots show only the canvas.
- One language rule everywhere: `--lang`, then the setting, then the system language.
- UI shot scripts can open another project between steps and keep the view, and set the 3D camera with `zoom`, `eye` and `target`.
- Screenshot scripts accept key names in any case, shift, ctrl and alt modifiers, mouse scroll, drag and box select, camera moves, assistant wait and apply steps, and save. A damaged project file now gives a plain message.

### AI assistant
- Turn limits can be raised mid-turn, long builds stop every 16 operations and roll back cleanly, and the assistant shows an estimate before a run, key and account balances, and the output cap (64k by default).
- Cost uses the amount the service reports for each reply, and cached input is counted at its own price; long chats reuse the cached start of the conversation.
- Model gateway preset: models, prices and context size come from the gateway.
- A spent key limit and an empty balance are their own errors with a next step; the balance is shown.
- Mode switch, onboarding, recovery and warning texts explain what each choice does.
- A reply cut at the output limit continues on its own; the output cap follows the model's maximum.
- The status tells local work apart from a silent model service.
- Plan limits with an unlimited mode, chosen from a chip above the input; `ddc ai --apply` needs `--apply-partial` to apply a plan cut by a limit.
- The chat shows the running cost and the cost of each step.
- Time and token limits are shown and adjustable; `ddc ai --max-tokens`, `--max-time-s`; a stop names the limit and how to raise it.
- The plan card names what blocks Apply and offers to leave the item out or ask for a fix; solids and masses are rows the assistant reads; a refusal shows its detail in chat; the cost cap is never passed and the last affordable step is reported.
- Tool arguments are strict. An unknown key is refused and the reply names the closest valid one. The assistant takes every sum and quantity from tools, never from its own arithmetic.
- Quantities measure walls, beams and pipe and duct runs along their axis, and give doors and windows their area and volume.

### 3D view
- Glass reflects the sky with a physically based Fresnel term, and the Speed setting smooths jagged silhouette edges.
- Bodies appearing in a reveal keep their material colours.
- Shaded and realistic styles share one lighting curve; saturated colours keep their hue, the sky follows the backdrop and outlines scale with the frame.
- Solids and freeform bodies show their material colour; glass is see-through, while steel and concrete keep their texture.
- Stone, water and grass finishes; naming a new material on a solid adds it to the material list.
- Reveal shows solids and masses and starts in 3D; --reveal-from, --reveal-to and --reveal-step pick the frames.
- Orbit around the model centre, or let the view orbit on its own.
- A large AI plan replays in the journal element by element.
- Corner shading follows depth, without halos around edges.
- Shadows fit the visible part of the model and get soft edges at the Quality level.
- Realistic style shows sharper, physically based sun highlights. Flat water keeps its sun sheen.

### Materials
- Ten new textures: stone, gravel, soil, asphalt, plaster, roof tile, insulation, water, steel plate and rubber.
- The materials list, material card and properties show a swatch of each material with its hatch.
- Plans and sections share one hatch per material class, with steel, earth, water, stone, stipple and glass patterns.
- Colour the model by material, with a legend.
- Roughness, metallic, opacity and refraction index per material, with sliders in the material card; IFC and the AI assistant use them.
- Material classes are recognised from names in many languages.
- Scripts can set a material's roughness, metallic, opacity and refraction index, and glTF export uses each element's own material values.

### Export
- glTF exports carry metal, roughness and refraction per material; glass is smooth and refractive.
- IFC exports carry surface roughness and a reflectance method for each material.

### Editor
- Realism checks flag solid glass, filled blocks, parts of unlikely size and parts outside the outline.
- Solids appear in the spreadsheet and CSV exports with volume, area and net volume, and in OBJ and mesh exports with unique part names.
- The window is named OpenConstructionDesign.
- Scrollbars never cover content.
- The model summary counts members, plates and other solids.
- Realism checks of steel joints scale to large models.
- Steel gusset, end plate and foot plate bolts fit the connected section: heads and nuts stay clear of sloped angle legs and leaning columns, and joints that would fail the check are not placed.
- Every locale has all interface texts.
- Materials set by scripts render in 3D; script-made parts are listed in the project browser.
- Geometry and export errors name the element and the next step; the SVG export explains what it includes.
- Disabled buttons say why; empty parameter, size and import-rule tables say how to start.

### Quality
- Drawing sheets are checked against stored fingerprints, so an unintended change in output fails the tests.
- Every IFC export is checked by an independent validator in CI.

### Fixes
- A beam above the cut plane can be picked in plan again when a level sits between the floor and the cut plane.

### Performance
- Steel connections rebuild about 1.6 times faster on large frames. An evaluation run names what blocked a refused Apply.

## 1.3.0

### Languages
- The interface comes in 45 languages. English is the source text; every other language is proofread and kept in its own folder, and regional variants keep only their differences.
- The AI assistant answers, names things, writes sheet words and gives refusals in the language of the interface, and creates project data (names, notes, schedules) in the user's language.
- Each project has a document language: drawings, schedules and exports use it, independent of the interface language.
- Generated service, circuit and air-system names come from the language bundles.
- Defaults are locale-neutral: phases, import words and CSV decimals follow the locale; ISO sheet words stay fixed in every document language.
- Right-to-left text is shaped in widgets and ribbon labels.

### Interface
- Interface modes: ribbon, rail and minimal. The mode is chosen at onboarding and can be changed later; the ribbon can be folded.
- Ctrl+K opens the command palette.
- A new update notice: a badge in the tab row and a warning banner that spans the dialog width.
- Icons take their tint from the theme; ribbon polish.
- In 3D, an armed tool owns the clicks of the view, and the empty-view card and navigation hint stay out of the way while a tool is live.
- Scrollbars keep their own gutter, so fields and values never sit under the bar; tables keep their columns clear of it.
- Undo and redo have new icons.
- Library cards show two-line names, ribbon captions are taller, and Settings scrolls.
- The rail and the context bar clear the view tabs; the bar follows the selection.

### Norms and units
- The starter norm pack is country-neutral; regional packs are chosen by the user.
- The project currency is an ISO 4217 code.
- CSV decimal style is named by the decimal mark.

### AI assistant
- The plan card shows the area and cost change of a plan, and the plan check joins the critic loop with a self-check on the card.
- Receipts roll back to the state before any apply.
- Compliance answers cite the rule, clause and elements.
- Answer mode chip and starter cards in the composer; follow-up chips sit one per row, sized to their words.
- Large plans are gated by the number of changed elements.
- `connect_members` picks the type automatically; `section_plane` has a command contract.
- Rolling a plan back is one step with one regeneration, and runs of steel connections apply in one batch: large AI plans finish much faster.
- Critic notes stay inside a JSON tool reply.
- AI snapshots and report shots render the canvas only, without the interface around it.

### Generator
- A built-in preset keeps its base names through JSON.
- HVAC: zone cuts and corridor niche shafts for dense zones; a compact shaft turns its riser tee and feeds the main by a long branch; a dedicated system with an over-velocity run is not taken.
- Hospital supply velocity checks run again.
- `plan_dump --metrics` prints service counts and generator metrics.
- Electrical boards sit low enough for their drop under any ceiling; branch tees keep the spacing their fittings need.

### Rendering
- Offscreen 3D works on the GL backend, so headless frames render on machines without a GPU driver for the default backend.

### Command line and docs
- A usage error is one line with a hint instead of the whole help.
- README lists only the recipes in the repository, and CI checks every path it names.
- `ddc-app --help` and docs/user/video-and-frames.md describe the video and frame flags.

### Browser version
- The full editor builds for the browser (wasm32) and installs into the ERP from a signed release feed.
- Session diff reads the base copy through the store.

### Project server link
- Every page of the revision list is read; a lost lock is recognised by its code.

## 1.2.0

### Editor
- The roof tool works in 3D: sketch an outline or pick walls on the level plane.
- In 3D, wall tops and bases attach to a roof or floor by picking, and join, unjoin and cut work on picked elements.
- The plan view range tops out at the next level by default; components show by their body span.
- The plan HUD chip shows the view scale and the zoom apart.
- Imported models get default views.
- The AI chat has one composer surface, signed replies and quieter chrome.

### Import and exchange
- IFC import subtracts bounded half-spaces instead of skipping them, and room names are no longer doubled.
- IFC export writes the analysis model only from the project's own analysis input.
- `DDC_Provenance` is written to the props of elements.parquet.
- The headless `ddc` command line builds again with the link feature; headless runs skip sheet outputs when there are no sheets.

### Generator
- A flat builds every room its type asks for; the residential tower brief is 61 m wide so the full flat mix fits.
- Base programmes and typology traits come from data; the code branches on traits, not on named building types.
- Plate layouts: basements follow the core of the plate, bands narrow no further than the stair band, walls where wings join are inner walls.

### AI assistant
- The assistant composes structures from building blocks and techniques; the block reference and scripts arrive whole.
- AI project turns finish well within the wait.

## 1.1.1

### Editor
- Tab with a plan tool armed keeps the focus on the canvas.
- The first click on the plan goes through even while the start card is still shown.
- The New sheet dialog fits small screens: its fields scroll, Cancel and OK stay visible.

## 1.1.0

### Editor
- Plan tools work in the 3D view; a temporary section plane cuts the model in 3D.
- Duct, pipe and cable tray runs are drawn directly in 3D.
- Tab over the 3D view cycles the elements under the cursor and no longer jumps to the ribbon.
- The Realistic style compiles again and shows materials; the status bar says when the Speed profile turns textures off.
- The empty plan suggests any modelling tool or the Generate chat, not only walls.
- Headless scripted UI shots: `ddc-app --ui-shot script.txt`.

### Drawings and sheets
- The drawing set builds plans, sections and elevations for any model, also one without walls (bridges, plants, forms).
- Sheet and export plans draw mesh elements (facades, glazing, grouped bodies).
- Viewports with their dimensions and tags stay off the title block.
- Sections cut bodies whose face lies exactly on the cut plane.

### Import and exchange
- DWG/DXF underlays are kept when a headless run saves the project, and the reopen check compares them.
- IFC import turns triangulated walls, slabs and roofs into native elements.
- IFC export keeps the class and quantities of mesh elements.
- Openings flush with the wall end are accepted within the length tolerance.

### Generator and MEP
- Process plant: every nozzle is piped and routing no longer hangs.
- Power feeds start at the parent's tee; the riser stops at the top built board.
- Courtyard school briefs build instead of refusing; plant hall, light industry, dampers, slab holes and chase bridges fixed.

### AI
- Every AI tool limit lives in one registry; each tool description states its limits, so the assistant plans around them.
- Truncated tool replies say "shown N of M" and the next offset instead of cutting silently.
- User-facing limits are adjustable in Settings, each with the reason it exists.
- A turn that times out says what the session still waits on.

## 1.0.0

### Generator
- Free-form plates: apartment plates with curved facades and turned terraces; the core holds the whole lift bank.
- Apartment layout: every window room keeps a door onto its hall; the inner zone deepens until each room is reached.
- Natural planting: tree groups, shrub drifts, botanical species and plant symbols.
- Near trees: leaf-card crowns, branched skeletons and screen-size detail levels.
- Hospital wing, operating theatre block, secondary school and conference hotel briefs.
- Structural system from the brief (concrete, timber, masonry); long spans on their own columns.
- Footbridge ramps with landings, cable-stayed bridge pylons, lattice tower bracing, perforated screens and fins with fixings.
- Data centre unit seating step is a rule (dc.unit_step).

### Modelling
- Material look library: tinted layers with roughness, metallic and bump; one assignment rule for 3D and IFC.
- Mesh boolean operations are faster and more robust; Cancel stops them without a fallback.
- Arc walls regenerate locally and take a top profile; walls under dormers and mono-pitch roofs.
- Imperial types for the hedge, lawn and shrub families; scale is an instance parameter.
- Norm packs state their completeness and list gaps against the reference pack.
- Full regeneration writes only the wall quantities that change.

### MEP
- Balanced ventilation: zoned air systems, supply and extract balance, large air handling units.
- Electrical in the generator: every room of the apartment section and the school is powered.
- Electrical circuits: wiring on plans, cable routes in 3D and in IFC.
- Water and drainage reach every fixture in all typologies.
- Duct and pipe routing: tees between lattice lines, clear of port straights, elbows fitted to short legs.
- Hood ducts tee into their extract branch; risers to rooftop units stay in the roof equipment zone.

### Import and export
- IFC: equipment, lift, column and beam families get their own type objects; a removed element takes its property sets.
- XLSX: rows created by an earlier Apply are not key-matched to their own element; the import report lists annotations a deletion removes.
- Plan image import: door jambs and swings keep faces whole; the reported drawing angle is in the model frame.
- Parquet export moves to parquet 60.1.
- Project parameter values set after an import are local edits.

### AI assistant
- Tool arguments are checked against the schema before a tool runs.
- Write receipts and a guard against mass deletion; set_material tool and look library listing.
- Edits made while a turn runs start their replan after the turn.
- Refusals use one typed contract.

### User interface
- Heavy edits and view rebuilds run in the background; Esc cancels them.
- Ribbon icon set with six pickable styles, new glyphs for STEP, 3MF, glTF, STL and OBJ export.
- Layout fixes: long labels wrap, view bars scroll sideways, icon buttons are named for assistive technology.
- README showcase with generated buildings.

### Build
- Faster build profile and merged test binaries.
- Tagged release builds for Windows and Linux.
- Dependency advisories cleared before release.

## 0.9.0 - first public release

Pre-1.0: the project file format and the interface can still change between releases. Keep an
IFC export of every model you care about.

### Editor
- Levels, grids, walls, floors, roofs, stairs, openings, doors, windows, structure, MEP
  systems and rooms, in plan, section, elevation and 3D views.
- Every edit is a journaled step: undo, redo, and a history that shows who changed what.
- A project is one `.ddc` file holding the model and its full change history. Compare two
  versions to see what differs.
- Parametric families: components with types and parameters defined inside the model, edited
  in bulk and shown in schedules.
- Command search (Ctrl+K), a sample model to start from, and a safe-graphics start mode for
  machines where the window does not open normally.

### AI assistant
- Describe a change in words. The assistant plans on a scratch copy, then shows a plan card,
  a preview and a diff. Nothing reaches your model until you press Apply; an applied plan is
  one undo step.
- Works with the provider of your choice (any compatible HTTP chat interface, or a server on
  your own machine). You pay your provider directly; the editor runs no AI service. The key
  is kept in the Windows key store.

### Files and exchange
- Open IFC (IFC2X3, IFC4, IFC4X1 to IFC4X3, `.ifczip`) and `.dwg`/`.dxf`. The original file is
  never modified.
- Export IFC2X3, IFC4 and IFC4.3, XLSX (parameter round trip), BCF 2.1 and 3.0, glTF, STEP,
  STL, OBJ and 3MF; sheets export to PDF and SVG.
- `.rvt` files open only through an optional bridge module distributed separately.

### Documentation and checks
- Sheets with title blocks, schedules, plans, sections and elevations.
- Clash detection, rule checks and model integrity checks.
- JSON edit scripts, sandboxed Lua geometry scripts and the headless `ddc` command-line tool
  for batch conversion.

### Installer
- Windows 10 or 11 on x86_64. Installs for the current user without administrator rights by
  default, adds a Start menu entry, and offers optional `.ddc` and `.ifc` file associations.
- The installer is not code-signed; verify the download against the `.sha256` file published
  next to it.

### Known limits
- The `.dwg` decoder is an independent implementation and does not cover every feature;
  compare imported models with the source.
- The AI assistant can make mistakes. Read the preview and the diff before you apply.
- The structural solver is not yet available in the editor window.
- Very large models can be slow.
- English is the source language; the interface ships in 45 languages.
- Linux and macOS: only the libraries and the command-line tool are supported.
