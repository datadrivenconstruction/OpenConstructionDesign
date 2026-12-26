// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type lists of the Wall, Door and Window split menus: layer swatches in the colours of the
//! layer materials, door and window thumbnails from the component thumbnail renderer.
use super::EditorApp;
use crate::fam_pick;
use crate::units::display_length_lang;
use ddc_model::TypeKind;
use ddc_ui::widgets::ribbon::{Look, TypeChoice, LIBRARY_ROW};

impl EditorApp {
    /// Refreshes the list of the caret menu that is open; one more frame draws it.
    pub(super) fn ribbon_types_sync(&mut self, ctx: &egui::Context) {
        let Some(cmd) = self.sh.ribbon.want_types.take() else {
            return;
        };
        let items = self.type_choices(ctx, &cmd);
        let sig = |v: &[TypeChoice]| -> Vec<(i64, String, String, bool, bool)> {
            let drawn = |t: &TypeChoice| matches!(t.look, Look::Thumb { .. });
            v.iter().map(|t| (t.id, t.name.clone(), t.detail.clone(), t.current, drawn(t))).collect()
        };
        let same = self.sh.ribbon.types.get(&cmd).is_some_and(|old| sig(old) == sig(&items));
        self.sh.ribbon.types.insert(cmd, items);
        if !same {
            ctx.request_repaint();
        }
    }

    /// The types `cmd` (wall, door or window) offers, with the preview of each.
    pub(crate) fn type_choices(&self, ctx: &egui::Context, cmd: &str) -> Vec<TypeChoice> {
        let lang = self.sh.cat.lang;
        let units = self.ed.tool.units;
        let len = |m: f64| display_length_lang(m, units, lang);
        match cmd {
            "arch.wall" => {
                let cur = self.ed.types.get(self.ed.current_type).map(|t| t.id);
                self.ed
                    .types
                    .iter()
                    .map(|t| {
                        let bands = self.ed.model.type_swatch(TypeKind::Wall, t.id).unwrap_or_default();
                        let look = if bands.is_empty() {
                            Look::Text
                        } else {
                            Look::Layers(bands.iter().map(|(m, w)| (self.mat_color(m), *w as f32)).collect())
                        };
                        let n = self.sh.cat.plural("type_pick.pick.layers", t.layers.len() as u64);
                        TypeChoice {
                            id: t.id,
                            name: t.name.clone(),
                            detail: format!("{} \u{b7} {n}", len(t.thickness())),
                            look,
                            current: cur == Some(t.id),
                        }
                    })
                    .collect()
            }
            "arch.door" | "arch.window" => {
                let kind = if cmd == "arch.door" { "door" } else { "window" };
                let ty = &self.ed.otool.ty;
                let cur = (ty.kind.model_name() == kind).then_some(ty.like).flatten();
                self.opening_families(kind)
                    .iter()
                    .map(|it| {
                        let id = fam_pick::id_of(it);
                        TypeChoice {
                            id,
                            name: format!("{}: {}", it.family, it.ty),
                            detail: it.size_text(units, lang),
                            look: match fam_pick::pixels(ctx, it).flatten() {
                                Some(rgba) => Look::Thumb {
                                    key: format!(
                                        "{}:{}:{}",
                                        it.family,
                                        it.ty,
                                        it.size_text(units, lang)
                                    ),
                                    px: fam_pick::THUMB_PX,
                                    rgba,
                                },
                                None => Look::Text,
                            },
                            current: cur == Some(id),
                        }
                    })
                    .chain(std::iter::once(TypeChoice {
                        id: LIBRARY_ROW,
                        name: self.sh.cat.t("fam_pick.whole"),
                        detail: String::new(),
                        look: Look::Text,
                        current: false,
                    }))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn mat_color(&self, material: &str) -> egui::Color32 {
        let k = crate::section_view::mat_class(material);
        self.sh.theme.c(&format!("canvas.mat.{}", crate::ui_kit::MAT_CLASSES[k]))
    }

    fn opening_families(&self, kind: &str) -> std::rc::Rc<Vec<fam_pick::Item>> {
        fam_pick::list(&self.ed.model, self.ed.cache_key(), fam_pick::Scope::of_opening(kind))
    }

    /// Makes type `id` the one the next wall, door or window takes (after `cmd` started).
    pub(super) fn ribbon_type_apply(&mut self, cmd: &str, id: i64) {
        match cmd {
            "arch.wall" => {
                if let Some(i) = self.ed.types.iter().position(|t| t.id == id) {
                    self.ed.current_type = i;
                }
            }
            "arch.door" | "arch.window" => {
                let kind = if cmd == "arch.door" { "door" } else { "window" };
                if id == LIBRARY_ROW {
                    super::panels::browser::open_library_on(fam_pick::Scope::of_opening(kind));
                }
                if let Some(it) = self.opening_families(kind).iter().find(|it| fam_pick::id_of(it) == id) {
                    if self.ed.otool.ty.kind.model_name() == kind {
                        self.ed.pick_family_type(id, it.width, it.height, it.sill);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::Lang;

    fn app(lang: Lang) -> EditorApp {
        crate::shot_press::set_screenshot_mode(true);
        let mut a = crate::layout_contract::app_in(lang);
        a.prefs.path = None;
        a
    }

    #[test]
    fn wall_menu_lists_types_with_layer_swatches_in_material_colours() {
        let a = app(Lang::En);
        let ctx = egui::Context::default();
        let items = a.type_choices(&ctx, "arch.wall");
        assert_eq!(items.len(), a.ed.types.len());
        assert!(!items.is_empty(), "a new project has wall types");
        let layered = items.iter().find(|t| matches!(t.look, Look::Layers(_))).expect("a layered type");
        let Look::Layers(bands) = &layered.look else { unreachable!() };
        let want = a.ed.model.type_swatch(TypeKind::Wall, layered.id).unwrap();
        assert_eq!(bands.len(), want.len());
        for ((c, w), (m, t)) in bands.iter().zip(&want) {
            assert_eq!(*c, a.mat_color(m), "{m}");
            assert_eq!(*w, *t as f32);
        }
        assert!(layered.detail.contains('\u{b7}'), "{}", layered.detail);
        assert_eq!(items.iter().filter(|t| t.current).count(), 1);
    }

    #[test]
    fn door_menu_lists_types_with_thumbnails_and_the_pick_sticks() {
        use ddc_geom::component::gen::{door, DoorKind};
        let mut a = app(Lang::En);
        a.ed.model.load_family(&door(DoorKind::Sliding)).unwrap();
        a.ed.reload().unwrap();
        let ctx = egui::Context::default();
        let items = a.type_choices(&ctx, "arch.door");
        let big = items.iter().find(|t| t.name.contains("Sliding")).expect("the loaded family is listed");
        let Look::Thumb { px, rgba, .. } = &big.look else { panic!("a door type has a thumbnail: {:?}", big.look) };
        assert_eq!(rgba.len(), (*px as usize).pow(2) * 4);
        assert!(rgba.chunks(4).any(|p| p[3] == 255), "the thumbnail draws something");
        assert!(big.detail.contains('x'), "{}", big.detail);
        // starting the tool resets its type; the pick applies after it
        a.ed.start_opening(crate::opening_tool::OpeningType::door());
        a.ribbon_type_apply("arch.door", big.id);
        assert_eq!(a.ed.otool.ty.like, Some(big.id));
        assert!(a.type_choices(&ctx, "arch.door").iter().any(|t| t.id == big.id && t.current));
        // the window menu offers no door type
        assert!(a.type_choices(&ctx, "arch.window").iter().all(|t| t.id != big.id));
        // other commands list no types
        assert!(a.type_choices(&ctx, "arch.floor").is_empty());
    }

    #[test]
    fn a_wall_pick_makes_that_type_current() {
        let mut a = app(Lang::En);
        let id = a.ed.types.last().unwrap().id;
        a.ed.set_mode(crate::wall_tool::Mode::Polyline);
        a.ribbon_type_apply("arch.wall", id);
        assert_eq!(a.ed.types[a.ed.current_type].id, id);
    }
}
