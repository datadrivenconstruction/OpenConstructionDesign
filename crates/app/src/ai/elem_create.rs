// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` for the element kinds that have no plan item of their own: one step places
//! the element with the model's own call, and every other field goes through `elem::api::set`,
//! the same list `elem_set` writes. Lengths are metres, z from the level.

use super::create_more::type_alias;
use super::modify_cmds::add_op;
use super::modify_plan::ToolAct;
use super::plan::{resolve_ref, CompileCx, ElRef, PlanError, PlanOp};
use super::session::{Core, Done};
use super::tools_write::{f, level_of, p2, p3, pos, ring, rings, text_field};
use ddc_ai::CallCx;
use ddc_geom::math::{v2, V2};
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_model::{
    AnalyticalAdj, AnnoShape, AnnoView, BeamLayout, BeamSystemSpec, BraceSpec, DimKind, DimRef, DimSpec, Error,
    FootingSpec, FootingStep, Just, Model, OpeningHost, RaftSpec, RailingHost, RailingSpec, RampSpec, RebarFaces,
    RebarHook, RebarLayout, RebarPath, RebarPos, RebarSetSpec, RebarShape, RegionFill, SepSpec,
    StripFootingSpec, TagHost, TextNote, TrussChord, TrussSpec, TrussWeb, TypeScope,
};
use serde_json::{json, Map, Value as J};

/// (table, the fields that place it). Any other field is a parameter `elem_describe` lists.
const KINDS: &[(&str, &[&str])] = &[
    ("railing", &["path", "stair", "side", "ramp", "floor", "hole", "from", "to"]),
    ("ramp", &["path", "top_level"]),
    ("iso_footing", &["at", "column", "size", "top_offset"]),
    ("strip_footing", &["a", "b", "wall", "width", "depth", "top_offset"]),
    ("raft", &["ring", "thickness", "edge_width", "edge_depth", "top_offset"]),
    ("brace", &["a", "b", "type"]),
    ("truss", &["a", "b", "type", "web_type", "height", "panels", "web", "chord"]),
    ("beam_system", &["ring", "holes", "type", "z", "spacing", "layout", "count"]),
    ("ref_plane", &["name", "a", "b"]),
    ("room_sep", &["a", "b"]),
    ("zone", &["name", "rooms"]),
    (
        "rebar_set",
        &[
            "host", "host_kind", "layout", "type", "mark", "pos", "count", "shape", "hooks", "leg",
            "spacing", "hook", "faces", "angle", "minor_type", "minor_spacing", "a", "b",
        ],
    ),
    ("analytical_adj", &["member", "member_kind", "start", "end", "release_start", "release_end"]),
    (
        "anno",
        &[
            "kind", "at", "text", "points", "closed", "ring", "holes", "fill", "boundary", "gray", "deg", "step_mm", "cross", "mark",
            "def", "to", "elbow", "rotation", "flip", "head",
        ],
    ),
    ("analytical_adj", &["member", "member_kind", "start", "end", "release_start", "release_end"]),
    ("dim", &["kind", "refs", "dir", "side", "offset", "of", "of_kind", "leader"]),
    ("host_opening", &["floor", "roof", "ceiling", "ring", "dormer"]),
];

/// Fields holding an element reference.
const REFS: [&str; 7] = ["stair", "column", "wall", "floor", "roof", "ceiling", "ramp"];
const STEEL: &str = "IPE 200";
const CONCRETE: &str = "Concrete";

/// The words `create_elements` takes here.
pub fn kinds() -> impl Iterator<Item = &'static str> {
    KINDS.iter().map(|k| k.0)
}

/// The table of a word `create_elements` takes here.
pub fn kind(word: &str) -> Option<&'static str> {
    KINDS.iter().map(|k| k.0).find(|t| *t == word.trim())
}

/// What `describe_category` answers for such a word.
pub fn fields(word: &str) -> Option<J> {
    let create: &[&str] = match kind(word)? {
        "railing" => &["path [[x,y,z],...], or stair ref and side left|right, or ramp ref and side (follows its runs and landings), or floor ref along its edge on its top, 0.05 m in: the outer edge or hole N (0 first), the whole loop, or from [x,y] to [x,y] with the slab on the left (counter-clockwise round the outer edge, clockwise round a hole)"],
        "ramp" => &["path [[x,y],...] from bottom to top: a longer path than the slope needs is climbed more gently to its last point, a shorter one is extended", "top_level (default the next level up)"],
        "iso_footing" => &["at [x,y]", "column ref (at is then the offset from it; without at and top_offset the top is at the column base, as the footing tool)", "size [width, length, height] (1.2, 1.2, 0.5)", "top_offset (0)"],
        "strip_footing" => &["a [x,y]", "b [x,y]", "or wall ref alone (along its mid-thickness, top at its base, as the strip tool)", "width (0.6)", "depth (0.4)", "top_offset (0)"],
        "raft" => &["ring [[x,y],...]", "thickness (0.4)", "edge_width, edge_depth: edge beam (0, 0)", "top_offset (0)"],
        "brace" => &["a [x,y,z]", "b [x,y,z]", "type member type name", "pattern single|x|chevron|v: a and b are opposite corners of the braced panel; x both diagonals, chevron from the foot corners to the middle of the head, v from the head corners to the middle of the foot", "ends within 0.3 m of a column, member or wall top land on it"],
        "truss" => &["a [x,y,z]", "b [x,y,z]", "type chord member type name", "web_type", "height (1.5)", "panels (6)", "web pratt|howe|warren", "chord flat|pitched"],
        "beam_system" => &["ring [[x,y],...]", "holes", "type member type name (as the tool)", "z (wall height)", "spacing (1.2)", "layout max_equal|fixed_start|fixed_center|fixed_count (max_equal)", "count (fixed_count)"],
        "zone" => &["name (empty: numbered as the zone tool does)", "rooms [room refs]"],
        "ref_plane" => &["name (empty: numbered as the tool does)", "a [x,y]", "b [x,y]"],
        "rebar_set" => &[
            "host ref: column, beam, wall, floor, iso_footing or raft",
            "layout long|stirrup (column, beam), area (the others) or free",
            "type rebar type name or diameter in mm as text", "mark",
            "long: pos bottom|top|sides|corners|perimeter (bottom), count (4), shape 00|11|21 (00), hooks [deg,deg] of 0|90|135|180, leg (0)",
            "stirrup: spacing (0.2) or count, hook deg (135)",
            "area: faces both|top|bottom (both), angle degrees (0), spacing (0.2), minor_type, minor_spacing",
            "free: a [x,y,z], b [x,y,z] in the axes of the host, hooks",
        ],
        "analytical_adj" => &[
            "member ref: column, beam, brace, wall or floor; its axis gets the adjustment",
            "start [x,y,z], end [x,y,z]: offsets of the axis ends, m (within 10)",
            "release_start, release_end: default, fixed or pinned",
        ],
        "anno" => &[
            "kind text|leader|line|region|cloud|detail|spot_elev|spot_coord (text), drawn in the plan of the level",
            "text: at [x,y], text", "leader: text at [x,y], to [x,y] the tip, elbow [x,y] optional", "line: points [[x,y],...], closed",
            "region: ring, holes, fill solid|mask|hatch (hatch), gray 0-255 (180), deg (45), step_mm (2), cross (false), boundary (true)",
            "cloud: ring, mark",
            "detail: def (detail component name or id, default the first), at [x,y]; a fixed one: rotation degrees (0); a stretched or repeated one: to [x,y], its end; flip",
            "spot_elev, spot_coord: at [x,y] the point, head [x,y] where the label sits",
        ],
        "analytical_adj" => &[
            "member ref: column, beam, brace, wall or floor",
            "start [dx,dy,dz], end [dx,dy,dz]: offsets of the axis ends (0)",
            "release_start, release_end: default|fixed|pinned (default)",
            "a member has one adjustment: a new one replaces it",
        ],
        "dim" => &[
            "kind linear|angular|radial|arc|spot|tag (linear)",
            "refs: [x,y], or {wall, end 0|1, face 0|1 (no face: the axis)}, {opening, edge 0|1, face}, {grid, wall}, {wall} (its axis), {wall, face} (an arc wall), {wall, top true|false}",
            "linear: refs [from, to]; angular: two wall axes; radial: one arc wall; arc: two ends on one arc wall; spot: {wall, top} and a point",
            "dir [x,y] measuring direction, default along the points", "side 1 left or -1 right (1)", "offset (0.5; angular 1, radial 0)",
            "tag: of a door, window, room, wall or comp ref, leader true|false (false); placed in the first free spot as the tag tool",
        ],
        "host_opening" => &["floor, roof or ceiling ref: the one host it cuts", "ring [[x,y],...] inside the host outline", "dormer true on a roof: the opening is a dormer, as the dormer tool makes it (false); its ring goes to the outer faces of the dormer walls"],
        _ => &["a [x,y]", "b [x,y]"],
    };
    if kind(word) == Some("host_opening") {
        return Some(json!({
            "create": create,
            "edit": ["delete; its outline by the sketch tools"],
            "units": "numbers in metres",
        }));
    }
    if kind(word) == Some("dim") {
        return Some(json!({
            "create": create,
            "level": "level id or name, default the current level",
            "units": "numbers in metres",
        }));
    }
    let mut edit = vec!["elem_set: any parameter elem_describe lists", "move, copy, rotate, mirror, delete"];
    if kind(word) == Some("railing") {
        edit.insert(1, "railing fields: height, post_spacing, baluster_spacing, post, baluster, rail_w, rail_h, material");
    }
    Some(json!({
        "create": create,
        "level": "level id or name, default the current level",
        "edit": edit,
        "note": "any other field is a parameter of the element, set after it is placed",
        "units": "numbers in metres, z above the level",
    }))
}

/// One plan item that creates the items of the call.
pub fn create(c: &mut Core, a: &J, table: &'static str, cx: &CallCx<'_>) -> Result<Done, String> {
    let list = a["items"].as_array().ok_or("items must be a list")?;
    if list.is_empty() {
        return Err(super::create_more::EMPTY_ITEMS.to_string());
    }
    // an item without its own level takes the call's, as every other category does
    let call_level = level_of(c, a, "level", c.view.level)?;
    let mut items = vec![];
    for raw in list {
        let J::Object(mut o) = type_alias(raw) else { return Err("an item must be an object".into()) };
        let j = J::Object(o.clone());
        o.insert("level".into(), json!(level_of(c, &j, "level", call_level)?));
        if !j["top_level"].is_null() {
            o.insert("top_level".into(), json!(level_of(c, &j, "top_level", call_level)?));
        }
        // as the tool, a beam system hangs at the wall height
        if table == "beam_system" && o.get("z").is_none_or(J::is_null) {
            o.insert("z".into(), json!(c.ed.height));
        }
        match (table, o.remove("pattern")) {
            ("brace", Some(J::String(p))) => items.extend(panel(c, &o, &p)?),
            ("brace", Some(J::Null) | None) => items.push(o),
            ("brace", Some(_)) => return Err("pattern is one word: single, x, chevron or v".into()),
            (_, Some(p)) => {
                o.insert("pattern".into(), p);
                items.push(o);
            }
            (_, None) => items.push(o),
        }
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ElemCreate { table, items }))
}

/// The braces of one panel whose opposite corners are the item's `a` and `b`.
fn panel(c: &Core, o: &Map<String, J>, pattern: &str) -> Result<Vec<Map<String, J>>, String> {
    let j = J::Object(o.clone());
    let (a, b) = (p3(&j["a"], "a")?, p3(&j["b"], "b")?);
    let level = j["level"].as_i64().unwrap_or(c.view.level);
    let pairs = super::member_fit::panel(&c.ed.model, level, a, b, pattern)?;
    Ok(pairs
        .into_iter()
        .map(|(a, b)| {
            let mut one = o.clone();
            one.insert("a".into(), json!([a.0, a.1, a.2]));
            one.insert("b".into(), json!([b.0, b.1, b.2]));
            one
        })
        .collect())
}

/// The items with every element reference replaced by the row id it names.
pub fn resolved(cx: &CompileCx<'_>, items: &[Map<String, J>]) -> Result<Vec<Map<String, J>>, PlanError> {
    let id = |v: &J, what: &str| -> Result<J, PlanError> {
        let s = v.as_str().ok_or_else(|| PlanError(format!("{what} must be a reference")))?;
        let k = resolve_ref(cx, &ElRef::parse(s)?)?;
        let want = match what {
            "column" => "col",
            "floor" => "slab",
            w => w,
        };
        if k.table() != want {
            return Err(PlanError(format!("{s} is not a {what}")));
        }
        Ok(json!(k.id))
    };
    let mut out = items.to_vec();
    for o in &mut out {
        for k in REFS {
            if let Some(v) = o.get(k).filter(|v| !v.is_null()).cloned() {
                o.insert(k.into(), id(&v, k)?);
            }
        }
        // a member type made earlier in this plan (member_type:n4) is its row once applied
        for k in ["type", "web_type"] {
            if let Some(J::String(s)) = o.get(k).cloned() {
                if let Some(n) = s.trim().strip_prefix("member_type:n").and_then(|n| n.parse::<u32>().ok()) {
                    let id = cx.slots.get(&n).copied().ok_or_else(|| PlanError(format!("no new member type n{n} in this plan")))?;
                    o.insert(k.into(), json!(format!("member_type:{id}")));
                }
            }
        }
        if let Some(J::Array(v)) = o.get("rooms").cloned() {
            let ids = v.iter().map(|r| id(r, "room")).collect::<Result<Vec<_>, _>>()?;
            o.insert("rooms".into(), J::Array(ids));
        }
        if let Some(J::String(s)) = o.get("host").cloned() {
            let k = resolve_ref(cx, &ElRef::parse(&s)?)?;
            let Some(word) = ddc_model::REBAR_HOSTS.iter().find(|h| h.1 == k.table()).map(|h| h.0) else {
                return Err(PlanError(format!("{s} cannot hold rebar: name a column, beam, wall, floor, iso_footing or raft")));
            };
            o.insert("host_kind".into(), json!(word));
            o.insert("host".into(), json!(k.id));
        }
        if let Some(J::String(s)) = o.get("of").cloned() {
            let k = resolve_ref(cx, &ElRef::parse(&s)?)?;
            if !["wall", "opening", "room", "comp"].contains(&k.table()) {
                return Err(PlanError(format!("{s} cannot be tagged: name a door, window, room, wall or comp")));
            }
            o.insert("of_kind".into(), json!(k.table()));
            o.insert("of".into(), json!(k.id));
        }
        if let Some(J::String(s)) = o.get("member").cloned() {
            let k = resolve_ref(cx, &ElRef::parse(&s)?)?;
            let Some(word) = ddc_model::ADJ_KINDS.iter().find(|a| a.1 == k.table()).map(|a| a.0) else {
                return Err(PlanError(format!("{s} has no analytical axis: name a column, beam, brace, wall or floor")));
            };
            o.insert("member_kind".into(), json!(word));
            o.insert("member".into(), json!(k.id));
        }
        if let Some(J::Array(refs)) = o.get_mut("refs") {
            for r in refs.iter_mut().filter_map(J::as_object_mut) {
                for k in ["wall", "opening", "grid"] {
                    if let Some(v) = r.get(k).filter(|v| !v.is_null()).cloned() {
                        r.insert(k.into(), id(&v, k)?);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Creates the items; their rows.
pub fn run(m: &mut Model, table: &'static str, items: &[Map<String, J>]) -> Result<Vec<(&'static str, i64)>, Error> {
    let own = KINDS.iter().find(|k| k.0 == table).map_or(&[][..], |k| k.1);
    let mut made = vec![];
    for o in items {
        let id = place(m, table, &J::Object(o.clone()))?;
        for (k, v) in o {
            if k == "level" || k == "member_type" || v.is_null() || own.contains(&k.as_str()) {
                continue;
            }
            let text = v.as_str().map_or_else(|| v.to_string(), str::to_string);
            if table == "dim" {
                return Err(Error::Invalid(format!("{k}: a dimension has no such field")));
            }
            crate::elem::api::set(m, table, id, k, &text, &TypeScope::Auto)
                .map_err(|e| Error::Invalid(format!("{k}: {e}")))?;
        }
        made.push((table, id));
    }
    Ok(made)
}

fn level_z(m: &Model, level: i64) -> Result<f64, Error> {
    let ls = m.level_list()?;
    ls.iter().find(|l| l.0 == level).map(|l| l.2).ok_or_else(|| Error::Invalid(format!("no level {level}")))
}

/// A railing along a slab edge, on its top and 0.05 m in: the outer edge, or `hole` N. With
/// `from` and `to` ([x, y] at the edge) it runs between them with the slab on its left (counter-
/// clockwise round the outer edge, clockwise round a hole), else the whole loop.
fn slab_edge(m: &Model, slab: i64, o: &J) -> Result<(i64, RailingHost), Error> {
    let bad = |s: String| Error::Invalid(s);
    let (level, top): (i64, f64) =
        m.sql().query_row("SELECT level, offset FROM slab WHERE id=?1", [slab], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let rings = m.slab_rings(slab)?;
    let k = match &o["hole"] {
        J::Null => 0,
        v => 1 + v.as_u64().ok_or_else(|| bad("hole is a number, 0 for the first".into()))? as usize,
    };
    let mut r = rings.get(k).cloned().ok_or_else(|| bad(format!("floor {slab} has {} holes", rings.len().saturating_sub(1))))?;
    if r.len() > 2 && (r[0].0 - r[r.len() - 1].0).hypot(r[0].1 - r[r.len() - 1].1) < 1e-9 {
        r.pop();
    }
    let n = r.len();
    if n < 3 {
        return Err(bad(format!("floor {slab}: that edge has {n} points")));
    }
    // the slab on the left: the outer edge counter-clockwise, a hole clockwise
    let area: f64 = (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum();
    if (area > 0.0) != (k == 0) {
        r.reverse();
    }
    let left = |a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy).max(1e-12);
        (-dy / l, dx / l)
    };
    let d = 0.05;
    let inset: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let (p, a, b) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
            let (n1, n2) = (left(p, a), left(a, b));
            let k = 1.0 + n1.0 * n2.0 + n1.1 * n2.1;
            let s = if k > 0.1 { d / k } else { d };
            (a.0 + (n1.0 + n2.0) * s, a.1 + (n1.1 + n2.1) * s)
        })
        .collect();
    // where a point falls on the inset loop: (edge, the point on it)
    let on = |key: &str| -> Result<Option<(usize, (f64, f64))>, Error> {
        if o[key].is_null() {
            return Ok(None);
        }
        let q = p2(&o[key], key).map_err(Error::Invalid)?;
        let near = (0..n)
            .map(|i| {
                let (a, b) = (inset[i], inset[(i + 1) % n]);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let t = (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0.0, 1.0);
                let f = (a.0 + dx * t, a.1 + dy * t);
                ((f.0 - q.0).hypot(f.1 - q.1), i, f)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|x| (x.1, x.2));
        Ok(near)
    };
    let pts: Vec<(f64, f64)> = match (on("from")?, on("to")?) {
        (None, None) => inset.iter().chain(inset.first()).copied().collect(),
        (Some((i, a)), Some((j, b))) => {
            let ahead = |e: usize, p: (f64, f64)| (p.0 - inset[e].0).hypot(p.1 - inset[e].1);
            let mut v = vec![a];
            // the same edge with `to` ahead of `from` is that piece alone; else round the loop
            if !(i == j && ahead(j, b) > ahead(i, a)) {
                let mut e = (i + 1) % n;
                loop {
                    v.push(inset[e]);
                    if e == j {
                        break;
                    }
                    e = (e + 1) % n;
                }
            }
            v.push(b);
            v.dedup_by(|x, y| (x.0 - y.0).hypot(x.1 - y.1) < 1e-6);
            v
        }
        _ => return Err(bad("give both from and to, or neither".into())),
    };
    if pts.len() < 2 {
        return Err(bad("from and to are the same point".into()));
    }
    // on a sloped slab the offset is the top at the slope's base point
    let slope = m.slab_slope(slab)?;
    let z = |p: (f64, f64)| top + slope.as_ref().map_or(0.0, |s| s.rise(v2(p.0, p.1)));
    Ok((level, RailingHost::Path(pts.into_iter().map(|p| (p.0, p.1, z(p))).collect())))
}

/// A closed outline as the line curves the sketch tool draws; a repeated first point is dropped.
pub(crate) fn outline_sketch(r: &[(f64, f64)]) -> Sketch {
    let mut p: Vec<V2> = r.iter().map(|q| v2(q.0, q.1)).collect();
    if p.len() > 1 && (p[0] - p[p.len() - 1]).len() < 1e-9 {
        p.pop();
    }
    let n = p.len();
    Sketch { curves: (0..n).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % n] }).collect() }
}

/// A member type by name, `member_type:ID`, or the default one; a catalogue section is added.
fn member(m: &mut Model, o: &J, key: &str, default: &str) -> Result<i64, Error> {
    let name = o[key].as_str().map(str::trim).unwrap_or(default);
    if let Some(id) = name.strip_prefix("member_type:").and_then(|n| n.parse::<i64>().ok()) {
        return Ok(id);
    }
    Ok(crate::tools::column::ensure_member(m, name)?.0)
}

/// A rebar type by name, or by its diameter in mm.
fn rebar_type(m: &Model, o: &J, key: &str) -> Result<Option<i64>, Error> {
    let Some(name) = o[key].as_str().map(str::trim) else { return Ok(None) };
    let all = m.rebar_types()?;
    let bare = |s: &str| s.trim_start_matches('\u{d8}').to_lowercase();
    let d = ddc_model::parse_invariant(&bare(name)).map(|mm| mm / 1000.0);
    let is = |t: &ddc_model::RebarType| bare(&t.name) == bare(name) || d.is_some_and(|d| (t.d - d).abs() < 1e-9);
    match all.iter().find(|t| is(t)) {
        Some(t) => Ok(Some(t.id)),
        None => {
            let names: Vec<&str> = all.iter().map(|t| t.name.as_str()).take(30).collect();
            Err(Error::Invalid(format!("no rebar type {name}; the model has {}", names.join(", "))))
        }
    }
}

/// A word of a fixed list, `d` when absent.
fn word<'a>(o: &'a J, k: &str, d: &'a str) -> Result<&'a str, Error> {
    match &o[k] {
        J::Null => Ok(d),
        v => v.as_str().map(str::trim).ok_or_else(|| Error::Invalid(format!("{k} must be text"))),
    }
}

fn unknown(k: &str, w: &str, ok: &str) -> Error {
    Error::Invalid(format!("{k} {w}: use one of {ok}"))
}

fn whole(o: &J, k: &str, d: u64) -> Result<u64, Error> {
    match &o[k] {
        J::Null => Ok(d),
        v => v.as_u64().ok_or_else(|| Error::Invalid(format!("{k} must be a whole number"))),
    }
}

fn hook(v: &J, d: i64) -> Result<RebarHook, Error> {
    let deg = if v.is_null() { Some(d) } else { v.as_i64() };
    deg.and_then(RebarHook::from_deg)
        .ok_or_else(|| Error::Invalid("a hook is 0, 90, 135 or 180 degrees".into()))
}

fn rebar_set(m: &Model, o: &J) -> Result<RebarSetSpec, Error> {
    let bad = |s: &str| Error::Invalid(s.into());
    let num = |k: &str, d: f64| pos(o, k, d).map_err(Error::Invalid);
    let (Some(host_kind), Some(host)) = (o["host_kind"].as_str(), o["host"].as_i64()) else {
        return Err(bad("a rebar set needs host"));
    };
    let rtype = rebar_type(m, o, "type")?.ok_or_else(|| bad("a rebar set needs type, a rebar type name"))?;
    let linear = matches!(host_kind, "column" | "beam");
    let hooks = (hook(&o["hooks"][0], 0)?, hook(&o["hooks"][1], 0)?);
    let layout = match word(o, "layout", if linear { "long" } else { "area" })? {
        "long" => {
            let (p, s) = (word(o, "pos", "bottom")?, word(o, "shape", "00")?);
            RebarLayout::Long {
                pos: RebarPos::parse(p).ok_or_else(|| unknown("pos", p, "bottom, top, sides, corners, perimeter"))?,
                count: whole(o, "count", 4)? as usize,
                shape: RebarShape::parse(s).ok_or_else(|| unknown("shape", s, "00, 11, 21"))?,
                hooks,
                leg: f(o, "leg", 0.0).map_err(Error::Invalid)?,
            }
        }
        "stirrup" => RebarLayout::Stirrup {
            rule: if o["count"].is_null() {
                RebarPath::MaxSpacing(num("spacing", 0.2)?)
            } else {
                RebarPath::Fixed(whole(o, "count", 0)? as usize)
            },
            hook: hook(&o["hook"], 135)?,
        },
        "area" => {
            let w = word(o, "faces", "both")?;
            let spacing = num("spacing", 0.2)?;
            RebarLayout::Area {
                faces: RebarFaces::parse(w).ok_or_else(|| unknown("faces", w, "both, top, bottom"))?,
                angle: f(o, "angle", 0.0).map_err(Error::Invalid)?.to_radians(),
                spacing,
                minor_type: rebar_type(m, o, "minor_type")?.unwrap_or(rtype),
                minor_spacing: num("minor_spacing", spacing)?,
            }
        }
        "free" => RebarLayout::Free {
            a: p3(&o["a"], "a").map_err(Error::Invalid)?,
            b: p3(&o["b"], "b").map_err(Error::Invalid)?,
            hooks,
        },
        w => return Err(unknown("layout", w, "long, stirrup, area, free")),
    };
    let mark = Some(text_field(o, "mark").map_err(Error::Invalid)?).filter(|t| !t.is_empty());
    Ok(RebarSetSpec { host_kind: host_kind.to_string(), host, rtype, layout, mark })
}

/// Sheet width a long note wraps at, mm: about 65 letters of the 2.5 mm text.
const NOTE_WRAP_MM: f64 = 100.0;

/// A note keeps its whole text; one longer than a label wraps onto new lines.
fn note(at: (f64, f64), text: &str) -> TextNote {
    let text: Vec<String> = text.lines().map(super::fmt::visible).collect();
    let text = text.join("
");
    let mut n = TextNote::new(at, &text);
    if text.chars().count() > super::fmt::TEXT_MAX {
        n.wrap_mm = Some(NOTE_WRAP_MM);
    }
    n
}

fn anno(m: &Model, o: &J) -> Result<AnnoShape, Error> {
    let outline = |k: &str| ring(&o[k], k).map_err(Error::Invalid);
    Ok(match word(o, "kind", "text")? {
        "text" => AnnoShape::Text(note(p2(&o["at"], "at").map_err(Error::Invalid)?, o["text"].as_str().unwrap_or_default())),
        "leader" => {
            let mut n = note(p2(&o["at"], "at").map_err(Error::Invalid)?, o["text"].as_str().unwrap_or_default());
            let elbow = if o["elbow"].is_null() { None } else { Some(p2(&o["elbow"], "elbow").map_err(Error::Invalid)?) };
            n.leaders.push(ddc_model::Leader { to: p2(&o["to"], "to").map_err(Error::Invalid)?, elbow });
            AnnoShape::Text(n)
        }
        "line" => AnnoShape::Line { pts: outline("points")?, closed: o["closed"].as_bool().unwrap_or(false) },
        "region" => {
            let mut all = vec![outline("ring")?];
            all.extend(rings(&o["holes"]).map_err(Error::Invalid)?);
            let fill = match word(o, "fill", "hatch")? {
                "solid" => RegionFill::Solid {
                    gray: u8::try_from(whole(o, "gray", 180)?)
                        .map_err(|_| Error::Invalid("gray is 0 to 255".into()))?,
                },
                "mask" => RegionFill::Mask,
                "hatch" => RegionFill::Hatch {
                    deg: f(o, "deg", 45.0).map_err(Error::Invalid)?,
                    step_mm: pos(o, "step_mm", 2.0).map_err(Error::Invalid)?,
                    cross: o["cross"].as_bool().unwrap_or(false),
                },
                w => return Err(unknown("fill", w, "solid, mask, hatch")),
            };
            AnnoShape::Region { rings: all, fill, boundary: o["boundary"].as_bool().unwrap_or(true) }
        }
        "cloud" => AnnoShape::Cloud { ring: outline("ring")?, mark: text_field(o, "mark").map_err(Error::Invalid)? },
        k @ ("spot_elev" | "spot_coord") => {
            let at = p2(&o["at"], "at").map_err(Error::Invalid)?;
            let head = if o["head"].is_null() { at } else { p2(&o["head"], "head").map_err(Error::Invalid)? };
            crate::annot_text::spot_shape(k == "spot_elev", at, head)
        }
        "detail" => detail(m, o)?,
        w => return Err(unknown("kind", w, "text, leader, line, region, cloud, detail, spot_elev, spot_coord")),
    })
}

/// A detail component as the detail tool places it: one point for a fixed one, two for the others.
fn detail(m: &Model, o: &J) -> Result<AnnoShape, Error> {
    let defs = m.detail_defs()?;
    let want = match &o["def"] {
        J::Null => None,
        J::String(s) => {
            let t = s.trim();
            let id = t.strip_prefix("detail:").unwrap_or(t).parse::<i64>().ok();
            let d = defs.iter().find(|d| Some(d.id) == id || ddc_ai::names::same(&d.name, t));
            let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).take(30).collect();
            Some(d.ok_or_else(|| Error::Invalid(format!("no detail component {t}: use one of {}", names.join(", "))))?.id)
        }
        v => Some(v.as_i64().ok_or_else(|| Error::Invalid("def must be a detail component name or id".into()))?),
    };
    let def = crate::annot_text::chosen_def(&defs, want)
        .filter(|d| want.is_none_or(|w| d.id == w))
        .ok_or_else(|| Error::Invalid("no such detail component".into()))?;
    let at = p2(&o["at"], "at").map_err(Error::Invalid)?;
    let to = if o["to"].is_null() { None } else { Some(p2(&o["to"], "to").map_err(Error::Invalid)?) };
    let rot = f(o, "rotation", 0.0).map_err(Error::Invalid)?;
    let flip = o["flip"].as_bool().unwrap_or(false);
    crate::annot_text::detail_shape(def, at, to, rot, flip).ok_or_else(|| {
        Error::Invalid(format!("{} is stretched or repeated: give to [x,y], its end, away from at", def.name))
    })
}

fn dim_ref(r: &J) -> Result<DimRef, Error> {
    if r.is_array() {
        return Ok(DimRef::Point(p2(r, "refs").map_err(Error::Invalid)?));
    }
    let bit = |k: &str| match whole(r, k, 0)? {
        n @ 0..=1 => Ok(n as u8),
        _ => Err(Error::Invalid(format!("{k} is 0 or 1"))),
    };
    if let Some(opening) = r["opening"].as_i64() {
        return Ok(DimRef::OpeningEdge { opening, edge: bit("edge")?, face: bit("face")? });
    }
    let wall = r["wall"].as_i64().ok_or_else(|| {
        Error::Invalid("refs: each is [x,y] or an object with wall, opening, or grid and wall".into())
    })?;
    if let Some(grid) = r["grid"].as_i64() {
        return Ok(DimRef::GridAt { grid, wall });
    }
    if let Some(top) = r["top"].as_bool() {
        return Ok(DimRef::WallLevel { wall, top });
    }
    Ok(match (r["end"].is_null(), r["face"].is_null()) {
        (false, false) => DimRef::WallEnd { wall, face: bit("face")?, end: bit("end")? },
        (false, true) => DimRef::AxisEnd { wall, end: bit("end")? },
        (true, false) => DimRef::ArcFace { wall, face: bit("face")? },
        (true, true) => DimRef::AxisLine { wall },
    })
}

fn dim(o: &J, level: i64) -> Result<DimSpec, Error> {
    let refs = o["refs"].as_array().ok_or_else(|| Error::Invalid("a dimension needs refs".into()))?;
    let kind = match word(o, "kind", "linear")? {
        "linear" => DimKind::Linear,
        "angular" => DimKind::Angular,
        "radial" => DimKind::Radial,
        "arc" => DimKind::ArcLength,
        "spot" => DimKind::Spot,
        w => return Err(unknown("kind", w, "linear, angular, radial, arc, spot")),
    };
    // the offsets the dimension tools place with
    let offset = match kind {
        DimKind::Angular => 1.0,
        DimKind::Radial => 0.0,
        _ => 0.5,
    };
    Ok(DimSpec {
        level,
        kind,
        refs: refs.iter().map(dim_ref).collect::<Result<_, _>>()?,
        dir: if o["dir"].is_null() { (0.0, 0.0) } else { p2(&o["dir"], "dir").map_err(Error::Invalid)? },
        side: if f(o, "side", 1.0).map_err(Error::Invalid)? < 0.0 { -1.0 } else { 1.0 },
        offset: f(o, "offset", offset).map_err(Error::Invalid)?,
        tier: -1,
        auto: false,
    })
}

/// The adjustment of a member axis, written as the axis panel commits it; its row.
fn axis(m: &mut Model, o: &J) -> Result<i64, Error> {
    use crate::elem::fields::{an_point, an_release_read};
    let (Some(kind), Some(host)) = (o["member_kind"].as_str(), o["member"].as_i64()) else {
        return Err(Error::Invalid("an axis adjustment needs member, a column, beam, brace, wall or floor".into()));
    };
    let mut adj = AnalyticalAdj::default();
    for (k, at) in [("start", &mut adj.start), ("end", &mut adj.end)] {
        if !o[k].is_null() {
            *at = an_point(&o[k].to_string()).map_err(|e| Error::Invalid(format!("{k}: {e}")))?;
        }
    }
    for (k, at) in [("release_start", &mut adj.release_start), ("release_end", &mut adj.release_end)] {
        if let Some(t) = o[k].as_str() {
            *at = an_release_read(t).map_err(|e| Error::Invalid(format!("{k}: {e}")))?;
        }
    }
    if adj == AnalyticalAdj::default() {
        return Err(Error::Invalid("this adjustment changes nothing: give start, end, release_start or release_end".into()));
    }
    m.set_analytical_adj(kind, &[host], adj)?;
    crate::elem::rebar::adjustment_row(m, kind, host)
        .ok_or_else(|| Error::Invalid("no axis adjustment was made".into()))
}

fn place(m: &mut Model, table: &str, o: &J) -> Result<i64, Error> {
    let bad = Error::Invalid;
    let level = o["level"].as_i64().ok_or_else(|| bad("no level".into()))?;
    let at2 = |k: &str| p2(&o[k], k).map_err(Error::Invalid);
    let at3 = |k: &str| p3(&o[k], k).map_err(Error::Invalid);
    let num = |k: &str, d: f64| f(o, k, d).map_err(Error::Invalid);
    let size = |k: &str, d: f64| pos(o, k, d).map_err(Error::Invalid);
    let outline = |k: &str| ring(&o[k], k).map_err(Error::Invalid);
    let material = CONCRETE.to_string();
    match table {
        "railing" => {
            let side = || match o["side"].as_str().unwrap_or("left") {
                "left" => Ok(0u8),
                "right" => Ok(1u8),
                _ => Err(bad("side is left or right".into())),
            };
            let (level, host) = if let Some(stair) = o["stair"].as_i64() {
                (level, RailingHost::Stair { stair, side: side()? })
            } else if let Some(ramp) = o["ramp"].as_i64() {
                let lv = m.ramp(ramp)?.level;
                let z = level_z(m, lv)?;
                let paths = m.ramp_layout(ramp)?.edge_paths();
                (lv, RailingHost::Path(paths[side()? as usize].iter().map(|p| (p.x, p.y, p.z - z)).collect()))
            } else if let Some(slab) = o["floor"].as_i64() {
                slab_edge(m, slab, o)?
            } else {
                let list = o["path"].as_array().ok_or_else(|| bad("a railing needs path, stair, ramp or floor".into()))?;
                let pts = list.iter().map(|p| p3(p, "path")).collect::<Result<Vec<_>, _>>().map_err(bad)?;
                (level, RailingHost::Path(pts))
            };
            let s = m.country_railing(level, host);
            m.add_railing(&s)
        }
        "ramp" => {
            // a ramp without top_level climbs to the next level up
            let top = match o["top_level"].as_i64() {
                Some(t) => t,
                None => {
                    let ls = m.level_list()?;
                    let z0 = ls.iter().find(|l| l.0 == level).map(|l| l.2).ok_or_else(|| bad(format!("no level {level}")))?;
                    let up = ls.iter().filter(|l| l.2 > z0 + 0.01).min_by(|x, y| x.2.total_cmp(&y.2));
                    up.map(|l| l.0).ok_or_else(|| bad("a ramp needs top_level: no level stands above its own".into()))?
                }
            };
            let mut s = RampSpec::new(level, Some(top), outline("path")?);
            (s.slope, s.landing, s.max_run) = crate::tools::ramp_numbers(m);
            m.fit_ramp(&mut s)?;
            m.add_ramp(&s)
        }
        "iso_footing" => {
            let column = o["column"].as_i64();
            let side = |i: usize, d: f64| match o["size"].get(i) {
                None => Ok(d),
                Some(v) => v.as_f64().filter(|x| *x > 0.0).ok_or_else(|| bad("size must be above zero".into())),
            };
            let spec = FootingSpec {
                level,
                column,
                at: if column.is_some() && o["at"].is_null() { (0.0, 0.0) } else { at2("at")? },
                rotation: 0.0,
                round: false,
                steps: vec![FootingStep { w: side(0, 1.2)?, l: side(1, 1.2)?, h: side(2, 0.5)? }],
                top_offset: num("top_offset", 0.0)?,
                material,
            };
            match column {
                // the footing tool's click on a column: level and top from the column, one per column
                Some(c) if o["at"].is_null() && o["top_offset"].is_null() => m
                    .footings_under_columns(&[c], &spec)?
                    .first()
                    .copied()
                    .ok_or_else(|| bad(format!("column {c} has a footing already"))),
                _ => m.add_footing(&spec),
            }
        }
        "strip_footing" => {
            let (width, depth) = (size("width", 0.6)?, size("depth", 0.4)?);
            if let Some(w) = o["wall"].as_i64() {
                if ["a", "b", "top_offset"].iter().any(|k| !o[*k].is_null()) {
                    return Err(bad("a strip under a wall takes its axis and top from the wall: leave out a, b and top_offset".into()));
                }
                // the strip tool's pick: mid-thickness axis, a piece per spline segment
                let ids = m.strip_footings_under_walls(&[w], width, depth, &material)?;
                return ids.first().copied().ok_or_else(|| bad(format!("wall {w} has a strip footing already")));
            }
            let spec = StripFootingSpec {
                level,
                wall: None,
                a: at2("a")?,
                b: at2("b")?,
                bulge: 0.0,
                width,
                depth,
                ecc: 0.0,
                top_offset: num("top_offset", 0.0)?,
                material,
            };
            m.add_strip_footings(&[spec])?.first().copied().ok_or_else(|| bad("no footing was made".into()))
        }
        "host_opening" => {
            let host = match (o["floor"].as_i64(), o["roof"].as_i64(), o["ceiling"].as_i64()) {
                (Some(i), None, None) => OpeningHost::Slab(i),
                (None, Some(i), None) => OpeningHost::Roof(i),
                (None, None, Some(i)) => OpeningHost::Ceiling(i),
                _ => return Err(bad("a host opening names one host: floor, roof or ceiling".into())),
            };
            let dormer = o["dormer"].as_bool().unwrap_or(false);
            if dormer && !matches!(host, OpeningHost::Roof(_)) {
                return Err(bad("only an opening in a roof can be a dormer".into()));
            }
            // the call the sketch tool makes on Finish, with the outline drawn as lines
            m.add_host_opening(host, &outline_sketch(&outline("ring")?), dormer)
        }
        "raft" => {
            // counter-clockwise as the raft tool stores it, so edge beams fall inside
            let mut pts: Vec<V2> = outline("ring")?.into_iter().map(|p| v2(p.0, p.1)).collect();
            crate::tools::ccw(&mut pts);
            let edge = |k: &str| match &o[k] {
                J::Null => Ok(0.0),
                _ => size(k, 0.0),
            };
            m.add_raft(&RaftSpec {
                level,
                ring: pts.into_iter().map(|p| (p.x, p.y)).collect(),
                thickness: size("thickness", 0.4)?,
                edge_width: edge("edge_width")?,
                edge_depth: edge("edge_depth")?,
                top_offset: num("top_offset", 0.0)?,
                material,
            })
        }
        "brace" => {
            let (a, b) = super::member_fit::fit_ends(m, level, at3("a")?, at3("b")?, super::member_fit::Hold::Brace);
            let member_type = member(m, o, "type", STEEL)?;
            let tool = crate::tools::structx::brace_spec(m, level, a, b, crate::tools::structx::BRACE_SNAP);
            m.add_brace(&BraceSpec { member_type, ..tool })
        }
        "truss" => {
            let (a, b) = super::member_fit::fit_ends(m, level, at3("a")?, at3("b")?, super::member_fit::Hold::Truss);
            let word = |k: &str, d: &str, ok: &[&str]| {
                let w = o[k].as_str().unwrap_or(d).to_string();
                if ok.contains(&w.as_str()) { Ok(w) } else { Err(bad(format!("{k} is one of {}", ok.join(", ")))) }
            };
            let (web, chord) =
                (word("web", "pratt", &["pratt", "howe", "warren"])?, word("chord", "flat", &["flat", "pitched"])?);
            let panels = match &o["panels"] {
                J::Null => 6,
                v => v.as_u64().filter(|n| *n <= 1000).ok_or_else(|| bad("panels must be a whole number".into()))?,
            };
            let height = size("height", 1.5)?;
            let chord_type = member(m, o, "type", STEEL)?;
            let web_type = if o["web_type"].is_null() { chord_type } else { member(m, o, "web_type", STEEL)? };
            let chord = TrussChord::parse(&chord);
            m.add_truss(&TrussSpec {
                level,
                web: TrussWeb::parse(&web),
                chord,
                a,
                b,
                height,
                heel: 0.0,
                panels: crate::struct_props::truss_panels(panels as usize, chord),
                chord_type,
                web_type,
            })
        }
        "beam_system" => {
            let (ring, holes) = (outline("ring")?, rings(&o["holes"]).map_err(bad)?);
            let (z, spacing) = (num("z", 0.0)?, size("spacing", 1.2)?);
            let default = crate::tools::structx::types(crate::tools::Kind::BeamSystem).remove(0);
            let member_type = member(m, o, "type", &default)?;
            let count = o["count"].as_u64().unwrap_or(5) as usize;
            let layout = match word(o, "layout", "max_equal")? {
                w @ ("max_equal" | "fixed_start" | "fixed_center" | "fixed_count") => BeamLayout::parse_with(w, count),
                w => return Err(unknown("layout", w, "max_equal, fixed_start, fixed_center, fixed_count")),
            };
            // the tool's outline runs counter-clockwise and measures from its first edge
            let (ring, first) = crate::tools::structx::ccw_first(&ring.iter().map(|p| v2(p.0, p.1)).collect::<Vec<_>>());
            m.add_beam_system(&BeamSystemSpec {
                level,
                member_type,
                ring: ring.into_iter().map(|p| (p.x, p.y)).collect(),
                holes,
                start_edge: Some(first),
                z,
                angle: 0.0,
                spacing,
                layout,
                end_gap: 0.0,
                zjust: Just::Pos,
            })
        }
        "ref_plane" => match text_field(o, "name").map_err(Error::Invalid)?.trim() {
            "" => crate::tools::refplane::place(m, &crate::tr("tool.refplane", &[]), at2("a")?, at2("b")?),
            name => m.add_ref_plane(name, at2("a")?, at2("b")?),
        },
        "room_sep" => m.add_room_sep(&SepSpec { level, a: at2("a")?, b: at2("b")? }),
        "zone" => {
            let rooms = o["rooms"].as_array().map(|v| v.iter().filter_map(J::as_i64).collect()).unwrap_or_default();
            let name = text_field(o, "name").map_err(Error::Invalid)?;
            crate::tools::zone::place(m, &crate::tr("tool.zone.name", &[]), &name, rooms)
        }
        "rebar_set" => {
            let s = rebar_set(m, o)?;
            m.add_rebar_sets(&[s])?.first().copied().ok_or_else(|| bad("no rebar set was made".into()))
        }
        "anno" => {
            let shape = anno(m, o)?;
            crate::annot_text::put(m, AnnoView::Plan(level), &shape, None, None)
        }
        "analytical_adj" => axis(m, o),
        "dim" if o["kind"] == "tag" => {
            let (Some(kind), Some(id)) = (o["of_kind"].as_str(), o["of"].as_i64()) else {
                return Err(bad("a tag needs of, the ref of the door, window, room, wall or comp it labels".into()));
            };
            let host = match kind {
                "wall" => TagHost::Wall(id),
                "opening" => TagHost::Opening(id),
                "room" => TagHost::Room(id),
                _ => TagHost::Comp(id),
            };
            m.tag_element(level, host, o["leader"].as_bool().unwrap_or(false))
        }
        "dim" => m.add_dims(&[dim(o, level)?])?.first().copied().ok_or_else(|| bad("no dimension was made".into())),
        other => Err(bad(format!("{other} cannot be created here: the cat field of create_elements lists what can be made"))),
    }
}
