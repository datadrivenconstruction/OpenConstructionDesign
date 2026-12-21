// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Measuring site items: footprint area, height, plan distance from a point, closest point.

use super::{mesh::ring_area, mesh::ring_perimeter, Item};

/// Even-odd test in plan.
pub fn point_in_ring(x: f64, y: f64, r: &[[f64; 3]]) -> bool {
    let n = r.len();
    let mut inside = false;
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (r[i], r[j]);
        if (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Closest point of the segment `a`-`b` to `(x, y)` in plan: (distance, point).
fn on_segment(x: f64, y: f64, a: [f64; 3], b: [f64; 3]) -> (f64, [f64; 2]) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((x - a[0]) * dx + (y - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let q = [a[0] + t * dx, a[1] + t * dy];
    (((x - q[0]).powi(2) + (y - q[1]).powi(2)).sqrt(), q)
}

/// Plan distance from `(x, y)` to a path and the closest point on it; a closed ring that holds
/// the point has distance zero.
pub fn distance_to_ring(x: f64, y: f64, r: &[[f64; 3]], closed: bool) -> Option<(f64, [f64; 2])> {
    match r.len() {
        0 => None,
        1 => Some((((x - r[0][0]).powi(2) + (y - r[0][1]).powi(2)).sqrt(), [r[0][0], r[0][1]])),
        n => {
            if closed && n >= 3 && point_in_ring(x, y, r) {
                return Some((0.0, [x, y]));
            }
            let m = if closed { n } else { n - 1 };
            (0..m)
                .map(|i| on_segment(x, y, r[i], r[(i + 1) % n]))
                .min_by(|a, b| a.0.total_cmp(&b.0))
        }
    }
}

impl Item {
    /// Plan area of the footprint, m²: the outer ring less its holes; the outline faces of a
    /// body (CityJSON) add up.
    pub fn footprint_area(&self) -> f64 {
        if !self.closed {
            return 0.0;
        }
        if self.mesh.is_some() {
            return self.rings.iter().map(|r| ring_area(r)).sum();
        }
        match self.rings.split_first() {
            Some((o, holes)) => (ring_area(o) - holes.iter().map(|h| ring_area(h)).sum::<f64>()).max(0.0),
            None => 0.0,
        }
    }

    /// Length of a line item, or the perimeter of the outer ring, m.
    pub fn length(&self) -> f64 {
        self.rings.first().map_or(0.0, |r| ring_perimeter(r, self.closed))
    }

    /// Lowest height of the item.
    pub fn base_z(&self) -> f64 {
        let m = self.mesh.iter().flat_map(|m| m.p.iter().map(|p| p[2]));
        let r = self.rings.iter().flatten().map(|p| p[2]);
        m.chain(r).fold(f64::INFINITY, f64::min)
    }

    /// Highest height of the item: its base plus its height, or the top of its body.
    pub fn top_z(&self) -> f64 {
        match &self.mesh {
            Some(m) => m.p.iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max),
            None => self.base_z() + self.height,
        }
    }

    /// Plan distance from `(x, y)` to the item and the closest point on it.
    pub fn distance_xy(&self, x: f64, y: f64) -> Option<(f64, [f64; 2])> {
        if self.mesh.is_some() {
            // the outline faces of a body are separate polygons
            return self
                .rings
                .iter()
                .filter_map(|r| distance_to_ring(x, y, r, true))
                .min_by(|a, b| a.0.total_cmp(&b.0));
        }
        let outer = self.rings.first()?;
        let d = distance_to_ring(x, y, outer, self.closed)?;
        // a point in a hole is as far as the hole's edge
        if self.closed && d.0 == 0.0 {
            if let Some(h) = self.rings[1..].iter().find(|h| point_in_ring(x, y, h)) {
                let n = h.len();
                return (0..n).map(|i| on_segment(x, y, h[i], h[(i + 1) % n])).min_by(|a, b| a.0.total_cmp(&b.0));
            }
        }
        Some(d)
    }
}
