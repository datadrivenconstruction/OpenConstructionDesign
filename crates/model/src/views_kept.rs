// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Views kept while the model they show stands: the planner of a drawing set, the sheets, their
//! checks and the print read the same plans and sections, and each is drawn once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::changes::Drawn;
use crate::sections::Stock;
use crate::{Error, Model, PlanView};

/// Primitives kept in all: a set of a large building, a few tens of megabytes.
const MOST: usize = 400_000;
/// States kept per kind of view: an undo or a refused plan goes back to the one before.
const STATES: usize = 2;

type Rev = (u64, i64);

#[derive(Default)]
pub(crate) struct Kept(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// Oldest first.
    states: Vec<State>,
    stock: Option<(Rev, Arc<Stock>, u64)>,
}

struct State {
    of: Drawn,
    rev: Rev,
    /// Each view with the stop checks drawing it made.
    views: HashMap<String, (Arc<PlanView>, u64)>,
}

impl Inner {
    fn held(&self) -> usize {
        self.states.iter().flat_map(|s| s.views.values()).map(|v| v.0.prims.len()).sum()
    }
}

impl Model {
    fn kept(&self) -> MutexGuard<'_, Inner> {
        self.view_cache.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The view named `key`, drawn by `draw` when the model state has none yet. A view left
    /// unfinished by a cancel is not kept.
    pub(crate) fn kept_view(
        &self,
        of: Drawn,
        key: impl FnOnce() -> String,
        draw: impl FnOnce() -> Result<PlanView, Error>,
    ) -> Result<PlanView, Error> {
        let Some(rev) = self.drawn_rev(of) else { return draw() };
        let key = key();
        let have = {
            let g = self.kept();
            g.states.iter().find(|s| s.of == of && s.rev == rev).and_then(|s| s.views.get(&key).cloned())
        };
        // a kept view hears a stop where drawing it would have
        if let Some((v, checks)) = have {
            if ddc_geom::cancel::passed(checks) {
                return Err(Error::Cancelled);
            }
            return Ok((*v).clone());
        }
        let c0 = ddc_geom::cancel::checks();
        let v = draw()?;
        let stop = ddc_geom::cancel::requested();
        // the check just made counts too: a later hit makes as many as this drawing did
        let checks = ddc_geom::cancel::checks() - c0;
        if stop || v.prims.len() > MOST {
            return Ok(v);
        }
        let mut g = self.kept();
        while g.held() + v.prims.len() > MOST && !g.states.is_empty() {
            g.states.remove(0);
        }
        let at = match g.states.iter().position(|s| s.of == of && s.rev == rev) {
            Some(i) => i,
            None => {
                if g.states.iter().filter(|s| s.of == of).count() >= STATES {
                    let old = g.states.iter().position(|s| s.of == of).expect("counted");
                    g.states.remove(old);
                }
                g.states.push(State { of, rev, views: HashMap::new() });
                g.states.len() - 1
            }
        };
        g.states[at].views.insert(key, (Arc::new(v.clone()), checks));
        Ok(v)
    }

    /// What sections look at, gathered by `make` once per model state.
    pub(crate) fn kept_stock(&self, make: impl FnOnce() -> Result<Stock, Error>) -> Result<Arc<Stock>, Error> {
        let rev = self.drawn_rev(Drawn::Bodies);
        let have = self.kept().stock.as_ref().filter(|s| Some(s.0) == rev).map(|s| (s.1.clone(), s.2));
        if let Some((s, checks)) = have {
            if ddc_geom::cancel::passed(checks) {
                return Err(Error::Cancelled);
            }
            return Ok(s);
        }
        let c0 = ddc_geom::cancel::checks();
        let s = Arc::new(make()?);
        let stop = ddc_geom::cancel::requested();
        if let (Some(rev), false) = (rev, stop) {
            let checks = ddc_geom::cancel::checks() - c0;
            self.kept().stock = Some((rev, s.clone(), checks));
        }
        Ok(s)
    }

    /// Views kept now, for tests.
    #[cfg(test)]
    fn kept_count(&self) -> usize {
        self.kept().states.iter().map(|s| s.views.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use crate::views::tests::room_6x4 as room;
    use crate::{Model, PlanView, PlanViewSpec, SectionSpec, SheetDef, ViewKind};

    fn room_6x4() -> (Model, i64) {
        room(&[("Brick", 0.2)])
    }

    fn specs(level: i64) -> (PlanViewSpec, SectionSpec) {
        let plan = PlanViewSpec { level, cut_height: 1.2, grids: vec![] };
        let cut = SectionSpec { kind: ViewKind::Section, name: "A".into(), a: (3.0, -2.0), b: (3.0, 6.0), depth: 8.0, far_clip: true, steps: vec![] };
        (plan, cut)
    }

    /// Both views as kept, checked against the same views drawn anew.
    fn both(m: &Model, level: i64) -> [PlanView; 2] {
        let (p, s) = specs(level);
        let got = [m.plan_view(&p).unwrap(), m.section_view(&s, &[]).unwrap()];
        let again = [m.plan_view(&p).unwrap(), m.section_view(&s, &[]).unwrap()];
        // no copy of the model here: a backup out of an open transaction never ends
        let held = std::mem::take(&mut *m.kept());
        let fresh = [m.plan_view(&p).unwrap(), m.section_view(&s, &[]).unwrap()];
        *m.kept() = held;
        assert!(got == again && got == fresh, "a kept view differs from the model");
        got
    }

    #[test]
    fn a_kept_view_follows_every_way_the_model_changes() {
        let (mut m, level) = room_6x4();
        let first = both(&m, level);
        assert_eq!(m.kept_count(), 2);
        // a saved view line is no part of a drawing; a sheet may give a plan's notes their scale
        m.add_view_def(&specs(level).1).unwrap();
        assert_eq!(both(&m, level), first);
        assert_eq!(m.kept_count(), 2, "saving a view line drew the views again");
        m.add_sheet(&SheetDef::new("1", "S")).unwrap();
        assert_eq!(both(&m, level), first);
        assert_eq!(m.kept_count(), 3, "a sheet draws the plan again, not the section");

        let h = "UPDATE wall SET height = height + 0.5";
        m.sql().execute_batch(h).unwrap();
        let tall = both(&m, level);
        assert_ne!(tall[1], first[1]);
        m.sql().execute_batch("UPDATE wall SET height = height - 0.5").unwrap();
        assert_eq!(both(&m, level)[1], first[1]);

        let refused: Result<(), _> = m.atomic("plan", |m| {
            m.sql().execute_batch(h)?;
            assert_eq!(both(m, level)[1], tall[1]);
            Err(crate::Error::Invalid("refused".into()))
        });
        assert!(refused.is_err());
        assert_eq!(both(&m, level)[1], first[1]);
        m.trial(|m| {
            m.sql().execute_batch(h)?;
            assert_eq!(both(m, level)[1], tall[1]);
            Ok(())
        })
        .unwrap();
        assert_eq!(both(&m, level)[1], first[1]);
        m.sql().execute_batch("BEGIN").unwrap();
        m.sql().execute_batch(h).unwrap();
        assert_eq!(both(&m, level)[1], tall[1]);
        m.sql().execute_batch("ROLLBACK").unwrap();
        assert_eq!(both(&m, level)[1], first[1]);
        m.sql().execute_batch("DELETE FROM wall").unwrap();
        assert!(both(&m, level)[0].prims.len() < first[0].prims.len());
    }

    #[test]
    fn a_cancelled_view_is_not_kept() {
        let (m, level) = room_6x4();
        let t = ddc_geom::cancel::Token::new();
        t.cancel();
        let (p, s) = specs(level);
        ddc_geom::cancel::scope(&t, || {
            let _ = m.plan_view(&p);
            assert!(m.section_view(&s, &[]).is_err());
        });
        assert_eq!(m.kept_count(), 0);
    }
}
