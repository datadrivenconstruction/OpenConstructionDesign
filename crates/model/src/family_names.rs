// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Names in any language in a family definition a program sends: `{"name": "عرض الباب"}`. Items
//! get identifiers (`ddc_geom::component::name`), the text people read goes to `labels`, and every
//! formula or list that says the shown name, whole or in brackets, says the identifier.

use ddc_geom::component::name::{self, Names};
use serde_json::{Map, Value as J};

/// Lists whose items have a name of their own.
const ITEMS: [&str; 8] = ["params", "refs", "forms", "parts", "symbols", "connectors", "nests", "groups"];

/// Keys that hold a text or a word of the format, never a name or a formula.
const PLAIN: [&str; 19] = [
    "name", "material", "look", "default", "unit", "kind", "category", "host", "ifc", "note", "notes", "description",
    "family", "type", "part", "use", "rows", "system", "side",
];

/// A refusal: path into the definition, code and message.
pub(crate) type Bad = (String, &'static str, String);

/// Rewrites the definition in place; one that already uses identifiers stays as it is.
pub(crate) fn apply(o: &mut Map<String, J>) -> Vec<Bad> {
    let mut bad = vec![];
    level(o, "", &mut bad);
    bad
}

fn level(o: &mut Map<String, J>, at: &str, bad: &mut Vec<Bad>) {
    let mut names = Names::default();
    let mut labels: Vec<(String, String)> = vec![];
    // identifier, text it was made of
    let mut ids: Vec<(String, String)> = vec![];
    if let Some(m) = o.get("labels").and_then(J::as_object) {
        for (id, t) in m {
            match t.as_str().map(name::shown) {
                Some(Ok(t)) => {
                    names.add(&t, id);
                    labels.push((id.clone(), t));
                }
                Some(Err(e)) => bad.push((format!("{at}/labels/{id}"), "name", e)),
                None => bad.push((format!("{at}/labels/{id}"), "name", "a label is a text".into())),
            }
        }
    }
    for list in ITEMS {
        let Some(items) = o.get_mut(list).and_then(J::as_array_mut) else { continue };
        for (i, x) in items.iter_mut().enumerate() {
            let Some(s) = x.get("name").and_then(J::as_str).map(str::to_string) else { continue };
            let path = format!("{at}/{list}/{i}/name");
            let (id, label) = match name::new_name(&s) {
                Ok(n) => n,
                Err(e) => {
                    bad.push((path, "name", e));
                    continue;
                }
            };
            if let Some(twin) = ids.iter().find(|t| t.0 == id && t.1 != s) {
                bad.push((path, "duplicate", format!("'{s}' and '{}' are the same name {id} in formulas; change one", twin.1)));
                continue;
            }
            if let Some(t) = label.filter(|_| !labels.iter().any(|l| l.0 == id)) {
                names.add(&t, &id);
                labels.push((id.clone(), t));
            }
            if s != id {
                x["name"] = J::String(id.clone());
            }
            ids.push((id, s));
        }
    }
    let kids = |o: &Map<String, J>| -> Vec<(String, Names)> {
        let all = o.get("families").and_then(J::as_array).into_iter().flatten();
        all.filter_map(|f| Some((f.get("name")?.as_str()?.to_string(), labels_of(f)))).collect()
    };
    let inner = kids(o);
    for (k, v) in o.iter_mut() {
        match k.as_str() {
            "families" => {
                for (i, f) in v.as_array_mut().into_iter().flatten().enumerate() {
                    if let Some(f) = f.as_object_mut() {
                        level(f, &format!("{at}/families/{i}"), bad);
                    }
                }
            }
            "labels" | "tables" => {}
            "types" => {
                let each: Vec<&mut J> = match v {
                    J::Array(a) => a.iter_mut().filter_map(|t| t.get_mut("values")).collect(),
                    J::Object(m) => m.values_mut().collect(),
                    _ => vec![],
                };
                each.into_iter().for_each(|x| keys(x, &names));
            }
            "tests" => v.as_array_mut().into_iter().flatten().for_each(|t| keys(t, &names)),
            "nests" => {
                for n in v.as_array_mut().into_iter().flatten() {
                    let of = n.get("family").and_then(J::as_str).unwrap_or("");
                    let child = inner.iter().find(|c| c.0 == of).map(|c| c.1.clone()).unwrap_or_default();
                    if let Some(set) = n.get_mut("set") {
                        keys(set, &child);
                    }
                    walk(n, &names);
                }
            }
            k if PLAIN.contains(&k) => {}
            _ => walk(v, &names),
        }
    }
    if !labels.is_empty() {
        o.insert("labels".into(), J::Object(labels.into_iter().map(|(id, t)| (id, J::String(t))).collect()));
    }
}

/// Shown names of a nested definition that is not rewritten yet.
fn labels_of(f: &J) -> Names {
    let mut n = Names::default();
    for (id, t) in f.get("labels").and_then(J::as_object).into_iter().flatten() {
        n.add(t.as_str().unwrap_or(""), id);
    }
    n
}

/// Parameter names that stand as keys.
fn keys(v: &mut J, names: &Names) {
    let Some(m) = v.as_object_mut() else { return };
    if m.keys().any(|k| id_of(k, names).is_some()) {
        *m = std::mem::take(m).into_iter().map(|(k, v)| (id_of(&k, names).unwrap_or(k), v)).collect();
    }
}

/// The identifier a key stands for, when it is another text.
fn id_of(k: &str, names: &Names) -> Option<String> {
    let bare = k.trim().strip_prefix('[').and_then(|k| k.strip_suffix(']')).unwrap_or(k);
    names.id(bare).ok().filter(|id| id != k)
}

fn walk(v: &mut J, names: &Names) {
    match v {
        J::String(s) => {
            let new = names.labelled(s).map_or_else(|| names.line(s), str::to_string);
            if new != *s {
                *s = new;
            }
        }
        J::Array(a) => a.iter_mut().for_each(|x| walk(x, names)),
        J::Object(m) => {
            for (k, x) in m.iter_mut() {
                match (k.as_str(), x) {
                    // the first value is a line of text with formulas in braces
                    ("letters", J::Array(a)) => a.iter_mut().enumerate().for_each(|(i, x)| match x {
                        J::String(t) if i == 0 => *t = braces(t, names),
                        x => walk(x, names),
                    }),
                    (k, _) if PLAIN.contains(&k) => {}
                    (_, x) => walk(x, names),
                }
            }
        }
        _ => {}
    }
}

fn braces(t: &str, names: &Names) -> String {
    let (mut out, mut rest) = (String::with_capacity(t.len()), t);
    while let Some((before, inner, after)) = rest.split_once('{').and_then(|(b, r)| r.split_once('}').map(|(i, a)| (b, i, a))) {
        let id = names.labelled(inner).map_or_else(|| names.line(inner), str::to_string);
        out.push_str(&format!("{before}{{{id}}}"));
        rest = after;
    }
    out + rest
}
