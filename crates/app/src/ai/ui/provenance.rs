// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which tool step made which plan rows: the steps' numbers in the chat, what each one left in
//! the draft, and the hover link between a step's row and the plan rows it made. The worker
//! stamps the items (`PlanView::origin`); everything here is read from the view and the chat log.

use super::logic::Counts;
use super::Entry;
use crate::ai::plan::{ElemDiff, PlanView};
use ddc_model::ElKey;
use std::collections::HashMap;

/// A numbered step of the chat: its number from 1 and its catalog tool name.
#[derive(Clone, Debug, PartialEq)]
pub struct StepNo {
    pub n: usize,
    pub name: String,
}

/// Every numbered step of the chat log by its worker number; steps from a saved chat have none.
pub fn numbers(log: &[Entry]) -> HashMap<u32, StepNo> {
    let mut out = HashMap::new();
    let tools = log.iter().filter_map(|e| match e {
        Entry::Tool(s) => Some(s),
        _ => None,
    });
    for (i, s) in tools.enumerate() {
        if s.seq != 0 {
            out.insert(
                s.seq,
                StepNo {
                    n: i + 1,
                    name: s.name.clone(),
                },
            );
        }
    }
    out
}

/// One step's number, found without building the whole map (a plan row asks for its own).
pub fn number_of(log: &[Entry], seq: u32) -> Option<StepNo> {
    if seq == 0 {
        return None;
    }
    let mut n = 0;
    for e in log {
        if let Entry::Tool(s) = e {
            n += 1;
            if s.seq == seq {
                return Some(StepNo {
                    n,
                    name: s.name.clone(),
                });
            }
        }
    }
    None
}

/// The plan's rows with the steps that made them.
#[derive(Clone, Copy)]
pub struct Prov<'a> {
    pub diff: &'a [ElemDiff],
    pub origin: &'a HashMap<u32, u32>,
}

impl<'a> Prov<'a> {
    pub fn of(plan: &'a PlanView) -> Self {
        Prov {
            diff: &plan.diff,
            origin: &plan.origin,
        }
    }

    /// The step that added the plan item, if a chat step did.
    pub fn step_of(&self, item: u32) -> Option<u32> {
        self.origin.get(&item).copied()
    }

    fn of_step(self, seq: u32) -> impl Iterator<Item = &'a ElemDiff> {
        self.diff
            .iter()
            .filter(move |e| e.item.and_then(|i| self.step_of(i)) == Some(seq))
    }

    /// What the step's items create, change and remove in the draft as it stands: an element a
    /// later step changes again stays with the step that made it, as on the plan card.
    pub fn counts(self, seq: u32) -> Counts {
        let mut c = Counts::default();
        self.of_step(seq).for_each(|e| c.add(e.kind));
        c
    }

    /// The elements of the step's items, to light in 3D.
    pub fn keys(self, seq: u32) -> Vec<ElKey> {
        self.of_step(seq).map(|e| e.key.clone()).collect()
    }

    /// The steps of the plan in the order they ran, with their elements; elements no chat step
    /// made come last under `None`.
    pub fn groups(self) -> Vec<(Option<u32>, Vec<&'a ElemDiff>)> {
        let mut by: std::collections::BTreeMap<Option<u32>, Vec<&'a ElemDiff>> = Default::default();
        for e in self.diff {
            by.entry(e.item.and_then(|i| self.step_of(i)))
                .or_default()
                .push(e);
        }
        let rest = by.remove(&None);
        let mut out: Vec<_> = by.into_iter().collect();
        out.extend(rest.map(|r| (None, r)));
        out
    }
}

/// The plan's reveal in tool steps: one named group per step in the order the steps ran, the
/// elements of no chat step last; a plan no chat step made is one unnamed group, as before.
pub fn reveal_groups(
    cat: &ddc_ui::i18n::Catalog,
    log: &[Entry],
    plan: Prov<'_>,
) -> Vec<(String, Vec<ddc_model::RevealStep>)> {
    let groups = plan.groups();
    if groups.iter().all(|g| g.0.is_none()) {
        return vec![(String::new(), crate::reveal::from_elem_diffs(plan.diff))];
    }
    let numbers = numbers(log);
    groups
        .into_iter()
        .map(|(seq, rows)| {
            let name = match seq.and_then(|s| numbers.get(&s)) {
                Some(n) => cat.tf(
                    "ai.step.made_by",
                    &[
                        ("n", &n.n.to_string()),
                        ("tool", &super::steps::tool_name(cat, &n.name)),
                    ],
                ),
                None => cat.t("ai.step.other"),
            };
            let rows: Vec<ElemDiff> = rows.into_iter().cloned().collect();
            (name, crate::reveal::from_elem_diffs(&rows))
        })
        .collect()
}

fn hot_id() -> egui::Id {
    egui::Id::new("ddc.ai.prov.hot")
}

/// Marks the step under the pointer this frame (a step row or one of its plan rows).
pub fn hover(ctx: &egui::Context, seq: u32) {
    hover_all(ctx, &[seq]);
}

/// Marks all steps of one line of the step card.
pub fn hover_all(ctx: &egui::Context, seqs: &[u32]) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(hot_id(), (pass, seqs.to_vec())));
}

/// The step under the pointer: marked this frame or the one before, so the step card drawn above
/// the plan card still lights from a plan row.
pub fn is_lit(ctx: &egui::Context, seq: u32) -> bool {
    lit_steps(ctx).contains(&seq)
}

/// The first of them.
#[cfg(test)]
pub fn lit(ctx: &egui::Context) -> Option<u32> {
    lit_steps(ctx).first().copied()
}

fn lit_steps(ctx: &egui::Context) -> Vec<u32> {
    let now = ctx.cumulative_pass_nr();
    let Some((pass, seqs)) = ctx.data(|d| d.get_temp::<(u64, Vec<u32>)>(hot_id())) else {
        return vec![];
    };
    if pass + 1 < now {
        return vec![];
    }
    if pass < now {
        // one more frame clears it once the pointer has left
        ctx.request_repaint();
    }
    seqs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ui::steps::Step;
    use ddc_model::RowKind;

    fn el(id: i64, kind: RowKind, item: u32) -> ElemDiff {
        ElemDiff {
            key: ("wall".into(), id),
            kind,
            item: Some(item),
            level: None,
            label: String::new(),
            cells: vec![],
        }
    }

    fn step(name: &str, seq: u32) -> Entry {
        let mut s = Step::start(name, 0);
        s.seq = seq;
        Entry::Tool(s)
    }

    #[test]
    fn rows_know_their_step_and_steps_count_their_rows() {
        // item 1 from step 7, item 2 from step 9, item 3 from no chat step (an agent)
        let diff = vec![
            el(1, RowKind::Created, 1),
            el(2, RowKind::Created, 1),
            el(3, RowKind::Changed, 2),
            el(4, RowKind::Deleted, 2),
            el(5, RowKind::Created, 3),
        ];
        let origin = HashMap::from([(1, 7), (2, 9)]);
        let p = Prov {
            diff: &diff,
            origin: &origin,
        };
        assert_eq!(p.step_of(2), Some(9));
        assert_eq!(p.step_of(3), None);
        let c = p.counts(9);
        assert_eq!((c.created, c.changed, c.deleted), (0, 1, 1));
        assert_eq!(p.counts(7).created, 2);
        assert_eq!(
            p.keys(7),
            vec![("wall".to_string(), 1), ("wall".to_string(), 2)]
        );
        let g: Vec<(Option<u32>, usize)> = p.groups().iter().map(|g| (g.0, g.1.len())).collect();
        assert_eq!(g, vec![(Some(7), 2), (Some(9), 2), (None, 1)]);
        // numbers count every step of the chat; a saved step without a number is skipped
        let log = vec![
            step("query_elements", 0),
            Entry::User("x".into()),
            step("create_walls", 7),
            step("delete_elements", 9),
        ];
        let n = numbers(&log);
        assert_eq!(
            n[&7],
            StepNo {
                n: 2,
                name: "create_walls".into()
            }
        );
        assert_eq!(n[&9].n, 3);
        assert_eq!(n.len(), 2);
    }

    /// The worker stamps each item with the step that added it, and every step's end tells what
    /// the draft creates after it.
    #[test]
    fn a_real_turn_ties_each_plan_item_to_its_tool_step() {
        use crate::ai::{SessionCfg, UiEvent, UiSession, ViewCtx};
        use ddc_ai::fake::{Script, ScriptedProvider};
        let walls = |n: usize| {
            let items: Vec<_> = (0..n)
                .map(|i| serde_json::json!({"a": [0, i * 3], "b": [5, i * 3]}))
                .collect();
            vec![Script::Tool {
                name: "create_elements".into(),
                args: serde_json::json!({"title": "Walls", "cat": "wall", "items": items}),
            }]
        };
        let turns = vec![walls(2), walls(1), vec![Script::Text("done".into())]];
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let cfg = SessionCfg {
            provider: ScriptedProvider::new(turns),
            profile: ddc_ai::fake::profile(),
            limits: ddc_ai::Limits::default(),
            session: "prov-steps".to_string(),
            allow_snapshots: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            extra_generators: vec![],
            extra_rules: vec![],
            keep_text: false,
            confirm_ttl: crate::ai::session::CONFIRM_TTL,
            target: ddc_ai::catalog::Target::Main,
            auto_replan: false,
        };
        let view = ViewCtx {
            view: "plan".into(),
            level: ed.level,
            units: ed.tool.units,
            ..ViewCtx::default()
        };
        let wait = std::time::Duration::from_secs(60);
        let mut s = UiSession::start(&ed, cfg, view.clone()).unwrap();
        assert!(s.wait_idle(&mut ed, wait), "the session did not open");
        s.send_turn(&ed, "walls".into(), view, ddc_ai::Mode::Propose)
            .unwrap();
        assert!(s.wait_idle(&mut ed, wait), "the turn did not finish");
        let mut starts = vec![];
        let mut ends = vec![];
        for e in s.drain_events() {
            if let UiEvent::Tool { ok, seq, made, .. } = e {
                match ok {
                    None => starts.push(seq),
                    Some(_) => ends.push((seq, made)),
                }
            }
        }
        assert_eq!(starts.len(), 2, "{ends:?}");
        assert!(starts[0] != 0 && starts[1] > starts[0]);
        let wall = |n| Some(vec![("wall".to_string(), n)]);
        assert_eq!(ends, vec![(starts[0], wall(2)), (starts[1], wall(3))]);
        let plan = s.plan().expect("a draft");
        let p = Prov::of(&plan);
        let items: Vec<Option<u32>> = plan.items.iter().map(|i| p.step_of(i.id)).collect();
        assert_eq!(items, vec![Some(starts[0]), Some(starts[1])]);
        assert_eq!(
            (p.counts(starts[0]).created, p.counts(starts[1]).created),
            (2, 1)
        );
    }

    #[test]
    fn the_reveal_of_a_plan_goes_step_by_step_with_step_names() {
        let cat = ddc_ui::i18n::Catalog::new(ddc_ui::i18n::Lang::En);
        let diff = vec![
            el(1, RowKind::Created, 2),
            el(2, RowKind::Created, 1),
            el(3, RowKind::Changed, 3),
        ];
        let log = vec![step("create_walls", 7), step("create_slabs", 9)];
        let origin = HashMap::from([(1, 7), (2, 9)]);
        let g = reveal_groups(
            &cat,
            &log,
            Prov {
                diff: &diff,
                origin: &origin,
            },
        );
        let names: Vec<&str> = g.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names.len(), 3);
        assert!(
            names[0].starts_with("Step 1: ") && names[1].starts_with("Step 2: "),
            "{names:?}"
        );
        assert_eq!(names[2], "Other changes");
        assert_eq!(g[0].1[0].key, ("wall".to_string(), 2));
        // no chat step behind the plan (an agent draft, a saved chat): one show as before
        let none = HashMap::new();
        let g = reveal_groups(
            &cat,
            &log,
            Prov {
                diff: &diff,
                origin: &none,
            },
        );
        assert_eq!((g.len(), g[0].0.as_str(), g[0].1.len()), (1, "", 3));
    }

    #[test]
    fn a_hovered_step_stays_lit_for_one_more_frame_only() {
        let ctx = egui::Context::default();
        let frame = |f: &mut dyn FnMut(&egui::Context)| {
            let _ = ctx.run(egui::RawInput::default(), |c| f(c));
        };
        frame(&mut |c| hover(c, 4));
        let mut seen = vec![];
        frame(&mut |c| seen.push(lit(c)));
        frame(&mut |c| seen.push(lit(c)));
        assert_eq!(seen, vec![Some(4), None]);
    }
}
