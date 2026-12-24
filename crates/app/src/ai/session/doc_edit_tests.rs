// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Materials, sheets, viewports, views and analytical axes through `elem_set`: the value changes as
//! its window writes it, and one undo puts it back.
use super::*;
use crate::editor::Editor;
use crate::geom_props::tests::fixture;
use ddc_model::{AnalyticalAdj, AnRelease, DetailLevel, Model, ViewKey};
use serde_json::json;

/// One elem_set on a plan of its own (a fresh preview each time), then the step's executor on
/// the editor's model and one undo: the value before, after, and back.
fn set_undo<T: PartialEq + std::fmt::Debug>(ed: &mut Editor, target: &str, name: &str, value: &str, read: impl Fn(&Model) -> T) -> (T, T) {
    let before = read(&ed.model);
    let mut r = PureRun::of_editor(ed, "doc_edit");
    let o = r.call("elem_set", &json!({"title": "t", "ref": target, "name": name, "value": value}));
    assert!(!o.is_error, "{target} {name}: {}", o.text);
    let after = read(&r.core.ed.model);
    assert_ne!(after, before, "{target} {name} did not change");
    let (table, id) = target.split_once(':').unwrap();
    crate::elem::api::set(&mut ed.model, table, id.parse().unwrap(), name, value, &ddc_model::TypeScope::All).unwrap();
    assert_eq!(read(&ed.model), after, "{target} {name}: the step writes what the plan showed");
    ed.model.undo().unwrap();
    assert_eq!(read(&ed.model), before, "{target} {name}: one undo puts it back");
    (before, after)
}

#[test]
fn a_material_is_edited_by_elem_set_as_the_materials_window_saves_it() {
    let mut fx = fixture();
    let id = fx.ed.model.add_material(&ddc_model::material_defaults("Doc brick")).unwrap();
    let spec = |m: &Model| m.materials().unwrap().into_iter().find(|x| x.id == id).unwrap().spec;
    let target = format!("material:{id}");
    assert_eq!(set_undo(&mut fx.ed, &target, "color", "#112233", |m| spec(m).color).1, Some(0x112233));
    assert_eq!(set_undo(&mut fx.ed, &target, "density", "1900", |m| spec(m).density).1, Some(1900.0));
    let surf = |m: &Model| m.material_surface("Doc brick").unwrap().roughness;
    assert_eq!(set_undo(&mut fx.ed, &target, "roughness", "0.4", surf).1, Some(0.4));
    let key = ddc_model::BUILTIN_TEXTURES[0];
    let tex = |m: &Model| m.material_textures().unwrap().into_iter().find(|t| t.material == "Doc brick").map(|t| t.tex.source);
    let got = set_undo(&mut fx.ed, &target, "texture", &format!("builtin {key}"), tex).1;
    assert_eq!(got, Some(ddc_model::TextureSource::Builtin(key.into())));
}

#[test]
fn given_values_of_a_material_go_through_elem_set_with_their_source() {
    let mut fx = fixture();
    let id = fx.ed.model.add_material(&ddc_model::material_defaults("Doc steel")).unwrap();
    let target = format!("material:{id}");
    let read = |m: &Model| m.material_values("Doc steel").unwrap();
    let all = r#"{"e_gpa": 210, "poisson": 0.3, "yield_mpa": 235, "source": "certificate 7"}"#;
    let v = set_undo(&mut fx.ed, &target, "calc_values", all, read).1;
    assert_eq!((v[0].si, v[2].si), (Some(210e9), Some(235e6)));
    assert!(v[..3].iter().all(|v| v.agent && !v.given && v.source == "certificate 7"));
    // another number beside the listed source takes no source with it
    let put = |m: &mut Model, v: &str| {
        crate::elem::api::set(m, "material", id, "calc_values", v, &ddc_model::TypeScope::All).unwrap()
    };
    put(&mut fx.ed.model, all);
    let mut back = ddc_model::material_values_to_json(&read(&fx.ed.model));
    back["e_gpa"] = json!(200);
    put(&mut fx.ed.model, &back.to_string());
    let after = read(&fx.ed.model);
    assert_eq!((after[0].source.as_str(), after[2].source.as_str()), ("", "certificate 7"));
    fx.ed.model.undo().unwrap();
    fx.ed.model.undo().unwrap();
    // the typical density the row starts with: stored by the agent it stays unconfirmed
    let confirm = set_undo(&mut fx.ed, &target, "calc_values", r#"{"density_kg_m3": 7850}"#, read);
    assert_eq!((confirm.0[3].si, confirm.0[3].given), (Some(7850.0), false));
    assert_eq!((confirm.1[3].si, confirm.1[3].given, confirm.1[3].agent), (Some(7850.0), false, true));
    // its own listed text back confirms nothing
    let own = ddc_model::material_values_to_json(&read(&fx.ed.model)).to_string();
    let head = fx.ed.model.change_head();
    crate::elem::api::set(&mut fx.ed.model, "material", id, "calc_values", &own, &ddc_model::TypeScope::All).unwrap();
    assert_eq!(fx.ed.model.change_head(), head);
    // a value in the wrong unit is refused with the range
    let mut r = PureRun::of_editor(&fx.ed, "doc_edit");
    let args = json!({"title": "t", "ref": target, "name": "calc_values", "value": r#"{"yield_mpa": 235000000}"#});
    let o = r.call("elem_set", &args);
    assert!(o.is_error && o.text.contains("not plausible"), "{}", o.text);
}

#[test]
fn a_sheet_and_its_viewport_are_edited_by_elem_set_as_the_sheet_view_writes_them() {
    let mut fx = fixture();
    let m = &mut fx.ed.model;
    let level = m.add_level("Doc L", 9.0).unwrap();
    let sheet = m.add_sheet(&ddc_model::SheetDef::new("A-7", "Doc plan")).unwrap();
    let vp = m
        .add_viewport(&ddc_model::ViewportDef {
            sheet,
            view: ddc_model::ViewRef::Plan { level, cut: 1.2 },
            scale: 100.0,
            center: (200.0, 150.0),
            crop: None,
            title: "Plan".into(),
        })
        .unwrap();
    let s = format!("sheet:{sheet}");
    assert_eq!(set_undo(&mut fx.ed, &s, "number", "A-9", |m| m.sheet(sheet).unwrap().number).1, "A-9");
    let tb = set_undo(&mut fx.ed, &s, "title_block", r#"{"drawn": "A. B."}"#, |m| m.sheet(sheet).unwrap().fields).1;
    assert_eq!(tb.get("drawn").map(String::as_str), Some("A. B."));
    let v = format!("viewport:{vp}");
    assert_eq!(set_undo(&mut fx.ed, &v, "scale", "50", |m| m.viewport(vp).unwrap().scale).1, 50.0);
    assert_eq!(set_undo(&mut fx.ed, &v, "crop", "[0, 0, 5, 4]", |m| m.viewport(vp).unwrap().crop).1, Some([0.0, 0.0, 5.0, 4.0]));
}

#[test]
fn a_view_is_edited_by_elem_set_as_the_graphics_window_saves_it() {
    let mut fx = fixture();
    let level = fx.ed.model.add_level("Doc V", 12.0).unwrap();
    let detail = |v: ViewKey| move |m: &Model| m.view_gfx(v).unwrap().effective.detail;
    let p = format!("plan_view:{level}");
    let to = if detail(ViewKey::Plan(level))(&fx.ed.model) == DetailLevel::Fine { "coarse" } else { "fine" };
    set_undo(&mut fx.ed, &p, "detail", to, detail(ViewKey::Plan(level)));
    let cut = set_undo(&mut fx.ed, &p, "range", "[1.5, 0, 0.5, none]", move |m| m.view_gfx(ViewKey::Plan(level)).unwrap().effective.range.cut).1;
    assert_eq!(cut, 1.5);
    set_undo(&mut fx.ed, "view_3d:0", "detail", to, detail(ViewKey::ThreeD));
}

#[test]
fn an_analytical_axis_is_edited_by_elem_set_as_the_axis_panel_commits_it() {
    let mut fx = fixture();
    let beam = fx.ids["beam"];
    let m = &mut fx.ed.model;
    m.set_analytical_adj("beam", &[beam], AnalyticalAdj { start: (0.0, 0.0, 0.1), ..AnalyticalAdj::default() }).unwrap();
    let t = |m: &Model| format!("analytical_adj:{}", m.sql().query_row("SELECT id FROM analytical_adj", [], |r| r.get::<_, i64>(0)).unwrap());
    let adj = move |m: &Model| m.analytical_adj("beam", beam).unwrap().unwrap_or_default();
    let r = t(&fx.ed.model);
    assert_eq!(set_undo(&mut fx.ed, &r, "end", "[0, 0, 0.2]", move |m| adj(m).end).1, (0.0, 0.0, 0.2));
    let r = t(&fx.ed.model);
    assert_eq!(set_undo(&mut fx.ed, &r, "release_start", "pinned", move |m| adj(m).release_start).1, Some(AnRelease::Pinned));
}

#[test]
fn a_view_phase_and_filter_are_set_by_elem_set_as_the_phase_bar_sets_them() {
    let mut fx = fixture();
    let level = fx.ed.model.add_level("Phase L", 6.0).unwrap();
    let phases = fx.ed.model.phases().unwrap();
    let (first, last) = (phases.first().unwrap().clone(), phases.last().unwrap().clone());
    assert_ne!(first.id, last.id, "the project starts with more than one phase");
    let vp = |v: ViewKey| move |m: &Model| m.view_phase(v).unwrap();
    // by id and by name, on a plan and on the 3D view; the phase bar calls the same set_view_phase
    let plan = format!("plan_view:{level}");
    let got = set_undo(&mut fx.ed, &plan, "phase", &format!("[{}, \"demolition\"]", first.id), vp(ViewKey::Plan(level))).1;
    assert_eq!((got.phase, got.filter), (first.id, ddc_model::PhaseFilter::Demolition));
    let by_name = format!("[\"{}\", \"new\"]", last.name.to_uppercase());
    let got = set_undo(&mut fx.ed, "view_3d:0", "phase", &by_name, vp(ViewKey::ThreeD)).1;
    assert_eq!((got.phase, got.filter), (last.id, ddc_model::PhaseFilter::NewOnly));
    // an unknown phase or filter is refused and named
    let mut r = PureRun::of_editor(&fx.ed, "phase_bad");
    for v in ["[\"Nowhere\", \"all\"]", "[1, \"sideways\"]"] {
        let o = r.call("elem_set", &json!({"title": "t", "ref": plan, "name": "phase", "value": v}));
        assert!(o.is_error, "{v}: {}", o.text);
    }
}
