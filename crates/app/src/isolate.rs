// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporarily hide/isolate (HH, HI, HR is reset): does not change the model, only
//! visibility in plan, sections/elevations and 3D; "Apply to view" turns the temporary set into permanently hidden ones.
//! An opening is visible only together with its host; isolating a wall keeps its openings.

use crate::editor::{Editor, OpFn, Sel};
use crate::fault::Said as _;
use ddc_model::ViewKey;
use std::sync::Arc;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Temp {
    #[default]
    Off,
    Hide(HashSet<Sel>),
    Isolate(HashSet<Sel>),
}

/// A 3D element without `Sel` (column, beam, roof, ...), by plan grip kind.
pub type Part = (crate::grips::Kind, i64);

/// An element of a linked model: the number of the link's load (`links_ui::source::Source::serial`)
/// and its place in that load. A reload numbers anew, so an old one never names another element.
pub type LinkEl = (u64, u32);

/// What decides which linked elements are drawn. A click can hide a whole linked file and the
/// keys are taken every frame, so the sets are shared: a change writes a copy of its own.
#[derive(Clone, Debug)]
pub struct LinkKey(std::mem::Discriminant<Temp>, Arc<HashSet<LinkEl>>, Arc<HashSet<LinkEl>>);

impl PartialEq for LinkKey {
    fn eq(&self, o: &Self) -> bool {
        self.0 == o.0 && Arc::ptr_eq(&self.1, &o.1) && Arc::ptr_eq(&self.2, &o.2)
    }
}

/// A temporary hide or isolate as a whole, kept to be put back later.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TempMode {
    temp: Temp,
    parts: HashSet<Part>,
    links: Arc<HashSet<LinkEl>>,
}

impl TempMode {
    /// As [`Vis::drop_gone`], for a mode kept aside.
    pub(crate) fn drop_gone(&mut self, ed: &Editor) {
        let mut vis = Vis::default();
        vis.set_temp_mode(std::mem::take(self));
        vis.drop_gone(ed);
        *self = vis.temp_mode();
    }
}

/// The visibility key the 3D scene was built with.
pub type VisKey = (Temp, HashSet<Sel>, HashSet<Part>, HashSet<Part>, u64, Arc<HashSet<LinkEl>>, Arc<HashSet<LinkEl>>);

/// The stored name of a hidden element: its table and id; a curtain panel by `panel.N`.
pub fn row_of(s: Sel) -> Option<(String, i64)> {
    match s {
        Sel::Panel(..) => crate::view3d::saved::sel_key(s),
        Sel::Anno(id) => Some(("anno".to_string(), id)),
        Sel::Ext(c, id) => match crate::phase_ui::sel_ref(s) {
            Some((t, id)) => Some((t.to_string(), id)),
            None if c == crate::scene_ids::EXT_FREEFORM => Some(("freeform".to_string(), id)),
            None => crate::elem::of_sel(s)
                .map(|f| f.table)
                .or_else(|| crate::editor::structx::kind_of(c))
                .map(|t| (t.to_string(), id)),
        },
        s => crate::phase_ui::sel_ref(s).map(|(t, id)| (t.to_string(), id)),
    }
}

/// The element a stored name stands for, the reverse of [`row_of`].
pub fn sel_of_row(table: &str, id: i64) -> Option<Sel> {
    if table.starts_with("panel.") {
        crate::view3d::saved::sel_from_key(table, id)
    } else if table == "anno" {
        Some(Sel::Anno(id))
    } else if table == "freeform" {
        Some(Sel::Ext(crate::scene_ids::EXT_FREEFORM, id))
    } else {
        crate::section_view::sel_of(table, id)
    }
}

/// A mark over the view while something is hidden in it for good, with the way back.
pub fn hidden_mark(ctx: &egui::Context, rect: egui::Rect, ed: &mut Editor, vis: &mut Vis, view: ViewKey) {
    // the temporary mode has its own banner in the same corner
    // drawn every frame: the hidden list may hold thousands of elements
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&view, &mut h);
    let key = std::hash::Hasher::finish(&h) as i64;
    let read = || Ok(ed.model.view_hidden(view)?.len());
    let n = ed.model.read_cached("hidden_in_view", key, 0, read).unwrap_or(0);
    if n == 0 || vis.temp_on() {
        return;
    }
    let th = ddc_ui::theme::of(ctx);
    let gap = ddc_ui::theme::space::MD;
    let mut show = false;
    let floor = match view {
        ViewKey::ThreeD => crate::view3d::scene::left_floor(ctx, rect),
        _ => rect.bottom(),
    };
    egui::Area::new(egui::Id::new(("ddc.hidden_in_view", view.parts())))
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(egui::pos2(rect.left() + gap, floor - gap))
        .order(ddc_ui::z::Z::Canvas.order())
        .show(ctx, |ui| {
            crate::modify_opts::bar_frame(&th).show(ui, |ui| {
                ui.horizontal(|ui| {
                    crate::modify_opts::row_style(ui, &th);
                    ui.label(crate::tr("iso.hidden_count", &[("n", &n.to_string())]));
                    show = crate::ui_kit::secondary_button(ui, crate::tr("iso.show_all", &[])).clicked();
                });
            });
        });
    if show {
        vis.show_all(ed, view);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Vis {
    pub temp: Temp,
    /// Hidden in the view permanently ("Apply to view").
    pub hidden: HashSet<Sel>,
    /// View phase: the future and earlier demolished are hidden, the rest is halftone/dashed.
    pub phase: crate::phase_ui::PhaseLayer,
    /// Elements without `Sel` in the temporary set: hidden (Hide) or kept (Isolate).
    pub parts: HashSet<Part>,
    /// Elements without `Sel` that are permanently hidden.
    pub hidden_parts: HashSet<Part>,
    /// Elements of linked models in the temporary set: hidden (Hide) or kept (Isolate).
    pub links: Arc<HashSet<LinkEl>>,
    /// Elements of linked models that are permanently hidden.
    pub hidden_links: Arc<HashSet<LinkEl>>,
    /// View graphics (VV): hidden by categories and filters, overrides.
    pub gfx: std::sync::Arc<crate::view_gfx_ui::GfxLayer>,
    /// Plan only: view range and drawing quality (outside the range, patterned lines).
    pub range: Option<std::sync::Arc<crate::range_layer::RangeLayer>>,
    /// The revision of the model the sets were checked against ([`forget_gone`]).
    pub(crate) checked: u64,
}

/// Those of `rows` (table, id) the model no longer has. A table that cannot be asked keeps its own.
fn gone(m: &ddc_model::Model, mut rows: Vec<(String, i64)>) -> HashSet<(String, i64)> {
    rows.sort_unstable();
    rows.dedup();
    let mut out = HashSet::new();
    for same in rows.chunk_by(|a, b| a.0 == b.0) {
        let named = same[0].0.as_str();
        let table = if named.starts_with("panel.") { "curtain_wall" } else { named };
        let Ok(mut st) = m.sql().prepare_cached(&format!("SELECT 1 FROM \"{table}\" WHERE id=?1")) else {
            continue;
        };
        for r in same {
            if matches!(st.exists([r.1]), Ok(false)) {
                out.insert(r.clone());
            }
        }
    }
    out
}

/// Once a frame, before the views: elements an edit or an undo took away leave the hidden and
/// isolated sets, so that whatever takes their number next is seen.
pub(crate) fn forget_gone(a: &mut crate::shell::EditorApp) {
    if a.plan.b.vis.checked == a.ed.revision {
        return;
    }
    a.plan.b.vis.checked = a.ed.revision;
    a.plan.b.vis.drop_gone(&a.ed);
    crate::shell::highlight::forget_gone(&a.ed);
    let of_view = &a.view.nav.view_hidden;
    if of_view.is_empty() {
        return;
    }
    let gone = gone(&a.ed.model, of_view.iter().filter_map(|s| row_of(*s)).collect());
    if !gone.is_empty() {
        let left = of_view.iter().copied().filter(|s| row_of(*s).is_none_or(|r| !gone.contains(&r))).collect();
        a.view.nav.set_view_hidden(left);
    }
}

/// Visibility masks over the editor lists; see [`Vis::stash_cached`].
pub struct Masks {
    wk: Vec<bool>,
    ok: Vec<bool>,
    sk: Vec<bool>,
    rk: Vec<bool>,
    ck: Vec<bool>,
    lk: Vec<bool>,
    tk: Vec<bool>,
}

/// Mask cache: (key, list lengths, masks) and a rebuild counter.
pub struct MaskCache<K>(pub Option<(K, [usize; 7], Masks)>, pub usize);

impl<K> Default for MaskCache<K> {
    fn default() -> Self {
        Self(None, 0)
    }
}

/// View elements set aside for the frame; see [`Vis::stash`].
pub struct Stash {
    rev: u64,
    walls: Vec<(usize, crate::editor::Wall)>,
    plan: Vec<(usize, Vec<Vec<ddc_geom::V2>>)>,
    openings: Vec<(usize, crate::opening_tool::Placed)>,
    slabs: Vec<(usize, crate::editor::SlabItem)>,
    rooms: Vec<(usize, crate::editor::RoomItem)>,
    curtains: Vec<(usize, crate::editor::CurtainItem)>,
    lines: Vec<(usize, (i64, ddc_geom::V2, ddc_geom::V2))>,
    tags: Vec<(usize, ddc_model::Tag)>,
}

/// Bodies of other storeys shown or hidden against the default for them: in the scene they all
/// carry one number, so they are known by their address or, drawn as instances, by their place.
#[derive(Debug, Default)]
pub struct Apart {
    pub bodies: HashSet<usize>,
    pub placed: HashSet<[u32; 16]>,
}

impl Apart {
    pub fn place(m: &ddc_render::glam::Mat4) -> [u32; 16] {
        m.to_cols_array().map(f32::to_bits)
    }
}

impl Vis {
    pub fn isolating(&self) -> bool {
        matches!(self.temp, Temp::Isolate(_))
    }

    /// Whether the body of an element on another storey shows; `own` is the element, then its host.
    pub fn visible_away(&self, own: &[Option<Sel>]) -> bool {
        let gone = |s: Sel| {
            self.hidden.contains(&s)
                || self.phase.hide.contains(&s)
                || self.gfx.hide.contains(&s)
                || self.range_hides(s)
                || matches!(&self.temp, Temp::Hide(h) if h.contains(&s))
        };
        let mut all = own.iter().flatten();
        !all.clone().any(|s| gone(*s))
            && match &self.temp {
                Temp::Isolate(k) => all.any(|s| k.contains(s)),
                _ => true,
            }
    }

    /// The temporary mode is on (view frame and banner).
    pub fn temp_on(&self) -> bool {
        self.temp != Temp::Off
    }

    pub fn temp_mode(&self) -> TempMode {
        TempMode { temp: self.temp.clone(), parts: self.parts.clone(), links: self.links.clone() }
    }

    pub fn set_temp_mode(&mut self, m: TempMode) {
        (self.temp, self.parts, self.links) = (m.temp, m.parts, m.links);
    }

    /// Drops elements the model no longer has; a temporary mode with nothing left in it ends.
    fn drop_gone(&mut self, ed: &Editor) {
        let part_row = |p: &Part| crate::view_gfx_ui::kind_table(p.0).map(|t| (t.to_string(), p.1));
        let named = match &self.temp {
            Temp::Off => None,
            Temp::Hide(s) | Temp::Isolate(s) => Some(s),
        };
        let mut rows: Vec<(String, i64)> =
            named.into_iter().flatten().chain(&self.hidden).filter_map(|s| row_of(*s)).collect();
        rows.extend(self.parts.iter().chain(&self.hidden_parts).filter_map(part_row));
        let gone = gone(&ed.model, rows);
        if gone.is_empty() {
            return;
        }
        let here = |s: &Sel| row_of(*s).is_none_or(|r| !gone.contains(&r));
        let part_here = |p: &Part| part_row(p).is_none_or(|r| !gone.contains(&r));
        self.hidden.retain(here);
        self.parts.retain(part_here);
        self.hidden_parts.retain(part_here);
        let nothing = match &mut self.temp {
            Temp::Off => false,
            Temp::Hide(s) | Temp::Isolate(s) => {
                s.retain(here);
                s.is_empty() && self.parts.is_empty() && self.links.is_empty()
            }
        };
        if nothing {
            self.reset();
        }
    }

    /// Annotations under the temporary Hide, or hidden for the session. Isolate leaves them.
    pub fn hidden_annos(&self) -> std::collections::BTreeSet<i64> {
        let temp = match &self.temp {
            Temp::Hide(h) => Some(h),
            _ => None,
        };
        temp.into_iter()
            .flatten()
            .chain(&self.hidden)
            .filter_map(|s| match *s {
                Sel::Anno(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    pub fn any(&self) -> bool {
        self.temp_on()
            || !self.hidden.is_empty()
            || !self.phase.hide.is_empty()
            || !self.hidden_parts.is_empty()
            || !self.gfx.hide.is_empty()
            || !self.gfx.hide_parts.is_empty()
            || !self.phase.parts.is_empty()
            || self
                .range
                .as_ref()
                .is_some_and(|r| !r.hide.is_empty() || !r.hide_parts.is_empty())
    }

    /// Fingerprint of everything wall visibility depends on; computed from the hidden sets
    /// (not from model walls), element order does not matter.
    pub fn wall_stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let one = |tag: u8, s: &Sel| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (tag, s).hash(&mut h);
            h.finish()
        };
        let sum = |tag: u8, set: &HashSet<Sel>| {
            set.iter()
                .fold(0u64, |a, s| a.wrapping_add(one(tag, s)))
        };
        let mut acc = self.gfx.stamp.rotate_left(17);
        acc = acc.wrapping_add(sum(1, &self.hidden));
        acc = acc.wrapping_add(sum(2, &self.phase.hide));
        if let Some(r) = &self.range {
            acc = acc.wrapping_add(sum(3, &r.hide));
        }
        match &self.temp {
            Temp::Off => {}
            Temp::Hide(h) => acc = acc.wrapping_add(sum(4, h)).wrapping_add(0x9e37),
            Temp::Isolate(k) => acc = acc.wrapping_add(sum(5, k)).wrapping_add(0x79b9),
        }
        acc
    }

    fn range_hides(&self, s: Sel) -> bool {
        self.range.as_ref().is_some_and(|r| r.hide.contains(&s))
    }

    pub fn key(&self) -> VisKey {
        (
            self.temp.clone(),
            self.hidden
                .iter()
                .chain(&self.phase.hide)
                .copied()
                .collect(),
            self.parts.clone(),
            self.hidden_parts
                .union(&self.phase.parts)
                .copied()
                .collect(),
            // what view graphics hide can be large, and the key is computed every frame
            self.gfx.stamp,
            self.links.clone(),
            self.hidden_links.clone(),
        )
    }

    /// Whether an element of a linked model is drawn in 3D.
    pub fn link_visible(&self, e: LinkEl) -> bool {
        !self.hidden_links.contains(&e)
            && match &self.temp {
                Temp::Off => true,
                Temp::Hide(_) => !self.links.contains(&e),
                Temp::Isolate(_) => self.links.contains(&e),
            }
    }

    /// Whether the whole load `serial` is drawn, without asking element by element.
    pub fn link_whole(&self, serial: u64) -> bool {
        !matches!(self.temp, Temp::Isolate(_)) && !self.links.iter().chain(self.hidden_links.iter()).any(|e| e.0 == serial)
    }

    /// Equal while the same linked elements are drawn.
    pub fn link_key(&self) -> LinkKey {
        LinkKey(std::mem::discriminant(&self.temp), self.links.clone(), self.hidden_links.clone())
    }

    pub fn hide_link(&mut self, e: LinkEl) {
        if !matches!(self.temp, Temp::Hide(_)) {
            self.reset();
            self.temp = Temp::Hide(HashSet::new());
        }
        Arc::make_mut(&mut self.links).insert(e);
    }

    pub fn isolate_link(&mut self, e: LinkEl) {
        self.reset();
        self.temp = Temp::Isolate(HashSet::new());
        Arc::make_mut(&mut self.links).insert(e);
    }

    /// Whether an element without `Sel` is visible (column, roof, ...).
    pub fn part_visible(&self, p: Part) -> bool {
        if self.hidden_parts.contains(&p)
            || self.phase.parts.contains(&p)
            || self.gfx.hide_parts.contains(&p)
            || self
                .range
                .as_ref()
                .is_some_and(|r| r.hide_parts.contains(&p))
        {
            return false;
        }
        match &self.temp {
            Temp::Off => true,
            Temp::Hide(_) => !self.parts.contains(&p),
            Temp::Isolate(_) => self.parts.contains(&p),
        }
    }

    /// A level body in 3D: hidden as a selection or as a part, isolated as either.
    pub fn body_visible(&self, ed: &Editor, s: Sel, p: Part) -> bool {
        match self.temp {
            Temp::Isolate(_) => self.visible(ed, s) || self.part_visible(p),
            _ => self.visible(ed, s) && self.part_visible(p),
        }
    }

    fn base(&self, s: Sel) -> bool {
        if self.hidden.contains(&s)
            || self.phase.hide.contains(&s)
            || self.gfx.hide.contains(&s)
            || self.range_hides(s)
        {
            return false;
        }
        match &self.temp {
            Temp::Off => true,
            Temp::Hide(h) => !h.contains(&s),
            Temp::Isolate(k) => k.contains(&s),
        }
    }

    /// Whether an element is visible; an opening only with a visible host.
    pub fn visible(&self, ed: &Editor, s: Sel) -> bool {
        self.visible_hosted(ed, s, &|id| ed.opening(id).map(|o| o.wall))
    }

    /// Why `s` is not drawn: the catalog key of the words for it, and the command that brings it
    /// back where one does. `None`: it is visible.
    pub(crate) fn hidden_why(&self, ed: &Editor, s: Sel, three_d: bool) -> Option<(&'static str, Option<&'static str>)> {
        if self.visible(ed, s) {
            return None;
        }
        // a door or window is also hidden with its wall
        let host = match s {
            Sel::Opening(id) => ed.opening(id).map(|o| Sel::Wall(o.wall)),
            _ => None,
        };
        let any = |f: &dyn Fn(Sel) -> bool| f(s) || host.is_some_and(f);
        Some(if any(&|x| self.phase.hide.contains(&x)) {
            ("why.phase", None)
        } else if any(&|x| self.gfx.by_hand.contains(&x)) {
            ("iso.apply", Some("mod.reveal"))
        } else if any(&|x| self.gfx.hide.contains(&x)) {
            ("cmd.view.filters.short", Some("view.filters"))
        } else if !three_d && any(&|x| self.range_hides(x)) {
            ("view_range.range", None)
        } else if any(&|x| self.hidden.contains(&x)) {
            ("iso.apply", Some("mod.reveal"))
        } else if three_d && any(&|x| self.range_hides(x)) {
            // the range of a plan hides nothing in 3D
            return None;
        } else {
            ("iso.hide", Some("mod.reveal"))
        })
    }

    /// [`Self::visible`] with the caller's table of opening hosts: over a whole level the
    /// search per opening is quadratic.
    pub fn visible_hosted(&self, ed: &Editor, s: Sel, host_of: &dyn Fn(i64) -> Option<i64>) -> bool {
        match s {
            Sel::Opening(id) => {
                let host = host_of(id).map(Sel::Wall);
                let host_ok = host.is_none_or(|h| self.base(h));
                let own = match &self.temp {
                    Temp::Isolate(k) => k.contains(&s) || host.is_some_and(|h| k.contains(&h)),
                    _ => self.base(s),
                };
                host_ok
                    && own
                    && !self.hidden.contains(&s)
                    && !self.phase.hide.contains(&s)
                    && !self.gfx.hide.contains(&s)
                    && !self.range_hides(s)
            }
            Sel::Panel(id, _) => {
                let wall = Sel::Curtain(id);
                match &self.temp {
                    // one panel alone, or with its whole wall
                    Temp::Isolate(k) => {
                        (k.contains(&s) || k.contains(&wall))
                            && ![s, wall].iter().any(|x| {
                                self.hidden.contains(x)
                                    || self.phase.hide.contains(x)
                                    || self.gfx.hide.contains(x)
                                    || self.range_hides(*x)
                            })
                    }
                    _ => self.base(wall) && self.base(s),
                }
            }
            // the family in a door or window shows with its opening
            Sel::Comp(id) if ed.fills.contains_key(&id) => {
                let with = self.visible_hosted(ed, Sel::Opening(ed.fills[&id]), host_of);
                match &self.temp {
                    Temp::Isolate(k) => k.contains(&s) || with,
                    _ => with && self.base(s),
                }
            }
            // an analytical line shows with the element it stands for
            Sel::Ext(crate::scene_ids::EXT_ANALYTICAL, id) => {
                let Some(host) = crate::rebar_scene::an_host(id) else {
                    return self.base(s);
                };
                match &self.temp {
                    Temp::Isolate(k) => (k.contains(&s) || k.contains(&host)) && ![s, host].iter().any(|x| self.lasting_hides(*x)),
                    _ => self.base(host) && self.base(s),
                }
            }
            _ => self.base(s),
        }
    }

    /// Hidden for good, or by the phase, the graphics or the range of the view.
    fn lasting_hides(&self, s: Sel) -> bool {
        self.hidden.contains(&s) || self.phase.hide.contains(&s) || self.gfx.hide.contains(&s) || self.range_hides(s)
    }

    /// Whether a section draws an element: some kinds are hidden as a selection or as a part.
    fn drawn_visible(&self, ed: &Editor, table: &str, id: i64) -> bool {
        let sel = crate::section_view::sel_of(table, id).is_none_or(|s| self.visible(ed, s));
        let part = match crate::elem::by_table(table).map(|f| f.grips) {
            Some(crate::elem::Cap::Yes(k)) => (k, id),
            _ => return sel,
        };
        match &self.temp {
            Temp::Isolate(_) => sel || self.part_visible(part),
            _ => sel && self.part_visible(part),
        }
    }

    pub fn hide(&mut self, sel: &[Sel]) {
        self.hide_parts(sel, &[]);
    }

    /// Hide the selection and elements without `Sel` (plan grips in focus).
    pub fn hide_parts(&mut self, sel: &[Sel], parts: &[Part]) {
        if sel.is_empty() && parts.is_empty() {
            return;
        }
        match &mut self.temp {
            Temp::Hide(h) => {
                h.extend(sel.iter().copied());
                self.parts.extend(parts.iter().copied());
            }
            t => {
                *t = Temp::Hide(sel.iter().copied().collect());
                self.parts = parts.iter().copied().collect();
                self.links = Default::default();
            }
        }
    }

    pub fn isolate(&mut self, ed: &Editor, sel: &[Sel]) {
        self.isolate_parts(ed, sel, &[]);
    }

    /// Isolate the selection together with elements without `Sel`.
    pub fn isolate_parts(&mut self, ed: &Editor, sel: &[Sel], parts: &[Part]) {
        if sel.is_empty() && parts.is_empty() {
            return;
        }
        self.parts = parts.iter().copied().collect();
        self.links = Default::default();
        let mut k: HashSet<Sel> = sel.iter().copied().collect();
        // an isolated opening pulls its host along
        for s in sel {
            if let Sel::Opening(id) = s {
                if let Some(o) = ed.opening(*id) {
                    k.insert(Sel::Wall(o.wall));
                }
            }
        }
        self.temp = Temp::Isolate(k);
    }

    /// HR / the X on the banner: the temporary mode is cleared.
    pub fn reset(&mut self) {
        self.temp = Temp::Off;
        self.parts.clear();
        self.links = Default::default();
    }

    /// Elements were hidden for good ("Apply to view").
    pub fn kept_hidden(&self) -> bool {
        !self.hidden.is_empty() || !self.hidden_parts.is_empty() || !self.hidden_links.is_empty()
    }

    /// "Reveal hidden": ends the temporary mode; without one, shows what was hidden for good.
    pub fn reveal(&mut self) {
        if self.temp_on() {
            self.reset();
            return;
        }
        self.hidden.clear();
        self.hidden_parts.clear();
        self.hidden_links = Default::default();
    }

    /// "Apply to view" in the view `view`: what the temporary mode hides is saved with it in the
    /// project, one undo step. Linked elements have no row and stay for the session.
    pub fn keep_in_view(&mut self, ed: &mut Editor, view: ViewKey) {
        // the temporary set names elements of other levels, which the list of this one lacks
        let named = match &self.temp {
            Temp::Hide(h) => h.clone(),
            _ => HashSet::new(),
        };
        let (was, was_parts) = (self.hidden.clone(), self.hidden_parts.clone());
        self.apply(ed);
        let new: HashSet<Sel> = self.hidden.difference(&was).copied().chain(named).collect();
        let new_parts: Vec<Part> = self.hidden_parts.difference(&was_parts).copied().collect();
        (self.hidden, self.hidden_parts) = (was, was_parts);
        let mut rows = vec![];
        for s in new {
            match row_of(s) {
                Some(r) => rows.push(r),
                None => {
                    self.hidden.insert(s);
                }
            }
        }
        for p in new_parts {
            match crate::view_gfx_ui::kind_table(p.0) {
                Some(t) => rows.push((t.to_string(), p.1)),
                None => {
                    self.hidden_parts.insert(p);
                }
            }
        }
        if rows.is_empty() {
            return;
        }
        let f = move |m: &mut ddc_model::Model| m.hide_in_view(view, &rows).map(|_| ());
        if let Err(e) = ed.run_op(OpFn(Arc::new(f))) {
            ed.status = Some(e.in_words());
        }
    }

    /// "Reveal hidden": ends the temporary mode; without one, shows everything hidden in `view`.
    pub fn show_all(&mut self, ed: &mut Editor, view: ViewKey) {
        let temporary = self.temp_on();
        self.reveal();
        if temporary || ed.model.view_hidden(view).map_or(true, |h| h.is_empty()) {
            return;
        }
        let f = move |m: &mut ddc_model::Model| m.show_in_view(view).map(|_| ());
        if let Err(e) = ed.run_op(OpFn(Arc::new(f))) {
            ed.status = Some(e.in_words());
        }
    }

    /// "Apply to view": everything now hidden temporarily becomes permanently hidden.
    pub fn apply(&mut self, ed: &Editor) {
        let hosts = hosts(ed);
        let gone: Vec<Sel> = crate::selection::all(ed)
            .into_iter()
            // what a phase, a category or the view range hides is theirs, not the person's
            .filter(|&s| !self.visible_hosted(ed, s, &|id| hosts.get(&id).copied()) && !self.by_view(ed, s))
            .collect();
        self.hidden.extend(gone);
        // hidden elements without `Sel` become permanent; isolation does not list them
        if matches!(self.temp, Temp::Hide(_)) {
            self.hidden_parts.extend(self.parts.drain());
            Arc::make_mut(&mut self.hidden_links).extend(self.links.iter().copied());
        }
        self.parts.clear();
        self.links = Default::default();
        self.temp = Temp::Off;
    }

    /// Hidden by the view's own settings; a door or window also with its host wall.
    fn by_view(&self, ed: &Editor, s: Sel) -> bool {
        if self.phase.hide.contains(&s) || self.gfx.hide.contains(&s) || self.range_hides(s) {
            return true;
        }
        match s {
            Sel::Opening(id) => ed.opening(id).is_some_and(|o| self.by_view(ed, Sel::Wall(o.wall))),
            Sel::Comp(id) => ed.fills.get(&id).is_some_and(|&o| self.by_view(ed, Sel::Opening(o))),
            Sel::Ext(crate::scene_ids::EXT_ANALYTICAL, id) => crate::rebar_scene::an_host(id).is_some_and(|h| self.by_view(ed, h)),
            _ => false,
        }
    }

    /// Removes hidden elements from the editor lists for the frame (drawing and picking do not
    /// see them); [`Vis::restore`] returns the lists if the model was not re-read during the frame.
    pub fn stash(&self, ed: &mut Editor) -> Option<Stash> {
        if !self.any() {
            return None;
        }
        let m = self.masks(ed);
        Some(Self::apply_masks(ed, &m))
    }

    /// Same, but visibility masks are computed only when `key` changes (O(n) per edit or
    /// hide change, not per frame); moving the lists out for the frame stays per frame.
    pub fn stash_cached<K: PartialEq + Copy>(
        &self,
        ed: &mut Editor,
        key: K,
        cache: &mut MaskCache<K>,
    ) -> Option<Stash> {
        if !self.any() {
            return None;
        }
        let lens = [
            ed.walls.len(),
            ed.openings.len(),
            ed.slabs.len(),
            ed.rooms.len(),
            ed.curtains.len(),
            ed.curtain_lines.len(),
            ed.tags.len(),
        ];
        let fresh = cache
            .0
            .as_ref()
            .is_some_and(|(k, l, _)| *k == key && *l == lens);
        if !fresh {
            cache.0 = Some((key, lens, self.masks(ed)));
            cache.1 += 1;
        }
        let m = &cache.0.as_ref()?.2;
        Some(Self::apply_masks(ed, m))
    }

    fn masks(&self, ed: &Editor) -> Masks {
        let hosts = hosts(ed);
        let keep = |s: Sel| self.visible_hosted(ed, s, &|id| hosts.get(&id).copied());
        Masks {
            wk: ed.walls.iter().map(|w| keep(Sel::Wall(w.id))).collect(),
            ok: ed
                .openings
                .iter()
                .map(|o| keep(Sel::Opening(o.id)))
                .collect(),
            sk: ed.slabs.iter().map(|o| keep(Sel::Slab(o.id))).collect(),
            rk: ed.rooms.iter().map(|o| keep(Sel::Room(o.id))).collect(),
            ck: ed
                .curtains
                .iter()
                .map(|o| keep(Sel::Curtain(o.id)))
                .collect(),
            lk: ed
                .curtain_lines
                .iter()
                .map(|l| keep(Sel::Curtain(l.0)))
                .collect(),
            tk: ed.tags.iter().map(|t| self.drawn_visible(ed, t.spec.host.table(), t.spec.host.id())).collect(),
        }
    }

    fn apply_masks(ed: &mut Editor, m: &Masks) -> Stash {
        let (wk, ok, sk, rk, ck, lk) = (&m.wk, &m.ok, &m.sk, &m.rk, &m.ck, &m.lk);
        fn take<T>(v: &mut Vec<T>, k: &[bool]) -> Vec<(usize, T)> {
            if k.iter().all(|&x| x) {
                return vec![];
            }
            let mut out = vec![];
            for (i, x) in std::mem::take(v).into_iter().enumerate() {
                if k[i] {
                    v.push(x);
                } else {
                    out.push((i, x));
                }
            }
            out
        }
        Stash {
            rev: ed.revision,
            plan: take(&mut ed.plan, wk),
            walls: take(&mut ed.walls, wk),
            openings: take(&mut ed.openings, ok),
            slabs: take(&mut ed.slabs, sk),
            rooms: take(&mut ed.rooms, rk),
            curtains: take(&mut ed.curtains, ck),
            lines: take(&mut ed.curtain_lines, lk),
            tags: take(&mut ed.tags, &m.tk),
        }
    }

    /// 3D: without meshes of hidden elements; with isolation the rest of other levels goes too
    /// (element indices are preserved, so 3D picking is not disturbed).
    pub fn filter_scene(&self, ed: &Editor, sc: ddc_render::Scene) -> ddc_render::Scene {
        self.filter_scene_with(ed, sc, |_| None, &Apart::default())
    }

    /// The same; `other` decides for numbers without `Sel` (parts of `edit3d::scene3d`), None means the
    /// default (visible, except under isolation).
    pub fn filter_scene_with(
        &self,
        ed: &Editor,
        sc: ddc_render::Scene,
        other: impl Fn(u32) -> Option<bool>,
        apart: &Apart,
    ) -> ddc_render::Scene {
        if !self.any() {
            return sc;
        }
        let iso = self.isolating();
        let hosts = hosts(ed);
        let keep = |e: u32| match ed.sel_of_element(e) {
            Some(s) => self.visible_hosted(ed, s, &|id| hosts.get(&id).copied()),
            None => other(e).unwrap_or(!iso),
        };
        // meshes are shared: pointers with ready bounds are selected, vertices are not copied
        let away = crate::scene_ids::is_away;
        let (meshes, boxes): (Vec<_>, Vec<_>) = sc
            .meshes
            .iter()
            .zip(sc.boxes())
            .filter(|(m, _)| match m.element {
                e if away(e) => iso == apart.bodies.contains(&(Arc::as_ptr(m) as usize)),
                e => keep(e),
            })
            .map(|(m, b)| (m.clone(), *b))
            .unzip();
        let inst = sc
            .instanced
            .iter()
            .filter_map(|g| {
                if apart.placed.is_empty() {
                    return ddc_view::visible::group(g, &keep);
                }
                let shown = |i: &&ddc_render::Inst| match i.element {
                    e if away(e) => iso == apart.placed.contains(&Apart::place(&i.m)),
                    e => keep(e),
                };
                let inst: Vec<_> = g.inst.iter().filter(shown).copied().collect();
                match inst.len() {
                    0 => None,
                    n if n == g.inst.len() => Some(g.clone()),
                    _ => Some(ddc_render::Instanced { inst: Arc::new(inst), ..g.clone() }),
                }
            })
            .collect();
        ddc_render::Scene::from_parts(meshes, boxes).with_instanced(inst)
    }

    /// Section/elevation: without cuts and edges of hidden elements (axes and levels stay).
    pub fn filter_drawing(&self, ed: &Editor, d: &mut ddc_model::PlanView) {
        if !self.any() {
            return;
        }
        // what plan graphics hide does not concern a section: it has its own view graphics
        if !self.gfx.hide.is_empty() || !self.gfx.hide_parts.is_empty() || self.range.is_some() {
            let mut own = self.clone();
            own.gfx = Default::default();
            own.range = None;
            return own.filter_drawing(ed, d);
        }
        d.prims.retain(|q| {
            match q {
                ddc_model::ViewPrim::SectionCut { table, element, .. }
                | ddc_model::ViewPrim::Edge { table, element, .. } => self.drawn_visible(ed, table, *element),
                ddc_model::ViewPrim::Tag { tag } => self.drawn_visible(ed, tag.spec.host.table(), tag.spec.host.id()),
                _ => true,
            }
        });
    }

    pub fn restore(ed: &mut Editor, s: Option<Stash>) {
        let Some(s) = s else { return };
        if ed.revision != s.rev {
            return; // reload already returned the full lists
        }
        fn put<T>(v: &mut Vec<T>, gone: Vec<(usize, T)>) {
            for (i, x) in gone {
                v.insert(i.min(v.len()), x);
            }
        }
        put(&mut ed.walls, s.walls);
        put(&mut ed.plan, s.plan);
        put(&mut ed.openings, s.openings);
        put(&mut ed.slabs, s.slabs);
        put(&mut ed.rooms, s.rooms);
        put(&mut ed.curtains, s.curtains);
        put(&mut ed.curtain_lines, s.lines);
        put(&mut ed.tags, s.tags);
    }
}

/// Host wall of every opening, for [`Vis::visible_hosted`] over many elements.
/// Wall of every opening a family fills, on all levels.
pub(crate) fn walls_of_fills(ed: &Editor) -> HashMap<i64, i64> {
    if ed.fills.is_empty() {
        return HashMap::new();
    }
    let sql = "SELECT id, wall FROM opening WHERE id IN (SELECT opening FROM opening_comp)";
    let rows = ed.model.sql().prepare_cached(sql).and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect());
    rows.unwrap_or_default()
}

fn hosts(ed: &Editor) -> HashMap<i64, i64> {
    ed.openings.iter().map(|o| (o.id, o.wall)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modify_tools::tests::walls;

    #[test]
    fn hide_isolate_reset_apply() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))],
        );
        let (a, b) = (Sel::Wall(ed.walls[0].id), Sel::Wall(ed.walls[1].id));
        let mut v = Vis::default();
        v.hide(&[a]);
        assert!(!v.visible(&ed, a) && v.visible(&ed, b));
        let st = v.stash(&mut ed);
        assert_eq!(ed.walls.len(), 1);
        Vis::restore(&mut ed, st);
        assert_eq!(ed.walls.len(), 2);
        v.isolate(&ed, &[a]);
        assert!(v.visible(&ed, a) && !v.visible(&ed, b));
        v.reset();
        assert!(v.visible(&ed, b) && !v.temp_on());
        v.hide(&[b]);
        v.apply(&ed);
        assert!(!v.temp_on() && !v.visible(&ed, b) && v.visible(&ed, a));
    }

    #[test]
    fn what_apply_to_view_hides_is_saved_for_that_view_alone() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))],
        );
        let (a, b) = (ed.walls[0].id, ed.walls[1].id);
        let plan = ViewKey::Plan(ed.level);
        let mut v = Vis::default();
        v.hide(&[Sel::Wall(b)]);
        v.keep_in_view(&mut ed, plan);
        assert!(!v.temp_on() && v.hidden.is_empty());
        assert_eq!(ed.model.view_hidden(plan).unwrap(), [("wall".to_string(), b)]);
        assert!(ed.model.view_hidden(ViewKey::ThreeD).unwrap().is_empty());
        let layer = crate::view_gfx_ui::layer(&ed, plan);
        assert!(layer.hide.contains(&Sel::Wall(b)) && !layer.hide.contains(&Sel::Wall(a)));
        assert!(!crate::view_gfx_ui::layer(&ed, ViewKey::ThreeD).hide.contains(&Sel::Wall(b)));
        let drawn = Vis { gfx: layer, ..v.clone() };
        let why = drawn.hidden_why(&ed, Sel::Wall(b), false);
        assert_eq!(why, Some(("iso.apply", Some("mod.reveal"))), "the graphics window does not bring it back");
        ed.undo();
        assert!(ed.model.view_hidden(plan).unwrap().is_empty());
        v.hide(&[Sel::Wall(a)]);
        v.keep_in_view(&mut ed, plan);
        v.show_all(&mut ed, plan);
        assert!(ed.model.view_hidden(plan).unwrap().is_empty());
    }

    /// Two walls with a door each, the first wall hidden by `by`: "Apply to view" of a
    /// temporary hide of the second stores that one, not the first wall's door.
    fn apply_beside(by: impl Fn(&mut Vis, Sel)) {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))],
        );
        let (a, b) = (ed.walls[0].id, ed.walls[1].id);
        let door = ddc_model::OpeningSpec {
            along: 1.0,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
            kind: "door".into(),
        };
        let under = ed.model.add_opening(a, &door).unwrap();
        let by_hand = ed.model.add_opening(b, &door).unwrap();
        ed.reload().unwrap();
        let mut v = Vis::default();
        by(&mut v, Sel::Wall(a));
        v.hide(&[Sel::Opening(by_hand)]);
        v.apply(&ed);
        assert!(!v.hidden.contains(&Sel::Opening(under)) && !v.hidden.contains(&Sel::Wall(a)));
        assert!(v.hidden.contains(&Sel::Opening(by_hand)));
    }

    #[test]
    fn apply_to_view_leaves_a_door_of_a_wall_the_phase_hides() {
        apply_beside(|v, wall| {
            v.phase.hide.insert(wall);
        });
    }

    #[test]
    fn apply_to_view_leaves_a_door_of_a_wall_a_graphics_filter_hides() {
        apply_beside(|v, wall| {
            Arc::make_mut(&mut v.gfx).hide.insert(wall);
        });
    }

    #[test]
    fn apply_to_view_leaves_a_door_of_a_wall_outside_the_view_range() {
        apply_beside(|v, wall| {
            let mut r = crate::range_layer::RangeLayer::default();
            r.hide.insert(wall);
            v.range = Some(Arc::new(r));
        });
    }

    #[test]
    fn a_temporary_hide_names_its_annotations() {
        let mut v = Vis::default();
        v.hide(&[Sel::Anno(4), Sel::Wall(1)]);
        assert_eq!(v.hidden_annos().into_iter().collect::<Vec<_>>(), [4]);
        v.reset();
        assert!(v.hidden_annos().is_empty());
    }

    #[test]
    fn a_stored_name_gives_back_its_element() {
        for s in [
            Sel::Wall(1),
            Sel::Opening(2),
            Sel::Curtain(3),
            Sel::Panel(3, 4),
            Sel::Slab(5),
            Sel::Room(6),
            Sel::Mep(7),
            Sel::Comp(8),
            Sel::Mass(9),
            Sel::Anno(10),
            Sel::Ext(crate::scene_ids::EXT_SOLID, 11),
            Sel::Ext(crate::scene_ids::EXT_TOPO, 12),
            Sel::Ext(crate::scene_ids::EXT_REBAR, 13),
            Sel::Ext(crate::scene_ids::EXT_FREEFORM, 14),
            Sel::Body(crate::editor::bodies::BodyKind::from_table("col").unwrap(), 15),
        ] {
            let (t, id) = row_of(s).unwrap();
            assert_eq!(sel_of_row(&t, id), Some(s), "{t}");
        }
    }

    #[test]
    fn a_tag_goes_and_comes_back_with_its_element() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let w = ed.walls[0].id;
        ed.model.tag_element(ed.level, ddc_model::TagHost::Wall(w), false).unwrap();
        ed.reload().unwrap();
        assert_eq!(ed.tags.len(), 1);
        let mut v = Vis::default();
        v.hide(&[Sel::Wall(w)]);
        let st = v.stash(&mut ed);
        assert!(ed.tags.is_empty(), "the tag of a hidden wall stays");
        Vis::restore(&mut ed, st);
        assert_eq!(ed.tags.len(), 1);
    }

    #[test]
    fn isolation_filters_3d_scene() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))],
        );
        let a = Sel::Wall(ed.walls[0].id);
        let full = ed.scene_all();
        let n = full.meshes.len();
        let mut v = Vis::default();
        v.isolate(&ed, &[a]);
        let sc = ed.scene_all();
        let sc = v.filter_scene(&ed, sc);
        assert!(!sc.meshes.is_empty() && sc.meshes.len() < n);
        assert!(sc
            .meshes
            .iter()
            .all(|m| ed.sel_of_element(m.element) == Some(a)));
        v.reset();
        let sc = ed.scene_all();
        assert_eq!(v.filter_scene(&ed, sc).meshes.len(), n);
    }

    #[test]
    fn a_section_hides_and_isolates_kinds_selected_or_hidden_as_parts() {
        use crate::grips::Kind;
        let ed = Editor::new_in_memory().unwrap();
        let roof = crate::section_view::sel_of("roof", 8).unwrap();
        let shown = |v: &Vis| (v.drawn_visible(&ed, "roof", 8), v.drawn_visible(&ed, "wall", 3));
        let mut v = Vis::default();
        assert_eq!(shown(&v), (true, true));
        v.hide(&[roof]);
        assert_eq!(shown(&v), (false, true));
        v.reset();
        v.hide_parts(&[], &[(Kind::Roof, 8)]);
        assert_eq!(shown(&v), (false, true));
        for (s, p) in [(vec![roof], vec![]), (vec![], vec![(Kind::Roof, 8)])] {
            v.reset();
            v.isolate_parts(&ed, &s, &p);
            assert_eq!(shown(&v), (true, false));
        }
    }

    #[test]
    fn parts_hidden_by_plan_graphics_stay_in_a_section() {
        use crate::grips::Kind;
        use ddc_model::{LineClass, PlanView, ViewPrim};
        let ed = Editor::new_in_memory().unwrap();
        let drawn = |v: &Vis| -> Vec<(String, i64)> {
            let edge = |table: &'static str, element| ViewPrim::Edge {
                table,
                element,
                class: LineClass::Projection,
                a: (0.0, 0.0),
                b: (1.0, 0.0),
            };
            let prims = vec![edge("roof", 8), edge("col", 5), edge("wall", 3)];
            let mut d = PlanView { prims, bbox: [0.0; 4], dims: None };
            v.filter_drawing(&ed, &mut d);
            let of = |q: &ViewPrim| match q {
                ViewPrim::Edge { table, element, .. } => Some((table.to_string(), *element)),
                _ => None,
            };
            d.prims.iter().filter_map(of).collect()
        };
        let all = vec![("roof".to_string(), 8), ("col".to_string(), 5), ("wall".to_string(), 3)];
        // only parts are in the layer: no wall, door or room is hidden with them
        let mut gfx = crate::view_gfx_ui::GfxLayer::default();
        gfx.hide_parts.extend([(Kind::Roof, 8), (Kind::Column, 5)]);
        let mut v = Vis { gfx: std::sync::Arc::new(gfx), ..Vis::default() };
        assert!(!v.part_visible((Kind::Roof, 8)), "the plan does not show it");
        assert_eq!(drawn(&v), all);
        // what is hidden by hand stays hidden in the section, with and without plan graphics
        v.hide_parts(&[], &[(Kind::Roof, 8)]);
        assert_eq!(drawn(&v), all[1..]);
        v.gfx = Default::default();
        assert_eq!(drawn(&v), all[1..]);
    }

    #[test]
    fn parts_without_sel_hide_isolate_and_apply() {
        use crate::grips::Kind;
        let ed = Editor::new_in_memory().unwrap();
        let col = (Kind::Column, 7);
        let roof = (Kind::Roof, 8);
        let mut v = Vis::default();
        v.hide_parts(&[], &[col]);
        assert!(v.any() && !v.part_visible(col) && v.part_visible(roof));
        let k = v.key();
        v.hide_parts(&[], &[roof]);
        assert_ne!(v.key(), k, "a second hide changes the scene key");
        v.isolate_parts(&ed, &[], &[col]);
        assert!(v.part_visible(col) && !v.part_visible(roof));
        v.reset();
        assert!(v.part_visible(roof) && !v.any());
        v.hide_parts(&[], &[roof]);
        v.apply(&ed);
        assert!(!v.temp_on() && !v.part_visible(roof) && v.part_visible(col) && v.any());
    }
}

#[cfg(test)]
mod hidden_mark_tests {
    use super::*;

    #[test]
    fn the_hidden_list_is_read_once_while_nothing_changes() {
        let mut ed = Editor::new_in_memory().unwrap();
        let view = ViewKey::Plan(ed.level);
        ed.model.hide_in_view(view, &[("wall".to_string(), 1)]).unwrap();
        ed.model.keep_reads();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut vis = Vis::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let ran = ddc_model::perf::scoped(|| {
            for _ in 0..3 {
                let _ = ctx.run(Default::default(), |ctx| hidden_mark(ctx, rect, &mut ed, &mut vis, view));
            }
        });
        let reads = ran.1.iter().find(|p| p.name == "model.view_hidden").map_or(0, |p| p.calls);
        assert_eq!(reads, 1);
    }
}
