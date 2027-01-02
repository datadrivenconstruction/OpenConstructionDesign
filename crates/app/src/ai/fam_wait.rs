// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The browser has one thread: the family texts the calls of a step will check are checked
//! beforehand, a step a frame, and the calls run once every report is there.

use ddc_ai::family_check;
use ddc_ai::{family_draft as fd, family_repair as fr};
use ddc_geom::component::parts;
use ddc_geom::component::validate::{Checking, Limits};
use serde_json::Value as J;
use web_time::{Duration, Instant};

use super::session::Core;

const FRAME: Duration = Duration::from_millis(8);

/// The check under way.
pub struct Wait {
    text: String,
    /// `None`: the local repair of a refused text comes next, one build in a frame of its own.
    check: Option<Box<Checking>>,
}

/// True once every text the `calls` check has its report; else one more step was done.
pub(super) fn ready(c: &mut Core, calls: &[(String, J)]) -> bool {
    // a report of a stopped check served the calls it was made for only
    if std::mem::take(&mut c.fam_ready) {
        family_check::forget_stopped();
    }
    let until = Instant::now() + FRAME;
    loop {
        let Some((tool, text, repair)) = missing(c, calls) else {
            end(c);
            c.fam_ready = true;
            return true;
        };
        let Some(w) = c.fam_wait.as_mut().filter(|w| w.text == text && w.check.is_none() == repair) else {
            // the phase shows for a frame before the first step holds the thread
            let p = super::tool_progress::begin(&c.tools_now, tool);
            p.set_detail(&format!("{tool}|fe.ai.checking"));
            let check = (!repair).then(|| Box::new(Checking::new(&text, &Limits::default())));
            c.fam_wait = Some(Wait { text, check });
            return false;
        };
        match w.check.as_mut() {
            None => {
                fr::repaired(&w.text);
            }
            Some(check) => loop {
                if let Some(report) = check.step() {
                    match check.stopped() {
                        true => family_check::keep_stopped(&w.text, report),
                        false => family_check::keep(&w.text, report),
                    }
                    break;
                }
                if Instant::now() >= until {
                    return false;
                }
            },
        }
        end(c);
        if Instant::now() >= until {
            return false;
        }
    }
}

/// Nothing is waited for any more.
pub(super) fn end(c: &mut Core) {
    if c.fam_wait.take().is_some() {
        super::tool_progress::end(&c.tools_now);
    }
}

/// The first text a call will check that has no report yet, and the tool that asks for it; the
/// flag: a refused text whose local repair is still to be made.
fn missing(c: &mut Core, calls: &[(String, J)]) -> Option<(&'static str, String, bool)> {
    for (name, args) in calls {
        let (tool, raw) = match name.as_str() {
            "family_validate" => ("family_validate", args["text"].as_str().map(str::to_string)),
            "family_draft" => {
                let has = c.fam_repair.state(ddc_ai::convo::ACTOR_CHAT, Instant::now()).has_text(args["base_family"].as_str());
                let Ok(args) = c.patch_base(args, has) else { continue };
                let book = c.fam_repair.state(ddc_ai::convo::ACTOR_CHAT, Instant::now());
                let project = |n: &str| super::fam_tools::project_def(&c.ed.model, n);
                ("family_draft", book.text_of(&args, &project).ok())
            }
            "load_family" if !args["place"].is_null() || args["draft"].as_str().is_some_and(|d| c.draft_unchecked(d)) => ("load_family", super::tools_write::placed_def(c, args)),
            _ => continue,
        };
        let Some(raw) = raw.filter(|t| t.len() <= ddc_ai::catalog::MAX_FAMILY_TEXT) else { continue };
        let checked = match tool {
            "family_validate" => parts::embed(&raw).to_string(),
            _ => match fd::embedded(&raw, &|n| super::fam_tools::project_def(&c.ed.model, n)) {
                Ok(t) => t,
                Err(_) => continue,
            },
        };
        let Some(report) = family_check::kept(&checked) else { return Some((tool, checked, false)) };
        // a refused text is answered with its local repair, which is checked too
        if !report.ok {
            match family_check::kept_repair(&raw) {
                None => return Some((tool, raw, true)),
                Some(Some(f)) if family_check::kept(&f.text).is_none() => return Some((tool, f.text, false)),
                Some(_) => {}
            }
        }
    }
    None
}
