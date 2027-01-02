// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Curtain wall family of the element contract: vertical 3D grips (top, bottom) beside the
//! lifted plan grips, and the panel as a real sub-element with its own properties section.
//! Plan grips live in `grips.rs` (`Kind::Curtain`): ends, move, arc. Every drag is one model
//! operation, so one undo restores it.

use crate::off_why::Why as _;
use crate::scene_origin::SceneOrigin;
use crate::edit3d::grips::{elev, lifted, p3, Axis3, Grip3, Provider, Role3};
use crate::edit3d::pick::{Cat, Target};
use crate::editor::cw::{panel_of, PANEL_KINDS};
use crate::editor::{Editor, Sel};
use crate::grips::Change;
use crate::tr;
use crate::ui_kit;
use crate::units::{edit_length, unit_label};
use crate::curtain_edit::{cwe_err, CurtainEditor};
use ddc_geom::arc::edge_mid;
use ddc_geom::curtain::Axis;
use ddc_geom::curtain_edit::CurtainEdit;
use ddc_geom::{v2, V2};
use ddc_model::{CurtainSpec, Error, Model, PanelKind};
use ddc_render::glam::Vec3;

/// Lowest height a drag may leave, m.
pub const MIN_HEIGHT: f64 = 0.1;

fn bad(key: &str) -> Error {
    Error::Invalid(key.into())
}

/// How far a plan grip of a grid line stands off the wall axis, m.
const LINE_OFF: f64 = 0.25;

/// Axis, grid as the grid window has it and base elevation of curtain wall `cw`.
pub(crate) fn grid_of(m: &Model, cw: i64) -> Result<(Axis, CurtainEdit, f64), Error> {
    let l = m.curtain_layout(cw)?;
    let (axis, e) = crate::edit_bind::curtain_start(m.curtain_edit(cw)?, &l).ok_or_else(|| bad("e3d.err.unsupported"))?;
    Ok((axis, e, l.z0))
}

/// The grid with inner line `k` dragged to `at`, by the rules of the grid window: a locked line
/// stays, a line stops short of its neighbour, hand edits stay.
pub(crate) fn dragged_line(m: &Model, cw: i64, vertical: bool, k: usize, at: f64) -> Result<(Axis, CurtainEdit, f64), Error> {
    let (axis, e, z0) = grid_of(m, cw)?;
    let mut w = CurtainEditor::new(axis, e);
    // a grip in 3D carries single precision
    w.place_line(vertical, k, (at * 1e5).round() / 1e5).map_err(|e| Error::Invalid(cwe_err(&e)))?;
    Ok((axis, w.e, z0))
}

/// Where a pointer drag of line `k` lands: the even place between its neighbours, a level (a
/// horizontal line) or a grid crossing (a vertical one) within `r`; else `at`.
pub(crate) fn line_snap(m: &Model, cw: i64, vertical: bool, k: usize, at: f64, r: f64) -> f64 {
    let Ok((axis, e, z0)) = grid_of(m, cw) else {
        return at;
    };
    let l = if vertical { &e.u } else { &e.v };
    let mut to = vec![];
    if let (Some(a), Some(b)) = (l.get(k.wrapping_sub(1)), l.get(k + 1)) {
        to.push((a + b) / 2.0);
    }
    if !vertical {
        if let Ok(mut st) = m.sql().prepare("SELECT elevation FROM level") {
            if let Ok(rows) = st.query_map([], |x| x.get::<_, f64>(0)) {
                to.extend(rows.flatten().map(|z| z - z0));
            };
        }
    } else if axis.arc.is_none() {
        let d = axis.b - axis.a;
        for g in m.grids().unwrap_or_default().iter().filter(|g| g.spec.bulge == 0.0) {
            let a = v2(g.spec.a.0, g.spec.a.1);
            let q = v2(g.spec.b.0, g.spec.b.1) - a;
            let den = d.x * q.y - d.y * q.x;
            if den.abs() < 1e-9 {
                continue;
            }
            let w = a - axis.a;
            let along = (w.x * d.y - w.y * d.x) / den;
            if (-0.01..=1.01).contains(&along) {
                to.push((w.x * q.y - w.y * q.x) / den * axis.length());
            }
        }
    }
    to.into_iter()
        .filter(|x| (x - at).abs() <= r)
        .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))
        .unwrap_or_else(|| CurtainEditor::rounded(at))
}

/// Unit tangent of the axis at `s`.
fn tangent(axis: &Axis, s: f64) -> V2 {
    let n = axis.left_at(s);
    v2(n.y, -n.x)
}

/// Plan point of the grip of vertical line `k`, off the axis.
fn line_grip(axis: &Axis, e: &CurtainEdit, k: usize) -> Option<V2> {
    let s = *e.u.get(k)?;
    Some(axis.point_at(s) + axis.left_at(s) * LINE_OFF)
}

/// Plan grips of the inner vertical lines: (line, point).
pub(crate) fn line_grips(m: &Model, cw: i64) -> Vec<(u32, V2)> {
    let Ok((axis, e, _)) = grid_of(m, cw) else {
        return vec![];
    };
    if e.tilt != 0.0 {
        return vec![];
    }
    (1..e.u.len().saturating_sub(1)).filter_map(|k| Some((k as u32, line_grip(&axis, &e, k)?))).collect()
}

/// The point before line `k` that its plan distance is measured from.
pub(crate) fn line_anchor(m: &Model, cw: i64, k: u32) -> Option<V2> {
    let (axis, e, _) = grid_of(m, cw).ok()?;
    line_grip(&axis, &e, (k as usize).checked_sub(1)?)
}

/// A typed distance to the line before: taken along the wall, also on an arc.
pub(crate) fn line_retarget(m: &Model, g: &crate::grips::Grip, from: V2, value: f64) -> Option<V2> {
    let crate::grips::Role::GridLine(k) = g.role else {
        return None;
    };
    let (axis, e, _) = grid_of(m, g.id).ok()?;
    let before = line_grip(&axis, &e, (k as usize).checked_sub(1)?)?;
    if (before - from).len() > 1e-6 {
        return None;
    }
    let s = e.u[k as usize - 1] + value;
    Some(axis.point_at(s) + axis.left_at(s) * LINE_OFF)
}

/// A pointer at `to` while line `k` is dragged in plan: held on the grips' line and snapped.
pub(crate) fn line_pointer(m: &Model, cw: i64, k: u32, to: V2, r: f64) -> V2 {
    let Ok((axis, _, _)) = grid_of(m, cw) else {
        return to;
    };
    let s = line_snap(m, cw, true, k as usize, axis.param_of(to), r);
    axis.point_at(s) + axis.left_at(s) * LINE_OFF
}

/// 3D grips of the inner grid lines; the grip number is the line and its direction.
fn grid_grips(m: &Model, o: SceneOrigin, t: Target, out: &mut Vec<Grip3>) {
    let Ok((axis, e, z0)) = grid_of(m, t.id) else {
        return;
    };
    if e.tilt != 0.0 || e.u.len() < 2 || e.v.len() < 2 {
        return;
    }
    let z = (z0 - o.z) as f32;
    let mut grip = |vertical: bool, k: usize, pos: Vec3, dir: Vec3, gap: f64| {
        out.push(Grip3 {
            target: t,
            role: Role3::Ext((k as u32) << 1 | vertical as u32),
            pos,
            axis: Axis3::Line(dir),
            anchor: pos - dir * gap as f32,
        });
    };
    for k in 1..e.u.len() - 1 {
        let (p, d) = (axis.point_at(e.u[k]), tangent(&axis, e.u[k]));
        let pos = o.at(p.x, p.y, z + ((e.v[0] + e.v[1]) / 2.0) as f32);
        grip(true, k, pos, p3(d.x, d.y, 0.0), e.u[k] - e.u[k - 1]);
    }
    let p = axis.point_at((e.u[0] + e.u[1]) / 2.0);
    for k in 1..e.v.len() - 1 {
        grip(false, k, o.at(p.x, p.y, z + e.v[k] as f32), Vec3::Z, e.v[k] - e.v[k - 1]);
    }
}

/// Line, direction and new place of the grid grip `g` moved to `to`.
fn grid_move(m: &Model, g: &Grip3, n: u32, to: Vec3) -> Result<(bool, usize, f64), Error> {
    let Axis3::Line(dir) = g.axis else {
        return Err(bad("e3d.err.unsupported"));
    };
    let (vertical, k) = (n & 1 == 1, (n >> 1) as usize);
    let (_, e, _) = grid_of(m, g.target.id)?;
    let l = if vertical { &e.u } else { &e.v };
    let was = *l.get(k).ok_or_else(|| bad("e3d.err.unsupported"))?;
    Ok((vertical, k, was + f64::from((to - g.pos).dot(dir))))
}

/// The wall after its top (`top`) or bottom edge moved by `dz` metres. The bottom keeps the top
/// in place. Refuses a height under [`MIN_HEIGHT`].
pub fn resized(s: &CurtainSpec, top: bool, dz: f64) -> Result<CurtainSpec, Error> {
    let mut s = s.clone();
    if top {
        s.height += dz;
    } else {
        s.base_offset += dz;
        s.height -= dz;
    }
    if !(s.height >= MIN_HEIGHT) {
        return Err(bad("e3d.err.cw_height"));
    }
    Ok(s)
}

/// Provider of the 3D grips of curtain walls.
pub struct CurtainGrips;

impl Provider for CurtainGrips {
    fn key(&self) -> &'static str {
        "curtain"
    }

    fn owns(&self, t: Target) -> bool {
        t.cat == Cat::Curtain
    }

    fn grips(&self, m: &Model, o: SceneOrigin, t: Target) -> Result<Vec<Grip3>, Error> {
        let mut out = vec![];
        lifted(m, o, t, &mut out)?;
        let s = m.curtain_wall(t.id)?;
        // a sloped top is edited as a profile: a height grip would fight it
        if s.top.is_empty() {
            let (a, b) = (v2(s.a.0, s.a.1), v2(s.b.0, s.b.1));
            let c = if s.bulge != 0.0 {
                edge_mid(a, b, s.bulge)
            } else {
                (a + b) * 0.5
            };
            let zb = elev(m, s.level)? + s.base_offset - o.z;
            let (base, top) = (o.at(c.x, c.y, zb as f32), o.at(c.x, c.y, (zb + s.height) as f32));
            out.push(Grip3 {
                target: t,
                role: Role3::Top,
                pos: top,
                axis: Axis3::Line(Vec3::Z),
                anchor: base,
            });
            out.push(Grip3 {
                target: t,
                role: Role3::Base,
                pos: base,
                axis: Axis3::Line(Vec3::NEG_Z),
                anchor: top,
            });
        }
        grid_grips(m, o, t, &mut out);
        Ok(out)
    }

    fn snapped(&self, m: &Model, _o: SceneOrigin, g: &Grip3, to: Vec3, r: f32) -> Vec3 {
        let (Role3::Ext(n), Axis3::Line(dir)) = (&g.role, g.axis) else {
            return to;
        };
        let Ok((vertical, k, at)) = grid_move(m, g, *n, to) else {
            return to;
        };
        to + dir * (line_snap(m, g.target.id, vertical, k, at, f64::from(r)) - at) as f32
    }

    fn apply(&self, m: &mut Model, _o: SceneOrigin, g: &Grip3, to: Vec3) -> Result<(), Error> {
        let d = g.delta(to);
        match &g.role {
            Role3::Ext(n) => {
                let (vertical, k, at) = grid_move(m, g, *n, to)?;
                let (_, e, _) = dragged_line(m, g.target.id, vertical, k, at)?;
                if e == grid_of(m, g.target.id)?.1 {
                    return Err(bad("e3d.err.noop"));
                }
                m.save_curtain_edit(g.target.id, &e)
            }
            Role3::Plan(p) => crate::grips::apply(m, p, v2(p.pos.x + d.0, p.pos.y + d.1)),
            Role3::Top | Role3::Base => {
                let s = resized(&m.curtain_wall(g.target.id)?, g.role == Role3::Top, d.2)?;
                crate::grips::write(m, &crate::grips::Change::Curtain(g.target.id, s))
            }
            _ => Err(bad("e3d.err.unsupported")),
        }
    }

    fn preview(&self, m: &Model, o: SceneOrigin, g: &Grip3, to: Vec3) -> Result<Vec<Vec<Vec3>>, Error> {
        if let Role3::Ext(n) = g.role {
            let (vertical, k, at) = grid_move(m, g, n, to)?;
            let (axis, e, z0) = dragged_line(m, g.target.id, vertical, k, at)?;
            let z = (z0 - o.z) as f32;
            let line = if vertical {
                let p = axis.point_at(e.u[k]);
                vec![o.at(p.x, p.y, z), o.at(p.x, p.y, z + e.v[e.v.len() - 1] as f32)]
            } else {
                let len = axis.length();
                (0..=24)
                    .map(|i| {
                        let p = axis.point_at(len * f64::from(i) / 24.0);
                        o.at(p.x, p.y, z + e.v[k] as f32)
                    })
                    .collect()
            };
            return Ok(vec![line]);
        }
        let d = g.delta(to);
        let (change, z) = match &g.role {
            Role3::Plan(p) => (
                crate::grips::compute(m, p, v2(p.pos.x + d.0, p.pos.y + d.1))?,
                g.pos.z,
            ),
            Role3::Top | Role3::Base => {
                let s = resized(&m.curtain_wall(g.target.id)?, g.role == Role3::Top, d.2)?;
                (Change::Curtain(g.target.id, s), to.z)
            }
            _ => return Err(bad("e3d.err.unsupported")),
        };
        Ok(crate::grips::outline(&change)
            .into_iter()
            .map(|l| l.into_iter().map(|p| o.at(p.x, p.y, z)).collect())
            .collect())
    }
}

/// Label of a panel type, from the catalog.
pub fn kind_label(k: PanelKind) -> String {
    tr(&format!("curtain_props.cw.kind.{}", k.as_str()), &[])
}

/// Index of the neighbouring cell, or None at the ends of the list.
pub fn neighbour(n: usize, k: u32, forward: bool) -> Option<u32> {
    if forward {
        ((k as usize) + 1 < n).then_some(k + 1)
    } else {
        k.checked_sub(1)
    }
}

/// Properties of a selected panel: type, name, door swing, size, areas, and the way to the
/// neighbouring panels or the whole wall. Every edit is one undo step. False: no such panel.
pub fn panel_section(ui: &mut egui::Ui, ed: &mut Editor, id: i64, k: u32) -> bool {
    let u = ed.tool.units;
    let Some(n) = ed.curtain(id).map(|c| c.layout.layout.cells.len()) else {
        return false;
    };
    let Some((cell, p)) = ed.curtain(id).and_then(|c| panel_of(c, k)) else {
        return false;
    };
    let (w, h, area, net, i, j) = (
        cell.width,
        cell.height,
        cell.area,
        cell.net_area,
        cell.i,
        cell.j,
    );
    let mut kind = None;
    let mut name = None;
    let mut swing = None;
    let name_key = egui::Id::new(("e3.cw.panel.name", id, k));
    ui_kit::props(ui, "sel", |ui| {
        ui_kit::kv(
            ui,
            &tr("curtain_props.cw.panel", &[]),
            tr(
                "curtain_props.cw.panel_cell",
                &[
                    ("i", &(i + 1).to_string()),
                    ("j", &(j + 1).to_string()),
                    ("id", &id.to_string()),
                ],
            ),
        );
        let names: Vec<String> = PANEL_KINDS.iter().map(|k| kind_label(*k)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut sel = PANEL_KINDS.iter().position(|k| *k == p.kind).unwrap_or(0);
        if ui_kit::kv_dropdown(ui, &tr("curtain_props.cw.kind", &[]), "sel.panel", &mut sel, &names).changed() {
            kind = PANEL_KINDS.get(sel).copied();
        }
        let name_label = tr("curtain_props.cw.name", &[]);
        ui_kit::kv_widget(ui, &name_label, |ui| {
            let editing: Option<String> = ui.data(|d| d.get_temp(name_key));
            let mut text = editing.clone().unwrap_or_else(|| p.name.clone());
            let th = ddc_ui::theme::of(ui.ctx());
            let r = ddc_ui::widgets::TextField::new(&mut text)
                .id_salt(name_key)
                .labelled_by(name_key.with("lbl"), &name_label)
                .width(ui_kit::WIDGET_W)
                .show(ui, &th)
                .response;
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(name_key, text.clone()));
            } else if editing.is_some() {
                ui.data_mut(|d| d.remove::<String>(name_key));
            }
            if r.lost_focus() && text != p.name {
                name = Some(text);
            }
        });
        if p.kind == PanelKind::Door {
            let (mut side, mut hinge) = (p.swing_side, p.swing_hinge);
            let a = ui_kit::kv_widget(ui, &tr("curtain_props.cw.swing_side", &[]), |ui| {
                ui.add(egui::Checkbox::without_text(&mut side)).changed()
            });
            let b = ui_kit::kv_widget(ui, &tr("curtain_props.cw.swing_hinge", &[]), |ui| {
                ui.add(egui::Checkbox::without_text(&mut hinge)).changed()
            });
            if a || b {
                swing = Some((side, hinge));
            }
        }
        ui_kit::kv_num(
            ui,
            &tr("curtain_props.cw.size", &[]),
            format!(
                "{} \u{d7} {} {}",
                edit_length(w, u),
                edit_length(h, u),
                unit_label(u)
            ),
        );
        ui_kit::kv_num(ui, &tr("curtain_props.cw.cell_area", &[]), crate::unit_text::area_ui(area));
        ui_kit::kv_num(ui, &tr("curtain_props.cw.panel_area", &[]), crate::unit_text::area_ui(net));
    });
    let mut go = None;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let prev = neighbour(n, k, false);
        let next = neighbour(n, k, true);
        if ui
            .add_enabled(prev.is_some(), egui::Button::new("<")).why_off("end")
            .on_hover_text(tr("curtain_props.cw.prev", &[]))
            .clicked()
        {
            go = prev.map(|q| Sel::Panel(id, q));
        }
        if ui
            .add_enabled(next.is_some(), egui::Button::new(">")).why_off("end")
            .on_hover_text(tr("curtain_props.cw.next", &[]))
            .clicked()
        {
            go = next.map(|q| Sel::Panel(id, q));
        }
        if ui.button(tr("curtain_props.cw.wall", &[])).clicked() {
            go = Some(Sel::Curtain(id));
        }
    });
    if let Some(kd) = kind {
        ed.set_panel_kind(id, k, kd);
    }
    if let Some(nm) = name {
        ed.set_panel(id, k, |p| p.name = nm);
    }
    if let Some((side, hinge)) = swing {
        ed.set_panel(id, k, |p| {
            p.swing_side = side;
            p.swing_hinge = hinge;
        });
    }
    if let Some(s) = go {
        ed.selection = vec![s];
    }
    ui_kit::hint(ui, tr("curtain_props.cw.panel_hint", &[]));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::OpFn;
    use crate::grips::{self, Kind, Role};
    use std::sync::Arc;

    fn facade() -> (Editor, i64) {
        let mut e = Editor::new_in_memory().unwrap();
        e.add_curtains(&[(v2(0.0, 0.0), v2(6.0, 0.0), 0.0)]);
        let id = e.curtains[0].id;
        (e, id)
    }

    fn drag(e: &mut Editor, id: i64, role: Role, to: ddc_geom::V2) -> Result<(), Error> {
        let g = grips::grips(&e.model, Kind::Curtain, id)
            .unwrap()
            .into_iter()
            .find(|g| g.role == role)
            .expect("grip");
        let f = OpFn(Arc::new(move |m: &mut Model| grips::apply(m, &g, to)));
        e.run_op(f)
    }

    #[test]
    fn plan_grips_cover_ends_and_move() {
        let (e, id) = facade();
        let roles: Vec<Role> = grips::grips(&e.model, Kind::Curtain, id)
            .unwrap()
            .into_iter()
            .map(|g| g.role)
            .collect();
        assert_eq!(
            roles,
            [Role::End(0), Role::End(1), Role::Move, Role::GridLine(1), Role::GridLine(2), Role::GridLine(3)]
        );
    }

    fn line_grip3(e: &Editor, id: i64, vertical: bool, k: u32) -> Grip3 {
        let t = Target::new(Cat::Curtain, id);
        crate::edit3d::grips::grips_of(&e.model, e.scene_origin(), t)
            .into_iter()
            .find(|g| g.role == Role3::Ext(k << 1 | vertical as u32))
            .expect("grid line grip")
    }

    fn drag3(e: &mut Editor, g: Grip3, to: Vec3) -> Result<(), Error> {
        let o = e.scene_origin();
        e.run_op(OpFn(Arc::new(move |m: &mut Model| crate::edit3d::grips::apply(m, o, &g, to))))
    }

    #[test]
    fn a_grid_line_moves_by_its_grip_and_takes_a_typed_distance() {
        let (mut e, id) = facade();
        let g = line_grip3(&e, id, true, 1);
        drag3(&mut e, g.clone(), g.typed(2.0, g.pos)).unwrap();
        assert!((grid_of(&e.model, id).unwrap().1.u[1] - 2.0).abs() < 1e-5);
        e.undo();
        assert!((grid_of(&e.model, id).unwrap().1.u[1] - 1.5).abs() < 1e-9);
        // short of the neighbour, never past it
        let g = line_grip3(&e, id, true, 1);
        drag3(&mut e, g.clone(), g.typed(9.0, g.pos)).unwrap();
        assert!(grid_of(&e.model, id).unwrap().1.u[1] < 3.0);
        let g = line_grip3(&e, id, false, 1);
        let was = grid_of(&e.model, id).unwrap().1.v[1];
        drag3(&mut e, g.clone(), g.pos + Vec3::Z * 0.2).unwrap();
        assert!((grid_of(&e.model, id).unwrap().1.v[1] - was - 0.2).abs() < 0.011);
    }

    #[test]
    fn typed_and_even_places_of_a_grid_line_are_not_rounded() {
        let (mut e, id) = facade();
        let u = |e: &Editor, k: usize| grid_of(&e.model, id).unwrap().1.u[k];
        let g = line_grip3(&e, id, true, 1);
        drag3(&mut e, g.clone(), g.typed(1.234, g.pos)).unwrap();
        assert!((u(&e, 1) - 1.234).abs() < 1e-9, "{}", u(&e, 1));
        let g = line_grip3(&e, id, true, 2);
        drag3(&mut e, g.clone(), g.typed(0.016, g.pos)).unwrap();
        assert!((u(&e, 2) - 1.25).abs() < 1e-9, "{}", u(&e, 2));
        let even = line_snap(&e.model, id, true, 1, 0.62, 0.1);
        assert_eq!(even, 0.625);
        let (_, grid, _) = dragged_line(&e.model, id, true, 1, even).unwrap();
        assert!((grid.u[1] - 0.625).abs() < 1e-9, "{}", grid.u[1]);
        assert_eq!(line_snap(&e.model, id, true, 1, 0.8137, 0.01), 0.81);
    }

    #[test]
    fn a_locked_grid_line_is_not_dragged() {
        let (mut e, id) = facade();
        let mut grid = grid_of(&e.model, id).unwrap().1;
        grid.pin(true, 1, true).unwrap();
        e.run_op(OpFn(Arc::new(move |m: &mut Model| m.save_curtain_edit(id, &grid)))).unwrap();
        let g = line_grip3(&e, id, true, 1);
        assert!(drag3(&mut e, g.clone(), g.typed(2.0, g.pos)).is_err());
        assert!((grid_of(&e.model, id).unwrap().1.u[1] - 1.5).abs() < 1e-9);
    }

    #[test]
    fn a_dragged_grid_line_snaps_to_the_even_place_only_when_near() {
        let (e, id) = facade();
        assert_eq!(line_snap(&e.model, id, true, 2, 3.04, 0.1), 3.0);
        assert_eq!(line_snap(&e.model, id, true, 2, 3.04, 0.01), 3.04);
    }

    #[test]
    fn a_grid_line_moves_in_plan_and_by_a_typed_distance() {
        let (mut e, id) = facade();
        drag(&mut e, id, Role::GridLine(1), v2(2.0, LINE_OFF)).unwrap();
        assert!((grid_of(&e.model, id).unwrap().1.u[1] - 2.0).abs() < 1e-9);
        let g = grips::grips(&e.model, Kind::Curtain, id)
            .unwrap()
            .into_iter()
            .find(|g| g.role == Role::GridLine(1))
            .unwrap();
        let d = grips::dims(&e.model, &g, g.pos).unwrap()[0].clone();
        e.run_op(OpFn(Arc::new(move |m: &mut Model| grips::apply_value(m, &g, &d, 1.0)))).unwrap();
        assert!((grid_of(&e.model, id).unwrap().1.u[1] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn end_grip_stretches_and_one_undo_restores() {
        let (mut e, id) = facade();
        drag(&mut e, id, Role::End(1), v2(8.0, 0.0)).unwrap();
        assert!((e.curtain(id).unwrap().length() - 8.0).abs() < 1e-9);
        e.undo();
        assert!((e.curtain(id).unwrap().length() - 6.0).abs() < 1e-9);
    }

    #[test]
    fn end_grip_refuses_a_zero_length_wall_and_leaves_the_model() {
        let (mut e, id) = facade();
        let head = e.model.change_head();
        let g = grips::grips(&e.model, Kind::Curtain, id)
            .unwrap()
            .into_iter()
            .find(|g| g.role == Role::End(1))
            .unwrap();
        let err = grips::compute(&e.model, &g, v2(0.0, 0.0)).unwrap_err();
        assert!(err.to_string().contains("curtain wall"), "{err}");
        assert_eq!(e.model.change_head(), head);
    }

    #[test]
    fn move_grip_keeps_panels_in_their_cells() {
        let (mut e, id) = facade();
        e.set_panel_kind(id, 1, PanelKind::Door);
        // along the axis: a re-fit by position would shift the door out of its cell
        drag(&mut e, id, Role::Move, v2(5.0, 0.0)).unwrap();
        let c = e.curtain(id).unwrap();
        assert_eq!(c.spec().a, (2.0, 0.0));
        assert_eq!(c.layout.panels[1].kind, PanelKind::Door);
        assert_eq!(c.qty.doors, 1);
        e.undo();
        assert_eq!(e.curtain(id).unwrap().spec().a, (0.0, 0.0));
        assert_eq!(e.curtain(id).unwrap().qty.doors, 1);
    }

    #[test]
    fn arc_grip_bends_and_straightens() {
        let (mut e, id) = facade();
        e.edit_curtain(id, |s| s.bulge = 0.3);
        let roles: Vec<Role> = grips::grips(&e.model, Kind::Curtain, id)
            .unwrap()
            .into_iter()
            .map(|g| g.role)
            .collect();
        assert!(roles.contains(&Role::Bulge));
        let a = e.curtain(id).unwrap().spec().a;
        let b = e.curtain(id).unwrap().spec().b;
        let chord_mid = v2((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        drag(&mut e, id, Role::Bulge, chord_mid).unwrap();
        assert_eq!(e.curtain(id).unwrap().spec().bulge, 0.0);
    }

    #[test]
    fn typed_length_reaches_the_end_grip_dimension() {
        let (e, id) = facade();
        let g = grips::grips(&e.model, Kind::Curtain, id)
            .unwrap()
            .into_iter()
            .find(|g| g.role == Role::End(1))
            .unwrap();
        let d = grips::dims(&e.model, &g, g.pos).unwrap();
        // the first dimension runs from the other end: typing 4 m sets the length
        assert!((d[0].value - 6.0).abs() < 1e-9);
        let to = d[0].retarget(4.0);
        assert!((to.x - 4.0).abs() < 1e-9 && to.y.abs() < 1e-9);
    }

    #[test]
    fn grips_3d_resize_the_wall_in_one_step() {
        let (mut e, id) = facade();
        let t = Target::new(Cat::Curtain, id);
        let h0 = e.curtain(id).unwrap().spec().height;
        let gs = crate::edit3d::grips::grips_of(&e.model, crate::scene_origin::SceneOrigin::level(0.0), t);
        assert!(gs.iter().any(|g| matches!(g.role, Role3::Plan(_))));
        let top = gs.iter().find(|g| g.role == Role3::Top).unwrap().clone();
        let to = top.pos + Vec3::new(0.0, 0.0, 0.5);
        crate::edit3d::grips::apply(&mut e.model, crate::scene_origin::SceneOrigin::level(0.0), &top, to).unwrap();
        assert!((e.model.curtain_wall(id).unwrap().height - (h0 + 0.5)).abs() < 1e-6);
        e.model.undo().unwrap();
        assert!((e.model.curtain_wall(id).unwrap().height - h0).abs() < 1e-9);

        // the bottom edge moves, the top stays
        let base = gs.iter().find(|g| g.role == Role3::Base).unwrap().clone();
        let to = base.pos + Vec3::new(0.0, 0.0, 0.5);
        crate::edit3d::grips::apply(&mut e.model, crate::scene_origin::SceneOrigin::level(0.0), &base, to).unwrap();
        let s = e.model.curtain_wall(id).unwrap();
        assert!((s.base_offset - 0.5).abs() < 1e-6);
        assert!((s.base_offset + s.height - h0).abs() < 1e-6);
    }

    #[test]
    fn grips_3d_refuse_a_collapsed_wall() {
        let (mut e, id) = facade();
        let t = Target::new(Cat::Curtain, id);
        let h0 = e.curtain(id).unwrap().spec().height;
        let top = crate::edit3d::grips::grips_of(&e.model, crate::scene_origin::SceneOrigin::level(0.0), t)
            .into_iter()
            .find(|g| g.role == Role3::Top)
            .unwrap();
        let to = top.pos - Vec3::new(0.0, 0.0, h0 as f32);
        let head = e.model.change_head();
        let err = crate::edit3d::grips::apply(&mut e.model, crate::scene_origin::SceneOrigin::level(0.0), &top, to).unwrap_err();
        assert!(matches!(&err, Error::Invalid(k) if k == "e3d.err.cw_height"));
        assert_eq!(e.model.change_head(), head);
    }

    #[test]
    fn a_sloped_top_has_no_height_grips() {
        let (mut e, id) = facade();
        e.edit_curtain(id, |s| s.top = vec![(0.0, 1.0), (6.0, 2.0)]);
        let t = Target::new(Cat::Curtain, id);
        let gs = crate::edit3d::grips::grips_of(&e.model, crate::scene_origin::SceneOrigin::level(0.0), t);
        assert!(gs.iter().all(|g| !matches!(g.role, Role3::Top | Role3::Base)));
        assert!(!gs.is_empty());
    }

    #[test]
    fn resized_checks_the_floor() {
        let (e, id) = facade();
        let s = e.curtain(id).unwrap().spec().clone();
        assert!(resized(&s, true, -s.height).is_err());
        assert_eq!(resized(&s, false, 0.5).unwrap().height, s.height - 0.5);
    }

    #[test]
    fn neighbours_stop_at_the_ends() {
        assert_eq!(neighbour(4, 0, false), None);
        assert_eq!(neighbour(4, 0, true), Some(1));
        assert_eq!(neighbour(4, 3, true), None);
        assert_eq!(neighbour(4, 3, false), Some(2));
    }

    #[test]
    fn panel_catalog_has_both_languages_and_no_cyrillic_in_en() {
        let en = ddc_ui::i18n::Catalog::new(ddc_ui::i18n::Lang::En);
        for k in PANEL_KINDS {
            let key = format!("curtain_props.cw.kind.{}", k.as_str());
            let t = en.t_in(ddc_ui::i18n::Lang::En, &key);
            assert!(t != key && t.chars().all(|c| !('\u{400}'..='\u{4ff}').contains(&c)));
            let ru = en.t_in(ddc_ui::i18n::Lang::Ru, &key);
            assert!(ru != key && ru != t);
        }
    }
}
