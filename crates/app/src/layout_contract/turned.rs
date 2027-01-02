// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Read right to left, every window of the contract keeps its columns apart and inside itself.

use super::*;

const AR: Lang = Lang::Ar;

pub(super) type Window = (&'static str, fn());

/// Overlap of two texts beside or under each other that the eye takes for one line on another.
const TOUCH: f32 = 3.0;
/// Longest word a column has to hold; a path or an id is longer and may break anywhere.
const WORD: usize = 24;

/// What goes wrong when a window mirrors its rows but not its columns: texts or controls on top
/// of each other, content past the window's sides, a column narrower than a word.
fn faults(p: &Probe) -> Vec<String> {
    let Some(win) = p.inner else { return vec![] };
    // the program behind the window is not part of it
    let own = |l: Option<egui::LayerId>| p.own.is_none() || l.is_none_or(|l| Some(l.id) == p.own);
    let mut bad = vec![];
    for (c, layer) in p.controls.iter().zip(&p.ctl_layer) {
        let r = c.rect;
        let name = format!("{:?} {:?} {r:?}", c.role, c.label);
        if own(*layer) && (r.left() < win.left() - EPS || r.right() > win.right() + EPS) {
            bad.push(format!("{name} leaves the window sideways {win:?}"));
        }
        if own(*layer) && p.screen.is_some_and(|s| r.left() < s.left() - EPS || r.right() > s.right() + EPS) {
            bad.push(format!("{name} leaves the screen"));
        }
    }
    let drawn = |r: egui::Rect| p.canvas.iter().any(|c| c.expand(1.0).contains(r.center()));
    // a long text in a field scrolls with the caret
    let typed = |l: &Line| {
        let field = |c: &&Control| matches!(c.role, accesskit::Role::TextInput | accesskit::Role::MultilineTextInput);
        p.controls.iter().filter(field).any(|c| c.rect.expand(TOUCH).contains_rect(l.view.intersect(l.rect)))
    };
    // sideways scrolling and drawings cut their text on purpose; the contract knows them
    let cut: Vec<String> = row_faults(p, true).into_iter().filter(|v| v.contains("is cut sideways")).collect();
    for l in p.lines.iter().filter(|l| own(l.top) && !typed(l)) {
        // the same words may stand twice, whole in one place and scrolled in a field in another
        let past = l.rect.left() < l.view.left() - 1.0 || l.rect.right() > l.view.right() + 1.0;
        if past && cut.contains(&format!("text {:?} is cut sideways by its clip", l.text)) {
            bad.push(format!("text {:?} {:?} is cut sideways by {:?}", l.text, l.rect, l.view));
        }
    }
    let seen: Vec<(&Line, egui::Rect)> = (p.lines.iter())
        .filter(|l| !l.hidden && own(l.top) && !drawn(l.rect))
        .flat_map(|l| l.ink.iter().map(move |r| (l, r.intersect(l.view))))
        .filter(|(_, r)| r.is_positive() && win.expand(TOUCH).contains(r.center()))
        .collect();
    for (i, (a, ra)) in seen.iter().enumerate() {
        let words = a.text.split_whitespace();
        let longest = words.clone().map(|w| w.chars().count()).max().unwrap_or(0);
        let first = i == 0 || !std::ptr::eq(seen[i - 1].0, *a);
        if first && a.rows > words.count().max(1) && longest <= WORD {
            bad.push(format!("the column of {:?} is narrower than a word: {} rows, {:?}", a.text, a.rows, a.rect));
        }
        for (b, rb) in &seen[i + 1..] {
            let both = ra.intersect(*rb);
            let deep = both.height() > 0.4 * ra.height().min(rb.height());
            let twice = std::ptr::eq(*a, *b) || a.text == b.text && (a.rect.min - b.rect.min).length() < 2.0;
            if a.top == b.top && !twice && both.width() > TOUCH && both.height() > TOUCH && deep {
                bad.push(format!("text {:?} {ra:?} lies on {:?} {rb:?}", a.text, b.text));
            }
        }
    }
    let shown: Vec<(&Control, egui::Rect)> = (p.controls.iter().enumerate())
        .filter(|(i, c)| own(p.ctl_layer.get(*i).copied().flatten()) && !c.clipped_out && !p.covered.get(*i).is_some_and(|c| *c))
        .filter_map(|(_, c)| {
            let mut v = shown_part(p, c.rect)?;
            // scrolled under the footer of the window: the footer hides it, as a clip would
            if let Some(top) = p.under.get(&c.id) {
                v.max.y = v.max.y.min(*top);
            }
            v.is_positive().then_some((c, v))
        })
        .filter(|(_, v)| win.expand(TOUCH).contains(v.center()))
        .collect();
    for (i, (a, ra)) in shown.iter().enumerate() {
        for (b, rb) in &shown[i + 1..] {
            let both = ra.intersect(*rb);
            // a cross in a field, a button on a card: one holds the other
            let held = ra.expand(TOUCH).contains_rect(*rb) || rb.expand(TOUCH).contains_rect(*ra);
            if !held && both.width() > TOUCH && both.height() > TOUCH {
                bad.push(format!("{:?} {:?} {ra:?} lies on {:?} {:?} {rb:?}", a.role, a.label, b.role, b.label));
            }
        }
    }
    bad
}

/// Arabic is drawn with its letters joined and in the order of the eye; the checks ask for the
/// text as it was written. Adds that wording beside every drawn text it belongs to.
pub(super) fn name_shaped(p: &mut Probe) {
    // only in the run over all windows: other checks ask what is drawn, letter by letter
    if !crate::flag_lang(false).is_rtl() || TURNED.with(|t| t.borrow().is_none()) {
        return;
    }
    let texts: Vec<String> = p.text.iter().filter_map(|t| ddc_ui::rtl::written(t)).collect();
    p.text.extend(texts);
    let spans: Vec<_> = p.spans.iter().filter_map(|(t, r)| Some((ddc_ui::rtl::written(t)?, *r))).collect();
    p.spans.extend(spans);
}

/// Windows whose own check may stop before its end in Arabic, each with the reason. What was
/// drawn until then is checked all the same.
const PARTLY: &[(&str, &str)] = &[];

/// Opens the windows of `list` in Arabic, each on a thread of its own. A window whose own check
/// stops is only partly seen: that is a fault too, unless `PARTLY` names it.
fn check(list: &[Window]) {
    let mut bad = vec![];
    for (name, open) in list {
        let open = *open;
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Turned::default()));
        let into = seen.clone();
        let work = move || {
            TURNED.with(|t| *t.borrow_mut() = Some(into));
            ddc_ui::rtl::keep_written();
            crate::with_test_locale(AR, open);
        };
        let ended = std::thread::scope(|s| {
            crate::jobs::spawn_scoped_sized(s, "turned-window", 16 << 20, work).expect("a thread").join()
        });
        let seen = seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(e) = ended {
            let why = e.downcast_ref::<String>().cloned().unwrap_or_default();
            let why_short = why.chars().take(200).collect::<String>();
            let line = format!("only partly checked, stopped after {} frames: {why_short}", seen.windows);
            match PARTLY.iter().find(|(n, _)| n == name) {
                Some((_, reason)) => eprintln!("TURNED {name}: {line} (allowed: {reason})"),
                None => bad.push(format!("{name}: {line}")),
            }
            seen.last.iter().filter(|(name, _)| why.contains(name)).for_each(|(_, at)| eprintln!("TURNED   {at}"));
        } else if PARTLY.iter().any(|(n, _)| n == name) {
            bad.push(format!("{name}: checked to its end, take it off PARTLY"));
        }
        if seen.windows == 0 {
            bad.push(format!("{name}: no window was drawn"));
        }
        bad.extend(seen.faults.iter().map(|f| format!("{name}: {f}")));
    }
    for b in &bad {
        eprintln!("TURNED {b}");
    }
    assert!(bad.is_empty(), "{} faults, first {:?}", bad.len(), &bad[..bad.len().min(12)]);
}

/// Windows the frame drew and what was wrong in them.
#[derive(Default)]
pub(super) struct Turned {
    windows: usize,
    faults: Vec<String>,
    /// Controls of the last window by name, to tell where a check stopped.
    last: Vec<(String, String)>,
}

thread_local! {
    static TURNED: std::cell::RefCell<Option<std::sync::Arc<std::sync::Mutex<Turned>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Takes a measured window into the run above; false when none is on.
pub(super) fn note(tag: &str, p: &Probe) -> bool {
    TURNED.with(|t| {
        let t = t.borrow();
        let Some(into) = t.as_ref() else { return false };
        if p.inner.is_some() {
            let found = faults(p);
            let mut into = into.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            into.windows += 1;
            into.last = (p.controls.iter().zip(&p.ctl_layer))
                .filter(|(c, _)| !c.label.is_empty())
                .map(|(c, l)| (format!("{:?}", c.label), format!("{:?} {:?} {:?} own {:?}", c.role, c.rect, l, p.own)))
                .collect();
            for f in found {
                if !into.faults.iter().any(|x| x.ends_with(&f)) {
                    into.faults.push(format!("{tag}: {f}"));
                }
            }
        }
        true
    })
}

/// The check itself: columns made by egui alone in a mirrored row lie on each other, the kit's
/// do not.
#[test]
fn turned_columns_lie_apart_only_with_the_kit() {
    let draw = |kit: bool| {
        crate::with_test_locale(AR, || {
            probe("t.turned", |ctx| {
                let d = crate::ui_kit::Dialog::new("t.turned", "Title", crate::ui_kit::DialogSize::Tool);
                d.show(ctx, |ui| {
                    ui.horizontal_top(|ui| {
                        for text in ["the first column", "the second column"] {
                            let add = |ui: &mut egui::Ui| {
                                ui.set_width(150.0);
                                ui.label(text);
                            };
                            if kit {
                                crate::ui_kit::column(ui, add);
                            } else {
                                ui.vertical(add);
                            }
                        }
                    });
                });
            })
        })
    };
    assert!(!faults(&draw(false)).is_empty(), "the fault is not seen");
    assert_eq!(faults(&draw(true)), Vec::<String>::new());
}

/// Side by side halves keep reading order: the first one stands on the right, both inside.
#[test]
fn turned_halves_run_from_the_right() {
    for (lang, turned) in [(Lang::En, false), (AR, true)] {
        let p = crate::with_test_locale(lang, || {
            probe("t.halves", |ctx| {
                let d = crate::ui_kit::Dialog::new("t.halves", "Title", crate::ui_kit::DialogSize::Tool);
                d.show(ctx, |ui| {
                    crate::ui_kit::columns(ui, 2, |cols| {
                        cols[0].label("one");
                        cols[1].label("two");
                    });
                    ui.label("under");
                });
            })
        });
        let (one, two, under) = (painted(&p, "one"), painted(&p, "two"), painted(&p, "under"));
        assert_eq!(one.left() > two.left(), turned, "{lang:?}: {one:?} {two:?}");
        assert!(under.top() >= one.bottom(), "{lang:?}: {under:?} on {one:?}");
        let edge = if turned { one.right() - under.right() } else { one.left() - under.left() };
        assert!(edge.abs() < 1.0, "{lang:?}: {one:?} {under:?}");
    }
}

/// A window a command opens, drawn by the whole app at the smallest desktop size.
fn by_command(cmd: &str, key: &str) {
    let mut a = app_neutral(AR);
    if key == "sheet_print" {
        a.ed.model.add_sheet(&ddc_model::SheetDef::new("1", "Plan")).unwrap();
    }
    a.run(cmd);
    let id = egui::Id::new(("ddc.dialog", key));
    probe_on(id, (1280.0, 720.0), |ctx| a.ui(ctx, None));
}

/// The export's progress window while its sheets are composed.
fn dwg_export() {
    let mut a = app_neutral(AR);
    for i in 1..=40 {
        a.ed.model.add_sheet(&ddc_model::SheetDef::new(&i.to_string(), "Plan")).unwrap();
    }
    let file = std::env::temp_dir().join(format!("ddc_turned_{}.dwg", std::process::id()));
    crate::dwg_export::request(None, Some(file));
    a.run(crate::dwg_export::CMD);
    probe_on(egui::Id::new("ddc.dwg"), (1280.0, 720.0), |ctx| crate::dwg_export::window(&mut a, ctx));
}

/// No window makes a column with egui alone: it starts on the left whatever the row does.
#[test]
fn windows_make_their_columns_with_the_kit() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut open, mut bad) = (vec![src.clone()], vec![]);
    while let Some(dir) = open.pop() {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                open.push(path);
                continue;
            }
            let name = path.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
            if !name.ends_with(".rs") || name.contains("layout_contract") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (i, l) in text.lines().enumerate() {
                if l.contains("ui.vertical(|") || l.contains("ui.columns(") && !l.contains("ui.columns(n, add)") {
                    bad.push(format!("{name}:{}", i + 1));
                }
            }
        }
    }
    assert!(bad.is_empty(), "use ui_kit::column or ui_kit::columns: {bad:?}");
}

#[rustfmt::skip]
pub(super) const WINDOWS_1: &[Window] = &[
    ("links_lists", || { for n in [0, 1, 8] { links_list(AR, n); } }),
    ("warning_list", || { warning_list(AR, 0); warning_list(AR, 10); warning_list(AR, 12); }),
    ("param_editor", || param_editor(AR)),
    ("wall_type_library", || wall_type_library(AR)),
    ("ai_access_off", || ai_access(AR, false)),
    ("design_options", || design_options_checks(AR)),
    ("fam_part", || fam_part(AR)),
    ("family_editor", || family_editor(AR)),
    ("xlsx_no_project_visible", || xlsx_no_project_visible(AR)),
    ("xlsx_new_columns_chip", || xlsx_new_columns_chip(AR)),
    ("data_purge", || data_window(AR, "purge")),
    ("help_news", || help_news(AR)),
    ("drafting_list", || drafting_list(AR)),
    ("circuit_editor", || circuit_editor(AR)),
    ("phase_delete", || phase_delete(AR)),
    ("changed_figures", || changed_figures(AR)),
    ("settings_short_page_fits", || settings_short_page_fits(AR)),
    ("qa_xlsx_foreign", || qa_xlsx_foreign(AR)),
    ("qa_recover", || qa_recover(AR)),
    ("mep_fitting_win", || mep_fitting_win(AR)),
    ("stamp_template", || stamp_template(AR)),
    ("mep.browser", || by_command("mep.browser", "mep.browser")),
    ("mgr.materials", || by_command("mgr.materials", "view.materials")),
    ("mgr.object_styles", || by_command("mgr.object_styles", "view.styles")),
    ("ai.mcp_settings", || by_command("ai.mcp_settings", "mcp.settings")),
    ("data.clash", || by_command("data.clash", "clash")),
    ("data.coordination", || by_command("data.coordination", "coordination")),
    ("site.properties", || by_command("site.properties", "topo_site")),
    ("site.survey_point", || by_command("site.survey_point", "survey_point")),
    ("str.rebar_schedule", || by_command("str.rebar_schedule", "rebar.schedule")),
    ("view.print_sheets", || by_command("view.print_sheets", "sheet_print")),
];

#[test]
fn turned_windows_1() {
    check(WINDOWS_1);
}

#[rustfmt::skip]
pub(super) const WINDOWS_2: &[Window] = &[
    ("issues_list", || issues(AR, false)),
    ("autosave", || autosave(AR)),
    ("cmd1_windows", || cmd1_windows(AR)),
    ("drawing_quality", || drawing_quality(AR)),
    ("ai_access_on", || ai_access(AR, true)),
    ("norm_checks", || norm_checks(AR)),
    ("scope", || scope(false)),
    ("xlsx_preview", || xlsx_preview(AR)),
    ("xlsx_workspace", || xlsx_workspace(AR)),
    ("rebar_form_column", || rebar_form(AR, &REBAR_COLUMNS, "column")),
    ("data_purge_empty", || data_window(AR, "none")),
    ("help_reference", || help_reference(AR)),
    ("vv_window", || vv_window(AR)),
    ("hvac_values", || hvac_values(AR)),
    ("template_delete", || template_delete_both(AR)),
    ("blocking", || blocking_both(AR)),
    ("qa_xlsx_progress", || qa_xlsx_progress(AR)),
    ("qa_settings", || qa_settings(AR)),
    ("settings_anatomy_at_desktop_widths", || settings_anatomy_at_desktop_widths(AR)),
    ("explain_win", || explain_win(AR)),
    ("deliver_review", || deliver_review(AR)),
];

#[test]
fn turned_windows_2() {
    check(WINDOWS_2);
}

#[rustfmt::skip]
pub(super) const WINDOWS_3: &[Window] = &[
    ("issues_form", || issues(AR, true)),
    ("issues_form_short", || issues_form_short(AR)),
    ("data.export_dwg", dwg_export),
    ("update_news", || update_news(AR)),
    ("find_replace", || { for (mode, levels) in [(false, 0), (true, 0), (true, 14)] { find_replace(AR, mode, levels); } }),
    ("view_templates", || view_templates(AR)),
    ("ai_audit", || ai_audit(AR)),
    ("project_parameters", || project_parameters(false)),
    ("links", || links(AR)),
    ("xlsx_footer_toggle", || { xlsx_footer_toggle(AR, false); xlsx_footer_toggle(AR, true); }),
    ("xlsx_workspace_none", || xlsx_workspace_none(AR)),
    ("rebar_form_slab", || rebar_form(AR, &REBAR_SLABS, "slab")),
    ("mesh_export_stl", || mesh_export(AR, crate::mesh_io::Fmt::Stl)),
    ("shortcut_sheet", || shortcut_sheet(AR, "")),
    ("schedule_import", || schedule_import(AR)),
    ("pointcloud_window", || pointcloud_window(AR)),
    ("unsaved_ask", || unsaved_ask(AR)),
    ("project_overwrite", || project_overwrite(AR)),
    ("qa_xlsx_scope", || qa_xlsx_scope(AR)),
    ("qa_selection_filter", || qa_selection_filter(AR)),
    ("recover_anatomy_at_desktop_widths", || recover_anatomy_at_desktop_widths(AR)),
    ("gen_rules_win", || gen_rules_win(AR)),
    ("deliver_result", || deliver_result(AR)),
];

#[test]
fn turned_windows_3() {
    check(WINDOWS_3);
}

#[rustfmt::skip]
pub(super) const WINDOWS_4: &[Window] = &[
    ("history_list", || history_list(AR)),
    ("history_revert_all", || history_revert_all(AR)),
    ("replace_type", || replace_type(AR)),
    ("level_question", || level_question(AR)),
    ("licenses", || licenses(AR)),
    ("schedules_multi", || schedules_multi(false)),
    ("units_win", || units_win(AR)),
    ("xlsx_preview_long", || xlsx_preview_long(AR)),
    ("xlsx_workspace_narrow", || xlsx_workspace_narrow(AR)),
    ("rebar_form_mixed", || rebar_form(AR, &REBAR_MIXED, "mixed")),
    ("mesh_export_step", || mesh_export(AR, crate::mesh_io::Fmt::Step)),
    ("shortcut_sheet_no_hits", || shortcut_sheet(AR, "zzqqxx")),
    ("small_windows", || small_windows(AR)),
    ("country_values", || country_values(AR)),
    ("closing_note", || closing_note_probe(AR)),
    ("family_name_ask", || family_name_ask(AR)),
    ("qa_xlsx_overwrite", || qa_xlsx_overwrite(AR)),
    ("qa_level", || qa_level(AR)),
    ("workplane_win", || workplane_win(AR)),
    ("where_is_win", || where_is_win(AR)),
];

#[test]
fn turned_windows_4() {
    check(WINDOWS_4);
}

#[rustfmt::skip]
pub(super) const WINDOWS_5: &[Window] = &[
    ("shortcuts", || shortcuts(AR)),
    ("measure_list_and_style_screen", || measure_list_and_style_screen(AR)),
    ("component_library", || component_library(AR)),
    ("ai_settings_query", || ai_settings_query(AR)),
    ("outline_cleanup", || outline_cleanup(AR)),
    ("phases", || phases(false)),
    ("sources", || sources(AR)),
    ("xlsx_short_table_check", || xlsx_short_table_check(AR)),
    ("data_info", || data_window(AR, "info")),
    ("help_window", || help_window(AR, "")),
    ("first_run", || first_run(AR)),
    ("documents_to_save", || documents_to_save(AR)),
    ("site_crs", || site_crs(AR)),
    ("save_failed", || save_failed_all(AR)),
    ("kept_work_ask", || kept_work_ask(AR)),
    ("qa_xlsx_loss", || qa_xlsx_loss(AR)),
    ("qa_open_card", || qa_open_card(AR)),
    ("classify_win", || classify_win(AR)),
    ("drawing_set", || drawing_set(AR)),
    ("qa_load_window", || qa_load_window(AR)),
];

#[test]
fn turned_windows_5() {
    check(WINDOWS_5);
}

#[rustfmt::skip]
pub(super) const WINDOWS_6: &[Window] = &[
    ("view_graphics_windows", || view_graphics_windows(AR)),
    ("type_properties", || type_properties(AR)),
    ("ai_settings_held", || ai_settings_held(AR)),
    ("legends", || { legends(AR, false); legends(AR, true); }),
    ("dim_drag", || dim_drag(AR)),
    ("clashes", || clashes(AR)),
    ("xlsx_check_room", || xlsx_check_room(AR)),
    ("data_info_fields_share_one_column", || data_info_columns(AR)),
    ("help_window_no_hits", || help_window(AR, "zzqqxx")),
    ("report_form", || report_form(AR)),
    ("xlsx_preview_footer", || xlsx_preview_footer(AR)),
    ("delete_confirm", || delete_confirm(AR)),
    ("damaged_file", || damaged_all(AR)),
    ("qa_settings_logo", || qa_settings_logo(AR)),
    ("qa_xlsx_cell_notes", || qa_xlsx_cell_notes(AR)),
    ("qa_save_report", || qa_save_report(AR)),
    ("wall_profile_win", || wall_profile_win(AR)),
    ("pen_sets", || pen_sets(AR)),
    ("sheet_numbers", || sheet_numbers(AR)),
    ("dwg_layers", || dwg_layers(AR)),
    ("tag_types", || tag_types(AR)),
    ("share_picture", || share_picture(AR)),
    ("versions_window", || versions_window(AR)),
];

#[test]
fn turned_windows_6() {
    check(WINDOWS_6);
}
