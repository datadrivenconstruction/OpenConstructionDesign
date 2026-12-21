// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Version comparison as a workbook: a summary, every changed field with its old and new value,
//! and quantity and cost changes by material. One builder for the window and the assistant.

use std::path::Path;

use ddc_io::requirements::{write_report, RCell, ReportSheet};
use ddc_model::versions::qty::QtyDelta;
use ddc_model::{DiffKind, VersionDiff};

fn kind(k: DiffKind) -> &'static str {
    match k {
        DiffKind::HereOnly => "added",
        DiffKind::ThereOnly => "removed",
        DiffKind::Differs => "changed",
    }
}

fn t(s: impl Into<String>) -> RCell {
    RCell::Text(s.into())
}

/// The sheets of the report from `from` to `to` (names of both sides as shown to the reader).
pub fn sheets(from: &str, to: &str, d: &VersionDiff, q: &[QtyDelta]) -> Vec<ReportSheet> {
    let count = |k| d.elements.iter().filter(|e| e.kind == k).count() as f64;
    let mut summary = vec![
        vec![t("from"), t(from)],
        vec![t("to"), t(to)],
        vec![t("differences"), RCell::Num(d.total as f64)],
        vec![t("added"), RCell::Num(count(DiffKind::HereOnly))],
        vec![t("changed"), RCell::Num(count(DiffKind::Differs))],
        vec![t("removed"), RCell::Num(count(DiffKind::ThereOnly))],
    ];
    let priced: Vec<f64> = q.iter().filter_map(QtyDelta::cost_change).collect();
    if !priced.is_empty() {
        summary.push(vec![t("cost change"), RCell::Num(priced.iter().sum())]);
    }
    let listed = d.elements.len();
    let note = (listed < d.total).then(|| format!("first {listed} of {} differences", d.total));
    let mut rows = vec![];
    for e in &d.elements {
        let base = || vec![t(e.table.clone()), RCell::Num(e.id as f64), t(kind(e.kind)), t(e.key.clone().unwrap_or_default())];
        if e.changes.is_empty() {
            let mut r = base();
            r.extend([t(""), t(""), t("")]);
            rows.push(r);
        }
        for c in &e.changes {
            let mut r = base();
            r.extend([t(c.field.clone()), t(c.old.clone().unwrap_or_default()), t(c.new.clone().unwrap_or_default())]);
            rows.push(r);
        }
    }
    let qty = q
        .iter()
        .map(|x| {
            let money = |v: Option<f64>| v.map_or(t(""), RCell::Num);
            vec![
                t(x.material.clone()),
                RCell::Num(x.volume[0]),
                RCell::Num(x.volume[1]),
                RCell::Num(x.volume_change()),
                RCell::Num(x.area[0]),
                RCell::Num(x.area[1]),
                RCell::Num(x.area_change()),
                money(x.cost[0]),
                money(x.cost[1]),
                money(x.cost_change()),
            ]
        })
        .collect();
    let h = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    vec![
        ReportSheet { name: "Summary".into(), note: None, headers: h(&["item", "value"]), rows: summary },
        ReportSheet {
            name: "Elements".into(),
            note,
            headers: h(&["table", "id", "change", "key", "field", "old", "new"]),
            rows,
        },
        ReportSheet {
            name: "Quantities".into(),
            note: None,
            headers: h(&[
                "material", "volume m3 old", "volume m3 new", "volume m3 change", "area m2 old", "area m2 new",
                "area m2 change", "cost old", "cost new", "cost change",
            ]),
            rows: qty,
        },
    ]
}

/// Writes the report as an XLSX workbook.
pub fn write_xlsx(path: &Path, from: &str, to: &str, d: &VersionDiff, q: &[QtyDelta]) -> Result<(), String> {
    write_report(path, &sheets(from, to, d, q))
}

/// Writes the report as PDF when the name ends in `.pdf`, else as XLSX.
pub fn write_file(path: &Path, from: &str, to: &str, d: &VersionDiff, q: &[QtyDelta]) -> Result<(), String> {
    let pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if !pdf {
        return write_xlsx(path, from, to, d, q);
    }
    let bytes = ddc_io::pdf::export_pdf(&pdf_pages(&sheets(from, to, d, q))).map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// A4 landscape, mm.
const PAGE: [f64; 2] = [297.0, 210.0];
const MARGIN: f64 = 12.0;
const TEXT_H: f64 = 2.6;
const ROW: f64 = 4.4;
/// Width of one character as a share of the text height (a safe mean for the embedded font).
const CHAR_W: f64 = 0.56;
const INK: [u8; 3] = [0x22, 0x22, 0x22];
const RULE: [u8; 3] = [0xbb, 0xbb, 0xbb];

fn cell_text(c: &RCell) -> String {
    match c {
        RCell::Text(t) => t.clone(),
        RCell::Num(x) if x.fract() == 0.0 && x.abs() < 1e15 => format!("{x:.0}"),
        RCell::Num(x) => format!("{x:.3}"),
    }
}

/// `t` cut to `max` characters with an ellipsis.
pub fn fit(t: &str, max: usize) -> String {
    if t.chars().count() <= max {
        return t.to_string();
    }
    let keep: String = t.chars().take(max.saturating_sub(1)).collect();
    format!("{keep}\u{2026}")
}

/// The report sheets as PDF pages: one table per sheet, continued on new pages with its
/// headings; columns share the width by their longest text, long cells end in an ellipsis.
pub fn pdf_pages(sheets: &[ReportSheet]) -> Vec<ddc_io::pdf::Sheet> {
    use ddc_io::pdf::{Item, Sheet, SheetLayer};
    let width = PAGE[0] - 2.0 * MARGIN;
    let char_mm = TEXT_H * CHAR_W;
    let mut pages = vec![];
    for s in sheets {
        let cols = s.headers.len().max(1);
        let longest: Vec<f64> = (0..cols)
            .map(|j| {
                let head = s.headers.get(j).map_or(1, |h| h.chars().count());
                let body = s.rows.iter().filter_map(|r| r.get(j)).map(|c| cell_text(c).chars().count()).max().unwrap_or(0);
                head.max(body).clamp(4, 48) as f64
            })
            .collect();
        let sum: f64 = longest.iter().sum();
        let widths: Vec<f64> = longest.iter().map(|w| width * w / sum).collect();
        let text = |pos: [f64; 2], t: String| Item::Text { pos, height_mm: TEXT_H, rotation: 0.0, string: t, rgb: INK, layer: 0 };
        let mut rows = s.rows.iter().peekable();
        let mut first = true;
        while first || rows.peek().is_some() {
            let mut items = vec![];
            let mut y = PAGE[1] - MARGIN - TEXT_H;
            let title = match (&s.note, first) {
                (Some(n), true) => format!("{} \u{2014} {n}", s.name),
                _ => s.name.clone(),
            };
            items.push(Item::Text { pos: [MARGIN, y], height_mm: TEXT_H * 1.5, rotation: 0.0, string: title, rgb: INK, layer: 0 });
            y -= ROW * 1.8;
            let mut x = MARGIN;
            for (j, h) in s.headers.iter().enumerate() {
                items.push(text([x, y], fit(h, (widths[j] / char_mm) as usize)));
                x += widths[j];
            }
            items.push(Item::Polyline { pts: vec![[MARGIN, y - 1.2], [MARGIN + width, y - 1.2]], closed: false, weight_mm: 0.2, rgb: RULE, layer: 0 });
            y -= ROW;
            while y > MARGIN {
                let Some(r) = rows.next() else { break };
                let mut x = MARGIN;
                for (j, c) in r.iter().enumerate().take(cols) {
                    items.push(text([x, y], fit(&cell_text(c), (widths[j] / char_mm) as usize)));
                    x += widths[j];
                }
                y -= ROW;
            }
            pages.push(Sheet {
                width_mm: PAGE[0],
                height_mm: PAGE[1],
                layers: vec![SheetLayer { name: "report".into(), visible: true }],
                items,
            });
            first = false;
        }
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{ElementDiff, FieldChange, FieldGroup};

    #[test]
    fn the_report_lists_every_changed_field_and_the_cost_change() {
        let e = |id, k, changes: Vec<FieldChange>| ElementDiff {
            table: "wall".into(),
            id,
            kind: k,
            key: None,
            other: None,
            fields: vec![],
            changes,
            spot: None,
        };
        let ch = |f: &str, o: &str, n: &str| FieldChange {
            field: f.into(),
            group: FieldGroup::Column,
            old: Some(o.into()),
            new: Some(n.into()),
        };
        let d = VersionDiff {
            elements: vec![
                e(1, DiffKind::HereOnly, vec![]),
                e(2, DiffKind::Differs, vec![ch("height", "3", "3.5"), ch("name", "a", "b")]),
            ],
            total: 5,
            tables: vec![],
        };
        let q = vec![QtyDelta {
            material: "brick".into(),
            volume: [1.0, 4.6],
            area: [5.0, 23.0],
            cost: [Some(100.0), Some(460.0)],
        }];
        let s = sheets("Tender", "the open model", &d, &q);
        assert_eq!(s.len(), 3);
        assert_eq!(s[1].rows.len(), 3, "one row per changed field, one for an added element");
        assert_eq!(s[1].rows[2][5], RCell::Text("a".into()));
        assert_eq!(s[1].note.as_deref(), Some("first 2 of 5 differences"));
        assert!(s[0].rows.iter().any(|r| r[0] == RCell::Text("cost change".into()) && r[1] == RCell::Num(360.0)));
        assert_eq!(s[2].rows[0][3], RCell::Num(4.6 - 1.0));
        let p = std::env::temp_dir().join(format!("ddc-diff-report-{}.xlsx", std::process::id()));
        write_xlsx(&p, "Tender", "now", &d, &q).unwrap();
        assert!(std::fs::metadata(&p).unwrap().len() > 1000, "a workbook was written");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn the_pdf_report_pages_a_long_table_and_cuts_long_cells() {
        let rows: Vec<Vec<RCell>> = (0..120).map(|i| vec![t(format!("wall {i}")), t("x".repeat(500))]).collect();
        let s = ReportSheet { name: "Elements".into(), note: None, headers: vec!["table".into(), "new".into()], rows };
        let pages = pdf_pages(&[s]);
        assert!(pages.len() >= 3, "120 rows do not fit one page: {}", pages.len());
        let texts: Vec<String> = pages
            .iter()
            .flat_map(|p| &p.items)
            .filter_map(|i| match i {
                ddc_io::pdf::Item::Text { string, pos, .. } => {
                    assert!(pos[0] >= MARGIN - 1e-9 && pos[1] >= MARGIN - 1e-9, "inside the margins");
                    Some(string.clone())
                }
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|x| x == "wall 119"), "every row is printed");
        assert!(texts.iter().all(|x| x.chars().count() <= 200), "long cells are cut");
        assert!(texts.iter().filter(|x| x.as_str() == "table").count() == pages.len(), "headings on every page");
        assert_eq!(fit("abcdef", 4), "abc\u{2026}");
        let p = std::env::temp_dir().join(format!("ddc-diff-report-{}.pdf", std::process::id()));
        let d = VersionDiff::default();
        write_file(&p, "a", "b", &d, &[]).unwrap();
        assert!(std::fs::read(&p).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_file(&p);
    }
}
