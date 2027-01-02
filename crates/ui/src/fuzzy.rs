// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own fuzzy scorer for the command palette: prefix > word prefix > word-initial chain >
//! substring > subsequence; the query is also tried through the other keyboard layout.
use crate::commands::{cyr_to_latin, latin_to_cyr, old_names, Command, Registry};
use crate::i18n::{Catalog, Lang};

/// Palette ranking with usage and arguments (`frecency`).
pub use crate::frecency::search as ranked;

fn lower(s: &str) -> Vec<char> {
    s.chars().flat_map(char::to_lowercase).collect()
}

fn words(t: &[char]) -> Vec<&[char]> {
    t.split(|c| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

fn starts(h: &[char], n: &[char]) -> bool {
    h.len() >= n.len() && h[..n.len()] == *n
}

/// Query consumed as consecutive prefixes of successive words (Russian initials of "New plan").
fn chain(q: &[char], ws: &[&[char]]) -> bool {
    if q.is_empty() {
        return true;
    }
    for (j, w) in ws.iter().enumerate() {
        let max = w.len().min(q.len());
        for k in (1..=max).rev() {
            if w[..k] == q[..k] && chain(&q[k..], &ws[j + 1..]) {
                return true;
            }
        }
    }
    false
}

/// Score `query` against `text`; `None` = no match. Higher is better.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = lower(query)
        .into_iter()
        .filter(|c| !c.is_whitespace())
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let t = lower(text);
    let ws = words(&t);
    let len_pen = t.len() as i32;
    let qs = lower(query.trim());
    if starts(&t, &qs) {
        return Some(1000 - len_pen);
    }
    if ws.iter().any(|w| starts(w, &q)) {
        return Some(800 - len_pen);
    }
    if q.len() >= 2 && chain(&q, &ws) {
        return Some(650 - len_pen);
    }
    if let Some(pos) = t.windows(qs.len()).position(|w| w == qs.as_slice()) {
        return Some(500 - pos as i32 - len_pen);
    }
    // Subsequence with bonus for adjacent hits.
    let (mut i, mut s, mut last) = (0usize, 0i32, None::<usize>);
    for (j, c) in t.iter().enumerate() {
        if i < q.len() && *c == q[i] {
            s += if last == Some(j.wrapping_sub(1)) {
                8
            } else {
                2
            };
            last = Some(j);
            i += 1;
        }
    }
    (i == q.len() && q.len() >= 2).then(|| 100 + s - len_pen)
}

/// Query typed in the wrong layout; chars outside the tables (digits, space, punctuation) pass through.
pub fn other_layout(query: &str) -> Option<String> {
    let cyr = query.chars().any(|c| cyr_to_latin(c).is_some());
    let lat = query.chars().any(|c| latin_to_cyr(c).is_some());
    if !cyr && !lat {
        return None;
    }
    Some(
        query
            .chars()
            .map(|c| match c {
                '\u{401}' => '~',
                '~' if !cyr => '\u{401}',
                _ if cyr => cyr_to_latin(c).unwrap_or(c),
                _ => latin_to_cyr(c).unwrap_or(c),
            })
            .collect(),
    )
}

/// Best score of a query over several fields of one item, layout-swapped at a penalty.
pub fn best(query: &str, fields: &[&str]) -> Option<i32> {
    let direct = fields.iter().filter_map(|f| score(query, f)).max();
    let swapped = other_layout(query)
        .and_then(|q| fields.iter().filter_map(|f| score(&q, f)).max())
        .map(|s| s - 50);
    direct.max(swapped)
}

/// Base score of [`by_words`]: below a prefix or initials, above a substring.
const WORDS: i32 = 600;

/// How far a typed word is from a word of the text: 0 begins it, 40 is an inflected form of it.
fn near(q: &[char], w: &[char]) -> Option<i32> {
    if starts(w, q) {
        return Some(0);
    }
    (w.len() >= 4 && starts(q, w) && q.len() - w.len() <= 2).then_some(40)
}

/// Score of a query of several words in any order ("axis mirror", "manage links"): each has to
/// begin a word of the command's names or of `words`, its [`vocabulary`]; some, not all, may name
/// the tab or the group it stands in.
pub fn by_words(query: &str, cat: &Catalog, cmd: &Command, words: &[&str]) -> Option<i32> {
    let straight = by_words_as_typed(query, cat, cmd, words);
    straight.or_else(|| by_words_as_typed(&other_layout(query)?, cat, cmd, words).map(|s| s - 50))
}

fn by_words_as_typed(query: &str, cat: &Catalog, cmd: &Command, vocabulary: &[&str]) -> Option<i32> {
    let q = lower(query);
    let qs = words(&q);
    if qs.len() < 2 || !q.iter().any(|c| c.is_alphabetic()) {
        return None;
    }
    let key = cmd.label_key();
    let (l, le) = (cat.t(&key), cat.t_in(Lang::En, &key));
    let own: Vec<Vec<char>> = [l.as_str(), le.as_str()].iter().chain(vocabulary).map(|t| lower(t)).collect();
    let tab = cmd.tab.as_ref().map(|t| format!("tab.{t}"));
    let group = tab.as_ref().map(|_| format!("rgroup.{}", crate::widgets::ribbon::group_name(cmd)));
    let place: Vec<Vec<char>> = tab
        .iter()
        .chain(&group)
        .flat_map(|k| [cat.t(k), cat.t_in(Lang::En, k)])
        .map(|t| lower(&t))
        .collect();
    let closest = |w: &[char], of: &[Vec<char>]| of.iter().flat_map(|t| words(t)).filter_map(|t| near(w, t)).min();
    let (mut s, mut named) = (WORDS - l.chars().count() as i32, false);
    for w in qs {
        if let Some(far) = closest(w, &own) {
            named = true;
            s -= far;
        } else {
            closest(w, &place)?;
            s -= 60;
        }
    }
    named.then(|| s.max(CLOSE_MIN + 10))
}

/// The comma of each script a synonym list is written in.
const LIST_MARKS: [char; 4] = [',', '、', '，', '،'];

/// Other names a person may type for command `id` (`whereis.<id>`, comma separated) in the UI
/// language, English and Russian: the one vocabulary of the palette and "Where is...". The browser
/// build takes only the catalogs it already holds: a synonym is not worth a download. The name the
/// command had in the UI language before it was renamed comes last.
pub fn vocabulary(cat: &Catalog, id: &str) -> Vec<String> {
    let k = format!("whereis.{id}");
    let mut v: Vec<String> = vec![];
    for lang in vocabulary_langs(cat.lang, at_hand) {
        let t = cat.t_in(lang, &k);
        if t == k {
            continue;
        }
        for w in t.split(LIST_MARKS).map(str::trim).filter(|w| !w.is_empty()) {
            if !v.iter().any(|x| x.eq_ignore_ascii_case(w)) {
                v.push(w.to_string());
            }
        }
    }
    v.extend(old_names().get(cat.lang.code()).and_then(|m| m.get(id)).cloned());
    v
}

fn at_hand(lang: Lang) -> bool {
    #[cfg(feature = "external-assets")]
    return lang == Lang::En || crate::assets::has(&crate::assets::locale_path(lang.code()));
    #[cfg(not(feature = "external-assets"))]
    {
        let _ = lang;
        true
    }
}

fn vocabulary_langs(ui: Lang, loaded: impl Fn(Lang) -> bool) -> Vec<Lang> {
    let more = [Lang::En, Lang::Ru].into_iter().filter(|l| *l != ui && loaded(*l));
    std::iter::once(ui).chain(more).collect()
}

/// Lowest score of a close match: a prefix, a word start, initials or a substring. Below it only
/// scattered letters match, and the palette asks "Did you mean..." instead of running the row.
pub const CLOSE_MIN: i32 = 300;

/// Rank registry commands for a palette query: UI-language label, EN label, id, mnemonic.
/// An exact mnemonic wins outright; ties break by id for determinism.
pub fn search<'a>(reg: &'a Registry, cat: &Catalog, query: &str) -> Vec<&'a Command> {
    let q = query.trim();
    let mut v: Vec<(i32, &Command)> = reg
        .all()
        .iter()
        .filter_map(|cmd| {
            let key = cmd.label_key();
            let (l, le) = (cat.t(&key), cat.t_in(Lang::En, &key));
            // the id is a fallback: a short id must not outrank the label a person reads
            let by_id = best(q, &[&cmd.id]).map(|s| s - 50);
            let words = vocabulary(cat, &cmd.id);
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let by_word = best(q, &words).map(|s| s - 10).max(by_words(q, cat, cmd, &words));
            let mut s = best(q, &[&l, &le]).max(by_id).max(by_word)?;
            if cmd
                .mnemonic
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case(q))
            {
                s += 2000;
            }
            Some((s, cmd))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
    v.into_iter().map(|x| x.1).collect()
}

/// Rank arbitrary rows (views, levels, elements) by their text fields; stable on ties.
pub fn rank<T>(query: &str, items: impl IntoIterator<Item = (T, Vec<String>)>) -> Vec<(i32, T)> {
    let mut v: Vec<(i32, T)> = items
        .into_iter()
        .filter_map(|(t, f)| {
            let r: Vec<&str> = f.iter().map(String::as_str).collect();
            best(query, &r).map(|s| (s, t))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fx::fx;

    fn rank(lang: Lang, q: &str) -> Vec<String> {
        let (r, c) = (Registry::builtin(), Catalog::new(lang));
        search(&r, &c, q)
            .into_iter()
            .map(|c| c.id.clone())
            .collect()
    }

    #[test]
    fn the_palette_in_english_asks_for_no_locale_file() {
        let only_built_in = |l: Lang| l == Lang::En;
        assert_eq!(vocabulary_langs(Lang::En, only_built_in), [Lang::En]);
        assert_eq!(vocabulary_langs(Lang::De, only_built_in), [Lang::De, Lang::En]);
        assert_eq!(vocabulary_langs(Lang::En, |_| true), [Lang::En, Lang::Ru]);
    }

    /// Words a person brings from other programs, in any order; the first rows hold the command.
    #[test]
    fn words_of_other_programs_find_our_commands() {
        let mut bad = vec![];
        for (lang, rows) in [
            (Lang::En, &[
                ("split element", "mod.split"),
                ("mirror pick axis", "mod.mirror"),
                ("axis mirror", "mod.mirror"),
                ("erase", "mod.delete"),
                ("explode", "mod.ungroup"),
                ("reveal hidden elements", "mod.reveal"),
                ("zoom extents", "view.zoom_fit"),
                ("walkthrough", "view.walk"),
                ("camera", "view.walk"),
                ("scope box", "view.section_box"),
                ("floor plan", "view.plan"),
                ("viewport", "view.place"),
                ("plot", "view.print_sheets"),
                ("wall foundation", "str.strip_footing"),
                ("air diffuser", "mep.terminal"),
                ("type properties", "mgr.types"),
                ("macro", "mgr.scripts"),
                ("toposurface", "site.toposolid"),
                ("property line", "site.boundary"),
                ("mullion", "mod.curtain_edit"),
                ("loft", "arch.solid_blend"),
                ("boolean", "mass.union"),
                ("architectural wall", "arch.wall"),
                ("interference check", "data.clash"),
                ("manage links", "mgr.links"),
            ][..]),
            (Lang::De, &[("Achse spiegeln", "mod.mirror"), ("radieren", "mod.delete"), ("Rundgang", "view.walk")][..]),
            (Lang::Fr, &[("plan d'étage", "view.plan"), ("gommer", "mod.delete"), ("caméra", "view.walk")][..]),
            (Lang::EsMx, &[("recorrido", "view.walk"), ("trazar", "view.print_sheets")][..]),
            (Lang::Ja, &[("ウォークスルー", "view.walk"), ("ビューポート", "view.place")][..]),
            (Lang::Zh, &[("漫游", "view.walk"), ("炸开", "mod.ungroup")][..]),
            (Lang::Ar, &[("طابعة", "view.print_sheets"), ("كاميرا", "view.walk")][..]),
        ] {
            let (r, c) = (Registry::builtin(), Catalog::new(lang));
            for (q, id) in rows {
                let hits: Vec<&str> = search(&r, &c, q).into_iter().take(3).map(|x| x.id.as_str()).collect();
                if !hits.contains(id) || !crate::frecency::close(r.get(id).unwrap(), &c, q) {
                    bad.push(format!("{lang:?} {q:?}: {hits:?}, want {id}"));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// The place alone does not name a command, and one word that fits nothing drops the row.
    #[test]
    fn words_in_any_order_need_the_name_of_the_command() {
        let (r, c) = (Registry::builtin(), Catalog::new(Lang::En));
        let links = r.get("mgr.links").unwrap();
        let of = |q: &str| by_words(q, &c, links, &["xref", "link model"]);
        assert!(of("links manage").is_some_and(|s| (CLOSE_MIN..WORDS).contains(&s)));
        assert_eq!(of("manage manage"), None);
        assert_eq!(of("manage links walrus"), None);
        assert_eq!(of("links"), None, "one word keeps the plain score");
    }

    #[test]
    fn roofs_and_floor_slabs_are_found_by_everyday_words() {
        let top = |l: Lang, q: &str| rank(l, q).into_iter().take(3).collect::<Vec<_>>();
        for (lang, word) in [
            (Lang::En, "slab"),
            (Lang::Es, "suelo"),
            (Lang::Uk, "підлога"),
            (Lang::Zh, "地板"),
            (Lang::Pl, "podłoga"),
        ] {
            assert!(top(lang, word).iter().any(|c| c == "arch.floor"), "{lang:?} {word}: {:?}", top(lang, word));
        }
        for (lang, word, id) in [
            (Lang::En, "gable", "arch.roof_gable"),
            (Lang::De, "Walmdach", "arch.roof_hip"),
            (Lang::Zh, "单坡屋顶", "arch.roof_shed"),
        ] {
            assert!(top(lang, word).iter().any(|c| c == id), "{lang:?} {word}: {:?}", top(lang, word));
        }
        for w in vocabulary(&Catalog::new(Lang::Ja), "arch.floor") {
            assert!(!w.contains('、'), "{w}");
        }
    }

    /// The words of somebody's first day, each with the commands one of which the palette
    /// shows among its first five rows.
    #[test]
    fn a_new_user_finds_commands_by_everyday_words() {
        #[rustfmt::skip]
        const ASKED: &[(&[&str], [&str; 4])] = &[
            (&["file.save"], ["save", "speichern", "сохранить", "حفظ"]),
            (&["file.open"], ["open", "öffnen", "открыть", "فتح"]),
            (&["file.new", "ui.start"], ["new project", "neues projekt", "новый проект", "مشروع جديد"]),
            (&["edit.undo"], ["undo", "rückgängig", "отменить", "تراجع"]),
            (&["arch.wall"], ["wall", "wand", "стена", "جدار"]),
            (&["arch.door"], ["door", "tür", "дверь", "باب"]),
            (&["arch.window"], ["window", "fenster", "окно", "نافذة"]),
            (&["arch.roof"], ["roof", "dach", "крыша", "سقف"]),
            (&["arch.stair"], ["stairs", "treppe", "лестница", "درج"]),
            (&["arch.room"], ["room", "raum", "комната", "غرفة"]),
            (&["mod.delete"], ["delete", "löschen", "удалить", "حذف"]),
            (&["mod.copy", "mod.copy_clip", "edit.copy"], ["copy", "kopieren", "копировать", "نسخ"]),
            (&["mod.measure", "ann.measure_distance", "e3d.measure.distance", "e3d.measure"], ["measure", "messen", "измерить", "قياس"]),
            (&["ann.dim", "ann.dim_auto", "ann.dim_chain"], ["dimension", "bemaßung", "размер", "أبعاد"]),
            (&["ann.text"], ["text", "text", "текст", "نص"]),
            (&["data.export_pdf", "file.publish_pdf"], ["pdf", "pdf", "pdf", "pdf"]),
            (&["view.print_sheets", "data.export_pdf", "file.publish_pdf"], ["print", "drucken", "печать", "طباعة"]),
            (&["mgr.units"], ["units", "einheiten", "единицы", "وحدات"]),
            (&["set.lang"], ["language", "sprache", "язык", "اللغة"]),
            (&["app.help", "help.reference", "help.tutorial"], ["help", "hilfe", "помощь", "مساعدة"]),
            (&["ui.layout.settings", "mgr.settings", "set.theme"], ["settings", "einstellungen", "настройки", "الإعدادات"]),
            (&["ui.theme.dark", "set.theme"], ["dark", "dunkel", "темная тема", "داكن"]),
            (&["help.sample"], ["example", "beispiel", "пример", "مثال"]),
        ];
        let mut lost = vec![];
        for (ids, words) in ASKED {
            for (lang, word) in [Lang::En, Lang::De, Lang::Ru, Lang::Ar].into_iter().zip(words) {
                let top: Vec<String> = rank(lang, word).into_iter().take(5).collect();
                if !top.iter().any(|c| ids.contains(&c.as_str())) {
                    lost.push(format!("{lang:?} {word:?} wants {}: {top:?}", ids[0]));
                }
            }
        }
        assert!(lost.is_empty(), "{lost:#?}");
    }

    #[test]
    fn old_names_still_find_the_command() {
        let reg = Registry::builtin();
        let mut lost = vec![];
        for (code, names) in old_names() {
            let lang = Lang::from_code(code);
            assert_eq!(lang.code(), code);
            let cat = Catalog::new(lang);
            for (id, name) in names {
                let cmd = reg.get(id).unwrap_or_else(|| panic!("{id}"));
                let found = search(&reg, &cat, name);
                let close = crate::frecency::close(cmd, &cat, name);
                if !close || !found.iter().take(4).any(|c| c.id == *id) {
                    lost.push(format!("{code} {name:?} -> {id}"));
                }
            }
        }
        assert!(lost.is_empty(), "{lost:#?}");
    }

    #[test]
    fn the_rectangle_of_walls_is_found_by_the_words_wall_and_room() {
        let reg = Registry::builtin();
        let tool = reg.get("arch.wall_room").unwrap();
        for lang in Lang::ALL {
            let cat = Catalog::new(*lang);
            for id in ["arch.wall", "arch.room"] {
                let word = cat.t(&format!("cmd.{id}"));
                assert!(crate::frecency::close(tool, &cat, &word), "{lang:?} {word}");
                assert_eq!(search(&reg, &cat, &word)[0].id, id, "{lang:?} {word}");
            }
        }
    }

    #[test]
    fn fuzzy_ranking() {
        assert_eq!(rank(Lang::Ru, fx("wall_pre"))[0], "arch.wall");
        assert_eq!(rank(Lang::Ru, fx("plan_abbr"))[0], "view.plan");
        assert_eq!(rank(Lang::En, fx("wall_keys"))[0], "arch.wall");
        assert_eq!(rank(Lang::En, "wa")[0], "arch.wall");
        assert_eq!(rank(Lang::En, "ifc")[0], "data.export_ifc");
        assert_eq!(rank(Lang::En, "undo")[0], "edit.undo");
        assert_eq!(rank(Lang::Ru, fx("export"))[0..3].len(), 3);
        assert!(rank(Lang::En, "zzzqqq").is_empty());
    }

    #[test]
    fn scorer_order() {
        let p = score("wal", "Wall").unwrap();
        let w = score("wal", "Bearing wall").unwrap();
        let s = score("all", "Wall").unwrap();
        let q = score("wll", "Wall").unwrap();
        assert!(p > w && w > s && s > q, "{p} {w} {s} {q}");
        assert!(score("x", "Wall").is_none());
        assert_eq!(other_layout("ghbdtn").as_deref(), Some(fx("hello")));
        assert_eq!(other_layout(&format!("{}2", fx("wall"))).as_deref(), Some("cntyf2"));
        assert_eq!(other_layout(fx("spruce")).as_deref(), Some("`krf"));
        assert_eq!(other_layout("`krf").as_deref(), Some(fx("spruce")));
        assert_eq!(other_layout("123"), None);
        let lv = fx("level");
        let r = super::rank(
            &format!("{} 2", fx("level_lc")),
            [
                (1, vec![format!("{lv} 1")]),
                (2, vec![format!("{}: {lv} 2", fx("plan")), format!("{lv} 2")]),
                (3, vec![fx("facade").to_string()]),
            ],
        );
        assert_eq!(r[0].1, 2);
        assert!(r.iter().all(|x| x.1 != 3));
    }
}
