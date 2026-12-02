// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;
use crate::{CompSpec, GridSpec, LayerSpec, ParamSpec, WallSpec};

const BOX: &str = "ddcf 2
family Box
category furniture
host floor
param W length type 600mm
param H length instance 500mm
param Half length type = W / 2
type \"A\" W=600mm
type \"B\" W=800mm
extrude Body rect(-W / 2, -W / 2, W / 2, W / 2) z(0, H) show(3d, elev)
symbol rect(-W / 2, -W / 2, W / 2, W / 2)
";

const PLAIN: &str = "ddcf 2
family Plain
category furniture
host floor
type \"P\"
extrude Body rect(-200mm, -200mm, 200mm, 200mm) z(0mm, 400mm) show(3d, elev)
symbol rect(-200mm, -200mm, 200mm, 200mm)
";

struct Fx {
    m: Model,
    lv: i64,
    wt: i64,
    walls: [i64; 2],
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let l = LayerSpec {
        material: "c".into(),
        thickness: 0.2,
    };
    let wt = m.add_wall_type("W-200", &[l.clone()]).unwrap();
    m.add_wall_type(
        "W-300",
        &[LayerSpec {
            thickness: 0.3,
            ..l
        }],
    )
    .unwrap();
    let wall = |m: &mut Model, y: f64| {
        m.add_wall(&WallSpec {
            a: (0.0, y),
            b: (5.0, y),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap()
    };
    let walls = [wall(&mut m, 0.0), wall(&mut m, 10.0)];
    Fx { m, lv, wt, walls }
}

fn param(m: &mut Model, name: &str, per_type: bool, cat: &str) -> i64 {
    m.add_param(&ParamSpec {
        name: name.into(),
        ptype: ParamType::Text,
        per_type,
        unit: String::new(),
        group: String::new(),
        guid: None,
        categories: vec![cat.into()],
    })
    .unwrap()
}

fn row<'a>(rows: &'a [ParamRow], name: &str) -> &'a ParamRow {
    rows.iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no row {name}: {rows:#?}"))
}

fn value(m: &Model, t: &str, id: i64, name: &str) -> Option<String> {
    row(&m.elem_params(t, id).unwrap(), name).value.clone()
}

#[test]
fn wall_lists_type_project_and_columns() {
    let mut f = fx();
    param(&mut f.m, "Mark", false, "wall");
    param(&mut f.m, "Fire", true, "wall");
    let rows = f.m.elem_params("wall", f.walls[0]).unwrap();
    let t = row(&rows, TYPE_ROW);
    assert_eq!((t.kind, t.origin, t.editable), ("type", Origin::Type, true));
    assert_eq!(t.value.as_deref(), Some("W-200"));
    assert!(row(&rows, "Mark").instance && !row(&rows, "Fire").instance);
    assert!(rows
        .iter()
        .any(|r| r.origin == Origin::Column && !r.editable));
    // the type column is the Type row, not a raw number
    assert!(!rows.iter().any(|r| r.name == "wtype"));
}

#[test]
fn wall_set_type_by_name_is_one_undo_step() {
    let mut f = fx();
    f.m.elem_set("wall", f.walls[0], TYPE_ROW, "W-300", &Scope::Auto)
        .unwrap();
    assert_eq!(
        value(&f.m, "wall", f.walls[0], TYPE_ROW).as_deref(),
        Some("W-300")
    );
    f.m.undo().unwrap();
    assert_eq!(
        value(&f.m, "wall", f.walls[0], TYPE_ROW).as_deref(),
        Some("W-200")
    );
    assert!(f
        .m
        .elem_set("wall", f.walls[0], TYPE_ROW, "nope", &Scope::Auto)
        .is_err());
    let names: Vec<String> =
        f.m.elem_type_options("wall", f.walls[0])
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect();
    assert!(names.contains(&"W-200".to_string()) && names.contains(&"W-300".to_string()));
}

#[test]
fn instance_project_value_set_and_undo() {
    let mut f = fx();
    param(&mut f.m, "Mark", false, "wall");
    f.m.elem_set("wall", f.walls[0], "Mark", "W1", &Scope::Auto)
        .unwrap();
    assert_eq!(
        value(&f.m, "wall", f.walls[0], "Mark").as_deref(),
        Some("W1")
    );
    assert_eq!(value(&f.m, "wall", f.walls[1], "Mark"), None);
    f.m.undo().unwrap();
    assert_eq!(value(&f.m, "wall", f.walls[0], "Mark"), None);
}

#[test]
fn shared_type_value_asks_all_or_new_type() {
    let mut f = fx();
    param(&mut f.m, "Fire", true, "wall");
    let [a, b] = f.walls;
    assert_eq!(f.m.elem_type_users("wall", a).unwrap(), 2);
    let e =
        f.m.elem_set("wall", a, "Fire", "EI60", &Scope::Auto)
            .unwrap_err();
    assert!(matches!(e, Error::SharedType { users: 2, .. }), "{e}");
    f.m.elem_set("wall", a, "Fire", "EI60", &Scope::All)
        .unwrap();
    assert_eq!(value(&f.m, "wall", b, "Fire").as_deref(), Some("EI60"));
    f.m.elem_set(
        "wall",
        a,
        "Fire",
        "EI90",
        &Scope::NewType("W-200 EI90".into()),
    )
    .unwrap();
    assert_eq!(value(&f.m, "wall", a, "Fire").as_deref(), Some("EI90"));
    assert_eq!(
        value(&f.m, "wall", a, TYPE_ROW).as_deref(),
        Some("W-200 EI90")
    );
    assert_eq!(value(&f.m, "wall", b, "Fire").as_deref(), Some("EI60"));
    assert_eq!(value(&f.m, "wall", b, TYPE_ROW).as_deref(), Some("W-200"));
    // copy, reassignment and value are one step
    f.m.undo().unwrap();
    assert_eq!(value(&f.m, "wall", a, TYPE_ROW).as_deref(), Some("W-200"));
    assert_eq!(value(&f.m, "wall", a, "Fire").as_deref(), Some("EI60"));
    assert!(!f
        .m
        .elem_type_options("wall", a)
        .unwrap()
        .iter()
        .any(|t| t.name == "W-200 EI90"));
}

#[test]
fn duplicate_type_and_reassign_moves_only_this_one() {
    let mut f = fx();
    let [a, b] = f.walls;
    let t =
        f.m.duplicate_type_and_reassign("wall", a, "W-200 b")
            .unwrap();
    assert_ne!(t.id, f.wt);
    assert_eq!(f.m.elem_type_ref("wall", a).unwrap(), Some(t));
    assert_eq!(
        f.m.elem_type_ref("wall", b).unwrap().map(|t| t.id),
        Some(f.wt)
    );
    f.m.undo().unwrap();
    assert_eq!(
        f.m.elem_type_ref("wall", a).unwrap().map(|t| t.id),
        Some(f.wt)
    );
    assert!(
        f.m.duplicate_type_and_reassign("wall", a, "W-300").is_err(),
        "taken name"
    );
}

fn boxed(f: &mut Fx) -> (i64, i64) {
    let fam = f.m.load_family(BOX).unwrap();
    let a = f.m.comp_type_id(fam, "A").unwrap().unwrap();
    let c =
        f.m.add_component(&CompSpec::at(f.lv, a, 20.0, 0.0))
            .unwrap();
    (fam, c)
}

#[test]
fn comp_lists_family_params_with_kind_unit_and_formula() {
    let mut f = fx();
    let (_, c) = boxed(&mut f);
    let rows = f.m.elem_params("comp", c).unwrap();
    let h = row(&rows, "H");
    assert_eq!(
        (h.kind, h.unit.as_str(), h.instance, h.origin),
        ("length", "m", true, Origin::Family)
    );
    assert_eq!(h.value.as_deref(), Some("0.5"));
    let w = row(&rows, "W");
    assert!(!w.instance && w.editable && !w.formula);
    let half = row(&rows, "Half");
    assert!(half.formula && !half.editable);
    assert_eq!(half.value.as_deref(), Some("0.3"));
    assert_eq!(row(&rows, TYPE_ROW).value.as_deref(), Some("A"));
}

#[test]
fn comp_instance_and_type_values_and_formula_refusal() {
    let mut f = fx();
    let (_, c) = boxed(&mut f);
    f.m.elem_set("comp", c, "H", "0.9", &Scope::Auto).unwrap();
    assert_eq!(value(&f.m, "comp", c, "H").as_deref(), Some("0.9"));
    f.m.undo().unwrap();
    assert_eq!(value(&f.m, "comp", c, "H").as_deref(), Some("0.5"));
    // the only instance of its type: Auto writes the type
    f.m.elem_set("comp", c, "W", "0.7", &Scope::Auto).unwrap();
    assert_eq!(value(&f.m, "comp", c, "Half").as_deref(), Some("0.35"));
    let e =
        f.m.elem_set("comp", c, "Half", "1", &Scope::All)
            .unwrap_err();
    assert!(e.to_string().contains("formula"), "{e}");
    assert!(f.m.elem_set("comp", c, "H", "tall", &Scope::Auto).is_err());
}

#[test]
fn comp_type_value_of_a_shared_type_splits_off() {
    let mut f = fx();
    let (_, c) = boxed(&mut f);
    let mut s = f.m.component(c).unwrap();
    s.at.0 += 3.0;
    let d = f.m.add_component(&s).unwrap();
    assert!(matches!(
        f.m.elem_set("comp", c, "W", "0.9", &Scope::Auto),
        Err(Error::SharedType { users: 2, .. })
    ));
    f.m.elem_set("comp", c, "W", "0.9", &Scope::NewType("A wide".into()))
        .unwrap();
    assert_eq!(value(&f.m, "comp", c, "W").as_deref(), Some("0.9"));
    assert_eq!(value(&f.m, "comp", d, "W").as_deref(), Some("0.6"));
    assert_eq!(value(&f.m, "comp", c, TYPE_ROW).as_deref(), Some("A wide"));
    f.m.undo().unwrap();
    assert_eq!(value(&f.m, "comp", c, TYPE_ROW).as_deref(), Some("A"));
}

#[test]
fn comp_set_type_stays_in_its_family() {
    let mut f = fx();
    let (fam, c) = boxed(&mut f);
    let b = f.m.comp_type_id(fam, "B").unwrap().unwrap();
    let names: Vec<String> =
        f.m.elem_type_options("comp", c)
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect();
    assert_eq!(names, ["A", "B"]);
    f.m.elem_set_type("comp", c, b).unwrap();
    assert_eq!(value(&f.m, "comp", c, "W").as_deref(), Some("0.8"));
    let plain = f.m.load_family(PLAIN).unwrap();
    let p = f.m.comp_type_id(plain, "P").unwrap().unwrap();
    assert!(f.m.elem_set_type("comp", c, p).is_err(), "another family");
}

#[test]
fn edit_parts_opens_a_family_and_refuses_native_kinds() {
    let mut f = fx();
    let (_, b) = boxed(&mut f);
    // a captured family holds its parts as plain items: it opens by parts
    let (fam, c) =
        f.m.family_capture(
            "Captured",
            ddc_geom::component::Category::Furniture,
            &[("comp", b)],
        )
        .unwrap();
    let s = f.m.elem_edit_parts("comp", c).unwrap();
    assert_eq!(s.family, fam);
    assert!(!s.members.is_empty());
    f.m.family_edit_cancel(&s).unwrap();
    let e = f.m.elem_edit_parts("wall", f.walls[0]).unwrap_err();
    assert!(matches!(e, Error::Unsupported(_)), "{e}");
}

#[test]
fn untyped_kind_and_columns_refuse_explicitly() {
    let mut f = fx();
    let g =
        f.m.add_grid(&GridSpec::line("A", (0.0, -5.0), (0.0, 5.0)))
            .unwrap();
    let rows = f.m.elem_params("grid", g).unwrap();
    assert!(!rows.iter().any(|r| r.origin == Origin::Type));
    assert!(rows
        .iter()
        .all(|r| r.origin != Origin::Column || !r.editable));
    for e in [
        f.m.elem_set_type("grid", g, 1).unwrap_err(),
        f.m.elem_type_options("grid", g).unwrap_err(),
        f.m.duplicate_type_and_reassign("grid", g, "x")
            .map(|_| ())
            .unwrap_err(),
    ] {
        assert!(matches!(e, Error::Unsupported(_)), "{e}");
    }
    let col = rows
        .iter()
        .find(|r| r.origin == Origin::Column)
        .unwrap()
        .name
        .clone();
    let head = f.m.change_head();
    let e =
        f.m.elem_set("grid", g, &col, "1", &Scope::Auto)
            .unwrap_err();
    assert!(matches!(e, Error::Unsupported(_)), "{e}");
    assert_eq!(f.m.change_head(), head, "nothing written");
    assert!(f.m.elem_params("grid", 9999).is_err());
    assert!(f
        .m
        .elem_set("grid", g, "no such", "1", &Scope::Auto)
        .is_err());
}
