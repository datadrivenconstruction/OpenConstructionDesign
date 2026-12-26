// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// probe, never merged: appended to elem/scale_budget.rs of both trees

#[test]
#[ignore]
fn probe_save() {
    let target: i64 = std::env::var("DDC_SCALE_N").unwrap().parse().unwrap();
    let dir = std::env::temp_dir().join(format!("ddc_probe_save_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let mut n = 0;
    while count(&m) < target {
        let lv = m.add_level(&format!("L{n}"), n as f64 * 3.5).unwrap();
        storey(&mut m, lv, ty, 20, 10);
        n += 1;
    }
    let one = |sql: &str| m.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    eprintln!(
        "PROBE schema tables {} indexes {} triggers {} pages {}",
        one("SELECT count(*) FROM sqlite_schema WHERE type='table'"),
        one("SELECT count(*) FROM sqlite_schema WHERE type='index'"),
        one("SELECT count(*) FROM sqlite_schema WHERE type='trigger'"),
        one("PRAGMA page_count")
    );
    for round in 0..7 {
        let file = dir.join(format!("save{round}.ddc"));
        let t = Instant::now();
        let mut copied = 0.0;
        m.save_project_to(&file, &mut |done, total| {
            if done == total && copied == 0.0 {
                copied = ms(t);
            }
            Ok(())
        })
        .unwrap();
        let all = ms(t);
        let t = Instant::now();
        m.sql().query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)).unwrap();
        let check = ms(t);
        let t = Instant::now();
        std::hint::black_box(std::fs::read(&file).unwrap().len());
        let read = ms(t);
        eprintln!("PROBE save {round} total {all:.0} copy {copied:.0} rest {:.0} quick_check_live {check:.0} read_file {read:.0}", all - copied);
        std::fs::remove_file(&file).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}
