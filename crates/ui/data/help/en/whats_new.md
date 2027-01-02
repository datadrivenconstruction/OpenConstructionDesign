# What's new

## 2.1.6
- AI assistant: Choose for each project which kinds of elements the assistant and agents may change. A large deletion is confirmed by a person, and a step that leaves walls in one another or a room open says so.
- Saving and working together: Text still typed in a field is kept on save and close, drafts come back after a crash, and while a colleague has the file open you can work in a copy of your own and bring your changes in with a preview.
- Stairs and ramps: Steps and headroom show before the last click, handles change the size in plan and section, and a stair that cannot be built says why and offers a repair.
- Curtain walls: Drag grid lines and lock them, merge cells into one door or window that keeps its name and swing, also after IFC.
- Plans and dimensions: Automatic dimensions stand in even rows, tags take furniture, and the new Survey point tool gives points their real easting, northing and height.
- 3D view: Elements drawn on a raised plane stand at its height, a move shows what goes along, and hidden elements and the section cut stay when you change the level.
- Project browser and types: Search with several words, drag families and types onto a view, keep favourites, and see both types side by side before you replace one.
- Sheets, IFC, DWG and PDF: A DWG layer for each category, colour, greyscale or black and white printing, and changed IFC files keep your zones and circuits.
- Existing projects, figures: Rolled steel sections weigh a few percent more, and some wall corners, niches, round windows and room finishes give other areas and volumes. Values in exported IFC files can differ from earlier ones.
- Existing projects, views: In a project turned to true north the sun and shadows follow it, and doors and windows outside the cut of a plan are dashed or left out. Compare drawings with the issued ones.

## 2.1.5
- Dimensions, tags and notes: Named dimension styles and tag types. Tags can show several parameters, and Arrange labels moves overlapping tags apart.
- Walls, doors and windows: A depth for doors and windows in the wall, a type editor with a section picture and U-value, and Change host to move an element to another wall, floor, ceiling or roof.
- Levels, views and sheets: Levels with plan sheets in one step, dependent views, annotation crop and your own sheet number pattern.
- Schedules: A filter, grouping or order by a hidden column now stays on sheets and in the XLSX file, and design options that are not chosen are left out. Totals can differ from 2.1.4.
- IFC: Voids cut into walls, slabs, columns and beams are written to IFC, with net quantities.
- ERP link: A tab of its own shows what changed before sending.
- Recovery: A damaged, emptied or missing project offers its kept versions.
- Calculations: Torsion of tubes and rectangular sections is calculated anew, so thick walls are no longer rated too strong.
- German rules: Outdoor design temperatures, outdoor air rates and the minimum door height are no longer shipped. Enter your own values.
- Speed: Moving many walls, imports and opening or saving large projects are faster, and long exports and checks can be cancelled.
- Browser and install: The browser version opens and saves files in every window, and there is a Windows installer.

## 2.1.4
- 3D picture: The 3D view can be saved as a PNG with the width, height and resolution set in the view properties.
- Linked models: A click in 3D picks an element of a linked model, read only; Hide and Isolate work on it.
- Gap rules: Two selected elements can be held at a minimum, exact or maximum gap. The checks list every broken rule.
- Steel joints: A preliminary check with the forces of the frame calculation and the design strengths you enter. It is not a proof of the design.
- Floors: Walls and columns standing on a floor now move with it when its height changes.
- Walls and roofs: Walls under roofs and sloped slabs end correctly in more cases. Quantities of existing projects can change, mostly when the wall, roof or slab concerned is next edited.
- Saving: A project file changed by another program is copied aside before Save overwrites it, and Save copy no longer overwrites a project open in another window.
- Closing: A save that fails while the window closes keeps the window open, and closing during a long job asks what to do.
- IFC and memory: Large exports need less memory and are much faster where walls do not touch. Closing a large project releases its memory.
- Energy files: A room under a gable or hip roof, with its outline corners level under the roof, is written with the sloped roof and gable walls.
- Warnings: One window shows errors and warnings; the counters in the status bar open it.
- Right to left: The start page, form rows and command search are laid out from right to left in Arabic, Hebrew, Persian and Urdu.

## 2.1.3
- Loads: Loads entered on a filter now count when members, footings and reinforcement are sized. Before, they were left out without a word. Run the sizing again; an engineer must check sizes from earlier versions.
- Long walls: Every floor a long wall passes under or over now counts its load along its length. Run the sizing again.
- Quantities: Walls that cross are counted once, and side areas of walls under a roof end at the roof. Figures in existing projects change, most get smaller; walls with joined columns get larger volumes.
- Mouse: Shift with the middle button turns the view around the selection, Ctrl with it zooms, a double middle click shows the whole model.
- Grid lines: Moving a grid line takes the beams, braces, trusses, decks and free footings on its crossings along.
- AI agents: An agent can build, look, check and hand over a project without an open window.
- Scripts: Running a script again updates what it made instead of adding it a second time. What you changed by hand stays.
- Families: The Window, Door, Component, light, plumbing, air terminal and equipment tools show a picture of every family that fits, with search and sizes.
- Materials: The material card takes stiffness, Poisson's ratio and yield strength with their source.
- Realistic view: Material pictures wrap round columns, pipes and domes without seams. Existing projects look different there on purpose.
- IFC: Importing a changed file again keeps deleted elements deleted and links in place, and undo takes the whole import back.
- Older versions: A project with certain turned script bodies cannot be opened by 2.1.2 and older. All others can.

## 2.1.2
- Spikes: Straight walls under a pitched roof no longer shoot up in thin spikes at their ends and around windows; no edit is needed.
- Walls under roofs: Straight walls that meet at a corner under a pitched roof follow it to the outer edge of the corner.
- Existing projects: Opening a file changes no wall top. Move the wall or change its roof to get the new top; one undo takes it back.
- Thick walls: A straight wall thicker than the pitched roof above it no longer comes out of the roof on its low face.
- Inner walls: The free end of a straight inner wall that runs out from under a pitched roof now follows the roof. Where a door, window or opening in the part outside the roof would no longer fit, that part keeps its height.
- Gable side: The top of a straight wall running past the eave in line with a gable wall now comes down to the height of the roof edge in the usual cases. Existing projects: change the roof's "Offset from level" and set it back by hand, not with Undo. Where a door, window or opening in the part outside the roof would no longer fit, that part keeps its height.
- Walls at the roof edge: A straight wall touching the edge from outside is trimmed when it or the roof is drawn or edited, if its house stands under that roof. Fire walls and parapets stay. With a door, window or opening that would no longer fit, the whole wall keeps its height.
- Moved walls: Moving a wall under a finished roof trims the walls that follow it again.
- Parapets: A parapet higher than a flat roof keeps its height when the roof is drawn to its axis. Existing projects: change the roof's "Offset from level" a little and set it back by hand, not with Undo.
- Copings and pipes: Copings and rainwater pipes no longer float above a pitched roof whose walls it trims.
- Model check: It names a straight wall that rises above the roof it is attached to.
- IFC: A wall under a pitched roof keeps the slope of its top in the corners when the project is exported to IFC and read back.
- Many walls: Calls of the assistant and of connected AI programs are faster on a level with many walls.
- Small parts: Without a graphics card, the live view draws edges of repeated parts smaller than two pixels on screen with fewer lines.

## 2.1.1
- Check sizes from 2.0.7 to 2.1.0: Members, foundations and reinforcement sized with these versions could come out too small. The update changes nothing in your project: delete the old foundations and reinforcement, run the three sizings again and have an engineer check the result.
- Typed numbers: In languages that write 1.234,5, a typed 1.200 mm could be stored as 1.2 mm; it is now 1200. Values saved earlier stay as they are, so check sizes typed this way.
- First start: Choose how you want to work: with AI, BIM by hand, simple 3D or 2D drafting. My setup brings back your own panels and mouse.
- Mouse and panels: In the standard navigation the left button selects, the middle one pans, Shift with it orbits; the old scheme stays in the settings. The project browser and properties dock at a side, at the bottom or float.
- Editing by hand: Dimensions, tags, level marks and grips are moved by hand, with keys and a menu. A project with a dimension edited this way needs 2.1.1 or newer.
- 3D section: Lay a section plane on any face and turn the section box. Cuts are filled and hatched by material, and saved views keep the plane.
- Measuring: Any visible body is measured in 3D: distance, angle, area, volume, coordinates and radius. Saved measurements are listed and copied.
- Services: Show building services in 3D by system. Pipes, ducts and cables follow a device you move or replace. Connections are not checked for clashes.
- Cable sizes: Circuits that share a run are now counted together, so sizes in regenerated buildings can grow. An electrical engineer must confirm them.
- Clashes and links: More kinds of elements are checked by their shape, and linked models bring all of them. Clash counts can change.
- Drawings and units: Large views are drawn in parts with match lines, section lines may jog, and a project can use feet and inches with US sheets.
- Families: Sweeps along arcs and helices with real threads, rounded and chamfered edges, names in any script, and checks of every type that can be cancelled.
- Realistic view: Finer sun shadows, better glass, real relief of the built-in textures, and an export of the 3D view as .glb for rendering programs.
- AI connection: Check connection says what is wrong and what to do. Connected AI programs can write PDF and XLSX files; saving the project waits for your click.
- IFC weights: Weights of files in grams or tonnes are now read in kilograms. Import such a file again.
- Large models: A plan redraws only the walls that changed, and large imported models can be searched by their properties.
- Generator: Generating an older building again can move sprinklers, pipes and stairs. A saved model stays as it is.
- Far from the origin: A model more than about 16 km away gets a warning. The 3D precision there is not fixed yet.

## 2.1.0
- Cable currents are calculated: The program now calculates cable currents with its own thermal model, so results may differ from 2.0.8 and your cables stay as they are. An electrical engineer must confirm the values.
- Coordinate systems: 619 coordinate systems in the Site window; national shift and height grids are downloaded when needed and credited.
- IFC import: Each distinct component body is built once. The progress shows the geometry stage, and the import can be stopped during it.
- Building services: The assistant plans the services of a whole building in one step, with terminals, plant, risers and sized systems. Sizing is preliminary, and a services engineer has to check it. Off by default with the US norm pack or the en-US locale.
- Families in sections: Families cut by a plan or section show their parts filled and hatched by material.
- Schedules on sheets: One row per element, totals as a footer, and numbers in their natural order.
- Scans under the plan: The assistant places an attached picture or a scanned PDF page under the plan at a known scale.
- Show on map: Type an address in the Site window, and the ground heights and the neighbouring buildings and roads are loaded from OpenStreetMap and open elevation data. Distances to neighbours and sunlit hours can be measured. The sources are named in views, sheets and exports.
- Parts from files: STEP, glTF and OBJ parts load as a family with progress and Cancel, and one type of a family can be saved as GLB or STEP.
- IDS checks: Requirements can be edited in the Checks tab; results are saved as a report or turned into issues.
- Markups and versions: Clouds, arrows and notes on sheets, plans and in 3D belong to an issue and travel with BCF. Versions can carry a name, and a comparison shows quantities and costs.
- Modal analysis: Natural periods and moving mode shapes of the frame. A qualified engineer has to check the result.
- Energy model: Saved as gbXML or EnergyPlus IDF. Missing values are listed, not guessed.
- Drawings and documents: An assembly sheet for any elements in one command, 3D views on sheets, documents as .odt, and shaped text for Arabic, Hebrew and Indic scripts in PDF. Refreshed drawing sets of existing projects can change.
- US W shapes: Wrong dimensions of several shapes are corrected and heavy shapes are added. Weights in existing projects with these shapes can change.
- Interface: A Touch density with larger rows and icons, F1 help for the field under the pointer, and a short tour for new users.

## 2.0.8
- Curved walls: Doors and windows in curved walls stand in their holes, and the opening volume is exactly the hole that is cut. Opening volumes of curved walls in saved projects can differ by up to about 5 %.
- Families: What was built is measured and reported; lofts of different outlines and joined outlines close; parts can carry lettering. A family in a door or window is drawn alone in 3D, and families made only of bodies can be edited in place and exploded.
- Large models: The first edit after opening a large file is complete at once, background builds need less memory, and the first plan shows before the index is built.
- Realistic view: Finished reveals on curved walls, and wood grain the right way round.
- Drawing import: Keeps more solids with their names, layers and colours, and its pictures. Reference drawings can be shown on sheets and in print, with one switch per drawing.
- Drawing sets: What a view draws is bounded by its sheet, so a model kilometres wide no longer slows a set. Sheets take the paper their content needs. Refreshed drawing sets of existing projects can change.
- Frame braces: Braces that pass a beam are split on it, each piece with its own gusset.
- Browser editor: Unsaved work is kept in the browser and offered after a reload; chosen files are released after use.

## 2.0.7
- Drawings: What stands behind a wall is hidden, plans show columns and roofs; in drawing sets every plan has a north arrow and tags and sizes keep clear of each other. Drawing sets of existing projects change when they are refreshed: compare them with the issued ones.
- Drawing sets: Permit and construction sets by discipline, with details, build-ups, schedules and a check of the sheets against the model.
- Project documents: A design description and an outline specification come from the model and save as PDF; what is unknown prints as a marked gap.
- AI for whole frames: One request per step sizes beams and columns for the given or default loads and adds bracing, foundations, joints and reinforcement. Wind, earthquake and crane loads are not considered and joints are not calculated: an engineer has to check the result. Loads you do not give are assumed.
- Size tables: Families read catalogue data from tables by key; CSV or pasted cells become parameters and types.
- Railings: They follow the ramp, stair or floor edge they stand on, and the chat creates them too.
- Import: DWG and DXF solids, pictures, dimensions and dynamic blocks; PDF colours, dashes and fills. The report names what was skipped.
- Large models: After an edit of walls or openings the 3D view rebuilds only the storeys that changed.
- Door and window counts: A door placed as a component was counted twice. Exports, schedules and statistics now count it once, so the numbers fall to the correct values.
- Unsaved work in the browser: It is copied into your browser every 20 to 60 seconds while you work and offered after a reload. Nothing leaves your computer.
- Stopping the AI: In the desktop program Stop also works in the middle of a long step. A stopped step leaves no trace in the model.
- Reliability: Saving IFC goes on when you open another project; the browser editor says when it has stopped and reminds you of unsaved work.

## 2.0.6
- Realistic 3D view: still pictures average many samples for clean light, with a daylight sky and clouds, glass that reflects the sky and the model, and open ground with the sun's shadow.
- AI families: describe a part and get it in one call, with size tables, nested families, hollow profiles, bends, plan symbols and voids; large families are simplified in the 3D view only, the export stays exact.
- AI builds spiral stairs with railings, ramps, balcony edges, curved curtain walls, mansard, sawtooth and vault roofs and domes from the chat; a family and its placements come in one request.
- North and south facade requests follow the project's true north, also on rotated buildings and curved walls.
- AI plan to model: a PDF plan without a printed scale takes it from its dimensions, and rooms come from closed spaces.
- AI self-check: after a change the model can look at pictures of what it built. AI results were tested with recorded answers, so no quality is promised.
- AI photo on the command line (`ddc ai-photo`) prepares aligned depth, normal and edge pictures; sending needs your own provider key and an explicit --send --yes.
- Schedules: net wall area, bar weight and partial totals that say when blank cells were left out. The volume of an old family whose cut lies partly outside its body changes (now correct).
- Commands that change nothing say why; ERP send and open show progress with Cancel; IFC save needs far less memory.

## 2.0.5
- AI generation: ask for a building in chat and get roofs on frames, beams under floors, parametric families from a description (parameters, formulas, visibility, checked connectors), rooms furnished by use, and sprinklers, lights and diffusers laid on a grid.
- AI sheets and speed: it places and rescales views on sheets and dimensions drawing views; Apply no longer stalls on large models; refusals explain what to change.
- Point clouds: open E57, LAS, LAZ, PLY, PTS and XYZ scans; snap walls to the scan, create levels from scanned floors, and see the deviation of the model from the scan.
- Drawings: each view at its own scale, framed on the building.
- Clashes: fix them in bulk by system and type, with sized sleeves and give-way jogs.
- The command line renders saved 3D views by name.
- After a crash the newer AI draft comes back; IFC files with bad coordinates no longer break import.

## 2.0.4
- Clashes: repeated clashes are grouped by system and type and fixed with one click; touches are warnings, penetrations are measured; pipes jog around each other.
- AI: 12 more hand-tool edits, drafts that survive exit, a region of a picture or PDF at full resolution, whole-building 3D renders, a name for every step.
- Library and ERP: draft cost recipes from the works database, export as IfcCostItem, live quantities and cost on the family card, and the effect of a revision on the ERP estimate.
- Roof overhang per edge, swapping a nested part on one instance, curtain wall mullion material, room use kind in schedules; generator refusals give the fix in numbers.

## 2.0.3
- New icons: badges for + and x, centred plus and close, a paper clip for AI attachments; swap the family of a component or door.
- Wall weight by layers, roof footprint editing, a flat roof at slope 0; the library card shows detail level, finishes and similar families.
- AI: keynotes and zones, replanned openings keep their type, list_types pages, group fixes; PDF author, IFC warning for unenclosed rooms, Arabic vowel marks; generator: bathroom at least 1.7 m, basement marks B-D01 and more fixes.

## 2.0.2
- New ribbon: panels named by goal, large buttons, a quick access toolbar with pins, type previews in the Wall, Door and Window carets; mirrored for Arabic.
- Three icon styles: Lines, Solid and Classic, chosen in onboarding and in settings.
- 58 new library families with recipes and a library card; AI provider presets and API 2026-10-21.

## 2.0.1
- Full translations for every interface language.
- Door and window types from the library, also in IFC (IfcDoorType, IfcWindowType); unchecked norm values are marked.
- Issues with due date, assignee and status; faster IFC property sets; AI and stability fixes.

## 2.0.0
- AI: a whole house from one description with a room program per storey: rooms, storeys, stairs, slabs and roof; a series of variants, planned and scored; house checks on the plan card before Apply.
- AI: every editor command is reachable through the same commands as the tools, among them groups, phases, tags and numbering, find and replace, dormers, leader notes and dimension chains; choose how often the AI asks first (Just do it, Balanced, Ask me).
- ERP link 2.0: selection both ways with a framed result and a found count, the status and comment of the last revision, publish in three presses.
- Editor: dimension end grips, crop frame and far clip for sections and elevations, walls that follow the level above, location line, offset and chain on the wall tool bar.
- Documents: area plans per DIN 277 with totals and colour fill; your own title block on sheets and PDF.
- IFC: project parameters go into their own property sets and come back on import; CSV and XLSX carry the IFC GlobalId.
- A new start screen with a first project in four steps and Open from ERP.

## 1.7.6
- The assistant checks a house it built: room sizes, stair steps and a stair to every storey; a house can start from a room program (rooms first).
- 17 more model edits work through the assistant, among them copying a storey onto new levels; a redesigned AI panel with one main button per state, clear icons and screen-reader labels.
- A quieter start: no reg.exe, the update check waits 60 s; every release is scanned with ClamAV.
- Nine more model edits through the assistant, among them walls and floors made from a mass; a running AI step is announced to screen readers.

## 1.7.5
- In the ERP the editor opens in full under one top bar; its AI chat uses the ERP's AI settings.
- New assistant tools for views, meshes, joins and outlines; a layout check for rooms, doors and stairs.
- IFC export writes standard base quantities and classification codes once.

## 1.7.4
- In the CAD-BIM editor the assistant edits walls, slabs, roofs, stairs, terrain and MEP through the same steps as the tools; it also makes views and sheets and reads PDF plans.
- Apply or reject an AI draft on the canvas; a per-project AI cost limit is on by default.
- Click an element and change it in place; a version history of the project file.
- Estimates carry classification codes; schedules group by classification.
- IDS checks, IFC export in other length units, binary DXF.

## 1.7.3
- Railing, stair and ramp defaults follow the project country; revision clouds reach the sheet's revision table.
- Printing without sheets offers plan sheets or a new sheet.
- Long exports and AI plans show a task card with progress and Cancel; a cancelled plan leaves the model as it was.
- A colleague's copy of a project can be merged, also through the assistant.
- IFC export checks every name it writes against the IFC 4.3 schema.

## 1.7.2
- One edit path for people and the assistant: materials, sheets, views, axes, joints and mass parameters are reachable by both.
- Per-view visibility and a crop region; MEP runs on plans and sheets; schedules are project views.
- A native DWG writer in File > Export, the sheets window and the assistant, also in the browser.
- COBie gets a Contact sheet; georeference keeps scale and name-only coordinate systems.
- Every panel collapses from one shared control; the ribbon reads right to left in Arabic.
- Undo and redo toasts name the action, and imports are undo steps.

## 1.7.1
- After each Apply the touched elements are checked and findings show under the receipt; undo, redo and recent steps work through the assistant.
- Stairs cut their well in the floor in one undo step and fit the riser, tread and width of the project's country.
- Plan sheets get dimensions and tags from one tool, keep figures off axis bubbles, and draw every material hatch.
- IFC export writes base quantities, types, colours and property sets for roofs, ceilings, stairs and services.
- Service grips stretch run ends and take a typed end angle; furniture takes rotation in degrees.
- The program checks GitHub releases for a newer version and asks once before it connects.

## 1.7.0
- The first start asks for the language and the units, fits its window to the screen, and keeps a question asked without an AI model until the assistant is connected.
- Menus, hints and help name the Mac keys on a Mac; the start card holds its lines in every language, right to left where the language reads so.
- A wall layer keeps its role (structure, insulation, finish) when layers are added, removed, reordered or copied.
- Services: risers run through storeys without slabs, routes keep supply from extract, a Design values window gives heating, ventilation and cooling values for 17 countries, and new projects size cables by IEC 60364-5-52.
- Grips change column sections, pad footings and door and window jambs; split, trim, extend, offset and align work on beams, pipes, ducts, railings and more.
- In a section every drawn kind can be selected and changed; in a large model warnings are checked in the background.
- The assistant trims, extends and aligns lines, gives stair angles in degrees and answers a family name that is not exact with the near names.
- The ISO title block is the default in every language.
- The release has a Linux ARM64 package (beta).

## 1.6.2
- The assistant can create, move and delete every kind of element, raise the kinds that have a height, and change stored properties; a property that cannot be changed says why.
- Lengths with a unit (500 mm, 6") are read in every length field; an ambiguous text such as 1,5 is refused instead of guessed.
- Drains are re-sloped from the outlet upwards, or refused with the reason.
- Arabic letters are joined in panels, the project tree and the top bar.
- The browser editor exports IFC, glTF, STL, OBJ, STEP and 3MF as downloads.
- A device moved by the assistant takes its pipes and ducts along.
- Start texts promise only what the program has, and AI settings open on the privacy switches.
- When no language is set, the program uses English. A new section, and a new level made while importing a drawing, get a name in the interface language.
- Element export: the weight of a layered wall is the sum of its layers; a missing density names the layer that stops it.

## 1.6.1
- Work wanted: write in your own words what should be done with the project, a zone, a group, a type or an element; elements inherit it.
- Facts carry their source; assumed and extracted facts wait for a person to confirm them.
- Element export: every empty quantity says why it is empty, and rebar sets are rows with bar count, length, volume and weight.
- AI assistant: doors and windows move along their wall, rooms can be named by kind, and refusals say what to do instead.

## 1.6.0
- The AI chat starts from free words: one input, questions as tappable answers and a plan written in words.
- A large AI plan applies in parts with progress and one undo step.
- Make a family from the selection and edit a family in place; families have parameters and a types table.
- Move, rotate, scale and mirror work in the 3D view; two-finger scroll pans and pinch zooms on a touchpad.
- A Lite graphics mode for integrated graphics cards.
- The wall tool snaps to grid axes and reference planes.

## 2026.11
- Built-in help: `F1` opens the topic for the active tool, the selected element or the view; topic search and clickable command links.
- Interactive "First steps" tutorial and a sample two-storey house: see a finished model right away.
- Forms: a tab of 24 commands - extrude, revolve, sweep, blend, void forms, booleans, fillet, chamfer, shell.
- Push/Pull in 3D: face highlight, drag with a live preview and typing a distance.
- Walls, floors, roofs and curtain walls on form faces with stable face labels: elements follow the form when it changes.
- Wall editing: joint variants (butt, miter), layer priorities, compound walls, profiles, grooves and attaching the top to a roof or slab.
- Curtain wall editing: grid segments, pinned mullions, panel types, corner joints, slope and arc.
- Roofs by extrusion, dormers and roof openings, plus shafts that cut every floor, roof and ceiling on their way.
- IFC import: any product with geometry becomes a native element or an editable mesh; re-import updates elements by GlobalId.
- Query in the `Ctrl+K` palette: `doors width>900 -> width=width+100` changes the result in one undoable operation.
- Toposolid: from points and from a survey file, boundary, sub-regions, building pad with cut and fill, smoothing, contour lines.
- Structure: column, strip and slab footings, braces, trusses, beam systems.
- Roofs: gable, hip, mansard and other shapes, roof joins, fascias, gutters, wall sweeps and cornices.
- 3D view: visual styles, walk and fly, saved 3D views, section box from selection, temporary category hiding.
- Large files open in the background; the mesh cache speeds up 3D for imported meshes.

## 2026.10
- `.xlsx` exchange: export and import of all categories with a diff preview, units in headers and one `Ctrl+Z` to revert.
- Sheets and printing: A0-A4 and ANSI sizes, viewports, sheet sets, sheets per level, output to PDF and SVG.
- Sections with an exact cut and lines beyond the plane, elevations per compass side, a section box in 3D.
- Sun shadows, soft corner shading, silhouettes and correct glass sorting in 3D.
- Structure: footings, beam systems, braces, trusses, reinforcement with a bending schedule, the analytical model.
- MEP: ducts, pipes, trays, equipment, systems, auto-route and connectivity check.
- Clash detection with a report; rule-based checks and a 3D version compare.
- DWG, DXF and PDF import as underlays; our own DWG reader.
- Dimensions: linear, angular, radial, automatic wall chain, temporary dimensions on the selection.
- Five ready-made interfaces (`Ctrl+Alt+1...5`), autosave and crash recovery.
