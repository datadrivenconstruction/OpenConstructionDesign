// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! bSDD classes: search in the bundled subset and online (a mock, no network), assign with
//! properties, one undo, clear, and the refusal of an unknown URI with a hint.

use super::*;
use crate::{LayerSpec, WallSpec};

const WALL_URI: &str = "https://identifier.buildingsmart.org/uri/buildingsmart/ifc/4.3/class/IfcWall";

fn model_with_walls() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let mut wall = |x: f64| {
        m.add_wall(&WallSpec { a: (x, 0.0), b: (x + 4.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
            .unwrap()
    };
    let (a, b) = (wall(0.0), wall(10.0));
    (m, a, b)
}

fn hits(m: &mut Model, text: &str, dict: Option<&str>, on: Option<&dyn Online>) -> (Vec<Hit>, OnlineState) {
    let op = Op::Search { text: text.into(), dictionary: dict.map(str::to_string), limit: LIMIT_DEFAULT };
    match run_with(m, op, on).unwrap() {
        Out::Found { hits, online } => (hits, online),
        o => panic!("{o:?}"),
    }
}

struct Mock {
    seen: Mutex<Vec<(String, Option<String>)>>,
    reply: Result<Vec<Class>, String>,
}

impl Online for Mock {
    fn search(&self, text: &str, dictionary: Option<&str>) -> Result<Vec<Class>, String> {
        self.seen.lock().unwrap().push((text.into(), dictionary.map(str::to_string)));
        self.reply.clone()
    }
}

#[test]
fn search_finds_classes_by_name_synonym_and_dictionary() {
    let (mut m, ..) = model_with_walls();
    let (h, state) = hits(&mut m, "wall", None, None);
    assert_eq!(state, OnlineState::Off);
    assert_eq!(h[0].class.code, "IfcWall", "the exact name ranks first");
    assert!(h.iter().all(|x| x.source == Source::Bundled));
    assert!(h.iter().any(|x| x.class.dictionary == "Uniclass" && x.class.code == "Ss_25"), "other dictionaries answer too");
    let (h, _) = hits(&mut m, "balustrade", Some("IFC"), None);
    assert_eq!(h.iter().map(|x| x.class.code.as_str()).collect::<Vec<_>>(), ["IfcRailing"], "a synonym finds it");
    let (h, _) = hits(&mut m, "wall", Some("uniclass 2015"), None);
    assert!(!h.is_empty() && h.iter().all(|x| x.class.dictionary == "Uniclass"));
    let (h, _) = hits(&mut m, "fire door", None, None);
    assert!(h.is_empty(), "every word must hit: {h:?}");
}

#[test]
fn search_refuses_empty_text_and_unknown_dictionary_with_a_hint() {
    let (mut m, ..) = model_with_walls();
    let e = run_with(&mut m, Op::Search { text: "  ".into(), dictionary: None, limit: 5 }, None).unwrap_err();
    assert_eq!(e.code, "empty_query");
    let e = run_with(&mut m, Op::Search { text: "wall".into(), dictionary: Some("Nonesuch".into()), limit: 5 }, None).unwrap_err();
    assert_eq!(e.code, "unknown_dictionary");
    assert!(e.hint.contains("IFC") && e.hint.contains("Uniclass") && e.hint.contains("OmniClass"), "{e}");
}

#[test]
fn online_search_sends_text_only_and_a_failure_keeps_the_bundled_hits() {
    let (mut m, ..) = model_with_walls();
    let extra = Class {
        uri: "https://identifier.buildingsmart.org/uri/acme/x/1/class/Wallboard".into(),
        code: "WB".into(),
        name: "Wallboard".into(),
        synonyms: vec![],
        properties: vec![],
        dictionary: "Acme".into(),
    };
    let ok = Mock { seen: Mutex::new(vec![]), reply: Ok(vec![extra.clone()]) };
    let (h, state) = hits(&mut m, "wall", None, Some(&ok));
    assert_eq!(state, OnlineState::Used);
    assert_eq!(h.last().unwrap().source, Source::Online);
    assert_eq!(*ok.seen.lock().unwrap(), [("wall".to_string(), None)], "the text and nothing else");
    // a class that came online can be assigned
    let (mut m, w, _) = model_with_walls();
    let out = run_with(&mut m, Op::Assign { targets: vec![("wall".into(), w)], uri: extra.uri.clone(), props: BTreeMap::new() }, None).unwrap();
    assert!(matches!(out, Out::Assigned { elements: 1, .. }));
    assert_eq!(assigned(&m, "wall", w)[0].dictionary, "Acme");
    let down = Mock { seen: Mutex::new(vec![]), reply: Err("timed out".into()) };
    let (h, state) = hits(&mut m, "wall", Some("IFC"), Some(&down));
    assert_eq!(state, OnlineState::Failed("timed out".into()));
    assert_eq!(h[0].class.code, "IfcWall");
    assert_eq!(down.seen.lock().unwrap()[0].1.as_deref(), Some("https://identifier.buildingsmart.org/uri/buildingsmart/ifc/4.3"));
}

#[test]
fn the_online_url_carries_the_search_text_and_the_dictionary_only() {
    let u = search_url("fire wall & more", Some("https://identifier.buildingsmart.org/uri/nbs/uniclass2015/1"));
    assert!(u.starts_with("https://api.bsdd.buildingsmart.org/"), "{u}");
    let query = u.split_once('?').unwrap().1;
    let keys: Vec<&str> = query.split('&').map(|p| p.split('=').next().unwrap()).collect();
    assert_eq!(keys, ["SearchText", "TypeFilter", "DictionaryUris"], "{u}");
    assert!(u.contains("SearchText=fire%20wall%20%26%20more"), "{u}");
    let long = "x".repeat(500);
    assert!(search_url(&long, None).len() < 300, "long text is cut");
    assert!(!online_enabled(), "off by default");
}

#[test]
fn an_online_reply_is_read_and_rows_without_uri_or_name_are_dropped() {
    let r = r#"{"classes":[
        {"uri":"https://identifier.buildingsmart.org/uri/nbs/uniclass2015/1/class/Ss_25_10","code":"Ss_25_10","name":"Framed wall systems","dictionaryName":"Uniclass 2015"},
        {"classUri":"https://identifier.buildingsmart.org/uri/x/y/1/class/c","className":"Thing"},
        {"uri":"http://insecure.example/c","name":"No"},
        {"uri":"https://identifier.buildingsmart.org/uri/x/y/1/class/d"}]}"#;
    let c = parse_online(r).unwrap();
    assert_eq!(c.len(), 2);
    assert_eq!((c[0].code.as_str(), c[0].dictionary.as_str()), ("Ss_25_10", "Uniclass 2015"));
    assert_eq!((c[1].code.as_str(), c[1].dictionary.as_str()), ("Thing", "y"));
    assert!(parse_online("not json").is_err());
}

#[test]
fn assign_writes_class_and_properties_as_one_undo_step() {
    let (mut m, a, b) = model_with_walls();
    let props = BTreeMap::from([
        ("Pset_WallCommon.FireRating".to_string(), "REI 60".to_string()),
        ("Pset_WallCommon.LoadBearing".to_string(), "yes".to_string()),
        ("Pset_WallCommon.ThermalTransmittance".to_string(), "0,35".to_string()),
    ]);
    let before = m.journal_len().unwrap();
    let out = run_with(&mut m, Op::Assign { targets: vec![("wall".into(), a), ("wall".into(), b)], uri: WALL_URI.into(), props }, None).unwrap();
    let Out::Assigned { elements, class, props } = out else { panic!() };
    assert_eq!((elements, class.code.as_str(), props), (2, "IfcWall", 3));
    for w in [a, b] {
        let got = assigned(&m, "wall", w);
        assert_eq!(got, [Assigned { dictionary: "IFC".into(), uri: WALL_URI.into(), code: "IfcWall".into(), name: "Wall".into() }]);
        let p = m.props("wall", w).unwrap();
        let get = |k: &str| p.iter().find(|x| x.0 == k).map(|x| x.1.clone());
        assert_eq!(get("Pset_WallCommon.FireRating"), Some(Value::Text("REI 60".into())));
        assert_eq!(get("Pset_WallCommon.LoadBearing"), Some(Value::Integer(1)));
        assert_eq!(get("Pset_WallCommon.ThermalTransmittance"), Some(Value::Real(0.35)));
    }
    assert_eq!(m.journal_len().unwrap(), before + 1, "one step for both walls and all values");
    m.undo().unwrap();
    assert!(assigned(&m, "wall", a).is_empty() && assigned(&m, "wall", b).is_empty());
    assert!(m.props("wall", a).unwrap().iter().all(|p| !p.0.starts_with("Pset_WallCommon")));
}

#[test]
fn a_second_class_of_the_same_dictionary_replaces_the_first_and_clear_removes_it() {
    let (mut m, a, _) = model_with_walls();
    let t = vec![("wall".to_string(), a)];
    let put = |m: &mut Model, uri: &str| run_with(m, Op::Assign { targets: t.clone(), uri: uri.into(), props: BTreeMap::new() }, None).unwrap();
    put(&mut m, WALL_URI);
    put(&mut m, "https://identifier.buildingsmart.org/uri/nbs/uniclass2015/1/class/Ss_25");
    put(&mut m, "https://identifier.buildingsmart.org/uri/buildingsmart/ifc/4.3/class/IfcCurtainWall");
    let got = assigned(&m, "wall", a);
    assert_eq!(got.iter().map(|x| (x.dictionary.as_str(), x.code.as_str())).collect::<Vec<_>>(), [("IFC", "IfcCurtainWall"), ("Uniclass", "Ss_25")]);
    let Out::Cleared { elements } = run_with(&mut m, Op::Clear { targets: t.clone(), dictionary: Some("ifc".into()) }, None).unwrap() else { panic!() };
    assert_eq!(elements, 1);
    assert_eq!(assigned(&m, "wall", a).len(), 1);
    run_with(&mut m, Op::Clear { targets: t.clone(), dictionary: None }, None).unwrap();
    assert!(assigned(&m, "wall", a).is_empty());
    let e = run_with(&mut m, Op::Clear { targets: t, dictionary: None }, None).unwrap_err();
    assert_eq!(e.code, "nothing_to_clear");
}

#[test]
fn an_unknown_uri_is_refused_with_a_hint_and_writes_nothing() {
    let (mut m, a, _) = model_with_walls();
    let before = m.journal_len().unwrap();
    let bad = |m: &mut Model, uri: &str| {
        run_with(m, Op::Assign { targets: vec![("wall".into(), a)], uri: uri.into(), props: BTreeMap::new() }, None).unwrap_err()
    };
    let e = bad(&mut m, "https://identifier.buildingsmart.org/uri/buildingsmart/ifc/4.3/class/IfcWal");
    assert_eq!(e.code, "unknown_uri");
    assert!(e.message.contains("IfcWal") && e.hint.contains("bsdd_search"), "{e}");
    let e = bad(&mut m, "https://example.com/uri/x/class/ifcwall");
    assert!(e.hint.contains(WALL_URI), "a near miss names the class it may mean: {e}");
    let e = bad(&mut m, "");
    assert_eq!(e.code, "unknown_uri");
    assert_eq!(m.journal_len().unwrap(), before);
    assert!(assigned(&m, "wall", a).is_empty());
}

#[test]
fn bad_targets_properties_and_values_are_refused_whole() {
    let (mut m, a, _) = model_with_walls();
    let go = |m: &mut Model, t: Vec<(String, i64)>, p: &[(&str, &str)]| {
        let props = p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        run_with(m, Op::Assign { targets: t, uri: WALL_URI.into(), props }, None).unwrap_err()
    };
    assert_eq!(go(&mut m, vec![], &[]).code, "no_target");
    assert_eq!(go(&mut m, vec![("wall".into(), 999)], &[]).code, "unknown_element");
    assert_eq!(go(&mut m, vec![("nonesuch".into(), 1)], &[]).code, "unknown_element");
    let e = go(&mut m, vec![("wall".into(), a)], &[("Pset_WallCommon.Colour", "red")]);
    assert_eq!(e.code, "unknown_property");
    assert!(e.hint.contains("Pset_WallCommon.FireRating"), "{e}");
    assert_eq!(go(&mut m, vec![("wall".into(), a)], &[("Pset_WallCommon.LoadBearing", "maybe")]).code, "bad_value");
    assert_eq!(go(&mut m, vec![("wall".into(), a)], &[("Pset_WallCommon.ThermalTransmittance", "warm")]).code, "bad_value");
    assert!(assigned(&m, "wall", a).is_empty(), "a refused call leaves no class behind");
}

#[test]
fn the_bundled_cache_is_consistent() {
    let mut uris = std::collections::HashSet::new();
    for d in dictionaries() {
        assert!(!d.classes.is_empty() && d.uri.starts_with("https://") && !d.name.contains('.'), "{}", d.name);
        for c in &d.classes {
            assert!(uris.insert(c.uri.clone()), "duplicate uri {}", c.uri);
            assert!(c.uri.starts_with(&d.uri) && c.uri.contains("/class/"), "{}", c.uri);
            assert_eq!(c.dictionary, d.name);
            let mut keys = std::collections::HashSet::new();
            for p in &c.properties {
                assert!(p.set.starts_with("Pset_") && keys.insert(p.key()), "{} {}", c.code, p.key());
            }
        }
    }
}

#[test]
fn a_refusal_names_a_translatable_key_and_the_values_for_its_text() {
    let (mut m, a, _) = model_with_walls();
    let go = |m: &mut Model, uri: &str, p: &[(&str, &str)]| {
        let props = p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        run_with(m, Op::Assign { targets: vec![("wall".into(), a)], uri: uri.into(), props }, None).unwrap_err()
    };
    let arg = |e: &Refusal, k: &str| e.args.iter().find(|x| x.0 == k).map(|x| x.1.clone());
    let e = go(&mut m, "https://example.com/none", &[]);
    assert_eq!((e.key().as_str(), arg(&e, "what").as_deref()), ("cls.bsdd.err.unknown_uri", Some("https://example.com/none")));
    let e = go(&mut m, WALL_URI, &[("Pset_WallCommon.LoadBearing", "maybe")]);
    assert_eq!(e.key(), "cls.bsdd.err.bad_value_bool");
    assert_eq!((arg(&e, "what").as_deref(), arg(&e, "value").as_deref()), (Some("Pset_WallCommon.LoadBearing"), Some("maybe")));
    let e = go(&mut m, WALL_URI, &[("Pset_WallCommon.ThermalTransmittance", "warm")]);
    assert_eq!(e.key(), "cls.bsdd.err.bad_value_number");
    let e = go(&mut m, WALL_URI, &[("Pset_WallCommon.Colour", "red")]);
    assert_eq!((e.key().as_str(), arg(&e, "class").as_deref()), ("cls.bsdd.err.unknown_property", Some("IfcWall")));
    assert!(arg(&e, "list").unwrap().contains("Pset_WallCommon.FireRating"));
    let e = run_with(&mut m, Op::Search { text: " ".into(), dictionary: None, limit: 5 }, None).unwrap_err();
    assert_eq!(e.key(), "cls.bsdd.err.empty_query");
    let e = run_with(&mut m, Op::Search { text: "wall".into(), dictionary: Some("Nonesuch".into()), limit: 5 }, None).unwrap_err();
    assert_eq!((e.key().as_str(), arg(&e, "what").as_deref()), ("cls.bsdd.err.unknown_dictionary", Some("Nonesuch")));
}
