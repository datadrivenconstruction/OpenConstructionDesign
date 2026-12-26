// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc ai-photo <project> --out <dir>`: writes aligned depth, normal, mask and edge PNGs of one
//! view and shows what an image model would be sent (dry-run). Sending needs `--send --yes` and
//! the user's own key in `DDC_AI_PHOTO_KEY`. The result carries the label "AI-enhanced, details
//! may be invented"; marketing only, never for drawings.

use crate::{EXIT_FAILED, EXIT_OK};
use ddc_ai::photo::{self, Input, PhotoRequest};
use ddc_ai::secret::Secret;
use ddc_app::ai_photo as passes;
use serde_json::json;
use std::ffi::OsString;
use std::path::PathBuf;

pub const USAGE: &str = "  ddc ai-photo <project.ddc> --out <dir> [--size <px>] [--yaw <deg>] [--pitch <deg>] [--beauty <png>]\n\
    [--style <text>] --model <id> [--send --yes]\n\
    Writes depth, normal, mask and edge PNGs of one view and prints what would be sent to the image model.\n\
    Nothing is sent without --send --yes; the key is read from DDC_AI_PHOTO_KEY. The result is labelled\n\
    \"AI-enhanced, details may be invented\" and is for marketing only. --beauty gives the realistic frame\n\
    of the same view and size (the window renders it).";

#[derive(Clone, Debug)]
pub struct Args {
    pub project: PathBuf,
    pub out: PathBuf,
    pub size: u32,
    pub yaw: f32,
    pub pitch: f32,
    pub beauty: Option<PathBuf>,
    pub style: String,
    pub model: String,
    pub send: bool,
    pub yes: bool,
}

pub fn parse(rest: &[OsString]) -> Result<(Args, bool, bool), String> {
    let (mut json, mut quiet) = (false, false);
    let mut a = Args {
        project: PathBuf::new(),
        out: PathBuf::new(),
        size: 1024,
        yaw: 35.0,
        pitch: 30.0,
        beauty: None,
        style: String::new(),
        model: String::new(),
        send: false,
        yes: false,
    };
    let mut words: Vec<String> = vec![];
    let mut it = rest.iter().map(|s| s.to_string_lossy().into_owned());
    while let Some(w) = it.next() {
        let mut val = |n: &str| it.next().ok_or(format!("{n} needs a value"));
        let num = |s: String, n: &str| ddc_model::parse_invariant(&s).map(|v| v as f32).ok_or_else(|| format!("{n} {s}: expected a number"));
        match w.as_str() {
            "--json" => json = true,
            "--quiet" | "-q" => quiet = true,
            "--out" | "-o" => a.out = PathBuf::from(val("--out")?),
            "--size" => {
                let v = val("--size")?;
                a.size = v.parse().map_err(|_| format!("--size {v}: expected a number of pixels"))?;
            }
            "--yaw" => a.yaw = num(val("--yaw")?, "--yaw")?,
            "--pitch" => a.pitch = num(val("--pitch")?, "--pitch")?,
            "--beauty" => a.beauty = Some(PathBuf::from(val("--beauty")?)),
            "--style" => a.style = val("--style")?,
            "--model" => a.model = val("--model")?,
            "--send" => a.send = true,
            "--yes" => a.yes = true,
            f if f.starts_with("--") => return Err(format!("unknown option {f} for ai-photo")),
            _ => words.push(w),
        }
    }
    match words.as_slice() {
        [p] => a.project = PathBuf::from(p),
        [] => return Err("ai-photo: missing project file".into()),
        _ => return Err("ai-photo: too many arguments".into()),
    }
    if a.model.trim().is_empty() {
        return Err("ai-photo: --model <id> is required (an image model of your gateway account)".into());
    }
    if a.out.as_os_str().is_empty() {
        return Err("ai-photo: --out <dir> is required".into());
    }
    Ok((a, json, quiet))
}

/// Width and height from the PNG header.
fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    let g = |i: usize| b.get(i..i + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]));
    b.starts_with(&[0x89, b'P', b'N', b'G']).then_some(())?;
    Some((g(16)?, g(20)?))
}

#[cfg(feature = "ai-photo")]
fn send(req: &PhotoRequest, plan: &photo::Plan) -> Result<Vec<u8>, String> {
    let key = std::env::var("DDC_AI_PHOTO_KEY").map_err(|_| "set DDC_AI_PHOTO_KEY to your own key".to_string())?;
    photo::send(req, &ddc_ai::secret::Secret::new(key), Some(&plan.host))
}

#[cfg(not(feature = "ai-photo"))]
fn send(_: &PhotoRequest, _: &photo::Plan) -> Result<Vec<u8>, String> {
    Err("this build cannot send: rebuild with --features ai-photo (the dry-run and the pass files work)".into())
}

fn work(a: &Args, quiet: bool) -> Result<serde_json::Value, String> {
    let print = |s: &str| {
        if !quiet {
            crate::render::say_err(&format!("ai-photo: {s}"));
        }
    };
    let scene = crate::render::telling(crate::render::EVERY, &print, |say| passes::scene_of_with(&a.project, say))?;
    let w = a.size.clamp(16, passes::MAX_SIDE);
    let size = (w, ((w as f32 * 0.625).round() as u32).max(16));
    let cam = passes::camera(&scene, a.yaw, a.pitch, size.0 as f32 / size.1 as f32)
        .ok_or("the project has no 3D geometry to show")?;
    let t0 = web_time::Instant::now();
    let step = (size.1 / 20).max(1);
    let p = passes::render_passes_with(&scene, &cam, size, &|done, total| {
        if !quiet && (done % step == 0 || done == total) {
            crate::render::say_err(&format!("ai-photo: casting rows {done}/{total}, {:.1}s", t0.elapsed().as_secs_f32()));
        }
        true
    })?;
    let beauty = match &a.beauty {
        Some(f) => {
            let b = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
            if png_size(&b) != Some(size) {
                return Err(format!("--beauty must be a PNG of {}x{} (the size of the passes)", size.0, size.1));
            }
            Some(b)
        }
        None => None,
    };
    let stem = free_stem(&a.out);
    let files = passes::export(&a.out, &stem, beauty.as_deref(), &p)?;
    let mut inputs = vec![];
    for f in &files {
        let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let role = photo::ROLES.iter().find(|r| stem.ends_with(**r)).ok_or("unexpected pass name")?;
        inputs.push(Input { role, png: std::fs::read(f).map_err(|e| e.to_string())? });
    }
    let req = PhotoRequest { model: a.model.clone(), style: a.style.clone(), inputs };
    let plan = photo::plan(&req)?;
    let mut sent_to = None;
    if a.send {
        if !a.yes {
            return Err("--send needs --yes: it sends these images and spends money on your key".into());
        }
        let png = send(&req, &plan)?;
        let out = a.out.join(format!("{stem}_ai.png"));
        ddc_io::fsutil::replace_durably_bytes(&out, &passes::stamp(&png)?).map_err(|e| format!("{}: {e}", out.display()))?;
        sent_to = Some(out);
    }
    Ok(json!({
        "files": files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>(),
        "plan": plan.text(),
        "host": plan.host, "model": plan.model, "images": plan.images.len(),
        "bytes": plan.total_bytes, "est_usd": plan.est_usd,
        "sent": sent_to.is_some(),
        "result": sent_to.map(|p| p.to_string_lossy().into_owned()),
    }))
}

/// `view`, then `view-2`, ...: the first name no picture of an earlier call has.
fn free_stem(dir: &std::path::Path) -> String {
    let taken = |s: &str| {
        photo::ROLES.iter().copied().chain(["ai"]).any(|r| dir.join(format!("{s}_{r}.png")).exists())
    };
    let mut names = std::iter::once("view".to_string()).chain((2u32..).map(|n| format!("view-{n}")));
    names.find(|s| !taken(s)).expect("the numbers do not run out")
}

/// Returns (stdout text, exit code).
pub fn run(a: &Args, json_out: bool, quiet: bool) -> (String, i32) {
    match crate::guarded(|| work(a, quiet)) {
        Ok(v) if json_out => (v.to_string(), EXIT_OK),
        Ok(v) => {
            let tail = match v["result"].as_str() {
                Some(r) => format!("sent; labelled result: {r}\n"),
                None => "dry-run: nothing was sent (add --send --yes to send)\n".to_string(),
            };
            (format!("{}\n{tail}", v["plan"].as_str().unwrap_or_default()), EXIT_OK)
        }
        Err(e) => (crate::error_line("ai-photo", &e), EXIT_FAILED),
    }
}
