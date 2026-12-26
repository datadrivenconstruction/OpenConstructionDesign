// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! COBie handover workbook (xlsx) with the sheets Facility, Floor, Space, Type, Component and
//! Contact, columns as COBie 2.4 names them. Components are walls, slabs, doors, windows and voids; names
//! are unique per sheet. The model is only read.

use std::collections::HashSet;
use std::path::Path;

use ddc_model::Model;
use rust_xlsxwriter::{Format, Workbook};

/// Sheet names in the order they are written.
pub const SHEETS: [&str; 6] = ["Facility", "Floor", "Space", "Type", "Component", "Contact"];

const SYSTEM: &str = "OpenConstructionDesign";

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Rows per sheet, header first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cobie {
    pub facility: Vec<Vec<String>>,
    pub floor: Vec<Vec<String>>,
    pub space: Vec<Vec<String>>,
    pub types: Vec<Vec<String>>,
    pub component: Vec<Vec<String>>,
    pub contact: Vec<Vec<String>>,
}

/// `name`, or `name (n)` with the smallest n that is not taken yet.
fn unique(taken: &mut HashSet<String>, name: &str) -> String {
    let mut out = name.to_string();
    let mut n = 2;
    while !taken.insert(out.clone()) {
        out = format!("{name} ({n})");
        n += 1;
    }
    out
}

fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|s| s.to_string()).collect()
}

fn kind_type(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "door" => ("Door", "IfcDoor"),
        "window" => ("Window", "IfcWindow"),
        _ => ("Opening", "IfcOpeningElement"),
    }
}

fn num(x: f64) -> String {
    let s = format!("{x:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The COBie sheets of `m`.
pub fn collect(m: &Model) -> Result<Cobie, String> {
    let info = m.project_info().map_err(err)?;
    let by = if info.author.is_empty() {
        SYSTEM.to_string()
    } else {
        info.author.clone()
    };
    let on = info.issue_date.clone();
    let db = m.sql();
    let mut c = Cobie::default();

    let name = if info.name.is_empty() {
        "Facility".to_string()
    } else {
        info.name.clone()
    };
    c.facility.push(row(&[
        "Name",
        "CreatedBy",
        "CreatedOn",
        "Category",
        "ProjectName",
        "SiteName",
        "LinearUnits",
        "AreaUnits",
        "VolumeUnits",
        "AreaMeasurement",
        "ExternalSystem",
        "Description",
        "Phase",
    ]));
    c.facility.push(vec![
        name.clone(),
        by.clone(),
        on.clone(),
        String::new(),
        if info.number.is_empty() {
            name.clone()
        } else {
            info.number.clone()
        },
        info.address.clone(),
        "meters".into(),
        "square meters".into(),
        "cubic meters".into(),
        "gross area of the room outline".into(),
        SYSTEM.into(),
        info.client.clone(),
        info.stage.clone(),
    ]);

    c.floor.push(row(&[
        "Name",
        "CreatedBy",
        "CreatedOn",
        "Category",
        "ExtSystem",
        "ExtObject",
        "ExtIdentifier",
        "Description",
        "Elevation",
    ]));
    let mut floors = HashSet::new();
    let mut floor_name = std::collections::HashMap::new();
    for (id, n, z) in m.level_list().map_err(err)? {
        let fname = unique(&mut floors, &n);
        floor_name.insert(id, fname.clone());
        c.floor.push(vec![
            fname,
            by.clone(),
            on.clone(),
            "Floor".into(),
            SYSTEM.into(),
            "IfcBuildingStorey".into(),
            format!("level:{id}"),
            n,
            num(z),
        ]);
    }
    let floor_of = |l: i64| floor_name.get(&l).cloned().unwrap_or_default();

    c.space.push(row(&[
        "Name",
        "CreatedBy",
        "CreatedOn",
        "Category",
        "FloorName",
        "Description",
        "ExtSystem",
        "ExtObject",
        "ExtIdentifier",
        "RoomTag",
        "UsableHeight",
        "GrossArea",
    ]));
    let mut spaces = HashSet::new();
    let mut st = db
        .prepare(
            "SELECT r.id, r.level, r.name, r.number, r.height, q.area FROM room r \
             LEFT JOIN level l ON l.id = r.level LEFT JOIN room_qty q ON q.room = r.id \
             ORDER BY l.elevation, r.number, r.id",
        )
        .map_err(err)?;
    let rooms = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, Option<f64>>(5)?,
            ))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    for (id, level, rname, number, height, area) in rooms {
        let base = if number.is_empty() {
            rname.clone()
        } else {
            number.clone()
        };
        c.space.push(vec![
            unique(&mut spaces, &base),
            by.clone(),
            on.clone(),
            "Room".into(),
            floor_of(level),
            rname,
            SYSTEM.into(),
            "IfcSpace".into(),
            format!("room:{id}"),
            number,
            num(height),
            area.map(num).unwrap_or_default(),
        ]);
    }

    // (table, id, level, type name, category, IFC class)
    let mut parts: Vec<(&str, i64, i64, String, &str, &str)> = vec![];
    let query = |sql: &str| -> Result<Vec<(i64, i64, String)>, String> {
        let mut st = db.prepare(sql).map_err(err)?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(v)
    };
    for (id, l, t) in query(
        "SELECT w.id, w.level, t.name FROM wall w JOIN wall_type t ON t.id = w.wtype ORDER BY w.id",
    )? {
        parts.push(("wall", id, l, t, "Wall", "IfcWall"));
    }
    for (id, l, t) in query(
        "SELECT s.id, s.level, t.name FROM slab s JOIN slab_type t ON t.id = s.stype ORDER BY s.id",
    )? {
        parts.push(("slab", id, l, t, "Slab", "IfcSlab"));
    }
    for (id, l, k) in query(
        "SELECT o.id, w.level, o.kind FROM opening o JOIN wall w ON w.id = o.wall ORDER BY o.id",
    )? {
        let (cat, ifc) = kind_type(&k);
        parts.push(("opening", id, l, cat.to_string(), cat, ifc));
    }

    c.types.push(row(&[
        "Name",
        "CreatedBy",
        "CreatedOn",
        "Category",
        "Description",
        "AssetType",
        "ExtSystem",
        "ExtObject",
        "ExtIdentifier",
    ]));
    // one Type row per (category, type name); a name two categories share gets a suffix
    let mut type_names = HashSet::new();
    let mut type_of: std::collections::HashMap<(&str, String), String> =
        std::collections::HashMap::new();
    for (_, _, _, t, cat, ifc) in &parts {
        if type_of.contains_key(&(*cat, t.clone())) {
            continue;
        }
        let tname = unique(&mut type_names, t);
        type_of.insert((*cat, t.clone()), tname.clone());
        c.types.push(vec![
            tname,
            by.clone(),
            on.clone(),
            cat.to_string(),
            t.clone(),
            "Fixed".into(),
            SYSTEM.into(),
            format!("{ifc}Type"),
            format!("{}:{t}", cat.to_ascii_lowercase()),
        ]);
    }

    c.component.push(row(&[
        "Name",
        "CreatedBy",
        "CreatedOn",
        "TypeName",
        "Space",
        "Description",
        "ExtSystem",
        "ExtObject",
        "ExtIdentifier",
    ]));
    let mut comps = HashSet::new();
    for (table, id, l, t, cat, ifc) in &parts {
        let key = m.element_key(table, *id).map_err(err)?.map(|k| k.0);
        let base = key.clone().unwrap_or_else(|| format!("{cat} {id}"));
        let guid = m.ext_guid(table, *id).map_err(err)?.map(|g| g.1);
        c.component.push(vec![
            unique(&mut comps, &base),
            by.clone(),
            on.clone(),
            type_of[&(*cat, t.clone())].clone(),
            String::new(),
            format!("{cat} on {}", floor_of(*l)),
            SYSTEM.into(),
            ifc.to_string(),
            guid.unwrap_or_else(|| format!("{table}:{id}")),
        ]);
    }
    c.contact = contacts(m, &info, &by, &on)?;
    Ok(c)
}

/// Header of the Contact sheet, COBie 2.4.
const CONTACT_HEAD: [&str; 19] = [
    "Email",
    "CreatedBy",
    "CreatedOn",
    "Category",
    "Company",
    "Phone",
    "ExternalSystem",
    "ExternalObject",
    "ExternalIdentifier",
    "Department",
    "OrganizationCode",
    "GivenName",
    "FamilyName",
    "Street",
    "PostalBox",
    "Town",
    "StateRegion",
    "PostalCode",
    "Country",
];

/// The people of the project, one row each, keyed by the text the other sheets name them with
/// (an email address, else the name as typed): the author, checker and approver of the project
/// information, its client, and the authors and assignees of the issues. Every `CreatedBy` of
/// the other sheets has a row. The first role a person has names the Category.
fn contacts(m: &Model, info: &ddc_model::ProjectInfo, by: &str, on: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows = vec![CONTACT_HEAD.iter().map(|s| s.to_string()).collect::<Vec<_>>()];
    let mut seen = HashSet::new();
    let mut add = |who: &str, role: &str, company: &str, ext: &str, ident: &str| {
        let who = who.trim();
        if who.is_empty() || !seen.insert(who.to_lowercase()) {
            return;
        }
        // "Eva Planner" is a given and a family name; an address or one word is neither
        let (given, family) = match who.rsplit_once(' ') {
            Some((g, f)) if !who.contains('@') => (g.trim(), f.trim()),
            _ => ("", ""),
        };
        let mut r = vec![String::new(); CONTACT_HEAD.len()];
        r[0] = who.to_string();
        r[1] = by.to_string();
        r[2] = on.to_string();
        r[3] = role.to_string();
        r[4] = company.to_string();
        r[6] = SYSTEM.to_string();
        r[7] = ext.to_string();
        r[8] = ident.to_string();
        r[11] = given.to_string();
        r[12] = family.to_string();
        rows.push(r);
    };
    let org = info.organization.as_str();
    add(by, if info.author.is_empty() { "Software" } else { "Author" }, org, "project_info", "author");
    add(&info.checker, "Checker", org, "project_info", "checker");
    add(&info.approver, "Approver", org, "project_info", "approver");
    add(&info.client, "Client", &info.client, "project_info", "client");
    for t in m.topic_all().map_err(err)? {
        let id = format!("issue:{}", t.id);
        add(&t.author, "Issue author", org, "issue", &id);
        add(&t.assignee, "Issue assignee", org, "issue", &id);
    }
    Ok(rows)
}

/// Writes the COBie workbook of `m` to `path`.
pub fn write_cobie_xlsx(m: &Model, path: &Path) -> Result<Cobie, String> {
    let c = collect(m)?;
    let mut wb = Workbook::new();
    let bold = Format::new().set_bold();
    for (sheet, rows) in
        SHEETS
            .iter()
            .zip([&c.facility, &c.floor, &c.space, &c.types, &c.component, &c.contact])
    {
        let ws = wb.add_worksheet();
        ws.set_name(*sheet).map_err(err)?;
        for (r, cells) in rows.iter().enumerate() {
            for (k, v) in cells.iter().enumerate() {
                if r == 0 {
                    ws.write_string_with_format(0, k as u16, v, &bold)
                        .map_err(err)?;
                } else if !v.is_empty() {
                    ws.write_string(r as u32, k as u16, v).map_err(err)?;
                }
            }
        }
        ws.set_freeze_panes(1, 0).map_err(err)?;
    }
    crate::fsutil::replace_durably(path, |p| crate::fsutil::save_book(&mut wb, p).map_err(|e| e.to_string()))
        .map_err(err)?;
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::{open_workbook, Reader, Xlsx};
    use ddc_model::{LayerSpec, OpeningSpec, ProjectInfo, RoomSpec, SlabSpec, Topic, WallSpec};

    fn model_without_author() -> Model {
        let mut m = Model::open(":memory:").unwrap();
        m.set_project_info(&ProjectInfo { name: "Shed".into(), ..Default::default() }).unwrap();
        m.add_level("EG", 0.0).unwrap();
        m
    }

    fn model() -> Model {
        let mut m = Model::open(":memory:").unwrap();
        m.set_project_info(&ProjectInfo {
            name: "House".into(),
            author: "a@b.org".into(),
            ..Default::default()
        })
        .unwrap();
        let l0 = m.add_level("EG", 0.0).unwrap();
        let l1 = m.add_level("OG", 3.0).unwrap();
        let wt = m
            .add_wall_type(
                "ext",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.3,
                }],
            )
            .unwrap();
        let st = m
            .add_slab_type(
                "ext",
                &[LayerSpec {
                    material: "concrete".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let mut walls = vec![];
        for lv in [l0, l1] {
            let w = |a, b| WallSpec {
                a,
                b,
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            };
            walls.extend(
                m.add_walls(&[
                    w((0.0, 0.0), (8.0, 0.0)),
                    w((8.0, 0.0), (8.0, 6.0)),
                    w((8.0, 6.0), (0.0, 6.0)),
                    w((0.0, 6.0), (0.0, 0.0)),
                ])
                .unwrap(),
            );
            m.add_room(&RoomSpec {
                level: lv,
                name: "Hall".into(),
                number: "01".into(),
                point: (4.0, 3.0),
                height: 2.7,
            })
            .unwrap();
            m.add_slab(&SlabSpec {
                level: lv,
                slab_type: st,
                offset: 0.0,
                outer: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
                holes: vec![],
            })
            .unwrap();
        }
        m.add_opening(
            walls[0],
            &OpeningSpec {
                along: 2.0,
                width: 1.0,
                sill: 0.9,
                height: 1.2,
                kind: "window".into(),
            },
        )
        .unwrap();
        m.add_opening(
            walls[1],
            &OpeningSpec {
                along: 1.0,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
        )
        .unwrap();
        m
    }

    #[test]
    fn workbook_has_the_five_sheets_with_one_row_per_object() {
        let m = model();
        let p = std::env::temp_dir().join(format!("ddc_cobie_{}.xlsx", std::process::id()));
        let c = write_cobie_xlsx(&m, &p).unwrap();
        let mut wb: Xlsx<_> = open_workbook(&p).unwrap();
        assert_eq!(wb.sheet_names(), SHEETS.map(String::from).to_vec());
        let count = |wb: &mut Xlsx<_>, s: &str| wb.worksheet_range(s).unwrap().rows().count() - 1;
        assert_eq!(count(&mut wb, "Facility"), 1);
        assert_eq!(count(&mut wb, "Floor"), 2);
        assert_eq!(count(&mut wb, "Space"), 2);
        // wall type, slab type (same name, suffixed), window, door
        assert_eq!(count(&mut wb, "Type"), 4);
        // 8 walls, 2 slabs, 2 openings
        assert_eq!(count(&mut wb, "Component"), 12);
        let _ = ddc_model::fs::remove_file(&p);
        assert_eq!(c.facility[1][0], "House");
        assert_eq!(c.facility[1][1], "a@b.org");
    }

    #[test]
    fn the_contact_sheet_lists_the_people_of_the_project_once_each() {
        let mut m = model();
        m.set_project_info(&ProjectInfo {
            name: "House".into(),
            author: "Eva Planner".into(),
            organization: "ACME Architects".into(),
            checker: "chk@acme.org".into(),
            client: "Bauherr GmbH".into(),
            ..Default::default()
        })
        .unwrap();
        let topic = |title: &str, author: &str, assignee: &str| Topic {
            title: title.into(),
            author: author.into(),
            assignee: assignee.into(),
            ..Default::default()
        };
        m.topic_add(&topic("Door width", "bob@x.org", "eva planner")).unwrap();
        m.topic_add(&topic("Fire wall", "Eva Planner", "Dan Roe")).unwrap();
        let p = std::env::temp_dir().join(format!("ddc_cobie_contact_{}.xlsx", std::process::id()));
        let c = write_cobie_xlsx(&m, &p).unwrap();
        let mut wb: Xlsx<_> = open_workbook(&p).unwrap();
        let _ = ddc_model::fs::remove_file(&p);
        assert!(wb.sheet_names().contains(&"Contact".to_string()), "{:?}", wb.sheet_names());
        let rows: Vec<Vec<String>> = wb
            .worksheet_range("Contact")
            .unwrap()
            .rows()
            .map(|r| r.iter().map(|c| c.to_string()).collect())
            .collect();
        let head: Vec<&str> = rows[0].iter().map(String::as_str).collect();
        assert_eq!(head, CONTACT_HEAD, "COBie 2.4 columns");
        let keys: Vec<&str> = rows[1..].iter().map(|r| r[0].as_str()).collect();
        // author, checker, client, then the issue people; the assignee "eva planner" is the author again
        assert_eq!(keys, ["Eva Planner", "chk@acme.org", "Bauherr GmbH", "bob@x.org", "Dan Roe"]);
        let cat = |k: &str| rows.iter().find(|r| r[0] == k).map(|r| r[3].clone()).unwrap();
        assert_eq!(cat("Eva Planner"), "Author");
        assert_eq!(cat("chk@acme.org"), "Checker");
        assert_eq!(cat("Bauherr GmbH"), "Client");
        assert_eq!(cat("bob@x.org"), "Issue author");
        assert_eq!(cat("Dan Roe"), "Issue assignee");
        let eva = rows.iter().find(|r| r[0] == "Eva Planner").unwrap();
        assert_eq!((eva[4].as_str(), eva[11].as_str(), eva[12].as_str()), ("ACME Architects", "Eva", "Planner"));
        let bob = rows.iter().find(|r| r[0] == "bob@x.org").unwrap();
        assert_eq!((bob[11].as_str(), bob[12].as_str()), ("", ""), "an address is no name");
        // every CreatedBy of every sheet has a contact
        for sheet in [&c.facility, &c.floor, &c.space, &c.types, &c.component, &c.contact] {
            for r in &sheet[1..] {
                assert!(keys.contains(&r[1].as_str()), "CreatedBy {:?} has no contact", r[1]);
            }
        }
    }

    #[test]
    fn a_project_without_an_author_names_the_software_as_its_only_contact() {
        let m = model_without_author();
        let c = collect(&m).unwrap();
        assert_eq!(c.contact.len(), 2, "{:?}", c.contact);
        assert_eq!((c.contact[1][0].as_str(), c.contact[1][3].as_str()), (SYSTEM, "Software"));
        assert_eq!(c.facility[1][1], SYSTEM);
    }

    #[test]
    fn names_are_unique_and_every_reference_resolves() {
        let c = collect(&model()).unwrap();
        for sheet in [&c.floor, &c.space, &c.types, &c.component] {
            let names: HashSet<&String> = sheet[1..].iter().map(|r| &r[0]).collect();
            assert_eq!(names.len(), sheet.len() - 1, "{sheet:?}");
        }
        let floors: HashSet<&String> = c.floor[1..].iter().map(|r| &r[0]).collect();
        assert!(
            c.space[1..].iter().all(|r| floors.contains(&&r[4])),
            "{:?}",
            c.space
        );
        // both rooms are numbered 01: the second is suffixed
        assert_eq!(c.space[1][0], "01");
        assert_eq!(c.space[2][0], "01 (2)");
        let types: HashSet<&String> = c.types[1..].iter().map(|r| &r[0]).collect();
        assert!(
            c.component[1..].iter().all(|r| types.contains(&&r[3])),
            "{:?}",
            c.component
        );
        let cats: Vec<&str> = c.types[1..].iter().map(|r| r[3].as_str()).collect();
        assert_eq!(cats, ["Wall", "Slab", "Window", "Door"]);
    }
}
