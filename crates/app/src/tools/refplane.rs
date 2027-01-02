// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Reference plane (RP): two clicks; named "<localized tool name> N".

use super::{tup, Active, Rec};
use ddc_geom::V2;
use ddc_model::{Error, Model};

pub fn rec(a: &Active, p: V2, q: V2) -> Result<Rec, String> {
    let (p, q) = (tup(p), tup(q));
    let base = a.t("tool.refplane");
    Ok(Rec::new("refplane", move |m| {
        place(m, &base, p, q)?;
        Ok(1)
    }))
}

/// The plane the tool places, named "`base` N"; the AI places an unnamed plane here too.
pub(crate) fn place(m: &mut Model, base: &str, p: (f64, f64), q: (f64, f64)) -> Result<i64, Error> {
    let names: Vec<String> =
        m.sql().prepare("SELECT name FROM ref_plane")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    // after a deletion the count itself may already be the number of another plane
    let mut n = names.len() + 1;
    while names.contains(&format!("{base} {n}")) {
        n += 1;
    }
    m.add_ref_plane(&format!("{base} {n}"), p, q)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the first of three gone the count gives 3 again, which is taken: the next is 4.
    #[test]
    fn a_new_plane_never_takes_a_name_in_use() {
        let mut m = Model::open(":memory:").unwrap();
        let put = |m: &mut Model, x: f64| {
            let id = place(m, "Plane", (x, 0.0), (x, 5.0)).unwrap();
            (id, m.ref_plane(id).unwrap().0)
        };
        let first: Vec<(i64, String)> = (0..3).map(|i| put(&mut m, i as f64)).collect();
        assert_eq!(first.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["Plane 1", "Plane 2", "Plane 3"]);
        m.delete_ref_plane(first[0].0).unwrap();
        assert_eq!(put(&mut m, 3.0).1, "Plane 4");
        // a name given by hand counts too
        m.add_ref_plane("Plane 5", (9.0, 0.0), (9.0, 5.0)).unwrap();
        assert_eq!(put(&mut m, 4.0).1, "Plane 6");
    }
}
