// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tests of the toolbar styles Lines and Solid (`assets/icons_r`, `tools/icons/import_r.py`).
use super::*;

fn svg_count(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| {
            if p.is_dir() {
                svg_count(&p)
            } else {
                usize::from(p.extension().is_some_and(|x| x == "svg"))
            }
        })
        .sum()
}

#[test]
fn two_styles_are_offered_and_lines_is_the_default() {
    let ids: Vec<&str> = styles().iter().map(|s| s.id).collect();
    assert_eq!(ids, ["lines", "solid", "classic"]);
    assert_eq!(DEFAULT_STYLE, "lines");
    let lines = set("lines").unwrap().style();
    assert_eq!((lines.base, lines.active), (Direction::Lines, Direction::LinesActive));
    let solid = set("solid").unwrap().style();
    assert_eq!((solid.base, solid.active, solid.large), (Direction::Solid, Direction::Solid, Direction::Solid));
    // the older sets stay as they were and are not mixed into the styles
    assert_eq!(sets().len(), 6);
    assert_eq!(all_sets().len(), 12);
}

#[test]
fn style_pack_is_embedded_whole_and_complete() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/icons_r");
    assert_eq!(
        crate::fragments::ICONS_R.len(),
        svg_count(std::path::Path::new(dir)),
        "every svg under assets/icons_r is embedded"
    );
    assert!(r_names().len() >= 130, "{}", r_names().len());
    assert_eq!(crate::fragments::ICONS_R.len(), r_names().len() * 14);
    let mut missing = Vec::new();
    for n in r_names() {
        for m in [16, 20, 24, 32] {
            for d in [Direction::Lines, Direction::LinesActive] {
                if svg_themed(d, m, n, false).is_none() {
                    missing.push(format!("{}/{m}/{n}", d.dir()));
                }
            }
        }
        for m in MASTERS_SOLID {
            for dark in [false, true] {
                if svg_themed(Direction::Solid, m, n, dark).is_none() {
                    missing.push(format!("solid dark={dark}/{m}/{n}"));
                }
            }
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn solid_masters_are_16_24_32() {
    for (px, m) in [(12, 16), (16, 16), (19, 16), (20, 24), (24, 24), (27, 24), (28, 32), (32, 32), (48, 32)] {
        assert_eq!(master_for_dir(Direction::Solid, px), m, "{px}");
    }
    assert_eq!(master_for_dir(Direction::Lines, 20), 20);
    assert_eq!(master_for_dir(Direction::LinesActive, 40), 24);
}

/// A solid icon is drawn with its gradients: coverage, several distinct opaque colours and a
/// real spread of tones (a flat fill per face would give a handful of colours).
#[test]
fn a_solid_icon_rasterizes_with_gradients() {
    for dark in [false, true] {
        let img = rasterize_as(Direction::Solid, "wall", 32, Layer::Colour(dark)).unwrap();
        let opaque: Vec<Color32> = img.pixels.iter().copied().filter(|p| p.a() == 255).collect();
        assert!(opaque.len() > 200, "dark={dark}: opaque pixels {}", opaque.len());
        let mut colours: Vec<[u8; 3]> = opaque.iter().map(|p| [p.r(), p.g(), p.b()]).collect();
        colours.sort_unstable();
        colours.dedup();
        assert!(colours.len() > 10, "dark={dark}: distinct colours {}", colours.len());
        let mean = opaque.iter().map(|p| f32::from(p.r())).sum::<f32>() / opaque.len() as f32;
        let var = opaque.iter().map(|p| (f32::from(p.r()) - mean).powi(2)).sum::<f32>() / opaque.len() as f32;
        assert!(var > 50.0, "dark={dark}: colour variance {var}");
    }
    // the dark file is a different drawing
    let a = rasterize_as(Direction::Solid, "wall", 24, Layer::Colour(false)).unwrap();
    let b = rasterize_as(Direction::Solid, "wall", 24, Layer::Colour(true)).unwrap();
    assert_ne!(a.pixels, b.pixels);
}

#[test]
fn every_solid_and_lines_icon_draws_in_both_themes() {
    let mut bad = Vec::new();
    for n in r_names() {
        for px in [16, 24, 32] {
            for layer in [Layer::Colour(false), Layer::Colour(true), Layer::Gray(false)] {
                match rasterize_as(Direction::Solid, n, px, layer) {
                    Ok(i) if i.pixels.iter().any(|p| p.a() > 0) => {}
                    _ => bad.push(format!("solid {n}@{px} {layer:?}")),
                }
            }
        }
        for px in [16, 20, 24, 32] {
            for d in [Direction::Lines, Direction::LinesActive] {
                match rasterize_as(d, n, px, Layer::All) {
                    Ok(i) if i.pixels.iter().any(|p| p.a() > 0) => {}
                    _ => bad.push(format!("{} {n}@{px}", d.dir())),
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn the_active_lines_file_keeps_its_accent_body() {
    let acc = rasterize_as(Direction::LinesActive, "wall", 24, Layer::Accent).unwrap();
    assert!(acc.pixels.iter().any(|p| p.a() > 0), "accent layer of wall");
    let base = rasterize_as(Direction::Lines, "wall", 24, Layer::Accent).unwrap();
    assert!(base.pixels.iter().all(|p| p.a() == 0), "the resting file has no accent body");
}

/// Every command of the ribbon resolves to a drawn glyph in both styles: the new drawing where the
/// pack has one, the older set otherwise; never the dashed placeholder.
#[test]
fn every_ribbon_command_has_an_icon_in_both_styles() {
    let mut bad = Vec::new();
    let (mut n, mut own) = (0, [0usize; 2]);
    for c in crate::Registry::builtin().all() {
        if c.tab.is_none() || c.icon.is_empty() {
            continue;
        }
        n += 1;
        for (k, id) in ["lines", "solid"].into_iter().enumerate() {
            let st = set(id).unwrap().style();
            for name in [c.icon.clone(), format!("{}.fill", c.icon)] {
                for logical in [16, 24, 32] {
                    let (d, bare) = resolve_with(st, &name, logical);
                    let px = 24;
                    let ok = svg(d, master_for_dir(d, px), bare).is_some();
                    if !ok {
                        bad.push(format!("{id}: {} '{name}'", c.id));
                    }
                    if d.is_r() && logical == 24 && !name.ends_with(".fill") {
                        own[k] += 1;
                    }
                }
            }
        }
    }
    assert!(n > 300, "ribbon commands with icons: {n}");
    assert!(bad.is_empty(), "no glyph: {bad:?}");
    assert_eq!(own[0], own[1], "both styles cover the same commands");
    assert!(own[0] >= 90, "commands drawn in the new styles: {}", own[0]);
}

#[test]
fn glyphs_outside_the_pack_fall_back_and_aliases_resolve() {
    let lines = set("lines").unwrap().style();
    let solid = set("solid").unwrap().style();
    assert_eq!(resolve_with(lines, "wall", 24), (Direction::Lines, "wall"));
    assert_eq!(resolve_with(lines, "wall.fill", 24), (Direction::LinesActive, "wall"));
    assert_eq!(resolve_with(solid, "wall.fill", 24), (Direction::Solid, "wall"));
    assert_eq!(resolve_with(lines, "import-cad", 24), (Direction::Lines, "cad"));
    // not in the pack: the older two-tone / filled glyph
    assert!(!r_names().contains(&"chevron-up"));
    assert_eq!(resolve_with(lines, "chevron-up", 24), (Direction::Duotone, "chevron-up"));
    assert_eq!(resolve_with(solid, "chevron-up.fill", 24), (Direction::Filled, "chevron-up"));
    assert_eq!(resolve_with(solid, "chevron-up", 32), (Direction::Duotone, "chevron-up"));
    // control glyphs stay with the older set
    assert_eq!(resolve_with(solid, "chevron-down", 16).0, Direction::Duotone);
}

/// Crisp at 100 / 125 / 150 %: the texture is rasterised at the exact physical size (the file is
/// drawn once at that size, never a bitmap scaled later), at 100 % from the master of the same
/// size, and a Lines glyph from 28 px up uses its own 32 master when the pack has one.
#[test]
fn icons_rasterise_at_exact_physical_sizes() {
    for ppp in [1.0f32, 1.25, 1.5] {
        for logical in [16u32, 20, 24, 32] {
            let px = (logical as f32 * ppp).round() as u32;
            for dir in [Direction::Lines, Direction::LinesActive, Direction::Solid] {
                let img = rasterize_as(dir, "wall", px, crate::icons::Layer::All).unwrap();
                assert_eq!(img.size, [px as usize, px as usize], "{dir:?} {logical}@{ppp}");
                assert!(img.pixels.iter().any(|p| p.a() == 255), "{dir:?} {logical}@{ppp}: solid pixels");
            }
        }
    }
    for px in [16u32, 20, 24] {
        assert_eq!(master_for_name(Direction::Lines, px, "wall"), px, "100 %: no scaling");
    }
    for px in [16u32, 24, 32] {
        assert_eq!(master_for_name(Direction::Solid, px, "wall"), px, "100 %: no scaling");
    }
    for name in r_names() {
        let m = master_for_name(Direction::Lines, 32, name);
        let own32 = svg_themed(Direction::Lines, 32, name, false).is_some();
        assert!(own32, "{name}: the pack draws a native 32 master");
        assert_eq!(m, 32, "{name}");
    }
}

/// Coverage of `img` mirrored inside its own ink box differs from itself by at most `tol` alpha
/// steps per pixel on average: a plus or a cross whose arms differ by half a pixel fails.
fn mirror_error(img: &ColorImage) -> f32 {
    let [w, h] = img.size;
    let a = |x: usize, y: usize| f32::from(img.pixels[y * w + x].a());
    let ink: Vec<(usize, usize)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| a(x, y) > 24.0).collect();
    let (x0, x1) = (ink.iter().map(|p| p.0).min().unwrap(), ink.iter().map(|p| p.0).max().unwrap());
    let (y0, y1) = (ink.iter().map(|p| p.1).min().unwrap(), ink.iter().map(|p| p.1).max().unwrap());
    let mut err = 0.0;
    for y in y0..=y1 {
        for x in x0..=x1 {
            err += (a(x, y) - a(x1 + x0 - x, y)).abs() + (a(x, y) - a(x, y1 + y0 - y)).abs();
        }
    }
    err / ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32
}

/// The plus and the close glyph are symmetric in every style and master, and the Lines and Solid
/// ones sit on the canvas centre.
#[test]
fn plus_and_close_are_symmetric_and_centred() {
    let mut bad = Vec::new();
    for name in ["plus", "close"] {
        for (dir, masters) in [
            (Direction::Lines, &[16u32, 20, 24, 32][..]),
            (Direction::LinesActive, &[16, 20, 24, 32][..]),
            (Direction::Solid, &[16, 24, 32][..]),
            (Direction::Ribbon, &[16, 20, 24][..]),
        ] {
            for &px in masters {
                let img = rasterize_as(dir, name, px, Layer::All).unwrap();
                let e = mirror_error(&img);
                if e > 6.0 {
                    bad.push(format!("{dir:?} {name}@{px}: mirror error {e:.1}"));
                }
                if dir.is_r() {
                    let flip: Vec<u8> = img.pixels.iter().rev().map(|p| p.a()).collect();
                    let same = img.pixels.iter().zip(&flip).all(|(p, f)| p.a().abs_diff(*f) <= 40);
                    if !same {
                        bad.push(format!("{dir:?} {name}@{px}: off the canvas centre"));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A corner "+" or "x" modifier is a badge disc cut free of the base glyph, in every R file.
#[test]
fn corner_modifiers_are_badge_discs() {
    let names = ["file-new", "drafting-new", "family-new", "group-add", "link-add", "family-cancel",
        "group-delete", "level-delete", "rebar-delete"];
    let mut bad = Vec::new();
    for n in names {
        for (dir, masters) in [(Direction::Lines, &[16u32, 20, 24, 32][..]), (Direction::Solid, &[16, 24, 32][..])] {
            for &m in masters {
                for dark in [false, true] {
                    let s = svg_themed(dir, m, n, dark).unwrap_or_default();
                    if !(s.contains("data-badge") && s.matches("<mask").count() == 2) {
                        bad.push(format!("{dir:?} {n}@{m} dark={dark}"));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// The AI composer's "attach" is a paper clip in every style; the roof-attach drawing of the
/// wall command keeps its own name.
#[test]
fn attach_is_a_paper_clip_and_wall_attach_keeps_its_drawing() {
    let lines = set("lines").unwrap().style();
    assert_eq!(resolve_with(lines, "wall-attach", 24), (Direction::Lines, "wall-attach"));
    assert_eq!(resolve_with(lines, "attach", 24), (Direction::Lines, "attach"));
    for m in [16u32, 20, 24, 32] {
        assert!(svg_themed(Direction::Lines, m, "attach", false).unwrap().contains("data-clip"), "{m}");
        assert!(svg_themed(Direction::Lines, m, "wall-attach", false).is_some(), "{m}");
    }
}
