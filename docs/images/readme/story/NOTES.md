# How it works: what is behind each picture

Released OpenConstructionDesign 2.1.0, 24.12.2026. Project: the built-in office sample
(`ddc-app --ui-shot` step `sample-demo office`): 4 levels, rooms, doors, windows, structure, pipes, ducts.
`ddc check` on the untouched project: 11 errors (9 beam/duct clashes, 2 open MEP systems), 35 warnings, 7 notes.

## agents/editor.webp, story/step-describe|preview|apply|schedule-office.webp
The built-in AI chat, one real run of the released application, a cloud model with the user's own key
(client and model names: ask the coordinator). Level 2 plan, permit drawing set, assistant panel over the plan.
Ask level "Ask me" (every plan waits for Apply). Request 1, verbatim:
> Furnish offices 202, 203, 204 and 207 on Level 2: desks with chairs along the windows and a cabinet in each room, clear of the doors. Everything is decided, do not ask questions.
55 s from Enter to the settled draft (includes the one-time consent tap and 8 s of settling): 12 components,
"Draft preview - model unchanged". Apply: 12 changes, one Undo. `ddc check`: no new errors or warnings; 3 new
notes (the new furniture types have no type mark), one warning less.
The schedule in step-schedule-office was NOT made by the AI request: it is the application's Components schedule
of the saved result (12 rows), opened in the application by hand. A second request in the same run asked for a
furniture schedule on a sheet; the sheet's table stayed empty, so it is not shown as a result.
agents/editor.webp puts three parts of the one preview screenshot together (plan, draft banner, plan card).
The cabinets came out as 2.4 m storage racks.
Spend, the provider's own figure: 0.31 USD for this run. Three earlier attempts are not shown, 1.10 USD:
a supply-air request applied 20 changes but added 10 clashes (0.37); the same with a preview stopped part way
(0.35); furniture and schedule in one request left an incomplete plan (0.38). Total 1.41 USD of a 5 USD limit.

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
Changed by hand after the run, for the pictures: each footing, drawn by the script as a base and a slotted
top, is now one body with four round holes (two `mass` bodies and 8 `void` cuts through `ddc tool
create_geometry`). `ddc check` after that: 11/35/7, as before. Not part of the 650 s or of the client's figures.
Known: base plates still show the slot lines, the hole cutters show as bodies in OBJ exports,
footings sit in unexcavated terrain, no gutter, nothing structurally sized.

## How the two agent cards are pictured
agents/mcp*.webp: the application's Level 2 plan view of the saved result, and below it the door table from the
sheet the agent made, cut to its header and the Level 2 rows, with the asked columns only (mark, width, height,
fire rating, level, room; the other columns of the sheet are left out). agents/script*.webp: the application's
realistic render, evening sky, with a second camera on one base plate as the framed inset. For these pictures
the steel was given a plain painted look and the anchors a galvanised one (material appearance only, geometry
unchanged, done by hand after the run). Both themes use the same picture.

## Card text
"Asked (shortened)" on the cards condenses the requests above; numbers and commands are from the run logs.
