// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Host commands: openings and dormers from a sketch, roof by extrusion along a wall,
//! attaching wall tops, editing floor outline and shape. Each is one undo step.

use crate::fault::Said as _;
use super::Rec;
use crate::editor::Sel;
use crate::shell::EditorApp;
use ddc_model::{OpeningHost, RoofKind, RoofSpec, SketchHost};

pub fn register(app: &mut EditorApp) {
    app.register_command("arch.dormer", |a| opening(a, OpeningHost::Roof(0), true));
    app.register_command("arch.roof_opening", |a| {
        opening(a, OpeningHost::Roof(0), false)
    });
    app.register_command("str.slab_opening", |a| {
        opening(a, OpeningHost::Slab(0), false)
    });
    app.register_command("arch.ceiling_opening", |a| {
        opening(a, OpeningHost::Ceiling(0), false)
    });
    app.register_command("arch.roof_extrusion", roof_extrusion);
    app.register_command("ctx.wall.attach", attach_top);
    app.register_command("ctx.wall.detach", detach_top);
    app.register_command("ctx.floor.sketch", edit_boundary);
    app.register_command("ctx.floor.shape", |a| {
        if let Some(id) = slab_sel(a) {
            if let Err(e) = crate::shape_edit::begin(&mut a.ed, id) {
                a.ed.status = Some(e);
            }
        }
    });
}

fn opening(a: &mut EditorApp, h: OpeningHost, dormer: bool) {
    // a selected floor is the host directly; otherwise by outline position
    let sel = a.ed.selection.iter().find_map(|s| match s {
        Sel::Slab(i) => Some(*i),
        _ => None,
    });
    let h = match (h, sel) {
        (OpeningHost::Slab(_), Some(id)) => OpeningHost::Slab(id),
        _ => h,
    };
    if dormer && !level_has_roof(&a.ed) {
        a.ed.status = Some(a.sh.cat.t("host_shape.status.dormer_needs_roof"));
        return;
    }
    crate::sketch_mode::begin_opening(&mut a.ed, h, dormer);
}

fn level_has_roof(ed: &crate::editor::Editor) -> bool {
    ed.model
        .sql()
        .query_row("SELECT count(*) FROM roof WHERE level=?1", [ed.level], |r| r.get::<_, i64>(0))
        .is_ok_and(|n| n > 0)
}

/// "Edit boundary" of the selected floor, ceiling, roof or shaft: its outline opens as a sketch.
fn edit_boundary(a: &mut EditorApp) {
    let Some(host) = crate::edit_here::boundary_host(&a.ed.selection) else {
        a.ed.status = Some(a.sh.cat.t("host_shape.status.select_slab"));
        return;
    };
    if let SketchHost::Roof(id) = host {
        if matches!(a.ed.model.roof(id).map(|r| r.kind), Ok(RoofKind::Extrusion { .. })) {
            a.ed.status = Some(a.sh.cat.t("elem.roof.edit_footprint_off"));
            return;
        }
    }
    crate::sketch_mode::begin(&mut a.ed, host);
}

fn slab_sel(a: &mut EditorApp) -> Option<i64> {
    let id = a.ed.selection.iter().find_map(|s| match s {
        Sel::Slab(i) => Some(*i),
        _ => None,
    });
    if id.is_none() {
        a.ed.status = Some(a.sh.cat.t("host_shape.status.select_slab"));
    }
    id
}

fn walls_sel(a: &mut EditorApp) -> Vec<i64> {
    let v: Vec<i64> =
        a.ed.selection
            .iter()
            .filter_map(|s| match s {
                Sel::Wall(i) => Some(*i),
                _ => None,
            })
            .collect();
    if v.is_empty() {
        a.ed.status = Some(a.sh.cat.t("host_shape.status.select_walls"));
    }
    v
}

/// `ok` — catalog key for the success message.
fn apply(a: &mut EditorApp, r: Rec, ok: &str) {
    match a.ed.apply_ext(r) {
        Ok(()) => a.ed.status = Some(a.sh.cat.t(ok)),
        Err(e) => a.ed.status = Some(crate::said(&e)),
    }
}

/// The top of each selected wall set to `value` (`auto`: the roof over it, else the level
/// above; `none`: its own height): the wall's `top`, the very step the AI writes, all walls in
/// one undo step.
fn top_all(a: &mut EditorApp, value: &str, ok: &str) {
    let walls = walls_sel(a);
    if walls.is_empty() {
        return;
    }
    // `auto` leaves a top that already holds to something as it is
    let free = |id: i64| value != "auto" || crate::elem::api::own_value(&a.ed.model, "wall", id, "top").and_then(|r| r.value).as_deref() == Some("none");
    let items: Vec<(&'static str, i64)> = walls.into_iter().filter(|&id| free(id)).map(|id| ("wall", id)).collect();
    let steps = crate::click_edit::set_steps(&a.ed.model, &items, "top", value);
    if steps.is_empty() {
        a.ed.status = Some(crate::tr("edst.no_changes", &[]));
        return;
    }
    a.ed.status = Some(match crate::click_edit::run(&mut a.ed, steps) {
        Ok(_) => a.sh.cat.t(ok),
        Err(e) => e.in_words(),
    });
}

fn attach_top(a: &mut EditorApp) {
    top_all(a, "auto", "host_shape.status.top_attached");
}

fn detach_top(a: &mut EditorApp) {
    top_all(a, "none", "host_shape.status.top_detached");
}

/// 30° gable profile above the selected straight wall (plane = wall axis), extruded
/// leftwards to the far parallel wall (else by the wall length); elevation = wall top.
fn roof_extrusion(a: &mut EditorApp) {
    let Some(&wid) = walls_sel(a).first() else {
        return;
    };
    let Some(w) = a.ed.walls.iter().find(|w| w.id == wid && w.bulge == 0.0) else {
        a.ed.status = Some(a.sh.cat.t("host_shape.status.straight_wall"));
        return;
    };
    let base: f64 =
        a.ed.model
            .sql()
            .query_row("SELECT base_offset FROM wall WHERE id=?1", [wid], |r| {
                r.get(0)
            })
            .unwrap_or(0.0);
    // elevation above the level: wall bottom + height
    let (pa, pb, h) = (w.a, w.b, base + w.height);
    let d = pb - pa;
    let len = d.len();
    if len < 0.1 {
        return;
    }
    let n = ddc_geom::v2(-d.y, d.x) * (1.0 / len);
    let depth =
        a.ed.walls
            .iter()
            .filter(|o| o.id != wid && (o.b - o.a).cross(d).abs() < 1e-3 * len * (o.b - o.a).len())
            .map(|o| (o.a - pa).dot(n))
            .fold(0.0f64, f64::max);
    let depth = if depth > 0.1 { depth } else { len };
    let rise = 0.5 * len * 30f64.to_radians().tan();
    let spec = RoofSpec {
        level: a.ed.level,
        slab_type: 0,
        offset: h,
        overhang: 0.0,
        fascia: 0.2,
        kind: RoofKind::Extrusion {
            a: (pa.x, pa.y),
            b: (pb.x, pb.y),
            profile: vec![(0.0, 0.0), (0.5 * len, rise), (len, 0.0)],
            depth,
        },
    };
    // named once, in the language of the moment: a redo must not rename the type
    let roof_name = crate::tr("names.roof_slab", &[]);
    let r = Rec::new("roof extrusion", move |m| {
        let (t, k) = super::ensure_slab_type(m, &roof_name)?;
        m.add_roof(&RoofSpec {
            slab_type: t,
            ..spec.clone()
        })?;
        Ok(k + 1)
    });
    let before = a.ed.undo_len();
    apply(a, r, "host_shape.status.roof_extruded");
    if a.ed.undo_len() > before {
        crate::roof_edge_tools::select_newest(&mut a.ed);
    }
}

#[cfg(test)]
mod dormer_tests {
    use super::*;

    #[test]
    fn a_dormer_without_a_roof_is_refused_with_a_reason() {
        let mut a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
        opening(&mut a, OpeningHost::Roof(0), true);
        assert!(a.ed.sketch.is_none(), "no sketch starts without a roof");
        assert!(a.ed.status.as_deref().is_some_and(|s| s.contains("roof")), "{:?}", a.ed.status);
        opening(&mut a, OpeningHost::Slab(0), false);
        assert!(a.ed.sketch.is_some(), "a plain opening still starts");
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::Sel;

    fn top(a: &crate::shell::EditorApp, id: i64) -> Option<String> {
        crate::elem::api::own_value(&a.ed.model, "wall", id, "top").and_then(|r| r.value)
    }

    #[test]
    fn attach_and_detach_write_the_top_the_assistant_writes_one_undo_step_each() {
        let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
        crate::layout_contract::select_room_walls(&mut a);
        let id = a.ed.walls[0].id;
        a.ed.model.add_level("Above", 40.0).unwrap();
        a.ed.reload().unwrap();
        a.ed.selection = vec![Sel::Wall(id)];
        let start = top(&a, id);
        assert_eq!(start.as_deref(), Some("none"));
        let n = a.ed.undo_len();
        assert!(a.run("ctx.wall.attach"));
        let held = top(&a, id).unwrap();
        assert_ne!(held, "none", "{:?}", a.ed.status);
        assert_eq!(a.ed.undo_len(), n + 1);
        // held already: nothing to write, no empty undo step
        assert!(a.run("ctx.wall.attach"));
        assert_eq!(a.ed.undo_len(), n + 1);
        assert!(a.run("ctx.wall.detach"));
        assert_eq!(top(&a, id).as_deref(), Some("none"));
        assert_eq!(a.ed.undo_len(), n + 2);
        a.ed.undo();
        assert_eq!(top(&a, id), Some(held));
        a.ed.undo();
        assert_eq!(top(&a, id), start);
    }
}
