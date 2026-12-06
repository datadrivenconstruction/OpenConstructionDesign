// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every `{name}` or `{0}` slot of an English text is filled where the code looks the text up.
//! Literal keys: the slots must be among the names of a literal argument list, or be replaced
//! right after the call (`.replace("{n}", ..)`), or the call sits inside `fill(..)` (numbered
//! slots). Calls with a computed argument list are not judged. Check findings carry their key in
//! `msg_key`: in a file that handles `Finding`s, only `finding_text` may turn one into text,
//! because it is the one place that fills named and numbered slots both.
//! All offenders are collected and reported in one failure.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Lookup calls whose first argument is the key.
const FIRST_ARG: &[&str] = &["tr", "tr_str", "t", "tf"];
/// Lookup calls whose second argument is the key (the first is a language or a flag).
const SECOND_ARG: &[&str] = &["tr_in", "t_in", "tr_lang", "tl"];
/// The one function allowed to render a check finding's `msg_key`.
const FINDING_TEXT: &str = "fn finding_text(";

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let p = e.expect("dir entry").path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        if p.is_dir() {
            if !matches!(name.as_str(), "target" | "tests" | "examples" | "benches") {
                walk(&p, out);
            }
        } else if name.ends_with(".rs") && !name.contains("tests") {
            out.push(p);
        }
    }
}

/// English texts by key: base files and the fragments of the `en` folder.
fn english() -> BTreeMap<String, String> {
    let dir = crate_dir().join("data").join("i18n");
    let mut files: Vec<PathBuf> = ["ui.en.json", "commands.en.json"].iter().map(|n| dir.join(n)).filter(|p| p.exists()).collect();
    let mut frag: Vec<PathBuf> = std::fs::read_dir(dir.join("en"))
        .expect("i18n/en")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    frag.sort();
    files.extend(frag);
    let mut out = BTreeMap::new();
    for f in files {
        let m: BTreeMap<String, serde_json::Value> =
            serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        for (k, v) in m {
            if let serde_json::Value::String(s) = v {
                out.insert(k, s);
            }
        }
    }
    out
}

/// `{name}` and `{0}` slots of a text.
fn slots(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i + 1..].find('}') else { break };
        let inner = &rest[i + 1..i + 1 + j];
        let ok = !inner.is_empty()
            && (inner.bytes().all(|b| b.is_ascii_digit())
                || (inner.as_bytes()[0].is_ascii_alphabetic() || inner.as_bytes()[0] == b'_')
                    && inner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
        if ok {
            out.insert(inner.to_string());
        }
        rest = &rest[i + 1..];
    }
    out
}

/// Top-level arguments of the call whose `(` ends just before `start`, and the index of its `)`.
fn call_args(s: &str, start: usize) -> (Vec<&str>, usize) {
    let b = s.as_bytes();
    let (mut depth, mut cur, mut j, mut in_str) = (0i32, start, start, false);
    let mut out = Vec::new();
    while j < b.len() {
        let c = b[j];
        if in_str {
            if c == b'\\' {
                j += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
        } else {
            match c {
                b'"' => in_str = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    if depth == 0 {
                        out.push(s[cur..j].trim());
                        return (out, j);
                    }
                    depth -= 1;
                }
                b',' if depth == 0 => {
                    out.push(s[cur..j].trim());
                    cur = j + 1;
                }
                _ => {}
            }
        }
        j += 1;
    }
    (out, j)
}

/// The text of a plain string literal `"..."` (no escapes needed for keys).
fn literal(a: &str) -> Option<&str> {
    let a = a.strip_prefix('&').unwrap_or(a).trim();
    let inner = a.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.contains('"') && !inner.contains('\\')).then_some(inner)
}

/// Names given by a literal list `&[("a", ..), ("b", ..)]`; `None` for a computed list.
fn given_names(a: &str) -> Option<BTreeSet<String>> {
    let t = a.trim().trim_start_matches('&').trim();
    if !t.starts_with('[') {
        return None;
    }
    let inner = t[1..t.len().saturating_sub(1)].trim();
    let mut out = BTreeSet::new();
    let mut rest = inner;
    while let Some(i) = rest.find('(') {
        let after = rest[i + 1..].trim_start();
        let Some(name) = after.strip_prefix('"').and_then(|r| r.split_once('"')).map(|(n, _)| n) else {
            return if inner.is_empty() { Some(out) } else { None };
        };
        out.insert(name.to_string());
        rest = &rest[i + 1..];
    }
    (inner.is_empty() || !out.is_empty()).then_some(out)
}

/// Slots replaced by `.replace("{x}", ..)` links right after the call.
fn replaced_after(s: &str, mut at: usize) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    loop {
        let t = s[at..].trim_start();
        let Some(r) = t.strip_prefix(".replace(") else { break };
        let open = s.len() - r.len();
        let (args, end) = call_args(s, open);
        if let Some(lit) = args.first().and_then(|a| literal(a)) {
            out.extend(slots(lit));
        }
        at = end + 1;
    }
    out
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Offenders in one source text.
fn offenders(path: &str, src: &str, en: &BTreeMap<String, String>) -> Vec<String> {
    let src = src.split("#[cfg(test)]").next().unwrap_or(src);
    let finding_file = src.contains("Finding") && !src.contains("Refusal");
    let mut out = Vec::new();
    let b = src.as_bytes();
    let line = |i: usize| src[..i].matches('\n').count() + 1;
    for (i, _) in src.match_indices('(') {
        let mut s = i;
        while s > 0 && is_ident(b[s - 1]) {
            s -= 1;
        }
        let name = &src[s..i];
        let key_at = if FIRST_ARG.contains(&name) {
            0
        } else if SECOND_ARG.contains(&name) {
            1
        } else {
            continue;
        };
        if s > 0 && (b[s - 1] == b':' && !src[..s].ends_with("::") || b[s - 1] == b'\'') {
            continue;
        }
        if src[..s].trim_end().ends_with("fn") {
            continue;
        }
        let (args, end) = call_args(src, i + 1);
        let Some(key_arg) = args.get(key_at) else { continue };
        if key_arg.ends_with(".msg_key") && finding_file {
            let owner = src[..i].rfind("fn ").map(|f| &src[f..]).unwrap_or("");
            if !owner.starts_with(&FINDING_TEXT[..]) {
                out.push(format!("{path}:{}: a finding's msg_key is turned into text outside finding_text", line(i)));
            }
            continue;
        }
        let Some(key) = literal(key_arg) else { continue };
        let Some(text) = en.get(key) else { continue };
        let need = slots(text);
        if need.is_empty() {
            continue;
        }
        let mut given = match args.get(key_at + 1) {
            None => BTreeSet::new(),
            Some(a) => match given_names(a) {
                Some(g) => g,
                None => continue,
            },
        };
        given.extend(replaced_after(src, end + 1));
        let before = src[..s].trim_end_matches(|c: char| is_ident(c as u8) || c == '.' || c == '&' || c.is_whitespace());
        if before.ends_with("fill(") {
            given.extend(need.iter().filter(|n| n.bytes().all(|c| c.is_ascii_digit())).cloned());
        }
        let missing: Vec<_> = need.difference(&given).cloned().collect();
        if !missing.is_empty() {
            out.push(format!("{path}:{}: {key} leaves {missing:?} unfilled: {text:?}", line(i)));
        }
    }
    out
}

#[test]
fn every_slot_of_a_looked_up_text_is_filled() {
    let en = english();
    let mut files = Vec::new();
    walk(&crate_dir().join(".."), &mut files);
    files.sort();
    let root = crate_dir().join("..");
    let mut all = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(&root).unwrap_or(f).display().to_string().replace('\\', "/");
        all.extend(offenders(&rel, &std::fs::read_to_string(f).unwrap(), &en));
    }
    assert!(all.is_empty(), "{} lookups leave slots unfilled:\n{}", all.len(), all.join("\n"));
}

#[test]
fn scan_sees_planted_offenders_and_passes_filled_ones() {
    let en: BTreeMap<String, String> = [
        ("x.two".to_string(), "{0} clashes with {1}".to_string()),
        ("x.named".to_string(), "Deleted: {n}".to_string()),
    ]
    .into();
    let bad = r#"
        fn a(cat: &C) { cat.tf("x.named", &[("what", "3")]); }
        fn b(cat: &C) { cat.t("x.two"); }
        fn c(cat: &C, f: &Finding) { cat.tf(f.msg_key, &[]); }
    "#;
    let found = offenders("bad.rs", bad, &en);
    assert_eq!(found.len(), 3, "{found:#?}");
    let good = r#"
        fn a(cat: &C) { cat.tf("x.named", &[("n", "3")]); }
        fn b(cat: &C) { fill(&cat.t("x.two"), &v); }
        fn c(cat: &C) { cat.t("x.named").replace("{n}", "3"); }
        fn d(cat: &C, args: &[(&str, &str)]) { cat.tf("x.named", args); }
        fn finding_text(cat: &C, f: &Finding) -> String { cat.tf(f.msg_key, &[]) }
    "#;
    assert_eq!(offenders("good.rs", good, &en), Vec::<String>::new());
}
