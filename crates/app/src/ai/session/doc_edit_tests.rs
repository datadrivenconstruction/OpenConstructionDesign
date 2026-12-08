// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Materials, sheets, viewports, views, dimensions and analytical axes through `elem_set`: the
//! value changes as its window or tool writes it, and one undo puts it back.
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
fn a_dimension_is_found_set_and_deleted_by_the_ai_as_the_dimension_tool_does() {
    use ddc_model::{DimKind, DimRef, DimSpec};
    let mut fx = fixture();
    let level = fx.ed.model.add_level("Doc D", 15.0).unwrap();
    let spec = DimSpec {
        level,
        kind: DimKind::Linear,
        refs: vec![DimRef::Point((0.0, 0.0)), DimRef::Point((4.0, 0.0))],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 0.5,
        tier: -1,
        auto: false,
    };
    let id = fx.ed.model.add_dims(&[spec]).unwrap()[0];
    let read = move |m: &Model| m.dims(level).unwrap().into_iter().find(|a| a.id == id).map(|a| (a.spec.offset, a.spec.side));
    let t = format!("dim:{id}");
    let mut r = PureRun::of_editor(&fx.ed, "dim_describe");
    let o = r.call("elem_describe", &json!({"ref": t}));
    assert!(!o.is_error && o.text.contains("offset") && o.text.contains("side"), "{}", o.text);
    let o = r.call("get_element", &json!({"ref": t}));
    assert!(!o.is_error, "{}", o.text);
    assert_eq!(set_undo(&mut fx.ed, &t, "offset", "1.25", read).1, Some((1.25, 1.0)));
    assert_eq!(set_undo(&mut fx.ed, &t, "side", "-1", read).1, Some((0.5, -1.0)));

    let mut r = PureRun::of_editor(&fx.ed, "dim_update");
    let o = r.call("update_elements", &json!({"title": "t", "target": {"refs": [t]}, "set": {"offset": 2}}));
    assert!(!o.is_error, "{}", o.text);
    r.apply(&mut fx.ed, &ddc_model::ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    assert_eq!(read(&fx.ed.model), Some((2.0, 1.0)), "update_elements moves the line");
    fx.ed.model.undo().unwrap();
    assert_eq!(read(&fx.ed.model), Some((0.5, 1.0)), "one undo puts the line back");

    let mut r = PureRun::of_editor(&fx.ed, "dim_delete");
    let o = r.call("delete_elements", &json!({"title": "t", "target": {"refs": [t]}}));
    assert!(!o.is_error, "{}", o.text);
    r.apply(&mut fx.ed, &ddc_model::ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    assert_eq!(read(&fx.ed.model), None, "the dimension is deleted");
    fx.ed.model.undo().unwrap();
    assert_eq!(read(&fx.ed.model), Some((0.5, 1.0)), "one undo brings it back");
}
