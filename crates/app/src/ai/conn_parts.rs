// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Many connections of one call placed in parts: every part is a whole plan item, the first is
//! small and tells how fast this computer is, the next take what fits the time that is left.
//! When the time of the call ends, the finished parts stay in the draft and the rest is named.

use std::time::Duration;

use ddc_ai::CallCx;
use ddc_geom::cancel;
use web_time::Instant;

use super::plan::{NewElem, PlanOp};
use super::session::Core;
use super::tool_progress;

/// Connections of the first part; a call with no more than these is one item.
const FIRST: usize = 200;
/// This share of the call's limit is kept for its end: a part cut short is taken back in it.
const KEEP: u32 = 6;
/// The end of a call that ran out of its time, for the reply.
const TIME: &str = "the time of one call ended on this computer";

/// What went into the draft.
#[derive(Default)]
pub(super) struct Placed {
    pub items: Vec<u32>,
    pub slots: Vec<u32>,
    /// Why the connections after these are not placed.
    pub ended: Option<String>,
}

/// The size of the next part when `done` connections took `spent`: what half of `left` holds, so
/// an estimate twice too good still ends in time. 0 when that is too little to be worth it.
fn next_part(done: usize, spent: Duration, left: Duration, rest: usize) -> usize {
    let fits = left.as_secs_f64() / 2.0 / (spent.as_secs_f64() / done.max(1) as f64).max(1e-9);
    let n = (fits as usize).min(rest);
    if n < rest.min((done / 20).max(1)) { 0 } else { n }
}

/// Runs `f` with the stages of a connection batch counted on `p`: from `done` on, `n` for the part.
fn counted<R>(p: Option<std::sync::Arc<crate::jobs::Progress>>, done: usize, n: usize, f: impl FnOnce() -> R) -> R {
    let Some(p) = p else { return f() };
    let told = move |stage: &'static str, k: usize, of: usize| {
        let third = match stage {
            "steel_conn.check" => 0,
            "steel_conn.write" => 1,
            "solids.measure" => 2,
            _ => return,
        };
        p.set((done + n * (third * of + k) / (3 * of.max(1))) as u64);
    };
    cancel::listen(told, f)
}

/// Places `elems` as items titled `title`. `Err` when nothing was placed, or on a Cancel, which
/// takes the whole call back.
pub(super) fn place(
    c: &mut Core,
    elems: Vec<NewElem>,
    title: &str,
    why: &str,
    cx: &CallCx<'_>,
) -> Result<Placed, String> {
    let total = elems.len();
    let live = tool_progress::current(&c.tools_now);
    if let Some(p) = &live {
        p.set_total(total as u64);
    }
    let outer = cancel::current();
    let mut out = Placed::default();
    let (mut done, mut size) = (0, total.min(FIRST));
    let began = Instant::now();
    while done < total {
        let n = out.items.len() + 1;
        let title = if n == 1 { title.to_string() } else { format!("{title} ({n})") };
        let item = c.next_item_id();
        let slot0 = c.plan.reserve_slots(size as u32, item);
        let op = PlanOp::Create { slot0, items: elems[done..done + size].to_vec(), lib: vec![] };
        let limit = tool_progress::time_left(&c.tools_now);
        // a call in one part keeps its whole limit
        let part = match (&outer, limit) {
            (Some(t), Some((left, all))) if total > FIRST => Some(t.part(Instant::now() + left.saturating_sub(all / KEEP))),
            _ => None,
        };
        let run = || c.add_item(title, why.to_string(), op, cx.actor);
        let r = counted(live.clone(), done, size, || cancel::adopt(part.as_ref(), run));
        let late = part.as_ref().is_some_and(|t| t.is_cancelled());
        // a Cancel comes before the end of the time; after it only the turn's own token tells
        let stop = outer.as_ref().is_some_and(|t| t.is_cancelled()) && tool_progress::time_left(&c.tools_now).is_some_and(|l| !l.0.is_zero());
        if cx.cancel.is_cancelled() || stop {
            return Err("cancelled".into());
        }
        match r {
            Ok((id, _)) => {
                out.items.push(id);
                out.slots.extend(slot0..slot0 + size as u32);
                done += size;
            }
            Err(e) if late && done == 0 => {
                // the call as a whole is out of its time: its caller says so and restores the draft
                if let Some(t) = &outer {
                    t.cancel();
                }
                return Err(e);
            }
            Err(e) if done == 0 => return Err(e),
            Err(e) => {
                out.ended = Some(if late { TIME.into() } else { e });
                break;
            }
        }
        if let Some(p) = &live {
            p.set(done as u64);
        }
        let Some((left, all)) = tool_progress::time_left(&c.tools_now) else {
            size = total - done;
            continue;
        };
        size = next_part(done, began.elapsed(), left.saturating_sub(all / KEEP), total - done);
        if size == 0 && done < total {
            out.ended = Some(TIME.into());
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_part_fits_half_of_the_time_left() {
        let s = Duration::from_secs;
        assert_eq!(next_part(200, s(10), s(80), 5000), 800, "20 a second, 40 s of 80");
        assert_eq!(next_part(200, s(10), s(80), 300), 300, "all that is left");
        assert_eq!(next_part(200, Duration::ZERO, s(80), 5000), 5000, "a fast computer takes the rest at once");
        assert_eq!(next_part(4000, s(95), s(1), 1000), 0, "21 more are not worth a part");
        assert_eq!(next_part(200, s(100), Duration::ZERO, 5000), 0, "no time");
    }

    #[test]
    fn the_stages_of_a_part_move_one_count() {
        let p = crate::jobs::Progress::new();
        p.set_total(400);
        let seen = std::cell::RefCell::new(vec![]);
        counted(Some(p.clone()), 200, 200, || {
            for (stage, k, of) in [("steel_conn.check", 100, 200), ("steel_conn.write", 100, 200), ("solids.measure", 3000, 3000), ("types", 1, 9)] {
                cancel::stage(stage, k, of);
                seen.borrow_mut().push(p.counts().0);
            }
        });
        assert_eq!(*seen.borrow(), [233, 300, 400, 400]);
    }
}
