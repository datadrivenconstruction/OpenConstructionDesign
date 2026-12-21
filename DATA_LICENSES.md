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

### Load combinations

`crates/calc/data/combos/` holds partial and combination factors only from acts that their state publishes
free of charge; each value names its source and clause in the file, and a test refuses any other
source. For every other country the program has no package and says so. Values of standards that are
sold (EN, ASCE/SEI and national annexes) are not included; the tests of the expansion use arbitrary
numbers (`crates/calc/tests/data/combos/`).

| File | Act | Published by |
|---|---|---|
| `ntc2018_it.json` | DM 17 gennaio 2018 (NTC 2018), Italy | Gazzetta Ufficiale, https://www.gazzettaufficiale.it |
| `cte_es.json` | CTE DB SE, Spain | Ministry of Housing, https://www.codigotecnico.org |
| `bsl_jp.json` | Building Standard Law Enforcement Order, Art. 82, Japan | e-Gov Law Search, https://laws.e-gov.go.jp |
| `cirsoc301_ar.json` | Reglamento CIRSOC 301-2005, Argentina | INTI, https://www.inti.gob.ar |

### Heating, ventilation and cooling values

`crates/model/data/hvac/` holds single numbers with their unit, source page, clause and the day the
page was read. Only numbers from sources with a named open licence, or in the public domain, are
included. For every other country the field stays empty and links to the official page. The outdoor
temperatures in `weather.json` were computed by the project from hourly records, so they are changed
data.

> (c) European Union, CC BY 4.0 (CC BY 4.0)
> Files: eu.json
>
> Contains Irish Public Sector Information licensed under CC BY 4.0 (Oireachtas (Open Data) PSI Licence, CC BY 4.0)
> Files: ie.json
>
> Contains public sector information licensed under the Open Government Licence v3.0 (Open Government Licence v3.0)
> Files: uk.json
>
> Contains public sector information published by the Health and Safety Executive and licensed under the Open Government Licence (Open Government Licence v3.0)
> Files: uk.json
>
> Fuente de los datos: Agencia Estatal Boletín Oficial del Estado, https://www.boe.es (BOE legal notice, reuse licence of 27 Jun 2024)
> Files: es.json
>
> Reproduced from federal law of Canada; not an official version (Reproduction of Federal Law Order, SI/97-5)
> Files: ca.json
>
> Source: Deutscher Wetterdienst (DWD), CC BY 4.0; design temperatures computed from the data (CC BY 4.0)
> Files: weather.json
>
> Source: LEGI, DILA, Licence Ouverte 2.0 (Licence Ouverte / Open Licence 2.0 (LEGI data set))
> Files: fr.json
>
> Source: RIS, Federal Chancellery of Austria, CC BY 4.0 (CC BY 4.0)
> Files: at.json
>
> Source: eCFR, US federal law, public domain (Public domain (US federal law))
> Files: us.json
>
> Based on content from the Federal Register of Legislation at https://www.legislation.gov.au, CC BY 4.0 (CC BY 4.0)
> Files: au.json
>
> Source: Dutch national law database (Basiswettenbestand), CC0 1.0 (CC0 1.0 (Dutch national law database))
> Files: nl.json
>
> Source: Finlex, Ministry of Justice of Finland, CC BY 4.0 (CC BY 4.0)
> Files: fi.json
>
> Source: IMPO, Decree 406/988, Licencia de Datos Abiertos - Uruguay; values taken out of the text (Open Data License - Uruguay 0.1)
> Files: uy.json
>
> Source: InfoLEG, Ministry of Justice of Argentina, CC BY 4.0 (CC BY 4.0)
> Files: ar.json
>
> Source: Laws and Regulations Database, Ministry of Justice, OGDL 1.0 (Open Government Data License 1.0 (Taiwan))
> Files: tw.json
>
> Source: Lovdata, NLOD 2.0 (NLOD 2.0)
> Files: no.json
>
> Source: Normattiva, CC BY 4.0; not an official text (CC BY 4.0)
> Files: it.json
>
> Source: e-Gov Law Search, Digital Agency of Japan, PDL 1.0; values taken out of the text (Public Data License 1.0 (Japan))
> Files: jp.json
>
> Source: e-Sbírka, Ministry of the Interior of the Czech Republic, CC BY 4.0 (CC BY 4.0)
> Files: cz.json

### Country rules for structures, building design and drawings

`crates/model/data/country/` holds single values with their unit, source page, clause and the day
the page was read. Only values from sources with a named open licence, or in the public domain, are
included. For every other rule the field stays empty and links to the official page.

> Contains public sector information licensed under the Open Government Licence v3.0 (OGL 3.0)
> Files: drawing/uk.json
>
> Contains public sector information licensed under the Open Government Licence v3.0 (Open Government Licence v3.0)
> Files: building/uk.json
>
> Fuente de los datos: Agencia Estatal Boletín Oficial del Estado, https://www.boe.es (BOE legal notice, reuse licence of 27 Jun 2024)
> Files: drawing/es.json, structure/es.json
>
> Public domain, US Army Engineer Research and Development Center (US government work (public domain); approved for public release, distribution unlimited)
> Files: drawing/us.json
>
> Reproduced from federal law of Canada; not an official version (Reproduction of Federal Law Order, SI/97-5)
> Files: structure/ca.json
>
> Source: Argentina.gob.ar, CC BY 4.0 (CC BY 4.0)
> Files: structure/ar.json
>
> Source: Dutch national law database (Basiswettenbestand), CC0 1.0 (CC0 1.0 (Dutch national law database))
> Files: building/nl.json, drawing/nl.json, structure/nl.json
>
> Source: Finlex, Ministry of Justice of Finland, CC BY 4.0 (CC BY 4.0)
> Files: building/fi.json, drawing/fi.json, structure/fi.json
>
> Source: IMPO, Decree 318/995, Licencia de Datos Abiertos - Uruguay; values taken out of the text (Open Data License - Uruguay 0.1)
> Files: drawing/uy.json
>
> Source: Irish Statute Book, Oireachtas (Open Data) PSI Licence, CC BY 4.0 (Oireachtas (Open Data) PSI Licence, CC BY 4.0)
> Files: drawing/ie.json
>
> Source: Laws and Regulations Database, Ministry of Justice, OGDL 1.0 (Open Government Data License 1.0 (Taiwan))
> Files: building/tw.json, drawing/tw.json, structure/tw.json
>
> Source: Lovdata, NLOD 2.0 (NLOD 2.0)
> Files: building/no.json, drawing/no.json, structure/no.json
>
> Source: RIS, Federal Chancellery of Austria, CC BY 4.0 (CC BY 4.0)
> Files: building/at.json, drawing/at.json, structure/at.json
>
> Source: Service-Public, DILA, Licence Ouverte 2.0 (Licence Ouverte 2.0 (etalab-2.0))
> Files: drawing/fr.json
>
> Source: South Australian Legislation, CC BY 4.0 (CC BY 4.0)
> Files: drawing/au.json
>
> Source: U.S. Access Board, public domain (Public domain (US federal law))
> Files: building/us.json
>
> Source: e-Gov Law Search, Digital Agency of Japan, PDL 1.0; values taken out of the text (Public Data License 1.0 (Japan))
> Files: building/jp.json, drawing/jp.json, structure/jp.json
>
> Source: eCFR, US federal law, public domain (Public domain (US federal law))
> Files: building/us.json, structure/us.json

## Schema files

| File | Content | Source | Licence |
|---|---|---|---|
| `crates/io/data/ifc/IFC4X3_ADD2_DEV_20260526.exp` (not in the repository) | EXPRESS schema IFC4X3 ADD2 (dated DEV build of the ADD2 text) | buildingSMART International, `IFC/DEV/IFC4_3/HTML/IFC4X3_ADD2_DEV_20260526.exp` in https://github.com/buildingSMART/Standards-builds, commit 49101e4091ce, pinned by commit 49101e4091ce47cc3bbc2d9defd56d04cd1a0757 and sha256 53b77fc9aa28f8ddf78abdde3978f9ee51ed3a1efdbf25a21e07ff20f17cc5ba | CC BY-ND 4.0, copyright buildingSMART International. Not redistributed: tests and generators fetch it with `tools/fetch_ifc4x3_schema.py` into a git-ignored path (or `$DDC_IFC4X3_EXP`); the fetch fails clearly when offline or on a hash mismatch. the entity table `crates/io/src/ifc/schema_entities.rs` is generated from it by `tools/gen_ifc_schema_table.py --entities` |
| `crates/io/src/ifc/schema_names_2x3.rs` | attribute names of the entities of IFC2X3 TC1 (facts of the schema, no schema text), read by the IDS reader for IFC2X3 files | generated by `tools/gen_ifc_schema_table.py --names2x3` from `IFC/RELEASE/IFC2x3/TC1/EXPRESS/IFC2X3_TC1.exp`, https://github.com/buildingSMART/Standards-builds, commit 49101e4091ce | buildingSMART International; the schema file is not in the repository and not redistributed |

## Fonts (SIL Open Font License 1.1)

| Files | Font | Copyright | Notes |
|---|---|---|---|
| `crates/ui/assets/fonts/DDCSans-*.ttf` | DDC Sans, derived from Inter | Copyright 2016 The Inter Project Authors (https://github.com/rsms/inter) | Modified (subset, tabular digits) and renamed as the OFL requires. Licence: `OFL.txt` |
| `crates/ui/assets/fonts/IBMPlexSans-*.ttf` | IBM Plex Sans | Copyright 2017 IBM Corp., with Reserved Font Name "Plex" | Unmodified; byte-identical to the files published in the upstream IBM Plex repository (github.com/IBM/plex, commit c5f94967). Licence: `OFL-IBMPlexSans.txt` |
| `crates/io/assets/fonts/NotoSans-Regular.ttf` | Noto Sans | Copyright 2022 The Noto Project Authors (https://github.com/notofonts/latin-greek-cyrillic) | Unmodified. Glyph subsets are embedded in exported PDFs. Licence: `OFL.txt` |
| `crates/io/assets/fonts/shaping/NotoSans{Arabic,Bengali,Devanagari,Hebrew,Thai}.ttf` | Noto Sans families | Copyright 2022-2025 The Noto Project Authors (https://github.com/notofonts) | Subsets that keep the shaping tables, made by `tools/build_i18n_fonts.py shaping`. Glyph subsets are embedded in exported PDFs. Licence: `crates/io/assets/fonts/OFL.txt` |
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

## IFC sample files (CC BY 4.0)

`crates/io/tests/data/ifc_samples/` holds three files from the buildingSMART Sample-Test-Files
repository (https://github.com/buildingSMART/Sample-Test-Files, revision 5030f652, folder
`IFC 4.0.2.1 (IFC 4 ADD2 TC1)`): `Simple-Scene/Building-Architecture.ifc`,
`Simple-Scene/Building-Hvac.ifc` and `ISO Spec - ReferenceView_V1.2/wall-with-opening-and-window.ifc`.
(C) buildingSMART International Ltd., licensed under the Creative Commons Attribution 4.0
International License (https://creativecommons.org/licenses/by/4.0/), as the repository's LICENSE
file states. Changes: file names lower-cased; the exporting application and organisation names in
FILE_NAME, IfcApplication, IfcOrganization and IfcPostalAddress replaced with neutral text; the
model data is unchanged. `style_a_ifc4.ifc` and `style_b_ifc2x3.ifc` in the same folder are
written by the project (AGPL-3.0).

## IDS test cases (CC BY-ND 4.0, fetched at test time, not included)

The `ids_conformance` test (`crates/io/src/ids/conformance.rs`) checks the IDS reader against the
official buildingSMART IDS test cases, (c) buildingSMART International Ltd, licensed CC BY-ND 4.0
(https://creativecommons.org/licenses/by-nd/4.0/). On a CI runner the test clones them from
https://github.com/buildingSMART/IDS (folder `Documentation/ImplementersDocumentation/TestCases`)
and uses them unmodified; no file of them is stored in this repository or shipped. Only our own
verdict per case (name, expected, got) is kept as the pass-rate ledger.

## Site context samples

`crates/io/src/site/samples/blocks.geojson` and `crates/io/src/site/samples/lod2.city.json` are
written for this repository from invented coordinates and are released under CC0 1.0. No third-party
map data is copied. The tests of the site context import (GeoJSON, CityJSON, coordinate systems,
shadows) read only these two files and grids built inside the tests.

`crates/io/src/site/samples/overpass_demo.json` is an answer in the Overpass format with invented streets
and buildings, written for this repository and released under CC0 1.0; it holds no OpenStreetMap
data. The tests of the map loader also build their elevation tiles themselves. No third-party map
data is stored in the repository.

## Map services used at run time (on a press of "Show on map")

Nothing is bundled: the data comes from the services below, only when the person presses the
button, and the answers are cached on the person's machine. The client name sent is
`OpenConstructionDesign/1.0 (+https://openconstructiondesign.com)`; no personal data goes into a
request. At most one request a second goes to a host; `429` and `503` with `Retry-After` are
waited out. Every project that holds this data prints the attribution below on its views, sheets
and exports (IFC property `MapDataAttribution`, glTF `asset.copyright`, DXF layer `DDC-CREDIT`).

| Service | Data licence | Policy kept | Attribution text |
|---|---|---|---|
| Map tiles, `tile.openstreetmap.org` | ODbL 1.0 | Tile Usage Policy (operations.osmfoundation.org/policies/tiles): identifying client name, tiles cached, a few tiles per view, no bulk download | `© OpenStreetMap contributors, ODbL` (openstreetmap.org/copyright) |
| Overpass API, `overpass-api.de` | ODbL 1.0 | Overpass usage policy: one query per press, answer cached, 429 respected | `© OpenStreetMap contributors, ODbL` |
| Address search, `nominatim.openstreetmap.org` | ODbL 1.0 | Nominatim Usage Policy (operations.osmfoundation.org/policies/nominatim): at most 1 request a second, no search-as-you-type, results cached | `© OpenStreetMap contributors, ODbL` |
| Elevation, Terrain Tiles on AWS Open Data (`elevation-tiles-prod`, Terrarium) | per provider, table below | free public bucket, answers cached | the short line shown in the view, on sheets and in exports: `Elevation: ArcticDEM, Geoscience Australia, data.gv.at, Open Government Canada, Copernicus EU-DEM, NOAA ETOPO1, INEGI, LINZ, Kartverket, UK Environment Agency, USGS (3DEP, GMTED2010, SRTM); full text: github.com/tilezen/joerd/blob/master/docs/attribution.md` |

### Elevation providers

The Terrain Tiles dataset is assembled from these sources. The text of each is the one in the tile
project's `docs/attribution.md` (github.com/tilezen/joerd).

| Provider | Licence | Required text |
|---|---|---|
| ArcticDEM | no licence, use without permission | ArcticDEM terrain data DEM(s) were created from DigitalGlobe, Inc., imagery and funded under National Science Foundation awards 1043681, 1559691, and 1542736 |
| Geoscience Australia | CC BY 4.0 | Australia terrain data © Commonwealth of Australia (Geoscience Australia) 2017 |
| data.gv.at (DGM Austria) | CC BY 3.0 AT | Austria terrain data © offene Daten Österreichs – Digitales Geländemodell (DGM) Österreich |
| Natural Resources Canada (CDEM) | Open Government Licence - Canada | Canada terrain data contains information licensed under the Open Government Licence – Canada |
| EU-DEM (European Environment Agency) | Copernicus open data | Europe terrain data produced using Copernicus data and information funded by the European Union - EU-DEM layers |
| NOAA ETOPO1 | public domain | Global ETOPO1 terrain data U.S. National Oceanic and Atmospheric Administration |
| INEGI | free use of information | Mexico terrain data source: INEGI, Continental relief, 2016 |
| LINZ | CC BY 3.0 NZ | New Zealand terrain data Copyright 2011 Crown copyright (c) Land Information New Zealand and the New Zealand Government (All rights reserved) |
| Kartverket | CC BY 4.0 | Norway terrain data © Kartverket |
| UK Environment Agency (LIDAR composite DTM) | Open Government Licence v3 | United Kingdom terrain data © Environment Agency copyright and/or database right 2015. All rights reserved |
| USGS 3DEP, GMTED2010, SRTM | public domain | United States 3DEP (formerly NED) and global GMTED2010 and SRTM terrain data courtesy of the U.S. Geological Survey |

## National grid and height models (downloaded on request)

The national coordinate systems in `crates/io/src/site/national.rs` use the models of the national
survey offices. The models are not shipped: each is downloaded once from the publisher when the
user asks for it, checked against the SHA-256 written in the code and kept in the local cache. The
numbers in the code (ellipsoids, projection constants, datum shifts) come from the publications
linked next to them.

| Model | Publisher, source | Licence | Required text |
|---|---|---|---|
| OSTN15 / OSGM15 (Great Britain) | Ordnance Survey, ordnancesurvey.co.uk/documents/resources/OSTN15-OSGM15-DevelopersPack.zip | Open Source Initiative BSD licence (opensource.org/licenses/bsd-license.php), as stated in the "Transformations and OSGM15 user guide" | © Copyright and database rights Ordnance Survey Limited 2016, © Crown copyright and database rights Land & Property Services 2016 and/or © Ordnance Survey Ireland, 2016. All rights reserved. |
| CHGeo2004 (Switzerland) | swisstopo, cms.geo.admin.ch/ogd/geodesy/Geoid_OGD.zip (swisstopo.admin.ch/en/geoid-en) | CC0 1.0; swisstopo terms of use for free geodata ask for the source | © swisstopo |

The OSTN15/OSGM15 models are provided "as is" by their publishers, without any warranty.

Included in the repository for the tests: `crates/io/src/site/samples/geodesy/chgeo2004_etrs_excerpt.agr`,
fourteen 4 x 4 node excerpts of the CHGeo2004 grid (CC0 1.0, © swisstopo), and
`crates/io/src/site/samples/geodesy/ch_reframe_points.csv`, fourteen positions of our own with the
LV95 and LHN95 values computed by the REST geoservice REFRAME of the Federal Office of Topography
swisstopo (geodesy.geo.admin.ch/reframe, requested 2026-12-21). Its terms of use
(swisstopo.admin.ch/en/terms-of-use-free-geodata-and-geoservices): "The free geodata and geoservices
of swisstopo may be used, distributed and made accessible." and "A reference to the source is
mandatory." Source: Federal Office of Topography swisstopo. The Ordnance Survey test files are not
copied: the test downloads the developers pack and reads them from it. The other check positions
were chosen and computed for this repository with PROJ.

## Not included

Real project models and drawings used for testing are not part of this repository. Tests that need
them are disabled by default and read the files from paths given in environment variables.

## Questions

Licence questions about any asset: open an issue with the label `licensing`.

