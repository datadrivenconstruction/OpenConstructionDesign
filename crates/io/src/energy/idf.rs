// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! EnergyPlus input (IDF) writer for an [`EnergyModel`], laid out for EnergyPlus 24.2: one Zone
//! per space (the project's zones become ZoneLists), Material, Material:NoMass and Construction
//! from the layers, WindowMaterial:SimpleGlazingSystem for windows, BuildingSurface:Detailed with
//! world coordinates and counter-clockwise vertices seen from outside, and
//! FenestrationSurface:Detailed for windows and doors. An interior surface is written twice, once
//! for each space, each naming the other as its outside boundary object, with the mirrored
//! construction. The file asks for no simulation: it is geometry and construction data to
//! complete with weather, loads and systems.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use super::gbxml::num;
use super::{safe_name, Boundary, ConKind, Construction, EnergyModel, OpeningKind, SurfKind, P3};

/// The EnergyPlus version the layout of the objects follows.
pub const VERSION: &str = "24.2";

/// A layer thinner than this is a no-mass resistance: EnergyPlus warns about thin massive layers.
const THIN: f64 = 0.003;
/// Films the default constructions subtract from their U-value, m2K/W.
const FILMS: f64 = 0.17;

fn obj(o: &mut String, class: &str, fields: &[(&str, String)]) {
    let _ = writeln!(o, "{class},");
    for (i, (label, v)) in fields.iter().enumerate() {
        let end = if i + 1 == fields.len() { ";" } else { "," };
        let _ = writeln!(o, "  {v}{end}  !- {label}");
    }
    o.push('\n');
}

fn vertices(o: &mut String, poly: &[P3], last: bool) {
    for (i, p) in poly.iter().enumerate() {
        let end = if last && i + 1 == poly.len() { ";" } else { "," };
        let _ = writeln!(o, "  {}, {}, {}{end}  !- Vertex {}", num(p[0]), num(p[1]), num(p[2]), i + 1);
    }
    o.push('\n');
}

/// The construction seen from the other side: layers last to first.
fn mirrored(c: &Construction, names: &mut HashSet<String>) -> (String, Vec<usize>) {
    let mut name = format!("{} [mirror]", c.name);
    let mut n = 2;
    while !names.insert(name.to_lowercase()) {
        name = format!("{} [mirror {n}]", c.name);
        n += 1;
    }
    let mut layers = c.layers.clone();
    layers.reverse();
    (name, layers)
}

fn eplus_type(k: SurfKind, mirror: bool) -> &'static str {
    match (k, mirror) {
        (SurfKind::InteriorFloor, false) => "Floor",
        (SurfKind::InteriorFloor, true) => "Ceiling",
        (SurfKind::ExposedFloor | SurfKind::UndergroundSlab | SurfKind::SlabOnGrade, _) => "Floor",
        (SurfKind::Ceiling, false) => "Ceiling",
        (SurfKind::Ceiling, true) => "Floor",
        (SurfKind::Roof, _) => "Roof",
        _ => "Wall",
    }
}

/// The input file.
pub fn write(e: &EnergyModel) -> String {
    let mut o = String::with_capacity(32 * 1024 + e.surfaces.len() * 1600);
    let _ = writeln!(o, "!- Analytical energy model written by OpenConstructionDesign for EnergyPlus {VERSION}.");
    let _ = writeln!(o, "!- Geometry and constructions only: add weather, loads, schedules and HVAC before a run.");
    let _ = writeln!(o, "!- Zones are the project's spaces; the project's zones are ZoneLists. Coordinates in metres.\n");
    obj(&mut o, "Version", &[("Version Identifier", VERSION.into())]);
    obj(
        &mut o,
        "SimulationControl",
        &[
            ("Do Zone Sizing Calculation", "No".into()),
            ("Do System Sizing Calculation", "No".into()),
            ("Do Plant Sizing Calculation", "No".into()),
            ("Run Simulation for Sizing Periods", "No".into()),
            ("Run Simulation for Weather File Run Periods", "No".into()),
            ("Do HVAC Sizing Simulation for Sizing Periods", "No".into()),
            ("Maximum Number of HVAC Sizing Simulation Passes", "1".into()),
        ],
    );
    let name = if e.name.trim().is_empty() { "Project".to_string() } else { safe_name(&e.name, 80) };
    obj(
        &mut o,
        "Building",
        &[
            ("Name", name),
            ("North Axis", num(e.north_deg.rem_euclid(360.0))),
            ("Terrain", "Suburbs".into()),
            ("Loads Convergence Tolerance Value", "0.04".into()),
            ("Temperature Convergence Tolerance Value", "0.4".into()),
            ("Solar Distribution", "FullExterior".into()),
            ("Maximum Number of Warmup Days", "25".into()),
            ("Minimum Number of Warmup Days", "6".into()),
        ],
    );
    obj(
        &mut o,
        "GlobalGeometryRules",
        &[
            ("Starting Vertex Position", "UpperLeftCorner".into()),
            ("Vertex Entry Direction", "Counterclockwise".into()),
            ("Coordinate System", "World".into()),
        ],
    );

    // materials: massive layers as Material, thin ones as no-mass resistances
    let mut mat_name: Vec<String> = Vec::with_capacity(e.materials.len());
    for m in &e.materials {
        mat_name.push(m.name.clone());
        if m.thickness < THIN {
            obj(
                &mut o,
                "Material:NoMass",
                &[
                    ("Name", m.name.clone()),
                    ("Roughness", "MediumRough".into()),
                    ("Thermal Resistance", num((m.thickness / m.conductivity).max(0.001))),
                    ("Thermal Absorptance", "0.9".into()),
                    ("Solar Absorptance", "0.7".into()),
                    ("Visible Absorptance", "0.7".into()),
                ],
            );
        } else {
            obj(
                &mut o,
                "Material",
                &[
                    ("Name", m.name.clone()),
                    ("Roughness", "MediumRough".into()),
                    ("Thickness", num(m.thickness)),
                    ("Conductivity", num(m.conductivity)),
                    ("Density", num(m.density)),
                    ("Specific Heat", num(m.specific_heat.max(100.0))),
                    ("Thermal Absorptance", "0.9".into()),
                    ("Solar Absorptance", "0.7".into()),
                    ("Visible Absorptance", "0.7".into()),
                ],
            );
        }
    }

    // constructions; a layerless one is a single resistance (or glazing, or an air boundary)
    let mut names: HashSet<String> = e.constructions.iter().map(|c| c.name.to_lowercase()).collect();
    names.extend(e.materials.iter().map(|m| m.name.to_lowercase()));
    let mut single: HashMap<usize, String> = HashMap::new();
    for (i, c) in e.constructions.iter().enumerate() {
        if !c.layers.is_empty() {
            continue;
        }
        match c.kind {
            ConKind::Air => {}
            ConKind::Window => {
                let n = format!("{} glazing", c.name);
                obj(
                    &mut o,
                    "WindowMaterial:SimpleGlazingSystem",
                    &[
                        ("Name", n.clone()),
                        ("U-Factor", num(c.u.unwrap_or(1.4).clamp(0.1, 7.0))),
                        ("Solar Heat Gain Coefficient", num(if c.shgc > 0.0 && c.shgc < 1.0 { c.shgc } else { 0.6 })),
                    ],
                );
                single.insert(i, n);
            }
            _ => {
                let n = format!("{} resistance", c.name);
                let u = c.u.filter(|u| *u > 0.0).unwrap_or(0.5);
                obj(
                    &mut o,
                    "Material:NoMass",
                    &[
                        ("Name", n.clone()),
                        ("Roughness", "MediumRough".into()),
                        ("Thermal Resistance", num((1.0 / u - FILMS).max(0.001))),
                        ("Thermal Absorptance", "0.9".into()),
                        ("Solar Absorptance", "0.7".into()),
                        ("Visible Absorptance", "0.7".into()),
                    ],
                );
                single.insert(i, n);
            }
        }
    }
    let layer_names = |i: usize, layers: &[usize]| -> Vec<String> {
        if layers.is_empty() {
            single.get(&i).cloned().into_iter().collect()
        } else {
            layers.iter().map(|&l| mat_name[l].clone()).collect()
        }
    };
    for (i, c) in e.constructions.iter().enumerate() {
        if c.kind == ConKind::Air {
            obj(&mut o, "Construction:AirBoundary", &[("Name", c.name.clone()), ("Air Exchange Method", "None".into())]);
            continue;
        }
        // EnergyPlus takes ten layers
        let ls: Vec<String> = layer_names(i, &c.layers).into_iter().take(10).collect();
        let mut f: Vec<(&str, String)> = vec![("Name", c.name.clone())];
        for (k, l) in ls.into_iter().enumerate() {
            f.push((if k == 0 { "Outside Layer" } else { "Layer" }, l));
        }
        obj(&mut o, "Construction", &f);
    }
    // mirrored constructions of interior surfaces
    let mut mirror_of: HashMap<usize, String> = HashMap::new();
    for s in &e.surfaces {
        if !matches!(s.boundary, Boundary::Space(_)) || mirror_of.contains_key(&s.construction) {
            continue;
        }
        let c = &e.constructions[s.construction];
        if c.kind == ConKind::Air || c.layers.len() < 2 {
            mirror_of.insert(s.construction, c.name.clone());
            continue;
        }
        let (name, layers) = mirrored(c, &mut names);
        let mut f: Vec<(&str, String)> = vec![("Name", name.clone())];
        for (k, l) in layers.iter().take(10).enumerate() {
            f.push((if k == 0 { "Outside Layer" } else { "Layer" }, mat_name[*l].clone()));
        }
        obj(&mut o, "Construction", &f);
        mirror_of.insert(s.construction, name);
    }

    // zones: one per space; the project's zones group them
    for s in &e.spaces {
        obj(
            &mut o,
            "Zone",
            &[
                ("Name", s.name.clone()),
                ("Direction of Relative North", "0".into()),
                ("X Origin", "0".into()),
                ("Y Origin", "0".into()),
                ("Z Origin", "0".into()),
                ("Type", "1".into()),
                ("Multiplier", "1".into()),
            ],
        );
    }
    let mut list_names: HashSet<String> = e.spaces.iter().map(|s| s.name.to_lowercase()).collect();
    for z in e.zones.iter().filter(|z| z.zone_id.is_some()) {
        let mut name = z.name.clone();
        let mut n = 2;
        while !list_names.insert(name.to_lowercase()) {
            name = format!("{} ({n})", z.name);
            n += 1;
        }
        // a ZoneList takes up to 500 zones
        let mut f: Vec<(&str, String)> = vec![("Name", name)];
        for &sp in z.spaces.iter().take(500) {
            f.push(("Zone Name", e.spaces[sp].name.clone()));
        }
        obj(&mut o, "ZoneList", &f);
    }

    // surfaces
    let mut surf_name: Vec<String> = Vec::with_capacity(e.surfaces.len());
    for (i, s) in e.surfaces.iter().enumerate() {
        surf_name.push(format!("S{} {}", i + 1, s.source));
    }
    let mut n_open = 0;
    for (i, s) in e.surfaces.iter().enumerate() {
        let mirror_name = format!("{} mirror", surf_name[i]);
        let (bc, obc, sun, wind) = match s.boundary {
            Boundary::Outdoors => ("Outdoors", String::new(), "SunExposed", "WindExposed"),
            Boundary::Ground => ("Ground", String::new(), "NoSun", "NoWind"),
            Boundary::Adiabatic => ("Adiabatic", String::new(), "NoSun", "NoWind"),
            Boundary::Space(_) => ("Surface", mirror_name.clone(), "NoSun", "NoWind"),
        };
        let con = &e.constructions[s.construction];
        surface(
            &mut o,
            &surf_name[i],
            eplus_type(s.kind, false),
            &con.name,
            &e.spaces[s.space].name,
            (bc, &obc, sun, wind),
            &s.poly,
        );
        let mut open_names = vec![];
        for op in &s.openings {
            n_open += 1;
            let oname = format!("O{n_open} {}", op.source);
            let kind = match op.kind {
                OpeningKind::Window => "Window",
                OpeningKind::Door => "Door",
            };
            let other = if matches!(s.boundary, Boundary::Space(_)) { format!("{oname} mirror") } else { String::new() };
            fenestration(&mut o, &oname, kind, &e.constructions[op.construction].name, &surf_name[i], &other, &op.poly);
            open_names.push(oname);
        }
        if let Boundary::Space(q) = s.boundary {
            let rev: Vec<P3> = s.poly.iter().rev().copied().collect();
            let mcon = mirror_of.get(&s.construction).cloned().unwrap_or_else(|| con.name.clone());
            surface(
                &mut o,
                &mirror_name,
                eplus_type(s.kind, true),
                &mcon,
                &e.spaces[q].name,
                ("Surface", &surf_name[i], "NoSun", "NoWind"),
                &rev,
            );
            for (op, oname) in s.openings.iter().zip(&open_names) {
                let kind = match op.kind {
                    OpeningKind::Window => "Window",
                    OpeningKind::Door => "Door",
                };
                let orev: Vec<P3> = op.poly.iter().rev().copied().collect();
                fenestration(&mut o, &format!("{oname} mirror"), kind, &e.constructions[op.construction].name, &mirror_name, oname, &orev);
            }
        }
    }
    o
}

fn surface(o: &mut String, name: &str, kind: &str, con: &str, zone: &str, bc: (&str, &str, &str, &str), poly: &[P3]) {
    let _ = writeln!(o, "BuildingSurface:Detailed,");
    for (label, v) in [
        ("Name", name),
        ("Surface Type", kind),
        ("Construction Name", con),
        ("Zone Name", zone),
        ("Space Name", ""),
        ("Outside Boundary Condition", bc.0),
        ("Outside Boundary Condition Object", bc.1),
        ("Sun Exposure", bc.2),
        ("Wind Exposure", bc.3),
        ("View Factor to Ground", "autocalculate"),
    ] {
        let _ = writeln!(o, "  {v},  !- {label}");
    }
    let _ = writeln!(o, "  {},  !- Number of Vertices", poly.len());
    vertices(o, poly, true);
}

fn fenestration(o: &mut String, name: &str, kind: &str, con: &str, parent: &str, other: &str, poly: &[P3]) {
    let _ = writeln!(o, "FenestrationSurface:Detailed,");
    for (label, v) in [
        ("Name", name),
        ("Surface Type", kind),
        ("Construction Name", con),
        ("Building Surface Name", parent),
        ("Outside Boundary Condition Object", other),
        ("View Factor to Ground", "autocalculate"),
        ("Frame and Divider Name", ""),
        ("Multiplier", "1"),
    ] {
        let _ = writeln!(o, "  {v},  !- {label}");
    }
    let _ = writeln!(o, "  {},  !- Number of Vertices", poly.len());
    vertices(o, poly, true);
}

// ---- schema-level check -----------------------------------------------------------------------

/// Objects found by [`check`], by class.
pub type Counts = std::collections::BTreeMap<String, usize>;

/// Field counts (including the name) EnergyPlus 24.2 accepts for the classes this writer uses:
/// `(class, least, most)`.
const CLASSES: [(&str, usize, usize); 14] = [
    ("Version", 1, 1),
    ("SimulationControl", 6, 7),
    ("Building", 1, 8),
    ("GlobalGeometryRules", 3, 5),
    ("Material", 6, 9),
    ("Material:NoMass", 3, 6),
    ("WindowMaterial:SimpleGlazingSystem", 3, 4),
    ("Construction", 2, 11),
    ("Construction:AirBoundary", 1, 4),
    ("Zone", 1, 12),
    ("ZoneList", 2, 501),
    ("BuildingSurface:Detailed", 14, 10 + 1 + 3 * 120),
    ("FenestrationSurface:Detailed", 13, 9 + 1 + 3 * 4),
    ("Output:Table:SummaryReports", 1, 100),
];

fn parse_objects(text: &str) -> Vec<Vec<String>> {
    let body: String = text.lines().map(|l| l.split('!').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    body.split(';')
        .map(|chunk| chunk.split(',').map(|f| f.trim().to_string()).collect::<Vec<_>>())
        .filter(|f| !(f.len() == 1 && f[0].is_empty()))
        .collect()
}

fn newell(poly: &[[f64; 3]]) -> [f64; 3] {
    let mut n = [0.0; 3];
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn vertices_of(f: &[String], first: usize, n: usize) -> Result<Vec<[f64; 3]>, String> {
    if f.len() != first + 3 * n {
        return Err(format!("{}: {} vertices declared, {} fields", f[1], n, f.len().saturating_sub(first)));
    }
    let mut v = vec![];
    for k in 0..n {
        let mut p = [0.0; 3];
        for (j, c) in p.iter_mut().enumerate() {
            *c = f[first + 3 * k + j].parse::<f64>().map_err(|_| format!("{}: '{}' is not a number", f[1], f[first + 3 * k + j]))?;
        }
        v.push(p);
    }
    Ok(v)
}

/// What EnergyPlus would refuse before it runs: unknown classes, field counts, enumerated
/// values, numbers, names that point nowhere, surface pairs that do not point at each other,
/// fenestration off the plane of its surface and surfaces without area. `Ok` is the object
/// count by class.
pub fn check(text: &str) -> Result<Counts, String> {
    let objects = parse_objects(text);
    let mut counts = Counts::new();
    let lower = |s: &str| s.to_lowercase();
    let (mut materials, mut cons, mut zones, mut surfaces, mut fens) =
        (HashSet::new(), HashSet::new(), HashSet::new(), HashMap::new(), HashSet::new());
    for f in &objects {
        let class = f[0].as_str();
        let Some(&(_, least, most)) = CLASSES.iter().find(|c| c.0.eq_ignore_ascii_case(class)) else {
            return Err(format!("unknown object class '{class}'"));
        };
        let n = f.len() - 1;
        if n < least || n > most {
            return Err(format!("{class}: {n} fields, EnergyPlus takes {least} to {most}"));
        }
        *counts.entry(class.to_string()).or_default() += 1;
        if f.get(1).is_some_and(|name| name.is_empty()) && class != "Version" && class != "GlobalGeometryRules" && class != "SimulationControl" {
            return Err(format!("{class}: no name"));
        }
        let name = f.get(1).map(|s| lower(s)).unwrap_or_default();
        match class {
            "Material" | "Material:NoMass" | "WindowMaterial:SimpleGlazingSystem" => {
                if !materials.insert(name.clone()) {
                    return Err(format!("{class} '{}' is named twice", f[1]));
                }
                let numeric: &[usize] = match class {
                    "Material" => &[3, 4, 5, 6],
                    "Material:NoMass" => &[3],
                    _ => &[2, 3],
                };
                for &k in numeric {
                    let x = f.get(k).ok_or_else(|| format!("{class} '{}': field {k} missing", f[1]))?;
                    match x.parse::<f64>() {
                        Ok(v) if v > 0.0 => {}
                        _ => return Err(format!("{class} '{}': '{x}' must be a positive number", f[1])),
                    }
                }
            }
            "Zone" => {
                if !zones.insert(name.clone()) {
                    return Err(format!("zone '{}' is named twice", f[1]));
                }
            }
            "Construction" | "Construction:AirBoundary" => {
                if !cons.insert(name.clone()) {
                    return Err(format!("construction '{}' is named twice", f[1]));
                }
            }
            _ => {}
        }
    }
    for f in &objects {
        match f[0].as_str() {
            "Construction" => {
                for l in &f[2..] {
                    if !l.is_empty() && !materials.contains(&lower(l)) {
                        return Err(format!("construction '{}': no material '{l}'", f[1]));
                    }
                }
            }
            "ZoneList" => {
                for z in &f[2..] {
                    if !zones.contains(&lower(z)) {
                        return Err(format!("zone list '{}': no zone '{z}'", f[1]));
                    }
                }
            }
            "BuildingSurface:Detailed" => {
                let n: usize = f[11].parse().map_err(|_| format!("{}: vertex count '{}'", f[1], f[11]))?;
                let poly = vertices_of(f, 12, n)?;
                if n < 3 || norm(newell(&poly)) / 2.0 < 1e-6 {
                    return Err(format!("{}: no area", f[1]));
                }
                if !["Wall", "Floor", "Ceiling", "Roof"].contains(&f[2].as_str()) {
                    return Err(format!("{}: surface type '{}'", f[1], f[2]));
                }
                if !cons.contains(&lower(&f[3])) {
                    return Err(format!("{}: no construction '{}'", f[1], f[3]));
                }
                if !zones.contains(&lower(&f[4])) {
                    return Err(format!("{}: no zone '{}'", f[1], f[4]));
                }
                if !["Outdoors", "Ground", "Adiabatic", "Surface"].contains(&f[6].as_str()) {
                    return Err(format!("{}: boundary condition '{}'", f[1], f[6]));
                }
                if !["SunExposed", "NoSun"].contains(&f[8].as_str()) || !["WindExposed", "NoWind"].contains(&f[9].as_str()) {
                    return Err(format!("{}: exposure '{}' '{}'", f[1], f[8], f[9]));
                }
                // the type follows the tilt: the outward normal of a Wall is level, of a Roof or
                // Ceiling up, of a Floor down
                let nn = newell(&poly);
                let tilt = (nn[2] / norm(nn)).clamp(-1.0, 1.0).acos().to_degrees();
                let ok = match f[2].as_str() {
                    "Wall" => (tilt - 90.0).abs() < 1.0,
                    "Floor" => tilt > 179.0,
                    "Roof" => tilt < 89.0,
                    _ => tilt < 1.0,
                };
                if !ok {
                    return Err(format!("{}: a {} with tilt {tilt:.1}", f[1], f[2]));
                }
                if surfaces.insert(lower(&f[1]), (f[6].clone(), f[7].clone(), poly, f[4].clone())).is_some() {
                    return Err(format!("surface '{}' is named twice", f[1]));
                }
            }
            _ => {}
        }
    }
    for (name, (bc, obc, poly, zone)) in &surfaces {
        if bc == "Surface" {
            let Some((bc2, obc2, poly2, zone2)) = surfaces.get(&lower(obc)) else {
                return Err(format!("surface '{name}': no paired surface '{obc}'"));
            };
            if bc2 != "Surface" || lower(obc2) != *name {
                return Err(format!("surface '{name}' and '{obc}' do not point at each other"));
            }
            if zone == zone2 {
                return Err(format!("surface '{name}' is paired within its own zone"));
            }
            let (a, b) = (norm(newell(poly)), norm(newell(poly2)));
            if (a - b).abs() > 1e-6 * a.max(1.0) {
                return Err(format!("surface '{name}' and '{obc}' differ in area"));
            }
        }
    }
    for f in &objects {
        if f[0] != "FenestrationSurface:Detailed" {
            continue;
        }
        let n: usize = f[9].parse().map_err(|_| format!("{}: vertex count '{}'", f[1], f[9]))?;
        let poly = vertices_of(f, 10, n)?;
        if !["Window", "Door", "GlassDoor"].contains(&f[2].as_str()) {
            return Err(format!("{}: type '{}'", f[1], f[2]));
        }
        if !cons.contains(&lower(&f[3])) {
            return Err(format!("{}: no construction '{}'", f[1], f[3]));
        }
        let Some((_, _, parent, _)) = surfaces.get(&lower(&f[4])) else {
            return Err(format!("{}: no surface '{}'", f[1], f[4]));
        };
        let nn = newell(parent);
        let len = norm(nn);
        let unit = [nn[0] / len, nn[1] / len, nn[2] / len];
        for p in &poly {
            let d = (p[0] - parent[0][0]) * unit[0] + (p[1] - parent[0][1]) * unit[1] + (p[2] - parent[0][2]) * unit[2];
            if d.abs() > 1e-6 {
                return Err(format!("{}: {d:.4} m off the plane of '{}'", f[1], f[4]));
            }
        }
        if norm(newell(&poly)) / 2.0 > len / 2.0 + 1e-9 {
            return Err(format!("{}: larger than '{}'", f[1], f[4]));
        }
        if !fens.insert(lower(&f[1])) {
            return Err(format!("opening '{}' is named twice", f[1]));
        }
    }
    for f in &objects {
        if f[0] == "FenestrationSurface:Detailed" && !f[5].is_empty() && !fens.contains(&lower(&f[5])) {
            return Err(format!("{}: no paired opening '{}'", f[1], f[5]));
        }
    }
    if counts.get("Zone").copied().unwrap_or(0) == 0 {
        return Err("no zone".into());
    }
    Ok(counts)
}
