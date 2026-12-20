// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Documentation sets by stage and discipline for a house, an apartment block, an office and a
//! hall: which sheets they hold, references that lead to the right sheet, totals that match the
//! model, sheets that follow the model, revisions, and the self-check on good and broken sets.

use std::collections::{BTreeMap, BTreeSet};

use ddc_model::{AnnoShape, LayerSpec, Model, PlanView, RegionFill, Revision, SheetDef, TagCat, ViewPrim, ViewRef, ViewportDef, DSET_CONTENT, DSET_FIELD, DSET_SCOPE};

use super::arrange::{area_of, arrange, fits, table_on, table_size, view_foot};
use super::dset::{pack_views, plan_drawing_set, DsetOptions, Foot, Planned, Region, Stage};
use super::dset_audit::{audit_set, AuditReport, FINDINGS};
use super::dset_blocks::{block, cells, opening_types, BUILDUPS, MEMBERS, NOTES, OPENING_TYPES, QUANTITIES};
use super::dset_check::check_set;
use super::dset_samples::{sample_into, Sample};
use super::dset_tests::{catalog, ctx_for, layer_texts, pfx};
use super::set::{compose_sheet, Ctx};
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
    let sched = |k: &str| tables.get(k).cloned().flatten();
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
    super::dset_content::show(&m, &super::Content::Site, &view, None, 200.0, &mut d, &|k| cat.get(k).cloned().unwrap_or_default()).unwrap();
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
    super::dset_content::show(m, c, &view, None, 100.0, &mut d, &|k| cat.get(k).cloned().unwrap_or_default()).unwrap();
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
        super::dset_content::show(&m, &super::Content::Detail, &v.view, v.crop, v.scale, &mut d, &|k| k.to_string()).unwrap();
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

/// A detail reads as a drafted detail: a dimension chain gives the wall layers and the whole wall,
/// break lines end the cut where it leaves the crop, the floor junction marks its level, every
/// kind of cut part has its own number in a circle on the drawing and exactly one legend row with
/// that number, the legend stands in aligned, evenly spaced rows, and no number or text overlaps
/// another.
#[test]
fn details_have_chains_breaks_and_levels() {
    use super::dset_detail::{field, inside, seg_dist, NOTE, NUM, RADIUS_MM, TEXT_MM};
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
    let host = |p: &ViewPrim, h: i64| matches!(p, ViewPrim::Tag { tag } if tag.spec.host == ddc_model::TagHost::Comp(h));
    for v in &views {
        let key = v.title.clone();
        let mut d = super::set::view_drawing(&m, v).unwrap();
        super::dset_content::show(&m, &super::Content::Detail, &v.view, v.crop, v.scale, &mut d, &|k| k.to_string()).unwrap();
        let (g, k) = (field(v.crop.unwrap(), v.scale), v.scale / 1000.0);
        let r = RADIUS_MM * k;
        let tags: Vec<(i64, &ddc_model::Tag)> = d
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Tag { tag } if host(p, NUM) => Some((NUM, tag)),
                ViewPrim::Tag { tag } if host(p, NOTE) => Some((NOTE, tag)),
                _ => None,
            })
            .collect();
        // boxes as the sheet sets them: a number centred in its circle, a text left-aligned at its head
        let boxes: Vec<(String, [f64; 4])> = tags
            .iter()
            .map(|(h, t)| {
                let (x, y) = t.head;
                let b = if *h == NUM {
                    [x - r, y - r, x + r, y + r]
                } else {
                    let w = super::text_w(&t.text.mark, TEXT_MM) * k;
                    [x, y - TEXT_MM * k / 2.0, x + w, y + TEXT_MM * k / 2.0]
                };
                (t.text.mark.clone(), b)
            })
            .collect();
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                let hit = a.1[0] < b.1[2] - 1e-6 && b.1[0] < a.1[2] - 1e-6 && a.1[1] < b.1[3] - 1e-6 && b.1[1] < a.1[3] - 1e-6;
                assert!(!hit, "{key}: labels overlap {a:?} {b:?}");
            }
        }
        // numbers on the drawing stand in the field, the legend's under it
        let num = |s: &str| s.parse::<usize>().unwrap_or_else(|_| panic!("{key}: number {s:?}"));
        let on_parts: Vec<&ddc_model::Tag> = tags.iter().filter(|t| t.0 == NUM && t.1.head.1 > g[1]).map(|t| t.1).collect();
        let legend_nums: Vec<&ddc_model::Tag> = tags.iter().filter(|t| t.0 == NUM && t.1.head.1 < g[1]).map(|t| t.1).collect();
        let legend_texts: Vec<&ddc_model::Tag> = tags.iter().filter(|t| t.0 == NOTE && t.1.head.1 < g[1]).map(|t| t.1).collect();
        assert!(!on_parts.is_empty(), "{key}: no numbers on the parts");
        // a number marks the part its leader starts in, and one part carries one number
        let rings: Vec<&Vec<(f64, f64)>> = d.prims.iter().filter_map(|p| match p { ViewPrim::SectionCut { rings, .. } => Some(rings), _ => None }).collect();
        let mut part_num: BTreeMap<usize, usize> = BTreeMap::new();
        for t in &on_parts {
            let on = |q: &Vec<(f64, f64)>| inside(t.anchor, q) || (0..q.len()).any(|i| seg_dist(t.anchor, q[i], q[(i + 1) % q.len()]) < 1e-6);
            let i = rings.iter().position(|q| on(*q)).unwrap_or_else(|| panic!("{key}: number {} marks no part", t.text.mark));
            let n = *part_num.entry(i).or_insert(num(&t.text.mark));
            assert_eq!(n, num(&t.text.mark), "{key}: one part with two numbers");
        }
        let drawn: BTreeSet<usize> = on_parts.iter().map(|t| num(&t.text.mark)).collect();
        let listed: Vec<usize> = legend_nums.iter().map(|t| num(&t.text.mark)).collect();
        let listed_set: BTreeSet<usize> = listed.iter().copied().collect();
        assert_eq!(listed.len(), listed_set.len(), "{key}: a number twice in the legend {listed:?}");
        assert_eq!(drawn, listed_set, "{key}: numbers on the parts and in the legend");
        assert_eq!(listed_set, (1..=listed.len()).collect::<BTreeSet<_>>(), "{key}: legend numbers run 1..n");
        // the legend: in each column one x for the circles, one left edge for the names, rows
        // top down at one step; every number has its name on its row
        let mut cols: BTreeMap<i64, Vec<&ddc_model::Tag>> = BTreeMap::new();
        for t in &legend_nums {
            cols.entry((t.head.0 / 1e-6).round() as i64).or_default().push(t);
        }
        let mut step: Option<f64> = None;
        let mut last_n = 0;
        for col in cols.values_mut() {
            col.sort_by_key(|t| num(&t.text.mark));
            let mut name_x: Option<f64> = None;
            for (i, t) in col.iter().enumerate() {
                assert_eq!(num(&t.text.mark), last_n + 1, "{key}: legend numbers out of order");
                last_n = num(&t.text.mark);
                let row: Vec<&&ddc_model::Tag> = legend_texts.iter().filter(|x| (x.head.1 - t.head.1).abs() < 1e-6 && x.head.0 > t.head.0).collect();
                let name = row.iter().min_by(|a, b| a.head.0.total_cmp(&b.head.0)).unwrap_or_else(|| panic!("{key}: number {} has no name", t.text.mark));
                assert!(!name.text.mark.trim().is_empty(), "{key}: empty legend name");
                assert!(name.head.0 > t.head.0 + r, "{key}: the name runs into its circle");
                let nx = *name_x.get_or_insert(name.head.0);
                assert!((name.head.0 - nx).abs() < 1e-6, "{key}: ragged legend names");
                if i > 0 {
                    let dy = col[i - 1].head.1 - t.head.1;
                    assert!(dy > 0.0, "{key}: legend rows not top down");
                    let s = *step.get_or_insert(dy);
                    assert!((dy - s).abs() < 1e-6, "{key}: uneven legend rows {dy} {s}");
                }
            }
        }
        if key == cat["dset.title.detail_base"] || key == cat["dset.title.detail_floor"] {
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
            // outer wall 15 + 160 + 175 + 15 mm at 1:10 is 1.5 + 16 + 17.5 + 1.5 mm on paper; a
            // layer under 4 mm joins its neighbour: (15+160) and (175+15), whichever side leads
            assert_eq!(layers.len(), 2, "{key}: {layers:?}");
            let whole: Vec<f64> = d.prims.iter().filter_map(|p| match p { ViewPrim::Dim { chain: 1, value, .. } => Some(*value), _ => None }).collect();
            assert_eq!(whole.len(), 1, "{key}");
            assert!((whole[0] - layers.iter().sum::<f64>()).abs() < 1e-6, "{key}: {whole:?} {layers:?}");
            assert!((whole[0] - 0.365).abs() < 1e-6, "{key}: {whole:?}");
            if key == cat["dset.title.detail_floor"] {
                assert!(d.count(|p| matches!(p, ViewPrim::Level { .. })) >= 1, "the floor level is marked");
            }
        }
    }
    for k in ["base", "floor"] {
        assert!(views.iter().any(|v| v.title == cat[&format!("dset.title.detail_{k}")]), "no {k} junction");
    }
}

/// Every detail is laid out as a detail sheet: the cut stays in its field, every kind of part
/// has its number in the legend and on the drawing, no number or text stands on a line of the
/// cut or on another mark (numbers, texts, level marks and dimension figures), the wall chain has no figure thinner than it can carry and adds up,
/// break lines end the cut; each sample shows exactly its junctions, a jamb cuts the window's
/// frame and glass; every level the cut reaches has its mark.
#[test]
fn details_are_laid_out_without_overlaps() {
    use super::dset_detail::{clip_seg, field, mark_boxes, seg_dist, DIM_MM, RADIUS_MM};
    let cat = catalog("en");
    for s in [Sample::House, Sample::Office] {
        let (m, _, _) = sample(s, Stage::Construction);
        let views: Vec<ddc_model::ViewportDef> = m
            .drawing_set_sheets()
            .unwrap()
            .into_iter()
            .filter(|s| s.1.starts_with("details"))
            .flat_map(|s| m.viewports(s.0).unwrap())
            .map(|v| v.1)
            .collect();
        // exactly the junctions the model has, in this order
        let want: &[&str] = match s {
            Sample::House => &["base", "floor", "top", "sill", "head", "jamb"],
            _ => &["base", "floor", "top", "jamb"],
        };
        let want: Vec<&String> = want.iter().map(|k| &cat[&format!("dset.title.detail_{k}")]).collect();
        let have: Vec<&String> = views.iter().map(|v| &v.title).collect();
        assert_eq!(have, want, "{}", s.key());
        for v in &views {
            let key = format!("{} {}", s.key(), v.title);
            let mut d = super::set::view_drawing(&m, v).unwrap();
            let (g0, k0) = (field(v.crop.unwrap(), v.scale), v.scale / 1000.0);
            // a level the cut reaches below its chain band has its mark
            let mut want_lv: Vec<i64> = d
                .prims
                .iter()
                .filter_map(|p| match p {
                    ViewPrim::Level { elevation, .. } if *elevation > g0[1] + 2.0 * k0 && *elevation < g0[3] - (DIM_MM + 2.0) * k0 => Some((elevation * 1000.0).round() as i64),
                    _ => None,
                })
                .collect();
            want_lv.sort();
            want_lv.dedup();
            super::dset_content::show(&m, &super::Content::Detail, &v.view, v.crop, v.scale, &mut d, &|k| k.to_string()).unwrap();
            let g = field(v.crop.unwrap(), v.scale);
            let k = v.scale / 1000.0;
            let mut segs = vec![];
            for p in &d.prims {
                if let ViewPrim::SectionCut { rings, .. } = p {
                    for (i, q) in rings.iter().enumerate() {
                        assert!(q.0 >= g[0] - 1e-6 && q.0 <= g[2] + 1e-6 && q.1 >= g[1] - 1e-6 && q.1 <= g[3] + 1e-6, "{key}: {q:?} out of the field");
                        segs.push((*q, rings[(i + 1) % rings.len()]));
                    }
                }
            }
            assert!(!segs.is_empty(), "{key}: nothing cut");
            let mut have_lv: Vec<i64> = d.prims.iter().filter_map(|p| match p { ViewPrim::Level { elevation, .. } => Some((elevation * 1000.0).round() as i64), _ => None }).collect();
            have_lv.sort();
            assert_eq!(have_lv, want_lv, "{key}: level marks");
            if v.title == cat["dset.title.detail_jamb"] {
                // the window is cut with its frame and glass, not drawn as lines
                let parts = d.prims.iter().filter(|p| matches!(p, ViewPrim::SectionCut { table: "opening", .. })).count();
                assert!(parts >= 2, "{key}: {parts} window parts cut");
            }
            let marks = mark_boxes(&d.prims, v.scale);
            let nums = marks.iter().filter(|m| m.0 == "num").count();
            assert!(nums >= 4, "{key}: {nums} numbers");
            for (i, a) in marks.iter().enumerate() {
                let c = ((a.1[0] + a.1[2]) / 2.0, (a.1[1] + a.1[3]) / 2.0);
                for s in &segs {
                    let clear = match a.0 {
                        "num" => seg_dist(c, s.0, s.1) >= RADIUS_MM * k * 0.99,
                        _ => clip_seg(s.0, s.1, [a.1[0] + 1e-5, a.1[1] + 1e-5, a.1[2] - 1e-5, a.1[3] - 1e-5]).is_none(),
                    };
                    assert!(clear, "{key}: a {} mark at {c:?} stands on the cut {s:?}", a.0);
                }
                // figures of one chain make room for each other on the sheet itself
                for b in marks[i + 1..].iter().filter(|b| !(a.0 == "dim" && b.0 == "dim")) {
                    let hit = a.1[0] < b.1[2] - 1e-6 && b.1[0] < a.1[2] - 1e-6 && a.1[1] < b.1[3] - 1e-6 && b.1[1] < a.1[3] - 1e-6;
                    assert!(!hit, "{key}: marks overlap {a:?} {b:?}");
                }
            }
            let dims: Vec<(u8, f64)> = d.prims.iter().filter_map(|p| match p { ViewPrim::Dim { chain, value, .. } => Some((*chain, *value)), _ => None }).collect();
            for x in dims.iter().filter(|x| x.0 == 0) {
                assert!(x.1 / k >= 4.0 - 1e-9, "{key}: a figure of {} mm on paper", x.1 / k);
            }
            if let Some(w) = dims.iter().find(|x| x.0 == 1) {
                let sum: f64 = dims.iter().filter(|x| x.0 == 0).map(|x| x.1).sum();
                assert!((w.1 - sum).abs() < 1e-6, "{key}: {dims:?}");
            }
            let breaks = d.count(|p| matches!(p, ViewPrim::Edge { table: "break", .. }));
            assert!(breaks >= 5, "{key}: {breaks} break strokes");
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
    // 208f adds sill, head and jamb to base, floor and top: six junctions, however they pack
    let per_sheet: Vec<usize> = m.drawing_set_sheets().unwrap().iter().filter(|s| s.1.starts_with("details")).map(|s| m.viewports(s.0).unwrap().len()).collect();
    assert_eq!(per_sheet.iter().sum::<usize>(), 6, "the junctions of the house, per details sheet: {per_sheet:?}");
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
    let t = super::dset_area::areas(&m, &|k| cat.get(k).cloned().unwrap_or_default()).unwrap();
    assert_eq!(t.header.len(), 4, "{:?}", t.header);
    assert!(t.rows.iter().all(|r| r.len() == 4));
    let q = with_ctx(&m, |ctx| block(&m, super::dset_blocks::MATERIALS, ctx)).unwrap().unwrap();
    let words = t.header.iter().chain(q.rows.iter().map(|r| &r[1]));
    for w in words {
        assert!(w.chars().next().is_some_and(char::is_uppercase), "{w}");
    }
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
    let t = super::dset_area::finishes(&m, &|k| cat.get(k).cloned().unwrap_or_default()).unwrap();
    let t = with_ctx(&m, |ctx| with_total(&m, "finishes", t, ctx)).unwrap();
    assert!(t.rows.last().unwrap().contains(&format!("{net:.2}")), "{net} {:?}", t.rows.last());
    let doors = Table {
        title: "Doors".into(),
        header: ["Mark", "Rating", "Area, m\u{b2}"].map(String::from).to_vec(),
        rows: vec![vec!["D1".into(), String::new(), "1.89".into()]],
        swatches: vec![],
    };
    let t = with_ctx(&m, |ctx| with_total(&m, "doors", doors, ctx)).unwrap();
    let sum: f64 = m.sql().query_row("SELECT sum(width*height) FROM opening WHERE kind='door'", [], |r| r.get(0)).unwrap();
    assert_eq!(t.header.len(), 2, "{:?}", t.header);
    assert_eq!(t.rows[1][1], format!("{sum:.2}"));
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

#[test]
fn the_cover_of_a_permit_set_holds_notes_building_data_and_totals() {
    let (m, _, ids) = sample(Sample::Block, Stage::Permit);
    let places: Vec<String> = ids.iter().flat_map(|&i| m.schedule_places(i).unwrap()).map(|p| p.1.schedule).collect();
    let has = |k: &str| places.iter().any(|p| super::dset::page_key(p).0 == k);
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
