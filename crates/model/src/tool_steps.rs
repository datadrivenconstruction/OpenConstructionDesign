// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What runs without the editor, and steps nobody pressed Apply for, did to a project since a
//! person last changed it. The list is kept in the project file, so it goes on when another run
//! opens the saved file. It holds while the newest journal step is the one the list ends with.
//! Only this module writes it; without a readable list the earlier runs are unknown.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value as J};

use crate::{Error, Model, PURGE_TABLES};

pub(crate) const KEY: &str = "tool.unseen";

/// Element tables a deletion is counted in, besides `dim` and the types.
const ELEMENTS: [&str; 14] = [
    "wall", "opening", "curtain_wall", "slab", "room", "col", "beam", "roof", "ceiling", "stair", "railing", "mep_run",
    "comp", "mesh",
];

/// More ids in one range than a project holds.
const RANGE_MAX: i64 = 1 << 26;

/// Row ids per table.
pub type Ids = BTreeMap<String, BTreeSet<i64>>;

/// One saved run, or an undo it made.
#[derive(Clone, Debug, Default, PartialEq)]
struct Step {
    /// The newest journal step before and after; an undo ends below where it began.
    from: String,
    to: String,
    /// The journal step at `to` is the run's own work.
    own: bool,
    /// A copy of work that was not to be saved.
    held: bool,
    /// Deleted elements the runs had not made.
    gone: Ids,
    made: Ids,
    /// Deleted elements earlier runs had made.
    back: Ids,
    /// Stands for runs whose deletions are not known.
    unknown: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ToolSteps(Vec<Step>);

/// The newest journal step: its number is used again after an undo, its stamp is not.
pub fn top(m: &Model) -> Result<String, Error> {
    let sql = "SELECT coalesce((SELECT seq || '.' || coalesce(stamp, 0) FROM op ORDER BY seq DESC LIMIT 1), '0')";
    Ok(m.sql().query_row(sql, [], |r| r.get(0))?)
}

fn seq(top: &str) -> i64 {
    top.split('.').next().and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// `1-40,52`.
fn ranges(ids: &BTreeSet<i64>) -> String {
    let mut runs: Vec<(i64, i64)> = vec![];
    for &i in ids {
        match runs.last_mut() {
            Some(r) if r.1 + 1 == i => r.1 = i,
            _ => runs.push((i, i)),
        }
    }
    let word = |r: &(i64, i64)| if r.0 == r.1 { r.0.to_string() } else { format!("{}-{}", r.0, r.1) };
    runs.iter().map(word).collect::<Vec<_>>().join(",")
}

fn ids_json(ids: &Ids) -> J {
    ids.iter().map(|(t, s)| (t.clone(), J::from(ranges(s)))).collect::<serde_json::Map<_, _>>().into()
}

fn ids_of(v: &J) -> Option<Ids> {
    let mut out = Ids::new();
    for (t, s) in v.as_object()? {
        let set = out.entry(t.clone()).or_default();
        for r in s.as_str()?.split(',').filter(|r| !r.is_empty()) {
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            let (a, b) = (a.parse::<i64>().ok()?, b.parse::<i64>().ok()?);
            if a < 0 || b < a || b - a > RANGE_MAX {
                return None;
            }
            set.extend(a..=b);
        }
    }
    Some(out)
}

/// The stored list; `None` when it is not one [`ToolSteps::store`] wrote.
fn read(text: &str) -> Option<Vec<Step>> {
    let list: Vec<J> = serde_json::from_str(text).ok()?;
    let step = |v: &J| {
        Some(Step {
            from: v["from"].as_str()?.to_string(),
            to: v["to"].as_str()?.to_string(),
            own: v["own"].as_bool()?,
            held: v["held"].as_bool()?,
            gone: ids_of(&v["gone"])?,
            made: ids_of(&v["made"])?,
            back: ids_of(&v["back"])?,
            unknown: v["unknown"] == true,
        })
    };
    list.iter().map(step).collect::<Option<Vec<_>>>().filter(|s| !s.is_empty())
}

/// The newest journal step was applied by a run without the editor, as the assistant's log says.
fn run_on_top(m: &Model, top: &str) -> Result<bool, Error> {
    let sql = "SELECT EXISTS(SELECT 1 FROM ai_audit WHERE op_seq=?1 AND op_undone=0 \
               AND (session LIKE 'tool-%' OR session LIKE 'cli-%'))";
    Ok(seq(top) > 0 && m.sql().query_row(sql, [seq(top)], |r| r.get(0))?)
}

fn len(ids: &Ids) -> usize {
    ids.values().map(BTreeSet::len).sum()
}

/// The ids of `a` that `b` lacks.
fn lost(a: &Ids, b: &Ids) -> Ids {
    let none = BTreeSet::new();
    a.iter()
        .map(|(t, s)| (t.clone(), s.difference(b.get(t).unwrap_or(&none)).copied().collect::<BTreeSet<i64>>()))
        .filter(|(_, s)| !s.is_empty())
        .collect()
}

impl ToolSteps {
    /// The steps that lead without a gap to the project as it is now.
    pub fn of(m: &Model) -> Result<ToolSteps, Error> {
        let now = top(m)?;
        let stored = match m.ai_policy(KEY)? {
            Some(text) => read(&text),
            None if run_on_top(m, &now)? => None,
            None => Some(vec![]),
        };
        let Some(mut steps) = stored else {
            return Ok(ToolSteps(vec![Step { from: now.clone(), to: now, unknown: true, ..Step::default() }]));
        };
        // later steps were taken back
        let end = steps.iter().rposition(|s| s.to == now).map_or(0, |i| i + 1);
        steps.truncate(end);
        let gap = (1..steps.len()).rev().find(|&i| steps[i].from != steps[i - 1].to).unwrap_or(0);
        steps.drain(..gap);
        Ok(ToolSteps(steps))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What earlier runs deleted is not known.
    pub fn unknown(&self) -> bool {
        self.0.iter().any(|s| s.unknown)
    }

    /// The newest journal step is the work of a run.
    pub fn own_top(&self) -> bool {
        self.0.last().is_some_and(|s| s.own && s.from != s.to)
    }

    /// The newest run began at the journal step `top`: without its work the project is there.
    pub fn began_at(&self, top: &str) -> bool {
        self.0.last().is_some_and(|s| s.from == top)
    }

    /// Adds a run on the project that was at `from`. `made`: elements that count as the run's own.
    pub fn add(&mut self, from: String, own: bool, gone: Ids, made: Ids) {
        let mut mine = Ids::new();
        for s in &self.0 {
            for (t, ids) in &s.back {
                let of = mine.entry(t.clone()).or_default();
                ids.iter().for_each(|i| {
                    of.remove(i);
                });
            }
            for (t, ids) in &s.made {
                mine.entry(t.clone()).or_default().extend(ids);
            }
        }
        let foreign = lost(&gone, &mine);
        let back = lost(&gone, &foreign);
        self.0.push(Step { from, own, gone: foreign, made, back, ..Step::default() });
    }

    /// Marks the newest run as one whose work was not to be saved.
    pub fn hold(&mut self) {
        if let Some(s) = self.0.last_mut() {
            s.held = true;
        }
    }

    /// The project goes back to a copy kept by [`ToolSteps::hold`] before the newest run.
    pub fn from_held(&self) -> bool {
        self.0.split_last().is_some_and(|(_, before)| before.iter().any(|s| s.held))
    }

    /// Deleted elements the runs had not made: by the newest run, and by all of them.
    pub fn deleted(&self) -> (usize, usize) {
        (self.0.last().map_or(0, |s| len(&s.gone)), self.0.iter().map(|s| len(&s.gone)).sum())
    }

    /// Per table: deleted elements the runs had not made, and how many of their own are left.
    pub fn counts(&self) -> HashMap<String, (usize, usize)> {
        let mut per: HashMap<String, (usize, usize)> = HashMap::new();
        for s in &self.0 {
            s.gone.iter().for_each(|(t, i)| per.entry(t.clone()).or_default().0 += i.len());
            s.made.iter().for_each(|(t, i)| per.entry(t.clone()).or_default().1 += i.len());
        }
        for (t, i) in self.0.iter().flat_map(|s| &s.back) {
            let c = per.entry(t.clone()).or_default();
            c.1 = c.1.saturating_sub(i.len());
        }
        per
    }

    /// Writes the list into the project, the newest run ending with the journal as it is now.
    pub fn store(mut self, m: &Model) -> Result<(), Error> {
        if let Some(s) = self.0.last_mut() {
            s.to = top(m)?;
        }
        let list: Vec<J> = self
            .0
            .iter()
            .map(|s| {
                json!({
                    "from": s.from, "to": s.to, "own": s.own, "held": s.held, "unknown": s.unknown,
                    "gone": ids_json(&s.gone), "made": ids_json(&s.made), "back": ids_json(&s.back),
                })
            })
            .collect();
        m.put_ai_policy(KEY, &J::from(list).to_string())
    }
}

/// A run of a command line that changes a project in its own way: begun after the project is
/// open, ended before it is saved.
#[derive(Debug)]
pub struct ToolWork {
    steps: ToolSteps,
    from: String,
    was: Ids,
}

impl ToolWork {
    pub fn begin(m: &Model) -> Result<ToolWork, Error> {
        Ok(ToolWork { steps: ToolSteps::of(m)?, from: top(m)?, was: ids_now(m)? })
    }

    /// `own`: what the run made is the work of a tool, not content a person brought in.
    pub fn end(self, m: &Model, own: bool) -> Result<(), Error> {
        match self.list(m, own)? {
            Some(steps) => steps.store(m),
            None => Ok(()),
        }
    }

    /// The list with this run, not written yet; `None` when the run changed nothing.
    pub fn list(mut self, m: &Model, own: bool) -> Result<Option<ToolSteps>, Error> {
        let (to, now) = (top(m)?, ids_now(m)?);
        if to == self.from && now == self.was {
            return Ok(None);
        }
        let made = if own { lost(&now, &self.was) } else { Ids::new() };
        // after an undo the newest step may be an older one
        let on_top = own && seq(&to) > seq(&self.from);
        self.steps.add(self.from, on_top, lost(&self.was, &now), made);
        Ok(Some(self.steps))
    }
}

fn ids_now(m: &Model) -> Result<Ids, Error> {
    let mut out = Ids::new();
    for t in ELEMENTS.into_iter().chain(["dim"]).chain(PURGE_TABLES) {
        let Ok(mut st) = m.sql().prepare(&format!("SELECT id FROM \"{t}\"")) else { continue };
        let ids = st.query_map([], |r| r.get(0))?.collect::<Result<BTreeSet<i64>, _>>()?;
        out.insert(t.to_string(), ids);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walls(ids: std::ops::RangeInclusive<i64>) -> Ids {
        [("wall".to_string(), ids.collect())].into()
    }

    fn run(m: &mut Model, level: &str, own: bool, gone: Ids, made: Ids) {
        let (mut s, from) = (ToolSteps::of(m).unwrap(), top(m).unwrap());
        m.add_level(level, 3.0).unwrap();
        s.add(from, own, gone, made);
        s.store(m).unwrap();
    }

    #[test]
    fn ranges_read_back_as_they_were_written() {
        let ids: Ids = [("wall".to_string(), BTreeSet::from([1, 2, 3, 7, 9, 10])), ("slab".to_string(), BTreeSet::from([4]))].into();
        assert_eq!(ids_json(&ids), json!({"wall": "1-3,7,9-10", "slab": "4"}));
        assert_eq!(ids_of(&ids_json(&ids)), Some(ids));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_unknown_until_a_step_by_hand() {
        let ids = r#"{"wall": "1-9000000000000"}"#;
        let long = format!(r#"[{{"from":"0","to":"1.0","own":true,"held":false,"gone":{ids},"made":{{}},"back":{{}}}}]"#);
        for text in ["", "[]", "{", "[1]", r#"[{"from":"0","to":"1.0"}]"#, long.as_str()] {
            let mut m = Model::open(":memory:").unwrap();
            m.add_level("A", 0.0).unwrap();
            m.put_ai_policy(KEY, text).unwrap();
            let s = ToolSteps::of(&m).unwrap();
            assert!(s.unknown() && !s.own_top(), "{text}");
            // it stays so over the next runs, and an undo of them
            run(&mut m, "B", true, Ids::new(), Ids::new());
            assert!(ToolSteps::of(&m).unwrap().unknown(), "{text}");
            m.undo().unwrap();
            assert!(ToolSteps::of(&m).unwrap().unknown(), "{text}");
            run(&mut m, "B", true, Ids::new(), Ids::new());
            m.add_level("C", 6.0).unwrap();
            assert!(ToolSteps::of(&m).unwrap().is_empty(), "{text}");
        }
    }

    #[test]
    fn a_missing_list_is_unknown_when_a_run_made_the_newest_step() {
        for (session, unknown) in [("tool-1", true), ("cli-1", true), ("s1", false)] {
            let mut m = Model::open(":memory:").unwrap();
            m.add_level("A", 0.0).unwrap();
            let e = crate::AuditEntry {
                session: session.into(),
                actor: "user".into(),
                event: "apply".into(),
                op_seq: Some(m.op_top().unwrap()),
                status: "ok".into(),
                ..Default::default()
            };
            m.audit_append(&e).unwrap();
            assert_eq!(ToolSteps::of(&m).unwrap().unknown(), unknown, "{session}");
            // the number of an undone step says nothing about the next one
            m.undo().unwrap();
            m.add_level("B", 3.0).unwrap();
            assert!(ToolSteps::of(&m).unwrap().is_empty(), "{session}");
        }
    }

    #[test]
    fn the_list_holds_until_a_step_by_hand_and_shrinks_with_an_undo() {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("A", 0.0).unwrap();
        run(&mut m, "B", true, Ids::new(), Ids::new());
        run(&mut m, "C", true, Ids::new(), Ids::new());
        assert_eq!(ToolSteps::of(&m).unwrap().0.len(), 2);
        m.undo().unwrap();
        assert_eq!(ToolSteps::of(&m).unwrap().0.len(), 1);
        m.add_level("D", 6.0).unwrap();
        assert!(ToolSteps::of(&m).unwrap().0.is_empty());
    }

    #[test]
    fn undone_steps_of_a_person_stay_in_the_list() {
        let mut m = Model::open(":memory:").unwrap();
        for n in ["A", "B", "C"] {
            m.add_level(n, 0.0).unwrap();
        }
        for (k, ids) in [walls(81..=120), walls(41..=80)].into_iter().enumerate() {
            let (mut s, from) = (ToolSteps::of(&m).unwrap(), top(&m).unwrap());
            assert!(!s.own_top());
            m.undo().unwrap();
            s.add(from, false, ids, Ids::new());
            s.store(&m).unwrap();
            assert_eq!(ToolSteps::of(&m).unwrap().deleted(), (40, 40 * (k + 1)));
        }
        // a run on top, taken back again, leaves the list as it was
        run(&mut m, "D", true, Ids::new(), Ids::new());
        assert!(ToolSteps::of(&m).unwrap().own_top());
        m.undo().unwrap();
        assert_eq!(ToolSteps::of(&m).unwrap().deleted(), (40, 80));
    }

    #[test]
    fn elements_of_the_runs_are_told_from_the_others() {
        let mut m = Model::open(":memory:").unwrap();
        run(&mut m, "A", true, Ids::new(), walls(11..=20));
        run(&mut m, "B", true, walls(9..=12), Ids::new());
        let s = ToolSteps::of(&m).unwrap();
        assert_eq!((s.deleted(), s.counts()["wall"]), ((2, 2), (2, 8)));
        // the freed number 12 was given to an element of somebody else
        run(&mut m, "C", true, walls(12..=13), Ids::new());
        let s = ToolSteps::of(&m).unwrap();
        assert_eq!((s.deleted(), s.counts()["wall"]), ((1, 3), (3, 7)));
    }

    #[test]
    fn a_run_is_listed_when_it_changed_the_project() {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("A", 0.0).unwrap();
        ToolWork::begin(&m).unwrap().end(&m, true).unwrap();
        assert!(ToolSteps::of(&m).unwrap().0.is_empty());
        let work = ToolWork::begin(&m).unwrap();
        m.add_level("B", 3.0).unwrap();
        work.end(&m, true).unwrap();
        assert!(ToolSteps::of(&m).unwrap().own_top());
        let work = ToolWork::begin(&m).unwrap();
        m.undo().unwrap();
        m.undo().unwrap();
        work.end(&m, true).unwrap();
        let s = ToolSteps::of(&m).unwrap();
        assert!(s.0.len() == 2 && !s.own_top());
    }
}
