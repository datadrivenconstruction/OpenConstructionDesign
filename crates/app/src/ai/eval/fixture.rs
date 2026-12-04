// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Base models of the benchmark tasks: `bench/fixtures/<id>.toml` is a plain list of elements
//! and injected defects, built through the model's own add calls (no AI). Kinds the builder
//! cannot make yet are an error naming the kind, so the task is not run instead of run on a
//! different model.

use super::case::to_json;
use crate::editor::Editor;
use ddc_model::{CompSpec, LayerSpec, OpeningSpec, RoomSpec, Swing, WallSpec};
use serde_json::Value as J;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub struct Defect {
    pub id: String,
    pub kind: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub id: String,
    pub elements: Vec<J>,
    pub defects: Vec<Defect>,
}

/// What the builder made: the element id of every tag, the defects, and for a `wall_gap` the
/// free wall ends it injected.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placed {
    pub ids: BTreeMap<String, i64>,
    pub defects: Vec<Defect>,
    pub gap_ends: BTreeMap<String, Vec<(f64, f64)>>,
}

pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/fixtures")
}

/// The harness self-test fixtures, looked up when a task fixture of that id does not exist.
pub fn selftest_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/selftest/fixtures")
}

impl Fixture {
    pub fn parse(text: &str) -> Result<Fixture, String> {
        let doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("toml: {e}"))?;
        let j = to_json(&toml_edit::Item::Table(doc.as_table().clone()));
        let list = |k: &str| j.get(k).and_then(J::as_array).cloned().unwrap_or_default();
        let defects = list("defect")
            .iter()
            .map(|d| Defect {
                id: d["id"].as_str().unwrap_or_default().to_string(),
                kind: d["kind"].as_str().unwrap_or_default().to_string(),
                tags: d["tags"].as_array().map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            })
            .collect();
        Ok(Fixture { id: j["id"].as_str().ok_or("fixture has no id")?.to_string(), elements: list("element"), defects })
    }
}

fn n(e: &J, k: &str, default: f64) -> f64 {
    e.get(k).and_then(J::as_f64).unwrap_or(default)
}

fn err<E: std::fmt::Debug>(what: &str) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("{what}: {e:?}")
}

/// Library family for a fixture family name: the same name ignoring case, or a near name.
fn family_name(want: &str) -> Option<String> {
    let alias = match want.to_lowercase().as_str() {
        "nightstand" => "bedside table",
        "boiler" => "water heater",
        "cabinet" => "wall cabinet",
        other => return ddc_model::library().ok()?.into_iter().map(|f| f.name).find(|f| f.to_lowercase() == other),
    };
    ddc_model::library().ok()?.into_iter().map(|f| f.name).find(|f| f.to_lowercase() == alias)
}

pub fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

/// Builds the fixture into the editor's model.
pub fn build(ed: &mut Editor, f: &Fixture) -> Result<Placed, String> {
    let need = f.elements.iter().map(|e| n(e, "level", 0.0) as usize).max().unwrap_or(0);
    let mut levels: Vec<i64> = ed.model.level_list().map_err(err("levels"))?.into_iter().map(|l| l.0).collect();
    while levels.len() <= need {
        let k = levels.len();
        levels.push(ed.model.add_level(&format!("Level {k}"), k as f64 * 3.0).map_err(err("level"))?);
    }
    let level = |e: &J| levels[(n(e, "level", 0.0) as usize).min(levels.len() - 1)];
    let mut p = Placed { defects: f.defects.clone(), ..Placed::default() };
    let mut types: BTreeMap<i64, i64> = BTreeMap::new();
    let mut axes: BTreeMap<String, ((f64, f64), (f64, f64))> = BTreeMap::new();
    for e in &f.elements {
        let tag = e["tag"].as_str().unwrap_or_default().to_string();
        let kind = e["kind"].as_str().unwrap_or_default();
        let id = match kind {
            "wall" => {
                let mm = (n(e, "thickness", 0.2) * 1000.0).round() as i64;
                let wt = match types.get(&mm) {
                    Some(t) => *t,
                    None => {
                        let layer = LayerSpec { material: "brick".into(), thickness: mm as f64 / 1000.0 };
                        let t = ed.model.add_wall_type(&format!("fx_{mm}mm"), &[layer]).map_err(err("wall type"))?;
                        types.insert(mm, t);
                        t
                    }
                };
                let (a, b) = ((n(e, "x1", 0.0), n(e, "y1", 0.0)), (n(e, "x2", 0.0), n(e, "y2", 0.0)));
                axes.insert(tag.clone(), (a, b));
                let w = WallSpec { a, b, level: level(e), base_offset: 0.0, height: n(e, "height", 2.8), wall_type: wt, offset0: None };
                ed.model.add_wall(&w).map_err(err(&format!("wall {tag}")))?
            }
            "door" | "window" => {
                let host = e["host"].as_str().and_then(|h| p.ids.get(h).copied());
                let Some(wall) = host else {
                    return Err(format!("fixture {}: {kind} {tag} has no host wall; unhosted openings are not built yet", f.id));
                };
                let o = OpeningSpec {
                    along: n(e, "pos", 0.0),
                    width: n(e, "width", 0.9),
                    sill: n(e, "sill", if kind == "door" { 0.0 } else { 0.9 }),
                    height: n(e, "height", if kind == "door" { 2.1 } else { 1.2 }),
                    kind: kind.into(),
                };
                ed.model.add_opening_typed(wall, &o, Swing::default(), None).map_err(err(&format!("{kind} {tag}")))?.0
            }
            "component" => {
                let want = e["family"].as_str().unwrap_or_default();
                let name = family_name(want).ok_or_else(|| format!("fixture {}: family {want} is not in the library", f.id))?;
                let fam = ed.model.load_library_family(&name).map_err(err(&name))?;
                let ct = ed.model.comp_types(fam).map_err(err("types"))?.first().map(|t| t.0).ok_or_else(|| format!("{name} has no type"))?;
                let mut s = CompSpec::at(level(e), ct, n(e, "x", 0.0), n(e, "y", 0.0));
                s.rotation = n(e, "yaw", 0.0).to_radians();
                ed.model.add_component(&s).map_err(err(&format!("component {tag}")))?
            }
            "room" => {
                let r = RoomSpec { level: level(e), name: e["name"].as_str().unwrap_or_default().into(), number: String::new(), point: (n(e, "x", 0.0), n(e, "y", 0.0)), height: 2.8 };
                ed.model.add_room(&r).map_err(err("room"))?
            }
            other => return Err(format!("fixture {}: element kind {other} is not built yet", f.id)),
        };
        p.ids.insert(tag, id);
    }
    for d in f.defects.iter().filter(|d| d.kind == "wall_gap") {
        let mut ends = vec![];
        for t in &d.tags {
            let Some(&(a, b)) = axes.get(t) else { continue };
            for end in [a, b] {
                let touched = axes.iter().any(|(o, &(c, e))| o != t && seg_dist(end, c, e) <= 0.05);
                if !touched {
                    ends.push(end);
                }
            }
        }
        p.gap_ends.insert(d.id.clone(), ends);
    }
    ed.reload().map_err(err("reload"))?;
    Ok(p)
}

pub fn load_and_build(ed: &mut Editor, id: &str) -> Result<Placed, String> {
    let mut path = dir().join(format!("{id}.toml"));
    if !path.exists() {
        path = selftest_dir().join(format!("{id}.toml"));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    build(ed, &Fixture::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?)
}

static PLACED: Mutex<BTreeMap<String, Placed>> = Mutex::new(BTreeMap::new());

/// Keeps what the base of a case was made of, for the checks that compare with it.
pub fn remember(case: &str, p: Placed) {
    if let Ok(mut m) = PLACED.lock() {
        m.insert(case.to_string(), p);
    }
}

pub fn placed(case: &str) -> Option<Placed> {
    PLACED.lock().ok().and_then(|m| m.get(case).cloned())
}
