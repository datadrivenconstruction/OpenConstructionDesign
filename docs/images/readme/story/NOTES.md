# How it works: what is behind each picture

Released OpenConstructionDesign 2.1.0, 24.12.2026. Project: the built-in office sample
(`ddc-app --ui-shot` step `sample-demo office`): 4 levels, rooms, doors, windows, structure, pipes, ducts.
`ddc check` on the untouched project: 11 errors (9 beam/duct clashes, 2 open MEP systems), 35 warnings, 7 notes.

## story/step-describe-office.webp
Typed, NOT sent (no model ran for this picture). Level 2 plan with the permit drawing set, assistant panel open.
Request: see "Pending steps" below.

## agents/mcp.webp, mcp-dark.webp, mcp-sheet.webp, mcp-sheet-dark.webp
Client: an outside command line coding agent with MCP support (client and model names: ask the coordinator),
its built-in tools off, only the project's MCP server.
Server: `ddc tool serve --project office.ddc --out office_mcp.ddc` (DDC_MCP_TOKEN set).
Connection: MCP over HTTP, `http://127.0.0.1:PORT/mcp`, header `Authorization: Bearer TOKEN`.
Request, verbatim:
> You are connected to an office building project (4 levels, rooms, walls, doors, windows, structure, pipes and ducts) through the OpenConstructionDesign MCP server. Prepare the door package:
> 1. Number the rooms level by level and mark every door and window.
> 2. Set a 30 minute fire rating on the doors that open into the stair rooms.
> 3. Create a door schedule (mark, level, room, width, height, fire rating) and put it on a new A3 sheet "A-10 Door schedule", with the Level 2 plan beside it.
> 4. Run the checks and report in 5 lines what you changed. Work only through the MCP tools; do not ask questions.
Time: 149 s from starting the client to its last word (133 s reported by the client). Not included:
project load before, saving when the server stops. First try.
80 tool calls, 12 refused (unknown tool names, image tools unavailable headless, wrong arguments).
update_elements 23, edit_sheets 14, tag_elements 9, query_elements 4, build_state 3, add_param 3, get_element 3, others 21.
`ddc check`: 11/35/7 before, 11/35/7 after. Client's own cost figure: 1.11 USD (subscription).
Known: the sheet leaves its lower half empty; `ddc open --export pdf` prints this door table as "no data"
while the application shows it filled (pictures are taken from the application).

## agents/script.webp, script-dark.webp
Client: the same agent and model, with file tools and `ddc` in a shell; no MCP. A second run: the first one
(579 s) passed the check but left 26 outside-outline warnings and anchors that barely entered the concrete,
so it is not shown. This request asks for real fixings; the prompt includes a hint sheet on the Lua functions.
The prompt, verbatim:
> office.ddc in this folder is a 4-level office building, footprint about 18 x 12 m, ground level at z=0. You have no MCP server, only the command line tool ./ddc (run ./ddc --help, ./ddc run --help, ./ddc info office.ddc) and files.
> Task: add a steel entrance canopy on the facade that has the entrance door: columns on base plates with bolts, beams fixed to the columns, purlins and a roof deck with a slight fall, clear of the door swing. Write it as a Lua script canopy.lua, run it on the project with ./ddc run office.ddc canopy.lua --out office_canopy.ddc, verify with ./ddc check office_canopy.ddc and fix until your new parts cause no errors.
> Lua notes (units metres): part("name", form, "steel #5a626a"); extrude(profile, vec3(x,y,z), vec3(x,y,z)); extrude({{x,y},..}, vec3(0,0,z0), vec3(0,0,z1)) extrudes a plan outline; profile.shs(b,t), profile.rect(w,h), profile.named("IPE 160"); member{from=,to=,profile="HEA 120",role="column"}; plate{outline={{x,y,z},..},thickness=0.015,material="S355"}; bolt{at=vec3,dir=vec3(0,0,1),grip=0.015,diameter=0.016}. Bodies must touch (no floating parts, no gaps under 1 mm).
> The fixings must be real: every anchor passes through its base plate and reaches at least 150 mm into the footing concrete, and every wall fixing reaches at least 80 mm into the wall (cut holes so that nothing overlaps). Verify these depths from your geometry and state them. For any warning your parts cause in check, fix it or say why it is expected.
> Finish with 5 lines: what you built, how many script rounds, the check result.
Time: 650 s from start to last word. 4 script rounds plus API probes; 49 command lines used ddc; 35 tool results
were errors (13 of them commands outside the allowed list). After the script, `ddc tool create_geometry` cut
8 anchor holes in the wall. canopy.lua: 138 lines.
`ddc check`: 11 errors, 35 warnings, 7 notes before and after. Anchors: 200 mm into the footings, 100 mm into
the wall (measured by the agent in an OBJ export). Client's own cost figure: 1.79 USD (subscription).
Known: the footings are split into blocks around the holes, the 8 hole cutters show as bodies in OBJ exports,
footings sit in unexcavated terrain, no gutter, nothing structurally sized.

## Card text
"Asked (shortened)" on the cards condenses the requests above; numbers and commands are from the run logs.

## Pending steps (a) typed, (b) preview, (c) applied
Not run: the application's cloud connection answered "Key limit exceeded (total limit), $15.00 of $15.00". Tried again after money was added (one one-line question): the same answer, the key's total limit. Spent: 0 USD.
Ready to run: `python C:/tmp/d2e/showcase/render_local.py C:/tmp/d2e/story212 s.txt` with APPDATA set to
C:/tmp/d2e/story212/appdata (a copy of the profile list holding only the chosen entry; the key stays in the system store).
Estimate, not measured: 0.3 to 1.5 USD per attempt at 2 / 10 USD per million tokens. Script:
```
size 1920x1080
scale 1.25
open office.ddc
quiet
drawing-set permit
level Level 2
run view.plan
quiet
key ctrl+J
ai-ask just_do
fit
view 17.5,6.2,23
frames 8
type Level 2 offices have no air yet. Run a supply branch from the corridor duct into rooms 202, 203, 204 and 207, with two ceiling diffusers in each, then tag them and put an air terminal schedule on a new sheet.
frames 8
quiet
shot step-describe.png
key enter
frames 10
frames 40
shot consent.png
point 1094,581
frames 4
tap 1094,581
frames 6
frames 6
ai-wait 800
quiet
shot step-preview.png
ai-apply optional
sleep 3000
quiet
frames 8
shot step-apply.png
save ../../office_ai.ddc
open-sheet 9
frames 8
shot step-sheet.png
```
