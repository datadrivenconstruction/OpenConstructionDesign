// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::doc::FamDoc;
use super::name::{canon, ident, is_ident, new_name, nfc, shown};
use super::{catalog, ddcf, Family, Kind, Lod, Value};
use std::borrow::Cow;

/// Shown names of a width in several scripts, right-to-left ones included.
const WIDTHS: [&str; 9] = [
    "Breite der Tür",
    "Largeur (libre)",
    "Πλάτος πόρτας",
    "Ширина двери",
    "عرض الباب",
    "רוחב הדלת",
    "दरवाज़े की चौड़ाई",
    "ドアの 幅",
    "2 Flügel",
];

fn family(w: &str) -> String {
    let id = ident(w).unwrap();
    format!(
        "family Leaf\nparam {id} length type 900mm\nlabel {id} \"{w}\"\nparam Half length type = [{w}] / 2\n\
         ref R x = [{w}]\nextrude Body rect(0, 0, [{w}], 40mm) z(0, 2m)\n\
         connector [{w} 1] pipe outlet at([{w}] / 2, 0, 0) dir(0, -1, 0) size(20mm)\n\
         type \"{w} 800\" [{w}]=800mm\n"
    )
}

#[test]
fn a_formula_reads_a_name_in_any_script() {
    for w in WIDTHS {
        let f = Family::parse(&family(w)).unwrap_or_else(|e| panic!("{w}: {e}"));
        let id = ident(w).unwrap();
        assert!(is_ident(&id), "{id}");
        assert_eq!(f.params[0].name, id);
        assert_eq!(f.label(&id), w);
        assert_eq!(f.param_shown(w).unwrap().name, id);
        assert_eq!(f.types[0].name, format!("{w} 800"));
        let r = f.resolve(&f.types[0].values, &[]).unwrap();
        assert!((r.num("Half").unwrap() - 0.4).abs() < 1e-12, "{w}");
        let b = f.build(&r, Lod::Medium).unwrap();
        assert!((b.bbox[1].x - 0.8).abs() < 1e-9, "{w}");
        let p = f.ports(&r).unwrap();
        assert_eq!(p[0].name, ident(&format!("{w} 1")).unwrap());
        assert!((p[0].at.x - 0.4).abs() < 1e-9);
    }
}

#[test]
fn a_family_file_with_shown_names_reads_back_the_same() {
    for w in WIDTHS {
        let text = ddcf::fmt(&family(w)).unwrap();
        assert!(!text.contains('['), "stored text holds identifiers only: {text}");
        assert_eq!(ddcf::fmt(&text).unwrap(), text, "{w}");
        assert_eq!(Family::parse(&text).unwrap(), Family::parse(&family(w)).unwrap());
        assert!(matches!(canon(&text), Cow::Borrowed(_)));
    }
}

#[test]
fn a_catalogue_shows_the_names_and_reads_them_back() {
    for w in WIDTHS {
        let f = Family::parse(&family(w)).unwrap();
        let csv = catalog::export_csv(&f, &f.types);
        assert!(csv.lines().next().unwrap().contains(w), "{csv}");
        let back = catalog::import_csv(&f, &csv, "mm").unwrap();
        assert_eq!(back.types, f.types, "{w}");
    }
}

#[test]
fn composed_and_decomposed_spellings_are_one_name() {
    let (nfd, one) = ("Tu\u{308}r", "Tür");
    assert_eq!(nfc(nfd), one);
    let f = Family::parse(&format!(
        "family F\nparam {nfd} length type 1m\nextrude B rect(0, 0, {one}, 1m) z(0, {nfd})\ntype A {nfd}=2m\n"
    ))
    .unwrap();
    assert_eq!(f.params[0].name, one);
    assert_eq!(f.types[0].values, vec![(one.to_string(), Value::Num(2.0))]);
    let e = Family::parse(&format!("family F\nparam {nfd} length type 1m\nparam {one} length type 1m\n")).unwrap_err();
    assert!(e.to_string().contains("duplicate parameter"), "{e}");
}

#[test]
fn text_without_shown_names_stays_as_it_is() {
    let t = "family Old [x] # note [a b]\nparam Ширина length type 6\"\nmesh M data([[0, 1], [2, 3]])\n\
             table T (A [mm]; B)\nparam S text type \"[left] a\u{308}\"\n";
    assert_eq!(canon(t), t);
}

#[test]
fn direction_marks_do_not_make_another_name() {
    assert_eq!(shown("\u{202B}عرض\u{202C}  الباب\u{200F}").unwrap(), "عرض الباب");
    assert_eq!(ident("\u{200F}عرض الباب").unwrap(), "عرض_الباب");
    // a joiner inside a word belongs to its spelling
    assert_eq!(ident("نمی\u{200C}خواهم").unwrap(), "نمی\u{200C}خواهم");
}

#[test]
fn bad_and_reserved_names_say_why() {
    for (n, part) in [("", "empty"), ("  ", "empty"), ("a\"b", "cannot stand"), ("a]b", "cannot stand"), ("a (b", "in pairs"), ("***", "letter or a digit")] {
        let e = new_name(n).unwrap_err();
        assert!(e.contains(part), "{n}: {e}");
    }
    for n in ["and", "pi", "true"] {
        assert!(new_name(n).unwrap_err().contains("word of the formulas"), "{n}");
    }
    assert_eq!(new_name("Width").unwrap(), ("Width".into(), None));
    assert_eq!(new_name("Door width").unwrap(), ("Door_width".into(), Some("Door width".into())));
}

#[test]
fn one_shown_name_means_one_item() {
    let two = "family F\nparam A length type 1m\nparam B length type 1m\nlabel A \"Width of it\"\nlabel B \"Width of it\"\n";
    let e = Family::parse(two).unwrap_err().to_string();
    assert!(e.contains("line 5") && e.contains("already means A"), "{e}");
    let e = Family::parse("family F\nparam A length type 1m\nparam B length type 1m\nlabel A \"B\"\n").unwrap_err().to_string();
    assert!(e.contains("already means B"), "{e}");
    let e = Family::parse("family F\nparam A length type 1m\nlabel A \"x y\"\nlabel A \"z\"\n").unwrap_err().to_string();
    assert!(e.contains("two labels"), "{e}");
    let e = Family::parse("family F\nparam A length type 1m\nlabel A \"Breite\"\nref R x = Breite\n").unwrap_err().to_string();
    assert!(e.contains("[Breite] or A"), "{e}");
}

#[test]
fn a_formula_with_a_bare_spaced_name_points_to_brackets() {
    let e = Family::parse("family F\nparam Door_width length type 1m\nref R x = Door width / 2\n").unwrap_err().to_string();
    assert!(e.contains("[Door width]"), "{e}");
}

#[test]
fn the_document_adds_renames_and_edits_by_shown_name() {
    let mut d = FamDoc::new("family F\n");
    d.add_param("عرض الباب", Kind::Length, false, "900mm").unwrap();
    d.add_param("Half", Kind::Length, false, "= [عرض الباب] / 2").unwrap();
    assert!(d.add_param("عرض  الباب", Kind::Length, false, "1m").is_err(), "the same name again");
    assert!(d.add_param("not", Kind::Length, false, "1m").is_err());
    for number in ["2m", "1E", "2 + 3", "٣"] {
        let e = d.add_param(number, Kind::Length, false, "1m").unwrap_err().to_string();
        assert!(e.contains("reads as a number"), "{number}: {e}");
    }
    d.set_param("عرض الباب", Kind::Length, true, "800mm").unwrap();
    d.set_label("Half", "Halbe Breite").unwrap();
    let f = d.family().unwrap();
    assert!(f.params[0].instance);
    assert_eq!(f.label("Half"), "Halbe Breite");
    assert!((f.resolve(&[], &[]).unwrap().num("Half").unwrap() - 0.4).abs() < 1e-12);
    d.set_label("Half", "").unwrap();
    assert_eq!(d.family().unwrap().label("Half"), "Half");
}

#[test]
fn a_nested_family_reads_its_own_names() {
    let t = "family Outer\nparam Outer_w length type 1m\nlabel Outer_w \"Breite außen\"\n\
             nest N Inner at([Breite außen], 0, 0) set([Breite innen] = [Breite außen] / 2)\n\
             begin\nfamily Inner\nparam Breite_innen length type 1m\nlabel Breite_innen \"Breite innen\"\n\
             extrude B rect(0, 0, [Breite innen], 1m) z(0, 1m)\nend\n";
    let f = Family::parse(t).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let b = f.build(&r, Lod::Medium).unwrap();
    assert!((b.bbox[0].x - 1.0).abs() < 1e-9 && (b.bbox[1].x - 1.5).abs() < 1e-9, "{:?}", b.bbox);
}

const TWO: &str = "family Two\nparam Tint text type \"#112233\"\n\
    extrude A rect(0, 0, 1m, 1m) z(0, 1m) mat(\"Oak\") color(\"#A0b1C2\") # first\n\
    extrude B rect(2m, 0, 3m, 1m) z(0, 1m) mat(\"Steel\") color(Tint)\nextrude C rect(4m, 0, 5m, 1m) z(0, 1m)\n\
    type T Tint=\"#010203\"\ntype Plain Tint=\"\"\n";

#[test]
fn a_part_keeps_the_colour_the_family_gives_it() {
    let f = Family::parse(TWO).unwrap();
    let colors = |k: usize| -> Vec<Option<u32>> {
        let r = f.resolve(&f.types[k].values, &[]).unwrap();
        f.build(&r, Lod::Medium).unwrap().parts.iter().map(|p| p.color).collect()
    };
    assert_eq!(colors(0), [Some(0xA0B1C2), Some(0x010203), None]);
    assert_eq!(colors(1), [Some(0xA0B1C2), None, None]);
    let text = ddcf::fmt(TWO).unwrap();
    assert!(text.contains("color(\"#A0b1C2\") # first"), "{text}");
    assert_eq!(Family::parse(&text).unwrap(), f);
}

#[test]
fn the_document_sets_and_clears_a_part_colour() {
    let mut d = FamDoc::new(TWO);
    let first = |d: &FamDoc| {
        let f = d.family().unwrap();
        f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap().parts[0].color
    };
    let name = d.family().unwrap().solids[0].name.clone();
    d.set_solid_color(&name, Some(0x00FF7F)).unwrap();
    assert_eq!(first(&d), Some(0x00FF7F));
    d.set_solid_color(&name, None).unwrap();
    assert_eq!(first(&d), None);
    assert_eq!(d.family().unwrap().solids.len(), 3);
}

#[test]
fn a_nested_part_brings_its_colour() {
    let t = format!("family Host\nnest N Two type(T) at(0, 0, 0)\nbegin\n{TWO}end\n");
    let f = Family::parse(&t).unwrap();
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap();
    let c: Vec<Option<u32>> = b.parts.iter().map(|p| p.color).collect();
    assert_eq!(c, [Some(0xA0B1C2), Some(0x010203), None]);
}

#[test]
fn a_bad_colour_is_refused_with_its_text() {
    let e = Family::parse("family F\nextrude A rect(0, 0, 1m, 1m) z(0, 1m) color(\"red\")\n").unwrap_err().to_string();
    assert!(e.contains("'red'") && e.contains("#RRGGBB"), "{e}");
    let e = Family::parse("family F\nextrude A rect(0, 0, 1m, 1m) z(0, 1m) color(Nope)\n").unwrap_err().to_string();
    assert!(e.contains("Nope"), "{e}");
}
