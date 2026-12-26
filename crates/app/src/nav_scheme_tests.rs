// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::prefs::Prefs;
use std::collections::HashSet;

const NO_KEYS: Keys = Keys { shift: false, ctrl: false, space: false };
const SHIFT: Keys = Keys { shift: true, ctrl: false, space: false };
const SPACE: Keys = Keys { shift: false, ctrl: false, space: true };
const LEFT: Down = Down { primary: true, middle: false, secondary: false };
const MID: Down = Down { primary: false, middle: true, secondary: false };
const RIGHT: Down = Down { primary: false, middle: false, secondary: true };

#[test]
fn the_default_scheme_selects_with_the_left_button_and_navigates_with_the_middle() {
    let s = Scheme::Pro;
    assert_eq!(Scheme::default(), s);
    assert_eq!(gesture(s, LEFT, NO_KEYS, false, None), Gesture::None, "the left drag never navigates");
    assert_eq!(gesture(s, LEFT, NO_KEYS, true, None), Gesture::Tool);
    assert_eq!(gesture(s, LEFT, SHIFT, false, None), Gesture::None, "shift + left is a selection modifier");
    assert_eq!(gesture(s, MID, NO_KEYS, false, None), Gesture::Pan);
    assert_eq!(gesture(s, MID, SHIFT, false, None), Gesture::Orbit);
    assert_eq!(gesture(s, RIGHT, NO_KEYS, false, None), Gesture::None, "the right button stays the menu's");
    assert_eq!(gesture(s, LEFT, SPACE, false, None), Gesture::Pan);
    assert_eq!(gesture(s, LEFT, Keys { shift: true, ctrl: false, space: true }, false, None), Gesture::Orbit);
    assert_eq!(gesture(s, LEFT, NO_KEYS, false, Some(Hand::Orbit)), Gesture::Orbit);
    assert_eq!(gesture(s, LEFT, NO_KEYS, false, Some(Hand::Pan)), Gesture::Pan);
    // a tool that owns the pointer keeps it even with a hand on
    assert_eq!(gesture(s, LEFT, NO_KEYS, true, Some(Hand::Orbit)), Gesture::Tool);
}

/// Ctrl + middle zooms in the default scheme only; Shift wins.
#[test]
fn ctrl_with_the_middle_button_zooms_in_the_default_scheme_only() {
    let ctrl = Keys { ctrl: true, ..NO_KEYS };
    assert_eq!(gesture(Scheme::Pro, MID, ctrl, false, None), Gesture::Zoom);
    assert_eq!(gesture(Scheme::Pro, MID, Keys { shift: true, ..ctrl }, false, None), Gesture::Orbit);
    for s in [Scheme::Game, Scheme::Classic] {
        for k in [NO_KEYS, SHIFT] {
            assert_eq!(gesture(s, MID, Keys { ctrl: true, ..k }, false, None), gesture(s, MID, k, false, None), "{s:?}");
        }
    }
    assert!((drag_zoom(-100.0) * drag_zoom(100.0) - 1.0).abs() < 1e-6 && drag_zoom(-100.0) > 1.0);
}

#[test]
fn the_game_scheme_adds_the_right_button_orbit() {
    let s = Scheme::Game;
    assert_eq!(gesture(s, RIGHT, NO_KEYS, false, None), Gesture::Orbit);
    assert_eq!(gesture(s, RIGHT, SHIFT, false, None), Gesture::Pan);
    assert_eq!(gesture(s, MID, SHIFT, false, None), Gesture::Orbit);
    assert_eq!(gesture(s, LEFT, NO_KEYS, false, None), Gesture::None);
}

/// The classic scheme is the old mapping, for every combination (`nav_cursor::drag_of`).
#[test]
fn the_classic_scheme_is_the_old_mapping() {
    use crate::nav_cursor::{drag_of as old, Drag};
    for bits in 0..16u8 {
        let (p, m, shift, capture) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        let d = Down { primary: p, middle: m, secondary: false };
        let g = gesture(Scheme::Classic, d, Keys { shift, ctrl: false, space: false }, capture, None);
        let want = old(p, m, shift, capture);
        assert_eq!(drag_of(g), want, "primary {p} middle {m} shift {shift} capture {capture}");
        assert!(want != Drag::Tool || g == Gesture::Tool);
    }
}

#[test]
fn a_2d_view_pans_on_the_middle_button_or_space_and_only_the_classic_scheme_pans_on_the_left() {
    for s in [Scheme::Pro, Scheme::Game] {
        assert!(pans_2d_of(s, true, false, false, false));
        assert!(pans_2d_of(s, false, true, true, false), "Space + left");
        assert!(!pans_2d_of(s, false, true, false, true), "the old left pan is gone");
    }
    assert!(pans_2d_of(Scheme::Classic, false, true, false, true));
    assert!(!pans_2d_of(Scheme::Classic, false, true, false, false), "a frame or an edit owns it");
}

#[test]
fn scheme_names_round_trip() {
    for s in Scheme::ALL {
        assert_eq!(Scheme::parse(s.key()), Some(s));
    }
    assert_eq!(Scheme::parse("fps"), None);
}

fn seg(id: i64, a: [f64; 2], b: [f64; 2]) -> Seg {
    Seg { id, a, b }
}

/// A 10 x 8 house seen from the south: the south wall stands in the way; the far (north) wall and
/// the side walls stay; an inner partition between the eye and the looking point goes too.
fn house() -> Vec<Seg> {
    vec![
        seg(1, [0.0, 0.0], [10.0, 0.0]),  // south
        seg(2, [10.0, 0.0], [10.0, 8.0]), // east
        seg(3, [10.0, 8.0], [0.0, 8.0]),  // north
        seg(4, [0.0, 8.0], [0.0, 0.0]),   // west
        seg(5, [3.0, 2.0], [7.0, 2.0]),   // partition
    ]
}

#[test]
fn near_walls_hides_what_stands_between_the_eye_and_the_interior() {
    let mut hit = near_walls([5.0, -20.0], [5.0, 4.0], 3.0, 0.5, &house());
    hit.sort();
    assert_eq!(hit, vec![1, 5], "south wall and partition, not the far or side walls");
}

#[test]
fn the_far_wall_stays_from_every_side() {
    let eye_to = |eye: [f64; 2]| {
        let mut v = near_walls(eye, [5.0, 4.0], 3.0, 0.5, &house());
        v.sort();
        v
    };
    assert!(eye_to([5.0, 28.0]).contains(&3) && !eye_to([5.0, 28.0]).contains(&1), "seen from the north");
    assert!(eye_to([30.0, 4.0]).contains(&2) && !eye_to([30.0, 4.0]).contains(&4), "seen from the east");
    assert!(eye_to([-20.0, 4.0]).contains(&4) && !eye_to([-20.0, 4.0]).contains(&2), "seen from the west");
}

#[test]
fn looking_steeply_down_hides_nothing_and_bad_input_hides_nothing() {
    assert!(near_walls([5.0, -20.0], [5.0, 4.0], 3.0, STEEP, &house()).is_empty());
    assert!(near_walls([5.0, 4.0], [5.0, 4.0], 3.0, 0.5, &house()).is_empty(), "eye at the target");
    assert!(near_walls([5.0, -20.0], [5.0, 4.0], 0.0, 0.5, &house()).is_empty());
    assert!(near_walls([5.0, -20.0], [5.0, 4.0], f64::NAN, 0.5, &house()).is_empty());
    assert!(near_walls([5.0, -20.0], [5.0, 4.0], 3.0, 0.5, &[]).is_empty(), "an empty storey");
}

#[test]
fn a_wall_beside_the_view_stays() {
    let beside = [seg(9, [30.0, -10.0], [30.0, 10.0])];
    assert!(near_walls([5.0, -20.0], [5.0, 4.0], 3.0, 0.5, &beside).is_empty());
}

/// The hidden walls are the screen's: a saved view keeps only its own set.
#[test]
fn the_game_cut_is_never_part_of_the_views_hidden_set() {
    use crate::editor::Sel;
    let mut n = crate::view3d::Nav::default();
    n.set_view_hidden([Sel::Wall(1)].into());
    let rev = n.hidden_rev;
    n.set_auto_hidden([Sel::Wall(2), Sel::Opening(7)].into());
    assert!(n.hidden_rev > rev, "the scene is rebuilt");
    let all: HashSet<Sel> = [Sel::Wall(1), Sel::Wall(2), Sel::Opening(7)].into();
    assert_eq!(n.hidden_all, all);
    assert_eq!(n.view_hidden, [Sel::Wall(1)].into(), "what a view saves");
    let rev = n.hidden_rev;
    n.set_auto_hidden([Sel::Wall(2), Sel::Opening(7)].into());
    assert_eq!(n.hidden_rev, rev, "the same set rebuilds nothing");
    n.set_auto_hidden(HashSet::new());
    assert_eq!(n.hidden_all, n.view_hidden);
}

#[test]
fn step_target_moves_over_the_ground_along_the_view() {
    let mut cam = OrbitCamera::default();
    cam.yaw = 0.0;
    cam.pitch = 0.6;
    let z = cam.target.z;
    let fwd = -cam.back();
    step_target(&mut cam, (1.0, 0.0, 0.0), 0.05, false);
    assert!((cam.target.z - z).abs() < 1e-6);
    assert!(cam.target.truncate().dot(fwd.truncate().normalize()) > 0.1, "{:?}", cam.target);
    let t = cam.target;
    step_target(&mut cam, (0.0, 0.0, 0.0), 0.05, true);
    assert_eq!(cam.target, t);
    // a long frame does not throw the view across the model
    let mut a = OrbitCamera::default();
    let mut b = OrbitCamera::default();
    step_target(&mut a, (1.0, 0.0, 0.0), 0.1, false);
    step_target(&mut b, (1.0, 0.0, 0.0), 5.0, false);
    assert_eq!(a.target, b.target);
}

#[test]
fn the_lens_goes_back_with_the_scheme_and_a_parallel_view_is_left_alone() {
    let mut cam = OrbitCamera::default();
    let (fov, dist) = (cam.fov_y, cam.distance);
    let mut saved = None;
    apply_lens(&mut cam, &mut saved, Scheme::Game);
    assert!((cam.fov_y - GAME_FOV).abs() < 1e-5 && cam.distance > dist * 2.0);
    apply_lens(&mut cam, &mut saved, Scheme::Game);
    assert_eq!(saved, Some(fov), "the saved lens is the person's, not the game one");
    apply_lens(&mut cam, &mut saved, Scheme::Pro);
    assert!((cam.fov_y - fov).abs() < 1e-5 && (cam.distance - dist).abs() < 1e-3);
    assert_eq!(saved, None);
    let mut ortho = OrbitCamera { ortho: true, ..Default::default() };
    apply_lens(&mut ortho, &mut saved, Scheme::Game);
    assert_eq!((ortho.fov_y, ortho.distance), (fov, dist));
}

#[test]
fn the_scheme_is_kept_in_the_preferences() {
    let mut p = Prefs::default();
    assert_eq!(p.nav_scheme, Scheme::Pro);
    p.nav_scheme = Scheme::Game;
    assert_eq!(Prefs::parse(&p.text()).nav_scheme, Scheme::Game);
    assert_eq!(Prefs::parse("nav.scheme=fps\n").nav_scheme, Scheme::Pro, "unknown value");
    assert_eq!(Prefs::parse("nav.scheme=classic\nnav.seen=1\n").nav_scheme, Scheme::Classic);
}

/// People who used the program before the schemes are told once; new ones get the first-start
/// card; both stop being asked after the card was seen.
#[test]
fn old_files_are_told_once_and_new_ones_see_the_first_card() {
    let old = Prefs::parse("layout.first_run_done=1\nprops_width=300\n");
    assert!(old.nav_existing && !old.nav_seen, "an old file: the note is due");
    assert_eq!(old.nav_scheme, Scheme::Pro, "the new default");
    let seen = Prefs { nav_seen: true, ..old.clone() };
    let again = Prefs::parse(&seen.text());
    assert!(again.nav_seen && again.nav_existing, "the note stays the note, and is not shown again");
    let fresh = Prefs::parse("");
    assert!(!fresh.nav_existing, "no file, no note");
    // a user who chose the old scheme from the note keeps it
    let back = Prefs { nav_scheme: Scheme::Classic, nav_seen: true, ..old };
    assert_eq!(Prefs::parse(&back.text()).nav_scheme, Scheme::Classic);
}

#[test]
fn the_card_and_settings_move_the_same_state() {
    let mut p = Prefs::parse("layout.first_run_done=1\n");
    set_notice(p.nav_seen, p.nav_existing);
    assert!(!seen() && existing_user());
    choose(Scheme::Classic);
    assert!(seen() && current() == Scheme::Classic);
    assert!(sync_prefs(&mut p), "the choice is written");
    assert!(p.nav_scheme == Scheme::Classic && p.nav_seen);
    assert!(!sync_prefs(&mut p), "nothing more to write");
    // a change in Settings reaches the canvas
    p.nav_scheme = Scheme::Game;
    sync_prefs(&mut p);
    assert_eq!(current(), Scheme::Game);
}

#[test]
fn every_text_of_the_schemes_exists_in_the_languages_we_write_ourselves() {
    use ddc_ui::{Catalog, Lang};
    let keys = [
        "v3d.hint.nav_pro",
        "v3d.hint.nav_game",
        "v3d.hint.nav_keys",
        "v3d.nav.orbit",
        "v3d.nav.orbit_tip",
        "v3d.nav.pan",
        "v3d.nav.pan_tip",
        "v3d.nav.fit",
        "v3d.nav.fit_tip",
        "v3d.nav.card_new",
        "v3d.nav.card_changed",
        "v3d.nav.card_changed_body",
        "v3d.nav.card_ok",
        "v3d.nav.card_game",
        "v3d.nav.card_classic",
        "v3d.nav.card_back",
        "settings.nav_scheme",
        "settings.nav_scheme_desc",
        "settings.nav_scheme.pro",
        "settings.nav_scheme.game",
        "settings.nav_scheme.classic",
        "cmd.view.zoom_in",
        "cmd.view.zoom_in.desc",
        "cmd.view.zoom_out",
        "cmd.view.zoom_out.desc",
        "settings.nav_touchpad",
        "settings.nav_touchpad_desc",
        "settings.nav_touchpad_on",
    ];
    let mut bad = vec![];
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
        let c = Catalog::new(lang);
        for k in keys {
            let t = c.t_in(lang, k);
            if t.is_empty() || t == k {
                bad.push(format!("{lang:?} {k}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
    for k in keys.iter().filter(|k| k.starts_with("v3d.")) {
        assert!(crate::view3d::LABEL_KEYS.contains(k), "{k} is not loaded with the 3D labels");
    }
}

#[test]
fn the_first_start_screen_can_switch_off_the_first_card_but_not_the_note() {
    assert!(!first_card_off());
    set_first_card_off(true);
    assert!(first_card_off());
    set_first_card_off(false);
}

/// Whatever the keys and the tool state, the left button alone never navigates in the default and
/// the game scheme.
#[test]
fn the_left_button_alone_never_navigates_outside_the_classic_scheme() {
    for s in [Scheme::Pro, Scheme::Game] {
        for bits in 0..4u8 {
            let k = Keys { shift: bits & 1 != 0, ctrl: false, space: false };
            for capture in [false, true] {
                let g = gesture(s, LEFT, k, capture, None);
                assert!(matches!(g, Gesture::None | Gesture::Tool), "{s:?} {k:?} capture {capture}: {g:?}");
            }
        }
        assert!(left_selects(None, false) || current() == Scheme::Classic);
    }
}
