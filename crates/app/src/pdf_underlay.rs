// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `mgr.import_pdf` ("PDF underlay"): picks `.pdf` files and opens the "Import drawing" form
//! with them, each on the level its file name names (else the active one) and the PDF scale
//! field live. Placing goes through the drawing import every underlay uses.

use crate::shell::EditorApp;
use crate::status::Severity;
use std::path::PathBuf;

/// A PDF, or a picture of a scanned sheet.
fn is_pdf(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| ["pdf", "png", "jpg", "jpeg"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Opens the import form with `files`. A file that is not a `.pdf` refuses all of them.
pub fn open_files(a: &mut EditorApp, files: Vec<PathBuf>) -> bool {
    if files.is_empty() {
        return false;
    }
    if let Some(bad) = files.iter().find(|p| !is_pdf(p)) {
        let name = crate::ui_kit::file_name_of(&bad.to_string_lossy());
        a.ed.say(Severity::Refusal, a.sh.cat.tf("pdfu.not_pdf", &[("name", &name)]));
        return false;
    }
    a.open_drawing_files(files);
    true
}

/// The native picker, `.pdf` only; None when cancelled or blocked (screenshots, tests).
fn pick(d: crate::file_pick::Dlg, cat: &ddc_ui::Catalog) -> Option<Vec<PathBuf>> {
    d.set_title(cat.t("pdfu.pick_title")).add_filter(cat.t("pdfu.filter"), &["pdf", "png", "jpg", "jpeg"]).pick_files_for("mgr.import_pdf")
}

fn run(a: &mut EditorApp) {
    if a.io_busy() {
        a.ed.say(Severity::Refusal, a.sh.cat.t("job.busy"));
        return;
    }
    if let Some(files) = pick(crate::file_pick::Dlg::new(), &a.sh.cat) {
        open_files(a, files);
    }
}

pub fn register(a: &mut EditorApp) {
    a.register_command("mgr.import_pdf", run);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use ddc_io::pdf::{export_pdf, Item, Sheet, SheetLayer};
    use std::sync::Arc;

    fn app() -> EditorApp {
        EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into())
    }

    /// An A3 sheet with one 100 mm line: 10 m at 1:100.
    fn plan_pdf(dir: &std::path::Path) -> PathBuf {
        let sheet = Sheet {
            width_mm: 420.0,
            height_mm: 297.0,
            layers: vec![SheetLayer { name: "A-WALL".into(), visible: true }],
            items: vec![Item::Polyline {
                pts: vec![[50.0, 50.0], [150.0, 50.0]],
                closed: false,
                weight_mm: 0.35,
                rgb: [0, 0, 0],
                layer: 0,
            }],
        };
        let p = dir.join("Level 1 plan.pdf");
        std::fs::write(&p, export_pdf(&[sheet]).unwrap()).unwrap();
        p
    }

    #[test]
    fn the_command_is_wired_and_a_blocked_picker_opens_nothing() {
        let a = app();
        assert!(a.handlers.contains_key("mgr.import_pdf"));
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        assert!(pick(crate::file_pick::Dlg::with_blocked(true), &cat).is_none());
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            for k in ["pdfu.pick_title", "pdfu.filter", "pdfu.not_pdf"] {
                assert_ne!(cat.t(k), k, "{lang:?} {k}");
            }
        }
    }

    #[test]
    fn a_pdf_is_placed_on_the_level_at_the_sheet_scale() {
        let dir = std::env::temp_dir().join(format!("ddc_pdfu_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = plan_pdf(&dir);
        let mut a = app();
        let level = a.ed.level;
        let ops = a.ed.model.op_top().unwrap();
        assert!(open_files(&mut a, vec![p.clone()]));
        assert!(a.plan.drawings.import_open);
        let (file, pick) = a.drawing_form.files[0].clone();
        assert_eq!(file, p);
        assert_eq!(pick, crate::shell::drawing_win::LevelPick::Existing(level));
        let ratio = a.drawing_form.pdf_ratio;
        assert_eq!(ratio, 100.0);
        let read = crate::drawing::read_underlay_with(&file, None, ratio, 0, &Default::default());
        assert!(read.is_ok(), "{:?}", read.as_ref().err());
        let files = std::mem::take(&mut a.drawing_form.files);
        a.place_read(files.into_iter().map(|(f, l)| (f, l, read.clone())).collect());
        assert_eq!(a.plan.drawings.list.len(), 1);
        let d = &a.plan.drawings.list[0];
        assert_eq!(d.level, level);
        let (lo, hi) = d.bbox().expect("lines placed");
        let w = hi.x - lo.x;
        assert!((w - 10.0).abs() < 0.01, "100 mm at 1:100 is 10 m, got {w}");
        // an underlay is view data, not a model edit: the model journal stays untouched
        assert_eq!(a.ed.model.op_top().unwrap(), ops);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn png_file(dir: &std::path::Path, w: u32, h: u32, dpi: Option<u32>) -> PathBuf {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        if let Some(d) = dpi {
            let ppm = (f64::from(d) / 0.0254).round() as u32;
            e.set_pixel_dims(Some(png::PixelDimensions { xppu: ppm, yppu: ppm, unit: png::Unit::Meter }));
        }
        let mut to = e.write_header().unwrap();
        to.write_image_data(&vec![120; (w * h * 4) as usize]).unwrap();
        to.finish().unwrap();
        let p = dir.join(format!("scan_{w}_{}.png", dpi.unwrap_or(0)));
        std::fs::write(&p, out).unwrap();
        p
    }

    #[test]
    fn a_png_is_a_sheet_at_its_dpi_and_the_scale_and_is_stored_with_its_pixels() {
        let dir = std::env::temp_dir().join(format!("ddc_pngu_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 600 x 300 px at 300 dpi: 50.8 x 25.4 mm on the sheet, 5.08 m wide at 1:100
        let p = png_file(&dir, 600, 300, Some(300));
        let mut a = app();
        assert!(open_files(&mut a, vec![p.clone()]), "a picture goes to the import form");
        let read = crate::drawing::read_underlay_with(&p, None, 100.0, 0, &Default::default());
        let (u, unit) = read.clone().expect("the picture reads");
        assert_eq!(u.images.len(), 1);
        assert!((unit - 0.1).abs() < 1e-12);
        let files = std::mem::take(&mut a.drawing_form.files);
        a.place_read(files.into_iter().map(|(f, l)| (f, l, read.clone())).collect());
        let d = &a.plan.drawings.list[0];
        let (lo, hi) = d.bbox().expect("picture bounds");
        assert!(((hi.x - lo.x) - 5.08).abs() < 0.01, "{}", hi.x - lo.x);
        assert!(((hi.y - lo.y) - 2.54).abs() < 0.01);
        let want = d.u.images[0].data.clone();
        // stored with the project and read back with the same pixels
        a.plan.drawings.persist(&mut a.ed.model).unwrap();
        let (back, _) = crate::drawing::Drawings::for_model(&a.ed.model, 1, Default::default());
        assert_eq!(back.list[0].u.images[0].data, want);
        // no stated dpi: 96
        let q = png_file(&dir, 960, 480, None);
        let (u, _) = crate::drawing::read_underlay_with(&q, None, 100.0, 0, &Default::default()).unwrap();
        let c = u.images[0].corners;
        assert!((c[1].0 - 25.4).abs() < 1e-6, "{c:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_scanned_pdf_page_is_a_picture_under_the_plan() {
        use ddc_io::pdf::PdfImage;
        let dir = std::env::temp_dir().join(format!("ddc_scanu_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let image = Arc::new(PdfImage { width: 4, height: 3, rgba: vec![90; 4 * 3 * 4] });
        let sheet = Sheet {
            width_mm: 420.0,
            height_mm: 297.0,
            layers: vec![SheetLayer { name: "0".into(), visible: true }],
            items: vec![Item::Image { rect: [0.0, 0.0, 420.0, 297.0], image, layer: 0 }],
        };
        let p = dir.join("Level 1 scan.pdf");
        std::fs::write(&p, export_pdf(&[sheet]).unwrap()).unwrap();
        let (u, unit) = crate::drawing::read_underlay_with(&p, None, 100.0, 0, &Default::default()).expect("the scan reads");
        assert_eq!(u.images.len(), 1, "the scan of the page is its picture");
        assert!(u.lines.is_empty());
        let c = u.images[0].corners;
        let (w, h) = (c[1].0 - c[0].0, c[3].1 - c[0].1);
        assert!((w / h - 420.0 / 297.0).abs() < 0.01, "{w} x {h}");
        assert!((unit - 0.1).abs() < 1e-12);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A PNG head with its chunks, enough for the size readers.
    fn png_head(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
        for (kind, data) in chunks {
            out.extend((data.len() as u32).to_be_bytes());
            out.extend(*kind);
            out.extend(data);
            out.extend([0; 4]);
        }
        out
    }

    #[test]
    fn the_stated_dpi_is_found_behind_a_colour_profile_and_in_exif() {
        let phys = [11811u32.to_be_bytes().to_vec(), 11811u32.to_be_bytes().to_vec(), vec![1]].concat();
        let png = png_head(&[(b"IHDR", vec![0; 13]), (b"iCCP", vec![7; 3000]), (b"pHYs", phys), (b"IDAT", vec![0; 4])]);
        assert!((crate::drawing::picture_dpi(&png) - 300.0).abs() < 0.1, "{}", crate::drawing::picture_dpi(&png));
        // Exif, little endian: XResolution 200/1 per inch
        let mut tiff = b"II*\0".to_vec();
        tiff.extend(8u32.to_le_bytes());
        tiff.extend(1u16.to_le_bytes());
        tiff.extend(0x011Au16.to_le_bytes());
        tiff.extend(5u16.to_le_bytes());
        tiff.extend(1u32.to_le_bytes());
        tiff.extend(26u32.to_le_bytes());
        tiff.extend(0u32.to_le_bytes());
        tiff.extend(200u32.to_le_bytes());
        tiff.extend(1u32.to_le_bytes());
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpg.extend(((tiff.len() + 8) as u16).to_be_bytes());
        jpg.extend(b"Exif\0\0");
        jpg.extend(&tiff);
        assert!((crate::drawing::picture_dpi(&jpg) - 200.0).abs() < 0.1, "{}", crate::drawing::picture_dpi(&jpg));
    }

    #[test]
    fn a_picture_over_the_limit_is_refused_by_its_size() {
        let ihdr = [9933u32.to_be_bytes().to_vec(), 7016u32.to_be_bytes().to_vec(), vec![8, 2, 0, 0, 0]].concat();
        let p = std::env::temp_dir().join(format!("ddc_bigpic_{}.png", std::process::id()));
        std::fs::write(&p, png_head(&[(b"IHDR", ihdr)])).unwrap();
        let e = crate::drawing::read_underlay_with(&p, None, 100.0, 0, &Default::default()).unwrap_err();
        assert!(e.contains("9933") && e.contains("7016") && e.contains("8192"), "{e}");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn the_chosen_page_of_a_pdf_is_placed_and_named() {
        let dir = std::env::temp_dir().join(format!("ddc_pages_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = |mm: f64| Sheet {
            width_mm: 420.0,
            height_mm: 297.0,
            layers: vec![SheetLayer { name: "0".into(), visible: true }],
            items: vec![Item::Polyline { pts: vec![[50.0, 50.0], [50.0 + mm, 50.0]], closed: false, weight_mm: 0.35, rgb: [0, 0, 0], layer: 0 }],
        };
        let p = dir.join("set.pdf");
        std::fs::write(&p, export_pdf(&[page(100.0), page(200.0)]).unwrap()).unwrap();
        let mut a = app();
        assert!(open_files(&mut a, vec![p]));
        let files = a.drawing_form.files.clone();
        crate::open::build::start_underlay(&mut a, files, None, 100.0, 1);
        let ctx = ddc_ui::theme::headless_ctx();
        let t = std::time::Instant::now();
        while a.big.busy() {
            assert!(t.elapsed() < std::time::Duration::from_secs(60), "the read never ended");
            let _ = ctx.run(egui::RawInput::default(), |c| crate::bigfile::frame(&mut a, c));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let (lo, hi) = a.plan.drawings.list[0].bbox().expect("lines placed");
        assert!((hi.x - lo.x - 20.0).abs() < 0.01, "page 2 is 200 mm at 1:100, got {}", hi.x - lo.x);
        let said = a.ed.status.clone().unwrap_or_default();
        assert!(said.contains("set.pdf") && said.contains("page 2 of 2"), "{said}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_is_not_a_pdf_is_refused_with_its_name() {
        let mut a = app();
        assert!(!open_files(&mut a, vec![PathBuf::from("plan.dxf")]));
        assert!(!a.plan.drawings.import_open);
        let said = a.ed.status.clone().unwrap_or_default();
        assert!(said.contains("plan.dxf"), "{said}");
    }
}
