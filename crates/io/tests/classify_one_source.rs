// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One source of the classifier code: IFC, component records and `elements.parquet` give the same
//! codes for a type, and a type that has only the old `Classification` parameter gives the same
//! code through translation.

#![cfg(feature = "link")]

use std::collections::{BTreeSet, HashMap};

use ddc_io::elements_parquet::collect;
use ddc_io::ifc::export_ifc;
use ddc_model::{CompSpec, Model};

type Codes = BTreeSet<(String, String)>;

fn pairs(v: &[(String, String)]) -> Codes {
    v.iter().cloned().collect()
}

/// (system, code) of every IfcClassificationReference of an IFC text.
fn ifc_codes(t: &str) -> Codes {
    let line = |ent: &str| -> Vec<(u32, String)> {
        t.lines()
            .filter_map(|l| {
                let (id, rest) = l.strip_prefix('#')?.split_once('=')?;
                rest.strip_prefix(ent)?.strip_prefix('(')?;
                Some((id.parse().ok()?, rest[ent.len() + 1..].to_string()))
            })
            .collect()
    };
    let systems: HashMap<u32, String> = line("IFCCLASSIFICATION")
        .into_iter()
        .map(|(id, a)| (id, a.split('\'').nth(5).unwrap().to_string()))
        .collect();
    line("IFCCLASSIFICATIONREFERENCE")
        .into_iter()
        .map(|(_, a)| {
            let code = a.split('\'').nth(1).unwrap().to_string();
            let cls: u32 = a
                .split('#')
                .nth(1)
                .unwrap()
                .split(',')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            (systems[&cls].clone(), code)
        })
        .collect()
}

/// Codes of the only component of `m` from the three exports: IFC, records, elements.parquet.
fn three_ways(m: &mut Model) -> (Codes, Codes, Codes) {
    let ifc = ifc_codes(&export_ifc(m).unwrap());
    let rec = pairs(&m.component_records(None).unwrap()[0].classification);
    let rows = collect(m, &Default::default()).unwrap().rows;
    let row = rows
        .iter()
        .find(|r| r.type_key.starts_with("component/"))
        .expect("component row");
    let props: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(row.props.as_deref().expect("props")).unwrap();
    let pq = props
        .iter()
        .filter_map(|(k, v)| {
            Some((
                k.strip_prefix("Classification.")?.to_string(),
                v.as_str()?.to_string(),
            ))
        })
        .collect();
    (ifc, rec, pq)
}

fn one_component(def: &str, library: bool) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let fam = if library {
        m.load_library_family(def).unwrap()
    } else {
        m.load_family(def).unwrap()
    };
    let ty = m.comp_types(fam).unwrap()[0].0;
    m.add_component(&CompSpec::at(lv, ty, 1.0, 1.0)).unwrap();
    m
}

fn pair(s: &str, c: &str) -> (String, String) {
    (s.to_string(), c.to_string())
}

#[test]
fn ifc_records_and_parquet_give_the_same_codes_for_a_type() {
    let mut m = one_component("Table", true);
    let (ifc, rec, pq) = three_ways(&mut m);
    assert!(rec.contains(&pair("DIN276", "610")), "{rec:?}");
    assert!(rec.len() >= 2, "{rec:?}");
    assert_eq!(ifc, rec);
    assert_eq!(pq, rec);
}

#[test]
fn old_single_parameter_gives_the_same_code_through_translation() {
    let old = "family Old Shelf\ncategory furniture\nhost floor\nifc IfcFurniture SHELF\n\
        param Width length type 900mm\nparam Depth length type 400mm\nparam Height length type 1800mm\n\
        param Classification text type \"DIN276: 610\"\ntype \"900\" Width=900mm\n\
        extrude Body rect(-Width / 2, -Depth / 2, Width / 2, Depth / 2) z(0, Height)\n";
    let mut m = one_component(old, false);
    let (ifc, rec, pq) = three_ways(&mut m);
    let want: Codes = [pair("DIN276", "610")].into();
    assert_eq!(rec, want);
    assert_eq!(ifc, want);
    assert_eq!(pq, want);
    // the library table's standard-form DIN276 code is the same pair
    let mut t = one_component("Table", true);
    assert!(three_ways(&mut t).0.contains(&pair("DIN276", "610")));
}
