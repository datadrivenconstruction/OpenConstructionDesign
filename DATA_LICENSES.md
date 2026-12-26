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

The project compiled these values into its own tables and wrote its own one-line descriptions. Each
rule names its source document and clause so that users can check the current edition.

| Values | Files | Source |
|---|---|---|
| Rule packs | `crates/model/data/norms/packs/*/sources.json` | Laws, building codes and official technical rules; each source has its publisher, address and licence kind |
| Country rules, climate, loads | `crates/model/data/country/`, `crates/model/data/hvac/` | Each file lists title, edition, address, licence and attribution; a document that may not be shipped is only named |
| Bolt hole spacing | `crates/geom/data/steel/spacing.csv` | Italian ministerial decree of 17 January 2018 (NTC 2018), table 4.2.XVIII, Gazzetta Ufficiale no. 42 of 20 February 2018, https://www.gazzettaufficiale.it/eli/gu/2018/02/20/42/so/8/sg/pdf |
| Timber fastener distances | `crates/geom/src/steel/joinery.rs` | Spanish building code CTE DB SE-M (RD 314/2006), tables 8.2, 8.4 and 8.5, https://www.codigotecnico.org/pdf/Documentos/SE/DBSE-M.pdf |
| Light levels of the services builder | `crates/gen/data/services_norms.json`, rows marked "primary" | Technical rule for workplaces ASR A3.4, May 2023, annex 3 (GMBl 2023 p. 679), https://www.baua.de/DE/Angebote/Regelwerk/ASR/ASR-A3-4.html |
| Waste flows, branch pipes of the services builder | `crates/gen/data/services_norms.json`, `drain` | Approved Document H, 2015 edition, tables 1, 2, A1 and A2, Crown copyright, Open Government Licence v3.0, https://www.gov.uk/government/publications/drainage-and-waste-disposal-approved-document-h |
| Simultaneous use of water fixtures | `crates/gen/data/services_norms.json`, `simultaneity`, `supply` | R. B. Hunter, Methods of Estimating Loads in Plumbing Systems, National Bureau of Standards report BMS 65, 1940, public domain in the United States, https://nvlpubs.nist.gov/nistpubs/Legacy/BMS/nbsbuildingmaterialsstructures65.pdf; the formula and its constants are the program's own calculation |
| Reach of wall and basin sockets | `crates/gen/data/services_norms.json`, `sockets` | United States Code of Federal Regulations, 24 CFR 3280.806(d), public domain, https://www.ecfr.gov/current/title-24/section-3280.806 |
| Occupant density, exit and stair width of the generator | `crates/gen/data/rules.json`, `egress.*` | Approved Document B volume 2, table D1, Crown copyright, Open Government Licence v3.0, https://www.gov.uk/government/publications/fire-safety-approved-document-b; Spanish building code CTE DB-SI, section SI 3, tables 2.1, 3.1 and 4.1, https://www.codigotecnico.org/pdf/Documentos/SI/DBSI.pdf |
| Sprinkler densities, design area, room classes of the generator | `crates/gen/data/rules.json`, `fire.*` | UFC 3-600-01, Fire Protection Engineering for Facilities, 8 August 2016, change 6 of 6 May 2021, table 9-3 and appendix B, a superseded edition, United States Department of Defense, public domain, https://www.wbdg.org/FFC/DOD/UFC/ufc_3_600_01_2016_c6.pdf; head areas and distances are the program's own recommendation |
| Voltages, voltage drop, residual current of the generator | `crates/gen/data/rules.json`, `services.elec.*` | Spanish low voltage regulation, RD 842/2002, article 4, ITC-BT-19 and ITC-BT-25, BOE no. 224 of 18 September 2002, https://www.boe.es/boe/dias/2002/09/18/pdfs/C00001-00211.pdf |
| Shower flow | `crates/gen/data/services_norms.json`, `drain` | Spanish building code CTE DB-HS 4, table 2.1, https://www.codigotecnico.org/pdf/Documentos/HS/DBHS.pdf |
| Steel sections, bolts, welds, paper sizes, line weights | `crates/geom/data/steel/`, sheet settings | Nominal dimensions entered as single facts; section properties are computed by the program |

Cable currents are calculated by the program (`crates/geom/src/ampacity.rs`): a steady heat balance
with constants from public domain and freely published sources named in that file. They are an
estimate to be confirmed by an electrical engineer and no proof to any standard; no table of a
standard is shipped or copied. The least fall of drains is calculated the same way (Manning, the
self-cleansing speed of a U.S. EPA fact sheet) and the guideline for water speed follows the noise
clause of the Spanish building code CTE DB HS 4; both are general recommendations and no claim.
A user may enter own values (Country rules, Values of paid standards); they stay in the project.
Single default values that a paid standard also names are marked in `crates/gen/data/rules.json` as a
general recommendation without a claim of compliance.

These values are provided for convenience and are not a substitute for the official documents.
Codes and standards change and are adopted differently by each jurisdiction. Always verify against
the edition that applies to your project. Titles of standards are used only to identify them;
standards bodies do not endorse this project.

The UK rule pack (`crates/model/data/norms/packs/uk/`) and the general recommendations
(`crates/model/data/norms/packs/generic/`, source `open-adb2`) contain public sector information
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
| `crates/io/data/ifc/IFC4X3_ADD2_DEV_20260526.exp` (not in the repository) | EXPRESS schema IFC4X3 ADD2 (dated DEV build of the ADD2 text) | buildingSMART International, `IFC/DEV/IFC4_3/HTML/IFC4X3_ADD2_DEV_20260526.exp` in https://github.com/buildingSMART/Standards-builds, commit 49101e4091ce, pinned by commit 49101e4091ce47cc3bbc2d9defd56d04cd1a0757 and sha256 53b77fc9aa28f8ddf78abdde3978f9ee51ed3a1efdbf25a21e07ff20f17cc5ba | CC BY-ND 4.0, copyright buildingSMART International. Not redistributed: tests and generators fetch it with `tools/fetch_ifc4x3_schema.py` into a git-ignored path (or `$DDC_IFC4X3_EXP`); the fetch fails clearly when offline or on a hash mismatch; the workflows keep the unchanged file only in their build cache. the entity table `crates/io/src/ifc/schema_entities.rs` is generated from it by `tools/gen_ifc_schema_table.py --entities` |
| `crates/io/src/ifc/schema_names_2x3.rs` | attribute names of the entities of IFC2X3 TC1 (facts of the schema, no schema text), read by the IDS reader for IFC2X3 files | generated by `tools/gen_ifc_schema_table.py --names2x3` from `IFC/RELEASE/IFC2x3/TC1/EXPRESS/IFC2X3_TC1.exp`, https://github.com/buildingSMART/Standards-builds, commit 49101e4091ce | buildingSMART International; the schema file is not in the repository and not redistributed |
| `crates/io/src/ifc/schema_table.rs` | attribute lists of the entities of IFC2X3 TC1, IFC4 ADD2 TC1 and IFC4X3 ADD2 (facts of the schemas, no schema text), read by the IFC reader and writer | generated by `tools/gen_ifc_schema_table.py` from the three EXPRESS files named in its header, https://github.com/buildingSMART/Standards-builds, commit 49101e4091ce | buildingSMART International; the schema file is not in the repository and not redistributed |

## Unicode data

`crates/ui/src/rtl_table.rs` holds the Arabic contextual forms (isolated, final, initial, medial) of the Unicode Character Database, written by `tools/gen_arabic_shaping.py` from the `unicodedata` module of Python.

> Copyright (c) 1991-2025 Unicode, Inc. Licensed under the Unicode License v3 (https://www.unicode.org/license.txt).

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
| `crates/ui/assets/fonts/i18n/NotoEmoji{,Marks}.ttf` | Noto Emoji | Copyright 2013 Google LLC | Subsets. Licence: `OFL-Noto.txt` |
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
model data is unchanged. `style_a_ifc4.ifc`, `style_b_ifc2x3.ifc` and `gable_house_2_1_1.ifc` in
the same folder are written by the project (AGPL-3.0).

## Large IFC models for benchmarks (downloaded at run time, not included)

`tools/big_bench.py` downloads the models listed in `tools/bigfile_bench/models.json` (address,
size, sha256) and uses them unchanged. None of them is in this repository or in a release.

From https://github.com/buildingsmart-community/Community-Sample-Test-Files (commit 9246c02f),
with the licence stated in the README of each folder:

- Duplex Apartment (`duplex-mep`, `duplex-plumbing`): CC BY 4.0. Source: BSI (2020) "Duplex
  Apartment Test Files," buildingSMART International.
- Medical-Dental Clinic (`clinic-hvac`, `clinic-plumbing`): CC BY 4.0. Source: BSI (2020)
  "Medical-Dental Test Files," buildingSMART International.
- SDK - S1 (`sdk-s1`): CC BY 4.0, (C) original authors (the folder does not name them).
- Chesapeake Bay Bridge-Tunnel IFC Model (`chesapeake`): MIT License, Copyright (c) 2026
  buildingSMART Community Projects.

CC BY 4.0: https://creativecommons.org/licenses/by/4.0/

From https://www.ifcwiki.org/index.php?title=KIT_IFC_Examples (`kit-fzk`, `kit-institute`,
`kit-smiley`): stated there as "for unrestricted use". Source: Institute for Automation and
Applied Informatics (IAI) / Karlsruhe Institute of Technology (KIT).

## IDS test cases (CC BY-ND 4.0, fetched at test time, not included)

The `ids_conformance` test (`crates/io/src/ids/conformance.rs`) checks the IDS reader against the
official buildingSMART IDS test cases, (c) buildingSMART International Ltd, licensed CC BY-ND 4.0
(https://creativecommons.org/licenses/by-nd/4.0/). On a CI runner the test clones them from
https://github.com/buildingSMART/IDS (folder `Documentation/ImplementersDocumentation/TestCases`, commit `870f9c4e`)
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
button, and the answers are cached on the person's machine; map tiles only as long as their caching
headers allow, and never for use offline. The address search and the map tiles can be pointed at
another service or turned off in the settings. The client name sent is
`OpenConstructionDesign/1.0 (+https://openconstructiondesign.com)`; no personal data goes into a
request. At most one request a second goes to a host; `429` and `503` with `Retry-After` are
waited out. Every project that holds this data prints the attribution below on its views, sheets
and exports (IFC property `MapDataAttribution`, glTF `asset.copyright`, DXF layer `DDC-CREDIT`, OBJ
comment, STEP `FILE_DESCRIPTION`, 3MF metadata `Copyright`, `.credits.txt` beside an STL).

| Service | Data licence | Policy kept | Attribution text |
|---|---|---|---|
| Map tiles, `tile.openstreetmap.org` | ODbL 1.0 | Tile Usage Policy (operations.osmfoundation.org/policies/tiles): identifying client name, tiles kept as `Cache-Control`, `Expires` and `ETag` say (7 days without them), not used offline, a few tiles per view, no bulk download, address changeable | `© OpenStreetMap contributors, ODbL` (openstreetmap.org/copyright) |
| Overpass API, `overpass-api.de` | ODbL 1.0 | Overpass usage policy: one query per press, answer cached, 429 respected | `© OpenStreetMap contributors, ODbL` |
| Address search, `nominatim.openstreetmap.org` | ODbL 1.0 | Nominatim Usage Policy (operations.osmfoundation.org/policies/nominatim): at most 1 request a second, no search-as-you-type, results cached, service changeable | `© OpenStreetMap contributors, ODbL` |
| Elevation, Terrain Tiles on AWS Open Data (`elevation-tiles-prod`, Terrarium) | per provider, table below | free public bucket, answers cached | the short line shown in the view, on sheets and in exports: `Elevation: ArcticDEM, Geoscience Australia, data.gv.at, Open Government Canada, Copernicus EU-DEM, NOAA ETOPO1, INEGI, LINZ, Kartverket, UK Environment Agency, USGS (3DEP, GMTED2010, SRTM); full text: github.com/tilezen/joerd/blob/master/docs/attribution.md` |

### Elevation providers

The Terrain Tiles dataset is assembled from these sources. The text of each is the one in the tile
project's `docs/attribution.md` (github.com/tilezen/joerd).

ArcticDEM, terms as published (read on 22 December 2026):

- tile project, `docs/attribution.md`: "ArcticDEM data is an unlicensed product and may be used,
  distributed, and modified without permission";
- Registry of Open Data on AWS (registry.opendata.aws/pgc-arcticdem): licence CC BY 4.0, citation by
  the acknowledgement policy of the Polar Geospatial Center;
- that policy (pgc.umn.edu/guides/user-services/acknowledgement-policy): "users agree to cite PGC and
  its sponsorship by the NSF", for ArcticDEM with "DEMs provided by the Polar Geospatial Center under
  NSF-OPP awards 1043681, 1559691, 1542736, 1810976, and 2129685."

| Provider | Licence | Required text |
|---|---|---|
| ArcticDEM (Polar Geospatial Center) | free use with citation, see above; CC BY 4.0 in the AWS registry | ArcticDEM terrain data DEM(s) were created from DigitalGlobe, Inc., imagery and funded under National Science Foundation awards 1043681, 1559691, and 1542736 |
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

### Catalogue of further countries

`crates/io/src/site/data/crs_catalog.json` (written by `tools/gen_crs_catalog.py`) names 56 more grids by
URL and SHA-256. None is shipped; each is downloaded from the PROJ-data mirror (https://cdn.proj.org,
https://github.com/OSGeo/PROJ-data) when the user asks. The licence of each grid was read in the
list and the README of the mirror and in the copyright tag inside the file; the credit below is
that tag, shown in the Site window and written into exports. For `de_adv_BETA2007` the wording
"Free redistribution is allowed and welcome" is the mirror's; the rights holder is AdV.

| Grid | Area | Rights holder | Licence | Credit |
|---|---|---|---|---|
| `ar_ign_GEOIDE-Ar16` | Argentina | Instituto Geográfico Nacional (IGN) Argentina | CC BY 4.0 | Derived from work by IGN Argentina. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `at_bev_AT_GIS_GRID_2021_09_28` | Austria | Austria Bundesamt für Eich- und Vermessungswessen (BEV) | CC BY 4.0 | Derived from work by BEV. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `at_bev_GV_Hoehengrid_plus_Geoid_V2` | Austria | Austria Bundesamt für Eich- und Vermessungswessen (BEV) | CC BY 4.0 | Derived from work by BEV. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `au_ga_AUSGeoid09_V1.01` | Australia | Geoscience Australia | CC BY 4.0 | Derived from work by Geoscience Australia. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `au_ga_AUSGeoid2020_20180201` | Australia | Geoscience Australia | CC BY 4.0 | Derived from work by Geoscience Australia. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `au_icsm_A66_National_13_09_01` | Australia | Intergovernmental Committee on Surveying and Mapping (ICSM) | CC BY 4.0 | Derived from work by ICSM. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `au_icsm_National_84_02_07_01` | Australia | Intergovernmental Committee on Surveying and Mapping (ICSM) | CC BY 4.0 | Derived from work by ICSM. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `be_ign_bd72lb72_etrs89lb08` | Belgium | Institut Géographique National (IGN) Belgium | CC BY 4.0 | Derived from work by Nicolas SIMON. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `be_ign_hBG18` | Belgium | Institut Géographique National (IGN) Belgium | CC BY 4.0 | Derived from work by IGN. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `ca_nrc_CGG2013n83` | Canada | Her Majesty the Queen in right of Canada as represented by the Canadian Geodetic Survey, Natural Resources Canada | Open Government Licence - Canada 2.0 | Derived from work by Natural Resources Canada. Open Government Licence - Canada http://open.canada.ca/en/open-government-licence-canada |
| `ca_nrc_ntv2_0` | Canada | Her Majesty the Queen in right of Canada as represented by the Canadian Geodetic Survey, Natural Resources Canada | Open Government Licence - Canada 2.0 | Derived from work by Natural Resources Canada. Open Government Licence - Canada http://open.canada.ca/en/open-government-licence-canada |
| `ch_swisstopo_CHENyx06_ETRS` | Switzerland | 2007, Swisstopo | CC0 1.0 | Derived from work by Swisstopo. Creative commons Zero https://creativecommons.org/publicdomain/zero/1.0/ |
| `ch_swisstopo_chgeo2004_ETRS89_LN02` | Switzerland | Swisstopo | CC0 1.0 | Derived from work by Swisstopo. Creative commons Zero https://creativecommons.org/publicdomain/zero/1.0/ |
| `co_igac_QGeoidCOL2023` | Colombia | IGAC | CC BY 4.0 | Derived from work by IGAC. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `cy_dls_CY_Geoid` | Cyprus | DLS | CC BY 4.0 | Derived from work by Department of Lands and Surveys, Cyprus. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `cz_cuzk_CR-2005` | Czechia | ČÚZK | CC BY 4.0 | Derived from work by ČÚZK Czechia. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `de_adv_BETA2007` | Germany | ADV | "Free redistribution is allowed and welcome" (wording of the PROJ-data mirror) | Derived from work by AdV. Free redistribution is allowed and welcome |
| `de_bkg_gcg2016` | Germany | BKG | CC BY 4.0 | Derived from work by BKG. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `de_geosn_NTv2_SN` | Germany | Staatsbetrieb Geobasisinformation und Vermessung Sachsen (GEOSN) | Data licence Germany - attribution - version 2.0 | Derived from work by GeoSN. Data licence Germany - attribution - version 2.0 https://www.govdata.de/dl-de/by-2-0 |
| `de_tlbg_thueringen_NTv2gridTH` | Germany | Thüringer Landesamt für Bodenmanagement und Geoinformation | CC BY 4.0 | Derived from work by TLGB Thueringen. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `dk_sdfe_gvr2016` | Greenland | Agency for Data Supply and Efficiency (SDFE) | CC BY 4.0 | Derived from work by Agency for Data Supply and Efficiency. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `dk_sdfi_dvr90_2023` | Denmark | Agency for Data Supply and Infrastructure (SDFI) | CC BY 4.0 | Agency for Data Supply and Infrastructure CC-BY 4.0 |
| `es_ign_SPED2ETV2` | Spain | 2009, Instituto Geográfico Nacional (IGN) Spain | CC BY 4.0 | Derived work from original IGN data SPED2ETV2.gsb. Copyright 2009, IGN Spain <http://www.ign.es/>. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `es_ign_egm08-rednap` | Spain | Instituto Geográfico Nacional (IGN) Spain | CC BY 4.0 | Derived from work by IGN Spain. CC-BY 4.0. |
| `es_ign_egm08-rednap-canarias` | Spain | Instituto Geográfico Nacional (IGN) Spain | CC BY 4.0 | Derived from work by IGN Spain. CC-BY 4.0. |
| `fi_nls_fin2023n2000` | Finland | National Land Survey of Finland | CC BY 4.0 | Derived from work by National Land Survey of Finland. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `fr_ign_RAF20` | France | Institut Géographique National (IGN) France | Licence Ouverte / Open Licence (Etalab) | Derived from work by IGN France. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `fr_ign_RAGTBT2016` | Guadeloupe | Institut Géographique National (IGN) France | Licence Ouverte / Open Licence (Etalab) | Derived from work by IGN France. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `fr_ign_RAR07_bl` | Reunion | Institut Géographique National (IGN) France | Licence Ouverte / Open Licence (Etalab) | Derived from work by IGN France. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `fr_ign_ggguy15` | French Guiana | Institut Géographique National (IGN) France | Licence Ouverte / Open Licence (Etalab) | Derived from work by IGN France. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `fr_ign_ggm23v2` | Mayotte | Institut Géographique National (IGN) France | Licence Ouverte / Open Licence (Etalab) | Derived from work by IGN France. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `fr_ign_ggpf10-Tahiti` | French Polynesia Tahiti | Institut Géographique National (IGN) France | Licence Ouverte / Open Licence (Etalab) | Derived from work by IGN France. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `fr_ign_ggspm06v1` | Saint Pierre and Miquelon | Institut Géographique National (IGN) France | Licence Ouverte / Open Licence (Etalab) | Derived from work by IGN France. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `fr_ign_ntf_r93` | France | Institut Géographique National (IGN) France | Licence Ouverte / Open Licence (Etalab) | Derived from work by IGN France. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `is_lmi_Icegeoid_ISN2004` | Iceland | 2017-2019, National Land Survey of Iceland | CC BY 4.0 | Derived from work by National Land Survey of Iceland. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `is_lmi_Icegeoid_ISN2016` | Iceland | 2017-2019, National Land Survey of Iceland | CC BY 4.0 | Derived from work by National Land Survey of Iceland. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `is_lmi_Icegeoid_ISN93` | Iceland | 2017-2019, National Land Survey of Iceland | CC BY 4.0 | Derived from work by National Land Survey of Iceland. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `lv_lgia_lv14` | Latvia | Latvian Geospatial Information Agency | CC BY 4.0 | Derived from work by Latvian Geospatial Information Agency. CC-BY 4.0 |
| `mx_inegi_ggm10` | Mexico | Instituto Nacional de Estadística Geografía e Informática (INEGI) Mexico | CC BY 4.0 | Derived from work by INEGI. CC BY 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `nc_dittt_RANC15` | New Caledonia | Gouvernement de Nouvelle Calédonie - DITTT | Licence Ouverte / Open Licence (Etalab) | Derived from work by Service Topographique, DITTT, Government of New Caledonia. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `nc_dittt_Ranc08_Circe` | New Caledonia | Gouvernement de Nouvelle Calédonie - DITTT | Licence Ouverte / Open Licence (Etalab) | Derived from work by Service Topographique, DITTT, Government of New Caledonia. Open License https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf |
| `nl_nsgi_nlgeo2018` | Netherlands | Nederlandse Samenwerking Geodetische Infrastructuur (NSGI) | CC BY 4.0 | Derived from work by Netherlands Partnership Geodetic Infrastructure (NSGI) https://www.nsgi.nl/. Creative Commons Attribution 4.0 International licence (CC BY 4.0) https://creativecommons/licenses/by/4.0/. |
| `nl_nsgi_rdtrans2018` | Netherlands | Nederlandse Samenwerking Geodetische Infrastructuur (NSGI) | CC BY 4.0 | Derived from work by Netherlands Partnership Geodetic Infrastructure (NSGI) https://www.nsgi.nl/. Creative Commons Attribution 4.0 International licence (CC BY 4.0) https://creativecommons/licenses/by/4.0/. |
| `no_kv_HREF2018B_NN2000_EUREF89` | Norway | Kartverket (SK) | CC BY 4.0 | Kartverket (Norwegian Mapping Authority). Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `nz_linz_nzgeoid2016` | New Zealand | Land Information New Zealand | CC BY 4.0 | Derived from work by Land Information New Zealand. Creative Commons Attribution 4.0 International licence https://creativecommons/licenses/by/4.0/ |
| `pl_gugik_geoid2021-PL-EVRF2007-NH` | Poland | Główny Urząd Geodezji i Kartografii | CC BY 4.0 | Derived from work by GUGiK. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `pt_dgt_D73_ETRS89_geo` | Portugal | Direcao Geral de Territorio | CC BY 4.0 | Derived from work by DGT. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `pt_dgt_DLx_ETRS89_geo` | Portugal | Direcao Geral de Territorio | CC BY 4.0 | Derived from work by DGT. Creative Commons Attribution 4.0 https://creativecommons.org/licenses/by/4.0/ |
| `pt_dgt_GeodPT08` | Portugal | Direcao Geral de Territorio | CC BY 4.0 | Derived from work DGT+FCUL. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `se_lantmateriet_SWEN17_RH2000` | Sweden | Lantmäteriet | CC0 1.0 | Derived from work by Lantmateriet. Creative commons Zero https://creativecommons.org/publicdomain/zero/1.0/ |
| `si_gurs_SLO-VRP2016-Koper` | Slovenia | Geodetska uprava Republika Slovenija (GURS) | CC BY 4.0 | Derived from work by GURS. CC-BY-4.0 https://creativecommons.org/licenses/by/4.0/ |
| `sk_gku_Slovakia_ETRS89h_to_Baltic1957` | Slovakia | 2005, GKU Slovakia | CC BY 4.0 | Derived from work by Slovak Geodetic and Cartographic Institute. Copyright 2005. Creative Commons Attribution 4.0: http://creativecommons.org/licenses/by/4.0/ |
| `uk_os_OSGM15_Belfast` | Northern Ireland | Ordnance Survey UK | BSD-2-Clause | Derived from work by Ordnance Survey. The 2-Clause BSD License https://opensource.org/licenses/bsd-license.php |
| `uk_os_OSGM15_Malin` | Ireland | Ordnance Survey UK | BSD-2-Clause | Derived from work by Ordnance Survey. The 2-Clause BSD License https://opensource.org/licenses/bsd-license.php |
| `us_nga_egm96_15` | World | Disclaimed | Public domain | Derived from work by NGA. Public Domain |
| `us_noaa_g2018u0` | United States | Disclaimed | Public domain | Derived from work by NOAA. Public Domain |

Not offered, because the terms are share-alike or unclear:

- BR: SIRGAS and older datums, geoid. CC BY-SA 4.0: share-alike, the owner decides.
- HU: HD72 and EOMA 1980 heights. CC BY-SA 4.0: share-alike, the owner decides.
- JP: JGD2011 heights. listed as CC BY 4.0, but made under a permit of the Survey Act whose reach is unclear.

Parameters of the 619 systems (codes, names, ellipsoids, projection parameters): EPSG Geodetic
Parameter Dataset, owned by IOGP, read through the database of PROJ. Terms of use
(https://epsg.org/terms-of-use.html, revised 8 April 2016) as they apply here:

- the data may be used, copied and distributed, also as a subset and in a commercial package whose
  price is not put on the data; the dataset itself may not be distributed for profit;
- the ownership of IOGP must be acknowledged wherever the data is passed on, and the receivers must
  be told of the terms: the Site window, the coordinate tool and this file do so;
- the data comes "as is", without warranty;
- changed data must not be attributed to the EPSG Dataset beyond the changes the terms permit. Here
  longitudes are written from Greenwich in degrees (the Paris systems of France) and EPSG:21781 is
  written as the Swiss oblique cylindrical projection: these entries are derived, not EPSG data.

`crs_catalog_refs.json` holds positions chosen and computed for this repository with PROJ.

Official test data of BeTA2007 (AdV, crs.bkg.bund.de/crs/descrtrans/BeTA/BETA2007testdaten.csv): no
licence is stated, so the file and its values are not in the repository. A test downloads it at run
time and checks its SHA-256.

Worked examples of IOGP Publication 373-7-2 are not in the repository: its terms do not say whether
they may be copied. The projection formulas are implemented from it and it is named as their source.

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

