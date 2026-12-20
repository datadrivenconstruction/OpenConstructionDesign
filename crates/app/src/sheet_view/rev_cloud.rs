// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The revision cloud on a sheet: points clicked over a placed view become a cloud in that view
//! (`Model::add_revision_cloud`, the same call as the plan tool and the assistant's tool), so it
//! prints on every sheet that shows the view.

use super::*;
use ddc_model::AnnoView;

/// Starts a cloud on the open sheet; false when no sheet is open.
pub fn arm(ed: &mut Editor, ru: bool) -> bool {
    let on = with(|s| {
        if s.active.is_none() {
            return false;
        }
        s.cloud = Some(vec![]);
        s.redline = None;
        s.sel.clear();
        s.active_vp = None;
        true
    });
    if on {
        ed.status = Some(msg(ru, "sheets.cloud.hint", &[]));
    }
    on
}

/// The view under the first sheet point and every point in that view's coordinates, m.
pub(super) fn to_view(
    placed: &[io::Placed],
    vps: &[(i64, ViewportDef)],
    pts: &[[f64; 2]],
) -> Option<(AnnoView, Vec<(f64, f64)>)> {
    let p0 = *pts.first()?;
    let inside = |r: [f64; 4]| p0[0] >= r[0] && p0[0] <= r[0] + r[2] && p0[1] >= r[1] && p0[1] <= r[1] + r[3];
    let (pl, v) = placed.iter().rev().find_map(|q| match q.kind {
        PlacedKind::Viewport(v) if inside(q.rect) => Some((q, v)),
        _ => None,
    })?;
    let def = &vps.iter().find(|x| x.0 == v)?.1;
    let view = match def.view {
        ViewRef::Plan { level, .. } => AnnoView::Plan(level),
        ViewRef::View(id) => AnnoView::Section(id),
        // a 3D view takes no annotations
        ViewRef::View3d(_) => return None,
    };
    let ring = pts
        .iter()
        .map(|s| {
            (
                pl.model_c[0] + (s[0] - def.center.0) * pl.scale / 1000.0,
                pl.model_c[1] + (s[1] - def.center.1) * pl.scale / 1000.0,
            )
        })
        .collect();
    Some((view, ring))
}

/// Places the drawn cloud; the message says why when it cannot be placed.
pub(super) fn finish(
    ed: &mut Editor,
    ru: bool,
    placed: &[io::Placed],
    vps: &[(i64, ViewportDef)],
    pts: &[[f64; 2]],
) -> Result<(), String> {
    if pts.len() < 3 {
        return Err(msg(ru, "sheets.cloud.few", &[]));
    }
    let (view, ring) = to_view(placed, vps, pts).ok_or_else(|| msg(ru, "sheets.cloud.no_view", &[]))?;
    let rev = crate::annot_text::cloud_revision(ed);
    op_in(ed, ru, move |m| m.add_revision_cloud(view, &ring, &rev, None).map(|_| ()))
}

/// Clicks add points, Enter or a double click places the cloud, Escape drops it.
#[allow(clippy::too_many_arguments)]
pub(super) fn canvas(
    ui: &egui::Ui,
    ed: &mut Editor,
    st: &mut Sheets,
    resp: &egui::Response,
    placed: &[io::Placed],
    vps: &[(i64, ViewportDef)],
    to_m: &dyn Fn(Pos2) -> [f64; 2],
    to_s: &dyn Fn([f64; 2]) -> Pos2,
    painter: &egui::Painter,
    color: Color32,
    ru: bool,
) {
    let Some(pts) = st.cloud.as_mut() else { return };
    let keys = !ui.ctx().wants_keyboard_input();
    if keys && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.cloud = None;
        ed.status = None;
        return;
    }
    let mut done = keys && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if resp.double_clicked() {
        done = true;
    } else if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            pts.push(to_m(p));
        }
    }
    let mut line: Vec<Pos2> = pts.iter().map(|p| to_s(*p)).collect();
    if let Some(h) = resp.hover_pos() {
        line.push(h);
    }
    if line.len() >= 2 {
        line.push(line[0]);
        painter.add(egui::Shape::line(line, Stroke::new(1.5, color)));
    }
    if done {
        let pts = st.cloud.take().unwrap_or_default();
        match finish(ed, ru, placed, vps, &pts) {
            Ok(()) => ed.status = None,
            Err(e) => {
                ed.say(Severity::Error, e);
                st.cloud = Some(pts);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_point_maps_into_the_view_under_it() {
        let def = ViewportDef {
            sheet: 1,
            view: ViewRef::Plan { level: 7, cut: ddc_model::DEFAULT_CUT },
            scale: 100.0,
            center: (150.0, 100.0),
            crop: None,
            title: String::new(),
        };
        let placed = [io::Placed {
            kind: PlacedKind::Viewport(3),
            rect: [100.0, 50.0, 100.0, 100.0],
            model_c: [4.0, 2.5],
            scale: 100.0,
        }];
        let vps = [(3, def)];
        let (view, ring) = to_view(&placed, &vps, &[[150.0, 100.0], [160.0, 100.0], [160.0, 110.0]]).unwrap();
        assert_eq!(view, AnnoView::Plan(7));
        assert_eq!(ring, [(4.0, 2.5), (5.0, 2.5), (5.0, 3.5)], "10 mm at 1:100 is 1 m");
        assert!(to_view(&placed, &vps, &[[10.0, 10.0], [20.0, 10.0], [20.0, 20.0]]).is_none(), "outside every view");
    }
}
