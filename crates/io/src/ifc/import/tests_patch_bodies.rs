// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edits of an imported project that change the body of an element but not its own row.
use super::*;
use ddc_model::{
    ColumnSpec, Form, LayerSpec, MassSpec, MemberShape, Model, OpeningSpec, RoofKind, RoofSpec, SlabSpec, WallSpec,
};

fn wall(m: &mut Model, level: i64, ty: i64, a: (f64, f64), b: (f64, f64)) -> i64 {
    m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None }).unwrap()
}

fn volume(p: &[[f64; 3]], t: impl Iterator<Item = [u32; 3]>) -> f64 {
    let v = |i: u32| p[i as usize];
    t.map(|t| {
        let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
        (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
    })
    .sum::<f64>()
    .abs()
}

/// Body of the product `guid` in the file, openings not taken out, and the number of its openings.
fn in_file(text: &str, guid: &str) -> String {
    let f = StepFile::parse_tolerant(text.as_bytes()).unwrap();
    let mut rd = Rd { f: &f, scale: 1.0, angle: 1.0, frames: HashMap::new(), maps: HashMap::new(), fine: Default::default() };
    let Some((id, _)) = f.iter().find(|(i, t)| !t.starts_with("IFCREL") && f.get(*i).is_some_and(|e| Rd::arg(e, 0).as_str() == Some(guid)))
    else {
        return "absent".into();
    };
    let voids = f
        .iter()
        .filter(|(i, t)| *t == "IFCRELVOIDSELEMENT" && f.get(*i).is_some_and(|e| Rd::arg(e, 4).as_ref() == Some(id)))
        .count();
    let mut parts = vec![id];
    for (i, t) in f.iter() {
        if t == "IFCRELAGGREGATES" && f.get(i).is_some_and(|e| Rd::arg(e, 4).as_ref() == Some(id)) {
            parts.extend(Rd::refs(f.get(i).unwrap(), 5));
        }
    }
    let sum: f64 =
        parts.iter().filter_map(|p| product_mesh(&mut rd, f.get(*p)?).ok()).map(|(m, _)| volume(&m.p, m.t.iter().copied())).sum();
    format!("{sum:.4}/{voids} openings")
}

/// Net volume of the element in a project made from the file.
fn read_back(text: &str, guid: &str) -> String {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, text.as_bytes()).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    net(&m, &key, guid)
}

fn net(m: &Model, key: &str, guid: &str) -> String {
    match m.element_by_guid(key, guid).unwrap() {
        None => "absent".into(),
        Some((k, id)) if k == "mesh" => {
            let x = m.imported_meshes(None).unwrap().into_iter().find(|x| x.id == id).unwrap();
            let p: Vec<[f64; 3]> = x.mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
            format!("mesh {:.4}", volume(&p, x.mesh.triangles.iter().copied()))
        }
        Some((k, id)) => m.joined_body(&k, id).map_or_else(|e| format!("{k}: {e}"), |b| format!("{k} {:.4}", b.volume())),
    }
}

#[test]
fn joined_bodies_reach_the_file() {
    let dir = std::env::temp_dir().join(format!("ddc-joined-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let lay = |t: f64| [LayerSpec { material: "concrete".into(), thickness: t }];
    let wt = m.add_wall_type("W", &lay(0.3)).unwrap();
    let st = m.add_slab_type("S", &lay(0.2)).unwrap();
    let ct = m.add_member_type("C", &MemberShape::Rect { b: 0.4, h: 0.4 }, "concrete").unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let w = wall(&mut m, l, wt, (0.0, 3.0), (10.0, 3.0));
    let s = m.add_slab(&SlabSpec { level: l, slab_type: st, offset: 0.0, outer: ring.clone(), holes: vec![] }).unwrap();
    let r = m
        .add_roof(&RoofSpec {
            level: l,
            slab_type: st,
            offset: 5.0,
            overhang: 0.3,
            fascia: 0.0,
            kind: RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None },
        })
        .unwrap();
    let c = m
        .add_column(&ColumnSpec {
            level: l,
            top_level: None,
            member_type: ct,
            structural: true,
            at: (5.0, 3.0),
            base_offset: -0.5,
            top_offset: 8.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    let _ = (w, s, r, c);
    let (text, _) = crate::ifc::export_ifc_with(&m, &Default::default()).unwrap();
    let src = dir.join("a.ifc");
    std::fs::write(&src, &text).unwrap();

    let hole = |m: &mut Model, l: i64, z0: f64, z1: f64| {
        m.add_mass(&MassSpec {
            level: l,
            name: "Hole".into(),
            void: true,
            inplace: false,
            form: Form::Cuboid { lo: (2.0, 2.0, z0), hi: (3.0, 4.0, z1) },
        })
        .unwrap()
    };
    let mut out = vec!["edit | element | here before | here now | in the source file | full export | written back | full export read | written back read".to_string()];
    for (edit, kind) in [
        ("void form joined", "wall"),
        ("void form joined", "slab"),
        ("void form joined", "roof"),
        ("void form joined", "col"),
        ("column joined", "wall"),
        ("column joined", "slab"),
        ("column joined", "roof"),
        ("wall joined", "slab"),
        ("opening added", "wall"),
        ("wall added at its corner", "wall"),
        ("wall added into its middle", "wall"),
        ("void form and own field", "wall"),
    ] {
        let mut b = Model::open(":memory:").unwrap();
        import_ifc_file(&mut b, &src).unwrap();
        let key = b.sources().unwrap().remove(0).source;
        let row = |b: &Model, k: &str| -> (String, i64) {
            b.sql().query_row("SELECT guid, ref FROM ext_ref WHERE kind=?1", [k], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or_default()
        };
        let (guid, id) = row(&b, kind);
        if guid.is_empty() {
            out.push(format!("{edit} | {kind} | not read natively"));
            continue;
        }
        let lv: i64 = b.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
        let ty: i64 = b.sql().query_row("SELECT id FROM wall_type", [], |r| r.get(0)).unwrap();
        let before = net(&b, &key, &guid);
        let done = match edit {
            "column joined" | "wall joined" => {
                let k = if edit == "wall joined" { "wall" } else { "col" };
                let o = row(&b, k).1;
                b.join_geometry((k, o), (kind, id))
            }
            "opening added" => {
                let o = OpeningSpec { along: 1.0, width: 1.0, sill: 0.5, height: 1.0, kind: "window".into() };
                b.add_opening(id, &o).map(|_| ())
            }
            "wall added at its corner" => {
                wall(&mut b, lv, ty, (0.0, 3.0), (0.0, 6.0));
                Ok(())
            }
            "wall added into its middle" => {
                wall(&mut b, lv, ty, (7.0, 3.0), (7.0, 6.0));
                Ok(())
            }
            _ => {
                let h = match kind {
                    "roof" => hole(&mut b, lv, 4.0, 9.0),
                    _ => hole(&mut b, lv, -1.0, 2.0),
                };
                if edit.ends_with("own field") {
                    b.sql().execute("UPDATE wall SET height=3.5 WHERE id=?1", [id]).unwrap();
                }
                b.join_geometry(("mass", h), (kind, id))
            }
        };
        if let Err(e) = done {
            out.push(format!("{edit} | {kind} | refused: {e}"));
            continue;
        }
        let now = net(&b, &key, &guid);
        let full = crate::ifc::export_ifc_with(&b, &Default::default()).unwrap().0;
        let to = dir.join("out.ifc");
        let (back, back_read) = match crate::ifc::patch::patch_file(&b, &key, &src, &to, None) {
            Ok(p) => {
                let t = std::fs::read_to_string(&to).unwrap();
                (format!("{}{}", in_file(&t, &guid), if p.no_changes { " (no changes seen)" } else { "" }), read_back(&t, &guid))
            }
            Err(e) => (format!("refused: {e:?}"), String::new()),
        };
        out.push(format!(
            "{edit} | {kind} | {before} | {now} | {} | {} | {back} | {} | {back_read}",
            in_file(&text, &guid),
            in_file(&full, &guid),
            read_back(&full, &guid)
        ));
    }
    let _ = std::fs::remove_dir_all(&dir);
    panic!("TABLE\n{}\nEND", out.join("\n"));
}
