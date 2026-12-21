// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Revision clouds: a cloud annotation whose mark is a revision of the project's revision list
//! (the revisions issued on any sheet). The sheet's revision table lists the revisions clouded on it.

use super::{Revision, ViewRef};
use crate::{AnnoShape, AnnoView, Error, Model};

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

    /// Marks of the revision clouds in the views placed on `sheet`.
    pub fn clouded_marks(&self, sheet: i64) -> Result<Vec<String>, Error> {
        let mut out: Vec<String> = vec![];
        for (_, vp) in self.viewports(sheet)? {
            let view = match vp.view {
                ViewRef::Plan { level, .. } => AnnoView::Plan(level),
                ViewRef::View(id) => AnnoView::Section(id),
                // a 3D view carries no annotations of its own
                ViewRef::View3d(_) => continue,
            };
            for a in self.annos(view)? {
                if let AnnoShape::Cloud { mark, .. } = &a.shape {
                    if !mark.trim().is_empty() && !out.contains(mark) {
                        out.push(mark.clone());
                    }
                }
            }
        }
        Ok(out)
    }

    /// The rows of the sheet's revision table: its own revisions, then each revision of the list
    /// clouded on the sheet that the sheet does not list yet.
    pub fn sheet_revision_rows(&self, sheet: i64) -> Result<Vec<Revision>, Error> {
        let mut rows = self.revisions(sheet)?;
        let clouded = self.clouded_marks(sheet)?;
        if clouded.is_empty() {
            return Ok(rows);
        }
        for r in self.revision_list()? {
            if clouded.contains(&r.mark) && !rows.iter().any(|x| x.mark == r.mark) {
                rows.push(r);
            }
        }
        Ok(rows)
    }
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
}
