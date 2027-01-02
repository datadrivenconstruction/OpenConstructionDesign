// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edit a family in place. Begin puts the parts of one instance into the model beside it (the
//! instance stays, so its id and what refers to it stay; the app hides it while editing). The
//! ordinary tools edit the parts, each edit its own step. Finish compiles the parts back into
//! the family, reloads it so every instance updates, and removes the parts, in one undo step.
//! Cancel steps back to where Begin started.

use ddc_geom::component::Family;

use crate::components::CompSpec;
use crate::family_capture::{fam_err, layer_param, Frame};
use crate::family_part::PartScope;
use crate::{Error, Model};

/// Tables whose new rows become parts of the family on finish.
const PART_TABLES: [&str; 4] = ["comp", "mass", "solid", "mesh"];

/// An edit-in-place session.
#[derive(Clone, Debug, PartialEq)]
pub struct InPlace {
    pub family: i64,
    /// The opened instance; its placement is the frame of the parts.
    pub inst: i64,
    pub spec: CompSpec,
    /// Journal top before the session: cancel goes back to it.
    pub mark: i64,
    /// The parts put into the model, (table, id).
    pub members: Vec<(&'static str, i64)>,
    /// Highest id of each part table after begin: rows above it were added while editing.
    pub top: Vec<(&'static str, i64)>,
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

impl Model {
    /// Edit in place: the parts of `inst` go into the model to be edited with the ordinary tools.
    /// A family with its own parameters, planes or formulas opens in the Advanced editor, which
    /// keeps them.
    pub fn family_edit_begin(&mut self, inst: i64) -> Result<InPlace, Error> {
        let spec = self.component(inst)?;
        if spec.mirror {
            return invalid("family: a mirrored instance cannot be edited in place");
        }
        let fid: i64 =
            self.db
                .query_row("SELECT family FROM comp_type WHERE id=?1", [spec.ctype], |r| {
                    r.get(0)
                })?;
        let f = self.family(fid)?;
        // the drawing layer is kept on finish: not a parameter that shapes the parts
        if f.params.len() > usize::from(layer_param(&f).is_some())
            || !f.refs.is_empty()
            || f.ext.origin.is_some()
            || !f.ext.visible.is_empty()
        {
            return invalid(format!(
                "family: {} has parameters; open it in the Advanced editor",
                f.name
            ));
        }
        let mark = self.op_top()?;
        let members = self.compound("family_edit_begin", |m| m.family_parts(inst))?;
        let mut top = vec![];
        for t in PART_TABLES {
            let v: i64 = self
                .db
                .query_row(&format!("SELECT coalesce(max(id),0) FROM {t}"), [], |r| r.get(0))?;
            top.push((t, v));
        }
        Ok(InPlace { family: fid, inst, spec, mark, members, top })
    }

    /// The session of a recovery copy, whose window is gone: `None` when this model does not hold
    /// it any more (finished, undone, or the instance deleted).
    pub fn family_edit_resume(
        &self,
        family: i64,
        inst: i64,
        mark: i64,
        members: &[(String, i64)],
        top: &[(String, i64)],
    ) -> Result<Option<InPlace>, Error> {
        let known = |v: &[(String, i64)]| -> Vec<(&'static str, i64)> {
            v.iter()
                .filter_map(|(k, id)| Some((*PART_TABLES.iter().find(|t| *t == k)?, *id)))
                .collect()
        };
        if self.op_top()? <= mark {
            return Ok(None);
        }
        let Ok(spec) = self.component(inst) else {
            return Ok(None);
        };
        let of: i64 =
            self.db
                .query_row("SELECT family FROM comp_type WHERE id=?1", [spec.ctype], |r| r.get(0))?;
        let s = InPlace { family, inst, spec, mark, members: known(members), top: known(top) };
        let whole = s.top.len() == PART_TABLES.len();
        Ok((whole && of == family && !self.family_edit_parts(&s, &[])?.is_empty()).then_some(s))
    }

    /// The parts that go back into the family: the members still in the model, rows added while
    /// editing, and `extra`.
    pub fn family_edit_parts(
        &self,
        s: &InPlace,
        extra: &[(&str, i64)],
    ) -> Result<Vec<(String, i64)>, Error> {
        let mut out: Vec<(String, i64)> = vec![];
        let mut push = |k: &str, id: i64| {
            if !(k == "comp" && id == s.inst) && !out.iter().any(|x| x.0 == k && x.1 == id) {
                out.push((k.to_string(), id));
            }
        };
        for (t, id) in &s.members {
            let alive: bool = self.db.query_row(
                &format!("SELECT count(*)>0 FROM {t} WHERE id=?1"),
                [id],
                |r| r.get(0),
            )?;
            if alive {
                push(t, *id);
            }
        }
        for (t, top) in &s.top {
            let mut st = self.db.prepare(&format!("SELECT id FROM {t} WHERE id>?1 ORDER BY id"))?;
            for id in st.query_map([top], |r| r.get::<_, i64>(0))? {
                push(t, id?);
            }
        }
        for (k, id) in extra {
            push(k, *id);
        }
        Ok(out)
    }

    /// Finishes editing in place: the parts become the family content, every instance of the
    /// family is rebuilt (ids stay), and the parts leave the model, in one undo step.
    pub fn family_edit_finish(&mut self, s: &InPlace, extra: &[(&str, i64)]) -> Result<i64, Error> {
        self.family_edit_finish_as(s, extra, &PartScope::All)
    }

    /// Instances of the edited family, the opened one included: more than one asks the person
    /// "all of them or only this one as a new type" before finishing.
    pub fn family_edit_users(&self, s: &InPlace) -> Result<usize, Error> {
        Ok(self.db.query_row(
            "SELECT count(*) FROM comp WHERE ctype IN (SELECT id FROM comp_type WHERE family=?1)",
            [s.family],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }

    /// As `family_edit_finish`; `PartScope::ThisAsNewType` puts the parts into a copy of the
    /// family under that name and moves only the opened instance to it; `Ask` refuses with
    /// `Error::SharedType` when other instances would change.
    pub fn family_edit_finish_as(
        &mut self,
        s: &InPlace,
        extra: &[(&str, i64)],
        scope: &PartScope,
    ) -> Result<i64, Error> {
        if self.op_top()? <= s.mark {
            return invalid("family: the edit was undone; open it again");
        }
        if self.component(s.inst).is_err() {
            return invalid("family: the edited instance was deleted; cancel the edit");
        }
        if *scope == PartScope::ThisType {
            return Err(Error::Invalid("family: the parts belong to the whole family, not to one type".into()));
        }
        if *scope == PartScope::Ask {
            let users = self.family_edit_users(s)?;
            if users > 1 {
                let name: String =
                    self.db.query_row("SELECT name FROM comp_family WHERE id=?1", [s.family], |r| r.get(0))?;
                return Err(Error::SharedType { name, users });
            }
        }
        let (name, def): (String, String) = self.db.query_row(
            "SELECT name, def FROM comp_family WHERE id=?1",
            [s.family],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let old = Family::parse(&def).map_err(fam_err)?;
        let frame = Frame { level: s.spec.level, at: s.spec.at, rotation: s.spec.rotation };
        let parts = self.family_edit_parts(s, extra)?;
        let items: Vec<(&str, i64)> = parts.iter().map(|x| (x.0.as_str(), x.1)).collect();
        let layer = layer_param(&old);
        if let PartScope::ThisAsNewType(new) = scope {
            let text = self.capture_text(new.trim(), old.category, None, layer.as_deref(), &items, &frame)?;
            return self.compound("family_edit_in_place_new_type", |m| {
                m.part_to_new_family(s.inst, &text, new)?;
                for (k, id) in &parts {
                    m.delete_captured(k, *id)?;
                }
                Ok(s.inst)
            });
        }
        let uid = old.meta.uid.as_deref();
        let text = self.capture_text(&name, old.category, uid, layer.as_deref(), &items, &frame)?;
        self.compound("family_edit_in_place", |m| {
            m.reload_family(s.family, &text)?;
            for (k, id) in &parts {
                m.delete_captured(k, *id)?;
            }
            Ok(s.inst)
        })
    }

    /// Abandons editing in place: the model returns to the state before the session.
    pub fn family_edit_cancel(&mut self, s: &InPlace) -> Result<(), Error> {
        self.rollback_to(s.mark)?;
        Ok(())
    }
}
