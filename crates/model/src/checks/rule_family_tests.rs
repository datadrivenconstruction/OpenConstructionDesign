// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::{run_all, CheckScope};
use crate::{CompSpec, Model};
use ddc_geom::component::Lod;

const OLD: &str = "family Peg\ncategory generic\nhost none\nparam D length = 10mm\n\
extrude Body circle(0, 0, D / 2) z(0, 20mm)\ntype \"A\"\n";

#[test]
fn an_old_instance_that_breaks_a_new_rule_keeps_its_values_and_shape_and_is_warned() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let fam = m.load_family_def(OLD, false).unwrap().family;
    let ctype = m.comp_type_id(fam, "A").unwrap().unwrap();
    let id = m.add_component(&CompSpec::at(level, ctype, 1.0, 1.0)).unwrap();
    let found = |m: &Model| run_all(m, Some(&["family_rules"]), &CheckScope::All, 100).unwrap();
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
