// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cut timber joints: the birdsmouth of a rafter on its plate or purlin and the notch of a beam
//! where a post enters it. The connection has no parts; it returns a [`Cut`] of the member that
//! gives way: the supporting member's section pushed along its length, so the two bodies no
//! longer overlap. The depth the cut takes is checked against a third of the section depth.

use super::bar::{meet, Bar};
use super::kit::Kit;
use super::{ConnError, Cut};

/// Deepest cut, as a share of the section depth, before the member is called weakened.
const DEEPEST: f64 = 1.0 / 3.0;

/// Rafter `raf` loses what the plate or purlin `sup` fills.
pub(super) fn birdsmouth(k: &mut Kit, raf: &Bar, sup: &Bar) -> Result<(), ConnError> {
    if raf.u.z.abs() < 0.02 {
        return Err(ConnError::new("a rafter must slope: the member is level (use beam_notch)"));
    }
    notch(k, 0, raf, sup, "birdsmouth")
}

/// Beam `beam` loses what the post `post` fills.
pub(super) fn beam_notch(k: &mut Kit, beam: &Bar, post: &Bar) -> Result<(), ConnError> {
    notch(k, 0, beam, post, "notch")
}

/// `host` (member `ix`) is cut by the body of `by`.
fn notch(k: &mut Kit, ix: usize, host: &Bar, by: &Bar, what: &str) -> Result<(), ConnError> {
    k.node = meet(&[host, by])?;
    let s = by.local(k.node).x.clamp(by.t0, by.t1);
    let (half_h, half_b) = (host.dims.h / 2.0, host.dims.b / 2.0);
    let reach = half_b + by.dims.b.max(by.dims.h);
    // where `by` lies across the depth of the host, near the host's own body
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for t in [by.t0, s, by.t1] {
        for p in &by.outer {
            let q = host.local(by.at(t, p.x, p.y));
            if q.x >= host.t0 && q.x <= host.t1 && q.y.abs() <= reach {
                lo = lo.min(q.z);
                hi = hi.max(q.z);
            }
        }
    }
    if lo > hi {
        return Err(ConnError(format!("{what}: the members do not meet, nothing to cut")));
    }
    let depth = if hi < half_h && lo > -half_h {
        hi - lo
    } else if hi < half_h {
        hi + half_h
    } else if lo > -half_h {
        half_h - lo
    } else {
        host.dims.h
    };
    if depth <= 1e-4 {
        return Err(ConnError(format!("{what}: the members do not overlap, nothing to cut")));
    }
    if depth > DEEPEST * host.dims.h + 1e-9 {
        k.note(format!(
            "{what} takes {} mm of the {} mm section: more than a third of the depth, the member is weakened",
            (depth * 1000.0).round(),
            (host.dims.h * 1000.0).round()
        ));
    }
    k.cuts.push(Cut {
        member: ix,
        ring: by.outer.iter().map(|p| by.at(by.t0, p.x, p.y)).collect(),
        d: by.u * (by.t1 - by.t0),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::bar;
    use super::super::*;
    use crate::csg::Body;
    use crate::math::v3;
    use crate::member::Shape;

    fn rect(b: f64, h: f64) -> Shape {
        Shape::Rect { b, h }
    }

    /// Volume the cut takes from the member.
    fn removed(m: &Member, c: &Conn) -> f64 {
        assert_eq!(c.cuts.len(), 1);
        let host = Body::from_mesh(&m.mesh(), 0);
        let net = host.subtract(&c.cuts[0].body(), crate::math::Tol::default());
        host.volume() - net.volume()
    }

    /// A plate along x (top at z 3.0) and a rafter rising with y that dips `dip` below the plate top
    /// at the plate's outer face.
    fn roof(dip: f64) -> (Member, Member) {
        let plate = bar(v3(-3.0, 0.0, 2.93), v3(3.0, 0.0, 2.93), rect(0.1, 0.14), false);
        let under = 3.0 - dip;
        let axis_at_face = under + 0.16 / 2.0 * (1.0f64 + 0.25).sqrt();
        let a = axis_at_face - 0.5 * 0.95;
        let rafter = bar(v3(0.0, -1.0, a), v3(0.0, 3.0, a + 2.0), rect(0.06, 0.16), false);
        (rafter, plate)
    }

    #[test]
    fn birdsmouth_takes_exactly_the_overlap_of_rafter_and_plate() {
        let (rafter, plate) = roof(0.03);
        let c = build(ConnKind::Birdsmouth, &[rafter.clone(), plate], &Params::default()).unwrap();
        assert!(c.parts.is_empty() && c.notes.is_empty(), "{:?}", c.notes);
        // triangle seat x heel: 0.06 wide along the plate, 0.03 high at the outer face, 0.5 slope
        let want = 0.5 * 0.06 * 0.03 * 0.06;
        let got = removed(&rafter, &c);
        assert!((got - want).abs() < 1e-8, "{got} vs {want}");
    }

    #[test]
    fn a_deep_birdsmouth_is_called_weakened_and_a_clear_one_is_refused() {
        let (rafter, plate) = roof(0.08);
        let c = build(ConnKind::Birdsmouth, &[rafter, plate], &Params::default()).unwrap();
        assert!(c.notes.iter().any(|n| n.contains("more than a third")), "{:?}", c.notes);
        let (rafter, plate) = roof(-0.05);
        let e = build(ConnKind::Birdsmouth, &[rafter, plate], &Params::default()).unwrap_err();
        assert!(e.0.contains("nothing to cut"), "{e}");
        let level = bar(v3(0.0, -1.0, 3.1), v3(0.0, 3.0, 3.1), rect(0.06, 0.16), false);
        let plate = bar(v3(-3.0, 0.0, 2.93), v3(3.0, 0.0, 2.93), rect(0.1, 0.14), false);
        assert!(build(ConnKind::Birdsmouth, &[level, plate], &Params::default()).is_err());
    }

    #[test]
    fn beam_notch_takes_the_post_head_out_of_the_beam() {
        let post = bar(v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 2.95), rect(0.14, 0.14), true);
        let beam = bar(v3(-2.0, 0.0, 3.0), v3(2.0, 0.0, 3.0), rect(0.16, 0.24), false);
        let c = build(ConnKind::BeamNotch, &[beam.clone(), post], &Params::default()).unwrap();
        assert!(c.notes.is_empty(), "{:?}", c.notes);
        let got = removed(&beam, &c);
        assert!((got - 0.14 * 0.14 * 0.07).abs() < 1e-8, "{got}");
        // a post that stops under the beam leaves nothing to cut
        let short = bar(v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 2.8), rect(0.14, 0.14), true);
        assert!(build(ConnKind::BeamNotch, &[beam, short], &Params::default()).is_err());
    }
}
