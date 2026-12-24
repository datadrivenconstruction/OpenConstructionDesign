# Building with OpenConstructionDesign as an AI agent

Everything is in `ddc` beside this file. No window, key or internet is needed. You do not need
scripts of your own: drawings, sheets, exports and checks are commands below. Never start
`ddc-app` yourself; `ddc deliver --open` does it at the end.

## 1. Connect

MCP over stdio: give your client the command `ddc mcp stdio --out <folder>/work.ddc` (full path
to `ddc`; `--project house.ddc` to start from a file). It answers at once; `--compact` keeps the
tool list short. Without MCP the same tools are commands:

    ddc new base.ddc --levels 2
    ddc tool list
    ddc tool show create_elements
    ddc tool create_elements '<json>' --project base.ddc --out step1.ddc
    ddc tool --batch calls.json --project base.ddc --out step1.ddc

Keep work files in a temporary folder of your own, not in the person's folder.

## 2. Build

Levels and grid, walls, slabs and roof, doors and windows, rooms, stairs, then furniture.
Ask `get_context` and `list_types` first, and `describe_category` before `create_elements`.
Sheets and drawings come from `create_drawing_set`; a script, if one is needed, from
`ddc run` (Lua). Take a change back with `drop_item`.

## 3. Look

    ddc render work.ddc --out 3d.png
    ddc render work.ddc --plan "<level>" --out plan.png

Open the pictures and look: walls through the roof, doors opening to the wrong side or into
furniture, rooms without a door, stairs that lead nowhere. `ddc info work.ddc` names the levels.

## 4. Check

    ddc check work.ddc --pictures

No findings means only that these rules found nothing. Never report the work as correct
without having looked at the pictures, and say what you did not verify.

## 5. Hand over

    ddc deliver work.ddc --to <result folder> --name house --export pdf --export ifc --open

The result folder gets `house.ddc` and the named exports, nothing else. Give the person the path
printed last, and no other file name.
