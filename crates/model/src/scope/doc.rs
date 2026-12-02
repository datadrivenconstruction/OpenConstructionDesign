// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The work wanted as one document (`ddc-scope/1`) for another program: lasting ids only, never a
//! row id, in an order that depends on the content alone. The export does not send it yet.

use serde_json::{json, Value as J};

use super::*;

pub const SCHEMA: &str = "ddc-scope/1";

impl Model {
    fn scope_key(&self, s: &Subject, places: &[(i64, String, String)]) -> Result<J, Error> {
        let key = match s.kind.as_str() {
            PROJECT => String::new(),
            PLACE => places.iter().find(|p| p.0 == s.id).map(|p| p.1.clone()).unwrap_or_default(),
            k if TYPES.contains(&k) => match self.type_uid(k, s.id)? {
                Some(u) => u,
                None => crate::minted_key(k, s.id),
            },
            k => match self.element_key(k, s.id)? {
                Some((key, _)) => key,
                None => crate::minted_key(k, s.id),
            },
        };
        Ok(json!({ "kind": s.kind, "key": key, "part": s.part }))
    }

    /// The document; equal content gives equal bytes.
    pub fn scope_doc(&self) -> Result<J, Error> {
        let places = self.places()?;
        let keys = |list: &[Subject]| -> Result<Vec<J>, Error> {
            let mut v = list.iter().map(|s| self.scope_key(s, &places)).collect::<Result<Vec<_>, _>>()?;
            v.sort_by_key(J::to_string);
            Ok(v)
        };
        let mut intents = vec![];
        for i in self.intents()? {
            intents.push(json!({
                "uid": i.uid, "text": i.text, "lang": i.lang, "author": i.author, "done": i.done,
                "on": keys(&i.on)?, "except": keys(&i.except)?,
            }));
        }
        let mut facts = vec![];
        for f in self.facts()? {
            let s = &f.spec;
            facts.push(json!({
                "uid": s.uid, "subject": self.scope_key(&s.subject, &places)?, "moment": s.moment.key(),
                "name": s.name, "value": s.value, "range": s.range.map(|r| [r.0, r.1]), "unit": s.unit,
                "source": s.source.key(), "evidence": s.evidence,
                "confirmed_by": f.confirmed_by, "confirmed_at": f.confirmed_at, "counts": f.counts(),
            }));
        }
        let mut sites: Vec<J> = places.iter().map(|p| json!({ "uid": p.1, "label": p.2 })).collect();
        for list in [&mut intents, &mut facts, &mut sites] {
            list.sort_by_key(|x| x["uid"].to_string());
        }
        Ok(json!({ "schema": SCHEMA, "intents": intents, "facts": facts, "places": sites }))
    }
}
