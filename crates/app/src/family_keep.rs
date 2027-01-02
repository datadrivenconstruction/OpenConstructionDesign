// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family between projects: the project's version kept in My library, the library's version taken
//! into the project, and what differs when both have one. Nothing is replaced without a choice, and
//! a replaced library text stays in the folder `earlier`.
//!
//! Which side changed last is said only when it is known: `kept.json` beside the library holds the
//! print of the last common state and the journal step of the project at that moment. A missing or
//! damaged entry, or a project without that step, gives "different", never a side. The browser keeps
//! no such list.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_geom::component::{ddcf, parts, Family, Value};
use ddc_model::{FamilyWrite, Model};
use ddc_ui::theme::{space, Role};
use ddc_ui::{widgets, Catalog, Lang, Theme};
use sha2::{Digest, Sha256};

use crate::ai::make_family;
use crate::complib::{self, Entry, FileRefusal, Source};
use crate::editor::{Editor, OpFn};
use crate::shell::panels::browser;
use crate::shell::EditorApp;
use crate::ui_kit as kit;
use crate::web_library;

/// Folder of replaced library texts, inside the library folder.
const EARLIER: &str = "earlier";
/// Last common states, inside the library folder.
const COMMON: &str = "kept.json";
/// Most type names one line of the comparison lists.
const NAMES_MAX: usize = 6;

/// How the project's family stands to My library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// My library has none of this name.
    No,
    Same,
    /// As built in: every project has it anyway.
    BuiltIn,
    /// Changed in the project since both were the same.
    ProjectNewer,
    /// Changed in My library since both were the same.
    LibraryNewer,
    /// Not the same; which one is newer is not known, or both changed.
    Differ,
    /// No library folder here.
    NoFolder,
}

/// What to do when My library already has another version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Replace,
    Both,
}

/// A button of the block in the library card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Keep,
    Put(How),
    Take,
    File,
}

/// What differs, seen from the project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// Shape, parameters or rules.
    pub base: bool,
    /// Types of both with other values.
    pub values: Vec<String>,
    pub only_project: Vec<String>,
    pub only_library: Vec<String>,
    /// Placed elements the library's version changes.
    pub placed: usize,
}

/// The family of the project beside the one of My library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// Name in the project.
    pub name: String,
    pub kept: Kept,
    pub diff: Diff,
}

/// A family text without what does not change the family: header, comments and order of types.
#[derive(Debug, PartialEq, Eq)]
struct Shape {
    base: String,
    types: BTreeMap<String, BTreeMap<String, String>>,
}

impl Shape {
    fn of(def: &str) -> Option<Shape> {
        let def = parts::embed(def);
        let f = Family::parse(&def).ok()?;
        let text = ddcf::fmt(&def).unwrap_or_else(|_| def.clone());
        let mut depth = 0usize;
        let mut base = String::new();
        for line in text.lines() {
            let head = line.split_whitespace().next().unwrap_or("");
            match head {
                "end" => depth = depth.saturating_sub(1),
                "begin" => depth += 1,
                _ => {}
            }
            let own = depth == 0 && matches!(head, "ddcf" | "version" | "uid" | "status" | "type");
            if own || head.is_empty() || head.starts_with('#') {
                continue;
            }
            base.push_str(line.trim_end());
            base.push('\n');
        }
        let types = f.types.iter().map(|t| {
            let own = f.params.iter().filter(|p| !p.instance && p.formula.is_none());
            let values = own.map(|p| {
                let v = t.values.iter().find(|v| v.0 == p.name).map_or(&p.default, |v| &v.1);
                (p.name.clone(), value_text(v))
            });
            (t.name.clone(), values.collect::<BTreeMap<_, _>>())
        });
        Some(Shape { base, types: types.collect() })
    }

    fn print(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.base.as_bytes());
        h.update(format!("{:?}", self.types).as_bytes());
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Values pass through their text form on the way: the last digits do not count.
fn value_text(v: &Value) -> String {
    match v {
        Value::Num(x) => format!("{:.7e}", x + 0.0),
        Value::Text(s) => format!("\"{s}\""),
    }
}

fn differences(project: &Shape, library: &Shape, placed: &HashMap<String, usize>) -> Diff {
    let (p, l) = (&project.types, &library.types);
    let base = project.base != library.base;
    let values: Vec<String> = p.iter().filter(|(k, v)| l.get(*k).is_some_and(|w| w != *v)).map(|x| x.0.clone()).collect();
    let n: usize = if base { placed.values().sum() } else { values.iter().filter_map(|k| placed.get(k)).sum() };
    Diff {
        base,
        values,
        only_project: p.keys().filter(|k| !l.contains_key(*k)).cloned().collect(),
        only_library: l.keys().filter(|k| !p.contains_key(*k)).cloned().collect(),
        placed: n,
    }
}

/// Which side moved on from the last common state.
fn judge(project: &str, library: &str, common: Option<&str>) -> Kept {
    match common {
        _ if project == library => Kept::Same,
        Some(c) if c == library => Kept::ProjectNewer,
        Some(c) if c == project => Kept::LibraryNewer,
        _ => Kept::Differ,
    }
}

// ---- the last common state

fn project_uid(m: &Model) -> Option<i64> {
    m.sql().query_row("SELECT value FROM meta WHERE key='project_uid'", [], |r| r.get(0)).ok()
}

/// The last journal step: its number and its random stamp.
fn last_step(m: &Model) -> Option<(i64, i64)> {
    let q = "SELECT seq, coalesce(stamp,0) FROM op ORDER BY seq DESC LIMIT 1";
    m.sql().query_row(q, [], |r| Ok((r.get(0)?, r.get(1)?))).ok().filter(|s: &(i64, i64)| s.1 != 0)
}

fn read_common(dir: &Path) -> serde_json::Map<String, serde_json::Value> {
    let text = std::fs::read_to_string(dir.join(COMMON)).unwrap_or_default();
    match serde_json::from_str(&text) {
        Ok(serde_json::Value::Object(o)) => o,
        _ => Default::default(),
    }
}

/// The print both had last, if this project went on from that very moment: a copy made earlier, an
/// older backup or an undone step does not hold the journal step.
fn common(m: &Model, dir: &Path, name: &str) -> Option<String> {
    let all = read_common(dir);
    let e = all.get(&project_uid(m)?.to_string())?.get(name.to_lowercase())?;
    let (seq, stamp) = (e.get("seq")?.as_i64()?, e.get("stamp")?.as_i64()?);
    let there = m.sql().query_row("SELECT 1 FROM op WHERE seq=?1 AND stamp=?2", [seq, stamp], |r| r.get::<_, i64>(0));
    there.ok()?;
    Some(e.get("print")?.as_str()?.to_string())
}

/// Remembers that both have `print` now. A failed write only means "different" later.
fn note_common(m: &Model, dir: &Path, name: &str, print: &str) {
    if web_library::active() {
        return;
    }
    let (Some(uid), Some((seq, stamp))) = (project_uid(m), last_step(m)) else { return };
    let mut all = read_common(dir);
    let mine = all.entry(uid.to_string()).or_insert_with(|| serde_json::json!({}));
    if !mine.is_object() {
        *mine = serde_json::json!({});
    }
    mine[name.to_lowercase()] = serde_json::json!({ "seq": seq, "stamp": stamp, "print": print });
    let tmp = dir.join("kept.json-new");
    let text = serde_json::Value::Object(all).to_string();
    if std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, dir.join(COMMON))).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    changed();
}

/// The family has just come from My library: if both are the same, that is a common state.
pub(crate) fn note_if_same(ed: &Editor, name: &str) {
    let Some(dir) = complib::user_dir().filter(|d| !web_library::active() && d.is_dir()) else { return };
    let Some(own) = in_library(&dir, name) else { return };
    let Some(p) = project_text(&ed.model, name).and_then(|(_, t)| Shape::of(&t)) else { return };
    if Shape::of(&own.def).is_some_and(|l| l == p) {
        note_common(&ed.model, &dir, name, &p.print());
    }
}

/// [`note_if_same`] for families just placed, once each in a project and a run of the program.
pub(crate) fn note_placed(ed: &Editor, families: &[String]) {
    thread_local!(static SEEN: RefCell<HashSet<(Option<i64>, String)>> = RefCell::default());
    if families.is_empty() {
        return;
    }
    let uid = project_uid(&ed.model);
    for f in families {
        if SEEN.with(|s| s.borrow_mut().insert((uid, f.clone()))) {
            note_if_same(ed, f);
        }
    }
}

// ---- reading both sides

/// A family of the library folder.
struct Own {
    name: String,
    def: String,
    path: PathBuf,
}

fn in_library(dir: &Path, name: &str) -> Option<Own> {
    let low = name.to_lowercase();
    let all = complib::user_families(dir).0;
    all.into_iter().find(|f| f.0.name.to_lowercase() == low).map(|(f, def, path)| Own { name: f.name, def, path })
}

/// Id and name of the project's family `name`, in any letter case.
fn in_project(m: &Model, name: &str) -> Option<(i64, String)> {
    let low = name.to_lowercase();
    let all = m.families().ok()?;
    let at = all.iter().position(|f| f.1 == name).or_else(|| all.iter().position(|f| f.1.to_lowercase() == low))?;
    all.into_iter().nth(at)
}

/// Name and text of the project's family, with the types of the project.
fn project_text(m: &Model, name: &str) -> Option<(String, String)> {
    let (id, name) = in_project(m, name)?;
    Some((name, m.family_def_with_types(id).ok()?))
}

fn placed(m: &Model, family: i64) -> HashMap<String, usize> {
    let q = "SELECT t.name, count(c.id) FROM comp_type t JOIN comp c ON c.ctype=t.id WHERE t.family=?1 GROUP BY t.id";
    let Ok(mut st) = m.sql().prepare(q) else { return HashMap::new() };
    let rows = st.query_map([family], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize)));
    rows.map(|r| r.flatten().collect()).unwrap_or_default()
}

fn built_in(name: &str, shape: &Shape) -> bool {
    let all = ddc_model::library_sources();
    let own = all.into_iter().find(|s| Family::parse(s).is_ok_and(|f| f.name == name));
    own.and_then(Shape::of).is_some_and(|b| b == *shape)
}

fn compare(m: &Model, dir: Option<&Path>, name: &str) -> Option<View> {
    let (id, name) = in_project(m, name)?;
    let p = Shape::of(&m.family_def_with_types(id).ok()?)?;
    let view = |kept, diff| Some(View { name: name.clone(), kept, diff });
    let own = dir.and_then(|d| Some((d, in_library(d, &name)?)));
    let Some((dir, own)) = own else {
        let kept = match dir {
            _ if built_in(&name, &p) => Kept::BuiltIn,
            Some(_) => Kept::No,
            None => Kept::NoFolder,
        };
        return view(kept, Diff::default());
    };
    let l = Shape::of(&own.def)?;
    let kept = judge(&p.print(), &l.print(), common(m, dir, &name).as_deref());
    let diff = if kept == Kept::Same { Diff::default() } else { differences(&p, &l, &placed(m, id)) };
    view(kept, diff)
}

thread_local! {
    /// Raised by every change this program makes in the library.
    static WRITES: Cell<u64> = const { Cell::new(0) };
    static MEMO: RefCell<Vec<(Key, Option<View>)>> = const { RefCell::new(Vec::new()) };
}

type Key = (usize, (u64, u64), Option<web_time::SystemTime>, u64, String);
/// Views remembered: the library window and the parameters window may show two families.
const MEMO_MAX: usize = 4;

fn changed() {
    WRITES.with(|w| w.set(w.get() + 1));
    browser::forget_library();
}

/// The family `name` of the project beside My library; `None` when the project has none.
pub fn view(ed: &Editor, name: &str) -> Option<View> {
    let dir = complib::user_dir();
    let stamp = dir.as_deref().and_then(|d| ddc_model::fs::metadata(d).and_then(|m| ddc_model::wtime::modified(&m)).ok());
    let key: Key = (&ed.model as *const Model as usize, ed.cache_key(), stamp, WRITES.with(Cell::get), name.to_string());
    if let Some(v) = MEMO.with(|m| m.borrow().iter().find(|e| e.0 == key).map(|e| e.1.clone())) {
        return v;
    }
    let v = compare(&ed.model, dir.as_deref(), name);
    MEMO.with(|m| {
        let mut m = m.borrow_mut();
        m.truncate(MEMO_MAX - 1);
        m.insert(0, (key, v.clone()));
    });
    v
}

/// How the project's family stands to My library.
pub fn state(ed: &Editor, family: i64) -> Kept {
    let name = ed.model.families().ok().and_then(|v| v.into_iter().find(|f| f.0 == family));
    name.and_then(|f| view(ed, &f.1)).map_or(Kept::No, |v| v.kept)
}

// ---- writing

fn stem(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).take(60).collect()
}

/// Puts `text` in the place of `own`; the text replaced goes to the folder `earlier` first and its
/// file is returned. The browser holds the kept families only.
fn replace(dir: &Path, own: &Own, text: &str) -> Result<Option<PathBuf>, String> {
    if web_library::active() {
        return complib::change_in_user_dir(dir, &own.path, &own.name, Some(text)).map(|()| None);
    }
    let aside = dir.join(EARLIER);
    std::fs::create_dir_all(&aside).map_err(|e| e.to_string())?;
    let print: String = Sha256::digest(own.def.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
    let file = aside.join(format!("fam_{}_{print}.ddcf", stem(&own.name)));
    std::fs::write(&file, &own.def).map_err(|e| e.to_string())?;
    complib::change_in_user_dir(dir, &own.path, &own.name, Some(text))?;
    Ok(Some(file))
}

/// The copy of `text` that an earlier "Keep both" left under `name` and a number.
fn copy_of(dir: &Path, name: &str, text: &str) -> Option<String> {
    let shape = |t: &str| make_family::named(t, name, None).ok().and_then(|t| Shape::of(&t));
    let want = shape(text)?;
    let numbered = |n: &str| n.strip_prefix(name).and_then(|r| r.strip_prefix(' ')).is_some_and(|r| r.parse::<u32>().is_ok());
    let all = complib::user_families(dir).0;
    all.into_iter().find(|(f, def, _)| numbered(&f.name) && shape(def).as_ref() == Some(&want)).map(|f| f.0.name)
}

/// Adds `text` under the first free name after its own; the new name and file. A copy that is
/// there already is named instead, without a file.
fn beside(m: &Model, dir: &Path, name: &str, text: &str) -> Result<(String, Option<PathBuf>), String> {
    if let Some(there) = copy_of(dir, name, text) {
        return Ok((there, None));
    }
    let mut taken: HashSet<String> = complib::user_families(dir).0.into_iter().map(|f| f.0.name.to_lowercase()).collect();
    taken.extend(ddc_model::library().unwrap_or_default().into_iter().map(|f| f.name.to_lowercase()));
    taken.extend(m.families().unwrap_or_default().into_iter().map(|f| f.1.to_lowercase()));
    let new = (2..).map(|n| format!("{name} {n}")).find(|n| !taken.contains(&n.to_lowercase())).ok_or("no free name")?;
    let text = make_family::named(text, &new, None)?;
    // one id for two families would let the project's one stand in for the new one
    let uid = ddcf::uid_for(&ddcf::fmt(&text).unwrap_or_else(|_| text.clone()));
    let text = ddcf::replace_uid(&text, &uid).unwrap_or(text);
    let path = complib::keep_in_user_dir(dir, &text)?;
    Ok((new, Some(path)))
}

/// Families of a file that My library has with another content.
pub(crate) fn clashes(fams: &[Entry]) -> Vec<String> {
    let Some(dir) = complib::user_dir() else { return vec![] };
    let differs = |e: &&Entry| in_library(&dir, &e.fam.name).is_some_and(|o| Shape::of(&o.def) != Shape::of(&e.def));
    fams.iter().filter(differs).map(|e| e.fam.name.clone()).collect()
}

/// Families of a file into the library folder, whole or not at all. One My library already has as it
/// is stays; another version needs `how`. The names under which the families are there.
pub(crate) fn take_in(m: &Model, dir: &Path, fams: &[Entry], how: Option<How>) -> Result<Vec<String>, FileRefusal> {
    web_library::refresh(dir);
    let mut seen = HashSet::new();
    if let Some(e) = fams.iter().find(|e| !seen.insert(e.fam.name.to_lowercase())) {
        return Err(FileRefusal::Exists(e.fam.name.clone()));
    }
    let (mut fresh, mut other, mut names) = (vec![], vec![], vec![]);
    for e in fams {
        match in_library(dir, &e.fam.name) {
            None => fresh.push(e.clone()),
            Some(o) if Shape::of(&o.def) == Shape::of(&e.def) => {}
            Some(_) if how.is_none() => return Err(FileRefusal::Exists(e.fam.name.clone())),
            Some(o) => other.push((e, o)),
        }
        names.push(e.fam.name.clone());
    }
    let mut added = complib::import_into_user_dir(dir, &fresh)?;
    let mut put: Vec<(String, Own)> = vec![];
    for (e, own) in other {
        let done = if how == Some(How::Both) {
            beside(m, dir, &e.fam.name, &e.def).map(|(new, path)| {
                names.iter_mut().filter(|n| **n == e.fam.name).for_each(|n| *n = new.clone());
                if let Some(p) = path {
                    added.push(p);
                }
            })
        } else {
            replace(dir, &own, &e.def).map(|_| put.push((e.fam.name.clone(), own)))
        };
        if let Err(why) = done {
            for (name, own) in &put {
                let _ = complib::change_in_user_dir(dir, &own.path, name, Some(&own.def));
            }
            complib::remove_added(dir, &added);
            changed();
            return Err(FileRefusal::Write(why));
        }
    }
    changed();
    Ok(names)
}

/// The project's family into My library. Another version there is replaced or left beside it only as
/// `how` says; without it the library window opens on the family, where the person chooses.
fn put(app: &mut EditorApp, name: &str, how: Option<How>) {
    let Some((name, text)) = project_text(&app.ed.model, name) else { return };
    let Some(dir) = complib::user_dir() else {
        return browser::download_family(app, &name, Arc::from(text));
    };
    let m = &app.ed.model;
    let own = in_library(&dir, &name);
    let differs = own.as_ref().is_some_and(|o| Shape::of(&o.def) != Shape::of(&text));
    let cat = &app.sh.cat;
    let done = match (own, how) {
        (None, _) => complib::keep_in_user_dir(&dir, &text).map(|_| cat.tf("family_keep.kept", &[("name", &name)])),
        (Some(_), _) if !differs => Ok(cat.tf("family_keep.kept", &[("name", &name)])),
        (Some(_), None) => return browser::open_library_family(&name),
        (Some(o), Some(How::Replace)) => replace(&dir, &o, &text)
            .map(|old| match old {
                Some(p) => cat.tf("family_keep.replaced", &[("name", &name), ("path", &p.display().to_string())]),
                None => cat.tf("family_keep.kept", &[("name", &name)]),
            }),
        (Some(_), Some(How::Both)) => {
            beside(m, &dir, &name, &text).map(|(new, _)| cat.tf("family_keep.kept", &[("name", &new)]))
        }
    };
    let said = done.unwrap_or_else(|why| cat.tf("family_keep.failed", &[("name", &name), ("why", &why)]));
    app.ed.status = Some(said);
    changed();
    note_if_same(&app.ed, &name);
}

/// "Keep in my library" of a project family, from any place.
pub fn keep(app: &mut EditorApp, family: i64) {
    let all = app.ed.model.families().unwrap_or_default();
    let Some((_, name)) = all.into_iter().find(|f| f.0 == family) else { return };
    if state(&app.ed, family) == Kept::BuiltIn {
        app.ed.status = Some(app.sh.cat.t("family_keep.built_in"));
        return;
    }
    put(app, &name, None);
}

/// The library's version into the project, one undo step: types only the project has stay.
fn take(ed: &mut Editor, lang: Lang, name: &str) {
    let Some((id, name)) = in_project(&ed.model, name) else { return };
    let Some(own) = complib::user_dir().and_then(|d| in_library(&d, name.as_str())) else { return };
    let def = match make_family::named(&own.def, &name, None) {
        Ok(t) => parts::embed(&t),
        Err(why) => {
            ed.status = Some(Catalog::new(lang).tf("browser.family_load_failed", &[("name", &name), ("e", &why)]));
            return;
        }
    };
    let checks = ed.model.family_checks(&name, &def, FamilyWrite::Edit { overwrite_types: true });
    let checks = checks.into_iter().collect();
    let (n, d) = (name.clone(), def.clone());
    let go = move |ed: &mut Editor| write_taken(ed, lang, &n, &d);
    if !crate::family_load::later_on(&ed.model, &[("comp_family", id)], &name, checks, go) {
        write_taken(ed, lang, &name, &def);
    }
}

fn write_taken(ed: &mut Editor, lang: Lang, name: &str, def: &str) {
    let text = def.to_string();
    let f = OpFn(Arc::new(move |m: &mut Model| m.load_family_def(&text, true).map(|_| ())));
    let c = Catalog::new(lang);
    match ed.run_op(f) {
        Ok(()) => {
            ed.status = Some(c.tf("browser.family_loaded", &[("name", name)]));
            // with types only the project has, both are still not the same
            note_if_same(ed, name);
        }
        Err(e) => {
            ed.status = Some(c.tf("browser.family_load_failed", &[("name", name), ("e", &crate::said(&e))]));
        }
    }
}

/// Another tab of the browser has changed the family in My library since the card compared it: the
/// card compares again before anything is replaced.
fn moved_on(name: &str) -> bool {
    let Some(dir) = complib::user_dir().filter(|_| web_library::active()) else { return false };
    let text = || in_library(&dir, name).map(|o| o.def);
    let shown = text();
    web_library::refresh(&dir);
    changed();
    text() != shown
}

/// Does what a button of [`block`] asked for.
pub(crate) fn run(app: &mut EditorApp, name: &str, ask: Ask) {
    if matches!(ask, Ask::Put(_) | Ask::Take) && moved_on(name) {
        app.ed.status = Some(app.sh.cat.t("family_keep.differ"));
        return;
    }
    match ask {
        Ask::Keep => put(app, name, None),
        Ask::Put(how) => put(app, name, Some(how)),
        Ask::Take => {
            let lang = app.sh.cat.lang;
            take(&mut app.ed, lang, name);
        }
        Ask::File => {
            if let Some((name, text)) = project_text(&app.ed.model, name) {
                browser::download_family(app, &name, Arc::from(text));
            }
        }
    }
}

thread_local!(static ASKED: Cell<Option<i64>> = const { Cell::new(None) });

/// "Keep in my library" from a place without the app at hand: done in the next frame.
pub(crate) fn keep_soon(family: i64) {
    ASKED.with(|a| a.set(Some(family)));
}

pub(crate) fn run_asked(app: &mut EditorApp) {
    if let Some(f) = ASKED.with(Cell::take) {
        keep(app, f);
    }
}

// ---- the block in the library card

/// What the project and My library have of this family, and the choices.
pub(crate) fn block(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, e: &Entry, v: &View) -> Option<Ask> {
    if e.source == Source::Builtin || v.name.to_lowercase() != e.fam.name.to_lowercase() {
        return None;
    }
    let s = th.sem();
    let mut ask = None;
    let head = match v.kept {
        Kept::No => "family_keep.not_kept",
        Kept::Same => "family_keep.same",
        Kept::BuiltIn => "family_keep.built_in",
        Kept::ProjectNewer => "family_keep.project_newer",
        Kept::LibraryNewer => "family_keep.library_newer",
        Kept::Differ => "family_keep.differ",
        Kept::NoFolder => "family_keep.no_folder",
    };
    let small = |ui: &mut egui::Ui, text: &str| {
        widgets::wrapped_label(ui, text, th.font(Role::Small), s.text_secondary, 4);
    };
    ui.add_space(space::SM);
    widgets::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        widgets::wrapped_label(ui, &cat.t(head), th.font(Role::Body), s.text_primary, 4);
        ui.horizontal_wrapped(|ui| {
            let mut button = |ui: &mut egui::Ui, key: &str, what: Ask, tip: Option<&str>| {
                let r = kit::secondary_button(ui, cat.t(key));
                let r = match tip {
                    Some(t) => r.on_hover_text(cat.t(t)),
                    None => r,
                };
                if r.clicked() {
                    ask = Some(what);
                }
            };
            match v.kept {
                Kept::No => button(ui, "family_keep.keep", Ask::Keep, None),
                Kept::NoFolder => button(ui, "family_keep.save_file", Ask::File, None),
                Kept::Same | Kept::BuiltIn => {}
                _ => {
                    button(ui, "family_keep.replace", Ask::Put(How::Replace), None);
                    button(ui, "family_keep.take", Ask::Take, None);
                    button(ui, "family_keep.both", Ask::Put(How::Both), Some("family_keep.both_tip"));
                }
            }
            if web_library::active() && v.kept != Kept::NoFolder {
                button(ui, "family_keep.save_file", Ask::File, None);
            }
        });
        let two = matches!(v.kept, Kept::ProjectNewer | Kept::LibraryNewer | Kept::Differ);
        if two {
            let d = &v.diff;
            if d.base {
                small(ui, &cat.t("family_keep.diff_base"));
            }
            for (key, names) in [
                ("family_keep.diff_values", &d.values),
                ("family_keep.diff_project", &d.only_project),
                ("family_keep.diff_library", &d.only_library),
            ] {
                if !names.is_empty() {
                    small(ui, &cat.tf(key, &[("names", &type_names(cat, names))]));
                }
            }
            small(ui, &cat.tf("family_keep.effect", &[("n", &d.placed.to_string())]));
        }
        if web_library::active() {
            small(ui, &cat.t("family_keep.browser"));
        }
    });
    ask
}

fn type_names(cat: &Catalog, names: &[String]) -> String {
    let mut out: Vec<String> = names.iter().take(NAMES_MAX).map(|n| crate::fam_label::type_name(cat.lang, n)).collect();
    if names.len() > NAMES_MAX {
        out.push(format!("+{}", names.len() - NAMES_MAX));
    }
    out.join(", ")
}

#[cfg(test)]
#[path = "family_keep_tests.rs"]
mod tests;
