// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Generated combination sets with exact factor equality (factors are rounded to 1e-6, the
//! literals are exact): the expansion on packages of arbitrary numbers (`tests/data/combos`),
//! the built-in packages against the public acts they come from.
use std::collections::BTreeMap;

use crate::combos::{self, eval, CaseIn, GenCombo, Package, CHECK_NOTE};

/// Packages with arbitrary numbers, no values of a norm.
const FIXTURES: [(&str, &str); 7] = [
    ("test_en", include_str!("../tests/data/combos/test_en.json")),
    ("test_annex", include_str!("../tests/data/combos/test_annex.json")),
    ("test_class", include_str!("../tests/data/combos/test_class.json")),
    ("test_drop", include_str!("../tests/data/combos/test_drop.json")),
    ("test_strength", include_str!("../tests/data/combos/test_strength.json")),
    ("test_stress", include_str!("../tests/data/combos/test_stress.json")),
    ("test_companion", include_str!("../tests/data/combos/test_companion.json")),
];

/// A built-in package or a fixture.
fn package(id: &str) -> Package {
    let mut all = combos::packages();
    all.extend(combos::load(&FIXTURES));
    all.into_iter().find(|p| p.id == id).unwrap_or_else(|| panic!("{id}"))
}

fn case(id: i64, cat: &str) -> CaseIn {
    CaseIn { id, name: format!("{cat}{id}"), category: cat.into() }
}

fn gen(pkg: &str, cases: &[CaseIn], params: &[(&str, f64)]) -> Vec<GenCombo> {
    let p: BTreeMap<String, f64> = params.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    package(pkg).generate(cases, &p).0
}

/// Factor sets of a state whose rule starts with `rule`.
fn sets(v: &[GenCombo], state: &str, rule: &str) -> Vec<Vec<(i64, f64)>> {
    let mut o: Vec<_> = v
        .iter()
        .filter(|c| c.state == state && c.rule.starts_with(rule))
        .map(|c| c.terms.clone())
        .collect();
    o.sort_by(|a, b| a.partial_cmp(b).unwrap());
    o
}

fn has(v: &[GenCombo], state: &str, rule: &str, want: &[(i64, f64)]) {
    let s = sets(v, state, rule);
    assert!(s.iter().any(|t| t == want), "{rule}: {want:?} not in {s:?}");
}

// G = 1, imposed office = 2, snow = 3, wind = 4
fn building() -> Vec<CaseIn> {
    vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind")]
}

#[test]
fn every_package_parses_and_every_value_is_cited() {
    let mut ps = combos::packages();
    ps.extend(combos::load(&FIXTURES));
    let ids: Vec<&str> = ps.iter().map(|p| p.id.as_str()).collect();
    for id in ["test-en", "test-annex", "test-class", "test-drop", "ntc2018-it", "test-strength", "test-stress", "cte-es", "bsl-jp", "cirsoc301-ar", "test-companion"] {
        assert!(ids.contains(&id), "{id} missing in {ids:?}");
    }
    for p in &ps {
        let out = p.generate(&building(), &BTreeMap::new());
        assert!(!out.0.is_empty(), "{}", p.id);
        for c in &out.0 {
            assert!(!c.cite.starts_with(','), "{} {} has no source title", p.id, c.rule);
            assert!(c.cite.len() > 10, "{} {}", p.id, c.rule);
            assert_eq!(c.check, CHECK_NOTE);
        }
    }
}

/// Leading and accompanying actions: leading office load 1.7G + 2Q + 2*0.35 S + 2*0.45 W;
/// 6.10a all accompanying 1.7G + 1.2Q + 0.7S + 0.9W; 6.10b reduced 0.8 x 1.7 = 1.36 G.
#[test]
fn leading_and_accompanying_actions_match_the_equations() {
    let v = gen("test-en", &building(), &[]);
    has(&v, "uls", "test-en:6.10 ", &[(1, 1.7), (2, 2.0), (3, 0.7), (4, 0.9)]);
    has(&v, "uls", "test-en:6.10 ", &[(1, 1.7), (2, 1.2), (3, 2.0), (4, 0.9)]);
    has(&v, "uls", "test-en:6.10 ", &[(1, 0.8), (2, 1.2), (3, 0.7), (4, 2.0)]);
    has(&v, "uls", "test-en:6.10a", &[(1, 1.7), (2, 1.2), (3, 0.7), (4, 0.9)]);
    has(&v, "uls", "test-en:6.10b", &[(1, 1.36), (2, 2.0), (3, 0.7), (4, 0.9)]);
    has(&v, "uls", "test-en:GEO-C", &[(1, 1.1), (2, 1.4), (3, 0.49), (4, 0.63)]);
    // SLS 6.14b / 6.15b / 6.16b
    has(&v, "sls_char", "", &[(1, 1.0), (2, 1.0), (3, 0.35), (4, 0.45)]);
    has(&v, "sls_freq", "", &[(1, 1.0), (2, 0.4)]);
    has(&v, "sls_freq", "", &[(1, 1.0), (2, 0.25), (4, 0.1)]);
    has(&v, "sls_freq", "", &[(1, 1.0), (2, 0.25), (3, 0.15)]);
    assert_eq!(sets(&v, "sls_qp", ""), vec![vec![(1, 1.0)], vec![(1, 1.0), (2, 0.25)]]);
    // 2 leads x 2 G x (2 x 2 x 2 presence of the other two) etc.: never a duplicate
    let mut keys: Vec<String> = v.iter().map(|c| format!("{} {:?}", c.state, c.terms)).collect();
    let n = keys.len();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), n);
    // names are unique and numbered per state
    assert!(v.iter().any(|c| c.name == "ULS 1") && v.iter().any(|c| c.name == "SLS qp 2"));
}

/// Accidental: G + Ad + psi1 Q1 + psi2 Qi; seismic: G + AEd + psi2 Qi.
#[test]
fn accidental_and_seismic() {
    let mut c = building();
    c.push(case(5, "accidental"));
    c.push(case(6, "seismic"));
    let v = gen("test-en", &c, &[]);
    // psi2 of snow and wind is 0: they drop out
    has(&v, "accidental", "", &[(1, 1.0), (2, 0.4), (5, 1.0)]);
    has(&v, "accidental", "", &[(1, 1.0), (2, 0.25), (4, 0.1), (5, 1.0)]);
    has(&v, "seismic", "", &[(1, 1.0), (2, 0.25), (6, 1.0)]);
    assert!(sets(&v, "seismic", "").iter().all(|t| !t.iter().any(|x| x.0 == 5)));
    assert!(sets(&v, "uls", "").iter().all(|t| !t.iter().any(|x| x.0 == 5 || x.0 == 6)));
}

/// Excluded pairs of a package: roof imposed load never with snow or wind.
#[test]
fn roof_imposed_never_with_snow_or_wind() {
    let c = vec![case(1, "permanent"), case(2, "imposed_roof"), case(3, "snow"), case(4, "wind")];
    let v = gen("test-en", &c, &[]);
    for t in sets(&v, "uls", "") {
        let p = |id| t.iter().any(|x| x.0 == id);
        assert!(!(p(2) && (p(3) || p(4))), "{t:?}");
    }
    has(&v, "uls", "test-en:6.10 ", &[(1, 1.7), (2, 2.0)]);
}

/// Cases of one category are alternatives: two wind directions never act together.
#[test]
fn cases_of_one_category_are_alternatives() {
    let c = vec![case(1, "permanent"), case(4, "wind"), case(5, "wind")];
    let v = gen("test-en", &c, &[]);
    assert!(sets(&v, "uls", "").iter().all(|t| !(t.iter().any(|x| x.0 == 4) && t.iter().any(|x| x.0 == 5))));
    has(&v, "uls", "test-en:6.10 ", &[(1, 0.8), (5, 2.0)]);
}

/// A package over a base: its psi row and one patched rule replace the base's, the rest stays.
/// 6.10b takes 0.9 x 1.7 = 1.53, the exact product.
#[test]
fn annex_over_a_base_worked_example() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office")];
    let v = gen("test-annex", &c, &[]);
    has(&v, "uls", "test-annex:6.10 ", &[(1, 1.7), (2, 2.0)]);
    has(&v, "uls", "test-annex:6.10a", &[(1, 1.7), (2, 1.2)]);
    has(&v, "uls", "test-annex:6.10b", &[(1, 1.53), (2, 2.0)]);
    let v = gen("test-annex", &building(), &[]);
    has(&v, "uls", "test-annex:6.10b", &[(1, 1.53), (2, 2.0), (3, 0.7), (4, 1.1)]);
}

/// A class factor as a parameter: 6.10a permanent only 1.7 KFI G; 6.10b 1.25 KFI G + 2 KFI Q.
#[test]
fn class_factor_and_snow_psi() {
    let v = gen("test-class", &building(), &[("KFI", 1.1)]);
    assert_eq!(sets(&v, "uls", "test-class:6.10a"), vec![vec![(1, 0.9)], vec![(1, 1.87)]]);
    has(&v, "uls", "test-class:6.10b", &[(1, 1.375), (2, 2.2), (3, 1.32), (4, 0.99)]);
    has(&v, "uls", "test-class:6.10b", &[(1, 0.9), (3, 2.2)]);
    assert!(sets(&v, "uls", "test-class:6.10 ").is_empty());
    has(&gen("test-class", &building(), &[]), "uls", "test-class:6.10b", &[(1, 1.25), (2, 2.0)]);
}

#[test]
fn dropped_rule_and_italy() {
    let v = gen("test-drop", &building(), &[]);
    has(&v, "uls", "test-drop:6.10b", &[(1, 1.19), (3, 2.0), (4, 0.9)]);
    has(&v, "uls", "test-drop:6.10a", &[(1, 1.7), (2, 1.2), (3, 1.3), (4, 0.9)]);
    assert!(sets(&v, "uls", "test-drop:6.10 ").is_empty());
    let v = gen("ntc2018-it", &building(), &[]);
    has(&v, "uls", "ntc2018-it:6.10 ", &[(1, 1.3), (2, 1.5), (3, 0.75), (4, 0.9)]);
    assert!(sets(&v, "uls", "ntc2018-it:6.10a").is_empty());
}

/// Fixed formulas with D, L, S, W: the full strength set, exactly.
#[test]
fn formula_full_set() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind")];
    let v = gen("test-strength", &c, &[]);
    let mut want = vec![
        vec![(1, 1.45)],
        vec![(1, 1.15), (2, 1.75)],
        vec![(1, 1.15), (2, 1.75), (3, 0.55)],
        vec![(1, 1.15), (3, 1.75)],
        vec![(1, 1.15), (2, 1.05), (3, 1.75)],
        vec![(1, 1.15), (3, 1.75), (4, 0.6)],
        vec![(1, 1.15), (4, 1.25)],
        vec![(1, 1.15), (2, 1.05), (4, 1.25)],
        vec![(1, 1.15), (3, 0.55), (4, 1.25)],
        vec![(1, 1.15), (2, 1.05), (3, 0.55), (4, 1.25)],
        vec![(1, 0.85), (4, 1.25)],
    ];
    want.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(sets(&v, "uls", ""), want);
}

/// Parameters in factors, SDS = 0.5 and rho = 1.3: (1.15 + 0.2) D + 1.3 E + 1.05 L + 0.3 S,
/// (0.85 - 0.2) D + 1.3 E; the package over it (1.1 + 0.1) D + 1.04 E, (0.55 - 0.1) D + 1.04 E.
#[test]
fn seismic_formula_needs_its_parameter() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(7, "seismic")];
    let (v, iss) = package("test-strength").generate(&c, &BTreeMap::new());
    assert!(sets(&v, "seismic", "").is_empty());
    assert!(iss.iter().any(|i| i.code == "combo_param"), "{iss:?}");
    let v = gen("test-strength", &c, &[("SDS", 0.5), ("rho", 1.3)]);
    has(&v, "seismic", "", &[(1, 1.35), (2, 1.05), (3, 0.3), (7, 1.3)]);
    has(&v, "seismic", "", &[(1, 0.65), (7, 1.3)]);
    let v = gen("test-stress", &c, &[("SDS", 0.5), ("rho", 1.3)]);
    has(&v, "seismic", "", &[(1, 1.2), (7, 1.04)]);
    has(&v, "seismic", "", &[(1, 0.45), (7, 1.04)]);
    has(&v, "seismic", "", &[(1, 1.15), (2, 0.8), (3, 0.8), (7, 0.78)]);
}

/// Rules of a package replace those of its base: 1.1D + 0.8L + 0.8S, with 0.8 x 0.65 W.
#[test]
fn rules_over_a_base_replace_its_set() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind")];
    let v = gen("test-stress", &c, &[]);
    has(&v, "uls", "", &[(1, 1.1)]);
    has(&v, "uls", "", &[(1, 1.1), (2, 0.8), (3, 0.8)]);
    has(&v, "uls", "", &[(1, 1.1), (2, 0.8), (3, 0.8), (4, 0.52)]);
    has(&v, "uls", "", &[(1, 0.55), (4, 0.65)]);
    assert!(sets(&v, "uls", "").iter().all(|t| t.iter().all(|x| x.1 != 1.45)));
}

/// Every number of a built-in package comes from an act its state publishes free of charge,
/// and the package stands alone: nothing is taken over from another norm.
#[test]
fn built_in_packages_name_only_public_acts() {
    let allowed = [
        ("ntc2018-it", "https://www.gazzettaufficiale.it/"),
        ("cte-es", "https://www.codigotecnico.org/"),
        ("bsl-jp", "https://laws.e-gov.go.jp/"),
        ("cirsoc301-ar", "https://www.inti.gob.ar/"),
    ];
    let files = combos::built_in();
    assert_eq!(files.len(), allowed.len());
    for j in files {
        let id = j["id"].as_str().unwrap();
        let host = allowed.iter().find(|a| a.0 == id).unwrap_or_else(|| panic!("{id} is not on the list")).1;
        assert!(!j.contains_key("base"), "{id} takes values over from another package");
        let src = j["sources"].as_object().unwrap();
        for (k, v) in src {
            assert!(v["url"].as_str().unwrap().starts_with(host), "{id}: source {k}");
            assert!(v.get("copy").is_none(), "{id}: source {k} names a copy");
        }
        let mut rows: Vec<&serde_json::Value> = vec![];
        for key in ["rules", "exclusive"] {
            rows.extend(j.get(key).and_then(|x| x.as_array()).into_iter().flatten());
        }
        for key in ["psi", "params"] {
            rows.extend(j.get(key).and_then(|x| x.as_object()).into_iter().flat_map(|m| m.values()));
        }
        assert!(!rows.is_empty());
        for r in rows {
            assert!(r["source"].as_str().is_some_and(|x| src.contains_key(x)), "{id}: {r} has no source of the package");
            assert!(r["clause"].as_str().is_some_and(|x| !x.is_empty()), "{id}: {r} has no clause");
        }
    }
}

#[test]
fn country_defaults_and_gaps() {
    for (c, p) in [("it", "ntc2018-it"), ("es", "cte-es"), ("jp", "bsl-jp"), ("ar", "cirsoc301-ar")] {
        let (pkg, iss) = combos::package_for_country(c);
        assert_eq!(pkg.map(|x| x.id), Some(p.to_string()));
        assert!(iss.is_empty());
    }
    // no package: said so, never the numbers of another norm
    for c in ["nl", "at", "uk", "fi", "no", "us", "ca", "au", "tw"] {
        let (pkg, iss) = combos::package_for_country(c);
        assert!(pkg.is_none() && iss.len() == 1 && iss[0].code == "combo_no_package", "{c}");
        assert!(!iss[0].note.is_empty() && iss[0].key == c);
    }
}

#[test]
fn uncovered_category_is_reported_not_dropped_silently() {
    let c = vec![case(1, "permanent"), case(2, "temperature")];
    let (v, iss) = package("test-strength").generate(&c, &BTreeMap::new());
    assert!(iss.iter().any(|i| i.code == "combo_category" && i.key == "lc:2"));
    assert!(v.iter().all(|c| c.terms.iter().all(|x| x.0 != 2)));
    let (v, _) = package("test-en").generate(&[], &BTreeMap::new());
    assert!(v.is_empty());
}

#[test]
fn eval_handles_params_and_precedence() {
    let v: BTreeMap<String, f64> = [("SDS".to_string(), 0.5)].into();
    assert_eq!(eval("1.2+0.2*SDS", &v), Some(1.2 + 0.1));
    assert_eq!(eval("(1-0.5)*2", &v), Some(1.0));
    assert_eq!(eval("-0.5*SDS", &v), Some(-0.25));
    assert_eq!(eval("rho", &v), None);
    assert_eq!(eval("1.2+", &v), None);
}

#[test]
fn governing_combination_per_member() {
    use ddc_fem::{solve, Combo, Frame, Load, LoadCase, Material, Member, Options, Section, Support};
    let mut fr = Frame {
        nodes: vec![[0.0, 0.0, 0.0], [3.0, 0.0, 0.0]],
        materials: vec![Material { e: 200e9, g: 80e9, density: 7850.0 }],
        sections: vec![Section::new(1e-2, 1e-5, 1e-5, 1e-5)],
        ..Frame::default()
    };
    fr.members.push(Member::new(0, 1, 0, 0));
    fr.supports.push(Support::fixed(0));
    fr.cases.push(LoadCase { name: "down".into(), loads: vec![Load::Node { node: 1, f: [0.0, 0.0, -1e3, 0.0, 0.0, 0.0] }] });
    fr.cases.push(LoadCase { name: "pull".into(), loads: vec![Load::Node { node: 1, f: [5e3, 0.0, 0.0, 0.0, 0.0, 0.0] }] });
    fr.combos = vec![
        Combo { name: "a".into(), factors: vec![(0, 1.0), (1, 1.0)] },
        Combo { name: "b".into(), factors: vec![(0, 1.5)] },
        Combo { name: "c".into(), factors: vec![(1, 1.5)] },
    ];
    let sol = solve(&fr, &Options::default()).unwrap();
    let g = combos::governing(&sol, &[0, 1, 2]);
    let by = |e: &str| g.iter().find(|x| combos::EFFECTS[x.effect] == e).map(|x| (x.combo, x.value.abs()));
    let (cn, n) = by("N").unwrap();
    assert_eq!(cn, 2);
    assert!((n - 7.5e3).abs() < 1e-6 * 7.5e3, "{n}");
    let bend = g.iter().filter(|x| x.effect == 4 || x.effect == 5).max_by(|a, b| a.value.abs().total_cmp(&b.value.abs())).unwrap();
    assert_eq!(bend.combo, 1);
    assert!((bend.value.abs() - 1.5e3 * 3.0).abs() < 1e-6 * 4.5e3, "{}", bend.value);
    assert!(g.iter().all(|x| x.check == CHECK_NOTE && x.member == 0));
    // only combination a considered: it governs everything
    assert!(combos::governing(&sol, &[0]).iter().all(|x| x.combo == 0));
    let pkg = package("test-en");
    let cases = building();
    let gc = gen("test-en", &cases, &[]);
    let r = combos::report_section(&pkg, &cases, &gc[..2], &g, &["a".into(), "b".into(), "c".into()], &["m:beam:1".into()]);
    assert!(r.contains(CHECK_NOTE) && r.contains("Governing combination per member") && r.contains("| m:beam:1 | N |"));
    assert!(r.contains("test table 1") && r.contains("1.7 permanent1"));
}

#[test]
fn apply_replaces_only_unlocked_generated_combos() {
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let mut ids = vec![];
    for (n, cat) in [("G", "permanent"), ("Q", "imposed_office")] {
        let lc = ddc_model::LoadCase {
            id: 0,
            name: n.into(),
            category: cat.into(),
            self_weight: false,
            note: String::new(),
            locked: false,
            src: "manual".into(),
        };
        ids.push(m.add_load_case(&lc).unwrap());
    }
    let hand = ddc_model::LoadCombo {
        id: 0,
        name: "ULS 1".into(),
        state: "uls".into(),
        generated: false,
        rule: None,
        locked: false,
        src: "manual".into(),
        terms: vec![(ids[0], 2.0)],
    };
    m.add_load_combo(&hand).unwrap();
    let cases = combos::cases_of(&m).unwrap();
    let pkg = package("test-annex");
    let (gc, _) = pkg.generate(&cases, &BTreeMap::new());
    combos::apply(&mut m, &gc).unwrap();
    combos::apply(&mut m, &gc).unwrap();
    let all = m.load_combos().unwrap();
    assert_eq!(all.iter().filter(|c| c.generated).count(), gc.len());
    assert!(all.iter().any(|c| !c.generated && c.name == "ULS 1"));
    assert!(all.iter().any(|c| c.name == "ULS 1 (gen)" && c.rule.as_deref().unwrap_or("").starts_with("test-annex:")));
    assert!(all.iter().any(|c| c.terms == vec![(ids[0], 1.53), (ids[1], 2.0)]));
}

/// CTE DB SE 4.2.2 (4.3), Tabla 4.1 (1.35 / 0.80), Tabla 4.2 (wind psi1 0.5); storage has no
/// row in Tabla 4.2 and is reported, not guessed.
#[test]
fn spain_cte() {
    let mut c = building();
    c.push(case(5, "accidental"));
    c.push(case(8, "imposed_storage"));
    let (v, iss) = package("cte-es").generate(&c, &BTreeMap::new());
    has(&v, "uls", "cte-es:6.10 ", &[(1, 1.35), (2, 1.5), (3, 0.75), (4, 0.9)]);
    has(&v, "uls", "cte-es:6.10 ", &[(1, 0.8), (4, 1.5)]);
    has(&v, "accidental", "", &[(1, 1.0), (2, 0.3), (4, 0.5), (5, 1.0)]);
    assert!(sets(&v, "sls_char", "").is_empty());
    assert!(iss.iter().any(|i| i.code == "combo_category" && i.key == "lc:8"));
}

/// Enforcement Order Art. 82 item 2: G+P, G+P+S, G+P+W, G+P+K; heavy snow region adds 0.7S
/// long-term and 0.35S with wind and earthquake.
#[test]
fn japan_art_82() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind"), case(7, "seismic")];
    let v = gen("bsl-jp", &c, &[]);
    has(&v, "uls", "bsl-jp:82-long", &[(1, 1.0), (2, 1.0)]);
    has(&v, "uls", "bsl-jp:82-snow", &[(1, 1.0), (2, 1.0), (3, 1.0)]);
    has(&v, "uls", "bsl-jp:82-wind", &[(1, 1.0), (2, 1.0), (4, 1.0)]);
    has(&v, "seismic", "", &[(1, 1.0), (2, 1.0), (7, 1.0)]);
    assert!(v.iter().all(|c| !c.terms.contains(&(3, 0.7)) && !c.terms.contains(&(3, 0.35))));
    let v = gen("bsl-jp", &c, &[("HS", 1.0)]);
    has(&v, "uls", "bsl-jp:82-long-snow", &[(1, 1.0), (2, 1.0), (3, 0.7)]);
    has(&v, "uls", "bsl-jp:82-wind-snow", &[(1, 1.0), (2, 1.0), (3, 0.35), (4, 1.0)]);
    has(&v, "seismic", "", &[(1, 1.0), (2, 1.0), (3, 0.35), (7, 1.0)]);
}

/// CIRSOC 301-2005 A.4.2 with f1 = 1.0, f2 = 0.7.
#[test]
fn argentina_cirsoc_301() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind"), case(7, "seismic")];
    let v = gen("cirsoc301-ar", &c, &[]);
    has(&v, "uls", "", &[(1, 1.4)]);
    has(&v, "uls", "", &[(1, 1.2), (2, 1.6), (3, 0.5)]);
    has(&v, "uls", "", &[(1, 1.2), (2, 1.0), (3, 1.6)]);
    has(&v, "uls", "", &[(1, 1.2), (3, 1.6), (4, 0.8)]);
    has(&v, "uls", "", &[(1, 1.2), (2, 1.0), (3, 0.5), (4, 1.6)]);
    has(&v, "uls", "", &[(1, 0.9), (4, 1.6)]);
    has(&v, "seismic", "", &[(1, 1.2), (2, 1.0), (3, 0.7), (7, 1.0)]);
    has(&v, "seismic", "", &[(1, 0.9), (7, 1.0)]);
    let v = gen("cirsoc301-ar", &c, &[("f1", 0.5), ("f2", 0.2)]);
    has(&v, "seismic", "", &[(1, 1.2), (2, 0.5), (3, 0.2), (7, 1.0)]);
}

/// Companion actions on arbitrary numbers, load and snow as alternatives beside wind.
#[test]
fn companion_formulas() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind"), case(7, "seismic")];
    let v = gen("test-companion", &c, &[]);
    has(&v, "uls", "", &[(1, 1.45)]);
    has(&v, "uls", "", &[(1, 1.3), (2, 1.65), (3, 0.55)]);
    has(&v, "uls", "", &[(1, 1.3), (2, 1.65), (4, 0.35)]);
    has(&v, "uls", "", &[(1, 0.85), (3, 1.65), (4, 0.35)]);
    has(&v, "uls", "", &[(1, 1.3), (2, 0.55), (4, 1.35)]);
    has(&v, "uls", "", &[(1, 0.85), (4, 1.35)]);
    has(&v, "seismic", "", &[(1, 1.05), (2, 0.45), (3, 0.2), (7, 1.05)]);
    assert!(sets(&v, "uls", "").iter().all(|t| !(t.contains(&(2, 0.55)) && t.contains(&(3, 0.55)))));
}

/// A project saved with combinations of a package that is no longer built in opens with them,
/// and a new package replaces only the unlocked ones.
#[test]
fn project_with_a_removed_package_opens() {
    let dir = std::env::temp_dir().join(format!("ddc_combo_old_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("old.ddc");
    let path = path.to_str().unwrap();
    let old = |name: &str, locked, terms| ddc_model::LoadCombo {
        id: 0,
        name: name.into(),
        state: "uls".into(),
        generated: true,
        rule: Some("en1990-uk:6.10b lead=imposed".into()),
        locked,
        src: "generated".into(),
        terms,
    };
    let g = {
        let mut m = ddc_model::Model::open(path).unwrap();
        let lc = ddc_model::LoadCase {
            id: 0,
            name: "G".into(),
            category: "permanent".into(),
            self_weight: false,
            note: String::new(),
            locked: false,
            src: "manual".into(),
        };
        let g = m.add_load_case(&lc).unwrap();
        m.add_load_combo(&old("ULS 1", true, vec![(g, 1.61)])).unwrap();
        m.add_load_combo(&old("ULS 2", false, vec![(g, 0.77)])).unwrap();
        g
    };
    let mut m = ddc_model::Model::open(path).unwrap();
    let all = m.load_combos().unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|c| c.rule.as_deref() == Some("en1990-uk:6.10b lead=imposed")));
    assert!(all.iter().any(|c| c.terms == vec![(g, 1.61)]));
    assert!(combos::package("en1990-uk").is_none());
    let gc = gen("ntc2018-it", &combos::cases_of(&m).unwrap(), &[]);
    combos::apply(&mut m, &gc).unwrap();
    let all = m.load_combos().unwrap();
    assert!(all.iter().any(|c| c.terms == vec![(g, 1.61)]) && !all.iter().any(|c| c.terms == vec![(g, 0.77)]));
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}
