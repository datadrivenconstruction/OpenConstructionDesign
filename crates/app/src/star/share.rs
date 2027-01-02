// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Share picture": the 3D view painted at a ready-made shape by the same off-screen painter as
//! "Save picture", with an optional caption, to save or copy. Nothing is uploaded.
use std::time::Duration;

use ddc_ui::notify::Level;
use ddc_ui::sem::space;
use ddc_ui::widgets::{self, Button};

use super::REPO_URL;
use crate::jobs::{Job, Poll};
use crate::off_why::Why as _;
use crate::shell::EditorApp;
use crate::ui_kit as kit;
use crate::view3d::picture;

/// Right column of the wide layout.
const OPTIONS_W: f32 = 250.0;
/// Narrower than this inside the window: one column.
const WIDE_FROM: f32 = 600.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Landscape,
    Square,
    Portrait,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Landscape, Format::Square, Format::Portrait];

    pub fn size(self) -> (u32, u32) {
        match self {
            Format::Landscape => (1920, 1080),
            Format::Square => (1080, 1080),
            Format::Portrait => (1080, 1350),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Format::Landscape => "share.landscape",
            Format::Square => "share.square",
            Format::Portrait => "share.portrait",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ground {
    #[default]
    View,
    White,
    Dark,
}

impl Ground {
    const ALL: [Ground; 3] = [Ground::View, Ground::White, Ground::Dark];

    fn colour(self) -> Option<&'static str> {
        match self {
            Ground::View => None,
            Ground::White => Some("#ffffff"),
            Ground::Dark => Some("#20242b"),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Ground::View => "share.bg_view",
            Ground::White => "share.bg_white",
            Ground::Dark => "share.bg_dark",
        }
    }
}

struct Painted {
    size: (u32, u32),
    rgba: Vec<u8>,
}

#[derive(Default)]
pub struct Window {
    format: Format,
    ground: Ground,
    text: String,
    /// Credit of the map and terrain data in the model: stays on the picture whatever is chosen.
    credit: String,
    job: Option<Job<Vec<u8>>>,
    base: Option<Painted>,
    /// The picture as it will be saved.
    made: Option<Vec<u8>>,
    shown: Option<egui::TextureHandle>,
    failed: Option<String>,
    said: Option<String>,
    /// Kept while the window is open: on some systems the copy lives only as long as its owner.
    #[cfg(feature = "desktop")]
    clipboard: Option<crate::os_clip::Clipboard>,
}

pub fn open(app: &mut EditorApp) {
    if crate::web_files::in_browser() || app.quick.star.share.is_some() {
        return;
    }
    let mut w = Window {
        text: format!("{}\n{REPO_URL}", app.sh.cat.t("share.text")),
        credit: ddc_io::site::web::export_credit(&app.ed.model),
        ..Window::default()
    };
    w.paint(app);
    app.quick.star.share = Some(Box::new(w));
}

/// The window without a picture: none is painted.
pub(crate) fn open_empty(app: &mut EditorApp) {
    let w = Window { text: app.sh.cat.t("share.text"), failed: Some(String::new()), ..Window::default() };
    app.quick.star.share = Some(Box::new(w));
}

impl Window {
    fn stop(&mut self) {
        if let Some(j) = self.job.take() {
            j.cancel();
        }
    }

    /// Starts over for the chosen shape and background.
    fn paint(&mut self, app: &EditorApp) {
        self.stop();
        (self.base, self.made, self.shown, self.failed, self.said) = (None, None, None, None, None);
        let work = picture::painting(app, self.format.size(), self.ground.colour(), app.quick.star.view_aspect);
        match crate::export_job::copy_job(app, "share.title", picture::PAINT_STAGES, move |ed, c| work(ed, c)) {
            Ok(j) => self.job = Some(j),
            Err(e) => self.failed = Some(e),
        }
    }

    fn poll(&mut self) {
        let Some(job) = &mut self.job else { return };
        let done = match job.poll() {
            Poll::Running => return,
            Poll::Done(png) => decode(&png),
            Poll::Failed(e) => Err(e),
            Poll::Cancelled => Err(String::new()),
        };
        self.job = None;
        match done {
            Ok(p) => self.base = Some(p),
            Err(e) => self.failed = Some(e),
        }
    }

    /// Lays the caption and the credit over the painted view.
    fn compose(&mut self, ctx: &egui::Context, caption: Option<&str>) {
        let Some(base) = &self.base else { return };
        if self.made.is_some() {
            return;
        }
        let (w, h) = base.size;
        let mut px = base.rgba.clone();
        stamp(&mut px, w, h, caption, &self.credit);
        let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
        self.shown = Some(ctx.load_texture("ddc.share.preview", image, egui::TextureOptions::LINEAR));
        self.made = Some(px);
    }

    fn png(&self) -> Result<Vec<u8>, String> {
        let (Some(base), Some(px)) = (&self.base, &self.made) else { return Err(String::new()) };
        encode(base.size, px)
    }

    #[cfg(feature = "desktop")]
    fn copy_picture(&mut self) -> Result<(), String> {
        let (Some(base), Some(px)) = (&self.base, &self.made) else { return Err(String::new()) };
        if self.clipboard.is_none() {
            self.clipboard = Some(crate::os_clip::Clipboard::new().map_err(|e| e.to_string())?);
        }
        let image = arboard::ImageData { width: base.size.0 as usize, height: base.size.1 as usize, bytes: px.as_slice().into() };
        self.clipboard.as_mut().map_or(Ok(()), |c| c.set_image(image).map_err(|e| e.to_string()))
    }

    #[cfg(not(feature = "desktop"))]
    fn copy_picture(&mut self) -> Result<(), String> {
        Err(String::new())
    }
}

fn decode(png: &[u8]) -> Result<Painted, String> {
    let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    let rgba = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => buf,
        (png::ColorType::Rgb, png::BitDepth::Eight) => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        other => return Err(format!("{other:?}")),
    };
    Ok(Painted { size: (info.width, info.height), rgba })
}

fn encode((w, h): (u32, u32), rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut wr| wr.write_image_data(rgba)).map_err(|e| e.to_string())?;
    Ok(out)
}

/// The caption in the lower right corner, the data credit in the lower left; the caption moves up
/// when the two would meet.
pub(crate) fn stamp(px: &mut [u8], w: u32, h: u32, caption: Option<&str>, credit: &str) {
    if caption.is_none() && credit.is_empty() {
        return;
    }
    let caption = caption.map(|c| ddc_ui::rtl::display(c).into_owned());
    let credit = credit.to_string();
    crate::video_badge::stamp_with(px, w, h, move |p, screen| {
        let size = (screen.width() / 64.0).max(15.0);
        let (ink, plate) = (egui::Color32::WHITE, egui::Color32::from_black_alpha(165)); // design-lint: data
        let (margin, pad) = (size * 0.8, egui::vec2(size * 0.6, size * 0.3));
        let put = |at: egui::Rect, g: std::sync::Arc<egui::Galley>| {
            p.rect_filled(at, size * 0.4, plate);
            p.galley(at.min + pad, g, ink);
        };
        let mut taken = None;
        if !credit.is_empty() {
            let width = screen.width() - 2.0 * (margin + pad.x);
            let g = p.layout(credit.clone(), egui::FontId::proportional(size * 0.75), ink, width);
            let s = g.size() + 2.0 * pad;
            let at = egui::Rect::from_min_size(egui::pos2(margin, screen.bottom() - margin - s.y), s);
            put(at, g);
            taken = Some(at);
        }
        if let Some(c) = &caption {
            let g = p.layout_no_wrap(c.clone(), egui::FontId::proportional(size), ink);
            let s = g.size() + 2.0 * pad;
            let mut at = egui::Rect::from_min_size(screen.max - s - egui::vec2(margin, margin), s);
            if let Some(t) = taken.filter(|t| t.intersects(at)) {
                at = at.translate(egui::vec2(0.0, t.top() - pad.y - at.bottom()));
            }
            put(at, g);
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Again,
    Cancel,
    CopyPicture,
    CopyText,
    Save,
    Close,
}

/// Once per frame while the window is open.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut w) = app.quick.star.share.take() else { return };
    w.poll();
    let caption = app.prefs.star.caption.then(|| app.sh.cat.t("share.caption"));
    w.compose(ctx, caption.as_deref());
    if w.job.is_some() {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    let title = app.sh.cat.t("share.title");
    let mut on = app.prefs.star.caption;
    let (mut open, mut act) = (true, None);
    let (mut format, mut ground) = (w.format, w.ground);
    let c = &app.sh.cat;
    kit::Dialog::new("share_picture", title, kit::DialogSize::Form)
        .size([760.0, 0.0])
        .open(&mut open)
        .show(ctx, |ui| {
            let screen = ui.ctx().screen_rect();
            let wide = ui.available_width() >= WIDE_FROM;
            egui::ScrollArea::vertical().max_height((screen.height() - 170.0).max(160.0)).show(ui, |ui| {
                if wide {
                    ui.horizontal_top(|ui| {
                        let left = ui.available_width() - OPTIONS_W - 16.0 - ui.spacing().item_spacing.x;
                        kit::column(ui, |ui| preview(ui, c, &w, egui::vec2(left, 420.0), &mut act));
                        ui.add_space(space::LG);
                        kit::column(ui, |ui| {
                            ui.set_width(OPTIONS_W);
                            options(ui, c, &mut w.text, &mut format, &mut ground, &mut on, &mut act);
                        });
                    });
                } else {
                    let width = ui.available_width();
                    preview(ui, c, &w, egui::vec2(width, 220.0), &mut act);
                    ui.add_space(space::SM);
                    options(ui, c, &mut w.text, &mut format, &mut ground, &mut on, &mut act);
                }
            });
            if let Some(said) = &w.said {
                ui.add(egui::Label::new(said).wrap());
            }
            let ready = w.made.is_some();
            let why = c.t(if w.job.is_some() { "off_why.busy" } else { "share.not_ready" });
            kit::dialog_footer(ui, |ui| {
                if kit::primary_button(ui, c.t("share.save"), ready).why_hover(why.as_str()).clicked() {
                    act = Some(Act::Save);
                }
                if crate::off_why::gate_text(ui, ready, || why.clone(), |ui| kit::secondary_button(ui, c.t("share.copy_picture"))).inner.clicked() {
                    act = Some(Act::CopyPicture);
                }
                if kit::cancel_button(ui, c.t("share.close")).clicked() {
                    act = Some(Act::Close);
                }
            });
        });
    if on != app.prefs.star.caption {
        app.prefs.star.caption = on;
        app.prefs.save();
        w.made = None;
        ctx.request_repaint();
    }
    if (format, ground) != (w.format, w.ground) {
        (w.format, w.ground) = (format, ground);
        act = Some(Act::Again);
    }
    match act {
        Some(Act::Again) => w.paint(app),
        Some(Act::Cancel) => {
            w.stop();
            w.failed = Some(String::new());
        }
        Some(Act::CopyText) => {
            ctx.copy_text(w.text.clone());
            w.said = Some(app.sh.cat.t("share.copied"));
        }
        Some(Act::CopyPicture) => {
            w.said = Some(match w.copy_picture() {
                Ok(()) => app.sh.cat.t("share.copied"),
                Err(e) => app.sh.cat.tf("share.clipboard_failed", &[("why", &e)]),
            });
        }
        Some(Act::Save) => save(app, &w),
        Some(Act::Close) => open = false,
        None => {}
    }
    if matches!(act, Some(Act::CopyText | Act::CopyPicture)) {
        ctx.request_repaint();
    }
    if open {
        app.quick.star.share = Some(w);
    } else {
        w.stop();
    }
}

fn preview(ui: &mut egui::Ui, c: &ddc_ui::Catalog, w: &Window, room: egui::Vec2, act: &mut Option<Act>) {
    let th = ddc_ui::theme::of(ui.ctx());
    let (pw, ph) = w.format.size();
    let scale = (room.x / pw as f32).min(room.y / ph as f32);
    let fit = egui::vec2(pw as f32, ph as f32) * scale;
    let (r, _) = ui.allocate_exact_size(egui::vec2(room.x, fit.y), egui::Sense::hover());
    let at = egui::Rect::from_center_size(r.center(), fit);
    if let Some(t) = &w.shown {
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        ui.painter().image(t.id(), at, uv, egui::Color32::WHITE); // design-lint: data
        let name = c.t("share.title");
        ui.interact(at, ui.id().with("share.preview"), egui::Sense::hover())
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &name));
        return;
    }
    ui.painter().rect_filled(at, 6.0, ui.visuals().extreme_bg_color);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(at.shrink(12.0)).layout(egui::Layout::top_down(egui::Align::Center)));
    // an area of its own: the running time is no label of the options beside it
    inner.set_clip_rect(at.intersect(ui.clip_rect()));
    inner.add_space((at.height() / 2.0 - 40.0).max(0.0));
    if let Some(job) = &w.job {
        let stage = job.stage();
        if !stage.is_empty() {
            inner.label(c.t(stage));
        }
        inner.add(egui::ProgressBar::new(job.fraction()).desired_width((at.width() - 40.0).min(260.0)));
        inner.label(egui::RichText::new(format!("{:.0} s", job.elapsed())).weak());
        if Button::secondary(&c.t("share.cancel")).small().show(&mut inner, &th).clicked() {
            *act = Some(Act::Cancel);
        }
    } else {
        if let Some(why) = w.failed.as_deref().filter(|e| !e.is_empty()) {
            inner.add(egui::Label::new(c.tf("share.failed", &[("why", why)])).wrap());
        }
        if Button::secondary(&c.t("share.retry")).small().show(&mut inner, &th).clicked() {
            *act = Some(Act::Again);
        }
    }
}

fn options(
    ui: &mut egui::Ui,
    c: &ddc_ui::Catalog,
    text: &mut String,
    format: &mut Format,
    ground: &mut Ground,
    caption: &mut bool,
    act: &mut Option<Act>,
) {
    let th = ddc_ui::theme::of(ui.ctx());
    ui.label(egui::RichText::new(c.t("share.format")).strong());
    for f in Format::ALL {
        let (w, h) = f.size();
        ui.horizontal_wrapped(|ui| {
            if widgets::radio(ui, &th, *format == f, &c.t(f.key())).clicked() {
                *format = f;
            }
            ui.label(egui::RichText::new(format!("{w} × {h}")).weak().small());
        });
    }
    ui.add_space(space::SM);
    ui.label(egui::RichText::new(c.t("share.background")).strong());
    ui.horizontal_wrapped(|ui| {
        for g in Ground::ALL {
            if widgets::radio(ui, &th, *ground == g, &c.t(g.key())).clicked() {
                *ground = g;
            }
        }
    });
    ui.add_space(space::SM);
    widgets::checkbox(ui, &th, caption, &c.t("share.caption_on"));
    ui.add_space(space::SM);
    let label = ui.label(egui::RichText::new(c.t("share.text_label")).strong());
    let r = ui.add(egui::TextEdit::multiline(text).desired_rows(4).desired_width(f32::INFINITY)).labelled_by(label.id);
    crate::ui_kit::track_field(ui, &r, text);
    if Button::secondary(&c.t("share.copy_text")).small().show(ui, &th).clicked() {
        *act = Some(Act::CopyText);
    }
}

fn save(app: &mut EditorApp, w: &Window) {
    let png = match w.png() {
        Ok(p) => p,
        Err(e) => return told(app, "", Err(e)),
    };
    let stem = app.ed.project.path().and_then(|p| p.file_stem()).map_or_else(|| "3D".to_string(), |s| s.to_string_lossy().into_owned());
    crate::file_pick::Dlg::new()
        .add_filter("PNG", &["png"])
        .set_file_name(format!("{stem}.png"))
        .save_file_then(app, move |a, path| {
            let Some(mut to) = path else { return };
            if !to.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                to.as_mut_os_string().push(".png");
            }
            let shown = to.display().to_string();
            told(a, &shown, ddc_io::fsutil::replace_durably_bytes(&to, &png).map_err(|e| e.to_string()));
        });
}

fn told(app: &mut EditorApp, shown: &str, done: Result<(), String>) {
    let (level, text) = match done {
        Ok(()) => (Level::Success, app.sh.cat.tf("render_pro.export_done", &[("path", shown)])),
        Err(e) => (Level::Error, app.sh.cat.tf("render_pro.export_failed", &[("why", &e)])),
    };
    app.sh.toasts.push(level, text, None);
}
