// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Validation pipeline tests: every code, stopping after a stage, messages, budgets.

use super::validate::{validate, Limits, Severity, CODES};
use super::{Family, Lod};

const DESK: &str = r#"family Desk
category furniture
param Width length type 1200mm
param Depth length type 600mm
param Height length type 740mm
param Top length type 40mm
ref CenterLR x = 0
ref CenterFB y = 0
ref Left x ~ -500mm
ref Right x ~ 500mm
ref Front y ~ -250mm
ref Back y ~ 250mm
eq Left CenterLR Right
eq Front CenterFB Back
dim Width Left Right
dim Depth Front Back
extrude Board rect(Left, Front, Right, Back) z(Height - Top, Height)
type "Small" Width=800mm
type "Wide" Width=1800mm
"#;

fn lim() -> Limits {
    Limits::default()
}

fn lines_of(r: &super::validate::Report, code: &str) -> Vec<usize> {
    r.find(code).unwrap_or_else(|| panic!("{code}: {r:?}")).lines.clone()
}

#[test]
fn validate_ok_table_family() {
    let r = validate(DESK, &lim());
    assert!(r.ok, "{r:?}");
    assert!(r.findings.iter().all(|f| f.severity == Severity::Warn), "{r:?}");
    assert_eq!((r.stats.bodies, r.stats.types), (1, 2));
    assert_eq!(r.stats.stage, "kernel");
}

#[test]
fn validate_parse_error() {
    let r = validate("family X\nfoo bar\n", &lim());
    assert!(!r.ok);
    assert_eq!(lines_of(&r, "parse_error"), vec![2]);
}

#[test]
fn validate_unknown_ref() {
    let t = DESK.replace("rect(Left, Front, Right, Back)", "rect(Left, Front, Right, Nowhere)");
    let r = validate(&t, &lim());
    assert_eq!(lines_of(&r, "unknown_ref"), vec![17], "{r:?}");
}

#[test]
fn validate_formula_cycle() {
    let r = validate("family C\nparam A length type = B\nparam B length type = A\n", &lim());
    assert_eq!(lines_of(&r, "formula_cycle"), vec![2, 3], "{r:?}");
}

#[test]
fn validate_sketch_conflict() {
    // half-width 500 mm with a width of 1200 mm
    let t = DESK.replace("dim Depth", "dim 500mm Left CenterLR\ndim Depth");
    let r = validate(&t, &lim());
    assert!(!r.ok);
    let l = lines_of(&r, "sketch_conflict");
    assert!(l.contains(&16), "the added dim is in the minimal set: {l:?}");
    assert!(!l.contains(&17), "unrelated Front/Back dim is not: {l:?}");
    assert_eq!(r.stats.stage, "sketch", "stops after the sketch stage");
}

#[test]
fn validate_sketch_underconstrained() {
    let t = DESK.replace("eq Left CenterLR Right\n", "");
    let r = validate(&t, &lim());
    assert!(r.ok, "{r:?}");
    let f = r.find("sketch_underconstrained").expect("warn");
    assert_eq!(f.severity, Severity::Warn);
    assert!(f.lines.contains(&9) && f.lines.contains(&10), "{f:?}");
}

#[test]
fn validate_type_fails() {
    let t = format!("{DESK}param N int type 2\nparam Half length type = Width / N\ntype \"Zero\" N=0\n");
    let r = validate(&t, &lim());
    assert!(!r.ok);
    let f = r.find("type_fails").expect("type_fails");
    assert!(f.lines.contains(&22), "{f:?}");
    assert!(f.msg.contains("Zero"), "{f:?}");
}

#[test]
fn validate_flex_fails() {
    // the divisor becomes zero at Height ×0.5
    let t = DESK.replace("param Top length type 40mm
", "param Top length type 40mm
param K length type = Width / if(Height < 500mm, 0, 1)
");
    let r = validate(&t, &lim());
    let f = r.find("flex_fails").unwrap_or_else(|| panic!("{r:?}"));
    assert_eq!(f.severity, Severity::Warn);
    assert!(r.ok, "flex is a warning: {r:?}");
}

#[test]
fn validate_nonmanifold() {
    let t = format!("{DESK}extrude Bow poly(0,0, 1m,1m, 1m,0, 0,1m) z(0, 1m)\n");
    let r = validate(&t, &lim());
    assert!(lines_of(&r, "nonmanifold").contains(&20), "{r:?}");
}

#[test]
fn validate_zero_volume() {
    let t = DESK.replace("z(Height - Top, Height)", "z(Height, Height)");
    let r = validate(&t, &lim());
    assert!(!r.ok);
    let l = lines_of(&r, "zero_volume");
    assert!(l.contains(&17), "{l:?}");
}

#[test]
fn validate_too_large() {
    let t = DESK.replace("Width=1800mm", "Width=80m");
    let r = validate(&t, &lim());
    assert!(r.has("too_large"), "{r:?}");
}

#[test]
fn validate_budget() {
    let l = Limits { lines: 10, ..lim() };
    let r = validate(DESK, &l);
    assert!(r.has("budget") && !r.ok);
    assert_eq!(r.stats.stage, "limits");
    let l = Limits { types: 1, ..lim() };
    assert!(validate(DESK, &l).has("budget"));
    let l = Limits { bodies: 0, ..lim() };
    assert!(validate(DESK, &l).has("budget"));
}

#[test]
fn validate_eval_timeout() {
    let l = Limits { eval_ms: 0, ..lim() };
    let r = validate(DESK, &l);
    assert!(r.has("eval_timeout") && !r.ok, "{r:?}");
}

#[test]
fn too_much_work_is_refused_by_count_not_by_the_clock() {
    let slow = |work| Limits { work, eval_ms: 600_000, ..lim() };
    for _ in 0..2 {
        let r = validate(DESK, &slow(10));
        assert!(!r.ok && r.find("eval_timeout").is_some_and(|f| f.msg.contains("10 triangles")), "{r:?}");
    }
    assert!(validate(DESK, &slow(Limits::default().work)).ok);
}

#[test]
fn stage_stops_after_error() {
    // parse error: neither the sketch nor the types are checked
    let r = validate("family X\nbad line\nextrude A rect(0,0,0,0) z(0,0)\n", &lim());
    assert_eq!(r.stats.stage, "parse");
    assert_eq!(r.findings.len(), 1, "{r:?}");
}

#[test]
fn lines_point_to_source() {
    // comments and blank lines do not shift line numbers
    let t = format!("# header\n\n{DESK}");
    let t = t.replace("z(Height - Top, Height)", "z(Height, Height)");
    let r = validate(&t, &lim());
    let src: Vec<&str> = t.lines().collect();
    for n in lines_of(&r, "zero_volume") {
        assert!(src[n - 1].starts_with("extrude") || src[n - 1].starts_with("type"), "{n}: {}", src[n - 1]);
    }
}

#[test]
fn codes_list_is_stable() {
    assert_eq!(
        CODES,
        [
            "parse_error",
            "unknown_ref",
            "formula_cycle",
            "sketch_conflict",
            "sketch_underconstrained",
            "type_fails",
            "flex_fails",
            "nonmanifold",
            "zero_volume",
            "too_large",
            "budget",
            "eval_timeout",
            "missing_meta",
            "no_symbol",
            "mep_no_connector",
            "literal_material",
            "small_body_coarse"
        ]
    );
    // every code has a title and a hint in both languages
    for lang in ["en", "ru"] {
        let p = format!("{}/../ui/data/i18n/{lang}/fam_validate.json", env!("CARGO_MANIFEST_DIR"));
        let s = std::fs::read_to_string(&p).expect(&p);
        for c in CODES {
            assert!(s.contains(&format!("\"fam.val.{c}\"")), "{lang} {c}");
            assert!(s.contains(&format!("\"fam.val.{c}.hint\"")), "{lang} {c} hint");
        }
    }
}

#[test]
fn validate_budget_300_lines_40_bodies_20_types() {
    let mut t = String::from("family Big\nparam W length type 1000mm\n");
    for i in 0..40 {
        t += &format!("extrude B{i} rect(0, 0, W, 100mm) z({}mm, {}mm)\n", i * 10, i * 10 + 8);
    }
    for i in 0..20 {
        t += &format!("type \"T{i}\" W={}mm\n", 500 + i * 50);
    }
    while t.lines().count() < 300 {
        t += "# padding\n";
    }
    let t0 = std::time::Instant::now();
    let r = validate(&t, &lim());
    let ms = t0.elapsed().as_millis();
    assert!(r.ok, "{r:?}");
    assert_eq!((r.stats.lines, r.stats.bodies, r.stats.types), (300, 40, 20));
    // 150 ms in release; a debug build is an order of magnitude slower
    let cap = if cfg!(debug_assertions) { 3000 } else { 150 };
    assert!(ms <= cap, "{ms} ms");
}

/// Tone skins (shade, light, streak) carry no volume by kind, and a bare type grows no crown:
/// neither is a zero-volume body.
#[test]
fn validate_tone_skins_are_not_zero_volume_bodies() {
    let organ = |name: &str, part: &str| {
        format!("plant {name} part({part}) form(0) height(8000mm) crown(5000mm) trunk(300mm) clear(2000mm) leaf(Leaf) seed(5)\n")
    };
    let mut t = String::from("family T\ncategory planting\nhost floor\nparam Leaf number type 1\n");
    for (n, p) in [("Stem", "wood"), ("Crown", "foliage"), ("Shade", "shade"), ("Light", "light"), ("Streak", "streak")] {
        t.push_str(&organ(n, p));
    }
    t.push_str("type \"Full\" Leaf=1\ntype \"Bare\" Leaf=0\n");
    let r = validate(&t, &lim());
    assert!(r.ok && r.find("zero_volume").is_none(), "{r:?}");
}

fn nested(levels: usize) -> String {
    let mut t = String::from("family L0\nparam S length type 100mm\nextrude B rect(0, 0, S, S) z(0, S)\n");
    for i in 1..=levels {
        t.push_str(&format!("begin\nfamily L{i}\nparam S length type 100mm\nextrude B rect(0, 0, S, S) z(0, S)\n"));
    }
    for _ in 0..levels {
        t.push_str("end\n");
    }
    t
}

/// One nesting number: the parser limit and the validation budget are the same constant.
#[test]
fn nest_limit_is_one_number() {
    use super::ext::MAX_NEST;
    assert_eq!(Limits::default().nest_depth, MAX_NEST);
    let ok = validate(&nested(MAX_NEST), &Limits::default());
    assert!(!ok.has("budget") && !ok.has("parse"), "{ok:?}");
    let over = validate(&nested(MAX_NEST + 1), &Limits::default());
    assert!(!over.ok, "{over:?}");
    let tight = Limits { nest_depth: MAX_NEST - 1, ..Limits::default() };
    assert!(validate(&nested(MAX_NEST), &tight).has("budget"));
}

const META: &str = "param Description text type \"Desk, generic\"
param Manufacturer text type \"Generic\"
param CostUnit text type \"pcs\"
param Classification.DIN276 text type \"610\"
";
const HEAD: &str = "ddcf 2
family Desk
version 1.0.0
uid 0123456789abcdef0123456789abcdef
kind generic
category furniture
";

/// A complete family: header, type data, a plan symbol, a material parameter.
fn complete() -> String {
    let body = DESK
        .replace("family Desk
category furniture
", &format!("{HEAD}{META}"))
        .replace("param Top length type 40mm", "param Top length type 40mm
param Wood material type \"Oak\"")
        .replace("z(Height - Top, Height)", "z(Height - Top, Height) mat(Wood)");
    format!("{body}symbol rect(Left, Front, Right, Back)
")
}

fn standard_codes(r: &super::validate::Report) -> Vec<&'static str> {
    ["missing_meta", "no_symbol", "mep_no_connector", "literal_material", "small_body_coarse"]
        .into_iter()
        .filter(|c| r.has(c))
        .collect()
}

#[test]
fn standard_complete_family_is_clean() {
    let r = validate(&complete(), &lim());
    assert!(r.ok && standard_codes(&r).is_empty(), "{r:?}");
}

#[test]
fn validate_missing_meta() {
    // the declared format owes the whole header and the type data: an error
    let t = complete().replace("param Manufacturer text type \"Generic\"
", "");
    let r = validate(&t, &lim());
    assert!(!r.ok, "{r:?}");
    let f = r.find("missing_meta").expect("missing_meta");
    assert_eq!((f.severity, f.msg.as_str()), (Severity::Error, "missing: Manufacturer"));
    // an older text without the header is only warned
    let r = validate(DESK, &lim());
    assert_eq!(r.find("missing_meta").map(|f| f.severity), Some(Severity::Warn), "{r:?}");
    assert!(r.ok);
}

#[test]
fn validate_no_symbol() {
    let t = complete().replace("symbol rect(Left, Front, Right, Back)
", "");
    let r = validate(&t, &lim());
    assert_eq!(r.find("no_symbol").map(|f| f.severity), Some(Severity::Warn), "{r:?}");
    assert!(r.ok && !r.has("missing_meta"));
}

#[test]
fn validate_mep_no_connector() {
    let plumbing = complete().replace("category furniture", "category plumbing");
    let r = validate(&plumbing, &lim());
    assert_eq!(r.find("mep_no_connector").map(|f| f.severity), Some(Severity::Warn), "{r:?}");
    let with = format!("{plumbing}connector Inlet pipe at(0, 0, 0) dir(0, 0, -1) size(20mm)
");
    let r = validate(&with, &lim());
    assert!(!r.has("mep_no_connector"), "{r:?}");
    // a furniture family needs none
    assert!(!validate(&complete(), &lim()).has("mep_no_connector"));
}

#[test]
fn validate_literal_material() {
    let t = complete().replace("mat(Wood)", "mat(\"Oak\")");
    let r = validate(&t, &lim());
    assert_eq!(r.find("literal_material").map(|f| f.severity), Some(Severity::Warn), "{r:?}");
    // fixed products keep a literal material
    let r = validate(&t.replace("category furniture", "category plumbing"), &lim());
    assert!(!r.has("literal_material"), "{r:?}");
}

#[test]
fn validate_small_body_coarse() {
    let small = "extrude Knob rect(Left, Front, Left + 10mm, Front + 10mm) z(0, 10mm) mat(Wood)
";
    let r = validate(&format!("{}{small}", complete()), &lim());
    let f = r.find("small_body_coarse").unwrap_or_else(|| panic!("{r:?}"));
    assert!(f.msg.contains("'Knob' is 10 mm") && f.msg.contains("coarse"), "{}", f.msg);
    let fine = small.replace(" mat(Wood)", " mat(Wood) show(fine)");
    let r = validate(&format!("{}{fine}", complete()), &lim());
    assert!(!r.has("small_body_coarse"), "{r:?}");
    // 40 mm: fine at the medium level, too small for the coarse one
    let mid = small.replace("10mm, Front + 10mm", "40mm, Front + 40mm").replace("z(0, 10mm)", "z(0, 40mm)");
    let r = validate(&format!("{}{mid}", complete()), &lim());
    assert!(r.has("small_body_coarse"), "{r:?}");
    let mid = mid.replace("mat(Wood)", "mat(Wood) show(medium, fine)");
    assert!(!validate(&format!("{}{mid}", complete()), &lim()).has("small_body_coarse"));
}

/// Types built on several threads give what one thread gives: same results, same order,
/// a failing type in its place.
#[test]
fn type_checks_on_threads_match_one_thread() {
    use super::validate::check_types;
    use super::{Family, Value};
    let text = format!("{DESK}type \"Bad\" Width=0mm\ntype \"Tall\" Height=900mm\n");
    let f = Family::parse(&text).unwrap();
    let targets: Vec<(String, Vec<(String, Value)>)> = f.types.iter().map(|t| (t.name.clone(), t.values.clone())).collect();
    let end = web_time::Instant::now() + web_time::Duration::from_secs(600);
    let sum = |n: usize| -> Vec<String> {
        check_types(&f, &targets, end, n)
            .into_iter()
            .map(|r| match r {
                Some(Ok((b, cards))) => format!("ok {:.9} {} {cards}", b.volume, b.mesh.triangles.len()),
                Some(Err(e)) => format!("err {e}"),
                None => "none".into(),
            })
            .collect()
    };
    let one = sum(0);
    assert_eq!(one.len(), 4);
    assert!(one.iter().all(|x| x != "none"), "{one:?}");
    assert_eq!(sum(3), one);
    assert_eq!(sum(1), one);
}

const PINS: &str = "family Pins\nextrude P circle(0, 0, 6mm) z(0, 50mm) grid(30, 30, 40mm, 40mm)\n";

#[test]
fn a_stop_ends_one_heavy_type_between_its_steps() {
    let f = Family::parse(PINS).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let stop = crate::cancel::Token::new();
    stop.cancel();
    let built = crate::cancel::scope(&stop, || f.build(&r, Lod::Medium));
    assert!(built.is_err(), "a cancelled build runs to its end");
    let report = crate::cancel::scope(&stop, || validate(PINS, &lim()));
    assert!(!report.ok && report.has("eval_timeout"), "{report:?}");
}

#[test]
fn no_further_type_is_built_once_the_work_is_over() {
    let text = format!("{PINS}param H length type 50mm\ntype \"A\" H=50mm\ntype \"B\" H=60mm\ntype \"C\" H=70mm\n");
    let f = Family::parse(&text).unwrap();
    let targets: Vec<_> = f.types.iter().map(|t| (t.name.clone(), t.values.clone())).collect();
    let meter = crate::cancel::Token::new().metered(10);
    let far = web_time::Instant::now() + std::time::Duration::from_secs(600);
    let got = crate::cancel::scope(&meter, || super::validate::check_types(&f, &targets, far, 0));
    assert!(meter.over_work() && got.iter().all(Option::is_none));
}

/// A hidden tab between two steps is not work: the clock of the check does not run then.
#[test]
fn time_between_the_steps_is_not_counted() {
    let text = "family Box\ncategory generic\nextrude A rect(0, 0, 100mm, 100mm) z(0, 100mm)\n";
    let lim = Limits { eval_ms: 3_000, ..Limits::default() };
    let mut check = super::validate::Checking::new(text, &lim);
    std::thread::sleep(std::time::Duration::from_millis(3_100));
    let report = loop {
        if let Some(r) = check.step() {
            break r;
        }
    };
    assert!(!report.findings.iter().any(|f| f.code == "eval_timeout"), "{report:?}");
    assert!(!check.stopped());
}
