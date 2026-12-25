// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room heating and cooling loads of the user's own model. The button in the Design values
//! window and the assistant's `room_loads` tool run [`write`]: one model operation, one undo
//! step, results as room parameters that schedules list. The command `mep.room_loads` only opens
//! the window at that button.

use crate::off_why::Why as _;
use crate::ui_kit::GridExt as _;
use std::sync::{Arc, Mutex};

use ddc_model::room_loads::{LoadParamNames, LoadsWritten, RoomLoad};
use ddc_model::Model;
use ddc_ui::i18n::Lang;

use crate::editor::{Editor, OpFn};
use crate::shell::EditorApp;
use crate::units::{fmt_area_in_lang, fmt_num_lang};

/// Most rooms the window lists; the schedule has them all.
const LISTED: usize = 200;
/// Frames the opened window may take to bring the button into view.
pub(crate) const SEEK_FRAMES: u8 = 8;

/// Parameter names in the interface language at the first run; later runs find them by guid.
pub fn names() -> LoadParamNames {
    let t = |k: &str| crate::tr(k, &[]);
    LoadParamNames {
        heating: t("room_loads.param.heating"),
        cooling: t("room_loads.param.cooling"),
        heating_per_area: t("room_loads.param.heating_per_area"),
        outdoor_air: t("room_loads.param.outdoor_air"),
        review: t("calc.review.label"),
        group: t("room_loads.param.group"),
    }
}

/// Why a calculation cannot start, in the interface language; `None`: it can.
pub fn blocked(m: &Model, only: Option<&[i64]>) -> Option<String> {
    for key in ["outdoor.heating_temp", "outdoor.cooling_temp"] {
        if m.hvac_value(key).ok().flatten().is_none() {
            return Some(crate::tr("room_loads.err.climate", &[]));
        }
    }
    let rooms: i64 = m
        .sql()
        .query_row("SELECT COUNT(*) FROM room_qty WHERE area > 0", [], |r| r.get(0))
        .unwrap_or(0);
    let picked = only.map_or(rooms > 0, |o| !o.is_empty());
    (!picked).then(|| crate::tr("room_loads.err.no_rooms", &[]))
}

/// Calculates and writes the loads of `only` (all rooms when `None`).
pub fn write(m: &mut Model, only: Option<&[i64]>) -> Result<LoadsWritten, ddc_model::Error> {
    if let Some(why) = blocked(m, only) {
        return Err(ddc_model::Error::Invalid(why));
    }
    m.write_room_loads(&names(), only)
}

/// Runs [`write`] as one undo step of the editor.
pub fn run(ed: &mut Editor, only: Option<Vec<i64>>) -> Result<Arc<LoadsWritten>, String> {
    let out: Arc<Mutex<Option<LoadsWritten>>> = Arc::default();
    let slot = out.clone();
    let f = OpFn(Arc::new(move |m: &mut Model| {
        let w = write(m, only.as_deref())?;
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(w);
        Ok(())
    }));
    ed.run_op(f).map_err(|e| e.to_string())?;
    let w = out.lock().unwrap_or_else(|e| e.into_inner()).take();
    w.map(Arc::new).ok_or_else(|| crate::tr("room_loads.err.no_rooms", &[]))
}

pub fn register(a: &mut EditorApp) {
    a.register_command("mep.room_loads", |a| {
        a.hvac_values.open = true;
        a.hvac_values.seek_loads = SEEK_FRAMES;
    });
}

/// kW with one decimal in the style of the language.
fn kw(w: f64, lang: Lang) -> String {
    fmt_num_lang(w / 1000.0, 1, lang)
}

/// One line: rooms, total heating and cooling, and the locked rooms left alone.
pub fn summary(w: &LoadsWritten, lang: Lang) -> String {
    let warm: Vec<&RoomLoad> = w.rooms.iter().filter(|r| r.conditioned).collect();
    let heat: f64 = warm.iter().map(|r| r.heating()).sum();
    let cool: f64 = warm.iter().map(|r| r.cooling()).sum();
    let n = warm.len().to_string();
    let mut s = crate::tr("room_loads.summary", &[("n", &n), ("heat", &kw(heat, lang)), ("cool", &kw(cool, lang))]);
    if !w.locked.is_empty() {
        s.push(' ');
        s.push_str(&crate::tr("room_loads.locked", &[("n", &w.locked.len().to_string())]));
    }
    s
}

/// The Design values window's section: the button, then the last result.
pub(crate) fn section(
    ui: &mut egui::Ui,
    cx: &crate::hvac_values::Cx,
    last: &Option<(u64, Result<Arc<LoadsWritten>, String>)>,
    revision: u64,
    run_it: &mut bool,
    seek: &mut u8,
    rv: &mut ReviewUi,
    acts: &mut Vec<crate::hvac_values::Act>,
) {
    let (cat, th) = (cx.cat, cx.th);
    let s = th.sem();
    let button = ui.horizontal_wrapped(|ui| {
        let (label, tip) = (cat.t("room_loads.run"), cat.t("room_loads.run_tip"));
        let b = ddc_ui::widgets::Button::primary(&label).tooltip(&tip, "");
        if b.show(ui, th).clicked() {
            *run_it = true;
        }
    });
    if *seek > 0 {
        *seek -= 1;
        let now = egui::style::ScrollAnimation::none();
        ui.scroll_to_rect_animation(button.response.rect, Some(egui::Align::TOP), now);
        ui.ctx().request_repaint();
    }
    if let Some(state) = rv.state.clone() {
        cx.text(ui, &cat.t("calc.review.kind.heating"), s.text_primary);
        review_block(ui, cx, &state, rv, acts, ddc_model::SCOPE_HEATING, None);
    }
    if let Some((scope, state, hash)) = rv.structural.clone() {
        cx.text(ui, &cat.t("calc.review.kind.structural"), s.text_primary);
        for key in &rv.warnings {
            crate::ui_kit::warn_note(ui, cat.t(key));
        }
        review_block(ui, cx, &state, rv, acts, &scope, Some(hash));
    }
    crate::mode_shapes::block(ui, cx, &rv.modes);
    let Some((at, r)) = last else {
        cx.text(ui, &cat.t("room_loads.intro"), s.text_secondary);
        return;
    };
    let w = match r {
        Ok(w) => w,
        Err(e) => {
            crate::ui_kit::error_note(ui, e);
            return;
        }
    };
    cx.text(ui, &summary(w, cat.lang), s.text_primary);
    if *at != revision {
        cx.text(ui, &cat.t("room_loads.stale"), s.text_secondary);
    }
    basis_lines(ui, cx, w);
    // a grid inside a right-aligned layout has no finite width: it reads from the left
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| table(ui, cx, w));
}

/// What the Design values window keeps for the engineer's check of the heating loads.
#[derive(Default)]
pub(crate) struct ReviewUi {
    /// Status of the stored results; None while nothing is calculated.
    pub(crate) state: Option<ddc_model::ReviewState>,
    pub(crate) by: String,
    pub(crate) reason: String,
    /// The newest structural run: its scope, status and result hash.
    pub(crate) structural: Option<(String, ddc_model::ReviewState, String)>,
    pub(crate) warnings: Vec<&'static str>,
    /// Mode shapes of the newest structural run.
    pub(crate) modes: Option<std::sync::Arc<crate::mode_shapes::Shapes>>,
}

/// Today as `YYYY-MM-DD` (UTC).
pub(crate) fn today() -> String {
    let secs = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (y, m, d, _, _) = crate::ai::ui::logic::civil_utc(secs);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The status line of a result for people: unchecked, checked by and when, or changed since.
pub(crate) fn review_text(cat: &ddc_ui::i18n::Catalog, state: &ddc_model::ReviewState) -> String {
    match state.by_date() {
        None => cat.t("calc.review.unchecked"),
        Some((by, date)) => {
            let key = if state.is_checked() { "calc.review.checked" } else { "calc.review.changed" };
            cat.tf(key, &[("by", by), ("date", date)])
        }
    }
}

/// Status, the name field and the two buttons; removing the mark needs a reason.
fn review_block(
    ui: &mut egui::Ui,
    cx: &crate::hvac_values::Cx,
    state: &ddc_model::ReviewState,
    rv: &mut ReviewUi,
    acts: &mut Vec<crate::hvac_values::Act>,
    scope: &str,
    hash: Option<String>,
) {
    let (cat, th) = (cx.cat, cx.th);
    let sem = th.sem();
    let color = if state.is_checked() { sem.text_primary } else { sem.text_secondary };
    cx.text(ui, &format!("{}: {}", cat.t("calc.review.label"), review_text(cat, state)), color);
    ui.horizontal_wrapped(|ui| {
        ui.label(cat.t("calc.review.name"));
        ui.add(egui::TextEdit::singleline(&mut rv.by).char_limit(80).desired_width(160.0));
        let ok = !rv.by.trim().is_empty();
        let tip = if ok { cat.t("calc.review.mark_tip") } else { cat.t("calc.review.mark_off") };
        let label = cat.t("calc.review.mark");
        let hit = ui.add_enabled_ui(ok, |ui| ddc_ui::widgets::Button::primary(&label).tooltip(&tip, "").show(ui, th));
        if hit.inner.why_text(&tip).clicked() {
            let (by, date, scope, hash) = (rv.by.trim().to_string(), today(), scope.to_string(), hash.clone());
            acts.push(crate::hvac_values::op(move |m| {
                let h = match &hash {
                    Some(h) => h.clone(),
                    None => m.heating_result_hash()?.unwrap_or_default(),
                };
                m.review_mark(&scope, &by, &date, &h)?;
                match scope == ddc_model::SCOPE_HEATING {
                    true => m.sync_heating_review(),
                    false => Ok(()),
                }
            }));
        }
    });
    if state.by_date().is_some() {
        ui.horizontal_wrapped(|ui| {
            ui.label(cat.t("calc.review.reason"));
            ui.add(egui::TextEdit::singleline(&mut rv.reason).char_limit(400).desired_width(200.0));
            let ok = !rv.by.trim().is_empty() && !rv.reason.trim().is_empty();
            let tip = if ok { cat.t("calc.review.clear_tip") } else { cat.t("calc.review.clear_off") };
            let label = cat.t("calc.review.clear");
            let hit = ui.add_enabled_ui(ok, |ui| ddc_ui::widgets::Button::secondary(&label).tooltip(&tip, "").show(ui, th));
            if hit.inner.why_text(&tip).clicked() {
                let (by, why, date, scope) = (rv.by.trim().to_string(), rv.reason.trim().to_string(), today(), scope.to_string());
                rv.reason.clear();
                acts.push(crate::hvac_values::op(move |m| {
                    m.review_clear(&scope, &by, &date, &why)?;
                    match scope == ddc_model::SCOPE_HEATING {
                        true => m.sync_heating_review(),
                        false => Ok(()),
                    }
                }));
            }
        });
    }
    cx.text(ui, &cat.t("calc.review.note"), sem.text_secondary);
}

/// Where the numbers came from: temperatures and each U-value's rule.
fn basis_lines(ui: &mut egui::Ui, cx: &crate::hvac_values::Cx, w: &LoadsWritten) {
    let (cat, b) = (cx.cat, &w.basis);
    let t = crate::hvac_units::of("degC", cx.units);
    let deg = |v: f64| format!("{} {}", t.num(v, cat.lang), t.name(cat));
    let line = cat.tf(
        "room_loads.basis_temps",
        &[("hout", &deg(b.heat_out)), ("hin", &deg(b.heat_in)), ("cout", &deg(b.cool_out)), ("cin", &deg(b.cool_in))],
    );
    cx.text(ui, &line, cx.th.sem().text_secondary);
    let u = |x: &ddc_model::room_loads::Basis| {
        let from = if x.rule == "default" { cat.t("room_loads.from_default") } else { x.rule.clone() };
        format!("{} ({from})", fmt_num_lang(x.value, 2, cat.lang))
    };
    let line = cat.tf(
        "room_loads.basis_u",
        &[("wall", &u(&b.u_wall)), ("window", &u(&b.u_window)), ("roof", &u(&b.u_roof)), ("ground", &u(&b.u_ground))],
    );
    cx.text(ui, &line, cx.th.sem().text_secondary);
}

/// Room, area, heating, heating per area and cooling; unheated rooms say so.
fn table(ui: &mut egui::Ui, cx: &crate::hvac_values::Cx, w: &LoadsWritten) {
    let cat = cx.cat;
    let lang = cat.lang;
    let head = [
        cat.t("room_loads.col.room"),
        cat.t("room_loads.col.area"),
        cat.t("room_loads.col.heating"),
        cat.t("room_loads.col.per_area"),
        cat.t("room_loads.col.cooling"),
    ];
    egui::Grid::new("room_loads.table").striped(true).num_columns(head.len()).show_sided(ui, "room_loads.table", |ui| {
        for h in &head {
            ui.strong(h);
        }
        ui.end_row();
        for r in w.rooms.iter().take(LISTED) {
            let name = if r.number.is_empty() { r.name.clone() } else { format!("{} {}", r.number, r.name) };
            ui.label(short(&name));
            ui.label(fmt_area_in_lang(r.area, cx.units, lang));
            if r.conditioned {
                ui.label(fmt_num_lang(r.heating(), 0, lang));
                ui.label(fmt_num_lang(r.heating() / r.area.max(1e-9), 0, lang));
                ui.label(fmt_num_lang(r.cooling(), 0, lang));
            } else {
                ui.label(cat.t("room_loads.unheated"));
                ui.label("");
                ui.label("");
            }
            ui.end_row();
        }
    });
    if w.rooms.len() > LISTED {
        let more = (w.rooms.len() - LISTED).to_string();
        cx.text(ui, &cat.tf("room_loads.more", &[("n", &more)]), cx.th.sem().text_secondary);
    }
}

/// A long room name cut to 32 characters with an ellipsis; the schedule has the full name.
fn short(s: &str) -> String {
    match s.char_indices().nth(32) {
        Some((i, _)) => format!("{}\u{2026}", &s[..i]),
        None => s.to_string(),
    }
}

/// Short text for the assistant: totals, the basis and every room's numbers (W, m2).
pub fn wire_text(w: &LoadsWritten) -> String {
    let b = &w.basis;
    let rooms: Vec<String> = w
        .rooms
        .iter()
        .map(|r| {
            if r.conditioned {
                format!("{} {}: {:.0} m2, heat {:.0} W, cool {:.0} W", r.number, r.name, r.area, r.heating(), r.cooling())
            } else {
                format!("{} {}: unheated", r.number, r.name)
            }
        })
        .collect();
    format!(
        "design {} / {} degC winter, {} / {} degC summer; U wall {:.2} ({}), window {:.2}, roof {:.2}, ground {:.2}; {}",
        b.heat_in,
        b.heat_out,
        b.cool_in,
        b.cool_out,
        b.u_wall.value,
        b.u_wall.rule,
        b.u_window.value,
        b.u_roof.value,
        b.u_ground.value,
        rooms.join("; ")
    )
}
