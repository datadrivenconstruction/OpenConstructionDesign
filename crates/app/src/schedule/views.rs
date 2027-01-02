// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Schedule views: the project's stored schedules ([`MultiDef`]) as views. The project browser
//! lists them; one category opens in the schedule table, several in the project schedules
//! window; a sheet places one by key `sched:<id>` and draws its filters, sort and totals.
//! Every change is one undo step. The person and the assistant go through the same functions.

use super::multi::{self, ColSpec, MultiDef};
use super::ui::preset::Preset;
use super::{fmt, header_in, linked, tl, Cat, Kind, Table, Val};
use crate::editor::{Editor, OpFn};
use ddc_ui::i18n::Lang;

/// Sheet key prefix of a schedule view.
pub const PREFIX: &str = "sched:";

/// Sheet key of `d`. A view stored before views had numbers is named by its name until it is
/// placed ([`place_op`] gives it a number then).
pub fn key(d: &MultiDef) -> String {
    if d.id != 0 {
        format!("{PREFIX}{}", d.id)
    } else {
        format!("{PREFIX}n:{}", d.name)
    }
}

/// The view a sheet key names among `defs`.
pub fn find_key<'a>(defs: &'a [MultiDef], key: &str) -> Option<&'a MultiDef> {
    let rest = crate::schedule::bare_key(key).strip_prefix(PREFIX)?;
    if let Some(name) = rest.strip_prefix("n:") {
        return defs.iter().find(|d| d.name == name);
    }
    let id: u32 = rest.parse().ok().filter(|n| *n != 0)?;
    defs.iter().find(|d| d.id == id)
}

pub fn is_key(key: &str) -> bool {
    key.starts_with(PREFIX)
}

/// The next free view number.
pub fn next_id(defs: &[MultiDef]) -> u32 {
    defs.iter().map(|d| d.id).max().unwrap_or(0).saturating_add(1)
}

/// [`next_id`], past the numbers of the schedules that cannot be read.
pub fn new_id(ed: &Editor, defs: &[MultiDef]) -> u32 {
    let held = multi::unread(ed).iter().map(|u| u.id).max().unwrap_or(0);
    next_id(defs).max(held.saturating_add(1))
}

/// `base`, else `base 2`, `base 3`, ...: a name no other view has.
pub fn free_name(defs: &[MultiDef], base: &str) -> String {
    let base = base.trim();
    let taken = |n: &str| defs.iter().any(|d| d.name.trim() == n);
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|k| format!("{base} {k}"))
        .find(|n| !taken(n))
        .unwrap_or_default()
}

pub fn list(ed: &Editor) -> Vec<MultiDef> {
    multi::load(ed)
}

/// The view sheet key `key` names.
pub fn find(ed: &Editor, key: &str) -> Option<MultiDef> {
    find_key(&list(ed), key).cloned()
}

/// The view of one category's table as the schedule table lays it out: the shown columns in
/// their order, the filters, the sort, the groups and the totals.
pub fn def_of_preset(p: &Preset, tb: &Table, name: &str) -> MultiDef {
    let keys: Vec<String> = if p.columns.is_empty() {
        tb.cols.iter().map(|c| c.key.clone()).collect()
    } else {
        p.columns.clone()
    };
    let d = MultiDef {
        id: 0,
        name: name.trim().to_string(),
        cats: vec![p.cat],
        columns: keys.into_iter().map(ColSpec::Param).collect(),
        filters: p.filters.clone(),
        sort: p.sort.clone(),
        group: p.group.clone(),
        totals: p.subtotals,
        levels: match &p.scope {
            crate::schedule::Scope::Building => vec![],
            crate::schedule::Scope::Levels(ids) => ids.clone(),
        },
        format: p.format.clone(),
        links: false,
    };
    plain(&d, tb)
}

/// `d` with the numbers of its filters as a view stores them; `tb` is its category's table.
pub fn plain(d: &MultiDef, tb: &Table) -> MultiDef {
    let mut d = d.clone();
    multi::map_filters(&mut d.filters, &mut d.format, &|k| tb.numeric(k), &multi::plain_filter);
    d
}

/// How the schedule table shows `d`: one category and plain columns. A view over several
/// categories, with formula columns or linked models opens in the project schedules window instead.
pub fn preset_of_def(d: &MultiDef) -> Option<Preset> {
    if d.links {
        return None;
    }
    let [cat] = d.cats.as_slice() else { return None };
    let mut columns = vec![];
    for c in &d.columns {
        match c {
            ColSpec::Param(k) if k == "cat" => {}
            ColSpec::Param(k) => columns.push(k.clone()),
            ColSpec::Formula { .. } => return None,
        }
    }
    Some(Preset {
        cat: *cat,
        columns,
        group: d.group.clone(),
        sort: d.sort.clone(),
        filters: d.filters.clone(),
        subtotals: d.totals,
        scope: d.scope(),
        format: d.format.clone(),
    })
}

/// Name a new view of `cat` gets: the category's title in `lang`.
pub fn default_name(cat: Cat, lang: Lang) -> String {
    cat.title_in(lang)
}

/// Stores `def` as a new view (next number, a free name) in one undo step.
pub fn create(ed: &mut Editor, mut def: MultiDef) -> Result<MultiDef, String> {
    let mut defs = list(ed);
    def.id = new_id(ed, &defs);
    let base = match def.name.trim() {
        "" => {
            let lang = crate::ui_lang();
            def.cats.first().map_or_else(|| tl(lang, "schv.default"), |c| default_name(*c, lang))
        }
        n => n.to_string(),
    };
    def.name = free_name(&defs, &base);
    defs.push(def.clone());
    multi::save(ed, &defs)?;
    Ok(def)
}

/// Writes `def` over view `key`, keeping that view's name and number (one without a number
/// gets one); one undo step. The view's key after it, and whether anything was written.
pub fn update(ed: &mut Editor, key: &str, def: &MultiDef) -> Result<(String, bool), String> {
    let mut defs = list(ed);
    let next = new_id(ed, &defs);
    let Some(i) = find_key(&defs, key).and_then(|d| defs.iter().position(|x| std::ptr::eq(x, d))) else {
        return Err(crate::tr("schv.gone", &[]));
    };
    let d = &defs[i];
    let id = if d.id == 0 { next } else { d.id };
    let new = MultiDef { id, name: d.name.clone(), ..def.clone() };
    let k = self::key(&new);
    if *d == new {
        return Ok((k, false));
    }
    defs[i] = new;
    multi::save(ed, &defs).map(|w| (k, w))
}

/// Deletes view `key` and its placements on sheets in one undo step; its name.
pub fn remove(ed: &mut Editor, key: &str) -> Result<String, String> {
    let defs = list(ed);
    let Some(gone) = find_key(&defs, key).cloned() else {
        return Err(crate::tr("schv.gone", &[]));
    };
    let keep: Vec<MultiDef> = defs.into_iter().filter(|d| *d != gone).collect();
    let text = multi::text_with(ed, &keep)?;
    let k = self::key(&gone);
    let op = OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
        m.set_schedule_defs(&text)?;
        for (sheet, _) in m.sheets()? {
            for (pid, p) in m.schedule_places(sheet)? {
                if crate::schedule::bare_key(&p.schedule) == k {
                    m.delete_schedule_place(pid)?;
                }
            }
        }
        Ok(())
    }));
    ed.run_op(op).map_err(|e| e.to_string())?;
    Ok(gone.name)
}

/// The placement key to store for sheet key `key`, and the definitions text to write first when
/// the view gets its number now (a view stored before views had numbers).
pub fn place_key(ed: &Editor, key: &str) -> Option<(String, Option<String>)> {
    let mut defs = list(ed);
    let d = find_key(&defs, key)?.clone();
    // the placement keeps the levels the view lists now
    let levels = d.scope().suffix();
    let mark = crate::schedule::SCOPE_MARK;
    if d.id != 0 {
        return Some((format!("{}{mark}{levels}", self::key(&d)), None));
    }
    let id = new_id(ed, &defs);
    if let Some(x) = defs.iter_mut().find(|x| **x == d) {
        x.id = id;
    }
    Some((format!("{PREFIX}{id}{mark}{levels}"), Some(multi::text_with(ed, &defs).ok()?)))
}

/// Name of the view a sheet key names; `None` when it was deleted.
pub fn title(ed: &Editor, key: &str) -> Option<String> {
    if let Some(d) = find_key(&list(ed), key) {
        return Some(d.name.clone());
    }
    let id = crate::schedule::bare_key(key).strip_prefix(PREFIX)?.parse::<u32>().ok().filter(|n| *n != 0)?;
    multi::unread(ed).iter().find(|u| u.id == id).map(multi::Unread::label)
}

/// The table a sheet draws for view `key`: the view's columns, filters, sort, groups and
/// totals over the building's rows, words in `lang`.
pub fn sheet_table(ed: &Editor, key: &str, lang: Lang) -> Option<ddc_io::sheets::Table> {
    let (def, scope) = placed_def(ed, key)?;
    Some(laid_table(ed, &def, scope.as_ref(), lang))
}

/// The view a sheet key names and the levels it lists there.
fn placed_def(ed: &Editor, key: &str) -> Option<(MultiDef, Option<crate::schedule::Scope>)> {
    let defs = list(ed);
    // a placed view may list other levels than the view itself
    // a name may hold the mark: only a readable scope is cut off
    let (key, scope) = match crate::schedule::split_scope(key) {
        (base, Some(s)) => (base, Some(s)),
        _ => (key, None),
    };
    let def = find_key(&defs, key)?;
    // placed before there was a scope: each category shows the levels it showed then
    let scope = scope.or_else(|| (!def.levels.is_empty()).then(|| def.scope()));
    Some((def.clone(), scope))
}

/// Whether the linked models in the schedules of `sheets` are read; starts what is not.
/// Paper asks this until it is `Yes`, so the window lives on while they are read.
pub fn links_ready(ed: &Editor, sheets: &[i64]) -> linked::Ready {
    let lang = crate::doc_lang::doc_lang(&ed.model);
    let mut asked = std::collections::HashSet::new();
    for &id in sheets {
        for (_, p) in ed.model.schedule_places(id).unwrap_or_default() {
            let k = p.schedule.split(['@', '#']).next().unwrap_or_default();
            if !is_key(k) || !asked.insert(k.to_string()) {
                continue;
            }
            let Some((def, scope)) = placed_def(ed, k).filter(|d| d.0.links) else { continue };
            if matches!(scope, Some(crate::schedule::Scope::Levels(_))) {
                continue;
            }
            let got = linked::live(|| linked::tables(ed, &def.cats, lang)).0.ready();
            if got != linked::Ready::Yes {
                return got;
            }
        }
    }
    linked::Ready::Yes
}

/// The total line of a drawn schedule; `None` when it has no totals.
fn total_line(m: &multi::Multi, laid: &super::ui::preset::Laid, cols: &[usize], u: crate::units::Units, lang: Lang) -> Option<Vec<String>> {
    let tot = multi::totals(m, laid);
    if tot.is_empty() || cols.is_empty() {
        return None;
    }
    let mut line: Vec<String> = cols
        .iter()
        .map(|&j| match tot.get(j).copied().flatten() {
            Some(x) if m.table.cols[j].kind != Kind::Text => {
                let part = multi::partial(m, &laid.ord, j);
                super::sum_text(x, fmt(&Val::N(x), m.table.cols[j].kind, u), part.as_ref(), lang)
            }
            _ => String::new(),
        })
        .collect();
    if line[0].is_empty() {
        line[0] = tl(lang, "sch.total").replace("{n}", &laid.ord.len().to_string());
    }
    Some(line)
}

pub fn laid_table(ed: &Editor, def: &MultiDef, scope: Option<&crate::schedule::Scope>, lang: Lang) -> ddc_io::sheets::Table {
    let u = ed.tool.units;
    let m = multi::build_def(ed, def, lang, scope);
    let laid = multi::lay(&m, u);
    // one category: its name is the title, a category column would repeat it on every row
    let single = def.cats.len() == 1 && !def.columns.iter().any(|c| *c == ColSpec::Param("cat".into()));
    let cols: Vec<usize> = laid.cols.iter().copied().filter(|&j| !(single && j == 0)).collect();
    let cell = |v: &Val, j: usize| fmt(v, m.table.cols[j].kind, u);
    let mut rows: Vec<Vec<String>> = laid
        .ord
        .iter()
        .map(|&i| cols.iter().map(|&j| cell(&m.table.rows[i as usize].vals[j], j)).collect())
        .collect();
    let mut swatches = vec![];
    if !def.format.is_empty() {
        let of = |i: u32| super::paint::fills(&m.table, &m.table.rows[i as usize], &cols, u);
        swatches.extend(laid.ord.iter().map(|&i| ddc_io::sheets::Swatch::Cells(of(i))));
    }
    rows.extend(total_line(&m, &laid, &cols, u, lang));
    if !swatches.is_empty() {
        swatches.resize(rows.len(), ddc_io::sheets::Swatch::Cells(vec![]));
    }
    // a filter that cannot act leaves every row in: the paper says so
    let mut lost: String = m.lost.iter().map(|l| format!(" \u{b7} {l}")).collect();
    // on screen only: paper waits for the linked models
    for n in &m.reading {
        let k = if m.stale.contains(n) { "schm.links.stale" } else { "schm.links.reading" };
        lost.push_str(&format!(" \u{b7} {}", crate::tr_in(lang, k, &[("n", n)])));
    }
    ddc_io::sheets::Table {
        title: format!("{} ({}){lost}", def.name, multi::scope_words(ed, &def.cats, scope, lang)),
        header: cols.iter().map(|&j| header_in(&m.table.cols[j], u, lang)).collect(),
        rows,
        swatches,
    }
}

/// What the browser section asks the shell to do.
#[derive(Clone, Debug, PartialEq)]
pub enum BrowserAct {
    Open(String),
    Delete(String),
    New(Cat),
}

/// The categories a new schedule can list, beside the pointer once `ask` is set; the one picked.
fn new_menu(ui: &egui::Ui, th: &ddc_ui::Theme, ask: bool) -> Option<Cat> {
    let id = egui::Id::new("schv.new.menu");
    let mut pick = None;
    egui::Popup::new(id, ui.ctx().clone(), egui::PopupAnchor::PointerFixed, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .open_memory(ask.then_some(egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(NEW_MENU_W);
            egui::ScrollArea::vertical().max_height(NEW_MENU_H).show(ui, |ui| {
                for c in Cat::ALL {
                    let tone = ddc_ui::widgets::MenuTone::Normal;
                    if ddc_ui::widgets::menu_item(ui, th, &c.title(), "", tone, true).clicked() {
                        pick = Some(c);
                        ui.close();
                    }
                }
            });
        });
    pick
}

const NEW_MENU_W: f32 = 220.0;
const NEW_MENU_H: f32 = 360.0;

/// "Schedules" in the project browser: one row per view (click opens it, drag puts it on the
/// open sheet), a context menu and the add row. Returns the rows found and the asked action.
pub fn browser(
    ui: &mut egui::Ui,
    th: &ddc_ui::Theme,
    icons: &mut ddc_ui::icons::IconCache,
    ed: &Editor,
    found: &dyn Fn(&str) -> bool,
    searching: bool,
    open_now: Option<&str>,
) -> (usize, Option<BrowserAct>) {
    use crate::shell::panels::browser_sec;
    // the definitions are read once per model state, not every frame
    let ck = egui::Id::new("ddc.browser.schedule_views");
    let rk = ed.cache_key();
    type Read = ((u64, u64), Vec<MultiDef>, Vec<multi::Unread>);
    let (_, defs, lost) = match ui.data(|d| d.get_temp::<Read>(ck)).filter(|c| c.0 == rk) {
        Some(c) => c,
        None => {
            let c: Read = (rk, list(ed), multi::unread(ed));
            ui.data_mut(|m| m.insert_temp(ck, c.clone()));
            c
        }
    };
    let lost: Vec<&multi::Unread> = lost.iter().filter(|u| found(&u.name)).collect();
    let n = lost.len();
    let shown: Vec<&MultiDef> = defs.iter().filter(|d| found(&d.name)).collect();
    if searching && shown.is_empty() && lost.is_empty() {
        return (0, None);
    }
    let head = crate::tr("schv.browser", &[]);
    let add = crate::tr("schv.new", &[]);
    let add_tip = crate::tr("schv.new_tip", &[]);
    let sec = browser_sec::section(ui, th, "browser.schedule_views", &head, Some(shown.len() + n), Some(&add_tip));
    let mut act = None;
    if !sec.open {
        return (shown.len() + n, new_menu(ui, th, sec.add).map(BrowserAct::New));
    }
    let tip = crate::tr("schv.row_tip", &[]);
    for d in &shown {
        let k = key(d);
        let on = open_now == Some(k.as_str());
        let n = d.cats.len();
        let right = if n == 1 { String::new() } else { n.to_string() };
        let r = browser_sec::row(ui, th, icons, Some("schedules"), &d.name, &right, on, 0, egui::Sense::click_and_drag());
        r.dnd_set_drag_payload(crate::sheet_view::Payload::Schedule(k.clone()));
        if r.dragged() {
            if let Some(p) = ui.ctx().pointer_latest_pos() {
                egui::Area::new(egui::Id::new("schv.dnd"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(p + egui::vec2(14.0, 8.0))
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(&d.name));
                    });
            }
        }
        let r = r.on_hover_text(&tip);
        if r.clicked() {
            act = Some(BrowserAct::Open(k.clone()));
        }
        r.context_menu(|ui| {
            use crate::ctx_menu;
            if ctx_menu::item_icon(ui, th, Some("open"), &crate::tr("browser.open", &[]), ctx_menu::OPEN).clicked() {
                act = Some(BrowserAct::Open(k.clone()));
                ui.close();
            }
            ddc_ui::widgets::menu_divider(ui, th);
            if ctx_menu::item_icon(ui, th, Some("delete"), &crate::tr("browser.delete", &[]), ctx_menu::DELETE).clicked() {
                act = Some(BrowserAct::Delete(k.clone()));
                ui.close();
            }
        });
    }
    for u in &lost {
        browser_sec::row(ui, th, icons, Some("warning"), &u.label(), "", false, 0, egui::Sense::hover());
    }
    let ask = !searching && browser_sec::add_row(ui, th, &add, &add_tip);
    if let Some(c) = new_menu(ui, th, ask || sec.add) {
        act = Some(BrowserAct::New(c));
    }
    (shown.len() + n, act)
}

#[cfg(test)]
#[path = "views_tests.rs"]
mod tests;
