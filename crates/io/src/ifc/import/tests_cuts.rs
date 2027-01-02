// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A cut by a joined column or void form is an opening of the file with the exact body, and comes
//! back as the join.
use super::*;
use crate::ifc::export::cuts::{Mark, FORM_SET};
use crate::ifc::patch::{base_rebase, check_patched, has_changes, patch_file};
use crate::ifc::{export_ifc_with, export_ifc_with_warnings, validate_ifc, IfcOptions, IfcSchema};
use ddc_model::{BeamSpec, ColumnSpec, Form, LayerSpec, MassSpec, MemberShape, SlabSpec, WallSpec};
use std::path::PathBuf;

/// (what cuts, what is cut)
const PAIRS: [(&str, &str); 7] =
    [("mass", "wall"), ("mass", "slab"), ("mass", "col"), ("mass", "beam"), ("col", "wall"), ("col", "slab"), ("col", "beam")];

fn house() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 1.5).unwrap();
    let lay = |t: f64, name: &str| LayerSpec { material: name.into(), thickness: t };
    let wall_type = m.add_wall_type("W", &[lay(0.2, "concrete"), lay(0.1, "insulation")]).unwrap();
    let slab_type = m.add_slab_type("S", &[lay(0.05, "screed"), lay(0.2, "concrete")]).unwrap();
    let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.4, h: 0.4 }, "concrete").unwrap();
    let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    m.add_wall(&WallSpec { a: (0.0, 3.0), b: (10.0, 3.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    m.add_column(&ColumnSpec {
        level,
        top_level: None,
        member_type,
        structural: true,
        at: (5.0, 3.0),
        base_offset: -0.5,
        top_offset: 8.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    m.add_beam(&BeamSpec { level, member_type, a: (1.0, 3.0, 4.0), b: (9.0, 3.0, 4.0), ..Default::default() }).unwrap();
    m
}

fn one(m: &Model, q: &str) -> i64 {
    m.sql().query_row(q, [], |r| r.get(0)).unwrap()
}

fn count(m: &Model, table: &str) -> i64 {
    one(m, &format!("SELECT count(*) FROM {table}"))
}

fn first(m: &Model, kind: &str) -> i64 {
    one(m, &format!("SELECT min(id) FROM {kind}"))
}

/// A void form a metre long from `x`, through everything on the axis of the wall.
fn hole(m: &mut Model, x: f64) -> i64 {
    let form = Form::Cuboid { lo: (x, 2.0, -1.0), hi: (x + 1.0, 4.0, 5.0) };
    let level = first(m, "level");
    m.add_mass(&MassSpec { level, name: "Niche".into(), void: true, inplace: false, form }).unwrap()
}

fn join(m: &mut Model, by: &str, kind: &str) -> ((String, i64), (String, i64)) {
    let tool = match by {
        "mass" => hole(m, if kind == "col" { 4.7 } else { 2.0 }),
        _ => first(m, by),
    };
    let host = first(m, kind);
    m.join_geometry((by, tool), (kind, host)).unwrap();
    ((by.into(), tool), (kind.into(), host))
}

fn reader(f: &StepFile, scale: f64) -> Rd<'_> {
    Rd { f, scale, angle: 1.0, frames: HashMap::new(), maps: HashMap::new(), fine: Default::default() }
}

fn volume(rd: &mut Rd, id: u32) -> f64 {
    let f = rd.f;
    let mut ids = vec![id];
    for (i, t) in f.iter() {
        if t == "IFCRELAGGREGATES" && f.get(i).is_some_and(|e| Rd::arg(e, 4).as_ref() == Some(id)) {
            ids.extend(Rd::refs(f.get(i).unwrap(), 5));
        }
    }
    ids.iter()
        .filter_map(|p| product_mesh(rd, f.get(*p)?).ok())
        .map(|(m, _)| {
            let v = |i: u32| m.p[i as usize];
            m.t.iter().map(|t| dot(v(t[0]), cross(v(t[1]), v(t[2]))) / 6.0).sum::<f64>().abs()
        })
        .sum()
}

/// (GlobalId, GlobalId of the host, volume) of the openings that stand for a cut, sorted.
fn cuts_in(text: &str, scale: f64) -> Vec<(String, String, f64)> {
    let f = StepFile::parse_tolerant(text.as_bytes()).unwrap();
    let mut rd = reader(&f, scale);
    let guid = |id: u32| Rd::arg(f.get(id).unwrap(), 0).as_str().unwrap_or_default().to_string();
    let mut out = vec![];
    for (i, t) in f.iter() {
        if t != "IFCRELVOIDSELEMENT" {
            continue;
        }
        let e = f.get(i).unwrap();
        let (host, op) = (Rd::arg(e, 4).as_ref().unwrap(), Rd::arg(e, 5).as_ref().unwrap());
        if Rd::arg(f.get(op).unwrap(), 7).as_str().and_then(Mark::parse).is_some() {
            out.push((guid(op), guid(host), volume(&mut rd, op)));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn whole(text: &str, guid: &str) -> f64 {
    let f = StepFile::parse_tolerant(text.as_bytes()).unwrap();
    let id = f.iter().find(|(i, t)| !t.starts_with("IFCREL") && f.get(*i).is_some_and(|e| Rd::arg(e, 0).as_str() == Some(guid))).unwrap().0;
    volume(&mut reader(&f, 1.0), id)
}

fn read(text: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, text.as_bytes()).unwrap();
    m
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs().max(1e-6)
}

fn left_out(w: &[String]) -> Vec<&String> {
    w.iter().filter(|w| w.contains("left out")).collect()
}

#[test]
fn a_cut_is_an_opening_with_its_exact_body_and_comes_back_as_the_join() {
    let mut bad = vec![];
    for (by, kind) in PAIRS {
        let mut m = house();
        let bare = m.joined_body(kind, first(&m, kind)).unwrap().volume();
        let (_, host) = join(&mut m, by, kind);
        let net = m.joined_body(kind, host.1).unwrap().volume();
        assert!(net < bare - 1e-3, "{by} {kind}: the case cuts nothing");
        let (text, said) = export_ifc_with_warnings(&m).unwrap();
        let cuts = cuts_in(&text, 1.0);
        let mut note = |ok: bool, what: String| {
            if !ok {
                bad.push(format!("{by} {kind}: {what}"));
            }
        };
        note(left_out(&said).is_empty(), format!("{said:?}"));
        note(cuts.len() == 1, format!("openings {cuts:?}"));
        let report = validate_ifc(text.as_bytes());
        note(report.is_clean(), report.brief(5));
        let Some((_, guid, _)) = cuts.first() else { continue };
        let full = whole(&text, guid);
        let taken: f64 = cuts.iter().map(|c| c.2).sum();
        note(near(full, bare), format!("body {full} for {bare}"));
        note(near(full - taken, net), format!("{full} - {taken} for {net}"));

        let back = read(&text);
        note(count(&back, "geom_join") == 1, format!("joins {}", count(&back, "geom_join")));
        note(count(&back, "mass") == i64::from(by == "mass"), format!("forms {}", count(&back, "mass")));
        for t in ["opening", "mesh", "solid", "comp"] {
            note(count(&back, t) == 0, format!("{t}: {}", count(&back, t)));
        }
        note(count(&back, kind) == 1, format!("{} {kind}", count(&back, kind)));
        let again = back.joined_body(kind, first(&back, kind)).unwrap().volume();
        note(near(again, net), format!("read back {again} for {net}"));
        let (second, _) = export_ifc_with_warnings(&back).unwrap();
        let ids = |v: &[(String, String, f64)]| v.iter().map(|c| c.0.clone()).collect::<Vec<_>>();
        note(ids(&cuts_in(&second, 1.0)) == ids(&cuts), "another GlobalId in the second export".into());
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Volume `name` the file states for the element `guid`.
fn stated(text: &str, guid: &str, name: &str) -> Option<f64> {
    let f = StepFile::parse_tolerant(text.as_bytes()).unwrap();
    let is = |id: u32, i: usize, v: &str| f.get(id).is_some_and(|e| Rd::arg(e, i).as_str() == Some(v));
    let found = f.iter().filter(|(_, t)| *t == "IFCRELDEFINESBYPROPERTIES").find_map(|(rel, _)| {
        let e = f.get(rel)?;
        let set = Rd::arg(e, 5).as_ref()?;
        if f.type_of(set) != Some("IFCELEMENTQUANTITY") || !Rd::refs(e, 4).iter().any(|i| is(*i, 0, guid)) {
            return None;
        }
        let q = Rd::refs(f.get(set)?, 5).into_iter().find(|q| is(*q, 0, name))?;
        Rd::arg(f.get(q)?, 3).as_f64()
    });
    found
}

fn guid_of(m: &Model, kind: &str) -> String {
    crate::ifc::element_global_ids(m).unwrap()[&(kind.to_string(), first(m, kind))].clone()
}

/// The stated net volume is that of the body less its openings, whatever cuts it.
#[test]
fn the_net_volume_in_the_file_is_that_of_the_body() {
    for (by, kind) in PAIRS {
        let mut m = house();
        join(&mut m, by, kind);
        let text = export_ifc_with_warnings(&m).unwrap().0;
        let guid = guid_of(&m, kind);
        let taken: f64 = cuts_in(&text, 1.0).iter().filter(|c| c.1 == guid).map(|c| c.2).sum();
        let body = whole(&text, &guid) - taken;
        let net = stated(&text, &guid, "NetVolume").unwrap();
        assert!(taken > 1e-3 && near(net, body), "{by} {kind}: NetVolume {net}, body {body}");
    }
}

/// By hand: wall 10 x 0.3 x 3 = 9 m3, slab 60 x 0.25 = 15 m3; the column takes 0.4 x 0.3 x 3 =
/// 0.36 and 0.16 x 0.25 = 0.04 m3, the form 1 x 0.3 x 3 = 0.9 and 2 x 0.25 = 0.5 m3.
#[test]
fn a_column_without_a_join_stays_in_the_net_volume_and_leaves_the_takeoff() {
    // (what cuts, element, net volume, takeoff volume when it is another one)
    let cases = [
        (None, "wall", 9.0, Some(8.64)),
        (None, "slab", 15.0, Some(14.96)),
        (Some("mass"), "wall", 8.1, Some(7.74)),
        (Some("mass"), "slab", 14.5, Some(14.46)),
        (Some("col"), "wall", 8.64, None),
        (Some("col"), "slab", 14.96, None),
    ];
    for (by, kind, net, takeoff) in cases {
        let mut m = house();
        if let Some(by) = by {
            join(&mut m, by, kind);
        }
        let text = export_ifc_with_warnings(&m).unwrap().0;
        let guid = guid_of(&m, kind);
        let said = (stated(&text, &guid, "NetVolume").unwrap(), stated(&text, &guid, "TakeoffVolume"));
        let q = format!("SELECT sum(volume) FROM {kind}_qty");
        let model: f64 = m.sql().query_row(&q, [], |r| r.get(0)).unwrap();
        assert!((said.0 - net).abs() < 1e-4, "{by:?} {kind}: NetVolume {}, by hand {net}", said.0);
        assert!((model - takeoff.unwrap_or(net)).abs() < 1e-4, "{by:?} {kind}: takeoff {model}");
        assert_eq!(said.1.is_some(), takeoff.is_some(), "{by:?} {kind}: {said:?}");
        assert!(said.1.is_none_or(|v| (v - model).abs() < 1e-4), "{by:?} {kind}: {said:?}, takeoff {model}");

        // worked out anew by every export, never a property of the element
        let back = read(&text);
        assert_eq!(one(&back, "SELECT count(*) FROM prop WHERE key LIKE '%Takeoff%' OR value LIKE '%Takeoff%'"), 0);
    }
}

/// With `DDC_IFC_OUT` set the files go there for the independent validator of `ifc-validate`.
#[test]
fn files_with_cuts_pass_the_schema_checks() {
    for (by, kind) in PAIRS {
        let mut m = house();
        join(&mut m, by, kind);
        for (schema, name) in [(IfcSchema::Ifc4, "ifc4"), (IfcSchema::Ifc4x3, "ifc4x3"), (IfcSchema::Ifc2x3, "ifc2x3")] {
            let (text, _) = export_ifc_with(&m, &IfcOptions { schema, ..Default::default() }).unwrap();
            let report = validate_ifc(text.as_bytes());
            assert!(report.errors.is_empty(), "{by} {kind} {name}: {:?}", report.errors);
            assert!(text.contains("DDC_CUT|"), "{by} {kind} {name}: no cut");
            if let Some(dir) = std::env::var_os("DDC_IFC_OUT") {
                std::fs::write(PathBuf::from(dir).join(format!("cut_{by}_{kind}.{name}.ifc")), text).unwrap();
            }
        }
    }
}

/// Two elements that cut one place: the pieces do not overlap and do not hang on which join came first.
#[test]
fn overlapping_cuts_are_counted_once_in_any_order_of_the_joins() {
    let mut m = house();
    let (a, b, wall) = (hole(&mut m, 4.5), first(&m, "col"), first(&m, "wall"));
    let made: Vec<Vec<(String, String, f64)>> = [[("mass", a), ("col", b)], [("col", b), ("mass", a)]]
        .into_iter()
        .map(|tools| {
            for t in tools {
                m.join_geometry(t, ("wall", wall)).unwrap();
            }
            let text = export_ifc_with_warnings(&m).unwrap().0;
            let cuts = cuts_in(&text, 1.0);
            let net = m.joined_body("wall", wall).unwrap().volume();
            let taken: f64 = cuts.iter().map(|c| c.2).sum();
            assert!(near(whole(&text, &cuts[0].1) - taken, net), "{cuts:?} for {net}");
            for t in tools {
                m.unjoin_geometry(t, ("wall", wall)).unwrap();
            }
            cuts
        })
        .collect();
    assert_eq!(made[0].len(), made[1].len());
    for (a, b) in made[0].iter().zip(&made[1]) {
        assert!(a.0 == b.0 && a.1 == b.1 && near(a.2, b.2), "{a:?} {b:?}");
    }
}

/// A body another program changed is no longer the cut of the join: it is an opening of the wall.
#[test]
fn a_changed_cut_is_read_as_an_opening_and_said() {
    let mut m = house();
    join(&mut m, "mass", "wall");
    let text = export_ifc_with_warnings(&m).unwrap().0;
    let at = text.find("DDC_CUT|").unwrap();
    let end = at + text[at..].find('\'').unwrap();
    let mut mark: Vec<String> = text[at..end].split('|').map(str::to_string).collect();
    mark[4] = format!("{:.4}", mark[4].parse::<f64>().unwrap() + 0.1);
    let text = format!("{}{}{}", &text[..at], mark.join("|"), &text[end..]);
    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, text.as_bytes()).unwrap();
    assert_eq!((count(&back, "geom_join"), count(&back, "mass"), count(&back, "opening")), (0, 0, 1));
    assert!(rep.warnings.iter().any(|w| w.contains("changed by another program")), "{:?}", rep.warnings);
}

struct Fx {
    dir: PathBuf,
    src: PathBuf,
    m: Model,
    key: String,
}

impl Fx {
    fn new(tag: &str, text: &str) -> Fx {
        let dir = std::env::temp_dir().join(format!("ddc-cuts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.ifc");
        std::fs::write(&src, text).unwrap();
        let mut m = Model::open(":memory:").unwrap();
        import_ifc_file(&mut m, &src).unwrap();
        let key = m.sources().unwrap().remove(0).source;
        Fx { dir, src, m, key }
    }

    /// Writes the changes over the source as a save does; the text of the new source.
    fn save(&mut self) -> String {
        assert!(has_changes(&self.m, &self.key, &self.src).unwrap(), "no changes seen");
        let out = self.dir.join("out.ifc");
        let p = patch_file(&self.m, &self.key, &self.src, &out, None).unwrap();
        assert!(!p.no_changes);
        assert!(left_out(&p.stats.said()).is_empty() && p.will_not.is_empty(), "{:?} {:?}", p.stats.said(), p.will_not);
        check_patched(&out, p.expect.as_ref().unwrap(), None).unwrap();
        let r = base_rebase(&self.m, &self.key, &p).unwrap();
        std::fs::copy(&out, &self.src).unwrap();
        let hash = ddc_model::source::file::hash_file(&self.src, &|| false).unwrap();
        assert!(self.m.note_source_written(&self.key, &hash).unwrap());
        self.m.apply_source_rebase(&self.key, &r).unwrap();
        assert!(!has_changes(&self.m, &self.key, &self.src).unwrap(), "changes left after the save");
        let text = std::fs::read_to_string(&self.src).unwrap();
        let report = validate_ifc(text.as_bytes());
        assert!(report.is_clean(), "{}", report.brief(5));
        text
    }

    fn import(&mut self) {
        import_ifc_file(&mut self.m, &self.src).unwrap();
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_save_over_the_source_writes_changes_and_removes_the_opening_of_a_cut() {
    let source = export_ifc_with_warnings(&house()).unwrap().0;
    for (by, kind) in PAIRS {
        let mut f = Fx::new(&format!("save-{by}-{kind}"), &source);
        let (tool, host) = join(&mut f.m, by, kind);
        let net = f.m.joined_body(kind, host.1).unwrap().volume();
        let text = f.save();
        let made = cuts_in(&text, 1.0);
        assert_eq!(made.len(), 1, "{by} {kind}: {made:?}");
        assert!(near(whole(&text, &made[0].1) - made[0].2, net), "{by} {kind}: {made:?} for {net}");
        let back = read(&text);
        assert_eq!((count(&back, "geom_join"), count(&back, "opening"), count(&back, "mesh")), (1, 0, 0), "{by} {kind}");
        let again = back.joined_body(kind, first(&back, kind)).unwrap().volume();
        assert!(near(again, net), "{by} {kind}: read back {again} for {net}");

        // the project that wrote the file reads it
        f.import();
        assert_eq!((count(&f.m, "geom_join"), count(&f.m, "mass")), (1, i64::from(by == "mass")), "{by} {kind}");
        assert!(!has_changes(&f.m, &f.key, &f.src).unwrap(), "{by} {kind}: changes after the read");

        // the form is made smaller: the same opening with another body
        if by == "mass" {
            let mut s = f.m.mass(tool.1).unwrap();
            let Form::Cuboid { lo, hi } = s.form else { panic!() };
            s.form = Form::Cuboid { lo, hi: (hi.0 - 0.6, hi.1, hi.2) };
            f.m.update_mass(tool.1, &s).unwrap();
            let net = f.m.joined_body(kind, host.1).unwrap().volume();
            let text = f.save();
            let now = cuts_in(&text, 1.0);
            assert_eq!((now.len(), &now[0].0), (1, &made[0].0), "{by} {kind}");
            assert!(near(whole(&text, &now[0].1) - now[0].2, net), "{by} {kind}: {now:?} for {net}");
            let back = read(&text);
            let form = one(&back, "SELECT id FROM mass");
            assert_eq!(back.mass(form).unwrap().form, s.form, "{by} {kind}");
        }

        f.m.unjoin_geometry((by, tool.1), (kind, host.1)).unwrap();
        let text = f.save();
        assert!(cuts_in(&text, 1.0).is_empty() && !text.contains(FORM_SET) && !text.contains("DDC_CUT"), "{by} {kind}: the opening stays");
        if by != "mass" {
            for t in ["IFCLOCALPLACEMENT(", "IFCCLOSEDSHELL(", "IFCPOLYLOOP("] {
                assert_eq!(text.matches(t).count(), source.matches(t).count(), "{by} {kind}: {t} left behind");
            }
        }
        assert_eq!(count(&read(&text), "geom_join"), 0, "{by} {kind}");
        f.import();
        assert_eq!((count(&f.m, "geom_join"), count(&f.m, "mass")), (0, i64::from(by == "mass")), "{by} {kind}");
    }
}

fn mark_prop(m: &mut Model, host: &(String, i64)) {
    m.set_prop(&host.0, host.1, "note", Some((rusqlite::types::Value::Text("checked".into()), ""))).unwrap();
}

/// A version that knew no cuts read the opening as one of the wall or as a hole of the slab: a save
/// of another edit leaves it in the file.
#[test]
fn a_tagged_opening_read_as_an_opening_is_not_taken_out() {
    for kind in ["wall", "slab"] {
        let mut m = house();
        join(&mut m, "mass", kind);
        let text = export_ifc_with_warnings(&m).unwrap().0;
        let mut f = Fx::new(&format!("foreign-{kind}"), &text.replace("DDC_CUT|", "DDC-CUT|"));
        assert_eq!(count(&f.m, "geom_join"), 0, "{kind}");
        std::fs::write(&f.src, &text).unwrap();
        let hash = ddc_model::source::file::hash_file(&f.src, &|| false).unwrap();
        assert!(f.m.note_source_written(&f.key, &hash).unwrap());
        assert!(!has_changes(&f.m, &f.key, &f.src).unwrap(), "{kind}: the opening counts as a change");
        let host = (kind.to_string(), first(&f.m, kind));
        mark_prop(&mut f.m, &host);
        assert_eq!(cuts_in(&f.save(), 1.0), cuts_in(&text, 1.0), "{kind}");
    }
}

/// The form can no longer be built: the file keeps the opening it has, and the save says so.
#[test]
fn a_cut_that_cannot_be_made_keeps_the_opening_of_the_file() {
    let source = export_ifc_with_warnings(&house()).unwrap().0;
    let mut f = Fx::new("broken", &source);
    let (tool, host) = join(&mut f.m, "mass", "wall");
    let text = f.save();
    f.m.sql().execute("UPDATE mass SET form='{}' WHERE id=?1", [tool.1]).unwrap();
    assert!(f.m.joined_body("wall", host.1).is_err(), "the case breaks nothing");
    mark_prop(&mut f.m, &host);
    let out = f.dir.join("out.ifc");
    let p = patch_file(&f.m, &f.key, &f.src, &out, None).unwrap();
    assert_eq!(cuts_in(&std::fs::read_to_string(&out).unwrap(), 1.0), cuts_in(&text, 1.0));
    assert_eq!(left_out(&p.stats.said()).len(), 1, "{:?}", p.stats.said());
    let held = base_rebase(&f.m, &f.key, &p).unwrap().cuts.unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
}

/// Saved into the source, taken away here, and the file is read again before the next save.
#[test]
fn a_join_taken_away_after_a_save_does_not_come_back() {
    let source = export_ifc_with_warnings(&house()).unwrap().0;
    for (by, kind) in PAIRS {
        let mut f = Fx::new(&format!("again-{by}-{kind}"), &source);
        let (tool, host) = join(&mut f.m, by, kind);
        let text = f.save();
        f.m.unjoin_geometry((by, tool.1), (kind, host.1)).unwrap();
        std::fs::write(&f.src, format!("{text}\n")).unwrap();
        f.import();
        assert_eq!(count(&f.m, "geom_join"), 0, "{by} {kind}");
        assert!(cuts_in(&f.save(), 1.0).is_empty(), "{by} {kind}: the opening stays");
    }
}

/// The text with its site turned by 30 degrees and moved to survey coordinates.
fn moved_site(text: &str) -> String {
    let site = text.lines().find(|l| l.contains("=IFCSITE(")).unwrap();
    // the first piece is the number of the line itself
    let place = site.split(',').skip(1).find(|a| a.starts_with('#')).unwrap();
    let line = text.lines().find(|l| l.starts_with(&format!("{place}=IFCLOCALPLACEMENT("))).unwrap();
    let axis = "#900001=IFCCARTESIANPOINT((451234.567,5412345.678,112.5));\n#900002=IFCDIRECTION((0.,0.,1.));\n\
                #900003=IFCDIRECTION((0.8660254037844387,0.5,0.));\n#900004=IFCAXIS2PLACEMENT3D(#900001,#900002,#900003);\n";
    text.replace(line, &format!("{axis}{place}=IFCLOCALPLACEMENT($,#900004);"))
}

/// Columns (upright and leaning) and beams stand where the moved site puts them, turned with it.
#[test]
fn members_follow_a_site_another_program_moved() {
    let mut m = house();
    let c = m.column(first(&m, "col")).unwrap();
    m.add_column(&ColumnSpec { at: (2.0, 1.0), top_at: Some((3.0, 2.5)), rotation: 0.2, ..c }).unwrap();
    let back = read(&moved_site(&export_ifc_with_warnings(&m).unwrap().0));
    let (cos, sin) = (0.8660254037844387, 0.5);
    let points = |m: &Model, turn: bool| -> Vec<[f64; 3]> {
        let mut out = vec![];
        for (_, _, _, mesh) in m.member_meshes().unwrap() {
            let mut p: Vec<[f64; 3]> = mesh
                .positions
                .iter()
                .map(|p| match turn {
                    true => [451234.567 + p.x * cos - p.y * sin, 5412345.678 + p.x * sin + p.y * cos, p.z + 112.5],
                    false => [p.x, p.y, p.z],
                })
                .collect();
            out.append(&mut p);
        }
        out
    };
    let (want, got) = (points(&m, true), points(&back, false));
    assert_eq!((count(&back, "col"), count(&back, "beam"), got.len()), (2, 1, want.len()));
    for w in &want {
        let d = got.iter().map(|g| (0..3).map(|k| (g[k] - w[k]).abs()).fold(0.0, f64::max)).fold(f64::MAX, f64::min);
        assert!(d < 1e-6, "no corner at {w:?}, the nearest is {d} m away");
    }
}

/// The tag of a cut still fits the body on a site at survey coordinates.
#[test]
fn a_cut_fits_its_tag_on_a_turned_site_far_from_the_origin() {
    let far = moved_site(&export_ifc_with_warnings(&house()).unwrap().0);
    for kind in ["wall", "slab", "col", "beam"] {
        let mut f = Fx::new(&format!("far-{kind}"), &far);
        let host = (kind.to_string(), first(&f.m, kind));
        let bare = f.m.joined_body(kind, host.1).unwrap();
        let (lo, hi) = bare.bbox().unwrap();
        assert!(lo.x > 1e5 || lo.y > 1e5, "{kind}: read near the origin, {lo:?}");
        let level: i64 = f.m.sql().query_row(&format!("SELECT level FROM {kind}"), [], |r| r.get(0)).unwrap();
        let c = (lo + hi) * 0.5;
        let form = Form::Cuboid { lo: (c.x - 0.15, c.y - 0.15, -50.0), hi: (c.x + 0.15, c.y + 0.15, 50.0) };
        let tool = f.m.add_mass(&MassSpec { level, name: "Niche".into(), void: true, inplace: false, form }).unwrap();
        f.m.join_geometry(("mass", tool), (kind, host.1)).unwrap();
        let net = f.m.joined_body(kind, host.1).unwrap().volume();
        assert!(net < bare.volume() - 1e-3, "{kind}: the case cuts nothing");
        let text = f.save();
        let back = read(&text);
        assert_eq!((count(&back, "geom_join"), count(&back, "opening"), count(&back, "mesh")), (1, 0, 0), "{kind}");
        let again = back.joined_body(kind, first(&back, kind)).unwrap().volume();
        assert!(near(again, net), "{kind}: read back {again} for {net}");
        f.import();
        assert!(!has_changes(&f.m, &f.key, &f.src).unwrap(), "{kind}: changes after the read");
    }
}

/// The file loses the opening: the join goes. A join taken away here stays away.
#[test]
fn a_join_follows_the_file_and_an_edit_here() {
    let mut m = house();
    let bare = export_ifc_with_warnings(&m).unwrap().0;
    join(&mut m, "col", "wall");
    let cut = export_ifc_with_warnings(&m).unwrap().0;

    let mut f = Fx::new("follow", &cut);
    assert_eq!(count(&f.m, "geom_join"), 1);
    let (w, c) = (first(&f.m, "wall"), first(&f.m, "col"));
    f.m.unjoin_geometry(("col", c), ("wall", w)).unwrap();
    std::fs::write(&f.src, format!("{cut}\n")).unwrap();
    f.import();
    assert_eq!(count(&f.m, "geom_join"), 0, "a join taken away here came back");

    let mut f = Fx::new("lost", &cut);
    std::fs::write(&f.src, &bare).unwrap();
    f.import();
    assert_eq!(count(&f.m, "geom_join"), 0, "the join stays though the file has no cut");
    assert_eq!((count(&f.m, "wall"), count(&f.m, "col")), (1, 1));
}

#[test]
fn a_property_of_a_void_form_is_not_called_saved() {
    let mut f = Fx::new("form-prop", &export_ifc_with_warnings(&house()).unwrap().0);
    let (tool, _) = join(&mut f.m, "mass", "wall");
    f.save();
    f.m.set_prop("mass", tool.1, "Note", Some((rusqlite::types::Value::Text("keep".into()), ""))).unwrap();
    assert!(has_changes(&f.m, &f.key, &f.src).unwrap(), "the note is not seen");
    let p = patch_file(&f.m, &f.key, &f.src, &f.dir.join("out.ifc"), None).unwrap();
    assert_eq!(p.will_not.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["mass"], "{:?}", p.stats.said());
}

/// Saves over the source, where the file cannot hold everything; the note of the form stays ours.
fn save_without_the_note(f: &mut Fx, form: i64) {
    let out = f.dir.join("out.ifc");
    let p = patch_file(&f.m, &f.key, &f.src, &out, None).unwrap();
    assert!(p.will_not.iter().any(|w| w.0 == "mass"), "the note is not named: {:?}", p.will_not);
    let r = base_rebase(&f.m, &f.key, &p).unwrap();
    std::fs::copy(&out, &f.src).unwrap();
    let hash = ddc_model::source::file::hash_file(&f.src, &|| false).unwrap();
    assert!(f.m.note_source_written(&f.key, &hash).unwrap());
    f.m.apply_source_rebase(&f.key, &r).unwrap();
    let q = "SELECT CAST(b.vals AS TEXT) FROM src_base b JOIN ext_ref e ON e.source=b.source AND e.guid=b.guid WHERE e.kind='mass' AND e.ref=?1";
    let base: String = f.m.sql().query_row(q, [form], |r| r.get(0)).unwrap();
    assert!(!base.contains("p:Note"), "the base claims the file holds the note: {base}");
}

fn note(f: &mut Fx, form: i64) {
    f.m.set_prop("mass", form, "Note", Some((rusqlite::types::Value::Text("keep".into()), ""))).unwrap();
}

#[test]
fn a_property_of_a_void_form_stays_ours_when_the_form_is_first_saved() {
    let mut f = Fx::new("form-prop-new", &export_ifc_with_warnings(&house()).unwrap().0);
    let (tool, _) = join(&mut f.m, "mass", "wall");
    note(&mut f, tool.1);
    save_without_the_note(&mut f, tool.1);
}

#[test]
fn a_property_of_a_void_form_stays_ours_when_the_form_moves() {
    let mut f = Fx::new("form-prop-moved", &export_ifc_with_warnings(&house()).unwrap().0);
    let (tool, _) = join(&mut f.m, "mass", "wall");
    f.save();
    note(&mut f, tool.1);
    let mut s = f.m.mass(tool.1).unwrap();
    let Form::Cuboid { lo, hi } = s.form else { panic!() };
    s.form = Form::Cuboid { lo, hi: (hi.0 - 0.6, hi.1, hi.2) };
    f.m.update_mass(tool.1, &s).unwrap();
    save_without_the_note(&mut f, tool.1);
}
