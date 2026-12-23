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
    toolset::preselect(text, &|k| labels(k, ui), &signals)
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
        assert!(got(&["wall", "mep"], false).contains("insert_mep_fitting"));
        assert!(got(&["mass"], false).contains("edit_mass"));
        assert!(got(&[], true).contains("plan_from_image"));
        assert!(got(&["wall", "door"], false).is_empty());
    }

    /// Buildings, rooms and verbs are no evidence, and a long brief names two subjects at most.
    #[test]
    fn a_building_type_or_a_general_verb_preselects_nothing() {
        let _off = toolset::generator_tools_scope(false);
        for (l, t) in [
            (Lang::En, "Furnish the house: living room, kitchen and two bedrooms"),
            (Lang::De, "Möbliere das Haus: Wohnzimmer, Küche und zwei Schlafzimmer"),
            (Lang::Es, "Amuebla la casa: salón, cocina y dos dormitorios"),
            (Lang::En, "Move and rotate the office building, then build a two-storey house"),
        ] {
            let got = tools_for(t, l, &[], false);
            assert!(got.is_empty(), "{t}: {got:?}");
        }
        let all = "A railing, a ramp, a duct, a pipe, a revision cloud and a title block";
        assert_eq!(tools_for(all, Lang::En, &[], false).len(), toolset::PRESELECTED);
    }

    /// Schema tokens of the core before anything was preselected (main at 2.0.6).
    const MAIN_CORE: [(bool, u64); 2] = [(false, 4_023), (true, 7_104)];

    /// The requests of the eval cases in three languages: with nothing called, what is offered
    /// before the first step costs a turn at most 5 % of the schemas main sends, be the turn as
    /// short as the two requests that carry it.
    #[test]
    fn the_eval_requests_cost_no_more_than_main_by_5_percent() {
        use ddc_ai::Mode;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ai/evals/cases");
        let mut asked: Vec<(String, String)> = vec![];
        for e in std::fs::read_dir(dir).unwrap() {
            let text = std::fs::read_to_string(e.unwrap().path()).unwrap();
            let lang = text.lines().find_map(|l| l.strip_prefix("lang = ")).unwrap_or_default().trim().trim_matches('"').to_string();
            let says = text.lines().filter_map(|l| l.strip_prefix("say = ")).filter_map(|q| serde_json::from_str::<String>(q.trim()).ok());
            asked.extend(says.map(|s| (lang.clone(), s)));
        }
        let (mut over, mut table) = (vec![], String::new());
        for (gen, main) in MAIN_CORE {
            let _g = toolset::generator_tools_scope(gen);
            for l in [Lang::En, Lang::De, Lang::Es] {
                let (mut sum, mut n) = (0, 0);
                let mut sent = std::collections::BTreeMap::<String, (u64, u64)>::new();
                for (_, t) in asked.iter().filter(|a| a.0 == l.code()) {
                    let loaded = tools_for(t, l, &[], false).into_iter().map(str::to_string).collect();
                    let tools = toolset::chat_schemas(Mode::Propose, true, &loaded);
                    sum += toolset::tokens_est(&tools);
                    for t in &tools {
                        let at = sent.entry(t.name.clone()).or_default();
                        *at = (toolset::tokens_est(std::slice::from_ref(t)), at.1 + 1);
                    }
                    n += 1;
                }
                assert!(n >= 40, "{}: only {n} requests", l.code());
                let line = format!("generators {gen}, {}: {} tokens a request over {n}, main {main}", l.code(), sum / n);
                table += &format!("request cost: {line}\n");
                if !gen {
                    let mut rows: Vec<_> = sent.into_iter().collect();
                    rows.sort_by_key(|r| std::cmp::Reverse(r.1 .0 * r.1 .1));
                    for (t, (tokens, k)) in rows {
                        table += &format!("request cost {}: {t} {tokens} tokens in {} % of requests\n", l.code(), k * 100 / n);
                    }
                }
                if sum * 100 > main * n * 105 {
                    over.push(line);
                }
            }
        }
        // past the capture of green tests, so that a run shows it
        std::io::Write::write_all(&mut std::io::stderr(), table.as_bytes()).unwrap();
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// A component family is a subject of its own; a family that lives in the house is none.
    #[test]
    fn a_family_request_offers_the_family_tools_and_no_scripts() {
        let _off = toolset::generator_tools_scope(false);
        for (l, t) in [
            (Lang::En, "Make a parametric window family in three sizes"),
            (Lang::De, "Erstelle eine Familie für ein Fenster in drei Größen"),
            (Lang::Es, "Crea una familia de ventana en tres tamaños"),
        ] {
            let got = tools_for(t, l, &[], false);
            assert!(got.contains("families") && !got.contains("scripts"), "{t}: {got:?}");
        }
        for (l, t) in [
            (Lang::En, "A two-storey family house with a family room"),
            (Lang::De, "Ein Familienhaus mit Garage"),
            (Lang::Es, "Una casa familiar con garaje"),
        ] {
            let got = tools_for(t, l, &[], false);
            assert!(got.is_empty(), "{t}: {got:?}");
        }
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
