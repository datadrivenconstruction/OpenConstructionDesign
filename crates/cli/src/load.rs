// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Open any input the io crate reads into a private in-memory or temporary model.

use std::path::{Path, PathBuf};

use ddc_model::Model;

pub struct Loaded {
    pub model: Model,
    pub kind: &'static str,
    /// Import warnings, in the reader's words.
    pub warnings: Vec<String>,
    // dropped after `model`, which holds the file open
    _work: Option<Work>,
}

impl Loaded {
    /// A model made in memory (`ddc run --new`).
    pub fn of(model: Model) -> Loaded {
        Loaded { model, kind: "ddc", warnings: vec![], _work: None }
    }
}

/// Private working copy of a project: the user's file is only read.
struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        ddc_model::remove_db_files(&self.0);
    }
}

pub fn ext_of(p: &Path) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// `--phase`: the phase of the elements an IFC file gives no status.
pub static PHASE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn load(path: &Path) -> Result<Loaded, String> {
    if !path.is_file() {
        return Err(format!("file not found: {}", path.display()));
    }
    match ext_of(path).as_str() {
        "ddc" => load_project(path),
        "ifc" | "ifczip" => load_ifc(path),
        "rvt" => load_rvt(path),
        e if ddc_io::meshx::READ_EXTS.contains(&e) => load_mesh(path),
        e => Err(format!(
            "unsupported input format: .{e} (reads .ddc, .ifc, .ifczip, .rvt, {})",
            ddc_io::meshx::READ_EXTS.map(|x| format!(".{x}")).join(", ")
        )),
    }
}

/// A project made from a file of another format is a new one: it sizes cables by IEC.
fn mem() -> Result<Model, String> {
    let m = Model::open(":memory:").map_err(|e| e.to_string())?;
    m.start_elec_standard(ddc_model::Standard::Iec).map_err(|e| e.to_string())?;
    Ok(m)
}

fn load_project(path: &Path) -> Result<Loaded, String> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let work = std::env::temp_dir().join(format!("ddc-cli-{}-{n}.ddc", std::process::id()));
    let guard = Work(work.clone());
    let opened = ddc_model::open_project_copy(path, &work, false, &mut |_, _| Ok(()))
        .map_err(|e| match e {
            ddc_model::ProjectError::Damaged(_)
            | ddc_model::ProjectError::Model(ddc_model::Error::Corrupt(_) | ddc_model::Error::Db(_)) => {
                format!("{} is damaged or not a .ddc project", path.display())
            }
            e => e.to_string(),
        })?;
    let mut warnings = vec![];
    if let Some(v) = opened.upgraded_from {
        warnings.push(format!("project format v{v} upgraded in memory only"));
    }
    // a command has no first frame to hurry for: the scan of the numbers ends before it runs
    opened.model.finite_wait(std::time::Duration::from_secs(3600));
    match opened.model.finite_problem() {
        Some((why, 0)) => warnings.push(format!("the numbers of the file could not be checked: {why}")),
        Some((table, id)) => warnings.push(format!("infinite number in {table} {id}: the file may be damaged")),
        None => {}
    }
    if opened.model.old_figures() {
        warnings.push("quantities are from an earlier version of the program: open the project in the editor and recalculate".to_string());
    }
    Ok(Loaded {
        model: opened.model,
        kind: "ddc",
        warnings,
        _work: Some(guard),
    })
}

fn load_ifc(path: &Path) -> Result<Loaded, String> {
    let mut model = mem()?;
    let choice = PHASE.lock().map_err(|e| e.to_string())?.clone();
    let rep = match choice {
        Some(p) => ddc_io::ifc::import_ifc_path_as(&mut model, path, &p),
        None => ddc_io::ifc::import_ifc_path(&mut model, path),
    }
    .map_err(|e| e.to_string())?;
    Ok(Loaded {
        model,
        kind: "ifc",
        warnings: ifc_notes(&rep),
        _work: None,
    })
}

/// Warnings of the reader, then one line per class that did not come in as its own element kind:
/// how many, as what, and why.
fn ifc_notes(rep: &ddc_io::ifc::ImportReport) -> Vec<String> {
    let mut v = rep.warnings.clone();
    v.extend(rep.changes());
    v.extend(rep.not_native().into_iter().map(|(class, n, why)| format!("{n} {class}: {why}")));
    v.extend(rep.approximated.iter().map(|(what, n)| format!("{n} {what}: approximated")));
    v
}

fn load_mesh(path: &Path) -> Result<Loaded, String> {
    let mut model = mem()?;
    let (set, warnings) = ddc_io::meshx::read_file(path, None)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ddc_io::meshx::import_into(&mut model, &set, &name, None)?;
    Ok(Loaded {
        model,
        kind: "mesh",
        warnings,
        _work: None,
    })
}

fn load_rvt(path: &Path) -> Result<Loaded, String> {
    use ddc_io::bridge as b;
    let (found, trust) = b::installed();
    let pkg = b::for_ext(&found, "rvt").ok_or_else(|| b::missing_module_message("rvt"))?;
    let o = b::RunOptions::default();
    let frames =
        b::collect_trusted(&pkg.dir, &trust, path, &o, &mut |_| {}).map_err(|e| e.to_string())?;
    let mut model = mem()?;
    b::import_frames(&mut model, path, frames).map_err(|e| e.to_string())?;
    Ok(Loaded {
        model,
        kind: "rvt",
        warnings: vec![],
        _work: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_with_an_infinite_number_loads_with_a_warning() {
        let p = std::env::temp_dir().join(format!("ddc-cli-inf-{}.ddc", std::process::id()));
        let m = Model::open(":memory:").unwrap();
        m.sql().execute_batch("CREATE TABLE probe_inf(x REAL); INSERT INTO probe_inf VALUES (9e999);").unwrap();
        m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        let l = load(&p).map_err(|e| format!("must load: {e}")).unwrap();
        assert!(l.warnings.iter().any(|w| w.contains("infinite number in probe_inf 1")), "{:?}", l.warnings);
        drop(l);
        m.sql().execute("UPDATE probe_inf SET x = 1", []).unwrap();
        m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        assert_eq!(load(&p).map(|l| l.warnings).unwrap_or_else(|e| vec![e]), Vec::<String>::new());
        ddc_model::remove_db_files(&p);
    }

    #[test]
    fn a_project_of_a_newer_format_is_refused_with_the_format_it_needs() {
        let p = std::env::temp_dir().join(format!("ddc-cli-newer-{}.ddc", std::process::id()));
        let m = Model::open(":memory:").unwrap();
        let (next, own) = (ddc_model::SCHEMA_VERSION + 1, ddc_model::SCHEMA_VERSION);
        m.sql()
            .execute_batch(&format!(
                "INSERT OR REPLACE INTO meta(key, value) VALUES
                 ('schema_version', {next}), ('min_reader', {own}), ('min_reader_for', {next})"
            ))
            .unwrap();
        m.snapshot_to(&p).unwrap();
        let e = load(&p).err().expect("refused");
        assert!(e.contains(&format!("version {next} is newer than supported {own}")), "{e}");
        ddc_model::remove_db_files(&p);
    }

    #[test]
    fn a_project_made_from_another_format_sizes_cables_by_iec() {
        use ddc_model::Standard;
        let mut m = mem().unwrap();
        assert_eq!(m.elec_standard().unwrap(), Standard::Iec);
        let plain = Model::open(":memory:").unwrap();
        assert_eq!(m.journal_len().unwrap(), plain.journal_len().unwrap(), "a starting value is no change");
        // a choice made in the project stays
        m.set_elec_standard(Standard::Pue).unwrap();
        m.start_elec_standard(Standard::Iec).unwrap();
        assert_eq!(m.elec_standard().unwrap(), Standard::Pue);
    }

    #[test]
    fn ifc_losses_are_listed_by_class_with_the_reason() {
        let mut r = ddc_io::ifc::ImportReport::default();
        r.warnings.push("first".into());
        r.as_mesh.insert("IfcWall: no axis".into(), 2);
        r.skipped.insert("IfcAnnotation".into(), 3);
        r.approximated.insert("IfcBooleanResult".into(), 1);
        let v = ifc_notes(&r);
        assert_eq!((v.len(), v[0].as_str()), (4, "first"), "{v:?}");
        assert!(v.contains(&"2 IfcWall: mesh: no axis".to_string()), "{v:?}");
        assert!(v.contains(&"3 IfcAnnotation: skipped".to_string()), "{v:?}");
        assert!(v.contains(&"1 IfcBooleanResult: approximated".to_string()), "{v:?}");
    }
}
