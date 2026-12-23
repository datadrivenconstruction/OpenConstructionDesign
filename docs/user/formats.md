# Formats and IFC round trip

| Format | Open | Save or export |
|---|---|---|
| `.ddc` project | yes | yes |
| IFC2X3, IFC4, IFC4X1 to IFC4X3, `.ifczip` | yes | IFC2X3, IFC4, IFC4.3 |
| `.rvt`, `.rfa` | through an optional bridge module, distributed separately (see below) | no |
| `.dwg` (R13 and newer) | yes (own decoder, partial coverage) | sheets |
| `.dxf` (text and binary) | yes (own decoder, partial coverage) | no |
| XLSX | yes | yes (round trip of parameters), estimate workbook, COBie |
| CSV | no | element table |
| BCF 2.1 and 3.0 | yes | yes |
| glTF/GLB, STEP, STL, OBJ | yes | GLB, STEP AP214/AP242, STL, OBJ |
| 3MF | no | yes |
| PDF | underlay | sheets |
| SVG | no | sheets |
| IDS | yes | yes |
| gbXML, EnergyPlus IDF | no | energy model |

## `.rvt` files

`.rvt` is opened through an optional, separately distributed bridge module (not part of this repository) that speaks the published bridge protocol ([docs/plugins/BRIDGE_PROTOCOL.md](../plugins/BRIDGE_PROTOCOL.md)). This repository contains only the
protocol and the host that launches a signed bridge; without a bridge, `.rvt` files do not open.

## The `.ddc` project format

A `.ddc` file is an SQLite database. `meta.schema_version` is the format that wrote it.

- Every release opens the files of all earlier releases. The first save after opening an older
  file keeps a copy of it beside the project (`<file>.bak-v<format>`).
- Forward rule: a file names the oldest format allowed to edit it (`meta.min_reader`, a claim
  made for the format in `meta.min_reader_for`). A build opens a newer file when that format is
  at most its own. It keeps the tables and columns it does not know as they are and never
  lowers `schema_version`. Files without the claim (made before 1.7.1) open only in their own
  release or later.
- A new format keeps the oldest reader when it only adds tables, or columns that are nullable
  or have a default. Renaming, moving or reinterpreting data raises it. A test checks the rule.
- Save for an earlier release: `ddc open project.ddc --export ddc:1.6 copy.ddc` (or `ddc:1.7`).
  The copy has exactly the tables of that release. Each table or column it has no place for is
  printed with the rows it held, so you see what the copy lost. The undo history is cleared when
  a step in it touched what was left out. The project itself is not changed.
- Golden files made by earlier releases (`crates/model/tests/data/golden`) are opened in every
  test run; their rows must survive opening, saving and saving back for their release.

## IFC round trip

Import an IFC file, edit it, export again. Identifiers and property sets are kept for elements
you did not touch. Re-import the exported file and compare it with the model before sending it
on.

Weights and masses of files written in grams or tonnes are read in kilograms and written back in
the file's unit. A file imported by an earlier release has to be imported again; until then its
weights are not written back. A new export declares the kilogram and links ceilings to their rooms.

## 3D scene for rendering

File export can save what the 3D view shows as `.glb` with materials, the camera and the sun, also
with repeated parts as GPU instances. Linked models and clash colours are not in the file, and the
section box is not applied.

## Known gaps

- Decoders for closed formats do not cover every feature. Compare the result with the source.
- Elements with no equivalent in the target schema are exported as generic proxies.
- A copy for an earlier release leaves out what that release cannot hold; read its report.
