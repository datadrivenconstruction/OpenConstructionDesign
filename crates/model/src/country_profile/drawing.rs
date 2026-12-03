// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Documentation and drawing style: the values a country file may state, and the files.

use super::{list, num, word, Field};

const PAPERS: &[&str] = &["A4", "A3", "A2", "A1", "A0", "ANSI A", "ANSI B", "ANSI C", "ANSI D", "ANSI E"];
const SCALES: &[&str] = &[
    "1:50", "1:75", "1:100", "1:125", "1:150", "1:200", "1:250", "1:400", "1:500", "1:1000", "1:1200", "1:1250", "1:2000",
    "1:2500", "1:5000",
];

pub const FIELDS: &[Field] = &[
    word("paper.main", PAPERS),
    word("plan.scale", SCALES),
    word("section.scale", SCALES),
    word("elevation.scale", SCALES),
    word("site.scale", SCALES),
    word("location.scale", SCALES),
    list("detail.scale", ""),
    num("plan.cut_height", "m", 0.1, 5.0),
    num("section.count_min", "", 0.0, 20.0),
    num("elevation.count_min", "", 0.0, 20.0),
    list("elevation.label", ""),
    word("title_block", &["iso", "gost"]),
    list("title_block.fields", ""),
    word("projection", &["first_angle", "third_angle"]),
    list("line.widths", "mm"),
    list("text.heights", "mm"),
    num("text.height_min", "mm", 0.5, 50.0),
    num("frame.left", "mm", 0.0, 100.0),
    num("frame.other", "mm", 0.0, 100.0),
    word("dim.terminator", &["arrow", "tick"]),
    list("dim.line_widths", "mm"),
    word("dim.unit", &["mm", "cm", "m", "ftin"]),
    word("decimal", &["comma", "point"]),
    word("area.unit", &["m2", "ft2", "tsubo", "ping"]),
    word("area.boundary", &["inner_face", "outer_face", "wall_centre"]),
    num("area.decimals", "", 0.0, 6.0),
    num("area.min_height", "m", 0.0, 5.0),
    list("room.label", ""),
    list("level.marks", ""),
    list("section_mark.on", ""),
    list("north.on", ""),
    word("scale.bar", &["yes", "no"]),
    word("sheet.numbering", &["plain", "discipline_prefix"]),
    list("language.doc", ""),
    list("set.contents", ""),
];

pub const FILES: &[&str] = &[
    include_str!("../../data/country/drawing/ar.json"),
    include_str!("../../data/country/drawing/at.json"),
    include_str!("../../data/country/drawing/au.json"),
    include_str!("../../data/country/drawing/ca.json"),
    include_str!("../../data/country/drawing/cz.json"),
    include_str!("../../data/country/drawing/es.json"),
    include_str!("../../data/country/drawing/fi.json"),
    include_str!("../../data/country/drawing/fr.json"),
    include_str!("../../data/country/drawing/ie.json"),
    include_str!("../../data/country/drawing/it.json"),
    include_str!("../../data/country/drawing/jp.json"),
    include_str!("../../data/country/drawing/nl.json"),
    include_str!("../../data/country/drawing/no.json"),
    include_str!("../../data/country/drawing/tw.json"),
    include_str!("../../data/country/drawing/uk.json"),
    include_str!("../../data/country/drawing/us.json"),
    include_str!("../../data/country/drawing/uy.json"),
];
