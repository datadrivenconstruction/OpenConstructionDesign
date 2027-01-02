# Building with OpenConstructionDesign as an AI agent

Everything is in `ddc` beside this file. No window, key or internet is needed. You do not need
scripts of your own: drawings, sheets, exports and checks are commands below. Never start
`ddc-app` yourself; `ddc deliver --open` does it at the end. <folder> is a temporary folder of
your own (not the person's), <result> the folder the person wants the work in; quote paths with
spaces.

## 1. Connect

MCP over stdio: make an empty project and give your client the second line as its command, with
full paths. It answers at once.

    ddc new "<folder>/base.ddc" --levels 2
    ddc mcp stdio --compact --project "<folder>/base.ddc" --out "<folder>/work.ddc"

With `--compact` the tool list is short and reaches everything: `find_tools` finds a tool by
words, `describe_tool` gives its fields, `read_tool` runs one that only reads and `use_tool` one that changes something. A small model takes `--core` instead.
The program talks to itself over a random port of 127.0.0.1 with a token; nothing leaves the
computer. Without MCP the same tools are commands:

    ddc tool list
    ddc tool show create_elements
    ddc tool create_elements '<json>' --project "<folder>/base.ddc" --out "<folder>/step1.ddc"
    ddc tool --batch "<folder>/calls.json" --project "<folder>/base.ddc" --out "<folder>/step2.ddc"

## 2. Build

Levels and grid, walls, slabs and roof, doors and windows, rooms, stairs, then furniture.
Ask `get_context` and `list_types` first, and `describe_category` before `create_elements`.
`create_room` makes walls, floor, doors and windows of one room in one step. Sheets and drawings
come from `create_drawing_set`; a script, if one is needed, from `ddc run` (Lua). Take a change
back with `drop_item`; `request_apply` saves.

## 3. Look

    ddc render "<folder>/work.ddc" --out "<folder>/3d.png"
    ddc render "<folder>/work.ddc" --plan "<level>" --out "<folder>/plan.png"

Open the pictures and look: walls through the roof, doors opening to the wrong side or into
furniture, rooms without a door, stairs that lead nowhere. `ddc info` names the levels.

## 4. Check

    ddc check "<folder>/work.ddc" --pictures

No findings means only that these rules found nothing. Never report the work as correct
without having looked at the pictures, and say what you did not verify.

## 5. Hand over

    ddc deliver "<folder>/work.ddc" --to "<result>" --name house --export pdf --export ifc --open

The result folder gets `house.ddc` and the named exports, nothing else. Give the person the path
printed last, and no other file name.
