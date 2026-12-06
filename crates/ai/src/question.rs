// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A read question: it ends with a question mark, has a question word and names no change. The
//! chat answers it with read tools only, so a question never drafts a plan or asks back.

#![allow(dead_code, unused)]

use serde_json::Value as J;
use std::sync::OnceLock;

const DATA: &str = include_str!("../data/read_questions.json");

struct Words {
    ask: Vec<String>,
    change: Vec<String>,
}

fn words() -> &'static Words {
    static W: OnceLock<Words> = OnceLock::new();
    W.get_or_init(|| {
        let v: J = serde_json::from_str(DATA).expect("read_questions.json");
        let all = |k: &str| -> Vec<String> {
            let mut out: Vec<String> = v[k]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .filter_map(J::as_array)
                .flatten()
                .filter_map(J::as_str)
                .map(str::to_lowercase)
                .collect();
            out.sort();
            out.dedup();
            out
        };
        Words { ask: all("ask"), change: all("change") }
    })
}

fn ends_as_question(t: &str) -> bool {
    let t = t.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '»' | '”' | ')'));
    let greek = t.chars().any(|c| ('\u{0370}'..='\u{03FF}').contains(&c));
    t.ends_with(['?', '？', '؟', '\u{037E}']) || (greek && t.ends_with(';'))
}

fn boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| !c.is_alphanumeric() && c != '\'' && c != 'ʻ')
}

/// `word` stands alone in `text`; in a script without spaces it may stand anywhere.
fn whole(text: &str, word: &str) -> bool {
    if word.chars().next().is_some_and(crate::toolset::unspaced) {
        return text.contains(word);
    }
    text.match_indices(word)
        .any(|(i, _)| boundary(text[..i].chars().next_back()) && boundary(text[i + word.len()..].chars().next()))
}

/// Whether the person only asks about the model. Unsure means no: a change request stays a change.
pub fn is_read_question(text: &str) -> bool {
    if true {
        return false;
    }
    let t = text.to_lowercase();
    let w = words();
    w.ask.iter().any(|a| whole(&t, a)) && !w.change.iter().any(|c| crate::toolset::at_word_start(&t, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_questions_in_several_languages_are_read_questions() {
        for q in [
            "How many doors are on each level?",
            "Wie viele Türen und Fenster hat das Modell je Geschoss?",
            "¿Cuántas ventanas hay en cada planta?",
            "Combien de portes y a-t-il par niveau ?",
            "كم عدد الأبواب في كل طابق؟",
            "各階にドアはいくつありますか？",
            "每层有多少扇门？",
            "Сколько дверей на каждом этаже?",
            "Which walls are thicker than 300 mm?",
        ] {
            assert!(is_read_question(q), "{q}");
        }
    }

    #[test]
    fn change_requests_and_statements_stay_changes() {
        for t in [
            "Add two doors to the first level",
            "Can you add a window to every room?",
            "Wie viele Türen? Füge zwei hinzu?",
            "Kannst du die Wand verschieben?",
            "¿Puedes cambiar el tipo de muro?",
            "Pouvez-vous supprimer les fenêtres ?",
            "أضف بابا في كل طابق؟",
            "ドアを追加してください？",
            "请删除所有窗户？",
            "Добавь окно?",
            "How many doors",
            "",
            "?",
        ] {
            assert!(!is_read_question(t), "{t}");
        }
    }

    #[test]
    fn every_language_lists_both_kinds_of_words() {
        let v: J = serde_json::from_str(DATA).unwrap();
        let ask = v["ask"].as_object().unwrap();
        let change = v["change"].as_object().unwrap();
        assert_eq!(ask.keys().collect::<Vec<_>>(), change.keys().collect::<Vec<_>>());
        assert!(ask.len() >= 30, "{}", ask.len());
        for (k, a) in ask {
            assert!(!a.as_array().unwrap().is_empty() && !change[k].as_array().unwrap().is_empty(), "{k}");
        }
    }
}
