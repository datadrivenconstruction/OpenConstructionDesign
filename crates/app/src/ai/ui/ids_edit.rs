// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Making and changing IDS specifications on the Checks tab: a working copy of the project's
//! IDS (or a new one), a list of its specifications with their cardinality, a form that adds one
//! (an entity and one requirement), and Apply (keep with the project and check) or Save as `.ids`.

use crate::off_why::Why as _;
use super::kit::{self, space, Button};
use super::{Action, ids::Do};
use ddc_io::ids::{Card, Facet, Ids, Spec, Val};
use ddc_ui::{Catalog, Theme};
use egui::Ui;

/// What the new specification requires of its elements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Req {
    #[default]
    Property,
    Attribute,
    Classification,
    Material,
    PartOf,
    Nothing,
}

impl Req {
    pub const ALL: [Req; 6] = [Req::Property, Req::Attribute, Req::Classification, Req::Material, Req::PartOf, Req::Nothing];

    pub fn key(self) -> &'static str {
        match self {
            Req::Property => "ids.edit.req_property",
            Req::Attribute => "ids.edit.req_attribute",
            Req::Classification => "ids.edit.req_classification",
            Req::Material => "ids.edit.req_material",
            Req::PartOf => "ids.edit.req_partof",
            Req::Nothing => "ids.edit.req_nothing",
        }
    }

    /// Labels of the three fields `a`, `b`, `c` for this requirement; empty: not used.
    fn fields(self) -> [&'static str; 3] {
        match self {
            Req::Property => ["ids.edit.f_set", "ids.edit.f_name", "ids.edit.f_value"],
            Req::Attribute => ["", "ids.edit.f_name", "ids.edit.f_value"],
            Req::Classification => ["ids.edit.f_system", "", "ids.edit.f_value"],
            Req::Material => ["", "", "ids.edit.f_value"],
            Req::PartOf => ["ids.edit.f_relation", "ids.edit.f_class", ""],
            Req::Nothing => ["", "", ""],
        }
    }
}

const CARDS: [(Card, &str); 3] = [
    (Card::Required, "ids.edit.card_required"),
    (Card::Optional, "ids.edit.card_optional"),
    (Card::Prohibited, "ids.edit.card_prohibited"),
];

#[derive(Default)]
pub struct EditState {
    /// The working copy; `None` until New or Edit.
    pub ids: Option<Ids>,
    name: String,
    entity: String,
    req: Req,
    a: String,
    b: String,
    c: String,
    /// Why the last Add was refused (a text key).
    pub refused: Option<&'static str>,
    /// Why the last Apply was refused.
    pub failed: Option<String>,
    /// Pictures only: the editor is held open.
    pub shown: bool,
}

fn simple(s: &str) -> Val {
    Val::Simple(s.trim().to_string())
}

fn some(s: &str) -> Option<Val> {
    let t = s.trim();
    (!t.is_empty()).then(|| simple(t))
}

/// A specification of the form: the entity it applies to and one requirement. `Err` is the key
/// of the text that says what is missing.
pub fn build(name: &str, entity: &str, req: Req, f: [&str; 3]) -> Result<Spec, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("ids.edit.bad_name");
    }
    let class = entity.trim().to_ascii_uppercase();
    if !class.starts_with("IFC") || class.len() < 5 || class.contains(char::is_whitespace) {
        return Err("ids.edit.bad_entity");
    }
    let [a, b, c] = f;
    let facet = match req {
        Req::Property => {
            if a.trim().is_empty() || b.trim().is_empty() {
                return Err("ids.edit.bad_field");
            }
            Some(Facet::Property { set: simple(a), name: simple(b), value: some(c), data_type: None })
        }
        Req::Attribute => {
            if b.trim().is_empty() {
                return Err("ids.edit.bad_field");
            }
            Some(Facet::Attribute { name: simple(b), value: some(c) })
        }
        Req::Classification => Some(Facet::Classification { system: some(a), value: some(c) }),
        Req::Material => Some(Facet::Material { value: some(c) }),
        Req::PartOf => {
            if b.trim().is_empty() {
                return Err("ids.edit.bad_field");
            }
            let rel = a.trim().to_ascii_uppercase();
            Some(Facet::PartOf {
                entity: simple(&b.trim().to_ascii_uppercase()),
                predefined: None,
                relation: (!rel.is_empty()).then_some(rel),
            })
        }
        Req::Nothing => None,
    };
    Ok(Spec {
        name: name.to_string(),
        description: String::new(),
        instructions: String::new(),
        ifc_version: "IFC2X3 IFC4 IFC4X3_ADD2".to_string(),
        card: Card::Required,
        applicability: vec![Facet::Entity { name: Val::Simple(class), predefined: None }],
        requirements: facet.into_iter().map(|f| (f, Card::Required)).collect(),
        unknown: vec![],
    })
}

impl EditState {
    /// Adds the form's specification to the working copy.
    pub fn add(&mut self) {
        let Some(ids) = self.ids.as_mut() else { return };
        match build(&self.name, &self.entity, self.req, [&self.a, &self.b, &self.c]) {
            Ok(s) => {
                ids.specs.push(s);
                self.name.clear();
                self.refused = None;
            }
            Err(k) => self.refused = Some(k),
        }
    }

    /// Pictures only: the editor open, one specification added by the form, the next half typed.
    pub fn demo(&mut self) {
        self.shown = true;
        self.name = "Doors state a fire rating".into();
        self.entity = "IFCDOOR".into();
        self.req = Req::Property;
        (self.a, self.b, self.c) = ("Pset_DoorCommon".into(), "FireRating".into(), "EI30".into());
        self.add();
        self.name = "Slabs state a fire rating".into();
        self.entity = "IFCSLAB".into();
        (self.a, self.b, self.c) = ("Pset_SlabCommon".into(), "FireRating".into(), String::new());
    }
}

fn field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) {
    ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width)).on_hover_text(hint);
}

pub fn section(ui: &mut Ui, st: &mut EditState, source: Option<&str>, (th, cat): (&Theme, &Catalog), acts: &mut Vec<Action>) {
    let head = ddc_ui::widgets::Collapsing::new(cat.t("ids.edit.title")).id_salt("ids_edit");
    let head = if st.shown { head.open(Some(true)) } else { head };
    head.show(ui, |ui| {
        ui.horizontal(|ui| {
            if Button::secondary(&cat.t("ids.edit.new")).small().tooltip(&cat.t("ids.edit.new_tip"), "").show(ui, th).clicked() {
                acts.push(Action::Ids(Do::EditNew));
            }
            let tip = if source.is_some() { cat.t("ids.edit.load_tip") } else { cat.t("ids.edit.load_off") };
            if Button::secondary(&cat.t("ids.edit.load")).small().enabled(source.is_some()).tooltip(&tip, "").show(ui, th).why_text(&tip).clicked() {
                acts.push(Action::Ids(Do::EditLoad));
            }
        });
        let Some(ids) = st.ids.as_mut() else {
            kit::caption(ui, th, &cat.t("ids.edit.none"));
            return;
        };
        field(ui, &mut ids.title, &cat.t("ids.edit.ids_title"), 220.0);
        let mut remove = None;
        for (i, s) in ids.specs.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let mut k = CARDS.iter().position(|c| c.0 == s.card).unwrap_or(0);
                let names: Vec<String> = CARDS.iter().map(|c| cat.t(c.1)).collect();
                let items: Vec<&str> = names.iter().map(String::as_str).collect();
                ddc_ui::widgets::field::in_row_named(&cat.t("fe.col.kind"), || kit::dropdown(ui, th, &format!("ids_edit_card.{i}"), &mut k, &items, 110.0));
                s.card = CARDS[k].0;
                if Button::quiet(&cat.t("ids.edit.remove")).small().tooltip(&cat.t("ids.edit.remove_tip"), "").show(ui, th).clicked() {
                    remove = Some(i);
                }
                let what = s.applicability.iter().map(Facet::text).collect::<Vec<_>>().join(", ");
                ui.label(format!("{} \u{2014} {}", s.name, what));
            });
        }
        if let Some(i) = remove {
            ids.specs.remove(i);
        }
        ui.add_space(space::XS);
        kit::caption(ui, th, &cat.t("ids.edit.add_title"));
        ui.horizontal_wrapped(|ui| {
            field(ui, &mut st.name, &cat.t("ids.edit.spec_name"), 150.0);
            field(ui, &mut st.entity, &cat.t("ids.edit.entity"), 130.0);
            let mut r = Req::ALL.iter().position(|x| *x == st.req).unwrap_or(0);
            let names: Vec<String> = Req::ALL.iter().map(|x| cat.t(x.key())).collect();
            let items: Vec<&str> = names.iter().map(String::as_str).collect();
            ddc_ui::widgets::field::in_row_named(&cat.t("gap_rule.rule"), || kit::dropdown(ui, th, "ids_edit_req", &mut r, &items, 150.0));
            st.req = Req::ALL[r];
        });
        ui.horizontal_wrapped(|ui| {
            let labels = st.req.fields();
            for (text, key) in [(&mut st.a, labels[0]), (&mut st.b, labels[1]), (&mut st.c, labels[2])] {
                if !key.is_empty() {
                    field(ui, text, &cat.t(key), 130.0);
                }
            }
        });
        if let Some(k) = st.refused {
            kit::error_note(ui, th, &cat.t(k));
        }
        if let Some(e) = &st.failed {
            kit::error_note(ui, th, &cat.tf("ids.edit.failed", &[("why", e)]));
        }
        let can = !ids.specs.is_empty();
        ui.horizontal(|ui| {
            if Button::secondary(&cat.t("ids.edit.add")).small().tooltip(&cat.t("ids.edit.add_tip"), "").show(ui, th).clicked() {
                acts.push(Action::Ids(Do::EditAdd));
            }
            let off = cat.t("ids.edit.empty_off");
            let apply_tip = if can { cat.t("ids.edit.apply_tip") } else { off.clone() };
            if Button::primary(&cat.t("ids.edit.apply")).small().enabled(can).tooltip(&apply_tip, "").show(ui, th).why_text(&apply_tip).clicked() {
                acts.push(Action::Ids(Do::EditApply));
            }
            let save_tip = if can { cat.t("ids.edit.save_tip") } else { off };
            if Button::secondary(&cat.t("ids.edit.save")).small().enabled(can).tooltip(&save_tip, "").show(ui, th).why_text(&save_tip).clicked() {
                acts.push(Action::Ids(Do::EditSave));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_makes_a_specification_that_checks_one_requirement() {
        let s = build("Walls rated", "ifcwall", Req::Property, ["Pset_WallCommon", "FireRating", "EI30"]).expect("builds");
        assert_eq!(s.card, Card::Required);
        assert!(matches!(&s.applicability[0], Facet::Entity { name: Val::Simple(n), .. } if n == "IFCWALL"));
        assert!(matches!(&s.requirements[0].0, Facet::Property { value: Some(Val::Simple(v)), .. } if v == "EI30"));
        let xml = ddc_io::ids::to_xml(&Ids { title: "t".into(), specs: vec![s] });
        assert_eq!(ddc_io::ids::parse(&xml).expect("reads").specs.len(), 1);
    }

    #[test]
    fn the_form_names_what_is_missing() {
        assert_eq!(build(" ", "IFCWALL", Req::Material, ["", "", ""]).err(), Some("ids.edit.bad_name"));
        assert_eq!(build("n", "wall", Req::Material, ["", "", ""]).err(), Some("ids.edit.bad_entity"));
        assert_eq!(build("n", "IFCWALL", Req::Property, ["", "x", ""]).err(), Some("ids.edit.bad_field"));
        assert!(build("n", "IFCWALL", Req::Nothing, ["", "", ""]).expect("builds").requirements.is_empty());
    }
}
