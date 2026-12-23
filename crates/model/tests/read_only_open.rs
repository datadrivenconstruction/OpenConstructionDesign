// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_model::Model;

#[test]
fn a_file_that_cannot_be_written_opens_and_stays_as_it_was() {
    let path = std::env::temp_dir().join(format!("ddc-ro-open-{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let name = path.to_str().unwrap();
    Model::open(name).unwrap().add_level("L0", 0.0).unwrap();
    let was = std::fs::read(&path).unwrap();
    #[allow(clippy::permissions_set_readonly_false)]
    let allow = |read_only: bool| {
        let mut p = std::fs::metadata(&path).unwrap().permissions();
        p.set_readonly(read_only);
        std::fs::set_permissions(&path, p).unwrap();
    };
    allow(true);
    let levels = Model::open(name).map(|m| {
        m.sql().query_row("SELECT count(*) FROM level", [], |r| r.get::<_, i64>(0)).unwrap()
    });
    let same = std::fs::read(&path).unwrap() == was;
    allow(false);
    ddc_model::remove_db_files(&path);
    assert_eq!(levels.unwrap(), 1);
    assert!(same);
}
