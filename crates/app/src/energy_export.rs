// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The analytical energy model as a file: `data.export_gbxml` (gbXML 7.03) and `data.export_idf`
//! (EnergyPlus 24.2) in File > Export and the palette; `ddc open --export gbxml|idf` and the
//! assistant's `export_energy` tool write the same text (`ddc_io::energy`). The model is built on
//! a worker from a copy of the project, so the window stays live; the task card shows the stage
//! and Cancel, and nothing is written when the export is cancelled or fails. The browser build
//! greys the rows (`web_files::OFF`): the file is written to a path.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::editor::Editor;
use crate::jobs::{Progress, CANCELLED};
use crate::shell::EditorApp;

pub const GBXML: &str = "data.export_gbxml";
pub const IDF: &str = "data.export_idf";

/// Stages in the task card: the copy, the model, the file.
pub const STAGES: &[&str] = &["save.stage.snapshot", "energy.stage.build", "save.stage.write"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Gbxml,
    Idf,
}

impl Kind {
    pub fn of_command(id: &str) -> Option<Kind> {
        match id {
            GBXML => Some(Kind::Gbxml),
            IDF => Some(Kind::Idf),
            _ => None,
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            Kind::Gbxml => GBXML,
            Kind::Idf => IDF,
        }
    }

    /// The extension a new file gets.
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Gbxml => "gbxml",
            Kind::Idf => "idf",
        }
    }

    fn exts(self) -> &'static [&'static str] {
        match self {
            Kind::Gbxml => &["gbxml", "xml"],
            Kind::Idf => &["idf"],
        }
    }

    fn filter(self) -> &'static str {
        match self {
            Kind::Gbxml => "gbXML",
            Kind::Idf => "EnergyPlus IDF",
        }
    }

    /// The file's text and the model behind it.
    pub fn text(self, m: &ddc_model::Model) -> Result<(String, ddc_io::energy::EnergyModel), String> {
        match self {
            Kind::Gbxml => ddc_io::energy::export_gbxml(m),
            Kind::Idf => ddc_io::energy::export_idf(m),
        }
    }
}

pub fn register(a: &mut EditorApp) {
    a.register_command(GBXML, |a| ask(a, Kind::Gbxml));
    a.register_command(IDF, |a| ask(a, Kind::Idf));
}

/// `p` with the format's extension unless it has one the format takes.
fn with_ext(p: PathBuf, kind: Kind) -> PathBuf {
    if p.extension().is_some_and(|e| kind.exts().iter().any(|x| e.eq_ignore_ascii_case(x))) {
        return p;
    }
    let mut s = p.into_os_string();
    s.push(".");
    s.push(kind.ext());
    s.into()
}

fn ask(a: &mut EditorApp, kind: Kind) {
    let name = a.ed.model.project_info().map(|p| p.name).unwrap_or_default();
    let stem = crate::data_ui::safe_stem(&name);
    let Some(path) = crate::file_pick::Dlg::new()
        .set_title(a.sh.cat.t(&format!("cmd.{}", kind.command())))
        .add_filter(kind.filter(), kind.exts())
        .set_file_name(format!("{stem}.{}", kind.ext()))
        .save_file()
    else {
        return;
    };
    start(a, kind, with_ext(path, kind));
}

/// What a finished export wrote.
pub struct Done {
    pub path: PathBuf,
    /// Counts of the model, one line.
    pub what: String,
    /// What was left out or assumed.
    pub notes: Vec<String>,
}

/// Writes `kind` of the project to `path` on a worker; false when another export runs.
pub fn start(a: &mut EditorApp, kind: Kind, path: PathBuf) -> bool {
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let shown = path.clone();
    crate::export_job::start_copy(
        a,
        "job.title.export",
        STAGES,
        file,
        move |ed: &mut Editor, c: &Arc<Progress>| write(ed, kind, &shown, c),
        move |a, done| finish(a, done),
    )
}

fn write(ed: &mut Editor, kind: Kind, path: &Path, c: &Progress) -> Result<Done, String> {
    let (text, model) = kind.text(&ed.model)?;
    if c.is_cancelled() {
        return Err(CANCELLED.to_string());
    }
    c.phase("save.stage.write", 0.85, 1.0);
    ddc_io::fsutil::replace_durably_bytes(path, text.as_bytes())?;
    Ok(Done { path: path.to_path_buf(), what: ddc_io::energy::describe(&model), notes: model.warnings })
}

fn finish(a: &mut EditorApp, done: Result<Done, String>) {
    let status = match done {
        Ok(d) => {
            let shown = d.path.display().to_string();
            for n in &d.notes {
                eprintln!("energy export: {n}");
            }
            match d.notes.first() {
                None => a.sh.cat.tf("energy.saved", &[("path", &shown), ("what", &d.what)]),
                Some(first) => a.sh.cat.tf(
                    "energy.saved_notes",
                    &[("path", &shown), ("what", &d.what), ("n", &d.notes.len().to_string()), ("first", first)],
                ),
            }
        }
        Err(e) if e == CANCELLED => a.sh.cat.t("energy.cancelled"),
        Err(e) => a.sh.cat.tf("energy.failed", &[("error", &e)]),
    };
    a.ed.status = Some(status);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_without_the_extension_gets_it() {
        assert_eq!(with_ext(PathBuf::from("a/House"), Kind::Gbxml), PathBuf::from("a/House.gbxml"));
        assert_eq!(with_ext(PathBuf::from("a/Haus 7.2"), Kind::Idf), PathBuf::from("a/Haus 7.2.idf"));
        assert_eq!(with_ext(PathBuf::from("a/House.XML"), Kind::Gbxml), PathBuf::from("a/House.XML"));
        assert_eq!(with_ext(PathBuf::from("a/House.idf"), Kind::Gbxml), PathBuf::from("a/House.idf.gbxml"));
    }

    #[test]
    fn the_commands_are_the_formats() {
        for k in [Kind::Gbxml, Kind::Idf] {
            assert_eq!(Kind::of_command(k.command()), Some(k));
        }
        assert_eq!(Kind::of_command("data.export_ifc4"), None);
    }

    #[test]
    fn an_empty_project_is_refused_in_words_and_writes_nothing() {
        let mut ed = Editor::new_in_memory().unwrap();
        let p = std::env::temp_dir().join(format!("ddc_energy_empty_{}.gbxml", std::process::id()));
        let c = Progress::new();
        let e = write(&mut ed, Kind::Gbxml, &p, &c).err().expect("refused");
        assert!(e.contains("no room"), "{e}");
        assert!(!p.exists());
    }
}
