# Changelog

What changed in each release, newest first. Downloads and the notes of every release:
[GitHub releases](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases).

## 2.1.6 (2027-01-02)

### Highlights

- My library: families of a project can be kept for the next projects, in the browser edition too.
- Families change straight in Properties: sizes and parameters, for several elements at once; a refused value says why and names the size that fits.
- Several people, one project file: work in a copy of your own while a colleague has the file open, then bring your changes in with a preview.
- Walls are shown with their joins and their thickness before the click, arcs and curves too, in plan, section and 3D.
- Trim, Extend and Align show the result before the click, and Trim and Extend work on curved walls. Merge walls (WU) makes one wall of several pieces.
- Survey point: give the model its real easting, northing and height, or read the coordinates of any point.
- Drawing sets for building services: sections through the equipment, an isometric, and lists of pipes, fittings, valves and equipment.
- Groups: a change to a whole instance changes the others with it, and a double click opens a group for editing, in plan and in 3D.
- Curtain walls: doors and windows over several cells, and grid lines that can be dragged in plan, sections, elevations and 3D.
- The IDS check runs in the background, with progress and Cancel, and is quicker when repeated.
- The icons are redrawn in one style, as solid shapes, and are easier to tell apart.

### What changes in existing projects

- A door or window of a curtain wall that covers several merged panels counts as one, with the size of the whole field, in schedules, the workbook and IFC; before, each cell counted as a door of its own, so counts of existing projects can go down. Panel areas do not change.
- Rolled I, H and channel sections now have the volume and weight of the section tables, root fillets included: I and H beams, columns and braces weigh a few percent more than before, right after an older project is opened; the file changes only when it is saved. Cut-backs and coped ends are still deducted; sections of your own are unchanged.
- Where three or more walls of different thickness meet at one point, the corner is now whole and the thinner wall ends at its neighbour's face. In existing projects the areas and volumes of these walls, and of rooms beside them, can change slightly. Two-wall corners and ordinary T and cross joints stay the same.
- Niches and holes drawn in the outline of a wall are now really cut out: in 3D, on the plan and in its volume and side area.
- A stacked wall now leaves out the volume of a column that stands in it, as other walls already did.
- A door or window that reaches past a corner or a T joint is now taken off the neighbouring wall also where one of the two walls has a top drawn by hand that stands above the opening. In existing projects the volumes of these walls can change a little.
- Net volumes of slabs with joined columns rise to the right value: the column was taken out of the slab twice, in the takeoff, the schedules and IFC. An older project lists the volumes before and after once, with its first recalculation.
- Exported IFC: the net volume of a wall or slab with a column that is not joined to it is now that of the body in the file, which the column does not cut. The takeoff still leaves the column out; where the two differ, the file states the takeoff volume beside it as TakeoffVolume in DDC_TakeoffQuantities.
- Volumes of bodies are measured from the body itself, so equal elements show equal volumes and weights wherever they stand, also in a project far from its origin. There the earlier figures could be off by litres; near the origin they change in the last digits only.
- Roofs with different overhangs at an inner corner: the wider overhang now runs up to the neighbour's eave line. The missing corner is filled, so the roof area and the gutter length grow a little.
- A window or another cut-out in a roof whose hip runs through an inner corner of the plan, as on an L-shaped house with a wing as long as it is wide, no longer leaves the underside of the roof open.
- Tapered insulation stops at openings and shafts of its slab, so its volume there gets smaller.
- The surface area of a slab with shape points now follows its falls, in the properties and in the workbook, so it is a little larger than before.
- The area of a round or arched window or door is its own, no longer width times height, in schedules, totals and IFC.
- Room finishes: niches and holes of a wall are taken off its area, and walls count up to their attached or drawn top, also walls of other levels. Finish areas can change. A wall that passes through a storey now bounds the rooms there too, so their areas can change, and a room that was open can get one. Lines that only separate rooms no longer count as wall finish.
- Schedule filters and colour rules compare with the number the cell shows: 12.346 shown as 12.35 is now found by =12.35 and >=12.35, and no longer by <12.35. A saved view whose limit lies within the rounding of a value can list or colour other rows; the values and the totals of the same rows stay the same.
- In a project with a true-north angle the 3D sun and its shadows (views, pictures, video, glTF) now follow true north, as the shadow-hours analysis already did, so they differ from earlier versions. A sun direction typed by hand is measured from true north.
- Sun by place and time: the time typed is clock time; longitude, time zone and summer time count. A view saved before takes the time zone of its longitude, so its shadows can move by up to about an hour. The sun's height is also more exact now (to 0.01 degree; it was off by up to 0.4), for pictures and shadow hours alike.
- In 3D, downpipes now stand in front of the wall face, not inside the wall.
- Doors and windows outside the cut of a plan are dashed or left out, on screen and in print. Their tags take the nearest free place, and dimension figures keep off walls.
- Railings, spiral stairs and ramps arriving from below are now drawn on plans and drawings.
- A stair or ramp that cannot be built is now drawn as a dashed cross and named in the checks, and PDF and DWG files and the DWG layer table gain one layer, Unbuilt.
- If a wall type has a hatch from the project's own library, plans at medium detail now show it.
- An angle dimension at a corner shows the angle between the two walls whichever way each was drawn; before, 150° could read as 30°. Existing angle dimensions change when their walls are next recalculated.
- On sheets and exports a dimension whose element was deleted keeps its last value, now marked with (?); before, it printed like a measured one.
- Angles are printed without zeros at the end: 90° instead of 90.00°.
- Text notes in Chinese, Japanese, Thai and Lao that have a width are now broken into lines at that width, on screen, in print and in PDF, as soon as an older project is opened; before, they ran past it in one line. Such a note can take more lines than before. No line begins with a dash or an ellipsis, and a number is not split.
- The further lines of a numbered or dashed item in a text note with a width begin under its text, so such an item can take one line more than before, on screen and in print.
- In sections and drafting views a dimension text wider than its span stands beside the chain or above it, not on its neighbour, in existing chains too.
- Tags placed from now on, also by Tag all, Arrange labels and new drawing sets, keep clear of each other on plans and sections at scales smaller than 1:100, so they can stand farther from their elements. Tags already placed stay where they are.
- DWG files: each layout has the paper size of its sheet, texts in other scripts get a font that has them, and dashed lines stay dashed on every sheet.
- The analytical model in an IFC file now has the springs, partly fixed supports, member end releases and local axes the calculation uses; before, some were written as rigid or pinned.
- Exported IFC: Length and CrossSectionArea of inclined, turned and leaning beams and columns, and of curved and mitred beams, now follow the axis of the member; before, they came from its bounding box. A comparison with a file exported earlier lists these values as changed.
- Stair landings and stringers have their volume in an IFC file.
- Exported IFC: the net area of a ceiling cut by a shaft or an opening leaves the cut out, as the schedule does; before, it was too large.
- Exported IFC: a door or window that reaches past a corner or a T joint opens the neighbouring wall too, as its quantities already said; before, the body of that wall stayed whole.
- A DXF or DWG imported into the project leaves out what the drawing itself hides, objects switched off or on frozen layers, and says how many.
- Flow rates, temperatures, power, time, density and connector sizes of an IFC file are read in the units the file states. In an existing project the figures change when you update it from its file.
- Check temperatures you corrected by hand in an earlier version after reading the IFC file in again: they are taken as numbers in the file's own unit.
- Exported IFC: a rectangular slab without shape points and a rectangular raft state their longer side as Length and their shorter side as Depth, however they are turned in plan; before, Length was the longer side of the bounding box. Slabs of other outlines no longer state a Length. A raft states its thickness as Width, and no Width where its edge is thickened; before, the thickness was written as Depth. A slab of another program whose file states the thickness as Depth keeps it, and no side is written in its place. Files exported earlier are still read.
- The IDS check of the open project now reads quantities as the IFC export writes them, with the same names, sets and values. Requirements on quantities can give other results than before: a quantity the file does not state is reported as missing.
- Weights in element tables, exports and drawings, and the densities in the analytical model file, now use the density the material has in the project, as the schedules do. Where you changed or cleared a density, or where the program's typical value differs from the one it assumed before (reinforced concrete 2,400 instead of 2,500 kg/m³, glulam 470 instead of 500), the exported weight of columns, beams, braces, trusses and footings changes. Sums per level and the answers of the assistant take the same density, and one guessed from the name of the material is marked.
- Merging two copies no longer drops the other copy's analytical offsets or grid extents on elements both copies added.
- A bar material set by hand may be a material that only elements name.
- Locked terrain covers survey points, and inserting a storey is not refused because of groups.
- Courtyards and voids named as such are no longer counted in areas, so figures can be lower than in 2.1.5. Area tables, exports and a message on opening list the rooms and their area.

### Windows, AI and the browser edition

- You can choose for each project which kinds of elements the AI assistant and agents may change (AI assistant settings, page Project). All kinds are allowed until you change it.
- The assistant continues from the family text you have open in the editor. Undo in the change log takes back only that change.
- The assistant is told more when a step needs another try: the level of what was made, where a door or window fits, the nearest allowed size of a family, and a few often mistaken field names are understood.
- When the assistant or an agent moves, copies or deletes elements and that lays walls in one another, leaves a size broken or a room open, the answer to the step now says so.
- Deleting many elements at once is confirmed by a person.
- A family whose sizes break only all together, at their least or greatest, is now reported when it is made, and several shape errors say which numbers would work.
- An AI agent connected without the editor window can now save the drawing sheets as a DWG file.
- Over MCP, use_tool/use_tools no longer run tools that only read: use read_tool/read_tools.
- Several people, one project file: work in a copy of your own while a colleague has the file open, then bring your changes into it with a preview. If the file was changed meanwhile, saving asks first. You can show colleagues your name.
- Publish to ERP also saves placed drawings and typed text.
- Close, New and Open ask before text typed in an open window is lost, and a window keeps it when you look at another item.
- Drafts of the family editor and an edit in place, typed text included, come back after a crash.
- Sizes typed for a family type and the thickness typed for a wall type show in the drawing before you press Apply.
- A small button beside a property keeps it at the top of the panel.
- A greyed command says why when it is pressed, on the ribbon and everywhere else.
- Windows installer: you choose whether the program looks for updates. When you install for yourself only, it can also make the command "ddc" available in a terminal.
- With one unit named for the whole call, the AI geometry tool now applies it to every length, also a diameter, the side of a square or a height beside the shape; before, these were read as metres (200 mm became 200 m).
- The assistant is told when a point of a floor, ceiling or roof outline cannot carry a bulge, and how to ask for a round edge; before, the edge was drawn straight without a word.
- Family outlines with a point repeated in place are accepted and said; a crossing outline names where it crosses.
- The assistant is told at once of a wall running into a door or window, two columns or objects in one place and sizes far from real ones.
- An undo or delete still waiting to run is dropped when another project is opened, and refused when something else was changed first. Sizing by flow keeps the short piece a reducer put at a connector, and an agent that calls during a long operation is told to try again later.
- Requirements from an attached brief or table are compared with the model; the scale of one PDF page is no longer used for another.
- The parts of a plant (boiler, strainer, gauge, vessel, supports) are found by plain words and can be placed by name.
- A designed plant sets the design flow on its connections and reports no false port sizes.
- A valve or reducer bolted to a nozzle counts as connected, so a designed plant reports no false open connections.
- Distribution headers with two to eight outlets can be found and placed, with the outlet spacing and sizes set by type, and the parts of a plant are found by words in every interface language.
- An attached IFC file has an Import button in the chat.
- The unit of a DXF or DWG can be given in the chat; sources that disagree are named and asked about.
- A designed plant says what the network check of its pipes finds, not only that every nozzle has a line.
- Browser edition: the copy kept in the browser stays after a download, and closing the tab asks when drawings, typed text or drafts are not saved.
- A linked model whose file moved can be located again: its placement, colour and place in saved coordination tests stay. A load can be cancelled.
- Browser edition: linked models and the update check say that they need the desktop program; a copy now reaches the system clipboard.
- A dot in a typed file name (Doors 2.1) no longer cuts the name when a schedule, a workbook or an exported copy is saved.
- Version history, comparison and merge name the kinds of elements in the interface language.
- Merge: a conflict says what differs in words, with both values in the units of the project; applying runs in the background with progress and Cancel.
- A file saved in a newer format is refused, with the format it needs, also where it is only the second file: compare, merge, version history, recovery, types from another project, linked schedules. Before, its newer parts could be left out without a word.
- Locating a moved linked file keeps solved clashes solved.
- Browser edition: when the browser refuses the clipboard, paste still takes what was copied.
- Saving a card or a source copy asks before it replaces a file whose full name was not the one typed.
- In the browser, showing a file in its folder, opening the settings folder and opening a second window say that the desktop program is needed.
- Applying a merge can be cancelled while it writes, and its progress moves.
- In the browser, an editor stopped by lack of memory says so instead of leaving a frozen picture.
- In the browser, what only the desktop program does is greyed with a computer sign, and point clouds, IFC sources and source files are chosen in the page; two fingers pan and zoom sheets, sections and drafting views.
- The comparison search and report use the shown names of element kinds.
- AI and MCP: a run can be created with its insulation and fall.
- In a window that scrolls, the control reached with Tab is brought into view, on small screens and at 200 percent too.
- A designed plant no longer stands its pipe supports through its own pipes, and it does not say ok when a pipe passes through a column or a beam.

### Plans, dimensions and drawing

- A stair over two storeys is shown and can be selected on the level it passes. For a stair or ramp that cannot be built, for instance after a new storey height, the program says why and offers a repair. It is not counted or exported to IFC.
- A plan says when a floor over a stair got no opening, and why.
- Stairs and ramps are drawn with their steps or slope in plan, section and 3D before the last click, and the place where a floor leaves too little headroom is shown with the height that is left. The number of risers can be chosen before drawing, Space turns a straight stair round, and a railing can be put on one side only.
- Handles of stairs, ramps and railings: stairs and ramps can be sized in sections too, a ramp has handles for its width and its turn, the edge under a railing goes with the cursor, and a stair that cannot be built keeps its handles, so it can be dragged back into shape.
- A wall of a lower level that rises through the plan's cut is shown pale on screen, with the name of its level, as print already showed it.
- Doors, windows and components can be pasted into curved walls. When you move or copy a door, the preview slides along the wall.
- Stairs, shafts, columns and ramps copied to the last level keep their height.
- Dimension figures of short pieces make room for each other on screen as on sheets.
- Angle, arc length and grid dimensions keep their value when a wall they measure is split.
- A mistyped length stays in the field with the reason, also when you click. A rectangle, circle or polygon shows its size while you draw it, in every view.
- A drafting view opens fitted to its window.
- New tool "Survey point": give points of the model their real easting, northing and height, or read the coordinates of any point. They are read from and written to IFC. A linked model that does not stand at its coordinates is named and can be moved there.
- An annotation hidden in a view stays hidden there and is saved with the view.
- Move, Copy, Rotate, Mirror, Array and Scale show the typed values in the preview, the same on the plan and in 3D. A copy is not laid exactly on its original or on another copy of the series, and a turn by nothing is refused.
- Copy and Paste no longer lay an element on an equal one that stands there already, in the plan, a section and 3D, also to another storey and when a long copy runs in the background; the message says why. Elements copied together with texts are checked too.
- Trim and Extend show walls, beams, grids, pipes, railings and other lines as the click will make them, and show nothing where a pin, a constraint, a group, a door, a brace or a joined pipe would refuse it. Extend keeps its boundary, so several lines go to it one after another; Esc gives it up.
- Trim and Extend work on curved walls: the wall is cut or goes on along its circle, and its doors stay where they are.
- New command Merge walls (WU): pieces of one line, or arcs of one circle, become one wall. Doors, tags, dimensions, rooms and joined walls stay; pieces of another type or height are refused with the reason. Where a property of the pieces differs, the wall keeps the value of the piece at its start.
- A wall that loses its joint when its neighbour is moved, pulled, bent or trimmed is named after the edit; of many walls three are named, the rest counted, and Select picks them all.
- Dragging or bending a wall so that a door or window would lie beyond its end is refused, and the drag says so before the release.
- If you click in a section with a drawing tool such as Wall or Floor, a message says that it draws on the plan and in 3D. Pressing the tool's button again brings that view forward and keeps what you have begun.
- When you outline a floor by picking walls, the wall under the cursor is taken, also at a corner.
- A dimension chain takes the edges of doors and windows, not only the ends of walls.
- The text field of a note has a button that sets bullets on the lines at the cursor and takes them off.
- Tag all can be limited to the selected elements.
- The radius tool measures the length of an arc wall after Tab.
- A tag turned along its element is picked and framed where it is drawn.
- Find takes the spaces, dashes and inch marks of a size in every spelling, and the two small sigmas.
- A dimension chain pasted into a section keeps its dimension style.
- Notes copied in a plan, section or drafting view are pasted into another section or drafting view.
- The menu of a dimension chain switches equal steps on and off for the walls it measures: the outer walls stay and the ones between are spread evenly. Where another lock leaves no room for that, nothing is moved and the lock is named.
- Find opens the section, drafting view or plan a found note stands in, instead of only selecting it.
- A point of a note, line or region dragged in a section or a drafting view snaps to the drawing, as it does when it is placed.
- A placed note has its wrapping and its width in the bar above the drawing, not only a note that is about to be placed.
- A point added on the line of a dimension takes the edge of the door, window or wall across from it and follows it when it moves.
- A dimension chain is edited as one: drag its line and all its pieces move, turn it to the other side as a whole, move a point and both pieces beside it follow. A point can be removed also at the end of a chain and where the measured points lie at different depths.
- Automatic dimensions of a level and of a wall stand outside the wall in even rows, the whole size outermost, on screen as on the sheet: the distance follows the scale of the view.
- Deleting a level and moving its elements to another one leaves one tag of a door that was tagged on both plans.
- A tag belongs to the plan it was placed on and shows wherever that plan shows its element: a door of the level below can be tagged on the upper plan too.
- A mark-up being drawn: Backspace and Esc take back its last point, and only an Esc with no point left ends the tool; in 3D Backspace no longer deletes the elements picked before.
- Drawing to detail: when it cannot be done, a clear message says why.
- Tag and numbering: furniture and equipment can be tagged with a click; with Tag they are picked anywhere on their drawn outline, and a wall behind them stays the wall. A click on nothing says what the tool takes, and the Tag hint names furniture.
- A refused text waits in its own view: in other views clicks and Esc work as usual, and Esc there does not delete it.
- The hint card of text, leader, line, region, cloud, spot and detail tools lists the clicks and keys these tools take.
- A tag placed with Leader off gets no leader, stands beside its element and leaves the names of the rooms free. Only where no place beside the element is left, it stands further off and gets a leader.
- Starting text, a leader or any other tool ends the tag or dimension tool before it: the hint card and the status line name the new tool.
- Dimensions, tags, text, leaders, regions and spot marks started in 3D open the plan with the tool ready and say so.
- Dimensions, angles and measurements: Esc takes back the last pick only, and so does Backspace on the plan and in a section; the tool stays. An angle keeps its first wall when the second one gives no angle, and says why.
- A radius dimension measures the face of the arc wall on the side of the click.
- Detail lines, text and marks in sections and drafting views snap to the drawing, take typed lengths and angles, and show the running length.
- A revision cloud, region, line or text that is refused stays on screen to be put right instead of being lost.
- A leader can be taken off a text: Remove leader in the options of the selected text.
- A typed measurement or distance to a neighbour that is refused stays in its field. Enter opens the measurement as far from the cursor as a click reaches.
- The status bar filter and "select pinned" off now hold for the selection frame in plan, section and 3D and for clicks and Tab in a section, in every mouse scheme. Before, the Game and Classic schemes framed everything in 3D.
- Previous selection brings back texts and dimensions and leaves hidden elements; Invert selection takes only what the view shows; Select similar keeps every type of a mixed selection; Alt switches snapping off in a section; the menu of an empty selection offers Paste.
- A click on a wall that reaches up from a lower level names its level, a second click opens that level with the wall selected.
- Move and Copy work in a section too, by two points or a typed distance; the plan is no longer brought forward for them.
- The hint card names the next click for measure, tag, number, dimensions, distribute, match type, level and the picks in the 3D view, and for Move and Copy in a section.
- Tab on the plan also offers the chain of joined walls, drawn lines or services under the cursor, outlined before the click takes it whole.
- An element that is already selected can still be dragged after its category is switched off in the filter; a click on a pinned or filtered element in a section says why.
- A selection frame on a large model follows the pointer with less work.
- Alt switches object snapping off in 3D as it does on the plan.
- The context menu offers no 3D zoom for notes and rooms.
- Underlays: align by two points or a real distance, exchange for a newer version, solid hatches with islands, scaling takes pictures along, far-off drawings of one site keep their place to each other.
- Until units are chosen, a new project in the window takes those of the computer (feet and inches only for the US and Liberia), from the start screen and from File > New alike; walls, doors and windows there start with round sizes. The command line stays metric and says so.
- Enter starts the print from the print window.
- In a window taller than the screen the buttons stay at the bottom while the rest scrolls.
- The hint card of Split face, Curtain by face and Roof by face names the number that may be typed.
- One selected wall or opening has its temporary dimensions in sections, elevations and 3D too, with sill and head heights; a typed value moves it.
- Right click in a section lists the elements under the pointer, as on the plan.
- "Select all in view" in the project browser leaves hidden elements.
- Two devices at the same distance along different walls are no longer reported as duplicates, so the offered fix cannot delete one of them.
- In a chain of walls the type, height, base offset and location line can be changed between two walls; each wall keeps what it was drawn with.
- Space turns the next wall over, A goes on with an arc that leaves the last wall smoothly, T draws it through three points, and C closes the chain.
- Ctrl+Z while drawing takes back the last wall, beam or room separator, and the chain goes on from there.
- Opening another level or starting another tool keeps the walls drawn so far; an armed tool builds on the level that is open, and its outline stays.
- Walls have a base offset while they are drawn.
- The letter keys of the drawing tools work in 3D as in plan.
- While a wall is drawn, Tab after a typed length goes to the angle, the height and the offset, in plan and in 3D; the draft shows each value as it is typed.
- W takes the next wall type used on the level, Shift+W the next one of the list.
- A length typed before the first point holds for the wall from it, and digits over a line to be picked are the offset from it.
- While walls are drawn, plan, section and 3D show them with their joins before the click; arcs and curves too have their thickness.
- On a raised work plane walls are drawn with arcs, curves and the base offset of the bar too.
- A snap pinned while a wall is drawn binds the wall that runs along it, with the wall in one undo step; a pin that no wall keeps is named.
- Space held to pan no longer flips, turns or finishes what an armed tool is drawing, in plan and in 3D.
- A right click that ends a chain on the plan opens no menu; a length typed before it is built first.
- Ctrl+Z takes back the last wall or room picked for a floor, a roof or a zone, and the first pick of Trim, Extend, Align and Split.
- Delete does nothing on the plan while a tool is armed, as in 3D.
- Trim, Extend, Align and the cut of a slab show the result before the second click, in plan and in 3D; a refused click keeps the first pick.
- Align has the option Multiple: several elements go to one reference.
- Mirror takes the nearest beam or reference plane as its axis too, not only a wall, and shows the axis under the pointer; the end of a free axis is held by snaps.
- A typed angle or factor of Rotate and Scale is taken by a click.
- A turned, mirrored or scaled copy is not laid a second time on itself, and large ones are written in the background.
- In a section the next copy to another level is made of the originals, also after a long one.
- A refused edit says in words that an element is pinned or belongs to a group.
- A dimension picked along a slanted wall measures the wall itself; before, it gave the horizontal or vertical projection.
- Elevation marks and angles read on screen as they are printed on sheets.
- A frame without walls on a turned grid gets its axis dimensions, on the plan and from automatic dimensions; before, it had none.
- Tags of doors and windows are placed and shown much faster on a level with many walls.
- Grid set: the spacing starts at 6 m or 20 ft in the units of the project, and takes a row such as 3x6000 4500.
- A reference plane can no longer be renamed to an empty name or to the name of another plane.
- New level: the active level can be copied with what stands on it, as one undo step. Phases are kept, what cannot be copied is named, and a long copy can be cancelled.

### Walls, openings, roofs and slabs

- Select similar takes doors and windows of the same type, and the curtain wall line tool shows the new line with its distances before the click and places it on the drag step.
- Dragging or typing a door or window stops at the wall standing across, openings in curved walls show their distances along the curve, and the swing and sill are shown before the click.
- A curtain door merged into an L or T shape is drawn with one frame and stands in sections as one body.
- Placing a door or window names the wall that stands against its place at a corner or a T, and takes the wall the plan cut shows where two stand in one place.
- With doors or windows selected, Space turns the swing side and F the hinge side, in plan, section and 3D.
- Three or more selected doors or windows of one wall can be spaced evenly from the properties.
- Grid lines of a curtain wall can be dragged in 3D, elevations and sections, and the vertical ones in plan, with a typed distance to the line before; locked lines stay.
- A curtain wall door or window over several cells comes back merged from IFC, has one name and swing, and is drawn with one sash; names stay with their cells when grid lines are added or removed.
- Curtain walls: the grid window now opens with the doors and panels set before it, and a panel can be replaced by a door after the grid was edited by hand.
- Curtain walls with a hand-edited grid take a new spacing or mullion size from the properties. Removed segments and own mullions on lines that stay are kept, and a message names what was replaced.
- Curtain wall window: grid lines can be dragged, a locked line stays until it is unlocked, even spacing works in both directions, and a mullion type brings a removed segment back.
- Curtain walls: a door keeps its name and swing when a grid line is added or removed, and a door made in the grid window turns when the wall is mirrored.
- Doors and windows may stand above one another in a wall, and in a gable above the eaves. Over its whole width an opening has to fit under the top of its wall, sloped or curved; a move, copy, paste or lift that would take it past the top, under the floor or over another opening is refused.
- In walls drawn by a face the plan shows doors and windows inside the wall, as 3D and print do. Components newly placed on such walls and on curved walls stand on the wall face; those already placed do not move.
- A wall attached to a roof by hand stays attached when it is moved or edited; moved out from under the roof, it keeps its last top.
- A split, copied, moved or lifted slab or roof keeps its edge profiles, soffit, insulation and drains.
- Editing a roof outline keeps the slope and overhang of each edge.
- The properties of a roof turn any edge into a gable and back; the new slope is that of the edge beside it.
- Gutter, fascia, soffit, roof form and join act on the selected roof; with several roofs and none selected they ask for one. A new roof is selected. A form without a number keeps the slope of the roof.
- Tapered insulation also goes on the flat top of a mansard roof and follows it. Left without drains it says so, and the command run again places them.
- Space while a rectangular roof is drawn sets its gables: on the short sides, on the long sides, none.
- Roofs whose slopes differ by a few thousandths of a degree have a closed body, and the roof of an L or T plan with corners on one line no longer covers a piece of the yard. Volumes of such roofs, of rooms under them and their exports can change in existing projects.
- A roof whose body still has a gap is named in the warnings and in the IFC export, with the place.
- A spline wall copied to another level stays there after its next edit.
- A door or window in a curved wall shows its distances to the neighbours, measured along the wall, and takes typed ones.
- Doors and windows distributed along a wall: one that already stood above the top of the wall no longer blocks an edit of the wall; it is named. A pinned one is named in the refusal.
- Raising a floor in its properties no longer loosens the walls on it from their roof.
- A door pasted to an upper level finds the wall that reaches there from below.
- A door or window that reaches past the end of its wall is still refused, and the message now says where along the wall it fits.

### Groups, copies and pasted elements

- A group with a stair, ramp or floor and its railings can be moved and mirrored as a whole. One stair, ramp or railing of a group is no longer resized alone: edit the group, and all its copies follow.
- Pasted elements and floor copies no longer repeat door and room numbers that are already in use. A copied floor comes without door numbers: number the doors there again.
- Pasted elements are built in the phase of the current view and are not marked demolished.
- A copy of an element of a design option stays in that option; Copy of a whole group makes a new instance of the group.
- Finishing a group edit leaves the numbers and phases of every instance as they were.
- One element of a group is no longer moved or deleted alone: the message offers "Edit group".
- A copied group keeps its profiles, soffits, insulation and drains, and its analytical adjustments and device connections.
- Cancelling a group edit restores the project as it was before the edit.
- A paste, copy or array of 200 elements and more shows its progress and can be cancelled; it stays one undo step.
- Doors and windows distributed while their group is edited belong to the group in every instance; beside a closed group a message says that they are loose elements.
- Match properties asks for a new sample when the first one was deleted.
- A wall divided or split keeps its strip footing under both parts.
- An instance of a group changed as a whole in size, type or reinforcement changes the others with it; a button makes that one a group of its own instead.
- A window or another element placed on a member of a group stays beside the group and is named so; a button adds it to the group in every instance.
- A double click on a member of a group opens the group for editing, in plan and in 3D.
- Finishing a group edit takes in the windows and doors made in it, leaves those that stood apart before as they were, and names what was drawn beside the group.

### 3D view

- Elements copied or turned in 3D keep their properties, openings and groups, as on the plan.
- A move shows what goes along with it, such as joined walls, carried beams, fittings and pipes. A copy or move that ends on another level goes to that level.
- Elements drawn on a raised plane in 3D stand exactly at its height and belong to the right level. Snaps and the orthogonal lock work in 3D as on the plan.
- If you moved the camera of an empty 3D view, the first element you draw stays under the cursor; the view is framed anew only when the element would be out of the picture.
- Hidden elements, a section cut and measured points stay when you choose another level. A saved 3D view shows and hides what it did when you saved it, with its highlighted services, and a new element is never hidden by mistake.
- The analytical model is drawn over the bodies in 3D, and its lines and nodes follow hiding, isolating, phase and view filters of their elements.
- The section box goes round everything you selected, columns, beams and solids too. Made from a room, it ends just under the ceiling, so you look into the room.
- Close to or inside the model an orbit turns about the point under the mouse, and what stands near the eye stays in the picture.
- The back button of the mouse, and the menu of the home button, go back to the views you stopped at.
- While walking, a double click on a door leads through it, on every level, and a double click on a floor takes you there. Walking follows stairs, steps and ramps.
- Insulation of pipes and ducts is a solid jacket in the colour of its system; it stops short of valves and open ends, so the pipe shows there.
- Iron, steel, galvanised and stainless steel, chrome, brass and bronze are told apart in 3D, and pumps, valves and brackets too. Metals are no longer dark in the realistic style.
- Clean screen shows the model alone, without the cube, the tool bar and the tabs.
- Save picture can leave the background transparent. `ddc render` takes the size in pixels and a white or transparent background, and so does render_3d over MCP.

### Sheets and DWG

- In the DWG layer table a layer can be set for each element category, cut and in view; ready tables fill it in.
- Making a drawing set again keeps the views, tables, scales and crops you set by hand and says how many. Section, elevation and detail marks name the sheet of the set, not a copy.
- A view shifted to clear the title block can be dragged and tagged where you see it. A new revision takes the mark after the last one.
- Sheets print in colour, greyscale or black and white.
- A 3D view on a sheet shows furniture, equipment, the doors and windows of families, and pipes, ducts and trays, as on screen. In a very large model small parts are drawn as boxes, and the program says so; the drawing can be stopped.
- Drawing an opening in a section no longer picks a wall that stands behind another element.
- A dimension check on a sheet compares the size you state with the size at the scale of the view under it, not with the length on paper; it prints the real size, as on the screen, and stays right after a change of units or decimal sign.
- A drawing set with building services also has sections through the equipment, an isometric of the services and lists of pipes, fittings, valves and equipment; empty lists are left out.
- Pipe and duct labels of a drawing set no longer lie on each other or on the runs.
- A drawing set of a project in feet takes ARCH B to D paper and inch scales.
- Renaming a revision says which sheet holds a cloud back on a shared view.
- A view or table placed without a point no longer lands on another one and takes the size it is drawn at, long schedules and dependent views included.
- Views and schedules can be moved to another sheet from their menu; on smaller paper they stay on it and off the title block.
- A dragged view lines up with another one by the model; several dragged views snap by the one grabbed.
- A schedule or the table of opening types can be moved to new sheets, split to fit; they take the paper of their sheet and stand right after it, and a list of drawings lists them too.
- A schedule dragged onto a sheet is outlined at the size it will have.
- Renaming a revision renames it, with its clouds, on every sheet that lists it, and says on how many; a sheet with a later revision stays as it was sent out.
- The drawing set window leads to the project data of the title blocks.
- The first sheet of a project in feet and inches is ARCH D with the US title block.
- A schedule placed low on a sheet no longer covers a view without a word.
- Delete removes what is left of a selection, and the browser writes a view scale as the sheet does.
- The print preview shows the open markups that the PDF has.
- Open markups can be left out of print and PDF.
- Print and Issue revision open as they were last left.
- The print window names levels that no sheet shows.
- The print window keeps its buttons in view on a low screen.
- Tables on sheets in Arabic and Hebrew now run their columns from the right, and a long table goes on to the left.
- Tags in a drawing set and on sheets keep clear of a tag you placed by hand; before, another tag could be printed over it.
- A schedule placed on a sheet writes decimals as the document language does, like the tags and dimensions beside it.
- Sheets of a feet and inches project offer architectural and engineering scales, such as 1/4" = 1'-0".

### IFC, DXF and PDF

- Saving over an imported IFC writes slab points, wall bottoms, niches, roof arcs, new rooms and pad footings, and names what it leaves out, such as circuits, cables and joints.
- A wall without an outline is named in the answer of the IFC export and left out; the rest of the file is written.
- A project in which a straight wall with layers ends on a round wall is exported to IFC; before, the export could stop with an error.
- Imported footings, piles, braces, solids and wall types keep their IFC identity (GlobalId) when exported.
- Imported walls cut by a slope come in as walls with their true top.
- A wall with niches drawn in its elevation comes back from IFC with them.
- A connection of equipment that is assigned to a system or has a flow of its own keeps both through IFC and back, also with no pipe or duct at it.
- A project with its own base point and true north keeps them when a file in a coordinate system is imported; the system is taken only where both agree.
- Columns that take their section off a room, and the tile grid of a ceiling, keep this through IFC and back.
- When you import a changed IFC again, zones and circuits you changed here stay. If both sides changed, you are shown the conflict.
- DXF and DWG in US survey feet, inches, yards and miles come in at their size; Thai and Vietnamese texts are readable, also in DWG files of the versions 2000 to 2004; what lies on a tilted plane is named as left out.
- Texts of a placed DXF drawing that hold the format's own codes for a tab, a line break or a ^ sign now read as they do in the program that drew them; before, the codes themselves were shown.
- Some arcs of an imported PDF were drawn as the rest of their circle; they are right now. A damaged part of a page is named.
- A DXF or DWG that does not fit into free memory is refused before it is read, with both figures, and placing a single drawing shows how far the reading is.
- A PDF page with its own unit comes in at its real size.
- A PDF of several pages: the page to place can be chosen, and the one placed is named.
- The IDS check on the Checks tab runs in the background with progress and Cancel, says when its result is out of date, and is quicker when repeated on an unchanged model. A quantity that only the parts of a truss, beam system, grid shell, stair or ramp state is reported as such.
- IFC: an assembly of another program that has no body and no parts keeps its GlobalId, type and place on export.

### Library, types and everyday work

- A family of a project can be kept in My library for the next projects: from its card in the library and from its menu in the project tree. When the project and My library have different versions, the card says what differs and which one changed last if that is known; you replace the one in the library, take it into the project (one undo step) or keep both. The replaced version stays in the folder "earlier".
- Loading a family file whose name My library already has now offers to replace it or keep both. The list of My library shows its folder.
- A built-in family you changed and kept in My library is the one the lists offer in every project.
- A project family saved to a file or to My library now holds the types of the project, not the ones it was loaded with.
- The browser edition has My library: families you keep stay in this browser until you delete them or clear the site data.
- Library: a star on a card keeps the family among the favourites; favourites and recently used families stand over the sources.
- Library: the cards take the whole width until one is picked; its details then open beside them.
- The library search takes a category by its name on screen.
- The searches of the project browser and of the library take several words in any order; in the browser a word may stand on the group ("walls 200"). While you search, the library shows how many families each source holds.
- Project browser: every family and type can be dragged onto a view, with a preview on the plan, or placed from its row or menu. The rows show a picture, the size and the number in the project.
- Project browser: wall, floor, column and beam types show their layers or material, and a button on the row opens their parameters. The type of the selected element is marked; Ctrl and a click on a second type compares the two. By touch the rows are higher and are dragged by the picture.
- Project browser: favourites and the last eight placed types stand at the top as two groups. A star on a type row keeps its family there, as the star in the library does. A folded group stays folded.
- Project browser: a type whose elements have values of their own says how many versions the project holds.
- A click on a room in the project browser selects it.
- The project browser lists the rooms of all levels, by level and number, with their areas.
- The project browser lists the wall, floor and section types no element uses, under one row after the families.
- Ramps and shafts in the project browser name their level and size.
- Types are listed by name with their numbers in order: 100, 200, 1000.
- Duct and pipe sizes in the project browser follow the units of the project.
- "All types": Enter takes the typed name, Esc drops it.
- The type window of walls, floors, roofs and ceilings lists all types beside the layers, with a search, a picture of the layers and the number of uses. Changing the type with unsaved edits asks first, and the window says when it holds unsaved changes.
- The type window of columns and beams lists all sections beside the fields, and its button says how many elements change.
- Replace type shows both types side by side with the differences marked, and the button says how many elements change.
- A type value changed in the properties now says how many elements it changes, offers to change only the selected ones (they move to a copy of the type), reports the count with Undo, and offers to rename a type whose name states the old size. Doors and windows show these values too.
- Pinned elements: a changed type value asks before it moves them, and Replace type asks whether to leave them or change them too. Pinned walls and floors used to be skipped but counted as replaced.
- Edit type and other forms no longer rewrite a field left as shown from its rounded text: renaming a type in feet and inches keeps its layer thicknesses and sizes exact.
- The model check finds a door or window whose size differs from its type and applies the type; the properties say so too.
- Family editor: text typed in the Text tab is no longer lost on save, load, undo or closing the tab, and "Use as profile" takes a dimension typed without Enter.
- The family editor shows and reads areas and volumes in ft² and ft³ in a feet and inches project, as the schedules do.
- The family parameters window says how many elements Apply changes and where the family is saved, shows unsaved changes and asks before dropping them, keeps a refusal in view, switches between families, and offers to load a library family into the project.
- Properties in a narrow panel: every name stands above its value, in every language, and lists take the whole row.
- Properties: "Find property" above the rows marks the found names, also in closed sections; Enter goes to the next, and Tab from the top of the panel goes there.
- Typed values are no longer lost: a refused name, comment or change stays in its field with the reason, and a renamed piping or duct system is stored.
- View range, pen weights, view templates and material cards with unsaved edits now ask before they are left and take part in the project's save question.
- A view template is applied only once its edits are saved, and says which views kept locked settings.
- Project schedules: typed cells and unsaved schedule settings stay when you create, delete or switch schedules or import a workbook.
- Materials can be duplicated with all their values.
- Floor heights and the plan slice of a point cloud follow the project units; they and the annotation crop of View range use your decimal mark.
- A point cloud whose file has moved has a Locate button: pick the file and the cloud comes back where it was placed, with the other scans from the same folder.
- An OBJ file with a space in its name keeps its materials, from the program and from the command line.
- STL and OBJ files written here are read back in the units they state.
- Exporting an OBJ no longer replaces the materials file of another OBJ; a free name is taken.
- A picture underlay takes the dpi the file states; a picture over the size limit is refused with a message.
- Imported keyboard shortcuts are reported only once they are saved; a sheet revision with only a date or author is kept; an image path no longer carries over to another material.
- Refusals, errors and other messages now say in your language what happened and what to do next; the technical detail follows in brackets.
- Background work that writes into the model (solid operations, site map download) is dropped when the project is replaced, with a message; before, its result could land in the other project.
- A level named with a huge number no longer stops the program when the next one is added.
- A full disk no longer leaves a half-written script or note of a kept version.
- A click on a schedule row while something is being drawn leaves the drawing alone and says why; a hidden element is selected, with a message saying what hides it and, where possible, Show.
- View templates and view filters can be duplicated.
- In a schedule, Tab and Shift+Tab in an open cell keep the value and go to the next or previous cell.
- A schedule export path typed without an extension gets .xlsx, and an existing file is not replaced without the question.
- Before a view filter is deleted, the views and templates that use it are named.
- Deleting a project schedule says which one went, how to take it back, and on which sheets it stood.
- In a large project the schedule under the plan is calculated in the background, with progress and Cancel; the former table stays, marked, until the new one is ready, and switching the level does not recalculate it. While a table is renewed, a typed value is written at once, export and import wait for the new one and then run; fill, paste and copy ask to wait. The window of project schedules is laid out the same way.
- One search field: the schedule table (every shown column), view templates, view filters, line styles and phases.
- Schedule formulas take numbers with units (900mm, 10cm, 1.2m, 2'6", 1m2); a unit of the wrong kind is said instead of computed.
- In a project in feet, the formula window says how a bare number beside a length, area or volume is read (3 = 3 m = 9'-10 1/8") and writes the unit in with one click; results stay as they were.
- A formula cell that counted an empty value as zero is marked, the tooltip says which column, and exports state the count under the table.
- A click on a schedule row of another level opens that level, and a row of Project schedules selects its element in the model.
- In the project browser, a quick click on one row and then on another is no longer taken as a double click.
- The assistant and agents can list what is hidden by hand in one view, hide elements there and show them again.
- In a project in feet the offsets of a placed drawing and of a point cloud, and the move, cut and weld distances of the mesh tools, are shown and typed in feet. In a metric project the mesh tools now take millimetres.
- An IDS loaded or saved while a check runs is now checked as soon as that check has stopped; before, the check was dropped without a word. The tab names the step at work, and in the browser says when the page stands still.
- If one part of the model cannot be exported to IFC, the IDS check goes on with the rest and names what was not checked. An IDS for IFC2X3 alone finds quantities under the names of that schema.
- The assistant's IDS check shows its steps, can be cancelled, and shares the export with the Checks tab, so the second check of an unchanged model is quick.
- A new file states its units also after another new file in feet; in a browser and on Linux an English language alone no longer means feet.
- A message about elements that were left, skipped or could not be pinned has a Show button that selects them and brings them into view.
- Properties of a column, beam or brace: section sizes and material are changed there, for all of the type or only the selected ones, with a button to the type window; columns and beams show length, volume and weight.
- Properties: layers, section and family parameters stand right under the type and the main sizes, before phases and marks, and no value is shown twice.
- Properties of doors, windows and families: "Type" and "This element" are separate groups, and width and height stand there once.
- Roof properties: slope and overhang for all edges in one step; the edge you point at or edit is lit in plan and 3D.
- One member of a group no longer takes another type alone, whatever its kind: roofs, braces, trusses, beam systems, stairs, railings and footings are refused like walls and columns, and a duct, pipe, tray or conduit does not change its system alone.
- Changing the sizes of a rolled section such as IPE 300 also changes the name of its type, and a steel frame made later no longer takes that type for the catalogue section.
- The windows of wall, column and beam types show the return at openings, the kind of a join, the form and sizes of a section and the material in words of your language instead of codes.
- Properties of walls, floors, roofs and ceilings: a picture of the layers follows a thickness while you type, the function of a layer is chosen there, layers move by dragging or with the arrow keys, and the limits of the core are shown. A new layer takes the material of the one beside it.
- Replace type changes the roofs and ceilings of a floor type and the braces, joists and trusses of a section too: the elements the project browser counts.
- Properties: the layers of a wall, floor, roof or ceiling type can be changed right in the panel: material, thickness, total, a layer more or less. The panel says before the change how many elements it reaches and what stays in place, and offers "only this one". The message after it offers Undo; a refused thickness stays with the reason and the allowed range.
- Properties: with several doors, windows or components of one type selected, their family parameters are shown and changed together.
- An element of a linked file now says why it does not change here and what to do; before, commands asked to select something first. An imported shape says which command gives it sizes.
- Properties: changed elements of a family light up for a moment, a refused value stays in its field with the reason under it and the largest or smallest size that fits, and "Only this one" names the type it made.
- Properties: a family's own value typed for several selected elements goes to all of them in one undo step; differing values show as varying, and "+50" adds to each.
- Family parameters open at the type of the selected element, or of the row in the project browser, its sizes first. A refused size says why in its cell and names the size that fits; Apply marks the changed elements and offers Undo.
- Family parameters ask before pinned elements change: all, or without the pinned, which then keep their type. "Change them too" now works for pinned doors and windows; before, it was refused.
- Edit type: the message after Apply offers Undo.
- Types of columns, beams and braces: a typed material the project has is that material, such as your own "Steel", not the built-in one of the same name.
- Layers of a wall type that are moved, added or removed take along what is set on them by height: the regions, the turning at ends and openings, and the core. A copy of the type has them too. Before, they were lost or went to another layer. An import or the assistant that moves a layer and changes its material keeps them too, or says which layers lost their division by height.

### Rooms and materials

- Typing a room number that is already in use shows a warning beside it.
- Tables: paste, fill and import reach elements of every level.
- Importing a workbook no longer writes the row of a deleted element into a newer one.
- Material pictures are found after the project folder was moved with them. View filters follow a renamed or replaced material; one that no longer exists is named.
- Columns can be taken off the area of rooms with a switch. New columns have it on; columns of existing projects and imports stay as they are. The gross floor area in IFC still counts them.
- The room finish schedule lists walls gross, openings and net.
- The transparency of a material shows on walls, slabs and solids in 3D.
- Schedule filters are kept with a decimal point and shown with your decimal mark; filters in feet and inches and in small volume units are read.
- A new room takes the number after the highest one on its level: after 101 and 102 comes 103, and a leading zero stays.
- Rooms can be numbered in the order you click them, with a start number, a step and a prefix; the numbers show before you press Enter.
- A storey can be inserted above a level from its menu: the levels above move up with what stands on them.
- The level window lists the levels a new storey height moves.
- A gap that keeps a room open has a button that closes it.
- Numbering rooms passes over numbers held anywhere in the project, or on the level only if chosen, and continues a first number such as A-01.
- A dimension chain takes a curved grid line where it crosses a straight wall.
- What did not follow a changed storey height is named by its kind.
- A curved grid line can be drawn with three clicks: start, a point on the arc, end.
- A change of storey height now also names the curtain walls and ceilings that no longer fit it.
- A view filter or category setting that gives rooms a fill colour now colours them on the plan, on screen and in print.

### Services and structure

- Several pipes or ducts moved together keep their joins, and branches stay on a riser that moves with its column.
- Pipes, ducts and trays: pressing the tool's button again finishes the run, on the plan and in 3D; in 3D the right mouse button does too. The size and material used last stay.
- Footings, piles and steel joints go along when their column or wall moves to another level.
- Drains: the slope of one pipe can be given to its whole branch in one step; the branch and the outlet level are shown first, risers stay joined, and the invert levels of a pipe are in its properties.
- Services: before a change along a run is applied, the other levels it reaches are named.
- Pipes: changing the width or height of one or several pipes keeps a nominal diameter, the one with the nearest outer diameter, instead of dropping it.
- Ducts and pipes: the size of one run can be given to its line up to the next branch, or to the whole system; the runs are marked first, and one undo takes it back.
- With columns selected, the Footing button places footings under them, and the Beam button runs beams from column to column along a selected row, each in one undo step.
- With two columns selected, or two columns and the beams between them, the Brace button fills the field with one diagonal, a cross or a V in one undo step; the Truss button runs trusses over a selected row of columns. The pattern also applies to braces drawn by two clicks.
- The draft of a brace marks and names the column or beam each end will hold on to. A held end can be pulled away in plan, 3D and sections, and holds on to the next column or beam it comes to.
- Height grips in 3D and sections: top and depth of footings, strip footings and slab foundations, elevation and height of trusses, elevation of beam systems.
- Beams, braces, trusses, columns and footings can be drawn in a section, on its cut plane; points snap to the drawing, to level lines and to the axes of columns on the plane.
- Columns at grid intersections leave out crossings that already have a column, and keep the column type chosen last.
- The draft of a footing now stands under the column it will go to.
- Ducts and pipes: the system check names every change of size at a connector, also where there is too little room for a reducer, and one button puts the piece in as an ordinary run. Nothing is built by itself. Cable trays and conduits are treated the same way.
- Clashes: the way round a clash is drawn in plan and 3D before it is taken with a second press.
- System check: Show zooms to the run or device it names.
- Drains and vents of vessels for which no flow was given are named as such and are no longer reported as a fault.
- A conduit or tray too full is now named in the panel schedule. Devices hung from a ceiling move to its level with it. Planning the wiring again no longer adds a second riser beside one you moved.

### Massing and site

- Mass floors run again adds only the missing floors, and a face takes one wall, curtain wall, floor or roof. Demolished and future elements and those of other design options do not fill it.
- A typed value now sets the face split, curtain spacing, roof slope and swept blend section; forms on different levels can be joined.
- A refused form, join or element by face gives its reason in your language, and forms that do not touch are not joined.
- A crossing outline or a path that doubles back builds nothing. Terrains and pads that already cross stay editable, and a terrain file with such a boundary is imported with the place named.
- After a form changes, a message says how many elements made from it stayed where they were and offers to select them.
- Ground loaded from the map is placed in the coordinate system of the project, like the buildings around it.
- Terrain takes elevations above a kilometre again; joint angle limits take the degree sign, and a refused limit stays in the field.

### Ribbon, icons and type lists

- The icons of the program are redrawn in one style, as solid shapes, and are easier to tell apart at small sizes.
- The arrow beside a tool on the ribbon lists the types and families of the project, the last used first, each with a small picture; the names can be searched. Types of the country's library stand in the list too and enter the project with their first element. A tool folded into the list of its group or into "More" has the same list behind the arrow of its row.
- The search of commands and "Where is…" find a command by more everyday words in every language of the program, and by several words in any order. "Show" rings the menu at the end of the ribbon when a narrow window keeps the command there.
- Previous view: one command, in the View tab and as ZP, goes back to the place you stopped at before, in a plan, section, sheet, drafting view and 3D. The back button of the mouse does the same.
- The window can take half of a laptop screen, and at 150 % the whole of one, with the status bar in sight.
- Touch: a finger held in a view opens its menu and ends a run of walls, pipes or measures, as the right button does. In the touch density the small arrows of the ribbon are larger.
- Keyboard: the lists a narrow ribbon folds its tools into have access letters of their own, and a letter is the one printed on the key, on keyboards with swapped letters too.
- A tool keeps the type and the size you chose when you switch to another tool and back, also when the type is renamed meanwhile. After Undo of the first element of a library type the tool still draws that type.
- A type whose size is not known says which size its elements take; no size is read from its name.
- A typed railing height is listed under its own name, also when the project has a railing type of that name with another height.
- Pressing a button that opens a window no longer also says that nothing was changed.
- On windows from 1280 to 1600 pixels wide, widening the window no longer puts buttons of the most used groups, or Extrusion and Void extrusion, back into a list.
- In a narrow window, the commands of a folded ribbon group and of the "More" menu include the variants of split buttons and the commands behind the small corner arrows.
- On a narrow ribbon a command of a more important group gets its button before a less important group keeps rarely used ones.

## 2.1.5 (2027-01-01)

### What changes in existing projects

Opening a project does not rewrite it, but figures, drawings and results listed here can differ from 2.1.4.

- A schedule filtered, grouped or sorted by a column that is not shown now keeps that filter, grouping and order on sheets, in the project schedules window and in its XLSX file, so totals on sheets can differ from earlier prints.
- Schedules, estimates and area reports leave out design options that are not chosen; category totals do the same and also give roof, ceiling and stair figures.
- A parapet under a stair head steps down. A roof lining stops at the wall cores inside it. A thin covering no longer counts as the structure of a roof.
- Torsion of tubes and rectangular sections in the frame and bridge checks is calculated anew: thick walls are no longer rated too strong. Results made with an older method say so.
- German rules: the program no longer ships outdoor design temperatures, outdoor air rates and the minimum door height, as none was read in a free official source; existing German projects show these fields without a shipped value, so enter your own. Buildings generated anew use our own assumptions until you do (30 m3/h per person plus 2.1 m3/h per m2 of outdoor air, -15 C in winter, 32 C in summer), marked "please check".
- Automatic dimensions on existing plans now also include the openings of partitions. Hand-placed dimensions without a style and imported drawings already in a project look as before.
- Sections fill walls and slabs of other levels in the colour and hatch of their material.
- In projects with feet and inches, area and volume values typed by hand into your own parameters were stored as square or cubic metres. They now show their true size, about 10.8 times (area) or 35.3 times (volume) the number you typed: please check these values and type them again.
- Railings now have a bottom rail 10 cm above the floor, so railings in existing projects look slightly different and their volume is a little larger.
- Beams at columns: a beam that meets a column at a slant or on a slope now ends on the face of the column instead of square to itself, so it no longer stands in the column on one side and leaves a gap on the other. The volume stays the same for level beams centred on their line; it changes a little for sloping beams and for beams set off to one side of their line.
- Curtain walls: where the last field or row is too narrow for its mullion beside the edge mullion, only the edge mullion is built and the panels end at it; before, the two stood in each other and both were counted. This also holds for a grid line you placed that close to the end. Such walls get a shorter mullion length and a slightly different panel and glass area, and a panel or door in a field with no width left is no longer counted; panel types, doors and mullions you set there are kept and show again when the field is made wider. A panel that has no room is named in the warnings.
- Corners of walls of unequal height: two such walls nearly in line now end on a common mitre instead of leaving a small hole, and a thin higher wall on a much thicker lower one now runs through to its far face in full. At points where three or more walls meet nearly in line, the walls no longer stand in each other. Volumes and areas of such walls change slightly, also in existing projects.
- The notice about figures of an older version now also names small changes, from 0.5 % on or when the value shown changes, gives the sum of each kind before and after, and says when figures of curtain walls differ from those of the older version, also after the project was saved without the recompute.
- Windows at corners of walls: a window reaching past the end of its wall at a corner could be taken off the schedule volume with more than it really cuts; the volume of such walls can get slightly larger, also in existing projects.
- Stairs and railings: flights now meet a landing thinner than one riser, so the volume of such stairs grows by 4 to 5 %; stringers reach the landing; closed railings and railings that step up at a landing no longer count one post twice.
- Floors: two openings that touch in one corner are now both cut, so area and volume of such floors get smaller. Roofs with equal slopes over T and U plans have no doubled faces inside. Three or more beams meeting without a column no longer stand in each other, so their volumes change a little.
- A hipped roof with different slopes whose ridge almost vanishes now gives a closed body.
- Curtain wall figures change as soon as an old project is opened; beam figures change only after the recompute. Values set by hand stay.
- Family rules: a value that breaks a rule of its family is now refused with the reason; before, it was stored.
- A project upgraded by 2.1.5 no longer opens in 2.1.4 and older; those versions say so and leave the file unchanged. 2.1.5 keeps the previous version of the file as a backup when it upgrades it.
- Walls under a sloping slab are now measured to the slab, so their height, area and volume can be smaller than before.
- Fixed: when a storey's power was planned in parts, the later circuits could be left unconnected to their board (shown as not routed in the panel schedule); existing projects are not changed on opening, so delete that board's wiring on the storey and plan it again.
- Curved curtain walls with a short last field can have one mullion fewer, so their mullion length and panel area change when such a project is opened; straight curtain walls are not affected by this.
- The preliminary structural estimate takes the weight, sections and bars of a layered wall from the layer that carries it, so its results for such walls can differ from 2.1.4.
- IFC: models placed far from the origin, as with survey coordinates, are measured correctly now, so volumes there can differ slightly and cuts that were missing from the IFC file are written.
- IFC: columns, beams and braces now follow a site that another program has moved, when the file is read.
- IFC: properties without a set name, such as a note or a door's mark, are now written into the source IFC file; where two properties share a name, both are kept.
- Exports from the command line and by agents use the file extension of their format.

### Dimensions, tags and notes

- Dimension styles: text height, line ends, gaps, extension lines, unit, rounding and colour are one named style. Select several dimensions with Shift+click and style them together; a change of the style changes every dimension that has it, on plans, sheets, in print and PDF.
- A new dimension takes the style chosen last. "Outer dimensions" in the properties of a plan or section gives a style to the chains the view draws by itself. The assistant can set dimension and text styles.
- The text size of notes and spot marks is in Properties and can be kept as a text style.
- Tags can show several parameters in one or more lines, with prefix, suffix, unit and decimals, and are kept as tag types. They work in sections too. "Arrange labels" on plans moves tags not placed by hand clear of each other.
- Automatic dimensions include the openings of partitions, and a selected wall is also dimensioned to the nearest parallel grid.
- A text note or a table cell that is still being typed is kept when the project is saved or closed; before, it was silently lost.

### Walls, doors, windows and types

- The family parameters window now saves what its Parameters tab changes (values, formulas, new parameters), not only type sizes, and shows the saved sizes when reopened. A rename or a change of kind is refused and the window stays open. "Parameters" opens the family of the selected element.
- A changed width, height or sill of a door or window type now moves the openings that had the type's size, all in one undo step; an opening of another size keeps it, and a change that leaves a wall or meets another opening is refused. Projects are not changed on opening.
- Doors and windows can stand at a chosen depth in the wall, and the wall can overlap the frame. Quantities, 3D, sections and IFC follow.
- Type editor for walls, floors, roofs and ceilings: layers with material, thickness, function and hatch, reordered by drag, with a live section picture; fire and sound ratings, and a U-value calculated from your conductivities and surface resistances.
- Change host: move a placed family, door or window to another wall, floor, ceiling or roof, keeping its type, values and marks.
- Families can stand on a roof. New checks find walls standing in one place, a wall in a door opening, and bolts in a wall without a hole.
- Ceiling tile grids with whole and cut tiles counted, and your own area schemes with drawn areas and sums by storey.
- Moving many walls on a large level takes seconds instead of minutes.

### Levels, views and sheets

- A copy of a sheet made by a drawing set, or a new sheet made from one, stays when the drawing set runs again.
- Level window with a reference level, storey heights and plan sheets in the same step; several levels move as one operation and walls, rooms and stairs follow once.
- Dependent views: parts of one plan with a region of their own that share its scale and annotations. Annotation crop lets notes and dimensions stand past the crop region.
- Masking regions lie under dimensions and tags. Sections, elevations and plans come onto a sheet at their own scale. Imported drawings start pale and are listed as underlays.
- Sheet numbers follow your own pattern, with a check for duplicates and gaps. DWG layer names, colours and weights are yours and kept in the project.

### Schedules

- Project schedules: Save, Apply and closing the project no longer drop edited cells that could not be written; they stay until they are.
- Doors and windows name the rooms they lead from and to; cells can be coloured by a condition; elements of linked models can be listed. A total over blank cells names the rows it covers.
- Project parameters have a formula, a default value and a tooltip, and the types angle, material and reference.
- Clicking into a schedule cell and leaving it no longer rounds the stored value.

### MEP and IFC

- Footings and piles read from an IFC file keep their GlobalId, name, tag and property sets when exported again.
- Pipes, ducts and trays: end height, slope and connected parts in the properties; size from flow and allowed speed or pressure loss.
- Pipes, ducts and cables follow levels, ceilings and slabs that move.
- Reading a changed IFC file again keeps a changed door or window filling and pipe connection; conduits stay conduits, cable trays are cable carriers and ducts keep their outer size.
- A wall, slab, column or beam cut by a void form or a joined element is cut in the IFC file too: the cut is an opening with the exact body, and net quantities follow.
- Saving back into a source IFC file writes changed door and window types and edited mass forms.
- Automatic services keep room for the power riser and the trays of every cable in buildings with several floors.

### Assistant and families

- The assistant works with rooms by their windows and doors, can be undone from the chat and reports counts as they are.
- Changes made by hand stay when the assistant revises a building.
- Family tools name sizes and outlines, and refuse a change that would turn a body inside out.
- The family library makes an element from a description: from its window, every type picker and the selection.
- Family library: a double click on a card, or dragging it to the plan, places the size chosen in the details, not always the first one.
- An assistant's export or save that wrote nothing is reported as an error, and lengths are answered with their unit.
- "Apply draft" from the command palette or the badge over the drawing did nothing while the chat card was folded. It now opens the card and shows the draft; choose it again to apply.

### ERP link

- A tab of its own: what changed, element by element, before sending; prices, works, documents and the effect on schedule and purchasing. A send whose answer was lost is never made twice.

### Recovery and stability

- Two windows open at the same time can save their interface settings at the same moment without an error message.
- A damaged, emptied or missing project offers its kept versions, and the next start says when the last session ended unexpectedly.
- Exports of meshes, schedules and BCF and checks of large models run in the background with Cancel.
- Fixes for crashes in empty tables, narrow 3D views and very long search text, and for half-written files on a full disk.
- Imports of drawings, models, IFC, BCF and workbooks keep to limits, so a huge or damaged file is refused instead of using up the memory.
- A background job that fails is said, instead of a loading card that turns for ever.
- Imports, the realism check, saving and opening large projects with many rooms are faster.

### Browser, install and interface

- Browser version: a kept copy of your work is removed only if it is damaged; one saved by a newer version stays.
- Column headers of a schedule are no longer cut short by the edge of the window, and open whole.
- Browser version: files open and save in every window, saved projects and IFC match the desktop, and the online demo opens offline after one visit.
- Windows installer (unsigned, per user) with icon and languages that asks to close a running program; disk images for Mac (beta); Linux AppImage for x86_64 and aarch64.
- Enter presses the focused button, walk keys work on every keyboard layout, the window returns to its place on monitors of different scaling.
- Clearer wording of building terms in many languages.
- With a door or window selected, the ribbon tab is named after it and offers Edit wall, Distribute and Demolish; the right-click menu can flip it.
- A 3D tool pressed from the plan opens in 3D, and a drawing tool started over a sheet opens the view it draws in; before, both did nothing you could see.
- With a duct or pipe run selected, the fitting window button is on the ribbon. A refused group edit keeps its list.
- At start, OpenConstructionDesign asks GitHub at most once a day whether a newer version is out; before, it asked for your permission first. No version, system or project data is sent, and you can switch the check off in Settings. If you already switched it off, it stays off.
- Reinforcing bars go into OBJ and GLB files only when asked for.
- A very large selection in 3D is highlighted instead of outlined, and schedules on small windows still show rows.
- A drawing set asked in a language keeps it on its own sheets and in the CAD export; the project keeps its language.
- Browser version: the first view and the demo appear sooner.
- Linux: --safe-graphics draws in software with OpenGL too.
- Zoom in and out have their own icons, and their keys show as + and -.
- A Feedback button opens a window with the community and GitHub forms.

## 2.1.4 (2026-12-28)

### New

- A saved picture of the 3D view: in the view properties, "Camera and render", "Save picture" writes the view as it is now into a PNG of the width, height and resolution set there, in the background, with its stage and Cancel. It hides what the view hides. Pictures made from the command line show the linked models too, and end with the reason if one does not finish loading.
- A click in 3D picks an element of a linked model, read only: the status line names it, and Hide and Isolate work on it. What is hidden there is also left out of the plan and gives no snaps. A click on a linked model no longer switches the current level.
- Rules for the gap between two elements: with two elements selected, Properties shows the free distance and lets you ask for at least, exactly or at most a given gap. The 3D view draws the gap while a part is dragged, the status line names a broken rule and the Checks tab lists all of them. Copies of both elements keep the rule; otherwise the program says how many rules were not carried over.
- Preliminary check of steel joints with the forces of the frame calculation and the design strengths you enter; none is built in. It covers foot plates, pinned joints, rigid end plates and the bolts of gussets. It is not a proof of the design and names what it does not calculate.
- Walls standing on a floor move with it when its height changes, and so do columns. A new floor drawn along walls follows them, and "Link edges to walls" does the same for an existing floor.
- Size arrows in 3D: every side of a plate or other straight-sided solid, the thickness of a connection plate, and the width and depth of a rectangular beam.
- A saved 3D view can be renamed in the list of views.
- Walking in 3D starts at eye height on the current level.
- Settings, Precision: the number of decimals of metric lengths can be chosen.
- A room that is not closed shows on the plan where its walls would have to meet.
- History rows name the elements a step touched and how many.
- The checks find a wall standing in a door or window of another wall.

### Walls, roofs and quantities

**Quantities of existing projects can change**, mostly when the wall, roof or slab concerned is next edited.

- A sloped slab with nothing above it is a roof for the walls under it. Slabs sloping up to 5 %, ramps, raked floors and slabs that walls stand on stay floors.
- A curtain wall higher than the roof over it follows the slope of the roof.
- A leaning or tapered straight wall under a roof ends where it meets the roof as it leans.
- An arc wall under two roofs of different height steps from one to the other instead of rising in a ramp.
- A roof that only leans on the facade of a higher building no longer cuts the facade.
- A wall at the edge of a lower roof, under a higher one covering both of its sides, goes up to the higher one; a wall passing under a roof opening follows the roof across it.
- Walls beside a roof are trimmed at once after copying walls or editing a shell roof, and a wall piece running out from a house is no longer brought down to a canopy beside it without cause.
- A column or opening in the piece between three or more walls is taken from the wall that owns it, and the IFC export writes that piece. These volumes change with the first recalculation.
- A door or window that reaches past a corner or a T into the next wall is cut from that wall too, once.
- A window or door above the top of its wall is told right after the change that causes it, with how much to lower it.
- Energy model files carry walls under a sloped roof up to the roof.
- Energy files (gbXML and IDF): a room under a gable or hip roof, with its outline corners level under the roof (e.g. one room from eave to eave), was written with a flat ceiling; it now has the sloped roof surfaces and gable walls, and its volume reaches up to the roof.
- One undo of a copied wall also takes back the profile of the copy.

### Views and editing

- 3D: the hand and zoom buttons, the mouse hint, the section box arrows, the tool options and the view cube no longer cover each other, and the name under the pointer has a background.
- 3D: the right click that ends a chain opens no menu, a value typed during a drag stands in the dimension itself, and a press on a selected element shows no snap mark until it is dragged.
- A command that does nothing in 3D says why.
- A view that the user has moved is no longer refitted while the model loads, and hiding during loading keeps the fit.
- Behind a section handle nothing is highlighted or offered.
- Family preview: the wheel zooms, the middle button moves, a double middle click fits.
- Select all takes the annotations of the view on screen; on a section it takes what the section draws. Delete removes selected annotations together with rooms and other elements.
- One Warnings window shows errors and warnings; the status bar counters open it.
- The recent commands strip no longer covers the Chat input or the hint of "section on a face".
- Two-letter commands are recognised also when the screen is busy.
- Saved selection sets and 3D views remember structural elements by their kind; an older version leaves such elements out of a set and shows them in a view.
- Properties: long values and type names are no longer cut, door and window types name their family in the interface language, as does the message on a dragged opening.
- Ribbon: in a narrow window rare groups give way to the main commands first.
- Duplicate type asks about unsaved edits first. The IFC and RVT default-program switch shows the real state of the system.
- The recovery banner no longer covers the ribbon, the Recalculate button is no longer cut, the Keys window records while asking about a swap, and a section's visibility settings offer only what it draws.

### Saving and recovery

- "Save copy" no longer overwrites a project that is open in another window, and no longer freezes the window when another program holds the file.
- A recovery copy older than its project file opens as a new project instead of replacing the later file.
- A version of the project file written by another program, such as a sync client or another computer, is copied beside it before Save overwrites it, or into the program's data folder if that folder does not take the copy; the message gives the full path, with Show in folder. If no copy can be made, the file is not overwritten and "Save as" is offered.
- Linux and macOS: Save no longer overwrites a read-only project file.
- A save that fails while the window closes keeps the window open: try again, save elsewhere or close without saving. Closing during a long job asks: wait, cancel the job or stay. A missing folder is named.

### Speed and memory

- After closing a large project its memory is released: in our test on Windows, with 92,000 elements opened in 3D and closed five times, the program ended at about 350 MB instead of about 900 MB.
- Large IFC exports and saves into the source IFC need less memory.
- Large models whose walls do not touch export to IFC much faster. In our test with 100,000 separate walls on Linux, export fell from 182 to 12 seconds, writing one moved wall back into the source IFC from 189 to 19 seconds, and saving into the source with a tenth of the walls edited from 199 to 28 seconds, with peak memory down from 1143 to 770 MB. Models with this many joined walls were not measured.
- Selecting many elements is much lighter on imported models.
- Nothing hidden or selected carries over into the next project. New, Open and Close ask about an unfinished family edit.
- Without a graphics card the app starts faster. In the browser the generator can be cancelled between variants, and the mouse wheel counts correctly.
- While the AI assistant drafts a large change, its preview is redrawn less often and holds the app much less.

### Generator

- The opening over a stair ends at its top step.
- Kitchen appliances and small rooms are no longer left without power.
- The layer to falls of a flat roof is named a screed and is no longer counted as concrete.

### Right-to-left languages and texts

- The start page, form rows, command search, list marks and key names are laid out from right to left in right-to-left languages (Arabic, Hebrew, Persian and Urdu), and long words wrap inside their box.
- The question before the AI assistant gets a picture keeps "Allow" waiting until every line has been readable.
- The AI panel's privacy line names everything that is sent to a cloud service.

## 2.1.3 (2026-12-27)

- The letters of a two-letter command no longer reach the tool it starts: WA draws a straight wall, and CM, CW, RM and WR leave no letter in the typed length.
- A pinned fixture stays where it is when a generated house is revised, and the rest is revised.
- Changing the storey height of a generated house keeps the fixtures that the new plan still has instead of deleting and redrawing them. The reply names the notes and properties you added to an element that does go.
- The section box now cuts the model in the browser edition too. Its six arrows are larger, are drawn over the model and keep apart from each other, so each face can be pulled with the mouse, and a hint says when the box does not cut anything yet.
- Undo of one step with several edits now restores the old values exactly; before, a renamed material could keep its new name in wall and floor layers and quantities, and levels tied to each other could stay at their new height.
- A distance typed with a minus during a move in 3D goes the other way.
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
- The 3D wall, floor, column, beam and roof buttons on the Modify tab create elements on the level plane.
- **Families are shown where they are placed.** The Window, Door, Component, light, plumbing, air terminal and equipment tools open a list with a picture of every family that fits, the built-in ones and those of "My library", with search and the sizes of the chosen one. A family is added to the project when it is placed, and one undo takes both back. The same list changes the type of a selected element, and the menus of the Window and Door buttons show it too.
- A plan no longer shows the constraint marks of walls it does not show (another storey, hidden, outside the view range or the crop region); a click there could delete the constraint.
- A plan shows the constraint marks of the selected walls and of the wall under the pointer only; "Constraint marks" in Visibility/Graphics shows all marks of the storey. A mark removes its constraint only on a wall that is already selected, and only when the click is on the mark itself; a double click on the wall keeps it. Marks of a selected wall move along it, clear of the temporary dimensions and room labels.
- Walls that run through each other are no longer counted twice: quantities, 3D, plans, sections and IFC export give the shared space to one wall. The layer of higher priority stays, then the higher wall, then the one drawn first, over the height both have. Wall volumes of such projects become smaller. Walls taken out of the joints, leaning walls and stacked wall types are not cut.
- Where three or more walls meet at a point, the piece between them follows the raised or lowered bottom of its wall, and under a lined roof the top of its layer. Net wall volumes at such points change slightly in existing projects, also where no walls cross.
- An opening in the wall that stays is open through the wall it crosses; an opening in the other wall no longer cuts the one that stays.
- Where two walls of different heights meet at a corner, the higher one now runs through it and the lower one ends at its face. Before, the higher wall had a notch above the lower one. In existing projects the plan area, volume and weight of such walls change by half a corner each.
- A schedule saved as CSV or copied to the clipboard holds its numbers in full, as the workbook does. Before, areas, volumes and weights were rounded to the decimals of the window. Lengths in feet and inches stay as written there.
- The 3D view no longer offers picture width, height and resolution, which no export read.
- **Side areas of walls under a roof get smaller in existing projects.** The side area is now the area of the built wall, under its trimmed top and above a raised bottom, in the summary, the wall schedule, the estimate, the elements for the ERP, the IFC quantities and the answers of the assistant. Before, it was the length times the drawn height, up to several times too much for walls drawn high and trimmed by the roof. An opening is taken out only where it lies inside the wall. Check estimates that price such walls by area. Walls without a trimmed top or raised bottom keep their numbers.
- The wall schedule shows the real height of a trimmed wall, member sizing takes its real weight, and the building height in the building data and in the description is that of the built walls and roofs.
- **The area of walls in the quantities summary of the workbook (xlsx) is now their side area without openings**; before, it was the area they take in plan, about a fifteenth of it for a common wall. A book exported by an earlier version lists these cells as differences when it is imported; nothing in the project changes.
- The volume of a stair counts its landings, stringers and post once in the stair schedule, in the elements for the ERP and in the volumes of a demolition phase; before, they were added twice, which doubled a spiral stair. These volumes get smaller in existing projects. IFC, the quantities by material and the drawings had the right volume.
- IFC: the gross volume of a wall with a trimmed top or raised bottom is that of the built wall. Before, it came from the drawn height, and on gable walls it could be smaller than the net volume.
- **Net volumes of walls with columns change in existing projects, and with joined columns they get larger.** A column joined to a wall was taken out of the wall's volume twice; now it comes off once, joined or not, and only up to the trimmed top of a wall under a roof, in the schedules, the estimate, the workbook, the elements for the ERP and IFC. The figures change with the first recalculation or edit.
- **A wall joined with a beam, a slab or another element keeps its real shape in existing projects.** Its core under a lined roof ended at the lining, and a raised or lowered bottom was ignored, so its 3D body was wrong and its net volume slightly off. The volume now also follows when the slab under the wall gets a slope.
- A schedule on a sheet that names no level now lists the same level in the app and in `ddc`, whichever level is open, and its title says which; component schedules list all levels.
- A colour set on a material now shows in 3D on walls, slabs, ceilings, roofs, stairs, columns, beams and railings, in the shaded styles too, and in glTF export. Ducts and pipes keep their system colour.
- Start screen: cards of projects that are missing or not reachable no longer lie on each other, and their buttons no longer cover the line that says what is wrong.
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
- The ribbon uses the width it has: a group folds only when it does not fit, opens again as soon as it does, and rare commands go into "More" before the main ones. The Systems tab also shows openings, levels, checks and views.
- A clash jog is applied only when it leaves fewer clashes and runs into nothing new; moving a riser moves the whole column, which stays vertical.
- IFC: duct and pipe fittings carry ports and join the segments through them.
- The assistant's check results count clashes by pair of kinds, list them by cause and page with `offset`; a generated project reports the air flows and service clashes of the built model.
- Before the first picture of your model goes to an address or a connected AI program, the assistant asks in a window of its own. The address can be read in full and messages do not cover the question. Without your answer no picture is sent; the answer is kept for that address in all projects.
- Taking back the permission for pictures of the model ends the open talk with the assistant, also when it is taken back for one address or in another window, so pictures sent earlier do not go out again. An open draft of the assistant is dropped with the talk; what you have typed stays.
- The assistant refuses a family value that breaks the family's own rule, no longer reads one new element of a plan as another of the same number, and names the drawings of a large project in its answer.
- Texts of several paragraphs in a drawing become notes with the same line breaks.
- Browser editor: changes that the checks before saving to the server refuse are kept in the browser too, so they are there again after a reload or a closed tab. When a project is too large for that copy, the page says so.
- The online demo has a new loading screen: step, megabytes, percentage and time on one bar, Cancel and Try again, light and dark, and it fits a phone.
- Browser editor: a computer with a mouse or trackpad edits at every window size, browser zoom and display scaling; before, a window under 900 pixels wide opened view only without saying so. Tablets and phones without one still open view only, now with a line that says so and an "Edit anyway" button.
- Ribbon in a narrow window: the "More" label no longer runs into its arrow, and a group with one or two small buttons stands in the middle of the band.

- The standard mouse scheme follows the usual mouse controls of BIM programs. Shift with the middle button orbits around the middle of everything selected, or of the visible model when nothing is; "orbit around the centre" switches to the point under the cursor. Ctrl with the middle button zooms, the grabbed point stays under the cursor while panning, and a double middle click shows the whole visible model in every view. Over a handle of the selection or of the section box in 3D the wheel, the middle button and Space with the left button now move the view as well.
- One wheel notch is the same zoom step in 3D, plan, section, sheet, family and print preview, on the desktop and in the browser, without smoothing; touchpads keep their fine zoom.
- Working without a mouse: the keys + and - zoom in 3D, plan, section and sheet, held down they go on, and Alt with them zooms while you type a length. In 3D the arrow keys turn the view, Shift with them moves it, and there are + and - buttons at the edge. A new Touchpad setting, off at first, makes two fingers move the view on every system, a pinch zoom and Alt with two fingers turn it; while it is off, touchpads and wheels work as before. The zoom commands are in the command list, and their keys can be changed.
- Ctrl adds to the selection and Shift removes from it in 3D, plan, section and sheet. A section has a selection frame and Tab for elements that lie over each other. The selection frame in 3D follows the filter of the status bar, and `F` shows everything selected. The game and the old scheme are unchanged.

### AI agents (MCP and `ddc`)

- `ddc mcp stdio` works with no editor window: it serves the whole tool list on a copy of the project, answers the handshake before the project is loaded, saves changes by itself, never over an existing file, and does not save a mass deletion.
- Over MCP without a window an agent can take plan and 3D pictures, export IFC, PDF, XLSX and energy files and save the project.
- `ddc deliver` hands over one project file and the named exports into a result folder, all or nothing, and names the views to look at. A project that fails its own check is not handed over; `ddc check --pictures` draws the same views.
- `ddc guide` explains how an agent connects, builds, looks, checks and hands over; the download carries it as AGENTS.md.
- Refused tool calls show a shape that is accepted. An opening sized in millimetres is answered with the value in metres, a pattern spacing may be a plain length, check results can list errors or warnings only, and a room made without a number gets the next free one.

### Realistic view

- Material pictures now wrap round upright round bodies (columns, pipes, towers, domes, arc walls) by arc and height, and are blended by direction on other curved faces. **Existing projects look different there on purpose:** the stretched stripes and hard seams of the old projection are gone. Flat faces look as before.
- View settings: haze by distance and by height, ripples on water, and optional relief and roughness pictures per material. All are off unless set; old files look as before.
- On Windows without a graphics card, turning a shaded view at the Balanced level is faster in models of about 20,000 elements, because sun shadows that did not change are kept. In models of about 100,000 elements it is slower than in 2.1.2, while more of the model is shown during the turn; the complete picture appears much sooner after opening the view. While the view turns, shadows close to the viewer can lag behind; they are exact again as soon as it stops. Scenes with trees do not gain from this. At the Balanced level, a still shaded view is no longer redrawn once it is finished. Trees in a still view come to rest; they move while the view turns.
- After a reveal has played, the sun shadows now match what is shown, even when the camera has not moved.

### Families

- A door or sliding part with a joint can be moved to look at it: a slider with limits and a typed value in the family editor and in Properties, a handle in 3D, and Play. It is a preview, with contacts from the last path check marked, until "Set as position" saves it on that one part. While shown moved, the part is drawn over the model: what stands in front of it does not hide it.

### Scripts

- Running a script again with new values now updates the walls, doors, windows, rooms, roofs, family instances, pipes and ducts it made instead of adding them a second time: they keep their ids, locks and notes, new ones are added, and the ones the script no longer makes are listed before they are removed. A wall or door you changed by hand is left as you made it, and a wall carrying your own door or family is not removed. A pipe, duct or device joined to something you drew is left where it is. A script made with an earlier version cannot be rerun over its walls and doors: run it again as a new one and delete the old elements.
- **A body cut or joined by a script shows and counts only the result.** Before, its parts were drawn, exported and counted beside it, in existing projects too. The parts stay in the project: the properties of the result lead to them, and the result follows their edits. Moving the result moves its parts; deleting one part leaves the result as it is.
- A script can turn any body in any direction, and a turned extrusion can cut: a window in a wall no longer has to be drawn upright.
- Revolved, swept and lofted bodies can cut and be cut, in any direction. A cut that would remove nothing is refused.
- Running an earlier script again can give a different body than before. Tilting a sweep along straight segments now turns its cross-section with it, and turning a sweep that has a leg straight up or down now turns the cross-section too (before, the section stayed facing the x direction).
- A revolve whose axis leaves the plane of its profile by up to 0.2 mm is accepted and the profile is laid through the axis; before it was refused.
- Saved projects do not change when they are opened: bodies are stored as built, scripts are not run again.
- A project holding a tilted loft of three or more sections, a tilted twisted upright sweep, a cut made with a revolved, swept or holed body, a revolved or swept mass form, or a body whose edges a script chamfered or rounded, cannot be opened by 2.1.2 and older; all other projects still open in 2.1.2.
- A script can chamfer or round the edges of an extruded form (`chamfer`, `fillet`).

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
- Importing a file again no longer slows down with the square of the number of elements.
- A flat or vaulted roof, a roof with openings or dormers, a joined roof and a roof with skylights now come back as such from our own IFC file.
- When the roof body in an IFC file differs from the roof our properties state, the body is kept and the import says so.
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
- Reading the same IFC file again no longer resets a door or window type that was changed in the project.
- In projects from 2.1.2, the first import after the update keeps the project's door and window types and reports where the file names another.

### STEP exchange of families

- A family's extrusions and revolutions leave STEP export with true circles and arcs, and its round holes, countersinks and straight pockets as analytic faces. A body that cannot be written exactly is written from facets, and `ddc family-export` says which and why.
- STEP and glTF export of a family now cut its voids out of the bodies; before, they wrote the bodies whole.
- A component imported from a STEP assembly places every part where the assembly puts it, each use of a part once.

### Building services

- A radiator or other piece along a wall now stands where its pipes can rise to the mains past doors and windows; a room where none can is named in the reply.
- The reply of the services layout tells the site connections before its long lists.
- Where a main from an air unit finds no way for all its grilles or diffusers, a square section is tried as well; air that still does not arrive is named in the reply by room, with the volume and the reason.

### Exported files, rooms and pictures

- Files written by the command line for other 3D programs (OBJ, STL, STEP, DXF, 3MF, GLB) now hold every body of the 3D view: footings and other foundations, braces, trusses, stairs, railings, ramps, roof edges, panel systems, shells, terrain, components with the doors and windows built from them, and pipe fittings. What a file still leaves out (leaves and panes of plain openings, reinforcement) is named when it is written.
- The picture drawn by the command line shows the whole project: slabs, roofs, stairs, structure and everything else on all levels. Before, it showed only walls and their openings on one level. While a large building is being drawn, the command says which floor it is at.
- A tall building with many columns and beams is built in 3D and in the picture of the command line much faster: they are worked out once for the whole building, not again for each column and beam.
- An IFC export and a save into the original IFC file name every wall, slab, roof, column, beam and curtain wall that stands whole in the file although a void form or a joined element cuts it in the project. Before, the cut was left out without a word. The assistant's IFC export passes on everything the file lacks too.
- Mass forms are written to IFC with their body and name, as marked proxy elements. Opening such a file here makes them mass forms again; proxies of other programs are read as before. Conceptual masses carry no quantities. A mass that another element cuts, or that another program moved or reshaped, comes back as a plain body, and a note says so; opened again without the cut, it is one mass form, not two elements.
- **A new mass form is saved into the original IFC file it was added to.** Before, the save left out every new mass form without a word, cut or not; the project kept them. Save such a project into its IFC file once more. The save cannot add mass forms to an IFC2X3 file: it names each one and writes everything else. Mass forms keep the GlobalId of the file on export.
- The list of what a save did not write names the element by its number; for walls, slabs, rooms, mass forms and some others a click selects it.
- An IFC export names every element it leaves out, also when it is started from the command line or for publishing. Before, only the save window listed them.
- A leaning or tapering wall leans in exported 3D files and in sections and elevations, with its doors and windows. Before, it was written and drawn upright.
- The volume of a room under a sloping, dormer or curved roof now ends at the underside of the roof; before, it was the floor area times the room height and went through the roof. Such volumes become smaller in schedules, reports and exports, and everything counted from them, such as the ventilation air of a room, changes with them; in IFC the space has the same body and the same volume. The floor area stays the full area. An existing project shows the new volumes as soon as it is opened.
- The wall area of a room under a roof in the finishes schedule now ends at the underside of the roof; before, it was the perimeter times the room height. Such areas become smaller, also in existing projects.
- The browser edition fetches its emoji font only when a text first needs it; if that fails, it asks for it again. A new issue or problem report opens at once meanwhile and says when it has no picture.
- In a section, a cut column, beam, roof, stair, solid or imported body hides what stands behind it. Before, lines behind it were drawn across its cut face.

### Known limits

- Where two roofs overlap and are not joined, the lower one ends the room, even where it runs on inside the house.
- A vaulted roof, or one with skylights or openings, in a file written by 2.1.x now comes in as an editable mesh with a warning: such files do not state these parts.
- In projects from 2.1.2 or earlier where a new element took the number of a deleted imported one, not every mix-up can be told apart afterwards: an imported element edited there may no longer follow its IFC file, the next import can still change a grid, zone, room separator, system or mesh that was drawn there, and rolling back an old AI step that deleted a mesh or grid brings it back without its link to the file.
- In a generated school with several wings, the two stairs of a side wing can stand next to each other. Check the second way out of that wing.
- When a house revision removes one of several doors or fixtures of the same kind in a wall or room, a note or property can move to the neighbouring one. Check notes there after a revision.
- A pinned opening that no longer fits its wall still stops a house revision, with the reason.
- If you withdraw the permission for pictures while a connected AI program is waiting for a picture, that one picture can still be sent.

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
- Screenshots and automatic pictures of the model go to the assistant only after your consent, and pictures to a connected program only after your saved consent. Correction: the pictures of plan, 3D and sheets that the assistant asks for are sent once sending to that address is allowed.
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
