// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family parameters edited on a placed instance: reference planes, dimension to parameter,
//! formulas, "Show if" and the types table; each edit is one undo step and moves nothing by itself.

use ddc_geom::component::{Kind, Lod, Value};
use ddc_model::{CompSpec, Model, PlaneRule};

const SHELF: &str = r#"family Shelf Unit
category furniture
param Width length type 1000mm
param Depth length type 400mm
param Height length type 1800mm
param Board length type 20mm
ref Left x = 0
ref Right x = 1000mm
ref Front y = 0
ref Back y = Depth
extrude Side rect(Left, Front, Left + Board, Back) z(0, Height)
extrude Shelf rect(Left, Front, Right, Back) z(900mm, 900mm + Board)
extrude Mid rect((Left + Right) / 2, Front, (Left + Right) / 2 + Board, Back) z(0, Height)
type "Standard" Width=1000mm
type "Deep" Width=1000mm, Depth=600mm
"#;

struct Fx {
    m: Model,
    fid: i64,
    a: i64,
    b: i64,
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let fid = m.load_family(SHELF).unwrap();
    let std_t = m.comp_type_id(fid, "Standard").unwrap().unwrap();
    let deep = m.comp_type_id(fid, "Deep").unwrap().unwrap();
    let a = m
        .add_component(&CompSpec::at(level, std_t, 0.0, 0.0))
        .unwrap();
    let b = m
        .add_component(&CompSpec::at(level, deep, 5.0, 0.0))
        .unwrap();
    Fx { m, fid, a, b }
}

fn plane(m: &Model, inst: i64, name: &str) -> f64 {
    m.comp_planes(inst)
        .unwrap()
        .into_iter()
        .find(|p| p.name == name)
        .unwrap()
        .at
}

fn bbox_x(m: &Model, inst: i64) -> f64 {
    let (_, _, b) = m.component_built(inst, Lod::Medium).unwrap();
    b.bbox[1].x - b.bbox[0].x
}

fn parts(m: &Model, inst: i64) -> Vec<String> {
    let (_, _, b) = m.component_built(inst, Lod::Medium).unwrap();
    b.parts.into_iter().map(|p| p.name).collect()
}

#[test]
fn planes_in_world_follow_the_placement() {
    let fx = fx();
    let p = fx.m.comp_planes(fx.b).unwrap();
    let right = p.iter().find(|x| x.name == "Right").unwrap();
    assert_eq!(right.rule, PlaneRule::Fixed);
    assert!(
        right.corners.iter().all(|c| (c.0 - 6.0).abs() < 1e-9),
        "{right:?}"
    );
    let back = p.iter().find(|x| x.name == "Back").unwrap();
    assert_eq!(back.rule, PlaneRule::Formula("Depth".into()));
    assert!((back.at - 0.6).abs() < 1e-9);
}

#[test]
fn dim_to_param_drives_plane() {
    let mut fx = fx();
    let before = fx.m.family(fx.fid).unwrap();
    fx.m.comp_dim_to_param(fx.a, "Left", "Right", "Span", false)
        .unwrap();
    // nothing moved, Right is now free and driven by Span
    assert!((plane(&fx.m, fx.a, "Right") - 1.0).abs() < 1e-9);
    let rule =
        fx.m.comp_planes(fx.a)
            .unwrap()
            .into_iter()
            .find(|p| p.name == "Right")
            .unwrap()
            .rule;
    assert_eq!(rule, PlaneRule::Param("Span".into()));
    let t = fx.m.component(fx.a).unwrap().ctype;
    let mut vals = fx.m.comp_type_values(t).unwrap();
    assert!(vals.contains(&("Span".into(), Value::Num(1.0))), "{vals:?}");
    // the parameter drives the plane and the body bound to it
    vals.retain(|v| v.0 != "Span");
    vals.push(("Span".into(), Value::Num(1.6)));
    fx.m.set_comp_type_values(t, &vals).unwrap();
    assert!((plane(&fx.m, fx.a, "Right") - 1.6).abs() < 1e-9);
    assert!((bbox_x(&fx.m, fx.a) - 1.6).abs() < 1e-9);
    // the other type kept its width
    assert!((plane(&fx.m, fx.b, "Right") - 1.0).abs() < 1e-9);
    fx.m.undo().unwrap();
    fx.m.undo().unwrap();
    assert_eq!(fx.m.family(fx.fid).unwrap(), before, "one undo step");
    assert!(fx
        .m
        .comp_type_values(t)
        .unwrap()
        .iter()
        .all(|v| v.0 != "Span"));
}

#[test]
fn dim_to_param_refuses_with_a_reason() {
    let mut fx = fx();
    let e =
        fx.m.comp_dim_to_param(fx.a, "Left", "Front", "X", false)
            .unwrap_err();
    assert!(e.to_string().contains("parallel"), "{e}");
    let e =
        fx.m.comp_dim_to_param(fx.a, "Left", "Right", "Depth", false)
            .unwrap_err();
    assert!(e.to_string().contains("already used"), "{e}");
    // Front is pinned to a number, Back follows Depth: Front is freed, then Back stays a formula
    fx.m.comp_dim_to_param(fx.a, "Front", "Back", "D2", true)
        .unwrap();
    let e =
        fx.m.comp_dim_to_param(fx.a, "Front", "Back", "D3", true)
            .unwrap_err();
    assert!(e.to_string().contains("D3"), "{e}");
}

#[test]
fn instance_dim_writes_every_instance() {
    let mut fx = fx();
    fx.m.comp_dim_to_param(fx.b, "Front", "Back", "Reach", true)
        .unwrap();
    let a = fx.m.component(fx.a).unwrap().values;
    let b = fx.m.component(fx.b).unwrap().values;
    assert!(a.contains(&("Reach".into(), Value::Num(0.4))), "{a:?}");
    assert!(b.contains(&("Reach".into(), Value::Num(0.6))), "{b:?}");
}

#[test]
fn formula_takes_over_stored_values_in_one_step() {
    let mut fx = fx();
    let before = fx.m.family(fx.fid).unwrap();
    // Depth has a stored value on type Deep; a formula replaces it
    fx.m.family_set_param(fx.fid, "Depth", Kind::Length, false, "= Width / 2 - 50mm")
        .unwrap();
    assert!((plane(&fx.m, fx.b, "Back") - 0.45).abs() < 1e-9);
    // derived quantities follow the new definition
    let q = fx.m.component_quantities(fx.b).unwrap().bbox;
    assert!((q[1].1 - q[0].1 - 0.45).abs() < 1e-6, "{q:?}");
    let t = fx.m.component(fx.b).unwrap().ctype;
    assert!(fx
        .m
        .comp_type_values(t)
        .unwrap()
        .iter()
        .all(|v| v.0 != "Depth"));
    fx.m.undo().unwrap();
    assert_eq!(fx.m.family(fx.fid).unwrap(), before);
    assert!((plane(&fx.m, fx.b, "Back") - 0.6).abs() < 1e-9);
}

#[test]
fn scope_change_moves_values_and_nothing_moves() {
    let mut fx = fx();
    fx.m.family_set_param(fx.fid, "Depth", Kind::Length, true, "400mm")
        .unwrap();
    assert!((plane(&fx.m, fx.b, "Back") - 0.6).abs() < 1e-9);
    assert!(fx
        .m
        .component(fx.b)
        .unwrap()
        .values
        .contains(&("Depth".into(), Value::Num(0.6))));
    fx.m.family_set_param(fx.fid, "Depth", Kind::Length, false, "400mm")
        .unwrap();
    assert!((plane(&fx.m, fx.b, "Back") - 0.6).abs() < 1e-9);
    let e =
        fx.m.family_set_param(fx.fid, "Depth", Kind::Angle, false, "10deg")
            .unwrap_err();
    assert!(e.to_string().contains("kind"), "{e}");
}

#[test]
fn visibility_param_hides_body() {
    let mut fx = fx();
    fx.m.family_set_visible(fx.fid, "Mid", Some("Width > 1200mm"))
        .unwrap();
    assert!(!parts(&fx.m, fx.a).contains(&"Mid".to_string()));
    let t = fx.m.component(fx.a).unwrap().ctype;
    fx.m.set_comp_type_values(t, &[("Width".into(), Value::Num(1.5))])
        .unwrap();
    // Width does not move Right (pinned to a number), the condition reads it all the same
    assert!(parts(&fx.m, fx.a).contains(&"Mid".to_string()));
    assert!(!parts(&fx.m, fx.b).contains(&"Mid".to_string()));
    fx.m.undo().unwrap();
    fx.m.undo().unwrap();
    assert!(parts(&fx.m, fx.a).contains(&"Mid".to_string()));
    let e =
        fx.m.family_set_visible(fx.fid, "Nope", Some("1"))
            .unwrap_err();
    assert!(e.to_string().contains("Nope"), "{e}");
}

#[test]
fn types_paste_from_a_spreadsheet_in_one_step() {
    let mut fx = fx();
    let n0 = fx.m.comp_types(fx.fid).unwrap().len();
    let tsv = "Type\tWidth (mm)\tDepth (mm)\r\nStandard\t1200\t\r\nWide\t1600\t450,5\r\n";
    assert_eq!(fx.m.family_paste_types(fx.fid, tsv).unwrap(), 2);
    let t = fx.m.family_types_table(fx.fid).unwrap();
    let col = |n: &str| t.columns.iter().position(|c| c.name == n).unwrap();
    let row = |n: &str| t.rows.iter().find(|r| r.name == n).unwrap();
    assert_eq!(row("Standard").values[col("Width")], Value::Num(1.2));
    assert_eq!(
        row("Standard").values[col("Depth")],
        Value::Num(0.4),
        "empty cell keeps the value"
    );
    assert_eq!(row("Wide").values[col("Depth")], Value::Num(0.4505));
    assert_eq!(
        row("Deep").values[col("Depth")],
        Value::Num(0.6),
        "types not pasted stay"
    );
    assert_eq!(fx.m.comp_types(fx.fid).unwrap().len(), n0 + 1);
    fx.m.undo().unwrap();
    assert_eq!(fx.m.comp_types(fx.fid).unwrap().len(), n0);
    for (bad, why) in [
        ("Type\tWidth\nX\t800", "no unit"),
        ("Type\tColour\nX\t1", "no such parameter"),
        ("Type\tWidth (mm)\nX\t800\nX\t900", "twice"),
    ] {
        let e = fx.m.family_paste_types(fx.fid, bad).unwrap_err();
        assert!(e.to_string().contains(why), "{bad}: {e}");
    }
}
