<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/design-mark-dark.svg">
    <img src="docs/brand/design-mark-light.svg" alt="OpenConstructionDesign logo" width="72" height="72">
  </picture>
</p>

<h1 align="center">OpenConstructionDesign</h1>

<p align="center"><b>An open-source CAD-BIM editor where you and your AI build the same model with the same tools.</b><br>
Desktop, browser and command line · IFC in and out · the desktop editor works offline, no account needed.</p>

<p align="center">
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><img src="https://img.shields.io/github/v/release/datadrivenconstruction/OpenConstructionDesign?style=flat-square&label=release&color=3b6cf6" alt="Latest release"></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/datadrivenconstruction/OpenConstructionDesign/ci.yml?branch=main&style=flat-square&label=ci" alt="CI status of main"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-AGPL--3.0-3b6cf6?style=flat-square" alt="Licence: AGPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS%20beta%20%C2%B7%20Browser-0f172a?style=flat-square" alt="Platforms: Windows, Linux, macOS beta, browser">
  <img src="https://img.shields.io/badge/IFC-2X3%20%C2%B7%204%20%C2%B7%204.3-2f855a?style=flat-square" alt="IFC 2X3, 4 and 4.3">
  <a href="#ai-assistant-and-mcp"><img src="https://img.shields.io/badge/AI%20tools-166%20%C2%B7%20MCP-6d4aff?style=flat-square" alt="166 AI tools, MCP server"></a>
  <img src="https://img.shields.io/badge/UI%20languages-45-0f172a?style=flat-square" alt="45 interface languages">
  <img src="https://img.shields.io/badge/rust-1.89%2B-b7410e?style=flat-square&logo=rust&logoColor=white" alt="Rust 1.89+">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#first-project">First project</a> ·
  <a href="#features">Features</a> ·
  <a href="#ai-assistant-and-mcp">AI and MCP</a> ·
  <a href="#formats">Formats</a> ·
  <a href="#faq">FAQ</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="https://openconstructiondesign.com">Website</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-editor-dark.webp">
    <img src="docs/images/hero-editor-light.webp" alt="The editor with the built-in sample house: project browser, the level 1 plan with rooms and areas next to the house in 3D, Chat, Generate and Check tabs, and the model totals" width="100%">
  </picture>
</p>

OpenConstructionDesign is a CAD-BIM editor written in Rust, with its own geometry kernel and file
readers. A project is one SQLite file with the model and its full change history. Ask the
built-in assistant, connect an agent over MCP or script it from the command line: every change
arrives as a preview, and nothing touches your model until you press **Apply**.

> [!NOTE]
> Latest release: **v1.7.3** ([release notes](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/tag/v1.7.3),
> [changelog](CHANGELOG.md)). The project format, APIs and interface can still change between
> releases. Keep the originals of the files you open and an IFC export for long-term storage.

## What it is

- **A BIM model you draw by hand.** Walls, floors, roofs, stairs, doors, windows, rooms, structure
  and building services are real elements with types and parameters, shown in plans, sections,
  3D, schedules and sheets.
- **An AI that uses the same tools.** The built-in assistant, an external agent over MCP and the
  `ddc tool` command all call one catalog of 166 tools. Every AI change is a preview until you
  press **Apply**.
- **Open files, no lock-in.** IFC 2X3, 4 and 4.3 in and out; `.dwg`, `.dxf`, PDF, XLSX, glTF,
  STEP, STL and OBJ in; the project itself is a documented SQLite file.
- **Checks against country rules.** Norm packs for 28 countries plus an EU and a generic pack
  check stairs, egress, daylight, room sizes and doors, and each finding names its document and
  clause.
- **Free and local.** AGPL-3.0 and no account; the desktop editor works offline, and AI is optional and runs on the provider you choose.

## Install

### Desktop

Download from the [v1.7.3 release](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/tag/v1.7.3),
unpack and start `ddc-app`. Each package also holds the `ddc` command-line tool.

<p align="center">
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/images/download-windows-dark.webp">
      <img src="docs/images/download-windows-light.webp" alt="Download for Windows" width="300"></picture></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/images/download-linux-dark.webp">
      <img src="docs/images/download-linux-light.webp" alt="Download for Linux (tar.gz)" width="300"></picture></a>
</p>

| Platform | File on the release page | Notes |
|---|---|---|
| Windows x64 | `…-windows-x64-setup.exe` or `…-windows-x64.zip` | The setup installs the editor; the zip runs from any folder. |
| Linux x64 | `…-linux-x64.tar.gz` | Built on Ubuntu 22.04 (glibc 2.35). |
| Linux ARM64 (beta) | `…-linux-arm64-beta.tar.gz` | Built by CI; not yet tested on real ARM hardware. |
| macOS, Apple silicon (beta) | `…-macos-arm64-beta.dmg` or `.tar.gz` | Built by CI; not tested on a Mac, not signed. |
| macOS, Intel (beta) | `…-macos-x64-beta.dmg` or `.tar.gz` | Same as above. |

**Requirements.** A 64-bit system from the table above with a working graphics driver. If the
window does not open or the view looks broken, start `ddc-app --safe-graphics`, which draws in
software. Very large models need more memory and can be slow.

**Check your download.** The downloads are not code-signed yet. GitHub shows the SHA-256 of every
file on the release page; compare it with the one you compute:

```sh
certutil -hashfile OpenConstructionDesign-<version>-windows-x64.zip SHA256   # Windows
sha256sum OpenConstructionDesign-<version>-linux-x64.tar.gz                  # Linux
shasum -a 256 OpenConstructionDesign-<version>-macos-arm64-beta.dmg          # macOS
```

On first start Windows warns once: choose **More info**, then **Run anyway**. On macOS run
`xattr -dr com.apple.quarantine <folder>` if the app is blocked.

### Browser

- **[Online demo](https://openconstructiondesign.com/demo/)**: the editor in a browser tab with
  sample projects, nothing to install.
- **Inside [OpenConstructionERP](https://github.com/datadrivenconstruction/OpenConstructionERP)**:
  the ERP downloads the signed browser bundle
  ([v1.7.3-web.1](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/tag/v1.7.3-web.1))
  by itself, checks its SHA-256 and minisign signature and opens the editor next to the estimate.
- **On your own machine**: build it with `bash tools/web/build_bundle.sh`; see [docs/BROWSER.md](docs/BROWSER.md).

It is the same code as the desktop editor compiled to WebAssembly. Lua scripts, the MCP server,
local AI keys and OS file dialogs stay desktop only; on touch devices and small screens it opens
view only.

## First project

1. **Create or open.** **Ctrl+N** creates a project, **Ctrl+O** opens a `.ddc`, IFC, `.dwg`,
   `.dxf`, PDF, XLSX or mesh file. The original file is never modified.
2. **Model.** Open the level plan (**Ctrl+1**), draw walls with the Wall tool (type `WA`), then
   add a floor, a door and a window; they attach to the wall that hosts them. **Ctrl+3** opens 3D.
3. **Document.** Place plans and schedules on a sheet and export it to PDF, SVG or `.dwg`.
4. **Save or exchange.** **Ctrl+S** saves the `.ddc`; export IFC or XLSX for others.
5. **Connect AI (optional).** Open the AI settings and enter the endpoint, model name and key of
   any provider with a compatible chat interface, or the address of a model server on your own
   machine (no key). Then ask in the Chat tab (**Ctrl+J**) and read the preview before **Apply**.

More: [Getting started](docs/user/getting-started.md) and the [user guide](docs/USER_GUIDE.md).

## Screenshots

<table>
<tr>
<td width="50%"><img src="docs/images/editor-3d-props-light.webp" alt="A housing block in 3D with one room selected and its Properties panel: area, perimeter, number, name, height, phases and project parameters" width="100%"><br><sub><b>3D and properties.</b> Select in 3D, edit in Properties.</sub></td>
<td width="50%"><img src="docs/images/editor-plan-rooms-light.webp" alt="A floor plan with grids, rooms tagged with names and areas, a stair, a lift and services in the corridor" width="100%"><br><sub><b>Plans.</b> Rooms tagged and measured on the plan.</sub></td>
</tr>
<tr>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-wall-props-dark.webp"><img src="docs/images/editor-wall-props-light.webp" alt="A wall of the sample house selected on the plan: the Modify Walls ribbon, an inline bar with type, height and length, and the Properties panel with areas, volume, dimensions and type parameters" width="100%"></picture><br><sub><b>Edit by hand.</b> Type, sizes and quantities of the selected wall.</sub></td>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-sheet-schedule-dark.webp"><img src="docs/images/editor-sheet-schedule-light.webp" alt="Sheet A-601 with a title block and a wall schedule placed on it, above the same schedule as an editable table with lengths, heights, thickness and areas" width="100%"></picture><br><sub><b>Sheets and schedules.</b> A schedule is a live view of the model.</sub></td>
</tr>
<tr>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-ai-build-dark.webp"><img src="docs/images/editor-ai-build-light.webp" alt="The AI assistant has drafted a house through the generator tool: 488 elements shown as a green preview on the plan, with a summary of walls, components, service runs and material volumes, and the Apply and Reject buttons" width="100%"></picture><br><sub><b>Preview, then Apply.</b> The assistant drafts; your model changes only on Apply.</sub></td>
<td><img src="docs/images/editor-mep-services.webp" alt="Housing block in four layers: architecture, supply air, supply and extract air, fixtures and appliances" width="100%"><br><sub><b>Services.</b> Ducts, pipes and fixtures in the same model.</sub></td>
</tr>
</table>

<details>
<summary>More pictures: scripted shapes, services by layer</summary>

<table>
<tr>
<td width="25%"><img src="docs/images/lua-twisted-diagrid-tower.webp" alt="Twisted diagrid tower" width="100%"></td>
<td width="25%"><img src="docs/images/lua-stadium-roof.webp" alt="Stadium roof of cantilever trusses" width="100%"></td>
<td width="25%"><img src="docs/images/lua-timber-gridshell.webp" alt="Timber gridshell dome" width="100%"></td>
<td width="25%"><img src="docs/images/lua-cable-stayed-footbridge.webp" alt="Cable-stayed footbridge" width="100%"></td>
</tr>
</table>

<table>
<tr>
<td width="50%"><img src="docs/images/mep-school-layers.webp" alt="School in four steps: architecture, ventilation, water, drainage and heating, all services" width="100%"></td>
<td width="50%"><img src="docs/images/mep-data-centre-layers.webp" alt="Data centre in four steps: architecture, chilled water and racks, power, all services" width="100%"></td>
</tr>
</table>
</details>

## Features

| Module | What you get |
|---|---|
| **Modelling** | Levels, grids, walls with layered types and joins, floors, ceilings, roofs, stairs, railings, ramps, curtain walls, doors, windows, openings and shafts, rooms and zones; parametric families. |
| **Structure** | Columns, beams, braces, trusses, footings, rebar and steel connections. |
| **Building services** | Ducts, pipes, cable carriers and fixtures in the same model, exported as their own IFC classes. |
| **Drawings and sheets** | Plans, sections, elevations, 3D views, dimensions and tags; sheets with title blocks, exported as PDF, SVG and `.dwg` layouts. |
| **Schedules** | Live tables of the model on sheets; XLSX export, parameter round trip and COBie. |
| **Checks** | Model integrity, clashes and norm checks on the Checks tab: each row names the rule, its document and clause, the measured and required values; findings export to XLSX. |
| **History** | Every edit is one journaled, undoable step with its author; versions can be compared and colleagues' copies merged element by element. |
| **AI assistant and MCP** | Chat in the editor, an MCP server for external agents, `ddc ai` headless; all through one tool catalog. |
| **Automation** | The `ddc` CLI, sandboxed Lua scripts ([5 recipes](crates/script/data/recipes) ship with the editor) and JSON edit scripts. |
| **ERP link** | `ddc gen` and `ddc publish` exchange briefs and revision packages with OpenConstructionERP. |
| **Interface** | 45 interface languages with English as the source and fallback; light and dark themes; every shortcut can be changed. |

**Country rules.** The norm packs in [crates/model/data/norms/packs](crates/model/data/norms/packs)
cover 28 countries plus an EU and a generic pack. Their depth differs: a rule is marked verified
only where its number was checked against the cited clause, and some packs so far hold the list
of documents without numbers. Treat the checks as help, not as approval.

### How the code is organised

```mermaid
flowchart LR
  app["ddc-app<br>desktop editor"] --> ui["ddc-ui<br>shell, commands, 45 languages"]
  app --> render["ddc-render<br>wgpu viewport"]
  app --> ai["ddc-ai<br>assistant, tool catalog, MCP"]
  web["ddc-web-editor<br>browser build"] --> app
  cli["ddc-cli<br>ddc command"] --> io
  cli --> ai
  ai --> ops["ddc-ops<br>edit language"]
  script["ddc-script<br>Lua scripts"] --> ops
  app --> io["ddc-io<br>IFC, DWG, DXF, PDF, XLSX, glTF"]
  io --> model["ddc-model<br>SQLite model, journal, norm packs"]
  model --> ops
  model --> geom["ddc-geom<br>geometry kernel"]
  geom --> solver["ddc-solver<br>constraints"]
  geom --> fem["ddc-fem<br>frame elements"]
  app --> gen["ddc-gen<br>building generators"]
  app --> link["ddc-link<br>ERP link"]
  app --> script
```

Crate map and design: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## AI assistant and MCP

Every element is editable by hand and by AI through the same tools. The assistant in the editor,
an external agent over MCP and `ddc tool` on the command line all call **one catalog of
tools** (`ddc tool list` prints it); there is no second, hidden way into the model. What the AI
builds is ordinary walls, rooms and stairs that you select, move and change by hand, and your
hand edits are what the AI reads next.

- **Preview, then Apply.** Writes go to a draft. You see it highlighted in plan and 3D with the
  list of changes; **Apply** makes it one undo step, **Discard** drops it.
- **Your provider or none.** The editor runs no AI service of its own. Use a local model server
  (no key) or any provider that speaks chat completions or messages; the key stays in the system
  key store on Windows and macOS. Without a configured provider no AI request is made.
- **Data, not instructions.** Tool results are marked as untrusted data for the model; an
  allow-list says which hosts the editor may call.

**MCP server.** Turn on **MCP server** in the editor's AI settings. It listens on
`127.0.0.1:47621` only, shows a client config with a fresh token and revokes it in one click. An
agent sees the 166 catalog tools plus 11 session tools (`changeset_begin`, `ops_dry_run`,
`draft_status`, `request_apply`, `export_ifc` and others).

```json
{ "mcpServers": { "ddc-editor": {
    "type": "http", "url": "http://127.0.0.1:47621/mcp",
    "headers": { "Authorization": "Bearer <token>" } } } }
```

More: [docs/user/ai-assistant.md](docs/user/ai-assistant.md).

## Formats

| Format | Open | Save or export |
|---|---|---|
| `.ddc` project (SQLite) | yes, from every earlier release | yes |
| IFC2X3, IFC4, IFC4.3, `.ifczip` | yes | IFC2X3, IFC4, IFC4.3 |
| `.dwg`, `.dxf` | yes, own decoders, common entities | `.dwg` (AC1015): sheets as layouts |
| PDF | as an underlay | sheets |
| SVG | no | sheets |
| XLSX | yes, parameter round trip | parameters, estimate workbook, COBie |
| CSV | no | element table |
| glTF/GLB, STEP, STL, OBJ | yes | GLB, STEP AP214/AP242, STL, OBJ |
| 3MF | no | yes |
| BCF 2.1 and 3.0 | yes | yes |
| `.rvt`, `.rfa` | only through an optional bridge module, not part of this repository ([protocol](docs/plugins/BRIDGE_PROTOCOL.md)) | no |

The original file is never modified. Saving a copy for an earlier release (`--export ddc:1.6`) is
on `main` and ships with the next release. Details: [docs/user/formats.md](docs/user/formats.md).

## Quick reference

### Keyboard

| Keys | Action | Keys | Action |
|---|---|---|---|
| Ctrl+N / Ctrl+O / Ctrl+S | New, open, save | Ctrl+K | Command palette |
| Ctrl+Z / Ctrl+Y | Undo, redo | Ctrl+Shift+H | History |
| Ctrl+1 / Ctrl+3 | Plan here, 3D view | Ctrl+0 | Zoom to fit |
| Ctrl+J | Ask the assistant | Ctrl+E | Export XLSX |
| Ctrl+, | Settings | Ctrl+Alt+K | Key map |
| `WA` `DO` `WN` `FL` `RF` `ST` `RM` | Wall, door, window, floor, roof, stair, room | `DI` `TG` `SN` | Dimension, tag, section |

On a Mac the Ctrl shortcuts use Cmd. F1 opens the help.

### Command line

```sh
ddc new house.ddc --levels 2                      # an empty project
ddc info house.ddc --verify                       # counts, levels, integrity check
ddc check house.ddc --fail-on warning             # model checks, exit 1 on findings
ddc tool list                                     # every tool of the assistant's catalog
ddc tool create_elements @walls.json --project house.ddc --out house2.ddc
ddc open house2.ddc --export ifc4 house.ifc --export xlsx house.xlsx --export pdf sheets.pdf
ddc run --new tower.lua --out tower.ddc           # a Lua script on a fresh project
ddc gen --brief crates/io/contract/examples/brief.de-residential.json --out housing.ddc
```

`ddc tool` runs one catalog tool with no window, no model and no key; a write is applied as one
undo step and saved to `--out`, never over the input. `ddc batch` runs a list of jobs,
`ddc ai` runs the assistant headless with your own provider, `ddc publish` writes an ERP
revision package, `ddc --help` lists all options.

## ERP link

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/erp-link-dark.webp">
    <img src="docs/images/erp-link-light.webp" alt="Flow from an ERP project brief through ddc gen, the editor and ddc publish to an estimate in OpenConstructionERP" width="100%">
  </picture>
</p>

[OpenConstructionERP](https://github.com/datadrivenconstruction/OpenConstructionERP) is the open
construction ERP from the same team, built from more than 190 modules
([module catalog](https://github.com/datadrivenconstruction/OpenConstructionERP/blob/main/MODULES.md)).
`ddc gen --brief` turns an ERP project brief into a model; `ddc publish` writes a revision package
(`elements.parquet` with a stable key per element, quantities, the diff to the last revision,
sheets and IFC) that the ERP prices into an estimate, schedule and procurement. Packages travel
as files and work offline. The editor never invents a cost, and it works on its own without the
ERP.

## Why OpenConstructionDesign

| | |
|---|---|
| **Licence** | AGPL-3.0: free to use, study, change and share; no seat or subscription fee. |
| **Open data** | IFC in and out; the project is a SQLite file you can read with any SQLite tool. |
| **Offline** | The desktop editor needs no account and no network; AI and the ERP link are optional. |
| **One way in** | People, the assistant, MCP agents and the CLI edit through the same tools and the same undo history. |
| **Your AI** | Any compatible provider or a local model server; your key stays on your machine. |

## Not there yet

- **Early software.** The project format, APIs and interface can still change between releases.
- **Not signed.** Windows and macOS downloads are not code-signed; macOS and Linux ARM64 builds
  are beta and not yet tested on real hardware.
- **Imports are partial.** The `.dwg` and `.dxf` decoders cover common building elements and
  geometry, not every feature; compare imports with the source. Elements without an IFC
  equivalent are exported as proxies.
- **AI makes mistakes.** Read the preview before Apply; small local models handle only simple
  requests.
- **Country rules are uneven.** Many packs hold only a few verified numbers so far.
- **Structural analysis** exists as a library (`crates/calc`, `crates/fem`) and is not yet in the
  editor.
- **Browser version** has no Lua, MCP or multithreading; long operations block the page.
- **Very large models** can be slow.

## FAQ

**Is it free?** Yes, under the AGPL-3.0. A [commercial licence](COMMERCIAL.md) exists for cases
where the AGPL does not fit.

**Do I need an account or the internet?** No. The desktop editor works offline. The network is
used only for an AI provider you configure, the update check and the ERP link.

**Do I need AI?** No. Every tool works by hand, and the building generator works without AI.

**Which AI providers work?** Any provider with a compatible chat completions or messages
interface, or a model server on your own machine. You pay your provider directly.

**Is my model sent anywhere?** Only to the AI provider you configure, and only the context a
request needs. Use a local model server to keep everything on your machine.

**Can I open `.dwg` and IFC files from other programs?** Yes; IFC 2X3, 4 and 4.3 and common
`.dwg`/`.dxf` entities. Check imports against the source.

**Can I open `.rvt` files?** Only through an optional bridge module that is not part of this
repository; see [Moving from `.rvt` projects](docs/migrate-from-rvt.md).

**Will my projects open in the next release?** Yes, every release opens projects of earlier ones.
Keep an IFC export for
long-term storage.

**Is it ready for production work?** It is early software. Use it, but keep your originals and
check results, especially imports, AI changes and norm findings.

**How do I report a bug?** Open an [issue](https://github.com/datadrivenconstruction/OpenConstructionDesign/issues)
with the version, platform and, if you may share it, a minimal file.

## Build from source

Windows x64 is the primary platform. You need Git, a C compiler (MSVC build tools on Windows) and
Rust 1.89 or newer via [rustup](https://rustup.rs/).

```sh
git clone https://github.com/datadrivenconstruction/OpenConstructionDesign.git
cd OpenConstructionDesign
cargo build --release -p ddc-app -p ddc-cli --features ddc-cli/link
cargo run --release -p ddc-app             # the editor
cargo test -q -p ddc-model                 # the tests of one crate
```

Details and other platforms: [docs/BUILDING.md](docs/BUILDING.md). Architecture and crate map:
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Documentation

| Document | Contents |
|---|---|
| [Getting started](docs/user/getting-started.md) | First model, files, saving |
| [User guide](docs/USER_GUIDE.md) | Core workflows and shortcuts |
| [AI assistant](docs/user/ai-assistant.md) | Providers, preview, Apply, MCP |
| [Formats](docs/user/formats.md) | Formats, IFC round trip, project format versions |
| [Families](docs/user/families.md) | Parametric families |
| [Moving from `.rvt` projects](docs/migrate-from-rvt.md) | Concept map and import paths |
| [Browser version](docs/BROWSER.md) | Browser build, ERP install and updates |
| [Changelog](CHANGELOG.md) | What shipped in each release |

## Community and support

- **Questions and ideas:** [GitHub Discussions](https://github.com/datadrivenconstruction/OpenConstructionDesign/discussions).
- **Bugs:** [issues](https://github.com/datadrivenconstruction/OpenConstructionDesign/issues).
- **Security:** report privately as described in [SECURITY.md](SECURITY.md), not in public issues.
- **Learning:** [OpenConstructionAcademy](https://openconstructionacademy.com).

## Contributing

Contributions are welcome; read [CONTRIBUTING.md](CONTRIBUTING.md). Every contributor signs the
[Contributor License Agreement](CLA.md) and signs off each commit (`git commit -s`). Follow the
[Code of Conduct](CODE_OF_CONDUCT.md). If the project is useful to you, a star on GitHub helps
others find it.

## Licence and trademarks

[GNU Affero General Public License, version 3 only](LICENSE) (AGPL-3.0-only). If you run a
modified version as a network service, you must offer its source to that service's users.
Third-party components keep their own licences; see [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt)
and [NOTICE](NOTICE). A commercial licence is available where the AGPL does not fit; see
[COMMERCIAL.md](COMMERCIAL.md).

The licence covers the code. The project names and logos in [docs/brand](docs/brand) identify
this project; please do not use them for a modified version in a way that suggests it is the
original. Other file formats are named by extension or open standard; no other company's product
is endorsed or included.

<p align="center">
  <sub>Part of the DataDrivenConstruction family:
  <a href="https://github.com/datadrivenconstruction/OpenConstructionERP">OpenConstructionERP</a> ·
  <a href="https://openconstructionacademy.com">OpenConstructionAcademy</a></sub>
</p>
