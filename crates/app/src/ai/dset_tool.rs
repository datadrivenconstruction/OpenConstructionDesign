// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_drawing_set`: one plan item that tags the model and lays out the whole drawing set.
//! It compiles on the scratch copy at once, so the reply lists the sheets as they will be.
//! `stamp_template`: an own title block saved, deleted or selected on the sheets.
use super::fmt::{self, Out};
use super::plan::PlanOp;
use super::session::{Core, Done};
use super::tools_write::why_of;
use ddc_ai::CallCx;
use ddc_io::sheets::{self as sheets_io, DsetOptions, Stage};
use serde_json::{json, Value as J};

/// Sheets listed in a reply; the count says how many there are in all.
const LISTED: usize = 40;
/// The set is as asked, so no Apply follows that could write the files.
const NO_FILES: &str = "nothing to apply, so no files are written: the person writes them from the window Drawings and files";
/// What the agent does before it says the set is done; short, as every answer string is clipped.
pub const NEXT: &str = "Before finishing: fix what check_drawings finds; render_sheet each sheet; place_viewport and dimension_view adjust views";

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
        Some(l)
            if ddc_gen::project::names::locales()
                .iter()
                .any(|x| x.eq_ignore_ascii_case(l)) =>
        {
            ddc_ui::Lang::from_code(l)
        }
        Some(_) => {
            return Err("language must be a locale code such as ar, de, en, ja, pt-BR".into())
        }
    };
    // without a named standard the block of the project, as the dialog does
    let standard = a["standard"].as_str().unwrap_or(block).to_string();
    if !ddc_model::STANDARDS.contains(&standard.as_str()) {
        return Err(format!(
            "standard must be one of {}",
            ddc_model::STANDARDS.join(", ")
        ));
    }
    let mut stamp = std::collections::BTreeMap::new();
    for (k, v) in a["stamp"].as_object().into_iter().flatten() {
        let v = v.as_str().unwrap_or_default().trim();
        if !ddc_model::ProjectInfo::default()
            .fields()
            .iter()
            .any(|f| f.0 == k)
        {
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
        None => pen_set
            .as_ref()
            .map(|p| p.name.trim().to_string())
            .unwrap_or_default(),
    };
    let stage = match a["stage"].as_str() {
        None => Stage::Basic,
        Some(s) => Stage::parse(s).ok_or("stage must be basic, permit or construction")?,
    };
    let issue = a["issue"].as_object().map(|o| {
        let f = |k: &str| {
            o.get(k)
                .and_then(J::as_str)
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        ddc_model::Revision {
            mark: f("mark"),
            date: f("date"),
            description: f("description"),
            author: f("author"),
        }
    });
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
            empty_levels: a["empty_levels"].as_bool().unwrap_or(false),
            stage,
            disciplines: a["disciplines"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(J::as_str)
                .map(String::from)
                .collect(),
            issue,
            axes: on("axes"),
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
pub fn options_for(
    m: &ddc_model::Model,
    a: &J,
    ui: &str,
) -> Result<(DsetOptions, ddc_ui::Lang), String> {
    let doc = crate::doc_lang::doc_lang_in(m, ddc_ui::Lang::from_code(ui));
    let block = crate::sheet_view::project_standard(m).map_err(|e| e.to_string())?;
    let (mut o, lang) = options_of(a, doc.code(), &block)?;
    if a["stage"].is_null() {
        // not asked: the set the project has, else a permit set
        let (stage, of) = crate::sheet_view::default_scope(m)?;
        o.stage = stage;
        if o.disciplines.is_empty() {
            o.disciplines = of;
        }
    }
    if let Some(r) = o.issue.as_mut().filter(|r| r.date.is_empty()) {
        r.date = crate::sheet_view::today();
    }
    if let Some(p) = &o.pen_set {
        check_pen_set(m, p)?;
    }
    ddc_io::sheets::check_pens_name(m, &o.pens, o.pen_set.as_ref()).map_err(|e| e.0)?;
    Ok((o, lang))
}

pub fn create_drawing_set(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    // left out: the files the plan already names stay
    let outputs = match a["outputs"].is_null() {
        true => None,
        false => Some(crate::deliver::Outputs::from_json(a)?),
    };
    let (opt, lang) = options_for(&c.ed.model, a, cx.lang)?;
    let title = fmt::text(a["title"].as_str().unwrap_or_default());
    // doors and windows the set marks by type, counted before its item changes the model
    let marks = crate::sheet_view::marks_to_assign(&c.ed)?;
    let rooms = crate::sheet_view::rooms_to_number(&c.ed)?;
    let standard = opt.standard.clone();
    let pens = opt.pens.clone();
    // levels the set gives no plan, named so the person knows why a level has no sheet
    let dropped = match opt.empty_levels || !opt.plans {
        true => vec![],
        false => ddc_io::sheets::levels_without_plan(&c.ed.model).map_err(|e| e.0)?,
    };
    let axes_before = c.ed.model.grids().map(|g| g.len()).unwrap_or(0);
    let live = super::tool_progress::current(&c.tools_now);
    let tell = std::rc::Rc::new(move |done: usize, total: usize| {
        if let Some(p) = &live {
            p.set_total(total as u64);
            p.set(done as u64);
        }
    });
    let added = ddc_io::sheets::counting(tell, || {
        c.add_item(title, why_of(a), PlanOp::DrawingSet(opt, lang), cx.actor)
    })?;
    let axes_added =
        c.ed.model
            .grids()
            .map(|g| g.len())
            .unwrap_or(0)
            .saturating_sub(axes_before);
    // the set already is as asked: nothing to draft, which is the answer
    let unchanged = c.take_back_unchanged(added.0)?;
    let m = &c.ed.model;
    let mut sheets = vec![];
    let mut ids = vec![];
    for (id, _) in m.drawing_set_sheets().map_err(|e| e.to_string())? {
        let s = m.sheet(id).map_err(|e| e.to_string())?;
        ids.push((s.number.clone(), id));
        sheets.push((s.number, s.name, s.paper));
    }
    ids.sort_by(|a, b| natural(&a.0).cmp(&natural(&b.0)));
    let show = ids.first().map(|s| s.1).filter(|_| !unchanged);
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
    match outputs {
        Some(f) if unchanged && f.any() => {
            o.put_own("outputs_skipped", &json!(NO_FILES));
        }
        Some(f) => {
            c.plan.deliver_item = (!unchanged).then_some(added.0);
            super::deliver_tool::put_outputs(&mut c.plan.deliver, f, &mut o);
        }
        None => {}
    }
    o.put("stamp", &stamp.0);
    o.put("stamp_empty", &stamp.1);
    o.put("marks_assigned", &json!(marks));
    // what the set changed in the model itself, for the person to hear of
    if axes_added > 0 && !unchanged {
        o.put("axes_added", &json!(axes_added));
    }
    if rooms > 0 && !unchanged {
        o.put("rooms_numbered", &json!(rooms));
    }
    let left: Vec<String> = sheets_io::left_out(m)
        .map_err(|e| e.0)?
        .into_iter()
        .map(|k| crate::sheet_view::words_in(ddc_ui::Lang::En, &format!("dset.skip.{k}")))
        .collect();
    if !left.is_empty() {
        o.put("not_made", &json!(left));
    }
    if let Some((drawn, rest)) = rooms_past_limit(m)? {
        o.put("enlarged_rooms", &json!({"drawn": drawn, "left_out": rest, "why": "limit of one set, one room per kind and size"}));
    }
    let drawn: Vec<i64> = ids.iter().map(|s| s.1).collect();
    let wrong: Vec<String> = crate::sheet_view::audit_tables(&c.ed, &drawn)?
        .iter()
        .take(LISTED)
        .map(|f| fmt::text(&crate::sheet_view::finding_words(f, ddc_ui::Lang::En)))
        .collect();
    if !wrong.is_empty() {
        o.put("to_fix", &json!(wrong));
    }
    if !dropped.is_empty() {
        let names: Vec<String> = dropped.iter().take(LISTED).map(|n| fmt::text(n)).collect();
        o.put("levels_without_plan", &json!(names));
        o.put(
            "levels_without_plan_why",
            &json!("nothing of the building of their own (empty, only site, or what other levels show); empty_levels: true gives them plans"),
        );
    }
    if !pens.is_empty() {
        o.put("pens", &json!(fmt::text(&pens)));
    }
    let mut papers: Vec<&str> = sheets.iter().map(|s| s.2.as_str()).collect();
    papers.sort_unstable();
    papers.dedup();
    if !papers.is_empty() {
        o.put("paper", &json!(papers.join(", ")));
    }
    let list: Vec<J> = sheets
        .iter()
        .take(LISTED)
        .map(|(n, t, _)| json!(format!("{} {}", fmt::text(n), fmt::text(t))))
        .collect();
    // before the list: a long list is cut, the reminder is not
    o.put("next", &json!(NEXT));
    o.put("list", &J::Array(list));
    let done = o.finish().into();
    c.show_sheet = show;
    Ok(done)
}

/// Wet rooms a construction set draws enlarged and those past its limit; None: nothing left out.
fn rooms_past_limit(m: &ddc_model::Model) -> Result<Option<(usize, usize)>, String> {
    match sheets_io::scope_of(m).map_err(|e| e.0)? {
        Some((Stage::Construction, of)) if of.iter().any(|d| d == sheets_io::DISCIPLINES[0]) => {}
        _ => return Ok(None),
    }
    let levels = sheets_io::set_levels(m).map_err(|e| e.0)?;
    let n = sheets_io::not_enlarged(m, &levels, &|k: &str| {
        crate::sheet_view::words_in(ddc_ui::Lang::En, k)
    })
    .map_err(|e| e.0)?;
    Ok((n.1 > 0).then_some(n))
}

/// Findings listed in a reply of `check_drawings`.
const FOUND: usize = 30;

/// `check_drawings`: the documentation checked against the model; every finding with the tool
/// that fixes it.
pub fn check_drawings(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let all: Vec<(i64, String, String)> =
        c.ed.model
            .sheets()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(id, d)| (id, d.number, d.name))
            .collect();
    let ids = match a["sheet"].is_null() {
        true => vec![],
        false => vec![super::render_req::parse_sheet(&json!({"sheet": a["sheet"]}), &all)?.sheet],
    };
    let ctl = super::tool_progress::begin(&c.tools_now, "check_drawings");
    // Stop sets the turn's flag, Cancel on the card both: the sheets and the kernel watch it
    let tok = ddc_geom::cancel::Token::from_flag(cx.cancel.flag());
    let mut step = |done: usize, total: usize| {
        ctl.set_total(total as u64);
        ctl.set(done as u64);
        !ctl.is_cancelled() && !cx.cancel.is_cancelled()
    };
    let r = ddc_geom::cancel::scope(&tok, || {
        crate::sheet_view::audit_drawings(&c.ed, &ids, ddc_ui::Lang::En, &mut step)
    });
    super::tool_progress::end(&c.tools_now);
    let r = r?;
    let mut o = Out::new(c.max_chars);
    o.put("sheets", &json!(r.sheets));
    o.put("rooms_checked", &json!(r.rooms));
    o.put("openings_checked", &json!(r.openings));
    o.put("findings", &json!(r.findings.len()));
    if r.findings.is_empty() {
        o.put("ok", &json!(true));
    }
    let list: Vec<J> = r
        .findings
        .iter()
        .take(FOUND)
        .map(|f| {
            let what = crate::sheet_view::finding_words(f, ddc_ui::Lang::En);
            json!({"code": f.code, "what": fmt::text(&what), "fix": f.fix()})
        })
        .collect();
    o.put("list", &J::Array(list));
    Ok(o.finish().into())
}

/// The edit a `stamp_template` call asks for; the shape only, `plan_stamp_edit` judges it.
pub fn stamp_edit_of(a: &J) -> Result<ddc_io::sheets::StampEdit, String> {
    use ddc_ai::registry::{CmdError, ErrorCode};
    use ddc_io::sheets::{SheetScope, StampEdit, StampTemplate};
    let bad =
        |k: &str, why: &str| CmdError::wire(ErrorCode::InvalidArgs, format!("args.{k}: {why}"));
    let name = match &a["name"] {
        J::String(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => {
            return Err(bad(
                "name",
                "needs the template name, or iso / gost for the profile's own stamp",
            ))
        }
    };
    let template = match &a["template"] {
        J::Null => None,
        v => Some(StampTemplate::from_json(v).map_err(|e| {
            CmdError::wire(
                ErrorCode::InvalidArgs,
                format!("args.template: {}", ddc_io::sheets::issues_text(&e, None)),
            )
        })?),
    };
    let delete = match &a["delete"] {
        J::Null => false,
        v => v
            .as_bool()
            .ok_or_else(|| bad("delete", "needs true or false"))?,
    };
    let select = match &a["select"] {
        J::Null => None,
        J::String(s) => Some(match s.trim() {
            "all" => SheetScope::All,
            "drawing_set" => SheetScope::DrawingSet,
            "" => return Err(bad("select", "needs all, drawing_set or a sheet set name")),
            set => SheetScope::Set(set.to_string()),
        }),
        _ => return Err(bad("select", "needs all, drawing_set or a sheet set name")),
    };
    Ok(StampEdit {
        name,
        template,
        delete,
        select,
    })
}

/// `stamp_template`: saves, deletes or selects an own title block through the function the
/// editor window calls; refusals name the cell, what came and what is allowed.
pub fn stamp_template(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use ddc_ai::registry::{CmdError, ErrorCode};
    let e = stamp_edit_of(a)?;
    let change = ddc_io::sheets::plan_stamp_edit(&c.ed.model, &e).map_err(|f| {
        let code = if f.is_no_effect() {
            ErrorCode::NoEffect
        } else {
            ErrorCode::InvalidArgs
        };
        CmdError::wire(code, f.text(None))
    })?;
    let title = fmt::text(a["title"].as_str().unwrap_or_default());
    let op = PlanOp::Tool(super::modify_plan::ToolAct::Stamp(e.clone()));
    let added = c.add_item(title, why_of(a), op, cx.actor)?;
    let mut o = Out::new(c.max_chars);
    o.put("item", &json!(added.0));
    o.put("template", &json!(fmt::text(&e.name)));
    o.put("saved", &json!(change.saved));
    o.put("deleted", &json!(change.deleted));
    o.put("sheets", &json!(change.sheets.len()));
    Ok(o.finish().into())
}

/// What the stamp of the set's first sheet holds, and the project cells of the standard it leaves
/// empty: the reply says what is written, not what was asked.
fn stamp_report(m: &ddc_model::Model, standard: &str) -> (J, J) {
    let first = m
        .drawing_set_sheets()
        .ok()
        .and_then(|s| s.first().map(|f| f.0));
    let fields = first
        .and_then(|id| m.sheet(id).ok())
        .map(|s| s.fields)
        .unwrap_or_default();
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
        let std = |ed: &crate::editor::Editor, a: J, ui: &str| {
            options_for(&ed.model, &a, ui).unwrap().0.standard
        };
        for &l in Lang::ALL {
            let want = "iso";
            assert_eq!(std(&ed, json!({}), l.code()), want, "{l:?} interface");
            assert_eq!(
                std(&ed, json!({"language": l.code()}), "ru"),
                want,
                "{l:?} asked"
            );
        }
        assert_eq!(
            std(&ed, json!({"standard": "gost"}), "de"),
            "gost",
            "an asked standard wins"
        );
        assert_eq!(
            std(&ed, json!({"standard": "iso"}), "ru"),
            "iso",
            "an asked standard wins"
        );
        ed.model.set_document_lang(Some("de")).unwrap();
        assert_eq!(
            std(&ed, json!({}), "ru"),
            "iso",
            "the sheet language counts, not the interface"
        );
        ed.model.set_document_lang(Some("ru")).unwrap();
        assert_eq!(std(&ed, json!({}), "en"), "iso");
        assert!(options_for(&ed.model, &json!({"standard": "din"}), "en").is_err());
    }

    #[test]
    fn a_set_without_language_follows_the_document_language() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let lang = |ed: &crate::editor::Editor, a: J| options_for(&ed.model, &a, "en").unwrap().1;
        assert!(lang(&ed, json!({})) == Lang::from_code("en"));
        ed.model.set_document_lang(Some("de")).unwrap();
        assert!(
            lang(&ed, json!({})) == Lang::from_code("de"),
            "the stamp words of the project"
        );
        assert!(
            lang(&ed, json!({"language": "ru"})) == Lang::Ru,
            "an asked language still wins"
        );
    }

    /// Stop in the chat ends the check between two sheets; nothing is left running on the card.
    #[test]
    fn the_check_of_the_drawings_stops_with_the_turn() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        for n in ["A-1", "A-2"] {
            ed.model
                .add_sheet(&ddc_model::SheetDef::new(n, "Plan"))
                .unwrap();
        }
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "check_stop");
        let cancel = ddc_ai::convo::CancelToken::new();
        let cx = CallCx {
            mode: ddc_ai::convo::Mode::Propose,
            cancel: &cancel,
            actor: ddc_ai::convo::ACTOR_CHAT,
            lang: "en",
        };
        assert!(
            check_drawings(run.core_mut(), &json!({}), &cx).is_ok(),
            "runs to its end when nobody stops it"
        );
        cancel.cancel();
        let err = check_drawings(run.core_mut(), &json!({}), &cx)
            .err()
            .expect("stopped");
        assert_eq!(
            err,
            crate::sheet_view::words_in(Lang::En, "dset.audit.stopped")
        );
        assert!(
            run.core_mut().tools_now.lock().unwrap().is_none(),
            "the card shows no step"
        );
    }
}
