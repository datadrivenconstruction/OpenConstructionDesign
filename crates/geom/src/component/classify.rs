// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one source of the classifier codes of a component type. IFC, component records and
//! `elements.parquet` all read codes through `type_codes`; none parses a classification parameter
//! itself.
//!
//! Standard form: one text type parameter `Classification.<System>` per system. Old form: one text
//! type parameter `Classification` holding «System: Code» (or a bare code, system `Classification`).
//! The old form is read as a fallback and translated: a system given in the standard form wins.

use super::{Family, Resolved};

/// Name prefix of a standard-form classification parameter.
pub const PREFIX: &str = "Classification.";
/// Name of the old single classification parameter.
pub const LEGACY_PARAM: &str = "Classification";
/// System name given to a bare code of the old form.
pub const LEGACY_SYSTEM: &str = "Classification";

/// (system, code) of an old-form value: «System: Code» or a bare code.
pub fn parse_legacy(v: &str) -> Option<(String, String)> {
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    Some(match v.split_once(':') {
        Some((sys, code)) if !sys.trim().is_empty() && !code.trim().is_empty() => {
            (sys.trim().to_string(), code.trim().to_string())
        }
        _ => (LEGACY_SYSTEM.to_string(), v.to_string()),
    })
}

/// Classification codes of a component type as (system, code), sorted by system, empty codes
/// dropped. `res` is the family resolved for the type's values.
pub fn type_codes(fam: &Family, res: &Resolved) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut legacy = None;
    for p in fam
        .params
        .iter()
        .filter(|p| !p.instance && p.kind.is_text())
    {
        let Some(txt) = res.texts.get(&p.name).map(|t| t.trim()) else {
            continue;
        };
        if p.name.eq_ignore_ascii_case(LEGACY_PARAM) {
            legacy = parse_legacy(txt);
        } else if let Some(sys) = p.name.strip_prefix(PREFIX) {
            if !sys.is_empty() && !txt.is_empty() {
                out.push((sys.to_string(), txt.to_string()));
            }
        }
    }
    if let Some((sys, code)) = legacy {
        if !out.iter().any(|(s, _)| s == &sys) {
            out.push((sys, code));
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(def: &str) -> Vec<(String, String)> {
        let f = Family::parse(def).unwrap();
        let r = f.resolve(&[], &[]).unwrap();
        type_codes(&f, &r)
    }

    const HEAD: &str = "family F\ncategory furniture\nhost floor\nifc IfcFurniture NOTDEFINED\n";

    fn fam(params: &str) -> String {
        format!("{}{params}", HEAD.replace("\n", "\n"))
    }

    fn pair(s: &str, c: &str) -> (String, String) {
        (s.to_string(), c.to_string())
    }

    #[test]
    fn standard_form_gives_one_code_per_system_sorted() {
        let d = fam("param Classification.Uniclass text type \"Pr_40\"\nparam Classification.DIN276 text type \"610\"\n");
        assert_eq!(
            codes(&d),
            vec![pair("DIN276", "610"), pair("Uniclass", "Pr_40")]
        );
    }

    #[test]
    fn old_single_parameter_is_translated() {
        let d = fam("param Classification text type \"Uniclass 2015: Pr_40_50_12\"\n");
        assert_eq!(codes(&d), vec![pair("Uniclass 2015", "Pr_40_50_12")]);
        let bare = fam("param Classification text type \"23-21 11 13\"\n");
        assert_eq!(codes(&bare), vec![pair("Classification", "23-21 11 13")]);
        assert_eq!(parse_legacy("  "), None);
        assert_eq!(parse_legacy(":x"), Some(pair("Classification", ":x")));
    }

    #[test]
    fn standard_form_wins_over_old_for_the_same_system() {
        let d = fam("param Classification text type \"DIN276: 999\"\nparam Classification.DIN276 text type \"610\"\n");
        assert_eq!(codes(&d), vec![pair("DIN276", "610")]);
        let both = fam("param Classification text type \"Other: 1\"\nparam Classification.DIN276 text type \"610\"\n");
        assert_eq!(
            codes(&both),
            vec![pair("DIN276", "610"), pair("Other", "1")]
        );
    }

    #[test]
    fn empty_and_instance_codes_are_dropped() {
        let d = fam("param Classification.DIN276 text type \"\"\nparam Classification.Uniclass text instance \"Pr_1\"\n");
        assert!(codes(&d).is_empty());
    }
}
