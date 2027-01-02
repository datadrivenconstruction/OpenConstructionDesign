// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Survey points: one or two model points with their known easting, northing and height. They
//! give the base point and the north angle of the site, which stay the one source of the
//! transform; the model itself never moves, so the 3D view keeps small coordinates.

use rusqlite::{params, Connection};

use crate::ops::Inv;
use crate::topo::{read_site, write_site};
use crate::{Error, GeoEdit, Model, SiteProps};

pub(crate) const DDL: &str = "
CREATE TABLE IF NOT EXISTS survey_point(id INTEGER PRIMARY KEY, name TEXT NOT NULL,
  x REAL NOT NULL, y REAL NOT NULL, z REAL NOT NULL,
  easting REAL NOT NULL, northing REAL NOT NULL, height REAL NOT NULL);
";

/// The shortest distance between two survey points that still gives a direction, metres.
pub const MIN_BASELINE: f64 = 0.1;
/// Coordinates beyond this are a typing error in every projected system, metres.
const MAX_COORD: f64 = 1e9;

/// A point of the model (`at`, project metres) and its real coordinates (`real`: easting,
/// northing, height).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurveyPoint {
    pub name: String,
    pub at: (f64, f64, f64),
    pub real: (f64, f64, f64),
}

/// What two points leave over: measured minus computed at the second point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurveyError {
    pub plan: f64,
    pub height: f64,
}

impl SiteProps {
    /// Easting, northing and height of a project point.
    pub fn to_map(&self, p: (f64, f64, f64)) -> (f64, f64, f64) {
        let (s, c) = self.north_deg.to_radians().sin_cos();
        let k = self.scale;
        (
            self.base.0 + k * (p.0 * c + p.1 * s),
            self.base.1 + k * (p.1 * c - p.0 * s),
            self.base.2 + p.2,
        )
    }

    /// The project point at an easting, northing and height.
    pub fn from_map(&self, q: (f64, f64, f64)) -> (f64, f64, f64) {
        let (s, c) = self.north_deg.to_radians().sin_cos();
        let (e, n) = ((q.0 - self.base.0) / self.scale, (q.1 - self.base.1) / self.scale);
        (e * c - n * s, e * s + n * c, q.2 - self.base.2)
    }

    /// Whether the site says where the project lies: a system or a base point is known.
    pub fn is_georeferenced(&self) -> bool {
        !self.crs_code.is_empty() || !self.crs_name.is_empty() || self.base != (0.0, 0.0, 0.0)
    }

    /// The site with base point and north so that the points lie at their real coordinates:
    /// one point keeps the north angle of `self`, two points give it. The first point is held
    /// exactly, the second shows the remaining error.
    pub fn fitted(&self, points: &[SurveyPoint]) -> Result<(SiteProps, SurveyError), Error> {
        let (a, b) = match points {
            [a] => (a, None),
            [a, b] => (a, Some(b)),
            _ => return Err(Error::Invalid("one or two survey points are needed".into())),
        };
        for p in points {
            let v = [p.at.0, p.at.1, p.at.2, p.real.0, p.real.1, p.real.2];
            if v.iter().any(|v| !v.is_finite() || v.abs() > MAX_COORD) || p.name.chars().count() > 200 {
                return Err(Error::Invalid("survey point value out of range".into()));
            }
        }
        let mut s = self.clone();
        if let Some(b) = b {
            let m = (b.at.0 - a.at.0, b.at.1 - a.at.1);
            let r = (b.real.0 - a.real.0, b.real.1 - a.real.1);
            if m.0.hypot(m.1) < MIN_BASELINE || r.0.hypot(r.1) < MIN_BASELINE {
                return Err(Error::Invalid("the survey points are too close to each other".into()));
            }
            let d = (m.1.atan2(m.0) - r.1.atan2(r.0)).to_degrees();
            s.north_deg = d - 360.0 * (d / 360.0).round();
        }
        s.base = (0.0, 0.0, 0.0);
        let q = s.to_map(a.at);
        s.base = (a.real.0 - q.0, a.real.1 - q.1, a.real.2 - q.2);
        let err = b.map_or(SurveyError::default(), |b| s.survey_error_at(b));
        Ok((s, err))
    }

    /// Whether the points still give this site: false once its base point or north angle was
    /// changed without them.
    pub fn fits_survey(&self, points: &[SurveyPoint]) -> bool {
        self.fitted(points).is_ok_and(|(fit, _)| {
            points.iter().all(|p| {
                let (a, b) = (fit.to_map(p.at), self.to_map(p.at));
                (a.0 - b.0).hypot(a.1 - b.1).max((a.2 - b.2).abs()) <= 1e-3
            })
        })
    }

    /// Real coordinates of the point minus those the site gives it.
    fn survey_error_at(&self, p: &SurveyPoint) -> SurveyError {
        let q = self.to_map(p.at);
        SurveyError {
            plan: (p.real.0 - q.0).hypot(p.real.1 - q.1),
            height: p.real.2 - q.2,
        }
    }
}

fn read_points(db: &Connection) -> Result<Vec<SurveyPoint>, Error> {
    let mut st = db.prepare_cached(
        "SELECT name, x, y, z, easting, northing, height FROM survey_point ORDER BY id",
    )?;
    let rows = st.query_map([], |r| {
        Ok(SurveyPoint {
            name: r.get(0)?,
            at: (r.get(1)?, r.get(2)?, r.get(3)?),
            real: (r.get(4)?, r.get(5)?, r.get(6)?),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn write_points(db: &Connection, points: &[SurveyPoint]) -> Result<Inv, Error> {
    let had = Inv::default().restore_where(db, "survey_point", "1=1", &[])?;
    let inv = Inv::default().sql("DELETE FROM survey_point", vec![]).then(had);
    db.execute("DELETE FROM survey_point", [])?;
    for (i, p) in points.iter().enumerate() {
        db.execute(
            "INSERT INTO survey_point(id, name, x, y, z, easting, northing, height)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![i as i64 + 1, p.name.trim(), p.at.0, p.at.1, p.at.2, p.real.0, p.real.1, p.real.2],
        )?;
    }
    Ok(inv)
}

impl Model {
    /// The stored survey points, at most two.
    pub fn survey_points(&self) -> Result<Vec<SurveyPoint>, Error> {
        read_points(&self.db)
    }

    /// Stores the points and the site they give, in one undo step. `edit` brings the coordinate
    /// system and, for one point, the north angle. A system must be named: without one the
    /// numbers mean nothing to whoever receives the file.
    pub fn set_survey(&mut self, points: &[SurveyPoint], edit: &GeoEdit) -> Result<SurveyError, Error> {
        let (new, err) = edit.applied(&self.site()?).fitted(points)?;
        if new.crs_code.is_empty() && new.crs_name.is_empty() {
            return Err(Error::Invalid("the coordinate system of the survey points has no name".into()));
        }
        crate::topo::check_site(&new)?;
        self.op("survey_point_set", |db| {
            Ok(((), 0, write_points(db, points)?.then(write_site(db, &new)?)))
        })?;
        Ok(err)
    }

    /// Removes the survey points; the georeference they gave stays.
    pub fn clear_survey(&mut self) -> Result<(), Error> {
        if read_points(&self.db)?.is_empty() {
            return Ok(());
        }
        self.op("survey_point_set", |db| Ok(((), 0, write_points(db, &[])?)))
    }
}

/// Why the survey points of an imported file stay out of the project.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurveyLeft {
    /// Neither the file nor the project says in which system they are given.
    NoSystem,
    /// The georeference of the project puts the point so many metres from where the file has it.
    Off(f64),
    /// The project has survey points of its own.
    Own,
}

/// Takes the points of an imported file into a project without any, inside a running batch, and
/// only when they fit the site as it is now: points of another georeference would be wrong here.
/// Returns the points left out, each with the reason.
pub fn fill_survey_in_batch(
    db: &Connection,
    snaps: &mut crate::Snapshots,
    found: &[SurveyPoint],
) -> Result<Vec<(SurveyPoint, SurveyLeft)>, Error> {
    if found.is_empty() {
        return Ok(vec![]);
    }
    let site = read_site(db)?;
    let own = read_points(db)?;
    let same = |a: &SurveyPoint, b: &SurveyPoint| gap(a.at, b.at).max(gap(a.real, b.real)) < 1e-4;
    if own.len() == found.len() && own.iter().zip(found).all(|(a, b)| same(a, b)) {
        return Ok(vec![]);
    }
    let why = |p: &SurveyPoint, fit: Option<&SiteProps>| {
        let there = fit.map_or(p.real, |f| f.to_map(p.at));
        SurveyLeft::Off(gap(site.to_map(p.at), there))
    };
    let left = |f: &dyn Fn(&SurveyPoint) -> SurveyLeft| -> Vec<_> {
        found.iter().map(|p| (p.clone(), f(p))).collect()
    };
    if !site.is_georeferenced() {
        return Ok(left(&|_| SurveyLeft::NoSystem));
    }
    if !site.fits_survey(found) {
        let fit = site.fitted(found).ok().map(|f| f.0);
        return Ok(left(&|p| why(p, fit.as_ref())));
    }
    if !own.is_empty() {
        return Ok(left(&|_| SurveyLeft::Own));
    }
    snaps.push(write_points(db, found)?);
    Ok(vec![])
}

fn gap(a: (f64, f64, f64), b: (f64, f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1).hypot(a.2 - b.2)
}

/// The site stored in a project file opened by the caller, such as the cache of a linked file.
pub fn site_of(db: &Connection) -> Result<SiteProps, Error> {
    read_site(db)
}

#[cfg(test)]
#[path = "survey_point_tests.rs"]
mod tests;
