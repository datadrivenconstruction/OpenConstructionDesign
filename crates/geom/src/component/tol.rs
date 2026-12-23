// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a workshop needs beyond the sizes:
//! ```text
//! tolerance general 0.2mm              # the general note: every size without its own
//! tolerance Width 0.1mm                # ± 0.1
//! tolerance Bore 0.015mm 0mm H7        # upper and lower deviation, an optional fit name
//! stack Gap Housing -Sleeve -Ring      # a chain of sizes, added with their signs
//! surface Plate.Top "Ra 3.2"           # a callout; equal ones are counted
//! datum A Plate.Under                  # a face or round hole others are measured from
//! gtol Plate.Top parallelism 0.05mm datum A   # a geometric tolerance frame
//! ```
//! Deviations are what the person enters: a fit name is written beside them and nothing is read
//! from a table.

use super::expr::{self, LENGTH};

#[derive(Clone, Debug, PartialEq)]
pub struct Tolerance {
    /// A length parameter; `None`: the general note.
    pub param: Option<String>,
    /// Upper and lower deviation, m.
    pub upper: f64,
    pub lower: f64,
    /// A fit name the person wrote, such as `H7`.
    pub fit: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub name: String,
    /// (parameter, +1 or -1).
    pub chain: Vec<(String, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    /// `<part>.<name>` or a plane of the family.
    pub at: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Datum {
    pub letter: String,
    pub at: String,
}

/// A geometric tolerance frame as the person entered it.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub at: String,
    /// One of `KINDS`.
    pub kind: String,
    /// Width of the tolerance zone, m.
    pub value: f64,
    pub datums: Vec<String>,
}

/// Kinds a frame names: the first four are of a form alone and take no datum, the last five
/// need one, position may have them.
pub const KINDS: [&str; 10] = [
    "straightness", "flatness", "roundness", "cylindricity", "position", "concentricity", "symmetry",
    "parallelism", "perpendicularity", "angularity",
];

fn letter(s: &str) -> Result<String, String> {
    if s.len() == 1 && s.chars().all(|c| c.is_ascii_uppercase()) {
        Ok(s.to_string())
    } else {
        Err(format!("'{s}': a datum is one capital letter"))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub tolerances: Vec<Tolerance>,
    pub stacks: Vec<Stack>,
    pub surfaces: Vec<Surface>,
    pub datums: Vec<Datum>,
    pub frames: Vec<Frame>,
}

/// One size of a chain with what it may deviate by.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub name: String,
    pub sign: f64,
    pub nominal: f64,
    pub upper: f64,
    pub lower: f64,
}

/// Limits of a chain: worst case, and the statistical (root sum square) one.
#[derive(Clone, Debug, PartialEq)]
pub struct StackResult {
    pub nominal: f64,
    pub worst: (f64, f64),
    pub middle: f64,
    pub rss: f64,
    pub links: Vec<Link>,
}

/// Worst case: every size at the limit that drives the sum furthest. Statistical: the sum of the
/// mid deviations, plus and minus the root of the summed squared half tolerances.
pub fn stack(links: Vec<Link>) -> StackResult {
    let (mut nominal, mut up, mut low, mut middle, mut squares) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for l in &links {
        nominal += l.sign * l.nominal;
        let (a, b) = if l.sign >= 0.0 { (l.upper, l.lower) } else { (-l.lower, -l.upper) };
        up += a;
        low += b;
        middle += (a + b) / 2.0;
        squares += ((a - b) / 2.0).powi(2);
    }
    StackResult { nominal, worst: (up, low), middle, rss: f64::sqrt(squares), links }
}

fn deviation(s: &str) -> Result<f64, String> {
    let q = super::ex(s.strip_prefix('+').unwrap_or(s))?.eval(&|_| None)?;
    if !expr::zero_fits(q, LENGTH) || !q.v.is_finite() {
        return Err(format!("'{s}': a deviation is a length such as 0.1mm"));
    }
    Ok(q.v)
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        self.tolerances.is_empty()
            && self.stacks.is_empty()
            && self.surfaces.is_empty()
            && self.datums.is_empty()
            && self.frames.is_empty()
    }

    /// The deviations of a size: its own, else the general ones.
    pub fn of(&self, param: &str) -> Option<&Tolerance> {
        self.tolerances
            .iter()
            .find(|t| t.param.as_deref() == Some(param))
            .or_else(|| self.general())
    }

    pub fn general(&self) -> Option<&Tolerance> {
        self.tolerances.iter().find(|t| t.param.is_none())
    }

    pub(super) fn stmt(&mut self, head: &str, rest: &str) -> Result<(), String> {
        let w: Vec<&str> = rest.split_whitespace().collect();
        match head {
            "tolerance" => {
                let usage = "tolerance <param | general> <± deviation>, or <upper> <lower> [fit]";
                if w.len() < 2 || w.len() > 4 {
                    return Err(usage.into());
                }
                let param = (w[0] != "general").then(|| w[0].to_string());
                let first = deviation(w[1])?;
                let (upper, lower) = match w.get(2) {
                    Some(s) => (first, deviation(s)?),
                    None => (first.abs(), -first.abs()),
                };
                if upper < lower {
                    return Err("the upper deviation is below the lower one".into());
                }
                if self.tolerances.iter().any(|t| t.param == param) {
                    return Err(format!("{} has a tolerance already", w[0]));
                }
                self.tolerances.push(Tolerance { param, upper, lower, fit: w.get(3).map(|s| s.to_string()) });
            }
            "stack" => {
                if w.len() < 3 {
                    return Err("stack <name> <param> <-param> ... (at least two sizes)".into());
                }
                let chain = w[1..]
                    .iter()
                    .map(|s| match s.strip_prefix('-') {
                        Some(n) => (n.to_string(), -1.0),
                        None => (s.strip_prefix('+').unwrap_or(s).to_string(), 1.0),
                    })
                    .collect();
                self.stacks.push(Stack { name: w[0].to_string(), chain });
            }
            "surface" => {
                let usage = "surface <part>.<plane> \"text\"";
                let (at, text) = rest.split_once(char::is_whitespace).ok_or(usage)?;
                let text = super::unquote(text.trim()).ok_or(usage)?;
                self.surfaces.push(Surface { at: at.to_string(), text });
            }
            "datum" => {
                let [l, at] = w[..] else { return Err("datum <letter> <part>.<face or hole>".into()) };
                let l = letter(l)?;
                if self.datums.iter().any(|d| d.letter == l) {
                    return Err(format!("datum {l} is named already"));
                }
                self.datums.push(Datum { letter: l, at: at.to_string() });
            }
            "gtol" => {
                let usage = "gtol <part>.<face or hole> <kind> <value> [datum A [B [C]]]";
                if w.len() < 3 {
                    return Err(usage.into());
                }
                let kind = KINDS
                    .iter()
                    .position(|k| *k == w[1])
                    .ok_or_else(|| format!("'{}': a frame is one of {}", w[1], KINDS.join(", ")))?;
                let value = deviation(w[2])?;
                if value <= 0.0 {
                    return Err("a tolerance zone is wider than zero".into());
                }
                let datums = match w.get(3) {
                    None => vec![],
                    Some(&"datum") if (5..=7).contains(&w.len()) => {
                        w[4..].iter().map(|s| letter(s)).collect::<Result<Vec<_>, _>>()?
                    }
                    _ => return Err(usage.into()),
                };
                if kind < 4 && !datums.is_empty() {
                    return Err(format!("{} is of the form alone and takes no datum", w[1]));
                }
                if kind > 4 && datums.is_empty() {
                    return Err(format!("{} needs a datum", w[1]));
                }
                self.frames.push(Frame { at: w[0].to_string(), kind: w[1].to_string(), value, datums });
            }
            o => return Err(format!("unknown statement '{o}'")),
        }
        Ok(())
    }
}
