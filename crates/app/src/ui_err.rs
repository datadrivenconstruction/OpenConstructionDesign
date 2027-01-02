// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Human-readable status/toast texts: model and io error messages (English `Display`) become
//! «what happened + what to do» from `err.*` keys, internal ids are dropped.

/// One known error: `Display` text matcher → i18n key (`err.<key>`, or a full key, with `{msg}`/`{a}`/`{b}`).
fn classify(e: &str) -> Option<(&'static str, Vec<(&'static str, String)>)> {
    let s = e.trim();
    let num_pair = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect()
    };
    match s {
        "wall too short" => return Some(("wall_short", vec![])),
        "close needs three points" => return Some(("close_three", vec![])),
        "rect zero size" => return Some(("rect_zero", vec![])),
        _ => {}
    }
    if s == "nothing to undo" {
        return Some(("nothing_to_undo", vec![]));
    }
    if s == "nothing selected" {
        return Some(("nothing_selected", vec![]));
    }
    if s == "lines are parallel" {
        return Some(("parallel", vec![]));
    }
    if s == "edge is not parallel to the reference" {
        return Some(("not_parallel", vec![]));
    }
    if s == "count must be at least 2" {
        return Some(("count_min", vec![]));
    }
    if s.starts_with("degenerate") {
        return Some(("degenerate", vec![]));
    }
    if s.starts_with("geometry: ") && s.contains(": outside wall bounds") {
        return Some(("opening_outside", vec![]));
    }
    if s.starts_with("geometry: ") {
        return Some(("geom", vec![]));
    }
    if let Some(rest) = s.strip_prefix("invalid: ") {
        return Some(("invalid", vec![("msg", rest.to_string())]));
    }
    if s.contains(" is still referenced by ") {
        let n = s.rsplit(" is still referenced by ").next().unwrap_or("");
        let n = n.split(", ").filter(|x| !x.is_empty()).count().max(1);
        return Some(("referenced", vec![("n", n.to_string())]));
    }
    if s.starts_with("opening is not inside its") || s.ends_with("would fall outside its wall") {
        let key = if s.starts_with("component") {
            "component_outside"
        } else {
            "opening_outside"
        };
        return Some((key, vec![]));
    }
    if let Some((_, other)) = s.split_once(" would overlap opening ") {
        return Some(("sketch_edit.pe_overlap", vec![("other", other.to_string())]));
    }
    if s.starts_with("point is not on wall") {
        return Some(("off_wall", vec![]));
    }
    if s.starts_with("file schema version") {
        let v = num_pair(s);
        let (a, b) = (
            v.first().cloned().unwrap_or_default(),
            v.get(1).cloned().unwrap_or_default(),
        );
        return Some(("newer", vec![("a", a), ("b", b)]));
    }
    if s.starts_with("model file is damaged") {
        return Some(("corrupt", vec![]));
    }
    if s.ends_with(" not found") {
        return Some(("not_found", vec![]));
    }
    if s.contains(" that follows its ") && s.contains(" is not supported for ") {
        return Some(("rides_along", vec![]));
    }
    if s.contains(" is not supported for ") {
        return Some(("unsupported", vec![]));
    }
    if s.contains("(os error ") {
        return Some(("io", vec![]));
    }
    let low = s.to_ascii_lowercase();
    // plain code 8 is a model set to view-only; its extended codes (a moved or locked file) are real failures
    if low.contains("readonly database") && low.contains("(sqlite 8)") {
        return Some(("view_only", vec![]));
    }
    if low.contains("sqlite") || low.contains("constraint failed") || low.contains("database") {
        return Some(("internal", vec![]));
    }
    None
}

thread_local! {
    static LOGGED: std::cell::RefCell<std::collections::BTreeSet<String>> = const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

/// The real text of a database error for the log: without the SQL statement or the file path, which may name the project.
fn log_text(e: &str) -> String {
    let e = e.trim();
    let code = e.rfind(" (sqlite ").map_or("", |i| &e[i..]);
    let body = &e[..e.len() - code.len()];
    // rusqlite writes a refused statement as "<message> in <sql> at offset <n>"
    let body = if body.contains(" at offset ") { body.split(" in ").next().unwrap_or(body) } else { body };
    const OPEN: &str = "unable to open database file";
    let body = body.find(OPEN).map_or(body, |i| &body[..i + OPEN.len()]);
    format!("{body}{code}")
}

/// The user reads a general sentence; the cause goes once per text to the browser console or `startup.log`.
fn log_internal(e: &str) {
    let text = log_text(e);
    if !LOGGED.with(|l| l.borrow_mut().insert(text.clone())) {
        return;
    }
    let line = format!("model database error: {text}");
    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&wasm_bindgen::JsValue::from_str(&line));
    #[cfg(not(target_arch = "wasm32"))]
    crate::gfx::StartupLog::append(&line);
}

/// Status line: «<prefix>: <error>» → «<prefix>: <human text>»; unknown text unchanged
/// (English io/model fragments go through the report template translator in RU).
pub fn humanize(status: &str, ru: bool) -> String {
    if let Some(said) = crate::fault::memory(status) {
        return said;
    }
    let lang = crate::flag_lang(ru);
    let (head, tail) = match status.split_once(": ") {
        Some((h, t)) if classify(t).is_some() || classify(status).is_none() => (Some(h), t),
        _ => (None, status),
    };
    let Some((key, args)) = classify(tail) else {
        return status.to_string();
    };
    // off the web page a file without write rights gives the same plain code
    if key == "internal" || (key == "view_only" && cfg!(not(target_arch = "wasm32"))) {
        log_internal(tail);
    }
    let args: Vec<(&str, String)> = args
        .into_iter()
        .map(|(k, v)| {
            (
                k,
                if k == "msg" {
                    crate::xl_text::tr(&v, lang)
                } else {
                    v
                },
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let body = if key.contains('.') { crate::tr(key, &refs) } else { crate::tr(&format!("err.{key}"), &refs) };
    match head {
        Some(h) if !h.is_empty() => format!("{h}: {body}"),
        _ => body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_refusal_is_translated() {
        for ru in [false, true] {
            crate::lang_on_this_thread(ru);
            let s = humanize(
                "x: moving a footing that follows its column is not supported for Footing(3)",
                ru,
            );
            assert!(!s.contains("Footing") && !s.contains("follows"), "{s}");
            assert!(s.starts_with("x: "), "{s}");
        }
    }

    #[test]
    fn a_database_error_keeps_its_cause_in_the_log_without_project_values() {
        crate::lang_on_this_thread(false);
        let shown = humanize("x: UNIQUE constraint failed: wall.id (sqlite 1555)", false);
        assert!(!shown.contains("UNIQUE") && !shown.contains("1555"), "{shown}");
        humanize("x: UNIQUE constraint failed: wall.id (sqlite 1555)", false);
        let logged: Vec<String> = LOGGED.with(|l| l.borrow().iter().cloned().collect());
        assert_eq!(logged, ["UNIQUE constraint failed: wall.id (sqlite 1555)"]);
        let with_sql = ddc_model::Error::from(rusqlite::Error::SqlInputError {
            error: rusqlite::ffi::Error::new(1),
            msg: "near \"x\": syntax error".into(),
            sql: "SELECT id FROM wall WHERE name='Miller'".into(),
            offset: 9,
        });
        assert_eq!(log_text(&with_sql.to_string()), "near \"x\": syntax error (sqlite 1)");
        assert_eq!(log_text(&failure(14, "unable to open database file: C:/Miller/House.ddc")), "unable to open database file (sqlite 14)");
    }

    fn failure(code: i32, text: &str) -> String {
        ddc_model::Error::from(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), Some(text.into()))).to_string()
    }

    #[test]
    fn an_edit_of_a_view_only_model_says_so() {
        crate::lang_on_this_thread(false);
        let mut m = crate::editor::Editor::new_in_memory().unwrap().model;
        m.set_query_only(true).unwrap();
        let refused = m.add_level("L2", 3.0).unwrap_err().to_string();
        let shown = humanize(&format!("x: {refused}"), false);
        assert_eq!(shown, format!("x: {}", crate::tr("err.view_only", &[])));
        assert!(!shown.contains("err.view_only") && shown.contains("viewing only"), "{shown}");
        assert_eq!(LOGGED.with(|l| l.borrow().len()), 1, "the desktop keeps the cause");
    }

    #[test]
    fn a_working_file_that_was_moved_away_stays_a_database_error() {
        crate::lang_on_this_thread(false);
        let shown = humanize(&format!("x: {}", failure(1032, "attempt to write a readonly database")), false);
        assert_eq!(shown, format!("x: {}", crate::tr("err.internal", &[])));
        let logged: Vec<String> = LOGGED.with(|l| l.borrow().iter().cloned().collect());
        assert_eq!(logged, ["attempt to write a readonly database (sqlite 1032)"]);
    }

    #[test]
    fn a_pinned_element_is_a_refusal_and_not_a_database_error() {
        crate::lang_on_this_thread(false);
        let shown = humanize(&format!("x: {}", failure(1811, "element is pinned: col")), false);
        assert_eq!(shown, "x: element is pinned: col");
        assert!(LOGGED.with(|l| l.borrow().is_empty()));
    }

    #[test]
    fn known_errors_become_human_and_drop_ids() {
        crate::lang_on_this_thread(true);
        let not_deleted = crate::app2_fx::fx("ue_not_deleted");
        let s = humanize(
            &format!("{not_deleted}level 3 is still referenced by wall 7, wall 9"),
            true,
        );
        assert!(s.starts_with(&not_deleted), "{s}");
        assert!(!s.contains("wall 7") && !s.contains('7'), "{s}");
        assert!(s.contains('2'), "{s}");
        let s = humanize(
            &format!("{}opening 12 would fall outside its wall", crate::app2_fx::fx("ue_opening_not_placed")),
            true,
        );
        assert!(!s.contains("12") && !s.contains("would fall"), "{s}");
        let raw = "geometry: wall 3 opening 12: outside wall bounds or non-positive size: it takes -1.500 to -0.600 m along";
        assert_eq!(humanize(raw, true), crate::tr("err.opening_outside", &[]));
        let s = humanize("x: opening 12 would overlap opening 15", true);
        assert_eq!(s, format!("x: {}", crate::tr("sketch_edit.pe_overlap", &[("other", "15")])));
        let s = humanize("file schema version 40 is newer than supported 29", true);
        assert!(
            s.contains("40") && s.contains("29") && !s.contains("schema"),
            "{s}"
        );
    }

    #[test]
    fn unknown_text_is_unchanged_and_every_key_exists() {
        let demolished = crate::app2_fx::fx("phase_demolished_1");
        assert_eq!(humanize(&demolished, true), demolished);
        let (en, ru) = (
            ddc_ui::Catalog::new(ddc_ui::i18n::Lang::En),
            ddc_ui::Catalog::new(ddc_ui::i18n::Lang::Ru),
        );
        for k in [
            "nothing_to_undo",
            "nothing_selected",
            "parallel",
            "not_parallel",
            "count_min",
            "degenerate",
            "geom",
            "invalid",
            "referenced",
            "opening_outside",
            "component_outside",
            "off_wall",
            "newer",
            "corrupt",
            "not_found",
            "unsupported",
            "io",
            "view_only",
            "internal",
        ] {
            let key = format!("err.{k}");
            for c in [&en, &ru] {
                assert!(c.table(c.lang).contains_key(&key), "{key} {:?}", c.lang);
            }
        }
    }
}
