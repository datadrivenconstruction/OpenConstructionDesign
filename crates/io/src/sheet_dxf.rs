// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! DXF of a sheet: millimetre paper, Y up, one layer per sheet layer (a hidden one is switched
//! off), every pen on the standard lineweight scale, solid fills as hatches, text in any script
//! (UTF-8, a style per script). Logos are left out: a raster needs an image definition that
//! plain DXF viewers do not share; the stats count them.

use std::collections::HashSet;
use std::path::Path;

use crate::dxf::{emit, Common, DxfDocument, Entity, Line, LwPolyline, LwVertex};
use crate::mesh_dxf::layer_name;
use crate::pdf::{Item, Sheet};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetDxfStats {
    pub layers: usize,
    pub lines: usize,
    pub texts: usize,
    pub hatches: usize,
    /// Images that were not written.
    pub images_skipped: usize,
    /// Items with fewer than two distinct finite points or no finite position.
    pub dropped: usize,
}

fn finite(p: [f64; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

fn common(layer: &str, lw: i32, rgb: [u8; 3]) -> Common {
    let mut c = Common::on_layer(layer);
    c.lineweight = Some(lw);
    if rgb != [0, 0, 0] {
        c.color = Some(emit::aci(rgb));
        c.true_color = Some(emit::true_color(rgb));
    }
    c
}

/// Unique layer names (DXF compares them without case), the unassigned one last.
fn names(sheet: &Sheet) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = vec![];
    for l in &sheet.layers {
        let base = layer_name(&l.name);
        let mut n = base.clone();
        let mut k = 1;
        while !seen.insert(n.to_lowercase()) {
            k += 1;
            n = format!("{base}-{k}");
        }
        out.push(n);
    }
    let mut n = "unassigned".to_string();
    while !seen.insert(n.to_lowercase()) {
        n.push('_');
    }
    out.push(n);
    out
}

pub fn build(sheet: &Sheet) -> Result<(DxfDocument, SheetDxfStats), String> {
    let (w, h) = (sheet.width_mm, sheet.height_mm);
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return Err(format!("sheet size {w} x {h} mm"));
    }
    let names = names(sheet);
    let n = sheet.layers.len();
    let name_of = |l: usize| names[l.min(n)].as_str();
    let mut doc = DxfDocument::default();
    let mut st = SheetDxfStats::default();
    let mut used = vec![false; n + 1];
    for it in &sheet.items {
        match it {
            Item::Polyline { pts, closed, weight_mm, rgb, layer } => {
                let mut v: Vec<[f64; 2]> = vec![];
                for p in pts.iter().copied().filter(|p| finite(*p)) {
                    if v.last().map_or(true, |q| *q != p) {
                        v.push(p);
                    }
                }
                if *closed && v.len() > 1 && v.first() == v.last() {
                    v.pop();
                }
                if v.len() < 2 || (*closed && v.len() < 3) {
                    st.dropped += 1;
                    continue;
                }
                used[(*layer).min(n)] = true;
                let c = common(name_of(*layer), emit::lineweight(*weight_mm), *rgb);
                if v.len() == 2 && !*closed {
                    doc.entities.push(Entity::Line(Line {
                        common: c,
                        start: [v[0][0], v[0][1], 0.0],
                        end: [v[1][0], v[1][1], 0.0],
                    }));
                } else {
                    doc.entities.push(Entity::LwPolyline(LwPolyline {
                        common: c,
                        flags: i32::from(*closed),
                        vertices: v.iter().map(|p| LwVertex { x: p[0], y: p[1], ..Default::default() }).collect(),
                    }));
                }
                st.lines += 1;
            }
            Item::Text { pos, height_mm, rotation, string, rgb, layer } => {
                if !finite(*pos) || !(*height_mm > 0.0 && height_mm.is_finite()) || string.trim().is_empty() {
                    st.dropped += 1;
                    continue;
                }
                used[(*layer).min(n)] = true;
                let rot = if rotation.is_finite() { *rotation } else { 0.0 };
                let c = common(name_of(*layer), -1, *rgb);
                let es = emit::text_lines(name_of(*layer), *pos, *height_mm, rot, string, &c);
                st.texts += es.len();
                doc.entities.extend(es);
            }
            Item::Fill { rings, rgb, layer } => {
                let rings: Vec<Vec<[f64; 2]>> = rings
                    .iter()
                    .map(|r| r.iter().copied().filter(|p| finite(*p)).collect::<Vec<_>>())
                    .collect();
                match emit::hatch(name_of(*layer), &rings, &emit::Fill::Solid, Some(*rgb), 0) {
                    Some(e) => {
                        used[(*layer).min(n)] = true;
                        doc.entities.push(e);
                        st.hatches += 1;
                    }
                    None => st.dropped += 1,
                }
            }
            Item::Image { .. } => st.images_skipped += 1,
        }
    }
    for (i, name) in names.iter().enumerate() {
        let visible = sheet.layers.get(i).map_or(true, |l| l.visible);
        if i < n || used[n] {
            doc.layers.push(emit::layer(name, None, emit::lineweight(0.25), !visible));
        }
    }
    emit::add_styles(&mut doc);
    emit::set_header(&mut doc, 4, [0.0, 0.0], [w, h]);
    st.layers = doc.layers.len();
    Ok((doc, st))
}

pub fn write_string(sheet: &Sheet) -> Result<(String, SheetDxfStats), String> {
    let (doc, st) = build(sheet)?;
    Ok((crate::dxf::write_string(&doc), st))
}

pub fn write_file(sheet: &Sheet, path: &Path) -> Result<SheetDxfStats, String> {
    let (s, st) = write_string(sheet)?;
    crate::fsutil::replace_durably_bytes(path, s.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::SheetLayer;

    fn layer(name: &str, visible: bool) -> SheetLayer {
        SheetLayer { name: name.into(), visible }
    }

    pub(crate) fn sample() -> Sheet {
        Sheet {
            width_mm: 420.0,
            height_mm: 297.0,
            layers: vec![layer("Walls", true), layer("walls", true), layer("平面図", false)],
            items: vec![
                Item::Polyline { pts: vec![[10.0, 10.0], [410.0, 10.0], [410.0, 287.0], [10.0, 287.0]], closed: true, weight_mm: 0.7, rgb: [0, 0, 0], layer: 0 },
                Item::Polyline { pts: vec![[20.0, 20.0], [120.0, 20.0]], closed: false, weight_mm: 0.18, rgb: [200, 30, 30], layer: 1 },
                Item::Polyline { pts: vec![[5.0, 5.0], [5.0, 5.0]], closed: false, weight_mm: 0.1, rgb: [0, 0, 0], layer: 0 },
                Item::Text { pos: [30.0, 30.0], height_mm: 3.5, rotation: 0.0, string: "طابق أول\nالمساحة 42 م²".into(), rgb: [0, 0, 0], layer: 0 },
                Item::Text { pos: [30.0, 60.0], height_mm: 3.5, rotation: 90.0, string: "平面図 1階 ― 居間".into(), rgb: [0, 0, 0], layer: 2 },
                Item::Fill { rings: vec![vec![[50.0, 50.0], [90.0, 50.0], [90.0, 90.0], [50.0, 90.0]], vec![[60.0, 60.0], [80.0, 60.0], [80.0, 80.0], [60.0, 80.0]]], rgb: [180, 180, 180], layer: 0 },
                Item::Polyline { pts: vec![[1.0, 1.0], [2.0, 2.0]], closed: false, weight_mm: 0.25, rgb: [0, 0, 0], layer: 9 },
            ],
        }
    }

    #[test]
    fn sheet_becomes_layers_pens_text_and_hatch() {
        let (txt, st) = write_string(&sample()).unwrap();
        assert_eq!((st.lines, st.texts, st.hatches, st.dropped, st.images_skipped), (3, 3, 1, 1, 0));
        let back = crate::dxf::read_str(&txt).unwrap();
        assert_eq!(back.insunits(), 4);
        let names: Vec<&str> = back.layers.iter().map(|l| l.name.as_str()).collect();
        for want in ["Walls", "walls-2", "平面図", "unassigned"] {
            assert!(names.contains(&want), "{want} in {names:?}");
        }
        let off = back.layers.iter().find(|l| l.name == "平面図").unwrap();
        assert!(off.color < 0, "hidden layer is off");
        let texts: Vec<&str> = back
            .entities
            .iter()
            .filter_map(|e| if let Entity::Text(t) = e { Some(t.text.as_str()) } else { None })
            .collect();
        assert_eq!(texts, ["طابق أول", "المساحة 42 م²", "平面図 1階 ― 居間"]);
        let pen = back.entities.iter().find_map(|e| match e {
            Entity::LwPolyline(p) => p.common.lineweight,
            _ => None,
        });
        assert_eq!(pen, Some(70));
    }

    #[test]
    fn bad_sheet_size_and_empty_sheet() {
        let mut s = sample();
        s.width_mm = 0.0;
        assert!(build(&s).is_err());
        let e = Sheet { width_mm: 10.0, height_mm: 10.0, layers: vec![], items: vec![] };
        let (d, st) = build(&e).unwrap();
        assert_eq!((d.entities.len(), st.layers), (0, 1), "layer 0 only");
    }
}
