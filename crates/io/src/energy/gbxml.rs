// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! gbXML 7.03 writer for an [`EnergyModel`]: Campus with Location, Building, Spaces (planar
//! floor outline, storey, zone), BuildingStorey and one Surface per room boundary with its
//! rectangular and planar geometry, adjacent spaces and Openings; Construction, Layer and
//! Material lists and the Zones. Metres, square metres, degrees Celsius.

use std::fmt::Write;

use ddc_model::parse_invariant;

use super::{Boundary, ConKind, EnergyModel, OpeningKind, P3};

/// Namespace and version of the schema the file follows.
pub const NAMESPACE: &str = "http://www.gbxml.org/schema";
pub const VERSION: &str = "7.03";

/// `x` as XML text: the five characters that matter and no control characters.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if c.is_control() => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

/// A decimal number as the schema's `xsd:decimal` takes it: no exponent, at most 6 decimals.
pub fn num(x: f64) -> String {
    let x = if x.is_finite() { x } else { 0.0 };
    let s = format!("{x:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    match s {
        "" | "-" | "-0" => "0".to_string(),
        s => s.to_string(),
    }
}

fn point(o: &mut String, ind: &str, p: P3) {
    let _ = writeln!(
        o,
        "{ind}<CartesianPoint><Coordinate>{}</Coordinate><Coordinate>{}</Coordinate><Coordinate>{}</Coordinate></CartesianPoint>",
        num(p[0]),
        num(p[1]),
        num(p[2])
    );
}

fn planar(o: &mut String, ind: &str, poly: &[P3]) {
    let _ = writeln!(o, "{ind}<PlanarGeometry>");
    let _ = writeln!(o, "{ind}  <PolyLoop>");
    for p in poly {
        point(o, &format!("{ind}    "), *p);
    }
    let _ = writeln!(o, "{ind}  </PolyLoop>");
    let _ = writeln!(o, "{ind}</PlanarGeometry>");
}

fn rectangular(o: &mut String, ind: &str, azimuth: f64, origin: P3, tilt: f64, height: f64, width: f64) {
    let _ = writeln!(o, "{ind}<RectangularGeometry>");
    let _ = writeln!(o, "{ind}  <Azimuth>{}</Azimuth>", num(azimuth));
    point(o, &format!("{ind}  "), origin);
    let _ = writeln!(o, "{ind}  <Tilt>{}</Tilt>", num(tilt));
    let _ = writeln!(o, "{ind}  <Height>{}</Height>", num(height));
    let _ = writeln!(o, "{ind}  <Width>{}</Width>", num(width));
    let _ = writeln!(o, "{ind}</RectangularGeometry>");
}

/// The document.
pub fn write(e: &EnergyModel) -> String {
    let mut o = String::with_capacity(64 * 1024 + e.surfaces.len() * 1400);
    let _ = writeln!(o, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(
        o,
        "<gbXML xmlns=\"{NAMESPACE}\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xsi:schemaLocation=\"{NAMESPACE} http://gbxml.org/schema/7-03/GreenBuildingXML_Ver7.03.xsd\" \
         version=\"{VERSION}\" temperatureUnit=\"C\" lengthUnit=\"Meters\" areaUnit=\"SquareMeters\" \
         volumeUnit=\"CubicMeters\" useSIUnitsForResults=\"true\">"
    );
    let name = if e.name.trim().is_empty() { "Project" } else { e.name.trim() };
    let _ = writeln!(o, "  <Campus id=\"cmp1\">");
    let _ = writeln!(o, "    <Name>{}</Name>", esc(name));
    let _ = writeln!(o, "    <Location>");
    let _ = writeln!(o, "      <Name>{}</Name>", esc(name));
    let _ = writeln!(o, "      <ZipcodeOrPostalCode>Unknown</ZipcodeOrPostalCode>");
    let _ = writeln!(o, "      <CADModelAzimuth>{}</CADModelAzimuth>", num(e.north_deg.rem_euclid(360.0)));
    let _ = writeln!(o, "    </Location>");
    let _ = writeln!(o, "    <Building id=\"bld1\" buildingType=\"Unknown\">");
    let _ = writeln!(o, "      <Name>{}</Name>", esc(name));
    let _ = writeln!(o, "      <Area>{}</Area>", num(e.spaces.iter().map(|s| s.area).sum()));
    for s in &e.spaces {
        let _ = writeln!(
            o,
            "      <Space id=\"sp{}\" zoneIdRef=\"zn{}\" buildingStoreyIdRef=\"lv{}\">",
            s.room,
            s.zone + 1,
            s.level_id
        );
        let _ = writeln!(o, "        <Name>{}</Name>", esc(&s.name));
        let _ = writeln!(o, "        <Area>{}</Area>", num(s.area));
        let _ = writeln!(o, "        <Volume>{}</Volume>", num(s.volume));
        let floor: Vec<P3> = s.outline.iter().map(|p| [p.0, p.1, s.z]).collect();
        planar(&mut o, "        ", &floor);
        let _ = writeln!(o, "        <CADObjectId>room:{}</CADObjectId>", s.room);
        let _ = writeln!(o, "      </Space>");
    }
    let mut seen = vec![];
    for s in &e.spaces {
        if !seen.contains(&s.level_id) {
            seen.push(s.level_id);
            let _ = writeln!(o, "      <BuildingStorey id=\"lv{}\">", s.level_id);
            let _ = writeln!(o, "        <Name>{}</Name>", esc(&s.level));
            let _ = writeln!(o, "        <Level>{}</Level>", num(s.z));
            let _ = writeln!(o, "      </BuildingStorey>");
        }
    }
    let _ = writeln!(o, "    </Building>");

    let mut n_open = 0;
    for (i, s) in e.surfaces.iter().enumerate() {
        let exposed = s.boundary == Boundary::Outdoors;
        let _ = writeln!(
            o,
            "    <Surface id=\"su{}\" surfaceType=\"{}\" constructionIdRef=\"con{}\" exposedToSun=\"{exposed}\">",
            i + 1,
            s.kind.gbxml(),
            s.construction + 1
        );
        let _ = writeln!(o, "      <Name>{}</Name>", esc(&format!("{} {}", e.spaces[s.space].name, s.source)));
        let _ = writeln!(o, "      <AdjacentSpaceId spaceIdRef=\"sp{}\"/>", e.spaces[s.space].room);
        if let Boundary::Space(q) = s.boundary {
            let _ = writeln!(o, "      <AdjacentSpaceId spaceIdRef=\"sp{}\"/>", e.spaces[q].room);
        }
        rectangular(&mut o, "      ", s.azimuth, s.origin, s.tilt, s.height, s.width);
        planar(&mut o, "      ", &s.poly);
        for op in &s.openings {
            n_open += 1;
            let kind = match op.kind {
                OpeningKind::Window => "FixedWindow",
                OpeningKind::Door => "NonSlidingDoor",
            };
            let _ = writeln!(
                o,
                "      <Opening id=\"op{n_open}\" openingType=\"{kind}\" constructionIdRef=\"con{}\" coordinatesAbsolute=\"true\">",
                op.construction + 1
            );
            let _ = writeln!(o, "        <Name>{}</Name>", esc(&op.source));
            // the lower left corner seen from outside is the second point
            rectangular(&mut o, "        ", s.azimuth, op.poly[1], s.tilt, op.height, op.width);
            planar(&mut o, "        ", &op.poly);
            let _ = writeln!(o, "        <CADObjectId>{}</CADObjectId>", esc(&op.source));
            let _ = writeln!(o, "      </Opening>");
        }
        let _ = writeln!(o, "      <CADObjectId>{}</CADObjectId>", esc(&s.source));
        let _ = writeln!(o, "    </Surface>");
    }
    let _ = writeln!(o, "  </Campus>");

    for (i, c) in e.constructions.iter().enumerate() {
        let _ = writeln!(o, "  <Construction id=\"con{}\">", i + 1);
        let _ = writeln!(o, "    <Name>{}</Name>", esc(&c.name));
        if let Some(u) = c.u {
            let _ = writeln!(o, "    <U-value unit=\"WPerSquareMeterK\">{}</U-value>", num(u));
        }
        let note = match (c.kind, c.default) {
            (ConKind::Air, _) => "Open boundary between two spaces",
            (_, true) => "No project type behind it: a value of the project or the country, or none",
            _ => "",
        };
        if !note.is_empty() {
            let _ = writeln!(o, "    <Description>{}</Description>", esc(note));
        }
        for &l in &c.layers {
            let _ = writeln!(o, "    <LayerId layerIdRef=\"ly{}\"/>", l + 1);
        }
        let _ = writeln!(o, "  </Construction>");
    }
    for (i, _) in e.materials.iter().enumerate() {
        let _ = writeln!(o, "  <Layer id=\"ly{}\">", i + 1);
        let _ = writeln!(o, "    <MaterialId materialIdRef=\"mt{}\"/>", i + 1);
        let _ = writeln!(o, "  </Layer>");
    }
    for (i, m) in e.materials.iter().enumerate() {
        let _ = writeln!(o, "  <Material id=\"mt{}\">", i + 1);
        let _ = writeln!(o, "    <Name>{}</Name>", esc(&m.name));
        let _ = writeln!(o, "    <Thickness unit=\"Meters\">{}</Thickness>", num(m.thickness));
        if let Some(k) = m.conductivity {
            let _ = writeln!(o, "    <Conductivity unit=\"WPerMeterK\">{}</Conductivity>", num(k));
        }
        if let Some(d) = m.density {
            let _ = writeln!(o, "    <Density unit=\"KgPerCubicM\">{}</Density>", num(d));
        }
        if let Some(c) = m.specific_heat {
            let _ = writeln!(o, "    <SpecificHeat unit=\"JPerKgK\">{}</SpecificHeat>", num(c));
        }
        let _ = writeln!(o, "  </Material>");
    }
    for (i, z) in e.zones.iter().enumerate() {
        let _ = writeln!(o, "  <Zone id=\"zn{}\">", i + 1);
        let _ = writeln!(o, "    <Name>{}</Name>", esc(&z.name));
        if let Some(id) = z.zone_id {
            let _ = writeln!(o, "    <CADObjectId>zone:{id}</CADObjectId>");
        }
        let _ = writeln!(o, "  </Zone>");
    }
    let _ = writeln!(o, "</gbXML>");
    o
}

// ---- schema-level check -----------------------------------------------------------------------

/// What [`check`] found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Found {
    pub spaces: usize,
    pub zones: usize,
    pub surfaces: usize,
    pub openings: usize,
    pub constructions: usize,
    pub materials: usize,
    pub storeys: usize,
    /// Sum of the Area of the Spaces.
    pub space_area: f64,
}

const SURFACE_TYPES: [&str; 15] = [
    "InteriorWall",
    "ExteriorWall",
    "Roof",
    "InteriorFloor",
    "ExposedFloor",
    "Shade",
    "UndergroundWall",
    "UndergroundSlab",
    "Ceiling",
    "Air",
    "UndergroundCeiling",
    "RaisedFloor",
    "SlabOnGrade",
    "FreestandingColumn",
    "EmbeddedColumn",
];
const OPENING_TYPES: [&str; 7] =
    ["FixedWindow", "OperableWindow", "FixedSkylight", "OperableSkylight", "SlidingDoor", "NonSlidingDoor", "Air"];

/// What the official schema would refuse before the schema runs: the root, the version and
/// units, unique ids, every reference naming an element of its kind, enumerated values,
/// the geometry of every surface and opening. (The schema itself is checked in CI.)
pub fn check(text: &str) -> Result<Found, String> {
    let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if root.tag_name().name() != "gbXML" || root.tag_name().namespace() != Some(NAMESPACE) {
        return Err("the root is not gbXML in the gbXML namespace".into());
    }
    if root.attribute("version") != Some(VERSION) {
        return Err(format!("version is not {VERSION}"));
    }
    for (a, v) in [
        ("temperatureUnit", "C"),
        ("lengthUnit", "Meters"),
        ("areaUnit", "SquareMeters"),
        ("volumeUnit", "CubicMeters"),
        ("useSIUnitsForResults", "true"),
    ] {
        if root.attribute(a) != Some(v) {
            return Err(format!("{a} is not {v}"));
        }
    }
    // ids by element name
    let mut ids: std::collections::HashMap<String, String> = Default::default();
    for n in root.descendants().filter(roxmltree::Node::is_element) {
        if let Some(id) = n.attribute("id") {
            if ids.insert(id.to_string(), n.tag_name().name().to_string()).is_some() {
                return Err(format!("id '{id}' is used twice"));
            }
            let ok = id.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
            if !ok {
                return Err(format!("id '{id}' is not an xsd:ID"));
            }
        }
    }
    for n in root.descendants().filter(roxmltree::Node::is_element) {
        for (attr, kind) in [
            ("constructionIdRef", "Construction"),
            ("zoneIdRef", "Zone"),
            ("buildingStoreyIdRef", "BuildingStorey"),
            ("layerIdRef", "Layer"),
            ("materialIdRef", "Material"),
            ("spaceIdRef", "Space"),
        ] {
            if let Some(r) = n.attribute(attr) {
                if ids.get(r).map(String::as_str) != Some(kind) {
                    return Err(format!("{attr}='{r}' is no {kind}"));
                }
            }
        }
    }
    let count = |name: &str| root.descendants().filter(|n| n.is_element() && n.tag_name().name() == name).count();
    let mut f = Found {
        spaces: count("Space"),
        zones: count("Zone"),
        surfaces: count("Surface"),
        openings: count("Opening"),
        constructions: count("Construction"),
        materials: count("Material"),
        storeys: count("BuildingStorey"),
        space_area: 0.0,
    };
    let child = |n: roxmltree::Node<'_, '_>, name: &str| -> Option<String> {
        n.children().find(|c| c.is_element() && c.tag_name().name() == name).map(|c| c.text().unwrap_or("").trim().to_string())
    };
    let loop_of = |n: roxmltree::Node<'_, '_>| -> Result<usize, String> {
        let pts = n
            .descendants()
            .find(|c| c.is_element() && c.tag_name().name() == "PolyLoop")
            .ok_or("a PlanarGeometry has no PolyLoop")?
            .children()
            .filter(|c| c.is_element() && c.tag_name().name() == "CartesianPoint")
            .collect::<Vec<_>>();
        for p in &pts {
            let cs: Vec<_> = p.children().filter(|c| c.is_element() && c.tag_name().name() == "Coordinate").collect();
            if cs.len() != 3 || cs.iter().any(|c| parse_invariant(c.text().unwrap_or("")).is_none()) {
                return Err("a CartesianPoint has not three numbers".into());
            }
        }
        Ok(pts.len())
    };
    for n in root.descendants().filter(roxmltree::Node::is_element) {
        match n.tag_name().name() {
            "Space" => {
                let area: f64 = child(n, "Area").and_then(|a| parse_invariant(&a)).ok_or("a Space has no Area")?;
                if child(n, "Volume").and_then(|a| parse_invariant(&a)).is_none() {
                    return Err("a Space has no Volume".into());
                }
                if let Some(planar) = n.children().find(|c| c.is_element() && c.tag_name().name() == "PlanarGeometry") {
                    if loop_of(planar)? < 3 {
                        return Err("a Space has fewer than three points".into());
                    }
                }
                f.space_area += area;
            }
            "Surface" => {
                let t = n.attribute("surfaceType").unwrap_or("");
                if !SURFACE_TYPES.contains(&t) {
                    return Err(format!("surfaceType '{t}'"));
                }
                if n.attribute("constructionIdRef").is_none() {
                    return Err("a Surface has no constructionIdRef".into());
                }
                let adj = n.children().filter(|c| c.is_element() && c.tag_name().name() == "AdjacentSpaceId").count();
                if !(1..=2).contains(&adj) {
                    return Err(format!("a Surface has {adj} AdjacentSpaceId"));
                }
                let planar = n
                    .children()
                    .find(|c| c.is_element() && c.tag_name().name() == "PlanarGeometry")
                    .ok_or("a Surface has no PlanarGeometry")?;
                if loop_of(planar)? < 3 {
                    return Err("a Surface has fewer than three points".into());
                }
                if !n.children().any(|c| c.is_element() && c.tag_name().name() == "RectangularGeometry") {
                    return Err("a Surface has no RectangularGeometry".into());
                }
            }
            "Opening" => {
                let t = n.attribute("openingType").unwrap_or("");
                if !OPENING_TYPES.contains(&t) {
                    return Err(format!("openingType '{t}'"));
                }
                let planar = n
                    .children()
                    .find(|c| c.is_element() && c.tag_name().name() == "PlanarGeometry")
                    .ok_or("an Opening has no PlanarGeometry")?;
                if loop_of(planar)? < 3 {
                    return Err("an Opening has fewer than three points".into());
                }
            }
            "Construction" => {
                if let Some(u) = child(n, "U-value") {
                    match parse_invariant(&u) {
                        Some(x) if x > 0.0 => {}
                        _ => return Err(format!("U-value '{u}'")),
                    }
                }
            }
            _ => {}
        }
    }
    if f.spaces == 0 || f.surfaces < 4 {
        return Err("a gbXML campus needs spaces and at least four surfaces".into());
    }
    Ok(f)
}
