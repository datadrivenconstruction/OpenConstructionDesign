// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One case from start to verdict.

use crate::cases::{self, Case, Feat};
use crate::hist::{Hist, Tool};
use crate::adapter::A;
use crate::solid::{build, ExactSolid, Fail, Tris};
use crate::vec::*;

/// Faults put in on purpose, to see that they are found.
#[derive(Clone, Copy, PartialEq)]
pub enum Spoil {
    No,
    /// The last tool is left out.
    Drop,
    /// The whole body stands a fiftieth of its size aside: volume and area stay right.
    Shift,
}

/// Milliseconds; the browser build has no clock and says 0.
#[cfg(not(target_arch = "wasm32"))]
struct Clock(std::time::Instant);
#[cfg(target_arch = "wasm32")]
struct Clock;

#[cfg(not(target_arch = "wasm32"))]
impl Clock {
    fn start() -> Clock {
        Clock(std::time::Instant::now())
    }
    fn ms(&self) -> u128 {
        self.0.elapsed().as_millis()
    }
}
#[cfg(target_arch = "wasm32")]
impl Clock {
    fn start() -> Clock {
        Clock
    }
    fn ms(&self) -> u128 {
        0
    }
}

fn text(s: &str) -> String {
    let s: String = s.chars().map(|c| if c == '"' || c == '\\' || c.is_control() { ' ' } else { c }).collect();
    s.chars().take(300).collect()
}

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, x| (h ^ u64::from(*x)).wrapping_mul(0x100_0000_01b3))
}

fn made(c: &Case, h: &Hist) -> Result<A, Fail> {
    let s: A = build(h)?;
    match &c.feat {
        Feat::None => Ok(s),
        Feat::Round(e, r) => s.round(e, *r),
        Feat::Chamfer(e, d) => s.chamfer(e, *d),
        Feat::Shell(open, t) => s.shell(open, *t),
        Feat::Screw(w, op) => s.screw(w, *op),
    }
}

/// What is wrong with the body by formula and sampling; empty when it is right.
fn truth(c: &Case, vol: f64, area: Option<f64>, m: &Tris, near: f64, spare: f64) -> Vec<String> {
    let (mut bad, size) = (vec![], c.hist.size());
    if let Some(w) = c.want {
        let part = if c.group == "threads" { 1e-5 } else { 1e-6 };
        if (vol - w.vol).abs() > part * w.vol + 1e-6 * size * size + spare {
            bad.push(format!("volume {vol} is not {}", w.vol));
        }
        if let (Some(a), Some(wa)) = (area, w.area) {
            if (a - wa).abs() > 1e-6 * wa + 1e-5 * size + w.slack {
                bad.push(format!("area {a} is not {wa}"));
            }
        }
    } else {
        let (v, off) = c.hist.volume();
        if (vol - v).abs() > off + spare {
            let (v, off) = c.hist.volume_fine();
            if (vol - v).abs() > off + spare {
                bad.push(format!("volume {vol} is not {v} within {off:.1e}"));
            }
        }
    }
    if matches!(c.feat, Feat::None) {
        let (miss, asked) = m.misses(&c.hist, near);
        if miss > 0 {
            bad.push(format!("{miss} of {asked} points on the wrong side"));
        }
    }
    bad
}

/// The acceptance check the program would make, without knowing the truth.
fn accept(s: &A, vol: f64, area: f64, m: &Result<Tris, Fail>, d: f64) -> Vec<String> {
    let mut no = s.faults();
    no.truncate(3);
    if !(vol.is_finite() && area.is_finite() && vol >= 0.0) {
        no.push("measures".into());
    }
    match m {
        Err(e) => no.push(format!("no mesh: {e:?}")),
        Ok(m) => {
            if !m.closed() {
                no.push("mesh not closed".into());
            }
            if (m.volume() - vol).abs() > 1.5 * area * d + 1e-9 * vol {
                no.push(format!("mesh volume {} for {vol}", m.volume()));
            }
            if m.area() > area * 1.005 || m.area() < area * 0.97 {
                no.push(format!("mesh area {} for {area}", m.area()));
            }
        }
    }
    no
}

fn list(v: &[String]) -> String {
    format!("\"{}\"", text(&v.join("; ")))
}

/// The line of a case, as JSON.
pub fn run(i: usize, spoil: Spoil) -> String {
    let c = cases::all().swap_remove(i);
    let size = c.hist.size();
    let d = 1e-3 * size;
    let mut h = c.hist.clone();
    let mut out = format!("{{\"i\":{i},\"group\":\"{}\",\"name\":\"{}\"", c.group, text(&c.name));
    match spoil {
        Spoil::No => {}
        Spoil::Drop => {
            // only where the tool changes the part enough to be measured
            let (full, off) = h.volume();
            h.steps.pop();
            let (less, off2) = h.volume();
            if (full - less).abs() <= 2.0 * (off + off2) {
                return out + ",\"out\":\"no change\"}";
            }
        }
        Spoil::Shift => {
            let by = 0.02 * size;
            let go = |t: &mut Tool| t.f.o = add(t.f.o, [by, by, by]);
            go(&mut h.base);
            h.steps.iter_mut().for_each(|s| go(&mut s.1));
        }
    }

    // the quadrature is itself held against the closed forms
    if let (Some(w), Feat::None, Spoil::No) = (c.want, &c.feat, spoil) {
        let (v, off) = c.hist.volume();
        if (v - w.vol).abs() > off + 1e-6 * size * size {
            let (v, off) = c.hist.volume_fine();
            if (v - w.vol).abs() > off + 1e-6 * size * size {
                out += &format!(",\"oracle\":\"{v} is not {} within {off:.1e}\"", w.vol);
            }
        }
    }

    let t = Clock::start();
    match made(&c, &h) {
        Err(Fail::Unsupported(m)) => out += &format!(",\"out\":\"unsupported\",\"why\":\"{}\",\"ms\":{}", text(&m), t.ms()),
        Err(Fail::Refused(m)) => out += &format!(",\"out\":\"refused\",\"why\":\"{}\",\"ms\":{}", text(&m), t.ms()),
        Ok(s) => {
            let ms = t.ms();
            let (vol, area) = (s.volume(), s.area());
            let t = Clock::start();
            let m = s.tris(d, 0.3);
            let tess = t.ms();
            let t = Clock::start();
            let no = accept(&s, vol, area, &m, d);
            let check = t.ms();
            let bad = truth(&c, vol, Some(area), m.as_ref().unwrap_or(&Tris::default()), 3.0 * d, 0.0);
            // without a mesh the samples say nothing: only the measures count
            let bad: Vec<String> = if m.is_err() { bad.into_iter().filter(|b| !b.contains("points on")).collect() } else { bad };
            out += &format!(
                ",\"out\":\"{}\",\"why\":{},\"no\":{},\"ms\":{ms},\"tess\":{tess},\"check\":{check},\"vol\":{vol:?},\"area\":{area:?},\"faces\":{},\"tris\":{},\"bits\":\"{:016x}\"",
                if bad.is_empty() { "right" } else { "WRONG" },
                list(&bad),
                list(&no),
                s.faces(),
                m.as_ref().map_or(0, |m| m.t.len()),
                fnv(&s.bytes()),
            );
            #[cfg(feature = "mesh")]
            ours(&c, Some(vol), &mut out);
        }
    }
    #[cfg(feature = "mesh")]
    {
        if !out.contains("\"mesh\":") {
            ours(&c, None, &mut out);
        }
    }
    out + "}"
}

/// The same part on today's road, its own verdict, and whether it confirms the exact volume.
#[cfg(feature = "mesh")]
fn ours(c: &Case, exact: Option<f64>, out: &mut String) {
    use crate::facets;
    if !matches!(c.feat, Feat::None) {
        out.push_str(",\"mesh\":\"none\"");
        return;
    }
    let t = Clock::start();
    let r = std::panic::catch_unwind(|| facets::build(&c.hist));
    let ms = t.ms();
    match r {
        Err(_) => out.push_str(",\"mesh\":\"panic\""),
        Ok(Err(e)) => *out += &format!(",\"mesh\":\"refused\",\"mesh_why\":\"{}\",\"mesh_ms\":{ms}", text(&e)),
        Ok(Ok(m)) => {
            let (vol, off) = (m.volume(), facets::lost(&c.hist));
            let mut bad = truth(c, vol, None, &m, 3e-3 * c.hist.size(), off);
            if !m.closed() {
                bad.push("not closed".into());
            }
            *out += &format!(
                ",\"mesh\":\"{}\",\"mesh_why\":{},\"mesh_ms\":{ms}",
                if bad.is_empty() { "right" } else { "WRONG" },
                list(&bad)
            );
            if let Some(v) = exact {
                *out += &format!(",\"agree\":{}", (v - vol).abs() <= off);
            }
        }
    }
}
