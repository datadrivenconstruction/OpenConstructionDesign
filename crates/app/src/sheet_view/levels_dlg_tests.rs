// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Sheets for levels" for a house of three storeys and a basement.
use super::*;

/// Basement -2.8, storeys at 0, 3.0 and 6.0.
fn house() -> (Editor, [i64; 4]) {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = ed.levels()[0].0;
    ed.try_edit_level(ground, "Level 1", 0.0).unwrap();
    let up = ed.try_add_level("Level 2", 3.0).unwrap();
    let top = ed.try_add_level("Level 3", 6.0).unwrap();
    let cellar = ed.try_add_level("Basement 1", -2.8).unwrap();
    (ed, [cellar, ground, up, top])
}

fn on_sheets(ed: &Editor) -> Vec<(String, i64, f64)> {
    let mut out = vec![];
    for (id, s) in ed.model.sheets().unwrap() {
        for (_, v) in ed.model.viewports(id).unwrap() {
            out.push((s.number.clone(), plan_of(&v).unwrap(), v.scale));
        }
    }
    out
}

/// Plans of 10 x 10 m (empty levels) on A3: 420 x 0.62 = 260 mm by 297 x 0.58 = 172 mm leave room
/// for the 133 mm of 1:75, not for the 200 mm of 1:50.
#[test]
fn chosen_levels_first_and_the_rest_later_make_one_set() {
    let (mut ed, [cellar, ground, up, top]) = house();
    let mut d = LevelsDlg::new(&ed, false, None);
    assert_eq!(d.rows.iter().map(|r| r.id).collect::<Vec<_>>(), [cellar, ground, up, top], "from the lowest up");
    let fit = d.scale_now();
    assert_eq!(fit, d.rows.iter().map(|r| r.fit).fold(0.0, f64::max));
    assert_eq!(fit, 75.0);
    d.rows[0].pick = false;
    d.rows[3].pick = false;
    let made = d.make(&mut ed, false).unwrap();
    assert_eq!(made.len(), 2);
    let now = on_sheets(&ed);
    assert_eq!(now.iter().map(|x| x.1).collect::<Vec<_>>(), [ground, up]);
    assert!(now.iter().all(|x| x.2 == fit), "{now:?}");
    // the same window pressed again, as after a double click: nothing more
    assert!(d.make(&mut ed, false).unwrap().is_empty());
    assert_eq!(on_sheets(&ed), now);
    // the next run offers the two levels left; an own scale is taken
    let mut d = LevelsDlg::new(&ed, false, None);
    assert_eq!(d.picked().map(|r| r.id).collect::<Vec<_>>(), [cellar, top]);
    assert!(d.rows[1].on.is_some() && d.rows[2].on.is_some());
    d.scale = 200.0;
    assert_eq!(d.make(&mut ed, false).unwrap().len(), 2);
    let all = on_sheets(&ed);
    let mut levels: Vec<i64> = all.iter().map(|x| x.1).collect();
    levels.sort_unstable();
    let mut want = [cellar, ground, up, top];
    want.sort_unstable();
    assert_eq!(levels, want, "each level once");
    assert_eq!(all.iter().filter(|x| x.2 == 200.0).count(), 2);
    let sets = ed.model.sheet_sets().unwrap();
    assert_eq!((sets.len(), sets[0].2.len()), (1, 4), "one set with all four");
    // one undo per run
    ed.undo();
    assert_eq!(on_sheets(&ed), now);
    ed.undo();
    assert!(on_sheets(&ed).is_empty() && ed.model.sheet_sets().unwrap().is_empty());
}

/// The set made while the program spoke another language is found again.
#[test]
fn another_language_starts_no_second_set() {
    let (mut ed, _) = house();
    let german = msg_in(Lang::De, "sheets.levels_set", &[]);
    assert_ne!(german, msg_in(Lang::En, "sheets.levels_set", &[]));
    ed.model.add_sheet_set(&german, &[]).unwrap();
    ed.reload().unwrap();
    assert_eq!(add_level_sheets(&mut ed, false, None).unwrap().len(), 4);
    let sets = ed.model.sheet_sets().unwrap();
    assert_eq!(sets.len(), 1);
    assert_eq!((sets[0].1.as_str(), sets[0].2.len()), (german.as_str(), 4));
}

/// A house of 6 x 4 m on 300 x 300 m of paving: the sheet made with a new level shows the house,
/// as the sheet of the ground floor from the dialog does.
#[test]
fn a_sheet_made_with_its_level_is_cropped_to_the_building() {
    use ddc_geom::v2;
    use ddc_model::{SolidForm, SolidFrame, SolidSection, SolidSpec};
    let mut ed = Editor::new_in_memory().unwrap();
    crate::schedule::test_room(&mut ed);
    let ground = ed.level;
    let ring = vec![v2(-150.0, -150.0), v2(150.0, -150.0), v2(150.0, 150.0), v2(-150.0, 150.0)];
    let paving = SolidSpec {
        level: ground,
        name: "site".into(),
        void: false,
        material: "Paving".into(),
        ifc: None,
        frame: SolidFrame::default(),
        form: SolidForm::Extrusion { profile: SolidSection::polygon(ring), start: -0.3, end: 0.0 },
    };
    ed.model.add_solid(&paving).unwrap();
    ed.reload().unwrap();
    let crop = |ed: &Editor, level: i64| {
        let ids = ed.model.sheets().unwrap().into_iter().map(|s| s.0);
        let mut all = ids.flat_map(|s| ed.model.viewports(s).unwrap()).filter(|v| plan_of(&v.1) == Some(level));
        all.next().expect("the plan is on a sheet").1.crop.expect("cropped")
    };
    let up = ed.try_add_level_with_sheet("Level 2", 3.0, false).unwrap();
    let c = crop(&ed, up);
    assert!(c[0] < 0.0 && c[1] < 0.0 && c[2] > 6.0 && c[3] > 4.0, "the whole house: {c:?}");
    assert!(c[2] - c[0] < 30.0 && c[3] - c[1] < 30.0, "not the paving: {c:?}");
    assert_eq!(LevelsDlg::new(&ed, false, None).make(&mut ed, false).unwrap().len(), 1);
    let g = crop(&ed, ground);
    assert!(c.iter().zip(&g).all(|(a, b)| (a - b).abs() < 1e-6), "{c:?} and {g:?}");
}

#[test]
fn the_scales_of_a_project_in_feet_are_read_in_feet() {
    let list = |u| scale_choices(0.0, true, u).iter().map(|s| choice_label(*s, 48.0, false, u)).collect::<Vec<_>>();
    let feet = list(Units::Imperial);
    assert!(feet[0].ends_with("(1/4\" = 1'-0\")"), "{feet:?}");
    assert!(feet.iter().any(|l| l == "1/8\" = 1'-0\"") && feet.iter().all(|l| l != "1:50"), "{feet:?}");
    let metric = list(Units::Metric);
    assert!(metric[0].ends_with("(1:48)") && metric.iter().any(|l| l == "1:50"), "{metric:?}");
}
