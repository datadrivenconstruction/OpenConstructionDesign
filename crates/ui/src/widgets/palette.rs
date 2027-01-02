// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Command palette (Ctrl+K): fuzzy search, recent-first on empty query, keyboard navigation.
//! The host adds non-command rows (`extras`: elements, views, saved queries) for the current
//! query; picking one returns its `key` (hosts prefix keys with `@`).
use crate::{fuzzy, icons::IconCache, Catalog, Registry, Theme};
use egui::{Align2, Key, RichText, Sense, Vec2};

pub const RECENT_MAX: usize = 8;
/// Palette geometry (spec 2.13): width, top offset, result row, search field, rows before scrolling.
pub const WIDTH: f32 = 640.0;
pub const TOP: f32 = 96.0;
pub const ROW_H: f32 = 32.0;
pub const FIELD_H: f32 = 40.0;
pub const VISIBLE_ROWS: usize = 9;
const PAD: f32 = 8.0;
/// Narrower rows drop the place on the ribbon and keep the name and the keys.
const PATH_MIN_W: f32 = 440.0;

/// Height of the scroll area that shows at most `VISIBLE_ROWS` rows.
pub fn list_max_h() -> f32 {
    VISIBLE_ROWS as f32 * ROW_H
}
const ROWS_MAX: usize = 12;

/// Host-provided row: picked → `key` is returned instead of a command id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    pub key: String,
    pub label: String,
    /// Right-aligned secondary text (count, level, id).
    pub detail: String,
    pub icon: String,
}

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    pub query: String,
    pub sel: usize,
    pub recent: Vec<String>,
    /// Rows for `extras_for` (the query they were built for); above commands if `extras_first`.
    pub extras: Vec<Extra>,
    pub extras_for: Option<String>,
    pub extras_first: bool,
    pub extras_head: String,
    /// Host's reading of the arguments for the highlighted row («300 mm · level 2»), shown
    /// under the query before anything is applied.
    pub hint: String,
    /// Ids the host can run (aliases follow their target); `None` lists every command.
    /// Commands outside it never appear as rows, so a pick cannot end in «unavailable».
    pub live: Option<std::collections::HashSet<String>>,
    /// Host's catch-all row (index into `extras`): Ctrl+Enter picks it from anywhere in the list.
    pub catch_all: Option<usize>,
    /// The catch-all row is shown after every other row, even when extras go first.
    pub catch_all_last: bool,
    /// An arrow key moved the highlight since the query last changed.
    pub moved: bool,
}

/// An alias runs its target under the same name: the list keeps the first row of each command,
/// so one command is one row (ribbon twins of a tool never show twice).
fn one_row_per_command(reg: &Registry, ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    ids.into_iter()
        .filter(|id| seen.insert(reg.resolve(id).to_string()))
        .collect()
}

/// Scope prefix of a query: `>` commands only, `@` model elements, `#` views and sheets (the
/// host's rows only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    Commands,
    Elements,
    Views,
}

/// The scope of `q` and the text after its prefix.
pub fn scope(q: &str) -> (Scope, &str) {
    let t = q.trim_start();
    match t.chars().next() {
        Some('>') => (Scope::Commands, t[1..].trim_start()),
        Some('@') => (Scope::Elements, t[1..].trim_start()),
        Some('#') => (Scope::Views, t),
        _ => (Scope::All, q),
    }
}

/// Where a command lives on the ribbon («Architecture › Circulation»): learning the palette
/// teaches the ribbon. Empty for a command without a tab.
pub fn ribbon_path(cat: &Catalog, c: &crate::Command) -> String {
    match c.tab.as_deref() {
        Some(t) if c.on("R") => {
            let g = super::ribbon::group_name(c);
            format!("{} \u{203a} {}", cat.t(&format!("tab.{t}")), cat.t(&format!("rgroup.{g}")))
        }
        _ => String::new(),
    }
}

/// Row text: the name, then its gloss when two commands read alike («Decke · Unterdecke»).
pub fn row_label(cat: &Catalog, c: &crate::Command) -> String {
    let (k, name) = (format!("{}.gloss", c.label_key()), cat.t(&c.label_key()));
    match cat.t(&k) {
        g if g == k => name,
        g => format!("{name} \u{b7} {g}"),
    }
}

/// One visible row: a command id or an index into `extras`.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Cmd(String),
    Extra(usize),
}

impl Palette {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.query.clear();
        self.sel = 0;
        self.moved = false;
    }
    /// A command really ran: recent list and usage. The host calls it once per run (picking a
    /// row does not count by itself — the command may refuse to run).
    pub fn note_used(&mut self, id: &str) {
        if id.starts_with('@') {
            return;
        }
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_string());
        self.recent.truncate(RECENT_MAX);
        crate::frecency::note(id);
    }
    /// Rows shown for the current query (ids).
    pub fn rows(&self, reg: &Registry, cat: &Catalog) -> Vec<String> {
        let ok = |id: &str| self.runs(reg, id);
        let (sc, q) = scope(&self.query);
        if matches!(sc, Scope::Elements | Scope::Views) {
            return vec![];
        }
        if q.trim().is_empty() {
            let recent = self.recent.iter().filter(|i| ok(i)).cloned();
            let mut v: Vec<String> = one_row_per_command(reg, recent);
            // an alias of a listed command is that command: it never takes a second row
            let has = |v: &[String], id: &str| v.iter().any(|x| reg.resolve(x) == reg.resolve(id));
            let t = crate::frecency::now();
            for id in crate::frecency::with(|u| u.top(t, ROWS_MAX)) {
                if v.len() < ROWS_MAX && !has(&v, &id) && reg.get(&id).is_some() && ok(&id) {
                    v.push(id);
                }
            }
            for c in reg.all() {
                if v.len() >= ROWS_MAX {
                    break;
                }
                if !has(&v, &c.id) && c.stage == "M1" && ok(&c.id) {
                    v.push(c.id.clone());
                }
            }
            return v;
        }
        let v = fuzzy::ranked(reg, cat, q)
            .into_iter()
            .filter(|c| ok(&c.id))
            .map(|c| c.id.clone());
        one_row_per_command(reg, v).into_iter().take(ROWS_MAX).collect()
    }

    /// The host can run `id` (always true while `live` is unset).
    pub fn runs(&self, reg: &Registry, id: &str) -> bool {
        self.live
            .as_ref()
            .is_none_or(|a| a.contains(id) || a.contains(reg.resolve(id)))
    }

    /// Commands and extras (if built for this query); fewer commands beside extras.
    pub fn items(&self, reg: &Registry, cat: &Catalog) -> Vec<Item> {
        let ex = self.extras_for.as_deref() == Some(self.query.as_str())
            && scope(&self.query).0 != Scope::Commands;
        let n = if ex { self.extras.len() } else { 0 };
        let tail = self.catch_all.filter(|i| self.catch_all_last && *i < n);
        let extras = (0..n).filter(move |i| Some(*i) != tail).map(Item::Extra);
        let keep = if n > 0 {
            ROWS_MAX.saturating_sub(n).max(4)
        } else {
            ROWS_MAX
        };
        let cmds = self.rows(reg, cat).into_iter().take(keep).map(Item::Cmd);
        let mut v: Vec<Item> = if self.extras_first {
            extras.chain(cmds).collect()
        } else {
            cmds.chain(extras).collect()
        };
        // a command whose name is the typed text comes first, the found rows right below it
        if let Some(c) = v.iter().position(|i| matches!(i, Item::Cmd(id) if self.is_named(reg, cat, id))) {
            let it = v.remove(c);
            v.sort_by_key(|i| matches!(i, Item::Cmd(_)));
            v.insert(0, it);
        }
        v.extend(tail.map(Item::Extra));
        v
    }

    fn is_named(&self, reg: &Registry, cat: &Catalog, id: &str) -> bool {
        let q = scope(&self.query).1.trim().to_lowercase();
        let key = reg.get(id).map(|c| c.label_key());
        key.is_some_and(|k| cat.t(&k).to_lowercase() == q || cat.t_in(crate::Lang::En, &k).to_lowercase() == q)
    }

    /// The first row is a command that only loosely matches the query: the list is offered
    /// as "Did you mean...", and Enter runs nothing until an arrow key picks a row.
    pub fn guessing(&self, reg: &Registry, cat: &Catalog) -> bool {
        let (sc, q) = scope(&self.query);
        if q.trim().is_empty() || matches!(sc, Scope::Elements | Scope::Views) {
            return false;
        }
        match self.items(reg, cat).first() {
            Some(Item::Cmd(id)) => reg.get(id).is_some_and(|c| !crate::frecency::close(c, cat, q)),
            _ => false,
        }
    }

    /// The catch-all row's index while the list shows the host's extras (not the dead-end rows).
    pub fn catch_all_row(&self, reg: &Registry, cat: &Catalog) -> Option<usize> {
        let ex = self.extras_for.as_deref() == Some(self.query.as_str());
        let i = self.catch_all.filter(|i| ex && *i < self.extras.len())?;
        self.items(reg, cat).contains(&Item::Extra(i)).then_some(i)
    }

    /// Next steps for a query nothing matches: find elements by name, search help.
    pub fn fallbacks(&self, cat: &Catalog) -> Vec<Extra> {
        let q = self.query.trim();
        let row = |kind: &str, label: &str, icon: &str| Extra {
            key: format!("@{kind}:{q}"),
            label: cat.t(label).replace("{q}", q),
            detail: String::new(),
            icon: icon.into(),
        };
        vec![
            row("find", "palette.find_named", "find"),
            row("help", "palette.search_help", "help"),
        ]
    }

    /// Visible rows and the extras they index; a dead-end query gets the next-step rows.
    pub fn view(&self, reg: &Registry, cat: &Catalog) -> (Vec<Item>, Vec<Extra>) {
        let rows = self.items(reg, cat);
        if rows.is_empty() && !self.query.trim().is_empty() {
            let fb = self.fallbacks(cat);
            return ((0..fb.len()).map(Item::Extra).collect(), fb);
        }
        (rows, self.extras.clone())
    }

    /// Returns a command id (or an extra's key) when the user picks one.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        th: &Theme,
        cat: &Catalog,
        reg: &Registry,
        icons: &mut IconCache,
    ) -> Option<String> {
        if !self.open {
            return None;
        }
        let (rows, extras) = self.view(reg, cat);
        let key_of = |it: &Item| match it {
            Item::Cmd(id) => id.clone(),
            Item::Extra(i) => extras[*i].key.clone(),
        };
        // taken before plain Enter, or the same press would pick the highlighted row too
        let ctrl_enter = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Enter));
        // Tab hands the typed text to the assistant: the host's ask-AI row
        let tab = !self.query.trim().is_empty()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Tab));
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, Key::Enter),
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
            )
        });
        if esc {
            self.open = false;
            return None;
        }
        if up || down {
            self.moved = true;
        }
        let guessing = self.guessing(reg, cat);
        if !rows.is_empty() {
            if down {
                self.sel = (self.sel + 1) % rows.len();
            }
            if up {
                self.sel = (self.sel + rows.len() - 1) % rows.len();
            }
            self.sel = self.sel.min(rows.len() - 1);
        }
        let catch_all = self.catch_all_row(reg, cat);
        let mut picked = if ctrl_enter || tab {
            catch_all.map(|i| extras[i].key.clone())
        } else {
            // a loose match is a question, not an order: an arrow key answers it
            (enter && (!guessing || self.moved)).then(|| rows.get(self.sel).map(key_of)).flatten()
        };
        let d = th.d();
        let turned = cat.lang.is_rtl();
        let side = if turned { egui::Align::Max } else { egui::Align::Min };
        crate::z::cover(egui::Id::new("ddc.palette"), crate::z::Z::Menu)
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, TOP))
            .show(ctx, |ui| {
                // dark levels 2-3 carry a 1 px outline: their shadow does not show
                let outline = th.elevation_outline(3).unwrap_or(egui::Stroke::NONE);
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::same(PAD as i8))
                    .corner_radius(th.radius("lg") as u8)
                    .shadow(th.shadow(3))
                    .stroke(outline)
                    .show(ui, |ui| {
                        // the frame's outline takes layout room too: WIDTH is the outer edge
                        ui.set_width(WIDTH.min(ctx.screen_rect().width() - 2.0 * PAD) - 2.0 * (PAD + outline.width));
                        ui.with_layout(egui::Layout::top_down(side), |ui| {
                        let before = self.query.clone();
                        let te = egui::TextEdit::singleline(&mut self.query)
                            .hint_text(crate::rtl::display(&cat.t("palette.placeholder")).into_owned())
                            .font(th.font(crate::theme::Role::Title))
                            .frame(false)
                            .margin(egui::Margin::symmetric(8, 0))
                            .horizontal_align(side)
                            .vertical_align(egui::Align::Center)
                            .desired_width(f32::INFINITY);
                        ui.add_sized(Vec2::new(ui.available_width(), FIELD_H), te).request_focus();
                        if !self.hint.is_empty() && !self.query.trim().is_empty() {
                            ui.label(
                                RichText::new(crate::rtl::display(&&self.hint).into_owned())
                                    .font(th.font(crate::theme::Role::Numeric))
                                    .color(th.c("text.secondary")),
                            );
                        }
                        ui.separator();
                        if self.query != before {
                            self.sel = 0;
                            self.moved = false;
                        }
                        let head = if self.query.trim().is_empty() && !self.recent.is_empty() {
                            "palette.recent"
                        } else if guessing {
                            "palette.did_you_mean"
                        } else {
                            "palette.all"
                        };
                        let section = |ui: &mut egui::Ui, t: &str| {
                            ui.add_space(crate::theme::space::XXS);
                            ui.label(
                                RichText::new(crate::rtl::display(&t.to_uppercase()).into_owned())
                                    .font(th.font(crate::theme::Role::Section))
                                    .color(th.c("text.secondary")),
                            );
                        };
                        if rows.is_empty() {
                            section(ui, &cat.t(head));
                            ui.label(
                                RichText::new(crate::rtl::display(&cat.t("palette.empty")).into_owned()).color(th.c("text.secondary")),
                            );
                        }
                        let moved = up || down;
                        egui::ScrollArea::vertical()
                            .max_height(list_max_h().min(ctx.screen_rect().height() - TOP - FIELD_H - 2.0 * ROW_H).max(2.0 * ROW_H))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                        for (i, it) in rows.iter().enumerate() {
                            let ex = matches!(it, Item::Extra(_));
                            if i == 0 || ex != matches!(rows[i - 1], Item::Extra(_)) {
                                if i > 0 {
                                    ui.add_space(crate::theme::space::XS);
                                }
                                let tail = self.catch_all_last
                                    && matches!(it, Item::Extra(k) if Some(*k) == catch_all);
                                if ex && self.items(reg, cat).is_empty() {
                                    section(ui, &cat.t("palette.empty"));
                                } else if tail {
                                    // the catch-all row stands apart, without a section title
                                } else if ex {
                                    section(ui, &self.extras_head);
                                } else {
                                    section(ui, &cat.t(head));
                                }
                            }
                            let (icon, label, keys) = match it {
                                Item::Cmd(id) => {
                                    let Some(cmd) = reg.get(id) else { continue };
                                    let mut keys = cmd.mnemonic.clone().unwrap_or_default();
                                    if let Some(s) = cmd.shortcuts.first() {
                                        keys = if keys.is_empty() {
                                            crate::commands::os_keys(s)
                                        } else {
                                            format!("{keys}  {}", crate::commands::os_keys(s))
                                        };
                                    }
                                    (cmd.icon.clone(), row_label(cat, cmd), Some((keys, ribbon_path(cat, cmd))))
                                }
                                Item::Extra(k) => {
                                    let e = &extras[*k];
                                    (e.icon.clone(), e.label.clone(), None)
                                }
                            };
                            let w = ui.available_width();
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(w, ROW_H), Sense::click());
                            let on = i == self.sel;
                            if on && moved {
                                resp.scroll_to_me(None);
                            }
                            let mut fg = super::paint_state(ui, th, rect, &resp, on);
                            // the ask-AI row reads in the AI role colour
                            if matches!(it, Item::Extra(k) if Some(*k) == catch_all) {
                                fg = th.c("ai.accent");
                            }
                            // the row is laid out from the left and turned as a whole
                            let place = |r: egui::Rect| match turned {
                                true => {
                                    let sum = rect.left() + rect.right();
                                    egui::Rect::from_x_y_ranges((sum - r.right())..=(sum - r.left()), r.y_range())
                                }
                                false => r,
                            };
                            let ic = egui::Rect::from_min_size(
                                rect.left_center() - Vec2::new(-d.pad_x, d.icon / 2.0),
                                Vec2::splat(d.icon),
                            );
                            icons.paint(ui, &icon, th.icon_px(), place(ic), fg);
                            let p = ui.painter();
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let x = ic.right() + d.gap * 2.0;
                            let right = rect.right_center() - Vec2::new(d.pad_x, 0.0);
                            // text that ends at `end`, turned with the row; its width
                            let text_at = |end: f32, s: &str, role, ink| {
                                let s = crate::rtl::display_for(s, turned).into_owned();
                                let g = p.layout_no_wrap(s, th.font(role), th.c(ink));
                                let at = egui::pos2(end - g.size().x, rect.center().y - g.size().y / 2.0);
                                let w = g.size().x;
                                p.galley(place(egui::Rect::from_min_size(at, g.size())).min, g, th.c(ink));
                                w
                            };
                            let rw = match (&keys, it) {
                                (Some((k, path)), _) => {
                                    let kw = if k.is_empty() {
                                        0.0
                                    } else {
                                        let kw = super::keycaps_width(p, th, k);
                                        let caps = egui::Rect::from_min_max(right - Vec2::new(kw, 0.0), right);
                                        super::paint_keycaps(p, th, place(caps).right_center(), k);
                                        kw
                                    };
                                    let pw = if path.is_empty() || w < PATH_MIN_W {
                                        0.0
                                    } else {
                                        let end = right.x - kw - if kw > 0.0 { d.gap * 2.0 } else { 0.0 };
                                        text_at(end, path, crate::theme::Role::Caption, "text.secondary")
                                    };
                                    kw + if pw > 0.0 { pw + d.gap * 2.0 } else { 0.0 }
                                }
                                (None, Item::Extra(k)) => {
                                    text_at(right.x, &extras[*k].detail, crate::theme::Role::Numeric, "text.secondary")
                                }
                                _ => 0.0,
                            };
                            let room = (right.x - rw - d.gap * 2.0 - x).max(40.0);
                            let label = crate::rtl::display_for(&label, turned).into_owned();
                            let galley = p.layout_no_wrap(label, font, th.c("text.primary"));
                            let clip = egui::Rect::from_min_max(
                                egui::pos2(x, rect.top()),
                                egui::pos2(x + room, rect.bottom()),
                            );
                            let at = egui::pos2(x, rect.center().y - galley.size().y / 2.0);
                            let at = place(egui::Rect::from_min_size(at, galley.size())).min;
                            p.with_clip_rect(place(clip)).galley(
                                at,
                                galley,
                                th.c("text.primary"),
                            );
                            if resp.clicked() {
                                picked = Some(key_of(it));
                            }
                        }
                            });
                        });
                    });
            });
        if picked.is_some() {
            self.open = false;
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command search stands whole in a window narrower and lower than its usual size.
    #[test]
    fn the_palette_fits_a_small_window() {
        use crate::theme::{Density, Mode};
        let reg = Registry::builtin();
        for lang in [crate::Lang::En, crate::Lang::De, crate::Lang::Ar] {
            for size in [Vec2::new(320.0, 480.0), Vec2::new(640.0, 400.0), Vec2::new(1280.0, 800.0)] {
                let ctx = crate::theme::headless_ctx();
                let th = Theme::new(Mode::Light, Density::Comfortable);
                let cat = Catalog::new(lang);
                let mut icons = IconCache::default();
                let mut p = Palette::default();
                p.open = true;
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                for _ in 0..4 {
                    let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                    let _ = ctx.run(raw, |c| {
                        p.show(c, &th, &cat, &reg, &mut icons);
                    });
                }
                let r = ctx.memory(|m| m.area_rect(egui::Id::new("ddc.palette"))).expect("the palette is drawn");
                assert!(screen.expand(1.0).contains_rect(r), "{lang:?}: {r:?} leaves {screen:?}");
            }
        }
    }

    /// Enter runs a close match; a loose one ("Bemalen" only shares letters with
    /// "Bemaßungskette") is offered as "Did you mean..." and Enter runs it only after an arrow.
    #[test]
    fn a_loose_match_is_a_guess_that_enter_does_not_run() {
        use crate::theme::{Density, Mode};
        let ctx = crate::theme::headless_ctx();
        let th = Theme::new(Mode::Light, Density::Comfortable);
        let cat = Catalog::new(crate::Lang::De);
        let reg = Registry::builtin();
        let mut icons = IconCache::default();
        let key = |k: Key| egui::RawInput {
            events: vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
            ..Default::default()
        };
        let mut run = |q: &str, keys: &[Key]| {
            let mut p = Palette::default();
            p.open = true;
            p.query = q.into();
            let _ = ctx.run(Default::default(), |c| {
                p.show(c, &th, &cat, &reg, &mut icons);
            });
            let guess = p.guessing(&reg, &cat);
            let mut got = None;
            for k in keys {
                let _ = ctx.run(key(*k), |c| got = got.take().or(p.show(c, &th, &cat, &reg, &mut icons)));
            }
            (guess, got)
        };
        let (g, got) = run("Trimmen", &[Key::Enter]);
        assert!(!g);
        assert_eq!(got.as_deref(), Some("mod.trim"));
        for q in ["Bemalen"] {
            let (g, got) = run(q, &[Key::Enter]);
            assert!(g, "{q} is a guess");
            assert_eq!(got, None, "{q}: Enter ran a guess");
        }
        let (_, got) = run("Bemalen", &[Key::ArrowDown, Key::ArrowUp, Key::Enter]);
        assert!(got.is_some(), "an arrow makes the guess a choice");
    }

    #[test]
    fn palette_geometry_is_on_the_grid_and_shows_nine_rows() {
        for v in [WIDTH, TOP, ROW_H, FIELD_H, PAD] {
            assert_eq!(v % 4.0, 0.0, "{v}");
        }
        assert_eq!(VISIBLE_ROWS, 9);
        assert_eq!(list_max_h(), 288.0);
    }

    #[test]
    fn palette_is_640_wide_with_32_rows_and_40_field() {
        use crate::theme::{Density, Mode};
        let ctx = crate::theme::headless_ctx();
        let th = Theme::new(Mode::Dark, Density::Comfortable);
        let cat = Catalog::new(crate::Lang::Ru);
        let reg = Registry::builtin();
        let mut icons = IconCache::default();
        let mut p = Palette::default();
        p.open = true;
        let mut w = 0.0;
        let _ = ctx.run(Default::default(), |c| {
            p.show(c, &th, &cat, &reg, &mut icons);
            w = c.memory(|m| m.area_rect(egui::Id::new("ddc.palette"))).map_or(0.0, |r| r.width());
        });
        assert_eq!(w, WIDTH, "frame = content + 2 x pad");
    }

    /// The palette covers the window: on the frame it opens, its fill is opaque, so no text
    /// under it reads through (a fading area is see-through for its first frames).
    #[test]
    fn palette_is_opaque_on_the_frame_it_opens() {
        use crate::theme::{Density, Mode};
        let ctx = crate::theme::headless_ctx();
        let th = Theme::new(Mode::Dark, Density::Comfortable);
        let (cat, reg) = (Catalog::new(crate::Lang::En), Registry::builtin());
        let (mut icons, mut p) = (IconCache::default(), Palette::default());
        p.open = true;
        fn opaque_over(s: &egui::Shape, area: egui::Rect) -> bool {
            match s {
                egui::Shape::Rect(r) => r.fill.a() == 255 && r.rect.expand(1.0).contains_rect(area),
                egui::Shape::Vec(v) => v.iter().any(|x| opaque_over(x, area)),
                _ => false,
            }
        }
        // the first pass of a new area only sizes it and paints nothing
        for pass in 0..3 {
            let out = ctx.run(Default::default(), |c| {
                p.show(c, &th, &cat, &reg, &mut icons);
            });
            if pass == 0 {
                continue;
            }
            let area = ctx.memory(|m| m.area_rect(egui::Id::new("ddc.palette"))).expect("shown");
            let opaque = out.shapes.iter().any(|c| opaque_over(&c.shape, area.shrink(2.0)));
            assert!(opaque, "pass {pass}: no opaque fill over the palette {area:?}");
        }
    }

    /// Name, place and key chips of a row stand apart in every language, whatever the letters of
    /// the keys measure; read from the right, the name is on the right and the keys on the left.
    #[test]
    fn a_row_keeps_name_place_and_keys_apart_in_every_language() {
        use crate::theme::{Density, Mode};
        fn texts(s: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Text(t) => {
                    let r = t.visual_bounding_rect().intersect(clip);
                    if r.is_positive() {
                        out.push((t.galley.text().to_owned(), r));
                    }
                }
                egui::Shape::Vec(v) => v.iter().for_each(|x| texts(x, clip, out)),
                _ => {}
            }
        }
        let ctx = crate::theme::headless_ctx();
        let th = Theme::new(Mode::Light, Density::Comfortable);
        let reg = Registry::builtin();
        let mut long: Vec<&crate::commands::Command> =
            reg.all().iter().filter(|c| c.mnemonic.is_some() && !c.shortcuts.is_empty()).collect();
        let len = |c: &crate::commands::Command| c.mnemonic.as_ref().map_or(0, String::len) + c.shortcuts[0].len();
        long.sort_by_key(|c| std::cmp::Reverse(len(c)));
        long.truncate(RECENT_MAX.min(6));
        assert!(!long.is_empty(), "no command with keys");
        let mut bad = vec![];
        for lang in crate::Lang::ALL {
            let cat = Catalog::new(*lang);
            let (mut icons, mut p) = (IconCache::default(), Palette::default());
            p.open = true;
            long.iter().for_each(|c| p.note_used(&c.id));
            let mut out = None;
            for _ in 0..3 {
                out = Some(ctx.run(Default::default(), |c| {
                    p.show(c, &th, &cat, &reg, &mut icons);
                }));
            }
            let mut all = vec![];
            for c in &out.expect("drawn").shapes {
                texts(&c.shape, c.clip_rect, &mut all);
            }
            for c in &long {
                let name = crate::rtl::display_for(&row_label(&cat, c), lang.is_rtl()).into_owned();
                let Some((_, at)) = all.iter().find(|(t, _)| *t == name) else {
                    bad.push(format!("{lang:?} {}: no row", c.id));
                    continue;
                };
                let mut row: Vec<_> = all.iter().filter(|(_, r)| (r.center().y - at.center().y).abs() < ROW_H / 3.0).collect();
                row.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
                for w in row.windows(2) {
                    if w[0].1.right() > w[1].1.left() + 1.0 {
                        bad.push(format!("{lang:?} {}: {:?} lies on {:?}", c.id, w[0], w[1]));
                    }
                }
                let end = if lang.is_rtl() { row.last() } else { row.first() };
                if end.is_none_or(|e| e.0 != name) || row.len() < 3 {
                    bad.push(format!("{lang:?} {}: order {row:?}", c.id));
                }
            }
        }
        assert!(bad.is_empty(), "{} faults: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
    }

    #[test]
    fn palette_is_a_single_ai_row_colour_token() {
        use crate::theme::{Density, Mode};
        for m in [Mode::Light, Mode::Dark] {
            let th = Theme::new(m, Density::Comfortable);
            assert_ne!(th.c("ai.accent"), egui::Color32::from_rgb(255, 0, 255));
            assert_ne!(th.c("ai.accent"), th.c("preview"));
        }
    }

    #[test]
    fn palette_recent_and_query() {
        let (r, c) = (Registry::builtin(), Catalog::new(crate::Lang::Ru));
        let mut p = Palette::default();
        for id in ["mod.move", "arch.wall", "mod.move"] {
            p.note_used(id);
        }
        let rows = p.rows(&r, &c);
        assert_eq!(&rows[..2], ["mod.move", "arch.wall"]);
        assert_eq!(rows.len(), ROWS_MAX);
        use crate::test_fx::fx;
        let walls_key = format!("@q:{}", fx("walls"));
        p.query = fx("wall_pre").into();
        assert_eq!(p.rows(&r, &c)[0], "arch.wall");
        p.query = fx("nomatch").into();
        assert!(p.rows(&r, &c).is_empty());
        // extras only for the query they were built for; picked keys skip «recent»
        p.query = fx("wall_pre").into();
        p.extras = vec![Extra {
            key: walls_key.clone(),
            ..Default::default()
        }];
        p.extras_for = Some(fx("wall_pre").into());
        assert_eq!(p.items(&r, &c)[0], Item::Cmd("arch.wall".into()));
        p.extras_first = true;
        let it = p.items(&r, &c);
        assert_eq!(it[0], Item::Extra(0));
        assert!(it.len() <= ROWS_MAX);
        p.query = fx("wall").into();
        assert!(!p.items(&r, &c).contains(&Item::Extra(0)));
        // a dead-end query offers two next steps; Enter on the first searches elements
        let mut z = Palette::default();
        z.query = "zzzz".into();
        let (it, ex) = z.view(&r, &c);
        assert_eq!((it.len(), ex.len()), (2, 2));
        assert_eq!(ex[0].key, "@find:zzzz");
        assert_eq!(ex[1].key, "@help:zzzz");
        assert!(ex[0].label.contains("zzzz") && !ex[1].label.is_empty());
        p.note_used(&walls_key);
        assert!(!p.recent.iter().any(|x| x.starts_with('@')));
    }

    #[test]
    fn a_command_named_as_typed_is_first_and_the_found_rows_follow() {
        let r = Registry::builtin();
        for lang in [crate::Lang::En, crate::Lang::De, crate::Lang::Es, crate::Lang::Ar] {
            for first in [false, true] {
                let c = Catalog::new(lang);
                let mut p = Palette::default();
                p.query = c.t("cmd.arch.wall");
                p.extras = ["@q:a", "@fam:Wall Cabinet", "@fam:Wall Lamp"]
                    .map(|k| Extra { key: k.into(), ..Default::default() })
                    .to_vec();
                p.extras_for = Some(p.query.clone());
                p.extras_first = first;
                let it = p.items(&r, &c);
                assert_eq!(it[0], Item::Cmd("arch.wall".into()), "{lang:?} {first}");
                assert_eq!(it[1..4], [Item::Extra(0), Item::Extra(1), Item::Extra(2)], "{lang:?} {first}");
                // no command has this name: the host's order stays
                p.query.push_str(" x");
                p.extras_for = Some(p.query.clone());
                assert_eq!(p.items(&r, &c)[0] == Item::Extra(0), first || p.rows(&r, &c).is_empty(), "{lang:?}");
            }
        }
    }

    /// The title bar field opens this palette: typing a command's name finds it first, in the
    /// interface language, for the commands of the quick access toolbar.
    #[test]
    fn the_title_search_finds_toolbar_commands_in_english_and_russian() {
        let r = Registry::builtin();
        for lang in [crate::Lang::En, crate::Lang::Ru] {
            let c = Catalog::new(lang);
            for id in ["file.save", "edit.undo", "edit.redo", "edit.select_all", "arch.wall"] {
                let mut p = Palette::default();
                p.query = c.t(&format!("cmd.{id}"));
                assert!(!p.query.starts_with("cmd."), "{lang:?} {id}: no text");
                assert_eq!(p.items(&r, &c).first(), Some(&Item::Cmd(id.into())), "{lang:?} {id}");
            }
        }
    }

    #[test]
    fn dead_commands_are_not_rows() {
        let (r, c) = (Registry::builtin(), Catalog::new(crate::Lang::Ru));
        let mut p = Palette::default();
        p.live = Some(["arch.wall".to_string()].into_iter().collect());
        p.note_used("mod.move");
        assert_eq!(p.rows(&r, &c), ["arch.wall"]);
        p.query = crate::test_fx::fx("wall_pre").into();
        assert_eq!(p.rows(&r, &c), ["arch.wall"]);
        // an alias is live through its target
        let alias = r.all().iter().find_map(|x| x.alias.clone().map(|t| (x.id.clone(), t)));
        let (a, t) = alias.expect("catalog has aliases");
        p.live = Some([t].into_iter().collect());
        assert!(p.runs(&r, &a));
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn prefixes_scope_the_rows() {
        assert_eq!(scope("> wall"), (Scope::Commands, "wall"));
        assert_eq!(scope("@door"), (Scope::Elements, "door"));
        assert_eq!(scope("#Level 2"), (Scope::Views, "#Level 2"));
        assert_eq!(scope("wall"), (Scope::All, "wall"));
        let (r, c) = (Registry::builtin(), Catalog::new(crate::Lang::En));
        let mut p = Palette::default();
        p.query = "> wall".into();
        assert_eq!(p.rows(&r, &c).first().map(String::as_str), Some("arch.wall"));
        p.extras = vec![Extra { key: "@q:x".into(), ..Default::default() }];
        p.extras_for = Some(p.query.clone());
        assert!(p.items(&r, &c).iter().all(|i| matches!(i, Item::Cmd(_))), "> lists commands only");
        p.query = "@wall".into();
        assert!(p.rows(&r, &c).is_empty(), "@ lists model elements only");
    }

    #[test]
    fn rows_name_their_ribbon_place_in_english_too() {
        let r = Registry::builtin();
        let wall = r.get("arch.wall").unwrap();
        let en = Catalog::new(crate::Lang::En);
        let path = ribbon_path(&en, wall);
        assert!(path.contains('\u{203a}') && !path.contains("tab.") && !path.contains("rgroup."), "{path}");
        assert!(ribbon_path(&en, r.get("app.palette").unwrap()).is_empty());
        // an English word finds the command in another interface language
        let mut p = Palette::default();
        p.query = "wall".into();
        assert!(p.rows(&r, &Catalog::new(crate::Lang::Ru)).contains(&"arch.wall".to_string()));
    }

    /// The ceiling's name in every language finds the floor slab too, and each row says which
    /// one it makes; the floor's compact caption never reads as the ceiling.
    #[test]
    fn floor_and_ceiling_are_both_found_and_told_apart() {
        let r = Registry::builtin();
        let (floor, ceil) = (r.get("arch.floor").unwrap(), r.get("arch.ceiling").unwrap());
        for &lang in crate::Lang::listed() {
            let c = Catalog::new(lang);
            let (fl, cl) = (row_label(&c, floor), row_label(&c, ceil));
            assert!(fl != cl && fl.contains(" \u{b7} ") && cl.contains(" \u{b7} "), "{lang:?}: {fl} / {cl}");
            let tile = c.t("cmd.arch.floor.tile");
            assert_ne!(tile.to_lowercase(), c.t("cmd.arch.ceiling").to_lowercase(), "{lang:?}");
        }
        let de = Catalog::new(crate::Lang::De);
        let mut p = Palette::default();
        p.query = "Decke".into();
        let rows = p.rows(&r, &de);
        for id in ["arch.floor", "arch.ceiling"] {
            assert!(rows.iter().any(|x| x == id), "Decke: {id} missing in {rows:?}");
        }
        // what it makes finds it, in English too
        p.query = "slab at the level".into();
        assert_eq!(p.rows(&r, &Catalog::new(crate::Lang::En)).first().map(String::as_str), Some("arch.floor"));
    }
}
