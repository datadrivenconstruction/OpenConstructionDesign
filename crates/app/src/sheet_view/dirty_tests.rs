// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A sheet is laid out again only for edits that touch what it shows.

use super::*;

/// Two levels, a wall on each, and a sheet with one plan of the lower level.
fn two_levels() -> (Editor, i64, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let l1 = ed.level;
    let l2 = ed.model.add_level("L2", 30.0).unwrap();
    ed.model
        .sql()
        .execute_batch(&format!(
            "INSERT INTO wall_type(name) VALUES ('W');
             INSERT INTO wall_type_layer(wtype,pos,material,thickness) VALUES (1,0,'x',0.2);
             INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height) VALUES ({l1},1,0,0,5,0,0,3);
             INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height) VALUES ({l2},1,0,0,5,0,0,3);"
        ))
        .unwrap();
    let s = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let v = ViewportDef {
        sheet: s,
        view: ViewRef::Plan { level: l1, cut: DEFAULT_CUT },
        scale: 100.0,
        center: (100.0, 100.0),
        crop: None,
        title: "t".into(),
    };
    ed.model.add_viewport(&v).unwrap();
    (ed, s, l1, l2)
}

fn same(a: &Composed, b: &Composed) -> bool {
    a.warnings == b.warnings
        && a.placed.len() == b.placed.len()
        && a.placed.iter().zip(&b.placed).all(|(x, y)| x.kind == y.kind && x.rect == y.rect)
}

fn sql(ed: &Editor, q: &str) {
    ed.model.sql().execute_batch(q).unwrap();
}

#[test]
fn edit_on_another_level_keeps_the_layout() {
    let (ed, s, _, l2) = two_levels();
    let mut st = Sheets::default();
    let a = composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 1);
    sql(&ed, &format!("UPDATE wall SET bx=bx+1 WHERE level={l2}"));
    sql(&ed, &format!("INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height) VALUES ({l2},1,1,1,2,2,0,3)"));
    let b = composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 1, "an edit on level 2 laid the level-1 sheet out again");
    assert!(Rc::ptr_eq(&a, &b));
    let fresh = composed(&mut Sheets::default(), &ed, s).unwrap();
    assert!(same(&b, &fresh), "the kept layout differs from a new one");
}

#[test]
fn edit_on_the_shown_level_lays_out_again() {
    let (ed, s, l1, _) = two_levels();
    let mut st = Sheets::default();
    let a = composed(&mut st, &ed, s).unwrap();
    sql(&ed, &format!("UPDATE wall SET bx=bx+1 WHERE level={l1}"));
    let b = composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 2);
    assert!(!Rc::ptr_eq(&a, &b));
}

#[test]
fn a_row_moved_off_or_onto_the_shown_level_lays_out_again() {
    let (ed, s, l1, l2) = two_levels();
    let mut st = Sheets::default();
    composed(&mut st, &ed, s).unwrap();
    sql(&ed, &format!("UPDATE wall SET level={l2} WHERE level={l1}"));
    composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 2, "a wall left the shown level");
    sql(&ed, &format!("UPDATE wall SET level={l1} WHERE id=2"));
    composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 3, "a wall arrived on the shown level");
    sql(&ed, "DELETE FROM wall WHERE id=2");
    composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 4, "a wall of the shown level was deleted");
}

#[test]
fn edit_of_a_table_without_a_level_lays_out_again() {
    let (ed, s, _, _) = two_levels();
    let mut st = Sheets::default();
    composed(&mut st, &ed, s).unwrap();
    sql(&ed, "UPDATE level SET name='Ground'");
    composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 2);
    sql(&ed, "UPDATE sheet SET id=id");
    composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 3);
}

#[test]
fn a_sheet_with_a_schedule_follows_every_content_edit() {
    let (mut ed, s, _, l2) = two_levels();
    let p = ddc_model::SchedulePlace { sheet: s, schedule: "door".into(), pos: (10.0, 10.0) };
    ed.model.add_schedule_place(&p).unwrap();
    let mut st = Sheets::default();
    composed(&mut st, &ed, s).unwrap();
    sql(&ed, &format!("UPDATE wall SET bx=bx+1 WHERE level={l2}"));
    composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 2);
}

/// Writes the fields a drawing set gives its sheets.
fn mark(ed: &mut Editor, s: i64, fields: &[(&str, String)]) {
    let mut d = ed.model.sheet(s).unwrap();
    d.fields.extend(fields.iter().map(|(k, v)| (k.to_string(), v.clone())));
    ed.model.update_sheet(s, &d).unwrap();
}

/// The sheet after an edit: laid out again, and as a new layout has it.
fn follows(ed: &Editor, s: i64, edit: &str, why: &str) {
    let mut st = Sheets::default();
    let a = composed(&mut st, ed, s).unwrap();
    sql(ed, edit);
    let b = composed(&mut st, ed, s).unwrap();
    assert_eq!(st.layouts, 2, "{why}");
    assert!(!Rc::ptr_eq(&a, &b), "{why}");
    assert!(same(&b, &composed(&mut Sheets::default(), ed, s).unwrap()), "{why}");
}

/// A typical floor plan shows the room numbers all its floors share.
#[test]
fn a_typical_floor_sheet_follows_a_room_of_an_upper_storey() {
    let (mut ed, s, l1, l2) = two_levels();
    for (id, l, n) in [(1, l1, "101"), (2, l2, "201")] {
        sql(&ed, &format!(
            "INSERT INTO room(id,level,name,number,px,py,height) VALUES ({id},{l},'Office','{n}',2,2,3);
             INSERT INTO room_qty(room,area,perimeter,volume,rings) VALUES ({id},10,14,30,'');"
        ));
    }
    mark(&mut ed, s, &[(ddc_model::DSET_LEVELS, format!("{l1},{l2}"))]);
    follows(&ed, s, "UPDATE room SET number='B7' WHERE id=2", "a room number of level 2");
}

#[test]
fn sheets_of_a_drawing_set_follow_every_storey() {
    for (k, v) in [(ddc_model::DSET_FIELD, "plan:1"), (ddc_model::DSET_CONTENT, "roof")] {
        let (mut ed, s, _, l2) = two_levels();
        mark(&mut ed, s, &[(k, v.to_string())]);
        follows(&ed, s, &format!("UPDATE wall SET bx=bx+1 WHERE level={l2}"), v);
    }
}

/// A mesh is drawn in every storey it reaches into, whatever level it names.
#[test]
fn a_body_of_another_level_that_reaches_into_the_plan_counts() {
    let (mut ed, s, _, l2) = two_levels();
    let v = ddc_geom::v3;
    let t = ddc_geom::mesh::Mesh {
        positions: vec![v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0), v(0.0, 2.0, 0.0), v(0.0, 0.0, 2.0)],
        triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
        face_of: vec![0, 1, 2, 3],
    };
    ed.model.add_mesh(Some(l2), "proxy", "Body", &t).unwrap();
    follows(&ed, s, "UPDATE mesh SET positions=positions", "a mesh of level 2 standing on level 1");
}

/// A shown wall stands on a slab that names the upper level.
#[test]
fn a_slab_of_another_level_under_a_shown_wall_counts() {
    let (ed, s, _, l2) = two_levels();
    sql(&ed, &format!(
        "INSERT INTO slab_type(id,name) VALUES (900,'S');
         INSERT INTO slab_type_layer(stype,pos,material,thickness) VALUES (900,0,'x',0.2);
         INSERT INTO slab(id,level,stype,offset) VALUES (900,{l2},900,-30);
         INSERT INTO slab(id,level,stype,offset) VALUES (901,{l2},900,0);
         INSERT INTO wall_attach(wall,side,slab) VALUES (1,'base',900);"
    ));
    let mut st = Sheets::default();
    composed(&mut st, &ed, s).unwrap();
    sql(&ed, "UPDATE slab SET offset=0.1 WHERE id=901");
    composed(&mut st, &ed, s).unwrap();
    assert_eq!(st.layouts, 1, "a slab no shown wall stands on");
    follows(&ed, s, "UPDATE slab SET offset=-29.9 WHERE id=900", "the slab under the wall");
}
