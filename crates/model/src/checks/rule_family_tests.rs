// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::{family_rules_touched, run_with_build, CheckScope};
use crate::{CompSpec, Model};
use ddc_geom::component::Lod;

const OLD: &str = "family Peg\ncategory generic\nhost none\nparam D length instance 10mm\n\
extrude Body circle(0, 0, D / 2) z(0, 20mm)\ntype \"A\"\n";

#[test]
fn an_old_instance_that_breaks_a_new_rule_keeps_its_values_and_shape_and_is_warned() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let fam = m.load_family_def(OLD, false).unwrap().family;
    let ctype = m.comp_type_id(fam, "A").unwrap().unwrap();
    let id = m.add_component(&CompSpec::at(level, ctype, 1.0, 1.0)).unwrap();
    let found = |m: &Model| run_with_build(m, Some(&["family_rules"]), &CheckScope::All, 100).unwrap();
    assert!(found(&m).is_empty());
    let volume = m.component_built(id, Lod::Medium).unwrap().2.volume;
    let values = m.component(id).unwrap().values;
    // what opening a project whose family gained a rule amounts to
    m.db.execute("UPDATE comp_family SET def = def || char(10) || 'rule D >= 12mm' WHERE id=?1", [fam]).unwrap();
    let f = found(&m);
    assert!(f.len() == 1 && f[0].elements == [("comp".to_string(), id)], "{f:?}");
    assert!(f[0].args[1].1.starts_with("rule D >= 12mm"), "{f:?}");
    assert_eq!(m.component(id).unwrap().values, values);
    assert!((m.component_built(id, Lod::Medium).unwrap().2.volume - volume).abs() < 1e-15);
}

/// The host's thickness is part of what an instance is built from, so it is checked too.
#[test]
fn a_hosted_instance_is_checked_at_the_thickness_of_its_wall() {
    use crate::components::CompHost;
    use crate::walls::{LayerSpec, WallSpec};
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("W300", &[LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    let wall = m.add_wall(&w).unwrap();
    let def = serde_json::json!({"name": "Sleeve", "category": "generic", "host": "wall",
        "params": [{"name": "HostThickness", "type": "length", "scope": "instance", "unit": "mm", "default": 100}],
        "forms": [{"name": "Tube", "extrude": {"ring": ["0", "1200mm", "60mm", "50mm"]}, "dir": "y", "z": ["0", "HostThickness"]}],
        "types": [{"name": "A", "values": {}}]});
    let (fam, _) = m.define_family_json(&def.to_string()).unwrap().unwrap();
    let ctype = m.comp_type_id(fam, "A").unwrap().unwrap();
    let mut s = CompSpec::at(level, ctype, 2.0, 0.0);
    s.host = CompHost::Wall(wall);
    let id = m.add_component(&s).unwrap();
    m.db.execute("UPDATE comp_family SET def = def || char(10) || 'rule HostThickness <= 150mm' WHERE id=?1", [fam]).unwrap();
    let f = run_with_build(&m, Some(&["family_rules"]), &CheckScope::All, 100).unwrap();
    assert!(f.len() == 1 && f[0].elements == [("comp".to_string(), id)], "{f:?}");
}

#[test]
fn what_the_budget_does_not_reach_is_said_to_be_unchecked() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let fam = m.load_family_def(&format!("{OLD}rule D >= 8mm\n"), false).unwrap().family;
    let ctype = m.comp_type_id(fam, "A").unwrap().unwrap();
    let mut s = CompSpec::at(level, ctype, 1.0, 1.0);
    s.values = vec![("D".to_string(), ddc_geom::component::Value::Num(0.0123))];
    let id = m.add_component(&s).unwrap();
    let touched = [("comp".to_string(), id)];
    let none = family_rules_touched(&m, &touched, web_time::Duration::ZERO).unwrap();
    assert!(none.len() == 1 && none[0].msg_key == "ai.issue.rules_unchecked" && none[0].args[0].1 == "1", "{none:?}");
    let all = family_rules_touched(&m, &touched, web_time::Duration::from_secs(60)).unwrap();
    assert!(all.is_empty(), "{all:?}");
}
