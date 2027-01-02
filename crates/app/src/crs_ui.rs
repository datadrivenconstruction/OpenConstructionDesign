// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The coordinate system of the project in the Site window: search by name, code or country,
//! accuracy as the publisher states it, and the download of a national grid with progress and a
//! stop button. The download starts only on a press; a file already kept on disk is read
//! without the network.

#![cfg_attr(target_arch = "wasm32", allow(unused, dead_code))]

use crate::fault::Said as _;
use crate::topo::window::SiteBuf;
use crate::ui_kit as kit;
use ddc_io::site::crs::{self, Crs};
use ddc_io::site::national::{self, National};
use ddc_io::site::web::{Cache, Net, Run};
use crate::units::Units;
use ddc_ui::i18n::{Catalog, Lang};
use ddc_ui::theme::Theme;
use ddc_ui::widgets::{Button, TextField};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// Rows of the result list.
const SHOWN: usize = 8;

/// The search field and the running download.
#[derive(Default)]
pub struct State {
    pub query: String,
    pub message: String,
    job: Option<Job>,
    /// System already looked up in the cache in this session.
    looked: Option<&'static str>,
    /// A system to put into the form on the next frame (screenshots).
    pick: Option<&'static National>,
}

struct Job {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    code: &'static str,
    offline: bool,
    /// Kilobytes received and expected.
    done: usize,
    total: usize,
}

enum Msg {
    Progress(usize, usize),
    Done(Result<(), String>),
}

/// (code, name, search words) of every system on offer, national ones first. An entry that adds
/// heights to a system says which.
pub fn catalog() -> &'static [(String, String, String)] {
    static C: std::sync::OnceLock<Vec<(String, String, String)>> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        let one = |s: &&'static National| {
            let name = if s.code.contains('+') { format!("{}, {}", s.name, s.heights) } else { s.name.to_string() };
            (s.code.to_string(), name, format!("{} {} {}", s.country, s.area, s.heights))
        };
        let mut v: Vec<(String, String, String)> = national::systems().iter().map(one).collect();
        v.extend(crs::supported().into_iter().filter(|(c, _)| national::by_code(c).is_none()).map(|(c, n)| (c, n, String::new())));
        v
    })
}

/// The systems whose code, name or country holds every word of the search; a code typed in full
/// comes before names that only contain it.
pub fn search(q: &str) -> Vec<(String, String)> {
    let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return vec![];
    }
    let mut hits: Vec<(u8, String, String)> = catalog()
        .into_iter()
        .filter(|(c, n, k)| {
            let t = format!("{c} {n} {k}").to_lowercase();
            words.iter().all(|w| t.contains(w.as_str()))
        })
        .map(|(c, n, k)| {
            let exact = words.iter().any(|w| c.to_lowercase() == *w || c.rsplit(':').next() == Some(w.as_str()));
            // words that begin a word of the name come before pieces inside a code, a system of its
            // own before the same system with heights added
            let t = format!("{n} {k}").to_lowercase();
            let begins = words.iter().all(|w| t.split(|x: char| !x.is_alphanumeric()).any(|p| p.starts_with(w.as_str())));
            let rank = if exact { 0 } else { 1 + 2 * u8::from(!begins) + u8::from(c.contains('+')) };
            (rank, c.to_string(), n.to_string())
        })
        .collect();
    hits.sort_by_key(|h| h.0);
    hits.into_iter().map(|(_, c, n)| (c, n)).collect()
}

fn cache() -> Option<Cache> {
    crate::gfx::data_dir().map(|d| Cache { dir: d.join("geo_grids") })
}

/// Reads the grids of `code` from the disk when they were downloaded before; no network. The
/// caller then resolves the system, which names a grid that is still missing.
pub fn ensure(code: &str) {
    let Some(s) = national::by_code(code).filter(|s| national::installed(s).is_none()) else { return };
    let Some(c) = cache().filter(|c| national::is_cached(c, s)) else { return };
    let stop = AtomicBool::new(false);
    let run = Run { cancel: &stop, progress: &|_, _, _| {} };
    if let Ok(g) = national::load(Net { fetch: &crate::site_map::NoNet, cache: Some(&c), offline: true }, s, &run) {
        national::install(s, Arc::new(g));
    }
}

impl State {
    pub fn stop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Reads (`offline`) or downloads the grids of a system in a thread.
    #[cfg(not(target_arch = "wasm32"))]
    fn start(&mut self, s: &'static National, offline: bool) {
        if self.job.is_some() {
            return;
        }
        self.message.clear();
        let Some(cache) = cache() else {
            self.message = crate::tr("site_crs.no_folder", &[]);
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let (tx2, cancel) = (tx.clone(), Arc::new(AtomicBool::new(false)));
        let flag = cancel.clone();
        let spawned = crate::jobs::spawn_guarded(
            "geo-grid",
            move || {
                let progress = |d: usize, t: usize, _: &str| {
                    let _ = tx.send(Msg::Progress(d, t));
                };
                let run = Run { cancel: &flag, progress: &progress };
                let r = if offline && !national::is_cached(&cache, s) {
                    Ok(())
                } else {
                    crate::site_map::http()
                        .and_then(|h| national::load(Net { fetch: &h, cache: Some(&cache), offline }, s, &run))
                        .map(|g| national::install(s, Arc::new(g)))
                };
                let _ = tx.send(Msg::Done(r));
            },
            move |m| {
                let _ = tx2.send(Msg::Done(Err(m)));
            },
        );
        match spawned {
            Ok(_) => self.job = Some(Job { rx, cancel, code: s.code, offline, done: 0, total: 0 }),
            Err(e) => self.message = e.in_words(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn start(&mut self, _: &'static National, _: bool) {}

    /// The states of the section for the screenshots, no network: `<code>` chosen, `loading
    /// <code>` half way through its download, any other text typed into the search.
    pub fn demo(&mut self, arg: &str) {
        let (loading, text) = arg.strip_prefix("loading ").map_or((false, arg), |t| (true, t));
        *self = State::default();
        let Some(s) = national::by_code(text) else {
            self.query = text.to_string();
            return;
        };
        (self.pick, self.looked) = (Some(s), Some(s.code));
        if loading {
            let (tx, rx) = std::sync::mpsc::channel();
            let total = (s.sources().iter().map(|x| x.bytes).sum::<u64>() / 1000) as usize;
            let _ = tx.send(Msg::Progress(total / 2, total));
            self.job = Some(Job { rx, cancel: Arc::default(), code: s.code, offline: false, done: 0, total });
        }
    }

    /// Takes what the thread reports; true while it runs.
    pub fn poll(&mut self) -> bool {
        let Some(j) = &mut self.job else { return false };
        let mut end = None;
        while let Ok(m) = j.rx.try_recv() {
            match m {
                Msg::Progress(d, t) => (j.done, j.total) = (d, t),
                Msg::Done(r) => end = Some(r),
            }
        }
        let Some(r) = end else { return true };
        self.job = None;
        self.message = match r {
            Ok(()) => String::new(),
            Err(e) if e == "cancelled" => crate::tr("site_crs.stopped", &[]),
            Err(e) => e,
        };
        false
    }
}

/// An accuracy as every other length reads; inches finer than usual, so 1 mm does not read as nothing.
fn acc(v: f64, u: Units, lang: Lang) -> String {
    match u {
        Units::Metric => crate::units::display_length_lang(v, u, lang),
        Units::Imperial => crate::units::format_length_den(v, u, 64),
    }
}

/// Puts a system into the form. A height system of another country does not stay behind.
fn choose(b: &mut SiteBuf, code: &str, name: &str) {
    // the project keeps the horizontal and the height system in fields of their own
    b.crs_code = code.split('+').next().unwrap_or(code).to_string();
    let s = national::by_code(code);
    b.crs_name = s.map_or(name, |s| s.name).to_string();
    b.crs_vertical = s.map_or_else(String::new, |s| s.vertical.to_string());
}

/// The national system the two codes of the form stand for.
fn system_of(b: &SiteBuf) -> Option<&'static National> {
    let v = b.crs_vertical.trim().trim_start_matches("EPSG:");
    national::by_code(&if v.is_empty() { b.crs_code.trim().to_string() } else { format!("{}+{v}", b.crs_code.trim()) })
}

/// Search field, result rows, and for a national system its accuracy and grid.
pub fn section(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, st: &mut State, b: &mut SiteBuf) {
    if let Some(s) = st.pick.take() {
        choose(b, s.code, s.name);
    }
    let label = cat.t("site_crs.search");
    kit::labeled_row_id(ui, &label, |ui, lid| {
        TextField::new(&mut st.query).labelled_by(lid, &label).id_salt("site_crs.search").show(ui, th);
    });
    let weak = kit::weak(ui);
    let note = |ui: &mut egui::Ui, t: String| {
        ui.add(egui::Label::new(egui::RichText::new(t).color(weak)).wrap());
    };
    if !st.query.trim().is_empty() {
        let hits = search(&st.query);
        if hits.is_empty() {
            note(ui, cat.t("site_crs.none"));
        }
        for (code, name) in hits.iter().take(SHOWN) {
            if Button::secondary(&format!("{code}  {name}")).show(ui, th).clicked() {
                choose(b, code, name);
                st.query.clear();
            }
        }
        if hits.len() > SHOWN {
            note(ui, cat.t("site_crs.more").replace("{n}", &(hits.len() - SHOWN).to_string()));
        }
    }
    let Some(s) = system_of(b) else { return };
    let units = crate::units::active_units();
    let acc = |v: f64| acc(v, units, cat.lang);
    let mut t = match s.fit_m {
        Some((h, Some(v))) => cat.t("site_crs.fit").replace("{h}", &acc(h)).replace("{v}", &acc(v)),
        Some((h, None)) => cat.t("site_crs.fit_h").replace("{h}", &acc(h)),
        None => cat.t("site_crs.unchecked"),
    };
    for (key, v) in [("site_crs.model_h", s.model_m.0), ("site_crs.model_v", s.model_m.1)] {
        if let Some(v) = v {
            t = format!("{t} {}", cat.t(key).replace("{a}", &acc(v)));
        }
    }
    note(ui, t);
    if !s.heights.is_empty() {
        note(ui, cat.t("site_crs.heights").replace("{name}", s.heights));
    }
    if s.params_url == national::EPSG_TERMS {
        note(ui, cat.t("site_crs.epsg").replace("{url}", s.params_url));
    }
    for src in s.sources() {
        note(ui, format!("{}: {}", src.name, src.attribution));
    }
    if national::installed(s).is_some() {
        note(ui, cat.t("site_crs.ready"));
        return;
    }
    if cfg!(target_arch = "wasm32") {
        note(ui, cat.t("site_crs.desktop"));
        return;
    }
    // a grid downloaded earlier is read from the disk without a press
    if st.looked != Some(s.code) && st.job.is_none() {
        st.looked = Some(s.code);
        st.start(s, true);
    }
    match &st.job {
        Some(j) if j.code == s.code && !j.offline => {
            let mb = |k: usize| crate::units::fmt_num_lang(k as f64 / 1000.0, 1, cat.lang);
            note(ui, cat.t("site_crs.loading").replace("{done}", &mb(j.done)).replace("{total}", &mb(j.total)));
            if Button::secondary(&cat.t("site_map.cancel")).show(ui, th).clicked() {
                st.stop();
            }
        }
        Some(_) => note(ui, cat.t("site_crs.reading")),
        None => {
            note(ui, cat.t(if s.needs_grid_for_positions() { "site_crs.need" } else { "site_crs.need_h" }));
            let mb: u64 = s.sources().iter().map(|x| x.bytes).sum();
            // files of the mirror name it: the rights holders stand in the credits above
            let mut from: Vec<&str> = s.sources().iter().map(|x| if x.member.is_empty() { x.url.split('/').nth(2).unwrap_or(x.publisher) } else { x.publisher }).collect();
            from.dedup();
            let who = from.join(", ");
            let text = cat.t("site_crs.get").replace("{mb}", &crate::units::fmt_num_lang(mb as f64 / 1e6, 1, cat.lang)).replace("{who}", &who);
            if Button::primary(&text).show(ui, th).clicked() {
                st.start(s, false);
            }
        }
    }
    if !st.message.is_empty() {
        note(ui, st.message.clone());
    }
}

/// A position from one system to another, with the two systems it went between.
pub fn convert(from: &str, to: &str, x: f64, y: f64, h: Option<f64>) -> Result<(f64, f64, Option<f64>, Crs, Crs), String> {
    ensure(from);
    ensure(to);
    let (a, b) = (Crs::resolve(from)?, Crs::resolve(to)?);
    let (px, py, ph) = crs::convert3(&a, &b, x, y, h)?;
    Ok((px, py, ph, a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_is_found_by_code_name_and_country() {
        assert_eq!(search("27700")[0].0, "EPSG:27700");
        assert_eq!(search("british grid")[0].0, "EPSG:27700");
        assert_eq!(search("lv95")[0].0, "EPSG:2056");
        assert_eq!(search("epsg:25832")[0].0, "EPSG:25832");
        // the zone asked for, not a code that holds the digits
        let top: Vec<(String, String)> = search("utm 32").into_iter().take(SHOWN).collect();
        assert!(top[0].1.contains("zone 32") && ["EPSG:25832", "EPSG:32632"].iter().all(|c| top.iter().any(|h| h.0 == *c)), "{top:?}");
        assert!(search("utm 33n").len() >= 2 && search("utm 33n").iter().all(|(_, n)| n.contains("33N")));
        // by country in words and by height system; a system of its own comes before the entries with heights
        assert!(search("netherlands").iter().any(|(c, _)| c == "EPSG:28992"));
        assert!(search("germany dhhn2016").iter().any(|(c, n)| c == "EPSG:25832+7837" && n.contains("DHHN2016")));
        assert!(search("  ").is_empty() && search("no such system").is_empty());
        // every system on offer appears once
        let mut codes: Vec<String> = catalog().iter().map(|c| c.0.clone()).collect();
        let n = codes.len();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), n);
    }

    #[test]
    fn an_entry_with_heights_fills_both_fields_and_is_found_again() {
        let t = String::new;
        let mut b = SiteBuf { name: t(), north: 0.0, base: [0.0; 3], lat: 0.0, lon: 0.0, crs_code: t(), crs_name: t(), crs_vertical: t() };
        choose(&mut b, "EPSG:25832+7837", "shown name");
        assert_eq!((b.crs_code.as_str(), b.crs_vertical.as_str(), b.crs_name.as_str()), ("EPSG:25832", "EPSG:7837", "ETRS89 / UTM zone 32N"));
        assert_eq!(system_of(&b).unwrap().code, "EPSG:25832+7837");
        b.crs_vertical.clear();
        assert!(system_of(&b).is_none());
        choose(&mut b, "EPSG:28992", "x");
        assert_eq!((b.crs_vertical.as_str(), system_of(&b).unwrap().fit_m), ("EPSG:5709", None));
    }

    #[test]
    fn accuracy_reads_in_the_units_and_language_of_the_project() {
        let all = [0.001, 0.002, 0.01, 0.1];
        let metric = all.map(|v| acc(v, Units::Metric, Lang::En));
        assert_eq!(metric, ["1\u{a0}mm", "2\u{a0}mm", "10\u{a0}mm", "100\u{a0}mm"]);
        assert_eq!(acc(0.002, Units::Metric, Lang::Ru), "2\u{a0}мм");
        assert_eq!(acc(0.001, Units::Imperial, Lang::En), "0'-0 3/64\"");
        assert_eq!(acc(0.1, Units::Imperial, Lang::En), "0'-3 15/16\"");
    }
}
