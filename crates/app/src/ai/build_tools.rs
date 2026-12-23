// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `place_foundation`: the strip footing and raft commands of the ribbon as an assistant tool. The
//! write is one plan item that calls the same model function, with the same defaults, as the
//! ribbon command (`tools::structx`), so one Ctrl+Z takes it back. Lengths are metres. Roof
//! edges, cuts, joins and the form preset are `elem_set` fields of the roof.

use super::fmt;
use super::gen_import::{prop, WALL_ROLE};
use super::modify_cmds::{add_op, bad, finite, level_arg, pair};
use super::modify_plan::{Made, ToolAct, P2};
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_geom::v2;
use ddc_model::{Error, Model, RaftSpec};
use serde_json::Value as J;

/// One resolved step: every value is fixed when the item is added, so Apply replays the preview.
#[derive(Clone, Debug, PartialEq)]
pub enum BuildStep {
    Strip {
        walls: Vec<i64>,
        width: f64,
        depth: f64,
    },
    Raft(RaftSpec),
    /// A request of the structure tools, and what it comes to on the model it is compiled on.
    Auto(super::struct_tools::Auto),
    Frame(Box<super::struct_tools::Frame>),
}

impl BuildStep {
    /// What a step that makes nothing says: those that must make something are not empty items.
    pub fn nothing_made(&self) -> Option<&'static str> {
        match self {
            BuildStep::Strip { .. } => Some("every wall has a strip footing already"),
            BuildStep::Raft(_) | BuildStep::Auto(_) | BuildStep::Frame(_) => None,
        }
    }

    /// The step with every value fixed: a structure request read off the model as it is now.
    pub fn resolved(&self, m: &Model) -> Result<BuildStep, String> {
        Ok(match self {
            BuildStep::Auto(a) => BuildStep::Frame(Box::new(
                a.resolve(m)
                    .map_err(|why| CmdError::wire(ErrorCode::NoEffect, why))?,
            )),
            s => s.clone(),
        })
    }

    /// Elements the step changes besides the ones it makes.
    pub fn edited(&self) -> Vec<(String, i64)> {
        match self {
            BuildStep::Frame(f) => f.edited(),
            _ => vec![],
        }
    }
}

/// Runs a step's model call; the rows it created.
pub fn run(m: &mut Model, s: &BuildStep) -> Result<Made, Error> {
    Ok(match s {
        BuildStep::Strip {
            walls,
            width,
            depth,
        } => m
            .strip_footings_under_walls(walls, *width, *depth, crate::tools::structx::CONCRETE)?
            .into_iter()
            .map(|id| ("strip_footing", id))
            .collect(),
        BuildStep::Raft(s) => vec![("raft", m.add_raft(s)?)],
        BuildStep::Frame(f) => f.run(m)?,
        BuildStep::Auto(_) => {
            return Err(Error::Invalid(
                "a structure request was not resolved".into(),
            ))
        }
    })
}

// ---------------------------------------------------------------- arguments

fn quoted(s: &str) -> String {
    fmt::text(&format!("{s:?}"))
}

/// One of `allowed`, case and edge spaces aside; the error names every allowed value.
pub(super) fn word(a: &J, k: &str, allowed: &[&str]) -> Result<String, String> {
    let got = match &a[k] {
        J::Null => String::new(),
        J::String(s) => format!(", not {}", quoted(s)),
        v => format!(", not {}", quoted(&v.to_string())),
    };
    a[k].as_str()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| allowed.contains(&s.as_str()))
        .ok_or_else(|| bad(k, &format!("needs one of {}{got}", allowed.join(", "))))
}

/// An id given as 12, "12" or "roof:12".
fn ref_id(v: &J, k: &str, word: &str) -> Result<i64, String> {
    let id = v.as_i64().or_else(|| {
        let s = v.as_str()?.trim();
        s.strip_prefix(&format!("{word}:"))
            .unwrap_or(s)
            .trim()
            .parse()
            .ok()
    });
    id.ok_or_else(|| bad(k, &format!("needs {word}:ID such as {word}:3")))
}

fn not_found(what: &str, id: impl std::fmt::Display, hint: &str) -> String {
    CmdError::wire(ErrorCode::NotFound, format!("no {what} {id}; {hint}"))
}

/// A number above zero in `unit`, or `default` when left out.
pub(super) fn positive(a: &J, k: &str, unit: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v)
            .filter(|x| *x > 0.0)
            .ok_or_else(|| bad(k, &format!("needs a number above zero in {unit}"))),
    }
}

/// A number of any sign in `unit`, or `default` when left out.
fn signed(a: &J, k: &str, unit: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v).ok_or_else(|| bad(k, &format!("needs a number in {unit}"))),
    }
}

fn ring(a: &J, k: &str) -> Result<Vec<P2>, String> {
    let r: Option<Vec<P2>> = a[k].as_array().and_then(|r| r.iter().map(pair).collect());
    match r {
        Some(r) if r.len() >= 3 => Ok(r),
        _ => Err(bad(k, "needs three or more [x, y] points in metres")),
    }
}

fn plan(c: &mut Core, a: &J, cx: &CallCx<'_>, s: BuildStep) -> Result<Done, String> {
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Build(s)))
}

// ---------------------------------------------------------------- place_foundation

pub fn place_foundation(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let kind = word(a, "kind", &["strip", "raft"])?;
    let level = level_arg(c, a, "level")?;
    let step = if kind == "strip" {
        let all: Vec<i64> = {
            let mut st =
                c.ed.model
                    .sql()
                    .prepare("SELECT id FROM wall WHERE level=?1 ORDER BY id")
                    .map_err(|e| e.to_string())?;
            let rows = st
                .query_map([level], |r| r.get::<_, i64>(0))
                .map_err(|e| e.to_string())?;
            rows.flatten().collect()
        };
        let walls: Vec<i64> = match &a["walls"] {
            J::Null => all.clone(),
            J::String(s) if s.trim().eq_ignore_ascii_case("all") => all.clone(),
            J::String(s) if s.trim().eq_ignore_ascii_case("exterior") => all
                .iter()
                .copied()
                .filter(|w| {
                    prop(&c.ed.model, "wall", *w, WALL_ROLE).is_some_and(|r| r == "exterior")
                })
                .collect(),
            J::Array(list) => {
                let mut out = vec![];
                for v in list {
                    let id = ref_id(v, "walls", "wall")?;
                    if !all.contains(&id) {
                        return Err(not_found(
                            "wall",
                            id,
                            "it is not on that level; query_elements with cat wall lists them",
                        ));
                    }
                    out.push(id);
                }
                out
            }
            _ => return Err(bad("walls", "needs all, exterior or a list of wall:ID")),
        };
        if walls.is_empty() {
            let why = if matches!(&a["walls"], J::String(s) if s.trim().eq_ignore_ascii_case("exterior"))
            {
                "no wall of that level has the WallRole property exterior; give wall refs or walls \"all\""
            } else {
                "that level has no walls"
            };
            return Err(CmdError::wire(ErrorCode::NoEffect, why));
        }
        let todo = crate::tools::structx::walls_without_strip(&c.ed, &walls);
        let (w0, d0) = crate::tools::structx::default_strip();
        BuildStep::Strip {
            walls: todo,
            width: positive(a, "width", "metres", w0)?,
            depth: positive(a, "depth", "metres", d0)?,
        }
    } else {
        let pts: Vec<ddc_geom::V2> = ring(a, "ring")?.into_iter().map(|p| v2(p.0, p.1)).collect();
        let edge = (
            not_negative(a, "edge_width", 0.0)?,
            not_negative(a, "edge_depth", 0.0)?,
        );
        BuildStep::Raft(crate::tools::structx::raft_spec(
            level,
            &pts,
            positive(a, "thickness", "metres", 0.3)?,
            edge,
            signed(a, "top_offset", "metres", 0.0)?,
        ))
    };
    plan(c, a, cx, step)
}

/// A size of zero or more metres (0: none), or `default` when left out.
fn not_negative(a: &J, k: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v)
            .filter(|x| *x >= 0.0)
            .ok_or_else(|| bad(k, "needs a number of metres, 0 for none")),
    }
}
