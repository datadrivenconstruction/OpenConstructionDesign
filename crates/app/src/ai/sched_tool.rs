// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_schedule`: the assistant lays a schedule out (columns, groups, sort, filters) and
//! the person opens it as a schedule view of the project, or saves it to XLSX, from the chat
//! card. The tool itself writes nothing; Open stores the view (one undo step) through the same
//! function as the table's "Save as schedule".

use super::fmt::{self, Out};
use super::session::{Core, Done, FromWorker};
use crate::schedule::ui::preset::Preset;
use crate::schedule::{self, Table};
use ddc_ai::CallCx;
use serde_json::{json, Value as J};

const MAX_COLS: usize = ddc_ai::limits::SCHED_COLS.us();
const MAX_GROUPS: usize = ddc_ai::limits::SCHED_GROUPS.us();
/// Group headings named in the reply: the rest are counted.
const MAX_HEADS: usize = ddc_ai::limits::SCHED_HEADS.us();

/// What the card keeps of a made schedule.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub preset: Preset,
    /// Category word the person sees on the card.
    pub cat: String,
    pub title: String,
    /// Rows left after the filters.
    pub rows: usize,
}

/// What an export offer carries beyond the plain columns: a laid-out schedule and a file name.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ExportOpts {
    /// Groups, sort and column filters of the schedule the file shows.
    pub preset: Option<Preset>,
    /// Relative to the project's folder; written when the person confirms the card.
    pub path: Option<String>,
    pub title: String,
}

/// The `path` argument: a relative .xlsx name inside the project's folder.
pub fn export_path(a: &J) -> Result<Option<String>, String> {
    export_path_ext(a, "xlsx")
}

/// The same for a file of another type.
pub fn export_path_ext(a: &J, ext: &str) -> Result<Option<String>, String> {
    let Some(p) = a["path"].as_str() else {
        return Ok(None);
    };
    let p = p.trim().replace('\\', "/");
    let rel = p.strip_prefix("./").unwrap_or(&p);
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains(':')
        || rel.split('/').any(|s| s.is_empty() || s == "..")
    {
        return Err(
            "path must be a relative file name inside the project's folder, no .. and no drive"
                .to_string(),
        );
    }
    if !rel.to_lowercase().ends_with(&format!(".{ext}")) {
        return Err(format!("path must end with .{ext}"));
    }
    Ok(Some(rel.to_string()))
}

/// Where a relative export path lands: next to the project file.
pub fn project_file(project: Option<&str>, rel: &str) -> Result<std::path::PathBuf, String> {
    let dir = project
        .and_then(|p| std::path::Path::new(p).parent())
        .ok_or("save the project first: the file goes into the project's folder")?;
    Ok(dir.join(rel))
}

/// `file` read through every link and junction on its way lies in the folder `home`; checked
/// before a folder is made or a byte is written. The part that does not exist yet has no links.
pub fn stays_inside(home: &std::path::Path, file: &std::path::Path) -> Result<(), String> {
    const OUTSIDE: &str = "the path leads outside the project's folder through a link";
    let home = std::fs::canonicalize(home).map_err(|e| format!("no project folder: {e}"))?;
    let real = file
        .ancestors()
        .find(|p| std::fs::symlink_metadata(p).is_ok())
        .and_then(|p| std::fs::canonicalize(p).ok());
    match real.is_some_and(|p| p.starts_with(&home)) {
        true => Ok(()),
        false => Err(OUTSIDE.to_string()),
    }
}

/// The file a confirmed card writes: `rel` in the project's folder, its own folder made.
pub fn card_file(project: Option<&str>, rel: &str) -> Result<std::path::PathBuf, String> {
    let f = project_file(project, rel)?;
    let home = project
        .and_then(|p| std::path::Path::new(p).parent())
        .ok_or("no project folder")?;
    stays_inside(home, &f)?;
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    Ok(f)
}

fn unknown(what: &str, name: &str, tb: &Table) -> String {
    let e = super::ui::consent::unknown_names(what, &[name], tb);
    if !LEVEL_WORDS.contains(&name.trim().to_lowercase().as_str()) {
        return e;
    }
    format!("{e}; a schedule has no level column: leave it out, or read totals of every level with quantities and group_by level")
}

const COUNT_WORDS: [&str; 5] = ["count", "qty", "quantity", "number", "pcs"];

const LEVEL_WORDS: [&str; 5] = ["level", "levels", "lvl", "storey", "story"];

/// Resolves `a` against the tables of both languages: column names are keys or titles.
pub fn preset_of(en: &Table, ru: &Table, a: &J) -> Result<Preset, String> {
    let tbs = [en, ru];
    let key = |what: &str, name: &str| -> Result<String, String> {
        super::ui::consent::find_col(&tbs, name)
            .map(|j| en.cols[j].key.clone())
            .ok_or_else(|| unknown(what, name, en))
    };
    let names = |k: &str| -> Vec<String> {
        a[k].as_array()
            .map(|v| {
                v.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut columns = vec![];
    let grouped = !names("group_by").is_empty() || a["classification"].is_string();
    for n in names("columns").iter().take(MAX_COLS) {
        let word = n.trim().to_lowercase();
        if COUNT_WORDS.contains(&word.as_str()) && super::ui::consent::find_col(&tbs, n).is_none() {
            // each group's header carries its row count; without groups there is none to show
            if grouped {
                continue;
            }
            return Err(format!(
                "{n}: a schedule counts rows per group: give group_by (type) and leave {n} out"
            ));
        }
        columns.push(key("column", n)?);
    }
    let mut group = vec![];
    // one click of the schedule's groups menu: the codes of a classification system, outermost
    if let Some(sys) = a["classification"].as_str() {
        group.push(schedule::extra::classification_col(&en.cols, sys)?);
    }
    for n in names("group_by").iter().take(MAX_GROUPS) {
        let k = key("group column", n)?;
        if !group.contains(&k) {
            group.push(k);
        }
    }
    // a group column that is not shown would leave headings without their values
    for g in &group {
        if !columns.is_empty() && !columns.contains(g) {
            columns.push(g.clone());
        }
    }
    let sort = match &a["sort"] {
        J::Null => None,
        s => {
            let col = s["col"].as_str().ok_or("sort.col must be text")?;
            Some((key("sort column", col)?, s["desc"].as_bool() != Some(true)))
        }
    };
    let mut filters = vec![];
    match &a["filters"] {
        J::Null => {}
        J::Object(o) => {
            for (col, text) in o {
                let t = text.as_str().ok_or("a filter is text")?;
                filters.push((key("filter column", col)?, fmt::text(t)));
            }
        }
        _ => return Err("filters must be an object of column to filter text".to_string()),
    }
    let subtotals = a["subtotals"].as_bool().unwrap_or(!group.is_empty());
    let word = a["cat"].as_str().unwrap_or_default();
    let cat = super::ui::consent::schedule_cat(word)
        .ok_or_else(|| super::ui::consent::no_schedule(word))?;
    Ok(Preset {
        cat,
        columns,
        group,
        sort,
        filters,
        subtotals,
    })
}

pub fn create_schedule(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let word = a["cat"].as_str().ok_or("cat must be text")?;
    let cat = super::ui::consent::schedule_cat(word)
        .ok_or_else(|| super::ui::consent::no_schedule(word))?;
    let (en, ru) = schedule::build_pair(&c.ed, cat);
    let preset = preset_of(&en, &ru, a)?;
    let units = c.ed.tool.units;
    let laid = preset.lay(&en, units);
    let rows = laid.ord.len();
    let totals = schedule::totals(&en, &laid.ord);
    let aggs = schedule::aggs(&en, &laid.ord);
    let stats = |col: &schedule::Col, a: &schedule::Agg| {
        json!({"count": a.count,
            "min": fmt::num(schedule::export_num(a.min, col.kind, units)),
            "max": fmt::num(schedule::export_num(a.max, col.kind, units))})
    };
    let sums: Vec<J> = laid
        .cols
        .iter()
        .filter_map(|&j| {
            let col = &en.cols[j];
            let sum = totals.get(j).copied().flatten();
            let a = aggs.get(j).copied().flatten().filter(|a| a.count > 0);
            if sum.is_none() && a.is_none() {
                return None;
            }
            let mut o = json!({"col": col.key, "header": schedule::header(col, units)});
            if let Some(x) = sum {
                o["total"] = json!(fmt::num(schedule::export_num(x, col.kind, units)));
                // a blank cell is skipped by the sum: the total then covers only the rows that have a value
                let blank: Vec<i64> = laid
                    .ord
                    .iter()
                    .map(|&i| &en.rows[i as usize])
                    .filter(|r| matches!(&r.vals[j], schedule::Val::T(t) if !t.starts_with('#')))
                    .map(|r| r.id)
                    .collect();
                if !blank.is_empty() {
                    let n = laid.ord.len();
                    o["partial"] = json!(format!(
                        "partial: {} of {} rows have a value; the total leaves out the others",
                        n - blank.len(),
                        n
                    ));
                    o["rows_without_value"] = json!(blank.iter().take(20).collect::<Vec<_>>());
                }
            }
            if let Some(a) = &a {
                o["stats"] = stats(col, a);
            }
            Some(o)
        })
        .collect();
    let heads: Vec<J> = laid
        .lines
        .iter()
        .filter_map(|l| match l {
            schedule::group::Line::Head { depth, text, n } => {
                Some(json!({"depth": depth, "group": fmt::text(text), "rows": n}))
            }
            _ => None,
        })
        .collect();
    if en.rows.is_empty() {
        if let Some(h) = super::tools_read::unplaced_rooms_hint(c, word) {
            let mut o = Out::new(c.max_chars);
            o.put("status", &json!("empty"));
            o.put("hint", &h);
            return Ok(o.finish().into());
        }
    }
    let made = Made {
        preset: preset.clone(),
        cat: word.to_string(),
        title: fmt::text(a["title"].as_str().unwrap_or_default()),
        rows,
    };
    c.send(FromWorker::ScheduleMade(Box::new(made)));
    let mut o = Out::new(c.max_chars);
    let scope = level_scope(&c.ed, cat, en.rows.len());
    o.put("status", &json!("ready"));
    o.put("rows", &json!(rows));
    o.put("of", &json!(en.rows.len()));
    o.put("scope", &scope);
    // the wall table has two face areas; the reply says which one a total is
    if cat == schedule::Cat::Walls
        && (preset.columns.is_empty() || preset.columns.iter().any(|k| k == "side"))
    {
        o.put("note", &json!("side is the gross face (length x height); net is the face less its openings: quote net for finishes and say which one a figure is"));
    }
    o.put("group_by", &json!(preset.group));
    o.put("groups", &json!(heads.len()));
    // a heading reads "Column: value", about as long as 25 label characters
    o.list_capped("group_list", &heads, MAX_HEADS * 25);
    o.list("totals", &sums);
    Ok(o.finish().into())
}

/// What a schedule card covers: the schedule panel shows one level, the current one. The rows of
/// every level are counted too, so a reply never passes one level's count off as the model's.
fn level_scope(ed: &crate::editor::Editor, cat: schedule::Cat, here: usize) -> J {
    use schedule::Cat as C;
    let name = |id: i64| {
        ed.levels()
            .into_iter()
            .find(|l| l.0 == id)
            .map(|l| fmt::text(&l.1))
            .unwrap_or_else(|| id.to_string())
    };
    let mut o = json!({"covers": "level", "level": name(ed.level)});
    // The editor caches the current level only, so the other levels are counted in the model.
    let sql = match cat {
        C::Walls => "SELECT level, COUNT(*) FROM wall GROUP BY level",
        C::Doors => "SELECT w.level, COUNT(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE o.kind='door' GROUP BY w.level",
        C::Windows => "SELECT w.level, COUNT(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE o.kind='window' GROUP BY w.level",
        C::Slabs => "SELECT level, COUNT(*) FROM slab GROUP BY level",
        C::Rooms => "SELECT level, COUNT(*) FROM room GROUP BY level",
        _ => {
            o["note"] = json!("this schedule lists the current level only, as the schedule panel does; other levels are not counted here, read them with schedule (same cat)");
            return o;
        }
    };
    let per: Vec<(i64, usize)> = ed
        .model
        .sql()
        .prepare(sql)
        .and_then(|mut st| {
            st.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))?
                .collect()
        })
        .unwrap_or_default();
    let all = per.iter().map(|p| p.1).sum::<usize>().max(here);
    o["in_model"] = json!(all);
    if all > here {
        o["by_level"] = J::Object(per.iter().map(|(l, n)| (name(*l), json!(n))).collect());
        o["note"] = json!(format!(
            "this schedule lists the current level only ({here} of {all} in the model), as the schedule panel does; say so, or read every level with schedule (same cat), or switch level and call create_schedule again"
        ));
    }
    o
}

/// A folder link as a user can make it: a junction needs no rights on Windows.
#[cfg(test)]
pub(crate) fn link_dir(target: &std::path::Path, link: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// Removes the link alone, never what it leads to.
#[cfg(test)]
pub(crate) fn unlink_dir(link: &std::path::Path) {
    #[cfg(unix)]
    let _ = std::fs::remove_file(link);
    #[cfg(windows)]
    let _ = std::fs::remove_dir(link);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> (Table, Table) {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        crate::schedule::test_room(&mut ed);
        (
            schedule::build_in(&ed, schedule::Cat::Walls, false),
            schedule::build_in(&ed, schedule::Cat::Walls, true),
        )
    }

    #[test]
    fn res_schedule_area_of_walls_is_the_side_face() {
        let (en, ru) = tables();
        for word in ["area", "Area"] {
            let a = json!({"cat": "wall", "columns": ["type", "len", word], "group_by": ["type"]});
            assert_eq!(
                preset_of(&en, &ru, &a).unwrap().columns,
                ["type", "len", "side"]
            );
        }
        // a table with its own area column keeps it, and one without either still refuses
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let table = |cat, ru| schedule::build_in(&ed, cat, ru);
        let (en, ru) = (
            table(schedule::Cat::Roofs, false),
            table(schedule::Cat::Roofs, true),
        );
        let a = json!({"cat": "roof", "columns": ["area"]});
        assert_eq!(preset_of(&en, &ru, &a).unwrap().columns, ["area"]);
        let (en, ru) = (
            table(schedule::Cat::Curtains, false),
            table(schedule::Cat::Curtains, true),
        );
        let e = preset_of(&en, &ru, &json!({"cat": "curtain", "columns": ["area"]})).unwrap_err();
        assert!(e.contains("unknown column: area"), "{e}");
    }

    #[test]
    fn a_count_column_is_the_group_count() {
        // UQ qty_export: columns [type, count, length, area, volume] was refused for count
        let (en, ru) = tables();
        let a = json!({"cat": "wall", "columns": ["type", "count", "length", "area", "volume"], "group_by": ["type"]});
        assert_eq!(
            preset_of(&en, &ru, &a).unwrap().columns,
            ["type", "len", "side", "vol"]
        );
        let e = preset_of(
            &en,
            &ru,
            &json!({"cat": "wall", "columns": ["type", "count"]}),
        )
        .unwrap_err();
        assert!(e.contains("group_by"), "{e}");
    }

    #[test]
    fn export_path_stays_inside_the_project_folder() {
        let p = |t: &str| export_path(&json!({"path": t}));
        assert_eq!(
            p("out/walls.xlsx").unwrap().as_deref(),
            Some("out/walls.xlsx")
        );
        assert_eq!(p(".\\walls.XLSX").unwrap().as_deref(), Some("walls.XLSX"));
        for bad in [
            "../x.xlsx",
            "/etc/x.xlsx",
            "C:/x.xlsx",
            "a/../../x.xlsx",
            "x.csv",
            "",
            "\\\\host\\share\\x.xlsx",
            "//host/share/x.xlsx",
        ] {
            assert!(p(bad).is_err(), "{bad}");
        }
        assert_eq!(export_path(&json!({})).unwrap(), None);
        assert!(project_file(None, "a.xlsx").is_err());
        let f = project_file(Some("/proj/m.ddc"), "out/a.xlsx").unwrap();
        assert!(f.ends_with("out/a.xlsx") && f.starts_with("/proj"), "{f:?}");
    }

    #[test]
    fn a_link_out_of_the_project_folder_is_refused() {
        let root = std::env::temp_dir().join(format!("ddc_card_link_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (home, away) = (root.join("home"), root.join("away"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&away).unwrap();
        link_dir(&away, &home.join("out"));
        let db = home.join("m.ddc").to_string_lossy().into_owned();
        let e = card_file(Some(&db), "out/new/a.xlsx").unwrap_err();
        assert!(e.contains("through a link"), "{e}");
        assert!(!away.join("new").exists(), "no folder is made outside");
        assert!(card_file(Some(&db), "in/a.xlsx").is_ok());
        unlink_dir(&home.join("out"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_resolve_to_keys_in_either_language() {
        let (en, ru) = tables();
        let title_ru = ru
            .cols
            .iter()
            .find(|c| c.key == "type")
            .unwrap()
            .title
            .clone();
        let a = json!({
            "cat": "wall",
            "columns": ["id", title_ru, "Vol"],
            "group_by": ["type", "type"],
            "sort": {"col": "len", "desc": true},
            "filters": {"h": ">=2"}
        });
        let p = preset_of(&en, &ru, &a).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.columns, vec!["id", "type", "vol"]);
        assert_eq!(p.group, vec!["type"], "a repeated level is dropped");
        assert_eq!(p.sort, Some(("len".to_string(), false)));
        assert_eq!(p.filters, vec![("h".to_string(), ">=2".to_string())]);
        assert!(
            p.subtotals,
            "groups come with subtotals unless asked otherwise"
        );
    }

    #[test]
    fn the_group_column_is_shown_and_unknown_names_list_the_keys() {
        let (en, ru) = tables();
        let a = json!({"cat": "wall", "columns": ["id"], "group_by": ["type"]});
        let p = preset_of(&en, &ru, &a).unwrap();
        assert_eq!(p.columns, vec!["id", "type"]);
        let bad = json!({"cat": "wall", "group_by": ["nope"]});
        let e = preset_of(&en, &ru, &bad).unwrap_err();
        assert!(
            e.contains("nope") && e.contains("valid keys") && e.contains("type"),
            "{e}"
        );
        assert!(!e.contains("group_by level"), "{e}");
        let bad = json!({"cat": "wall", "filters": {"zzz": "1"}});
        assert!(preset_of(&en, &ru, &bad).is_err());
        let bad = json!({"cat": "wall", "filters": ["x"]});
        assert!(preset_of(&en, &ru, &bad).is_err());
        let bad = json!({"cat": "nothing"});
        assert!(preset_of(&en, &ru, &bad).is_err());
    }

    #[test]
    fn rejected_level_column_names_the_tool_that_groups_by_level() {
        let (en, ru) = tables();
        for a in [
            json!({"cat": "wall", "columns": ["id", "level"]}),
            json!({"cat": "wall", "group_by": ["Storey"]}),
        ] {
            let e = preset_of(&en, &ru, &a).unwrap_err();
            assert!(
                e.contains("valid keys") && e.contains("quantities and group_by level"),
                "{e}"
            );
        }
    }

    #[test]
    fn at_most_three_group_levels_and_no_more_than_the_column_cap() {
        let (en, ru) = tables();
        let keys: Vec<&str> = en.cols.iter().map(|c| c.key.as_str()).collect();
        let a = json!({"cat": "wall", "group_by": keys});
        let p = preset_of(&en, &ru, &a).unwrap();
        assert_eq!(p.group.len(), MAX_GROUPS);
    }
}
