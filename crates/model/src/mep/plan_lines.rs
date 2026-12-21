// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! MEP on a level plan drawing and its sheets: the runs as the plan canvas draws them (outline
//! lines, the axis as a thin line, risers and drops as their section) and each connector of a
//! component as a small circle. Runs draw as `mep_run`, connectors with their component, so a
//! view hides them by category like any other element.

use ddc_geom::pm::Pm;
use ddc_geom::mep::{Detail, PlanPrim};
use ddc_geom::V2;

use crate::views::{LineClass, ViewPrim};
use crate::{Error, Model};

/// Radius of a connector mark, m: 1 mm on paper at 1:100.
const PORT_R: f64 = 0.05;
/// Segments of a connector mark.
const CIRCLE: usize = 16;

fn polyline(out: &mut Vec<ViewPrim>, element: (&'static str, i64), class: LineClass, pts: &[(f64, f64)], closed: bool) {
    let n = pts.len();
    let segs = if closed && n > 2 { n } else { n.saturating_sub(1) };
    for k in 0..segs {
        let (a, b) = (pts[k], pts[(k + 1) % n]);
        if (a.0 - b.0).hypot_p(a.1 - b.1) > 1e-9 {
            out.push(ViewPrim::Edge { table: element.0, element: element.1, class, a, b });
        }
    }
}

fn flat(v: &[V2]) -> Vec<(f64, f64)> {
    v.iter().map(|p| (p.x, p.y)).collect()
}

impl Model {
    /// MEP lines of a level plan drawing: run outlines and axes, risers, connector marks.
    pub fn mep_plan_lines(&self, level: i64) -> Result<Vec<ViewPrim>, Error> {
        let mut out = vec![];
        for r in self.mep_plan(level, Detail::Double)? {
            let run = ("mep_run", r.run);
            match &r.prim {
                PlanPrim::Edge(v) => polyline(&mut out, run, LineClass::Projection, &flat(v), false),
                PlanPrim::Centerline(v) => polyline(&mut out, run, LineClass::Beyond, &flat(v), false),
                PlanPrim::Rise { outline, .. } | PlanPrim::Drop { outline, .. } => {
                    polyline(&mut out, run, LineClass::Projection, &flat(outline), true)
                }
            }
        }
        let comps: Vec<i64> = {
            let mut st = self
                .db
                .prepare_cached("SELECT id FROM comp WHERE level=?1 AND host_ceiling IS NULL ORDER BY id")?;
            let v = st.query_map([level], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        let all = if comps.is_empty() { None } else { self.ports_now().ok() };
        for c in comps {
            // a component whose family cannot build its connectors still draws its symbol
            let ports = match &all {
                Some(p) => p.of(c).to_vec(),
                None => self.component_ports(Some(c)).unwrap_or_default(),
            };
            for p in ports {
                let ring: Vec<(f64, f64)> = (0..CIRCLE)
                    .map(|k| {
                        let t = std::f64::consts::TAU * k as f64 / CIRCLE as f64;
                        (p.at.0 + PORT_R * t.cos_p(), p.at.1 + PORT_R * t.sin_p())
                    })
                    .collect();
                polyline(&mut out, ("comp", c), LineClass::Projection, &ring, true);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use crate::{CompSpec, Model, PlanViewSpec, RunSpec, SystemKind, ViewKey, ViewPrim};
    use ddc_geom::mep::{Detail, Domain, Section, Shape};

    fn count(m: &Model, level: i64, table: &str) -> usize {
        let v = m.plan_view(&PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap();
        v.count(|p| matches!(p, ViewPrim::Edge { table: t, .. } if *t == table))
    }

    /// Two levels; on the first a duct that bends and rises, and an exhaust grille.
    fn model() -> (Model, [i64; 2], i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let l2 = m.add_level("L2", 3.0).unwrap();
        let sys = m.add_mep_system("Exhaust air", SystemKind::ExhaustAir).unwrap();
        let s = Section::new(Domain::Duct, Shape::Rect { w: 0.4, h: 0.2 });
        let pts = vec![(0.0, 0.0, 2.6), (4.0, 0.0, 2.6), (4.0, 3.0, 2.6), (4.0, 3.0, 2.9)];
        let run = m.add_mep_run(&RunSpec::new(sys, l, s, pts)).unwrap();
        let f = m.load_library_family("Exhaust Grille").unwrap();
        let t = m.comp_type_id(f, "200x200").unwrap().unwrap();
        let mut c = CompSpec::at(l, t, 7.0, 1.0);
        c.at.2 = 2.0;
        let comp = m.add_component(&c).unwrap();
        (m, [l, l2], run, comp)
    }

    /// The views of a set share one network; no edit, undo, trial or refused plan leaves an old one.
    #[test]
    fn the_network_is_built_once_per_model_state_and_never_outlives_it() {
        use std::sync::Arc;
        let (mut m, _, run, comp) = model();
        let facts = |m: &Model| {
            // the cached answers against the same read with empty caches
            let got = (m.ports_now().unwrap().all.clone(), format!("{:?}", m.network_now().unwrap().pieces));
            let fresh = m.read_ports(None).unwrap();
            let net = m.mep_network_with(None, &fresh).unwrap();
            assert_eq!(got, (fresh, format!("{:?}", net.pieces)));
            got
        };
        let first = facts(&m);
        assert!(Arc::ptr_eq(&m.network_now().unwrap(), &m.network_now().unwrap()), "one state, one network");
        assert_eq!(m.component_ports(Some(comp)).unwrap(), first.0);

        let mut s = m.mep_run(run).unwrap();
        s.points[1].0 = 5.0;
        s.points[2].0 = 5.0;
        s.points[3].0 = 5.0;
        m.update_mep_run(run, &s).unwrap();
        let moved = facts(&m);
        assert_ne!(first.1, moved.1);
        m.undo().unwrap();
        assert_eq!(facts(&m), first);

        let refused: Result<(), _> = m.atomic("plan", |m| {
            m.update_mep_run(run, &s)?;
            assert_eq!(facts(m), moved);
            Err(crate::Error::Invalid("refused".into()))
        });
        assert!(refused.is_err());
        assert_eq!(facts(&m), first, "a refused plan left its network");
        let tried: Result<(), _> = m.trial(|m| {
            m.update_mep_run(run, &s)?;
            assert_eq!(facts(m), moved);
            Ok(())
        });
        tried.unwrap();
        assert_eq!(facts(&m), first, "a trial left its network");
        m.delete_component(comp).unwrap();
        assert!(facts(&m).0.is_empty());
    }

    #[test]
    fn a_plan_drawing_has_the_run_outlines_and_a_mark_per_connector() {
        let (m, [l, _], run, comp) = model();
        let lines = m.mep_plan_lines(l).unwrap();
        let of = |t: &str, id: i64| {
            lines.iter().filter(|p| matches!(p, ViewPrim::Edge { table, element, .. } if *table == t && *element == id)).count()
        };
        let ports = m.component_ports(Some(comp)).unwrap().len();
        assert!(ports >= 1, "the grille has its air connector");
        assert_eq!(of("comp", comp), 16 * ports, "one 16-sided circle per connector");
        assert!(!m.mep_plan(l, Detail::Double).unwrap().is_empty());
        assert!(of("mep_run", run) >= 6, "both sides of two legs and the riser: {lines:?}");
        // both outlines of the 4 m leg run along y = +-0.2
        for y in [0.2, -0.2] {
            let along = lines.iter().any(|p| {
                matches!(p, ViewPrim::Edge { table: "mep_run", a, b, .. }
                    if (a.1 - y).abs() < 1e-3 && (b.1 - y).abs() < 1e-3 && (a.0 - b.0).abs() > 1.0)
            });
            assert!(along, "an outline at y={y}: {lines:?}");
        }
    }

    #[test]
    fn the_level_plan_draws_the_mep_and_a_hidden_category_takes_it_off() {
        let (mut m, [l, l2], _, _) = model();
        let (runs, comps) = (count(&m, l, "mep_run"), count(&m, l, "comp"));
        assert!(runs > 0, "the duct is on the plan");
        m.set_view_category_visible(ViewKey::Plan(l), "mep_run", false).unwrap();
        assert_eq!(count(&m, l, "mep_run"), 0, "hidden in this view");
        assert_eq!(count(&m, l, "comp"), comps, "the grille stays");
        m.set_view_category_visible(ViewKey::Plan(l), "mep_run", true).unwrap();
        assert_eq!(count(&m, l, "mep_run"), runs, "shown again");
        m.set_view_category_visible(ViewKey::Plan(l), "comp", false).unwrap();
        assert_eq!(count(&m, l, "comp"), 0, "the grille and its connector mark go together");
        assert_eq!(count(&m, l2, "mep_run"), 0, "the level above has none of it");
    }
}
