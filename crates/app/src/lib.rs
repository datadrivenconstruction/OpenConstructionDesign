// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! ddc-app: demo plan (demo), UI (ui_kit), 3D viewport (viewport), plan (plan_view),
//! the "Wall" tool: units (units), snaps (snap), state machine (wall_tool), editor (editor);
//! the "Door/Window" tool (opening_tool); in-place masses and bodies (mass_tools); "File -> Import" via bridges (import);
//! sections and elevations (section_view, editor::sec);
//! wall editing (wall_edit) and curtain wall editing (curtain_edit);
//! outline sketch mode (sketch_mode), slab shape editing (shape_edit);
//! graphics backend choice (gfx), offscreen frame to PNG (shot), the ddc-ui shell (shell);
//! background jobs (jobs), large files and lazy mesh loading (bigfile).

/// The window's GPU handles. A build without `gui` has no window: the type has no values, so
/// every `Option<&RenderState>` there is `None`.
#[cfg(feature = "gui")]
pub use eframe::egui_wgpu::RenderState;
#[cfg(not(feature = "gui"))]
pub enum RenderState {}

pub mod ai;
pub mod ai_photo;
pub mod render_look;
pub mod render_panel;
mod all_langs;
pub mod link;
pub mod list_click;
#[cfg(test)]
mod app2_fx;
#[cfg(test)]
mod btn_fix_tests;
#[cfg(test)]
mod number_fields_tests;
#[cfg(test)]
mod sched_view_tests;
#[cfg(test)]
mod ux_layout_tests;
#[cfg(test)]
mod known_gaps;
#[cfg(test)]
mod label_coverage;
#[cfg(test)]
mod layout_contract;
#[cfg(test)]
mod layout_fold;
#[cfg(test)]
mod layout_panel_fold;
#[cfg(test)]
mod export_coverage_tests;
#[cfg(test)]
mod ux_esc_steps_tests;
#[cfg(test)]
mod ux_open_a_tests;
#[cfg(test)]
mod layout_looks_tests;
#[cfg(test)]
mod hand_accept_tests;
#[cfg(test)]
mod hurried_tests;
#[cfg(test)]
mod panel_fields_tests;
#[cfg(test)]
mod qa_app_layout;
#[cfg(test)]
mod qa16d_tests;
#[cfg(test)]
mod qa37b_tests;
#[cfg(test)]
mod ux29e_tests;
pub mod annot_text;
pub mod area_plan_ui;
pub mod area_scheme_ui;
pub mod ceiling_grid_ui;
pub mod doc_lang;
pub mod last_words;
mod mem_trim;
pub mod safe_file;
pub mod bigfile;
pub mod boundary_link_ui;
pub mod clip_tools;
pub mod click_edit;
pub mod edit_here;
pub mod keep_clear;
pub mod family_inplace;
pub mod far_note;
#[cfg(test)]
mod far_note_tests;
pub mod family_part_ask;
pub mod family_make;
mod fault;
mod dim_drag;
mod dim_style_ui;
mod dim_look;
mod grip;
pub(crate) mod joint_preview;
pub mod collab;
pub mod console;
pub mod constraints_ui;
pub mod create_names;
pub mod curtain_edit;
pub mod cw_props;
pub mod ctx_menu;
pub mod data_ui;
pub mod depth_ui;
pub mod scope_ui;
pub mod loads_ui;
pub mod deliver;
pub mod issues_ui;
pub mod remarks;
pub mod markup_tool;
pub mod demo;
pub mod browser_ux;
pub mod drafting_view;
pub mod drawing;
pub mod edit3d;
pub mod edit_bind;
pub mod editor;
pub(crate) mod near;
pub mod elem;
pub mod family_editor;
pub mod find_replace;
pub mod query_win;
pub mod script_rec;
pub mod scripts_win;
pub mod view_cmds;
pub mod view_panes;
pub mod wp_views;
pub mod fit_check;
pub mod foot;
pub mod fitting_insert;
pub mod classify_ui;
pub mod wall_ext_ui;
pub mod erp_panel;
pub mod erp_tab;
#[cfg(feature = "link")]
pub mod erp_revisions;
#[cfg(feature = "link")]
pub mod erp_progress;
#[cfg(feature = "link")]
pub mod erp_element;
#[cfg(feature = "link")]
pub mod erp_demo;
pub mod explain_ui;
pub mod gen_rules_ui;
pub mod pdf_underlay;
pub mod wall_profile_ui;
pub mod where_is;
pub mod geom_props;
pub mod comp_host_ui;
pub mod complib;
pub mod fam_pick;
pub mod family_keep;
pub mod family_load;
pub mod recipe_calc;
pub mod fam_label;
pub mod gfx;
#[cfg(feature = "gui")]
pub mod gfx_bench;
pub mod gfx_guard;
pub mod gfx_ui;
#[cfg(feature = "gui")]
mod later_renderer;
#[cfg(test)]
mod doors_once_tests;
pub mod gltf_export;
pub mod mesh_io;
pub mod doc_export;
pub mod dwg_export;
pub mod energy_export;
pub mod grid_set;
pub mod grid_set_ui;
pub mod grips;
pub mod input_frames;
pub mod key_times;
pub mod interact;
pub mod headless_file;
pub mod build_record;
#[cfg(feature = "gui")]
pub mod perf_bench;
pub mod grips3d;
pub mod grips_opening;
pub mod opening_reveal_ui;
pub mod grips_size;
pub mod help;
pub mod ix_card;
pub mod refusals;
pub mod import;
pub mod imported_props;
pub mod isolate;
pub mod show_subject;
pub mod line_pick;
pub mod jobs;
pub mod export_job;
pub mod heavy;
pub mod links_ui;
pub mod mass_tools;
mod mass_left;
mod group_notes;
pub mod layer_split;
pub mod mat_anchor;
pub mod logo_ui;
pub mod mat_tex;
#[cfg(test)]
mod material_colour_tests;
pub use ddc_view::measure as measure_api;
pub mod mep3d;
mod mep_panel;
pub mod circuit_edit;
pub mod mep_browser;
pub mod host_units;
pub mod hvac_units;
pub mod country_values;
pub mod hvac_values;
pub mod pointcloud;
pub mod pointcloud_fit;
#[cfg(test)]
mod pointcloud_accept;
pub mod mode_shapes;
pub mod modal_run;
pub mod room_loads;
pub mod mep_follow;
pub mod mesh_tools;
mod off_why;
pub mod outline_cleanup;
pub mod modify_opts;
pub mod modify_tools;
pub mod multi_edit;
pub mod open;
pub mod opening_tool;
pub mod ops_exec;
pub mod splash;
pub mod start;
pub mod web_files;
pub mod web_io;
#[cfg(target_arch = "wasm32")]
pub mod web_worker;
pub mod web_keep;
pub mod web_library;
pub mod web_local;
pub mod web_probe;
pub mod os_assoc;
pub mod overlay;
pub mod params_multi;
pub mod params_ui;
pub mod fam_params_ui;
pub mod layer_type_ui;
pub mod fam_swap_ui;
pub mod joint_calc_ui;
pub mod gap_ui;
pub mod phase_ui;
pub mod keynote_ui;
pub mod plan_cull;
pub mod pick_rules;
pub mod plan_cycle;
pub mod plan_hovertip;
pub mod plan_empty;
pub mod nav_cursor;
pub mod nav_keys;
pub mod nav_scheme;
pub mod dependent_ui;
pub mod plan_crop;
pub mod plan_hud;
pub mod plan_range;
pub mod plan_view;
mod plan_body_drag;
pub mod wire_plan;
pub mod room_label_fit;
pub mod room_finish;
pub mod room_gap_ui;
pub mod prefs;
pub mod cmdline;
pub mod project;
pub mod recent_probe;
pub mod project_ui;
pub mod qa_accept;
pub mod query;
/// Quick work: a palette with arguments, repeat, menus, HUD, sets, history (g9).
pub mod quick;
pub mod range_layer;
pub mod range_libs;
pub mod range_styles;
pub mod range_ui;
pub mod unsaved;
pub mod reveal;
pub mod rebar_scene;
pub mod level_ask;
pub mod rebar_host_ui;
pub mod rebar_ui;
pub mod room_watch;
pub mod roof_edge_scene;
pub mod roof_edge_tools;
pub mod roof_edge_ui;
pub mod save;
pub mod scene_ids;
pub mod scene_origin;
#[cfg(test)]
mod scene_origin_casts_tests;
#[cfg(test)]
mod scene_origin_twin_tests;
pub mod schedule;
pub mod steel_text;
#[cfg(all(feature = "web", target_arch = "wasm32"))]
pub mod web;
#[cfg(all(feature = "web", target_arch = "wasm32"))]
mod web_stop;
pub mod web_stop_text;
pub mod file_pick;
pub mod os_clip;
pub mod section_edit;
pub mod section_hud;
pub mod section_view;
pub mod bg_latest;
pub mod sel_dims;
pub mod sel_dims_views;
pub mod selection;
pub mod shape_edit;
pub mod sheet_view;
pub mod star;
pub mod shell;
pub mod report_shot;
pub mod shot;
pub mod shot_timing;
pub mod video_badge;
pub mod shot_press;
pub mod shot_scenes;
#[cfg(feature = "gui")]
pub mod ui_shot;
pub mod sketch_mode;
pub mod snap;
pub mod snap_core;
pub mod snap_pin;
pub mod snap_ref;
pub mod snap_svc;
pub mod status;
pub mod angle_aid;
#[cfg(test)]
mod angle_aid_flow_tests;
#[cfg(test)]
mod plan_draw_tests;
pub mod snap_align;
pub mod snap_refine;
pub mod draw_chip;
pub mod cursor_labels;
pub mod empty_kind;
#[path = "solid_scene_edit3d.rs"]
pub mod solid_edit3d;
pub mod freeform_edit3d;
pub mod panel_system_edit3d;
pub mod shell_elem_edit3d;
pub mod solid_scene;
pub mod solid_tools;
pub mod source_cf;
pub mod source_ui;
pub mod source_watch;
pub mod spatial;
pub mod struct_props;
pub mod clearance;
pub mod temp_dims;
#[path = "tools/mod_arch.rs"]
pub mod tools;
pub mod crs_ui;
pub mod site_ctx;
pub mod map_services;
pub mod site_map;
#[cfg(target_arch = "wasm32")]
mod site_map_web;
pub mod topo;
pub mod trial;
pub mod wall_cuts;
pub mod type_use;
pub mod ui_err;
pub mod io_kind;
pub mod brand;
pub mod update;
pub mod ui_kit;
pub mod xl_text;
pub mod expr_field;
#[cfg(test)]
mod qa16e_tests;
#[cfg(test)]
mod ux28a_tests;
#[cfg(test)]
mod edit_here_tests;
#[cfg(test)]
mod ux28b_tests;
pub mod sel3d;
pub mod unit_text;
pub mod units;
#[path = "shell/units_win.rs"]
pub mod units_win;
pub mod origin_ui;
pub mod value_src_ui;
#[cfg(test)]
mod units_round_trip_tests;
#[cfg(test)]
mod untouched_matrix_tests;
pub mod view3d;
pub mod view_back;
pub mod view_gfx_ui;
pub mod view_props;
pub mod viewport;
pub mod wall_edit;
pub mod wall_pick;
pub mod wall_tool;
pub mod win;
pub mod win_geom;

use std::sync::atomic::{AtomicBool, Ordering};

// English until a language is set.
static UI_RU: AtomicBool = AtomicBool::new(false);

/// UI language for strings outside the shell (sketch and mass modes, command status).
pub fn set_ui_lang(l: ddc_ui::i18n::Lang) {
    let ru = l == ddc_ui::i18n::Lang::Ru;
    #[cfg(not(test))]
    ddc_ui::i18n::set_current(l);
    // Tests reach this through `EditorApp::ui`: it must never flip the flag other threads read.
    // Each frame sets this thread's language, unless a test pinned one (`with_test_lang`).
    #[cfg(test)]
    if !LANG_PIN.with(std::cell::Cell::get) {
        LANG_HERE.with(|c| c.set(Some(ru)));
    }
    #[cfg(not(test))]
    UI_RU.store(ru, Ordering::Relaxed);
    units::set_ui_decimal_mark(units::DecimalMark::for_lang(l));
}

/// Interface (chrome) language an older `ru` flag stands for: Russian when set, else the UI
/// language. Text that lands on sheets, schedules or exports takes `doc_lang::doc_lang` instead.
pub fn flag_lang(ru: bool) -> ddc_ui::i18n::Lang {
    use ddc_ui::i18n::Lang;
    #[cfg(test)]
    if let Some(l) = LOCALE_HERE.with(std::cell::Cell::get) {
        return l;
    }
    match (ru, ui_lang()) {
        (true, _) => Lang::Ru,
        (false, Lang::Ru) => Lang::En,
        (false, l) => l,
    }
}

pub fn ui_is_ru() -> bool {
    ui_lang_now()
}

/// Process-wide UI language (English before any is set), whatever a test pins on its thread.
pub fn start_lang() -> ddc_ui::i18n::Lang {
    if UI_RU.load(Ordering::Relaxed) {
        ddc_ui::i18n::Lang::Ru
    } else {
        ddc_ui::i18n::current()
    }
}

/// UI language on this thread (a test may pin it, see `with_test_lang`).
pub fn ui_lang() -> ddc_ui::i18n::Lang {
    if let Some(l) = units::look() {
        return l.lang;
    }
    if ui_lang_now() {
        ddc_ui::i18n::Lang::Ru
    } else {
        ddc_ui::i18n::current()
    }
}

/// Plural message of the catalog (`one`/`few`/`many`/`other` forms) for `n`, in the UI language.
pub fn tr_n(key: &str, n: u64) -> String {
    tr_n_lang(ui_lang_now(), key, n)
}

/// As `tr_n`, in an explicit language.
pub fn tr_n_lang(ru: bool, key: &str, n: u64) -> String {
    lang_catalog(flag_lang(ru)).plural(key, n)
}

/// The catalog of `lang`, built once.
pub(crate) fn lang_catalog(lang: ddc_ui::i18n::Lang) -> &'static ddc_ui::i18n::Catalog {
    use ddc_ui::i18n::{Catalog, Lang};
    static CATS: std::sync::Mutex<Vec<(Lang, &'static Catalog)>> = std::sync::Mutex::new(Vec::new());
    let mut g = CATS.lock().unwrap_or_else(|e| e.into_inner());
    let c = match g.iter().find(|(l, _)| *l == lang) {
        Some((_, c)) => *c,
        None => {
            let c: &'static Catalog = Box::leak(Box::new(Catalog::new(lang)));
            g.push((lang, c));
            c
        }
    };
    c
}

fn catalog() -> &'static ddc_ui::i18n::Catalog {
    use ddc_ui::i18n::{Catalog, Lang};
    static CAT: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
    CAT.get_or_init(|| Catalog::new(Lang::En))
}

pub(crate) fn ui_lang_now() -> bool {
    if let Some(l) = units::look() {
        return l.lang == ddc_ui::i18n::Lang::Ru;
    }
    #[cfg(test)]
    if let Some(ru) = LANG_HERE.with(std::cell::Cell::get) {
        return ru;
    }
    UI_RU.load(Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    static LANG_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    // set by the test helpers below: frames (`set_ui_lang`) then leave LANG_HERE alone
    static LANG_PIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    static LOCALE_HERE: std::cell::Cell<Option<ddc_ui::i18n::Lang>> = const { std::cell::Cell::new(None) };
}

/// Test only: `f` with the texts of any locale on this thread; the global language stays.
#[cfg(test)]
pub(crate) fn with_test_locale<R>(l: ddc_ui::i18n::Lang, f: impl FnOnce() -> R) -> R {
    let prev = LOCALE_HERE.with(|c| c.replace(Some(l)));
    let out = with_test_lang(l == ddc_ui::i18n::Lang::Ru, f);
    LOCALE_HERE.with(|c| c.set(prev));
    out
}

/// Test only: the UI language of this thread alone, so parallel tests keep the global flag.
#[cfg(test)]
pub(crate) fn lang_on_this_thread(ru: bool) {
    LANG_HERE.with(|c| c.set(Some(ru)));
    LANG_PIN.with(|c| c.set(true));
}

/// Test only: `f` in the UI language `ru` on this thread; the previous one comes back after.
#[cfg(test)]
pub(crate) fn with_test_lang<R>(ru: bool, f: impl FnOnce() -> R) -> R {
    let prev = LANG_HERE.with(|c| c.replace(Some(ru)));
    let pin = LANG_PIN.with(|c| c.replace(true));
    let out = f();
    LANG_HERE.with(|c| c.set(prev));
    LANG_PIN.with(|c| c.set(pin));
    out
}

/// A catalog string by key in the current language; `{name}` in it comes from `args`.
pub fn tr(key: &str, args: &[(&str, &str)]) -> String {
    #[cfg(test)]
    if let Some(l) = LOCALE_HERE.with(std::cell::Cell::get) {
        return tr_in(l, key, args);
    }
    if ui_lang_now() {
        tr_lang(true, key, args)
    } else {
        // any of the 45 locales; English (or the base language) fills missing keys
        tr_in(ddc_ui::i18n::current(), key, args)
    }
}

/// As `tr`, in an explicit language.
pub fn tr_lang(ru: bool, key: &str, args: &[(&str, &str)]) -> String {
    let mut s = catalog().t_in(flag_lang(ru), key);
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// A model error as a person reads it (see [`fault`]).
pub(crate) fn said(e: &ddc_model::Error) -> String {
    fault::model(e)
}

/// A refusal the window shows with its own text, in the window language.
pub(crate) fn told(e: ddc_model::Error) -> ddc_model::Error {
    match e {
        e @ ddc_model::Error::Field(ddc_model::FieldErr::CurvedNiche) => ddc_model::Error::Invalid(said(&e)),
        e => e,
    }
}

/// As `tr`, for a locale code; unknown codes and missing keys fall back to English.
pub fn tr_locale(code: &str, key: &str, args: &[(&str, &str)]) -> String {
    let lang = ddc_ui::i18n::Lang::from_code(code);
    let mut s = catalog().t_in(lang, key);
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// Catalog text without substitutions, borrowed from the static catalog (RU, then EN, then the key).
pub fn tr_str(ru: bool, key: &'static str) -> &'static str {
    use ddc_ui::i18n::Lang;
    let c = catalog();
    let own = flag_lang(ru);
    let s = c.table(own)
        .get(key)
        .or_else(|| c.table(Lang::En).get(key))
        .and_then(|v| v.as_str())
        .unwrap_or(key);
    ddc_ui::i18n::note_text(key, s);
    s
}

/// Catalog key of a text shown now: the one it was read by, else the first with that text.
pub(crate) fn key_of_text(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let first = || {
        let own = flag_lang(ui_lang_now());
        let key = |l| catalog().table(l).iter().find(|(_, v)| v.as_str() == Some(text)).map(|(k, _)| k.clone());
        own.chain().find_map(key)
    };
    ddc_ui::i18n::noted_key(text).or_else(first)
}

/// As `tr_str`, for any language; a key missing there falls back to English, then to the key.
pub fn tr_str_in(lang: ddc_ui::i18n::Lang, key: &'static str) -> &'static str {
    let c = catalog();
    let s = c.table(lang).get(key).or_else(|| c.table(ddc_ui::i18n::Lang::En).get(key)).and_then(|v| v.as_str()).unwrap_or(key);
    ddc_ui::i18n::note_text(key, s);
    s
}

/// Same as `tr` for an explicit language; a key missing there falls back to English.
pub fn tr_in(lang: ddc_ui::i18n::Lang, key: &str, args: &[(&str, &str)]) -> String {
    let mut s = catalog().t_in(lang, key);
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

#[cfg(test)]
mod field_a11y_scan;

#[cfg(test)]
mod enter_scan;

#[cfg(test)]
mod lang_guard_tests {
    use ddc_ui::i18n::Lang;

    /// No test may change the process-wide UI language: every default-thread test reads it.
    #[test]
    fn tests_never_flip_the_global_ui_language() {
        for l in [Lang::En, Lang::Ru, Lang::En] {
            super::set_ui_lang(l);
            assert!(!super::UI_RU.load(super::Ordering::Relaxed), "set_ui_lang({l:?}) wrote it");
        }
        // an unpinned thread follows its last call (En here), and with_test_lang wins over it
        assert!(!super::ui_is_ru());
        assert!(super::with_test_lang(true, super::ui_is_ru));
    }

    /// Every frame language switch on one thread reaches `crate::tr`, not only the first one.
    #[test]
    fn frames_switch_the_thread_language_each_time() {
        const KEY: &str = "ribbon.split_tip";
        let (en, ru) = (super::tr_lang(false, KEY, &[]), super::tr_lang(true, KEY, &[]));
        assert_ne!(en, ru, "{KEY} must differ in en and ru");
        let mut seen = Vec::new();
        for l in [Lang::En, Lang::Ru, Lang::En] {
            super::set_ui_lang(l);
            seen.push(super::tr(KEY, &[]));
        }
        assert_eq!(seen, [en.clone(), ru.clone(), en.clone()]);
        // a pin wins over frames inside it; the frame language comes back after it
        super::with_test_lang(true, || {
            super::set_ui_lang(Lang::En);
            assert_eq!(super::tr(KEY, &[]), ru);
        });
        assert_eq!(super::tr(KEY, &[]), en);
        assert!(!super::UI_RU.load(super::Ordering::Relaxed), "the global flag stays");
    }

    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
            if e.is_dir() {
                rust_files(&e, out);
            } else if e.extension().is_some_and(|x| x == "rs") {
                out.push(e);
            }
        }
    }

    /// Names of the modules declared for tests only (`#[cfg(test)]` above `mod name;`).
    fn test_modules(text: &str) -> Vec<String> {
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let pairs = lines.windows(2).filter(|w| w[0] == "#[cfg(test)]" && w[1].ends_with(';'));
        pairs.filter_map(|w| Some(w[1].split_once("mod ")?.1.trim_end_matches(';').to_string())).collect()
    }

    /// The fault in one product line: Russian taken where no language is set.
    fn russian_start(prev: &str, line: &str) -> bool {
        let l: String = line.split("//").next().unwrap_or("").split_whitespace().collect();
        let ru = l.contains("Lang::Ru");
        let fallback = ["unwrap_or(", "unwrap_or_else(", "map_or(", "map_or_else("];
        let is_static = ["static", "pubstatic", "pub(crate)static"].iter().any(|s| l.starts_with(s));
        let first_value = is_static && !l.contains("[Lang") && !l.contains("[ddc_ui");
        (ru && (fallback.iter().any(|f| l.contains(f)) || l.contains("Shell::new(") || first_value))
            || (is_static && l.contains("_RU:") && l.contains("(true)"))
            || (is_static && l.contains("Cell::new(DecimalMark::Comma)"))
            || (prev.trim() == "#[default]" && l.starts_with("Ru,"))
            || l == "ru:true,"
            || (l.starts_with("build_in(") && l.ends_with(",true)"))
    }

    /// English until a language is chosen: no product code falls back to Russian or starts in it.
    #[test]
    fn no_product_code_starts_in_russian() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
        let mut files = Vec::new();
        for c in std::fs::read_dir(crates).unwrap().flatten().map(|e| e.path().join("src")) {
            if c.is_dir() {
                rust_files(&c, &mut files);
            }
        }
        assert!(files.len() > 300, "{}", files.len());
        let texts: Vec<_> =
            files.iter().map(|f| (f, std::fs::read_to_string(f).unwrap().replace("\r\n", "\n"))).collect();
        let skip: Vec<String> = texts.iter().flat_map(|(_, t)| test_modules(t)).collect();
        let mut bad = Vec::new();
        for (f, t) in &texts {
            let own = |s: &str| skip.iter().any(|m| m == s);
            let stem = f.file_stem().unwrap().to_string_lossy();
            let dir = f.parent().unwrap().file_name().unwrap().to_string_lossy();
            if own(&*stem) || own(&*dir) || stem.contains("test") {
                continue;
            }
            let lines: Vec<&str> = t.lines().collect();
            for (i, l) in lines.iter().enumerate() {
                let next = lines.get(i + 1).map_or("", |m| m.trim_start().trim_start_matches("pub(crate) "));
                if l.trim() == "#[cfg(test)]" && next.starts_with("mod ") && next.ends_with('{') {
                    break;
                }
                if russian_start(if i > 0 { lines[i - 1] } else { "" }, l) {
                    bad.push(format!("{}:{}: {}", f.display(), i + 1, l.trim()));
                }
            }
        }
        assert!(bad.is_empty(), "no language set means English:\n{}", bad.join("\n"));
    }
}
