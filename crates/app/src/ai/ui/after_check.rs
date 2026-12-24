// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The check after an Apply: the model's own rules (`checks::after_build`) on what the Apply
//! wrote, grouped as a person reads them, each finding a click away from its elements. The model
//! is only read; a fix goes through the assistant or by hand, as from the Checks tab.

use super::kit;
use super::Action;
use crate::ai::plan::PlanView;
use ddc_model::checks::{after_build, family_rules_touched, CheckScope, Finding, AFTER_CHANGE_BUDGET};
use ddc_model::{ElKey, Model, RowKind};
use ddc_ui::theme::Role;
use ddc_ui::{Catalog, Theme};
use egui::Ui;
use std::collections::HashSet;

/// Findings kept per Apply; the Checks tab has the rest.
const LIMIT: usize = ddc_ai::limits::APPLY_FINDINGS.us();
/// Rows a group shows in the dialog before it names how many more there are.
const ROWS_PER_GROUP: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Clash,
    WallEnd,
    RoomDoor,
    Hosted,
    SheetDims,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Clash, Group::WallEnd, Group::RoomDoor, Group::Hosted, Group::SheetDims];

    pub fn of(rule: &str) -> Option<Group> {
        Some(match rule {
            "clashes" => Group::Clash,
            "wall_free_end" => Group::WallEnd,
            "room_no_door" => Group::RoomDoor,
            "no_host" | "opening_outside" | "comp_off_host" => Group::Hosted,
            "sheet_no_dims" => Group::SheetDims,
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Group::Clash => "ai_after.group.clash",
            Group::WallEnd => "ai_after.group.wall_end",
            Group::RoomDoor => "ai_after.group.room_door",
            Group::Hosted => "ai_after.group.hosted",
            Group::SheetDims => "ai_after.group.sheet_dims",
        }
    }
}

/// What the check after one Apply found; kept in the dialog until the talk ends.
#[derive(Clone, Debug)]
pub struct Report {
    /// The undo row of the Apply: an undone Apply takes its report off the dialog.
    pub op_seq: i64,
    pub found: Vec<Finding>,
    pub failed: bool,
}

impl Report {
    /// Findings that name elements; a rule's "N more" line is not one.
    pub fn count(&self) -> usize {
        self.found.iter().filter(|f| !f.elements.is_empty()).count()
    }
}

/// Every element the Apply created or changed, side effects included; deleted ones are gone.
pub fn touched(p: &PlanView) -> Vec<ElKey> {
    let on: HashSet<u32> = p.items.iter().filter(|i| i.checked).map(|i| i.id).collect();
    let mut seen: HashSet<&ElKey> = HashSet::new();
    p.diff
        .iter()
        .filter(|e| e.kind != RowKind::Deleted && e.item.is_none_or(|i| on.contains(&i)))
        .filter(|e| seen.insert(&e.key))
        .map(|e| e.key.clone())
        .collect()
}

/// Runs the after-build rules on `touched`; nothing touched, nothing to say.
pub fn run(m: &Model, op_seq: i64, touched: Vec<ElKey>) -> Option<Report> {
    if touched.is_empty() {
        return None;
    }
    let family = family_rules_touched(m, &touched, AFTER_CHANGE_BUDGET);
    Some(match (after_build(m, &CheckScope::Elements(touched), LIMIT), family) {
        (Ok(mut found), Ok(family)) => {
            found.extend(family);
            Report { op_seq, found, failed: false }
        }
        _ => Report { op_seq, found: vec![], failed: true },
    })
}

/// Indices into `found` by group, in the order of [`Group::ALL`]; empty groups are left out.
pub fn groups(found: &[Finding]) -> Vec<(Group, Vec<usize>)> {
    Group::ALL
        .iter()
        .map(|g| {
            let idx: Vec<usize> =
                (0..found.len()).filter(|&i| Group::of(found[i].rule) == Some(*g)).collect();
            (*g, idx)
        })
        .filter(|(_, idx)| !idx.is_empty())
        .collect()
}

/// The report in the dialog: one line when clean, else the groups with their findings.
pub fn view(
    ui: &mut Ui,
    th: &Theme,
    cat: &Catalog,
    r: &Report,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let tip = cat.t("ai_after.tip");
    if r.failed {
        kit::caption(ui, th, &cat.t("ai_after.failed")).on_hover_text(tip);
        return;
    }
    if r.found.is_empty() {
        kit::caption(ui, th, &cat.t("ai_after.clean")).on_hover_text(tip);
        return;
    }
    kit::say(ui, th, &cat.plural("ai_after.found", r.count() as u64), Role::BodyStrong, "text.primary")
        .on_hover_text(tip);
    let units = crate::units::active_units();
    // no group: each sentence names its family and rule
    for f in r.found.iter().filter(|f| f.rule == "family_rules").take(ROWS_PER_GROUP) {
        super::checks::row(ui, th, cat, units, f, acts, hot);
    }
    for (g, idx) in groups(&r.found) {
        let n = idx.iter().filter(|&&i| !r.found[i].elements.is_empty()).count();
        let head = cat.tf("ai_after.group", &[("what", &cat.t(g.key())), ("n", &n.to_string())]);
        kit::say(ui, th, &head, Role::Caption, "text.secondary");
        let shown = idx.len().min(ROWS_PER_GROUP);
        for &i in &idx[..shown] {
            super::checks::row(ui, th, cat, units, &r.found[i], acts, hot);
        }
        if idx.len() > shown {
            let more = (idx.len() - shown).to_string();
            kit::caption(ui, th, &cat.tf("ai_after.more", &[("n", &more)]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::checks::{Fix, Severity};
    use ddc_model::{LayerSpec, WallSpec};
    use ddc_ui::Lang;

    fn f(rule: &'static str, el: i64) -> Finding {
        Finding {
            rule,
            severity: Severity::Warning,
            elements: vec![("wall".to_string(), el)],
            at: Some([0.0, 0.0, 0.0]),
            measure: None,
            msg_key: "ai.check.wall_free_end",
            args: vec![("n", "1".to_string())],
            fix: Fix::None,
        }
    }

    #[test]
    fn findings_fall_into_the_five_groups_in_reading_order() {
        let found = vec![
            f("sheet_no_dims", 1),
            f("opening_outside", 2),
            f("clashes", 3),
            f("comp_off_host", 4),
            f("room_no_door", 5),
            f("wall_free_end", 6),
            f("no_host", 7),
            f("duplicates", 8),
        ];
        let g = groups(&found);
        let order: Vec<Group> = g.iter().map(|x| x.0).collect();
        assert_eq!(order, Group::ALL.to_vec());
        assert_eq!(g[3].1, vec![1, 3, 6], "openings, components and hosts are one group");
        assert!(g.iter().all(|x| !x.1.contains(&7)), "a rule outside the set is not listed");
        for id in ddc_model::checks::AFTER_BUILD {
            assert!(Group::of(id).is_some(), "{id} has a group");
        }
    }

    #[test]
    fn the_check_runs_on_what_was_written_only() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let wall = |m: &mut Model, a: (f64, f64), b: (f64, f64)| {
            m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
                .unwrap()
        };
        let old = wall(&mut m, (0.0, 0.0), (5.0, 0.0));
        let new = wall(&mut m, (0.0, 10.0), (5.0, 10.0));
        assert!(run(&m, 1, vec![]).is_none(), "an Apply that wrote nothing is not checked");
        let r = run(&m, 7, vec![("wall".to_string(), new)]).unwrap();
        assert!(!r.failed && r.op_seq == 7);
        let walls: Vec<i64> = r.found.iter().map(|f| f.elements[0].1).collect();
        assert_eq!(walls, vec![new], "the older loose wall is not this Apply's");
        assert_ne!(walls[0], old);
        assert_eq!(groups(&r.found)[0].0, Group::WallEnd);
        assert_eq!(r.count(), 1);
    }

    fn render(r: &Report, lang: Lang) -> Vec<Action> {
        let mut th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = Catalog::new(lang);
        let ctx = ddc_ui::theme::headless_ctx();
        let mut acts = vec![];
        for _ in 0..2 {
            acts.clear();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                th.apply(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut hot = None;
                    view(ui, &th, &cat, r, &mut acts, &mut hot);
                });
            });
        }
        acts
    }

    #[test]
    fn every_state_renders_and_has_its_texts_in_five_languages() {
        let many: Vec<Finding> = (0..9).map(|i| f("wall_free_end", i)).chain([f("clashes", 99)]).collect();
        let states = [
            Report { op_seq: 1, found: vec![], failed: false },
            Report { op_seq: 1, found: vec![], failed: true },
            Report { op_seq: 1, found: many, failed: false },
        ];
        for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
            let cat = Catalog::new(lang);
            let mut keys = vec!["ai_after.tip", "ai_after.failed", "ai_after.clean", "ai_after.group", "ai_after.more"];
            keys.extend(Group::ALL.iter().map(|g| g.key()));
            keys.extend(["ai.check.wall_free_end", "ai.check.room_no_door", "ai.check.comp_off_host", "ai.check.sheet_no_dims"]);
            for k in keys {
                assert_ne!(cat.t_in(lang, k), k, "{k} in {lang:?}");
            }
            assert!(!cat.plural("ai_after.found", 3).contains("ai_after"), "{lang:?}");
            for r in &states {
                assert!(render(r, lang).is_empty(), "{lang:?}: nothing clicked");
            }
        }
    }
}
