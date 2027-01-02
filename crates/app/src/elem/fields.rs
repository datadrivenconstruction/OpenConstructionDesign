// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stored properties that are not one number: shapes, levels, materials, names, choices.
//! One table line per property. The element API lists and sets them next to the panel rows, so
//! the panel and the AI tools write through one setter, and every write is the kind's own model
//! edit: one undo step, same id, everything not named stays.

use crate::edit3d::grips::{ceiling_spec, opening_row, wall_spec};
use crate::geom_props::{ceiling_edit, curtain_edit, room_spec, wall_edit};
use crate::struct_props::truss_panels;
use ddc_model::{
    AnnoShape, BeamJoin, BeamLayout, CompHost, Error, FootingStep, Just, MepShape, Model, RailingHost, RebarFaces,
    RebarHook, RebarLayout, RebarPath, RebarPos, RebarShape, RoofKind, SlabSlope, SolidIfc, StairShape, Swing,
    TextAlign, TextNote, TrussChord, TrussWeb, WallSpec,
};
use ddc_geom::roof_shape::{self, Preset};
use serde_json::{json, Value as J};

type P2 = (f64, f64);
type P3 = (f64, f64, f64);
/// `Err`: this element has no such property (a spiral radius of a straight stair).
pub type Get = fn(&Model, i64) -> Result<String, Error>;
pub type Set = fn(&mut Model, i64, &str) -> Result<(), Error>;

#[derive(Clone, Copy)]
pub struct Field {
    pub table: &'static str,
    pub name: &'static str,
    pub kind: &'static str,
    pub unit: &'static str,
    /// Stored columns and spec fields this property stands for.
    pub cols: &'static [&'static str],
    pub get: Get,
    pub set: Set,
}

fn bad<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(msg.into()))
}

fn none<T>(what: &str) -> Result<T, Error> {
    bad(format!("not a property of this element: {what}"))
}

/// A value and its text form.
trait Val: Sized {
    const FORM: &'static str;
    fn put(&self) -> J;
    fn take(v: &J) -> Option<Self>;
    fn read(t: &str) -> Option<Self> {
        Self::take(&serde_json::from_str(t).ok()?)
    }
    fn text(&self) -> String {
        match self.put() {
            J::String(s) => s,
            v => v.to_string(),
        }
    }
}

impl Val for f64 {
    const FORM: &'static str = "a number";
    fn put(&self) -> J {
        if self.fract() == 0.0 && self.abs() < 1e15 {
            json!(*self as i64)
        } else {
            json!(*self)
        }
    }
    fn take(v: &J) -> Option<Self> {
        v.as_f64().filter(|x| x.is_finite())
    }
    fn read(t: &str) -> Option<Self> {
        ddc_model::num_text::parse_stored(t)
    }
}

macro_rules! whole {
    ($($t:ty),*) => {$(
        impl Val for $t {
            const FORM: &'static str = "a whole number";
            fn put(&self) -> J {
                json!(*self)
            }
            fn take(v: &J) -> Option<Self> {
                <$t>::try_from(v.as_i64()?).ok()
            }
        }
    )*};
}
whole!(i64, u32, usize);

impl Val for bool {
    const FORM: &'static str = "yes or no";
    fn put(&self) -> J {
        json!(if *self { "yes" } else { "no" })
    }
    fn take(v: &J) -> Option<Self> {
        match v {
            J::Bool(b) => Some(*b),
            J::String(s) => Self::read(s),
            _ => None,
        }
    }
    fn read(t: &str) -> Option<Self> {
        match t.to_lowercase().as_str() {
            "yes" | "true" | "1" => Some(true),
            "no" | "false" | "0" => Some(false),
            _ => None,
        }
    }
}

impl Val for String {
    const FORM: &'static str = "text";
    fn put(&self) -> J {
        json!(self)
    }
    fn take(v: &J) -> Option<Self> {
        v.as_str().map(str::to_string)
    }
    fn read(t: &str) -> Option<Self> {
        Some(t.to_string())
    }
}

impl Val for P2 {
    const FORM: &'static str = "[x,y]";
    fn put(&self) -> J {
        J::Array(vec![self.0.put(), self.1.put()])
    }
    fn take(v: &J) -> Option<Self> {
        match v.as_array()?.as_slice() {
            [x, y] => Some((f64::take(x)?, f64::take(y)?)),
            _ => None,
        }
    }
}

impl Val for P3 {
    const FORM: &'static str = "[x,y,z]";
    fn put(&self) -> J {
        J::Array(vec![self.0.put(), self.1.put(), self.2.put()])
    }
    fn take(v: &J) -> Option<Self> {
        match v.as_array()?.as_slice() {
            [x, y, z] => Some((f64::take(x)?, f64::take(y)?, f64::take(z)?)),
            _ => None,
        }
    }
}

impl<T: Val> Val for Vec<T> {
    const FORM: &'static str = "a list such as [[x,y],...]";
    fn put(&self) -> J {
        J::Array(self.iter().map(Val::put).collect())
    }
    fn take(v: &J) -> Option<Self> {
        v.as_array()?.iter().map(T::take).collect()
    }
}

impl<T: Val> Val for Option<T> {
    const FORM: &'static str = T::FORM;
    fn put(&self) -> J {
        self.as_ref().map_or(json!("none"), Val::put)
    }
    fn take(v: &J) -> Option<Self> {
        match v {
            J::Null => Some(None),
            J::String(s) => Self::read(s),
            v => T::take(v).map(Some),
        }
    }
    fn read(t: &str) -> Option<Self> {
        match t {
            "" | "none" | "null" => Some(None),
            t => T::read(t).map(Some),
        }
    }
}

impl Val for FootingStep {
    const FORM: &'static str = "[width,length,height]";
    fn put(&self) -> J {
        (self.w, self.l, self.h).put()
    }
    fn take(v: &J) -> Option<Self> {
        P3::take(v).map(|(w, l, h)| FootingStep { w, l, h })
    }
}

fn read<T: Val>(t: &str) -> Result<T, Error> {
    let t = t.trim();
    T::read(t).ok_or_else(|| {
        let shown: String = t.chars().take(60).collect();
        Error::Invalid(format!("not a value: '{shown}'; give {}", T::FORM))
    })
}

/// A number with or without its unit: "35", "35 deg", "1 %".
pub(super) fn bare<'a>(t: &'a str, units: &[&str]) -> &'a str {
    let t = t.trim();
    units.iter().find_map(|u| t.strip_suffix(u)).unwrap_or(t).trim()
}

fn degrees(rad: f64) -> String {
    ((rad.to_degrees() * 1e9).round() / 1e9).text()
}

fn level_text(m: &Model, id: i64) -> Result<String, Error> {
    Ok(m.sql().query_row("SELECT name FROM level WHERE id=?1", [id], |r| r.get(0))?)
}

/// An exact name, `level:3` or the id.
fn level_of(m: &Model, t: &str) -> Result<i64, Error> {
    let t = t.trim();
    let mut st = m.sql().prepare("SELECT id, name FROM level ORDER BY elevation")?;
    let all: Vec<(i64, String)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let by_id = t.strip_prefix("level:").unwrap_or(t).trim().parse::<i64>().ok();
    all.iter()
        .find(|l| l.1 == t)
        .or_else(|| all.iter().find(|l| Some(l.0) == by_id))
        .map(|l| l.0)
        .ok_or_else(|| {
            let have: Vec<&str> = all.iter().map(|l| l.1.as_str()).collect();
            Error::Invalid(format!("no level '{t}'; the levels are: {}", have.join(", ")))
        })
}

fn opt_level_text(m: &Model, id: Option<i64>) -> Result<String, Error> {
    id.map_or(Ok("none".into()), |id| level_text(m, id))
}

fn opt_level_of(m: &Model, t: &str) -> Result<Option<i64>, Error> {
    match t.trim() {
        "" | "none" => Ok(None),
        t => level_of(m, t).map(Some),
    }
}

/// A name written in another case is the project's own name of that material.
fn material_of(m: &Model, t: &str) -> Result<String, Error> {
    if t.trim().is_empty() {
        return bad("a material needs a name");
    }
    Ok(crate::ai::materials::canon(&crate::ai::materials::names(m), t.trim()))
}

fn word<T: Copy>(t: &str, all: &[T], name: fn(T) -> &'static str) -> Result<T, Error> {
    let w = t.trim().to_lowercase();
    all.iter().copied().find(|x| name(*x) == w).ok_or_else(|| {
        let have: Vec<&str> = all.iter().map(|x| name(*x)).collect();
        Error::Invalid(format!("'{}' is not a choice: {}", t.trim(), have.join(", ")))
    })
}

const JOINS: &[BeamJoin] = &[BeamJoin::Auto, BeamJoin::Butt, BeamJoin::Miter, BeamJoin::Cope, BeamJoin::None];
const WEBS: &[TrussWeb] = &[TrussWeb::Pratt, TrussWeb::Howe, TrussWeb::Warren];
const CHORDS: &[TrussChord] = &[TrussChord::Flat, TrussChord::Pitched];
const JUSTS: &[Just] = &[Just::Neg, Just::Center, Just::Pos];

fn just_word(j: Just) -> &'static str {
    match j {
        Just::Neg => "bottom",
        Just::Center => "center",
        Just::Pos => "top",
    }
}

/// One table line: how the text is read from and written into the element.
macro_rules! field {
    ($t:expr, $n:expr, $k:expr, $u:expr, [$($c:expr),*], $get:expr, $set:expr) => {
        Field { table: $t, name: $n, kind: $k, unit: $u, cols: &[$($c),*], get: $get, set: $set }
    };
}

/// A value held as it is at `$($p)+` of the spec.
macro_rules! plain {
    ($t:expr, $n:expr, $k:expr, $u:expr, [$($c:expr),*], $r:path, $w:path, $($p:tt)+) => {
        field!($t, $n, $k, $u, [$($c),*],
            |m, id| Ok($r(m, id)?.$($p)+.text()),
            |m, id, t| { let mut s = $r(m, id)?; s.$($p)+ = read(t)?; $w(m, id, &s) })
    };
}
macro_rules! level {
    ($t:expr, $r:path, $w:path) => { level!($t, "level", level, $r, $w) };
    ($t:expr, $n:expr, $p:ident, $r:path, $w:path) => {
        field!($t, $n, "level", "", [$n],
            |m, id| level_text(m, $r(m, id)?.$p),
            |m, id, t| { let mut s = $r(m, id)?; s.$p = level_of(m, t)?; $w(m, id, &s) })
    };
}
macro_rules! opt_level {
    ($t:expr, $n:expr, $p:ident, $r:path, $w:path) => {
        field!($t, $n, "level", "or none", [$n],
            |m, id| opt_level_text(m, $r(m, id)?.$p),
            |m, id, t| { let mut s = $r(m, id)?; s.$p = opt_level_of(m, t)?; $w(m, id, &s) })
    };
}
macro_rules! material {
    ($t:expr, $r:path, $w:path) => {
        field!($t, "material", "material", "", ["material"],
            |m, id| Ok($r(m, id)?.material),
            |m, id, t| { let mut s = $r(m, id)?; s.material = material_of(m, t)?; $w(m, id, &s) })
    };
}
macro_rules! choice {
    ($t:expr, $n:expr, $all:expr, $r:path, $w:path, $p:ident) => {
        field!($t, $n, "choice", "", [$n],
            |m, id| Ok($r(m, id)?.$p.text().to_string()),
            |m, id, t| { let mut s = $r(m, id)?; s.$p = word(t, $all, |x| x.text())?; $w(m, id, &s) })
    };
}
/// A value of one variant: `$v` is matched on part `$p` of the spec, `$x` is the value inside.
macro_rules! inside {
    ($t:expr, $n:expr, $k:expr, $u:expr, [$($c:expr),*], $r:path, $w:path, $p:ident, $v:pat => $x:ident) => {
        field!($t, $n, $k, $u, [$($c),*],
            |m, id| match &$r(m, id)?.$p { $v => Ok($x.text()), _ => none($n) },
            |m, id, t| {
                let mut s = $r(m, id)?;
                match &mut s.$p { $v => *$x = read(t)?, _ => return none($n) }
                $w(m, id, &s)
            })
    };
}

fn wall_w(m: &mut Model, id: i64, s: &WallSpec) -> Result<(), Error> {
    wall_edit(m, id, |x| *x = s.clone())
}

fn curtain_r(m: &Model, id: i64) -> Result<ddc_model::CurtainSpec, Error> {
    Ok(m.curtain_layout(id)?.spec)
}

fn curtain_w(m: &mut Model, id: i64, s: &ddc_model::CurtainSpec) -> Result<(), Error> {
    curtain_edit(m, id, |x| {
        *x = s.clone();
        Ok(())
    })
}

const PANEL_FORM: &str = "[[u,v,kind],...] with kind glazed|solid|door|window|empty";
const MULLION_FORM: &str = "[[u|v,line,segment or null,section],...] with section [w,d], a diameter, none or default";

fn json_list(t: &str, form: &str) -> Result<Vec<J>, Error> {
    let shown: String = t.trim().chars().take(60).collect();
    match serde_json::from_str::<J>(t.trim()) {
        Ok(J::Array(v)) => Ok(v),
        _ => bad(format!("not a value: '{shown}'; give {form}")),
    }
}

/// Panels that are not plain glass, by their cell (u, v) in the grid.
fn cw_panels_get(m: &Model, id: i64) -> Result<String, Error> {
    let l = m.curtain_layout(id)?;
    let v: Vec<J> = l
        .layout
        .cells
        .iter()
        .zip(&l.panels)
        .filter(|(_, p)| p.kind != ddc_model::PanelKind::default())
        .map(|(c, p)| json!([c.i, c.j, p.kind.as_str()]))
        .collect();
    Ok(J::Array(v).to_string())
}

/// The curtain window's edit of the wall as it opens now.
fn curtain_now(m: &Model, id: i64, saved: ddc_geom::curtain_edit::CurtainEdit) -> Result<ddc_geom::curtain_edit::CurtainEdit, Error> {
    let l = m.curtain_layout(id)?;
    crate::edit_bind::curtain_start(Some(saved), &l)
        .map(|x| x.1)
        .ok_or_else(|| Error::Invalid(format!("curtain wall {id} has no axis")))
}

/// A wall the curtain window has edited takes its panels from that edit: the kinds go through
/// the window's own `set_panel` (a door must reach the bottom) and are saved as the window saves.
fn cw_panels_in_edit(m: &mut Model, id: i64, saved: ddc_geom::curtain_edit::CurtainEdit, t: &str) -> Result<(), Error> {
    use ddc_geom::curtain_edit::PanelType;
    let start = curtain_now(m, id, saved)?;
    let mut e = start.clone();
    for x in json_list(t, PANEL_FORM)? {
        let (Some(i), Some(j), Some(kind)) =
            (x.get(0).and_then(J::as_u64), x.get(1).and_then(J::as_u64), x.get(2).and_then(J::as_str))
        else {
            return bad(format!("not a panel: {x}; give {PANEL_FORM}"));
        };
        let kind = PanelType::parse(&kind.trim().to_lowercase())
            .ok_or_else(|| Error::Invalid(format!("'{kind}' is not a panel kind: glazed, solid, door, window, empty")))?;
        e.set_panel((i as usize, j as usize), kind).map_err(|why| Error::Invalid(format!("panel {i},{j}: {why}")))?;
    }
    if e == start {
        return Ok(());
    }
    m.save_curtain_edit(id, &e)
}

/// The same write as the panel's type row: the cell keeps its name and door swing.
fn cw_panels_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    if let Some(saved) = m.curtain_edit(id)? {
        return cw_panels_in_edit(m, id, saved, t);
    }
    let l = m.curtain_layout(id)?;
    // a cell named twice keeps its last kind
    let mut edits = std::collections::BTreeMap::new();
    for e in json_list(t, PANEL_FORM)? {
        let (Some(i), Some(j), Some(kind)) =
            (e.get(0).and_then(J::as_u64), e.get(1).and_then(J::as_u64), e.get(2).and_then(J::as_str))
        else {
            return bad(format!("not a panel: {e}; give {PANEL_FORM}"));
        };
        let kind = ddc_model::PanelKind::parse(&kind.trim().to_lowercase())
            .ok_or_else(|| Error::Invalid(format!("'{kind}' is not a panel kind: glazed, solid, door, window, empty")))?;
        let at = l
            .layout
            .cells
            .iter()
            .position(|c| c.i as u64 == i && c.j as u64 == j)
            .ok_or_else(|| Error::Invalid(format!("curtain wall {id}: no cell {i},{j}")))?;
        let mut p = l.panels[at].clone();
        p.kind = kind;
        edits.insert((i as u32, j as u32), (at, p));
    }
    let edits: Vec<_> = edits.into_iter().filter(|(_, (at, p))| l.panels[*at] != *p).map(|((i, j), (_, p))| (i, j, p)).collect();
    m.set_curtain_panels(id, &edits)
}

fn cw_section_json(s: &ddc_model::MullionSection) -> J {
    match *s {
        ddc_model::MullionSection::None => json!("none"),
        ddc_model::MullionSection::Rect { w, d } => json!([w, d]),
        ddc_model::MullionSection::Circle { d } => json!(d),
    }
}

/// Profiles of single grid lines or segments that differ from the wall's own mullion.
fn cw_mullions_get(m: &Model, id: i64) -> Result<String, Error> {
    if m.curtain_edit(id)?.is_some() {
        let w = curtain_window(m, id)?;
        let v: Vec<J> = w.e.mullion.iter().map(|(&(vert, k, g), sec)| json!([cw_dir(vert), k, g, cw_section_json(sec)])).collect();
        return Ok(J::Array(v).to_string());
    }
    let s = curtain_r(m, id)?;
    let mut v = vec![];
    for (d, over) in [("u", &s.lines.u), ("v", &s.lines.v)] {
        v.extend(over.iter().map(|(k, seg, sec)| json!([d, k, seg, cw_section_json(sec)])));
    }
    Ok(J::Array(v).to_string())
}

/// The wall edit the panel's mullion rows make: the listed lines change, the others stay.
fn cw_mullions_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    if m.curtain_edit(id)?.is_some() {
        return cw_mullions_in_edit(m, id, t);
    }
    let want = json_list(t, MULLION_FORM)?;
    curtain_edit(m, id, |s| {
        for e in &want {
            let (Some(d), Some(k), Some(sec)) = (e.get(0).and_then(J::as_str), e.get(1).and_then(J::as_u64), e.get(3))
            else {
                return bad(format!("not a mullion: {e}; give {MULLION_FORM}"));
            };
            let seg = match e.get(2) {
                None | Some(J::Null) => None,
                Some(g) => Some(g.as_u64().ok_or_else(|| Error::Invalid(format!("not a segment: {g}")))? as usize),
            };
            let sec = cw_section(sec)?;
            let over = match d {
                "u" => &mut s.lines.u,
                "v" => &mut s.lines.v,
                _ => return bad(format!("'{d}' is not a grid direction: u or v")),
            };
            over.retain(|x| !(x.0 == k as usize && x.1 == seg));
            if let Some(sec) = sec {
                over.push((k as usize, seg, sec));
            }
        }
        Ok(())
    })
}

fn cw_section(sec: &J) -> Result<Option<ddc_model::MullionSection>, Error> {
    let pos = |x: f64| x.is_finite() && x > 0.0;
    Ok(match sec {
        J::String(w) if w == "default" => None,
        J::String(w) if w == "none" => Some(ddc_model::MullionSection::None),
        J::Array(a) => match a.iter().map(J::as_f64).collect::<Vec<_>>().as_slice() {
            [Some(w), Some(d)] if pos(*w) && pos(*d) => Some(ddc_model::MullionSection::Rect { w: *w, d: *d }),
            _ => return bad(format!("not a section: {sec}; give [w,d], a diameter, none or default")),
        },
        J::Number(n) if n.as_f64().is_some_and(pos) => Some(ddc_model::MullionSection::Circle { d: n.as_f64().unwrap_or(0.0) }),
        _ => return bad(format!("not a section: {sec}; give [w,d], a diameter, none or default")),
    })
}

fn cw_dir(vertical: bool) -> &'static str {
    if vertical { "u" } else { "v" }
}

fn cw_dir_of(x: Option<&J>) -> Result<bool, Error> {
    match x.and_then(J::as_str).map(str::trim) {
        Some("u") => Ok(true),
        Some("v") => Ok(false),
        _ => bad(format!("not a grid direction: {}; give u or v", x.cloned().unwrap_or(J::Null))),
    }
}

/// The curtain window as it opens on the wall now; a wall it never edited starts from its grid.
fn curtain_window(m: &Model, id: i64) -> Result<crate::curtain_edit::CurtainEditor, Error> {
    let l = m.curtain_layout(id)?;
    let (axis, e) = crate::edit_bind::curtain_start(m.curtain_edit(id)?, &l)
        .ok_or_else(|| Error::Invalid(format!("curtain wall {id} has no axis")))?;
    Ok(crate::curtain_edit::CurtainEditor::new(axis, e))
}

/// Runs `f` on the curtain window and saves its edit as the window does, if anything changed.
fn in_curtain_window(
    m: &mut Model,
    id: i64,
    f: impl FnOnce(&mut crate::curtain_edit::CurtainEditor) -> Result<(), String>,
) -> Result<(), Error> {
    let mut w = curtain_window(m, id)?;
    let start = w.e.clone();
    f(&mut w).map_err(Error::Invalid)?;
    if w.e == start {
        return Ok(());
    }
    m.save_curtain_edit(id, &w.e)
}

const SEGMENT_FORM: &str = "[[u|v,line,segment],...]";

/// Grid segments the curtain window has removed (the panels on both sides are one).
fn cw_segments_get(m: &Model, id: i64) -> Result<String, Error> {
    let w = curtain_window(m, id)?;
    let v: Vec<J> = w.e.removed.iter().map(|&(vert, k, g)| json!([cw_dir(vert), k, g])).collect();
    Ok(J::Array(v).to_string())
}

/// The listed segments end up removed and the others present, by the window's own clicks.
fn cw_segments_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut want = std::collections::BTreeSet::new();
    for x in json_list(t, SEGMENT_FORM)? {
        let (Some(k), Some(g)) = (x.get(1).and_then(J::as_u64), x.get(2).and_then(J::as_u64)) else {
            return bad(format!("not a segment: {x}; give {SEGMENT_FORM}"));
        };
        want.insert((cw_dir_of(x.get(0))?, k as usize, g as usize));
    }
    in_curtain_window(m, id, |w| {
        let back: Vec<_> = w.e.removed.difference(&want).copied().collect();
        for s in back {
            w.click(crate::curtain_edit::Hit::Seg(s), false)?;
        }
        for &s in &want {
            if !w.e.removed.contains(&s) {
                w.click(crate::curtain_edit::Hit::Seg(s), false)?;
            }
        }
        Ok(())
    })
}

const MERGE_FORM: &str = "[[[u,v],[u,v],...],...] adjacent cells per panel";

/// Panels of more than one cell, each as its cells.
fn cw_merged_get(m: &Model, id: i64) -> Result<String, Error> {
    let w = curtain_window(m, id)?;
    let v: Vec<J> = w
        .e
        .panels(&w.axis)
        .into_iter()
        .filter(|p| p.cells.len() > 1)
        .map(|p| J::Array(p.cells.iter().map(|&(i, j)| json!([i, j])).collect()))
        .collect();
    Ok(J::Array(v).to_string())
}

/// Each listed group is selected and merged as the window's Merge button does; the first cell's
/// kind stays.
fn cw_merged_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut groups = vec![];
    for g in json_list(t, MERGE_FORM)? {
        let cells: Option<Vec<(usize, usize)>> = g.as_array().and_then(|a| {
            a.iter()
                .map(|c| Some((c.get(0)?.as_u64()? as usize, c.get(1)?.as_u64()? as usize)))
                .collect::<Option<Vec<_>>>()
        });
        match cells {
            Some(c) if !c.is_empty() => groups.push(c),
            _ => return bad(format!("not a cell group: {g}; give {MERGE_FORM}")),
        }
    }
    in_curtain_window(m, id, |w| {
        for g in groups {
            w.sel = g;
            w.merge_selected()?;
        }
        Ok(())
    })
}

/// Inner grid lines the window has pinned (the border lines are always pinned).
fn cw_pins_get(m: &Model, id: i64) -> Result<String, Error> {
    let w = curtain_window(m, id)?;
    let mut v = vec![];
    for (vert, pins) in [(true, &w.e.pin_u), (false, &w.e.pin_v)] {
        let n = pins.len();
        v.extend((1..n.saturating_sub(1)).filter(|&k| pins[k]).map(|k| json!([cw_dir(vert), k])));
    }
    Ok(J::Array(v).to_string())
}

/// The listed inner lines end up pinned and the others free.
fn cw_pins_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut want = std::collections::BTreeSet::new();
    for x in json_list(t, "[[u|v,line],...]")? {
        let Some(k) = x.get(1).and_then(J::as_u64) else {
            return bad(format!("not a line: {x}; give [[u|v,line],...]"));
        };
        want.insert((cw_dir_of(x.get(0))?, k as usize));
    }
    in_curtain_window(m, id, |w| {
        for &(vert, k) in &want {
            w.e.pin(vert, k, true)?;
        }
        for vert in [true, false] {
            let n = if vert { w.e.pin_u.len() } else { w.e.pin_v.len() };
            for k in 1..n.saturating_sub(1) {
                if !want.contains(&(vert, k)) {
                    w.e.pin(vert, k, false)?;
                }
            }
        }
        Ok(())
    })
}

const LINES_FORM: &str =
    "[[u|v,at m],...] inner grid lines, u along the wall from its start, v up from its base; one left out is removed, a new one added over the whole wall";

/// Inner grid lines of the curtain window, by direction and position.
fn cw_lines_get(m: &Model, id: i64) -> Result<String, Error> {
    let w = curtain_window(m, id)?;
    let mut v = vec![];
    for (vert, l) in [(true, &w.e.u), (false, &w.e.v)] {
        let n = l.len();
        v.extend(l.iter().take(n.saturating_sub(1)).skip(1).map(|x| json!([cw_dir(vert), x.put()])));
    }
    Ok(J::Array(v).to_string())
}

/// The window's inner lines become the listed ones, removed and added as its line tool does.
fn cw_lines_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut want: Vec<(bool, f64)> = vec![];
    for x in json_list(t, LINES_FORM)? {
        let Some(at) = x.get(1).and_then(J::as_f64).filter(|a| a.is_finite()) else {
            return bad(format!("not a grid line: {x}; give {LINES_FORM}"));
        };
        want.push((cw_dir_of(x.get(0))?, at));
    }
    let near = |a: f64, b: f64| (a - b).abs() < 1e-4;
    in_curtain_window(m, id, |w| {
        for vert in [true, false] {
            let l = if vert { w.e.u.clone() } else { w.e.v.clone() };
            for k in (1..l.len().saturating_sub(1)).rev() {
                if !want.iter().any(|&(v, a)| v == vert && near(a, l[k])) {
                    w.remove_grid_line(vert, k)?;
                }
            }
        }
        for &(vert, at) in &want {
            let l = if vert { &w.e.u } else { &w.e.v };
            if !l.iter().any(|&x| near(x, at)) {
                w.add_grid_line(vert, at)?;
            }
        }
        Ok(())
    })
}

/// Directions whose free lines already stand at equal steps between the pinned ones.
fn cw_even_get(m: &Model, id: i64) -> Result<String, Error> {
    let w = curtain_window(m, id)?;
    let v: Vec<J> = [true, false]
        .into_iter()
        .filter(|&vert| {
            let mut e = w.e.clone();
            e.even_out(vert);
            e == w.e
        })
        .map(|vert| json!(cw_dir(vert)))
        .collect();
    Ok(J::Array(v).to_string())
}

/// Even spacing of the window for each listed direction.
fn cw_even_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut dirs = vec![];
    for x in json_list(t, "[u|v,...]")? {
        dirs.push(cw_dir_of(Some(&x))?);
    }
    in_curtain_window(m, id, |w| {
        for vert in dirs {
            w.e.even_out(vert);
        }
        Ok(())
    })
}

/// Mullions of a window-edited wall go through the window's `set_mullion`; a null segment is the
/// whole line, default drops the segment's own profile.
fn cw_mullions_in_edit(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut want = vec![];
    for x in json_list(t, MULLION_FORM)? {
        let (Some(k), Some(sec)) = (x.get(1).and_then(J::as_u64), x.get(3)) else {
            return bad(format!("not a mullion: {x}; give {MULLION_FORM}"));
        };
        let seg = match x.get(2) {
            None | Some(J::Null) => None,
            Some(g) => Some(g.as_u64().ok_or_else(|| Error::Invalid(format!("not a segment: {g}")))? as usize),
        };
        want.push((cw_dir_of(x.get(0))?, k as usize, seg, cw_section(sec)?));
    }
    in_curtain_window(m, id, |w| {
        for (vert, k, seg, sec) in want {
            let n = if vert { w.e.v.len() } else { w.e.u.len() }.saturating_sub(1);
            for g in seg.map_or(0..n, |g| g..g + 1) {
                match sec.clone() {
                    Some(sec) => w.e.set_mullion((vert, k, g), sec)?,
                    None => {
                        w.e.mullion.remove(&(vert, k, g));
                    }
                }
            }
        }
        Ok(())
    })
}

fn ceiling_w(m: &mut Model, id: i64, s: &ddc_model::CeilingSpec) -> Result<(), Error> {
    ceiling_edit(m, id, |x| *x = s.clone())
}

fn grid_r(m: &Model, id: i64) -> Result<ddc_model::GridSpec, Error> {
    let g = m.grid(id)?;
    let mut s = g.spec;
    s.name = Some(g.name);
    Ok(s)
}

/// The member an adjustment row adjusts: (kind, member id).
fn an_row(m: &Model, id: i64) -> Result<(String, i64), Error> {
    m.sql()
        .query_row("SELECT kind, ref FROM analytical_adj WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|_| Error::Invalid(format!("no analytical adjustment {id}")))
}

fn an_get(m: &Model, id: i64) -> Result<ddc_model::AnalyticalAdj, Error> {
    let (kind, host) = an_row(m, id)?;
    Ok(m.analytical_adj(&kind, host)?.unwrap_or_default())
}

/// One change as the axis panel commits it (`set_analytical_adj` of the member); the same value
/// is no change. The model stores the adjustment again, so its row id moves on; undo puts it back.
fn an_put(m: &mut Model, id: i64, f: impl FnOnce(&mut ddc_model::AnalyticalAdj)) -> Result<(), Error> {
    let (kind, host) = an_row(m, id)?;
    let cur = m.analytical_adj(&kind, host)?.unwrap_or_default();
    let mut a = cur;
    f(&mut a);
    if a == cur {
        return Ok(());
    }
    m.set_analytical_adj(&kind, &[host], a)
}

pub(crate) fn an_point(t: &str) -> Result<(f64, f64, f64), Error> {
    serde_json::from_str::<(f64, f64, f64)>(t).map_err(|_| Error::Invalid("an offset is [x, y, z] m".into()))
}

fn an_release(r: Option<ddc_model::AnRelease>) -> String {
    r.map_or("default", |r| r.name()).to_string()
}

pub(crate) fn an_release_read(t: &str) -> Result<Option<ddc_model::AnRelease>, Error> {
    match t.trim() {
        "default" => Ok(None),
        w => ddc_model::AnRelease::parse(w)
            .map(Some)
            .ok_or_else(|| Error::Invalid("a release is default, fixed or pinned".into())),
    }
}

fn rebar_r(m: &Model, id: i64) -> Result<ddc_model::RebarSetSpec, Error> {
    m.rebar_set(id)?.ok_or_else(|| Error::Invalid(format!("no such rebar set {id}")))
}

fn rebar_get(m: &Model, id: i64, f: impl Fn(&RebarLayout) -> Option<String>) -> Result<String, Error> {
    f(&rebar_r(m, id)?.layout).map_or_else(|| none("this kind of set has no such value"), Ok)
}

/// `f` is false when this kind of set has no such value.
fn rebar_set(m: &mut Model, id: i64, f: impl FnOnce(&mut RebarLayout) -> Result<bool, Error>) -> Result<(), Error> {
    let mut s = rebar_r(m, id)?;
    if !f(&mut s.layout)? {
        return none("this kind of set has no such value");
    }
    m.update_rebar_set(id, &s)
}

const BAR_SHAPES: &[RebarShape] = &[RebarShape::Straight, RebarShape::L, RebarShape::U];

fn hook_get(m: &Model, id: i64, end: bool) -> Result<String, Error> {
    rebar_get(m, id, |l| match l {
        RebarLayout::Long { hooks, .. } | RebarLayout::Free { hooks, .. } => {
            Some(if end { hooks.1 } else { hooks.0 }.deg().text())
        }
        RebarLayout::Stirrup { hook, .. } => Some(hook.deg().text()),
        RebarLayout::Area { .. } => None,
    })
}

fn hook_set(m: &mut Model, id: i64, t: &str, end: bool) -> Result<(), Error> {
    let deg: i64 = read(bare(t, &["deg", "\u{b0}"]))?;
    let Some(h) = RebarHook::from_deg(deg) else {
        return bad("a hook is 0 (none), 90, 135 or 180 degrees");
    };
    rebar_set(m, id, |l| {
        match l {
            RebarLayout::Long { hooks, .. } | RebarLayout::Free { hooks, .. } => {
                *(if end { &mut hooks.1 } else { &mut hooks.0 }) = h;
            }
            RebarLayout::Stirrup { hook, .. } => *hook = h,
            RebarLayout::Area { .. } => return Ok(false),
        }
        Ok(true)
    })
}

fn rule_text(r: RebarPath) -> String {
    match r {
        RebarPath::Fixed(n) => format!("fixed {n}"),
        RebarPath::MaxSpacing(s) => format!("max {}", s.text()),
        RebarPath::Spacing(s) => format!("spacing {}", s.text()),
        RebarPath::Zones { end, end_s, mid_s } => format!("zones {} {} {}", end.text(), end_s.text(), mid_s.text()),
    }
}

fn rule_read(t: &str) -> Result<RebarPath, Error> {
    let w: Vec<&str> = t.split_whitespace().collect();
    match w.as_slice() {
        ["fixed", n] => Ok(RebarPath::Fixed(read(n)?)),
        ["max", s] => Ok(RebarPath::MaxSpacing(read(s)?)),
        ["spacing", s] => Ok(RebarPath::Spacing(read(s)?)),
        ["zones", e, es, ms] => Ok(RebarPath::Zones { end: read(e)?, end_s: read(es)?, mid_s: read(ms)? }),
        _ => bad("a rule is max STEP, spacing STEP, fixed COUNT or zones LENGTH END_STEP MIDDLE_STEP, in metres"),
    }
}

/// A value of one layout: `$v` is matched on the layout, `$x` is the value inside.
macro_rules! bars {
    ($n:expr, $k:expr, $u:expr, [$($c:expr),*], $v:pat => $x:ident) => {
        field!("rebar_set", $n, $k, $u, [$($c),*],
            |m, id| rebar_get(m, id, |l| match l { $v => Some($x.text()), _ => None }),
            |m, id, t| {
                let v = read(t)?;
                rebar_set(m, id, |l| Ok(match l { $v => { *$x = v; true } _ => false }))
            })
    };
}

fn wall_roof_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let to: Option<i64> = read(t.trim().strip_prefix("roof:").unwrap_or(t))?;
    let was = m.wall_top_roof(id)?;
    if to == was {
        return Ok(());
    }
    match to {
        None => m.detach_wall_top(id),
        Some(r) if m.roof(r).is_err() => bad(format!("no roof {r}: give the id of a roof, or none for a flat top")),
        Some(r) => m.attach_wall_top(id, r),
    }
}

fn stair_spiral_get(m: &Model, id: i64) -> Result<String, Error> {
    Ok(match &m.stair(id)?.shape {
        StairShape::Spiral { radius, core, turn } => {
            let deg = (turn.to_degrees() * 1e9).round() / 1e9;
            J::Array(vec![radius.put(), core.put(), deg.put()]).to_string()
        }
        _ => "none".into(),
    })
}

fn stair_spiral_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.stair(id)?;
    let v: Option<Vec<f64>> = read(t)?;
    let was = matches!(s.shape, StairShape::Spiral { .. });
    s.shape = match v.as_deref() {
        None if !matches!(s.shape, StairShape::Spiral { .. }) => return Ok(()),
        None => return bad("set stair_shape to make a spiral stair straight, L or U"),
        Some([radius, core, deg]) => StairShape::Spiral { radius: *radius, core: *core, turn: deg.to_radians() },
        Some(_) => return bad("spiral is [radius m, core m, turn deg]"),
    };
    if !was {
        s.post = s.shape.takes_post();
    }
    m.update_stair(id, &s)
}

fn comp_w(m: &mut Model, id: i64, s: &ddc_model::CompSpec) -> Result<(), Error> {
    m.mep_update_device(id, s).map_err(|e| Error::Invalid(super::mep::explain(&e)))
}

fn run_w(m: &mut Model, id: i64, s: &ddc_model::RunSpec) -> Result<(), Error> {
    m.mep_edit_run(id, s).map_err(|e| Error::Invalid(super::mep::explain(&e)))
}

fn slab_ring(m: &Model, id: i64) -> Result<(Vec<P2>, Vec<Vec<P2>>), Error> {
    let mut rs = m.slab_rings(id)?;
    if rs.is_empty() {
        return none("outline");
    }
    let outer = rs.remove(0);
    Ok((outer, rs))
}

fn slab_outer_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let (_, holes) = slab_ring(m, id)?;
    let outer: Vec<P2> = read(t)?;
    m.set_slab_boundary(id, &outer, &holes).map_err(|e| match holes.len() {
        0 => e,
        _ => Error::Invalid(format!("{e}; holes stay where they are: set holes first if one crosses the new outline")),
    })
}

fn slab_slope_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let v: Option<Vec<f64>> = read(t)?;
    let plane = match v.as_deref() {
        None => None,
        Some([x, y, gx, gy]) => Some(SlabSlope { p0: ddc_geom::v2(*x, *y), gx: *gx, gy: *gy }),
        Some(_) => return bad("a slab slope is [x,y,rise per m in x,rise per m in y] or none"),
    };
    m.set_slab_slope(id, plane)
}

fn same_way(a: (P2, P2), b: (P2, P2)) -> bool {
    let (u, v) = ((a.1 .0 - a.0 .0, a.1 .1 - a.0 .1), (b.1 .0 - b.0 .0, b.1 .1 - b.0 .1));
    let len = u.0.hypot(u.1) * v.0.hypot(v.1);
    len > 0.0 && ((u.0 * v.0 + u.1 * v.1) / len).abs() > 0.999
}

/// Slope of every new edge: of the nearest old edge that runs the same way; an edge with no such
/// neighbour takes the slope the whole old roof shares, else it is a gable.
pub(super) fn slopes_on(old: &[P2], slopes: &[Option<f64>], new: &[P2]) -> Vec<Option<f64>> {
    let edges = |r: &[P2]| -> Vec<(P2, P2)> { (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).collect() };
    let mid = |e: &(P2, P2)| ((e.0 .0 + e.1 .0) / 2.0, (e.0 .1 + e.1 .1) / 2.0);
    let was = edges(old);
    let first = slopes.first().copied().flatten();
    let common = if slopes.iter().all(|s| *s == first) { first } else { None };
    edges(new)
        .iter()
        .map(|e| {
            let c = mid(e);
            let far = |o: &(P2, P2)| (mid(o).0 - c.0).hypot(mid(o).1 - c.1);
            was.iter()
                .zip(slopes)
                .filter(|(o, _)| same_way(**o, *e))
                .min_by(|a, b| far(a.0).total_cmp(&far(b.0)))
                .map_or(common, |x| *x.1)
        })
        .collect()
}

/// The roof an extruded roof is joined to (its end runs into that roof), as the join tool sets it.
fn roof_join_get(m: &Model, id: i64) -> Result<String, Error> {
    if !matches!(m.roof(id)?.kind, RoofKind::Extrusion { .. }) {
        return none("join");
    }
    Ok(m.roof_ext(id)?.and_then(|e| e.2).map_or("none".into(), |r| format!("roof {r}")))
}

/// The join and unjoin tools' model calls: `join_roof` / `unjoin_roof`.
fn roof_join_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let now = roof_join_get(m, id)?;
    let t = t.trim().to_lowercase().replace(':', " ");
    match t.split_whitespace().collect::<Vec<_>>().as_slice() {
        [] | ["none"] if now == "none" => Ok(()),
        [] | ["none"] => m.unjoin_roof(id),
        ["roof", r] => {
            let r: i64 = read(r)?;
            if m.roof(r).is_err() {
                return bad(format!("no roof {r}: give the id of the roof to run into"));
            }
            if now == format!("roof {r}") {
                return Ok(());
            }
            m.join_roof(id, r)
        }
        _ => bad("join is roof <id> or none"),
    }
}

/// Arcs of an extruded roof's profile stretches, as the barrel tool writes them; the start
/// offset is kept.
fn roof_arcs_get(m: &Model, id: i64) -> Result<String, Error> {
    if !matches!(m.roof(id)?.kind, RoofKind::Extrusion { .. }) {
        return none("arcs");
    }
    Ok(m.roof_ext(id)?.map(|e| e.0).unwrap_or_default().text())
}

fn roof_arcs_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let RoofKind::Extrusion { profile, .. } = m.roof(id)?.kind else {
        return none("arcs");
    };
    let v: Vec<f64> = read(t)?;
    if v.len() >= profile.len().max(1) {
        return bad(format!("arcs: at most {} values, one per profile stretch", profile.len().saturating_sub(1)));
    }
    let w0 = m.roof_ext(id)?.map_or(0.0, |e| e.1);
    m.set_roof_arcs(id, &v, w0)
}

fn roof_ring_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.roof(id)?.kind {
        RoofKind::Footprint { ring, .. } | RoofKind::Arrow { ring, .. } => Ok(ring.text()),
        RoofKind::Extrusion { .. } => none("ring"),
    }
}

fn roof_ring_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.roof(id)?;
    let new: Vec<P2> = read(t)?;
    match &mut s.kind {
        RoofKind::Footprint { ring, slopes, .. } => {
            *slopes = slopes_on(ring, slopes, &new);
            *ring = new;
        }
        RoofKind::Arrow { ring, .. } => *ring = new,
        RoofKind::Extrusion { .. } => return none("ring"),
    }
    m.update_roof(id, &s)
}

fn roof_slope_text(m: &Model, id: i64) -> Result<String, Error> {
    let v = crate::geom_props::roof_slope_get(m, id)?;
    Ok(if v.is_nan() { "varies".into() } else { degrees(v) })
}

fn roof_slope_put(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let deg: f64 = read(bare(t, &["deg", "\u{b0}"]))?;
    if !(deg > 0.0 && deg < 90.0) {
        return bad("a roof slope is more than 0 and less than 90 degrees; set slopes to make an edge a gable");
    }
    crate::geom_props::roof_slope_set(m, id, deg.to_radians())
}

fn roof_mansard_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.roof(id)?.kind {
        RoofKind::Footprint { mansard: None, .. } => Ok("none".into()),
        RoofKind::Footprint { mansard: Some((h, deg)), .. } => Ok(J::Array(vec![h.put(), deg.put()]).to_string()),
        _ => none("mansard"),
    }
}

fn roof_mansard_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.roof(id)?;
    let RoofKind::Footprint { mansard, .. } = &mut s.kind else {
        return none("mansard");
    };
    let v: Option<Vec<Option<f64>>> = read(t)?;
    *mansard = match v.as_deref() {
        None => None,
        Some([Some(h), deg]) => Some((*h, *deg)),
        Some(_) => return bad("mansard is [height, upper slope or none], or none"),
    };
    m.update_roof(id, &s)
}

/// Slope, upper slope and break height of a roof form preset, the same for the tools and `form`.
pub fn roof_form_args(p: Preset) -> (f64, Option<f64>, f64) {
    match p {
        Preset::Mansard => (70.0, Some(25.0), 1.5),
        Preset::Gambrel => (60.0, Some(25.0), 1.5),
        _ => (30.0, None, 0.0),
    }
}

/// As [`roof_form_args`] for roof `id`, for the buttons and `form` without a number: a plain roof
/// with one slope keeps it.
fn roof_form_kept(m: &Model, id: i64, p: Preset) -> (f64, Option<f64>, f64) {
    let (slope, upper, brk) = roof_form_args(p);
    let broken = matches!(p, Preset::Mansard | Preset::Gambrel);
    let own = match m.roof(id).map(|s| s.kind) {
        Ok(RoofKind::Footprint { slopes, mansard: None, .. }) if !broken => {
            let mut it = slopes.into_iter().flatten();
            it.next().filter(|first| it.all(|x| (x - first).abs() < 1e-9))
        }
        _ => None,
    };
    (own.unwrap_or(slope), upper, brk)
}

/// The model call of a roof form button; `elem_set` roof.form without a number stores the same.
pub fn roof_form_apply(m: &mut Model, id: i64, p: Preset) -> Result<(), Error> {
    let (slope, upper, brk) = roof_form_kept(m, id, p);
    m.apply_roof_preset(id, p, slope, upper, brk)
}

/// Whether the preset would leave the roof as it is (the ribbon says so instead of failing).
pub fn roof_form_is_current(m: &Model, id: i64, p: Preset) -> bool {
    let (slope, upper, brk) = roof_form_kept(m, id, p);
    m.roof_preset_is_current(id, p, slope, upper, brk).unwrap_or(false)
}

/// The preset whose form the roof has, at its own slope; custom for unequal slopes.
fn roof_form_get(m: &Model, id: i64) -> Result<String, Error> {
    let spec = m.roof(id)?;
    let RoofKind::Footprint { ring, slopes, mansard } = &spec.kind else {
        return none("form");
    };
    let pts: Vec<_> = ring.iter().map(|p| ddc_geom::v2(p.0, p.1)).collect();
    let made = |p: Preset| {
        let (slope, upper, brk) = roof_form_kept(m, id, p);
        roof_shape::preset(&pts, p, slope, upper, brk) == (slopes.clone(), *mansard)
    };
    Ok(Preset::ALL.into_iter().find(|p| made(*p)).map_or("custom", |p| p.name()).into())
}

/// `form` with its numbers: the preset word, then slope, upper slope and break height when given.
fn roof_form_words(m: &Model, id: i64, t: &str) -> Result<(Preset, (f64, Option<f64>, f64)), Error> {
    let mut w = t.split(|c: char| c.is_whitespace() || c == ',').filter(|x| !x.is_empty());
    let p = word(w.next().unwrap_or(""), &Preset::ALL, Preset::name)?;
    let nums: Vec<f64> = w
        .map(ddc_model::num_text::parse_invariant)
        .collect::<Option<_>>()
        .ok_or_else(|| Error::Invalid(format!("'{}': numbers after the form are slope, upper slope, break height", t.trim())))?;
    let (mut slope, mut upper, mut brk) = roof_form_kept(m, id, p);
    let broken = matches!(p, Preset::Mansard | Preset::Gambrel);
    if nums.len() > if broken { 3 } else { 1 } {
        return bad(format!("{}: at most {} numbers", p.name(), if broken { "3 (slope, upper slope, break height)" } else { "1 (slope)" }));
    }
    if let Some(v) = nums.first() {
        slope = *v;
    }
    if let Some(v) = nums.get(1) {
        upper = Some(*v);
    }
    if let Some(v) = nums.get(2) {
        brk = *v;
    }
    if !(1.0..=88.0).contains(&slope) || upper.is_some_and(|u| !(1.0..=88.0).contains(&u)) {
        return bad(format!("{}: slopes are 1 to 88 degrees; a flat roof is a slab", p.name()));
    }
    if broken && !(brk > 0.0 && brk.is_finite()) {
        return bad(format!("{}: the break height is more than 0 m", p.name()));
    }
    Ok((p, (slope, upper, brk)))
}

fn roof_form_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    if !matches!(m.roof(id)?.kind, RoofKind::Footprint { .. }) {
        return none("form");
    }
    match t.trim().to_lowercase().as_str() {
        "custom" => Ok(()),
        _ => {
            let (p, (slope, upper, brk)) = roof_form_words(m, id, t)?;
            // Typing the form the roof has is no change and no undo step.
            if m.roof_preset_is_current(id, p, slope, upper, brk)? {
                return Ok(());
            }
            m.apply_roof_preset(id, p, slope, upper, brk)
        }
    }
}

fn stair_first_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.stair(id)?.shape {
        StairShape::L { first, .. } | StairShape::U { first, .. } => Ok(first.text()),
        _ => none("first"),
    }
}

fn stair_first_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.stair(id)?;
    match &mut s.shape {
        StairShape::L { first, .. } | StairShape::U { first, .. } => *first = read(t)?,
        _ => return none("first"),
    }
    m.update_stair(id, &s)
}

fn railing_path_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.railing(id)?.host {
        RailingHost::Path(p) => Ok(p.text()),
        RailingHost::Stair { .. } => none("path: the railing follows its stair"),
        RailingHost::Edge(_) => none("path: the railing follows its host"),
    }
}

const COMP_HOST: &str = "wall <id>, floor <id>, ceiling <id>, roof <id> or none; 'at x y' after it names the plan point, \
    else it keeps its own or takes the nearest one of that host";

fn comp_host_get(m: &Model, id: i64) -> Result<String, Error> {
    Ok(match m.component(id)?.host {
        CompHost::None => "none".into(),
        CompHost::Wall(h) => format!("wall {h}"),
        CompHost::Floor(h) => format!("floor {h}"),
        CompHost::Ceiling(h) => format!("ceiling {h}"),
        CompHost::Roof { id, .. } => format!("roof {id}"),
    })
}

fn comp_host_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let t = t.trim().to_lowercase();
    if t == comp_host_get(m, id)? {
        return Ok(());
    }
    let w: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ':' || c == ',').filter(|w| !w.is_empty()).collect();
    let wrong = || Error::Invalid(format!("'{t}' is not a host: {COMP_HOST}"));
    let (host, to) = match w.iter().position(|x| *x == "at") {
        Some(i) => (&w[..i], &w[i + 1..]),
        None => (&w[..], &w[..0]),
    };
    let to = match to {
        [] if !w.contains(&"at") => None,
        [x, y] => Some((ddc_model::parse_invariant(x).ok_or_else(wrong)?, ddc_model::parse_invariant(y).ok_or_else(wrong)?)),
        _ => return Err(wrong()),
    };
    if to.is_some_and(|p| !(p.0.is_finite() && p.1.is_finite())) {
        return Err(wrong());
    }
    let num = |t: &str| t.parse::<i64>().map_err(|_| wrong());
    let host = match host {
        ["none"] => CompHost::None,
        ["wall", n] => CompHost::Wall(num(n)?),
        ["floor" | "slab", n] => CompHost::Floor(num(n)?),
        ["ceiling", n] => CompHost::Ceiling(num(n)?),
        ["roof", n] => CompHost::roof(num(n)?),
        _ => return Err(wrong()),
    };
    m.rehost_component(id, host, to).map_err(|e| match e {
        e @ Error::Field(_) => e,
        e => Error::Invalid(super::mep::explain(&e)),
    })
}

const RAILING_HOST: &str = "stair <id> left or right, ramp <id> left or right, slab <id> edge or slab <id> hole <n> (0 the first) \
    to follow that edge, or path to keep it where it stands as a sketch";

fn railing_host_get(m: &Model, id: i64) -> Result<String, Error> {
    Ok(match m.railing(id)?.host {
        RailingHost::Stair { stair, side } => format!("stair {stair} {}", ["left", "right"][usize::from(side.min(1))]),
        RailingHost::Path(_) => "path".into(),
        RailingHost::Edge(h) => {
            let line = match h.line {
                n if h.kind != "slab" => ["left", "right"][n.min(1)].to_string(),
                0 => "edge".into(),
                n => format!("hole {}", n - 1),
            };
            // a railing on a part of the edge says so; set to the edge it takes the whole of it
            format!("{} {} {line}{}", h.kind, h.id, if h.span.is_some() { " part" } else { "" })
        }
    })
}

fn railing_host_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let t = t.trim().to_lowercase();
    if t == railing_host_get(m, id)? {
        return Ok(());
    }
    if t == "path" {
        return m.set_railing_host(id, RailingHost::Path(vec![]));
    }
    let w: Vec<&str> = t.split(|c: char| c.is_whitespace() || c == ':').filter(|w| !w.is_empty()).collect();
    let num = |t: &str| t.parse::<i64>().map_err(|_| Error::Invalid(RAILING_HOST.into()));
    let (kind, host, line) = match w.as_slice() {
        ["slab" | "floor", n, "edge"] => ("slab", num(n)?, 0),
        ["slab" | "floor", n, "hole", k] => {
            let k = num(k)?;
            ("slab", num(n)?, usize::try_from(k).map_err(|_| Error::Invalid(RAILING_HOST.into()))? + 1)
        }
        [kind @ ("stair" | "ramp"), n, side @ ("left" | "right")] => (*kind, num(n)?, usize::from(*side == "right")),
        [n, side @ ("left" | "right")] => ("stair", num(n)?, usize::from(*side == "right")),
        _ => return bad(RAILING_HOST),
    };
    let host = m.railing_edge(kind, host, line, None)?;
    m.set_railing_host(id, host)
}

const ROOF_WALLS: &str = "wall <id>, wall <id> ... whose tops follow the roof underside, or none; walls left out detach";

fn roof_walls_get(m: &Model, id: i64) -> Result<String, Error> {
    m.roof(id)?;
    let mut st = m.sql().prepare("SELECT id FROM wall WHERE top_roof=?1 ORDER BY id")?;
    let ws: Vec<i64> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(if ws.is_empty() { "none".into() } else { ws.iter().map(|w| format!("wall {w}")).collect::<Vec<_>>().join(", ") })
}

fn roof_walls_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let t = t.trim().to_lowercase();
    let mut ws: Vec<i64> = vec![];
    if t != "none" {
        for w in t.split(|c: char| c == ',' || c == ':' || c.is_whitespace()).filter(|w| !w.is_empty() && *w != "wall") {
            let w: i64 = w.parse().map_err(|_| Error::Invalid(format!("'{w}': {ROOF_WALLS}")))?;
            if m.sql().query_row("SELECT count(*) FROM wall WHERE id=?1", [w], |r| r.get::<_, i64>(0))? == 0 {
                return bad(format!("no wall {w}: {ROOF_WALLS}"));
            }
            if !ws.contains(&w) {
                ws.push(w);
            }
        }
        if ws.is_empty() {
            return bad(ROOF_WALLS);
        }
    }
    m.set_roof_walls(id, &ws)
}

const RUN_LINK: &str = "run <id> of the same system the end meets (it extends to it), nearest, or open to pull the end free";

/// The run of the same system an end of run `id` lies on (0 start, 1 end), if any.
fn run_link(m: &Model, id: i64, end: u8) -> Result<Option<i64>, Error> {
    let s = m.mep_run(id)?;
    let Some(&e) = (if end == 0 { s.points.first() } else { s.points.last() }) else { return Ok(None) };
    let on = |a: (f64, f64, f64), b: (f64, f64, f64)| {
        let (dx, dy, dz) = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
        let l2 = dx * dx + dy * dy + dz * dz;
        let t = if l2 < 1e-12 { 0.0 } else { (((e.0 - a.0) * dx + (e.1 - a.1) * dy + (e.2 - a.2) * dz) / l2).clamp(0.0, 1.0) };
        let (x, y, z) = (a.0 + dx * t - e.0, a.1 + dy * t - e.1, a.2 + dz * t - e.2);
        (x * x + y * y + z * z).sqrt() < 1e-4
    };
    for o in m.mep_runs(Some(s.system))? {
        if o != id && m.mep_run(o)?.points.windows(2).any(|w| on(w[0], w[1])) {
            return Ok(Some(o));
        }
    }
    Ok(None)
}

fn run_link_get(m: &Model, id: i64, end: u8) -> Result<String, Error> {
    Ok(run_link(m, id, end)?.map_or_else(|| "open".into(), |o| format!("run {o}")))
}

fn run_link_set(m: &mut Model, id: i64, end: u8, t: &str) -> Result<(), Error> {
    let t = t.trim().to_lowercase();
    let now = run_link(m, id, end)?;
    match t.as_str() {
        "open" if now.is_none() => Ok(()),
        "open" => m.mep_detach_end(id, end),
        "nearest" if now.is_some() => Ok(()),
        "nearest" => m.mep_connect_end(id, end, None),
        _ => {
            let n = t.strip_prefix("run").map(|r| r.trim_start_matches([' ', ':'])).unwrap_or(t.as_str());
            let o: i64 = n.trim().parse().map_err(|_| Error::Invalid(format!("'{t}': {RUN_LINK}")))?;
            if now == Some(o) {
                return Ok(());
            }
            if o == id || !m.mep_runs(Some(m.mep_run(id)?.system))?.contains(&o) {
                return bad(format!("no run {o} in the system of run {id}: {RUN_LINK}"));
            }
            if now.is_some() {
                return bad(format!("the end meets run {} already: set it open first", now.unwrap_or_default()));
            }
            m.mep_connect_end(id, end, Some(o))
        }
    }
}

const WALL_LOCATION: &str = "center, exterior or interior: the face (exterior is the first layer) the axis runs on, or the first layer's offset from the axis in m; the wall stays where it is, its axis moves";

/// Total thickness of the wall's layers and its first-layer offset (None is centred).
fn wall_location_of(m: &Model, id: i64) -> Result<(WallSpec, f64, f64), Error> {
    let s = wall_spec(m, id)?;
    let total: f64 = m.wall_type_layers_full(s.wall_type)?.iter().map(|l| l.thickness).sum();
    let o = s.offset0.unwrap_or(-total / 2.0);
    Ok((s, total, o))
}

fn wall_location_get(m: &Model, id: i64) -> Result<String, Error> {
    let (_, total, o) = wall_location_of(m, id)?;
    Ok(match o {
        o if (o + total / 2.0).abs() < 1e-9 => "center".into(),
        o if o.abs() < 1e-9 => "exterior".into(),
        o if (o + total).abs() < 1e-9 => "interior".into(),
        o => o.text(),
    })
}

fn wall_location_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let (s, total, o) = wall_location_of(m, id)?;
    let to = match t.trim().to_lowercase().as_str() {
        "center" | "centre" => -total / 2.0,
        "exterior" => 0.0,
        "interior" => -total,
        _ => read::<f64>(t).map_err(|_| Error::Invalid(format!("'{}': {WALL_LOCATION}", t.trim())))?,
    };
    if (to - o).abs() < 1e-9 {
        return Ok(());
    }
    if m.wall_bulge(id)?.abs() > 1e-12 {
        return bad("an arc wall keeps its location line: straighten it first");
    }
    let (dx, dy) = (s.b.0 - s.a.0, s.b.1 - s.a.1);
    let len = dx.hypot(dy);
    if len < 1e-9 {
        return bad("a wall without length has no location line");
    }
    // the body stays: the axis moves along the left normal by the old offset less the new one
    let (nx, ny) = (-dy / len * (o - to), dx / len * (o - to));
    wall_edit(m, id, |w| {
        w.a = (w.a.0 + nx, w.a.1 + ny);
        w.b = (w.b.0 + nx, w.b.1 + ny);
        w.offset0 = Some(to);
    })
}

fn run_dn_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.mep_run(id)?;
    let dn: u32 = read(t)?;
    let Some(mat) = s.material else {
        return bad("a run without a material has no size list: set mep.row.material first, or the width");
    };
    let Some(size) = mat.by_dn(dn) else {
        let have: Vec<String> = mat.sizes().iter().map(|x| x.dn.to_string()).collect();
        return bad(format!("no DN {dn} in {}; the sizes are: {}", mat.name(), have.join(", ")));
    };
    s.dn = Some(size.dn);
    s.section.shape = MepShape::Round { d: size.od };
    s.section.wall = size.wall;
    run_w(m, id, &s)
}

fn run_shape_get(m: &Model, id: i64) -> Result<String, Error> {
    Ok(match m.mep_run(id)?.section.shape {
        MepShape::Round { .. } => "round",
        MepShape::Rect { .. } => "rect",
        MepShape::Oval { .. } => "oval",
    }
    .to_string())
}

fn run_shape_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.mep_run(id)?;
    let (w, h) = s.section.shape.wh();
    s.section.shape = match t.trim() {
        "round" => MepShape::Round { d: w },
        "rect" => MepShape::Rect { w, h },
        "oval" => MepShape::Oval { w, h },
        _ => return bad("a section is round, rect or oval"),
    };
    run_w(m, id, &s)
}

fn layout_text(l: BeamLayout) -> String {
    match l {
        BeamLayout::FixedCount(n) => format!("fixed_count {n}"),
        l => l.text().to_string(),
    }
}

fn layout_read(t: &str) -> Result<BeamLayout, Error> {
    let (w, n) = t.trim().split_once(' ').unwrap_or((t.trim(), ""));
    match (w, n.trim()) {
        ("fixed_start", "") => Ok(BeamLayout::FixedStart),
        ("fixed_center", "") => Ok(BeamLayout::FixedCenter),
        ("max_equal", "") => Ok(BeamLayout::MaxEqual),
        ("fixed_count", n) => Ok(BeamLayout::FixedCount(read(n)?)),
        _ => bad("a layout is fixed_start, fixed_center, max_equal or fixed_count N"),
    }
}

fn brace_end(m: &mut Model, id: i64, t: &str, start: bool) -> Result<(), Error> {
    let mut s = m.brace(id)?;
    if let Some(a) = if start { &s.start } else { &s.end } {
        return bad(format!("this end follows member {}: move that member", a.id));
    }
    let p: P3 = read(t)?;
    if start {
        s.a = p;
    } else {
        s.b = p;
    }
    m.update_brace(id, &s)
}

fn comp_free(m: &Model, id: i64) -> Result<ddc_model::CompSpec, Error> {
    let s = m.component(id)?;
    match s.host {
        CompHost::None => Ok(s),
        _ => none("at: a hosted component stays on its host; use move_elements, or set host"),
    }
}

fn door_swing(m: &Model, id: i64) -> Result<Swing, Error> {
    if opening_row(m, id)?.1.kind != "door" {
        return none("swing: only a door has a leaf");
    }
    m.opening_swing(id)
}

fn anno_pts_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.anno(id)?.shape {
        AnnoShape::Line { pts, .. } => Ok(pts.text()),
        AnnoShape::Cloud { ring, .. } => Ok(ring.text()),
        _ => none("points"),
    }
}

fn anno_pts_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.anno(id)?.shape;
    match &mut s {
        AnnoShape::Line { pts, .. } => *pts = read(t)?,
        AnnoShape::Cloud { ring, .. } => *ring = read(t)?,
        _ => return none("points"),
    }
    m.update_anno(id, &s)
}

fn anno_closed_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.anno(id)?.shape {
        AnnoShape::Line { closed, .. } => Ok(closed.text()),
        _ => none("closed"),
    }
}

fn anno_closed_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.anno(id)?.shape;
    match &mut s {
        AnnoShape::Line { closed, .. } => *closed = read(t)?,
        _ => return none("closed"),
    }
    m.update_anno(id, &s)
}

const ALIGNS: &[TextAlign] = &[TextAlign::Left, TextAlign::Center, TextAlign::Right];

fn align_word(a: TextAlign) -> &'static str {
    match a {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    }
}

fn anno_note(m: &Model, id: i64) -> Result<TextNote, Error> {
    match m.anno(id)?.shape {
        AnnoShape::Text(n) => Ok(n),
        _ => none("only a text note has it"),
    }
}

/// The note's option bar writes the same `update_anno`.
fn anno_note_set(m: &mut Model, id: i64, f: impl FnOnce(&mut TextNote) -> Result<(), Error>) -> Result<(), Error> {
    let mut n = anno_note(m, id)?;
    f(&mut n)?;
    m.update_anno(id, &AnnoShape::Text(n))
}

fn anno_text_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    if t.trim().is_empty() {
        return bad("a note needs text: delete the note to remove it");
    }
    anno_note_set(m, id, |n| {
        n.text = t.to_string();
        Ok(())
    })
}

fn anno_mark_get(m: &Model, id: i64) -> Result<String, Error> {
    match m.anno(id)?.shape {
        AnnoShape::Cloud { mark, .. } => Ok(mark),
        _ => none("only a revision cloud has it"),
    }
}

fn anno_mark_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.anno(id)?.shape;
    match &mut s {
        AnnoShape::Cloud { mark, .. } => *mark = t.trim().to_string(),
        _ => return none("only a revision cloud has it"),
    }
    m.update_anno(id, &s)
}

fn anno_boundary_get(m: &Model, id: i64) -> Result<String, Error> {
    match m.anno(id)?.shape {
        AnnoShape::Region { boundary, .. } => Ok(boundary.text()),
        _ => none("only a filled region has it"),
    }
}

fn anno_boundary_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.anno(id)?.shape;
    match &mut s {
        AnnoShape::Region { boundary, .. } => *boundary = read(t)?,
        _ => return none("only a filled region has it"),
    }
    m.update_anno(id, &s)
}

/// A text note and a spot take a text style; every other note a line style.
fn anno_texty(m: &Model, id: i64) -> Result<bool, Error> {
    Ok(matches!(m.anno(id)?.shape, AnnoShape::Text(_) | AnnoShape::Spot { .. }))
}

/// A style by name in any case or by id; `none` is the project's default style.
pub(crate) fn style_of(all: &[(i64, String)], t: &str, what: &str) -> Result<Option<i64>, Error> {
    let t = t.trim();
    if t.is_empty() || t == "none" {
        return Ok(None);
    }
    let id = t.parse::<i64>().ok();
    all.iter().find(|s| s.1.eq_ignore_ascii_case(t) || Some(s.0) == id).map(|s| Some(s.0)).ok_or_else(|| {
        let have: Vec<&str> = all.iter().map(|s| s.1.as_str()).collect();
        Error::Invalid(format!("no {what} '{t}'; the styles are: none, {}", have.join(", ")))
    })
}

fn style_name(all: &[(i64, String)], id: Option<i64>) -> String {
    id.and_then(|id| all.iter().find(|s| s.0 == id)).map_or_else(|| "none".into(), |s| s.1.clone())
}

pub(crate) fn dim_styles(m: &Model) -> Result<Vec<(i64, String)>, Error> {
    Ok(m.dim_styles()?.into_iter().map(|s| (s.id, s.name)).collect())
}

pub(crate) fn text_styles(m: &Model) -> Result<Vec<(i64, String)>, Error> {
    Ok(m.text_styles()?.into_iter().map(|s| (s.id, s.name)).collect())
}

fn line_styles(m: &Model) -> Result<Vec<(i64, String)>, Error> {
    Ok(m.line_styles()?.into_iter().map(|s| (s.id, s.name)).collect())
}

fn anno_ts_get(m: &Model, id: i64) -> Result<String, Error> {
    if !anno_texty(m, id)? {
        return none("only a text note or a spot has it");
    }
    Ok(style_name(&text_styles(m)?, m.anno(id)?.text_style))
}

fn anno_ts_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    if !anno_texty(m, id)? {
        return none("only a text note or a spot has it");
    }
    let ts = style_of(&text_styles(m)?, t, "text style")?;
    let ls = m.anno(id)?.line_style;
    m.set_anno_styles(id, ts, ls)
}

fn anno_ds_get(m: &Model, id: i64) -> Result<String, Error> {
    let a = m.anno(id)?;
    if !matches!(a.shape, AnnoShape::Dims { .. }) {
        return none("only a dimension chain has it");
    }
    Ok(a.dim.map_or_else(|| "none".into(), |s| s.name.clone()))
}

fn anno_ds_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    if !matches!(m.anno(id)?.shape, AnnoShape::Dims { .. }) {
        return none("only a dimension chain has it");
    }
    let s = style_of(&dim_styles(m)?, t, "dimension style")?;
    m.set_dim_style(s, &[], &[id]).map(|_| ())
}

fn anno_ls_get(m: &Model, id: i64) -> Result<String, Error> {
    if anno_texty(m, id)? {
        return none("a text note or a spot has a text style");
    }
    Ok(style_name(&line_styles(m)?, m.anno(id)?.line_style))
}

fn anno_ls_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    if anno_texty(m, id)? {
        return none("a text note or a spot has a text style");
    }
    let ls = style_of(&line_styles(m)?, t, "line style")?;
    let ts = m.anno(id)?.text_style;
    m.set_anno_styles(id, ts, ls)
}

/// Every property of `table`.
pub fn of(table: &str) -> impl Iterator<Item = &'static Field> + '_ {
    FIELDS.iter().chain(docs::FIELDS).chain(project::FIELDS).chain(param::FIELDS).chain(tag::FIELDS).chain(dim_style::FIELDS).chain(type_ratings::FIELDS).chain(views::FIELDS).chain(run_size::FIELDS).filter(move |f| f.table == table)
}

/// A table of materials, sheets, viewports, views or project lists: edited by its own window, not in the scene.
pub fn is_doc(table: &str) -> bool {
    docs::DOC_TABLES.contains(&table)
}

#[path = "doc_fields.rs"]
mod docs;
#[path = "step_fields.rs"]
mod steps;

/// The value of parameter `name` read alone, where that says more than the list of all.
pub fn read_alone(m: &Model, table: &str, id: i64, name: &str) -> Option<Result<String, Error>> {
    tag::read_alone(m, table, id, name)
}

/// The property by its name, when element `id` has it.
pub fn find(m: &Model, table: &str, id: i64, name: &str) -> Option<&'static Field> {
    let level = area::LEVEL.iter().filter(|f| f.table == table);
    of(table).chain(level).find(|f| f.name == name && (f.get)(m, id).is_ok())
}

/// Why a stored value of `table` is not set on its own, and what to do instead.
pub fn derived(table: &str, name: &str) -> Option<&'static str> {
    DERIVED.iter().find(|d| d.0 == table && (d.1 == name || d.1 == "*")).map(|d| d.2)
}

/// The listed property that holds stored column `col` under another name.
pub fn stands_for(table: &str, col: &str) -> Option<&'static str> {
    COVERED.iter().find(|c| c.0 == table && c.1.contains(&col)).map(|c| c.2)
}

const ARC: &str = "tan(angle/4), 0 is straight";

pub static FIELDS: &[Field] = &[
    field!("slab", "level", "level", "", ["level"],
        |m, id| level_text(m, crate::query::slab_spec(m, id)?.0),
        |m, id, t| {
            let (_, slab_type, offset) = crate::query::slab_spec(m, id)?;
            let level = level_of(m, t)?;
            m.apply_edits(&[ddc_model::Edit::Slab { id, level, slab_type, offset }])
        }),
    field!("slab", "outer", "ring", "m", ["outer"], |m, id| Ok(slab_ring(m, id)?.0.text()), slab_outer_set),
    field!("slab", "holes", "rings", "m", ["holes"],
        |m, id| Ok(slab_ring(m, id)?.1.text()),
        |m, id, t| {
            let (outer, _) = slab_ring(m, id)?;
            let holes: Vec<Vec<P2>> = read(t)?;
            m.set_slab_boundary(id, &outer, &holes)
        }),
    field!("slab", "slope", "slope", "[x,y,rise per m in x,rise per m in y]", ["slope"],
        |m, id| Ok(m.slab_slope(id)?.map(|p| vec![p.p0.x, p.p0.y, p.gx, p.gy]).text()),
        slab_slope_set),
    field!("slab", "tapers", "list", roof_edge::TAPERS, [], roof_edge::tapers_get, roof_edge::tapers_set),
    field!("slab", "shape", "shape", slab_shape::SHAPE, [], slab_shape::get, slab_shape::set),
    field!("slab", "edges", "list", roof_edge::SLAB_EDGES, [], roof_edge::slab_edges_get, roof_edge::slab_edges_set),
    field!("slab", "openings", "list", host_cut::OPENINGS, [], |m, id| host_cut::get(m, "slab", id), |m, id, t| host_cut::set(m, "slab", id, t)),
    level!("ceiling", ceiling_spec, ceiling_w),
    plain!("ceiling", "outer", "ring", "m", ["outer"], ceiling_spec, ceiling_w, outer),
    plain!("ceiling", "holes", "rings", "m", ["holes"], ceiling_spec, ceiling_w, holes),
    field!("ceiling", "openings", "list", host_cut::OPENINGS, [], |m, id| host_cut::get(m, "ceiling", id), |m, id, t| host_cut::set(m, "ceiling", id, t)),
    field!("ceiling", "grid", "list", area::GRID, [], area::grid_get, area::grid_set),
    level!("roof", Model::roof, Model::update_roof),
    plain!("roof", "fascia", "length", "m", ["fascia"], Model::roof, Model::update_roof, fascia),
    field!("roof", "slope", "angle", "deg", [], roof_slope_text, roof_slope_put),
    field!("roof", "edges", "list", roof_edge::EDGES, [], roof_edge::edges_get, roof_edge::edges_set),
    field!("roof", "openings", "list", host_cut::OPENINGS, [], |m, id| host_cut::get(m, "roof", id), |m, id, t| host_cut::set(m, "roof", id, t)),
    field!("roof", "ring", "ring", "m", [], roof_ring_get, roof_ring_set),
    field!("roof", "walls", "text", ROOF_WALLS, [], roof_walls_get, roof_walls_set),
    inside!("roof", "slopes", "list", "deg per edge, none for a gable", [], Model::roof, Model::update_roof, kind,
        RoofKind::Footprint { slopes, .. } => slopes),
    field!("roof", "overhangs", "list", "m per edge, none for the roof overhang", [],
        |m, id| Ok(m.roof_edge_overhangs(id)?.text()),
        |m, id, t| {
            let v: Vec<Option<f64>> = read(t)?;
            m.set_roof_edge_overhangs(id, &v)
        }),
    field!("roof", "mansard", "list", "[height m, upper slope deg or none]", ["mansard_h", "mansard_deg"],
        roof_mansard_get, roof_mansard_set),
    field!("roof", "form", "choice", "gable, hip, shed, mansard or gambrel as the roof form tools set it, optionally with numbers: hip 35 (slope deg), mansard 70 25 1.5 (slope, upper slope deg, break height m); without a number a roof of one slope keeps it; custom keeps the slopes", [],
        roof_form_get, roof_form_set),
    inside!("roof", "a", "point", "m", ["ax", "ay"], Model::roof, Model::update_roof, kind, RoofKind::Extrusion { a, .. } => a),
    inside!("roof", "b", "point", "m", ["bx", "by"], Model::roof, Model::update_roof, kind, RoofKind::Extrusion { b, .. } => b),
    inside!("roof", "profile", "ring", "m", [], Model::roof, Model::update_roof, kind, RoofKind::Extrusion { profile, .. } => profile),
    inside!("roof", "depth", "length", "m", ["depth"], Model::roof, Model::update_roof, kind, RoofKind::Extrusion { depth, .. } => depth),
    inside!("roof", "tail", "point", "m", ["ax", "ay"], Model::roof, Model::update_roof, kind, RoofKind::Arrow { tail, .. } => tail),
    inside!("roof", "head", "point", "m", ["bx", "by"], Model::roof, Model::update_roof, kind, RoofKind::Arrow { head, .. } => head),
    inside!("roof", "rise", "length", "m", ["depth"], Model::roof, Model::update_roof, kind, RoofKind::Arrow { rise, .. } => rise),
    field!("roof", "arcs", "list", "bulge per profile stretch of an extruded roof, |b| <= 0.8; a barrel of rise r over span s is [-2r/s]", [],
        roof_arcs_get, roof_arcs_set),
    field!("roof", "join", "text", "roof <id> an extruded roof runs into, or none", [], roof_join_get, roof_join_set),
    level!("stair", Model::stair, Model::update_stair),
    level!("stair", "top_level", top_level, Model::stair, Model::update_stair),
    plain!("stair", "origin", "point", "m", ["origin", "x", "y"], Model::stair, Model::update_stair, origin),
    field!("stair", "angle", "angle", "deg", ["angle"],
        |m, id| Ok(degrees(m.stair(id)?.angle)),
        |m, id, t| {
            let mut s = m.stair(id)?;
            s.angle = read::<f64>(bare(t, &["deg"]))?.to_radians();
            m.update_stair(id, &s)
        }),
    material!("stair", Model::stair, Model::update_stair),
    plain!("stair", "stringer", "point", "m, [width,height] or none", ["stringer_w", "stringer_h"], Model::stair, Model::update_stair, stringer),
    field!("stair", "spiral", "list", "[radius m, core m, turn deg], none if not a spiral", [], stair_spiral_get, stair_spiral_set),
    field!("stair", "first", "int", "steps before the landing, none to share evenly", ["first"], stair_first_get, stair_first_set),
    inside!("stair", "gap", "length", "m", ["gap"], Model::stair, Model::update_stair, shape, StairShape::U { gap, .. } => gap),
    inside!("stair", "radius", "length", "m", ["spiral_r"], Model::stair, Model::update_stair, shape, StairShape::Spiral { radius, .. } => radius),
    inside!("stair", "core", "length", "m", ["spiral_core"], Model::stair, Model::update_stair, shape, StairShape::Spiral { core, .. } => core),
    inside!("stair", "spiral_turn", "angle", "rad", ["spiral_turn"], Model::stair, Model::update_stair, shape, StairShape::Spiral { turn, .. } => turn),
    field!("stair", "risers", "int", "risers from base to top; sets max_riser so the height splits evenly", [], stair::risers_get, stair::risers_set),
    field!("stair", "railings", "text", stair::RAILINGS, [], stair::railings_get, stair::railings_set),
    field!("railing", "path", "path", "m", [], railing_path_get,
        |m, id, t| {
            let p: Vec<P3> = read(t)?;
            m.set_railing_path(id, &p)
        }),
    field!("railing", "host", "text", RAILING_HOST, [], railing_host_get, railing_host_set),
    material!("railing", Model::railing, Model::update_railing),
    level!("wall", wall_spec, wall_w),
    field!("wall", "a", "point", "m", ["a", "ax", "ay"],
        |m, id| Ok(wall_spec(m, id)?.a.text()),
        |m, id, t| {
            let b = wall_spec(m, id)?.b;
            m.reshape_wall(id, read(t)?, b).map(drop)
        }),
    field!("wall", "b", "point", "m", ["b", "bx", "by"],
        |m, id| Ok(wall_spec(m, id)?.b.text()),
        |m, id, t| {
            let a = wall_spec(m, id)?.a;
            m.reshape_wall(id, a, read(t)?).map(drop)
        }),
    field!("wall", "bulge", "number", ARC, ["bulge", "axis_kind"],
        |m, id| Ok(m.wall_bulge(id)?.text()),
        |m, id, t| m.set_wall_bulge(id, read(t)?)),
    field!("wall", "top_roof", "int", "roof id, none for a flat top", ["top_roof"],
        |m, id| Ok(m.wall_top_roof(id)?.text()), wall_roof_set),
    plain!("wall", "offset0", "length", "m", ["offset0"], wall_spec, wall_w, offset0),
    field!("wall", "top_profile", "path", "m, [along,height]", ["top_profile"],
        |m, id| Ok(m.wall_top_profile(id)?.text()),
        |m, id, t| {
            let top: Option<Vec<P2>> = read(t)?;
            m.set_wall_top_profile(id, top.as_deref())
        }),
    field!("wall", "top", "text", wall::TOP, [], wall::top_get, wall::top_set),
    field!("wall", "location", "text", WALL_LOCATION, [], wall_location_get, wall_location_set),
    field!("wall", "top_offset", "length", "m above the top level", [], wall::top_offset_get, wall::top_offset_set),
    field!("wall", "base", "text", "level, or slab <id> the base stands on", [], wall::base_get, wall::base_set),
    field!("wall", "profile", "ring", "m, [[along,height],...] in the wall's elevation; none; gable or slope with a rise in m", [],
        wall::profile_get, wall::profile_set),
    field!("wall", "layers", "list", "[[material, thickness m],...] outside first; other walls of the type keep theirs", [],
        wall::layers_get, wall::layers_set),
    field!("wall", "join_a", "text", wall::JOINS, [], |m, id| wall::join_get(m, id, 0), |m, id, t| wall::join_set(m, id, 0, t)),
    field!("wall", "join_b", "text", wall::JOINS, [], |m, id| wall::join_get(m, id, 1), |m, id, t| wall::join_set(m, id, 1, t)),
    field!("wall", "openings", "list", "[[id, kind, along, width, sill, height],...]; a row without id is new; one left out is deleted", [],
        wall::openings_get, wall::openings_set),
    field!("wall", "sweeps", "list", "[[sweep or reveal, profile, left or right, height m],...]; one left out is deleted", [],
        wall::sweeps_get, wall::sweeps_set),
    field!("opening", "mark", "text", "door or window number as the numbering tool writes it; empty clears", [],
        |m, id| m.mark(ddc_model::TagHost::Opening(id)),
        |m, id, t| m.set_mark(ddc_model::TagHost::Opening(id), t)),
    field!("opening", "wall", "int", "id of the wall it is in; another one takes it at the nearest place", ["wall"],
        |m, id| Ok(m.sql().query_row("SELECT wall FROM opening WHERE id=?1", [id], |r| r.get::<_, i64>(0))?.to_string()),
        |m, id, t| {
            let to: i64 = read(t)?;
            let now: i64 = m.sql().query_row("SELECT wall FROM opening WHERE id=?1", [id], |r| r.get(0))?;
            if to == now { Ok(()) } else { m.rehost_opening(id, to, None) }
        }),
    field!("opening", "swing_side", "yesno", "yes: right of the wall direction", ["swing_side"],
        |m, id| Ok(door_swing(m, id)?.side.text()),
        |m, id, t| {
            let mut s = door_swing(m, id)?;
            s.side = read(t)?;
            m.set_opening_swing(id, s)
        }),
    field!("opening", "swing_hinge", "yesno", "yes: hinges at the far side", ["swing_hinge"],
        |m, id| Ok(door_swing(m, id)?.hinge.text()),
        |m, id, t| {
            let mut s = door_swing(m, id)?;
            s.hinge = read(t)?;
            m.set_opening_swing(id, s)
        }),
    field!("opening", "reveal", "text",
        "place in the wall and overlap of the wall on the frame: axis, outer, layerN or - (as it stands), then offset inwards, \
         overlap at the start, the end, above and below, m; none for the middle of the wall", ["reveal"],
        |m, id| Ok(m.opening_reveal(id)?.map_or("none".into(), |r| r.text())),
        |m, id, t| match t.trim() {
            "none" | "" => m.set_opening_reveal(id, None),
            t => match ddc_model::OpeningReveal::parse(t) {
                Some(r) => m.set_opening_reveal(id, Some(&r)),
                None => bad(format!("not a reveal: {t}; give the place and five numbers in m, as `outer 0.1 0.03 0.03 0.03 0`, or none")),
            },
        }),
    level!("col", Model::column, Model::update_column),
    opt_level!("col", "top_level", top_level, Model::column, Model::update_column),
    plain!("col", "structural", "yesno", "", ["structural"], Model::column, Model::update_column, structural),
    field!("col", "limits_rooms", "yesno", "", [],
        |m, id| Ok(m.column_limits_rooms(id)?.text()),
        |m, id, t| { let on: bool = read(t)?; m.set_column_limits_rooms(id, on) }),
    plain!("col", "top_at", "point", "m, none is upright", ["top_at", "tx", "ty"], Model::column, Model::update_column, top_at),
    level!("beam", Model::beam, Model::update_beam),
    opt_level!("beam", "top_level", top_level, Model::beam, Model::update_beam),
    plain!("beam", "a", "point", "m", ["ax", "ay", "az"], Model::beam, Model::update_beam, a),
    plain!("beam", "b", "point", "m", ["bx", "by", "bz"], Model::beam, Model::update_beam, b),
    plain!("beam", "bulge", "number", ARC, ["bulge"], Model::beam, Model::update_beam, bulge),
    choice!("beam", "join_start", JOINS, Model::beam, Model::update_beam, join_start),
    choice!("beam", "join_end", JOINS, Model::beam, Model::update_beam, join_end),
    level!("curtain_wall", curtain_r, curtain_w),
    plain!("curtain_wall", "name", "text", "", ["name"], curtain_r, curtain_w, name),
    plain!("curtain_wall", "a", "point", "m", ["a", "ax", "ay"], curtain_r, curtain_w, a),
    plain!("curtain_wall", "b", "point", "m", ["b", "bx", "by"], curtain_r, curtain_w, b),
    plain!("curtain_wall", "bulge", "number", ARC, ["bulge"], curtain_r, curtain_w, bulge),
    // mullions and frame; empty restores the class default
    field!("curtain_wall", "material", "material", "", ["material"],
        |m, id| Ok(m.curtain_frame_material(id)?.unwrap_or_default()),
        |m, id, t| {
            let v = if t.trim().is_empty() { None } else { Some(material_of(m, t)?) };
            m.set_curtain_frame_material(&[id], v.as_deref())
        }),
    plain!("curtain_wall", "top", "path", "m, [along,height]", ["top", "top_profile"], curtain_r, curtain_w, top),
    field!("curtain_wall", "panels", "list", "[[u,v,kind],...], cells from 0", ["panels"], cw_panels_get, cw_panels_set),
    field!("curtain_wall", "mullions", "list", "[[u|v,line,segment,section],...]", ["lines", "mullion_lines"],
        cw_mullions_get, cw_mullions_set),
    field!("curtain_wall", "segments_removed", "list", SEGMENT_FORM, [], cw_segments_get, cw_segments_set),
    field!("curtain_wall", "merged", "list", MERGE_FORM, [], cw_merged_get, cw_merged_set),
    field!("curtain_wall", "pinned_lines", "list", "[[u|v,line],...] inner lines", [], cw_pins_get, cw_pins_set),
    field!("curtain_wall", "even_spacing", "list", "[u|v,...] directions", [], cw_even_get, cw_even_set),
    field!("curtain_wall", "grid_lines", "list", LINES_FORM, [], cw_lines_get, cw_lines_set),
    level!("mep_run", Model::mep_run, run_w),
    field!("mep_run", "system", "int", "system id; what the run is joined to goes with it", ["system"],
        |m, id| Ok(m.mep_run(id)?.system.text()),
        |m, id, t| super::mep::set_system(m, id, read::<i64>(t)? as f64)),
    field!("mep_run", "end_elevation", "length", "m, height of the last point; the start stays, level legs share the fall", [],
        |m, id| Ok(m.mep_run(id)?.points.last().map_or(0.0, |p| p.2).text()),
        |m, id, t| {
            let (s, z) = (m.mep_run(id)?, read::<f64>(t)?);
            if s.points.last().is_some_and(|p| (p.2 - z).abs() < 1e-9) {
                return Ok(());
            }
            let r = ddc_model::with_run_end_z(&s, z).and_then(|s| m.mep_set_run(id, &s));
            r.map_err(|e| Error::Invalid(super::mep::explain(&e)))
        }),
    field!("mep_run", "dn", "int", "mm", ["dn"],
        |m, id| {
            let s = m.mep_run(id)?;
            match s.material {
                Some(_) => Ok(s.dn.text()),
                None => none("dn: a run without a material has no size list"),
            }
        },
        run_dn_set),
    plain!("mep_run", "bend", "length", "m", ["bend"], Model::mep_run, run_w, bend),
    plain!("mep_run", "points", "path", "m", ["points"], Model::mep_run, run_w, points),
    plain!("mep_run", "cap_start", "yesno", "", ["caps", "cap0"], Model::mep_run, run_w, caps.0),
    plain!("mep_run", "cap_end", "yesno", "", ["caps", "cap1"], Model::mep_run, run_w, caps.1),
    field!("mep_run", "link_start", "text", RUN_LINK, [], |m, id| run_link_get(m, id, 0), |m, id, t| run_link_set(m, id, 0, t)),
    field!("mep_run", "link_end", "text", RUN_LINK, [], |m, id| run_link_get(m, id, 1), |m, id, t| run_link_set(m, id, 1, t)),
    plain!("mep_run", "wall", "length", "m", ["wall"], Model::mep_run, run_w, section.wall),
    plain!("mep_run", "lining", "length", "m", ["lining"], Model::mep_run, run_w, section.lining),
    field!("mep_run", "section_shape", "choice", "round, rect or oval", ["shape"], run_shape_get, run_shape_set),
    level!("room", room_spec, Model::update_room),
    plain!("room", "name", "text", "", ["name"], room_spec, Model::update_room, name),
    plain!("room", "number", "text", "", ["number"], room_spec, Model::update_room, number),
    plain!("room", "point", "point", "m", ["point", "px", "py"], room_spec, Model::update_room, point),
    field!("room", "outline", "ring", "m", ["outline"],
        |m, id| match m.room_outline(id)? {
            Some(o) => Ok(o.text()),
            None => none("outline: walls close this room"),
        },
        |m, id, t| {
            let p = room_spec(m, id)?.point;
            let o: Vec<P2> = read(t)?;
            m.set_room_shape(id, p, Some(&o))
        }),
    field!("room", "floor_finish", "text", "", [],
        |m, id| crate::room_finish::get(m, id, "floor_finish"),
        |m, id, t| crate::room_finish::set(m, id, "floor_finish", t)),
    field!("room", "wall_finish", "text", "", [],
        |m, id| crate::room_finish::get(m, id, "wall_finish"),
        |m, id, t| crate::room_finish::set(m, id, "wall_finish", t)),
    field!("room", "ceiling_finish", "text", "", [],
        |m, id| crate::room_finish::get(m, id, "ceiling_finish"),
        |m, id, t| crate::room_finish::set(m, id, "ceiling_finish", t)),
    level!("room_sep", Model::room_sep, Model::update_room_sep),
    plain!("room_sep", "a", "point", "m", ["a", "ax", "ay"], Model::room_sep, Model::update_room_sep, a),
    plain!("room_sep", "b", "point", "m", ["bx", "by"], Model::room_sep, Model::update_room_sep, b),
    plain!("zone", "name", "text", "", ["name"], Model::zone, Model::update_zone, name),
    plain!("zone", "rooms", "list", "room ids", ["rooms"], Model::zone, Model::update_zone, rooms),
    level!("shaft", Model::shaft, Model::update_shaft),
    level!("shaft", "top_level", top_level, Model::shaft, Model::update_shaft),
    plain!("shaft", "base_offset", "length", "m", ["base_offset"], Model::shaft, Model::update_shaft, base_offset),
    plain!("shaft", "top_offset", "length", "m", ["top_offset"], Model::shaft, Model::update_shaft, top_offset),
    plain!("shaft", "ring", "ring", "m", ["ring"], Model::shaft, Model::update_shaft, ring),
    level!("iso_footing", Model::footing, Model::update_footing),
    plain!("iso_footing", "column", "int", "column id or none", ["column", "col"], Model::footing, Model::update_footing, column),
    plain!("iso_footing", "at", "point", "m", ["at", "x", "y"], Model::footing, Model::update_footing, at),
    plain!("iso_footing", "round", "yesno", "", ["round"], Model::footing, Model::update_footing, round),
    plain!("iso_footing", "steps", "list", "m, [width,length,height]", ["steps"], Model::footing, Model::update_footing, steps),
    material!("iso_footing", Model::footing, Model::update_footing),
    level!("strip_footing", Model::strip_footing, Model::update_strip_footing),
    plain!("strip_footing", "wall", "int", "wall id or none", ["wall"], Model::strip_footing, Model::update_strip_footing, wall),
    plain!("strip_footing", "a", "point", "m", ["a", "ax", "ay"], Model::strip_footing, Model::update_strip_footing, a),
    plain!("strip_footing", "b", "point", "m", ["b", "bx", "by"], Model::strip_footing, Model::update_strip_footing, b),
    plain!("strip_footing", "bulge", "number", ARC, ["bulge"], Model::strip_footing, Model::update_strip_footing, bulge),
    material!("strip_footing", Model::strip_footing, Model::update_strip_footing),
    level!("raft", Model::raft, Model::update_raft),
    plain!("raft", "ring", "ring", "m", ["ring"], Model::raft, Model::update_raft, ring),
    plain!("raft", "edge_width", "length", "m", ["edge_width"], Model::raft, Model::update_raft, edge_width),
    plain!("raft", "edge_depth", "length", "m", ["edge_depth"], Model::raft, Model::update_raft, edge_depth),
    material!("raft", Model::raft, Model::update_raft),
    level!("brace", Model::brace, Model::update_brace),
    field!("brace", "a", "point", "m", ["ax", "ay", "az"], |m, id| Ok(m.brace(id)?.a.text()), |m, id, t| brace_end(m, id, t, true)),
    field!("brace", "b", "point", "m", ["bx", "by", "bz"], |m, id| Ok(m.brace(id)?.b.text()), |m, id, t| brace_end(m, id, t, false)),
    level!("truss", Model::truss, Model::update_truss),
    choice!("truss", "web", WEBS, Model::truss, Model::update_truss, web),
    field!("truss", "chord", "choice", "", ["chord"], |m, id| Ok(m.truss(id)?.chord.text().to_string()), |m, id, t| {
        let mut s = m.truss(id)?;
        s.chord = word(t, CHORDS, |x| x.text())?;
        s.panels = truss_panels(s.panels, s.chord);
        m.update_truss(id, &s)
    }),
    plain!("truss", "a", "point", "m", ["a", "ax", "ay", "az"], Model::truss, Model::update_truss, a),
    plain!("truss", "b", "point", "m", ["b", "bx", "by", "bz"], Model::truss, Model::update_truss, b),
    field!("truss", "panels", "int", "", ["panels"], |m, id| Ok(m.truss(id)?.panels.text()), |m, id, t| {
        let mut s = m.truss(id)?;
        s.panels = truss_panels(read(t)?, s.chord);
        m.update_truss(id, &s)
    }),
    plain!("truss", "chord_type", "int", "member type id", ["chord_type"], Model::truss, Model::update_truss, chord_type),
    plain!("truss", "web_type", "int", "member type id", ["web_type"], Model::truss, Model::update_truss, web_type),
    level!("beam_system", Model::beam_system, Model::update_beam_system),
    plain!("beam_system", "member_type", "int", "member type id", ["member_type", "mtype"], Model::beam_system, Model::update_beam_system, member_type),
    plain!("beam_system", "ring", "ring", "m", ["ring"], Model::beam_system, Model::update_beam_system, ring),
    plain!("beam_system", "holes", "rings", "m", ["holes"], Model::beam_system, Model::update_beam_system, holes),
    plain!("beam_system", "start_edge", "int", "edge number or none", ["start_edge"], Model::beam_system, Model::update_beam_system, start_edge),
    field!("beam_system", "layout", "choice", "fixed_start, fixed_center, max_equal or fixed_count N", ["layout", "rule", "count"],
        |m, id| Ok(layout_text(m.beam_system(id)?.layout)),
        |m, id, t| {
            let mut s = m.beam_system(id)?;
            s.layout = layout_read(t)?;
            m.update_beam_system(id, &s)
        }),
    plain!("beam_system", "end_gap", "length", "m", ["end_gap"], Model::beam_system, Model::update_beam_system, end_gap),
    field!("beam_system", "zjust", "choice", "bottom, center or top", ["zjust"],
        |m, id| Ok(just_word(m.beam_system(id)?.zjust).to_string()),
        |m, id, t| {
            let mut s = m.beam_system(id)?;
            s.zjust = word(t, JUSTS, just_word)?;
            m.update_beam_system(id, &s)
        }),
    level!("ramp", Model::ramp, Model::update_ramp),
    opt_level!("ramp", "top_level", top_level, Model::ramp, Model::update_ramp),
    plain!("ramp", "base_offset", "length", "m", ["base_offset"], Model::ramp, Model::update_ramp, base_offset),
    plain!("ramp", "top_offset", "length", "m", ["top_offset"], Model::ramp, Model::update_ramp, top_offset),
    field!("ramp", "slope", "number", "%", ["slope"],
        |m, id| Ok(((m.ramp(id)?.slope * 1e11).round() / 1e9).text()),
        |m, id, t| {
            let mut s = m.ramp(id)?;
            s.slope = read::<f64>(bare(t, &["%"]))? / 100.0;
            m.update_ramp(id, &s)
        }),
    plain!("ramp", "landing", "length", "m", ["landing"], Model::ramp, Model::update_ramp, landing),
    plain!("ramp", "max_run", "length", "m", ["max_run"], Model::ramp, Model::update_ramp, max_run),
    plain!("ramp", "path", "path", "m", ["path"], Model::ramp, Model::update_ramp, path),
    material!("ramp", Model::ramp, Model::update_ramp),
    level!("solid", Model::solid, Model::update_solid),
    plain!("solid", "name", "text", "", ["name"], Model::solid, Model::update_solid, name),
    plain!("solid", "void", "yesno", "", ["void"], Model::solid, Model::update_solid, void),
    material!("solid", Model::solid, Model::update_solid),
    field!("solid", "ifc_class", "text", "export class or none", ["ifc", "ifc_class"],
        |m, id| Ok(m.solid(id)?.ifc.map(|c| c.class).text()),
        |m, id, t| {
            let mut s = m.solid(id)?;
            s.ifc = match read::<Option<String>>(t)? {
                None => None,
                Some(c) => {
                    let kept = s.ifc.as_ref().and_then(|o| SolidIfc::new(&c, Some(&o.predefined)).ok());
                    Some(match kept {
                        Some(k) => k,
                        None => SolidIfc::new(&c, None)?,
                    })
                }
            };
            m.update_solid(id, &s)
        }),
    field!("solid", "ifc_type", "text", "predefined type of the class", ["ifc_type"],
        |m, id| match m.solid(id)?.ifc {
            Some(c) => Ok(c.predefined.text()),
            None => none("ifc_type: set ifc_class first"),
        },
        |m, id, t| {
            let mut s = m.solid(id)?;
            let Some(c) = &s.ifc else { return none("ifc_type: set ifc_class first") };
            s.ifc = Some(SolidIfc::new(&c.class, Some(t))?);
            m.update_solid(id, &s)
        }),
    level!("mass", Model::mass, Model::update_mass),
    plain!("mass", "name", "text", "", ["name"], Model::mass, Model::update_mass, name),
    plain!("mass", "void", "yesno", "", ["void"], Model::mass, Model::update_mass, void),
    plain!("mass", "inplace", "yesno", "", ["inplace"], Model::mass, Model::update_mass, inplace),
    // the history panel: Convert, then the parameter cells (edit_mass_timeline), one undo step
    field!("mass", "history", "choice", "plain or timeline; timeline turns the form history into editable steps", [],
        |m, id| Ok(if m.mass_timeline(id)?.is_some() { "timeline" } else { "plain" }.to_string()),
        |m, id, t| match (t.trim(), m.mass_timeline(id)?.is_some()) {
            ("timeline", false) => m.mass_to_timeline(id),
            ("timeline", true) | ("plain", false) => Ok(()),
            ("plain", true) => bad("a timeline does not go back to a plain form history"),
            _ => bad("history is plain or timeline"),
        }),
    field!("mass", "params", "list", "JSON object of the timeline parameters and their expressions, as {\"Depth\": \"2m\"}", [],
        |m, id| {
            let t = m.mass_timeline(id)?.ok_or_else(|| Error::Invalid("not a property of this element: set history to timeline first".into()))?;
            let o: serde_json::Map<String, J> = t.params.iter().map(|p| (p.name.clone(), J::String(p.expr.clone()))).collect();
            Ok(J::Object(o).to_string())
        },
        |m, id, t| {
            let want: std::collections::BTreeMap<String, String> = serde_json::from_str(t)
                .map_err(|_| Error::Invalid("params is a JSON object of names and expressions".into()))?;
            m.edit_mass_timeline(id, |tl| {
                for (n, x) in &want {
                    if tl.params.iter().any(|p| p.name == *n && p.expr == *x) {
                        continue;
                    }
                    tl.set_param(n, x)?;
                }
                Ok(())
            })
        }),
    // the history panel's step edits (arguments, suppression, order, removal, modifiers, marker)
    field!("mass", "features", "list", "JSON of the timeline steps in their order and the roll-back marker", [], steps::features_get, steps::features_set),
    plain!("toposolid", "name", "text", "", ["name"], Model::toposolid, Model::update_toposolid, name),
    material!("toposolid", Model::toposolid, Model::update_toposolid),
    plain!("toposolid", "points", "path", "m", ["points"], Model::toposolid, Model::update_toposolid, points),
    plain!("toposolid", "breaklines", "rings", "m", ["breaklines"], Model::toposolid, Model::update_toposolid, breaklines),
    plain!("toposolid", "boundary", "ring", "m", ["boundary"], Model::toposolid, Model::update_toposolid, boundary),
    field!("toposolid", "pads", "list", topo::PADS, [], topo::pads_get, topo::pads_set),
    field!("toposolid", "regions", "list", topo::REGIONS, [], topo::regions_get, topo::regions_set),
    plain!("grid", "name", "text", "", ["name"], grid_r, Model::update_grid, name),
    plain!("grid", "a", "point", "m", ["a", "ax", "ay"], grid_r, Model::update_grid, a),
    plain!("grid", "b", "point", "m", ["bx", "by"], grid_r, Model::update_grid, b),
    plain!("grid", "bulge", "number", ARC, ["bulge"], grid_r, Model::update_grid, bulge),
    opt_level!("grid", "base_level", base_level, grid_r, Model::update_grid),
    opt_level!("grid", "top_level", top_level, grid_r, Model::update_grid),
    plain!("grid", "bubble_start", "yesno", "", ["bubbles"], grid_r, Model::update_grid, bubble_start),
    plain!("grid", "bubble_end", "yesno", "", ["bubbles"], grid_r, Model::update_grid, bubble_end),
    field!("ref_plane", "name", "text", "", ["name"],
        |m, id| Ok(m.ref_plane(id)?.0),
        |m, id, t| {
            let (_, a, b) = m.ref_plane(id)?;
            m.update_ref_plane(id, t.trim(), a, b)
        }),
    field!("ref_plane", "a", "point", "m", ["a", "ax", "ay"],
        |m, id| Ok(m.ref_plane(id)?.1.text()),
        |m, id, t| {
            let (n, _, b) = m.ref_plane(id)?;
            m.update_ref_plane(id, &n, read(t)?, b)
        }),
    field!("ref_plane", "b", "point", "m", ["bx", "by"],
        |m, id| Ok(m.ref_plane(id)?.2.text()),
        |m, id, t| {
            let (n, a, _) = m.ref_plane(id)?;
            m.update_ref_plane(id, &n, a, read(t)?)
        }),
    level!("comp", Model::component, comp_w),
    field!("comp", "at", "point", "m", ["x", "y", "z"],
        |m, id| Ok(comp_free(m, id)?.at.text()),
        |m, id, t| {
            let mut s = comp_free(m, id)?;
            s.at = read(t)?;
            comp_w(m, id, &s)
        }),
    plain!("comp", "mirror", "yesno", "", ["mirror"], Model::component, comp_w, mirror),
    field!("comp", "plumb", "yesno", "on a roof: yes stands upright, no lies in the slope", ["host_plumb"],
        |m, id| {
            let s = m.component(id)?;
            let CompHost::Roof { plumb, .. } = s.host else { return none("plumb: only a component on a roof has it") };
            Ok(m.stands_plumb(s.ctype, plumb)?.text())
        },
        |m, id, t| {
            let mut s = m.component(id)?;
            let CompHost::Roof { plumb, .. } = &mut s.host else { return none("plumb: only a component on a roof has it") };
            *plumb = Some(read(t)?);
            comp_w(m, id, &s)
        }),
    field!("comp", "host", "text", COMP_HOST, [], comp_host_get, comp_host_set),
    // the joints panel's actions: add, delete, limits, drive; one per call, one undo step each
    field!("comp", "joints", "list", "JSON list of the joints of the component, angles in degrees, slides in m", [], steps::joints_get, steps::joints_set),
    field!("comp", "ports", "list", dev_port::PORTS, [], dev_port::get, dev_port::set),
    plain!("rebar_set", "rtype", "int", "bar type id", ["rtype"], rebar_r, Model::update_rebar_set, rtype),
    plain!("rebar_set", "mark", "text", "", ["mark"], rebar_r, Model::update_rebar_set, mark),
    field!("analytical_adj", "start", "point", "m, offset of the axis start", ["dax", "day", "daz"],
        |m, id| Ok(json!(an_get(m, id)?.start).to_string()),
        |m, id, t| { let v = an_point(t)?; an_put(m, id, |a| a.start = v) }),
    field!("analytical_adj", "end", "point", "m, offset of the axis end", ["dbx", "dby", "dbz"],
        |m, id| Ok(json!(an_get(m, id)?.end).to_string()),
        |m, id, t| { let v = an_point(t)?; an_put(m, id, |a| a.end = v) }),
    field!("analytical_adj", "release_start", "choice", "default, fixed or pinned", ["rel_a"],
        |m, id| Ok(an_release(an_get(m, id)?.release_start)),
        |m, id, t| { let v = an_release_read(t)?; an_put(m, id, |a| a.release_start = v) }),
    field!("analytical_adj", "release_end", "choice", "default, fixed or pinned", ["rel_b"],
        |m, id| Ok(an_release(an_get(m, id)?.release_end)),
        |m, id, t| { let v = an_release_read(t)?; an_put(m, id, |a| a.release_end = v) }),
    // the move of the panel (rebar_move): the bars are placed again in the new host, one undo step
    field!("rebar_set", "host", "list", "[kind, id]: the bars move to that beam, column, wall, slab or footing",
        ["host_kind", "host"],
        |m, id| { let s = rebar_r(m, id)?; Ok(json!([s.host_kind, s.host]).to_string()) },
        |m, id, t| {
            let (kind, host): (String, i64) = serde_json::from_str(t)
                .map_err(|_| Error::Invalid("host is [kind, id], as [\"beam\", 12]".into()))?;
            let s = rebar_r(m, id)?;
            // its own host back is no move: nothing to place again
            if s.host_kind == kind && s.host == host {
                return Ok(());
            }
            m.rehost_rebar_sets(&[id], &kind, host)
        }),
    field!("rebar_set", "shape", "choice", "00 straight, 11 L, 21 U", ["shape"],
        |m, id| rebar_get(m, id, |l| match l {
            RebarLayout::Long { shape, .. } => Some(shape.code().to_string()),
            _ => None,
        }),
        |m, id, t| {
            let v = word(t, BAR_SHAPES, |x| x.code())?;
            rebar_set(m, id, |l| Ok(match l { RebarLayout::Long { shape, .. } => { *shape = v; true } _ => false }))
        }),
    field!("rebar_set", "hook_a", "int", "deg: 0, 90, 135 or 180", ["hook_a"],
        |m, id| hook_get(m, id, false), |m, id, t| hook_set(m, id, t, false)),
    field!("rebar_set", "hook_b", "int", "deg: 0, 90, 135 or 180", ["hook_b"],
        |m, id| hook_get(m, id, true), |m, id, t| hook_set(m, id, t, true)),
    field!("rebar_set", "pos", "choice", "bars: bottom, top, sides, corners, perimeter; mesh: both, top, bottom", ["pos"],
        |m, id| rebar_get(m, id, |l| match l {
            RebarLayout::Long { pos, .. } => Some(pos.name().to_string()),
            RebarLayout::Area { faces, .. } => Some(faces.name().to_string()),
            _ => None,
        }),
        |m, id, t| rebar_set(m, id, |l| {
            match l {
                RebarLayout::Long { pos, .. } => *pos = word(t, &RebarPos::ALL, |x| x.name())?,
                RebarLayout::Area { faces, .. } => *faces = word(t, &RebarFaces::ALL, |x| x.name())?,
                _ => return Ok(false),
            }
            Ok(true)
        })),
    bars!("leg", "length", "m, 0 is the full height", ["leg"], RebarLayout::Long { leg: x, .. } => x),
    field!("rebar_set", "rule", "text", "max STEP, spacing STEP, fixed COUNT or zones LENGTH END_STEP MIDDLE_STEP, m",
        ["rule", "end_zone", "end_spacing"],
        |m, id| rebar_get(m, id, |l| match l {
            RebarLayout::Stirrup { rule, .. } => Some(rule_text(*rule)),
            _ => None,
        }),
        |m, id, t| {
            let v = rule_read(t)?;
            rebar_set(m, id, |l| Ok(match l { RebarLayout::Stirrup { rule, .. } => { *rule = v; true } _ => false }))
        }),
    field!("rebar_set", "angle", "angle", "deg", ["angle"],
        |m, id| rebar_get(m, id, |l| match l {
            RebarLayout::Area { angle, .. } => Some(degrees(*angle)),
            _ => None,
        }),
        |m, id, t| {
            let v: f64 = read(bare(t, &["deg", "\u{b0}"]))?;
            rebar_set(m, id, |l| Ok(match l { RebarLayout::Area { angle, .. } => { *angle = v.to_radians(); true } _ => false }))
        }),
    bars!("rtype2", "int", "bar type id of the second direction", ["rtype2"], RebarLayout::Area { minor_type: x, .. } => x),
    bars!("spacing2", "length", "m", ["spacing2"], RebarLayout::Area { minor_spacing: x, .. } => x),
    bars!("a", "point", "m, in the axes of the host", ["ax", "ay", "az"], RebarLayout::Free { a: x, .. } => x),
    bars!("b", "point", "m, in the axes of the host", ["bx", "by", "bz"], RebarLayout::Free { b: x, .. } => x),
    field!("anno", "points", "path", "m", ["pts"], anno_pts_get, anno_pts_set),
    field!("anno", "closed", "yesno", "", ["closed"], anno_closed_get, anno_closed_set),
    field!("anno", "text", "text", "lines split by \n", [], |m, id| Ok(anno_note(m, id)?.text), anno_text_set),
    field!("anno", "align", "choice", "left, center or right", [],
        |m, id| Ok(align_word(anno_note(m, id)?.align).to_string()),
        |m, id, t| { let v = word(t, ALIGNS, align_word)?; anno_note_set(m, id, |n| { n.align = v; Ok(()) }) }),
    field!("anno", "mark", "text", "", [], anno_mark_get, anno_mark_set),
    field!("anno", "boundary", "yesno", "", [], anno_boundary_get, anno_boundary_set),
    field!("anno", "text_style", "text", "style name or none", ["text_style"], anno_ts_get, anno_ts_set),
    field!("anno", "line_style", "text", "style name or none", ["line_style"], anno_ls_get, anno_ls_set),
    field!("anno", "dim_style", "text", "style name or none", ["dim_style"], anno_ds_get, anno_ds_set),
];

/// Stored columns shown under another name.
pub const COVERED: &[(&str, &[&str], &str)] = &[
    ("stair", &["kind", "turn"], "stair_shape"),
    ("col", &["x"], "x"),
    ("col", &["y"], "y"),
    ("railing", &["rail_w"], "rail_w"),
    ("railing", &["rail_h"], "rail_h"),
    ("mep_run", &["insulation"], "insulation"),
    ("curtain_wall", &["ugrid"], "grid_u"),
    ("curtain_wall", &["vgrid"], "grid_v"),
    ("curtain_wall", &["mullion_in"], "mullion_w"),
    ("curtain_wall", &["mullion_border"], "border_w"),
    ("mep_run", &["w"], "width"),
    ("mep_run", &["h"], "height"),
    ("beam_system", &["z"], "struct_rows.ref_z"),
    ("strip_footing", &["ecc"], "offset"),
    ("beam", &["top_offset"], "b"),
];

const HOSTED: &str = "a component stays on its host: use move_elements to move it there, or set host";
const FOLLOWS: &str = "the end follows its member: move that member";
const IMPORTED: &str = "imported geometry: make it editable first";
const LONG: &str = "only a set of long bars has it";
const STIRRUP: &str = "only a set of stirrups has it: in other sets set rebar_spacing or rebar_count";
const AREA: &str = "only an area mesh has it";
const FREE: &str = "only a free bar has it";

/// Stored values that are not set on their own: the reason, and what to do instead.
pub const DERIVED: &[(&str, &str, &str)] = &[
    ("roof", "kind", "a roof keeps the way it is made: set ring, slopes, profile or rise, or make a new roof"),
    ("railing", "level", "a railing stays on its level: give path points other heights, or make it on the other level"),
    ("railing", "stair", "the railing follows its stair: edit the stair"),
    ("railing", "side", "set host: stair <id> left or right"),
    ("wall", "top_auto", "computed: says whether the top follows the roof; set top_roof, or top_profile to shape it by hand"),
    ("wall", "top_core", "computed from top_profile"),
    ("curtain_wall", "top_auto", "computed: says whether the top follows the roof; set top to shape it by hand"),
    ("opening", "kind", "a door stays a door: delete it and place the other kind"),
    ("opening", "etype", "the door or window type follows the fill: change the type with set_type"),
    ("opening", "swing_side", "only a door has a leaf"),
    ("opening", "swing_hinge", "only a door has a leaf"),
    ("stair", "first", "only a stair with a landing has it: set stair_shape"),
    ("stair", "gap", "only a U stair has it: set stair_shape"),
    ("stair", "spiral_r", "only a spiral stair has it: set spiral"),
    ("stair", "spiral_core", "only a spiral stair has it: set spiral"),
    ("stair", "spiral_turn", "only a spiral stair has it: set spiral"),
    ("roof", "ax", "only an extruded or arrow roof has it"),
    ("roof", "ay", "only an extruded or arrow roof has it"),
    ("roof", "bx", "only an extruded or arrow roof has it"),
    ("roof", "by", "only an extruded or arrow roof has it"),
    ("roof", "depth", "only an extruded or arrow roof has it"),
    ("roof", "mansard_h", "only a footprint roof has it"),
    ("roof", "mansard_deg", "only a footprint roof has it"),
    ("room", "outline", "walls close this room: move them"),
    ("mep_run", "domain", "a pipe stays a pipe: draw a run of the other kind"),
    ("mep_run", "dn", "a run without a material has no size list: set mep.row.material first, or the width"),
    ("comp", "x", HOSTED),
    ("comp", "y", HOSTED),
    ("comp", "z", HOSTED),
    ("comp", "host_wall", HOSTED),
    ("comp", "host_slab", HOSTED),
    ("comp", "host_ceiling", HOSTED),
    ("comp", "host_roof", HOSTED),
    ("comp", "host_plumb", "only a component on a roof has it: set host to a roof, then plumb"),
    ("comp", "vals", "set the family parameters listed here one by one"),
    ("comp", "tilt", "use rotate_elements"),
    ("brace", "start", FOLLOWS),
    ("brace", "end", FOLLOWS),
    ("brace", "host_a", FOLLOWS),
    ("brace", "host_b", FOLLOWS),
    ("brace", "ref_a", FOLLOWS),
    ("brace", "ref_b", FOLLOWS),
    ("brace", "t_a", FOLLOWS),
    ("brace", "t_b", FOLLOWS),
    ("iso_footing", "ex", "computed from at and the column: set at"),
    ("iso_footing", "ey", "computed from at and the column: set at"),
    ("iso_footing", "frot", "computed from the column it follows"),
    ("iso_footing", "ftop", "computed from the column it follows"),
    ("strip_footing", "ftop", "computed from the wall it follows"),
    ("solid", "ifc_type", "a solid without a class has no type: set ifc_class first"),
    ("solid", "kind", "set height, or use the edit tools of the solid"),
    ("solid", "plane", "use move_elements and rotate_elements"),
    ("solid", "frame", "use move_elements and rotate_elements"),
    ("solid", "form", "set height, or use the edit tools of the solid"),
    ("solid", "def", "set height, or use the edit tools of the solid"),
    ("mass", "form", "set height, or use the mass edit tools"),
    ("mesh", "*", IMPORTED),
    ("analytical_adj", "*", "set start, end, release_start or release_end; the member it adjusts stays"),
    ("rebar_set", "host_kind", "set host to [kind, id]: the bars move to that element"),
    ("rebar_set", "layout", "a set keeps its kind: place a new set of the other kind"),
    ("rebar_set", "shape", LONG),
    ("rebar_set", "leg", LONG),
    ("rebar_set", "pos", "only long bars and an area mesh have it"),
    ("rebar_set", "hook_a", "only bars and stirrups have it"),
    ("rebar_set", "hook_b", "only bars and stirrups have it"),
    ("rebar_set", "rule", STIRRUP),
    ("rebar_set", "end_zone", STIRRUP),
    ("rebar_set", "end_spacing", STIRRUP),
    ("rebar_set", "angle", AREA),
    ("rebar_set", "rtype2", AREA),
    ("rebar_set", "spacing2", AREA),
    ("rebar_set", "ax", FREE),
    ("rebar_set", "ay", FREE),
    ("rebar_set", "az", FREE),
    ("rebar_set", "bx", FREE),
    ("rebar_set", "by", FREE),
    ("rebar_set", "bz", FREE),
    ("anno", "view_kind", "a note stays in its view: draw it in the other view"),
    ("anno", "view_id", "a note stays in its view: draw it in the other view"),
    ("anno", "kind", "a note keeps its kind: draw the other one"),
    ("anno", "text_style", "only a text note or a spot has it: set line_style"),
    ("anno", "line_style", "a text note or a spot has a text style: set text_style"),
    ("anno", "dim_style", "only a dimension chain has it"),
    ("anno", "data", "set text, align, mark, boundary, points or closed, or edit the note on the plan"),
];

/// A point list as the element API writes it: what a caller compares with a value it read.
pub fn points_text(pts: &[(f64, f64)]) -> String {
    pts.to_vec().text()
}

#[path = "fields_wall.rs"]
mod wall;

#[path = "fields_area.rs"]
pub mod area;

#[path = "fields_project.rs"]
mod project;

#[path = "fields_param.rs"]
mod param;

#[path = "fields_tag.rs"]
mod tag;

#[path = "fields_dimstyle.rs"]
mod dim_style;

#[path = "fields_type.rs"]
mod type_ratings;

#[path = "fields_view.rs"]
mod views;

#[path = "fields_host.rs"]
mod host_cut;

#[path = "fields_port.rs"]
mod dev_port;
#[path = "fields_run_size.rs"]
pub mod run_size;

#[path = "fields_roof_edge.rs"]
pub mod roof_edge;

#[path = "fields_slab_shape.rs"]
pub mod slab_shape;

#[path = "fields_stair.rs"]
pub mod stair;

#[path = "fields_topo.rs"]
pub mod topo;

#[path = "fields_railing.rs"]
pub mod railing;

#[cfg(test)]
#[path = "fields_railing_tests.rs"]
mod railing_tests;

#[cfg(test)]
#[path = "fields_stair_tests.rs"]
mod stair_tests;

#[cfg(test)]
#[path = "fields_area_tests.rs"]
mod area_tests;

#[cfg(test)]
#[path = "fields_tests.rs"]
mod tests;
