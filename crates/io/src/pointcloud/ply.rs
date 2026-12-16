// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! PLY vertices (ascii, binary little and big endian); faces and other elements are ignored.
use super::{Builder, Cloud, Progress, CANCELLED};

#[derive(Clone, Copy, PartialEq)]
enum Enc {
    Ascii,
    Le,
    Be,
}

#[derive(Clone, Copy)]
enum Ty {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Ty {
    fn parse(s: &str) -> Option<Ty> {
        Some(match s {
            "char" | "int8" => Ty::I8,
            "uchar" | "uint8" => Ty::U8,
            "short" | "int16" => Ty::I16,
            "ushort" | "uint16" => Ty::U16,
            "int" | "int32" => Ty::I32,
            "uint" | "uint32" => Ty::U32,
            "float" | "float32" => Ty::F32,
            "double" | "float64" => Ty::F64,
            _ => return None,
        })
    }
    fn size(self) -> usize {
        match self {
            Ty::I8 | Ty::U8 => 1,
            Ty::I16 | Ty::U16 => 2,
            Ty::I32 | Ty::U32 | Ty::F32 => 4,
            Ty::F64 => 8,
        }
    }
    fn get(self, b: &[u8], enc: Enc) -> f64 {
        macro_rules! num {
            ($t:ty) => {{
                let a = b[..std::mem::size_of::<$t>()].try_into().unwrap();
                (if enc == Enc::Be {
                    <$t>::from_be_bytes(a)
                } else {
                    <$t>::from_le_bytes(a)
                }) as f64
            }};
        }
        match self {
            Ty::I8 => b[0] as i8 as f64,
            Ty::U8 => b[0] as f64,
            Ty::I16 => num!(i16),
            Ty::U16 => num!(u16),
            Ty::I32 => num!(i32),
            Ty::U32 => num!(u32),
            Ty::F32 => num!(f32),
            Ty::F64 => num!(f64),
        }
    }
    fn is_float(self) -> bool {
        matches!(self, Ty::F32 | Ty::F64)
    }
}

struct Prop {
    name: String,
    ty: Ty,
    /// List property: (count type, item type).
    list: Option<(Ty, Ty)>,
}

struct Elem {
    name: String,
    count: usize,
    props: Vec<Prop>,
}

pub(super) fn read(data: &[u8], prog: &mut dyn Progress) -> Result<Cloud, String> {
    let (enc, elems, body) = header(data)?;
    let mut at = body;
    let mut lines = if enc == Enc::Ascii {
        Some(
            std::str::from_utf8(&data[body..])
                .map_err(|_| "PLY: ascii body is not text")?
                .lines(),
        )
    } else {
        None
    };
    for e in &elems {
        if e.name != "vertex" {
            // skip an element that comes before the vertices
            match lines.as_mut() {
                Some(l) => {
                    for _ in 0..e.count {
                        l.next();
                    }
                }
                None => {
                    for _ in 0..e.count {
                        at = skip_bin(data, at, e, enc)?;
                    }
                }
            }
            continue;
        }
        let find = |names: &[&str]| {
            e.props
                .iter()
                .position(|p| names.contains(&p.name.as_str()))
        };
        let (Some(ix), Some(iy), Some(iz)) = (find(&["x"]), find(&["y"]), find(&["z"])) else {
            return Err("PLY: vertex has no x y z".into());
        };
        let rgb = (
            find(&["red", "r", "diffuse_red"]),
            find(&["green", "g", "diffuse_green"]),
            find(&["blue", "b", "diffuse_blue"]),
        );
        let rgb = match rgb {
            (Some(r), Some(g), Some(b)) => Some([r, g, b]),
            _ => None,
        };
        let ii = find(&[
            "intensity",
            "scalar_intensity",
            "scalar_Intensity",
            "reflectance",
        ]);
        if e.props.iter().any(|p| p.list.is_some()) && enc != Enc::Ascii {
            return Err("PLY: list property in vertex".into());
        }
        let offs: Vec<usize> = e
            .props
            .iter()
            .scan(0usize, |o, p| {
                let v = *o;
                *o += p.ty.size();
                Some(v)
            })
            .collect();
        let stride: usize = e.props.iter().map(|p| p.ty.size()).sum();
        let mut b = Builder::with_capacity(e.count);
        let mut row = vec![0f64; e.props.len()];
        let total = e.count as u64;
        for k in 0..e.count {
            if k % 65536 == 0 && !prog.tick(k as u64, total) {
                return Err(CANCELLED.into());
            }
            match lines.as_mut() {
                Some(l) => {
                    let line = l.next().ok_or("PLY: fewer vertices than declared")?;
                    let mut it = line.split_whitespace();
                    for v in row.iter_mut() {
                        *v = it
                            .next()
                            .and_then(|s| s.parse().ok())
                            .ok_or("PLY: bad vertex line")?;
                    }
                }
                None => {
                    let rec = data
                        .get(at..at + stride)
                        .ok_or("PLY: file ends inside the vertices")?;
                    for (j, p) in e.props.iter().enumerate() {
                        row[j] = p.ty.get(&rec[offs[j]..], enc);
                    }
                    at += stride;
                }
            }
            let col = rgb.map(|c| c.map(|j| color8(row[j], e.props[j].ty)));
            let inten = ii.map(|j| intensity16(row[j], e.props[j].ty));
            b.push([row[ix], row[iy], row[iz]], col, inten);
        }
        prog.tick(total, total);
        return Ok(b.finish());
    }
    Err("PLY: no vertex element".into())
}

fn color8(v: f64, ty: Ty) -> u8 {
    match ty {
        _ if ty.is_float() => (v.clamp(0.0, 1.0) * 255.0).round() as u8,
        Ty::U16 => (v / 257.0).round().clamp(0.0, 255.0) as u8,
        _ => v.clamp(0.0, 255.0) as u8,
    }
}

fn intensity16(v: f64, ty: Ty) -> u16 {
    let u = match ty {
        _ if ty.is_float() => {
            if v <= 1.0 {
                v
            } else {
                v / 65535.0
            }
        }
        Ty::U8 | Ty::I8 => v / 255.0,
        _ => v / 65535.0,
    };
    (u.clamp(0.0, 1.0) * 65535.0).round() as u16
}

fn skip_bin(data: &[u8], mut at: usize, e: &Elem, enc: Enc) -> Result<usize, String> {
    for p in &e.props {
        match p.list {
            None => at += p.ty.size(),
            Some((ct, it)) => {
                let b = data.get(at..at + ct.size()).ok_or("PLY: truncated")?;
                let n = ct.get(b, enc) as usize;
                at += ct.size() + n * it.size();
            }
        }
    }
    if at > data.len() {
        return Err("PLY: truncated".into());
    }
    Ok(at)
}

fn header(data: &[u8]) -> Result<(Enc, Vec<Elem>, usize), String> {
    if !data.starts_with(b"ply") {
        return Err("PLY: missing 'ply' signature".into());
    }
    let end = find(data, b"end_header").ok_or("PLY: no end_header")?;
    let mut body = end + b"end_header".len();
    if data.get(body) == Some(&b'\r') {
        body += 1;
    }
    if data.get(body) == Some(&b'\n') {
        body += 1;
    }
    let head = std::str::from_utf8(&data[..end]).map_err(|_| "PLY: header is not text")?;
    let mut enc = None;
    let mut elems: Vec<Elem> = Vec::new();
    for line in head.lines().skip(1) {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["format", f, ..] => {
                enc = Some(match *f {
                    "ascii" => Enc::Ascii,
                    "binary_little_endian" => Enc::Le,
                    "binary_big_endian" => Enc::Be,
                    _ => return Err(format!("PLY: unknown format {f}")),
                })
            }
            ["element", name, n] => elems.push(Elem {
                name: name.to_string(),
                count: n.parse().map_err(|_| "PLY: bad element count")?,
                props: vec![],
            }),
            ["property", "list", ct, it, name] => {
                let e = elems.last_mut().ok_or("PLY: property before element")?;
                let ct = Ty::parse(ct).ok_or("PLY: bad list type")?;
                let it = Ty::parse(it).ok_or("PLY: bad list type")?;
                e.props.push(Prop {
                    name: name.to_string(),
                    ty: it,
                    list: Some((ct, it)),
                });
            }
            ["property", ty, name] => {
                let e = elems.last_mut().ok_or("PLY: property before element")?;
                let ty = Ty::parse(ty).ok_or_else(|| format!("PLY: unknown type {ty}"))?;
                e.props.push(Prop {
                    name: name.to_string(),
                    ty,
                    list: None,
                });
            }
            _ => {}
        }
    }
    Ok((enc.ok_or("PLY: no format line")?, elems, body))
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}
