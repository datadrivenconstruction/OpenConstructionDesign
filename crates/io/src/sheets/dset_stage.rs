// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a drawing set holds at each stage of a project. The basic set is plans, sections,
//! elevations and schedules. The permit set adds the site and roof plans, general notes,
//! building data, build-ups and schedule totals. The construction set adds ceiling plans,
//! enlarged stairs and wet rooms, junction details, door and window types, quantities, and the
//! structural and building service plans. A sheet the model has nothing for is left out and
//! named, never drawn empty.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use super::*;
use crate::sheets::dset_blocks::{self as blocks, cells, opening_types, OPENING_TYPES, TOTAL};
use crate::sheets::dset_content::{ceilings, domains, has_structure, has_terrain, show, DETAIL_SCALE};

/// Disciplines a set can have sheets of.
pub const DISCIPLINES: [&str; 3] = ["architecture", "structure", "services"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Basic,
    Permit,
    Construction,
}

impl Stage {
    pub const ALL: [Stage; 3] = [Stage::Basic, Stage::Permit, Stage::Construction];
    pub fn key(self) -> &'static str {
        match self {
            Stage::Basic => "basic",
            Stage::Permit => "permit",
            Stage::Construction => "construction",
        }
    }
    pub fn parse(s: &str) -> Option<Stage> {
        Self::ALL.into_iter().find(|x| x.key() == s)
    }
}

/// Stage and disciplines of the set the model has (the field of its cover); None: no set, or a
/// basic one.
pub fn scope_of(m: &Model) -> Result<Option<(Stage, Vec<String>)>, SheetError> {
    for (_, s) in m.sheets().map_err(me)? {
        let Some(v) = s.fields.get(DSET_SCOPE) else {
            continue;
        };
        let (stage, of) = v.split_once(';').unwrap_or((v, ""));
        if let Some(st) = Stage::parse(stage) {
            let d = of.split(',').map(str::trim).filter(|d| DISCIPLINES.contains(d)).map(String::from).collect();
            return Ok(Some((st, d)));
        }
    }
    Ok(None)
}

/// What the set on the sheets of `m` leaves out of its stage because the model has nothing for
/// it: keys of the catalog texts `dset.skip.<key>`.
pub fn left_out(m: &Model) -> Result<Vec<&'static str>, SheetError> {
    let Some((stage, of)) = scope_of(m)? else {
        return Ok(vec![]);
    };
    let keys: Vec<String> = m.drawing_set_sheets().map_err(me)?.into_iter().map(|s| s.1).collect();
    let on = |d: usize| of.iter().any(|x| x == DISCIPLINES[d]);
    let (arch, full) = (on(0) && stage != Stage::Basic, stage == Stage::Construction);
    let want = [
        ("site", "site", arch),
        ("roof", "roof", arch),
        ("ceiling:", "ceilings", arch && full),
        ("enlarged:", "enlarged", arch && full),
        ("details:", "details", arch && full),
        ("opening_types:", "openings", arch && full),
        ("structure:", "structure", on(1)),
        ("service:", "services", on(2)),
    ];
    Ok(want.iter().filter(|w| w.2 && !keys.iter().any(|k| k.starts_with(w.0))).map(|w| w.1).collect())
}

/// Scales of a site plan, of an enlarged room and stair and of a junction, finest first.
const SITE_SCALES: [f64; 5] = [100.0, 200.0, 250.0, 500.0, 1000.0];
const ROOM_SCALES: [f64; 3] = [20.0, 25.0, 50.0];
const STAIR_SCALES: [f64; 2] = [50.0, 100.0];
/// Largest side of an enlarged room on paper, mm.
const ROOM_MM: f64 = 190.0;
/// What an enlarged part shows around the room or the stair, m.
const ROOM_EDGE: f64 = 0.5;
/// Half the side of a junction, m: three stand side by side on A3.
const JOINT: f64 = 0.58;
/// Enlarged rooms of a set: one of each kind and size, this many at most.
const ROOMS_MAX: usize = 12;
/// Room kinds with fixtures and tiling to set out.
const WET: [&str; 4] = ["bath", "wc", "kitchen", "laundry"];

const NOWHERE: [f64; 4] = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];

/// What the layout of every sheet shares.
pub(super) struct Lay<'a> {
    pub reg: &'a Region,
    /// Papers a sheet may take, smallest first; the last is the set's.
    pub papers: &'a [PaperRoom],
    /// 1:50 is taken where the paper has the room.
    pub fine: bool,
    /// No scale was asked for: a view that does not fit may take a coarser one.
    pub free: bool,
    pub m: &'a Model,
    pub std: &'a str,
    pub pens: Option<&'a crate::sheets::PenSet>,
    pub ctx: &'a Ctx<'a>,
    pub site: &'a Site,
}

impl Lay<'_> {
    fn text(&self, k: &str) -> String {
        (self.ctx.text)(k)
    }

    /// The finest of `scales` at which the view fits the set's paper alone, else the coarsest.
    fn scale_of(&self, i: &Item, scales: &[f64]) -> Result<f64, SheetError> {
        let mut at = scales.last().copied().unwrap_or(100.0);
        for &s in scales {
            if may_fit(i, s, self.reg) && self.reg.fits(&self.foot(i, s)?) {
                at = s;
                break;
            }
        }
        Ok(at)
    }

    /// Item `i` as it is drawn at 1:`scale`; None: as it is.
    fn at(&self, i: &Item, scale: f64) -> Result<Option<Rc<Item>>, SheetError> {
        let Some(a) = i.again.as_ref().filter(|a| (a.scale - scale).abs() > 1e-9) else {
            return Ok(None);
        };
        if let Some(x) = a.seen.borrow().iter().find(|x| x.0 == scale) {
            return Ok(Some(x.1.clone()));
        }
        let mut n = drawn(self.m, self, a.level, &i.marks.levels, &a.content, scale, &a.raw, i.title.clone())?;
        (n.shows, n.marks) = (i.shows.clone(), i.marks.clone());
        if let Some(Crop::Own(c)) = i.crop {
            (n.draw.bbox, n.crop) = (c, Some(Crop::Own(c)));
        }
        let n = Rc::new(n);
        a.seen.borrow_mut().push((scale, n.clone()));
        Ok(Some(n))
    }

    /// Paper extent of item `i` as printed at 1:`scale`.
    pub fn foot(&self, i: &Item, scale: f64) -> Result<Foot, SheetError> {
        foot(self.at(i, scale)?.as_deref().unwrap_or(i), scale, self.std, self.pens, self.ctx)
    }

    pub fn viewport(&self, i: &Item, center: (f64, f64), scale: f64) -> Result<DsetViewport, SheetError> {
        viewport(self.at(i, scale)?.as_deref().unwrap_or(i), center, scale, self.std, self.pens, self.ctx)
    }

    /// One view alone on a sheet of its own.
    fn single(&self, i: &Item, scales: &[f64], key: String, c: Content) -> Result<ViewSheet, SheetError> {
        let at = self.scale_of(i, scales)?;
        let (pages, scales) = arrange(&[i], &[at], true, self)?;
        Ok(ViewSheet {
            key,
            name: i.title.clone(),
            viewports: on_page(&pages[0], &[i], &scales, self)?,
            content: Some(c),
            paper: self.papers[pages[0].paper].name.clone(),
            ..Default::default()
        })
    }

    /// Plans of one content: as many levels on a sheet as belong on its paper, a typical floor
    /// alone. `title` is the catalog key with the place for the levels.
    fn levels(&self, v: Vec<Floor>, key: &str, title: &str, c: &Content) -> Result<Vec<ViewSheet>, SheetError> {
        let items: Vec<&Item> = v.iter().map(|f| &f.item).collect();
        let at: Vec<f64> = items.iter().map(|i| self.scale_of(i, &SCALES)).collect::<Result<_, _>>()?;
        let apart = self.papers.len() == 1 || v.iter().any(|f| f.levels.len() > 1);
        let (pages, scales) = arrange(&items, &at, apart, self)?;
        let mut out = vec![];
        for p in &pages {
            let on: Vec<&Floor> = p.views.iter().map(|x| &v[x.0]).collect();
            let name = match on[..] {
                [f] => f.item.title.clone(),
                _ => {
                    let names: Vec<&str> = on.iter().map(|f| f.name.as_str()).collect();
                    self.text(title).replace("{level}", &levels_name(&names))
                }
            };
            out.push(ViewSheet {
                key: format!("{key}:{}", on[0].levels[0]),
                name,
                viewports: on_page(p, &items, &scales, self)?,
                typical: match on[..] {
                    [f] => ids(&f.levels),
                    _ => None,
                },
                content: Some(c.clone()),
                paper: self.papers[p.paper].name.clone(),
                ..Default::default()
            });
        }
        Ok(out)
    }
}

/// The plan an item was drawn from, for another scale: its notes keep their size on paper.
pub(super) struct Again {
    level: i64,
    content: Content,
    raw: PlanView,
    scale: f64,
    seen: RefCell<Vec<(f64, Rc<Item>)>>,
}

/// A plan of one content and the levels it stands for.
struct Floor {
    item: Item,
    levels: Vec<i64>,
    name: String,
}

pub(super) struct Scope {
    stage: Stage,
    architecture: bool,
    structure: bool,
    services: bool,
    /// Services have sheets of their own here, so the floor plans leave their runs out.
    split_services: bool,
    /// Kinds of sheets the options leave in.
    plans: bool,
    sections: bool,
    schedules: bool,
}

/// The revisions a sheet of the set has once it is made.
pub(super) fn set_revisions(m: &Model, opt: &DsetOptions) -> Result<Vec<Revision>, SheetError> {
    let mut most: Vec<Revision> = vec![];
    for (id, s) in m.sheets().map_err(me)? {
        if s.fields.contains_key(ddc_model::DSET_FIELD) {
            let r = m.sheet_revision_rows(id).map_err(me)?;
            if r.len() > most.len() {
                most = r;
            }
        }
    }
    if let Some(r) = &opt.issue {
        if most.last().is_none_or(|l| l.mark != r.mark || r.mark.trim().is_empty()) {
            most.push(r.clone());
        }
    }
    Ok(most)
}

/// Height the revision table takes above the title block on the set's sheets, mm.
pub(super) fn revisions_height(most: &[Revision], ctx: &Ctx) -> f64 {
    if most.is_empty() {
        return 0.0;
    }
    let t = Table {
        title: (ctx.text)("sheets.paper.revisions"),
        header: ["rev_mark", "rev_date", "rev_desc", "rev_by"]
            .map(|k| (ctx.text)(&format!("sheets.paper.{k}")))
            .to_vec(),
        rows: most.iter().map(|r| vec![r.mark.clone(), r.date.clone(), r.description.clone(), r.author.clone()]).collect(),
        swatches: vec![],
    };
    let l = Layout::new(&t, &t.title, TEXT_H, 400.0, 1000.0);
    l.head_h() + l.heights.iter().sum::<f64>() + 2.0
}

impl Scope {
    pub fn of(m: &Model, opt: &DsetOptions) -> Result<Scope, SheetError> {
        if let Some(d) = opt.disciplines.iter().find(|d| !DISCIPLINES.contains(&d.as_str())) {
            return Err(SheetError(format!("unknown discipline '{d}', one of {}", DISCIPLINES.join(", "))));
        }
        let on = |d: &str, by_stage: bool| match opt.disciplines.is_empty() {
            true => by_stage,
            false => opt.disciplines.iter().any(|x| x == d),
        };
        let full = opt.stage == Stage::Construction;
        let services = on(DISCIPLINES[2], full);
        let runs = !m.mep_runs(None).map_err(me)?.is_empty();
        Ok(Scope {
            stage: opt.stage,
            architecture: on(DISCIPLINES[0], true),
            structure: on(DISCIPLINES[1], full),
            services,
            split_services: services && runs,
            plans: opt.plans,
            sections: opt.sections,
            schedules: opt.schedules,
        })
    }

    /// The set has architectural sheets, so sections and elevations have a place.
    pub fn architecture(&self) -> bool {
        self.architecture
    }

    /// The set has enlarged plans of the wet rooms.
    pub fn enlarges(&self) -> bool {
        self.architecture && self.plans && self.stage == Stage::Construction
    }

    /// Every sheet takes the paper its content needs.
    pub fn fits_each_sheet(&self) -> bool {
        self.extended()
    }

    fn extended(&self) -> bool {
        self.stage != Stage::Basic
    }

    /// What the cover keeps for the next run; None: the basic set of drawings.
    pub fn stored(&self) -> Option<String> {
        if !self.extended() && self.architecture && !self.structure && !self.services {
            return None;
        }
        let on = [self.architecture, self.structure, self.services];
        let d: Vec<&str> = DISCIPLINES.iter().zip(on).filter(|(_, on)| *on).map(|(d, _)| *d).collect();
        Some(format!("{};{}", self.stage.key(), d.join(",")))
    }

    /// The floor plans of the set: without service runs where those have their own sheets.
    pub fn floors(&self, m: &Model, plans: &mut [(Item, Vec<i64>)], text: &dyn Fn(&str) -> String) -> Result<(), SheetError> {
        if self.split_services {
            for (i, lvs) in plans {
                show(m, &Content::Floor, &plan_ref(lvs[0]), None, SCALES[0], &mut i.draw, text)?;
            }
        }
        Ok(())
    }

    /// The tables of the set in sheet order; `model` are the schedules of the basic set.
    pub fn tables(&self, m: &Model, ctx: &Ctx, model: Vec<(String, Table)>) -> Result<Vec<(String, Table)>, SheetError> {
        if !self.extended() || !self.schedules {
            return Ok(model);
        }
        let mut out = vec![];
        let mut put = |k: &str| -> Result<(), SheetError> {
            if let Some(t) = blocks::block(m, k, ctx)?.filter(|t| !t.rows.is_empty()) {
                out.push((k.to_string(), t));
            }
            Ok(())
        };
        put(blocks::NOTES)?;
        put(blocks::BUILDING)?;
        let mut late = vec![];
        if self.architecture {
            late.push(blocks::BUILDUPS);
        }
        if self.structure {
            late.push(blocks::MEMBERS);
        }
        if self.stage == Stage::Construction {
            late.extend([blocks::QUANTITIES, blocks::MATERIALS]);
        }
        for (k, t) in model {
            // the area schedule has its own totals
            out.push(match k == crate::sheets::dset_area::AREAS {
                true => (k, t),
                false => (format!("{k}{TOTAL}"), blocks::with_total(m, &k, t, ctx)?),
            });
        }
        for k in late {
            if let Some(t) = blocks::block(m, k, ctx)?.filter(|t| !t.rows.is_empty()) {
                out.push((k.to_string(), t));
            }
        }
        Ok(out)
    }

    /// Adds the sheets of the stage to the basic `sheets` (plans, sections, elevations) and
    /// returns, in words, what the model has nothing for.
    #[allow(clippy::too_many_arguments)]
    pub fn add_sheets(
        &self,
        m: &Model,
        lay: &Lay,
        plans: &[LevelPlan],
        floors: &[(Item, Vec<i64>)],
        ends: &[SectionSpec],
        sections: &[Item],
        sheets: &mut Vec<ViewSheet>,
    ) -> Result<Vec<String>, SheetError> {
        let mut skipped: Vec<&str> = vec![];
        if self.split_services {
            for s in sheets.iter_mut().filter(|s| s.key.starts_with("plan:")) {
                s.content = Some(Content::Floor);
            }
        }
        if !self.architecture {
            sheets.clear();
        } else if self.extended() {
            let full = self.stage == Stage::Construction;
            let mut add = |to: &mut Vec<ViewSheet>, what: &'static str, s: Vec<ViewSheet>| {
                if s.is_empty() {
                    skipped.push(what);
                }
                to.extend(s);
            };
            let (mut first, mut after, mut last) = (vec![], vec![], vec![]);
            if self.plans {
                add(&mut first, "site", site_sheet(m, lay, plans)?.into_iter().collect());
                add(&mut after, "roof", roof_sheet(m, lay, plans, ends)?.into_iter().collect());
            }
            if full && self.plans {
                add(&mut after, "ceilings", ceiling_sheets(m, lay, plans, floors)?);
                add(&mut last, "enlarged", enlarged_sheets(m, lay, plans)?);
            }
            if full && self.sections {
                add(&mut last, "details", detail_sheets(m, lay, sections, plans)?);
            }
            if full && self.schedules {
                add(&mut last, "openings", opening_sheets(m, lay)?);
            }
            sheets.splice(0..0, first);
            let at = sheets.iter().rposition(|s| s.key.starts_with("plan:")).map_or(0, |k| k + 1);
            sheets.splice(at..at, after);
            sheets.extend(last);
        }
        if self.structure {
            let s = structure_sheets(m, lay)?;
            if s.is_empty() {
                skipped.push("structure");
            }
            sheets.extend(s);
        }
        if self.services {
            let s = service_sheets(m, lay)?;
            if s.is_empty() {
                skipped.push("services");
            }
            sheets.extend(s);
        }
        Ok(skipped.into_iter().map(|k| lay.text(&format!("dset.skip.{k}"))).collect())
    }
}

fn plan_ref(level: i64) -> ViewRef {
    ViewRef::Plan { level, cut: DEFAULT_CUT }
}

/// The plan of a level as the model draws it.
pub(in crate::sheets) fn raw_plan(m: &Model, level: i64) -> Result<PlanView, SheetError> {
    let vp = ViewportDef {
        sheet: 0,
        view: plan_ref(level),
        scale: 100.0,
        center: (0.0, 0.0),
        crop: None,
        title: String::new(),
    };
    view_drawing(m, &vp)
}

/// The plan item of `level` showing `c` of drawing `d` at about 1:`scale`, the site left out but on a site plan.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn content_item(m: &Model, lay: &Lay, level: i64, z: &[f64], c: &Content, scale: f64, d: &PlanView, title: String) -> Result<Item, SheetError> {
    let mut i = drawn(m, lay, level, z, c, scale, d, title)?;
    i.again = Some(Again { level, content: c.clone(), raw: d.clone(), scale, seen: Default::default() });
    Ok(i)
}

#[allow(clippy::too_many_arguments)]
fn drawn(m: &Model, lay: &Lay, level: i64, z: &[f64], c: &Content, scale: f64, d: &PlanView, title: String) -> Result<Item, SheetError> {
    let mut d = d.clone();
    show(m, c, &plan_ref(level), None, scale, &mut d, lay.ctx.text)?;
    d.bbox = extent(&d);
    let view = DsetRef::Plan { level, cut: DEFAULT_CUT };
    let (draw, crop) = match c {
        Content::Site => (d, None),
        _ => framed(m, &view, None, &d, lay.site)?,
    };
    Ok(Item {
        view,
        title,
        draw,
        crop,
        seen: Default::default(),
        shows: vec![],
        marks: PlanMarks {
            levels: z.to_vec(),
            note: None,
            north: match c {
                Content::Enlarged => None,
                _ => crate::sheets::North::of(m, lay.std, lay.ctx, true)?,
            },
        },
        again: None,
    })
}

/// The plan of the level nearest to zero among those that draw the site; terrain lies under any.
fn site_sheet(m: &Model, lay: &Lay, plans: &[LevelPlan]) -> Result<Option<ViewSheet>, SheetError> {
    let ground = has_terrain(m)?;
    let on = plans
        .iter()
        .filter(|p| ground || p.3.prims.iter().any(|q| is_site(q, lay.site)))
        .min_by(|a, b| a.2.abs().total_cmp(&b.2.abs()));
    let Some((lv, _, z, d)) = on else {
        return Ok(None);
    };
    let i = content_item(m, lay, *lv, &[*z], &Content::Site, SITE_SCALES[1], d, lay.text("dset.title.site"))?;
    Ok(Some(lay.single(&i, &SITE_SCALES, "site".into(), Content::Site)?))
}

fn roof_sheet(m: &Model, lay: &Lay, plans: &[LevelPlan], ends: &[SectionSpec]) -> Result<Option<ViewSheet>, SheetError> {
    let n: i64 = m
        .sql()
        .query_row("SELECT count(*) FROM roof", [], |r| r.get(0))
        .map_err(|e| SheetError(e.to_string()))?;
    let walls = |p: &&LevelPlan| p.3.prims.iter().any(|q| matches!(q, ViewPrim::Cut { .. }));
    let Some((lv, _, z, d)) = plans.iter().rfind(walls).or(plans.last()).filter(|_| n > 0) else {
        return Ok(None);
    };
    let mut i = content_item(m, lay, *lv, &[*z], &Content::Roof, SCALES[0], d, lay.text("dset.title.roof"))?;
    i.shows = ends.to_vec();
    Ok(Some(lay.single(&i, &SCALES, "roof".into(), Content::Roof)?))
}

fn has_rooms(d: &PlanView) -> bool {
    d.prims.iter().any(|p| match p {
        ViewPrim::RoomTag { .. } => true,
        ViewPrim::Tag { tag } => tag.cat == ddc_model::TagCat::Room,
        _ => false,
    })
}

fn ids(levels: &[i64]) -> Option<String> {
    (levels.len() > 1).then(|| levels.iter().map(i64::to_string).collect::<Vec<_>>().join(","))
}

/// The name of a level, or the range of the levels of a typical floor.
fn levels_name(names: &[&str]) -> String {
    match names {
        [a, .., b] => level_range(a, b),
        [a] => (*a).to_string(),
        [] => String::new(),
    }
}

/// A ceiling plan per floor plan with rooms and ceilings; the levels of a typical floor share it
/// while their ceilings are alike.
fn ceiling_sheets(m: &Model, lay: &Lay, plans: &[LevelPlan], floors: &[(Item, Vec<i64>)]) -> Result<Vec<ViewSheet>, SheetError> {
    let mut out = vec![];
    for (f, lvs) in floors.iter().filter(|(f, _)| has_rooms(&f.draw)) {
        let mut alike: Vec<(Vec<_>, Vec<i64>)> = vec![];
        for &lv in lvs {
            let hung: Vec<_> = ceilings(m, lv)?.into_iter().map(|c| (c.1, c.2)).collect();
            match alike.iter_mut().find(|g| g.0 == hung) {
                _ if hung.is_empty() => {}
                Some(g) => g.1.push(lv),
                None => alike.push((hung, vec![lv])),
            }
        }
        for (_, on) in alike {
            let own: Vec<&LevelPlan> = plans.iter().filter(|p| on.contains(&p.0)).collect();
            let names: Vec<&str> = own.iter().map(|p| p.1.as_str()).collect();
            let zs: Vec<f64> = own.iter().map(|p| p.2).collect();
            let title = lay.text("dset.title.ceiling").replace("{level}", &levels_name(&names));
            let mut i = content_item(m, lay, on[0], &zs, &Content::Ceiling, SCALES[0], &f.draw, title)?;
            if on.len() == lvs.len() {
                i.marks.note = f.marks.note.clone();
            }
            out.push(Floor { item: i, name: levels_name(&names), levels: on });
        }
    }
    lay.levels(out, "ceiling", "dset.title.ceiling", &Content::Ceiling)
}

/// A part of a level's plan to draw larger; `plan` is the index of the level's plan.
struct Enlarge {
    plan: usize,
    crop: [f64; 4],
    title: String,
    scale: f64,
}

/// A wet room that gets an enlarged plan: its level, box and title part.
struct Wet {
    level: i64,
    bb: [f64; 4],
    what: String,
}

/// Wet rooms of `levels`, one of each kind and size.
fn wet_rooms(m: &Model, levels: &[i64], text: &dyn Fn(&str) -> String) -> Result<Vec<Wet>, SheetError> {
    let pack = crate::sheets::dset_area::project_pack(m, text)?;
    let mut seen: BTreeSet<(String, i64, i64)> = BTreeSet::new();
    let mut out = vec![];
    for &level in levels {
        for (room, name, number) in rooms_of(m, level)? {
            let kind = pack.kind_of_name(&name).unwrap_or_default();
            if !WET.contains(&kind) {
                continue;
            }
            let Some(q) = m.room_quantities(room).map_err(me)? else {
                continue;
            };
            let mut bb = NOWHERE;
            q.rings.iter().flatten().for_each(|p| grow(&mut bb, [p.0, p.1]));
            if !bb[0].is_finite() {
                continue;
            }
            let (w, h) = (size_step(bb[2] - bb[0]), size_step(bb[3] - bb[1]));
            if seen.insert((kind.to_string(), w.min(h), w.max(h))) {
                out.push(Wet { level, bb, what: format!("{number} {name}") });
            }
        }
    }
    Ok(out)
}

/// Sizes to 5 cm: mirrored and turned copies of one bathroom are one drawing.
fn size_step(v: f64) -> i64 {
    (v * 20.0).round() as i64
}

/// Levels the floor plans of the model's set stand for, the typical ones included, in level order.
pub fn set_levels(m: &Model) -> Result<Vec<i64>, SheetError> {
    let mut on: BTreeSet<i64> = BTreeSet::new();
    for (id, key) in m.drawing_set_sheets().map_err(me)? {
        if let Some(first) = key.strip_prefix("plan:") {
            on.extend(first.parse::<i64>().ok());
            let s = m.sheet(id).map_err(me)?;
            on.extend(s.fields.get(DSET_LEVELS).into_iter().flat_map(|v| v.split(',')).filter_map(|t| t.trim().parse::<i64>().ok()));
        }
    }
    Ok(m.level_list().map_err(me)?.into_iter().map(|l| l.0).filter(|l| on.contains(l)).collect())
}

/// Wet rooms of `levels` the enlarged plans draw, and how many more there are past the limit.
pub fn not_enlarged(m: &Model, levels: &[i64], text: &dyn Fn(&str) -> String) -> Result<(usize, usize), SheetError> {
    let n = wet_rooms(m, levels, text)?.len();
    Ok((n.min(ROOMS_MAX), n.saturating_sub(ROOMS_MAX)))
}

/// Wet rooms, one of each kind and size, then stairs, one of each size.
fn enlarged_parts(m: &Model, lay: &Lay, plans: &[LevelPlan]) -> Result<Vec<Enlarge>, SheetError> {
    let mut out = vec![];
    let around = |b: [f64; 4]| [b[0] - ROOM_EDGE, b[1] - ROOM_EDGE, b[2] + ROOM_EDGE, b[3] + ROOM_EDGE];
    let finest = |c: &[f64; 4], of: &[f64]| {
        let side = (c[2] - c[0]).max(c[3] - c[1]) * 1000.0;
        of.iter().copied().find(|s| side / s <= ROOM_MM).unwrap_or(of[of.len() - 1])
    };
    let title = |what: &str, level: &str| {
        lay.text("dset.title.enlarged").replace("{what}", what.trim()).replace("{level}", level)
    };
    let levels: Vec<i64> = plans.iter().map(|p| p.0).collect();
    for r in wet_rooms(m, &levels, lay.ctx.text)?.into_iter().take(ROOMS_MAX) {
        let Some(k) = levels.iter().position(|l| *l == r.level) else { continue };
        let crop = around(r.bb);
        out.push(Enlarge { plan: k, crop, title: title(&r.what, &plans[k].1), scale: finest(&crop, &ROOM_SCALES) });
    }
    let mut seen: BTreeSet<(i64, i64)> = BTreeSet::new();
    for (k, (_, level, _, d)) in plans.iter().enumerate() {
        let mut by: BTreeMap<i64, [f64; 4]> = BTreeMap::new();
        for p in &d.prims {
            if let ViewPrim::Edge { table: "stair", element, a, b, .. } = p {
                let bb = by.entry(*element).or_insert(NOWHERE);
                grow(bb, [a.0, a.1]);
                grow(bb, [b.0, b.1]);
            }
        }
        for b in by.into_values() {
            if seen.insert((size_step(b[2] - b[0]), size_step(b[3] - b[1]))) {
                let crop = around(b);
                out.push(Enlarge {
                    plan: k,
                    crop,
                    title: title(&lay.text("dset.title.stair"), level),
                    scale: finest(&crop, &STAIR_SCALES),
                });
            }
        }
    }
    Ok(out)
}

/// Rooms of a level by number: id, name, number.
fn rooms_of(m: &Model, level: i64) -> Result<Vec<(i64, String, String)>, SheetError> {
    let e = |e: rusqlite::Error| SheetError(e.to_string());
    let mut st = m
        .sql()
        .prepare("SELECT id, name, number FROM room WHERE level=?1 ORDER BY number, id")
        .map_err(e)?;
    let v = st
        .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(e)?
        .collect::<Result<_, _>>()
        .map_err(e)?;
    Ok(v)
}

/// Items cut to their own crop, packed on sheets `<key>:<n>`.
fn part_sheets(lay: &Lay, items: &[Item], scales: &[f64], key: &str, c: &Content) -> Result<Vec<ViewSheet>, SheetError> {
    let mut v = packed_sheets(items, key, &[], scales, &Lay { fine: false, ..*lay })?;
    v.iter_mut().for_each(|s| s.content = Some(c.clone()));
    Ok(v)
}

fn enlarged_sheets(m: &Model, lay: &Lay, plans: &[LevelPlan]) -> Result<Vec<ViewSheet>, SheetError> {
    let (mut items, mut scales) = (vec![], vec![]);
    for p in enlarged_parts(m, lay, plans)? {
        let (lv, _, z, d) = &plans[p.plan];
        let mut i = content_item(m, lay, *lv, &[*z], &Content::Enlarged, p.scale, d, p.title)?;
        i.draw.bbox = p.crop;
        i.crop = Some(Crop::Own(p.crop));
        items.push(i);
        scales.push(p.scale);
    }
    part_sheets(lay, &items, &scales, "enlarged", &Content::Enlarged)
}

/// The junctions a building shows, found in the model by general rules: on the first section,
/// the outer wall at its base, at the first floor above and at the roof, and a slab that runs
/// out past an outer wall (a balcony); on the first section that cuts an opening in an outer
/// wall, its sill and head; on the lowest plan with a window, a jamb cut horizontally.
/// Each is cropped round its point with a band for its legend under it.
fn detail_sheets(m: &Model, lay: &Lay, sections: &[Item], plans: &[LevelPlan]) -> Result<Vec<ViewSheet>, SheetError> {
    let Some(sec) = sections.first() else {
        return Ok(vec![]);
    };
    let box_of = |rings: &[(f64, f64)]| {
        let mut b = NOWHERE;
        rings.iter().for_each(|q| grow(&mut b, [q.0, q.1]));
        b
    };
    let mut walls: Vec<[f64; 4]> = vec![];
    for p in &sec.draw.prims {
        if let ViewPrim::SectionCut { table: "wall", rings, .. } = p {
            let b = box_of(rings);
            if b[0].is_finite() {
                walls.push(b);
            }
        }
    }
    let Some(left) = walls.iter().map(|b| b[0]).reduce(f64::min) else {
        return Ok(vec![]);
    };
    let right = walls.iter().map(|b| b[2]).fold(f64::NEG_INFINITY, f64::max);
    walls.retain(|b| b[0] < left + JOINT);
    let low = walls.iter().map(|b| b[1]).fold(f64::INFINITY, f64::min);
    let top = walls.iter().map(|b| b[3]).fold(f64::NEG_INFINITY, f64::max);
    let x = left + JOINT * 0.6;
    let mut at: Vec<(&str, usize, f64, f64)> = vec![("base", 0, x, low)];
    let levels = m.level_list().map_err(me)?;
    if let Some(l) = levels.iter().find(|l| l.2 > low + 1.0 && l.2 < top - 1.0) {
        at.push(("floor", 0, x, l.2));
    }
    at.push(("top", 0, x, top));
    // a slab running out past an outer face
    let balcony = sec.draw.prims.iter().find_map(|p| match p {
        ViewPrim::SectionCut { table: "slab", rings, .. } => {
            let b = box_of(rings);
            if b[0] < left - 0.6 {
                Some((left, b[3]))
            } else if b[2] > right + 0.6 {
                Some((right, b[3]))
            } else {
                None
            }
        }
        _ => None,
    });
    if let Some((bx, bz)) = balcony {
        at.push(("balcony", 0, bx, bz));
    }
    // the sill and head of the first opening a section cuts in an outer wall
    'sections: for (i, sc) in sections.iter().enumerate() {
        let mut outer: Vec<[f64; 4]> = vec![];
        for p in &sc.draw.prims {
            if let ViewPrim::SectionCut { table: "wall", rings, .. } = p {
                outer.push(box_of(rings));
            }
        }
        let Some(l) = outer.iter().map(|b| b[0]).reduce(f64::min) else { continue };
        let r = outer.iter().map(|b| b[2]).fold(f64::NEG_INFINITY, f64::max);
        for p in &sc.draw.prims {
            let ViewPrim::SectionCut { table: "opening", rings, .. } = p else { continue };
            let b = box_of(rings);
            let near = |w: f64| b[0] < w + JOINT && b[2] > w - JOINT;
            if b[3] - b[1] > 0.3 && (near(l) || near(r)) {
                let ox = if near(l) { l + JOINT * 0.6 } else { r - JOINT * 0.6 };
                at.push(("sill", i, ox, b[1]));
                at.push(("head", i, ox, b[3]));
                break 'sections;
            }
        }
    }
    let legend = crate::sheets::dset_detail::LEGEND_MM * DETAIL_SCALE / 1000.0;
    let (mut items, mut scales) = (vec![], vec![]);
    for (what, si, x, z) in at {
        let sec = &sections[si];
        let mut draw = sec.draw.clone();
        let crop = [x - JOINT, z - JOINT - legend, x + JOINT, z + JOINT];
        show(m, &Content::Detail, &ViewRef::View(0), Some(crop), DETAIL_SCALE, &mut draw, lay.ctx.text)?;
        draw.bbox = crop;
        items.push(Item {
            view: sec.view,
            title: lay.text(&format!("dset.title.detail_{what}")),
            draw,
            crop: Some(Crop::Own(crop)),
            seen: Default::default(),
            shows: vec![],
            marks: PlanMarks::default(),
            again: None,
        });
        scales.push(DETAIL_SCALE);
    }
    // a jamb: the end of the first window on the lowest plan that has one, cut horizontally
    for (lv, _, _, d) in plans {
        let mut ends: Vec<(i64, [f64; 4])> = vec![];
        for p in &d.prims {
            if let ViewPrim::WindowLine { opening, a, b } = p {
                match ends.iter_mut().find(|e| e.0 == *opening) {
                    Some(e) => [*a, *b].iter().for_each(|q| grow(&mut e.1, [q.0, q.1])),
                    None => {
                        let mut bb = NOWHERE;
                        [*a, *b].iter().for_each(|q| grow(&mut bb, [q.0, q.1]));
                        ends.push((*opening, bb));
                    }
                }
            }
        }
        let Some((_, b)) = ends.first() else { continue };
        let along_x = b[2] - b[0] >= b[3] - b[1];
        let (jx, jy) = if along_x { (b[0], (b[1] + b[3]) / 2.0) } else { ((b[0] + b[2]) / 2.0, b[1]) };
        let crop = [jx - JOINT, jy - JOINT - legend, jx + JOINT, jy + JOINT];
        let view = DsetRef::Plan { level: *lv, cut: DEFAULT_CUT };
        let mut draw = d.clone();
        show(m, &Content::Detail, &plan_ref(*lv), Some(crop), DETAIL_SCALE, &mut draw, lay.ctx.text)?;
        draw.bbox = crop;
        items.push(Item {
            view,
            title: lay.text("dset.title.detail_jamb"),
            draw,
            crop: Some(Crop::Own(crop)),
            seen: Default::default(),
            shows: vec![],
            marks: PlanMarks::default(),
            again: None,
        });
        scales.push(DETAIL_SCALE);
        break;
    }
    top_sheets(lay, &items, &scales, "details", &Content::Detail)
}

/// Views packed like any part sheet, then each sheet's views set out again on an even grid:
/// as many columns as fill the room best in both directions, equal gaps between the cells and
/// at the edges, the cells kept above the title block.
fn top_sheets(lay: &Lay, items: &[Item], scales: &[f64], key: &str, c: &Content) -> Result<Vec<ViewSheet>, SheetError> {
    let lay = Lay { fine: false, ..*lay };
    let refs: Vec<&Item> = items.iter().collect();
    let (mut pages, scales) = arrange(&refs, scales, false, &lay)?;
    let mut out = vec![];
    for (n, p) in pages.iter_mut().enumerate() {
        let reg = &lay.papers[p.paper].reg;
        let room = [reg.frame[0] + MARGIN, reg.stamp[1] + MARGIN, reg.frame[2] - MARGIN, reg.top()];
        let feet: Vec<Foot> = p.views.iter().map(|&(i, _)| lay.foot(refs[i], scales[i])).collect::<Result<_, _>>()?;
        let cw = feet.iter().map(|f| f.l + f.r).fold(0.0, f64::max);
        let ch = feet.iter().map(|f| f.b + f.t).fold(0.0, f64::max);
        let (w, h) = (room[2] - room[0], room[3] - room[1]);
        let k = feet.len();
        let best = (1..=k)
            .map(|cols| (cols, k.div_ceil(cols)))
            .filter(|&(cols, rows)| cols as f64 * cw <= w && rows as f64 * ch <= h)
            .max_by(|x, y| {
                let fill = |(c, r): (usize, usize)| (c as f64 * cw / w).min(r as f64 * ch / h);
                fill(*x).total_cmp(&fill(*y))
            });
        if let Some((cols, rows)) = best {
            let gx = (w - cols as f64 * cw) / (cols + 1) as f64;
            let gy = (h - rows as f64 * ch) / (rows + 1) as f64;
            for (j, (v, f)) in p.views.iter_mut().zip(&feet).enumerate() {
                let (col, row) = ((j % cols) as f64, (j / cols) as f64);
                // the cell's top left, the view's foot set in it from there
                let x0 = room[0] + gx + col * (cw + gx);
                let y1 = room[3] - gy - row * (ch + gy);
                v.1 = (x0 + f.l, y1 - f.t);
            }
        }
        out.push(ViewSheet {
            key: format!("{key}:{}", n + 1),
            name: (lay.ctx.text)(&format!("dset.sheet.{key}")),
            viewports: on_page(p, &refs, &scales, &lay)?,
            paper: lay.papers[p.paper].name.clone(),
            content: Some(c.clone()),
            ..Default::default()
        });
    }
    Ok(out)
}

fn opening_sheets(m: &Model, lay: &Lay) -> Result<Vec<ViewSheet>, SheetError> {
    let n = opening_types(m)?.len();
    let on = |r: &Region| cells(r.left(), r.top(), r.right(), r.bottom(), r.stamp, n).len();
    let cost = |p: &PaperRoom| n.div_ceil(on(&p.reg).max(1)) as f64 * p.cost;
    let Some(p) = lay.papers.iter().filter(|p| on(&p.reg) > 0).min_by(|a, b| cost(a).total_cmp(&cost(b))) else {
        return Ok(vec![]);
    };
    let (r, per) = (&p.reg, on(&p.reg));
    let sheet = |k: usize| ViewSheet {
        key: format!("{OPENING_TYPES}:{}", k + 1),
        name: lay.text("dset.sheet.openings"),
        blocks: vec![DsetSchedule {
            key: format!("{OPENING_TYPES}@{}-{}", k * per, ((k + 1) * per).min(n)),
            pos: (r.left(), r.top()),
            max_h: r.top() - r.bottom(),
        }],
        paper: p.name.clone(),
        ..Default::default()
    };
    Ok((0..n.div_ceil(per)).map(sheet).collect())
}

/// The foundation plans, then the structural plans of the levels with a frame, alike neighbours
/// merged.
fn structure_sheets(m: &Model, lay: &Lay) -> Result<Vec<ViewSheet>, SheetError> {
    let mut out = framework(m, lay, &Content::Foundation, "structure:foundation", "dset.title.foundation")?;
    out.extend(framework(m, lay, &Content::Structure, "structure", "dset.title.structure")?);
    Ok(out)
}

fn framework(m: &Model, lay: &Lay, c: &Content, key: &str, title: &str) -> Result<Vec<ViewSheet>, SheetError> {
    let (mut plans, mut raw): (Vec<LevelPlan>, Vec<PlanView>) = (vec![], vec![]);
    for (lv, name, z) in m.level_list().map_err(me)? {
        let (frame, foundation) = has_structure(m, lv)?;
        if !(if *c == Content::Foundation { foundation } else { frame }) {
            continue;
        }
        let d = raw_plan(m, lv)?;
        let mut shown = d.clone();
        show(m, c, &plan_ref(lv), None, SCALES[0], &mut shown, lay.ctx.text)?;
        shown.bbox = extent(&shown);
        raw.push(d);
        plans.push((lv, name, z, shown));
    }
    let none = vec![Numbers::new(); plans.len()];
    let mut all = vec![];
    for g in typical_floors(&plans, &none) {
        let names: Vec<&str> = g.iter().map(|&k| plans[k].1.as_str()).collect();
        let zs: Vec<f64> = g.iter().map(|&k| plans[k].2).collect();
        let levels: Vec<i64> = g.iter().map(|&k| plans[k].0).collect();
        let name = levels_name(&names);
        let of = lay.text(title).replace("{level}", &name);
        let item = content_item(m, lay, levels[0], &zs, c, SCALES[0], &raw[g[0]], of)?;
        all.push(Floor { item, levels, name });
    }
    let mut out = lay.levels(all, key, title, c)?;
    out.iter_mut().for_each(|s| s.prefix = "dset.prefix_structure");
    Ok(out)
}

/// The plans of every service domain with runs, level by level.
fn service_sheets(m: &Model, lay: &Lay) -> Result<Vec<ViewSheet>, SheetError> {
    let mut by: BTreeMap<String, Vec<Floor>> = BTreeMap::new();
    for (lv, name, z) in m.level_list().map_err(me)? {
        let on = domains(m, lv)?;
        if on.is_empty() {
            continue;
        }
        let d = raw_plan(m, lv)?;
        for domain in on {
            let title = lay.text(&format!("dset.title.service_{domain}")).replace("{level}", &name);
            let c = Content::Service(domain.clone());
            let item = content_item(m, lay, lv, &[z], &c, SCALES[0], &d, title)?;
            by.entry(domain).or_default().push(Floor { item, levels: vec![lv], name: name.clone() });
        }
    }
    let mut out = vec![];
    for (domain, v) in by {
        let title = format!("dset.title.service_{domain}");
        let mut s = lay.levels(v, &format!("service:{domain}"), &title, &Content::Service(domain.clone()))?;
        s.iter_mut().for_each(|s| s.prefix = "dset.prefix_services");
        out.extend(s);
    }
    Ok(out)
}
