// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Frames the whole ghost once, when a draft first appears, so the person sees what is being
//! built without hunting for it. A camera the person moved during the turn is left alone, and
//! later updates of the same draft never move it again.

/// Camera pose as plain numbers: target, yaw, pitch, distance.
pub type Pose = [f32; 6];

pub fn pose_of(c: &ddc_render::OrbitCamera) -> Pose {
    [
        c.target.x, c.target.y, c.target.z, c.yaw, c.pitch, c.distance,
    ]
}

#[derive(Default)]
pub struct FirstFrame {
    /// The camera when the person sent the prompt; `None` for a draft no turn of ours started.
    sent_at: Option<Pose>,
    framed: bool,
}

impl FirstFrame {
    pub fn turn_started(&mut self, pose: Pose) {
        self.sent_at = Some(pose);
        self.framed = false;
    }

    /// True once per draft: on the first frame it is shown, if the camera still stands where the
    /// turn found it. A draft that went away (apply, reject) makes the next one a first.
    pub fn want(&mut self, shown: bool, now: Pose) -> bool {
        if !shown {
            self.framed = false;
            return false;
        }
        if self.framed {
            return false;
        }
        self.framed = true;
        self.sent_at.is_none_or(|p| p == now)
    }
}

/// The box that holds every previewed element, and a level that shows them.
pub fn whole(set: &crate::ai::preview::PreviewSet) -> Option<(ddc_render::Aabb, Option<i64>)> {
    let keys: Vec<_> = set.boxes.keys().cloned().collect();
    crate::ai::preview::focus_of(set, &keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Pose = [1.0, 2.0, 3.0, 0.5, 0.4, 20.0];

    #[test]
    fn frames_once_per_draft() {
        let mut f = FirstFrame::default();
        f.turn_started(P);
        assert!(!f.want(false, P), "no draft yet");
        assert!(f.want(true, P), "first frame of the draft");
        assert!(
            !f.want(true, P),
            "later updates of the same draft do not frame again"
        );
        assert!(!f.want(false, P));
        assert!(f.want(true, P), "a new draft after the old one went");
    }

    #[test]
    fn a_camera_the_person_moved_is_left_alone() {
        let mut f = FirstFrame::default();
        f.turn_started(P);
        let mut moved = P;
        moved[3] += 0.3;
        assert!(!f.want(true, moved));
        assert!(
            !f.want(true, P),
            "still the same draft: no late frame either"
        );
    }

    #[test]
    fn whole_unites_every_box() {
        use ddc_render::Aabb;
        let mut set = crate::ai::preview::PreviewSet::default();
        let mk = |x: f32| {
            let mut b = Aabb::EMPTY;
            b.union(&Aabb {
                min: [x, 0.0, 0.0].into(),
                max: [x + 1.0, 1.0, 1.0].into(),
            });
            b
        };
        set.boxes.insert(("wall".into(), 1), mk(0.0));
        set.boxes.insert(("wall".into(), 2), mk(10.0));
        let (b, _) = whole(&set).unwrap();
        assert_eq!((b.min.x, b.max.x), (0.0, 11.0));
        assert!(whole(&crate::ai::preview::PreviewSet::default()).is_none());
    }
}
