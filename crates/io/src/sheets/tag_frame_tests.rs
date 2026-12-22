// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The frame of a turned tag on the sheet: the text lies inside it and the leader leaves from its border.
use ddc_geom::{turned_box, v2};
use ddc_model::TagCat;

use super::{tag_half, tag_line_at, text_w, turn_pt};

const DEG: f64 = std::f64::consts::PI / 180.0;

#[test]
fn the_text_lies_inside_the_turned_frame_at_0_30_and_90_degrees() {
    let th = 2.5;
    let c = [120.0, 80.0];
    for cat in [TagCat::Door, TagCat::Window, TagCat::Room] {
        for lines in [vec!["D12".to_string()], vec!["101".to_string(), "Office 24.5 m2".to_string()]] {
            let (hw, hh) = tag_half(cat, &lines, th);
            for deg in [0.0, 30.0, 90.0, -60.0] {
                let a = deg * DEG;
                for (i, l) in lines.iter().enumerate() {
                    let w = text_w(l, th);
                    let start = tag_line_at(c, th, w, i, lines.len(), a);
                    // the four corners of the line's box: along the turned baseline, up by the letter height
                    let (s, co) = a.sin_cos();
                    let along = [co * w, s * w];
                    let up = [-s * th * 0.7, co * th * 0.7];
                    for k in [[0.0, 0.0], along, up, [along[0] + up[0], along[1] + up[1]]] {
                        let p = turned_box::local(v2(c[0], c[1]), a, v2(start[0] + k[0], start[1] + k[1]));
                        assert!(
                            p.x.abs() <= hw + 1e-9 && p.y.abs() <= hh + 1e-9,
                            "{cat:?} {deg} deg line {i}: corner at {p:?} is outside {hw} x {hh}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn the_text_keeps_its_place_in_the_frame_when_it_turns() {
    let th = 2.5;
    let c = [10.0, 10.0];
    let lines = vec!["A1".to_string(), "B22".to_string()];
    for deg in [30.0, 90.0] {
        let a = deg * DEG;
        for i in 0..2 {
            let w = text_w(&lines[i], th);
            let at0 = tag_line_at(c, th, w, i, 2, 0.0);
            let back = turn_pt(c, -a, tag_line_at(c, th, w, i, 2, a));
            assert!((back[0] - at0[0]).abs() < 1e-9 && (back[1] - at0[1]).abs() < 1e-9, "{deg}");
        }
    }
}

#[test]
fn the_leader_starts_on_the_border_of_the_turned_frame() {
    let th = 2.5;
    let c = v2(50.0, 40.0);
    let (hw, hh) = tag_half(TagCat::Door, &["D1".to_string()], th);
    for deg in [0.0, 30.0, 90.0] {
        let a = deg * DEG;
        for aim in [v2(90.0, 70.0), v2(10.0, 45.0), v2(55.0, 0.0)] {
            let p = turned_box::border_toward(c, hw, hh, a, aim);
            let l = turned_box::local(c, a, p);
            assert!(((l.x.abs() / hw).max(l.y.abs() / hh) - 1.0).abs() < 1e-9, "{deg} deg, aim {aim:?}: {l:?}");
        }
    }
}
