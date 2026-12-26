// SPDX-License-Identifier: AGPL-3.0-or-later
use std::path::Path;

/// The statement that starts on `lines[0]`, as far as a reason may follow it.
fn explained(lines: &[&str]) -> bool {
    lines.iter().take(14).any(|l| {
        ["why_off(", "why_text(", "why_hover(", "off_why::gate(", "off_why::gate_text("].iter().any(|w| l.contains(w))
    })
}

fn scan(dir: &Path, bare: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            scan(&p, bare);
            continue;
        }
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.contains("test") || name == "off_why.rs" {
            continue;
        }
        let src = std::fs::read_to_string(&p).unwrap();
        let lines: Vec<&str> = src.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            if l.starts_with("mod ") && i > 0 && lines[i - 1] == "#[cfg(test)]" && l.ends_with('{') {
                break;
            }
            if l.trim_start().starts_with("//") {
                continue;
            }
            let scope = l.contains(".add_enabled_ui(");
            let control = l.contains(".add_enabled(")
                || l.split(".enabled(").skip(1).any(|a| !a.starts_with(')') && !a.starts_with("reg"))
                    && !["ribbon.enabled(", "row.enabled(", "qat.enabled(", "mode.enabled("].iter().any(|w| l.contains(w));
            // wrappers grey without a reason, so their callers are controls too
            let call = ["primary_button(", "danger_button(", "small_btn("].iter().any(|w| l.contains(w))
                && !l.contains("fn ")
                && !l.contains(", true)");
            let wraps = l.contains("off_why::greyed(")
                && !["ai/ui/kit.rs", "ui_kit/dialog.rs", "type_catalog_view.rs", "shell.rs", "toolbar.rs", "find_replace.rs", "classify_ui.rs", "panel.rs", "opt_ctx.rs"]
                    .iter()
                    .any(|w| p.to_string_lossy().replace('\\', "/").ends_with(w));
            if wraps || (scope || control || call) && !explained(&lines[i..]) {
                bare.push(format!("{}:{}: {}", p.display(), i + 1, l.trim()));
            }
        }
    }
}

#[test]
fn every_greyed_control_says_why() {
    let mut bare = Vec::new();
    scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut bare);
    assert!(bare.is_empty(), "{} without a reason:\n{}", bare.len(), bare.join("\n"));
}

#[test]
fn a_greyed_control_tells_the_screen_reader_why() {
    use super::{gate, Why as _};
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let out = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_enabled(false, egui::Button::new("a")).why_off("pick");
            gate(ui, false, "locked", |ui| ui.button("b"));
        });
    });
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    let said: Vec<String> = update
        .nodes
        .iter()
        .flat_map(|(_, n)| [n.description(), n.label(), n.value()])
        .flatten()
        .map(str::to_owned)
        .collect();
    for key in ["off_why.pick", "off_why.locked"] {
        let why = crate::tr(key, &[]);
        assert!(why != key && said.contains(&why), "{key}: {said:?}");
    }
}

#[test]
fn no_control_says_only_that_it_is_not_available() {
    let key = "off_why.unavailable";
    assert_eq!(crate::tr(key, &[]), key, "a general line is no reason");
}
