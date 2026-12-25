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
    Some(View {
        fid,
        ctype: s.ctype,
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
fn value_src(kind: Kind, s: &str) -> Result<String, String> {
    let s = s.trim();
    if kind.is_text() {
        return Ok(format!("\"{}\"", s.trim_matches('"').replace('"', "'")));
    }
    let bare = crate::units::parse_locale_number(s, crate::units::ui_decimal_mark()).is_ok();
    if kind == Kind::Length && bare {
        let m = crate::units::parse_length(s, crate::units::active_units()).map_err(|e| format!("{e:?}"))?;
        return Ok(format!("{m}m"));
    }
    Ok(s.to_string())
}

/// Applies a field: `= …` sets a formula; a value goes on the instance or its type.
pub fn commit_param(m: &mut Model, inst: i64, fid: i64, name: &str, text: &str) -> Result<(), ddc_model::Error> {
    let f = m.family(fid)?;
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
    match ed.run_op(OpFn(Arc::new(f))) {
        Ok(()) => ed.revision += 1,
        Err(e) => ed.status = Some(e.to_string()),
    }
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

pub fn props(ui: &mut egui::Ui, ed: &mut Editor, ru: bool) {
    let Some(Sel::Comp(id)) = ed.selection.first().copied() else {
        return;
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
        return;
    };
    rule_notes(ui, ed, id);
    if ui_kit::heading(ui, tr_str(ru, "fam_params.title")) {
        params(ui, ed, &v, id, rk, ru);
    }
    if ui_kit::heading(ui, tr_str(ru, "fam_params.types")) {
        types(ui, ed, &v, ru);
    }
}

fn params(ui: &mut egui::Ui, ed: &mut Editor, v: &View, id: i64, rk: (u64, u64), ru: bool) {
    let f = &v.family;
    let mut todo: Option<(String, String)> = None;
    ui_kit::props(ui, "fam_params.list", |ui| {
        for p in &f.params {
            let was = shown(f, &p.name, &v.type_vals, &v.inst_vals);
            let (bid, mut b) = buf(ui, (id, rk, &p.name), || was.clone());
            let tip = tr_str(ru, if p.instance { "fam_params.tip_instance" } else { "fam_params.tip_type" });
            // Enter or leaving an untouched field writes nothing
            if let Some(t) = ui_kit::kv_edit(ui, f.label(&p.name), &mut b, "", tip).filter(|t| t.trim() != was.trim()) {
                todo = Some((p.name.clone(), t));
            }
            if let Some(s) = f.source_of(&p.name, v.type_name.as_deref()) {
                crate::value_src_ui::cite_marker(ui, s, ru);
            }
            ui.data_mut(|d| d.insert_temp(bid, b));
        }
    });
    if let Some((name, text)) = todo {
        let fid = v.fid;
        run(ed, move |m| commit_param(m, id, fid, &name, &text));
    }
    show_if(ui, ed, v, ru);
    dim_to_param(ui, ed, v, id, ru);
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
