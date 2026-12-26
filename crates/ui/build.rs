// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Embeds command/i18n fragments: `data/commands.d/*.json`, `data/i18n/<lang>/*.json`.
//! Help topics: `data/help/<lang>/*.md`. A feature adds a file; no shared list to edit.
//! Paths stay relative to the crate: checkouts of one source tree share one OUT_DIR and one build-script binary,
//! so an absolute path (or a compile-time `env!` here) would embed another checkout's files.
use std::{env, fs, path::Path};

/// The crate root of the checkout being built, read at run time (not baked into this binary).
fn manifest_dir() -> String {
    env::var("CARGO_MANIFEST_DIR").unwrap()
}

fn list(rel: &str) -> Vec<String> {
    list_ext(rel, "json")
}

/// Files `rel/*.ext` as crate-relative paths with `/` separators, sorted.
fn list_ext(rel: &str, ext: &str) -> Vec<String> {
    println!("cargo:rerun-if-changed={rel}");
    let dir = Path::new(&manifest_dir()).join(rel);
    let mut v: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == ext))
        .map(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            let r = format!("{rel}/{n}");
            println!("cargo:rerun-if-changed={r}");
            r
        })
        .collect();
    v.sort();
    v
}

/// `include_str!` of a crate-relative path, resolved against the crate being compiled.
fn include(rel: &str) -> String {
    format!("include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/\", {rel:?}))")
}

fn arr(name: &str, files: &[String]) -> String {
    let items: String = files
        .iter()
        .map(|f| {
            let n = f.rsplit('/').next().unwrap_or(f);
            format!("    ({n:?}, {}),\n", include(f))
        })
        .collect();
    format!("pub const {name}: &[(&str, &str)] = &[\n{items}];\n")
}

/// The generated icon set `icons_v4/<direction>/<master>/<name>.svg` keyed
/// `direction/master/name` (tools/icons/gen.py writes it).
fn icons_v4(root: &str) -> String {
    let mut items: Vec<(String, String)> = Vec::new();
    for dir in ["outline", "duotone", "filled"] {
        for px in ["16", "20", "24"] {
            let rel = format!("{root}/{dir}/{px}");
            for f in list_ext(&rel, "svg") {
                let stem = Path::new(&f).file_stem().unwrap().to_string_lossy().into_owned();
                items.push((format!("{dir}/{px}/{stem}"), f));
            }
        }
    }
    let body: String = items
        .iter()
        .map(|(k, f)| format!("    ({k:?}, {}),\n", include(f)))
        .collect();
    format!("pub const ICONS_V4: &[(&str, &str)] = &[\n{body}];\n")
}

/// The ribbon set `assets/icons3/<master>/<name>.svg` keyed `master/name`
/// (tools/icons/ribbon.py writes it).
fn icons_ribbon(root: &str) -> String {
    let mut body = String::new();
    for px in ["16", "20", "24"] {
        for f in list_ext(&format!("{root}/{px}"), "svg") {
            let stem = Path::new(&f).file_stem().unwrap().to_string_lossy().into_owned();
            body += &format!("    ({:?}, {}),\n", format!("{px}/{stem}"), include(&f));
        }
    }
    format!("pub const ICONS_RIBBON: &[(&str, &str)] = &[\n{body}];\n")
}

/// The style pack `assets/icons_pick/<style>/<master>/<name>.svg` keyed `style/master/name`
/// (tools/icons/styles.py writes it).
fn icons_pick(root: &str) -> String {
    let mut body = String::new();
    for style in ["hierarchical", "color", "monoline", "isometric"] {
        for px in ["16", "20", "24"] {
            for f in list_ext(&format!("{root}/{style}/{px}"), "svg") {
                let stem = Path::new(&f).file_stem().unwrap().to_string_lossy().into_owned();
                body += &format!("    ({:?}, {}),\n", format!("{style}/{px}/{stem}"), include(&f));
            }
        }
    }
    format!("pub const ICONS_PICK: &[(&str, &str)] = &[\n{body}];\n")
}

/// The toolbar styles `assets/icons_r/<style>/<master>/<name>.svg` keyed `style/master/name`
/// (tools/icons/import_r.py writes it): lines, lines_active, solid_light, solid_dark.
fn icons_r(root: &str) -> String {
    let mut body = String::new();
    for style in ["lines", "lines_active", "solid_light", "solid_dark"] {
        let masters: &[&str] = if style.starts_with("solid") { &["16", "20", "24", "32"] } else { &["16", "20", "24", "32"] };
        // the web bundle has a size budget: its Solid 20 px is drawn from the 24 master
        let web = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "wasm32");
        let skip = |px: &&str| !(web && style.starts_with("solid") && *px == "20");
        for px in masters.iter().copied().filter(skip) {
            // a Lines 32 master is optional: its folder exists once the set draws it
            if !Path::new(&manifest_dir()).join(format!("{root}/{style}/{px}")).is_dir() {
                continue;
            }
            for f in list_ext(&format!("{root}/{style}/{px}"), "svg") {
                let stem = Path::new(&f).file_stem().unwrap().to_string_lossy().into_owned();
                body += &format!("    ({:?}, {}),
", format!("{style}/{px}/{stem}"), include(&f));
            }
        }
    }
    // `app name=icon name` lines of the manifest "aliases" (tools/icons/import_r.py)
    println!("cargo:rerun-if-changed={root}/aliases.txt");
    format!("pub const ICONS_R: &[(&str, &str)] = &[
{body}];
pub const ICONS_R_ALIASES: &str = {};
", include(&format!("{root}/aliases.txt")))
}

/// `I18N_ALL`:`(locale code, fragments)` for every folder `data/i18n/<code>/`, sorted by code.
fn i18n_all(root: &str) -> String {
    println!("cargo:rerun-if-changed={root}");
    let dir = Path::new(&manifest_dir()).join(root);
    let mut codes: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    codes.sort();
    // feature external-assets (browser build): only en is compiled in, the rest arrive as
    // bundle files (src/assets.rs)
    let external = env::var_os("CARGO_FEATURE_EXTERNAL_ASSETS").is_some();
    let mut s = String::from("pub const I18N_ALL: &[(&str, &[(&str, &str)])] = &[\n");
    for c in codes {
        if external && c != "en" {
            s += &format!("    ({c:?}, &[]),\n");
            continue;
        }
        let files = list(&format!("{root}/{c}"));
        let items: String = files
            .iter()
            .map(|f| {
                let n = f.rsplit('/').next().unwrap_or(f);
                format!("({n:?}, {}), ", include(f))
            })
            .collect();
        s += &format!("    ({c:?}, &[{items}]),\n");
    }
    s + "];\n"
}

/// `HELP_ALL`: `(locale code, topic files)` for every folder `data/help/<code>/`, sorted by code.
fn help_all(root: &str) -> String {
    println!("cargo:rerun-if-changed={root}");
    let dir = Path::new(&manifest_dir()).join(root);
    let mut codes: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    codes.sort();
    let mut s = String::from("pub const HELP_ALL: &[(&str, &[(&str, &str)])] = &[
");
    // as in `i18n_all`: the browser build fetches the translations
    let external = env::var_os("CARGO_FEATURE_EXTERNAL_ASSETS").is_some();
    for c in codes {
        if external && c != "en" {
            s += &format!("    ({c:?}, &[]),\n");
            continue;
        }
        let items: String = list_ext(&format!("{root}/{c}"), "md")
            .iter()
            .map(|f| format!("({:?}, {}), ", f.rsplit('/').next().unwrap_or(f), include(f)))
            .collect();
        s += &format!("    ({c:?}, &[{items}]),
");
    }
    s + "];
"
}

/// `KEY_LAYOUTS`: `(locale code, letters by QWERTY key position)` for every
/// `data/lang/<code>/layout_keys.txt`, sorted by code.
fn key_layouts(root: &str) -> String {
    println!("cargo:rerun-if-changed={root}");
    let dir = Path::new(&manifest_dir()).join(root);
    let mut codes: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("layout_keys.txt").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    codes.sort();
    let mut s = String::from("pub const KEY_LAYOUTS: &[(&str, &str)] = &[
");
    for c in codes {
        let f = format!("{root}/{c}/layout_keys.txt");
        println!("cargo:rerun-if-changed={f}");
        s += &format!("    ({c:?}, {}),
", include(&f));
    }
    s + "];
"
}

fn main() {
    let mut s = arr("COMMAND_FRAGMENTS", &list("data/commands.d"));
    s += &arr("I18N_EN_FRAGMENTS", &list("data/i18n/en"));
    s += &i18n_all("data/i18n");
    s += &help_all("data/help");
    s += &key_layouts("data/lang");
    s += &icons_v4("../../docs/design/icons_v4");
    s += &icons_ribbon("../../assets/icons3");
    s += &icons_pick("../../assets/icons_pick");
    s += &icons_r("../../assets/icons_r");
    println!("cargo:rerun-if-changed=data/icon_style.json");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("fragments.rs");
    fs::write(out, s).unwrap();
}
