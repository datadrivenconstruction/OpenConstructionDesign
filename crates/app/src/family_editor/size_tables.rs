// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tables tab of the family editor: the size tables of the family as a grid, one row edited at a
//! time, CSV and spreadsheet paste in and out, parameters from the columns and types from the
//! rows. Every action is one undo step of the document.

use std::sync::Arc;

use ddc_geom::component::catalog::{self, CatalogError};
use ddc_geom::component::table::{self, Mode, RowTypes, Table as SizeTable};
use ddc_geom::component::{Family, FamilyError};
use ddc_io::num_file::{detect_mark, Mark};
use ddc_ui::widgets::field::{decimal_mark, NumberFormat};
use ddc_ui::widgets::{self, Cell, RowState, Table};
use ddc_ui::{Catalog, Theme};

use super::tabs::{btn, hint, hint_text, menu_rows, num_col, pick_idx, picked_row, section_gap, text_col, NUM_COL_W};
use super::{catalog_import, Project, Session};
use crate::ui_kit::KitScroll;

/// Height of the grid: the form of the picked row stays in view under it, the rest scrolls.
const GRID_H: f32 = 160.0;

#[derive(Default)]
pub struct Panel {
    /// The table shown.
    sel: String,
    /// Name the next import takes.
    name: String,
    /// Key columns of the next import, separated by commas.
    keys: String,
    csv: String,
    /// Type names, `DN{DN}`.
    pattern: String,
    mode: usize,
    row: Option<usize>,
    cells: Vec<String>,
    /// The table `cells` were read from.
    of: Option<Arc<SizeTable>>,
}

/// Reads the box text as table `name`. Keys left empty stay as they are in `old`, else the first
/// column is the key; a column keeps the kind of its parameter or of the same column of `old`.
pub fn import(
    f: &Family,
    old: Option<&SizeTable>,
    name: &str,
    keys: &str,
    csv: &str,
    length: &str,
) -> Result<(SizeTable, Vec<CatalogError>), CatalogError> {
    let sheet = catalog::read_sheet(csv)?;
    let mark = if sheet.comma_separated() { Some(Mark::Point) } else { detect_mark(sheet.all_number_cells()) };
    let num = catalog_import::reader(mark);
    let kind = |n: &str| {
        let was = || old.and_then(|t| t.column(n).map(|c| t.cols[c].kind));
        f.param(n).map(|p| p.kind).or_else(was)
    };
    let keys: Vec<String> = keys.split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
    if keys.is_empty() {
        let was: Vec<String> = old.map(|t| t.keys().map(|c| c.name.clone()).collect()).unwrap_or_default();
        let read = |keys: &[String]| table::import(&sheet, &table::Import { name, keys, length, num: &num, kind: &kind });
        if let (false, Ok(t)) = (was.is_empty(), read(&was)) {
            return Ok(t);
        }
    }
    table::import(&sheet, &table::Import { name, keys: &keys, length, num: &num, kind: &kind })
}

/// Cell texts as typed, as the table reads them. Numbers are read as the family values are: a
/// point is a decimal in every language, so one family has one rule.
fn typed(t: &SizeTable, cells: &[String], nf: NumberFormat) -> Vec<String> {
    let one = |(i, s): (usize, &String)| match t.cols.get(i) {
        Some(c) if !c.kind.is_text() => {
            ddc_ui::numparse::parse(s, decimal_mark(nf)).map_or_else(|_| s.clone(), |v| v.to_string())
        }
        _ => s.clone(),
    };
    cells.iter().enumerate().map(one).collect()
}

/// A number cell with the decimal mark of the language.
fn shown(t: &SizeTable, row: usize, col: usize, nf: NumberFormat) -> String {
    let s = t.cell(row, col);
    if t.cols[col].kind.is_text() {
        s
    } else {
        s.replace('.', &nf.decimal.to_string())
    }
}

fn refused(t: &str, msg: String) -> FamilyError {
    FamilyError::Param { name: t.into(), msg }
}

pub(super) fn show(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session, f: &Family, project: &Project) {
    let nf = NumberFormat::for_lang(cat.lang);
    hint(ui, th, cat, "fe.table.help");
    if !f.tables.is_empty() {
        let names: Vec<String> = f.tables.iter().map(|t| t.name.clone()).collect();
        let mut at = names.iter().position(|n| *n == s.f.tb.sel).unwrap_or(0);
        if names.len() > 1 {
            ddc_ui::widgets::field::in_row_named(&cat.t("fe.tab.tables"), || pick_idx(ui, th, "fe.table.pick", &mut at, &names));
        }
        let t = f.tables[at].clone();
        if s.f.tb.sel != t.name {
            s.f.tb.sel.clone_from(&t.name);
            s.f.tb.name.clone_from(&t.name);
            s.f.tb.row = None;
        }
        grid(ui, th, cat, s, &t, nf);
        row_form(ui, th, cat, s, &t, nf);
        section_gap(ui);
        links(ui, th, cat, s, f, &t);
        section_gap(ui);
    }
    let t = f.tables.iter().find(|t| t.name == s.f.tb.sel).cloned();
    exchange(ui, th, cat, s, f, t.as_deref(), project);
}

fn grid(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session, t: &Arc<SizeTable>, nf: NumberFormat) {
    let titles: Vec<String> = t.cols.iter().map(|c| if c.key { format!("{} *", c.title()) } else { c.title() }).collect();
    let cols: Vec<widgets::Column<'_>> = titles
        .iter()
        .zip(&t.cols)
        .map(|(n, c)| if c.kind.is_text() { text_col(n).fixed(NUM_COL_W) } else { num_col(n) })
        .collect();
    let mut sort = None;
    let sel = s.f.tb.row;
    let id = format!("fe.table.{}", t.name);
    // many columns: the grid is as wide as they need and scrolls sideways
    let out = egui::ScrollArea::horizontal()
        .id_salt("fe_table_x")
        .kit_show(ui, |ui| {
            let w = NUM_COL_W * cols.len() as f32 + ui.spacing().scroll.allocated_width();
            ui.set_width(w.max(ui.available_width()));
            Table::new(id, &cols, t.rows()).max_height(GRID_H).show(
                ui,
                th,
                &mut sort,
                |r| if Some(r) == sel { RowState::Selected } else { RowState::Normal },
                |r, c| {
                    let text = shown(t, r, c, nf);
                    if t.cols[c].kind.is_text() { Cell::text(text) } else { Cell::num(text, "") }
                },
            )
        })
        .inner;
    if let Some(r) = picked_row(&out, sel, t.rows()) {
        s.f.tb.row = Some(r);
        s.f.tb.of = None;
    }
    ui.label(size_text(cat, t));
}

fn size_text(cat: &Catalog, t: &SizeTable) -> String {
    cat.tf("fe.table.size", &[("rows", &t.rows().to_string()), ("cols", &t.cols.len().to_string())])
}

fn row_form(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session, t: &Arc<SizeTable>, nf: NumberFormat) {
    let p = &mut s.f.tb;
    if !p.of.as_ref().is_some_and(|o| Arc::ptr_eq(o, t)) {
        p.row = p.row.filter(|r| *r < t.rows());
        p.cells = (0..t.cols.len()).map(|c| p.row.map_or_else(String::new, |r| shown(t, r, c, nf))).collect();
        p.of = Some(t.clone());
    }
    ui.horizontal_wrapped(|ui| {
        for (c, text) in t.cols.iter().zip(p.cells.iter_mut()) {
            ui.label(c.title());
            ui.add(egui::TextEdit::singleline(text).desired_width(70.0));
        }
    });
    let row = p.row;
    let mut new = None;
    ui.horizontal(|ui| {
        if btn(ui, th, &cat.t("fe.add")).clicked() {
            new = Some(t.with_row(None, &typed(t, &p.cells, nf)));
        }
        if let Some(r) = row {
            if btn(ui, th, &cat.t("fe.apply")).clicked() {
                new = Some(t.with_row(Some(r), &typed(t, &p.cells, nf)));
            }
            if btn(ui, th, &cat.t("fe.remove")).clicked() {
                new = Some(t.without_row(r));
            }
        }
    });
    let added = t.rows();
    if let Some(r) = new {
        let grew = r.as_ref().is_ok_and(|n| n.rows() > added);
        let r = r.map_err(|m| refused(&t.name, m)).and_then(|t| s.doc.set_table(&t));
        if r.is_ok() && grew {
            s.f.tb.row = Some(added);
        }
        s.apply(cat, r);
    }
}

/// Parameters from the columns, types from the rows, removal of the table.
fn links(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session, f: &Family, t: &Arc<SizeTable>) {
    ui.horizontal_wrapped(|ui| {
        let modes = ["fe.table.exact", "fe.table.lower", "fe.table.upper", "fe.table.linear"].map(|k| cat.t(k));
        ddc_ui::widgets::field::in_row_named(&cat.t("fe.table.keys"), || pick_idx(ui, th, "fe.table.mode", &mut s.f.tb.mode, &modes));
        if btn(ui, th, &cat.t("fe.table.link")).clicked() {
            let r = s.doc.link_table(f, t, Mode::ALL[s.f.tb.mode.min(3)]);
            s.apply(cat, r);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut s.f.tb.pattern)
                // the hint shows a place as it is typed
                .hint_text(cat.tf("fe.table.pattern", &[("DN", "{DN}")]))
                .desired_width(160.0),
        );
        if btn(ui, th, &cat.t("fe.table.types")).clicked() {
            let types = table::types_from_rows(f, t, Some(&s.f.tb.pattern)).map_err(|m| refused(&t.name, m));
            make_types(cat, s, f, types);
        }
        if btn(ui, th, &cat.t("fe.table.remove")).clicked() {
            if let Some(st) = s.doc.find("table", &t.name) {
                let r = s.doc.remove_stmt(&st);
                s.apply(cat, r);
            }
        }
    });
}

/// Writes the types of the rows, one undo step, and says how many are new, changed and unchanged.
fn make_types(cat: &Catalog, s: &mut Session, f: &Family, types: Result<RowTypes, FamilyError>) {
    let r = types.and_then(|x| s.doc.set_types(f, &x.types).map(|()| x));
    let told = r.as_ref().ok().map(|x| {
        let n = [x.added, x.changed(), x.same].map(|n| n.to_string());
        cat.tf("fe.table.types_done", &[("added", &n[0]), ("changed", &n[1]), ("same", &n[2])])
    });
    s.apply(cat, r.map(drop));
    if let Some(m) = told {
        s.msg = Some((false, m));
    }
}

/// A text this long is not laid out in a text box: some megabytes of it stop the window.
const BOX_MAX: usize = 100_000;

/// The beginning of a text too long for a text box, read only; false for a text that fits.
pub(super) fn long_text(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, text: &str) -> bool {
    if text.len() <= BOX_MAX {
        return false;
    }
    hint_text(ui, th, &cat.tf("fe.text.long", &[("n", &text.len().to_string())]));
    let end = (0..=2000).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
    let mut head = &text[..end];
    ui.add(egui::TextEdit::multiline(&mut head).code_editor().desired_rows(6).desired_width(f32::INFINITY));
    true
}

/// Takes a long paste for the box `id` out of the input before the box lays it out.
fn long_paste(ui: &egui::Ui, id: egui::Id) -> Option<String> {
    if !ui.memory(|m| m.has_focus(id)) {
        return None;
    }
    ui.input_mut(|i| {
        let at = i.events.iter().position(|e| matches!(e, egui::Event::Paste(t) if t.len() > BOX_MAX))?;
        match i.events.remove(at) {
            egui::Event::Paste(t) => Some(t),
            _ => None,
        }
    })
}

/// CSV out and in; the box takes a pasted spreadsheet range as it is.
fn exchange(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &Catalog,
    s: &mut Session,
    f: &Family,
    t: Option<&SizeTable>,
    project: &Project,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(cat.t("fe.col.name"));
        ui.add(egui::TextEdit::singleline(&mut s.f.tb.name).hint_text("Sizes").desired_width(110.0));
        ui.label(cat.t("fe.table.keys"));
        ui.add(egui::TextEdit::singleline(&mut s.f.tb.keys).desired_width(110.0));
        let more = cat.t("fe.csv.more");
        let ctx = ui.ctx().clone();
        let menu = widgets::with_icons(&ctx, |icons| widgets::icon_button(ui, icons, th, "context-menu", false, &more));
        let mut rows = vec![cat.t("fe.csv.open_file")];
        if t.is_some() {
            rows.extend(["fe.csv.export", "fe.csv.copy", "fe.csv.save_file"].map(|k| cat.t(k)));
        }
        let row = menu_rows(&menu, th, &rows).or_else(|| crate::file_pick::ready("ui:size-csv").then_some(0));
        match (row, t) {
            (Some(0), _) => {
                if let Some(p) = crate::file_pick::Dlg::new().add_filter("CSV", &["csv", "txt"]).pick_file_for("ui:size-csv") {
                    match ddc_model::fs::read_to_string(&p) {
                        Ok(x) => s.f.tb.csv = catalog::strip_bom(&x).to_string(),
                        Err(e) => s.msg = Some((true, crate::fault::io(&e))),
                    }
                }
            }
            (Some(1), Some(t)) => s.f.tb.csv = t.csv(),
            (Some(2), Some(t)) => ui.ctx().copy_text(t.csv()),
            (Some(3), Some(t)) => {
                if let Some(p) = crate::file_pick::Dlg::new()
                    .add_filter("CSV", &["csv"])
                    .set_file_name(format!("{}.csv", t.name))
                    .save_file()
                {
                    let text = t.csv_file(crate::units::decimal_comma(crate::ui_lang()));
                    s.msg = ddc_io::fsutil::replace_durably_bytes(&p, text.as_bytes()).err().map(|e| (true, e));
                }
            }
            _ => {}
        }
        if btn(ui, th, &cat.t("fe.csv.import")).clicked() {
            take(cat, s, f, project.length_unit());
        }
    });
    let id = ui.make_persistent_id("fe_table_csv");
    if let Some(t) = long_paste(ui, id) {
        s.f.tb.csv = t;
    }
    if long_text(ui, th, cat, &s.f.tb.csv) {
        if btn(ui, th, &cat.t("fe.remove")).clicked() {
            s.f.tb.csv.clear();
        }
        return;
    }
    ui.add(
        egui::TextEdit::multiline(&mut s.f.tb.csv)
            .id(id)
            .hint_text("DN (mm),D (mm),N\n50,165,4\n80,200,8")
            .code_editor()
            .desired_rows(6)
            .desired_width(f32::INFINITY),
    );
}

/// The box becomes the table of that name, one undo step.
pub(super) fn take(cat: &Catalog, s: &mut Session, f: &Family, length: &str) {
    let name = match s.f.tb.name.trim() {
        "" => "Sizes".to_string(),
        n => n.to_string(),
    };
    let old = f.tables.iter().find(|t| t.name == name);
    match import(f, old.map(|t| &**t), &name, &s.f.tb.keys, &s.f.tb.csv, length) {
        Err(e) => s.msg = Some((true, crate::fault::table(&e))),
        Ok((t, warnings)) => {
            let r = s.doc.set_table(&t);
            let ok = r.is_ok();
            s.apply(cat, r);
            if ok {
                s.f.tb.sel.clone_from(&name);
                s.f.tb.name = name;
                s.f.tb.keys.clear();
                s.f.tb.row = None;
                let mut m = size_text(cat, &t);
                for w in warnings {
                    m += "\n";
                    m += &cat.tf("fe.csv.warning", &[("msg", &w.to_string())]);
                }
                s.msg = Some((false, m));
            }
        }
    }
}

/// The editor on the Tables tab for the UI pictures: a table of `rows` sizes, or none for 0.
pub(crate) fn demo(rows: usize) -> Result<(), String> {
    let empty = rows == 0;
    let mut text = String::from("family Coupling\ncategory generic\nhost none\nparam DN length type 50mm\n");
    if !empty {
        text += "table Sizes cols(key DN length mm, D length mm, L length mm, Bolts int, Article text) rows(";
        for k in 1..=rows {
            let end = if k < rows { "; " } else { ")\n" };
            let n = k * if rows < 5 { 50 } else { 10 };
            text += &format!("{n}, {}.5, {}, {}, \"C-{n}\"{end}", n * 9 / 5 + 22, n + 12, 4 + n / 100 * 4);
        }
        text += "param D length type = lookup(Sizes, D, DN)\nparam L length type = lookup(Sizes, L, DN)\n";
        text += "extrude Body circle(0mm, 0mm, D / 2) z(0mm, L)\ntype \"DN50\" DN=50mm\n";
    }
    let doc = ddc_geom::component::doc::FamDoc::new(text);
    doc.family().map_err(|e| e.to_string())?;
    super::with(|st| {
        let mut s = Session::new(doc, None);
        s.tab = super::Tab::Tables;
        s.f.tb.sel = if empty { String::new() } else { "Sizes".into() };
        s.f.tb.name = "Sizes".into();
        s.f.tb.row = (!empty).then_some(rows.saturating_sub(1).min(4));
        st.open = true;
        st.docs.push(s);
        st.active = st.docs.len() - 1;
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_geom::component::doc::FamDoc;
    use ddc_geom::component::{Category, Hosting};
    use ddc_ui::Lang;

    fn session() -> Session {
        let mut s = Session::new(FamDoc::blank("Coupling", Category::Generic, Hosting::None), None);
        s.refresh();
        s
    }

    fn family(s: &Session) -> Family {
        s.doc.family().unwrap()
    }

    /// A range pasted from a spreadsheet becomes a table, its columns parameters, its rows types;
    /// three actions are three undo steps.
    #[test]
    fn a_pasted_range_becomes_table_parameters_and_types() {
        let cat = Catalog::new(Lang::En);
        let mut s = session();
        let start = s.doc.text().to_string();
        s.f.tb.csv = "DN (mm)\tD (mm)\tNote\n50\t165,5\ta\n80\t200\tb\n".into();
        let f = family(&s);
        take(&cat, &mut s, &f, "mm");
        assert_eq!(s.msg.as_ref().map(|m| m.0), Some(false), "{:?}", s.msg);
        let f = family(&s);
        let t = f.tables[0].clone();
        assert_eq!((t.name.as_str(), t.rows(), t.cell(0, 1).as_str()), ("Sizes", 2, "165.5"));
        s.doc.link_table(&f, &t, Mode::Exact).unwrap();
        let f = family(&s);
        let types = table::types_from_rows(&f, &t, None).unwrap();
        make_types(&cat, &mut s, &f, Ok(types));
        assert_eq!(s.msg, Some((false, "2 new, 0 changed, 0 unchanged types".into())));
        let f = family(&s);
        let r = f.resolve(f.type_values("DN80").unwrap(), &[]).unwrap();
        assert!((r.num("D").unwrap() - 0.2).abs() < 1e-12);
        assert_eq!(r.texts["Note"], "b");
        for _ in 0..3 {
            assert!(s.doc.undo());
        }
        assert_eq!(s.doc.text(), start);
    }

    /// Importing again keeps the key columns, and a row is typed with the marks of the language.
    #[test]
    fn a_second_import_keeps_the_keys_and_rows_take_local_numbers() {
        let cat = Catalog::new(Lang::De);
        let mut s = session();
        s.f.tb.keys = "DN, PN".into();
        s.f.tb.csv = "DN (mm);PN;T (mm)\n50;10;6,3\n50;16;8\n".into();
        let f = family(&s);
        take(&cat, &mut s, &f, "mm");
        s.f.tb.csv = "PN;DN (mm);T (mm)\n10;50;6\n16;50;9\n".into();
        let f = family(&s);
        take(&cat, &mut s, &f, "mm");
        let t = family(&s).tables[0].clone();
        assert_eq!(t.keys().map(|c| c.name.clone()).collect::<Vec<_>>(), ["PN", "DN"]);
        let row = typed(&t, &["25".into(), "50".into(), "10,5".into()], NumberFormat::for_lang(Lang::De));
        let t = t.with_row(None, &row).unwrap();
        assert_eq!((t.rows(), t.cell(2, 2).as_str()), (3, "10.5"));
    }

    /// The same text gives the same number in a table cell and in a family value.
    #[test]
    fn a_table_cell_reads_a_number_as_a_family_value_does() {
        use ddc_geom::component::{Kind, Value};
        let cat = Catalog::new(Lang::En);
        let mut s = session();
        s.f.tb.csv = "DN (mm)\tD (mm)\n50\t165\n".into();
        let f = family(&s);
        take(&cat, &mut s, &f, "mm");
        let t = family(&s).tables[0].clone();
        for (lang, text, want) in [
            (Lang::De, "1.200", 1.2),
            (Lang::De, "1,125", 1.125),
            (Lang::De, "2.50", 2.5),
            (Lang::De, "1200", 1200.0),
            (Lang::En, "1.200", 1.2),
            (Lang::En, "1200", 1200.0),
        ] {
            let nf = NumberFormat::for_lang(lang);
            let cell: f64 = typed(&t, &["50".into(), text.into()], nf)[1].parse().unwrap();
            let Ok(Some(Value::Num(value))) = super::super::tabs::trial_value(Kind::Number, text, nf, false) else {
                panic!("{lang:?} {text}: no family value")
            };
            assert!((cell - want).abs() < 1e-9, "{lang:?} {text}: cell {cell}");
            assert!((cell - value).abs() < 1e-9, "{lang:?} {text}: cell {cell}, value {value}");
        }
    }

    fn letters(s: &egui::Shape) -> usize {
        match s {
            egui::Shape::Text(t) => t.galley.text().chars().count(),
            egui::Shape::Vec(v) => v.iter().map(letters).sum(),
            _ => 0,
        }
    }

    /// The longest table stays workable: in, linked, drawn on both tabs that show it, edited. The
    /// types have the limit of a program-defined family and are refused in words.
    #[test]
    fn twenty_thousand_rows_do_not_freeze_the_editor() {
        use std::io::Write;
        let cat = Catalog::new(Lang::En);
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Comfortable);
        let project = Project { families: vec![], drafts: vec![], imperial: false };
        let mut csv = String::from("DN (mm)");
        for c in 1..20 {
            csv += &format!(",C{c} (mm)");
        }
        for r in 1..=table::MAX_ROWS {
            csv += &format!("\n{r}");
            for c in 1..20 {
                csv += &format!(",{}", r * 10 + c);
            }
        }
        let mut s = session();
        let ctx = ddc_ui::theme::headless_ctx();
        let mut slow: Vec<(&str, f64)> = vec![];
        let mut step = |what: &'static str, s: &mut Session, run: &mut dyn FnMut(&mut Session)| {
            let t = web_time::Instant::now();
            run(s);
            slow.push((what, t.elapsed().as_secs_f64() * 1e3));
        };
        s.f.tb.csv = csv;
        step("import", &mut s, &mut |s| {
            let f = family(s);
            take(&cat, s, &f, "mm");
        });
        assert_eq!(s.msg.as_ref().map(|m| m.0), Some(false), "{:?}", s.msg);
        step("link", &mut s, &mut |s| {
            let f = family(s);
            s.doc.link_table(&f, &f.tables[0], Mode::Exact).unwrap();
        });
        let f = family(&s);
        assert_eq!(f.tables[0].rows(), table::MAX_ROWS);
        let before = s.doc.text().to_string();
        let types = table::types_from_rows(&f, &f.tables[0], None).map_err(|m| refused("Sizes", m));
        make_types(&cat, &mut s, &f, types);
        assert_eq!((s.msg.as_ref().unwrap().0, s.doc.text()), (true, before.as_str()));
        assert!(s.msg.as_ref().unwrap().1.contains("20000 rows give too many types, 5000 at most"), "{:?}", s.msg);
        s.refresh();
        for (what, tab) in [("three frames of the tables tab", super::super::Tab::Tables), ("three frames of the text tab", super::super::Tab::Text)] {
            s.tab = tab;
            step(what, &mut s, &mut |s| {
                for _ in 0..3 {
                    let out = ctx.run(Default::default(), |c| {
                        egui::CentralPanel::default().show(c, |ui| {
                            super::super::tabs::show(ui, &th, &cat, s, &project, &mut vec![]);
                        });
                    });
                    let letters: usize = out.shapes.iter().map(|x| letters(&x.shape)).sum();
                    assert!((300..20_000).contains(&letters), "{what}: {letters} letters drawn");
                }
            });
        }
        // past the test capture, so a run keeps its numbers
        let _ = writeln!(std::io::stderr(), "size table 20000x20 in the editor, ms: {slow:.0?}");
        // a debug build on a shared runner; the limits catch a text laid out whole
        for (what, ms) in slow {
            let most = if what.contains("frames") { 3_000.0 } else { 20_000.0 };
            assert!(ms < most, "{what}: {ms:.0} ms");
        }
    }
}
