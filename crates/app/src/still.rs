// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Beautiful shot": a path-traced still of the 3D view. The window thread never waits: the tree
//! is built on a worker, one band of rows is submitted only after the previous one finished, and
//! the picture comes back through a mapped buffer.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use ddc_render::glam::Vec3;
use ddc_render::pathtrace::gpu::{self, State, Tracer, Unsupported};
use ddc_render::pathtrace::{BuildError, Cut, Frame, PtCamera, PtScene, Sky};
use ddc_render::{OrbitCamera, Scene};
use eframe::egui_wgpu::{self, wgpu};

/// Samples per pixel of a finished shot.
const SPP: u32 = 256;
/// Longest side of the picture, pixels.
const MAX_SIDE: u32 = 1920;
/// The browser builds the tree on the window thread, so it takes less.
const WEB_MAX_TRIS: usize = 600_000;
/// Seconds between two pictures while the samples add up.
const SHOW_EVERY: f64 = 0.25;

fn tr(k: &str) -> String {
    crate::tr(&format!("still.{k}"), &[])
}

fn ask_id() -> egui::Id {
    egui::Id::new("still.ask")
}

/// The button of the render block; the 3D view picks the request up.
pub fn button(ui: &mut egui::Ui) {
    if ui.button(tr("button")).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(ask_id(), true));
        ui.ctx().request_repaint();
    }
}

pub fn asked(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(ask_id())).unwrap_or(false)
}

/// What a shot takes from the view.
#[derive(Clone)]
pub struct View {
    pub cam: OrbitCamera,
    /// Section box, plane and hidden categories of the view.
    pub cut: Cut,
    /// `None`: the sun is below the horizon.
    pub to_sun: Option<Vec3>,
    pub ev: f32,
    /// Size of the 3D pane, device pixels.
    pub size: (u32, u32),
}

impl View {
    fn frame(&self, width: u32, height: u32) -> Frame {
        let mut sky = Sky::clear(self.to_sun.unwrap_or(Vec3::new(0.0, 0.0, 1.0)));
        if self.to_sun.is_none() {
            sky.sun = 0.0;
            sky.glow = 0.0;
            sky.sky *= 0.15;
        }
        let mut f = Frame::new(&PtCamera::from_orbit(&self.cam), width, height, 1, sky);
        f.exposure = self.ev.exp2();
        f
    }
}

/// The picture size: the pane, no longer than `MAX_SIDE` and `limit`.
pub fn picture_size(pane: (u32, u32), limit: u32) -> (u32, u32) {
    let (w, h) = (pane.0.max(1), pane.1.max(1));
    let k = (MAX_SIDE.min(limit) as f32 / w.max(h) as f32).min(1.0);
    (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1))
}

struct Readback {
    buf: wgpu::Buffer,
    /// 0 pending, 1 mapped, 2 failed.
    state: Arc<AtomicU8>,
    size: (u32, u32),
    stride: u32,
}

#[derive(Default)]
struct Work {
    view: Option<View>,
    scene: Option<Arc<PtScene>>,
    tracer: Option<Tracer>,
    /// The quarter-size first look is being traced.
    preview: bool,
    size: (u32, u32),
    /// Set while the GPU works on the last band; holds when it was submitted.
    busy: Arc<Mutex<Option<web_time::Instant>>>,
    took_ms: Arc<Mutex<Option<f32>>>,
    readback: Option<Readback>,
    picture: Option<egui::ColorImage>,
    /// The picture changed since the window last took it.
    fresh: bool,
    shown_at: f64,
    clock: f64,
    /// Samples in the last copied picture.
    copied: u32,
    progress: u32,
    cancelled: bool,
    done: bool,
    error: Option<String>,
    checked: Option<Checked>,
}

/// The driver's verdict on the shaders and buffers, filled when its scopes resolve.
struct Checked(Arc<Mutex<Option<String>>>);

fn scoped<T>(device: &wgpu::Device, out: &Checked, make: impl FnOnce() -> T) -> T {
    device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let v = make();
    // native futures are ready at once; the browser reports through its console and the loss path
    for _ in 0..2 {
        let mut fut = std::pin::pin!(device.pop_error_scope());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        if let std::task::Poll::Ready(Some(e)) = std::future::Future::poll(fut.as_mut(), &mut cx) {
            *out.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.to_string());
        }
    }
    v
}

impl Work {
    fn start_tracer(&mut self, device: &wgpu::Device, preview: bool) {
        let (Some(view), Some(scene)) = (self.view.clone(), self.scene.as_ref()) else { return };
        let (w, h) = picture_size(view.size, device.limits().max_texture_dimension_2d);
        let (w, h) = if preview { ((w / 4).max(1), (h / 4).max(1)) } else { (w, h) };
        let bytes = (scene.tris.len() * 48).max(scene.nodes.len() * 32) as u64;
        if bytes > u64::from(device.limits().max_storage_buffer_binding_size) {
            self.error = Some(too_big());
            return;
        }
        let checked = Checked(Arc::default());
        let made = scoped(device, &checked, || Tracer::new(device, scene, view.frame(w, h), if preview { 2 } else { SPP }));
        let refused = checked.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        self.checked = Some(checked);
        match (made, refused) {
            (_, Some(e)) | (Err(e), None) => self.error = Some(crate::tr("still.failed", &[("why", &e)])),
            (Ok(mut t), None) => {
                // weak cards first: a small band, the pacer grows it
                t.pacer.rows = 8.min(h);
                t.pacer.target_ms = 24.0;
                self.tracer = Some(t);
                self.preview = preview;
                self.size = (w, h);
                self.copied = 0;
            }
        }
    }

    fn take_readback(&mut self) {
        let Some(r) = &self.readback else { return };
        match r.state.load(Ordering::Acquire) {
            0 => return,
            1 => {
                let (w, h) = r.size;
                let data = r.buf.slice(..).get_mapped_range();
                let rgba: Vec<u8> = data.chunks(r.stride as usize * 4).take(h as usize).flat_map(|row| row[..w as usize * 4].iter().copied()).collect();
                drop(data);
                r.buf.unmap();
                self.picture = Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba));
                self.fresh = true;
            }
            _ => self.error = Some(crate::tr("still.failed", &[("why", "readback")])),
        }
        self.readback = None;
    }

    /// One turn: at most one band submitted, at most one picture asked back. Never waits.
    fn step(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let _ = device.poll(wgpu::PollType::Poll);
        self.take_readback();
        if self.error.is_some() || self.done || self.busy.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return;
        }
        if self.tracer.is_none() {
            if self.cancelled || self.scene.is_none() {
                return;
            }
            if let Err(u) = gpu::support_limits(&device.limits()) {
                self.error = Some(unsupported(u));
                return;
            }
            self.start_tracer(device, true);
        }
        // the first look is replaced once it is on screen
        if self.preview && self.readback.is_none() && self.tracer.as_ref().is_some_and(|t| t.state() == State::Done && self.copied >= t.progress().1) {
            self.tracer = None;
            self.start_tracer(device, false);
        }
        let Some(t) = self.tracer.as_mut() else { return };
        if let Some(ms) = self.took_ms.lock().unwrap_or_else(|e| e.into_inner()).take() {
            t.pacer.update(ms);
        }
        if self.cancelled {
            t.cancel();
        }
        let mut enc = device.create_command_encoder(&Default::default());
        let stepped = t.step(queue, &mut enc);
        let (samples, target) = t.progress();
        if !self.preview {
            self.progress = samples;
        }
        let last = !stepped;
        let due = samples > self.copied && (last || self.preview || self.copied == 0 || self.clock - self.shown_at >= SHOW_EVERY);
        let mut asked = None;
        if due && self.readback.is_none() {
            let (out, stride) = t.out_buffer();
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("still read"),
                size: out.size(),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            enc.copy_buffer_to_buffer(out, 0, &buf, 0, out.size());
            asked = Some(Readback { buf, state: Arc::default(), size: self.size, stride });
            self.copied = samples;
            self.shown_at = self.clock;
        }
        if !stepped && asked.is_none() {
            self.done = !self.preview && self.readback.is_none() && (self.copied >= samples || samples >= target);
            return;
        }
        *self.busy.lock().unwrap_or_else(|e| e.into_inner()) = Some(web_time::Instant::now());
        queue.submit([enc.finish()]);
        let (busy, took) = (self.busy.clone(), self.took_ms.clone());
        queue.on_submitted_work_done(move || {
            if let Some(at) = busy.lock().unwrap_or_else(|e| e.into_inner()).take() {
                *took.lock().unwrap_or_else(|e| e.into_inner()) = Some(at.elapsed().as_secs_f32() * 1e3);
            }
        });
        if let Some(r) = asked {
            let state = r.state.clone();
            r.buf.slice(..).map_async(wgpu::MapMode::Read, move |ok| state.store(if ok.is_ok() { 1 } else { 2 }, Ordering::Release));
            self.readback = Some(r);
        }
    }
}

fn unsupported(u: Unsupported) -> String {
    match u {
        Unsupported::NoCompute | Unsupported::FewStorageBuffers => tr("unsupported"),
    }
}

struct Step(Arc<Mutex<Work>>);

impl egui_wgpu::CallbackTrait for Step {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _enc: &mut wgpu::CommandEncoder,
        _res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).step(device, queue);
        Vec::new()
    }

    fn paint(&self, _info: egui::PaintCallbackInfo, _pass: &mut wgpu::RenderPass<'static>, _res: &egui_wgpu::CallbackResources) {}
}

type Built = Result<PtScene, BuildError>;

pub struct Still {
    work: Arc<Mutex<Work>>,
    building: Option<mpsc::Receiver<Built>>,
    texture: Option<egui::TextureHandle>,
    saved: Option<String>,
}

fn too_big() -> String {
    tr("too_big")
}

impl Still {
    pub fn start(scene: &Scene, view: View) -> Still {
        let cut = view.cut.clone();
        let work = Work { view: Some(view), ..Work::default() };
        let mut s = Still { work: Arc::new(Mutex::new(work)), building: None, texture: None, saved: None };
        let (tx, rx) = mpsc::channel();
        #[cfg(not(target_arch = "wasm32"))]
        {
            // meshes are shared, so the copy is cheap
            let scene = scene.clone();
            std::thread::spawn(move || tx.send(PtScene::build_cut(&scene, Some(cut))));
        }
        #[cfg(target_arch = "wasm32")]
        {
            let tris = scene.meshes.iter().map(|m| m.triangles.len()).sum::<usize>()
                + scene.instanced.iter().map(|g| g.proto.triangles.len() * g.inst.len()).sum::<usize>();
            let built = if tris > WEB_MAX_TRIS { Err(BuildError::TooBig { tris }) } else { PtScene::build_cut(scene, Some(cut)) };
            let _ = tx.send(built);
        }
        s.building = Some(rx);
        s
    }

    fn take_built(&mut self) {
        let Some(rx) = &self.building else { return };
        let got = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            got => got,
        };
        let mut w = self.work.lock().unwrap_or_else(|e| e.into_inner());
        match got {
            Ok(Ok(sc)) => w.scene = Some(Arc::new(sc)),
            Ok(Err(BuildError::TooBig { .. })) => w.error = Some(too_big()),
            Err(_) => w.error = Some(crate::tr("still.failed", &[("why", "scene")])),
        }
        self.building = None;
    }

    /// The window of the shot; false when it was closed.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        self.take_built();
        let (error, progress, cancelled, done) = {
            let mut w = self.work.lock().unwrap_or_else(|e| e.into_inner());
            w.clock = ctx.input(|i| i.time);
            if w.fresh {
                w.fresh = false;
                if let Some(img) = w.picture.clone() {
                    self.texture = Some(ctx.load_texture("still", img, egui::TextureOptions::LINEAR));
                }
            }
            (w.error.clone(), w.progress, w.cancelled, w.done)
        };
        let working = error.is_none() && !done && !cancelled;
        let (mut open, mut cancel, mut save) = (true, false, false);
        let max = ctx.screen_rect().size() * 0.8;
        let size = self.work.lock().unwrap_or_else(|e| e.into_inner()).view.as_ref().map_or((4, 3), |v| picture_size(v.size, MAX_SIDE));
        let ratio = size.1 as f32 / size.0 as f32;
        let w = max.x.min(max.y / ratio).max(320.0);
        egui::Window::new(tr("button")).id(egui::Id::new("still.window")).collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, w * ratio), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0.0, egui::Color32::from_gray(24));
            if let Some(t) = &self.texture {
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                ui.painter().image(t.id(), rect, uv, egui::Color32::WHITE);
            }
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, Step(self.work.clone())));
            if let Some(e) = &error {
                ui.label(e);
            } else if self.building.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("preparing"));
                });
            } else {
                let text = crate::tr("still.samples", &[("done", &progress.to_string()), ("total", &SPP.to_string())]);
                ui.add(egui::ProgressBar::new(progress as f32 / SPP as f32).text(text));
            }
            ui.horizontal(|ui| {
                if working {
                    cancel = ui.button(tr("cancel")).clicked();
                }
                if self.texture.is_some() {
                    save = ui.button(tr("save")).clicked();
                }
            });
            if let Some(s) = &self.saved {
                ui.label(s);
            }
        });
        if cancel {
            self.building = None;
            self.work.lock().unwrap_or_else(|e| e.into_inner()).cancelled = true;
        }
        if save {
            let img = self.work.lock().unwrap_or_else(|e| e.into_inner()).picture.clone();
            if let Some(img) = img {
                self.saved = save_png(&img);
            }
        }
        if working {
            ctx.request_repaint();
        }
        open
    }
}

/// The line to show under the buttons; `None` when the dialog was dismissed.
fn save_png(img: &egui::ColorImage) -> Option<String> {
    let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    let failed = |e: String| Some(crate::tr("still.failed", &[("why", &e)]));
    let png = match crate::ai_photo::png_of(&rgba, img.width() as u32, img.height() as u32, None) {
        Ok(p) => p,
        Err(e) => return failed(e),
    };
    let done = if crate::web_files::in_browser() {
        crate::web_files::download("shot.png", &png)
    } else {
        let path = crate::file_pick::Dlg::new().add_filter("PNG", &["png"]).set_file_name("shot.png").save_file()?;
        std::fs::write(path, png).map_err(|e| e.to_string())
    };
    match done {
        Ok(()) => None,
        Err(e) => failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_size_keeps_the_shape_within_the_limit() {
        assert_eq!(picture_size((800, 600), 8192), (800, 600));
        assert_eq!(picture_size((3840, 2160), 8192), (1920, 1080));
        assert_eq!(picture_size((1600, 3200), 2048), (960, 1920));
        assert_eq!(picture_size((0, 0), 8192), (1, 1));
    }

    #[test]
    fn a_night_view_has_no_sun_and_exposure_is_in_stops() {
        let cam = OrbitCamera::default();
        let cut = Cut::of(&ddc_render::FrameUniforms::new(&cam, 1.0, None));
        let v = View { cam, cut, to_sun: None, ev: 1.0, size: (64, 64) };
        let f = v.frame(64, 64);
        assert_eq!((f.sky.sun, f.exposure), (0.0, 2.0));
        let day = View { to_sun: Some(Vec3::new(-1.0, 0.0, 0.2).normalize()), ev: 0.0, ..v };
        let f = day.frame(64, 64);
        assert!(f.sky.sun > 0.0 && f.sky.to_sun[0] < -0.9);
    }
}
