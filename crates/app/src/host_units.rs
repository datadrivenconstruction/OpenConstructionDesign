// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Measurement system of the computer: feet and inches only for the US and Liberia, metres
//! when unclear. Only the window asks (`detect`); the command line and tests stay metric.

use std::sync::atomic::{AtomicBool, Ordering};

static IMPERIAL: AtomicBool = AtomicBool::new(false);

pub fn detect() {
    IMPERIAL.store(read(), Ordering::Relaxed);
}

pub(crate) fn imperial() -> bool {
    IMPERIAL.load(Ordering::Relaxed)
}

/// `en_US.UTF-8`, `en-US`, `es-Latn-US`: the region is the US or Liberia.
#[cfg_attr(all(windows, not(test)), allow(dead_code))]
fn us_region(tag: &str) -> bool {
    let tag = tag.split(['.', '@']).next().unwrap_or("");
    tag.split(['-', '_'])
        .skip(1)
        .any(|p| p.eq_ignore_ascii_case("US") || p.eq_ignore_ascii_case("LR"))
}

/// A time zone of the US or of Liberia.
#[cfg_attr(not(any(test, target_arch = "wasm32", all(unix, not(target_os = "macos")))), allow(dead_code))]
fn us_zone(zone: &str) -> bool {
    const CITIES: [&str; 16] = [
        "New_York", "Chicago", "Denver", "Phoenix", "Los_Angeles", "Anchorage", "Adak", "Juneau", "Sitka",
        "Metlakatla", "Yakutat", "Nome", "Boise", "Detroit", "Menominee", "Indianapolis",
    ];
    let z = zone.trim().trim_start_matches(':');
    let z = z.rsplit_once("zoneinfo/").map_or(z, |p| p.1);
    z.starts_with("US/")
        || matches!(z, "Pacific/Honolulu" | "Africa/Monrovia")
        || z.strip_prefix("America/").is_some_and(|c| {
            CITIES.contains(&c) || ["Indiana/", "Kentucky/", "North_Dakota/"].iter().any(|p| c.starts_with(p))
        })
}

/// A language such as `en_US` is also the choice of many outside the US: only the measurement
/// variable decides alone, otherwise the time zone has to agree.
#[cfg_attr(not(any(test, all(unix, not(target_os = "macos")))), allow(dead_code))]
fn unix_imperial(var: impl Fn(&str) -> Option<String>, zone: Option<&str>) -> bool {
    let set = ["LC_ALL", "LC_MEASUREMENT", "LANG"]
        .iter()
        .filter_map(|k| var(k).map(|v| (*k, v)))
        .find(|(_, v)| !matches!(v.split('.').next().unwrap_or(""), "" | "C" | "POSIX"));
    set.is_some_and(|(k, v)| us_region(&v) && (k == "LC_MEASUREMENT" || zone.is_some_and(us_zone)))
}

#[cfg(windows)]
fn read() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocaleInfoEx(locale: *const u16, kind: u32, data: *mut u16, len: i32) -> i32;
        fn GetUserDefaultLocaleName(name: *mut u16, len: i32) -> i32;
    }
    const LOCALE_IMEASURE: u32 = 0x000D;
    let mut buf = [0u16; 85];
    // SAFETY: both write at most `len` UTF-16 units into `buf`; a null locale is the user's
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), LOCALE_IMEASURE, buf.as_mut_ptr(), buf.len() as i32) };
    if n > 1 && buf[0] == u16::from(b'1') {
        return true;
    }
    // SAFETY: as above
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    n > 1 && String::from_utf16_lossy(&buf[..n as usize - 1]).ends_with("-LR")
}

#[cfg(target_os = "macos")]
fn read() -> bool {
    let read = |key: &str| {
        std::process::Command::new("/usr/bin/defaults")
            .args(["read", "-g", key])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    match read("AppleMeasurementUnits").as_deref() {
        Some("Inches") => true,
        Some("Centimeters") => false,
        _ => read("AppleLocale").is_some_and(|l| !l.contains("measure=metric") && us_region(&l)),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn read() -> bool {
    let zone = std::env::var("TZ")
        .ok()
        .or_else(|| std::fs::read_link("/etc/localtime").ok().map(|p| p.to_string_lossy().into_owned()))
        .or_else(|| std::fs::read_to_string("/etc/timezone").ok());
    unix_imperial(|k| std::env::var(k).ok(), zone.as_deref())
}

#[cfg(target_arch = "wasm32")]
fn read() -> bool {
    let language = web_sys::window().and_then(|w| w.navigator().language());
    let options = js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &js_sys::Object::new()).resolved_options();
    let zone = js_sys::Reflect::get(&options, &"timeZone".into()).ok().and_then(|z| z.as_string());
    language.is_some_and(|l| us_region(&l)) && zone.is_some_and(|z| us_zone(&z))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_us_and_liberia_measure_in_feet() {
        for t in ["en-US", "en_US.UTF-8", "es-Latn-US", "en_LR"] {
            assert!(super::us_region(t), "{t}");
        }
        for t in ["en", "en-GB", "de_DE.UTF-8", "C", "", "us"] {
            assert!(!super::us_region(t), "{t}");
        }
    }

    #[test]
    fn an_english_language_alone_gives_no_feet_outside_the_us() {
        let env = |pairs: &'static [(&str, &str)]| move |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| p.1.to_string());
        let lang: &[(&str, &str)] = &[("LANG", "en_US.UTF-8")];
        assert!(!super::unix_imperial(env(lang), Some("/usr/share/zoneinfo/Europe/Berlin")));
        assert!(!super::unix_imperial(env(lang), None), "unclear is metres");
        assert!(super::unix_imperial(env(lang), Some("America/Chicago")));
        assert!(!super::unix_imperial(env(lang), Some("America/Toronto")));
        let set: &[(&str, &str)] = &[("LANG", "de_DE.UTF-8"), ("LC_MEASUREMENT", "en_US.UTF-8")];
        assert!(super::unix_imperial(env(set), Some("Europe/Berlin")));
    }
}
