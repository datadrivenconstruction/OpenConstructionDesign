// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Data for the shared type picker: rows, subtitle and texts of the wall type fields.
use crate::fault::Said as _;
use crate::editor::WallType;
use crate::units::{display_length_lang, Units};
use crate::editor::OpFn;
use ddc_model::{TypeKind, TypeRef};
use ddc_ui::widgets::type_pick::{Pick, PickItem, PickTexts, TypePick};
use std::sync::Arc;

fn plural(ru: bool, key: &str, n: u64) -> String {
    crate::tr_n_lang(ru, key, n)
}

/// `300 mm · 3 layers`, with the unit and the noun in the given language.
pub(super) fn detail(t: &WallType, u: Units, ru: bool) -> String {
    format!(
        "{} \u{b7} {}",
        display_length_lang(t.thickness(), u, crate::units::lang_of(ru)),
        plural(ru, "type_pick.pick.layers", t.layers.len() as u64)
    )
}

pub(crate) fn items(types: &[WallType], u: Units, ru: bool) -> Vec<PickItem> {
    types
        .iter()
        .map(|t| PickItem {
            id: t.id,
            name: t.name.clone(),
            detail: detail(t, u, ru),
        })
        .collect()
}

/// Door/window types of the loaded families: `Family: Type`, `900 mm x 2100 mm`, the family
/// named as in the family picker.
pub(crate) fn opening_items(rows: &[ddc_model::OpeningTypeRow], u: Units, lang: ddc_ui::Lang) -> Vec<PickItem> {
    let l = |v: f64| display_length_lang(v, u, lang);
    rows.iter()
        .map(|r| PickItem {
            id: r.id,
            name: format!(
                "{}: {}",
                super::panels::library_win::family_label_in(lang, &r.family_name),
                ddc_ui::rtl::isolate_ltr_if(&r.name, lang.is_rtl()),
            ),
            detail: format!("{} x {}", l(r.width), l(r.height)),
        })
        .collect()
}

/// The families of a tool (`fam_pick`): `Family: Type` with its sizes, named as in the picker.
pub(crate) fn family_items(rows: &[crate::fam_pick::Item], u: Units, ru: bool) -> Vec<PickItem> {
    rows.iter()
        .map(|it| PickItem {
            id: crate::fam_pick::id_of(it),
            name: it.menu_name(crate::ui_lang()),
            detail: it.size_text(u, crate::units::lang_of(ru)),
        })
        .collect()
}

pub(crate) fn texts(ru: bool) -> PickTexts {
    PickTexts {
        search: crate::tr_lang(ru, "type_pick.pick.search", &[]),
        empty: crate::tr_lang(ru, "type_pick.pick.empty", &[]),
        edit: crate::tr_lang(ru, "type_pick.pick.edit", &[]),
        mixed: crate::tr_lang(ru, "type_pick.pick.mixed", &[]),
    }
}

/// Texts of a tool's type picker: without a type nothing is mixed, none is chosen yet.
pub(crate) fn texts_tool(ru: bool) -> PickTexts {
    PickTexts { mixed: crate::tr_lang(ru, "params_list.not_set", &[]), ..texts(ru) }
}

/// Texts of the Properties type picker: no "Edit type" row, the button beside it opens the type.
pub(crate) fn texts_props(ru: bool) -> PickTexts {
    PickTexts { edit: String::new(), ..texts(ru) }
}

/// The one "Edit type" button of the Properties panel, right of the type picker.
pub(crate) fn edit_type_button(ui: &mut egui::Ui, icons: &mut ddc_ui::icons::IconCache, th: &ddc_ui::Theme, ru: bool) -> bool {
    let tip = crate::tr_lang(ru, "type_pick.pick.edit", &[]);
    ddc_ui::widgets::icon_button(ui, icons, th, "properties", false, &tip).clicked()
}

/// Width of the type picker in a value cell `cell` wide, leaving room for the button beside it.
pub(crate) fn picker_w(ui: &egui::Ui, th: &ddc_ui::Theme, cell: f32) -> f32 {
    cell - th.d().control - 4.0 - ui.spacing().item_spacing.x
}

/// The Properties type row: label, a picker in the shared value column and the one Edit type
/// button; a name wider than the cell is elided with a tooltip. Returns the pick and whether the
/// button was clicked.
#[allow(clippy::too_many_arguments)]
pub(crate) fn props_type_row(
    ui: &mut egui::Ui,
    th: &ddc_ui::Theme,
    icons: &mut ddc_ui::icons::IconCache,
    ru: bool,
    label: &str,
    salt: &str,
    rows: &[PickItem],
    cur: Option<i64>,
) -> (Option<Pick>, bool) {
    let texts = texts_props(ru);
    crate::ui_kit::kv_widget_w(ui, label, crate::ui_kit::WIDGET_W, |ui, cell| {
        ui.horizontal(|ui| {
            let pick = TypePick::new(salt, rows, cur).texts(texts).width(picker_w(ui, th, cell)).show(ui, th);
            (pick, edit_type_button(ui, icons, th, ru))
        })
        .inner
    })
}

/// Type picker for selected instances of any typed table, through the type store: the list is
/// the types the instances can take (for components, those of their family), the current one
/// shown, or "mixed". A pick gives every instance the type in one undo step.
pub(crate) fn instance_type_pick(
    ui: &mut egui::Ui,
    th: &ddc_ui::Theme,
    ed: &mut crate::editor::Editor,
    table: &str,
    ids: &[i64],
) -> bool {
    let Some(rows) = instance_type_rows(&ed.model, table, ids) else {
        return false;
    };
    let texts = PickTexts {
        edit: String::new(),
        ..texts_current()
    };
    let pick = TypePick::new(("inst.type", table), &rows.items, rows.cur)
        .texts(texts)
        .width(crate::ui_kit::WIDGET_W)
        .show(ui, th);
    match pick {
        Some(Pick::Id(id)) if Some(id) != rows.cur => set_instances_type(ed, table, ids, id),
        _ => false,
    }
}

/// "Type" row of the properties header for selected instances of `table`; nothing is drawn
/// when they have no common type list.
pub(crate) fn type_row(ui: &mut egui::Ui, ed: &mut crate::editor::Editor, table: &str, ids: &[i64]) -> bool {
    if instance_type_rows(&ed.model, table, ids).is_none() {
        return false;
    }
    let th = ddc_ui::theme::of(ui.ctx());
    let mut changed = false;
    crate::ui_kit::props(ui, &format!("{table}.type"), |ui| {
        crate::ui_kit::kv_widget(ui, &crate::tr("props.type", &[]), |ui| {
            changed = instance_type_pick(ui, &th, ed, table, ids);
        });
    });
    changed
}

/// The door or window types to pick from (`kind` by its model name); asked for every frame.
pub(crate) fn opening_type_rows(m: &ddc_model::Model, kind: &str) -> Vec<ddc_model::OpeningTypeRow> {
    let read = || {
        ddc_model::perf::count("props.opening_types", 1);
        m.opening_types(kind)
    };
    m.read_cached("opening_types", i64::from(kind == "door"), 0, read).unwrap_or_default()
}

/// Rows and the common current type of the picker; None when the instances are untyped, gone,
/// or of different families (a component takes only a type of its own family).
#[derive(Clone)]
pub(crate) struct TypeRows {
    pub items: Vec<PickItem>,
    pub cur: Option<i64>,
}

pub(crate) fn instance_type_rows(m: &ddc_model::Model, table: &str, ids: &[i64]) -> Option<TypeRows> {
    // asked for every frame: several queries per instance
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&(table, ids), &mut h);
    let key = std::hash::Hasher::finish(&h) as i64;
    // a failed read is an error, so it is not kept as "no list"
    let read = || {
        ddc_model::perf::count("props.type_rows", 1);
        read_type_rows(m, table, ids)
    };
    m.read_cached("type_rows", key, ids.len() as i64, read).ok().flatten()
}

fn read_type_rows(m: &ddc_model::Model, table: &str, ids: &[i64]) -> Result<Option<TypeRows>, ddc_model::Error> {
    let mut refs = vec![];
    for &id in ids {
        let Some(r) = m.type_ref(table, id)? else { return Ok(None) };
        refs.push(r);
    }
    let Some(&first) = refs.first() else { return Ok(None) };
    let Some(family) = m.type_info(first)?.map(|i| i.family) else { return Ok(None) };
    for &t in &refs {
        if m.type_info(t)?.map(|i| i.family) != Some(family) {
            return Ok(None);
        }
    }
    let items = m
        .types_of(first.kind, family)?
        .into_iter()
        .map(|t| PickItem {
            id: t.r.id,
            name: t.name,
            detail: String::new(),
        })
        .collect();
    let cur = refs.iter().all(|&t| t == first).then_some(first.id);
    Ok(Some(TypeRows { items, cur }))
}

/// Gives instances `ids` of `table` the type `ty` of their kind: one operation, one undo step.
pub(crate) fn set_instances_type(ed: &mut crate::editor::Editor, table: &str, ids: &[i64], ty: i64) -> bool {
    let Some(kind) = TypeKind::of_instances(table) else {
        return false;
    };
    let (table, ids, to) = (table.to_string(), ids.to_vec(), TypeRef::new(kind, ty));
    let f = OpFn(Arc::new(move |m: &mut ddc_model::Model| m.set_instances_type(&table, &ids, to)));
    match ed.run_op(f) {
        Ok(()) => true,
        Err(e) => {
            ed.status = Some(crate::tr("match_type.failed", &[("err", &e.in_words())]));
            false
        }
    }
}

fn texts_current() -> PickTexts {
    PickTexts {
        search: crate::tr("type_pick.pick.search", &[]),
        empty: crate::tr("type_pick.pick.empty", &[]),
        edit: crate::tr("type_pick.pick.edit", &[]),
        mixed: crate::tr("type_pick.pick.mixed", &[]),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_opening_types_are_read_once_while_nothing_changes() {
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        m.keep_reads();
        let reads = |m: &ddc_model::Model| {
            let ran = ddc_model::perf::scoped(|| {
                for _ in 0..3 {
                    super::opening_type_rows(m, "door");
                }
            });
            ran.1.iter().find(|p| p.name == "props.opening_types").map_or(0, |p| p.calls)
        };
        assert_eq!(reads(&m), 1);
        assert_eq!(reads(&m), 0);
        m.add_level("L2", 3.0).unwrap();
        assert_eq!(reads(&m), 1, "a write is followed");
    }

    use super::*;
    use crate::editor::Editor;
    use super::super::{browser, edit_walls, type_dialog, wall_type_editor, with_type_dialog};
    use crate::wall_tool::{Event, Mode};
    use ddc_geom::v2;
    use ddc_ui::widgets::type_pick::filter;

    fn ty(id: i64, name: &str, layers: &[f64]) -> WallType {
        WallType {
            id,
            name: name.into(),
            layers: layers.to_vec(),
        }
    }

    #[test]
    fn subtitle_metric_en_and_ru() {
        let t = ty(1, "A", &[0.1, 0.1, 0.1]);
        assert_eq!(detail(&t, Units::Metric, false), "300\u{a0}mm \u{b7} 3 layers");
        assert_eq!(
            detail(&t, Units::Metric, true),
            "300\u{a0}\u{43c}\u{43c} \u{b7} 3 \u{441}\u{43b}\u{43e}\u{44f}"
        );
        let one = ty(2, "B", &[0.2]);
        assert!(detail(&one, Units::Metric, false).ends_with("1 layer"));
        assert!(detail(&one, Units::Metric, true).ends_with("1 \u{441}\u{43b}\u{43e}\u{439}"));
        let five = ty(3, "C", &[0.05; 5]);
        assert!(detail(&five, Units::Metric, true).ends_with("5 \u{441}\u{43b}\u{43e}\u{451}\u{432}"));
    }

    #[test]
    fn german_layer_counts_are_german() {
        use ddc_ui::i18n::{Catalog, Lang};
        let want = |k: &str| Catalog::new(Lang::De).plural(k, 2);
        crate::with_test_locale(Lang::De, || {
            assert_eq!(plural(false, "type_pick.pick.layers", 2), want("type_pick.pick.layers"));
            assert_ne!(want("type_pick.pick.layers"), Catalog::new(Lang::En).plural("type_pick.pick.layers", 2));
        });
    }

    #[test]
    fn door_types_name_their_family_in_the_interface_language() {
        use ddc_ui::Lang;
        let rows = [ddc_model::OpeningTypeRow {
            id: 1,
            family: 1,
            family_name: "Single Swing Door".into(),
            name: "900".into(),
            width: 0.9,
            height: 2.1,
            kind: "door",
            sill: None,
        }];
        for lang in [Lang::De, Lang::Fr] {
            let own = super::super::panels::library_win::family_label_in(lang, "Single Swing Door");
            assert_ne!(own, "Single Swing Door", "{lang:?}: no name of its own");
            let it = opening_items(&rows, Units::Metric, lang);
            assert_eq!(it[0].name, format!("{own}: 900"), "{lang:?}");
        }
    }

    #[test]
    fn subtitle_imperial_uses_feet_and_inches() {
        let t = ty(1, "A", &[0.3048]);
        let s = detail(&t, Units::Imperial, false);
        assert!(s.contains('\'') && s.ends_with("1 layer"), "{s}");
    }

    #[test]
    fn search_by_name_and_by_thickness_over_real_rows() {
        let types = vec![ty(1, "Brick", &[0.1, 0.2]), ty(2, "Gypsum", &[0.0125])];
        let it = items(&types, Units::Metric, false);
        assert_eq!(filter(&it, "gyp"), vec![1]);
        assert_eq!(filter(&it, "300"), vec![0]);
        assert_eq!(filter(&it, "2 layers"), vec![0]);
        assert!(filter(&it, "nothing").is_empty());
    }

    #[test]
    fn mixed_label_in_both_languages() {
        assert_eq!(texts(false).mixed, "Mixed");
        assert_eq!(texts_tool(false).mixed, "Not set");
        assert_eq!(texts(true).mixed, "\u{420}\u{430}\u{437}\u{43d}\u{44b}\u{435}");
        assert_eq!(texts(false).edit, "Edit type\u{2026}");
        assert!(!texts(true).empty.is_empty() && !texts(true).search.is_empty());
    }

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

    #[test]
    fn picking_a_type_is_one_undo_step() {
        let mut ed = room();
        let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
        let first = ed.walls[0].wall_type;
        let t = ed.types.iter().find(|t| t.id != first).expect("a second type").id;
        let before = ed.can_undo();
        assert!(edit_walls(&mut ed, &ids, Some(t), None));
        assert!(ed.walls.iter().all(|w| w.wall_type == t));
        ed.undo();
        assert!(ed.walls.iter().all(|w| w.wall_type != t));
        assert_eq!(ed.can_undo(), before);
    }

    #[test]
    fn edit_type_entry_opens_dialog_for_current_type() {
        let ed = room();
        let id = ed.walls[0].wall_type;
        browser::with(|s| s.type_dlg = None);
        wall_type_editor::with(|o| *o = None);
        with_type_dialog(&ed, type_dialog::Fam::Wall, id);
        // walls open the layer editor, not the generic type dialog
        assert!(browser::with(|s| s.type_dlg.is_none()));
        let open = wall_type_editor::with(|o| o.as_ref().map(|d| d.id));
        assert_eq!(open, Some(id));
        wall_type_editor::with(|o| *o = None);
    }

    #[test]
    fn properties_edit_type_is_one_button_beside_the_picker_not_a_list_row() {
        // the Properties picker lists types only; other pickers keep their row
        assert!(texts_props(false).edit.is_empty() && texts_props(true).edit.is_empty());
        assert_eq!(texts_props(false).mixed, texts(false).mixed);
        assert_eq!(texts(false).edit, "Edit type\u{2026}");
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let mut icons = ddc_ui::icons::IconCache::default();
        let ctx = egui::Context::default();
        let mut sizes = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let w = picker_w(ui, &th, crate::ui_kit::WIDGET_W);
                let r = ui.horizontal(|ui| {
                    assert!(!edit_type_button(ui, &mut icons, &th, false), "not clicked");
                });
                sizes = Some((w, r.response.rect.width()));
            });
        });
        let (w, drawn) = sizes.unwrap();
        assert!(w < crate::ui_kit::WIDGET_W, "the picker leaves room for the button");
        assert!(drawn >= th.d().control, "the button is drawn: {drawn}");
        // both wall pickers of Properties carry it, and neither reads a list row any more
        let panels = include_str!("panels.rs");
        assert_eq!(panels.matches("type_items::props_type_row(").count(), 2);
        let code = include_str!("type_items.rs").split("#[cfg(test)]").next().unwrap();
        assert_eq!(code.matches("(pick, edit_type_button(ui, icons, th, ru))").count(), 1);
        assert!(!panels.contains("Pick::EditType"));
    }

    /// Cell width `name` would need to show whole beside the button.
    fn props_type_want(ui: &egui::Ui, th: &ddc_ui::Theme, name: &str) -> f32 {
        use ddc_ui::theme::{space, Role};
        // measured as the picker draws it (bidi display order, the same font)
        let text = ddc_ui::widgets::text::elide(ui, name, th.font(Role::Body), ui.visuals().text_color(), f32::MAX).size().x;
        text + 2.0 * space::SM + space::LG + 1.0 + (crate::ui_kit::WIDGET_W - picker_w(ui, th, crate::ui_kit::WIDGET_W))
    }

    /// The Properties type row keeps the shared value column; a name longer than the cell is
    /// elided (the picker shows it whole as a tooltip).
    #[test]
    fn properties_type_row_keeps_the_value_column() {
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let mut icons = ddc_ui::icons::IconCache::default();
        let ctx = egui::Context::default();
        let rows = |name: &str| vec![PickItem { id: 1, name: name.into(), detail: String::new() }];
        let long = "Wall type ".repeat(30);
        let mut seen = vec![];
        for name in ["Masonry 200", "Mauerwerk 200 Au\u{df}en", long.as_str()] {
            let mut want = 0.0;
            let mut panel = egui::Rect::NOTHING;
            // the bundled fonts exist from the pass after the one that installs them
            for _ in 0..3 {
                let _ = ctx.run(egui::RawInput::default(), |ctx| {
                    if !ddc_ui::theme::install_fonts(ctx) {
                        return;
                    }
                    egui::SidePanel::right("props").exact_width(crate::ui_kit::PROPS_W).resizable(false).show(ctx, |ui| {
                        panel = ui.max_rect();
                        want = props_type_want(ui, &th, name);
                        crate::ui_kit::props(ui, "t", |ui| {
                            let (pick, edit) = props_type_row(ui, &th, &mut icons, false, "Type", "t.type", &rows(name), Some(1));
                            assert!(pick.is_none() && !edit);
                        });
                    });
                });
            }
            let drawn = crate::ui_kit::probed(&ctx, "Type").expect("the row is drawn");
            let inside = drawn.right() <= panel.right() + 0.5 && drawn.left() >= panel.left() - 0.5;
            seen.push((want, drawn.width(), inside));
        }
        // every name sits in the one value column the other rows share; a long one is elided
        for (i, (_, drawn, inside)) in seen.iter().enumerate() {
            assert!((*drawn - crate::ui_kit::WIDGET_W).abs() <= 0.5, "name {i}: cell {drawn}, column {}", crate::ui_kit::WIDGET_W);
            assert!(*inside, "name {i} stays in the panel");
        }
        assert!(seen[0].0 > 80.0, "the name is measured: {seen:?}");
        let (want, drawn, _) = seen[2];
        assert!(drawn < want, "a name longer than the cell is elided: {drawn} of {want}");
    }

    #[test]
    fn call_sites_no_longer_use_combo_boxes() {
        let panels = include_str!("panels.rs");
        let tool = include_str!("tool_opts.rs");
        assert!(!panels.contains("from_id_salt(\"sel.wtype\")"));
        assert!(!panels.contains("from_id_salt(\"sel.mtype\")"));
        assert!(!tool.contains("\"length_input.wtype\""));
        // one "Edit type" entry: the picker footer, not a second button in the type block
        assert!(!include_str!("prop_rows.rs").contains("\"props.edit_type\""));
        assert!(tool.contains(".hover(tr(ru, \"type_dialog.panels.wall_type\"))"));
    }
}
