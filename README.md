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
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-AGPL--3.0-3b6cf6?style=flat-square" alt="Licence: AGPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS%20beta%20%C2%B7%20Browser-0f172a?style=flat-square" alt="Platforms: Windows, Linux, macOS beta, browser">
  <img src="https://img.shields.io/badge/IFC-2X3%20%C2%B7%204%20%C2%B7%204.3-2f855a?style=flat-square" alt="IFC 2X3, 4 and 4.3">
  <a href="#one-set-of-tools-for-people-and-ai"><img src="https://img.shields.io/badge/AI%20tools-144%20%C2%B7%20MCP-6d4aff?style=flat-square" alt="144 AI tools, MCP server"></a>
  <img src="https://img.shields.io/badge/UI%20languages-45-0f172a?style=flat-square" alt="45 interface languages">
  <img src="https://img.shields.io/badge/rust-1.89%2B-b7410e?style=flat-square&logo=rust&logoColor=white" alt="Rust 1.89+">
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#what-works-today">What works</a> ·
  <a href="#one-set-of-tools-for-people-and-ai">AI and MCP</a> ·
  <a href="#formats">Formats</a> ·
  <a href="#erp-link">ERP link</a> ·
  <a href="#limits-and-roadmap">Limits</a> ·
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
> Latest release: **v1.7.4** ([release notes](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/tag/v1.7.4),
> [changelog](CHANGELOG.md)). The project format, APIs and interface can still change between
> releases. Keep the originals of the files you open and an IFC export for long-term storage.

## Quick start

### Desktop

Download from the [v1.7.4 release](https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/tag/v1.7.4),
unpack and start `ddc-app`. Each package also holds the `ddc` command-line tool.

<p align="center">
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/images/download-windows-dark.webp">
      <img src="docs/images/download-windows-light.webp" alt="Download for Windows (zip)" width="300"></picture></a>
  <a href="https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest"><picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/images/download-linux-dark.webp">
      <img src="docs/images/download-linux-light.webp" alt="Download for Linux (tar.gz)" width="300"></picture></a>
</p>

| Platform | File | Notes |
|---|---|---|
| Windows x64 | `…-windows-x64.zip` | Unzip and run `ddc-app.exe`. Nothing is installed. |
| Linux x64 | `…-linux-x64.tar.gz` | Built on Ubuntu 22.04 (glibc 2.35). |
| Linux ARM64 (beta) | `…-linux-arm64-beta.tar.gz` | Built by CI; not yet tested on real ARM hardware. |
| macOS, Apple silicon (beta) | `…-macos-arm64-beta.tar.gz` | Built by CI; not tested on a Mac, not signed. |
| macOS, Intel (beta) | `…-macos-x64-beta.tar.gz` | Same as above. |

`SHA256SUMS.txt` on the release page lists the checksum of every file. The downloads are not
code-signed yet, so the system warns once: on Windows choose **More info**, then **Run anyway**;
on macOS run `xattr -dr com.apple.quarantine <folder>`. Windows code signing is being set up; see the
[code signing policy](docs/CODE_SIGNING.md). If the window does not open or the view
looks broken, start `ddc-app --safe-graphics`.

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

### Command line

```sh
ddc new house.ddc --levels 2                      # an empty project
ddc tool list                                     # every tool of the assistant's catalog
ddc tool create_elements @walls.json --project house.ddc --out house2.ddc
ddc open house2.ddc --export ifc4 house.ifc --export xlsx house.xlsx
ddc gen --brief crates/io/contract/examples/brief.de-residential.json --out housing.ddc
```

`ddc tool` runs one catalog tool with no window, no model and no key; a write is applied as one
undo step and saved to `--out`, never over the input. `ddc run` executes a Lua script,
`ddc ai` runs the assistant headless with your own provider, `ddc --help` lists the rest.

## What works today

- **Modelling.** Levels, grids, walls with layered types and joins, floors, ceilings, roofs,
  stairs, railings, ramps, curtain walls, doors, windows, openings and shafts, rooms and zones;
  columns, beams, braces, trusses, footings, rebar and steel connections; parametric families.
- **Building services.** Ducts, pipes, cable carriers and fixtures in the same model, exported
  as their own IFC classes.
- **Documentation.** Plans, sections, elevations, 3D views, schedules, dimensions and tags;
  sheets with title blocks, exported as PDF and SVG.
- **Checks.** Model integrity, clash and rule checks; after each Apply the assistant checks what
  it touched and lists the findings.
- **History.** Every edit is one journaled, undoable step with its author; versions can be compared.
- **Automation.** The `ddc` CLI, sandboxed Lua scripts ([5 recipes](crates/script/data/recipes)
  ship with the editor) and JSON edit scripts.
- **45 interface languages**, with English as the source and fallback.
- **Quality gate.** 13,842 automated tests ran green in the last full gate of `main`
  ([run 47604912184](https://github.com/datadrivenconstruction/OpenConstructionDesign/actions/runs/47604912184)).

<table>
<tr>
<td width="50%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-wall-props-dark.webp"><img src="docs/images/editor-wall-props-light.webp" alt="A wall of the sample house selected on the plan: the Modify Walls ribbon, an inline bar with type, height and length, and the Properties panel with areas, volume, dimensions and type parameters" width="100%"></picture><br><sub><b>Edit by hand.</b> Select a wall: its type, sizes and quantities are right there to change.</sub></td>
<td width="50%"><img src="docs/images/editor-mep-services.webp" alt="Housing block in four layers: architecture, supply air, supply and extract air, fixtures and appliances" width="100%"><br><sub><b>Services.</b> Ducts, pipes and fixtures run through the same model.</sub></td>
</tr>
<tr>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-ai-build-dark.webp"><img src="docs/images/editor-ai-build-light.webp" alt="The AI assistant has drafted a house through the generator tool: 488 elements shown as a green preview on the plan, with a summary of walls, components, service runs and material volumes, and the Apply and Reject buttons" width="100%"></picture><br><sub><b>Preview, then Apply.</b> The assistant drafts through the same tools; the summary lists what would be added, and your model changes only on Apply.</sub></td>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-sheet-schedule-dark.webp"><img src="docs/images/editor-sheet-schedule-light.webp" alt="Sheet A-601 with a title block and a wall schedule placed on it, above the same schedule as an editable table with lengths, heights, thickness and areas" width="100%"></picture><br><sub><b>Sheets and schedules.</b> A schedule is a live view of the model, placed on a sheet with a title block.</sub></td>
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

## One set of tools for people and AI

Every element is editable by hand and by AI through the same tools. The assistant in the editor,
an external agent over MCP and `ddc tool` on the command line all call **one catalog of
tools** (`ddc tool list` prints it); there is no second, hidden way into the model. What the AI builds is
ordinary walls, rooms and stairs that you select, move and change by hand, and your hand edits
are what the AI reads next.

- **Preview, then Apply.** Writes go to a draft. You see it highlighted in plan and 3D with the
  list of changes; **Apply** makes it one undo step, **Discard** drops it.
- **Your provider or none.** The editor runs no AI service of its own. Use a local model server
  (no key) or any provider that speaks chat completions or messages; the key stays in the system
  key store on Windows and macOS. Without a configured provider no AI request is made.
- **Data, not instructions.** Tool results are marked as untrusted data for the model; an
  allow-list says which hosts the editor may call.

**MCP server.** Turn on **MCP server** in the editor's AI settings. It listens on
`127.0.0.1:47621` only, shows a client config with a fresh token and revokes it in one click. An
agent sees the 144 catalog tools plus 11 session tools (`changeset_begin`, `ops_dry_run`,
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
| `.dwg`, `.dxf` | yes, own decoders, common entities | no |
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

## ERP link

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/erp-link-dark.webp">
    <img src="docs/images/erp-link-light.webp" alt="Flow from an ERP project brief through ddc gen, the editor and ddc publish to an estimate in OpenConstructionERP" width="100%">
  </picture>
</p>

[OpenConstructionERP](https://github.com/datadrivenconstruction/OpenConstructionERP) is the open
construction ERP from the same team. `ddc gen --brief` turns an ERP project brief into a model;
`ddc publish` writes a revision package (`elements.parquet` with a stable key per element,
quantities, the diff to the last revision, sheets and IFC) that the ERP prices into an estimate,
schedule and procurement. Packages travel as files and work offline. The editor never invents a
cost, and it works on its own without the ERP.

## Limits and roadmap

- **Early software.** The project format, APIs and interface can still change between releases.
- **Not signed.** Windows and macOS downloads are not code-signed; macOS and Linux ARM64 builds
  are beta and not yet tested on real hardware. A Windows installer and a macOS disk image are in
  the release pipeline but not in v1.7.1.
- **Imports are partial.** The `.dwg` and `.dxf` decoders cover common building elements and
  geometry, not every feature; compare imports with the source. Elements without an IFC
  equivalent are exported as proxies.
- **AI makes mistakes.** Read the preview before Apply; small local models handle only simple
  requests.
- **Structural analysis** exists as a library (`crates/calc`, `crates/fem`) and is not yet in the
  editor.
- **Browser version** has no Lua, MCP or multithreading; long operations block the page.
- **Very large models** can be slow.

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
| [Moving from `.rvt` projects](docs/migrate-from-rvt.md) | Concept map and import paths |
| [Browser version](docs/BROWSER.md) | Browser build, ERP install and updates |
| [Changelog](CHANGELOG.md) | What shipped in each release |

## Contributing

Contributions are welcome; read [CONTRIBUTING.md](CONTRIBUTING.md). Every contributor signs the
[Contributor License Agreement](CLA.md) and signs off each commit (`git commit -s`). Follow the
[Code of Conduct](CODE_OF_CONDUCT.md). Report vulnerabilities privately as described in
[SECURITY.md](SECURITY.md), not in public issues. If the project is useful to you, a star on
GitHub helps others find it.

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
