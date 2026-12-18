// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The tool groups a turn starts with beside the core: what the request names in the words of
//! the interface, in any of its languages, and what the selection and the attached files ask
//! for. They save the step in which the model would load them.

use crate::editor::Sel;
use ddc_ai::toolset;
use ddc_ui::Lang;
use std::collections::BTreeSet;

/// More selected elements than this say nothing more about the request.
const SELECTION_MAX: usize = ddc_ai::limits::HINT_SELECTION.us();

/// The texts of a label key in the languages a person at this interface writes in.
fn labels(key: &str, ui: Lang) -> Vec<String> {
    let cat = crate::catalog();
    let mut out = vec![cat.t_in(ui, key)];
    let en = cat.t_in(Lang::En, key);
    if out[0] != en {
        out.push(en);
    }
    out
}

/// Category words of the selection that some tools are for.
pub fn selected(sel: &[Sel]) -> Vec<&'static str> {
    let cat = |s: &Sel| match s {
        Sel::Mep(_) => Some("mep"),
        Sel::Mass(_) => Some("mass"),
        Sel::Ext(..) => crate::elem::of_sel(*s).map(|f| f.table),
        _ => None,
    };
    sel.iter().take(SELECTION_MAX).filter_map(cat).collect()
}

/// What to load for a request: `cats` are the categories of the selected elements.
pub fn tools_for(text: &str, ui: Lang, cats: &[&str], drawing: bool) -> BTreeSet<&'static str> {
    let mut signals = cats.to_vec();
    if drawing {
        signals.push("file:drawing");
    }
    let mut out = toolset::intent_groups(text);
    out.extend(toolset::label_groups(text, &|k| labels(k, ui)));
    out.extend(toolset::context_tools(&signals));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every label key is a text of the catalog, and its text in every interface language brings
    /// its tools. All misses are listed at once.
    #[test]
    fn every_subject_label_loads_its_tools_in_every_interface_language() {
        let _off = toolset::generator_tools_scope(false);
        let cat = crate::catalog();
        let (mut lost, mut seen) = (Vec::new(), 0);
        for (key, brings) in toolset::label_keys() {
            assert!(cat.table(Lang::En).contains_key(key), "{key} is not in the catalog");
            for &l in Lang::ALL {
                let text = cat.t_in(l, key);
                seen += 1;
                let got = tools_for(&format!("12 {text} 34"), l, &[], false);
                if !brings.iter().all(|b| got.contains(b)) {
                    lost.push(format!("{} {key} {text:?}: {got:?}", l.code()));
                }
            }
        }
        // a label of one letter or syllable names nothing
        assert!(seen > 1500 && lost.len() * 100 <= seen, "{} of {seen}:\n{}", lost.len(), lost.join("\n"));
    }

    #[test]
    fn the_selection_and_a_drawing_bring_their_tools() {
        let _off = toolset::generator_tools_scope(false);
        let got = |cats: &[&str], file| tools_for("?", Lang::En, cats, file);
        assert_eq!(selected(&[Sel::Wall(1), Sel::Mep(2), Sel::Mass(3)]), ["mep", "mass"]);
        assert!(got(&["wall", "mep"], false).contains("mep"));
        assert!(got(&["mass"], false).contains("edit_mass"));
        assert!(got(&[], true).contains("plan_from_image"));
        assert!(got(&["wall", "door"], false).is_empty());
    }

    /// Words of a plain request bring nothing.
    #[test]
    fn an_everyday_request_stays_with_the_core() {
        let _off = toolset::generator_tools_scope(false);
        for t in ["How many doors are on each level?", "Make the north wall 300 mm thick", "Delete the selected window"] {
            let got = tools_for(t, Lang::En, &[], false);
            assert!(got.is_empty(), "{t}: {got:?}");
        }
    }
}
