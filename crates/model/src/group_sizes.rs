// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An instance changed as a whole in size or type: the change reaches every instance of its group,
//! or the instance becomes a group of its own.

use super::{Before, Changed, Guard, Is, Part, Sql};
use crate::groups::{has_table, save_members};
use crate::{Error, Model};
use rusqlite::{params, types::Value, Connection};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const GROUP_INSTANCE_MSG: &str =
    "one instance of a group cannot get another size or type than the rest: edit the group, or make this one its own group";

/// What became of an instance that was changed as a whole.
#[derive(Clone, Debug, PartialEq)]
pub struct Evened {
    pub inst: i64,
    /// The group the instance is of now.
    pub group: String,
    /// The instance left its group; otherwise all the others changed with it.
    pub own: bool,
}

/// The row of an instance, which goes along when it is moved or turned as a whole.
#[derive(Clone, PartialEq)]
pub(super) struct Stand {
    group: i64,
    at: (f64, f64),
    rot: f64,
    mirror: bool,
}

pub(super) fn stands(db: &Connection) -> Result<HashMap<i64, Stand>, Error> {
    let mut st = db.prepare_cached("SELECT id,grp,x,y,rot,mirror<>0 FROM group_inst")?;
    let rows = st.query_map([], |r| {
        Ok((r.get(0)?, Stand { group: r.get(1)?, at: (r.get(2)?, r.get(3)?), rot: r.get(4)?, mirror: r.get(5)? }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Where an element stands or hangs: no size.
const PLACE: &[&str] = &["id", "level", "wall", "view_id", "frot"];
/// Seen by the distances between them.
const POINTS: &[(&str, &str)] =
    &[("ax", "ay"), ("bx", "by"), ("x", "y"), ("tx", "ty"), ("px", "py"), ("x1", "y1"), ("x2", "y2"), ("cx", "cy")];
/// Heights over a level: a whole instance may be lifted, one of them against the others is a size.
const HEIGHTS: &[&str] = &["base_offset", "top_offset", "offset", "z", "az", "bz", "elevation"];
/// A mirror turns these round.
const HANDED: &[&str] = &["offset0", "swing_side", "swing_hinge", "side", "turn", "along", "start_edge", "bulge", "mirror"];
/// Written in the axes of the project: compared unless the instance is turned.
const DRAWN: &[&str] = &[
    "points", "form", "positions", "def", "plane", "path", "block", "boundary", "ring", "outline", "slope", "data", "edges",
    "tilt", "rotation", "angle", "roll",
];
const DRAWN_PARTS: &[&str] = &["slab_shape", "skylight", "rebar_set"];

type P = (f64, f64);

/// The sizes of an instance, member by member as the definition names them.
#[derive(Default)]
struct Sizes {
    plain: BTreeMap<String, String>,
    handed: BTreeMap<String, String>,
    drawn: BTreeMap<String, String>,
    points: Vec<P>,
    /// What depends on the storey, and the storeys.
    tops: BTreeMap<String, String>,
    heights: Vec<f64>,
    levels: Vec<String>,
}

fn text(v: &Value) -> String {
    match v {
        Value::Real(x) => format!("{:.6}", if x.abs() < 5e-7 { 0.0 } else { *x }),
        Value::Integer(i) => format!("{i}"),
        other => format!("{other:?}"),
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Real(x) => Some(*x),
        Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

impl Sizes {
    /// `rides`: placed along its host; `cut`: its top hangs on something, so its height is not its own.
    fn add(&mut self, (kind, key): (&str, i64), rows: &[Vec<Value>], sql: &Sql, rides: bool, cut: bool) {
        let who = format!("{kind} {key}");
        if rows.is_empty() {
            return;
        }
        self.plain.insert(who.clone(), String::new());
        let mut parts: BTreeMap<(&str, bool), Vec<String>> = BTreeMap::new();
        for row in rows {
            let Some((q, vals)) = sql.of_row(kind, row) else { continue };
            let of = q.of.as_str();
            let named: HashMap<&str, &Value> = q.cols.iter().map(String::as_str).zip(vals).collect();
            let get = |c: &str| named.get(c).and_then(|v| number(v));
            let drawn = DRAWN_PARTS.contains(&of);
            let corner = of != kind && named.contains_key("x") && !drawn;
            if (of == kind && !rides) || corner {
                self.points.extend(POINTS.iter().filter_map(|(x, y)| get(x).zip(get(y))));
            }
            if of != kind {
                let line: Vec<String> = q
                    .cols
                    .iter()
                    .zip(vals)
                    .filter(|(c, _)| !corner || !(*c == "x" || *c == "y"))
                    .map(|(c, v)| match number(v) {
                        Some(b) if c == "bulge" => text(&Value::Real(b.abs())),
                        _ => text(v),
                    })
                    .collect();
                parts.entry((of, drawn)).or_default().push(line.join("|"));
                continue;
            }
            for (c, v) in q.cols.iter().map(String::as_str).zip(vals) {
                let point = POINTS.iter().any(|p| p.0 == c || p.1 == c);
                if PLACE.contains(&c) || (point && !rides) || (cut && c == "height") {
                    if c == "level" {
                        self.levels.push(text(v));
                    }
                    continue;
                }
                let name = format!("{who} {c}");
                let (v, n) = (text(v), number(v));
                // with no level at the top its offset counts from the base
                let from_base = c == "top_offset" && matches!(named.get("top_level"), Some(Value::Null));
                let hangs = kind == "ceiling" && c == "height";
                let side = c == "offset" && !matches!(kind, "slab" | "roof");
                if c == "top_level" {
                    self.tops.insert(name, v);
                } else if point || side || HANDED.contains(&c) || (rides && c == "rotation") {
                    let turned_round = n.filter(|_| c == "bulge").map(|b| text(&Value::Real(b.abs())));
                    self.handed.insert(name, turned_round.unwrap_or(v));
                } else if (HEIGHTS.contains(&c) && !from_base) || hangs {
                    self.heights.extend(n);
                } else if DRAWN.contains(&c) {
                    self.drawn.insert(name, v);
                } else {
                    self.plain.insert(name, v);
                }
            }
        }
        for ((table, drawn), mut lines) in parts {
            lines.sort();
            let to = if drawn { &mut self.drawn } else { &mut self.handed };
            to.insert(format!("{who} {table}"), lines.join("\n"));
        }
    }

    /// Distances that tell one outline from another wherever it stands: to the first point, to the
    /// one farthest from it, and from point to point.
    fn spans(&self) -> Vec<f64> {
        let Some(&o) = self.points.first() else { return vec![] };
        let d = |a: P, b: P| (a.0 - b.0).hypot(a.1 - b.1);
        let far = self.points.iter().copied().fold(o, |f, p| if d(o, p) > d(o, f) + 1e-6 { p } else { f });
        let mut out: Vec<f64> = self.points.iter().flat_map(|p| [d(*p, o), d(*p, far)]).collect();
        out.extend(self.points.windows(2).map(|w| d(w[0], w[1])));
        out
    }

    fn rises(&self) -> Vec<f64> {
        let base = self.heights.first().copied().unwrap_or_default();
        self.heights.iter().map(|h| h - base).collect()
    }
}

fn near(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// The text without its numbers, and the numbers.
fn spelled(s: &str) -> (String, Vec<f64>) {
    let (mut rest, mut numbers, mut run) = (String::new(), vec![], String::new());
    for c in s.chars().chain(['\n']) {
        let part = c.is_ascii_digit() || c == '.' || (c == '-' && run.is_empty()) || (!run.is_empty() && matches!(c, 'e' | 'E'));
        if part || (matches!(c, '-' | '+') && run.ends_with(['e', 'E'])) {
            run.push(c);
            continue;
        }
        match run.parse::<f64>() {
            Ok(x) => numbers.push(x),
            Err(_) => rest.push_str(&run),
        }
        run.clear();
        rest.push(c);
    }
    (rest, numbers)
}

/// Nothing but the place differs: every number is as it was or went along by `by`.
fn same_drawing(was: Option<&String>, now: Option<&String>, by: P) -> bool {
    let (Some(was), Some(now)) = (was, now) else { return was == now };
    if was == now || (was.starts_with("Blob") && by != (0.0, 0.0)) {
        return true;
    }
    let ((text, a), (other, b)) = (spelled(was), spelled(now));
    let went = |d: f64| [0.0, by.0, by.1].iter().any(|x| (d - x).abs() < 3e-6);
    text == other && a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| went(b - a))
}

/// An instance before and after the step.
struct Both {
    was: Sizes,
    now: Sizes,
    stood: Stand,
    stands: Stand,
}

impl Both {
    /// How far it went without a turn.
    fn went(&self) -> Option<P> {
        let (a, b) = (&self.stood, &self.stands);
        if (a.rot - b.rot).abs() > 1e-9 || a.mirror != b.mirror {
            return None;
        }
        let d = (b.at.0 - a.at.0, b.at.1 - a.at.1);
        // its row may go along only after this look
        let first = self.was.points.first().zip(self.now.points.first());
        let first = first.map_or((0.0, 0.0), |(a, b)| (b.0 - a.0, b.1 - a.1));
        Some(if d == (0.0, 0.0) { first } else { d })
    }

    fn redrawn(&self, name: &str) -> bool {
        self.went().is_some_and(|by| !same_drawing(self.was.drawn.get(name), self.now.drawn.get(name), by))
    }
}

/// `a` got something in the step that `b`, which had the same or stayed as it was, has not.
/// `b`: `None` while the other instance is being edited, so that nothing may be carried to it.
fn differs(a: &Both, b: Option<&Both>) -> bool {
    type Of = fn(&Sizes) -> &BTreeMap<String, String>;
    let map = |pick: Of| {
        let names: HashSet<&String> = pick(&a.was).keys().chain(pick(&a.now).keys()).collect();
        names.into_iter().any(|n| {
            let (was, now) = (pick(&a.was).get(n), pick(&a.now).get(n));
            was != now
                && b.is_none_or(|b| {
                    let (b_was, b_now) = (pick(&b.was).get(n), pick(&b.now).get(n));
                    b_now != now && (b_was == b_now || b_was == was)
                })
        })
    };
    let list = |of: fn(&Sizes) -> Vec<f64>| {
        let (was, now) = (of(&a.was), of(&a.now));
        !near(&was, &now)
            && b.is_none_or(|b| {
                let (b_was, b_now) = (of(&b.was), of(&b.now));
                !near(&b_now, &now) && (near(&b_was, &b_now) || near(&b_was, &was))
            })
    };
    let drawn: HashSet<&String> = a.was.drawn.keys().chain(a.now.drawn.keys()).collect();
    map(|s| &s.plain)
        || (a.stood.mirror == a.stands.mirror && map(|s| &s.handed))
        || drawn.into_iter().any(|n| a.redrawn(n) && b.is_none_or(|b| !b.redrawn(n)))
        || list(Sizes::spans)
        || (a.was.levels == a.now.levels && (map(|s| &s.tops) || list(Sizes::rises)))
}

/// The instances that `changed` made unlike the rest of their group, one for each group.
pub(super) fn odd(
    db: &Connection,
    before: &Before,
    changed: &[Changed],
    open: Option<i64>,
    sql: &Sql,
) -> Result<Vec<i64>, Error> {
    if changed.is_empty() {
        return Ok(vec![]);
    }
    let now_at = stands(db)?;
    let now: HashMap<usize, &Changed> = changed.iter().map(|c| (c.member, c)).collect();
    let touched: HashSet<i64> = changed.iter().map(|c| before.members[c.member].inst).collect();
    let groups: HashSet<i64> = touched.iter().filter_map(|i| now_at.get(i)).map(|s| s.group).collect();
    let mut of: BTreeMap<i64, BTreeMap<i64, Both>> = BTreeMap::new();
    for (n, m) in before.members.iter().enumerate() {
        let (Some(was), Some(at)) = (before.stands.get(&m.inst), now_at.get(&m.inst)) else { continue };
        if was.group != at.group || !groups.contains(&at.group) {
            continue;
        }
        let s = of.entry(at.group).or_default().entry(m.inst).or_insert_with(|| Both {
            was: Sizes::default(),
            now: Sizes::default(),
            stood: was.clone(),
            stands: at.clone(),
        });
        let rows = now.get(&n).map_or(&m.row, |c| &c.row);
        let ties = now.get(&n).map_or(&m.ties, |c| &c.ties);
        let cut = !m.ties.is_empty() || !ties.is_empty();
        let who = (m.key.0.as_str(), m.def);
        s.was.add(who, &m.row, sql, m.rides, cut);
        s.now.add(who, rows, sql, m.rides, cut);
        for (to, ties) in [(&mut s.was, &m.ties), (&mut s.now, ties)] {
            for t in ties.iter().filter(|t| t.0 == "level") {
                to.plain.insert(format!("{} {} top", m.key.0, m.def), text(&t.2));
                to.tops.insert(format!("{} {} top", m.key.0, m.def), t.1.to_string());
            }
        }
    }
    let edited = open.and_then(|i| now_at.get(&i)).map(|s| s.group);
    let mut out = vec![];
    for (group, insts) in of {
        let unlike = |i: &i64| {
            let a = &insts[i];
            touched.contains(i)
                && !a.now.plain.is_empty()
                && (insts.iter().any(|(j, b)| j != i && differs(a, Some(b))) || (edited == Some(group) && differs(a, None)))
        };
        let odd: Vec<i64> = insts.keys().copied().filter(unlike).collect();
        let Some(&first) = odd.first() else { continue };
        // nobody can say which of two is meant, and an edit under way is not written over
        if edited == Some(group) || odd[1..].iter().any(|j| differs(&insts[&first], Some(&insts[j]))) {
            return Err(Error::Invalid(GROUP_INSTANCE_MSG.into()));
        }
        out.push(first);
    }
    Ok(out)
}

impl Guard {
    /// The end of a step, before its guard looks: the instances it made unlike the rest.
    fn unlike(&mut self, db: &Connection) -> Result<Vec<i64>, Error> {
        self.rewind(db)?;
        let Some(b) = self.base.take() else { return Ok(vec![]) };
        let (changed, sql) = super::check(db, &b, &self.wrote)?;
        odd(db, &b, &changed, self.open, &sql)
    }
}

impl Model {
    /// The end of the outermost step: what it did to one instance as a whole, all get.
    pub(crate) fn even_groups(&mut self, part: &Part) -> Result<(), Error> {
        if !matches!(part.is, Is::Outermost) {
            return Ok(());
        }
        for inst in self.group_guard.unlike(&self.db)? {
            let own = self.group_guard.apart;
            if own {
                self.group_apart(inst)?;
            } else {
                self.define_by(inst)?;
            }
            let sql = "SELECT g.name FROM group_inst i JOIN el_group g ON g.id=i.grp WHERE i.id=?1";
            let group = self.db.query_row(sql, [inst], |r| r.get(0))?;
            self.group_guard.evened.push(Evened { inst, group, own });
        }
        Ok(())
    }

    /// Runs `f`; an instance it changes as a whole leaves its group instead of taking the others along.
    pub fn with_own_groups<T>(&mut self, f: impl FnOnce(&mut Model) -> Result<T, Error>) -> Result<T, Error> {
        // inside a larger step the end of that one looks
        let out = self.step(|m| {
            m.group_guard.apart = true;
            f(m)
        });
        out.map(|x| x.0)
    }

    /// What became of the instances changed as a whole since the last call.
    pub fn take_evened(&mut self) -> Vec<Evened> {
        std::mem::take(&mut self.group_guard.evened)
    }

    /// The instance a part cut off `id` belongs to: that of `id`, which stays whole only with all
    /// its parts.
    pub(crate) fn cut_in(&self, kind: &str, id: i64) -> Result<Option<i64>, Error> {
        if self.group_guard.on() && has_table(&self.db, "group_member")? {
            return self.group_of(kind, id);
        }
        Ok(self.edited_group())
    }

    /// Windows, holes and the like on the members of `inst` that are no members themselves.
    pub fn loose_hosted(&self, inst: i64) -> Result<Vec<(String, i64)>, Error> {
        let own = self.group_members(inst)?;
        let items: Vec<(&str, i64)> = own.iter().map(|m| (m.0.as_str(), m.1)).collect();
        if items.is_empty() {
            return Ok(vec![]);
        }
        let all = crate::clip::snapshot(&self.db, &items, crate::clip::SnapOpts { relations: false })?;
        // bars, mouldings and the like are parts of the member
        let apart = |m: &(String, i64)| !own.contains(m) && !super::parts::is_part(&m.0);
        Ok(crate::clip::members(&all).into_iter().filter(apart).collect())
    }

    /// Elements put on a member of a group after the number `top` of their table, and its instance.
    pub fn put_on_members(&self, top: &HostedTop) -> Result<Vec<(i64, String, i64)>, Error> {
        let mut out = vec![];
        if !has_table(&self.db, "group_member")? {
            return Ok(out);
        }
        for ((table, hosts), top) in HOSTED.iter().zip(top.0) {
            if !has_table(&self.db, table)? {
                continue;
            }
            for (column, kind) in *hosts {
                let on = if column.is_empty() {
                    "h.kind=t.host_kind AND h.ref=t.host".to_string()
                } else {
                    format!("h.kind='{kind}' AND h.ref=t.{column}")
                };
                let sql = format!(
                    "SELECT h.inst,t.id FROM {table} t JOIN group_member h ON {on} \
                     WHERE t.id>?1 AND NOT EXISTS(SELECT 1 FROM group_member o WHERE o.kind='{table}' AND o.ref=t.id) ORDER BY t.id"
                );
                let mut st = self.db.prepare_cached(&sql)?;
                for row in st.query_map([top], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
                    let (inst, id) = row?;
                    out.push((inst, table.to_string(), id));
                }
            }
        }
        Ok(out)
    }

    /// The highest number of each table whose elements stand on others.
    pub fn hosted_top(&self) -> Result<HostedTop, Error> {
        let mut top = [0; HOSTED.len()];
        for ((table, _), n) in HOSTED.iter().zip(&mut top) {
            if has_table(&self.db, table)? {
                *n = self.db.query_row(&format!("SELECT coalesce(max(id),0) FROM {table}"), [], |r| r.get(0))?;
            }
        }
        Ok(HostedTop(top))
    }

    /// The only instance of `group`, which may have another size by now than the definition: a new
    /// instance is to look like it. None while it is edited or an element of it is pinned.
    pub(crate) fn lone_instance(&self, group: i64) -> Result<Option<i64>, Error> {
        if !self.group_guard.on() {
            return Ok(None);
        }
        let insts = self.group_instances(group)?;
        let [only] = insts.as_slice() else { return Ok(None) };
        let sql = "SELECT EXISTS(SELECT 1 FROM group_member m JOIN el_pin p ON p.kind=m.kind AND p.ref=m.ref WHERE m.inst=?1)";
        let pinned: bool = self.db.query_row(sql, [only.id], |r| r.get(0))?;
        Ok((!pinned && self.edited_group() != Some(only.id)).then_some(only.id))
    }

    /// The definition becomes instance `inst` as it stands, without what was put on its members.
    pub(crate) fn define_by(&mut self, inst: i64) -> Result<(), Error> {
        let loose = self.loose_hosted(inst)?;
        let loose: Vec<(&str, i64)> = loose.iter().map(|x| (x.0.as_str(), x.1)).collect();
        self.group_finish_edit(inst, &[], &loose).map(|_| ())
    }

    /// Instance `inst` as it stands becomes the definition and the only instance of a new group.
    fn group_apart(&mut self, inst: i64) -> Result<(), Error> {
        let sql = "SELECT g.name FROM group_inst i JOIN el_group g ON g.id=i.grp WHERE i.id=?1";
        let base: String = self.db.query_row(sql, [inst], |r| r.get(0))?;
        let names: HashSet<String> = self.groups()?.into_iter().map(|g| g.name).collect();
        let name = (2..).map(|n| format!("{base} {n}")).find(|n| !names.contains(n)).unwrap_or(base);
        let own = self.group_members(inst)?;
        let loose = self.loose_hosted(inst)?;
        let items: Vec<(&str, i64)> = own.iter().map(|m| (m.0.as_str(), m.1)).collect();
        let mut def = {
            let out: Vec<(&str, i64)> = loose.iter().map(|m| (m.0.as_str(), m.1)).collect();
            crate::clip::snapshot_except(&self.db, &items, crate::clip::SnapOpts { relations: false }, &out)?
        };
        def.except = loose;
        let (at, level) = (def.center(), def.base_level);
        def.project = crate::clip::THIS_MODEL.to_string();
        let text = def.to_text();
        let tables = crate::clip::write_tables(&self.db)?;
        self.batch_in("group_add", &tables, |db, s| {
            db.execute("INSERT INTO el_group(name,def) VALUES (?1,?2)", params![name, text])?;
            let group = db.last_insert_rowid();
            s.save(db, "group_inst", "id", inst)?;
            db.execute(
                "UPDATE group_inst SET grp=?2,x=?3,y=?4,rot=0,mirror=0,level=COALESCE(?5,level) WHERE id=?1",
                params![inst, group, at.0, at.1, level],
            )?;
            save_members(db, s, inst)?;
            for (kind, id) in &own {
                let sql = "INSERT INTO group_member(inst,kind,ref,key) VALUES (?1,?2,?3,?3)";
                db.execute(sql, params![inst, kind, id])?;
            }
            Ok(())
        })
    }
}

/// See [`Model::hosted_top`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostedTop([i64; HOSTED.len()]);

/// (table, (column of the host, its kind)); an empty column: the host is named by kind and number.
type Hosts = &'static [(&'static str, &'static str)];
const HOSTED: [(&str, Hosts); 4] = [
    ("opening", &[("wall", "wall")]),
    ("comp", &[("host_wall", "wall"), ("host_slab", "slab"), ("host_ceiling", "ceiling"), ("host_roof", "roof")]),
    ("host_opening", &[("", "")]),
    ("roof_taper", &[("slab", "slab")]),
];
