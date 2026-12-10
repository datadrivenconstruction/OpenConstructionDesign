// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probes of the element API for every row of `FAMILIES`: list the parameters, set one, change
//! the type (through "only this one as a new type" and back), open the family by parts or edit
//! the system type.
//! `ELEM_GAPS` is the ratchet of these probes, kept apart from `GAPS` so its ceiling stays put.

use super::matrix::{ctx, no_route, Ctx, Probe};
use super::{Cap, Family, FAMILIES};
use crate::geom_props::{rows, Unit};
use ddc_model::{ParamOrigin, ParamSpec, ParamType, TypeScope};
use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};

const ELEM_PROBES: [&str; 4] = ["params", "set_param", "set_type", "family_edit"];

/// Lower it whenever a gap goes; never raise it.
const ELEM_GAPS_CEILING: usize = 44;

#[rustfmt::skip]
const ELEM_GAPS: &[(&str, &str)] = &[
    ("shaft", "set_type"),
    ("shaft", "family_edit"),
    ("zone", "set_type"),
    ("zone", "family_edit"),
    ("grid", "set_type"),
    ("grid", "family_edit"),
    ("ref_plane", "set_type"),
    ("ref_plane", "family_edit"),
    ("mesh", "set_type"),
    ("mesh", "family_edit"),
    ("opening", "family_edit"),
    ("mep_run", "set_type"),
    ("mep_run", "family_edit"),
    ("iso_footing", "set_type"),
    ("iso_footing", "family_edit"),
    ("strip_footing", "set_type"),
    ("strip_footing", "family_edit"),
    ("raft", "set_type"),
    ("raft", "family_edit"),
    ("truss", "set_type"),
    ("truss", "family_edit"),
    ("beam_system", "set_type"),
    ("beam_system", "family_edit"),
    ("ramp", "set_type"),
    ("ramp", "family_edit"),
    ("rebar_set", "params"),
    ("rebar_set", "set_param"),
    ("rebar_set", "set_type"),
    ("rebar_set", "family_edit"),
    ("analytical_adj", "set_type"),
    ("analytical_adj", "family_edit"),
    ("solid", "set_type"),
    ("solid", "family_edit"),
    ("mass", "set_type"),
    ("mass", "family_edit"),
    ("toposolid", "set_type"),
    ("toposolid", "family_edit"),
    ("anno", "set_param"),
    ("anno", "set_type"),
    ("anno", "family_edit"),
    ("room", "set_type"),
    ("room", "family_edit"),
    ("room_sep", "set_type"),
    ("room_sep", "family_edit"),
];

fn err(e: ddc_model::Error) -> String {
    e.to_string()
}

fn params(c: &mut Ctx, f: &Family) -> Probe {
    let Cap::Yes(get) = f.params else { return Err("no parameter list".into()) };
    let list = get(&c.ed.model, f.table, c.id).map_err(err)?;
    if list.is_empty() {
        return Err("empty parameter list".into());
    }
    for r in &list {
        if r.name.is_empty() || r.kind.is_empty() {
            return Err(format!("unnamed row {r:?}"));
        }
        if r.origin == ParamOrigin::Native && r.value.is_none() {
            return Err(format!("{}: no value", r.name));
        }
    }
    if !list.iter().any(|r| r.editable) {
        return Err("nothing editable".into());
    }
    Ok(())
}

fn value_of(c: &Ctx, f: &Family, name: &str) -> Result<Option<String>, String> {
    let Cap::Yes(get) = f.params else { return Err("no parameter list".into()) };
    let list = get(&c.ed.model, f.table, c.id).map_err(err)?;
    let r = list.iter().find(|r| r.name == name).ok_or_else(|| format!("{name} is not listed"))?;
    Ok(r.value.clone())
}

/// A panel value moved by its test step, else a project text parameter of the category.
fn set_param(c: &mut Ctx, f: &Family) -> Probe {
    let Cap::Yes(set) = f.set_param else { return Err("no parameter edit".into()) };
    let native = rows()
        .into_iter()
        .find(|r| r.kind == f.table && r.delta != 0.0 && matches!(r.unit, Unit::Len | Unit::Pct | Unit::Count));
    let (name, text) = match native {
        Some(r) => {
            let cur = (r.get)(&c.ed.model, c.id).map_err(err)?;
            let name = r.key.strip_prefix("geom.").unwrap_or(r.key).to_string();
            (name, ddc_model::PVal::Num(cur + r.delta).text())
        }
        None => {
            let m = &mut c.ed.model;
            let Some(cat) = m.category_of(f.table, c.id).map_err(err)? else {
                return own_field(c, f);
            };
            m.add_param(&ParamSpec {
                name: "Probe".into(),
                ptype: ParamType::Text,
                per_type: false,
                unit: String::new(),
                group: String::new(),
                guid: None,
                categories: vec![cat.into()],
            })
            .map_err(err)?;
            ("Probe".to_string(), "probe value".to_string())
        }
    };
    let before = value_of(c, f, &name)?;
    set(&mut c.ed.model, f.table, c.id, &name, &text, &TypeScope::All).map_err(err)?;
    let after = value_of(c, f, &name)?;
    if after.as_deref() != Some(text.as_str()) {
        return Err(format!("{name}: wrote {text}, reads {after:?}"));
    }
    c.ed.model.undo().map_err(err)?;
    if value_of(c, f, &name)? != before {
        return Err(format!("{name}: one undo did not restore {before:?}"));
    }
    Ok(())
}

/// A kind with no panel value and no parameter category: one of its own editable properties
/// (a zone name, a line note's closed flag, an axis release) moved, read back and undone.
fn own_field(c: &mut Ctx, f: &Family) -> Probe {
    let Cap::Yes(set) = f.set_param else { return Err("no parameter edit".into()) };
    let Cap::Yes(get) = f.params else { return Err("no parameter list".into()) };
    let list = get(&c.ed.model, f.table, c.id).map_err(err)?;
    let own = list
        .iter()
        .filter(|r| r.origin == ParamOrigin::Native && r.editable && matches!(r.kind, "text" | "yesno" | "choice"));
    for r in own {
        for text in ["probe value", "true", "false", "fixed", "pinned", "default"] {
            if r.value.as_deref() == Some(text) {
                continue;
            }
            let head = c.ed.model.change_head();
            if set(&mut c.ed.model, f.table, c.id, &r.name, text, &TypeScope::All).is_err() {
                continue;
            }
            let after = value_of(c, f, &r.name)?;
            let moved = c.ed.model.change_head() != head;
            if after == r.value {
                if moved {
                    c.ed.model.undo().map_err(err)?;
                }
                continue;
            }
            if r.kind == "text" && after.as_deref() != Some(text) {
                return Err(format!("{}: wrote {text}, reads {after:?}", r.name));
            }
            c.ed.model.undo().map_err(err)?;
            if value_of(c, f, &r.name)? != r.value {
                return Err(format!("{}: one undo did not restore {:?}", r.name, r.value));
            }
            return Ok(());
        }
    }
    Err("no panel value, no parameter category and no own property that moves".into())
}

fn set_type(c: &mut Ctx, f: &Family) -> Probe {
    let st = match f.set_type {
        Cap::Yes(st) => st,
        Cap::No(r) => return no_route(r),
    };
    let m = &mut c.ed.model;
    let (t, id) = (f.table, c.id);
    let orig = m.elem_type_ref(t, id).map_err(err)?.ok_or("the element has no type")?;
    let copy = m.duplicate_type_and_reassign(t, id, "Probe copy").map_err(err)?;
    if m.elem_type_ref(t, id).map_err(err)? != Some(copy) {
        return Err("not moved to the new type".into());
    }
    st(m, t, id, orig.id).map_err(err)?;
    if m.elem_type_ref(t, id).map_err(err)? != Some(orig) {
        return Err("set type did not take the old type back".into());
    }
    m.undo().map_err(err)?;
    m.undo().map_err(err)?;
    if m.elem_type_ref(t, id).map_err(err)? != Some(orig) {
        return Err("two undos did not restore the type".into());
    }
    if m.type_info(copy).map_err(err)?.is_some() {
        return Err("undo left the new type".into());
    }
    Ok(())
}

/// A system type (layers, name, parameters) is edited through `type_edit`, the path the type
/// dialog and the AI tool `edit_type` take: a copy edited, the instance kept, one undo.
fn type_edit_probe(c: &mut Ctx, f: &Family) -> Probe {
    use super::type_edit::{edit, layers, Target, TypeEdit};
    let m = &mut c.ed.model;
    let t = m.elem_type_ref(f.table, c.id).map_err(err)?.ok_or("the element has no type")?;
    let mut ed = TypeEdit {
        duplicate_as: Some("Probe type".into()),
        params: vec![("Probe".into(), "1".into())],
        ..Default::default()
    };
    if let Ok(mut ls) = layers(m, t) {
        if let Some(l) = ls.first_mut() {
            l.thickness_mm += 10.0;
        }
        ed.layers = Some(ls);
    }
    let d = edit(m, Target::Type(t), &ed)?;
    let copy = match d.target {
        Target::Type(copy) if d.created && copy != t => copy,
        _ => return Err(format!("no copy made: {d:?}")),
    };
    if m.elem_type_ref(f.table, c.id).map_err(err)? != Some(t) {
        return Err("the instance left its type".into());
    }
    m.undo().map_err(err)?;
    if m.type_info(copy).map_err(err)?.is_some() {
        return Err("one undo left the copy".into());
    }
    Ok(())
}

fn family_edit(c: &mut Ctx, f: &Family) -> Probe {
    if matches!(f.edit_parts, Cap::No(_))
        && ddc_model::TypeKind::of_instances(f.table).is_some_and(|k| k != ddc_model::TypeKind::Comp)
    {
        return type_edit_probe(c, f);
    }
    let ep = match f.edit_parts {
        Cap::Yes(ep) => ep,
        Cap::No(r) => return no_route(r),
    };
    let m = &mut c.ed.model;
    let s = ep(m, f.table, c.id).map_err(err)?;
    if s.members.is_empty() {
        return Err("no parts laid out".into());
    }
    m.family_edit_cancel(&s).map_err(err)
}

/// Gives the shared fixture what a probe needs, so it tests the operation and not the fixture:
/// a type for stair, railing and curtain wall, a fill for the opening, a parameterless comp.
fn prep(probe: &str, c: &mut Ctx, f: &Family) -> Probe {
    use ddc_geom::component::gen::{door, window, DoorKind, WindowKind};
    let m = &mut c.ed.model;
    match (f.table, probe) {
        ("stair" | "railing" | "curtain_wall", "set_type" | "family_edit") => {
            let t = m.elem_type_add(f.table, "Probe base").map_err(err)?;
            m.set_elem_type(f.table, c.id, Some(t)).map_err(err)
        }
        ("opening", "set_type" | "family_edit") => {
            for def in [door(DoorKind::Single), window(WindowKind::Fixed)] {
                let fam = m.load_family(&def).map_err(err)?;
                let ctype = m.comp_types(fam).map_err(err)?[0].0;
                if m.set_opening_component_type(c.id, ctype).is_ok() {
                    return Ok(());
                }
            }
            Err("no fill fits the opening".into())
        }
        ("comp", "family_edit") => {
            let cat = ddc_geom::component::Category::Furniture;
            c.id = m.family_capture("Probe parts", cat, &[("comp", c.id)]).map_err(err)?.1;
            Ok(())
        }
        _ => Ok(()),
    }
}

fn run(probe: &str, c: &mut Ctx, f: &Family) -> Probe {
    prep(probe, c, f).map_err(|e| format!("fixture: {e}"))?;
    match probe {
        "params" => params(c, f),
        "set_param" => set_param(c, f),
        "set_type" => set_type(c, f),
        "family_edit" => family_edit(c, f),
        other => panic!("unknown probe {other}"),
    }
}

fn failures() -> Vec<(&'static str, &'static str, String)> {
    let mut out = vec![];
    for f in FAMILIES {
        let mut c = ctx(f.table);
        for probe in ELEM_PROBES {
            let head = c.ed.model.change_head();
            let r = catch_unwind(AssertUnwindSafe(|| run(probe, &mut c, f)))
                .unwrap_or_else(|_| Err("panicked".into()));
            // a failed probe may leave its writes: the next starts from a fresh fixture
            if r.is_err() || c.ed.model.change_head() != head {
                c = ctx(f.table);
            }
            if let Err(why) = r {
                out.push((f.table, probe, why));
            }
        }
    }
    out
}

#[test]
fn elem_gaps_only_shrink() {
    assert!(
        ELEM_GAPS.len() <= ELEM_GAPS_CEILING,
        "ELEM_GAPS grew: {} over {ELEM_GAPS_CEILING}",
        ELEM_GAPS.len()
    );
    let fails = failures();
    let failing: BTreeSet<(&str, &str)> = fails.iter().map(|x| (x.0, x.1)).collect();
    let listed: BTreeSet<(&str, &str)> = ELEM_GAPS.iter().copied().collect();
    let new: Vec<String> = fails
        .iter()
        .filter(|x| !listed.contains(&(x.0, x.1)))
        .map(|x| format!("{} {}: {}", x.0, x.1, x.2))
        .collect();
    let fixed: Vec<_> = listed.difference(&failing).collect();
    assert!(new.is_empty(), "new failures, fix them: {new:#?}");
    assert!(fixed.is_empty(), "now passing, remove from ELEM_GAPS: {fixed:?}");
}

/// `-- --ignored --nocapture print_elem_gaps` prints the measured literal.
#[test]
#[ignore = "prints the measured ELEM_GAPS"]
fn print_elem_gaps() {
    let fails = failures();
    for x in &fails {
        println!("    (\"{}\", \"{}\"), // {}", x.0, x.1, x.2);
    }
    println!("ELEM_GAPS_CEILING = {}", fails.len());
}

#[test]
fn elem_gaps_list_is_well_formed() {
    let mut seen = BTreeSet::new();
    for (table, probe) in ELEM_GAPS {
        assert!(seen.insert((table, probe)), "duplicate {table} {probe}");
        assert!(ELEM_PROBES.contains(probe), "unknown probe {probe}");
        assert!(super::by_table(table).is_some(), "{table} is not a family");
    }
}

/// A kind offers a type change exactly when its rows take a type.
#[test]
fn set_type_cap_follows_the_type_store() {
    for f in FAMILIES {
        let typed = ddc_model::TypeKind::of_instances(f.table).is_some() || f.table == "opening";
        assert_eq!(matches!(f.set_type, Cap::Yes(_)), typed, "{}", f.table);
    }
}
