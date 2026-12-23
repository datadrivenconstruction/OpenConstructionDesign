// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The layout as the draft keeps it: the computed steps beside a print of what they were
//! computed from. A replay of the draft runs the steps again; a building that changed makes the
//! item out of date, and only the person's "lay out again" computes it anew.

use super::super::conflict::Conflict;
use super::super::exec;
use super::super::plan::PlanItem;
use super::*;
use crate::ai::mep_plan::MepOp;
use crate::ai::plan::PlanOp;
use crate::jobs::Progress;
use rusqlite::{types::ValueRef, Connection};
use std::hash::{Hash, Hasher};

/// Start of the conflict of an item whose building changed; the card says it in its own words.
pub const OUT_OF_DATE: &str = "layout out of date";

pub fn is_out_of_date(conflict: &str) -> bool {
    conflict.starts_with(OUT_OF_DATE)
}

fn out_of_date() -> PlanError {
    PlanError(format!(
        "{OUT_OF_DATE}: the building changed since it was computed; the person lays it out again on the card"
    ))
}

/// The op of one item; `report` is filled each time the layout is computed.
#[derive(Clone)]
pub struct Layout {
    pub spec: Spec,
    pub report: Arc<Mutex<Report>>,
    kept: Arc<Mutex<Kept>>,
}

#[derive(Default)]
struct Kept {
    laid: Option<Laid>,
    /// The person asked for a new layout: its reporter, whose Cancel stops that layout alone.
    again: Option<Arc<Progress>>,
    /// The end of the first layout; the person's own has none.
    end: Option<End>,
    times: usize,
}

#[derive(Clone)]
struct Laid {
    inputs: u64,
    steps: Arc<Vec<ModelStep>>,
}

impl std::fmt::Debug for Layout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Layout")
            .field("spec", &self.spec)
            .finish_non_exhaustive()
    }
}

impl Layout {
    pub fn new(spec: Spec) -> Self {
        Layout {
            spec,
            report: Default::default(),
            kept: Default::default(),
        }
    }

    /// The first compile routes up to `end`.
    pub fn ending(self, end: End) -> Self {
        self.kept().end = Some(end);
        self
    }

    /// The next compile computes a layout whose building changed, reporting to `p`.
    pub fn again(&self, p: Arc<Progress>) {
        self.kept().again = Some(p);
    }

    /// How often the layout was computed; replays of the kept steps do not count.
    pub fn times(&self) -> usize {
        self.kept().times
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The layout of an item, if it is one.
pub fn layout_of(op: &PlanOp) -> Option<&Layout> {
    match op {
        PlanOp::Mep(MepOp::Layout(l)) => Some(&**l),
        _ => None,
    }
}

/// `hit` without the layouts and what was hit through them alone: a layout compares its own
/// inputs when the draft is replayed, so a change it does not read leaves it as it is.
pub fn without_layouts(items: &[PlanItem], hit: Vec<(u32, Conflict)>) -> Vec<(u32, Conflict)> {
    let mut own: HashSet<u32> = items
        .iter()
        .filter(|i| layout_of(&i.op).is_some())
        .map(|i| i.id)
        .collect();
    let mut left = vec![];
    for (id, c) in hit {
        match c.via {
            None if !own.contains(&id) => left.push((id, c)),
            Some(d) if !own.contains(&d) => left.push((id, c)),
            _ => {
                own.insert(id);
            }
        }
    }
    left
}

pub fn compile(
    cx: &mut CompileCx<'_>,
    op: &Layout,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    cx.ed.model.settle_derived()?;
    cx.ed.model.hold_derived();
    let b = read(&cx.ed.model)?;
    let inputs = inputs(&cx.ed.model, &b, &op.spec)?;
    let (laid, again, end) = {
        let mut k = op.kept();
        (k.laid.clone(), k.again.take(), k.end.take())
    };
    let p = match (laid, again) {
        (Some(l), _) if l.inputs == inputs => return replay(cx, &l.steps, out),
        (Some(_), None) => return Err(out_of_date()),
        (_, again) => again,
    };
    let from = out.len();
    match p {
        Some(p) => {
            // the token of this layout alone: after a Cancel the other items still compile
            let tok = p.token();
            let res = ddc_geom::cancel::scope(&tok, || {
                with_live(Some(p), || lay::compile(cx, op, b, out, End::Never))
            });
            if res.is_err() && tok.is_cancelled() {
                return Err(out_of_date());
            }
            res?;
        }
        None => lay::compile(cx, op, b, out, end.unwrap_or(End::Never))?,
    }
    let mut k = op.kept();
    k.times += 1;
    k.laid = Some(Laid {
        inputs,
        steps: Arc::new(out[from..].to_vec()),
    });
    Ok(())
}

/// The kept steps on the copy: everything a step names is among the inputs, so the same inputs
/// give the same ids.
fn replay(
    cx: &mut CompileCx<'_>,
    steps: &[ModelStep],
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    for s in steps {
        exec::exec(&mut cx.ed.model, s).map_err(|_| out_of_date())?;
        cx.declared.extend(exec::created_keys(s));
        out.push(s.clone());
    }
    Ok(())
}

/// What a layout reads of the building besides its rooms and their loads: table, columns that
/// change nothing here, and the rows that count.
const READ: [(&str, &[&str], &str); 34] = [
    ("level", &["name"], ""),
    ("wall", &[], ""),
    (
        "wall_type_layer",
        &[],
        "WHERE wtype IN (SELECT wtype FROM wall)",
    ),
    ("wall_attach", &[], ""),
    ("opening", &[], ""),
    ("slab", &[], ""),
    ("slab_vertex", &[], ""),
    (
        "slab_type_layer",
        &[],
        "WHERE stype IN (SELECT stype FROM slab UNION SELECT stype FROM ceiling)",
    ),
    ("ceiling", &[], ""),
    ("ceiling_vertex", &[], ""),
    ("roof", &[], ""),
    ("roof_vertex", &[], ""),
    ("room_sep", &[], ""),
    ("curtain_wall", &["name"], ""),
    ("shaft", &[], ""),
    ("shaft_vertex", &[], ""),
    ("stair", &[], ""),
    ("ramp", &[], ""),
    ("col", &[], ""),
    ("beam", &[], ""),
    ("brace", &[], ""),
    ("member_type", &["name"], ""),
    ("grid", &["name"], ""),
    ("comp", &[], ""),
    ("comp_type", &[], "WHERE id IN (SELECT ctype FROM comp)"),
    (
        "comp_family",
        &[],
        "WHERE id IN (SELECT t.family FROM comp_type t JOIN comp c ON c.ctype=t.id)",
    ),
    ("mep_system", &["color"], ""),
    ("mep_run", &[], ""),
    ("mep_port", &[], ""),
    ("elec_circuit", &[], ""),
    ("elec_circuit_dev", &[], ""),
    ("toposolid", &["name"], ""),
    ("topo_point", &[], ""),
    ("meta", &[], "WHERE key='elec_standard'"),
];

/// The content of everything the layout depends on, as one number.
fn inputs(m: &Model, b: &Building, spec: &Spec) -> Result<u64, PlanError> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&spec.systems, &spec.plant, format!("{:?}", spec.shaft)).hash(&mut h);
    for r in &b.rooms {
        (r.level, r.conditioned, &r.kinds).hash(&mut h);
        // a load summed in another order differs in its last digits
        format!(
            "{:.4?} {:.4?} {:.3} {:.3?} {:.3} {:.2} {:.2}",
            r.area.outer, r.area.holes, r.area.area, r.area.height, r.air, r.heat, r.cool
        )
        .hash(&mut h);
        if spec.plant.is_some() {
            r.area.label.hash(&mut h);
        }
    }
    for (table, skip, only) in READ {
        (table, rows_hash(m.sql(), table, skip, only)?).hash(&mut h);
    }
    Ok(h.finish())
}

/// Order free: the rows of a table are a set.
fn rows_hash(db: &Connection, table: &str, skip: &[&str], only: &str) -> Result<u64, PlanError> {
    let mut st = db.prepare(&format!("SELECT * FROM \"{table}\" {only}"))?;
    let cols: Vec<usize> = st
        .column_names()
        .enumerate()
        .filter(|(_, n)| !skip.contains(n))
        .map(|(i, _)| i)
        .collect();
    let mut sum = 0u64;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for i in &cols {
            match r.get_ref(*i)? {
                ValueRef::Null => 0u8.hash(&mut h),
                ValueRef::Integer(v) => (1u8, v).hash(&mut h),
                ValueRef::Real(v) => (2u8, v.to_bits()).hash(&mut h),
                ValueRef::Text(v) | ValueRef::Blob(v) => (3u8, v).hash(&mut h),
            }
        }
        sum = sum.wrapping_add(h.finish());
    }
    Ok(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(m: &Model) -> u64 {
        let b = Building {
            levels: vec![],
            rooms: vec![],
            guessed: true,
        };
        inputs(m, &b, &Spec::default()).unwrap()
    }

    #[test]
    fn only_what_a_layout_reads_changes_its_print() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let wt = m
            .add_wall_type(
                "W",
                &[ddc_model::LayerSpec {
                    material: "Concrete".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let first = print(&m);
        assert_eq!(first, print(&m), "the same model gives the same print");
        m.sql()
            .execute("UPDATE level SET name='Ground' WHERE id=?1", [l])
            .unwrap();
        assert_eq!(first, print(&m), "a name is not an input");
        let (a, b) = ((0.0, 0.0), (5.0, 0.0));
        m.add_wall(&ddc_model::WallSpec {
            a,
            b,
            level: l,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
        let walled = print(&m);
        assert_ne!(first, walled, "a wall is an input");
        m.sql()
            .execute("UPDATE level SET elevation=0.5 WHERE id=?1", [l])
            .unwrap();
        assert_ne!(walled, print(&m), "a storey height is an input");
    }
}
