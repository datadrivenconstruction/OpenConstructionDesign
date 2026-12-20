// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Generated combination sets against the equations of the codes and public worked examples,
//! with exact factor equality (factors are rounded to 1e-6, the literals are exact).
use std::collections::BTreeMap;

use crate::combos::{self, eval, CaseIn, GenCombo, CHECK_NOTE};

fn case(id: i64, cat: &str) -> CaseIn {
    CaseIn { id, name: format!("{cat}{id}"), category: cat.into() }
}

fn gen(pkg: &str, cases: &[CaseIn], params: &[(&str, f64)]) -> Vec<GenCombo> {
    let p: BTreeMap<String, f64> = params.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    combos::package(pkg).unwrap_or_else(|| panic!("{pkg}")).generate(cases, &p).0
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
    let ps = combos::packages();
    let ids: Vec<&str> = ps.iter().map(|p| p.id.as_str()).collect();
    for id in ["en1990-eu", "en1990-uk", "en1990-fi", "en1990-no", "ntc2018-it", "asce7-16-lrfd", "asce7-16-asd", "cte-es", "bsl-jp", "cirsoc301-ar", "nbc-ca"] {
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

/// EN 1990 eq. 6.10 / 6.10a / 6.10b with Table A1.1 and A1.2(B), recommended values:
/// leading office load 1.35G + 1.5Q + 1.5*0.5 S + 1.5*0.6 W; 6.10a all accompanying
/// 1.35G + 1.05Q + 0.75S + 0.9W; 6.10b xi 1.35 G = 0.85 x 1.35 = 1.1475 G + 1.5Q + 0.75S + 0.9W.
#[test]
fn en1990_recommended_matches_the_equations() {
    let v = gen("en1990-eu", &building(), &[]);
    has(&v, "uls", "en1990-eu:6.10 ", &[(1, 1.35), (2, 1.5), (3, 0.75), (4, 0.9)]);
    has(&v, "uls", "en1990-eu:6.10 ", &[(1, 1.35), (2, 1.05), (3, 1.5), (4, 0.9)]);
    has(&v, "uls", "en1990-eu:6.10 ", &[(1, 1.0), (2, 1.05), (3, 0.75), (4, 1.5)]);
    has(&v, "uls", "en1990-eu:6.10a", &[(1, 1.35), (2, 1.05), (3, 0.75), (4, 0.9)]);
    has(&v, "uls", "en1990-eu:6.10b", &[(1, 1.1475), (2, 1.5), (3, 0.75), (4, 0.9)]);
    has(&v, "uls", "en1990-eu:GEO-C", &[(1, 1.0), (2, 1.3), (3, 0.65), (4, 0.78)]);
    // SLS 6.14b / 6.15b / 6.16b
    has(&v, "sls_char", "", &[(1, 1.0), (2, 1.0), (3, 0.5), (4, 0.6)]);
    has(&v, "sls_freq", "", &[(1, 1.0), (2, 0.5)]);
    has(&v, "sls_freq", "", &[(1, 1.0), (2, 0.3), (4, 0.2)]);
    has(&v, "sls_freq", "", &[(1, 1.0), (2, 0.3), (3, 0.2)]);
    assert_eq!(sets(&v, "sls_qp", ""), vec![vec![(1, 1.0)], vec![(1, 1.0), (2, 0.3)]]);
    // 2 leads x 2 G x (2 x 2 x 2 presence of the other two) etc.: never a duplicate
    let mut keys: Vec<String> = v.iter().map(|c| format!("{} {:?}", c.state, c.terms)).collect();
    let n = keys.len();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), n);
    // names are unique and numbered per state
    assert!(v.iter().any(|c| c.name == "ULS 1") && v.iter().any(|c| c.name == "SLS qp 2"));
}

/// Accidental 6.11b: G + Ad + psi1 Q1 + psi2 Qi; seismic 6.12b: G + AEd + psi2 Qi.
#[test]
fn en1990_accidental_and_seismic() {
    let mut c = building();
    c.push(case(5, "accidental"));
    c.push(case(6, "seismic"));
    let v = gen("en1990-eu", &c, &[]);
    // psi2 of snow and wind is 0: they drop out
    has(&v, "accidental", "", &[(1, 1.0), (2, 0.5), (5, 1.0)]);
    has(&v, "accidental", "", &[(1, 1.0), (2, 0.3), (4, 0.2), (5, 1.0)]);
    has(&v, "seismic", "", &[(1, 1.0), (2, 0.3), (6, 1.0)]);
    assert!(sets(&v, "seismic", "").iter().all(|t| !t.iter().any(|x| x.0 == 5)));
    assert!(sets(&v, "uls", "").iter().all(|t| !t.iter().any(|x| x.0 == 5 || x.0 == 6)));
}

/// EN 1991-1-1 3.3.2(1): roof imposed load never with snow or wind.
#[test]
fn roof_imposed_never_with_snow_or_wind() {
    let c = vec![case(1, "permanent"), case(2, "imposed_roof"), case(3, "snow"), case(4, "wind")];
    let v = gen("en1990-eu", &c, &[]);
    for t in sets(&v, "uls", "") {
        let p = |id| t.iter().any(|x| x.0 == id);
        assert!(!(p(2) && (p(3) || p(4))), "{t:?}");
    }
    has(&v, "uls", "en1990-eu:6.10 ", &[(1, 1.35), (2, 1.5)]);
}

/// Cases of one category are alternatives: two wind directions never act together.
#[test]
fn cases_of_one_category_are_alternatives() {
    let c = vec![case(1, "permanent"), case(4, "wind"), case(5, "wind")];
    let v = gen("en1990-eu", &c, &[]);
    assert!(sets(&v, "uls", "").iter().all(|t| !(t.iter().any(|x| x.0 == 4) && t.iter().any(|x| x.0 == 5))));
    has(&v, "uls", "en1990-eu:6.10 ", &[(1, 1.0), (5, 1.5)]);
}

/// UK National Annex worked values (The Concrete Centre, "How to design concrete structures
/// using Eurocode 2", ch. 1, combination table): 6.10 1.35Gk + 1.5Qk, 6.10a 1.35Gk + 1.5 psi0 Qk
/// = 1.35Gk + 1.05Qk (office), 6.10b 1.25Gk + 1.5Qk, which is xi 1.35 = 0.925 x 1.35 = 1.24875 rounded
/// (NA.2.2.3.2 gives xi, so the exact product is kept); wind psi0 = 0.5 (Table NA.A1.1).
#[test]
fn uk_annex_worked_example() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office")];
    let v = gen("en1990-uk", &c, &[]);
    has(&v, "uls", "en1990-uk:6.10 ", &[(1, 1.35), (2, 1.5)]);
    has(&v, "uls", "en1990-uk:6.10a", &[(1, 1.35), (2, 1.05)]);
    has(&v, "uls", "en1990-uk:6.10b", &[(1, 1.24875), (2, 1.5)]);
    let v = gen("en1990-uk", &building(), &[]);
    has(&v, "uls", "en1990-uk:6.10b", &[(1, 1.24875), (2, 1.5), (3, 0.75), (4, 0.75)]);
}

/// Finland: 6.10a permanent only 1.35 KFI G; 6.10b 1.15 KFI G + 1.5 KFI Q, G inf 0.9.
#[test]
fn finland_kfi_and_snow_psi() {
    let v = gen("en1990-fi", &building(), &[("KFI", 1.1)]);
    assert_eq!(sets(&v, "uls", "en1990-fi:6.10a"), vec![vec![(1, 0.9)], vec![(1, 1.485)]]);
    has(&v, "uls", "en1990-fi:6.10b", &[(1, 1.265), (2, 1.65), (3, 1.155), (4, 0.99)]);
    has(&v, "uls", "en1990-fi:6.10b", &[(1, 0.9), (3, 1.65)]);
    assert!(sets(&v, "uls", "en1990-fi:6.10 ").is_empty());
    has(&gen("en1990-fi", &building(), &[]), "uls", "en1990-fi:6.10b", &[(1, 1.15), (2, 1.5)]);
}

#[test]
fn norway_and_italy() {
    let v = gen("en1990-no", &building(), &[]);
    has(&v, "uls", "en1990-no:6.10b", &[(1, 1.2), (3, 1.5), (4, 0.9)]);
    has(&v, "uls", "en1990-no:6.10a", &[(1, 1.35), (2, 1.05), (3, 1.05), (4, 0.9)]);
    let v = gen("ntc2018-it", &building(), &[]);
    has(&v, "uls", "ntc2018-it:6.10 ", &[(1, 1.3), (2, 1.5), (3, 0.75), (4, 0.9)]);
    assert!(sets(&v, "uls", "ntc2018-it:6.10a").is_empty());
}

/// ASCE 7-16 2.3.1 with D, L, S, W: the full strength set, exactly.
#[test]
fn asce7_lrfd_full_set() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind")];
    let v = gen("asce7-16-lrfd", &c, &[]);
    let mut want = vec![
        vec![(1, 1.4)],
        vec![(1, 1.2), (2, 1.6)],
        vec![(1, 1.2), (2, 1.6), (3, 0.5)],
        vec![(1, 1.2), (3, 1.6)],
        vec![(1, 1.2), (2, 1.0), (3, 1.6)],
        vec![(1, 1.2), (3, 1.6), (4, 0.5)],
        vec![(1, 1.2), (4, 1.0)],
        vec![(1, 1.2), (2, 1.0), (4, 1.0)],
        vec![(1, 1.2), (3, 0.5), (4, 1.0)],
        vec![(1, 1.2), (2, 1.0), (3, 0.5), (4, 1.0)],
        vec![(1, 0.9), (4, 1.0)],
    ];
    want.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(sets(&v, "uls", ""), want);
}

/// ASCE 7-16 2.3.6 and 2.4.5 with SDS = 0.5, rho = 1.3: (1.2 + 0.1) D + 1.3 QE + L + 0.2 S,
/// (0.9 - 0.1) D + 1.3 QE; ASD (1 + 0.07) D + 0.91 QE, (0.6 - 0.07) D + 0.91 QE.
#[test]
fn asce7_seismic_needs_sds() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(7, "seismic")];
    let (v, iss) = combos::package("asce7-16-lrfd").unwrap().generate(&c, &BTreeMap::new());
    assert!(sets(&v, "seismic", "").is_empty());
    assert!(iss.iter().any(|i| i.code == "combo_param"), "{iss:?}");
    let v = gen("asce7-16-lrfd", &c, &[("SDS", 0.5), ("rho", 1.3)]);
    has(&v, "seismic", "", &[(1, 1.3), (2, 1.0), (3, 0.2), (7, 1.3)]);
    has(&v, "seismic", "", &[(1, 0.8), (7, 1.3)]);
    let v = gen("asce7-16-asd", &c, &[("SDS", 0.5), ("rho", 1.3)]);
    has(&v, "seismic", "", &[(1, 1.07), (7, 0.91)]);
    has(&v, "seismic", "", &[(1, 0.53), (7, 0.91)]);
    has(&v, "seismic", "", &[(1, 1.0525), (2, 0.75), (3, 0.75), (7, 0.6825)]);
}

/// ASCE 7-16 2.4.1 combinations 4 and 6: D + 0.75L + 0.75S, D + 0.75L + 0.45W + 0.75S.
#[test]
fn asce7_asd_set() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind")];
    let v = gen("asce7-16-asd", &c, &[]);
    has(&v, "uls", "", &[(1, 1.0)]);
    has(&v, "uls", "", &[(1, 1.0), (2, 0.75), (3, 0.75)]);
    has(&v, "uls", "", &[(1, 1.0), (2, 0.75), (3, 0.75), (4, 0.45)]);
    has(&v, "uls", "", &[(1, 0.6), (4, 0.6)]);
    assert!(sets(&v, "uls", "").iter().all(|t| t.iter().all(|x| x.1 != 1.4)));
}

#[test]
fn country_defaults_and_gaps() {
    for (c, p) in [("uk", "en1990-uk"), ("fi", "en1990-fi"), ("no", "en1990-no"), ("it", "ntc2018-it"), ("us", "asce7-16-lrfd"), ("es", "cte-es"), ("jp", "bsl-jp"), ("ar", "cirsoc301-ar"), ("ca", "nbc-ca")] {
        let (pkg, iss) = combos::package_for_country(c);
        assert_eq!(pkg.map(|x| x.id), Some(p.to_string()));
        assert!(iss.is_empty());
    }
    let (pkg, iss) = combos::package_for_country("nl");
    assert_eq!(pkg.map(|x| x.id).as_deref(), Some("en1990-eu"));
    assert_eq!(iss[0].code, "combo_na_missing");
    let (pkg, iss) = combos::package_for_country("au");
    assert!(pkg.is_none() && iss[0].code == "combo_no_package");
}

#[test]
fn uncovered_category_is_reported_not_dropped_silently() {
    let c = vec![case(1, "permanent"), case(2, "temperature")];
    let (v, iss) = combos::package("asce7-16-lrfd").unwrap().generate(&c, &BTreeMap::new());
    assert!(iss.iter().any(|i| i.code == "combo_category" && i.key == "lc:2"));
    assert!(v.iter().all(|c| c.terms.iter().all(|x| x.0 != 2)));
    let (v, _) = combos::package("en1990-eu").unwrap().generate(&[], &BTreeMap::new());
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
    let pkg = combos::package("en1990-eu").unwrap();
    let cases = building();
    let gc = gen("en1990-eu", &cases, &[]);
    let r = combos::report_section(&pkg, &cases, &gc[..2], &g, &["a".into(), "b".into(), "c".into()], &["m:beam:1".into()]);
    assert!(r.contains(CHECK_NOTE) && r.contains("Governing combination per member") && r.contains("| m:beam:1 | N |"));
    assert!(r.contains("Table A1.2(B)") && r.contains("1.35 permanent1"));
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
    let pkg = combos::package("en1990-uk").unwrap();
    let (gc, _) = pkg.generate(&cases, &BTreeMap::new());
    combos::apply(&mut m, &gc).unwrap();
    combos::apply(&mut m, &gc).unwrap();
    let all = m.load_combos().unwrap();
    assert_eq!(all.iter().filter(|c| c.generated).count(), gc.len());
    assert!(all.iter().any(|c| !c.generated && c.name == "ULS 1"));
    assert!(all.iter().any(|c| c.name == "ULS 1 (gen)" && c.rule.as_deref().unwrap_or("").starts_with("en1990-uk:")));
    assert!(all.iter().any(|c| c.terms == vec![(ids[0], 1.24875), (ids[1], 1.5)]));
}

/// CTE DB SE 4.2.2 (4.3), Tabla 4.1 (1.35 / 0.80), Tabla 4.2 (wind psi1 0.5); storage has no
/// row in Tabla 4.2 and is reported, not guessed.
#[test]
fn spain_cte() {
    let mut c = building();
    c.push(case(5, "accidental"));
    c.push(case(8, "imposed_storage"));
    let (v, iss) = combos::package("cte-es").unwrap().generate(&c, &BTreeMap::new());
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

/// Table 4.1.3.2.-A cases 1-5.
#[test]
fn canada_table_4_1_3_2() {
    let c = vec![case(1, "permanent"), case(2, "imposed_office"), case(3, "snow"), case(4, "wind"), case(7, "seismic")];
    let v = gen("nbc-ca", &c, &[]);
    has(&v, "uls", "", &[(1, 1.4)]);
    has(&v, "uls", "", &[(1, 1.25), (2, 1.5), (3, 0.5)]);
    has(&v, "uls", "", &[(1, 1.25), (2, 1.5), (4, 0.4)]);
    has(&v, "uls", "", &[(1, 0.9), (3, 1.5), (4, 0.4)]);
    has(&v, "uls", "", &[(1, 1.25), (2, 0.5), (4, 1.4)]);
    has(&v, "uls", "", &[(1, 0.9), (4, 1.4)]);
    has(&v, "seismic", "", &[(1, 1.0), (2, 0.5), (3, 0.25), (7, 1.0)]);
    assert!(sets(&v, "uls", "").iter().all(|t| !(t.contains(&(2, 0.5)) && t.contains(&(3, 0.5)))));
}
