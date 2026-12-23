// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `plan_rooms`: floor plans from a list of rooms, measured and kept by id. Nothing is written;
//! `author_scene` builds one with `program: {layout: id}`, a call with `base` corrects one.

use super::fmt;
use super::scene_cmd::Problem;
use super::session::{Core, Done};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::floor_plan::{propose, revise, Brief, Plan};
use serde_json::{json, Value as J};

/// Plans a session keeps; the oldest go first.
const KEPT: usize = 24;
/// Rooms a correction names before it only counts them.
const NAMED: usize = 12;

/// Plans laid out in this session by id.
#[derive(Default)]
pub struct Layouts {
    made: u32,
    list: Vec<(String, Plan)>,
}

impl Layouts {
    fn keep(&mut self, plans: Vec<Plan>) -> Vec<String> {
        self.made += 1;
        let ids: Vec<String> = ["A", "B", "C"]
            .iter()
            .take(plans.len())
            .map(|v| format!("L{}.{v}", self.made))
            .collect();
        self.list.extend(ids.iter().cloned().zip(plans));
        let over = self.list.len().saturating_sub(KEPT);
        self.list.drain(..over);
        ids
    }

    fn find(&self, id: &str) -> Result<&Plan, String> {
        self.list
            .iter()
            .find(|p| p.0 == id.trim())
            .map(|p| &p.1)
            .ok_or_else(|| {
                let have: Vec<&str> = self.list.iter().map(|p| p.0.as_str()).collect();
                let have = if have.is_empty() {
                    "none yet, call plan_rooms first".to_string()
                } else {
                    have.join(", ")
                };
                format!("no plan {:?}; plans: {have}", fmt::text(id))
            })
    }
}

fn bad(why: String) -> String {
    CmdError::wire(ErrorCode::InvalidArgs, why)
}

fn names(v: &J) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(J::as_str)
        .map(str::to_string)
        .collect()
}

/// The fields of the call over a brief; `base` fields that are not given stay.
fn brief_of(a: &J, base: Option<&Brief>) -> Result<Brief, String> {
    let mut v = match base {
        Some(b) => serde_json::to_value(b).map_err(|e| e.to_string())?,
        None => json!({}),
    };
    let given = a
        .as_object()
        .into_iter()
        .chain(a["options"].as_object())
        .flatten();
    for (k, x) in given {
        let own = matches!(k.as_str(), "base" | "remove" | "variants" | "options")
            || (base.is_some() && k == "rooms");
        if !own && !x.is_null() {
            v[k.as_str()] = x.clone();
        }
    }
    serde_json::from_value(v).map_err(|e| bad(e.to_string()))
}

pub fn plan_rooms(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let most = a["options"]["variants"].as_u64().unwrap_or(3) as usize;
    let mut o = super::tools_read::out(c);
    let stop = ddc_geom::cancel::requested;
    let fits =
        |r: Result<Vec<Plan>, String>| r.map_err(|e| CmdError::wire(ErrorCode::InvalidArgs, e));
    let (plans, dropped) = match a["base"].as_str() {
        None => {
            let mut b = brief_of(a, None)?;
            let dropped = b.drop_circulation();
            (fits(propose(&b, most, &stop))?, dropped)
        }
        Some(id) => {
            let base = c.layouts.find(id).map_err(bad)?;
            let mut b = brief_of(a, Some(&base.brief))?;
            let rooms = a["rooms"].as_array().cloned().unwrap_or_default();
            b.change(&rooms, &names(&a["remove"])).map_err(bad)?;
            let dropped = b.drop_circulation();
            if base.brief.same_shell(&b) {
                let r = revise(base, &b).map_err(bad)?;
                let some = |v: &[String]| {
                    let mut s: Vec<String> = v.iter().take(NAMED).cloned().collect();
                    if v.len() > NAMED {
                        s.push(format!("{} more", v.len() - NAMED));
                    }
                    s
                };
                o.put("base", &json!(id.trim()));
                o.put("moved", &json!(some(&r.moved)));
                o.put("resized", &json!(some(&r.resized)));
                o.put("kept", &json!(r.kept));
                if !r.missed.is_empty() {
                    o.put_own("size_not_met", &json!(r.missed));
                }
                (vec![r.plan], dropped)
            } else {
                o.put("base", &json!(id.trim()));
                o.put_own(
                    "note",
                    &json!("the outline, storeys, stairs or corridor changed: laid out anew"),
                );
                (fits(propose(&b, most, &stop))?, dropped)
            }
        }
    };
    if !dropped.is_empty() {
        o.put("planned_by_itself", &json!(dropped));
    }
    let reports: Vec<J> = plans
        .iter()
        .enumerate()
        .map(|(i, p)| p.report(i == 0))
        .collect();
    let outline = json!(plans.first().map(|p| &p.brief.outline));
    let ids = c.layouts.keep(plans);
    let list: Vec<J> = ids
        .iter()
        .zip(reports)
        .map(|(id, r)| {
            let mut v = json!({ "id": id });
            for (k, x) in r.as_object().into_iter().flatten() {
                v[k.as_str()] = x.clone();
            }
            v
        })
        .collect();
    o.put("outline", &outline);
    o.list("plans", &list);
    o.put_own("next", &json!("nothing is built yet: author_scene with program {\"layout\": id} builds a plan; plan_rooms with base id and only the changed rooms corrects it"));
    Ok(o.finish().into())
}

/// The scene of a kept plan when `program` names one, merged with what else the call gives, with the
/// plan's open flaws and its numbers.
pub fn with_layout(
    c: &Core,
    a: &J,
    existing: &[(String, f64)],
) -> Option<Result<(J, Vec<String>, Vec<String>), Problem>> {
    let id = a["program"].get("layout")?;
    let problem = |w: String| ("program.layout".to_string(), w);
    let also: Vec<&str> = a["program"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|x| x.0.as_str())
        .filter(|k| *k != "layout")
        .collect();
    if !also.is_empty() {
        return Some(Err((
            "program".to_string(),
            format!(
                "layout stands alone, without {}: change the plan with plan_rooms base",
                also.join(", ")
            ),
        )));
    }
    let plan = match id
        .as_str()
        .ok_or_else(|| "needs the id of a plan from plan_rooms".to_string())
        .and_then(|id| c.layouts.find(id))
    {
        Ok(p) => p,
        Err(e) => return Some(Err(problem(e))),
    };
    let grids: Vec<String> =
        c.ed.model
            .grids()
            .map(|g| g.into_iter().map(|g| g.name).collect())
            .unwrap_or_default();
    let mut scene = plan.scene(existing, &grids);
    let mut out = a.clone();
    if let Some(o) = out.as_object_mut() {
        o.remove("program");
    }
    for k in ["levels", "rooms", "slabs", "roofs", "grids", "shafts"] {
        let mut v: Vec<J> = a[k].as_array().cloned().unwrap_or_default();
        // a level the call also gives keeps what the call says about it
        let given: Vec<&J> = v.iter().map(|l| &l["name"]).collect();
        let more: Vec<J> = scene[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|x| k != "levels" || !given.contains(&&x["name"]))
            .cloned()
            .collect();
        if k == "levels" {
            let mut own = v.clone();
            for l in &mut own {
                let of = scene[k]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|x| x["name"] == l["name"]);
                for f in ["elevation", "height", "stairs"] {
                    if let Some(x) = of.map(|x| &x[f]).filter(|x| !x.is_null() && l[f].is_null()) {
                        l[f] = x.clone();
                    }
                }
            }
            v = own;
        }
        v.extend(more);
        out[k] = J::from(v);
    }
    let mut columns: Vec<J> = a["structure"]["columns"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    columns.extend(
        scene["structure"]["columns"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default(),
    );
    if !columns.is_empty() {
        out["structure"]["columns"] = J::from(columns);
    }
    let n = &plan.numbers;
    let sum = format!(
        "{} storeys, area error {:.1} % mean {:.0} % worst, corridor {:.0} %, {} rooms unreachable, {} without daylight, {} wet rooms not stacked",
        plan.drawn.storeys.len(),
        n.err * 100.0,
        n.worst * 100.0,
        n.corridor * 100.0,
        n.unreachable,
        n.dark,
        n.unstacked
    );
    let why = [a["why"].as_str().unwrap_or_default().trim(), sum.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" | ");
    out["why"] = J::from(why);
    let flaws = n
        .flaws
        .iter()
        .take(NAMED)
        .map(|f| format!("storey {} {}: {}", f.0, f.1, f.2))
        .collect();
    Some(Ok((out, flaws, vec![])))
}
