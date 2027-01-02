// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::ru_fixtures::ru;
use ddc_model::{LayerSpec, LineClass, Model, OpeningSpec, PlanViewSpec, RoomSpec, Swing, ViewPrim, WallSpec};

/// A 6×4 m room by outer faces (200 wall inward), door 900, window 1500 — as in model::views.
fn plan() -> PlanView {
    plan_model().0
}

fn plan_model() -> (PlanView, Model) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m
        .add_wall_type(
            "W",
            &[LayerSpec {
                material: "Brick".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let specs: Vec<WallSpec> = (0..4)
        .map(|k| WallSpec {
            a: c[k],
            b: c[(k + 1) % 4],
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: Some(0.0),
        })
        .collect();
    let ids = m.add_walls(&specs).unwrap();
    let op = |along, width, sill, height, kind: &str| OpeningSpec {
        along,
        width,
        sill,
        height,
        kind: kind.into(),
    };
    m.add_opening_with(ids[0], &op(1.0, 0.9, 0.0, 2.1, "door"), Swing::default())
        .unwrap();
    m.add_opening(ids[2], &op(2.0, 1.5, 0.9, 1.5, "window"))
        .unwrap();
    m.add_room(&RoomSpec {
        level: lv,
        name: ru("office_word").into(),
        number: "101".into(),
        point: (3.0, 2.0),
        height: 3.0,
    })
    .unwrap();
    let v = m
        .plan_view(&PlanViewSpec {
            level: lv,
            cut_height: 1.2,
            grids: vec![],
        })
        .unwrap();
    (v, m)
}

fn gost_fields() -> BTreeMap<String, String> {
    [
        ("designation", ru("designation_code")),
        ("title", ru("floor_plan")),
        ("organization", ru("org_project")),
        ("developer", ru("ivanov")),
        ("checker", ru("petrov")),
        ("stage", ru("cyr_pe")),
        ("sheet", "1"),
        ("sheets", "3"),
        ("date", "11.26"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

fn a3_gost(view: &PlanView) -> SheetDrawing {
    compose(&SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: "gost".into(),
        pens: None,
        fields: gost_fields(),
        viewports: vec![Viewport {
            view,
            scale: 50.0,
            rect: None,
            title: ru("plan_floor1").into(),
        }],
        units: LengthUnits::Metric,
        area_unit: None,
        logo: None,
        words: None,
    })
    .unwrap()
}

#[test]
fn scale_captions_in_feet_and_inches() {
    use super::LengthUnits::{Imperial, Metric};
    assert_eq!(scale_text(96.0, Imperial), "1/8\" = 1'-0\"");
    assert_eq!(scale_text(192.0, Imperial), "1/16\" = 1'-0\"");
    assert_eq!(scale_text(240.0, Imperial), "1\" = 20'");
    assert_eq!(scale_text(100.0, Imperial), "1:100");
    assert_eq!(scale_text(96.0, Metric), "1:96");
    assert_eq!(paper_size("ARCH D", true).unwrap(), (914.4, 609.6));
    assert!(standards().contains(&"us".to_string()));
}

#[test]
fn paper_and_profiles() {
    assert_eq!(paper_size("A3", true).unwrap(), (420.0, 297.0));
    assert_eq!(paper_size("A4", false).unwrap(), (210.0, 297.0));
    assert_eq!(paper_size("ANSI B", true).unwrap(), (431.8, 279.4));
    assert!(paper_size("B7", true).is_err());
    assert_eq!(papers().len(), 15);
    assert!(standards().contains(&"iso".to_string()) && standards().contains(&"gost".to_string()));
    let g50 = weights("gost", 50.0).unwrap();
    let g100 = weights("gost", 100.0).unwrap();
    let i200 = weights("iso", 200.0).unwrap();
    assert_eq!((g50.cut, g100.cut, i200.cut), (0.8, 0.6, 0.35));
    assert_eq!(
        (weights("iso", 50.0).unwrap().cut, i200.dim_text),
        (0.7, 1.8)
    );
    assert!(weights("ansi-x", 50.0).is_err());
}

#[test]
fn sheet_a3_gost_pdf_roundtrip() {
    let v = plan();
    let s = a3_gost(&v);
    let bytes = s.to_pdf().unwrap();
    assert_eq!(bytes, a3_gost(&v).to_pdf().unwrap(), "deterministic PDF");
    let f = crate::pdf::import::PdfFile::parse(&bytes).unwrap();
    assert_eq!(f.page_count(), 1);
    let p = f.page(0).unwrap();
    assert!((p.width_mm - 420.0).abs() < 0.01 && (p.height_mm - 297.0).abs() < 0.01);
    let texts: Vec<&str> = p.texts.iter().map(|t| t.string.as_str()).collect();
    for want in [
        ru("dev_label"),
        ru("check_label"),
        ru("norm_label"),
        ru("approve_label"),
        // GOST R 21.101 form 3: stage and sheet count; the scale sits in the view title
        "\u{0421}\u{0442}\u{0430}\u{0434}\u{0438}\u{044f}",
        "\u{041a}\u{043e}\u{043b}.\u{0443}\u{0447}.",
        ru("sheet_word"),
        ru("sheets_word"),
        ru("designation_code"),
        ru("floor_plan"),
        ru("org_project"),
        ru("ivanov"),
        ru("petrov"),
        "\u{041f}\u{043b}\u{0430}\u{043d} 1 \u{044d}\u{0442}\u{0430}\u{0436}\u{0430}  1:50",
        ru("office_word"),
        "101",
        ru("area_20_16"),
        "6000",
        "4000",
        "1000",
        "900",
        "4100",
        "2500",
        "1500",
        "2000",
    ] {
        assert!(texts.contains(&want), "missing {want:?} in {texts:?}");
    }
    assert_eq!(texts.iter().filter(|t| **t == "6000").count(), 2);
    assert_eq!(texts.iter().filter(|t| **t == "4000").count(), 2);
}

#[test]
fn sheet_scale_and_frame_geometry() {
    let v = plan();
    let s = a3_gost(&v);
    // South wall section 6000 mm → 120 mm on the sheet at 1:50; GOST frame: 20/5/5/5.
    let frame: Vec<&Vec<[f64; 2]>> = s
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Line { pts, layer, .. } if *layer == FRAME => Some(pts),
            _ => None,
        })
        .collect();
    assert_eq!(frame[1][0], [20.0, 5.0]);
    assert_eq!(frame[1][2], [415.0, 292.0]);
    let cuts: Vec<(usize, f64, f64)> = s
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Line {
                pts, layer, weight, closed, ..
            } if *layer == CUT => {
                let back = closed.then(|| [pts[pts.len() - 1], pts[0]]);
                let all = pts.windows(2).chain(back.iter().map(|b| &b[..]));
                Some((pts.len(), all.map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum(), *weight))
            }
            _ => None,
        })
        .collect();
    assert!(cuts.iter().all(|c| c.2 == 0.8), "{cuts:?}");
    // both faces of the walls less the openings, and the four jambs: walls of one material meet
    // without a line across the corner. 20 + 18.4 - 2 x 2.4 + 4 x 0.2 m at 1:50
    let total: f64 = cuts.iter().map(|c| c.1).sum();
    assert!((total - 688.0).abs() < 1e-6, "{total}: {cuts:?}");
    // ISO 1:100 is thinner and has a different title block.
    let iso = compose(&SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: "iso".into(),
        pens: None,
        fields: [("title".to_string(), "Ground floor".to_string())].into(),
        viewports: vec![Viewport {
            view: &v,
            scale: 100.0,
            rect: None,
            title: String::new(),
        }],
        units: LengthUnits::Metric,
        area_unit: None,
        logo: None,
        words: None,
    })
    .unwrap();
    let pdf = iso.to_pdf().unwrap();
    let p = crate::pdf::import::PdfFile::parse(&pdf)
        .unwrap()
        .page(0)
        .unwrap();
    let texts: Vec<&str> = p.texts.iter().map(|t| t.string.as_str()).collect();
    for want in [
        "Legal owner",
        "Identification number",
        "Date of issue",
        "Ground floor",
        "1:100",
        "20.16 m²",
    ] {
        assert!(texts.contains(&want), "missing {want:?}");
    }
}

#[test]
fn sheet_dxf_paper_and_model_space() {
    let v = plan();
    let s = a3_gost(&v);
    let doc = s.to_dxf();
    let txt = crate::dxf::write_string(&doc);
    assert_eq!(
        txt,
        crate::dxf::write_string(&a3_gost(&v).to_dxf()),
        "deterministic DXF"
    );
    let back = crate::dxf::read_str(&txt).unwrap();
    let paper = back
        .blocks
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case("*Paper_Space"))
        .unwrap();
    assert_eq!(paper.entities.len(), s.marks.len());
    let in_view = s.marks.iter().filter(|m| m.0.is_some()).count();
    assert_eq!(back.entities.len(), in_view);
    // Model space 1:1: wall sections in original coordinates.
    let has_text =
        |e: &crate::dxf::Entity, s: &str| matches!(e, crate::dxf::Entity::Text(t) if t.text == s);
    assert!(paper.entities.iter().any(|e| has_text(e, ru("dev_label"))));
    assert!(back.entities.iter().any(|e| has_text(e, ru("area_20_16"))));
    let xs: Vec<f64> = back
        .entities
        .iter()
        .filter_map(|e| match e {
            crate::dxf::Entity::LwPolyline(p) if p.common.layer == "Cut" => {
                Some(p.vertices.iter().map(|v| v.x).fold(f64::MIN, f64::max))
            }
            _ => None,
        })
        .collect();
    let max = xs.iter().cloned().fold(f64::MIN, f64::max);
    assert!((max - 6.0).abs() < 1e-9, "{max}");
}

fn sheet(
    view: &PlanView,
    standard: &str,
    scale: f64,
    fields: BTreeMap<String, String>,
    units: LengthUnits,
) -> SheetDrawing {
    compose(&SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: standard.into(),
        pens: None,
        fields,
        viewports: vec![Viewport {
            view,
            scale,
            rect: None,
            title: String::new(),
        }],
        units,
        area_unit: None,
        logo: None,
        words: None,
    })
    .unwrap()
}

fn texts(s: &SheetDrawing) -> Vec<&str> {
    s.marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Text { s, .. } => Some(s.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn sheet_metre_model_paper_lengths() {
    assert_eq!(paper_mm(6.0, 100.0), 60.0);
    let v = plan();
    assert_eq!(v.bbox, [0.0, 0.0, 6.0, 4.0]);
    let s = sheet(&v, "iso", 100.0, BTreeMap::new(), LengthUnits::Metric);
    // Overall dimension of the south side 6 m at 1:100 — 60 mm between extension lines.
    let dims: Vec<f64> = s
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Line { pts, layer, .. } if *layer == DIMS && pts.len() == 2 => {
                Some(r6((pts[1][0] - pts[0][0]).abs()))
            }
            _ => None,
        })
        .collect();
    assert!(dims.contains(&60.0), "{dims:?}");
    let t = texts(&s);
    for want in ["6000", "4000", "1000", "900", "4100"] {
        assert!(t.contains(&want), "missing {want} in {t:?}");
    }
    let imp = sheet(&v, "iso", 100.0, BTreeMap::new(), LengthUnits::Imperial);
    let t = texts(&imp);
    assert!(t.contains(&"19'-8 1/4\""), "{t:?}");
    assert_eq!(format_length(0.9, LengthUnits::Imperial), "2'-11 3/8\"");
    assert_eq!(format_length(4.1, LengthUnits::Metric), "4100");
}

#[test]
fn stamp_long_value_fits_cell() {
    let v = plan();
    let long = ru("long_title");
    let mut f = gost_fields();
    f.insert("title".into(), long.into());
    let d = data();
    let st = &d["standards"]["gost"];
    let min_h = num(st, "stamp_min_h");
    let cell = st["stamp"]["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c.get("field").and_then(Value::as_str) == Some("title"))
        .unwrap()
        .clone();
    let s = sheet(&v, "gost", 50.0, f, LengthUnits::Metric);
    let (w, _) = paper_size("A3", true).unwrap();
    let sx = w - 5.0 - num(&st["stamp"], "w");
    let (cx, cw) = (sx + num(&cell, "x"), num(&cell, "w"));
    let (pos, h, txt) = s
        .marks
        .iter()
        .find_map(|(_, m)| match m {
            Mark::Text { pos, h, s, .. } if s.ends_with('…') => Some((*pos, *h, s.clone())),
            _ => None,
        })
        .expect("long title truncated");
    assert!(h >= min_h - 1e-12, "{h}");
    assert!(
        pos[0] >= cx && pos[0] + text_w(&txt, h) <= cx + cw + 1e-9,
        "{txt}"
    );
    assert!(long.starts_with(txt.trim_end_matches('…')));
    // A short value is unchanged.
    assert!(texts(&s).contains(&ru("ivanov")));
}

/// ISO A3 sheet: plan + section through the door + south elevation, 1:100 — PDF and DXF are reproducible.
#[test]
fn sheet_plan_section_elevation_pdf_dxf() {
    use ddc_model::{SectionSpec, ViewKind};
    let (plan, mut m) = plan_model();
    m.add_level("L2", 3.0).unwrap();
    let cut = m
        .section_view(
            &SectionSpec {
                kind: ViewKind::Section,
                name: "1-1".into(),
                a: (1.45, -1.0),
                b: (1.45, 5.0),
                depth: 10.0,
                far_clip: false,
                steps: vec![],
            },
            &[],
        )
        .unwrap();
    assert!(cut.count(|p| matches!(p, ViewPrim::SectionCut { .. })) >= 2);
    let ids = m.add_compass_elevations(3.0).unwrap();
    let south = m.draw_view_def(ids[1], &[]).unwrap();
    assert!(south.count(|p| matches!(p, ViewPrim::Edge { .. })) > 0);
    let compose_it = || {
        let vp = |view, x: f64, title: &str| Viewport {
            view,
            scale: 100.0,
            rect: Some([x, 80.0, 125.0, 150.0]),
            title: title.into(),
        };
        compose(&SheetSpec {
            paper: "A3".into(),
            landscape: true,
            standard: "iso".into(),
            pens: None,
            fields: BTreeMap::new(),
            viewports: vec![
                vp(&plan, 20.0, "Plan"),
                vp(&cut, 150.0, "Section 1-1"),
                vp(&south, 280.0, "South"),
            ],
            units: LengthUnits::Metric,
            area_unit: None,
            logo: None,
            words: None,
        })
        .unwrap()
    };
    let s = compose_it();
    let pdf = s.to_pdf().unwrap();
    assert_eq!(pdf, compose_it().to_pdf().unwrap(), "deterministic PDF");
    let f = crate::pdf::import::PdfFile::parse(&pdf).unwrap();
    assert_eq!(f.page_count(), 1);
    let p = f.page(0).unwrap();
    let texts: Vec<&str> = p.texts.iter().map(|t| t.string.as_str()).collect();
    for want in ["L1", "L2", "±0.000", "+3.000", "3000"] {
        assert!(texts.contains(&want), "missing {want:?} in {texts:?}");
    }
    let txt = crate::dxf::write_string(&s.to_dxf());
    assert_eq!(txt, crate::dxf::write_string(&compose_it().to_dxf()));
    let back = crate::dxf::read_str(&txt).unwrap();
    let on = |l: &str| {
        back.entities
            .iter()
            .filter(|e| match e {
                crate::dxf::Entity::Line(x) => x.common.layer == l,
                crate::dxf::Entity::LwPolyline(x) => x.common.layer == l,
                _ => false,
            })
            .count()
    };
    for l in ["Cut", "Hatch", "Projection", "Levels"] {
        assert!(on(l) > 0, "empty layer {l}");
    }
}

/// Dimension objects on the sheet: auto dimensions 6×4, arc, angle, level mark; two tags without overlap.
#[test]
fn sheet_model_dims_exact_and_no_label_overlap() {
    use ddc_model::{DimKind, DimRef, DimSpec};
    let (_, mut m) = plan_model();
    let lv = 1;
    m.add_room(&RoomSpec {
        level: lv,
        name: "B".into(),
        number: "102".into(),
        point: (3.1, 2.0),
        height: 3.0,
    })
    .unwrap();
    assert_eq!(m.auto_dimension(lv).unwrap().len(), 10);
    let mut sp = DimSpec {
        level: lv,
        kind: DimKind::Spot,
        refs: vec![
            DimRef::WallLevel { wall: 1, top: true },
            DimRef::Point((1.0, 1.0)),
        ],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 0.0,
        tier: -1,
        auto: false,
    };
    m.add_dim(&sp).unwrap();
    sp.kind = DimKind::Angular;
    sp.refs = vec![DimRef::AxisLine { wall: 1 }, DimRef::AxisLine { wall: 2 }];
    sp.offset = 0.5;
    m.add_dim(&sp).unwrap();
    let v = m
        .plan_view(&PlanViewSpec {
            level: lv,
            cut_height: 1.2,
            grids: vec![],
        })
        .unwrap();
    let make = || {
        compose(&SheetSpec {
            paper: "A3".into(),
            landscape: true,
            standard: "iso".into(),
            pens: None,
            fields: BTreeMap::new(),
            viewports: vec![Viewport {
                view: &v,
                scale: 50.0,
                rect: Some([20.0, 80.0, 300.0, 200.0]),
                title: String::new(),
            }],
            units: LengthUnits::Metric,
            area_unit: None,
            logo: None,
            words: None,
        })
        .unwrap()
    };
    let s = make();
    let dims: Vec<([f64; 2], f64, String)> = s
        .marks
        .iter()
        .filter_map(|(vp, mk)| match mk {
            Mark::Text {
                pos, rot, s, layer, ..
            } if vp.is_some() && *layer == DIMS => Some((*pos, *rot, s.clone())),
            _ => None,
        })
        .collect();
    let mut strs: Vec<&str> = dims.iter().map(|d| d.2.as_str()).collect();
    strs.sort();
    assert_eq!(
        strs,
        [
            "+3.000", "1000", "1500", "2000", "2500", "4000", "4000", "4100", "6000", "6000",
            "900", "90°"
        ]
    );
    // south overall: line 18 mm (first 10 + step 8) below the face y = 140 mm, text below it, centred
    let six: Vec<&([f64; 2], f64, String)> = dims.iter().filter(|d| d.2 == "6000").collect();
    let south = six.iter().find(|d| d.0[1] < 140.0).unwrap();
    assert_eq!(south.0, [r6(170.0 - 5.72 / 2.0), 119.0]);
    assert_eq!(south.1, 0.0);
    let line = s.marks.iter().any(|(_, mk)| {
        matches!(mk, Mark::Line { pts, layer, .. } if *layer == DIMS && pts.as_slice() == [[230.0, 122.0], [110.0, 122.0]])
    });
    assert!(line, "south overall dimension line");
    // all texts of the viewport are pairwise free of overlaps
    let rects: Vec<_> = s
        .marks
        .iter()
        .filter_map(|(vp, mk)| match mk {
            Mark::Text { pos, h, rot, s, .. } if vp.is_some() => {
                Some(annot::text_rect(*pos, *h, *rot, s))
            }
            _ => None,
        })
        .collect();
    assert_eq!(ddc_geom::label::total_overlap(&rects), 0.0);
    // the first tag keeps its place (centre 170, 180 mm), the second one leaves its natural spot
    let tags: Vec<[f64; 2]> = s
        .marks
        .iter()
        .filter_map(|(_, mk)| match mk {
            Mark::Text { pos, s, layer, .. } if *layer == TAGS && s == "102" => Some(*pos),
            _ => None,
        })
        .collect();
    let first: Vec<[f64; 2]> = s
        .marks
        .iter()
        .filter_map(|(_, mk)| match mk {
            Mark::Text { pos, s, layer, .. } if *layer == TAGS && s == "101" => Some(*pos),
            _ => None,
        })
        .collect();
    // four lines at 1:50 (name, number, area, floor finish: within tag_finish_max_scale)
    assert_eq!(first[0], [r6(170.0 - text_width("101", 3.5) / 2.0), 180.0]);
    assert_ne!(tags[0], [r6(172.0 - text_width("102", 3.5) / 2.0), 180.0]);
    assert_eq!(make().to_pdf().unwrap(), s.to_pdf().unwrap());
    let a = crate::dxf::write_string(&s.to_dxf());
    assert_eq!(a, crate::dxf::write_string(&make().to_dxf()));
}

fn logo_px(w: u32, h: u32) -> crate::logo::Logo {
    let px = (0..w * h).flat_map(|_| [20u8, 90, 160, 200]).collect();
    crate::logo::Logo::from_rgba(w, h, px).unwrap()
}

fn with_logo(standard: &str, logo: Option<crate::logo::Logo>) -> SheetDrawing {
    let v = plan();
    compose(&SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: standard.into(),
        pens: None,
        fields: [("organization".to_string(), "ACME".to_string())].into(),
        viewports: vec![Viewport {
            view: &v,
            scale: 100.0,
            rect: None,
            title: String::new(),
        }],
        units: LengthUnits::Metric,
        area_unit: None,
        logo,
        words: None,
    })
    .unwrap()
}

#[test]
fn logo_sits_inside_the_owner_cell_of_both_standards() {
    for (standard, cell) in [("gost", "organization"), ("iso", "legal_owner")] {
        let d = with_logo(standard, Some(logo_px(300, 100)));
        let lg = d.logo.as_ref().unwrap_or_else(|| panic!("{standard}: no logo"));
        let c = stamp_cells(standard, "A3", true)
            .unwrap()
            .into_iter()
            .find(|c| c.key == cell)
            .unwrap();
        let [x, y, w, h] = lg.rect;
        let r = c.rect;
        assert!(x >= r[0] && y >= r[1], "{standard}: starts outside the cell");
        assert!(x + w <= r[0] + r[2] && y + h <= r[1] + r[3], "{standard}: leaves the cell");
        assert!((w / h - 3.0).abs() < 1e-6, "{standard}: proportions kept");
        // the cell's text starts right of the picture
        let text_x = d
            .marks
            .iter()
            .filter_map(|(_, m)| match m {
                Mark::Text { pos, s, .. } if s == "ACME" => Some(pos[0]),
                _ => None,
            })
            .next();
        if standard == "gost" {
            assert!(text_x.unwrap() >= x + w, "gost: text under the picture");
        }
    }
}

#[test]
fn no_logo_means_no_image_and_the_text_stays_put() {
    let d = with_logo("gost", None);
    assert!(d.logo.is_none());
    assert!(!d.to_pdf_sheet().items.iter().any(|i| matches!(i, crate::pdf::Item::Image { .. })));
    let pdf = d.to_pdf().unwrap();
    assert!(!pdf.windows(15).any(|w| w == b"/Subtype /Image"));
    let c = stamp_cells("gost", "A3", true).unwrap();
    let org = c.iter().find(|c| c.key == "organization").unwrap();
    let x = d
        .marks
        .iter()
        .find_map(|(_, m)| match m {
            Mark::Text { pos, s, .. } if s == "ACME" => Some(pos[0]),
            _ => None,
        })
        .unwrap();
    assert!((x - (org.rect[0] + 1.0)).abs() < 1e-9);
}

#[test]
fn pdf_of_a_sheet_carries_the_logo_image_with_its_transparency() {
    let d = with_logo("gost", Some(logo_px(120, 60)));
    let pdf = d.to_pdf().unwrap();
    assert!(pdf.windows(15).any(|w| w == b"/Subtype /Image"));
    assert!(pdf.windows(6).any(|w| w == b"/SMask"));
    let item = d
        .to_pdf_sheet()
        .items
        .into_iter()
        .find(|i| matches!(i, crate::pdf::Item::Image { .. }));
    assert!(item.is_some());
}

#[test]
fn fitting_the_sheet_to_a_smaller_paper_scales_the_logo_with_it() {
    let mut d = with_logo("gost", Some(logo_px(120, 60)));
    let before = d.logo.as_ref().unwrap().rect;
    let (w, h) = (d.width / 2.0, d.height / 2.0);
    d.fit_to(w, h);
    let after = d.logo.as_ref().unwrap().rect;
    assert!((after[2] - before[2] / 2.0).abs() < 1e-9);
    assert!((after[0] - before[0] / 2.0).abs() < 1e-9);
}

/// A view edge that repeats another or has no length is not drawn twice or as a dot.
#[test]
fn repeated_and_zero_length_edges_are_not_drawn() {
    let edge = |a: (f64, f64), b: (f64, f64)| ViewPrim::Edge {
        table: "wall",
        element: 1,
        class: ddc_model::LineClass::Projection,
        a,
        b,
    };
    let view = PlanView {
        prims: vec![
            edge((0.0, 0.0), (4.0, 0.0)),
            edge((4.0, 0.0), (0.0, 0.0)),
            edge((0.0, 0.0), (4.0, 0.0)),
            edge((2.0, 1.0), (2.0, 1.0)),
            edge((0.0, 0.0), (0.0, 3.0)),
        ],
        bbox: [0.0, 0.0, 4.0, 3.0],
        dims: None,
    };
    let s = sheet(&view, "gost", 50.0, gost_fields(), LengthUnits::Metric);
    let n = s
        .marks
        .iter()
        .filter(|(vp, m)| vp.is_some() && matches!(m, Mark::Line { weight, .. } if *weight > 0.3))
        .count();
    assert_eq!(n, 2, "two distinct edges are drawn once each");
}

#[test]
fn sheet_dwg_has_the_entities_of_the_dxf_export() {
    use crate::dxf::{DxfDocument, Entity};
    let doc = a3_gost(&plan()).to_dxf();
    let (bytes, wrep) = crate::dwg::write_bytes(&doc).unwrap();
    assert!(wrep.unsupported.is_empty(), "{:?}", wrep.unsupported);
    assert_eq!(crate::dwg::tests_write::external_sample("sheet", &doc), bytes);
    let (dwg, rep) = crate::dwg::read_bytes_report(&bytes).unwrap();
    assert_eq!((rep.failed, rep.crc_mismatches), (0, 0), "{rep:?}");
    let dxf = crate::dxf::read_str(&crate::dxf::write_string(&doc)).unwrap();
    let paper = |d: &DxfDocument| -> Vec<Entity> {
        d.blocks
            .iter()
            .filter(|b| b.name.eq_ignore_ascii_case("*Paper_Space"))
            .flat_map(|b| b.entities.clone())
            .collect()
    };
    let count = |v: &[Entity]| {
        let mut m = BTreeMap::<String, usize>::new();
        for e in v {
            let k = match e {
                Entity::Unknown(p) => p[0].value.clone(),
                e => format!("{:?}", std::mem::discriminant(e)),
            };
            *m.entry(k).or_default() += 1;
        }
        m
    };
    let texts = |v: &[Entity]| -> Vec<String> {
        v.iter()
            .filter_map(|e| match e {
                Entity::Text(t) => Some(crate::dxf::text::decode_unicode(&t.text)),
                _ => None,
            })
            .collect()
    };
    assert!(count(&paper(&dxf)).len() >= 3, "{:?}", count(&paper(&dxf)));
    assert_eq!(count(&paper(&dwg)), count(&paper(&dxf)));
    assert_eq!(count(&dwg.entities), count(&dxf.entities));
    assert_eq!(texts(&paper(&dwg)), texts(&paper(&dxf)));
    assert_eq!(rep.objects, wrep.objects);
    assert_eq!(rep.layouts, ["Model", "Layout1"]);
}

#[test]
fn sheets_dwg_has_a_layout_per_sheet() {
    use crate::dxf::Entity;
    let a = a3_gost(&plan());
    let b = a3_gost(&plan());
    let (bytes, wrep, log) =
        super::to_dwg(&[("A-101", "Plan", &a), ("A-101", "Plan", &b), ("A-102", "Roof: top/side", &b)]).unwrap();
    assert!(wrep.unsupported.is_empty(), "{:?}", wrep.unsupported);
    assert_eq!(log, ["model space left empty: 3 sheets, each in its own layout"]);
    let (dwg, rep) = crate::dwg::read_bytes_report(&bytes).unwrap();
    assert_eq!((rep.failed, rep.crc_mismatches), (0, 0), "{rep:?}");
    let mut names = rep.layouts.clone();
    names.sort();
    assert_eq!(names, ["A-101 Plan", "A-101 Plan (2)", "A-102 Roof_ top_side", "Model"]);
    assert!(dwg.entities.is_empty());
    let n = |name: &str| -> usize {
        dwg.blocks
            .iter()
            .filter(|b| b.name.eq_ignore_ascii_case(name))
            .map(|b| b.entities.len())
            .sum()
    };
    let one = a.to_dxf().blocks[0].entities.len();
    assert!(one > 10);
    assert_eq!((n("*Paper_Space"), n("*Paper_Space0"), n("*Paper_Space1")), (one, one, one));
    // one sheet is the sheet's own document: views stay in model space
    let (single, _, log) = super::to_dwg(&[("A-101", "Plan", &a)]).unwrap();
    assert!(log.is_empty(), "{log:?}");
    let (doc, rep) = crate::dwg::read_bytes_report(&single).unwrap();
    assert_eq!(rep.layouts, ["Model", "A-101 Plan"]);
    assert_eq!(doc.entities.len(), a.to_dxf().entities.len());
    assert!(doc.entities.iter().any(|e| matches!(e, Entity::Line(_) | Entity::LwPolyline(_))));
    assert!(super::to_dwg(&[]).is_err());
}

#[test]
fn sheet_layout_names_are_valid_and_unique() {
    let taken = vec!["A-1 Plan".to_string()];
    assert_eq!(super::layout_name("A-1", "plan", &taken), "A-1 plan (2)");
    assert_eq!(super::layout_name(" ", " ", &[]), "Sheet");
    assert_eq!(super::layout_name("", "Model", &[]), "Sheet Model");
    assert_eq!(super::layout_name("1", "a<b>|c", &[]), "1 a_b__c");
    assert_eq!(super::layout_name("1", &"x".repeat(400), &[]).chars().count(), 240);
}

/// A text that has to shrink is cut only when it does not fit at its least height either.
#[test]
fn a_text_shrunk_to_its_cell_is_not_cut() {
    for s in ["Doc. No.", "Änd.-Nr.", "Document status", "Std. check"] {
        let whole = text_w(s, 2.5);
        for k in 0..=200 {
            let avail = whole * (0.75 + 0.25 * k as f64 / 200.0);
            let (h, t) = fit_text(s, 2.5, 1.875, avail);
            assert_eq!(t, s, "{avail} of {whole}");
            assert!((1.875..=2.5).contains(&h) && text_w(&t, h) <= avail + 1e-6, "{h}");
        }
        let (h, t) = fit_text(s, 2.5, 1.875, whole * 0.7);
        assert!(h == 1.875 && t.ends_with('…') && text_w(&t, h) <= whole * 0.7 + 1e-6, "{t} {h}");
    }
    let (_, t) = fit_text("Doc. No.", 2.5, 1.875, 8.5);
    assert_eq!(t, "Doc. No.");
}

#[test]
fn a_standard_with_fixed_words_keeps_them_in_every_language() {
    let other = |_: &str| "other".to_string();
    assert_eq!(std_word(Some(&other), "us", "title", "Title"), "Title");
    assert_eq!(std_word(Some(&other), "iso", "title", "Title"), "other");
}

#[test]
fn pale_fills_and_hatch_arcs_keep_their_tone_in_dwg_and_a_logo_is_named() {
    use crate::dxf::Entity;
    let mut s = with_logo("iso", Some(logo_px(300, 100)));
    let sq = vec![[10.0, 10.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0]];
    s.marks = vec![
        (None, Mark::Fill { rings: vec![sq], gray: 240, rgb: Some([250, 240, 230]), layer: DETAIL }),
        (None, Mark::Arc { c: [15.0, 15.0], r: 3.0, a0: 0.0, a1: 90.0, weight: 0.13, rgb: None, layer: HATCH }),
    ];
    let (bytes, _, log) = super::to_dwg(&[("1", "Plan", &s)]).unwrap();
    assert!(log.iter().any(|l| l.starts_with("logo picture") && l.contains("not written")), "{log:?}");
    let doc = crate::dwg::read_bytes(&bytes).unwrap();
    let paper = doc.blocks.iter().find(|b| b.name.eq_ignore_ascii_case("*Paper_Space")).unwrap();
    let mut seen = (None, None);
    for e in &paper.entities {
        match e {
            Entity::Unknown(r) if r[0].value == "HATCH" => {
                seen.0 = r.iter().find(|p| p.code == 62).map(|p| p.value.clone());
            }
            Entity::Arc(a) => seen.1 = a.common.color,
            _ => {}
        }
    }
    assert_eq!(seen, (Some("255".into()), Some(HATCH_ACI)), "7 would print the pale fill black");
}

#[test]
fn a_dimension_style_sets_height_colour_and_figure_on_paper_in_pdf_and_in_dxf() {
    use ddc_model::{DimKind, DimRef, DimSpec};
    let (_, mut m) = plan_model();
    let lv = m.level_list().unwrap()[0].0;
    let dim = |m: &mut Model, y: f64| {
        m.add_dim(&DimSpec {
            level: lv,
            kind: DimKind::Linear,
            refs: vec![DimRef::Point((0.0, y)), DimRef::Point((4.2368, y))],
            dir: (1.0, 0.0),
            side: 1.0,
            offset: 0.5,
            tier: -1,
            auto: false,
        })
        .unwrap()
    };
    let styled = dim(&mut m, 0.0);
    dim(&mut m, 2.0);
    let red = [200, 16, 32];
    let s = ddc_model::DimStyle {
        name: "Site".into(),
        height_mm: 4.0,
        ends: ddc_model::DimEnds::Dot,
        units: ddc_model::DimUnits::M,
        round_mm: 10.0,
        color: Some(red),
        ..Default::default()
    };
    m.add_dim_style(&s, &[styled], &[]).unwrap();
    let v = m.plan_view(&PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] }).unwrap();
    let d = compose(&SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: "iso".into(),
        pens: None,
        fields: BTreeMap::new(),
        viewports: vec![Viewport { view: &v, scale: 50.0, rect: Some([20.0, 80.0, 300.0, 200.0]), title: String::new() }],
        units: LengthUnits::Metric,
        area_unit: None,
        logo: None,
        words: None,
    })
    .unwrap();
    let texts: Vec<(&str, f64, Option<[u8; 3]>)> = d
        .marks
        .iter()
        .filter_map(|(vp, k)| match k {
            Mark::Text { s, h, rgb, layer, .. } if vp.is_some() && *layer == DIMS => Some((s.as_str(), *h, *rgb)),
            _ => None,
        })
        .collect();
    let own = texts.iter().find(|t| t.2.is_some()).expect("the styled figure");
    assert_eq!((own.0.replace(',', "."), own.1, own.2), ("4.24".to_string(), 4.0, Some(red)));
    assert!(texts.iter().any(|t| t.0 == "4237" && t.2.is_none()), "{texts:?}");
    let dots = d.marks.iter().filter(|(_, k)| matches!(k, Mark::Fill { rgb: Some(c), layer, .. } if *c == red && *layer == DIMS)).count();
    assert_eq!(dots, 2);
    // the colour reaches both files
    let of = |t: &str| d.to_pdf_sheet().items.into_iter().filter(|i| matches!(i, pdf::Item::Text { string, rgb, .. } if *rgb == red && string.replace(',', ".") == t)).count();
    assert_eq!(of("4.24"), 1);
    let dxf = crate::dxf::write_string(&d.to_dxf());
    let packed = (200 << 16) | (16 << 8) | 32;
    assert!(dxf.lines().any(|l| l.trim() == packed.to_string()), "true colour in the DXF");
}

#[test]
fn the_outer_chains_of_a_view_are_drawn_in_the_style_the_view_names() {
    let (plain, mut m) = plan_model();
    let lv = m.level_list().unwrap()[0].0;
    let red = [200, 16, 32];
    let s = ddc_model::DimStyle {
        name: "Outer".into(),
        height_mm: 9.0,
        ends: ddc_model::DimEnds::Dot,
        units: ddc_model::DimUnits::M,
        round_mm: 10.0,
        color: Some(red),
        ..Default::default()
    };
    let id = m.add_dim_style(&s, &[], &[]).unwrap();
    m.edit_view_gfx(ddc_model::ViewKey::Plan(lv), |g| g.dim_style = Some(id)).unwrap();
    let v = m.plan_view(&PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] }).unwrap();
    let draw = |v: &PlanView| {
        compose(&SheetSpec {
            paper: "A1".into(),
            landscape: true,
            standard: "iso".into(),
            pens: None,
            fields: BTreeMap::new(),
            viewports: vec![Viewport { view: v, scale: 50.0, rect: Some([100.0, 100.0, 500.0, 400.0]), title: String::new() }],
            units: LengthUnits::Metric,
            area_unit: None,
            logo: None,
            words: None,
        })
        .unwrap()
    };
    let outer: Vec<(Side, u8, f64)> = v
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Dim { side, chain, value, .. } if *chain < ddc_model::INNER_CHAIN => Some((*side, *chain, *value)),
            _ => None,
        })
        .collect();
    assert!(outer.iter().any(|o| o.1 == 0) && outer.iter().any(|o| o.1 == 1), "{outer:?}");
    let d = draw(&v);
    let mut figures: Vec<(String, f64)> = d
        .marks
        .iter()
        .filter_map(|(_, k)| match k {
            Mark::Text { s, h, rgb: Some(c), layer, .. } if *c == red && *layer == DIMS => Some((s.replace(',', "."), *h)),
            _ => None,
        })
        .collect();
    let mut want: Vec<(String, f64)> = outer.iter().map(|o| (format!("{:.2}", (o.2 * 100.0).round() / 100.0), 9.0)).collect();
    figures.sort_by(|a, b| a.0.cmp(&b.0));
    want.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(figures, want, "every size in metres, 9 mm high");
    let dots = d.marks.iter().filter(|(_, k)| matches!(k, Mark::Fill { rgb: Some(c), layer, .. } if *c == red && *layer == DIMS)).count();
    assert_eq!(dots, 2 * outer.len());
    // the lines of the chains of the south side stand a row of their figures apart
    let mut rows: Vec<f64> = d
        .marks
        .iter()
        .filter_map(|(_, k)| match k {
            Mark::Line { pts, rgb: Some(c), layer, .. } if *c == red && *layer == DIMS && pts.len() == 2 && (pts[0][1] - pts[1][1]).abs() < 1e-6 => Some(pts[0][1]),
            _ => None,
        })
        .collect();
    rows.sort_by(f64::total_cmp);
    rows.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let row = 9.0 + s.text_gap_mm + 2.0;
    assert!(rows.windows(2).any(|w| (w[1] - w[0] - row).abs() < 1e-6), "{rows:?}, wanted {row} apart");
    // without the setting nothing of the sheet differs from before
    assert!(plain.dims.is_none());
    assert!(!draw(&plain).marks.iter().any(|(_, k)| matches!(k, Mark::Text { rgb: Some(_), layer, .. } if *layer == DIMS)));
}

#[test]
fn the_rows_of_chains_part_only_for_figures_that_need_it() {
    let dim = serde_json::json!({"first": 10.0, "step": 8.0});
    let s = |height_mm| ddc_model::DimStyle { height_mm, text_gap_mm: 1.0, ..Default::default() };
    assert_eq!(chain_rows(&dim, None), (10.0, 8.0));
    assert_eq!(chain_rows(&dim, Some(&s(2.5))), (10.0, 8.0));
    assert_eq!(chain_rows(&dim, Some(&s(6.0))), (10.0, 9.0));
    assert_eq!(chain_rows(&dim, Some(&s(12.0))), (15.0, 15.0));
}

#[test]
fn a_typed_caret_of_a_sheet_reaches_dwg_and_dxf() {
    const TYPED: &str = "a^ b ^M ^I ^J ^^";
    let mut s = a3_gost(&plan());
    for layer in [TAGS, DIMS] {
        s.marks.push((None, Mark::Text { pos: [30.0, 30.0], h: 3.5, rot: 0.0, s: TYPED.into(), rgb: None, layer }));
    }
    let dwg = crate::dwg::read_bytes(&super::to_dwg(&[("1", "Plan", &s)]).unwrap().0).unwrap();
    let dxf = crate::dxf::read_str(&crate::dxf::write_string(&s.to_dxf())).unwrap();
    for (kind, d) in [("dwg", dwg), ("dxf", dxf)] {
        let paper = d.blocks.iter().filter(|b| b.name.eq_ignore_ascii_case("*Paper_Space")).flat_map(|b| &b.entities);
        let got: Vec<String> = paper
            .filter_map(|e| match e {
                crate::dxf::Entity::Text(t) if t.text.contains('^') => Some(crate::dxf::text_plain(&t.text)),
                _ => None,
            })
            .collect();
        assert_eq!(got, [TYPED, TYPED], "{kind}");
    }
}

#[test]
fn a_dashed_line_of_a_later_sheet_stays_dashed_in_dwg() {
    let cover = a3_gost(&plan());
    let mut second = a3_gost(&plan());
    // 1.75 mm dashes with 0.75 mm gaps: a pattern the first sheet does not have
    for k in 0..4 {
        let x = 20.0 + 2.5 * k as f64;
        second.marks.push((
            None,
            Mark::Line { pts: vec![[x, 20.0], [x + 1.75, 20.0]], closed: false, weight: 0.25, rgb: None, layer: TAGS },
        ));
    }
    let name = "OCD_1p75_0p75";
    let (bytes, rep, _) = super::to_dwg(&[("1", "Cover", &cover), ("2", "Plan", &second)]).unwrap();
    assert!(!rep.approximated.contains_key("unknown linetype replaced by ByLayer"), "{:?}", rep.approximated);
    let doc = crate::dwg::read_bytes(&bytes).unwrap();
    let t = doc.ltypes.iter().find(|t| t.name == name).expect("the line type is in the file");
    assert!((t.pattern[0] - 1.75).abs() < 1e-6 && (t.pattern[1] + 0.75).abs() < 1e-6, "{:?}", t.pattern);
    let dashed = doc.blocks.iter().filter(|b| b.name.eq_ignore_ascii_case("*Paper_Space0")).flat_map(|b| &b.entities);
    let dashed = dashed.filter(|e| matches!(e, crate::dxf::Entity::Line(l) if l.common.linetype.as_deref() == Some(name)));
    assert_eq!(dashed.count(), 1);
}

#[test]
fn a_sheet_in_feet_goes_to_dwg_in_metres_and_says_so() {
    let s = sheet(&plan(), "iso", 48.0, BTreeMap::new(), LengthUnits::Imperial);
    let doc = crate::dwg::read_bytes(&super::to_dwg(&[("1", "Plan", &s)]).unwrap().0).unwrap();
    assert_eq!(doc.insunits(), 6);
    let xs = doc.entities.iter().filter_map(|e| match e {
        crate::dxf::Entity::LwPolyline(p) if p.common.layer == "Cut" => Some(p.vertices.iter().map(|v| v.x)),
        _ => None,
    });
    let (lo, hi) = xs.flatten().fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x), h.max(x)));
    // the walls are 6 m by their outer faces
    assert!(lo.abs() < 1e-9 && (hi - 6.0).abs() < 1e-9, "{lo} {hi}");
}

#[test]
fn a_dwg_goes_on_the_layers_of_the_office() {
    let s = a3_gost(&plan());
    let list = [("1", "Plan", &s)];
    let plain = super::to_dwg(&list).unwrap().0;
    let mut t = LayerTable::default();
    assert_eq!(super::to_dwg_on(&list, Some(&t)).unwrap().0, plain, "the program's own table changes nothing");
    t.rows[CUT] = LayerRow { name: "Office-Walls".into(), color: 1, weight: 0.7 };
    t.rows[HATCH] = LayerRow { name: "Office-Fill".into(), color: 3, weight: 0.0 };
    t.rows[DIMS].name = "Office-Text".into();
    t.rows[TAGS].name = "Office-Text".into();
    assert_eq!(LayerTable::from_text(&t.to_text()).unwrap(), t);
    let doc = crate::dwg::read_bytes(&super::to_dwg_on(&list, Some(&t)).unwrap().0).unwrap();
    let layer = |n: &str| doc.layers.iter().filter(|l| l.name == n).collect::<Vec<_>>();
    assert!(layer("Cut").is_empty() && layer("Dims").is_empty());
    let walls = layer("Office-Walls");
    assert_eq!((walls.len(), walls[0].color), (1, 1));
    assert!(walls[0].extra.iter().any(|p| p.code == 370 && p.value.trim() == "70"), "{:?}", walls[0].extra);
    assert_eq!((layer("Office-Fill")[0].color, layer("Office-Text").len()), (3, 1));
    let of = |n: &str| -> Vec<crate::dxf::Common> {
        let all = doc.blocks.iter().flat_map(|b| &b.entities);
        all.filter_map(|e| match e {
            crate::dxf::Entity::Line(x) => Some(x.common.clone()),
            crate::dxf::Entity::LwPolyline(x) => Some(x.common.clone()),
            _ => None,
        })
        .filter(|c| c.layer == n)
        .collect()
    };
    let (cut, fill) = (of("Office-Walls"), of("Office-Fill"));
    assert!(!cut.is_empty() && !fill.is_empty());
    assert!(cut.iter().all(|c| c.lineweight.is_none_or(|w| w == -1)), "the layer's weight rules: {:?}", cut[0]);
    assert!(fill.iter().all(|c| c.color.is_none_or(|i| i == 256)), "the layer's colour rules: {:?}", fill[0]);
}

#[test]
fn a_layer_table_lives_in_the_project_and_refuses_faults() {
    let mut m = Model::open(":memory:").unwrap();
    let mut t = LayerTable::default();
    save_dwg_layers(&mut m, &t).unwrap();
    assert_eq!(dwg_layers(&m).unwrap(), None);
    t.rows[CUT].name = "W".into();
    save_dwg_layers(&mut m, &t).unwrap();
    assert_eq!(dwg_layers(&m).unwrap().as_ref(), Some(&t));
    let mut bad = t.clone();
    bad.rows[TAGS] = LayerRow { name: "w".into(), color: 5, weight: 0.0 };
    assert_eq!(bad.issues(), [LayerIssue::Same(TAGS, CUT)]);
    bad.rows[TAGS].name = "a|b".into();
    assert!(save_dwg_layers(&mut m, &bad).is_err());
    assert_eq!(dwg_layers(&m).unwrap().as_ref(), Some(&t));
    m.undo().unwrap();
    assert_eq!(dwg_layers(&m).unwrap(), None);
    for text in ["{}", "[", r#"{"format":"ocd.dwg_layers","version":3,"rows":[]}"#, r#"{"format":"ocd.dwg_layers","version":1,"rows":[{"part":"x","name":"y"}]}"#, r#"{"format":"ocd.dwg_layers","version":2,"rows":[],"categories":[{"category":"door","part":"cut","name":"y"}]}"#] {
        assert!(LayerTable::from_text(text).is_err(), "{text}");
    }
}

#[test]
fn a_layer_colour_reaches_grey_fills_and_spares_coloured_ones() {
    let ring = vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]];
    let fill = |rgb| super::solid_hatch(&ring, rgb, LAYERS[HATCH], &|p| p);
    let mut doc = a3_gost(&plan()).to_dxf();
    doc.entities = vec![fill([128; 3]), fill([200, 30, 30])];
    let mut t = LayerTable::default();
    t.rows[HATCH].color = 3;
    t.apply(&mut doc);
    let own = |e: &crate::dxf::Entity| matches!(e, crate::dxf::Entity::Unknown(r) if r.iter().any(|p| p.code == 420));
    assert_eq!(doc.entities.iter().map(own).collect::<Vec<_>>(), [false, true]);
}

#[test]
fn an_unreadable_layer_table_does_not_stop_the_dwg() {
    let mut m = plan_model().1;
    let id = m.add_sheet(&ddc_model::SheetDef::new("1", "Plan")).unwrap();
    let sheets = vec![(id, m.sheet(id).unwrap())];
    let plain = model_to_dwg(&m, sheets.clone()).unwrap();
    let newer = LayerTable::default().to_text().replace("\"version\": 1", "\"version\": 9");
    m.set_prop("dwg_layers", 0, "table", Some((rusqlite::types::Value::Text(newer), ""))).unwrap();
    assert_eq!(dwg_layers(&m), Err(LayerFileError::Version("9".into())));
    let f = model_to_dwg(&m, sheets).unwrap();
    assert_eq!(f.bytes, plain.bytes, "the program's own layers");
    assert!(f.notes[0].contains("DWG layers") && f.notes[0].contains("Save"), "{:?}", f.notes);
    // the way out the note names
    save_dwg_layers(&mut m, &LayerTable::default()).unwrap();
    assert_eq!(dwg_layers(&m), Ok(None));
}

/// An inner size whose line stands off the wall is led back to the points it measures.
#[test]
fn an_inner_size_off_its_wall_has_lines_to_what_it_measures() {
    let (mut v, _) = plan_model();
    v.prims.retain(|p| !matches!(p, ViewPrim::Dim { .. } | ViewPrim::Tag { .. } | ViewPrim::RoomTag { .. }));
    v.prims.push(ViewPrim::Dim { side: ddc_model::Side::North, chain: ddc_model::INNER_CHAIN, a: (2.0, 0.2), b: (4.0, 0.2), value: 2.0 });
    let s = a3_gost(&v);
    let open: Vec<&Vec<[f64; 2]>> = s
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Line { pts, closed: false, layer: DIMS, .. } if (pts[0][0] - pts[1][0]).abs() < 1e-6 => Some(pts),
            _ => None,
        })
        .collect();
    assert_eq!(open.len(), 2, "{open:?}");
    assert!(((open[0][0][0] - open[1][0][0]).abs() - 40.0).abs() < 1e-6, "{open:?}");
}

/// The frame around an enlarged part stops at a room number it runs through.
#[test]
fn the_frame_of_a_callout_stops_at_a_text() {
    let v = plan();
    let mut s = a3_gost(&v);
    let (p, h) = s
        .marks
        .iter()
        .find_map(|(_, m)| match m {
            Mark::Text { pos, h, s, layer: TAGS, .. } if s == "101" => Some((*pos, *h)),
            _ => None,
        })
        .unwrap();
    let (sc, mc, k) = s.transforms[0];
    let y = mc[1] + (p[1] + h * 0.4 - sc[1]) * k;
    let view = ddc_model::ViewRef::Plan { level: 1, cut: 1.2 };
    let on = ddc_model::ViewportDef { sheet: 1, view, scale: 50.0, center: (0.0, 0.0), crop: None, title: String::new() };
    let part = Callout { view, crop: [0.5, y, 5.5, 3.5], detail: "1".into(), sheet: 2, viewport: 7, sheet_number: "A-2".into() };
    let from = s.marks.len();
    dset_callout::draw(&mut s, 0, 1, &on, &[1], &[part], [0.0, 0.0, 420.0, 297.0]);
    let at = p[1] + h * 0.4;
    let over = s.marks[from..].iter().any(|(_, m)| match m {
        Mark::Line { pts, closed: false, .. } => pts.windows(2).any(|w| (w[0][1] - at).abs() < 1e-6 && (w[1][1] - at).abs() < 1e-6 && w[0][0].min(w[1][0]) < p[0] + 3.0 && w[0][0].max(w[1][0]) > p[0] + 0.5),
        _ => false,
    });
    assert!(!over && s.marks.len() > from + 10);
}

/// Texts at all eight places next to the corners of a frame: its bubble goes further off.
#[test]
fn the_bubble_of_a_callout_goes_to_a_free_place() {
    let mut s = a3_gost(&plan());
    s.marks.clear();
    let (sc, mc, k) = s.transforms[0];
    let at = |p: [f64; 2]| [mc[0] + (p[0] - sc[0]) * k, mc[1] + (p[1] - sc[1]) * k];
    let (a, b) = ([150.0, 130.0], [250.0, 180.0]);
    for x in [a[0] - 6.0, a[0] + 4.0, b[0] - 6.0, b[0] + 4.0] {
        for y in [a[1] - 6.0, a[1] + 4.0, b[1] - 6.0, b[1] + 4.0] {
            s.marks.push((Some(0), Mark::Text { pos: [x, y], h: 2.5, rot: 0.0, s: "1".into(), rgb: None, layer: TAGS }));
        }
    }
    let texts: Vec<[f64; 4]> = s.marks.iter().map(|(_, m)| dset::mark_box(m)).collect();
    let view = ddc_model::ViewRef::Plan { level: 1, cut: 1.2 };
    let on = ddc_model::ViewportDef { sheet: 1, view, scale: 50.0, center: (0.0, 0.0), crop: None, title: String::new() };
    let (p, q) = (at(a), at(b));
    let part = Callout { view, crop: [p[0], p[1], q[0], q[1]], detail: "1".into(), sheet: 2, viewport: 7, sheet_number: "A-2".into() };
    dset_callout::draw(&mut s, 0, 1, &on, &[1], &[part], [0.0, 0.0, 420.0, 297.0]);
    let r = s.links.last().unwrap().rect;
    assert!(texts.iter().all(|t| t[2] <= r[0] || r[0] + r[2] <= t[0] || t[3] <= r[1] || r[1] + r[3] <= t[1]), "{r:?}");
}

/// A partition of 100 mm cut by a plan and by a section, with an edge seen behind it: on the sheet
/// and in its PDF the wall is drawn at the full cut weight, the edge lighter.
#[test]
fn a_thin_wall_is_cut_heavier_than_an_edge_at_every_scale() {
    let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 0.1), (0.0, 0.1)];
    let plan = ViewPrim::Cut { wall: 1, layer: 0, material: "Gypsum".into(), ring: ring.clone() };
    let section = ViewPrim::SectionCut { table: "wall", element: 1, material: "Gypsum".into(), rings: ring, holes: vec![] };
    let seen = ViewPrim::Edge { table: "slab", element: 2, class: LineClass::Projection, a: (0.0, 2.0), b: (6.0, 2.0) };
    for prim in [plan, section] {
        let mut v = self::plan();
        v.prims = vec![prim, seen.clone()];
        for scale in [50.0, 100.0, 200.0] {
            let s = compose(&SheetSpec {
                paper: "A3".into(),
                landscape: true,
                standard: "iso".into(),
                pens: None,
                fields: Default::default(),
                viewports: vec![Viewport { view: &v, scale, rect: None, title: String::new() }],
                units: LengthUnits::Metric,
                area_unit: None,
                logo: None,
                words: None,
            })
            .unwrap();
            let on = |want: usize| -> Vec<f64> {
                let lines = s.marks.iter().filter_map(|(_, m)| if let Mark::Line { weight, layer, .. } = m { (*layer == want).then_some(*weight) } else { None });
                lines.collect()
            };
            let wt = weights("iso", scale).unwrap();
            let (cut, edge) = (on(CUT), on(PROJ));
            assert!(!cut.is_empty() && cut.iter().all(|w| *w == wt.cut), "1:{scale}: {cut:?}");
            assert!(!edge.is_empty() && edge.iter().all(|w| *w < wt.cut), "1:{scale}: {edge:?}");
            let pdf = crate::pdf::import::PdfFile::parse(&s.to_pdf().unwrap()).unwrap();
            let shapes = pdf.page(0).unwrap().shapes;
            assert!(shapes.iter().any(|x| x.stroke && (x.width_mm - wt.cut).abs() < 1e-3), "1:{scale}: PDF without the cut weight");
        }
    }
}

fn plan_at(view: &PlanView, scale: f64) -> SheetDrawing {
    compose(&SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: "gost".into(),
        pens: None,
        fields: gost_fields(),
        viewports: vec![Viewport { view, scale, rect: None, title: String::new() }],
        units: LengthUnits::Metric,
        area_unit: None,
        logo: None,
        words: None,
    })
    .unwrap()
}

/// At a site scale a plan has no inner sizes and a room is told by its number alone.
#[test]
fn a_plan_at_a_site_scale_keeps_its_words_short() {
    let (mut v, _) = plan_model();
    v.prims.push(ViewPrim::Dim { side: ddc_model::Side::North, chain: ddc_model::INNER_CHAIN, a: (0.5, 0.2), b: (5.5, 0.2), value: 5.0 });
    let said = |s: &SheetDrawing, what: &str| s.marks.iter().any(|(v, m)| v.is_some() && matches!(m, Mark::Text { s, .. } if s == what));
    let near = plan_at(&v, 100.0);
    assert!(said(&near, "5000") && said(&near, ru("office_word")));
    let far = plan_at(&v, 500.0);
    assert!(!said(&far, "5000") && !said(&far, ru("office_word")) && said(&far, "101"));
}

/// A room name over a stair moves to the free floor.
#[test]
fn a_room_name_of_a_plan_stands_off_the_stair() {
    let (mut v, _) = plan_model();
    for i in 0..6 {
        let x = 2.6 + 0.16 * f64::from(i);
        v.prims.push(ViewPrim::Edge { table: "stair", element: 1, class: LineClass::Projection, a: (x, 0.8), b: (x, 3.2) });
    }
    let s = plan_at(&v, 50.0);
    let at = s
        .marks
        .iter()
        .find_map(|(_, m)| match m {
            Mark::Text { pos, s, .. } if s == "101" => Some(*pos),
            _ => None,
        })
        .unwrap();
    let (sc, mc, k) = s.transforms[0];
    let x = mc[0] + (at[0] - sc[0]) * k;
    assert!(!(2.6..=3.4).contains(&x), "{x}");
}

#[test]
fn a_room_name_of_a_plan_stands_off_a_duct_along_the_room() {
    let (mut v, _) = plan_model();
    for y in [1.9, 2.1] {
        v.prims.push(ViewPrim::Edge { table: "mep_run", element: 1, class: LineClass::Projection, a: (0.5, y), b: (5.5, y) });
    }
    let s = plan_at(&v, 50.0);
    let at = s
        .marks
        .iter()
        .find_map(|(_, m)| match m {
            Mark::Text { pos, s, .. } if s == "101" => Some(*pos),
            _ => None,
        })
        .unwrap();
    let (sc, mc, k) = s.transforms[0];
    let y = mc[1] + (at[1] - sc[1]) * k;
    assert!(!(1.9..=2.1).contains(&y), "{y}");
}

#[test]
fn a_room_name_of_a_plan_that_starts_near_a_wall_stands_clear_of_it() {
    let (mut v, _) = plan_model();
    for p in &mut v.prims {
        if let ViewPrim::RoomTag { pos, .. } = p {
            *pos = (0.3, 2.0);
        }
    }
    let s = plan_at(&v, 50.0);
    let left = s
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Text { pos, layer: TAGS, .. } => Some(pos[0]),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    let (sc, mc, k) = s.transforms[0];
    let x = mc[0] + (left - sc[0]) * k;
    assert!(x > 0.1, "{x}");
}

/// The plan of `plan_model` with its room tag at `pos` in a room outlined by `ring`.
fn named_in(pos: (f64, f64), ring: [(f64, f64); 4]) -> SheetDrawing {
    let (mut v, _) = plan_model();
    for p in &mut v.prims {
        if let ViewPrim::RoomTag { pos: at, .. } = p {
            *at = pos;
        }
    }
    let spec = SheetSpec {
        paper: "A3".into(),
        landscape: true,
        standard: "gost".into(),
        pens: None,
        fields: gost_fields(),
        viewports: vec![Viewport { view: &v, scale: 50.0, rect: None, title: String::new() }],
        units: LengthUnits::Metric,
        area_unit: None,
        logo: None,
        words: None,
    };
    compose_styled(&spec, &[Some(ViewStyle::of_rooms(vec![ring.to_vec()]))]).unwrap()
}

/// A separator line closes the room at x = 3 with no wall there: the name stays on its side.
#[test]
fn a_room_name_stays_inside_the_outline_of_its_room() {
    let s = named_in((2.8, 2.0), [(0.1, 0.1), (3.0, 0.1), (3.0, 3.9), (0.1, 3.9)]);
    let (sc, mc, k) = s.transforms[0];
    let words: Vec<f64> = s
        .marks
        .iter()
        .filter_map(|(v, m)| match m {
            Mark::Text { pos, h, s, layer: TAGS, .. } if v.is_some() => Some(mc[0] + (pos[0] + text_width(s, *h) - sc[0]) * k),
            _ => None,
        })
        .collect();
    assert!(!words.is_empty() && words.iter().all(|x| *x <= 3.0), "{words:?}");
}

/// A room narrower than its number has it outside, tied to the room by a leader.
#[test]
fn a_room_too_small_for_its_name_has_a_leader() {
    let s = named_in((2.95, 2.0), [(2.9, 1.9), (3.0, 1.9), (3.0, 2.1), (2.9, 2.1)]);
    let (sc, mc, k) = s.transforms[0];
    let at = [sc[0] + (2.95 - mc[0]) / k, sc[1] + (2.0 - mc[1]) / k];
    let tied = |m: &Mark| matches!(m, Mark::Line { pts, layer: TAGS, .. } if pts.len() == 2 && (pts[0][0] - at[0]).hypot(pts[0][1] - at[1]) < 1e-6);
    assert!(s.marks.iter().any(|(_, m)| tied(m)), "no leader");
}

/// A tag placed by hand is printed where it was put, and a tag drawn before it makes room.
#[test]
fn a_tag_keeps_off_the_tag_placed_by_hand_that_is_drawn_after_it() {
    let (mut v, _) = plan_model();
    v.prims.retain(|p| !matches!(p, ViewPrim::Dim { .. }));
    let head = (1.45, 0.9);
    for (id, mark, hand) in [(4, "D4", false), (5, "D5", true)] {
        let spec = ddc_model::TagSpec { level: 1, host: ddc_model::TagHost::Opening(id), offset: (0.0, 0.8), leader: false };
        let text = ddc_model::TagText { mark: mark.into(), ..Default::default() };
        let tag = ddc_model::Tag { id, spec, cat: TagCat::Door, anchor: (1.45, 0.1), head, text, hand, elbow: None, orient: Default::default(), angle: 0.0 };
        v.prims.push(ViewPrim::Tag { tag });
    }
    let s = plan_at(&v, 50.0);
    let frames: Vec<[f64; 4]> = s
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Line { pts, closed: true, layer: TAGS, .. } if pts.len() == 4 => {
                Some(pts.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
                    [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])]
                }))
            }
            _ => None,
        })
        .collect();
    let [a, b] = frames[..] else { panic!("{frames:?}") };
    let (sc, mc, k) = s.transforms[0];
    let at = [sc[0] + (head.0 - mc[0]) / k, sc[1] + (head.1 - mc[1]) / k];
    assert!(((b[0] + b[2]) / 2.0 - at[0]).abs() < 1e-6 && ((b[1] + b[3]) / 2.0 - at[1]).abs() < 1e-6, "moved from {at:?} to {b:?}");
    assert!(a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1], "{a:?} over {b:?}");
}


/// Row of a category in `LayerTable::cats`.
fn cat_row(cat: &str, cut: bool) -> usize {
    (0..).map_while(super::layer_cat).position(|c| c == (cat, cut)).unwrap()
}

/// The room of [`plan_model`] on a sheet at 1:50.
fn house_on_a_sheet() -> (Model, Vec<(i64, ddc_model::SheetDef)>) {
    let mut m = plan_model().1;
    let level = m.level_list().unwrap()[0].0;
    let id = m.add_sheet(&ddc_model::SheetDef::new("1", "Plan")).unwrap();
    let view = ddc_model::ViewRef::Plan { level, cut: ddc_model::DEFAULT_CUT };
    m.add_viewport(&ddc_model::ViewportDef { sheet: id, view, scale: 50.0, center: (170.0, 170.0), crop: None, title: String::new() }).unwrap();
    let sheets = vec![(id, m.sheet(id).unwrap())];
    (m, sheets)
}

/// Layers of the lines, polylines and arcs of a DWG, with how many are on each.
fn used_layers(bytes: &[u8]) -> BTreeMap<String, usize> {
    let doc = crate::dwg::read_bytes(bytes).unwrap();
    let mut out = BTreeMap::new();
    for e in doc.blocks.iter().flat_map(|b| &b.entities) {
        let layer = match e {
            crate::dxf::Entity::Line(x) => &x.common.layer,
            crate::dxf::Entity::LwPolyline(x) => &x.common.layer,
            crate::dxf::Entity::Arc(x) => &x.common.layer,
            _ => continue,
        };
        *out.entry(layer.clone()).or_insert(0) += 1;
    }
    out
}

/// 3.06 m in 17 risers of 0.18 leave no room for a tread of 0.3, and the ramp has its top under its
/// base: two outlines of four sides and a cross, twelve dashed lines, on a layer of their own.
#[test]
fn what_cannot_be_built_is_a_dashed_cross_on_its_own_layer_of_a_sheet_and_its_files() {
    let mut m = Model::open(":memory:").unwrap();
    let [a, b, c] = [("L1", 0.0), ("L2", 2.9), ("L3", 0.5)].map(|l| m.add_level(l.0, l.1).unwrap());
    let s = ddc_model::StairSpec { tread: Some(0.3), ..ddc_model::StairSpec::straight(a, b, (0.0, 0.0), 0.0) };
    m.add_stair(&s).unwrap();
    m.add_ramp(&ddc_model::RampSpec::new(a, Some(c), vec![(0.0, 5.0), (6.0, 5.0)])).unwrap();
    let id = m.add_sheet(&ddc_model::SheetDef::new("1", "Plan")).unwrap();
    let view = ddc_model::ViewRef::Plan { level: a, cut: ddc_model::DEFAULT_CUT };
    m.add_viewport(&ddc_model::ViewportDef { sheet: id, view, scale: 50.0, center: (170.0, 170.0), crop: None, title: String::new() }).unwrap();
    let draw = |m: &Model| {
        let text = |k: &str| k.to_string();
        let ctx = Ctx { units: Default::default(), schedules: &|_| None, index: None, paper: None, text: &text, refs: None };
        print_composed(m, id, &ctx).unwrap().drawing
    };
    let on = |d: &SheetDrawing, l: usize| d.marks.iter().filter(|(_, k)| matches!(k, Mark::Line { layer, .. } if *layer == l)).count();
    let built = draw(&m);
    assert!(on(&built, UNBUILT) == 0 && on(&built, PROJ) > 0);
    // the files list the layer only where something is on it, on a later sheet as well
    let pdf_has = |d: &SheetDrawing| d.to_pdf_sheet().layers.iter().any(|l| l.name == "Unbuilt");
    let dwg_has = |s: &[(&str, &str, &SheetDrawing)]| {
        let (bytes, ..) = to_dwg_on(s, None).unwrap();
        crate::dwg::read_bytes(&bytes).unwrap().layers.iter().any(|l| l.name == "Unbuilt")
    };
    assert!(!pdf_has(&built) && !dwg_has(&[("1", "Plan", &built)]));
    assert_eq!(built.to_pdf_sheet().layers.len(), LAYERS.len() - 1);
    m.update_level(b, "L2", 3.06).unwrap();
    m.update_level(c, "L3", -1.0).unwrap();
    let d = draw(&m);
    assert!(pdf_has(&d) && dwg_has(&[("1", "Plan", &d)]));
    assert!(dwg_has(&[("1", "Plan", &built), ("2", "Plan", &d)]));
    assert_eq!((on(&d, PROJ), on(&d, BEYOND)), (0, 0), "nothing of them is drawn as built");
    let runs = super::draw_std::dash_runs(&d.marks);
    let own = |r: &&DashRun| matches!(d.marks[r.start].1, Mark::Line { layer: UNBUILT, .. });
    let ends = |r: &DashRun| match (&d.marks[r.start].1, &d.marks[r.end - 1].1) {
        (Mark::Line { pts: a, .. }, Mark::Line { pts: b, .. }) => (a.first().copied(), b.last().copied()),
        _ => (None, None),
    };
    assert_eq!(runs.iter().filter(own).count(), 12, "{:?}", runs.iter().filter(own).map(ends).collect::<Vec<_>>());
    let back = crate::dxf::read_str(&crate::dxf::write_string(&d.to_dxf())).unwrap();
    let dashed = |v: &mut dyn Iterator<Item = &crate::dxf::Entity>| {
        v.filter(|e| {
            let k = match e {
                crate::dxf::Entity::Line(x) => &x.common,
                crate::dxf::Entity::LwPolyline(x) => &x.common,
                _ => return false,
            };
            k.layer == "Unbuilt" && k.linetype.as_ref().is_some_and(|t| t.starts_with("OCD_"))
        })
        .count()
    };
    // the file of one sheet holds its view twice, on the paper and in model space
    let paper = back.blocks.iter().filter(|b| b.name.eq_ignore_ascii_case("*Paper_Space")).flat_map(|b| &b.entities);
    assert_eq!((dashed(&mut back.entities.iter()), dashed(&mut { paper })), (12, 12));
    let sheets = vec![(id, m.sheet(id).unwrap())];
    let dwg = used_layers(&model_to_dwg(&m, sheets).unwrap().bytes);
    assert!(dwg.contains_key("Unbuilt") && !dwg.contains_key("Projection"), "{dwg:?}");
    // a table written without this part, as before, still loads
    let t = LayerTable::default();
    assert!(!t.to_text().contains("Unbuilt") && LayerTable::from_text(&t.to_text()).unwrap() == t);
    // changed, it is kept beside the rows an earlier version reads
    let mut t = t;
    t.rows[UNBUILT].color = 1;
    let v: serde_json::Value = serde_json::from_str(&t.to_text()).unwrap();
    let rows = v["rows"].as_array().unwrap();
    assert!(rows.len() == UNBUILT && rows.iter().all(|r| r["part"] != "Unbuilt"), "{v}");
    assert_eq!(LayerTable::from_text(&t.to_text()).unwrap(), t);
}

#[test]
fn a_category_goes_on_its_own_dwg_layer_cut_and_in_view_apart() {
    let (mut m, sheets) = house_on_a_sheet();
    let plain = model_to_dwg(&m, sheets.clone()).unwrap();
    let before = used_layers(&plain.bytes);
    let mut t = LayerTable::default();
    t.cats[cat_row("wall", true)] = LayerRow { name: "Shell".into(), color: 1, weight: 0.7 };
    t.cats[cat_row("door", false)] = LayerRow { name: "Leaves".into(), color: 3, weight: 0.0 };
    save_dwg_layers(&mut m, &t).unwrap();
    let sorted = model_to_dwg(&m, sheets.clone()).unwrap();
    let after = used_layers(&sorted.bytes);
    assert_eq!(after.get("Shell"), before.get("Cut"), "{before:?} {after:?}");
    assert!(after["Shell"] > 0 && !after.contains_key("Cut"));
    // windows have no layer of their own and stay with the drawing part
    assert!(after["Leaves"] > 0 && after["Openings"] > 0);
    assert_eq!(after["Leaves"] + after["Openings"], before["Openings"]);
    assert!(after.keys().all(|k| !k.contains('@')), "{after:?}");
    let doc = crate::dwg::read_bytes(&sorted.bytes).unwrap();
    let shell = doc.layers.iter().find(|l| l.name == "Shell").unwrap();
    assert_eq!(shell.color, 1);
    assert!(shell.extra.iter().any(|p| p.code == 370 && p.value.trim() == "70"), "{:?}", shell.extra);
    // without the table the file is the one from before
    m.undo().unwrap();
    assert_eq!(model_to_dwg(&m, sheets).unwrap().bytes, plain.bytes);
}

#[test]
fn categories_change_neither_the_drawing_nor_a_print() {
    let (m, sheets) = house_on_a_sheet();
    let draw = || {
        let text = |k: &str| k.to_string();
        let ctx = Ctx { units: Default::default(), schedules: &|_| None, index: None, paper: None, text: &text, refs: None };
        print_composed(&m, sheets[0].0, &ctx).unwrap().drawing
    };
    let plain = draw();
    let mut sorted = super::dwg_layers::by_category(true, draw);
    assert_ne!(sorted.marks, plain.marks);
    for (_, k) in &mut sorted.marks {
        let (Mark::Line { layer, .. } | Mark::Text { layer, .. } | Mark::Arc { layer, .. } | Mark::Fill { layer, .. }) = k;
        *layer = super::dwg_layers::part_of(*layer);
    }
    assert_eq!(sorted.marks, plain.marks, "the same marks in the same order");
    assert_eq!(draw().marks, plain.marks, "sorting ends with its call");
}

#[test]
fn ready_layer_tables_are_sound_and_travel_as_files() {
    for (k, _) in LAYER_CATS {
        assert!(ddc_model::GFX_CATEGORIES.iter().any(|c| c.0 == k), "{k}");
    }
    let rows = (0..).map_while(super::layer_cat).count();
    assert_eq!(LayerTable::default().cats.len(), rows);
    for t in [LayerTable::by_category(), LayerTable::by_weight()] {
        assert!(t.issues().is_empty(), "{:?}", t.issues());
        assert_eq!((t.rows.len(), t.cats.len()), (LAYERS.len(), rows));
        assert_eq!(LayerTable::from_text(&t.to_text()).unwrap(), t);
    }
    assert!(LayerTable::by_category().to_text().contains("\"version\": 2"));
    assert!(LayerTable::by_weight().to_text().contains("\"version\": 1"), "older programs read it");
    // a colour without a layer, and one layer with two colours
    let mut t = LayerTable::default();
    let (wall, slab) = (cat_row("wall", true), cat_row("slab", true));
    t.cats[wall].color = 5;
    assert_eq!(t.issues(), [LayerIssue::Name(LAYERS.len() + wall)]);
    t.cats[wall].name = "cut".into();
    assert_eq!(t.issues(), [LayerIssue::Same(LAYERS.len() + wall, CUT)]);
    t.cats[wall].name = "Solid".into();
    t.cats[slab] = LayerRow { name: "SOLID".into(), color: 6, weight: 0.0 };
    assert_eq!(t.issues(), [LayerIssue::Same(LAYERS.len() + slab, LAYERS.len() + wall)]);
}

#[test]
fn the_dwg_export_names_the_links_it_leaves_out() {
    let (mut m, sheets) = house_on_a_sheet();
    assert!(!model_to_dwg(&m, sheets.clone()).unwrap().notes.iter().any(|n| n.contains("Linked")));
    m.add_link("dir/Frame.ifc", "", Default::default()).unwrap();
    let hidden = m.add_link("dir/Pipes.ifc", "", Default::default()).unwrap();
    m.update_link(hidden, Default::default(), false).unwrap();
    let notes = model_to_dwg(&m, sheets).unwrap().notes;
    assert!(notes[0].contains("Linked") && notes[0].contains("Frame") && !notes[0].contains("Pipes"), "{notes:?}");
}

#[test]
fn a_line_type_or_style_of_another_sheet_is_added_once_whatever_its_case() {
    let line = |n: &str| dxf::LineType { name: n.into(), description: String::new(), flags: 0, pattern_length: 0.0, pattern: vec![], extra: vec![] };
    let style = |n: &str| dxf::TextStyle {
        name: n.into(),
        flags: 0,
        height: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        font: String::new(),
        big_font: String::new(),
        extra: vec![],
    };
    let mut doc = dxf::DxfDocument { ltypes: vec![line("Dashed")], styles: vec![style("Notes")], ..Default::default() };
    take_missing(&mut doc, vec![line("DASHED"), line("Dot")], vec![style("NOTES"), style("Title")]);
    assert_eq!(doc.ltypes.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Dashed", "Dot"]);
    assert_eq!(doc.styles.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Notes", "Title"]);
}
