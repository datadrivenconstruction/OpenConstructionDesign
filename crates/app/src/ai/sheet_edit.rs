// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `edit_sheets`: the sheets of a project edited the way a person asks for it, in one plan item.
//! Views are named singly or as a group ("plans", "sections"); they are put on a sheet (made
//! when there is none of that number), moved between sheets, rescaled, taken off, hidden parts
//! of, dimensioned, and the sheets are packed again with what does not fit carried on to
//! further ones. The call works on a picture of the sheets, then writes down what changed.

use ddc_ai::registry::ErrorCode;
use ddc_ai::{CallCx, ImageData};
use ddc_io::sheets::{self as io, Foot};
use ddc_model::{
    increment_number, Error, Model, PlanView, SchedulePlace, SectionSpec, SheetDef, ViewKey, ViewKind, ViewRef,
    ViewportDef, DSET_FIELD, GFX_CATEGORIES, PAPERS,
};
use serde_json::{json, Value as J};

use super::fmt;
use super::modify_cmds::{add_op, bad, finite, flag};
use super::modify_plan::{Made, ToolAct};
use super::plan::PlanOp;
use super::session::{Core, Done};
use super::sheet_tools::{coded, dims_of, label_of, with_json, FIT_SCALES};

/// Paper kept free at the left and foot of a view that gets dimension chains, mm.
const CHAINS_MM: f64 = 26.0;
/// Model margin around an element a view is cropped to, m.
const CROP_MARGIN: f64 = 0.6;
/// Longest picture side sent back, px.
const PICTURE_PX: u32 = 1100;
/// Sheets named in the answer.
const LISTED: usize = 12;

/// A sheet of the model, or the n-th one the step makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Id(i64),
    New(usize),
}

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Section(SectionSpec),
    NewSheet(SheetDef),
    Sheet(i64, SheetDef),
    DropSheet(i64),
    Drop { views: Vec<i64>, tables: Vec<i64> },
    /// `section`: the view is the section this step makes.
    View { id: Option<i64>, at: At, def: ViewportDef, section: bool },
    Table { id: Option<i64>, at: At, key: String, pos: (f64, f64), defs: Option<String> },
    Order(Vec<At>),
    Renumber(Vec<i64>, String),
    Show { view: ViewKey, category: &'static str, visible: bool },
    /// Dimension chains of a plan, a section or (`None`) the section this step makes.
    Dims(Option<ViewRef>),
}

/// What a call comes to, every value fixed; the ids of what it makes are known when it runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetsStep {
    ops: Vec<Op>,
}

fn invalid(e: String) -> Error {
    Error::Invalid(e)
}

impl SheetsStep {
    pub fn run(&self, m: &mut Model) -> Result<Made, Error> {
        let mut made: Made = vec![];
        let mut sheets: Vec<i64> = vec![];
        let mut section = None;
        let at = |sheets: &[i64], a: &At| match a {
            At::Id(id) => Ok(*id),
            At::New(i) => sheets.get(*i).copied().ok_or_else(|| invalid("the step names a sheet it does not make".into())),
        };
        let new_view = |s: Option<i64>| s.ok_or_else(|| invalid("the step names a section it does not make".into()));
        for op in &self.ops {
            match op {
                Op::Section(s) => {
                    let id = m.add_view_def(s)?;
                    section = Some(id);
                    made.push(("view_def", id));
                }
                Op::NewSheet(s) => {
                    let id = m.add_sheet(s)?;
                    sheets.push(id);
                    made.push(("sheet", id));
                }
                Op::Sheet(id, s) => m.update_sheet(*id, s)?,
                Op::DropSheet(id) => m.delete_sheet(*id)?,
                Op::Drop { views, tables } => m.delete_sheet_items(views, tables)?,
                Op::View { id, at: a, def, section: own } => {
                    let mut v = ViewportDef { sheet: at(&sheets, a)?, ..def.clone() };
                    if *own {
                        v.view = ViewRef::View(new_view(section)?);
                    }
                    match id {
                        Some(id) => m.update_viewport(*id, &v)?,
                        None => made.push(("viewport", m.add_viewport(&v)?)),
                    }
                }
                Op::Table { id: Some(id), pos, .. } => m.move_schedule_place(*id, *pos)?,
                Op::Table { id: None, at: a, key, pos, defs } => {
                    if let Some(t) = defs {
                        m.set_schedule_defs(t)?;
                    }
                    let p = SchedulePlace { sheet: at(&sheets, a)?, schedule: key.clone(), pos: *pos };
                    made.push(("schedule_place", m.add_schedule_place(&p)?));
                }
                Op::Order(list) => {
                    let ids = list.iter().map(|a| at(&sheets, a)).collect::<Result<Vec<_>, _>>()?;
                    m.reorder_sheets(&ids)?;
                }
                Op::Renumber(ids, first) => m.renumber_sheets(ids, first)?,
                Op::Show { view, category, visible } => {
                    m.set_view_category_visible(*view, category, *visible)?;
                }
                // a 3D view is a picture of the model: no dimension chains of its own
                Op::Dims(Some(ViewRef::View3d(_))) => {}
                Op::Dims(Some(ViewRef::Plan { level, .. })) => {
                    made.extend(m.auto_dimension(*level)?.into_iter().map(|id| ("dim", id)));
                }
                Op::Dims(v) => {
                    let id = match v {
                        Some(ViewRef::View(id)) => *id,
                        _ => new_view(section)?,
                    };
                    made.extend(dims_of(m, id, &[true, false]).map_err(invalid)?.step.run(m)?);
                }
            }
        }
        Ok(made)
    }
}

/// A view on a sheet as the call leaves it.
struct Item {
    id: Option<i64>,
    was: Option<ViewportDef>,
    def: ViewportDef,
    /// The drawing of the section the call makes; it is in no model yet.
    draw: Option<PlanView>,
    more: f64,
}

struct Placed {
    id: Option<i64>,
    key: String,
    pos: (f64, f64),
    moved: bool,
    defs: Option<String>,
}

/// A sheet as the call leaves it.
struct Work {
    at: At,
    was: Option<SheetDef>,
    def: SheetDef,
    items: Vec<Item>,
    tables: Vec<Placed>,
    /// Packed again as a whole.
    pack: bool,
    touched: bool,
}

/// What `views` names.
#[derive(Clone, Debug, PartialEq)]
enum Want {
    /// `group`: named as one of many, so one that is on no sheet is passed over where only
    /// placed views count.
    View { view: ViewRef, title: String, group: bool },
    Table(String),
}

fn text_list(a: &J, k: &str) -> Result<Vec<String>, String> {
    match &a[k] {
        J::Null => Ok(vec![]),
        J::String(s) => Ok(vec![s.trim().to_string()]),
        J::Array(v) => v
            .iter()
            .map(|x| x.as_str().map(|s| s.trim().to_string()).ok_or_else(|| bad(k, "needs a list of names")))
            .collect(),
        _ => Err(bad(k, "needs a list of names")),
    }
}

fn plan(level: i64) -> ViewRef {
    ViewRef::Plan { level, cut: ddc_model::DEFAULT_CUT }
}

fn refuse(code: ErrorCode, why: impl std::fmt::Display) -> String {
    coded(code, why)
}

/// The views and tables `names` stand for, each once.
fn wants(c: &Core, names: &[String]) -> Result<Vec<Want>, String> {
    let m = &c.ed.model;
    let e = |e: ddc_model::Error| e.to_string();
    let lv = m.level_list().map_err(e)?;
    let defs = m.view_defs().map_err(e)?;
    let built = io::tag_levels(m).map_err(|e| e.0)?;
    let title = crate::editor::sec::display_name;
    let of_kind = |k: ViewKind| {
        defs.iter()
            .filter(move |(_, s)| s.kind == k)
            .map(|(id, s)| Want::View { view: ViewRef::View(*id), title: title(s), group: true })
            .collect::<Vec<_>>()
    };
    let plans = || {
        let on = |l: &&(i64, String, f64)| {
            built.contains(&l.0) || m.placements(plan(l.0)).is_ok_and(|p| !p.is_empty())
        };
        lv.iter().filter(on).map(|l| Want::View { view: plan(l.0), title: l.1.clone(), group: true }).collect::<Vec<_>>()
    };
    let mut out: Vec<Want> = vec![];
    for name in names {
        let low = name.to_lowercase();
        let found = match low.as_str() {
            "plans" => plans(),
            "sections" => of_kind(ViewKind::Section),
            "elevations" => of_kind(ViewKind::Elevation),
            "all" => {
                let mut v = plans();
                v.extend(of_kind(ViewKind::Section));
                v.extend(of_kind(ViewKind::Elevation));
                v
            }
            _ => vec![one_want(c, name, &lv, &defs, &title)?],
        };
        for w in found {
            let same = |x: &Want| match (x, &w) {
                (Want::View { view: a, .. }, Want::View { view: b, .. }) => a == b,
                (Want::Table(a), Want::Table(b)) => a == b,
                _ => false,
            };
            if !out.iter().any(same) {
                out.push(w);
            }
        }
    }
    Ok(out)
}

fn one_want(
    c: &Core,
    name: &str,
    lv: &[(i64, String, f64)],
    defs: &[(i64, SectionSpec)],
    title: &dyn Fn(&SectionSpec) -> String,
) -> Result<Want, String> {
    let same = ddc_ai::names::same;
    let id_of = |prefixes: &[&str]| {
        let (p, n) = name.split_once(':')?;
        prefixes.contains(&p.trim()).then(|| n.trim().parse::<i64>().ok())?
    };
    let level = match id_of(&["level"]) {
        Some(id) => lv.iter().find(|l| l.0 == id),
        None => lv.iter().find(|l| same(&l.1, name)),
    };
    if let Some(l) = level {
        return Ok(Want::View { view: plan(l.0), title: l.1.clone(), group: false });
    }
    let view = match id_of(&["view", "section", "view_def"]) {
        Some(id) => defs.iter().find(|d| d.0 == id),
        None => defs.iter().find(|d| same(&d.1.name, name) || same(&title(&d.1), name)),
    };
    if let Some((id, s)) = view {
        return Ok(Want::View { view: ViewRef::View(*id), title: title(s), group: false });
    }
    let v3 = c.ed.model.view3ds().map_err(|e| e.to_string())?;
    let view3d = match id_of(&["view3d", "3d"]) {
        Some(id) => v3.iter().find(|d| d.0 == id),
        None => v3.iter().find(|d| same(&d.1.name, name)),
    };
    if let Some((id, s)) = view3d {
        return Ok(Want::View { view: ViewRef::View3d(*id), title: s.name.clone(), group: false });
    }
    let tables = crate::sheet_view::table_items(&c.ed);
    if let Some((key, _)) = tables.iter().find(|(k, label)| same(k, name) || same(crate::schedule::bare_key(k), name) || same(label, name)) {
        return Ok(Want::Table(key.clone()));
    }
    let views: Vec<String> = lv
        .iter()
        .map(|l| format!("level:{} {}", l.0, fmt::text(&l.1)))
        .chain(defs.iter().map(|d| format!("view:{} {}", d.0, fmt::text(&d.1.name))))
        .chain(v3.iter().map(|d| format!("view3d:{} {}", d.0, fmt::text(&d.1.name))))
        .take(24)
        .collect();
    let keys: Vec<&str> = tables.iter().map(|t| t.0.as_str()).take(24).collect();
    let why = format!(
        "no view or table {}; groups: plans, sections, elevations, all; views: {}; tables: {}",
        fmt::text(name),
        views.join(", "),
        keys.join(", ")
    );
    Err(refuse(ErrorCode::NotFound, why))
}

/// The plan box of an element, metres, and its level where it has one.
fn element_box(c: &Core, r: &str, k: &str) -> Result<([f64; 4], Option<i64>, String), String> {
    let m = &c.ed.model;
    let missing = || refuse(ErrorCode::NotFound, format!("args.{k}: no element {}", fmt::text(r)));
    let (cat, id) = super::qspatial::parse_ref(r).map_err(|e| bad(k, &e))?;
    if cat == "room" {
        let q = m.room_quantities(id).map_err(|e| e.to_string())?.ok_or_else(missing)?;
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for p in q.rings.iter().flatten() {
            b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
        }
        if b[0] > b[2] {
            return Err(refuse(ErrorCode::NoEffect, format!("args.{k}: {r} has no outline")));
        }
        let (level, number, name): (i64, String, String) = m
            .sql()
            .query_row("SELECT level, number, name FROM room WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|_| missing())?;
        return Ok((b, Some(level), format!("{number} {name}").trim().to_string()));
    }
    let b = super::read_geom::bbox(m, cat, id).ok_or_else(missing)?;
    let at = |end: &str, i: usize| b[end][i].as_f64().unwrap_or(0.0);
    let table = super::sets::table_of(cat);
    // the table name is one of the model's own, never what the caller typed
    let level = match table {
        "" | "opening" => None,
        t => m.sql().query_row(&format!("SELECT level FROM {t} WHERE id=?1"), [id], |r| r.get(0)).ok(),
    };
    Ok(([at("min", 0), at("min", 1), at("max", 0), at("max", 1)], level, String::new()))
}

/// A section through an element: along a stair's flight, across a wall, else along the longer
/// side of the element; from one side of the building to the other.
fn section_of(c: &Core, r: &str, name: &str) -> Result<SectionSpec, String> {
    let m = &c.ed.model;
    let (b, ..) = element_box(c, r, "section_through")?;
    let (cat, id) = super::qspatial::parse_ref(r).map_err(|e| bad("section_through", &e))?;
    let mid = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let (at, dir) = match cat {
        "stair" => {
            let s = m.stair(id).map_err(|e| e.to_string())?;
            (s.origin, (s.angle.cos(), s.angle.sin()))
        }
        "wall" => {
            let w = c.ed.walls.iter().find(|w| w.id == id).map(|w| (w.b.x - w.a.x, w.b.y - w.a.y));
            (mid, w.map_or((1.0, 0.0), |d| (-d.1, d.0)))
        }
        _ if b[2] - b[0] >= b[3] - b[1] => (mid, (1.0, 0.0)),
        _ => (mid, (0.0, 1.0)),
    };
    let all = m.building_bbox().map_err(|e| e.to_string())?.unwrap_or(b);
    let all = [all[0].min(b[0]), all[1].min(b[1]), all[2].max(b[2]), all[3].max(b[3])];
    Ok(io::section_through(name, at, dir, all))
}

/// The sheets as they are, with everything on them.
fn load(m: &Model) -> Result<Vec<Work>, String> {
    let e = |e: ddc_model::Error| e.to_string();
    let mut out = vec![];
    for (id, def) in m.sheets().map_err(e)? {
        let items = m
            .viewports(id)
            .map_err(e)?
            .into_iter()
            .map(|(vp, v)| Item { id: Some(vp), was: Some(v.clone()), def: v, draw: None, more: 0.0 })
            .collect();
        let tables = m
            .schedule_places(id)
            .map_err(e)?
            .into_iter()
            .map(|(pid, p)| Placed { id: Some(pid), key: p.schedule, pos: p.pos, moved: false, defs: None })
            .collect();
        out.push(Work { at: At::Id(id), was: Some(def.clone()), def, items, tables, pack: false, touched: false });
    }
    Ok(out)
}

fn find_sheet(all: &[Work], want: &str) -> Option<usize> {
    let same = |s: &str| ddc_ai::names::same(s, want);
    let id = want.strip_prefix("sheet:").and_then(|s| s.trim().parse::<i64>().ok());
    all.iter()
        .position(|w| same(&w.def.number))
        .or_else(|| all.iter().position(|w| id.is_some_and(|id| w.at == At::Id(id))))
        .or_else(|| all.iter().position(|w| same(&w.def.name)))
}

/// Where sheet `at` stands now: sheets are named by `At` through a call, as places shift when
/// one is deleted or inserted.
fn place_of(all: &[Work], at: Option<At>) -> Option<usize> {
    all.iter().position(|w| Some(w.at) == at)
}

fn free_number(all: &[Work], from: &str) -> String {
    let mut n = from.to_string();
    while all.iter().any(|w| w.def.number == n) {
        n = increment_number(&n);
    }
    n
}

/// A new sheet like the project's others: paper, profile and title block fields of the first
/// one, without what makes that one a sheet of a drawing set.
fn new_sheet(all: &[Work], number: &str, name: &str, made: usize) -> Work {
    let mut def = all.first().map_or_else(|| SheetDef::new(number, name), |w| w.def.clone());
    def.number = number.to_string();
    def.name = name.to_string();
    for k in [DSET_FIELD, ddc_model::DSET_LEVELS, "title"] {
        def.fields.remove(k);
    }
    Work { at: At::New(made), was: None, def, items: vec![], tables: vec![], pack: true, touched: true }
}

/// The larger papers of the same family, smallest first.
fn larger(paper: &str) -> Vec<&'static str> {
    let kind = |p: &str| u8::from(p.starts_with("ANSI")) + 2 * u8::from(p.starts_with("ARCH"));
    let mut family: Vec<&'static str> = PAPERS.iter().copied().filter(|p| kind(p) == kind(paper)).collect();
    if kind(paper) == 0 {
        family.reverse();
    }
    let at = family.iter().position(|p| *p == paper).map_or(0, |i| i + 1);
    family.split_off(at)
}

fn scale_text(s: f64) -> String {
    format!("1:{}", fmt::num(s))
}

/// The feet of everything on `w`; with `grow` the paper is raised until every view fits, else a
/// view too large for it is refused with the paper and the scale that would do.
fn feet(m: &Model, w: &mut Work, grow: bool, ctx: &io::Ctx) -> Result<Vec<Foot>, String> {
    let one = |w: &Work, i: &Item, scale: f64| {
        let v = ViewportDef { scale, ..i.def.clone() };
        io::view_foot(m, &w.def, &v, i.draw.as_ref(), i.more, ctx).map_err(|e| e.0)
    };
    let mut out = vec![];
    for i in &w.items {
        out.push(one(w, i, i.def.scale)?);
    }
    let area = io::area_of(m, &w.def).map_err(|e| e.0)?;
    let Some(k) = out.iter().position(|f| !io::fits(&area, f)) else { return Ok(out) };
    let fitting = larger(&w.def.paper).into_iter().find(|p| {
        let d = SheetDef { paper: p.to_string(), ..w.def.clone() };
        io::area_of(m, &d).is_ok_and(|a| out.iter().all(|f| io::fits(&a, f)))
    });
    if let (true, Some(p)) = (grow, fitting) {
        w.def.paper = p.to_string();
        w.pack = true;
        return Ok(out);
    }
    let (i, f) = (&w.items[k], &out[k]);
    let coarser = FIT_SCALES.iter().filter(|s| **s > i.def.scale).find(|s| one(w, i, **s).is_ok_and(|f| io::fits(&area, &f)));
    let (key, name) = label_of(m, &i.def);
    let mut why = format!(
        "{key} {} at {} takes {:.0} x {:.0} mm with its title and marks, too large for sheet {} ({}{})",
        fmt::text(&name),
        scale_text(i.def.scale),
        f.l + f.r,
        f.b + f.t,
        fmt::text(&w.def.number),
        w.def.paper,
        match w.at {
            At::New(_) => ", the sheet this call would make",
            At::Id(_) => "; build_state what: sheets lists the sheets",
        }
    );
    if let Some(p) = fitting {
        why.push_str(&format!("; paper: \"{p}\" holds it, paper: \"fit\" takes the smallest that does"));
    }
    if let Some(s) = coarser {
        why.push_str(&format!("; {} fits this paper", scale_text(*s)));
    }
    Err(refuse(ErrorCode::InvalidArgs, why))
}

/// New views and tables put where there is room, what stands there staying where it is. `false`:
/// there is no such place for one of them.
fn squeeze(c: &Core, w: &mut Work, feet: &[Foot], ctx: &io::Ctx) -> Result<bool, String> {
    let m = &c.ed.model;
    let area = io::area_of(m, &w.def).map_err(|e| e.0)?;
    let around = |f: &Foot, at: (f64, f64)| [at.0 - f.l, at.1 - f.b, at.0 + f.r, at.1 + f.t];
    let mut taken: Vec<[f64; 4]> =
        w.items.iter().zip(feet).filter(|(i, _)| stays(w, i)).map(|(i, f)| around(f, i.def.center)).collect();
    for t in w.tables.iter().filter(|t| t.id.is_some()) {
        let Some(tb) = io::table_on(m, &w.def, &t.key, ctx) else { continue };
        let (tw, th) = io::table_size(&tb, &area);
        taken.push([t.pos.0, t.pos.1 - th, t.pos.0 + tw, t.pos.1]);
    }
    let mut centres = vec![];
    for (k, (i, f)) in w.items.iter().zip(feet).enumerate() {
        if stays(w, i) {
            continue;
        }
        let Some(p) = io::free_spot(&area, &taken, f.l + f.r, f.b + f.t) else { return Ok(false) };
        let at = (p.0 + f.l, p.1 - f.t);
        taken.push(around(f, at));
        centres.push((k, at));
    }
    let mut spots = vec![];
    for (k, t) in w.tables.iter().enumerate().filter(|(_, t)| t.id.is_none()) {
        let Some(tb) = io::table_on(m, &w.def, &t.key, ctx) else { continue };
        let (tw, th) = io::table_size(&tb, &area);
        let Some(p) = io::free_spot(&area, &taken, tw, th) else { return Ok(false) };
        taken.push([p.0, p.1 - th, p.0 + tw, p.1]);
        spots.push((k, p));
    }
    for (k, at) in centres {
        w.items[k].def.center = at;
    }
    for (k, p) in spots {
        w.tables[k].pos = p;
    }
    Ok(true)
}

/// Packs sheet `k` again; what does not fit goes on to new sheets right after it.
fn pack(c: &Core, all: &mut Vec<Work>, k: usize, feet: &[Foot], made: &mut usize, ctx: &io::Ctx) -> Result<(), String> {
    let m = &c.ed.model;
    let w = &mut all[k];
    // a part of a table split over sheets keeps its place: its other parts stand elsewhere
    let (split, whole): (Vec<Placed>, Vec<Placed>) = std::mem::take(&mut w.tables).into_iter().partition(|t| t.key.contains('@'));
    let mut tables = vec![];
    for t in &whole {
        if let Some(tb) = io::table_on(m, &w.def, &t.key, ctx) {
            tables.push((t.key.clone(), tb));
        }
    }
    let zeros: Vec<io::Zero> =
        w.items.iter().map(|i| io::view_zero(m, &w.def, &i.def, i.draw.as_ref())).collect::<Result<_, _>>().map_err(|e| e.0)?;
    let pages = io::arrange_level(m, &w.def, feet, &zeros, &tables, ctx.text).map_err(|e| e.0)?;
    let mut items: Vec<Option<Item>> = std::mem::take(&mut w.items).into_iter().map(Some).collect();
    let mut whole: Vec<Option<Placed>> = whole.into_iter().map(Some).collect();
    w.tables = split;
    let base = w.def.clone();
    let mut sheet = k;
    for (n, page) in pages.into_iter().enumerate() {
        if n > 0 {
            let number = free_number(all, &increment_number(&all[sheet].def.number));
            let mut next = new_sheet(all, &number, &base.name, *made);
            next.def = SheetDef { number, ..base.clone() };
            // not a sheet of the drawing set's own: a re-run of the set would look for its plan
            next.def.fields.remove(DSET_FIELD);
            *made += 1;
            sheet += 1;
            all.insert(sheet, next);
        }
        let w = &mut all[sheet];
        w.touched = true;
        for (i, at) in page.views {
            if let Some(mut it) = items.get_mut(i).and_then(Option::take) {
                it.def.center = at;
                w.items.push(it);
            }
        }
        for (key, pos) in page.tables {
            // a part of a table cut over sheets stands for the whole one, and is a row of its own
            let of = key.split('@').next().unwrap_or_default().to_string();
            let old = whole.iter_mut().find(|t| t.as_ref().is_some_and(|t| t.key == of)).and_then(Option::take);
            let same_row = n == 0 && of == key;
            let id = old.as_ref().and_then(|t| t.id).filter(|_| same_row);
            let moved = old.as_ref().is_none_or(|t| t.pos != pos);
            w.tables.push(Placed { id, key, pos, moved, defs: old.and_then(|t| t.defs) });
        }
    }
    Ok(())
}

fn ops_of(before: &[Work], now: &[Work], gone: &[i64]) -> Vec<Op> {
    let mut ops = vec![];
    let mut news: Vec<&Work> = now.iter().filter(|w| matches!(w.at, At::New(_))).collect();
    news.sort_by_key(|w| match w.at {
        At::New(i) => i,
        At::Id(_) => 0,
    });
    ops.extend(news.iter().map(|w| Op::NewSheet(w.def.clone())));
    for w in now {
        if let (At::Id(id), Some(was)) = (w.at, &w.was) {
            if *was != w.def {
                ops.push(Op::Sheet(id, w.def.clone()));
            }
        }
    }
    let kept = |f: &dyn Fn(&Work) -> Vec<i64>, list: &[Work]| list.iter().flat_map(f).collect::<Vec<i64>>();
    let views = |w: &Work| -> Vec<i64> { w.items.iter().filter_map(|i| i.id).collect() };
    let tables = |w: &Work| -> Vec<i64> { w.tables.iter().filter_map(|t| t.id).collect() };
    // a sheet deleted as a whole takes its own views and tables with it
    let alive: Vec<i64> = now.iter().filter_map(|w| if let At::Id(i) = w.at { Some(i) } else { None }).collect();
    let on_gone = |w: &&Work| matches!(w.at, At::Id(i) if gone.contains(&i) && !alive.contains(&i));
    let lost = |f: &dyn Fn(&Work) -> Vec<i64>| {
        let now = kept(f, now);
        before.iter().filter(|w| !on_gone(w)).flat_map(f).filter(|id| !now.contains(id)).collect::<Vec<_>>()
    };
    let (v, t) = (lost(&views), lost(&tables));
    if !v.is_empty() || !t.is_empty() {
        ops.push(Op::Drop { views: v, tables: t });
    }
    for w in now {
        for i in &w.items {
            let here = i.was.as_ref().is_some_and(|o| At::Id(o.sheet) == w.at);
            let same = here && i.was.as_ref().is_some_and(|o| ViewportDef { sheet: o.sheet, ..i.def.clone() } == *o);
            if !same {
                ops.push(Op::View { id: i.id, at: w.at, def: i.def.clone(), section: i.draw.is_some() });
            }
        }
        for t in w.tables.iter().filter(|t| t.id.is_none() || t.moved) {
            ops.push(Op::Table { id: t.id, at: w.at, key: t.key.clone(), pos: t.pos, defs: t.defs.clone() });
        }
    }
    ops.extend(gone.iter().map(|id| Op::DropSheet(*id)));
    // new sheets are added at the end of the list: an order is needed when one stands elsewhere
    let last_old = now.iter().rposition(|w| matches!(w.at, At::Id(_)));
    let first_new = now.iter().position(|w| matches!(w.at, At::New(_)));
    if matches!((first_new, last_old), (Some(n), Some(o)) if n < o) {
        ops.push(Op::Order(now.iter().map(|w| w.at).collect()));
    }
    ops
}

struct Fields {
    paper: Option<String>,
    fit: bool,
    standard: Option<String>,
    fields: Vec<(String, String)>,
}

impl Fields {
    fn read(a: &J, all: &[Work]) -> Result<Fields, String> {
        let word = |k: &str| a[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let mut paper = word("paper");
        let fit = paper.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("fit"));
        if fit {
            paper = None;
        }
        if let Some(p) = &mut paper {
            let known = PAPERS.iter().find(|k| k.eq_ignore_ascii_case(p));
            *p = known.ok_or_else(|| bad("paper", &format!("needs fit or one of {}", PAPERS.join(", "))))?.to_string();
        }
        let standard = word("standard");
        if standard.as_deref().is_some_and(|s| !ddc_model::STANDARDS.contains(&s)) {
            return Err(bad("standard", &format!("needs one of {}", ddc_model::STANDARDS.join(", "))));
        }
        let mut known: Vec<String> = io::known_fields().into_iter().map(String::from).collect();
        known.extend(all.iter().flat_map(|w| w.def.fields.keys().cloned()));
        let mut fields = vec![];
        for f in a["fields"].as_array().into_iter().flatten() {
            let name = f["name"].as_str().unwrap_or_default().trim().to_lowercase().replace(' ', "_");
            if !known.contains(&name) || name.starts_with(DSET_FIELD) {
                let mut list: Vec<&str> = io::known_fields();
                list.sort_unstable();
                return Err(bad("fields", &format!("no title block field {}; fields: {}", fmt::text(&name), list.join(", "))));
            }
            fields.push((name, f["value"].as_str().unwrap_or_default().trim().to_string()));
        }
        Ok(Fields { paper, fit, standard, fields })
    }

    fn is_empty(&self) -> bool {
        self.paper.is_none() && !self.fit && self.standard.is_none() && self.fields.is_empty()
    }

    fn apply(&self, w: &mut Work) {
        let before = w.def.clone();
        if let Some(p) = &self.paper {
            w.def.paper = p.clone();
        }
        if let Some(s) = &self.standard {
            w.def.standard = s.clone();
        }
        for (k, v) in &self.fields {
            match v.is_empty() {
                true => drop(w.def.fields.remove(k)),
                false => drop(w.def.fields.insert(k.clone(), v.clone())),
            }
        }
        w.touched |= w.def != before;
        // other paper or another title block leaves other room
        w.pack |= w.def.paper != before.paper || w.def.standard != before.standard;
    }
}

fn categories(a: &J, k: &str) -> Result<Vec<&'static str>, String> {
    let keys: Vec<&'static str> = GFX_CATEGORIES.iter().map(|c| c.0).collect();
    text_list(a, k)?
        .iter()
        .map(|s| {
            let near = [("furniture", "comp"), ("fixture", "comp"), ("floor", "slab"), ("column", "col"), ("plumbing", "comp")];
            let low = s.to_lowercase();
            keys.iter()
                .copied()
                .find(|k| *k == low)
                .or_else(|| near.iter().find(|n| n.0 == low.trim_end_matches('s')).map(|n| n.1))
                .ok_or_else(|| refuse(ErrorCode::NotFound, format!("args.{k}: no category {}; categories: {}", fmt::text(s), keys.join(", "))))
        })
        .collect()
}

/// Everything a call asks for, carried out on the picture of the sheets.
struct Draft {
    ops: Vec<Op>,
    /// Number of the sheet to look at first.
    look: Option<String>,
    empty: Vec<String>,
    /// A new view was cut to the building, leaving the site around it off.
    framed: bool,
}

fn draft(c: &Core, a: &J, ctx: &io::Ctx) -> Result<Draft, String> {
    let m = &c.ed.model;
    let word = |k: &str| a[k].as_str().map(str::trim).filter(|s| !s.is_empty());
    let names = text_list(a, "views")?;
    let mut want = wants(c, &names)?;
    let mut all = load(m)?;
    let before = load(m)?;
    let remove = flag(a, "remove", false)?;
    let arrange = flag(a, "arrange", false)?;
    let dimension = flag(a, "dimension", false)?;
    let scale = match &a["scale"] {
        J::Null => None,
        v => Some(finite(v).filter(|s| (1.0..=5000.0).contains(s)).ok_or_else(|| bad("scale", "needs a scale denominator such as 50"))?),
    };
    let fields = Fields::read(a, &all)?;
    let target = word("sheet");
    let mut gone = vec![];
    let mut made = 0usize;
    let mut pre = vec![];
    let mut post = vec![];
    let mut framed = false;

    // an enlarged part of a plan: the crop names the level when no view does
    let mut crop = None;
    if let Some(r) = word("crop") {
        if remove {
            return Err(bad("crop", "does not go with remove"));
        }
        let (b, level, name) = element_box(c, r, "crop")?;
        let g = CROP_MARGIN;
        if want.is_empty() {
            let level = level.ok_or_else(|| bad("crop", "name the plan in views: this element has no level of its own"))?;
            want.push(Want::View { view: plan(level), title: String::new(), group: false });
        }
        if want.len() != 1 || !matches!(want[0], Want::View { view: ViewRef::Plan { .. }, .. }) {
            return Err(bad("crop", "cuts one plan: name one level in views"));
        }
        crop = Some(([b[0] - g, b[1] - g, b[2] + g, b[3] + g], name));
    }

    let mut section = None;
    if let Some(r) = word("section_through") {
        if remove {
            return Err(bad("section_through", "does not go with remove"));
        }
        let name = match word("name").filter(|_| target.is_none()) {
            Some(n) => n.to_string(),
            None => c.ed.next_section_name(),
        };
        let spec = section_of(c, r, &name)?;
        let grids = m.grid_axes(None).map_err(|e| e.to_string())?;
        let d = m.section_view(&spec, &grids).map_err(|e| e.to_string())?;
        section = Some((spec, d));
    }

    let hide = categories(a, "hide")?;
    let show = categories(a, "show")?;
    for (list, visible) in [(&hide, false), (&show, true)] {
        for w in &want {
            let Want::View { view, .. } = w else { continue };
            let key = match view {
                ViewRef::Plan { level, .. } => ViewKey::Plan(*level),
                ViewRef::View(id) => ViewKey::Section(*id),
                // a saved 3D view keeps its category rules in its own spec
                ViewRef::View3d(_) => continue,
            };
            let now = m.view_gfx(key).map_err(|e| e.to_string())?;
            for &category in list.iter() {
                if now.effective.categories.get(category).is_none_or(|g| g.visible) != visible {
                    pre.push(Op::Show { view: key, category, visible });
                }
            }
        }
    }
    if (!hide.is_empty() || !show.is_empty()) && want.is_empty() {
        return Err(bad("views", "hide and show need the views to change, such as [\"plans\"]"));
    }

    let mut at: Option<At> = None;
    if let Some(t) = target {
        at = find_sheet(&all, t).map(|k| all[k].at);
        if at.is_none() && remove {
            let list: Vec<String> = all.iter().map(|w| fmt::text(&w.def.number)).collect();
            return Err(refuse(ErrorCode::NotFound, format!("no sheet {}; sheets: {}", fmt::text(t), list.join(", "))));
        }
    }

    if remove {
        if want.is_empty() {
            let k = place_of(&all, at).ok_or_else(|| bad("remove", "name the views to take off, or the sheet to delete"))?;
            if !fields.is_empty() || word("name").is_some() {
                return Err(bad("remove", "deletes the sheet: its name, paper, standard and fields go with it; change other sheets in a call of their own"));
            }
            if let At::Id(id) = all.remove(k).at {
                gone.push(id);
            }
            at = None;
        } else {
            let mut n = 0;
            for w in all.iter_mut() {
                if at.is_some_and(|t| t != w.at) {
                    continue;
                }
                let had = w.items.len() + w.tables.len();
                w.items.retain(|i| !want.iter().any(|x| matches!(x, Want::View { view, .. } if same_view(view, &i.def.view))));
                w.tables.retain(|t| !want.iter().any(|x| matches!(x, Want::Table(key) if crate::schedule::bare_key(key) == crate::schedule::bare_key(&t.key))));
                let left = w.items.len() + w.tables.len();
                if left != had {
                    n += had - left;
                    w.touched = true;
                    w.pack |= arrange;
                }
            }
            if n == 0 {
                return Err(refuse(ErrorCode::NoEffect, "none of these views or tables is on a sheet"));
            }
        }
    }

    // views go somewhere: the sheet named, else where they stand, else a new sheet
    let hiding = !hide.is_empty() || !show.is_empty();
    let placing = !remove && (section.is_some() || (!want.is_empty() && (target.is_some() || scale.is_some() || crop.is_some() || !(hiding || dimension || arrange))));
    if placing {
        let mut title = word("name").map(String::from);
        if at.is_none() && target.is_some() {
            let name = title.take().unwrap_or_else(|| default_name(&c.ed, &want, &section, &crop));
            let mut s = new_sheet(&all, target.unwrap_or_default(), &name, made);
            fields.apply(&mut s);
            at = Some(s.at);
            all.push(s);
            made += 1;
        } else if let (Some(k), Some(n)) = (place_of(&all, at), title.take()) {
            rename(&mut all[k], &n);
        }
        let bb = m.building_bbox().map_err(|e| e.to_string())?;
        let some_placed = all.iter().flat_map(|w| &w.items).any(|i| {
            want.iter().any(|x| matches!(x, Want::View { view, .. } if same_view(view, &i.def.view)))
        });
        let mut put: Vec<Item> = vec![];
        let mut put_tables: Vec<String> = vec![];
        for w in &want {
            match w {
                Want::Table(key) => {
                    let on = place_of(&all, at).is_some_and(|k| all[k].tables.iter().any(|t| crate::schedule::bare_key(&t.key) == crate::schedule::bare_key(key)));
                    if !on {
                        put_tables.push(key.clone());
                    }
                }
                Want::View { view, title, group } => {
                    if let Some((b, room)) = &crop {
                        let title = if room.is_empty() { title.clone() } else { room.clone() };
                        put.push(new_item(*view, &title, scale, Some(*b)));
                        continue;
                    }
                    let mut seen = false;
                    for k in 0..all.len() {
                        for i in 0..all[k].items.len() {
                            if !same_view(view, &all[k].items[i].def.view) || is_part(&all[k].items[i].def, bb) {
                                continue;
                            }
                            seen = true;
                            if let Some(s) = scale {
                                rescale(&mut all[k].items[i].def, s);
                            }
                            let changed = all[k].items[i].was.as_ref() != Some(&all[k].items[i].def);
                            all[k].pack |= changed;
                            all[k].touched |= changed;
                        }
                        if let Some(t) = place_of(&all, at).filter(|t| *t != k) {
                            let (go, stay): (Vec<Item>, Vec<Item>) =
                                std::mem::take(&mut all[k].items).into_iter().partition(|i| same_view(view, &i.def.view) && !is_part(&i.def, bb));
                            all[k].items = stay;
                            all[k].touched |= !go.is_empty();
                            all[t].items.extend(go);
                        }
                    }
                    if !seen && (!*group || target.is_some() || !some_placed) {
                        put.push(new_item(*view, title, scale, None));
                    }
                }
            }
        }
        if let Some((spec, d)) = section {
            let mut i = new_item(ViewRef::View(0), &spec.name, scale, None);
            i.draw = Some(d);
            i.more = if dimension { CHAINS_MM } else { 0.0 };
            put.push(i);
            pre.push(Op::Section(spec));
            if dimension {
                post.push(Op::Dims(None));
            }
        }
        if !put.is_empty() || !put_tables.is_empty() {
            let k = match place_of(&all, at) {
                Some(k) => k,
                None => {
                    let last = all.last().map_or_else(|| "A-101".to_string(), |w| increment_number(&w.def.number));
                    let name = word("name").map_or_else(|| put.first().map_or_else(String::new, |i| i.def.title.clone()), String::from);
                    let name = if name.is_empty() { default_name(&c.ed, &want, &None, &crop) } else { name };
                    let number = free_number(&all, &last);
                    let mut s = new_sheet(&all, &number, &name, made);
                    fields.apply(&mut s);
                    all.push(s);
                    made += 1;
                    all.len() - 1
                }
            };
            at = Some(all[k].at);
            for mut i in put {
                if i.def.scale <= 0.0 {
                    i.def.scale = auto_scale(m, &all[k], &i, ctx)?;
                }
                if let Some(cut) = on_building(m, &all[k].def, &i, i.def.scale, ctx)? {
                    i.def.crop = Some(cut);
                    framed = true;
                }
                all[k].items.push(i);
            }
            for key in put_tables {
                let (key, defs) = match crate::schedule::views::is_key(&key) {
                    true => crate::schedule::views::place_key(&c.ed, &key).ok_or_else(|| bad("views", "that schedule is gone"))?,
                    false => (key, None),
                };
                all[k].tables.push(Placed { id: None, key, pos: (0.0, 0.0), moved: true, defs });
            }
        }
        if let Some(k) = place_of(&all, at) {
            all[k].touched = true;
        }
    } else if let (Some(k), Some(n), false) = (place_of(&all, at), word("name"), remove) {
        rename(&mut all[k], n);
    } else if let (None, Some(t), false) = (at, target, remove) {
        // a sheet asked for on its own
        let name = word("name").unwrap_or(t);
        let s = new_sheet(&all, t, name, made);
        at = Some(s.at);
        all.push(s);
        made += 1;
    }

    if dimension {
        for w in &want {
            let Want::View { view, group, .. } = w else { continue };
            let placed = all.iter().any(|w| w.items.iter().any(|i| same_view(view, &i.def.view)));
            if placed || !*group {
                post.push(Op::Dims(Some(*view)));
            }
            for w in &mut all {
                for i in w.items.iter_mut().filter(|i| matches!(view, ViewRef::View(_)) && same_view(view, &i.def.view)) {
                    i.more = CHAINS_MM;
                }
            }
        }
    }

    // paper, profile and title block: the sheet named, else those of the views, else every sheet
    let holds = |w: &Work| {
        w.items.iter().any(|i| want.iter().any(|x| matches!(x, Want::View { view, .. } if same_view(view, &i.def.view))))
    };
    let held: Vec<At> = all.iter().filter(|w| !want.is_empty() && holds(w)).map(|w| w.at).collect();
    let scope = |s: At| at.map_or(held.is_empty() || held.contains(&s), |t| t == s);
    if !fields.is_empty() || (arrange && !remove) {
        for w in all.iter_mut().filter(|w| scope(w.at)) {
            fields.apply(w);
            w.pack |= arrange;
        }
    }

    let mut look = place_of(&all, at).map(|k| all[k].def.number.clone());
    let mut k = 0;
    while k < all.len() {
        let add = all[k].items.iter().any(|i| !stays(&all[k], i))
            || all[k].tables.iter().any(|t| t.id.is_none());
        if all[k].pack || add {
            let f = feet(m, &mut all[k], fields.fit, ctx)?;
            let quiet = !all[k].pack && squeeze(c, &mut all[k], &f, ctx)?;
            if !quiet {
                let n = all.len();
                pack(c, &mut all, k, &f, &mut made, ctx)?;
                k += all.len() - n;
            }
        }
        k += 1;
    }
    if look.is_none() {
        look = all.iter().find(|w| w.touched).map(|w| w.def.number.clone());
    }

    let mut ops = pre;
    ops.extend(ops_of(&before, &all, &gone));
    ops.extend(post);
    if let Some(first) = word("renumber_from") {
        let from = place_of(&all, at).unwrap_or(0);
        let ids: Vec<i64> = all.iter().skip(from).filter_map(|w| if let At::Id(i) = w.at { Some(i) } else { None }).collect();
        if ids.len() != all.len() - from {
            return Err(bad("renumber_from", "renumber in a call of its own: this one makes new sheets"));
        }
        let mut n = first.to_string();
        let mut same = true;
        for w in all.iter().skip(from) {
            same &= w.def.number == n;
            n = increment_number(&n);
        }
        if !same {
            ops.push(Op::Renumber(ids, first.to_string()));
            look = Some(first.to_string());
        }
    }
    let empty = all
        .iter()
        .filter(|w| w.touched && w.items.is_empty() && w.tables.is_empty())
        .map(|w| fmt::text(&w.def.number))
        .collect();
    if look.is_none() {
        // nothing on a sheet changed, but a view did: look at a sheet that shows it
        let shows = |w: &&Work| w.items.iter().any(|i| want.iter().any(|x| matches!(x, Want::View { view, .. } if same_view(view, &i.def.view))));
        look = all.iter().find(shows).map(|w| w.def.number.clone());
    }
    Ok(Draft { ops, look, empty, framed })
}

/// An enlarged part of a plan: cut to less than half of the building `bb`. It keeps its sheet and
/// its scale when the plans as a group move or change theirs.
fn is_part(v: &ViewportDef, bb: Option<[f64; 4]>) -> bool {
    let area = |c: [f64; 4]| (c[2] - c[0]).max(0.0) * (c[3] - c[1]).max(0.0);
    match (v.view, v.crop, bb) {
        (ViewRef::Plan { .. }, Some(c), Some(b)) => area(c) < area(b) / 2.0,
        _ => false,
    }
}

/// Item `i` stands on `w` as it did before the call.
fn stays(w: &Work, i: &Item) -> bool {
    i.was.as_ref().is_some_and(|o| *o == i.def && At::Id(o.sheet) == w.at)
}

fn rename(w: &mut Work, name: &str) {
    if w.def.name != name {
        w.def.name = name.to_string();
        // the title cell follows the sheet's name unless somebody wrote another
        if w.was.as_ref().is_some_and(|s| s.fields.get("title") == Some(&s.name)) {
            w.def.fields.insert("title".into(), name.to_string());
        }
        w.touched = true;
    }
}

fn same_view(a: &ViewRef, b: &ViewRef) -> bool {
    match (a, b) {
        (ViewRef::Plan { level: a, .. }, ViewRef::Plan { level: b, .. }) => a == b,
        (ViewRef::View(a), ViewRef::View(b)) | (ViewRef::View3d(a), ViewRef::View3d(b)) => a == b,
        _ => false,
    }
}

/// A crop made for one scale keeps the paper its marks need at a coarser one.
fn rescale(v: &mut ViewportDef, to: f64) {
    let more = (to - v.scale).max(0.0) * 0.03;
    if let Some(c) = &mut v.crop {
        *c = [c[0] - more, c[1] - more, c[2] + more, c[3] + more];
    }
    v.scale = to;
}

fn new_item(view: ViewRef, title: &str, scale: Option<f64>, crop: Option<[f64; 4]>) -> Item {
    let def = ViewportDef {
        sheet: 0,
        view,
        scale: scale.unwrap_or(0.0),
        center: (0.0, 0.0),
        crop,
        title: title.to_string(),
    };
    Item { id: None, was: None, def, draw: None, more: 0.0 }
}

fn default_name(ed: &crate::editor::Editor, want: &[Want], section: &Option<(SectionSpec, PlanView)>, crop: &Option<([f64; 4], String)>) -> String {
    let word = |k: &str| crate::tr(k, &[]);
    if let Some((_, room)) = crop.as_ref().filter(|c| !c.1.is_empty()) {
        return room.clone();
    }
    if let Some((s, _)) = section {
        return s.name.clone();
    }
    match want {
        [Want::View { title, .. }] => title.clone(),
        [Want::Table(key)] => crate::sheet_view::item_title(ed, key, false),
        [Want::View { view: ViewRef::Plan { .. }, .. }, ..] => word("shv.plan"),
        [Want::View { title, .. }, ..] => title.clone(),
        _ => word("shv.schedule"),
    }
}

/// The crop of a new view at `scale` where the site around the building would stretch it.
fn on_building(m: &Model, sheet: &SheetDef, i: &Item, scale: f64, ctx: &io::Ctx) -> Result<Option<[f64; 4]>, String> {
    if i.draw.is_some() {
        return Ok(None);
    }
    io::building_crop(m, sheet, &ViewportDef { scale, ..i.def.clone() }, ctx).map_err(|e| e.0)
}

/// The finest usual scale at which a new view fits beside nothing else: the sheet's most common
/// scale when that fits, so a set keeps its scales.
fn auto_scale(m: &Model, w: &Work, i: &Item, ctx: &io::Ctx) -> Result<f64, String> {
    let area = io::area_of(m, &w.def).map_err(|e| e.0)?;
    let ok = |s: f64| {
        let crop = on_building(m, &w.def, i, s, ctx).ok().flatten().or(i.def.crop);
        let v = ViewportDef { scale: s, crop, ..i.def.clone() };
        io::view_foot(m, &w.def, &v, i.draw.as_ref(), i.more, ctx).is_ok_and(|f| io::fits(&area, &f))
    };
    let kin = w.items.iter().map(|x| x.def.scale).find(|s| *s >= 20.0);
    if let Some(s) = kin.filter(|s| i.def.crop.is_none() && ok(*s)) {
        return Ok(s);
    }
    let from = if i.def.crop.is_some() { 20.0 } else { 50.0 };
    Ok(FIT_SCALES.iter().copied().filter(|s| *s >= from).find(|s| ok(*s)).unwrap_or(500.0))
}

/// The sheets `numbers` as the answer names them: number, name, paper and what is on them.
fn report(m: &Model, look: Option<&str>, created: &[String]) -> Result<J, String> {
    let sheets = m.sheets().map_err(|e| e.to_string())?;
    let mut out = vec![];
    for (id, s) in &sheets {
        if look != Some(s.number.as_str()) && !created.contains(&format!("sheet:{id}")) {
            continue;
        }
        let views: Vec<String> = m
            .viewports(*id)
            .map_err(|e| e.to_string())?
            .iter()
            .map(|(_, v)| {
                let (key, name) = label_of(m, v);
                format!("{key} {} {}", fmt::text(&name), scale_text(v.scale))
            })
            .collect();
        let tables: Vec<String> =
            m.schedule_places(*id).map_err(|e| e.to_string())?.into_iter().map(|p| p.1.schedule).collect();
        let mut o = json!({"sheet": format!("{} {}", fmt::text(&s.number), fmt::text(&s.name)), "paper": s.paper, "views": views});
        if !tables.is_empty() {
            o["tables"] = json!(tables);
        }
        out.push(o);
        if out.len() == LISTED {
            break;
        }
    }
    Ok(J::Array(out))
}

pub fn edit_sheets(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let d = crate::sheet_view::with_doc_ctx(&c.ed, |ctx| draft(c, a, ctx))?;
    if d.ops.is_empty() {
        return Err(refuse(ErrorCode::NoEffect, "the sheets are like that already, or nothing was asked: name views, sheet, scale, fields or arrange"));
    }
    let mut done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Sheets(Box::new(SheetsStep { ops: d.ops }))))?;
    let m = &c.ed.model;
    let reply: J = serde_json::from_str(&done.reply.text).unwrap_or_default();
    let created: Vec<String> =
        reply["created"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    let look = d.look.as_deref();
    let list = report(m, look, &created)?;
    let id = look.and_then(|n| m.sheets().ok()?.into_iter().find(|s| s.1.number == n).map(|s| s.0));
    with_json(&mut done, "sheets", &list);
    if d.framed {
        with_json(&mut done, "framed", &json!("cut to the building; the site around it is left off (1:200 or coarser shows it)"));
    }
    if !d.empty.is_empty() {
        with_json(&mut done, "empty_sheets", &json!(d.empty));
    }
    if let Some(n) = look {
        with_json(&mut done, "next", &json!(format!("look at the picture of {}; render_sheet shows the other sheets", fmt::text(n))));
    }
    c.show_sheet = id;
    Ok(done)
}

/// The sheet as it prints, for the answer of a tool that changed it. `None` without a renderer:
/// the answer then only lacks its picture.
pub(super) fn picture(c: &Core, sheet: i64) -> Option<(ImageData, String)> {
    let s = c.ed.model.sheet(sheet).ok()?;
    let req = super::render_req::SheetReq { sheet, max_px: PICTURE_PX };
    let img = super::render_off::sheet(&c.ed, c.view.units, &req).ok()?;
    Some((img, format!("sheet {}", fmt::text(&s.number))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(id: i64, number: &str) -> Work {
        let def = SheetDef::new(number, "Plans");
        Work { at: At::Id(id), was: Some(def.clone()), def, items: vec![], tables: vec![], pack: false, touched: false }
    }

    #[test]
    fn larger_papers_stay_in_their_family() {
        assert_eq!(larger("A3"), ["A2", "A1", "A0"]);
        assert!(larger("A0").is_empty());
        assert_eq!(larger("ANSI D"), ["ANSI E"]);
        assert_eq!(larger("ARCH C"), ["ARCH D", "ARCH E"]);
        assert_eq!(larger("ARCH A")[0], "ARCH B");
    }

    #[test]
    fn a_new_sheet_takes_the_next_free_number_and_leaves_the_set_marks_behind() {
        let mut all = vec![work(1, "A-101"), work(2, "A-102")];
        all[0].def.fields.insert(DSET_FIELD.into(), "plans".into());
        all[0].def.fields.insert("developer".into(), "AB".into());
        let n = free_number(&all, "A-101");
        assert_eq!(n, "A-103");
        let s = new_sheet(&all, &n, "Details", 0);
        assert!(!s.def.fields.contains_key(DSET_FIELD), "a re-run of the set does not take it over");
        assert_eq!(s.def.fields["developer"], "AB");
    }

    #[test]
    fn only_what_changed_is_written() {
        let before = [work(1, "A-101"), work(2, "A-102")];
        let mut now = vec![work(1, "A-101"), work(2, "A-102")];
        assert!(ops_of(&before, &now, &[]).is_empty());
        now.insert(1, new_sheet(&before, "A-103", "Plans", 0));
        let ops = ops_of(&before, &now, &[]);
        assert!(matches!(ops.as_slice(), [Op::NewSheet(_), Op::Order(o)] if *o == [At::Id(1), At::New(0), At::Id(2)]), "{ops:?}");
    }

    #[test]
    fn a_coarser_scale_widens_the_crop_for_its_marks() {
        let mut v = new_item(plan(1), "", Some(50.0), Some([0.0, 0.0, 10.0, 10.0])).def;
        rescale(&mut v, 100.0);
        assert_eq!((v.scale, v.crop), (100.0, Some([-1.5, -1.5, 11.5, 11.5])));
        rescale(&mut v, 50.0);
        assert_eq!(v.crop, Some([-1.5, -1.5, 11.5, 11.5]), "a finer one keeps it");
    }
}
