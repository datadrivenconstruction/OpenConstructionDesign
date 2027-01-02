// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The types of the project a tool can place, for every tool alike: read from the type table of
//! the elements it makes, the last used first. A new element takes the type and its size.

use super::{structx, Active, Kind, Rec};
use crate::editor::{Editor, OpFn};
use ddc_model::{Error, MemberShape, Model, TypeKind, TypeRef};
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

/// What the tool takes over from a type, or from the newest element of a type without a size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Size {
    None,
    #[serde(skip)]
    Section(MemberShape),
    /// Footings: round or not, the steps (w, l, h) bottom to top, m.
    Steps(bool, Vec<(f64, f64, f64)>),
    /// Thickness of a slab footing and its edge beam (width, depth); no edge: the tool's own.
    Raft { thick: f64, edge: Option<(f64, f64)> },
    Stair { width: f64, max_riser: f64, tread: Option<f64> },
    Railing { height: f64 },
    Ramp { width: f64, slope: f64, thick: f64, landing: f64, max_run: f64 },
}

/// Property of a type that no element has yet: the measures it was copied with.
const SIZE_KEY: &str = "DDC_Type.Size";

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectType {
    pub id: i64,
    pub name: String,
    pub size: Size,
}

impl Kind {
    /// The table of the elements the tool makes, where they take a type.
    pub fn table(self) -> Option<&'static str> {
        Some(match self {
            Kind::Column | Kind::StructColumn => "col",
            Kind::Beam | Kind::BeamSystem => "beam",
            Kind::Brace => "brace",
            Kind::Floor | Kind::StructSlab => "slab",
            Kind::Roof => "roof",
            Kind::Ceiling => "ceiling",
            Kind::Stair => "stair",
            Kind::Railing => "railing",
            Kind::Ramp => "ramp",
            Kind::Footing => "iso_footing",
            Kind::StripFooting => "strip_footing",
            Kind::Raft => "raft",
            _ => return None,
        })
    }

    pub fn type_kind(self) -> Option<TypeKind> {
        TypeKind::of_instances(self.table()?)
    }

    /// The tool a ribbon command starts.
    pub fn of_command(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.commands().contains(&id))
    }
}

/// The newest element of every type in `table`: type -> element.
pub fn newest(m: &Model, table: &str) -> HashMap<i64, i64> {
    let col = TypeKind::of_instances(table).and_then(|k| k.instance_tables().find(|t| t.0 == table)).map(|t| t.1);
    let Some(col) = col else { return HashMap::new() };
    let q = format!("SELECT {col}, max(id) FROM {table} WHERE {col} IS NOT NULL GROUP BY {col}");
    let Ok(mut st) = m.sql().prepare(&q) else { return HashMap::new() };
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
    rows.map(|r| r.flatten().collect()).unwrap_or_default()
}

type Uses = Rc<HashMap<i64, i64>>;

/// [`newest`] of the open model, read again only after a change.
pub fn newest_in(ed: &Editor, table: &'static str) -> Uses {
    type Held = ((u64, u64), usize, HashMap<&'static str, Uses>);
    thread_local!(static HELD: RefCell<Held> = RefCell::new(((0, 0), 0, HashMap::new())));
    let key = ed.cache_key();
    let at = std::ptr::from_ref(ed.model.sql()) as usize;
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        if (h.0, h.1) != (key, at) {
            *h = (key, at, HashMap::new());
        }
        h.2.entry(table).or_insert_with(|| Rc::new(newest(&ed.model, table))).clone()
    })
}

/// Every type of the project the tool can place: those it placed, the last used first, then the
/// unused ones, then those only other tools use.
pub fn list(ed: &Editor, kind: Kind) -> Vec<ProjectType> {
    let m = &ed.model;
    let (Some(table), Some(tk)) = (kind.table(), kind.type_kind()) else { return vec![] };
    let here = newest_in(ed, table);
    let elsewhere: HashSet<i64> = tk
        .instance_tables()
        .filter(|t| t.0 != table)
        .flat_map(|t| newest_in(ed, t.0).keys().copied().collect::<Vec<_>>())
        .collect();
    let mut all = m.types_of(tk, None).unwrap_or_default();
    all.sort_by_key(|t| match here.get(&t.r.id) {
        Some(e) => (0, -e),
        None => (1 + i64::from(elsewhere.contains(&t.r.id)), 0),
    });
    let sections: HashMap<i64, MemberShape> = match tk {
        TypeKind::Member => m.member_types().unwrap_or_default().into_iter().map(|t| (t.0, t.2)).collect(),
        _ => HashMap::new(),
    };
    let kept = kept_sizes(m, tk);
    all.into_iter()
        .map(|t| {
            let size = match (sections.get(&t.r.id), here.get(&t.r.id)) {
                (Some(s), _) => Size::Section(s.clone()),
                (None, Some(e)) => size_of(m, tk, *e),
                (None, None) => kept.get(&t.r.id).cloned().unwrap_or(Size::None),
            };
            ProjectType { id: t.r.id, name: t.name, size }
        })
        .collect()
}

/// The measures copied types were made with: type -> size.
fn kept_sizes(m: &Model, tk: TypeKind) -> HashMap<i64, Size> {
    if tk.scope().is_none() {
        return HashMap::new();
    }
    let Ok(mut st) = m.sql().prepare_cached("SELECT ref, value FROM prop WHERE kind='elem_type' AND key=?1") else {
        return HashMap::new();
    };
    let rows = st.query_map([SIZE_KEY], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)));
    let Ok(rows) = rows else { return HashMap::new() };
    rows.flatten().filter_map(|(id, v)| Some((id, serde_json::from_str(&v).ok()?))).collect()
}

/// The measures of type `t`: of its newest element, else those it was copied with.
fn measures(m: &Model, t: TypeRef) -> Size {
    let table = t.kind.scope().and_then(|_| t.kind.instance_tables().next());
    match table.and_then(|(table, _)| newest(m, table).get(&t.id).copied()) {
        Some(e) => size_of(m, t.kind, e),
        None => kept_sizes(m, t.kind).remove(&t.id).unwrap_or(Size::None),
    }
}

/// Notes `size` with element type `id`, until an element shows it.
pub(super) fn keep_size(m: &mut Model, id: i64, size: &Size) -> Result<(), Error> {
    if matches!(size, Size::None | Size::Section(_)) {
        return Ok(());
    }
    let text = serde_json::to_string(size).map_err(|e| Error::Invalid(e.to_string()))?;
    m.set_prop("elem_type", id, SIZE_KEY, Some((Value::Text(text), "")))
}

fn size_of(m: &Model, tk: TypeKind, id: i64) -> Size {
    let size = match tk {
        TypeKind::IsoFooting => m.footing(id).map(|f| Size::Steps(f.round, f.steps.iter().map(|s| (s.w, s.l, s.h)).collect())),
        TypeKind::StripFooting => m.strip_footing(id).map(|f| Size::Steps(false, vec![(f.width, f.width, f.depth)])),
        TypeKind::Raft => m.raft(id).map(|r| Size::Raft { thick: r.thickness, edge: Some((r.edge_width, r.edge_depth)) }),
        TypeKind::Stair => {
            m.stair(id).map(|s| Size::Stair { width: s.width, max_riser: s.max_riser, tread: s.tread })
        }
        TypeKind::Railing => m.railing(id).map(|r| Size::Railing { height: r.height }),
        TypeKind::Ramp => m.ramp(id).map(|r| Size::Ramp {
            width: r.width,
            slope: r.slope,
            thick: r.thickness,
            landing: r.landing,
            max_run: r.max_run,
        }),
        _ => return Size::None,
    };
    size.unwrap_or(Size::None)
}

/// The type labels of the tool: its own, then those of the project it does not name itself.
pub(super) fn labels(mut own: Vec<String>, project: &[ProjectType], bare: impl Fn() -> String) -> Vec<String> {
    // a tool without a type of its own starts with none chosen
    if own.is_empty() && !project.is_empty() {
        own.push(bare());
    }
    for t in project {
        if !own.contains(&t.name) {
            own.push(t.name.clone());
        }
    }
    own
}

/// The type of a new element: one of the project by its id, else the tool's own by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub id: Option<i64>,
    pub name: String,
}

impl From<&str> for Pick {
    fn from(name: &str) -> Self {
        Pick { id: None, name: name.to_string() }
    }
}

impl Pick {
    /// The layered type to use and the operations that made it.
    pub fn slab(&self, m: &mut Model) -> Result<(i64, usize), Error> {
        match self.id {
            Some(id) => known(m, TypeRef::new(TypeKind::Slab, id)),
            None => super::ensure_slab_type(m, &self.name),
        }
    }

    /// The section to use and the operations that made it.
    pub fn member(&self, m: &mut Model) -> Result<(i64, usize), Error> {
        match self.id {
            Some(id) => known(m, TypeRef::new(TypeKind::Member, id)),
            None => super::column::ensure_member(m, &self.name),
        }
    }
}

fn known(m: &Model, t: TypeRef) -> Result<(i64, usize), Error> {
    match m.type_info(t)? {
        Some(_) => Ok((t.id, 0)),
        None => Err(Error::Invalid("no such type".into())),
    }
}

/// Brings the armed tool up to the model, see [`follow`].
pub(crate) fn follow_type(ed: &mut Editor) {
    let key = ed.cache_key();
    if !ed.model_tool().is_some_and(|a| a.read_at != key && a.kind.type_kind().is_some()) {
        return;
    }
    let said = crate::interact::sessions::model_tool::with(ed, |ed, a| follow(ed, a)).flatten();
    if said.is_some() {
        ed.status = said;
    }
}

/// Reads the types anew after a change of the model. The chosen one is found by its id, whatever
/// its name and section are now; one that is gone gives way to the first of the tool, with a word.
pub(super) fn follow(ed: &Editor, a: &mut Active) -> Option<String> {
    let key = ed.cache_key();
    if a.read_at == key || a.kind.type_kind().is_none() {
        return None;
    }
    a.read_at = key;
    let was = a.pick();
    a.project = list(ed, a.kind);
    let bare = a.t(&format!("tool.{}", a.kind.key()));
    a.types = labels(super::own_types(ed, a.kind, &a.cat), &a.project, || bare.clone());
    let now = was.id.and_then(|id| a.project.iter().find(|t| t.id == id)).cloned();
    if let Some(t) = now {
        let section = |own: (String, MemberShape)| match &t.size {
            Size::Section(s) if own.0 == was.name => (t.name.clone(), s.clone()),
            _ => own,
        };
        a.own = a.own.take().map(section);
        a.opts.ty = a.types.iter().position(|n| *n == t.name).unwrap_or(0);
        a.held = Some((t.name, t.id));
        return None;
    }
    a.held = None;
    if let Some(i) = a.types.iter().position(|n| *n == was.name) {
        a.opts.ty = i;
        return None;
    }
    // a type of the country's library went with the undo of its first element: it is offered still
    let layered = a.kind.type_kind() == Some(TypeKind::Slab);
    let of_library = || {
        let all = ["slab", "roof"].into_iter().flat_map(|of| ed.model.country_types(of).unwrap_or_default());
        all.into_iter().any(|t| t.name == was.name)
    };
    if !was.name.is_empty() && (was.id.is_none() || layered && of_library()) {
        // of the country's library, not in the project yet
        a.opts.ty = a.types.len();
        a.types.push(was.name);
        return None;
    }
    (a.opts.ty, a.own) = (0, None);
    a.take_size();
    let other = if a.type_name().is_empty() { bare } else { a.type_name().to_string() };
    was.id.map(|_| a.cat.tf("ribbon.types.gone", &[("name", &was.name), ("other", &other)]))
}

impl Active {
    /// The chosen type, when the project has it.
    pub fn project_type(&self) -> Option<&ProjectType> {
        let p = self.pick();
        self.project.iter().find(|t| p.id == Some(t.id))
    }

    /// The type of the next element.
    pub fn pick(&self) -> Pick {
        let name = self.type_name().to_string();
        let held = self.held.as_ref().filter(|h| h.0 == name).map(|h| h.1);
        let id = held.or_else(|| self.project.iter().find(|t| t.name == name).map(|t| t.id));
        Pick { id, name }
    }

    /// The size of the chosen type: the project's, else the tool's own of that name.
    pub fn held_size(&self) -> Size {
        match self.project_type().map(|t| &t.size) {
            None | Some(Size::None) => own_size(self.kind, self.type_name()),
            Some(s) => s.clone(),
        }
    }

    /// What to say of a chosen type whose measures nobody knows; the option bar shows those of
    /// stairs, railings and ramps.
    pub fn no_size_note(&self) -> Option<String> {
        let blind = matches!(self.kind, Kind::Footing | Kind::StripFooting | Kind::Raft);
        if !blind || self.project_type().is_none() || self.held_size() != Size::None {
            return None;
        }
        let first = structx::types(self.kind).into_iter().next()?;
        Some(self.cat.tf("ribbon.types.no_size", &[("name", self.type_name()), ("size", &first)]))
    }

    /// Chooses the type `name`, of the project under `id`, and takes over its size.
    pub fn take_type(&mut self, name: &str, id: Option<i64>) {
        self.held = id.map(|id| (name.to_string(), id));
        self.opts.ty = self.types.iter().position(|t| t == name).unwrap_or_else(|| {
            self.types.push(name.to_string());
            self.types.len() - 1
        });
        self.take_size();
    }

    /// The option fields follow the chosen type.
    pub fn take_size(&mut self) {
        let size = match self.project_type() {
            Some(t) => t.size.clone(),
            None if self.kind == Kind::Railing => {
                super::railing::named(self.type_name()).map_or(Size::None, |height| Size::Railing { height })
            }
            None => return,
        };
        let o = &mut self.opts;
        match size {
            Size::Stair { width, max_riser, tread } => {
                (o.width, o.max_riser) = (width, max_riser);
                o.tread = tread.unwrap_or(o.tread);
                // the next stair starts with them too
                self.steps = (o.max_riser, o.tread);
            }
            Size::Railing { height } => o.height = height,
            Size::Ramp { width, slope, thick, landing, max_run } => {
                (o.width, o.slope, o.thick) = (width, slope * 100.0, thick);
                (o.landing, o.max_run) = (landing, max_run);
            }
            Size::Raft { edge, .. } => (o.width, o.height) = edge.unwrap_or((o.width, o.height)),
            Size::None | Size::Section(_) | Size::Steps(..) => {}
        }
    }
}

/// `r`, whose elements take the chosen type in the same undo step. Floors, roofs and members find
/// theirs on their own ([`Pick`]).
pub(super) fn typed(a: &Active, r: Rec) -> Rec {
    let (Some(table), Some(tk)) = (a.kind.table(), a.kind.type_kind()) else { return r };
    let Some(id) = a.pick().id.filter(|_| tk.scope().is_some()) else { return r };
    Rec::new(r.label, move |m| {
        let above = |m: &Model, last: i64| -> Vec<i64> {
            let q = format!("SELECT id FROM {table} WHERE id>?1 ORDER BY id");
            let Ok(mut st) = m.sql().prepare(&q) else { return vec![] };
            let rows = st.query_map([last], |r| r.get(0));
            rows.map(|r| r.flatten().collect()).unwrap_or_default()
        };
        let last = above(m, i64::MIN).last().copied().unwrap_or(0);
        let n = (r.f)(m)?;
        let made = above(m, last);
        if made.is_empty() {
            return Ok(n);
        }
        m.set_instances_type(table, &made, TypeRef::new(tk, id))?;
        Ok(n + 1)
    })
}

/// The first free name of `base`, `base 2`, `base 3`... among `taken`.
fn free_name(base: &str, taken: &[String]) -> String {
    let free = |n: &String| !taken.contains(n);
    std::iter::once(base.to_string())
        .chain((2..=taken.len() + 2).map(|k| format!("{base} {k}")))
        .find(free)
        .unwrap_or_else(|| base.to_string())
}

/// Runs one model write that makes a type: one undo step.
fn write(ed: &mut Editor, f: impl Fn(&mut Model) -> Result<i64, Error> + Send + Sync + 'static) -> Result<i64, String> {
    let made = Arc::new(AtomicI64::new(0));
    let out = made.clone();
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        out.store(f(m)?, Ordering::Relaxed);
        Ok(())
    })))
    .map_err(|e| crate::said(&e))?;
    Ok(made.load(Ordering::Relaxed))
}

/// A copy of project type `t` under the next free name, with its measures: id and name.
pub fn copy(ed: &mut Editor, t: TypeRef) -> Result<(i64, String), String> {
    let all = ed.model.types_of(t.kind, None).map_err(|e| crate::said(&e))?;
    let base = all.iter().find(|x| x.r == t).map(|x| x.name.clone()).unwrap_or_default();
    let taken: Vec<String> = all.into_iter().map(|x| x.name).collect();
    let name = free_name(&base, &taken);
    let (new, size) = (name.clone(), measures(&ed.model, t));
    let id = write(ed, move |m| {
        let id = m.duplicate_type_ref(t, &new)?.id;
        keep_size(m, id, &size)?;
        Ok(id)
    })?;
    Ok((id, name))
}

/// A new type of the project like the one named `of`: a copy of it when the project has it, else
/// the tool's own type of that name comes in and is copied.
pub fn add(ed: &mut Editor, kind: Kind, of: &str) -> Result<(i64, String), String> {
    let tk = kind.type_kind().ok_or_else(|| kind.key().to_string())?;
    let all = ed.model.types_of(tk, None).map_err(|e| crate::said(&e))?;
    if let Some(t) = all.iter().find(|t| t.name == of) {
        return copy(ed, t.r);
    }
    let mut taken: Vec<String> = all.into_iter().map(|t| t.name).collect();
    let scope = tk.scope();
    let size = own_size(kind, of);
    // the tool's own type keeps its name: the new one is told apart from it
    if scope.is_none() || size != Size::None {
        taken.push(of.to_string());
    }
    let name = free_name(of, &taken);
    let (new, base) = (name.clone(), of.to_string());
    let id = write(ed, move |m| {
        let from = match scope {
            Some(s) => {
                let id = m.elem_type_add(s, &new)?;
                keep_size(m, id, &size)?;
                return Ok(id);
            }
            None if tk == TypeKind::Member => super::column::ensure_member(m, &base)?.0,
            None => super::ensure_slab_type(m, &base)?.0,
        };
        m.duplicate_type_ref(TypeRef::new(tk, from), &new).map(|t| t.id)
    })?;
    Ok((id, name))
}

/// The outline of a type for a small picture, any scale: loops of (x, y), y up.
pub fn outline(size: &Size) -> Vec<Vec<(f64, f64)>> {
    match size {
        Size::Section(s) => {
            let (outer, hole) = s.rings();
            std::iter::once(outer).chain(hole).map(|r| r.iter().map(|p| (p.x, p.y)).collect()).collect()
        }
        Size::Steps(round, steps) => steps
            .iter()
            .map(|&(w, l, _)| match round {
                true => (0..32).map(|i| f64::from(i) * std::f64::consts::TAU / 32.0).map(|a| (w / 2.0 * a.cos(), w / 2.0 * a.sin())).collect(),
                false => vec![(-w / 2.0, -l / 2.0), (w / 2.0, -l / 2.0), (w / 2.0, l / 2.0), (-w / 2.0, l / 2.0)],
            })
            .collect(),
        _ => vec![],
    }
}

/// The size of the tool's own type `name`, as [`Size`] of a project's one.
pub fn own_size(kind: Kind, name: &str) -> Size {
    match kind {
        Kind::Column | Kind::StructColumn | Kind::Beam | Kind::BeamSystem | Kind::Brace => {
            super::column::shape_named(name).map_or(Size::None, Size::Section)
        }
        Kind::Footing | Kind::StripFooting => structx::own_steps(kind, name).map_or(Size::None, |s| Size::Steps(s.0, s.1)),
        Kind::Raft => structx::own_raft(name).map_or(Size::None, |thick| Size::Raft { thick, edge: None }),
        _ => Size::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick::defaults::track;
    use crate::shell::EditorApp;

    /// The riser and the going of a stair are not among the remembered fields: they are the type's.
    #[test]
    fn a_remembered_type_brings_its_measures_back() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        let id = a.ed.model.elem_type_add("stair", "S-1").unwrap();
        keep_size(&mut a.ed.model, id, &Size::Stair { width: 1.1, max_riser: 0.15, tread: Some(0.31) }).unwrap();
        a.run("arch.stair");
        track(&mut a);
        a.ed.model_tool_mut().unwrap().take_type("S-1", Some(id));
        track(&mut a);
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        track(&mut a);
        a.run("arch.stair");
        track(&mut a);
        let t = a.ed.model_tool().unwrap();
        assert_eq!((t.type_name(), t.opts.width, t.opts.max_riser, t.opts.tread), ("S-1", 1.1, 0.15, 0.31));
    }

    /// The type comes from the last session, not from the ribbon's list.
    #[test]
    fn a_footing_armed_with_a_remembered_type_of_no_size_says_so() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.quick.ux = Default::default();
        a.ed.model.elem_type_add("iso_footing", "F-1").unwrap();
        a.run("str.footing");
        track(&mut a);
        assert_eq!(a.ed.status, None, "a size of the tool itself is known");
        let key = format!("tool.{}", a.ed.model_tool().unwrap().title());
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        track(&mut a);
        a.quick.ux.set(&key, "type", "F-1");
        a.run("str.footing");
        track(&mut a);
        let t = a.ed.model_tool().unwrap();
        assert_eq!(t.type_name(), "F-1");
        let note = t.no_size_note().expect("nobody knows its size");
        assert_eq!(a.ed.status, Some(note));
    }
}
