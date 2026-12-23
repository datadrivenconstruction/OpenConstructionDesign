// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `norms_lookup`, `norms_check`, `norms_programme`: read-only access to the country norm
//! packs. The pack is the project's stored choice, else the nearest to the language and
//! region the assistant passes. Numbers not verified against their source come back marked.

use std::collections::BTreeMap;

use super::fmt::Out;
use super::session::{Core, Done, Handler};
use super::tools_read::scope_of;
use ddc_ai::CallCx;
use ddc_gen::project::presets::{self, Preset};
use ddc_model::checks::norm_kinds::{run_pack, PackCtx};
use ddc_model::checks::norm_pack::{NormPack, PackCheck, PackSet, Programme, Variant};
use ddc_model::checks::Severity;
use ddc_model::country_profile::{
    self, rules::checkable, CountryField, CountryValue, Layer, Topic, Val,
};
use serde_json::{json, Value as J};

pub const HANDLERS: [(&str, Handler); 3] = [
    ("norms_lookup", norms_lookup),
    ("norms_check", norms_check),
    ("norms_programme", norms_programme),
];

fn pack_of(c: &Core, a: &J) -> Result<(&'static PackSet, NormPack), String> {
    let set = PackSet::shipped();
    let id = match a["pack"].as_str() {
        Some(p) => p.to_string(),
        None => {
            c.ed.model
                .effective_norm_pack(
                    &set,
                    a["lang"].as_str().unwrap_or("en"),
                    a["region"].as_str(),
                )
                .map_err(|e| e.to_string())?
        }
    };
    if !set.has(&id) {
        return Err(format!(
            "no norm pack {id:?}; packs: {}",
            set.ids().join(", ")
        ));
    }
    let pack = set.resolve(&id).map_err(|e| e.to_string())?;
    Ok((set, pack))
}

/// The pack with the rules of the project's country, and that country. A pack the assistant
/// names, or a project without a country, stays as it is.
fn with_country(c: &Core, a: &J, p: NormPack) -> Result<(NormPack, String), String> {
    if a["pack"].is_string() {
        return Ok((p, String::new()));
    }
    let country = c.ed.model.project_country().map_err(|e| e.to_string())?;
    if country.is_empty() {
        return Ok((p, country));
    }
    let p =
        c.ed.model
            .with_country_rules(p)
            .map_err(|e| e.to_string())?;
    Ok((p, country))
}

fn value_json(f: &CountryField, v: &CountryValue) -> J {
    let own = v.layer == Layer::Project;
    let from = if own { "project" } else { v.origin.as_str() };
    let mut j = json!({"key": f.field.key, "value": v.value.json(), "from": from, "checked": checkable(f.field, v)});
    let mut add = |k: &str, x: &str| {
        if !x.is_empty() {
            j[k] = json!(x);
        }
    };
    add("unit", f.field.unit);
    add("bound", &v.bound);
    add("applies", &v.applies);
    add("zone", &v.zone);
    add("note", &v.note);
    add("clause", &v.clause);
    add("valid_from", v.valid_from.as_deref().unwrap_or(""));
    if let Some(s) = &v.source {
        add("document", &s.title);
        add("url", s.url.as_deref().unwrap_or(""));
        add("read_on", &s.read_on);
    }
    if let Some(t) = v.to {
        j["to"] = json!(t);
    }
    if let Some(o) = &v.orig {
        j["as_printed"] = json!(format!("{} {}", o.value, o.unit));
    }
    if !v.typology.is_empty() {
        j["typology"] = json!(v.typology);
    }
    if !v.room_kind.is_empty() {
        j["room_kind"] = json!(v.room_kind);
    }
    j
}

/// The country's values of `topics`, and the fields to ask about because their rule is not in
/// the program. `checked`: `norms_check` measures the model by the value.
fn put_country(
    o: &mut Out,
    c: &Core,
    topics: &[Topic],
    hit: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    let (mut values, mut ask) = (vec![], vec![]);
    for f in topics
        .iter()
        .flat_map(|t| t.fields())
        .filter(|f| hit(f.key))
    {
        let got = c.ed.model.country_field(f.key).map_err(|e| e.to_string())?;
        values.extend(got.values.iter().map(|v| value_json(&got, v)));
        if let Some(doc) = country_profile::document(f.key).filter(|_| got.values.is_empty()) {
            ask.push(json!({"key": f.key, "document": doc}));
        } else if got.values.is_empty() && got.rule_not_shipped {
            let see: Vec<J> = got
                .links
                .iter()
                .map(|s| json!({"title": s.title, "url": s.url}))
                .collect();
            ask.push(json!({"key": f.key, "see": see}));
        }
    }
    o.put_own("country_note", &json!(COUNTRY_NOTE));
    o.put("country_total", &json!(values.len()));
    o.list("country_values", &values);
    if !ask.is_empty() {
        o.list("country_ask", &ask);
    }
    Ok(())
}

/// Said beside every norm entry that is not checked against its source; the answer to the person repeats it.
pub const UNVERIFIED_NOTE: &str =
    "Not verified against the official source. Check local regulations.";

/// `unverified_note` on an entry that is not checked against its source.
fn mark_unverified(mut j: J, verified: bool) -> J {
    if !verified {
        j["unverified_note"] = json!(UNVERIFIED_NOTE);
    }
    j
}

const COUNTRY_NOTE: &str = "country_values are a draft: a licensed engineer checks them. `applies` and `zone` say where a value holds; use it only there. country_ask names rules the program does not hold: ask the person, do not guess.";

/// The generator rules a pack sets, as the spec's `norms`: `{rule: {value, cite}}`. The cite
/// names pack, document and clause, and says `unverified` for a number not checked against
/// its source; a number outside the rule's range is left to the layers below.
pub fn rule_norms(p: &NormPack) -> J {
    ddc_gen::project::rules::norms_from(|k| p.dim_cite(k))
}

/// The generator rules by the project's own values, which win over the pack.
fn norms_with_own(p: Option<&NormPack>, own: &BTreeMap<&'static str, Val>) -> J {
    ddc_gen::project::rules::norms_from(|k| {
        let key = match k {
            "accessible.turning_circle" => "access.turning_diameter",
            "corridor.width_min.accessible" => "access.route_width_min",
            "door.clear_min.accessible" => "access.door_width_min",
            _ => k,
        };
        match own.get(key) {
            Some(Val::Num(v)) => Some((json!(v), format!("{key}, value entered in this project"))),
            _ => p?.dim_cite(k),
        }
    })
}

/// Puts the project's own values over the `norms` a spec already carries.
pub fn own_over_norms(m: &ddc_model::Model, spec: &mut J) -> Result<(), ddc_model::Error> {
    let own = norms_with_own(None, &m.own_country_values()?);
    if let (Some(n), J::Object(own)) = (spec.get_mut("norms").and_then(J::as_object_mut), own) {
        n.extend(own);
    }
    Ok(())
}

/// The spec with the norms of the chosen pack: `pack` when given, else the project's stored
/// choice; a spec that already carries `norms`, or a project without a choice, stays as is.
pub fn with_pack_norms(c: &Core, pack: Option<&str>, mut spec: J) -> Result<J, String> {
    if !spec["norms"].is_null() || !spec.is_object() {
        return Ok(spec);
    }
    let id = match pack {
        Some(p) => p.to_string(),
        None => c.ed.model.norm_locale().map_err(|e| e.to_string())?.pack,
    };
    let own = c.ed.model.own_country_values().map_err(|e| e.to_string())?;
    if id.is_empty() {
        let norms = norms_with_own(None, &own);
        if norms.as_object().is_some_and(|n| !n.is_empty()) {
            spec["norms"] = norms;
        }
        return Ok(spec);
    }
    let set = PackSet::shipped();
    if !set.has(&id) {
        return Err(format!(
            "no norm pack {id:?}; packs: {}",
            set.ids().join(", ")
        ));
    }
    let p = set.resolve(&id).map_err(|e| e.to_string())?;
    spec["norms"] = norms_with_own(Some(&p), &own);
    Ok(spec)
}

fn head(o: &mut Out, p: &NormPack) {
    o.put("pack", &json!(p.id));
    o.put("chain", &json!(p.chain));
    o.put("status", &p.meta["status"]);
    // a partial pack says so, so an answer from it is not read as full coverage
    o.put("complete", &json!(p.complete()));
    if !p.complete() {
        o.put("missing", &json!(p.missing()));
    }
}

fn depth_of(a: &J) -> Result<u8, String> {
    match a["depth"].as_u64() {
        None => Ok(5),
        Some(d @ 1..=5) => Ok(d as u8),
        Some(d) => Err(format!("depth {d} is not 1..5")),
    }
}

fn source_json(p: &NormPack, id: &str) -> J {
    match p.source(id) {
        Some(s) => {
            json!({"id": s.id, "title": s.title, "licence": s.licence, "verified": s.verified})
        }
        None => json!({"id": id}),
    }
}

fn variant_json(p: &NormPack, v: &Variant) -> J {
    let mut raw = v.raw.clone();
    raw["source"] = source_json(p, &v.source);
    raw["clause"] = json!(v.clause);
    raw["verified"] = json!(v.verified);
    mark_unverified(raw, v.verified)
}

fn norms_lookup(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let (set, p) = pack_of(c, a)?;
    let (p, country) = with_country(c, a, p)?;
    let mut o = Out::new(c.max_chars);
    let topic = a["topic"].as_str().unwrap_or("rules");
    let q = a["query"].as_str().unwrap_or("").to_lowercase();
    let hit = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
    if topic == "packs" {
        let ids: Vec<J> = set.ids().iter().map(|i| json!(i)).collect();
        o.list("packs", &ids);
        return Ok(o.finish().into());
    }
    head(&mut o, &p);
    if !country.is_empty() {
        o.put("country", &json!(country));
    }
    match topic {
        "rules" => {
            let depth = depth_of(a)?;
            let disc = a["discipline"].as_str().unwrap_or("*");
            let typ = a["typology"].as_str();
            let rk = a["room_kind"].as_str();
            let items: Vec<J> = p
                .rules(depth, disc)
                .into_iter()
                .filter(|r| {
                    typ.is_none_or(|t| {
                        r.applies.typology.is_empty() || r.applies.typology.iter().any(|x| x == t)
                    })
                })
                .filter(|r| {
                    rk.is_none_or(|k| {
                        r.applies.room_kind.is_empty() || r.applies.room_kind.iter().any(|x| x == k)
                    })
                })
                .filter(|r| hit(&r.id) || r.text.values().any(|t| hit(t)))
                .map(|r| {
                    let engine = matches!(r.check, PackCheck::Legacy(_));
                    mark_unverified(
                        json!({
                            "engine_rule": engine,
                            "id": r.id, "pack": r.pack, "text": r.text, "kind": r.kind,
                            "source": source_json(&p, &r.source), "clause": r.clause,
                            "value": r.value, "unit": r.unit, "verified": r.verified,
                            "example": r.example, "depth": r.depth, "discipline": r.discipline,
                            "applies": r.raw["applies"], "check": r.raw["check"],
                        }),
                        r.verified,
                    )
                })
                .collect();
            o.put("total", &json!(items.len()));
            o.list("rules", &items);
        }
        "dims" => {
            let items: Vec<J> = p
                .dims
                .iter()
                .filter(|d| hit(&d.key))
                .map(|d| mark_unverified(json!({"key": d.key, "value": d.value, "unit": d.unit, "source": source_json(&p, &d.source), "clause": d.clause, "verified": d.verified}), d.verified))
                .collect();
            if !country.is_empty() {
                put_country(
                    &mut o,
                    c,
                    &[Topic::Building, Topic::Structure, Topic::Standards],
                    &hit,
                )?;
            }
            o.list("dims", &items);
        }
        "programme" => {
            let items: Vec<J> = p
                .programmes
                .iter()
                .filter(|g| a["typology"].as_str().is_none_or(|t| programme_of(&p, t).is_ok_and(|(x, _)| x.typology == g.typology)))
                .map(|g| json!({"typology": g.typology, "pack": g.pack, "variants": g.variants.iter().map(|v| variant_json(&p, v)).collect::<Vec<_>>()}))
                .collect();
            o.list("programmes", &items);
        }
        "assemblies" => {
            o.list("assemblies", &p.assemblies);
        }
        "drawing" => {
            if !country.is_empty() {
                put_country(&mut o, c, &[Topic::Drawing], &hit)?;
            }
            o.put("drawing", &p.drawing);
        }
        "sources" => {
            let items: Vec<J> = p.sources.iter().map(|s| source_json(&p, &s.id)).collect();
            o.list("sources", &items);
        }
        t => return Err(format!("unknown topic {t:?}")),
    }
    Ok(o.finish().into())
}

/// A finding's proposed fix as `update_elements` arguments for its refs: the agent drafts it
/// (a ghost preview), the person applies it.
fn fix_json(field: &str, v: f64) -> J {
    json!({"tool": "update_elements", "set": {field: (v * 1e6).round() / 1e6}})
}

fn sev(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Where a finding's element is, for the reply and the pill that selects it: its name (a room's
/// name and number, else a `Name` or `Mark` value), level and plan point.
fn place_of(m: &ddc_model::Model, key: &(String, i64)) -> J {
    let db = m.sql();
    let (t, id) = (key.0.as_str(), key.1);
    let mut j = json!({"ref": format!("{t}:{id}")});
    let got: Option<(Option<String>, Option<String>, f64, f64)> = match t {
        "room" => db
            .query_row(
                "SELECT r.name, l.name, r.px, r.py FROM room r LEFT JOIN level l ON l.id=r.level WHERE r.id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok(),
        "opening" => db
            .query_row(
                "SELECT o.kind, l.name, o.along, w.ax, w.ay, w.bx, w.by, o.width, COALESCE(w.bulge, 0) FROM opening o \
                 JOIN wall w ON w.id=o.wall LEFT JOIN level l ON l.id=w.level WHERE o.id=?1",
                [id],
                |r| {
                    let (along, width): (f64, f64) = (r.get(2)?, r.get(7)?);
                    let (a, b) = (ddc_geom::v2(r.get(3)?, r.get(4)?), ddc_geom::v2(r.get(5)?, r.get(6)?));
                    let (a, b) = ddc_geom::arc::opening_axis(a, b, r.get(8)?, along, width);
                    let p = a + (b - a) * ((along + width / 2.0) / (b - a).len().max(1e-9));
                    let kind: Option<String> = r.get(0)?;
                    j["kind"] = json!(kind);
                    Ok((None, r.get(1)?, p.x, p.y))
                },
            )
            .ok(),
        _ => None,
    };
    let mut name = got
        .as_ref()
        .and_then(|g| g.0.clone())
        .filter(|n| !n.trim().is_empty());
    if t != "room" {
        let own = m.props(t, id).ok().and_then(|ps| {
            ps.into_iter().find_map(|(k, v, _)| match (k.as_str(), v) {
                ("Name" | "Mark", rusqlite::types::Value::Text(s)) if !s.trim().is_empty() => {
                    Some(s)
                }
                _ => None,
            })
        });
        name = own.or(name);
    }
    if let Some(n) = name {
        j["name"] = json!(n);
    }
    match got {
        Some((_, lvl, x, y)) => {
            j["level"] = json!(lvl);
            j["at"] = json!([round3(x), round3(y)]);
        }
        None => {
            if let Some(b) = m
                .clash_element_bounds(std::slice::from_ref(key))
                .ok()
                .and_then(|v| v.into_iter().next().flatten())
            {
                let c = |a: f64, b: f64| round3((a + b) / 2.0);
                j["at"] = json!([
                    c(b.min.x, b.max.x),
                    c(b.min.y, b.max.y),
                    c(b.min.z, b.max.z)
                ]);
            }
            let lvl: Option<String> = db
                .query_row(
                    &format!("SELECT l.name FROM {t} e JOIN level l ON l.id=e.level WHERE e.id=?1"),
                    [id],
                    |r| r.get(0),
                )
                .ok();
            if lvl.is_some() {
                j["level"] = json!(lvl);
            }
        }
    }
    j
}

/// One short line a person reads: the element, the value and the limit (strings in a reply are
/// clipped, so document and clause stay in their own fields).
fn finding_text(f: &ddc_model::checks::norm_kinds::PackFinding, rule: &str, at: &[J]) -> String {
    let who = at
        .first()
        .map(|p| {
            let r = p["ref"].as_str().unwrap_or("");
            let cat = p["kind"]
                .as_str()
                .unwrap_or_else(|| r.split(':').next().unwrap_or(""));
            match p["name"].as_str() {
                Some(n) => format!("{cat} \"{n}\" ({r})"),
                None => format!("{cat} {r}"),
            }
        })
        .unwrap_or_else(|| "the project".into());
    let u = if matches!(f.unit.as_str(), "" | "count" | "ratio") {
        String::new()
    } else {
        format!(" {}", f.unit)
    };
    let n = |x: Option<f64>| x.map_or("?".into(), |v| round3(v).to_string());
    let (m, r) = (n(f.measured), n(f.required));
    let what = match f.what.as_str() {
        "min" => format!("{m}{u}, needs at least {r}{u}"),
        "max" => format!("{m}{u}, allows at most {r}{u}"),
        "no_route" => format!("no route through doors to an exit (limit {r}{u})"),
        "occupants_over" => format!("{m} occupants stated, its area holds {r}"),
        "exits_min" => format!("{m} exit(s), the load needs {r}"),
        "exit_width" => format!("doors {m} m wide in all, the load needs {r} m"),
        _ if f.detail.is_empty() => rule.to_string(),
        _ => format!("{rule}: {}", f.detail),
    };
    format!("{who}: {what}")
}

fn norms_check(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let (_, p) = pack_of(c, a)?;
    let (p, country) = with_country(c, a, p)?;
    let scope = scope_of(c, &a["scope"])?;
    let stored = c.ed.model.norm_locale().map_err(|e| e.to_string())?;
    if let Some(t) = a["typology"].as_str() {
        known_typology(&p, t)?;
    }
    let typology = a["typology"]
        .as_str()
        .map(String::from)
        .or_else(|| (!stored.typology.is_empty()).then(|| stored.typology.clone()));
    let ctx = PackCtx {
        depth: depth_of(a)?,
        discipline: a["discipline"].as_str().unwrap_or("*").to_string(),
        typology: typology.clone(),
        region: (!stored.region.is_empty()).then(|| stored.region.clone()),
        sprinklered: None,
        height: None,
    };
    let rep = run_pack(&c.ed.model, &p, &scope, &ctx).map_err(|e| e.to_string())?;
    let mut o = Out::new(c.max_chars);
    head(&mut o, &p);
    if !country.is_empty() {
        o.put("country", &json!(country));
    }
    o.put("typology", &json!(typology));
    o.put("hard", &json!(rep.hard().count()));
    o.put("advice", &json!(rep.findings.len() - rep.hard().count()));
    o.put("rules_ran", &json!(rep.ran));
    let skipped: Vec<J> = rep
        .skipped
        .iter()
        .map(|(id, why)| json!({"rule": id, "why": why}))
        .collect();
    o.put("rules_skipped", &json!(skipped));
    let items: Vec<J> = rep
        .findings
        .iter()
        .map(|f| {
            let at: Vec<J> = f
                .elements
                .iter()
                .take(6)
                .map(|k| place_of(&c.ed.model, k))
                .collect();
            let rule = p.rule(&f.rule_id).map_or("", |r| r.text("en"));
            let mut j = json!({
                "rule": f.rule_id, "pack": f.pack, "severity": sev(f.severity), "hard": f.hard,
                "what": f.what, "detail": f.detail,
                "refs": f.elements.iter().map(|(t, i)| format!("{t}:{i}")).collect::<Vec<_>>(),
                "measured": f.measured, "required": f.required, "unit": f.unit,
                "document": f.source, "clause": f.clause,
                "text": finding_text(f, rule, &at), "where": at,
            });
            if let Some((field, v)) = &f.fix {
                j["fix"] = fix_json(field, *v);
            }
            j
        })
        .collect();
    o.list("findings", &items);
    o.put(
        "note",
        &json!("Findings with hard=false come from numbers not verified against the source: advice only; when you quote such a number, say \"Not verified against the official source. Check local regulations.\" (in the person's language). No findings is not proof of compliance. A `fix` holds update_elements arguments for the finding's refs: draft it, the person applies."),
    );
    Ok(o.finish().into())
}

/// Typologies the schema names; a pack may add its own in rules and programmes.
const TYPOLOGIES: [&str; 5] = [
    "apartment",
    "apartment_section",
    "house",
    "office",
    "school",
];

/// An unknown typology skips every typology rule and reads as "no findings": it is refused with
/// the ones the pack knows.
fn known_typology(p: &NormPack, t: &str) -> Result<(), String> {
    let mut all: Vec<&str> = TYPOLOGIES.to_vec();
    all.extend(
        p.rules
            .iter()
            .flat_map(|r| r.applies.typology.iter().map(String::as_str)),
    );
    all.extend(p.programmes.iter().map(|g| g.typology.as_str()));
    all.sort_unstable();
    all.dedup();
    if all.contains(&t) || presets::find(t).is_some() {
        return Ok(());
    }
    let near = ddc_ai::schema::closest_name(t, &all)
        .map(|n| format!("did you mean {n}? "))
        .unwrap_or_default();
    Err(format!(
        "unknown typology {}: {near}pack {} knows {}; leave typology out to use the project's",
        super::fmt::clip(t, 40),
        p.id,
        all.join(", ")
    ))
}

/// A pack programme by typology, or by the name or alias of a built-in preset, which is built
/// as its base typology and so answers with that typology's norm. The error names what the
/// pack offers, so the caller picks instead of guessing.
fn programme_of<'a>(
    p: &'a NormPack,
    typ: &str,
) -> Result<(&'a Programme, Option<&'static Preset>), String> {
    if let Some(g) = p.programme(typ) {
        return Ok((g, None));
    }
    let preset = presets::find(typ);
    if let Some(g) = preset.and_then(|t| p.programme(t.base.name())) {
        return Ok((g, preset));
    }
    let have: Vec<&str> = p.programmes.iter().map(|g| g.typology.as_str()).collect();
    let built = preset
        .map(|t| format!(" (preset {} is built as {})", t.name, t.base.name()))
        .unwrap_or_default();
    Err(format!(
        "pack {} has no programme for {typ:?}{built}; it has: {}",
        p.id,
        have.join(", ")
    ))
}

fn norms_programme(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let (_, p) = pack_of(c, a)?;
    let typ = a["typology"].as_str().ok_or("typology is required")?;
    let (prog, preset) = programme_of(&p, typ)?;
    let rooms = a["rooms"].as_u64().map(|n| n as usize);
    let mut o = Out::new(c.max_chars);
    head(&mut o, &p);
    o.put("typology", &json!(prog.typology));
    if let Some(t) = preset {
        o.put(
            "preset",
            &json!({"name": t.name, "built_as": t.base.name(), "note": t.note,
                "advice": "the pack holds the norm of the base typology; the preset's own rooms come from gen_preset"}),
        );
    }
    match rooms {
        Some(n) => match prog.variant(Some(n)) {
            Some(v) => {
                o.put("variant", &variant_json(&p, v));
            }
            None => {
                let codes: Vec<&str> = prog.variants.iter().map(|v| v.code.as_str()).collect();
                return Err(format!(
                    "no {typ} variant for {n} rooms; variants: {}",
                    codes.join(", ")
                ));
            }
        },
        None => {
            let all: Vec<J> = prog.variants.iter().map(|v| variant_json(&p, v)).collect();
            o.list("variants", &all);
        }
    }
    Ok(o.finish().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_gen::project::{nav, parse_spec, rules::Layer};

    fn norms(id: &str) -> J {
        rule_norms(&PackSet::embedded().resolve(id).unwrap())
    }

    #[test]
    fn a_value_entered_in_the_project_wins_over_the_pack_and_says_so() {
        let de = PackSet::embedded().resolve("de").unwrap();
        assert!(
            rule_norms(&de)["acoustic.rw_party"].is_null(),
            "the pack ships no number of a paid standard"
        );
        assert_eq!(norms_with_own(Some(&de), &BTreeMap::new()), rule_norms(&de));
        assert_eq!(norms_with_own(None, &BTreeMap::new()), json!({}));
        let own = BTreeMap::from([
            ("acoustic.rw_party", Val::Num(47.0)),
            ("access.turning_diameter", Val::Num(1.7)),
            ("access.route_width_min", Val::Num(1.35)),
            ("access.door_width_min", Val::Num(0.95)),
        ]);
        for p in [Some(&de), None] {
            let n = norms_with_own(p, &own);
            assert_eq!(
                (
                    &n["acoustic.rw_party"]["value"],
                    &n["access.turning"]["value"]
                ),
                (&json!(47.0), &json!(1.7))
            );
            assert_eq!(
                (
                    &n["access.route_width"]["value"],
                    &n["access.door_width"]["value"]
                ),
                (&json!(1.35), &json!(0.95))
            );
            assert!(n["acoustic.rw_party"]["cite"]
                .as_str()
                .unwrap()
                .contains("entered in this project"));
        }
    }

    #[test]
    fn every_pack_sets_the_check_rules_with_a_cited_clause() {
        let set = PackSet::embedded();
        for id in set.ids() {
            let n = rule_norms(&set.resolve(id).unwrap());
            for rule in [
                "egress.max_travel",
                "light.glazing_floor",
                "access.route_width",
                "access.door_width",
                "access.turning",
                "fire.compartment_area",
            ] {
                let e = &n[rule];
                assert!(
                    e["value"].is_number() || e["unlimited"] == json!(true),
                    "{id}: {rule} unset: {n}"
                );
                let cite = e["cite"].as_str().unwrap_or("");
                assert!(
                    cite.contains(", ") && cite.len() > 12,
                    "{id}: {rule} cites {cite:?}"
                );
            }
            assert!(
                n["light.depth_ratio"].is_object() && n["mep.riser_offset"].is_object(),
                "{id}"
            );
        }
    }

    #[test]
    fn choosing_a_pack_changes_the_rules_and_findings_cite_its_clause() {
        let (de, ru) = (norms("de"), norms("ru"));
        // a number checked against its source carries no mark; one not checked says so
        assert_eq!(de["egress.max_travel"]["value"], json!(35.0));
        let c = de["egress.max_travel"]["cite"].as_str().unwrap();
        assert!(
            c.starts_with("de egress.travel_max")
                && c.contains("par. 35(2)")
                && !c.contains("unverified"),
            "{c}"
        );
        assert_ne!(
            ru["egress.max_travel"]["value"],
            de["egress.max_travel"]["value"]
        );
        assert!(norms("generic")["egress.max_travel"]["cite"]
            .as_str()
            .unwrap()
            .ends_with("unverified"));
        assert_ne!(
            norms("us")["access.route_width"]["value"],
            ru["access.route_width"]["value"]
        );
        let brief = |n: &J| {
            json!({"typology": "office", "floors": 2, "norms": n,
                   "rooms": [{"kind": "office", "area": 30, "count": 10}, {"kind": "wc", "area": 4, "count": 2}]})
        };
        let s_de = parse_spec(&brief(&de)).unwrap();
        let s_ru = parse_spec(&brief(&ru)).unwrap();
        assert_eq!(s_de.rules.source("egress.max_travel"), Some(Layer::Norm));
        assert_eq!(s_de.rules.get("egress.max_travel"), 35.0);
        assert_ne!(
            s_de.rules.get("egress.max_travel"),
            s_ru.rules.get("egress.max_travel")
        );
        // a pack limit the plan breaks: the finding names the pack's clause
        let mut tight = de.clone();
        tight["egress.max_travel"]["value"] = json!(15.0);
        // one stair: the generator does not cure the travel with more
        let mut b = brief(&tight);
        b["rules"] = json!({"egress.stairs_max": 1});
        let s = parse_spec(&b).unwrap();
        let p = ddc_gen::project::build_project(&s).unwrap();
        let f = nav::check(&s, &p);
        let x = f
            .iter()
            .find(|x| x.rule == "egress.max_travel")
            .unwrap_or_else(|| panic!("{f:?}"));
        assert!(
            x.line().contains("[norm de egress.travel_max") && x.line().contains("par. 35(2)"),
            "{}",
            x.line()
        );
    }

    #[test]
    fn a_pack_without_a_limit_turns_the_check_off_until_the_brief_sets_one() {
        // uk: table 8.1 sets no compartment area for offices
        let uk = norms("uk");
        let e = &uk["fire.compartment_area"];
        assert_eq!(
            (&e["value"], &e["unlimited"]),
            (&J::Null, &json!(true)),
            "{e}"
        );
        assert!(e["cite"].as_str().unwrap().contains("table 8.1"), "{e}");
        let brief = |n: &J, rules: J| {
            json!({"typology": "office", "floors": 2, "norms": n, "rules": rules,
                   "rooms": [{"kind": "office", "area": 30, "count": 10}, {"kind": "wc", "area": 4, "count": 2}]})
        };
        let s = parse_spec(&brief(&uk, json!({}))).unwrap();
        assert!(s
            .rules
            .unlimited("fire.compartment_area")
            .is_some_and(|c| c.contains("table 8.1")));
        let p = ddc_gen::project::build_project(&s).unwrap();
        assert!(!nav::check(&s, &p)
            .iter()
            .any(|x| x.rule == "fire.compartment_area"));
        // a brief limit sits above the norm and checks again (fire walls off, so it has work)
        let s = parse_spec(&brief(
            &uk,
            json!({"fire.compartment_area": 200, "fire.walls": false}),
        ))
        .unwrap();
        assert!(s.rules.unlimited("fire.compartment_area").is_none());
        let p = ddc_gen::project::build_project(&s).unwrap();
        assert!(nav::check(&s, &p)
            .iter()
            .any(|x| x.rule == "fire.compartment_area"));
    }
}
