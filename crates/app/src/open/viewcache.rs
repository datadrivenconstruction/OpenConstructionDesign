// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where view files ([`ddc_render::viewfile`]) are kept: one per content, in the app's own folder,
//! never in the project. Nothing depends on one: missing, damaged, old or unwritable means the
//! scene is composed as always. Trimmed least recently used first, like the import cache.
//!
//! The scene of a view file has no table of pick targets, so the editor does not open from it
//! yet; only the bench does (`DDC_BENCH_VIEW_CACHE`).

use super::cache::plan_eviction;
use crate::editor::Editor;
use ddc_render::viewfile::{self, FileSource, ViewFile};
use ddc_render::Scene;
use std::path::{Path, PathBuf};
use web_time::SystemTime;

/// Cache size cap, bytes.
pub const CAP: u64 = 2 << 30;

pub fn dir() -> Option<PathBuf> {
    if std::env::var_os("DDC_NO_IMPORT_CACHE").is_some() {
        return None;
    }
    Some(crate::project::app_dir()?.join("view_cache"))
}

/// The content and the program that composes it: another version may draw the same model otherwise.
pub fn key(content_hash: u64) -> u64 {
    let mut b = content_hash.to_le_bytes().to_vec();
    b.extend_from_slice(env!("CARGO_PKG_VERSION").as_bytes());
    viewfile::sum64(&b)
}

pub fn path(dir: &Path, key: u64) -> PathBuf {
    dir.join(format!("{key:016x}-f{}.{}", viewfile::FORMAT, viewfile::EXT))
}

/// The cached scene for `key`; a file that does not read is removed.
pub fn load(dir: &Path, key: u64) -> Option<Scene> {
    let p = path(dir, key);
    let src = FileSource::open(&p).ok()?;
    match ViewFile::open(src, Some(key)).and_then(|f| f.load_all()) {
        Ok(s) => {
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) {
                let _ = f.set_modified(ddc_model::wtime::to_std(SystemTime::now()));
            }
            Some(s)
        }
        Err(_) => {
            let _ = std::fs::remove_file(&p);
            None
        }
    }
}

/// Writes the view file of `scene`; `false` when the place cannot be written.
pub fn store(dir: &Path, key: u64, scene: &Scene) -> bool {
    let to = path(dir, key);
    let tmp = to.with_extension(format!("partial{}", std::process::id()));
    let done = std::fs::create_dir_all(dir).is_ok()
        && std::fs::write(&tmp, viewfile::encode(scene, key)).is_ok()
        && std::fs::rename(&tmp, &to).is_ok();
    if done {
        trim(dir, CAP);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

pub fn trim(dir: &Path, cap: u64) {
    let files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == viewfile::EXT))
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            Some((e.path(), md.len(), ddc_model::wtime::modified(&md).ok()?))
        })
        .collect();
    for p in plan_eviction(&files, cap) {
        let _ = std::fs::remove_file(p);
    }
}

/// The 3D scene of the open model: from the cache, otherwise composed and then cached.
pub fn scene(ed: &mut Editor) -> Result<Scene, String> {
    let compose = |ed: &mut Editor| crate::edit3d::scene3d::compose(ed).0;
    let Some(dir) = dir() else { return Ok(compose(ed)) };
    let key = key(ed.model.content_hash().map_err(|e| e.to_string())?);
    if let Some(s) = load(&dir, key) {
        return Ok(s);
    }
    let s = compose(ed);
    store(&dir, key, &s);
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_render::SceneMesh;
    use web_time::Instant;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-viewcache-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn one() -> Scene {
        Scene::new(vec![SceneMesh {
            element: 3,
            tag: 0,
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]],
        }])
    }

    #[test]
    fn viewcache_a_damaged_file_is_dropped_and_written_again() {
        let d = tmp("damaged");
        assert!(load(&d, 5).is_none());
        assert!(store(&d, 5, &one()));
        assert_eq!(load(&d, 5).unwrap().meshes[0].element, 3);
        assert!(load(&d, 6).is_none());
        std::fs::write(path(&d, 5), b"not a view file").unwrap();
        assert!(load(&d, 5).is_none());
        assert!(!path(&d, 5).exists());
        assert!(store(&d, 5, &one()));
        assert!(load(&d, 5).is_some());
    }

    #[test]
    fn viewcache_an_unwritable_place_and_the_cap() {
        let d = tmp("place");
        let file = d.join("taken");
        std::fs::write(&file, b"x").unwrap();
        assert!(!store(&file, 1, &one()));
        assert!(store(&d, 1, &one()) && store(&d, 2, &one()));
        trim(&d, 0);
        assert!(!path(&d, 1).exists() && !path(&d, 2).exists());
        assert!(file.exists(), "only view files are trimmed");
    }

    fn ids(s: &Scene) -> Vec<u32> {
        let mut v: Vec<u32> = s.meshes.iter().map(|m| m.element).collect();
        v.extend(s.instanced.iter().flat_map(|g| g.inst.iter().map(|i| i.element)));
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Times and sizes on real projects of `DDC_VIEW_ELEMENTS` elements, left in `DDC_VIEW_OUT`
    /// for the bench of the application.
    #[test]
    #[ignore = "heavy, release: perf.yml with view_file set"]
    fn view_file_at_scale() {
        use crate::elem::big_model::{count, storey, types, NX, NY};
        let out = std::env::var_os("DDC_VIEW_OUT").map_or_else(|| tmp("scale"), PathBuf::from);
        std::fs::create_dir_all(&out).unwrap();
        let sizes = std::env::var("DDC_VIEW_ELEMENTS").unwrap_or_else(|_| "90000".into());
        let ms = |t: Instant| (t.elapsed().as_secs_f64() * 1e3).round();
        for want in sizes.split(',').filter_map(|s| s.trim().parse::<i64>().ok()) {
            let file = out.join(format!("m{want}.ddc"));
            let mut m = ddc_model::Model::open(":memory:").unwrap();
            let ty = types(&mut m);
            let mut k = 0;
            while count(&m) < want {
                let lv = m.add_level(&format!("L{k}"), f64::from(k) * 3.5).unwrap();
                storey(&mut m, lv, ty, NX, NY);
                k += 1;
            }
            let elements = count(&m);
            m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
            drop(m);

            let t = Instant::now();
            let mut ed = Editor::new_in_memory().unwrap();
            ed.open_project(&file).unwrap();
            let open_ms = ms(t);
            let t = Instant::now();
            let live = crate::edit3d::scene3d::compose(&mut ed).0;
            let compose_ms = ms(t);
            let t = Instant::now();
            let key = key(ed.model.content_hash().unwrap());
            let key_ms = ms(t);
            let t = Instant::now();
            assert!(store(&out, key, &live));
            let write_ms = ms(t);
            let p = path(&out, key);
            let t = Instant::now();
            let vf = ViewFile::open(FileSource::open(&p).unwrap(), Some(key)).unwrap();
            let first = vf.overview().unwrap();
            let first_ms = ms(t);
            let t = Instant::now();
            let full = vf.load_all().unwrap();
            let full_ms = ms(t);
            assert!(!first.meshes.is_empty());
            assert_eq!(ids(&live), ids(&full));
            assert_eq!(live.triangle_count(), full.triangle_count());
            let e = crate::gltf_export::build(&mut ed, "m").unwrap();
            let glb = ddc_io::gltf::write_glb(&e.gltf).unwrap().len();
            println!(
                "VIEWFILE elements={elements} ddc={} glb={glb} view={} open_ms={open_ms} compose_ms={compose_ms} \
                 key_ms={key_ms} write_ms={write_ms} overview_ms={first_ms} full_ms={full_ms} chunks={}",
                std::fs::metadata(&file).unwrap().len(),
                std::fs::metadata(&p).unwrap().len(),
                vf.chunks.len(),
            );
        }
    }
}
