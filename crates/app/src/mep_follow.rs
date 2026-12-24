// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Connected runs that follow an edit: ghost lines while a grip is dragged (nothing is written
//! until release) and the status line after the edit when the network has new problems.

use crate::scene_origin::SceneOrigin;
use ddc_model::{CompSpec, Error, FollowGhost, MepIssue, Model, RunSpec};
use ddc_render::glam::Vec3;

/// Ghost polylines in scene coordinates.
pub fn lines(g: Vec<FollowGhost>, o: SceneOrigin) -> Vec<Vec<Vec3>> {
    g.into_iter()
        .map(|g| {
            g.points
                .iter()
                .map(|q| o.to_scene([q.0, q.1, q.2]))
                .collect()
        })
        .collect()
}

/// Runs that would follow run `id` taking the path of `s`; the error is the refusal.
pub fn run_ghosts(m: &Model, id: i64, s: &RunSpec, o: SceneOrigin) -> Result<Vec<Vec<Vec3>>, Error> {
    Ok(lines(m.mep_follow_ghosts_run(id, s)?, o))
}

/// Runs that would follow device `id` placed as `s`; the error is the refusal.
pub fn device_ghosts(m: &Model, id: i64, s: &CompSpec, o: SceneOrigin) -> Result<Vec<Vec<Vec3>>, Error> {
    Ok(lines(m.mep_follow_ghosts_device(id, s)?, o))
}

/// Status text for the problems a follow introduced; None when there are none.
pub fn status_text(p: &[(i64, MepIssue)]) -> Option<String> {
    let text = |i: &MepIssue| {
        let args = i.args();
        let refs: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        crate::tr(i.key(), &refs)
    };
    // which run a placed unit cut is news, not a problem
    let (cut, bad): (Vec<_>, Vec<_>) =
        p.iter().map(|x| &x.1).partition(|i| matches!(i, MepIssue::RunCut { .. }));
    let problems = bad.first().map(|first| {
        crate::tr("mep.follow.problems", &[("n", &bad.len().to_string()), ("first", &text(first))])
    });
    let all: Vec<String> = cut.first().map(|i| text(i)).into_iter().chain(problems).collect();
    (!all.is_empty()).then(|| all.join(" · "))
}

/// After an edit: show new network problems of a follow, if any.
pub fn report(status: &mut Option<String>) {
    if let Some(t) = status_text(&ddc_model::take_follow_problems()) {
        *status = Some(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_problems_no_text_and_the_first_one_is_named() {
        assert_eq!(status_text(&[]), None);
        let t = status_text(&[(1, MepIssue::OpenEnd { run: 7, end: 0 }), (1, MepIssue::NoFlow)])
            .unwrap();
        assert!(t.contains('2') && t.contains('7'), "{t}");
    }

    #[test]
    fn ghost_lines_are_lifted_by_the_view_height() {
        let g = FollowGhost {
            run: 1,
            points: vec![(1.0, 2.0, 5.0), (3.0, 2.0, 5.0)],
        };
        let l = lines(vec![g], crate::scene_origin::SceneOrigin::level(2.0));
        assert_eq!(l[0][0], Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn the_cut_run_is_named_without_counting_as_a_problem() {
        let t = status_text(&[(1, MepIssue::RunCut { comp: 3, run: 7 })]).unwrap();
        assert!(t.contains('7') && !t.contains(&crate::tr("mep.follow.problems", &[("n", "1"), ("first", "")])), "{t}");
    }
}
