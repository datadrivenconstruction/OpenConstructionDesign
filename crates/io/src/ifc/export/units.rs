// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The project length unit of an export. The writer works in metres; the IfcUnitAssignment of a
//! file in another unit points to a new length unit, and every length that has no unit of its own
//! (points, profile sizes, elevations, layer thicknesses ...) is rescaled here, in one place.
//! Quantities and measures that name the metre unit explicitly stay as they are. A file with a
//! real number in an entity this table does not know is left in metres and says which.

use std::collections::BTreeSet;
use ddc_model::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use super::super::step::{real, TRAILER};
use super::post::Put;
use crate::job::CANCELLED;

/// Length unit of the exported file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LengthUnit {
    #[default]
    Metre,
    Millimetre,
    Centimetre,
    Foot,
    Inch,
}

impl LengthUnit {
    /// Metres in one unit.
    pub fn metres(self) -> f64 {
        match self {
            Self::Metre => 1.0,
            Self::Millimetre => 0.001,
            Self::Centimetre => 0.01,
            Self::Foot => 0.3048,
            Self::Inch => 0.0254,
        }
    }

    /// `m`, `mm`, `cm`, `ft` or `in` (also the long names).
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "m" | "metre" | "meter" => Self::Metre,
            "mm" | "millimetre" | "millimeter" => Self::Millimetre,
            "cm" | "centimetre" | "centimeter" => Self::Centimetre,
            "ft" | "foot" | "feet" => Self::Foot,
            "in" | "inch" => Self::Inch,
            _ => return None,
        })
    }

    /// The units of one metre.
    fn per_metre(self) -> f64 {
        match self {
            Self::Metre => 1.0,
            Self::Millimetre => 1000.0,
            Self::Centimetre => 100.0,
            Self::Foot => 1.0 / 0.3048,
            Self::Inch => 1.0 / 0.0254,
        }
    }
}

/// `opts` with the length unit settled: the one asked for, else the project's.
pub(super) fn with_project_unit(opts: &super::post::IfcOptions, model: &ddc_model::Model) -> super::post::IfcOptions {
    let unit = opts.length_unit.unwrap_or_else(|| {
        model.project_length_unit().ok().flatten().and_then(|u| LengthUnit::parse(&u)).unwrap_or_default()
    });
    super::post::IfcOptions { length_unit: Some(unit), ..opts.clone() }
}

/// Which arguments of a class hold lengths in the project unit.
enum Rule {
    /// Positions of scalar lengths.
    At(&'static [usize]),
    /// Every number of the first argument (coordinate lists).
    Coords,
    /// Typed lengths in a property value without a unit of its own.
    Prop,
    /// The scale of the map conversion: map units per project unit.
    Map,
    /// A quantity whose value at this position is in the project unit when it names no unit.
    Qty(usize),
    /// A measure that always names its unit.
    OwnUnit,
    /// No length among the reals (ratios, angles, parameters, areas and volumes: the area and
    /// volume units stay square and cubic metres).
    Plain,
}

fn rule(class: &str) -> Option<Rule> {
    use Rule::*;
    Some(match class {
        "IFCCARTESIANPOINT" | "IFCCARTESIANPOINTLIST2D" | "IFCCARTESIANPOINTLIST3D" => Coords,
        "IFCEXTRUDEDAREASOLID" | "IFCEXTRUDEDAREASOLIDTAPERED" => At(&[3]),
        "IFCRECTANGLEPROFILEDEF" | "IFCCIRCLEHOLLOWPROFILEDEF" => At(&[3, 4]),
        "IFCROUNDEDRECTANGLEPROFILEDEF" => At(&[3, 4, 5]),
        "IFCCIRCLEPROFILEDEF" => At(&[3]),
        "IFCISHAPEPROFILEDEF" | "IFCUSHAPEPROFILEDEF" | "IFCZSHAPEPROFILEDEF" => At(&[3, 4, 5, 6, 7, 8]),
        "IFCLSHAPEPROFILEDEF" | "IFCCSHAPEPROFILEDEF" => At(&[3, 4, 5, 6, 7]),
        "IFCTSHAPEPROFILEDEF" => At(&[3, 4, 5, 6, 7, 8, 9]),
        "IFCCIRCLE" | "IFCVECTOR" => At(&[1]),
        "IFCELLIPSE" | "IFCBOUNDINGBOX" => At(&[1, 2, 3]),
        "IFCMATERIALLAYER" => At(&[1]),
        "IFCMATERIALLAYERSETUSAGE" => At(&[3, 4]),
        "IFCBUILDINGSTOREY" => At(&[9]),
        "IFCBUILDING" => At(&[9, 10]),
        "IFCSWEPTDISKSOLID" => At(&[1, 2]),
        "IFCFIXEDREFERENCESWEPTAREASOLID" => At(&[3, 4]),
        "IFCMECHANICALFASTENER" => At(&[8, 9]),
        "IFCREINFORCINGBAR" => At(&[9, 11]),
        "IFCRELCONNECTSSTRUCTURALMEMBER" => At(&[8]),
        "IFCSTRUCTURALSURFACEMEMBER" => At(&[8]),
        "IFCSTRUCTURALLOADCONFIGURATION" => At(&[2]),
        "IFCSTRUCTURALLOADSINGLEDISPLACEMENT" => At(&[1, 2, 3]),
        "IFCSITE" => At(&[11]),
        "IFCSPACE" => At(&[10]),
        "IFCDOOR" | "IFCWINDOW" | "IFCDOORSTANDARDCASE" | "IFCWINDOWSTANDARDCASE" => At(&[8, 9]),
        "IFCSTAIRFLIGHT" => At(&[10, 11]),
        "IFCGEOMETRICREPRESENTATIONCONTEXT" => At(&[3]),
        "IFCPROPERTYSINGLEVALUE" | "IFCPROPERTYLISTVALUE" | "IFCPROPERTYENUMERATEDVALUE" => Prop,
        "IFCQUANTITYLENGTH" => Qty(3),
        "IFCMEASUREWITHUNIT" => OwnUnit,
        "IFCMAPCONVERSION" => Map,
        "IFCDIRECTION" | "IFCCOLOURRGB" | "IFCSURFACESTYLERENDERING" | "IFCREVOLVEDAREASOLID"
        | "IFCTRIMMEDCURVE" | "IFCQUANTITYAREA" | "IFCQUANTITYVOLUME" | "IFCQUANTITYCOUNT"
        | "IFCQUANTITYWEIGHT" | "IFCQUANTITYTIME" | "IFCCARTESIANTRANSFORMATIONOPERATOR2D"
        | "IFCCARTESIANTRANSFORMATIONOPERATOR3D" | "IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM"
        | "IFCSURFACESTYLESHADING" | "IFCBSPLINECURVEWITHKNOTS" | "IFCBSPLINESURFACEWITHKNOTS"
        | "IFCRATIONALBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINESURFACEWITHKNOTS"
        | "IFCTRIANGULATEDFACESET" | "IFCGEOMETRICREPRESENTATIONSUBCONTEXT"
        | "IFCBOUNDARYNODECONDITION" | "IFCDERIVEDUNITELEMENT" | "IFCSTRUCTURALLOADCASE"
        | "IFCSTRUCTURALLOADGROUP" | "IFCSTRUCTURALLOADSINGLEFORCE" | "IFCSTRUCTURALLOADLINEARFORCE"
        | "IFCSTRUCTURALLOADPLANARFORCE" | "IFCSTRUCTURALLOADTEMPERATURE"
        | "IFCRELASSIGNSTOGROUPBYFACTOR" => Plain,
        _ => return None,
    })
}

/// (start, end, is_real) of every number outside strings, references, enums and names.
fn numbers(s: &str) -> Vec<(usize, usize, bool)> {
    let b = s.as_bytes();
    let (mut i, mut out) = (0, vec![]);
    while i < b.len() {
        match b[i] {
            b'\'' => {
                i += 1;
                while i < b.len() {
                    if b[i] == b'\'' {
                        if b.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'#' => {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            b'.' if b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) => {
                i += 1;
                while i < b.len() && b[i] != b'.' {
                    i += 1;
                }
                i += 1;
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
            }
            c if c.is_ascii_digit() || ((c == b'-' || c == b'+') && b.get(i + 1).is_some_and(u8::is_ascii_digit)) => {
                let start = i;
                i += 1;
                let mut real = false;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                if b.get(i) == Some(&b'.') {
                    real = true;
                    i += 1;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if matches!(b.get(i), Some(b'E' | b'e')) {
                    let mut j = i + 1;
                    if matches!(b.get(j), Some(b'+' | b'-')) {
                        j += 1;
                    }
                    if b.get(j).is_some_and(u8::is_ascii_digit) {
                        real = true;
                        i = j;
                        while i < b.len() && b[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                out.push((start, i, real));
            }
            _ => i += 1,
        }
    }
    out
}

fn scaled(tok: &str, k: f64) -> String {
    let v: f64 = tok.parse().unwrap_or(0.0) * k;
    let r = (v * 1e9).round() / 1e9;
    real(if (v - r).abs() < 1e-9 * v.abs().max(1.0) { r } else { v })
}

/// `s` with every number scaled.
fn scale_all(s: &str, k: f64) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut at = 0;
    for (a, z, _) in numbers(s) {
        out.push_str(&s[at..a]);
        out.push_str(&scaled(&s[a..z], k));
        at = z;
    }
    out.push_str(&s[at..]);
    out
}

/// `s` with the number of every typed length (`IFCLENGTHMEASURE(1.5)`) scaled.
fn scale_typed(s: &str, k: f64) -> String {
    let mut out = s.to_string();
    for t in ["IFCNONNEGATIVELENGTHMEASURE(", "IFCPOSITIVELENGTHMEASURE(", "IFCLENGTHMEASURE("] {
        let mut from = 0;
        while let Some(p) = out[from..].find(t) {
            let a = from + p + t.len();
            let z = out[a..].find(')').map_or(out.len(), |e| a + e);
            let inner = scale_all(&out[a..z], k);
            out.replace_range(a..z, &inner);
            from = a + inner.len();
        }
    }
    out
}

/// Top-level arguments of an entity's parentheses, as (start, end) in `body`.
fn split(body: &str) -> Vec<(usize, usize)> {
    let b = body.as_bytes();
    let (mut depth, mut from, mut out, mut i) = (0, 0, vec![], 0);
    while i < b.len() {
        match b[i] {
            b'\'' => {
                i += 1;
                while i < b.len() {
                    if b[i] == b'\'' {
                        if b.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => {
                out.push((from, i));
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push((from, b.len()));
    out
}

/// What a first pass over the DATA lines finds: it decides whether and how the file converts.
#[derive(Default)]
struct Found {
    max: u32,
    unknown: BTreeSet<String>,
    assign: Option<String>,
    len_unit: Option<String>,
}

/// One DATA line in `unit` (newline kept): Some when it changes. Notes in `found` what
/// decides the conversion.
fn line_in(line: &str, unit: LengthUnit, k: f64, found: &mut Found) -> Option<String> {
    let t = line.trim_end();
    let (id, def) = t.strip_prefix('#').and_then(|l| l.split_once('='))?;
    found.max = found.max.max(id.parse().unwrap_or(0));
    let open = def.find('(')?;
    let class = &def[..open];
    let inner = &def[open + 1..def.rfind(");").unwrap_or(def.len())];
    if class == "IFCSIUNIT" && inner.starts_with("*,.LENGTHUNIT.,$,.METRE.") {
        found.len_unit = Some(format!("#{id}"));
    }
    if class == "IFCUNITASSIGNMENT" {
        found.assign = Some(format!("#{id}"));
    }
    let new_args: Option<String> = match rule(class) {
        None => {
            if numbers(inner).iter().any(|n| n.2) {
                found.unknown.insert(class.to_string());
            }
            None
        }
        Some(Rule::Plain | Rule::OwnUnit) => None,
        Some(Rule::Qty(at)) => {
            let args = split(inner);
            let no_unit = args.get(2).is_some_and(|&(a, z)| inner[a..z].trim() == "$");
            args.get(at).filter(|_| no_unit).map(|&(a, z)| format!("{}{}{}", &inner[..a], scale_all(&inner[a..z], k), &inner[z..]))
        }
        Some(Rule::Coords) => Some(scale_all(inner, k)),
        Some(Rule::At(ix)) => {
            let args = split(inner);
            let mut s = String::with_capacity(inner.len() + 8);
            for (n, &(a, z)) in args.iter().enumerate() {
                if n > 0 {
                    s.push(',');
                }
                let tok = &inner[a..z];
                s.push_str(&if ix.contains(&n) && numbers(tok).iter().any(|x| x.2) { scale_all(tok, k) } else { tok.to_string() });
            }
            Some(s)
        }
        Some(Rule::Prop) => {
            let args = split(inner);
            let own_unit = args.get(3).is_some_and(|&(a, z)| inner[a..z].trim() != "$");
            (!own_unit).then(|| scale_typed(inner, k))
        }
        Some(Rule::Map) => {
            let args = split(inner);
            let mut s = String::with_capacity(inner.len() + 8);
            for (n, &(a, z)) in args.iter().enumerate() {
                if n > 0 {
                    s.push(',');
                }
                let tok = &inner[a..z];
                if n == 7 {
                    // map units per project unit
                    let v: f64 = if tok.trim() == "$" { 1.0 } else { tok.trim().parse().unwrap_or(1.0) };
                    s.push_str(&real(v * unit.metres()));
                } else {
                    s.push_str(tok);
                }
            }
            Some(s)
        }
    };
    new_args.map(|a| format!("#{id}={class}({a});\n"))
}

/// The new length unit: its entities (written before the end of DATA) and the unit
/// assignment that names it.
struct Plan {
    /// Start of the unit assignment line.
    marker: String,
    len: String,
    new: u32,
    added: String,
}

fn plan(found: Found, unit: LengthUnit) -> Result<Plan, String> {
    if !found.unknown.is_empty() {
        let l: Vec<_> = found.unknown.into_iter().collect();
        return Err(format!("these entities carry lengths this export cannot rescale: {}", l.join(", ")));
    }
    let (Some(assign), Some(len)) = (found.assign, found.len_unit) else {
        return Err("the file has no length unit to replace".into());
    };
    // the new unit goes in the unit assignment only; quantities and map units keep the metre
    let new = found.max + 1;
    let mut added = String::new();
    let def = match unit {
        LengthUnit::Millimetre => "IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)".to_string(),
        LengthUnit::Centimetre => "IFCSIUNIT(*,.LENGTHUNIT.,.CENTI.,.METRE.)".to_string(),
        LengthUnit::Foot | LengthUnit::Inch => {
            let (name, m) = if unit == LengthUnit::Foot { ("FOOT", 0.3048) } else { ("INCH", 0.0254) };
            added.push_str(&format!("#{}=IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0);\n", new + 1));
            added.push_str(&format!("#{}=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE({}),{len});\n", new + 2, real(m)));
            format!("IFCCONVERSIONBASEDUNIT(#{},.LENGTHUNIT.,'{name}',#{})", new + 1, new + 2)
        }
        LengthUnit::Metre => return Err("the file is in metres already".into()),
    };
    added.push_str(&format!("#{new}={def};\n"));
    Ok(Plan { marker: format!("{assign}=IFCUNITASSIGNMENT("), len, new, added })
}

impl Plan {
    /// `line` as written: the unit assignment names the new length unit.
    fn assigned(&self, line: String) -> String {
        if !line.starts_with(&self.marker) {
            return line;
        }
        let Some(end) = line.find(");") else { return line };
        let (len, new) = (&self.len, self.new);
        let list = line[..end].replacen(&format!("{len},"), &format!("#{new},"), 1).replacen(&format!("{len})"), &format!("#{new})"), 1);
        format!("{list}{}", &line[end..])
    }

    /// One DATA line written: the new unit goes before the end of the section.
    fn write(&self, line: &str, unit: LengthUnit, k: f64, ended: &mut bool, out: &mut dyn Put) {
        if !*ended && line == "ENDSEC;\n" {
            out.put(&self.added);
            *ended = true;
        }
        let l = line_in(line, unit, k, &mut Found::default()).unwrap_or_else(|| line.to_string());
        out.put(&self.assigned(l));
    }
}

/// `file` with its length unit changed to `unit`. `Err` lists the entity classes this does not
/// know that carry real numbers; nothing is changed then.
pub(super) fn convert(file: &str, unit: LengthUnit) -> Result<String, String> {
    if unit == LengthUnit::Metre {
        return Ok(file.to_string());
    }
    let k = unit.per_metre();
    let (head, rest) = file.split_once("DATA;\n").ok_or("no DATA section")?;
    let mut found = Found::default();
    for line in rest.split_inclusive('\n') {
        line_in(line, unit, k, &mut found);
    }
    let plan = plan(found, unit)?;
    let mut out = String::with_capacity(file.len() + 256);
    out.push_str(head);
    out.push_str("DATA;\n");
    let mut ended = false;
    for line in rest.split_inclusive('\n') {
        plan.write(line, unit, k, &mut ended, &mut out);
    }
    if !ended {
        out.push_str(&plan.added);
        out.push_str(TRAILER);
    }
    Ok(out)
}

/// Calls `each` with every line of `src` (newline kept) and whether it is past `DATA;`;
/// `stop` gets the bytes read so far and ends the pass with [`CANCELLED`] when it says so.
fn each_line(src: &mut dyn BufRead, each: &mut dyn FnMut(&str, bool), stop: &dyn Fn(u64) -> bool) -> Result<(), String> {
    let (mut l, mut data, mut at) = (String::new(), false, 0u64);
    loop {
        l.clear();
        let n = src.read_line(&mut l).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        at += n as u64;
        if stop(at) {
            return Err(CANCELLED.into());
        }
        each(&l, data);
        data |= l == "DATA;\n";
    }
}

/// [`convert`] of the file `src` into `out` in two passes over the file, neither of which
/// holds it: the first decides, the second writes. `Ok(Some(why))`: the file cannot convert,
/// `out` got nothing. `stop` gets the bytes read of both passes (twice the file size in all).
pub(super) fn convert_file(
    src: &Path,
    unit: LengthUnit,
    out: &mut dyn Put,
    stop: &dyn Fn(u64) -> bool,
) -> Result<Option<String>, String> {
    let k = unit.per_metre();
    let len = ddc_model::fs::metadata(src).map_err(|e| e.to_string())?.len();
    let open = || -> Result<BufReader<File>, String> {
        Ok(BufReader::with_capacity(1 << 20, File::open(src).map_err(|e| e.to_string())?))
    };
    let mut found = Found::default();
    each_line(
        &mut open()?,
        &mut |l, data| {
            if data {
                line_in(l, unit, k, &mut found);
            }
        },
        stop,
    )?;
    let plan = match plan(found, unit) {
        Ok(p) => p,
        Err(why) => return Ok(Some(why)),
    };
    let mut ended = false;
    each_line(
        &mut open()?,
        &mut |l, data| {
            if data {
                plan.write(l, unit, k, &mut ended, &mut *out);
            } else {
                out.put(l);
            }
        },
        &|n| stop(len + n),
    )?;
    if !ended {
        return Err("file is cut short: no end marker".into());
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const FILE: &str = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#2=IFCUNITASSIGNMENT((#1));\n\
#3=IFCCARTESIANPOINT((1.5,2.,0.));\n#4=IFCDIRECTION((0.,1.,0.));\n\
#5=IFCEXTRUDEDAREASOLID(#6,#7,#4,3.);\n#8=IFCPROPERTYSINGLEVALUE('H',$,IFCLENGTHMEASURE(2.5),$);\n\
ENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn lengths_without_a_unit_of_their_own_are_scaled_and_directions_are_not() {
        let t = convert(FILE, LengthUnit::Millimetre).unwrap();
        assert!(t.contains("#3=IFCCARTESIANPOINT((1500.,2000.,0.));"), "{t}");
        assert!(t.contains("#4=IFCDIRECTION((0.,1.,0.));"), "{t}");
        assert!(t.contains("#5=IFCEXTRUDEDAREASOLID(#6,#7,#4,3000.);"), "{t}");
        assert!(t.contains("IFCLENGTHMEASURE(2500.)"), "{t}");
        assert!(t.contains("#2=IFCUNITASSIGNMENT((#9));"), "{t}");
        assert!(t.contains("#9=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);"), "{t}");
        assert!(t.ends_with("ENDSEC;\nEND-ISO-10303-21;\n"));
    }

    #[test]
    fn a_class_the_table_does_not_know_stops_the_conversion() {
        let f = FILE.replace("#4=IFCDIRECTION((0.,1.,0.));", "#4=IFCBSPLINECURVE(3,(#3),.UNSPECIFIED.,.F.,.F.,1.5);");
        let e = convert(&f, LengthUnit::Millimetre).unwrap_err();
        assert!(e.contains("IFCBSPLINECURVE"), "{e}");
    }

    /// The IFC4X3 schema: per entity, its direct supertype and its own attributes with their types.
    fn schema() -> (BTreeMap<String, (Option<String>, Vec<String>)>, BTreeMap<String, String>) {
        let exp = crate::ifc::schema_exp_test::ifc4x3_exp();
        let (mut ents, mut types) = (BTreeMap::new(), BTreeMap::new());
        for block in exp.split("END_TYPE;") {
            if let Some((name, def)) = block.split("TYPE ").last().and_then(|t| t.split_once(" = ")) {
                types.insert(name.trim().to_string(), def.split(";\n").next().unwrap_or("").to_string());
            }
        }
        for block in exp.split("END_ENTITY;") {
            let Some(at) = block.find("ENTITY ") else { continue };
            let block = &block[at + 7..];
            let name = block.split(|c: char| c == ';' || c.is_whitespace()).next().unwrap().to_ascii_uppercase();
            let own = ["\n WHERE", "\n DERIVE", "\n INVERSE", "\n UNIQUE"].iter().filter_map(|k| block.find(k)).min().unwrap_or(block.len());
            let sup = block[..own].split_once("SUBTYPE OF (").map(|(_, r)| r.split(')').next().unwrap().trim().to_ascii_uppercase());
            let attrs = block[..own]
                .lines()
                .skip(1)
                // `SELF\Ifc...` redeclares an inherited attribute and takes no new position
                .filter_map(|l| l.strip_prefix('\t').filter(|l| !l.starts_with("SELF")).and_then(|l| l.split_once(" : ")))
                .map(|(_, t)| t.trim_end_matches(';').to_string())
                .collect();
            ents.insert(name, (sup, attrs));
        }
        (ents, types)
    }

    /// Whether `ty` (through defined types, selects and aggregates) holds one of `want`.
    fn holds(ty: &str, types: &BTreeMap<String, String>, want: &[&str], seen: &mut BTreeSet<String>) -> bool {
        ty.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| w.starts_with("Ifc")).any(|w| {
            want.contains(&w) || (seen.insert(w.to_string()) && types.get(w).is_some_and(|d| holds(d, types, want, seen)))
        })
    }

    const LENGTHS: &[&str] = &["IfcLengthMeasure", "IfcPositiveLengthMeasure", "IfcNonNegativeLengthMeasure"];
    const AREAS: &[&str] = &["IfcAreaMeasure", "IfcVolumeMeasure"];

    #[test]
    fn every_class_the_exporter_writes_with_a_length_area_or_volume_has_a_rescale_row() {
        let (ents, types) = schema();
        assert!(ents.len() > 800 && ents.contains_key("IFCWALL"), "schema not read: {} entities", ents.len());
        // every entity class named anywhere in the exporter's source: a superset of any corpus
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/ifc");
        let mut files = vec![std::path::PathBuf::from(format!("{dir}/export.rs"))];
        files.extend(ddc_model::fs::read_dir(format!("{dir}/export")).unwrap().map(|e| e.unwrap().path()));
        let mut written = BTreeSet::new();
        for f in files.iter().filter(|f| f.extension().is_some_and(|e| e == "rs")) {
            let src = ddc_model::fs::read_to_string(f).unwrap();
            for (i, _) in src.match_indices("\"IFC") {
                let name: String = src[i + 1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                if ents.contains_key(&name) {
                    written.insert(name);
                }
            }
        }
        assert!(written.len() > 100 && written.contains("IFCEXTRUDEDAREASOLID"), "{written:?}");
        let mut bad = vec![];
        for class in &written {
            let mut chain = vec![];
            let mut c = Some(class.clone());
            while let Some(n) = c {
                let (sup, own) = &ents[&n];
                chain.splice(0..0, own.iter().cloned());
                c = sup.clone();
            }
            let lengths: Vec<usize> = (0..chain.len()).filter(|&i| holds(&chain[i], &types, LENGTHS, &mut BTreeSet::new())).collect();
            let areas = chain.iter().any(|t| holds(t, &types, AREAS, &mut BTreeSet::new()));
            match rule(class) {
                None if !lengths.is_empty() || areas => bad.push(format!("{class}: no row; lengths at {lengths:?}")),
                Some(Rule::Plain) if !lengths.is_empty() => bad.push(format!("{class}: Plain, but lengths at {lengths:?}")),
                Some(Rule::At(ix)) => {
                    let miss: Vec<_> = lengths.iter().filter(|i| !ix.contains(i)).collect();
                    if !miss.is_empty() {
                        bad.push(format!("{class}: lengths at {miss:?} are not rescaled"));
                    }
                }
                _ => {}
            }
        }
        assert!(bad.is_empty(), "a length written in metres into a file of another unit:\n{}", bad.join("\n"));
    }

    #[test]
    fn metres_are_left_alone() {
        assert_eq!(convert(FILE, LengthUnit::Metre).unwrap(), FILE);
    }
}
