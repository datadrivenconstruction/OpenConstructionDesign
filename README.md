<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/hero-dark.webp">
    <img src="docs/images/readme/hero-light.webp" alt="OpenConstructionDesign. Describe it, AI builds it, you press Apply. Free, open-source CAD-BIM editor with IFC in and out, shown with a 3D housing block, a floor plan, building services and an AI draft waiting for Apply" width="100%">
  </picture>
</p>

<h2 align="center">OpenConstructionDesign</h2>

<p align="center"><b>A free, open-source CAD-BIM editor that you and your AI use with the same tools.</b></p>

<p align="center">
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><img src="docs/images/readme/btn-windows.svg" alt="Download for Windows" width="200"></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><img src="docs/images/readme/btn-macos.svg" alt="Download for macOS" width="200"></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><img src="docs/images/readme/btn-linux.svg" alt="Download for Linux" width="200"></a>
  <br>
  <a href="https://openconstructiondesign.com/demo/"><img src="docs/images/readme/btn-browser.svg" alt="Try it in the browser" width="200"></a>
  <a href="https://www.youtube.com/watch?v=A9-fgQRr7X8"><img src="docs/images/readme/btn-video.svg" alt="Watch the video on YouTube" width="200"></a>
</p>

<p align="center">
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><img src="https://img.shields.io/github/v/release/datadrivenconstruction/OpenConstructionDesign?style=flat-square&label=release&color=1d4ed8" alt="Latest release"></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases"><img src="https://img.shields.io/github/downloads/datadrivenconstruction/OpenConstructionDesign/total?style=flat-square&color=1d4ed8" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-AGPL--3.0-1d4ed8?style=flat-square" alt="Licence: AGPL-3.0"></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/datadrivenconstruction/OpenConstructionDesign/ci.yml?branch=main&style=flat-square&label=CI" alt="CI status"></a>
</p>

<p align="center">
  <a href="#work-with-your-ai-agent">Work with your AI agent</a> ·
  <a href="#what-ai-agents-built">What AI agents built</a> ·
  <a href="#draw-by-hand">Draw by hand</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#formats">Formats</a> ·
  <a href="#videos">Videos</a> ·
  <a href="#limits">Limits</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="https://openconstructiondesign.com">Website</a>
</p>

<p align="center"><b>You and your AI agent work on one real model.</b></p>
<!-- MEASURED FACT: one sentence from the final recorded run, with what the time covers. No number before it arrives. -->

## Work with your AI agent

<p align="center">
  <picture>
    <source media="(max-width: 700px) and (prefers-color-scheme: dark)" srcset="docs/images/readme/ways-dark-phone.svg">
    <source media="(max-width: 700px)" srcset="docs/images/readme/ways-light-phone.svg">
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/ways-dark.svg">
    <img src="docs/images/readme/ways-light.svg" alt="Three ways to work with an AI agent: in the editor with a preview and Apply, your own agent through MCP, or Lua scripts that are run and checked. All three work on one .ddc model, which exports IFC, DWG, PDF and XLSX." width="100%">
  </picture>
</p>

### In the editor

Press **Ctrl+J** and say what you need. The change arrives as a preview, and your model stays as it
is until you press **Apply**. Apply is one undo step.

**1. Describe it.**

<p align="center"><img src="docs/images/readme/story/step-describe.webp" alt="An empty plan with the AI assistant open and the request typed: a small house, four outer walls and one partition" width="720"></p>

**2. Check the preview.** The draft is shown in green on the plan. The model is not changed yet.

<p align="center"><img src="docs/images/readme/story/step-preview.webp" alt="Draft preview: five green walls on the plan, the note model unchanged, and the Apply and Reject buttons" width="720"></p>

**3. Apply, then export.** One undo step. Export IFC, PDF sheets or an XLSX estimate workbook.

<p align="center"><img src="docs/images/readme/story/step-apply.webp" alt="After Apply: the walls are in the model, the panel reports 5 applied changes with Undo, and the properties show Export to XLSX" width="720"></p>

### Your own agent, through MCP

**Editor open:** turn on **MCP server** in the AI settings and copy the client config it shows. It
listens on `127.0.0.1:47621` only, with a token you can revoke in one click.

```json
{ "mcpServers": { "ddc-editor": {
    "type": "http", "url": "http://127.0.0.1:47621/mcp",
    "headers": { "Authorization": "Bearer <token>" } } } }
```

An agent works on a draft and asks you to apply it. `/mcp?tools=core` offers a short list of ten
tools that reaches all the others. More: [AI assistant](docs/user/ai-assistant.md).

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

`ddc tool serve` saves when its input closes; nobody presses Apply there.

### Scripts and command line

The agent writes a Lua script, runs it, reads the check findings, repairs the script and runs it
again. A run writes a new file and leaves its input as it is.

```sh
ddc run --new script.lua --out model.ddc
ddc check model.ddc
```

<!-- WATCH AN AGENT WORK: add "## Watch an agent work", the clip and the measured time line when they exist. -->

## What AI agents built

AI agents wrote these models as Lua scripts, in several rounds of look, criticise and repair. They
run with ddc 2.1.0.

<!-- Captions and element counts are provisional: they follow the finished model and its picture. -->

### Plant room

<p align="center"><img src="docs/images/readme/show/plant-hero.webp" alt="Plant room" width="100%"></p>

<table>
<tr>
<td width="33%" valign="top"><img src="docs/images/readme/show/plant-joint.webp" alt="A flanged joint" width="100%"><br><b>A flanged joint</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/plant-cut.webp" alt="Cut open" width="100%"><br><b>Cut open</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/plant-drawing.webp" alt="Plan" width="100%"><br><b>Plan</b></td>
</tr>
</table>

Two water-to-water heat pumps, a plate heat exchanger, two buffer vessels, pump sets, headers, valves and supports. 2,849 elements. It is not a finished design.

```sh
ddc run --new examples/showcase/plant/plant_room.lua --out plant_room.ddc --allow-many
```

### Gear reducer

<p align="center"><img src="docs/images/readme/show/gearbox-hero.webp" alt="Gear reducer" width="100%"></p>

<table>
<tr>
<td width="33%" valign="top"><img src="docs/images/readme/show/gearbox-joint.webp" alt="Gear mesh" width="100%"><br><b>Gear mesh</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/gearbox-cut.webp" alt="Opened up" width="100%"><br><b>Opened up</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/gearbox-drawing.webp" alt="Drawing" width="100%"><br><b>Drawing</b></td>
</tr>
</table>

Not only buildings: a two-stage helical reducer with involute teeth, stepped shafts, bearings, seals and a split housing. 607 elements. No strength calculation is made or implied.

```sh
ddc run --new examples/showcase/gearbox/gearbox.lua --out gearbox.ddc
```

### Office tower

<p align="center"><img src="docs/images/readme/show/tower-hero.webp" alt="Office tower" width="100%"></p>

<table>
<tr>
<td width="33%" valign="top"><img src="docs/images/readme/show/tower-joint.webp" alt="Curtain wall joint" width="100%"><br><b>Curtain wall joint</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/tower-cut.webp" alt="Typical floor" width="100%"><br><b>Typical floor</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/tower-drawing.webp" alt="Floor plan" width="100%"><br><b>Floor plan</b></td>
</tr>
</table>

A 30-storey office tower with a unitised curtain wall. 13,083 solids with its surroundings.

```sh
ddc run --new examples/showcase/tower/tower.lua --out shell.ddc --allow-many
ddc run shell.ddc examples/showcase/tower/tower.lua --out tower.ddc --allow-many --param view=site
```

### Steel hall

<p align="center"><img src="docs/images/readme/show/steel-hero.webp" alt="Steel hall" width="100%"></p>

<table>
<tr>
<td width="33%" valign="top"><img src="docs/images/readme/show/steel-joint.webp" alt="One truss joint" width="100%"><br><b>One truss joint</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/steel-cut.webp" alt="Column base and foundation" width="100%"><br><b>Column base and foundation</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/steel-drawing.webp" alt="Section" width="100%"><br><b>Section</b></td>
</tr>
</table>

Welded and bolted trusses on rolled columns, purlins, bracing and a crane runway. 8,410 elements.

```sh
ddc run --new examples/showcase/steel/steel_hall.lua --out hall.ddc
```

### Timber hall

<p align="center"><img src="docs/images/readme/show/timber-hero.webp" alt="Timber hall" width="100%"></p>

<table>
<tr>
<td width="33%" valign="top"><img src="docs/images/readme/show/timber-joint.webp" alt="One tree joint" width="100%"><br><b>One tree joint</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/timber-cut.webp" alt="The joint taken apart" width="100%"><br><b>The joint taken apart</b></td>
<td width="33%" valign="top"><img src="docs/images/readme/show/timber-drawing.webp" alt="Section" width="100%"><br><b>Section</b></td>
</tr>
</table>

Glued laminated timber: tree columns branching into a coffered roof. 15,289 elements.

```sh
ddc run --new examples/showcase/timber/timber_hall.lua --out timber.ddc
```

They show geometry, not checked designs.

## Say this, get this

This comes from the [product film](https://www.youtube.com/watch?v=A9-fgQRr7X8): four AI models were
each given the same three prompts in an empty project. It was recorded with version 2.0.3.
The first prompt began:

> Build the Eiffel Tower in this empty project as a detailed steel BIM model, in metres, centred on
> 0,0, the four legs on the diagonals of a 124.9 m square base. We go in three turns…

<p align="center"><img src="docs/images/readme/story/eiffel-orbit.webp" alt="Clip from the film: an orbit around the steel Eiffel Tower model built by one of the AI models, then a close view of a base shoe" width="720"></p>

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

</details>

The film also shows a set of 9 drawing sheets for a house that an AI model made.

<p align="center"><img src="docs/images/readme/story/sheet-ai.webp" alt="Frame from the film: part of a drawing sheet with dimensions and room areas, one of nine sheets made by an AI model" width="720"></p>

## Draw by hand

Draw walls, place openings, and the 3D view is already there.

<p align="center"><img src="docs/images/readme/story/draw-clip.webp" alt="Clip: four walls are drawn on a plan, a door and windows are placed, and the room is shown in 3D" width="720"></p>

<table>
<tr>
<td width="50%" valign="top"><img src="docs/images/readme/story/draw-plan.webp" alt="Before: a floor plan with four walls, a door and windows" width="100%"><br><b>You draw the plan</b></td>
<td width="50%" valign="top"><img src="docs/images/readme/story/draw-3d.webp" alt="After: the same walls, door and windows as a 3D model" width="100%"><br><b>You get the 3D model</b></td>
</tr>
</table>

## Who it is for

**Architects.** Plans, sections, sheets and a 3D view from one model.
[Get started](docs/user/getting-started.md).

**Engineers.** Structure, building services and model checks. Results are preliminary and need your
review. [User guide](docs/USER_GUIDE.md).

**Builders and estimators.** Quantities, XLSX estimate workbooks and a link to
[OpenConstructionERP](https://github.com/datadrivenconstruction/OpenConstructionERP) for pricing.

**Developers and agent authors.** A command line, Lua, Python and MCP on the same tools.
[Agents](#work-with-your-ai-agent).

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
| **macOS** Apple silicon and Intel (beta) | `.dmg`, `.tar.gz` | Built by CI, not yet tested on a Mac, ad-hoc signed, not notarized. |
| **Linux** x64 | `.tar.gz` | Built on Ubuntu 22.04 (glibc 2.35), X11 or Wayland. |
| **Linux** ARM64 (beta) | `.tar.gz` | Built by CI, not yet tested on ARM hardware. |
| **Browser** | [online demo](https://openconstructiondesign.com/demo/) | WebAssembly, WebGL2 or WebGPU; touch and small screens are view only. |

- The downloads are not code-signed yet, so the system warns once. Windows: **More info → Run anyway**.
  macOS: **System Settings → Privacy & Security → Open Anyway**, or
  `xattr -dr com.apple.quarantine /Applications/OpenConstructionDesign.app`.
- If the window does not open or the view looks broken, start `ddc-app --safe-graphics`.
- Graphics: Direct3D 12, Vulkan or OpenGL on Windows, Metal on macOS.
- Every package also contains the `ddc` command-line tool. Each release ships `SHA256SUMS.txt` and
  `AV-SCAN.txt`, a ClamAV scan of every download.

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
| `.dwg` (R13 and newer) | yes, partial coverage | sheets |
| `.dxf` | yes, partial coverage | no |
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
  <a href="https://www.youtube.com/watch?v=A9-fgQRr7X8"><img src="docs/images/readme/v-film.webp" alt="Play on YouTube: AI builds the Eiffel Tower in CAD-BIM" width="720"></a>
  <br><b>Four AI models build the Eiffel Tower</b> · the product film, 2 min 20 s
</p>

<p align="center">
  <a href="https://www.youtube.com/watch?v=X06cIaroAeI"><img src="docs/images/readme/v-erp-qto.webp" alt="Play on YouTube: quantities, BOQ and estimating in OpenConstructionERP" width="356"></a>
  <a href="https://www.youtube.com/watch?v=vENnh7bBVVM"><img src="docs/images/readme/v-erp.webp" alt="Play on YouTube: OpenConstructionERP, one building, one source of truth" width="356"></a>
  <br><sub>The companion project, OpenConstructionERP: quantities, BOQ and estimating (12 min) · one building, one source of truth (2 min 37 s)</sub>
</p>

Short silent clips of walls, openings and properties are on the
[website](https://openconstructiondesign.com).

## Limits

- **Early software.** The project format, APIs and interface can still change; keep your originals
  and an IFC export for long-term storage.
- **Engineering results are preliminary.** Sizing of services, cable currents, modal analysis,
  heating loads and the member checks of generated lattices are no proof of compliance with a
  standard. A qualified engineer has to check them.
- **AI makes mistakes.** Read the preview before Apply.
- **Imports are partial.** DWG and DXF cover common building elements and geometry; elements
  without an IFC equivalent are exported as proxies.
- **Builds are not code-signed**; macOS and Linux ARM64 are beta.
- **Browser demo** needs a free access link by email. It has no Lua, MCP server or local AI keys;
  very large models can be slow.
- **Site data** needs an internet connection and is only as good as the open data at the place.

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
The AI sees tool results marked as untrusted data, and an allow-list says which hosts the editor
may call.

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
