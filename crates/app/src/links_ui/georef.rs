// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a linked file belongs by its real coordinates against where it stands now. The window
//! tells the distance and offers the placement; nothing moves until the person presses the button.

use ddc_io::site::crs::{self, Crs};
use ddc_model::links::Transform;
use ddc_model::SiteProps;

/// Coordinates of a file farther than this from its origin are real ones, metres.
const REAL: f64 = 10_000.0;
/// A link within this of its place stands right, metres.
const SAME: f64 = 1e-3;
/// Step from the middle of the link that gives the rotation, metres.
const ARM: f64 = 100.0;

/// What the coordinates of a linked file say about its placement.
#[derive(Clone, Debug, PartialEq)]
pub enum Fit {
    /// It stands where its coordinates put it.
    Aligned,
    Off(Offer),
    /// The two systems cannot be compared; an empty name is a system nobody named.
    Unlike { host: String, link: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub to: Transform,
    /// How far the middle of the link moves, metres.
    pub dist: f64,
    /// How far it turns, degrees.
    pub turn: f64,
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    /// The file names no system; its coordinates are read as those of the project.
    Assumed,
    /// Converted between the named systems.
    Converted { from: String, to: String },
    /// The two systems rest on different datums: right to metres.
    Coarse,
    /// Plan scales differ by so many millimetres in 100 m.
    Scale(f64),
    /// The heights are counted from different vertical systems.
    Heights,
}

/// Name of a coordinate system for a sentence: the code, else the free name.
fn name_of(s: &SiteProps) -> String {
    let t = if s.crs_code.trim().is_empty() { &s.crs_name } else { &s.crs_code };
    t.trim().to_string()
}

/// One system: equal codes, or equal names where a code is missing.
fn one_system(a: &SiteProps, b: &SiteProps) -> bool {
    let norm = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let (ca, cb) = (norm(&a.crs_code), norm(&b.crs_code));
    if !ca.is_empty() && !cb.is_empty() {
        return ca == cb;
    }
    let (na, nb) = (norm(&a.crs_name), norm(&b.crs_name));
    !na.is_empty() && na == nb
}

/// Both systems when plan coordinates can be converted between them.
fn convertible(a: &SiteProps, b: &SiteProps) -> Option<(Crs, Crs)> {
    let one = |s: &SiteProps| Crs::resolve(s.crs_code.trim()).ok().filter(|c| !c.is_geographic());
    Some((one(a)?, one(b)?))
}

/// Compares the link, placed by `xf` and reaching from `lo` to `hi` in its own coordinates, with
/// the place its coordinates give. `None`: the project or the file says nothing about it.
pub fn compare(host: &SiteProps, link: &SiteProps, xf: &Transform, [lo, hi]: [[f64; 3]; 2]) -> Option<Fit> {
    if !host.is_georeferenced() {
        return None;
    }
    let mut notes = vec![];
    let mut link = link.clone();
    if !link.is_georeferenced() {
        let far = [lo[0], lo[1], hi[0], hi[1]].iter().fold(0.0f64, |a, v| a.max(v.abs()));
        if far <= REAL {
            return None;
        }
        link = SiteProps { crs_code: host.crs_code.clone(), crs_name: host.crs_name.clone(), ..Default::default() };
        notes.push(Note::Assumed);
    }
    let mut systems = None;
    if !notes.contains(&Note::Assumed) && !one_system(host, &link) {
        let Some((from, to)) = convertible(&link, host) else {
            return Some(Fit::Unlike { host: name_of(host), link: name_of(&link) });
        };
        notes.push(Note::Converted { from: name_of(&link), to: name_of(host) });
        if from.hub() != to.hub() {
            notes.push(Note::Coarse);
        }
        systems = Some((from, to));
    }
    // project point of the host at a point of the link
    let at = |p: [f64; 3]| -> Option<(f64, f64, f64)> {
        let (e, n, h) = link.to_map((p[0], p[1], p[2]));
        let (e, n) = match &systems {
            Some((from, to)) => crs::convert(from, to, e, n).ok()?,
            None => (e, n),
        };
        Some(host.from_map((e, n, h)))
    };
    let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let (Some(a), Some(b)) = (at(mid), at([mid[0] + ARM, mid[1], mid[2]])) else {
        return Some(Fit::Unlike { host: name_of(host), link: name_of(&link) });
    };
    let rot = (b.1 - a.1).atan2(b.0 - a.0);
    let turned = Transform { rot, ..Default::default() }.apply(mid);
    let to = Transform { dx: a.0 - turned[0], dy: a.1 - turned[1], dz: a.2 - turned[2], rot };
    let gap = |p: [f64; 3]| {
        let (q, r) = (xf.apply(p), to.apply(p));
        ((q[0] - r[0]).powi(2) + (q[1] - r[1]).powi(2) + (q[2] - r[2]).powi(2)).sqrt()
    };
    if [mid, lo, hi].into_iter().map(gap).fold(0.0, f64::max) < SAME {
        return Some(Fit::Aligned);
    }
    let stretch = ((b.0 - a.0).hypot(b.1 - a.1) - ARM) * 1000.0;
    if stretch.abs() > 1.0 {
        notes.push(Note::Scale(stretch.abs()));
    }
    let (vh, vl) = (host.crs_vertical.trim(), link.crs_vertical.trim());
    if !vh.is_empty() && !vl.is_empty() && !vh.eq_ignore_ascii_case(vl) {
        notes.push(Note::Heights);
    }
    let turn = (rot - xf.rot).to_degrees();
    let turn = turn - 360.0 * (turn / 360.0).round();
    Some(Fit::Off(Offer { to, dist: gap(mid), turn, notes }))
}

/// The sentences of the links window for one link, the first one the finding itself.
pub fn lines(fit: &Fit, t: &dyn Fn(&str, &[(&str, &str)]) -> String, len: &dyn Fn(f64) -> String, num: &dyn Fn(f64, usize) -> String) -> Vec<String> {
    match fit {
        Fit::Aligned => vec![t("links.geo.aligned", &[])],
        Fit::Unlike { host, link } => {
            let none = t("links.geo.no_name", &[]);
            let or = |s: &'_ str| if s.is_empty() { none.clone() } else { s.to_string() };
            vec![t("links.geo.unlike", &[("link", &or(link)), ("project", &or(host))])]
        }
        Fit::Off(o) => {
            let mut v = vec![if o.turn.abs() < 1e-3 {
                t("links.geo.off", &[("dist", &len(o.dist))])
            } else {
                t("links.geo.off_turn", &[("dist", &len(o.dist)), ("deg", &num(o.turn.abs(), 3))])
            }];
            v.extend(o.notes.iter().map(|n| match n {
                Note::Assumed => t("links.geo.assumed", &[]),
                Note::Converted { from, to } => t("links.geo.converted", &[("from", from.as_str()), ("to", to.as_str())]),
                Note::Coarse => t("links.geo.coarse", &[]),
                Note::Scale(mm) => t("links.geo.scale", &[("mm", &num(*mm, 0))]),
                Note::Heights => t("links.geo.heights", &[]),
            }));
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(code: &str, base: (f64, f64, f64), north_deg: f64) -> SiteProps {
        SiteProps { crs_code: code.into(), base, north_deg, ..Default::default() }
    }

    const BOX: [[f64; 3]; 2] = [[0.0, 0.0, 0.0], [20.0, 10.0, 6.0]];

    fn off(f: Option<Fit>) -> Offer {
        match f {
            Some(Fit::Off(o)) => o,
            f => panic!("{f:?}"),
        }
    }

    #[test]
    fn a_link_of_the_same_system_is_offered_its_place_and_then_stands_right() {
        let host = site("EPSG:25832", (691_000.0, 5_335_000.0, 520.0), 20.0);
        let link = site("epsg:25832", (691_120.0, 5_335_050.0, 523.5), -10.0);
        let o = off(compare(&host, &link, &Transform::default(), BOX));
        assert!(o.notes.is_empty() && (o.turn - 30.0).abs() < 1e-9, "{o:?}");
        for p in [[0.0, 0.0, 0.0], [20.0, 10.0, 6.0], [-300.0, 40.0, 1.0]] {
            let (e, n, h) = link.to_map((p[0], p[1], p[2]));
            let q = o.to.apply(p);
            let r = host.to_map((q[0], q[1], q[2]));
            assert!((e - r.0).hypot(n - r.1) < 1e-6 && (h - r.2).abs() < 1e-6, "{p:?}");
        }
        assert_eq!(compare(&host, &link, &o.to, BOX), Some(Fit::Aligned));
        // the distance is that of the middle of the link
        let q = o.to.apply([10.0, 5.0, 3.0]);
        let d = ((q[0] - 10.0).powi(2) + (q[1] - 5.0).powi(2) + (q[2] - 3.0).powi(2)).sqrt();
        assert!((o.dist - d).abs() < 1e-9);
    }

    #[test]
    fn a_link_of_the_next_zone_is_converted() {
        let host = site("EPSG:25832", (691_000.0, 5_335_000.0, 0.0), 0.0);
        let (a, b) = convertible(&host, &site("EPSG:25833", (0.0, 0.0, 0.0), 0.0)).unwrap();
        let (e, n) = crs::convert(&a, &b, 691_040.0, 5_335_030.0).unwrap();
        let o = off(compare(&host, &site("EPSG:25833", (e, n, 0.0), 0.0), &Transform::default(), BOX));
        assert!(matches!(&o.notes[0], Note::Converted { from, to } if from == "EPSG:25833" && to == "EPSG:25832"));
        let q = o.to.apply([0.0, 0.0, 0.0]);
        // the link is fitted at its middle; its own origin is a few metres from there
        assert!((q[0] - 40.0).hypot(q[1] - 30.0) < 0.02, "{q:?}");
        assert!(o.turn.abs() > 1.0, "the grids of two zones are turned against each other: {}", o.turn);
    }

    #[test]
    fn systems_that_cannot_be_compared_offer_nothing() {
        let named = |n: &str| SiteProps { crs_name: n.into(), base: (100.0, 200.0, 0.0), ..Default::default() };
        let xf = Transform::default();
        assert_eq!(
            compare(&named("Plant grid"), &named("Town grid"), &xf, BOX),
            Some(Fit::Unlike { host: "Plant grid".into(), link: "Town grid".into() })
        );
        assert_eq!(compare(&named("Plant grid"), &named("plant  GRID"), &xf, BOX), Some(Fit::Aligned));
        // a base point without a name of its system
        assert!(matches!(compare(&named(""), &named("Town grid"), &xf, BOX), Some(Fit::Unlike { host, .. }) if host.is_empty()));
    }

    #[test]
    fn a_file_without_a_system_is_compared_only_when_it_holds_real_coordinates() {
        let host = site("EPSG:25832", (691_000.0, 5_335_000.0, 520.0), 20.0);
        let xf = Transform::default();
        assert_eq!(compare(&host, &SiteProps::default(), &xf, BOX), None);
        assert_eq!(compare(&SiteProps::default(), &host, &xf, BOX), None);
        let real = [[691_010.0, 5_335_000.0, 520.0], [691_030.0, 5_335_020.0, 530.0]];
        let o = off(compare(&host, &SiteProps::default(), &xf, real));
        assert_eq!(o.notes, [Note::Assumed]);
        let q = o.to.apply([691_000.0, 5_335_000.0, 520.0]);
        assert!(q.iter().all(|v| v.abs() < 1e-6), "{q:?}");
    }

    #[test]
    fn different_scales_and_heights_are_said() {
        let host = SiteProps { crs_vertical: "EPSG:7837".into(), ..site("EPSG:25832", (691_000.0, 5_335_000.0, 0.0), 0.0) };
        let link = SiteProps { scale: 0.9996, crs_vertical: "EPSG:5783".into(), ..site("EPSG:25832", (691_050.0, 5_335_000.0, 0.0), 0.0) };
        let o = off(compare(&host, &link, &Transform::default(), BOX));
        assert!(matches!(o.notes[..], [Note::Scale(mm), Note::Heights] if (mm - 40.0).abs() < 1e-6), "{:?}", o.notes);
    }
}
