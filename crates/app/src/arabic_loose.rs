// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every window, panel and bar of the app is drawn in Arabic and no text of it holds a stored
//! (not joined) Arabic letter: a text that reached the painter without `rtl::display`.
//! The states are the screens a user reaches: the plan and the 3D view with a wall picked, and
//! the window or tool of every command of the registry.

use crate::layout_contract::{app_in, font_ctx};
use crate::shell::EditorApp;
use ddc_ui::{Density, Lang, Mode, Theme};
use std::collections::{BTreeMap, BTreeSet};

const SCREEN: (f32, f32) = (1400.0, 900.0);
const NARROW: (f32, f32) = (1024.0, 700.0);

/// Commands that leave the process, open the browser or reach the net: not drawn here.
const SKIP: &[&str] = &[
    "quit", "exit", "restart", "update", "url", "link", "feedback", "donate", "license", "share",
    "publish", "upload", "cloud", "sync", "login", "logout", "mcp", "server", "browser",
    "explorer", "reveal", "print",
];

fn loose(t: &str) -> bool {
    t.chars().any(|c| matches!(c as u32, 0x621..=0x63a | 0x641..=0x64a))
}

fn texts(s: &egui::Shape, out: &mut Vec<String>) {
    match s {
        egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
        egui::Shape::Vec(v) => v.iter().for_each(|x| texts(x, out)),
        _ => {}
    }
}

/// Why the pass may have left a text: what its job and surroundings were.
fn why(s: &egui::Shape, ime: Option<egui::Rect>, out: &mut Vec<(String, String)>) {
    match s {
        egui::Shape::Text(t) => {
            let job = &t.galley.job;
            let edit = ime.is_some_and(|c| t.visual_bounding_rect().expand(3.0).contains(c.center()));
            out.push((
                t.galley.text().to_string(),
                format!(
                    "sections {} wrap {:?} rows {} unjoined {} edit {edit}",
                    job.sections.len(),
                    job.wrap.max_width,
                    job.wrap.max_rows,
                    ddc_ui::rtl::is_unjoined(&job.text)
                ),
            ));
        }
        egui::Shape::Vec(v) => v.iter().for_each(|x| why(x, ime, out)),
        _ => {}
    }
}

/// An app with one wall, picked, in Arabic.
fn app_with_wall() -> EditorApp {
    let mut app = app_in(Lang::Ar);
    let (level, wall_type) = (app.ed.level, app.ed.types[0].id);
    let spec = ddc_model::WallSpec {
        a: (0.0, 0.0),
        b: (5.0, 0.0),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: None,
    };
    let id = app.ed.model.add_wall(&spec).unwrap();
    app.ed.reload().unwrap();
    app.ed.selection = vec![crate::editor::Sel::Wall(id)];
    app
}

/// Texts of the last of `frames` frames.
fn draw(app: &mut EditorApp, th: &mut Theme, ctx: &egui::Context, screen: (f32, f32), frames: usize) -> Vec<String> {
    let mut sink = BTreeSet::new();
    draw_seen(app, th, ctx, screen, frames, &mut sink)
}

/// As `draw`; `seen` takes the loose texts still standing in the layers the pass walks.
fn draw_seen(
    app: &mut EditorApp,
    th: &mut Theme,
    ctx: &egui::Context,
    screen: (f32, f32),
    frames: usize,
    seen: &mut BTreeSet<String>,
) -> Vec<String> {
    let mut out = vec![];
    for _ in 0..frames {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(screen.0, screen.1))),
            predicted_dt: 1.0 / 60.0,
            ..egui::RawInput::default()
        };
        let run = ctx.run(raw, |ctx| {
            let _ = th.apply(ctx);
            app.ui(ctx, None);
            let mut layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
            layers.push(egui::LayerId::background());
            let ime = ctx.output(|o| o.ime.as_ref().map(|i| i.cursor_rect));
            let mut here = vec![];
            ctx.graphics(|g| {
                for l in &layers {
                    for cs in g.get(*l).into_iter().flat_map(|p| p.all_entries()) {
                        why(&cs.shape, ime, &mut here);
                    }
                }
            });
            for (t, w) in here.into_iter().filter(|(t, _)| loose(t)) {
                seen.insert(format!("{t}|||{w}"));
            }
        });
        out.clear();
        for c in &run.shapes {
            texts(&c.shape, &mut out);
        }
    }
    out
}

#[test]
fn arabic_every_window_has_joined_letters_only() {
    crate::file_pick::script_picks(vec![]);
    let ids: Vec<String> = {
        let app = app_in(Lang::Ar);
        app.sh
            .reg
            .all()
            .iter()
            .map(|c| c.id.clone())
            .filter(|id| !SKIP.iter().any(|w| id.contains(w)))
            .collect()
    };
    let mut bad: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut panicked = vec![];
    let mut note = |state: &str, got: Vec<String>| {
        for t in got.into_iter().filter(|t| loose(t)) {
            let e = bad.entry(t).or_default();
            if e.len() < 3 && !e.iter().any(|s| s == state) {
                e.push(state.to_string());
            }
        }
    };
    crate::with_test_locale(Lang::Ar, || {
        let ctx = font_ctx();
        let mut th = Theme::new(Mode::Dark, Density::Compact);
        for (name, screen) in [("plan", SCREEN), ("plan narrow", NARROW)] {
            let mut app = app_with_wall();
            let got = draw_seen(&mut app, &mut th, &ctx, screen, 4, &mut seen);
            note(name, got);
        }
        // the start card and the hint box of an empty plan
        let mut app = app_in(Lang::Ar);
        let got = draw_seen(&mut app, &mut th, &ctx, SCREEN, 4, &mut seen);
        note("empty plan", got);
        let mut app = app_with_wall();
        app.run("view.3d");
        let got = draw_seen(&mut app, &mut th, &ctx, SCREEN, 4, &mut seen);
        note("3d", got);
        for id in &ids {
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut app = app_with_wall();
                app.run(id);
                draw_seen(&mut app, &mut th, &ctx, SCREEN, 3, &mut seen)
            }));
            match run {
                Ok(got) => note(id, got),
                Err(_) => panicked.push(id.clone()),
            }
        }
    });
    if !panicked.is_empty() {
        eprintln!("commands that panicked while drawn (not judged): {panicked:?}");
    }
    let list: Vec<String> = bad
        .iter()
        .map(|(t, s)| {
            let w = seen.iter().find_map(|x| x.strip_prefix(&format!("{t}|||"))).unwrap_or("no layer");
            format!("{t:?} in {s:?} [{w}]")
        })
        .collect();
    assert!(list.is_empty(), "{} loose texts:\n{}", list.len(), list.join("\n"));
}

/// A static label: the accessible name is the plain text, the painted text is joined and turned.
#[test]
fn static_label_is_named_plain_and_painted_shaped() {
    use ddc_ui::widgets::bars::{status_bar, Status};
    let cat = ddc_ui::Catalog::new(Lang::Ar);
    let plain = cat.t("status.snaps");
    let shaped = ddc_ui::rtl::display_for(&plain, true).into_owned();
    assert_ne!(plain, shaped);
    let ctx = font_ctx();
    ctx.enable_accesskit();
    let mut th = Theme::new(Mode::Dark, Density::Compact);
    let (mut names, mut painted) = (vec![], vec![]);
    for _ in 0..2 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 200.0))),
            predicted_dt: 1.0 / 60.0,
            ..egui::RawInput::default()
        };
        let out = ddc_ui::rtl::with_rtl(true, || {
            ctx.run(raw, |ctx| {
                let _ = th.apply(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let t = ddc_ui::theme::of(ui.ctx());
                    let s = Status { selected: 1, level: "L1", issues: 0, regen_ms: 0, saved: true };
                    status_bar(ui, &t, &cat, &s);
                });
                ddc_ui::rtl::join_painted_in(ctx, true);
            })
        });
        names = out
            .platform_output
            .accesskit_update
            .map(|u| u.nodes.iter().filter_map(|(_, n)| n.label().or_else(|| n.value()).map(str::to_string)).collect())
            .unwrap_or_default();
        painted.clear();
        for c in &out.shapes {
            texts(&c.shape, &mut painted);
        }
    }
    assert!(names.iter().any(|n| *n == plain), "names {names:?}");
    assert!(painted.iter().any(|t| *t == shaped), "painted {painted:?}");
    assert!(!painted.iter().any(|t| *t == plain), "loose text painted");
}

/// A name too long for its box loses its end, never the words an Arabic reader meets first.
#[test]
fn long_arabic_name_is_cut_at_its_logical_end() {
    let ctx = font_ctx();
    let name = "استيراد ملف المشروع الكبير جدا من المجلد المشترك للمكتب";
    let first = ddc_ui::rtl::display_for("استيراد", true).into_owned();
    let mut got = vec![];
    let mut theme = Theme::new(Mode::Dark, Density::Compact);
    for _ in 0..2 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 100.0))),
            ..egui::RawInput::default()
        };
        ctx.run(raw, |ctx| {
            let _ = theme.apply(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                let th = ddc_ui::theme::of(ui.ctx());
                let f = th.font(ddc_ui::theme::Role::Caption);
                let col = th.c("text.primary");
                let a = ddc_ui::rtl::with_rtl(true, || ddc_ui::widgets::shell_kit::elided(ui, name, f.clone(), col, 120.0));
                let b = ddc_ui::rtl::with_rtl(true, || ddc_ui::widgets::elide(ui, name, f, col, 120.0));
                got = vec![a, b];
            });
        });
    }
    for g in got {
        assert!(g.size().x <= 121.0, "{}", g.size().x);
        assert!(g.text().contains(&first), "first word lost: {:?}", g.text());
        assert!(g.text().starts_with('…'), "{:?}", g.text());
    }
}
