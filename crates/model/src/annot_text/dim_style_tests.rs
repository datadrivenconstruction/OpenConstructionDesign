// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::annot_text::{AnnoShape, AnnoView, TextNote};
use crate::views::tests::room_6x4;
use crate::{AnnoCtx, AnnoStroke, DimGeom, DimRef, PlanViewSpec, ViewPrim};

fn style(name: &str) -> DimStyle {
    DimStyle { name: name.into(), height_mm: 3.5, ends: DimEnds::Arrow, color: Some([200, 0, 10]), ..Default::default() }
}

fn worn(m: &Model, lv: i64) -> Vec<Option<i64>> {
    m.dims(lv).unwrap().iter().map(|d| d.style.as_ref().map(|s| s.id)).collect()
}

fn ids(m: &Model, lv: i64) -> Vec<i64> {
    m.dims(lv).unwrap().iter().map(|d| d.id).collect()
}

fn chain(m: &mut Model, lv: i64) -> i64 {
    let shape = AnnoShape::Dims { pts: vec![(0.0, 0.0), (1.234, 0.0), (6.0, 0.0)], at: (0.0, -1.0) };
    m.add_anno(AnnoView::Plan(lv), &shape, None, None).unwrap()
}

#[test]
fn one_style_goes_to_many_dimensions_and_its_change_reaches_all_in_one_step() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let all = m.auto_dimension(lv).unwrap();
    let ch = chain(&mut m, lv);
    let mut s = m.add_dim_style(&style("Walls"), &all[..3], &[ch]).unwrap();
    assert_eq!(worn(&m, lv).iter().filter(|w| **w == Some(s)).count(), 3);
    assert_eq!(m.dim_style_users(s).unwrap(), (4, 0, 0));
    assert_eq!(m.anno(ch).unwrap().dim.unwrap().name, "Walls");
    m.undo().unwrap();
    assert!(m.dim_styles().unwrap().is_empty() && worn(&m, lv).iter().all(Option::is_none));
    // the model keeps no redo stack: the step is made again
    s = m.add_dim_style(&style("Walls"), &all[..3], &[ch]).unwrap();

    assert_eq!(m.set_dim_style(Some(s), &all, &[ch]).unwrap(), all.len() - 3, "only what changes counts");
    let mut x = m.dim_styles().unwrap().remove(0);
    x.height_mm = 5.0;
    m.update_dim_style(&x).unwrap();
    let high = |m: &Model| m.dims(lv).unwrap().iter().filter(|d| d.style.as_ref().is_some_and(|s| s.height_mm == 5.0)).count();
    assert_eq!(high(&m), all.len());
    let v = m.plan_view(&PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] }).unwrap();
    assert!(v.prims.iter().any(|p| matches!(p, ViewPrim::Annot { style: Some(s), .. } if s.height_mm == 5.0)));
    m.undo().unwrap();
    assert_eq!(high(&m), 0);
    m.update_dim_style(&x).unwrap();

    m.delete_dim_style(s).unwrap();
    assert!(worn(&m, lv).iter().all(Option::is_none) && m.anno(ch).unwrap().dim.is_none());
    m.undo().unwrap();
    assert_eq!(high(&m), all.len());
    assert!(m.anno(ch).unwrap().dim.is_some());
}

#[test]
fn a_style_is_saved_and_a_file_without_styles_opens() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let all = m.auto_dimension(lv).unwrap();
    let ch = chain(&mut m, lv);
    let s = m.add_dim_style(&style("Walls"), &all, &[ch]).unwrap();
    let again = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert_eq!(again.dim_styles().unwrap(), m.dim_styles().unwrap());
    assert_eq!(worn(&again, lv), vec![Some(s); all.len()]);
    assert_eq!(again.anno(ch).unwrap().dim.unwrap().color, Some([200, 0, 10]));

    m.sql()
        .execute_batch("DROP TABLE anno_dim_style; ALTER TABLE anno DROP COLUMN dim_style; ALTER TABLE dim DROP COLUMN annot_style;")
        .unwrap();
    let mut old = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert_eq!(worn(&old, lv), vec![None; all.len()]);
    assert!(old.dim_styles().unwrap().is_empty());
    old.add_dim_style(&style("New"), &all, &[ch]).unwrap();
}

#[test]
fn a_dimension_made_again_or_split_keeps_its_style() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let all = m.auto_dimension(lv).unwrap();
    let s = m.add_dim_style(&style("Walls"), &all, &[]).unwrap();
    let again = m.auto_dimension(lv).unwrap();
    assert_eq!(worn(&m, lv), vec![Some(s); again.len()]);
    // one dimension without the style stays so, the rest keep it
    m.set_dim_style(None, &again[..1], &[]).unwrap();
    m.auto_dimension(lv).unwrap();
    assert_eq!(worn(&m, lv).iter().filter(|w| w.is_none()).count(), 1);

    let d = m.dims(lv).unwrap().into_iter().find(|d| d.style.is_some()).unwrap();
    let DimGeom::Linear(l) = &d.geom else { panic!("linear expected") };
    let mid = (l.a + l.b) * 0.5;
    let new = m.split_dim(d.id, DimRef::Point((mid.x, mid.y))).unwrap();
    assert_eq!(m.dim_styles_of(&[d.id, new], &[]).unwrap(), [Some(s)].into());
}

#[test]
fn a_length_is_written_in_the_unit_and_step_of_its_style() {
    let s = |units, round_mm| DimStyle { units, round_mm, ..Default::default() };
    let m = 4.2368;
    assert_eq!(s(DimUnits::Project, 1.0).length(m, false, "."), "4237");
    assert_eq!(s(DimUnits::Mm, 0.1).length(m, false, ","), "4236,8");
    assert_eq!(s(DimUnits::Mm, 5.0).length(m, false, "."), "4235");
    assert_eq!(s(DimUnits::Cm, 1.0).length(m, false, ","), "423,7");
    assert_eq!(s(DimUnits::Cm, 10.0).length(m, false, ","), "424");
    assert_eq!(s(DimUnits::M, 1.0).length(m, false, ","), "4,237");
    assert_eq!(s(DimUnits::M, 5.0).length(m, false, "."), "4.235");
    assert_eq!(s(DimUnits::M, 10.0).length(m, false, "."), "4.24");
    assert_eq!(s(DimUnits::M, 50.0).length(m, false, "."), "4.25");
    assert_eq!(s(DimUnits::Mm, 1.0).length(m, true, "."), "4237", "a unit of its own wins over the project");
    let feet = crate::annot_text::feet_inches(m);
    assert_eq!(s(DimUnits::Project, 1.0).length(m, true, "."), feet);
    assert_eq!(s(DimUnits::Feet, 1.0).length(m, false, "."), feet);
    assert_eq!(s(DimUnits::Mm, 1.0).length(-0.0001, false, "."), "0");
}

#[test]
fn an_angle_drops_its_trailing_zeros() {
    let s = DimStyle::default();
    assert_eq!(s.angle(90.0, "."), "90°");
    assert_eq!(s.angle(89.999, "."), "90°");
    assert_eq!(s.angle(87.35, "."), "87.35°");
    assert_eq!(s.angle(87.5, ","), "87,5°");
}

#[test]
fn a_chain_of_a_view_is_drawn_as_its_style_says() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let ch = chain(&mut m, lv);
    let strokes = |m: &Model| {
        let measure = |s: &str, h: f64| s.len() as f64 * h * 0.5;
        let c = AnnoCtx { scale: 100.0, sep: ",", north: "N", east: "E", measure: &measure, feet: false };
        m.anno(ch).unwrap().strokes(&c)
    };
    let count = |v: &[AnnoStroke]| {
        let of = |f: fn(&AnnoStroke) -> bool| v.iter().filter(|s| f(s)).count();
        (of(|s| matches!(s, AnnoStroke::Line { .. })), of(|s| matches!(s, AnnoStroke::Fill { .. })))
    };
    assert_eq!(count(&strokes(&m)), (7, 0), "three extension lines, three ticks and the line");
    let x = DimStyle { witness: false, units: DimUnits::M, ..style("Site") };
    m.add_dim_style(&x, &[], &[ch]).unwrap();
    let v = strokes(&m);
    assert_eq!(count(&v), (1, 4), "the line and an arrow at each end of both spans");
    let texts: Vec<(String, f64)> = v.iter().filter_map(|s| if let AnnoStroke::Text { s, h_mm, .. } = s { Some((s.clone(), *h_mm)) } else { None }).collect();
    assert_eq!(texts, [("1,234".to_string(), 3.5), ("4,766".to_string(), 3.5)]);
}

#[test]
fn a_copied_chain_wears_the_style_of_its_original() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let ch = chain(&mut m, lv);
    let s = m.add_dim_style(&style("Site"), &[], &[ch]).unwrap();
    let made = m.copy_annos(&[ch], &[crate::AnnoXf::Move((0.0, -2.0))]).unwrap();
    assert_eq!(m.dim_styles_of(&[], &made).unwrap(), [Some(s)].into());
}

#[test]
fn bad_styles_and_strange_ids_are_refused() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let all = m.auto_dimension(lv).unwrap();
    for bad in [
        DimStyle { name: " ".into(), ..style("x") },
        DimStyle { height_mm: 0.0, ..style("x") },
        DimStyle { round_mm: 0.0, ..style("x") },
        DimStyle { gap_mm: f64::NAN, ..style("x") },
    ] {
        assert!(m.add_dim_style(&bad, &all, &[]).is_err(), "{bad:?}");
    }
    assert!(m.set_dim_style(Some(99), &all, &[]).is_err());
    assert!(m.add_dim_style(&style("x"), &[987_654], &[]).is_err());
    assert!(m.dim_styles().unwrap().is_empty(), "a refused step leaves nothing");
    let a = m.add_dim_style(&style("x"), &[], &[]).unwrap();
    m.add_dim_style(&style("x"), &[], &[]).unwrap();
    let names: Vec<String> = m.dim_styles().unwrap().into_iter().map(|s| s.name).collect();
    assert!(names[0] == "x" && names[1] != "x", "{names:?}");
    assert!(m.update_dim_style(&DimStyle { id: a, ..style(&names[1]) }).is_err(), "the name is taken");
    assert_eq!(ids(&m, lv).len(), all.len());
}

#[test]
fn the_text_size_of_many_notes_changes_at_once() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let mut note = |x: f64| m.add_anno(AnnoView::Plan(lv), &AnnoShape::Text(TextNote::new((x, 1.0), "note")), None, None).unwrap();
    let notes = [note(1.0), note(2.0)];
    let ch = chain(&mut m, lv);
    assert_eq!(m.annos_with_text(&[notes[0], ch, notes[1]]).unwrap(), (notes.to_vec(), vec![ch]));
    let s = m.add_text_style_to(&TextStyle { name: "Big".into(), height_mm: 6.0, ..Default::default() }, &notes).unwrap();
    let h = |m: &Model| notes.map(|n| m.anno(n).unwrap().text.height_mm);
    assert_eq!(h(&m), [6.0, 6.0]);
    let mut x = m.text_styles().unwrap().into_iter().find(|t| t.id == s).unwrap();
    x.height_mm = 4.0;
    m.update_text_style(&x).unwrap();
    assert_eq!((h(&m), m.text_style_users(s).unwrap()), ([4.0, 4.0], 2));
    m.undo().unwrap();
    assert_eq!(h(&m), [6.0, 6.0]);
    m.set_text_style(None, &notes).unwrap();
    m.undo().unwrap();
    assert_eq!(m.text_styles_of(&notes).unwrap(), [Some(s)].into());
    assert!(m.set_text_style(Some(s), &[ch]).is_err(), "a chain takes a dimension style");
}

fn point_dim(m: &mut Model, lv: i64, y: f64) -> i64 {
    m.add_dim(&crate::DimSpec {
        level: lv,
        kind: crate::DimKind::Linear,
        refs: vec![DimRef::Point((0.0, y)), DimRef::Point((4.0, y))],
        dir: (1.0, 0.0),
        side: 1.0,
        offset: 1.0,
        tier: -1,
        auto: false,
    })
    .unwrap()
}

#[test]
fn a_new_dimension_takes_the_style_chosen_last() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let of = |m: &Model, d: &[i64], a: &[i64]| m.dim_styles_of(d, a).unwrap().into_iter().collect::<Vec<_>>();
    let first = point_dim(&mut m, lv, 8.0);
    assert_eq!((m.dim_style_now().unwrap(), of(&m, &[first], &[])), (None, vec![None]), "nothing chosen: as the standard draws");

    let a = m.add_dim_style(&style("A"), &[], &[]).unwrap();
    let b = m.add_dim_style(&style("B"), &[], &[]).unwrap();
    assert_eq!(m.dim_style_now().unwrap(), Some(b), "a style just made is the one chosen last");
    m.set_dim_style(Some(a), &[first], &[]).unwrap();
    assert_eq!(m.dim_style_now().unwrap(), Some(a));
    m.undo().unwrap();
    assert_eq!((m.dim_style_now().unwrap(), of(&m, &[first], &[])), (Some(b), vec![None]), "one step takes both back");

    // chosen alone, from the options of the tool
    m.set_dim_style(Some(a), &[], &[]).unwrap();
    let d = point_dim(&mut m, lv, 9.0);
    let c = chain(&mut m, lv);
    let note = m.add_anno(AnnoView::Plan(lv), &AnnoShape::Text(TextNote::new((1.0, 1.0), "note")), None, None).unwrap();
    assert_eq!(of(&m, &[d], &[c]), [Some(a)]);
    assert!(m.anno(note).unwrap().dim.is_none(), "a note is no dimension");
    let shape = m.anno(c).unwrap().shape;
    let many = m.add_annos_batch(AnnoView::Plan(lv), &[crate::AnnoBatchItem { shape, text: None, line: None }]).unwrap();
    assert_eq!(of(&m, &[], &many), [Some(a)]);
    let auto = m.auto_dimension(lv).unwrap();
    assert_eq!(of(&m, &auto, &[]), [Some(a)]);

    let again = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert_eq!(again.dim_style_now().unwrap(), Some(a), "kept in the file");
    m.set_dim_style(None, &[], &[]).unwrap();
    let plain = point_dim(&mut m, lv, 10.0);
    assert_eq!(of(&m, &[plain], &[]), [None]);
}

#[test]
fn automatic_dimensions_made_again_do_not_take_the_style_chosen_since() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let n = m.auto_dimension(lv).unwrap().len();
    m.add_dim_style(&style("A"), &[], &[]).unwrap();
    m.auto_dimension(lv).unwrap();
    assert_eq!(worn(&m, lv), vec![None; n]);
}

#[test]
fn a_view_names_the_style_of_its_own_chains_and_a_deleted_style_leaves_it() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let sec = crate::SectionSpec { kind: crate::ViewKind::Section, name: "A".into(), a: (3.0, -1.0), b: (3.0, 5.0), depth: 4.0, far_clip: false, steps: vec![] };
    let id = m.add_view_def(&sec).unwrap();
    let s = m.add_dim_style(&style("Outer"), &[], &[]).unwrap();
    let (plan, cut) = (ViewKey::Plan(lv), ViewKey::Section(id));
    let spec = PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] };
    let plain = m.plan_view(&spec).unwrap();
    assert!(plain.dims.is_none(), "the style chosen last is for placed dimensions");

    m.edit_view_gfx(plan, |g| g.dim_style = Some(s)).unwrap();
    m.edit_view_gfx(cut, |g| g.dim_style = Some(s)).unwrap();
    let t = m.add_view_template("T", &[crate::TemplateField::Categories], &crate::ViewGfx { dim_style: Some(s), ..Default::default() }).unwrap();
    let name = |v: crate::PlanView| v.dims.map(|d| d.name.clone());
    let all = |m: &Model| {
        [
            name(m.plan_view(&spec).unwrap()),
            name(m.draw_view_def(id, &[]).unwrap()),
            name(m.section_view(&sec, &[]).unwrap()),
            name(m.section_view_only(&sec, &[], &Default::default()).unwrap()),
        ]
    };
    assert_eq!(m.dim_style_users(s).unwrap(), (0, 2, 1), "the plan and the section, and the template apart");
    assert_eq!(all(&m), [(); 4].map(|_| Some("Outer".to_string())));
    assert_eq!(m.plan_view(&spec).unwrap().prims, plain.prims, "the sizes stay the same");
    let other = crate::SectionSpec { name: "B".into(), ..sec.clone() };
    assert!(m.section_view(&other, &[]).unwrap().dims.is_none(), "another view has its own setting");
    // a change of the style reaches a plan already drawn
    let mut x = m.dim_styles().unwrap().remove(0);
    x.height_mm = 5.0;
    m.update_dim_style(&x).unwrap();
    assert_eq!(m.plan_view(&spec).unwrap().dims.map(|d| d.height_mm), Some(5.0));

    m.delete_dim_style(s).unwrap();
    assert_eq!((all(&m), m.dim_style_now().unwrap()), ([None, None, None, None], None));
    let tmpl = |m: &Model| m.view_templates().unwrap().into_iter().find(|x| x.id == t).unwrap().spec.dim_style;
    assert_eq!(tmpl(&m), None);
    let next = m.add_dim_style(&style("Next"), &[], &[]).unwrap();
    assert!(m.chain_style(plan).unwrap().is_none(), "a new style {next} is not taken for the deleted one");
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(all(&m), [(); 4].map(|_| Some("Outer".to_string())));
    assert_eq!((m.dim_style_now().unwrap(), tmpl(&m)), (Some(s), Some(s)));
}

#[test]
fn the_chain_style_of_a_view_is_stored_with_it_and_an_unknown_one_refused() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let g = crate::ViewGfx::default();
    assert!(!g.to_json().contains("dim_style"), "a view without one is stored as before");
    let g = crate::ViewGfx { dim_style: Some(7), ..g };
    assert_eq!(crate::ViewGfx::from_json(&g.to_json()), g);
    assert!(m.set_view_gfx(ViewKey::Plan(lv), &g).is_err());
    assert_eq!(m.view_gfx(ViewKey::Plan(lv)).unwrap().effective.dim_style, None);
}
