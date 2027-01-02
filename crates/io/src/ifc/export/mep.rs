// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Networks -> IfcDuctSegment / IfcPipeSegment / IfcCableCarrierSegment per run, one fitting
//! entity per network fitting, IfcDistributionPort at each run end (nested), IfcRelConnectsPorts
//! at shared ends and IfcDistributionSystem groups. Exact run data go to `DDC_MepRun`, so a
//! round trip is exact; fittings are derived and carry `DDC_MepFitting` only. Connected component
//! ports are nested in the component and carry `DDC_MepPort`, which says what of a port was set by hand.

use std::collections::BTreeMap;

use ddc_geom::component::PortSide;
use ddc_geom::mep::{merge, sweep, FittingKind, Piece};
use ddc_geom::mesh::Mesh;
use ddc_model::{points_text, MepDomain, MepNetwork, MepShape, Model, WorldPort};

use super::{list, r, real, reals, s, text, Ctx, Geo, NONE};

/// Ports per run end and system members, filled level by level.
#[derive(Default)]
pub(super) struct MepOut {
    pub ports: BTreeMap<(i64, u8), u32>,
    pub members: BTreeMap<i64, Vec<u32>>,
    /// Exported component entities, filled by `components`.
    pub comps: BTreeMap<i64, u32>,
    /// Connected device ports waiting for their component's level.
    pub devices: Vec<DevicePort>,
    pub comp_ports: BTreeMap<(i64, String), u32>,
    /// Exported cable pieces by circuit, filled by `cables`.
    pub cables: BTreeMap<i64, Vec<u32>>,
    /// Fitting port -> what it joins: a run end, or (port, run) made on the body of a segment.
    pub joins: Vec<(u32, Result<(i64, u8), (u32, i64)>)>,
    /// Segment entity of each run, of every level.
    pub segments: BTreeMap<i64, u32>,
    /// Network nodes whose runs join through their fitting.
    pub fitted: std::collections::BTreeSet<usize>,
}

/// A connector of a placed component; `system` when a stored link or a touching run joins it
/// to a network.
pub(super) struct DevicePort {
    key: i64,
    port: WorldPort,
    /// Name people see for the connector.
    shown: String,
    system: Option<i64>,
    flow: f64,
    /// What of the port is stored with it: its system, its flow.
    set: &'static str,
}

pub(super) fn device_ports(model: &Model, net: &MepNetwork) -> Result<Vec<DevicePort>, String> {
    let e = |x: ddc_model::Error| x.to_string();
    let links = model.mep_port_links(None).map_err(e)?;
    let mut touching: BTreeMap<(i64, String), i64> = BTreeMap::new();
    for n in &net.nodes {
        if let (Some(p), Some(a)) = (&n.port, n.arms.first()) {
            touching.insert(p.clone(), model.mep_run(a.0).map_err(e)?.system);
        }
    }
    let mut families: BTreeMap<i64, ddc_geom::component::Family> = BTreeMap::new();
    let mut seen: BTreeMap<i64, i64> = BTreeMap::new();
    let mut out = vec![];
    for port in model.component_ports(None).map_err(e)? {
        let n = seen.entry(port.comp).or_insert(0);
        let key = port.comp * 1000 + *n;
        *n += 1;
        let stored = links.iter().find(|l| l.comp == port.comp && l.connector == port.name);
        let set = match stored.map(|l| (l.system.is_some(), l.flow.is_some())) {
            Some((true, true)) => "system flow",
            Some((true, false)) => "system",
            Some((false, true)) => "flow",
            _ => "",
        };
        let system = stored
            .and_then(|l| l.system)
            .or_else(|| touching.get(&(port.comp, port.name.clone())).copied());
        let flow = model.mep_port_flow(port.comp, &port.name).map_err(e)?;
        let ctype = model.component(port.comp).map_err(e)?.ctype;
        if let std::collections::btree_map::Entry::Vacant(v) = families.entry(ctype) {
            v.insert(model.component_built(port.comp, ddc_model::Lod::Coarse).map_err(e)?.0);
        }
        let shown = families[&ctype].label(&port.name).to_string();
        out.push(DevicePort { key, port, shown, system, flow, set });
    }
    Ok(out)
}

/// Ports of components exported so far: nested in the component, listed in its system.
pub(super) fn devices(
    c: &mut Ctx,
    model: &Model,
    elev: f64,
    g: &Geo,
    st: &mut MepOut,
) -> Result<(), String> {
    if st.devices.is_empty() {
        return Ok(());
    }
    let systems: BTreeMap<i64, ddc_model::MepSystem> = model
        .mep_systems()
        .map_err(|x| x.to_string())?
        .into_iter()
        .map(|s| (s.id, s))
        .collect();
    let mut nested: BTreeMap<i64, Vec<u32>> = BTreeMap::new();
    let mut later = vec![];
    for d in std::mem::take(&mut st.devices) {
        let Some(&ent) = st.comps.get(&d.port.comp) else {
            later.push(d);
            continue;
        };
        let sys = d.system.and_then(|s| systems.get(&s));
        let kind = sys.map(|s| s.kind).or(d.port.system);
        let way = match d.port.side {
            Some(PortSide::Inlet) => ".SINK.",
            Some(PortSide::Outlet) => ".SOURCE.",
            None => ".SOURCEANDSINK.",
        };
        let (x, y, z) = d.port.at;
        let pp = c.point3(x, y, z - elev);
        let pax = outward(c, pp, d.port.dir);
        let ppl = c.placement(Some(g.storey_pl), pax);
        let port = c.rooted(
            "IFCDISTRIBUTIONPORT",
            "mep-dev-port",
            d.key,
            &format!("{}:{}", d.port.comp, d.port.name),
            &[
                s(NONE),
                r(ppl),
                s(NONE),
                s(way),
                s(&format!(".{}.", port_type(d.port.domain))),
                s(&format!(".{}.", kind.map_or("NOTDEFINED", |k| k.ifc()))),
            ],
        );
        let label = |v: &str| format!("IFCLABEL({})", text(v));
        let mut own = vec![("Connector", label(&d.port.name))];
        if d.shown != d.port.name {
            own.push(("Label", label(&d.shown)));
        }
        if let Some(sys) = sys {
            own.push(("System", label(&sys.name)));
            own.push(("SystemKind", label(sys.kind.name())));
        }
        if let Some(k) = d.port.system {
            own.push(("Medium", label(k.name())));
        }
        own.push(("Flow", format!("IFCREAL({})", real(if d.flow.is_finite() { d.flow } else { 0.0 }))));
        own.push(("Set", label(d.set)));
        pset(c, "mep-dev-pset", d.key, "DDC_MepPort", port, own);
        port_size(c, d.key, port, &d.port);
        st.comp_ports
            .insert((d.port.comp, d.port.name.clone()), port);
        nested.entry(d.port.comp).or_default().push(port);
        if let Some(sys) = sys {
            let members = st.members.entry(sys.id).or_default();
            if !members.contains(&ent) {
                members.push(ent);
            }
        }
    }
    st.devices = later;
    for (comp, ports) in nested {
        let ent = st.comps[&comp];
        own_ports(c, "mep-dev-nest", comp, ent, &ports);
    }
    Ok(())
}

/// The ports `ports` of element `ent`: nested in it, in IFC2X3 connected to it one by one.
fn own_ports(c: &mut Ctx, kind: &str, id: i64, ent: u32, ports: &[u32]) {
    if !super::adv::legacy() {
        c.rel("IFCRELNESTS", kind, id, &[r(ent), list(ports)]);
        return;
    }
    for (k, p) in ports.iter().enumerate() {
        c.rel("IFCRELCONNECTSPORTTOELEMENT", &format!("{kind}-{k}"), id, &[r(*p), r(ent)]);
    }
}

/// Placement axes of a port at `p`: z points out of the device.
fn outward(c: &mut Ctx, p: u32, dir: (f64, f64, f64)) -> u32 {
    let l = (dir.0 * dir.0 + dir.1 * dir.1 + dir.2 * dir.2).sqrt();
    if !(l.is_finite() && l > 1e-9) {
        return c.axis3(p, None);
    }
    let tidy = |v: f64| (v / l * 1e9).round() / 1e9 + 0.0;
    let z = [tidy(dir.0), tidy(dir.1), tidy(dir.2)];
    if z[2] >= 1.0 {
        return c.axis3(p, None);
    }
    // x level; for a port that looks straight down any level x does
    let flat = (z[0] * z[0] + z[1] * z[1]).sqrt();
    let x = if flat > 1e-6 { [-z[1] / flat, z[0] / flat, 0.0] } else { [1.0, 0.0, 0.0] };
    let dz = c.s.add("IFCDIRECTION", &[reals(&z)]);
    let dx = c.s.add("IFCDIRECTION", &[reals(&x)]);
    c.s.add("IFCAXIS2PLACEMENT3D", &[r(p), r(dz), r(dx)])
}

/// Nominal size of a connector in the property set the schema has for its kind of port.
fn port_size(c: &mut Ctx, key: i64, port: u32, p: &WorldPort) {
    let ok = |v: f64| v.is_finite() && v > 0.0;
    if !ok(p.size) {
        return;
    }
    let metres = |v: f64| format!("IFCPOSITIVELENGTHMEASURE({})", real(v));
    let (set, fields) = match (p.domain, p.height.filter(|h| ok(*h))) {
        (MepDomain::Pipe, _) => ("Pset_DistributionPortTypePipe", vec![("NominalDiameter", metres(p.size))]),
        (MepDomain::Duct, None) => ("Pset_DistributionPortTypeDuct", vec![("NominalWidth", metres(p.size))]),
        (MepDomain::Duct, Some(h)) => (
            "Pset_DistributionPortTypeDuct",
            vec![("NominalWidth", metres(p.size)), ("NominalHeight", metres(h))],
        ),
        (_, None) => ("DDC_PortSize", vec![("NominalWidth", metres(p.size))]),
        (_, Some(h)) => ("DDC_PortSize", vec![("NominalWidth", metres(p.size)), ("NominalHeight", metres(h))]),
    };
    pset(c, "mep-dev-size", key, set, port, fields);
}

/// Diameter of a round section, the larger side of any other.
fn diameter(s: MepShape) -> f64 {
    match s {
        MepShape::Round { d } => d,
        MepShape::Rect { w, h } | MepShape::Oval { w, h } => w.max(h),
    }
}

fn segment_class(d: MepDomain) -> (&'static str, &'static str) {
    match d {
        MepDomain::Duct => ("IFCDUCTSEGMENT", "RIGIDSEGMENT"),
        MepDomain::Pipe => ("IFCPIPESEGMENT", "RIGIDSEGMENT"),
        MepDomain::CableTray => ("IFCCABLECARRIERSEGMENT", "CABLETRAYSEGMENT"),
        MepDomain::Conduit => ("IFCCABLECARRIERSEGMENT", "CONDUITSEGMENT"),
    }
}

fn fitting_class(d: MepDomain, k: &FittingKind) -> (&'static str, &'static str) {
    match d {
        MepDomain::Duct => ("IFCDUCTFITTING", k.ifc()),
        MepDomain::Pipe => ("IFCPIPEFITTING", k.ifc()),
        _ => (
            "IFCCABLECARRIERFITTING",
            match k {
                FittingKind::Elbow => "BEND",
                FittingKind::Tee => "TEE",
                FittingKind::Cross => "CROSS",
                FittingKind::Transition => "REDUCER",
                FittingKind::Cap => "NOTDEFINED",
            },
        ),
    }
}

fn port_type(d: MepDomain) -> &'static str {
    match d {
        MepDomain::Duct => "DUCT",
        MepDomain::Pipe => "PIPE",
        _ => "CABLECARRIER",
    }
}

/// The triangles whose three vertices are finite: a NaN or infinite coordinate written as
/// `NaN` makes the whole file unreadable (STEP has no such number), so such a piece of a
/// swept run or a fitting is left out instead.
pub(crate) fn finite_part(m: &Mesh) -> Mesh {
    let ok = |i: u32| {
        let p = m.positions[i as usize];
        p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
    };
    if m.positions.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return m.clone();
    }
    let mut at = vec![u32::MAX; m.positions.len()];
    let mut out = Mesh::default();
    for (k, t) in m.triangles.iter().enumerate() {
        if !t.iter().all(|&i| ok(i)) {
            continue;
        }
        let mut n = [0u32; 3];
        for (j, &i) in t.iter().enumerate() {
            if at[i as usize] == u32::MAX {
                at[i as usize] = out.positions.len() as u32;
                out.positions.push(m.positions[i as usize]);
            }
            n[j] = at[i as usize];
        }
        out.triangles.push(n);
        out.face_of.push(m.face_of.get(k).copied().unwrap_or(0));
    }
    out
}

pub(crate) fn body(c: &mut Ctx, g: &Geo, m: &Mesh, elev: f64) -> u32 {
    let m = &finite_part(m);
    let fs = super::adv::face_set(c, &m.positions, &m.triangles, elev);
    let rep = c.s.add(
        "IFCSHAPEREPRESENTATION",
        &[
            r(g.body_ctx),
            text("Body"),
            text("Tessellation"),
            list(&[fs]),
        ],
    );
    c.s.add(
        "IFCPRODUCTDEFINITIONSHAPE",
        &[s(NONE), s(NONE), list(&[rep])],
    )
}

pub(super) fn pset(
    c: &mut Ctx,
    kind: &str,
    id: i64,
    name: &str,
    ent: u32,
    fields: Vec<(&str, String)>,
) {
    let props: Vec<u32> = fields
        .into_iter()
        .map(|(n, v)| {
            c.s.add("IFCPROPERTYSINGLEVALUE", &[text(n), s(NONE), v, s(NONE)])
        })
        .collect();
    let set = c.rooted("IFCPROPERTYSET", kind, id, name, &[list(&props)]);
    c.rel(
        "IFCRELDEFINESBYPROPERTIES",
        &format!("{kind}-rel"),
        id,
        &[list(&[ent]), r(set)],
    );
}

/// Runs of `level` and the fittings whose first run is on it.
#[allow(clippy::too_many_arguments)]
pub(super) fn runs(
    c: &mut Ctx,
    model: &Model,
    net: &MepNetwork,
    level: i64,
    elev: f64,
    g: &Geo,
    st: &mut MepOut,
    elems: &mut Vec<u32>,
) -> Result<(), String> {
    let e = |x: ddc_model::Error| x.to_string();
    let systems: BTreeMap<i64, ddc_model::MepSystem> = model
        .mep_systems()
        .map_err(e)?
        .into_iter()
        .map(|s| (s.id, s))
        .collect();
    let label = |v: &str| format!("IFCLABEL({})", text(v));
    let ftext = |v: &str| format!("IFCTEXT({})", text(v));
    let mut shared = None;
    let mut on_level = BTreeMap::new();
    for id in model.mep_runs(None).map_err(e)? {
        let spec = model.mep_run(id).map_err(e)?;
        if spec.level != level {
            continue;
        }
        let sys = &systems[&spec.system];
        let meshes: Vec<Mesh> = net
            .pieces
            .iter()
            .filter(|p| p.0 == id && matches!(p.1, Piece::Straight { .. }))
            .map(|p| sweep(p.2.envelope(), &p.1.samples(8), 24))
            .collect();
        let pds = body(c, g, &merge(&meshes), elev);
        let (class, pre) = segment_class(spec.section.domain);
        let size = spec.size_label();
        let pl = c.shared_origin(&mut shared, g.storey_pl);
        let ent = c.rooted(
            class,
            "mep-run",
            id,
            &format!("{}:{size}", sys.name),
            &[text(&size), r(pl), r(pds), s(NONE), s(&format!(".{pre}."))],
        );
        let (shape, w, h) = match spec.section.shape {
            MepShape::Round { d } => ("round", d, d),
            MepShape::Rect { w, h } => ("rect", w, h),
            MepShape::Oval { w, h } => ("oval", w, h),
        };
        let num = |v: f64| label(&format!("{v:?}"));
        let sec = spec.section;
        // an end left open: without it the next import joins it with an elbow
        let open: Option<String> = model
            .sql()
            .query_row(
                "SELECT CAST(value AS TEXT) FROM prop WHERE kind='mep_run' AND ref=?1 AND key=?2",
                rusqlite::params![id, ddc_model::OPEN_JOINT],
                |r| r.get(0),
            )
            .ok();
        let mut fields = vec![
                ("System", label(&sys.name)),
                ("SystemKind", label(sys.kind.name())),
                ("Domain", label(sec.domain.name())),
                ("Shape", label(shape)),
                ("Width", num(w)),
                ("Height", num(h)),
                ("Wall", num(sec.wall)),
                ("Insulation", num(sec.insulation)),
                ("Lining", num(sec.lining)),
                ("Material", label(spec.material.map_or("", |m| m.name()))),
                (
                    "DN",
                    label(&spec.dn.map_or(String::new(), |d| d.to_string())),
                ),
                (
                    "Bend",
                    label(&spec.bend.map_or(String::new(), |b| format!("{b:?}"))),
                ),
                ("Roll", label(&spec.roll.map_or(String::new(), |r| format!("{r:?}")))),
                ("Slope", num(spec.slope)),
                ("Points", ftext(&points_text(&spec.points))),
                (
                    "Caps",
                    label(&format!("{} {}", spec.caps.0 as u8, spec.caps.1 as u8)),
                ),
        ];
        if let Some(ends) = &open {
            fields.push(("OpenJoint", label(ends)));
        }
        pset(c, "mep-pset", id, "DDC_MepRun", ent, fields);
        let length: f64 = spec
            .points
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2) + (b.2 - a.2).powi(2)).sqrt()
            })
            .sum();
        if length.is_finite() && length > 0.0 {
            let (name, q) = match sec.domain {
                MepDomain::Duct | MepDomain::Pipe => (
                    if sec.domain == MepDomain::Duct {
                        "Qto_DuctSegmentBaseQuantities"
                    } else {
                        "Qto_PipeSegmentBaseQuantities"
                    },
                    vec![
                        ("Length", 0, length),
                        ("GrossCrossSectionArea", 1, sec.outer().area()),
                        ("NetCrossSectionArea", 1, sec.inner().area()),
                        ("OuterSurfaceArea", 1, sec.envelope().perimeter() * length),
                    ],
                ),
                _ => (
                    "Qto_CableCarrierSegmentBaseQuantities",
                    vec![("Length", 0, length)],
                ),
            };
            super::qto(c, g, "mep-qto", id, name, ent, &q);
        }
        let ident = |v: &str| format!("IFCIDENTIFIER({})", text(v));
        let metres = |v: f64| format!("IFCPOSITIVELENGTHMEASURE({})", real(v));
        match sec.domain {
            MepDomain::Pipe => {
                let outer = diameter(sec.outer());
                let nominal = spec.dn.map_or(outer, |d| d as f64 / 1000.0);
                pset(
                    c,
                    "mep-common",
                    id,
                    "Pset_PipeSegmentTypeCommon",
                    ent,
                    vec![
                        ("Reference", ident(&size)),
                        ("NominalDiameter", metres(nominal)),
                        ("InnerDiameter", metres(diameter(sec.inner()))),
                        ("OuterDiameter", metres(outer)),
                    ],
                );
            }
            MepDomain::Duct => pset(
                c,
                "mep-common",
                id,
                "Pset_DuctSegmentTypeCommon",
                ent,
                vec![("Reference", ident(&size))],
            ),
            _ => {}
        }
        // ports at run ends, nested in the segment
        let mut ports = vec![];
        for (end, p) in [
            (0u8, spec.points[0]),
            (1u8, *spec.points.last().expect("points")),
        ] {
            let pp = c.point3(p.0, p.1, p.2 - elev);
            let pax = c.axis3(pp, None);
            let ppl = c.placement(Some(g.storey_pl), pax);
            let port = c.child(
                "IFCDISTRIBUTIONPORT",
                "mep-port",
                id * 2 + end as i64,
                ("mep-run", id),
                &format!("{id}:{end}"),
                &[
                    s(NONE),
                    r(ppl),
                    s(NONE),
                    s(".SOURCEANDSINK."),
                    s(&format!(".{}.", port_type(sec.domain))),
                    s(&format!(".{}.", sys.kind.ifc())),
                ],
            );
            st.ports.insert((id, end), port);
            ports.push(port);
        }
        own_ports(c, "mep-nest", id, ent, &ports);
        st.segments.insert(id, ent);
        st.members.entry(spec.system).or_default().push(ent);
        on_level.insert(id, (spec.system, sec.domain));
        elems.push(ent);
    }
    for (i, f) in net.fittings.iter().enumerate() {
        let node = net.nodes.iter().position(|n| n.fitting.is_some() && n.at == f.at);
        let Some(&(sys, dom)) = on_level.get(&f.runs[0]) else {
            continue;
        };
        let Some((_, m)) = net.fitting_meshes.iter().find(|x| x.0 == i) else {
            continue;
        };
        let pds = body(c, g, m, elev);
        let (class, pre) = fitting_class(dom, &f.kind);
        let pl = c.shared_origin(&mut shared, g.storey_pl);
        let ent = c.child(
            class,
            "mep-fit",
            f.runs[0] * 1_000_000 + i as i64,
            ("mep-run", f.runs[0]),
            &format!("{} {}", f.kind.name(), f.size),
            &[
                text(&f.size),
                r(pl),
                r(pds),
                s(NONE),
                s(&format!(".{pre}.")),
            ],
        );
        pset(
            c,
            "mep-fit-pset",
            f.runs[0] * 1_000_000 + i as i64,
            "DDC_MepFitting",
            ent,
            vec![
                ("Kind", label(f.kind.name())),
                ("Size", label(&f.size)),
                (
                    "Length",
                    format!(
                        "IFCLENGTHMEASURE({})",
                        real(if f.qty.length.is_finite() { f.qty.length } else { 0.0 })
                    ),
                ),
            ],
        );
        // what the fitting joins: run ends at its node; a branch off a main and a bend inside a
        // run join the segment's body, on ports of their own
        let mut joins: Vec<Result<(i64, u8), i64>> = vec![];
        match node {
            Some(n) => {
                st.fitted.insert(n);
                for &(run, end) in &net.nodes[n].arms {
                    if end < 2 {
                        joins.push(Ok((run, end)));
                    } else {
                        joins.extend([Err(run), Err(run)]);
                    }
                }
            }
            None => joins.extend([Err(f.runs[0]), Err(f.runs[0])]),
        }
        let key = (f.runs[0] * 1_000_000 + i as i64) * 16;
        let kind = systems.get(&sys).map_or("NOTDEFINED", |k| k.kind.ifc());
        let mut own: Vec<u32> = vec![];
        for (k, join) in joins.into_iter().enumerate() {
            let pp = c.point3(f.at.0, f.at.1, f.at.2 - elev);
            let pax = c.axis3(pp, None);
            let ppl = c.placement(Some(g.storey_pl), pax);
            // a port is numbered under what nests it: an import keeps the ids in that order
            let port = |c: &mut Ctx, tag: &str, key: i64, on: (&str, i64)| {
                c.child(
                    "IFCDISTRIBUTIONPORT",
                    tag,
                    key,
                    on,
                    &format!("{i}:{k}"),
                    &[s(NONE), r(ppl), s(NONE), s(".SOURCEANDSINK."), s(&format!(".{}.", port_type(dom))), s(&format!(".{kind}."))],
                )
            };
            let mine = port(c, "mep-fit-port", key + k as i64, ("mep-fit", f.runs[0] * 1_000_000 + i as i64));
            own.push(mine);
            match join {
                Ok(end) => st.joins.push((mine, Ok(end))),
                // the segment may be on a level not written yet: nested in `finish`
                Err(run) => st.joins.push((mine, Err((port(c, "mep-mid-port", key + k as i64, ("mep-run", run)), run)))),
            }
        }
        own_ports(c, "mep-fit-nest", key, ent, &own);
        st.members.entry(sys).or_default().push(ent);
        elems.push(ent);
    }
    Ok(())
}

/// Cable paths of the circuits on a level as IfcCableSegment, apart from the carrier network:
/// no ports, grouped with their circuit; `DDC_Cable` keeps the axis for the way back.
pub(super) fn cables(
    c: &mut Ctx,
    model: &Model,
    level: i64,
    elev: f64,
    g: &Geo,
    st: &mut MepOut,
    elems: &mut Vec<u32>,
) -> Result<(), String> {
    let e = |x: ddc_model::Error| x.to_string();
    let pieces = model.circuit_cables(Some(level)).map_err(e)?;
    if pieces.is_empty() {
        return Ok(());
    }
    let mut shared = None;
    for (k, (circuit, t)) in pieces.iter().enumerate() {
        let key = *circuit * 1_000 + k as i64;
        let pds = body(c, g, &ddc_model::cable_mesh(&t.points), elev);
        let name = format!("{circuit}:{k}");
        let pl = c.shared_origin(&mut shared, g.storey_pl);
        let ent = c.rooted(
            "IFCCABLESEGMENT",
            "cable",
            key,
            &name,
            &[s(NONE), r(pl), r(pds), s(NONE), s(".CABLESEGMENT.")],
        );
        let guid = c.g.get("circuit", *circuit).trim_matches('\'').to_string();
        pset(
            c,
            "cable-pset",
            key,
            "DDC_Cable",
            ent,
            vec![
                ("CircuitGuid", format!("IFCLABEL({})", text(&guid))),
                ("Points", format!("IFCTEXT({})", text(&points_text(&t.points)))),
            ],
        );
        st.cables.entry(*circuit).or_default().push(ent);
        elems.push(ent);
    }
    Ok(())
}

/// Systems as groups and port connections at shared run ends.
pub(super) fn finish(
    c: &mut Ctx,
    model: &Model,
    net: &MepNetwork,
    st: &MepOut,
) -> Result<(), String> {
    for sys in model.mep_systems().map_err(|e| e.to_string())? {
        let Some(m) = st.members.get(&sys.id) else {
            continue;
        };
        let g = c.rooted(
            "IFCDISTRIBUTIONSYSTEM",
            "mep-sys",
            sys.id,
            &sys.name,
            &[s(NONE), s(NONE), s(&format!(".{}.", sys.kind.ifc()))],
        );
        c.rel(
            "IFCRELASSIGNSTOGROUP",
            "mep-group",
            sys.id,
            &[list(m), s(NONE), r(g)],
        );
        pset(
            c,
            "mep-sys-common",
            sys.id,
            "Pset_DistributionSystemCommon",
            g,
            vec![("Reference", format!("IFCIDENTIFIER({})", text(&sys.name)))],
        );
    }
    let mut k = 0;
    let mut mids: BTreeMap<i64, Vec<u32>> = BTreeMap::new();
    for (mine, other) in &st.joins {
        let other = match *other {
            Ok(end) => st.ports.get(&end).copied(),
            Err((mid, run)) => st.segments.contains_key(&run).then(|| {
                mids.entry(run).or_default().push(mid);
                mid
            }),
        };
        let Some(other) = other else { continue };
        k += 1;
        c.rel("IFCRELCONNECTSPORTS", "mep-conn", k, &[r(*mine), r(other), s(NONE)]);
    }
    for (run, ports) in mids {
        own_ports(c, "mep-mid-nest", run, st.segments[&run], &ports);
    }
    for (i, n) in net.nodes.iter().enumerate() {
        if st.fitted.contains(&i) {
            continue;
        }
        let ends: Vec<u32> = n
            .arms
            .iter()
            .filter(|a| a.1 < 2)
            .filter_map(|a| st.ports.get(a).copied())
            .collect();
        for w in ends.windows(2) {
            k += 1;
            c.rel(
                "IFCRELCONNECTSPORTS",
                "mep-conn",
                k,
                &[r(w[0]), r(w[1]), s(NONE)],
            );
        }
        // a port allows one connection: with several branches at a node — with the first
        let dev = n.port.as_ref().and_then(|p| st.comp_ports.get(p));
        if let (Some(&dp), Some(&end)) = (dev, ends.first()) {
            k += 1;
            c.rel(
                "IFCRELCONNECTSPORTS",
                "mep-dev-conn",
                k,
                &[r(dp), r(end), s(NONE)],
            );
        }
    }
    for (a, b) in open_links(model)? {
        if let (Some(&a), Some(&b)) = (st.ports.get(&a), st.ports.get(&b)) {
            k += 1;
            c.rel("IFCRELCONNECTSPORTS", "mep-conn", k, &[r(a), r(b), s(NONE)]);
        }
    }
    Ok(())
}

/// A run and its end: 0 start, 1 end.
type RunEnd = (i64, u8);

/// Pairs of run ends an imported file connects with no fitting between them, as it states them.
/// An end whose partner is gone or was moved away is in no pair: they meet as when imported.
fn open_links(model: &Model) -> Result<Vec<(RunEnd, RunEnd)>, String> {
    const MEET: f64 = 1e-3;
    let e = |x: rusqlite::Error| x.to_string();
    let mut st = model
        .sql()
        .prepare("SELECT r.id, CAST(p.value AS TEXT) FROM mep_run r JOIN prop p ON p.ref=r.id AND p.kind='mep_run' AND p.key=?1 ORDER BY r.id")
        .map_err(e)?;
    let rows: Vec<(i64, String)> = st
        .query_map([ddc_model::OPEN_JOINT], |r| Ok((r.get(0)?, r.get(1)?)))
        .and_then(Iterator::collect)
        .map_err(e)?;
    let mut pairs: BTreeMap<&str, Vec<(RunEnd, (f64, f64, f64))>> = BTreeMap::new();
    for (run, words) in &rows {
        let mut links = ddc_model::open_links(words).peekable();
        if links.peek().is_none() {
            continue;
        }
        let spec = model.mep_run(*run).map_err(|x| x.to_string())?;
        let (Some(first), Some(last)) = (spec.points.first(), spec.points.last()) else { continue };
        for (end, pair) in links {
            pairs.entry(pair).or_default().push(((*run, end), if end == 0 { *first } else { *last }));
        }
    }
    let mut out = vec![];
    for ends in pairs.values() {
        // copies of the runs carry the same pair: each end goes with the only other one at its place
        let partner = |i: usize| {
            let p = ends[i].1;
            let mut near = (0..ends.len()).filter(|&j| {
                let q = ends[j].1;
                j != i && (p.0 - q.0).powi(2) + (p.1 - q.1).powi(2) + (p.2 - q.2).powi(2) <= MEET * MEET
            });
            near.next().filter(|_| near.next().is_none())
        };
        for (i, a) in ends.iter().enumerate() {
            if let Some(j) = partner(i).filter(|&j| i < j && partner(j) == Some(i)) {
                out.push((a.0, ends[j].0));
            }
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// Electrical circuits as IfcDistributionCircuit: grouped panel and devices, serving the building.
/// Values go to `DDC_Circuit`, the device list (`"<n>"` = `"<GlobalId>/<connector>"`) to
/// `DDC_CircuitDevices` and the explicit loads (`"<GlobalId>/<connector>"`) to `DDC_CircuitLoads`.
pub(super) fn circuits(
    c: &mut Ctx,
    model: &Model,
    building: u32,
    st: &MepOut,
) -> Result<(), String> {
    let e = |x: ddc_model::Error| x.to_string();
    let systems: BTreeMap<i64, String> = model
        .mep_systems()
        .map_err(e)?
        .into_iter()
        .map(|s| (s.id, s.name))
        .collect();
    let label = |v: &str| format!("IFCLABEL({})", text(v));
    let num = |v: f64| label(&format!("{v:?}"));
    for circ in model.circuits(None).map_err(e)? {
        let sp = &circ.spec;
        let Some(&panel) = st.comps.get(&sp.panel) else {
            continue;
        };
        let devs: Vec<_> = sp
            .devices
            .iter()
            .filter(|d| st.comps.contains_key(&d.comp))
            .collect();
        let ent = c.rooted(
            "IFCDISTRIBUTIONCIRCUIT",
            "circuit",
            circ.id,
            &sp.name,
            &[s(NONE), text(&sp.number.to_string()), s(".ELECTRICAL.")],
        );
        let mut members = vec![panel];
        for d in &devs {
            let m = st.comps[&d.comp];
            if !members.contains(&m) {
                members.push(m);
            }
        }
        members.extend(st.cables.get(&circ.id).into_iter().flatten().copied());
        c.rel(
            "IFCRELASSIGNSTOGROUP",
            "circ-group",
            circ.id,
            &[list(&members), s(NONE), r(ent)],
        );
        c.rel(
            "IFCRELSERVICESBUILDINGS",
            "circ-bld",
            circ.id,
            &[r(ent), list(&[building])],
        );
        let panel_guid = c.g.get("comp", sp.panel).trim_matches('\'').to_string();
        let rep = model.circuit_report(&circ).map_err(e)?;
        let sys = sp
            .system
            .and_then(|i| systems.get(&i))
            .map_or("", String::as_str);
        let mut fields = vec![
            ("Number", label(&sp.number.to_string())),
            ("Kind", label(sp.kind.name())),
            ("Voltage", num(sp.voltage)),
            ("Poles", label(&sp.poles.to_string())),
            ("Breaker", num(sp.breaker)),
            ("Cable", num(sp.cable)),
            ("MaxDrop", num(sp.max_drop)),
            ("CosPhi", num(sp.cos_phi)),
            ("Laying", label(&sp.laying)),
            ("AmbientC", num(sp.ambient_c)),
            ("Conductor", label(sp.conductor.name())),
            ("LoadType", label(&sp.load_type)),
            ("Grouped", label(&sp.grouped.to_string())),
            ("PanelGuid", label(&panel_guid)),
            ("System", label(sys)),
            ("RouteLength", num(rep.length)),
            ("DesignLoad", num(rep.load)),
            ("VoltageDrop", num(rep.drop)),
            ("PointCount", label(&rep.devices.to_string())),
        ];
        for (k, v) in [("Rcd", &sp.rcd), ("CableType", &sp.cable_type)] {
            if !v.is_empty() {
                fields.push((k, label(v)));
            }
        }
        pset(c, "circ-pset", circ.id, "DDC_Circuit", ent, fields);
        let mut keys: Vec<(String, String)> = vec![];
        let mut loads: Vec<(String, f64)> = vec![];
        for (i, d) in devs.iter().enumerate() {
            let guid = c.g.get("comp", d.comp);
            let key = format!("{}/{}", guid.trim_matches('\''), d.connector);
            keys.push((i.to_string(), key.clone()));
            if let Some(l) = d.load {
                loads.push((key, l));
            }
        }
        if !keys.is_empty() {
            let f = keys.iter().map(|(n, k)| (n.as_str(), label(k))).collect();
            pset(c, "circ-dev-pset", circ.id, "DDC_CircuitDevices", ent, f);
        }
        if !loads.is_empty() {
            let f = loads.iter().map(|(k, l)| (k.as_str(), num(*l))).collect();
            pset(c, "circ-load-pset", circ.id, "DDC_CircuitLoads", ent, f);
        }
    }
    Ok(())
}

#[cfg(test)]
mod finite_tests {
    use super::*;
    use ddc_geom::v3;

    #[test]
    fn non_finite_triangles_are_left_out() {
        let m = Mesh {
            positions: vec![
                v3(0.0, 0.0, 0.0),
                v3(1.0, 0.0, 0.0),
                v3(0.0, 1.0, 0.0),
                v3(f64::NAN, 0.0, 1.0),
            ],
            triangles: vec![[0, 1, 2], [0, 1, 3]],
            face_of: vec![0, 0],
        };
        let f = finite_part(&m);
        assert_eq!((f.positions.len(), f.triangles.len(), f.face_of.len()), (3, 1, 1));
        assert!(f.positions.iter().all(|p| p.x.is_finite() && p.z.is_finite()));
    }
}

#[cfg(test)]
mod tests {
    use crate::ifc::step::{compress_guid, hash128};
    use ddc_model::{MepDomain, MepSection, MepShape, Model, RunSpec, SystemKind};

    /// 2.1.0 wrote no fitting ports; its run end ports are parts 0 and 1 of the run, and a
    /// fitting at the run must not take those numbers.
    #[test]
    fn run_end_ports_keep_the_ids_of_earlier_releases() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let system = m.add_mep_system("SA-1", SystemKind::SupplyAir).unwrap();
        let section = MepSection::new(MepDomain::Duct, MepShape::Rect { w: 0.4, h: 0.2 });
        for points in [[(0.0, 0.0, 2.7), (6.0, 0.0, 2.7)], [(6.0, 0.0, 2.7), (6.0, 4.0, 2.7)]] {
            m.add_mep_run(&RunSpec::new(system, level, section, points.to_vec())).unwrap();
        }
        let text = crate::ifc::export_ifc(&m).unwrap();
        let ids = |class: &str| -> Vec<&str> {
            let open = format!("={class}('");
            text.lines().filter_map(|l| l.split_once(&open)?.1.get(..22)).collect()
        };
        assert_eq!(ids("IFCDUCTFITTING").len(), 1, "an elbow joins the runs");
        let ports = ids("IFCDISTRIBUTIONPORT");
        for run in ids("IFCDUCTSEGMENT") {
            for end in 0..2 {
                let want = compress_guid(hash128(&format!("{run}|IFCDISTRIBUTIONPORT#{end}")));
                assert!(ports.contains(&want.as_str()), "{run} end {end}: {ports:?}");
            }
        }
    }
}
