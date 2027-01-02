// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Editor shell on ddc-ui: title bar (file, undo/redo, plan/3D, palette), command ribbon,
//! tool options panel, properties, status bar (snap, units, cursor, selection), toasts.
//! Plan drawing and input live in `plan_view`, 3D in `viewport`; this module only routes commands.
use crate::off_why::Why as _;
use crate::editor::{Editor, Sel};
use crate::opening_tool::OpeningType;
use crate::plan_view::PlanView;
use crate::prefs::Prefs;
use crate::ui_kit::{self, Tokens};
use crate::units::{
    display_length, unit_label, Units,
};
use crate::view_panes::Src;
use crate::viewport::Viewport;
use crate::wall_tool::Mode;
#[cfg(feature = "gui")]
use ddc_render::{wgpu, Renderer, Targets};
use ddc_ui::notify::Level;
use ddc_ui::theme::{Role, Width};
use ddc_ui::workspace::{self, PanelId, Surface, Workspace};
use ddc_ui::{widgets, Density, Lang, Shell, Theme};
use egui::{self, RichText};
use crate::RenderState;

pub mod chrome;
pub mod clash_win;
pub mod bar_place;
pub mod dock_place;
pub mod dock_ui;
pub mod fold;
pub mod highlight;
pub mod panel_fold;
pub mod qat;
mod cmd_effect;
pub(crate) mod slow_step;
pub mod pane_focus;
pub mod drawing_kit;
pub mod drawing_win;
pub mod xlsx_alias_ids;
pub mod xlsx_applied;
pub mod xlsx_counts;
pub mod xlsx_head;
pub mod xlsx_gate;
pub mod xlsx_idle;
pub mod xlsx_issues;
pub mod xlsx_read_as;
pub mod xlsx_job;
pub mod xlsx_export_verify;
pub mod xlsx_load;
pub mod xlsx_owner;
pub mod xlsx_project;
pub mod xlsx_recover;
pub mod xlsx_relink;
pub mod xlsx_links;
pub mod xlsx_loss;
pub mod xlsx_no_base;
pub mod xlsx_scope;
pub mod xlsx_style;
pub mod xlsx_undo;
pub mod xlsx_verify;
pub mod xlsx_win;
pub mod xl_diff;
pub mod xl_issue_list;
pub mod import_win;
pub(crate) mod level_win;
pub(crate) mod fam_pick_view;
mod ribbon_types;
#[cfg(test)]
mod props_contract;
#[cfg(test)]
mod t2_tests;
#[cfg(test)]
mod view_btn_tests;
pub(crate) mod late_3d;
pub(crate) mod panels;
pub(crate) mod project_seam;
pub(crate) mod prop_head;
pub(crate) mod prop_multi;
mod tab_strip;
pub(crate) mod prop_rows;
pub(crate) mod recover_drafts;
pub mod recover_old;
pub mod recover_rows;
pub mod recover_win;
pub mod feedback_win;
pub mod report_win;
pub(crate) mod form_pic;
pub mod licenses_win;
pub mod looks_ui;
pub mod mode_layout;
pub mod onboard;
mod typed_save;
pub mod work_style;
#[cfg(test)]
mod work_style_tests;
pub mod settings_win;
pub mod start_win;
pub mod status_bar;
pub mod tasks_list;
pub mod tasks_ui;
pub mod ui_mode;
pub mod load_win;
mod tree_ux;
mod browser_rows;
pub(crate) mod faults;
mod model_state;
pub(crate) mod warn;
pub(crate) mod warn_bg;
mod roof_pass;
#[cfg(test)]
mod i18n_lint;
#[cfg(test)]
mod start_card_tests;
#[cfg(test)]
mod ann_nav_tests;
#[cfg(test)]
mod nav_keys_tests;
#[cfg(test)]
mod pins_tests;
#[cfg(test)]
mod nav_space_tests;
#[cfg(test)]
mod late_letter_tests;
#[cfg(test)]
mod narrow_props_tests;
#[cfg(test)]
mod mep_question_tests;
#[cfg(test)]
mod highlight_tests;
#[cfg(test)]
mod undo_toast_tests;
#[cfg(test)]
mod dock_place_tests;
#[cfg(test)]
mod select_work_tests;

/// Command handler a tool module registers from its `register(&mut EditorApp)`.
pub type Handler = fn(&mut EditorApp);
/// `register()` of tool modules; called once from [`EditorApp::new`].
pub const REGISTER: &[fn(&mut EditorApp)] = &[
    crate::gfx_ui::register,
    status_bar::register,
    crate::status::register,
    crate::ai::mcp_bridge::register,
    crate::ai::register,
    crate::modify_tools::register,
    crate::elem::fitting::register,
    crate::elem::panel_rule::register,
    crate::show_subject::register,
    crate::elem::history::register,
    dock_ui::register,
    looks_ui::register,
    mode_layout::register,
    onboard::register,
    work_style::register,
    fold::register,
    panel_fold::register,
    pane_focus::register,
    crate::clip_tools::register,
    crate::family_make::register,
    crate::family_inplace::register,
    prop_rows::register,
    crate::value_src_ui::register,
    panels::browser::register,
    panels::type_library::register,
    crate::query::register,
    crate::tools::register,
    crate::quick::register,
    crate::star::register,
    crate::mass_tools::register,
    crate::edit_bind::register,
    crate::grips_opening::register,
    clash_win::register,
    xlsx_win::register,
    recover_win::register,
    crate::mep_browser::register,
    crate::circuit_edit::register,
    crate::room_loads::register,
    crate::modal_run::register,
    crate::pointcloud::register,
    crate::sheet_view::register,
    crate::deliver::ui::register,
    crate::phase_ui::register,
    crate::grid_set_ui::register,
    crate::view3d::register,
    crate::bigfile::register,
    crate::topo::register,
    crate::roof_edge_tools::register,
    crate::help::register,
    report_win::register,
    feedback_win::register,
    licenses_win::register,
    crate::edit3d::register,
    crate::solid_tools::register,
    crate::annot_text::register,
    crate::drafting_view::register,
    crate::drawing::detail::register,
    crate::family_editor::register,
    crate::mesh_tools::register,
    crate::source_ui::register,
    crate::links_ui::register,
    crate::rebar_ui::register,
    crate::comp_host_ui::register,
    crate::project_ui::register,
    crate::open::register,
    crate::save::register,
    crate::data_ui::register,
    crate::where_is::register,
    crate::issues_ui::register,
    crate::view_gfx_ui::register,
    crate::range_ui::register,
    crate::find_replace::register,
    crate::pdf_underlay::register,
    crate::classify_ui::register,
    crate::wall_profile_ui::register,
    crate::fitting_insert::register,
    crate::explain_ui::register,
    crate::gen_rules_ui::register,
    crate::collab::register,
    crate::erp_panel::register,
    crate::erp_tab::register,
    #[cfg(feature = "link")]
    crate::erp_revisions::register,
    #[cfg(feature = "link")]
    crate::erp_progress::register,
    #[cfg(feature = "link")]
    crate::erp_element::register,
    crate::update::register,
    crate::boundary_link_ui::register,
    crate::wall_pick::register,
    crate::line_pick::register,
    crate::outline_cleanup::register,
    browser_rows::register,
    crate::view_cmds::register,
    crate::view_back::register,
    crate::nav_keys::register,
    crate::view_panes::register,
    crate::query_win::register,
    crate::scripts_win::register,
    crate::script_rec::register,
];

/// Status-bar hint key `hint.<tool>.<step>`; annotations keep theirs with their own texts.
pub fn hint_key(tool: &str, step: &str) -> String {
    if tool == "annot_text" {
        return format!("annot_text.hint.{step}");
    }
    format!("hint.{tool}.{step}")
}

/// Length along the axis: chord of a straight wall or arc length from bulge.
fn wall_length(w: &crate::editor::Wall) -> f64 {
    let c = (w.b - w.a).len();
    if w.bulge == 0.0 {
        return c;
    }
    let th = 4.0 * w.bulge.atan();
    c * th / (2.0 * (th / 2.0).sin())
}

/// Commands `EditorApp::run` implements; the ribbon draws the rest disabled.
pub const WIRED: &[&str] = &[
    "app.palette",
    "arch.wall",
    "str.wall",
    "arch.wall_room",
    "arch.wall_pick",
    "arch.grid_pick",
    "struct.beam_pick",
    "arch.room",
    "arch.door",
    "arch.window",
    "arch.curtain_wall",
    "arch.section",
    "view.section",
    "view.elevation",
    "edit.undo",
    "edit.redo",
    "mod.delete",
    "edit.select_all",
    "view.plan",
    "view.plan_here",
    "view.3d",
    "view.zoom_fit",
    "view.section_box",
    "view.warnings",
    "mgr.level",
    "mgr.level_rename",
    "mgr.level_delete",
    "view.level_up",
    "view.level_down",
    "view.underlay",
    "mgr.units",
    "mgr.snaps",
    "mgr.settings",
    "mgr.import_cad",
    "mgr.autosave",
    "file.open",
    "ui.layout.set.1",
    "ui.layout.set.2",
    "ui.layout.set.3",
    "ui.layout.set.4",
    "ui.layout.set.5",
    "ui.layout.next",
    "ui.layout.prev",
    "ui.layout.back",
    "ui.layout.settings",
];

/// Canvas colours derived from the shared theme tokens.
pub fn tokens(th: &Theme) -> Tokens {
    crate::ui_kit::from_theme(th)
}

pub struct EditorApp {
    pub ed: Editor,
    pub plan: PlanView,
    pub view: Viewport,
    /// Show-as-built player over the 3D view (`reveal`); none: the scene as it is.
    pub reveal: Option<crate::reveal::Player>,
    /// Element numbers of the scene packed from 1 while a show plays (the renderer animates by number).
    pub reveal_pack: Option<std::collections::BTreeMap<u32, u32>>,
    /// `--reveal all [--reveal-seek N]` in the window: the show to start once the scene is built.
    pub reveal_boot: Option<(crate::reveal::Order, Option<u32>)>,
    /// Background journal walk used for the reveal playback (`reveal::start_journal`).
    pub reveal_job: Option<crate::reveal::JournalJob>,
    /// `--reveal-motion`: beats the interface motion setting for every show.
    pub reveal_motion: Option<crate::reveal::Motion>,
    pub view3d: bool,
    pub sh: Shell,
    /// Adapter/backend line for the status bar.
    pub backend: String,
    pub scene: ddc_render::Scene,
    pub(crate) scene_rev: u64,
    /// Shape preview in the scene: change number and the shape replaced by the preview.
    scene_prev: u64,
    /// Link set (`links_ui::State::rev3d`) the scene was built with.
    scene_links: u64,
    /// Host scene before link groups: changing the link set does not rebuild the host.
    host_base: Option<crate::links_ui::HostBase>,
    /// The scene read from the view file at start, for the first 3D frame.
    pub(crate) opening: Option<crate::open::viewcache::Opening>,
    /// The picture of a large cached opening, paged while the model is only looked at.
    pub(crate) paged: Option<Box<crate::open::paged::Paged>>,
    /// Waits for the view file to be written when the program ends.
    pub(crate) view_write: crate::open::viewcache::Writing,
    /// A cached picture is up and the model is being composed behind it.
    pub(crate) warm: Option<crate::open::viewcache::Warm>,
    scene_shown: Option<i64>,
    /// Hide/isolate state the 3D scene was built with.
    scene_vis: crate::isolate::VisKey,
    bridges: crate::import::Bridges,
    import_open: bool,
    import_path: String,
    pub(crate) import_job: Option<crate::import::Job>,
    /// An export that reads the whole model, on its worker (`export_job`).
    pub(crate) export_job: Option<crate::export_job::ExportJob>,
    slow: slow_step::SlowSteps,
    pub import_flow: import_win::ImportFlow,
    /// Background open/import of big files, lazy mesh feed (bigfile).
    pub big: crate::bigfile::BigFile,
    pub chrome: chrome::Chrome,
    /// Developer mode: key text and the key awaiting confirmation.
    dev_key: String,
    dev_pending: Option<String>,
    last_status: Option<String>,
    /// Settings persisted between runs; the "Settings" window.
    pub prefs: Prefs,
    pub(crate) settings_open: bool,
    /// Welcome card dismissed (first action taken).
    pub(crate) welcome_closed: bool,
    /// Discrete GPU: 3D effects default on («auto»).
    pub discrete_gpu: bool,
    /// "Warnings" window and the warnings cache keyed by model revision.
    pub warnings_open: bool,
    warnings: ((u64, u64), Vec<ddc_model::ElementWarning>),
    /// `warnings` without symmetric pairs and element labels — rebuilt per revision, not per frame.
    warn_uniq: Vec<ddc_model::ElementWarning>,
    warn_labels: warn::Labels,
    /// The check of a large model on a worker, and the model the shown warnings belong to.
    warn_bg: warn_bg::Bg,
    roof_pass: roof_pass::Pass,
    warn_serial: u64,
    /// Number of warnings last found, for the toast about new ones.
    warn_seen: usize,
    /// The scan of the file has found an infinite number the user was not told of yet.
    warn_file: bool,
    faults: faults::State,
    model_state: model_state::State,
    level_totals: Vec<ddc_model::LevelTotals>,
    /// "Model" block: all levels (otherwise the current one).
    totals_all: bool,
    /// Active workspace id (`classic`..`data`); switching changes nothing else.
    pub layout: String,
    layout_prev: Option<String>,
    /// Plan centre and scale left behind per split shape, put back on return.
    plan_by_shape: Vec<(String, ddc_geom::V2, f64)>,
    /// Settings page: 0 general, 1 interface.
    pub settings_page: u8,
    /// Show the first-run chooser even without a prefs file (screenshots).
    pub force_chooser: bool,
    /// Presets plus custom layouts from `workspaces.json`.
    pub layouts: Vec<Workspace>,
    /// Schedule of the "Model + table" interface.
    pub table: crate::schedule::ui::View,
    pub(crate) table_copy: bool,
    /// Ctrl+V text that arrived while the schedule table had focus.
    pub(crate) table_paste: Option<String>,
    /// Open section/elevation view (shown instead of the plan), tabs of open views, their camera.
    pub section: Option<i64>,
    pub tabs: Vec<i64>,
    pub sview: crate::section_view::SectionView,
    /// View panes (`view.panes`): plan, sections and 3D side by side.
    pub panes: crate::view_panes::Panes,
    /// "Clashes" window.
    pub clash: clash_win::ClashWin,
    pub mep_browser: crate::mep_browser::MepBrowser,
    pub pointcloud: crate::pointcloud::PcUi,
    pub hvac_values: crate::hvac_values::HvacValues,
    pub joint_calc: crate::joint_calc_ui::State,
    pub country_values: crate::country_values::CountryValues,
    pub circuit_edit: crate::circuit_edit::CircuitEdit,
    /// "Level" window: (id of the level being edited or None for a new one, name, elevation as text).
    pub level_edit: Option<level_win::LevelEdit>,
    /// XLSX import preview (window is open while Some).
    pub xlsx: Option<xlsx_win::XlsxPreview>,
    /// Export to XLSX running on a worker, and the «no linked book» offer.
    pub xlsx_job: Option<xlsx_job::XlsxJob>,
    /// Book read for the import preview, on a worker.
    pub xlsx_load: Option<xlsx_load::XlsxLoad>,
    pub xlsx_offer: bool,
    /// Open scope card of the XLSX export.
    pub xlsx_card: Option<xlsx_scope::ScopeCard>,
    /// Cells the last export cut or left blank; shown in a list window until closed.
    pub xlsx_cell_notes: Vec<ddc_io::xlsx::ExportNote>,
    /// Export target is an existing book with edits or rows that a rewrite would drop.
    pub xlsx_over: Option<xlsx_scope::OverCard>,
    /// Re-export refused: what the new book would drop from the old one, waiting for a choice.
    pub xlsx_loss: Option<xlsx_loss::LossCard>,
    /// Undo step of the last XLSX Apply, for its toast button.
    pub xlsx_undo: Option<xlsx_undo::Mark>,
    /// Scope of the export that is running or was last written.
    pub xlsx_scope: Option<ddc_io::xlsx::Scope>,
    /// Wall and curtain wall edit windows.
    pub wall_edit: Option<crate::edit_bind::WallPanel>,
    pub curtain_edit: Option<crate::edit_bind::CurtainPanel>,
    /// Drawing import window: files, levels, units, origin.
    pub drawing_form: drawing_win::Form,
    /// Two-letter shortcuts (registry + the user's `shortcuts.json`) and the letter typed so far.
    pub keys2: ddc_ui::shortcuts2::Keymap,
    pub seq: ddc_ui::shortcuts2::Seq,
    /// A two-letter command ran on a key press whose text has not come yet (see `late_letter`).
    late_text: Option<egui::Event>,
    /// A save that waits for the field typed in to give its value.
    typed_save: Option<typed_save::TypedSave>,
    /// The field was left for the close that is asked again now.
    field_left: bool,
    pub input_frames: crate::input_frames::InputFrames,
    /// Tool step hint for this frame: (tool, step) → `hint.<tool>.<step>`.
    pub hint: Option<(String, String)>,
    /// Command handlers registered by tool modules.
    pub handlers: std::collections::BTreeMap<String, Handler>,
    pub autosave: recover_win::Autosave,
    /// Copies in the browser's storage; only in a page without a host.
    pub web_keep: Option<crate::web_keep::Keep>,
    pub autosave_open: bool,
    /// "Recovery" dialog (shown at startup).
    pub recover: Option<recover_win::Recover>,
    /// Blocking model error (modal window).
    pub blocking: Option<warn::Blocking>,
    /// Status bar selectors: links, pinned, by face.
    pub sel_flags: [bool; 3],
    /// Status bar: drawing aids, recent commands strip, save clock.
    pub sbar: status_bar::State,
    /// Palette with arguments, repeat, menu, HUD, selection sets, history (`quick`).
    pub quick: crate::quick::State,
    /// Import sources: provenance, re-import, conflicts, local edits.
    pub src: crate::source_ui::State,
    /// Linked models (read-only).
    pub links: crate::links_ui::State,
    /// New/open/save: task, dialogs, window title.
    pub project_ui: crate::project_ui::State,
    /// One door for opening files: choice card, queue, associations (o1).
    pub open: crate::open::State,
    /// Saving to IFC: its own job slot, target, result strip.
    pub save: crate::save::State,
    /// glTF, project info, purge.
    pub data: crate::data_ui::State,
    /// Merge with a colleague's file, version comparison, project variants.
    pub collab: crate::collab::State,
    /// The ERP page of the right dock: readiness, what is missing, what would be sent.
    pub erp_page: crate::erp_panel::State,
    /// The ERP tab of the ribbon.
    pub erp_tab: crate::erp_tab::State,
    /// Revisions of the linked project, a part of that page.
    #[cfg(feature = "link")]
    pub erp_revs: crate::erp_revisions::State,
    /// Work status and cost from the ERP, a part of that page.
    #[cfg(feature = "link")]
    pub erp_progress: crate::erp_progress::State,
    #[cfg(feature = "link")]
    pub erp_element: crate::erp_element::State,
    /// ERP link: session, lock, "Publish to ERP" (feature `link`, off until the user turns it on).
    #[cfg(feature = "link")]
    pub erp: crate::link::panel::State,
}

/// Install the 3D renderer into the egui-wgpu callback resources.
#[cfg(feature = "gui")]
pub fn install_renderer(rs: &RenderState, scene: &ddc_render::Scene) {
    // the browser links a program in seconds: the first view does not wait for the 3D ones
    if cfg!(target_arch = "wasm32") {
        return crate::later_renderer::hold(rs, scene);
    }
    let r = build_renderer(rs, scene);
    rs.renderer.write().callback_resources.insert(r);
}

#[cfg(feature = "gui")]
pub(crate) fn build_renderer(rs: &RenderState, scene: &ddc_render::Scene) -> Renderer {
    let samples = rs_samples(rs);
    let mut r = Renderer::new_on(
        &rs.device,
        Targets {
            color: rs.target_format,
            depth: Some(wgpu::TextureFormat::Depth32Float),
            samples,
        },
        scene,
        &rs.adapter.get_info(),
    );
    let four = [
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Depth32Float,
    ]
    .iter()
    .all(|f| {
        rs.adapter
            .get_texture_format_features(*f)
            .flags
            .sample_count_supported(4)
    });
    r.set_max_samples(if four { 4 } else { 1 });
    // reading depth without waiting for the GPU is unreliable on GL: only the pyramid and on-screen size are used there
    r.set_occlusion(
        &rs.device,
        rs.adapter.get_info().backend != wgpu::Backend::Gl,
    );
    // banned before anything is compiled: a driver that crashes on these pipelines must not do it again
    // without a graphics card the many small culling buffers cost more memory and time than they save
    let culls = !crate::gfx::present_path_kept() && rs.adapter.get_info().device_type != wgpu::DeviceType::Cpu;
    let down = culls.then(|| rs.adapter.get_downlevel_capabilities().flags);
    r.set_placement_cull(&rs.device, down);
    r
}

/// Sample count of the pass `rs` paints into: offscreen states always multisample, the window
/// may have dropped to one (recovery, web) and the 3D pipelines must match the pass.
#[cfg(feature = "gui")]
pub fn rs_samples(rs: &RenderState) -> u32 {
    if rs.renderer.read().callback_resources.get::<crate::shot::Offscreen>().is_some() {
        crate::shot::SAMPLES
    } else {
        crate::gfx::window_samples()
    }
}

#[cfg(not(feature = "gui"))]
pub fn install_renderer(rs: &RenderState, _: &ddc_render::Scene) {
    match *rs {}
}

#[cfg(feature = "gui")]
fn discrete_gpu(rs: Option<&RenderState>) -> bool {
    rs.is_some_and(|rs| rs.adapter.get_info().device_type == wgpu::DeviceType::DiscreteGpu)
}

#[cfg(not(feature = "gui"))]
fn discrete_gpu(_: Option<&RenderState>) -> bool {
    false
}


/// Letters typed right after a Ctrl/Alt combo belong to what that combo opened (or to a browser
/// shortcut the page did not get), never to a two-letter command.
const AFTER_COMBO_S: f64 = 0.3;

fn combo_id() -> egui::Id {
    egui::Id::new("shell.last_combo")
}

fn after_combo(ctx: &egui::Context, now: f64) -> bool {
    ctx.data(|d| d.get_temp::<f64>(combo_id())).is_some_and(|t| now - t < AFTER_COMBO_S)
}

/// The text of a key press, or the next press.
fn typed(e: &egui::Event) -> bool {
    matches!(e, egui::Event::Text(_) | egui::Event::Key { pressed: true, .. })
}

fn one_letter(e: &egui::Event) -> bool {
    matches!(e, egui::Event::Text(t) if t.chars().count() == 1)
}

/// `text` is the letter of the key press `press`: the same latin letter by layout or by place, or
/// a letter of another script. A digit, a sign or a separator never is.
fn letter_of(press: &egui::Event, text: &egui::Event) -> bool {
    let (egui::Event::Key { key, physical_key, .. }, egui::Event::Text(t)) = (press, text) else { return false };
    let mut it = t.chars();
    let (Some(c), None) = (it.next(), it.next()) else { return false };
    let same = |k: egui::Key| k.name().chars().eq(c.to_uppercase());
    c.is_alphabetic() && (!c.is_ascii() || same(*key) || physical_key.is_some_and(same))
}

/// A plan lower than this has no height to spare for its scale bar beside a card and a popup.
const LOW_PLAN: f32 = 480.0;
/// The card of an empty model shows its title and captions from this height on.
const TIGHT_CARD: f32 = 256.0;
/// Below this height of the canvas the whole card with its heading does not fit.
const FULL_CARD: f32 = 340.0;
/// What that card always keeps, its one row and the links: a message over the popup may be tall.
const ROW_CARD: f32 = 82.0;
/// The narrowest plan that takes the popup of a newer version, then cut to its title.
const POPUP_MIN_W: f32 = 232.0;

impl EditorApp {
    pub fn new(ed: Editor, rs: Option<&RenderState>, backend: String) -> Self {
        #[cfg(test)]
        crate::layout_contract::own_folder();
        let rooms3d = Prefs::read().rooms_3d;
        Self::with_rooms(ed, rs, backend, rooms3d)
    }

    /// `saved`: the settings text of the last visit, as a browser keeps it.
    pub fn with_saved(ed: Editor, rs: Option<&RenderState>, backend: String, saved: Option<&str>) -> Self {
        let Some(prefs) = saved.map(Prefs::parse) else { return Self::new(ed, rs, backend) };
        let mut app = Self::with_rooms(ed, rs, backend, prefs.rooms_3d);
        app.prefs = prefs;
        app
    }

    /// `rooms3d`: the saved preference is part of what the first scene is composed and keyed by;
    /// applied by the first frame instead it would count as another view and drop the pages.
    pub(crate) fn with_rooms(mut ed: Editor, rs: Option<&RenderState>, backend: String, rooms3d: bool) -> Self {
        #[cfg(test)]
        crate::layout_contract::own_folder();
        ed.set_mode(crate::wall_tool::Mode::Select);
        crate::clip_tools::reset();
        let mut e3 = crate::edit3d::Edit3d::default();
        e3.cache.inst.enable();
        // the scene the view file holds follows the style the first frame draws in
        let style = crate::gfx_ui::opening_style(&ed);
        ed.rooms3d_pref = rooms3d;
        ed.big.plants_fine = style == ddc_render::VisualStyle::Realistic;
        let first = crate::open::viewcache::first_scene(&mut ed, &mut e3.cache);
        let (scene, e3_ext) = (first.scene, first.targets);
        // the first 3D frame takes a cached scene as it is instead of composing it again
        let parts = first.parts;
        let opening = (first.cached && first.paged.is_none()).then(|| {
            let stamp = crate::open::viewcache::stamp(&ed);
            crate::open::viewcache::Opening::new(stamp, scene.clone(), e3_ext.clone(), parts)
        });
        e3.set_ext(e3_ext);
        if let Some(rs) = rs {
            install_renderer(rs, &scene);
        }
        let mut sh = Shell::new(Theme::new(ddc_ui::Mode::Light, Density::Compact), crate::start_lang());
        sh.ribbon.available = Some(WIRED.iter().map(|s| s.to_string()).collect());
        let keys2 = ddc_ui::shortcuts2::Keymap::load(&sh.reg, crate::gfx::data_dir().as_deref());
        let mut app = Self {
            keys2,
            opening,
            paged: first.paged,
            view_write: first.writing,
            warm: None,
            seq: Default::default(),
            late_text: None,
            typed_save: None,
            field_left: false,
            input_frames: Default::default(),
            hint: None,
            handlers: Default::default(),
            autosave: Default::default(),
            web_keep: None,
            autosave_open: false,
            recover: None,
            blocking: None,
            sel_flags: [true, false, false],
            sbar: Default::default(),
            quick: Default::default(),
            src: Default::default(),
            links: Default::default(),
            project_ui: Default::default(),
            open: Default::default(),
            save: Default::default(),
            data: Default::default(),
            collab: Default::default(),
            erp_page: Default::default(),
            erp_tab: Default::default(),
            #[cfg(feature = "link")]
            erp_revs: Default::default(),
            #[cfg(feature = "link")]
            erp_progress: Default::default(),
            #[cfg(feature = "link")]
            erp_element: Default::default(),
            #[cfg(feature = "link")]
            erp: Default::default(),
            // the first scene was built before providers were registered: the frame will rebuild it
            scene_rev: u64::MAX,
            scene_prev: 0,
            scene_links: 0,
            host_base: None,
            scene_shown: None,
            scene_vis: Default::default(),
            ed,
            plan: PlanView::default(),
            view: {
                let mut v = Viewport::new();
                v.nav.style = style;
                v.e3 = e3;
                v
            },
            view3d: false,
            sh,
            backend,
            scene,
            reveal: None,
            reveal_pack: None,
            reveal_boot: None,
            reveal_job: None,
            reveal_motion: None,
            // the folder scan waits for the second frame; unit tests read the list at once
            bridges: if cfg!(test) { crate::import::Bridges::load() } else { crate::import::Bridges::pending() },
            import_open: false,
            drawing_form: Default::default(),
            import_path: String::new(),
            import_job: None,
            export_job: None,
            slow: Default::default(),
            import_flow: Default::default(),
            big: Default::default(),
            chrome: Default::default(),
            dev_key: String::new(),
            dev_pending: None,
            last_status: None,
            prefs: Prefs::default(),
            settings_open: false,
            welcome_closed: false,
            layouts: workspace::presets(),
            table: Default::default(),
            table_copy: false,
            table_paste: None,
            section: None,
            tabs: vec![],
            sview: Default::default(),
            panes: Default::default(),
            clash: Default::default(),
            mep_browser: Default::default(),
            pointcloud: Default::default(),
            hvac_values: Default::default(),
            joint_calc: Default::default(),
            country_values: Default::default(),
            circuit_edit: Default::default(),
            level_edit: None,
            warnings_open: false,
            warnings: ((u64::MAX, 0), vec![]),
            warn_uniq: vec![],
            warn_labels: Default::default(),
            warn_bg: Default::default(),
            roof_pass: Default::default(),
            warn_serial: 0,
            warn_seen: 0,
            warn_file: false,
            faults: Default::default(),
            model_state: Default::default(),
            level_totals: vec![],
            totals_all: true,
            xlsx: None,
            xlsx_job: None,
            xlsx_load: None,
            xlsx_offer: false,
            xlsx_card: None,
            xlsx_cell_notes: Vec::new(),
            xlsx_over: None,
            xlsx_loss: None,
            xlsx_undo: None,
            xlsx_scope: None,
            wall_edit: None,
            curtain_edit: None,
            discrete_gpu: discrete_gpu(rs),
            layout: "classic".into(),
            layout_prev: None,
            plan_by_shape: Vec::new(),
            settings_page: 0,
            force_chooser: false,
        };
        app.prefs.rooms_3d = rooms3d;
        for r in REGISTER {
            r(&mut app);
        }
        // the start model is on disk or empty: its load revision is no edit a snapshot owes
        if !app.ed.is_dirty() {
            app.autosave.mark_clean(app.ed.revision);
        }
        // the tool the app starts with is not a "fresh start": leave the view alone
        app.quick.tool_was = crate::quick::defaults::tool_key(&app.ed);
        app
    }

    /// Tool module command: appears enabled in the ribbon and is executed by `h`.
    pub fn register_command(&mut self, id: &str, h: Handler) {
        self.handlers.insert(id.to_string(), h);
        if let Some(a) = &mut self.sh.ribbon.available {
            a.insert(id.to_string());
        }
    }

    /// Read bundle for `path` (source re-import): folder and signature keys.
    pub(crate) fn trust_store(&self) -> ddc_io::bridge::TrustStore {
        self.bridges.trust.clone()
    }

    pub(crate) fn bridge_for(
        &self,
        path: &std::path::Path,
    ) -> Option<(std::path::PathBuf, ddc_io::bridge::TrustStore)> {
        let entries = crate::import::entries(&self.bridges.list);
        let dir = crate::import::entry_for(&entries, path)?.dir.clone()?;
        Some((dir, self.bridges.trust.clone()))
    }

    /// Selection category for the contextual tab: (key, label).
    pub fn selection_category(&self) -> Option<(String, String)> {
        let k = crate::selection::category(&self.ed, *self.ed.selection.first()?);
        Some((k.to_string(), self.sh.cat.t(&crate::selection::name_key(k))))
    }

    /// Step hint of the current tool (if the module did not set its own).
    pub fn tool_hint(&self) -> Option<(&'static str, &'static str)> {
        let ed = &self.ed;
        let step = |started: bool| if started { "next" } else { "first" };
        // a mass command drives the plan in polyline mode: its own hint, not the wall's
        if let Some(t) = &ed.mass {
            if t.asks_side() {
                return Some(("mass.form", "side"));
            }
            return Some((t.cmd.id(), t.step()));
        }
        if let Some(h) = crate::topo::hint_pair(ed) {
            return Some(h);
        }
        if let Some(t) = ed.section_tool() {
            return Some(("section", step(t.a.is_some())));
        }
        if let Some(m) = &ed.sketch {
            return Some(("sketch", m.draw.key()));
        }
        if ed.opening_mode {
            return Some(("opening", "place"));
        }
        if let Some(t) = ed.model_tool() {
            return Some(t.hint_of());
        }
        if let Some(s) = crate::annot_text::armed_step() {
            return Some(("annot_text", s));
        }
        // tools that say their step elsewhere: the wall mode under them is not what a click does
        if crate::roof_edge_tools::armed_command(ed).is_some() || crate::solid_tools::armed_command(ed).is_some() {
            return None;
        }
        let started = !ed.wall_draft().points.is_empty();
        match ed.wall_mode() {
            Mode::PickLine => Some(crate::line_pick::hint(&ed.tool)),
            Mode::Polyline if ed.tool.curtain => Some(("curtain", step(started))),
            Mode::Polyline => Some(("wall", step(started))),
            Mode::Rect => Some(("rect", step(started))),
            Mode::Select => Some(("select", "idle")),
        }
    }

    /// The (tool, step) whose `hint.<tool>.<step>` line is on screen now: a plan tool's own step,
    /// else the editor's. The status bar and the hint card both read it.
    pub fn step_hint(&self) -> Option<(String, String)> {
        let level = || self.typed_view().level_tool.then(|| ("level".to_string(), "place".to_string()));
        let own = self.typed_view().shift_hint().or_else(|| self.plan.b.hint(&self.ed)).or_else(level);
        own.or_else(|| self.tool_hint().map(|(t, s)| (t.to_string(), s.to_string())))
    }

    /// The step line in the UI language; None when the step has no text (a gap the tests report).
    pub fn step_hint_text(&self) -> Option<String> {
        let k = self.step_hint_key()?;
        Some(self.sh.cat.t(&k)).filter(|x| *x != k)
    }

    /// Key of the step line. A tool of the 3D view goes before the idle plan tool under it.
    pub(crate) fn step_hint_key(&self) -> Option<String> {
        self.sees_3d().then(|| self.view.e3.step_key()).flatten().or_else(|| self.step_hint().map(|(t, s)| hint_key(&t, &s)))
    }

    /// Command of the current tool (ribbon highlight).
    pub fn active_command(&self) -> Option<&'static str> {
        use crate::interact::{sessions, Scope};
        let ed = &self.ed;
        // a 3D tool survives a switch to the plan; only the 3D view runs it
        if let Some(c) = self.view3d.then(|| self.view.e3.tool.command()).flatten() {
            return Some(c);
        }
        // a tool session names its command; a sketch is not the wall tool under it
        let scoped = match *ed.ix.scope() {
            _ if sessions::view3d::running(ed) => None,
            Scope::Moving { op } if sessions::modify::running(ed) => Some(op.command()),
            Scope::Drafting { tool, .. } | Scope::Placing { tool } if tool.0 != "sketch" => Some(tool.0),
            _ => None,
        };
        if scoped.is_some() {
            return scoped;
        }
        if let Some((tool, _)) = self.section_at().and_then(|_| self.typed_view().shift_hint()) {
            return Some(if tool == "copy" { "mod.copy" } else { "mod.move" });
        }
        // the plan view's annotation tools are not a session yet
        self.plan_command().or_else(|| self.level_view().is_some_and(|v| v.level_tool).then_some("arch.level"))
    }

    /// Command of the tool the plan's own lane runs.
    fn plan_command(&self) -> Option<&'static str> {
        if let Some(d) = &self.plan.b.dim {
            use crate::modify_tools::dims::DimMode;
            return Some(match d.mode {
                DimMode::Linear => "ann.dim",
                DimMode::Angular => "ann.dim_angular",
                DimMode::Radial => "ann.dim_radial",
            });
        }
        if self.plan.b.dist.is_some() {
            return Some("mod.distribute");
        }
        if self.plan.b.mt.is_some() {
            return Some("mod.match_type");
        }
        if let Some(t) = &self.plan.b.ann {
            return Some(match t.mode {
                crate::modify_tools::tags::AnnMode::Tag => "ann.tag",
                crate::modify_tools::tags::AnnMode::Number => "ann.number",
            });
        }
        if let Some(m) = &self.plan.b.ms {
            use crate::edit3d::measure_saved::Mode;
            return Some(match m.mode {
                Mode::Clear => "ann.measure_gap",
                Mode::Angle => "ann.measure_angle",
                Mode::Area => "ann.measure_area",
                _ => "ann.measure_distance",
            });
        }
        None
    }

    /// The section in work with its view: the active pane (its slot), else the main view.
    fn section_at(&self) -> Option<(Option<usize>, i64)> {
        match self.panes.on {
            true => self.panes.active_view().map(|id| (Some(self.panes.active), id)),
            false => self.section.filter(|_| !self.view3d).map(|id| (None, id)),
        }
    }

    /// The view "Level" works in: a section or elevation, no saved plan.
    fn level_view(&self) -> Option<&crate::section_view::SectionView> {
        let v = match self.section_at()?.0 {
            Some(i) => &self.panes.sviews()[i],
            None => &self.sview,
        };
        v.plan_level.is_none().then_some(v)
    }

    /// The section view whose tools read the typed keys: the one in the active pane, else the main one.
    pub(crate) fn typed_view(&self) -> &crate::section_view::SectionView {
        self.level_view().unwrap_or(&self.sview)
    }

    /// The drawing state of the section in work.
    pub(crate) fn section_view_mut(&mut self) -> Option<&mut crate::section_view::SectionView> {
        Some(match self.section_at()?.0 {
            Some(i) => &mut self.panes.sviews_mut()[i],
            None => &mut self.sview,
        })
    }

    /// Starts "Level" in the section in work; false: none is.
    pub(crate) fn start_level_tool(&mut self) -> bool {
        let Some((pane, id)) = self.section_at().filter(|_| self.level_view().is_some()) else {
            return false;
        };
        let v = match pane {
            Some(i) => &mut self.panes.sviews_mut()[i],
            None => &mut self.sview,
        };
        (v.level_tool, v.level_tool_at) = (true, Some(id));
        v.level_text.clear();
        true
    }

    pub(crate) fn label(&self, id: &str) -> String {
        self.sh
            .reg
            .get(id)
            .map(|c| self.sh.cat.t(&c.label_key()))
            .unwrap_or_else(|| id.to_string())
    }

    /// Tooltip: name and shortcuts, if any.
    pub fn tip(&self, id: &str) -> String {
        let name = self.label(id);
        // chords first, then the typed code the person has for it (as the palette shows)
        let mut keys: Vec<String> = self.sh.reg.get(id).map(|c| c.shortcuts.clone()).unwrap_or_default();
        keys.extend(self.keys2.seq_of(id).map(str::to_string));
        match ddc_ui::commands::os_keys(&keys.join(" / ")) {
            s if !s.is_empty() => format!("{name}  ·  {s}"),
            _ => name,
        }
    }

    /// Run a command by id; returns false for commands the editor does not implement yet.
    /// "Level" lives only in the section where it was enabled.
    pub(crate) fn sync_level_tool(&mut self) {
        let at = self.section_at();
        let panes = self.panes.sviews_mut().iter_mut().enumerate().map(|(i, v)| (Some(i), v));
        for (pane, v) in panes.chain([(None, &mut self.sview)]) {
            let here = at.filter(|a| a.0 == pane).map(|a| a.1);
            v.level_tool &= here.is_some() && v.level_tool_at == here;
            v.keep_shift(here);
        }
    }

    pub fn run(&mut self, id: &str) -> bool {
        if self.defer_step(id) {
            return true;
        }
        self.run_as(id, |app| app.run_cmd(id))
    }

    /// The tool of command `id` runs. The structural wall is the wall tool, which has one name.
    pub(super) fn is_running(&self, id: &str) -> bool {
        self.active_command() == Some(if id == "str.wall" { "arch.wall" } else { id })
    }

    /// Runs `act` as the command `id` would run: the scope follows and the entry it wrote is
    /// offered for Undo. For actions that take arguments and so are not registry handlers.
    pub(crate) fn run_as(&mut self, id: &str, act: impl FnOnce(&mut Self) -> bool) -> bool {
        // no command reads or writes the stand-in of a model an Apply holds
        if crate::ai::apply_job::away() {
            return false;
        }
        let pushes = self.ed.pushes;
        let before = self.watched(id).then(|| cmd_effect::probe(self));
        let was_active = self.is_running(self.sh.reg.resolve(id));
        let drawn = self.ed.drawn_walls();
        let ok = act(self);
        if let Some(k) = drawn {
            self.ed.build_kept(k);
        }
        if ok && matches!(self.sh.reg.resolve(id), "arch.wall" | "str.wall") {
            self.ed.tool.picked = true;
        }
        // the command may have armed a tool: the scope (and the lit command) follows now
        crate::interact::Interaction::refresh(&mut self.ed);
        self.reveal_tool_tab(id);
        if ok {
            self.tool_pressed(id);
            self.explain_no_effect(id, before.as_ref(), was_active);
            self.warn_unseen(id, was_active);
        }
        // the entry this command wrote while running; its toast may offer Undo for it alone
        if let Some(e) = self.ed.entry_since(pushes) {
            self.quick.ran = Some((self.sh.reg.resolve(id).to_string(), e));
        }
        ok
    }

    /// The button of a tool was pressed: `quick::defaults::follow` looks again for a view over it,
    /// and the tool before it ends, whichever view ran it.
    fn tool_pressed(&mut self, id: &str) {
        use crate::interact::Scope;
        let id = Some(self.sh.reg.resolve(id));
        let of_plan = self.plan_command().or_else(crate::annot_text::armed_command);
        let of_3d = self.view.e3.tool.command();
        if of_plan == id && of_3d.is_some() && of_3d != id {
            self.view.e3.set_tool(crate::edit3d::Tool::Select);
        }
        // a tool of the lane empties the scope when it starts: a scope here is a newer tool
        let newer = matches!(*self.ed.ix.scope(), Scope::Drafting { .. } | Scope::Placing { .. });
        if self.plan.b.active() && (newer || self.view3d && of_3d.is_some() && of_3d == id && of_plan != id) {
            self.plan.b.drop_tools();
        }
        if self.active_command() == id {
            self.quick.cmd_was = None;
        }
    }

    /// A tool started from the palette, a shortcut or the command line shows its own ribbon tab,
    /// so the strip never sits on Architecture while a structure, MEP or annotation tool runs.
    fn reveal_tool_tab(&mut self, id: &str) {
        let id = self.sh.reg.resolve(id).to_string();
        if self.active_command() != Some(id.as_str()) || self.sh.ribbon.tab == ddc_ui::widgets::ribbon::CTX_TAB {
            return;
        }
        // a button of the tab on screen runs it (Grid on Structure): the user stays there
        let here = |c: &ddc_ui::Command| {
            self.sh.reg.resolve(&c.id) == id || c.variants.iter().any(|v| self.sh.reg.resolve(v) == id)
        };
        if self.sh.reg.on_tab(&self.sh.ribbon.tab).into_iter().any(here) {
            return;
        }
        if let Some(t) = self.sh.reg.get(&id).and_then(|c| c.tab.clone()) {
            if t != self.sh.ribbon.tab {
                let known = self.sh.reg.tabs();
                self.sh.ribbon.set_tab(&t, &known);
            }
        }
    }

    fn run_cmd(&mut self, id: &str) -> bool {
        let id = self.sh.reg.resolve(id).to_string();
        let id = id.as_str();
        // also by one that has nothing to do and returns early
        self.view.nav.late.drop_waiting();
        if let Some(why) = crate::web_files::off(id) {
            self.ed.status = Some(self.sh.cat.t(why));
            return true;
        }
        if let Some(views) = crate::view_cmds::not_here(self, id) {
            let msg = crate::tr("view_cmds.not_here", &[("name", &self.label(id)), ("views", &views)]);
            self.ed.say(crate::status::Severity::Refusal, msg);
            return true;
        }
        // any other command clears "Level"; zoom and the palette do not change the view
        if !(id == "arch.level" || id == "app.palette" || id.starts_with("view.zoom")) {
            self.sview.level_tool = false;
            self.panes.sviews_mut().iter_mut().for_each(|v| v.level_tool = false);
        }
        // a copy taken back or a zoom leaves Move and Copy of a section running; after another level
        // the section itself ends them and says so
        if !(matches!(id, "app.palette" | "edit.undo" | "edit.redo" | "view.level_up" | "view.level_down") || id.starts_with("view.zoom")) {
            self.sview.keep_shift(None);
            self.panes.sviews_mut().iter_mut().for_each(|v| v.keep_shift(None));
        }
        // a command from anywhere closes the ribbon band shown over the canvas
        if id != fold::CMD_RIBBON {
            self.sh.ribbon.peek = false;
            self.chrome.fold.reveal = false;
        }
        if id == "edit.undo" && crate::ai::ui::draft_badge::undo_rejects() {
            return self.run_cmd("ai.reject");
        }
        // pressed again behind a section or a sheet: the tool goes on where it draws, in 3D or the plan
        let active = self.active_command();
        let running = active == Some(if id == "str.wall" { "arch.wall" } else { id })
            || self.ed.model_tool().is_some_and(|t| t.kind.commands().contains(&id));
        if running && crate::quick::defaults::behind_a_view(self, active.unwrap_or(id)) {
            crate::quick::defaults::bring_forward(self);
            return true;
        }
        if let Some(why) = cmd_effect::idle(self, id) {
            self.ed.say(crate::status::Severity::Info, why);
            self.sh.palette.note_used(id);
            return true;
        }
        if self.refused_hidden_3d(id) || self.put_off_3d(id) {
            self.sh.palette.note_used(id);
            return true;
        }
        looks_ui::note_before(self, id);
        if let Some(h) = self.handlers.get(id).copied() {
            crate::roof_edge_tools::reset();
            h(self);
            self.sh.palette.note_used(id);
            return true;
        }
        let ed = &mut self.ed;
        match id {
            "app.palette" => {
                if self.sh.palette.open || !ui_kit::modal_up() {
                    self.sh.palette.toggle();
                }
            }
            "arch.wall" | "str.wall" => ed.set_mode(Mode::Polyline),
            "arch.wall_room" => ed.set_mode(Mode::Rect),
            "arch.door" => ed.start_opening(OpeningType::door()),
            "arch.curtain_wall" => ed.start_curtain(),
            "arch.window" => ed.start_opening(OpeningType::window()),
            "edit.undo" => {
                ed.undo();
                self.plan.drawings.sync_undo(ed);
            }
            "edit.redo" => {
                ed.redo();
                self.plan.drawings.sync_undo(ed);
            }
            "mod.delete" => {
                if self.ed.selection.is_empty() && !self.view3d {
                    self.ed.say(crate::status::Severity::Info, crate::tr("clip.nothing_selected", &[]));
                }
                crate::view_gfx_ui::delete_visible(self);
            }
            "edit.select_all" => {
                ed.selection = ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
            }
            "view.plan" | "view.plan_here" => {
                // the view under an AI tab is not on screen: asking for it leaves the tab
                if !crate::ai::ui::modes::left_tab()
                    && !self.view3d
                    && self.section.is_none()
                    && (!self.panes.on || matches!(self.panes.active_src(), Src::Plan(_)))
                    && crate::sheet_view::active().is_none()
                    && crate::drafting_view::active().is_none()
                {
                    ed.say(crate::status::Severity::Info, self.sh.cat.t("cmd_buttons.plan.already"));
                }
                self.show_plan();
            }
            "view.3d" => {
                if !crate::ai::ui::modes::left_tab()
                    && self.view3d
                    && self.section.is_none()
                    && crate::sheet_view::active().is_none()
                    && crate::drafting_view::active().is_none()
                {
                    ed.say(crate::status::Severity::Info, self.sh.cat.t("cmd_buttons.v3d.already"));
                }
                self.show_3d();
                self.section = None;
            }
            "view.section" | "arch.section" => {
                ed.start_section();
                self.show_plan();
            }
            "view.elevation" => {
                ed.add_compass();
            }
            "mgr.level" => self.start_level_edit(None),
            "mgr.level_rename" => self.start_level_edit(Some(self.ed.level)),
            "mgr.level_delete" => {
                let id = ed.level;
                ed.delete_level(id);
            }
            "view.level_up" | "view.level_down" => {
                ed.step_level(if id == "view.level_up" { 1 } else { -1 });
                // the other level has its own extent: frame it, and again once the pane is drawn
                self.plan.fit(ed);
                self.plan.fit_if_cut = true;
            }
            "view.underlay" => {
                ed.toggle_underlay();
                let key = if !ed.underlay_on {
                    "cmd_buttons.underlay.off"
                } else if ed.underlay.is_empty() {
                    "cmd_buttons.underlay.none"
                } else {
                    "cmd_buttons.underlay.on"
                };
                let msg = self.sh.cat.t(key);
                self.sh.toasts.push(Level::Info, msg, None);
            }
            "view.section_box" => {
                // what is selected now, not what the 3D view last showed
                let mut sel = self.view.sel_cache.ranges(&self.ed).to_vec();
                if sel.is_empty() {
                    sel.extend(self.ed.highlight());
                }
                let own = crate::view3d::cut_box(self, &sel);
                let all = self.scene.focus.or(self.scene.bounds);
                let on = self.view.section_box.is_some();
                if own.or(all).is_none() && !on {
                    self.ed.say(crate::status::Severity::Info, self.sh.cat.t("empty.v3d_model.title"));
                }
                if !(on && self.view.nav.late.away) {
                    self.view.change_cut(|v| v.switch_box(own, all));
                } else if own.is_some() {
                    // a box out of sight is not switched off unseen: it goes round the selection
                    self.view.change_cut(|v| {
                        (v.section_box, v.nav.level_view) = (None, None);
                        v.toggle_section_box(own);
                    });
                }
                self.show_3d();
                self.section = None;
            }
            "view.warnings" => self.warnings_open = !self.warnings_open,
            "view.next" => self.next_tab(),
            "view.close" => {
                self.close_open_tab();
            }
            "view.zoom_fit" => {
                if self.view3d && self.section.is_none() && self.scene.bounds.is_none() {
                    self.ed.say(crate::status::Severity::Info, self.sh.cat.t("empty.v3d_model.title"));
                }
                self.plan.fit(&self.ed);
                self.view.fit_asked();
                self.sview.refit();
                crate::sheet_view::refit();
                crate::drafting_view::refit();
            }
            // the whole project's units change only by the dialog's OK, never by the press
            "mgr.units" => crate::units_win::open(ed),
            "mgr.autosave" => self.autosave_open = !self.autosave_open,
            "mgr.settings" => {
                self.settings_open = true;
                self.settings_page = 0;
            }
            "mgr.snaps" => self.snap_settings(),
            "ui.layout.settings" => self.open_settings(1),
            // the literal, not `chrome::LAYOUT_BACK`: the stub check reads the ids in this match
            "ui.layout.back" => {
                let was = self.layout.clone();
                if let Some(prev) = self.layout_prev.clone() {
                    self.set_layout(&prev);
                }
                self.say_layout_same(&was);
            }
            "ui.layout.next" | "ui.layout.prev" => {
                let ids = workspace::PRESET_IDS;
                let i = ids.iter().position(|x| *x == self.layout).unwrap_or(0);
                let n = ids.len();
                let j = if id == "ui.layout.next" {
                    (i + 1) % n
                } else {
                    (i + n - 1) % n
                };
                let was = self.layout.clone();
                self.set_layout(ids[j]);
                self.say_layout_same(&was);
            }
            _ if id.starts_with("ui.layout.set.") => {
                let key = workspace::parse_layout_value(&id["ui.layout.set.".len()..]);
                let was = self.layout.clone();
                if let Some(k) = key {
                    self.set_layout(&k);
                }
                self.say_layout_same(&was);
            }
            "mgr.import_cad" => self.import_open = true,
            "edit.copy"
                if self.workspace().docks.iter().any(|d| {
                    d.panel == PanelId::DataTable && d.side != workspace::Side::Hidden
                }) || matches!(
                    self.workspace().views,
                    workspace::ViewArrangement::ModelTable { .. }
                ) =>
            {
                self.table_copy = true
            }
            _ => {
                let name = self.label(id);
                let msg = self.sh.cat.tf("unavailable.unavailable", &[("name", name.as_str())]);
                self.sh.toasts.push(Level::Warning, msg, None);
                return false;
            }
        }
        if id != "app.palette" {
            self.sh.palette.note_used(id);
        }
        true
    }

    /// The plan of the current level on screen, over whatever was open.
    pub(crate) fn show_plan(&mut self) {
        crate::sheet_view::deactivate();
        crate::drafting_view::deactivate();
        self.view3d = false;
        self.section = None;
        if self.panes.on {
            self.panes.check(&self.ed);
            self.panes.focus(Src::Plan(self.ed.level));
        }
    }

    /// The 3D view on screen: a sheet or a drafting view would keep covering it.
    pub(crate) fn show_3d(&mut self) {
        crate::sheet_view::deactivate();
        crate::drafting_view::deactivate();
        self.view3d = true;
        if self.panes.on {
            self.panes.focus(Src::D3(self.panes.main));
            // the pane's style is what the next frame draws with: a style just picked goes to it
            if let Some(i) = self.panes.main_pane() {
                self.panes.panes[i].style = self.view.nav.style;
            }
        }
    }

    /// Open a section/elevation view in a tab of the main view.
    pub fn open_view(&mut self, id: i64) {
        if self.ed.view_spec(id).is_none() {
            return;
        }
        if !self.tabs.contains(&id) {
            self.tabs.push(id);
        }
        crate::sheet_view::deactivate();
        crate::drafting_view::deactivate();
        self.section = Some(id);
        self.view3d = false;
        if self.panes.on {
            self.panes.focus(Src::View(id));
        }
    }

    /// The full 3D view is what is drawn: no sheet or drafting view over it, no other active pane.
    pub(crate) fn sees_3d(&self) -> bool {
        self.view3d
            && crate::sheet_view::active().is_none()
            && crate::drafting_view::active().is_none()
            && (!self.panes.on || matches!(self.panes.active_src(), crate::view_panes::Src::D3(_)))
    }

    /// Brings up the view a tool draws in: the 3D view, or the plan of the active level.
    pub(crate) fn show_tool_view(&mut self, in_3d: bool) {
        use crate::view_panes::Src;
        crate::sheet_view::deactivate();
        crate::drafting_view::deactivate();
        if self.panes.on {
            self.panes.focus(if in_3d { Src::D3(self.panes.main) } else { Src::Plan(self.ed.level) });
        }
        self.view3d = in_3d;
        if !in_3d && !crate::view_cmds::section_beside_plan(self) {
            self.section = None;
        }
    }

    /// Close a view tab; the neighbouring tab or the plan becomes active.
    pub fn close_view(&mut self, id: i64) {
        let k = self.tabs.iter().position(|t| *t == id);
        self.tabs.retain(|t| *t != id);
        if self.section == Some(id) {
            self.section = k.and_then(|k| self.tabs.get(k.saturating_sub(1)).copied());
        }
    }

    /// Ctrl/Alt/F-key shortcuts from the command registry. Plain keys stay with the canvas tools.
    pub(crate) fn shortcuts(&mut self, ctx: &egui::Context) {
        self.ed.drop_left_values();
        // texture images: decoded when a realistic view appears, reread when a file changed
        if crate::mat_tex::sync(&self.ed) {
            ctx.request_repaint();
        }
        // what was really drawn last frame: a rail or a folded pane must not take F6
        let (browser_shown, props_shown) = self.chrome.dock.take_shown();
        let panes = [
            browser_shown,
            true,
            props_shown,
            self.prefs.ai_panel_open,
        ];
        let now = ctx.input(|i| i.time);
        // a two-letter command counts from its presses, however late a busy machine shows them
        let mut pressed = std::mem::take(&mut self.input_frames.letters).into_iter();
        let mut pressed_at = |c: char| pressed.find(|p| p.0 == c).and_then(|p| p.1).map_or(now, |s| now - s);
        self.save_waiting(ctx);
        if self.modal_up() {
            pane_focus::apply(ctx, panes, true);
            return;
        }
        crate::family_editor::grab_keys(ctx);
        let typing = crate::shell::pane_focus::keys_taken(ctx);
        // a window the person works in keeps the keys that would act on the model behind it
        let windowed = matches!(ui_kit::key_owner(ctx), ui_kit::KeyOwner::Window(_) | ui_kit::KeyOwner::Modal);
        let events = ctx.input(|i| i.events.clone());
        let times: Vec<f64> =
            events.iter().map(|e| crate::key_times::letter(e).map_or(now, &mut pressed_at)).collect();
        // the second letter may be in this frame, pressed in time
        let first = self.seq.pending();
        if self.seq.tick(times.iter().copied().fold(now, f64::min)).is_some() {
            self.sh.echo.clear();
            // F starts codes too (FE edits the family): alone on a door or window it turns the hand
            if first == Some('F') && crate::grips_opening::flippable(&self.ed) {
                self.run("edit.flip_hand");
            }
        }
        if self.seq.pending().is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        for (n, ev) in events.iter().cloned().enumerate() {
            let egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                repeat: false,
                modifiers,
            } = ev
            else {
                continue;
            };
            // Ctrl+A while a dimension is typed belongs to the value, not to the model behind it
            if key == egui::Key::A
                && modifiers.command
                && (crate::sel_dims::typing().is_some() || self.ed.grip.typing.is_some())
            {
                continue;
            }
            let fkey = key.name().starts_with('F') && key.name().len() > 1;
            if !(modifiers.command || modifiers.alt || fkey) {
                // B with a draft shown is the Before hold; the plan card may hold A/R/J/K
                let ghost_b = crate::ai::ghost::holds_key(
                    key,
                    crate::ai::preview::rev() != 0 && !crate::ai::preview::compare_shown(),
                );
                let held = ghost_b || crate::ai::ui::review_keys_live();
                // the Shift chords menus show (flip a door's facing or hand) act on a selected
                // opening; otherwise Shift only types the code in capitals, as menus print it
                // `300mm` may come in one frame: the digits before this letter are not read yet
                let digit = |e: &egui::Event| matches!(e, egui::Event::Text(t) if t.chars().any(|c| c.is_ascii_digit()));
                let level = self.typed_view();
                let in_value = self.ed.typing_value()
                    || level.typing_value()
                    || ((self.ed.takes_value() || level.takes_value()) && events[..n].iter().any(digit));
                let shift_chord = modifiers.shift
                    && !typing
                    && !in_value
                    && !windowed
                    && self.seq.pending().is_none()
                    && self.ed.selection.iter().any(|s| matches!(s, crate::editor::Sel::Opening(_)))
                    && crate::quick::chord(self, key, modifiers).is_some();
                if shift_chord {
                    if let Some(id) = crate::quick::chord(self, key, modifiers) {
                        self.run(&id);
                    }
                } else if !typing && !windowed && self.seq_ready() && !in_value && !held && !after_combo(ctx, now) {
                    if self.seq_key(physical_key.unwrap_or(key), times[n]) {
                        self.drop_letters(ctx, &events, n);
                    }
                }
                continue;
            }
            ctx.data_mut(|d| d.insert_temp(combo_id(), now));
            // the schedule grid's focus is not a text field: Ctrl/Alt/F-key commands still run
            let text = typing && !crate::schedule::ui::grid_focused(ctx);
            // Ctrl+J folds the assistant from its own input; other text fields keep the key
            let ask = text
                && crate::ai::ui::card::holds_focus(ctx)
                && crate::quick::chord(self, key, modifiers).as_deref() == Some("ai.ask");
            if text && !ask && !ddc_ui::shell::passes_while_typing(key, modifiers) {
                if let Some(id) = crate::quick::chord(self, key, modifiers).filter(|id| typed_save::takes_field(id)) {
                    self.save_after_field(ctx, id);
                }
                continue;
            }
            // one owner of Ctrl+F per frame: the browser's search field while that pane is active
            if pane_focus::browser_ctrl_f(ctx, key, modifiers) {
                continue;
            }
            if let Some(id) = crate::quick::chord(self, key, modifiers) {
                let undo = matches!(id.as_str(), "edit.undo" | "edit.redo");
                if windowed && !undo && (id.starts_with("edit.") || id.starts_with("mod.")) {
                    continue;
                }
                self.run(&id);
            }
        }
        pane_focus::apply(ctx, panes, false);
    }

    /// A window that demands a choice is open (project prompt or notice, blocking model error,
    /// recovery): global shortcuts wait, the window's own Esc/Enter keep working.
    pub(crate) fn modal_up(&self) -> bool {
        self.project_ui.modal() || self.blocking.is_some() || self.recover.is_some()
    }

    /// Two-letter input only while no tool owns plain letters and no window is modal.
    fn seq_ready(&self) -> bool {
        let ed = &self.ed;
        !ed.tool_armed()
            && !ed.opening_mode
            && ed.section_tool().is_none()
            // the shape-edit elevation box takes letters (unit suffixes such as "300 mm")
            && ed.shape.is_none()
            && !self.sh.palette.open
            && !self.modal_up()
            && self.quick.keys_ui.capture.is_none()
    }

    /// `true` when the letter completed a command.
    fn seq_key(&mut self, key: egui::Key, now: f64) -> bool {
        use ddc_ui::shortcuts2::SeqEvent;
        match self.seq.key(&self.keys2, key, now) {
            Some(SeqEvent::Pending(c)) => self.sh.echo = format!("{c}…"),
            Some(SeqEvent::Fired(id)) => {
                self.sh.echo.clear();
                self.run(&id);
                return true;
            }
            Some(SeqEvent::NoMatch(m)) => {
                self.sh.echo = format!("{m} ?");
                let t = ddc_ui::shortcuts2::unknown_message(&self.sh.cat, &self.keys2, &m);
                self.sh.toasts.push(ddc_ui::notify::Level::Info, t, None);
            }
            Some(SeqEvent::Timeout) | None => {}
        }
        false
    }

    /// The letters of a command are not for the tool it armed: the canvas reads the text of this
    /// frame after the shortcuts, and the A of WA switched the wall to an arc. `n` is the last press.
    /// A desktop sends the press before its text, a browser with the canvas in focus after it.
    fn drop_letters(&mut self, ctx: &egui::Context, events: &[egui::Event], n: usize) {
        let text_first = matches!(events.iter().find(|e| typed(e)), Some(egui::Event::Text(_)));
        let came = text_first && events[..n].iter().rev().find(|e| typed(e)).is_some_and(|e| letter_of(&events[n], e));
        let next = events[n + 1..].iter().position(typed).map(|k| n + 1 + k).filter(|_| !came);
        let last = next.filter(|&k| letter_of(&events[n], &events[k])).unwrap_or(n);
        let up = events[n + 1..].iter().any(|e| matches!(e, egui::Event::Key { pressed: false, .. }));
        self.late_text = (!came && next.is_none() && !up).then(|| events[n].clone());
        let keep = events.iter().enumerate().filter(|(k, e)| *k > last || !one_letter(e));
        let keep: Vec<_> = keep.map(|(_, e)| e.clone()).collect();
        ctx.input_mut(|i| i.events = keep);
    }

    /// A press and its text can be two events of a page, on a slow one in two frames. Only the
    /// next frame is looked at, and only up to another press or the release of the key.
    fn late_letter(&mut self, ctx: &egui::Context) {
        if ctx.current_pass_index() > 0 {
            return;
        }
        let Some(press) = self.late_text.take() else { return };
        ctx.input_mut(|i| {
            let first = i.events.iter().position(|e| matches!(e, egui::Event::Text(_) | egui::Event::Key { .. }));
            if let Some(n) = first.filter(|&n| letter_of(&press, &i.events[n])) {
                i.events.remove(n);
            }
        });
    }

    /// Status bar (`status_bar`): drawing aids and cursor · step hint · view and save state.
    pub(super) fn status_line(&mut self, ui: &mut egui::Ui) {
        status_bar::show(self, ui);
    }

    /// Any job that replaces or feeds the model is running: a second one must not start.
    /// Same rule as the open/import/save gate: one definition in `open::jobs`.
    pub fn io_busy(&self) -> bool {
        crate::open::jobs(self).running()
    }

    fn poll_import(&mut self, ctx: &egui::Context) {
        if let Some(j) = &mut self.import_job {
            match j.poll() {
                Some(Ok(frames)) => {
                    let input = j.input.clone();
                    self.import_job = None;
                    let r = self.ed.apply_import(&input, frames);
                    self.import_finished(&input, r, false);
                }
                Some(Err(e)) => {
                    let input = j.input.clone();
                    let cancelled = j.cancel.load(std::sync::atomic::Ordering::Relaxed);
                    self.import_job = None;
                    self.import_finished(&input, Err(e), cancelled);
                }
                None => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
    }

    /// One frame of the whole window. `rs` uploads the 3D scene when it changes.
    pub fn ui(&mut self, ctx: &egui::Context, rs: Option<&RenderState>) {
        // an Apply holds the model on its worker: nothing else may read or write it meanwhile
        if crate::ai::apply_job::frame(self, ctx) {
            return;
        }
        self.ed.model.keep_reads();
        self.late_letter(ctx);
        crate::quick::note_typing(self, ctx);
        ddc_ui::commands::set_mac(ctx.os() == egui::os::OperatingSystem::Mac);
        crate::view_gfx_ui::mat_swatch::pump(ctx, rs);
        #[cfg(feature = "gui")]
        if let Some(r) = rs.and_then(|rs| rs.renderer.read().callback_resources.get::<ddc_render::Renderer>().map(ddc_render::Renderer::unlit)) {
            // the renderer reports after the paint: a changed list needs one more frame to be drawn
            if self.view.unlit != r {
                ctx.request_repaint();
            }
            self.view.unlit = r;
        }
        self.sync_level_tool();
        crate::set_ui_lang(self.sh.cat.lang);
        if self.chrome.full != self.chrome.full_sent {
            self.chrome.full_sent = self.chrome.full;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.chrome.full));
        }
        self.resolve_theme(ctx);
        let ws = self.workspace();
        self.sh.theme.density = match ddc_ui::looks::density_of(&self.prefs.density) {
            Some(d) => d,
            None => match workspace::resolve_density(&ws, None) {
                workspace::LayoutDensity::Comfortable => Density::Comfortable,
                _ => Density::Compact,
            },
        };
        self.sh.theme.radius_scale = ws.tokens.radius_scale;
        self.sh.ribbon.band_extra = ddc_ui::widgets::ribbon::band_extra(&self.sh.theme);
        self.apply_look();
        looks_ui::say_same(self, ctx);
        if !self.sh.theme.apply(ctx) {
            return;
        }
        self.bridges.tick();
        self.sync_mode_layout(ctx);
        if let Some(l) = self.chrome.settings.apply_layout.take() {
            self.apply_mode_layout(ctx, &l);
        }
        if let Some(n) = self.chrome.settings.use_layout.take() {
            self.mode_layout_use(ctx, &n);
        }
        ddc_ui::z::begin(ctx);
        // asked before any key is read: the Esc that ends a tool is not the one that closes the table
        let nothing_runs = self.nothing_runs(ctx);
        self.mode_keys(ctx);
        let overlay = self.sh.palette.open || self.quick.menu.is_some() || self.chrome.mode.open;
        ui_kit::keys_frame_begin(ctx, overlay);
        self.poll_import(ctx);
        slow_step::frame(self, ctx);
        #[cfg(feature = "gui")]
        if let Some(rs) = rs {
            crate::later_renderer::poll(rs);
        }
        tasks_ui::frame(self, ctx, overlay);
        crate::bigfile::frame(self, ctx);
        self.handle_drops(ctx);
        if std::mem::take(&mut self.chrome.settings.reset_panels) {
            self.panels_reset(ctx);
        }
        if self.chrome.start.open {
            self.start_frame(ctx);
            load_win::window(self, ctx);
            ddc_ui::z::settle(ctx);
            return;
        }
        crate::nav_keys::frame(self, ctx);
        crate::edit3d::pre_input(self, ctx);
        if let Some(cmd) = crate::edit_here::take(ctx) {
            // this command is a toggle: the third click of a quick run must not close the panel
            if !(cmd == "mod.curtain_edit" && self.curtain_edit.is_some()) {
                self.run(cmd);
            }
        }
        if let Some(id) = crate::edit_here::take_view(ctx) {
            self.open_view(id);
        }
        if crate::plan_view::take_go3d(ctx) {
            self.run("view.3d");
        }
        if crate::plan_view::take_describe(ctx) {
            crate::ai::ui::open_panel(self);
        }
        self.shortcuts(ctx);
        self.clean_screen_esc(ctx);
        if nothing_runs {
            self.table_esc(ctx);
        }
        crate::clip_tools::frame(self, ctx);
        crate::units_win::frame(self, ctx);
        crate::family_inplace::frame(self, ctx);
        crate::family_part_ask::frame(self, ctx);
        crate::ai::pump(self, ctx);
        self.autosave_tick(ctx);
        let cat = self.selection_category();
        self.sh.ribbon.set_context(cat);
        self.sync_caps_block();
        crate::view_back::sync(self);
        crate::erp_tab::sync(self);
        // a form over the canvas is modal: the plan takes no click or drag until it is closed
        crate::plan_view::lock_canvas(ctx, self.level_edit.is_some());
        let other_view = self.view3d || crate::sheet_view::active().is_some();
        crate::drafting_view::follow(self.view3d, self.section, self.ed.level);
        let drafting = crate::drafting_view::current(&self.ed)
            .filter(|_| crate::sheet_view::active().is_none());
        match drafting {
            Some(d) => crate::annot_text::sync_drafting(&mut self.ed, d),
            None => crate::annot_text::sync_view(&mut self.ed, other_view, self.section),
        }
        if self.autosave_open {
            self.autosave_window(ctx);
        }
        if self.import_open {
            self.import_window(ctx);
        }
        if self.settings_open {
            self.settings_window(ctx);
        }
        self.onboarding_window(ctx);
        if self.level_edit.is_some() {
            self.level_window(ctx);
        }
        crate::roof_edge_ui::ui(self, ctx);
        crate::rebar_ui::ui(self, ctx);
        crate::comp_host_ui::ui(self, ctx);
        crate::level_ask::ui(self, ctx);
        self.watch_finite(ctx);
        self.refresh_warnings();
        roof_pass::step(self, ctx);
        if let Some(d) = self.warn_bg.wake() {
            ctx.request_repaint_after(d);
        }
        self.refresh_faults();
        self.poll_model_state(ctx);
        if self.warnings_open {
            self.warnings_window(ctx);
        }
        if self.xlsx.is_some() {
            self.xlsx_window(ctx);
        }
        self.xlsx_job_ui(ctx);
        self.xlsx_load_ui(ctx);
        crate::edit_bind::windows(self, ctx);
        if self.clash.open {
            self.clash_window(ctx);
        }
        self.drawing_windows(ctx);
        crate::topo::window(self, ctx);
        crate::mep_browser::window(self, ctx);
        crate::pointcloud::window(self, ctx);
        crate::hvac_values::window(self, ctx);
        crate::country_values::window(self, ctx);
        crate::circuit_edit::window(self, ctx);
        crate::mesh_tools::window(self, ctx);
        crate::source_ui::frame(self, ctx);
        crate::links_ui::frame(self, ctx);
        crate::data_ui::frame(self, ctx);
        crate::collab::frame(self, ctx);
        #[cfg(feature = "link")]
        crate::link::panel::frame(self, ctx);
        #[cfg(feature = "link")]
        crate::erp_revisions::frame(self, ctx);
        #[cfg(feature = "link")]
        crate::erp_progress::frame(self, ctx);
        #[cfg(feature = "link")]
        crate::erp_element::frame(self, ctx);
        crate::erp_panel::frame(self, ctx);
        crate::erp_tab::frame(self, ctx);
        crate::ui_kit::say_refusals(ctx, &mut self.ed);
        if self.settle_doubt(ctx) {
            self.status_to_toast();
        }
        let t = tokens(&self.sh.theme);
        let d = self.sh.theme.d();
        let wc = self.sh.theme.ribbon_class(ctx.screen_rect().width());
        let pl = workspace::arrange(&ws, ctx.screen_rect(), &self.sh.theme.tokens.breakpoint);
        let mut fire: Vec<String> = Vec::new();
        let shown = fold::shown(&self.prefs, self.chrome.fold.clean, ctx.screen_rect().width());
        self.family_reveal(ctx);
        let p = &self.prefs;
        let folds = (p.browser_open, p.props_open || self.chrome.dock.family_open, fold::RibbonMode::of(p), p.fold);
        let sig = format!("{folds:?} {shown:?} {:?}", self.chrome.dock.peeks());
        let follow = self.chrome.fold.follow(sig, ctx.input(|i| i.time));
        self.plan.follow_chrome = follow;
        self.view.follow_chrome = follow;
        if ui_kit::dialog_just_opened(ctx) {
            self.chrome.fold.reveal = false;
            self.sh.ribbon.peek = false;
            self.quick.menu = None;
        }

        if shown.title && !self.chrome.hosted {
            self.panel_title(ctx, &mut fire);
        }
        if ws.surface == Surface::Ribbon {
            if let Some(mode) = shown.ribbon.filter(|_| self.ui_mode() == ui_mode::UiMode::Ribbon) {
                self.panel_ribbon(ctx, wc, mode, &mut fire);
            }
        }
        if matches!(ws.surface, Surface::Ribbon | Surface::Toolbar) {
            self.panel_tool_options(ctx, &t, shown.options, shown.docks, &mut fire);
        }
        crate::open::summary::frame(self, ctx);
        if ws.status {
            self.panel_status(ctx, shown.status, shown.docks);
            if shown.status {
                crate::cmdline::panel(self, ctx);
            }
        }
        crate::ai::mcp_bridge::frame(self, ctx);
        crate::ai::ui::show(self, ctx);
        self.panel_docks(ctx, &ws, &pl, &t, shown, &mut fire);
        if let Some(r) = pl.get(PanelId::DataTable).filter(|_| shown.docks) {
            self.panel_table(ctx, r.height());
        }
        // first: once its elements are deleted, "Only these" gives back what was hidden before it
        highlight::bar(self, ctx);
        crate::isolate::forget_gone(self);
        let area = self.panel_views(ctx, rs, &ws, &pl, &t, &mut fire);
        self.chrome.tasks.canvas = Some(area);
        ddc_ui::help_ctx::tag(ctx, area, "tour.canvas");
        crate::rebar_ui::note_view_area(ctx, area);
        self.chrome.fold.canvas = Some(area);
        crate::ai::ui::overlay(self, ctx, area);
        crate::ai::ui::draft_badge::run_picked(self);
        crate::ai::ui::card::frame(self, ctx, area);
        crate::quick::frame(self, ctx, area, &mut fire);
        self.panel_overlays(ctx, &ws, area, &t, &mut fire);
        self.keep_selection_visible(ctx, area);
        self.mode_surfaces(ctx, area, &mut fire);
        self.clean_screen_exit(ctx, area);
        let ru = self.sh.cat.lang == ddc_ui::Lang::Ru;
        crate::phase_ui::window(ctx, &mut self.ed, ru);
        crate::schedule::multi_ui::window(ctx, &mut self.ed, ru);
        crate::schedule::multi_ui::pump_export(self);
        self.pump_table_files(ctx);
        if self.view3d && crate::grid_set_ui::is_open() {
            crate::view_gfx_ui::noting_new_axes(&mut self.ed, |ed| crate::grid_set_ui::window(ctx, ed, ru));
        } else {
            crate::grid_set_ui::window(ctx, &mut self.ed, ru);
        }
        crate::annot_text::window(ctx, &mut self.ed, self.sh.cat.lang);
        crate::drafting_view::window(self, ctx);
        crate::params_ui::window(ctx, &mut self.ed, &mut self.sh.toasts, ru);
        crate::scope_ui::window(ctx, &mut self.ed, ru);
        crate::loads_ui::window(ctx, &self.sh.cat, &mut self.ed);
        crate::view_gfx_ui::frame(self, ctx);
        // the canvas scale chip opens the view's properties: they show with nothing selected
        if crate::view_props::take_open(ctx) {
            self.ed.selection.clear();
            self.unfold_props();
        }
        crate::range_ui::frame(self, ctx);
        crate::find_replace::frame(self, ctx);
        crate::edit3d::wp_win::frame(self, ctx);
        crate::classify_ui::frame(self, ctx);
        crate::wall_profile_ui::frame(self, ctx);
        crate::fitting_insert::frame(self, ctx);
        crate::explain_ui::frame(self, ctx);
        crate::gen_rules_ui::frame(self, ctx);
        crate::where_is::frame(self, ctx);
        crate::view_cmds::frame(self, ctx);
        crate::query_win::frame(self, ctx);
        crate::scripts_win::frame(self, ctx);
        crate::help::frame(self, ctx);
        crate::ix_card::frame(self, ctx);
        crate::update::frame(self, ctx);
        feedback_win::frame(self, ctx);
        report_win::frame(self, ctx);
        crate::issues_ui::frame(self, ctx);
        licenses_win::frame(self, ctx);
        crate::outline_cleanup::frame(self, ctx);
        self.first_run_frame(ctx);
        self.blocking_window(ctx);
        self.recover_window(ctx);
        crate::project_ui::frame(self, ctx);
        crate::save::frame(self, ctx);
        crate::file_pick::frame(self, ctx);
        tasks_ui::esc_left(self, ctx);

        // the card of an empty model needs the height in a low plan: the popup may hide the scale
        let low = self.plan.welcome && area.height() < LOW_PLAN && self.update_popup_rect(ctx).is_some();
        let edge = self.popup_edge(ctx);
        let s = &mut self.sh;
        let taken = if low { crate::foot::clickable(ctx) } else { crate::foot::rects(ctx) };
        let base = d.row + self.chrome.tasks.window_h;
        // what tells about updates stands beside an open panel, never over its buttons
        let mut screen = ctx.screen_rect();
        let mut room = screen;
        s.toasts.one_line = s.toasts.live.iter().any(|t| crate::update::is_popup(t) || crate::update::is_note(t));
        if s.toasts.one_line {
            screen.max.x = edge;
            room = egui::Rect::from_min_max(area.min, screen.max);
        }
        let stack = widgets::toasts::wanted(ctx, &s.toasts);
        let mut bottom = crate::foot::toast_base(screen, area, base, stack, &taken);
        let own = egui::Rect::from_min_max(ctx.screen_rect().min, egui::pos2(edge, ctx.screen_rect().max.y));
        let mut taken = if self.plan.welcome && area.height() < LOW_PLAN { crate::foot::clickable(ctx) } else { crate::foot::rects(ctx) };
        let button = crate::plan_view::describe_button(ctx);
        taken.extend(button);
        self.chrome.tasks.popup_base = crate::foot::toast_base(own, area, base, crate::update::POPUP_ROOM, &taken);
        // a message never lies over the question about pictures: beside it, or after the answer
        let ask = crate::ai::ui::picture_question(ctx);
        let mut keep = crate::ai::ui::card::toast_keep();
        // an open window first, its buttons stay free; the list's last entry stays the last
        let mut windows = crate::ui_kit::window_rects(ctx);
        // the lesson card is pinned to the messages' corner and is no window to the list above
        windows.extend(crate::help::tutorial::shown(ctx));
        keep.splice(0..0, windows.iter().copied());
        // nor over the key hints and the exercise card of the other corner
        let hints = ddc_ui::z::on_view_rect(ctx, egui::Id::new("ix_hint_card"));
        // nor over the field being typed in, which a refusal sends the person back to
        let field = pane_focus::text_field(ctx);
        for card in hints.into_iter().chain(crate::help::first_card::shown(ctx)).chain(field) {
            // ahead of the last entry, which stays the one that must be free
            let at = keep.len().saturating_sub(1).max(windows.len());
            keep.insert(at, card);
        }
        // no room for a whole card off a wide window: a narrow one stands beside it
        let menus = crate::ui_kit::dialog::menu_rects(ctx);
        if windows.iter().chain(&menus).any(|w| !widgets::toasts::clear_of(ctx, &s.toasts, bottom, room, &keep, *w)) {
            s.toasts.one_line = true;
        }
        // the popup alone goes above the button of the start card: its height does not follow its place
        let alone = s.toasts.one_line && s.toasts.live.len() == 1;
        let lifted = |bottom: f32, keep: &[egui::Rect]| {
            let r = widgets::toasts::place(ctx, &s.toasts, bottom, room, keep);
            let on = |b: &egui::Rect| alone && r.intersects(b.expand(crate::foot::STEP - 0.5));
            let up = |b: egui::Rect| room.bottom() - b.top();
            button.filter(on).map(up).filter(|u| room.bottom() - u - r.height() > area.top() + crate::foot::STEP).map_or(bottom, |u| u.max(bottom))
        };
        bottom = lifted(bottom, &keep);
        if let Some(r) = ask.filter(|r| !widgets::toasts::clear_of(ctx, &s.toasts, bottom, room, &keep, *r)) {
            keep.insert(0, r);
            bottom = lifted(bottom, &keep);
        }
        // nor over an open menu, whose clicks it would take: beside it, or once it is closed
        for m in &menus {
            if !widgets::toasts::clear_of(ctx, &s.toasts, bottom, room, &keep, *m) {
                keep.insert(0, *m);
                bottom = lifted(bottom, &keep);
            }
        }
        let on_menu = menus.iter().any(|m| !widgets::toasts::clear_of(ctx, &s.toasts, bottom, room, &keep, *m));
        self.chrome.tasks.toast_base = bottom;
        let no_room = ask.is_some_and(|r| !widgets::toasts::clear_of(ctx, &s.toasts, bottom, room, &keep, r));
        crate::ai::ui::errors_before_question(ctx, &s.toasts, no_room);
        // while that question is open the popup and the note wait rather than lie over a start card
        let news = s.toasts.live.iter().all(|t| crate::update::is_popup(t) || crate::update::is_note(t));
        let on_card = ask.is_some() && news && !s.toasts.live.is_empty() && {
            let r = widgets::toasts::place(ctx, &s.toasts, bottom, room, &keep);
            crate::plan_view::start_cards(ctx).iter().any(|c| r.intersects(*c))
        };
        // toasts are notes to the person at the screen, never part of a picture
        let clicked = if crate::ai::render_off::capturing() {
            s.toasts.live.clear();
            None
        } else if crate::ai::session::shot_pending() {
            // the window is shot for the assistant: the toasts stay, out of this one frame
            None
        } else if no_room || on_card || on_menu {
            widgets::toasts::hold(ctx);
            None
        } else {
            widgets::toasts::show_clear(ctx, &s.theme, &s.cat, &mut s.toasts, bottom, room, &keep)
        };
        let entry = s.toasts.fired_entry.take();
        match clicked.as_deref() {
            Some(ddc_ui::notify::HISTORY_CMD) => status_bar::open_messages(ctx),
            Some(crate::ai::pin_toast::CMD) => crate::ai::pin_toast::fire(self),
            Some(crate::mass_left::CMD) => crate::mass_left::fire(self),
            Some(c @ (crate::group_notes::OWN | crate::group_notes::TAKE_IN)) => crate::group_notes::fire(self, c),
            Some(tasks_ui::STOP_CMD) => tasks_ui::stop_offered(self),
            Some(c) if c.starts_with(crate::update::CMD_PREFIX) => {
                crate::update::fire(self, c);
            }
            Some(c) if ddc_ui::notify::STEP_CMDS.contains(&c) => {
                // never a plain Ctrl+Z: that would take back whatever edit is on top now
                if let Some(e) = entry {
                    self.view.nav.late.drop_waiting();
                    self.step_toast_entry(c == "edit.undo", e);
                }
            }
            Some(cmd) if self.sh.reg.get(cmd).is_some() => fire.push(cmd.to_string()),
            _ => {}
        }
        crate::query::palette_feed(self, ctx);
        let s = &mut self.sh;
        widgets::focus_ring(ctx, &s.theme);
        if s.palette.open {
            s.palette.live = s.ribbon.available.clone();
        }
        if let Some(id) = s.palette.show(ctx, &s.theme, &s.cat, &s.reg, &mut s.icons) {
            fire.push(id);
        }
        ddc_ui::z::settle(ctx);
        // the picked type first, then the element on what is selected
        let hosts = match &self.sh.ribbon.picked_type {
            Some((cmd, _)) if crate::tools::structx::on_hosts(cmd) => {
                std::mem::take(&mut self.ed.selection)
            }
            _ => vec![],
        };
        for id in fire {
            if !crate::query::palette_pick(self, &id) {
                self.run(&id);
            }
        }
        // a type picked in a caret menu applies after its tool started: starting resets the type
        if let Some((cmd, id)) = self.sh.ribbon.picked_type.take() {
            self.ribbon_type_picked(&cmd, id, &hosts);
        }
        self.ribbon_types_sync(ctx);
        // an open or import started by a command this frame shows its window in this frame
        load_win::window(self, ctx);
    }

    /// The right edge of the room of the popup and the note about updates: that of the plan beside an open panel, else the window's.
    pub(crate) fn popup_edge(&self, ctx: &egui::Context) -> f32 {
        let right = ctx.screen_rect().right();
        let plan = self.chrome.fold.canvas.filter(|_| !self.chrome.start.open);
        plan.filter(|p| right - p.right() > 1.5 * fold::RAIL_W && p.width() > POPUP_MIN_W).map_or(right, |p| p.right())
    }

    /// Where the popup of a newer version stands, while it does.
    fn update_popup_rect(&self, ctx: &egui::Context) -> Option<egui::Rect> {
        let up = self.sh.toasts.live.iter().any(crate::update::is_popup);
        up.then(|| ctx.memory(|m| m.area_rect(egui::Id::new("ddc.toasts")))).flatten()
    }

    /// First run / empty model: welcome card over the plan — new, open, import, recent files
    /// and the keys worth knowing. Disappears with the first wall or any action.
    pub(crate) fn welcome(
        &mut self,
        ctx: &egui::Context,
        area: egui::Rect,
        fire: &mut Vec<String>,
    ) {
        let ed = &self.ed;
        let show = !(self.welcome_closed
            || self.chooser_visible()
            || self.view3d
            || self.chrome.fold.clean
            || has_content(ed)
            || ed.opening_mode
            || ed.sketch.is_some()
            || ed.shape.is_some()
            || ed.model_tool().is_some()
            // a wall tool that is on without a pick leaves the card; one the user picked hides it
            || self.active_command().is_some_and(|c| c != "arch.wall" || ed.tool.picked)
            || !ed.chain().is_empty()
            || crate::open::jobs(self).busy()
            || self.import_open
            // the assistant is open: the person chose to start by asking, not by the card
            || crate::ai::ui::panel_shown()
            || self.plan.drawings.import_open
            || self.plan.drawings.has_pending());
        // an Esc that just left a tool is not the card's
        let was = self.plan.welcome;
        // the plan's own hint card stays hidden under the first-run chooser too
        self.plan.welcome = show || self.chooser_visible();
        if !show {
            return;
        }
        // Esc dismisses the card for good; an open menu draws alone, the card waits under it
        let free = !crate::shell::pane_focus::keys_taken(ctx) && ctx.memory(|m| m.top_modal_layer().is_none());
        if free && was && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.welcome_closed = true;
            self.plan.welcome = self.chooser_visible();
            return;
        }
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        // an open window (settings, recovery, a job) owns the screen: the card waits for it
        let card = egui::Id::new("ddc.welcome");
        let last = ctx.memory(|m| m.area_rect(card)).unwrap_or(area);
        if crate::ui_kit::window_over(ctx, last) {
            return;
        }
        // a press on the canvas beside the card dismisses it for good and still reaches the tool
        let pressed = ctx.input(|i| {
            i.pointer
                .press_origin()
                .filter(|_| i.pointer.button_pressed(egui::PointerButton::Primary))
        });
        let popup = self.update_popup_rect(ctx);
        if pressed.is_some_and(|p| area.contains(p) && !last.contains(p) && !popup.is_some_and(|r| r.contains(p))) {
            self.welcome_closed = true;
            self.plan.welcome = self.chooser_visible();
            return;
        }
        let th = &self.sh.theme;
        let w = 600.0f32.min(area.width() - 24.0);
        if w < 320.0 {
            return;
        }
        // the card ends above the popup of a newer version: none of its buttons is covered
        let mut room = area;
        if let Some(p) = popup.filter(|p| p.intersects(area)) {
            if p.left() < area.center().x + w / 2.0 && p.right() > area.center().x - w / 2.0 {
                room.max.y = (p.top() - ddc_ui::theme::space::SM).max(area.top() + ROW_CARD).min(area.bottom());
            }
        }
        // too low for its text: the buttons alone, in one row
        // also on a low window: the heading gives way before the recent files and keys do
        let tight = room.height() < FULL_CARD || (room.height() < area.height() && room.height() < TIGHT_CARD);
        let pad = if tight { 6.0f32 } else { 24.0 };
        let cat = &self.sh.cat;
        let rtl = cat.lang.is_rtl();
        // shaped before layout: the end-of-pass net keeps the width of the unjoined letters
        let shaped = |s: &str| ddc_ui::rtl::display_for(s, rtl).into_owned();
        let tile = |id: &str| {
            let c = self.sh.reg.get(id);
            let keys = c
                .map(|c| {
                    c.shortcuts
                        .first()
                        .cloned()
                        .or(c.mnemonic.as_deref().map(mnemonic_keys))
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            (
                id.to_string(),
                c.map(|c| c.icon.clone()).unwrap_or_default(),
                keys,
            )
        };
        // "New model" opens the start screen: units and template, then a real project
        let mut new_tile = tile("file.new");
        new_tile.0 = "ui.start".into();
        let tiles = [
            // the start page's words: one name for each action wherever it is offered
            (new_tile, cat.t("start.new"), cat.t("welcome.new_sub")),
            (tile("file.open"), cat.t("start.open"), cat.t("welcome.open_sub")),
            (
                tile("mgr.import_cad"),
                cat.t("welcome.import"),
                import_formats(self.bridge_for(std::path::Path::new("a.rvt")).is_some(), ddc_io::dxf::DWG_SUPPORTED),
            ),
        ];
        let lead = cat.t("welcome.lead");
        let (tutorial, start_wall) = (cat.t("welcome.tutorial"), cat.t("welcome.wall"));
        let (recent_title, recent_empty) = (cat.t("welcome.recent"), cat.t("welcome.recent_empty"));
        let hints = [
            ("Ctrl+K", cat.t("welcome.k_all")),
            ("W A", cat.t("welcome.k_wall")),
            ("W R", cat.t("welcome.k_room")),
            ("Ctrl+0", cat.t("welcome.k_fit")),
        ];
        let recent = self.prefs.recent.clone();
        let mut close = false;
        let shown = egui::Area::new(egui::Id::new("ddc.welcome"))
            .order(egui::Order::Middle)
            .fade_in(false)
            .fixed_pos(egui::pos2(
                (area.center().x - w / 2.0).round(),
                (room.top() + (room.height() * 0.14).clamp(24.0, 120.0)).round(),
            ))
            // on a low window the card moves up, then scrolls: the bars round the canvas stay free
            .constrain_to(room)
            .show(ctx, |ui| {
                use crate::ui_kit::KitScroll as _;
                let max_h = (room.height() - 2.0 * (pad + 1.0)).max(0.0);
                egui::Frame::new()
                    .fill(th.c("bg.elevated"))
                    .stroke(egui::Stroke::new(1.0, th.c("border.overlay")))
                    .corner_radius(th.radius("lg"))
                    .shadow(th.shadow(3))
                    .inner_margin(egui::Margin::same(pad as i8))
                    .show(ui, |ui| {
                        ui.set_width(w - 2.0 * pad);
                        let scroll = egui::ScrollArea::vertical()
                            .max_height(max_h)
                            .min_scrolled_height(max_h);
                        // read right to left, lines start on the right and rows run from there
                        let side = if rtl { egui::Align::Max } else { egui::Align::Min };
                        scroll.kit_show(ui, |ui| ui.with_layout(egui::Layout::top_down(side), |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            if !tight {
                                ui.label(
                                    RichText::new(crate::brand::PRODUCT)
                                        .font(th.font(Role::Heading))
                                        .color(th.c("text.primary")),
                                );
                                ui.add_space(4.0);
                                widgets::text::state_label(ui, &lead, th.font(Role::Body), th.c("text.secondary"));
                                ui.add_space(16.0);
                            }
                            let gap = 8.0;
                            let tw = (ui.available_width() - 2.0 * gap) / 3.0;
                            // a caption wraps inside its tile; the tiles share one height
                            let subs: Vec<_> = tiles
                                .iter()
                                .map(|(_, _, sub)| {
                                    let (font, color) = (th.font(Role::Caption), th.c("text.secondary"));
                                    let width = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), color).size().x;
                                    let text = match rtl {
                                        true => ddc_ui::rtl::display_wrapped(sub, true, tw - 24.0, width),
                                        false => sub.clone(),
                                    };
                                    let mut job = egui::text::LayoutJob::simple(text, font.clone(), color, tw - 24.0);
                                    job.halign = side;
                                    ui.painter().layout_job(job)
                                })
                                .collect();
                            let sub_h = subs.iter().map(|g| g.size().y).fold(0.0, f32::max);
                            let tile_h = if tight { 40.0 } else { (64.0 + sub_h + 12.0).max(88.0) };
                            // a caption of two lines takes its line from the gaps below: the card
                            // keeps its size and covers no more of the plan
                            let spare = if tight { 1.0 } else { ((tile_h - 88.0) / 18.0).min(1.0) };
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for (((id, icon, keys), title, hint), sub) in tiles.iter().zip(subs) {
                                    let (r, resp) = ui.allocate_exact_size(
                                        egui::vec2(tw, tile_h),
                                        egui::Sense::click(),
                                    );
                                    let t = ui.ctx().animate_bool_with_time(
                                        resp.id,
                                        resp.hovered(),
                                        ui.style().animation_time,
                                    );
                                    let border =
                                        th.c("border.subtle").lerp_to_gamma(th.c("accent"), t * 0.8);
                                    ui.painter().rect(
                                        r,
                                        th.radius("md"),
                                        th.hover_fill().gamma_multiply(t),
                                        egui::Stroke::new(1.0, border),
                                        egui::StrokeKind::Inside,
                                    );
                                    let px = ddc_ui::theme::icon_size::MD;
                                    let ic = egui::Rect::from_min_size(
                                        r.min + egui::vec2(12.0, if tight { (tile_h - px) / 2.0 } else { 12.0 }),
                                        egui::Vec2::splat(px),
                                    );
                                    let ic = ddc_ui::widgets::ribbon::mirror(rtl, r, ic);
                                    self.sh.icons.paint(ui, icon, px as u32, ic, th.c("accent"));
                                    let beside = if tight { px + 8.0 } else { 0.0 };
                                    // ordered for the card's own language, then cut as `widgets::elide` cuts
                                    let fmt = egui::TextFormat::simple(th.font(Role::BodyStrong), th.c("text.primary"));
                                    let mut job = egui::text::LayoutJob::single_section(shaped(title), fmt);
                                    job.wrap = egui::text::TextWrapping::truncate_at_width((tw - 24.0 - beside).max(1.0));
                                    let tg = ui.painter().layout_job(job);
                                    let tx = if rtl { r.right() - 12.0 - beside - tg.size().x } else { r.left() + 12.0 + beside };
                                    let ty = if tight { ((tile_h - tg.size().y) / 2.0).round() } else { 44.0 };
                                    ui.painter().galley(
                                        egui::pos2(tx, r.top() + ty),
                                        tg,
                                        th.c("text.primary"),
                                    );
                                    // a right-aligned galley is placed by its right edge
                                    let sx = if rtl { r.right() - 12.0 } else { r.left() + 12.0 };
                                    if !tight {
                                        ui.painter().galley(
                                            egui::pos2(sx, r.top() + 64.0),
                                            sub,
                                            th.c("text.secondary"),
                                        );
                                    }
                                    let resp = if tight { resp.on_hover_text(hint.as_str()) } else { resp };
                                    if !tight && !keys.is_empty() {
                                        widgets::paint_keycaps(
                                            ui.painter(),
                                            th,
                                            egui::pos2(
                                                match rtl {
                                                    true => r.left() + 10.0 + widgets::keycaps_width(ui.painter(), th, keys),
                                                    false => r.right() - 10.0,
                                                },
                                                r.top() + 22.0,
                                            ),
                                            keys,
                                        );
                                    }
                                    if resp
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        fire.push(id.clone());
                                        close = true;
                                    }
                                }
                            });
                            ui.add_space(if tight { 4.0 } else { 12.0 - 4.0 * spare });
                            ui.horizontal(|ui| {
                                if crate::ui_kit::link_named(ui, &shaped(&tutorial), &tutorial).clicked() {
                                    fire.push("help.tutorial".into());
                                    close = true;
                                }
                                ui.label(RichText::new("·").color(th.c("text.disabled")));
                                if crate::ui_kit::link_named(ui, &shaped(&start_wall), &start_wall).clicked() {
                                    fire.push("arch.wall".into());
                                    close = true;
                                }
                            });
                            ui.add_space(16.0 - 6.0 * spare);
                            widgets::text::state_label(ui, &recent_title, th.font(Role::Caption), th.c("text.secondary"));
                            ui.add_space(6.0);
                            if recent.is_empty() {
                                widgets::text::state_label(ui, &recent_empty, th.font(Role::Body), th.c("text.disabled"));
                            }
                            for path in recent.iter().take(4) {
                                let (r, resp) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 28.0),
                                    egui::Sense::click(),
                                );
                                widgets::paint_state(ui, th, r, &resp, false);
                                welcome_recent_row(ui, th, r, path);
                                let resp = resp.on_hover_text(path.as_str());
                                if resp.clicked() {
                                    if crate::project::is_project_file(std::path::Path::new(path)) {
                                        self.project_ui.open_request = Some(path.into());
                                    } else {
                                        self.import_path = path.clone();
                                        fire.push("mgr.import_cad".into());
                                    }
                                    close = true;
                                }
                            }
                            ui.add_space(20.0 - 8.0 * spare);
                            let (r, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 1.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().hline(
                                r.x_range(),
                                r.center().y,
                                egui::Stroke::new(1.0, th.c("border.subtle")),
                            );
                            ui.add_space(12.0);
                            let (r, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 20.0),
                                egui::Sense::hover(),
                            );
                            // keycap hints, left to right
                            let mut x = r.left();
                            for (keys, what) in &hints {
                                let at = |x: f32, w: f32| {
                                    let part = egui::Rect::from_x_y_ranges(x..=x + w, r.y_range());
                                    ddc_ui::widgets::ribbon::mirror(rtl, r, part)
                                };
                                let p = ui.painter();
                                let kw = widgets::keycaps_width(p, th, keys);
                                let tg = p.layout_no_wrap(
                                    shaped(what),
                                    th.font(Role::Caption),
                                    th.c("text.secondary"),
                                );
                                let tw = tg.size().x;
                                // a hint that does not fit whole is left out, never cut
                                if x + kw + 4.0 + tw > r.right() {
                                    break;
                                }
                                widgets::paint_keycaps(p, th, egui::pos2(at(x, kw).right(), r.center().y), keys);
                                p.galley(
                                    egui::pos2(at(x + kw + 4.0, tw).left(), r.center().y - tg.size().y / 2.0),
                                    tg,
                                    th.c("text.secondary"),
                                );
                                x += kw + 4.0 + tw + 16.0;
                            }
                        }));
                    });
            });
        crate::plan_view::note_start_card(ctx, shown.response.rect);
        if close {
            self.welcome_closed = true;
        }
    }

    /// Tooltip of the title-bar undo/redo buttons: what the click will take, or that nothing is left.
    pub fn undo_redo_tip(&self, undo: bool) -> String {
        let id = if undo { "edit.undo" } else { "edit.redo" };
        let name = self.undo_redo_name(undo);
        match self.sh.reg.get(id).map(|c| ddc_ui::commands::os_keys(&c.shortcuts.join(" / "))) {
            Some(s) if !s.is_empty() => format!("{name}  ·  {s}"),
            _ => name,
        }
    }

    /// "Undo: <step>" / "Nothing to undo" (and the redo pair), for buttons and menu rows.
    pub fn undo_redo_name(&self, undo: bool) -> String {
        match self.ed.next_label(undo) {
            Some(w) => {
                let k = if undo { "undo_label.undo_what" } else { "undo_label.redo_what" };
                crate::tr(k, &[("what", w.as_str())])
            }
            None => crate::tr(if undo { "undo_label.undo_none" } else { "undo_label.redo_none" }, &[]),
        }
    }

    fn icon_cmd(&mut self, ui: &mut egui::Ui, id: &str, on: bool, enabled: bool) -> bool {
        self.icon_cmd_resp(ui, id, on, enabled).clicked()
    }

    fn icon_cmd_resp(&mut self, ui: &mut egui::Ui, id: &str, on: bool, enabled: bool) -> egui::Response {
        let tip = match id {
            "edit.undo" => self.undo_redo_tip(true),
            "edit.redo" => self.undo_redo_tip(false),
            _ => self.tip(id),
        };
        let icon = self
            .sh
            .reg
            .get(id)
            .map(|c| c.icon.clone())
            .unwrap_or_default();
        let why = match id {
            "edit.undo" => crate::tr("off_why.no_undo", &[]),
            "edit.redo" => crate::tr("off_why.no_redo", &[]),
            _ => self.sh.ribbon.blocked_reason(&self.sh.reg, id).map_or_else(|| crate::tr("off_why.pick", &[]), str::to_string),
        };
        let s = &mut self.sh;
        crate::off_why::greyed(ui, enabled, |ui| {
            widgets::icon_button_why(ui, &mut s.icons, &s.theme, &icon, on, &tip, &why)
        })
        .inner.why_text(&why)
    }

    /// System / light / dark: the preference, or the OS setting when it is «system».
    fn resolve_theme(&mut self, ctx: &egui::Context) {
        use workspace::ThemeMode;
        let user = match self.prefs.theme.as_str() {
            "dark" => ThemeMode::Dark,
            "light" => ThemeMode::Light,
            _ => ThemeMode::System,
        };
        let system = match ctx.system_theme() {
            Some(egui::Theme::Dark) => ddc_ui::Mode::Dark,
            _ => ddc_ui::Mode::Light,
        };
        self.sh.theme.mode = workspace::resolve_mode(&self.workspace(), user, system);
    }

    /// Active workspace; unknown ids (custom layouts not loaded yet) fall back to classic.
    pub fn workspace(&self) -> Workspace {
        self.layouts
            .iter()
            .find(|w| w.id == self.layout)
            .cloned()
            .or_else(|| workspace::preset(&self.layout))
            .unwrap_or_else(|| workspace::presets().remove(0))
    }

    /// Custom layouts from `workspaces.json` next to prefs.txt; a broken file is set aside.
    pub fn load_layouts(&mut self) {
        let Some(dir) = self.prefs.path.as_ref().and_then(|p| p.parent()) else {
            return;
        };
        let l = workspace::load(dir);
        self.layouts = l.all;
        if let Some(bad) = l.moved_bad {
            self.sh.toasts.push(
                Level::Warning,
                crate::tr("type_dialog.shell.layouts_bad", &[("path", bad.display().to_string().as_str())]),
                None,
            );
        }
    }

    /// At start: the saved layouts, then the layout of the command line or the one last used.
    pub fn start_layout(&mut self, argv: &[String]) {
        self.load_layouts();
        self.layout = workspace::layout_from_args(argv).unwrap_or_else(|| self.prefs.layout.clone());
    }

    /// Switch layout: only `layout` changes, so selection, tool, undo and cameras survive.
    /// A layout command that left the layout as it was says so.
    fn say_layout_same(&mut self, was: &str) {
        if self.layout == was {
            let msg = self.sh.cat.t("cmd_buttons.layout.same");
            self.sh.toasts.push(Level::Info, msg, None);
        }
    }

    pub fn set_layout(&mut self, id: &str) {
        if id == self.layout || !self.layouts.iter().any(|w| w.id == id) {
            return;
        }
        let shape = |a: &Self| std::mem::discriminant(&a.workspace().views);
        let before = shape(self);
        self.layout_prev = Some(std::mem::replace(&mut self.layout, id.to_string()));
        // another split: the plan view of each shape is kept and put back; a shape not seen yet
        // keeps the current view
        if shape(self) != before {
            let key = |d: std::mem::Discriminant<_>| format!("{d:?}");
            let (old, new) = (key(before), key(shape(self)));
            let cur = (self.plan.center, self.plan.scale);
            match self.plan_by_shape.iter_mut().find(|e| e.0 == old) {
                Some(e) => (e.1, e.2) = cur,
                None => self.plan_by_shape.push((old, cur.0, cur.1)),
            }
            if let Some(e) = self.plan_by_shape.iter().find(|e| e.0 == new) {
                (self.plan.center, self.plan.scale) = (e.1, e.2);
            }
        }
        self.sh.palette.open = false;
        if self.prefs.layout != id {
            self.prefs.layout = id.to_string();
            self.prefs.save();
        }
        self.chrome.mode.close();
        self.layout_toast();
    }

    pub fn open_settings(&mut self, page: u8) {
        self.settings_open = true;
        self.settings_page = page;
    }

    fn chooser_visible(&self) -> bool {
        self.force_chooser
    }
}

/// A mnemonic is typed letter by letter: "IC" shows as two keycaps, like "W A".
fn mnemonic_keys(m: &str) -> String {
    let letters: Vec<String> =
        m.chars().filter(|c| !c.is_whitespace()).map(String::from).collect();
    letters.join(" ")
}

/// One recent row of the welcome card: the file name, then its folder cut in the middle so
/// the whole row stays inside `r`; no folder when there is no room for a useful part.
/// An open project file or any model content: the welcome card has nothing to offer.
pub(crate) fn has_content(ed: &crate::editor::Editor) -> bool {
    ed.project.path().is_some()
        || !ed.walls.is_empty()
        || !ed.curtains.is_empty()
        || !ed.slabs.is_empty()
        || !ed.bodies.is_empty()
        || !ed.rooms.is_empty()
        || ed.model.has_solids().unwrap_or(false)
        || model_has_elements(ed)
        || crate::plan_empty::annotated(ed)
}

/// Some level holds an element; the editor's lists above hold only the active one.
pub(crate) fn model_has_elements(ed: &crate::editor::Editor) -> bool {
    crate::bigfile::first_level(&ed.model).is_some()
}

fn welcome_recent_row(ui: &egui::Ui, th: &Theme, r: egui::Rect, path: &str) {
    let pad = 8.0;
    let name = std::path::Path::new(path)
        .file_name()
        .map_or(path.to_string(), |n| n.to_string_lossy().into_owned());
    let inner = r.shrink2(egui::vec2(pad, 0.0));
    let rtl = ui.layout().prefer_right_to_left();
    let ng = widgets::elide(
        ui,
        &name,
        th.font(Role::Body),
        th.c("text.primary"),
        inner.width() * 0.6,
    );
    let name_w = ng.size().x;
    let nx = if rtl { inner.right() - name_w } else { inner.left() };
    ui.painter().galley(
        egui::pos2(nx, r.center().y - ng.size().y / 2.0),
        ng,
        th.c("text.primary"),
    );
    let room = inner.width() - name_w - 2.0 * pad;
    if room < 48.0 {
        return;
    }
    let font = th.font(Role::Caption);
    let color = th.c("text.secondary");
    let width = |s: &str| {
        let g = ui.painter().layout_no_wrap(s.to_owned(), font.clone(), color);
        g.size().x
    };
    let shown = crate::ui_kit::banner::mid_ellipsis(path, |s| width(s) <= room);
    let pg = ui.painter().layout_no_wrap(shown, font.clone(), color);
    ui.painter().galley(
        egui::pos2(if rtl { inner.left() } else { inner.right() - pg.size().x }, r.center().y - pg.size().y / 2.0),
        pg,
        color,
    );
}

/// Formats the start screen's Import tile lists: `.rvt` only while a trusted bridge module can read it.
pub(crate) fn import_formats(rvt: bool, dwg: bool) -> String {
    let mut v = Vec::new();
    if rvt {
        v.push(".rvt");
    }
    v.push(".ifc");
    if dwg {
        v.push(".dwg");
    }
    v.extend([".dxf", ".pdf", ".xlsx"]);
    v.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "gui")]
    #[test]
    fn a_kept_present_path_builds_no_culling_for_the_window_or_ai_pictures() {
        use ddc_render::Renderer;
        let Ok(rs) = crate::ai::render_off::gpu() else { return };
        let _one = crate::ai::render_off::one_picture();
        let culls = || rs.renderer.read().callback_resources.get::<Renderer>().is_some_and(Renderer::placement_culling);
        crate::gfx::keep_present_path(true);
        let _app = EditorApp::new(Editor::new_in_memory().unwrap(), Some(&rs), "offscreen".into());
        let kept = culls();
        crate::gfx::keep_present_path(false);
        assert!(!kept, "culling pipelines were built in a safe start");
        install_renderer(&rs, &ddc_render::Scene::new(vec![]));
        let off = std::env::var("DDC_PLACE_CULL").is_ok_and(|v| v == "0");
        let card = rs.adapter.get_info().device_type != wgpu::DeviceType::Cpu;
        assert_eq!(culls(), card && !off, "only a graphics card culls placements");
    }

    fn app() -> EditorApp {
        EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into())
    }

    /// The start screen promises .rvt only when a bridge module can read it, and its default
    /// bridge list has none in a release.
    #[test]
    fn start_import_tile_lists_rvt_only_with_a_module() {
        assert_eq!(import_formats(false, false), ".ifc .dxf .pdf .xlsx");
        assert_eq!(import_formats(true, true), ".rvt .ifc .dwg .dxf .pdf .xlsx");
        let mut a = app();
        a.bridges.list.clear();
        assert!(a.bridge_for(std::path::Path::new("a.rvt")).is_none());
        for lang in ddc_ui::Lang::ALL {
            let t = ddc_ui::Catalog::new(*lang).t("start.drop_formats");
            assert!(!t.contains(".rvt") && !t.contains(".rfa"), "{lang:?}: {t}");
        }
    }

    /// A model of scripted solids only (members, plates) is content: no welcome card over it.
    #[test]
    fn solids_alone_count_as_content_for_the_welcome_card() {
        use ddc_model::{SolidForm, SolidFrame, SolidSection, SolidSpec};
        let mut a = app();
        assert!(!has_content(&a.ed));
        let r = vec![ddc_geom::v2(0.0, 0.0), ddc_geom::v2(0.2, 0.0), ddc_geom::v2(0.2, 0.2), ddc_geom::v2(0.0, 0.2)];
        let s = SolidSpec {
            level: a.ed.level,
            name: "leg".into(),
            void: false,
            material: "S355".into(),
            ifc: None,
            frame: SolidFrame::default(),
            form: SolidForm::Extrusion { profile: SolidSection::polygon(r), start: 0.0, end: 6.0 },
        };
        a.ed.model.add_solid(&s).unwrap();
        assert!(has_content(&a.ed));
        // the plan counts the cut leg as drawn, so no start hint covers it either
        assert_eq!(crate::plan_empty::drawn(&a.ed), 1);
    }

    /// A new empty level in a project that has walls on another one: no start card over it, and
    /// the plan says the level is empty instead of asking for a first wall.
    #[test]
    fn an_empty_level_of_a_model_with_content_is_not_a_start() {
        let mut a = app();
        assert!(!has_content(&a.ed));
        crate::layout_contract::select_room_walls(&mut a);
        a.ed.add_level("Upper", 3.0).unwrap();
        assert!(a.ed.walls.is_empty(), "the new level is the active one and has nothing");
        assert!(has_content(&a.ed));
    }

    /// Every command the editor wires is in the registry and has a rasterizable icon.
    #[test]
    fn wired_commands_exist_with_icons() {
        let a = app();
        for id in [
            "edit.undo",
            "edit.redo",
            "view.plan",
            "view.3d",
            "arch.wall",
            "arch.door",
            "arch.window",
        ] {
            let c = a.sh.reg.get(id).unwrap_or_else(|| panic!("{id}"));
            assert!(ddc_ui::icons::source(&c.icon).is_some(), "{id}: {}", c.icon);
            assert!(!a.tip(id).is_empty());
        }
        assert!(ddc_ui::icons::source("room").is_some());
        // every wired command runs (no "not available" toast) and has a drawn icon
        for id in WIRED {
            let c = a.sh.reg.get(id).unwrap_or_else(|| panic!("{id}"));
            assert!(
                c.icon.is_empty() || ddc_ui::icons::source(&c.icon).is_some(),
                "{id}"
            );
        }
        assert!(ddc_ui::icons::source("select").is_some());
        assert!(a.tip("edit.undo").contains("Ctrl+Z"));
    }

    /// A key the tooltips advertise must run something, never toast «unavailable».
    #[test]
    fn catalog_shortcuts_all_have_handlers() {
        let a = app();
        let bad: Vec<&str> = a
            .sh
            .reg
            .all()
            .iter()
            .filter(|c| !c.shortcuts.is_empty() && !a.sh.ribbon.enabled(&a.sh.reg, &c.id))
            .map(|c| c.id.as_str())
            .collect();
        assert!(bad.is_empty(), "shortcut without a handler: {bad:?}");
    }

    /// Buttons that were greyed out although the feature exists now run.
    #[test]
    fn former_dead_buttons_are_enabled() {
        let a = app();
        for id in [
            "mod.cut_geom",
            "mod.measure",
            "view.schedule",
            "data.table",
            "data.compare",
            "view.diff",
            "mgr.snaps",
            "mgr.load",
            "view.zoom_sel",
            "panel.browser",
            "panel.properties",
            "panel.issues",
            "app.find",
            "view.maximize",
        ] {
            assert!(a.sh.ribbon.enabled(&a.sh.reg, id), "{id}");
        }
    }

    /// Whatever the palette lists on an empty or typed query can run.
    #[test]
    fn palette_rows_are_all_runnable() {
        let mut a = app();
        a.sh.palette.live = a.sh.ribbon.available.clone();
        let mut queries = vec![String::new(), "view".to_string(), "mgr".to_string()];
        queries.extend(a.sh.reg.all().iter().map(|c| a.sh.cat.t(&c.label_key())));
        for q in queries {
            a.sh.palette.query = q.clone();
            for id in a.sh.palette.rows(&a.sh.reg, &a.sh.cat) {
                assert!(a.sh.ribbon.enabled(&a.sh.reg, &id), "{id} for query {q:?}");
            }
        }
        assert!(a.sh.ribbon.enabled(&a.sh.reg, "mgr.scripts"));
        // a command without a handler stays out of the palette
        let off: Vec<String> = a
            .sh
            .reg
            .all()
            .iter()
            .map(|c| c.id.clone())
            .filter(|id| !a.sh.ribbon.enabled(&a.sh.reg, id))
            .collect();
        for id in off {
            a.sh.palette.query = a.sh.cat.t(&format!("cmd.{id}"));
            assert!(!a.sh.palette.rows(&a.sh.reg, &a.sh.cat).contains(&id), "{id}");
        }
    }

    #[test]
    fn f11_toggles_fullscreen_flag() {
        let mut a = app();
        assert!(!a.chrome.full);
        assert!(a.run("view.maximize"));
        assert!(a.chrome.full);
        assert!(a.run("view.maximize"));
        assert!(!a.chrome.full);
    }

    /// Ctrl+F no longer opens the palette (Ctrl+K does); the find window handles it.
    #[test]
    fn ctrl_f_leaves_palette_closed() {
        let mut a = app();
        assert!(a.run("app.find"));
        assert!(!a.sh.palette.open);
    }

    #[test]
    fn data_table_switches_layout() {
        let mut a = app();
        assert_eq!(a.layout, "classic");
        assert!(a.run("data.table"));
        assert_eq!(a.layout, "data");
        assert!(a.run(chrome::LAYOUT_BACK));
        assert_eq!(a.layout, "classic");
    }

    /// Next tab walks plan, 3D and the open sections round; close shuts only a view tab.
    #[test]
    fn next_and_close_walk_the_view_tabs() {
        use tab_strip::OpenTab;
        let mut a = app();
        let s = crate::editor::sec::spec_from("S1", ddc_geom::v2(0.0, 0.0), ddc_geom::v2(5.0, 0.0), None)
            .unwrap();
        let id = a.ed.add_view(&s).unwrap();
        a.open_view(id);
        assert!(a.tabs.contains(&id));
        assert_eq!(a.open_tab(), OpenTab::View(id));
        let mut seen = vec![];
        for _ in 0..3 {
            assert!(a.run("view.next"));
            seen.push(a.open_tab());
        }
        assert_eq!(seen, [OpenTab::Plan, OpenTab::D3, OpenTab::View(id)]);
        assert!(a.run("view.close"));
        assert!(!a.tabs.contains(&id));
        assert_eq!(a.open_tab(), OpenTab::Plan);
        // the plan tab has no close: nothing changes
        assert!(a.run("view.close"));
        assert_eq!(a.open_tab(), OpenTab::Plan);
    }

    /// An app with one undoable step; Ctrl+Z is fed through `shortcuts`.
    fn undo_depth_after_ctrl_z(setup: impl FnOnce(&mut EditorApp)) -> (usize, usize) {
        let mut a = app();
        let f = crate::editor::OpFn(std::sync::Arc::new(
            |m: &mut ddc_model::Model| -> Result<(), ddc_model::Error> {
                m.add_level("ZZ", 9.0)?;
                Ok(())
            },
        ));
        a.ed.run_op(f).unwrap();
        setup(&mut a);
        let before = a.ed.undo_len();
        let mods = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: Some(egui::Key::Z),
                pressed: true,
                repeat: false,
                modifiers: mods,
            }],
            modifiers: mods,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let _ = ctx.run(input, |ctx| a.shortcuts(ctx));
        (before, a.ed.undo_len())
    }

    #[test]
    fn ctrl_z_fires_without_a_blocking_window() {
        let (before, after) = undo_depth_after_ctrl_z(|_| {});
        assert!(after < before, "{before} -> {after}");
    }

    #[test]
    fn ctrl_z_ignored_while_blocking() {
        let (before, after) = undo_depth_after_ctrl_z(|a| a.block_error("x", vec![]));
        assert_eq!(before, after);
    }

    #[test]
    fn ctrl_z_ignored_while_recover() {
        let (before, after) =
            undo_depth_after_ctrl_z(|a| a.recover = Some(recover_win::Recover::default()));
        assert_eq!(before, after);
    }

    #[test]
    fn ctrl_z_ignored_while_project_notice() {
        let (before, after) = undo_depth_after_ctrl_z(|a| {
            crate::project_ui::notify_kept(a, &[std::path::PathBuf::from("dir/a.ddc")]);
        });
        assert_eq!(before, after);
    }

    #[test]
    fn letters_right_after_a_ctrl_combo_run_no_two_letter_command() {
        let mut a = app();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let key = |k, m| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m };
        frame(&mut a, &ctx, 1.0, vec![]);
        assert!(!after_combo(&ctx, 1.0), "no combo yet");
        frame(&mut a, &ctx, 1.05, vec![key(egui::Key::C, egui::Modifiers::COMMAND)]);
        assert!(after_combo(&ctx, 1.1) && after_combo(&ctx, 1.3), "letters right after Ctrl+C are held");
        assert!(!after_combo(&ctx, 1.4), "later letters are two-letter commands again");
        frame(&mut a, &ctx, 2.0, vec![key(egui::Key::W, egui::Modifiers::NONE)]);
        assert!(!after_combo(&ctx, 2.05), "a plain letter is no combo");
    }

    #[test]
    fn chords_work_after_close() {
        let mut a = app();
        assert!(!a.modal_up());
        a.block_error("x", vec![]);
        a.recover = Some(recover_win::Recover::default());
        assert!(a.modal_up());
        a.blocking = None;
        assert!(a.modal_up(), "recovery alone still blocks");
        a.recover = None;
        assert!(!a.modal_up());
    }

    #[test]
    fn run_routes_tools_and_views() {
        let mut a = app();
        assert!(a.run("arch.wall"));
        assert_eq!(a.ed.wall_mode(), Mode::Polyline);
        assert_eq!(a.active_command(), Some("arch.wall"));
        assert!(a.run("view.3d"));
        assert!(a.view3d);
        assert!(a.run("view.plan"));
        assert!(!a.view3d);
        assert!(!a.run("test.unwired"));
        assert_eq!(a.sh.toasts.live.len(), 1);
    }

    /// A wall point lands where the button went down and up, though the pointer had moved on
    /// before the frame was drawn.
    #[test]
    fn a_wall_point_is_where_it_was_clicked_in_a_long_frame() {
        let first_point = |moved_on: bool| {
            let mut a = app();
            let ctx = egui::Context::default();
            frame(&mut a, &ctx, 0.0, vec![]);
            a.run("arch.wall");
            let p = egui::pos2(600.0, 450.0);
            let button = |pressed| egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&mut a, &ctx, 0.1, vec![egui::Event::PointerMoved(p)]);
            let mut events = vec![button(true), button(false)];
            if moved_on {
                events.push(egui::Event::PointerMoved(egui::pos2(750.0, 330.0)));
            }
            let mut t = 0.2;
            loop {
                let mut raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0))),
                    time: Some(t),
                    events: std::mem::take(&mut events),
                    ..Default::default()
                };
                a.input_frames.apply(&ctx, &mut raw);
                let _ = ctx.run(raw, |c| a.ui(c, None));
                t += 0.1;
                if !a.input_frames.pending() {
                    break;
                }
            }
            a.ed.wall_draft().points.clone()
        };
        let still = first_point(false);
        assert_eq!(still.len(), 1, "{still:?}");
        assert_eq!(first_point(true), still);
    }

    fn frame(a: &mut EditorApp, ctx: &egui::Context, t: f64, ev: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1366.0, 768.0),
            )),
            time: Some(t),
            events: ev,
            ..Default::default()
        };
        let _ = ctx.run(input, |c| a.ui(c, None));
    }

    /// An untouched window asks for no frame stream: the processor rests while nothing happens.
    #[test]
    fn an_untouched_window_stops_asking_for_frames() {
        let mut a = app();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut waits = Vec::new();
        for i in 0..40 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0))),
                time: Some(1.0 + f64::from(i) * 0.5),
                ..Default::default()
            };
            let out = ctx.run(input, |c| a.ui(c, None));
            waits.push(out.viewport_output[&egui::ViewportId::ROOT].repaint_delay);
        }
        let tail = &waits[30..];
        assert!(
            tail.iter().all(|d| *d >= std::time::Duration::from_secs(1)),
            "idle frames keep asking for a repaint: {tail:?}"
        );
    }

    /// The quality ladder measures the time between frames of a drag, so they must not wait for
    /// the pointer to move.
    #[test]
    fn a_held_drag_in_3d_draws_frame_after_frame() {
        let mut a = app();
        a.view3d = true;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut t = 1.0;
        let mut step = |a: &mut EditorApp, ev: Vec<egui::Event>| {
            t += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0))),
                time: Some(t),
                events: ev,
                ..Default::default()
            };
            ctx.run(input, |c| a.ui(c, None)).viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        for _ in 0..5 {
            step(&mut a, vec![]);
        }
        // an empty model has its card in the middle of the view: the drag begins beside it
        let area = a.chrome.fold.canvas.expect("the view is drawn");
        let bare = |p: egui::Pos2| ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background);
        assert!(!bare(area.center()), "the card of an empty model");
        let from = (0..40)
            .map(|k| egui::pos2(area.left() + 20.0 + 10.0 * k as f32, area.center().y))
            .find(|p| bare(*p))
            .expect("a bare place of the view");
        let to = from + egui::vec2(80.0, 40.0);
        let press = egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        step(&mut a, vec![egui::Event::PointerMoved(from), press]);
        step(&mut a, vec![egui::Event::PointerMoved(to)]);
        let held: Vec<_> = (0..6).map(|_| step(&mut a, vec![])).collect();
        assert!(held[3..].iter().all(std::time::Duration::is_zero), "{held:?}");
    }

    /// Dragging anywhere over the strip of a single view tab, then closing the other tabs, leaves a
    /// drawn view: no panic and never an empty view area.
    #[test]
    fn dragging_the_only_tab_and_closing_others_keep_a_view() {
        let mut a = app();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        assert!(a.run("view.tabs"));
        let mut t = 1.0;
        let mut step = |a: &mut EditorApp, ev: Vec<egui::Event>| {
            t += 0.1;
            frame(a, &ctx, t, ev);
        };
        step(&mut a, vec![]);
        let at = |x: f32, y: f32| egui::pos2(x, y);
        let press = |p, down| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: down,
            modifiers: egui::Modifiers::NONE,
        };
        for y in (60..200).step_by(12) {
            for x in (0..1366).step_by(80) {
                let (from, to) = (at(x as f32, y as f32), at(x as f32 + 400.0, y as f32 + 300.0));
                step(&mut a, vec![egui::Event::PointerMoved(from), press(from, true)]);
                step(&mut a, vec![egui::Event::PointerMoved(to)]);
                step(&mut a, vec![press(to, false)]);
                let (plan, d3) = crate::view_cmds::shown_rects();
                assert!(plan.is_some() || d3.is_some(), "no view drawn after a drag at {from:?}");
            }
        }
        for cmd in ["view.close", "view.next", "view.close", "view.next"] {
            let _ = a.run(cmd);
            step(&mut a, vec![]);
            let (plan, d3) = crate::view_cmds::shown_rects();
            assert!(plan.is_some() || d3.is_some(), "no view drawn after {cmd}");
        }
    }

    #[test]
    fn toasts_are_not_kept_or_drawn_into_a_capture() {
        let mut a = app();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        a.sh.toasts.push(ddc_ui::notify::Level::Info, "a note", None);
        frame(&mut a, &ctx, 1.0, vec![]);
        assert!(!a.sh.toasts.live.is_empty(), "a toast shows on screen");
        let _on = crate::ai::render_off::CaptureGuard::on();
        frame(&mut a, &ctx, 2.0, vec![]);
        assert!(a.sh.toasts.live.is_empty(), "and is gone from a picture");
    }

    fn painted(out: &egui::FullOutput, s: &str) -> bool {
        fn has(sh: &egui::Shape, s: &str) -> bool {
            match sh {
                egui::Shape::Text(t) => t.galley.text().contains(s),
                egui::Shape::Vec(v) => v.iter().any(|x| has(x, s)),
                _ => false,
            }
        }
        out.shapes.iter().any(|c| has(&c.shape, s))
    }

    /// The assistant's picture of the window is the frame after its request: no toast is in it.
    #[test]
    fn toasts_stay_out_of_the_window_picture_for_the_assistant() {
        let mut a = app();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        a.sh.toasts.push(ddc_ui::notify::Level::Info, "a toast note", None);
        let run = |a: &mut EditorApp, t: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0))),
                time: Some(t),
                ..Default::default()
            };
            ctx.run(input, |c| a.ui(c, None))
        };
        run(&mut a, 1.0);
        assert!(painted(&run(&mut a, 1.5), "a toast note"), "a toast shows on screen");
        let _rx = crate::ai::session::queue_shot(640);
        assert!(!painted(&run(&mut a, 2.0), "a toast note"), "not in the frame shot for the assistant");
        assert!(!a.sh.toasts.live.is_empty(), "and comes back after it");
    }

    fn letter(k: egui::Key) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: Some(k),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Two letters within 800 ms run the command; a late second letter does not.
    #[test]
    fn two_letter_shortcuts_through_window() {
        let mut a = app();
        a.ed.set_mode(Mode::Select);
        let ctx = egui::Context::default();
        frame(&mut a, &ctx, 0.0, vec![]);
        frame(&mut a, &ctx, 0.1, vec![letter(egui::Key::W)]);
        assert_eq!(a.sh.echo, "W…");
        frame(&mut a, &ctx, 0.5, vec![letter(egui::Key::A)]);
        assert_eq!(a.ed.wall_mode(), Mode::Polyline);
        // a tool owns plain letters: no sequence while it runs
        frame(&mut a, &ctx, 1.0, vec![letter(egui::Key::M)]);
        assert!(a.seq.pending().is_none());
        a.ed.set_mode(Mode::Select);
        frame(&mut a, &ctx, 2.0, vec![letter(egui::Key::W)]);
        frame(&mut a, &ctx, 3.0, vec![]);
        assert!(a.sh.echo.is_empty(), "timeout clears the echo");
        frame(&mut a, &ctx, 3.1, vec![letter(egui::Key::A)]);
        assert_eq!(a.ed.wall_mode(), Mode::Select);
    }

    #[test]
    fn level_tool_exits_when_leaving_the_section() {
        let mut a = app();
        a.section = Some(7);
        assert!(a.run("arch.level") && a.sview.level_tool);
        assert!(
            a.level_edit.is_none(),
            "in a section it is the tool, not the dialog"
        );
        assert_eq!(a.active_command(), Some("arch.level"));
        // zoom does not clear the tool
        a.run("view.zoom_fit");
        assert!(a.sview.level_tool);
        // section change outside of commands (panel, tab)
        a.section = Some(8);
        a.sync_level_tool();
        assert!(!a.sview.level_tool);
        a.section = Some(7);
        a.run("arch.level");
        a.section = None;
        a.sync_level_tool();
        assert!(!a.sview.level_tool, "back to the plan");
        // another command
        a.section = Some(7);
        a.run("str.level");
        assert!(a.sview.level_tool, "same tool by the structure tab");
        a.run("arch.wall");
        assert!(!a.sview.level_tool);
        a.section = Some(7);
        a.run("arch.level");
        a.run("view.plan");
        assert!(!a.sview.level_tool);
    }

    /// Annotation and dimension tools name themselves in the option bar (not «Wall»), and a tool
    /// run from the palette shows its own ribbon tab.
    #[test]
    fn tools_name_themselves_and_show_their_tab() {
        let mut a = app();
        for (id, want) in [
            ("ann.detail", "ann.detail"),
            ("ann.text", "ann.text"),
            ("ann.cloud", "ann.cloud"),
            ("ann.dim_angular", "ann.dim_angular"),
            ("ann.dim_radial", "ann.dim_radial"),
            ("ann.dim", "ann.dim"),
        ] {
            assert!(a.run(id), "{id}");
            assert_eq!(a.active_command(), Some(want), "{id}");
            // the bar must not offer the wall type and height to a tool that has none
            assert!(crate::annot_text::armed() || a.plan.b.dim.is_some(), "{id}");
            a.ed.set_mode(Mode::Select);
            a.plan.b.dim = None;
            crate::annot_text::cancel(&mut a.ed);
        }
        let known = a.sh.reg.tabs();
        for id in ["ann.detail", "mep.fixture", "mep.duct", "str.column", "ann.dim"] {
            let Some(tab) = a.sh.reg.get(id).and_then(|c| c.tab.clone()) else {
                continue;
            };
            a.sh.ribbon.set_tab("architecture", &known);
            assert!(a.run(id), "{id}");
            assert_eq!(a.active_command(), Some(id), "{id} is the active tool");
            assert_eq!(a.sh.ribbon.tab, tab, "{id} shows its own tab");
            a.ed.set_mode(Mode::Select);
            a.plan.b.dim = None;
            crate::annot_text::cancel(&mut a.ed);
        }
    }

    /// One tool at a time: the next tool ends a tag or a dimension, and the card names the new one.
    #[test]
    fn the_next_tool_ends_the_annotation_tool_before_it() {
        for view3d in [false, true] {
            for (first, next) in [
                ("ann.tag", "ann.leader"),
                ("ann.tag", "ann.text"),
                ("ann.dim", "ann.region"),
                ("ann.number", "arch.wall"),
                ("ann.dim_angular", "arch.door"),
                ("ann.leader", "ann.tag"),
                ("ann.text", "ann.dim"),
            ] {
                let mut fresh = app();
                fresh.view3d = view3d;
                assert!(fresh.run(next), "{next}");
                let want = fresh.step_hint();
                fresh.plan.b.clear_tools(&mut fresh.ed);
                let mut a = app();
                a.view3d = view3d;
                assert!(a.run(first) && a.run(next), "{first} then {next}");
                assert_eq!(a.active_command(), Some(next), "{first} then {next}");
                assert_eq!(a.step_hint(), want, "{first} then {next}");
                assert!(want.is_some(), "{next}");
                a.plan.b.clear_tools(&mut a.ed);
                assert_eq!(a.active_command(), None, "nothing of {first} is left");
            }
        }
    }

    /// A button leaves the user on the tab it stands on, also when it is another name of a tool
    /// that has its home elsewhere.
    #[test]
    fn a_button_never_changes_the_ribbon_tab() {
        let mut other_home = vec![];
        let probe = app();
        let known = probe.sh.reg.tabs();
        for tab in ["struct", "modify", "systems", "arch"] {
            for c in probe.sh.reg.on_tab(tab) {
                let id = probe.sh.reg.resolve(&c.id);
                let home = probe.sh.reg.get(id).and_then(|c| c.tab.as_deref());
                if home != Some(tab) && home.is_some() {
                    other_home.push((tab, c.id.clone()));
                }
            }
        }
        for want in [("struct", "str.grid"), ("modify", "mod.cut_geom")] {
            assert!(other_home.iter().any(|(t, c)| (*t, c.as_str()) == want), "{want:?}: {other_home:?}");
        }
        let mut armed = 0;
        for (tab, id) in other_home {
            let mut a = app();
            a.sh.ribbon.set_tab(tab, &known);
            a.run(&id);
            assert_eq!(a.sh.ribbon.tab, tab, "{id}");
            armed += usize::from(a.active_command() == Some(a.sh.reg.resolve(&id)));
        }
        assert!(armed >= 2, "{armed} tools started");
    }

    #[test]
    fn undo_redo_name_follows_the_stacks() {
        let a = app();
        let none = crate::tr("undo_label.undo_none", &[]);
        assert_eq!(a.undo_redo_name(true), none);
        assert_eq!(a.undo_redo_name(false), crate::tr("undo_label.redo_none", &[]));
        assert!(a.undo_redo_tip(true).starts_with(&none));
    }

    #[test]
    fn aliases_handlers_and_context_tab() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut a = app();
        a.set_lang(ddc_ui::i18n::Lang::Ru);
        assert!(
            a.run("str.level"),
            "alias of arch.level; outside a section opens the dialog"
        );
        assert!(a.level_edit.is_some());
        assert!(a.run("mgr.autosave") && a.autosave_open);
        assert!(a.sh.ribbon.enabled(&a.sh.reg, "mgr.warnings"));
        // ann.tag has a handler since u3; the synthetic id never gets one outside this test
        assert!(a.sh.ribbon.enabled(&a.sh.reg, "ann.tag"));
        assert!(!a.sh.ribbon.enabled(&a.sh.reg, "test.synthetic"));
        fn tag(a: &mut EditorApp) {
            a.hint = Some(("tag".into(), "end".into()));
        }
        a.register_command("test.synthetic", tag);
        assert!(a.sh.ribbon.enabled(&a.sh.reg, "test.synthetic"));
        assert!(a.run("test.synthetic"));
        assert_eq!(a.hint.as_ref().map(|h| h.0.as_str()), Some("tag"));
        // selection opens the green «Modify | Walls» tab, clearing returns
        let ctx = egui::Context::default();
        a.level_edit = None;
        a.autosave_open = false;
        a.run("arch.wall_room");
        frame(&mut a, &ctx, 0.0, vec![]);
        let w = a.ed.walls.first().map(|w| w.id);
        if let Some(w) = w {
            a.ed.selection = vec![Sel::Wall(w)];
        } else {
            a.ed.selection = vec![Sel::Wall(1)];
        }
        frame(&mut a, &ctx, 0.1, vec![]);
        assert_eq!(a.sh.ribbon.tab, ddc_ui::widgets::ribbon::CTX_TAB);
        assert_eq!(a.sh.ribbon.context.as_ref().unwrap().1, crate::app2_fx::fx("shell_walls"));
        a.ed.selection.clear();
        frame(&mut a, &ctx, 0.2, vec![]);
        assert_ne!(a.sh.ribbon.tab, ddc_ui::widgets::ribbon::CTX_TAB);
    }

    /// Every key the sources ask the catalog for exists in ru and en (no raw keys).
    #[test]
    fn ui_keys_resolve_ru_en() {
        let a = app();
        let srcs = [
            include_str!("shell.rs"),
            include_str!("shell/warn.rs"),
            include_str!("shell/recover_win.rs"),
            include_str!("shell/start_win.rs"),
            include_str!("shell/settings_win.rs"),
            include_str!("shell/settings_win/branding.rs"),
            include_str!("shell/tasks_ui.rs"),
            include_str!("shell/dock_ui.rs"),
            include_str!("shell/tree_ux.rs"),
            include_str!("shell/prop_rows.rs"),
        ];
        let mut keys = vec![];
        for src in srcs {
            for pat in ["t(\"", "tf(\"", "plural(\""] {
                let mut parts = src.split(pat);
                let mut prev = parts.next().unwrap_or("");
                for part in parts {
                    // `from_id_salt("…")` ends in `t("` too: only whole identifiers count
                    let call = !prev.ends_with(|c: char| c.is_alphanumeric() || c == '_');
                    prev = part;
                    let k = part.split('"').next().unwrap_or("");
                    if call && k.contains('.') && !k.contains(' ') && !k.contains('{') {
                        keys.push(k.to_string());
                    }
                }
            }
        }
        assert!(keys.len() > 40, "{}", keys.len());
        let mut tools: Vec<(&str, &str)> = vec![
            ("select", "idle"),
            ("opening", "place"),
            ("section", "first"),
        ];
        for t in ["wall", "rect", "curtain"] {
            tools.push((t, "first"));
            tools.push((t, "next"));
        }
        keys.extend(tools.iter().map(|(t, s)| hint_key(t, s)));
        for k in [
            "overlap",
            "system",
            "dim_ref",
            "duplicate",
            "stair_level",
            "cut",
            "sketch",
            "other",
        ] {
            keys.push(format!("warn.kind.{k}"));
        }
        for k in ["wall", "opening", "curtain", "floor", "room", "mass"] {
            keys.push(format!("selcat.{k}"));
        }
        let c = &a.sh.cat;
        for k in keys {
            for l in [Lang::Ru, Lang::En] {
                assert!(c.table(l).contains_key(&k), "{l:?}: {k}");
            }
        }
    }

    /// Autosave of the in-memory model into the configured folder, indicator text.
    #[test]
    fn autosave_flush_and_label() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut a = app();
        a.set_lang(ddc_ui::i18n::Lang::Ru);
        let d = std::env::temp_dir().join(format!("ddc-app-as-{}", std::process::id()));
        a.prefs.autosave_dir = d.display().to_string();
        assert_eq!(a.autosave_label().0, crate::app2_fx::fx("shell_no_changes"));
        a.run("arch.wall_room");
        let p = a.flush_autosave().expect("snapshot written");
        assert!(p.exists());
        assert!(a.autosave_label().0.starts_with(&crate::app2_fx::fx("shell_saved_prefix")));
        a.prefs.autosave_dir = "Z:\\\0bad".into();
        assert!(a.flush_autosave().is_none());
        assert_eq!(
            a.autosave_label(),
            (crate::app2_fx::fx("shell_autosave_failed"), true)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Whole window, headless: palette opens on Ctrl+K and Ctrl+Shift+P; no panics on 2 frames.
    #[test]
    fn window_frames_headless_palette_shortcuts() {
        let mut a = app();
        let ctx = egui::Context::default();
        let run = |a: &mut EditorApp, ev: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1366.0, 768.0),
                )),
                events: ev,
                ..Default::default()
            };
            let _ = ctx.run(input, |c| a.ui(c, None));
        };
        let key = |k, m| egui::Event::Key {
            key: k,
            physical_key: Some(k),
            pressed: true,
            repeat: false,
            modifiers: m,
        };
        run(&mut a, vec![]);
        run(&mut a, vec![key(egui::Key::K, egui::Modifiers::COMMAND)]);
        assert!(a.sh.palette.open);
        run(&mut a, vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
        assert!(!a.sh.palette.open);
        let csp = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        run(&mut a, vec![key(egui::Key::P, csp)]);
        assert!(a.sh.palette.open);
    }

    #[test]
    fn ctrl_a_while_a_dimension_is_typed_leaves_the_selection() {
        let mut a = app();
        let t = a.ed.types[1].id;
        a.ed.model
            .add_wall(&ddc_model::WallSpec {
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                level: a.ed.level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        a.ed.reload().unwrap();
        let ctx = egui::Context::default();
        let run = |a: &mut EditorApp, ev: Vec<egui::Event>| {
            let size = egui::vec2(1280.0, 720.0);
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
            let input = egui::RawInput { screen_rect, events: ev, ..Default::default() };
            let _ = ctx.run(input, |c| a.ui(c, None));
        };
        let ctrl_a = egui::Event::Key {
            key: egui::Key::A,
            physical_key: Some(egui::Key::A),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        run(&mut a, vec![]);
        crate::sel_dims::set_typing(Some((0, "12".into())));
        run(&mut a, vec![ctrl_a.clone()]);
        assert!(a.ed.selection.is_empty(), "{:?}", a.ed.selection);
        crate::sel_dims::set_typing(None);
        // let go first: egui counts a second press of a held key as a repeat, which no shortcut takes
        let mut release = ctrl_a.clone();
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        run(&mut a, vec![release]);
        run(&mut a, vec![ctrl_a]);
        assert!(!a.ed.selection.is_empty(), "with no value typed it selects all");
    }

    /// Keyboard scenario through the window: "6000 Enter", then "<30 Enter", "3000 Enter".
    #[test]
    fn typed_length_and_angle_through_window() {
        use crate::wall_tool::Event;
        let mut a = app();
        let ctx = egui::Context::default();
        let run = |a: &mut EditorApp, ev: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                events: ev,
                ..Default::default()
            };
            let _ = ctx.run(input, |c| a.ui(c, None));
        };
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let text = |s: &str| egui::Event::Text(s.into());
        assert!(a.run("arch.wall"));
        run(&mut a, vec![]);
        a.ed.handle(Event::Click(ddc_geom::v2(0.0, 0.0)));
        run(&mut a, vec![text("6000"), enter.clone()]);
        assert_eq!(a.ed.wall_draft().points.last(), Some(&ddc_geom::v2(6.0, 0.0)));
        run(&mut a, vec![text("<30"), enter.clone()]);
        run(&mut a, vec![text("3000"), enter]);
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        run(&mut a, vec![esc]);
        assert!((wall_length(&a.ed.walls[0]) - 6.0).abs() < 1e-9);
        assert_eq!(a.ed.walls.len(), 2);
        let b = a.ed.walls[1].b;
        let r = 30f64.to_radians();
        assert!((b.x - (6.0 + 3.0 * r.cos())).abs() < 1e-6, "{b:?}");
        assert!((b.y - 3.0 * r.sin()).abs() < 1e-6, "{b:?}");
    }

    #[test]
    fn panel_toast_names_the_cell_and_model_header() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut a = app();
        a.ed.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.0)]);
        let cw = a.ed.curtains[0].id;
        a.ed.set_panel_kind(cw, 1, ddc_model::PanelKind::Window);
        let s = a.ed.status.clone().unwrap();
        assert!(s.starts_with(&crate::app2_fx::fx("shell_panel_prefix")) && s.ends_with(&crate::app2_fx::fx("shell_window_suffix")), "{s}");
    }

    /// T3: cycle 1→5→1 through hotkeys keeps selection, tool with its first point, camera,
    /// undo depth; undo after the cycle reverts the same edit. Every layout renders headless.
    #[test]
    fn layout_cycle_keeps_state() {
        use crate::wall_tool::Event;
        let mut a = app();
        let ctx = egui::Context::default();
        let run = |a: &mut EditorApp, ev: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1920.0, 1080.0),
                )),
                events: ev,
                ..Default::default()
            };
            let _ = ctx.run(input, |c| a.ui(c, None));
        };
        a.ed.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.0)]);
        a.ed.add_curtains(&[(ddc_geom::v2(0.0, 3.0), ddc_geom::v2(6.0, 3.0), 0.0)]);
        a.ed.selection = vec![Sel::Curtain(a.ed.curtains[0].id)];
        assert!(a.run("arch.wall"));
        a.ed.handle(Event::Click(ddc_geom::v2(1.0, 1.0)));
        run(&mut a, vec![]);
        let snap = |a: &EditorApp| {
            (
                a.ed.selection.clone(),
                a.ed.wall_mode(),
                a.ed.wall_draft().points.clone(),
                a.plan.center,
                a.plan.scale,
                a.ed.can_undo(),
                a.ed.curtains.len(),
            )
        };
        let before = snap(&a);
        let ca = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        // press + release, or egui reports the next press as a repeat
        let key = |k| {
            let ev = |pressed| egui::Event::Key {
                key: k,
                physical_key: Some(k),
                pressed,
                repeat: false,
                modifiers: ca,
            };
            vec![ev(true), ev(false)]
        };
        let mut seen = vec![a.layout.clone()];
        for _ in 0..5 {
            run(&mut a, key(egui::Key::L));
            run(&mut a, vec![]);
            seen.push(a.layout.clone());
            assert_eq!(snap(&a), before, "{}", a.layout);
        }
        assert_eq!(
            seen,
            ["classic", "context", "split", "focus", "data", "classic"]
        );
        run(&mut a, key(egui::Key::Num3));
        assert_eq!(a.layout, "split");
        assert!(a.run("ui.layout.set.1"));
        assert_eq!(a.layout, "classic");
        a.ed.set_mode(Mode::Select);
        a.ed.undo();
        assert_eq!(a.ed.curtains.len(), 1);
    }
}

#[cfg(test)]
mod toast_and_window_tests {
    /// Screens 1280x800 and 1366x768 at 100 and 125 %, 1920x1080 at 150 %, in points.
    #[test]
    fn a_message_never_lies_on_an_open_window() {
        for lang in [ddc_ui::i18n::Lang::En, ddc_ui::i18n::Lang::De, ddc_ui::i18n::Lang::Ar] {
            for size in [(1280.0, 800.0), (1366.0, 768.0), (1024.0, 640.0), (1093.0, 614.0), (1280.0, 720.0)] {
                let mut a = crate::layout_contract::app_in(lang);
                a.chrome.onboard.quiet = true;
                let ctx = crate::layout_contract::font_ctx();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size.0, size.1));
                let run = |a: &mut super::EditorApp| {
                    let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                    ctx.run(input, |c| a.ui(c, None))
                };
                run(&mut a);
                assert!(a.run("view.sheet"));
                for _ in 0..4 {
                    run(&mut a);
                }
                a.sh.toasts.push(ddc_ui::notify::Level::Info, "zzprobe", None);
                for _ in 0..4 {
                    run(&mut a);
                }
                let windows = crate::ui_kit::window_rects(&ctx);
                assert!(!windows.is_empty(), "{lang:?} {size:?}: no window");
                let message = ctx.memory(|m| m.area_rect(egui::Id::new("ddc.toasts"))).unwrap_or_else(|| panic!("{lang:?} {size:?}: no message"));
                for w in windows {
                    assert!(!message.intersects(w), "{lang:?} {size:?}: {message:?} lies on {w:?}");
                }
            }
        }
    }

    #[test]
    fn a_message_never_lies_on_an_open_menu() {
        for lang in [ddc_ui::i18n::Lang::En, ddc_ui::i18n::Lang::De, ddc_ui::i18n::Lang::Ar] {
            for size in [(1280.0, 720.0), (480.0, 600.0), (320.0, 600.0)] {
                let mut a = crate::layout_contract::app_in(lang);
                a.chrome.onboard.quiet = true;
                let ctx = crate::layout_contract::font_ctx();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size.0, size.1));
                let run = |a: &mut super::EditorApp| {
                    for _ in 0..4 {
                        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                        let _ = ctx.run(input, |c| a.ui(c, None));
                    }
                };
                let id = egui::Id::new("ddc.toasts");
                let message = || {
                    let layer = egui::LayerId::new(egui::Order::Tooltip, id);
                    ctx.memory(|m| m.areas().is_visible(&layer).then(|| m.area_rect(id)).flatten())
                };
                run(&mut a);
                a.sh.toasts.push(ddc_ui::notify::Level::Info, "zzprobe", None);
                run(&mut a);
                assert!(message().is_some(), "{lang:?} {size:?}: no message");
                let menu = egui::Id::new(("ddc.sb", "save")).with("popup");
                egui::Popup::open_id(&ctx, menu);
                run(&mut a);
                assert!(egui::Popup::is_id_open(&ctx, menu), "{lang:?} {size:?}: no menu");
                let m = ctx.memory(|m| m.area_rect(menu)).expect("the menu is drawn");
                if let Some(r) = message() {
                    assert!(!r.intersects(m), "{lang:?} {size:?}: {r:?} lies on {m:?}");
                }
                egui::Popup::close_all(&ctx);
                run(&mut a);
                assert!(message().is_some(), "{lang:?} {size:?}: the message did not come back");
            }
        }
    }

    #[test]
    fn a_refusal_with_no_room_beside_a_menu_waits_with_its_whole_time() {
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        a.chrome.onboard.quiet = true;
        let ctx = crate::layout_contract::font_ctx();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 384.0));
        let dt = 0.25;
        let run = |a: &mut super::EditorApp| {
            let input = egui::RawInput { screen_rect: Some(screen), predicted_dt: dt, ..Default::default() };
            let _ = ctx.run(input, |c| a.ui(c, None));
        };
        let id = egui::Id::new("ddc.toasts");
        let shown = || {
            let layer = egui::LayerId::new(egui::Order::Tooltip, id);
            ctx.memory(|m| m.areas().is_visible(&layer).then(|| m.area_rect(id)).flatten())
        };
        let life = |a: &super::EditorApp| a.sh.toasts.live.iter().find(|t| t.text.contains("zzprobe")).map(|t| t.left);
        for _ in 0..40 {
            run(&mut a);
        }
        let menu = egui::Id::new(("ddc.sb", "pick")).with("popup");
        egui::Popup::open_id(&ctx, menu);
        for _ in 0..4 {
            run(&mut a);
        }
        a.sh.toasts.push(ddc_ui::notify::Level::Warning, "Not done: zzprobe ".repeat(8), None);
        let whole = life(&a).expect("raised");
        for _ in 0..120 {
            run(&mut a);
            assert!(egui::Popup::is_id_open(&ctx, menu), "the menu closed by itself");
            assert_eq!(shown(), None, "no room here, yet it is drawn");
            assert_eq!(life(&a), Some(whole), "its time runs unseen");
        }
        egui::Popup::close_all(&ctx);
        let mut seen = 0.0;
        while life(&a).is_some() && seen < 2.0 * whole {
            run(&mut a);
            let r = shown().expect("shown once the menu is closed");
            assert!(screen.contains_rect(r), "{r:?} is cut by the window");
            seen += f64::from(dt);
        }
        assert!((seen - whole).abs() <= 3.0 * f64::from(dt), "shown {seen} s of {whole}");
    }
}

#[cfg(test)]
mod low_start_card_tests {
    use ddc_ui::i18n::Lang;

    fn frames(a: &mut super::EditorApp, ctx: &egui::Context, size: egui::Vec2) -> egui::FullOutput {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut out = egui::FullOutput::default();
        for _ in 0..6 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            out = ctx.run(input, |c| a.ui(c, None));
        }
        out
    }

    /// Screens 1024x640, 1280x800 and 1366x768 at 100, 125 and 150 %, in points.
    fn sizes() -> Vec<egui::Vec2> {
        let screens = [egui::vec2(1024.0, 640.0), egui::vec2(1280.0, 800.0), egui::vec2(1366.0, 768.0)];
        screens.iter().flat_map(|s| [1.0, 1.25, 1.5].map(|k| *s / k)).collect()
    }

    #[test]
    fn the_start_card_shows_its_last_row_on_common_screens() {
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            for size in sizes().into_iter().filter(|s| s.y >= 510.0) {
                let mut a = crate::layout_contract::app_in(lang);
                a.chrome.onboard.quiet = true;
                let ctx = crate::layout_contract::font_ctx();
                let out = frames(&mut a, &ctx, size);
                let last = a.sh.cat.t("welcome.k_fit");
                let last = ddc_ui::rtl::display_for(&last, lang.is_rtl()).into_owned();
                let c = out
                    .shapes
                    .iter()
                    .find(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == last))
                    .unwrap_or_else(|| panic!("{lang:?} {size:?}: no key row"));
                let r = c.shape.visual_bounding_rect();
                assert!(c.clip_rect.bottom() + 0.5 >= r.bottom(), "{lang:?} {size:?}: {r:?} cut at {:?}", c.clip_rect);
            }
        }
    }

    /// The Wall tool's hint card and "Describe the project" never share a place.
    #[test]
    fn the_hint_card_leaves_the_describe_button_free() {
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            for size in sizes() {
                let mut a = crate::layout_contract::app_in(lang);
                a.chrome.onboard.quiet = true;
                let ctx = crate::layout_contract::font_ctx();
                frames(&mut a, &ctx, size);
                assert!(a.run("arch.wall"));
                frames(&mut a, &ctx, size);
                let button = crate::plan_view::describe_button(&ctx).expect("describe button");
                let card = ddc_ui::z::on_view_rect(&ctx, egui::Id::new("ix_hint_card")).expect("hint card");
                assert!(!card.intersects(button), "{lang:?} {size:?}: {card:?} covers {button:?}");
            }
        }
    }

    /// In a low window the tool's card would lie on the text of the start card.
    #[test]
    fn a_low_canvas_with_a_tool_keeps_only_the_describe_button() {
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            for size in [egui::vec2(800.0, 520.0), egui::vec2(1024.0, 600.0)] {
                let mut a = crate::layout_contract::app_in(lang);
                a.chrome.onboard.quiet = true;
                let ctx = crate::layout_contract::font_ctx();
                frames(&mut a, &ctx, size);
                assert!(a.run("arch.wall"));
                let out = frames(&mut a, &ctx, size);
                let title = a.sh.cat.t("plan.hint.title");
                let title = ddc_ui::rtl::display_for(&title, lang.is_rtl()).into_owned();
                let drawn = out.shapes.iter().any(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == title));
                assert!(!drawn, "{lang:?} {size:?}: the start card's text is drawn");
                assert!(crate::plan_view::describe_button(&ctx).is_some(), "{lang:?} {size:?}: no describe button");
            }
        }
    }
}
