// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family parameters of a selected instance, in the properties panel: values and formulas
//! (`= Width / 2 - 50 mm`), "Show if" of a body, "Dimension to parameter" between two reference
//! planes, and the "Types" table with copy and paste of a spreadsheet range. Each change is one
//! model op (`ddc_model::family_params`), so every instance follows and one undo reverts it.

use crate::ui_kit::GridExt as _;
use std::sync::Arc;

use ddc_geom::component::{Family, Kind, Value};
use ddc_model::{CompPlane, Model, TypesTable};

use ddc_ui::widgets::Button;

use crate::editor::{Editor, OpFn, Sel};
use crate::shell::panels::browser::Act;
use crate::shell::panels::param_editor::{expr_text, value_text};
use crate::tr_str;
use crate::ui_kit;

/// What the section shows, read once per model revision.
#[derive(Clone)]
struct View {
    fid: i64,
    ctype: i64,
    /// Name of the instance's type: a type's own `source` wins over the family's.
    type_name: Option<String>,
    family: Family,
    type_vals: Vec<(String, Value)>,
    inst_vals: Vec<(String, Value)>,
    planes: Vec<CompPlane>,
    types: TypesTable,
    /// On a roof: whether it stands upright there.
    plumb: Option<bool>,
    /// How many instances of this type each level holds, lowest first.
    levels: Vec<(String, u64)>,
    /// The group the element belongs to, by itself or through its opening.
    group: Option<String>,
    /// Instances of this type that are not pinned.
    loose: Vec<Picked>,
}

/// The family of a component instance.
pub fn family_of(m: &Model, id: i64) -> Option<i64> {
    let ctype = m.component(id).ok()?.ctype;
    m.families()
        .ok()?
        .into_iter()
        .map(|f| f.0)
        .find(|f| m.comp_types(*f).is_ok_and(|t| t.iter().any(|t| t.0 == ctype)))
}

fn read(m: &Model, id: i64) -> Option<View> {
    let s = m.component(id).ok()?;
    let fid = family_of(m, id)?;
    let of_type = m.comp_type_instances(s.ctype).ok()?;
    let mut group = m.group_name_of("comp", id).ok()?;
    if group.is_none() {
        if let Some(o) = of_type.iter().find(|i| i.0 == id).and_then(|i| i.1) {
            group = m.group_name_of("opening", o).ok()?;
        }
    }
    Some(View {
        group,
        loose: of_type.iter().filter(|i| !i.2).map(|i| (i.0, i.1)).collect(),
        fid,
        ctype: s.ctype,
        plumb: match s.host {
            ddc_model::CompHost::Roof { plumb, .. } => m.stands_plumb(s.ctype, plumb).ok(),
            _ => None,
        },
        type_name: m
            .comp_types(fid)
            .ok()?
            .into_iter()
            .find(|t| t.0 == s.ctype)
            .map(|t| t.1),
        family: m.family(fid).ok()?,
        type_vals: m.comp_type_values(s.ctype).ok()?,
        inst_vals: s.values,
        planes: m.comp_planes(id).unwrap_or_default(),
        types: m.family_types_table(fid).ok()?,
        levels: m.comp_type_levels(s.ctype).ok()?,
    })
}

/// Field text of a parameter: `= formula`, else its value here (instance, type, default).
pub fn shown(f: &Family, name: &str, tv: &[(String, Value)], iv: &[(String, Value)]) -> String {
    let Some(p) = f.param(name) else {
        return String::new();
    };
    if let Some(e) = &p.formula {
        return format!("= {}", expr_text(e));
    }
    let v = iv
        .iter()
        .chain(tv)
        .find(|x| x.0 == name)
        .map_or(&p.default, |x| &x.1);
    value_text(p.kind, v)
}

/// A typed value as definition text: a bare number in a length field takes the display unit.
pub(crate) fn value_src(kind: Kind, s: &str) -> Result<String, String> {
    let s = s.trim();
    if kind.is_text() {
        return Ok(format!("\"{}\"", s.trim_matches('"').replace('"', "'")));
    }
    let bare = crate::units::parse_locale_number(s, crate::units::ui_decimal_mark()).is_ok();
    if kind == Kind::Length && bare {
        let m = crate::units::parse_length(s, crate::units::active_units()).map_err(|e| e.in_unit_field(crate::units::UnitField::Value, crate::ui_is_ru()))?;
        return Ok(format!("{m}m"));
    }
    Ok(s.to_string())
}

/// Applies a field: `= …` sets a formula; a value goes on the instance or its type.
pub fn commit_param(m: &mut Model, inst: i64, fid: i64, name: &str, text: &str) -> Result<(), ddc_model::Error> {
    let f = m.family(fid)?;
    if name.starts_with(ddc_geom::component::joint::KEY) {
        let given = format!("{name}={}", text.trim());
        let v = f.assignments(&given).map_err(ddc_model::Error::Invalid)?;
        let mut s = m.component(inst)?;
        s.values.retain(|x| x.0 != name);
        s.values.extend(v);
        return m.mep_update_device(inst, &s);
    }
    let p = f
        .param(name)
        .cloned()
        .ok_or_else(|| ddc_model::Error::Invalid(format!("no parameter {name}")))?;
    let text = text.trim();
    if text.starts_with('=') {
        return m.family_set_param(fid, name, p.kind, p.instance, text);
    }
    let src = value_src(p.kind, text).map_err(ddc_model::Error::Invalid)?;
    if p.formula.is_some() || f.ext.has_text_formula(name) {
        // a value replaces the formula: the parameter takes it as its default
        return m.family_set_param(fid, name, p.kind, p.instance, &src);
    }
    let v = f
        .assignments(&format!("{name}={src}"))
        .map_err(ddc_model::Error::Invalid)?
        .pop()
        .map(|x| x.1)
        .ok_or_else(|| ddc_model::Error::Invalid(format!("{name}: no value")))?;
    let put = |vals: &mut Vec<(String, Value)>| {
        vals.retain(|x| x.0 != name);
        vals.push((name.to_string(), v.clone()));
    };
    if p.instance {
        let mut s = m.component(inst)?;
        put(&mut s.values);
        m.mep_update_device(inst, &s)
    } else {
        let t = m.component(inst)?.ctype;
        let mut vals = m.comp_type_values(t)?;
        put(&mut vals);
        m.set_comp_type_values(t, &vals)
    }
}

/// The family's own rules that hold for component `inst` now and would not after `values`
/// (parameter, text): a family already broken can still be put right one value at a time.
pub fn rules_broken_by(m: &Model, inst: i64, fid: i64, values: &[(String, String)]) -> Vec<String> {
    let broken = || -> Option<Vec<String>> {
        let f = m.family(fid).ok().filter(|f| !f.rules.is_empty())?;
        let s = m.component(inst).ok()?;
        let (mut tv, mut iv) = (m.comp_type_values(s.ctype).ok()?, s.values);
        let at = |tv: &[(String, Value)], iv: &[(String, Value)]| -> Option<Vec<ddc_geom::component::rules::Broken>> {
            Some(ddc_geom::component::rules::check(&f, &f.resolve(tv, iv).ok()?))
        };
        let was: Vec<usize> = at(&tv, &iv)?.iter().map(|b| b.rule).collect();
        for (name, text) in values {
            let p = f.param(name)?;
            // a formula is checked by the model when it is set
            if text.trim().starts_with('=') {
                continue;
            }
            let src = value_src(p.kind, text.trim()).ok()?;
            let v = f.assignments(&format!("{name}={src}")).ok()?.pop()?.1;
            let vals = if p.instance { &mut iv } else { &mut tv };
            vals.retain(|x| &x.0 != name);
            vals.push((name.clone(), v));
        }
        Some(at(&tv, &iv)?.into_iter().filter(|b| !b.unmeasured && !was.contains(&b.rule)).map(|b| b.message()).collect())
    };
    broken().unwrap_or_default()
}

/// Spreadsheet text of the types table (tab separated, header first): what "Copy" puts out
/// and what a paste reads back.
pub fn types_tsv(t: &TypesTable) -> String {
    let mut out = String::from("Type");
    for c in &t.columns {
        out.push('\t');
        out.push_str(&c.name);
    }
    for r in &t.rows {
        out.push('\n');
        out.push_str(&r.name);
        for (c, v) in t.columns.iter().zip(&r.values) {
            out.push('\t');
            let t = value_text(c.kind, v);
            // numbers read back without the space before the unit; text keeps its spaces
            out.push_str(&if c.kind.is_text() { t } else { t.replace(' ', "") });
        }
    }
    out
}

fn run(ed: &mut Editor, f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) {
    // the reason is in the status line
    let _ = try_run(ed, f);
}

/// As `run`, with the reason of a refusal for the field that asked.
pub(crate) fn try_run(ed: &mut Editor, f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) -> Result<(), String> {
    match ed.run_op(OpFn(Arc::new(f))) {
        Ok(()) => {
            ed.revision += 1;
            Ok(())
        }
        Err(e) => {
            let why = crate::said(&e);
            ed.status = Some(why.clone());
            Err(why)
        }
    }
}

/// Writes step `entry` anew as `f` and returns the new step. When the model refuses `f`, the step
/// comes back as it was and the reason stays in the status line.
pub(crate) fn rewrite_step(
    ed: &mut Editor,
    entry: u64,
    f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static,
) -> Option<u64> {
    if !ed.undo_entry(entry) {
        return None;
    }
    let pushes = ed.pushes;
    let wrote = try_run(ed, f).is_ok();
    let made = ed.entry_since(pushes);
    if wrote || made.is_some() {
        return made.filter(|_| wrote);
    }
    let why = ed.status.take();
    if ed.redo_entry(entry) {
        ed.status = why;
    }
    None
}

fn buf(ui: &egui::Ui, key: impl std::hash::Hash, init: impl FnOnce() -> String) -> (egui::Id, String) {
    let id = egui::Id::new(("ddc.fam_params", key));
    let s = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(init);
    (id, s)
}

/// The broken rules of the selected instance. Measured on a worker: the panel never waits.
fn rule_notes(ui: &mut egui::Ui, ed: &Editor, id: i64) {
    let Ok(Some(input)) = ed.model.family_rule_input(id) else { return };
    let lines = if cfg!(target_arch = "wasm32") {
        ddc_model::checks::family_rule_lines(&input)
    } else {
        match ddc_model::checks::family_rule_seen(&input) {
            Ok(lines) => lines,
            Err(start) => {
                if start {
                    let spawned = crate::jobs::spawn_guarded(
                        "instance-rules",
                        move || {
                            ddc_model::checks::family_rule_lines(&input);
                        },
                        |_| {},
                    );
                    if spawned.is_err() {
                        return;
                    }
                }
                ui.label(crate::tr("fam.val.rule_pending", &[]));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                return;
            }
        }
    };
    for line in lines.iter().take(5) {
        ui_kit::warn_note(ui, line.clone());
    }
}

/// Draws the section; false when the selection has no family.
pub fn props(ui: &mut egui::Ui, ed: &mut Editor, ru: bool) -> bool {
    let Some((id, picked)) = picked(ui, ed) else {
        return false;
    };
    // the model's change key: undo and edits from any panel refresh the section
    let rk = ed.cache_key();
    let ck = egui::Id::new(("ddc.fam_params.view", id));
    let hit = ui
        .data(|d| d.get_temp::<((u64, u64), Option<View>)>(ck))
        .filter(|c| c.0 == rk);
    let v = match hit {
        Some(c) => c.1,
        None => {
            let v = read(&ed.model, id);
            ui.data_mut(|d| d.insert_temp(ck, (rk, v.clone())));
            v
        }
    };
    let Some(v) = v else {
        return false;
    };
    rule_notes(ui, ed, id);
    if let Some(mut rows_ui) = ui_kit::section(ui, tr_str(ru, "fam_params.title")) {
        let ui = rows_ui.ui();
        params(ui, ed, &v, &picked, rk, ru);
        if let Some(mut on) = v.plumb {
            let th = ddc_ui::theme::of(ui.ctx());
            if ddc_ui::widgets::checkbox(ui, &th, &mut on, tr_str(ru, "fe.host.plumb")).changed() {
                run(ed, move |m| {
                    let mut s = m.component(id)?;
                    if let ddc_model::CompHost::Roof { plumb, .. } = &mut s.host {
                        *plumb = Some(on);
                    }
                    m.mep_update_device(id, &s).map(|_| ())
                });
            }
        }
    }
    if let Some(mut rows_ui) = ui_kit::section(ui, tr_str(ru, "fam_params.types")) {
        let ui = rows_ui.ui();
        types(ui, ed, &v, ru);
    }
    true
}

/// As [`props`] with several elements selected: only when all of them are of one type.
pub fn props_of_many(ui: &mut egui::Ui, ed: &mut Editor, ru: bool) -> bool {
    of_one_type(ui, ed) && props(ui, ed, ru)
}

/// Every selected element has a family and all are of one type.
pub(crate) fn of_one_type(ui: &egui::Ui, ed: &Editor) -> bool {
    picked(ui, ed).is_some_and(|p| p.1.len() == ed.selection.len())
}

/// Title of the values that belong to the selected elements themselves, not to their type.
pub(crate) fn own_title(ru: bool, n: usize) -> String {
    match n {
        1 => tr_str(ru, "fam_params.own_group").to_string(),
        n => crate::tr_lang(ru, "fam_params.own_group_n", &[("n", &n.to_string())]),
    }
}

/// Which of the width, height and sill of `opening` are the family parameters of its type: one
/// value, shown and changed there. None are while the opening has a size of its own.
pub(crate) fn sizes_of_type(m: &Model, opening: i64) -> [bool; 3] {
    let read = || -> Result<[bool; 3], ddc_model::Error> {
        let none = [false; 3];
        let Some(comp) = m.opening_component(opening)? else { return Ok(none) };
        let Some(fid) = family_of(m, comp).filter(|_| m.openings_off_type(Some(opening)).is_ok_and(|v| v.is_empty())) else {
            return Ok(none);
        };
        let (f, ctype) = (m.family(fid)?, m.component(comp)?.ctype);
        let typed = |name: &str| f.param(name).is_some_and(|p| !p.instance && p.formula.is_none() && !f.ext.has_text_formula(name));
        if !typed("Width") || !typed("Height") {
            return Ok(none);
        }
        let sill: f64 = m.sql().query_row("SELECT sill FROM opening WHERE id=?1", [opening], |r| r.get(0))?;
        let same = typed("Sill") && value_of(m, ctype, &f, "Sill").is_some_and(|x| (x - sill).abs() < 1e-4);
        Ok([true, true, same])
    };
    m.read_cached("opening_sizes_of_type", opening, 0, read).unwrap_or_default()
}

/// A selected component and its opening, when it fills one.
pub(crate) type Picked = (i64, Option<i64>);

fn component_of(m: &Model, sel: Sel) -> Option<Picked> {
    match sel {
        Sel::Comp(i) => Some((i, None)),
        Sel::Opening(o) => m.opening_component(o).ok().flatten().map(|c| (c, Some(o))),
        _ => None,
    }
}

/// The first selected component (a door or window through its opening) and every selected one of
/// its type.
fn picked(ui: &egui::Ui, ed: &Editor) -> Option<(i64, Vec<Picked>)> {
    let key = egui::Id::new("ddc.fam_params.picked");
    let rk = ed.cache_key();
    let hit = ui
        .data(|d| d.get_temp::<((u64, u64), Vec<Sel>, Vec<Picked>)>(key))
        .filter(|c| c.0 == rk && c.1 == ed.selection);
    let all = match hit {
        Some(c) => c.2,
        None => {
            let first = component_of(&ed.model, *ed.selection.first()?)?;
            let ctype = ed.model.component(first.0).ok()?.ctype;
            let all: Vec<Picked> = ed
                .selection
                .iter()
                .filter_map(|s| component_of(&ed.model, *s))
                .filter(|p| ed.model.component(p.0).is_ok_and(|c| c.ctype == ctype))
                .collect();
            ui.data_mut(|d| d.insert_temp(key, (rk, ed.selection.clone(), all.clone())));
            all
        }
    };
    all.first().map(|p| (p.0, all.clone()))
}

/// Which elements a type value changes, said before the change. True: only the selected ones.
fn scope(ui: &mut egui::Ui, v: &View, picked: &[Picked], ru: bool) -> bool {
    let total: u64 = v.levels.iter().map(|l| l.1).sum();
    let mine = picked.len() as u64;
    let all = crate::tr_lang(ru, "fam_params.all_type", &[("n", &total.to_string())]);
    let id = egui::Id::new(("ddc.fam_params.own", v.ctype, picked.first().map(|p| p.0)));
    let mut own = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false) && total > mine;
    if total > mine {
        let only = if mine > 1 {
            crate::tr_lang(ru, "fam_params.only_these", &[("n", &mine.to_string())])
        } else {
            tr_str(ru, "fam_params.only_one").to_string()
        };
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut own, false, all); // design-lint: widget
            ui.radio_value(&mut own, true, only); // design-lint: widget
        });
        ui.data_mut(|d| d.insert_temp(id, own));
    } else {
        ui.weak(all);
    }
    if !own && v.levels.len() > 1 {
        let by: Vec<String> = v.levels.iter().map(|(l, n)| format!("{l}: {n}")).collect();
        ui.weak(by.join(", "));
    }
    own
}

/// "+200" in a length field adds to what it shows.
fn relative(kind: Kind, was: &str, text: &str) -> String {
    let Some(add) = text.trim().strip_prefix('+').filter(|_| kind == Kind::Length) else {
        return text.to_string();
    };
    let Ok(a) = crate::units::parse_length(add.trim(), crate::units::active_units()) else {
        return text.to_string();
    };
    let m = |x: f64| (x * 1e6).round() / 1e6;
    // a formula keeps being one
    if was.trim_start().starts_with('=') {
        return format!("{was} + {}m", m(a));
    }
    match was.strip_suffix("mm").and_then(|x| x.parse::<f64>().ok()) {
        Some(now) => format!("{}m", m(now / 1000.0 + a)),
        None => text.to_string(),
    }
}

/// `name` with the size it states brought up to date: "900 x 2100" after Width 900 -> 1000 mm.
pub(crate) fn renamed(name: &str, param: &str, old: f64, new: f64) -> Option<String> {
    let (old, new) = (format!("{}", (old * 1000.0).round()), format!("{}", (new * 1000.0).round()));
    let digit = |c: char| c.is_ascii_digit();
    let mut runs = vec![];
    let mut from = 0;
    while let Some(a) = name[from..].find(digit).map(|i| i + from) {
        let b = name[a..].find(|c: char| !digit(c)).map_or(name.len(), |i| i + a);
        if name[a..b] == old {
            runs.push((a, b));
        }
        from = b;
    }
    // "900 x 900": the first number is the width, the last the height
    let (a, b) = *if param == "Width" { runs.first() } else { runs.last() }?;
    (old != new).then(|| format!("{}{new}{}", &name[..a], &name[b..]))
}

pub(crate) fn value_of(m: &Model, ctype: i64, f: &Family, name: &str) -> Option<f64> {
    let vals = m.comp_type_values(ctype).ok()?;
    match vals.iter().find(|x| x.0 == name).map(|x| &x.1).or_else(|| f.param(name).map(|p| &p.default))? {
        Value::Num(x) => Some(*x),
        Value::Text(_) => None,
    }
}

/// The type value for `picked` alone: they move to a copy of their type that holds it.
fn commit_own(m: &mut Model, v_fid: i64, ctype: i64, picked: &[Picked], name: &str, text: &str) -> Result<(), ddc_model::Error> {
    let f = m.family(v_fid)?;
    let p = f.param(name).ok_or_else(|| ddc_model::Error::Invalid(format!("no parameter {name}")))?;
    let src = value_src(p.kind, text.trim()).map_err(ddc_model::Error::Invalid)?;
    let new = f
        .assignments(&format!("{name}={src}"))
        .map_err(ddc_model::Error::Invalid)?
        .pop()
        .ok_or_else(|| ddc_model::Error::Invalid(format!("{name}: no value")))?;
    // the value the type already has makes no copy
    if matches!(new.1, Value::Num(x) if value_of(m, ctype, &f, name).is_some_and(|o| (o - x).abs() < 1e-9)) {
        return Ok(());
    }
    move_to_copy(m, v_fid, ctype, picked, &[name.to_string()], &[new])
}

/// `picked` leave their type for a copy of it whose parameters `changed` hold `values` (one left
/// out of them takes its default); the rest of the type stays as it is.
pub(crate) fn move_to_copy(
    m: &mut Model,
    v_fid: i64,
    ctype: i64,
    picked: &[Picked],
    changed: &[String],
    values: &[(String, Value)],
) -> Result<(), ddc_model::Error> {
    let f = m.family(v_fid)?;
    let types = m.comp_types(v_fid)?;
    let was = types.iter().find(|t| t.0 == ctype).map_or("", |t| t.1.as_str()).to_string();
    let free = |n: &str| !types.iter().any(|t| t.1 == n);
    let mut sized = None;
    for (name, v) in values {
        let length = f.param(name).is_some_and(|p| p.kind == Kind::Length);
        if let (true, Some(old), Value::Num(x)) = (length, value_of(m, ctype, &f, name), v) {
            sized = renamed(sized.as_deref().unwrap_or(&was), name, old, *x).or(sized);
        }
    }
    let title = sized
        .filter(|n| free(n))
        .or_else(|| (2..).map(|i| format!("{was} ({i})")).find(|n| free(n)))
        .unwrap_or_default();
    let mut vals = m.comp_type_values(ctype)?;
    vals.retain(|x| !changed.contains(&x.0));
    vals.extend(values.iter().cloned());
    let t = m.add_comp_type(v_fid, &title, &vals)?;
    for &(comp, opening) in picked {
        match opening {
            Some(o) => m.set_opening_component_type(o, t)?,
            None => m.swap_comp_to_type(comp, t)?,
        }
    }
    Ok(())
}

/// Pinned elements among the instances of `ctypes`.
pub(crate) fn pinned_of(m: &Model, ctypes: &[i64]) -> u64 {
    let of = |t: &i64| m.comp_type_instances(*t).map_or(0, |v| v.iter().filter(|i| i.2).count());
    ctypes.iter().map(of).sum::<usize>() as u64
}

/// `f` once the person agreed to change the pinned elements of `ctypes` too: a wider door moves
/// its opening along the wall, which a pin refuses. They are pinned again in the same step.
pub(crate) fn through_pins(
    m: &mut Model,
    ctypes: &[i64],
    f: impl FnOnce(&mut Model) -> Result<(), ddc_model::Error>,
) -> Result<(), ddc_model::Error> {
    let mut held = vec![];
    for t in ctypes {
        for (comp, opening, _) in m.comp_type_instances(*t)?.into_iter().filter(|i| i.2) {
            for (kind, id) in [("comp", Some(comp)), ("opening", opening)] {
                if let Some(id) = id.filter(|id| m.is_pinned(kind, *id).unwrap_or(false)) {
                    held.push((kind, id));
                }
            }
        }
    }
    if held.is_empty() {
        return f(m);
    }
    m.unpin(&held)?;
    f(m)?;
    m.pin(&held).map(|_| ())
}

/// A rename offered after a size changed: taking it redoes that step with the new name in it.
#[derive(Clone)]
struct Rename {
    entry: u64,
    ctype: i64,
    name: String,
    change: (i64, i64, String, String),
}

/// The count, the name of a type made for the change, Undo, and a short mark on the elements of
/// `mark`.
pub(crate) fn say_changed(ed: &mut Editor, entry: u64, n: u64, made: Option<&str>, mark: Option<Act>, ru: bool) {
    let mut said = crate::tr_lang(ru, "fam_params.changed", &[("n", &n.to_string())]);
    if let Some(name) = made {
        said = format!("{said} · {}", crate::tr_lang(ru, "fam_params.new_type", &[("name", name)]));
    }
    ed.say(crate::status::Severity::Info, said);
    ed.undo_offer = Some(entry);
    if let Some(act) = mark {
        crate::shell::highlight::flash(ed, vec![act]);
    }
}

/// A value the model refused, shown at its field until something else is written.
#[derive(Clone)]
struct Fault {
    key: (u64, u64),
    name: String,
    why: String,
}

fn fault_id(id: i64) -> egui::Id {
    egui::Id::new(("ddc.fam_params.fault", id))
}

/// Trials one refusal may cost; more elements than this and the range is not looked for.
const TRIALS: usize = 14;
pub(crate) const TRIAL_ELEMENTS: u64 = 60;

/// The allowed end nearest the refused length `bad`, in words: between the value held now and
/// `bad` the last whole millimetre `write` takes. `None` when none of the tried ones is.
pub(crate) fn length_range(
    m: &mut Model,
    now: f64,
    bad: f64,
    ru: bool,
    write: impl Fn(&mut Model, f64) -> Result<(), ddc_model::Error>,
) -> Option<String> {
    let mm = |x: f64| (x * 1000.0).round() as i64;
    let (from, mut lo, mut hi) = (mm(now), mm(now), mm(bad));
    for _ in 0..TRIALS {
        if (hi - lo).abs() <= 1 {
            break;
        }
        let mid = lo + (hi - lo) / 2;
        match m.trial(|m| write(m, mid as f64 / 1000.0)) {
            Ok(()) => lo = mid,
            Err(_) => hi = mid,
        }
    }
    let v = crate::units::display_length(lo as f64 / 1000.0, crate::units::active_units());
    let key = if hi > lo { "fam_params.at_most" } else { "fam_params.at_least" };
    (lo != from).then(|| crate::tr_lang(ru, key, &[("v", &v)]))
}

/// A typed length as metres; `None` for a formula and for another kind.
fn typed_length(f: &Family, name: &str, text: &str) -> Option<f64> {
    let kind = f.param(name).filter(|p| p.kind == Kind::Length && p.formula.is_none())?.kind;
    let src = value_src(kind, text.trim()).ok().filter(|s| !s.starts_with('='))?;
    match f.assignments(&format!("{name}={src}")).ok()?.pop()?.1 {
        Value::Num(x) => Some(x),
        Value::Text(_) => None,
    }
}

/// Parameters whose own values differ among the selected elements.
fn varying(ui: &egui::Ui, m: &Model, v: &View, picked: &[Picked], rk: (u64, u64)) -> Vec<String> {
    if picked.len() < 2 {
        return vec![];
    }
    let key = egui::Id::new("ddc.fam_params.varying");
    let hit = ui
        .data(|d| d.get_temp::<((u64, u64), Vec<Picked>, Vec<String>)>(key))
        .filter(|c| c.0 == rk && c.1 == picked);
    if let Some(c) = hit {
        return c.2;
    }
    let vals: Vec<Vec<(String, Value)>> = picked.iter().filter_map(|p| Some(m.component(p.0).ok()?.values)).collect();
    let own = v.family.params.iter().filter(|p| p.instance && p.formula.is_none());
    let names: Vec<String> = own
        .filter(|p| {
            let of = |iv: &Vec<(String, Value)>| shown(&v.family, &p.name, &v.type_vals, iv);
            vals.iter().any(|iv| of(iv) != of(&vals[0]))
        })
        .map(|p| p.name.clone())
        .collect();
    ui.data_mut(|d| d.insert_temp(key, (rk, picked.to_vec(), names.clone())));
    names
}

fn params(ui: &mut egui::Ui, ed: &mut Editor, v: &View, picked: &[Picked], rk: (u64, u64), ru: bool) {
    let f = &v.family;
    let id = picked[0].0;
    let of_type = f.params.iter().any(|p| !p.instance);
    let mut own = false;
    if of_type {
        ui_kit::group_title(ui, tr_str(ru, "fam_params.type"));
        own = scope(ui, v, picked, ru);
    }
    // a door or window has values of its own beside those of its family
    let opening = picked[0].1.filter(|_| picked.len() == 1);
    let mut todo: Option<(String, String)> = None;
    let fault = ui.data(|d| d.get_temp::<Fault>(fault_id(id))).filter(|x| x.key == rk);
    let varies = varying(ui, &ed.model, v, picked, rk);
    // the text of a field belongs to the selection it was shown for
    let (held, now) = (egui::Id::new(("ddc.fam_params.picked", id)), picked.iter().map(|p| p.0).collect::<Vec<_>>());
    if ui.data(|d| d.get_temp::<Vec<i64>>(held)).is_some_and(|was| was != now) {
        let of_field = |name: &String| egui::Id::new(("ddc.fam_params", (id, rk, name)));
        ui.data_mut(|d| {
            f.params.iter().for_each(|p| d.remove::<String>(of_field(&p.name)));
            // the reason of a refusal goes with its text
            d.remove::<Fault>(fault_id(id));
        });
    }
    ui.data_mut(|d| d.insert_temp(held, now));
    let mut fields = |ui: &mut egui::Ui, instance: bool| {
        for p in f.params.iter().filter(|p| p.instance == instance) {
            let mixed = varies.contains(&p.name);
            let was = if mixed { String::new() } else { shown(f, &p.name, &v.type_vals, &v.inst_vals) };
            let hint = if mixed { tr_str(ru, "type_dialog.panels.varies") } else { "" };
            let why = fault.as_ref().filter(|x| x.name == p.name).map(|x| x.why.as_str());
            let (bid, mut b) = buf(ui, (id, rk, &p.name), || was.clone());
            let tip = tr_str(ru, if p.instance { "fam_params.tip_instance" } else { "fam_params.tip_type" });
            // Enter or leaving an untouched field writes nothing
            ui_kit::pins::own_name(&p.name);
            if let Some(t) = ui_kit::kv_edit_said(ui, f.label(&p.name), &mut b, tip, hint, why).filter(|t| t.trim() != was.trim()) {
                // "+200" over differing values adds to each of them, see `apply`
                todo = Some((p.name.clone(), if mixed { t } else { relative(p.kind, &was, &t) }));
            }
            if let Some(s) = f.source_of(&p.name, v.type_name.as_deref()) {
                crate::value_src_ui::cite_marker(ui, s, ru);
            }
            ui.data_mut(|d| d.insert_temp(bid, b));
        }
    };
    if of_type {
        ui_kit::props(ui, "fam_params.list", |ui| fields(ui, false));
    }
    let of_own = f.params.iter().any(|p| p.instance);
    if of_own || opening.is_some() {
        ui_kit::group_title(ui, &own_title(ru, picked.len()));
    }
    if let Some(g) = &v.group {
        ui.weak(crate::tr_lang(ru, "fam_params.in_group", &[("name", g)]));
    }
    if of_own {
        ui_kit::props(ui, "fam_params.own_list", |ui| fields(ui, true));
    }
    if let Some(o) = opening {
        crate::shell::panels::opening_own(ui, ed, o);
    }
    let asked = egui::Id::new(("ddc.fam_params.pinned", id));
    if let Some((name, text)) = todo {
        let of_type = f.param(&name).is_some_and(|p| !p.instance);
        let pinned = match (of_type, own) {
            (false, _) => 0,
            (true, false) => pinned_of(&ed.model, &reached(v, &name, &text)),
            // a formula is refused for these alone, whatever is pinned
            (true, true) if is_formula(f, &name, &text) => 0,
            (true, true) => (picked.len() - loose_of(v, picked).len()) as u64,
        };
        if pinned > 0 {
            // pinned elements are not moved without being asked about
            ui.data_mut(|d| d.insert_temp::<Asked>(asked, (rk, name, text, pinned, own)));
        } else {
            let list = (own && of_type).then_some(picked);
            apply(ui, ed, v, picked, list, &name, &text, ru);
        }
    }
    ask_pinned(ui, ed, v, picked, rk, ru);
    offer_rename(ui, ed, v, ru);
    show_if(ui, ed, v, ru);
    dim_to_param(ui, ed, v, id, ru);
}

/// A formula, or a value in place of one: the parameter changes for every type of the family.
fn is_formula(f: &Family, name: &str, text: &str) -> bool {
    text.trim().starts_with('=') || f.param(name).is_some_and(|p| p.formula.is_some()) || f.ext.has_text_formula(name)
}

/// The types a type parameter changes with `text`.
fn reached(v: &View, name: &str, text: &str) -> Vec<i64> {
    match is_formula(&v.family, name, text) {
        true => v.types.rows.iter().map(|r| r.id).collect(),
        false => vec![v.ctype],
    }
}

/// A change waiting for the answer: revision, parameter, text, pinned elements, only the selected.
type Asked = ((u64, u64), String, String, u64, bool);

/// Those of `picked` that are not pinned.
fn loose_of(v: &View, picked: &[Picked]) -> Vec<Picked> {
    picked.iter().filter(|p| v.loose.iter().any(|l| l.0 == p.0)).copied().collect()
}

/// The question before a type change that would move pinned elements.
fn ask_pinned(ui: &mut egui::Ui, ed: &mut Editor, v: &View, picked: &[Picked], rk: (u64, u64), ru: bool) {
    let id = picked[0].0;
    let key = egui::Id::new(("ddc.fam_params.pinned", id));
    let Some((_, name, text, pinned, own)) = ui
        .data(|d| d.get_temp::<Asked>(key))
        .filter(|x| x.0 == rk)
    else {
        return;
    };
    let rest = if own { loose_of(v, picked) } else { v.loose.clone() };
    let th = ddc_ui::theme::of(ui.ctx());
    ui.label(crate::tr_lang(ru, "fam_params.pinned", &[("n", &pinned.to_string())]));
    let (mut all, mut loose, mut cancel) = (false, false, false);
    ui.horizontal_wrapped(|ui| {
        all = Button::secondary(tr_str(ru, "fam_params.pinned_all")).show(ui, &th).clicked();
        let formula = is_formula(&v.family, &name, &text);
        if !rest.is_empty() && !formula {
            loose = Button::secondary(tr_str(ru, "fam_params.pinned_skip")).show(ui, &th).clicked();
        }
        cancel = Button::secondary(tr_str(ru, "pe.cancel")).show(ui, &th).clicked();
    });
    if all || loose || cancel {
        ui.data_mut(|d| d.remove::<Asked>(key));
    }
    if cancel {
        // the field goes back to what the model holds
        ui.data_mut(|d| d.remove::<String>(egui::Id::new(("ddc.fam_params", (id, rk, &name)))));
    }
    if all || loose {
        let alone = if loose { Some(rest.as_slice()) } else { own.then_some(picked) };
        apply(ui, ed, v, picked, alone, &name, &text, ru);
    }
}

/// Writes one field: the whole type, or only `alone`, which then move to a copy of it. An
/// element's own value goes to every one of `picked`.
#[allow(clippy::too_many_arguments)]
fn apply(
    ui: &mut egui::Ui,
    ed: &mut Editor,
    v: &View,
    picked: &[Picked],
    alone: Option<&[Picked]>,
    name: &str,
    text: &str,
    ru: bool,
) {
    let f = &v.family;
    let id = picked[0].0;
    let (fid, ctype) = (v.fid, v.ctype);
    let p = f.param(name);
    let of_type = p.is_some_and(|p| !p.instance);
    let formula = is_formula(f, name, text);
    let total: u64 = v.levels.iter().map(|l| l.1).sum();
    let old = value_of(&ed.model, ctype, f, name);
    let pushes = ed.pushes;
    // what each element takes: "+200" adds to its own value
    let each: Vec<(i64, String)> = if of_type || formula {
        vec![(id, text.to_string())]
    } else {
        let now = |c: i64| ed.model.component(c).map(|s| shown(f, name, &v.type_vals, &s.values)).unwrap_or_default();
        let kind = p.map_or(Kind::Text, |p| p.kind);
        picked.iter().map(|&(c, _)| (c, relative(kind, &now(c), text))).collect()
    };
    let r = match alone {
        Some(_) if formula => Err(tr_str(ru, "fam_params.formula_all").to_string()),
        Some(list) => {
            let (list, n, t) = (list.to_vec(), name.to_string(), text.to_string());
            try_run(ed, move |m| through_pins(m, &[ctype], |m| commit_own(m, fid, ctype, &list, &n, &t)))
        }
        None => {
            let (n, list) = (name.to_string(), each.clone());
            let types = if of_type { reached(v, name, text) } else { vec![] };
            try_run(ed, move |m| {
                through_pins(m, &types, |m| list.iter().try_for_each(|(c, t)| commit_param(m, *c, fid, &n, t)))
            })
        }
    };
    if let Err(why) = r {
        let mut why = format!("{}: {why}", f.label(name));
        if let Some(range) = allowed(&mut ed.model, v, alone, &each, name, text, ru) {
            why = format!("{} · {range}", why.trim_end_matches('.'));
        }
        // the typed text stays in its field with the reason
        let key = ed.cache_key();
        ui.data_mut(|d| {
            d.insert_temp(egui::Id::new(("ddc.fam_params", (id, key, name.to_string()))), text.to_string());
            d.insert_temp(fault_id(id), Fault { key, name: name.to_string(), why });
        });
        return;
    }
    let Some(entry) = ed.entry_since(pushes) else {
        return;
    };
    let mut made = None;
    let (n, mark) = match alone {
        Some(list) => {
            let now = ed.model.component(list[0].0).map_or(ctype, |c| c.ctype);
            made = ed.model.comp_types(fid).ok().and_then(|t| t.into_iter().find(|t| t.0 == now)).map(|t| t.1);
            (list.len() as u64, Some((fid, now)))
        }
        None if formula => (ed.model.family_comp_count(fid).unwrap_or(total), Some((fid, 0))),
        None if of_type => (total, Some((fid, ctype))),
        // the changed ones are the selected ones
        None => (each.len() as u64, None),
    };
    say_changed(ed, entry, n, made.as_deref(), mark.map(|(f, t)| Act::Comp(f, t)), ru);
    if !of_type {
        return;
    }
    let now = value_of(&ed.model, ctype, f, name);
    if let (None, false, Some(a), Some(b), Some(was)) = (alone, formula, old, now, v.type_name.as_deref()) {
        if let Some(new) = renamed(was, name, a, b) {
            let offer = Rename { entry, ctype, name: new, change: (id, fid, name.to_string(), text.to_string()) };
            ui.data_mut(|d| d.insert_temp(egui::Id::new("ddc.fam_params.rename"), offer));
        }
    }
}

/// The range a refused length may have here, found by trials nothing is kept of.
fn allowed(
    m: &mut Model,
    v: &View,
    alone: Option<&[Picked]>,
    each: &[(i64, String)],
    name: &str,
    text: &str,
    ru: bool,
) -> Option<String> {
    let of_type = !v.family.param(name)?.instance;
    let touched = match alone {
        Some(list) => list.len() as u64,
        None if of_type => v.levels.iter().map(|l| l.1).sum(),
        None => each.len() as u64,
    };
    if is_formula(&v.family, name, text) {
        return None;
    }
    // "+100" over differing values made another length of each: one range would be untrue
    let text = if of_type { text } else { each.first()?.1.as_str() };
    if text.trim_start().starts_with('+') || (!of_type && each.iter().any(|e| e.1 != text)) {
        return None;
    }
    let bad = typed_length(&v.family, name, text).filter(|_| touched <= TRIAL_ELEMENTS)?;
    let own = v.inst_vals.iter().find(|x| x.0 == name).map(|x| &x.1);
    let now = match own {
        Some(Value::Num(x)) => *x,
        _ => value_of(m, v.ctype, &v.family, name)?,
    };
    length_range(m, now, bad, ru, |m, x| {
        let t = format!("{x}m");
        match alone {
            Some(list) => through_pins(m, &[v.ctype], |m| commit_own(m, v.fid, v.ctype, list, name, &t)),
            None => {
                let types = if of_type { vec![v.ctype] } else { vec![] };
                through_pins(m, &types, |m| each.iter().try_for_each(|(c, _)| commit_param(m, *c, v.fid, name, &t)))
            }
        }
    })
}

fn offer_rename(ui: &mut egui::Ui, ed: &mut Editor, v: &View, ru: bool) {
    let key = egui::Id::new("ddc.fam_params.rename");
    let Some(o) = ui.data(|d| d.get_temp::<Rename>(key)) else {
        return;
    };
    let taken = v.types.rows.iter().any(|r| r.name == o.name);
    if o.ctype != v.ctype || taken || ed.top_entry() != Some(o.entry) {
        return;
    }
    let th = ddc_ui::theme::of(ui.ctx());
    let label = crate::tr_lang(ru, "fam_params.rename", &[("name", &o.name)]);
    if !Button::secondary(&label).show(ui, &th).clicked() {
        return;
    }
    ui.data_mut(|d| d.remove::<Rename>(key));
    let total: u64 = v.levels.iter().map(|l| l.1).sum();
    let done = rewrite_step(ed, o.entry, move |m| {
        let (inst, fid, name, text) = &o.change;
        through_pins(m, &[o.ctype], |m| commit_param(m, *inst, *fid, name, text))?;
        m.rename_type(ddc_model::TypeRef::new(ddc_model::TypeKind::Comp, o.ctype), &o.name)
    });
    if let Some(entry) = done {
        say_changed(ed, entry, total, None, Some(Act::Comp(v.fid, v.ctype)), ru);
    }
}

fn show_if(ui: &mut egui::Ui, ed: &mut Editor, v: &View, ru: bool) {
    let f = &v.family;
    let targets: Vec<&str> = f
        .solids
        .iter()
        .map(|s| s.name.as_str())
        .chain(f.ext.nests.iter().map(|n| n.name.as_str()))
        .collect();
    if targets.is_empty() {
        return;
    }
    ui_kit::group_title(ui, tr_str(ru, "fam_params.show_if"));
    let sid = egui::Id::new(("ddc.fam_params.show_if", v.fid));
    let mut sel = ui.data(|d| d.get_temp::<usize>(sid)).unwrap_or(0).min(targets.len() - 1);
    let mut todo = None;
    ui_kit::props(ui, "fam_params.show_if", |ui| {
        ui_kit::kv_dropdown(ui, tr_str(ru, "fam_params.body"), sid, &mut sel, &targets);
        let target = targets[sel];
        let cur = f
            .ext
            .visible
            .iter()
            .find(|x| x.0 == target)
            .map(|x| expr_text(&x.1))
            .unwrap_or_default();
        let (bid, mut b) = buf(ui, ("show_if", v.fid, target, cur.clone()), || cur.clone());
        if let Some(t) = ui_kit::kv_edit(ui, tr_str(ru, "fam_params.condition"), &mut b, "", tr_str(ru, "fam_params.tip_condition"))
            .filter(|t| t.trim() != cur.trim())
        {
            todo = Some((target.to_string(), t));
        }
        ui.data_mut(|d| d.insert_temp(bid, b));
    });
    ui.data_mut(|d| d.insert_temp(sid, sel));
    if let Some((target, cond)) = todo {
        let fid = v.fid;
        run(ed, move |m| m.family_set_visible(fid, &target, Some(cond.as_str())));
    }
}

fn dim_to_param(ui: &mut egui::Ui, ed: &mut Editor, v: &View, id: i64, ru: bool) {
    if v.planes.len() < 2 {
        return;
    }
    ui_kit::group_title(ui, tr_str(ru, "fam_params.dim"));
    let names: Vec<&str> = v.planes.iter().map(|p| p.name.as_str()).collect();
    let (aid, bid) = (
        egui::Id::new(("ddc.fam_params.dim_a", v.fid)),
        egui::Id::new(("ddc.fam_params.dim_b", v.fid)),
    );
    let mut a = ui.data(|d| d.get_temp::<usize>(aid)).unwrap_or(0).min(names.len() - 1);
    let mut b = ui.data(|d| d.get_temp::<usize>(bid)).unwrap_or(1).min(names.len() - 1);
    let (nid, mut name) = buf(ui, ("dim_name", v.fid), String::new);
    let iid = egui::Id::new(("ddc.fam_params.dim_inst", v.fid));
    let mut inst = ui.data(|d| d.get_temp::<bool>(iid)).unwrap_or(false);
    let mut go = false;
    ui_kit::props(ui, "fam_params.dim", |ui| {
        ui_kit::kv_dropdown(ui, tr_str(ru, "fam_params.from"), aid, &mut a, &names);
        ui_kit::kv_dropdown(ui, tr_str(ru, "fam_params.to"), bid, &mut b, &names);
        if ui_kit::kv_edit(ui, tr_str(ru, "fam_params.name"), &mut name, "", tr_str(ru, "fam_params.tip_name")).is_some() {
            go = true;
        }
    });
    let th = ddc_ui::theme::of(ui.ctx());
    ddc_ui::widgets::checkbox(ui, &th, &mut inst, tr_str(ru, "fam_params.instance"));
    if Button::secondary(tr_str(ru, "fam_params.make")).show(ui, &th).clicked() {
        go = true;
    }
    ui.data_mut(|d| {
        d.insert_temp(aid, a);
        d.insert_temp(bid, b);
        d.insert_temp(iid, inst);
        d.insert_temp(nid, name.clone());
    });
    if go && !name.trim().is_empty() {
        let (pa, pb) = (names[a].to_string(), names[b].to_string());
        run(ed, move |m| m.comp_dim_to_param(id, &pa, &pb, &name, inst));
    }
}

fn types(ui: &mut egui::Ui, ed: &mut Editor, v: &View, ru: bool) {
    let t = &v.types;
    egui::Grid::new(("ddc.fam_params.types", v.fid)).striped(true).show_sided(ui, ("ddc.fam_params.types", v.fid), |ui| {
        ui.strong(tr_str(ru, "fam_params.type"));
        for c in &t.columns {
            ui.strong(v.family.label(&c.name));
        }
        ui.end_row();
        for r in &t.rows {
            let cur = if r.id == v.ctype { "● " } else { "" };
            ui.label(format!("{cur}{}", r.name));
            for (c, x) in t.columns.iter().zip(&r.values) {
                ui.label(value_text(c.kind, x));
            }
            ui.end_row();
        }
    });
    let th = ddc_ui::theme::of(ui.ctx());
    if Button::secondary(tr_str(ru, "fam_params.copy")).show(ui, &th).clicked() {
        ui.ctx().copy_text(types_tsv(t));
    }
    let (pid, mut paste) = buf(ui, ("paste", v.fid), String::new);
    ui.add(
        egui::TextEdit::multiline(&mut paste)
            .hint_text(tr_str(ru, "fam_params.paste_hint"))
            .desired_rows(3),
    );
    let apply = Button::secondary(tr_str(ru, "fam_params.paste")).show(ui, &th).clicked()
        && !paste.trim().is_empty();
    if apply {
        let (fid, text) = (v.fid, paste.clone());
        let before = ed.revision;
        run(ed, move |m| m.family_paste_types(fid, &text).map(|_| ()));
        if ed.revision != before {
            paste.clear();
        }
    }
    ui.data_mut(|d| d.insert_temp(pid, paste));
}

#[cfg(test)]
#[path = "fam_params_ui_tests.rs"]
mod scope_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::CompSpec;

    const DEF: &str = "family Board\ncategory furniture\nparam Width length type 800mm\n\
        param Half length type = Width / 2\nparam Tag text instance \"A\"\nparam Finish text type \"Dark Oak\"\n\
        ref Left x = 0\nref Right x = 800mm\n\
        extrude Plate rect(Left, 0, Right, 20mm) z(0, 20mm)\ntype \"T1\" Width=800mm\n";

    #[test]
    fn a_family_value_keeps_the_point_as_decimal_in_german() {
        let old = crate::units::ui_decimal_mark();
        crate::units::set_ui_decimal_mark(crate::units::DecimalMark::Comma);
        let got = crate::with_test_locale(ddc_ui::Lang::De, || value_src(Kind::Length, "1.200"));
        crate::units::set_ui_decimal_mark(old);
        assert_eq!(got, Ok("0.0012m".to_string()));
    }

    fn fx() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 3.0).unwrap();
        let fid = m.load_family(DEF).unwrap();
        let t = m.comp_type_id(fid, "T1").unwrap().unwrap();
        let id = m.add_component(&CompSpec::at(level, t, 0.0, 0.0)).unwrap();
        (m, fid, id)
    }

    #[test]
    fn fields_show_formulas_and_values() {
        let (m, fid, id) = fx();
        let v = read(&m, id).unwrap();
        assert_eq!(v.fid, fid);
        assert!(shown(&v.family, "Half", &v.type_vals, &v.inst_vals).starts_with("= "));
        assert_eq!(shown(&v.family, "Tag", &v.type_vals, &v.inst_vals), "A");
    }

    #[test]
    fn a_field_sets_a_value_or_a_formula() {
        let (mut m, fid, id) = fx();
        commit_param(&mut m, id, fid, "Tag", "B").unwrap();
        assert!(m.component(id).unwrap().values.contains(&("Tag".into(), Value::Text("B".into()))));
        commit_param(&mut m, id, fid, "Width", "= 600mm + 200mm").unwrap();
        assert!(m.family(fid).unwrap().param("Width").unwrap().formula.is_some());
        commit_param(&mut m, id, fid, "Width", "900mm").unwrap();
        let f = m.family(fid).unwrap();
        assert!(f.param("Width").unwrap().formula.is_none());
    }

    #[test]
    fn copied_types_paste_back_unchanged() {
        let (mut m, fid, _) = fx();
        let t = m.family_types_table(fid).unwrap();
        let tsv = types_tsv(&t);
        assert!(tsv.starts_with("Type\tWidth"), "{tsv}");
        m.family_paste_types(fid, &tsv).unwrap();
        assert_eq!(m.family_types_table(fid).unwrap(), t);
    }
}
