// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Curved grid line by three clicks: start, a point on the arc, end.

use super::{commit, tup, Active, Rec};
use crate::editor::Editor;
use ddc_geom::arc::ArcAxis;
use ddc_geom::{Tol, V2};
use ddc_model::GridSpec;
use ddc_ui::i18n::Lang;
use egui::{self, Pos2, Stroke, Vec2};

fn rec(a: &Active, p: V2, m: V2, q: V2) -> Result<Rec, String> {
    let arc = ArcAxis::through(p, m, q, Tol::default()).map_err(|_| a.t("dwg_add.st.arc_bad"))?;
    let (p, q, bulge) = (tup(p), tup(q), arc.bulge);
    let horizontal = super::grid::is_horizontal(p, q);
    let cyr = a.cat.lang == Lang::Ru;
    Ok(Rec::new("grid", move |m| {
        let have: Vec<String> = m.grids()?.into_iter().map(|g| g.name).collect();
        let mut s = GridSpec::line(&super::grid::next_name(&have, horizontal, cyr), p, q);
        s.bulge = bulge;
        m.add_grid(&s)?;
        Ok(1)
    }))
}

pub(super) fn click(ed: &mut Editor, a: &mut Active, q: V2) {
    if a.pts.last().is_some_and(|&l| (q - l).len() < crate::wall_tool::MIN_LEN) {
        ed.status = Some(a.t("tool.err.short"));
        return;
    }
    let [p, m] = a.pts[..] else {
        a.pts.push(q);
        return;
    };
    let r = rec(a, p, m, q);
    // a refused arc keeps its two points for another end
    if commit(ed, a, r) {
        a.pts.clear();
    }
}

pub(super) fn preview(p: &egui::Painter, a: &Active, cur: V2, st: Stroke, to_s: &dyn Fn(V2) -> Pos2) {
    let mut line = a.pts.clone();
    line.push(cur);
    if let [s, m] = a.pts[..] {
        if let Ok(arc) = ArcAxis::through(s, m, cur, Tol::default()) {
            let n = 32;
            line = (0..=n).map(|i| arc.point_at(arc.length() * f64::from(i) / f64::from(n))).collect();
        }
    }
    p.add(egui::Shape::line(line.into_iter().map(to_s).collect(), st));
    let text = a.cat.tf("dwg_add.arc_points", &[("n", &a.pts.len().to_string())]);
    let font = egui::FontId::proportional(ddc_ui::theme::type_size::BODY);
    p.text(to_s(cur) + Vec2::new(12.0, 12.0), egui::Align2::LEFT_TOP, text, font, st.color);
}

#[cfg(test)]
mod tests {
    use super::super::{arm, Kind};
    use super::*;
    use crate::wall_tool::Event;
    use ddc_geom::v2;

    #[test]
    fn three_clicks_make_one_curved_grid_line() {
        let mut e = Editor::new_in_memory().unwrap();
        arm(&mut e, Kind::Grid, crate::ui_lang());
        e.model_tool_mut().unwrap().opts.arc = true;
        let steps = e.undo_len();
        e.handle(Event::Click(v2(0.0, 0.0)));
        e.handle(Event::Click(v2(5.0, 2.0)));
        assert!(e.model.grids().unwrap().is_empty(), "two points are not a line yet");
        e.handle(Event::Click(v2(10.0, 0.0)));
        let got = e.model.grids().unwrap();
        assert_eq!(got.len(), 1);
        let s = &got[0].spec;
        assert_eq!((s.a, s.b), ((0.0, 0.0), (10.0, 0.0)));
        // a sagitta of 2 over a chord of 10, passing left of it: clockwise
        assert!((s.bulge + 0.4).abs() < 1e-9, "{}", s.bulge);
        assert_eq!(e.undo_len(), steps + 1);
        e.undo();
        assert!(e.model.grids().unwrap().is_empty());
    }
}
