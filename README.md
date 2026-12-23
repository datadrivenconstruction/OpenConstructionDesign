<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/design-mark-dark.svg">
    <img src="docs/brand/design-mark-light.svg" alt="OpenConstructionDesign logo" width="64" height="64">
  </picture>
</p>

<h1 align="center">OpenConstructionDesign</h1>

<p align="center"><b>Free, open-source CAD-BIM editor. Describe it &mdash; AI builds it.</b><br>
You and your AI edit the same model with the same tools · IFC in and out · works offline, no account.</p>

<p align="center">
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><img src="https://img.shields.io/github/v/release/datadrivenconstruction/OpenConstructionDesign?style=flat-square&label=release&color=3b6cf6" alt="Latest release"></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases"><img src="https://img.shields.io/github/downloads/datadrivenconstruction/OpenConstructionDesign/total?style=flat-square&color=3b6cf6" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-AGPL--3.0-3b6cf6?style=flat-square" alt="Licence: AGPL-3.0"></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/datadrivenconstruction/OpenConstructionDesign/ci.yml?branch=main&style=flat-square&label=CI" alt="CI status"></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/stargazers"><img src="https://img.shields.io/github/stars/datadrivenconstruction/OpenConstructionDesign?style=flat-square&color=0f172a" alt="GitHub stars"></a>
</p>

<p align="center">
  <a href="#download">Download</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#features">Features</a> ·
  <a href="#formats">Formats</a> ·
  <a href="#how-it-compares">Compare</a> ·
  <a href="#limits">Limits</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="https://openconstructiondesign.com">Website</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme-hero-dark.webp">
    <img src="docs/images/readme-hero-light.webp" alt="OpenConstructionDesign: the editor with an AI draft of 488 elements waiting for Apply, the housing block in 3D, and the estimate priced from the model in OpenConstructionERP" width="100%">
  </picture>
</p>

OpenConstructionDesign is a CAD-BIM editor written in Rust, with its own geometry kernel and file
readers. Ask the built-in assistant, connect an agent over MCP or script it from the command line:
every change arrives as a preview, and nothing touches your model until you press **Apply**.
A project is one SQLite file with the model and its full change history.

## Download

<p align="center">
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/images/download-windows-dark.webp">
      <img src="docs/images/download-windows-light.webp" alt="Download for Windows" width="300"></picture></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/images/download-linux-dark.webp">
      <img src="docs/images/download-linux-light.webp" alt="Download for Linux" width="300"></picture></a>
</p>

**[Latest release](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest)** · [what changed in each release](CHANGELOG.md)

| Platform | Download | Notes |
|---|---|---|
| **Windows** x64 | [Installer (`…-windows-x64-setup.exe`)](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest) · [Portable (`…-windows-x64.zip`)](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest) | The zip needs no install: unzip and run `ddc-app.exe`. |
| **macOS** Apple silicon (beta) | [.dmg](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest) · [.tar.gz](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest) | Built by CI, not yet tested on a Mac, ad-hoc signed, not notarized. |
| **macOS** Intel (beta) | [.dmg](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest) · [.tar.gz](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest) | Same as above. |
| **Linux** x64 | [.tar.gz](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest) | Built on Ubuntu 22.04 (glibc 2.35). |
| **Linux** ARM64 (beta) | [.tar.gz](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest) | Built by CI, not yet tested on ARM hardware. |
| **Browser** | [Online demo](https://openconstructiondesign.com/demo/) | Same code compiled to WebAssembly, nothing to install. |

Every package also contains the `ddc` command-line tool. The downloads are not code-signed yet,
so the system warns once: on Windows choose **More info → Run anyway**; on macOS copy the app to
Applications, and if it is blocked choose **System Settings → Privacy & Security → Open Anyway** or run
`xattr -dr com.apple.quarantine /Applications/OpenConstructionDesign.app`. Checksums and a virus scan report are on the release
page (see [Security](#security)).

## Quick start

1. **Download and start** the editor for your system (above). If the window does not open or the
   view looks broken, start `ddc-app --safe-graphics`.
2. **Describe what you need** in the AI assistant (Ctrl+J), for example *"two-storey house, 120 m², three
   bedrooms"*, using your own provider or a local model, or draw walls, floors and roofs by hand
   from the ribbon. Without AI, `ddc gen --brief brief.json --out model.ddc` builds a
   model from a brief file.
3. **Check the preview, press Apply**, then export IFC, PDF sheets or an XLSX estimate workbook,
   or publish the model to OpenConstructionERP for pricing.

New to the editor? Read [Getting started](docs/user/getting-started.md).

## Features

| Area | What you get |
|---|---|
| **AI design and edit** | Describe a building or a change in plain words. The assistant, an MCP agent and `ddc tool` all use **one catalog of tools**, the same ones you use by hand. Drafts show in plan and 3D; **Apply** makes them one undo step. Bring your own provider or a local model; no AI request is made without one. |
| **Full CAD-BIM elements** | Levels, grids, layered walls with joins, floors, ceilings, roofs, stairs, railings, ramps, curtain walls, doors, windows, openings, rooms and zones; columns, beams, braces, trusses, footings, rebar and steel connections; ducts, pipes, cable carriers and fixtures; parametric families. |
| **Drawings and schedules** | Plans, sections, elevations and 3D views, dimensions and tags; live schedules; sheets with title blocks exported to PDF, SVG and DWG. |
| **Open formats** | IFC2X3, IFC4 and IFC4.3 in and out; DWG and DXF import, sheets as DWG; PDF underlays; XLSX, CSV, glTF/GLB, STEP, STL, OBJ, 3MF, BCF, IDS, gbXML and EnergyPlus IDF. [Full table](#formats). |
| **Site and surroundings** | Coordinate systems by name, code or zone; ground heights, neighbouring buildings and roads from OpenStreetMap and open elevation tiles, loaded only when you ask for them. |
| **Structure** | Analytical model of the frame and **modal analysis**: natural periods, shares of the mass in motion and mode shapes in 3D. A qualified engineer has to check the result. |
| **ERP link, two-way** | `ddc publish` sends a revision package with a stable key per element and quantities to [OpenConstructionERP](https://openconstructionerp.com), which prices it into an estimate, schedule and procurement; `ddc gen --brief` turns an ERP project brief into a model. Works offline with files; the editor never invents a cost. |
| **Checks and history** | Integrity, clash and rule checks after each Apply. Every edit is a journaled, undoable step with its author; versions can be compared. |
| **Automation** | The `ddc` CLI, sandboxed Lua scripts ([recipes](crates/script/data/recipes)) and JSON edit scripts. |
| **45 interface languages** | English is the source and fallback; the [website](https://openconstructiondesign.com) is in 38 languages. |

<table>
<tr>
<td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-wall-props-dark.webp"><img src="docs/images/editor-wall-props-light.webp" alt="A wall selected on the plan with the Modify Walls ribbon and the Properties panel" width="100%"></picture><br><sub><b>Edit by hand.</b> Select a wall: type, sizes and quantities are right there.</sub></td>
<td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-ai-build-dark.webp"><img src="docs/images/editor-ai-build-light.webp" alt="The AI assistant has drafted a house: 488 elements as a green preview with Apply and Reject" width="100%"></picture><br><sub><b>Preview, then Apply.</b> The AI drafts through the same tools; your model changes only on Apply.</sub></td>
</tr>
<tr>
<td><img src="docs/images/editor-mep-services.webp" alt="Housing block in four layers: architecture, supply air, extract air, fixtures" width="100%"><br><sub><b>Services.</b> Ducts, pipes and fixtures in the same model.</sub></td>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-sheet-schedule-dark.webp"><img src="docs/images/editor-sheet-schedule-light.webp" alt="Sheet A-601 with a title block and a wall schedule" width="100%"></picture><br><sub><b>Sheets and schedules.</b> A schedule is a live view of the model.</sub></td>
</tr>
<tr>
<td><img src="docs/images/erp-estimate.webp" alt="OpenConstructionERP estimate with quantities taken from the model" width="100%"><br><sub><b>ERP estimate.</b> Quantities from the model, priced in OpenConstructionERP.</sub></td>
<td><img src="docs/images/lua-twisted-diagrid-tower.webp" alt="Twisted diagrid tower built by a Lua script" width="100%"><br><sub><b>Scripted shapes.</b> Lua recipes build complex structures.</sub></td>
</tr>
</table>

## AI and MCP

**MCP server.** Turn on **MCP server** in the editor's AI settings. It listens on
`127.0.0.1:47621` only, shows a client config with a fresh token and revokes it in one click. An
agent sees the tools of the catalog plus a few for its session (`changeset_begin`, `ops_dry_run`,
`draft_status`, `request_apply`, `export_ifc` and others). The address `/mcp?tools=core` gives a
short list of ten tools that reaches all the others.

```json
{ "mcpServers": { "ddc-editor": {
    "type": "http", "url": "http://127.0.0.1:47621/mcp",
    "headers": { "Authorization": "Bearer <token>" } } } }
```

If an agent does not connect, press **Check connection** in the same settings, or run `ddc mcp check`:
it tests the server, the token, the handshake and a call through the window, and says what is wrong
and what to do. An agent that starts programs can use the command `ddc mcp stdio` instead of the
address: it reads the current token itself and answers the handshake even while the editor is closed.

More: [docs/user/ai-assistant.md](docs/user/ai-assistant.md).

## Formats

| Format | Open | Save or export |
|---|---|---|
| `.ddc` project (SQLite) | yes, from every earlier release | yes |
| IFC2X3, IFC4, IFC4.3, `.ifczip` | yes | IFC2X3, IFC4, IFC4.3 |
| `.dwg` | yes, own decoder, common entities | sheets |
| `.dxf` | yes, own decoder, common entities | no |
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

The original file is never modified. Details: [docs/user/formats.md](docs/user/formats.md).

## Command line

```sh
ddc new house.ddc --levels 2                      # an empty project
ddc tool list                                     # every tool of the assistant's catalog
ddc tool create_elements @walls.json --project house.ddc --out house2.ddc
ddc render house2.ddc                             # a PNG of it, no window: look at it after every stage
ddc open house2.ddc --export ifc4 house.ifc --export xlsx house.xlsx
ddc gen --brief crates/io/contract/examples/brief.de-residential.json --out housing.ddc
```

`ddc tool` runs one catalog tool with no window, no model and no key; a write is applied as one
undo step and saved to `--out`, never over the input. `ddc run` executes a Lua script,
`ddc ai` runs the assistant headless with your own provider, `ddc --help` lists the rest.
Work in stages, as with an agent in the window: write a stage, check it (`ddc tool run_checks`),
render it (`ddc render`, with `--plan <level>` for a plan), look at the picture, correct, then
the next stage; `ddc tool help workflow` has the method.

## System requirements

| | Requirement |
|---|---|
| OS | Windows x64 (primary platform); Linux x64 with glibc 2.35+ (Ubuntu 22.04 or newer), X11 or Wayland; macOS Apple silicon and Intel, Linux ARM64 as beta |
| Graphics | Direct3D 12, Vulkan or OpenGL on Windows, Metal on macOS; `--safe-graphics` for problem drivers |
| Browser version | A browser with WebGL2 (WebGPU used where available); touch devices and small screens open view only |
| AI (optional) | Your own provider key (chat completions or messages API) or a local model server; none needed for hand modelling |

## How it compares

An honest snapshot; each tool has strengths the others lack.

| | OpenConstructionDesign | Other open-source CAD-BIM tools | Commercial CAD-BIM suites |
|---|---|---|---|
| Price and licence | Free, AGPL-3.0 | Free, open-source licences | Paid subscription |
| IFC | Import and export (2X3, 4, 4.3) | Import and export, some author IFC natively | Import and export |
| AI assistant with preview and Apply | Built in, any provider or local | Usually not built in | Varies by vendor |
| Cost estimate link | Two-way with OpenConstructionERP | Usually not built in | Through separate products |
| Maturity | Early, format can still change | Mostly mature | Mature, industry standard |
| Proprietary vendor formats | `.rvt` only through an optional bridge | Usually not supported | Native in their own suite |

## Limits

- **Early software.** The project format, APIs and interface can still change; keep the originals
  and an IFC export for long-term storage.
- **Not code-signed**; macOS and Linux ARM64 builds are beta.
- **Imports are partial.** DWG and DXF cover common building elements and geometry; elements
  without an IFC equivalent are exported as proxies.
- **AI makes mistakes.** Read the preview before Apply.
- **Structural analysis** in the editor is the modal analysis of the frame. The member checks
  of generated lattices are preliminary and follow no design code. A qualified engineer has to
  check every result.
- **Browser version** has no Lua, MCP or multithreading; very large models can be slow.

## Build from source

Windows x64 is the primary platform. You need Git, a C compiler (MSVC build tools on Windows) and
Rust 1.89 or newer via [rustup](https://rustup.rs/).

```sh
git clone https://github.com/datadrivenconstruction/OpenConstructionDesign.git
cd OpenConstructionDesign
cargo build --release -p ddc-app -p ddc-cli --features ddc-cli/link
cargo run --release -p ddc-app             # the editor
```

Details: [docs/BUILDING.md](docs/BUILDING.md) · architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) ·
browser build: [docs/BROWSER.md](docs/BROWSER.md).

## Documentation

| Document | Contents |
|---|---|
| [Getting started](docs/user/getting-started.md) | First model, files, saving |
| [User guide](docs/USER_GUIDE.md) | Core workflows and shortcuts |
| [AI assistant](docs/user/ai-assistant.md) | Providers, preview, Apply, MCP |
| [Formats](docs/user/formats.md) | Formats, IFC round trip, project versions |
| [Moving from `.rvt` projects](docs/migrate-from-rvt.md) | Concept map and import paths |
| [Browser version](docs/BROWSER.md) | Browser build, ERP install and updates |
| [Support](SUPPORT.md) | Where to ask questions and report bugs |

## Contributing

Contributions are welcome; read [CONTRIBUTING.md](CONTRIBUTING.md). Every contributor signs the
[Contributor License Agreement](CLA.md) and signs off each commit (`git commit -s`). Follow the
[Code of Conduct](CODE_OF_CONDUCT.md). Questions and ideas: [issues](https://github.com/datadrivenconstruction/OpenConstructionDesign/issues).
If the project is useful to you, a star on GitHub helps others find it.

## Security

Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md), not in public issues.
Every release ships `SHA256SUMS.txt` with the checksum of each file and `AV-SCAN.txt`, a ClamAV
scan of every download made by the release pipeline. The AI only sees tool results marked as
untrusted data, and an allow-list says which hosts the editor may call.

## Licence

[GNU Affero General Public License, version 3 only](LICENSE) (AGPL-3.0-only). If you run a
modified version as a network service, you must offer its source to that service's users.
Third-party components keep their own licences; see [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt)
and [NOTICE](NOTICE). A commercial licence is available where the AGPL does not fit; see
[COMMERCIAL.md](COMMERCIAL.md).

<p align="center">
  <sub>Part of the DataDrivenConstruction family:
  <a href="https://github.com/datadrivenconstruction/OpenConstructionERP">OpenConstructionERP</a> ·
  <a href="https://openconstructionacademy.com">OpenConstructionAcademy</a></sub>
</p>
