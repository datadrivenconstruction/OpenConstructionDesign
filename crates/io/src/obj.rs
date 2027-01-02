// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! OBJ + MTL: writer (one `g <element key>` per part, `usemtl` per material, MTL colours) and
//! reader (groups, objects, polygons as fans, negative indices, MTL `Kd`/`d`/`Tr`).
//! OBJ has no up axis; the common reading is Y up, so both sides turn Z up <-> Y up by default.

use std::fmt::Write as _;
use std::path::Path;

use crate::job::{Progress, CANCELLED};
use crate::meshx::{MeshSet, Part, Units, GENERIC};

/// Material of parts that have none (written only when needed).
pub const NO_MATERIAL: &str = "ddc_default";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjOptions {
    pub units: Units,
    /// Y up in the file (the model is Z up).
    pub y_up: bool,
}

impl Default for ObjOptions {
    fn default() -> Self {
        ObjOptions {
            units: Units::Metre,
            y_up: true,
        }
    }
}

/// A name usable as one OBJ/MTL token: whitespace becomes `_`, empty becomes `_`.
fn token(s: &str) -> String {
    let t: String = s
        .trim()
        .chars()
        .map(|c| if c.is_whitespace() || c.is_control() { '_' } else { c })
        .collect();
    if t.is_empty() {
        "_".into()
    } else {
        t
    }
}

/// The name of the MTL beside `<stem>.obj`: without spaces, `mtllib` lists names apart by them.
pub fn mtl_name(stem: &str) -> String {
    format!("{}.mtl", token(stem))
}

/// `(obj, mtl)` texts; the OBJ refers to `mtl_name` with `mtllib`.
pub fn write(set: &MeshSet, mtl_name: &str, o: ObjOptions) -> Result<(String, String), String> {
    if set.triangle_count() == 0 {
        return Err("nothing to export: the selection has no triangles".into());
    }
    let k = o.units.per_metre();
    let mut obj = String::with_capacity(set.triangle_count() * 60);
    let mut mtl = String::new();
    let unit = if o.units == Units::Metre { "m" } else { "mm" };
    let up = if o.y_up { "Y" } else { "Z" };
    let _ = writeln!(obj, "# units {unit}, {up} up, {} parts", set.parts.len());
    let _ = writeln!(obj, "mtllib {}", token(mtl_name));
    let names: Vec<String> = set.materials.iter().map(|m| token(&m.name)).collect();
    let mut mats: Vec<(&str, [f32; 4])> = names
        .iter()
        .map(String::as_str)
        .zip(set.materials.iter().map(|m| m.rgba))
        .collect();
    // `usemtl` stays in force across groups, so a part without a material needs one of its own
    if set.parts.iter().any(|p| p.material.is_none()) {
        mats.push((NO_MATERIAL, [0.8, 0.8, 0.8, 1.0]));
    }
    for (n, [r, g, b, a]) in mats {
        let _ = writeln!(mtl, "newmtl {n}\nKa 0 0 0\nKd {r:.6} {g:.6} {b:.6}\nKs 0 0 0\nd {a:.6}\nillum 1\n");
    }
    let mut base = 1usize;
    // one object per element: a name shared by several parts is made unique with the part key,
    // so a reader that merges objects of one name does not fuse them
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for p in &set.parts {
        *seen.entry(token(&p.name)).or_default() += 1;
    }
    for p in &set.parts {
        let nm = token(&p.name);
        let nm = if seen[&nm] > 1 { format!("{nm}_{}", token(&p.key).replace(':', "_")) } else { nm };
        let _ = writeln!(obj, "o {nm}");
        let _ = writeln!(obj, "g {}", token(&p.key));
        let n = p.material.and_then(|m| names.get(m)).map_or(NO_MATERIAL, String::as_str);
        let _ = writeln!(obj, "usemtl {n}");
        for v in &p.positions {
            let [x, y, z] = v.map(|c| c * k);
            if o.y_up {
                let _ = writeln!(obj, "v {x} {z} {}", -y);
            } else {
                let _ = writeln!(obj, "v {x} {y} {z}");
            }
        }
        for t in &p.triangles {
            let [a, b, c] = t.map(|i| i as usize + base);
            let _ = writeln!(obj, "f {a} {b} {c}");
        }
        base += p.positions.len();
    }
    Ok((obj, mtl))
}

/// `obj` with the credit of its open data as a first comment line; unchanged without one.
pub fn credited(obj: String, credit: &str) -> String {
    if credit.is_empty() {
        return obj;
    }
    format!("# {}\n{obj}", credit.replace(['\n', '\r'], " "))
}

/// The name `mtllib` gives in the head of the OBJ at `path`, if there is such a file.
fn mtllib_of(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(4096).read_to_end(&mut head).ok()?;
    String::from_utf8_lossy(&head).lines().find_map(|l| l.strip_prefix("mtllib ")).map(|n| n.trim().to_string())
}

/// The MTL to write beside `obj`: the one the OBJ being replaced names, else the first name no
/// file has, so that another OBJ keeps its materials.
pub fn free_mtl_name(obj: &Path) -> String {
    let stem = obj.file_stem().map_or_else(|| "materials".into(), |n| n.to_string_lossy().into_owned());
    let t = token(&stem);
    let ours = |n: &str| {
        let numbered = n.strip_prefix(t.as_str()).and_then(|r| r.strip_prefix('_')).and_then(|r| r.strip_suffix(".mtl"));
        n == mtl_name(&stem) || numbered.is_some_and(|k| k.parse::<u32>().is_ok())
    };
    if let Some(old) = mtllib_of(obj).filter(|n| ours(n)) {
        // `my_house.obj` beside `my house.obj` may name the same MTL
        let shared = t != stem && mtllib_of(&obj.with_file_name(format!("{t}.obj"))).is_some_and(|n| n.eq_ignore_ascii_case(&old));
        if !shared {
            return old;
        }
    }
    let mut name = mtl_name(&stem);
    let mut k = 1;
    while obj.with_file_name(&name).exists() {
        k += 1;
        name = format!("{t}_{k}.mtl");
    }
    name
}

/// Writes `path`, with the `credit` of its open data, and the MTL next to it ([`free_mtl_name`]).
pub fn write_file(set: &MeshSet, path: &Path, o: ObjOptions, credit: &str) -> Result<(), String> {
    write_named(set, path, &free_mtl_name(path), o, credit)
}

/// [`write_file`] with the MTL name settled beforehand: `path` may be a scratch copy of the destination.
pub fn write_named(set: &MeshSet, path: &Path, mtl_name: &str, o: ObjOptions, credit: &str) -> Result<(), String> {
    let mtl_path = path.with_file_name(mtl_name);
    let (obj, mtl) = write(set, mtl_name, o)?;
    crate::fsutil::replace_durably_bytes(path, credited(obj, credit).as_ref()).map_err(|e| format!("{}: {e}", path.display()))?;
    crate::fsutil::replace_durably_bytes(&mtl_path, mtl.as_ref()).map_err(|e| format!("{}: {e}", mtl_path.display()))
}

/// MTL text into `(name, linear rgba)`.
pub fn parse_mtl(text: &str) -> Vec<(String, [f32; 4])> {
    let mut out: Vec<(String, [f32; 4])> = vec![];
    for line in text.lines() {
        let mut it = line.split_whitespace();
        // num-lint: OBJ file numbers, invariant form by the file format
        let num = |s: Option<&str>| s.and_then(|x| x.parse::<f32>().ok()).filter(|x| x.is_finite());
        match it.next() {
            Some("newmtl") => out.push((it.collect::<Vec<_>>().join(" "), [0.8, 0.8, 0.8, 1.0])),
            Some("Kd") => {
                if let (Some(m), Some(r)) = (out.last_mut(), num(it.next())) {
                    let g = num(it.next()).unwrap_or(r);
                    let b = num(it.next()).unwrap_or(r);
                    m.1[0] = r.clamp(0.0, 1.0);
                    m.1[1] = g.clamp(0.0, 1.0);
                    m.1[2] = b.clamp(0.0, 1.0);
                }
            }
            Some("d") => {
                if let (Some(m), Some(a)) = (out.last_mut(), num(it.next())) {
                    m.1[3] = a.clamp(0.0, 1.0);
                }
            }
            Some("Tr") => {
                if let (Some(m), Some(t)) = (out.last_mut(), num(it.next())) {
                    m.1[3] = (1.0 - t).clamp(0.0, 1.0);
                }
            }
            _ => {}
        }
    }
    out
}

struct Reader<'a> {
    name: &'a str,
    set: MeshSet,
    /// all `v` lines, file units
    verts: Vec<[f64; 3]>,
    /// global vertex -> (part serial, local index); the serial spares a reset per group
    local: Vec<(u32, u32)>,
    serial: u32,
    part: Option<Part>,
    group: String,
    object: String,
    material: Option<usize>,
    groups_seen: std::collections::HashMap<String, usize>,
}

impl Reader<'_> {
    fn flush(&mut self) {
        if let Some(p) = self.part.take() {
            if !p.triangles.is_empty() {
                self.set.parts.push(p);
            }
        }
        self.serial += 1;
    }

    fn start(&mut self) {
        self.flush();
        let n = self.groups_seen.entry(self.group.clone()).or_insert(0);
        *n += 1;
        let key = if *n == 1 {
            self.group.clone()
        } else {
            format!("{}#{}", self.group, n)
        };
        self.part = Some(Part {
            key,
            name: if self.object.is_empty() { self.group.clone() } else { self.object.clone() },
            category: GENERIC.into(),
            material: self.material,
            ..Default::default()
        });
    }

    fn index(&self, s: &str, ln: usize) -> Result<usize, String> {
        let v = s.split('/').next().unwrap_or("");
        let i: i64 = v
            .parse()
            .map_err(|_| format!("{}: line {ln}: bad face index `{s}`", self.name))?;
        let n = self.verts.len() as i64;
        let k = if i > 0 { i - 1 } else { n + i };
        if i == 0 || k < 0 || k >= n {
            return Err(format!(
                "{}: line {ln}: face index {i} is outside the {n} vertices read so far",
                self.name
            ));
        }
        Ok(k as usize)
    }

    fn corner(&mut self, g: usize, scale: f64, y_up: bool) -> u32 {
        if self.local.len() < self.verts.len() {
            self.local.resize(self.verts.len(), (u32::MAX, 0));
        }
        let p = self.part.as_mut().expect("part started before faces");
        if self.local[g].0 != self.serial {
            let [x, y, z] = self.verts[g].map(|c| c * scale);
            p.positions.push(if y_up { [x, -z, y] } else { [x, y, z] });
            self.local[g] = (self.serial, (p.positions.len() - 1) as u32);
        }
        self.local[g].1
    }
}

/// Reads OBJ text. `mtl` resolves an `mtllib` name to its text (None: not found, warned).
pub fn read_str(
    text: &str,
    name: &str,
    o: ObjOptions,
    mtl: &mut dyn FnMut(&str) -> Option<String>,
    progress: Option<&Progress>,
) -> Result<(MeshSet, Vec<String>), String> {
    let scale = 1.0 / o.units.per_metre();
    let stem = Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let mut r = Reader {
        name,
        set: MeshSet::default(),
        verts: vec![],
        local: vec![],
        serial: 0,
        part: None,
        group: stem,
        object: String::new(),
        material: None,
        groups_seen: Default::default(),
    };
    let mut warns = vec![];
    let mut lib: Vec<(String, [f32; 4])> = vec![];
    let mut skipped_lines = 0usize;
    if let Some(p) = progress {
        p.phase("job.stage.parse", 0.1, 0.8);
        p.set_bytes(true);
        p.set_total(text.len() as u64);
    }
    let mut at = 0usize;
    for (i, raw) in text.lines().enumerate() {
        let ln = i + 1;
        at += raw.len() + 1;
        if ln % 50_000 == 0 {
            if progress.is_some_and(|p| p.is_cancelled()) {
                return Err(CANCELLED.into());
            }
            if let Some(p) = progress {
                p.set(at as u64);
            }
        }
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let v: Vec<f64> = it.take(3).map(str::parse).collect::<Result<_, _>>().map_err(|_| {
                    format!("{name}: line {ln}: bad vertex `{line}`")
                })?;
                if v.len() != 3 || v.iter().any(|x| !x.is_finite()) {
                    return Err(format!("{name}: line {ln}: a vertex needs three finite numbers"));
                }
                r.verts.push([v[0], v[1], v[2]]);
            }
            Some("f") => {
                let ix: Vec<usize> = it.map(|s| r.index(s, ln)).collect::<Result<_, _>>()?;
                if ix.len() < 3 {
                    return Err(format!("{name}: line {ln}: a face needs three corners"));
                }
                if r.part.is_none() {
                    r.start();
                }
                let c: Vec<u32> = ix.iter().map(|&g| r.corner(g, scale, o.y_up)).collect();
                let p = r.part.as_mut().expect("started");
                for k in 1..c.len() - 1 {
                    let t = [c[0], c[k], c[k + 1]];
                    if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                        p.triangles.push(t);
                    }
                }
            }
            Some("g") => {
                let g = it.collect::<Vec<_>>().join(" ");
                r.group = if g.is_empty() { "default".into() } else { g };
                r.start();
            }
            Some("o") => {
                r.object = it.collect::<Vec<_>>().join(" ");
                r.start();
            }
            Some("usemtl") => {
                let m = it.collect::<Vec<_>>().join(" ");
                let rgba = lib.iter().find(|x| x.0 == m).map(|x| x.1);
                if rgba.is_none() {
                    warns.push(format!("material `{m}` is not in the material library"));
                }
                let idx = r.set.material(&m, rgba.unwrap_or([0.8, 0.8, 0.8, 1.0]));
                r.material = Some(idx);
                let has_faces = r.part.as_ref().is_some_and(|p| !p.triangles.is_empty());
                if has_faces {
                    r.start();
                } else if let Some(p) = r.part.as_mut() {
                    p.material = Some(idx);
                }
            }
            Some("mtllib") => {
                // other programs write one file name with spaces in it
                let whole = line["mtllib".len()..].trim();
                match mtl(whole) {
                    Some(t) => lib.extend(parse_mtl(&t)),
                    None => {
                        for f in it {
                            match mtl(f) {
                                Some(t) => lib.extend(parse_mtl(&t)),
                                None => warns.push(format!("material library `{f}` not found")),
                            }
                        }
                    }
                }
            }
            Some("vt" | "vn" | "vp" | "s" | "l" | "p") | None => {}
            Some(_) => skipped_lines += 1,
        }
    }
    r.flush();
    if skipped_lines > 0 {
        warns.push(format!("{skipped_lines} line(s) with unsupported statements skipped"));
    }
    if r.set.parts.is_empty() {
        return Err(format!("{name}: the file has no faces"));
    }
    Ok((r.set, warns))
}

/// The units and up axis an OBJ written here states in its first comments.
fn declared(text: &str) -> Option<ObjOptions> {
    text.lines().take(4).find_map(|l| {
        let (unit, rest) = l.strip_prefix("# units ")?.split_once(", ")?;
        let units = Units::parse(unit)?;
        let y_up = match rest.split_once(" up, ")?.0 {
            "Y" => true,
            "Z" => false,
            _ => return None,
        };
        Some(ObjOptions { units, y_up })
    })
}

pub fn read_file(path: &Path, o: ObjOptions, progress: Option<&Progress>) -> Result<(MeshSet, Vec<String>), String> {
    read_with(path, o, false, progress).map(|r| (r.0, r.1))
}

/// [`read_file`] that lets the file's own note of its units win over `o`; true when it had one.
pub(crate) fn read_noted(path: &Path, o: ObjOptions, progress: Option<&Progress>) -> Result<(MeshSet, Vec<String>, bool), String> {
    read_with(path, o, true, progress)
}

fn read_with(path: &Path, o: ObjOptions, noted: bool, progress: Option<&Progress>) -> Result<(MeshSet, Vec<String>, bool), String> {
    if let Some(p) = progress {
        p.phase("job.stage.read", 0.0, 0.1);
    }
    let b = ddc_model::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&b);
    let said = if noted { declared(&text) } else { None };
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut mtl = |f: &str| -> Option<String> {
        let p = Path::new(f);
        if p.is_absolute() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return None;
        }
        ddc_model::fs::read(dir.join(p)).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    let (set, warns) = read_str(&text, &path.display().to_string(), said.unwrap_or(o), &mut mtl, progress)?;
    Ok((set, warns, said.is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshx::tests::two_cubes;

    fn round(o: ObjOptions) {
        let s = two_cubes();
        let (obj, mtl) = write(&s, "two.mtl", o).unwrap();
        assert!(obj.contains("g wall:1") && obj.contains("usemtl red"));
        let (back, w) = read_str(&obj, "two.obj", o, &mut |f| (f == "two.mtl").then(|| mtl.clone()), None).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(back.triangle_count(), s.triangle_count());
        assert_eq!(back.parts.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(), ["wall:1", "mesh:2"]);
        let (a, b) = (back.bbox().unwrap(), s.bbox().unwrap());
        for k in 0..3 {
            assert!((a.0[k] - b.0[k]).abs() < 1e-9 && (a.1[k] - b.1[k]).abs() < 1e-9);
        }
        let red = back.parts[0].material.unwrap();
        assert_eq!(back.materials[red].rgba, [1.0, 0.0, 0.0, 1.0]);
        let other = back.parts[1].material.unwrap();
        assert_eq!(back.materials[other].name, NO_MATERIAL);
    }

    #[test]
    fn round_trip_keeps_groups_materials_and_box() {
        round(ObjOptions::default());
        round(ObjOptions { units: Units::Millimetre, y_up: false });
    }

    #[test]
    fn y_up_file_turns_to_z_up() {
        let t = "v 0 0 0\nv 1 0 0\nv 0 5 0\nf 1 2 3\n";
        let (s, _) = read_str(t, "a.obj", ObjOptions::default(), &mut |_| None, None).unwrap();
        assert_eq!(s.bbox().unwrap().1, [1.0, 0.0, 5.0]);
    }

    #[test]
    fn quads_negative_indices_and_slashes() {
        let t = "o box\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nf -4/1 -3/1 -2/1 -1/1\nf 1//1 2//1 3//1\n";
        let (s, _) = read_str(t, "q.obj", ObjOptions { units: Units::Metre, y_up: false }, &mut |_| None, None).unwrap();
        assert_eq!(s.triangle_count(), 3);
        assert_eq!(s.parts[0].name, "box");
        assert_eq!(s.parts[0].positions.len(), 4);
    }

    #[test]
    fn errors_name_the_line() {
        let e = read_str("v 0 0 0\nf 1 2 3\n", "e.obj", ObjOptions::default(), &mut |_| None, None).unwrap_err();
        assert!(e.contains("line 2") && e.contains("outside"), "{e}");
        let e = read_str("v 0 x 0\n", "e.obj", ObjOptions::default(), &mut |_| None, None).unwrap_err();
        assert!(e.contains("line 1"), "{e}");
        let e = read_str("# empty\n", "e.obj", ObjOptions::default(), &mut |_| None, None).unwrap_err();
        assert!(e.contains("no faces"), "{e}");
        let (_, w) = read_str("mtllib gone.mtl\nusemtl x\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", "w.obj", ObjOptions::default(), &mut |_| None, None).unwrap();
        assert_eq!(w.len(), 2, "{w:?}");
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-obj-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn two_names_alike_keep_their_materials_and_an_export_again_adds_no_file() {
        for spaced_first in [true, false] {
            let dir = scratch(if spaced_first { "alike-a" } else { "alike-b" });
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (a, b) = (dir.join("my house.obj"), dir.join("my_house.obj"));
            let (first, second) = if spaced_first { (&a, &b) } else { (&b, &a) };
            let red = two_cubes();
            let mut green = two_cubes();
            for m in &mut green.materials {
                m.rgba = [0.0, 1.0, 0.0, 1.0];
            }
            for _ in 0..3 {
                write_file(&red, first, ObjOptions::default(), "").unwrap();
                write_file(&green, second, ObjOptions::default(), "").unwrap();
            }
            for (p, rgba) in [(first, [1.0, 0.0, 0.0, 1.0]), (second, [0.0, 1.0, 0.0, 1.0])] {
                let (back, w) = read_file(p, ObjOptions::default(), None).unwrap();
                assert!(w.is_empty(), "{w:?}");
                assert_eq!(back.materials[back.parts[0].material.unwrap()].rgba, rgba, "{p:?}");
            }
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4, "two OBJ and two MTL");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_name_with_spaces_keeps_the_materials() {
        let dir = scratch("spaces");
        let p = dir.join("my house.obj");
        write_file(&two_cubes(), &p, ObjOptions::default(), "").unwrap();
        let (back, w) = read_file(&p, ObjOptions::default(), None).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(back.materials[back.parts[0].material.unwrap()].rgba, [1.0, 0.0, 0.0, 1.0]);
        // one name with spaces, as other programs write it
        std::fs::write(dir.join("two words.mtl"), "newmtl g\nKd 0 1 0\n").unwrap();
        std::fs::write(dir.join("a.obj"), "mtllib two words.mtl\nusemtl g\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        let (back, w) = read_file(&dir.join("a.obj"), ObjOptions::default(), None).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(back.materials[0].rgba, [0.0, 1.0, 0.0, 1.0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Our own STL and OBJ say their units: a small part in mm and a large site in m keep their
    /// size whatever the guess by extent would say.
    #[test]
    fn a_file_written_here_is_read_back_at_its_own_units() {
        let dir = scratch("units");
        for (k, units) in [(0.05, Units::Millimetre), (400.0, Units::Metre)] {
            let mut s = two_cubes();
            for p in &mut s.parts {
                for v in &mut p.positions {
                    *v = v.map(|c| c * k);
                }
            }
            let want = s.bbox().unwrap().1;
            let (stl, obj) = (dir.join("a.stl"), dir.join("a.obj"));
            crate::stl::write_file(&s, units, &stl).unwrap();
            write_file(&s, &obj, ObjOptions { units, y_up: true }, "Open data").unwrap();
            for p in [stl, obj] {
                let (back, _) = crate::meshx::read_file(&p, None).unwrap();
                let got = back.bbox().unwrap().1;
                assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-4 * k.max(1.0)), "{p:?} {got:?} {want:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
