// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A beam end hangs from another level as a column's top does: the height is measured from that
//! level, follows it when it moves, one undo step puts it back, and files without the columns open.

use ddc_geom::member::Shape;
use ddc_model::{BeamSpec, Model};

fn fixture() -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    let t = m.add_member_type("R 200x400", &Shape::Rect { b: 0.2, h: 0.4 }, "C30").unwrap();
    let beam = BeamSpec {
        level: l0,
        member_type: t,
        a: (0.0, 0.0, 0.0),
        b: (5.0, 0.0, 3.5),
        top_level: Some(l1),
        ..Default::default()
    };
    let id = m.add_beam(&beam).unwrap();
    (m, l0, l1, id)
}

fn stored(m: &Model, id: i64) -> (f64, f64) {
    m.sql().query_row("SELECT bz, top_offset FROM beam WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

#[test]
fn a_beam_end_keeps_its_height_over_the_top_level() {
    let (m, _, l1, id) = fixture();
    let s = m.beam(id).unwrap();
    assert_eq!((s.top_level, s.b.2), (Some(l1), 3.5), "b.2 stays the height over the beam's own level");
    assert_eq!(stored(&m, id), (3.5, 0.5), "the stored height over the top level is 0.5");
}

#[test]
fn a_beam_without_a_top_level_stores_no_offset() {
    let (mut m, _, _, id) = fixture();
    let mut s = m.beam(id).unwrap();
    s.top_level = None;
    m.update_beam(id, &s).unwrap();
    assert_eq!((m.beam(id).unwrap().top_level, stored(&m, id)), (None, (3.5, 0.0)));
}

#[test]
fn a_new_end_height_updates_the_stored_offset() {
    let (mut m, _, _, id) = fixture();
    let mut s = m.beam(id).unwrap();
    s.b.2 = 2.0;
    m.update_beam(id, &s).unwrap();
    assert_eq!(stored(&m, id), (2.0, -1.0));
}

#[test]
fn a_beam_end_follows_its_top_level_and_undo_puts_it_back() {
    let (mut m, _, l1, id) = fixture();
    m.update_level(l1, "L1", 3.4).unwrap();
    let (bz, off) = stored(&m, id);
    assert!((bz - 3.9).abs() < 1e-9 && (off - 0.5).abs() < 1e-9, "{bz} {off}");
    assert!((m.beam(id).unwrap().b.2 - 3.9).abs() < 1e-9);
    m.undo().unwrap();
    assert_eq!(stored(&m, id), (3.5, 0.5));
    assert_eq!(m.sql().query_row("SELECT elevation FROM level WHERE id=?1", [l1], |r| r.get::<_, f64>(0)).unwrap(), 3.0);
}

#[test]
fn a_beam_cannot_hang_from_a_missing_level() {
    let (mut m, _, _, id) = fixture();
    let mut s = m.beam(id).unwrap();
    s.top_level = Some(9999);
    assert!(m.update_beam(id, &s).is_err());
    assert_eq!(m.beam(id).unwrap().b.2, 3.5);
}

#[test]
fn a_file_without_the_top_level_columns_still_opens() {
    let path = std::env::temp_dir().join(format!("ddc_beam_top_{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.to_str().unwrap();
    let id = {
        let mut m = Model::open(p).unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let t = m.add_member_type("R 200x400", &Shape::Rect { b: 0.2, h: 0.4 }, "C30").unwrap();
        m.add_beam(&BeamSpec { level: l0, member_type: t, b: (5.0, 0.0, 0.5), ..Default::default() }).unwrap()
    };
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch("ALTER TABLE beam DROP COLUMN top_level; ALTER TABLE beam DROP COLUMN top_offset;").unwrap();
    }
    let m = Model::open(p).unwrap();
    let s = m.beam(id).unwrap();
    assert_eq!((s.top_level, s.b.2), (None, 0.5));
    drop(m);
    let _ = std::fs::remove_file(&path);
}
