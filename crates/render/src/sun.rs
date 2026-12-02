// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sun position for a place and a moment: the direction the sunlight travels in model axes
//! (x east, y north, z up), for sun studies and shadows at a given date and time.

use glam::Vec3;

/// Where and when: latitude in degrees (north positive), day of the year 1..=366 and local
/// solar time in hours (12 is solar noon).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunAt {
    pub latitude: f32,
    pub day: u16,
    pub hour: f32,
}

impl SunAt {
    /// `LAT,DAY,HOUR` (for example `48.1,172,15.5`).
    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s.split(',').map(str::trim);
        let latitude: f32 = it.next()?.parse().ok()?;
        let day: u16 = it.next()?.parse().ok()?;
        let hour: f32 = it.next()?.parse().ok()?;
        let ok = it.next().is_none()
            && (-90.0..=90.0).contains(&latitude)
            && (1..=366).contains(&day)
            && (0.0..=24.0).contains(&hour);
        ok.then_some(SunAt {
            latitude,
            day,
            hour,
        })
    }

    /// Unit vector from the model towards the sun; `None` when the sun is below the horizon.
    pub fn to_sun(self) -> Option<Vec3> {
        let lat = self.latitude.to_radians();
        // declination (Cooper's approximation) and hour angle, 15 degrees per hour from noon
        let decl = 23.44_f32.to_radians()
            * (std::f32::consts::TAU * (284.0 + f32::from(self.day)) / 365.0).sin();
        let ha = (15.0 * (self.hour - 12.0)).to_radians();
        let east = -decl.cos() * ha.sin();
        let north = lat.cos() * decl.sin() - lat.sin() * decl.cos() * ha.cos();
        let up = lat.sin() * decl.sin() + lat.cos() * decl.cos() * ha.cos();
        (up > 0.0).then(|| Vec3::new(east, north, up).normalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alt_deg(v: Vec3) -> f32 {
        v.z.asin().to_degrees()
    }

    #[test]
    fn noon_at_the_equator_on_the_equinox_is_overhead() {
        let v = SunAt {
            latitude: 0.0,
            day: 81,
            hour: 12.0,
        }
        .to_sun()
        .unwrap();
        assert!(alt_deg(v) > 89.0, "{v}");
    }

    #[test]
    fn midsummer_noon_at_50_north_stands_in_the_south() {
        let v = SunAt {
            latitude: 50.0,
            day: 172,
            hour: 12.0,
        }
        .to_sun()
        .unwrap();
        assert!((alt_deg(v) - 63.4).abs() < 0.5, "altitude {}", alt_deg(v));
        assert!(
            v.y < 0.0 && v.x.abs() < 1e-3,
            "south, not east or west: {v}"
        );
    }

    #[test]
    fn morning_sun_is_east_and_night_has_none() {
        let v = SunAt {
            latitude: 50.0,
            day: 172,
            hour: 8.0,
        }
        .to_sun()
        .unwrap();
        assert!(v.x > 0.5, "{v}");
        assert!(SunAt {
            latitude: 50.0,
            day: 355,
            hour: 0.5
        }
        .to_sun()
        .is_none());
    }

    #[test]
    fn parse_takes_three_numbers_in_range() {
        assert_eq!(
            SunAt::parse("48.1, 172, 15.5"),
            Some(SunAt {
                latitude: 48.1,
                day: 172,
                hour: 15.5
            })
        );
        for bad in ["", "1,2", "95,10,12", "10,0,12", "10,10,25", "1,2,3,4"] {
            assert_eq!(SunAt::parse(bad), None, "{bad}");
        }
    }
}
