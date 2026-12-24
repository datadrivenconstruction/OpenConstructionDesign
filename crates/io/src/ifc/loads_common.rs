// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the load export and import share: the property sets that carry the rows, and the
//! rewriting of element ids inside load target keys to GlobalIds and back.

use serde_json::Value as J;

/// Property set of a load case (`Case`, `Load:<n>`) and of a combination (`Combo`).
pub(crate) const CASE_SET: &str = "DDC_LoadCase";
pub(crate) const COMBO_SET: &str = "DDC_LoadCombo";
/// ObjectType of the actions written as a view of the rows; the rows are the truth.
pub(crate) const VIEW: &str = "DDC_Load";
/// `calc_settings` key prefix of the GlobalId -> row map of one import source.
pub(crate) const MAP_KEY: &str = "DDC_Ifc.Loads.";

pub(crate) const ACTIONS: [&str; 6] = [
    "IFCSTRUCTURALPOINTACTION",
    "IFCSTRUCTURALCURVEACTION",
    "IFCSTRUCTURALLINEARACTION",
    "IFCSTRUCTURALSURFACEACTION",
    "IFCSTRUCTURALPLANARACTION",
    "IFCSTRUCTURALPOINTREACTION",
];

/// Key kind of a target and the `ext_ref` kind of the element it names.
pub(crate) const KINDS: [(&str, &str); 5] =
    [("column", "col"), ("beam", "beam"), ("brace", "brace"), ("wall", "wall"), ("slab", "slab")];

/// A load target with every `<kind>:<x>` pair of its keys rewritten by `f`; `filter:`
/// queries stay as they are.
pub(crate) fn map_target(target: &str, f: &mut dyn FnMut(&str, &str) -> Option<String>) -> String {
    if target.starts_with("filter:") {
        return target.to_string();
    }
    let mut key = |k: &str| -> String {
        // GlobalIds hold no ':', so a rewritten key splits the same way
        let mut p: Vec<String> = k.split(':').map(str::to_string).collect();
        let mut i = 0;
        while i + 1 < p.len() {
            if KINDS.iter().any(|x| x.0 == p[i]) {
                let (id, tail) = p[i + 1].split_at(p[i + 1].find(['@', '~']).unwrap_or(p[i + 1].len()));
                if let Some(new) = f(&p[i], id) {
                    p[i + 1] = format!("{new}{tail}");
                }
            }
            i += 1;
        }
        p.join(":")
    };
    match serde_json::from_str::<J>(target) {
        Ok(J::Array(a)) => J::Array(a.iter().map(|k| k.as_str().map_or(k.clone(), |k| J::String(key(k)))).collect()).to_string(),
        _ => key(target),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_in_every_key_of_a_target_are_rewritten() {
        let mut up = |_: &str, id: &str| Some(format!("{{{id}}}"));
        assert_eq!(map_target("m:beam:3", &mut up), "m:beam:{3}");
        assert_eq!(map_target("n:p:wall:4:v1", &mut up), "n:p:wall:{4}:v1");
        assert_eq!(map_target(r#"["m:column:2","n:node:7"]"#, &mut up), r#"["m:column:{2}","n:node:7"]"#);
        assert_eq!(map_target("filter:beam:1", &mut up), "filter:beam:1");
    }
}
