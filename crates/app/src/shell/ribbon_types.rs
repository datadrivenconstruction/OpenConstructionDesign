// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type lists in the caret menus of the tools that place a type or a family, all read from the
//! project: the last used first, layers, sections and families with a small picture.
use super::panels::{browser, type_dialog::Fam, type_library, with_type_dialog};
use super::EditorApp;
use crate::fam_pick::{self, Scope};
use crate::tools::project_types::{self, ProjectType, Size};
use crate::tools::{self, mep, Kind};
use crate::units::display_length_lang;
use ddc_model::{TypeKind, TypeRef};
use ddc_ui::widgets::ribbon::{Look, TypeChoice, LIBRARY_ROW, LOAD_ROW, NEW_ROW};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// Rows of types the project does not have yet: the tool's own sizes and the country's library,
/// by their place in the list. They stand clear of project ids and of held library families.
const OWN_ROW: i64 = i64::MIN + 1_000;
const COUNTRY_ROW: i64 = i64::MIN + 1_000_000;
/// Families outside the project the menu of a tool for every category shows; the rest is behind "Whole library".
const LIBRARY_MAX: usize = 40;

/// What the caret menu of a command lists.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Wall,
    /// Families; the tool of a door or window is no model tool.
    Families(Scope, Option<Kind>),
    /// Systems a run is drawn into.
    Systems(Kind),
    Types(Kind),
}

fn source(cmd: &str) -> Option<Source> {
    match cmd {
        "arch.wall" => return Some(Source::Wall),
        "arch.door" => return Some(Source::Families(Scope::Door, None)),
        "arch.window" => return Some(Source::Families(Scope::Window, None)),
        _ => {}
    }
    let kind = Kind::of_command(cmd)?;
    if let Some(scope) = tools::family_scope(kind) {
        return Some(Source::Families(scope, Some(kind)));
    }
    match kind {
        Kind::Duct | Kind::Pipe | Kind::Tray | Kind::Conduit => Some(Source::Systems(kind)),
        _ => kind.table().map(|_| Source::Types(kind)),
    }
}

fn opening_name(scope: Scope) -> &'static str {
    if scope == Scope::Door { "door" } else { "window" }
}

/// Puts the families last placed first, the types of one family together, families the project
/// does not have last.
fn last_used_first(items: &[fam_pick::Item], used: &HashMap<i64, i64>, library_max: usize) -> Vec<fam_pick::Item> {
    let rank = |it: &fam_pick::Item| match it.type_id {
        Some(t) => used.get(&t).map_or((1, 0), |e| (0, -e)),
        None => (2, 0),
    };
    let mut best: HashMap<&str, (i32, i64)> = HashMap::new();
    for it in items {
        let r = rank(it);
        best.entry(&it.family).and_modify(|b| *b = (*b).min(r)).or_insert(r);
    }
    let mut out: Vec<&fam_pick::Item> = items.iter().collect();
    // families never placed keep the order of the list
    let place: HashMap<&str, usize> = items.iter().enumerate().rev().map(|(i, it)| (it.family.as_str(), i)).collect();
    out.sort_by_key(|it| (best[it.family.as_str()], place[it.family.as_str()], rank(it)));
    let known = out.iter().filter(|it| it.type_id.is_some()).count();
    out.into_iter().take(known.saturating_add(library_max)).cloned().collect()
}

/// All the rows of an open menu depend on: while it stays the same, so do they.
#[derive(Clone, Debug, PartialEq)]
struct RowsKey {
    cmd: String,
    at: ((u64, u64), usize),
    look: (ddc_ui::Lang, crate::units::Units, ddc_ui::Mode),
    chosen: (Option<tools::project_types::Pick>, Option<i64>, usize, Option<i64>),
}

thread_local!(static ROWS: RefCell<Option<RowsKey>> = const { RefCell::new(None) });

impl EditorApp {
    fn rows_key(&self, cmd: &str) -> RowsKey {
        let tool = self.ed.model_tool();
        RowsKey {
            cmd: cmd.to_string(),
            at: (self.ed.cache_key(), std::ptr::from_ref(self.ed.model.sql()) as usize),
            look: (self.sh.cat.lang, self.ed.tool.units, self.sh.theme.mode),
            chosen: (
                tool.map(|a| a.pick()),
                tool.and_then(|a| a.mep.system),
                self.ed.current_type,
                self.ed.otool.ty.like,
            ),
        }
    }

    /// Refreshes the list of the caret menu that is open; one more frame draws it.
    pub(super) fn ribbon_types_sync(&mut self, ctx: &egui::Context) {
        let Some(cmd) = self.sh.ribbon.want_types.take() else {
            ROWS.with(|r| r.take());
            return;
        };
        let key = self.rows_key(&cmd);
        if ROWS.with(|r| r.borrow().as_ref() == Some(&key)) {
            return;
        }
        let waits = Cell::new(false);
        let items = self.rows_of(ctx, &cmd, &waits);
        // a list whose pictures are still being drawn is made again on the next frame
        ROWS.with(|r| r.replace((!waits.get()).then_some(key)));
        let sig = |v: &[TypeChoice]| -> Vec<(i64, String, String, bool, bool)> {
            let drawn = |t: &TypeChoice| matches!(t.look, Look::Thumb { .. });
            v.iter().map(|t| (t.id, t.name.clone(), t.detail.clone(), t.current, drawn(t))).collect()
        };
        let same = self.sh.ribbon.types.get(&cmd).is_some_and(|old| sig(old) == sig(&items));
        self.sh.ribbon.types.insert(cmd, items);
        if !same {
            ctx.request_repaint();
        }
    }

    /// The types `cmd` offers, with the preview of each, then the rows to load and to start one.
    #[cfg(test)]
    pub(crate) fn type_choices(&self, ctx: &egui::Context, cmd: &str) -> Vec<TypeChoice> {
        self.rows_of(ctx, cmd, &Cell::new(false))
    }

    /// `waits`: set when a picture is not drawn yet.
    fn rows_of(&self, ctx: &egui::Context, cmd: &str, waits: &Cell<bool>) -> Vec<TypeChoice> {
        let (mut out, load, new) = match source(cmd) {
            None => return vec![],
            Some(Source::Wall) => (self.wall_rows(), Some("wall_type.lib.import"), "wall_type.swap.to"),
            Some(Source::Families(scope, kind)) => {
                (self.family_rows(ctx, scope, kind, waits), Some("cmd.mgr.load"), "cmd.mgr.family_new")
            }
            Some(Source::Systems(kind)) => (self.system_rows(kind), None, "mep.browser.new"),
            Some(Source::Types(kind)) => (self.type_rows(kind), None, "wall_type.swap.to"),
        };
        let tail = [load.map(|k| (LOAD_ROW, k)), Some((NEW_ROW, new))];
        out.extend(tail.into_iter().flatten().map(|(id, k)| self.plain_row(id, self.sh.cat.t(k))));
        out
    }

    fn plain_row(&self, id: i64, name: String) -> TypeChoice {
        TypeChoice { id, name, detail: String::new(), look: Look::Text, current: false }
    }

    fn len_text(&self, m: f64) -> String {
        display_length_lang(m, self.ed.tool.units, self.sh.cat.lang)
    }

    /// Swatch and `300 mm · 3 layers` of a layered type.
    fn layers_of(&self, bands: &[(String, f64)]) -> (Look, String) {
        if bands.is_empty() {
            return (Look::Text, String::new());
        }
        let n = self.sh.cat.plural("type_pick.pick.layers", bands.len() as u64);
        let thick = self.len_text(bands.iter().map(|b| b.1).sum());
        let look = Look::Layers(bands.iter().map(|(m, w)| (self.mat_color(m), *w as f32)).collect());
        (look, format!("{thick} \u{b7} {n}"))
    }

    fn wall_rows(&self) -> Vec<TypeChoice> {
        let cur = self.ed.types.get(self.ed.current_type).map(|t| t.id);
        let used = project_types::newest_in(&self.ed, "wall");
        let mut types: Vec<_> = self.ed.types.iter().collect();
        types.sort_by_key(|t| used.get(&t.id).map_or((1, 0), |e| (0, -e)));
        types
            .into_iter()
            .map(|t| {
                let bands = self.ed.model.type_swatch(TypeKind::Wall, t.id).unwrap_or_default();
                let n = self.sh.cat.plural("type_pick.pick.layers", t.layers.len() as u64);
                TypeChoice {
                    id: t.id,
                    name: t.name.clone(),
                    detail: format!("{} \u{b7} {n}", self.len_text(t.thickness())),
                    look: self.layers_of(&bands).0,
                    current: cur == Some(t.id),
                }
            })
            .collect()
    }

    fn family_items(&self, scope: Scope) -> Vec<fam_pick::Item> {
        let all = fam_pick::list(&self.ed.model, self.ed.cache_key(), scope);
        let max = if scope == Scope::All { LIBRARY_MAX } else { usize::MAX };
        last_used_first(&all, &project_types::newest_in(&self.ed, "comp"), max)
    }

    fn family_rows(
        &self,
        ctx: &egui::Context,
        scope: Scope,
        kind: Option<Kind>,
        waits: &Cell<bool>,
    ) -> Vec<TypeChoice> {
        let (lang, units) = (self.sh.cat.lang, self.ed.tool.units);
        let ty = &self.ed.otool.ty;
        let opening = (kind.is_none() && ty.kind.model_name() == opening_name(scope)).then_some(ty.like).flatten();
        let label = kind.and_then(|k| self.chosen(k));
        let items = self.family_items(scope);
        let mut out: Vec<TypeChoice> = items
            .iter()
            .map(|it| {
                let (id, size) = (fam_pick::id_of(it), it.size_text(units, lang));
                let away = it.type_id.is_none().then(|| self.sh.cat.t("fam_pick.not_loaded"));
                let picture = fam_pick::pixels(ctx, it);
                waits.set(waits.get() || picture.is_none());
                let detail = [Some(size.clone()).filter(|s| !s.is_empty()), away].into_iter().flatten();
                TypeChoice {
                    id,
                    name: it.menu_name(lang),
                    detail: detail.collect::<Vec<_>>().join(" \u{b7} "),
                    look: match picture.flatten() {
                        Some(rgba) => Look::Thumb {
                            key: format!("{}:{}:{size}", it.family, it.ty),
                            px: fam_pick::THUMB_PX,
                            rgba,
                        },
                        None => Look::Text,
                    },
                    current: match kind {
                        None => opening == Some(id),
                        Some(_) => label.as_deref() == Some(it.label().as_str()),
                    },
                }
            })
            .collect();
        out.push(self.plain_row(LIBRARY_ROW, self.sh.cat.t("fam_pick.whole")));
        out
    }

    fn system_rows(&self, kind: Kind) -> Vec<TypeChoice> {
        let mut all = mep::fitting_systems(&self.ed, kind);
        // the newest run tells the system drawn last
        let mut last: HashMap<i64, i64> = HashMap::new();
        if let Ok(mut st) = self.ed.model.sql().prepare("SELECT system, max(id) FROM mep_run GROUP BY system") {
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
            last = rows.map(|r| r.flatten().collect()).unwrap_or_default();
        }
        all.sort_by_key(|s| last.get(&s.id).map_or((1, s.id), |e| (0, -e)));
        let tool = self.ed.model_tool().filter(|a| a.kind == kind);
        let paper = self.sh.theme.c("canvas.paper");
        let mut out: Vec<TypeChoice> = all
            .iter()
            .map(|s| TypeChoice {
                id: s.id,
                name: s.name.clone(),
                detail: self.sh.cat.t(&format!("mep.kind.{}", s.kind.name())),
                look: Look::Layers(vec![(crate::tools::mep_color::readable_on(s.color, paper), 1.0)]),
                current: tool.is_some_and(|a| a.mep.system == Some(s.id)),
            })
            .collect();
        let own = mep::new_system_name(kind, &self.sh.cat);
        if all.iter().all(|s| s.name != own) {
            out.push(TypeChoice {
                current: tool.is_some_and(|a| a.mep.system.is_none()),
                ..self.plain_row(OWN_ROW, own)
            });
        }
        out
    }

    /// The type name the running tool of `kind` holds.
    fn chosen(&self, kind: Kind) -> Option<String> {
        self.ed.model_tool().filter(|a| a.kind == kind).map(|a| a.type_name().to_string())
    }

    /// The tool's own sizes the project has no type of.
    fn own_sizes(&self, kind: Kind, have: &[ProjectType]) -> Vec<String> {
        let mut own = tools::own_types(&self.ed, kind, &self.sh.cat);
        own.retain(|n| have.iter().all(|t| t.name != *n));
        own
    }

    /// The layered types of the country's library the project does not have.
    fn country_types(&self, kind: Kind, have: &[ProjectType]) -> Vec<(String, Vec<(String, f64)>)> {
        let of = match kind {
            Kind::Floor | Kind::StructSlab => "slab",
            Kind::Roof => "roof",
            _ => return vec![],
        };
        let all = self.ed.model.country_types(of).unwrap_or_default().into_iter();
        all.filter(|t| have.iter().all(|h| h.name != t.name)).map(|t| (t.name, t.layers)).collect()
    }

    fn size_text(&self, size: &Size) -> String {
        let by = |v: &[f64]| v.iter().map(|m| self.len_text(*m)).collect::<Vec<_>>().join(" x ");
        match size {
            Size::None => String::new(),
            Size::Section(s) => {
                let (outer, _) = s.rings();
                let span = |f: fn(&ddc_geom::V2) -> f64| {
                    let (lo, hi) = outer.iter().map(f).fold((f64::MAX, f64::MIN), |b, v| (b.0.min(v), b.1.max(v)));
                    hi - lo
                };
                if outer.is_empty() { String::new() } else { by(&[span(|p| p.x), span(|p| p.y)]) }
            }
            Size::Steps(_, steps) => {
                let h = steps.iter().map(|s| s.2).sum();
                steps.first().map_or(String::new(), |s| by(&[s.0, s.1, h]))
            }
            Size::Raft { thick, .. } => by(&[*thick]),
            Size::Stair { width, .. } | Size::Ramp { width, .. } => by(&[*width]),
            Size::Railing { height } => by(&[*height]),
        }
    }

    fn sized(&self, size: &Size) -> (Look, String) {
        let loops = project_types::outline(size);
        let look = if loops.is_empty() {
            Look::Text
        } else {
            Look::Outline(loops.iter().map(|l| l.iter().map(|p| (p.0 as f32, p.1 as f32)).collect()).collect())
        };
        (look, self.size_text(size))
    }

    fn type_rows(&self, kind: Kind) -> Vec<TypeChoice> {
        let (have, cur) = (project_types::list(&self.ed, kind), self.chosen(kind));
        let away = self.sh.cat.t("fam_pick.not_loaded");
        let on = |n: &str| cur.as_deref() == Some(n);
        let held = self.ed.model_tool().filter(|a| a.kind == kind).and_then(|a| a.pick().id);
        let slab = kind.type_kind() == Some(TypeKind::Slab);
        let mut out: Vec<TypeChoice> = have
            .iter()
            .map(|t| {
                let (look, detail) = if slab {
                    self.layers_of(&self.ed.model.type_swatch(TypeKind::Slab, t.id).unwrap_or_default())
                } else {
                    self.sized(&t.size)
                };
                TypeChoice { id: t.id, name: t.name.clone(), detail, look, current: held == Some(t.id) }
            })
            .collect();
        out.extend((OWN_ROW..).zip(self.own_sizes(kind, &have)).map(|(id, name)| {
            let look = self.sized(&project_types::own_size(kind, &name)).0;
            TypeChoice { id, current: on(&name), name, detail: away.clone(), look }
        }));
        out.extend((COUNTRY_ROW..).zip(self.country_types(kind, &have)).map(|(id, (name, layers))| {
            let (look, size) = self.layers_of(&layers);
            let detail = [size, away.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" \u{b7} ");
            TypeChoice { id, current: on(&name), name, detail, look }
        }));
        out
    }

    fn mat_color(&self, material: &str) -> egui::Color32 {
        let k = crate::section_view::mat_class(material);
        self.sh.theme.c(&format!("canvas.mat.{}", crate::ui_kit::MAT_CLASSES[k]))
    }

    /// Makes row `id` the type the next element of `cmd` takes (after `cmd` started), or runs the
    /// action the row stands for.
    pub(super) fn ribbon_type_apply(&mut self, cmd: &str, id: i64) {
        let Some(src) = source(cmd) else { return };
        match (id, src) {
            (LOAD_ROW, Source::Wall) => type_library::open_import(),
            (LOAD_ROW, _) => {
                self.run("mgr.load");
            }
            (NEW_ROW, Source::Families(..)) => {
                self.run("mgr.family_new");
            }
            (NEW_ROW, Source::Systems(_)) => {
                self.run("mep.browser");
            }
            (NEW_ROW, _) => self.new_type(cmd, src),
            (LIBRARY_ROW, Source::Families(scope, _)) => browser::open_library_on(scope),
            _ => self.take_row(src, id),
        }
    }

    /// Row `id` was picked for `cmd`, which started with nothing selected: the type first, then the
    /// tool places it on `hosts`, what was selected before. A row that is no type leaves them selected.
    pub(super) fn ribbon_type_picked(&mut self, cmd: &str, id: i64, hosts: &[crate::editor::Sel]) {
        self.ribbon_type_apply(cmd, id);
        if ![LOAD_ROW, NEW_ROW, LIBRARY_ROW].contains(&id) {
            crate::tools::structx::place_on(self, hosts);
        } else if self.ed.selection.is_empty() {
            self.ed.selection = hosts.to_vec();
        }
    }

    fn take_row(&mut self, src: Source, id: i64) {
        // what the tool remembers comes back at its start: before the pick, not over it
        crate::quick::defaults::track(self);
        match src {
            Source::Wall => {
                if let Some(i) = self.ed.types.iter().position(|t| t.id == id) {
                    self.ed.current_type = i;
                }
            }
            Source::Families(scope, kind) => {
                let Some(it) = self.family_items(scope).into_iter().find(|it| fam_pick::id_of(it) == id) else { return };
                match kind {
                    None if self.ed.otool.ty.kind.model_name() == opening_name(scope) => {
                        self.ed.pick_family_type(id, it.width, it.height, it.sill);
                    }
                    None => {}
                    Some(k) => {
                        self.take(k, &it.label(), None);
                        if let Some(l) = fam_pick::held(Some(id)) {
                            crate::family_load::warm(&self.ed, &l.family, &l.def);
                        }
                    }
                }
            }
            Source::Systems(kind) => {
                if let Some(a) = self.ed.model_tool_mut().filter(|a| a.kind == kind) {
                    a.mep.system = (id > 0).then_some(id);
                }
            }
            Source::Types(kind) => {
                let have = project_types::list(&self.ed, kind);
                if let Some(t) = have.iter().find(|t| t.id == id) {
                    self.take(kind, &t.name, Some(t.id));
                } else if id >= COUNTRY_ROW {
                    let nth = usize::try_from(id - COUNTRY_ROW).ok();
                    if let Some((name, _)) = nth.and_then(|i| self.country_types(kind, &have).into_iter().nth(i)) {
                        self.take(kind, &name, None);
                    }
                } else if let Some(name) =
                    usize::try_from(id - OWN_ROW).ok().and_then(|i| self.own_sizes(kind, &have).into_iter().nth(i))
                {
                    self.take(kind, &name, None);
                }
            }
        }
    }

    /// The running tool of `kind` takes the type `name`, of the project under `id`, with its size.
    fn take(&mut self, kind: Kind, name: &str, id: Option<i64>) {
        let now = project_types::list(&self.ed, kind);
        if let Some(a) = self.ed.model_tool_mut().filter(|a| a.kind == kind) {
            a.project = now;
            a.take_type(name, id);
            if let Some(note) = a.no_size_note() {
                self.ed.status = Some(note);
            }
        }
    }

    /// A new type like the one in hand, taken by its tool; a type of layers or a section opens in
    /// its editor.
    fn new_type(&mut self, cmd: &str, src: Source) {
        let made = match src {
            Source::Types(kind) => {
                let have = project_types::list(&self.ed, kind);
                let of = self
                    .chosen(kind)
                    .or_else(|| have.first().map(|t| t.name.clone()))
                    .or_else(|| self.own_sizes(kind, &have).into_iter().next())
                    .unwrap_or_else(|| self.sh.cat.t(&format!("tool.{}", kind.key())));
                project_types::add(&mut self.ed, kind, &of)
            }
            _ => match self.ed.types.get(self.ed.current_type).map(|t| t.id) {
                Some(id) => project_types::copy(&mut self.ed, TypeRef::new(TypeKind::Wall, id)),
                None => return,
            },
        };
        let (id, name) = match made {
            Ok(m) => m,
            Err(e) => {
                self.ed.status = Some(e);
                return;
            }
        };
        self.run(cmd);
        self.take_row(src, id);
        let fam = match src {
            Source::Wall => Some(Fam::Wall),
            Source::Types(k) => match k.type_kind() {
                Some(TypeKind::Slab) => Some(Fam::Slab),
                Some(TypeKind::Member) => Some(Fam::Member),
                _ => None,
            },
            _ => None,
        };
        match fam {
            Some(f) => with_type_dialog(&self.ed, f, id),
            None => {
                let note = self.ed.model_tool().and_then(|a| a.no_size_note());
                let made = format!("{}: {name}", self.sh.cat.t("wall_type.swap.to"));
                self.ed.status = Some(note.map_or_else(|| made.clone(), |n| format!("{made}. {n}")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::Lang;

    fn app(lang: Lang) -> EditorApp {
        crate::shot_press::set_screenshot_mode(true);
        let mut a = crate::layout_contract::app_in(lang);
        a.prefs.path = None;
        a
    }

    #[test]
    fn wall_menu_lists_types_with_layer_swatches_in_material_colours() {
        let a = app(Lang::En);
        let ctx = egui::Context::default();
        let items = a.type_choices(&ctx, "arch.wall");
        assert_eq!(items.iter().filter(|t| t.id > 0).count(), a.ed.types.len());
        assert!(!items.is_empty(), "a new project has wall types");
        let layered = items.iter().find(|t| matches!(t.look, Look::Layers(_))).expect("a layered type");
        let Look::Layers(bands) = &layered.look else { unreachable!() };
        let want = a.ed.model.type_swatch(TypeKind::Wall, layered.id).unwrap();
        assert_eq!(bands.len(), want.len());
        for ((c, w), (m, t)) in bands.iter().zip(&want) {
            assert_eq!(*c, a.mat_color(m), "{m}");
            assert_eq!(*w, *t as f32);
        }
        assert!(layered.detail.contains('\u{b7}'), "{}", layered.detail);
        assert_eq!(items.iter().filter(|t| t.current).count(), 1);
    }

    #[test]
    fn door_menu_lists_types_with_thumbnails_and_the_pick_sticks() {
        use ddc_geom::component::gen::{door, DoorKind};
        let mut a = app(Lang::En);
        a.ed.model.load_family(&door(DoorKind::Sliding)).unwrap();
        a.ed.reload().unwrap();
        let ctx = egui::Context::default();
        let items = a.type_choices(&ctx, "arch.door");
        let big = items.iter().find(|t| t.name.contains("Sliding")).expect("the loaded family is listed");
        let Look::Thumb { px, rgba, .. } = &big.look else { panic!("a door type has a thumbnail: {:?}", big.look) };
        assert_eq!(rgba.len(), (*px as usize).pow(2) * 4);
        assert!(rgba.chunks(4).any(|p| p[3] == 255), "the thumbnail draws something");
        assert!(big.detail.contains('x'), "{}", big.detail);
        // starting the tool resets its type; the pick applies after it
        a.ed.start_opening(crate::opening_tool::OpeningType::door());
        a.ribbon_type_apply("arch.door", big.id);
        assert_eq!(a.ed.otool.ty.like, Some(big.id));
        assert!(a.type_choices(&ctx, "arch.door").iter().any(|t| t.id == big.id && t.current));
        // the window menu offers no door type
        assert!(a.type_choices(&ctx, "arch.window").iter().all(|t| t.id != big.id));
        // a command that places no type lists none
        assert!(a.type_choices(&ctx, "arch.grid").is_empty());
    }

    #[test]
    fn a_wall_pick_makes_that_type_current() {
        let mut a = app(Lang::En);
        let id = a.ed.types.last().unwrap().id;
        a.ed.set_mode(crate::wall_tool::Mode::Polyline);
        a.ribbon_type_apply("arch.wall", id);
        assert_eq!(a.ed.types[a.ed.current_type].id, id);
    }

    fn click(a: &mut EditorApp, x: f64, y: f64) {
        a.ed.handle(crate::wall_tool::Event::Move(ddc_geom::v2(x, y)));
        a.ed.handle(crate::wall_tool::Event::Click(ddc_geom::v2(x, y)));
    }

    /// A row of the menu picked as the frame does it: the tool starts, then the row applies.
    fn pick(a: &mut EditorApp, cmd: &str, id: i64) {
        a.run(cmd);
        a.ribbon_type_apply(cmd, id);
    }

    fn rows(a: &EditorApp, cmd: &str) -> Vec<TypeChoice> {
        a.type_choices(&egui::Context::default(), cmd)
    }

    #[test]
    fn every_tool_that_places_a_type_or_a_family_lists_them() {
        use ddc_ui::widgets::ribbon::TYPED;
        let openings = ["arch.wall", "arch.door", "arch.window"];
        let tools = Kind::ALL.into_iter().flat_map(|k| k.commands().iter().copied());
        let mut want: Vec<&str> = tools.filter(|c| source(c).is_some()).chain(openings).collect();
        let mut have = TYPED.to_vec();
        want.sort_unstable();
        have.sort_unstable();
        assert_eq!(have, want);
        let a = app(Lang::En);
        for cmd in TYPED {
            let v = rows(&a, cmd);
            assert!(v.iter().any(|t| t.id == NEW_ROW), "{cmd}: a row for a new one");
            assert!(v.iter().any(|t| !matches!(t.id, NEW_ROW | LOAD_ROW | LIBRARY_ROW)) || *cmd == "arch.ramp", "{cmd}: something to pick");
            let mut ids: Vec<i64> = v.iter().map(|t| t.id).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), v.len(), "{cmd}: every row has its own id");
        }
    }

    #[test]
    fn the_type_picked_at_the_button_goes_on_the_element_and_leads_the_next_list() {
        let mut a = app(Lang::En);
        let t1 = a.ed.model.elem_type_add("iso_footing", "F-1").unwrap();
        let t2 = a.ed.model.elem_type_add("iso_footing", "F-2").unwrap();
        let of = |a: &EditorApp| -> Vec<i64> {
            let v = project_types::newest(&a.ed.model, "iso_footing");
            let mut v: Vec<(i64, i64)> = v.into_iter().map(|(t, e)| (e, t)).collect();
            v.sort_unstable();
            v.into_iter().map(|x| x.1).collect()
        };
        pick(&mut a, "str.footing", t2);
        // the frame after the pick must not bring the remembered type back
        crate::quick::defaults::track(&mut a);
        assert_eq!(a.ed.model_tool().unwrap().type_name(), "F-2");
        click(&mut a, 3.0, 3.0);
        assert_eq!(of(&a), vec![t2]);
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        a.ed.undo();
        assert!(of(&a).is_empty(), "the element and its type go in one step");
        a.ed.redo();
        assert_eq!(of(&a), vec![t2]);
        pick(&mut a, "str.footing", t1);
        click(&mut a, 8.0, 3.0);
        assert_eq!(of(&a), vec![t2, t1]);
        let v = rows(&a, "str.footing");
        assert_eq!((v[0].id, v[1].id), (t1, t2), "the last used first");
        assert!(v[0].current && matches!(v[0].look, Look::Outline(_)), "{:?}", v[0]);
        // a size of the tool itself is still there, after those of the project
        let own = v.iter().find(|t| t.id == OWN_ROW).expect("the tool's own sizes");
        pick(&mut a, "str.footing", own.id);
        assert_eq!(a.ed.model_tool().unwrap().type_name(), own.name);
    }

    #[test]
    fn a_family_placed_last_leads_the_menu_and_its_types_stay_together() {
        let mut a = app(Lang::En);
        let v = rows(&a, "mep.fixture");
        let last = v.iter().rfind(|t| t.id > COUNTRY_ROW && fam_pick::held(Some(t.id)).is_some()).expect("a library family").clone();
        assert!(v.iter().any(|t| matches!(t.look, Look::Thumb { .. })) && !last.detail.is_empty(), "{last:?}");
        let lib = fam_pick::held(Some(last.id)).unwrap();
        a.ed.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m| lib.ensure(m).map(|_| ())))).unwrap();
        let v = rows(&a, "mep.fixture");
        assert_eq!(v[0].name.split(": ").next(), last.name.split(": ").next(), "a loaded family stands first");
        let mut heads: Vec<&str> = v.iter().filter_map(|t| t.name.split_once(": ")).map(|x| x.0).collect();
        heads.dedup();
        let n = heads.len();
        heads.sort_unstable();
        heads.dedup();
        assert_eq!(heads.len(), n, "every family has one heading");
    }

    #[test]
    fn a_new_type_is_a_copy_in_one_step_and_the_tool_holds_it() {
        for (cmd, table) in [("arch.floor", "slab_type"), ("str.column", "member_type"), ("arch.railing", "elem_type")] {
            let mut a = app(Lang::En);
            let count = |a: &EditorApp| -> i64 {
                a.ed.model.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
            };
            let was = count(&a);
            a.ribbon_type_apply(cmd, NEW_ROW);
            assert!(count(&a) > was, "{cmd}");
            let held = a.ed.model_tool().expect("the tool runs").type_name().to_string();
            let v = rows(&a, cmd);
            assert!(v.iter().any(|t| t.id > 0 && t.name == held && t.current), "{cmd}: {held}");
            a.ed.set_mode(crate::wall_tool::Mode::Select);
            a.ed.undo();
            assert_eq!(count(&a), was, "{cmd}: one undo step");
        }
    }

    /// The own size of the tool that begins with `head`, copied by the row for a new type.
    fn copy_of(a: &mut EditorApp, cmd: &str, head: &str) -> String {
        let own = rows(a, cmd).into_iter().find(|t| t.id >= OWN_ROW && t.name.starts_with(head)).expect("the tool's own size");
        pick(a, cmd, own.id);
        a.ribbon_type_apply(cmd, NEW_ROW);
        let held = a.ed.model_tool().unwrap();
        assert!(held.project_type().is_some() && held.type_name() != own.name, "{cmd}: a type of its own");
        held.type_name().to_string()
    }

    fn last_id(a: &EditorApp, table: &str) -> i64 {
        a.ed.model.sql().query_row(&format!("SELECT max(id) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_copied_footing_keeps_the_steps_of_its_source() {
        let want = [(2.4, 2.4, 0.3), (1.6, 1.6, 0.3), (0.9, 0.9, 0.3)];
        let mut a = app(Lang::En);
        copy_of(&mut a, "str.footing", "2400");
        // a copy of the copy, before either has an element
        a.ribbon_type_apply("str.footing", NEW_ROW);
        let row = rows(&a, "str.footing").into_iter().find(|t| t.current).unwrap();
        assert!(matches!(&row.look, Look::Outline(l) if l.len() == 3), "{row:?}");
        click(&mut a, 3.0, 3.0);
        let f = a.ed.model.footing(last_id(&a, "iso_footing")).unwrap();
        assert_eq!(f.steps.iter().map(|s| (s.w, s.l, s.h)).collect::<Vec<_>>(), want);
        // from an element drawn with other measures
        let t = a.ed.model.elem_type_add("iso_footing", "F-1").unwrap();
        let mut s = f.clone();
        (s.at, s.round) = ((9.0, 3.0), true);
        s.steps = vec![ddc_model::FootingStep { w: 1.35, l: 1.35, h: 0.45 }];
        let e = a.ed.model.add_footing(&s).unwrap();
        a.ed.model.set_instances_type("iso_footing", &[e], TypeRef::new(TypeKind::IsoFooting, t)).unwrap();
        a.ed.reload().unwrap();
        pick(&mut a, "str.footing", t);
        a.ribbon_type_apply("str.footing", NEW_ROW);
        click(&mut a, 15.0, 3.0);
        let f = a.ed.model.footing(last_id(&a, "iso_footing")).unwrap();
        assert!(f.round);
        assert_eq!(f.steps.iter().map(|s| (s.w, s.l, s.h)).collect::<Vec<_>>(), [(1.35, 1.35, 0.45)]);
    }

    #[test]
    fn a_copied_strip_and_slab_footing_keep_their_measures() {
        let mut a = app(Lang::En);
        copy_of(&mut a, "str.strip_footing", "800");
        a.ed.model_tool_mut().unwrap().opts.pick = false;
        click(&mut a, 0.0, -5.0);
        click(&mut a, 6.0, -5.0);
        let s = a.ed.model.strip_footing(last_id(&a, "strip_footing")).unwrap();
        assert_eq!((s.width, s.depth), (0.8, 0.6));

        let mut a = app(Lang::En);
        copy_of(&mut a, "str.raft", "600");
        let draw = |a: &mut EditorApp, x: f64| {
            for (dx, y) in [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)] {
                click(a, x + dx, y);
            }
            a.ed.handle(crate::wall_tool::Event::Key(crate::wall_tool::Key::Enter));
            a.ed.model.raft(last_id(a, "raft")).unwrap()
        };
        assert_eq!(draw(&mut a, 0.0).thickness, 0.6);
        // the edge beam belongs to the measures
        let id = last_id(&a, "raft");
        let mut r = a.ed.model.raft(id).unwrap();
        (r.edge_width, r.edge_depth) = (0.9, 0.45);
        a.ed.model.update_raft(id, &r).unwrap();
        a.ed.reload().unwrap();
        a.ribbon_type_apply("str.raft", NEW_ROW);
        let r = draw(&mut a, 20.0);
        assert_eq!((r.thickness, r.edge_width, r.edge_depth), (0.6, 0.9, 0.45));
    }

    #[test]
    fn a_type_without_a_size_says_which_one_it_takes() {
        let mut a = app(Lang::En);
        let t = a.ed.model.elem_type_add("iso_footing", "F-9").unwrap();
        pick(&mut a, "str.footing", t);
        let said = a.ed.status.clone().unwrap_or_default();
        assert!(said.contains("F-9") && said.contains("1200\u{d7}1200\u{d7}500"), "{said}");
        a.ribbon_type_apply("str.footing", NEW_ROW);
        let said = a.ed.status.clone().unwrap_or_default();
        assert!(said.contains("F-9 2 has no size"), "{said}");
        // a number in a name is no measure
        let t = a.ed.model.elem_type_add("raft", "Block 450").unwrap();
        pick(&mut a, "str.raft", t);
        assert!(a.ed.status.clone().unwrap_or_default().contains("Block 450"));
        assert_eq!(a.ed.model_tool().unwrap().held_size(), Size::None);
    }

    fn layer(material: &str, thickness: f64) -> ddc_model::LayerSpec {
        ddc_model::LayerSpec { material: material.into(), thickness }
    }

    /// Changes a type as its editor does, while the tool runs.
    fn edit(a: &mut EditorApp, f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) {
        a.ed.run_op(crate::editor::OpFn(std::sync::Arc::new(f))).unwrap();
    }

    fn outline(a: &mut EditorApp, x: f64) {
        for (dx, y) in [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)] {
            click(a, x + dx, y);
        }
        a.ed.handle(crate::wall_tool::Event::Key(crate::wall_tool::Key::Enter));
    }

    fn rows_in(a: &EditorApp, table: &str) -> i64 {
        a.ed.model.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_new_floor_type_renamed_under_the_tool_stays_the_one_it_draws() {
        for name in ["Ground 2", "Floor 200 3"] {
            let mut a = app(Lang::En);
            a.ribbon_type_apply("arch.floor", NEW_ROW);
            let id = a.ed.model_tool().unwrap().pick().id.expect("a type of the project");
            let n = rows_in(&a, "slab_type");
            edit(&mut a, move |m| m.set_slab_type(id, name, &[layer("concrete", 0.18), layer("screed", 0.05)]));
            outline(&mut a, 0.0);
            assert_eq!(rows_in(&a, "slab"), 1, "{:?}", a.ed.status);
            assert_eq!(rows_in(&a, "slab_type"), n, "{name}: no second type");
            assert_eq!(project_types::newest(&a.ed.model, "slab").into_keys().collect::<Vec<_>>(), [id]);
            let t: Vec<f64> = a.ed.model.type_swatch(TypeKind::Slab, id).unwrap().into_iter().map(|l| l.1).collect();
            assert_eq!(t, [0.18, 0.05]);
            assert_eq!(a.ed.model_tool().unwrap().type_name(), name);
            assert!(rows(&a, "arch.floor").iter().any(|t| t.id == id && t.name == name && t.current));
        }
    }

    #[test]
    fn a_new_section_renamed_and_changed_under_the_tool_is_drawn_and_shown() {
        use ddc_model::MemberShape::Rect;
        for (cmd, table) in [("str.column", "col"), ("str.beam", "beam")] {
            let mut a = app(Lang::En);
            let own = rows(&a, cmd).into_iter().find(|t| t.id >= OWN_ROW && t.name.ends_with(" 200")).expect("a catalog size");
            pick(&mut a, cmd, own.id);
            a.ribbon_type_apply(cmd, NEW_ROW);
            let held = a.ed.model_tool().unwrap().pick();
            assert_eq!(held.name, format!("{} 2", own.name));
            let (id, n) = (held.id.unwrap(), rows_in(&a, "member_type"));
            edit(&mut a, move |m| m.set_member_type(id, "C 1", &Rect { b: 0.35, h: 0.5 }, "Concrete"));
            a.ed.handle(crate::wall_tool::Event::Move(ddc_geom::v2(2.0, 2.0)));
            let shown = tools::column::section(a.ed.model_tool().unwrap());
            assert_eq!(shown, Rect { b: 0.35, h: 0.5 }, "{cmd}: the preview");
            click(&mut a, 2.0, 2.0);
            click(&mut a, 8.0, 2.0);
            assert_eq!(project_types::newest(&a.ed.model, table).into_keys().collect::<Vec<_>>(), [id], "{cmd}: {:?}", a.ed.status);
            assert_eq!(rows_in(&a, "member_type"), n, "{cmd}: no second type");
        }
    }

    #[test]
    fn the_button_pressed_in_the_frame_of_a_rename_keeps_the_type() {
        use ddc_model::MemberShape::Rect;
        let mut a = app(Lang::En);
        a.ribbon_type_apply("arch.floor", NEW_ROW);
        let id = a.ed.model_tool().unwrap().pick().id.unwrap();
        let n = rows_in(&a, "slab_type");
        edit(&mut a, move |m| m.set_slab_type(id, "Floor 200 7", &[layer("concrete", 0.18)]));
        assert!(a.run("arch.floor"));
        let now = a.ed.model_tool().unwrap().pick();
        assert_eq!((now.id, now.name.as_str()), (Some(id), "Floor 200 7"));
        outline(&mut a, 0.0);
        assert_eq!(project_types::newest(&a.ed.model, "slab").into_keys().collect::<Vec<_>>(), [id], "{:?}", a.ed.status);
        assert_eq!(rows_in(&a, "slab_type"), n, "no second type");

        let mut a = app(Lang::En);
        let own = rows(&a, "str.column").into_iter().find(|t| t.id >= OWN_ROW && t.name.ends_with(" 200")).expect("a catalog size");
        pick(&mut a, "str.column", own.id);
        a.ribbon_type_apply("str.column", NEW_ROW);
        let id = a.ed.model_tool().unwrap().pick().id.unwrap();
        edit(&mut a, move |m| m.set_member_type(id, "C 1", &Rect { b: 0.35, h: 0.5 }, "Concrete"));
        assert!(a.run("str.column"));
        let t = a.ed.model_tool().unwrap();
        assert_eq!((t.pick().id, t.type_name()), (Some(id), "C 1"));
        assert_eq!(tools::column::section(t), Rect { b: 0.35, h: 0.5 });
    }

    #[test]
    fn a_type_gone_under_the_tool_gives_way_to_its_first_one_with_a_word() {
        for frame in [true, false] {
            let mut a = app(Lang::En);
            a.run("arch.floor");
            let first = a.ed.model_tool().unwrap().type_name().to_string();
            a.ribbon_type_apply("arch.floor", NEW_ROW);
            let gone = a.ed.model_tool().unwrap().type_name().to_string();
            a.ed.undo();
            if frame {
                crate::quick::defaults::track(&mut a);
            } else {
                a.ed.handle(crate::wall_tool::Event::Click(ddc_geom::v2(0.0, 0.0)));
                assert!(a.ed.model_tool().unwrap().pts.is_empty(), "nothing is drawn with a type nobody chose");
            }
            let said = a.ed.status.clone().unwrap_or_default();
            assert!(said.contains(&gone) && said.contains("no longer"), "{said}");
            assert_eq!(a.ed.model_tool().unwrap().type_name(), first);
            outline(&mut a, 0.0);
            assert_eq!(rows_in(&a, "slab"), 1, "{:?}", a.ed.status);
        }
    }

    #[test]
    fn a_library_type_enters_the_project_with_its_first_element() {
        let mut a = app(Lang::En);
        a.ed.model.set_project_country("de").unwrap();
        a.ed.reload().unwrap();
        let lib = a.ed.model.country_types("slab").unwrap().remove(0);
        let n = rows_in(&a, "slab_type");
        let row = rows(&a, "arch.floor").into_iter().find(|t| t.name == lib.name).expect("a library row");
        pick(&mut a, "arch.floor", row.id);
        assert_eq!(rows_in(&a, "slab_type"), n, "a pick writes nothing");
        assert!(rows(&a, "arch.floor").iter().any(|t| t.name == lib.name && t.current));
        outline(&mut a, 0.0);
        let id = a.ed.model_tool().unwrap().pick().id.expect("now a type of the project");
        let made: Vec<f64> = a.ed.model.type_swatch(TypeKind::Slab, id).unwrap().into_iter().map(|l| l.1).collect();
        assert_eq!(made, lib.layers.iter().map(|l| l.1).collect::<Vec<_>>());
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        a.ed.undo();
        assert_eq!((rows_in(&a, "slab"), rows_in(&a, "slab_type")), (0, n), "one step");
    }

    #[test]
    fn undo_of_the_first_element_of_a_library_type_keeps_the_type_in_the_tool() {
        let mut a = app(Lang::En);
        a.ed.model.set_project_country("de").unwrap();
        a.ed.reload().unwrap();
        let lib = a.ed.model.country_types("slab").unwrap().remove(0);
        let n = rows_in(&a, "slab_type");
        let row = rows(&a, "arch.floor").into_iter().find(|t| t.name == lib.name).expect("a library row");
        pick(&mut a, "arch.floor", row.id);
        outline(&mut a, 0.0);
        a.ed.undo();
        crate::quick::defaults::track(&mut a);
        assert_eq!((rows_in(&a, "slab"), rows_in(&a, "slab_type")), (0, n), "the type went with its element");
        let now = a.ed.model_tool().unwrap().pick();
        assert_eq!((now.id, now.name), (None, lib.name.clone()), "{:?}", a.ed.status);
        outline(&mut a, 0.0);
        let id = a.ed.model_tool().unwrap().pick().id.expect("in the project again");
        let made: Vec<f64> = a.ed.model.type_swatch(TypeKind::Slab, id).unwrap().into_iter().map(|l| l.1).collect();
        assert_eq!(made, lib.layers.iter().map(|l| l.1).collect::<Vec<_>>());
    }

    #[test]
    fn the_rows_of_an_open_menu_are_made_again_only_after_a_change() {
        let mut a = app(Lang::En);
        let ctx = egui::Context::default();
        let cmd = "str.footing".to_string();
        let sync = |a: &mut EditorApp| {
            a.sh.ribbon.want_types = Some("str.footing".into());
            a.ribbon_types_sync(&ctx);
        };
        sync(&mut a);
        // a row no list has: it stays while the list is not made anew
        let mark = a.plain_row(-7, "mark".into());
        a.sh.ribbon.types.get_mut(&cmd).unwrap().push(mark);
        let marked = |a: &EditorApp| a.sh.ribbon.types[&cmd].iter().any(|t| t.id == -7);
        sync(&mut a);
        assert!(marked(&a));
        edit(&mut a, |m| m.elem_type_add("iso_footing", "F-1").map(|_| ()));
        sync(&mut a);
        assert!(!marked(&a) && a.sh.ribbon.types[&cmd].iter().any(|t| t.name == "F-1"));
    }

    #[test]
    fn a_new_wall_type_becomes_the_current_one() {
        let mut a = app(Lang::En);
        let n = a.ed.types.len();
        a.ribbon_type_apply("arch.wall", NEW_ROW);
        assert_eq!(a.ed.types.len(), n + 1);
        let newest = a.ed.types.iter().map(|t| t.id).max().unwrap();
        assert_eq!(a.ed.types[a.ed.current_type].id, newest);
    }

    /// "New type" in the menu of the Footing button makes the type only: the columns stay selected
    /// and get no footings of it yet.
    #[test]
    fn a_row_that_is_no_type_leaves_the_columns_selected() {
        use crate::editor::{bodies::BodyKind, Sel};
        use crate::wall_tool::{Event, Mode};
        let mut a = app(Lang::En);
        crate::tools::arm(&mut a.ed, Kind::StructColumn, Lang::En);
        a.ed.handle(Event::Move(ddc_geom::v2(0.0, 0.0)));
        a.ed.handle(Event::Click(ddc_geom::v2(0.0, 0.0)));
        a.ed.set_mode(Mode::Select);
        let one = |a: &EditorApp, q: &str| a.ed.model.sql().query_row(q, [], |r| r.get::<_, i64>(0)).unwrap();
        let hosts = vec![Sel::Body(BodyKind::Column, one(&a, "SELECT id FROM col"))];
        a.ed.selection = vec![];
        a.run("str.footing");
        a.ribbon_type_picked("str.footing", NEW_ROW, &hosts);
        assert_eq!(a.ed.selection, hosts);
        assert_eq!(one(&a, "SELECT count(*) FROM iso_footing"), 0);
        let made = a.chosen(Kind::Footing).expect("the new type is in hand");
        let id = rows(&a, "str.footing").iter().find(|t| t.name == made).expect("its row").id;
        a.ed.selection = vec![];
        a.ribbon_type_picked("str.footing", id, &hosts);
        assert_eq!(one(&a, "SELECT count(*) FROM iso_footing"), 1, "{:?}", a.ed.status);
    }

    #[test]
    fn a_system_picked_at_the_button_takes_the_run() {
        let mut a = app(Lang::En);
        let kind = ddc_model::SystemKind::ColdWater;
        let ids: Vec<i64> = ["W-1", "W-2"].iter().map(|n| a.ed.model.add_mep_system(n, kind).unwrap()).collect();
        pick(&mut a, "mep.pipe", ids[1]);
        assert_eq!(a.ed.model_tool().unwrap().mep.system, Some(ids[1]));
        let v = rows(&a, "mep.pipe");
        assert!(v.iter().any(|t| t.id == ids[1] && t.current && matches!(t.look, Look::Layers(_))));
        assert!(rows(&a, "mep.tray").iter().all(|t| !ids.contains(&t.id)), "a tray takes no water");
    }
}
