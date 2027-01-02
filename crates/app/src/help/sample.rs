// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The "Open sample" project: a two-storey 12 × 9 m house with all the main categories:
//! levels, axes, layered walls, doors, windows, a glazed wall, slabs with a stair opening, ceilings,
//! a roof, a stair with railings, terrace columns and beams, rooms, components, a dimension, marks,
//! a section and elevations on sheets, door, window and room schedules on a sheet, three issues
//! linked to elements, rates on every layer material (the estimate has a total), a duct network,
//! a mass, a phase, a project parameter.
use ddc_model::{
    BeamJoin, BeamSpec, CeilingSpec, ColumnSpec, CompSpec, CurtainSpec, DimKind, DimRef, DimSpec,
    Error, Form, GridLines, GridSpec, Just, LayerSpec, MassSpec, MaterialRate, MemberShape,
    MepDomain, MepSection, MepShape, Model, MullionSection, OpeningSpec, ParamSpec, ParamType,
    RailingHost, RailingSpec, RoofKind, RoofSpec, RoomSpec, RunSpec, SchedulePlace, SectionSpec,
    SheetDef, SlabSpec, StairSpec, SystemKind, TagHost, TagSpec, Topic, TopicElem, ViewKind,
    ViewRef, ViewportDef, WallSpec,
};
use std::path::Path;

/// House footprint along the outer wall axes, m.
pub const SIZE: (f64, f64) = (12.0, 9.0);
/// Storey height, m.
pub const STOREY: f64 = 3.0;

/// Offline rates of every layer material of the sample (value, unit), so the estimate has a total
/// and no layer is left unpriced.
pub const RATES: [(&str, f64, &str); 9] = [
    ("plaster", 18.0, "m2"),
    ("masonry", 210.0, "m3"),
    ("insulation", 95.0, "m3"),
    ("render", 24.0, "m2"),
    ("gypsum", 32.0, "m2"),
    ("screed", 150.0, "m3"),
    ("concrete", 185.0, "m3"),
    ("roofing", 42.0, "m2"),
    ("timber", 540.0, "m3"),
];

/// Schedules placed on the schedule sheet (sheet schedule keys).
pub const SCHEDULES: [&str; 3] = ["doors", "windows", "rooms"];

fn layers(ls: &[(&str, f64)]) -> Vec<LayerSpec> {
    ls.iter()
        .map(|(m, t)| LayerSpec {
            material: (*m).into(),
            thickness: *t,
        })
        .collect()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

/// An optional part of the sample: an error does not stop the rest from opening (the test requires all of it).
fn soft<T>(what: &str, r: Result<T, Error>) -> Option<T> {
    r.map_err(|e| eprintln!("sample: {what}: {e}")).ok()
}

struct Floor {
    level: i64,
    /// Outer walls: south, east, north, west (counterclockwise).
    outer: [i64; 4],
    /// Inner walls: x = 6 (full depth), y = 5 on the left and right.
    inner: [i64; 3],
}

fn storey(m: &mut Model, level: i64, ext: i64, part: i64) -> Result<Floor, Error> {
    let (w, d) = SIZE;
    let wall = |a, b, t| WallSpec {
        a,
        b,
        level,
        base_offset: 0.0,
        height: STOREY,
        wall_type: t,
        offset0: None,
    };
    let c = [(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)];
    let mut outer = [0; 4];
    for (i, o) in outer.iter_mut().enumerate() {
        *o = m.add_wall(&wall(c[i], c[(i + 1) % 4], ext))?;
    }
    let inner = [
        m.add_wall(&wall((6.0, 0.0), (6.0, d), part))?,
        m.add_wall(&wall((0.0, 5.0), (6.0, 5.0), part))?,
        m.add_wall(&wall((6.0, 5.0), (w, 5.0), part))?,
    ];
    Ok(Floor {
        level,
        outer,
        inner,
    })
}

fn opening(kind: &str, along: f64, width: f64, sill: f64, height: f64) -> OpeningSpec {
    OpeningSpec {
        along,
        width,
        sill,
        height,
        kind: kind.into(),
    }
}

/// Windows on the elevations (by `along` from the wall start) and interior doors; `entrance` is the entrance door.
fn openings(m: &mut Model, f: &Floor, entrance: bool) -> Result<Vec<i64>, Error> {
    let win = |along: f64| opening("window", along, 1.4, 0.9, 1.5);
    let door = |along: f64| opening("door", along, 0.9, 0.0, 2.1);
    let [s, e, n, w] = f.outer;
    let mut out = vec![];
    for (wall, o) in [
        (s, win(1.5)),
        (s, win(8.5)),
        (e, win(1.5)),
        (e, win(6.5)),
        (n, win(1.5)),
        (n, win(8.0)),
        (w, win(1.0)),
        (w, win(6.0)),
        (f.inner[0], door(1.5)),
        (f.inner[0], door(6.5)),
        (f.inner[1], door(3.5)),
        (f.inner[2], door(1.0)),
    ] {
        out.push(m.add_opening(wall, &o)?);
    }
    if entrance {
        out.push(m.add_opening(s, &opening("door", 4.0, 1.0, 0.0, 2.2))?);
    }
    Ok(out)
}

/// The sample with names in the Russian (`ru`) or the current interface language.
pub fn build(ru: bool) -> Result<Model, Error> {
    build_in(crate::flag_lang(ru))
}

/// The sample in any interface language: names of levels, types, rooms, views, sheets.
pub fn build_in(lang: ddc_ui::i18n::Lang) -> Result<Model, Error> {
    let t = |k: &str| crate::tr_in(lang, &format!("help_sample.{k}"), &[]);
    let (w, d) = SIZE;
    let mut m = Model::open(":memory:")?;
    let l1 = m.add_level(&t("level_1"), 0.0)?;
    let l2 = m.add_level(&t("level_2"), STOREY)?;

    use ddc_model::LayerFn::{Finish1, Finish2, Insulation, Structure};
    let ext = m.add_wall_type_with_roles(
        &t("exterior_380"),
        &layers(&[
            ("render", 0.01),
            ("insulation", 0.1),
            ("masonry", 0.25),
            ("plaster", 0.02),
        ]),
        &[Some(Finish1), Some(Insulation), Some(Structure), Some(Finish2)],
    )?;
    let part = m.add_wall_type_with_roles(
        &t("partition_120"),
        &layers(&[("gypsum", 0.12)]),
        &[Some(Structure)],
    )?;
    let floor_t = m.add_slab_type(
        &t("floor_250"),
        &layers(&[("screed", 0.05), ("concrete", 0.2)]),
    )?;
    let roof_t = m.add_slab_type(
        &t("roof_300"),
        &layers(&[("roofing", 0.02), ("insulation", 0.2), ("timber", 0.08)]),
    )?;
    let ceil_t = m.add_slab_type(
        &t("gypsum_ceiling"),
        &layers(&[("gypsum", 0.0125)]),
    )?;

    // axes: digits by x, letters by y
    for (name, x) in [("1", 0.0), ("2", 6.0), ("3", w), ("4", 15.0)] {
        m.add_grid(&GridSpec::line(name, (x, -4.0), (x, d + 2.0)))?;
    }
    for (name, y) in [("A", 0.0), ("B", 5.0), ("C", d)] {
        m.add_grid(&GridSpec::line(name, (-2.0, y), (17.0, y)))?;
    }

    let f1 = storey(&mut m, l1, ext, part)?;
    let f2 = storey(&mut m, l2, ext, part)?;
    let o1 = openings(&mut m, &f1, true)?;
    openings(&mut m, &f2, false)?;

    // slabs: the ground floor and the second-floor slab with a stair opening
    let stair_hole = rect(0.6, 5.3, 5.7, 7.8);
    m.add_slab(&SlabSpec {
        level: l1,
        slab_type: floor_t,
        offset: 0.0,
        outer: rect(0.0, 0.0, w, d),
        holes: vec![],
    })?;
    m.add_slab(&SlabSpec {
        level: l2,
        slab_type: floor_t,
        offset: 0.0,
        outer: rect(0.0, 0.0, w, d),
        holes: vec![stair_hole],
    })?;

    let stair = m.add_stair(&StairSpec::straight(l1, l2, (0.9, 6.5), 0.0))?;
    m.add_stair_railings(stair, &RailingSpec::new(l1, RailingHost::Path(vec![])))?;

    let names1 = [
        (t("living_room"), "101", (3.0, 2.5)),
        (t("hall"), "102", (3.0, 8.4)),
        (t("kitchen"), "103", (9.0, 2.5)),
        (t("study"), "104", (9.0, 7.0)),
    ];
    let names2 = [
        (t("bedroom"), "201", (3.0, 2.5)),
        (t("landing"), "202", (3.0, 8.4)),
        (t("kids_room"), "203", (9.0, 2.5)),
        (t("bathroom"), "204", (9.0, 7.0)),
    ];
    let mut rooms = vec![];
    for (level, names) in [(l1, names1), (l2, names2)] {
        for (name, number, point) in names {
            rooms.push(m.add_room(&RoomSpec {
                level,
                name: name.into(),
                number: number.into(),
                point,
                height: 2.7,
            })?);
        }
    }
    // ceilings in the rooms by the south elevation
    for level in [l1, l2] {
        for (x0, x1) in [(0.2, 5.9), (6.1, w - 0.2)] {
            m.add_ceiling(&CeilingSpec {
                level,
                slab_type: ceil_t,
                height: 2.7,
                outer: rect(x0, 0.2, x1, 4.9),
                holes: vec![],
            })?;
        }
    }

    // a gable roof: slopes to the south and north, gables on the east and west
    m.add_roof(&RoofSpec {
        level: l2,
        slab_type: roof_t,
        offset: STOREY,
        overhang: 0.5,
        fascia: 0.2,
        kind: RoofKind::Footprint {
            ring: rect(0.0, 0.0, w, d),
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        },
    })?;

    // a terrace on the east: columns on axis 4 and beams along the top
    let col_t = m.add_member_type(
        &t("column_300x300"),
        &MemberShape::Rect { b: 0.3, h: 0.3 },
        "Concrete",
    )?;
    let beam_t = m.add_member_type(
        &t("beam_200x400"),
        &MemberShape::Rect { b: 0.2, h: 0.4 },
        "Concrete",
    )?;
    let ys = [0.0, 4.5, d];
    let mut cols = vec![];
    for y in ys {
        cols.push(m.add_column(&ColumnSpec {
            level: l1,
            top_level: Some(l2),
            member_type: col_t,
            structural: true,
            at: (15.0, y),
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        })?);
    }
    for (a, b) in [(0.0, 4.5), (4.5, d)] {
        m.add_beam(&BeamSpec {
            top_level: None,
            level: l2,
            member_type: beam_t,
            a: (15.0, a, 0.0),
            b: (15.0, b, 0.0),
            bulge: 0.0,
            yjust: Just::default(),
            zjust: Just::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::default(),
            join_end: BeamJoin::default(),
        })?;
    }

    // a dimension along the south elevation and marks for rooms and the entrance door
    m.add_dim(&DimSpec {
        level: l1,
        kind: DimKind::Linear,
        refs: vec![
            DimRef::AxisEnd {
                wall: f1.outer[0],
                end: 0,
            },
            DimRef::AxisEnd {
                wall: f1.outer[0],
                end: 1,
            },
        ],
        dir: (0.0, 0.0),
        side: -1.0,
        offset: 1.5,
        tier: 0,
        auto: false,
    })?;
    let mut tags: Vec<TagSpec> = rooms
        .iter()
        .map(|&r| TagSpec {
            level: if rooms[..4].contains(&r) { l1 } else { l2 },
            host: TagHost::Room(r),
            offset: (0.0, 0.0),
            leader: false,
        })
        .collect();
    if let Some(&door) = o1.last() {
        tags.push(TagSpec {
            level: l1,
            host: TagHost::Opening(door),
            offset: (0.0, -0.8),
            leader: false,
        });
    }
    m.add_tags(&tags)?;

    let section = m.add_view_def(&SectionSpec {
        kind: ViewKind::Section,
        name: t("section_1"),
        a: (3.0, -3.0),
        b: (3.0, d + 3.0),
        depth: 10.0,
        far_clip: false,
        steps: vec![],
    })?;
    let elevations = m.add_compass_elevations(4.0)?;
    m.add_plan_sheets(
        &SheetDef::new("A-101", &t("floor_plan")),
        &[l1, l2],
        100.0,
        (200.0, 160.0),
    )?;
    view_sheets(&mut m, &t, section, &elevations)?;
    for (name, value, unit) in RATES {
        let unit = unit.to_string();
        m.set_material_rate(name, Some(&MaterialRate { value, unit }))?;
    }
    // the entrance door is the last opening of the ground floor
    let entrance = *o1.last().ok_or_else(|| Error::Invalid("sample: no entrance".into()))?;
    let el = TopicElem::local;
    issues(
        &m,
        &t,
        [
            vec![el("wall", f1.outer[0]), el("opening", entrance)],
            vec![el("room", rooms[2]), el("opening", o1[1])],
            cols.iter().map(|&c| el("col", c)).collect(),
        ],
    )?;

    // the veranda glazed wall in front of the south elevation
    let mull = MullionSection::Rect { w: 0.05, d: 0.12 };
    soft(
        "curtain",
        m.add_curtain_wall(&CurtainSpec {
            level: l1,
            name: t("porch_glazing"),
            a: (2.0, -2.5),
            b: (10.0, -2.5),
            bulge: 0.0,
            base_offset: 0.0,
            height: 2.7,
            u: GridLines::Spacing(1.6),
            v: GridLines::Spacing(1.35),
            interior: mull,
            border: mull,
            lines: Default::default(),
            top: vec![],
        }),
    );

    // furniture from the built-in library
    for (level, family, ty, at) in [
        (l1, "Table", "1600x800", (3.0, 2.5)),
        (l1, "Chair", "450x500", (3.0, 1.6)),
        (l2, "Bed", "Double 1600x2000", (3.0, 2.0)),
    ] {
        let ct = soft("family", m.load_library_family(family))
            .and_then(|f| soft("comp type", m.comp_type_id(f, ty)).flatten());
        if let Some(ct) = ct {
            soft(
                "component",
                m.add_component(&CompSpec::at(level, ct, at.0, at.1)),
            );
        }
    }

    // a supply duct under the kitchen ceiling
    if let Some(sys) = soft(
        "mep system",
        m.add_mep_system(&t("supply_s1"), SystemKind::SupplyAir),
    ) {
        let sec = MepSection::new(MepDomain::Duct, MepShape::Rect { w: 0.4, h: 0.25 });
        soft(
            "duct",
            m.add_mep_run(&RunSpec::new(
                sys,
                l1,
                sec,
                vec![(6.5, 1.0, 2.45), (11.0, 1.0, 2.45), (11.0, 4.0, 2.45)],
            )),
        );
    }

    soft(
        "mass",
        m.add_mass(&MassSpec {
            level: l1,
            name: t("garage_mass"),
            void: false,
            inplace: false,
            form: Form::Cuboid {
                lo: (18.0, 0.0, 0.0),
                hi: (24.0, 6.0, 3.0),
            },
        }),
    );
    soft(
        "phase",
        m.add_phase(&t("landscaping"), None),
    );
    soft(
        "param",
        m.add_param(&ParamSpec {
            name: t("fire_rating"),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: t("other"),
            guid: None,
            categories: vec!["wall".into()],
        }),
    );
    Ok(m)
}

/// The elevations and the section on sheets of their own, and the door, window and room
/// schedules on an A2 sheet. Positions in sheet mm from the lower-left corner.
fn view_sheets(
    m: &mut Model,
    t: &dyn Fn(&str) -> String,
    section: i64,
    elevations: &[i64],
) -> Result<(), Error> {
    let sheet = m.add_sheet(&SheetDef::new("A-201", &t("sheet_elevations")))?;
    // add_compass_elevations returns them in the order north, south, east, west
    let cells = [(110.0, 225.0), (310.0, 225.0), (110.0, 140.0), (310.0, 140.0)];
    let names = ["elev_north", "elev_south", "elev_east", "elev_west"];
    for ((&view, center), name) in elevations.iter().zip(cells).zip(names) {
        m.add_viewport(&ViewportDef {
            sheet,
            view: ViewRef::View(view),
            scale: 200.0,
            center,
            crop: None,
            title: t(name),
        })?;
    }
    let sheet = m.add_sheet(&SheetDef::new("A-301", &t("sheet_section")))?;
    m.add_viewport(&ViewportDef {
        sheet,
        view: ViewRef::View(section),
        scale: 100.0,
        center: (170.0, 175.0),
        crop: None,
        title: t("section_1"),
    })?;
    let mut def = SheetDef::new("A-601", &t("sheet_schedules"));
    def.paper = "A2".into();
    let sheet = m.add_sheet(&def)?;
    for (key, pos) in SCHEDULES.into_iter().zip([(20.0, 400.0), (310.0, 400.0), (20.0, 230.0)]) {
        m.add_schedule_place(&SchedulePlace {
            sheet,
            schedule: format!("{key}~all"),
            pos,
        })?;
    }
    Ok(())
}

/// Three open issues (BCF topics), each linked to elements of the sample and framed on them.
fn issues(m: &Model, t: &dyn Fn(&str) -> String, links: [Vec<TopicElem>; 3]) -> Result<(), Error> {
    for (i, (elements, priority)) in links.into_iter().zip(["high", "normal", "low"]).enumerate() {
        let mut topic = Topic::new(&t(&format!("issue_{}", i + 1)));
        topic.description = t(&format!("issue_{}_text", i + 1));
        topic.priority = priority.into();
        topic.viewpoint = m.topic_frame_view(&elements)?;
        topic.elements = elements;
        m.topic_add(&topic)?;
    }
    Ok(())
}

/// The sample's first sheet (the ground-floor plan) as one PDF at `path`; returns the print report.
/// The start card's "Sheet as PDF" and the tests call this one function.
pub fn first_sheet_pdf(ed: &crate::editor::Editor, path: &Path) -> Result<String, String> {
    let first = ed.model.sheets().map_err(|e| e.to_string())?.first().map(|s| s.0);
    let Some(first) = first else {
        return Err(crate::tr("help.sample.no_sheet", &[]));
    };
    let mut p = crate::sheet_view::Print::new(None);
    p.separate = false;
    p.pdf = true;
    crate::sheet_view::print_to(ed, false, &p, &[first], path)
}

/// The estimate workbook of the open model at `path` (summary, quantities, layers); returns its total.
/// The start card's "Estimate as XLSX" and the tests call this one function.
pub fn estimate_xlsx(m: &Model, path: &Path) -> Result<f64, String> {
    ddc_io::takeoff::write_estimate_xlsx(m, path).map(|e| e.total)
}

/// The sample's first (lowest) level, which the plan shows after opening.
pub fn first_level(m: &Model) -> Option<i64> {
    m.sql()
        .query_row(
            "SELECT id FROM level ORDER BY elevation, id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(m: &Model, sql: &str) -> i64 {
        m.sql()
            .query_row(sql, [], |r| r.get::<_, i64>(0))
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    }

    #[test]
    fn sample_is_consistent() {
        for ru in [true, false] {
            let m = build(ru).unwrap();
            let issues = m.check_integrity().unwrap();
            assert!(issues.is_empty(), "ru={ru}: {issues:?}");
        }
    }

    #[test]
    fn sample_has_every_category() {
        let m = build(true).unwrap();
        for (sql, min) in [
            ("SELECT COUNT(*) FROM level", 2),
            ("SELECT COUNT(*) FROM grid", 7),
            ("SELECT COUNT(*) FROM wall", 14),
            ("SELECT COUNT(*) FROM opening WHERE kind='door'", 9),
            ("SELECT COUNT(*) FROM opening WHERE kind='window'", 16),
            ("SELECT COUNT(*) FROM curtain_wall", 1),
            ("SELECT COUNT(*) FROM slab", 2),
            ("SELECT COUNT(*) FROM ceiling", 4),
            ("SELECT COUNT(*) FROM roof", 1),
            ("SELECT COUNT(*) FROM stair", 1),
            ("SELECT COUNT(*) FROM railing", 2),
            ("SELECT COUNT(*) FROM col", 3),
            ("SELECT COUNT(*) FROM beam", 2),
            ("SELECT COUNT(*) FROM room", 8),
            ("SELECT COUNT(*) FROM comp", 3),
            ("SELECT COUNT(*) FROM dim", 1),
            ("SELECT COUNT(*) FROM view_def", 5),
            ("SELECT COUNT(*) FROM sheet", 2),
            ("SELECT COUNT(*) FROM mep_run", 1),
            ("SELECT COUNT(*) FROM mass", 1),
            ("SELECT COUNT(*) FROM pparam", 1),
        ] {
            let n = count(&m, sql);
            assert!(n >= min, "{sql}: {n} < {min}");
        }
        let l1 = first_level(&m).unwrap();
        assert!(!m.tags(l1).unwrap().is_empty());
    }

    #[test]
    fn sample_opens_in_editor() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let m = build(true).unwrap();
        ed.level = first_level(&m).unwrap();
        ed.replace_model(m).unwrap();
        assert_eq!(ed.walls.len(), 7);
        assert!(!ed.openings.is_empty() && !ed.rooms.is_empty());
    }

    fn sample_editor(m: Model) -> crate::editor::Editor {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.level = first_level(&m).unwrap();
        ed.replace_model(m).unwrap();
        ed
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ddc_sample_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sample_places_section_elevations_and_schedules_on_sheets() {
        let m = build_in(ddc_ui::i18n::Lang::En).unwrap();
        let placed = |kind: &str| {
            count(
                &m,
                &format!(
                    "SELECT COUNT(DISTINCT v.view_def) FROM viewport v \
                     JOIN view_def d ON d.id = v.view_def JOIN sheet s ON s.id = v.sheet \
                     WHERE d.kind = '{kind}'"
                ),
            )
        };
        assert_eq!(placed("section"), 1, "the section is on a sheet");
        assert_eq!(placed("elevation"), 4, "all four elevations are on a sheet");
        let mut keys = vec![];
        for (id, _) in m.sheets().unwrap() {
            keys.extend(m.schedule_places(id).unwrap().into_iter().map(|(_, p)| p.schedule));
        }
        keys.sort();
        assert_eq!(keys, ["doors~all", "rooms~all", "windows~all"]);
        assert!(m.sheets().unwrap().len() >= 5, "plans, elevations, section, schedules");
        // each placed schedule has rows of the sample, not the "no data" line
        let ed = sample_editor(m);
        for k in SCHEDULES {
            let t = crate::sheet_view::schedule_table(&ed, k).unwrap_or_else(|| panic!("{k}"));
            assert!(!t.rows.is_empty(), "{k} schedule is empty");
        }
    }

    #[test]
    fn sample_has_three_issues_linked_to_existing_elements() {
        let m = build_in(ddc_ui::i18n::Lang::En).unwrap();
        let topics = m.topic_all().unwrap();
        assert_eq!(topics.len(), 3);
        for t in &topics {
            assert!(!t.title.trim().is_empty() && !t.title.starts_with("help_sample."), "{t:?}");
            assert!(!t.description.starts_with("help_sample."), "{}", t.description);
            assert!(!t.elements.is_empty(), "{}: no linked element", t.title);
            for e in &t.elements {
                assert!(e.matched() && m.topic_elem_alive(&e.table, e.id), "{}: {e:?}", t.title);
            }
            assert!(t.viewpoint.is_some(), "{}: framed on its elements", t.title);
        }
    }

    #[test]
    fn sample_estimate_prices_every_layer() {
        let m = build_in(ddc_ui::i18n::Lang::En).unwrap();
        let layers: Vec<_> = ddc_io::takeoff::collect_layers_ro(&m)
            .unwrap()
            .into_iter()
            .map(|x| x.1)
            .collect();
        assert!(!layers.is_empty());
        let est = ddc_io::takeoff::estimate(&m, &layers).unwrap();
        assert!(est.unpriced.is_empty(), "materials without a rate: {:?}", est.unpriced);
        assert_eq!(est.lines.len(), layers.len(), "every layer is priced");
        assert!(est.total > 0.0 && est.total.is_finite(), "{}", est.total);
    }

    #[test]
    fn sample_writes_sheet_pdf_and_estimate_workbook() {
        let d = scratch("out");
        let ed = sample_editor(build_in(ddc_ui::i18n::Lang::En).unwrap());
        let pdf = d.join("sheet 1.pdf");
        first_sheet_pdf(&ed, &pdf).unwrap();
        let bytes = std::fs::read(&pdf).unwrap();
        assert!(bytes.starts_with(b"%PDF"), "not a PDF");
        let n = ddc_io::pdf::import::PdfFile::parse(&bytes).unwrap().page_count();
        assert_eq!(n, 1, "only sheet 1");
        let xlsx = d.join("estimate.xlsx");
        let total = estimate_xlsx(&ed.model, &xlsx).unwrap();
        assert!(total > 0.0);
        let book = std::fs::read(&xlsx).unwrap();
        assert!(book.starts_with(b"PK") && book.len() > 1000, "not a workbook");
        // an empty model has no sheet: refused in words, nothing written
        let empty = crate::editor::Editor::new_in_memory().unwrap();
        let none = d.join("none.pdf");
        assert!(first_sheet_pdf(&empty, &none).is_err());
        assert!(!none.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The whole sample, issues, rates and sheets included, is consistent in every interface
    /// language and survives the working file the app opens it on.
    #[test]
    fn sample_is_consistent_in_every_language() {
        use ddc_ui::i18n::Lang;
        for &lang in Lang::ALL {
            let m = build_in(lang).unwrap();
            let issues = m.check_integrity().unwrap();
            assert!(issues.is_empty(), "{lang:?}: {issues:?}");
            assert_eq!(m.topic_all().unwrap().len(), 3, "{lang:?}");
        }
        let mut e = crate::editor::Editor::start_project().unwrap();
        let m = build_in(Lang::En).unwrap();
        let level = first_level(&m);
        e.adopt_untitled(m, level).unwrap();
        assert_eq!(e.model.topic_all().unwrap().len(), 3, "issues survive the working file");
        assert!(e.model.material_rate("masonry").unwrap().is_some());
        assert!(!e.is_dirty());
    }

    /// Layers run from outside to inside.
    #[test]
    fn the_exterior_wall_of_the_sample_starts_with_the_render() {
        let m = build_in(ddc_ui::i18n::Lang::En).unwrap();
        let types = m.wall_type_usage().unwrap();
        let ext = types.iter().find(|t| t.name == "Exterior 380").unwrap().id;
        let layers = m.wall_type_layers_full(ext).unwrap();
        let got: Vec<(&str, f64)> = layers.iter().map(|l| (l.material.as_str(), l.thickness)).collect();
        assert_eq!(got, [("render", 0.01), ("insulation", 0.1), ("masonry", 0.25), ("plaster", 0.02)]);
    }

    /// The sample is named in every interface language, never half in English.
    #[test]
    fn sample_names_follow_every_interface_language() {
        use ddc_ui::i18n::Lang;
        let en = build_in(Lang::En).unwrap();
        let en_level = en.level_list().unwrap()[0].1.clone();
        let mut same = vec![];
        for &lang in Lang::ALL {
            let m = build_in(lang).unwrap();
            let name = m.level_list().unwrap()[0].1.clone();
            assert!(!name.starts_with("help_sample."), "{lang:?}: raw key {name}");
            assert_eq!(name, crate::tr_in(lang, "help_sample.level_1", &[]), "{lang:?}");
            if name == en_level && !matches!(lang, Lang::En | Lang::EnGb | Lang::EnUs) {
                same.push(lang);
            }
        }
        assert!(same.is_empty(), "sample level stays English in {same:?}");
    }
}
