// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assembly sheet of chosen elements or of a family: the one call behind the palette command
//! and the assistant's `create_views`. Words are in the document language of the project.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use super::{doc_lang, lu, msg_in, open_sheet, with, Ctx, Editor, EditorApp, Lang, Level, LengthUnits, OpFn};
use ddc_io::sheets::{self as io, AssemblyOptions, AssemblyPlan};
use ddc_model::Model;

fn with_text<R>(lang: Lang, units: LengthUnits, f: impl FnOnce(&Ctx) -> R) -> R {
    let text = |k: &str| msg_in(lang, k, &[]);
    let none = |_: &str| -> Option<io::Table> { None };
    let ctx = Ctx { units, schedules: &none, index: None, paper: None, text: &text, refs: None };
    f(&ctx)
}

fn options(paper: Option<String>, scale: Option<f64>) -> AssemblyOptions {
    AssemblyOptions { paper, scale, ..AssemblyOptions::default() }
}

/// What the editor's language and units say about the words and numbers of the sheet.
pub fn words_of(ed: &Editor) -> (Lang, LengthUnits) {
    (doc_lang(&ed.model), lu(ed.tool.units))
}

/// The sheet for `keys` made in `m`: one undo step; its id and plan.
pub fn make_in(
    m: &mut Model,
    keys: &[(String, i64)],
    paper: Option<String>,
    scale: Option<f64>,
    lang: Lang,
    units: LengthUnits,
) -> Result<(i64, AssemblyPlan), String> {
    with_text(lang, units, |ctx| io::make_assembly_sheet(m, keys, &options(paper, scale), ctx)).map_err(|e| e.0)
}

/// What the sheet would be, nothing written: refuses what `make_in` would refuse.
pub fn plan(ed: &Editor, keys: &[(String, i64)], paper: Option<String>, scale: Option<f64>) -> Result<AssemblyPlan, String> {
    let (lang, units) = words_of(ed);
    with_text(lang, units, |ctx| io::plan_assembly(&ed.model, keys, &options(paper, scale), ctx)).map_err(|e| e.0)
}

/// The sheet for `keys` as one step of the editor's undo list; its id.
pub fn make(ed: &mut Editor, keys: &[(String, i64)], paper: Option<String>, scale: Option<f64>) -> Result<i64, String> {
    let (lang, units) = words_of(ed);
    let (keys, out) = (keys.to_vec(), Arc::new(AtomicI64::new(0)));
    let o = out.clone();
    let run = move |m: &mut Model| -> Result<(), ddc_model::Error> {
        let (id, _) = make_in(m, &keys, paper.clone(), scale, lang, units).map_err(ddc_model::Error::Invalid)?;
        o.store(id, Ordering::SeqCst);
        Ok(())
    };
    ed.run_op(OpFn(Arc::new(run))).map_err(|e| e.to_string())?;
    Ok(out.load(Ordering::SeqCst))
}

pub const CMD: &str = "view.assembly_sheet";

pub fn register(a: &mut EditorApp) {
    a.register_command(CMD, command);
}

/// The palette command: the sheet for what is selected, opened when it is made.
fn command(a: &mut EditorApp) {
    let keys = crate::clip_tools::items(a);
    if keys.is_empty() {
        let m = a.sh.cat.t("asm.none").to_string();
        a.sh.toasts.push(Level::Warning, m, None);
        return;
    }
    match make(&mut a.ed, &keys, None, None) {
        Ok(id) => {
            with(|s| open_sheet(s, id));
            let number = a.ed.model.sheet(id).map(|s| s.number).unwrap_or_default();
            let m = a.sh.cat.tf("asm.done", &[("number", &number)]);
            a.sh.toasts.push(Level::Success, m, None);
        }
        Err(e) => a.sh.toasts.push(Level::Error, e, None),
    }
}
