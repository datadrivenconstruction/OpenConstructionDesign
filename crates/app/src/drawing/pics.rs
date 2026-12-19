// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pictures of a drawing, painted under its lines. A worker decodes one file at a time, as
//! large as it is on screen; until then a grey area stands in its place. All textures together
//! stay near [`LIMIT`]: pictures out of view make room first.

use std::sync::Arc;

use ddc_geom::{v2, V2};
use egui::{Color32, Painter, Pos2, Rect, TextureHandle};

use super::Drawing;
use crate::jobs::{Job, Poll};

/// Texture memory of all pictures together, and of one, bytes.
const LIMIT: usize = 256 << 20;
const LIMIT_ONE: usize = LIMIT / 4;
/// What a picture gets when the others in view leave less.
const LEAST: usize = 1 << 20;

type Pixels = (usize, usize, Vec<u8>);

struct Pic {
    file: Arc<Vec<u8>>,
    tex: Option<TextureHandle>,
    bytes: usize,
    /// Longest side asked for last; 0 before the first time.
    asked: usize,
    /// Bytes it was allowed then.
    room: usize,
    bad: bool,
    /// Frame that showed it last.
    used: u64,
}

impl Pic {
    /// Made smaller for lack of `room`, and there is clearly more of it now.
    fn cramped(&self, room: usize) -> bool {
        self.asked > 0 && room >= self.room * 2 && self.bytes * 4 >= self.room
    }
}

#[derive(Default)]
pub(super) struct Cache {
    pics: Vec<Pic>,
    job: Option<(Arc<Vec<u8>>, Job<Pixels>)>,
    frame: u64,
}

#[cfg(test)]
thread_local! {
    /// Pictures decoded on this thread.
    static DECODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The picture with its longest side near `side` (never blurred below it), within `max` pixels a
/// side and `bytes` in all.
fn decode(file: &[u8], side: usize, max: usize, bytes: usize) -> Option<Pixels> {
    #[cfg(test)]
    DECODED.with(|n| n.set(n.get() + 1));
    let (w, h, px) = crate::mat_tex::decode_image(file)?;
    let (w, h) = (w as usize, h as usize);
    let mut k = (w.max(h) / side.max(1)).max(1);
    while k < w.max(h) && (w.max(h).div_ceil(k) > max || w.div_ceil(k) * h.div_ceil(k) * 4 > bytes) {
        k += 1;
    }
    Some(shrink(w, h, px, k))
}

/// RGBA made `k` times smaller by averaging.
fn shrink(w: usize, h: usize, px: Vec<u8>, k: usize) -> Pixels {
    if k <= 1 {
        return (w, h, px);
    }
    let (nw, nh) = (w.div_ceil(k), h.div_ceil(k));
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        for x in 0..nw {
            let (mut sum, mut n) = ([0u32; 4], 0);
            for yy in y * k..((y + 1) * k).min(h) {
                for xx in x * k..((x + 1) * k).min(w) {
                    let at = (yy * w + xx) * 4;
                    (0..4).for_each(|c| sum[c] += u32::from(px[at + c]));
                    n += 1;
                }
            }
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    (nw, nh, out)
}

impl Cache {
    /// Start of a frame: forgets pictures no drawing uses any more and takes what the worker
    /// has ready.
    pub(super) fn keep(&mut self, list: &[Drawing], ctx: &egui::Context) {
        self.frame += 1;
        let used = |f: &Arc<Vec<u8>>| list.iter().any(|d| d.u.images.iter().any(|i| Arc::ptr_eq(&i.data, f)));
        self.pics.retain(|p| used(&p.file));
        let Some((file, mut job)) = self.job.take() else { return };
        let done = match job.poll() {
            Poll::Running => {
                self.job = Some((file, job));
                return;
            }
            Poll::Done(px) => Some(px),
            Poll::Failed(_) | Poll::Cancelled => None,
        };
        let Some(p) = self.pics.iter_mut().find(|p| Arc::ptr_eq(&p.file, &file)) else { return };
        let Some((w, h, px)) = done else {
            p.bad = p.tex.is_none();
            return;
        };
        let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &px);
        p.tex = Some(ctx.load_texture("drawing.pic", img, egui::TextureOptions::LINEAR));
        p.bytes = w * h * 4;
        self.evict();
    }

    fn live(&self, p: &Pic) -> bool {
        p.used + 1 >= self.frame
    }

    fn evict(&mut self) {
        while self.pics.iter().map(|p| p.bytes).sum::<usize>() > LIMIT {
            let old = (0..self.pics.len())
                .filter(|i| self.pics[*i].bytes > 0 && !self.live(&self.pics[*i]))
                .min_by_key(|i| self.pics[*i].used);
            let Some(i) = old else { break };
            self.pics.remove(i);
        }
    }

    /// Bytes picture `i` may take beside the others in view.
    fn room(&self, i: usize) -> usize {
        let others = (0..self.pics.len()).filter(|k| *k != i && self.live(&self.pics[*k]));
        let taken: usize = others.map(|k| self.pics[k].bytes).sum();
        LIMIT.saturating_sub(taken).clamp(LEAST, LIMIT_ONE)
    }

    /// Texture of `file`, `None` while there is none. `side`: pixels its longest side takes.
    fn texture(&mut self, ctx: &egui::Context, file: &Arc<Vec<u8>>, side: usize) -> Option<egui::TextureId> {
        let i = self.pics.iter().position(|p| Arc::ptr_eq(&p.file, file)).unwrap_or_else(|| {
            self.pics.push(Pic { file: file.clone(), tex: None, bytes: 0, asked: 0, room: 0, bad: false, used: 0 });
            self.pics.len() - 1
        });
        self.pics[i].used = self.frame;
        let max = ctx.input(|i| i.max_texture_side);
        let side = side.clamp(64, max.max(64)).next_power_of_two();
        let room = if self.job.is_none() && !self.pics[i].bad { self.room(i) } else { 0 };
        if room > 0 && (side > self.pics[i].asked || self.pics[i].cramped(room)) {
            let side = side.max(self.pics[i].asked);
            (self.pics[i].asked, self.pics[i].room) = (side, room);
            let (f, c) = (file.clone(), ctx.clone());
            let job = Job::spawn("job.title.import", move |_| {
                let px = decode(&f, side, max, room).ok_or_else(|| "picture".to_string());
                c.request_repaint_after(std::time::Duration::from_millis(10));
                px
            });
            self.job = Some((file.clone(), job));
        }
        self.pics[i].tex.as_ref().map(TextureHandle::id)
    }

    pub(super) fn paint(&mut self, d: &Drawing, p: &Painter, to_s: &dyn Fn(V2) -> Pos2, clip: Rect) {
        for i in d.u.images.iter().filter(|i| !i.data.is_empty() && d.shown(&i.layer)) {
            let at = i.corners.map(|c| to_s(v2(c.0, c.1)));
            if at.iter().any(|q| !q.is_finite()) || !Rect::from_points(&at).intersects(clip) {
                continue;
            }
            let [lo, hi] = i.uv.map(|q| (q.0 as f32, q.1 as f32));
            let part = |len: f32, uv: f32| len * p.ctx().pixels_per_point() / uv.abs().max(1e-3);
            let side = part(at[0].distance(at[1]), hi.0 - lo.0).max(part(at[0].distance(at[3]), hi.1 - lo.1));
            let Some(t) = self.texture(p.ctx(), &i.data, side.min(1e6) as usize) else {
                let grey = Color32::from_gray(128).gamma_multiply(0.25);
                p.add(egui::Shape::convex_polygon(at.to_vec(), grey, egui::Stroke::NONE));
                continue;
            };
            let uv = [(lo.0, hi.1), (hi.0, hi.1), (hi.0, lo.1), (lo.0, lo.1)];
            let mut m = egui::Mesh::with_texture(t);
            for (pos, uv) in at.into_iter().zip(uv) {
                m.vertices.push(egui::epaint::Vertex { pos, uv: uv.into(), color: Color32::WHITE }); // design-lint: data
            }
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            p.add(egui::Shape::mesh(m));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_averaged_down() {
        // 4 x 2: left half black, right half white
        let px: Vec<u8> = (0..8).flat_map(|i| [if i % 4 < 2 { 0 } else { 255 }; 4]).collect();
        let (w, h, out) = shrink(4, 2, px.clone(), 2);
        assert_eq!((w, h, out), (2, 1, vec![0, 0, 0, 0, 255, 255, 255, 255]));
        assert_eq!(shrink(4, 2, px.clone(), 1), (4, 2, px));
    }

    fn png(w: u32, h: u32) -> Arc<Vec<u8>> {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut to = e.write_header().unwrap();
        to.write_image_data(&vec![90; (w * h * 4) as usize]).unwrap();
        to.finish().unwrap();
        Arc::new(out)
    }

    #[test]
    fn a_picture_is_decoded_for_its_size_within_the_limits() {
        let f = png(400, 200);
        let size = |side, max, bytes| decode(&f, side, max, bytes).map(|(w, h, px)| (w, h, px.len())).unwrap();
        assert_eq!(size(400, 4096, LIMIT), (400, 200, 320_000));
        assert_eq!(size(128, 4096, LIMIT), (134, 67, 134 * 67 * 4), "not below the size on screen");
        assert_eq!(size(400, 100, LIMIT).0, 100);
        assert!(size(400, 4096, 10_000).2 <= 10_000);
        assert!(decode(b"no picture", 64, 64, LIMIT).is_none());
    }

    #[test]
    fn pictures_are_decoded_off_the_ui_thread_and_stay_within_the_limit() {
        let files: Vec<_> = (0..5).map(|k| png(300 + k, 100)).collect();
        let mut u = ddc_io::drawing_model::Underlay::default();
        for (k, f) in files.iter().enumerate() {
            let x = k as f64 * 10.0;
            u.images.push(ddc_io::drawing_model::UImage {
                layer: "0".into(),
                corners: [(x, 0.0), (x + 9.0, 0.0), (x + 9.0, 3.0), (x, 3.0)],
                uv: [(0.0, 0.0), (1.0, 1.0)],
                path: "a.png".into(),
                data: f.clone(),
            });
        }
        let mut all = super::super::Drawings::default();
        all.add_underlay(u, 1.0, "pics", None, 1, super::super::Origin::AsIs, v2(0.0, 0.0));
        let list = all.list;
        let (ctx, mut c) = (egui::Context::default(), Cache::default());
        let before = DECODED.with(|n| n.get());
        let mut frame = |c: &mut Cache, shown: f32| {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                let p = ctx.debug_painter();
                let clip = Rect::from_min_max(Pos2::ZERO, Pos2::new(shown, 100.0));
                c.keep(&list, ctx);
                c.paint(&list[0], &p, &|q| Pos2::new(q.x as f32 * 10.0, q.y as f32 * 10.0), clip);
            });
        };
        frame(&mut c, 1000.0);
        assert!(c.pics.iter().all(|p| p.tex.is_none()), "the first frame waits for no picture");
        let t = web_time::Instant::now();
        while c.pics.iter().any(|p| p.tex.is_none()) && t.elapsed().as_secs() < 60 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            frame(&mut c, 1000.0);
        }
        assert!(c.pics.iter().all(|p| p.tex.is_some()));
        assert_eq!(DECODED.with(|n| n.get()), before, "nothing decoded on this thread");
        // the first two fill the memory: those out of view go first
        c.pics[0].bytes = LIMIT;
        c.pics[4].bytes = LIMIT;
        (0..3).for_each(|_| frame(&mut c, 50.0));
        c.evict();
        assert!(c.pics.iter().map(|p| p.bytes).sum::<usize>() <= LIMIT);
        assert!(Arc::ptr_eq(&c.pics[0].file, &files[0]), "the one in view stays");
        // one cut down for lack of room is taken anew once there is room, and only once
        let big = png(1200, 1000);
        let ask = |c: &mut Cache| {
            let t = web_time::Instant::now();
            c.texture(&ctx, &big, 1200);
            while c.job.is_some() && t.elapsed().as_secs() < 60 {
                std::thread::sleep(std::time::Duration::from_millis(2));
                if let Some((f, mut job)) = c.job.take() {
                    match job.poll() {
                        Poll::Running => c.job = Some((f, job)),
                        Poll::Done((w, h, _)) => c.pics.last_mut().unwrap().bytes = w * h * 4,
                        _ => panic!("not decoded"),
                    }
                }
            }
            c.pics.last().unwrap().bytes
        };
        let i = c.pics.iter().position(|p| Arc::ptr_eq(&p.file, &files[0])).unwrap();
        (c.pics[i].bytes, c.pics[i].used) = (LIMIT, c.frame + 100);
        assert_eq!(ask(&mut c), 400 * 334 * 4, "small but not a single point");
        c.pics[i].bytes = 0;
        assert_eq!(ask(&mut c), 1200 * 1000 * 4);
        c.pics.last_mut().unwrap().bytes = 1;
        assert_eq!(ask(&mut c), 1, "full size is not asked for twice");
    }
}
