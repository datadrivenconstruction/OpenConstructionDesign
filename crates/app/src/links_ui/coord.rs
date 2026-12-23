// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The elements of the project and of its linked models as one list for coordination tests.
//! Sources are only read: the host is copied, each link is imported on its own.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use ddc_model::coord::{CoordElem, HOST};
use ddc_model::Model;

use super::derive::body_in_host;

#[derive(Default)]
pub struct Federation {
    pub elems: Vec<CoordElem>,
    /// Source keys that were read ([`HOST`] and link names).
    pub loaded: BTreeSet<String>,
    /// Links that could not be read: (name, reason).
    pub failed: Vec<(String, String)>,
}

/// Reads the project and every link whose source key `wanted` accepts. `levels` (name, elevation)
/// are the host's: an element gets the highest level not above its bottom, whatever its source.
/// `step` gets the name of each source before it is read; false stops.
pub fn federation(
    host: &Model,
    levels: &[(String, f64)],
    wanted: &dyn Fn(&str) -> bool,
    step: &mut dyn FnMut(&str) -> bool,
) -> Result<Federation, String> {
    let mut levels = levels.to_vec();
    levels.sort_by(|a, b| a.1.total_cmp(&b.1));
    let level_of = |z: f64| {
        let at = levels.partition_point(|l| l.1 <= z + 0.05);
        levels.get(at.saturating_sub(1)).map(|l| l.0.clone()).unwrap_or_default()
    };
    let bottom = |b: &ddc_model::links::Body| b.pos.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
    let err = |e: ddc_model::Error| e.to_string();
    let mut out = Federation::default();
    if wanted(HOST) {
        if !step(HOST) {
            return Err(crate::jobs::CANCELLED.into());
        }
        let guids: HashMap<(String, i64), String> = host
            .sql()
            .prepare("SELECT kind, ref, guid FROM ext_ref")
            .and_then(|mut st| st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?.collect())
            .unwrap_or_default();
        let copy = Model::from_bytes(&host.to_bytes().map_err(err)?).map_err(err)?;
        let (items, bodies) = super::clash::host_bodies(copy).map_err(err)?;
        for ((sel, _), body) in items.into_iter().zip(bodies) {
            let (kind, id) = super::load::host_key(sel);
            out.elems.push(CoordElem {
                source: HOST.into(),
                id: guids.get(&(kind.to_string(), id)).cloned().unwrap_or_else(|| format!("{kind}#{id}")),
                kind: kind.into(),
                level: level_of(bottom(&body)),
                system: String::new(),
                body,
            });
        }
        out.loaded.insert(HOST.into());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let mut names = BTreeSet::new();
    for l in host.links().map_err(err)? {
        let name = match names.insert(l.name.clone()) {
            true => l.name.clone(),
            false => format!("{}#{}", l.name, l.id),
        };
        if !wanted(&name) {
            continue;
        }
        if !step(&name) {
            return Err(crate::jobs::CANCELLED.into());
        }
        match super::load::load(Path::new(&l.path), &l.format, None, None, &cancel, &mut |_, _, _| {}) {
            Ok(data) => {
                for e in data.elems.iter().filter(|e| super::bodies::clashes(e.kind)) {
                    let body = body_in_host(&e.body, &l.xf);
                    out.elems.push(CoordElem {
                        source: name.clone(),
                        id: if e.guid.is_empty() { format!("{}#{}", e.kind, e.id) } else { e.guid.clone() },
                        kind: e.kind.into(),
                        level: level_of(bottom(&body)),
                        system: String::new(),
                        body,
                    });
                }
                out.loaded.insert(name);
            }
            Err(super::load::LoadError::NoModule) => out.failed.push((name, "no module for this format".into())),
            Err(super::load::LoadError::Failed(m)) => out.failed.push((name, m)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use ddc_geom::v2;
    use ddc_model::coord::{coord_find, CoordSet, CoordTest};
    use ddc_model::links::Transform;

    use crate::editor::Editor;
    use crate::modify_tools::tests::walls;

    fn export(ed: &Editor, p: &std::path::Path) {
        std::fs::write(p, ddc_io::ifc::export_ifc(&ed.model).unwrap()).unwrap();
    }

    fn drawn(segs: &[((f64, f64), (f64, f64))]) -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, segs);
        ed
    }

    #[test]
    fn three_linked_models_are_checked_and_a_revision_shows_what_is_fixed() {
        let dir = std::env::temp_dir().join(format!("ddc-coord-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let arch = drawn(&[((0.0, 0.0), (10.0, 0.0))]);
        let mut frame = drawn(&[((2.0, -2.0), (2.0, 2.0)), ((6.0, -2.0), (6.0, 2.0))]);
        let mech = drawn(&[((0.0, 1.5), (10.0, 1.5))]);
        let mut host = Editor::new_in_memory().unwrap();
        for (name, ed) in [("arch", &arch), ("frame", &frame), ("mech", &mech)] {
            let p = dir.join(format!("{name}.ifc"));
            export(ed, &p);
            host.model.add_link(&p.to_string_lossy(), "", Transform::default()).unwrap();
        }
        let test = CoordTest {
            name: "frame".into(),
            a: CoordSet { sources: vec!["frame".into()], kinds: vec!["wall".into()] },
            b: CoordSet { sources: vec!["arch".into(), "mech".into()], kinds: vec!["wall".into()] },
            ..CoordTest::default()
        };
        host.model.coord_save_test(&test).unwrap();
        let run = |host: &Editor| {
            let f = super::federation(&host.model, &[], &|s| !s.is_empty(), &mut |_| true).unwrap();
            assert!(f.failed.is_empty(), "{:?}", f.failed);
            let hits = coord_find(&test, &f.elems, &|_, _| true).unwrap();
            host.model.coord_store("frame", hits, &f.loaded).unwrap()
        };
        let first = run(&host);
        assert_eq!((first.new, first.open, first.fixed), (4, 0, 0));
        let gone: i64 = frame.model.sql().query_row("SELECT MAX(id) FROM wall", [], |r| r.get(0)).unwrap();
        frame.model.delete_wall(gone).unwrap();
        export(&frame, &dir.join("frame.ifc"));
        let second = run(&host);
        assert_eq!((second.new, second.open, second.fixed), (0, 2, 2));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
