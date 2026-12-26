// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Writes the kept source entities back (see `ifc::foreign`): an entity the file does not have
//! under its GlobalId is added, a relation is added with the members the file has, and a member
//! that moves under a kept parent leaves the aggregation and containment the model wrote for it
//! (an element has one parent).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::BufRead;

use super::ifc2x3;
use super::post::Put;
use crate::ifc::foreign::Unit;
use crate::ifc::reader::{refs_of, StepFile, Value};
use crate::ifc::step::{compress_guid, hash128, is_global_id, reals, text, TRAILER};

const NONE: &str = "$";

struct Out<'a> {
    f: &'a StepFile,
    /// GlobalId -> entity, for the file and for what was added.
    ids: HashMap<String, u32>,
    next: u32,
    lines: Vec<String>,
    /// Aggregations and containments of the file by member.
    agg_of: HashMap<u32, Vec<u32>>,
    con_of: HashMap<u32, Vec<u32>>,
    /// Relations of the file that lost members: what is left, and the index of the member list.
    left: HashMap<u32, Vec<u32>>,
    at: HashMap<u32, usize>,
    /// Objects that already have a type, (object, classification identification) pairs.
    typed: HashSet<u32>,
    classified: HashSet<(u32, String)>,
    /// (class, name) of the objects of the file: the model wrote its own copy of such a type.
    named: HashSet<(String, String)>,
    skip: HashSet<String>,
}

impl<'a> Out<'a> {
    fn new(f: &'a StepFile) -> Self {
        let mut o = Out {
            f,
            ids: HashMap::new(),
            next: 1,
            lines: vec![],
            agg_of: HashMap::new(),
            con_of: HashMap::new(),
            left: HashMap::new(),
            at: HashMap::new(),
            typed: HashSet::new(),
            classified: HashSet::new(),
            named: HashSet::new(),
            skip: HashSet::new(),
        };
        for (id, class) in f.iter() {
            o.next = o.next.max(id + 1);
            // read through the bounded leaf cache: a streamed file does not keep every entity
            let Some(a) = f.leaf(id) else { continue };
            if let Some(g) = a.first().and_then(Value::as_str).filter(|g| is_global_id(g)) {
                o.ids.entry(g.to_string()).or_insert(id);
            }
            if let Some(n) = a.get(2).and_then(Value::as_str).filter(|n| !n.is_empty()) {
                o.named.insert((class.to_string(), n.to_string()));
            }
            match class {
                "IFCRELAGGREGATES" => {
                    for m in refs_of(a.get(5)) {
                        o.agg_of.entry(m).or_default().push(id);
                    }
                }
                "IFCRELCONTAINEDINSPATIALSTRUCTURE" => {
                    for m in refs_of(a.get(4)) {
                        o.con_of.entry(m).or_default().push(id);
                    }
                }
                "IFCRELDEFINESBYTYPE" => o.typed.extend(refs_of(a.get(4))),
                "IFCRELASSOCIATESCLASSIFICATION" => {
                    let ident = a.get(5).and_then(Value::as_ref).and_then(|c| f.str_at(c, 1));
                    if let Some(i) = ident {
                        for m in refs_of(a.get(4)) {
                            o.classified.insert((m, text(i)));
                        }
                    }
                }
                _ => {}
            }
        }
        o
    }

    fn put(&mut self, id: u32, class: &str, args: &[String]) {
        self.lines.push(format!("#{id}={class}({});", args.join(",")));
    }

    fn add(&mut self, class: &str, args: &[String]) -> u32 {
        let id = self.next;
        self.next += 1;
        self.put(id, class, args);
        id
    }

    /// `a` with its tokens replaced by entity numbers; None when an object it names is not in
    /// the file.
    fn fill(&self, a: &str, base: u32, place: Option<u32>) -> Option<String> {
        let b = a.as_bytes();
        let mut out = String::with_capacity(a.len());
        let (mut quoted, mut i) = (false, 0);
        while i < b.len() {
            let c = b[i];
            if c == b'\'' {
                quoted = !quoted;
            }
            if !quoted && c == b'#' && i + 1 < b.len() {
                match b[i + 1] {
                    b'G' => {
                        let id = self.ids.get(a.get(i + 2..i + 24)?)?;
                        out.push_str(&format!("#{id}"));
                        i += 24;
                        continue;
                    }
                    b'L' => {
                        let mut j = i + 2;
                        while j < b.len() && b[j].is_ascii_digit() {
                            j += 1;
                        }
                        let n: u32 = a.get(i + 2..j)?.parse().ok()?;
                        out.push_str(&format!("#{}", base + n.saturating_sub(1)));
                        i = j;
                        continue;
                    }
                    b'P' => {
                        out.push_str(&place.map_or(NONE.to_string(), |p| format!("#{p}")));
                        i += 2;
                        continue;
                    }
                    _ => {}
                }
            }
            out.push(c as char);
            i += 1;
        }
        Some(out)
    }

    /// One argument; a list keeps the members the file has and is None when none is left.
    fn arg(&self, a: &str, base: u32, place: Option<u32>) -> Option<String> {
        if a.starts_with("(#G") || a.starts_with("(#L") {
            let inner = a.strip_prefix('(')?.strip_suffix(')')?;
            let items: Vec<String> = inner.split(',').filter_map(|s| self.fill(s, base, place)).collect();
            return (!items.is_empty()).then(|| format!("({})", items.join(",")));
        }
        self.fill(a, base, place)
    }

    fn placement(&mut self, fr: [f64; 9]) -> u32 {
        let o = self.add("IFCCARTESIANPOINT", &[reals(&fr[0..3])]);
        let z = self.add("IFCDIRECTION", &[reals(&fr[6..9])]);
        let x = self.add("IFCDIRECTION", &[reals(&fr[3..6])]);
        let ax = self.add("IFCAXIS2PLACEMENT3D", &[format!("#{o}"), format!("#{z}"), format!("#{x}")]);
        self.add("IFCLOCALPLACEMENT", &[NONE.into(), format!("#{ax}")])
    }

    fn entity(&mut self, u: &Unit) {
        let name = u.args.first().map(|n| n.trim_matches('\'').to_string());
        if self.ids.contains_key(&u.key) || self.skip.contains(&u.key) || u.class.ends_with("TYPE") && name.is_some_and(|n| self.named.contains(&(u.class.clone(), n))) {
            return;
        }
        let place = u
            .frame
            .filter(|_| u.args.iter().any(|a| a == "#P"))
            .map(|fr| self.placement(fr));
        // resources of an entity (a load of a kept action) go before it
        let base = self.next;
        let rows: Option<Vec<Vec<String>>> =
            u.ents.iter().map(|(_, row)| row.iter().map(|a| self.arg(a, base, None)).collect()).collect();
        let args: Option<Vec<String>> = u.args.iter().map(|a| self.arg(a, base, place)).collect();
        let (Some(args), Some(rows)) = (args, rows) else { return };
        for ((class, _), row) in u.ents.iter().zip(&rows) {
            self.add(class, row);
        }
        let id = self.next;
        self.next += 1;
        let mut all = vec![format!("'{}'", u.key), NONE.to_string()];
        all.extend(args);
        self.put(id, &u.class, &all);
        self.ids.insert(u.key.clone(), id);
    }

    /// `m` leaves the relations of the file that list it.
    fn leave(&mut self, aggregates: bool, m: u32) {
        let (rels, ix) = if aggregates {
            (self.agg_of.get(&m).cloned().unwrap_or_default(), 5)
        } else {
            (self.con_of.get(&m).cloned().unwrap_or_default(), 4)
        };
        for rel in rels {
            let f = self.f;
            let cur = self.left.entry(rel).or_insert_with(|| refs_of(f.args(rel).get(ix)));
            cur.retain(|x| *x != m);
            self.at.insert(rel, ix);
        }
    }

    fn relation(&mut self, u: &Unit) {
        let base = self.next;
        let args: Option<Vec<String>> = u.args.iter().map(|a| self.arg(a, base, None)).collect();
        let rows: Option<Vec<Vec<String>>> = u
            .ents
            .iter()
            .map(|(_, a)| a.iter().map(|x| self.arg(x, base, None)).collect())
            .collect();
        let (Some(mut args), Some(mut rows)) = (args, rows) else { return };
        // both ends are single references, not member lists
        if u.class == "IFCRELCONNECTSSTRUCTURALACTIVITY" {
            self.rooted(u, &args);
            return;
        }
        let ix = if u.class == "IFCRELAGGREGATES" { 3 } else { 2 };
        let Some(list) = args.get(ix) else { return };
        let mut members: Vec<u32> = list
            .split('#')
            .skip(1)
            .filter_map(|s| s.trim_end_matches([',', ')']).parse().ok())
            .collect();
        match u.class.as_str() {
            "IFCRELDEFINESBYTYPE" => members.retain(|m| !self.typed.contains(m)),
            "IFCRELASSOCIATESCLASSIFICATION" => {
                let ident = u.ents.first().and_then(|e| e.1.get(1)).cloned().unwrap_or_default();
                members.retain(|m| !self.classified.contains(&(*m, ident.clone())));
            }
            _ => {}
        }
        if members.is_empty() {
            return;
        }
        args[ix] = format!("({})", members.iter().map(|m| format!("#{m}")).collect::<Vec<_>>().join(","));
        match u.class.as_str() {
            "IFCRELAGGREGATES" => {
                for m in &members {
                    self.leave(true, *m);
                    self.leave(false, *m);
                }
            }
            "IFCRELCONTAINEDINSPATIALSTRUCTURE" => {
                for m in &members {
                    self.leave(false, *m);
                }
            }
            _ => {}
        }
        // the entities the relation needs (a GlobalId already taken gets a new one), then it
        for (k, ((c, _), row)) in u.ents.iter().zip(rows.iter_mut()).enumerate() {
            let id = base + k as u32;
            let g = row.first().map(|x| x.trim_matches('\'').to_string()).filter(|g| is_global_id(g));
            if let Some(g) = g {
                if self.ids.contains_key(&g) {
                    row[0] = format!("'{}'", compress_guid(hash128(&format!("foreign:{g}:{id}"))));
                } else {
                    self.ids.insert(g, id);
                }
            }
            self.put(id, c, row);
        }
        self.next = base + u.ents.len() as u32;
        self.rooted(u, &args);
    }

    fn rooted(&mut self, u: &Unit, args: &[String]) {
        let id = self.next;
        self.next += 1;
        let g = if is_global_id(&u.key) && !self.ids.contains_key(&u.key) {
            u.key.clone()
        } else {
            compress_guid(hash128(&format!("foreign-rel:{}:{id}", u.key)))
        };
        self.ids.insert(g.clone(), id);
        let mut all = vec![format!("'{g}'"), NONE.to_string()];
        all.extend_from_slice(args);
        self.put(id, &u.class, &all);
    }

    /// The text with the relations that lost members rewritten, then the added lines.
    fn finish(self, body: &str) -> String {
        let mut out = String::with_capacity(body.len() + self.lines.len() * 100);
        for l in body.split_inclusive('\n') {
            self.line(l, &mut out);
        }
        self.tail(&mut out);
        out
    }

    /// One line of the file: a relation that lost members is written with what is left.
    fn line(&self, l: &str, out: &mut dyn Put) {
        match super::post::line_id(l).and_then(|i| self.left.get(&i).map(|m| (i, m))) {
            Some((i, m)) => {
                if let (false, Some(ix), Some(class)) = (m.is_empty(), self.at.get(&i), self.f.type_of(i)) {
                    let mut a = self.f.args(i).to_vec();
                    a[*ix] = Value::List(m.iter().map(|x| Value::Ref(*x)).collect());
                    out.put(&ifc2x3::line(i, class, &a));
                    out.put("\n");
                }
            }
            None => out.put(l),
        }
    }

    /// The added lines and the end of the file.
    fn tail(&self, out: &mut dyn Put) {
        for l in &self.lines {
            out.put(l);
            out.put("\n");
        }
        out.put(TRAILER);
    }
}

/// What the kept units add to the file `f`; None when nothing.
fn plan<'a>(f: &'a StepFile, units: &[Unit], kept: &super::post::Kept) -> Option<Out<'a>> {
    let mut o = Out::new(f);
    // a type the post pass writes for its elements (with its material) is not written bare
    o.skip = kept.values().map(|k| k.guid.clone()).collect();
    for u in units.iter().filter(|u| u.entity) {
        o.entity(u);
    }
    for u in units.iter().filter(|u| !u.entity) {
        o.relation(u);
    }
    (!(o.lines.is_empty() && o.left.is_empty())).then_some(o)
}

/// [`apply`] over a file read line by line (`src`, the text of `f`), written to `out` as it is
/// made. False when there is nothing to add: `out` got nothing and the file stays as it is.
pub(super) fn apply_into(
    f: &StepFile,
    src: &mut dyn BufRead,
    units: &[Unit],
    kept: &super::post::Kept,
    out: &mut dyn Put,
) -> Result<bool, String> {
    if units.is_empty() {
        return Ok(false);
    }
    let Some(o) = plan(f, units, kept) else {
        return Ok(false);
    };
    let (mut l, mut data) = (String::new(), false);
    loop {
        l.clear();
        if src.read_line(&mut l).map_err(|e| format!("kept entities: {e}"))? == 0 {
            return Err("kept entities: file has no trailer".into());
        }
        if data && l == "ENDSEC;\n" {
            break;
        }
        data |= l == "DATA;\n";
        o.line(&l, out);
        if out.stopped() {
            return Ok(true);
        }
    }
    o.tail(out);
    Ok(true)
}

/// `text_in` with the kept units written; the text itself when there is nothing to add.
pub(super) fn apply<'a>(text_in: &'a str, units: &[Unit], kept: &super::post::Kept) -> Result<Cow<'a, str>, String> {
    if units.is_empty() {
        return Ok(Cow::Borrowed(text_in));
    }
    let f = StepFile::parse(text_in.as_bytes()).map_err(|e| format!("kept entities: {e}"))?;
    let body = text_in.strip_suffix(TRAILER).ok_or("kept entities: file has no trailer")?;
    let Some(o) = plan(&f, units, kept) else {
        return Ok(Cow::Borrowed(text_in));
    };
    Ok(Cow::Owned(o.finish(body)))
}
