// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Editable things that are not elements of the scene: materials, sheets, viewports and views.
//! Each value is written by the same model call as its editor (materials window, sheet view,
//! visibility/graphics window), so `elem_set` meets the same checks and makes one undo step.
//! Refs: `material:<id>`, `sheet:<id>`, `viewport:<id>`, `plan_view:<level id>`,
//! `section_view:<view id>`, `view_3d:0`.

use super::Field;
use ddc_model::{
    DetailLevel, Error, MaterialSpec, MaterialTexture, Model, PhaseFilter, SheetDef, TextureSource, ViewGfx, ViewKey,
    ViewPhase, ViewRange, ViewportDef,
};
use serde_json::{json, Value as J};

/// Tables of this module: `elem_describe` and `elem_set` take them as refs.
pub const DOC_TABLES: [&str; 6] = ["material", "sheet", "viewport", "plan_view", "section_view", "view_3d"];

fn bad<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(msg.into()))
}

fn num(t: &str) -> Result<f64, Error> {
    ddc_model::num_text::parse_stored(t.trim()).ok_or_else(|| Error::Invalid(format!("not a number: '{}'", t.trim())))
}

fn opt_num(t: &str) -> Result<Option<f64>, Error> {
    if t.trim().eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    num(t).map(Some)
}

fn show(v: f64) -> String {
    ddc_model::PVal::Num(v).text()
}

fn show_opt(v: Option<f64>) -> String {
    v.map_or_else(|| "none".into(), show)
}

fn json_of<T: serde::de::DeserializeOwned>(t: &str, form: &str) -> Result<T, Error> {
    serde_json::from_str(t).map_err(|_| Error::Invalid(format!("expected {form}")))
}

// ---- material: the materials window (set_material, set_material_surface, the texture rows)

fn mat(m: &Model, id: i64) -> Result<MaterialSpec, Error> {
    m.materials()?
        .into_iter()
        .find(|x| x.id == id && id != 0)
        .map(|x| x.spec)
        .ok_or_else(|| Error::Invalid(format!("no material {id}")))
}

/// One change of the material as the window saves it: the spec under its old name.
fn mat_edit(m: &mut Model, id: i64, f: impl FnOnce(&mut MaterialSpec) -> Result<(), Error>) -> Result<(), Error> {
    let old = mat(m, id)?;
    let mut s = old.clone();
    f(&mut s)?;
    // its own value back is no change
    if s == old {
        return Ok(());
    }
    m.set_material(&old.name, &s).map(|_| ())
}

fn surface_edit(
    m: &mut Model,
    id: i64,
    f: impl FnOnce(&mut ddc_model::MaterialSurface, Option<f64>),
    t: &str,
) -> Result<(), Error> {
    let name = mat(m, id)?.name;
    let mut s = m.material_surface(&name)?;
    let old = s;
    f(&mut s, opt_num(t)?);
    if s == old {
        return Ok(());
    }
    s.check()?;
    m.set_material_surface(&name, &s)
}

/// Given values of the calculations. The listed text back changes nothing: what it names as
/// unconfirmed is taken only with another value.
fn calc_values_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut v: J = json_of(t, "JSON like {\"yield_mpa\": 235, \"source\": \"certificate\"}")?;
    let name = mat(m, id)?.name;
    let now = ddc_model::material_values_to_json(&m.material_values(&name)?);
    if let Some(o) = v.as_object_mut() {
        let mut dropped = o.remove("entered_by_ai").is_some();
        for k in o.remove("unconfirmed").iter().filter_map(J::as_array).flatten().filter_map(J::as_str) {
            if o.get(k).and_then(J::as_f64) == now[k].as_f64() {
                dropped |= o.remove(k).is_some();
            }
        }
        // a listed source sent back beside another number was not given for that number
        let stale: Vec<String> = (o.get("source").and_then(J::as_object).into_iter().flatten())
            .filter(|(k, s)| now["source"].get(k.as_str()) == Some(*s))
            .filter(|(k, _)| o.get(k.as_str()).is_some_and(|x| x.as_f64() != now[k.as_str()].as_f64()))
            .map(|(k, _)| k.clone())
            .collect();
        if let Some(src) = o.get_mut("source").and_then(J::as_object_mut) {
            src.retain(|k, _| !stale.contains(k));
        }
        if dropped && o.keys().all(|k| k == "source") {
            return Ok(());
        }
    }
    // this field is what an AI agent writes through: the user's own way is the material card
    m.set_material_values_by_agent(&name, &ddc_model::material_values_from_json(&v)?)
}

/// The density field, written by the same agent tools.
fn density_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let v = opt_num(t)?;
    // sending back what is there is not storing it
    if v == mat(m, id)?.density {
        return Ok(());
    }
    let key = ddc_model::MatKey::Density;
    if let Some(si) = v.filter(|v| key.check(*v).is_ok()) {
        let name = mat(m, id)?.name;
        let set = ddc_model::MatSet { key, si: Some(si), source: String::new() };
        return m.set_material_values_by_agent(&name, &[set]);
    }
    mat_edit(m, id, |s| {
        s.density = v;
        Ok(())
    })
}

fn texture_of(m: &Model, id: i64) -> Result<Option<MaterialTexture>, Error> {
    let name = mat(m, id)?.name;
    Ok(m.material_textures()?.into_iter().find(|r| r.material == name).map(|r| r.tex))
}

fn map_get(m: &Model, id: i64, map: ddc_model::SurfaceMap) -> Result<String, Error> {
    Ok(if m.material_map(&mat(m, id)?.name, map)?.is_some() { "embedded" } else { "none" }.into())
}

fn map_set(m: &mut Model, id: i64, map: ddc_model::SurfaceMap, t: &str) -> Result<(), Error> {
    let name = mat(m, id)?.name;
    let image = match t.trim().split_once(' ') {
        _ if t.trim().eq_ignore_ascii_case("none") => None,
        // its own text back changes nothing
        _ if t.trim() == "embedded" && m.material_map(&name, map)?.is_some() => return Ok(()),
        Some(("file", p)) => Some(ddc_model::fs::read(p.trim()).map_err(|e| Error::Invalid(format!("{p}: {e}")))?),
        _ => return bad("a surface map is file PATH or none"),
    };
    m.set_material_map(&name, map, image)
}

fn color_text(c: Option<u32>) -> String {
    c.map_or_else(|| "none".into(), |c| format!("#{c:06x}"))
}

fn color_read(t: &str) -> Result<Option<u32>, Error> {
    let t = t.trim();
    if t.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let hex = t.strip_prefix('#').unwrap_or(t);
    match u32::from_str_radix(hex, 16) {
        Ok(c) if hex.len() == 6 => Ok(Some(c)),
        _ => bad("color is #rrggbb, or none for the colour of the material class"),
    }
}

// ---- sheet and viewport: the sheet view (update_sheet, update_viewport, set_viewport_detail)

fn sheet_edit(m: &mut Model, id: i64, f: impl FnOnce(&mut SheetDef) -> Result<(), Error>) -> Result<(), Error> {
    let old = m.sheet(id)?;
    let mut s = old.clone();
    f(&mut s)?;
    if s == old {
        return Ok(());
    }
    m.update_sheet(id, &s)
}

fn vp_edit(m: &mut Model, id: i64, f: impl FnOnce(&mut ViewportDef) -> Result<(), Error>) -> Result<(), Error> {
    let old = m.viewport(id)?;
    let mut v = old.clone();
    f(&mut v)?;
    if v == old {
        return Ok(());
    }
    m.update_viewport(id, &v)
}

fn vp_detail(m: &Model, id: i64) -> Result<String, Error> {
    m.viewport(id)?;
    m.sql()
        .query_row("SELECT coalesce(detail, '') FROM viewport WHERE id=?1", [id], |r| r.get::<_, String>(0))
        .map_err(|e| Error::Invalid(e.to_string()))
}

// ---- views: the visibility/graphics window (set_view_gfx, set_view_range) and the phase of a view

fn key_of(table: &str, id: i64) -> Result<ViewKey, Error> {
    match table {
        "plan_view" => Ok(ViewKey::Plan(id)),
        "section_view" => Ok(ViewKey::Section(id)),
        _ => Ok(ViewKey::ThreeD),
    }
}

fn gfx(m: &Model, v: ViewKey) -> Result<ViewGfx, Error> {
    Ok(m.view_gfx(v)?.effective)
}

/// The window's save: the effective settings with one change; thin lines stay a display toggle.
fn gfx_edit(m: &mut Model, v: ViewKey, f: impl FnOnce(&mut ViewGfx) -> Result<(), Error>) -> Result<(), Error> {
    let cur = gfx(m, v)?;
    let mut g = cur.clone();
    f(&mut g)?;
    g.thin_lines = cur.thin_lines;
    if g == cur {
        return Ok(());
    }
    m.set_view_gfx(v, &g)
}

fn detail_get(m: &Model, v: ViewKey) -> Result<String, Error> {
    Ok(gfx(m, v)?.detail.key().to_string())
}

fn detail_set(m: &mut Model, v: ViewKey, t: &str) -> Result<(), Error> {
    let d = DetailLevel::from_key(t.trim()).ok_or_else(|| Error::Invalid("detail is coarse, medium or fine".into()))?;
    gfx_edit(m, v, |g| {
        g.detail = d;
        Ok(())
    })
}

fn graphics_get(m: &Model, v: ViewKey) -> Result<String, Error> {
    Ok(gfx(m, v)?.to_json())
}

fn graphics_set(m: &mut Model, v: ViewKey, t: &str) -> Result<(), Error> {
    // from_json falls back to the defaults on bad text: refuse it instead of resetting the view
    if !matches!(serde_json::from_str::<J>(t), Ok(J::Object(_))) {
        return bad("graphics is the JSON object elem_describe shows (categories, grids_3d, show_loads, show_marks, filters, range)");
    }
    let new = ViewGfx::from_json(t);
    gfx_edit(m, v, |g| {
        g.categories = new.categories;
        g.grids_3d = new.grids_3d;
        g.show_loads = new.show_loads;
        g.show_marks = new.show_marks;
        g.filters = new.filters;
        g.range = new.range;
        Ok(())
    })
}

fn render_set(m: &mut Model, t: &str) -> Result<(), Error> {
    let now = gfx(m, ViewKey::ThreeD)?.render;
    let new = match serde_json::from_str::<J>(t) {
        Ok(j @ J::Object(_)) => ddc_model::ViewRender::from_json(&j),
        _ => crate::render_look::parse_words(&now, t).map_err(Error::Invalid)?,
    };
    if new == now {
        return Ok(());
    }
    m.set_view_render(ViewKey::ThreeD, new)
}

fn phase_get(m: &Model, v: ViewKey) -> Result<String, Error> {
    let p = m.view_phase(v)?;
    Ok(json!([p.phase, p.filter.key()]).to_string())
}

fn phase_set(m: &mut Model, v: ViewKey, t: &str) -> Result<(), Error> {
    let (phase, filter): (serde_json::Value, String) = json_of(t, "[phase id or name, filter], as [2, \"complete\"]")?;
    let phases = m.phases()?;
    let phase = match &phase {
        serde_json::Value::Number(n) => n.as_i64(),
        serde_json::Value::String(s) => phases.iter().find(|p| p.name.eq_ignore_ascii_case(s.trim())).map(|p| p.id),
        _ => None,
    }
    .filter(|id| phases.iter().any(|p| p.id == *id))
    .ok_or_else(|| {
        let names: Vec<String> = phases.iter().map(|p| format!("{} {}", p.id, p.name)).collect();
        Error::Invalid(format!("no such phase; the phases are {}", names.join(", ")))
    })?;
    let filter = PhaseFilter::from_key(&filter)
        .ok_or_else(|| Error::Invalid("filter is off, complete, existing, demolition, project, new or all".into()))?;
    let cur = m.view_phase(v)?;
    if cur.phase == phase && cur.filter == filter {
        return Ok(());
    }
    m.set_view_phase(v, ViewPhase { phase, filter })
}

/// A plan has a view range; a section or the 3D view has none.
fn range_get(m: &Model, id: i64) -> Result<String, Error> {
    let r = gfx(m, ViewKey::Plan(id))?.range;
    Ok(format!("[{}, {}, {}, {}]", show(r.cut), show(r.bottom), show(r.depth), show_opt(r.top)))
}

fn range_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let form = "[cut, bottom, depth, top or none], m from the level";
    // the listed text writes none for no top
    let v: Vec<J> = json_of(&t.replace("none", "null"), form)?;
    let n = |j: &J| j.as_f64().filter(|x| x.is_finite());
    let r = match v.as_slice() {
        [c, b, d, top] => ViewRange {
            cut: n(c).ok_or_else(|| Error::Invalid(form.into()))?,
            bottom: n(b).ok_or_else(|| Error::Invalid(form.into()))?,
            depth: n(d).ok_or_else(|| Error::Invalid(form.into()))?,
            top: if top.is_null() || top.as_str() == Some("none") { None } else { Some(n(top).ok_or_else(|| Error::Invalid(form.into()))?) },
        },
        _ => return bad(form),
    };
    if gfx(m, ViewKey::Plan(id))?.range == r {
        return Ok(());
    }
    m.set_view_range(ViewKey::Plan(id), r)
}

macro_rules! view_fields {
    ($t:expr) => {
        [
            field!($t, "detail", "choice", "coarse, medium or fine", [],
                |m, id| detail_get(m, key_of($t, id)?), |m, id, t| detail_set(m, key_of($t, id)?, t)),
            field!($t, "graphics", "list", "JSON: categories (visible, overrides), grids_3d (true shows grids and reference planes in view_3d), show_loads (true draws load values), show_marks (true draws every constraint mark on the plan, not only those of selected and pointed-at walls), filters, range", [],
                |m, id| graphics_get(m, key_of($t, id)?), |m, id, t| graphics_set(m, key_of($t, id)?, t)),
            field!($t, "phase", "list", "[phase id or name, filter: off, complete, existing, demolition, project, new or all]", [],
                |m, id| phase_get(m, key_of($t, id)?), |m, id, t| phase_set(m, key_of($t, id)?, t)),
        ]
    };
}

const PLAN: [Field; 3] = view_fields!("plan_view");
const SECTION: [Field; 3] = view_fields!("section_view");
const fn with_render(f: [Field; 3], r: Field) -> [Field; 4] {
    let [a, b, c] = f;
    [a, b, c, r]
}

const THREE_D: [Field; 4] = with_render(
    view_fields!("view_3d"),
    field!("view_3d", "render", "text", "camera and render of the realistic style: words like mist=0.3 waves=1 haze_distance=0.5 ev=1 sun=270/8, `reset`, or the JSON read back", [],
        |m, _id| Ok(gfx(m, ViewKey::ThreeD)?.render.to_json().to_string()), |m, _id, t| render_set(m, t)),
);

pub static FIELDS: &[Field] = &[
    field!("material", "name", "text", "", [], |m, id| Ok(mat(m, id)?.name), |m, id, t| mat_edit(m, id, |s| {
        s.name = t.trim().to_string();
        Ok(())
    })),
    field!("material", "color", "text", "#rrggbb or none", [], |m, id| Ok(color_text(mat(m, id)?.color)), |m, id, t| {
        let c = color_read(t)?;
        mat_edit(m, id, |s| {
            s.color = c;
            Ok(())
        })
    }),
    field!("material", "hatch", "text", "hatch key", [], |m, id| Ok(mat(m, id)?.hatch), |m, id, t| mat_edit(m, id, |s| {
        s.hatch = t.trim().to_string();
        Ok(())
    })),
    field!("material", "density", "number", "kg/m3 or none", [], |m, id| Ok(show_opt(mat(m, id)?.density)), density_set),
    field!("material", "conductivity", "number", "W/(m K) or none", [], |m, id| Ok(show_opt(mat(m, id)?.conductivity)), |m, id, t| {
        let v = opt_num(t)?;
        mat_edit(m, id, |s| {
            s.conductivity = v;
            Ok(())
        })
    }),
    field!("material", "specific_heat", "number", "J/(kg K) or none", [], |m, id| Ok(show_opt(mat(m, id)?.specific_heat)), |m, id, t| {
        let v = opt_num(t)?;
        mat_edit(m, id, |s| {
            s.specific_heat = v;
            Ok(())
        })
    }),
    field!("material", "calc_values", "list",
        "JSON e_gpa, poisson, yield_mpa, density_kg_m3, source (where the person has them from): only values the person gave or confirmed, never a guess; null clears. Shown as entered by the AI agent until the person confirms", [],
        |m, id| Ok(ddc_model::material_values_to_json(&m.material_values(&mat(m, id)?.name)?).to_string()), calc_values_set),
    field!("material", "note", "text", "", [], |m, id| Ok(mat(m, id)?.note), |m, id, t| mat_edit(m, id, |s| {
        s.note = t.to_string();
        Ok(())
    })),
    field!("material", "roughness", "number", "0 smooth to 1 rough, or none", [],
        |m, id| Ok(show_opt(m.material_surface(&mat(m, id)?.name)?.roughness)),
        |m, id, t| surface_edit(m, id, |s, v| s.roughness = v, t)),
    field!("material", "metallic", "number", "0 to 1, or none", [],
        |m, id| Ok(show_opt(m.material_surface(&mat(m, id)?.name)?.metallic)),
        |m, id, t| surface_edit(m, id, |s, v| s.metallic = v, t)),
    field!("material", "opacity", "number", "1 opaque to 0 clear, or none", [],
        |m, id| Ok(show_opt(m.material_surface(&mat(m, id)?.name)?.opacity)),
        |m, id, t| surface_edit(m, id, |s, v| s.opacity = v, t)),
    field!("material", "ior", "number", "index of refraction, or none", [],
        |m, id| Ok(show_opt(m.material_surface(&mat(m, id)?.name)?.ior)),
        |m, id, t| surface_edit(m, id, |s, v| s.ior = v, t)),
    field!("material", "texture", "text", "builtin KEY, file PATH or none; a picture kept in the project is chosen by the person", [],
        |m, id| Ok(match texture_of(m, id)?.map(|t| t.source) {
            None => "none".into(),
            Some(TextureSource::Builtin(k)) => format!("builtin {k}"),
            Some(TextureSource::File(p)) => format!("file {p}"),
            Some(TextureSource::Embedded) => "embedded".into(),
        }),
        |m, id, t| {
            let cur = texture_of(m, id)?;
            let name = mat(m, id)?.name;
            let t = t.trim();
            let source = match t.split_once(' ') {
                _ if t.eq_ignore_ascii_case("none") => return m.set_material_texture(&name, None),
                // its own text back changes nothing
                _ if t == "embedded" && matches!(cur.as_ref().map(|c| &c.source), Some(TextureSource::Embedded)) => return Ok(()),
                Some(("builtin", k)) => TextureSource::Builtin(k.trim().to_string()),
                Some(("file", p)) => TextureSource::File(p.trim().to_string()),
                _ => return bad("texture is builtin KEY, file PATH or none"),
            };
            let (scale_m, rotation_deg) = cur.map_or((1.0, 0.0), |c| (c.scale_m, c.rotation_deg));
            m.set_material_texture(&name, Some((MaterialTexture { source, scale_m, rotation_deg }, None)))
        }),
    field!("material", "normal_map", "text", "relief picture: file PATH (PNG or JPEG, green up) or none; needs a texture", [],
        |m, id| map_get(m, id, ddc_model::SurfaceMap::Normal), |m, id, t| map_set(m, id, ddc_model::SurfaceMap::Normal, t)),
    field!("material", "rough_map", "text", "roughness picture: file PATH (PNG or JPEG, white rough) or none; needs a texture", [],
        |m, id| map_get(m, id, ddc_model::SurfaceMap::Rough), |m, id, t| map_set(m, id, ddc_model::SurfaceMap::Rough, t)),
    field!("material", "tone_map", "text", "tone picture over the texture: file PATH or none; needs a texture", [],
        |m, id| map_get(m, id, ddc_model::SurfaceMap::Tone), |m, id, t| map_set(m, id, ddc_model::SurfaceMap::Tone, t)),
    field!("material", "tone_size", "number", "metres of one repeat of the tone picture, 1..2000", [],
        |m, id| {
            let name = mat(m, id)?.name;
            if m.material_map(&name, ddc_model::SurfaceMap::Tone)?.is_none() {
                return Err(Error::Invalid("not a property of this element: the material has no tone picture".into()));
            }
            Ok(show(m.material_tone_scale(&name)?))
        },
        |m, id, t| {
            let v: f64 = json_of(t, "metres")?;
            let name = mat(m, id)?.name;
            m.set_material_tone_scale(&name, v)
        }),
    field!("material", "texture_size", "list", "[scale m, rotation deg] of the texture", [],
        |m, id| texture_of(m, id)?
            .map(|t| format!("[{}, {}]", show(t.scale_m), show(t.rotation_deg)))
            .ok_or_else(|| Error::Invalid("not a property of this element: the material has no texture".into())),
        |m, id, t| {
            let (s, r): (f64, f64) = json_of(t, "[scale m, rotation deg]")?;
            let name = mat(m, id)?.name;
            m.set_material_texture_numbers(&name, s, r)
        }),
    field!("sheet", "number", "text", "", [], |m, id| Ok(m.sheet(id)?.number), |m, id, t| sheet_edit(m, id, |s| {
        s.number = t.trim().to_string();
        Ok(())
    })),
    field!("sheet", "name", "text", "", [], |m, id| Ok(m.sheet(id)?.name), |m, id, t| sheet_edit(m, id, |s| {
        s.name = t.trim().to_string();
        Ok(())
    })),
    field!("sheet", "paper", "text", "A0 to A4 and the other paper names", [], |m, id| Ok(m.sheet(id)?.paper), |m, id, t| sheet_edit(m, id, |s| {
        s.paper = t.trim().to_string();
        Ok(())
    })),
    field!("sheet", "landscape", "yesno", "", [], |m, id| Ok(m.sheet(id)?.landscape.to_string()), |m, id, t| {
        let v = match t.trim() {
            "true" | "yes" => true,
            "false" | "no" => false,
            _ => return bad("landscape is true or false"),
        };
        sheet_edit(m, id, |s| {
            s.landscape = v;
            Ok(())
        })
    }),
    field!("sheet", "standard", "text", "drawing standard profile", [], |m, id| Ok(m.sheet(id)?.standard), |m, id, t| sheet_edit(m, id, |s| {
        s.standard = t.trim().to_string();
        Ok(())
    })),
    field!("sheet", "title_block", "list", "JSON object of the title block values, as {\"drawn\": \"A. B.\"}", [],
        |m, id| Ok(json!(m.sheet(id)?.fields).to_string()),
        |m, id, t| {
            let v: std::collections::BTreeMap<String, String> = json_of(t, "a JSON object of text values")?;
            sheet_edit(m, id, |s| {
                s.fields = v;
                Ok(())
            })
        }),
    field!("viewport", "scale", "number", "the N of 1:N", [], |m, id| Ok(show(m.viewport(id)?.scale)), |m, id, t| {
        let v = num(t)?;
        vp_edit(m, id, |d| {
            d.scale = v;
            Ok(())
        })
    }),
    field!("viewport", "center", "point", "[x, y] mm on the sheet", [],
        |m, id| { let c = m.viewport(id)?.center; Ok(format!("[{}, {}]", show(c.0), show(c.1))) },
        |m, id, t| {
            let c: (f64, f64) = json_of(t, "[x, y] mm")?;
            vp_edit(m, id, |d| {
                d.center = c;
                Ok(())
            })
        }),
    field!("viewport", "crop", "list", "[x0, y0, x1, y1] m in the view, or none for the whole view", [],
        |m, id| Ok(m.viewport(id)?.crop.map_or_else(|| "none".into(), |c| json!(c).to_string())),
        |m, id, t| {
            let c: Option<[f64; 4]> = if t.trim().eq_ignore_ascii_case("none") { None } else { Some(json_of(t, "[x0, y0, x1, y1] or none")?) };
            vp_edit(m, id, |d| {
                d.crop = c;
                Ok(())
            })
        }),
    field!("viewport", "title", "text", "", [], |m, id| Ok(m.viewport(id)?.title), |m, id, t| vp_edit(m, id, |d| {
        d.title = t.to_string();
        Ok(())
    })),
    field!("viewport", "detail", "text", "view number on the sheet; empty is automatic", [], vp_detail, |m, id, t| {
        if vp_detail(m, id)? == t.trim() {
            return Ok(());
        }
        m.set_viewport_detail(id, t)
    }),
    field!("plan_view", "range", "list", "[cut, bottom, depth, top or none], m from the level", [], range_get, range_set),
    PLAN[0], PLAN[1], PLAN[2],
    SECTION[0], SECTION[1], SECTION[2],
    THREE_D[0], THREE_D[1], THREE_D[2], THREE_D[3],
];
