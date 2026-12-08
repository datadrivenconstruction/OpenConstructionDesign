// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Speed budgets the gate holds in a release build, best of their samples: the release budgets
//! job of ci.yml builds only this binary. A debug build has no test here.

#[cfg(not(debug_assertions))]
mod release {
    use ddc_app::ai::conflict::conflicts;
    use ddc_app::ai::plan::{PlanItem, PlanOp, Targets};
    use ddc_app::ai::readset::{ItemSets, ReadSet};
    use ddc_model::Changes;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn rows(t: &'static str, ids: &[i64]) -> ReadSet {
        let mut r = ReadSet::default();
        ids.iter().for_each(|i| r.row(t, *i));
        r
    }

    /// 10 000 items, each on three walls and a level, every seventh built on the first.
    fn items() -> Vec<PlanItem> {
        (0..10_000u32)
            .map(|i| {
                let ids: Vec<i64> = (0..3).map(|k| i64::from(i) * 3 + k).collect();
                let mut reads = rows("wall", &ids);
                reads.row("level", i64::from(i % 40));
                PlanItem {
                    id: i + 1,
                    title: format!("item {}", i + 1),
                    why: String::new(),
                    op: PlanOp::Delete { target: Targets::Refs(vec![]) },
                    checked: true,
                    depends_on: if i % 7 == 6 { vec![1] } else { vec![] },
                    actor: "ai".into(),
                    conflict: None,
                    sets: Arc::new(ItemSets { reads, writes: rows("wall", &ids), ..Default::default() }),
                }
            })
            .collect()
    }

    /// 10 000 items against 1 000 changed rows in at most 20 ms, best of 25.
    #[test]
    fn conflict_check_budget() {
        let items = items();
        let changed: Vec<i64> = (0..1_000i64).map(|k| (k * 7_919) % 30_000).collect();
        let set = || -> std::collections::HashSet<i64> { changed.iter().copied().collect() };
        let ch = Changes { head: 1, all: false, rows: [("wall".to_string(), set()), ("wall_qty".to_string(), set())].into() };
        let mut best = Duration::MAX;
        for _ in 0..25 {
            let t = Instant::now();
            let n = conflicts(&items, &ch, &|_, _| false).len();
            best = best.min(t.elapsed());
            assert!(n >= 900, "{n}");
        }
        println!("conflict check: best {best:?} of 25, budget 20 ms");
        assert!(best <= Duration::from_millis(20), "{best:?}");
    }
}
