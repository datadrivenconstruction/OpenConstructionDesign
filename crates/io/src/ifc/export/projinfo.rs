// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Project information on the IFC project: Name, LongName, Phase, a `DDC_ProjectInfo` property
//! set with every non-empty field, and the postal address on IFCSITE and IFCBUILDING.

use ddc_model::{Model, ProjectInfo};

use super::{Ctx, NONE};
use crate::ifc::step::{list, r, text};

/// Name written when the model has none.
const DEFAULT_NAME: &str = "Project";

pub(super) fn load(model: &Model) -> Result<ProjectInfo, String> {
    model
        .project_info()
        .map(|p| p.trimmed())
        .map_err(|e| format!("project info: {e}"))
}

pub(super) fn name(info: &ProjectInfo) -> &str {
    if info.name.is_empty() {
        DEFAULT_NAME
    } else {
        &info.name
    }
}

/// IFCPROJECT attributes after Description: ObjectType, LongName, Phase.
pub(super) fn head(info: &ProjectInfo) -> [String; 3] {
    let opt = |v: &str| if v.is_empty() { NONE.to_string() } else { text(v) };
    [NONE.to_string(), opt(&info.name), opt(&info.stage)]
}

/// One IFCPOSTALADDRESS (one line per text line); `$` without an address.
pub(super) fn address(c: &mut Ctx, info: &ProjectInfo) -> String {
    let lines: Vec<String> = info
        .address
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(text)
        .collect();
    if lines.is_empty() {
        return NONE.to_string();
    }
    let id = c.s.add(
        "IFCPOSTALADDRESS",
        &[
            ".SITE.".to_string(),
            NONE.to_string(),
            NONE.to_string(),
            NONE.to_string(),
            format!("({})", lines.join(",")),
            NONE.to_string(),
            NONE.to_string(),
            NONE.to_string(),
            NONE.to_string(),
            NONE.to_string(),
        ],
    );
    r(id)
}

/// The property set on the project; nothing when every field is empty.
/// `credit` (attribution of open map data in the model) is added as `MapDataAttribution`.
pub(super) fn pset(c: &mut Ctx, project: u32, info: &ProjectInfo, credit: &str) {
    let props: Vec<u32> = info
        .fields()
        .into_iter()
        .chain([("MapDataAttribution", credit)])
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| {
            c.s.add(
                "IFCPROPERTYSINGLEVALUE",
                &[
                    text(k),
                    NONE.to_string(),
                    format!("IFCTEXT({})", text(v)),
                    NONE.to_string(),
                ],
            )
        })
        .collect();
    if props.is_empty() {
        return;
    }
    let set = c.rooted("IFCPROPERTYSET", "project-pset", 0, "DDC_ProjectInfo", &[list(&props)]);
    c.rel(
        "IFCRELDEFINESBYPROPERTIES",
        "project-pset-rel",
        0,
        &[list(&[project]), r(set)],
    );
}

/// `DDC_CalcReview` on the project: for every calculated result (structural run, heating and
/// cooling loads) its status code (`unchecked`, `checked`, `changed_since_check`) and who checked
/// it and when. Nothing when the project has no calculation result.
pub(super) fn review_pset(c: &mut Ctx, project: u32, model: &Model) {
    let Ok(items) = model.review_items() else {
        return;
    };
    let run = model.calc_runs().ok().and_then(|v| v.into_iter().next());
    let mut props = vec![];
    for i in &items {
        let (by, date) = i.state.by_date().unwrap_or(("", ""));
        let mut rows = vec![(i.kind.to_string(), i.state.code().to_string())];
        if i.values != ddc_model::RunValues::Same {
            rows.push((format!("{}.material_values", i.kind), i.values.code().to_string()));
        }
        if i.lacks_weight {
            rows.push((format!("{}.own_weight", i.kind), "not_counted".to_string()));
        }
        if !i.origin.is_empty() {
            let codes: Vec<&str> = i.origin.iter().map(|k| k.trim_start_matches("materials.run_values_")).collect();
            rows.push((format!("{}.material_origin", i.kind), codes.join(",")));
        }
        if !by.is_empty() {
            rows.push((format!("{}.by", i.kind), by.to_string()));
            rows.push((format!("{}.date", i.kind), date.to_string()));
        }
        if let Some(r) = run.as_ref().filter(|_| i.kind == "structural") {
            rows.push(("structural.status".into(), r.status.clone()));
            for (n, x) in r.notes().iter().enumerate() {
                rows.push((format!("structural.note.{}", n + 1), x.english()));
            }
        }
        for (k, v) in rows {
            let id = c.s.add(
                "IFCPROPERTYSINGLEVALUE",
                &[text(&k), NONE.to_string(), format!("IFCTEXT({})", text(&v)), NONE.to_string()],
            );
            props.push(id);
        }
    }
    if props.is_empty() {
        return;
    }
    let set = c.rooted("IFCPROPERTYSET", "review-pset", 0, "DDC_CalcReview", &[list(&props)]);
    c.rel("IFCRELDEFINESBYPROPERTIES", "review-pset-rel", 0, &[list(&[project]), r(set)]);
}

/// FILE_NAME name of an export: the project name as a file name.
pub(super) fn file_name(model: &Model) -> String {
    let info = load(model).unwrap_or_default();
    let n: String = name(&info)
        .chars()
        .map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    format!("{}.ifc", n.trim())
}

/// `opts` with the author and organization of the project information, unless set.
pub(super) fn with_author(model: &Model, opts: &super::post::IfcOptions) -> super::post::IfcOptions {
    let mut o = opts.clone();
    if let Ok(info) = load(model) {
        if o.author.is_empty() {
            o.author = info.author;
        }
        if o.organization.is_empty() {
            o.organization = info.organization;
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use crate::ifc::{export_ifc, import_ifc};
    use ddc_model::{CalcRun, Model, ProjectInfo};

    fn run() -> CalcRun {
        CalcRun {
            id: 0,
            created: 0,
            input_hash: "h1".into(),
            fem_version: "fem".into(),
            status: "ok".into(),
            stats: serde_json::json!({}),
            pinned: false,
            src: "manual".into(),
            note: String::new(),
        }
    }

    #[test]
    fn calc_results_carry_their_engineer_check_in_the_export() {
        let mut m = Model::open(":memory:").unwrap();
        assert!(!export_ifc(&m).unwrap().contains("DDC_CalcReview"), "no result, no set");
        let id = m.add_calc_run(&run(), &[]).unwrap();
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("'DDC_CalcReview'") && t.contains("IFCTEXT('unchecked')"), "{t}");
        m.review_mark(&ddc_model::scope_run(id), "A. Engineer", "2026-12-20", "h1").unwrap();
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("IFCTEXT('checked')") && t.contains("IFCTEXT('A. Engineer')") && t.contains("IFCTEXT('2026-12-20')"), "{t}");
        assert!(!t.contains("IFCTEXT('unchecked')"));
        let mut r = run();
        r.status = "suspect".into();
        r.stats = serde_json::json!({ "lost": 17280.0 });
        m.add_calc_run(&r, &[]).unwrap();
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("IFCTEXT('suspect')") && t.contains("17.3 t of slabs and loads found no support"), "{t}");
        assert!(!t.contains("structural.material_values"));
        let l0 = m.add_level("L0", 0.0).unwrap();
        let t = m.add_member_type("S", &ddc_geom::member::Shape::Rect { b: 0.2, h: 0.2 }, "Steel").unwrap();
        let c = ddc_model::ColumnSpec {
            level: l0,
            top_level: None,
            member_type: t,
            structural: true,
            at: (0.0, 0.0),
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.0,
            top_at: None,
        };
        m.add_column(&c).unwrap();
        let old = ddc_model::CalcRun { stats: serde_json::json!({ "materials": { "Steel": [1.0, 1.0, 1.0] } }), ..run() };
        m.add_calc_run(&old, &[]).unwrap();
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("'structural.material_values'") && t.contains("IFCTEXT('other')"), "{t}");
    }

    #[test]
    fn a_result_without_own_weight_says_so_in_the_export() {
        let m = Model::open(":memory:").unwrap();
        let with = |d: f64| ddc_model::CalcRun { stats: serde_json::json!({ "materials": { "X": [1.0, 1.0, d] } }), ..run() };
        m.add_calc_run(&with(7850.0), &[]).unwrap();
        assert!(!export_ifc(&m).unwrap().contains("structural.own_weight"));
        m.add_calc_run(&with(0.0), &[]).unwrap();
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("'structural.own_weight'") && t.contains("IFCTEXT('not_counted')"), "{t}");
    }

    fn model_with(info: &ProjectInfo) -> Model {
        let mut m = Model::open(":memory:").unwrap();
        m.set_project_info(info).unwrap();
        m
    }

    fn sample() -> ProjectInfo {
        ProjectInfo {
            name: "Tower \u{041D}\u{043E}\u{0432}\u{044B}\u{0439} it's".into(),
            number: "P-2026/07".into(),
            address: "Main St 1\n\u{041C}\u{043E}\u{0441}\u{043A}\u{0432}\u{0430} 101000".into(),
            stage: "Design".into(),
            client: "ACME".into(),
            ..ProjectInfo::default()
        }
    }

    #[test]
    fn open_map_data_in_the_model_is_credited_in_the_ifc() {
        let mut m = model_with(&sample());
        let plain = export_ifc(&m).unwrap();
        assert!(!plain.contains("OpenStreetMap") && !plain.contains("MapDataAttribution"));
        m.add_site_layer(&ddc_model::SiteLayerNew {
            name: "map".into(),
            source: format!("{}.geojson", crate::site::web::MAP_SOURCE),
            src_crs: "EPSG:4326".into(),
            n_items: 0,
            data: r#"{"items":[]}"#.into(),
        })
        .unwrap();
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("'MapDataAttribution'"), "{t}");
        assert!(t.contains("OpenStreetMap contributors, ODbL')"), "{}", t.lines().find(|l| l.contains("OpenStreetMap")).unwrap_or(""));
        // without project fields the credit still makes the property set
        let mut bare = model_with(&ProjectInfo::default());
        bare.add_site_layer(&ddc_model::SiteLayerNew { name: "m".into(), source: crate::site::web::MAP_SOURCE.into(), src_crs: String::new(), n_items: 0, data: r#"{"items":[]}"#.into() }).unwrap();
        assert!(export_ifc(&bare).unwrap().contains("'MapDataAttribution'"));
    }

    #[test]
    fn export_writes_name_number_address() {
        let t = export_ifc(&model_with(&sample())).unwrap();
        assert!(t.contains("=IFCPROJECT("));
        assert!(
            t.contains(r"\X2\041D\X0\\X2\043E\X0\\X2\0432\X0\\X2\044B\X0\\X2\0439\X0\"),
            "cyrillic escaped per char"
        );
        assert!(t.is_ascii());
        assert!(t.contains("it''s"));
        assert!(t.contains("'DDC_ProjectInfo'"));
        assert!(t.contains("IFCTEXT('P-2026/07')"));
        assert!(t.contains("=IFCPOSTALADDRESS(.SITE.,$,$,$,('Main St 1',"));
        assert!(t.contains("'Design'"));
        let site = t.lines().find(|l| l.contains("=IFCSITE(")).unwrap();
        let bld = t.lines().find(|l| l.contains("=IFCBUILDING(")).unwrap();
        assert!(!site.ends_with(",$);") && !bld.ends_with(",$);"));
    }

    #[test]
    fn project_info_ifc_round_trip() {
        let src = sample();
        let t = export_ifc(&model_with(&src)).unwrap();
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let got = d.project_info().unwrap();
        assert_eq!(got.name, src.name);
        assert_eq!(got.number, src.number);
        assert_eq!(got.address, src.address);
        assert_eq!(got.stage, src.stage);
        assert_eq!(got.client, src.client);
    }

    #[test]
    fn empty_info_exports_default_name_and_no_address() {
        let t = export_ifc(&Model::open(":memory:").unwrap()).unwrap();
        assert!(t.contains("=IFCPROJECT("));
        assert!(t.contains(",'Project',$,$,$,"));
        assert!(!t.contains("IFCPOSTALADDRESS"));
        assert!(!t.contains("DDC_ProjectInfo"));
    }

    #[test]
    fn import_without_pset_keeps_name() {
        let t = export_ifc(&Model::open(":memory:").unwrap()).unwrap();
        let mut d = model_with(&ProjectInfo {
            name: "Keep".into(),
            number: "7".into(),
            ..ProjectInfo::default()
        });
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let got = d.project_info().unwrap();
        assert_eq!((got.name.as_str(), got.number.as_str()), ("Keep", "7"));
    }

    #[test]
    fn foreign_file_name_and_postal_address() {
        let t = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('a.ifc','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0000000000000000000001',$,'Hospital',$,$,'Hospital North','Phase 2',$,$);\n\
#2=IFCPOSTALADDRESS($,$,$,$,('Road 5'),$,'Town','Reg','12345','Land');\n\
#3=IFCSITE('0000000000000000000002',$,'S',$,$,$,$,$,.ELEMENT.,$,$,$,$,#2);\n\
ENDSEC;\nEND-ISO-10303-21;\n";
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let got = d.project_info().unwrap();
        assert_eq!(got.name, "Hospital");
        assert_eq!(got.stage, "Phase 2");
        assert_eq!(got.address, "Road 5\n12345 Town\nReg\nLand");
    }

    fn ops(m: &Model) -> i64 {
        m.sql()
            .query_row("SELECT count(*) FROM op", [], |r| r.get(0))
            .unwrap()
    }

    fn local() -> ProjectInfo {
        ProjectInfo {
            name: "Keep".into(),
            stage: "Old".into(),
            ..ProjectInfo::default()
        }
    }

    #[test]
    fn import_with_project_info_is_one_undo_step() {
        let t = export_ifc(&model_with(&sample())).unwrap();
        let mut d = Model::open(":memory:").unwrap();
        let before = ops(&d);
        import_ifc(&mut d, t.as_bytes()).unwrap();
        assert_eq!(ops(&d), before + 1, "one journal entry");
        assert_eq!(d.project_info().unwrap(), sample());
        d.undo().unwrap();
        assert_eq!(d.project_info().unwrap(), ProjectInfo::default());
        assert_eq!(ops(&d), before);
    }

    #[test]
    fn undo_restores_local_info_and_add_keeps_local_name() {
        let t = export_ifc(&model_with(&sample())).unwrap();
        let mut d = model_with(&local());
        let before = ops(&d);
        import_ifc(&mut d, t.as_bytes()).unwrap();
        assert_eq!(ops(&d), before + 1);
        let got = d.project_info().unwrap();
        assert_eq!(got.name, "Keep");
        assert_eq!(got.stage, "Old");
        assert_eq!(got.number, "P-2026/07", "empty field filled from the file");
        d.undo().unwrap();
        assert_eq!(d.project_info().unwrap(), local());
    }

    #[test]
    fn new_project_takes_file_name() {
        let t = export_ifc(&model_with(&sample())).unwrap();
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        assert_eq!(d.project_info().unwrap().name, sample().name);
    }

    #[test]
    fn big_path_is_one_undo_step_and_keeps_local() {
        use crate::ifc::big::commit_plan;
        use crate::ifc::import::plan_bytes;
        let t = export_ifc(&model_with(&sample())).unwrap();
        let pl = plan_bytes(t.as_bytes()).unwrap();
        let mut fresh = Model::open(":memory:").unwrap();
        let b0 = ops(&fresh);
        commit_plan(&mut fresh, &pl).unwrap();
        assert_eq!(ops(&fresh), b0 + 1);
        assert_eq!(fresh.project_info().unwrap().name, sample().name);
        fresh.undo().unwrap();
        assert_eq!(fresh.project_info().unwrap(), ProjectInfo::default());

        let mut d = model_with(&local());
        let b1 = ops(&d);
        commit_plan(&mut d, &pl).unwrap();
        assert_eq!(ops(&d), b1 + 1);
        assert_eq!(d.project_info().unwrap().name, "Keep");
        d.undo().unwrap();
        assert_eq!(d.project_info().unwrap(), local());
    }
}
