// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Documentation sets by stage and discipline for a house, an apartment block, an office and a
//! hall: which sheets they hold, references that lead to the right sheet, totals that match the
//! model, sheets that follow the model, revisions, and the self-check on good and broken sets.

use std::collections::{BTreeMap, BTreeSet};

use ddc_model::{AnnoShape, LayerSpec, Model, PlanView, RegionFill, Revision, SheetDef, Side, ViewKind, TagCat, ViewPrim, ViewRef, ViewportDef, DSET_CONTENT, DSET_FIELD, DSET_SCOPE};

use super::arrange::{area_of, arrange, fits, table_on, table_size, view_foot};
use super::dset::{pack_views, plan_drawing_set, DsetOptions, Foot, Planned, Region, Stage};
use super::dset_audit::{audit_set, AuditReport, FINDINGS};
use super::dset_blocks::{block, cells, opening_types, BUILDUPS, MEMBERS, NOTES, OPENING_TYPES, QUANTITIES};
use super::dset_check::check_set;
use super::dset_samples::{sample_into, turn, Sample};
use super::dset_tests::{catalog, ctx_for, layer_texts, pfx};
use super::set::{compose_sheet, export_sheets_pdf, Ctx};
use super::table::Table;
use super::{left_out, member_types, scope_of, Mark, TAGS};

/// Model schedules as the editor gives them: a row an element, with its mark.
fn rows(m: &Model, k: &str) -> Option<Table> {
    let q = match k {
        "rooms" => "SELECT number, name FROM room ORDER BY id".to_string(),
        "doors" | "windows" => format!(
            "SELECT COALESCE((SELECT CAST(value AS TEXT) FROM prop p WHERE p.kind='opening' AND p.ref=o.id AND p.key='mark'),''), o.kind
             FROM opening o WHERE o.kind='{}' ORDER BY o.id",
            k.trim_end_matches('s')
        ),
        _ => return None,
    };
    let mut st = m.sql().prepare(&q).unwrap();
    let rows = st
        .query_map([], |r| Ok(vec![r.get::<_, String>(0)?, r.get::<_, String>(1)?]))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    Some(Table { title: k.into(), header: vec!["Mark".into(), "Name".into()], rows, swatches: vec![] })
}

/// `f` with a context whose schedules are read from `m` as it is now.
fn with_ctx<R>(m: &Model, f: impl FnOnce(&Ctx) -> R) -> R {
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let tables: BTreeMap<&str, Option<Table>> = ["rooms", "doors", "windows"].into_iter().map(|k| (k, rows(m, k))).collect();
    let sched = |k: &str| tables.get(k.trim_end_matches("~all")).cloned().flatten();
    f(&ctx_for(&text, &sched))
}

/// The set of `opt` written to `m` as the editor does it.
fn make(m: &mut Model, opt: &DsetOptions) -> (Planned, Vec<i64>) {
    let lv = super::dset::tag_levels(m).unwrap();
    m.tag_for_drawings(&lv, &pfx()).unwrap();
    let p = with_ctx(m, |ctx| plan_drawing_set(m, opt, ctx)).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    (p, ids)
}

fn opt(stage: Stage) -> DsetOptions {
    DsetOptions { standard: "iso".into(), stage, ..Default::default() }
}

fn sample(s: Sample, stage: Stage) -> (Model, Planned, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, s).unwrap();
    let (p, ids) = make(&mut m, &opt(stage));
    (m, p, ids)
}

/// Plans of every sample: no tag, dimension figure, room word or axis label on another text of
/// its view, and no text in an axis bubble.
#[test]
fn every_plan_of_every_sample_keeps_its_texts_apart() {
    let mut bad = vec![];
    for s in Sample::ALL {
        let (m, _, _) = sample(s, Stage::Construction);
        let plans: Vec<i64> = m.drawing_set_sheets().unwrap().into_iter().filter(|(_, k)| k.starts_with("plan")).map(|(i, _)| i).collect();
        assert!(!plans.is_empty(), "{}", s.key());
        let rep = with_ctx(&m, |ctx| check_set(&m, &plans, ctx)).unwrap();
        for (what, n, v) in [("tags", rep.tag_overlaps, &rep.tag_pairs), ("texts", rep.text_overlaps, &rep.text_pairs), ("bubbles", rep.bubble_hits, &rep.bubble_pairs)] {
            if n > 0 {
                bad.push(format!("{} {what} {n}: {v:?}", s.key()));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Plans of every sample: no axis or section line runs through a room's words where the room
/// has a place off them. A line broken for the words still runs through: its pieces end on
/// both sides of them, on one line.
#[test]
fn room_tags_of_every_sample_stand_off_the_axes_and_section_lines() {
    use super::dset::text_corners;
    use super::GRID;
    type S = ([f64; 2], [f64; 2]);
    let mut bad = vec![];
    for s in Sample::ALL {
        let (m, _, _) = sample(s, Stage::Construction);
        for (id, k) in m.drawing_set_sheets().unwrap() {
            if !k.starts_with("plan") {
                continue;
            }
            let c = with_ctx(&m, |ctx| compose_sheet(&m, id, ctx)).unwrap();
            let segs: Vec<S> = c
                .drawing
                .marks
                .iter()
                .filter_map(|(_, x)| match x {
                    Mark::Line { pts, closed: false, layer, .. } if *layer == GRID || *layer == TAGS => Some(pts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()),
                    _ => None,
                })
                .flatten()
                .filter(|(a, b)| (b[0] - a[0]).hypot(b[1] - a[1]) > 1e-6)
                .collect();
            for (_, x) in &c.drawing.marks {
                let Mark::Text { pos, h, rot, s: t, layer, .. } = x else { continue };
                // room tags: their lines have words and areas, door and window marks are one word
                if *layer != TAGS || !t.chars().any(char::is_whitespace) {
                    continue;
                }
                let q = text_corners(*pos, *h, *rot, t);
                let b = q.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| [b[0].min(p[0] - 0.2), b[1].min(p[1] - 0.2), b[2].max(p[0] + 0.2), b[3].max(p[1] + 0.2)]);
                let ctr = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
                let near: Vec<&S> = segs.iter().filter(|(a, e)| super::set::clip_seg(*a, *e, [b[0], b[1], b[2] - b[0], b[3] - b[1]]).is_some()).collect();
                // the side of the centre a piece lies on, along its own line, and its offset across
                let along = |(a, e): &S| {
                    let l = (e[0] - a[0]).hypot(e[1] - a[1]);
                    let d = [(e[0] - a[0]) / l, (e[1] - a[1]) / l];
                    let off = (ctr[0] - a[0]) * -d[1] + (ctr[1] - a[1]) * d[0];
                    let mid = ((a[0] + e[0]) / 2.0 - ctr[0]) * d[0] + ((a[1] + e[1]) / 2.0 - ctr[1]) * d[1];
                    (d, off, mid)
                };
                let through = near.iter().any(|x| {
                    let (d, off, mid) = along(x);
                    // one piece across the whole box, or two pieces of one line on both sides
                    super::set::clip_seg(x.0, x.1, [b[0], b[1], b[2] - b[0], b[3] - b[1]]).is_some_and(|(t0, t1)| t0 > 0.0 && t1 < 1.0)
                        || near.iter().any(|y| {
                            let (e, o2, m2) = along(y);
                            (d[0] * e[1] - d[1] * e[0]).abs() < 1e-3 && ((off - o2 * (d[0] * e[0] + d[1] * e[1])).abs() < 0.1) && mid * m2 * (d[0] * e[0] + d[1] * e[1]) < 0.0
                        })
                });
                if through {
                    bad.push(format!("{} {k}: {t}", s.key()));
                }
            }
        }
    }
    // a tag keeps its full form before it leaves a line: the narrow office stair and one school
    // room keep a line under one of their words; the samples had eight before
    assert!(bad.len() <= 2, "{}", bad.join("\n"));
}

/// Sheet keys without their numbers: `plan`, `structure`, `service:duct`...
fn kinds(m: &Model) -> BTreeSet<String> {
    m.drawing_set_sheets()
        .unwrap()
        .into_iter()
        .map(|(_, k)| k.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches(':').to_string())
        .collect()
}

fn audit(m: &Model) -> AuditReport {
    with_ctx(m, |ctx| audit_set(m, &[], ctx, &mut |_, _| true)).unwrap()
}

fn codes(r: &AuditReport) -> BTreeSet<&'static str> {
    r.findings.iter().map(|f| f.code).collect()
}

fn all_texts(m: &Model, sheet: i64) -> Vec<String> {
    with_ctx(m, |ctx| compose_sheet(m, sheet, ctx))
        .unwrap()
        .drawing
        .marks
        .iter()
        .filter_map(|(_, x)| match x {
            Mark::Text { s, .. } => Some(s.clone()),
            _ => None,
        })
        .collect()
}

fn sheet_of(m: &Model, key: &str) -> i64 {
    let all = m.drawing_set_sheets().unwrap();
    all.iter().find(|s| s.1.starts_with(key)).unwrap_or_else(|| panic!("no sheet {key} in {all:?}")).0
}

/// What each stage holds for each building, and that nothing leaves its frame or lies on
/// another view.
#[test]
fn the_stage_decides_the_sheets_and_every_sheet_is_clean() {
    let permit = ["cover", "site", "plan", "roof", "sections", "elevations"];
    let building = ["enlarged", "details", "opening_types", "structure:foundation"];
    let own: [(Sample, &[&str]); 4] = [
        (Sample::House, &[]),
        (Sample::Block, &["ceiling", "service:pipe"]),
        (Sample::Office, &["ceiling", "structure", "service:pipe", "service:duct"]),
        (Sample::Hall, &["structure", "service:pipe"]),
    ];
    let mut bad: Vec<String> = vec![];
    for (s, extra) in own {
        for stage in [Stage::Permit, Stage::Construction] {
            let (m, p, ids) = sample(s, stage);
            let tag = format!("{} {}", s.key(), stage.key());
            let have = kinds(&m);
            let mut want: BTreeSet<String> = permit.iter().map(|k| k.to_string()).collect();
            if stage == Stage::Construction {
                want.extend(building.iter().chain(extra).map(|k| k.to_string()));
            }
            let missing: Vec<_> = want.difference(&have).collect();
            if !missing.is_empty() {
                bad.push(format!("{tag}: missing {missing:?}, skipped {:?}", p.skipped));
            }
            if stage == Stage::Permit && have.iter().any(|k| building.contains(&k.as_str()) || k.starts_with("service") || k.starts_with("structure")) {
                bad.push(format!("{tag}: construction sheets in a permit set: {have:?}"));
            }
            if !p.warnings.is_empty() {
                bad.push(format!("{tag}: {:?}", p.warnings));
            }
            let numbers: BTreeSet<String> = ids.iter().map(|&i| m.sheet(i).unwrap().number).collect();
            if numbers.len() != ids.len() {
                bad.push(format!("{tag}: sheet numbers repeat: {numbers:?}"));
            }
            let rep = with_ctx(&m, |ctx| check_set(&m, &ids, ctx)).unwrap();
            for (what, v) in [("outside", &rep.outside), ("overlap", &rep.overlaps), ("build", &rep.warnings)] {
                if !v.is_empty() {
                    bad.push(format!("{tag} {what}: {v:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The set the self-check sees right after it is made has nothing to fix.
#[test]
fn a_fresh_set_passes_its_own_check() {
    let mut bad = vec![];
    for s in Sample::ALL {
        let (m, _, ids) = sample(s, Stage::Construction);
        let r = audit(&m);
        assert_eq!(r.sheets, ids.len());
        assert!(r.rooms > 0 && r.openings > 0, "{}: {r:?}", s.key());
        let cat = catalog("en");
        let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
        bad.extend(r.findings.iter().map(|f| format!("{}: [{}] {}", s.key(), f.code, f.words(&text))));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_basic_stage_is_the_set_as_it_was_and_the_scope_is_kept() {
    let (m, p, _) = sample(Sample::Office, Stage::Basic);
    let have = kinds(&m);
    assert!(have.iter().all(|k| ["cover", "plan", "sections", "elevations", "schedules"].contains(&k.as_str())), "{have:?}");
    assert!(p.skipped.is_empty());
    assert_eq!(scope_of(&m).unwrap(), None);
    let (m, _, ids) = sample(Sample::Office, Stage::Construction);
    let (stage, of) = scope_of(&m).unwrap().expect("a scope");
    assert_eq!(stage, Stage::Construction);
    assert_eq!(of, ["architecture", "structure", "services"]);
    let kept = ids.iter().filter(|&&i| m.sheet(i).unwrap().fields.contains_key(DSET_SCOPE)).count();
    assert_eq!(kept, 1, "the cover alone keeps the scope");
}

#[test]
fn disciplines_have_sheets_and_numbers_of_their_own() {
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, Sample::Office).unwrap();
    let o = DsetOptions { disciplines: vec!["structure".into()], ..opt(Stage::Construction) };
    let (_, ids) = make(&mut m, &o);
    let have = kinds(&m);
    assert!(have.contains("structure") && !have.contains("plan") && !have.contains("elevations"), "{have:?}");
    for id in &ids {
        let s = m.sheet(*id).unwrap();
        let structural = s.fields.get(DSET_FIELD).is_some_and(|k| k.starts_with("structure:"));
        assert_eq!(s.number.starts_with("S-"), structural, "{} {}", s.number, s.name);
        assert_eq!(s.fields.get(DSET_CONTENT).is_some_and(|c| c == "structure" || c == "foundation"), structural);
    }
    let o = DsetOptions { disciplines: vec!["landscape".into()], ..opt(Stage::Permit) };
    let e = with_ctx(&m, |ctx| plan_drawing_set(&m, &o, ctx)).err().expect("refused");
    assert!(e.0.contains("landscape") && e.0.contains("services"), "{}", e.0);
}

/// Plans leave the terrain out; the site plan has its edge, its contours and their elevations.
#[test]
fn the_site_plan_draws_the_terrain() {
    let (m, _, _) = sample(Sample::House, Stage::Permit);
    let level = super::dset::tag_levels(&m).unwrap()[0];
    let mut d = super::dset::raw_plan(&m, level).unwrap();
    let ground = |d: &PlanView| d.count(|p| matches!(p, ViewPrim::Edge { table: "toposolid", .. }));
    assert_eq!(ground(&d), 0);
    let view = ViewRef::Plan { level, cut: ddc_model::DEFAULT_CUT };
    let cat = catalog("en");
    super::dset_content::show(&m, &super::Content::Site, &view, None, 200.0, &mut d, &|k| cat.get(k).cloned().unwrap_or_default(), super::LengthUnits::Metric).unwrap();
    assert!(ground(&d) > 4, "an edge of four sides and contours: {}", ground(&d));
    let z = d.prims.iter().find_map(|p| match p {
        ViewPrim::Tag { tag } => Some(tag.text.mark.clone()),
        _ => None,
    });
    assert_eq!(z.as_deref(), Some("-0.20"));
    // the building is one hatched shape with its storeys and level, the entrance and the
    // distances to the border; no walls, no stair, no structure
    assert_eq!(d.count(|p| matches!(p, ViewPrim::Cut { .. } | ViewPrim::Edge { table: "stair" | "roof" | "wall", .. })), 0);
    let shapes: Vec<&AnnoShape> = d.prims.iter().filter_map(|p| if let ViewPrim::Anno { item } = p { Some(&item.shape) } else { None }).collect();
    let hatched = shapes.iter().filter(|s| matches!(s, AnnoShape::Region { fill: RegionFill::Hatch { .. }, .. })).count();
    assert_eq!(hatched, 1);
    assert_eq!(shapes.iter().filter(|s| matches!(s, AnnoShape::Dims { .. })).count(), 4, "a distance on each side");
    let notes: Vec<&str> = shapes.iter().filter_map(|s| if let AnnoShape::Text(t) = s { Some(t.text.as_str()) } else { None }).collect();
    for k in [cat["dset.site.storeys"].replace("{n}", "2"), cat["dset.site.entrance"].clone()] {
        assert!(notes.iter().any(|t| t.contains(&k)), "{k}: {notes:?}");
    }
    let chains: BTreeSet<u8> = d.prims.iter().filter_map(|p| if let ViewPrim::Dim { chain, .. } = p { Some(*chain) } else { None }).collect();
    assert_eq!(chains, BTreeSet::from([0]), "the overall size alone");
}

/// Plan content `c` of a level, as its sheet shows it.
fn shown(m: &Model, level: i64, c: &super::Content) -> PlanView {
    let mut d = super::dset::raw_plan(m, level).unwrap();
    let cat = catalog("en");
    let view = ViewRef::Plan { level, cut: ddc_model::DEFAULT_CUT };
    super::dset_content::show(m, c, &view, None, 100.0, &mut d, &|k| cat.get(k).cloned().unwrap_or_default(), super::LengthUnits::Metric).unwrap();
    d
}

/// A roof plan is the roof: its lines, slopes and levels; of the walls only dashes are left.
#[test]
fn the_roof_plan_shows_the_roof() {
    let (m, _, _) = sample(Sample::House, Stage::Permit);
    let level = *super::dset::tag_levels(&m).unwrap().last().unwrap();
    let d = shown(&m, level, &super::Content::Roof);
    assert_eq!(d.count(|p| matches!(p, ViewPrim::Cut { .. } | ViewPrim::DoorLeaf { .. } | ViewPrim::WindowLine { .. })), 0);
    assert!(d.count(|p| matches!(p, ViewPrim::Edge { table: "roof", .. })) >= 5, "outline and ridge");
    let dashed = d.count(|p| matches!(p, ViewPrim::Anno { item } if !item.line.dash.is_empty()));
    assert_eq!(dashed, 1, "the walls under the roof");
    let cat = catalog("en");
    let texts = all_texts(&m, sheet_of(&m, "roof"));
    assert_eq!(texts.iter().filter(|t| *t == "35\u{b0}").count(), 2, "{texts:?}");
    for k in ["dset.roof.ridge", "dset.roof.eaves"] {
        assert!(texts.iter().any(|t| t.starts_with(&cat[k]) && t.contains('+')), "{k}: {texts:?}");
    }
    // a nearly flat roof gives its fall in per cent as well
    let (m, _, _) = sample(Sample::Office, Stage::Permit);
    let texts = all_texts(&m, sheet_of(&m, "roof"));
    assert!(texts.iter().any(|t| t.contains("2\u{b0} (3.5 %)")), "{texts:?}");
}

/// The walls of the roof junction end at the roof, and the roof is cut into its layers.
#[test]
fn the_wall_ends_at_the_roof_of_the_detail() {
    for s in Sample::ALL {
        let (m, _, _) = sample(s, Stage::Construction);
        let word = catalog("en")["dset.title.detail_top"].clone();
        let v = m
            .drawing_set_sheets()
            .unwrap()
            .into_iter()
            .filter(|s| s.1.starts_with("details"))
            .flat_map(|s| m.viewports(s.0).unwrap())
            .map(|v| v.1)
            .find(|v| v.title == word)
            .expect("the junction");
        let mut d = super::set::view_drawing(&m, &v).unwrap();
        super::dset_content::show(&m, &super::Content::Detail, &v.view, v.crop, v.scale, &mut d, &|k| k.to_string(), super::LengthUnits::Metric).unwrap();
        let cuts = |want: &str| -> Vec<(String, Vec<(f64, f64)>)> {
            let of = |p: &ViewPrim| match p {
                ViewPrim::SectionCut { table, material, rings, .. } if *table == want => Some((material.clone(), rings.clone())),
                _ => None,
            };
            d.prims.iter().filter_map(of).collect()
        };
        let (roof, walls) = (cuts("roof"), cuts("wall"));
        let have: BTreeSet<&str> = roof.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(have, BTreeSet::from(["tile", "insulation", "wood"]), "{}", s.key());
        for (_, w) in &walls {
            let n = w.len() as f64;
            let c = (w.iter().map(|p| p.0).sum::<f64>() / n, w.iter().map(|p| p.1).sum::<f64>() / n);
            for p in w {
                let l = (c.0 - p.0).hypot(c.1 - p.1).max(1e-9);
                let q = (p.0 + (c.0 - p.0) / l * 0.002, p.1 + (c.1 - p.1) / l * 0.002);
                assert!(!roof.iter().any(|r| super::dset_content::in_ring(q, &r.1)), "{}: {p:?} in the roof", s.key());
            }
        }
    }
}

/// A detail reads as a drafted detail: the wall and floor names stand in one left-aligned column
/// whose leaders never cross, a dimension chain gives every wall layer and the whole wall, break
/// lines end the cut where it leaves the crop, and the floor junction marks its level.
#[test]
fn details_have_chains_breaks_levels_and_a_clean_column() {
    let (m, _, _) = sample(Sample::House, Stage::Construction);
    let cat = catalog("en");
    let views: Vec<ddc_model::ViewportDef> = m
        .drawing_set_sheets()
        .unwrap()
        .into_iter()
        .filter(|s| s.1.starts_with("details"))
        .flat_map(|s| m.viewports(s.0).unwrap())
        .map(|v| v.1)
        .collect();
    for key in ["base", "floor"] {
        let title = cat[&format!("dset.title.detail_{key}")].clone();
        let v = views.iter().find(|v| v.title == title).expect("the junction");
        let mut d = super::set::view_drawing(&m, v).unwrap();
        super::dset_content::show(&m, &super::Content::Detail, &v.view, v.crop, v.scale, &mut d, &|k| k.to_string(), super::LengthUnits::Metric).unwrap();
        let breaks = d.count(|p| matches!(p, ViewPrim::Edge { table: "break", .. }));
        assert!(breaks >= 5, "{key}: {breaks} break strokes");
        let layers: Vec<f64> = d
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Dim { chain: 0, value, .. } => Some(*value),
                _ => None,
            })
            .collect();
        assert_eq!(layers.len(), 4, "{key}: {layers:?}");
        let whole: Vec<f64> = d.prims.iter().filter_map(|p| match p { ViewPrim::Dim { chain: 1, value, .. } => Some(*value), _ => None }).collect();
        assert_eq!(whole.len(), 1, "{key}");
        assert!((whole[0] - layers.iter().sum::<f64>()).abs() < 1e-6, "{key}: {whole:?} {layers:?}");
        if key == "floor" {
            assert!(d.count(|p| matches!(p, ViewPrim::Level { .. })) >= 1, "the floor level is marked");
        }
        // (left edge, anchor, where the leader leaves the label)
        let notes: Vec<(f64, (f64, f64), (f64, f64))> = d
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Tag { tag } if !tag.text.mark.contains(" x ") => {
                    let half = (tag.text.mark.chars().count() as f64 + 1.0) * 2.5 * (v.scale / 1000.0) / 2.0;
                    Some((tag.head.0 - half, tag.anchor, (tag.head.0 - half, tag.head.1)))
                }
                _ => None,
            })
            .collect();
        assert!(notes.len() >= 7, "{key}: {}", notes.len());
        for n in &notes {
            assert!((n.0 - notes[0].0).abs() < 1e-6, "{key}: the column is ragged: {notes:?}");
        }
        let cross = |a: (f64, f64), b: (f64, f64), c: (f64, f64), e: (f64, f64)| {
            let o = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
            o(a, b, c) * o(a, b, e) < -1e-12 && o(c, e, a) * o(c, e, b) < -1e-12
        };
        for (i, p) in notes.iter().enumerate() {
            for q in &notes[i + 1..] {
                assert!(!cross(p.1, p.2, q.1, q.2), "{key}: leaders cross: {p:?} {q:?}");
            }
        }
    }
}

/// Foundations are the subject of their own plan, with sizes; the frame has the plans after it.
#[test]
fn the_foundation_plan_comes_first_and_gives_the_sizes() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let first = sheet_of(&m, "structure:foundation");
    assert_eq!(m.sheet(first).unwrap().number, "S-1");
    let texts = all_texts(&m, first);
    for k in ["600 x 500", "1400 x 1400 x 500"] {
        assert!(texts.iter().any(|t| t.contains(k)), "{k}: {texts:?}");
    }
    let d = shown(&m, super::dset::tag_levels(&m).unwrap()[0], &super::Content::Foundation);
    assert_eq!(d.count(|p| matches!(p, ViewPrim::Cut { .. })), 0, "walls are thin lines");
    let solid = |p: &ViewPrim| matches!(p, ViewPrim::Edge { table: "strip_footing" | "iso_footing", class: ddc_model::LineClass::Projection, .. });
    assert!(d.count(solid) >= 4);
}

#[test]
fn a_service_run_has_its_size_system_and_level() {
    let (m, _, _) = sample(Sample::Hall, Stage::Construction);
    let texts = all_texts(&m, sheet_of(&m, "service:pipe"));
    assert!(texts.iter().any(|t| t.contains("80") && t.contains("Sprinkler") && t.contains("5.800")), "{texts:?}");
}

/// An enlarged stair has its risers counted and measured, and the section through it.
#[test]
fn an_enlarged_stair_has_its_risers_and_the_section_line() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let all: Vec<i64> = m.drawing_set_sheets().unwrap().into_iter().filter(|s| s.1.starts_with("enlarged")).map(|s| s.0).collect();
    let texts: Vec<String> = all.iter().flat_map(|&s| all_texts(&m, s)).collect();
    let want = catalog("en")["dset.stair.risers"].replace("{n}", "18").replace("{rise}", "183").replace("{going}", "260");
    assert!(texts.contains(&want), "{want}: {texts:?}");
    let lv = super::dset::tag_levels(&m).unwrap()[0];
    let d = super::dset::raw_plan(&m, lv).unwrap();
    let defs = m.view_defs().unwrap();
    let through = super::dset_content::sections_through_stairs(&d, [-1.0, 6.0, 4.0, 13.0], &defs);
    assert!(!through.is_empty() && through.len() < defs.len(), "{} of {}", through.len(), defs.len());
    assert!(super::dset_content::sections_through_stairs(&d, [10.0, 0.0, 14.0, 4.0], &defs).is_empty(), "no stair there");
}

/// A tread of 0.9 m fits no riser: the enlarged plan is still drawn, without a note or a section.
#[test]
fn an_enlarged_stair_that_cannot_be_built_does_not_stop_the_sheet() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let lv = super::dset::tag_levels(&m).unwrap()[0];
    m.sql().execute("UPDATE stair SET tread=0.9", []).unwrap();
    assert!(m.cut_warnings().unwrap().iter().any(|w| w.table == "stair"));
    let d = super::dset::raw_plan(&m, lv).unwrap();
    assert!(d.count(|p| matches!(p, ViewPrim::Edge { table: "stair", class: ddc_model::LineClass::Unbuilt, .. })) >= 6);
    let mut dr = super::dset_draft::Draft::new(lv, 50.0, super::LengthUnits::Metric);
    super::dset_draft::stair_sizes(&m, lv, [-3.0, 4.0, 6.0, 15.0], &d, &mut dr, &|k| k.to_string()).unwrap();
    assert!(dr.out.is_empty());
    assert!(super::dset_content::sections_through_stairs(&d, [-1.0, 6.0, 4.0, 13.0], &m.view_defs().unwrap()).is_empty());
}

/// The note of a stair makes room for a tag that stands where it would go.
#[test]
fn the_note_of_a_stair_keeps_off_a_tag() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let lv = super::dset::tag_levels(&m).unwrap()[0];
    let mut d = super::dset::raw_plan(&m, lv).unwrap();
    let note = |d: &PlanView| {
        let mut dr = super::dset_draft::Draft::new(lv, 50.0, super::LengthUnits::Metric);
        super::dset_draft::stair_sizes(&m, lv, [-3.0, 4.0, 6.0, 15.0], d, &mut dr, &|k| catalog("en")[k].clone()).unwrap();
        match &dr.out[..] {
            [ViewPrim::Anno { item }] => match &item.shape {
                AnnoShape::Text(n) => n.pos,
                _ => panic!("no text"),
            },
            v => panic!("{} notes", v.len()),
        }
    };
    let mut tag = d.prims.iter().find_map(|p| if let ViewPrim::Tag { tag } = p { Some(tag.clone()) } else { None }).expect("a tag");
    d.prims.retain(|p| !matches!(p, ViewPrim::Tag { .. }));
    let first = note(&d);
    tag.head = first;
    d.prims.push(ViewPrim::Tag { tag });
    let then = note(&d);
    assert!((first.0 - then.0).hypot(first.1 - then.1) > 0.3, "{first:?} {then:?}");

    // a wall face that crosses the edge of the figures but not their middle moves the note too
    d.prims.retain(|p| !matches!(p, ViewPrim::Tag { .. }));
    let mut wall = d.prims.iter().find(|p| matches!(p, ViewPrim::Cut { .. })).cloned().expect("a wall");
    if let ViewPrim::Cut { ring, .. } = &mut wall {
        let (x, y) = first;
        *ring = vec![(x + 0.03, y - 0.1), (x + 0.2, y - 0.1), (x + 0.2, y + 0.1), (x + 0.03, y + 0.1)];
    }
    d.prims.push(wall);
    let off = note(&d);
    assert!((first.0 - off.0).hypot(first.1 - off.1) > 0.02, "{first:?} {off:?}");
}

/// A section at an angle to a wall shows its layers wider; the note names the layer as it is built.
#[test]
fn a_note_says_the_thickness_of_the_layer_not_of_its_slanting_cut() {
    let (m, _, _) = sample(Sample::House, Stage::Construction);
    let (wall, material, t): (i64, String, f64) = m
        .sql()
        .query_row("SELECT w.id, l.material, l.thickness FROM wall w JOIN wall_type_layer l ON l.wtype=w.wtype ORDER BY l.thickness DESC, w.id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    let thick = super::dset_draft::Thick::read(&m).unwrap();
    assert_eq!(thick.of(wall, &material, t * 4.3), t);
    assert_eq!(thick.of(-1, &material, 0.43), 0.43, "a wall of no type is as wide as it is seen");
}

/// What keeps sheet `id` off `small`: its views at 1:`scale` (None: their own), its tables or its
/// opening types with the room they need and the room there is; None: it would fit.
fn off_small(m: &Model, id: i64, small: &str, scale: Option<f64>) -> Option<String> {
    let s = m.sheet(id).unwrap();
    let on = SheetDef { paper: small.into(), ..s.clone() };
    let area = area_of(m, &on).unwrap();
    let (a, st) = (area.frame, area.stamp);
    let room = format!(
        "{small} has {:.0} x {:.0} beside the title block, {:.0} x {:.0} above it",
        st[0] - 5.0 - a[0],
        a[3] - a[1],
        a[2] - a[0],
        a[3] - st[3] - 5.0
    );
    with_ctx(m, |ctx| {
        let vps = m.viewports(id).unwrap();
        if !vps.is_empty() {
            let feet: Vec<Foot> = vps
                .iter()
                .map(|(_, v)| {
                    let to = scale.unwrap_or(v.scale);
                    // the marks round the building keep their size on paper
                    let (k, b) = (to / v.scale, m.building_bbox().unwrap().unwrap());
                    let crop = v.crop.map(|c| [0, 1, 2, 3].map(|i| b[i] + (c[i] - b[i]) * k));
                    view_foot(m, &s, &ViewportDef { scale: to, crop, ..v.clone() }, None, 0.0, ctx).unwrap()
                })
                .collect();
            let need: Vec<String> = vps
                .iter()
                .zip(&feet)
                .map(|((_, v), f)| format!("1:{} {:.0} x {:.0}", scale.unwrap_or(v.scale), f.l + f.r, f.b + f.t))
                .collect();
            // 5 mm clear of the title block as of the frame
            let (beside, above) = (st[0] - 5.0 - a[0], a[3] - st[3] - 5.0);
            let alone = feet.iter().all(|f| fits(&area, f) && (f.l + f.r <= beside || f.b + f.t <= above));
            let pages = pack_views(&feet, &Region::of(&s.standard, small).unwrap()).len();
            return (!alone || pages > 1).then(|| format!("{}; {room}", need.join(", ")));
        }
        let keys: Vec<String> = m.schedule_places(id).unwrap().into_iter().map(|p| p.1.schedule).collect();
        if keys.iter().any(|k| k.starts_with(OPENING_TYPES)) {
            let (n, have) = (opening_types(m).unwrap().len(), cells(a[0], a[3], a[2], a[1], [st[0], st[3]], usize::MAX).len());
            return (n > have).then(|| format!("{n} opening types, {small} has {have} places"));
        }
        let tables: Vec<(String, Table)> = keys.iter().filter_map(|k| Some((k.replace('@', "+"), table_on(m, &s, k, ctx)?))).collect();
        let wide = tables.iter().map(|t| table_size(&t.1, &area_of(m, &s).unwrap()).0).fold(0.0, f64::max);
        let pages = arrange(m, &on, &[], &tables, ctx.text).unwrap().len();
        assert_eq!(tables.len(), keys.len(), "{}: {keys:?}", s.number);
        (pages > 1 || wide > a[2] - a[0]).then(|| format!("{} tables, widest {wide:.0}, take {pages} sheets of {small}", tables.len()))
    })
}

/// No sheet of a set on its large paper could have gone on the small one at its scale, and no
/// plan at 1:50 could have at 1:100: the large paper is there for the content.
#[test]
fn no_sheet_takes_a_larger_paper_than_its_content_needs() {
    let mut idle = vec![];
    for s in [Sample::House, Sample::Block, Sample::Office, Sample::Hall] {
        let (m, _, ids) = sample(s, Stage::Construction);
        let mut papers: Vec<(f64, String)> = ids.iter().map(|&i| m.sheet(i).unwrap().paper).map(|p| (super::paper_size(&p, true).unwrap().0, p)).collect();
        papers.sort_by(|a, b| a.0.total_cmp(&b.0));
        papers.dedup();
        assert!(papers.len() <= 2, "{}: {papers:?}", s.key());
        let [small, large] = &papers[..] else { continue };
        for &id in &ids {
            let d = m.sheet(id).unwrap();
            if d.paper != large.1 {
                println!("PAPER {} {} {} {}", s.key(), d.number, d.name, d.paper);
                continue;
            }
            let plan = d.fields[DSET_FIELD].starts_with("plan:");
            let own = off_small(&m, id, &small.1, None);
            let coarse = if plan { off_small(&m, id, &small.1, Some(100.0)) } else { own.clone() };
            println!("PAPER {} {} {} {}: {own:?}{}", s.key(), d.number, d.name, d.paper, if plan { format!(" / {coarse:?}") } else { String::new() });
            if own.is_none() || coarse.is_none() {
                idle.push(format!("{} {} {}", s.key(), d.number, d.name));
            }
        }
    }
    assert!(idle.is_empty(), "on large paper without need: {idle:?}");
}

/// Every sheet of a set takes the paper its content needs, and related views share one.
#[test]
fn sheets_take_the_paper_their_content_needs() {
    let papers = |m: &Model, ids: &[i64]| -> BTreeSet<String> { ids.iter().map(|&i| m.sheet(i).unwrap().paper).collect() };
    let (m, p, ids) = sample(Sample::House, Stage::Construction);
    assert!(papers(&m, &ids).iter().all(|p| p != "A1" && p != "A0"), "{:?}", papers(&m, &ids));
    assert_eq!(p.paper.split(", ").map(String::from).collect::<BTreeSet<_>>(), papers(&m, &ids));
    assert_eq!(m.viewports(sheet_of(&m, "details")).unwrap().len(), 3, "the junctions stand together");
    let (m, _, ids) = sample(Sample::Office, Stage::Construction);
    assert_eq!(papers(&m, &ids).len(), 2, "{:?}", papers(&m, &ids));
    let ceilings: Vec<i64> = ids.iter().copied().filter(|&i| m.sheet(i).unwrap().fields[DSET_FIELD].starts_with("ceiling")).collect();
    assert!(ceilings.len() < 3, "three storeys on {} sheets", ceilings.len());
    // the basic set and a given paper stay on one
    let (m, _, ids) = sample(Sample::Office, Stage::Basic);
    assert_eq!(papers(&m, &ids).len(), 1);
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, Sample::House).unwrap();
    let (_, ids) = make(&mut m, &DsetOptions { paper: Some("A2".into()), ..opt(Stage::Permit) });
    assert_eq!(papers(&m, &ids), BTreeSet::from(["A2".to_string()]));
}

/// On a paper too small for the usual scales a view gets a coarser one: none leaves the frame.
#[test]
fn a_small_paper_takes_coarser_scales_and_never_the_edge() {
    for s in [Sample::House, Sample::Block, Sample::Office, Sample::Hall] {
        let mut m = Model::open(":memory:").unwrap();
        sample_into(&mut m, s).unwrap();
        let (_, ids) = make(&mut m, &DsetOptions { paper: Some("A3".into()), ..opt(Stage::Construction) });
        let r = with_ctx(&m, |ctx| check_set(&m, &ids, ctx)).unwrap();
        let out: Vec<&String> = r.outside.iter().filter(|o| o.contains("view")).collect();
        assert!(out.is_empty(), "{}: {out:?}", s.key());
    }
}

/// The site, the roof and the plans of the other disciplines have the north arrow of the floors.
#[test]
fn every_plan_of_a_set_has_the_north_arrow() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    for k in ["site", "plan:", "roof", "ceiling:", "structure:", "service:"] {
        let texts = all_texts(&m, sheet_of(&m, k));
        assert!(texts.iter().any(|t| t == "N"), "{k}: {texts:?}");
    }
}

/// "Client" in the field of the client is a label nobody replaced, not a name.
#[test]
fn a_label_left_in_a_project_field_is_not_given() {
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, Sample::House).unwrap();
    let mut info = m.project_info().unwrap();
    (info.client, info.author) = ("Client".into(), "Author".into());
    m.set_project_info(&info).unwrap();
    let (_, ids) = make(&mut m, &opt(Stage::Permit));
    let t = with_ctx(&m, |ctx| block(&m, super::dset_blocks::BUILDING, ctx)).unwrap().unwrap();
    assert!(t.rows.iter().any(|r| r[1] == "[not given: Client]"), "{:?}", t.rows);
    assert!(all_texts(&m, ids[1]).iter().all(|t| t != "Client" && t != "Author"));
    assert!(codes(&audit(&m)).contains("stamp_empty"));
    info.client = "Riverside Estates".into();
    m.set_project_info(&info).unwrap();
    assert!(all_texts(&m, ids[1]).iter().any(|t| t == "Riverside Estates"));
}

/// The net area under the net standard is one column, and titles begin with a capital.
#[test]
fn the_area_schedule_says_one_number_once() {
    let (m, _, _) = sample(Sample::Office, Stage::Permit);
    let cat = catalog("en");
    let t = super::dset_area::areas(&m, &|k| cat.get(k).cloned().unwrap_or_default(), super::LengthUnits::Metric).unwrap();
    assert_eq!(t.header.len(), 4, "{:?}", t.header);
    assert!(t.rows.iter().all(|r| r.len() == 4));
    let q = with_ctx(&m, |ctx| block(&m, super::dset_blocks::MATERIALS, ctx)).unwrap().unwrap();
    let words = t.header.iter().chain(q.rows.iter().map(|r| &r[1]));
    for w in words {
        assert!(w.chars().next().is_some_and(char::is_uppercase), "{w}");
    }
}

/// On sheets in feet and inches the area schedules count square feet.
#[test]
fn area_schedules_count_square_feet_on_imperial_sheets() {
    use super::LengthUnits::{Imperial, Metric};
    let (m, _, _) = sample(Sample::Office, Stage::Permit);
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_default();
    let total = |t: &Table, j: usize| t.rows.last().unwrap()[j].parse::<f64>().unwrap();
    let si = super::dset_area::areas(&m, &text, Metric).unwrap();
    let us = super::dset_area::areas(&m, &text, Imperial).unwrap();
    assert!(us.header.iter().any(|h| h.ends_with(", ft\u{b2}")), "{:?}", us.header);
    let j = si.header.len() - 1;
    assert!((total(&us, j) / total(&si, j) - 10.763_910).abs() < 1e-3, "{:?} {:?}", si.rows, us.rows);
    let us = super::dset_area::finishes(&m, &text, Imperial).unwrap();
    let si = super::dset_area::finishes(&m, &text, Metric).unwrap();
    assert!(us.header[6].ends_with(", ft\u{b2}") && us.header[7].ends_with(", ft\u{b2}"), "{:?}", us.header);
    let at = |t: &Table| t.rows[0][6].parse::<f64>().unwrap();
    assert!((at(&us) - at(&si) / (0.3048 * 0.3048)).abs() < 0.06, "{} {}", at(&us), at(&si));
}

/// A detail names the layers it cuts with their thickness, inside its frame.
#[test]
fn details_name_their_layers() {
    let (m, _, _) = sample(Sample::House, Stage::Construction);
    let all: Vec<i64> = m.drawing_set_sheets().unwrap().into_iter().filter(|s| s.1.starts_with("details")).map(|s| s.0).collect();
    let texts: Vec<String> = all.iter().flat_map(|&s| all_texts(&m, s)).collect();
    for k in ["Insulation 160", "Brick 175", "Screed 60", "Insulation 40", "Concrete 190", "Tile 20", "Insulation 200", "Wood 20"] {
        assert!(texts.iter().any(|t| t == k), "{k}: {texts:?}");
    }
    assert!(texts.iter().any(|t| t.ends_with(" 600 x 500")), "{texts:?}");
}

/// On a sheet in feet and inches the layer notes and the contour elevations read so too.
#[test]
fn imperial_details_and_contours_read_in_feet() {
    let (m, _, _) = sample(Sample::House, Stage::Construction);
    let all: Vec<i64> = m.drawing_set_sheets().unwrap().into_iter().filter(|s| s.1.starts_with("details")).map(|s| s.0).collect();
    let texts: Vec<String> = all
        .iter()
        .flat_map(|&s| {
            with_ctx(&m, |c| compose_sheet(&m, s, &Ctx { units: super::LengthUnits::Imperial, ..*c }))
                .unwrap()
                .drawing
                .marks
        })
        .filter_map(|(_, x)| match x {
            Mark::Text { s, .. } => Some(s),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|t| t == "Insulation 0'-6 1/4\""), "160 mm: {texts:?}");
    assert!(!texts.iter().any(|t| t == "Insulation 160"), "{texts:?}");
    let level = super::dset::tag_levels(&m).unwrap()[0];
    let mut d = super::dset::raw_plan(&m, level).unwrap();
    let view = ViewRef::Plan { level, cut: ddc_model::DEFAULT_CUT };
    let cat = catalog("en");
    super::dset_content::show(&m, &super::Content::Site, &view, None, 200.0, &mut d, &|k| cat.get(k).cloned().unwrap_or_default(), super::LengthUnits::Imperial).unwrap();
    let z: Vec<&str> = d.prims.iter().filter_map(|p| if let ViewPrim::Tag { tag } = p { Some(tag.text.mark.as_str()) } else { None }).collect();
    assert!(z.iter().any(|t| t.ends_with('"') && t.contains("'-")), "{z:?}");
}

/// Level marks, room areas and dimensions of an imperial sheet are written in feet.
#[test]
fn imperial_sheets_mark_levels_areas_and_sizes_in_feet() {
    let (m, _, _) = sample(Sample::House, Stage::Permit);
    let texts: Vec<String> = m
        .drawing_set_sheets()
        .unwrap()
        .into_iter()
        .flat_map(|s| {
            with_ctx(&m, |c| compose_sheet(&m, s.0, &Ctx { units: super::LengthUnits::Imperial, ..*c }))
                .unwrap()
                .drawing
                .marks
        })
        .filter_map(|(_, x)| match x {
            Mark::Text { s, .. } => Some(s),
            _ => None,
        })
        .collect();
    let has = |part: &str| texts.iter().any(|t| t.contains(part));
    assert!(has("\u{b1}0'-0\""), "the ground level: {texts:?}");
    assert!(!has("\u{b1}0.000"), "{texts:?}");
    assert!(has("ft\u{b2}"), "room areas: {texts:?}");
    let feet = |t: &&String| t.ends_with('"') && t.starts_with(|c: char| c.is_ascii_digit()) && t.contains("'-");
    assert!(texts.iter().filter(feet).count() > 4, "dimensions: {texts:?}");
}

/// The building data measure the building: its outside walls and its ridge.
#[test]
fn the_building_data_are_those_of_the_drawings() {
    let (m, _, _) = sample(Sample::House, Stage::Permit);
    let t = with_ctx(&m, |ctx| block(&m, super::dset_blocks::BUILDING, ctx)).unwrap().unwrap();
    let of = |k: &str| t.rows.iter().find(|r| r[0] == k).map(|r| r[1].clone()).unwrap_or_default();
    assert_eq!(of("Overall size"), "10365 x 8365");
    let h: f64 = of("Height").parse().unwrap();
    assert!((8000.0..9500.0).contains(&h), "{h}");
    let t = with_ctx(&m, |ctx| block(&m, super::dset_blocks::MATERIALS, ctx)).unwrap().unwrap();
    let mut names: Vec<String> = t.rows.iter().map(|r| r[1].to_lowercase()).collect();
    let n = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), n, "{names:?}");
}

/// The total of the finishes is that of the rooms, not of their rounded areas; doors have the sum
/// of their openings, and a column no row fills in is not printed.
#[test]
fn totals_are_those_of_the_model() {
    use super::dset_blocks::with_total;
    let (m, _, _) = sample(Sample::Block, Stage::Permit);
    let net: f64 = m.sql().query_row("SELECT sum(area) FROM room_qty", [], |r| r.get(0)).unwrap();
    let cat = catalog("en");
    let t = super::dset_area::finishes(&m, &|k| cat.get(k).cloned().unwrap_or_default(), super::LengthUnits::Metric).unwrap();
    let t = with_ctx(&m, |ctx| with_total(&m, "finishes", t, ctx)).unwrap();
    assert!(t.rows.last().unwrap().contains(&format!("{net:.2}")), "{net} {:?}", t.rows.last());
    let doors = Table {
        title: "Doors".into(),
        header: ["Mark", "Rating", "Area, m\u{b2}"].map(String::from).to_vec(),
        rows: vec![vec!["D1".into(), String::new(), "1.89".into()]],
        swatches: vec![super::Swatch::Cells(vec![(1, [1; 3]), (2, [2; 3])])],
    };
    let t = with_ctx(&m, |ctx| with_total(&m, "doors", doors, ctx)).unwrap();
    let sum: f64 = m.sql().query_row("SELECT sum(width*height) FROM opening WHERE kind='door'", [], |r| r.get(0)).unwrap();
    assert_eq!(t.header.len(), 2, "{:?}", t.header);
    assert_eq!(t.rows[1][1], format!("{sum:.2}"));
    // a colour stays with its column, the total line has none
    assert_eq!(t.swatches, [super::Swatch::Cells(vec![(1, [2; 3])]), super::Swatch::Cells(vec![])]);
}

/// Columns away from the walls stand on axes; those beside a wall line do not add a second one.
#[test]
fn columns_get_axes() {
    let (m, _, _) = sample(Sample::Hall, Stage::Permit);
    let mut xs: Vec<i64> = m.grids().unwrap().iter().filter(|g| (g.spec.a.0 - g.spec.b.0).abs() < 1e-6).map(|g| g.spec.a.0.round() as i64).collect();
    xs.sort();
    assert_eq!(xs, [0, 6, 12, 18, 24, 30, 36]);
}

/// What the model has nothing for is said, in the plan and later from the sheets.
#[test]
fn a_sheet_the_model_cannot_fill_is_named() {
    let (m, p, _) = sample(Sample::House, Stage::Construction);
    let want = ["ceilings", "services"];
    assert!(!kinds(&m).contains("ceiling"));
    let cat = catalog("en");
    for k in want {
        assert!(p.skipped.contains(&cat[&format!("dset.skip.{k}")]), "{k}: {:?}", p.skipped);
        assert!(left_out(&m).unwrap().contains(&k), "{k}: {:?}", left_out(&m));
    }
    assert!(!left_out(&m).unwrap().contains(&"roof"));
}

/// The marks of a structural plan are the rows of the member schedule.
#[test]
fn member_marks_on_the_plan_are_those_of_the_schedule() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let t = with_ctx(&m, |ctx| block(&m, MEMBERS, ctx)).unwrap().expect("members");
    let marks: BTreeSet<String> = member_types(&m).unwrap().into_iter().map(|x| x.mark).collect();
    assert_eq!(marks, BTreeSet::from(["C1".to_string(), "B1".to_string()]));
    let plan = m.drawing_set_sheets().unwrap().into_iter().map(|s| s.0);
    let plan = plan.into_iter().find(|&i| m.sheet(i).unwrap().fields.get(DSET_CONTENT).is_some_and(|c| c == "structure"));
    let texts = all_texts(&m, plan.expect("a structural plan"));
    for k in &marks {
        assert!(t.rows.iter().any(|r| r[0] == *k), "{k} in {:?}", t.rows);
        assert!(texts.iter().any(|x| x == k), "{k} on the plan: {texts:?}");
    }
}

/// A frame on the floor plan leads to the sheet that draws the part larger, also after the
/// sheet got another number.
#[test]
fn a_callout_names_the_sheet_of_the_enlarged_view() {
    let (mut m, _, _) = sample(Sample::House, Stage::Construction);
    let big = sheet_of(&m, "enlarged:");
    let plan = sheet_of(&m, "plan:");
    let tags = |m: &Model| {
        let c = with_ctx(m, |ctx| compose_sheet(m, plan, ctx)).unwrap();
        layer_texts(&c, TAGS)
    };
    let number = m.sheet(big).unwrap().number;
    assert!(tags(&m).contains(&number), "{number}: {:?}", tags(&m));
    let mut s = m.sheet(big).unwrap();
    s.number = "Z-77".into();
    m.update_sheet(big, &s).unwrap();
    assert!(tags(&m).contains(&"Z-77".to_string()), "the reference follows the number");
}

/// Tables are drawn from the model each time: an edit of the model is on the sheet with no
/// second run.
#[test]
fn build_ups_and_quantities_follow_the_model() {
    let (mut m, _, _) = sample(Sample::House, Stage::Construction);
    let table = |m: &Model, k: &str| with_ctx(m, |ctx| block(m, k, ctx)).unwrap().expect("a table");
    let has = |t: &Table, x: &str| t.rows.iter().flatten().any(|c| c.contains(x));
    let before = table(&m, BUILDUPS);
    assert!(!has(&before, "cork"), "{:?}", before.rows);
    let id: i64 = m.sql().query_row("SELECT id FROM wall_type WHERE name='Outer wall 365'", [], |r| r.get(0)).unwrap();
    let l = |m: &str, t: f64| LayerSpec { material: m.into(), thickness: t };
    m.set_wall_type_layers(id, "Outer wall 365", &[l("plaster", 0.015), l("cork", 0.2), l("brick", 0.175), l("plaster", 0.015)]).unwrap();
    let after = table(&m, BUILDUPS);
    assert!(has(&after, "Cork") && has(&after, "405"), "{:?}", after.rows);
    // the volume of a category is the sum over its elements
    let walls: f64 = m.sql().query_row("SELECT sum(volume) FROM wall_qty", [], |r| r.get(0)).unwrap();
    let q = table(&m, QUANTITIES);
    let word = catalog("en")["type_dialog.warn.cat.wall"].clone();
    let row = q.rows.iter().find(|r| r[0] == word).unwrap_or_else(|| panic!("{word}: {:?}", q.rows));
    assert!(row.iter().any(|c| *c == format!("{walls:.2}")), "{walls:.2} in {row:?}");
}

/// A permit or construction set carries the legend of its wall hatches and line weights,
/// drawn with their words on a sheet of the set; the basic set stays as it was.
#[test]
fn a_documentation_set_carries_the_legend_of_hatches_and_lines() {
    let legends = [super::LEGEND_WALL_TYPES, super::LEGEND_LINES];
    let placed = |m: &Model, ids: &[i64]| -> Vec<(i64, String)> {
        ids.iter().flat_map(|&i| m.schedule_places(i).unwrap().into_iter().map(move |p| (i, p.1.schedule))).collect()
    };
    for s in Sample::ALL {
        for stage in [Stage::Permit, Stage::Construction] {
            let (m, _, ids) = sample(s, stage);
            let places = placed(&m, &ids);
            for k in legends {
                let on: Vec<i64> = places.iter().filter(|p| super::dset::page_key(&p.1).0 == k).map(|p| p.0).collect();
                assert!(!on.is_empty(), "{} {}: no {k} in {places:?}", s.key(), stage.key());
                let title = with_ctx(&m, |ctx| table_on(&m, &m.sheet(on[0]).unwrap(), k, ctx)).unwrap().title;
                assert!(all_texts(&m, on[0]).iter().any(|t| *t == title), "{} {}: {title} not drawn", s.key(), stage.key());
            }
        }
    }
    let (m, _, ids) = sample(Sample::House, Stage::Basic);
    assert!(placed(&m, &ids).iter().all(|p| !p.1.starts_with("legend:")), "basic set unchanged");
}

/// A project numbered by the US National CAD Standard takes series numbers by sheet type in
/// sheet order (A-001 cover, A-1xx plans, A-2xx elevations, A-3xx sections, A-6xx schedules);
/// the options can set it back, and an unknown scheme is refused.
#[test]
fn an_ncs_project_numbers_its_sheets_by_series() {
    use super::dset::{NCS, NUMBERING_FIELD};
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, Sample::Office).unwrap();
    m.set_prop("project_info", 0, NUMBERING_FIELD, Some((rusqlite::types::Value::Text(NCS.into()), ""))).unwrap();
    let (_, ids) = make(&mut m, &opt(Stage::Construction));
    let sheets: Vec<(String, String)> = ids
        .iter()
        .map(|&i| (m.sheet(i).unwrap().number, m.sheet(i).unwrap().fields.get(DSET_FIELD).cloned().unwrap_or_default()))
        .collect();
    assert_eq!(sheets[0].0, "A-001", "{sheets:?}");
    let series = |k: &str| match k.split(':').next().unwrap() {
        "elevations" => '2',
        "sections" => '3',
        "enlarged" => '4',
        "details" => '5',
        "opening_types" | "schedules" => '6',
        _ => '1',
    };
    let mut last = String::new();
    for (n, k) in &sheets[1..] {
        let (pre, rest) = n.split_at(n.find('-').unwrap() + 1);
        assert!(rest.len() == 3 && rest.chars().all(|c| c.is_ascii_digit()), "{n} {k}");
        assert_eq!(rest.chars().next(), Some(series(k)), "{n} {k}");
        if pre == "A-" {
            assert!(*n > last, "{n} after {last}: {sheets:?}");
            last = n.clone();
        }
    }
    for k in ["plan", "elevations", "sections"] {
        assert!(sheets.iter().any(|s| s.1.starts_with(k)), "{k}: {sheets:?}");
    }
    let numbers: BTreeSet<&String> = sheets.iter().map(|s| &s.0).collect();
    assert_eq!(numbers.len(), sheets.len());
    let mut back = opt(Stage::Construction);
    back.stamp.insert(NUMBERING_FIELD.into(), "sequential".into());
    let p = with_ctx(&m, |ctx| plan_drawing_set(&m, &back, ctx)).unwrap();
    assert_eq!(p.plan.sheets[0].def.number, "A-1");
    assert_eq!(p.plan.sheets[1].def.number, "A-2");
    back.stamp.insert(NUMBERING_FIELD.into(), "roman".into());
    let e = with_ctx(&m, |ctx| plan_drawing_set(&m, &back, ctx)).err().expect("refused");
    assert!(e.0.contains("roman") && e.0.contains(NCS), "{}", e.0);
}

/// A few door and window types stand in the middle of the room above the title block, with
/// even margins, not in its top left corner over an empty band.
#[test]
fn opening_types_stand_in_the_middle_of_their_room() {
    use super::dset_blocks::CELL;
    let (l, t, r, b, st) = (25.0, 287.0, 410.0, 10.0, [230.0, 65.0]);
    for n in [1, 3, 5, 7] {
        let c = cells(l, t, r, b, st, n);
        let used = &c[..n];
        let x0 = used.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
        let x1 = used.iter().map(|p| p[0]).fold(f64::MIN, f64::max) + CELL[0];
        let y1 = used.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
        let y0 = used.iter().map(|p| p[1]).fold(f64::MAX, f64::min) - CELL[1];
        assert!(x0 >= l - 1e-9 && x1 <= r + 1e-9 && y1 <= t + 1e-9 && y0 >= st[1] - 1e-9, "{n}: {used:?}");
        assert!(((x0 - l) - (r - x1)).abs() < 1e-6, "{n}: left {} right {}", x0 - l, r - x1);
        assert!(((t - y1) - (y0 - st[1])).abs() < 1e-6, "{n}: top {} bottom {}", t - y1, y0 - st[1]);
    }
    assert_eq!(cells(l, t, r, b, st, usize::MAX).len(), cells(l, t, r, b, st, 1).len(), "room unchanged");
}

#[test]
fn the_cover_of_a_permit_set_holds_notes_building_data_and_totals() {
    let (m, _, ids) = sample(Sample::Block, Stage::Permit);
    let places: Vec<String> = ids.iter().flat_map(|&i| m.schedule_places(i).unwrap()).map(|p| p.1.schedule).collect();
    let has = |k: &str| places.iter().any(|p| super::dset::page_key(p).0.replace("~all", "") == k);
    for k in [NOTES, "building", "rooms#total", "doors#total", "windows#total", BUILDUPS] {
        assert!(has(k), "{k}: {places:?}");
    }
    assert!(!has(QUANTITIES), "quantities belong to the construction set: {places:?}");
    let n = rows(&m, "doors").unwrap().rows.len();
    let total = format!("{}: {n}", catalog("en")["dset.total"]);
    assert!(ids.iter().any(|&i| all_texts(&m, i).contains(&total)), "{total}");
}

#[test]
fn a_revision_is_issued_once_and_a_new_one_is_added() {
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, Sample::House).unwrap();
    let rev = |mark: &str| Some(Revision { mark: mark.into(), date: "2026-01-15".into(), description: "Issue".into(), author: "AB".into() });
    let o = DsetOptions { issue: rev("A"), ..opt(Stage::Permit) };
    let (_, ids) = make(&mut m, &o);
    let marks = |m: &Model, id: i64| -> Vec<String> { m.sheet_revision_rows(id).unwrap().into_iter().map(|r| r.mark).collect() };
    for &id in &ids {
        assert_eq!(marks(&m, id), ["A"]);
    }
    let (_, again) = make(&mut m, &o);
    assert_eq!(again, ids);
    assert_eq!(marks(&m, ids[0]), ["A"], "a second run does not issue it twice");
    make(&mut m, &DsetOptions { issue: rev("B"), ..o });
    assert_eq!(marks(&m, ids[0]), ["A", "B"]);
    let rep = with_ctx(&m, |ctx| check_set(&m, &ids, ctx)).unwrap();
    assert!(rep.overlaps.is_empty() && rep.outside.is_empty(), "the revisions have their place: {rep:?}");
}

/// Every way a set goes wrong is found, and by the code that names its fix.
#[test]
fn the_check_finds_what_was_broken() {
    let (mut m, _, ids) = sample(Sample::Office, Stage::Construction);
    let clean = codes(&audit(&m));
    let levels = super::dset::tag_levels(&m).unwrap();
    // a door loses its tag
    let tags = m.tags(levels[0]).unwrap();
    let t = tags.iter().find(|t| t.cat == TagCat::Door).expect("a tag");
    m.delete_tag(t.id).unwrap();
    // a room added later has no number, and outside the walls the plan has no label for it either
    let name = "Terrace";
    m.add_room(&ddc_model::RoomSpec { level: levels[0], name: name.into(), number: String::new(), point: (21.0, 2.0), height: 2.5 }).unwrap();
    // the sections leave their sheet, an empty sheet joins the set
    m.delete_sheet(sheet_of(&m, "sections")).unwrap();
    let cover = m.sheet(ids[0]).unwrap();
    let mut blank = ddc_model::SheetDef::new(&format!("{}-X", cover.number), "Blank");
    blank.fields.insert(DSET_FIELD.into(), "extra".into());
    m.add_sheet(&blank).unwrap();
    let r = audit(&m);
    let got = codes(&r);
    for k in ["room_tag", "opening_tag", "room_number", "ref_missing", "empty_sheet"] {
        assert!(got.contains(k) && !clean.contains(k), "{k}: {:?}", r.findings);
    }
    let f = r.findings.iter().find(|f| f.code == "room_number").expect("a finding");
    assert_eq!((f.count, f.fix()), (1, "create_drawing_set"));
    assert!(f.names[0].contains(name), "{:?}", f.names);
    // the fix the findings name repairs the set
    let (_, ids) = make(&mut m, &opt(Stage::Construction));
    let after = with_ctx(&m, |ctx| audit_set(&m, &ids, ctx, &mut |_, _| true)).unwrap();
    for k in ["room_tag", "opening_tag", "room_number", "ref_missing"] {
        assert!(!codes(&after).contains(k), "{k} after the fix: {:?}", after.findings);
    }
}

/// 3.06 m in 17 risers of 0.18 leave no room for a tread of 0.3: the sheet that shows the stair names
/// it once, one that is cropped to another place does not, and the repaired stair is not named.
#[test]
fn the_check_names_a_stair_that_cannot_be_built_and_leads_to_it() {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_level("L1", 0.0).unwrap();
    let b = m.add_level("L2", 2.9).unwrap();
    let spec = ddc_model::StairSpec { tread: Some(0.3), ..ddc_model::StairSpec::straight(a, b, (0.0, 0.0), 0.0) };
    let stair = m.add_stair(&spec).unwrap();
    let ids: Vec<i64> = [("1", None), ("2", Some([50.0, 50.0, 60.0, 60.0]))]
        .into_iter()
        .map(|(n, crop)| {
            let sheet = m.add_sheet(&SheetDef::new(n, "Plan")).unwrap();
            let view = ViewRef::Plan { level: a, cut: ddc_model::DEFAULT_CUT };
            m.add_viewport(&ViewportDef { sheet, view, scale: 50.0, center: (170.0, 170.0), crop, title: String::new() }).unwrap();
            sheet
        })
        .collect();
    let found = |m: &Model| {
        let r = with_ctx(m, |ctx| audit_set(m, &ids, ctx, &mut |_, _| true)).unwrap();
        r.findings.into_iter().filter(|f| f.names.iter().any(|n| n.contains("stair.broken"))).collect::<Vec<_>>()
    };
    assert!(found(&m).is_empty());
    m.update_level(b, "L2", 3.06).unwrap();
    let f = found(&m);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!((f[0].code, f[0].sheet.as_str(), f[0].count, f[0].element), ("build", "1", 1, Some(("stair", stair))));
    assert_eq!(f[0].names, [format!("tool.stair #{stair}: stair.broken")]);
    let said = with_ctx(&m, |ctx| check_set(&m, &ids, ctx)).unwrap().warnings;
    assert_eq!(said.iter().filter(|w| w.contains("stair.broken")).count(), 1, "{said:?}");
    let fixed = m.stair_repair(stair).unwrap().unwrap();
    m.update_stair(stair, &fixed).unwrap();
    assert!(found(&m).is_empty());
}

/// A door added to the model is missing from the parts of a schedule laid out before.
#[test]
fn rows_the_sheets_do_not_show_are_counted() {
    let (mut m, _, ids) = sample(Sample::House, Stage::Permit);
    let (sheet, place) = ids
        .iter()
        .find_map(|&i| m.schedule_places(i).unwrap().into_iter().find(|p| p.1.schedule.starts_with("doors")).map(|p| (i, p)))
        .expect("door schedule");
    let mut p = place.1;
    p.schedule = "doors#total@0-2".into();
    m.delete_schedule_place(place.0).unwrap();
    p.sheet = sheet;
    m.add_schedule_place(&p).unwrap();
    let r = audit(&m);
    let f = r.findings.iter().find(|f| f.code == "rows_missing").unwrap_or_else(|| panic!("{:?}", r.findings));
    let n = rows(&m, "doors").unwrap().rows.len() + 1;
    assert_eq!(f.count, n - 2, "{f:?}");
}

#[test]
fn the_check_stops_and_reports_its_progress() {
    let (m, _, ids) = sample(Sample::House, Stage::Permit);
    let mut seen = vec![];
    with_ctx(&m, |ctx| {
        audit_set(&m, &[], ctx, &mut |a, b| {
            seen.push((a, b));
            true
        })
    })
    .unwrap();
    assert_eq!(seen.first(), Some(&(0, ids.len())));
    assert_eq!(seen.last(), Some(&(ids.len(), ids.len())));
    assert!(with_ctx(&m, |ctx| audit_set(&m, &[], ctx, &mut |k, _| k < 1)).is_err(), "stopped");
}

#[test]
fn every_finding_has_words_in_every_bundled_language() {
    for l in ["en", "de", "es", "ar", "ja", "ru"] {
        let cat = catalog(l);
        for (code, fix) in FINDINGS {
            assert!(cat.get(&format!("dset.audit.{code}")).is_some_and(|t| !t.is_empty()), "{l} {code}");
            assert!(!fix.is_empty());
        }
    }
}

/// The ground floor is 1xx and the basement below it 0xx; axes come only when asked for.
#[test]
fn storeys_are_counted_from_the_ground_and_axes_can_be_declined() {
    let mut m = Model::open(":memory:").unwrap();
    let levels = sample_into(&mut m, Sample::House).unwrap();
    let cellar = m.add_level("Basement", -3.0).unwrap();
    let t: i64 = m.sql().query_row("SELECT min(id) FROM wall_type", [], |r| r.get(0)).unwrap();
    let corners = [(0.0, 0.0), (6.0, 0.0), (6.0, 5.0), (0.0, 5.0)];
    for k in 0..4 {
        m.add_wall(&ddc_model::WallSpec {
            a: corners[k],
            b: corners[(k + 1) % 4],
            level: cellar,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap();
    }
    m.add_room(&ddc_model::RoomSpec { level: cellar, name: "Store".into(), number: String::new(), point: (3.0, 2.5), height: 2.5 }).unwrap();
    let on = [cellar, levels[0], levels[1]];
    let n = m.unnumbered_rooms(&on).unwrap();
    assert_eq!(n, 9);
    m.tag_for_drawings_with(&on, &pfx(), false).unwrap();
    assert!(m.grids().unwrap().is_empty(), "no axes unless asked for");
    let first = |lv: i64| -> String {
        m.sql().query_row("SELECT min(number) FROM room WHERE level=?1", [lv], |r| r.get(0)).unwrap()
    };
    assert_eq!([first(cellar), first(levels[0]), first(levels[1])], ["001", "101", "201"]);
    assert_eq!(m.unnumbered_rooms(&on).unwrap(), 0);
}

/// A set without architecture keeps no section it has no sheet for, and its check asks for
/// nothing that making the set again would not bring.
#[test]
fn a_set_of_the_structure_or_the_services_alone_stores_no_loose_views_and_passes_its_check() {
    for d in ["structure", "services"] {
        let mut m = Model::open(":memory:").unwrap();
        sample_into(&mut m, Sample::Office).unwrap();
        let o = DsetOptions { disciplines: vec![d.into()], ..opt(Stage::Construction) };
        make(&mut m, &o);
        assert!(m.view_defs().unwrap().is_empty(), "{d}: {:?}", m.view_defs().unwrap());
        let r = audit(&m);
        assert!(r.findings.is_empty(), "{d}: {:?}", r.findings);
        assert!(kinds(&m).iter().all(|k| k == "cover" || k.starts_with("structure") || k.starts_with("service") || k == "schedules"));
    }
    // with architecture a section on no sheet is still found
    let (m, _, _) = sample(Sample::Office, Stage::Permit);
    assert!(!m.view_defs().unwrap().is_empty());
}

/// Fourteen bathrooms of fourteen sizes: twelve are drawn, the set says that two are not.
#[test]
fn wet_rooms_past_the_limit_are_named() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("Ground", 0.0).unwrap();
    let t = m.add_wall_type("W", &[LayerSpec { material: "brick".into(), thickness: 0.1 }]).unwrap();
    let mut xs = vec![0.0];
    for k in 0..14 {
        xs.push(xs[k] + 1.5 + 0.1 * k as f64);
    }
    let end = xs[14];
    let mut lines = vec![((0.0, 0.0), (end, 0.0)), ((end, 2.0), (0.0, 2.0))];
    lines.extend(xs.iter().map(|&x| ((x, 0.0), (x, 2.0))));
    let walls: Vec<ddc_model::WallSpec> = lines
        .into_iter()
        .map(|(a, b)| ddc_model::WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None })
        .collect();
    m.add_walls(&walls).unwrap();
    for w in xs.windows(2) {
        let point = ((w[0] + w[1]) / 2.0, 1.0);
        m.add_room(&ddc_model::RoomSpec { level: lv, name: "Bathroom".into(), number: String::new(), point, height: 2.5 }).unwrap();
    }
    let text = |k: &str| catalog("en").get(k).cloned().unwrap_or_else(|| k.to_string());
    assert_eq!(super::not_enlarged(&m, &[lv], &text).unwrap(), (12, 2));
    // a storey without a plan in the set has no part in the count
    assert_eq!(super::not_enlarged(&m, &[], &text).unwrap(), (0, 0));
    m.add_level("Roof", 3.0).unwrap();
    let (p, _) = make(&mut m, &opt(Stage::Construction));
    assert!(p.warnings.iter().any(|w| w.contains("12") && w.contains('2') && w.contains("wet rooms")), "{:?}", p.warnings);
    assert_eq!(super::set_levels(&m).unwrap(), [lv], "the empty storey is not in the set");
    let (p, _) = make(&mut m, &opt(Stage::Permit));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    // the storeys of a typical floor are all in it
    let (m, _, _) = sample(Sample::Block, Stage::Construction);
    assert_eq!(super::set_levels(&m).unwrap(), super::dset::tag_levels(&m).unwrap());
}

/// Data from open maps is printed with its source on every sheet; a project without it prints nothing extra.
#[test]
fn a_sheet_names_the_open_map_sources_of_its_project() {
    let (mut m, _, _) = sample(Sample::House, Stage::Permit);
    let sheet = sheet_of(&m, "roof");
    let credit = "\u{a9} OpenStreetMap contributors";
    assert!(!all_texts(&m, sheet).iter().any(|t| t.contains("OpenStreetMap")));
    let layer = ddc_model::SiteLayerNew {
        name: "map".into(),
        source: format!("{}.geojson", crate::site::web::MAP_SOURCE),
        src_crs: "EPSG:4326".into(),
        n_items: 0,
        data: r#"{"items":[]}"#.into(),
    };
    m.add_site_layer(&layer).unwrap();
    let texts = all_texts(&m, sheet);
    assert_eq!(texts.iter().filter(|t| t.as_str() == credit).count(), 1, "{texts:?}");
    // paper has no link to follow: the address of the licence is printed out
    assert!(texts.iter().any(|t| t == "ODbL, openstreetmap.org/copyright"), "{texts:?}");
    m.set_site_layer_visible(m.site_layers().unwrap()[0].id, false).unwrap();
    assert!(!all_texts(&m, sheet).iter().any(|t| t.contains("OpenStreetMap")));
}

/// The office turned by `deg`, with its construction set.
fn turned(deg: f64) -> (Model, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, Sample::Office).unwrap();
    turn(&mut m, deg).unwrap();
    let ids = make(&mut m, &opt(Stage::Construction)).1;
    (m, ids)
}

/// Whatever names another sheet leads to it, and every sheet is reached from the sheet list.
#[test]
fn every_reference_of_a_set_leads_to_a_sheet_of_it() {
    for s in Sample::ALL {
        let (m, _, ids) = sample(s, Stage::Construction);
        let index = super::SetIndex::of(&m, &ids).unwrap();
        let mut reached = BTreeSet::new();
        for id in &ids {
            let d = with_ctx(&m, |ctx| compose_sheet(&m, *id, ctx)).unwrap().drawing;
            for l in &d.links {
                assert!(ids.contains(&l.sheet) && index.target(l).is_some(), "{s:?}: {l:?}");
                let [x, y, w, h] = l.rect;
                assert!(x >= 0.0 && y >= 0.0 && x + w <= d.width && y + h <= d.height, "{s:?}: {l:?} leaves the sheet");
                if *id == ids[0] {
                    reached.insert(l.sheet);
                }
            }
        }
        assert_eq!(reached.len(), ids.len(), "{s:?}: the list leads to every sheet");
    }
}

/// A view says which sheet it is taken from: the number in its title is that of a sheet which
/// has the mark leading back to it.
#[test]
fn a_view_and_its_mark_name_each_other() {
    let (m, _, ids) = sample(Sample::Office, Stage::Construction);
    let links: BTreeMap<i64, Vec<super::SheetLink>> =
        ids.iter().map(|id| (*id, with_ctx(&m, |ctx| compose_sheet(&m, *id, ctx)).unwrap().drawing.links)).collect();
    for key in ["sections", "elevations", "enlarged", "details"] {
        let on = sheet_of(&m, key);
        let back: Vec<i64> = links[&on].iter().filter(|l| l.viewport.is_none()).map(|l| l.sheet).collect();
        assert_eq!(back.len(), m.viewports(on).unwrap().len(), "{key}: one way back per view");
        for b in back {
            assert!(links[&b].iter().any(|l| l.sheet == on && l.viewport.is_some()), "{key}: no mark on sheet {b}");
            assert!(all_texts(&m, on).contains(&m.sheet(b).unwrap().number), "{key}: the sheet is named");
        }
    }
}

#[test]
fn the_pdf_of_a_set_has_bookmarks_links_and_page_names() {
    let (m, _, ids) = sample(Sample::House, Stage::Construction);
    let bytes = with_ctx(&m, |ctx| export_sheets_pdf(&m, &ids, ctx)).unwrap();
    let t = String::from_utf8_lossy(&bytes);
    let dests: Vec<&str> = t.split("/Dests << ").nth(1).expect("places").split(" >>").next().unwrap().split("] ").collect();
    assert!(dests.len() >= ids.len());
    let links: Vec<&str> = t.split("/Subtype /Link").skip(1).map(|l| l.split("/Dest /").nth(1).unwrap().split_whitespace().next().unwrap()).collect();
    assert!(links.len() > ids.len(), "{} links", links.len());
    for l in links {
        assert!(dests.iter().any(|d| d.starts_with(&format!("/{l} ["))), "{l} leads nowhere");
    }
    let number = m.sheet(ids[1]).unwrap().number;
    let names = t.split("/PageLabels").nth(1).expect("page names");
    assert!(names.contains(&format!("1 << /P ({number}) >>")), "the second page is called by its sheet number");
}

/// On a plan of one subject no chain is repeated on the opposite side; everywhere the pieces of a chain add up to
/// its overall size, and the overall size is still there for both directions.
#[test]
fn the_chains_of_a_plan_add_up_and_a_subject_plan_repeats_none() {
    for s in Sample::ALL {
        let (m, _, _) = sample(s, Stage::Construction);
        for (id, key) in m.drawing_set_sheets().unwrap() {
            let def = m.sheet(id).unwrap();
            let content = super::Content::of(&def);
            if !(key.starts_with("plan:") || matches!(content, Some(super::Content::Roof | super::Content::Structure | super::Content::Foundation))) {
                continue;
            }
            let (_, v) = m.viewports(id).unwrap().remove(0);
            let mut d = super::set::view_drawing(&m, &v).unwrap();
            let text = |k: &str| k.to_string();
            match &content {
                Some(c) => super::dset_content::show(&m, c, &v.view, None, v.scale, &mut d, &text, super::LengthUnits::Metric).unwrap(),
                None => {}
            }
            let mut chains: BTreeMap<(Side, u8), Vec<(i64, i64)>> = BTreeMap::new();
            for p in &d.prims {
                if let ViewPrim::Dim { side, chain, a, b, value } = p {
                    if *chain < ddc_model::INNER_CHAIN {
                        let (s, t) = if matches!(side, Side::South | Side::North) { (a.0, b.0) } else { (a.1, b.1) };
                        assert!(((s - t).abs() - value).abs() < 1e-6, "{key}: the figure is the length");
                        let mm = |v: f64| (v * 1000.0).round() as i64;
                        chains.entry((*side, *chain)).or_default().push((mm(s.min(t)), mm(s.max(t))));
                    }
                }
            }
            for (a, b) in [(Side::South, Side::North), (Side::West, Side::East)] {
                let of = |s: Side| chains.iter().filter(move |c| c.0 .0 == s);
                for (_, x) in of(a) {
                    // a floor plan has its chains on all four sides, a plan of one subject on two
                    assert!(key.starts_with("plan:") || !of(b).any(|(_, y)| x == y), "{s:?} {key}: {x:?} on both sides");
                }
                let whole = of(a).flat_map(|c| c.1).map(|c| c.1 - c.0).max().unwrap_or(0);
                assert!(whole > 0, "{s:?} {key}: no overall size on {a:?}");
                for (at, c) in of(a).chain(of(b)) {
                    let mut c = c.clone();
                    c.sort_unstable();
                    assert!(c.windows(2).all(|w| w[0].1 == w[1].0), "{s:?} {key} {at:?}: {c:?} has a gap");
                    let sum: i64 = c.iter().map(|c| c.1 - c.0).sum();
                    assert_eq!(sum, c[c.len() - 1].1 - c[0].0, "{s:?} {key} {at:?}");
                    assert!(sum <= whole, "{s:?} {key} {at:?}: longer than the building");
                }
            }
        }
    }
}

/// Elevations and sections of a building that stands askew run along its own walls.
#[test]
fn a_turned_building_is_looked_at_square() {
    for deg in [30.0, -20.0, 75.0] {
        let (m, ids) = turned(deg);
        let upright = sample(Sample::Office, Stage::Construction).0;
        let size = |m: &Model, k: ViewKind| -> Vec<f64> {
            let mut v: Vec<f64> = m.view_defs().unwrap().iter().filter(|d| d.1.kind == k).map(|d| (d.1.b.0 - d.1.a.0).hypot(d.1.b.1 - d.1.a.1)).collect();
            v.sort_by(f64::total_cmp);
            v
        };
        for (_, d) in m.view_defs().unwrap() {
            let a = (d.b.1 - d.a.1).atan2(d.b.0 - d.a.0).to_degrees() - deg;
            assert!((a / 90.0 - (a / 90.0).round()).abs() < 1e-6, "{deg}: {} is off by {a}", d.name);
        }
        for k in [ViewKind::Elevation, ViewKind::Section] {
            let (a, b) = (size(&m, k), size(&upright, k));
            assert_eq!(a.len(), b.len());
            assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1.0), "{deg} {k:?}: {a:?} against {b:?}");
        }
        assert!(!ids.is_empty());
    }
}

/// Printed text is never smaller than the smallest height the drawing standard allows.
#[test]
fn no_text_of_a_set_is_too_small_to_read_on_paper() {
    for s in Sample::ALL {
        let (m, _, ids) = sample(s, Stage::Construction);
        for id in ids {
            for (_, x) in with_ctx(&m, |ctx| compose_sheet(&m, id, ctx)).unwrap().drawing.marks {
                if let Mark::Text { h, s: t, .. } = x {
                    assert!(h >= 1.8 - 1e-6, "{s:?} sheet {id}: \"{t}\" is {h} mm high");
                }
            }
        }
    }
}

/// The project has its own cell with the address, the kind of the document stays in its cell, and
/// only the outline of the title block is as heavy as the frame.
#[test]
fn the_title_block_names_the_project_and_is_ruled_lightly() {
    let mut m = Model::open(":memory:").unwrap();
    sample_into(&mut m, Sample::Office).unwrap();
    let mut i = m.project_info().unwrap();
    (i.name, i.address, i.checker) = ("North office".into(), "2 Harbour Road".into(), "C. Reed".into());
    m.set_project_info(&i).unwrap();
    make(&mut m, &opt(Stage::Construction));
    let id = sheet_of(&m, "plan:");
    let def = m.sheet(id).unwrap();
    let cell = |k: &str| super::stamp_cells("iso", &def.paper, true).unwrap().into_iter().find(|c| c.key == k).unwrap().rect;
    let d = with_ctx(&m, |ctx| compose_sheet(&m, id, ctx)).unwrap().drawing;
    let inside = |r: [f64; 4], want: &str| {
        d.marks.iter().any(|(_, x)| matches!(x, Mark::Text { pos, s, .. } if s == want
            && pos[0] > r[0] && pos[0] < r[0] + r[2] && pos[1] > r[1] && pos[1] < r[1] + r[3]))
    };
    assert!(inside(cell("project"), "North office, 2 Harbour Road"));
    assert!(inside(cell("checker"), "C. Reed"));
    assert!(inside(cell("format"), &def.paper));
    assert!(!inside(cell("document_type"), "North office"));
    let heavy = d.marks.iter().filter(|(_, x)| matches!(x, Mark::Line { layer, weight, .. } if *layer == super::STAMP && *weight > 0.5)).count();
    assert_eq!(heavy, 1, "the outline alone");
}

/// Terrain lines stop at the building, and the entrance has no dimension on its side.
#[test]
fn the_ground_does_not_run_through_the_building() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let (_, v) = m.viewports(sheet_of(&m, "site")).unwrap().remove(0);
    let ViewRef::Plan { level, .. } = v.view else { panic!("a plan") };
    let mut d = super::set::view_drawing(&m, &v).unwrap();
    super::dset_content::show(&m, &super::Content::Site, &v.view, None, v.scale, &mut d, &|k: &str| k.to_string(), super::LengthUnits::Metric).unwrap();
    let rings = m.storey_outlines(level).unwrap();
    let mut lines = 0;
    for p in &d.prims {
        if let ViewPrim::Edge { table: "toposolid", a, b, .. } = p {
            lines += 1;
            let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            assert!(!rings.iter().any(|r| super::dset_content::in_ring(mid, r)), "{a:?} {b:?}");
        }
    }
    assert!(lines > 4, "the plot and a contour are drawn");
    let sides: Vec<Side> = d.prims.iter().filter_map(|p| if let ViewPrim::Dim { side, .. } = p { Some(*side) } else { None }).collect();
    assert_eq!(sides.len(), 2, "each overall size once: {sides:?}");
    assert!(!sides.contains(&Side::West), "the entrance is on the west: {sides:?}");
}

type Box4 = [f64; 4];

fn clash(a: Box4, b: Box4) -> bool {
    a[0] < b[2] - 1e-6 && b[0] < a[2] - 1e-6 && a[1] < b[3] - 1e-6 && b[1] < a[3] - 1e-6
}

fn drawn(m: &Model, sheet: i64) -> super::SheetDrawing {
    with_ctx(m, |ctx| compose_sheet(m, sheet, ctx)).unwrap().drawing
}

/// Every text of a sheet that stands upright: the text, its layer and its box, mm.
fn upright_texts(d: &super::SheetDrawing) -> Vec<(String, usize, Box4)> {
    d.marks
        .iter()
        .filter_map(|(_, x)| match x {
            Mark::Text { s, layer, rot, .. } if *rot == 0.0 => Some((s.clone(), *layer, super::dset::mark_box(x))),
            _ => None,
        })
        .collect()
}

fn viewports_of(m: &Model, key: &str) -> Vec<ViewportDef> {
    let all = m.drawing_set_sheets().unwrap();
    all.into_iter().filter(|s| s.1.starts_with(key)).flat_map(|s| m.viewports(s.0).unwrap()).map(|v| v.1).collect()
}

/// The plans of a building turned on its plot are measured along the building: the same sizes and
/// axes as if it stood square to the sheet, and none along the sheet.
#[test]
fn a_turned_building_is_measured_along_its_sides() {
    let sizes = |m: &Model, turn: f64| -> (Vec<(u8, i64)>, Vec<String>) {
        let d = super::dset::raw_plan(m, super::dset::tag_levels(m).unwrap()[0]).unwrap();
        let (mut out, mut axes) = (vec![], vec![]);
        for p in &d.prims {
            let (a, b) = match p {
                ViewPrim::Dim { chain, a, b, value, .. } => {
                    out.push((*chain, (value * 2000.0).round() as i64));
                    (a, b)
                }
                ViewPrim::Grid { label, a, b, .. } => {
                    axes.push(label.clone());
                    (a, b)
                }
                _ => continue,
            };
            let off = ((b.1 - a.1).atan2(b.0 - a.0).to_degrees() - turn) / 90.0;
            assert!((off - off.round()).abs() < 1e-4, "{turn}: a line is {} degrees off the building", (off - off.round()) * 90.0);
        }
        out.sort_unstable();
        axes.sort();
        (out, axes)
    };
    let want = sizes(&sample(Sample::Office, Stage::Construction).0, 0.0);
    assert!(want.0.iter().filter(|d| d.0 < ddc_model::INNER_CHAIN).count() > 20);
    for deg in [30.0, -20.0] {
        assert_eq!(sizes(&turned(deg).0, deg), want, "{deg}");
    }
}

/// The names of a detail stand clear of each other, and no leader runs through a name.
#[test]
fn the_names_of_a_detail_never_lie_on_each_other() {
    for s in Sample::ALL {
        let (m, _, _) = sample(s, Stage::Construction);
        for v in viewports_of(&m, "details") {
            let mut d = super::set::view_drawing(&m, &v).unwrap();
            super::dset_content::show(&m, &super::Content::Detail, &v.view, v.crop, v.scale, &mut d, &|k| k.to_string(), super::LengthUnits::Metric).unwrap();
            let mm = v.scale / 1000.0;
            let names: Vec<(String, Box4, [(f64, f64); 2])> = d
                .prims
                .iter()
                .filter_map(|p| {
                    let ViewPrim::Tag { tag } = p else { return None };
                    // set from the left edge of its column
                    let (w, h) = super::tag_half(tag.cat, std::slice::from_ref(&tag.text.mark), 2.5);
                    let left = tag.head.0 - super::dset_content::note_half(&tag.text.mark) * mm;
                    let b = [left, tag.head.1 - h * mm, left + 2.0 * w * mm, tag.head.1 + h * mm];
                    let from = (tag.anchor.0.clamp(b[0], b[2]), tag.anchor.1.clamp(b[1], b[3]));
                    Some((tag.text.mark.clone(), b, [from, tag.anchor]))
                })
                .collect();
            assert!(names.len() >= 2, "{} {}: {names:?}", s.key(), v.title);
            for (i, a) in names.iter().enumerate() {
                for (k, b) in names.iter().enumerate() {
                    assert!(k <= i || !clash(a.1, b.1), "{} {}: {} lies on {}", s.key(), v.title, a.0, b.0);
                    assert!(k == i || !super::dset_notes::hits((a.2[0], a.2[1]), b.1), "{} {}: the leader of {} runs through {}", s.key(), v.title, a.0, b.0);
                }
            }
        }
    }
}

/// A figure too wide for its size stands beside it, not on the lines that end it.
#[test]
fn a_narrow_layer_has_its_figure_beside_it() {
    let (m, _, _) = sample(Sample::House, Stage::Construction);
    let d = drawn(&m, sheet_of(&m, "details"));
    let ends: Vec<Box4> = d
        .marks
        .iter()
        .filter(|(_, x)| matches!(x, Mark::Line { layer, pts, closed: false, .. } if *layer == super::DIMS && pts.len() == 2 && (pts[0][0] - pts[1][0]).abs() < 1e-6))
        .map(|(_, x)| super::dset::mark_box(x))
        .collect();
    let narrow: Vec<Box4> = upright_texts(&d).into_iter().filter(|t| t.0 == "15" && t.1 == super::DIMS).map(|t| t.2).collect();
    assert!(narrow.len() >= 4 && !ends.is_empty(), "{} figures", narrow.len());
    for t in narrow {
        assert!(!ends.iter().any(|e| e[0] > t[0] + 0.1 && e[0] < t[2] - 0.1 && e[1] < t[3] && e[3] > t[1]), "{t:?}");
    }
}

/// The size of a whole wall is read beside the lines of its layers, not on them, and a level is
/// named only where nothing is drawn under the name.
#[test]
fn figures_of_a_detail_stand_off_the_cut_lines() {
    let mut whole = 0;
    for s in [Sample::House, Sample::Office] {
        let (m, _, _) = sample(s, Stage::Construction);
        let d = drawn(&m, sheet_of(&m, "details"));
        let cuts: Vec<Box4> = d
            .marks
            .iter()
            .filter_map(|(_, x)| match x {
                Mark::Line { layer, pts, closed, .. } if *layer == super::CUT => {
                    let n = pts.len();
                    Some((0..if *closed { n } else { n - 1 }).map(|i| [pts[i], pts[(i + 1) % n]]).collect::<Vec<_>>())
                }
                _ => None,
            })
            .flatten()
            .filter(|l| (l[0][0] - l[1][0]).abs() < 1e-6)
            .map(|l| [l[0][0], l[0][1].min(l[1][1]), l[0][0], l[0][1].max(l[1][1])])
            .collect();
        assert!(cuts.len() >= 6, "{}", cuts.len());
        for t in upright_texts(&d) {
            let figure = t.1 == super::DIMS && t.0 == "365";
            if figure || t.1 == super::LEVELS {
                let on = cuts.iter().any(|e| e[0] > t.2[0] && e[0] < t.2[2] && e[1] < t.2[3] && e[3] > t.2[1]);
                assert!(!on, "{} stands on a cut line, {}", t.0, s.key());
                whole += figure as usize;
            }
        }
    }
    assert!(whole >= 4, "{whole}");
}

/// The lines of a detail tell what they bound: the contour of what carries, layers, thin layers
/// and hatches each have a weight of their own.
#[test]
fn a_detail_draws_each_role_in_its_own_weight() {
    for s in [Sample::House, Sample::Office] {
        let (m, _, _) = sample(s, Stage::Construction);
        let d = drawn(&m, sheet_of(&m, "details"));
        let of = |want: &[usize]| -> BTreeSet<i64> {
            d.marks
                .iter()
                .filter_map(|(vp, x)| match x {
                    Mark::Line { weight, layer, .. } if vp.is_some() && want.contains(layer) => Some((weight * 100.0).round() as i64),
                    _ => None,
                })
                .collect()
        };
        let cut = of(&[super::CUT]);
        assert_eq!(cut, BTreeSet::from([18, 25, 50]), "{}: weights of the cut lines", s.key());
        assert_eq!(of(&[super::HATCH, super::DIMS]), BTreeSet::from([13]), "{}", s.key());
    }
}

/// Every cut line of a detail ends on the break line at the latest, and no line runs inside a
/// body: on its two sides are different parts, or a part and nothing.
#[test]
fn the_cut_of_a_detail_ends_at_its_break_and_bodies_are_whole() {
    for s in Sample::ALL {
        let (m, _, _) = sample(s, Stage::Construction);
        let d = drawn(&m, sheet_of(&m, "details"));
        let top = |vp: usize, on: usize| {
            d.marks
                .iter()
                .filter(|(v, _)| *v == Some(vp))
                .filter_map(|(_, x)| match x {
                    Mark::Line { pts, layer, .. } if *layer == on => Some(pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max)),
                    _ => None,
                })
                .fold(f64::NEG_INFINITY, f64::max)
        };
        // the notch of a break line reaches 2.5 mm over it
        // at the base and at a floor the wall goes on above, at the top it ends
        for vp in 0..viewports_of(&m, "details").len() - 1 {
            let (cut, notch) = (top(vp, super::CUT), top(vp, super::BEYOND));
            assert!((notch - 2.5 - cut).abs() < 0.05, "{} {vp}: cut to {cut}, broken at {}", s.key(), notch - 2.5);
        }
        for v in viewports_of(&m, "details") {
            let d = super::set::view_drawing(&m, &v).unwrap();
            let j = ddc_model::cut_join::join(&d.prims);
            let parts: Vec<&ViewPrim> = j.prims.iter().filter(|p| matches!(p, ViewPrim::SectionCut { .. })).collect();
            let at = |q: (f64, f64)| -> Vec<(i64, &str)> {
                let hold = |p: &&&ViewPrim| match p {
                    ViewPrim::SectionCut { rings, holes, .. } => super::dset_content::in_ring(q, rings) && !holes.iter().any(|h| super::dset_content::in_ring(q, h)),
                    _ => false,
                };
                parts.iter().filter(hold).filter_map(|p| match p {
                    ViewPrim::SectionCut { element, material, .. } => Some((*element, material.as_str())),
                    _ => None,
                }).collect()
            };
            let c = v.crop.unwrap();
            for l in j.lines.iter().flatten() {
                for w in l.pts.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    let (n, mid) = ((b.0 - a.0).hypot(b.1 - a.1), ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0));
                    if n < 0.02 || mid.0 < c[0] || mid.0 > c[2] || mid.1 < c[1] || mid.1 > c[3] {
                        continue;
                    }
                    let o = (-(b.1 - a.1) / n * 0.002, (b.0 - a.0) / n * 0.002);
                    let (p, q) = (at((mid.0 + o.0, mid.1 + o.1)), at((mid.0 - o.0, mid.1 - o.1)));
                    assert!(p.len() <= 1 && q.len() <= 1, "{}: bodies overlap at {mid:?}: {p:?} {q:?}", s.key());
                    assert!(p != q, "{}: a line inside {p:?} at {mid:?}", s.key());
                }
            }
        }
    }
}

/// The names of a detail stand on no contour, without frames, and their leaders end in a dot.
#[test]
fn the_names_of_a_detail_stand_on_no_contour() {
    for s in Sample::ALL {
        let (m, _, _) = sample(s, Stage::Construction);
        let d = drawn(&m, sheet_of(&m, "details"));
        let cuts: Vec<((f64, f64), (f64, f64))> = d
            .marks
            .iter()
            .filter_map(|(_, x)| match x {
                Mark::Line { layer, pts, closed, .. } if *layer == super::CUT => {
                    let n = pts.len();
                    Some((0..if *closed { n } else { n - 1 }).map(|i| (pts[i], pts[(i + 1) % n])).map(|(a, b)| ((a[0], a[1]), (b[0], b[1]))).collect::<Vec<_>>())
                }
                _ => None,
            })
            .flatten()
            .collect();
        let names: Vec<_> = upright_texts(&d).into_iter().filter(|t| t.1 == super::TAGS).collect();
        assert!(names.len() >= 15, "{}: {}", s.key(), names.len());
        for t in &names {
            assert!(!cuts.iter().any(|l| super::dset_notes::hits(*l, t.2)), "{}: {} stands on a contour", s.key(), t.0);
        }
        let on_tags = |f: &dyn Fn(&Mark) -> bool| d.marks.iter().filter(|(v, x)| v.is_some() && f(x)).count();
        assert_eq!(on_tags(&|x| matches!(x, Mark::Line { layer, closed: true, .. } if *layer == super::TAGS)), 0, "{}: frames", s.key());
        assert_eq!(on_tags(&|x| matches!(x, Mark::Fill { layer, .. } if *layer == super::TAGS)), names.len(), "{}: a dot for a name", s.key());
    }
}

/// The sizes of the footings stand clear of each other and of the pads.
#[test]
fn footing_sizes_stand_clear_of_the_pads() {
    for (m, name) in [(sample(Sample::Office, Stage::Construction).0, "office"), (sample(Sample::Hall, Stage::Construction).0, "hall"), (turned(30.0).0, "turned")] {
        let level = super::dset::tag_levels(&m).unwrap()[0];
        let v = viewports_of(&m, "structure:foundation").remove(0);
        let d = shown(&m, level, &super::Content::Foundation);
        let pads: Vec<((f64, f64), (f64, f64))> = d
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Edge { table: "iso_footing", a, b, .. } => Some((*a, *b)),
                _ => None,
            })
            .collect();
        let sizes: Vec<(String, Box4)> = d
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Anno { item } => match &item.shape {
                    AnnoShape::Text(t) if t.rot_deg == 0.0 => {
                        let w = t.text.lines().map(|l| super::text_width(l, 2.5)).fold(0.0, f64::max) * 0.1 / 2.0;
                        Some((t.text.clone(), [t.pos.0 - w, t.pos.1 - 0.62, t.pos.0 + w, t.pos.1]))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert!(sizes.iter().filter(|s| s.0.matches(" x ").count() == 2).count() >= 4, "{name} at 1:{}: {sizes:?}", v.scale);
        for (i, a) in sizes.iter().enumerate() {
            assert!(!sizes[i + 1..].iter().any(|b| clash(a.1, b.1)), "{name}: {} lies on another size", a.0);
            assert!(!pads.iter().any(|p| super::dset_notes::hits(*p, a.1)), "{name}: {} lies on a pad", a.0);
        }
    }
}

/// A room label of a ceiling plan, wider for its finish, still stands inside its room.
#[test]
fn ceiling_labels_stay_in_their_rooms() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let mut seen = 0;
    for level in super::dset::tag_levels(&m).unwrap() {
        let d = shown(&m, level, &super::Content::Ceiling);
        for p in &d.prims {
            let ViewPrim::RoomTag { room, pos, name, number, .. } = p else { continue };
            // as tall as the sheet sets it at 1:100
            let th = super::weights("iso", 100.0).unwrap().tag;
            let w = [name, number].map(|s| super::text_width(s, th)).into_iter().fold(0.0, f64::max) * 0.1 / 2.0;
            let rings = m.room_quantities(*room).unwrap().unwrap().rings;
            let (low, high) = (-2.4 * th * 0.1, 1.5 * th * 0.1);
            for c in [(-w, low), (w, low), (w, high), (-w, high)] {
                let q = (pos.0 + c.0, pos.1 + c.1);
                assert!(super::dset_content::in_ring(q, &rings[0]), "{name}, {number} leaves its room");
            }
            seen += 1;
        }
    }
    assert!(seen >= 14, "{seen}");
}

/// The ceiling plan draws the joints of a ceiling laid out in tiles, and only of such a ceiling.
#[test]
fn the_ceiling_plan_shows_the_tile_joints() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let slab_type = m.add_slab_type("Tiles", &[LayerSpec { material: "Mineral".into(), thickness: 0.02 }]).unwrap();
    let outer = vec![(0.0, 0.0), (1.8, 0.0), (1.8, 1.2), (0.0, 1.2)];
    let id = m.add_ceiling(&ddc_model::CeilingSpec { level, slab_type, height: 2.7, outer, holes: vec![] }).unwrap();
    let edges = |m: &Model| shown(m, level, &super::Content::Ceiling).count(|p| matches!(p, ViewPrim::Edge { table: "ceiling", .. }));
    let plain = edges(&m);
    let g = ddc_model::CeilingGrid { module: (0.6, 0.6), origin: (0.0, 0.0), angle: 0.0 };
    m.set_ceiling_grid(id, Some(&g)).unwrap();
    let joints = m.ceiling_tiles(id).unwrap().unwrap().lines.len();
    assert!(joints >= 3, "two joints across and one along");
    assert_eq!(edges(&m), plain + joints);
}

/// The heights of an elevation, the marks of its levels among them, are read apart.
#[test]
fn the_heights_of_an_elevation_stand_apart() {
    for m in [sample(Sample::Block, Stage::Construction).0, turned(30.0).0] {
        for (id, _) in m.drawing_set_sheets().unwrap().into_iter().filter(|s| s.1.starts_with("elevations")) {
            let t: Vec<_> = upright_texts(&drawn(&m, id)).into_iter().filter(|t| t.1 == super::LEVELS).collect();
            for (i, a) in t.iter().enumerate() {
                for b in &t[i + 1..] {
                    assert!(!clash(a.2, b.2), "{} lies on {}", a.0, b.0);
                }
            }
        }
    }
}

/// A part of a plan drawn larger shows only the sizes that are whole in it.
#[test]
fn an_enlarged_part_has_no_size_cut_by_its_edge() {
    let (m, _, _) = sample(Sample::Block, Stage::Construction);
    let mut sizes = 0;
    for v in viewports_of(&m, "enlarged") {
        let (c, mut d) = (v.crop.unwrap(), super::set::view_drawing(&m, &v).unwrap());
        super::dset_content::show(&m, &super::Content::Enlarged, &v.view, v.crop, v.scale, &mut d, &|k| k.to_string(), super::LengthUnits::Metric).unwrap();
        for p in &d.prims {
            let ViewPrim::Dim { a, b, value, .. } = p else { continue };
            assert!([a, b].iter().all(|q| q.0 >= c[0] && q.0 <= c[2] && q.1 >= c[1] && q.1 <= c[3]), "{}: {value} runs out", v.title);
            sizes += 1;
        }
    }
    assert!(sizes > 0);
}

/// The cover opens with the project in large letters over the tables, and a table that has room
/// in one column is not cut in two.
#[test]
fn the_cover_opens_with_the_project() {
    let mut m = sample(Sample::House, Stage::Construction).0;
    let mut i = m.project_info().unwrap();
    (i.name, i.address, i.client, i.number) = ("North house".into(), "2 Harbour Road".into(), "K. Lund".into(), "2026-17".into());
    m.set_project_info(&i).unwrap();
    let cover = sheet_of(&m, "cover");
    let d = drawn(&m, cover);
    let tops: Vec<f64> = m.schedule_places(cover).unwrap().iter().map(|p| p.1.pos.1).collect();
    let top = tops.iter().copied().fold(0.0, f64::max);
    let find = |s: &str| upright_texts(&d).into_iter().find(|t| t.0.contains(s) && t.2[1] > top).unwrap_or_else(|| panic!("no {s} over the tables"));
    let name = find("North house");
    assert!(name.2[3] - name.2[1] > 8.0, "{:?}", name.2);
    for s in ["2 Harbour Road", "K. Lund", "2026-17"] {
        assert!(find(s).2[3] < name.2[1], "{s} is under the name");
    }
    for s in Sample::ALL {
        let (m, _, ids) = sample(s, Stage::Construction);
        for p in ids.iter().flat_map(|&id| m.schedule_places(id).unwrap()) {
            if let (key, Some(r)) = super::dset::page_key(&p.1.schedule) {
                assert!(r.len() > 24 || r.start > 0 || !key.starts_with("building"), "{}: {} is cut", s.key(), p.1.schedule);
            }
        }
    }
}

/// Four views that take two rows stand two by two.
#[test]
fn the_elevations_of_a_house_stand_in_even_rows() {
    let v = viewports_of(&sample(Sample::House, Stage::Construction).0, "elevations");
    assert_eq!(v.len(), 4);
    let mut rows: BTreeMap<i64, usize> = BTreeMap::new();
    let mid = v.iter().map(|v| v.center.1).sum::<f64>() / 4.0;
    for v in &v {
        *rows.entry(i64::from(v.center.1 > mid)).or_default() += 1;
    }
    assert_eq!(rows.into_values().collect::<Vec<_>>(), [2, 2]);
}

/// On the plan of a service the names of the rooms stand beside its runs, not on them.
#[test]
fn room_names_stand_off_the_runs_of_a_service() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let level = super::dset::tag_levels(&m).unwrap()[0];
    let d = shown(&m, level, &super::Content::Service("duct".into()));
    let runs: Vec<((f64, f64), (f64, f64))> = d
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Edge { table: "mep_run", a, b, .. } => Some((*a, *b)),
            _ => None,
        })
        .collect();
    let walls = super::declutter::cut_edges(&d.prims, &|p| [p.0 * 10.0, p.1 * 10.0]);
    let mut seen = 0;
    for p in &d.prims {
        let ViewPrim::Tag { tag } = p else { continue };
        // in as many lines as the sheet sets it
        let th = super::weights("iso", 100.0).unwrap().tag;
        let (words, _) = super::declutter::tag_words(tag, "m\u{b2}", ".", false, th, [tag.head.0 * 10.0, tag.head.1 * 10.0], &walls);
        let (w, h) = super::tag_half(TagCat::Room, &words, th);
        let ddc_model::TagHost::Room(room) = tag.spec.host else { panic!("{words:?}") };
        let rings = m.room_quantities(room).unwrap().unwrap().rings;
        for c in [(-w, -h), (w, -h), (w, h), (-w, h)] {
            assert!(super::dset_content::in_ring((tag.head.0 + c.0 * 0.1, tag.head.1 + c.1 * 0.1), &rings[0]), "{words:?} leaves its room");
        }
        let b = [tag.head.0 - w * 0.1, tag.head.1 - h * 0.1, tag.head.0 + w * 0.1, tag.head.1 + h * 0.1];
        assert!(!runs.iter().any(|r| super::dset_notes::hits(*r, b)), "{words:?} lies on a duct");
        seen += 1;
    }
    assert!(seen >= 7 && !runs.is_empty(), "{seen} rooms");
}

/// The dot of a name lies in the layer it names, where that layer is seen: not in the footing
/// that runs through a floor, nor in the roof over a wall.
#[test]
fn every_name_of_a_detail_points_into_its_layer() {
    for s in Sample::ALL {
        let (m, _, _) = sample(s, Stage::Construction);
        let mut seen = 0;
        for v in viewports_of(&m, "details") {
            let mut d = super::set::view_drawing(&m, &v).unwrap();
            super::dset_content::show(&m, &super::Content::Detail, &v.view, v.crop, v.scale, &mut d, &|k| match k {
                "cmd.arch.stair" => "[stair]".into(),
                _ => k.to_string(),
            }, super::LengthUnits::Metric)
            .unwrap();
            let whole = ddc_model::cut_join::join(&d.prims).prims;
            let at = |prims: &[ViewPrim], q: (f64, f64), of: &dyn Fn(&str, &str) -> bool| {
                prims.iter().any(|p| match p {
                    ViewPrim::SectionCut { table, material, rings, holes, .. } => {
                        of(table, material) && super::dset_content::in_ring(q, rings) && !holes.iter().any(|h| super::dset_content::in_ring(q, h))
                    }
                    _ => false,
                })
            };
            for p in &d.prims {
                let ViewPrim::Tag { tag } = p else { continue };
                if !super::dset_content::is_note(tag) {
                    continue;
                }
                let name = &tag.text.mark;
                let own = |t: &str, m: &str| {
                    let m = super::dset_content::material_name(m);
                    *name == format!("[{t}]") || *name == m || name.starts_with(&format!("{m} "))
                };
                assert!(at(&whole, tag.anchor, &own), "{} {}: {name} points at {:?}", s.key(), v.title, tag.anchor);
                if !name.contains(" x ") {
                    assert!(!at(&whole, tag.anchor, &|t, _| t.contains("footing")), "{} {}: {name} points into the footing", s.key(), v.title);
                } else {
                    assert!(at(&whole, tag.anchor, &|t, _| t.contains("footing")), "{} {}: {name} points past the footing", s.key(), v.title);
                }
                seen += 1;
            }
            // a part that is no layer of the junction is named too, wherever it can be seen
            let c = v.crop.unwrap();
            for p in &whole {
                let ViewPrim::SectionCut { table, rings, .. } = p else { continue };
                // by a grid over the detail: 50 cm2 of it or more are in sight
                let grid = |i: usize, k: usize| c[k] + (c[k + 2] - c[k]) * (i as f64 + 0.5) / 60.0;
                let hits = (0..3600).filter(|i| super::dset_content::in_ring((grid(i % 60, 0), grid(i / 60, 1)), rings)).count();
                let sight = hits as f64 * (c[2] - c[0]) * (c[3] - c[1]) / 3600.0;
                if !["wall", "slab", "roof", "toposolid"].contains(table) && sight > 0.005 {
                    let own = |t: &str, _: &str| t == *table;
                    let named = d.prims.iter().any(|p| matches!(p, ViewPrim::Tag { tag } if super::dset_content::is_note(tag) && at(&whole, tag.anchor, &own)));
                    assert!(named, "{} {}: a {table} has no name", s.key(), v.title);
                }
            }
        }
        assert!(seen >= 10, "{}: {seen} names", s.key());
    }
}

/// In a section what is cut and carries stands out by a close hatch, with no fill; in a detail
/// concrete shows its stones.
#[test]
fn the_carrying_parts_of_a_section_have_a_tone() {
    let (m, _, _) = sample(Sample::Office, Stage::Construction);
    let d = drawn(&m, sheet_of(&m, "sections"));
    assert_eq!(d.marks.iter().filter(|(_, x)| matches!(x, Mark::Fill { layer, .. } if *layer == super::CUT)).count(), 0, "a cut is filled");
    // where the 45 degree lines cross the vertical through the origin, sorted: neighbours of one part
    let mut at: Vec<i64> = d
        .marks
        .iter()
        .filter_map(|(_, x)| match x {
            Mark::Line { layer, pts, .. } if *layer == super::HATCH && pts.len() == 2 => {
                let (dx, dy) = (pts[1][0] - pts[0][0], pts[1][1] - pts[0][1]);
                ((dx - dy).abs() < 1e-6 && dx.abs() > 0.5).then(|| ((pts[0][1] - pts[0][0]) * 1000.0).round() as i64)
            }
            _ => None,
        })
        .collect();
    at.sort_unstable();
    at.dedup();
    // 0.7 mm apart is 0.99 mm along the vertical
    let close = at.windows(2).filter(|w| w[1] - w[0] <= 1000).count();
    assert!(close >= 100, "{close} of {} lines stand close", at.len());
    let d = drawn(&m, sheet_of(&m, "details"));
    let stones = d.marks.iter().filter(|(_, x)| matches!(x, Mark::Line { layer, closed: true, pts, .. } if *layer == super::HATCH && pts.len() == 3)).count();
    assert!(stones >= 20, "{stones} stones in the concrete");
}

/// The sizes of a wall stand over its break line, on no hatch and no layer, and a narrow one on
/// a line of its own beside the wall.
#[test]
fn the_sizes_of_a_detail_stand_off_the_cut() {
    for s in [Sample::House, Sample::Office] {
        let (m, _, _) = sample(s, Stage::Construction);
        let d = drawn(&m, sheet_of(&m, "details"));
        let drawn_on: Vec<Box4> = d
            .marks
            .iter()
            .filter(|(vp, x)| {
                vp.is_some() && matches!(x, Mark::Line { layer, .. } | Mark::Fill { layer, .. } if [super::CUT, super::HATCH].contains(layer))
            })
            .map(|(_, x)| super::dset::mark_box(x))
            .collect();
        let sizes: Vec<_> = upright_texts(&d).into_iter().filter(|t| t.1 == super::DIMS).collect();
        assert!(sizes.len() >= 15, "{}: {}", s.key(), sizes.len());
        for t in &sizes {
            assert!(!drawn_on.iter().any(|b| clash(*b, t.2)), "{}: {} stands on the cut", s.key(), t.0);
        }
    }
}

/// What runs on past a detail is broken off at every side it leaves by.
#[test]
fn a_detail_is_broken_off_wherever_its_cut_goes_on() {
    let part = |b: [f64; 4]| ViewPrim::SectionCut {
        table: "roof",
        element: 1,
        material: "wood".into(),
        rings: vec![(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])],
        holes: vec![],
    };
    // it ends at the edge itself, runs over it, or ends well inside
    for (right, broken) in [(1.0, true), (1.4, true), (0.9, false)] {
        let lines = super::dset_content::break_lines(&[part([0.3, 0.4, right, 0.6])], [0.0, 0.0, 1.0, 1.0], 0.005);
        assert_eq!(!lines.is_empty(), broken, "{right}: {lines:?}");
    }
}

/// An axis the building has moved away from stays on every sheet: the check names it.
#[test]
fn an_axis_no_wall_or_column_holds_is_named() {
    let (mut m, _, _) = sample(Sample::House, Stage::Construction);
    assert!(!codes(&audit(&m)).contains("axis_loose"), "{:?}", audit(&m).findings);
    m.add_grid(&ddc_model::GridSpec::line("Z", (1000.0, 0.0), (1000.0, 10.0))).unwrap();
    let r = audit(&m);
    let f = r.findings.iter().find(|f| f.code == "axis_loose").expect("the axis is named");
    assert_eq!(f.names, ["Z"]);
}

#[test]
fn an_axis_held_by_a_curtain_wall_an_arc_wall_or_a_beam_is_not_loose() {
    let mut m = Model::open(":memory:").unwrap();
    for (name, a, b) in [("C", (20.0, -1.0), (20.0, 9.0)), ("R", (40.0, -1.0), (40.0, 9.0)), ("B", (-1.0, 30.0), (6.0, 30.0)), ("Z", (60.0, -1.0), (60.0, 9.0))] {
        m.add_grid(&ddc_model::GridSpec::line(name, a, b)).unwrap();
    }
    // the rows only: the audit reads them, and they name no types to build from
    for q in [
        "INSERT INTO curtain_wall(level,name,ax,ay,bx,by,bulge,base_offset,height,ugrid,vgrid,mullion_in,mullion_border) VALUES(1,'c',20,0,20,8,0,0,3,'','','','')",
        "INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height,bulge) VALUES(1,1,40,0,40,8,0,3,0.5)",
        "INSERT INTO beam(level,mtype,ax,ay,az,bx,by,bz,bulge,yjust,zjust,rotation,start_ext,end_ext,join_start,join_end) VALUES(1,1,0,30,3,5,30,3,0,0,0,0,0,0,'','')",
    ] {
        m.sql().execute(q, []).unwrap();
    }
    assert_eq!(super::dset_audit::loose_axes(&m).unwrap(), ["Z"]);
}

#[test]
fn the_axes_of_a_turned_building_are_checked_along_its_sides() {
    let mut m = Model::open(":memory:").unwrap();
    let at = |x: f64, y: f64| ddc_model::views_axes::turned((x, y), 0.5);
    let ((ax, ay), (bx, by)) = (at(0.0, 0.0), at(0.0, 8.0));
    let q = "INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height,bulge) VALUES(1,1,?1,?2,?3,?4,0,3,0)";
    m.sql().execute(q, [ax, ay, bx, by]).unwrap();
    for (name, x) in [("H", 0.0), ("Z", 60.0)] {
        m.add_grid(&ddc_model::GridSpec::line(name, at(x, -1.0), at(x, 9.0))).unwrap();
    }
    assert_eq!(super::dset_audit::loose_axes(&m).unwrap(), ["Z"]);
}

/// Walls drawn above their trimmed tops do not make the building higher, and the building data on
/// the sheet and the description give one height.
#[test]
fn the_building_height_ends_at_the_built_walls() {
    use super::report::Fact;
    use super::report_facts::{description, Facts};
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    for i in 0..4 {
        let s = ddc_model::WallSpec { a: p[i], b: p[(i + 1) % 4], level, base_offset: 0.0, height: 9.0, wall_type, offset0: None };
        let w = m.add_wall(&s).unwrap();
        let top = if i % 2 == 0 { vec![(0.0, 3.0), (10.0, 3.0)] } else { vec![(0.0, 3.0), (4.0, 5.8), (8.0, 3.0)] };
        m.set_wall_top_profile(w, Some(&top)).unwrap();
    }
    let t = with_ctx(&m, |ctx| block(&m, super::dset_blocks::BUILDING, ctx)).unwrap().unwrap();
    let h = t.rows.iter().find(|r| r[0] == "Height").map(|r| r[1].clone());
    assert_eq!(h.as_deref(), Some("5800"));
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let given = ddc_model::DocTexts::default();
    let all = description(&Facts::new(&m, &given, super::LengthUnits::Metric, &text)).unwrap();
    let row = all.iter().flat_map(|s| &s.1).find(|r| r.id == "building.height").expect("height row");
    assert!(matches!(&row.fact, Fact::Known(v) if v.starts_with("5.8")), "{:?}", row.fact);
}

/// A storey without rooms has no area, not minus none.
#[test]
fn a_storey_without_rooms_has_no_minus_zero() {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("Ground", 0.0).unwrap();
    let cat = catalog("en");
    let t = super::dset_area::areas(&m, &|k| cat.get(k).cloned().unwrap_or_else(|| k.to_string()), super::LengthUnits::Metric).unwrap();
    assert!(t.rows.iter().any(|r| r.iter().any(|c| c == "0.00")), "{:?}", t.rows);
    assert!(t.rows.iter().flatten().all(|c| c != "-0.00"), "{:?}", t.rows);
}

/// The gables of a house reach above the roof level: that is no storey to plan.
#[test]
fn a_level_that_only_carries_the_roof_has_no_floor_plan() {
    let (m, _, _) = sample(Sample::House, Stage::Construction);
    let roof = m.level_list().unwrap().last().unwrap().clone();
    assert!(!m.level_is_storey(roof.0).unwrap(), "{}", roof.1);
    assert!(!super::set_levels(&m).unwrap().contains(&roof.0), "{}", roof.1);
}

/// A room left out by its name is listed by every schedule and fact of areas.
#[test]
fn every_area_output_names_the_rooms_it_leaves_out() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let c = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
    for k in 0..4 {
        m.add_room_sep(&ddc_model::SepSpec { level, a: c[k], b: c[(k + 1) % 4] }).unwrap();
    }
    m.add_room(&ddc_model::RoomSpec { level, name: "Void".into(), number: "7".into(), point: (2.0, 1.0), height: 3.0 })
        .unwrap();
    m.add_area_scheme("Rent").unwrap();
    let cat = catalog("en");
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let label = text("area_scheme.not_counted");
    let names = |t: &Table| t.rows.iter().any(|r| r.iter().any(|c| c.contains(&label)));
    let metric = super::LengthUnits::Metric;
    assert!(names(&super::dset_area::areas(&m, &text, metric).unwrap()));
    assert!(names(&super::dset_area::din277(&m, &text, metric).unwrap()));
    let (key, _) = super::dset_area::scheme_tables(&m).remove(0);
    assert!(names(&super::dset_area::scheme(&m, &key, &text, metric).unwrap().unwrap()));
    let t = with_ctx(&m, |ctx| block(&m, super::dset_blocks::BUILDING, ctx)).unwrap().unwrap();
    assert!(names(&t), "{:?}", t.rows);
    let d = super::report::document(&m, super::report::DESCRIPTION, metric, &text);
    let rows = d.unwrap().sections.into_iter().flat_map(|s| s.rows);
    assert!(rows.into_iter().any(|r| r.id == "areas.not_counted"));
}
