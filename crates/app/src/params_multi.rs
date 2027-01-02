// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Project parameters of a multi-selection: the parameters of the active category with the
//! shared value or `<varies>`; one edit writes every selected element in one undo step. A mixed
//! value is never written unless its field is edited.
use crate::editor::{Editor, Sel};
use crate::params_ui::ext as pext;
use crate::shell::prop_head;
use crate::ui_kit as kit;
use ddc_model::{PVal, ParamDef};
use std::collections::HashSet;
use std::sync::Arc;

/// One parameter over the selection.
#[derive(Clone)]
pub struct MRow {
    pub def: ParamDef,
    /// The value all elements hold (`Some(None)`: none set); `None` when they differ.
    pub common: Option<Option<PVal>>,
    /// Elements whose value of this parameter is locked.
    pub locked: usize,
    pub ext: pext::Info,
}

/// The parameter category of the first element and the selected elements that share it.
pub fn targets(ed: &Editor, sels: &[Sel]) -> (String, Vec<(&'static str, i64)>) {
    let refs: Vec<(&'static str, i64)> =
        sels.iter().filter_map(|s| crate::phase_ui::sel_ref(*s)).collect();
    let cats = ed.model.categories_of(&refs).unwrap_or_default();
    let Some(cat) = refs.iter().find_map(|r| cats.get(r).copied()) else {
        return (String::new(), vec![]);
    };
    let out = refs.into_iter().filter(|r| cats.get(r) == Some(&cat)).collect();
    (cat.to_string(), out)
}

/// Rows of the category's parameters over `targets`. The values, types and locks are each read
/// once, not per element.
pub fn rows(ed: &Editor, cat: &str, targets: &[(&'static str, i64)]) -> Vec<MRow> {
    let defs = ed.model.params_for(cat).unwrap_or_default();
    if defs.is_empty() {
        return vec![];
    }
    let types = if defs.iter().any(|d| d.spec.per_type) {
        ed.model.types_of_rows(targets).unwrap_or_default()
    } else {
        Default::default()
    };
    let locks: HashSet<(String, i64, String)> = ed.model.param_locks().unwrap_or_default().into_iter().collect();
    defs.into_iter()
        .map(|def| {
            let held = ed.model.param_values(def.id).unwrap_or_default();
            let name = def.spec.name.trim().to_string();
            let mut common: Option<Option<PVal>> = None;
            let (mut differs, mut locked) = (false, 0);
            for &(kind, id) in targets {
                // the row that holds the value: the type row for a type parameter
                let at = if def.spec.per_type { types.get(&(kind, id)).copied() } else { Some((kind, id)) };
                // a type row holds its own value: `kind` names the type table itself
                let holder = at.or_else(|| ddc_model::PARAM_TYPE_OF.iter().any(|t| t.1 == kind).then_some((kind, id)));
                let v = holder.and_then(|(k, i)| held.get(&(k.to_string(), i)).cloned());
                match &common {
                    Some(f) => differs |= *f != v,
                    None => common = Some(v),
                }
                if !locks.is_empty() && at.is_some_and(|(k, i)| locks.contains(&(k.to_string(), i, name.clone()))) {
                    locked += 1;
                }
            }
            let common = if differs { None } else { Some(common.flatten()) };
            let ext = pext::info(ed, &def, None, crate::ui_lang_now());
            MRow { def, common, locked, ext }
        })
        .collect()
}

/// What the block shows: model key, selection, category, its elements, its rows.
type Shown = ((u64, u64), Vec<Sel>, String, Vec<(&'static str, i64)>, Vec<MRow>);

/// Project parameters block of the multi panel; nothing when the category has none.
pub fn show(ui: &mut egui::Ui, ed: &mut Editor, ru: bool, sels: &[Sel]) {
    let rk = ed.cache_key();
    let ck = egui::Id::new(("ddc.pparam.multi", crate::tr_str(ru, "params_ext.is_default")));
    // read again only for another selection or a changed model, not every frame
    let hit = ui.data(|d| d.get_temp::<Arc<Shown>>(ck)).filter(|c| c.0 == rk && c.1 == sels);
    let shown = hit.unwrap_or_else(|| {
        let (cat, tg) = targets(ed, sels);
        let rows = if tg.is_empty() { vec![] } else { rows(ed, &cat, &tg) };
        let shown = Arc::new((rk, sels.to_vec(), cat, tg, rows));
        ui.data_mut(|d| d.insert_temp(ck, shown.clone()));
        shown
    });
    let (cat, tg, rows) = (shown.2.clone(), &shown.3, shown.4.clone());
    if rows.is_empty() {
        return;
    }
    let u = ed.tool.units;
    let th = ddc_ui::theme::of(ui.ctx());
    let varies = crate::tr_str(ru, "type_dialog.panels.varies");
    let tip = crate::tr_str(ru, "lnp.params_tip");
    let fk = egui::Id::new("ddc.pparam.multi.focus");
    let mut focus: Option<(i64, String)> = ui.data(|d| d.get_temp(fk));
    let mut commit: Option<(i64, String)> = None;
    let open = kit::heading_keyed(
        ui,
        &prop_head::section_key(&cat, "sketch_edit.props_title"),
        crate::tr_str(ru, "sketch_edit.props_title"),
        Some(rows.len()),
    );
    if let Some(mut rows_ui) = kit::rows_of(ui, open, "sel.pparam.multi") {
        let ui = rows_ui.ui();
        kit::props(ui, "sel.pparam.multi", |ui| {
            for r in &rows {
                let d = &r.def;
                kit::pins::own_name(&d.spec.name);
                let mut key = d.spec.name.clone();
                if d.spec.per_type {
                    key += crate::tr_str(ru, "sketch_edit.per_type_suffix");
                }
                let cur = match &r.common {
                    Some(v) => crate::params_ui::shown(v, d.spec.ptype, u, ru),
                    None => String::new(),
                };
                let unit = pext::unit_of(d, u);
                if r.ext.formula {
                    let v = if r.common.is_none() { varies } else { cur.as_str() };
                    pext::computed_cell(ui, &key, v, unit, &r.ext);
                    continue;
                }
                if r.locked >= tg.len() {
                    // every value is locked: read only, as on one element
                    let v = if r.common.is_none() { varies.to_string() } else { cur };
                    kit::kv(ui, &key, v);
                    continue;
                }
                if !r.ext.choices.is_empty() {
                    let mut items: Vec<&str> = r.ext.choices.iter().map(String::as_str).collect();
                    let n = items.len();
                    let mut at = match &r.common {
                        Some(v) => {
                            let held = v.as_ref().map(|v| v.text()).unwrap_or_default();
                            pext::index(d.spec.ptype, &held, &r.ext.choices)
                        }
                        None => {
                            items.push(varies);
                            n
                        }
                    };
                    let id = ("ddc.pparam.multi.yn", d.id);
                    let c = kit::kv_dropdown(ui, &key, id, &mut at, &items);
                    if c.changed() && at < n {
                        commit = Some((d.id, pext::commit(d.spec.ptype, at, &r.ext.choices)));
                    }
                    continue;
                }
                let mut buf = match &focus {
                    Some((k, b)) if *k == d.id => b.clone(),
                    _ => cur.clone(),
                };
                let hint = if r.common.is_none() { varies } else { "" };
                let align = if d.spec.ptype.textual() {
                    egui::Align::LEFT
                } else {
                    egui::Align::RIGHT
                };
                let own_tip = if r.ext.tip.is_empty() { tip.to_string() } else { format!("{}\n{tip}", r.ext.tip) };
                let resp = kit::kv_text(ui, &key, &mut buf, unit, &own_tip, hint, align);
                if resp.has_focus() {
                    focus = Some((d.id, buf));
                } else if focus.as_ref().is_some_and(|f| f.0 == d.id) {
                    // Enter, Tab and a click elsewhere write a changed text; Esc drops it
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if kit::field_end(resp.lost_focus(), enter, esc, buf != cur)
                        == kit::FieldEnd::Apply
                    {
                        commit = Some((d.id, buf));
                    }
                    focus = None;
                }
            }
        });
        if let Some(n) = rows.iter().map(|r| r.locked).max().filter(|n| *n > 0) {
            kit::hint(ui, crate::tr_lang(ru, "lnp.locked_hint", &[("n", &n.to_string())]));
        }
    }
    ui.data_mut(|d| match &focus {
        Some(f) => {
            d.insert_temp(fk, f.clone());
        }
        None => {
            d.remove::<(i64, String)>(fk);
        }
    });
    if let Some((pid, text)) = commit {
        crate::schedule::extra::edit_param_many(ed, pid, &tg, text.trim());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wall_tool::{Event, Mode};
    use ddc_model::ParamType;
    use ddc_geom::v2;

    fn room() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Rect);
        ed.handle(Event::Move(v2(0.0, 0.0)));
        ed.handle(Event::Press(v2(0.0, 0.0)));
        ed.handle(Event::Move(v2(6.0, 4.0)));
        ed.handle(Event::Release(v2(6.0, 4.0)));
        ed.set_mode(Mode::Select);
        ed
    }

    fn mark(ed: &mut Editor, ptype: ParamType) -> i64 {
        let pid = ed
            .model
            .add_param(&ddc_model::ParamSpec {
                name: "Mark".into(),
                ptype,
                per_type: false,
                unit: String::new(),
                group: String::new(),
                guid: None,
                categories: vec!["wall".into()],
            })
            .unwrap();
        ed.reload().unwrap();
        pid
    }

    #[test]
    fn a_formula_and_a_default_show_in_the_rows_and_in_the_schedule() {
        use ddc_model::{PVal, ParamExt, ParamSpec};
        let mut ed = room();
        let spec = |name: &str, ptype| ParamSpec {
            name: name.into(),
            ptype,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["wall".into()],
        };
        let base = ParamExt { default: Some(PVal::Num(2.0)), tooltip: "Clear".into(), ..Default::default() };
        let twice = ParamExt { formula: Some("Base * 2".into()), ..Default::default() };
        ed.model.save_param(None, &spec("Base", ParamType::Number), &base).unwrap();
        let pid = ed.model.save_param(None, &spec("Twice", ParamType::Number), &twice).unwrap();
        ed.reload().unwrap();
        let sels: Vec<Sel> = ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        let (cat, tg) = targets(&ed, &sels);
        let rows = rows(&ed, &cat, &tg);
        assert_eq!(rows[0].common, Some(Some(PVal::Num(2.0))));
        assert!(rows[0].ext.tip.contains("Clear") && !rows[0].ext.formula);
        assert_eq!(rows[1].common, Some(Some(PVal::Num(4.0))));
        assert!(rows[1].ext.formula && rows[1].ext.tip.contains("Base * 2"));
        let tb = crate::schedule::build(&ed, crate::schedule::Cat::Walls);
        let c = tb.cols.iter().position(|c| c.key == format!("p:{pid}")).expect("the column");
        assert_eq!(tb.cols[c].edit, crate::schedule::Edit::No);
        assert!(tb.rows.iter().all(|r| matches!(r.vals[c], crate::schedule::Val::N(x) if x == 4.0)));
        assert_eq!(crate::schedule::extra::edit_param_many(&mut ed, pid, &tg, "7"), 0);
        assert_eq!(ed.model.param_values(pid).unwrap().len(), sels.len());
    }

    #[test]
    fn the_rows_read_as_often_for_many_elements_as_for_few() {
        let mut ed = room();
        let pid = mark(&mut ed, ParamType::Text);
        let wt: i64 = ed.model.sql().query_row("SELECT min(id) FROM wall_type", [], |r| r.get(0)).unwrap();
        let level = ed.level;
        let ids: Vec<i64> = (0..200)
            .map(|i| {
                let y = 20.0 + i as f64;
                let spec = ddc_model::WallSpec { a: (0.0, y), b: (3.0, y), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
                ed.model.add_wall(&spec).unwrap()
            })
            .collect();
        ed.reload().unwrap();
        crate::schedule::extra::edit_param_many(&mut ed, pid, &[("wall", ids[0])], "A-1");
        let sels: Vec<Sel> = ids.iter().map(|i| Sel::Wall(*i)).collect();
        ed.model.count_sql().unwrap();
        let mut cost = vec![];
        for sels in [&sels[..20], &sels[..]] {
            ddc_model::sql_count::take();
            let (cat, tg) = targets(&ed, sels);
            let got = rows(&ed, &cat, &tg);
            cost.push(ddc_model::sql_count::take().statements);
            assert_eq!(tg.len(), sels.len());
            assert_eq!(got[0].common, None, "one wall has a mark, the others none");
        }
        assert_eq!(cost[0], cost[1], "not a query per element");
    }

    #[test]
    fn three_walls_mark_writes_three_values_in_one_undo_step() {
        let mut ed = room();
        let pid = mark(&mut ed, ParamType::Text);
        let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).take(3).collect();
        let sels: Vec<Sel> = ids.iter().map(|i| Sel::Wall(*i)).collect();
        let (cat, tg) = targets(&ed, &sels);
        assert_eq!((cat.as_str(), tg.len()), ("wall", 3));
        let d0 = ed.undo_len();
        assert_eq!(crate::schedule::extra::edit_param_many(&mut ed, pid, &tg, "A-1"), 3);
        let text = Some(PVal::Text("A-1".into()));
        for &id in &ids {
            assert_eq!(ed.model.param_value(pid, "wall", id).unwrap(), text);
        }
        assert_eq!(ed.undo_len(), d0 + 1);
        let r = rows(&ed, &cat, &tg);
        assert_eq!(r.len(), 1);
        assert!(r[0].common == Some(text.clone()), "shared value shown");
        ed.undo();
        for &id in &ids {
            assert_eq!(ed.model.param_value(pid, "wall", id).unwrap(), None);
        }
        // the same value again writes nothing and leaves no step
        ed.redo();
        let d1 = ed.undo_len();
        assert_eq!(crate::schedule::extra::edit_param_many(&mut ed, pid, &tg, "A-1"), 0);
        assert_eq!(ed.undo_len(), d1);
    }

    #[test]
    fn mixed_values_read_as_varies_and_stay_until_edited() {
        let mut ed = room();
        let pid = mark(&mut ed, ParamType::Number);
        let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).take(2).collect();
        crate::schedule::extra::edit_param(&mut ed, pid, "wall", ids[0], "5");
        let sels: Vec<Sel> = ids.iter().map(|i| Sel::Wall(*i)).collect();
        let (cat, tg) = targets(&ed, &sels);
        let r = rows(&ed, &cat, &tg);
        assert!(r[0].common.is_none(), "5 and nothing differ");
        // invalid text: refused, nothing written, no step
        let d0 = ed.undo_len();
        assert_eq!(crate::schedule::extra::edit_param_many(&mut ed, pid, &tg, "abc"), 0);
        assert_eq!(ed.undo_len(), d0);
        assert_eq!(ed.status_severity(), Some(crate::status::Severity::Refusal));
        assert_eq!(ed.model.param_value(pid, "wall", ids[0]).unwrap(), Some(PVal::Num(5.0)));
        assert_eq!(ed.model.param_value(pid, "wall", ids[1]).unwrap(), None);
    }

    #[test]
    fn locked_values_are_kept_and_counted() {
        let mut ed = room();
        let pid = mark(&mut ed, ParamType::Text);
        let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).take(2).collect();
        ed.model.set_param_lock(&[("wall", ids[0], "Mark")]).unwrap();
        let sels: Vec<Sel> = ids.iter().map(|i| Sel::Wall(*i)).collect();
        let (cat, tg) = targets(&ed, &sels);
        assert_eq!(rows(&ed, &cat, &tg)[0].locked, 1);
        assert_eq!(crate::schedule::extra::edit_param_many(&mut ed, pid, &tg, "B"), 1);
        assert_eq!(ed.model.param_value(pid, "wall", ids[0]).unwrap(), None);
        let b = Some(PVal::Text("B".into()));
        assert_eq!(ed.model.param_value(pid, "wall", ids[1]).unwrap(), b);
        let st = ed.status.clone().unwrap_or_default();
        assert!(st.contains(&crate::tr("locked_values.kept", &[("n", "1")])), "{st}");
        assert!(st.contains(&crate::tr("lnp.params_changed", &[("n", "1")])), "{st}");
    }

    #[test]
    fn mixed_category_keeps_the_first_category() {
        let mut ed = room();
        mark(&mut ed, ParamType::Text);
        let w = ed.walls[0].id;
        let sels = [Sel::Wall(w), Sel::Wall(ed.walls[1].id)];
        let (cat, tg) = targets(&ed, &sels);
        assert_eq!(cat, "wall");
        assert_eq!(tg, vec![("wall", w), ("wall", ed.walls[1].id)]);
        assert!(targets(&ed, &[]).1.is_empty());
    }

    #[test]
    fn texts_exist_in_both_languages() {
        for key in ["lnp.params_changed", "lnp.params_same", "lnp.params_tip", "lnp.locked_hint"] {
            let (en, ru) = (crate::tr_str(false, key), crate::tr_str(true, key));
            assert_ne!(en, key);
            assert_ne!(ru, key);
            assert_ne!(en, ru, "{key}");
        }
    }
}
