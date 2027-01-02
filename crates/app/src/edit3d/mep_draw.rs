// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing duct, pipe and cable tray runs in 3D. Points chain on a horizontal plane at the run
//! elevation (offset from the active level); a typed `+v`/`-v` or a Ctrl click above/below the last
//! point makes a riser. A connector, run end or run axis under the cursor snaps the point: a start
//! there takes that run's section, system and elevation, a later point there ends the run (tee or
//! connection). The run is written by the plan tool's model op (`mep_draw`): one undo step, elbows
//! and tees come from the network build.

use crate::scene_origin::SceneOrigin;
use std::sync::Arc;

use ddc_model::{MepDomain, MepHit, MepSnapSet};
use ddc_render::glam::Vec3;
use ddc_render::Ray;
use ddc_ui::i18n::Lang;
use egui::{Stroke, Vec2};

use super::mirror_array::Fx;
use super::snap::SnapKind;
use super::{fmt_len, math, paint, Edit3d, Tool};
use crate::editor::{Editor, OpFn};
use crate::tools::mep::Size;
use crate::tools::{self, Active};
use crate::wall_tool::MIN_LEN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Duct,
    Pipe,
    Tray,
}

impl Kind {
    pub fn command(self) -> &'static str {
        match self {
            Kind::Duct => "e3d.duct",
            Kind::Pipe => "e3d.pipe",
            Kind::Tray => "e3d.tray",
        }
    }

    fn plan(self) -> tools::Kind {
        match self {
            Kind::Duct => tools::Kind::Duct,
            Kind::Pipe => tools::Kind::Pipe,
            Kind::Tray => tools::Kind::Tray,
        }
    }

    fn fits(self, d: MepDomain) -> bool {
        match self {
            Kind::Duct => d == MepDomain::Duct,
            Kind::Pipe => d == MepDomain::Pipe,
            Kind::Tray => matches!(d, MepDomain::CableTray | MepDomain::Conduit),
        }
    }
}

/// Chain being drawn.
#[derive(Default)]
pub struct State {
    kind: Option<Kind>,
    /// Axis points, model coordinates (absolute z).
    pub pts: Vec<(f64, f64, f64)>,
    /// Run elevation (centreline) above the active level; kept between runs.
    pub z: Option<f64>,
    first: Option<MepHit>,
    snap: Option<(u64, Arc<MepSnapSet>)>,
    pub lang: Option<Lang>,
    /// Size, material, system and slope of the option bar, as in the plan tool.
    act: Option<Active>,
    /// The user's own size and the one taken from the run the chain starts on.
    lent: Option<(Size, Size)>,
    /// The user's own elevation and that of the network the chain starts on.
    lent_z: Option<(f64, f64)>,
    /// The run written last ends on a connector that did not take its system.
    apart: bool,
    /// Elements of the structure the run written last goes through.
    crossing: Vec<(&'static str, Option<usize>)>,
}

impl State {
    /// Tool switch: the chain is dropped; another kind takes its own default elevation.
    pub fn set_tool(&mut self, t: Tool) {
        let k = match t {
            Tool::Mep(k) => Some(k),
            _ => None,
        };
        if k.is_some() && k != self.kind {
            (self.z, self.act) = (None, None);
        }
        self.kind = k.or(self.kind);
        self.clear();
    }

    pub fn clear(&mut self) {
        self.pts.clear();
        self.first = None;
        if let (Some((own, taken)), Some(a)) = (self.lent.take(), &mut self.act) {
            if Size::of(&a.opts) == taken {
                own.put(&mut a.opts);
            }
        }
        // the next run is again at the elevation the user set, unless a riser changed it
        if let Some((own, taken)) = self.lent_z.take() {
            if self.z == Some(taken) {
                self.z = Some(own);
                if let Some(a) = &mut self.act {
                    a.opts.z = own;
                }
            }
        }
    }

    /// The tool was started: its options are the ones used last, in the plan or here.
    pub fn start(&mut self, ed: &Editor, ux: &ddc_ui::uxstate::UxState) {
        self.act = None;
        if let Some(a) = self.active(ed) {
            crate::quick::defaults::fill(a, ux);
        }
    }

    /// The options to remember; a size or elevation taken from a network is not the user's choice.
    pub fn options(&mut self) -> Option<&mut Active> {
        self.act.as_mut().filter(|_| self.lent.is_none() && self.lent_z.is_none())
    }

    fn active(&mut self, ed: &Editor) -> Option<&mut Active> {
        let kind = self.kind?.plan();
        if self.act.is_none() {
            self.act = Some(Active::new(kind, ed, self.lang.unwrap_or(Lang::En)));
        }
        let a = self.act.as_mut()?;
        (a.level, a.elevation) = (ed.level, ed.elevation);
        Some(a)
    }

    /// The option bar shows the size of the run or connector the chain starts on.
    fn take_size(&mut self, ed: &Editor) {
        let Some(hit) = self.first.clone() else { return };
        let Some(a) = self.active(ed) else { return };
        let own = Size::of(&a.opts);
        match hit {
            MepHit::Port(p) => {
                if !tools::mep::port_size(&mut a.opts, a.kind, &p) {
                    return;
                }
            }
            MepHit::RunEnd { run, .. } | MepHit::RunMid { run, .. } => {
                let Ok(r) = ed.model.mep_run(run) else { return };
                tools::mep::size_from(&mut a.opts, &r);
            }
        }
        self.lent = Some((own, Size::of(&a.opts)));
    }

    /// The option bar; a changed elevation makes a riser at the last point.
    fn bar(&mut self, ui: &mut egui::Ui, room: egui::Rect, ed: &mut Editor, dark: bool) -> f32 {
        let z = self.elev(ed) - ed.elevation;
        self.active(ed);
        let Some(mut a) = self.act.take() else { return tools::BAR_H };
        a.opts.z = z;
        let h = tools::options_3d_of(ui, room, ed, &mut a, dark);
        let dz = a.opts.z - z;
        self.act = Some(a);
        if dz.abs() > 1e-9 {
            self.rise(ed, dz);
        }
        h
    }

    /// Absolute elevation of the next point.
    pub fn elev(&mut self, ed: &Editor) -> f64 {
        if let Some(&(.., z)) = self.pts.last() {
            return z;
        }
        if self.z.is_none() {
            self.z = self.active(ed).map(|a| a.opts.z);
        }
        ed.elevation + self.z.unwrap_or(0.0)
    }

    /// Network point under `p` (model coordinates): a connector, then a run end, then a run axis
    /// of the tool's kind (and of the start's system), within `r` in plan and `zr` in height.
    pub fn hit(&mut self, ed: &Editor, p: (f64, f64, f64), r: f64, zr: f64) -> Option<MepHit> {
        let k = self.kind?;
        let set = match &self.snap {
            Some((rev, s)) if *rev == ed.revision => s.clone(),
            _ => {
                let s = Arc::new(ed.model.mep_snap_set().ok()?);
                self.snap = Some((ed.revision, s.clone()));
                s
            }
        };
        let want = self.first.as_ref().and_then(MepHit::system);
        let keep = move |d: MepDomain, sys: Option<i64>| {
            k.fits(d) && (sys.is_none() || want.is_none() || sys == want)
        };
        set.pick((p.0, p.1), r, (p.2 - zr, p.2 + zr), &keep)
    }

    /// A click at `p` (its z is ignored for a free point). The first point on a network starts
    /// there at its elevation; a later one ends the run: `Some` is the run to write.
    pub fn click(&mut self, ed: &Editor, p: (f64, f64, f64), hit: Option<MepHit>) -> Option<Option<MepHit>> {
        let z = self.elev(ed);
        if self.pts.is_empty() {
            let at = hit.as_ref().map_or((p.0, p.1, z), MepHit::at);
            let own = z - ed.elevation;
            let start = at.2 - ed.elevation;
            self.lent_z = hit.as_ref().map(|_| (own, start));
            self.z = Some(start);
            self.first = hit;
            self.pts.push(at);
            self.take_size(ed);
            return None;
        }
        let at = hit.as_ref().map_or(p, MepHit::at);
        if self.pts.last().is_some_and(|q| (q.0 - at.0).hypot(q.1 - at.1) < MIN_LEN) {
            // the second click of a double click; a network right above or below is joined
            let up = hit.filter(|_| (at.2 - z).abs() >= MIN_LEN)?;
            let kept = self.z;
            self.rise(ed, at.2 - z);
            self.z = kept;
            return Some(Some(up));
        }
        self.push((at.0, at.1, z));
        hit.map(Some)
    }

    /// Riser at the last point by `dz`; before the first point it shifts the start elevation.
    pub fn rise(&mut self, ed: &Editor, dz: f64) {
        let z = self.elev(ed) + dz;
        self.z = Some(z - ed.elevation);
        let Some(&(x, y, _)) = self.pts.last() else { return };
        // a riser changed again is still one riser
        let n = self.pts.len();
        if n >= 2 && (self.pts[n - 2].0 - x).hypot(self.pts[n - 2].1 - y) < 1e-6 {
            self.pts.pop();
        }
        self.push((x, y, z));
    }

    fn push(&mut self, p: (f64, f64, f64)) {
        let same = self.pts.last().is_some_and(|q| {
            (q.0 - p.0).abs() < 1e-6 && (q.1 - p.1).abs() < 1e-6 && (q.2 - p.2).abs() < 1e-6
        });
        if !same {
            self.pts.push(p);
        }
    }

    /// Writes the chain as one run (one undo step) and clears it; `last` is the network it ends on.
    pub fn commit(&mut self, ed: &mut Editor, last: Option<MepHit>) -> Result<i64, ddc_model::Error> {
        if self.pts.len() < 2 {
            return Err(ddc_model::Error::Invalid("e3d.err.mep_points".into()));
        }
        self.active(ed);
        let a = self.act.as_ref().ok_or_else(|| ddc_model::Error::Invalid("e3d.err.unsupported".into()))?;
        // the start run's section, unless another size was chosen for this chain
        let same = self.lent.is_some_and(|(_, taken)| taken == Size::of(&a.opts));
        let (name, kind, spec) =
            tools::mep::spec_3d(ed, a, (self.first.as_ref(), same), last.as_ref(), &self.pts)?;
        let ends = [self.first.as_ref(), last.as_ref()];
        self.apart = tools::mep::unfit(kind, ends) || tools::mep::elsewhere(ed, &name, ends);
        let id = Arc::new(std::sync::Mutex::new(0));
        let out = id.clone();
        ed.run_op(OpFn(Arc::new(move |m: &mut ddc_model::Model| {
            *out.lock().unwrap() = m.mep_draw(&name, kind, &spec)?;
            Ok(())
        })))?;
        ed.tool.layer.sync(&ed.model, ed.level, ed.revision, ed.hosted);
        self.clear();
        let id = *id.lock().unwrap();
        self.crossing = tools::mep::crossing(ed, id);
        Ok(id)
    }
}

/// Typed entry: a signed `+v`/`-v` is a rise, a plain value a length (before the first point: the
/// elevation above the level).
enum Typed {
    Rise(f64),
    Value(f64),
}

fn typed(s: &str, ed: &Editor) -> Option<Typed> {
    let s = s.trim();
    let (sign, body) = match s.chars().next()? {
        '+' => (Some(1.0), &s[1..]),
        '-' => (Some(-1.0), &s[1..]),
        _ => (None, s),
    };
    let v = crate::units::parse_edit_length(body, ed.tool.units)?;
    Some(match sign {
        Some(k) => Typed::Rise(k * v),
        None => Typed::Value(v),
    })
}

fn scene(p: (f64, f64, f64), o: SceneOrigin) -> Vec3 {
    o.to_scene([p.0, p.1, p.2])
}

impl Edit3d {
    /// The options of the running run tool, to be remembered for its next start.
    pub(crate) fn run_options(&mut self) -> Option<&mut Active> {
        matches!(self.tool, Tool::Mep(_)).then_some(())?;
        self.mep.options()
    }

    /// Writes the drawn run and says so; a refused one keeps its points and the reason is said.
    fn write_run(&mut self, ed: &mut Editor, end: Option<MepHit>) {
        ed.status = Some(match self.mep.commit(ed, end) {
            Ok(_) => {
                let done = super::tr(self.ru, &format!("cmd.{}", self.tool.command().unwrap_or("e3d")));
                let apart = self.mep.apart.then(|| crate::tr("mep.err.wrong_system", &[]));
                let crossing = self.mep.crossing.iter().map(|(key, n)| {
                    let text = crate::tr(key, &[]);
                    Some(n.map_or_else(|| text.clone(), |n| format!("{text}: {n}")))
                });
                [Some(done), apart].into_iter().chain(crossing).flatten().collect::<Vec<_>>().join(" \u{b7} ")
            }
            Err(e) => self.err(&e),
        });
    }

    /// One frame of the MEP run tool: cursor on the run plane, network snap, typed values, commit.
    /// Returns the height of its option bar.
    pub(super) fn mep_frame(&mut self, fx: Fx<'_>, dark: bool) -> f32 {
        let Fx {
            ui,
            painter,
            cam,
            ed,
            pointer,
            click,
            enter,
            shift,
            rect,
            ov,
            ..
        } = fx;
        let ctrl = ui.input(|i| i.modifiers.command);
        let (fg, bg) = (ov.ink, ov.plate);
        let z0 = ed.elevation;
        let origin = ed.scene_origin();
        let last = self.mep.pts.last().copied();
        let ray: Option<Ray> = pointer.map(|p| cam.ray(p));
        let typed = self.typing.as_deref().and_then(|s| typed(s, ed));
        let z = match (last, &typed) {
            (None, Some(Typed::Value(v))) => z0 + v,
            _ => self.mep.elev(ed),
        };
        let ends = pointer.is_some() && last.is_some() && crate::quick::menu::right_tap(ui.ctx());
        // a mistyped value is neither an empty Enter nor a click without one
        let unread = typed.is_none() && self.typing.as_deref().is_some_and(|s| !s.trim().is_empty());

        // cursor: vertical from the last point with Ctrl, else on the run plane (a geometry snap
        // gives its plan position)
        let mut cur: Option<(f64, f64, f64)> = None;
        let mut probes = vec![];
        if let (Some(r), Some(l), true) = (&ray, last, ctrl) {
            let o = scene(l, origin);
            cur = math::ray_line(r, o, Vec3::Z).map(|s| {
                let s = s as f64;
                let s = if let Some(Typed::Value(v)) = typed { v.copysign(s) } else { s };
                (l.0, l.1, l.2 + s)
            });
        } else if let Some(r) = &ray {
            use SnapKind as K;
            // a face or edge under the cursor is not a plan position at the run's height
            let body = self.snap.filter(|s| s.kind != K::Plane).map(|s| s.p);
            let point = self
                .snap
                .filter(|s| !matches!(s.kind, K::Plane | K::Face | K::Surface | K::Edge | K::Curve | K::Iso))
                .map(|s| s.p);
            let on = math::ray_plane(r, Vec3::new(0.0, 0.0, (z - z0) as f32), Vec3::Z).map(|h| h.1);
            probes.extend(body);
            probes.extend(on);
            cur = point.or(on).map(|p| {
                // a snapped corner of an element is read from the model, on the click
                let w = super::snap_exact::model(ed, self.snap.as_ref().filter(|_| click && point.is_some()), p);
                (w[0], w[1], z)
            });
        }
        if let (Some(c), Some(l), true, false) = (&mut cur, last, shift, ctrl) {
            if (c.0 - l.0).abs() > (c.1 - l.1).abs() {
                c.1 = l.1;
            } else {
                c.0 = l.0;
            }
        }
        if let (Some(c), Some(l), Some(Typed::Value(v)), false) = (&mut cur, last, &typed, ctrl) {
            let d = Vec2::new((c.0 - l.0) as f32, (c.1 - l.1) as f32).normalized();
            let d = if d.x.is_finite() { d } else { Vec2::X };
            *c = (l.0 + d.x as f64 * v, l.1 + d.y as f64 * v, z);
        }
        // network under the cursor: by the body hit (true 3D point), else on the run plane
        let mut hit = None;
        if typed.is_none() {
            for p in probes {
                let r = (cam.m_per_px(p) * 14.0).max(0.05) as f64;
                let w = origin.to_world(p);
                let pm = (w[0], w[1], w[2]);
                hit = self.mep.hit(ed, pm, r, r.max(0.3));
                if hit.is_some() {
                    break;
                }
            }
        }
        if let Some(h) = &hit {
            cur = Some(h.at());
        }

        // input
        let mut write: Option<Option<MepHit>> = None;
        if unread && (enter || click || ends) {
            self.say_unreadable(ed);
            if ends {
                self.right_used = Some(ui.ctx().cumulative_pass_nr());
            }
        } else if enter {
            match typed {
                Some(Typed::Rise(dz)) => self.mep.rise(ed, dz),
                Some(Typed::Value(v)) if self.mep.pts.is_empty() => self.mep.z = Some(v),
                Some(Typed::Value(_)) => {
                    if let (Some(c), Some(l), true) = (cur, last, ctrl) {
                        self.mep.rise(ed, c.2 - l.2);
                    } else if let Some(c) = cur {
                        self.mep.click(ed, c, None);
                    }
                }
                None => write = Some(None),
            }
            self.typing = None;
        } else if let (true, Some(c)) = (click, cur) {
            match (ctrl, last, &typed) {
                (_, _, Some(Typed::Rise(dz))) => self.mep.rise(ed, *dz),
                (true, Some(l), _) => self.mep.rise(ed, c.2 - l.2),
                (_, None, Some(Typed::Value(v))) => {
                    self.mep.z = Some(*v);
                    write = self.mep.click(ed, c, None);
                }
                _ => write = self.mep.click(ed, c, hit.clone()),
            }
            self.typing = None;
        } else if ends {
            write = Some(None);
            self.typing = None;
            self.right_used = Some(ui.ctx().cumulative_pass_nr());
        }
        if let Some(end) = write {
            self.write_run(ed, end);
            // a refused chain stays for correction, an empty one is just nothing
            if self.mep.pts.len() < 2 {
                self.mep.clear();
            }
        }

        // preview
        let mut way = self.mep.pts.clone();
        if let (Some(c), Some(l)) = (cur, self.mep.pts.last().copied()) {
            let to = (c.0, c.1, if ctrl { c.2 } else { l.2 });
            let (a, b) = (scene(l, origin), scene(to, origin));
            way.push(to);
            let txt = self.typing.clone().map_or_else(|| fmt_len((b - a).length(), ed), |t| format!("{t}▏"));
            paint::dim(painter, cam, a, b, &txt, fg, bg);
            if !ctrl && (c.2 - l.2).abs() > 1e-6 {
                way.push(c);
            }
        }
        let slope = self.mep.act.as_ref().map_or(0.0, |a| a.opts.slope);
        let line: Vec<Vec3> = tools::mep::sloped(&way, slope).into_iter().map(|p| scene(p, origin)).collect();
        paint::polyline(painter, cam, &line, Stroke::new(3.0, ov.preview));
        if let Some(c) = cur {
            if let Some(at) = cam.to_screen(scene(c, origin)) {
                let elev = self.mep.z.unwrap_or(0.0);
                let shown = if ctrl { c.2 - z0 } else { elev };
                let mut txt = format!("{} {}", self.t("e3d.mep.elev"), fmt_len(shown as f32, ed));
                if let Some(h) = &hit {
                    let k = match h {
                        MepHit::Port(_) => "e3d.mep.port",
                        MepHit::RunEnd { .. } => "e3d.mep.end",
                        MepHit::RunMid { .. } => "e3d.mep.on_run",
                    };
                    paint::snap(painter, at, SnapKind::Vertex, &self.t(k), ov);
                    txt = format!("{} · {txt}", self.t(k));
                }
                paint::label(painter, at + Vec2::new(18.0, -30.0), &txt, fg, bg, hit.as_ref().map(|_| ov.snap));
            }
        }
        let room = super::bar_room(ui.ctx(), rect);
        self.mep.bar(ui, room, ed, dark)
    }
}

/// Ribbon commands `e3d.duct`, `e3d.pipe`, `e3d.tray`.
pub fn register(a: &mut crate::shell::EditorApp) {
    fn arm(a: &mut crate::shell::EditorApp, k: Kind) {
        // covered by an assistant tab, the running tool is brought up with its points
        if a.sees_3d() && a.view.e3.tool == Tool::Mep(k) && !crate::view_cmds::shows_3d(a) {
            crate::ai::ui::modes::leave();
            return;
        }
        // the button of the running tool ends the run, as in the plan, and the tool stays on
        if a.sees_3d() && a.view.e3.tool == Tool::Mep(k) {
            if !a.view.e3.mep.pts.is_empty() {
                a.view.e3.write_run(&mut a.ed, None);
                a.view.e3.typing = None;
            }
            return;
        }
        a.view.e3.mep.lang = Some(a.sh.cat.lang);
        super::open(a, Tool::Mep(k));
        a.view.e3.mep.start(&a.ed, &a.quick.ux);
    }
    a.register_command("e3d.duct", |a| arm(a, Kind::Duct));
    a.register_command("e3d.pipe", |a| arm(a, Kind::Pipe));
    a.register_command("e3d.tray", |a| arm(a, Kind::Tray));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;

    fn tool(ed: &Editor, k: Kind) -> State {
        let mut s = State::default();
        s.set_tool(Tool::Mep(k));
        let _ = s.elev(ed);
        s
    }

    #[test]
    fn a_free_chain_with_a_riser_is_one_run_and_one_undo_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut s = tool(&ed, Kind::Duct);
        let z = ed.elevation + s.z.unwrap();
        assert!((s.z.unwrap() - 2.9).abs() < 1e-9, "the plan tool's default elevation");
        assert!(s.click(&ed, (0.0, 0.0, 0.0), None).is_none());
        assert!(s.click(&ed, (4.0, 0.0, 99.0), None).is_none());
        // the riser fits its two elbows: 0.25 (easy way) + 0.4 (hard way, turning in the width)
        s.rise(&ed, 1.0);
        assert!(s.click(&ed, (4.0, 3.0, 0.0), None).is_none());
        assert_eq!(
            s.pts,
            vec![(0.0, 0.0, z), (4.0, 0.0, z), (4.0, 0.0, z + 1.0), (4.0, 3.0, z + 1.0)]
        );
        let before = ed.model.mep_runs(None).unwrap().len();
        let id = s.commit(&mut ed, None).unwrap();
        assert!(s.pts.is_empty());
        let run = ed.model.mep_run(id).unwrap();
        assert_eq!(run.points.len(), 4);
        assert_eq!(run.section.domain, MepDomain::Duct);
        assert!(ed.model.mep_network(Some(run.system)).is_ok());
        assert_eq!(ed.model.mep_runs(None).unwrap().len(), before + 1);
        ed.undo();
        assert_eq!(ed.model.mep_runs(None).unwrap().len(), before, "one undo step");
    }

    #[test]
    fn a_branch_from_a_run_takes_its_system_and_section_and_ends_on_a_network() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::mep3d::demo(&mut ed).unwrap();
        let ducts: Vec<i64> = ed
            .model
            .mep_runs(None)
            .unwrap()
            .into_iter()
            .filter(|&i| ed.model.mep_run(i).unwrap().section.domain == MepDomain::Duct)
            .collect();
        let main = ed.model.mep_run(ducts[0]).unwrap();
        let (a, b) = (main.points[0], main.points[1]);
        let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0);
        let mut s = tool(&ed, Kind::Duct);
        let hit = s.hit(&ed, mid, 0.1, 0.3);
        assert!(matches!(hit, Some(MepHit::RunMid { run, .. }) if run == ducts[0]), "{hit:?}");
        s.click(&ed, mid, hit);
        assert!((s.z.unwrap() + ed.elevation - mid.2).abs() < 1e-9, "the run's elevation");
        // across the main axis, away from it
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let n = dx.hypot(dy);
        let side = (mid.0 - dy / n * 3.0, mid.1 + dx / n * 3.0, 0.0);
        s.click(&ed, side, None);
        s.rise(&ed, -0.8);
        let before = ed.model.mep_runs(None).unwrap().len();
        let id = s.commit(&mut ed, None).unwrap();
        let run = ed.model.mep_run(id).unwrap();
        assert_eq!(run.system, main.system, "the start run's system");
        assert_eq!(run.section, main.section, "the start run's section");
        assert!((run.points.last().unwrap().2 - (mid.2 - 0.8)).abs() < 1e-6, "riser down");
        assert_eq!(ed.model.mep_runs(None).unwrap().len(), before + 1);
        assert!(ed.model.mep_network(Some(main.system)).is_ok());
        ed.undo();
        assert_eq!(ed.model.mep_runs(None).unwrap().len(), before);
    }

    #[test]
    fn an_end_on_a_lower_network_gets_a_vertical_joint() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut s = tool(&ed, Kind::Pipe);
        s.click(&ed, (0.0, 0.0, 0.0), None);
        s.click(&ed, (5.0, 0.0, 0.0), None);
        let first = s.commit(&mut ed, None).unwrap();
        let z = ed.model.mep_run(first).unwrap().points[0].2;
        // a second pipe one metre higher ends on the first one's end
        s.rise(&ed, 1.0);
        s.click(&ed, (5.0, 4.0, 0.0), None);
        let end = s.hit(&ed, (5.0, 0.0, z), 0.1, 0.3);
        assert!(matches!(end, Some(MepHit::RunEnd { .. })), "{end:?}");
        let w = s.click(&ed, (5.0, 0.0, 0.0), end.clone());
        assert_eq!(w, Some(end.clone()), "a point on a network ends the run");
        let id = s.commit(&mut ed, end).unwrap();
        let p = ed.model.mep_run(id).unwrap().points;
        let near = |a: (f64, f64, f64), b: (f64, f64, f64)| {
            (a.0 - b.0).abs() + (a.1 - b.1).abs() + (a.2 - b.2).abs() < 1e-6
        };
        assert!(near(p[0], (5.0, 4.0, z + 1.0)), "{p:?}");
        assert!(near(p[p.len() - 1], (5.0, 0.0, z)), "joined at the network's elevation: {p:?}");
        assert!(near(p[p.len() - 2], (5.0, 0.0, z + 1.0)), "vertical joint: {p:?}");
    }

    #[test]
    fn a_run_drawn_in_3d_through_a_wall_is_reported() {
        let mut ed = Editor::new_in_memory().unwrap();
        let wall = ddc_model::WallSpec {
            a: (2.0, -2.0),
            b: (2.0, 2.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.5,
            wall_type: ed.types[0].id,
            offset0: None,
        };
        ed.model.add_wall(&wall).unwrap();
        ed.reload().unwrap();
        let mut s = tool(&ed, Kind::Duct);
        s.click(&ed, (0.0, 0.0, 0.0), None);
        s.click(&ed, (4.0, 0.0, 0.0), None);
        s.commit(&mut ed, None).unwrap();
        assert_eq!(s.crossing, vec![("clash.title", Some(1))]);
    }

    #[test]
    fn a_run_started_in_3d_on_a_linked_connector_goes_into_its_system() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.model.add_mep_system("Return 1", ddc_model::SystemKind::ReturnAir).unwrap();
        let second = ed.model.add_mep_system("Return 2", ddc_model::SystemKind::ReturnAir).unwrap();
        let lib = ddc_model::library().unwrap();
        let ty = lib.iter().find(|f| f.name == "Air Handling Unit").expect("a library family").types[0].name.clone();
        let device = ddc_model::DeviceSpec {
            family: "Air Handling Unit".into(),
            ty,
            place: ddc_model::CompSpec::at(ed.level, 0, 0.0, 0.0),
            system: Some(second),
            flow: None,
        };
        let comp = ed.model.mep_place_on(&device, false).unwrap().comp;
        ed.reload().unwrap();
        let ports = ed.model.mep_snap_set().unwrap().ports;
        let p = ports.into_iter().find(|p| p.comp == comp && p.name == "Return").expect("the connector");
        let mut s = tool(&ed, Kind::Duct);
        let hit = s.hit(&ed, p.at, 0.05, 0.05);
        assert!(matches!(hit, Some(MepHit::Port(_))), "{hit:?}");
        s.click(&ed, p.at, hit);
        let side = if p.dir.0.hypot(p.dir.1) > 0.5 { (p.dir.0, p.dir.1) } else { (1.0, 0.0) };
        s.click(&ed, (p.at.0 + side.0 * 4.0, p.at.1 + side.1 * 4.0, p.at.2), None);
        let id = s.commit(&mut ed, None).unwrap();
        assert_eq!(ed.model.mep_run(id).unwrap().system, second);
    }

    #[test]
    fn a_riser_changed_again_is_one_riser() {
        let ed = Editor::new_in_memory().unwrap();
        let mut s = tool(&ed, Kind::Duct);
        s.click(&ed, (0.0, 0.0, 0.0), None);
        s.click(&ed, (4.0, 0.0, 0.0), None);
        let z = s.pts[1].2;
        s.rise(&ed, 1.0);
        s.rise(&ed, 0.5);
        assert_eq!(s.pts.len(), 3, "{:?}", s.pts);
        assert!((s.pts[2].2 - z - 1.5).abs() < 1e-9);
        s.rise(&ed, -1.5);
        assert_eq!(s.pts.len(), 2, "back at the first height: no riser {:?}", s.pts);
    }

    #[test]
    fn the_size_of_the_start_run_is_shown_for_its_branch_only() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut s = tool(&ed, Kind::Duct);
        s.act.as_mut().unwrap().opts.width = 0.8;
        s.click(&ed, (0.0, 0.0, 0.0), None);
        s.click(&ed, (12.0, 0.0, 0.0), None);
        let main = s.commit(&mut ed, None).unwrap();
        s.act.as_mut().unwrap().opts.width = 0.3;
        for (chosen, x, y) in [(None, 3.0, 4.0), (Some(0.5), 8.0, -4.0)] {
            let at = ed.model.mep_run(main).unwrap().points[0];
            let mid = (at.0 + x, at.1, at.2);
            let hit = s.hit(&ed, mid, 0.1, 0.3);
            assert!(hit.is_some());
            s.click(&ed, mid, hit);
            let shown = s.act.as_ref().unwrap().opts.width;
            assert!((shown - 0.8).abs() < 1e-9, "the bar shows {shown}");
            assert!(s.options().is_none(), "a taken size is not remembered");
            if let Some(w) = chosen {
                s.act.as_mut().unwrap().opts.width = w;
            }
            s.click(&ed, (mid.0, y, 0.0), None);
            let id = s.commit(&mut ed, None).unwrap();
            let w = ed.model.mep_run(id).unwrap().section.shape.wh().0;
            assert!((w - chosen.unwrap_or(0.8)).abs() < 1e-9, "written {w}");
            let own = s.act.as_ref().unwrap().opts.width;
            assert!((own - chosen.unwrap_or(0.3)).abs() < 1e-9, "the next run starts with {own}");
        }
    }

    #[test]
    fn a_start_on_a_network_lends_its_elevation_for_one_run() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut s = tool(&ed, Kind::Pipe);
        s.click(&ed, (0.0, 0.0, 0.0), None);
        s.click(&ed, (5.0, 0.0, 0.0), None);
        let first = s.commit(&mut ed, None).unwrap();
        let end = ed.model.mep_run(first).unwrap().points[1];
        assert!((end.2 - ed.elevation - 2.6).abs() < 1e-9);
        // the user's own height is 3.6 m; the branch starts at 2.6 m
        s.rise(&ed, 1.0);
        for (dz, next) in [(0.0, 3.6), (-0.5, 2.1)] {
            let hit = s.hit(&ed, end, 0.1, 0.3);
            assert!(hit.is_some());
            s.click(&ed, end, hit);
            assert!((s.z.unwrap() - 2.6).abs() < 1e-9);
            assert!(s.options().is_none(), "a taken elevation is not remembered");
            if dz != 0.0 {
                s.rise(&ed, dz);
            }
            s.clear();
            assert!((s.z.unwrap() - next).abs() < 1e-9, "the next run is at {:?}", s.z);
            assert!(s.options().is_some());
            if dz == 0.0 {
                assert!((s.act.as_ref().unwrap().opts.z - 3.6).abs() < 1e-9, "remembered");
            }
        }
    }

    #[test]
    fn a_short_chain_is_refused_with_a_translated_reason() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut s = tool(&ed, Kind::Tray);
        s.click(&ed, (0.0, 0.0, 0.0), None);
        let e = s.commit(&mut ed, None).unwrap_err();
        let txt = super::super::err_text(false, &e);
        assert!(!txt.starts_with("e3d."), "{txt}");
    }
}
