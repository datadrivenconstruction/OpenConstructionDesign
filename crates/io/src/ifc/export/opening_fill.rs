// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one IfcDoor or IfcWindow of a door or window opening. An opening filled by a component is
//! two rows of the model (`opening`, `comp`) and one element of the building: the element fills
//! the opening, its frame, swing and sizes come from the opening; its body, type, property sets
//! and name from the component.

use std::collections::{BTreeMap, HashMap};

use ddc_model::Model;

use super::super::schema_spec::{attrs, IfcSchema, Kind};
use super::super::step::{list, r, real, reals, text};
use super::{db, s, Ctx, NONE};

/// What the opening says about the element that fills it.
pub(super) struct Fill {
    pub opening: i64,
    pub door: bool,
    pub width: f64,
    pub height: f64,
    /// Opens to the right of the wall axis, hinge at the far end.
    pub swing: (bool, bool),
    /// The IfcOpeningElement.
    pub cut: u32,
    /// Placement of the element; `at` is its origin in the storey frame and the turn of its x
    /// axis about Z, as the frame stands before a leaning wall tips it.
    pub placement: u32,
    pub at: [f64; 4],
    /// Thickness of the wall.
    pub depth: f64,
}

/// What the component brings; without one the body is a plain frame with a panel.
pub(super) struct Look<'a> {
    pub name: &'a str,
    pub type_name: &'a str,
    /// PredefinedType or operation as the family names it.
    pub predefined: &'a str,
}

/// Openings whose element waits for its component, written later on the same storey.
#[derive(Default)]
pub(super) struct Waiting {
    /// opening -> component
    comp_of: HashMap<i64, i64>,
    fills: BTreeMap<i64, Fill>,
}

impl Waiting {
    pub fn load(model: &Model) -> Result<Self, String> {
        let mut st = model
            .sql()
            .prepare("SELECT l.opening, l.comp FROM opening_comp l JOIN comp_qty q ON q.comp=l.comp")
            .or_else(db)?;
        let rows = st.query_map([], |x| Ok((x.get(0)?, x.get(1)?))).or_else(db)?;
        let _: HashMap<i64, i64> = rows.collect::<Result<_, _>>().or_else(db)?;
        Ok(Self::default())
    }

    /// Keeps `f` for its component; gives it back when the opening has none.
    pub fn put(&mut self, f: Fill) -> Option<Fill> {
        match self.comp_of.get(&f.opening) {
            Some(&c) => {
                self.fills.insert(c, f);
                None
            }
            None => Some(f),
        }
    }

    pub fn take(&mut self, comp: i64) -> Option<Fill> {
        self.fills.remove(&comp)
    }

    /// Fills whose component was not written.
    pub fn rest(&mut self) -> Vec<Fill> {
        std::mem::take(&mut self.fills).into_values().collect()
    }
}

impl Fill {
    /// Mapping operator that puts a body of the family frame, standing in the storey at `x`, `y`,
    /// `z` turned by `turn` (mirrored across x first), into the frame of this element.
    pub fn operator(&self, c: &mut Ctx, [x, y, z, turn]: [f64; 4], mirror: bool) -> u32 {
        let (dx, dy) = (x - self.at[0], y - self.at[1]);
        let (sn, cs) = self.at[3].sin_cos();
        // noise of the inverse turn would differ between an export and a re-export
        let clean = |v: f64| (v * 1e9).round() / 1e9 + 0.0;
        let o = c.point3(clean(dx * cs + dy * sn), clean(dy * cs - dx * sn), clean(z - self.at[2]));
        let (ts, tc) = (turn - self.at[3]).sin_cos();
        let (ts, tc) = (clean(ts), clean(tc));
        let ax = c.s.add("IFCDIRECTION", &[reals(&[tc, ts, 0.0])]);
        let ay = c.s.add("IFCDIRECTION", &[reals(&[clean(-ts), tc, 0.0])]);
        let (ax, ay, o) = (r(ax), r(ay), r(o));
        if mirror {
            c.s.add(
                "IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM",
                &[ax, ay, o, real(-1.0), r(c.dir_z), real(1.0), real(1.0)],
            )
        } else {
            c.s.add("IFCCARTESIANTRANSFORMATIONOPERATOR3D", &[ax, ay, o, s(NONE), r(c.dir_z)])
        }
    }

    /// The element with the relation to its opening and its base quantities.
    pub fn write(&self, c: &mut Ctx, shape: u32, [len_u, area_u, _]: [u32; 3], look: Option<&Look>) -> u32 {
        let (class, kind, label) = if self.door {
            ("IFCDOOR", "door", "Door")
        } else {
            ("IFCWINDOW", "window", "Window")
        };
        let id = self.opening;
        let mut args = vec![
            look.map_or(s(NONE), |l| text(l.type_name)),
            r(self.placement),
            r(shape),
            s(NONE),
        ];
        let size = (Some(self.height), Some(self.width));
        args.extend(after_tag(class, look.map_or("", |l| l.predefined), size, Some(self.swing)));
        let name = look.map_or_else(|| format!("{label} {id}"), |l| l.name.to_string());
        let ent = c.rooted(class, kind, id, &name, &args);
        c.rel("IFCRELFILLSELEMENT", "fill", id, &[r(self.cut), r(ent)]);
        let mut q = |name: &str, class: &str, unit: u32, v: f64| {
            c.s.add(class, &[text(name), s(NONE), r(unit), real(v), s(NONE)])
        };
        let ql = [
            q("Width", "IFCQUANTITYLENGTH", len_u, self.width),
            q("Height", "IFCQUANTITYLENGTH", len_u, self.height),
            q("Area", "IFCQUANTITYAREA", area_u, self.width * self.height),
        ];
        let eq = c.rooted(
            "IFCELEMENTQUANTITY",
            "qto-fill",
            id,
            &format!("Qto_{label}BaseQuantities"),
            &[s(NONE), list(&ql)],
        );
        c.rel("IFCRELDEFINESBYPROPERTIES", "qto-fill-rel", id, &[list(&[ent]), r(eq)]);
        ent
    }

    /// As [`Self::write`] with the plain body.
    pub fn write_plain(&self, c: &mut Ctx, body_ctx: u32, units: [u32; 3]) -> u32 {
        let items = super::fill_body(c, self.door, self.width, self.height, self.depth);
        let rep = c.s.add(
            "IFCSHAPEREPRESENTATION",
            &[r(body_ctx), text("Body"), text("SweptSolid"), list(&items)],
        );
        let shape = c.s.add("IFCPRODUCTDEFINITIONSHAPE", &[s(NONE), s(NONE), list(&[rep])]);
        self.write(c, shape, units, None)
    }
}

/// Values the enumeration attribute `at` of `class` may take (IFC4, else IFC4X3).
fn allowed(class: &str, at: usize) -> Option<Vec<&'static str>> {
    [IfcSchema::Ifc4, IfcSchema::Ifc4x3].into_iter().find_map(|v| {
        match attrs(class, v.column())??.into_iter().nth(at)?.kind {
            Kind::Enum(vals) => Some(vals),
            _ => None,
        }
    })
}

/// Attributes of an occurrence of `class` after Tag, as many as the schema has. `pre` is what the
/// family names: its PredefinedType or, for a door, its operation. `size`: overall height, width.
pub(super) fn after_tag(
    class: &str,
    pre: &str,
    size: (Option<f64>, Option<f64>),
    swing: Option<(bool, bool)>,
) -> Vec<String> {
    let e = |v: &str| format!(".{v}.");
    let off = true;
    if off {
        return vec![e(pre)];
    }
    let opt = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0).map_or(s(NONE), real);
    let is = |at: usize| allowed(class, at).is_some_and(|v| v.contains(&pre));
    match class {
        "IFCDOOR" | "IFCWINDOW" => {
            let door = class == "IFCDOOR";
            let own = if door { "DOOR" } else { "WINDOW" };
            // LEFT: hinge on the door-local -X side; in the wall frame that is the start of the
            // axis unless the door is turned.
            let hung = swing.filter(|_| door).map(|(side, hinge)| {
                if side == hinge { "SINGLE_SWING_LEFT" } else { "SINGLE_SWING_RIGHT" }
            });
            let op = if is(11) && !matches!(pre, "USERDEFINED" | "NOTDEFINED") && !pre.starts_with("SINGLE_SWING_") {
                Some(pre)
            } else {
                hung
            };
            vec![
                opt(size.0),
                opt(size.1),
                e(if is(10) { pre } else { own }),
                op.map_or(s(NONE), e),
                s(NONE),
            ]
        }
        _ => {
            let Some(n) = [IfcSchema::Ifc4, IfcSchema::Ifc4x3]
                .into_iter()
                .find_map(|v| attrs(class, v.column())?)
                .map(|a| a.len())
            else {
                return vec![e(pre)];
            };
            (8..n)
                .map(|at| match allowed(class, at) {
                    Some(v) if v.contains(&pre) => e(pre),
                    _ => s(NONE),
                })
                .collect()
        }
    }
}

#[cfg(test)]
#[path = "opening_fill_tests.rs"]
mod tests;
