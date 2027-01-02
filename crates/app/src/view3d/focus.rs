// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Categories in focus (`TempCats::Focus`): they are drawn solid, the rest of the model as a pale
//! ghost, furniture not at all. A temporary mode like hiding and isolation, with a legend of the
//! systems and one storey at a time through the section box; leaving it gives back the temporary
//! mode and the box that were there before. Only a saved 3D view keeps it in the project.

use super::{Nav, TempCats, LEVEL_BELOW};
use crate::shell::EditorApp;
use crate::viewport::Viewport;
use ddc_model::{View3dBefore, View3dFocus};
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, Scene};
use ddc_ui::theme::{radius, space};
use std::collections::BTreeSet;

/// Opacity of one ghost face seen straight on.
pub const GHOST: f32 = 0.08;
/// Service equipment and fittings placed as components or imported bodies; tag bits only, to the
/// ordinary category rules they are "other".
pub const CAT_EQUIPMENT: u8 = 8;
/// Furniture, planting, small parts; "other" to the ordinary rules.
pub const CAT_SMALL: u8 = 9;
/// Volumes that stand for rooms, separators and shafts: outside the ordinary rules, they have
/// switches of their own; not drawn in a focus.
pub const CAT_VOLUME: u8 = 10;
/// Colour of an imported service body without a system, as `shade` in `mesh.wgsl` draws it.
const IMPORTED_RGB: [u8; 3] = [89, 162, 173];
/// Levels closer than this are one storey, m.
const STOREY_MIN: f64 = 0.5;
const LEGEND_ROWS: usize = 14;
/// Pane height below which the legend is left out, px.
const LEGEND_MIN_H: f32 = 360.0;

/// The category number a body carries in its tag for its role; 0: the rules find it themselves.
pub fn cat_of_role(r: ddc_model::discipline::Role) -> u8 {
    use ddc_model::discipline::Role;
    match r {
        Role::Service => CAT_EQUIPMENT,
        Role::Small => CAT_SMALL,
        Role::Building => 0,
    }
}

/// What the view was before the focus, given back on leaving.
#[derive(Clone, Debug)]
pub struct Before {
    temp: Option<TempCats>,
    /// Section box and level view before the first storey was picked.
    cut: Option<(Option<Aabb>, Option<(i64, f64)>)>,
    /// The box of the picked storey: one that differs from it was set by the person since.
    own: Option<Aabb>,
    storey: Option<i64>,
}

impl Before {
    /// Scene z is measured from the current level: the kept box moves with it.
    pub(crate) fn shift(&mut self, dz: f32) {
        let before = self.cut.as_mut().and_then(|c| c.0.as_mut());
        for b in before.into_iter().chain(self.own.as_mut()) {
            b.min.z -= dz;
            b.max.z -= dz;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Storey {
    pub id: i64,
    pub name: String,
    /// Model heights of the storey's part of the model; None: open below or above.
    pub from: Option<f64>,
    pub to: Option<f64>,
}

/// Legend and storeys of the model, read again when it or the language changes.
#[derive(Clone, Debug, Default)]
pub struct Info {
    key: Option<(u64, u64, ddc_ui::Lang)>,
    pub legend: Vec<([u8; 3], String)>,
    pub storeys: Vec<Storey>,
}

/// The building services.
pub fn services() -> BTreeSet<String> {
    ["mep".to_string()].into()
}

pub fn is_on(nav: &Nav) -> bool {
    matches!(nav.temp, Some(TempCats::Focus(_)))
}

type Corners = ([f64; 3], [f64; 3]);

/// The focus as a saved view keeps it; `section`: the box of the view, `elevation`: of the scene.
pub(super) fn to_saved(nav: &Nav, section: Option<Aabb>, elevation: f64) -> Option<View3dFocus> {
    let Some(TempCats::Focus(keep)) = &nav.temp else { return None };
    let lift = |v: Vec3| [f64::from(v.x), f64::from(v.y), f64::from(v.z) + elevation];
    let b = nav.focus.as_ref();
    let cut = b.filter(|b| section == b.own).and_then(|b| b.cut);
    Some(View3dFocus {
        categories: keep.iter().cloned().collect(),
        storey: b.and_then(|b| b.storey),
        before: cut.map(|(bx, level)| View3dBefore {
            section_box: bx.map(|b| (lift(b.min), lift(b.max))),
            level,
        }),
    })
}

/// The reverse of [`to_saved`], over the box of the opened view.
pub(super) fn from_saved(f: &View3dFocus, section: Option<Aabb>, elevation: f64) -> (TempCats, Before) {
    let drop = |v: [f64; 3]| Vec3::new(v[0] as f32, v[1] as f32, (v[2] - elevation) as f32);
    let aabb = |(a, b): Corners| Aabb { min: drop(a), max: drop(b) };
    let cut = f.before.as_ref().map(|b| (b.section_box.map(aabb), b.level));
    let own = section.filter(|_| cut.is_some());
    (TempCats::Focus(f.categories.iter().cloned().collect()), Before { temp: None, cut, own, storey: f.storey })
}

pub fn enter(v: &mut Viewport, keep: BTreeSet<String>) {
    if !is_on(&v.nav) {
        v.nav.focus = Some(Before { temp: v.nav.temp.take(), cut: None, own: None, storey: None });
    }
    v.nav.temp = Some(TempCats::Focus(keep));
}

/// Ends the focus; without one nothing changes.
pub fn leave(v: &mut Viewport) {
    let Some(b) = v.nav.focus.take() else { return };
    if is_on(&v.nav) {
        v.nav.temp = b.temp;
    }
    if let Some((bx, level)) = b.cut.filter(|_| v.section_box == b.own) {
        v.section_box = bx;
        v.nav.level_view = level;
    }
}

/// "Show all" of the temporary modes: out of the focus, or no hiding at all.
pub fn clear_temp(v: &mut Viewport) {
    if is_on(&v.nav) {
        leave(v);
    } else {
        v.nav.temp = None;
    }
}

/// Coverage of the categories in a focus on `keep`. What the person's rules hide stays hidden,
/// the categories in focus are shown whatever the rules say.
pub(super) fn coverage(nav: &Nav, keep: &BTreeSet<String>) -> [f32; 16] {
    let mut t = [1.0; 16];
    for (n, c) in super::CAT_NO.iter().zip(super::CATS) {
        t[usize::from(*n)] = match (keep.contains(c), nav.rule_visible(c)) {
            (true, _) => 1.0,
            (false, true) => -GHOST,
            (false, false) => 0.0,
        };
    }
    t[CAT_EQUIPMENT as usize] = if keep.contains("mep") { 1.0 } else { -GHOST };
    t[CAT_SMALL as usize] = 0.0;
    t[CAT_VOLUME as usize] = 0.0;
    t
}

/// Storeys from levels (id, name, elevation): each reaches up to the next one, the lowest is open
/// below, the highest above.
pub fn storeys(mut levels: Vec<(i64, String, f64)>) -> Vec<Storey> {
    levels.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut out: Vec<(Storey, f64)> = vec![];
    for (id, name, z) in levels {
        if let Some((last, at)) = out.last_mut() {
            if z - *at < STOREY_MIN {
                continue;
            }
            last.to = Some(z);
        }
        let from = (!out.is_empty()).then_some(z - LEVEL_BELOW);
        out.push((Storey { id, name, from, to: None }, z));
    }
    out.into_iter().map(|s| s.0).collect()
}

/// Shows one storey of the model in the focus, or all of it again.
pub fn set_storey(v: &mut Viewport, id: Option<i64>, model: Option<Aabb>) {
    let storey = id.and_then(|id| v.nav.focus_info.storeys.iter().find(|s| s.id == id).cloned());
    let z0 = v.nav.elevation.unwrap_or(0.0);
    let Some(b) = &mut v.nav.focus else { return };
    let Some((s, m)) = storey.zip(model) else {
        b.storey = None;
        if let Some((bx, level)) = b.cut.take().filter(|_| v.section_box == b.own) {
            v.section_box = bx;
            v.nav.level_view = level;
        }
        return;
    };
    b.storey = Some(s.id);
    if b.cut.is_none() || v.section_box != b.own {
        b.cut = Some((v.section_box, v.nav.level_view));
    }
    let pad = Vec3::splat(0.5);
    let (lo, hi) = (m.min - pad, m.max + pad);
    let z = |at: Option<f64>, open: f32| at.map_or(open, |h| (h - z0) as f32);
    let (bottom, top) = (z(s.from, lo.z), z(s.to, hi.z));
    b.own = Some(Aabb {
        min: Vec3::new(lo.x, lo.y, bottom),
        max: Vec3::new(hi.x, hi.y, top.max(bottom + 0.05)),
    });
    v.section_box = b.own;
    v.nav.level_view = None;
}

/// An applied change built services and nothing of the building itself: the view turns to them.
pub fn built_services(tables: &[(String, usize)], made: &[(String, i64)]) -> bool {
    made.iter().any(|k| k.0 == "mep_run")
        && tables.iter().all(|(t, _)| matches!(t.as_str(), "mep_run" | "comp" | "opening"))
}

/// Colours of the systems that have runs, one row per colour and kind.
fn legend(app: &EditorApp) -> Vec<([u8; 3], String)> {
    let m = &app.ed.model;
    let used: BTreeSet<i64> = m
        .sql()
        .prepare("SELECT DISTINCT system FROM mep_run")
        .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
        .unwrap_or_default();
    let mut out: Vec<([u8; 3], String)> = vec![];
    let mut add = |c: [u8; 3], text: String| {
        if out.len() < LEGEND_ROWS && !out.iter().any(|r| r.0 == c && r.1 == text) {
            out.push((c, text));
        }
    };
    for s in m.mep_systems().unwrap_or_default() {
        if used.contains(&s.id) {
            add(s.color, app.sh.cat.t(&format!("mep.kind.{}", s.kind.name())));
        }
    }
    let cables = m
        .sql()
        .query_row("SELECT EXISTS(SELECT 1 FROM elec_cable)", [], |r| r.get::<_, bool>(0));
    if cables.unwrap_or(false) {
        add(crate::mep3d::CABLE_RGB, app.sh.cat.t("mep.kind.power"));
    }
    let plain = |tag: u32| tag & 0xFF00_0000 == u32::from(CAT_EQUIPMENT) << 24;
    let sc = &app.scene;
    if sc.meshes.iter().any(|m| plain(m.tag)) || sc.instanced.iter().any(|g| plain(g.proto.tag)) {
        add(IMPORTED_RGB, app.sh.cat.t("v3d.focus.imported"));
    }
    out
}

/// Keeps the legend and the storeys up to date while the focus is on.
pub(crate) fn refresh(app: &mut EditorApp) {
    if !is_on(&app.view.nav) {
        return;
    }
    let key = Some((app.ed.revision, app.scene.serial(), app.sh.cat.lang));
    if app.view.nav.focus_info.key == key {
        return;
    }
    let info = Info { key, legend: legend(app), storeys: storeys(app.ed.levels()) };
    app.view.nav.focus_info = info;
}

/// The legend panel under the view bar; returns its rect so clicks on it stay out of the model.
pub(super) fn show(
    v: &mut Viewport,
    ctx: &egui::Context,
    id: egui::Id,
    rect: egui::Rect,
    scene: &Scene,
) -> Option<egui::Rect> {
    // a short pane has no room beside the section box and the view bar: the colours speak alone
    if !is_on(&v.nav) || rect.height() < LEGEND_MIN_H {
        return None;
    }
    let dark = v.dark;
    let r = egui::Area::new(id)
        .order(ddc_ui::z::Z::Canvas.order())
        .fixed_pos(rect.left_top() + egui::vec2(space::SM, 48.0))
        .show(ctx, |ui| super::overlay::frame(dark).show(ui, |ui| body(v, ui, scene)));
    Some(r.response.rect)
}

pub(super) fn body(v: &mut Viewport, ui: &mut egui::Ui, scene: &Scene) {
    let th = ddc_ui::theme::of(ui.ctx());
    let show_all = v.nav.t("v3d.temp.show_all").to_owned();
    let mut close = false;
    ui.horizontal(|ui| {
        ui.label(v.nav.t("cmd.view.services_3d").to_owned());
        close = ddc_ui::widgets::close_button(ui, &show_all).clicked();
    });
    if v.nav.focus_info.legend.is_empty() {
        ui.weak(v.nav.t("mep.browser.empty").to_owned());
    }
    let side = th.font(ddc_ui::theme::Role::Caption).size;
    for (c, text) in &v.nav.focus_info.legend {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::hover());
            ui.painter().rect_filled(r, radius::SM, egui::Color32::from_rgb(c[0], c[1], c[2]));
            ui.label(text);
        });
    }
    if v.nav.focus_info.storeys.len() > 1 {
        let all = v.nav.t("find_replace.all_levels").to_owned();
        let list: Vec<(i64, String)> = v.nav.focus_info.storeys.iter().map(|s| (s.id, s.name.clone())).collect();
        let items: Vec<&str> = std::iter::once(all.as_str()).chain(list.iter().map(|s| s.1.as_str())).collect();
        let now = v.nav.focus.as_ref().and_then(|b| b.storey);
        let mut at = now.and_then(|id| list.iter().position(|s| s.0 == id)).map_or(0, |i| i + 1);
        let width = th.d().control * 6.0;
        if ddc_ui::widgets::field::in_row_named(&crate::tr("find_replace.level", &[]), || ddc_ui::widgets::dropdown(ui, &th, "v3d_focus_storey", &mut at, &items, Some(width))).changed() {
            let model = v.nav.deco.base_bounds.or(scene.bounds);
            set_storey(v, at.checked_sub(1).and_then(|i| list.get(i)).map(|s| s.0), model);
        }
    }
    if close {
        leave(v);
    }
}

#[cfg(test)]
mod tests {
    use super::super::scene::cat_index;
    use super::super::CatRule;
    use super::*;

    fn bb(z0: f32, z1: f32) -> Aabb {
        Aabb { min: Vec3::new(0.0, 0.0, z0), max: Vec3::new(10.0, 8.0, z1) }
    }

    fn levels() -> Vec<(i64, String, f64)> {
        vec![(3, "L3".into(), 6.0), (1, "L1".into(), 0.0), (2, "L2".into(), 3.0), (9, "L2 finish".into(), 3.1)]
    }

    #[test]
    fn services_are_solid_the_building_a_ghost_small_things_hidden() {
        let mut v = Viewport::new();
        v.nav.rules.insert("door".into(), CatRule { visible: false, transparency: 0 });
        v.nav.rules.insert("mep".into(), CatRule { visible: false, transparency: 60 });
        enter(&mut v, services());
        let t = v.nav.coverage_table();
        assert_eq!((t[cat_index("mep") as usize], t[CAT_EQUIPMENT as usize]), (1.0, 1.0));
        assert_eq!(t[CAT_SMALL as usize], 0.0);
        for c in ["wall", "window", "curtain", "floor", "roof", "stair", "structure", "other"] {
            assert_eq!(t[cat_index(c) as usize], -GHOST, "{c}");
            assert!(t[cat_index(c) as usize] < super::super::PICK_COVERAGE, "picks go through a ghost");
        }
        assert_eq!(t[cat_index("door") as usize], 0.0, "hidden by the person, no ghost either");
    }

    #[test]
    fn ordinary_rules_see_equipment_and_furniture_as_other() {
        let mut v = Viewport::new();
        v.nav.rules.insert("other".into(), CatRule { visible: true, transparency: 40 });
        let t = v.nav.coverage_table();
        assert_eq!((t[8], t[9]), (t[7], t[7]));
        assert!((t[7] - 0.6).abs() < 1e-6);
        assert_eq!(t[CAT_VOLUME as usize], 1.0);
    }

    #[test]
    fn leaving_gives_back_every_setting() {
        let mut v = Viewport::new();
        v.nav.style = ddc_render::VisualStyle::Realistic;
        v.nav.rules.insert("floor".into(), CatRule { visible: false, transparency: 0 });
        v.nav.temp = Some(TempCats::Hide(["door".to_string()].into()));
        v.nav.elevation = Some(3.0);
        v.nav.focus_info.storeys = storeys(levels());
        let own = Some(bb(0.0, 1.0));
        v.section_box = own;
        v.nav.level_view = Some((2, 1.2));
        let (rules, temp, table) = (v.nav.rules.clone(), v.nav.temp.clone(), v.nav.coverage_table());
        enter(&mut v, services());
        assert_eq!(v.nav.drawn_style(), ddc_render::VisualStyle::ShadedEdges);
        assert_eq!(v.nav.quality(ddc_render::Quality::High), ddc_render::Quality::Off);
        // twice on is once on
        enter(&mut v, services());
        set_storey(&mut v, Some(2), Some(bb(-3.0, 6.0)));
        let b = v.section_box.unwrap();
        assert!((b.min.z + LEVEL_BELOW as f32).abs() < 1e-5 && (b.max.z - 3.0).abs() < 1e-5, "{b:?}");
        set_storey(&mut v, Some(1), Some(bb(-3.0, 6.0)));
        let b = v.section_box.unwrap();
        assert!(b.min.z < -3.0 && b.max.z.abs() < 1e-5, "the lowest storey reaches down to buried runs: {b:?}");
        set_storey(&mut v, None, Some(bb(-3.0, 6.0)));
        assert_eq!(v.section_box, own);
        set_storey(&mut v, Some(3), Some(bb(-3.0, 6.0)));
        leave(&mut v);
        assert_eq!((v.section_box, v.nav.level_view), (own, Some((2, 1.2))));
        assert_eq!((&v.nav.rules, &v.nav.temp), (&rules, &temp));
        assert_eq!(v.nav.coverage_table(), table);
        assert_eq!(v.nav.drawn_style(), ddc_render::VisualStyle::Realistic);
        assert!(v.nav.focus.is_none());
    }

    #[test]
    fn a_saved_view_opens_with_the_highlight_and_the_storey_it_was_saved_with() {
        use super::super::saved::{apply_spec, spec_of};
        let saved_from = |v: &Viewport, elevation: f64| {
            let s = spec_of("v", &v.camera, v.section_box, &v.nav, [], elevation);
            ddc_model::View3dSpec::from_json("v", &s.to_json()).unwrap()
        };
        let open = |s: &ddc_model::View3dSpec, elevation: f64| {
            let mut v = Viewport::new();
            v.nav.temp = Some(TempCats::Hide(["door".to_string()].into()));
            v.nav.elevation = Some(elevation);
            apply_spec(s, &mut v.camera, &mut v.section_box, &mut v.nav, elevation);
            v
        };
        for own in [None, Some(bb(0.0, 1.0))] {
            let mut v = Viewport::new();
            v.nav.elevation = Some(3.0);
            v.nav.focus_info.storeys = storeys(levels());
            v.section_box = own;
            enter(&mut v, services());
            set_storey(&mut v, Some(2), Some(bb(-3.0, 6.0)));
            let cut = v.section_box.unwrap();
            // opened with the current level at zero: the scene stands 3 m higher
            let mut o = open(&saved_from(&v, 3.0), 0.0);
            assert_eq!(o.nav.temp, Some(TempCats::Focus(services())));
            assert_eq!(o.nav.focus.as_ref().unwrap().storey, Some(2));
            let b = o.section_box.unwrap();
            assert!((b.min.z - cut.min.z - 3.0).abs() < 1e-5 && (b.max.z - cut.max.z - 3.0).abs() < 1e-5, "{b:?}");
            leave(&mut o);
            assert!(o.nav.temp.is_none() && o.nav.focus.is_none());
            assert_eq!(o.section_box, own.map(|_| bb(3.0, 4.0)), "the cut from before the storey");
        }
        // without a storey the box is the person's own and stays; without the highlight none opens
        let mut v = Viewport::new();
        v.section_box = Some(bb(0.0, 1.0));
        assert!(open(&saved_from(&v, 0.0), 0.0).nav.temp.is_none());
        enter(&mut v, services());
        let mut o = open(&saved_from(&v, 0.0), 0.0);
        assert!(is_on(&o.nav));
        leave(&mut o);
        assert_eq!(o.section_box, v.section_box);
    }

    #[test]
    fn a_box_the_person_set_in_the_focus_stays() {
        let mut v = Viewport::new();
        v.nav.focus_info.storeys = storeys(levels());
        v.section_box = Some(bb(0.0, 1.0));
        enter(&mut v, services());
        set_storey(&mut v, Some(2), Some(bb(-3.0, 6.0)));
        // the current level moves up by 3 m: the storey's box and the kept one move with the scene
        let b = v.section_box.as_mut().unwrap();
        (b.min.z, b.max.z) = (b.min.z - 3.0, b.max.z - 3.0);
        v.nav.focus.as_mut().unwrap().shift(3.0);
        leave(&mut v);
        assert_eq!(v.section_box, Some(bb(-3.0, -2.0)));
        enter(&mut v, services());
        set_storey(&mut v, Some(2), Some(bb(-3.0, 6.0)));
        let mine = Some(bb(0.5, 2.0));
        v.section_box = mine;
        leave(&mut v);
        assert_eq!(v.section_box, mine);
    }

    #[test]
    fn storeys_join_levels_of_one_floor() {
        let s = storeys(levels());
        assert_eq!(s.iter().map(|s| s.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!((s[0].from, s[0].to), (None, Some(3.0)));
        assert_eq!((s[2].from, s[2].to), (Some(6.0 - LEVEL_BELOW), None));
    }

    #[test]
    fn only_a_change_made_of_services_turns_the_view() {
        let t = |v: &[&str]| v.iter().map(|s| (s.to_string(), 1)).collect::<Vec<(String, usize)>>();
        let k = |v: &[&str]| v.iter().map(|s| (s.to_string(), 1)).collect::<Vec<(String, i64)>>();
        assert!(built_services(&t(&["mep_run", "comp", "opening"]), &k(&["comp", "mep_run"])));
        assert!(!built_services(&t(&["mep_run", "wall"]), &k(&["mep_run", "wall"])), "a whole house");
        assert!(!built_services(&t(&["comp"]), &k(&["comp"])), "furniture");
        assert!(!built_services(&t(&["mep_run"]), &[]), "runs only deleted");
    }

    #[test]
    fn the_command_turns_it_on_and_off_and_writes_nothing() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        crate::mep3d::demo(&mut ed).unwrap();
        let mut app = EditorApp::new(ed, None, "test".into());
        let (head, undo) = (app.ed.model.change_head(), app.ed.undo_len());
        assert!(app.run("view.services_3d"));
        assert!(is_on(&app.view.nav) && app.view3d);
        refresh(&mut app);
        assert!(!app.view.nav.focus_info.legend.is_empty());
        assert!(app.view.nav.focus_info.legend.iter().all(|r| !r.1.starts_with("mep.kind.")));
        assert!(app.run("view.services_3d"));
        assert!(app.view.nav.temp.is_none() && app.view.nav.focus.is_none());
        assert_eq!((app.ed.model.change_head(), app.ed.undo_len()), (head, undo));
    }
}
