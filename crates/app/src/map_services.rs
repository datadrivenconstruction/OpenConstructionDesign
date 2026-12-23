// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which address search and which map tiles "Show on map" asks, and whether it asks at all. The
//! usage policies want a change of service without a new version, so the person sets it.

use ddc_io::site::web;

/// Address search used while none is set.
pub const SEARCH_URL: &str = "https://nominatim.openstreetmap.org/search";

/// Kept in the preferences; an empty address stands for the built-in service.
#[derive(Clone, Debug, PartialEq)]
pub struct MapServices {
    pub search_on: bool,
    pub search_url: String,
    pub tiles_on: bool,
    pub tiles_url: String,
}

impl Default for MapServices {
    fn default() -> Self {
        Self { search_on: true, search_url: String::new(), tiles_on: true, tiles_url: String::new() }
    }
}

fn own(s: &str) -> Option<&str> {
    let t = s.trim();
    (!t.is_empty()).then_some(t)
}

fn secure(u: &str) -> bool {
    u.starts_with("https://") && !web::host_of(u).is_empty() && !u.contains(char::is_whitespace)
}

impl MapServices {
    /// Address of the search service, or the message key that says why there is none.
    pub fn search(&self) -> Result<&str, &'static str> {
        if !self.search_on {
            return Err("site_map.search_off");
        }
        match own(&self.search_url) {
            None => Ok(SEARCH_URL),
            Some(u) if secure(u) => Ok(u),
            Some(_) => Err("site_map.bad_search"),
        }
    }

    /// Tile address with `{z}`, `{x}` and `{y}`, or the message key that says why there is none.
    pub fn tiles(&self) -> Result<&str, &'static str> {
        if !self.tiles_on {
            return Err("site_map.tiles_off");
        }
        match own(&self.tiles_url) {
            None => Ok(web::OSM_TILES.url),
            Some(u) if secure(u) && ["{z}", "{x}", "{y}"].iter().all(|p| u.contains(p)) => Ok(u),
            Some(_) => Err("site_map.bad_tiles"),
        }
    }

    /// The full request of an address search at `base`, which may carry a query of its own.
    pub fn search_request(base: &str, q: &str) -> String {
        let sep = if base.contains('?') { '&' } else { '?' };
        format!("{base}{sep}format=jsonv2&limit=1&q={}", web::percent_encode(q))
    }

    /// One `key=value` line of the prefs file; false when the key is not one of these.
    pub fn read(&mut self, k: &str, v: &str) -> bool {
        match k {
            "map.search" => self.search_on = v != "0",
            "map.search_url" => self.search_url = v.to_string(),
            "map.tiles" => self.tiles_on = v != "0",
            "map.tiles_url" => self.tiles_url = v.to_string(),
            _ => return false,
        }
        true
    }

    pub fn text(&self) -> String {
        let line = |s: &str| s.trim().replace(['\n', '\r'], " ");
        format!(
            "map.search={}\nmap.search_url={}\nmap.tiles={}\nmap.tiles_url={}\n",
            u8::from(self.search_on),
            line(&self.search_url),
            u8::from(self.tiles_on),
            line(&self.tiles_url)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_is_built_in_own_or_off() {
        let mut s = MapServices::default();
        assert_eq!((s.search(), s.tiles()), (Ok(SEARCH_URL), Ok(web::OSM_TILES.url)));
        s.search_url = " https://geo.example/search?key=a=b ".into();
        s.tiles_url = "https://tiles.example/{z}/{x}/{y}.png".into();
        assert_eq!(s.search(), Ok("https://geo.example/search?key=a=b"));
        assert_eq!(s.tiles(), Ok("https://tiles.example/{z}/{x}/{y}.png"));
        assert_eq!(MapServices::search_request(s.search().unwrap(), "a b"), "https://geo.example/search?key=a=b&format=jsonv2&limit=1&q=a%20b");
        assert!(MapServices::search_request(SEARCH_URL, "x").starts_with("https://nominatim.openstreetmap.org/search?format=jsonv2&"));
        s.search_url = "http://geo.example/search".into();
        s.tiles_url = "https://tiles.example/{z}/{x}.png".into();
        assert_eq!((s.search(), s.tiles()), (Err("site_map.bad_search"), Err("site_map.bad_tiles")));
        (s.search_on, s.tiles_on) = (false, false);
        assert_eq!((s.search(), s.tiles()), (Err("site_map.search_off"), Err("site_map.tiles_off")));
    }
}
