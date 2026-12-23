// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How the air of a building is divided, decided from the space its mains need before anything
//! is placed: one unit for all, zones with risers of their own, or a unit per storey.

use super::assume;

/// Air speed of the mains, m/s, as the router sizes them.
const SPEED: f64 = 5.0;
/// Gap over and under a duct.
const GAP: f64 = 0.05;
/// Widest flat main to its height.
const ASPECT: f64 = 4.0;
/// Floor area a zone with a riser of its own pays from, m2.
const ZONE_M2: f64 = 400.0;
const ZONES: usize = 3;

/// One storey as the air sees it.
#[derive(Clone, Debug)]
pub(super) struct Storey {
    pub name: String,
    /// Between its ceiling terminals and the beams its mains run under, m.
    pub void: f64,
    /// The same with the ceiling of the corridors at the least clear height.
    pub lowered: f64,
    pub area: f64,
    pub flow: f64,
    /// Widest main that still turns in its rooms, m.
    pub wide: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Way {
    One,
    Zones(usize),
    Storeys,
}

pub(super) struct Choice {
    pub way: Way,
    /// Air units of each storey, where every storey has its own.
    pub units: Vec<usize>,
    pub why: String,
    /// Storeys whose corridors get a lower ceiling.
    pub lower: Vec<usize>,
    /// Storeys no main fits on, with the space that is missing.
    pub missing: Vec<(usize, String)>,
}

/// Width and height of the main for a flow, m3/h: round while it is small, else flat as the
/// router makes it.
fn main(q: f64) -> (f64, f64) {
    let a = q / 3600.0 / SPEED;
    let d = (4.0 * a / std::f64::consts::PI).sqrt();
    if d <= 0.2 {
        return (d, d);
    }
    let h = ((a / 3.0).sqrt() / 0.05).ceil().clamp(4.0, 6.0) * 0.05;
    ((a / h / 0.05).ceil() * 0.05, h)
}

/// Whether a main for `q` fits a void.
fn fits(q: f64, void: f64, wide: f64) -> bool {
    let (w, h) = main(q);
    h + 2.0 * GAP <= void + 1e-9 && w <= ASPECT * h + 1e-9 && w <= wide + 1e-9
}

/// The first of these that fits every storey it runs on; the plant stands on the lowest.
pub(super) fn choose(storeys: &[Storey]) -> Choice {
    let total: f64 = storeys.iter().map(|s| s.flow).sum();
    let (w, h) = main(total);
    let size = |(w, h): (f64, f64)| format!("{w:.2} x {h:.2} m");
    let done = |way, why: String| Choice {
        way,
        units: vec![],
        why,
        lower: vec![],
        missing: vec![],
    };
    let on = |q: &dyn Fn(usize) -> f64| {
        storeys
            .iter()
            .enumerate()
            .all(|(i, s)| fits(q(i), s.void, s.wide))
    };
    // the storey of the plant carries everything from the unit to the riser
    let central = |k: f64| {
        on(&|i| {
            if i == 0 {
                total / k
            } else {
                storeys[i].flow / k
            }
        })
    };
    if central(1.0) {
        return done(
            Way::One,
            format!(
                "one air unit: its main of {} fits the ceiling void",
                size((w, h))
            ),
        );
    }
    let whole = format!("a common main for {total:.0} m3/h needs {}", size((w, h)));
    if storeys.len() > 1 {
        let area = storeys.iter().map(|s| s.area).fold(0.0, f64::max);
        for k in 2..=ZONES {
            if area >= k as f64 * ZONE_M2 && central(k as f64) {
                let why = format!("{k} zones with an air unit and a riser each: {whole}, too much for the void or its turns; {} per zone fits", size(main(total / k as f64)));
                return done(Way::Zones(k), why);
            }
        }
    }
    per_storey(storeys, &whole)
}

/// Units on every storey, as many as its mains need to fit; where none do, under the void of
/// corridors with a lower ceiling.
pub(super) fn per_storey(storeys: &[Storey], whole: &str) -> Choice {
    let (mut lower, mut missing, mut units) = (vec![], vec![], vec![]);
    for (i, s) in storeys.iter().enumerate() {
        let within = |void: f64| (1..=ZONES).find(|n| fits(s.flow / *n as f64, void, s.wide));
        units.push(match within(s.void) {
            Some(n) => n,
            None => match within(s.lowered) {
                Some(n) => {
                    lower.push(i);
                    n
                }
                None => {
                    let (w, h) = main(s.flow / ZONES as f64);
                    missing.push((i, short(s, w, h)));
                    ZONES
                }
            },
        });
    }
    let mut why = format!("air units on every storey: {whole}, too much for the void or its turns");
    if !lower.is_empty() {
        let names: Vec<&str> = lower.iter().map(|i| storeys[*i].name.as_str()).collect();
        why += &format!(
            "; corridor ceilings at {} m on {}",
            assume::CLEAR,
            names.join(", ")
        );
    }
    Choice {
        way: Way::Storeys,
        units,
        why,
        lower,
        missing,
    }
}

fn short(s: &Storey, w: f64, h: f64) -> String {
    let need = h + 2.0 * GAP;
    format!(
        "ventilation of {}: its main of {w:.2} x {h:.2} m needs {need:.2} m over the ceiling, {:.2} m is there, {:.2} m is missing",
        s.name,
        s.void.max(s.lowered),
        need - s.void.max(s.lowered)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storeys(n: usize, flow: f64, area: f64, void: f64) -> Vec<Storey> {
        (0..n)
            .map(|i| Storey {
                name: format!("L{i}"),
                void,
                lowered: void + 0.15,
                area,
                flow,
                wide: 0.8,
            })
            .collect()
    }

    /// The space the main needs decides, in this order: one unit, zones, a unit per storey, a
    /// lower corridor ceiling, and the missing height by name.
    #[test]
    fn the_division_of_the_air_follows_the_space_for_its_mains() {
        assert_eq!(choose(&storeys(2, 120.0, 80.0, 0.5)).way, Way::One);
        // 4000 m3/h: one main is too wide to turn, two zones of 400 m2 are not
        assert_eq!(choose(&storeys(2, 3000.0, 900.0, 0.7)).way, Way::Zones(2));
        // the same air on small floors: no second riser pays
        let c = choose(&storeys(5, 2000.0, 420.0, 0.7));
        assert!(
            c.way == Way::Storeys && c.lower.is_empty() && c.missing.is_empty(),
            "{}",
            c.why
        );
        assert!(c.why.contains("10000 m3/h"), "{}", c.why);
        assert_eq!(c.units, vec![1; 5]);
        // too wide for one storey's unit: two of them
        assert_eq!(choose(&storeys(2, 5600.0, 840.0, 0.7)).units, vec![2; 2]);
        let c = choose(&storeys(5, 2000.0, 420.0, 0.2));
        assert_eq!((c.lower.len(), c.missing.len()), (5, 0));
        let c = choose(&storeys(5, 2000.0, 420.0, 0.1));
        assert_eq!((c.lower.len(), c.missing.len()), (0, 5));
        assert!(c.missing[0].1.contains("is missing"), "{}", c.missing[0].1);
    }
}
