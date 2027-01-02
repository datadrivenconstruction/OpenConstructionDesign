// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own area schemes in the editor: the scheme the current level's plan shows and its areas there.
use super::{Editor, OpFn};
use ddc_model::{Error, Model, SchemeArea};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub scheme: String,
    pub areas: Vec<SchemeArea>,
    /// Courtyards and voids of the storey, in no area.
    pub not_counted: Vec<ddc_model::NotCounted>,
}

pub(super) fn load(m: &Model, level: i64) -> Option<Shown> {
    let scheme = m.shown_area_scheme(level).ok().flatten()?;
    let areas = m.scheme_areas(&scheme, level).unwrap_or_default();
    let not_counted = super::area_plan::not_counted(m, level);
    Some(Shown { scheme, areas, not_counted })
}

impl Editor {
    /// Shows the current level's plan with an own area scheme, the first of the project or a new
    /// one, or as a floor plan again; one undo step.
    pub fn toggle_area_scheme(&mut self) -> Result<(), Error> {
        if self.area_scheme.is_some() {
            return self.show_floor_plan();
        }
        match self.model.area_schemes()?.first().cloned() {
            Some(s) => self.show_area_scheme(&s),
            None => self.new_area_scheme(),
        }
    }

    /// The current level's plan without an area plan or scheme.
    pub fn show_floor_plan(&mut self) -> Result<(), Error> {
        let level = self.level;
        self.run_op(OpFn(Arc::new(move |m| m.set_area_plan(level, false))))
    }

    pub fn show_area_scheme(&mut self, scheme: &str) -> Result<(), Error> {
        let (level, scheme) = (self.level, scheme.to_string());
        self.scheme_area = None;
        self.run_op(OpFn(Arc::new(move |m| m.show_area_scheme(level, &scheme))))
    }

    /// A new empty scheme with a free name, shown on the current plan; one undo step.
    pub fn new_area_scheme(&mut self) -> Result<(), Error> {
        let (level, title) = (self.level, crate::tr("area_scheme.title", &[]));
        self.scheme_area = None;
        self.run_op(OpFn(Arc::new(move |m: &mut Model| {
            let used = m.area_schemes()?.len();
            let mut name = title.clone();
            for n in 1..=used + 1 {
                name = format!("{title} {n}");
                if m.area_scheme_like(&name)?.is_none() {
                    break;
                }
            }
            let name = m.add_area_scheme(&name)?;
            m.show_area_scheme(level, &name)
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_makes_shows_and_hides_a_scheme_one_undo_step_each() {
        let (mut ed, _) = crate::editor::area_plan::tests::boxed();
        let undo0 = ed.undo_depth();
        ed.toggle_area_scheme().unwrap();
        assert_eq!(ed.undo_depth(), undo0 + 1, "made and shown in one step");
        let s = ed.area_scheme.clone().unwrap().scheme;
        assert!(ed.area_plan.is_none(), "an own scheme is no DIN 277 plan");
        ed.toggle_area_scheme().unwrap();
        assert!(ed.area_scheme.is_none());
        ed.toggle_area_scheme().unwrap();
        assert_eq!(ed.area_scheme.clone().unwrap().scheme, s, "the same scheme, not another new one");
        ed.new_area_scheme().unwrap();
        assert_eq!(ed.model.area_schemes().unwrap().len(), 2);
        ed.toggle_area_plan().unwrap();
        assert!(ed.area_plan.is_some() && ed.area_scheme.is_none());
        for _ in 0..5 {
            ed.undo();
        }
        assert_eq!(ed.undo_depth(), undo0);
        assert!(ed.model.area_schemes().unwrap().is_empty());
    }
}
