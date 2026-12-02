// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The type catalog view of the type library: every type table (walls, slabs, members,
//! families) in one list with thumbnail, search, use count, rename, duplicate and
//! "Replace type" (all instances of one type take another, one undo step).
use crate::editor::Editor;
use crate::ui_kit as kit;
use ddc_model::{Model, TypeEntry, TypeKind, TypeRef};
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, Tone};
use ddc_ui::Theme;
use egui::{self, RichText};

/// A row action being typed or confirmed.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Rename(i64, String),
    Duplicate(i64, String),
    /// Type whose instances move, and the target picked so far.
    Replace(i64, Option<i64>),
}

#[derive(Clone, Debug)]
pub struct CatState {
    pub kind: TypeKind,
    pub query: String,
    pub edit: Option<Edit>,
}

impl Default for CatState {
    fn default() -> Self {
        Self {
            kind: TypeKind::Wall,
            query: String::new(),
            edit: None,
        }
    }
}

/// What the view asks the caller to run this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Back,
    Rename(TypeKind, i64, String),
    Duplicate(TypeKind, i64, String),
    Replace(TypeKind, i64, i64),
}

fn kind_key(k: TypeKind) -> &'static str {
    match k {
        TypeKind::Wall => "type_cat.kind.wall",
        TypeKind::Slab => "type_cat.kind.slab",
        TypeKind::Member => "type_cat.kind.member",
        TypeKind::Comp => "type_cat.kind.comp",
        TypeKind::Stair => "type_cat.kind.stair",
        TypeKind::Railing => "type_cat.kind.railing",
        TypeKind::Curtain => "type_cat.kind.curtain",
    }
}

/// Entries whose name or family contains every word of `query` (case-insensitive).
pub fn filter<'a>(all: &'a [TypeEntry], query: &str) -> Vec<&'a TypeEntry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    all.iter()
        .filter(|t| {
            let hay = format!("{} {}", t.name, t.family).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .collect()
}

fn mat_color(th: &Theme, m: &str) -> egui::Color32 {
    let k = crate::section_view::mat_class(m);
    th.c(&format!("canvas.mat.{}", crate::ui_kit::MAT_CLASSES[k]))
}

/// Layer bands to scale for layered types, one block for a member, a neutral block else.
fn thumbnail(ui: &mut egui::Ui, th: &Theme, bands: &[(String, f64)]) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(44.0, 26.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, th.radius("sm"), th.c("canvas.paper"));
    let tot: f64 = bands.iter().map(|b| b.1.max(0.0)).sum();
    if tot <= 0.0 {
        p.rect_stroke(
            r,
            th.radius("sm"),
            egui::Stroke::new(1.0, th.c("text.secondary")),
            egui::StrokeKind::Inside,
        );
        return;
    }
    let inner = r.shrink(3.0);
    let mut x = inner.left();
    for (m, t) in bands {
        let w = (t.max(0.0) / tot) as f32 * inner.width();
        let band =
            egui::Rect::from_min_size(egui::pos2(x, inner.top()), egui::vec2(w, inner.height()));
        p.rect_filled(band, 0.0, mat_color(th, m));
        x += w;
    }
}

pub fn view(
    ui: &mut egui::Ui,
    th: &Theme,
    ru: bool,
    ed: &Editor,
    st: &mut CatState,
) -> Option<Ask> {
    let tr = |k: &'static str| crate::tr_str(ru, k);
    let mut ask = None;
    ui.horizontal(|ui| {
        if widgets::Button::quiet(tr("type_cat.back"))
            .small()
            .show(ui, th)
            .clicked()
        {
            ask = Some(Ask::Back);
        }
        for k in TypeKind::ALL {
            let on = st.kind == k;
            let b = if on {
                widgets::Button::secondary(tr(kind_key(k)))
            } else {
                widgets::Button::quiet(tr(kind_key(k)))
            };
            if b.small().show(ui, th).clicked() && !on {
                st.kind = k;
                st.edit = None;
            }
        }
    });
    ui.add_space(space::SM);
    ui.add(
        egui::TextEdit::singleline(&mut st.query)
            .hint_text(tr("type_cat.search"))
            .desired_width(f32::INFINITY),
    );
    ui.add_space(space::SM);
    let all = ed.model.type_catalog(st.kind).unwrap_or_default();
    let shown = filter(&all, &st.query);
    if shown.is_empty() {
        widgets::empty_state_compact(ui, th, tr("type_cat.empty"), tr("type_cat.empty_hint"));
    }
    let model: &Model = &ed.model;
    egui::ScrollArea::vertical()
        .id_salt("type_cat.list")
        .max_height(ddc_ui::theme::layout::DIALOG_TOOL_H / 2.0)
        .show(ui, |ui| {
            for t in &shown {
                if let Some(a) = row(ui, th, ru, model, st, t, &all) {
                    ask = Some(a);
                }
            }
        });
    ask
}

fn row(
    ui: &mut egui::Ui,
    th: &Theme,
    ru: bool,
    m: &Model,
    st: &mut CatState,
    t: &TypeEntry,
    all: &[TypeEntry],
) -> Option<Ask> {
    let tr = |k: &'static str| crate::tr_str(ru, k);
    let mut ask = None;
    ui.horizontal(|ui| {
        thumbnail(ui, th, &m.type_swatch(t.kind, t.id).unwrap_or_default());
        let label = if t.family.is_empty() {
            t.name.clone()
        } else {
            format!("{} / {}", t.family, t.name)
        };
        kit::name_with_tip(ui, &label, &label, false);
        let n = t.uses.to_string();
        let uses = crate::tr_lang(ru, "type_cat.uses_n", &[("n", n.as_str())]);
        widgets::badge(
            ui,
            th,
            &uses,
            if t.uses == 0 {
                Tone::Neutral
            } else {
                Tone::Accent
            },
        );
        if widgets::Button::quiet(tr("type_cat.rename"))
            .small()
            .show(ui, th)
            .clicked()
        {
            st.edit = Some(Edit::Rename(t.id, t.name.clone()));
        }
        if widgets::Button::quiet(tr("type_cat.duplicate"))
            .small()
            .show(ui, th)
            .clicked()
        {
            let copy = format!("{}{}", t.name, tr("type_cat.copy_suffix"));
            st.edit = Some(Edit::Duplicate(t.id, copy));
        }
        let can = t.uses > 0 && all.iter().filter(|o| same_group(o, t)).count() > 1;
        let b = small_btn(ui, th, tr("type_cat.replace"), false, can);
        if b.clicked() {
            st.edit = Some(Edit::Replace(t.id, None));
        }
    });
    let kind = st.kind;
    let mut done = false;
    match &mut st.edit {
        Some(Edit::Rename(id, buf)) if *id == t.id => {
            ui.horizontal(|ui| {
                ui.text_edit_singleline(buf);
                let ok = !buf.trim().is_empty() && buf.trim() != t.name;
                if small_btn(ui, th, tr("type_cat.apply"), true, ok).clicked() {
                    ask = Some(Ask::Rename(kind, *id, buf.clone()));
                    done = true;
                }
                if widgets::Button::quiet(tr("type_cat.cancel"))
                    .small()
                    .show(ui, th)
                    .clicked()
                {
                    done = true;
                }
            });
        }
        Some(Edit::Duplicate(id, buf)) if *id == t.id => {
            ui.horizontal(|ui| {
                ui.text_edit_singleline(buf);
                let ok = !buf.trim().is_empty();
                if small_btn(ui, th, tr("type_cat.apply"), true, ok).clicked() {
                    ask = Some(Ask::Duplicate(kind, *id, buf.clone()));
                    done = true;
                }
                if widgets::Button::quiet(tr("type_cat.cancel"))
                    .small()
                    .show(ui, th)
                    .clicked()
                {
                    done = true;
                }
            });
        }
        Some(Edit::Replace(id, to)) if *id == t.id => {
            let n = t.uses.to_string();
            let hint = crate::tr_lang(
                ru,
                "type_cat.replace_hint",
                &[("n", n.as_str()), ("name", t.name.as_str())],
            );
            ui.label(
                RichText::new(hint)
                    .font(th.font(Role::Label))
                    .color(th.c("text.secondary")),
            );
            ui.horizontal(|ui| {
                let opts: Vec<&TypeEntry> = all
                    .iter()
                    .filter(|o| o.id != t.id && same_group(o, t))
                    .collect();
                let pick = tr("type_cat.pick");
                let items: Vec<&str> = std::iter::once(pick)
                    .chain(opts.iter().map(|o| o.name.as_str()))
                    .collect();
                let mut sel = to
                    .and_then(|i| opts.iter().position(|o| o.id == i))
                    .map_or(0, |k| k + 1);
                widgets::dropdown(ui, th, ("type_cat.to", t.id), &mut sel, &items, None);
                *to = sel.checked_sub(1).map(|k| opts[k].id);
                let ok = to.is_some();
                if small_btn(ui, th, tr("type_cat.replace"), true, ok).clicked() {
                    if let Some(b) = *to {
                        ask = Some(Ask::Replace(kind, *id, b));
                        done = true;
                    }
                }
                if widgets::Button::quiet(tr("type_cat.cancel"))
                    .small()
                    .show(ui, th)
                    .clicked()
                {
                    done = true;
                }
            });
        }
        _ => {}
    }
    if done {
        st.edit = None;
    }
    ask
}

/// Component types replace each other inside one family; system types inside the table.
fn same_group(a: &TypeEntry, b: &TypeEntry) -> bool {
    a.kind == b.kind && a.family == b.family
}

/// Runs the asked change; the status line text, or the refusal.
pub fn apply(ed: &mut Editor, ru: bool, ask: &Ask) -> Result<String, String> {
    use super::type_library::run;
    match ask.clone() {
        Ask::Back => Ok(String::new()),
        Ask::Rename(k, id, name) => {
            run(ed, move |m| m.rename_type(TypeRef::new(k, id), &name))?;
            Ok(crate::tr_str(ru, "type_cat.renamed").to_string())
        }
        Ask::Duplicate(k, id, name) => {
            run(ed, move |m| {
                m.duplicate_type_ref(TypeRef::new(k, id), &name)
                    .map(|r| r.id)
            })?;
            Ok(crate::tr_str(ru, "type_cat.duplicated").to_string())
        }
        Ask::Replace(k, a, b) => {
            let n = run(ed, move |m| m.replace_type(k, a, b))?;
            let n = n.to_string();
            Ok(crate::tr_lang(
                ru,
                "type_cat.replaced",
                &[("n", n.as_str())],
            ))
        }
    }
}

fn small_btn(
    ui: &mut egui::Ui,
    th: &Theme,
    label: &str,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        let b = if primary {
            widgets::Button::primary(label)
        } else {
            widgets::Button::quiet(label)
        };
        b.small().show(ui, th)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::panels::wall_type_editor::test_editor;

    #[test]
    fn search_matches_every_word_in_name_or_family() {
        let e = |name: &str, family: &str| TypeEntry {
            kind: TypeKind::Comp,
            id: 1,
            name: name.into(),
            family: family.into(),
            uses: 0,
        };
        let all = vec![e("900 x 2100", "Door"), e("600", "Window")];
        assert_eq!(filter(&all, "door 900").len(), 1);
        assert_eq!(filter(&all, "").len(), 2);
        assert!(filter(&all, "nope").is_empty());
    }

    #[test]
    fn replace_from_the_catalog_is_one_undo_step() {
        let mut ed = test_editor();
        let l = ddc_model::LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        ed.model.add_wall_type("Spare", &[l]).unwrap();
        let wt = ed.model.type_catalog(TypeKind::Wall).unwrap();
        let (a, b) = (
            wt.iter().find(|t| t.uses > 0).unwrap().clone(),
            wt.iter().find(|t| t.uses == 0).unwrap().clone(),
        );
        let msg = apply(&mut ed, false, &Ask::Replace(TypeKind::Wall, a.id, b.id)).unwrap();
        assert!(msg.contains(&a.uses.to_string()), "{msg}");
        assert_eq!(
            ed.model
                .type_use_count(TypeRef::new(TypeKind::Wall, b.id))
                .unwrap(),
            a.uses
        );
        ed.undo();
        assert_eq!(
            ed.model
                .type_use_count(TypeRef::new(TypeKind::Wall, a.id))
                .unwrap(),
            a.uses
        );
    }
}
