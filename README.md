<p align="center">
  <picture>
    <source media="(max-width: 700px) and (prefers-color-scheme: dark)" srcset="docs/images/readme/hero-dark-phone.webp">
    <source media="(max-width: 700px)" srcset="docs/images/readme/hero-light-phone.webp">
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/hero-dark.webp">
    <img src="docs/images/readme/hero-light.webp" alt="OpenConstructionDesign. Describe it, AI builds it, you press Apply. Free, open-source CAD-BIM editor, IFC in and out, works offline. The picture shows a steel lattice tower that an AI model built in the editor." width="100%">
  </picture>
</p>

<h2 align="center">OpenConstructionDesign</h2>

<p align="center"><b>A free, open-source CAD-BIM editor that you and your AI use with the same tools.</b></p>

<!-- The links touch each other on purpose: the gaps are part of the pictures. -->
<p align="center"><a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture><source media="(max-width: 700px) and (prefers-color-scheme: dark)" srcset="docs/images/readme/btn-windows-dark-phone.svg"><source media="(max-width: 700px)" srcset="docs/images/readme/btn-windows-light-phone.svg"><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/btn-windows-dark.svg"><img src="docs/images/readme/btn-windows-light.svg" alt="Download for Windows"></picture></a><a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture><source media="(max-width: 700px) and (prefers-color-scheme: dark)" srcset="docs/images/readme/btn-macos-dark-phone.svg"><source media="(max-width: 700px)" srcset="docs/images/readme/btn-macos-light-phone.svg"><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/btn-macos-dark.svg"><img src="docs/images/readme/btn-macos-light.svg" alt="Download for macOS (beta)"></picture></a><a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture><source media="(max-width: 700px) and (prefers-color-scheme: dark)" srcset="docs/images/readme/btn-linux-dark-phone.svg"><source media="(max-width: 700px)" srcset="docs/images/readme/btn-linux-light-phone.svg"><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/btn-linux-dark.svg"><img src="docs/images/readme/btn-linux-light.svg" alt="Download for Linux"></picture></a><br><a href="https://openconstructiondesign.com/demo/"><picture><source media="(max-width: 700px) and (prefers-color-scheme: dark)" srcset="docs/images/readme/btn-browser-dark-phone.svg"><source media="(max-width: 700px)" srcset="docs/images/readme/btn-browser-light-phone.svg"><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/btn-browser-dark.svg"><img src="docs/images/readme/btn-browser-light.svg" alt="Try it in the browser"></picture></a><a href="https://www.youtube.com/watch?v=A9-fgQRr7X8"><picture><source media="(max-width: 700px) and (prefers-color-scheme: dark)" srcset="docs/images/readme/btn-video-dark-phone.svg"><source media="(max-width: 700px)" srcset="docs/images/readme/btn-video-light-phone.svg"><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/btn-video-dark.svg"><img src="docs/images/readme/btn-video-light.svg" alt="Watch the film"></picture></a></p>

<p align="center">
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture><source media="(prefers-color-scheme: dark)" srcset="https://img.shields.io/github/v/release/datadrivenconstruction/OpenConstructionDesign?label=release&style=flat-square&labelColor=22272E&color=2F353D"><img src="https://img.shields.io/github/v/release/datadrivenconstruction/OpenConstructionDesign?label=release&style=flat-square&labelColor=F0F0ED&color=E2E2DE" alt="Latest release"></picture></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases"><picture><source media="(prefers-color-scheme: dark)" srcset="https://img.shields.io/github/downloads/datadrivenconstruction/OpenConstructionDesign/total?label=downloads&style=flat-square&labelColor=22272E&color=2F353D"><img src="https://img.shields.io/github/downloads/datadrivenconstruction/OpenConstructionDesign/total?label=downloads&style=flat-square&labelColor=F0F0ED&color=E2E2DE" alt="Downloads"></picture></a>
  <a href="LICENSE"><picture><source media="(prefers-color-scheme: dark)" srcset="https://img.shields.io/badge/licence-AGPL--3.0-lightgrey?style=flat-square&labelColor=22272E&color=2F353D"><img src="https://img.shields.io/badge/licence-AGPL--3.0-lightgrey?style=flat-square&labelColor=F0F0ED&color=E2E2DE" alt="Licence: AGPL-3.0"></picture></a>
</p>

<p align="center">
  <a href="#work-with-your-ai-agent">AI agents</a> &nbsp;·&nbsp;
  <a href="#what-ai-agents-built">Projects</a> &nbsp;·&nbsp;
  <a href="#say-this-get-this">Example</a> &nbsp;·&nbsp;
  <a href="#draw-by-hand">Draw by hand</a> &nbsp;·&nbsp;
  <a href="#quick-start">Quick start</a> &nbsp;·&nbsp;
  <a href="#formats">Formats</a> &nbsp;·&nbsp;
  <a href="#videos">Videos</a> &nbsp;·&nbsp;
  <a href="#documentation">Docs</a> &nbsp;·&nbsp;
  <a href="https://openconstructiondesign.com">Website</a>
</p>

## Work with your AI agent

There are three ways in, and all of them end in the same editable model. Use the assistant that is
built into the editor, connect the agent you already have, or let an agent work with nothing but a
shell.

<p align="center"><picture><source media="(max-width: 700px) and (prefers-color-scheme: dark)" srcset="docs/images/readme/ways-dark-phone.svg"><source media="(max-width: 700px)" srcset="docs/images/readme/ways-light-phone.svg"><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/ways-dark.svg"><img src="docs/images/readme/ways-light.svg" alt="Three ways to work with an AI agent. In the editor: you type a request, it shows a draft, you press Apply. Your own agent over MCP: you paste one setup, it calls the editor's tools. An agent without MCP: it writes a Lua script, ddc run builds the model, ddc check finds what to repair. All three end in one .ddc model, which exports IFC, DWG, PDF, XLSX, GLB and STEP."></picture></p>

### 1. The assistant in the editor

Press **Ctrl+J** and say what you need. The answer is a draft in your model, not a block of text.

**A recorded run.** The office sample with version 2.1.0 and a cloud model:

<table>
<tr><td width="118" valign="top"><b>You type</b></td><td><i>Furnish offices 202, 203, 204 and 207 on Level 2: desks with chairs along the windows and a cabinet in each room, clear of the doors. Everything is decided, do not ask questions.</i></td></tr>
<tr><td width="118" valign="top"><b>The agent does</b></td><td>Reads the model, plans 12 components and shows them in green on the plan.</td></tr>
<tr><td width="118" valign="top"><b>Time</b></td><td><b>55 s</b> from Enter to the finished draft. Earlier tries with other requests are not shown.</td></tr>
<tr><td width="118" valign="top"><b>You decide</b></td><td><b>Apply</b> or <b>Reject</b>. Apply is one undo step; until then the model stays as it was.</td></tr>
<tr><td width="118" valign="top"><b>You get</b></td><td>Desks, chairs and storage racks in the model, which you can move and edit by hand. <code>ddc check</code>: no new errors or warnings.</td></tr>
</table>

<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/agents/editor-dark.webp"><img src="docs/images/readme/agents/editor.webp" alt="The run on one card: the request, the time, and three parts of one screenshot: the Level 2 plan with 12 new components in green, the draft banner with Apply and Reject, and the plan card of the assistant" width="100%"></picture></p>

Bring your own AI provider or a local model: [AI assistant](docs/user/ai-assistant.md).

### 2. Your own agent, over MCP

Any client that speaks MCP over HTTP can connect. It gets the same catalog as the built-in
assistant: 221 tools in version 2.1.1, 89 that read the model and 132 that change it.

**With the editor open.** Turn on **MCP server** in the AI settings, copy the setup it shows and
paste it into your client:

```json
{ "mcpServers": { "ddc-editor": {
    "type": "http", "url": "http://127.0.0.1:47621/mcp",
    "headers": { "Authorization": "Bearer <token>" } } } }
```

**Without a window.** One line serves a project to the agent and saves the result as a new file:

```sh
ddc tool serve --project house.ddc --out house2.ddc --port 47622 --token-file token.txt
```

`ddc mcp check` tests the connection to the editor and says what to do next. A client that starts a
program instead of opening an address gets the command `ddc mcp stdio`.

With the editor open, the work arrives as a draft for **Apply**. Without a window it is saved to
`--out` when the server's standard input closes: in a Windows terminal press **Ctrl+Z**, then
**Enter**; from a script, close the pipe. Finish this way to keep the work. Your input file is not
touched. The server listens on `127.0.0.1` only.

**A recorded run.** A command line agent, connected to the office sample, with version 2.1.0:

<table>
<tr><td width="118" valign="top"><b>You type</b></td><td><i>Prepare the door package: number the rooms level by level, mark every door and window, set a 30 minute fire rating on the doors into the stair rooms, and put a door schedule on a new A3 sheet with the Level 2 plan beside it.</i> (shortened, full text below)</td></tr>
<tr><td width="118" valign="top"><b>The agent does</b></td><td>80 tool calls: it reads the model, numbers the rooms, tags doors and windows, sets the ratings, builds the schedule and lays out the sheet.</td></tr>
<tr><td width="118" valign="top"><b>Time</b></td><td><b>149 s</b> on the first try, from starting the agent to its last word. The project was already loaded.</td></tr>
<tr><td width="118" valign="top"><b>You get</b></td><td>Marks and ratings in the model, and sheet <b>A-10 Door schedule</b>. Below: the plan and an extract of the door table, Level 2 rows and six of its columns, from the editor.</td></tr>
</table>

<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/agents/mcp-dark.webp"><img src="docs/images/readme/agents/mcp.webp" alt="The run on one card: how the agent connects, the shortened request, the tools it called, the time, the Level 2 plan with numbered rooms and marked doors and windows, and the Level 2 rows of the door schedule" width="100%"></picture></p>

<details>
<summary><b>The full request</b></summary>
<br>

> You are connected to an office building project (4 levels, rooms, walls, doors, windows, structure, pipes and ducts) through the OpenConstructionDesign MCP server. Prepare the door package:
> 1. Number the rooms level by level and mark every door and window.
> 2. Set a 30 minute fire rating on the doors that open into the stair rooms.
> 3. Create a door schedule (mark, level, room, width, height, fire rating) and put it on a new A3 sheet "A-10 Door schedule", with the Level 2 plan beside it.
> 4. Run the checks and report in 5 lines what you changed. Work only through the MCP tools; do not ask questions.

</details>

### 3. An agent without MCP

Nothing to connect. An agent that can write a file and run a command writes a Lua script, builds
the model with `ddc run`, reads the findings of `ddc check`, repairs the script and runs it again.
This is a complete script: a steel portal with bolted end plates.

```lua
local span, height = 6, 3.6
local beam = {from = vec3(0, 0, 3.2), to = vec3(span, 0, 3.2), profile = "IPE 300"}
member{from = beam.from, to = beam.to, profile = beam.profile, role = "beam"}

for _, x in ipairs{0, span} do
  local column = {from = vec3(x, 0, 0), to = vec3(x, 0, height), profile = "HEA 240", roll = "90 deg"}
  member{from = column.from, to = column.to, profile = column.profile, roll = column.roll, role = "column"}
  end_plate_connection{beam = beam, column = column}
end

audit{}
```

```console
$ ddc run --new portal.lua --out portal.ddc
print: audit: 21 parts, 3 members, 2 free ends, 0 near misses, 0 duplicates, 0 clashes, 0 floating groups
ok: 21 elements created, saved portal.ddc

$ ddc check portal.ddc
0 errors, 0 warnings, 0 notes in portal.ddc
```

**A recorded run.** The same agent on the same office, this time with files and the `ddc` command
only, also with version 2.1.0. It is the second run, with a more exact request than the first:

<table>
<tr><td width="118" valign="top"><b>You type</b></td><td><i>Add a steel entrance canopy by the entrance door: columns on base plates with bolts, beams, purlins and a roof deck with a slight fall. Anchors reach at least 150 mm into the footings and 80 mm into the wall.</i> (shortened, full text below)</td></tr>
<tr><td width="118" valign="top"><b>The agent does</b></td><td>Writes <code>canopy.lua</code>, runs it, reads what <code>ddc check</code> reports and repairs, in 4 rounds. Then it cuts the anchor holes with <code>ddc tool</code>.</td></tr>
<tr><td width="118" valign="top"><b>Time</b></td><td><b>650 s</b>, from starting the agent to its last word. The request came with a short hint sheet on the Lua functions.</td></tr>
<tr><td width="118" valign="top"><b>You get</b></td><td>The canopy in the <code>.ddc</code> model, and a script you can keep, change and run again. For the picture, each footing was joined into one body and the steel was given its paint colour by hand afterwards.</td></tr>
</table>

<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/agents/script-dark.webp"><img src="docs/images/readme/agents/script.webp" alt="The run on one card: the shortened request, the script and commands the agent ran, the time, and the steel canopy over the entrance door with a close view of a base plate" width="100%"></picture></p>

<details>
<summary><b>The full request</b></summary>
<br>

> office.ddc in this folder is a 4-level office building, footprint about 18 x 12 m, ground level at z=0. You have no MCP server, only the command line tool ./ddc (run ./ddc --help, ./ddc run --help, ./ddc info office.ddc) and files.
>
> Task: add a steel entrance canopy on the facade that has the entrance door: columns on base plates with bolts, beams fixed to the columns, purlins and a roof deck with a slight fall, clear of the door swing. Write it as a Lua script canopy.lua, run it on the project with ./ddc run office.ddc canopy.lua --out office_canopy.ddc, verify with ./ddc check office_canopy.ddc and fix until your new parts cause no errors.
>
> Lua notes (units metres): part("name", form, "steel #5a626a"); extrude(profile, vec3(x,y,z), vec3(x,y,z)); extrude({{x,y},..}, vec3(0,0,z0), vec3(0,0,z1)) extrudes a plan outline; profile.shs(b,t), profile.rect(w,h), profile.named("IPE 160"); member{from=,to=,profile="HEA 120",role="column"}; plate{outline={{x,y,z},..},thickness=0.015,material="S355"}; bolt{at=vec3,dir=vec3(0,0,1),grip=0.015,diameter=0.016}. Bodies must touch (no floating parts, no gaps under 1 mm).
>
> The fixings must be real: every anchor passes through its base plate and reaches at least 150 mm into the footing concrete, and every wall fixing reaches at least 80 mm into the wall (cut holes so that nothing overlaps). Verify these depths from your geometry and state them. For any warning your parts cause in check, fix it or say why it is expected.
>
> Finish with 5 lines: what you built, how many script rounds, the check result.

</details>

<details>
<summary><b>Single tools from the command line, and Python</b></summary>
<br>

Tools of the catalog also run as single commands. Save this as `walls.json`:

```json
{ "cat": "wall", "level": "Level 1", "title": "Four walls", "items": [
    { "a": [0, 0], "b": [8, 0] }, { "a": [8, 0], "b": [8, 6] },
    { "a": [8, 6], "b": [0, 6] }, { "a": [0, 6], "b": [0, 0] } ] }
```

```sh
ddc new house.ddc --levels 2
ddc tool create_elements @walls.json --project house.ddc --out house2.ddc
ddc open house2.ddc --export ifc4 house.ifc --export xlsx house.xlsx
```

`ddc tool list` prints the catalog, `ddc ai` runs the assistant with your own provider, `ddc gen`
builds a model from a brief without AI, `ddc --help` lists the rest. The
[Python package](python/README.md) gives scripts the same commands (`pip install ./python` from a
checkout; [guide](docs/python-api.md)).

</details>

## What AI agents built

AI agents wrote these models as Lua scripts, in several rounds of look, criticise and repair.

### Hillside house

Two storeys on a gentle slope: a concrete base, a cantilevered timber box above and a terrace on joists.

<p align="center"><img src="docs/images/readme/show/house-hero.webp" alt="Two-storey house at dusk: timber-clad upper floor over a glazed living room, terrace with furniture, planted garden" width="100%"></p>

### Office tower, the facade joint

A 30-storey tower with a unitised curtain wall. This is where the facade meets the floor slab.

<p align="center"><img src="docs/images/readme/show/tower-joint.webp" alt="Cut through the slab edge: cast-in anchor channel, bolted bracket, aluminium mullion, mineral wool, red fire stop and double glazing" width="100%"></p>

### Plant room

Heat pumps, buffer vessels, pump sets and headers. One pump is shown cut open.

<p align="center"><img src="docs/images/readme/show/plant-hero.webp" alt="Plant room: insulated pipes, flanged valves, pump sets on plinths, heat pumps and buffer vessels" width="415"> <img src="docs/images/readme/show/plant-cut.webp" alt="Pump and motor cut open: impeller, shaft, coupling and windings on a base frame" width="415"></p>

### Steel hall

Trusses on rolled columns with bracing and a crane runway, and a column base with its foundation
cut open.

<p align="center"><img src="docs/images/readme/show/steel-hero.webp" alt="Steel hall from inside: roof trusses, columns, a yellow crane girder, racks and a glazed gable" width="415"> <img src="docs/images/readme/show/steel-base.webp" alt="Column base: base plate with anchor bolts on a concrete foundation, cut open to show the reinforcement cage" width="415"></p>

### Gear reducer

Two helical stages with involute teeth, stepped shafts and rolling bearings, and its sheet, drawn
by script.

<p align="center"><img src="docs/images/readme/show/gearbox-hero.webp" alt="Two-stage helical gear reducer with the housing cut open: gears, shafts, bearings and bolts" width="415"> <img src="docs/images/readme/show/gearbox-drawing.webp" alt="Drawing of the gear reducer: section in the shaft plane, end view, dimensions and parts list" width="415"></p>

### Timber reading hall

Tree columns in glued laminated timber branch into a coffered roof. The steel node, seen in the building.

<p align="center"><img src="docs/images/readme/show/timber-node.webp" alt="Steel node at the head of a glulam column: four branches rise from it to a coffered timber roof with skylights" width="100%"></p>

## Say this, get this

From the [product film](https://www.youtube.com/watch?v=A9-fgQRr7X8), recorded with version 2.0.3: four
AI models each got the same three prompts in an empty project. The first one began:

> Build the Eiffel Tower in this empty project as a detailed steel BIM model, in metres, centred on
> 0,0, the four legs on the diagonals of a 124.9 m square base. We go in three turns…

<p align="center"><img src="docs/images/readme/story/eiffel-levels.webp" alt="One of the finished towers after three prompts: the 3D model from the front, and beside it the east elevation from its own drawing sheet with the levels from 0 to 330 m" width="100%"></p>

One of the finished towers after the third prompt, and the elevation from its own drawing sheet.

<details>
<summary><b>The full first prompt</b></summary>
<br>

> Build the Eiffel Tower in this empty project as a detailed steel BIM model, in metres, centred on
> 0,0, the four legs on the diagonals of a 124.9 m square base. We go in three turns; this turn: the
> four masonry piers and foundations, the four curved lattice legs from the ground up to the first
> platform at 57.6 m, the large decorative arches between the legs, and the first platform deck with
> its perimeter girders and railing. Model the legs as real lattice: four corner chords per leg with
> diagonal and horizontal bracing from structural steel beams and columns, the batter of the legs
> following the real curve. Use beams, columns, slabs and railings, wrought iron coloured in the brown
> Eiffel paint; no lofted solids, keep this turn under 6,000 elements so the editor stays fast. Add
> levels Ground and First Platform. Render it from the south-west and the ground to check, then list
> the changes and the element counts.

| Run, three turns each | AI time | Steel members |
|---|---|---|
| 1 | 29:51 | 6,384 |
| 2 | 112:20 | 4,086 |
| 3 | 10:30 | 4,764 |
| 4 | 62:19 | 2,491 |

Figures as shown in the film, which names each model (AI time from the audit log). One run each, so it is an example, not a
benchmark. Another run may differ.

</details>

## Draw by hand

Everything the agents use is on the ribbon too. Draw walls, place openings, and the 3D view is
already there.

<p align="center"><img src="docs/images/readme/story/draw-clip.webp" alt="Clip: four walls are drawn on a plan, a door and windows are placed, and the room is shown in 3D" width="100%"></p>

## Who it is for

<table>
<tr><td width="150" valign="top"><b>Architects</b></td><td>Plans, sections, sheets and a 3D view from one model. <a href="docs/user/getting-started.md">Get started</a></td></tr>
<tr><td width="150" valign="top"><b>Engineers</b></td><td>Structure, building services and model checks. <a href="docs/USER_GUIDE.md">User guide</a></td></tr>
<tr><td width="150" valign="top"><b>Builders and estimators</b></td><td>Quantities, XLSX estimate workbooks and a link to <a href="https://github.com/datadrivenconstruction/OpenConstructionERP">OpenConstructionERP</a> for pricing</td></tr>
<tr><td width="150" valign="top"><b>Developers and agent authors</b></td><td>A command line, Lua, Python and MCP on the same tools. <a href="#work-with-your-ai-agent">AI agents</a></td></tr>
</table>

## Quick start

### For users

1. Get the editor from the [latest release](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest), or ask for the free [browser demo](https://openconstructiondesign.com/demo/) (it sends
   a link to your email; the form asks for your name and company).
2. Draw with the ribbon, or press **Ctrl+J** and describe what you need, for example
   *"two-storey house, 120 m², three bedrooms"*.
3. Check the preview, press **Apply**, then export IFC, PDF sheets or an XLSX estimate workbook.

New to the editor? Read [Getting started](docs/user/getting-started.md).

<details>
<summary><b>Downloads by platform, first start, system requirements</b></summary>
<br>

| Platform | Files in the release | Notes |
|---|---|---|
| **Windows** x64 | `…-windows-x64-setup.exe`, `…-windows-x64.zip` | The zip needs no install: unzip and run `ddc-app.exe`. Primary platform. |
| **macOS** Apple silicon and Intel (beta) | `.dmg`, `.tar.gz` | Built by CI, ad-hoc signed. |
| **Linux** x64 | `.tar.gz` | Built on Ubuntu 22.04 (glibc 2.35), X11 or Wayland. |
| **Linux** ARM64 (beta) | `.tar.gz` | Built by CI. |
| **Browser** | [online demo](https://openconstructiondesign.com/demo/) | WebAssembly with WebGL2 or WebGPU. |

- The system asks once before the first start. Windows: **More info → Run anyway**.
  macOS: **System Settings → Privacy & Security → Open Anyway**, or
  `xattr -dr com.apple.quarantine /Applications/OpenConstructionDesign.app`.
- If the window does not open or the view looks broken, start `ddc-app --safe-graphics`.
- Graphics: Direct3D 12, Vulkan or OpenGL on Windows, Metal on macOS.
- Every package also contains the `ddc` command-line tool. Each release ships `SHA256SUMS.txt` and
  `AV-SCAN.txt`, a ClamAV scan of every download.

</details>

### For AI agents (MCP)

**Editor open:** turn on **MCP server** in the AI settings and copy the client config it shows. It
listens on `127.0.0.1:47621` only, with a token you can revoke in one click.

```json
{ "mcpServers": { "ddc-editor": {
    "type": "http", "url": "http://127.0.0.1:47621/mcp",
    "headers": { "Authorization": "Bearer <token>" } } } }
```

An agent works on a draft and asks you to apply it. `/mcp?tools=core` offers a short list of ten
tools that reaches all the others. More: [AI assistant](docs/user/ai-assistant.md).

**Editor closed:** the client starts `ddc` itself; `ddc guide` prints the steps for the agent.

```json
{ "mcpServers": { "ddc": {
    "command": "ddc", "args": ["mcp", "stdio", "--compact", "--out", "house.ddc"] } } }
```

**No window:** make four walls with the same tools. Save this as `walls.json`:

```json
{ "cat": "wall", "level": "Level 1", "title": "Four walls", "items": [
    { "a": [0, 0], "b": [8, 0] }, { "a": [8, 0], "b": [8, 6] },
    { "a": [8, 6], "b": [0, 6] }, { "a": [0, 6], "b": [0, 0] } ] }
```

```sh
ddc new house.ddc --levels 2
ddc tool create_elements @walls.json --project house.ddc --out house2.ddc
ddc open house2.ddc --export ifc4 house.ifc --export xlsx house.xlsx
```

<details>
<summary><b>More: headless MCP server, Lua, Python</b></summary>
<br>

```sh
ddc tool list                                  # every tool of the assistant's catalog
ddc tool serve --project house.ddc --out house3.ddc --port 47622 --token-file token.txt
ddc run --new script.lua --out model.ddc       # run a Lua script on an empty project
```

`ddc tool serve` offers the catalog over MCP until its input closes, then saves the writes to
`--out`. A `ddc tool` write never overwrites the input. `ddc ai` runs the assistant with your own
provider, `ddc gen` builds a model from a brief without AI, `ddc --help` lists the rest. The
[Python package](python/README.md) gives scripts the same commands (`pip install ./python` from a
checkout; [guide](docs/python-api.md)).

</details>

### For developers

You need Git, a C compiler (MSVC build tools on Windows) and Rust 1.89 or newer via
[rustup](https://rustup.rs/).

```sh
git clone https://github.com/datadrivenconstruction/OpenConstructionDesign.git
cd OpenConstructionDesign
cargo build --release -p ddc-app -p ddc-cli --features ddc-cli/link
cargo run --release -p ddc-app             # the editor
```

The editor is written in Rust with its own geometry kernel and file readers.
Details: [building](docs/BUILDING.md) · [architecture](docs/ARCHITECTURE.md) ·
[browser build](docs/BROWSER.md).

<details>
<summary><b>Everything in more detail</b></summary>
<br>

| Area | What you get |
|---|---|
| **Elements** | Levels, grids, layered walls with joins, floors, ceilings, roofs, stairs, railings, ramps, curtain walls, doors, windows, openings, rooms and zones; columns, beams, braces, trusses, footings, rebar, steel connections; ducts, pipes, cable carriers, fixtures. |
| **Families** | Size tables read by formulas, sandboxed Lua geometry, union, subtract and intersect of bodies, engraved lettering, fillets with a changing radius. One type exports as GLB or STEP. [Guide](docs/user/families.md). |
| **Drawings** | Assembly sheet for chosen elements in one command, saved 3D views as line drawings on sheets, hatch and line legends, drawing register, documents as `.odt`. |
| **Checks and versions** | Integrity, clash and rule checks after each Apply. IDS editor with HTML, XLSX and PDF reports. Versions with names, branches and a 3D comparison with changed quantities and costs. |
| **AI** | Floor plans from a room list, furniture placed by its surroundings, automatic checks of what the AI built with repair, pictures and scanned PDF pages placed under the plan at a known scale. |
| **Site** | 619 coordinate systems by name, code or zone; terrain, neighbouring buildings and roads from OpenStreetMap and open elevation tiles, loaded only when you ask; sunlit hours of a point. |
| **Structure and energy** | Analytical model, natural periods and mode shapes, heating loads, gbXML and EnergyPlus IDF export. An engineer can mark runs as checked with a name. |
| **Automation** | The `ddc` command line, Lua scripts ([recipes](crates/script/data/recipes)), JSON edit scripts, a Python package. |
| **Interface** | 45 languages, English as source and fallback; Solid, Lines and Classic icon styles; a Touch density. |

</details>

## Formats

IFC2X3, IFC4 and IFC4.3 in and out. Also DWG, DXF, PDF, XLSX, glTF, STEP, BCF and IDS.
The original file is never modified. Details: [formats and IFC round trip](docs/user/formats.md).

<details>
<summary><b>Format table</b></summary>
<br>

| Format | Open | Save or export |
|---|---|---|
| `.ddc` project (SQLite) | yes, from every earlier release | yes |
| IFC2X3, IFC4, IFC4X1 to IFC4X3, `.ifczip` | yes | IFC2X3, IFC4, IFC4.3 |
| `.dwg` | R13 to R2018 and later: lines, polylines, curves, hatches, text, dimensions, leaders, tables, blocks with attributes | sheets as DWG R2000: lines, polylines, arcs, circles, hatches, text, blocks with attributes |
| `.dxf` | text and binary, the same entities as DWG | no |
| PDF | as an underlay | sheets |
| SVG | no | sheets |
| XLSX | yes, parameter round trip | parameters, estimate workbook, COBie |
| CSV | no | element table |
| glTF/GLB, STEP, STL, OBJ | yes | GLB, STEP AP214/AP242, STL, OBJ |
| 3MF | no | yes |
| BCF 2.1 and 3.0 | yes | yes |
| IDS | yes | yes |
| gbXML, EnergyPlus IDF | no | energy model |
| `.rvt`, `.rfa` | only through an optional bridge module, not part of this repository ([protocol](docs/plugins/BRIDGE_PROTOCOL.md)) | no |

</details>

## Videos

<p align="center">
  <a href="https://www.youtube.com/watch?v=A9-fgQRr7X8"><img src="docs/images/readme/v-film.webp" alt="Play on YouTube: AI builds the Eiffel Tower in CAD-BIM" width="100%"></a>
  <br><b>Four AI models build the Eiffel Tower</b> · the product film, 2 min 20 s
</p>

<p align="center">
  <a href="https://www.youtube.com/watch?v=X06cIaroAeI"><img src="docs/images/readme/v-erp-qto.webp" alt="Play on YouTube: quantities, BOQ and estimating in OpenConstructionERP" width="49%"></a>
  <a href="https://www.youtube.com/watch?v=vENnh7bBVVM"><img src="docs/images/readme/v-erp.webp" alt="Play on YouTube: OpenConstructionERP, one building, one source of truth" width="49%"></a>
  <br><sub>The companion project, OpenConstructionERP: quantities, BOQ and estimating (12 min) · one building, one source of truth (2 min 37 s)</sub>
</p>

Short silent clips of walls, openings and properties are on the
[website](https://openconstructiondesign.com).

## Documentation

| Document | Contents |
|---|---|
| [Getting started](docs/user/getting-started.md) | First model, files, saving |
| [User guide](docs/USER_GUIDE.md) | Core workflows and shortcuts |
| [AI assistant](docs/user/ai-assistant.md) | Providers, preview, Apply, MCP |
| [Families](docs/user/families.md) | Parametric families and size tables |
| [Formats](docs/user/formats.md) | Formats, IFC round trip, project versions |
| [Video and frames](docs/user/video-and-frames.md) | Images and videos of a model |
| [Python API](docs/python-api.md) | Scripts and notebooks |
| [Moving from `.rvt` projects](docs/migrate-from-rvt.md) | Concept map and import paths |
| [Changelog](CHANGELOG.md) | What changed in each release |
| [Support](SUPPORT.md) | Questions and bug reports |

## Contributing

Contributions are welcome; read [CONTRIBUTING.md](CONTRIBUTING.md). Every contributor signs the
[Contributor License Agreement](CLA.md) and signs off each commit (`git commit -s`). Follow the
[Code of Conduct](CODE_OF_CONDUCT.md). Questions and ideas go to
[issues](https://github.com/datadrivenconstruction/OpenConstructionDesign/issues). If the project
is useful to you, a star helps others find it.

## Security

Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md), not in public issues.
The AI sees tool results marked as untrusted data.

## Licence

[GNU Affero General Public License, version 3 only](LICENSE) (AGPL-3.0-only). If you run a
modified version as a network service, you must offer its source to that service's users.
Third-party components keep their own licences; see [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt),
[NOTICE](NOTICE) and [data licences](DATA_LICENSES.md). Where the AGPL does not fit, there is a
[commercial licence](COMMERCIAL.md).

<p align="center">
  <sub>Part of the DataDrivenConstruction family:
  <a href="https://github.com/datadrivenconstruction/OpenConstructionERP">OpenConstructionERP</a> ·
  <a href="https://openconstructionacademy.com">OpenConstructionAcademy</a></sub>
</p>
