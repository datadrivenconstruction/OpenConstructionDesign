// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Finds the files of the pictures a drawing places: next to the drawing, or below its folder
//! by the relative path the drawing names. A path to anywhere else is never opened.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::Underlay;
use crate::dxf::annot::file_name;

/// Largest picture file, and all files of one drawing together, bytes.
const MAX_FILE: u64 = 64 << 20;
const MAX_ALL: u64 = 256 << 20;

/// Places under `dir` where a picture stored as `path` may be.
fn places(dir: &Path, path: &str) -> Vec<PathBuf> {
    let path = path.trim().replace('\\', "/");
    let inside = |p: &str| {
        let parts: Vec<&str> = p.split('/').filter(|c| !matches!(*c, "" | ".")).collect();
        let plain = |c: &&str| {
            let mut it = Path::new(*c).components();
            !c.contains(':') && matches!((it.next(), it.next()), (Some(Component::Normal(_)), None))
        };
        (!parts.is_empty() && parts.iter().all(plain)).then(|| dir.join(parts.iter().collect::<PathBuf>()))
    };
    let mut out = vec![];
    if !path.starts_with('/') {
        out.extend(inside(&path));
    }
    out.extend(inside(file_name(&path)).filter(|p| !out.contains(p)));
    out
}

fn read(p: &Path, left: u64) -> Option<Vec<u8>> {
    if !std::fs::metadata(p).ok()?.is_file() {
        return None;
    }
    let max = MAX_FILE.min(left);
    let mut v = vec![];
    std::fs::File::open(p).ok()?.take(max + 1).read_to_end(&mut v).ok()?;
    let known = v.starts_with(&[0xFF, 0xD8, 0xFF]) || v.starts_with(b"\x89PNG\r\n\x1a\n");
    (known && v.len() as u64 <= max).then_some(v)
}

impl Underlay {
    /// Reads the picture files beside the drawing in folder `dir`; `usable` tells whether a file
    /// can be shown. A picture found replaces its file name on the sheet; the others stay a frame
    /// with the name and are named in `unknown`.
    pub fn load_images(&mut self, dir: Option<&Path>, usable: &dyn Fn(&[u8]) -> bool) {
        let n = self.images.len();
        if n == 0 {
            return;
        }
        if let Some(c) = self.unknown.get_mut("IMAGE") {
            *c = c.saturating_sub(n);
        }
        self.unknown.retain(|_, c| *c > 0);
        let mut files: HashMap<String, Option<Arc<Vec<u8>>>> = HashMap::new();
        let mut left = MAX_ALL;
        for i in &mut self.images {
            let found = files.entry(i.path.clone()).or_insert_with(|| {
                let v = places(dir?, &i.path).iter().find_map(|p| read(p, left)).filter(|v| usable(v))?;
                left -= v.len() as u64;
                Some(Arc::new(v))
            });
            let name = file_name(&i.path);
            if let Some(f) = found {
                i.data = f.clone();
                let (at, layer) = (i.corners[0], &i.layer);
                let near = |p: (f64, f64)| (p.0 - at.0).abs() < 1e-9 && (p.1 - at.1).abs() < 1e-9;
                self.texts.retain(|t| !(t.text == name && t.layer == *layer && near(t.pos)));
            } else {
                let key = if name.is_empty() { "IMAGE".into() } else { format!("IMAGE ({name})") };
                *self.unknown.entry(key).or_default() += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_places_below_the_drawing() {
        let d = Path::new("base");
        let at = |p: &str| places(d, p);
        assert_eq!(at("img\\a.png"), vec![d.join("img").join("a.png"), d.join("a.png")]);
        assert_eq!(at("./a.png"), vec![d.join("a.png")]);
        for p in ["C:\\x\\a.png", "/etc/a.png", "\\\\host\\share\\a.png", "..\\..\\a.png"] {
            assert_eq!(at(p), vec![d.join("a.png")], "{p}");
        }
        for p in ["", "..", "a/..", "x:y", "C:"] {
            assert!(at(p).is_empty(), "{p}: {:?}", at(p));
        }
    }
}
