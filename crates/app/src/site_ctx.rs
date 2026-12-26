// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Site context in the editor: imported GeoJSON / CityJSON layers drawn grey under the plan and
//! in 3D, the import itself, distances to the context and the occluders for shadows.

use crate::editor::Editor;
use crate::ui_kit::Tokens;
use ddc_geom::V2;
use ddc_io::site::{self, import::Options, sun::Occluders, Kind, Layer, MeshData};
use ddc_render::SceneMesh;
use egui::{Pos2, Rect, Shape, Stroke};
use std::sync::Arc;

/// Height of the ground picture above the terrain, m.
const GROUND_LIFT: f64 = 0.3;

/// Grey of context bodies in 3D.
const BODY_RGB: [u8; 3] = [0xb4, 0xb8, 0xbe];

/// One context item ready to draw.
pub struct Drawn {
    pub kind: Kind,
    pub closed: bool,
    pub rings: Vec<Vec<[f64; 2]>>,
    /// Plan fill: the points of all rings and triangles over them.
    pts: Vec<[f64; 2]>,
    /// Height of each point of `pts` (NaN stays 0).
    zs: Vec<f64>,
    tris: Vec<[usize; 3]>,
    /// Ground picture cell: its colour.
    ground: Option<[u8; 3]>,
    lo: [f64; 2],
    hi: [f64; 2],
    body: Option<MeshData>,
}

#[derive(Default)]
pub struct State {
    /// (id, items, bytes) of the visible layers the cache was built from.
    key: Vec<(i64, i64, i64)>,
    ready: bool,
    pub items: Vec<Drawn>,
    pub layers: Vec<Arc<Layer>>,
}

fn drawn(it: &site::Item) -> Option<Drawn> {
    let rings: Vec<Vec<[f64; 2]>> = it.rings.iter().map(|r| r.iter().map(|p| [p[0], p[1]]).collect()).collect();
    let pts: Vec<[f64; 2]> = rings.iter().flatten().copied().collect();
    if pts.is_empty() {
        return None;
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in &pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let tris = if it.closed && matches!(it.kind, Kind::Building | Kind::Water | Kind::Green | Kind::Other) {
        site::triangulate_face(&it.rings).unwrap_or_default()
    } else {
        vec![]
    };
    let body = if it.closed && it.kind == Kind::Building { site::body(it) } else { None };
    let zs = it.rings.iter().flatten().map(|p| if p[2].is_finite() { p[2] } else { 0.0 }).collect();
    let ground = it.props.get("ddc_ground").and_then(|h| {
        let v = u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6)?;
        Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
    });
    Some(Drawn { kind: it.kind, closed: it.closed, rings, pts, zs, tris, ground, lo, hi, body })
}

/// Rebuilds the cache when the visible layers changed.
pub fn refresh(ed: &mut Editor) {
    let infos = ed.model.site_layers().unwrap_or_default();
    let key: Vec<(i64, i64, i64)> = infos.iter().filter(|l| l.visible).map(|l| (l.id, l.n_items, l.bytes)).collect();
    if ed.site.ready && ed.site.key == key {
        return;
    }
    let mut s = State { key, ready: true, ..Default::default() };
    for l in infos.iter().filter(|l| l.visible) {
        let Ok(text) = ed.model.site_layer_data(l.id) else { continue };
        let Ok(layer) = Layer::from_json(&text) else { continue };
        s.items.extend(layer.items.iter().filter_map(drawn));
        s.layers.push(Arc::new(layer));
    }
    ed.site = s;
}

/// Grey bodies in the 3D scene; heights relative to the current level like the rest of the scene.
pub fn append_scene(ed: &mut Editor, out: &mut Vec<Arc<SceneMesh>>) {
    refresh(ed);
    let dz = ed.elevation;
    let (mut positions, mut triangles) = (vec![], vec![]);
    // the ground picture: one mesh a colour, a hand above the ground so the terrain does not cover it
    let mut ground: std::collections::BTreeMap<[u8; 3], (Vec<[f32; 3]>, Vec<[u32; 3]>)> = Default::default();
    for d in &ed.site.items {
        if let Some(c) = d.ground {
            let (pos, tri) = ground.entry(c).or_default();
            let base = pos.len() as u32;
            pos.extend(d.pts.iter().zip(&d.zs).map(|(p, z)| [p[0] as f32, p[1] as f32, (z - dz + GROUND_LIFT) as f32]));
            tri.extend(d.tris.iter().map(|t| [t[0] as u32 + base, t[1] as u32 + base, t[2] as u32 + base]));
            continue;
        }
        let flat;
        let m = match &d.body {
            Some(m) => m,
            None => {
                // footprints of the other kinds lie flat on the ground
                if d.tris.is_empty() || d.kind == Kind::Building {
                    continue;
                }
                flat = MeshData {
                    p: d.pts.iter().zip(&d.zs).map(|(p, z)| [p[0], p[1], z + GROUND_LIFT]).collect(),
                    t: d.tris.iter().map(|t| [t[0] as u32, t[1] as u32, t[2] as u32]).collect(),
                };
                &flat
            }
        };
        let base = positions.len() as u32;
        positions.extend(m.p.iter().map(|p| [p[0] as f32, p[1] as f32, (p[2] - dz) as f32]));
        triangles.extend(m.t.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    }
    for (c, (positions, triangles)) in ground {
        out.push(Arc::new(SceneMesh { element: crate::scene_ids::SITE, tag: ddc_render::tag_rgb(c, false), positions, triangles }));
    }
    if triangles.is_empty() {
        return;
    }
    out.push(Arc::new(SceneMesh {
        element: crate::scene_ids::SITE,
        tag: ddc_render::tag_rgb(BODY_RGB, false),
        positions,
        triangles,
    }));
}

/// Grey context under the plan: footprints, parcels, roads, points.
pub fn paint(p: &egui::Painter, rect: Rect, ed: &mut Editor, t: &Tokens, to_s: &dyn Fn(V2) -> Pos2) {
    refresh(ed);
    paint_attribution(p, rect, ed, t.text_dim, None);
    let fill = t.beyond.gamma_multiply(0.35);
    let edge = Stroke::new(1.0, t.text_dim);
    let road = Stroke::new(2.0, t.projected);
    let thin = Stroke::new(0.8, t.beyond);
    let pos = |q: &[f64; 2]| to_s(V2 { x: q[0], y: q[1] });
    for d in &ed.site.items {
        let (a, b) = (pos(&d.lo), pos(&d.hi));
        let bb = Rect::from_two_pos(a, b);
        if d.ground.is_some() || !bb.expand(4.0).intersects(rect) {
            continue;
        }
        if !d.tris.is_empty() {
            let mut mesh = egui::Mesh::default();
            for q in &d.pts {
                mesh.colored_vertex(pos(q), fill);
            }
            for tr in &d.tris {
                mesh.add_triangle(tr[0] as u32, tr[1] as u32, tr[2] as u32);
            }
            p.add(Shape::mesh(mesh));
        }
        let stroke = match d.kind {
            Kind::Road => road,
            Kind::Parcel => thin,
            _ => edge,
        };
        for r in &d.rings {
            match r.as_slice() {
                [] => {}
                [one] => {
                    p.circle_filled(pos(one), 2.5, t.beyond);
                }
                _ => {
                    let mut pl: Vec<Pos2> = r.iter().map(pos).collect();
                    if d.closed {
                        pl.push(pl[0]);
                    }
                    p.add(Shape::line(pl, stroke));
                }
            }
        }
    }
}

/// Height of the ground at a plan point: the terrain surface, outside it the closest vertex of
/// the surface; 0 without a terrain.
pub fn ground_z(ed: &Editor, x: f64, y: f64) -> f64 {
    let built: Vec<_> = ed.model.toposolids().unwrap_or_default().into_iter().filter_map(|(id, _)| ed.model.topo_built_shared(id).ok()).collect();
    let on = built.iter().find_map(|t| t.tin.z_at(ddc_geom::v2(x, y)));
    on.or_else(|| {
        built
            .iter()
            .flat_map(|t| t.tin.pts.iter())
            .min_by(|a, b| ((a.x - x).powi(2) + (a.y - y).powi(2)).total_cmp(&((b.x - x).powi(2) + (b.y - y).powi(2))))
            .map(|p| p.z)
    })
    .unwrap_or(0.0)
}

/// The middle of the buildings of the context, in project metres.
pub fn middle(ed: &mut Editor) -> Option<[f64; 2]> {
    refresh(ed);
    let pts: Vec<[f64; 2]> = ed.site.items.iter().filter(|d| d.kind == Kind::Building).flat_map(|d| d.rings.iter().flatten().copied()).collect();
    let n = pts.len() as f64;
    (n > 0.0).then(|| [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n])
}

/// Closest item to a plan point: (layer item name, kind, distance in m, closest point).
pub fn nearest(ed: &mut Editor, x: f64, y: f64) -> Option<(String, Kind, f64, [f64; 2])> {
    refresh(ed);
    let mut best: Option<(String, Kind, f64, [f64; 2])> = None;
    for l in &ed.site.layers {
        for it in l.items.iter().filter(|i| !i.props.contains_key("ddc_ground")) {
            if let Some((d, q)) = it.distance_xy(x, y) {
                if best.as_ref().is_none_or(|b| d < b.2) {
                    let name = if it.name.is_empty() { it.id.clone() } else { it.name.clone() };
                    best = Some((name, it.kind, d, [q[0], q[1]]));
                }
            }
        }
    }
    best
}

/// Bodies of the visible context that cast shadows.
pub fn occluders(ed: &mut Editor) -> Occluders {
    refresh(ed);
    Occluders::from_layers(ed.site.layers.iter().map(|l| &**l))
}

/// Reads a file, converts it to the project system and stores it as a layer: one undo step.
pub fn import_file(ed: &mut Editor, path: &std::path::Path, o: &Options) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    import_bytes(ed, &bytes, &file, o)
}

/// As [`import_file`] for text already in memory (a map download).
pub fn import_bytes(ed: &mut Editor, bytes: &[u8], file: &str, o: &Options) -> Result<String, String> {
    // grids downloaded earlier are read before a system is refused for the lack of them
    if let Some(c) = &o.crs {
        crate::crs_ui::ensure(c);
    }
    if let Ok(s) = ed.model.site() {
        crate::crs_ui::ensure(&s.crs_code);
    }
    let prepared = Arc::new(site::import::prepare(bytes, file, o, &ed.model)?);
    let p = prepared.clone();
    ed.run_op(crate::topo::op(move |m| p.apply(m).map(|_| ()))).map_err(|e| e.to_string())?;
    ed.site = State::default();
    let n = prepared.counts.total().to_string();
    let crs = if prepared.project_crs.is_empty() { "-" } else { prepared.project_crs.as_str() };
    Ok(crate::tr("site_ctx.done", &[("name", prepared.name.as_str()), ("n", n.as_str()), ("crs", crs)]))
}

/// Visibility toggle or removal of a layer from the site window.
pub enum Act {
    Show(i64, bool),
    Remove(i64),
}

pub fn act(ed: &mut Editor, a: &Act) {
    let r = match *a {
        Act::Show(id, on) => ed.run_op(crate::topo::op(move |m| m.set_site_layer_visible(id, on))),
        Act::Remove(id) => ed.run_op(crate::topo::op(move |m| m.delete_site_layer(id))),
    };
    if let Err(e) = r {
        ed.status = Some(e.to_string());
    }
    ed.site = State::default();
}

/// Source attribution of what the project shows from open map data; empty when none.
pub fn attribution(ed: &Editor) -> String {
    let read = || Ok(ddc_io::site::web::project_attribution(&ed.model));
    ed.model.read_cached("attribution", 0, 0, read).unwrap_or_default()
}

pub use ddc_io::site::web::{MAP_SOURCE, MAP_TERRAIN};

/// The attribution in the corner of a view, on `back` where the picture behind it would hide it.
pub fn paint_attribution(p: &egui::Painter, rect: Rect, ed: &Editor, ink: egui::Color32, back: Option<egui::Color32>) {
    let text = attribution(ed);
    if text.is_empty() {
        return;
    }
    let font = egui::FontId::proportional(ddc_ui::theme::type_size::CAPTION);
    // long credits (the elevation providers) wrap inside the view instead of running off it
    let galley = p.layout(text, font, ink, (rect.width() - 12.0).max(80.0));
    let at = rect.right_bottom() - egui::vec2(6.0, 4.0) - galley.size();
    if let Some(back) = back {
        p.rect_filled(Rect::from_min_size(at, galley.size()).expand(ddc_ui::theme::space::XS), 0.0, back);
    }
    p.galley(at, galley, ink);
}
