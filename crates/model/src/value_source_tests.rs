// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Value citations and attached documents: through save and reopen, undo, checks, precise mode.

use super::*;

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ddc_vsrc_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const PDF: &[u8] = b"%PDF-1.4\n% datasheet\n\x00\x01\x02\xff";

#[test]
fn citation_and_attachment_survive_save_and_reopen() {
    let d = dir("save");
    let (p, copy) = (d.join("a.ddc"), d.join("b.ddc"));
    let src;
    {
        let mut m = Model::open(p.to_str().unwrap()).unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let att = m.add_attachment("sheet.pdf", "application/pdf", PDF).unwrap();
        src = Source {
            url: Some("https://maker.example/desk.pdf".into()),
            page: Some(4),
            quote: Some("Width 1200 mm".into()),
            confidence: Some(0.8),
            attachment: Some(att),
        };
        m.set_value_source("level", lv, "elevation", Some(&src)).unwrap();
        m.save_project_to(&copy, &mut |_, _| Ok(())).unwrap();
    }
    for f in [&p, &copy] {
        let m = Model::open(f.to_str().unwrap()).unwrap();
        let lv: i64 = m.db.query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
        assert_eq!(m.value_source("level", lv, "elevation").unwrap(), Some(src.clone()));
        let a = m.attachment(src.attachment.unwrap()).unwrap().unwrap();
        assert_eq!((a.name.as_str(), a.mime.as_str(), a.data.as_slice()), ("sheet.pdf", "application/pdf", PDF));
        assert_eq!(m.value_sources_of("level", lv).unwrap().len(), 1);
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn citation_is_one_undo_step_and_checked() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let a = Source { quote: Some("a".into()), ..Source::default() };
    let b = Source { url: Some("u".into()), confidence: Some(1.0), ..Source::default() };
    m.set_value_source("level", lv, "Height", Some(&a)).unwrap();
    m.set_value_source("level", lv, "Height", Some(&b)).unwrap();
    m.undo().unwrap();
    assert_eq!(m.value_source("level", lv, "Height").unwrap(), Some(a.clone()));
    m.set_value_source("level", lv, "Height", None).unwrap();
    assert_eq!(m.value_source("level", lv, "Height").unwrap(), None);
    m.undo().unwrap();
    assert_eq!(m.value_source("level", lv, "Height").unwrap(), Some(a));
    let bad = Source { confidence: Some(2.0), quote: Some("q".into()), ..Source::default() };
    assert!(m.set_value_source("level", lv, "Height", Some(&bad)).is_err());
    let dangling = Source { attachment: Some(99), ..Source::default() };
    assert!(m.set_value_source("level", lv, "Height", Some(&dangling)).is_err());
}

#[test]
fn precise_mode_is_off_by_default_and_undoable() {
    let mut m = Model::open(":memory:").unwrap();
    assert!(!m.precise_sources());
    m.set_precise_sources(true).unwrap();
    assert!(m.precise_sources());
    m.undo().unwrap();
    assert!(!m.precise_sources());
}

#[test]
fn a_citation_goes_with_its_element_and_not_to_the_next() {
    let mut m = Model::open(":memory:").unwrap();
    let layers = [crate::LayerSpec { material: "brick".into(), thickness: 0.2 }];
    m.add_wall_type("ext", &layers).unwrap();
    let t = m.add_wall_type("spare", &layers).unwrap();
    let src = Source {
        url: Some("https://maker.example/wall.pdf".into()),
        page: Some(1),
        quote: Some("200 mm".into()),
        confidence: Some(0.8),
        attachment: None,
    };
    m.set_value_source("wall_type", t, "thickness", Some(&src)).unwrap();
    m.delete_wall_type(t).unwrap();
    assert_eq!(m.add_wall_type("other", &layers).unwrap(), t, "the number is given out again");
    assert_eq!(m.value_source("wall_type", t, "thickness").unwrap(), None);
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(m.value_source("wall_type", t, "thickness").unwrap(), Some(src));
}
