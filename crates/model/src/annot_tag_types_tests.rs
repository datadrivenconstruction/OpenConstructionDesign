// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::phases::ViewKey;
use crate::views::tests::room_6x4;
use crate::{PVal, ParamSet, ParamSpec, ParamType, SectionSpec, Target, TextStyle, ViewKind, ViewPrim};

fn ids(m: &Model, sql: &str) -> Vec<i64> {
    let mut st = m.sql().prepare(sql).unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
}

fn openings(m: &Model) -> (i64, i64) {
    (ids(m, "SELECT id FROM opening WHERE kind='door'")[0], ids(m, "SELECT id FROM opening WHERE kind='window'")[0])
}

fn part(src: TagSrc, prefix: &str, suffix: &str) -> TagPart {
    TagPart { prefix: prefix.into(), suffix: suffix.into(), ..TagPart::new(src) }
}

/// Mark, then width x height, then the fire rating of a parameter.
fn door_type(p: i64) -> TagType {
    TagType {
        rows: vec![
            vec![part(TagSrc::Mark, "No. ", "")],
            vec![TagPart { symbol: false, ..part(TagSrc::Width, "", " x") }, TagPart::new(TagSrc::Height)],
            vec![part(TagSrc::Param(p, "Fire".into()), "[", "]")],
        ],
        ..TagType::starter(TagCat::Door, "Door full")
    }
}

fn fire(m: &mut Model) -> i64 {
    m.add_param(&ParamSpec {
        name: "Fire".into(),
        ptype: ParamType::Text,
        per_type: false,
        unit: String::new(),
        group: String::new(),
        guid: None,
        categories: vec!["door".into()],
    })
    .unwrap()
}

fn lines(m: &Model, lv: i64, id: i64) -> Option<Vec<String>> {
    m.tags(lv).unwrap().into_iter().find(|t| t.id == id).unwrap().text.typed_lines(&TagFmt::default())
}

fn steps(m: &Model) -> i64 {
    ids(m, "SELECT count(*) FROM op")[0]
}

#[test]
fn a_room_tag_shows_its_finish_on_the_plan_as_in_print() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let room = crate::RoomSpec { level: lv, name: "Hall".into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 };
    let r = m.add_room(&room).unwrap();
    m.ensure_finish_params().unwrap();
    let p = m.param_by_name("FinishFloor").unwrap().unwrap().id;
    let set = |v: &str| [ParamSet { param: p, kind: "room".into(), id: r, value: Some(PVal::Text(v.into())) }];
    m.set_param_values(&set("Oak")).unwrap();
    let t = m.tag_element(lv, TagHost::Room(r), false).unwrap();
    let ty = TagType { rows: vec![vec![TagPart::new(TagSrc::Finish)]], ..TagType::starter(TagCat::Room, "Finish") };
    m.add_tag_type(&ty, &[t]).unwrap();
    assert_eq!(lines(&m, lv, t).unwrap(), ["Oak"]);
    m.set_param_values(&set("Stone")).unwrap();
    assert_eq!(lines(&m, lv, t).unwrap(), ["Stone"], "the tag follows the edit");
}

#[test]
fn a_type_gives_lines_and_its_edit_shows_in_every_tag() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (door, window) = openings(&m);
    let t = m.tag_element(lv, TagHost::Opening(door), false).unwrap();
    let w = m.tag_element(lv, TagHost::Opening(window), false).unwrap();
    assert_eq!(lines(&m, lv, t), None, "a tag without a type keeps the built-in text");
    m.set_mark(TagHost::Opening(door), "D1").unwrap();
    let p = fire(&mut m);
    let before = steps(&m);
    let ty = m.add_tag_type(&door_type(p), &[t, w]).unwrap();
    assert_eq!(steps(&m), before + 1, "the type and its first tags are one step");
    // no value yet: the line of the parameter is left out with its brackets
    assert_eq!(lines(&m, lv, t).unwrap(), ["No. D1", "900 x 2100 mm"]);
    assert_eq!(lines(&m, lv, w), None, "a door type does not go on a window tag");
    m.set_param_values(&[ParamSet { param: p, kind: "opening".into(), id: door, value: Some(PVal::Text("EI30".into())) }]).unwrap();
    assert_eq!(lines(&m, lv, t).unwrap()[2], "[EI30]");
    assert_eq!(m.tag_type_usage(ty).unwrap(), 1);

    let mut e = m.tag_types().unwrap().remove(0);
    assert_eq!(e.rows, door_type(p).rows, "stored and read alike");
    e.rows.truncate(1);
    e.rows[0][0].prefix = "Door ".into();
    let before = steps(&m);
    m.edit_tag_type(&e).unwrap();
    m.edit_tag_type(&e).unwrap();
    assert_eq!(steps(&m), before + 1, "the same edit again is no step");
    assert_eq!(lines(&m, lv, t).unwrap(), ["Door D1"]);
    m.undo().unwrap();
    assert_eq!(lines(&m, lv, t).unwrap().len(), 3);
    // the model keeps no redo stack: the step is made again
    m.edit_tag_type(&e).unwrap();
    assert_eq!(lines(&m, lv, t).unwrap(), ["Door D1"]);

    m.delete_tag_type(ty).unwrap();
    assert_eq!(lines(&m, lv, t), None);
    m.undo().unwrap();
    assert_eq!(lines(&m, lv, t).unwrap(), ["Door D1"]);
    m.set_tag_type(&[t], None).unwrap();
    assert_eq!(lines(&m, lv, t), None);
    m.assert_integrity();
}

#[test]
fn the_default_type_is_taken_by_new_tags_and_is_the_only_one() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (door, _) = openings(&m);
    let first = TagType { default: true, ..TagType::starter(TagCat::Door, "A") };
    m.add_tag_type(&first, &[]).unwrap();
    let b = m.add_tag_type(&TagType { name: "B".into(), ..first.clone() }, &[]).unwrap();
    let dflt: Vec<i64> = m.tag_types().unwrap().into_iter().filter(|t| t.default).map(|t| t.id).collect();
    assert_eq!(dflt, [b]);
    assert!(m.add_tag_type(&first, &[]).is_err(), "a name is used once");
    let t = m.tag_element(lv, TagHost::Opening(door), false).unwrap();
    assert_eq!(m.tag_type_usage(b).unwrap(), 1);
    assert_eq!(lines(&m, lv, t).unwrap(), ["?"], "nothing to show is a question mark");
    assert!(m.add_tag_type(&TagType { rows: vec![vec![]], ..TagType::starter(TagCat::Door, "C") }, &[]).is_err());
}

#[test]
fn units_decimals_and_text_height() {
    let f = TagFmt { decimal: ",".into(), ..TagFmt::default() };
    let imperial = TagFmt::of_area_unit("ft\u{b2}", ".");
    let one = |val: TagVal, unit: TagUnit, decimals: Option<u8>, f: &TagFmt| {
        let part = TagPart { unit, decimals, ..TagPart::new(TagSrc::Width) };
        TagText { area: Some(12.0), rows: Some(vec![vec![TagCell { val, part }]]), ..Default::default() }.typed_lines(f).unwrap().remove(0)
    };
    assert_eq!(one(TagVal::Metres(1.2345), TagUnit::Project, None, &f), "1235 mm");
    assert_eq!(one(TagVal::Metres(1.2345), TagUnit::Cm, None, &f), "123,5 cm");
    assert_eq!(one(TagVal::Metres(1.2345), TagUnit::M, Some(3), &f), "1,235 m");
    assert_eq!(one(TagVal::Area, TagUnit::Project, None, &f), "12,00 m\u{b2}");
    assert_eq!(one(TagVal::Area, TagUnit::Mm, Some(0), &f), "12 m\u{b2}");
    assert_eq!(one(TagVal::Area, TagUnit::Project, None, &imperial), "129.17 ft\u{b2}");
    assert_eq!(one(TagVal::Metres(0.3048), TagUnit::Project, None, &imperial), crate::feet_inches(0.3048));
    assert_eq!(one(TagVal::Number(-0.0001), TagUnit::Project, Some(2), &f), "0,00");

    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (door, _) = openings(&m);
    let t = m.tag_element(lv, TagHost::Opening(door), false).unwrap();
    let s = m.add_text_style(&TextStyle { id: 0, name: "Tag 5".into(), height_mm: 5.0, bold: false, underline: false, frame: false }).unwrap();
    let ty = TagType { text_style: Some(s), ..TagType::starter(TagCat::Door, "Big") };
    m.add_tag_type(&ty, &[t]).unwrap();
    let text = m.tags(lv).unwrap().remove(0).text;
    assert_eq!(text.height_mm, Some(5.0));
    let small = TagText { height_mm: None, ..text.clone() };
    assert!((tag_size(TagCat::Door, &text).1 - 2.0 * tag_size(TagCat::Door, &small).1).abs() < 1e-9);
}

fn elevation(m: &mut Model) -> i64 {
    m.add_view_def(&SectionSpec {
        kind: ViewKind::Elevation,
        name: "South".into(),
        a: (-1.0, -1.0),
        b: (7.0, -1.0),
        depth: 10.0,
        far_clip: false,
        steps: vec![],
    })
    .unwrap()
}

fn drawn(m: &Model, view: i64) -> Vec<Tag> {
    let v = m.draw_view_def(view, &[]).unwrap();
    v.prims.into_iter().filter_map(|p| if let ViewPrim::Tag { tag } = p { Some(tag) } else { None }).collect()
}

#[test]
fn section_tags_follow_their_element_and_stay_out_of_the_plan() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (door, _) = openings(&m);
    let sec = elevation(&mut m);
    let before = steps(&m);
    let made = m.tag_all_in(ViewKey::Section(sec), &[TagCat::Door], false).unwrap();
    assert_eq!((made.len(), steps(&m)), (1, before + 1));
    assert!(m.tag_all_in(ViewKey::Section(sec), &[TagCat::Door], false).unwrap().is_empty());
    let a = drawn(&m, sec).remove(0);
    assert_eq!(a.spec.host, TagHost::Opening(door));
    assert!(m.tags(lv).unwrap().is_empty());
    assert_eq!(m.untagged(lv, &[TagCat::Door]).unwrap().len(), 1, "a section tag does not count on the plan");

    // moved, bent and following
    m.drag_tags(&[(a.id, (1.0, 1.5))]).unwrap();
    m.set_tag_elbow(a.id, Some((0.5, 1.5))).unwrap();
    m.move_elements(&[Target::Opening(door)], (1.0, 0.0)).unwrap();
    let b = drawn(&m, sec).remove(0);
    assert!((b.anchor.0 - a.anchor.0 - 1.0).abs() < 1e-6, "{:?} {:?}", a.anchor, b.anchor);
    assert!((b.head.0 - b.anchor.0 - 1.0).abs() < 1e-9 && b.spec.leader);
    let e = b.elbow.unwrap();
    assert!((e.0 - b.anchor.0 - 0.5).abs() < 1e-9 && (e.1 - b.anchor.1 - 1.5).abs() < 1e-9);

    // saved and opened
    let again = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert_eq!(drawn(&again, sec), vec![b.clone()]);
    // back to its own place, in the section
    m.reset_tags(&[b.id]).unwrap();
    assert!(!drawn(&m, sec)[0].hand && drawn(&m, sec)[0].elbow.is_none());

    // it goes with its element and with its view, and comes back with each
    m.delete_opening(door).unwrap();
    assert!(drawn(&m, sec).is_empty());
    m.undo().unwrap();
    assert_eq!(drawn(&m, sec).len(), 1);
    m.delete_view_def(sec).unwrap();
    assert_eq!(ids(&m, "SELECT count(*) FROM dim WHERE kind='tag'"), [0]);
    m.undo().unwrap();
    assert_eq!(drawn(&m, sec).len(), 1);
    m.assert_integrity();
}

/// In a section too: on the door or right beside it no leader, further off with one.
#[test]
fn a_section_tag_far_from_its_element_gets_a_leader() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let door = TagHost::Opening(openings(&m).0);
    let sec = elevation(&mut m);
    for _ in 0..8 {
        m.tag_in_section(sec, &[door], false).unwrap();
    }
    let mut ts = drawn(&m, sec);
    ts.sort_by_key(|t| t.id);
    let lead: Vec<bool> = ts.iter().map(|t| t.spec.leader).collect();
    assert_eq!((lead.len(), lead[0], lead[1], lead[7]), (8, false, false, true), "{lead:?}");
}

#[test]
fn tag_all_of_a_view_leaves_out_what_the_view_hides() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let sec = elevation(&mut m);
    for v in [ViewKey::Plan(lv), ViewKey::Section(sec)] {
        assert_eq!(m.untagged_in(v, &[TagCat::Door]).unwrap().len(), 1);
        m.set_view_category_visible(v, "door", false).unwrap();
        assert!(m.untagged_in(v, &[TagCat::Door]).unwrap().is_empty());
        assert!(m.tag_all_in(v, &[TagCat::Door], false).unwrap().is_empty());
        m.undo().unwrap();
        assert_eq!(m.tag_all_in(v, &[TagCat::Door], true).unwrap().len(), 1);
    }
    assert!(m.tags(lv).unwrap()[0].spec.leader);
}

#[test]
fn a_file_without_types_opens_with_its_tags_unchanged() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let (door, _) = openings(&m);
    m.tag_element(lv, TagHost::Opening(door), false).unwrap();
    let was = m.tags(lv).unwrap();
    m.sql()
        .execute_batch("ALTER TABLE dim DROP COLUMN annot_type; ALTER TABLE dim DROP COLUMN annot_view; DROP TABLE tag_type;")
        .unwrap();
    let mut old = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert_eq!(old.tags(lv).unwrap(), was);
    assert!(old.tag_types().unwrap().is_empty());
    let ty = old.add_tag_type(&TagType::starter(TagCat::Door, "A"), &[was[0].id]).unwrap();
    let back = Model::from_bytes(&old.to_bytes().unwrap()).unwrap();
    assert_eq!(back.tags(lv).unwrap()[0].text.kind, Some(ty));
}

/// `n` walls with a door each, the parameters the default types of both read, and the hosts.
fn many_typed(n: usize) -> (Model, Vec<TagHost>) {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let wt = ids(&m, "SELECT id FROM wall_type")[0];
    let f = fire(&mut m);
    let spec = |name: &str, cat: &str, per_type: bool| ParamSpec {
        name: name.into(),
        ptype: ParamType::Length,
        per_type,
        unit: String::new(),
        group: String::new(),
        guid: None,
        categories: vec![cat.into()],
    };
    let depth = m.add_param(&spec("Depth", "door", false)).unwrap();
    let twice = crate::ParamExt { formula: Some("Depth * 2".into()), ..Default::default() };
    let twice = m.save_param(None, &spec("Twice", "door", false), &twice).unwrap();
    let clear = m.add_param(&spec("Clear", "wall", true)).unwrap();
    let mut sets = vec![ParamSet { param: clear, kind: "wall_type".into(), id: wt, value: Some(PVal::Num(0.3)) }];
    for i in 0..n {
        let y = 20.0 + 5.0 * i as f64;
        let w = crate::WallSpec { a: (0.0, y), b: (5.0, y), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let w = m.add_wall(&w).unwrap();
        let o = crate::OpeningSpec { kind: "door".into(), along: 1.0, width: 0.8 + 0.01 * i as f64, sill: 0.0, height: 2.0 };
        let o = m.add_opening(w, &o).unwrap();
        // the first door has no value: its cells are left out
        if i > 0 {
            sets.push(ParamSet { param: f, kind: "opening".into(), id: o, value: Some(PVal::Text(format!("EI{i}"))) });
            sets.push(ParamSet { param: depth, kind: "opening".into(), id: o, value: Some(PVal::Num(i as f64)) });
            m.set_mark(TagHost::Opening(o), &format!("D{i}")).unwrap();
        }
    }
    m.set_param_values(&sets).unwrap();
    let p = TagPart::new;
    let door = TagType {
        default: true,
        rows: vec![
            vec![p(TagSrc::Mark), p(TagSrc::Type), p(TagSrc::Level)],
            vec![p(TagSrc::Width), p(TagSrc::Height), p(TagSrc::Sill)],
            vec![p(TagSrc::Param(f, "Fire".into())), p(TagSrc::Param(twice, "Twice".into())), p(TagSrc::Prop("mark".into()))],
        ],
        ..TagType::starter(TagCat::Door, "Door")
    };
    let wall = TagType {
        default: true,
        rows: vec![vec![p(TagSrc::Type), p(TagSrc::Level), p(TagSrc::Height), p(TagSrc::Param(clear, "Clear".into()))]],
        ..TagType::starter(TagCat::Wall, "Wall")
    };
    m.add_tag_type(&door, &[]).unwrap();
    m.add_tag_type(&wall, &[]).unwrap();
    let mut hosts: Vec<TagHost> = ids(&m, "SELECT id FROM opening").into_iter().map(TagHost::Opening).collect();
    hosts.extend(ids(&m, "SELECT id FROM wall").into_iter().map(TagHost::Wall));
    (m, hosts)
}

/// The cells of every host; `infos` are read before, since only the types are looked at.
fn cells(m: &Model, types: &tag_types::Types, infos: Vec<(TagHost, HostInfo)>) -> Vec<Option<Vec<Vec<TagCell>>>> {
    let mut cx = Ctx { db: &m.db, walls: BTreeMap::new() };
    let mut out = vec![];
    for (h, mut i) in infos {
        types.fill(&mut cx, h, types.default_of(i.cat), &mut i).unwrap();
        out.push(i.text.rows);
    }
    out
}

fn infos(m: &Model, hosts: &[TagHost]) -> Vec<(TagHost, HostInfo)> {
    let mut cx = Ctx { db: &m.db, walls: BTreeMap::new() };
    hosts.iter().map(|h| (*h, host_info(&mut cx, *h).unwrap().unwrap())).collect()
}

#[test]
fn tags_read_together_say_what_each_says_alone() {
    let (m, hosts) = many_typed(4);
    let alone = cells(&m, &tag_types::Types::load(&m.db).unwrap(), infos(&m, &hosts));
    let mut types = tag_types::Types::load(&m.db).unwrap();
    types.expect([], &hosts);
    assert_eq!(cells(&m, &types, infos(&m, &hosts)), alone);
    // half of the hosts named: the others are read alone
    let mut types = tag_types::Types::load(&m.db).unwrap();
    types.expect([], &hosts[..hosts.len() / 2]);
    assert_eq!(cells(&m, &types, infos(&m, &hosts)), alone);
    let all: Vec<TagCell> = alone.into_iter().flatten().flatten().flatten().collect();
    let has = |v: TagVal| all.iter().any(|c| c.val == v);
    assert!(has(TagVal::Text("EI3".into())) && has(TagVal::Metres(6.0)) && has(TagVal::Text("D2".into())));
    assert!(has(TagVal::Metres(0.3)) && has(TagVal::Text("L1".into())) && has(TagVal::Metres(0.81)));
}

#[cfg(feature = "sql-count")]
#[test]
fn a_type_takes_the_same_statements_however_many_tags() {
    let taken = |n: usize| {
        let (mut m, hosts) = many_typed(n);
        cells(&m, &tag_types::Types::load(&m.db).unwrap(), infos(&m, &hosts));
        m.count_sql().unwrap();
        let mut types = tag_types::Types::load(&m.db).unwrap();
        types.expect([], &hosts);
        let i = infos(&m, &hosts);
        crate::sql_count::take();
        cells(&m, &types, i);
        crate::sql_count::take().statements
    };
    let few = taken(2);
    assert!(few > 0);
    assert_eq!(taken(12), few);
}
