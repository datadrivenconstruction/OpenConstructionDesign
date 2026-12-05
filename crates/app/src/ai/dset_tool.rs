// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_drawing_set`: one plan item that tags the model and lays out the whole drawing set.
//! It compiles on the scratch copy at once, so the reply lists the sheets as they will be.
use super::fmt::{self, Out};
use super::plan::PlanOp;
use super::session::{Core, Done};
use super::tools_write::why_of;
use ddc_ai::CallCx;
use ddc_io::sheets::DsetOptions;
use serde_json::{json, Value as J};

/// Sheets listed in a reply; the count says how many there are in all.
const LISTED: usize = 40;

/// The options and the language of the sheet words: `language`, else the interface language `ui`.
fn options_of(a: &J, ui: &str, block: &str) -> Result<(DsetOptions, ddc_ui::Lang), String> {
    let on = |k: &str| a[k].as_bool().unwrap_or(true);
    let scale = match &a["scale"] {
        J::Null => None,
        v => Some(
            v.as_str()
                // num-lint: a model's JSON argument, not typed by a person
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| v.as_f64())
                .filter(|s| *s >= 1.0 && *s <= 1000.0)
                .ok_or("scale must be a denominator such as 100")?,
        ),
    };
    let lang = match a["language"].as_str() {
        None => ddc_ui::Lang::from_code(ui),
        Some(l) if ddc_gen::project::names::locales().iter().any(|x| x.eq_ignore_ascii_case(l)) => ddc_ui::Lang::from_code(l),
        Some(_) => return Err("language must be a locale code such as ar, de, en, ja, pt-BR".into()),
    };
    // without a named standard the block of the project, as the dialog does
    let standard = a["standard"].as_str().unwrap_or(block).to_string();
    if !matches!(standard.as_str(), "gost" | "iso") {
        return Err("standard must be gost or iso".into());
    }
    let mut stamp = std::collections::BTreeMap::new();
    for (k, v) in a["stamp"].as_object().into_iter().flatten() {
        let v = v.as_str().unwrap_or_default().trim();
        if !ddc_model::ProjectInfo::default().fields().iter().any(|f| f.0 == k) {
            return Err(format!("stamp: unknown field '{k}'"));
        }
        if !v.is_empty() {
            stamp.insert(k.clone(), v.to_string());
        }
    }
    let pen_set = match &a["pen_set"] {
        J::Null => None,
        v => Some(pen_set_of(v)?),
    };
    // a new set without `pens` is the one the sheets take
    let pens = match a["pens"].as_str() {
        Some(p) => p.trim().to_string(),
        None => pen_set.as_ref().map(|p| p.name.trim().to_string()).unwrap_or_default(),
    };
    Ok((
        DsetOptions {
            plans: on("plans"),
            sections: on("sections"),
            elevations: on("elevations"),
            schedules: on("schedules"),
            scale,
            paper: a["paper"].as_str().map(str::to_string),
            standard,
            stamp,
            pens,
            pen_set,
        },
        lang,
    ))
}

/// `pen_set` as the template the editor saves and exports, so both read it the same way.
fn pen_set_of(v: &J) -> Result<ddc_io::sheets::PenSet, String> {
    let J::Object(o) = v else {
        return Err("pen_set: expected an object with name, base and rows".into());
    };
    let mut t = o.clone();
    t.insert("format".into(), json!("ocd.pen_set"));
    t.insert("version".into(), json!(1));
    ddc_io::sheets::pen_set_from_json(&J::Object(t)).map_err(|e| format!("pen_set: {}", e.0))
}

/// Refuses a `pen_set` the save would refuse, every issue in words, before any item is drafted.
fn check_pen_set(m: &ddc_model::Model, p: &ddc_io::sheets::PenSet) -> Result<(), String> {
    let others: Vec<String> = ddc_io::sheets::pen_sets(m)
        .map_err(|e| e.0)?
        .into_iter()
        .map(|q| q.name)
        .filter(|n| n.as_str() != p.name.trim())
        .collect();
    let issues = ddc_io::sheets::validate_pen_set(p, &others);
    if issues.is_empty() {
        return Ok(());
    }
    let words: Vec<String> = issues.iter().map(ToString::to_string).collect();
    Err(format!("pen_set: {}", words.join("; ")))
}

/// `options_of` for the project `m`: without `language` the words follow the project's document
/// language, as a set made by hand does, and only then the interface language `ui`.
pub fn options_for(m: &ddc_model::Model, a: &J, ui: &str) -> Result<(DsetOptions, ddc_ui::Lang), String> {
    let doc = crate::doc_lang::doc_lang_in(m, ddc_ui::Lang::from_code(ui));
    let block = crate::sheet_view::project_standard(m).map_err(|e| e.to_string())?;
    let (o, lang) = options_of(a, doc.code(), &block)?;
    if let Some(p) = &o.pen_set {
        check_pen_set(m, p)?;
    }
    ddc_io::sheets::check_pens_name(m, &o.pens, o.pen_set.as_ref()).map_err(|e| e.0)?;
    Ok((o, lang))
}

pub fn create_drawing_set(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (opt, lang) = options_for(&c.ed.model, a, cx.lang)?;
    let title = fmt::text(a["title"].as_str().unwrap_or_default());
    // doors and windows the set marks by type, counted before its item changes the model
    let marks = crate::sheet_view::marks_to_assign(&c.ed)?;
    let standard = opt.standard.clone();
    let pens = opt.pens.clone();
    let added = c.add_item(title, why_of(a), PlanOp::DrawingSet(opt, lang), cx.actor)?;
    // the set already is as asked: nothing to draft, which is the answer
    let unchanged = c.take_back_unchanged(added.0)?;
    let m = &c.ed.model;
    let mut sheets = vec![];
    for (id, _) in m.drawing_set_sheets().map_err(|e| e.to_string())? {
        let s = m.sheet(id).map_err(|e| e.to_string())?;
        sheets.push((s.number, s.name, s.paper));
    }
    sheets.sort_by(|a, b| natural(&a.0).cmp(&natural(&b.0)));
    let stamp = stamp_report(m, &standard);
    let mut o = Out::new(c.max_chars);
    if unchanged {
        o.put("unchanged", &json!(true));
    } else {
        o.put("item", &json!(added.0));
    }
    let (n, ch, d) = if unchanged { (0, 0, 0) } else { added.1 };
    o.put(
        "changes",
        &json!({"created": n, "changed": ch, "deleted": d}),
    );
    o.put("sheets", &json!(sheets.len()));
    o.put("stamp", &stamp.0);
    o.put("stamp_empty", &stamp.1);
    o.put("marks_assigned", &json!(marks));
    if !pens.is_empty() {
        o.put("pens", &json!(fmt::text(&pens)));
    }
    if let Some(p) = sheets.first() {
        o.put("paper", &json!(p.2));
    }
    let list: Vec<J> = sheets
        .iter()
        .take(LISTED)
        .map(|(n, t, _)| json!(format!("{} {}", fmt::text(n), fmt::text(t))))
        .collect();
    o.put("list", &J::Array(list));
    Ok(o.finish().into())
}

/// What the stamp of the set's first sheet holds, and the project cells of the standard it leaves
/// empty: the reply says what is written, not what was asked.
fn stamp_report(m: &ddc_model::Model, standard: &str) -> (J, J) {
    let first = m.drawing_set_sheets().ok().and_then(|s| s.first().map(|f| f.0));
    let fields = first.and_then(|id| m.sheet(id).ok()).map(|s| s.fields).unwrap_or_default();
    let mut held = serde_json::Map::new();
    let mut empty = vec![];
    for (cell, key) in ddc_io::sheets::project_cells(standard) {
        match fields.get(cell).filter(|v| !v.trim().is_empty()) {
            Some(v) => {
                held.insert(key.to_string(), json!(fmt::text(v)));
            }
            None => empty.push(key),
        }
    }
    empty.sort_unstable();
    empty.dedup();
    empty.retain(|k| !held.contains_key(*k));
    (J::Object(held), json!(empty))
}

/// «A-10» after «A-9».
fn natural(s: &str) -> (String, u64) {
    let d = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (head, tail) = s.split_at(s.len() - d);
    (head.to_string(), tail.parse().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::Lang;

    #[test]
    fn a_set_without_standard_takes_iso_and_gost_only_for_russian_sheets() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let std = |ed: &crate::editor::Editor, a: J, ui: &str| options_for(&ed.model, &a, ui).unwrap().0.standard;
        for &l in Lang::ALL {
            let want = "iso";
            assert_eq!(std(&ed, json!({}), l.code()), want, "{l:?} interface");
            assert_eq!(std(&ed, json!({"language": l.code()}), "ru"), want, "{l:?} asked");
        }
        assert_eq!(std(&ed, json!({"standard": "gost"}), "de"), "gost", "an asked standard wins");
        assert_eq!(std(&ed, json!({"standard": "iso"}), "ru"), "iso", "an asked standard wins");
        ed.model.set_document_lang(Some("de")).unwrap();
        assert_eq!(std(&ed, json!({}), "ru"), "iso", "the sheet language counts, not the interface");
        ed.model.set_document_lang(Some("ru")).unwrap();
        assert_eq!(std(&ed, json!({}), "en"), "iso");
        assert!(options_for(&ed.model, &json!({"standard": "din"}), "en").is_err());
    }

    #[test]
    fn stamp_report_names_what_printed_and_exactly_the_empty_project_fields() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let project: std::collections::BTreeMap<String, String> = [
            ("name", "Harbour"),
            ("number", "P-77"),
            ("author", "A. Doe"),
            ("checker", "J. Roe"),
            ("stage", "Design"),
            ("issue_date", "01.12.26"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let mut d = ddc_model::SheetDef::new("A-1", "Cover");
        d.fields = ddc_io::sheets::stamp_from_project("iso", &project);
        d.fields.insert(ddc_model::DSET_FIELD.into(), "cover".into());
        ed.model.add_sheet(&d).unwrap();
        let (held, empty) = stamp_report(&ed.model, "iso");
        let mut held: Vec<String> = held.as_object().unwrap().keys().cloned().collect();
        held.sort();
        assert_eq!(held, ["author", "checker", "issue_date", "name", "number", "stage"]);
        assert_eq!(empty, json!(["approver", "client", "organization", "status"]));
    }

    #[test]
    fn a_set_without_language_follows_the_document_language() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let lang = |ed: &crate::editor::Editor, a: J| options_for(&ed.model, &a, "en").unwrap().1;
        assert!(lang(&ed, json!({})) == Lang::from_code("en"));
        ed.model.set_document_lang(Some("de")).unwrap();
        assert!(lang(&ed, json!({})) == Lang::from_code("de"), "the stamp words of the project");
        assert!(lang(&ed, json!({"language": "ru"})) == Lang::Ru, "an asked language still wins");
    }
}
