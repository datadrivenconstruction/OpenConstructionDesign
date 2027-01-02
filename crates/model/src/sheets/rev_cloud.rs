// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Revision clouds: a cloud annotation whose mark is a revision of the project's revision list
//! (the revisions issued on any sheet). The sheet's revision table lists the revisions clouded on it.

use super::{Revision, ViewRef};
use crate::{AnnoShape, AnnoView, Error, Model, ViewKey};

impl Model {
    /// The project's revisions: every mark issued on any sheet once, in sheet and table order.
    pub fn revision_list(&self) -> Result<Vec<Revision>, Error> {
        let mut st = self
            .db
            .prepare_cached("SELECT mark,date,description,author FROM sheet_rev ORDER BY sheet, idx")?;
        let all: Vec<Revision> = st
            .query_map([], |r| {
                Ok(Revision {
                    mark: r.get(0)?,
                    date: r.get(1)?,
                    description: r.get(2)?,
                    author: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut out: Vec<Revision> = vec![];
        for r in all {
            if !r.mark.trim().is_empty() && !out.iter().any(|o| o.mark == r.mark) {
                out.push(r);
            }
        }
        Ok(out)
    }

    /// A revision of the list by its mark or description (case and spaces ignored); an unknown
    /// name is refused with the names there are.
    pub fn find_revision(&self, name: &str) -> Result<Revision, Error> {
        let list = self.revision_list()?;
        let key = name.trim().to_lowercase();
        if let Some(r) = list.iter().find(|r| r.mark.trim().to_lowercase() == key) {
            return Ok(r.clone());
        }
        if let Some(r) = list
            .iter()
            .find(|r| !key.is_empty() && r.description.trim().to_lowercase() == key)
        {
            return Ok(r.clone());
        }
        if list.is_empty() {
            return Err(Error::Invalid(format!(
                "unknown revision \"{}\": the project has no revisions yet; issue one on a sheet first",
                name.trim()
            )));
        }
        let names: Vec<String> = list
            .iter()
            .map(|r| match r.description.trim() {
                "" => r.mark.clone(),
                d => format!("{} ({d})", r.mark),
            })
            .collect();
        Err(Error::Invalid(format!(
            "unknown revision \"{}\"; the project has: {}",
            name.trim(),
            names.join(", ")
        )))
    }

    /// A revision cloud around `ring` on `view`, marked with the revision `revision` names: one
    /// undo step. The palette tool and the assistant's `add_revision_cloud` both place it here.
    pub fn add_revision_cloud(
        &mut self,
        view: AnnoView,
        ring: &[(f64, f64)],
        revision: &str,
        line_style: Option<i64>,
    ) -> Result<i64, Error> {
        let r = self.find_revision(revision)?;
        let shape = AnnoShape::Cloud {
            ring: ring.to_vec(),
            mark: r.mark,
        };
        self.add_anno(view, &shape, None, line_style)
    }

    /// Marks of the revision clouds seen in the views placed on `sheet`.
    pub fn clouded_marks(&self, sheet: i64) -> Result<Vec<String>, Error> {
        let mut out: Vec<String> = vec![];
        for (_, vp) in self.viewports(sheet)? {
            let (view, key) = match vp.view {
                ViewRef::Plan { level, .. } => (AnnoView::Plan(level), ViewKey::Plan(level)),
                ViewRef::View(id) => (AnnoView::Section(id), ViewKey::Section(id)),
                // a 3D view carries no annotations of its own
                ViewRef::View3d(_) => continue,
            };
            // annotations reach this far past the crop, m of the model
            let past = self.annotation_crop(key)?.unwrap_or(0.0) * vp.scale / 1000.0;
            for a in self.annos(view)? {
                if let AnnoShape::Cloud { ring, mark } = &a.shape {
                    let seen = vp.crop.is_none_or(|c| meets(ring, [c[0] - past, c[1] - past, c[2] + past, c[3] + past]));
                    if seen && !mark.trim().is_empty() && !out.contains(mark) {
                        out.push(mark.clone());
                    }
                }
            }
        }
        Ok(out)
    }

    /// The rows of the sheet's revision table: its own revisions and each revision of the list
    /// clouded on the sheet that it does not list yet. The last row is the sheet's current one, so
    /// an older clouded mark stands before the newer ones.
    pub fn sheet_revision_rows(&self, sheet: i64) -> Result<Vec<Revision>, Error> {
        let mut rows = self.revisions(sheet)?;
        let clouded = self.clouded_marks(sheet)?;
        if clouded.is_empty() {
            return Ok(rows);
        }
        for r in self.revision_list()? {
            // a sheet left with the old mark lists this revision already, not twice
            let known = |x: &Revision| {
                x.mark == r.mark || (!r.description.is_empty() && (&x.date, &x.description, &x.author) == (&r.date, &r.description, &r.author))
            };
            if clouded.contains(&r.mark) && !rows.iter().any(known) {
                let at = rows.iter().position(|x| later(&x.mark, &r.mark)).unwrap_or(rows.len());
                rows.insert(at, r);
            }
        }
        Ok(rows)
    }
}

/// Whether the box of `ring` and the crop `c` overlap.
fn meets(ring: &[(f64, f64)], c: [f64; 4]) -> bool {
    let low = |f: fn(f64, f64) -> f64, i: fn(&(f64, f64)) -> f64, from: f64| ring.iter().map(i).fold(from, f);
    low(f64::min, |p| p.0, f64::INFINITY) <= c[2]
        && low(f64::max, |p| p.0, f64::NEG_INFINITY) >= c[0]
        && low(f64::min, |p| p.1, f64::INFINITY) <= c[3]
        && low(f64::max, |p| p.1, f64::NEG_INFINITY) >= c[1]
}

/// Whether `a` comes after `b` in one series of marks: 1, 2…; A, B… AA; P01, P02…
fn later(a: &str, b: &str) -> bool {
    fn parts(s: &str) -> (&str, &str) {
        let s = s.trim();
        s.split_at(s.len() - s.bytes().rev().take_while(u8::is_ascii_digit).count())
    }
    let ((pa, na), (pb, nb)) = (parts(a), parts(b));
    if na.is_empty() && nb.is_empty() {
        let letters = |p: &str| p.len() <= 2 && p.bytes().all(|c| c.is_ascii_alphabetic());
        return letters(pa) && letters(pb) && (pa.len(), pa.to_ascii_uppercase()) > (pb.len(), pb.to_ascii_uppercase());
    }
    let value = |n: &str| (n.trim_start_matches('0').len(), n.trim_start_matches('0').to_string());
    !na.is_empty() && !nb.is_empty() && pa == pb && value(na) > value(nb)
}

#[cfg(test)]
mod tests {
    use super::super::{SheetDef, ViewportDef};
    use super::*;

    fn rev(mark: &str, desc: &str) -> Revision {
        Revision {
            mark: mark.into(),
            date: "06.12.26".into(),
            description: desc.into(),
            author: "AB".into(),
        }
    }

    #[test]
    fn an_older_clouded_revision_does_not_become_the_sheets_current_one() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let b = m.add_sheet(&SheetDef::new("A-401", "Part")).unwrap();
        m.set_revisions(b, &[rev("1", "Door moved")]).unwrap();
        m.set_revisions(a, &[rev("2", "Stair moved")]).unwrap();
        m.add_viewport(&ViewportDef {
            sheet: a,
            view: ViewRef::Plan { level: lv, cut: crate::DEFAULT_CUT },
            scale: 100.0,
            center: (150.0, 150.0),
            crop: None,
            title: "Plan".into(),
        })
        .unwrap();
        m.add_revision_cloud(AnnoView::Plan(lv), &[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0)], "1", None).unwrap();
        let rows: Vec<String> = m.sheet_revision_rows(a).unwrap().into_iter().map(|r| r.mark).collect();
        assert_eq!(rows, ["1", "2"]);
        assert!(later("B", "A") && later("AA", "Z") && later("10", "9") && later("P02", "P01"));
        assert!(!later("A", "B") && !later("C01", "P01") && !later("A", "1"));
    }

    #[test]
    fn a_cloud_the_crop_cuts_off_adds_no_row() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let b = m.add_sheet(&SheetDef::new("A-401", "Part")).unwrap();
        m.set_revisions(b, &[rev("1", "Door moved")]).unwrap();
        let mut v = ViewportDef {
            sheet: a,
            view: ViewRef::Plan { level: lv, cut: crate::DEFAULT_CUT },
            scale: 50.0,
            center: (150.0, 150.0),
            crop: Some([10.0, 10.0, 14.0, 13.0]),
            title: "Part".into(),
        };
        let vid = m.add_viewport(&v).unwrap();
        m.add_revision_cloud(AnnoView::Plan(lv), &[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0)], "1", None).unwrap();
        assert!(m.sheet_revision_rows(a).unwrap().is_empty());
        v.crop = Some([1.0, 0.0, 5.0, 3.0]);
        m.update_viewport(vid, &v).unwrap();
        assert_eq!(m.sheet_revision_rows(a).unwrap().len(), 1);
    }

    #[test]
    fn a_revision_cloud_is_one_step_names_its_revision_and_reaches_the_table() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let b = m.add_sheet(&SheetDef::new("A-102", "Details")).unwrap();
        m.set_revisions(a, &[rev("A", "Issue")]).unwrap();
        m.set_revisions(b, &[rev("A", "Issue"), rev("B", "Stair moved")]).unwrap();
        m.add_viewport(&ViewportDef {
            sheet: a,
            view: ViewRef::Plan { level: lv, cut: crate::DEFAULT_CUT },
            scale: 100.0,
            center: (150.0, 150.0),
            crop: None,
            title: "Plan".into(),
        })
        .unwrap();
        let marks: Vec<String> = m.revision_list().unwrap().into_iter().map(|r| r.mark).collect();
        assert_eq!(marks, ["A", "B"]);
        let ring = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0)];

        // unknown revision: refused by name, nothing placed
        let e = m.add_revision_cloud(AnnoView::Plan(lv), &ring, "Z", None).unwrap_err().to_string();
        assert!(e.contains("\"Z\"") && e.contains("A (Issue)") && e.contains("B (Stair moved)"), "{e}");
        assert!(m.annos(AnnoView::Plan(lv)).unwrap().is_empty());

        // by description, one undo step
        let before = m.annos(AnnoView::Plan(lv)).unwrap().len();
        let id = m.add_revision_cloud(AnnoView::Plan(lv), &ring, "stair moved", None).unwrap();
        let got = m.annos(AnnoView::Plan(lv)).unwrap();
        assert!(matches!(&got.iter().find(|x| x.id == id).unwrap().shape, AnnoShape::Cloud { mark, .. } if mark == "B"));
        assert_eq!(m.clouded_marks(a).unwrap(), ["B"]);
        let rows: Vec<String> = m.sheet_revision_rows(a).unwrap().into_iter().map(|r| r.mark).collect();
        assert_eq!(rows, ["A", "B"], "the clouded revision joins the sheet's table");
        assert_eq!(m.sheet_revision_rows(b).unwrap().len(), 2, "no cloud on B: its own rows");
        m.undo().unwrap();
        assert_eq!(m.annos(AnnoView::Plan(lv)).unwrap().len(), before);
        assert_eq!(m.sheet_revision_rows(a).unwrap().len(), 1);

        // no revisions at all: the refusal says so
        let mut e2 = Model::open(":memory:").unwrap();
        let l2 = e2.add_level("L1", 0.0).unwrap();
        let e = e2.add_revision_cloud(AnnoView::Plan(l2), &ring, "A", None).unwrap_err().to_string();
        assert!(e.contains("no revisions yet"), "{e}");
    }

    #[test]
    fn a_renamed_revision_takes_its_clouds_with_it() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let def = SheetDef::new("A-101", "Plan");
        let a = m.add_sheet(&def).unwrap();
        m.set_revisions(a, &[rev("1", "Door moved")]).unwrap();
        m.add_viewport(&ViewportDef {
            sheet: a,
            view: ViewRef::Plan { level: lv, cut: crate::DEFAULT_CUT },
            scale: 100.0,
            center: (150.0, 150.0),
            crop: None,
            title: "Plan".into(),
        })
        .unwrap();
        let cloud = m.add_revision_cloud(AnnoView::Plan(lv), &[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0)], "1", None).unwrap();
        let mark = |m: &Model| match m.annos(AnnoView::Plan(lv)).unwrap().into_iter().find(|a| a.id == cloud).unwrap().shape {
            AnnoShape::Cloud { mark, .. } => mark,
            other => panic!("{other:?}"),
        };
        m.save_sheet_with_revisions(Some(a), &def, &[rev("A", "Door moved")]).unwrap();
        assert_eq!(mark(&m), "A");
        m.undo().unwrap();
        assert_eq!(mark(&m), "1");
        // other sheets with the revision follow; one issued again since keeps what went out
        let b = m.add_sheet(&SheetDef::new("A-102", "Part")).unwrap();
        m.set_revisions(b, &[rev("1", "Door moved")]).unwrap();
        let c = m.add_sheet(&SheetDef::new("A-103", "Sent")).unwrap();
        m.set_revisions(c, &[rev("1", "Door moved"), rev("2", "Stair moved")]).unwrap();
        m.add_viewport(&ViewportDef {
            sheet: c,
            view: ViewRef::Plan { level: lv, cut: crate::DEFAULT_CUT },
            scale: 100.0,
            center: (150.0, 150.0),
            crop: None,
            title: "Plan".into(),
        })
        .unwrap();
        let marks = |m: &Model, s: i64| m.revisions(s).unwrap().into_iter().map(|r| r.mark).collect::<Vec<_>>();
        let plan = m.revision_rename(a, &[rev("A", "Door moved")]).unwrap();
        assert_eq!((plan.sheets, plan.left), (vec![b], vec![c]));
        m.save_sheet_with_revisions(Some(a), &def, &[rev("A", "Door moved")]).unwrap();
        assert_eq!((mark(&m), marks(&m, b), marks(&m, c)), ("A".into(), vec!["A".to_string()], vec!["1".to_string(), "2".to_string()]));
        let listed: Vec<String> = m.sheet_revision_rows(c).unwrap().into_iter().map(|r| r.mark).collect();
        assert_eq!(listed, ["1", "2"], "the sheet left with the old mark does not list the revision twice");
        m.undo().unwrap();
        assert_eq!((mark(&m), marks(&m, a), marks(&m, b)), ("1".into(), vec!["1".to_string()], vec!["1".to_string()]), "one step");
    }

    #[test]
    fn another_sheets_own_revision_of_the_same_mark_is_not_renamed() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let other = m.add_level("L2", 3.0).unwrap();
        let def = SheetDef::new("A-101", "Plan");
        let a = m.add_sheet(&def).unwrap();
        let b = m.add_sheet(&SheetDef::new("A-102", "Stair")).unwrap();
        m.set_revisions(a, &[rev("1", "Door moved")]).unwrap();
        m.set_revisions(b, &[rev("1", "Stair moved")]).unwrap();
        for (sheet, level) in [(a, lv), (b, other)] {
            let view = ViewRef::Plan { level, cut: crate::DEFAULT_CUT };
            m.add_viewport(&ViewportDef { sheet, view, scale: 100.0, center: (150.0, 150.0), crop: None, title: "P".into() })
                .unwrap();
        }
        let ring = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0)];
        let mine = m.add_revision_cloud(AnnoView::Plan(lv), &ring, "Door moved", None).unwrap();
        let theirs = m.add_revision_cloud(AnnoView::Plan(other), &ring, "Door moved", None).unwrap();
        m.save_sheet_with_revisions(Some(a), &def, &[rev("A", "Door moved")]).unwrap();
        assert_eq!(m.revisions(b).unwrap()[0].mark, "1");
        let mark = |level, id| match m.annos(AnnoView::Plan(level)).unwrap().into_iter().find(|x| x.id == id).unwrap().shape {
            AnnoShape::Cloud { mark, .. } => mark,
            other => panic!("{other:?}"),
        };
        assert_eq!((mark(lv, mine), mark(other, theirs)), ("A".to_string(), "1".to_string()));
        // on a view both sheets show, the cloud stays and the sheet that holds it is named
        m.undo().unwrap();
        let view = ViewRef::Plan { level: lv, cut: crate::DEFAULT_CUT };
        m.add_viewport(&ViewportDef { sheet: b, view, scale: 100.0, center: (300.0, 150.0), crop: None, title: "P".into() })
            .unwrap();
        let plan = m.revision_rename(a, &[rev("A", "Door moved")]).unwrap();
        assert_eq!(m.clouds_shared(a, &plan).unwrap(), [b]);
    }
}
