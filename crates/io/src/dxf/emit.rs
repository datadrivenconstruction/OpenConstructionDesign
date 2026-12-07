// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Building blocks of the DXF the product writes (model views and sheets): lineweights on
//! the standard DXF scale, text styles that carry any script, hatches, linear dimensions with
//! their picture block, and the header values every viewer wants.

use super::{Block, Common, DxfDocument, Entity, HeaderVar, Layer, Line, Pair, Text, TextStyle};

/// The lineweights a DXF file may name (1/100 mm); anything else is read as the next one up.
pub const LINEWEIGHTS: [i32; 24] = [
    0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120, 140, 158, 200, 211,
];

/// Millimetres of a pen as the nearest standard lineweight (1/100 mm).
pub fn lineweight(mm: f64) -> i32 {
    let w = if mm.is_finite() { mm.max(0.0) * 100.0 } else { 25.0 };
    *LINEWEIGHTS
        .iter()
        .min_by(|a, b| (f64::from(**a) - w).abs().total_cmp(&(f64::from(**b) - w).abs()))
        .unwrap_or(&25)
}

pub const STYLE_LATIN: &str = "DDC";
pub const STYLE_RTL: &str = "DDC-RTL";
pub const STYLE_CJK: &str = "DDC-CJK";

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x11FF | 0x2E80..=0x303F | 0x3040..=0x30FF | 0x3100..=0x312F | 0x3130..=0x318F
        | 0x31F0..=0x31FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
        | 0xFF00..=0xFFEF | 0x20000..=0x2FFFF)
}

fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// The text style for a string: CJK wins over RTL over the Latin default.
pub fn style_for(s: &str) -> &'static str {
    if s.chars().any(is_cjk) {
        STYLE_CJK
    } else if s.chars().any(is_rtl) {
        STYLE_RTL
    } else {
        STYLE_LATIN
    }
}

/// The three styles every document of ours has: TrueType faces that every CAD system
/// substitutes from the system fonts for the glyphs they lack.
pub fn add_styles(doc: &mut DxfDocument) {
    // layer 0 is mandatory; the writer would add it without a pen
    if !doc.layers.iter().any(|l| l.name == "0") {
        doc.layers.insert(0, layer("0", None, 25, false));
    }
    for (name, font) in [(STYLE_LATIN, "Arial"), (STYLE_RTL, "Arial"), (STYLE_CJK, "MS Gothic")] {
        if doc.styles.iter().any(|s| s.name == name) {
            continue;
        }
        doc.styles.push(TextStyle {
            name: name.into(),
            flags: 0,
            height: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            font: font.into(),
            big_font: String::new(),
            extra: vec![],
        });
    }
}

/// `%%` starts a control code in TEXT; a literal percent pair is written `%%%`.
fn safe_text(s: &str) -> String {
    s.replace("%%", "%%%")
}

/// One TEXT entity per line of `s` (a group pair cannot hold a newline), the first at `pos`
/// and the next ones below it. Heights and positions are in drawing units.
pub fn text_lines(layer: &str, pos: [f64; 2], height: f64, rotation_deg: f64, s: &str, common: &Common) -> Vec<Entity> {
    let (sin, cos) = rotation_deg.to_radians().sin_cos();
    s.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| {
            let down = i as f64 * height * 1.5;
            Entity::Text(Text {
                common: Common { layer: layer.into(), ..common.clone() },
                pos: [pos[0] + down * sin, pos[1] - down * cos, 0.0],
                height,
                text: safe_text(l),
                rotation: rotation_deg,
                style: Some(style_for(l).into()),
            })
        })
        .collect()
}

/// Nearest of the nine fixed colours (1..=9) for a layer or entity; black reads as 7.
pub fn aci(rgb: [u8; 3]) -> i32 {
    const T: [(i32, [i32; 3]); 8] = [
        (1, [255, 0, 0]),
        (2, [255, 255, 0]),
        (3, [0, 255, 0]),
        (4, [0, 255, 255]),
        (5, [0, 0, 255]),
        (6, [255, 0, 255]),
        (8, [128, 128, 128]),
        (9, [192, 192, 192]),
    ];
    if rgb == [0, 0, 0] || rgb == [255, 255, 255] {
        return 7;
    }
    let d = |c: &[i32; 3]| (0..3).map(|i| (c[i] - i32::from(rgb[i])).pow(2)).sum::<i32>();
    T.iter().min_by_key(|(_, c)| d(c)).map_or(7, |(i, _)| *i)
}

pub fn true_color(rgb: [u8; 3]) -> i32 {
    (i32::from(rgb[0]) << 16) | (i32::from(rgb[1]) << 8) | i32::from(rgb[2])
}

/// A layer with its pen and, when it has one, its colour.
pub fn layer(name: &str, rgb: Option<[u8; 3]>, lw: i32, off: bool) -> Layer {
    let mut extra = vec![Pair::new(370, lw.to_string())];
    let mut color = rgb.map_or(7, aci);
    if let Some(c) = rgb {
        if c != [0, 0, 0] {
            extra.push(Pair::new(420, true_color(c).to_string()));
        }
    }
    if off {
        color = -color;
    }
    Layer { name: name.into(), flags: 0, color, linetype: "Continuous".into(), extra }
}

pub fn header(name: &str, pairs: &[(i32, String)]) -> HeaderVar {
    HeaderVar { name: name.into(), values: pairs.iter().map(|(c, v)| Pair::new(*c, v.clone())).collect() }
}

/// Insertion units (4 mm, 6 m), metric, lineweights shown, and the drawing's extents.
pub fn set_header(doc: &mut DxfDocument, insunits: i32, lo: [f64; 2], hi: [f64; 2]) {
    let f = |v: f64| format!("{v}");
    doc.header.push(header("$INSUNITS", &[(70, insunits.to_string())]));
    doc.header.push(header("$MEASUREMENT", &[(70, "1".into())]));
    doc.header.push(header("$LWDISPLAY", &[(290, "1".into())]));
    doc.header.push(header("$EXTMIN", &[(10, f(lo[0])), (20, f(lo[1])), (30, "0".into())]));
    doc.header.push(header("$EXTMAX", &[(10, f(hi[0])), (20, f(hi[1])), (30, "0".into())]));
}

/// How a hatch is filled.
#[derive(Clone, Debug)]
pub enum Fill {
    Solid,
    /// ANSI31: parallel lines at 45 degrees, `spacing` apart (drawing units).
    Lines { spacing: f64 },
}

fn pairs_of(v: Vec<(i32, String)>) -> Vec<Pair> {
    v.into_iter().map(|(c, s)| Pair::new(c, s)).collect()
}

/// HATCH over closed rings: the first ring of every group of nested rings is a boundary and the
/// next level a hole (odd-even style, so any nesting reads right). Rings with fewer than three
/// points are dropped; nothing is returned when none is left.
pub fn hatch(layer: &str, rings: &[Vec<[f64; 2]>], fill: &Fill, rgb: Option<[u8; 3]>, lw: i32) -> Option<Entity> {
    let rings: Vec<&Vec<[f64; 2]>> = rings.iter().filter(|r| r.len() >= 3).collect();
    if rings.is_empty() {
        return None;
    }
    let f = |v: f64| format!("{v}");
    let mut p: Vec<(i32, String)> = vec![
        (0, "HATCH".into()),
        (100, "AcDbEntity".into()),
        (8, layer.into()),
        (370, lw.to_string()),
    ];
    if let Some(c) = rgb.filter(|c| *c != [0, 0, 0]) {
        p.push((62, aci(c).to_string()));
        p.push((420, true_color(c).to_string()));
    }
    p.extend([
        (100, "AcDbHatch".into()),
        (10, "0".into()),
        (20, "0".into()),
        (30, "0".into()),
        (210, "0".into()),
        (220, "0".into()),
        (230, "1".into()),
        (2, if matches!(fill, Fill::Solid) { "SOLID" } else { "ANSI31" }.into()),
        (70, if matches!(fill, Fill::Solid) { "1" } else { "0" }.into()),
        (71, "0".into()),
        (91, rings.len().to_string()),
    ]);
    for (i, r) in rings.iter().enumerate() {
        // an outer ring is external (1), a hole is only a polyline path (2)
        let outer = (0..rings.len()).filter(|j| *j != i && inside(r[0], rings[*j])).count() % 2 == 0;
        p.push((92, if outer { 3 } else { 2 }.to_string()));
        p.push((72, "0".into()));
        p.push((73, "1".into()));
        p.push((93, r.len().to_string()));
        for v in r.iter() {
            p.push((10, f(v[0])));
            p.push((20, f(v[1])));
        }
        p.push((97, "0".into()));
    }
    p.push((75, "0".into()));
    p.push((76, "1".into()));
    if let Fill::Lines { spacing } = fill {
        // ANSI31 repeats every 3.175 along the normal of its 45 degree lines
        let s = spacing / 3.175;
        let off = 2.2450640303 * s;
        p.extend([
            (52, "0".into()),
            (41, "1".into()),
            (77, "0".into()),
            (78, "1".into()),
            (53, "45".into()),
            (43, "0".into()),
            (44, "0".into()),
            (45, f(-off)),
            (46, f(off)),
            (79, "0".into()),
        ]);
    }
    p.push((47, "1".into()));
    p.push((98, "0".into()));
    Some(Entity::Unknown(pairs_of(p)))
}

/// Point in ring (even-odd).
pub fn inside(pt: [f64; 2], ring: &[[f64; 2]]) -> bool {
    let mut c = false;
    let mut j = ring.len().wrapping_sub(1);
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > pt[1]) != (b[1] > pt[1]) && pt[0] < (b[0] - a[0]) * (pt[1] - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
        j = i;
    }
    c
}

fn seg(layer: &str, a: [f64; 2], b: [f64; 2]) -> Entity {
    Entity::Line(Line {
        common: Common::on_layer(layer),
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    })
}

/// A linear dimension of `from` to `to` along the X axis (`vertical` false) or the Y axis,
/// its dimension line `offset` away on the side the sign tells. Returns the DIMENSION and
/// the anonymous block `*D<n>` holding its picture (extension lines, ticks, value), which
/// the caller adds to the document. `shown` is the text; `height` the text height.
pub fn linear_dim(
    layer: &str,
    n: usize,
    from: [f64; 2],
    to: [f64; 2],
    vertical: bool,
    offset: f64,
    height: f64,
    shown: &str,
) -> (Entity, Block) {
    let name = format!("*D{n}");
    let (dl_from, dl_to) = if vertical {
        ([from[0] + offset, from[1]], [to[0] + offset, to[1]])
    } else {
        ([from[0], from[1] + offset], [to[0], to[1] + offset])
    };
    let gap = offset.abs() * 0.1;
    let over = offset.abs() * 0.15;
    let sgn = if offset < 0.0 { -1.0 } else { 1.0 };
    let ext = |p: [f64; 2], q: [f64; 2]| {
        let (dx, dy) = if vertical { (sgn, 0.0) } else { (0.0, sgn) };
        seg(layer, [p[0] + dx * gap, p[1] + dy * gap], [q[0] + dx * over, q[1] + dy * over])
    };
    let tick = height * 0.5;
    let t = |c: [f64; 2]| seg(layer, [c[0] - tick, c[1] - tick], [c[0] + tick, c[1] + tick]);
    let mid = [(dl_from[0] + dl_to[0]) / 2.0, (dl_from[1] + dl_to[1]) / 2.0];
    let mut block = Block::new(name.clone());
    block.layer = layer.into();
    block.flags = 1;
    block.entities = vec![ext(from, dl_from), ext(to, dl_to), seg(layer, dl_from, dl_to), t(dl_from), t(dl_to)];
    let half = shown.chars().count() as f64 * height * 0.3;
    let (tp, rot) = if vertical {
        ([mid[0] - height * 0.4, mid[1] - half], 90.0)
    } else {
        ([mid[0] - half, mid[1] + height * 0.4], 0.0)
    };
    block.entities.extend(text_lines(layer, tp, height, rot, shown, &Common::default()));
    let measured = if vertical { (to[1] - from[1]).abs() } else { (to[0] - from[0]).abs() };
    let f = |v: f64| format!("{v}");
    let pairs = vec![
        (0, "DIMENSION".to_string()),
        (100, "AcDbEntity".into()),
        (8, layer.into()),
        (100, "AcDbDimension".into()),
        (2, name),
        (10, f(dl_from[0])),
        (20, f(dl_from[1])),
        (30, "0".into()),
        (11, f(mid[0])),
        (21, f(mid[1])),
        (31, "0".into()),
        (70, "0".into()),
        (42, f(measured)),
        (3, "Standard".into()),
        (100, "AcDbAlignedDimension".into()),
        (13, f(from[0])),
        (23, f(from[1])),
        (33, "0".into()),
        (14, f(to[0])),
        (24, f(to[1])),
        (34, "0".into()),
        (50, if vertical { "90" } else { "0" }.into()),
        (100, "AcDbRotatedDimension".into()),
    ];
    (Entity::Unknown(pairs_of(pairs)), block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lineweights_snap_to_the_dxf_scale() {
        assert_eq!(lineweight(0.25), 25);
        assert_eq!(lineweight(0.26), 25);
        assert_eq!(lineweight(0.0), 0);
        assert_eq!(lineweight(0.45), 40);
        assert_eq!(lineweight(5.0), 211);
        assert_eq!(lineweight(f64::NAN), 25);
        assert!(LINEWEIGHTS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn styles_follow_the_script() {
        assert_eq!(style_for("Wall 200"), STYLE_LATIN);
        assert_eq!(style_for("طابق أول"), STYLE_RTL);
        assert_eq!(style_for("平面図 1階"), STYLE_CJK);
        assert_eq!(style_for("Plan 平面"), STYLE_CJK);
        assert_eq!(style_for("שלום"), STYLE_RTL);
    }

    #[test]
    fn text_lines_split_and_guard_percent_codes() {
        let es = text_lines("L", [0.0, 0.0], 2.0, 0.0, "a\n\nb 50%%", &Common::default());
        assert_eq!(es.len(), 2);
        let Entity::Text(t) = &es[1] else { panic!() };
        assert_eq!(t.text, "b 50%%%");
        assert!((t.pos[1] + 6.0).abs() < 1e-9, "{:?}", t.pos);
    }

    #[test]
    fn hatch_marks_holes_and_drops_slivers() {
        let sq = |a: f64, b: f64| vec![[a, a], [b, a], [b, b], [a, b]];
        let h = hatch("H", &[sq(0.0, 10.0), sq(2.0, 4.0), vec![[0.0, 0.0], [1.0, 1.0]]], &Fill::Solid, None, 13).unwrap();
        let Entity::Unknown(p) = h else { panic!() };
        let flags: Vec<&str> = p.iter().filter(|x| x.code == 92).map(|x| x.value.as_str()).collect();
        assert_eq!(flags, ["3", "2"]);
        assert!(hatch("H", &[vec![[0.0, 0.0]]], &Fill::Solid, None, 13).is_none());
    }

    #[test]
    fn dimension_carries_its_picture() {
        let (e, b) = linear_dim("D", 3, [0.0, 0.0], [5000.0, 0.0], false, -300.0, 100.0, "5000");
        assert_eq!(b.name, "*D3");
        assert_eq!(b.flags, 1);
        assert!(b.entities.len() >= 6);
        let Entity::Unknown(p) = e else { panic!() };
        assert!(p.iter().any(|x| x.code == 42 && x.value == "5000"));
    }
}
