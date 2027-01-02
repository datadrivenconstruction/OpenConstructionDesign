// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Writers. Every write goes to a sibling temporary file and is renamed into place, and
//! nothing is ever written over an input file.

use std::path::{Path, PathBuf};

use ddc_io::ifc::{IfcOptions, IfcSchema, LengthUnit};
use ddc_io::meshx::{MeshSet, Units};
use ddc_io::step::write::Schema;
use ddc_io::threemf::Unit;
use ddc_model::Model;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `None`: the schema of an IFC input, IFC4X3_ADD2 for any other input; then the length
    /// unit of the file (`ifc:mm`); without one the project's, the metre when it has none.
    Ifc(Option<IfcSchema>, Option<LengthUnit>),
    Xlsx,
    Csv,
    /// Binary STL of the model-level bodies.
    Stl(Units),
    /// OBJ with an MTL next to it, one group per element.
    Obj(Units),
    /// Plans per level, two sections and the 3D faces.
    #[cfg(feature = "dxf-export")]
    Dxf(Units),
    /// Exact B-rep (STEP AP214 or AP242): typed solids with their faces, other elements as
    /// planar polyhedra; millimetres by default.
    Step(Schema, Units),
    /// 3MF core: one object per element, colours, a watertight check.
    ThreeMf(Unit),
    /// COBie handover workbook (xlsx): Facility, Floor, Space, Type, Component, Contact.
    Cobie,
    /// Analytical energy model as gbXML 7.03: spaces, surfaces, openings, constructions, zones.
    Gbxml,
    /// Analytical energy model as an EnergyPlus 24.2 input file (IDF).
    Idf,
    /// Estimate workbook (xlsx): summary, quantities by material and storey, rows by layer.
    Estimate,
    /// One SVG per sheet: the first at the output path, the others beside it.
    Svg,
    /// Every sheet as one page of a single PDF.
    Pdf,
    /// Every sheet as a layout of one DWG (AC1015).
    Dwg,
    /// Binary glTF of the model-level bodies.
    Glb,
    /// OBJ or GLB with the reinforcing bars as bodies of their own (`obj+rebar`, `glb+rebar`).
    ObjRebar(Units),
    GlbRebar,
    /// The operation journal, oldest first: JSON array of entries.
    Journal,
    /// The operation journal, oldest first, one CSV row per entry.
    JournalCsv,
    /// The project in the format of an earlier release (`ddc:1.6`); what that release has no
    /// place for is listed as warnings.
    Ddc(&'static ddc_model::compat::Release),
}

impl Format {
    pub fn parse(s: &str) -> Result<Self, String> {
        let low = s.to_ascii_lowercase();
        let (base, unit_text) = match low.split_once(':') {
            Some((b, u)) => (b.to_string(), Some(u.to_string())),
            None => (low.clone(), None),
        };
        if base == "ddc" {
            let names: Vec<&str> = ddc_model::compat::RELEASES.iter().map(|r| r.name).collect();
            let want = || format!("'{s}': name the release to save for, e.g. ddc:{}", names.join(" or ddc:"));
            let r = unit_text.as_deref().ok_or_else(want)?;
            return ddc_model::compat::release(r).map(Self::Ddc).ok_or_else(want);
        }
        if let Some(schema) = match base.as_str() {
            "ifc" => Some(None),
            "ifc2x3" => Some(Some(IfcSchema::Ifc2x3)),
            "ifc4" => Some(Some(IfcSchema::Ifc4)),
            "ifc4x3" => Some(Some(IfcSchema::Ifc4x3)),
            _ => None,
        } {
            let unit = match &unit_text {
                None => None,
                Some(t) => Some(LengthUnit::parse(t).ok_or_else(|| format!("unknown unit '{t}' in '{s}': expected m, mm, cm, ft or in"))?),
            };
            return Ok(Self::Ifc(schema, unit));
        }
        if base == "3mf" {
            let u = match &unit_text {
                None => Unit::default(),
                Some(t) => Unit::parse(t).ok_or_else(|| format!("unknown unit '{t}' in '{s}': expected um, mm, cm, in, ft or m"))?,
            };
            return Ok(Self::ThreeMf(u));
        }
        let unit = match &unit_text {
            None => None,
            Some(u) => Some(Units::parse(u).ok_or_else(|| format!("unknown unit '{u}' in '{s}': expected m or mm"))?),
        };
        let u = unit.unwrap_or_default();
        match base.as_str() {
            "step" | "stp" | "step214" => return Ok(Self::Step(Schema::Ap214, unit.unwrap_or(Units::Millimetre))),
            "step242" => return Ok(Self::Step(Schema::Ap242, unit.unwrap_or(Units::Millimetre))),
            "stl" => return Ok(Self::Stl(u)),
            "obj" => return Ok(Self::Obj(u)),
            "obj+rebar" => return Ok(Self::ObjRebar(u)),
            #[cfg(feature = "dxf-export")]
            "dxf" => return Ok(Self::Dxf(u)),
            _ if unit.is_some() => return Err(format!("'{s}': only ifc, stl, obj, step, 3mf and dxf take a unit")),
            _ => {}
        }
        match low.as_str() {
            "xlsx" => Ok(Self::Xlsx),
            "csv" => Ok(Self::Csv),
            "estimate" => Ok(Self::Estimate),
            "cobie" => Ok(Self::Cobie),
            "gbxml" => Ok(Self::Gbxml),
            "idf" | "energyplus" => Ok(Self::Idf),
            "svg" => Ok(Self::Svg),
            "pdf" => Ok(Self::Pdf),
            "dwg" => Ok(Self::Dwg),
            "glb" => Ok(Self::Glb),
            "glb+rebar" => Ok(Self::GlbRebar),
            "journal" => Ok(Self::Journal),
            "journal-csv" => Ok(Self::JournalCsv),
            o => Err(format!(
                "unknown export format '{o}': expected ifc, ifc2x3, ifc4, ifc4x3, xlsx, estimate, cobie, gbxml, idf, csv, stl, obj, obj+rebar, step, step242, 3mf, svg, pdf, dwg, glb, glb+rebar, journal, journal-csv or ddc:<release>{}",
                if cfg!(feature = "dxf-export") { " or dxf" } else { "" }
            )),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Ifc(None, _) => "ifc",
            Self::Ifc(Some(IfcSchema::Ifc2x3), _) => "ifc2x3",
            Self::Ifc(Some(IfcSchema::Ifc4), _) => "ifc4",
            Self::Ifc(Some(IfcSchema::Ifc4x3), _) => "ifc4x3",
            Self::Xlsx => "xlsx",
            Self::Csv => "csv",
            Self::Estimate => "estimate",
            Self::Cobie => "cobie",
            Self::Gbxml => "gbxml",
            Self::Idf => "idf",
            Self::Stl(_) => "stl",
            Self::Obj(_) | Self::ObjRebar(_) => "obj",
            #[cfg(feature = "dxf-export")]
            Self::Dxf(_) => "dxf",
            Self::Step(Schema::Ap214, _) => "step",
            Self::Step(Schema::Ap242, _) => "step242",
            Self::ThreeMf(_) => "3mf",
            Self::Svg => "svg",
            Self::Pdf => "pdf",
            Self::Dwg => "dwg",
            Self::Glb | Self::GlbRebar => "glb",
            Self::Journal => "journal",
            Self::JournalCsv => "journal-csv",
            Self::Ddc(_) => "ddc",
        }
    }
}

/// Path made absolute and comparable even when the file does not exist yet.
fn resolved(p: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(p) {
        return c;
    }
    let name = p.file_name().map(|n| n.to_owned()).unwrap_or_default();
    let dir = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::canonicalize(dir)
        .map(|d| d.join(&name))
        .unwrap_or_else(|_| p.to_path_buf())
}

/// Paths that differ only by case count as one file on every OS: projects move between
/// case-insensitive and case-sensitive file systems, where such twins would collide.
pub fn same_file(a: &Path, b: &Path) -> bool {
    let (x, y) = (resolved(a), resolved(b));
    x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase()
}

/// Refuses an output that is (or may be) one of the inputs. Returns the reason.
pub fn check_out(out: &Path, inputs: &[&Path]) -> Result<(), String> {
    match inputs.iter().find(|i| same_file(out, i)) {
        Some(i) => Err(format!("refusing to overwrite input file {}", i.display())),
        None => Ok(()),
    }
}

/// An existing output is kept unless `force`: a script or batch must not destroy a file the
/// caller never named as replaceable.
pub fn check_new(out: &Path, companions: &[&Path], force: bool) -> Result<(), String> {
    if force {
        return Ok(());
    }
    match std::iter::once(out).chain(companions.iter().copied()).find(|p| p.exists()) {
        Some(p) => Err(format!("{} exists: pass --force (or --overwrite) to replace it", p.display())),
        None => Ok(()),
    }
}

/// The journal oldest first: the model's own read, so the CLI and the interface list the same.
fn journal_rows(m: &Model) -> Result<Vec<ddc_model::JournalEntry>, String> {
    let n = m.journal_len().map_err(|e| e.to_string())?;
    let mut rows = m.journal(n).map_err(|e| e.to_string())?;
    rows.sort_by_key(|r| r.seq);
    Ok(rows)
}

fn actor_kind(e: &ddc_model::JournalEntry) -> String {
    e.actor
        .as_ref()
        .and_then(|a| serde_json::to_value(a).ok())
        .and_then(|v| v["kind"].as_str().map(String::from))
        .unwrap_or_default()
}

/// JSON array: `seq, kind, element, name, actor, title, why`, one object per journal entry.
pub fn journal_json(m: &Model) -> Result<String, String> {
    let rows: Vec<serde_json::Value> = journal_rows(m)?
        .iter()
        .map(|e| {
            serde_json::json!({
                "seq": e.seq, "kind": e.kind, "element": e.element, "name": e.name,
                "actor": actor_kind(e), "title": e.title, "why": e.why,
            })
        })
        .collect();
    serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())
}

/// CSV with the columns of [`journal_json`]; an empty cell is no value.
pub fn journal_csv(m: &Model) -> Result<String, String> {
    let f = |s: &str| ddc_geom::csv::field(s, ',').into_owned();
    let mut out = String::from("seq,kind,element,name,actor,title,why
");
    for e in journal_rows(m)? {
        let cells = [
            e.seq.to_string(),
            f(&e.kind),
            e.element.to_string(),
            f(e.name.as_deref().unwrap_or("")),
            f(&actor_kind(&e)),
            f(e.title.as_deref().unwrap_or("")),
            f(e.why.as_deref().unwrap_or("")),
        ];
        out += &cells.join(",");
        out.push('\n');
    }
    Ok(out)
}

/// A workbook format refuses an output not named `.xlsx`: spreadsheet programs open a file by
/// its extension, so `cobie.csv` holding a zip would not open.
fn check_extension(fmt: Format, out: &Path) -> Result<(), String> {
    let ext = out.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let wanted: &[&str] = match fmt {
        Format::Gbxml => &["gbxml", "xml"],
        Format::Idf => &["idf"],
        _ => &[],
    };
    if !wanted.is_empty() && !wanted.contains(&ext.as_str()) {
        return Err(format!("{} writes a .{} file: name the output .{}", fmt.name(), wanted[0], wanted[0]));
    }
    if !matches!(fmt, Format::Xlsx | Format::Cobie | Format::Estimate) {
        return Ok(());
    }
    if ext == "xlsx" {
        return Ok(());
    }
    Err(format!(
        "{} writes an XLSX workbook: name the output .xlsx, not {}",
        fmt.name(),
        if ext.is_empty() { "without an extension".to_string() } else { format!(".{ext}") }
    ))
}

/// Writes an energy export text to `tmp`; what the model left out or assumed comes back as warnings.
fn energy_file(r: Result<(String, ddc_io::energy::EnergyModel), String>, tmp: &Path) -> Result<Vec<String>, String> {
    let (text, e) = r?;
    std::fs::write(tmp, text).map_err(|e| e.to_string())?;
    Ok(e.warnings)
}

/// The MTL `mtllib` of `out` names; the overwrite guard must look at the same file.
fn obj_mtl(out: &Path) -> PathBuf {
    let stem = out.file_stem().map_or_else(|| "materials".into(), |n| n.to_string_lossy());
    out.with_file_name(ddc_io::obj::mtl_name(&stem))
}

/// Writes `fmt` of `m` to `out`; returns export warnings.
pub fn write(m: &Model, fmt: Format, out: &Path, force: bool) -> Result<Vec<String>, String> {
    write_from(m, fmt, out, None, force)
}

/// [`write`] for a model read from `source`: an IFC output keeps the schema of an IFC source
/// unless the format names one.
pub fn write_from(
    m: &Model,
    fmt: Format,
    out: &Path,
    source: Option<&Path>,
    force: bool,
) -> Result<Vec<String>, String> {
    let mtl = obj_mtl(out);
    let credit = ddc_io::site::web::export_credit(m);
    let credit_file = ddc_io::stl::credit_path(out);
    let companions: &[&Path] = match fmt {
        Format::Obj(_) | Format::ObjRebar(_) => &[&mtl],
        Format::Stl(_) if !credit.is_empty() => &[&credit_file],
        _ => &[],
    };
    check_new(out, companions, force)?;
    check_extension(fmt, out)?;
    let name = out
        .file_name()
        .ok_or("output has no file name")?
        .to_string_lossy();
    let tmp = out.with_file_name(format!(".{name}.ddc-tmp"));
    // the sheets are composed over a copy: it finds the linked models by the project file
    #[cfg(feature = "ai")]
    let _links = ddc_app::schedule::linked::home_of(source);
    let res = (|| -> Result<Vec<String>, String> {
        match fmt {
            Format::Ifc(schema, length_unit) => {
                // a project has no source schema: the newest one, as `ifc4x3`
                let schema = schema
                    .or_else(|| source.and_then(IfcSchema::of_file))
                    .unwrap_or(IfcSchema::Ifc4x3);
                let o = IfcOptions { schema, length_unit, ..Default::default() };
                let (text, warns) = ddc_io::ifc::export_ifc_with(m, &o)?;
                std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
                Ok(warns)
            }
            Format::Ddc(r) => m.save_for_release(&tmp, r.name).map(|rep| rep.lines()).map_err(|e| e.to_string()),
            Format::Xlsx => ddc_io::xlsx::export_xlsx(m, &tmp).map(|_| vec![]),
            // a total with a layer left out is a warning, in the model's language
            Format::Estimate => ddc_io::takeoff::write_estimate_xlsx(m, &tmp)
                .map(|e| e.note(&ddc_io::words::model_lang(m, "en")).into_iter().collect()),
            Format::Cobie => ddc_io::cobie::write_cobie_xlsx(m, &tmp).map(|_| vec![]),
            Format::Gbxml => energy_file(ddc_io::energy::export_gbxml(m), &tmp),
            Format::Idf => energy_file(ddc_io::energy::export_idf(m), &tmp),
            Format::Journal => std::fs::write(&tmp, journal_json(m)?)
                .map(|_| vec![])
                .map_err(|e| e.to_string()),
            Format::JournalCsv => std::fs::write(&tmp, journal_csv(m)?)
                .map(|_| vec![])
                .map_err(|e| e.to_string()),
            Format::Csv => ddc_io::table_csv::csv_file(m, &tmp).map(|_| vec![]),
            Format::Stl(u) => {
                let (set, warns) = MeshSet::from_model(m)?;
                ddc_io::stl::write_file(&set, u, &tmp)?;
                ddc_io::stl::write_credit(out, &credit)?;
                Ok(warns)
            }
            Format::Obj(u) | Format::ObjRebar(u) => {
                let (set, warns) = MeshSet::from_model_with(m, matches!(fmt, Format::ObjRebar(_)))?;
                // with --force too, the MTL of another OBJ is left alone
                let mtl_name = ddc_io::obj::free_mtl_name(out);
                let mtl = out.with_file_name(&mtl_name);
                let o = ddc_io::obj::ObjOptions { units: u, y_up: true };
                let (obj_text, mtl_text) = ddc_io::obj::write(&set, &mtl_name, o)?;
                std::fs::write(&tmp, ddc_io::obj::credited(obj_text, &credit)).map_err(|e| e.to_string())?;
                let mtl_tmp = mtl.with_file_name(format!(".{mtl_name}.ddc-tmp"));
                std::fs::write(&mtl_tmp, mtl_text).map_err(|e| e.to_string())?;
                std::fs::rename(&mtl_tmp, &mtl).map_err(|e| {
                    let _ = std::fs::remove_file(&mtl_tmp);
                    format!("{}: {e}", mtl.display())
                })?;
                Ok(warns)
            }
            #[cfg(feature = "dxf-export")]
            Format::Dxf(u) => {
                let (set, mut warns) = MeshSet::from_model(m)?;
                let levels: Vec<(String, f64)> = m
                    .level_list()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|l| (l.1, l.2))
                    .collect();
                let o = ddc_io::mesh_dxf::DxfOptions::standard(&set, &levels, u).with_credit(credit.clone());
                let st = ddc_io::mesh_dxf::write_file(&set, &o, &tmp)?;
                if st.lines == 0 {
                    warns.push("no plan or section line: the cuts miss every body".into());
                }
                Ok(warns)
            }
            Format::Step(schema, units) => {
                let (set, mut warns) = MeshSet::from_model(m)?;
                let w = ddc_io::step::write::WriteOptions {
                    schema,
                    units,
                    stamp: String::new(),
                };
                let title = out.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let o = ddc_io::exact::build::Opts::default();
                // all_solids: the model's solids and freeform patches join as exact parts
                let rep = ddc_io::exact::model::write_step(m, &set, true, &title, &w, &o, &tmp)?;
                warns.extend(rep.notes);
                Ok(warns)
            }
            Format::ThreeMf(unit) => {
                let (mut set, mut warns) = MeshSet::from_model(m)?;
                ddc_io::exact::model::add_solids(m, &mut set)?;
                let o = ddc_io::threemf::Options {
                    unit,
                    title: out.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    credit: credit.clone(),
                    ..Default::default()
                };
                let rep = ddc_io::threemf::write_file(&set, &o, &tmp)?;
                for p in rep.leaky() {
                    warns.push(format!(
                        "{}: not watertight ({} open, {} bad edges)",
                        p.name, p.open_edges, p.bad_edges
                    ));
                }
                Ok(warns)
            }
            Format::Svg => svg_sheets(m, out, &tmp, force),
            Format::Pdf => {
                let ids: Vec<i64> = export_sheet_list(m)?.iter().map(|s| s.0).collect();
                let mut index = ddc_io::sheets::SetIndex::of(m, &ids).map_err(|e| e.to_string())?;
                let file = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(|e| e.to_string())?);
                let mut book = ddc_io::pdf::PdfBook::new(file).map_err(|e| e.to_string())?;
                let warns = compose_each(m, |id, _, s, page| {
                    index.add_page(&mut book, id, &page, &s.links).map_err(|e| e.to_string())
                })?;
                index.finish(&mut book);
                book.finish().map_err(|e| e.to_string())?.into_inner().map_err(|e| e.to_string())?;
                Ok(warns)
            }
            Format::Dwg => {
                let sheets = export_sheet_list(m)?;
                if sheets.is_empty() {
                    return Err(NO_SHEET.into());
                }
                let f = dwg_of(m, sheets)?;
                std::fs::write(&tmp, f.bytes).map_err(|e| e.to_string())?;
                Ok(f.notes)
            }
            Format::Glb | Format::GlbRebar => {
                let (set, warns) = MeshSet::from_model_with(m, fmt == Format::GlbRebar)?;
                let title = out.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let mut g = ddc_io::gltf::Scene::new(&title);
                g.copyright = credit.clone();
                let mats: Vec<usize> = set.materials.iter().map(|x| g.material(&x.name, x.rgba, serde_json::Value::Null)).collect();
                let fallback = g.material("default", [0.8, 0.8, 0.8, 1.0], serde_json::Value::Null);
                for p in &set.parts {
                    let pos: Vec<[f32; 3]> = p.positions.iter().map(|v| v.map(|c| c as f32)).collect();
                    let mat = p.material.and_then(|i| mats.get(i).copied()).unwrap_or(fallback);
                    let extras = serde_json::json!({"ddc": {"category": p.category, "key": p.key}});
                    g.add_part(&p.name, mat, &pos, &p.triangles, extras);
                }
                if g.nodes.is_empty() {
                    return Err("the model has no body to write as glb: only model-level bodies are written without the editor".into());
                }
                ddc_io::gltf::write_glb_file(&g, &tmp)?;
                Ok(warns)
            }
        }
    })();
    match res {
        Ok(w) => {
            std::fs::rename(&tmp, out).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                e.to_string()
            })?;
            Ok(w)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// `--units`: the length units of sheet captions and level marks; without it the project's
/// `display_units` field, else metric.
pub static UNITS_ARG: std::sync::Mutex<Option<ddc_io::sheets::LengthUnits>> = std::sync::Mutex::new(None);

/// `imperial` or `metric` as `--units` and the project field spell it.
pub fn parse_units(v: &str) -> Result<ddc_io::sheets::LengthUnits, String> {
    match v.trim().to_ascii_lowercase().as_str() {
        "imperial" | "us" => Ok(ddc_io::sheets::LengthUnits::Imperial),
        "metric" | "si" => Ok(ddc_io::sheets::LengthUnits::Metric),
        _ => Err(format!("--units {v}: expected imperial or metric")),
    }
}

fn sheet_units(m: &Model) -> ddc_io::sheets::LengthUnits {
    if let Some(u) = UNITS_ARG.lock().ok().and_then(|g| *g) {
        return u;
    }
    m.project_fields()
        .ok()
        .and_then(|f| f.get(ddc_io::sheets::DISPLAY_UNITS_FIELD).and_then(|v| parse_units(v).ok()))
        .unwrap_or(ddc_io::sheets::LengthUnits::Metric)
}

/// `--auto-sheets`: svg and pdf of a model without sheets first get one plan sheet per level.
pub static AUTO_SHEETS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `--view plan:<level>`: svg and pdf write one plan sheet of this level instead of the sheets.
/// `--crs`: coordinate system the private copy is given before export, so IFC carries the
/// IfcProjectedCRS / IfcMapConversion and the site's latitude and longitude.
pub static CRS_CODE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Sets the stored site's coordinate system to the `--crs` value; the same `edit_georef` the
/// interface and the AI tools use. Nothing happens without the flag.
pub fn apply_crs(m: &mut Model) -> Result<(), String> {
    let Some(code) = CRS_CODE.lock().map_err(|e| e.to_string())?.clone() else { return Ok(()) };
    if !ddc_model::crs_code_valid(&code) {
        return Err(format!("--crs {code}: expected AUTHORITY:CODE, for example EPSG:25832"));
    }
    let e = ddc_model::GeoEdit { crs_code: Some(code), ..Default::default() };
    m.edit_georef(&e).map(|_| ()).map_err(|e| e.to_string())
}

/// When set, the first sheet of an SVG export is written as a PNG this many pixels wide, with the
/// text shaped as in the PDF (`ddc render --plan`).
pub static PICTURE_WIDTH: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);
pub static VIEW_LEVEL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Sheets made for `--view`: the only ones written.
static VIEW_SHEETS: std::sync::Mutex<Option<Vec<i64>>> = std::sync::Mutex::new(None);

/// Forgets the view and picture width of an earlier export in the same process.
pub(crate) fn reset_view() {
    *VIEW_LEVEL.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *VIEW_SHEETS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *PICTURE_WIDTH.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Reads `plan:<level>` of `--view`.
pub fn parse_view(v: &str) -> Result<String, String> {
    match v.split_once(':') {
        Some(("plan", l)) if !l.trim().is_empty() => Ok(l.trim().to_string()),
        _ => Err(format!("--view {v}: expected plan:<level name>")),
    }
}

pub fn is_sheet_format(f: Format) -> bool {
    matches!(f, Format::Svg | Format::Pdf | Format::Dwg)
}

/// Writes only the sheets with these numbers; a number no sheet has is an error.
pub(crate) fn only_sheets(m: &Model, numbers: &[&str]) -> Result<(), String> {
    let all = m.sheets().map_err(|e| e.to_string())?;
    let mut ids = vec![];
    for n in numbers {
        let Some((id, _)) = all.iter().find(|s| s.1.number == *n) else {
            let has: Vec<&str> = all.iter().map(|s| s.1.number.as_str()).collect();
            return Err(format!("no sheet has the number {n}; the project has: {}", has.join(", ")));
        };
        ids.push(*id);
    }
    *VIEW_SHEETS.lock().map_err(|e| e.to_string())? = Some(ids);
    Ok(())
}

/// Adds the plan sheets a sheet export needs to a private copy: the `--view` level, or one
/// per level for a model without sheets (`--auto-sheets`).
pub fn add_auto_sheets(m: &mut Model) -> Result<(), String> {
    let view = VIEW_LEVEL.lock().map_err(|e| e.to_string())?.clone();
    let tpl = ddc_model::SheetDef::new("A-101", "Plan");
    if let Some(name) = view {
        let levels = m.level_list().map_err(|e| e.to_string())?;
        let Some(l) = levels.iter().find(|l| l.1.trim().to_lowercase() == name.to_lowercase()) else {
            let names: Vec<&str> = levels.iter().map(|l| l.1.as_str()).collect();
            return Err(format!("--view plan:{name}: no such level; the model has {}", names.join(", ")));
        };
        let (scale, center) = fit_plans(m, &[l.0], &tpl)?;
        let (_, ids) = m.add_plan_sheet_set("View", &tpl, &[l.0], scale, center).map_err(|e| e.to_string())?;
        *VIEW_SHEETS.lock().map_err(|e| e.to_string())? = Some(ids);
        return Ok(());
    }
    if !m.sheets().map_err(|e| e.to_string())?.is_empty() {
        return Ok(());
    }
    let levels: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM level ORDER BY elevation, id").map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };
    if levels.is_empty() {
        return Err("--auto-sheets: the model has no level to make a plan sheet from".into());
    }
    let (scale, center) = fit_plans(m, &levels, &tpl)?;
    m.add_plan_sheet_set("Plans", &tpl, &levels, scale, center).map_err(|e| e.to_string())?;
    Ok(())
}

/// Preferred plan scale denominators, finest first.
const PLAN_SCALES: [f64; 20] = [
    20.0, 25.0, 30.0, 40.0, 50.0, 60.0, 75.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0, 400.0, 500.0, 600.0, 750.0, 1000.0, 1500.0, 2000.0,
];

/// Share of the free drawing area the largest plan may fill.
pub const PLAN_FILL_MAX: f64 = 0.85;

/// The finest scale at which the biggest level plan fills at most `PLAN_FILL_MAX` of the area
/// above the title block, and the sheet point that centres the plan in that area.
pub fn fit_plans(m: &Model, levels: &[i64], tpl: &ddc_model::SheetDef) -> Result<(f64, (f64, f64)), String> {
    let reg = ddc_io::sheets::Region::of(&tpl.standard, &tpl.paper).map_err(|e| e.0)?;
    let (x0, x1) = (reg.frame[0], reg.frame[2]);
    let (y0, y1) = (reg.stamp[1], reg.frame[3]);
    let (mut w, mut h) = (0.0f64, 0.0f64);
    for l in levels {
        let grids = m.grid_axes(Some(*l)).map_err(|e| e.to_string())?;
        let v = m
            .plan_view(&ddc_model::PlanViewSpec { level: *l, cut_height: ddc_model::DEFAULT_CUT, grids })
            .map_err(|e| e.to_string())?;
        let b = ddc_io::sheets::extent(&v);
        w = w.max(b[2] - b[0]);
        h = h.max(b[3] - b[1]);
    }
    let (aw, ah) = (x1 - x0 - 2.0 * PLAN_PAD, y1 - y0 - 2.0 * PLAN_PAD);
    let scale = PLAN_SCALES
        .iter()
        .copied()
        .find(|s| w * 1000.0 / s <= aw * PLAN_FILL_MAX.sqrt() && h * 1000.0 / s <= ah * PLAN_FILL_MAX.sqrt())
        .unwrap_or(PLAN_SCALES[PLAN_SCALES.len() - 1]);
    Ok((scale, ((x0 + x1) / 2.0, (y0 + y1) / 2.0)))
}

/// Margin kept between the plan and the frame, mm.
const PLAN_PAD: f64 = 8.0;

/// The sheets to write: the `--view` ones when given, else all.
fn export_sheet_list(m: &Model) -> Result<Vec<(i64, ddc_model::SheetDef)>, String> {
    let all = m.sheets().map_err(|e| e.to_string())?;
    let only = VIEW_SHEETS.lock().map_err(|e| e.to_string())?.clone();
    Ok(match only {
        Some(ids) => all.into_iter().filter(|(id, _)| ids.contains(id)).collect(),
        None => all,
    })
}

const NO_SHEET: &str = "the model has no sheet to write: svg, pdf and dwg export sheets, not views. Pass --auto-sheets (one plan per level) or --view plan:<level>, or add a sheet in the editor, save, and run again";

type Composed = (Vec<(i64, ddc_model::SheetDef, ddc_io::sheets::SheetDrawing, ddc_io::pdf::Sheet)>, Vec<String>);

/// The warning for something sheet `number` prints empty; one that is not merely an empty table
/// makes the export partial.
fn left_note(blank: bool, number: &str, what: &str) -> String {
    format!("{}{number}: {what}", if blank { "" } else { ddc_io::sheets::INCOMPLETE })
}

#[cfg(feature = "ai")]
fn dwg_of(m: &Model, sheets: Vec<(i64, ddc_model::SheetDef)>) -> Result<ddc_io::sheets::DwgFile, String> {
    let ids: Vec<i64> = sheets.iter().map(|s| s.0).collect();
    let (words, tables) = ddc_app::sheet_view::dwg_words(&sheet_editor(m)?, &ids);
    let mut b = ddc_io::sheets::DwgBuild::new(m, sheets)?.in_units(sheet_units(m)).in_words(words, tables);
    while !b.step(m)? {}
    b.finish()
}

#[cfg(not(feature = "ai"))]
fn dwg_of(m: &Model, sheets: Vec<(i64, ddc_model::SheetDef)>) -> Result<ddc_io::sheets::DwgFile, String> {
    ddc_io::sheets::model_to_dwg_in(m, sheets, sheet_units(m))
}

/// The editor over a private copy of `m`, in the units of this export: sheets written here are
/// composed by the same code as the window's.
#[cfg(feature = "ai")]
fn sheet_editor(m: &Model) -> Result<ddc_app::editor::Editor, String> {
    let copy = m.worker_copy().map_err(|e| e.to_string())?.open().map_err(|e| e.to_string())?;
    let mut ed = ddc_app::editor::Editor::over(copy).map_err(|e| e.to_string())?;
    ed.tool.units = match sheet_units(m) {
        ddc_io::sheets::LengthUnits::Imperial => ddc_app::units::Units::Imperial,
        ddc_io::sheets::LengthUnits::Metric => ddc_app::units::Units::Metric,
    };
    Ok(ed)
}

fn compose_sheets(m: &Model) -> Result<Composed, String> {
    let mut out = vec![];
    let warns = compose_each(m, |id, def, drawing, page| {
        out.push((id, def, drawing, page));
        Ok(())
    })?;
    Ok((out, warns))
}

/// Every sheet composed and handed to `each` in turn; returns the warnings.
#[cfg(feature = "ai")]
fn compose_each(
    m: &Model,
    mut each: impl FnMut(i64, ddc_model::SheetDef, ddc_io::sheets::SheetDrawing, ddc_io::pdf::Sheet) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let sheets = export_sheet_list(m)?;
    if sheets.is_empty() {
        return Err(NO_SHEET.into());
    }
    let ids: Vec<i64> = sheets.iter().map(|s| s.0).collect();
    let mut warns: Vec<String> = ddc_io::sheets::drawings_left_out(m).into_iter().collect();
    let mut next = ids.iter();
    ddc_app::sheet_view::export_pages_each(&sheet_editor(m)?, &ids, |p| {
        let id = next.next().copied().unwrap_or_default();
        warns.extend(p.unfilled.iter().enumerate().map(|(i, w)| left_note(i < p.blank, &p.def.number, w)));
        warns.extend(p.warnings.iter().map(|w| format!("{}: {w}", p.def.number)));
        let page = p.page();
        each(id, p.def, p.drawing, page)
    })?;
    Ok(warns)
}

/// A build without the editor crate: English sheet words and no project schedules.
#[cfg(not(feature = "ai"))]
fn compose_each(
    m: &Model,
    mut each: impl FnMut(i64, ddc_model::SheetDef, ddc_io::sheets::SheetDrawing, ddc_io::pdf::Sheet) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    use ddc_io::sheets::{Ctx, SheetRefs};
    let sheets = export_sheet_list(m)?;
    if sheets.is_empty() {
        return Err(NO_SHEET.into());
    }
    let refs = SheetRefs::load(m).map_err(|e| e.to_string())?;
    let none = |_: &str| -> Option<ddc_io::sheets::Table> { None };
    // the sheet labels the editor's English catalog gives (no UI crate in the batch tool)
    let catalog: Vec<serde_json::Value> = [
        include_str!("../../ui/data/i18n/en/sheets_issue.json"),
        include_str!("../../ui/data/i18n/en/dset.json"),
        include_str!("../../ui/data/i18n/en/names.json"),
    ]
    .iter()
    .filter_map(|t| serde_json::from_str(t).ok())
    .collect();
    let text = |k: &str| -> String {
        catalog
            .iter()
            .find_map(|c| c.get(k).and_then(|v| v.as_str()))
            .unwrap_or(k)
            .to_string()
    };
    let mut warns: Vec<String> = ddc_io::sheets::drawings_left_out(m).into_iter().collect();
    for (i, (id, def)) in sheets.iter().enumerate() {
        let ctx = Ctx {
            units: sheet_units(m),
            schedules: &none,
            index: Some((i + 1, sheets.len())),
            paper: None,
            text: &text,
            refs: Some(&refs),
        };
        let c = ddc_io::sheets::print_composed(m, *id, &ctx).map_err(|e| format!("{}: {e}", def.number))?;
        warns.extend(c.unfilled.iter().enumerate().map(|(i, w)| left_note(i < c.blank, &def.number, w)));
        warns.extend(c.warnings.iter().map(|w| format!("{}: {w}", def.number)));
        let page = c.drawing.to_pdf_sheet();
        each(*id, def.clone(), c.drawing, page)?;
    }
    Ok(warns)
}

/// Every sheet as SVG: the first to `first` (the temporary output), the others beside `out`
/// as `<stem>-<number>.svg`.
fn svg_sheets(m: &Model, out: &Path, first: &Path, force: bool) -> Result<Vec<String>, String> {
    use ddc_io::sheets::file_name;
    let (sheets, warns) = compose_sheets(m)?;
    let stem = out.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let beside = |number: &str, name: &str| {
        out.with_file_name(file_name("{stem}-{number}", number, name, "svg").replace("{stem}", &stem))
    };
    let others: Vec<PathBuf> = sheets.iter().skip(1).map(|(_, d, ..)| beside(&d.number, &d.name)).collect();
    let others: Vec<&Path> = others.iter().map(|p| p.as_path()).collect();
    check_new(out, &others, force)?;
    let picture_px = *PICTURE_WIDTH.lock().map_err(|e| e.to_string())?;
    for (i, (_, def, _, page)) in sheets.iter().enumerate() {
        let o = ddc_io::svg::Options {
            title: format!("{} {}", def.number, def.name).trim().to_string(),
            ..Default::default()
        };
        if let (0, Some(px)) = (i, picture_px) {
            let img = ddc_io::pdf::picture(page, f64::from(px) / page.width_mm.max(1.0));
            std::fs::write(first, ddc_io::svg::png(&img)?).map_err(|e| e.to_string())?;
            break;
        }
        let svg = ddc_io::svg::write(page, &o)?;
        if i == 0 {
            std::fs::write(first, svg).map_err(|e| e.to_string())?;
        } else {
            let p = beside(&def.number, &def.name);
            let tmp = p.with_file_name(format!(".{}.ddc-tmp", p.file_name().unwrap_or_default().to_string_lossy()));
            std::fs::write(&tmp, svg).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &p).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("{}: {e}", p.display())
            })?;
        }
    }
    Ok(warns)
}

#[cfg(test)]
mod fit_tests {
    use super::*;
    use ddc_model::{LayerSpec, WallSpec};

    fn box_model(w: f64, h: f64) -> (Model, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let c = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, 0.0)];
        for p in c.windows(2) {
            let s = WallSpec { a: p[0], b: p[1], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            m.add_wall(&s).unwrap();
        }
        (m, lv)
    }

    /// J2: a small and a large building both land on their sheet at a scale that fills 40-85 %
    /// of the free area, centred above the title block.
    #[test]
    fn auto_sheet_scale_fits_the_plan_to_the_sheet() {
        let tpl = ddc_model::SheetDef::new("A-101", "Plan");
        let reg = ddc_io::sheets::Region::of(&tpl.standard, &tpl.paper).unwrap();
        let area = (reg.frame[2] - reg.frame[0]) * (reg.frame[3] - reg.stamp[1]);
        for (w, h) in [(6.0, 4.0), (30.0, 20.0), (120.0, 80.0)] {
            let (m, lv) = box_model(w, h);
            let (scale, c) = fit_plans(&m, &[lv], &tpl).unwrap();
            let v = m
                .plan_view(&ddc_model::PlanViewSpec { level: lv, cut_height: ddc_model::DEFAULT_CUT, grids: vec![] })
                .unwrap();
            let b = ddc_io::sheets::extent(&v);
            let fill = (b[2] - b[0]) * (b[3] - b[1]) * 1e6 / (scale * scale) / area;
            assert!((0.4..=PLAN_FILL_MAX).contains(&fill), "{w}x{h}: 1:{scale} fills {fill:.2}");
            assert!(c.0 > reg.frame[0] && c.0 < reg.frame[2] && c.1 > reg.stamp[1] && c.1 < reg.frame[3], "{c:?}");
        }
    }

    /// A plan too large for the paper at the scale asked for is said, and what is proposed
    /// does hold it.
    #[test]
    fn a_view_the_frame_cuts_is_named_with_what_fits() {
        let dir = std::env::temp_dir().join(format!("ddc-cli-frame-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("a.pdf");
        let cut = |m: &Model| write(m, Format::Pdf, &out, true).unwrap().into_iter().find(|w| w.contains("cuts it at") || w.contains("covers it at"));
        for (w, h) in [(30.0, 20.0), (15.0, 11.0), (9.0, 12.0)] {
            let (mut m, lv) = box_model(w, h);
            let mut tpl = ddc_model::SheetDef::new("A-101", "Plan");
            tpl.paper = "A3".into();
            m.add_plan_sheet_set("Plans", &tpl, &[lv], 50.0, (210.0, 160.0)).unwrap();
            let Some(said) = cut(&m) else {
                assert!(w < 30.0, "a 30 m plan at 1:50 is cut on A3");
                continue;
            };
            let (sheet, def) = export_sheet_list(&m).unwrap().remove(0);
            let (view, was) = m.viewports(sheet).unwrap().remove(0);
            for fit in said.rsplit_once("at: ").expect("something fits").1.split(", ") {
                let (mut s, mut v) = (def.clone(), was.clone());
                match fit.strip_prefix("1:") {
                    Some(d) => v.scale = d.parse().unwrap(),
                    None => s.paper = fit.into(),
                }
                m.update_sheet(sheet, &s).unwrap();
                m.update_viewport(view, &v).unwrap();
                assert_eq!(cut(&m), None, "{w} x {h} m: proposed {fit} does not hold the plan");
            }
        }
        let (mut m, lv) = box_model(3000.0, 2000.0);
        m.add_plan_sheet_set("Plans", &ddc_model::SheetDef::new("A-101", "Plan"), &[lv], 50.0, (400.0, 300.0)).unwrap();
        let said = cut(&m).expect("cut");
        assert!(said.ends_with("No listed scale or paper holds it"), "{said}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A plan that lies inside the frame and under the title block is said to be under it.
    #[test]
    fn a_view_under_the_title_block_is_said_to_be_under_it() {
        let dir = std::env::temp_dir().join(format!("ddc-cli-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut said = vec![];
        // half a metre is 10 mm on the sheet: one of these heights is too tall to stand above the block
        for i in 0..11 {
            let (mut m, lv) = box_model(14.0, 7.0 + 0.5 * f64::from(i));
            let mut tpl = ddc_model::SheetDef::new("A-101", "Plan");
            tpl.paper = "A3".into();
            m.add_plan_sheet_set("Plans", &tpl, &[lv], 50.0, (210.0, 160.0)).unwrap();
            said.extend(write(&m, Format::Pdf, &dir.join("a.pdf"), true).unwrap());
        }
        let _ = std::fs::remove_dir_all(dir);
        assert!(said.iter().any(|w| w.contains("the title block covers it at 1:50 on A3")), "{said:?}");
    }

    #[test]
    fn mesh_formats_name_the_open_data_of_the_model() {
        use ddc_io::meshx::Units;
        let (mut m, _) = box_model(6.0, 4.0);
        let dir = std::env::temp_dir().join(format!("ddc-cli-credit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (stl, obj, step, glb) = (dir.join("a.stl"), dir.join("a.obj"), dir.join("a.step"), dir.join("a.glb"));
        let has = |p: &Path| String::from_utf8_lossy(&std::fs::read(p).unwrap()).contains("Copernicus EU-DEM");
        for ground in [false, true] {
            if ground {
                let points = vec![(-5.0, -5.0, 0.0), (9.0, -5.0, 0.0), (9.0, 9.0, 1.0), (-5.0, 9.0, 1.0)];
                let name = format!("{} Munich", ddc_io::site::web::MAP_TERRAIN);
                m.add_toposolid(&ddc_model::TopoSpec { name, thickness: 1.0, material: "earth".into(), points, ..Default::default() }).unwrap();
            }
            write(&m, Format::Stl(Units::Metre), &stl, true).unwrap();
            write(&m, Format::Obj(Units::Metre), &obj, true).unwrap();
            write(&m, Format::Step(Default::default(), Units::Metre), &step, true).unwrap();
            write(&m, Format::Glb, &glb, true).unwrap();
            assert_eq!([has(&obj), has(&step), has(&glb)], [ground; 3]);
            assert_eq!(dir.join("a.credits.txt").exists(), ground);
        }
        assert!(has(&dir.join("a.credits.txt")));
        // the text beside the STL is not replaced silently either
        std::fs::remove_file(&stl).unwrap();
        assert!(write(&m, Format::Stl(Units::Metre), &stl, false).unwrap_err().contains("a.credits.txt"));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod rebar_switch_tests {
    use super::*;
    use ddc_model::{BeamJoin, BeamSpec, Just, MemberShape, RebarHook, RebarLayout, RebarPath, RebarSetSpec};

    #[test]
    fn bars_are_written_only_when_asked_for() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let member_type = m.add_member_type("B", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
        let beam = BeamSpec {
            top_level: None,
            level,
            member_type,
            a: (0.0, 0.0, 3.0),
            b: (4.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Center,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        };
        let host = m.add_beam(&beam).unwrap();
        let rtype = m.rebar_types().unwrap()[0].id;
        let layout = RebarLayout::Stirrup { rule: RebarPath::MaxSpacing(0.2), hook: RebarHook::H135 };
        m.add_rebar_sets(&[RebarSetSpec { host_kind: "beam".into(), host, rtype, layout, mark: None }]).unwrap();
        let dir = std::env::temp_dir().join(format!("ddc-cli-rebar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, asked) in [("obj", false), ("obj+rebar", true), ("glb", false), ("glb+rebar", true)] {
            let fmt = Format::parse(name).unwrap();
            let out = dir.join(format!("{}-{asked}.{}", fmt.name(), fmt.name()));
            let warns = write(&m, fmt, &out, true).unwrap();
            let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
            // OBJ names are one token: the space is written as `_`
            let body = if name.starts_with("obj") { "reinforcement_1" } else { "reinforcement 1" };
            assert_eq!(text.contains(body), asked, "{name}");
            assert_eq!(warns.iter().any(|w| w.contains("reinforcement set(s) are left out")), !asked, "{name}: {warns:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(all(test, feature = "ai"))]
mod sheet_words_tests {
    use super::*;
    use ddc_model::{LayerSpec, OpeningSpec, SchedulePlace, SheetDef, WallSpec};

    /// A file written from the command line prints the schedules and headings the window prints.
    #[test]
    fn exported_sheets_carry_the_schedules_and_their_headings() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let s = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let wall = m.add_wall(&s).unwrap();
        m.add_opening(wall, &OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }).unwrap();
        let sheet = m.add_sheet(&SheetDef::new("A-601", "Doors")).unwrap();
        m.add_schedule_place(&SchedulePlace { sheet, schedule: "doors#total".into(), pos: (20.0, 250.0) }).unwrap();
        let dir = std::env::temp_dir().join(format!("ddc-cli-words-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("a.svg");
        write(&m, Format::Svg, &out, true).unwrap();
        let svg = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_dir_all(dir);
        assert!(!svg.contains("no data") && !svg.contains("doors#total"), "the door table is empty on the sheet");
        for raw in [">dset.", ">doctext.", ">type_dialog.", ">data_export."] {
            assert!(!svg.contains(raw), "a text key instead of words: {raw}");
        }
        assert!(svg.contains(">900<"), "the door width is not in the table");
    }
}

#[cfg(test)]
mod unfilled_tests {
    use super::*;
    use ddc_model::{SchedulePlace, SheetDef};

    /// A table with nothing to list is named and the export succeeds; one that cannot be made
    /// is not a success.
    #[test]
    fn an_empty_table_is_named_and_an_unknown_one_is_not_a_success() {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("L1", 0.0).unwrap();
        let sheet = m.add_sheet(&SheetDef::new("A-601", "Doors")).unwrap();
        m.add_schedule_place(&SchedulePlace { sheet, schedule: "doors".into(), pos: (20.0, 250.0) }).unwrap();
        let dir = std::env::temp_dir().join(format!("ddc-cli-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let warns = write(&m, Format::Pdf, &dir.join("a.pdf"), true).unwrap();
        assert!(warns.iter().any(|w| w.starts_with("A-601: ")), "{warns:?}");
        let exit = |w: Vec<String>| crate::exit_of(&[crate::Step::pass("export:pdf", web_time::Instant::now(), None, w)]);
        assert_eq!(exit(warns), crate::EXIT_OK);
        m.add_schedule_place(&SchedulePlace { sheet, schedule: "no such table".into(), pos: (20.0, 150.0) }).unwrap();
        let warns = write(&m, Format::Pdf, &dir.join("a.pdf"), true).unwrap();
        let _ = std::fs::remove_dir_all(dir);
        assert!(warns.iter().any(|w| w.starts_with("incomplete: A-601: ")), "{warns:?}");
        assert_eq!(exit(warns), crate::EXIT_PARTIAL);
    }
}
