// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Site file to project: the coordinate system of the file is converted to the project's, the
//! survey is moved to the project base point and turned to true north (the same rule the
//! terrain import uses), positions without a height take the ground height of the terrain, and
//! one layer is prepared for the model. Nothing is written until [`Prepared::apply`].

use super::crs::{self, Crs};
use super::{detect, parse_cityjson, parse_geojson, Format, Item, Kind, Layer};
use ddc_geom::v2;
use ddc_model::{Error, GeoEdit, Model, SiteLayerNew};

/// A survey farther than this from the origin (m) is in a geodetic system.
pub const FAR: f64 = 10_000.0;

/// Reading choices.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Coordinate system of the file when it names none, or when the one it names is wrong:
    /// `EPSG:25832`, or `project` for coordinates that already are in the project's system.
    pub crs: Option<String>,
    /// GeoJSON: every feature is this kind.
    pub kind: Option<Kind>,
    /// CityJSON: the best level of detail up to this one.
    pub lod: Option<f64>,
    pub name: Option<String>,
    /// Metres per storey for features that give storeys and no height.
    pub level_height: f64,
    /// Height of buildings that give none; `None` leaves them as footprints.
    pub default_height: Option<f64>,
}

impl Default for Options {
    fn default() -> Self {
        Self { crs: None, kind: None, lod: None, name: None, level_height: 3.0, default_height: None }
    }
}

/// Items by kind.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counts {
    pub building: usize,
    pub parcel: usize,
    pub road: usize,
    pub water: usize,
    pub green: usize,
    pub other: usize,
}

impl Counts {
    pub fn of(items: &[Item]) -> Counts {
        let mut c = Counts::default();
        for i in items {
            let slot = match i.kind {
                Kind::Building => &mut c.building,
                Kind::Parcel => &mut c.parcel,
                Kind::Road => &mut c.road,
                Kind::Water => &mut c.water,
                Kind::Green => &mut c.green,
                Kind::Other => &mut c.other,
            };
            *slot += 1;
        }
        c
    }

    pub fn total(&self) -> usize {
        self.building + self.parcel + self.road + self.water + self.green + self.other
    }
}

/// A layer ready to be written, with what the import did.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub name: String,
    pub source: String,
    pub format: &'static str,
    /// System of the file, empty when none.
    pub src_crs: String,
    /// System of the project the coordinates were converted to, empty when none.
    pub project_crs: String,
    pub counts: Counts,
    /// Buildings that have no height and no body: drawn as footprints.
    pub no_height: usize,
    pub skipped: usize,
    /// Plan extent in project coordinates: (min, max).
    pub bbox: Option<([f64; 2], [f64; 2])>,
    /// Map coordinates of the project origin when the data was shifted.
    pub origin: Option<(f64, f64)>,
    pub notes: Vec<String>,
    /// Georeference to write first: the base point and system the file brought.
    pub geo: Option<GeoEdit>,
    /// Latitude and longitude of the data, for a site that has none.
    pub latlon: Option<(f64, f64)>,
    /// The text of the layer.
    pub layer: String,
}

impl Prepared {
    /// Writes the georeference (when the file brought one) and the layer as one undo step; the
    /// layer's id.
    pub fn apply(&self, m: &mut Model) -> Result<i64, Error> {
        m.atomic("site_ctx_import", |m| {
            if let Some(g) = &self.geo {
                m.edit_georef(g)?;
            }
            if let Some((lat, lon)) = self.latlon {
                let cur = m.site()?;
                if cur.latitude == 0.0 && cur.longitude == 0.0 {
                    m.set_site(&ddc_model::SiteProps { latitude: lat, longitude: lon, ..cur })?;
                }
            }
            m.add_site_layer(&SiteLayerNew {
                name: self.name.clone(),
                source: self.source.clone(),
                src_crs: self.src_crs.clone(),
                n_items: self.counts.total() as i64,
                data: self.layer.clone(),
            })
        })
    }
}

fn each_point(items: &mut [Item], mut f: impl FnMut(&mut [f64; 3]) -> Result<(), String>) -> Result<(), String> {
    for it in items {
        for p in it.rings.iter_mut().flatten() {
            f(p)?;
        }
        if let Some(m) = &mut it.mesh {
            for p in &mut m.p {
                f(p)?;
            }
        }
    }
    Ok(())
}

fn stem(file: &str) -> String {
    let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let lower = base.to_ascii_lowercase();
    let mut cut = base.len();
    for suf in [".city.json", ".geojson", ".json"] {
        if lower.ends_with(suf) {
            cut = base.len() - suf.len();
            break;
        }
    }
    let s = base[..cut].trim();
    if s.is_empty() { "Site".to_string() } else { s.to_string() }
}

fn r4(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

/// Reads a site file and prepares its layer for `m`.
pub fn prepare(bytes: &[u8], file_name: &str, o: &Options, m: &Model) -> Result<Prepared, String> {
    let fmt = detect(bytes).ok_or("the file is neither GeoJSON nor CityJSON")?;
    let parsed = match fmt {
        Format::GeoJson => parse_geojson(bytes, o.kind, o.level_height)?,
        Format::CityJson => parse_cityjson(bytes, o.lod)?,
    };
    let mut items = parsed.items;
    let mut notes = parsed.notes;
    let site = m.site().map_err(|e| e.to_string())?;

    // the system of the file
    let given = o.crs.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let local = given.is_some_and(|g| g.eq_ignore_ascii_case("project") || g.eq_ignore_ascii_case("local"));
    let text = match (given, &parsed.crs, fmt) {
        (Some(_), _, _) if local => None,
        (Some(g), _, _) => Some(g.to_string()),
        (None, Some(c), _) => Some(c.clone()),
        (None, None, Format::GeoJson) => Some("EPSG:4326".to_string()),
        (None, None, Format::CityJson) => None,
    };
    let src = match &text {
        Some(t) => Some(Crs::resolve(t)?),
        None => None,
    };
    if src.is_none() {
        notes.push(crate::words::said("io.w.siteImpNoCrs", &[]));
    }

    // bounds and centre in the system of the file
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    each_point(&mut items, |p| {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        Ok(())
    })?;
    if !lo[0].is_finite() {
        return Err("the file has no positions".into());
    }
    let centre = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
    let latlon = match &src {
        Some(c) => c.to_lonlat(centre.0, centre.1).ok().map(|(lon, lat)| (lat, lon)),
        None => None,
    };

    // the system of the project
    let target = match &src {
        None => None,
        Some(s) => {
            if !site.crs_code.trim().is_empty() {
                Some(Crs::resolve(&site.crs_code).map_err(|e| format!("the project's coordinate system: {e}"))?)
            } else if !s.is_geographic() && s.code != "EPSG:3857" {
                Some(s.clone())
            } else {
                let (lat, lon) = latlon.ok_or("the position of the file cannot be placed on the globe")?;
                let (code, _) = ddc_model::suggest_utm(lat, lon).ok_or("the file lies where no UTM zone is suggested; give the project a coordinate system")?;
                Some(Crs::resolve(&code)?)
            }
        }
    };
    if let (Some(s), Some(t)) = (&src, &target) {
        if s.code != t.code {
            each_point(&mut items, |p| {
                let (x, y) = crs::convert(s, t, p[0], p[1])?;
                p[0] = x;
                p[1] = y;
                Ok(())
            })?;
            notes.push(crate::words::said("io.w.siteImpConverted", &[("from", &s.code), ("to", &t.code)]));
        }
    }

    // the project frame: the base point and true north, the rule of the terrain import
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    each_point(&mut items, |p| {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        Ok(())
    })?;
    let far = lo[0].abs().max(lo[1].abs()).max(hi[0].abs()).max(hi[1].abs()) > FAR;
    let base_set = site.base.0 != 0.0 || site.base.1 != 0.0;
    let mut geo = None;
    let mut origin = None;
    if far || target.is_some() {
        let o3 = if base_set {
            site.base
        } else {
            let r = |v: f64| (v / 100.0).floor() * 100.0;
            (r(lo[0]), r(lo[1]), site.base.2)
        };
        let (sn, cs) = site.north_deg.to_radians().sin_cos();
        each_point(&mut items, |p| {
            let (dx, dy) = ((p[0] - o3.0) / site.scale, (p[1] - o3.1) / site.scale);
            p[0] = dx * cs - dy * sn;
            p[1] = dx * sn + dy * cs;
            p[2] -= o3.2;
            Ok(())
        })?;
        origin = Some((o3.0, o3.1));
        let (east, north) = if base_set { (None, None) } else { (Some(o3.0), Some(o3.1)) };
        let (code, name) = match &target {
            Some(t) if site.crs_code.trim().is_empty() => (Some(t.code.clone()), Some(t.name.clone())),
            _ => (None, None),
        };
        let g = GeoEdit { eastings: east, northings: north, crs_code: code, crs_name: name, ..Default::default() };
        if g != GeoEdit::default() {
            geo = Some(g);
        }
    }

    // ground height of what has none, from the terrain
    let terrains: Vec<_> = m
        .toposolids()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, _)| m.topo_built_shared(id).ok())
        .collect();
    let mut draped = false;
    // outside the surface the height of the closest vertex of the surface is taken, so an item
    // that reaches past the edge of the terrain does not fall to the datum
    let ground = |x: f64, y: f64| {
        terrains.iter().find_map(|t| t.tin.z_at(v2(x, y))).or_else(|| {
            terrains
                .iter()
                .flat_map(|t| t.tin.pts.iter())
                .min_by(|a, b| ((a.x - x).powi(2) + (a.y - y).powi(2)).total_cmp(&((b.x - x).powi(2) + (b.y - y).powi(2))))
                .map(|p| p.z)
        })
    };
    each_point(&mut items, |p| {
        if p[2].is_nan() {
            p[2] = match ground(p[0], p[1]) {
                Some(z) => {
                    draped = true;
                    z
                }
                None => 0.0,
            };
        }
        Ok(())
    })?;
    if draped {
        notes.push(crate::words::said("io.w.siteImpFollowTerrain", &[]));
    }

    // heights of buildings without one
    if let Some(h) = o.default_height.filter(|h| *h > 0.0 && h.is_finite()) {
        for it in &mut items {
            if it.kind == Kind::Building && it.mesh.is_none() && it.height <= 0.0 && it.closed {
                it.height = h;
                it.lod = 1.0;
            }
        }
    }
    let no_height = items.iter().filter(|i| i.kind == Kind::Building && i.mesh.is_none() && i.height <= 0.0).count();
    if no_height > 0 {
        notes.push(crate::words::said("io.w.siteImpNoHeight", &[("n", &no_height.to_string())]));
    }
    if parsed.skipped > 0 {
        notes.push(crate::words::said("io.w.siteImpUnread", &[("n", &parsed.skipped.to_string())]));
    }

    // millimetres are enough and keep the text small
    each_point(&mut items, |p| {
        for v in p.iter_mut() {
            *v = r4(*v);
        }
        Ok(())
    })?;
    for it in &mut items {
        it.height = r4(it.height);
    }
    let (mut blo, mut bhi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    each_point(&mut items, |p| {
        blo = [blo[0].min(p[0]), blo[1].min(p[1])];
        bhi = [bhi[0].max(p[0]), bhi[1].max(p[1])];
        Ok(())
    })?;
    let counts = Counts::of(&items);
    let layer = Layer { items }.to_json();
    Ok(Prepared {
        name: o.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| stem(file_name), str::to_string),
        source: file_name.rsplit(['/', '\\']).next().unwrap_or(file_name).to_string(),
        format: fmt.key(),
        src_crs: src.map(|c| c.code).unwrap_or_default(),
        project_crs: target.map(|c| c.code).unwrap_or_default(),
        counts,
        no_height,
        skipped: parsed.skipped,
        bbox: blo[0].is_finite().then_some((blo, bhi)),
        origin,
        notes,
        geo,
        latlon,
        layer,
    })
}

/// Reads the layers stored in a model; hidden ones are left out unless `all`.
pub fn layers(m: &Model, all: bool) -> Result<Vec<(i64, String, Layer)>, String> {
    let mut out = vec![];
    for l in m.site_layers().map_err(|e| e.to_string())? {
        if !l.visible && !all {
            continue;
        }
        let data = m.site_layer_data(l.id).map_err(|e| e.to_string())?;
        out.push((l.id, l.name, Layer::from_json(&data)?));
    }
    Ok(out)
}
