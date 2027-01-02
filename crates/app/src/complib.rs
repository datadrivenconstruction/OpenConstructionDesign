// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Component library sources: the built-in families, the project's families (loaded from the
//! library, edited, program-defined, imported) and the user's folder of family files
//! (`*.ddcf`, families split by a `---` line). Each entry carries its definition text (what
//! loading it writes), a hash of definition and type values (the thumbnail key) and its
//! readiness per output format, computed from what each exporter writes for it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use ddc_geom::component::{Family, FamilyType, Lod};
use ddc_model::Model;

/// Environment variable that points the user library at another folder.
pub const USER_DIR_ENV: &str = "DDC_COMPONENTS_DIR";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Source {
    #[default]
    Builtin,
    Project,
    User,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Builtin, Source::Project, Source::User];
    /// Catalog key of the source name.
    pub fn key(self) -> &'static str {
        match self {
            Source::Builtin => "complib.src.builtin",
            Source::Project => "complib.src.project",
            Source::User => "complib.src.user",
        }
    }
}

/// How far a format carries a family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ready {
    /// Its own object with type and values.
    Full,
    /// The body (and values where the format holds them), no native object.
    Body,
    /// Nothing: the family does not build.
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Formats {
    pub ifc: Ready,
    pub gltf: Ready,
}

impl Formats {
    /// (format label, readiness) in the order the window shows them.
    pub fn list(&self) -> [(&'static str, Ready); 2] {
        [("IFC", self.ifc), ("glTF", self.gltf)]
    }
}

/// What each exporter writes for `f` (its first type): IFC from the medium body, glTF from the
/// fine body.
pub fn formats(f: &Family) -> Formats {
    let tv = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
    let (medium, fine) = match f.resolve(&tv, &[]) {
        Ok(r) => (f.build(&r, Lod::Medium).ok(), f.build(&r, Lod::Fine).ok()),
        Err(_) => (None, None),
    };
    let body = medium.as_ref().is_some_and(|b| !b.mesh.triangles.is_empty());
    let ifc = match (body, ddc_io::ifc::component_type_class(&f.ifc.0)) {
        (false, _) => Ready::No,
        (true, Some(_)) => Ready::Full,
        (true, None) => Ready::Body,
    };
    // glTF: shared mesh with params in extras
    let gltf = if fine.is_some_and(|b| !b.mesh.triangles.is_empty()) {
        Ready::Full
    } else {
        Ready::No
    };
    Formats { ifc, gltf }
}

/// One family as the library shows it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub fam: Family,
    pub source: Source,
    /// Definition text: what loading the family into a project writes.
    pub def: Arc<str>,
    /// The project has a family of this name.
    pub in_project: bool,
    /// In the project, and its definition differs from the built-in family of that name.
    pub edited: bool,
    /// Definition and type values: the thumbnail key.
    pub hash: u64,
    pub formats: Formats,
    /// File of a user-library family.
    pub path: Option<PathBuf>,
}

impl Entry {
    pub(crate) fn new(fam: Family, source: Source, def: Arc<str>, path: Option<PathBuf>) -> Entry {
        let mut h = DefaultHasher::new();
        def.hash(&mut h);
        for t in &fam.types {
            t.name.hash(&mut h);
            format!("{:?}", t.values).hash(&mut h);
        }
        let formats = formats(&fam);
        Entry {
            fam,
            source,
            def,
            in_project: false,
            edited: false,
            hash: h.finish(),
            formats,
            path,
        }
    }

    /// Hash of one type of the entry (thumbnail of the picked type).
    pub fn type_hash(&self, ty: &str) -> u64 {
        let mut h = DefaultHasher::new();
        self.hash.hash(&mut h);
        ty.hash(&mut h);
        h.finish()
    }
}

/// The user library folder: `DDC_COMPONENTS_DIR`, else `components` in the app data folder.
pub fn user_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(d) = TEST_DIR.with(|d| d.borrow().clone()) {
        return Some(d);
    }
    #[cfg(target_arch = "wasm32")]
    {
        Some(PathBuf::from(crate::web_library::DIR))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let set = std::env::var_os(USER_DIR_ENV).filter(|v| !v.is_empty()).map(PathBuf::from);
        set.or_else(|| crate::gfx::data_dir().map(|d| d.join("components")))
    }
}

/// Files directly in `dir`.
pub(crate) fn files_of(dir: &Path) -> Vec<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        ddc_model::fs::files_in(dir)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let all = std::fs::read_dir(dir).into_iter().flatten().filter_map(|e| e.ok().map(|e| e.path()));
        all.filter(|p| p.is_file()).collect()
    }
}

/// Writes a file that is not there yet; none is left behind by a failure.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        match ddc_model::fs::metadata(path) {
            Ok(_) => Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(_) => ddc_model::fs::write(path, bytes),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        let done = std::io::Write::write_all(&mut out, bytes);
        drop(out);
        if done.is_err() {
            let _ = std::fs::remove_file(path);
        }
        done
    }
}

#[cfg(test)]
thread_local! {
    /// The user library folder of the test on this thread.
    pub(crate) static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Families of the `*.ddcf` files of `dir` (sorted by file name), and the files or families
/// that could not be read, each with its reason.
pub fn read_user_dir(dir: &Path) -> (Vec<Entry>, Vec<String>) {
    let (found, bad) = user_families(dir);
    let entry = |(f, src, p): (Family, String, PathBuf)| Entry::new(f, Source::User, Arc::from(src), Some(p));
    (found.into_iter().map(entry).collect(), bad)
}

/// Writes a family text as a new file of the library folder `dir`. A family the folder already
/// holds by that name is never replaced.
pub fn keep_in_user_dir(dir: &Path, def: &str) -> Result<PathBuf, String> {
    forget_own();
    let text = def.replace("\r\n", "\n");
    let f = Family::parse(&text).map_err(|e| e.to_string())?;
    if format!("\n{text}").contains("\n---") {
        return Err("the text holds a family separator".into());
    }
    crate::web_library::refresh(dir);
    let low = f.name.to_lowercase();
    if user_families(dir).0.iter().any(|e| e.0.name.to_lowercase() == low) {
        return Err(format!("{} is already in the library", f.name));
    }
    ddc_model::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let stem: String = f.name.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).take(60).collect();
    for n in 1..1000 {
        // the prefix keeps names the system reserves (con, nul) usable
        let file = if n == 1 { format!("fam_{stem}.ddcf") } else { format!("fam_{stem}_{n}.ddcf") };
        let path = dir.join(file);
        match write_new(&path, text.as_bytes()) {
            Ok(()) => return crate::web_library::store(dir).map(|()| path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("no free file name".into())
}

/// The library folder holds a family of this name, in any letter case.
pub fn in_user_dir(dir: &Path, name: &str) -> bool {
    let low = name.to_lowercase();
    user_families(dir).0.iter().any(|e| e.0.name.to_lowercase() == low)
}

/// Puts `def` in the place of the family `name` of the library file `path`; with `None` that
/// family is taken out. Other families of the file stay, a file left empty is removed. The new
/// text is written beside the file first, so a failed write leaves the old one whole.
pub fn change_in_user_dir(dir: &Path, path: &Path, name: &str, def: Option<&str>) -> Result<(), String> {
    forget_own();
    if path.parent() != Some(dir) {
        return Err("not a file of the library folder".into());
    }
    crate::web_library::refresh(dir);
    let text = ddc_model::fs::read_to_string(path).map_err(|e| e.to_string())?.replace("\r\n", "\n");
    let named = |s: &str| Family::parse(s).is_ok_and(|f| f.name == name);
    let mut parts: Vec<String> = family_texts(&text).into_iter().map(str::to_string).collect();
    let at = parts.iter().position(|s| named(s)).ok_or("the family is no longer in the file")?;
    match def {
        Some(d) => {
            let d = d.replace("\r\n", "\n");
            let new = Family::parse(&d).map_err(|e| e.to_string())?.name.to_lowercase();
            if format!("\n{d}").contains("\n---") {
                return Err("the text holds a family separator".into());
            }
            if new != name.to_lowercase() && in_user_dir(dir, &new) {
                return Err(format!("{new} is already in the library"));
            }
            parts[at] = d;
        }
        None => {
            parts.remove(at);
        }
    }
    if parts.is_empty() {
        ddc_model::fs::remove_file(path).map_err(|e| e.to_string())?;
        return crate::web_library::store(dir);
    }
    let whole: Vec<&str> = parts.iter().map(|s| s.trim_end_matches('\n')).collect();
    let tmp = path.with_extension("ddcf-new");
    ddc_model::fs::write(&tmp, whole.join("\n---\n") + "\n").map_err(|e| e.to_string())?;
    ddc_model::fs::rename(&tmp, path).map_err(|e| {
        let _ = ddc_model::fs::remove_file(&tmp);
        e.to_string()
    })?;
    crate::web_library::store(dir)
}

/// Largest family file taken: a bigger one is not a family text.
pub const FILE_MAX: u64 = 8 << 20;

/// Why a family file was not taken into the user library; nothing was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileRefusal {
    /// Not readable as text (the reason as the system gives it).
    Read(String),
    TooBig,
    /// No `family` line in it.
    Empty,
    /// A family that does not parse or build: line:column and reason.
    Bad(String),
    /// The library already holds a family of this name (or the file holds it twice).
    Exists(String),
    /// Writing into the library folder failed.
    Write(String),
}

/// Family texts of a file, split by `---` lines; parts without a `family` line are skipped.
fn family_texts(text: &str) -> Vec<&str> {
    text.split("\n---")
        .map(|s| s.trim_start_matches('\n'))
        .filter(|s| s.lines().any(|l| l.trim_start().starts_with("family ")))
        .collect()
}

/// The families of a family file (`.fam`, `.ddcf`), each checked as loading checks it: it
/// parses and every type builds. Any refusal refuses the whole file.
pub fn read_family_file(path: &Path) -> Result<Vec<Entry>, FileRefusal> {
    match read_family_file_in(path, &FileProgress::default()) {
        Ok(v) => Ok(v),
        Err(r) => Err(r.unwrap_or(FileRefusal::Empty)),
    }
}

/// Extensions of a manufacturer part: its solids become one family.
pub const PART_EXTS: [&str; 5] = ["stp", "step", "glb", "gltf", "obj"];

/// A 3D part file is far bigger than a family text.
pub const PART_MAX: u64 = 512 << 20;

pub fn is_part_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| PART_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// A STEP, glTF or OBJ part as one family: stage 0 meshes the file (done/total are its solids),
/// stage 1 writes and checks the family text.
fn read_part_in(path: &Path, p: &FileProgress) -> Result<Vec<Entry>, Option<FileRefusal>> {
    use ddc_geom::component::from_mesh::{family_text, ImportSpec};
    let size = ddc_model::fs::metadata(path).map_err(|e| FileRefusal::Read(e.to_string()))?.len();
    if size > PART_MAX {
        return Err(Some(FileRefusal::TooBig));
    }
    p.enter(0, 0)?;
    let axes = ddc_io::compimport::Axes { unit: 1.0, y_up: false };
    let src = ddc_io::words::saying_in(crate::ui_lang().code(), || {
        ddc_io::compimport::read_path_with(path, axes, &mut |d, n| {
            p.set(FileStep { stage: 0, done: d, total: n }).is_ok()
        })
    })
    .map_err(|e| if p.is_cancelled() { None } else { Some(FileRefusal::Read(e)) })?;
    p.enter(1, 1)?;
    let name: String = src.name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    let name = if name.trim().is_empty() { "Part".to_string() } else { name.trim().to_string() };
    let mut spec = ImportSpec::new(&name, ddc_geom::component::Category::Generic);
    spec.props.push(("Source".into(), path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())));
    if !src.warnings.is_empty() {
        spec.props.push(("Import notes".into(), src.warnings.join("; ")));
    }
    let text = family_text(&src.parts, &spec).map_err(FileRefusal::Bad)?;
    let f = ddc_geom::component::ddcf::check(&text).map_err(|e| FileRefusal::Bad(e.to_string()))?;
    crate::family_editor::load_set::check_def(&text).map_err(|e| FileRefusal::Bad(format!("{}: {e}", f.name)))?;
    let entry = Entry::new(f, Source::User, Arc::from(text.as_str()), Some(path.to_path_buf()));
    p.enter(2, 0)?;
    Ok(vec![entry])
}

/// As `read_family_file`, reporting into `p` and stopping at its cancel flag (`Err(None)`).
fn read_family_file_in(path: &Path, p: &FileProgress) -> Result<Vec<Entry>, Option<FileRefusal>> {
    if is_part_file(path) {
        return read_part_in(path, p);
    }
    let size = ddc_model::fs::metadata(path).map_err(|e| FileRefusal::Read(e.to_string()))?.len();
    if size > FILE_MAX {
        return Err(Some(FileRefusal::TooBig));
    }
    let bytes = ddc_model::fs::read(path).map_err(|e| FileRefusal::Read(e.to_string()))?;
    let text = String::from_utf8(bytes).map_err(|e| FileRefusal::Read(e.to_string()))?;
    // the leading line break lets a separator on the first line split too
    let text = format!("\n{}", text.trim_start_matches('\u{feff}').replace("\r\n", "\n"));
    let parts = family_texts(&text);
    p.enter(1, parts.len())?;
    let mut out = vec![];
    for (i, src) in parts.into_iter().enumerate() {
        let f = ddc_geom::component::ddcf::check(src).map_err(|e| FileRefusal::Bad(e.to_string()))?;
        crate::family_editor::load_set::check_def(src).map_err(|e| FileRefusal::Bad(format!("{}: {e}", f.name)))?;
        out.push(Entry::new(f, Source::User, Arc::from(src), Some(path.to_path_buf())));
        p.count(i + 1)?;
    }
    if out.is_empty() {
        return Err(Some(FileRefusal::Empty));
    }
    p.enter(2, 0)?;
    Ok(out)
}

/// Stages of reading a family file, as catalog keys.
pub const FILE_STAGES: [&str; 3] = ["ux_library.stage.read", "ux_library.stage.check", "ux_library.stage.done"];

/// Where a family file job is: stage index, families checked of the file's count.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FileStep {
    pub stage: usize,
    pub done: usize,
    pub total: usize,
}

impl FileStep {
    /// Share of the whole job: each stage an equal part, the check counted inside its part.
    pub fn fraction(&self) -> f32 {
        let sub = if self.total == 0 { 0.0 } else { self.done as f32 / self.total as f32 };
        ((self.stage as f32 + sub) / (FILE_STAGES.len() - 1) as f32).min(1.0)
    }
}

/// Test seam: sees every step on the worker before it goes on (and may hold it there).
type StepHook = Arc<dyn Fn(FileStep) + Send + Sync>;

/// One installation recipe of a family file (`recipe "name" [default]` and its indented lines).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recipe {
    pub name: String,
    pub default: bool,
    /// `qty_basis` text, e.g. `area(Width * Height)`.
    pub qty_basis: String,
    /// `work` lines: base, code and the rest as written in the file.
    pub works: Vec<String>,
    /// `norm labour|machine X h/m2` values, hours per base unit.
    pub labour_h: Option<f64>,
    pub machine_h: Option<f64>,
    /// `review` line as written; None when the recipe was never reviewed.
    pub review: Option<String>,
}

/// Recipes of a family definition. Reads the text only and never fails: a file without
/// `recipe` blocks (every file before ddcf 3) gives an empty list, a line it does not know
/// is skipped.
pub fn recipes(def: &str) -> Vec<Recipe> {
    let mut out: Vec<Recipe> = vec![];
    let mut cur: Option<Recipe> = None;
    for raw in def.lines() {
        let line = raw.split('#').next().unwrap_or("").trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let t = line.trim();
        if !indented {
            // ddcf 3 writes `work "<variant>" <id> <unit> <qty>` and `resource ...` flat, after its recipe
            if let (Some(c), Some((head, rest))) = (cur.as_mut(), t.split_once(' ')) {
                let quoted = format!("\"{}\" ", c.name);
                if let (true, Some(tail)) = (head == "work" || head == "resource", rest.trim().strip_prefix(&quoted)) {
                    if head == "work" {
                        c.works.push(tail.trim().to_string());
                    }
                    continue;
                }
            }
            out.extend(cur.take());
            if let Some(rest) = t.strip_prefix("recipe ") {
                let (name, tail) = match rest.trim().strip_prefix('"') {
                    Some(q) => q.split_once('"').unwrap_or((q, "")),
                    None => rest.trim().split_once(' ').unwrap_or((rest.trim(), "")),
                };
                cur = Some(Recipe {
                    name: name.to_string(),
                    default: tail.split_whitespace().any(|w| w == "default"),
                    // ddcf 3: `recipe "<variant>" draft|checked <unit> <qty_base>`; a draft stays unreviewed
                    review: tail.split_whitespace().next().filter(|w| *w == "checked").map(str::to_string),
                    ..Default::default()
                });
            }
            continue;
        }
        let Some(r) = cur.as_mut() else { continue };
        let (word, rest) = t.split_once(' ').unwrap_or((t, ""));
        let rest = rest.trim();
        match word {
            "qty_basis" => r.qty_basis = rest.to_string(),
            "work" => r.works.push(rest.to_string()),
            "review" => r.review = Some(rest.to_string()),
            "norm" => {
                let w: Vec<&str> = rest.split_whitespace().collect();
                for pair in w.windows(2) {
                    let v = ddc_model::parse_stored(pair[1]);
                    match pair[0] {
                        "labour" => r.labour_h = v.or(r.labour_h),
                        "machine" => r.machine_h = v.or(r.machine_h),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out.extend(cur);
    out
}

#[cfg(test)]
thread_local! {
    static STEP_HOOK: std::cell::RefCell<Option<StepHook>> = const { std::cell::RefCell::new(None) };
}

/// Tests: the hook of the jobs this thread starts from now on.
#[cfg(test)]
pub fn hook_file_steps(h: Option<StepHook>) {
    STEP_HOOK.with(|s| *s.borrow_mut() = h);
}

/// Progress shared by a family file job's worker and the UI thread.
#[derive(Default)]
pub struct FileProgress {
    step: std::sync::Mutex<FileStep>,
    cancel: std::sync::atomic::AtomicBool,
    hook: Option<StepHook>,
}

impl FileProgress {
    fn set(&self, s: FileStep) -> Result<(), Option<FileRefusal>> {
        if let Ok(mut g) = self.step.lock() {
            *g = s;
        }
        if let Some(h) = &self.hook {
            h(s);
        }
        if self.is_cancelled() {
            return Err(None);
        }
        Ok(())
    }
    fn enter(&self, stage: usize, total: usize) -> Result<(), Option<FileRefusal>> {
        self.set(FileStep { stage, done: 0, total })
    }
    fn count(&self, done: usize) -> Result<(), Option<FileRefusal>> {
        let s = self.now();
        self.set(FileStep { done, ..s })
    }
    pub fn now(&self) -> FileStep {
        self.step.lock().map(|g| *g).unwrap_or_default()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// What a family file job came to, seen from the UI thread.
#[derive(Debug)]
pub enum FilePoll {
    Running,
    Done(Result<Vec<Entry>, FileRefusal>),
    Cancelled,
}

/// A family file read, parsed and built on its own thread; the UI polls it each frame.
// Same stage/count/cancel shape as the shared job reporter, so it can move onto it as is.
pub struct FileJob {
    pub path: PathBuf,
    pub progress: Arc<FileProgress>,
    rx: std::sync::mpsc::Receiver<Result<Vec<Entry>, Option<FileRefusal>>>,
}

impl FileJob {
    /// Starts the job and returns at once.
    pub fn start(path: PathBuf) -> Self {
        #[cfg(test)]
        let hook = STEP_HOOK.with(|s| s.borrow().clone());
        #[cfg(not(test))]
        let hook = None;
        let progress = Arc::new(FileProgress { hook, ..FileProgress::default() });
        let (tx, rx) = std::sync::mpsc::channel();
        let (p, at) = (progress.clone(), path.clone());
        let fail = tx.clone();
        let work = move || {
            let _ = tx.send(read_family_file_in(&at, &p));
        };
        let spawned = crate::jobs::spawn_or_later("family-file", work, move |msg| {
            let _ = fail.send(Err(Some(FileRefusal::Read(msg))));
        });
        if let Err(e) = spawned {
            let (tx, rx2) = std::sync::mpsc::channel();
            let _ = tx.send(Err(Some(FileRefusal::Read(e.to_string()))));
            return Self { path, progress, rx: rx2 };
        }
        Self { path, progress, rx }
    }

    /// Pictures: a job that stays at `step` until it is cancelled.
    pub fn held(path: PathBuf, step: FileStep) -> Self {
        let progress = Arc::new(FileProgress::default());
        if let Ok(mut g) = progress.step.lock() {
            *g = step;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        // the sender is never dropped, so the job never ends by itself
        std::mem::forget(tx);
        Self { path, progress, rx }
    }

    /// The file name as the person sees it.
    pub fn file(&self) -> String {
        let p = &self.path;
        p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
    }

    pub fn poll(&self) -> FilePoll {
        use std::sync::mpsc::TryRecvError;
        match self.rx.try_recv() {
            Err(TryRecvError::Empty) => FilePoll::Running,
            Err(TryRecvError::Disconnected) => FilePoll::Done(Err(FileRefusal::Read(crate::jobs::internal_error()))),
            Ok(_) if self.progress.is_cancelled() => FilePoll::Cancelled,
            Ok(Err(None)) => FilePoll::Cancelled,
            Ok(Err(Some(r))) => FilePoll::Done(Err(r)),
            Ok(Ok(v)) => FilePoll::Done(Ok(v)),
        }
    }
}

/// Writes the families read by `read_family_file` into the library folder `dir`, one file each.
/// A name the folder (or the list) already holds refuses all of them before anything is written.
pub fn import_into_user_dir(dir: &Path, fams: &[Entry]) -> Result<Vec<PathBuf>, FileRefusal> {
    let mut seen: HashSet<String> = user_families(dir).0.into_iter().map(|e| e.0.name.to_lowercase()).collect();
    if let Some(e) = fams.iter().find(|e| !seen.insert(e.fam.name.to_lowercase())) {
        return Err(FileRefusal::Exists(e.fam.name.clone()));
    }
    let mut done = vec![];
    for e in fams {
        match keep_in_user_dir(dir, &e.def) {
            Ok(p) => done.push(p),
            Err(why) => {
                remove_added(dir, &done);
                return Err(FileRefusal::Write(why));
            }
        }
    }
    Ok(done)
}

/// Takes back files just added to the library folder.
pub(crate) fn remove_added(dir: &Path, files: &[PathBuf]) {
    if files.is_empty() {
        return;
    }
    for p in files {
        let _ = ddc_model::fs::remove_file(p);
    }
    let _ = crate::web_library::store(dir);
}

/// How long a look at the library folder counts: a tool asks on every frame it draws.
#[cfg(not(test))]
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);
#[cfg(test)]
const LOOK_AGAIN: std::time::Duration = std::time::Duration::ZERO;

type OwnFamilies = Rc<Vec<(Family, String, PathBuf)>>;

struct OwnMemo {
    dir: PathBuf,
    looked: web_time::Instant,
    state: u64,
    all: OwnFamilies,
}

thread_local!(static OWN: RefCell<Option<OwnMemo>> = const { RefCell::new(None) });

/// Names, sizes and times of the files in `dir`.
fn folder_state(dir: &Path) -> u64 {
    let mut all: Vec<_> = files_of(dir)
        .into_iter()
        .filter_map(|p| {
            let m = ddc_model::fs::metadata(&p).ok()?;
            Some((p, m.len(), ddc_model::wtime::modified(&m).ok()))
        })
        .collect();
    all.sort();
    let mut h = DefaultHasher::new();
    all.hash(&mut h);
    h.finish()
}

/// The person's own families, read again only when the folder has changed.
pub(crate) fn own_families() -> OwnFamilies {
    let Some(dir) = user_dir() else { return Rc::default() };
    OWN.with(|o| {
        let mut o = o.borrow_mut();
        let known = o.as_ref().filter(|m| m.dir == dir);
        if let Some(m) = known.filter(|m| m.looked.elapsed() < LOOK_AGAIN) {
            return m.all.clone();
        }
        let state = folder_state(&dir);
        let all = match known.filter(|m| m.state == state) {
            Some(m) => m.all.clone(),
            None => Rc::new(user_families(&dir).0),
        };
        // the time after the look: a slow folder is not asked again at once
        *o = Some(OwnMemo { dir, looked: web_time::Instant::now(), state, all: all.clone() });
        all
    })
}

/// This program has changed the library: the next question reads it again.
pub(crate) fn forget_own() {
    OWN.with(|o| *o.borrow_mut() = None);
}

/// As `read_user_dir`, the texts only: no body is built.
pub fn user_families(dir: &Path) -> (Vec<(Family, String, PathBuf)>, Vec<String>) {
    let mut out = vec![];
    let mut bad = vec![];
    let mut files: Vec<PathBuf> = files_of(dir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ddcf")))
        .collect();
    files.sort();
    for p in files {
        let text = match ddc_model::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                bad.push(format!("{}: {e}", p.display()));
                continue;
            }
        };
        let text = text.replace("\r\n", "\n");
        for src in family_texts(&text) {
            match Family::parse(src) {
                Ok(f) => out.push((f, src.to_string(), p.clone())),
                Err(e) => bad.push(format!("{}: {e}", p.display())),
            }
        }
    }
    (out, bad)
}

/// Every family of the three sources: built-in, the project's (with the project's own types and
/// values), the user folder `user`. Marks what is already in the project and what was edited.
pub fn gather(m: &Model, user: Option<&Path>) -> (Vec<Entry>, Vec<String>) {
    let builtin: Vec<Entry> = ddc_model::library_sources()
        .into_iter()
        .filter_map(|s| {
            Family::parse(s)
                .ok()
                .map(|f| Entry::new(f, Source::Builtin, Arc::from(s), None))
        })
        .collect();
    let mut bad = vec![];
    let mut project = vec![];
    for (id, name) in m.families().unwrap_or_default() {
        let (Ok(mut f), Ok(def)) = (m.family(id), m.family_def(id)) else {
            bad.push(name);
            continue;
        };
        f.types = m
            .comp_types(id)
            .unwrap_or_default()
            .into_iter()
            .map(|(t, tn)| FamilyType {
                name: tn,
                values: m.comp_type_values(t).unwrap_or_default(),
            })
            .collect();
        let mut e = Entry::new(f, Source::Project, Arc::from(def.as_str()), None);
        e.in_project = true;
        e.edited = builtin
            .iter()
            .find(|b| b.fam.name == e.fam.name)
            .is_some_and(|b| b.def.trim() != e.def.trim());
        project.push(e);
    }
    let (user, more) = user.map(read_user_dir).unwrap_or_default();
    bad.extend(more);
    let names: HashSet<String> = project.iter().map(|e| e.fam.name.clone()).collect();
    let mut all = builtin;
    all.extend(project);
    all.extend(user);
    for e in &mut all {
        e.in_project = names.contains(&e.fam.name);
    }
    (all, bad)
}

/// Definition text of family `name` for loading it: the project's, else the person's own one, else
/// the built-in one.
pub fn def_of(m: &Model, name: &str) -> Option<String> {
    if let Ok(Some(id)) = m.family_id(name) {
        return m.family_def(id).ok();
    }
    if let Some((_, def, _)) = own_families().iter().find(|f| f.0.name == name) {
        return Some(def.clone());
    }
    let mut all = ddc_model::library_sources().into_iter();
    all.find(|s| Family::parse(s).is_ok_and(|f| f.name == name)).map(str::to_string)
}

/// The family `name` as loading would give it (see `def_of`).
pub fn family_of(m: &Model, name: &str) -> Option<Family> {
    if let Ok(Some(id)) = m.family_id(name) {
        return m.family(id).ok();
    }
    def_of(m, name).and_then(|d| Family::parse(&d).ok())
}

/// Labels «Family : Type» of every family the Component tool can place: the project's (all of
/// them: loaded, edited, program-defined, imported) first, then built-in and user-library
/// families the project does not have yet.
pub fn type_labels(m: &Model) -> Vec<String> {
    let mut out = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    for (id, name) in m.families().unwrap_or_default() {
        for (_, t) in m.comp_types(id).unwrap_or_default() {
            out.push(format!("{name} : {t}"));
        }
        seen.insert(name);
    }
    let user: Vec<Family> = own_families().iter().map(|f| f.0.clone()).collect();
    let own: HashSet<String> = user.iter().map(|f| f.name.clone()).collect();
    let built = ddc_model::library().unwrap_or_default().into_iter().filter(|f| !own.contains(&f.name));
    let fams = built.chain(user);
    for f in fams {
        if !seen.insert(f.name.clone()) {
            continue;
        }
        for t in &f.types {
            out.push(format!("{} : {}", f.name, t.name));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::recipes;

    #[test]
    fn recipes_are_read_from_the_text_and_missing_ones_give_an_empty_list() {
        assert!(recipes("family Door
param W length type 1m
").is_empty());
        let d = "family Door
recipe \"In stone\" default
  qty_basis area(Width * Height)
  work cwicr:core:X per 1 m2 factor 0.01 # note
  norm labour 0,8953 h/m2  machine 0.1304 h/m2
  review status(reviewed)
recipe \"Partition\"
  work a:b:c
mystery 1
";
        let r = recipes(d);
        assert_eq!(r.len(), 2);
        assert!(r[0].default && !r[1].default);
        assert_eq!(r[0].name, "In stone");
        assert_eq!(r[0].qty_basis, "area(Width * Height)");
        assert_eq!(r[0].works, vec!["cwicr:core:X per 1 m2 factor 0.01"]);
        assert_eq!((r[0].labour_h, r[0].machine_h), (Some(0.8953), Some(0.1304)));
        assert_eq!(r[0].review.as_deref(), Some("status(reviewed)"));
        assert_eq!((r[1].works.len(), r[1].review.clone()), (1, None));
        // ddcf 3 flat form: status after the name, work and resource lines beside the recipe
        let v3 = "recipe \"Cast iron\" draft pcs 1\nwork \"Cast iron\" cwicr:A_B pcs 1\nresource \"Cast iron\" cwicr:LABOUR labour h 0.5\nrecipe \"Steel\" checked pcs 1\nwork \"Steel\" cwicr:C_D pcs 1\nwork \"Steel\" cwicr:E_F pcs 2\n";
        let r = recipes(v3);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].name.as_str(), r[0].review.clone(), r[0].works.clone()), ("Cast iron", None, vec!["cwicr:A_B pcs 1".to_string()]));
        assert_eq!((r[1].review.as_deref(), r[1].works.len()), (Some("checked"), 2));
        // an indented line before any recipe and garbage numbers are ignored
        assert!(recipes("  work x
recipe
").len() <= 1);
        assert_eq!(recipes("recipe \"A\"
  norm labour abc
")[0].labour_h, None);
    }

    use super::*;

    const BOX: &str = "family Test Crate\ncategory generic\nhost floor\n\
        param S length type 400mm\ntype \"Small\" S=400mm\ntype \"Big\" S=800mm\n\
        extrude B rect(0, 0, S, S) z(0, S)\nsymbol rect(0, 0, S, S)\n";

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-complib-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn user_folder_reads_families_and_reports_bad_ones() {
        let d = tmp("user");
        std::fs::write(d.join("a.ddcf"), format!("{BOX}\n---\nfamily Broken\nparam X nonsense\n"))
            .unwrap();
        std::fs::write(d.join("notes.txt"), "family Ignored\n").unwrap();
        let (e, bad) = read_user_dir(&d);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].fam.name, "Test Crate");
        assert_eq!(e[0].source, Source::User);
        assert_eq!(e[0].path.as_deref(), Some(d.join("a.ddcf").as_path()));
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(read_user_dir(&d.join("missing")).0.is_empty());
    }

    #[test]
    fn gather_lists_all_sources_and_marks_project_and_edited() {
        let d = tmp("gather");
        std::fs::write(d.join("box.ddcf"), BOX).unwrap();
        let mut m = Model::open(":memory:").unwrap();
        m.load_library_family("Chair").unwrap();
        // the project's Table differs from the built-in one; an extra type lives only here
        let table = ddc_model::library_sources()
            .into_iter()
            .find(|s| s.contains("family Table\n"))
            .unwrap()
            .replace("param Height length type 750mm", "param Height length type 760mm");
        let tid = m.load_family(&table).unwrap();
        let vals = m.comp_type_values(m.comp_types(tid).unwrap()[0].0).unwrap();
        m.add_comp_type(tid, "Project only", &vals).unwrap();
        let (all, bad) = gather(&m, Some(&d));
        assert!(bad.is_empty(), "{bad:?}");
        let n = ddc_model::library().unwrap().len();
        let of = |s: Source| all.iter().filter(|e| e.source == s).count();
        assert_eq!((of(Source::Builtin), of(Source::Project), of(Source::User)), (n, 2, 1));
        let get = |s: Source, name: &str| all.iter().find(|e| e.source == s && e.fam.name == name).unwrap();
        assert!(get(Source::Builtin, "Table").in_project);
        assert!(!get(Source::Builtin, "Bed").in_project);
        assert!(get(Source::Project, "Table").edited);
        assert!(!get(Source::Project, "Chair").edited);
        let pt = get(Source::Project, "Table");
        assert!(pt.fam.types.iter().any(|t| t.name == "Project only"));
        assert_ne!(pt.hash, get(Source::Builtin, "Table").hash);
        assert_ne!(pt.type_hash("A"), pt.type_hash("B"));
        // every built-in family builds, so every exporter carries it
        for e in all.iter().filter(|e| e.source == Source::Builtin) {
            let f = e.formats;
            assert_eq!(f.ifc, Ready::Full, "{}", e.fam.name);
            assert_eq!(f.gltf, Ready::Full, "{}", e.fam.name);
        }
    }

    #[test]
    fn a_family_file_is_checked_then_added_to_the_user_library_whole_or_not_at_all() {
        let d = tmp("import");
        let lib = d.join("lib");
        let _ = std::fs::remove_dir_all(&lib);
        let file = |name: &str, text: &[u8]| {
            let p = d.join(name);
            std::fs::write(&p, text).unwrap();
            p
        };
        let files_in = |dir: &Path| std::fs::read_dir(dir).map_or(0, |r| r.count());
        let good = file("crate.fam", format!("\u{feff}{}", BOX.replace('\n', "\r\n")).as_bytes());
        let fams = read_family_file(&good).unwrap();
        assert_eq!((fams.len(), fams[0].fam.name.as_str(), fams[0].source), (1, "Test Crate", Source::User));
        assert_eq!(import_into_user_dir(&lib, &fams).unwrap().len(), 1);
        let (e, bad) = read_user_dir(&lib);
        assert_eq!((e.len(), e[0].fam.name.as_str(), bad.len()), (1, "Test Crate", 0));
        // the same name again is refused before anything is written
        assert_eq!(import_into_user_dir(&lib, &fams), Err(FileRefusal::Exists("Test Crate".into())));
        assert_eq!(files_in(&lib), 1);
        let broken = "family Broken\nparam X nonsense\n";
        let bad = file("bad.fam", broken.as_bytes());
        assert!(matches!(read_family_file(&bad), Err(FileRefusal::Bad(_))));
        let other = BOX.replace("Test Crate", "Other Crate");
        let mixed = file("mixed.fam", format!("{other}\n---\n{broken}").as_bytes());
        assert!(matches!(read_family_file(&mixed), Err(FileRefusal::Bad(_))), "one bad family refuses the file");
        assert!(matches!(read_family_file(&file("notes.fam", b"hello\n")), Err(FileRefusal::Empty)));
        assert!(matches!(read_family_file(&file("bin.fam", &[0xff, 0xfe, 0x00, 0x01])), Err(FileRefusal::Read(_))));
        assert!(matches!(read_family_file(&d.join("missing.fam")), Err(FileRefusal::Read(_))));
        let third = BOX.replace("Test Crate", "Third Crate");
        let two = file("two.fam", format!("---\n{other}\n---\n{third}").as_bytes());
        let both = read_family_file(&two).unwrap();
        assert_eq!(both.len(), 2);
        let twice = [both[0].clone(), both[0].clone()];
        assert_eq!(import_into_user_dir(&lib, &twice), Err(FileRefusal::Exists("Other Crate".into())));
        assert_eq!(files_in(&lib), 1, "nothing of a refused list is written");
        assert_eq!(import_into_user_dir(&lib, &both).unwrap().len(), 2);
        assert_eq!(read_user_dir(&lib).0.len(), 3);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_family_that_does_not_build_is_ready_nowhere() {
        let f = Family::parse(
            "family Flat\ncategory generic\nparam S length type 0mm\nextrude B rect(0, 0, S, S) z(0, S)\n",
        )
        .unwrap();
        let r = formats(&f);
        assert_eq!((r.ifc, r.gltf), (Ready::No, Ready::No), "{r:?}");
    }

    #[test]
    fn type_labels_list_project_families_then_the_rest_once() {
        let mut m = Model::open(":memory:").unwrap();
        let ai = "family Program Bench\ncategory furniture\nhost floor\nstatus draft\n\
            param W length type 1200mm\ntype \"1200\" W=1200mm\n\
            extrude B rect(-W / 2, -200mm, W / 2, 200mm) z(0, 450mm)\n";
        m.load_family(ai).unwrap();
        m.load_library_family("Table").unwrap();
        let l = type_labels(&m);
        assert_eq!(l[0], "Program Bench : 1200");
        assert!(l.iter().filter(|x| x.starts_with("Table : ")).count() >= 3);
        let tables: Vec<&String> = l.iter().filter(|x| *x == "Table : 1600x800").collect();
        assert_eq!(tables.len(), 1, "a family in the project is not listed twice");
        assert!(l.iter().any(|x| x.starts_with("Bed : ")));
        assert_eq!(def_of(&m, "Program Bench").as_deref().map(str::trim), Some(ai.trim()));
        assert_eq!(family_of(&m, "Bed").unwrap().name, "Bed");
    }

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../io/tests/data/step").join(name)
    }

    #[test]
    fn a_step_part_is_read_as_one_family_that_keeps_its_volume_and_reports_each_solid() {
        use ddc_geom::component::Lod;
        assert!(is_part_file(Path::new("a/B.STP")) && is_part_file(Path::new("x.glb")) && !is_part_file(Path::new("x.ddcf")));
        let seen = Arc::new(std::sync::Mutex::new(vec![]));
        let rec = seen.clone();
        let hook: StepHook = Arc::new(move |s| rec.lock().unwrap().push(s));
        let p = FileProgress { hook: Some(hook), ..FileProgress::default() };
        let got = read_part_in(&sample("box_mm.stp"), &p).unwrap();
        assert_eq!(got.len(), 1);
        let fam = &got[0].fam;
        let r = fam.resolve(&fam.types[0].values, &[]).unwrap();
        let built = fam.build(&r, Lod::Fine).unwrap();
        let (doc, _) = ddc_io::step::read_exact(&std::fs::read(sample("box_mm.stp")).unwrap()).unwrap();
        let want: f64 = doc.parts.iter().map(|q| ddc_io::exact::volume(&q.body).unwrap()).sum();
        assert!((built.volume - want).abs() <= 1e-6 * want, "{} vs {want}", built.volume);
        let stages: Vec<usize> = seen.lock().unwrap().iter().map(|s| s.stage).collect();
        assert_eq!(stages.first(), Some(&0), "{stages:?}");
        assert_eq!(stages.last(), Some(&2), "{stages:?}");
        assert!(seen.lock().unwrap().iter().any(|s| s.stage == 0 && s.total >= 1), "the solids are counted");
    }

    #[test]
    fn a_part_job_stops_at_cancel_and_refuses_what_is_no_part() {
        let p = FileProgress::default();
        p.cancel();
        assert!(matches!(read_part_in(&sample("box_mm.stp"), &p), Err(None)));
        let bad = std::env::temp_dir().join(format!("ddc-part-bad-{}.stp", std::process::id()));
        std::fs::write(&bad, "not a STEP file").unwrap();
        assert!(matches!(read_part_in(&bad, &FileProgress::default()), Err(Some(FileRefusal::Read(_)))));
        let _ = std::fs::remove_file(&bad);
    }
}
