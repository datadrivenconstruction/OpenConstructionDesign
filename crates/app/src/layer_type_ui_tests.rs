// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Layers of walls, floors, roofs and ceilings and sections of columns and beams changed in the
//! properties, by the real fields.
use super::*;
use crate::layout_contract::{driven_ctx, pass_on, Probe};
use ddc_model::{BeamJoin, BeamSpec, CeilingSpec, ColumnSpec, Just, LayerSpec, OpeningSpec, SlabSpec, WallSpec};
use egui::{Event, Key, Modifiers, PointerButton};

struct Hand {
    ed: Editor,
    ctx: egui::Context,
    th: ddc_ui::Theme,
    walls: Vec<i64>,
}

const T1: &str = "1 · Thickness";
const T2: &str = "2 · Thickness";

impl Hand {
    /// Three walls of one type of brick 200 and plaster 20, the first selected; a door in it.
    fn new() -> Hand {
        crate::layout_contract::own_folder();
        crate::shell::highlight::clear();
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.level;
        let layers = [LayerSpec { material: "brick".into(), thickness: 0.2 }, LayerSpec { material: "plaster".into(), thickness: 0.02 }];
        let wall_type = ed.model.add_wall_type("Brick 220", &layers).unwrap();
        let walls: Vec<i64> = (0..3)
            .map(|i| {
                let y = f64::from(i) * 5.0;
                let s = WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
                ed.model.add_wall(&s).unwrap()
            })
            .collect();
        let door = OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        ed.model.add_opening(walls[0], &door).unwrap();
        ed.reload().unwrap();
        ed.selection = vec![Sel::Wall(walls[0])];
        let (ctx, th) = driven_ctx();
        Hand { ed, ctx, th, walls }
    }

    fn frame(&mut self, events: Vec<Event>) -> Probe {
        let ed = &mut self.ed;
        pass_on(&self.ctx, &mut self.th, egui::Id::new("layer_type_hand"), (600.0, 1000.0), events, &mut |c: &egui::Context| {
            egui::CentralPanel::default().show(c, |ui| props(ui, ed, false));
        })
    }

    fn texts(&mut self) -> Vec<String> {
        self.frame(vec![]);
        self.frame(vec![]).text
    }

    fn says(&mut self, part: &str) -> bool {
        self.texts().iter().any(|t| t.contains(part))
    }

    /// Clicks the `n`-th control of that name.
    fn click_nth(&mut self, label: &str, n: usize) {
        for _ in 0..4 {
            self.frame(vec![]);
        }
        let p = self.frame(vec![]);
        let mut hits: Vec<_> = p.controls.iter().filter(|c| c.label == label && !c.clipped_out).collect();
        // the accessibility tree lists nodes in hash order: `n` counts from the top of the panel
        hits.sort_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y).then(a.rect.min.x.total_cmp(&b.rect.min.x)));
        let pos = hits.get(n).unwrap_or_else(|| panic!("no {label:?} {n}: {:?}", p.text)).rect.center();
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
        self.frame(vec![]);
    }

    /// Turns the wheel over the row `over` in small steps until the list shows the row `to` whole.
    fn scroll_to(&mut self, over: &str, to: &str) {
        let p = self.frame(vec![]);
        let at = p.controls.iter().find(|c| c.label == over && !c.clipped_out);
        let pos = at.unwrap_or_else(|| panic!("no {over:?}: {:?}", p.text)).rect.center();
        self.frame(vec![Event::PointerMoved(pos)]);
        let mut seen = vec![];
        for _ in 0..30 {
            let p = self.frame(vec![]);
            let drawn = p.shapes.iter().zip(&p.clips).find(|(s, _)| matches!(s, egui::Shape::Text(t) if t.galley.text() == to));
            let view = drawn.map(|(_, (_, view))| *view);
            let row = p.controls.iter().find(|c| c.label == to).map(|c| c.rect);
            if view.zip(row).is_some_and(|(v, r)| v.expand(0.5).contains_rect(r)) {
                return;
            }
            seen.push((row, view));
            let delta = egui::vec2(0.0, -40.0);
            self.frame(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers: Modifiers::NONE }]);
            for _ in 0..15 {
                self.frame(vec![]);
            }
        }
        panic!("the wheel never shows {to:?} whole (row, visible part of the list): {seen:?}");
    }

    fn click(&mut self, label: &str) {
        self.click_nth(label, 0);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
    }

    fn enter(&mut self, field: &str, text: &str) {
        self.click(field);
        self.key(Key::A, Modifiers::COMMAND);
        self.frame(vec![Event::Text(text.into())]);
        self.key(Key::Enter, Modifiers::NONE);
        self.frame(vec![]);
    }

    fn type_of(&self, table: &str, id: i64) -> TypeRef {
        self.ed.model.type_ref(table, id).unwrap().unwrap()
    }

    fn name(&self, t: TypeRef) -> String {
        self.ed.model.type_info(t).unwrap().unwrap().name
    }

    /// Thicknesses of the layers of wall `i`, in tenths of a millimetre.
    fn mm(&self, i: usize) -> Vec<i64> {
        sizes(&self.ed.model, self.type_of("wall", self.walls[i]))
    }
}

fn sizes(m: &Model, t: TypeRef) -> Vec<i64> {
    layers_of(m, t).unwrap().iter().map(|l| (l.thickness * 1e4).round() as i64).collect()
}

#[test]
fn a_thickness_changes_all_of_the_type_in_one_step_and_offers_undo() {
    let mut h = Hand::new();
    assert!(h.says("All 3 of this type"), "the count stands before the change");
    assert!(h.says("Doors and windows in these walls: 1"));
    let step = h.ed.top_entry();
    h.enter(T1, "300");
    assert!((0..3).all(|i| h.mm(i) == [3000, 200]), "{:?}", h.mm(1));
    assert!(h.ed.status.as_deref().is_some_and(|s| s.contains('3')), "{:?}", h.ed.status);
    assert!(h.ed.undo_offer.is_some());
    assert!(crate::shell::highlight::shows(&[mark(h.type_of("wall", h.walls[0]))]));
    h.click("Rename to Brick 320");
    assert_eq!(h.name(h.type_of("wall", h.walls[2])), "Brick 320");
    h.ed.undo();
    assert_eq!((h.mm(2), h.ed.top_entry()), (vec![2000, 200], step), "one step holds the size and the name");
}

#[test]
fn a_refused_rename_leaves_the_thickness_changed() {
    let mut h = Hand::new();
    h.enter(T1, "300");
    let step = h.ed.top_entry();
    let key = egui::Id::new("ddc.layer_type.rename");
    let mut o = h.ctx.data(|d| d.get_temp::<Rename>(key)).expect("the offer");
    o.body = o.body.with_size(0, -1.0);
    h.ctx.data_mut(|d| d.insert_temp(key, o));
    h.click("Rename to Brick 320");
    assert!((0..3).all(|i| h.mm(i) == [3000, 200]), "the thickness stays: {:?}", h.mm(0));
    assert_eq!((h.name(h.type_of("wall", h.walls[0])).as_str(), h.ed.top_entry()), ("Brick 220", step));
    assert!(h.ed.status.is_some(), "the reason is said");
    h.ed.undo();
    assert_eq!(h.mm(2), [2000, 200], "and is still one step back");
}

#[test]
fn only_this_one_moves_to_a_copy_of_the_type() {
    let mut h = Hand::new();
    h.click("Only this one");
    h.enter(T1, "+50");
    assert_eq!((h.mm(0), h.mm(1), h.mm(2)), (vec![2500, 200], vec![2000, 200], vec![2000, 200]));
    assert_eq!(h.name(h.type_of("wall", h.walls[0])), "Brick 270");
    assert!(h.ed.status.as_deref().is_some_and(|s| s.contains("Brick 270")), "{:?}", h.ed.status);
    h.ed.undo();
    assert_eq!(h.type_of("wall", h.walls[0]), h.type_of("wall", h.walls[1]), "one step back");
}

#[test]
fn several_selected_walls_change_together_and_mixed_types_show_nothing() {
    let mut h = Hand::new();
    h.ed.selection = vec![Sel::Wall(h.walls[0]), Sel::Wall(h.walls[1])];
    h.click("Only these 2");
    h.enter(T2, "30");
    assert_eq!((h.mm(0), h.mm(1), h.mm(2)), (vec![2000, 300], vec![2000, 300], vec![2000, 200]));
    h.ed.selection = vec![Sel::Wall(h.walls[0]), Sel::Wall(h.walls[2])];
    assert!(!h.says("Thickness"), "one field for two types would be untrue");
}

#[test]
fn a_refused_thickness_stays_with_reason_and_range() {
    let mut h = Hand::new();
    let step = h.ed.top_entry();
    for (typed, range) in [("-5", "above zero"), ("0", "above zero"), ("abc", "above zero"), ("9000", "At most ")] {
        h.enter(T1, typed);
        assert_eq!(h.mm(0), [2000, 200], "{typed}");
        let t = h.texts();
        assert!(t.iter().any(|t| t.starts_with("1 · Thickness: ") && t.contains(range)), "{typed}: {t:?}");
        assert!(t.iter().any(|t| t == typed), "the typed text stays: {t:?}");
    }
    assert_eq!(h.ed.top_entry(), step);
    h.enter("Total", "15");
    assert!(h.says("Total: At least "), "the plaster alone is 20");
    h.enter(T1, "240");
    assert_eq!(h.mm(0), [2400, 200]);
    assert!(!h.says("At most ") && !h.says("At least "));
}

#[test]
fn a_new_total_goes_to_the_core() {
    let mut h = Hand::new();
    h.enter("Total", "320");
    assert_eq!(h.mm(1), [3000, 200]);
}

#[test]
fn layers_are_added_and_removed_but_the_last_one_stays() {
    let mut h = Hand::new();
    h.click("Add layer");
    assert_eq!(h.mm(2), [2000, 200, 200]);
    h.click_nth("Remove layer", 1);
    h.click_nth("Remove layer", 1);
    assert_eq!(h.mm(2), [2000]);
    let p = h.frame(vec![]);
    assert!(!p.controls.iter().any(|c| c.label == "Remove layer"), "a type needs a layer");
    h.ed.undo();
    assert_eq!(h.mm(2), [2000, 200]);
}

const GRIP: &str = "Drag the layer, or press the up and down arrow keys";

impl Hand {
    fn layers(&self) -> Vec<TypeLayer> {
        layers_of(&self.ed.model, self.type_of("wall", self.walls[0])).unwrap()
    }

    fn at(&mut self, label: &str) -> egui::Pos2 {
        for _ in 0..4 {
            self.frame(vec![]);
        }
        let p = self.frame(vec![]);
        p.controls.iter().find(|c| c.label == label).unwrap_or_else(|| panic!("no {label:?}: {:?}", p.text)).rect.center()
    }
}

#[test]
fn layers_change_their_order_by_keys_and_by_dragging_in_one_step_each() {
    let mut h = Hand::new();
    let step = h.ed.top_entry();
    h.click(&format!("1 · {GRIP}"));
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.frame(vec![]);
    assert_eq!(h.mm(2), [200, 2000], "down by the key");
    h.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(h.mm(2), [200, 2000], "the last place");
    h.key(Key::ArrowUp, Modifiers::NONE);
    h.frame(vec![]);
    assert_eq!(h.mm(2), [2000, 200], "the handle keeps the keys after a move");
    h.ed.undo();
    h.ed.undo();
    assert_eq!(h.ed.top_entry(), step, "one step per move");
    let (from, to) = (h.at(&format!("2 · {GRIP}")), h.at(T1));
    let btn = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.frame(vec![Event::PointerMoved(from)]);
    h.frame(vec![btn(from, true)]);
    h.frame(vec![Event::PointerMoved(from.lerp(to, 0.5))]);
    h.frame(vec![Event::PointerMoved(to)]);
    assert_eq!(h.mm(2), [2000, 200], "nothing before the drop");
    h.frame(vec![btn(to, false)]);
    h.frame(vec![]);
    assert_eq!(h.mm(2), [200, 2000], "dropped on the first");
    h.ed.undo();
    assert_eq!(h.ed.top_entry(), step);
}

#[test]
fn a_moved_layer_takes_its_regions_along_for_all_and_for_only_this_one() {
    use ddc_geom::wall_edit::Region;
    let mut h = Hand::new();
    let t = h.type_of("wall", h.walls[0]).id;
    let mut s = h.ed.model.wall_structure(t, 3.0).unwrap();
    // the brick is plaster above 1 m
    s.regions = vec![
        Region { layer: 0, z0: 0.0, z1: 1.0, material: 0 },
        Region { layer: 0, z0: 1.0, z1: 3.0, material: 1 },
        Region { layer: 1, z0: 0.0, z1: 3.0, material: 1 },
    ];
    h.ed.model.set_wall_structure(t, &s).unwrap();
    h.ed.reload().unwrap();
    let split = |h: &Hand, i: usize| -> Vec<(usize, usize)> {
        let s = h.ed.model.wall_structure(h.type_of("wall", h.walls[i]).id, 3.0).unwrap();
        let mut v: Vec<(usize, usize)> = s.regions.iter().map(|r| (r.layer, r.material)).collect();
        v.sort_unstable();
        v
    };
    assert_eq!(split(&h, 0), [(0, 0), (0, 1), (1, 1)]);
    h.click(&format!("1 · {GRIP}"));
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.frame(vec![]);
    assert_eq!((h.mm(0), split(&h, 0)), (vec![200, 2000], vec![(0, 0), (1, 0), (1, 1)]));
    h.ed.undo();
    assert_eq!(split(&h, 0), [(0, 0), (0, 1), (1, 1)]);
    let v = read(&h.ed).unwrap();
    let Body::Layers(l, p) = &v.body else { panic!("a wall has layers") };
    let body = Body::Layers(moved(l, 0, 1), moved(p, 0, 1));
    write(&mut h.ed.model, v.t, Some(v.picked.as_slice()), "Alone", &body).unwrap();
    assert_eq!(split(&h, 0), [(0, 0), (1, 0), (1, 1)], "the copy");
    assert_eq!(split(&h, 1), [(0, 0), (0, 1), (1, 1)], "the type of the others");
}

#[test]
fn the_function_of_a_layer_sets_the_limits_of_the_core() {
    let mut h = Hand::new();
    let l = h.layers();
    assert_eq!((l[0].function, core_range(&l)), (LayerFn::Structure, (0, 0)));
    assert!(h.says("Core: layer 1"));
    let step = h.ed.top_entry();
    h.click("2 · Function");
    h.click(wte::fn_label(false, LayerFn::Structure));
    let l = h.layers();
    assert_eq!((l[1].function, l[1].priority, l[1].guessed), (LayerFn::Structure, 1, false));
    assert!(h.says("Core: layers 1 to 2"));
    h.ed.undo();
    assert_eq!(h.ed.top_entry(), step);
}

#[test]
fn a_new_layer_takes_the_material_beside_it_and_leaves_the_core() {
    let mut h = Hand::new();
    h.click_nth("Remove layer", 1);
    h.click("Add layer");
    let l = h.layers();
    assert_eq!((l[1].material.as_str(), l[1].function), ("brick", LayerFn::Finish1));
    assert_eq!(core_range(&l), (0, 0));
}

#[test]
fn a_typed_thickness_is_shown_before_it_is_written() {
    let mut h = Hand::new();
    let step = h.ed.top_entry();
    let rev = h.ed.cache_key();
    h.click(T1);
    h.key(Key::A, Modifiers::COMMAND);
    for (typed, sum) in [("3", "23"), ("0", "50"), ("0", "320")] {
        h.frame(vec![Event::Text(typed.into())]);
        let t = h.texts();
        assert!(t.iter().any(|t| t.contains(&format!("Total: {sum}"))), "{sum}: {t:?}");
        assert_eq!((h.mm(0), h.ed.cache_key()), (vec![2000, 200], rev), "nothing is written");
    }
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.mm(0), [3000, 200]);
    assert!(!h.says("Total: "));
    h.ed.undo();
    assert_eq!(h.ed.top_entry(), step, "one step for all keys");
}

#[test]
fn the_layers_fit_a_narrow_panel_in_both_directions() {
    let mut h = Hand::new();
    for rtl in [false, true] {
        let ed = &mut h.ed;
        let mut p = Probe::default();
        for _ in 0..4 {
            p = pass_on(&h.ctx, &mut h.th, egui::Id::new(("layers_narrow", rtl)), (280.0, 1200.0), vec![], &mut |c: &egui::Context| {
                egui::CentralPanel::default().show(c, |ui| {
                    let side = if rtl { egui::Align::Max } else { egui::Align::Min };
                    ui.with_layout(egui::Layout::top_down(side), |ui| props(ui, ed, false));
                });
            });
        }
        assert!(p.elided.is_empty(), "{rtl}: {:?}", p.elided);
        let out: Vec<_> = p.controls.iter().filter(|c| c.rect.right() > 280.5 || c.rect.left() < -0.5).map(|c| &c.label).collect();
        let has = |l: &str| p.controls.iter().any(|c| c.label == l);
        assert!(out.is_empty() && has(T1) && has("2 · Function") && has(&format!("2 · {GRIP}")), "{rtl}: {out:?}");
    }
}

#[test]
fn pinned_walls_are_asked_about_first() {
    let mut h = Hand::new();
    h.ed.model.pin(&[("wall", h.walls[1])]).unwrap();
    h.ed.reload().unwrap();
    h.enter(T1, "300");
    assert_eq!(h.mm(0), [2000, 200], "nothing before the answer");
    assert!(h.says("Pinned elements of this type: 1"));
    h.click("Cancel");
    assert!(!h.says("Pinned elements") && h.mm(0) == [2000, 200]);
    h.enter(T1, "300");
    h.click("Without pinned");
    assert_eq!((h.mm(0), h.mm(1), h.mm(2)), (vec![3000, 200], vec![2000, 200], vec![3000, 200]));
    h.ed.undo();
    h.enter(T1, "300");
    h.click("Change them too");
    assert_eq!((h.mm(0), h.mm(1)), (vec![3000, 200], vec![3000, 200]));
    assert!(h.ed.model.is_pinned("wall", h.walls[1]).unwrap());
}

#[test]
fn only_a_pinned_wall_is_asked_about_too() {
    let mut h = Hand::new();
    h.ed.model.pin(&[("wall", h.walls[0])]).unwrap();
    h.ed.reload().unwrap();
    h.click("Only this one");
    h.enter(T1, "300");
    assert_eq!(h.mm(0), [2000, 200], "nothing before the answer");
    let p = h.frame(vec![]);
    assert!(!p.controls.iter().any(|c| c.label == "Without pinned"), "nothing would be left to change");
    h.click("Change them too");
    assert_eq!((h.mm(0), h.mm(1)), (vec![3000, 200], vec![2000, 200]));
    assert!(h.ed.model.is_pinned("wall", h.walls[0]).unwrap());
}

#[test]
fn floors_and_ceilings_of_one_type_are_counted_and_changed_the_same_way() {
    let mut h = Hand::new();
    let level = h.ed.level;
    let slab_type = h.ed.model.add_slab_type("Deck 200", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let ring = |x: f64| vec![(x, 20.0), (x + 4.0, 20.0), (x + 4.0, 24.0), (x, 24.0)];
    let floor = SlabSpec { level, slab_type, offset: 0.0, outer: ring(0.0), holes: vec![] };
    let a = h.ed.model.add_slab(&floor).unwrap();
    let ceiling = CeilingSpec { level, slab_type, height: 2.7, outer: ring(6.0), holes: vec![] };
    let b = h.ed.model.add_ceiling(&ceiling).unwrap();
    h.ed.reload().unwrap();
    h.ed.selection = vec![Sel::Slab(a)];
    assert!(h.says("All 2 of this type") && h.says("The top stays in place."));
    h.enter(T1, "250");
    assert_eq!(sizes(&h.ed.model, h.type_of("ceiling", b)), [2500]);
    h.ed.selection = vec![Sel::Body(crate::editor::bodies::BodyKind::Ceiling, b)];
    assert!(h.says("The underside stays in place."));
    h.click("Only this one");
    h.enter(T1, "100");
    assert_eq!(sizes(&h.ed.model, h.type_of("ceiling", b)), [1000]);
    assert_eq!(sizes(&h.ed.model, h.type_of("slab", a)), [2500]);
}

#[test]
fn a_changed_roof_type_marks_every_element_of_it() {
    use crate::shell::{highlight, panels::browser};
    let mut h = Hand::new();
    let level = h.ed.level;
    let slab_type = h.ed.model.add_slab_type("Deck 200", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let ring = |x: f64| vec![(x, 20.0), (x + 4.0, 20.0), (x + 4.0, 24.0), (x, 24.0)];
    let kind = ddc_model::RoofKind::Footprint { ring: ring(12.0), slopes: vec![Some(30.0); 4], mansard: None };
    let roof = ddc_model::RoofSpec { level, slab_type, offset: 3.0, overhang: 0.3, fascia: 0.0, kind };
    let roof = h.ed.model.add_roof(&roof).unwrap();
    let ceiling = CeilingSpec { level, slab_type, height: 2.7, outer: ring(6.0), holes: vec![] };
    let ceiling = h.ed.model.add_ceiling(&ceiling).unwrap();
    h.ed.reload().unwrap();
    let sel = |table, id| crate::section_view::sel_of(table, id).unwrap();
    let want = [sel("roof", roof), sel("ceiling", ceiling)];
    h.ed.selection = vec![want[0]];
    h.enter(T1, "250");
    let act = mark(h.type_of("roof", roof));
    assert!(highlight::shows(&[act]), "the short mark");
    let marked: Vec<Sel> = highlight::members(&h.ed.model, &[act]).iter().map(|i| i.sel).collect();
    assert_eq!(marked, want);
    let rows = browser::families(&h.ed.model, &ddc_ui::Catalog::new(ddc_ui::Lang::En));
    let row = rows.iter().flat_map(|g| &g.kids).find(|n| n.act == act).expect("a type in use");
    assert_eq!(row.right, "2", "the browser counts the same elements");
}

#[test]
fn a_thicker_roof_keeps_its_top_as_the_panel_says() {
    let mut h = Hand::new();
    let level = h.ed.level;
    let slab_type = h.ed.model.add_slab_type("Deck 200", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(12.0, 20.0), (18.0, 20.0), (18.0, 24.0), (12.0, 24.0)];
    let kind = ddc_model::RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(45.0), None], mansard: None };
    let roof = ddc_model::RoofSpec { level, slab_type, offset: 3.0, overhang: 0.3, fascia: 0.0, kind };
    let roof = h.ed.model.add_roof(&roof).unwrap();
    h.ed.reload().unwrap();
    h.ed.selection = vec![crate::section_view::sel_of("roof", roof).unwrap()];
    assert!(h.says("The top stays in place."));
    let top = |h: &Hand| -> Vec<Vec<[i64; 3]>> {
        let mm = |x: f64| (x * 1e6).round() as i64;
        let g = h.ed.model.roof_geometry(roof).unwrap();
        g.faces.iter().map(|f| f.pts.iter().map(|p| [mm(p.x), mm(p.y), mm(p.z)]).collect()).collect()
    };
    let ends = |h: &Hand| -> (f64, f64) {
        let z = h.ed.model.roof_mesh(roof).unwrap().positions.into_iter().map(|p| p.z);
        z.fold((f64::MAX, f64::MIN), |a, z| (a.0.min(z), a.1.max(z)))
    };
    let (faces, (low, high)) = (top(&h), ends(&h));
    h.enter(T1, "300");
    assert_eq!(top(&h), faces);
    let (low1, high1) = ends(&h);
    assert!((high1 - high).abs() < 1e-9 && low1 < low - 0.05, "it grows down: {low} {low1}, {high} {high1}");
}

/// Two columns and a beam of one type under the hand; the first column is selected.
fn with_members(h: &mut Hand, name: &str, shape: &str) -> [i64; 3] {
    let level = h.ed.level;
    let member_type = h.ed.model.add_member_type(name, &MemberShape::parse(shape).unwrap(), "Concrete").unwrap();
    let column = |x: f64| ColumnSpec {
        level,
        top_level: None,
        member_type,
        structural: true,
        at: (x, 20.0),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    let beam = BeamSpec {
        level,
        member_type,
        a: (0.0, 25.0, 3.0),
        b: (6.0, 25.0, 3.0),
        bulge: 0.0,
        yjust: Just::default(),
        zjust: Just::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
        top_level: None,
    };
    let m = &mut h.ed.model;
    let ids = [m.add_column(&column(0.0)).unwrap(), m.add_column(&column(4.0)).unwrap(), m.add_beam(&beam).unwrap()];
    h.ed.reload().unwrap();
    h.ed.selection = vec![column_sel(ids[0])];
    ids
}

fn column_sel(id: i64) -> Sel {
    Sel::Body(crate::editor::bodies::BodyKind::Column, id)
}

/// Section and material of the type of an element.
fn made(h: &Hand, table: &str, id: i64) -> (String, String) {
    match body_of(&h.ed.model, h.type_of(table, id)).unwrap().unwrap() {
        Body::Section(s, m) => (s.text(), m),
        Body::Layers(..) => panic!("a member has a section"),
    }
}

#[test]
fn a_column_section_changes_all_of_the_type_or_only_this_one() {
    let mut h = Hand::new();
    let [a, b, beam] = with_members(&mut h, "C 300x400", "rect 0.3 0.4");
    assert!(h.says("All 3 of this type"), "columns and beams share the type");
    let step = h.ed.top_entry();
    h.enter("Width", "350");
    for (table, id) in [("col", a), ("col", b), ("beam", beam)] {
        assert_eq!(made(&h, table, id).0, "rect 0.35 0.4", "{table} {id}");
    }
    h.click("Rename to C 350x400");
    assert_eq!(h.name(h.type_of("col", b)), "C 350x400");
    h.ed.undo();
    assert_eq!((made(&h, "beam", beam).0.as_str(), h.ed.top_entry()), ("rect 0.3 0.4", step), "one step");
    h.click("Only this one");
    h.enter("Height", "+100");
    assert_eq!((made(&h, "col", a).0.as_str(), made(&h, "col", b).0.as_str()), ("rect 0.3 0.5", "rect 0.3 0.4"));
    assert_eq!(h.name(h.type_of("col", a)), "C 300x500");
    h.ed.undo();
    assert_eq!((h.type_of("col", a), h.ed.top_entry()), (h.type_of("col", b), step), "one step back");
}

#[test]
fn a_beam_changes_its_material_in_one_step() {
    let mut h = Hand::new();
    let [a, _, beam] = with_members(&mut h, "HEB", "i 0.2 0.2 0.009 0.015");
    h.ed.selection = vec![Sel::Body(crate::editor::bodies::BodyKind::Beam, beam)];
    let step = h.ed.top_entry();
    h.click("Material");
    // steel stands below the fold, but not at the end: a full turn would push it out at the top
    h.scroll_to("Brick", "Steel");
    h.click("Steel");
    assert_eq!(made(&h, "col", a).1, "steel", "the whole type");
    h.ed.undo();
    assert_eq!((made(&h, "beam", beam).1.as_str(), h.ed.top_entry()), ("Concrete", step));
    h.enter("Web thickness", "10");
    assert_eq!(made(&h, "beam", beam).0, "i 0.2 0.2 0.01 0.015");
    assert!(!h.says("Rename to"));
}

#[test]
fn a_rolled_section_with_other_sizes_is_renamed_with_the_change() {
    let mut h = Hand::new();
    let [a, b, _] = with_members(&mut h, "IPE 300", "i 0.3 0.15 0.0071 0.0107");
    let step = h.ed.top_entry();
    let own = "IPE 300 (320\u{d7}150\u{d7}7.1\u{d7}10.7)";
    h.enter("Height", "320");
    assert_eq!(h.name(h.type_of("col", b)), own);
    assert!(h.ed.status.as_deref().is_some_and(|s| s.contains(own)), "{:?}", h.ed.status);
    assert!(!h.says("Rename to"));
    h.ed.undo();
    assert_eq!((h.name(h.type_of("col", b)).as_str(), h.ed.top_entry()), ("IPE 300", step), "one step");
    h.click("Only this one");
    h.enter("Height", "320");
    assert_eq!((h.name(h.type_of("col", a)).as_str(), h.name(h.type_of("col", b)).as_str()), (own, "IPE 300"));
}

#[test]
fn sizes_that_make_no_section_are_refused_with_the_range() {
    let mut h = Hand::new();
    let [a, ..] = with_members(&mut h, "HEB", "i 0.2 0.2 0.009 0.015");
    let step = h.ed.top_entry();
    for typed in ["0", "-5", "abc"] {
        h.enter("Height", typed);
        assert!(h.says("Height: Not a valid positive value"), "{typed}: {:?}", h.texts());
    }
    h.enter("Flange thickness", "150");
    assert!(h.says("At most "), "the flanges would meet: {:?}", h.texts());
    assert!(!h.texts().iter().any(|t| t.contains("bad section")), "in words");
    assert_eq!((made(&h, "col", a).0.as_str(), h.ed.top_entry()), ("i 0.2 0.2 0.009 0.015", step));
}

#[test]
fn a_pinned_column_is_asked_about_first() {
    let mut h = Hand::new();
    let [a, b, _] = with_members(&mut h, "C 300x400", "rect 0.3 0.4");
    h.ed.model.pin(&[("col", b)]).unwrap();
    h.ed.reload().unwrap();
    h.enter("Width", "350");
    assert_eq!(made(&h, "col", a).0, "rect 0.3 0.4", "nothing before the answer");
    h.click("Without pinned");
    assert_eq!((made(&h, "col", a).0.as_str(), made(&h, "col", b).0.as_str()), ("rect 0.35 0.4", "rect 0.3 0.4"));
}

#[test]
fn the_section_fits_a_narrow_panel() {
    let mut h = Hand::new();
    with_members(&mut h, "C 300x400", "rect 0.3 0.4");
    let ed = &mut h.ed;
    let mut p = Probe::default();
    for _ in 0..4 {
        p = pass_on(&h.ctx, &mut h.th, egui::Id::new("layer_type_narrow"), (280.0, 1000.0), vec![], &mut |c: &egui::Context| {
            egui::CentralPanel::default().show(c, |ui| props(ui, ed, false));
        });
    }
    assert!(p.elided.is_empty(), "{:?}", p.elided);
    let out: Vec<_> = p.controls.iter().filter(|c| c.rect.right() > 280.5 || c.rect.left() < -0.5).map(|c| &c.label).collect();
    assert!(out.is_empty() && p.controls.iter().any(|c| c.label == "Width"), "{out:?}");
}

/// The whole panel: size, count, weight and the way to the type window.
#[test]
fn the_properties_panel_shows_section_and_weight_of_columns_and_beams() {
    let mut h = Hand::new();
    let [a, _, beam] = with_members(&mut h, "C 300x400", "rect 0.3 0.4");
    let mut app = crate::shell::EditorApp::new(h.ed, None, "t".into());
    app.sh.cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    for sel in [column_sel(a), Sel::Body(crate::editor::bodies::BodyKind::Beam, beam)] {
        app.ed.selection = vec![sel];
        let mut p = Probe::default();
        for _ in 0..4 {
            p = pass_on(&h.ctx, &mut h.th, egui::Id::new("layer_type_app"), (1600.0, 4000.0), vec![], &mut |c: &egui::Context| app.ui(c, None));
        }
        for want in ["All 3 of this type", "Volume", "Weight", "Width", "Material", "Edit type\u{2026}"] {
            let has = p.text.iter().any(|t| t == want) || p.controls.iter().any(|c| c.label == want);
            assert!(has, "{sel:?}, {want}: {:?}", p.text);
        }
    }
}

#[test]
fn panel_and_schedule_weigh_with_the_density_of_the_material_and_mark_a_guess() {
    use crate::schedule::{build_in, Cat, Val};
    let mut h = Hand::new();
    let [a, ..] = with_members(&mut h, "C 300x400", "rect 0.3 0.4");
    let mut app = crate::shell::EditorApp::new(h.ed, None, "t".into());
    app.sh.cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    let note = crate::tr("fam_params.density_guess", &[]);
    // 0.3 x 0.4 x 3 m
    for (density, kg, shown) in [(Some(2000.0), 720.0, "720"), (None, 864.0, "\u{2248}\u{a0}864")] {
        let spec = ddc_model::MaterialSpec { density, ..ddc_model::material_defaults("Concrete") };
        app.ed.model.set_material("Concrete", &spec).unwrap();
        app.ed.reload().unwrap();
        let t = build_in(&app.ed, Cat::Columns, false);
        let at = t.cols.iter().position(|c| c.key == "kg").unwrap();
        for r in &t.rows {
            assert!(matches!(r.vals[at], Val::N(x) if (x - kg).abs() < 1e-6), "{:?}", r.vals[at]);
        }
        let by = t.cols.iter().position(|c| c.key == "kg_by");
        assert_eq!(by.map(|j| t.rows[0].vals[j].clone()), density.is_none().then(|| Val::T(format!("{note}: 2400 kg/m\u{b3}"))));
        let rows = panel_rows(&mut app, &h.ctx, &mut h.th, &[column_sel(a)]);
        assert!(rows.iter().any(|r| r.0.starts_with(shown)), "{shown}: {:?}", rows.iter().map(|r| &r.0).collect::<Vec<_>>());
        assert_eq!(rows.iter().any(|r| r.0 == note), density.is_none());
    }
}

/// The texts of the whole panel and where they stand, with `sel` selected.
fn panel_rows(app: &mut crate::shell::EditorApp, ctx: &egui::Context, th: &mut ddc_ui::Theme, sel: &[Sel]) -> Vec<(String, egui::Rect)> {
    app.ed.selection = sel.to_vec();
    let mut p = Probe::default();
    for _ in 0..4 {
        p = pass_on(ctx, th, egui::Id::new("layer_type_app"), (1600.0, 4000.0), vec![], &mut |c: &egui::Context| app.ui(c, None));
    }
    p.spans
}

#[test]
fn type_values_stand_under_the_sizes_and_only_once() {
    const DOOR: &str = "family Leaf\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\n\
        extrude Plate rect(0, 0, Width, 40mm) z(0, Height)\ntype \"900 x 2100\" Width=900mm\n";
    let mut h = Hand::new();
    let [column, ..] = with_members(&mut h, "C 300x400", "rect 0.3 0.4");
    let m = &mut h.ed.model;
    let slab_type = m.add_slab_type("Deck 200", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 30.0), (4.0, 30.0), (4.0, 34.0), (0.0, 34.0)];
    let floor = m.add_slab(&SlabSpec { level: h.ed.level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    let door = m.sql().query_row("SELECT id FROM opening", [], |r| r.get(0)).unwrap();
    let fid = m.load_family(DOOR).unwrap();
    let t = m.comp_type_id(fid, "900 x 2100").unwrap().unwrap();
    m.set_opening_component_type(door, t).unwrap();
    h.ed.reload().unwrap();
    let walls = [Sel::Wall(h.walls[0]), Sel::Wall(h.walls[1])];
    let mut app = crate::shell::EditorApp::new(h.ed, None, "t".into());
    app.sh.cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    let cases: [(&[Sel], &str, &str); 5] = [
        (&walls[..1], "Height", "LAYERS OF THE TYPE"),
        (&walls[..], "Height", "LAYERS OF THE TYPE"),
        (&[column_sel(column)], "Type", "SECTION OF THE TYPE"),
        (&[Sel::Slab(floor)], "Type", "LAYERS OF THE TYPE"),
        (&[Sel::Opening(door)], "In wall", "FAMILY PARAMETERS"),
    ];
    for (sel, size, title) in cases {
        let rows = panel_rows(&mut app, &h.ctx, &mut h.th, sel);
        let at: Vec<egui::Rect> = rows.iter().filter(|r| r.0 == title).map(|r| r.1).collect();
        let [at] = at[..] else { panic!("{sel:?}: {title} stands {} times", at.len()) };
        // the texts of this panel, not those of the browser beside it
        let rows: Vec<_> = rows.iter().filter(|r| (r.1.left() - at.left()).abs() < 400.0).collect();
        let at = at.top();
        let first = |t: &str| rows.iter().filter(|r| r.0 == t).map(|r| r.1.top()).fold(f32::MAX, f32::min);
        assert!(first(size) < at, "{sel:?}: under {size}");
        let phases = first("PHASES");
        assert!(at < phases && phases < f32::MAX, "{sel:?}: above the phases ({at}, {phases})");
        assert!(!rows.iter().any(|r| r.0 == "Layers"), "{sel:?}: the read-only copy is gone");
    }
}

/// The whole panel, not the section alone: one and several selected.
#[test]
fn the_properties_panel_shows_the_layers_for_one_and_for_several() {
    let mut h = Hand::new();
    let walls = h.walls.clone();
    let mut app = crate::shell::EditorApp::new(h.ed, None, "t".into());
    app.sh.cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    for sel in [&walls[..1], &walls[..2]] {
        app.ed.selection = sel.iter().map(|w| Sel::Wall(*w)).collect();
        let mut p = Probe::default();
        for _ in 0..4 {
            p = pass_on(&h.ctx, &mut h.th, egui::Id::new("layer_type_app"), (1600.0, 4000.0), vec![], &mut |c: &egui::Context| app.ui(c, None));
        }
        for want in ["All 3 of this type", T1] {
            assert!(p.text.iter().any(|t| t == want), "{} selected, {want}: {:?}", sel.len(), p.text);
        }
    }
}
