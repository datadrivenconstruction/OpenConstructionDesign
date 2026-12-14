// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type lists of the Wall, Door and Window split menus: layer swatches in the colours of the
//! layer materials, door and window thumbnails from the component thumbnail renderer.
use super::EditorApp;
use crate::units::display_length_lang;
use ddc_model::{OpeningTypeRow, TypeKind};
use ddc_ui::widgets::ribbon::{Look, TypeChoice};
use std::collections::HashMap;
use std::sync::Arc;

const THUMB_PX: u32 = 64;

type RgbaCache = HashMap<String, Option<Arc<Vec<u8>>>>;

impl EditorApp {
    /// Refreshes the list of the caret menu that is open; one more frame draws it.
    pub(super) fn ribbon_types_sync(&mut self, ctx: &egui::Context) {
        let Some(cmd) = self.sh.ribbon.want_types.take() else {
            return;
        };
        let items = self.type_choices(ctx, &cmd);
        let sig = |v: &[TypeChoice]| -> Vec<(i64, String, String, bool)> {
            v.iter().map(|t| (t.id, t.name.clone(), t.detail.clone(), t.current)).collect()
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
                let cur = (self.ed.otool.ty.kind.model_name() == kind).then_some(self.ed.otool.ty.like).flatten();
                self.ed
                    .model
                    .opening_types(kind)
                    .unwrap_or_default()
                    .iter()
                    .map(|r| TypeChoice {
                        id: r.id,
                        name: format!("{}: {}", r.family_name, r.name),
                        detail: format!("{} x {}", len(r.width), len(r.height)),
                        look: self.opening_look(ctx, r),
                        current: cur == Some(r.id),
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn mat_color(&self, material: &str) -> egui::Color32 {
        let k = crate::section_view::mat_class(material);
        self.sh.theme.c(&format!("canvas.mat.{}", crate::ui_kit::MAT_CLASSES[k]))
    }

    /// Thumbnail of a door or window type, rendered once per type and size; text only when the
    /// family builds no body.
    fn opening_look(&self, ctx: &egui::Context, r: &OpeningTypeRow) -> Look {
        let key = format!("{}:{}:{:.3}x{:.3}", r.family, r.name, r.width, r.height);
        let id = egui::Id::new("ribbon.type.rgba");
        let hit = ctx.data_mut(|d| d.get_temp_mut_or_default::<RgbaCache>(id).get(&key).cloned());
        let rgba = hit.unwrap_or_else(|| {
            let v = self
                .ed
                .model
                .family(r.family)
                .ok()
                .and_then(|f| super::panels::library_win::type_rgba(&f, Some(&r.name), THUMB_PX))
                .map(Arc::new);
            ctx.data_mut(|d| d.get_temp_mut_or_default::<RgbaCache>(id).insert(key.clone(), v.clone()));
            v
        });
        match rgba {
            Some(rgba) => Look::Thumb { key, px: THUMB_PX, rgba },
            None => Look::Text,
        }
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
                let row = self.ed.model.opening_types(kind).ok().and_then(|v| v.into_iter().find(|r| r.id == id));
                if let Some(r) = row {
                    self.ed.pick_opening_type(&r);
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
