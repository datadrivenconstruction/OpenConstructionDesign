// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `project_info`, `journal_read` and `export_ifc` for MCP clients. The export writes a new file into one folder
//! next to the saved project and nothing else: a client never names a path.

use super::mcp_core::reply;
use super::*;
use ddc_ai::mcp::tools as mcp_tools;
use std::sync::Mutex;

static PROJECT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Entries of one `journal_read` answer when the agent names no limit.
const JOURNAL_PAGE: usize = 50;
/// Envelope JSON longer than this is flagged instead of sent, to keep one answer small.
const JOURNAL_ENVELOPE_MAX: usize = ddc_ai::limits::JOURNAL_ENVELOPE_BYTES.us();

/// The saved project file the live editor works on (None: not saved yet). Called every frame,
/// so it writes only when the path moved (Save As, New, Open).
pub(super) fn set_project(p: Option<&Path>) {
    if let Ok(mut g) = PROJECT.lock() {
        if g.as_deref() != p {
            *g = p.map(Path::to_path_buf);
        }
    }
}

fn project() -> Option<PathBuf> {
    PROJECT.lock().ok().and_then(|g| g.clone())
}

/// The only folder an agent may write IFC files to: `<project stem>.exports` beside the project.
pub(super) fn export_dir(project: &Path) -> Option<PathBuf> {
    let stem = project.file_stem()?.to_str()?;
    Some(project.parent()?.join(format!("{stem}.exports")))
}

/// `dir/file` when `file` is one plain name ending in .ifc; nothing that could leave `dir`.
pub(super) fn target_in(dir: &Path, file: &str) -> Result<PathBuf, String> {
    target_ext(dir, file, "ifc")
}

/// [`target_in`] for another extension.
pub(super) fn target_ext(dir: &Path, file: &str, ext: &str) -> Result<PathBuf, String> {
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
        .is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if !ok_ext || file.len() <= ext.len() + 1 {
        return Err(format!("file must end in .{ext}"));
    }
    Ok(dir.join(file))
}

impl Core {
    /// The saved project file the live editor works on: the folder agent-named relative paths
    /// are read from (None: not saved yet).
    pub(crate) fn project_file(&self) -> Option<PathBuf> {
        project()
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
        let file = project()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .map_or(J::Null, J::from);
        let units = if self.view.units == Units::Metric { "metric" } else { "imperial" };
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
        let limit = args["limit"].as_u64().unwrap_or(JOURNAL_PAGE as u64).clamp(1, 200) as usize;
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
                match m.journal_src(e.seq).ok().flatten().and_then(|env| env.to_json().ok()) {
                    Some(t) if t.len() <= JOURNAL_ENVELOPE_MAX => {
                        j["envelope"] = serde_json::from_str(&t).unwrap_or(J::Null);
                    }
                    Some(_) => j["envelope_too_large"] = json!(true),
                    None => {}
                }
            }
            out.push(j);
        }
        let next = if more { rows.last().map_or(J::Null, |e| json!(e.seq)) } else { J::Null };
        ToolOutcome::ok(reply(&[("entries", J::from(out)), ("next_after", next)]))
    }

    pub(super) fn export_ifc_tool(&mut self, args: &J) -> ToolOutcome {
        self.export_file(args, "ifc", |c, tmp, file| {
            ddc_io::ifc::export_ifc_file(&c.ed.model, tmp, file, None).map(|_| vec![])
        })
    }

    /// The sheets as one PDF, lengths in the editor's display units.
    pub(super) fn export_pdf_tool(&mut self, args: &J) -> ToolOutcome {
        self.export_file(args, "pdf", |c, tmp, _| {
            let all = c.ed.model.sheets().map_err(|e| e.to_string())?;
            if all.is_empty() {
                return Err("the project has no sheets: make a drawing set first (create_drawing_set)".into());
            }
            let mut ids = vec![];
            let wanted: Vec<&str> = args["sheets"].as_array().into_iter().flatten().filter_map(J::as_str).collect();
            for w in &wanted {
                let hit = all.iter().find(|(_, d)| d.number.trim().eq_ignore_ascii_case(w.trim()));
                let Some((id, _)) = hit else {
                    let have: Vec<&str> = all.iter().take(20).map(|(_, d)| d.number.as_str()).collect();
                    return Err(format!("no sheet {}; sheets: {}", super::fmt::text(w), have.join(", ")));
                };
                if !ids.contains(id) {
                    ids.push(*id);
                }
            }
            if wanted.is_empty() {
                ids = all.iter().map(|s| s.0).collect();
            }
            let p = crate::sheet_view::Print::new(None);
            let done = crate::headless_file::print_run(&c.ed, &p, &ids, tmp);
            if !done.clean || done.files == 0 {
                return Err(done.report);
            }
            Ok(vec![])
        })
    }

    /// An .xlsx file: the model workbook, the estimate, or one schedule of every level.
    pub(super) fn export_xlsx_tool(&mut self, args: &J) -> ToolOutcome {
        let kind = args["kind"].as_str().unwrap_or("workbook").trim().to_lowercase();
        self.export_file(args, "xlsx", |c, tmp, _| {
            if let Some(cat) = kind.strip_prefix("schedule:") {
                let which = crate::ai::ui::consent::schedule_cat(cat.trim())
                    .ok_or_else(|| crate::ai::ui::consent::no_schedule(cat.trim()))?;
                let lang = crate::doc_lang::doc_lang(&c.ed.model);
                let tb = crate::schedule::build_all_levels(&mut c.ed, which, lang);
                if tb.rows.is_empty() {
                    return Err(format!("the project has no {} to list", super::fmt::text(cat.trim())));
                }
                let rows: Vec<u32> = (0..tb.rows.len() as u32).collect();
                let cols: Vec<usize> = (0..tb.cols.len()).collect();
                crate::schedule::export_xlsx(&tb, &rows, &cols, c.ed.tool.units, tmp)?;
                return Ok(vec![]);
            }
            match kind.as_str() {
                "workbook" => ddc_io::xlsx::export_xlsx(&c.ed.model, tmp).map(|_| vec![]),
                "estimate" => ddc_io::takeoff::write_estimate_xlsx(&c.ed.model, tmp).map(|_| vec![]),
                other => Err(format!("kind {}: use workbook, estimate or schedule:<cat>", super::fmt::text(other))),
            }
        })
    }

    /// The editor saves the open project like File > Save; it ends after this answer.
    pub(super) fn save_project_tool(&mut self) -> ToolOutcome {
        if project().is_none() {
            return ToolOutcome::ok(reply(&[
                ("status", json!("refused")),
                ("reason", json!("the project has no file yet: the person saves it once with File > Save as")),
            ]));
        }
        self.send(FromWorker::View(crate::ai::view_tools::ViewCmd::SaveProject));
        ToolOutcome::ok(reply(&[("status", json!("requested"))]))
    }

    /// One new file named by `args.file` in the exports folder, written by `make` to a hidden
    /// part file that takes the name only when it is whole.
    fn export_file(
        &mut self,
        args: &J,
        ext: &str,
        make: impl FnOnce(&mut Self, &Path, &str) -> Result<Vec<String>, String>,
    ) -> ToolOutcome {
        let refuse = |why: &str| {
            ToolOutcome::ok(reply(&[("status", json!("refused")), ("reason", json!(why))]))
        };
        let Some(proj) = project() else {
            return refuse("save the project first: the export goes into a folder next to it");
        };
        let Some(dir) = export_dir(&proj) else {
            return refuse("no exports folder for this project");
        };
        let file = args["file"].as_str().unwrap_or_default();
        let target = match target_ext(&dir, file, ext) {
            Ok(t) => t,
            Err(e) => return refuse(&e),
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return refuse("the exports folder cannot be created");
        }
        if target.exists() {
            return refuse("a file with this name already exists");
        }
        // the part file keeps the extension: writers choose the format by it
        let tmp = dir.join(format!(".part-{file}"));
        let done = make(self, &tmp, file)
            .and_then(|_| std::fs::rename(&tmp, &target).map_err(|e| e.to_string()));
        if let Err(e) = done {
            let _ = std::fs::remove_file(&tmp);
            return ToolOutcome::error(format!("export failed: {e}"));
        }
        let bytes = std::fs::metadata(&target).map_or(0, |m| m.len());
        ToolOutcome::ok(reply(&[
            ("status", json!("exported")),
            ("file", json!(file)),
            ("folder", json!(dir.file_name().map(|n| n.to_string_lossy().into_owned()))),
            ("bytes", json!(bytes)),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_ifc_name_stays_inside_the_folder() {
        let d = Path::new("proj.exports");
        assert_eq!(target_in(d, "a.ifc").unwrap(), d.join("a.ifc"));
        assert_eq!(target_in(d, "Model v2.IFC").unwrap(), d.join("Model v2.IFC"));
        for bad in [
            "", "../x.ifc", "a/b.ifc", "a\\b.ifc", "..\\x.ifc", "/etc/x.ifc", "C:\\x.ifc",
            "C:x.ifc", ".hidden.ifc", "x.txt", "x", ".ifc", "x.ifc.", "x.ifc ", "a\nb.ifc",
            "..", "con:.ifc",
        ] {
            assert!(target_in(d, bad).is_err(), "{bad:?}");
        }
        assert!(target_in(d, &format!("{}.ifc", "a".repeat(130))).is_err());
    }

    #[test]
    fn other_kinds_keep_to_their_own_extension() {
        let d = Path::new("proj.exports");
        assert_eq!(target_ext(d, "Set.PDF", "pdf").unwrap(), d.join("Set.PDF"));
        assert_eq!(target_ext(d, "t.xlsx", "xlsx").unwrap(), d.join("t.xlsx"));
        for (f, e) in [("a.ifc", "pdf"), (".pdf", "pdf"), ("../a.pdf", "pdf"), ("a.pdf", "xlsx"), ("a/b.xlsx", "xlsx")] {
            assert!(target_ext(d, f, e).is_err(), "{f}");
        }
    }

    #[test]
    fn the_folder_sits_beside_the_project() {
        let p = Path::new("work").join("House.ddc");
        assert_eq!(export_dir(&p).unwrap(), Path::new("work").join("House.exports"));
        assert!(export_dir(Path::new("")).is_none());
    }
}
