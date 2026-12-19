// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! DWG writer: structure check of the file, and a round trip through the reader.

use std::collections::BTreeMap;

use super::bits::{crc16, le16, le32, mc, ms, umc, Bits};
use super::*;
use crate::dxf::{
    self, lower, AttDef, Block, Common, Entity, HeaderVar, Layer, LineType, Pair, TextStyle,
};

// Sentinels as given by the format description (kept apart from the writer's copies).
const FILE_END: [u8; 16] = [
    0x95, 0xA0, 0x4E, 0x28, 0x99, 0x82, 0x1A, 0xE5, 0x5E, 0x41, 0xE0, 0x5F, 0x9D, 0x3A, 0x4D, 0x00,
];
const HDR: ([u8; 16], [u8; 16]) = (
    [
        0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33,
        0x5F,
    ],
    [
        0x30, 0x84, 0xE0, 0xDC, 0x02, 0x21, 0xC7, 0x56, 0xA0, 0x83, 0x97, 0x47, 0xB1, 0x92, 0xCC,
        0xA0,
    ],
);
const CLS: ([u8; 16], [u8; 16]) = (
    [
        0x8D, 0xA1, 0xC4, 0xB8, 0xC4, 0xA9, 0xF8, 0xC5, 0xC0, 0xDC, 0xF4, 0x5F, 0xE7, 0xCF, 0xB6,
        0x8A,
    ],
    [
        0x72, 0x5E, 0x3B, 0x47, 0x3B, 0x56, 0x07, 0x3A, 0x3F, 0x23, 0x0B, 0xA0, 0x18, 0x30, 0x49,
        0x75,
    ],
);

fn sec<'a>(
    b: &'a [u8],
    at: usize,
    size: usize,
    s: ([u8; 16], [u8; 16]),
) -> Result<&'a [u8], String> {
    let d = b.get(at..at + size).ok_or("section outside the file")?;
    if d.len() < 38 || d[..16] != s.0 {
        return Err(format!("start sentinel at {at:#x}"));
    }
    let n = le32(d, 16).map_err(|e| e.0)? as usize;
    if 20 + n + 18 != size {
        return Err(format!(
            "section size {n} does not fill the record ({size})"
        ));
    }
    if crc16(0xC0C1, &d[16..20 + n]) != le16(d, 20 + n).map_err(|e| e.0)? {
        return Err(format!("section CRC at {at:#x}"));
    }
    if d[22 + n..] != s.1 {
        return Err(format!("end sentinel at {at:#x}"));
    }
    Ok(&d[20..20 + n])
}

/// Structure of an AC1015 file: file header CRC and sentinel, header and class sections
/// (sentinels, size, CRC), object map chunks (CRC, ascending handles), and the frame and CRC
/// of every mapped object with its own handle. Returns the number of objects.
pub(super) fn validate_r2000(b: &[u8]) -> Result<usize, String> {
    let e = |x: DwgError| x.0;
    if b.get(..6) != Some(b"AC1015") {
        return Err("not AC1015".into());
    }
    let n = le32(b, 0x15).map_err(e)? as usize;
    let xor = match n {
        3 => 0xA598,
        4 => 0x8101,
        5 => 0x3CC4,
        6 => 0x8461,
        _ => return Err(format!("{n} section records")),
    };
    let end = 0x19 + 9 * n;
    if crc16(0, &b[..end]) ^ xor != le16(b, end).map_err(e)? {
        return Err("file header CRC".into());
    }
    if b.get(end + 2..end + 18) != Some(&FILE_END[..]) {
        return Err("file header sentinel".into());
    }
    let mut rec = BTreeMap::new();
    for i in 0..n {
        let at = 0x19 + 9 * i;
        let off = le32(b, at + 1).map_err(e)? as usize;
        let size = le32(b, at + 5).map_err(e)? as usize;
        rec.insert(b[at], (off, size));
    }
    let get = |k: u8| rec.get(&k).copied().ok_or(format!("record {k} missing"));
    let (at, size) = get(0)?;
    sec(b, at, size, HDR)?;
    let (at, size) = get(1)?;
    sec(b, at, size, CLS)?;
    if get(3)?.1 != 53 || get(4)?.1 != 4 {
        return Err("free-space or template record size".into());
    }
    let (at, size) = get(2)?;
    let map = b.get(at..at + size).ok_or("object map outside the file")?;
    let mut pos = 0;
    let mut objects = vec![];
    loop {
        let len = u16::from_be_bytes([map[pos], map[pos + 1]]) as usize;
        let stop = pos + len;
        if stop + 2 > map.len() || len < 2 || len > 2032 {
            return Err(format!("object map chunk size {len}"));
        }
        if crc16(0xC0C1, &map[pos..stop]) != u16::from_be_bytes([map[stop], map[stop + 1]]) {
            return Err(format!("object map chunk CRC at {pos}"));
        }
        let (mut h, mut off) = (0u64, 0i64);
        let mut p = pos + 2;
        while p < stop {
            h += umc(&map[..stop], &mut p).map_err(e)?;
            off += mc(&map[..stop], &mut p).map_err(e)?;
            if objects.last().is_some_and(|&(x, _)| x >= h) {
                return Err(format!("handle {h:#x} out of order"));
            }
            objects.push((h, off as usize));
        }
        pos = stop + 2;
        if len == 2 {
            break;
        }
    }
    if pos != map.len() {
        return Err("bytes after the object map end".into());
    }
    for &(h, off) in &objects {
        let mut p = off;
        let size = ms(b, &mut p).map_err(e)? as usize;
        let stop = p + size;
        if stop + 2 > b.len() {
            return Err(format!("object {h:#x} outside the file"));
        }
        if crc16(0xC0C1, &b[off..stop]) != le16(b, stop).map_err(e)? {
            return Err(format!("object {h:#x} CRC"));
        }
        let mut r = Bits::new(&b[p..stop]);
        r.bs().map_err(e)?;
        let data_end = r.rl().map_err(e)? as usize;
        if data_end > size * 8 || r.h().map_err(e)?.1 != h {
            return Err(format!("object {h:#x} frame"));
        }
    }
    Ok(objects.len())
}

fn kinds(v: &[Entity]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for e in v {
        let k = match e {
            Entity::Line(_) => "LINE".to_string(),
            Entity::LwPolyline(_) => "LWPOLYLINE".into(),
            Entity::Circle(_) => "CIRCLE".into(),
            Entity::Arc(_) => "ARC".into(),
            Entity::Text(_) => "TEXT".into(),
            Entity::MText(_) => "MTEXT".into(),
            Entity::Insert(_) => "INSERT".into(),
            Entity::AttDef(_) => "ATTDEF".into(),
            Entity::Unknown(p) => p[0].value.clone(),
        };
        *m.entry(k).or_default() += 1;
    }
    m
}

fn on(layer: &str) -> Common {
    Common::on_layer(layer)
}

fn layer(name: &str, flags: i32, color: i32, lt: &str, lw: Option<i32>) -> Layer {
    Layer {
        name: name.into(),
        flags,
        color,
        linetype: lt.into(),
        extra: lw
            .map(|w| vec![Pair::new(370, w.to_string())])
            .unwrap_or_default(),
    }
}

const NOTE: &str = "Gr\u{f6}\u{df}e 5 m\u{b2} \u{3a9} \u{4e2d}";

fn sample() -> dxf::DxfDocument {
    let mut walls = on("Walls");
    walls.lineweight = Some(50);
    walls.color = Some(1);
    let mut axes = on("Axes");
    axes.linetype = Some("DASHED".into());
    let mut blue = on("Fill");
    blue.true_color = Some(0x3366CC);
    let mut paper = on("Frame");
    paper.extra.push(Pair::new(67, "1"));
    let square = vec![vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]];
    let mut door = Block::new("DOOR");
    door.entities = vec![
        Entity::Line(dxf::Line {
            common: on("0"),
            start: [0.0; 3],
            end: [0.9, 0.0, 0.0],
        }),
        Entity::Arc(dxf::Arc {
            common: on("0"),
            center: [0.0; 3],
            radius: 0.9,
            start_angle: 0.0,
            end_angle: 90.0,
        }),
    ];
    door.attdefs = vec![AttDef {
        common: on("0"),
        tag: "MARK".into(),
        prompt: "Door mark".into(),
        default: "D1".into(),
        pos: [0.1, 0.1, 0.0],
        height: 0.2,
        flags: 0,
    }];
    let mut sheet = Block::new("*Paper_Space");
    sheet.entities = vec![
        Entity::Line(dxf::Line {
            common: on("Frame"),
            start: [10.0, 10.0, 0.0],
            end: [410.0, 10.0, 0.0],
        }),
        Entity::Text(dxf::Text {
            common: on("Frame"),
            pos: [20.0, 20.0, 0.0],
            height: 5.0,
            text: "Sheet 1".into(),
            rotation: 0.0,
            style: None,
        }),
    ];
    dxf::DxfDocument {
        header: vec![
            HeaderVar {
                name: "$INSUNITS".into(),
                values: vec![Pair::new(70, "6")],
            },
            HeaderVar {
                name: "$LWDISPLAY".into(),
                values: vec![Pair::new(290, "1")],
            },
        ],
        ltypes: vec![LineType {
            name: "DASHED".into(),
            description: "Dashed __ __".into(),
            flags: 0,
            pattern_length: 0.75,
            pattern: vec![0.5, -0.25],
            extra: vec![],
        }],
        layers: vec![
            layer("0", 0, 7, "Continuous", None),
            layer("Walls", 0, 1, "Continuous", Some(50)),
            layer("Axes", 0, 5, "DASHED", None),
            layer("Hidden", 0, -3, "Continuous", None),
            layer("Locked", 4, 2, "Continuous", None),
            layer("Frame", 0, 7, "Continuous", None),
            layer("Fill", 0, 4, "Continuous", None),
        ],
        styles: vec![TextStyle {
            name: "Notes".into(),
            flags: 0,
            height: 0.0,
            width_factor: 0.8,
            oblique: 0.0,
            font: "NotoSans-Regular.ttf".into(),
            big_font: String::new(),
            extra: vec![],
        }],
        other_tables: vec![],
        blocks: vec![door, sheet],
        entities: vec![
            Entity::Line(dxf::Line {
                common: walls.clone(),
                start: [0.0, 0.0, 0.0],
                end: [5.0, 0.0, 0.0],
            }),
            Entity::Line(dxf::Line {
                common: axes,
                start: [1.0, 1.0, 2.0],
                end: [3.0, 1.5, 2.0],
            }),
            Entity::LwPolyline(dxf::LwPolyline {
                common: walls,
                flags: 1,
                vertices: [
                    (0.0, 0.0, 0.0),
                    (5.0, 0.0, 0.5),
                    (5.0, 3.0, 0.0),
                    (0.0, 3.0, 0.0),
                ]
                .iter()
                .map(|&(x, y, bulge)| dxf::LwVertex {
                    x,
                    y,
                    bulge,
                    ..Default::default()
                })
                .collect(),
            }),
            Entity::Circle(dxf::Circle {
                common: on("0"),
                center: [2.0, 2.0, 0.0],
                radius: 0.5,
            }),
            Entity::Arc(dxf::Arc {
                common: on("0"),
                center: [1.0, 1.0, 0.0],
                radius: 1.0,
                start_angle: 30.0,
                end_angle: 120.0,
            }),
            Entity::Text(dxf::Text {
                common: on("Hidden"),
                pos: [1.0, 1.0, 0.0],
                height: 0.25,
                text: NOTE.into(),
                rotation: 30.0,
                style: Some("Notes".into()),
            }),
            Entity::MText(dxf::MText {
                common: on("0"),
                pos: [0.0, 5.0, 0.0],
                height: 0.2,
                width: 3.0,
                text: "Line one\\PLine two".into(),
                rotation: 0.0,
                style: None,
                attach: Some(1),
            }),
            Entity::Insert(dxf::Insert {
                common: on("Locked"),
                block: "DOOR".into(),
                pos: [1.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: 90.0,
                attribs: vec![dxf::Attrib {
                    common: on("0"),
                    tag: "MARK".into(),
                    value: "D7".into(),
                    pos: [1.1, 0.1, 0.0],
                    height: 0.2,
                    flags: 0,
                }],
            }),
            Entity::Insert(dxf::Insert {
                common: on("0"),
                block: "door".into(),
                pos: [3.0, 0.0, 0.0],
                scale: [-1.0, 1.0, 1.0],
                rotation: 0.0,
                attribs: vec![],
            }),
            Entity::Unknown(lower::hatch_record(&blue, &square, "SOLID")),
            Entity::Unknown(lower::hatch_record(&on("Fill"), &square, "ANSI31")),
            Entity::Unknown(vec![Pair::new(0, "SPLINE"), Pair::new(8, "0")]),
            Entity::Text(dxf::Text {
                common: paper,
                pos: [30.0, 30.0, 0.0],
                height: 3.5,
                text: "Title".into(),
                rotation: 0.0,
                style: None,
            }),
        ],
        other_sections: vec![],
        unread: Default::default(),
    }
}

#[test]
fn dwg_write_file_structure_is_valid() {
    let (bytes, rep) = write_bytes(&sample()).unwrap();
    assert_eq!(validate_r2000(&bytes), Ok(rep.objects));
    assert_eq!(version_of(&bytes), Ok(Version::R2000));
    // same input, same bytes
    assert_eq!(write_bytes(&sample()).unwrap().0, bytes);
    // the validator sees damage: a header bit, an object byte, the file header CRC
    let hdr = le32(&bytes, 0x19 + 1).unwrap() as usize;
    for at in [hdr + 40, bytes.len() / 2, 0x46] {
        let mut bad = bytes.clone();
        bad[at] ^= 0x10;
        assert!(validate_r2000(&bad).is_err(), "damage at {at:#x} not found");
    }
    // an empty drawing is a valid file too
    let (empty, rep) = write_bytes(&dxf::DxfDocument::default()).unwrap();
    assert_eq!(validate_r2000(&empty), Ok(rep.objects));
    let (doc, r) = read_bytes_report(&empty).unwrap();
    assert!(
        doc.entities.is_empty() && r.failed == 0 && r.warnings.is_empty(),
        "{r:?}"
    );
}

#[test]
fn dwg_write_reads_back_through_the_reader() {
    let src = sample();
    let (bytes, wrep) = write_bytes(&src).unwrap();
    assert_eq!(
        wrep.unsupported,
        BTreeMap::from([("SPLINE".to_string(), 1)])
    );
    assert_eq!(
        wrep.approximated
            .get("true colour stored as nearest colour index"),
        Some(&1)
    );
    assert!(wrep
        .log()
        .iter()
        .any(|l| l.starts_with("SPLINE: 1 not written")));
    let (doc, rep) = read_bytes_report(&bytes).unwrap();
    assert_eq!(rep.version, Some(Version::R2000));
    assert_eq!((rep.failed, rep.crc_mismatches), (0, 0));
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    assert!(rep.skipped.is_empty(), "{:?}", rep.skipped);
    assert_eq!(rep.objects, wrep.objects);
    assert_eq!(rep.layouts, ["Model", "Layout1"]);
    assert_eq!(doc.insunits(), 6);

    // model space: every kind except the one not supported
    let mut want = kinds(&src.entities);
    want.remove("SPLINE");
    *want.get_mut("TEXT").unwrap() -= 1; // the paper-space one
    assert_eq!(kinds(&doc.entities), want);
    let paper = doc
        .blocks
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case("*Paper_Space"))
        .unwrap();
    assert_eq!(
        kinds(&paper.entities),
        BTreeMap::from([("LINE".to_string(), 1), ("TEXT".to_string(), 2)])
    );
    let door = doc.blocks.iter().find(|b| b.name == "DOOR").unwrap();
    assert_eq!(kinds(&door.entities), kinds(&src.blocks[0].entities));
    let a = &door.attdefs[0];
    assert_eq!(
        (a.tag.as_str(), a.prompt.as_str(), a.default.as_str()),
        ("MARK", "Door mark", "D1")
    );

    // tables
    let lay = |n: &str| doc.layers.iter().find(|l| l.name == n).unwrap();
    assert_eq!(lay("Walls").color, 1);
    assert!(lay("Walls")
        .extra
        .iter()
        .any(|p| p.code == 370 && p.value == "50"));
    assert_eq!(lay("Axes").linetype, "DASHED");
    assert_eq!(lay("Hidden").color, -3);
    assert_eq!(lay("Locked").flags & 4, 4);
    let lt = doc.ltypes.iter().find(|l| l.name == "DASHED").unwrap();
    assert_eq!(
        (lt.pattern_length, lt.pattern.clone()),
        (0.75, vec![0.5, -0.25])
    );
    let st = doc.styles.iter().find(|s| s.name == "Notes").unwrap();
    assert_eq!(
        (st.width_factor, st.font.as_str()),
        (0.8, "NotoSans-Regular.ttf")
    );

    // geometry and properties
    let lines: Vec<&dxf::Line> = doc
        .entities
        .iter()
        .filter_map(|e| {
            if let Entity::Line(l) = e {
                Some(l)
            } else {
                None
            }
        })
        .collect();
    assert_eq!((lines[0].start, lines[0].end), ([0.0; 3], [5.0, 0.0, 0.0]));
    assert_eq!(
        (lines[0].common.layer.as_str(), lines[0].common.color),
        ("Walls", Some(1))
    );
    assert_eq!(lines[0].common.lineweight, Some(50));
    assert_eq!(
        (lines[1].start, lines[1].end),
        ([1.0, 1.0, 2.0], [3.0, 1.5, 2.0])
    );
    assert_eq!(lines[1].common.linetype.as_deref(), Some("DASHED"));
    for e in &doc.entities {
        match e {
            Entity::LwPolyline(p) => {
                assert!(p.closed());
                assert_eq!(p.vertices.len(), 4);
                assert_eq!((p.vertices[1].x, p.vertices[1].bulge), (5.0, 0.5));
            }
            Entity::Arc(a) => {
                assert!((a.start_angle - 30.0).abs() < 1e-9 && (a.end_angle - 120.0).abs() < 1e-9);
            }
            Entity::Circle(c) => assert_eq!((c.center, c.radius), ([2.0, 2.0, 0.0], 0.5)),
            Entity::Text(t) => {
                assert_eq!(dxf::text::decode_unicode(&t.text), NOTE);
                assert!((t.rotation - 30.0).abs() < 1e-9);
                assert_eq!((t.style.as_deref(), t.height), (Some("Notes"), 0.25));
            }
            Entity::MText(m) => {
                assert_eq!((m.text.as_str(), m.width), ("Line one\\PLine two", 3.0))
            }
            Entity::Insert(i) if i.pos[0] == 1.0 => {
                assert_eq!((i.block.as_str(), i.rotation.round()), ("DOOR", 90.0));
                assert_eq!(i.common.layer, "Locked");
                assert_eq!(
                    (i.attribs[0].tag.as_str(), i.attribs[0].value.as_str()),
                    ("MARK", "D7")
                );
            }
            Entity::Insert(i) => assert_eq!((i.scale, i.attribs.len()), ([-1.0, 1.0, 1.0], 0)),
            Entity::Unknown(p) => {
                assert_eq!(p[0].value, "HATCH");
                let name = p.iter().find(|x| x.code == 2).unwrap().value.as_str();
                assert!(name == "SOLID" || name == "ANSI31", "{name}");
                assert_eq!(p.iter().filter(|x| x.code == 10).count(), 5, "{p:?}");
            }
            _ => {}
        }
    }
}

/// Entity count by kind that the writer should store for `doc`: model and paper space, block
/// contents, attribute definitions and the attributes of inserts, less the kinds not written.
fn written_kinds(doc: &dxf::DxfDocument, rep: &DwgWriteReport) -> BTreeMap<String, usize> {
    let mut m = kinds(&doc.entities);
    for b in &doc.blocks {
        for (k, n) in kinds(&b.entities) {
            *m.entry(k).or_default() += n;
        }
        if !b.attdefs.is_empty() {
            *m.entry("ATTDEF".into()).or_default() += b.attdefs.len();
        }
    }
    let attribs: usize = std::iter::once(&doc.entities)
        .chain(doc.blocks.iter().map(|b| &b.entities))
        .flatten()
        .map(|e| match e {
            Entity::Insert(i) => i.attribs.len(),
            _ => 0,
        })
        .sum();
    if attribs > 0 {
        m.insert("ATTRIB".into(), attribs);
    }
    for (k, n) in &rep.unsupported {
        // "INSERT (of a layout block)" counts against INSERT
        let kind = k.split(" (").next().unwrap_or(k);
        if let Some(v) = m.get_mut(kind) {
            *v -= n;
        }
    }
    m.retain(|_, v| *v > 0);
    m
}

/// Writes `doc` for the check with an independent DWG reader when `DDC_DWG_SAMPLES` names a
/// folder (branch-check sets it): `<name>.dwg` and `<name>.expect.json` (entity counts by kind,
/// layout names, text style flags). Returns the file.
pub(crate) fn external_sample(name: &str, doc: &dxf::DxfDocument) -> Vec<u8> {
    let (bytes, rep) = write_bytes(doc).unwrap();
    let by_kind = written_kinds(doc, &rep);
    assert_eq!(by_kind.values().sum::<usize>(), rep.entities, "{by_kind:?}");
    let Some(dir) = std::env::var_os("DDC_DWG_SAMPLES") else {
        return bytes;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (_, read) = read_bytes_report(&bytes).unwrap();
    let styles: BTreeMap<&str, i32> = doc
        .styles
        .iter()
        .map(|s| (s.name.as_str(), s.flags & 5))
        .collect();
    let expect = serde_json::json!({
        "entities": rep.entities,
        "by_kind": by_kind,
        "layouts": read.layouts,
        "styles": styles,
    });
    std::fs::write(dir.join(format!("{name}.dwg")), &bytes).unwrap();
    std::fs::write(
        dir.join(format!("{name}.expect.json")),
        serde_json::to_string_pretty(&expect).unwrap(),
    )
    .unwrap();
    bytes
}

fn style(name: &str, flags: i32, font: &str) -> TextStyle {
    TextStyle {
        name: name.into(),
        flags,
        height: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        font: font.into(),
        big_font: String::new(),
        extra: vec![],
    }
}

/// Three layouts as a DXF file from a CAD tool gives them: `*Paper_Space` (active) and
/// `*Paper_Space0`, named by LAYOUT objects that point at their block records.
fn three_layouts() -> dxf::DxfDocument {
    let rec = |h: &str, n: &str| {
        vec![
            Pair::new(0, "BLOCK_RECORD"),
            Pair::new(5, h),
            Pair::new(2, n),
        ]
    };
    let lay = |name: &str, tab: &str, rec: &str| {
        vec![
            Pair::new(0, "LAYOUT"),
            Pair::new(5, "90"),
            Pair::new(100, "AcDbPlotSettings"),
            Pair::new(1, "page setup"),
            Pair::new(100, "AcDbLayout"),
            Pair::new(1, name),
            Pair::new(70, "1"),
            Pair::new(71, tab),
            Pair::new(330, rec),
        ]
    };
    let line = |c: Common, x: f64| {
        Entity::Line(dxf::Line {
            common: c,
            start: [x, 0.0, 0.0],
            end: [x, 10.0, 0.0],
        })
    };
    let mut paper = on("0");
    paper.extra.push(Pair::new(67, "1"));
    let mut second = Block::new("*Paper_Space0");
    second.entities = vec![
        line(on("0"), 1.0),
        line(on("0"), 2.0),
        Entity::Text(dxf::Text {
            common: on("0"),
            pos: [5.0, 5.0, 0.0],
            height: 2.5,
            text: "Sheet B".into(),
            rotation: 0.0,
            style: Some("Vertical".into()),
        }),
    ];
    let mut objects = lay("Model", "0", "1E");
    objects.extend(lay("Sheet A", "1", "1F"));
    objects.extend(lay("Sheet B", "2", "2A"));
    dxf::DxfDocument {
        styles: vec![
            style("Vertical", 4, "txt.shx"),
            style("Shapes", 1, "ltypeshp.shx"),
        ],
        other_tables: vec![dxf::RawTable {
            name: "BLOCK_RECORD".into(),
            header: vec![],
            entries: vec![
                rec("1E", "*Model_Space"),
                rec("1F", "*Paper_Space"),
                rec("2A", "*Paper_Space0"),
            ],
        }],
        other_sections: vec![dxf::RawSection {
            name: "OBJECTS".into(),
            pairs: objects,
        }],
        blocks: vec![second],
        entities: vec![
            line(on("0"), 0.0),
            line(paper, 3.0),
            // a layout block is not a block to insert
            Entity::Insert(dxf::Insert {
                common: on("0"),
                block: "*Paper_Space0".into(),
                ..Default::default()
            }),
        ],
        ..Default::default()
    }
}

#[test]
fn dwg_write_style_flags_keep_vertical_and_shape_apart() {
    let doc = three_layouts();
    let bytes = external_sample("style_flags", &doc);
    let (back, rep) = read_bytes_report(&bytes).unwrap();
    assert_eq!((rep.failed, rep.crc_mismatches), (0, 0), "{rep:?}");
    let flags = |n: &str| back.styles.iter().find(|s| s.name == n).unwrap().flags & 5;
    assert_eq!((flags("Vertical"), flags("Shapes")), (4, 1));
}

#[test]
fn dwg_write_more_paper_spaces_are_real_layouts() {
    let doc = three_layouts();
    let bytes = external_sample("three_layouts", &doc);
    let (_, wrep) = write_bytes(&doc).unwrap();
    assert_eq!(validate_r2000(&bytes), Ok(wrep.objects));
    assert_eq!(
        wrep.unsupported,
        BTreeMap::from([("INSERT (of a layout block)".to_string(), 1)])
    );
    let (back, rep) = read_bytes_report(&bytes).unwrap();
    assert_eq!((rep.failed, rep.crc_mismatches), (0, 0), "{rep:?}");
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    let mut names = rep.layouts.clone();
    names.sort();
    assert_eq!(names, ["Model", "Sheet A", "Sheet B"]);
    let block = |n: &str| back.blocks.iter().find(|b| b.name.eq_ignore_ascii_case(n));
    assert_eq!(
        kinds(&block("*Paper_Space0").unwrap().entities),
        BTreeMap::from([("LINE".to_string(), 2), ("TEXT".to_string(), 1)])
    );
    assert_eq!(block("*Paper_Space").unwrap().entities.len(), 1);
    assert_eq!(
        kinds(&back.entities),
        BTreeMap::from([("LINE".to_string(), 1)])
    );

    // without LAYOUT objects (a DWG import, a hand-made document) the names are made up
    let mut bare = doc.clone();
    bare.other_sections.clear();
    bare.blocks.push(Block::new("*Paper_Space1"));
    let (bytes, _) = write_bytes(&bare).unwrap();
    let mut names = read_bytes_report(&bytes).unwrap().1.layouts;
    names.sort();
    assert_eq!(names, ["Layout1", "Layout2", "Layout3", "Model"]);
}

#[test]
fn dwg_write_samples_for_the_independent_reader() {
    external_sample("sample", &sample());
    external_sample("empty", &dxf::DxfDocument::default());
}
