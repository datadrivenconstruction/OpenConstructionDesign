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
fn the_styles_are_offered_with_solid_first_and_as_the_default() {
    let ids: Vec<&str> = styles().iter().map(|s| s.id).collect();
    assert_eq!(ids, ["solid", "lines", "classic"]);
    assert_eq!(DEFAULT_STYLE, "solid");
    assert_eq!(styles()[0].id, DEFAULT_STYLE, "the wizard focuses the first row");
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
    // the own drawings add a Solid 20 master, light and dark
    let with_20 = r_names().iter().filter(|n| svg_themed(Direction::Solid, 20, n, false).is_some()).count();
    assert_eq!(crate::fragments::ICONS_R.len(), r_names().len() * 14 + with_20 * 2);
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

/// Every command of the ribbon has its own drawing in Solid and Lines, at every size, resting and
/// active: none falls back to the older two-tone set or to the placeholder.
#[test]
fn every_ribbon_command_has_an_icon_in_both_styles() {
    let mut bad = std::collections::BTreeSet::new();
    let mut n = 0;
    for c in crate::Registry::builtin().all() {
        if c.tab.is_none() || c.icon.is_empty() {
            continue;
        }
        n += 1;
        for id in ["lines", "solid"] {
            let st = set(id).unwrap().style();
            for name in [c.icon.clone(), format!("{}.fill", c.icon)] {
                for px in [16, 24, 32] {
                    let (d, bare) = resolve_with(st, &name, px);
                    let drawn = d.is_r()
                        && [false, true]
                            .into_iter()
                            .all(|dark| svg_themed(d, master_for_name(d, px, bare), bare, dark).is_some());
                    if !drawn {
                        bad.insert(format!("{id}: {} '{}'", c.id, c.icon));
                    }
                }
            }
        }
    }
    assert!(n > 300, "ribbon commands with icons: {n}");
    assert!(bad.is_empty(), "no drawing of its own: {bad:#?}");
}

/// The names only the toolbar styles draw keep the command's former glyph in Classic.
#[test]
fn classic_keeps_the_glyph_of_the_renamed_commands() {
    let classic = set("classic").unwrap().style();
    for (new, old) in [("model-check", "check"), ("layout-reset", "chevron-left"), ("render-out", "gltf-out")] {
        assert_eq!(resolve_with(classic, new, 24), (classic.base, old));
        assert_eq!(source(new), source(old));
        assert!(source(new).is_some(), "{new}");
    }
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

/// Stroke points of the path data of `svg` (commands M L l H V only).
fn path_points(svg: &str) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    for d in svg.split("d=\"").skip(1) {
        let d = &d[..d.find('"').unwrap()];
        let mut toks: Vec<String> = Vec::new();
        for c in d.chars() {
            if c.is_ascii_alphabetic() {
                toks.push(c.to_string());
                toks.push(String::new());
            } else if c == ' ' || c == ',' || (c == '-' && !toks.last().is_some_and(|t| t.is_empty())) {
                toks.push(if c == '-' { "-".into() } else { String::new() });
            } else {
                toks.last_mut().unwrap().push(c);
            }
        }
        let toks: Vec<&str> = toks.iter().map(|t| t.as_str()).filter(|t| !t.is_empty()).collect();
        let (mut x, mut y, mut k) = (0f32, 0f32, 0usize);
        let num = |k: &mut usize| -> f32 {
            *k += 1;
            toks[*k - 1].parse().unwrap()
        };
        while k < toks.len() {
            let op = toks[k];
            k += 1;
            match op {
                "M" | "L" => (x, y) = (num(&mut k), num(&mut k)),
                "l" => (x, y) = (x + num(&mut k), y + num(&mut k)),
                "H" => x = num(&mut k),
                "V" => y = num(&mut k),
                o => panic!("path command {o}"),
            }
            out.push((x, y));
        }
    }
    out
}

/// The plus and close glyph: every stroke end has its mirror about the glyph centre, which is
/// the canvas centre in Lines and Solid (the drawn crosses had arms half a pixel apart).
#[test]
fn plus_and_close_are_symmetric_and_centred() {
    let mut bad = Vec::new();
    for name in ["plus", "close"] {
        let mut files: Vec<(String, u32, &str)> = Vec::new();
        for (dir, masters) in [(Direction::Lines, &[16u32, 20, 24, 32][..]), (Direction::Solid, &[16, 24, 32][..])] {
            for &m in masters {
                for dark in [false, true] {
                    files.push((format!("{dir:?} dark={dark}"), m, svg_themed(dir, m, name, dark).unwrap()));
                }
            }
        }
        for m in [16u32, 20, 24] {
            let key = format!("{m}/{name}");
            let svg = crate::fragments::ICONS_RIBBON.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap();
            files.push(("Ribbon".into(), m, svg));
        }
        for (what, m, svg) in files {
            let pts = path_points(svg);
            let n = pts.len() as f32;
            let (cx, cy) = (pts.iter().map(|p| p.0).sum::<f32>() / n, pts.iter().map(|p| p.1).sum::<f32>() / n);
            let mirrored = pts.iter().all(|p| {
                pts.iter().any(|q| (q.0 - (2.0 * cx - p.0)).abs() < 0.01 && (q.1 - (2.0 * cy - p.1)).abs() < 0.01)
            });
            let arms = pts.iter().map(|p| ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()).collect::<Vec<_>>();
            let equal = arms.iter().all(|a| (a - arms[0]).abs() < 0.01);
            if !(mirrored && equal) {
                bad.push(format!("{what} {name}@{m}: {pts:?}"));
            }
            if what != "Ribbon" && ((cx - m as f32 / 2.0).abs() > 0.01 || (cy - m as f32 / 2.0).abs() > 0.01) {
                bad.push(format!("{what} {name}@{m}: centre {cx},{cy}"));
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

/// The answer-settings "tune" glyph: each slider track breaks at its knob instead of crossing it.
#[test]
fn tune_tracks_stop_at_their_knobs() {
    let mut bad = Vec::new();
    for (dir, masters) in [(Direction::Lines, &[16u32, 20, 24, 32][..]), (Direction::Solid, &[16, 24, 32][..])] {
        for &m in masters {
            for dark in [false, true] {
                let svg = svg_themed(dir, m, "tune", dark).unwrap();
                let tracks = svg.split("<path d=\"").filter(|p| p.contains('V') && !p.contains('H')).count();
                let split = svg.split("<path d=\"").filter(|p| p.matches('M').count() == 2 && !p.contains('H')).count();
                if tracks != 3 || split != 3 {
                    bad.push(format!("{dir:?}/{m}/dark={dark}: {tracks} tracks, {split} split"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// "Undo a join" is the joined thing in one piece with the cancel badge, not loose parts; the two
/// walls of "Switch join order" touch. Counted on the opaque pixels, side by side ones only.
#[test]
fn join_icons_are_drawn_in_one_piece() {
    let pieces = |name: &str, m: u32, dark: bool, badge: bool| {
        let img = rasterize_as(Direction::Solid, name, m, Layer::Colour(dark)).unwrap();
        let s = m as usize;
        let from = s * 2 / 5; // the badge stands in the lower right quarter
        let mut on: Vec<bool> = img
            .pixels
            .iter()
            .enumerate()
            .map(|(i, p)| p.a() > 127 && !(badge && i % s >= from && i / s >= from))
            .collect();
        let mut count = 0;
        while let Some(start) = on.iter().position(|v| *v) {
            count += 1;
            on[start] = false;
            let mut open = vec![start];
            while let Some(i) = open.pop() {
                let (x, y) = (i % s, i / s);
                let near = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < s).then(|| i + 1),
                    (y > 0).then(|| i - s),
                    (y + 1 < s).then(|| i + s),
                ];
                for j in near.into_iter().flatten() {
                    if std::mem::take(&mut on[j]) {
                        open.push(j);
                    }
                }
            }
        }
        count
    };
    for m in [16, 24, 32] {
        for dark in [false, true] {
            for name in ["unjoin-geom", "disconnect", "roof-unjoin"] {
                assert_eq!(pieces(name, m, dark, true), 1, "{name}@{m} dark={dark}");
            }
            // the corner and the arrow
            assert_eq!(pieces("switch-join", m, dark, false), 2, "switch-join@{m} dark={dark}");
        }
    }
}

/// The limits of tools/icons/RULES.md on the own drawings (`data-own`), both themes.
#[test]
fn own_solid_icons_keep_the_drawing_rules() {
    fn lum(c: [f32; 3]) -> f32 {
        let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(c[0] / 255.0) + 0.7152 * f(c[1] / 255.0) + 0.0722 * f(c[2] / 255.0)
    }
    let mut bad = Vec::new();
    let mut own = 0;
    for n in r_names() {
        for (m, off, soft) in [(16u32, 0.5f32, 0.55f32), (24, 1.0, 0.5), (32, 1.0, 0.35)] {
            for (dark, bg) in [(false, [247.0f32, 248.0, 250.0]), (true, [29.0, 32.0, 37.0])] {
                let svg = svg_themed(Direction::Solid, m, n, dark).unwrap();
                // a one-ink glyph is painted in the caller's colour: no contrast of its own
                if !svg.contains("data-own") {
                    continue;
                }
                assert_eq!(master_for_name(Direction::Solid, 20, n), 20, "{n}: own drawing without a 20 master");
                if is_mono(svg) {
                    continue;
                }
                own += 1;
                let img = rasterize_as(Direction::Solid, n, m, Layer::Colour(dark)).unwrap();
                let s = m as usize;
                let ink = |x: isize, y: isize| {
                    (0..s as isize).contains(&x)
                        && (0..s as isize).contains(&y)
                        && img.pixels[y as usize * s + x as usize].a() > 127
                };
                let (mut x0, mut y0, mut x1, mut y1) = (s, s, 0, 0);
                let (mut drawn, mut half, mut edge, mut seen) = (0, 0, 0, 0);
                for (i, p) in img.pixels.iter().enumerate() {
                    let (x, y, a) = (i % s, i / s, p.a());
                    drawn += usize::from(a > 40);
                    half += usize::from(a > 40 && a < 215);
                    if a <= 127 {
                        continue;
                    }
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                    let (xi, yi) = (x as isize, y as isize);
                    if ink(xi - 1, yi) && ink(xi + 1, yi) && ink(xi, yi - 1) && ink(xi, yi + 1) {
                        continue;
                    }
                    edge += 1;
                    // premultiplied pixel over the panel
                    let rest = 1.0 - f32::from(a) / 255.0;
                    let c = [p.r(), p.g(), p.b()];
                    let over = [0, 1, 2].map(|k| f32::from(c[k]) + bg[k] * rest);
                    let (u, v) = (lum(over), lum(bg));
                    seen += usize::from((u.max(v) + 0.05) / (u.min(v) + 0.05) >= 3.0);
                }
                let half_m = m as f32 / 2.0;
                let (dx, dy) = ((x0 + x1) as f32 / 2.0 - half_m, (y0 + y1) as f32 / 2.0 - half_m);
                let checks = [
                    // a material object has a path per lit face
                    ("paths", svg.matches("<path ").count() <= if svg.contains(r#"data-own="material""#) { 16 } else { 10 }),
                    ("centre", dx.abs() <= off && dy.abs() <= off),
                    ("crisp", half as f32 <= soft * drawn as f32),
                    ("contrast", seen as f32 >= 0.6 * edge as f32),
                    // a silhouette on the canvas border is a cut-off one
                    ("margin", m < 32 || (x0 > 0 && y0 > 0 && x1 < s && y1 < s)),
                ];
                for (what, ok) in checks {
                    if !ok {
                        bad.push(format!("{n}@{m} dark={dark}: {what} (off {dx},{dy})"));
                    }
                }
            }
        }
    }
    assert!(own >= 31 * 6, "own drawings found: {own}");
    assert!(bad.is_empty(), "{bad:#?}");
}
