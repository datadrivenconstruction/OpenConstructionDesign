// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The plan as a workbook: sheet `Tasks` (dates, float, cost, element count) and sheet
//! `CashFlow` (cost per day and cumulative). Numbers stay numbers, dates are ISO text.

use rust_xlsxwriter::{Format, Workbook, Worksheet};

use super::{cash_flow, format_date, Task, Timed};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn header(ws: &mut Worksheet, cols: &[&str]) -> Result<(), String> {
    let bold = Format::new().set_bold();
    for (c, h) in cols.iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *h, &bold).map_err(err)?;
    }
    Ok(())
}

pub fn write_plan_xlsx(tasks: &[Task], timed: &[Timed], start: i64, currency: &str) -> Result<Vec<u8>, String> {
    let mut wb = Workbook::new();
    let cost_head = format!("Cost {}", currency.trim()).trim().to_string();
    let ws = wb.add_worksheet();
    ws.set_name("Tasks").map_err(err)?;
    header(ws, &["Key", "Name", "Start", "Finish", "Days", "Float", "Critical", "Predecessors", "Elements", cost_head.as_str()])?;
    for (i, (t, tm)) in tasks.iter().zip(timed).enumerate() {
        let r = i as u32 + 1;
        ws.write_string(r, 0, &t.id).map_err(err)?;
        ws.write_string(r, 1, &t.name).map_err(err)?;
        ws.write_string(r, 2, format_date(start + tm.start)).map_err(err)?;
        ws.write_string(r, 3, format_date(start + tm.finish)).map_err(err)?;
        ws.write_number(r, 4, (tm.finish - tm.start) as f64).map_err(err)?;
        ws.write_number(r, 5, tm.slack as f64).map_err(err)?;
        ws.write_boolean(r, 6, tm.critical()).map_err(err)?;
        let preds: Vec<&str> = t.deps.iter().map(|d| d.pred.as_str()).collect();
        ws.write_string(r, 7, preds.join(";")).map_err(err)?;
        ws.write_number(r, 8, t.elements.len() as f64).map_err(err)?;
        if t.cost.is_finite() {
            ws.write_number(r, 9, t.cost).map_err(err)?;
        }
    }
    let ws = wb.add_worksheet();
    ws.set_name("CashFlow").map_err(err)?;
    header(ws, &["Date", "Day", "Spent", "Cumulative"])?;
    for (i, p) in cash_flow(tasks, timed).iter().enumerate() {
        let r = i as u32 + 1;
        ws.write_string(r, 0, format_date(start + p.day)).map_err(err)?;
        ws.write_number(r, 1, p.day as f64).map_err(err)?;
        ws.write_number(r, 2, p.spent).map_err(err)?;
        ws.write_number(r, 3, p.cumulative).map_err(err)?;
    }
    wb.save_to_buffer().map_err(err)
}
