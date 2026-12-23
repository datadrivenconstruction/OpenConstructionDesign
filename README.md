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
  <a href="#tour">Tour</a> ·
  <a href="#features">Features</a> ·
  <a href="#how-it-connects">How it connects</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#formats">Formats</a> ·
  <a href="#videos">Videos</a> ·
  <a href="#limits">Limits</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="https://openconstructiondesign.com">Website</a>
</p>

## Tour

<p align="center">
  <img src="docs/images/readme/tour.webp" alt="Ten second tour: a housing block in 3D, then draw walls, place doors and windows, edit in the live schedule, check the walls in 3D, ask the AI, preview its draft and press Apply, and end on the drawings and 3D model of the block" width="900">
</p>

Draw by hand, or describe what you need. AI changes arrive as a preview, and your model stays as
it is until you press **Apply**. A project is one SQLite file that holds the model and its full
change history. Bring your own AI provider or a local model server; hand modelling needs none.

## Features

<table>
<tr>
<td width="50%" valign="top"><img src="docs/images/readme/f-3d.webp" alt="A two-storey house in the realistic 3D view with a low evening sun" width="100%"><br><b>Drawing and 3D</b><br>Walls, floors, roofs, stairs, curtain walls, doors, windows, rooms. A realistic view with sun and shadows.</td>
<td width="50%" valign="top"><img src="docs/images/readme/f-ai.webp" alt="The AI assistant panel with its plan of 488 elements and the Apply button, shown again enlarged" width="100%"><br><b>AI assistant and MCP</b><br>Plans buildings and services, edits the model, puts an attached plan picture under the drawing at scale. You preview, then Apply.</td>
</tr>
<tr>
<td valign="top"><img src="docs/images/readme/f-drawings.webp" alt="Floor plan of an apartment block with numbered rooms and their areas, walls, doors, furniture and grid lines" width="100%"><br><b>Drawings and sheets</b><br>Plans, sections, elevations, dimensions, live schedules and title blocks. Export to PDF, SVG and DWG.</td>
<td valign="top"><img src="docs/images/readme/f-ifc.webp" alt="IDS check result in the editor: walls fail the fire rating rule, 306 of 666 pass, the failing elements are listed" width="100%"><br><b>IFC, IDS and BCF</b><br>IFC2X3, IFC4 and IFC4.3 in and out, IDS checks with the failing elements listed, markups and BCF issues.</td>
</tr>
<tr>
<td valign="top"><img src="docs/images/readme/f-mep.webp" alt="Pipe runs, tanks and structure of a process plant" width="100%"><br><b>Building services (MEP)</b><br>Ducts, pipes, cable carriers and fixtures in the same model. Automatic sizing is preliminary.</td>
<td valign="top"><img src="docs/images/readme/f-structure.webp" alt="A steel dome gridshell in 3D, made with the Gridshell tool" width="100%"><br><b>Structure</b><br>Columns, beams, trusses, footings, rebar, steel connections and modal analysis. An engineer must check results.</td>
</tr>
<tr>
<td valign="top"><img src="docs/images/readme/f-connections.webp" alt="Precast concrete columns and beams joined by dowel connections" width="100%"><br><b>Families, parts and connections</b><br>Parametric families with types and size tables. STEP, glTF and OBJ parts load into the library.</td>
<td valign="top"><img src="docs/images/readme/f-erp.webp" alt="Estimate positions in OpenConstructionERP with units and quantities taken from the model" width="100%"><br><b>Quantities and ERP link</b><br>Schedules, XLSX workbooks and a two-way link with OpenConstructionERP, which does the pricing.</td>
</tr>
</table>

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

<p align="center">
  <img src="docs/images/readme/f-scripts.webp" alt="A twisted diagrid tower generated by a Lua script" width="480">
  <br><sub>A Lua recipe builds this twisted diagrid tower.</sub>
</p>

</details>

## How it connects

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/flow-dark.svg">
    <img src="docs/images/readme/flow-light.svg" alt="You, the AI assistant and agents or scripts all work through one catalog of editing tools on one .ddc project file; AI and MCP changes are drafts until Apply. IFC, DWG, DXF, STEP, glTF, XLSX, BCF and IDS go in; IFC, PDF, SVG, DWG, XLSX, BCF, GLB, STEP and gbXML come out; OpenConstructionERP is linked both ways" width="640">
  </picture>
</p>

## Quick start

### For users

1. Get the editor from the [latest release](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest), or open the [browser demo](https://openconstructiondesign.com/demo/).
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

### For AI agents (MCP)

Turn on **MCP server** in the editor's AI settings and copy the client config it shows. It listens
on `127.0.0.1:47621` only, with a token you can revoke in one click.

```json
{ "mcpServers": { "ddc-editor": {
    "type": "http", "url": "http://127.0.0.1:47621/mcp",
    "headers": { "Authorization": "Bearer <token>" } } } }
```

An agent works on a draft and asks you to apply it. `/mcp?tools=core` offers a short list of ten
tools that reaches all the others. More: [AI assistant](docs/user/ai-assistant.md).

If an agent does not connect, press **Check connection** or run `ddc mcp check`: it says what is
wrong and what to do. An agent that starts programs can use the command `ddc mcp stdio` instead of
the address; it reads the current token itself.

<details>
<summary><b>Without a window: command line and Python</b></summary>
<br>

```sh
ddc new house.ddc --levels 2                      # an empty project
ddc tool list                                     # every tool of the assistant's catalog
ddc tool create_elements @walls.json --project house.ddc --out house2.ddc
ddc render house2.ddc                             # a PNG of it, no window
ddc open house2.ddc --export ifc4 house.ifc --export xlsx house.xlsx
ddc gen --brief crates/io/contract/examples/brief.de-residential.json --out housing.ddc
```

A `ddc tool` write is one undo step saved to `--out`, never over the input. `ddc run` executes a
Lua script, `ddc ai` runs the assistant with your own provider, `ddc gen` builds a model from a
brief without AI, `ddc --help` lists the rest.

Work in stages: write a stage, check it (`ddc tool run_checks`), render it (`ddc render`, with
`--plan <level>` for a plan), look at the picture, correct, then go on.

The [Python package](python/README.md) gives scripts and notebooks the same commands
(`pip install ./python` from a checkout; [guide](docs/python-api.md)).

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

## Formats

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

The original file is never modified. Details: [formats and IFC round trip](docs/user/formats.md).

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
- **Browser version** has no AI panel, Lua or MCP; very large models can be slow.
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
