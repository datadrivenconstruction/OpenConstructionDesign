// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A project an earlier version read: some measures stand there as the file's own numbers, "K" on
//! every temperature. Read again, they are compared and stored in today's units.

use super::*;
use ddc_model::source::{dec, enc, show, vhash, Pick};
use rusqlite::types::Value as Sql;
use rusqlite::params;
use serde_json::{json, Value as J};

const CELSIUS: &str = "\u{b0}C";

/// Row and GlobalId of the imported body `name`.
fn body(m: &Model, name: &str) -> (i64, String) {
    let id = m.imported_meshes(None).unwrap().iter().find(|x| x.name == name).unwrap().id;
    (id, m.ext_guid("mesh", id).unwrap().unwrap().1)
}

/// Puts row `name` and its last import into the state `version` left: (property, value, unit).
fn left_by(m: &Model, version: &str, name: &str, rows: &[(&str, J, &str)]) {
    let (id, guid) = body(m, name);
    let db = m.sql();
    db.execute("UPDATE src_file SET reader_version=?1", [version]).unwrap();
    let (base, mut hashes, keys): (i64, Vec<u8>, String) = db
        .query_row(
            "SELECT b.id, b.hashes, CAST(s.keys AS TEXT) FROM src_base b JOIN src_shape s ON s.id=b.shape WHERE b.guid=?1",
            [&guid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    let keys: Vec<String> = serde_json::from_str(&keys).unwrap();
    for (key, v, unit) in rows {
        let set = "UPDATE prop SET value=?3, unit=?4 WHERE kind='mesh' AND ref=?1 AND key=?2";
        assert_eq!(db.execute(set, params![id, key, dec(v).unwrap(), unit]).unwrap(), 1, "{key}");
        let at = 8 * keys.iter().position(|k| *k == format!("p:{key}")).unwrap();
        hashes[at..at + 8].copy_from_slice(&vhash(v).to_le_bytes());
    }
    db.execute("UPDATE src_base SET hashes=?2 WHERE id=?1", params![base, hashes]).unwrap();
}

fn held(m: &Model, name: &str, key: &str) -> (J, String) {
    let p = m.props("mesh", body(m, name).0).unwrap().into_iter().find(|p| p.0 == key);
    p.map(|p| (enc(&p.1), p.2)).unwrap_or_else(|| panic!("no {key}"))
}

fn edit(m: &mut Model, name: &str, key: &str, v: f64, unit: &str) {
    let id = body(m, name).0;
    m.set_prop("mesh", id, key, Some((Sql::Real(v), unit))).unwrap();
}

fn near(got: &(J, String), v: f64, unit: &str, what: &str) {
    let x = got.0.as_f64().unwrap_or(f64::NAN);
    assert!((x - v).abs() <= 1e-9 * v.abs().max(1e-3) && got.1 == unit, "{what}: {got:?}, expected {v} {unit}");
}

fn take_all(m: &mut Model) {
    let all: Vec<(i64, Pick)> = m.conflicts(None).unwrap().iter().map(|c| (c.id, Pick::Theirs)).collect();
    m.resolve_conflicts(&all).unwrap();
}

/// Bodies with a room temperature of 21.5 in a file in degrees Celsius.
fn warm(names: &[&str]) -> String {
    let mut b = B::new();
    let t = b.tri_cube();
    for name in names {
        let e = b.body("IFCFURNISHINGELEMENT", name, [0.0; 3], &[t], &format!(",'{name}',.CHAIR."));
        let p = b.add("IFCPROPERTYSINGLEVALUE('Room',$,IFCTHERMODYNAMICTEMPERATUREMEASURE(21.5),$)");
        let g = b.guid();
        let set = b.add(&format!("IFCPROPERTYSET({g},$,'Pset_{name}',$,(#{p}))"));
        let g = b.guid();
        b.add(&format!("IFCRELDEFINESBYPROPERTIES({g},$,$,$,(#{e}),#{set})"));
    }
    declared_in(&b.finish("IFC4"), DECLARED, "#905")
}

/// The units the temperatures of an export name: "" for none.
fn written(m: &Model) -> Vec<String> {
    let text = crate::ifc::export_ifc(m).unwrap();
    let rooms = text.lines().filter(|l| l.contains("'Room',$,IFCTHERMODYNAMICTEMPERATUREMEASURE(21.5)"));
    rooms
        .map(|l| {
            let unit = l.rsplit(',').next().unwrap().trim_end_matches(");");
            let line = text.lines().find(|x| unit != "$" && x.starts_with(&format!("{unit}=")));
            line.and_then(|x| x.split('.').rev().nth(1)).unwrap_or_default().to_string()
        })
        .collect()
}

#[test]
fn a_temperature_an_earlier_version_called_kelvin_takes_the_unit_of_the_file() {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, warm(&["Chair", "Stool"]).as_bytes()).unwrap();
    let old = |m: &Model| {
        left_by(m, "2.1.5+kg", "Chair", &[("Pset_Chair.Room", json!(21.5), "K")]);
        left_by(m, "2.1.5+kg", "Stool", &[("Pset_Stool.Room", json!(21.5), "K")]);
    };
    assert_eq!(written(&m), ["DEGREE_CELSIUS", "DEGREE_CELSIUS"]);
    old(&m);
    assert_eq!(written(&m), ["", ""], "nobody knows that these are kelvins");

    // the stool is no longer in the file
    let r = import_ifc(&mut m, warm(&["Chair"]).as_bytes()).unwrap();
    assert_eq!(r.conflicts, 0);
    near(&held(&m, "Chair", "Pset_Chair.Room"), 21.5, CELSIUS, "chair");
    near(&held(&m, "Stool", "Pset_Stool.Room"), 21.5, "", "stool");
    assert_eq!(written(&m), ["DEGREE_CELSIUS", ""], "the stool's is a number without a unit");

    m.undo().unwrap();
    near(&held(&m, "Chair", "Pset_Chair.Room"), 21.5, "K", "one step back");
    assert_eq!(written(&m), ["", ""]);
    import_ifc(&mut m, warm(&["Chair", "Stool"]).as_bytes()).unwrap();
    assert_eq!(written(&m), ["DEGREE_CELSIUS", "DEGREE_CELSIUS"]);
}

/// A flow in l/s, and a list of flows.
fn flowing(flow: f64) -> String {
    let flow = format!("IFCPROPERTYSINGLEVALUE('Flow',$,IFCVOLUMETRICFLOWRATEMEASURE({}),$)", r(flow));
    let steps = "IFCPROPERTYLISTVALUE('Steps',$,(IFCVOLUMETRICFLOWRATEMEASURE(300.),IFCVOLUMETRICFLOWRATEMEASURE(320.)),$)";
    declared_unit_file(DECLARED, "#904", &[&flow, steps], &[])
}

#[test]
fn a_flow_an_earlier_version_left_in_the_unit_of_the_file_is_compared_taken_and_saved_in_one_unit() {
    const FLOW: &str = "Pset_U.Flow";
    let dir = std::env::temp_dir().join(format!("ddc-old-flow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    let read = |m: &mut Model, flow: f64| {
        std::fs::write(&src, flowing(flow)).unwrap();
        import_ifc_file(m, &src).unwrap()
    };
    // the flow in the file after a save over it
    let saved = |m: &Model| -> f64 {
        let key = m.sources().unwrap().remove(0).source;
        crate::ifc::patch::patch_file(m, &key, &src, &out, None).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        let line = text.lines().find(|l| l.contains("'Flow'")).unwrap().to_string();
        let number = line.split("IFCVOLUMETRICFLOWRATEMEASURE(").nth(1).unwrap().split(')').next().unwrap();
        number.parse().unwrap()
    };
    read(&mut m, 300.0);
    left_by(&m, "2.1.5+kg", "Chair", &[(FLOW, json!(300.0), ""), ("Pset_U.Steps", json!("300; 320"), "")]);
    edit(&mut m, "Chair", FLOW, 350.0, "");
    assert_eq!(saved(&m), 350.0, "saved without a second reading");

    let r = read(&mut m, 300.0);
    assert_eq!((r.conflicts, r.kept_local), (0, 1), "the file has not changed");
    near(&held(&m, "Chair", FLOW), 0.35, "m3/s", "changed here");
    assert_eq!(held(&m, "Chair", "Pset_U.Steps"), (json!("0.3; 0.32"), "m3/s".to_string()));
    assert!((saved(&m) - 350.0).abs() < 1e-6);

    assert_eq!(read(&mut m, 320.0).conflicts, 1);
    let c = m.conflicts(None).unwrap().remove(0);
    assert_eq!([&c.base, &c.mine, &c.theirs].map(show), ["0.3", "0.35", "0.32"]);
    take_all(&mut m);
    near(&held(&m, "Chair", FLOW), 0.32, "m3/s", "taken from the file");
    edit(&mut m, "Chair", FLOW, 0.4, "m3/s");
    assert!((saved(&m) - 400.0).abs() < 1e-6, "{}", saved(&m));
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_open_question_of_an_earlier_version_is_answered_in_the_unit_of_today() {
    const FLOW: &str = "Pset_U.Flow";
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, flowing(320.0).as_bytes()).unwrap();
    left_by(&m, "2.1.5+kg", "Chair", &[(FLOW, json!(320.0), "")]);
    edit(&mut m, "Chair", FLOW, 350.0, "");
    let (id, guid) = body(&m, "Chair");
    m.sql()
        .execute(
            "INSERT INTO src_conflict(source,guid,kind,ref,field,case_kind,base,mine,theirs) \
             SELECT source,?1,'mesh',?2,'p:Pset_U.Flow','edit_edit','300.0','350.0','320.0' FROM src_file",
            params![guid, id],
        )
        .unwrap();
    assert_eq!(m.conflicts(None).unwrap().len(), 1);
    import_ifc(&mut m, flowing(320.0).as_bytes()).unwrap();
    let c = m.conflicts(None).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!([&c[0].base, &c[0].mine, &c[0].theirs].map(show), ["0.3", "0.35", "0.32"]);
    take_all(&mut m);
    near(&held(&m, "Chair", FLOW), 0.32, "m3/s", "taken from the file");
}

#[test]
fn a_value_taken_from_the_file_brings_its_unit() {
    const ROOM: &str = "Pset_U.Room";
    let file = |unit: &str, t: f64| {
        let p = format!("IFCPROPERTYSINGLEVALUE('Room',$,IFCTHERMODYNAMICTEMPERATUREMEASURE({}),$)", r(t));
        declared_unit_file(DECLARED, unit, &[&p], &[])
    };
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, file("#905", 21.5).as_bytes()).unwrap();
    // the same number, now in kelvins
    import_ifc(&mut m, file("#919", 21.5).as_bytes()).unwrap();
    near(&held(&m, "Chair", ROOM), 21.5, "K", "the unit alone has changed");
    import_ifc(&mut m, file("#905", 21.5).as_bytes()).unwrap();
    edit(&mut m, "Chair", ROOM, 22.0, CELSIUS);
    assert_eq!(import_ifc(&mut m, file("#919", 294.65).as_bytes()).unwrap().conflicts, 1);
    assert_eq!(show(&m.conflicts(None).unwrap()[0].theirs), "294.65 K");
    take_all(&mut m);
    near(&held(&m, "Chair", ROOM), 294.65, "K", "taken from the file");
}

/// Every measure an earlier version left as the file's number: property, entity, number in the
/// file, unit then, factor and offset to the value of today, its unit.
const MEASURES: [(&str, &str, f64, &str, f64, f64, &str); 11] = [
    ("Pset_U.Flow", "IFCPROPERTYSINGLEVALUE('Flow',$,IFCVOLUMETRICFLOWRATEMEASURE({}),$)", 300.0, "", 1e-3, 0.0, "m3/s"),
    ("Pset_U.Drip", "IFCPROPERTYSINGLEVALUE('Drip',$,IFCVOLUMETRICFLOWRATEMEASURE({}),#917)", 7.2e6, "", 1e-6 / 3600.0, 0.0, "m3/s"),
    ("Pset_U.Room", "IFCPROPERTYSINGLEVALUE('Room',$,IFCTHERMODYNAMICTEMPERATUREMEASURE({}),$)", 21.5, "K", 1.0, 0.0, CELSIUS),
    ("Pset_U.Warm", "IFCPROPERTYSINGLEVALUE('Warm',$,IFCTHERMODYNAMICTEMPERATUREMEASURE({}),#921)", 68.0, "K", 5.0 / 9.0, -160.0 / 9.0, CELSIUS),
    ("Pset_U.Load", "IFCPROPERTYSINGLEVALUE('Load',$,IFCPOWERMEASURE({}),$)", 2.4, "", 1e3, 0.0, "W"),
    ("Pset_U.Lag", "IFCPROPERTYSINGLEVALUE('Lag',$,IFCTIMEMEASURE({}),$)", 1.5, "", 3600.0, 0.0, "s"),
    ("Pset_U.Fill", "IFCPROPERTYSINGLEVALUE('Fill',$,IFCMASSDENSITYMEASURE({}),$)", 7.85, "", 1e3, 0.0, "kg/m3"),
    // the label has not changed, the number has
    ("Pset_U.Heat", "IFCPROPERTYSINGLEVALUE('Heat',$,IFCTHERMALTRANSMITTANCEMEASURE({}),$)", 0.25, "W/(m2K)", 1e4, 0.0, "W/(m2K)"),
    ("Q.Work", "IFCQUANTITYTIME('Work',$,$,{},$)", 0.5, "s", 3600.0, 0.0, "s"),
    ("Q.Run", "IFCQUANTITYLENGTH('Run',$,#908,{},$)", 250.0, "m", 1e-2, 0.0, "m"),
    // grams; in kilograms since the mark `+kg`
    ("Pset_U.Mass", "IFCPROPERTYSINGLEVALUE('Mass',$,IFCMASSMEASURE({}),$)", 500.0, "kg", 1e-3, 0.0, "kg"),
];

/// W/(cm2 K)
const HEAT: &str = "#922=IFCSIUNIT(*,.POWERUNIT.,$,.WATT.);
#923=IFCDERIVEDUNITELEMENT(#922,1);
#924=IFCDERIVEDUNITELEMENT(#908,-2);
#925=IFCDERIVEDUNITELEMENT(#919,-1);
#926=IFCDERIVEDUNIT((#923,#924,#925),.THERMALTRANSMITTANCEUNIT.,$,$);";

/// The file with every number of [`MEASURES`] times `by`.
fn measured(by: f64) -> String {
    let lines = |set: &str| -> Vec<String> {
        MEASURES.iter().filter(|x| x.0.starts_with(set)).map(|x| x.1.replace("{}", &r(x.2 * by))).collect()
    };
    let (props, qtys) = (lines("Pset_U."), lines("Q."));
    let props: Vec<&str> = props.iter().map(String::as_str).collect();
    let qtys: Vec<&str> = qtys.iter().map(String::as_str).collect();
    declared_unit_file(&format!("{DECLARED}\n{HEAT}"), "#904,#905,#906,#907,#911,#914,#926", &props, &qtys)
}

#[test]
fn every_measure_an_earlier_version_left_in_the_unit_of_the_file_is_merged_in_one_unit() {
    for version in ["2.1.0", "2.1.5+kg"] {
        for (here, there) in [(false, false), (true, false), (false, true), (true, true)] {
            let case = format!("{version}, changed here {here}, in the file {there}");
            let mut m = Model::open(":memory:").unwrap();
            import_ifc(&mut m, measured(1.0).as_bytes()).unwrap();
            // (number, unit) as that version had it
            let then = |x: &(&str, &str, f64, &'static str, f64, f64, &str), by: f64| {
                let converted = x.0 == "Pset_U.Mass" && version.ends_with("+kg");
                (if converted { x.2 * by * x.4 } else { x.2 * by }, x.3)
            };
            let rows: Vec<(&str, J, &str)> = MEASURES.iter().map(|x| (x.0, json!(then(x, 1.0).0), then(x, 1.0).1)).collect();
            left_by(&m, version, "Chair", &rows);
            if here {
                for x in &MEASURES {
                    let (v, unit) = then(x, 1.1);
                    edit(&mut m, "Chair", x.0, v, unit);
                }
            }
            let file = measured(if there { 1.2 } else { 1.0 });
            let all_near = |m: &Model, by: f64, step: &str| {
                for x in &MEASURES {
                    near(&held(m, "Chair", x.0), x.2 * by * x.4 + x.5, x.6, &format!("{case}, {step}: {}", x.0));
                }
            };
            let (asked, now) = match (here, there) {
                (true, true) => (MEASURES.len(), 1.1),
                (true, false) => (0, 1.1),
                (false, true) => (0, 1.2),
                (false, false) => (0, 1.0),
            };
            let r = import_ifc(&mut m, file.as_bytes()).unwrap();
            assert_eq!(r.conflicts, asked, "{case}");
            all_near(&m, now, "read again");
            let r = import_ifc(&mut m, file.as_bytes()).unwrap();
            assert_eq!(r.conflicts, 0, "{case}: no new question");
            all_near(&m, now, "read a third time");

            let mut other = Model::open(":memory:").unwrap();
            import_ifc(&mut other, crate::ifc::export_ifc(&m).unwrap().as_bytes()).unwrap();
            all_near(&other, now, "exported and read by another project");
            if asked > 0 {
                take_all(&mut m);
                all_near(&m, 1.2, "taken from the file");
            }
        }
    }
}

/// A project on disk beside its file, saved over it without a word to the project.
struct Beside {
    dir: std::path::PathBuf,
    m: Model,
}

impl Beside {
    fn new(tag: &str, text: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ddc-old-units-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
        let mut b = Beside { dir, m };
        b.read(text);
        b
    }

    fn read(&mut self, text: &str) -> ImportReport {
        let src = self.dir.join("a.ifc");
        std::fs::write(&src, text).unwrap();
        import_ifc_file(&mut self.m, &src).unwrap()
    }

    /// What a save writes, as another project reads it, and how many edits it names as not written.
    fn saved(&self) -> (Model, usize) {
        let key = self.m.sources().unwrap().remove(0).source;
        let out = self.dir.join("out.ifc");
        let p = crate::ifc::patch::patch_file(&self.m, &key, &self.dir.join("a.ifc"), &out, None).unwrap();
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, &std::fs::read(&out).unwrap()).unwrap();
        (back, p.will_not.len())
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn every_measure_changed_in_an_older_project_is_saved_as_the_number_of_the_file() {
    let mut b = Beside::new("save", &measured(1.0));
    // a quantity with a unit of its own is never written into the file
    let all: Vec<_> = MEASURES.iter().filter(|x| x.0 != "Q.Run").collect();
    let then = |x: &(&str, &str, f64, &'static str, f64, f64, &str), by: f64| {
        if x.0 == "Pset_U.Mass" { x.2 * by * x.4 } else { x.2 * by }
    };
    let rows: Vec<(&str, J, &str)> = all.iter().map(|x| (x.0, json!(then(x, 1.0)), x.3)).collect();
    left_by(&b.m, "2.1.5+kg", "Chair", &rows);
    for x in &all {
        edit(&mut b.m, "Chair", x.0, then(x, 1.1), x.3);
    }
    let check = |b: &Beside, by: f64, step: &str| {
        let (back, unwritten) = b.saved();
        for x in &all {
            near(&held(&back, "Chair", x.0), x.2 * by * x.4 + x.5, x.6, &format!("{step}: {}", x.0));
        }
        assert_eq!(unwritten, 0, "{step}");
    };
    check(&b, 1.1, "saved without a second reading");
    assert_eq!(b.read(&measured(1.0)).conflicts, 0);
    check(&b, 1.1, "read again and saved");
    for x in &all {
        edit(&mut b.m, "Chair", x.0, x.2 * 1.3 * x.4 + x.5, x.6);
    }
    check(&b, 1.3, "changed after the second reading");
}

#[test]
fn a_value_in_another_unit_than_the_file_is_converted_or_named_by_the_save() {
    let mut b = Beside::new("label", &measured(1.0));
    edit(&mut b.m, "Chair", "Pset_U.Room", 294.65, "K");
    let (back, unwritten) = b.saved();
    near(&held(&back, "Chair", "Pset_U.Room"), 21.5, CELSIUS, "kelvins into a file in degrees Celsius");
    assert_eq!(unwritten, 0);
    edit(&mut b.m, "Chair", "Pset_U.Room", 22.0, CELSIUS);
    edit(&mut b.m, "Chair", "Pset_U.Flow", 21.0, "m3/h");
    let (back, unwritten) = b.saved();
    near(&held(&back, "Chair", "Pset_U.Room"), 22.0, CELSIUS, "the other edit");
    near(&held(&back, "Chair", "Pset_U.Flow"), 0.3, "m3/s", "the number of the file stays");
    assert_eq!(unwritten, 1);
}

/// The chair with the properties `props`, in degrees Celsius.
fn celsius(props: &[&str]) -> String {
    declared_unit_file(DECLARED, "#905", props, &[])
}

#[test]
fn a_temperature_the_file_no_longer_has_is_not_called_kelvin() {
    const ROOM: &str = "IFCPROPERTYSINGLEVALUE('Room',$,IFCTHERMODYNAMICTEMPERATUREMEASURE(21.5),$)";
    const HALL: &str = "IFCPROPERTYSINGLEVALUE('Hall',$,IFCTHERMODYNAMICTEMPERATUREMEASURE(18.),$)";
    const NOTE: &str = "IFCPROPERTYSINGLEVALUE('Note',$,IFCLABEL('a'),$)";
    // another temperature is left in the file, or none
    for left in [&[HALL, NOTE][..], &[NOTE][..]] {
        let mut m = Model::open(":memory:").unwrap();
        import_ifc(&mut m, celsius(&[ROOM, HALL, NOTE]).as_bytes()).unwrap();
        left_by(&m, "2.1.5+kg", "Chair", &[("Pset_U.Room", json!(21.5), "K"), ("Pset_U.Hall", json!(18.0), "K")]);
        edit(&mut m, "Chair", "Pset_U.Room", 22.0, "K");
        let r = import_ifc(&mut m, celsius(left).as_bytes()).unwrap();
        assert_eq!(r.conflicts, 1, "changed here, gone from the file");
        near(&held(&m, "Chair", "Pset_U.Room"), 22.0, "", "kept without a unit");
        let text = crate::ifc::export_ifc(&m).unwrap();
        assert!(!text.contains(".KELVIN."), "{left:?}");
        assert!(text.contains("'Room',$,IFCREAL(22.),$"), "{left:?}");
        if left.len() == 2 {
            near(&held(&m, "Chair", "Pset_U.Hall"), 18.0, CELSIUS, "still in the file");
        }
        m.undo().unwrap();
        near(&held(&m, "Chair", "Pset_U.Room"), 22.0, "K", "one step back");
    }
}

#[test]
fn a_temperature_of_a_file_in_kelvin_stays_one() {
    const ROOM: &str = "IFCPROPERTYSINGLEVALUE('Room',$,IFCTHERMODYNAMICTEMPERATUREMEASURE(294.65),$)";
    const HALL: &str = "IFCPROPERTYSINGLEVALUE('Hall',$,IFCTHERMODYNAMICTEMPERATUREMEASURE(291.15),$)";
    let file = |props: &[&str]| declared_unit_file(DECLARED, "#919", props, &[]);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, file(&[ROOM, HALL]).as_bytes()).unwrap();
    left_by(&m, "2.1.5+kg", "Chair", &[("Pset_U.Room", json!(294.65), "K")]);
    edit(&mut m, "Chair", "Pset_U.Room", 295.0, "K");
    import_ifc(&mut m, file(&[HALL]).as_bytes()).unwrap();
    near(&held(&m, "Chair", "Pset_U.Room"), 295.0, "K", "changed here");
}

/// A wall with values of the number parameters `ps` (name, unit, value).
fn walled(ps: &[(&str, &str, f64)]) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layers = [ddc_model::LayerSpec { material: "brick".into(), thickness: 0.2 }];
    let wall_type = m.add_wall_type("ext", &layers).unwrap();
    let (a, b) = ((0.0, 0.0), (6.0, 0.0));
    m.add_wall(&ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    for (name, unit, v) in ps {
        number(&mut m, name, unit);
        give(&mut m, name, *v);
    }
    m
}

fn number(m: &mut Model, name: &str, unit: &str) {
    let spec = ddc_model::ParamSpec {
        name: name.into(),
        ptype: ddc_model::ParamType::Number,
        per_type: false,
        unit: unit.into(),
        group: String::new(),
        guid: None,
        categories: vec!["wall".into()],
    };
    m.add_param(&spec).unwrap();
}

fn slot(m: &Model, name: &str) -> (i64, i64) {
    let wall = m.sql().query_row("SELECT id FROM wall", [], |r| r.get(0)).unwrap();
    (m.param_by_name(name).unwrap().unwrap().id, wall)
}

fn give(m: &mut Model, name: &str, v: f64) {
    let (param, id) = slot(m, name);
    let value = Some(ddc_model::PVal::Num(v));
    m.set_param_values(&[ddc_model::ParamSet { param, kind: "wall".into(), id, value }]).unwrap();
}

fn given(m: &Model, name: &str) -> f64 {
    let (param, wall) = slot(m, name);
    match m.param_value(param, "wall", wall).unwrap() {
        Some(ddc_model::PVal::Num(v)) => v,
        v => panic!("{name}: {v:?}"),
    }
}

/// `file` read into a project that has the parameters `ps` (name, unit, value read, value given
/// then), saved over and read by a project with the same parameters.
fn params_saved(tag: &str, file: &str, ps: &[(&str, &str, f64, f64)]) -> String {
    let dir = std::env::temp_dir().join(format!("ddc-params-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    let mut b = Beside { dir, m };
    for p in ps {
        number(&mut b.m, p.0, p.1);
    }
    b.read(file);
    for (name, _, read, now) in ps {
        assert!((given(&b.m, name) - read).abs() < 1e-9 * read, "{name} read: {}", given(&b.m, name));
        give(&mut b.m, name, *now);
    }
    let (key, out) = (b.m.sources().unwrap().remove(0).source, b.dir.join("out.ifc"));
    let p = crate::ifc::patch::patch_file(&b.m, &key, &b.dir.join("a.ifc"), &out, None).unwrap();
    assert!(p.will_not.is_empty(), "{:?}", p.will_not);
    let text = std::fs::read_to_string(&out).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    for p in ps {
        number(&mut back, p.0, p.1);
    }
    import_ifc(&mut back, text.as_bytes()).unwrap();
    for (name, _, _, now) in ps {
        assert!((given(&back, name) - now).abs() < 1e-9 * now, "{name} saved: {}", given(&back, name));
    }
    text
}

const PARAMS: [(&str, &str, f64, f64); 8] = [
    ("Gap", "mm", 300.0, 350.0),
    ("Step", "cm", 25.0, 30.0),
    ("Rise", "ft", 2.0, 3.0),
    ("Face", "cm2", 400.0, 500.0),
    ("Part", "g", 600.0, 700.0),
    ("Flow", "m3/s", 0.3, 0.35),
    ("Load", "W", 1500.0, 1800.0),
    ("Warm", "K", 294.65, 295.0),
];

#[test]
fn a_project_parameter_with_a_unit_is_saved_over_the_file_in_that_unit() {
    let ps: Vec<(&str, &str, f64)> = PARAMS.iter().map(|p| (p.0, p.1, p.2)).collect();
    let text = params_saved("params", &crate::ifc::export_ifc(&walled(&ps)).unwrap(), &PARAMS);
    assert!(text.contains("'Gap',$,IFCLENGTHMEASURE(350.),#"), "the file's millimetres stay");
}

#[test]
fn a_project_parameter_is_saved_in_the_units_the_file_declares() {
    let text = crate::ifc::export_ifc(&walled(&[("Gap", "", 300.0), ("Flow", "", 320.0), ("Rate", "", 340.0)])).unwrap();
    // metres, litres a second
    let text = text
        .replace("'Gap',$,IFCREAL(300.)", "'Gap',$,IFCLENGTHMEASURE(0.3)")
        .replace("IFCREAL(3", "IFCVOLUMETRICFLOWRATEMEASURE(3")
        .replace("=IFCUNITASSIGNMENT((", "=IFCUNITASSIGNMENT((#900904,");
    let end = text.rfind("ENDSEC;").unwrap();
    let text = format!("{}{}\n{}", &text[..end], DECLARED.replace("#9", "#9009"), &text[end..]);
    // a parameter in l/s holds the number of the file
    let ps = [("Gap", "mm", 300.0, 350.0), ("Flow", "l/s", 320.0, 330.0), ("Rate", "m3/s", 0.34, 0.35)];
    let text = params_saved("declared", &text, &ps);
    for want in ["'Gap',$,IFCLENGTHMEASURE(0.35),$", "'Flow',$,IFCVOLUMETRICFLOWRATEMEASURE(330.),$", "'Rate',$,IFCVOLUMETRICFLOWRATEMEASURE(350.),$"] {
        assert!(text.contains(want), "{want}");
    }
}

#[test]
fn a_quantity_labelled_in_another_unit_than_the_file_is_named_by_the_save() {
    let mut b = Beside::new("quantity", &declared_unit_file(DECLARED, "#904", &[], &["IFCQUANTITYLENGTH('Length',$,$,2.5,$)"]));
    edit(&mut b.m, "Chair", "Q.Length", 300.0, "cm");
    let (back, unwritten) = b.saved();
    near(&held(&back, "Chair", "Q.Length"), 2.5, "m", "the number of the file stays");
    assert_eq!(unwritten, 1);
    edit(&mut b.m, "Chair", "Q.Length", 3.0, "m");
    let (back, unwritten) = b.saved();
    near(&held(&back, "Chair", "Q.Length"), 3.0, "m", "metres");
    assert_eq!(unwritten, 0);
}
