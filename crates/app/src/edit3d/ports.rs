// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Connectors of placed equipment over the 3D view: the opening in its size, an arrow along its
//! direction and a chip with size and system. The selected equipment shows them, and all of it
//! while networks are worked on (`Nav::ports`, `Nav::ports_all`).

use crate::scene_origin::SceneOrigin;
use ddc_model::WorldPort;
use ddc_render::glam::Vec3;
use egui::{Color32, Pos2, Rect, Shape, Stroke, Vec2};

use super::math::Cam;
use super::pick::{Bodies, Target};
use super::{paint, Tool};
use crate::editor::{Editor, Sel};
use crate::view3d::Nav;
use crate::viewport::Viewport;

/// Connectors drawn at once; more of them would cover the model.
const MOST: usize = 400;
/// Sides of a round opening.
const SIDES: usize = 24;
/// Arrow length: of the opening's size, m, and its limits.
const ARROW: (f32, f32, f32) = (1.2, 0.08, 0.6);
/// Gap between an arrow's tip and its chip, px.
const GAP: f32 = 6.0;

/// One connector ready to paint.
#[derive(Clone, Debug)]
pub struct Drawn {
    pub outline: Vec<Pos2>,
    pub from: Pos2,
    pub tip: Pos2,
    pub color: Color32,
    pub text: String,
    /// Place of the chip; none: no free spot, the arrow stands alone.
    pub chip: Option<Rect>,
}

/// Where a connector stands in the scene, its z from the open level.
fn scene_at(p: &WorldPort, o: SceneOrigin) -> Vec3 {
    o.to_scene([p.at.0, p.at.1, p.at.2])
}

/// Connectors to show: those of the selection, then the others that are `seen`, the nearest to
/// `eye` first.
fn wanted(ed: &Editor, all: bool, eye: Vec3, seen: impl Fn(&WorldPort) -> bool) -> Vec<WorldPort> {
    let picked: Vec<i64> = ed.selection.iter().filter_map(|s| if let Sel::Comp(i) = s { Some(*i) } else { None }).collect();
    let mut out: Vec<WorldPort> = vec![];
    for id in &picked {
        out.extend(ed.model.component_ports(Some(*id)).unwrap_or_default().into_iter().filter(&seen));
        if out.len() >= MOST {
            break;
        }
    }
    if all {
        let far = |p: &WorldPort| (scene_at(p, ed.scene_origin()) - eye).length_squared();
        let mut rest = ed.model.component_ports(None).unwrap_or_default();
        rest.retain(|p| !picked.contains(&p.comp) && seen(p));
        rest.sort_by(|a, b| far(a).total_cmp(&far(b)));
        out.extend(rest);
    }
    out.truncate(MOST);
    out
}

/// Size as written on drawings, then the system: "⌀ 50 mm · Heating".
fn text_of(p: &WorldPort, ed: &Editor, ru: bool) -> String {
    let l = |m: f64| crate::unit_text::len(m, ru, ed.tool.units);
    let size = match p.height {
        Some(h) => format!("{} \u{d7} {}", l(p.size), l(h)),
        None => format!("\u{2300} {}", l(p.size)),
    };
    match p.system {
        Some(k) => format!("{size} \u{b7} {}", super::tr(ru, &format!("mep.kind.{}", k.name()))),
        None => size,
    }
}

/// Corners of the opening in the scene: across the direction, the width level.
fn opening(at: Vec3, dir: Vec3, size: f32, height: Option<f32>) -> Vec<Vec3> {
    let u = Vec3::Z.cross(dir).try_normalize().unwrap_or(Vec3::X);
    let v = dir.cross(u);
    match height {
        Some(h) => [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(a, b): (f32, f32)| at + u * (a * size / 2.0) + v * (b * h / 2.0))
            .to_vec(),
        None => (0..SIDES)
            .map(|k| {
                let (s, c) = (std::f32::consts::TAU * k as f32 / SIDES as f32).sin_cos();
                at + (u * c + v * s) * (size / 2.0)
            })
            .collect(),
    }
}

/// A free place for a chip of `size` beyond `tip` along `away`, else around it, inside `view`.
fn place(tip: Pos2, away: Vec2, size: Vec2, view: Rect, taken: &[Rect]) -> Option<Rect> {
    let away = if away.length() > 1.0 { away.normalized() } else { Vec2::new(0.0, -1.0) };
    let first = away.angle();
    // straight on, then ever further to both sides; then the same one chip further out
    let turns = [0.0f32, 0.5, -0.5, 1.0, -1.0, 1.6, -1.6, 2.4, -2.4, std::f32::consts::PI];
    (0..3).find_map(|ring| {
        turns.iter().find_map(|t| {
            let d = Vec2::angled(first + t);
            let reach = GAP + ring as f32 * (size.y + GAP) + (size.x / 2.0 * d.x.abs() + size.y / 2.0 * d.y.abs());
            let r = Rect::from_center_size(tip + d * reach, size);
            (view.contains_rect(r) && !taken.iter().any(|o| o.expand(2.0).intersects(r))).then_some(r)
        })
    })
}

/// Everything the layer paints this frame; `measure` gives the size of a chip.
fn lay_out(ports: &[WorldPort], cam: &Cam, o: SceneOrigin, near: Option<Pos2>, dark: bool, ink: Color32, text: impl Fn(&WorldPort) -> String, measure: impl Fn(&str) -> Vec2) -> Vec<Drawn> {
    let mut out: Vec<Drawn> = ports
        .iter()
        .filter_map(|p| {
            let (at, d) = (scene_at(p, o), p.dir);
            let dir = Vec3::new(d.0 as f32, d.1 as f32, d.2 as f32).try_normalize()?;
            let size = p.size as f32;
            let len = (size.max(p.height.unwrap_or(0.0) as f32) * ARROW.0).clamp(ARROW.1, ARROW.2);
            let (from, tip) = (cam.to_screen(at)?, cam.to_screen(at + dir * len)?);
            if !cam.rect.contains(from) {
                return None;
            }
            let outline = opening(at, dir, size, p.height.map(|h| h as f32)).into_iter().map(|q| cam.to_screen(q)).collect::<Option<Vec<_>>>()?;
            let color = p.system.map_or(ink, |k| crate::tools::mep_kind_color(k, dark));
            Some(Drawn { outline, from, tip, color, text: text(p), chip: None })
        })
        .collect();
    // arrows are never covered; the connector under the pointer gets its chip before the others
    let mut taken: Vec<Rect> = out.iter().map(|d| Rect::from_center_size(d.tip, Vec2::splat(6.0))).collect();
    let mut order: Vec<usize> = (0..out.len()).collect();
    if let Some(n) = near {
        let d = |i: usize| ((out[i].tip - n).length().min((out[i].from - n).length()) > 14.0) as u8;
        order.sort_by_key(|i| d(*i));
    }
    for i in order {
        let chip = place(out[i].tip, out[i].tip - out[i].from, measure(&out[i].text), cam.rect, &taken);
        taken.extend(chip);
        out[i].chip = chip;
    }
    out
}

/// Whether the layer is drawn, and then whether for all equipment or for the selection only.
/// `busy`: something is being dragged.
fn layer(nav: &Nav, tool: Tool, busy: bool) -> Option<bool> {
    let on = nav.ports && !busy && nav.cat_visible("other") && !crate::ai::render_off::capturing();
    on.then_some(nav.ports_all || matches!(tool, Tool::Mep(_)))
}

/// The layer of this frame, painted under the grips.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(painter: &egui::Painter, view: &Viewport, ed: &Editor, cam: &Cam, tool: Tool, bodies: &Bodies, near: Option<Pos2>, busy: bool, ru: bool) {
    let Some(all) = layer(&view.nav, tool, busy) else { return };
    let clip = view.clip();
    let ports = wanted(ed, all, cam.eye, |p| {
        let q = scene_at(p, ed.scene_origin());
        Target::from_sel(Sel::Comp(p.comp)).is_some_and(|t| bodies.of(t).is_some())
            && cam.to_screen(q).is_some_and(|s| cam.rect.contains(s))
            && clip.keeps(q)
    });
    let ov = crate::overlay::pal(view.dark);
    let font = egui::FontId::proportional(ddc_ui::theme::type_size::LABEL);
    let measure = |t: &str| painter.layout_no_wrap(t.to_string(), font.clone(), ov.ink).size() + Vec2::new(8.0, 4.0);
    let out = lay_out(&ports, cam, ed.scene_origin(), near, view.dark, ov.ink, |p| text_of(p, ed, ru), measure);
    for d in &out {
        let s = Stroke::new(2.0, d.color);
        painter.add(Shape::closed_line(d.outline.clone(), s));
        painter.line_segment([d.from, d.tip], s);
        let a = d.tip - d.from;
        if a.length() > 4.0 {
            let u = a.normalized();
            let (n, back) = (u.rot90(), d.tip - u * 8.0);
            painter.add(Shape::convex_polygon(vec![d.tip, back + n * 4.0, back - n * 4.0], d.color, Stroke::NONE));
        }
    }
    for d in &out {
        if let Some(r) = d.chip {
            paint::label(painter, r.center(), &d.text, ov.ink, ov.plate, Some(d.color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_render::{Aabb, OrbitCamera};

    const UNIT: &str = "family Unit\ncategory equipment\nhost floor\nparam W length type 600mm\ntype \"Std\" W=600mm\nextrude B rect(0, 0, W, 400mm) z(0, 500mm)\nconnector Flow pipe heating at(W, 200mm, 400mm) dir(1, 0, 0) size(50mm)\nconnector Air duct supply_air at(300mm, 200mm, 500mm) dir(0, 0, 1) size(300mm, 200mm)\n";

    fn placed(n: usize) -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        let f = ed.model.load_family(UNIT).unwrap();
        let t = ed.model.comp_type_id(f, "Std").unwrap().unwrap();
        for k in 0..n {
            ed.model.add_component(&ddc_model::CompSpec::at(ed.level, t, (k % 6) as f64 * 0.7, (k / 6) as f64 * 0.5)).unwrap();
        }
        ed.reload().unwrap();
        ed
    }

    fn cam(distance: f32) -> Cam {
        let c = OrbitCamera { target: Vec3::new(1.8, 1.0, 0.3), distance, ..OrbitCamera::default() };
        Cam::new(&c, Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0)))
    }

    fn drawn(ed: &Editor, all: bool, dist: f32) -> Vec<Drawn> {
        let (c, id) = (cam(dist), |_: &WorldPort| true);
        let p = wanted(ed, all, c.eye, id);
        lay_out(&p, &c, SceneOrigin::default(), None, false, Color32::BLACK, |p| text_of(p, ed, false), |t| Vec2::new(7.0 * t.chars().count() as f32, 18.0)) // design-lint: data
    }

    #[test]
    fn selected_equipment_shows_direction_size_and_system() {
        let mut ed = placed(2);
        assert!(drawn(&ed, false, 5.0).is_empty(), "nothing selected, no networks: a clean view");
        let id = ed.model.component_ports(None).unwrap()[0].comp;
        ed.selection = vec![Sel::Comp(id)];
        let d = drawn(&ed, false, 5.0);
        assert_eq!(d.len(), 2, "both connectors of the selected one, none of the other");
        let sys = |k: &str| super::super::tr(false, &format!("mep.kind.{k}"));
        let plain = |i: usize| d[i].text.replace('\u{a0}', " ");
        assert!(plain(0).contains("50") && plain(0).ends_with(&sys("heating")), "{}", plain(0));
        assert!(plain(1).contains("300") && plain(1).contains("200") && plain(1).ends_with(&sys("supply_air")), "{}", plain(1));
        assert_eq!((d[0].outline.len(), d[1].outline.len()), (SIDES, 4), "round and rectangular");
        assert_ne!(d[0].color, d[1].color, "each in the colour of its system");
        assert!(d[1].tip.y < d[1].from.y - 10.0, "the duct leaves upwards");
        assert_eq!(drawn(&ed, true, 5.0).len(), 4, "networks: every connector");
    }

    #[test]
    fn chips_never_cover_one_another() {
        let ed = placed(48);
        for dist in [4.0, 9.0, 25.0] {
            let d = drawn(&ed, true, dist);
            let chips: Vec<Rect> = d.iter().filter_map(|x| x.chip).collect();
            assert!(chips.len() >= 6, "{dist}: {} chips", chips.len());
            for (i, a) in chips.iter().enumerate() {
                assert!(chips[i + 1..].iter().all(|b| !a.intersects(*b)), "{dist}: chip {i} is covered");
            }
        }
        let far = drawn(&ed, true, 25.0);
        assert!(far.iter().any(|x| x.chip.is_none()), "no room: the arrow stands without its chip");
    }

    /// The arrows go with the equipment, whichever cut takes it: box, turned box or a free plane.
    #[test]
    fn a_connector_behind_any_cut_is_not_drawn() {
        let mut ed = placed(1);
        ed.selection = vec![Sel::Comp(ed.model.component_ports(None).unwrap()[0].comp)];
        let scene = crate::edit3d::scene3d::compose(&mut ed).0;
        let bodies = Bodies::update(None, &ed, &scene, &[]);
        let c = cam(5.0);
        let lines = |v: &Viewport| {
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                let p = ctx.layer_painter(egui::LayerId::background());
                show(&p, v, &ed, &c, Tool::Select, &bodies, None, false, false);
            });
            out.shapes.iter().filter(|s| matches!(s.shape, Shape::LineSegment { .. })).count()
        };
        let mut v = Viewport::new();
        assert_eq!(lines(&v), 2, "both connectors, nothing cut");
        v.free = crate::view3d::free_plane::FreePlane::new(Vec3::new(-5.0, 0.0, 0.0), Vec3::X);
        assert_eq!(lines(&v), 0, "all of it is behind the plane");
        v.free = None;
        // holds the unit as it stands; turned by 90 degrees about its centre it stands across
        v.section_box = Some(Aabb { min: Vec3::new(-9.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 2.0) });
        assert_eq!(lines(&v), 2);
        v.turn = std::f32::consts::FRAC_PI_2;
        assert_eq!(lines(&v), 0, "outside the turned box");
    }

    #[test]
    fn the_layer_switches_off() {
        let mut nav = Nav::default();
        assert_eq!(layer(&nav, Tool::Select, false), Some(false), "the selection by itself");
        assert_eq!(layer(&nav, Tool::Mep(super::super::mep_draw::Kind::Pipe), false), Some(true), "a network tool: all");
        nav.ports_all = true;
        assert_eq!(layer(&nav, Tool::Select, false), Some(true), "the Systems tab: all");
        assert_eq!(layer(&nav, Tool::Select, true), None, "nothing over a drag");
        nav.ports = false;
        assert_eq!(layer(&nav, Tool::Select, false), None);
    }
}
