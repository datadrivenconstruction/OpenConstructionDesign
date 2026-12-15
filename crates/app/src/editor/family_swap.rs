// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Replace the family of a component or of a door/window fill by family name: a library family
//! is loaded in the same undo step.

use std::sync::Arc;

use ddc_model::{Error, Model};

use super::{Editor, OpFn};

/// The component of `table:id`: a component itself, or the fill of a door or window.
pub fn comp_of(m: &Model, table: &str, id: i64) -> Option<i64> {
    match table {
        "comp" => Some(id),
        "opening" => m.opening_component(id).ok().flatten(),
        _ => None,
    }
}

impl Editor {
    /// Puts `table:id` on family `family` (loaded, or from the library): host and place stay,
    /// the type follows by name or size. One undo step.
    pub fn swap_family(&mut self, table: &str, id: i64, family: &str) -> Result<(), String> {
        let comp = comp_of(&self.model, table, id).ok_or_else(|| crate::tr("fam_swap.none", &[]))?;
        let name = family.to_string();
        self.run_op(OpFn(Arc::new(move |m: &mut Model| {
            let fam = match m.family_id(&name)? {
                Some(f) => f,
                None => m.load_library_family(&name)?,
            };
            match m.swap_family(&[comp], fam)? {
                0 => Err(Error::Invalid(format!("already of family {name}"))),
                _ => Ok(()),
            }
        })))
        .map_err(|e| e.to_string())
    }

    /// Nest `nest` of `table:id` shows `to` (`Family` or `Family:Type`) on this element only;
    /// `None` takes the swap back. The type stays. One undo step.
    pub fn swap_nested(&mut self, table: &str, id: i64, nest: &str, to: Option<&str>) -> Result<(), String> {
        let comp = comp_of(&self.model, table, id).ok_or_else(|| crate::tr("fam_swap.none", &[]))?;
        let (nest, to) = (nest.to_string(), to.map(str::to_string));
        self.run_op(OpFn(Arc::new(move |m: &mut Model| m.swap_nested(comp, &nest, to.as_deref()))))
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_becomes_a_library_chair_in_one_undo_step() {
        let mut e = Editor::new_in_memory().unwrap();
        let table = e.model.load_library_family("Table").unwrap();
        let tt = e.model.comp_types(table).unwrap()[0].0;
        let c = e.model.add_component(&ddc_model::CompSpec::at(e.level, tt, 1.0, 2.0)).unwrap();
        e.reload().unwrap();
        assert_eq!(e.model.family_id("Chair").unwrap(), None, "not loaded yet");
        e.swap_family("comp", c, "Chair").unwrap();
        let chair = e.model.family_id("Chair").unwrap().expect("loaded on the way");
        let fam = |e: &Editor| e.model.comp_types(chair).unwrap().iter().any(|t| t.0 == e.model.component(c).unwrap().ctype);
        assert!(fam(&e));
        assert_eq!((e.model.component(c).unwrap().at.0, e.model.component(c).unwrap().at.1), (1.0, 2.0));
        e.undo();
        assert_eq!(e.model.family_id("Chair").unwrap(), None, "the load is undone with the swap");
        assert!(e.model.comp_types(table).unwrap().iter().any(|t| t.0 == e.model.component(c).unwrap().ctype));
        e.redo();
        let chair = e.model.family_id("Chair").unwrap().expect("redo loads it again");
        assert!(e.model.comp_types(chair).unwrap().iter().any(|t| t.0 == e.model.component(c).unwrap().ctype));
        assert!(e.swap_family("wall", 1, "Chair").is_err());
    }

    #[test]
    fn a_nested_part_swaps_on_one_instance_in_one_undo_step() {
        let mut e = Editor::new_in_memory().unwrap();
        let fid = e.model.load_family("family Tbl\ncategory furniture\nnest L1 Leg type(A) at(0, 0, 0)\nbegin\nfamily Leg\ncategory furniture\nparam S length type 50mm\nextrude P rect(0, 0, S, S) z(0, S)\ntype \"A\" S=40mm\ntype \"B\" S=60mm\nend\ntype \"T\"\n").unwrap();
        let t = e.model.comp_types(fid).unwrap()[0].0;
        let c = e.model.add_component(&ddc_model::CompSpec::at(e.level, t, 0.0, 0.0)).unwrap();
        e.reload().unwrap();
        e.swap_nested("comp", c, "L1", Some("Leg:B")).unwrap();
        assert_eq!(e.model.nest_parts(c).unwrap()[0].target, "Leg:B");
        assert_eq!(e.model.component(c).unwrap().ctype, t);
        e.undo();
        assert_eq!(e.model.nest_parts(c).unwrap()[0].target, "Leg:A");
        e.redo();
        assert!(e.model.nest_parts(c).unwrap()[0].swapped);
    }
}
