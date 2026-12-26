// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The picture of the window that goes with a new issue or a problem report, when the letters on
//! screen still wait for their font (browser build): the form opens at once and says so, and the
//! picture follows. Rather no picture than one with boxes in place of letters.

use ddc_ui::i18n_fonts::{faces, Faces};
use ddc_ui::Catalog;

/// Frames a requested picture may take.
pub(crate) const WAIT_FRAMES: u32 = 30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Pic {
    /// Nothing to wait for.
    #[default]
    Done,
    /// The form is open, a font is on its way.
    Waiting,
    /// Picture requested; the form keeps working but is left out of the frames meanwhile.
    Taking(u32),
    /// The font did not come.
    Lost,
}

impl Pic {
    /// What a form that opens now has to wait for; `Done`: its picture can be taken first.
    pub fn at_open(ctx: &egui::Context) -> Pic {
        match faces(ctx) {
            Faces::Ready => Pic::Done,
            Faces::Loading => Pic::Waiting,
            Faces::Failed => Pic::Lost,
        }
    }

    /// The line the form shows about its picture.
    pub fn line(self, c: &Catalog) -> Option<String> {
        match self {
            Pic::Done => None,
            Pic::Waiting | Pic::Taking(_) => Some(c.t("links.loading")),
            Pic::Lost => Some(c.t("refusal.snapshot_unavailable.what")),
        }
    }

    /// Call after the dialog `key` was drawn. `ask` requests the picture, `take` reads it from this
    /// frame's events; the picture is returned once.
    pub fn step(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        ask: impl FnOnce(),
        take: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Option<Vec<u8>> {
        match *self {
            Pic::Done | Pic::Lost => return None,
            Pic::Waiting => match Pic::at_open(ctx) {
                Pic::Done => {
                    *self = Pic::Taking(0);
                    ask();
                }
                Pic::Lost => *self = Pic::Lost,
                _ => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return None;
                }
            },
            Pic::Taking(n) => {
                let got = take();
                if got.is_some() || n >= WAIT_FRAMES {
                    *self = Pic::Done;
                    ctx.request_repaint();
                    return got;
                }
                *self = Pic::Taking(n + 1);
            }
        }
        if matches!(self, Pic::Taking(_)) {
            crate::ui_kit::unpaint(ctx, key);
        }
        ctx.request_repaint();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(out: &egui::FullOutput) -> bool {
        fn has(s: &egui::Shape) -> bool {
            match s {
                egui::Shape::Text(t) => t.galley.text() == "inside",
                egui::Shape::Vec(v) => v.iter().any(has),
                _ => false,
            }
        }
        out.shapes.iter().any(|c| has(&c.shape))
    }

    #[test]
    fn the_form_is_left_out_of_its_own_picture_and_comes_back() {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut pic = Pic::Done;
        let (mut asked, mut got) = (0, None);
        let mut frame = |pic: &mut Pic, asked: &mut u32, shot: Option<Vec<u8>>| {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                let _ = crate::ui_kit::Dialog::new("t.pic", "T", crate::ui_kit::DialogSize::Form)
                    .show(ctx, |ui| ui.label("inside"));
                got = pic.step(ctx, "t.pic", || *asked += 1, || shot.clone());
            });
            (drawn(&out), got.take())
        };
        // a window shows from its second pass on
        (0..2).for_each(|_| _ = frame(&mut pic, &mut asked, None));
        assert_eq!(frame(&mut pic, &mut asked, None), (true, None));
        pic = Pic::Waiting;
        assert_eq!(frame(&mut pic, &mut asked, None), (false, None), "every letter has its font: asked for");
        assert_eq!((asked, pic), (1, Pic::Taking(0)));
        assert_eq!(frame(&mut pic, &mut asked, None), (false, None), "on its way");
        let (shown, png) = frame(&mut pic, &mut asked, Some(vec![1]));
        assert_eq!((shown, png, asked, pic), (true, Some(vec![1]), 1, Pic::Done));
    }

    #[test]
    fn the_form_says_what_happens_to_its_picture() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::De, ddc_ui::Lang::Ar] {
            let c = Catalog::new(lang);
            assert_eq!(Pic::Done.line(&c), None);
            for (p, key) in [(Pic::Waiting, "links.loading"), (Pic::Lost, "refusal.snapshot_unavailable.what")] {
                assert!(p.line(&c).is_some_and(|t| !t.is_empty() && t != key), "{lang:?} {key}");
            }
        }
    }
}
