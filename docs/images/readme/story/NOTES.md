# How it works: what is behind each picture

Released OpenConstructionDesign 2.1.1, 25.12.2026. Project: the built-in office sample
(`ddc-app --ui-shot` step `sample-demo office`): 4 levels, rooms, doors, windows, structure, pipes, ducts.
`ddc check` on the untouched project: 11 errors, 35 warnings, 7 notes. No model or project was edited by hand.

## agents/editor.webp, editor-dark.webp, story/step-describe|preview|apply-office.webp
The built-in AI chat, one run of the released application, a cloud model with the user's own key
(client and model names: ask the coordinator). Level 2 plan, permit drawing set. Ask level "Ask me".
Request, verbatim:
> Furnish offices 202, 203, 204 and 207 on Level 2: desks with chairs along the windows and a cabinet in each room, clear of the doors. Everything is decided, do not ask questions.
80 s from the typed request to the settled draft (includes the one-time consent tap and settling):
12 components, "Draft preview - model unchanged". Apply: 12 changes, one Undo.
`ddc check` after: 11 errors, 34 warnings, 10 notes (no new errors or warnings; the 3 new notes are the new furniture types).
The cabinets are the library's 1000x600x2100 wardrobe: it has no plain office cabinet, as the assistant said.
Spend, the provider's figure: 0.29 USD. agents/editor.webp puts two parts of the one preview screenshot together
(plan, draft panel). agents/editor-dark.webp cannot show the draft (that needed a new run): it is the SAVED result
reopened in the dark theme, with the chat's own "Applied 12 changes" entry below the plan.
story/step-schedule-office.webp was NOT made by the AI request: it is the application's Components schedule of
the saved result (12 rows), opened by hand.

## agents/mcp.webp, mcp-dark.webp
Client: an outside command line coding agent with MCP (names: ask the coordinator), its built-in tools off.
Server: `ddc tool serve --project office.ddc --out office_mcp.ddc` (DDC_MCP_TOKEN set), MCP over HTTP.
Request, verbatim:
> You are connected to an office building project (4 levels, rooms, walls, doors, windows, structure, pipes and ducts) through the OpenConstructionDesign MCP server. Prepare the door package:
> 1. Number the rooms level by level and mark every door and window.
> 2. Set a 30 minute fire rating on the doors that open into the stair rooms.
> 3. Create a door schedule (mark, level, room, width, height, fire rating) and put it on a new A3 sheet "A-10 Door schedule", with the Level 2 plan beside it.
> 4. Run the checks and report in 5 lines what you changed. Work only through the MCP tools; do not ask questions.
253 s from starting the client to its last word (238 s by the client). First try.
126 tool calls, 31 refused (17 of them: the "room" field of a door cannot be set, the agent then added its own
parameter). update_elements 41, edit_sheets 11, tag_elements 9, query_relations 7, drop_item 7.
`ddc check` 11/35/7 before and after. Client's own cost figure: 1.42 USD (subscription).
Known: the sheet's lower half is empty; the table shows all columns, not only the six asked for.
The card shows the Level 2 plan of the saved result and the sheet's table cut to header, Level 2 rows and the asked columns
(dark: dark theme plan, the table stays white as paper). The card gives the call count only; refusals are above.

## agents/script.webp, script-dark.webp
Client: the same agent and model, file tools and `ddc` in a shell, no MCP. Two turns of one session: the request, then one follow-up.
The prompt, verbatim:
> office.ddc in this folder is a 4-level office building, footprint about 18 x 12 m, ground level at z=0. You have no MCP server, only the command line tool ./ddc (run ./ddc --help, ./ddc run --help, ./ddc info office.ddc) and files.
> Task: add a steel entrance canopy on the facade that has the entrance door: columns on base plates with bolts, beams fixed to the columns, purlins and a roof deck with a slight fall, clear of the door swing. Write it as a Lua script canopy.lua, run it on the project with ./ddc run office.ddc canopy.lua --out office_canopy.ddc, verify with ./ddc check office_canopy.ddc and fix until your new parts cause no errors.
> Lua notes (units metres): part("name", form, "steel #5a626a"); extrude(profile, vec3(x,y,z), vec3(x,y,z)); extrude({{x,y},..}, vec3(0,0,z0), vec3(0,0,z1)) extrudes a plan outline; profile.shs(b,t), profile.rect(w,h), profile.named("IPE 160"); member{from=,to=,profile="HEA 120",role="column"}; plate{outline={{x,y,z},..},thickness=0.015,material="S355"}; bolt{at=vec3,dir=vec3(0,0,1),grip=0.015,diameter=0.016}. Bodies must touch (no floating parts, no gaps under 1 mm).
> The fixings must be real: every anchor passes through its base plate and reaches at least 150 mm into the footing concrete, and every wall fixing reaches at least 80 mm into the wall (cut holes so that nothing overlaps). Verify these depths from your geometry and state them. For any warning your parts cause in check, fix it or say why it is expected.
> Finish with 5 lines: what you built, how many script rounds, the check result.
First turn: 671 s (661 s by the client), 8 script rounds, 36 shell commands used ddc, 18 tool results were errors
(9 of them commands outside the allowed list), 1.06 USD. It reported the wall NOT drilled: anchors overlapped it.
Follow-up, verbatim:
> The wall is not drilled for the anchors; drill it as asked, then check again.
Second turn: 509 s, 4 failed tool results. The eight wall anchors became 16 mm round beams (type RD 16) and each
cuts the wall (`ddc tool join_geometry`, `cut`). Totals: 1180 s, 1.54 USD (client's figure, subscription),
canopy.lua 179 lines. `ddc check`: 11 errors, 35 warnings, 8 notes (one new note: RD 16 has no type mark).
Known: the rods count as eight beams in schedules; `canopy.lua` alone does not drill (the cuts are separate
commands); footings sit in unexcavated terrain; nothing is structurally designed. Depths (200 mm, 88 mm) are the
agent's own measurement. Pictured: the application's realistic render of the finished model, evening sky, with a
second camera on one base plate as the inset; materials as the script set them.

agents/mcp-sheet*.webp are still the 2.1.0 pictures; no card text above applies to them.
