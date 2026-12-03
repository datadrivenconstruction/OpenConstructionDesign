# Data licences

The source code of this repository is licensed under the GNU Affero General Public License v3.0
(see LICENSE). This file covers the non-code assets that ship with it: fonts, icons, sample models,
tables and rule data. Third-party software licences are listed in THIRD_PARTY_LICENSES.txt.

## Own data (AGPL-3.0, same as the code)

Unless listed below, every data file in this repository was written by the project authors and is
licensed under AGPL-3.0, including:

- UI strings and translations (`crates/ui/data/**`)
- command definitions, design tokens, interface icons (`docs/design/icons_v4`, except as noted below)
- the component family library (`crates/model/data/library.ddcf`) and generator rules
  (`crates/gen/data/**`)
- steel tables (`crates/geom/data/steel/*.csv`)
- building-rule packs (`crates/model/data/norms/**`)
- geometry scripts (`crates/script/data/**`), test fixtures, golden files and evaluation data
- material looks and textures: the class table in `crates/model/src/material_look.rs` and the
  built-in textures, which the renderer draws procedurally in code (`crates/render/src/texture.rs`);
  no image files, no scanned or downloaded textures

The project name, logos and brand files in `crates/app/data/brand/` are trademarks of the copyright holder named in COPYRIGHT.
The AGPL licence covers the files, not the right to use the marks; see TRADEMARKS.md.

## Values taken from standards and building codes

<!-- PENDING LEGAL APPROVAL: numbers-only disclaimer below; remove this line once approved. -->

Steel section dimensions, bolt and weld sizes, paper sizes, line weights and the numeric limits in
the rule packs are factual values taken from published standards and building regulations. The
project compiled them into its own tables and wrote its own one-line descriptions; no text, tables
or figures of any standard are reproduced. Each rule names its source document and clause so that
users can check the current edition.

These values are provided for convenience and are not a substitute for the official documents.
Codes and standards change and are adopted differently by each jurisdiction. Always verify against
the edition that applies to your project. Titles of standards are used only to identify them;
standards bodies do not endorse this project.

The pipe dimension table (`crates/geom/data/pipes/pipes.tsv`) is reference data: each row names
the public page it was read from, rows where sources disagree keep every value, and every value
must be checked with the supplier before ordering.

The UK rule pack (`crates/model/data/norms/packs/uk/`) contains public sector information
licensed under the Open Government Licence v3.0
(https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/).

Contains public sector information licensed under the Open Government Licence v3.0.

## Fonts (SIL Open Font License 1.1)

| Files | Font | Copyright | Notes |
|---|---|---|---|
| `crates/ui/assets/fonts/DDCSans-*.ttf` | DDC Sans, derived from Inter | Copyright 2016 The Inter Project Authors (https://github.com/rsms/inter) | Modified (subset, tabular digits) and renamed as the OFL requires. Licence: `OFL.txt` |
| `crates/ui/assets/fonts/IBMPlexSans-*.ttf` | IBM Plex Sans | Copyright 2017 IBM Corp., with Reserved Font Name "Plex" | Unmodified; byte-identical to the files published in the upstream IBM Plex repository (github.com/IBM/plex, commit c5f94967). Licence: `OFL-IBMPlexSans.txt` |
| `crates/io/assets/fonts/NotoSans-Regular.ttf` | Noto Sans | Copyright 2022 The Noto Project Authors (https://github.com/notofonts/latin-greek-cyrillic) | Unmodified. Glyph subsets are embedded in exported PDFs. Licence: `OFL.txt` |
| `crates/ui/assets/fonts/i18n/NotoSans{Arabic,Bengali,Devanagari,Hebrew,LatinVi,Mono,Symbols2,Thai}.ttf` | Noto Sans families | Copyright 2022-2025 The Noto Project Authors (https://github.com/notofonts) | Subsets. Licence: `OFL-Noto.txt` |
| `crates/ui/assets/fonts/i18n/NotoSans{SC,JP,KR}.ttf` | Noto Sans CJK | Copyright 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name "Source" | Subsets. Licence: `OFL-Noto.txt` |
| `crates/ui/assets/fonts/i18n/NotoSansMath.ttf` | Noto Sans Math | Copyright 2022 Google LLC | Subset. Licence: `OFL-Noto.txt` |
| `crates/ui/assets/fonts/i18n/NotoEmoji.ttf` | Noto Emoji | Copyright 2013 Google LLC | Subset. Licence: `OFL-Noto.txt` |
| `crates/ui/assets/fonts/i18n/NotoLanguageNames.ttf` | Letters of the language names from the Noto Sans faces above | Copyright 2022-2025 The Noto Project Authors; copyright 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name "Source" | Merged subset. Licence: `OFL-Noto.txt` |

The fonts may be used, modified and redistributed under the OFL. They may not be sold on their own.

Optional CJK fallback fonts for PDF export (Noto Sans SC and Noto Sans KR, SIL OFL 1.1) are not
stored in this repository; `tools/fetch_cjk_font.ps1` downloads them from the upstream font
repository and verifies pinned SHA-256 hashes.

## Icons

The interface icons in `docs/design/icons_v4/` are generated by `tools/icons/gen.py` and are the
project's own work. They follow the grid conventions of Phosphor Icons, and the `select`, `undo`
and `redo` glyphs are redrawn from Phosphor geometry:

> Phosphor Icons - Copyright (c) 2023 Phosphor Icons - MIT License
> (full text in THIRD_PARTY_LICENSES.txt)

## Sample models (CC0-1.0)

`crates/model/data/gltf/` contains BoxVertexColors, MetalRoughSpheresNoTextures, SimpleMeshes and
Triangle from the Khronos glTF Sample Assets (https://github.com/KhronosGroup/glTF-Sample-Assets,
revision 8f492390), dedicated to the public domain under CC0-1.0. Authors and source URLs are in
`manifest.tsv`; the CC0 text is in `licenses/CC0-1.0.txt`.

## Not included

Real project models and drawings used for testing are not part of this repository. Tests that need
them are disabled by default and read the files from paths given in environment variables.

## Questions

Licence questions about any asset: open an issue with the label `licensing`.

