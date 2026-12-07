// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `edit_annotation` leaves the same rows as the plan tools: Tag click, tag drag, tag text edit,
//! dimension line drag and Del, each one undo step.
use super::*;
use crate::modify_tools::dims::DimSel;
use crate::modify_tools::tags::{AnnMode, AnnOut, AnnTool, TagEdit};
use ddc_geom::v2;
use ddc_model::{DimKind, DimRef, DimSpec, OpeningSpec};
use serde_json::json;

fn rows(ed: &Editor) -> Vec<String> {
    let q = "SELECT id,level,kind,refs,dx,dy,side,offset FROM dim ORDER BY id";
    let mut st = ed.model.sql().prepare(q).unwrap();
    let mut out: Vec<String> = st
        .query_map([], |r| {
            let v = (0..8).map(|i| r.get::<_, rusqlite::types::Value>(i));
            Ok(format!("{:?}", v.collect::<Result<Vec<_>, _>>()?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let q = "SELECT kind,ref,key,value FROM prop WHERE key='mark' ORDER BY kind,ref";
    let mut st = ed.model.sql().prepare(q).unwrap();
    out.extend(
        st.query_map([], |r| Ok(format!("{:?}", (r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, rusqlite::types::Value>(3)?))))
            .unwrap()
            .map(Result::unwrap),
    );
    out
}

/// A walled room with a door on its first wall and a free linear dimension below it.
fn room() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::modify_tools::tests::walls(
        &mut ed,
        &[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))],
    );
    let w = ed.walls[0].id;
    let spec = OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = ed.model.add_opening(w, &spec).unwrap();
    let dim = DimSpec {
        level: ed.level,
        kind: DimKind::Linear,
        refs: vec![DimRef::Point((0.0, -1.0)), DimRef::Point((6.0, -1.0))],
        dir: (1.0, 0.0),
        side: -1.0,
        offset: 1.0,
        tier: -1,
        auto: false,
    };
    let dim = ed.model.add_dim(&dim).unwrap();
    ed.reload().unwrap();
    (ed, door, dim)
}

/// The call applied as one undo step.
fn ai(ed: &mut Editor, args: J) {
    let steps = ed.undo_len();
    let mut r = PureRun::of_editor(ed, "annot");
    let o = r.call("edit_annotation", &args);
    assert!(!o.is_error, "{args}: {}", o.text);
    r.apply(ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    assert_eq!(ed.undo_len(), steps + 1, "{args}: one undo step");
}

fn tag_of(ed: &Editor) -> ddc_model::Tag {
    ed.model.tags(ed.level).unwrap()[0].clone()
}

#[test]
fn tag_move_text_and_delete_match_the_tag_tool() {
    let (mut ui, door, _) = room();
    let (mut me, _, _) = room();
    let mut tool = AnnTool::new(AnnMode::Tag);
    assert!(matches!(tool.click(&mut ui, v2(1.45, 0.02), 0.1), AnnOut::Done(_)));
    ai(&mut me, json!({"title": "t", "op": "tag", "ref": format!("door:{door}")}));
    assert_eq!(rows(&me), rows(&ui), "tag");
    let mut r = PureRun::of_editor(&me, "again");
    let o = r.call("edit_annotation", &json!({"title": "t", "op": "tag", "ref": format!("door:{door}")}));
    assert!(o.is_error && o.text.contains("already"), "a second tag is refused as the tool does: {}", o.text);

    let t = tag_of(&ui);
    tool.drag = Some((t.id, t.spec.offset, v2(0.0, 0.0)));
    assert!(matches!(tool.drop_drag(&mut ui, v2(0.5, 0.75)), AnnOut::Nothing));
    let to = json!([t.spec.offset.0 + 0.5, t.spec.offset.1 + 0.75]);
    ai(&mut me, json!({"title": "t", "op": "move_tag", "ref": format!("dim:{}", t.id), "offset": to}));
    assert_eq!(rows(&me), rows(&ui), "move");

    let mut e = TagEdit::begin(&ui, t.id).unwrap();
    e.mark = "D1".into();
    assert!(matches!(e.commit(&mut ui), AnnOut::Done(_)));
    ai(&mut me, json!({"title": "t", "op": "tag_text", "ref": format!("door:{door}"), "mark": "D1"}));
    assert_eq!(rows(&me), rows(&ui), "text");

    ai(&mut me, json!({"title": "t", "op": "tag_leader", "ref": format!("dim:{}", t.id), "leader": true}));
    assert!(tag_of(&me).spec.leader);
    me.undo();
    assert_eq!(rows(&me), rows(&ui), "leader undone");

    assert!(matches!(tool.delete(&mut ui, t.id), AnnOut::Done(_)));
    ai(&mut me, json!({"title": "t", "op": "delete", "ref": format!("dim:{}", t.id)}));
    assert_eq!(rows(&me), rows(&ui), "delete");
    me.undo();
    assert_eq!(tag_of(&me).id, t.id, "undo brings the tag back");
}

#[test]
fn dimension_offset_and_delete_match_the_line_drag_and_del() {
    let (mut ui, _, dim) = room();
    let (mut me, _, _) = room();
    let mut s = DimSel::default();
    // side -1: the line sits at y = -1 - offset
    assert!(s.press(&mut ui, v2(3.0, -2.0), 0.1, false));
    s.moved(v2(3.0, -3.5));
    assert_eq!(s.release(&mut ui), Ok(true));
    ai(&mut me, json!({"title": "t", "op": "dim_offset", "ref": format!("dim:{dim}"), "offset": 2.5}));
    assert_eq!(rows(&me), rows(&ui), "offset");

    s.id = Some(dim);
    assert_eq!(s.delete(&mut ui), Ok(true));
    ai(&mut me, json!({"title": "t", "op": "delete", "ref": format!("dim:{dim}")}));
    assert_eq!(rows(&me), rows(&ui), "delete");

    let mut r = PureRun::of_editor(&me, "gone");
    let o = r.call("edit_annotation", &json!({"title": "t", "op": "delete", "ref": format!("dim:{dim}")}));
    assert!(o.is_error, "a deleted dimension is named as missing: {}", o.text);
}
