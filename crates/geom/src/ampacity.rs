// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The current a PVC cable carries for good, from its own steady-state heat balance: the heat of
//! the conductors at 70 C leaves through insulation, sheath or conduit and then into air or soil,
//! `I = sqrt(dT / (n R_ac sum(T)))`. No table and no factor of a standard is used or copied; the
//! result is an engineering estimate and no proof to any standard.
//!
//! Safe side: the cable has only its loaded cores and the smallest usual outline, a quarter of the
//! surface touches the wall and gives off nothing, the ground is dry, a core gives heat off
//! through half of its insulation, and the current is rounded down to whole amperes.
//! Not covered: conduits inside thermal insulation, direct sun, harmonics, loose ground dried out
//! for good (U.S. Geological Survey Open-File Report 88-441, fig. 13, goes below 0.1 W/(m K)).
//!
//! Sources of constants and relations:
//! - copper and aluminium: resistivity and temperature coefficient at 20 C, U.S. National Bureau
//!   of Standards Handbook 100 (Copper Wire Tables) and Handbook 109 (Aluminum Wire Tables),
//!   public domain;
//! - natural convection of a horizontal cylinder: S. W. Churchill, H. H. S. Chu, Int. J. Heat Mass
//!   Transfer 18 (1975) 1049;
//! - radiation, conduction through a cylinder wall, shape factor of a buried cylinder, air and
//!   plastics: J. H. Lienhard, A Heat Transfer Textbook (free edition, ahtt.mit.edu);
//! - neighbours in the ground: images of line sources, A. E. Kennelly, Trans. AIEE 10 (1893);
//! - PVC: the same book, 6th edition, appendix A, table A.2;
//! - dry soil: (0.135 r + 64.7) / (2700 - 0.947 r) for a bulk density r, kg/m3 (Johansen), as in
//!   the CLM5 Technical Note, eq. 2.6.82: 0.31 W/(m K) for compacted ground of 1800 kg/m3;
//! - skin and proximity effect: first term of the series for a round wire, derived below.

use std::f64::consts::PI;
use std::fmt;

/// Bound of the neighbours' heat in equivalent circuits, far past what any cable holds.
const MOST_EQUIVALENT: f64 = 1000.0;

/// Highest steady temperature of PVC insulation, C.
pub const CONDUCTOR_C: f64 = 70.0;
/// A colder place counts as this warm: it is warmer in another season.
const COLDEST_C: f64 = 10.0;
/// The room for heating below which the balance says nothing, K.
const LEAST_RISE: f64 = 5.0;
/// Sections, mm2, and circuits side by side the assumptions on geometry hold for.
const SECTIONS: (f64, f64) = (1.0, 150.0);
/// Aluminium below this fails at its terminals before it gets hot.
const ALUMINIUM_FROM: f64 = 16.0;
pub const MOST_CIRCUITS: u32 = 20;
/// The thinnest conductor the model holds for, mm2.
pub const LEAST_SECTION: f64 = SECTIONS.0;
/// Axis distance beyond which cables in the ground add nothing to each other, m: where the image
/// term of a neighbour, ln(2 depth / distance), ends.
pub const GROUND_REACH: f64 = 2.0 * DEPTH;
/// Thermal conductivity of the conductor metals, W/(m K) (Lienhard, table A.1).
const K_COPPER: f64 = 398.0;
const K_ALUMINIUM: f64 = 237.0;

/// Thermal conductivity of PVC, W/(m K).
const K_PVC: f64 = 0.16;
/// Dry compacted ground, W/(m K); moist ground carries heat several times better.
const K_SOIL: f64 = 0.3;
/// Depth of a cable in the ground, m.
const DEPTH: f64 = 0.7;
/// Emissivity of plastics, and of two facing plastic surfaces, 1 / (2 / e - 1).
const EMISSIVITY: f64 = 0.9;
const EMISSIVITY_PAIR: f64 = 0.8;
const STEFAN_BOLTZMANN: f64 = 5.670374e-8;
const GRAVITY: f64 = 9.81;
const KELVIN: f64 = 273.15;
/// Lay of the strands and tolerance of the section.
const RESISTANCE_MARGIN: f64 = 1.05;
/// Share of the outline that gives heat off.
const FREE: f64 = 0.75;
/// Share of the outline of a cable that its cores fill (shaped cores of large sections).
const CORE_FILL: f64 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metal {
    Copper,
    Aluminium,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Laying {
    /// Single wires in a conduit on a wall or in masonry.
    Conduit,
    /// A sheathed cable on a wall, a ceiling or a closed tray.
    Surface,
    /// A sheathed cable laid bare in the ground.
    Ground,
}

/// A circuit as the heat balance sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cable {
    pub metal: Metal,
    /// Conductor section, mm2.
    pub section: f64,
    /// Conductors that carry current: 2 for one phase, 3 for three.
    pub loaded: u32,
    pub laying: Laying,
    /// Air or ground around, C.
    pub ambient_c: f64,
    /// Equally loaded circuits side by side without a gap, this one included.
    pub grouped: u32,
}

/// Why the model gives no current.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outside {
    Section(f64),
    Aluminium(f64),
    Ambient(f64),
    Grouped(u32),
    Loaded(u32),
}

impl fmt::Display for Outside {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "outside the thermal model: ")?;
        match self {
            Outside::Section(s) => write!(
                f,
                "{s} mm2, it holds from {} to {} mm2",
                SECTIONS.0, SECTIONS.1
            ),
            Outside::Aluminium(s) => write!(
                f,
                "aluminium of {s} mm2, it holds from {ALUMINIUM_FROM} mm2"
            ),
            Outside::Ambient(c) => write!(
                f,
                "{c} C around the cable, it holds up to {} C",
                CONDUCTOR_C - LEAST_RISE
            ),
            Outside::Grouped(n) => write!(
                f,
                "{n} circuits side by side, it holds from 1 to {MOST_CIRCUITS}"
            ),
            Outside::Loaded(n) => write!(f, "{n} loaded conductors, it holds for 2 or 3"),
        }
    }
}

/// Resistance of a conductor at its highest temperature, ohm/m, with the losses of alternating
/// current at 50 Hz.
///
/// With x2 = w mu0 sigma r^2 a round wire has skin losses x2^2 / 192. A neighbour at the distance
/// a puts it into a field that adds (x2^2 / 192) * 12 (r / a)^2, at most 3 times the skin losses for
/// two touching wires and 4.5 times for three.
fn resistance(c: &Cable) -> f64 {
    let (rho, alpha) = match c.metal {
        Metal::Copper => (1.7241e-8, 0.00393),
        Metal::Aluminium => (2.8264e-8, 0.00403),
    };
    let dc = rho * (1.0 + alpha * (CONDUCTOR_C - 20.0)) / (c.section * 1e-6) * RESISTANCE_MARGIN;
    let x2 = 8.0 * PI * 50.0 * 1e-7 / dc;
    let near = if c.loaded == 3 { 4.5 } else { 3.0 };
    dc * (1.0 + x2 * x2 / 192.0 * (1.0 + near))
}

/// Thermal resistance of a cylinder wall, K m/W.
fn wall(outer: f64, inner: f64, k: f64) -> f64 {
    (outer / inner).ln() / (2.0 * PI * k)
}

/// Diameters of the conductor and of its insulation, m; the insulation grows with the section.
fn core(section: f64) -> (f64, f64) {
    let d = (4.0 * section / PI).sqrt() * 1e-3;
    (d, d + 2.0 * (0.6 + 0.1 * section.sqrt()) * 1e-3)
}

/// Nusselt number of a horizontal cylinder in still air and the conductivity of that air.
fn nusselt(d: f64, surface: f64, air: f64) -> (f64, f64) {
    let film = (surface + air) / 2.0;
    let k = 0.0243 + 7.0e-5 * film;
    let nu = 13.3e-6 + 9.3e-8 * film;
    let pr = 0.71f64;
    let ra = GRAVITY / (film + KELVIN) * (surface - air) * d.powi(3) / (nu * nu) * pr;
    let damp = (1.0 + (0.559 / pr).powf(9.0 / 16.0)).powf(8.0 / 27.0);
    ((0.6 + 0.387 * ra.powf(1.0 / 6.0) / damp).powi(2), k)
}

/// Heat transfer of a horizontal cylinder in still air, W/(m2 K): convection and radiation.
fn surface_coefficient(d: f64, surface: f64, air: f64) -> f64 {
    let (n, k) = nusselt(d, surface, air);
    let (a, b) = (surface + KELVIN, air + KELVIN);
    n * k / d + EMISSIVITY * STEFAN_BOLTZMANN * (a * a + b * b) * (a + b)
}

/// Thickness of the warm air layer around a body of outline `d`, m: d / Nu. Two bodies in air
/// whose layers touch heat each other.
pub fn air_layer(d: f64, air: f64) -> f64 {
    let air = air.clamp(COLDEST_C, CONDUCTOR_C - LEAST_RISE);
    d / nusselt(d, (CONDUCTOR_C + air) / 2.0, air).0
}

/// Heat, W/m, that an outline of diameter `d` gives to air when `inner` K m/W lie between the
/// conductors and the surface.
fn to_air(d: f64, inner: f64, air: f64) -> f64 {
    let (mut lo, mut hi) = (air, CONDUCTOR_C);
    for _ in 0..48 {
        let mid = (lo + hi) / 2.0;
        let q = surface_coefficient(d, mid, air) * PI * d * FREE * (mid - air);
        if mid + q * inner < CONDUCTOR_C {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (CONDUCTOR_C - lo) / inner
}

/// Rise inside a round bundle of `n` equal sources that heats itself evenly, K m/W of the whole.
fn bundle(n: f64, k: f64) -> f64 {
    (1.0 - 1.0 / n) / (4.0 * PI * k)
}

/// Heat one circuit may give off, W/m.
fn heat(c: &Cable, ambient: f64) -> f64 {
    heat_of(c, f64::from(c.grouped), ambient)
}

/// `heat` with `g` equal circuits side by side, not only whole ones.
fn heat_of(c: &Cable, g: f64, ambient: f64) -> f64 {
    let n = f64::from(c.loaded);
    let (d, di) = core(c.section);
    // per watt of the circuit; the inner half of the insulation of a core is of no use
    let insulation = 2.0 * wall(di, d, K_PVC) / n;
    if c.laying == Laying::Conduit {
        let still = 0.0243 + 7.0e-5 * ambient;
        let radiation = 4.0 * EMISSIVITY_PAIR * STEFAN_BOLTZMANN * (ambient + KELVIN).powi(3);
        // `w` circuits in each of `m` conduits; a third of a conduit is filled
        let one = |w: f64, m: f64| {
            let wires =
                di * if c.loaded == 3 {
                    1.0 + 2.0 / 3f64.sqrt()
                } else {
                    2.0
                } * w.sqrt();
            let bore = ((3.0 * n * w).sqrt() * di).max(0.012);
            let out = bore + 2.0 * (0.06 * bore).max(0.0018);
            let gap = 1.0 / (2.0 * PI * still / (bore / wires).ln() + radiation * PI * wires);
            let inner = insulation / g
                + bundle(w, K_PVC)
                + gap / m
                + wall(out, bore, K_PVC) / m
                + bundle(m, still + radiation * bore);
            to_air(out * m.sqrt(), inner, ambient) / g
        };
        // all circuits in one conduit or each in its own, whatever gets hotter
        return one(g, 1.0).min(one(1.0, g));
    }
    let cores = di * (n / CORE_FILL).sqrt();
    let outer = cores + 2.0 * (1.2e-3 + 0.03 * cores);
    let sheath = wall(outer, cores, K_PVC);
    match c.laying {
        Laying::Ground => {
            // the middle cable of a row that touches: its own rise and that of every neighbour
            let near = |j: u32| (2.0 * DEPTH / (f64::from(j.div_ceil(2)) * outer)).ln().max(0.0);
            let whole = g.floor() as u32;
            // part of one more neighbour, part of its rise
            let row: f64 = (1..whole).map(near).sum::<f64>() + (g - g.floor()) * near(whole);
            let soil = ((4.0 * DEPTH / outer).ln() + row) / (2.0 * PI * K_SOIL);
            (CONDUCTOR_C - ambient) / (insulation + sheath + soil)
        }
        _ => {
            to_air(
                outer * g.sqrt(),
                (insulation + sheath) / g + bundle(g, K_PVC),
                ambient,
            ) / g
        }
    }
}

/// Length of a shared stretch from which it counts, m: the distance over which the conductors
/// carry the heat of a warmer piece away, sqrt(k A dT / q), of the circuit alone.
pub fn healing_length(c: &Cable) -> Result<f64, Outside> {
    let alone = Cable { grouped: 1, ..*c };
    current(&alone)?;
    let k = match c.metal {
        Metal::Copper => K_COPPER,
        Metal::Aluminium => K_ALUMINIUM,
    };
    let ambient = c.ambient_c.max(COLDEST_C);
    let area = f64::from(c.loaded) * c.section * 1e-6;
    Ok((k * area * (CONDUCTOR_C - ambient) / heat(&alone, ambient)).sqrt())
}

/// Continuous current of the circuit before rounding, A.
pub fn current(c: &Cable) -> Result<f64, Outside> {
    if !(SECTIONS.0..=SECTIONS.1).contains(&c.section) {
        return Err(Outside::Section(c.section));
    }
    if c.metal == Metal::Aluminium && c.section < ALUMINIUM_FROM {
        return Err(Outside::Aluminium(c.section));
    }
    if !(c.ambient_c.is_finite() && c.ambient_c <= CONDUCTOR_C - LEAST_RISE) {
        return Err(Outside::Ambient(c.ambient_c));
    }
    if !(1..=MOST_CIRCUITS).contains(&c.grouped) {
        return Err(Outside::Grouped(c.grouped));
    }
    if !(2..=3).contains(&c.loaded) {
        return Err(Outside::Loaded(c.loaded));
    }
    let q = heat(c, c.ambient_c.max(COLDEST_C));
    Ok((q / (f64::from(c.loaded) * resistance(c))).sqrt())
}

/// Heat, W/m, of the loaded conductors of the circuit at `amps`.
pub fn loss(c: &Cable, amps: f64) -> f64 {
    f64::from(c.loaded) * resistance(c) * amps * amps
}

/// Continuous current of the circuit before rounding, A, while the circuits beside it
/// give off `watts` W/m. They count as that heat in circuits of this cable at `rated` A, each with
/// its own conductors: neighbours as warm as this one give the current of that many side by side.
pub fn current_beside(c: &Cable, rated: f64, watts: f64) -> Result<f64, Outside> {
    current(c)?;
    let own = loss(c, rated);
    let more = if own > 0.0 && watts > 0.0 { (watts / own).min(MOST_EQUIVALENT) } else { 0.0 };
    let q = heat_of(c, f64::from(c.grouped) + more, c.ambient_c.max(COLDEST_C));
    Ok((q / (f64::from(c.loaded) * resistance(c))).sqrt())
}

/// `current_beside` in whole amperes, rounded down.
pub fn amps_beside(c: &Cable, rated: f64, watts: f64) -> Result<f64, Outside> {
    current_beside(c, rated, watts).map(f64::floor)
}

/// Continuous current of the circuit, whole amperes, rounded down.
pub fn amps(c: &Cable) -> Result<f64, Outside> {
    current(c).map(f64::floor)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYINGS: [Laying; 3] = [Laying::Conduit, Laying::Surface, Laying::Ground];
    const SIZES: [f64; 12] = [
        1.5, 2.5, 4.0, 6.0, 10.0, 16.0, 25.0, 35.0, 50.0, 70.0, 95.0, 120.0,
    ];

    fn cable(section: f64, loaded: u32, laying: Laying) -> Cable {
        Cable {
            metal: Metal::Copper,
            section,
            loaded,
            laying,
            ambient_c: 30.0,
            grouped: 1,
        }
    }

    #[test]
    fn neighbours_count_by_their_heat() {
        for c in all() {
            let rated = amps(&c).unwrap();
            let same = |n: u32| amps_beside(&c, rated, f64::from(n - 1) * loss(&c, rated)).unwrap();
            assert_eq!(same(1), rated, "{c:?}");
            assert_eq!(same(6), amps(&Cable { grouped: 6, ..c }).unwrap(), "{c:?}");
        }
    }

    #[test]
    fn a_thick_neighbour_heats_a_thin_cable_by_its_own_section() {
        let thin = cable(2.5, 2, Laying::Surface);
        let thick = cable(70.0, 3, Laying::Surface);
        let thick_beside = amps_beside(&thin, 16.0, loss(&thick, 150.0)).unwrap();
        // a loaded feeder gives off more than a second circuit as thin as this one
        assert!(thick_beside < amps(&Cable { grouped: 2, ..thin }).unwrap(), "{thick_beside}");
    }

    fn all() -> impl Iterator<Item = Cable> {
        LAYINGS.into_iter().flat_map(|l| {
            [2, 3]
                .into_iter()
                .flat_map(move |n| SIZES.into_iter().map(move |s| cable(s, n, l)))
        })
    }

    /// Copper 10 mm2, two loaded cores, alone in ground of 20 C, by hand:
    /// conductor 3.5682 mm, insulation 0.6 + 0.1 * 3.1623 = 0.9162 mm, core 5.4007 mm,
    /// cores 5.4007 * sqrt(2 / 0.8) = 8.5393 mm, sheath 1.2 + 0.03 * 8.5393 = 1.4562 mm, cable
    /// 11.4516 mm. In K m/W: insulation 2 * ln(5.4007 / 3.5682) / (2 pi 0.16) / 2 = 0.41227,
    /// sheath ln(11.4516 / 8.5393) / (2 pi 0.16) = 0.29191, soil ln(2.8 / 0.0114516) / (2 pi 0.3)
    /// = 2.91744; sum 3.62161, so 50 K move 13.806 W/m. Conductor 1.7241e-8 * 1.1965 / 1e-5
    /// * 1.05 = 2.16604e-3 ohm/m, with 50 Hz losses 2.16618e-3.
    /// I = sqrt(13.806 / (2 * 2.16618e-3)) = 56.45 A.
    #[test]
    fn a_cable_in_the_ground_by_hand() {
        let c = Cable {
            ambient_c: 20.0,
            ..cable(10.0, 2, Laying::Ground)
        };
        assert!((resistance(&c) - 2.16618e-3).abs() < 1e-7);
        assert!((heat(&c, 20.0) - 13.806).abs() < 1e-3);
        assert!((current(&c).unwrap() - 56.451).abs() < 1e-3);
        assert_eq!(amps(&c), Ok(56.0));
    }

    /// Copper 10 mm2, three loaded cores on a wall in air of 30 C. By hand with a sheath of
    /// 62.20 C: film 46.10 C, k = 0.027527, nu = 1.75874e-5, Ra = 9.81 / 319.25 * 32.20
    /// * 0.0134859^3 / nu^2 * 0.71 = 5571, Nu = (0.6 + 0.387 * 4.2104 / 1.2046)^2 = 3.813, so
    /// convection gives 3.813 * 0.027527 / 0.0134859 = 7.78 and radiation 0.9 sigma (335.35^2 +
    /// 303.15^2) * 638.50 = 6.66 W/(m2 K). Three quarters of the outline, 0.031775 m, carry off
    /// 14.44 * 0.031775 * 32.20 = 14.78 W/m. The same heat falls 14.78 * (0.27484 + 0.25290)
    /// = 7.80 K inside, 62.20 + 7.80 = 70 C. I = sqrt(14.78 / (3 * 2.16624e-3)) = 47.69 A.
    #[test]
    fn a_cable_on_a_wall_by_hand() {
        let c = cable(10.0, 3, Laying::Surface);
        assert!((surface_coefficient(0.0134859, 62.20, 30.0) - 14.44).abs() < 5e-3);
        assert!((heat(&c, 30.0) - 14.78).abs() < 5e-3);
        assert!((current(&c).unwrap() - 47.685).abs() < 1e-2);
        assert_eq!(amps(&c), Ok(47.0));
    }

    #[test]
    fn a_thicker_conductor_carries_more_and_three_loaded_ones_less() {
        for l in LAYINGS {
            for n in [2, 3] {
                for g in [1, 4, 20] {
                    let i: Vec<f64> = SIZES
                        .iter()
                        .map(|s| {
                            current(&Cable {
                                grouped: g,
                                ..cable(*s, n, l)
                            })
                            .unwrap()
                        })
                        .collect();
                    assert!(i.windows(2).all(|w| w[0] < w[1]), "{l:?} {n} x{g}: {i:?}");
                    // four times the section carries less than four times the current
                    assert!(i[4] / i[1] < 4.0 && i[4] / i[1] > 1.5, "{i:?}");
                }
            }
            for s in SIZES {
                assert!(
                    current(&cable(s, 3, l)).unwrap() < current(&cable(s, 2, l)).unwrap(),
                    "{l:?} {s}"
                );
            }
        }
    }

    #[test]
    fn a_warmer_place_and_more_circuits_take_current_away() {
        for c in all() {
            let warm: Vec<f64> = (2..=13)
                .map(|t| {
                    current(&Cable {
                        ambient_c: f64::from(t) * 5.0,
                        ..c
                    })
                    .unwrap()
                })
                .collect();
            assert!(warm.windows(2).all(|w| w[0] > w[1]), "{c:?}: {warm:?}");
            let many: Vec<f64> = (1..=20)
                .map(|g| current(&Cable { grouped: g, ..c }).unwrap())
                .collect();
            assert!(many.windows(2).all(|w| w[0] > w[1]), "{c:?}: {many:?}");
            // side by side they carry more together than one alone
            assert!(
                many.iter()
                    .zip(1..)
                    .all(|(i, g)| i * f64::from(g) >= many[0]),
                "{c:?}: {many:?}"
            );
            // frost gives nothing extra
            assert_eq!(
                current(&Cable {
                    ambient_c: -30.0,
                    ..c
                }),
                current(&Cable {
                    ambient_c: 10.0,
                    ..c
                })
            );
        }
    }

    #[test]
    fn aluminium_carries_less_by_the_root_of_its_resistance() {
        // resistivity at 70 C: 1.7241 * 1.1965 = 2.0629 and 2.8264 * 1.2015 = 3.3959, root of the
        // ratio 0.7794; the losses of alternating current move it by less than one percent
        for l in LAYINGS {
            for s in [16.0, 50.0, 120.0] {
                let cu = cable(s, 3, l);
                let k = current(&Cable {
                    metal: Metal::Aluminium,
                    ..cu
                })
                .unwrap()
                    / current(&cu).unwrap();
                assert!((k - 0.7794).abs() < 0.008, "{l:?} {s}: {k}");
            }
        }
    }

    #[test]
    fn whole_amperes_are_rounded_down() {
        for c in all() {
            let (exact, whole) = (current(&c).unwrap(), amps(&c).unwrap());
            assert!(
                whole.fract() == 0.0 && whole <= exact && exact - whole < 1.0,
                "{c:?}"
            );
        }
    }

    #[test]
    fn outside_its_range_the_model_refuses() {
        let c = cable(2.5, 2, Laying::Surface);
        for (bad, why) in [
            (Cable { section: 0.75, ..c }, Outside::Section(0.75)),
            (
                Cable {
                    section: 185.0,
                    ..c
                },
                Outside::Section(185.0),
            ),
            (
                Cable {
                    metal: Metal::Aluminium,
                    ..c
                },
                Outside::Aluminium(2.5),
            ),
            (
                Cable {
                    ambient_c: 66.0,
                    ..c
                },
                Outside::Ambient(66.0),
            ),
            (Cable { grouped: 0, ..c }, Outside::Grouped(0)),
            (Cable { grouped: 21, ..c }, Outside::Grouped(21)),
            (Cable { loaded: 1, ..c }, Outside::Loaded(1)),
        ] {
            assert_eq!(amps(&bad), Err(why));
            assert!(why.to_string().contains("outside the thermal model"));
        }
        assert!(
            amps(&Cable {
                ambient_c: f64::NAN,
                ..c
            })
            .is_err()
                && amps(&Cable {
                    section: f64::NAN,
                    ..c
                })
                .is_err()
        );
    }
}
