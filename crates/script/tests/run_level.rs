// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The level of what a script builds: a level set on a part is kept, and a recipe finds in its
//! own rows the level it was run on.

use ddc_model::Model;
use ddc_ops::{Cat, Ref};
use ddc_script::{GeoScript, RunOpts, Sandbox, ScriptRun};
use serde_json::json;

const FORMS: [(&str, &str); 3] = [
    (
        "extrude",
        "extrude(profile.rect(0.3, 0.3), vec3(0, 0, 0), vec3(0, 0, 2))",
    ),
    (
        "sweep",
        "sweep({vec3(0, 0, 0), vec3(0, 0, 2)}, profile.circle(0.1))",
    ),
    (
        "loft",
        "loft({{profile.rect(1, 1), vec3(0, 0, 0)}, {profile.rect(0.5, 0.5), vec3(0, 0, 2)}})",
    ),
];

fn project() -> (Model, [i64; 3]) {
    let mut m = Model::open(":memory:").unwrap();
    let l = [("L1", 0.0), ("L2", 3.0), ("L3", 6.0)].map(|(n, z)| m.add_level(n, z).unwrap());
    (m, l)
}

fn run(src: &str, level: i64) -> ScriptRun {
    Sandbox
        .run(src, &RunOpts::new(Ref::id(Cat::Level, level), json!({})))
        .unwrap_or_else(|e| panic!("{src}: {e}"))
}

/// Level of every row the recipe tables hold.
fn levels(m: &Model) -> Vec<i64> {
    let mut st = m
        .sql()
        .prepare("SELECT level FROM solid UNION ALL SELECT level FROM mass UNION ALL SELECT level FROM gridshell")
        .unwrap();
    let r = st.query_map([], |r| r.get(0)).unwrap();
    r.map(Result::unwrap).collect()
}

#[test]
fn a_part_stays_on_the_level_it_names() {
    let mut bad = vec![];
    for (form, text) in FORMS {
        let (mut m, l) = project();
        let r = run(&format!("part('x', {text}, {{level = \"L2\"}})"), l[0]);
        m.apply_envelope(&r.env)
            .unwrap_or_else(|e| panic!("{form}: {e:?}"));
        if levels(&m) != [l[1]] {
            bad.push(format!(
                "{form}: names L2 ({}), is on {:?}",
                l[1],
                levels(&m)
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A rerun runs the script again on the level of the recipe's first row and goes on only when
/// that gives the stored hash.
#[test]
fn a_recipe_run_above_the_ground_reruns_from_its_own_rows() {
    let mut bad = vec![];
    for (form, text) in FORMS {
        for at in 0..3 {
            let (mut m, l) = project();
            let src = format!("part('x', {text})");
            let r = run(&src, l[at]);
            m.apply_envelope(&r.env)
                .unwrap_or_else(|e| panic!("{form}: {e:?}"));
            let again = run(&src, levels(&m)[0]);
            if again.hash != r.hash {
                bad.push(format!(
                    "{form}: run on {}, its row is on {:?}",
                    l[at],
                    levels(&m)
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
