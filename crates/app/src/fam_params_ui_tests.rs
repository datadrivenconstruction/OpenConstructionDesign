// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type values changed in the properties, by the real fields and buttons.
use super::*;
use crate::layout_contract::{driven_ctx, pass_on, Probe};
use egui::{Event, Key, Modifiers, PointerButton};

const DEF: &str = "family Board\ncategory furniture\nparam Width length type 800mm\n\
    ref Left x = 0mm\nref Right x = Width\n\
    extrude Plate rect(Left, 0, Right, 20mm) z(0, 20mm)\ntype \"800 x 20\" Width=800mm\n";

struct Hand {
    ed: Editor,
    ctx: egui::Context,
    th: ddc_ui::Theme,
    ids: Vec<i64>,
}

impl Hand {
    /// Three boards of one type, the first selected.
    fn new() -> Hand {
        Hand::of(DEF)
    }

    fn of(def: &str) -> Hand {
        crate::layout_contract::own_folder();
        crate::shell::highlight::clear();
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.level;
        let fid = ed.model.load_family(def).unwrap();
        let t = ed.model.comp_type_id(fid, "800 x 20").unwrap().unwrap();
        let ids: Vec<i64> = (0..3)
            .map(|i| ed.model.add_component(&ddc_model::CompSpec::at(level, t, i as f64 * 2.0, 0.0)).unwrap())
            .collect();
        ed.selection = vec![Sel::Comp(ids[0])];
        let (ctx, th) = driven_ctx();
        Hand { ed, ctx, th, ids }
    }

    fn frame(&mut self, events: Vec<Event>) -> Probe {
        let ed = &mut self.ed;
        pass_on(&self.ctx, &mut self.th, egui::Id::new("fam_params_hand"), (600.0, 1000.0), events, &mut |c: &egui::Context| {
            egui::CentralPanel::default().show(c, |ui| props(ui, ed, false));
        })
    }

    fn click(&mut self, label: &str) {
        for _ in 0..4 {
            self.frame(vec![]);
        }
        let p = self.frame(vec![]);
        let pos = p
            .controls
            .iter()
            .find(|c| c.label == label && !c.clipped_out)
            .unwrap_or_else(|| panic!("no {label:?}: {:?}", p.text))
            .rect
            .center();
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
    }

    fn type_in(&mut self, field: &str, text: &str) {
        self.click(field);
        self.key(Key::A, Modifiers::COMMAND);
        self.frame(vec![Event::Text(text.into())]);
    }

    fn enter(&mut self, field: &str, text: &str) {
        self.type_in(field, text);
        self.key(Key::Enter, Modifiers::NONE);
        self.frame(vec![]);
    }

    /// Rect of the first painted text that starts with `start`.
    fn seen(&mut self, start: &str) -> Option<(String, egui::Rect)> {
        self.frame(vec![]);
        self.frame(vec![]).spans.into_iter().find(|s| s.0.starts_with(start))
    }

    fn own(&self, i: usize, name: &str) -> Option<Value> {
        let c = self.ed.model.component(self.ids[i]).unwrap();
        c.values.into_iter().find(|v| v.0 == name).map(|v| v.1)
    }

    fn width(&self, i: usize) -> f64 {
        let c = self.ed.model.component(self.ids[i]).unwrap();
        let fid = family_of(&self.ed.model, self.ids[i]).unwrap();
        value_of(&self.ed.model, c.ctype, &self.ed.model.family(fid).unwrap(), "Width").unwrap()
    }

    fn type_name(&self, i: usize) -> String {
        let fid = family_of(&self.ed.model, self.ids[i]).unwrap();
        read(&self.ed.model, self.ids[i]).filter(|v| v.fid == fid).and_then(|v| v.type_name).unwrap()
    }
}

#[test]
fn a_type_value_changes_all_says_so_and_offers_the_name() {
    let mut h = Hand::new();
    h.enter("Width", "900mm");
    assert!((0..3).all(|i| (h.width(i) - 0.9).abs() < 1e-9));
    assert!(h.ed.status.as_deref().is_some_and(|s| s.contains('3')), "{:?}", h.ed.status);
    assert!(h.ed.undo_offer.is_some());
    h.click("Rename to 900 x 20");
    assert_eq!(h.type_name(2), "900 x 20");
    h.ed.undo();
    assert_eq!(h.type_name(2), "800 x 20", "one step holds the size and the name");
    assert!((h.width(2) - 0.8).abs() < 1e-9);
}

#[test]
fn a_refused_rename_leaves_the_size_changed() {
    let mut h = Hand::new();
    h.enter("Width", "900mm");
    let step = h.ed.top_entry();
    let key = egui::Id::new("ddc.fam_params.rename");
    let mut o = h.ctx.data(|d| d.get_temp::<Rename>(key)).expect("the offer");
    o.change.2 = "No such".into();
    h.ctx.data_mut(|d| d.insert_temp(key, o));
    h.click("Rename to 900 x 20");
    assert!((0..3).all(|i| (h.width(i) - 0.9).abs() < 1e-9), "the size stays");
    assert_eq!((h.type_name(0).as_str(), h.ed.top_entry()), ("800 x 20", step));
    assert!(h.ed.status.is_some(), "the reason is said");
    h.ed.undo();
    assert!((h.width(2) - 0.8).abs() < 1e-9, "and is still one step back");
}

#[test]
fn only_this_one_moves_to_a_copy_of_the_type() {
    let mut h = Hand::new();
    h.click("Only this one");
    h.enter("Width", "+200");
    assert!((h.width(0) - 1.0).abs() < 1e-9, "{}", h.width(0));
    assert!((h.width(1) - 0.8).abs() < 1e-9 && (h.width(2) - 0.8).abs() < 1e-9);
    assert_eq!(h.type_name(0), "1000 x 20");
    h.ed.undo();
    assert_eq!(h.type_name(0), "800 x 20");
}

#[test]
fn a_refused_value_is_said_under_the_field() {
    let mut h = Hand::new();
    h.enter("Width", "-5mm");
    assert!((h.width(0) - 0.8).abs() < 1e-9);
    let p = h.frame(vec![]);
    assert!(p.text.iter().any(|t| t.starts_with("Width: ")), "{:?}", p.text);
}

/// A board with a second type value under the first, and a length and a text of its own.
const OWN: &str = "family Board\ncategory furniture\nparam Width length type 800mm\n\
    param Depth length type 20mm\nparam Lift length instance 0mm\nparam Tag text instance \"A\"\n\
    ref Left x = 0mm\nref Right x = Width\n\
    extrude Plate rect(Left, 0, Right, Depth) z(Lift, Lift + 20mm)\ntype \"800 x 20\" Width=800mm\n";

#[test]
fn a_refusal_stands_at_its_field_with_the_allowed_range() {
    let mut h = Hand::of(OWN);
    h.enter("Width", "-5mm");
    let (said, at) = h.seen("Width: ").expect("the reason");
    assert!(said.contains("At least "), "{said}");
    let next = h.seen("Depth").unwrap().1;
    assert!(at.bottom() <= next.top() + 1.0, "between its field and the next: {at:?} {next:?}");
    assert!(h.seen("-5mm").is_some(), "the typed text stays");
    let step = h.ed.top_entry();
    h.enter("Width", "900mm");
    assert!(h.seen("Width: ").is_none());
    assert!((h.width(0) - 0.9).abs() < 1e-9);
    assert_ne!(h.ed.top_entry(), step);
    h.ed.undo();
    assert_eq!(h.ed.top_entry(), step, "the trials left no step");
}

#[test]
fn the_range_is_the_last_value_the_model_takes() {
    let mut m = Model::open(":memory:").unwrap();
    let upto = |_: &mut Model, x: f64| match x <= 1.2345 {
        true => Ok(()),
        false => Err(ddc_model::Error::Invalid("too wide".into())),
    };
    let said = length_range(&mut m, 0.8, 20.0, false, upto).unwrap();
    let most: String = said.chars().filter(char::is_ascii_digit).collect();
    // fourteen halvings of 19.2 m end within two millimetres
    assert!(said.starts_with("At most ") && ["1233", "1234"].contains(&most.as_str()), "{said}");
    let never = |_: &mut Model, _: f64| Err(ddc_model::Error::Invalid("no".into()));
    assert_eq!(length_range(&mut m, 0.8, 20.0, false, never), None);
}

#[test]
fn leaving_the_field_applies_at_once() {
    let mut h = Hand::of(OWN);
    h.type_in("Width", "900mm");
    h.key(Key::Tab, Modifiers::NONE);
    h.frame(vec![]);
    assert!((h.width(1) - 0.9).abs() < 1e-9, "Tab: {}", h.width(1));
    h.type_in("Width", "950mm");
    h.click("Depth");
    assert!((h.width(1) - 0.95).abs() < 1e-9, "a click elsewhere: {}", h.width(1));
    h.type_in("Width", "700mm");
    h.key(Key::Escape, Modifiers::NONE);
    h.frame(vec![]);
    assert!((h.width(1) - 0.95).abs() < 1e-9, "Esc writes nothing");
}

#[test]
fn the_changed_elements_are_marked() {
    use crate::shell::highlight::shows;
    use crate::shell::panels::browser::Act;
    let mut h = Hand::new();
    let fid = family_of(&h.ed.model, h.ids[0]).unwrap();
    let of = |h: &Hand, i: usize| h.ed.model.component(h.ids[i]).unwrap().ctype;
    h.enter("Width", "900mm");
    assert!(shows(&[Act::Comp(fid, of(&h, 0))]));
    crate::shell::highlight::clear();
    h.click("Only this one");
    h.enter("Width", "1000mm");
    assert_ne!(of(&h, 0), of(&h, 1));
    assert!(shows(&[Act::Comp(fid, of(&h, 0))]), "the new type, not the old one");
}

#[test]
fn the_new_type_is_named_in_the_message() {
    let mut h = Hand::new();
    h.click("Only this one");
    h.enter("Width", "1000mm");
    let said = h.ed.status.clone().unwrap_or_default();
    assert!(said.contains('1') && said.contains("1000 x 20"), "{said}");
    assert!(h.ed.undo_offer.is_some());
}

#[test]
fn an_own_value_goes_to_every_selected_element_in_one_step() {
    let mut h = Hand::of(OWN);
    h.ed.selection = h.ids.iter().map(|i| Sel::Comp(*i)).collect();
    let step = h.ed.top_entry();
    h.enter("Tag", "B");
    assert!((0..3).all(|i| h.own(i, "Tag") == Some(Value::Text("B".into()))));
    let said = h.ed.status.clone().unwrap_or_default();
    assert!(said.contains('3') && h.ed.undo_offer.is_some(), "{said}");
    h.ed.undo();
    assert!((0..3).all(|i| h.own(i, "Tag").is_none()));
    assert_eq!(h.ed.top_entry(), step);
}

#[test]
fn differing_own_values_are_shown_as_such_and_plus_adds_to_each() {
    let mut h = Hand::of(OWN);
    h.enter("Lift", "100mm");
    h.ed.selection = h.ids[..2].iter().map(|i| Sel::Comp(*i)).collect();
    assert!(h.seen("<varies>").is_some());
    h.enter("Lift", "+50mm");
    let lift = |h: &Hand, i: usize| match h.own(i, "Lift") {
        Some(Value::Num(x)) => (x * 1000.0).round() as i64,
        other => panic!("{other:?}"),
    };
    assert_eq!((lift(&h, 0), lift(&h, 1)), (150, 50));
    assert!(h.own(2, "Lift").is_none(), "not selected");
}

#[test]
fn a_name_follows_only_the_size_it_states() {
    assert_eq!(renamed("900 x 900", "Height", 0.9, 1.0).as_deref(), Some("900 x 1000"));
    assert_eq!(renamed("W900", "Width", 0.9, 1.0).as_deref(), Some("W1000"));
    assert_eq!(renamed("D90", "Width", 0.9, 1.0), None);
}

#[test]
fn pinned_elements_are_asked_about() {
    let mut h = Hand::new();
    h.ed.model.pin(&[("comp", h.ids[2])]).unwrap();
    h.enter("Width", "900mm");
    assert!((h.width(0) - 0.8).abs() < 1e-9, "nothing before the answer");
    h.click("Without pinned");
    assert!((h.width(0) - 0.9).abs() < 1e-9 && (h.width(1) - 0.9).abs() < 1e-9);
    assert!((h.width(2) - 0.8).abs() < 1e-9);
}

#[test]
fn cancel_puts_the_field_back() {
    let mut h = Hand::new();
    h.ed.model.pin(&[("comp", h.ids[2])]).unwrap();
    h.enter("Width", "900mm");
    h.click("Cancel");
    let p = h.frame(vec![]);
    assert!(p.text.iter().any(|t| t == "800mm") && !p.text.iter().any(|t| t == "900mm"), "{:?}", p.text);
    assert!((h.width(0) - 0.8).abs() < 1e-9);
}

#[test]
fn a_group_member_is_named_as_one() {
    let mut h = Hand::new();
    h.ed.model.group_create("Bay", &[("comp", h.ids[0])]).unwrap();
    let p = h.frame(vec![]);
    let p = if p.text.iter().any(|t| t.contains("Bay")) { p } else { h.frame(vec![]) };
    assert!(p.text.iter().any(|t| t.contains("Bay")), "{:?}", p.text);
}

#[test]
fn a_formula_offers_no_way_around_the_pinned() {
    let mut h = Hand::new();
    h.ed.model.pin(&[("comp", h.ids[2])]).unwrap();
    h.enter("Width", "=900mm");
    let p = h.frame(vec![]);
    let offered = |label: &str| p.controls.iter().any(|c| c.label == label);
    assert!(offered("Change them too") && offered("Cancel"), "{:?}", p.text);
    assert!(!offered("Without pinned"), "{:?}", p.text);
}

#[test]
fn a_formula_asks_about_the_pinned_of_every_type() {
    let mut h = Hand::new();
    let fid = family_of(&h.ed.model, h.ids[0]).unwrap();
    let t = h.ed.model.add_comp_type(fid, "Other", &[("Width".into(), Value::Num(0.5))]).unwrap();
    let far = h.ed.model.add_component(&ddc_model::CompSpec::at(h.ed.level, t, 9.0, 0.0)).unwrap();
    h.ed.model.pin(&[("comp", far)]).unwrap();
    h.enter("Width", "900mm");
    assert!((h.width(0) - 0.9).abs() < 1e-9, "its own type has none pinned");
    h.enter("Width", "=700mm");
    let formula = |h: &Hand| h.ed.model.family(fid).unwrap().param("Width").unwrap().formula.is_some();
    assert!(!formula(&h), "asked first");
    h.click("Change them too");
    assert!(formula(&h));
    assert!(h.ed.model.is_pinned("comp", far).unwrap());
}

/// With several selected the panel itself shows the parameters, unless the types differ.
#[test]
fn the_properties_panel_shows_the_parameters_of_several() {
    let h = Hand::new();
    let (ids, ctx, mut th) = (h.ids, h.ctx, h.th);
    let mut app = crate::shell::EditorApp::new(h.ed, None, "t".into());
    app.sh.cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    app.ed.reload().unwrap();
    let mut shown = |app: &mut crate::shell::EditorApp| {
        let mut p = Probe::default();
        for _ in 0..4 {
            p = pass_on(&ctx, &mut th, egui::Id::new("fam_params_app"), (1600.0, 4000.0), vec![], &mut |c: &egui::Context| app.ui(c, None));
        }
        p.text.iter().any(|t| t == "Only these 2")
    };
    app.ed.selection = vec![Sel::Comp(ids[0]), Sel::Comp(ids[1])];
    assert!(shown(&mut app));
    let fid = family_of(&app.ed.model, ids[1]).unwrap();
    let other = app.ed.model.add_comp_type(fid, "900 x 20", &[("Width".into(), Value::Num(0.9))]).unwrap();
    app.ed.model.swap_comp_to_type(ids[1], other).unwrap();
    app.ed.reload().unwrap();
    app.ed.revision += 1;
    assert!(!shown(&mut app), "two types have no common type value");
}

#[test]
fn plus_over_differing_values_is_refused_without_an_untrue_range() {
    // a blend refuses a top at or below its bottom: Lift stays under 3000 mm
    let (plate, post) = ("extrude Plate rect(Left, 0, Right, Depth) z(Lift, Lift + 20mm)", "blend Post rect(Left, 0, Right, Depth) rect(Left, 0, Right, Depth) z(Lift, 3000mm)");
    assert!(OWN.contains(plate));
    let mut h = Hand::of(&OWN.replace(plate, post));
    h.enter("Lift", "2950mm");
    h.ed.selection = h.ids[..2].iter().map(|i| Sel::Comp(*i)).collect();
    h.enter("Lift", "+100");
    let (said, _) = h.seen("Lift: ").expect("the reason");
    assert!(!said.contains("At most") && !said.contains("At least"), "each has its own limit: {said}");
    // alone it is a sum like any other, and its limit is true
    h.ed.selection.truncate(1);
    h.enter("Lift", "+120");
    let (said, _) = h.seen("Lift: ").expect("the reason");
    let most: String = said.rsplit(" · ").next().unwrap().chars().filter(char::is_ascii_digit).collect();
    assert!(["2998", "2999"].contains(&most.as_str()), "{said}");
    let v = read(&h.ed.model, h.ids[0]).unwrap();
    let ask = |m: &mut Model, text: &str| allowed(m, &v, None, &[(h.ids[0], text.to_string())], "Lift", text, false);
    assert!(ask(&mut h.ed.model, "3100mm").is_some());
    for formula in ["= 3100mm", " = 2950mm + 0.1m"] {
        assert_eq!(ask(&mut h.ed.model, formula), None, "{formula}: a formula has no range");
    }
}

const DOOR: &str = "ddcf 4\nfamily Leaf\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\n\
    param Sill length type 0mm\nparam Tag text instance \"A\"\n\
    extrude Leaf rect(-Width / 2, -20mm, Width / 2, 20mm) z(10mm, Height)\n\
    extrude Cut void rect(-Width / 2, -200mm, Width / 2, 200mm) z(0, Height)\ntype \"900 x 2100\" Width=900mm\n";

#[test]
fn a_door_has_a_type_group_and_a_group_of_its_own_and_each_size_once() {
    let mut h = Hand::new();
    let level = h.ed.level;
    let wall_type = h.ed.current_type().unwrap().id;
    let wall = ddc_model::WallSpec { a: (0.0, 9.0), b: (9.0, 9.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let m = &mut h.ed.model;
    let wall = m.add_wall(&wall).unwrap();
    let fid = m.load_family(DOOR).unwrap();
    let t = m.comp_type_id(fid, "900 x 2100").unwrap().unwrap();
    let doors: Vec<i64> = [1.0, 5.0]
        .iter()
        .map(|&along| {
            let o = ddc_model::OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
            let o = m.add_opening(wall, &o).unwrap();
            m.set_opening_component_type(o, t).unwrap();
            o
        })
        .collect();
    h.ids = doors.iter().map(|o| m.opening_component(*o).unwrap().unwrap()).collect();
    h.ed.reload().unwrap();
    h.ed.selection = vec![Sel::Opening(doors[0])];
    let wide = |h: &Hand| -> Vec<i64> {
        let of = |o: &i64| h.ed.model.sql().query_row("SELECT width FROM opening WHERE id=?1", [o], |r| r.get::<_, f64>(0)).unwrap();
        doors.iter().map(|o| (of(o) * 1000.0).round() as i64).collect()
    };
    let rows = |h: &mut Hand| -> Vec<(String, f32)> {
        (0..4).for_each(|_| _ = h.frame(vec![]));
        let mut all: Vec<_> = h.frame(vec![]).spans.into_iter().map(|(t, r)| (t, r.top())).collect();
        // the table of all types repeats the names
        let end = all.iter().find(|s| s.0 == "TYPES").map_or(f32::MAX, |s| s.1);
        all.retain(|s| s.1 < end);
        all
    };
    let seen = rows(&mut h);
    let at = |name: &str| -> f32 {
        let all: Vec<f32> = seen.iter().filter(|s| s.0 == name).map(|s| s.1).collect();
        assert_eq!(all.len(), 1, "{name} once: {seen:?}");
        all[0]
    };
    let mine = at("This element");
    for of_type in ["All 2 of this type", "Width", "Height", "Sill"] {
        assert!(at(of_type) < mine, "{of_type}");
    }
    assert!(at("Tag") > mine);
    // the opening follows the parameter, for all of the type and for one alone
    h.enter("Width", "1000mm");
    assert_eq!(wide(&h), [1000, 1000]);
    h.click("Only this one");
    h.enter("Width", "800mm");
    assert_eq!(wide(&h), [800, 1000]);
    h.ed.undo();
    h.ed.undo();
    assert_eq!(wide(&h), [900, 900]);
    // an opening of another size than its type says so with fields of its own
    h.ed.model.sql().execute("UPDATE opening SET width=0.7 WHERE id=?1", [doors[0]]).unwrap();
    h.ed.reload().unwrap();
    h.ed.revision += 1;
    assert_eq!(rows(&mut h).iter().filter(|s| s.0 == "Width").count(), 2);
}

#[test]
fn only_a_pinned_door_is_asked_about_and_stays_pinned() {
    const DOOR: &str = "ddcf 4\nfamily Leaf\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\n\
        extrude Leaf rect(-Width / 2, -20mm, Width / 2, 20mm) z(10mm, Height)\n\
        extrude Cut void rect(-Width / 2, -200mm, Width / 2, 200mm) z(0, Height)\ntype \"900 x 2100\" Width=900mm\n";
    let mut h = Hand::new();
    let level = h.ed.level;
    let wall_type = h.ed.current_type().unwrap().id;
    let wall = ddc_model::WallSpec { a: (0.0, 9.0), b: (9.0, 9.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let m = &mut h.ed.model;
    let wall = m.add_wall(&wall).unwrap();
    let fid = m.load_family(DOOR).unwrap();
    let t = m.comp_type_id(fid, "900 x 2100").unwrap().unwrap();
    let doors: Vec<i64> = [1.0, 5.0]
        .iter()
        .map(|&along| {
            let o = ddc_model::OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
            let o = m.add_opening(wall, &o).unwrap();
            m.set_opening_component_type(o, t).unwrap();
            o
        })
        .collect();
    h.ids = doors.iter().map(|o| m.opening_component(*o).unwrap().unwrap()).collect();
    m.pin(&[("opening", doors[0])]).unwrap();
    h.ed.reload().unwrap();
    h.ed.selection = vec![Sel::Opening(doors[0])];
    h.click("Only this one");
    h.enter("Width", "1000mm");
    assert!((h.width(0) - 0.9).abs() < 1e-9, "asked first");
    let p = h.frame(vec![]);
    let offered = |label: &str| p.controls.iter().any(|c| c.label == label);
    assert!(offered("Change them too") && offered("Cancel") && !offered("Without pinned"), "{:?}", p.text);
    h.click("Change them too");
    assert!((h.width(0) - 1.0).abs() < 1e-9 && (h.width(1) - 0.9).abs() < 1e-9);
    assert!(h.ed.model.is_pinned("opening", doors[0]).unwrap());
    h.ed.undo();
    assert!((h.width(0) - 0.9).abs() < 1e-9 && h.ed.model.is_pinned("opening", doors[0]).unwrap(), "one step");
}
