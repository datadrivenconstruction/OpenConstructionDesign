// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Advice for a create call a handler refused: the words and elements of this project that
//! would have passed, and the call with them put in where the choice is clear. It reads the
//! call against the model; it never reads the wording of the refusal.

use super::plan::{self, ElRef, IdOrNew, NewElem, PlanOp};
use super::session::Core;
use super::sets::norm_cat;
use super::{create_more, fmt, materials, rows, tools_write};
use ddc_ai::contract::{sendable, words, Repair};
use ddc_geom::component::Hosting;
use ddc_geom::mep::{Domain, PipeMaterial};
use ddc_geom::steel::ConnKind;
use serde_json::{json, Value as J};

/// A wall farther than this from the asked point is named, not chosen, metres.
const WALL_REACH: f64 = 5.0;
/// Advice on this many items; the rest usually share the fault.
const ITEMS: usize = 4;

/// The listed word a mistyped one means.
fn nearest(given: &str, all: &[String]) -> Option<String> {
    let names: Vec<&str> = all.iter().map(String::as_str).collect();
    ddc_ai::schema::closest_name(given, &names).map(str::to_string)
}

/// The hints gathered so far and the call being corrected.
struct Draft {
    call: J,
    hints: Vec<String>,
    changed: bool,
    /// A fault was found that nothing here can mend.
    open: bool,
}

impl Draft {
    fn hint(&mut self, i: usize, field: &str, text: &str, fix: Option<J>) {
        if self.hints.len() < ITEMS {
            self.hints.push(format!("items[{i}].{field}: {text}"));
        }
        match fix {
            Some(v) => {
                self.call["items"][i][field] = v;
                self.changed = true;
            }
            None => self.open = true,
        }
    }
}

/// What to send instead of a refused call; `None` when nothing in it looks wrong here.
pub(super) fn advise(c: &Core, tool: &str, args: &J) -> Option<Repair> {
    if tool != "create_elements" {
        return None;
    }
    let word = args["cat"].as_str()?;
    if super::elem_create::kind(word).is_some() {
        return None;
    }
    let table = plan::type_table(word);
    let Some(cat) = norm_cat(word).or_else(|| table.as_ref().ok().copied()) else {
        let all = ddc_ai::catalog::CREATE_CATS;
        let near = nearest(word, &all.map(str::to_string));
        let hint = format!("cat: {}", words(&all.map(|w| w.to_string())));
        let args = near.and_then(|w| {
            let mut call = args.clone();
            call["cat"] = json!(w);
            sendable(call)
        });
        return Some(Repair { hint, args });
    };
    if table.is_ok() {
        return None;
    }
    let mut d = Draft { call: args.clone(), hints: vec![], changed: false, open: false };
    for (i, raw) in args["items"].as_array()?.iter().enumerate() {
        if !raw.is_object() {
            continue;
        }
        let o = create_more::type_alias(raw);
        level(c, &mut d, i, &o);
        match cat {
            "wall" => named_type(c, &mut d, i, &o, "wall_type"),
            "floor" | "ceiling" | "roof" => named_type(c, &mut d, i, &o, "slab_type"),
            "column" | "beam" => named_type(c, &mut d, i, &o, "member_type"),
            "door" | "window" => host_wall(c, &mut d, i, &o),
            "comp" => component(c, &mut d, i, &o),
            "mep" => run(c, &mut d, i, &o),
            "steel_conn" => connection(&mut d, i, &o),
            _ => {}
        }
    }
    if d.hints.is_empty() {
        return None;
    }
    let args = if d.changed && !d.open { sendable(d.call) } else { None };
    Some(Repair { hint: d.hints.join("; "), args })
}

/// The same for every other tool, and for what [`advise`] does not look at: a level or an element
/// that is not there, and lengths in another unit. `why` is only asked whether it is about a level.
pub(super) fn elsewhere(c: &Core, tool: &str, args: &J, why: &str, edits: bool) -> Option<Repair> {
    let mut hints: Vec<String> = vec![];
    let mut call = args.clone();
    let (mut changed, mut open) = (false, false);
    // a type and a new element of `create_elements` have words of their own
    if tool != "create_elements" {
        if why.to_lowercase().contains("level") {
            let real = c.ed.levels().into_iter().map(|l| (l.0, l.1));
            let all: Vec<(i64, String)> = real.chain(create_more::planned_levels(c)).collect();
            for key in ["level", "top_level", "to_level"] {
                if !(args[key].is_i64() || args[key].is_string()) || tools_write::level_of(c, args, key, 0).is_ok() {
                    continue;
                }
                let names: Vec<String> = all.iter().map(|l| l.1.clone()).collect();
                let list: Vec<String> = all.iter().map(|l| format!("level:{} {}", l.0, fmt::text(&l.1))).collect();
                hints.push(format!("{key}: one of {}", words(&list)));
                match args[key].as_str().and_then(|g| nearest(g, &names)) {
                    Some(n) => {
                        call[key] = json!(n);
                        changed = true;
                    }
                    None => open = true,
                }
            }
        }
        for said in missing_refs(c, args) {
            hints.push(said);
            open = true;
        }
    }
    let unit = match tool {
        "create_elements" => super::said::unit_in_text(args),
        _ => None,
    };
    if let Some(u) = unit.or_else(|| super::said::units_warning(args).filter(|_| edits)) {
        hints.push(u);
        open = true;
    }
    if hints.is_empty() {
        return None;
    }
    let args = if changed && !open { sendable(call) } else { None };
    Some(Repair { hint: hints.join("; "), args })
}

/// References of the call to elements that are not in the project: how many of the kind there are,
/// and the kinds that do have this number.
fn missing_refs(c: &Core, args: &J) -> Vec<String> {
    fn gather(v: &J, named: bool, out: &mut Vec<String>) {
        const KEYS: [&str; 9] = ["ref", "refs", "element", "elements", "target", "host", "hosts", "wall", "walls"];
        match v {
            J::String(s) if named && !out.contains(s) => out.push(s.clone()),
            J::Array(a) => a.iter().for_each(|x| gather(x, named, out)),
            J::Object(o) => o.iter().for_each(|(k, x)| gather(x, KEYS.contains(&k.as_str()), out)),
            _ => {}
        }
    }
    let mut said = vec![];
    gather(args, false, &mut said);
    let all = rows::listed_light(&c.ed);
    let mut out = vec![];
    for s in &said {
        let Ok(r) = ElRef::parse(s) else { continue };
        let (IdOrNew::Id(id), Some(cat)) = (&r.id, norm_cat(&r.cat)) else { continue };
        let table = super::sets::table_of(cat);
        if table.is_empty() {
            continue;
        }
        let mut same = all.iter().filter(|x| rows::key_of(x).table() == table).peekable();
        // a kind these rows do not list is not judged
        if same.peek().is_none() && row_of(c, &r, table).is_some() || same.any(|x| x.id() == *id) {
            continue;
        }
        // doors and windows share a table: only the kind that was named is counted
        let n = all.iter().filter(|x| x.cat == cat || (cat == table && rows::key_of(x).table() == table)).count();
        let mut other: Vec<String> = all.iter().filter(|x| x.id() == *id).map(|x| format!("{}:{id}", x.cat)).collect();
        other.truncate(3);
        let has = if other.is_empty() { String::new() } else { format!(", the number {id} belongs to {}", other.join(", ")) };
        out.push(format!("{} is not in the project ({n} of {cat} are{has}): take references from {}", fmt::text(s), rows_call(cat)));
        if out.len() == ITEMS {
            break;
        }
    }
    out
}

/// The call that lists every element of a category, as it is to be sent.
pub(super) fn rows_call(cat: &str) -> String {
    let filter = if crate::query::cat_word(cat) == Some(cat) {
        cat.to_string()
    } else if cat == "imported" || rows::MORE_TABLES.contains(&cat) {
        format!("category={cat}")
    } else if cat == "level" {
        return "list_levels {}".to_string();
    } else {
        return "query_elements".to_string();
    };
    format!("query_elements {}", json!({ "filter": filter }))
}

fn level(c: &Core, d: &mut Draft, i: usize, o: &J) {
    for key in ["level", "top_level"] {
        if o[key].is_null() || tools_write::level_of(c, o, key, 0).is_ok() {
            continue;
        }
        let real = c.ed.levels().into_iter().map(|l| (l.0, l.1));
        let all: Vec<String> = real.chain(create_more::planned_levels(c)).map(|l| l.1).collect();
        let pick = o[key].as_str().and_then(|g| nearest(g, &all)).map(|n| json!(n));
        let list: Vec<String> = all.iter().map(|n| fmt::text(n)).collect();
        d.hint(i, key, &format!("a level: {}", words(&list)), pick);
    }
}

/// (id, name) of every row of a type or system table.
fn listed(c: &Core, sql: &str) -> Vec<(i64, String)> {
    rows::sql_rows(&c.ed.model, sql, |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
}

/// The row a reference names, when it is in the model or in this plan.
fn row_of(c: &Core, r: &ElRef, table: &str) -> Option<i64> {
    let id = match r.id {
        IdOrNew::Id(n) => n,
        IdOrNew::New(s) => *c.plan.slots.get(&s)?,
    };
    let q = format!("SELECT id FROM {table} WHERE id={id}");
    rows::sql_rows(&c.ed.model, &q, |r| r.get::<_, i64>(0)).into_iter().next()
}

fn known_type(c: &Core, o: &J, table: &str) -> bool {
    match tools_write::type_ref(c, o, table) {
        Ok(None) => true,
        Ok(Some(r)) => {
            plan::type_table(&r.cat).ok() == Some(table) && (r.slot().is_some() || row_of(c, &r, table).is_some())
        }
        Err(_) => false,
    }
}

fn named_type(c: &Core, d: &mut Draft, i: usize, o: &J, table: &str) {
    if known_type(c, o, table) {
        return;
    }
    let all: Vec<String> = listed(c, &format!("SELECT id, name FROM {table} ORDER BY id")).into_iter().map(|t| t.1).collect();
    let pick = o["type"].as_str().and_then(|g| nearest(g, &all)).map(|n| json!(n));
    let list: Vec<String> = all.iter().map(|n| fmt::text(n)).collect();
    d.hint(i, "type", &format!("a {table}: {}; or leave type out", words(&list)), pick);
}

/// Straight walls of the item's level: (id, start, end).
fn walls(c: &Core, o: &J) -> Vec<(i64, (f64, f64), (f64, f64))> {
    let Ok(lv) = tools_write::level_of(c, o, "level", c.view.level) else { return vec![] };
    let q = format!("SELECT id, ax, ay, bx, by FROM wall WHERE level={lv} AND COALESCE(bulge, 0)=0 ORDER BY id");
    rows::sql_rows(&c.ed.model, &q, |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?))))
}

/// A wall as a call names it: one of this plan by its slot.
fn wall_ref(c: &Core, id: i64) -> String {
    let planned = c.plan.items.iter().find_map(|i| match &i.op {
        PlanOp::Create { slot0, items, .. } => items.iter().zip(*slot0..).find_map(|(e, s)| {
            (matches!(e, NewElem::Wall { .. }) && c.plan.slots.get(&s) == Some(&id)).then_some(s)
        }),
        _ => None,
    });
    planned.map_or_else(|| format!("wall:{id}"), |s| format!("wall:n{s}"))
}

fn wall_list(c: &Core, all: &[(i64, (f64, f64), (f64, f64))]) -> String {
    let list: Vec<String> = all.iter().map(|w| wall_ref(c, w.0)).collect();
    if list.is_empty() {
        "none on this level yet".to_string()
    } else {
        words(&list)
    }
}

fn is_wall(c: &Core, v: &J) -> bool {
    let r = v.as_str().and_then(|s| ElRef::parse(s).ok());
    r.is_some_and(|r| norm_cat(&r.cat) == Some("wall") && row_of(c, &r, "wall").is_some())
}

fn host_wall(c: &Core, d: &mut Draft, i: usize, o: &J) {
    if is_wall(c, &o["wall"]) {
        return;
    }
    let all = walls(c, o);
    let only = match all.as_slice() {
        [w] => Some(json!(wall_ref(c, w.0))),
        _ => None,
    };
    d.hint(i, "wall", &format!("a wall reference: {}", wall_list(c, &all)), only);
}

/// The place of a plan point on a wall: metres along it, to its left, and the distance.
pub(super) fn on_wall(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> (f64, f64, f64) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy).max(1e-9);
    let (u, q) = ((dx / len, dy / len), (p.0 - a.0, p.1 - a.1));
    let t = (q.0 * u.0 + q.1 * u.1).clamp(0.0, len);
    let foot = (a.0 + u.0 * t, a.1 + u.1 * t);
    (t, u.0 * q.1 - u.1 * q.0, (p.0 - foot.0).hypot(p.1 - foot.1))
}

fn component(c: &Core, d: &mut Draft, i: usize, o: &J) {
    let sql = "SELECT t.id, f.name || ' / ' || t.name FROM comp_type t JOIN comp_family f ON f.id=t.family ORDER BY t.id";
    let given = tools_write::type_ref(c, o, "comp_type").ok().flatten();
    let id = given.as_ref().and_then(|r| row_of(c, r, "comp_type"));
    let Some(id) = id else {
        let all = listed(c, sql);
        let names: Vec<String> = all.iter().map(|t| t.1.clone()).collect();
        let hit = o["type"].as_str().and_then(|g| {
            let g = g.trim().to_lowercase();
            let mut of_family = all.iter().filter(|t| t.1.to_lowercase().split(" / ").any(|w| w == g));
            match (of_family.next(), of_family.next()) {
                (Some(t), None) => Some(t.0),
                _ => nearest(&g, &names).and_then(|n| all.iter().find(|t| t.1 == n)).map(|t| t.0),
            }
        });
        let list: Vec<String> = all.iter().map(|t| format!("comp_type:{} {}", t.0, fmt::text(&t.1))).collect();
        let text = if list.is_empty() { "no family is loaded: load_family first".to_string() } else { words(&list) };
        d.hint(i, "type", &text, hit.map(|t| json!(format!("comp_type:{t}"))));
        return;
    };
    let q = format!("SELECT family FROM comp_type WHERE id={id}");
    let Some(fam) = rows::sql_rows(&c.ed.model, &q, |r| r.get::<_, i64>(0)).into_iter().next() else { return };
    let Ok(f) = c.ed.model.family(fam) else { return };
    let host = o["host"].as_str().and_then(|s| ElRef::parse(s).ok());
    let host_cat = host.as_ref().and_then(|r| norm_cat(&r.cat));
    let wanted = match f.hosting {
        Hosting::Wall => {
            if !is_wall(c, &o["host"]) {
                wall_place(c, d, i, o);
            }
            return;
        }
        Hosting::Floor => Some("floor"),
        Hosting::Ceiling => Some("ceiling"),
        Hosting::None => None,
        Hosting::Face => return,
    };
    let on_roof = host_cat == Some("roof") && f.hosting != Hosting::Ceiling;
    if host.is_some() && host_cat != wanted && !on_roof {
        let text = match wanted {
            Some("floor") => "a floor or roof reference, or leave host out".to_string(),
            Some(w) => format!("a {w} reference, or leave host out"),
            None => "this family takes no host but a roof: leave it out".to_string(),
        };
        d.hint(i, "host", &text, Some(J::Null));
    }
}

/// A wall-hosted family named without its wall: the nearest wall, and the place on it.
fn wall_place(c: &Core, d: &mut Draft, i: usize, o: &J) {
    let all = walls(c, o);
    let p = tools_write::p2(&o["at"], "at").ok();
    let near = p.and_then(|p| {
        let placed = all.iter().map(|w| (w.0, on_wall(p, w.1, w.2)));
        placed.min_by(|x, y| x.1 .2.total_cmp(&y.1 .2)).filter(|w| w.1 .2 <= WALL_REACH)
    });
    let text = format!(
        "the family stands on a wall: host wall:ID, at [along the wall, 0, z]; walls: {}",
        wall_list(c, &all)
    );
    let Some((id, (along, left, off))) = near else {
        return d.hint(i, "host", &text, None);
    };
    let mm = |x: f64| (x * 1000.0).round() / 1000.0;
    d.hint(i, "host", &text, Some(json!(wall_ref(c, id))));
    let z = o["at"][2].as_f64().unwrap_or(0.0);
    let left = if off <= 0.5 { left } else { 0.0 };
    d.call["items"][i]["at"] = json!([mm(along), mm(left), z]);
}

fn run(c: &Core, d: &mut Draft, i: usize, o: &J) {
    let all = listed(c, "SELECT id, name FROM mep_system ORDER BY id");
    let sys = o["system"].as_str().and_then(|s| ElRef::parse(s).ok());
    if sys.and_then(|r| row_of(c, &r, "mep_system")).is_none() {
        let only = match all.as_slice() {
            [s] => Some(json!(format!("mep_system:{}", s.0))),
            _ => None,
        };
        let list: Vec<String> = all.iter().map(|s| format!("mep_system:{} {}", s.0, fmt::text(&s.1))).collect();
        let text = if list.is_empty() {
            "the project has no system: supply_fixtures, power_devices or route_mep make their own".to_string()
        } else {
            words(&list)
        };
        d.hint(i, "system", &text, only);
    }
    let names: Vec<String> = Domain::ALL.iter().map(|k| k.name().to_string()).collect();
    let domain = o["domain"].as_str().unwrap_or("pipe");
    if domain != "tray" && Domain::parse(domain).is_none() {
        d.hint(i, "domain", &words(&names), nearest(domain, &names).map(|n| json!(n)));
        return;
    }
    if domain != "pipe" {
        if o["diameter"].is_null() && (o["width"].is_null() || o["height"].is_null() || domain == "conduit") {
            let need = if domain == "conduit" { "diameter" } else { "width and height, or diameter," };
            d.hint(i, if domain == "conduit" { "diameter" } else { "width" }, &format!("a {domain} needs {need} in metres"), None);
        }
        return;
    }
    let mat = o["material"].as_str().unwrap_or("Steel");
    let pipe = materials::pipe_material(mat);
    if pipe.is_none() {
        let names: Vec<String> = PipeMaterial::ALL.iter().map(|m| m.name().to_string()).collect();
        d.hint(i, "material", &words(&names), nearest(mat, &names).map(|n| json!(n)));
    }
    if let Some(m) = pipe {
        let sizes: Vec<u32> = m.sizes().iter().map(|s| s.dn).collect();
        let dn = o["dn"].as_f64();
        if !dn.is_some_and(|n| sizes.iter().any(|s| f64::from(*s) == n)) {
            // a size between two catalogue sizes means the nearer one
            let gap = |s: u32| (f64::from(s) - dn.unwrap_or(0.0)).abs();
            let pick = dn.filter(|n| *n >= 1.0).and_then(|_| sizes.iter().copied().min_by(|a, b| gap(*a).total_cmp(&gap(*b))));
            let list: Vec<String> = sizes.iter().map(u32::to_string).collect();
            d.hint(i, "dn", &format!("nominal mm of {}: {}", m.name(), words(&list)), pick.map(|n| json!(n)));
        }
    }
}

fn connection(d: &mut Draft, i: usize, o: &J) {
    let names: Vec<String> = ConnKind::ALL.iter().map(|k| k.key().to_string()).collect();
    let word = o["type"].as_str().or(o["kind"].as_str()).unwrap_or_default();
    let Some(kind) = ConnKind::parse(word) else {
        d.hint(i, "type", &words(&names), nearest(word, &names).map(|n| json!(n)));
        return;
    };
    let (lo, hi) = kind.arity();
    let n = o["members"].as_array().map_or(0, Vec::len);
    if n < lo || n > hi {
        let count = if lo == hi { lo.to_string() } else { format!("{lo}..{hi}") };
        d.hint(i, "members", &format!("{count} references: {}", kind.members_hint()), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_point_becomes_a_place_on_the_wall() {
        let (t, left, off) = on_wall((2.0, 1.2), (0.0, 1.0), (4.0, 1.0));
        assert!((t - 2.0).abs() < 1e-9 && (left - 0.2).abs() < 1e-9 && (off - 0.2).abs() < 1e-9);
        let (t, _, off) = on_wall((7.0, 1.0), (0.0, 1.0), (4.0, 1.0));
        assert!((t - 4.0).abs() < 1e-9 && (off - 3.0).abs() < 1e-9);
    }
}

#[cfg(test)]
#[path = "hint_calls_tests.rs"]
mod hint_calls_tests;
