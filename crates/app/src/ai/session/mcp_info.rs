// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `project_info`, `journal_read`, `save_project` and the file exports for MCP clients. An export writes one
//! new file into one folder next to the saved project and nothing else: a client never names a path.

use super::mcp_core::reply;
use super::*;
use ddc_ai::mcp::tools as mcp_tools;

/// Entries of one `journal_read` answer when the agent names no limit.
const JOURNAL_PAGE: usize = 50;
/// Envelope JSON longer than this is flagged instead of sent, to keep one answer small.
const JOURNAL_ENVELOPE_MAX: usize = ddc_ai::limits::JOURNAL_ENVELOPE_BYTES.us();

/// Said with an export when the person's editor holds work the .ddc on disk does not.
const UNSAVED: &str = "the project has changes not saved to its file yet: the export has them, the .ddc on disk does not";

/// The only folder an agent's exports go to: `<project stem>.exports` beside the project.
pub(super) fn export_dir(project: &Path) -> Option<PathBuf> {
    let stem = project.file_stem()?.to_str()?;
    Some(project.parent()?.join(format!("{stem}.exports")))
}

/// [`target_with`] for an IFC file.
#[cfg(test)]
fn target_in(dir: &Path, file: &str) -> Result<PathBuf, String> {
    target_with(dir, file, &["ifc"])
}

/// `dir/file` when `file` is one plain name ending in one of `exts`; nothing that could leave `dir`.
pub(super) fn target_with(dir: &Path, file: &str, exts: &[&str]) -> Result<PathBuf, String> {
    let bad = file.is_empty()
        || file.len() > 120
        || file.starts_with('.')
        || file.contains(['/', '\\', ':', '\0'])
        || file.chars().any(char::is_control)
        || file.ends_with([' ', '.']);
    if bad {
        return Err("file must be a plain file name without folders".to_string());
    }
    let ok_ext = Path::new(file)
        .extension()
        .is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)));
    if !ok_ext || file.len() <= 4 {
        let want: Vec<String> = exts.iter().map(|e| format!(".{e}")).collect();
        return Err(format!("file must end in {}", want.join(" or ")));
    }
    Ok(dir.join(file))
}

impl Core {
    /// The saved project file the live editor works on: the folder agent-named relative paths
    /// are read from (None: not saved yet).
    pub(crate) fn project_file(&self) -> Option<PathBuf> {
        self.live_file.clone()
    }

    pub(super) fn project_info(&mut self) -> ToolOutcome {
        let t = match self.ed.model.model_totals() {
            Ok(t) => t,
            Err(e) => return ToolOutcome::error(e.to_string()),
        };
        let levels: Vec<J> = self
            .ed
            .levels()
            .into_iter()
            .map(|l| json!({"id": l.0, "name": l.1, "elevation": super::fmt::num(l.2)}))
            .collect();
        let file = self
            .project_file()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .map_or(J::Null, J::from);
        let units = if self.view.units == Units::Metric {
            "metric"
        } else {
            "imperial"
        };
        let mut counts = json!({
            "walls": t.walls, "doors": t.doors, "windows": t.windows,
            "slabs": t.slabs, "rooms": t.rooms, "curtains": t.curtains,
        });
        // every other counted category, footings included, so no element goes uncounted
        let skip = ["level", "wall", "opening", "slab", "curtain_wall", "room"];
        for (k, n) in ddc_model::category_counts(&self.ed.model) {
            if n > 0 && !skip.contains(&k) {
                counts[k] = json!(n);
            }
        }
        ToolOutcome::ok(reply(&[
            ("file", file),
            ("units", json!(units)),
            ("levels", J::from(levels)),
            ("counts", counts),
        ]))
    }

    /// The edit journal after a seq, oldest first: who, when, title, why and the forward envelope.
    pub(super) fn journal_read(&mut self, args: &J) -> ToolOutcome {
        let after = args["after"].as_i64().unwrap_or(0).max(0);
        let limit = args["limit"]
            .as_u64()
            .unwrap_or(JOURNAL_PAGE as u64)
            .clamp(1, 200) as usize;
        let m = &self.ed.model;
        // one more than asked tells whether a next page exists
        let mut rows = match m.journal_page(after, limit + 1) {
            Ok(r) => r,
            Err(e) => return ToolOutcome::error(e.to_string()),
        };
        let more = rows.len() > limit;
        rows.truncate(limit);
        let mut out = Vec::with_capacity(rows.len());
        for e in &rows {
            let mut j = json!({
                "seq": e.seq, "kind": e.kind, "title": e.title, "why": e.why, "ts": e.ts,
                "actor": e.actor.as_ref().and_then(|a| serde_json::to_value(a).ok()),
            });
            if e.has_src {
                match m
                    .journal_src(e.seq)
                    .ok()
                    .flatten()
                    .and_then(|env| env.to_json().ok())
                {
                    Some(t) if t.len() <= JOURNAL_ENVELOPE_MAX => {
                        j["envelope"] = serde_json::from_str(&t).unwrap_or(J::Null);
                    }
                    Some(_) => j["envelope_too_large"] = json!(true),
                    None => {}
                }
            }
            out.push(j);
        }
        let next = if more {
            rows.last().map_or(J::Null, |e| json!(e.seq))
        } else {
            J::Null
        };
        ToolOutcome::ok(reply(&[("entries", J::from(out)), ("next_after", next)]))
    }

    pub(super) fn export_ifc_tool(&mut self, args: &J) -> ToolOutcome {
        self.export_file(args, "ifc", |c, tmp, file| {
            ddc_io::ifc::export_ifc_file(&c.ed.model, tmp, file, None).map(|_| vec![])
        })
    }

    /// The sheets as one PDF, lengths in the project's display units.
    pub(super) fn export_pdf_tool(&mut self, args: &J) -> ToolOutcome {
        let wanted: Vec<&str> = args["sheets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(J::as_str)
            .collect();
        let ctl = crate::ai::tool_progress::begin(&self.tools_now, mcp_tools::EXPORT_PDF);
        let stop = self.stop.clone();
        let out = self.export_file(args, "pdf", |c, tmp, _| {
            let units = c.project_units();
            sheets_pdf(
                &mut c.ed,
                &wanted,
                units,
                tmp,
                &mut |done: usize, total: usize| {
                    ctl.set_total(total as u64);
                    ctl.set(done as u64);
                    !ctl.is_cancelled() && !stop.is_cancelled()
                },
            )
        });
        crate::ai::tool_progress::end(&self.tools_now);
        out
    }

    fn project_units(&self) -> Units {
        units_of(&self.ed.model, self.view.units)
    }

    /// An .xlsx file in the project's units: the model workbook, one schedule of every level, or
    /// the estimate (its norms are metric).
    pub(super) fn export_xlsx_tool(&mut self, args: &J) -> ToolOutcome {
        let kind = args["kind"]
            .as_str()
            .unwrap_or("workbook")
            .trim()
            .to_lowercase();
        self.export_file(args, "xlsx", |c, tmp, _| {
            let units = c.project_units();
            if let Some(cat) = kind.strip_prefix("schedule:") {
                let which = crate::ai::ui::consent::schedule_cat(cat.trim())
                    .ok_or_else(|| crate::ai::ui::consent::no_schedule(cat.trim()))?;
                let lang = crate::doc_lang::doc_lang(&c.ed.model);
                let tb = crate::schedule::build_all_levels(&mut c.ed, which, [lang])[0].clone();
                if tb.rows.is_empty() {
                    return Err(format!(
                        "the project has no {} to list",
                        super::fmt::text(cat.trim())
                    ));
                }
                let rows: Vec<u32> = (0..tb.rows.len() as u32).collect();
                let cols: Vec<usize> = (0..tb.cols.len()).collect();
                crate::schedule::export_xlsx(&tb, &rows, &cols, units, tmp)?;
                return Ok(vec![]);
            }
            match kind.as_str() {
                "workbook" => {
                    let u = match units {
                        Units::Metric => ddc_io::xlsx::Units::Metric,
                        Units::Imperial => ddc_io::xlsx::Units::Imperial,
                    };
                    ddc_io::xlsx::export_xlsx_units(&c.ed.model, tmp, u).map(|_| vec![])
                }
                "estimate" => {
                    ddc_io::takeoff::write_estimate_xlsx(&c.ed.model, tmp).map(|_| vec![])
                }
                other => Err(format!(
                    "kind {}: use workbook, estimate or schedule:<cat>",
                    super::fmt::text(other)
                )),
            }
        })
    }

    /// Offers the person File > Save on a card: the file would take their own unsaved edits too,
    /// so nothing is written here.
    pub(super) fn save_project_tool(&mut self) -> ToolOutcome {
        let Some(file) = self
            .project_file()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        else {
            return ToolOutcome::ok(reply(&[
                ("status", json!("refused")),
                (
                    "reason",
                    json!(
                        "the project has no file yet: the person saves it once with File > Save as"
                    ),
                ),
            ]));
        };
        self.send(FromWorker::SaveOffer { file });
        ToolOutcome::ok(reply(&[
            ("status", json!("offered")),
            (
                "note",
                json!("nothing saved yet: the person saves the project with the card in the chat"),
            ),
        ]))
    }

    /// One new file named by `args.file` in the exports folder, written by `make`, which answers
    /// what the person should know about it.
    fn export_file(
        &mut self,
        args: &J,
        ext: &str,
        make: impl FnOnce(&mut Self, &Path, &str) -> Result<Vec<String>, String>,
    ) -> ToolOutcome {
        let refuse = |why: &str| {
            ToolOutcome::ok(reply(&[
                ("status", json!("refused")),
                ("reason", json!(why)),
            ]))
        };
        let Some(proj) = self.project_file() else {
            return refuse("save the project first: the export goes into a folder next to it");
        };
        let Some(dir) = export_dir(&proj) else {
            return refuse("no exports folder for this project");
        };
        let file = args["file"].as_str().unwrap_or_default();
        match write_new(&dir, file, ext, |tmp| make(self, tmp, file)) {
            Ok((bytes, notes)) => {
                let mut fields = vec![
                    ("status", json!("exported")),
                    ("file", json!(file)),
                    (
                        "folder",
                        json!(dir.file_name().map(|n| n.to_string_lossy().into_owned())),
                    ),
                    ("bytes", json!(bytes)),
                ];
                if !notes.is_empty() {
                    let shown: Vec<String> = notes
                        .iter()
                        .take(NOTES)
                        .map(|n| super::fmt::text(n))
                        .collect();
                    fields.extend([
                        ("warnings_total", json!(notes.len())),
                        ("warnings", json!(shown)),
                    ]);
                }
                if self.live_unsaved {
                    fields.push(("unsaved_changes", json!(UNSAVED)));
                }
                ToolOutcome::ok(reply(&fields))
            }
            Err(NotWritten::Refused(why)) => refuse(&why),
            Err(NotWritten::Failed(e)) => ToolOutcome::error(format!("export failed: {e}")),
        }
    }
}

#[derive(Debug, PartialEq)]
enum NotWritten {
    /// The name or the folder is no place for the file: nothing was tried.
    Refused(String),
    Failed(String),
}

/// Warnings of one export an answer names; the rest are counted.
const NOTES: usize = 10;

/// The folder of the project `dir` belongs to holds `target` once every link is followed.
fn beside_project(dir: &Path, target: &Path) -> Result<(), NotWritten> {
    let home = dir
        .parent()
        .ok_or_else(|| NotWritten::Refused("no project folder".into()))?;
    crate::ai::sched_tool::stays_inside(home, target).map_err(NotWritten::Refused)
}

/// `dir/file`, written by `make` to a hidden part file that takes the name only when it is whole;
/// a file that is there stays. The answer is its size and what `make` said.
fn write_new<T>(
    dir: &Path,
    file: &str,
    ext: &str,
    make: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<(u64, T), NotWritten> {
    let refused = |why: &str| NotWritten::Refused(why.to_string());
    let target = target_with(dir, file, &[ext]).map_err(NotWritten::Refused)?;
    // the part file keeps the extension: writers choose the format by it
    let tmp = dir.join(format!(".part-{file}"));
    beside_project(dir, &target)?;
    beside_project(dir, &tmp)?;
    if std::fs::create_dir_all(dir).is_err() {
        return Err(refused("the exports folder cannot be created"));
    }
    if target.exists() {
        return Err(refused("a file with this name already exists"));
    }
    let done = make(&tmp).and_then(|said| {
        std::fs::rename(&tmp, &target)
            .map(|_| said)
            .map_err(|e| e.to_string())
    });
    match done {
        Ok(said) => Ok((std::fs::metadata(&target).map_or(0, |m| m.len()), said)),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(NotWritten::Failed(e))
        }
    }
}

/// The display units the project stores, else the ones the editor shows.
fn units_of(model: &ddc_model::Model, shown: Units) -> Units {
    let stored = model.display_units().ok().flatten();
    stored.and_then(|u| Units::of_key(&u)).unwrap_or(shown)
}

/// Prints the sheets numbered `wanted` (empty: all) into the PDF `out` in `units`; answers what the
/// print warns of. `going(done, total)` answers false to stop between two sheets.
fn sheets_pdf(
    ed: &mut Editor,
    wanted: &[&str],
    units: Units,
    out: &Path,
    going: &mut dyn FnMut(usize, usize) -> bool,
) -> Result<Vec<String>, String> {
    let all = ed.model.sheets().map_err(|e| e.to_string())?;
    if all.is_empty() {
        return Err(
            "the project has no sheets: make a drawing set first (create_drawing_set)".into(),
        );
    }
    let mut ids = vec![];
    for w in wanted {
        let Some((id, _)) = all
            .iter()
            .find(|(_, d)| d.number.trim().eq_ignore_ascii_case(w.trim()))
        else {
            let have: Vec<&str> = all
                .iter()
                .take(20)
                .map(|(_, d)| d.number.as_str())
                .collect();
            return Err(format!(
                "no sheet {}; sheets: {}",
                super::fmt::text(w),
                have.join(", ")
            ));
        };
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    if wanted.is_empty() {
        ids = all.iter().map(|s| s.0).collect();
    }
    if !going(0, ids.len()) {
        return Err("cancelled".into());
    }
    let own = ed.tool.units;
    ed.set_units(units);
    let mut run =
        crate::sheet_view::PrintRun::start(ed, &crate::sheet_view::Print::new(None), &ids, out);
    while !run.step(ed) {
        if !going((run.fraction() * ids.len() as f32) as usize, ids.len()) {
            run.cancel();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let done = run.finish(false);
    ed.set_units(own);
    // the texts of the print name the part file by its full path
    let (full, name) = (
        out.display().to_string(),
        out.file_name().map(|n| n.to_string_lossy().into_owned()),
    );
    let short = |s: &String| {
        s.replace(
            &full,
            name.as_deref()
                .unwrap_or("file")
                .trim_start_matches(".part-"),
        )
    };
    if done.cancelled {
        return Err("cancelled".into());
    }
    if !done.failures.is_empty() {
        return Err(done
            .failures
            .iter()
            .take(NOTES)
            .map(short)
            .collect::<Vec<_>>()
            .join("; "));
    }
    if done.files == 0 || !out.is_file() {
        return Err("no sheet was printed".into());
    }
    Ok(done.warnings.iter().map(short).collect())
}

impl Core {
    /// Writes the analytical energy model into the exports folder: gbXML for `.gbxml` and `.xml`,
    /// an EnergyPlus input file for `.idf`. The model is only read.
    pub(super) fn export_energy_tool(&mut self, args: &J) -> ToolOutcome {
        let refuse = |why: &str| {
            ToolOutcome::ok(reply(&[
                ("status", json!("refused")),
                ("reason", json!(why)),
            ]))
        };
        let Some(proj) = self.project_file() else {
            return refuse("save the project first: the export goes into a folder next to it");
        };
        let Some(dir) = export_dir(&proj) else {
            return refuse("no exports folder for this project");
        };
        let file = args["file"].as_str().unwrap_or_default();
        let target = match target_with(&dir, file, &["gbxml", "xml", "idf"]) {
            Ok(t) => t,
            Err(e) => return refuse(&e),
        };
        let idf = target
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("idf"));
        let made = if idf {
            ddc_io::energy::export_idf(&self.ed.model)
        } else {
            ddc_io::energy::export_gbxml(&self.ed.model)
        };
        let (text, model) = match made {
            Ok(x) => x,
            Err(e) => return refuse(&e),
        };
        if let Err(NotWritten::Refused(why) | NotWritten::Failed(why)) =
            beside_project(&dir, &target)
        {
            return refuse(&why);
        }
        if std::fs::create_dir_all(&dir).is_err() {
            return refuse("the exports folder cannot be created");
        }
        if target.exists() {
            return refuse("a file with this name already exists");
        }
        if let Err(e) = ddc_io::fsutil::replace_durably_bytes(&target, text.as_bytes()) {
            return ToolOutcome::error(format!("export failed: {e}"));
        }
        let s = model.summary();
        let notes: Vec<&String> = model.warnings.iter().take(10).collect();
        let mut fields = vec![
            ("status", json!("exported")),
            ("file", json!(file)),
            (
                "format",
                json!(if idf {
                    "EnergyPlus 24.2 IDF"
                } else {
                    "gbXML 7.03"
                }),
            ),
            (
                "folder",
                json!(dir.file_name().map(|n| n.to_string_lossy().into_owned())),
            ),
            ("bytes", json!(text.len())),
            ("spaces", json!(s.spaces)),
            ("zones", json!(s.zones)),
            ("surfaces", json!(s.surfaces)),
            ("openings", json!(s.openings)),
            ("constructions", json!(s.constructions)),
            (
                "floor_area_m2",
                json!((s.floor_area * 100.0).round() / 100.0),
            ),
            ("notes", json!(notes)),
        ];
        if self.live_unsaved {
            fields.push(("unsaved_changes", json!(UNSAVED)));
        }
        ToolOutcome::ok(reply(&fields))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_ifc_name_stays_inside_the_folder() {
        let d = Path::new("proj.exports");
        assert_eq!(target_in(d, "a.ifc").unwrap(), d.join("a.ifc"));
        assert_eq!(
            target_in(d, "Model v2.IFC").unwrap(),
            d.join("Model v2.IFC")
        );
        for bad in [
            "",
            "../x.ifc",
            "a/b.ifc",
            "a\\b.ifc",
            "..\\x.ifc",
            "/etc/x.ifc",
            "C:\\x.ifc",
            "C:x.ifc",
            ".hidden.ifc",
            "x.txt",
            "x",
            ".ifc",
            "x.ifc.",
            "x.ifc ",
            "a\nb.ifc",
            "..",
            "con:.ifc",
        ] {
            assert!(target_in(d, bad).is_err(), "{bad:?}");
        }
        assert!(target_in(d, &format!("{}.ifc", "a".repeat(130))).is_err());
    }

    #[test]
    fn an_energy_file_is_a_plain_name_with_one_of_its_extensions() {
        let d = Path::new("proj.exports");
        let ok = |f: &str| target_with(d, f, &["gbxml", "xml", "idf"]).is_ok();
        assert!(ok("a.gbxml") && ok("a.XML") && ok("Haus 1.idf"));
        for bad in [
            "a.ifc", "../a.idf", "a/b.xml", ".idf", "idf", "a.idf ", "a.txt", "C:a.xml",
        ] {
            assert!(!ok(bad), "{bad:?}");
        }
        assert_eq!(
            target_with(d, "a.ifc", &["gbxml", "idf"]).unwrap_err(),
            "file must end in .gbxml or .idf"
        );
    }

    #[test]
    fn other_kinds_keep_to_their_own_extension() {
        let d = Path::new("proj.exports");
        assert_eq!(
            target_with(d, "Set.PDF", &["pdf"]).unwrap(),
            d.join("Set.PDF")
        );
        assert_eq!(
            target_with(d, "t.xlsx", &["xlsx"]).unwrap(),
            d.join("t.xlsx")
        );
        for (f, e) in [
            ("a.ifc", "pdf"),
            (".pdf", "pdf"),
            ("../a.pdf", "pdf"),
            ("a.pdf", "xlsx"),
            ("a/b.xlsx", "xlsx"),
        ] {
            assert!(target_with(d, f, &[e]).is_err(), "{f}");
        }
    }

    fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc_mcp_export_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn names_in(d: &Path) -> Vec<String> {
        std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_sheets_land_in_one_whole_pdf_that_replaces_nothing() {
        let mut ed = Editor::new_in_memory().unwrap();
        let d = folder("pdf");
        // the project stores feet and inches while the editor shows metres
        ed.model.set_display_units("imperial").unwrap();
        let print = |ed: &mut Editor, file: &str, sheets: &[&str], go: bool| {
            let units = units_of(&ed.model, ed.tool.units);
            assert_eq!(units, Units::Imperial, "the stored units win");
            write_new(&d, file, "pdf", |tmp| {
                sheets_pdf(ed, sheets, units, tmp, &mut |_, _| go)
            })
        };
        let e = print(&mut ed, "set.pdf", &[], true).unwrap_err();
        assert!(
            matches!(&e, NotWritten::Failed(t) if t.contains("no sheets")),
            "{e:?}"
        );
        for n in ["A-101", "A-102"] {
            ed.model
                .add_sheet(&ddc_model::SheetDef::new(n, "Plan"))
                .unwrap();
        }
        assert!(print(&mut ed, "set.pdf", &[], true).unwrap().0 > 0);
        assert_eq!(
            ed.tool.units,
            Units::Metric,
            "the person's units are left alone"
        );
        let whole = std::fs::read(d.join("set.pdf")).unwrap();
        assert!(whole.starts_with(b"%PDF"));
        let again = print(&mut ed, "set.pdf", &["a-102"], true);
        assert!(matches!(again, Err(NotWritten::Refused(_))), "{again:?}");
        assert_eq!(std::fs::read(d.join("set.pdf")).unwrap(), whole);
        let e = print(&mut ed, "one.pdf", &["A-900"], true).unwrap_err();
        assert!(
            matches!(&e, NotWritten::Failed(t) if t.contains("A-101, A-102")),
            "{e:?}"
        );
        let e = print(&mut ed, "one.pdf", &[], false).unwrap_err();
        assert_eq!(e, NotWritten::Failed("cancelled".into()));
        assert!(print(&mut ed, "one.pdf", &["a-102"], true).is_ok());
        let mut have = names_in(&d);
        have.sort();
        assert_eq!(have, ["one.pdf", "set.pdf"], "no part file is left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_print_warning_keeps_the_pdf_and_is_answered() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut sheet = ddc_model::SheetDef::new("A-101", "Plan");
        sheet.fields.insert("stamp_template".into(), "gone".into());
        ed.model.add_sheet(&sheet).unwrap();
        let d = folder("warned");
        let out = write_new(&d, "w.pdf", "pdf", |tmp| {
            sheets_pdf(&mut ed, &[], Units::Metric, tmp, &mut |_, _| true)
        });
        let (bytes, warnings) = out.unwrap();
        assert!(bytes > 0 && d.join("w.pdf").is_file());
        assert!(warnings.iter().any(|w| w.contains("gone")), "{warnings:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_exports_folder_that_is_a_link_outside_is_refused() {
        let root = folder("link");
        let (home, away) = (root.join("home"), root.join("away"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&away).unwrap();
        let exports = home.join("p.exports");
        crate::ai::sched_tool::link_dir(&away, &exports);
        let e = write_new(&exports, "a.pdf", "pdf", |tmp| {
            std::fs::write(tmp, b"x").map_err(|e| e.to_string())
        });
        assert!(matches!(e, Err(NotWritten::Refused(_))), "{e:?}");
        assert!(names_in(&away).is_empty(), "nothing is written outside");
        crate::ai::sched_tool::unlink_dir(&exports);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_folder_sits_beside_the_project() {
        let p = Path::new("work").join("House.ddc");
        assert_eq!(
            export_dir(&p).unwrap(),
            Path::new("work").join("House.exports")
        );
        assert!(export_dir(Path::new("")).is_none());
    }
}
