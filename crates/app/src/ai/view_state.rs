// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The screen state the AI view tools change, on the UI thread. Nothing here touches the model:
//! selection, temporary isolation (`isolate::Vis`), plan zoom, 3D camera and a color override
//! layered on the view graphics. The view from before the first change is kept, and Reset view
//! (the tool or the button) brings exactly that back.

use super::sets::Key;
use super::view_tools::{CutAsk, Legend, Look, ViewCmd};
use crate::editor::Sel;
use crate::isolate::{Part, TempMode};
use crate::shell::EditorApp;
use crate::view_gfx_ui::GfxLayer;
use ddc_geom::{v2, V2};
use ddc_model::ElKey;
use ddc_render::glam::Vec3;
use ddc_render::Aabb;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Tables drawn in plan by lines only: their color goes on the line too.
const LINED: [&str; 3] = ["opening", "mep_run", "railing"];
/// Colored layers kept: plan, 3D and a few sections.
const TINT_CACHE: usize = 8;

/// The view before the assistant changed it.
struct Saved {
    temp: TempMode,
    selection: Vec<Sel>,
    level: i64,
    center: V2,
    scale: f64,
    camera: ddc_render::OrbitCamera,
    view3d: bool,
    section: Option<i64>,
    section_box: Option<Aabb>,
    section_plane: Option<crate::view3d::section_plane::Cut>,
    free: Option<crate::view3d::free_plane::FreePlane>,
    turn: f32,
    caps: bool,
    level_view: Option<(i64, f64)>,
    fitted: bool,
}

struct Tint {
    rev: u64,
    fills: HashMap<(&'static str, i64), u32>,
}

/// What the person asked of the view panel this frame; run with the app at the next `tick`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Row(usize),
    Reset,
}

/// What the view panel says about the assistant's view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub shown: usize,
    pub isolated: usize,
    pub hidden: usize,
}

#[derive(Default)]
struct State {
    saved: Option<Saved>,
    tint: Option<Arc<Tint>>,
    legend: Option<Arc<Legend>>,
    status: Status,
    next_rev: u64,
    cache: Vec<(Arc<GfxLayer>, Arc<GfxLayer>)>,
    ask: Option<Ask>,
    hover: Option<usize>,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|s| f(&mut s.borrow_mut()))
}

/// The assistant changed the view and Reset view would bring something back.
pub fn active() -> bool {
    with(|s| s.saved.is_some()) || crate::pointcloud::ai_changed()
}

pub fn legend() -> Option<Arc<Legend>> {
    with(|s| s.legend.clone())
}

pub fn status() -> Status {
    with(|s| s.status)
}

fn els(keys: &[Key]) -> Vec<ElKey> {
    keys.iter().map(Key::el).collect()
}

/// Selections and 3D parts of live keys; roofs, stairs and railings have only a part.
fn split(keys: &[Key]) -> (Vec<Sel>, Vec<Part>) {
    let (mut sels, mut parts) = (vec![], vec![]);
    for k in keys {
        let (s, p) = super::preview::hide_of(&k.el());
        sels.extend(s);
        parts.extend(p);
    }
    (sels, parts)
}

fn remember(app: &EditorApp) {
    with(|s| {
        if s.saved.is_none() {
            s.saved = Some(Saved {
                temp: app.plan.b.vis.temp_mode(),
                selection: app.ed.selection.clone(),
                level: app.ed.level,
                center: app.plan.center,
                scale: app.plan.scale,
                camera: app.view.camera.clone(),
                view3d: app.view3d,
                section: app.section,
                section_box: app.view.section_box,
                section_plane: app.view.section_plane,
                free: app.view.free,
                turn: app.view.turn,
                caps: app.view.nav.caps,
                level_view: app.view.nav.level_view,
                fitted: !app.view.needs_fit(),
            });
        }
    });
}

#[cfg(test)]
thread_local!(static BODIES_SEEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// Counts the bodies framing looks at, for the test of its cost.
fn seen() {
    #[cfg(test)]
    BODIES_SEEN.with(|n| n.set(n.get() + 1));
}

/// Plan points of the selected elements on the current level: one pass over the model,
/// whatever the selection holds (an assistant selects every element of a large import).
fn points(app: &EditorApp, sels: &[Sel]) -> Vec<V2> {
    let ed = &app.ed;
    let want: HashSet<Sel> = sels.iter().copied().collect();
    let mut out = vec![];
    for w in ed.walls.iter().filter(|w| want.contains(&Sel::Wall(w.id))) {
        out.extend([w.a, w.b]);
    }
    let holes: Vec<_> = ed.openings.iter().filter(|o| want.contains(&Sel::Opening(o.id))).collect();
    if !holes.is_empty() {
        let walls: HashMap<i64, (V2, V2)> = ed.walls.iter().map(|w| (w.id, (w.a, w.b))).collect();
        for o in holes {
            let Some(&(a, b)) = walls.get(&o.wall) else { continue };
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len = (dx * dx + dy * dy).sqrt().max(1e-9);
            let at = |t: f64| v2(a.x + dx / len * t, a.y + dy / len * t);
            out.extend([at(o.along), at(o.along + o.width)]);
        }
    }
    for body in ed.bodies.iter().inspect(|_| seen()).filter(|b| want.contains(&Sel::Body(b.kind, b.id))) {
        out.extend(body.hull.iter().copied());
    }
    out
}

/// Plan and 3D go to the selection; a selection without plan points keeps the plan as it is.
fn frame(app: &mut EditorApp) {
    if app.view3d {
        app.run("view.zoom_sel_3d");
        return;
    }
    let pts = points(app, &app.ed.selection);
    let Some(first) = pts.first() else {
        crate::open::summary::frame_selection(app);
        return;
    };
    let (mut lo, mut hi) = (*first, *first);
    for p in &pts {
        lo = v2(lo.x.min(p.x), lo.y.min(p.y));
        hi = v2(hi.x.max(p.x), hi.y.max(p.y));
    }
    let span = ((hi.x - lo.x).max(hi.y - lo.y) * 1.2).max(1.0);
    app.plan.center = v2((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
    app.plan.scale = (320.0 / span).clamp(20.0, 2000.0);
}

fn select(app: &mut EditorApp, keys: &[Key]) {
    app.ed.selection = split(keys).0;
}

/// Runs a view command; returns the keys to keep lit (shown and selected elements).
pub fn apply(app: &mut EditorApp, cmd: &ViewCmd) -> Vec<ElKey> {
    match cmd {
        ViewCmd::Reset => {
            reset(app);
            vec![]
        }
        ViewCmd::AskRestore(p) => {
            crate::collab::versions_win::ask_restore(app, p.clone());
            vec![]
        }
        ViewCmd::Show { keys, level } => {
            remember(app);
            if let Some(l) = level {
                if *l != app.ed.level {
                    app.ed.set_level(*l);
                }
            }
            select(app, keys);
            frame(app);
            with(|s| s.status.shown = keys.len());
            els(keys)
        }
        ViewCmd::Select(keys) => {
            remember(app);
            select(app, keys);
            with(|s| s.status.shown = keys.len());
            els(keys)
        }
        ViewCmd::Isolate { keys, hide } => {
            remember(app);
            let (sels, parts) = split(keys);
            let vis = &mut app.plan.b.vis;
            if *hide {
                vis.hide_parts(&sels, &parts);
            } else {
                vis.isolate_parts(&app.ed, &sels, &parts);
            }
            with(|s| {
                if *hide {
                    s.status.hidden += keys.len();
                    s.status.isolated = 0;
                } else {
                    s.status.isolated = keys.len();
                    s.status.hidden = 0;
                }
            });
            vec![]
        }
        ViewCmd::Color(lg) => {
            remember(app);
            color(lg.clone());
            vec![]
        }
        ViewCmd::Look(l) => {
            remember(app);
            look(app, l);
            vec![]
        }
        ViewCmd::ThreeD { fit, section_box } => {
            remember(app);
            three_d(app, *fit, *section_box);
            vec![]
        }
        ViewCmd::Underlays { ids, on, grey } => {
            let ds = &mut app.plan.drawings;
            for d in ds.list.iter_mut().filter(|d| ids.contains(&d.id)) {
                (d.on_sheets, d.print_grey) = (on.unwrap_or(d.on_sheets), grey.unwrap_or(d.print_grey));
            }
            ds.touch();
            vec![]
        }
        ViewCmd::PlaceBeside(p) => {
            let ds = &mut app.plan.drawings;
            let held = ds.list.iter().map(|d| (d.name.as_str(), d.level, &d.u));
            if let Some(p) = super::place_underlay::beside(held, p) {
                ds.add_underlay(p.underlay.clone(), 1.0, &p.name, None, p.level, crate::drawing::Origin::AsIs, ddc_geom::v2(0.0, 0.0));
                ds.record_import();
                crate::far_note::arrived(app);
            }
            vec![]
        }
        ViewCmd::PlaceUnderlay(p) => {
            let (u, level) = (p.underlay.clone(), p.level);
            let ds = &mut app.plan.drawings;
            // the same name on the same level is the older placing of this picture
            if let Some(k) = ds.list.iter().position(|d| d.name == p.name && d.level == level) {
                ds.remove(k);
            }
            ds.add_underlay(u, 1.0, &p.name, None, level, crate::drawing::Origin::AsIs, ddc_geom::v2(0.0, 0.0));
            // one undo step, as the import window's placing is
            ds.record_import();
            crate::far_note::arrived(app);
            vec![]
        }
        ViewCmd::OpenSample => {
            crate::help::open_sample(app);
            vec![]
        }
        ViewCmd::ModalRun { mode, run } => {
            crate::modal_run::adopt_and_show(app, *mode, run);
            vec![]
        }
    }
}

/// The same commands the cube buttons and the ribbon run.
fn three_d(app: &mut EditorApp, fit: bool, section_box: Option<bool>) {
    // before 3D is shown: from another view the command waits for the scene of the model as it is
    match section_box {
        Some(true) if app.view.section_box.is_none() => _ = app.run("view.section_box"),
        Some(false) if app.view.section_box.is_some() => app.view.change_cut(|v| v.toggle_section_box(None)),
        _ => {}
    }
    app.show_3d();
    app.section = None;
    if fit {
        app.view.fit_asked();
    }
}

/// Model metres to the scene (heights are from the level elevation there), then camera and cut.
/// No undo step of its own: `reset` is the one step back.
fn look(app: &mut EditorApp, l: &Look) {
    app.view.nav.late.drop_waiting();
    app.show_3d();
    app.section = None;
    let o = app.ed.scene_origin();
    let at = |p: [f64; 3]| o.to_scene(p);
    if let Some(cut) = &l.cut {
        let v = &mut app.view;
        (v.section_box, v.section_plane, v.free, v.turn) = (None, None, None, 0.0);
        v.nav.level_view = None;
        v.boxed.clear();
        match cut {
            CutAsk::Off => {}
            CutAsk::Box { min, max, turn } => {
                v.section_box = Some(Aabb { min: at(*min), max: at(*max) });
                v.turn = *turn;
                v.nav.caps = true;
            }
            CutAsk::Plane { point, normal } => {
                let n = Vec3::from(normal.map(|v| v as f32));
                v.free = crate::view3d::free_plane::FreePlane::new(at(*point), n);
                v.nav.caps = true;
            }
        }
    }
    app.view.nav.anim = None;
    app.view.nav.walk = None;
    let cam = &mut app.view.camera;
    if let Some((yaw, pitch)) = l.from {
        (cam.yaw, cam.pitch) = (yaw, pitch);
    }
    if let Some((lo, hi)) = l.frame {
        let far = cam.scene_radius;
        // a square frame fits whatever the window's shape is
        cam.fit(&Aabb { min: at(lo), max: at(hi) }, 1.0);
        cam.scene_radius = cam.scene_radius.max(far);
        app.view.keep_camera();
    }
}

fn color(lg: Arc<Legend>) {
    with(|s| {
        s.next_rev += 1;
        let mut fills = HashMap::new();
        for r in &lg.rows {
            for k in r.keys.iter() {
                fills.insert((k.table(), k.id), r.rgb);
            }
        }
        s.tint = Some(Arc::new(Tint {
            rev: s.next_rev,
            fills,
        }));
        s.cache.clear();
        s.legend = Some(lg);
        s.hover = None;
    });
}

/// Reset view: the view from before the first change, the colors gone.
pub fn reset(app: &mut EditorApp) {
    crate::pointcloud::ai_reset();
    let saved = with(|s| {
        let saved = s.saved.take();
        *s = State {
            next_rev: s.next_rev,
            ..State::default()
        };
        saved
    });
    let Some(v) = saved else {
        return;
    };
    app.plan.b.vis.set_temp_mode(v.temp);
    if app.ed.level != v.level {
        app.ed.set_level(v.level);
        // the kept camera and cuts are measured from that level
        app.view.rebase(app.ed.elevation);
    }
    app.ed.selection = v.selection;
    app.plan.center = v.center;
    app.plan.scale = v.scale;
    app.view.camera = v.camera;
    app.view3d = v.view3d;
    app.section = v.section;
    app.view.section_box = v.section_box;
    app.view.section_plane = v.section_plane;
    app.view.free = v.free;
    app.view.turn = v.turn;
    app.view.nav.caps = v.caps;
    app.view.nav.level_view = v.level_view;
    app.view.boxed.clear();
    // a fit still pending would move the camera just restored
    if v.fitted {
        app.view.keep_camera();
    } else {
        app.view.refit();
    }
}

/// Another project: the kept view belongs to the old one and is dropped, not restored.
pub fn forget() {
    crate::pointcloud::ai_forget();
    with(|s| {
        *s = State {
            next_rev: s.next_rev,
            ..State::default()
        }
    });
}

/// The view graphics with the color override on top; `base` itself without one. Called by
/// `view_gfx_ui::layer` for every view, so plan, 3D and sections color alike.
pub fn tinted(base: Arc<GfxLayer>) -> Arc<GfxLayer> {
    with(|s| {
        let Some(t) = s.tint.clone() else {
            return base;
        };
        if let Some((_, out)) = s.cache.iter().find(|(b, _)| Arc::ptr_eq(b, &base)) {
            return out.clone();
        }
        let mut g = (*base).clone();
        let paint = Arc::make_mut(&mut g.paint);
        for (&key, &rgb) in &t.fills {
            let e = paint.elems.entry(key).or_default();
            e.over.fill = Some(rgb);
            if LINED.contains(&key.0) {
                e.over.line = Some(rgb);
            }
        }
        // a stamp no plain layer has: the 3D scene and the plan edges rebuild once per change
        g.stamp = base.stamp ^ t.rev.rotate_left(40) ^ (1u64 << 63);
        let out = Arc::new(g);
        if s.cache.len() >= TINT_CACHE {
            s.cache.remove(0);
        }
        s.cache.push((base, out.clone()));
        out
    })
}

/// From the view panel (drawn without the app): a legend row or Reset view was clicked.
pub fn ask(a: Ask) {
    with(|s| s.ask = Some(a));
}

/// The legend row under the pointer this frame.
pub fn hover(row: Option<usize>) {
    with(|s| s.hover = row);
}

/// Elements of the hovered legend row, lit like a card row.
pub fn hover_keys() -> Option<Vec<ElKey>> {
    with(|s| {
        let lg = s.legend.as_ref()?;
        Some(els(&lg.rows.get(s.hover?)?.keys))
    })
}

/// Runs what the panel asked last frame. A legend row selects its elements.
pub fn tick(app: &mut EditorApp) -> Option<Vec<ElKey>> {
    let (a, lg) = with(|s| (s.ask.take(), s.legend.clone()));
    match a? {
        Ask::Reset => {
            reset(app);
            Some(vec![])
        }
        Ask::Row(i) => {
            let keys = lg?.rows.get(i)?.keys.clone();
            Some(apply(app, &ViewCmd::Select(keys)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::view_tools::{self, Bucket, Found, FoundBy};
    use crate::editor::Editor;
    use crate::isolate::Temp;

    fn app_of(ed: Editor) -> EditorApp {
        forget();
        EditorApp::new(ed, None, "test".into())
    }

    fn snapshot(app: &EditorApp) -> String {
        format!(
            "{:?} {:?} {:?} {} {:?} {} {:?}",
            app.plan.b.vis.temp,
            app.plan.b.vis.parts,
            app.ed.selection,
            app.ed.level,
            app.plan.center,
            app.plan.scale,
            app.view.camera,
        )
    }

    fn base_layer() -> Arc<GfxLayer> {
        Arc::new(GfxLayer::default())
    }

    #[test]
    fn framing_a_large_selection_is_one_pass_over_the_model() {
        const N: usize = 2_000;
        let mut app = app_of(Editor::new_in_memory().unwrap());
        app.ed.bodies = (0..N)
            .map(|i| crate::editor::bodies::BodyItem {
                kind: crate::editor::bodies::BodyKind::Mesh,
                id: i as i64 + 1,
                category: String::new(),
                name: String::new(),
                hull: vec![v2(i as f64, 0.0), v2(i as f64 + 1.0, 2.0)],
                zmin: 0.0,
                zmax: 1.0,
                mesh: None,
            })
            .collect();
        let keys: Arc<Vec<Key>> = Arc::new((1..=N as i64).map(|id| Key { cat: "imported", id }).collect());
        BODIES_SEEN.with(|n| n.set(0));
        apply(&mut app, &ViewCmd::Show { keys, level: None });
        // one scan per selected element would look at N * N bodies
        assert_eq!(BODIES_SEEN.with(|n| n.get()), N);
        assert!((app.plan.center.x - N as f64 / 2.0).abs() < 1e-6, "{:?}", app.plan.center);
    }

    #[test]
    fn set_3d_view_opens_3d_fits_and_sets_the_box() {
        let (ed, _) = view_tools::tests::windows(2, &[]);
        let mut app = app_of(ed);
        let sc = app.ed.scene_all();
        app.scene = sc;
        app.view.keep_camera();
        apply(&mut app, &ViewCmd::ThreeD { fit: false, section_box: Some(true) });
        assert!(app.view3d && app.section.is_none());
        assert!(app.view.section_box.is_some(), "the box is on");
        assert!(!app.view.needs_fit(), "fit: false keeps the camera");
        apply(&mut app, &ViewCmd::ThreeD { fit: true, section_box: Some(true) });
        assert!(app.view.section_box.is_some(), "asked on, stays on");
        assert!(app.view.needs_fit());
        apply(&mut app, &ViewCmd::ThreeD { fit: false, section_box: Some(false) });
        assert!(app.view.section_box.is_none());
        apply(&mut app, &ViewCmd::ThreeD { fit: false, section_box: None });
        assert!(app.view.section_box.is_none(), "None leaves it");
    }

    #[test]
    fn underlays_are_switched_by_the_assistant() {
        let (ed, _) = view_tools::tests::windows(2, &[]);
        let mut app = app_of(ed);
        for n in ["a", "b"] {
            let u = ddc_io::drawing_model::Underlay::default();
            app.plan.drawings.add_underlay(u, 1.0, n, None, 1, crate::drawing::Origin::AsIs, v2(0.0, 0.0));
        }
        let list = view_tools::underlays(&app);
        assert!(list.len() == 2 && list.iter().all(|u| u.on && u.grey), "new ones: on, grey and thin: {list:?}");
        let version = app.plan.drawings.version;
        apply(&mut app, &ViewCmd::Underlays { ids: vec![list[1].id], on: None, grey: Some(false) });
        apply(&mut app, &ViewCmd::Underlays { ids: vec![list[0].id], on: Some(false), grey: None });
        let of = |u: &view_tools::UnderlayInfo| (u.on, u.grey);
        assert_eq!(view_tools::underlays(&app).iter().map(of).collect::<Vec<_>>(), [(false, true), (true, false)]);
        assert!(app.plan.drawings.version > version, "the sheets and the saved project follow");
    }

    #[test]
    fn reset_restores_the_previous_view() {
        let (ed, ids) = view_tools::tests::windows(8, &[1]);
        let mut app = app_of(ed);
        let first = Sel::Opening(ids[5]);
        app.ed.selection = vec![first];
        app.plan.center = v2(-3.0, 4.0);
        app.plan.scale = 77.0;
        let before = snapshot(&app);
        let keys: Arc<Vec<Key>> =
            Arc::new(ids[..3].iter().map(|id| Key { cat: "window", id: *id }).collect());
        let lit = apply(&mut app, &ViewCmd::Show { keys: keys.clone(), level: None });
        assert_eq!(lit.len(), 3);
        assert_eq!(app.ed.selection.len(), 3);
        assert_ne!(snapshot(&app), before, "Show selects and zooms");
        apply(&mut app, &ViewCmd::Isolate { keys: keys.clone(), hide: false });
        assert!(matches!(app.plan.b.vis.temp, Temp::Isolate(_)));
        let g = view_tools::color_groups(&app.ed, "fire_rating", Some(&keys[..])).unwrap();
        apply(&mut app, &ViewCmd::Color(Arc::new(view_tools::legend("fire_rating", g))));
        let base = base_layer();
        assert!(!Arc::ptr_eq(&tinted(base.clone()), &base), "the views are colored");
        assert!(active());
        apply(&mut app, &ViewCmd::Reset);
        assert_eq!(snapshot(&app), before, "everything the tools changed is back");
        assert!(!active() && legend().is_none());
        assert!(Arc::ptr_eq(&tinted(base.clone()), &base), "the colors are gone");
        assert_eq!(status(), Status::default());
        // a second reset has nothing to bring back and changes nothing
        apply(&mut app, &ViewCmd::Reset);
        assert_eq!(snapshot(&app), before);
    }

    #[test]
    fn reset_brings_an_isolated_linked_element_back() {
        let (ed, ids) = view_tools::tests::windows(4, &[]);
        let mut app = app_of(ed);
        app.plan.b.vis.isolate_link((7, 3));
        let keys = Arc::new(vec![Key { cat: "window", id: ids[0] }]);
        apply(&mut app, &ViewCmd::Isolate { keys, hide: false });
        assert!(!app.plan.b.vis.link_visible((7, 3)));
        apply(&mut app, &ViewCmd::Reset);
        assert!(app.plan.b.vis.link_visible((7, 3)), "nothing at all would be drawn");
    }

    #[test]
    fn the_view_kept_is_the_one_before_the_first_change() {
        let (ed, ids) = view_tools::tests::windows(4, &[]);
        let mut app = app_of(ed);
        let before = snapshot(&app);
        let one = Arc::new(vec![Key { cat: "window", id: ids[0] }]);
        let two = Arc::new(vec![Key { cat: "window", id: ids[1] }]);
        apply(&mut app, &ViewCmd::Show { keys: one, level: None });
        apply(&mut app, &ViewCmd::Isolate { keys: two.clone(), hide: true });
        assert_eq!(status().hidden, 1);
        apply(&mut app, &ViewCmd::Select(two));
        reset(&mut app);
        assert_eq!(snapshot(&app), before);
    }

    #[test]
    fn a_legend_row_click_selects_its_elements_and_hover_lights_them() {
        let (ed, ids) = view_tools::tests::windows(6, &[0, 4]);
        let mut app = app_of(ed);
        let windows: Vec<Key> = ids.iter().map(|id| Key { cat: "window", id: *id }).collect();
        let g = view_tools::color_groups(&app.ed, "fire_rating", Some(&windows[..])).unwrap();
        apply(&mut app, &ViewCmd::Color(Arc::new(view_tools::legend("fire_rating", g))));
        let lg = legend().unwrap();
        let empty = lg.rows.iter().position(|r| r.bucket == Bucket::Empty).unwrap();
        hover(Some(empty));
        assert_eq!(hover_keys().map(|k| k.len()), Some(2));
        ask(Ask::Row(empty));
        let lit = tick(&mut app).unwrap();
        assert_eq!(lit.len(), 2);
        let mut sel = app.ed.selection.clone();
        sel.sort_by_key(|s| format!("{s:?}"));
        let mut want = vec![Sel::Opening(ids[0]), Sel::Opening(ids[4])];
        want.sort_by_key(|s| format!("{s:?}"));
        assert_eq!(sel, want);
        assert!(tick(&mut app).is_none(), "one click, one run");
        ask(Ask::Reset);
        tick(&mut app);
        assert!(!active());
    }

    #[test]
    fn a_tinted_layer_paints_fill_and_opening_lines_and_is_cached() {
        let (ed, ids) = view_tools::tests::windows(4, &[]);
        let mut app = app_of(ed);
        let keys: Vec<Key> = ids.iter().map(|id| Key { cat: "window", id: *id }).collect();
        let g = view_tools::color_groups(&app.ed, "fire_rating", Some(&keys[..])).unwrap();
        apply(&mut app, &ViewCmd::Color(Arc::new(view_tools::legend("fire_rating", g))));
        let base = base_layer();
        let a = tinted(base.clone());
        assert!(Arc::ptr_eq(&a, &tinted(base.clone())), "one layer per base and change");
        assert_ne!(a.stamp, base.stamp);
        let e = a.paint.elem("opening", ids[0]).unwrap();
        assert!(e.over.fill.is_some() && e.over.line == e.over.fill);
        reset(&mut app);
    }

    /// The showcase: find windows without a fire rating, show 4 of 202, color by fire rating.
    #[test]
    fn showcase_windows_without_fire_rating() {
        let unrated = [7, 58, 120, 199];
        let (ed, ids) = view_tools::tests::windows(202, &unrated);
        let mut app = app_of(ed);
        let before = snapshot(&app);
        // 1. find: the same set query_elements returns, with its scope
        let h = view_tools::resolve_filter(&app.ed, "window fire_rating=empty").unwrap();
        assert_eq!((h.keys.len(), h.of), (4, 202));
        let found = Found {
            by: FoundBy::Query,
            what: h.what.clone(),
            keys: Arc::new(h.keys.clone()),
            of: h.of,
            level: h.level,
        };
        let en = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        assert_eq!(crate::ai::ui::found::count_line(&en, &found), "4 of 202");
        // 2. show: selected, lit and framed
        let lit = apply(&mut app, &ViewCmd::Show { keys: found.keys.clone(), level: h.level });
        assert_eq!(lit.len(), 4);
        let mut sel: Vec<i64> = app
            .ed
            .selection
            .iter()
            .filter_map(|s| match s {
                Sel::Opening(id) => Some(*id),
                _ => None,
            })
            .collect();
        sel.sort_unstable();
        let mut want: Vec<i64> = unrated.iter().map(|i| ids[*i]).collect();
        want.sort_unstable();
        assert_eq!(sel, want);
        // 3. color by fire rating: every window in the legend, the 4 as "no value"
        let windows = view_tools::resolve_filter(&app.ed, "window").unwrap();
        let g =
            view_tools::color_groups(&app.ed, "fire_rating", Some(&windows.keys[..])).unwrap();
        let lg = view_tools::legend("fire_rating", g);
        assert_eq!(lg.count(), 202);
        let shown: Vec<(Bucket, usize)> =
            lg.rows.iter().map(|r| (r.bucket, r.keys.len())).collect();
        let rated: usize = (0..202).filter(|i| !unrated.contains(i)).count();
        let sixty = (0..202).filter(|i| !unrated.contains(i) && i % 3 == 0).count();
        assert_eq!(
            shown,
            vec![(Bucket::Value, rated - sixty), (Bucket::Value, sixty), (Bucket::Empty, 4)]
        );
        apply(&mut app, &ViewCmd::Color(Arc::new(lg)));
        let colored = tinted(base_layer());
        let painted = ids
            .iter()
            .filter(|id| colored.paint.elem("opening", **id).is_some_and(|e| e.over.fill.is_some()))
            .count();
        assert_eq!(painted, 202);
        // and back
        reset(&mut app);
        assert_eq!(snapshot(&app), before);
    }
}
