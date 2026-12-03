# Files and projects
@tags file, project, new, open, purge
@context file.new file.open file.save file.save_as mgr.project_info mgr.purge
@commands file.new file.open file.save file.save_as mgr.project_info mgr.purge
@see autosave import_ifc export

A project is a single database file. Here are the main file operations and project housekeeping commands.

## steps
1. The start screen offers "New model" (start with a wall), "Open..." and "Import" and a list of recent files. `Ctrl+O` ([[cmd:file.open]]) and the menu "File > Import..." open the "Import" window: `.ifc` / `.ifczip`, `.dxf` / `.dwg`, `.pdf`, `.xlsx`, `.rvt` / `.rfa`.
2. Save with `Ctrl+S` ([[cmd:file.save]]); `Ctrl+Shift+S` ([[cmd:file.save_as]]) saves under another name. Autosave snapshots protect the work between saves: [[topic:autosave]].
3. Project information (name, address, client, organization, signatures, stage) - [[cmd:mgr.project_info]].
4. Cleanup: [[cmd:mgr.purge]] (`PU`) removes unused types and families; one undo brings them back.
5. To exchange with other programs - [[topic:export]]; for foreign files - [[topic:import_ifc]], [[topic:import_rvt]].

## keys
- `Ctrl+O` - open / import
- `Ctrl+Z` - undo

## tips
- A project is one database file; keep copies separately.
- The sample house: [[cmd:help.sample]].
