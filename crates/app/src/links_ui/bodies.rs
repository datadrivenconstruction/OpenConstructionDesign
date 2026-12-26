// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Bodies of every element of a project, from the builders of its own 3D view: what a link brings
//! and what the link clash check compares it with. An element kind with a scene provider arrives
//! by itself; one that must not is named in [`NO_BODY`].

use std::collections::{BTreeMap, HashMap};

use ddc_geom::component::Lod;
use ddc_geom::mesh::Mesh;
use ddc_model::links::Body;
use ddc_model::{Error, MepPart, Model};

use super::derive::append;
use crate::edit3d::pick::{Cat, Target};
use crate::edit3d::scene3d;
use crate::editor::{Editor, Sel};
use crate::scene_ids::{
    EXT_FREEFORM, EXT_MASS, EXT_PANEL_SYSTEM, EXT_ROOF_EDGE, EXT_SOLID, EXT_STRUCT_REST,
    EXT_SURFACE_SHELL, EXT_TOPO,
};

/// Scene providers whose parts are no bodies of an element, with the element table: spaces and
/// openings, datums, and what a view shows only when it is switched on.
pub const NO_BODY: [(&str, &str); 9] = [
    ("room", "room"),
    ("room_pad", "room"),
    ("room_sep", "room_sep"),
    ("zone", "zone"),
    ("shaft", "shaft"),
    ("grid", "grid"),
    ("ref_plane", "ref_plane"),
    ("rebar", "rebar_set"),
    ("analytical", "analytical_adj"),
];

/// One element, or the filler of a wall joint (`target` is None).
pub struct Item {
    pub kind: &'static str,
    pub target: Option<Target>,
    pub level: i64,
    /// World coordinates.
    pub body: Body,
}

impl Item {
    /// What the clash list selects.
    pub fn sel(&self) -> Option<Sel> {
        let t = self.target?;
        t.sel().or(match t.cat {
            Cat::Ext(c) => Some(Sel::Ext(c, t.id)),
            _ => None,
        })
    }
}

/// Element kind of a 3D category: its table, or a name for bodies outside the element families.
pub fn kind_of(c: Cat) -> Option<&'static str> {
    crate::elem::of_cat(c).map(|f| f.table).or(match c {
        Cat::Ext(EXT_FREEFORM) => Some("freeform"),
        Cat::Ext(EXT_PANEL_SYSTEM) => Some("panel_system"),
        Cat::Ext(EXT_SURFACE_SHELL) => Some("shell_elem"),
        Cat::Ext(EXT_ROOF_EDGE) => Some("roof_edge"),
        Cat::Ext(EXT_STRUCT_REST) => Some("struct_rest"),
        _ => None,
    })
}

/// Catalog key of a kind's name.
pub fn label_key(kind: &str) -> String {
    match kind {
        "wall" | "opening" | "curtain_wall" | "slab" | "room" | "mesh" | "join"
        | "panel_system" | "shell_elem" | "struct_rest" => format!("links.kind.{kind}"),
        "freeform" => "name.mass.freeform".into(),
        "roof_edge" => "cmd.arch.roof_edges.short".into(),
        k if crate::elem::by_table(k).is_some() => format!("elem.{k}.one"),
        _ => "links.kind.mesh".into(),
    }
}

/// Kinds left out of the link clash check: every foundation stands in the ground.
pub fn clashes(kind: &str) -> bool {
    !matches!(kind, "join" | "toposolid")
}

#[derive(Default)]
struct Out {
    items: Vec<Item>,
    /// The filler of a level has no target: one item a level.
    at: HashMap<(Option<Target>, i64), usize>,
}

impl Out {
    fn body(&mut self, kind: &'static str, target: Option<Target>, level: i64) -> &mut Body {
        let key = (target, if target.is_some() { 0 } else { level });
        let items = &mut self.items;
        let i = *self.at.entry(key).or_insert_with(|| {
            items.push(Item { kind, target, level, body: Body::default() });
            items.len() - 1
        });
        &mut self.items[i].body
    }

    fn put(&mut self, cat: Cat, id: i64, level: i64, body: Body) {
        if !body.tri.is_empty() {
            let kind = kind_of(cat).unwrap_or("mesh");
            join(self.body(kind, Some(Target::new(cat, id)), level), body);
        }
    }
}

/// Adds a body to another.
pub fn join(b: &mut Body, more: Body) {
    let n = b.pos.len() as u32;
    b.pos.extend(more.pos);
    b.tri.extend(more.tri.iter().map(|t| t.map(|i| i + n)));
}

fn add(b: &mut Body, m: &Mesh, at: &dyn Fn([f64; 3]) -> [f64; 3], turn: bool) {
    let n = b.pos.len() as u32;
    b.pos.extend(m.positions.iter().map(|p| at([p.x, p.y, p.z])));
    let (y, z) = if turn { (2, 1) } else { (1, 2) };
    b.tri.extend(m.triangles.iter().map(|t| [t[0] + n, t[y] + n, t[z] + n]));
}

/// Steps after the levels: masses, terrain, runs, components, imported bodies.
pub const PARTS: u64 = 5;

/// Bodies of all elements of `ed`'s project. `step` gets (done, total, level name) before each
/// part of the work; false stops it with an error.
pub fn collect(ed: &mut Editor, step: &mut dyn FnMut(u64, u64, &str) -> bool) -> Result<Vec<Item>, Error> {
    scene3d::connect();
    let providers = std::mem::replace(&mut ed.scene_providers, true);
    ed.underlay_on = false;
    let out = walk(ed, step);
    ed.scene_providers = providers;
    out
}

fn walk(ed: &mut Editor, step: &mut dyn FnMut(u64, u64, &str) -> bool) -> Result<Vec<Item>, Error> {
    ed.reload()?;
    let levels = ed.levels();
    let home = levels.first().map_or(ed.level, |l| l.0);
    let total = levels.len() as u64 + PARTS;
    let mut go = |i: usize, name: &str| match step(i as u64, total, name) {
        true => Ok(()),
        false => Err(Error::Invalid(crate::jobs::CANCELLED.into())),
    };
    let mut out = Out::default();
    for (i, (lv, name, _)) in levels.iter().enumerate() {
        go(i, name)?;
        ed.level = *lv;
        {
            let _t = ddc_model::perf::span("W reload");
            ed.reload()?;
        }
        let t1 = ddc_model::perf::span("W drawn and own ids");
        let z = ed.elevation;
        // families fill their openings below, as in the 3D view
        for m in ed.scene_drawn().meshes {
            let t = ed.sel_of_element(m.element).and_then(Target::from_sel);
            let kind = t.map_or("join", |t| kind_of(t.cat).unwrap_or("mesh"));
            if NO_BODY.iter().any(|n| n.1 == kind) {
                continue;
            }
            append(out.body(kind, t, *lv), &m, z);
        }
        drop(t1);
        let t2 = ddc_model::perf::span("W providers");
        let mut parts = vec![];
        scene3d::each(|p| {
            // imported bodies come from their table below, exact and with those of no level
            if p.pick_only() || p.key() == "mesh" || NO_BODY.iter().any(|n| n.0 == p.key()) {
                return;
            }
            let _t = ddc_model::perf::span(p.key());
            let own = p.parts(ed, *lv).into_iter().map(|q| (kind_of(q.target.cat).unwrap_or(p.key()), q));
            parts.extend(own);
        });
        // providers come in the order they were connected: a link must load the same every time
        drop(t2);
        parts.sort_by_key(|(k, q)| (*k, q.target));
        for (kind, q) in parts {
            let void = q.target.cat == Cat::Ext(EXT_SOLID) && q.tag == crate::solid_scene::TAG_VOID;
            if void || q.is_empty() {
                continue;
            }
            let b = out.body(kind, Some(q.target), *lv);
            let n = b.pos.len() as u32;
            b.pos.extend(q.pos.iter().map(|p| [p.x as f64, p.y as f64, p.z as f64 + z]));
            b.tri.extend(q.tris.iter().map(|t| t.map(|i| i + n)));
        }
    }
    let _t = ddc_model::perf::span("W model wide");
    model_wide(&ed.model, home, &mut out, &mut |k| go(levels.len() + k, ""))?;
    Ok(out.items)
}

/// Rows of `table` with their level.
fn levels_of(m: &Model, table: &str) -> Result<HashMap<i64, i64>, Error> {
    let mut st = m.sql().prepare(&format!("SELECT id, level FROM {table} WHERE level IS NOT NULL"))?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What the 3D view draws for all levels at once: masses, terrain, runs with their fittings and
/// insulation, components, imported bodies. `home` is the level of what has none; `go` is called
/// before each of the [`PARTS`].
fn model_wide(m: &Model, home: i64, out: &mut Out, go: &mut dyn FnMut(usize) -> Result<(), Error>) -> Result<(), Error> {
    let level = |of: &HashMap<i64, i64>, id: i64| of.get(&id).copied().unwrap_or(home);
    go(0)?;
    let mut masses = vec![];
    crate::mass_tools::scene_meshes(m, 0.0, &mut masses);
    let of = levels_of(m, "mass")?;
    for x in &masses {
        if let Some(id) = crate::mass_tools::mass_of_element(m, x.element) {
            append(out.body("mass", Some(Target::new(Cat::Ext(EXT_MASS), id)), level(&of, id)), x, 0.0);
        }
    }
    go(1)?;
    for (id, _) in m.toposolids()? {
        let mut b = Body::default();
        for pc in m.topo_pieces_shared(id)?.iter() {
            add(&mut b, &pc.mesh, &|p| p, false);
        }
        out.put(Cat::Ext(EXT_TOPO), id, home, b);
    }
    go(2)?;
    let mut runs: BTreeMap<i64, Body> = BTreeMap::new();
    for b in m.mep_bodies(None)?.iter().filter(|b| b.part != MepPart::Lining) {
        add(runs.entry(b.run).or_default(), &b.mesh, &|p| p, false);
    }
    let of = levels_of(m, "mep_run")?;
    for (id, b) in runs {
        out.put(Cat::Mep, id, level(&of, id), b);
    }
    go(3)?;
    let of = levels_of(m, "comp")?;
    let cs = m.component_scene_plants(crate::view_gfx_ui::lod_3d(m), Lod::Coarse, None)?;
    for i in &cs.instances {
        let mut b = Body::default();
        add(&mut b, &cs.meshes[i.mesh], &|p| i.apply(p.into()).into(), i.placement.mirror);
        out.put(Cat::Comp, i.id, level(&of, i.id), b);
    }
    go(4)?;
    let of = levels_of(m, "mesh")?;
    for (id, b) in table_meshes(m)? {
        out.put(Cat::Mesh, id, level(&of, id), b);
    }
    Ok(())
}

/// Meshes of the `mesh` table (bridge import): f64 xyz LE in world coordinates, u32 LE indices.
fn table_meshes(m: &Model) -> Result<Vec<(i64, Body)>, Error> {
    let mut st = m
        .sql()
        .prepare("SELECT id, positions, indices FROM mesh ORDER BY id")?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, Vec<u8>>(2)?,
        ))
    })?;
    let mut out = vec![];
    for row in rows {
        let (id, pb, ib) = row?;
        let f = |c: &[u8]| f64::from_le_bytes(c.try_into().unwrap_or([0; 8]));
        let pos: Vec<[f64; 3]> = pb
            .chunks_exact(24)
            .map(|c| [f(&c[0..8]), f(&c[8..16]), f(&c[16..24])])
            .collect();
        let idx: Vec<u32> = ib
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap_or([0; 4])))
            .collect();
        let n = pos.len() as u32;
        let tri: Vec<[u32; 3]> = idx
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]])
            .filter(|t| t.iter().all(|&i| i < n))
            .collect();
        if !tri.is_empty() {
            out.push((id, Body { pos, tri }));
        }
    }
    Ok(out)
}
