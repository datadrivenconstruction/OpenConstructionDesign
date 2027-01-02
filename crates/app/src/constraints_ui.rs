// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plan constraints: a panel over the selected walls (lock, EQ, align, ∥, ⊥; for a single
//! wall: align/lock to the nearest parallel axis and top to the level above),
//! badges on walls (clicking a badge removes the constraint), conflict report in the status line.
//! Each action is one model operation, undone with Ctrl+Z.

use crate::fault::Said as _;
use ddc_geom::{v2, V2};
use ddc_model::{ConstraintKind, ConstraintRef, ConstraintSpec, Error, Model};

use crate::editor::{Editor, OpFn, Sel};
use crate::units::Units;

/// Readable edit error text; a constraint conflict comes with a hint on what to do.
/// Why an edit broke a constraint, in the user's words.
pub fn conflict_why(e: &Error) -> String {
    match e {
        Error::Conflict(m) => match m.strip_prefix("edit breaks constraints") {
            Some(rules) => crate::tr("modify_ops.con.breaks", &[]) + &rules_in_words(rules),
            None => m.clone(),
        },
        e => e.in_words(),
    }
}

/// The broken rules as the panel names them: titles for codes, distances in the project's units.
fn rules_in_words(rules: &str) -> String {
    if let Some(text) = no_solution(rules) {
        return format!(": {text}");
    }
    let named: Vec<String> =
        rules.split(' ').map(|w| ConstraintKind::parse(w).map_or_else(|| w.to_string(), title)).collect();
    let mut text = named.join(" ");
    for (word, key) in [("wall", "history.kind.wall"), ("grid", "history.kind.grid"), ("level", "history.kind.level")] {
        text = text.replace(&format!(" {word} #"), &format!(" {} #", crate::tr(key, &[])));
    }
    let mut parts = text.split("(off by ");
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        // `1.0000 m) ...` or `1.0000 m, rule 7) ...`
        // num-lint: the number the program wrote into this message
        let off = p.split_once(')').and_then(|(d, rest)| Some((d.split_once(" m")?.0.parse::<f64>().ok()?, rest)));
        match off {
            Some((d, rest)) => {
                let d = crate::unit_text::len(d, crate::ui_is_ru(), crate::units::active_units());
                out += &format!("(Δ {d}){rest}");
            }
            None => out += &format!("(off by {p}"),
        }
    }
    out
}

/// The two refusals that are sentences of the solver, not a list of broken rules.
fn no_solution(rules: &str) -> Option<String> {
    let named = |line: &str| {
        let (kind, id) = line.trim().split_once(" #")?;
        let key = if kind == "wall" { "history.kind.wall" } else { "history.kind.grid" };
        Some(format!("{} #{id}", crate::tr(key, &[])))
    };
    let text = rules.trim_start_matches(':').trim();
    if let Some(line) = text.strip_prefix("solving would collapse ") {
        return Some(crate::tr("modify_ops.con.would_collapse", &[("line", &named(line)?)]));
    }
    let (rule, grid) = text.split_once(" needs a straight grid")?.0.split_once(" on ")?;
    let rule = title(ConstraintKind::parse(rule)?);
    Some(crate::tr("modify_ops.con.needs_straight", &[("rule", &rule), ("line", &named(grid)?)]))
}

/// Show a failed edit: a constraint conflict as a refusal, any other error as its text.
pub fn show(ed: &mut crate::editor::Editor, e: &Error) {
    match crate::refusals::constraint_conflict(e) {
        Some(r) => ed.refuse(r),
        None => {
            let text = pinned(ed, e).or_else(|| left_out(&ed.model, e));
            ed.status = Some(text.unwrap_or_else(|| report(e)));
        }
    }
}

/// Names the pinned element an edit would move or delete; None where the error does not tell it.
pub(crate) fn pinned(ed: &Editor, e: &Error) -> Option<String> {
    let text = e.to_string();
    let (kind, id) = text.split_once("element is pinned: ")?.1.split_once(' ')?;
    let id: i64 = id.trim().parse().ok()?;
    let name = match crate::clip_tools::sel_of(kind, id)? {
        Sel::Opening(id) => ed.opening_name(id),
        s => format!("{} #{id}", crate::elem::panel_rule::kinds(ed, &[s])),
    };
    Some(format!("{} ({name})", crate::tr("clip.pinned", &[])))
}

/// Names the door or window an edit would leave outside its wall; None for any other error.
pub(crate) fn left_out(m: &Model, e: &Error) -> Option<String> {
    let text = e.to_string();
    let head = text.split_once(": outside wall bounds").map(|x| x.0).or_else(|| text.strip_suffix(" would fall outside its wall"))?;
    let id: i64 = head.rsplit_once("opening ")?.1.parse().ok()?;
    let kind: String = m.sql().query_row("SELECT kind FROM opening WHERE id=?1", [id], |r| r.get(0)).ok()?;
    let name = match kind.as_str() {
        "door" => "dlg.dw.kind.door",
        "window" => "dlg.dw.kind.window",
        _ => "history.kind.opening",
    };
    Some(crate::tr("ai.check.opening_outside", &[("0", crate::tr(name, &[]).as_str())]))
}

pub fn report(e: &Error) -> String {
    match e {
        Error::Conflict(_) => crate::tr("modify_ops.con.refused", &[("why", &conflict_why(e))]),
        Error::Modify(ddc_model::ModifyError::Line(..)) => crate::elem::mep::explain(e),
        e if e.to_string().contains("element is pinned") => crate::tr("clip.pinned", &[]),
        // already in the user's language; the generic «degenerate» text would hide the reason
        Error::Degenerate(m) if crate::grips::is_ring_refusal(m) => m.clone(),
        // the model names the opening by its row number, which nobody sees anywhere
        e if e.to_string().ends_with("would overlap another opening") => crate::tr("opening_grips.overlap", &[]),
        e => crate::said(e),
    }
}

fn axis(m: &Model, w: i64) -> Option<(V2, V2)> {
    let read = || -> Result<_, Error> {
        Ok(m.sql().query_row("SELECT ax, ay, bx, by FROM wall WHERE id=?1", [w], |r| {
            Ok((v2(r.get(0)?, r.get(1)?), v2(r.get(2)?, r.get(3)?)))
        })?)
    };
    m.read_cached("wall_axis", w, 0, read).ok()
}

fn dir(m: &Model, w: i64) -> Option<V2> {
    axis(m, w).map(|(a, b)| {
        let d = b - a;
        d * (1.0 / d.len().max(1e-12))
    })
}

/// Constraints applicable to a set of walls (order matches the panel buttons).
pub fn suggest(m: &Model, walls: &[i64]) -> Vec<ConstraintKind> {
    let ds: Vec<V2> = walls.iter().filter_map(|&w| dir(m, w)).collect();
    if ds.len() != walls.len() || walls.is_empty() {
        return vec![];
    }
    let par = ds.windows(2).all(|w| w[0].cross(w[1]).abs() < 0.02);
    match walls.len() {
        1 => {
            let mut v = vec![ConstraintKind::LockLength];
            if near_grid(m, walls[0]).is_some() {
                v.extend([ConstraintKind::AlignGrid, ConstraintKind::LockDistGrid]);
            }
            if level_above(m, walls[0]).is_some() {
                v.push(ConstraintKind::TopToLevel);
            }
            v
        }
        2 if par => vec![
            ConstraintKind::LockDist,
            ConstraintKind::Align,
            ConstraintKind::Parallel,
        ],
        2 => vec![ConstraintKind::Perp, ConstraintKind::Parallel],
        _ if par => vec![ConstraintKind::Equal],
        _ => vec![],
    }
}

/// Nearest parallel straight grid axis within 3 m of the wall midpoint.
pub fn near_grid(m: &Model, w: i64) -> Option<i64> {
    let (a, b) = axis(m, w)?;
    let u = dir(m, w)?;
    let c = (a + b) * 0.5;
    m.grids()
        .ok()?
        .into_iter()
        .filter(|g| g.spec.bulge == 0.0)
        .filter_map(|g| {
            let (p, q) = (v2(g.spec.a.0, g.spec.a.1), v2(g.spec.b.0, g.spec.b.1));
            let d = q - p;
            let gu = d * (1.0 / d.len().max(1e-12));
            if gu.cross(u).abs() >= 0.02 {
                return None;
            }
            let dist = gu.cross(c - p).abs();
            (dist <= 3.0).then_some((g.id, dist))
        })
        .min_by(|x, y| x.1.total_cmp(&y.1))
        .map(|x| x.0)
}

/// Nearest level above the wall base (target of "top to level").
pub fn level_above(m: &Model, w: i64) -> Option<i64> {
    let read = || -> Result<_, Error> {
        Ok(m.sql().query_row(
            "SELECT level, base_offset, height FROM wall WHERE id=?1",
            [w],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    };
    let (base, off, h): (i64, f64, f64) = m.read_cached("wall_base", w, 0, read).ok()?;
    let ls = m.level_list().ok()?;
    let z0 = ls.iter().find(|l| l.0 == base)?.2 + off;
    let top = z0 + h;
    ls.into_iter()
        .filter(|l| l.2 > z0 + 0.01)
        .min_by(|x, y| (x.2 - top).abs().total_cmp(&(y.2 - top).abs()))
        .map(|l| l.0)
}

/// Icon of the kit set for the bar button and the plan marker of a constraint kind.
pub fn icon(k: ConstraintKind) -> &'static str {
    match k {
        ConstraintKind::LockLength | ConstraintKind::LockDist | ConstraintKind::LockDistGrid => {
            "lock"
        }
        ConstraintKind::Equal => "distribute",
        ConstraintKind::Align => "align",
        ConstraintKind::AlignGrid => "grid",
        ConstraintKind::Parallel => "parallel",
        ConstraintKind::Perp => "ortho",
        ConstraintKind::LevelGap => "level",
        ConstraintKind::TopToLevel => "level-up",
    }
}

/// Hover text of the bar button: what this constraint keeps on every edit.
pub fn tip_lang(ru: bool, k: ConstraintKind) -> String {
    let key = match k {
        ConstraintKind::LockLength => "constraints.con.tip.lock_length",
        ConstraintKind::LockDist => "constraints.con.tip.lock_dist",
        ConstraintKind::Equal => "constraints.con.tip.equal",
        ConstraintKind::Align => "constraints.con.tip.align",
        ConstraintKind::Parallel => "constraints.con.tip.parallel",
        ConstraintKind::Perp => "constraints.con.tip.perp",
        ConstraintKind::AlignGrid => "constraints.con.tip.align_grid",
        ConstraintKind::LockDistGrid => "constraints.con.tip.lock_dist_grid",
        ConstraintKind::LevelGap => "constraints.con.tip.level_gap",
        ConstraintKind::TopToLevel => "constraints.con.tip.top_to_level",
    };
    crate::tr_lang(ru, key, &[])
}

pub fn title(k: ConstraintKind) -> String {
    title_lang(crate::ui_is_ru(), k)
}

pub fn title_lang(ru: bool, k: ConstraintKind) -> String {
    let key = match k {
        ConstraintKind::LockLength => "modify_ops.con.lock_length",
        ConstraintKind::LockDist => "modify_ops.con.lock_dist",
        ConstraintKind::Equal => "modify_ops.con.equal",
        ConstraintKind::Align => "modify_ops.con.align",
        ConstraintKind::Parallel => "modify_ops.con.parallel",
        ConstraintKind::Perp => "modify_ops.con.perp",
        ConstraintKind::AlignGrid => "modify_ops.con.align_grid",
        ConstraintKind::LockDistGrid => "modify_ops.con.lock_dist_grid",
        ConstraintKind::LevelGap => "modify_ops.con.level_gap",
        ConstraintKind::TopToLevel => "modify_ops.con.top_to_level",
    };
    crate::tr_lang(ru, key, &[])
}

pub(crate) fn selected_walls(ed: &Editor) -> Vec<i64> {
    ed.selection
        .iter()
        .filter_map(|s| match s {
            Sel::Wall(w) => Some(*w),
            _ => None,
        })
        .collect()
}

/// Adds a constraint to the selected walls (one operation; replay uses the same specification).
pub fn add(ed: &mut Editor, kind: ConstraintKind) {
    let mut walls = selected_walls(ed);
    let target = match (kind, walls.first()) {
        (ConstraintKind::AlignGrid | ConstraintKind::LockDistGrid, Some(&w)) => {
            near_grid(&ed.model, w)
        }
        (ConstraintKind::TopToLevel, Some(&w)) => level_above(&ed.model, w),
        _ => None,
    };
    walls.extend(target);
    let spec = ConstraintSpec {
        kind,
        walls,
        value: None,
    };
    let f = OpFn(std::sync::Arc::new(move |m: &mut Model| {
        m.add_constraint(&spec).map(|_| ())
    }));
    ed.status = Some(match ed.run_op(f) {
        Ok(()) => crate::tr("modify_ops.con.added", &[("title", &title(kind))]),
        Err(e) => report(&e),
    });
}

pub fn remove(ed: &mut Editor, id: i64) {
    let f = OpFn(std::sync::Arc::new(move |m: &mut Model| {
        m.delete_constraint(id)
    }));
    ed.status = Some(match ed.run_op(f) {
        Ok(()) => crate::tr("modify_ops.con.removed", &[]),
        Err(e) => report(&e),
    });
}

/// Plan badge of one constraint: icon of its kind plus the locked value when it has one.
#[derive(Debug, Clone)]
pub struct Marker {
    pub id: i64,
    /// The wall the badge sits on.
    pub wall: i64,
    /// Every wall the rule binds: its badge comes up for each of them.
    pub walls: Vec<i64>,
    /// The ends of the wall it sits on.
    pub axis: (V2, V2),
    pub at: V2,
    pub kind: ConstraintKind,
    /// Locked length in the project units; the stored value (metres) is never changed.
    pub value: Option<String>,
}

/// Locked value as shown on the badge: project units, project precision, explicit language.
pub fn value_text(k: ConstraintKind, v: Option<f64>, ru: bool, u: Units) -> Option<String> {
    match (k, v) {
        (
            ConstraintKind::LockLength | ConstraintKind::LockDist | ConstraintKind::LockDistGrid,
            Some(v),
        ) => Some(crate::unit_text::len(v.abs(), ru, u)),
        _ => None,
    }
}

/// The badges of the last drawn plan with what they were read for ([`Editor::cache_key`], language, units).
pub type Kept = std::sync::Mutex<Option<(((u64, u64), bool, Units), std::sync::Arc<Vec<Marker>>)>>;

/// [`markers`], read from the project again only after it, the language or the units changed.
pub(crate) fn kept_markers(ed: &Editor) -> std::sync::Arc<Vec<Marker>> {
    let key = (ed.cache_key(), crate::ui_is_ru(), crate::units::active_units());
    let mut kept = ed.markers_memo.lock().unwrap_or_else(|e| e.into_inner());
    match kept.as_ref() {
        Some((k, v)) if *k == key => v.clone(),
        _ => {
            let v = std::sync::Arc::new(markers_in(&ed.model, key.1, key.2));
            *kept = Some((key, v.clone()));
            v
        }
    }
}

/// Constraint badges in project units and the UI language.
pub fn markers(m: &Model) -> Vec<Marker> {
    markers_in(m, crate::ui_is_ru(), crate::units::active_units())
}

/// Constraint badges: id, plan point, kind, value. Several on one wall are offset along the axis.
pub fn markers_in(m: &Model, ru: bool, u: Units) -> Vec<Marker> {
    let mut out: Vec<Marker> = vec![];
    let mut used: Vec<(i64, usize)> = vec![];
    for (id, s) in m.constraints().unwrap_or_default() {
        // the badge sits on the rule's last wall (for axis/level rules, on the wall itself)
        let walls: Vec<i64> = s
            .refs()
            .into_iter()
            .filter_map(|r| match r {
                ConstraintRef::Wall(w) => Some(w),
                _ => None,
            })
            .collect();
        let Some(&w) = walls.last() else { continue };
        let Some((a, b)) = axis(m, w) else { continue };
        let k = used.iter().filter(|u| u.0 == w).count();
        used.push((w, k));
        let d = b - a;
        let t = d * (1.0 / d.len().max(1e-12));
        let n = v2(-t.y, t.x);
        let p = (a + b) * 0.5 + t * (0.45 * k as f64) - n * MARK_OFF;
        out.push(Marker {
            id,
            wall: w,
            walls,
            axis: (a, b),
            at: p,
            kind: s.kind,
            value: value_text(s.kind, s.value, ru, u),
        });
    }
    out
}

/// Badge size for an icon and a value text of width `text_w` (0 when there is no value).
pub fn marker_size(text_w: f32, line_h: f32) -> egui::Vec2 {
    use ddc_ui::theme::{icon_size, space};
    let gap = if text_w > 0.0 { space::XS + text_w } else { 0.0 };
    egui::vec2(
        2.0 * space::XS + icon_size::SM + gap,
        (2.0 * space::XXS + line_h).max(icon_size::SM + 2.0 * space::XXS),
    )
}

/// Distance of a badge from its wall's axis.
const MARK_OFF: f64 = 0.35;

/// Badges as the last plan frame drew them: constraint, place in the model, rectangle on screen, half its
/// size in the model.
pub(crate) type Places = std::sync::Mutex<Vec<(i64, V2, egui::Rect, V2)>>;

/// Where a badge is: as drawn, or its own place before any frame drew it.
fn place_of(ed: &Editor, m: &Marker) -> V2 {
    let drawn = ed.mark_places.lock().unwrap_or_else(|e| e.into_inner());
    drawn.iter().find(|d| d.0 == m.id).map_or(m.at, |d| d.1)
}

/// Whether `p` lies on the badge as drawn; before any frame drew it, close to its own place.
fn on_badge(ed: &Editor, m: &Marker, p: V2) -> bool {
    let drawn = ed.mark_places.lock().unwrap_or_else(|e| e.into_inner());
    match drawn.iter().find(|d| d.0 == m.id) {
        Some(d) => (p.x - d.1.x).abs() <= d.3.x && (p.y - d.1.y).abs() <= d.3.y,
        None => (p - m.at).len() <= ed.tool.radius.min(MARK_OFF / 2.0),
    }
}

/// Screen distance between the places a badge tries along its wall.
const SLIDE_PX: f32 = 6.0;

/// The badge's own place, or else the nearest one along the wall where its rectangle stands clear of
/// `taken`, on this side of the wall first. It keeps more than `clear` from the axis at every zoom, so a
/// point that picks the wall is never on its badge.
fn free_place(m: &Marker, size: egui::Vec2, clear: f64, taken: &[egui::Rect], to_s: &dyn Fn(V2) -> egui::Pos2) -> V2 {
    let (a, b) = m.axis;
    let len = (b - a).len().max(1e-12);
    let t = (b - a) * (1.0 / len);
    let n = v2(-t.y, t.x);
    let ppm = f64::from(to_s(a).distance(to_s(a + t)));
    if ppm <= 0.0 {
        return m.at;
    }
    let step = f64::from(SLIDE_PX) / ppm;
    let s0 = (m.at - a).x * t.x + (m.at - a).y * t.y;
    let steps = ((len / step).ceil() as usize).min(400);
    let half = (n.x.abs() * f64::from(size.x) + n.y.abs() * f64::from(size.y)) / (2.0 * ppm);
    let out = (clear + half + 1.0 / ppm).max(MARK_OFF) - MARK_OFF;
    for side in [-out, 2.0 * MARK_OFF + out] {
        for k in 0..=steps {
            for s in [s0 - step * k as f64, s0 + step * k as f64] {
                let p = m.at + t * (s - s0) + n * side;
                if (0.0..=len).contains(&s)
                    && !crate::keep_clear::touches(egui::Rect::from_center_size(to_s(p), size), taken)
                {
                    return p;
                }
            }
        }
    }
    m.at - n * out
}

/// Keeps `ed.mark_hover`, the wall whose badges the pointer brings up: the one under it (`hot`). It stays
/// while the pointer goes over to a badge, where nothing or another wall may be under it.
pub(crate) fn hover(ed: &mut Editor, hot: Option<i64>, at: Option<V2>) {
    let Some(p) = at else {
        ed.mark_hover = None;
        return;
    };
    if let Some(w) = ed.mark_hover.filter(|&w| hot != Some(w)) {
        let r = ed.tool.radius;
        let near = |m: &Marker| {
            let (a, b) = m.axis;
            let d = b - a;
            let s = ((p - a).x * d.x + (p - a).y * d.y) / d.len().max(1e-12).powi(2);
            (place_of(ed, m) - p).len() <= r || (m.wall == w && hot.is_none() && (a + d * s.clamp(0.0, 1.0) - p).len() <= MARK_OFF + r)
        };
        if kept_markers(ed).iter().any(|m| m.walls.contains(&w) && near(m)) {
            return;
        }
    }
    ed.mark_hover = hot;
}

/// The badges this plan shows: of the selected walls and the one under the pointer, or with the view's
/// switch on of every wall; only walls it shows (`ed.walls` holds them during a frame), inside its crop region.
fn shown<'a>(ed: &Editor, all: &'a [Marker]) -> Vec<&'a Marker> {
    if all.is_empty() {
        return vec![];
    }
    let v = ddc_model::ViewKey::Plan(ed.level);
    let walls: std::collections::HashSet<i64> = ed.walls.iter().map(|w| w.id).collect();
    let dep = crate::dependent_ui::active_id(ed).unwrap_or(0);
    let crop = ed.model.read_cached("badge_crop", ed.level, dep, || Ok(crate::dependent_ui::crop(ed, v))).ok().flatten();
    let inside = |p: V2| {
        crop.is_none_or(|c| {
            (c[0].min(c[2])..=c[0].max(c[2])).contains(&p.x) && (c[1].min(c[3])..=c[1].max(c[3])).contains(&p.y)
        })
    };
    let every = ed.model.view_gfx(v).is_ok_and(|g| g.effective.show_marks);
    let mut near = if every { vec![] } else { selected_walls(ed) };
    near.extend(ed.mark_hover);
    all.iter()
        .filter(|m| walls.contains(&m.wall) && inside(m.at) && (every || m.walls.iter().any(|w| near.contains(w))))
        .collect()
}

fn half_wall(ed: &Editor, wall: i64) -> f64 {
    let ty = ed.walls.iter().find(|w| w.id == wall).map(|w| w.wall_type);
    ed.types.iter().find(|t| Some(t.id) == ty).map_or(0.1, |t| t.thickness() / 2.0)
}

pub fn paint(
    painter: &egui::Painter,
    ed: &Editor,
    to_s: &dyn Fn(V2) -> egui::Pos2,
    t: &crate::ui_kit::Tokens,
) {
    use ddc_ui::theme::{icon_size, radius, space, stroke};
    use egui::{pos2, vec2, Color32, FontId, Rect, Stroke, StrokeKind};
    let font = FontId::proportional(ddc_ui::theme::type_size::CAPTION);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let ctx = painter.ctx();
    // what a badge of the selection may not stand on: dimension values and their locks, bars, room labels
    let selected = selected_walls(ed);
    let mut taken: Vec<Rect> = vec![];
    if !selected.is_empty() {
        let marks = crate::keep_clear::marks(ctx).into_iter();
        taken.extend(marks.filter(|m| m.0 != crate::keep_clear::Mark::Cursor).map(|m| m.1));
        taken.extend(crate::plan_view::room_label_rects(ctx));
    }
    let mut places = vec![];
    for mk in shown(ed, &kept_markers(ed)) {
        let gal = mk
            .value
            .clone()
            .map(|v| painter.layout_no_wrap(v, font.clone(), t.accent));
        let text_w = gal.as_ref().map_or(0.0, |g| g.size().x);
        let line_h = gal.as_ref().map_or(0.0, |g| g.size().y);
        let size = marker_size(text_w, line_h);
        let own = mk.walls.iter().any(|w| selected.contains(w));
        let at = if own { free_place(mk, size, half_wall(ed, mk.wall) + ed.tool.radius, &taken, to_s) } else { mk.at };
        let r = Rect::from_center_size(to_s(at), size);
        let ppm = f64::from(to_s(at).distance(to_s(at + v2(1.0, 0.0)))).max(1e-9);
        places.push((mk.id, at, r, v2(f64::from(size.x), f64::from(size.y)) * (0.5 / ppm)));
        if own {
            taken.push(r);
            crate::keep_clear::note(ctx, crate::keep_clear::Mark::Dim, r);
        }
        painter.rect_filled(r, radius::SM, t.paper);
        painter.rect_stroke(
            r,
            radius::SM,
            Stroke::new(stroke::HAIRLINE, t.accent),
            StrokeKind::Inside,
        );
        let ic = Rect::from_min_size(
            pos2(r.left() + space::XS, r.center().y - icon_size::SM / 2.0),
            vec2(icon_size::SM, icon_size::SM),
        );
        let tex = ddc_ui::widgets::with_icons(painter.ctx(), |icons| {
            icons.get(painter.ctx(), icon(mk.kind), icon_size::SM as u32)
        });
        painter.image(tex.id(), ic, uv, t.accent);
        if let Some(g) = gal {
            let at = pos2(ic.right() + space::XS, r.center().y - g.size().y / 2.0);
            painter.galley(at, g, Color32::PLACEHOLDER);
        }
    }
    *ed.mark_places.lock().unwrap_or_else(|e| e.into_inner()) = places;
}

/// Clicking a badge of a rule that binds a selected wall removes its constraint; true if consumed. A badge shown by
/// the pointer or the view's switch takes no click, so the first click on a wall only selects it; nor does
/// the second click of a double click, which edits the wall.
pub fn click(ed: &mut Editor, p: V2) -> bool {
    if ed.mark_double {
        return false;
    }
    let all = markers(&ed.model);
    let selected = selected_walls(ed);
    let hit = shown(ed, &all)
        .into_iter()
        .filter(|mk| mk.walls.iter().any(|w| selected.contains(w)) && on_badge(ed, mk, p))
        .map(|mk| (mk.id, (place_of(ed, mk) - p).len()))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    match hit {
        Some((id, _)) => {
            remove(ed, id);
            true
        }
        None => false,
    }
}

const BAR: &str = "constraints_bar";
/// Room for the handles on a wall's ends.
const HANDLE_PX: f32 = 12.0;

/// A piece of a selected wall on screen: its ends and how far it reaches to each side.
type Line = (egui::Pos2, egui::Pos2, f32);

/// The selected walls on screen, arcs as short pieces; only those that reach into `rect`.
fn lines(ed: &Editor, ids: &[i64], rect: egui::Rect, to_s: &dyn Fn(V2) -> egui::Pos2) -> Vec<Line> {
    const ARC_STEPS: usize = 24;
    let ids: std::collections::HashSet<i64> = ids.iter().copied().collect();
    let mut out = vec![];
    for w in ed.walls.iter().filter(|w| ids.contains(&w.id)) {
        let half = ed.types.iter().find(|t| t.id == w.wall_type).map_or(0.1, |t| t.thickness() / 2.0);
        let pad = to_s(w.a).distance(to_s(w.a + v2(half, 0.0))).max(HANDLE_PX);
        let arc = (w.bulge != 0.0)
            .then(|| ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()).ok())
            .flatten();
        let pts: Vec<egui::Pos2> = match arc {
            Some(x) => {
                let step = x.length() / ARC_STEPS as f64;
                (0..=ARC_STEPS).map(|i| to_s(x.point_at(step * i as f64))).collect()
            }
            None => vec![to_s(w.a), to_s(w.b)],
        };
        out.extend(pts.windows(2).map(|p| (p[0], p[1], pad)).filter(|l| crosses(rect, l)));
    }
    out
}

fn crosses(r: egui::Rect, &(a, b, pad): &Line) -> bool {
    let (r, d) = (r.expand(pad), b - a);
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (p, v, lo, hi) in [(a.x, d.x, r.left(), r.right()), (a.y, d.y, r.top(), r.bottom())] {
        if v.abs() < 1e-6 {
            if p < lo || p > hi {
                return false;
            }
            continue;
        }
        let (u, w) = ((lo - p) / v, (hi - p) / v);
        t0 = t0.max(u.min(w));
        t1 = t1.min(u.max(w));
    }
    t0 <= t1
}

/// The bar's usual corner, or the nearest place below it (then right of it) that covers none of
/// `walls`; the usual corner when there is no such place.
fn free_pos(rect: egui::Rect, size: egui::Vec2, walls: &[Line], avoid: Option<egui::Rect>) -> egui::Pos2 {
    const ROW: f32 = ddc_ui::theme::space::LG;
    let home = crate::ui_kit::canvas_bar_pos(rect, 0);
    let last = rect.max - egui::Vec2::splat(ddc_ui::theme::space::MD) - size;
    let rows = ((last.y - home.y) / ROW).max(0.0) as usize;
    let xs = [home.x, (home.x + last.x) / 2.0, last.x];
    let all = xs.iter().filter(|x| **x >= home.x).flat_map(|x| {
        (0..=rows).map(move |i| egui::pos2(*x, home.y + i as f32 * ROW))
    });
    all.filter(|p| {
        let r = egui::Rect::from_min_size(*p, size);
        !walls.iter().any(|l| crosses(r, l)) && !avoid.is_some_and(|a| a.intersects(r))
    })
        .min_by(|a, b| a.distance_sq(home).total_cmp(&b.distance_sq(home)))
        .unwrap_or(home)
}

/// Constraints panel over the plan area for the current wall selection.
pub fn toolbar(ui: &mut egui::Ui, ed: &mut Editor, rect: egui::Rect, to_s: &dyn Fn(V2) -> egui::Pos2) {
    let walls = selected_walls(ed);
    let kinds = suggest(&ed.model, &walls);
    if kinds.is_empty() {
        return;
    }
    let max_w = (rect.width() - 2.0 * ddc_ui::theme::space::MD).max(0.0);
    if max_w < ddc_ui::theme::control::HIT_MIN {
        return;
    }
    let size = ui.ctx().memory(|m| m.area_rect(egui::Id::new(BAR))).map_or(egui::Vec2::ZERO, |r| r.size());
    // the context bar over the selection stays readable: this bar takes another free place
    let avoid = ui.ctx().memory(|m| {
        let l = egui::LayerId::new(egui::Order::Middle, egui::Id::new(crate::click_edit::BAR_AREA));
        m.areas().is_visible(&l).then(|| m.area_rect(l.id)).flatten()
    });
    let avoid = avoid.map(|a| a.expand(ddc_ui::theme::space::XS));
    let pos = free_pos(rect, size, &lines(ed, &walls, rect, to_s), avoid);
    let (chosen, now) = bar_at(ui.ctx(), pos, rect, max_w, &kinds, crate::ui_is_ru());
    if (now.size() - size).length() > 0.5 {
        ui.ctx().request_repaint();
    }
    if let Some(k) = chosen {
        add(ed, k);
    }
}

/// Draws the bar at `pos`, only inside `clip` (wraps inside `max_w`); returns the clicked kind and the bar rect.
pub fn bar_at(
    ctx: &egui::Context,
    pos: egui::Pos2,
    clip: egui::Rect,
    max_w: f32,
    kinds: &[ConstraintKind],
    ru: bool,
) -> (Option<ConstraintKind>, egui::Rect) {
    let th = ddc_ui::theme::of(ctx);
    let mut chosen = None;
    let out = egui::Area::new(egui::Id::new(BAR))
        .fixed_pos(pos)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            ui.set_clip_rect(clip);
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(max_w);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = ddc_ui::theme::space::XS;
                    ddc_ui::widgets::with_icons(ctx, |icons| {
                        for &k in kinds {
                            let (label, tip) = (title_lang(ru, k), tip_lang(ru, k));
                            let b = ddc_ui::widgets::Button::secondary(&label)
                                .small()
                                .tooltip(&tip, "")
                                .show_icon(ui, &th, icons, icon(k));
                            if b.clicked() {
                                chosen = Some(k);
                            }
                        }
                    });
                });
            });
        });
    (chosen, out.response.rect)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_overlapping_opening_is_refused_without_its_row_number() {
        let e = ddc_model::Error::Invalid("opening 4127 would overlap another opening".into());
        let shown = super::report(&e);
        assert_eq!(shown, crate::tr("opening_grips.overlap", &[]));
        assert!(!shown.contains("4127"), "{shown}");
    }
    use super::*;
    use ddc_model::{LayerSpec, WallSpec};

    #[test]
    fn suggest_by_geometry_and_markers() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "c".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let mut w = |a, b| {
            m.add_wall(&WallSpec {
                a,
                b,
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap()
        };
        let a = w((0.0, 0.0), (5.0, 0.0));
        let b = w((0.0, 2.0), (5.0, 2.0));
        let c = w((0.0, 0.0), (0.0, 2.0));
        let d = w((0.0, 4.0), (5.0, 4.0));
        assert_eq!(suggest(&m, &[a]), vec![ConstraintKind::LockLength]);
        assert_eq!(suggest(&m, &[a, b])[0], ConstraintKind::LockDist);
        assert_eq!(suggest(&m, &[a, c])[0], ConstraintKind::Perp);
        assert_eq!(suggest(&m, &[a, b, d]), vec![ConstraintKind::Equal]);
        assert!(suggest(&m, &[a, b, c]).is_empty());
        m.add_constraint(&ConstraintSpec {
            kind: ConstraintKind::LockLength,
            walls: vec![a],
            value: None,
        })
        .unwrap();
        let mk = markers(&m);
        assert_eq!(mk.len(), 1);
        assert_eq!(mk[0].kind, ConstraintKind::LockLength);
        assert!(mk[0].value.is_some());
        let e = m.set_wall_axis(a, (0.0, 0.0), (6.0, 0.0)).unwrap_err();
        let r = report(&e);
        assert!(
            r.contains(&crate::tr("modify_ops.con.breaks", &[])) && r.contains(&title(ConstraintKind::LockLength)),
            "{r}"
        );
        assert!(!r.contains("lock_len") && !r.contains("off by"), "{r}");
    }

    /// The words of the model are read from a real refusal, so a change there is seen here.
    #[test]
    fn a_grid_that_became_an_arc_is_refused_in_the_users_words() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let layer = LayerSpec { material: "c".into(), thickness: 0.2 };
        let wall_type = m.add_wall_type("W", &[layer]).unwrap();
        let spec = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let wall = m.add_wall(&spec).unwrap();
        let axis = |bulge: f64| ddc_model::GridSpec {
            name: Some("1".into()),
            a: (0.0, 0.0),
            b: (5.0, 0.0),
            bulge,
            base_level: None,
            top_level: None,
            bubble_start: true,
            bubble_end: false,
        };
        let grid = m.add_grid(&axis(0.0)).unwrap();
        m.add_constraint(&ConstraintSpec { kind: ConstraintKind::AlignGrid, walls: vec![wall, grid], value: None }).unwrap();
        let shown = conflict_why(&m.update_grid(grid, &axis(0.2)).unwrap_err());
        let line = format!("{} #{grid}", crate::tr("history.kind.grid", &[]));
        let rule = title(ConstraintKind::AlignGrid);
        let why = crate::tr("modify_ops.con.needs_straight", &[("rule", &rule), ("line", &line)]);
        assert_eq!(shown, format!("{}: {why}", crate::tr("modify_ops.con.breaks", &[])));
    }

    #[test]
    fn a_solution_without_length_is_refused_in_the_users_words() {
        for (word, key) in [("wall", "history.kind.wall"), ("grid", "history.kind.grid")] {
            let raw = format!("edit breaks constraints: solving would collapse {word} #5");
            let line = format!("{} #5", crate::tr(key, &[]));
            let why = crate::tr("modify_ops.con.would_collapse", &[("line", &line)]);
            let shown = conflict_why(&Error::Conflict(raw));
            assert_eq!(shown, format!("{}: {why}", crate::tr("modify_ops.con.breaks", &[])));
            assert!(!shown.contains("solving"), "{shown}");
        }
    }

    #[test]
    fn a_refused_edit_names_the_locks_as_the_panel_does() {
        let raw = "edit breaks constraints: lock_dist #3 #5 (off by 1.0000 m); align_grid #3 grid #8 (off by 0.2500 m); \
                   level_gap level #1 level #2 (off by 0.5000 m, rule 7)";
        let shown = conflict_why(&Error::Conflict(raw.into()));
        let len = |m: f64| crate::unit_text::len(m, crate::ui_is_ru(), crate::units::active_units());
        let (grid, level) = (crate::tr("history.kind.grid", &[]), crate::tr("history.kind.level", &[]));
        let want = format!(
            "{}: {} #3 #5 (Δ {}); {} #3 {grid} #8 (Δ {}); {} {level} #1 {level} #2 (Δ {})",
            crate::tr("modify_ops.con.breaks", &[]),
            title(ConstraintKind::LockDist),
            len(1.0),
            title(ConstraintKind::AlignGrid),
            len(0.25),
            title(ConstraintKind::LevelGap),
            len(0.5),
        );
        assert_eq!(shown, want);
    }

    const ALL: [ConstraintKind; 10] = [
        ConstraintKind::LockLength,
        ConstraintKind::LockDist,
        ConstraintKind::Equal,
        ConstraintKind::Align,
        ConstraintKind::Parallel,
        ConstraintKind::Perp,
        ConstraintKind::AlignGrid,
        ConstraintKind::LockDistGrid,
        ConstraintKind::LevelGap,
        ConstraintKind::TopToLevel,
    ];

    fn switch_marks(ed: &mut Editor, on: bool) {
        let v = ddc_model::ViewKey::Plan(ed.level);
        let mut g = ed.model.view_gfx(v).unwrap().own;
        g.show_marks = on;
        ed.model.set_view_gfx(v, &g).unwrap();
    }

    #[test]
    fn marks_are_those_of_the_selection_until_the_view_shows_all() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0)), ((0.0, 2.0), (5.0, 2.0))]);
        let (a, b) = (ed.walls[0].id, ed.walls[1].id);
        for (kind, walls) in [(ConstraintKind::LockLength, vec![a]), (ConstraintKind::Parallel, vec![a, b])] {
            ed.model.add_constraint(&ConstraintSpec { kind, walls, value: None }).unwrap();
        }
        ed.reload().unwrap();
        let all = markers(&ed.model);
        let walls = |ed: &Editor| shown(ed, &all).iter().map(|m| m.wall).collect::<Vec<_>>();
        assert!(walls(&ed).is_empty(), "nothing selected");
        // an unseen badge takes no click: the click would delete its constraint
        ed.tool.radius = 0.1;
        assert!(!click(&mut ed, all[0].at));
        assert_eq!(ed.model.constraints().unwrap().len(), 2);
        // the rule between both walls has its badge on the second one
        ed.selection = vec![Sel::Wall(a)];
        assert_eq!(walls(&ed), vec![a, b]);
        ed.selection = vec![Sel::Wall(b)];
        assert_eq!(walls(&ed), vec![b]);
        ed.selection.clear();
        switch_marks(&mut ed, true);
        assert_eq!(walls(&ed).len(), 2);
        switch_marks(&mut ed, false);
        // the lock opens from the selected wall
        ed.selection = vec![Sel::Wall(a)];
        assert!(click(&mut ed, all.iter().find(|m| m.wall == a).unwrap().at));
        assert_eq!(ed.model.constraints().unwrap().len(), 1);
    }

    #[test]
    fn the_mark_of_a_rule_between_two_walls_comes_up_for_either() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0)), ((0.0, 2.0), (5.0, 2.0)), ((0.0, 5.0), (5.0, 5.0))]);
        let (a, b, c) = (ed.walls[0].id, ed.walls[1].id, ed.walls[2].id);
        ed.model.add_constraint(&ConstraintSpec { kind: ConstraintKind::LockDist, walls: vec![a, b], value: None }).unwrap();
        ed.reload().unwrap();
        ed.tool.radius = 0.05;
        let all = markers(&ed.model);
        for (w, n) in [(a, 1), (b, 1), (c, 0)] {
            ed.selection = vec![Sel::Wall(w)];
            assert_eq!(shown(&ed, &all).len(), n, "selected");
            ed.selection.clear();
            hover(&mut ed, Some(w), Some(v2(1.0, 0.0)));
            assert_eq!(shown(&ed, &all).len(), n, "under the pointer");
            hover(&mut ed, None, None);
        }
        // leaving the first wall drops the mark
        hover(&mut ed, Some(a), Some(v2(1.0, 0.0)));
        hover(&mut ed, None, Some(v2(1.0, 1.0)));
        assert!(shown(&ed, &all).is_empty());
        ed.selection = vec![Sel::Wall(c)];
        assert!(!click(&mut ed, all[0].at));
        ed.selection = vec![Sel::Wall(a)];
        assert!(click(&mut ed, all[0].at), "it opens from the first wall too");
        assert!(ed.model.constraints().unwrap().is_empty());
    }

    #[test]
    fn the_pointer_brings_up_a_walls_marks_and_can_reach_them() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0)), ((0.0, 2.0), (5.0, 2.0))]);
        let a = ed.walls[0].id;
        ed.model.add_constraint(&ConstraintSpec { kind: ConstraintKind::LockLength, walls: vec![a], value: None }).unwrap();
        ed.reload().unwrap();
        let all = markers(&ed.model);
        let at = all[0].at;
        ed.tool.radius = 0.05;
        hover(&mut ed, Some(a), Some(v2(1.0, 0.0)));
        assert_eq!(shown(&ed, &all).len(), 1);
        // between the wall and its badge nothing is under the pointer
        hover(&mut ed, None, Some(v2(at.x, at.y * 0.6)));
        hover(&mut ed, None, Some(at));
        assert_eq!(shown(&ed, &all).len(), 1);
        hover(&mut ed, None, Some(v2(2.0, 1.2)));
        assert!(shown(&ed, &all).is_empty(), "the pointer left the wall");
        assert!(!click(&mut ed, at));
        hover(&mut ed, Some(a), Some(v2(1.0, 0.0)));
        hover(&mut ed, None, Some(at));
        assert!(!click(&mut ed, at), "a mark shown by the pointer alone takes no click");
        ed.selection = vec![Sel::Wall(a)];
        assert!(click(&mut ed, at));
        assert!(ed.model.constraints().unwrap().is_empty());
    }

    #[test]
    fn a_badge_of_the_selected_wall_stands_clear_of_dimensions_and_the_room_label() {
        let mut ed = Editor::new_in_memory().unwrap();
        // the temporary dimensions of the middle wall start at its middle, where its badge wants to be
        crate::modify_tools::tests::walls(
            &mut ed,
            &[((0.0, 0.0), (8.0, 0.0)), ((0.0, 3.0), (8.0, 3.0)), ((0.0, 6.0), (8.0, 6.0))],
        );
        let w = ed.walls[1].id;
        ed.model.add_constraint(&ConstraintSpec { kind: ConstraintKind::LockLength, walls: vec![w], value: None }).unwrap();
        ed.reload().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Select);
        ed.selection = vec![Sel::Wall(w)];
        let own = markers(&ed.model)[0].at;
        let t = crate::ui_kit::from_theme(&ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact));
        for zoom in [0.64, 1.0] {
            let ppm = 100.0 / crate::view_props::zoom_pct(100.0, 100.0) as f64 * 100.0 * zoom;
            assert_eq!(crate::view_props::zoom_pct(100.0, ppm), (zoom * 100.0_f64).round() as u64);
            let to_s = |p: V2| egui::pos2(800.0 + ((p.x - 4.0) * ppm) as f32, 500.0 - ((p.y - 3.0) * ppm) as f32);
            let label = egui::Rect::from_center_size(to_s(own), egui::vec2(60.0, 30.0));
            let ctx = egui::Context::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
            let mut marks = vec![];
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let _ = ctx.run(input, |c| {
                let hits = vec![(1_i64, label)];
                c.data_mut(|d| d.insert_temp(egui::Id::new(crate::plan_view::ROOM_LABEL_HITS), hits));
                egui::CentralPanel::default().show(c, |ui| crate::grips::paint(ui.painter(), &ed, &to_s, &t));
                marks = crate::keep_clear::marks(c);
            });
            let drawn = ed.mark_places.lock().unwrap().clone();
            assert_eq!(drawn.len(), 1, "zoom {zoom}");
            let badge = drawn[0].2;
            let dims: Vec<_> = marks.iter().map(|m| m.1).filter(|r| *r != badge).collect();
            assert!(!dims.is_empty(), "zoom {zoom}: temporary dimensions are drawn");
            for r in dims.iter().chain([&label]) {
                assert!(!badge.intersects(*r), "zoom {zoom}: badge {badge:?} on {r:?}");
            }
        }
        // the click area went with the badge
        let at = ed.mark_places.lock().unwrap()[0].1;
        ed.tool.radius = 0.05;
        assert!((at - own).len() > ed.tool.radius);
        assert!(!click(&mut ed, own));
        assert!(click(&mut ed, at));
        assert!(ed.model.constraints().unwrap().is_empty());
    }

    #[test]
    fn the_first_click_on_a_wall_selects_it_and_keeps_its_constraint() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0))]);
        let a = ed.walls[0].id;
        let top = ed.model.add_level("L2", 3.0).unwrap();
        ed.model.add_constraint(&ConstraintSpec { kind: ConstraintKind::TopToLevel, walls: vec![a, top], value: None }).unwrap();
        ed.reload().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Select);
        // zoomed out: the badge beside the wall's middle is within reach of a click on the wall
        ed.tool.radius = 0.4;
        let mid = v2(2.5, 0.0);
        let undo = ed.undo_len();
        for on in [false, true] {
            switch_marks(&mut ed, on);
            ed.selection.clear();
            hover(&mut ed, Some(a), Some(mid));
            crate::pick_rules::click(&mut ed, &Default::default(), mid, true);
            assert_eq!(ed.selection, vec![Sel::Wall(a)], "switch {on}");
            assert_eq!(ed.model.constraints().unwrap().len(), 1, "switch {on}");
        }
        assert_eq!(ed.undo_len(), undo, "nothing to undo or to save");
    }

    #[test]
    fn a_second_click_on_a_wall_keeps_its_constraint_at_every_zoom() {
        let t = crate::ui_kit::from_theme(&ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact));
        for (b, ppm) in [(v2(8.0, 0.0), 100.0), (v2(8.0, 0.0), 20.0), (v2(0.0, 8.0), 20.0), (v2(8.0, 0.0), 8.0), (v2(6.0, 6.0), 8.0)] {
            let mut ed = Editor::new_in_memory().unwrap();
            crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (b.x, b.y))]);
            let w = ed.walls[0].id;
            ed.model.add_constraint(&ConstraintSpec { kind: ConstraintKind::LockLength, walls: vec![w], value: None }).unwrap();
            ed.reload().unwrap();
            ed.set_mode(crate::wall_tool::Mode::Select);
            ed.tool.radius = 8.0 / ppm;
            let to_s = |p: V2| egui::pos2(800.0 + (p.x * ppm) as f32, 500.0 - (p.y * ppm) as f32);
            let ctx = egui::Context::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
            let frame = |ed: &Editor| {
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let _ = ctx.run(input, |c| {
                    egui::CentralPanel::default().show(c, |ui| paint(ui.painter(), ed, &to_s, &t));
                });
            };
            let d = b * (1.0 / b.len());
            let n = v2(-d.y, d.x);
            // along the whole wall, on both faces and as far beside them as a click still picks it
            let reach = half_wall(&ed, w) + ed.tool.radius;
            for k in 0..=40 {
                for off in [0.0, reach, -reach] {
                    let p = b * (f64::from(k) / 40.0) + n * off;
                    ed.selection.clear();
                    hover(&mut ed, Some(w), Some(p));
                    frame(&ed);
                    assert!(!click(&mut ed, p), "first click, {ppm} px/m");
                    ed.selection = vec![Sel::Wall(w)];
                    frame(&ed);
                    assert!(!click(&mut ed, p), "second click at {p:?}, {ppm} px/m");
                }
            }
            let (at, half) = ed.mark_places.lock().map(|m| (m[0].1, m[0].3)).unwrap();
            assert!(!click(&mut ed, at + v2(half.x * 1.1, 0.0)), "beside the badge, {ppm} px/m");
            ed.mark_double = true;
            assert!(!click(&mut ed, at), "the second click of a double click");
            ed.mark_double = false;
            assert_eq!(ed.model.constraints().unwrap().len(), 1);
            assert!(click(&mut ed, at + v2(half.x * 0.9, half.y * 0.9)), "on the badge, {ppm} px/m");
            assert!(ed.model.constraints().unwrap().is_empty());
        }
    }

    #[test]
    fn a_mark_the_plan_does_not_show_is_neither_drawn_nor_clicked() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0))]);
        let (low, wall_type) = (ed.walls[0].id, ed.walls[0].wall_type);
        let level = ed.model.add_level("L2", 3.0).unwrap();
        let spec = WallSpec { a: (0.0, 4.0), b: (5.0, 4.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let high = ed.model.add_wall(&spec).unwrap();
        for w in [low, high] {
            ed.model.add_constraint(&ConstraintSpec { kind: ConstraintKind::LockLength, walls: vec![w], value: None }).unwrap();
        }
        ed.reload().unwrap();
        let all = markers(&ed.model);
        let at = |w: i64| all.iter().find(|m| m.wall == w).unwrap().at;
        ed.tool.radius = 0.1;
        switch_marks(&mut ed, true);
        ed.selection = vec![Sel::Wall(low), Sel::Wall(high)];
        // the wall of the storey above
        assert_eq!(shown(&ed, &all).iter().map(|m| m.wall).collect::<Vec<_>>(), vec![low]);
        assert!(!click(&mut ed, at(high)));
        // outside the crop region of the view
        let v = ddc_model::ViewKey::Plan(ed.level);
        ed.model.set_view_crop(v, Some([10.0, 10.0, 20.0, 20.0])).unwrap();
        assert!(shown(&ed, &all).is_empty());
        assert!(!click(&mut ed, at(low)));
        assert_eq!(ed.model.constraints().unwrap().len(), 2);
    }

    #[test]
    fn the_marks_switch_is_kept_with_the_view() {
        let path = std::env::temp_dir().join(format!("ocd-marks-{}.ocd", std::process::id()));
        let path = path.to_str().unwrap();
        let mut m = Model::open(path).unwrap();
        let v = ddc_model::ViewKey::Plan(m.add_level("L1", 0.0).unwrap());
        let mut g = m.view_gfx(v).unwrap().own;
        assert!(!g.show_marks && !g.to_json().contains("show_marks"));
        g.show_marks = true;
        m.set_view_gfx(v, &g).unwrap();
        drop(m);
        let again = Model::open(path).unwrap().view_gfx(v).unwrap().effective.show_marks;
        let _ = std::fs::remove_file(path);
        assert!(again);
    }

    /// Two parallel walls 5 m long, 2 m apart, one length lock and one distance lock.
    fn locked_model() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "c".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let mut w = |a, b| {
            m.add_wall(&WallSpec {
                a,
                b,
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap()
        };
        let (a, b) = (w((0.0, 0.0), (5.0, 0.0)), w((0.0, 2.0), (5.0, 2.0)));
        for (kind, walls) in [
            (ConstraintKind::LockLength, vec![a]),
            (ConstraintKind::LockDist, vec![a, b]),
            (ConstraintKind::Parallel, vec![a, b]),
        ] {
            m.add_constraint(&ConstraintSpec {
                kind,
                walls,
                value: None,
            })
            .unwrap();
        }
        (m, a, b)
    }

    fn texts(m: &Model, ru: bool, u: Units) -> Vec<Option<String>> {
        markers_in(m, ru, u).into_iter().map(|k| k.value).collect()
    }

    #[test]
    fn marker_values_follow_project_units_and_language() {
        let (m, _, _) = locked_model();
        // lock of 5 m, lock of 2 m, no value on a parallel rule
        let ru = texts(&m, true, Units::Metric);
        assert_eq!(ru[0].as_deref(), Some("5\u{a0}000\u{a0}\u{43c}\u{43c}"));
        assert_eq!(ru[1].as_deref(), Some("2\u{a0}000\u{a0}\u{43c}\u{43c}"));
        assert_eq!(ru[2], None);
        let en = texts(&m, false, Units::Metric);
        assert_eq!(en[0].as_deref(), Some("5,000\u{a0}mm"));
        assert_eq!(en[1].as_deref(), Some("2,000\u{a0}mm"));
        assert_eq!(en[2], None);
        for ru in [false, true] {
            let im = texts(&m, ru, Units::Imperial);
            let five = crate::unit_text::len(5.0, ru, Units::Imperial);
            assert_eq!(im[0].as_deref(), Some(five.as_str()));
            assert!(five.starts_with("16'") && !five.contains("mm"), "{five}");
            assert_eq!(im[2], None);
        }
    }

    #[test]
    fn showing_values_never_changes_the_stored_ones() {
        let (m, _, _) = locked_model();
        let before: Vec<Option<f64>> = m.constraints().unwrap().iter().map(|c| c.1.value).collect();
        assert_eq!(before[0], Some(5.0));
        for ru in [false, true] {
            for u in [Units::Metric, Units::Imperial] {
                let _ = markers_in(&m, ru, u);
            }
        }
        let after: Vec<Option<f64>> = m.constraints().unwrap().iter().map(|c| c.1.value).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn value_text_covers_every_kind_and_sign() {
        for k in ALL {
            let locks = matches!(
                k,
                ConstraintKind::LockLength | ConstraintKind::LockDist | ConstraintKind::LockDistGrid
            );
            assert_eq!(value_text(k, Some(1.5), false, Units::Metric).is_some(), locks, "{k:?}");
            assert_eq!(value_text(k, None, false, Units::Metric), None, "{k:?}");
        }
        assert_eq!(
            value_text(ConstraintKind::LockDist, Some(-1.5), false, Units::Metric),
            value_text(ConstraintKind::LockDist, Some(1.5), false, Units::Metric)
        );
        assert_eq!(
            value_text(ConstraintKind::LockDist, Some(1.5), true, Units::Metric).as_deref(),
            Some("1\u{a0}500\u{a0}\u{43c}\u{43c}")
        );
    }

    #[test]
    fn every_kind_has_icon_title_and_its_own_tip_in_both_languages() {
        let mut tips = std::collections::HashSet::new();
        for k in ALL {
            assert!(ddc_ui::icons::source(icon(k)).is_some(), "{k:?}: {}", icon(k));
            assert!(ddc_ui::icons::source(&format!("{}.fill", icon(k))).is_some());
            for ru in [false, true] {
                let (t, tip) = (title_lang(ru, k), tip_lang(ru, k));
                assert!(!t.is_empty() && !t.contains("modify_ops."), "{k:?}: {t}");
                assert!(!tip.is_empty() && !tip.contains("constraints."), "{k:?}: {tip}");
                assert!(tips.insert((ru, tip)), "{k:?}: tip shared with another kind");
            }
            assert_ne!(tip_lang(false, k), tip_lang(true, k), "{k:?}");
        }
    }

    #[test]
    fn marker_badge_grows_with_its_value_only() {
        let bare = marker_size(0.0, 12.0);
        let valued = marker_size(40.0, 12.0);
        assert!(valued.x > bare.x + 40.0 && valued.y == bare.y);
        assert!(bare.y >= ddc_ui::theme::icon_size::SM);
    }

    fn font_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        ctx
    }

    fn frame(
        ctx: &egui::Context,
        input: egui::RawInput,
        kinds: &[ConstraintKind],
        ru: bool,
    ) -> (Option<ConstraintKind>, egui::Rect) {
        let rect = egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(1280.0, 800.0),
        );
        let pos = crate::ui_kit::canvas_bar_pos(rect, 0);
        let mut out = (None, rect);
        let _ = ctx.run(input, |c| out = bar_at(c, pos, c.screen_rect(), 1280.0 - 24.0, kinds, ru));
        out
    }

    fn input() -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        }
    }

    #[test]
    fn bar_fits_the_canvas_in_both_languages_at_its_slot() {
        let worst = [
            ConstraintKind::LockLength,
            ConstraintKind::AlignGrid,
            ConstraintKind::LockDistGrid,
            ConstraintKind::TopToLevel,
        ];
        for ru in [false, true] {
            let ctx = font_ctx();
            let mut r = frame(&ctx, input(), &worst, ru).1;
            for _ in 0..2 {
                r = frame(&ctx, input(), &worst, ru).1;
            }
            let slot = crate::ui_kit::canvas_bar_pos(r, 0);
            assert!(r.left() >= 0.0 && r.right() <= 1280.0 && r.bottom() <= 800.0, "{r:?}");
            assert!(r.width() > 100.0, "{r:?}");
            assert!(r.top() >= 0.0 && slot.y >= 0.0);
            // the second row of the shared slot starts below the first bar
            let row1 = crate::ui_kit::canvas_bar_pos(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            ), 1);
            assert!(row1.y >= r.bottom(), "{row1:?} {r:?}");
        }
    }

    #[test]
    fn clicking_the_first_button_reports_its_kind() {
        use egui::{Event, Modifiers, PointerButton};
        let kinds = [ConstraintKind::LockDist, ConstraintKind::Parallel];
        for ru in [false, true] {
            let ctx = font_ctx();
            let mut r = frame(&ctx, input(), &kinds, ru).1;
            for _ in 0..2 {
                r = frame(&ctx, input(), &kinds, ru).1;
            }
            let at = r.left_center() + egui::vec2(24.0, 0.0);
            let ev = |pressed: bool| {
                let mut i = input();
                i.events = vec![
                    Event::PointerMoved(at),
                    Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ];
                frame(&ctx, i, &kinds, ru).0
            };
            assert_eq!(ev(true), None);
            assert_eq!(ev(false), Some(ConstraintKind::LockDist), "ru={ru}");
        }
    }

    /// One selected wall in a real frame: the bar's rectangle once it has settled.
    fn bar_over(a: (f64, f64), b: (f64, f64), bulge: f64, lang: ddc_ui::i18n::Lang) -> (egui::Rect, Vec<Line>, egui::Rect) {
        let mut ed = Editor::new_in_memory().unwrap();
        let (p, q) = (v2(a.0, a.1), v2(b.0, b.1));
        if bulge == 0.0 {
            ed.commit_walls(vec![(p, q)]);
        } else {
            ed.commit_arc_wall(p, q, bulge);
        }
        let id = ed.walls.last().expect("no wall drawn").id;
        ed.selection = vec![Sel::Wall(id)];
        let ctx = font_ctx();
        let plan = egui::Rect::from_min_size(egui::pos2(60.0, 100.0), egui::vec2(800.0, 500.0));
        let to_s = |p: V2| egui::pos2(60.0 + p.x as f32 * 100.0, 100.0 + p.y as f32 * 100.0);
        let bar = crate::with_test_locale(lang, || {
            for _ in 0..4 {
                let _ = ctx.run(input(), |c| {
                    egui::CentralPanel::default().show(c, |ui| toolbar(ui, &mut ed, plan, &to_s));
                });
            }
            ctx.memory(|m| m.area_rect(egui::Id::new(BAR))).expect("the bar is not drawn")
        });
        (bar, lines(&ed, &[id], plan, &to_s), plan)
    }

    /// One pixel decides: with room for a button the bar is drawn, with less it is not.
    #[test]
    fn a_plan_narrower_than_a_button_has_no_bar() {
        let least = 2.0 * ddc_ui::theme::space::MD + ddc_ui::theme::control::HIT_MIN;
        for (width, seen) in [(least + 1.0, true), (least - 1.0, false), (4.0, false)] {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.commit_walls(vec![(v2(0.0, 0.0), v2(6.0, 0.0))]);
            ed.selection = vec![Sel::Wall(ed.walls[0].id)];
            let ctx = font_ctx();
            let plan = egui::Rect::from_min_size(egui::pos2(60.0, 100.0), egui::vec2(width, 500.0));
            let to_s = |p: V2| egui::pos2(60.0 + p.x as f32, 100.0 + p.y as f32);
            for _ in 0..3 {
                let _ = ctx.run(input(), |c| {
                    egui::CentralPanel::default().show(c, |ui| toolbar(ui, &mut ed, plan, &to_s));
                });
            }
            let bar = ctx.memory(|m| m.area_rect(egui::Id::new(BAR)));
            assert_eq!(bar.is_some(), seen, "plan {width} wide: {bar:?}");
        }
    }

    #[test]
    fn the_bar_does_not_cover_the_selected_wall() {
        use ddc_ui::i18n::Lang;
        let walls = [
            ((0.6, 0.3), (6.0, 0.3), 0.0),  // along the top, through the usual corner
            ((0.6, 0.2), (0.6, 4.8), 0.0),  // down the left side
            ((0.3, 0.2), (7.5, 4.8), 0.0),  // corner to corner
            ((1.5, 0.35), (1.5, 4.0), 0.0), // an end under the bar
            ((0.3, 0.3), (5.0, 0.3), 0.3),  // an arc
        ];
        for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar] {
            for (a, b, bulge) in walls {
                let (bar, seen, plan) = bar_over(a, b, bulge, lang);
                assert!(!seen.is_empty(), "{lang:?} {a:?} {b:?}: the wall is not on screen");
                assert!(plan.contains_rect(bar), "{lang:?} {a:?} {b:?}: {bar:?} leaves the plan");
                let under = seen.iter().find(|l| crosses(bar, l));
                assert!(under.is_none(), "{lang:?} {a:?} {b:?}: {bar:?} covers {under:?}");
            }
        }
    }

    #[test]
    fn the_bar_keeps_its_corner_when_no_wall_is_there_or_no_place_is_free() {
        let (bar, _, plan) = bar_over((4.0, 3.0), (7.0, 3.0), 0.0, ddc_ui::i18n::Lang::En);
        let home = crate::ui_kit::canvas_bar_pos(plan, 0);
        assert!((bar.min - home).length() < 1.0, "{bar:?} {home:?}");
        let full: Vec<Line> = (0..60).map(|i| {
            let y = 100.0 + i as f32 * 10.0;
            (egui::pos2(0.0, y), egui::pos2(900.0, y), HANDLE_PX)
        }).collect();
        assert_eq!(free_pos(plan, bar.size(), &full, None), home);
        let tiny = egui::Rect::from_min_size(plan.min, egui::vec2(20.0, 10.0));
        assert_eq!(free_pos(tiny, bar.size(), &[], None), crate::ui_kit::canvas_bar_pos(tiny, 0));
        // the context bar over its corner sends it to another free place, clear of that bar
        let ctx_bar = egui::Rect::from_min_size(home + egui::vec2(bar.width() * 0.5, 0.0), egui::vec2(400.0, 80.0));
        let p = free_pos(plan, bar.size(), &[], Some(ctx_bar));
        assert_ne!(p, home);
        assert!(!egui::Rect::from_min_size(p, bar.size()).intersects(ctx_bar), "{p:?} {ctx_bar:?}");
    }

    #[test]
    fn source_has_no_emoji_raw_buttons_or_metre_format() {
        let src = include_str!("constraints_ui.rs");
        let code = src.split("\n#[cfg(test)]").next().unwrap_or(src);
        assert!(
            !code.chars().any(|c| ('\u{1F000}'..='\u{1FFFF}').contains(&c)),
            "emoji glyph in constraints_ui.rs"
        );
        let raw_metres = ["{", ":.3}"].concat();
        let raw_button = ["ui", ".button("].concat();
        let hover = [".on_hover", "_text("].concat();
        let pad = ["vec2(12.0", ", 12.0)"].concat();
        let pad6 = ["Vec2::new(6.0", ", 2.0)"].concat();
        for bad in [raw_metres, raw_button, hover, pad, pad6] {
            assert!(!code.contains(&bad), "{bad}");
        }
        assert!(code.contains("canvas_bar_pos"));
    }
}

/// Pin chip of the drawing tool: its icon is the rule the current snap would write; filled when armed.
pub fn paint_pin(
    painter: &egui::Painter,
    ed: &Editor,
    to_s: &dyn Fn(V2) -> egui::Pos2,
    t: &crate::ui_kit::Tokens,
) {
    use ddc_ui::theme::{icon_size, radius, space, stroke};
    use egui::{pos2, vec2, Rect, Stroke, StrokeKind};
    let (Some(at), Some(sn)) = (ed.tool.pin_chip(), ed.tool.snap()) else { return };
    let Some(kind) = crate::snap_pin::pin_kind(sn.kind) else { return };
    let r = Rect::from_center_size(to_s(at), vec2(icon_size::SM + 2.0 * space::XS, icon_size::SM + 2.0 * space::XS));
    let armed = ed.tool.pin_armed.is_some();
    painter.rect_filled(r, radius::SM, if armed { t.accent } else { t.paper });
    painter.rect_stroke(r, radius::SM, Stroke::new(stroke::HAIRLINE, t.accent), StrokeKind::Inside);
    let tex = ddc_ui::widgets::with_icons(painter.ctx(), |icons| icons.get(painter.ctx(), icon(kind), icon_size::SM as u32));
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(tex.id(), Rect::from_center_size(r.center(), vec2(icon_size::SM, icon_size::SM)), uv, if armed { t.paper } else { t.accent });
}
