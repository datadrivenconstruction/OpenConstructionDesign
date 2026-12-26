// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a joined element or void form cuts from a wall, slab, column or beam: an
//! IfcOpeningElement with the exact body of the cut, so the element itself stays parametric.
//! The Tag ties the opening to the element that cuts and says what the body measures: a body
//! another program changed no longer fits it and is read as an opening like any other.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use ddc_geom::csg::Body;
use ddc_geom::{v3, V3};
use ddc_model::{CutPiece, MassSpec, Model};

use super::super::step::{compress_guid, hash128};
use super::guids::Guids;
use super::{list, r, s, text, Ctx, NONE};

/// Kinds whose cuts are openings in the file; the other kinds are named by the export.
pub(in crate::ifc) const OPENED: [&str; 4] = ["wall", "slab", "col", "beam"];
/// Property set with the exact void form behind an opening.
pub(in crate::ifc) const FORM_SET: &str = "DDC_MassForm";
const MARK: &str = "DDC_CUT";
/// Largest difference of two measures of one body, metres: the rounding of the tag and the file.
const SAME: f64 = 2e-4;

/// The Tag of a cut: what cuts, its form (void forms only) and the measures of the body.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ifc) struct Mark {
    /// Model table of the element that cuts.
    pub kind: String,
    pub by: String,
    form: String,
    /// Volume, centroid, lower and upper corner in the world, metres.
    pub size: [f64; 10],
}

impl Mark {
    pub fn parse(tag: &str) -> Option<Mark> {
        let v: Vec<&str> = tag.split('|').collect();
        let [mark, kind, by, form, size @ ..] = v.as_slice() else { return None };
        let size: Vec<f64> = size.iter().map(|x| x.parse().ok().filter(|x: &f64| x.is_finite())).collect::<Option<_>>()?;
        (*mark == MARK).then_some(Mark {
            kind: (*kind).to_string(),
            by: (*by).to_string(),
            form: (*form).to_string(),
            size: size.try_into().ok()?,
        })
    }

    fn text(&self) -> String {
        let size: Vec<String> = self.size.iter().map(|x| format!("{:.4}", (x * 1e4).round() / 1e4 + 0.0)).collect();
        format!("{MARK}|{}|{}|{}|{}", self.kind, self.by, self.form, size.join("|"))
    }

    pub fn fits(&self, size: &[f64; 10]) -> bool {
        (self.size[0] - size[0]).abs() <= SAME + 1e-3 * size[0].abs()
            && self.size.iter().zip(size).skip(1).all(|(a, b)| (a - b).abs() <= SAME)
    }

    pub fn same(&self, o: &Mark) -> bool {
        (&self.kind, &self.by, &self.form) == (&o.kind, &o.by, &o.form) && self.fits(&o.size)
    }
}

/// Volume, centroid and box of closed triangles; `None` when they enclose nothing.
pub(in crate::ifc) fn size_of(tris: impl Iterator<Item = [V3; 3]>) -> Option<[f64; 10]> {
    let mut o: Option<V3> = None;
    let (mut vol, mut mom) = (0.0, v3(0.0, 0.0, 0.0));
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for t in tris {
        let o = *o.get_or_insert(t[0]);
        let [a, b, c] = t.map(|p| p - o);
        let d = a.cross(b).dot(c) / 6.0;
        vol += d;
        mom = mom + (a + b + c) * (d / 4.0);
        for p in t {
            for (k, x) in [p.x, p.y, p.z].into_iter().enumerate() {
                lo[k] = lo[k].min(x);
                hi[k] = hi[k].max(x);
            }
        }
    }
    let c = o.filter(|_| vol.abs() > 1e-12)? + mom * (1.0 / vol);
    Some([vol.abs(), c.x, c.y, c.z, lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]])
}

/// One opening the file holds for a cut.
pub(in crate::ifc) struct Cut {
    pub guid: String,
    /// GlobalId of the element that is cut.
    pub host: String,
    pub mark: Mark,
    pub piece: CutPiece,
    /// The void form that cuts, with the elevation of its level.
    pub form: Option<(MassSpec, f64)>,
}

#[derive(Default)]
pub(in crate::ifc) struct Cuts {
    pub cuts: Vec<Cut>,
    /// Elements whose cut could not be made exactly: they are whole in the file.
    pub failed: Vec<(String, i64)>,
}

impl Cuts {
    /// Volume taken from every element that is cut.
    pub(super) fn volumes(&self) -> HashMap<(String, i64), f64> {
        let mut out = HashMap::new();
        for c in &self.cuts {
            *out.entry(c.piece.host.clone()).or_default() += c.mark.size[0];
        }
        out
    }
}

/// Kind under which the exporter gives the rows of `table` their GlobalId.
fn id_kind(table: &str) -> &str {
    if table == "curtain_wall" { "curtain" } else { table }
}

thread_local! {
    /// Inside [`one_plan`]: the plan once it is made.
    static KEPT: RefCell<Option<Option<Rc<Cuts>>>> = const { RefCell::new(None) };
}

/// Runs `f`, in which the model does not change: its cuts are worked out at most once.
pub fn one_plan<R>(f: impl FnOnce() -> R) -> R {
    struct End(bool);
    impl Drop for End {
        fn drop(&mut self) {
            if self.0 {
                KEPT.with(|k| k.replace(None));
            }
        }
    }
    let outer = KEPT.with(|k| {
        let mut k = k.borrow_mut();
        let first = k.is_none();
        if first {
            *k = Some(None);
        }
        first
    });
    let _end = End(outer);
    f()
}

/// The openings the file of `model` holds for its cuts. Fails only on a broken store or a stop.
pub(in crate::ifc) fn plan(model: &Model) -> Result<Rc<Cuts>, String> {
    if let Some(made) = KEPT.with(|k| k.borrow().clone().flatten()) {
        return Ok(made);
    }
    let made = Rc::new(make(model)?);
    KEPT.with(|k| {
        if let Some(kept) = k.borrow_mut().as_mut() {
            *kept = Some(made.clone());
        }
    });
    Ok(made)
}

fn make(model: &Model) -> Result<Cuts, String> {
    let e = |e: ddc_model::Error| e.to_string();
    if model.joins().map_err(e)?.iter().all(|(w, _)| w.0 != "never") {
        return Ok(Cuts::default());
    }
    // ids of its own: asking the exporter's store would count an element as written
    let mut g = Guids::load(model)?;
    let mut id = |k: &str, i: i64| g.get(id_kind(k), i).trim_matches('\'').to_string();
    let made = model.cut_pieces(&OPENED, &mut id).map_err(e)?;
    let mut out = Cuts { cuts: vec![], failed: made.failed };
    for piece in made.pieces {
        let fans = piece.bodies.iter().flat_map(|b| b.polys.iter()).flat_map(|p| (2..p.pts.len()).map(move |i| [p.pts[0], p.pts[i - 1], p.pts[i]]));
        let Some(size) = size_of(fans) else {
            out.failed.push(piece.host);
            continue;
        };
        let (host, by) = (id(&piece.host.0, piece.host.1), id(&piece.by.0, piece.by.1));
        let form = match piece.void {
            true => {
                let sp = model.mass(piece.by.1).map_err(e)?;
                let q = "SELECT elevation FROM level WHERE id=?1";
                let elev = model.sql().query_row(q, [sp.level], |x| x.get(0)).map_err(|e| format!("db: {e}"))?;
                Some((sp, elev))
            }
            false => None,
        };
        let hash = form.as_ref().map_or(String::new(), |(sp, z)| compress_guid(hash128(&format!("{}|{z:?}|{}|{}", sp.name, sp.inplace, sp.form.to_json()))));
        let mark = Mark { kind: piece.by.0.clone(), by, form: hash, size };
        out.cuts.push(Cut { guid: String::new(), host, mark, piece, form });
    }
    for c in &mut out.cuts {
        c.guid = g.derived("cut", c.piece.host.1, &format!("{}|cut|{}", c.host, c.mark.by));
    }
    Ok(out)
}

/// Faceted solid of a closed body, z from `elev`.
fn brep(c: &mut Ctx, b: &Body, elev: f64) -> Option<u32> {
    let (pts, rings) = b.polygon_rings(1e-7);
    let mut ent: BTreeMap<u32, u32> = BTreeMap::new();
    let mut faces = vec![];
    for ring in rings {
        let ids: Vec<u32> = ring
            .iter()
            .map(|&i| {
                *ent.entry(i).or_insert_with(|| {
                    let p = pts[i as usize];
                    c.point3(p.x, p.y, p.z - elev)
                })
            })
            .collect();
        let lp = c.s.add("IFCPOLYLOOP", &[list(&ids)]);
        let bound = c.s.add("IFCFACEOUTERBOUND", &[r(lp), s(".T.")]);
        faces.push(c.s.add("IFCFACE", &[list(&[bound])]));
    }
    if faces.is_empty() {
        return None;
    }
    let shell = c.s.add("IFCCLOSEDSHELL", &[list(&faces)]);
    Some(c.s.add("IFCFACETEDBREP", &[r(shell)]))
}

/// Openings of all cuts, after every element is written; `levels`: storey placement and
/// elevation by level. Returns the elements whose cut did not reach the file.
pub(super) fn write(c: &mut Ctx, model: &Model, all: &Cuts, body_ctx: u32, levels: &HashMap<i64, (u32, f64)>) -> Result<Vec<(String, i64)>, String> {
    let want: HashSet<String> = all.cuts.iter().map(|x| format!("'{}'", x.host)).collect();
    let ents = c.s.find_rooted(&want);
    let mut lost = vec![];
    for x in &all.cuts {
        let (table, id) = (x.piece.host.0.as_str(), x.piece.host.1);
        let level: i64 = model
            .sql()
            .query_row(&format!("SELECT level FROM {table} WHERE id=?1"), [id], |v| v.get(0))
            .map_err(|e| format!("db: {e}"))?;
        // an element that is not in the file at all is named as such
        let Some(&host) = ents.get(&format!("'{}'", x.host)) else { continue };
        let Some(&(storey, elev)) = levels.get(&level) else {
            lost.push(x.piece.host.clone());
            continue;
        };
        let items: Vec<u32> = x.piece.bodies.iter().filter_map(|b| brep(c, b, elev)).collect();
        if items.is_empty() {
            lost.push(x.piece.host.clone());
            continue;
        }
        let rep = c.s.add("IFCSHAPEREPRESENTATION", &[r(body_ctx), text("Body"), text("Brep"), list(&items)]);
        let pds = c.s.add("IFCPRODUCTDEFINITIONSHAPE", &[s(NONE), s(NONE), list(&[rep])]);
        let o = c.point3(0.0, 0.0, 0.0);
        let ax = c.axis3(o, None);
        let pl = c.placement(Some(storey), ax);
        let what = format!("cut-{table}-{id}-{}", x.piece.by.0);
        let by = x.piece.by.1;
        let guid = c.g.derived(&what, by, &format!("{}|cut|{}", x.host, x.mark.by));
        let name = match &x.form {
            Some((sp, _)) if !sp.name.is_empty() => sp.name.clone(),
            _ => format!("Cut by {} {by}", x.piece.by.0.replace('_', " ")),
        };
        let ent = c.rooted_as("IFCOPENINGELEMENT", &guid, &name, &[s(NONE), r(pl), r(pds), text(&x.mark.text()), s(".OPENING.")]);
        let rel = c.g.derived(&format!("{what}-rel"), by, &format!("{guid}|voids"));
        c.rooted_as("IFCRELVOIDSELEMENT", &rel, "", &[r(host), r(ent)]);
        if let Some((sp, z)) = &x.form {
            // the form is no element of the file: its id is spoken for, the opening carries it
            c.g.get("mass", by);
            let fields = [
                ("Kind", format!("IFCLABEL({})", text(sp.form.kind()))),
                ("Name", format!("IFCLABEL({})", text(&sp.name))),
                ("Use", format!("IFCLABEL({})", text(if sp.inplace { "in-place" } else { "conceptual" }))),
                ("Elevation", format!("IFCLABEL({})", text(&format!("{z:?}")))),
                ("Definition", format!("IFCTEXT({})", text(&sp.form.to_json().to_string()))),
            ];
            let props: Vec<u32> = fields.into_iter().map(|(n, v)| c.s.add("IFCPROPERTYSINGLEVALUE", &[text(n), s(NONE), v, s(NONE)])).collect();
            let set = c.g.derived(&format!("{what}-form"), by, &format!("{guid}|form"));
            let set = c.rooted_as("IFCPROPERTYSET", &set, FORM_SET, &[list(&props)]);
            let rel = c.g.derived(&format!("{what}-form-rel"), by, &format!("{guid}|form|rel"));
            c.rooted_as("IFCRELDEFINESBYPROPERTIES", &rel, "", &[list(&[ent]), r(set)]);
        }
    }
    Ok(lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_read_as_it_was_written_and_holds_only_for_its_body() {
        let size = [0.6, 2.5, 3.0, 1.0, 2.0, 2.85, -0.00001, 3.0, 3.15, 2.0];
        let m = Mark { kind: "mass".into(), by: "0000000000000000000001".into(), form: "x".into(), size };
        let back = Mark::parse(&m.text()).unwrap();
        assert!(back.same(&m) && back.fits(&size), "{back:?}");
        let mut moved = size;
        moved[4] += 0.001;
        assert!(!back.fits(&moved));
        assert!(!back.same(&Mark { form: "y".into(), ..m }));
        for foreign in ["", "W-12", "DDC_CUT|mass|a||1|2", "DDC_CUT|mass|a||1|2|3|4|5|6|7|8|9|x"] {
            assert_eq!(Mark::parse(foreign), None, "{foreign}");
        }
    }
}
