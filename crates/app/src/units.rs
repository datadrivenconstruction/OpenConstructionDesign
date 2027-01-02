// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Units and length-input parsing: metric (bare number = mm) and imperial (bare number = inches), both first-class.
//! Internally everything is in metres.

use crate::expr_field::Scope;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Units {
    #[default]
    Metric,
    Imperial,
}

impl Units {
    /// See [`Units::of_key`].
    pub fn key(self) -> &'static str {
        match self {
            Units::Metric => "metric",
            Units::Imperial => "imperial",
        }
    }

    /// The word a project stores for its display units.
    pub fn of_key(key: &str) -> Option<Units> {
        match key {
            "metric" => Some(Units::Metric),
            "imperial" => Some(Units::Imperial),
            _ => None,
        }
    }
}

pub const FOOT: f64 = 0.3048;
pub const INCH: f64 = 0.0254;
pub(crate) const MAX_LEN: f64 = 1000.0;
/// Farthest coordinate of a typed point, m: a site may lie far from the zero of the project.
const MAX_COORD: f64 = 1e9;

#[derive(Clone, Debug, PartialEq)]
pub enum InputError {
    Empty,
    /// Not a number; character position (1-based).
    NotNumber(usize),
    UnknownUnit(String),
    NonPositive,
    TooLarge,
    BadAngle,
    /// Name is not a project parameter.
    UnknownName(String),
    /// Parameter formulas refer to each other; carries the name where the loop closed.
    Cycle(String),
    /// Malformed expression; position from 1.
    BadExpr(usize),
    /// Division by zero; position from 1.
    DivZero(usize),
    /// English comma that is not a thousands group (`1,5`): refused, the user types a point.
    CommaDecimal,
    /// Russian `6000,4000`: a comma between two whole numbers of 3+ digits was the old pair
    /// form; refused instead of being read as 6000.4.
    OldPair,
}

impl InputError {
    /// Message in an explicit language (`Display` uses the UI language).
    pub fn text(&self, ru: bool) -> String {
        let t = |k: &str, a: &[(&str, &str)]| crate::tr_lang(ru, k, a);
        match self {
            Self::Empty => t("unit_fmt.units.empty", &[]),
            Self::NotNumber(p) => t("unit_fmt.units.not_number", &[("p", p.to_string().as_str())]),
            Self::UnknownUnit(u) => t("unit_fmt.units.unknown_unit", &[("u", u.as_str())]),
            Self::NonPositive => t("unit_fmt.units.non_positive", &[]),
            Self::TooLarge => t("unit_fmt.units.too_large", &[("max", MAX_LEN.to_string().as_str())]),
            Self::BadAngle => t("unit_fmt.units.bad_angle", &[]),
            Self::UnknownName(n) => format!("unknown name \"{n}\""),
            Self::Cycle(n) => format!("formula loop at \"{n}\""),
            Self::BadExpr(p) => format!("bad expression at {p}"),
            Self::DivZero(p) => format!("division by zero at {p}"),
            Self::CommaDecimal => t("decimal_input.comma_decimal", &[]),
            Self::OldPair => t("pair_input.old_pair", &[]),
        }
    }
}

/// The fields a typed length or angle goes into; each has a catalog name (`unit_fmt.field.*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UnitField {
    Distance,
    Elevation,
    Offset,
    Value,
}

impl UnitField {
    pub const ALL: [UnitField; 4] = [Self::Distance, Self::Elevation, Self::Offset, Self::Value];
    pub fn key(self) -> &'static str {
        match self {
            Self::Distance => "unit_fmt.field.distance",
            Self::Elevation => "unit_fmt.field.elevation",
            Self::Offset => "unit_fmt.field.offset",
            Self::Value => "unit_fmt.field.value",
        }
    }
}

/// "{field}: {why}": the one shape of a refusal that names the field it belongs to.
pub fn named_reason(ru: bool, field: &str, why: &str) -> String {
    crate::tr_lang(ru, "unit_fmt.units.in_field", &[("field", field), ("why", why)])
}

impl InputError {
    /// The one text of a refused typed value: the field it was typed into, then the reason.
    /// Every input path shows its refusals through this (or names the field in its own sentence).
    pub fn in_field(&self, field: &str, ru: bool) -> String {
        named_reason(ru, field, &self.text(ru))
    }

    pub fn in_unit_field(&self, f: UnitField, ru: bool) -> String {
        self.in_field(&crate::tr_lang(ru, f.key(), &[]), ru)
    }
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(crate::ui_is_ru()))
    }
}

/// What the user typed in the tool prompt.
#[derive(Clone, Debug, PartialEq)]
pub enum Typed {
    /// Length (m) and an optional angle (degrees from +X, counter-clockwise).
    Polar(Option<f64>, Option<f64>),
    /// Offset `@dx,dy` or rectangle size `w,h` (m).
    Pair(f64, f64),
}

/// Longest text a canvas entry takes, bytes.
pub const TYPED_MAX: usize = 64;

/// Does a canvas tool take `c` into its typed text `buf`? Only a character a value can begin with
/// opens the text, so a tool keeps its letter keys and Space; after that every character goes in
/// and the parser refuses the text with a reason. A dropped character would make another number.
pub fn typed_char(buf: &str, c: char) -> bool {
    if c.is_control() || buf.len() + c.len_utf8() > TYPED_MAX {
        return false;
    }
    let opens = |c: char| c.is_ascii_digit() || ".,-+(@<=;".contains(c);
    !buf.is_empty() || c == '\u{2212}' || ddc_ui::numparse::fold_digits(c.encode_utf8(&mut [0; 4])).chars().all(opens)
}

/// Separator of the two values of a typed pair (`@1000;500`, `6000;4000`); the same `;` splits
/// count and step in the array bars. A comma is never a pair separator: it is a decimal mark in
/// Russian and a thousands group in English.
pub const PAIR_SEP: char = ';';

/// `3500`, `3500<90`, `<45`, `@1000;500`, `6000;4000`, numbers in the locale of `mark`.
pub fn parse_typed(s: &str, u: Units, mark: DecimalMark) -> Result<Typed, InputError> {
    parse_typed_in(s, u, &Scope::none(), mark)
}

/// [`parse_typed`] for a drawing tool. The pair of a `first` point is its place in the plan of the
/// model, not a length, so it may lie farther than the longest element.
pub fn parse_typed_point(s: &str, u: Units, mark: DecimalMark, first: bool) -> Result<Typed, InputError> {
    let t = s.trim();
    match t.strip_prefix('@').unwrap_or(t).split_once(PAIR_SEP).filter(|_| first) {
        Some((x, y)) => {
            let at = |v: &str| signed_lang_lim(v, u, &Scope::none(), mark, MAX_COORD);
            Ok(Typed::Pair(at(x)?, at(y)?))
        }
        None => parse_typed(s, u, mark),
    }
}

/// Like [`parse_typed`], with project parameter names and `* / ( )` in every number.
pub fn parse_typed_in(s: &str, u: Units, sc: &Scope, mark: DecimalMark) -> Result<Typed, InputError> {
    let t = s.trim();
    if t.is_empty() {
        return Err(InputError::Empty);
    }
    let t = t.strip_prefix('@').unwrap_or(t);
    if let Some((a, b)) = t.split_once(PAIR_SEP) {
        return Ok(Typed::Pair(signed_lang(a, u, sc, mark)?, signed_lang(b, u, sc, mark)?));
    }
    let (len, ang) = match t.split_once('<') {
        Some((l, a)) => (l.trim(), Some(a.trim())),
        None => (t, None),
    };
    if mark == DecimalMark::Comma && looks_like_old_pair(len) {
        return Err(InputError::OldPair);
    }
    let len = if len.is_empty() {
        None
    } else {
        Some(parse_edit_length_lang(len, u, sc, mark)?)
    };
    let ang = match ang {
        Some(a) => Some(
            parse_locale_number(a.strip_suffix('\u{b0}').unwrap_or(a).trim(), mark).map_err(|e| match e {
                NumError::CommaDecimal => InputError::CommaDecimal,
                _ => InputError::BadAngle,
            })?,
        ),
        None => None,
    };
    if ang.is_some_and(|a| !a.is_finite()) {
        return Err(InputError::BadAngle);
    }
    if len.is_none() && ang.is_none() {
        return Err(InputError::Empty);
    }
    Ok(Typed::Polar(len, ang))
}

/// Positive length in metres.
pub fn parse_length(s: &str, u: Units) -> Result<f64, InputError> {
    parse_length_in(s, u, &Scope::none())
}

/// Positive length in metres; the text may use `* / ( )` and project parameter names.
pub fn parse_length_in(s: &str, u: Units, sc: &Scope) -> Result<f64, InputError> {
    let v = parse_signed(s, u, sc)?;
    if v <= 0.0 {
        Err(InputError::NonPositive)
    } else {
        Ok(v)
    }
}

/// Sum/difference of terms: `3000+150`, `12'6"-1"`.
fn parse_signed(s: &str, u: Units, sc: &Scope) -> Result<f64, InputError> {
    parse_signed_lim(s, u, sc, MAX_LEN)
}

/// Signed length in metres (a leading minus is kept); callers refuse non-positive values themselves.
pub(crate) fn parse_signed_len(s: &str, u: Units) -> Result<f64, InputError> {
    parse_signed(s, u, &Scope::none())
}

/// Signed length in metres of any size (levels warn instead of refusing far values).
pub fn parse_signed_unbounded(s: &str, u: Units) -> Result<f64, InputError> {
    parse_signed_lim(s, u, &Scope::none(), f64::MAX)
}

fn parse_signed_lim(s: &str, u: Units, sc: &Scope, lim: f64) -> Result<f64, InputError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(InputError::Empty);
    }
    if crate::expr_field::needs_expr(s, u, sc) {
        return crate::expr_field::eval(s, crate::expr_field::Dom::Length(u), sc);
    }
    let mut total = 0.0;
    let mut start = 0;
    let mut sign = 1.0;
    let b = s.as_bytes();
    for i in 0..=b.len() {
        let end = i == b.len();
        if end || ((b[i] == b'+' || b[i] == b'-') && i > 0 && is_operator(b, i)) {
            // `12'-6"` — a hyphen after feet separates feet from inches rather than subtracting.
            let term = &s[start..i];
            let (sg, term_s, off) = match term.trim_start().strip_prefix('-') {
                Some(r) if start == 0 => (-1.0, r, start + term.len() - r.len()),
                _ => (1.0, term, start),
            };
            total += sign * sg * term_value(term_s, u, off)?;
            if !end {
                sign = if b[i] == b'+' { 1.0 } else { -1.0 };
                start = i + 1;
            }
        }
    }
    if total.abs() > lim {
        return Err(InputError::TooLarge);
    }
    Ok(total)
}

/// The sign at position `i` is an operator, not part of `12'-6"` or an exponent like `1e-3`.
pub(crate) fn is_operator(b: &[u8], i: usize) -> bool {
    let Some(p) = b[..i].iter().rposition(|&c| c != b' ') else {
        return false;
    };
    if b[p] == b'\'' {
        return false;
    }
    let exp = matches!(b[p], b'e' | b'E')
        && p == i - 1
        && p > 0
        && (b[p - 1].is_ascii_digit() || b[p - 1] == b'.')
        && b.get(i + 1).is_some_and(u8::is_ascii_digit);
    !exp
}

/// Start of the unit: the first letter, except an exponent `e5`/`e-5` inside a number.
pub(crate) fn unit_start(t: &str) -> usize {
    let cs: Vec<(usize, char)> = t.char_indices().collect();
    for (k, &(i, c)) in cs.iter().enumerate() {
        if !c.is_alphabetic() && c != '°' {
            continue;
        }
        if matches!(c, 'e' | 'E') && k > 0 && (cs[k - 1].1.is_ascii_digit() || cs[k - 1].1 == '.') {
            let d = match cs.get(k + 1).map(|x| x.1) {
                Some('+' | '-') => cs.get(k + 2),
                _ => cs.get(k + 1),
            };
            if d.is_some_and(|x| x.1.is_ascii_digit()) {
                continue;
            }
        }
        return i;
    }
    t.len()
}

pub(crate) fn term_value(t: &str, u: Units, off: usize) -> Result<f64, InputError> {
    let lead = t.len() - t.trim_start().len();
    let t = t.trim();
    let off = off + lead;
    if t.is_empty() {
        return Err(InputError::NotNumber(off + 1));
    }
    if t.contains('\'') || t.contains('"') {
        return imperial(t, off);
    }
    if u == Units::Imperial && t.contains('/') && unit_start(t) == t.len() {
        return imperial(t, off);
    }
    let split = unit_start(t);
    let (num, unit) = (t[..split].trim(), t[split..].trim());
    let v = number(num, off)?;
    let k = match (unit, u) {
        // by division: 2800 * 0.001 gives 2.8000000000000003 and would settle in the model
        ("", Units::Metric) | ("mm", _) | ("\u{43c}\u{43c}", _) => return Ok(v / 1000.0),
        ("cm", _) | ("\u{441}\u{43c}", _) => return Ok(v / 100.0),
        ("m", _) | ("\u{43c}", _) => 1.0,
        ("", Units::Imperial) | ("in", _) => INCH,
        ("ft", _) => FOOT,
        (x, _) => return Err(InputError::UnknownUnit(x.into())),
    };
    Ok(v * k)
}

/// `12'6"`, `12'-6"`, `12'`, `6"`, `6 1/2"`, `12'6`.
fn imperial(t: &str, off: usize) -> Result<f64, InputError> {
    let (ft, rest, roff) = match t.find('\'') {
        Some(i) => (number(t[..i].trim(), off)?, &t[i + 1..], off + i + 1),
        None => (0.0, t, off),
    };
    let r = rest.trim().trim_start_matches('-').trim();
    let r = r.strip_suffix('"').unwrap_or(r).trim();
    let inch = if r.is_empty() {
        0.0
    } else {
        let mut v = 0.0;
        for part in r.split_whitespace() {
            v += match part.split_once('/') {
                Some((n, d)) => {
                    let d = number(d, roff)?;
                    if d == 0.0 {
                        return Err(InputError::NotNumber(roff + 1));
                    }
                    number(n, roff)? / d
                }
                None => number(part, roff)?,
            };
        }
        v
    };
    Ok(ft * FOOT + inch * INCH)
}

fn number(s: &str, off: usize) -> Result<f64, InputError> {
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() && !s.starts_with(['+', '-']) => Ok(v),
        _ => {
            let mut dot = false;
            let bad = s
                .char_indices()
                .find(|&(_, c)| {
                    let second_dot = c == '.' && dot;
                    dot |= c == '.';
                    second_dot || !(c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
                })
                .map_or(0, |(i, _)| i);
            Err(InputError::NotNumber(off + bad + 1))
        }
    }
}

/// Length label: metric — mm, imperial — feet-inches with 1/8" precision.
/// Fixed-point number for display; never prints negative zero ("-0.000" → "0.000").
pub fn fmt_fixed(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    match s.strip_prefix('-') {
        Some(rest) if rest.bytes().all(|b| b == b'0' || b == b'.') => rest.to_string(),
        _ => s,
    }
}

/// Display number in the UI language: `1,234.5` (en), `1.234,5` (de), `1 234,5` (ru, no-break).
/// Display only; stored and exported values keep their plain numeric form.
pub fn fmt_num(v: f64, decimals: usize) -> String {
    fmt_num_lang(v, decimals, crate::ui_lang())
}

pub use ddc_ui::i18n::Lang;
pub use ddc_ui::widgets::NumberFormat;

/// Language of a caller that still threads the Russian flag instead of a `Lang`.
pub fn lang_of(ru: bool) -> Lang {
    if ru {
        Lang::Ru
    } else {
        Lang::En
    }
}

/// Field-safe number style of a decimal mark: comma with no-break space groups, or `1,234.5`.
/// A point never groups a comma decimal here, so the text reads back with the same mark.
pub fn mark_format(mark: DecimalMark) -> NumberFormat {
    match mark {
        DecimalMark::Comma => NumberFormat { decimal: ',', group: Some('\u{a0}') },
        DecimalMark::Point => NumberFormat { decimal: '.', group: Some(',') },
    }
}

/// Number with a decimal comma and no-break space groups: `1 234,5`.
pub fn fmt_num_comma(v: f64, decimals: usize) -> String {
    ddc_ui::widgets::field::format_number(v, decimals, mark_format(DecimalMark::Comma))
}

/// Decimal places for display: one rule per quantity across the whole application
/// (properties, status, plan, XLSX cell format).
/// Defaults; the user changes them in "Settings → Precision" (`set_precision`).
pub const AREA_DECIMALS: usize = 2;
pub const VOLUME_DECIMALS: usize = 3;
pub const PERCENT_DECIMALS: usize = 1;
const MAX_DECIMALS: usize = 6;

static AREA_DEC: AtomicUsize = AtomicUsize::new(AREA_DECIMALS);
static VOLUME_DEC: AtomicUsize = AtomicUsize::new(VOLUME_DECIMALS);

/// Current display precision (area, volume) — shared by the whole application.
pub fn precision() -> (usize, usize) {
    match look() {
        Some(l) => (l.area, l.volume),
        None => (AREA_DEC.load(Relaxed), VOLUME_DEC.load(Relaxed)),
    }
}

pub fn set_precision(area: usize, volume: usize) {
    AREA_DEC.store(area.min(MAX_DECIMALS), Relaxed);
    VOLUME_DEC.store(volume.min(MAX_DECIMALS), Relaxed);
}

/// Metric length fields show whole millimetres unless the project asks for more.
pub const LENGTH_DECIMALS: usize = 0;
static LEN_DEC: AtomicUsize = AtomicUsize::new(LENGTH_DECIMALS);

/// Decimals of a metric length shown in a field (imperial uses the fraction denominator).
pub fn length_decimals() -> usize {
    look().map_or_else(|| LEN_DEC.load(Relaxed), |l| l.length)
}

pub fn set_length_decimals(d: usize) {
    LEN_DEC.store(d.min(3), Relaxed);
}

/// Field text of a length at a given display precision: `dec` decimals of a millimetre
/// (trailing zeros dropped) or 1/`den` inch. Display only; the stored value is never rounded.
pub fn shown_length(m: f64, u: Units, mark: DecimalMark, dec: usize, den: usize) -> String {
    match u {
        Units::Metric => {
            let (s, point) = match mark {
                DecimalMark::Comma => (fmt_num_comma(m * 1000.0, dec), ','),
                DecimalMark::Point => (fmt_num_en(m * 1000.0, dec), '.'),
            };
            if s.contains(point) {
                s.trim_end_matches('0').trim_end_matches(point).to_string()
            } else {
                s
            }
        }
        Units::Imperial => format_length_den(m, u, den),
    }
}

static FRAC_DEN: AtomicUsize = AtomicUsize::new(DEFAULT_FRAC);
/// Setting: show areas below 1 ft² in in² (otherwise ft² with extra digits).
static SMALL_AREA_IN2: AtomicBool = AtomicBool::new(false);

fn small_area_in2() -> bool {
    look().map_or_else(|| SMALL_AREA_IN2.load(Relaxed), |l| l.small_in2)
}

/// Every setting the written numbers and words depend on, as it was when a job began. While a
/// [`Look::enter`] guard lives, its thread reads these and not the live settings.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    pub units: Units,
    pub mark: DecimalMark,
    pub lang: ddc_ui::i18n::Lang,
    pub area: usize,
    pub volume: usize,
    pub length: usize,
    pub frac: usize,
    pub small_in2: bool,
}

thread_local! {
    static LOOK: std::cell::Cell<Option<Look>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn look() -> Option<Look> {
    LOOK.with(|c| c.get())
}

/// Puts back what the thread had before [`Look::enter`].
pub(crate) struct LookGuard(Option<Look>, Units, Option<DecimalMark>);

impl Drop for LookGuard {
    fn drop(&mut self) {
        LOOK.with(|c| c.set(self.0));
        ACTIVE_UNITS.with(|c| c.set(self.1));
        UI_MARK.with(|c| c.set(self.2));
    }
}

impl Look {
    pub(crate) fn now() -> Self {
        let (area, volume) = precision();
        Self {
            units: active_units(),
            mark: ui_decimal_mark(),
            lang: crate::ui_lang(),
            area,
            volume,
            length: length_decimals(),
            frac: frac_denominator(),
            small_in2: small_area_in2(),
        }
    }

    pub(crate) fn enter(self) -> LookGuard {
        LookGuard(
            LOOK.with(|c| c.replace(Some(self))),
            ACTIVE_UNITS.with(|c| c.replace(self.units)),
            UI_MARK.with(|c| c.replace(Some(self.mark))),
        )
    }
}

pub fn set_small_area_in2(on: bool) {
    SMALL_AREA_IN2.store(on, Relaxed);
}

thread_local! {
    // Project units live in the UI thread (its `Editor::set_units`), not process-wide:
    // parallel tests and background threads do not see another thread's system.
    static ACTIVE_UNITS: std::cell::Cell<Units> = const { std::cell::Cell::new(Units::Metric) };
}

/// Project unit system for area/volume (lengths receive it as a parameter).
pub fn set_active_units(u: Units) {
    ACTIVE_UNITS.with(|c| c.set(u));
}

pub fn active_units() -> Units {
    ACTIVE_UNITS.with(|c| c.get())
}

/// Inch fraction denominator: a power of two, 2…256.
pub const FRAC_DENOMS: [usize; 8] = [2, 4, 8, 16, 32, 64, 128, 256];
pub const DEFAULT_FRAC: usize = 8;

/// Valid denominator (invalid input → 8).
pub fn clamp_frac(d: usize) -> usize {
    if FRAC_DENOMS.contains(&d) {
        d
    } else {
        DEFAULT_FRAC
    }
}

pub fn frac_denominator() -> usize {
    look().map_or_else(|| FRAC_DEN.load(Relaxed), |l| l.frac)
}

pub fn set_frac_denominator(d: usize) {
    FRAC_DEN.store(clamp_frac(d), Relaxed);
}

const FT2: f64 = FOOT * FOOT;
const IN2: f64 = INCH * INCH;
const FT3: f64 = FT2 * FOOT;

/// English-style number: «1,234.57» (imperial quantities keep it in every language).
pub fn fmt_num_en(v: f64, decimals: usize) -> String {
    ddc_ui::widgets::field::format_number(v, decimals, mark_format(DecimalMark::Point))
}

/// Area in the display units of system `u` (m² or ft²) — for table columns and export.
pub fn area_in_units(m2: f64, u: Units) -> f64 {
    match u {
        Units::Metric => m2,
        Units::Imperial => m2 / FT2,
    }
}

/// Volume in the display units of system `u` (m³ or ft³).
pub fn volume_in_units(m3: f64, u: Units) -> f64 {
    match u {
        Units::Metric => m3,
        Units::Imperial => m3 / FT3,
    }
}

/// Area in system `u`: "12,35 m²" (unit localized) / "132.90 ft²". Below 1 ft²: two extra digits
/// or (setting) in "in²".
pub fn fmt_area_in(m2: f64, u: Units) -> String {
    fmt_area_with(m2, u, precision().0, small_area_in2())
}

pub fn fmt_area_with(m2: f64, u: Units, d: usize, small_in2: bool) -> String {
    fmt_area_lang(m2, u, d, small_in2, crate::ui_lang())
}

/// Area in the project units for an explicit language (global precision and small-area setting).
pub fn fmt_area_in_lang(m2: f64, u: Units, lang: Lang) -> String {
    fmt_area_lang(m2, u, precision().0, small_area_in2(), lang)
}

/// Number in the style of the language (`data/number_formats.json`): `1,234.5`, `1.234,5`, `1 234,5`.
pub fn fmt_num_lang(v: f64, d: usize, lang: Lang) -> String {
    ddc_ui::widgets::field::format_number(v, d, NumberFormat::for_lang(lang))
}

/// Decimals, at most three, that show `v` without a trailing zero.
pub fn decimals_of(v: f64) -> usize {
    (0..3).find(|&d| (v - fmt_fixed(v, d).parse::<f64>().unwrap_or(v)).abs() < 5e-4).unwrap_or(3)
}

/// A typed length as it was read: like [`display_length_lang`], but a fraction is never rounded away.
pub fn read_length_lang(m: f64, u: Units, lang: Lang) -> String {
    match u {
        Units::Metric => {
            let n = fmt_num_lang(m * 1000.0, decimals_of(m * 1000.0), lang);
            format!("{n}\u{a0}{}", crate::tr_str_in(lang, "unit_fmt.unit.mm"))
        }
        Units::Imperial => display_length_lang(m, u, lang),
    }
}

/// Plain fixed-point text (no grouping) with the decimal mark of `mark`, for editable fields.
pub fn fmt_fixed_mark(v: f64, d: usize, mark: DecimalMark) -> String {
    let s = fmt_fixed(v, d);
    match mark {
        DecimalMark::Comma => s.replace('.', ","),
        DecimalMark::Point => s,
    }
}

/// As `fmt_area_with`, with the unit name and the number style in an explicit language.
pub fn fmt_area_lang(m2: f64, u: Units, d: usize, small_in2: bool, lang: Lang) -> String {
    match u {
        Units::Metric => format!("{}\u{a0}{}", fmt_num_lang(m2, d, lang), crate::tr_str_in(lang, "unit_fmt.unit.m2")),
        Units::Imperial if m2.abs() < FT2 && m2 != 0.0 => {
            if small_in2 {
                format!("{}\u{a0}in²", fmt_num_en(m2 / IN2, d))
            } else {
                format!(
                    "{}\u{a0}ft²",
                    fmt_num_en(m2 / FT2, (d + 2).min(MAX_DECIMALS))
                )
            }
        }
        Units::Imperial => format!("{}\u{a0}ft²", fmt_num_en(m2 / FT2, d)),
    }
}

/// Volume in system `u`: "1,234 m³" (unit localized) / "43.570 ft³"; a small one as [`fmt_volume_auto`].
pub fn fmt_volume_in(m3: f64, u: Units) -> String {
    fmt_volume_auto(m3, u, precision().1, crate::ui_lang())
}

/// Units below m³ / ft³: factor from m³, the smallest magnitude shown in it, name.
const SMALL_METRIC: [(f64, f64, &str); 3] =
    [(1e3, 1.0, "unit_fmt.unit.l"), (1e6, 0.1, "unit_fmt.unit.cm3"), (1e9, 0.0, "unit_fmt.unit.mm3")];

/// The volume keeps two or more digits in m³ (ft³) at `d` decimals.
fn whole_unit_holds(m3: f64, u: Units, d: usize) -> bool {
    volume_in_units(m3.abs(), u) >= 10f64.powi(1 - d as i32).min(1.0)
}

/// Decimals that leave `v` three digits: 95.5, 9.55, 0.955.
fn three_digits(v: f64) -> usize {
    (2 - v.abs().max(1e-3).log10().floor() as i32).clamp(0, MAX_DECIMALS as i32) as usize
}

/// Volume with `d` decimals, and one that they would round away in the next smaller unit that
/// holds it: "0.250 m³", "8.20 L", "95.5 cm³", "40.0 mm³" / "0.250 ft³", "5.83 in³".
pub fn fmt_volume_auto(m3: f64, u: Units, d: usize, lang: Lang) -> String {
    match small_volume(m3, u, d, lang) {
        None => fmt_volume_lang(m3, u, d, lang),
        Some((v, d, unit)) if u == Units::Metric => format!("{}\u{a0}{unit}", fmt_num_lang(v, d, lang)),
        Some((v, d, unit)) => format!("{}\u{a0}{unit}", fmt_num_en(v, d)),
    }
}

/// A volume that `d` decimals of m³ (ft³) would round away: its value, decimals and unit name.
pub fn small_volume(m3: f64, u: Units, d: usize, lang: Lang) -> Option<(f64, usize, &'static str)> {
    if m3.abs() < 1e-15 || !m3.is_finite() || whole_unit_holds(m3, u, d) {
        return None;
    }
    let (v, unit) = match u {
        Units::Metric => SMALL_METRIC
            .iter()
            .map(|(k, least, key)| (m3 * k, *least, *key))
            .find(|(v, least, _)| v.abs() >= *least)
            .map(|(v, _, key)| (v, crate::tr_str_in(lang, key)))?,
        Units::Imperial => (m3 / (IN2 * INCH), "in³"),
    };
    Some((v, three_digits(v), unit))
}

/// m³ in one unit of a small volume, by the name a cell shows: `cm³`, `mm³`, `in³`, also with a
/// plain 3.
pub fn small_volume_factor(word: &str, lang: Lang) -> Option<f64> {
    let plain = |s: &str| s.to_lowercase().replace('³', "3");
    let word = plain(word);
    if word == "in3" {
        return Some(IN2 * INCH);
    }
    let named = |key: &'static str| [lang, Lang::En].iter().any(|l| plain(crate::tr_str_in(*l, key)) == word);
    SMALL_METRIC.iter().find(|s| named(s.2)).map(|s| 1.0 / s.0)
}

/// Decimals a volume column needs so that `m3` keeps three digits in its m³ (ft³).
pub fn volume_places(m3: f64, u: Units, d: usize) -> usize {
    let v = volume_in_units(m3, u);
    if v.abs() < 1e-15 || !v.is_finite() || whole_unit_holds(m3, u, d) {
        return d;
    }
    ((2.0 - v.abs().log10().floor()) as usize).clamp(d, 12)
}

/// Volume with `d` decimals and the unit name in an explicit language.
pub fn fmt_volume_lang(m3: f64, u: Units, d: usize, lang: Lang) -> String {
    match u {
        Units::Metric => format!("{}\u{a0}{}", fmt_num_lang(m3, d, lang), crate::tr_str_in(lang, "unit_fmt.unit.m3")),
        Units::Imperial => format!("{}\u{a0}ft³", fmt_num_en(m3 / FT3, d)),
    }
}

/// Area: "12,35 m²" (or ft² in an imperial project).
pub fn fmt_area(m2: f64) -> String {
    fmt_area_in(m2, active_units())
}

/// Volume: "1,234 m³" (or ft³ in an imperial project).
pub fn fmt_volume(m3: f64) -> String {
    fmt_volume_in(m3, active_units())
}

/// A field left as it was filled keeps its exact value: the first of `stored` that `show` writes
/// as `text`. None: the text was typed, read it.
pub fn kept(text: &str, stored: impl IntoIterator<Item = f64>, show: impl Fn(f64) -> String) -> Option<f64> {
    stored.into_iter().find(|&v| show(v) == text.trim())
}

/// Length without a unit for an input field: "3 000" (mm) / "9'-10 1/8""; parsed by `parse_length`.
pub fn edit_length(m: f64, u: Units) -> String {
    edit_length_den(m, u, frac_denominator())
}

/// `edit_length` with an explicit denominator: rounds to 1/den inch, carrying into inches and feet.
pub fn edit_length_den(m: f64, u: Units, den: usize) -> String {
    edit_length_den_mark(m, u, den, ui_decimal_mark())
}

/// [`edit_length`] in the locale of `mark`: «1 250,5» / «1,250.5»; reads back through
/// [`parse_edit_length_lang`] with the same mark.
pub fn edit_length_mark(m: f64, u: Units, mark: DecimalMark) -> String {
    edit_length_den_mark(m, u, frac_denominator(), mark)
}

pub fn edit_length_den_mark(m: f64, u: Units, den: usize, mark: DecimalMark) -> String {
    match u {
        // up to 3 decimals so a sub-mm value survives an untouched field
        Units::Metric => {
            let (s, dec) = match mark {
                DecimalMark::Comma => (fmt_num_comma(m * 1000.0, 3), ','),
                DecimalMark::Point => (fmt_num_en(m * 1000.0, 3), '.'),
            };
            if s.contains(dec) {
                s.trim_end_matches('0').trim_end_matches(dec).to_string()
            } else {
                s
            }
        }
        Units::Imperial => format_length_den(m, u, den),
    }
}

/// Unit of length fields goes in a separate column; imperial values carry ' and " themselves.
pub fn unit_label(u: Units) -> &'static str {
    unit_label_in(u, crate::ui_lang())
}

/// As `unit_label`, in the language of the caller instead of the global one.
pub fn unit_label_in(u: Units, lang: Lang) -> &'static str {
    match u {
        Units::Metric => crate::tr_str_in(lang, "unit_fmt.unit.mm"),
        Units::Imperial => "",
    }
}

// ---- Locale-aware number input: one parser for every numeric field -------------------------
// Rules live in `ddc_ui::numparse` (NumberField uses them directly); fields typed in project
// units call the functions below. English: `1,000` = 1000, `1,5` refused; Russian: `1 000,5`.

pub use ddc_ui::numparse::{is_group_space, DecimalMark, NumError};

/// The locale writes decimals with a comma (its .csv files then split on `;`).
pub fn decimal_comma(l: ddc_ui::i18n::Lang) -> bool {
    DecimalMark::for_lang(l) == DecimalMark::Comma
}

thread_local! {
    // Follows `crate::set_ui_lang` on the calling thread, like the project units: parallel tests
    // that switch the UI language never change how another thread reads numbers.
    static UI_MARK: std::cell::Cell<Option<DecimalMark>> = const { std::cell::Cell::new(None) };
}

/// Decimal mark of the UI language on this thread (set by `crate::set_ui_lang`); a thread that
/// never set one follows the interface language.
pub fn ui_decimal_mark() -> DecimalMark {
    UI_MARK.with(|c| c.get()).unwrap_or_else(|| DecimalMark::for_lang(crate::start_lang()))
}

pub fn set_ui_decimal_mark(m: DecimalMark) {
    UI_MARK.with(|c| c.set(Some(m)));
}

/// A number at its full stored precision in the decimal mark `mark`, without digit groups, as
/// an edited field shows it and [`parse_locale_number`] reads it back.
pub fn fmt_full(v: f64, mark: DecimalMark) -> String {
    let s = v.to_string();
    match mark {
        DecimalMark::Comma => s.replace('.', ","),
        DecimalMark::Point => s,
    }
}

thread_local! {
    static PLAIN_POINTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, a point in a number text of this thread is a decimal in every language:
/// texts that come from a file or a filter, not from a number field.
pub struct PlainPoints(bool);

pub fn plain_points() -> PlainPoints {
    PlainPoints(PLAIN_POINTS.with(|c| c.replace(true)))
}

impl Drop for PlainPoints {
    fn drop(&mut self) {
        PLAIN_POINTS.with(|c| c.set(self.0));
    }
}

/// Decimal mark of the language an older `ru` flag stands for.
pub fn flag_mark(ru: bool) -> DecimalMark {
    DecimalMark::for_lang(crate::flag_lang(ru))
}

/// Number format of the language an older `ru` flag stands for.
pub fn flag_format(ru: bool) -> NumberFormat {
    NumberFormat::for_lang(crate::flag_lang(ru))
}

/// The interface language writes `1.234,5` and `mark` is its mark.
fn points_group(mark: DecimalMark) -> bool {
    mark == DecimalMark::Comma
        && !PLAIN_POINTS.with(std::cell::Cell::get)
        && flag_format(crate::ui_is_ru()).group == Some('.')
}

/// Text of a number field: `1.200` is a thousand two hundred where a point groups thousands.
pub fn typed_groups(s: &str, mark: DecimalMark) -> std::borrow::Cow<'_, str> {
    if points_group(mark) {
        ddc_ui::numparse::join_point_groups(s)
    } else {
        s.into()
    }
}

/// One plain number typed in a field, see [`typed_groups`].
pub fn parse_field_number(s: &str, mark: DecimalMark) -> Result<f64, NumError> {
    parse_locale_number(&typed_groups(s, mark), mark)
}

/// A stored `1.234` as a field shows it, so that it reads back as the same number.
pub fn field_text(stored: String) -> String {
    if points_group(ui_decimal_mark()) {
        stored.replace('.', ",")
    } else {
        stored
    }
}

/// One plain number typed in the locale of `mark` (no units): `1,000.5` / `1 000,5`.
pub fn parse_locale_number(s: &str, mark: DecimalMark) -> Result<f64, NumError> {
    ddc_ui::numparse::parse(s, mark)
}

fn num_input_error(e: NumError, pos: usize) -> InputError {
    match e {
        NumError::Empty => InputError::Empty,
        NumError::NotNumber => InputError::NotNumber(pos),
        NumError::CommaDecimal => InputError::CommaDecimal,
    }
}

/// Rewrites every number inside `s` (between units, operators, names) from the locale of `mark`
/// to the canonical `1000.5` the length parsers read; other text is kept as typed. Digits that
/// continue a name (`w1,5`) are left alone. `space_groups`: a space between digits groups
/// thousands (`3 000`); off where spaces separate parts (`6 1/2"`, expressions with names).
pub fn normalize_locale_numbers(s: &str, mark: DecimalMark, space_groups: bool) -> Result<String, InputError> {
    // digits of any script (Arabic-Indic, Devanagari, full-width...) read as ASCII digits
    let folded = ddc_ui::numparse::fold_digits(s);
    let s = folded.as_ref();
    let cs: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = String::with_capacity(s.len());
    let mut k = 0;
    while k < cs.len() {
        let (i, c) = cs[k];
        let digit_at = |j: usize| cs.get(j).is_some_and(|x| x.1.is_ascii_digit());
        let in_word = k > 0 && (cs[k - 1].1.is_alphanumeric() || cs[k - 1].1 == '_');
        let starts = !in_word && (c.is_ascii_digit() || (matches!(c, '.' | ',') && digit_at(k + 1)));
        if !starts {
            out.push(c);
            k += 1;
            continue;
        }
        let mut e = k;
        while e < cs.len() {
            let ch = cs[e].1;
            let ok = ch.is_ascii_digit()
                || (matches!(ch, ',' | '.') && digit_at(e + 1))
                || (space_groups && is_group_space(ch) && e > k && digit_at(e - 1) && digit_at(e + 1));
            if !ok {
                break;
            }
            e += 1;
        }
        let end = cs.get(e).map_or(s.len(), |x| x.0);
        let run = ddc_ui::numparse::canonical(&s[i..end], mark).map_err(|er| num_input_error(er, i + 1))?;
        out.push_str(&run);
        k = e;
    }
    Ok(out)
}

/// Edit-box text without expressions to the canonical text `parse_length` reads: ft-in keeps its
/// spaces (`5'-6 1/2"`), metric groups are glued and a trailing `mm` dropped.
pub(crate) fn edit_text_canonical(s: &str, mark: DecimalMark) -> Result<String, InputError> {
    let s = typed_groups(s.trim(), mark);
    let s = s.as_ref();
    if s.contains(['\'', '"', '/']) {
        let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
        return normalize_locale_numbers(&t, mark, false);
    }
    let t = s.trim_end_matches("\u{43c}\u{43c}").trim_end_matches("mm");
    // the unit goes back: in imperial units a bare number is inches, not millimetres
    let mm = if t.len() < s.len() { "mm" } else { "" };
    let t = normalize_locale_numbers(t, mark, true)?;
    Ok(t.chars().filter(|c| !is_group_space(*c)).chain(mm.chars()).collect())
}

/// Length field text in project units, read in the locale of `mark`; expressions and parameter
/// names allowed. The reason comes back when the text is refused.
pub fn parse_edit_length_lang(s: &str, u: Units, sc: &Scope, mark: DecimalMark) -> Result<f64, InputError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(InputError::Empty);
    }
    if crate::expr_field::needs_expr(s, u, sc) {
        // names keep their inner spaces
        return parse_length_in(&normalize_locale_numbers(s, mark, false)?, u, sc);
    }
    parse_length(&edit_text_canonical(s, mark)?, u)
}

/// `6000,4000` / `-1500,500`: two whole numbers of 3+ digits around one comma (group spaces
/// allowed); real decimals with 3+ fraction digits of a millimetre are not typed in practice.
fn looks_like_old_pair(s: &str) -> bool {
    let t: String = s.chars().filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}')).collect();
    let t = t.trim_start_matches(['-', '+', '\u{2212}']);
    let Some((a, b)) = t.split_once(',') else { return false };
    let b = b.trim_start_matches(['-', '+', '\u{2212}']);
    let whole = |x: &str| x.len() >= 3 && x.bytes().all(|c| c.is_ascii_digit());
    whole(a) && whole(b)
}

/// Signed length (one value of a typed pair) in the locale of `mark`; a typographic minus counts.
fn signed_lang(s: &str, u: Units, sc: &Scope, mark: DecimalMark) -> Result<f64, InputError> {
    signed_lang_lim(s, u, sc, mark, MAX_LEN)
}

fn signed_lang_lim(s: &str, u: Units, sc: &Scope, mark: DecimalMark, lim: f64) -> Result<f64, InputError> {
    let s = s.trim().replace('\u{2212}', "-");
    if s.is_empty() {
        return Err(InputError::Empty);
    }
    if crate::expr_field::needs_expr(&s, u, sc) {
        return parse_signed_lim(&normalize_locale_numbers(&s, mark, false)?, u, sc, lim);
    }
    parse_signed_lim(&edit_text_canonical(&s, mark)?, u, sc, lim)
}

/// One signed length typed on the canvas (shape-edit elevation): zero and a minus are allowed,
/// numbers in the locale of `mark`, a bare number in the units of `u`; `6000,4000` is refused.
pub fn parse_typed_signed(s: &str, u: Units, mark: DecimalMark) -> Result<f64, InputError> {
    if mark == DecimalMark::Comma && looks_like_old_pair(s) {
        return Err(InputError::OldPair);
    }
    signed_lang(s, u, &Scope::none(), mark)
}

/// [`parse_typed_signed`] of any size: a terrain elevation lies far above the longest element.
pub fn parse_typed_site(s: &str, u: Units, mark: DecimalMark) -> Result<f64, InputError> {
    if mark == DecimalMark::Comma && looks_like_old_pair(s) {
        return Err(InputError::OldPair);
    }
    signed_lang_lim(s, u, &Scope::none(), mark, f64::MAX)
}

/// Smallest length a number without a unit may give, m: `3` typed for 3 m is refused, `3 mm` is not.
pub const MIN_BARE: f64 = 0.01;

/// `v` read from `text`, or why a number without a unit is too small to be meant; zero stays.
pub fn sized(text: &str, v: f64, u: Units) -> Result<f64, String> {
    let named = text.chars().any(|c| c.is_alphabetic() || "'\"\u{2032}\u{2033}\u{2019}\u{201d}".contains(c));
    if named || v == 0.0 || v.abs() >= MIN_BARE - 1e-9 {
        return Ok(v);
    }
    let (a, b) = if u == Units::Metric { ("mm", "m") } else { ("in", "ft") };
    Err(crate::tr("units.err.tiny", &[("v", &length_text(v, u, ui_decimal_mark())), ("a", a), ("b", b)]))
}

fn length_text(v: f64, u: Units, mark: DecimalMark) -> String {
    format!("{} {}", edit_length_mark(v, u, mark), unit_label(u)).trim_end().to_string()
}

/// Text that still waits for its next character: it is not marked as refused yet.
pub fn typed_unfinished(s: &str) -> bool {
    s.trim_end().ends_with(|c: char| "<;@=-+*/(.,\u{2212}".contains(c))
}

/// Why typed canvas text was refused, in the language `ru`; a comma that cannot be a number
/// also names the pair separator, since `6000,4000` used to be a pair.
pub fn typed_error_text(e: &InputError, text: &str, ru: bool) -> String {
    let why = e.text(ru);
    if *e == InputError::OldPair {
        let Some((a, b)) = text.split_once(',') else { return why };
        let b: String = b.chars().filter(|c| !is_group_space(*c)).collect();
        // a sign after the comma leaves no decimal reading
        if !b.starts_with(|c: char| c.is_ascii_digit()) {
            return why;
        }
        // the decimal without its last zeros, or with its unit, is no longer refused
        let end = b.find(|c: char| !c.is_ascii_digit()).unwrap_or(b.len());
        let digits = b[..end].trim_end_matches('0');
        let comma = if digits.is_empty() { "" } else { "," };
        let mut length = format!("{a}{comma}{digits}{}", &b[end..]);
        if looks_like_old_pair(&length) {
            length += if active_units() == Units::Metric { " mm" } else { "\"" };
        }
        return crate::tr_lang(ru, "units.err.two_readings", &[("a", &format!("{a}{PAIR_SEP}{b}")), ("b", &length)]);
    }
    if *e == InputError::CommaDecimal && text.contains(',') && !text.contains(PAIR_SEP) {
        let hint = crate::tr_lang(ru, "pair_input.pair_hint", &[]);
        return format!("{why}. {hint}");
    }
    why
}

/// A field label with the unit a bare number is read in: "Length, mm", "Length, in".
pub fn with_bare_unit(label: &str) -> String {
    let k = if active_units() == Units::Metric { "host_shape.shape.elev_mm" } else { "host_shape.shape.elev_in" };
    crate::tr(k, &[("v", &format!("{label},"))])
}

/// The label of a length being typed on the canvas: the text, the unit a bare number is read in,
/// and the length it makes in project units, or why it makes none.
pub fn typed_reading(text: &str, u: Units, mark: DecimalMark) -> String {
    reading(text, u, typed_result(text, u, mark))
}

/// [`typed_reading`] of a terrain elevation.
pub fn typed_site_reading(text: &str, u: Units, mark: DecimalMark) -> String {
    reading(text, u, result_of(parse_typed_site(text, u, mark), text, u, mark))
}

fn reading(text: &str, u: Units, result: String) -> String {
    let named = text.trim_end().ends_with(|c: char| c.is_alphabetic() || c == '\'' || c == '"');
    let caret = format!("{text}\u{258f}");
    let shown = match u {
        _ if named => caret,
        Units::Metric => crate::tr("host_shape.shape.elev_mm", &[("v", &caret)]),
        Units::Imperial => crate::tr("host_shape.shape.elev_in", &[("v", &caret)]),
    };
    format!("{shown} {result}").trim_end().to_string()
}

/// What a typed length makes in project units ("= 1500 mm"), or why it makes none. `mark` is the
/// one the entry is taken with, so the label and Enter read alike.
pub fn typed_result(text: &str, u: Units, mark: DecimalMark) -> String {
    result_of(parse_typed_signed(text, u, mark), text, u, mark)
}

fn result_of(read: Result<f64, InputError>, text: &str, u: Units, mark: DecimalMark) -> String {
    match read {
        Ok(m) => format!("= {}", length_text(m, u, mark)),
        Err(_) if typed_unfinished(text) => String::new(),
        Err(e) => typed_error_text(&e, text, crate::ui_is_ru()),
    }
}

/// Length field text in the UI language: thousands groups and decimal mark by its locale.
pub fn parse_edit_length(s: &str, u: Units) -> Option<f64> {
    parse_edit_length_in(s, u, &Scope::none())
}

/// [`parse_edit_length`] with expressions and parameter names.
pub fn parse_edit_length_in(s: &str, u: Units, sc: &Scope) -> Option<f64> {
    parse_edit_length_lang(s, u, sc, ui_decimal_mark()).ok()
}

/// Percent (slope): "2,0 %".
pub fn fmt_percent(p: f64) -> String {
    fmt_percent_lang(p, crate::ui_lang())
}

/// Percent in the number style of the language: «2,0 %» / «2.0 %».
pub fn fmt_percent_lang(p: f64, lang: Lang) -> String {
    format!("{}\u{a0}%", fmt_num_lang(p, PERCENT_DECIMALS, lang))
}

#[cfg(test)]
#[test]
fn one_rule_per_quantity_with_locale_separators() {
    // explicit language: other tests may switch the UI language at any time
    let m = Units::Metric;
    assert_eq!(fmt_area_lang(1234.5678, m, 2, false, Lang::Ru), "1\u{a0}234,57\u{a0}\u{43c}²");
    assert_eq!(fmt_area_lang(1234.5678, m, 2, false, Lang::En), "1,234.57\u{a0}m²");
    assert_eq!(fmt_volume_lang(0.5, m, 3, Lang::Ru), "0,500\u{a0}\u{43c}³");
    assert_eq!(fmt_volume_lang(0.5, m, 3, Lang::En), "0.500\u{a0}m³");
    assert_eq!(fmt_percent_lang(2.0, Lang::Ru), "2,0\u{a0}%");
    assert_eq!(fmt_percent_lang(2.0, Lang::En), "2.0\u{a0}%");
    assert_eq!(fmt_volume_lang(-0.0001, m, 3, Lang::Ru), "0,000\u{a0}\u{43c}³");
}

#[cfg(test)]
#[test]
fn a_small_volume_takes_the_unit_that_holds_it() {
    let m = Units::Metric;
    let en = |v: f64, d: usize| fmt_volume_auto(v, m, d, Lang::En).replace('\u{a0}', " ");
    assert_eq!(en(95.5e-6, 3), "95.5 cm³");
    assert_eq!(en(1.1278e-3, 3), "1.13 L");
    assert_eq!(en(8.2e-3, 3), "8.20 L");
    assert_eq!(en(40e-9, 3), "40.0 mm³");
    assert_eq!(en(-95.5e-6, 3), "-95.5 cm³");
    // nothing changes where the project's decimals hold the value, and zero stays zero
    assert_eq!(en(0.25, 3), "0.250 m³");
    assert_eq!(en(0.01, 3), "0.010 m³");
    assert_eq!(en(0.0, 3), "0.000 m³");
    assert_eq!(en(1.0, 0), "1 m³");
    // the decimals of the project decide where the smaller unit starts
    assert_eq!(en(0.3, 0), "300 L");
    assert_eq!(en(95.7e-6, 6), "0.000096 m³");
    assert_eq!(fmt_volume_auto(95.5e-6, m, 3, Lang::De), "95,5\u{a0}cm³");
    assert_eq!(fmt_volume_auto(95.5e-6, Units::Imperial, 3, Lang::En), "5.83\u{a0}in³");
    assert_eq!(volume_places(95.5e-6, m, 3), 7);
    assert_eq!((volume_places(0.25, m, 3), volume_places(0.0, m, 3)), (3, 3));
}

#[cfg(test)]
#[test]
fn locale_table_numbers_keep_en_ru_and_follow_cldr_elsewhere() {
    // the grouping the en/ru output had before the locale table
    fn old(v: f64, d: usize, g: char, dec: char) -> String {
        let s = fmt_fixed(v, d);
        let (sign, s) = s.strip_prefix('-').map_or(("", s.as_str()), |r| ("-", r));
        let (int, frac) = s.split_once('.').unwrap_or((s, ""));
        let mut out = String::from(sign);
        for (i, c) in int.chars().enumerate() {
            if i > 0 && (int.len() - i) % 3 == 0 {
                out.push(g);
            }
            out.push(c);
        }
        if !frac.is_empty() {
            out.push(dec);
            out.push_str(frac);
        }
        out
    }
    for v in [0.0, -0.0001, 0.5, -1.5, 999.999, 1234.5678, -1234567.891, 1e9, f64::NAN] {
        for d in [0, 1, 2, 3, 6] {
            assert_eq!(fmt_num_lang(v, d, Lang::En), old(v, d, ',', '.'), "{v} {d}");
            assert_eq!(fmt_num_lang(v, d, Lang::Ru), old(v, d, '\u{a0}', ','), "{v} {d}");
            assert_eq!(fmt_num_en(v, d), old(v, d, ',', '.'));
            assert_eq!(fmt_num_comma(v, d), old(v, d, '\u{a0}', ','));
        }
    }
    let de = Lang::from_code("de");
    let fr = Lang::from_code("fr");
    let ja = Lang::from_code("ja");
    assert_eq!(fmt_num_lang(1234567.891, 2, de), "1.234.567,89");
    assert_eq!(fmt_num_lang(-0.5, 1, de), "-0,5");
    assert_eq!(fmt_num_lang(1234.5678, 2, fr), "1\u{202f}234,57");
    assert_eq!(fmt_num_lang(1234.5678, 2, ja), "1,234.57");
    let m = Units::Metric;
    let m2 = crate::tr_str_in(de, "unit_fmt.unit.m2");
    assert_eq!(fmt_area_lang(1234.5678, m, 2, false, de), format!("1.234,57\u{a0}{m2}"));
    assert_eq!(fmt_percent_lang(2.0, fr), "2,0\u{a0}%");
    assert_eq!(display_length_lang(6.0, m, ja), format!("6,000\u{a0}{}", crate::tr_str_in(ja, "unit_fmt.unit.mm")));
    // imperial quantities stay English-style in every language
    assert_eq!(fmt_volume_lang(1.0, Units::Imperial, 2, de), fmt_volume_lang(1.0, Units::Imperial, 2, Lang::En));
}

/// Length with a unit for properties and status: "6 000 mm" (localized) / "19'-8 1/4"".
pub fn display_length(m: f64, u: Units) -> String {
    display_length_lang(m, u, crate::ui_lang())
}

/// As `display_length`, with the unit name in an explicit language.
pub fn display_length_lang(m: f64, u: Units, lang: Lang) -> String {
    match u {
        Units::Metric => {
            let n = fmt_num_lang(m * 1000.0, 0, lang);
            format!("{n}\u{a0}{}", crate::tr_str_in(lang, "unit_fmt.unit.mm"))
        }
        Units::Imperial => format_length(m, u),
    }
}

pub fn format_length(m: f64, u: Units) -> String {
    format_length_den(m, u, frac_denominator())
}

/// `format_length` with an explicit fraction denominator (2…256).
pub fn format_length_den(m: f64, u: Units, den: usize) -> String {
    match u {
        Units::Metric => fmt_fixed(m * 1000.0, 0),
        Units::Imperial => {
            let den = clamp_frac(den) as i64;
            let parts = (m / INCH * den as f64).round() as i64;
            let (sign, e) = if parts < 0 {
                ("-", -parts)
            } else {
                ("", parts)
            };
            let (ft, rem) = (e / (12 * den), e % (12 * den));
            let (inch, fr) = (rem / den, rem % den);
            let frac = match fr {
                0 => String::new(),
                f => {
                    let g = gcd(f, den);
                    format!(" {}/{}", f / g, den / g)
                }
            };
            format!("{sign}{ft}'-{inch}{frac}\"")
        }
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

#[cfg(test)]
mod tests {
    /// A job reads the settings it began with, and the thread gets its own back.
    #[test]
    fn a_job_reads_the_settings_it_began_with() {
        use super::*;
        let (live, mark) = (precision(), ui_decimal_mark());
        let other = if mark == DecimalMark::Comma { DecimalMark::Point } else { DecimalMark::Comma };
        set_active_units(Units::Metric);
        let l = Look { units: Units::Imperial, mark: other, area: 5, frac: 64, ..Look::now() };
        {
            let _look = l.enter();
            assert_eq!((active_units(), ui_decimal_mark()), (Units::Imperial, other));
            assert_eq!((precision().0, frac_denominator()), (5, 64));
            assert_eq!(Look::now().area, 5, "a job started by a job");
        }
        assert_eq!((active_units(), ui_decimal_mark(), precision()), (Units::Metric, mark, live));
    }

    #[test]
    fn display_numbers_grouped_with_units() {
        use super::*;
        assert_eq!(fmt_num_comma(1234567.891, 2), "1\u{a0}234\u{a0}567,89");
        assert_eq!(fmt_num_comma(-0.0001, 3), "0,000");
        assert_eq!(fmt_num_comma(-1500.0, 0), "-1\u{a0}500");
        assert_eq!(display_length_lang(6.0, Units::Metric, Lang::Ru), "6\u{a0}000\u{a0}\u{43c}\u{43c}");
        assert_eq!(display_length_lang(0.25, Units::Metric, Lang::Ru), "250\u{a0}\u{43c}\u{43c}");
        assert_eq!(display_length_lang(0.25, Units::Metric, Lang::En), "250\u{a0}mm");
    }

    #[test]
    fn display_numbers_follow_the_ui_language() {
        use super::*;
        let (m, mm_ru) = (Units::Metric, "\u{43c}\u{43c}");
        assert_eq!(display_length_lang(1.2, m, Lang::En), "1,200\u{a0}mm");
        assert_eq!(display_length_lang(1.2, m, Lang::Ru), format!("1\u{a0}200\u{a0}{mm_ru}"));
        assert_eq!(display_length_lang(-2.0, m, Lang::En), "-2,000\u{a0}mm");
        assert_eq!(display_length_lang(-2.0, m, Lang::Ru), format!("-2\u{a0}000\u{a0}{mm_ru}"));
        assert_eq!(display_length_lang(1234.5678, m, Lang::En), "1,234,568\u{a0}mm");
        assert_eq!(display_length_lang(0.0004, m, Lang::En), "0\u{a0}mm");
        assert_eq!(fmt_num_lang(1234567.891, 2, Lang::En), "1,234,567.89");
        assert_eq!(fmt_num_lang(1234567.891, 2, Lang::Ru), "1\u{a0}234\u{a0}567,89");
        assert_eq!(fmt_num_lang(-0.5, 1, Lang::En), "-0.5");
        assert_eq!(fmt_num_lang(-0.5, 1, Lang::Ru), "-0,5");
        // property fields and the scale bar now group the same way in each language
        assert_eq!(shown_length(1.2, m, DecimalMark::Point, 0, 8), "1,200");
        assert_eq!(shown_length(1.2, m, DecimalMark::Comma, 0, 8), "1\u{a0}200");
        assert_eq!(shown_length(-1.2346, m, DecimalMark::Point, 1, 8), "-1,234.6");
        // the default formatter reads the language of this thread only
        crate::with_test_lang(false, || {
            assert_eq!(fmt_num(3000.0, 0), "3,000");
            assert_eq!(fmt_num(-1234.25, 2), "-1,234.25");
            assert_eq!(display_length(1.2, m), "1,200\u{a0}mm");
        });
        crate::with_test_lang(true, || {
            assert_eq!(fmt_num(3000.0, 0), "3\u{a0}000");
            assert_eq!(fmt_num(-1234.25, 2), "-1\u{a0}234,25");
            assert_eq!(display_length(1.2, m), format!("1\u{a0}200\u{a0}{mm_ru}"));
        });
        // the explicit ru form ignores the UI language
        crate::with_test_lang(false, || assert_eq!(fmt_num_comma(2500.5, 1), "2\u{a0}500,5"));
    }
    #[test]
    fn no_negative_zero() {
        use super::*;
        assert_eq!(fmt_fixed(-0.0, 3), "0.000");
        assert_eq!(fmt_fixed(-0.0001, 3), "0.000");
        assert_eq!(fmt_fixed(-0.0006, 3), "-0.001");
        assert_eq!(fmt_fixed(f64::NAN, 1), "NaN");
        assert_eq!(fmt_fixed(-2.5, 1), "-2.5");
        assert_eq!(format_length(-0.0002, Units::Metric), "0");
        assert_eq!(format_length(-0.0001, Units::Imperial), "0'-0\"");
    }

    use super::*;
    use Units::*;

    const PT: DecimalMark = DecimalMark::Point;
    const CM: DecimalMark = DecimalMark::Comma;

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-12, "{a} != {b}");
    }

    #[test]
    fn metric() {
        close(parse_length("3500", Metric).unwrap(), 3.5);
        close(parse_length("350cm", Metric).unwrap(), 3.5);
        close(parse_length("3.5 m", Metric).unwrap(), 3.5);
        close(parse_length("3000+150", Metric).unwrap(), 3.15);
        close(parse_length("4000-100", Metric).unwrap(), 3.9);
        close(parse_length("10ft", Metric).unwrap(), 3.048);
    }

    #[test]
    fn imperial_forms() {
        close(parse_length("12'6\"", Imperial).unwrap(), 12.5 * FOOT);
        close(parse_length("12'-6\"", Imperial).unwrap(), 12.5 * FOOT);
        close(parse_length("12'6", Imperial).unwrap(), 12.5 * FOOT);
        close(parse_length("12'", Imperial).unwrap(), 12.0 * FOOT);
        close(parse_length("6\"", Imperial).unwrap(), 6.0 * INCH);
        close(parse_length("6 1/2\"", Imperial).unwrap(), 6.5 * INCH);
        close(parse_length("150", Imperial).unwrap(), 150.0 * INCH);
        close(parse_length("3500mm", Imperial).unwrap(), 3.5);
        close(
            parse_length("12'6\"+1\"", Imperial).unwrap(),
            12.5 * FOOT + INCH,
        );
    }

    #[test]
    fn bad_input_is_error_with_message() {
        assert_eq!(parse_length("", Metric), Err(InputError::Empty));
        assert_eq!(parse_length("abc", Metric), Err(InputError::NotNumber(1)));
        assert_eq!(
            parse_length("35x0", Metric),
            Err(InputError::UnknownUnit("x0".into()))
        );
        assert_eq!(parse_length("3.5.1", Metric), Err(InputError::NotNumber(4)));
        assert_eq!(parse_length("0", Metric), Err(InputError::NonPositive));
        assert_eq!(parse_length("-5", Metric), Err(InputError::NonPositive));
        assert_eq!(parse_length("1e9", Metric), Err(InputError::TooLarge));
        assert_eq!(
            parse_length("1e", Metric),
            Err(InputError::UnknownUnit("e".into()))
        );
        assert_eq!(parse_length("2000m", Metric), Err(InputError::TooLarge));
        assert!(parse_length("6/0\"", Imperial).is_err());
        assert!(parse_length("3000+", Metric).is_err());
        assert_eq!(parse_typed("3000<x", Metric, PT), Err(InputError::BadAngle));
        assert_eq!(parse_typed("<", Metric, PT), Err(InputError::BadAngle));
        assert_eq!(InputError::NotNumber(3).text(true), "\u{43d}\u{435} \u{447}\u{438}\u{441}\u{43b}\u{43e} \u{432} \u{43f}\u{43e}\u{437}\u{438}\u{446}\u{438}\u{438} 3");
        assert_eq!(InputError::NotNumber(3).text(false), "not a number at position 3");
        for junk in [
            "'", "\"", "''", "1/", "@", ",", ";", "@;", "--", "+", "<<", "1'2'3", "\u{0}",
        ] {
            for m in [PT, CM] {
                let _ = parse_typed(junk, Imperial, m);
                let _ = parse_typed(junk, Metric, m);
            }
        }
    }

    #[test]
    fn typed_forms() {
        for m in [PT, CM] {
            assert_eq!(parse_typed("3500<90", Metric, m), Ok(Typed::Polar(Some(3.5), Some(90.0))));
            assert_eq!(parse_typed("<45", Metric, m), Ok(Typed::Polar(None, Some(45.0))));
            assert_eq!(parse_typed("@1000;-500", Metric, m), Ok(Typed::Pair(1.0, -0.5)));
            assert_eq!(parse_typed("@1000; \u{2212}500", Metric, m), Ok(Typed::Pair(1.0, -0.5)));
            assert_eq!(parse_typed("6000;4000", Metric, m), Ok(Typed::Pair(6.0, 4.0)));
            // the first point is a place on the site, the next one a distance from it
            let far = "1001000;-502000";
            assert_eq!(parse_typed_point(far, Metric, m, true), Ok(Typed::Pair(1001.0, -502.0)));
            assert_eq!(parse_typed_point(far, Metric, m, false), Err(InputError::TooLarge));
            assert_eq!(parse_typed_point("1001000", Metric, m, true), Err(InputError::TooLarge));
            // survey coordinates are places too; the limit is that of the survey point
            let survey = parse_typed_point("500000000;5500000000", Metric, m, true);
            assert_eq!(survey, Ok(Typed::Pair(500_000.0, 5_500_000.0)));
            assert!(parse_typed_point("1000000000000;0", Metric, m, true).is_ok());
            assert_eq!(parse_typed_point("1000000001000;0", Metric, m, true), Err(InputError::TooLarge));
            assert_eq!(parse_typed("6 000;4 000", Metric, m), Ok(Typed::Pair(6.0, 4.0)));
            assert_eq!(parse_typed("3 000", Metric, m), Ok(Typed::Polar(Some(3.0), None)));
        }
        // the decimal mark of the tool's language, never a pair
        assert_eq!(parse_typed("3,5", Metric, CM), Ok(Typed::Polar(Some(0.0035), None)));
        assert_eq!(parse_typed("3,5", Metric, PT), Err(InputError::CommaDecimal));
        assert_eq!(parse_typed("3,000", Metric, PT), Ok(Typed::Polar(Some(3.0), None)));
        assert_eq!(parse_typed("3,000", Metric, CM), Ok(Typed::Polar(Some(0.003), None)));
        assert_eq!(parse_typed("6000,4000", Metric, PT), Err(InputError::CommaDecimal));
        // ru: an old comma pair is refused visibly, a real decimal still reads
        for s in ["6000,4000", "@-1500,500", "6 000,4 000", "3000,250<90"] {
            assert_eq!(parse_typed(s, Metric, CM), Err(InputError::OldPair), "{s}");
        }
        for (s, want) in [("6000,5", 6.0005), ("12,125", 0.012125), ("1,500", 0.0015)] {
            match parse_typed(s, Metric, CM) {
                Ok(Typed::Polar(Some(v), None)) => close(v, want),
                r => panic!("{s}: {r:?}"),
            }
        }
        assert_ne!(InputError::OldPair.text(true), InputError::OldPair.text(false));
        // the refusal names what to type, and each of them is taken
        for (s, pair, length) in [("1000,500", "1000;500", "1000,5"), ("1000, 500", "1000;500", "1000,5"), ("6 000,4 000", "6 000;4000", "6 000,4"), ("1000,000", "1000;000", "1000"), ("1000,125", "1000;125", "1000,125 mm")] {
            let why = typed_error_text(&InputError::OldPair, s, false);
            assert!(why.contains(pair) && why.contains(length), "{why}");
            assert!(matches!(parse_typed(pair, Metric, CM), Ok(Typed::Pair(..))), "{pair}");
            assert!(parse_typed_signed(length, Metric, CM).is_ok(), "{length}");
        }
        let why = typed_error_text(&InputError::OldPair, "1000,-500", false);
        assert_eq!(why, InputError::OldPair.text(false), "a signed second number is no decimal");
        assert_eq!(parse_typed("@1000;2,5", Metric, CM), Ok(Typed::Pair(1.0, 0.0025)));
        assert_eq!(parse_typed("@1000;2,5", Metric, PT), Err(InputError::CommaDecimal));
        assert_eq!(parse_typed("3000<22,5", Metric, CM), Ok(Typed::Polar(Some(3.0), Some(22.5))));
        assert_eq!(parse_typed("3000<22,5", Metric, PT), Err(InputError::CommaDecimal));
        // the English refusal of an old comma pair names the separator
        let why = typed_error_text(&InputError::CommaDecimal, "6000,4000", false);
        assert!(why.len() > InputError::CommaDecimal.text(false).len(), "{why}");
        assert_eq!(typed_error_text(&InputError::Empty, "", true), InputError::Empty.text(true));
    }

    #[test]
    fn format_roundtrip() {
        assert_eq!(format_length(3.5, Metric), "3500");
        assert_eq!(format_length(12.5 * FOOT, Imperial), "12'-6\"");
        assert_eq!(format_length(6.5 * INCH, Imperial), "0'-6 1/2\"");
        let s = format_length(3.81, Imperial);
        close(parse_length(&s, Imperial).unwrap(), 12.5 * FOOT);
    }

    #[test]
    fn cyrillic_units_spaces_exponent_degree() {
        close(parse_length("350\u{43c}\u{43c}", Metric).unwrap(), 0.35);
        close(parse_length("35 \u{441}\u{43c}", Metric).unwrap(), 0.35);
        close(parse_length("3 \u{43c}", Metric).unwrap(), 3.0);
        close(parse_length("3000 + 150", Metric).unwrap(), 3.15);
        close(parse_length("4000 - 100", Metric).unwrap(), 3.9);
        close(parse_length("12' -6\"", Imperial).unwrap(), 12.5 * FOOT);
        close(parse_length("1.5e-3m", Metric).unwrap(), 0.0015);
        close(parse_length("2E2", Metric).unwrap(), 0.2);
        assert_eq!(
            parse_typed("<45°", Metric, PT),
            Ok(Typed::Polar(None, Some(45.0)))
        );
        assert_eq!(
            parse_typed("3500<90°", Metric, CM),
            Ok(Typed::Polar(Some(3.5), Some(90.0)))
        );
    }

    #[test]
    fn imperial_area_volume() {
        assert_eq!(fmt_area_lang(10.0, Metric, 2, false, Lang::Ru), "10,00\u{a0}\u{43c}\u{b2}");
        assert_eq!(fmt_area_in(FT2 * 1234.5, Imperial), "1,234.50\u{a0}ft²");
        assert_eq!(
            fmt_area_with(IN2 * 36.0, Imperial, 2, true),
            "36.00\u{a0}in²"
        );
        assert_eq!(
            fmt_area_with(IN2 * 36.0, Imperial, 2, false),
            "0.2500\u{a0}ft²"
        );
        assert_eq!(fmt_area_with(FT2 * 3.0, Imperial, 2, true), "3.00\u{a0}ft²");
        assert_eq!(fmt_area_with(0.0, Imperial, 2, true), "0.00\u{a0}ft²");
        close(area_in_units(FT2 * 7.0, Imperial), 7.0);
        close(volume_in_units(FT3 * 7.0, Imperial), 7.0);
        close(area_in_units(7.0, Metric), 7.0);
        assert_eq!(fmt_volume_in(FT3 * 2.0, Imperial), "2.000\u{a0}ft³");
        assert_eq!(fmt_volume_lang(1.0, Metric, precision().1, Lang::Ru), "1,000\u{a0}\u{43c}\u{b3}");
    }

    #[test]
    fn rounding_carries_into_inches_and_feet() {
        set_ui_decimal_mark(DecimalMark::Comma);
        let m = (5.0 * 12.0 + 11.0 + 63.0 / 64.0) * INCH;
        assert_eq!(edit_length_den(m, Imperial, 64), "5'-11 63/64\"");
        assert_eq!(edit_length_den(m, Imperial, 8), "6'-0\"");
        assert_eq!(edit_length_den(-m, Imperial, 8), "-6'-0\"");
        assert_eq!(edit_length_den(m, Imperial, 2), "6'-0\"");
        let n = (11.0 + 15.0 / 16.0) * INCH;
        assert_eq!(edit_length_den(n, Imperial, 8), "1'-0\"");
        assert_eq!(edit_length_den(n, Imperial, 16), "0'-11 15/16\"");
        assert_eq!(
            edit_length_den((6.0 + 3.0 / 8.0) * INCH, Imperial, 4),
            "0'-6 1/2\""
        );
        // metric fields keep sub-mm values since d8b682ec
        assert_eq!(edit_length_den(0.0031, Metric, 8), "3,1");
    }

    #[test]
    fn fractional_precision() {
        let m = (5.0 * 12.0 + 6.0 + 1.0 / 64.0) * INCH;
        assert_eq!(format_length_den(m, Imperial, 2), "5'-6\"");
        assert_eq!(format_length_den(m, Imperial, 64), "5'-6 1/64\"");
        assert_eq!(format_length_den(6.5 * INCH, Imperial, 2), "0'-6 1/2\"");
        assert_eq!(format_length_den(6.25 * INCH, Imperial, 256), "0'-6 1/4\"");
        assert_eq!(format_length_den(6.25 * INCH, Imperial, 3), "0'-6 1/4\"");
        assert_eq!(format_length_den(-m, Imperial, 64), "-5'-6 1/64\"");
        assert_eq!(clamp_frac(7), DEFAULT_FRAC);
    }

    #[test]
    fn mixed_edit_input() {
        set_ui_decimal_mark(DecimalMark::Comma);
        let p = |s: &str, u| parse_edit_length(s, u).unwrap();
        close(p("5'-6 1/2\"", Imperial), 66.5 * INCH);
        close(p("5'-6 1/2\"", Metric), 66.5 * INCH);
        close(p("1.5m", Imperial), 1.5);
        close(p("1,5 m", Metric), 1.5);
        close(p("150 cm", Imperial), 1.5);
        close(p("3 000", Metric), 3.0);
        close(p("3 000 \u{43c}\u{43c}", Metric), 3.0);
        close(p("10'6\" + 300mm", Imperial), 10.5 * FOOT + 0.3);
        close(p("6 1/2", Imperial), 6.5 * INCH);
        assert!(parse_edit_length("", Metric).is_none());
    }

    const EN: DecimalMark = DecimalMark::Point;
    const RU: DecimalMark = DecimalMark::Comma;

    fn pl(s: &str, u: Units, m: DecimalMark) -> Result<f64, InputError> {
        parse_edit_length_lang(s, u, &Scope::none(), m)
    }

    /// The same text per locale, in mm fields: English comma groups, Russian comma is decimal.
    #[test]
    fn locale_number_table_in_length_fields() {
        let rows: [(&str, Option<f64>, Option<f64>); 14] = [
            // text, English metres, Russian metres
            ("1,000", Some(1.0), Some(0.001)),
            ("12,500", Some(12.5), Some(0.0125)),
            ("1,000.5", Some(1.0005), Some(1.0005)),
            ("1,5", None, Some(0.0015)),
            ("1 000,5", None, Some(1.0005)),
            ("1\u{a0}000,5", None, Some(1.0005)),
            ("1.000", Some(0.001), Some(0.001)),
            ("1 000", Some(1.0), Some(1.0)),
            ("1.5", Some(0.0015), Some(0.0015)),
            ("1e3", Some(1.0), Some(1.0)),
            ("1,000 mm", Some(1.0), Some(0.001)),
            ("2,5 m", None, Some(2.5)),
            ("abc", None, None),
            ("1 5", None, None),
        ];
        for (s, en, ru) in rows {
            for (m, want) in [(EN, en), (RU, ru)] {
                match (pl(s, Metric, m), want) {
                    (Ok(v), Some(w)) => close(v, w),
                    (Err(_), None) => {}
                    (got, w) => panic!("{s:?} {m:?}: {got:?}, want {w:?}"),
                }
            }
        }
        assert_eq!(pl("1,5", Metric, EN), Err(InputError::CommaDecimal));
        assert_eq!(pl("-0,5", Metric, EN), Err(InputError::CommaDecimal));
        assert_eq!(pl("", Metric, EN), Err(InputError::Empty));
        assert_eq!(pl("", Metric, RU), Err(InputError::Empty));
        // a plain length is positive; signed fields strip the sign first (opt_field)
        assert_eq!(pl("-0,5", Metric, RU), Err(InputError::NonPositive));
        assert_eq!(parse_locale_number("-0,5", RU), Ok(-0.5));
        assert_eq!(parse_locale_number("-0.5", EN), Ok(-0.5));
        assert!(InputError::CommaDecimal.text(false).contains("1.5"));
        assert!(InputError::CommaDecimal.text(true).contains("1.5"));
    }

    #[test]
    fn locale_numbers_with_units_ft_in_and_expressions() {
        for m in [EN, RU] {
            close(pl("5'-6 1/2\"", Imperial, m).unwrap(), 66.5 * INCH);
            close(pl("10'6\" + 300mm", Imperial, m).unwrap(), 10.5 * FOOT + 0.3);
            close(pl("6 1/2", Imperial, m).unwrap(), 6.5 * INCH);
            close(pl("3000+150", Metric, m).unwrap(), 3.15);
            close(pl("(1000+500)*2", Metric, m).unwrap(), 3.0);
            close(pl("3000/2", Metric, m).unwrap(), 1.5);
        }
        close(pl("12.5\"", Imperial, EN).unwrap(), 12.5 * INCH);
        close(pl("12,5\"", Imperial, RU).unwrap(), 12.5 * INCH);
        assert_eq!(pl("12,5\"", Imperial, EN), Err(InputError::CommaDecimal));
        close(pl("1,000*2", Metric, EN).unwrap(), 2.0);
        close(pl("1,5*2", Metric, RU).unwrap(), 0.003);
        assert_eq!(pl("1,5*2", Metric, EN), Err(InputError::CommaDecimal));
        close(pl("1,5 \u{43c}", Metric, RU).unwrap(), 1.5);
    }

    #[test]
    fn normalize_keeps_names_units_and_operators() {
        let n = |s: &str, m, sp| normalize_locale_numbers(s, m, sp).unwrap();
        assert_eq!(n("1,000 mm + 2,5m", RU, true), "1.000 mm + 2.5m");
        assert_eq!(n("1,000 mm + 2.5m", EN, true), "1000 mm + 2.5m");
        assert_eq!(n("w1,5 * 2", EN, false), "w1,5 * 2");
        assert_eq!(n("3 000", RU, true), "3000");
        assert_eq!(n("3 000", RU, false), "3 000");
        assert_eq!(n("1.5e-3m", EN, true), "1.5e-3m");
        assert_eq!(
            normalize_locale_numbers("x 1 5", RU, true),
            Err(InputError::NotNumber(3))
        );
    }

    #[test]
    fn edit_text_round_trips_per_locale() {
        for m in [EN, RU] {
            for v in [0.0125, 3.0, 12.3456, 0.0005, 250.0] {
                let shown = edit_length_mark(v, Metric, m);
                close(pl(&shown, Metric, m).unwrap(), v);
            }
        }
        assert_eq!(edit_length_mark(3.0, Metric, EN), "3,000");
        assert_eq!(edit_length_mark(3.0, Metric, RU), "3\u{a0}000");
        assert_eq!(edit_length_mark(0.0125, Metric, EN), "12.5");
        assert_eq!(edit_length_mark(0.0125, Metric, RU), "12,5");
    }

    /// Fresh threads read numbers the Russian way until their own `set_ui_lang`; tests never
    /// switch the global language for this.
    #[test]
    fn ui_mark_is_per_thread() {
        let other = std::thread::spawn(|| {
            set_ui_decimal_mark(DecimalMark::Comma);
            ui_decimal_mark()
        })
        .join()
        .unwrap();
        assert_eq!(other, DecimalMark::Comma);
        assert_eq!(std::thread::spawn(ui_decimal_mark).join().unwrap(), DecimalMark::Point);
    }
}

/// Review X1: a refused typed value names the field it was typed into, on every input path.
#[cfg(test)]
mod field_name_tests {
    use super::*;

    #[test]
    fn every_unit_field_has_a_name_and_the_message_carries_it() {
        for f in UnitField::ALL {
            for ru in [false, true] {
                let name = crate::tr_lang(ru, f.key(), &[]);
                assert_ne!(name, f.key(), "{f:?}: no catalog name");
                let m = InputError::NotNumber(1).in_unit_field(f, ru);
                assert!(m.contains(&name), "{f:?}: {m}");
                assert!(m.contains(&InputError::NotNumber(1).text(ru)), "{m}");
            }
        }
    }

    /// Files that parse a typed length and show the refusal must name the field (`in_field`,
    /// `in_unit_field` or a catalog sentence with the field in it). Those that only turn the
    /// error into a code are listed with the reason; a new input path fails here until it is
    /// wired or listed.
    #[test]
    fn every_unit_input_path_names_its_field() {
        const NAMED: &[&str] = &[
            "tools/measure.rs", "opening_tool.rs", "fam_params_ui.rs", "modify_tools.rs", "grips.rs", "quick/hud.rs",
            "sel_dims.rs", "shell/panels.rs", "ui_kit.rs", "drawing/xform.rs", "schedule.rs", "schedule/extra.rs",
            "drawing/align.rs",
            "drawing/edit/add.rs", "family_editor/tabs.rs", "modify_opts.rs", "tools/opt_field.rs", "edit3d/mirror_array.rs", "imported_props.rs", "query.rs",
            "view3d/boxdrag.rs", "layer_type_ui.rs",
        ];
        // refusals are catalog sentences that lead with the field label (checked below)
        const BY_CATALOG: &[&str] = &["shell/clash_win.rs"];
        // the parsers themselves and their tests: no field in sight
        const DEFINITIONS: &[&str] = &["units.rs", "expr_field.rs", "units_round_trip_tests.rs", "qa37b_tests.rs"];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![root.clone()];
        let mut lacking = vec![];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().map_or(true, |x| x != "rs") {
                    continue;
                }
                let rel = p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
                let src = std::fs::read_to_string(&p).unwrap_or_default();
                let body = src.split("#[cfg(test)]").next().unwrap_or("");
                let parses = ["parse_length(", "parse_length_in(", "parse_edit_length_lang(", "parse_signed_len("]
                    .iter()
                    .any(|n| body.contains(n));
                if !parses || DEFINITIONS.contains(&rel.as_str()) || BY_CATALOG.contains(&rel.as_str()) {
                    continue;
                }
                let names = NAMED.contains(&rel.as_str());
                let wired = ["in_field(", "in_unit_field(", "UnitField::", "named_reason("].iter().any(|t| body.contains(t));
                if names && !wired {
                    lacking.push(format!("{rel}: listed as named but no field name in the code"));
                } else if !names {
                    lacking.push(format!("{rel}: parses a typed length, field name not wired and not listed"));
                }
            }
        }
        assert!(lacking.is_empty(), "inputs lacking the field name:\n{}", lacking.join("\n"));
    }

    #[test]
    fn clash_refusals_lead_with_the_field_label() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::De] {
            let c = ddc_ui::Catalog::new(lang);
            for (err, label) in [("clash_list.err.tol", "clash_list.tolerance"), ("clash_list.err.gap", "clash_list.gap")] {
                assert!(c.t(err).starts_with(&c.t(label)), "{lang:?} {err}: {}", c.t(err));
            }
        }
    }
}
