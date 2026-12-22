// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::component::{Family, Lod};

/// The one example of a thread in the compose help builds as it stands.
#[test]
fn the_compose_help_shows_a_thread_that_builds() {
    let help = ddc_ai::toolset::FAMILY_COMPOSE_HELP;
    let from = help.find("{\"name\": \"Shank\"").expect("an example of a thread");
    let form = serde_json::Deserializer::from_str(&help[from..]).into_iter::<serde_json::Value>().next().unwrap().unwrap();
    let def = serde_json::json!({
        "name": "Turned", "category": "generic", "unit": "mm",
        "params": [{"name": "D", "type": "length", "default": 12}, {"name": "Root", "type": "length", "default": 5},
                   {"name": "P", "type": "length", "default": 2}, {"name": "L", "type": "length", "default": 40}],
        "forms": [form]
    });
    let p = ddc_model::family_compose::prepare(&def);
    assert!(p.ok(), "{}", p.problems_text());
    let text = ddc_model::family_def_from_json(&p.def.to_string()).unwrap().to_text().unwrap();
    let f = Family::parse(&text).unwrap();
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap();
    assert!(b.mesh.is_watertight() && b.mesh.triangles.len() > 20 * 32, "{}", b.mesh.triangles.len());
}

#[test]
fn the_grammar_help_shows_a_thread_that_builds() {
    let help = ddc_ai::family_repair::DSL_REFERENCE;
    let line = help.split('`').find(|s| s.starts_with("sweep ") && s.contains(" helix(")).expect("an example of a thread");
    let head = "family T\nparam D length type 12mm\nparam R length type 5mm\nparam P length type 2mm\nparam L length type 40mm\n";
    let f = Family::parse(&format!("{head}{line}\n")).unwrap();
    assert!(f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap().mesh.is_watertight());
}

#[test]
fn the_help_says_at_which_level_a_thread_is_seen() {
    assert!(ddc_ai::toolset::FAMILY_COMPOSE_HELP.contains("set the view to fine (set_view_props, view 3d, detail fine)"));
    assert!(ddc_ai::family_repair::DSL_REFERENCE.contains("Seen at detail fine only"));
}
