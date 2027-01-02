// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! View graphics on a sheet: line and fill overrides, thin lines, detail level and material
//! hatching. The same `ViewPaint` result as on screen; paper does not use the material colour.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ddc_model::drawq::{halftone, Band, DrawLook, HALFTONE_K};
use ddc_model::{
    is_lib_hatch, material_default_hatch, prim_ref, DetailLevel, ElemPaint, Error, Model, PhaseShow, ViewKey,
    ViewPaint, ViewPrim, ViewRef, LIB_HATCH_PREFIX,
};

use super::{dashed, hatch_rings, Mark, Pen, Weights, HATCH};

/// An override weight is given in screen px (96 dpi): that many mm on paper.
const PX_MM: f64 = 0.25;
/// Spacing and dash of the "dots" pattern on paper, mm.
const DOTS_STEP: f64 = 2.5;
/// Step of the strokes in a cut of unknown material, mm.
const NEUTRAL_STEP: f64 = 3.0;
const DOTS_DASH: [f64; 2] = [0.2, 2.3];

/// Pixels per mm for judging whether a line pattern is readable on paper.
const PATTERN_PX_PER_MM: f64 = 4.0;

/// Graphics of one view for a sheet.
#[derive(Clone, Debug)]
pub struct ViewStyle {
    paint: Arc<ViewPaint>,
    hatches: HashMap<String, String>,
    /// Pens, libraries and cut/projection styles of the view (drawing quality window).
    look: DrawLook,
    /// Scale denominator of the viewport: picks the pen column and sizes library hatches.
    denom: f64,
    /// On a drawing of the building: its site elements, drawn with the services as a background.
    site: Option<HashSet<(&'static str, i64)>>,
    /// Walls the view shows as existing beside new ones.
    kept: HashSet<i64>,
    /// Rooms of a plan, each its outline and its holes (walls, separators and door openings close them).
    rooms: Vec<Rings>,
}

/// The outline of a room, then its holes.
type Rings = Vec<Vec<(f64, f64)>>;

/// Ink of the background of a building drawing.
const QUIET: [u8; 3] = [150; 3];

/// Draws `marks` as background: thin grey lines; a colour the view gave them stays.
pub(super) fn soften(marks: &mut [(Option<usize>, Mark)], thin: f64) {
    for (_, m) in marks {
        if let Mark::Line { weight, rgb, .. } = m {
            *weight = weight.min(thin);
            *rgb = rgb.or(Some(QUIET));
        }
    }
}

/// Category and band of a primitive for the cut and projection styles: cut rings and section cuts
/// are cut lines, everything else is seen. None for annotations, which no style touches.
pub(super) fn prim_class(p: &ViewPrim) -> Option<(&'static str, Band)> {
    Some(match p {
        ViewPrim::Cut { .. } => ("wall", Band::Cut),
        ViewPrim::DoorLeaf { .. } | ViewPrim::DoorSwing { .. } => ("door", Band::Seen),
        ViewPrim::WindowLine { .. } => ("window", Band::Seen),
        ViewPrim::CurtainLine { .. } => ("curtain_wall", Band::Seen),
        ViewPrim::SectionCut { table, .. } => (category_of(table)?, Band::Cut),
        ViewPrim::Edge { table, .. } => (category_of(table)?, Band::Seen),
        _ => return None,
    })
}

fn category_of(table: &str) -> Option<&'static str> {
    ddc_model::GFX_CATEGORIES
        .iter()
        .map(|(k, _)| *k)
        .find(|k| *k == table)
}

fn rgb_of(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// Paper is white and has no transparency layers: transparency is a blend with white.
fn over_paper(c: u32, transparency: Option<u8>) -> [u8; 3] {
    let a = 1.0 - f64::from(transparency.unwrap_or(0).min(100)) / 100.0;
    rgb_of(c).map(|x| (f64::from(x) * a + 255.0 * (1.0 - a)).round() as u8)
}

/// Whether rows of dots every `step` mm over the box of `rs` stay a drawable number.
fn dots_fit(rs: &[Vec<[f64; 2]>], step: f64) -> bool {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in rs.iter().flatten() {
        (0..2).for_each(|k| (lo[k], hi[k]) = (lo[k].min(q[k]), hi[k].max(q[k])));
    }
    (hi[0] - lo[0]) / step * ((hi[1] - lo[1]) / step) <= super::MOST_STROKES
}

impl ViewStyle {
    pub fn of(m: &Model, v: &ViewRef) -> Result<ViewStyle, Error> {
        let key = match *v {
            ViewRef::Plan { level, .. } => ViewKey::Plan(level),
            ViewRef::View(id) => ViewKey::Section(id),
            ViewRef::View3d(_) => ViewKey::ThreeD,
        };
        let hatches = m
            .material_rows()?
            .into_iter()
            .map(|x| (x.spec.name, x.spec.hatch))
            .collect();
        let mut kept = HashSet::new();
        if !matches!(v, ViewRef::View3d(_)) {
            let (phase, ix) = (m.view_phase(key)?, m.phase_index()?);
            let mut st = m.sql().prepare("SELECT id FROM wall")?;
            let ids = st.query_map([], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
            kept.extend(ids.into_iter().filter(|&id| ix.show("wall", id, phase) == PhaseShow::Halftone));
        }
        let mut rooms = vec![];
        if let ViewRef::Plan { level, .. } = *v {
            rooms.extend(m.room_regions(level)?.into_iter().map(|r| {
                std::iter::once(r.outer).chain(r.holes).map(|q| q.iter().map(|p| (p.x, p.y)).collect()).collect()
            }));
            let mut st = m.sql().prepare("SELECT id FROM room WHERE level=?1 ORDER BY id")?;
            let ids = st.query_map([level], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
            for id in ids {
                rooms.extend(m.room_outline(id)?.map(|q| vec![q]));
            }
        }
        Ok(ViewStyle {
            paint: m.view_paint(key)?,
            hatches,
            look: m.drawq_look(key)?,
            denom: 100.0,
            site: None,
            kept,
            rooms,
        })
    }

    /// The room `p` stands in, the smallest where a sketched one lies over walls'.
    pub(super) fn room_at(&self, p: (f64, f64)) -> Option<&[Vec<(f64, f64)>]> {
        let size = |r: &[(f64, f64)]| {
            let n = r.len();
            (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>().abs()
        };
        let of = self.rooms.iter().filter(|r| r.iter().filter(|q| super::dset_content::in_ring(p, q)).count() % 2 == 1);
        of.min_by(|a, b| size(&a[0]).total_cmp(&size(&b[0]))).map(|r| &r[..])
    }

    /// A style that knows nothing but the rooms of its plan.
    #[cfg(test)]
    pub(super) fn of_rooms(rooms: Vec<Vec<(f64, f64)>>) -> ViewStyle {
        ViewStyle {
            paint: Arc::new(ViewPaint::default()),
            hatches: HashMap::new(),
            look: DrawLook::default(),
            denom: 100.0,
            site: None,
            kept: HashSet::new(),
            rooms: rooms.into_iter().map(|r| vec![r]).collect(),
        }
    }

    /// The view shows the building: pipes, ducts and cables and the `site` elements about it are
    /// its background, thin and grey under everything else.
    pub fn of_building(mut self, site: HashSet<(&'static str, i64)>) -> ViewStyle {
        self.site = Some(site);
        self
    }

    /// Background of a building drawing; the cut ground stays a cut.
    pub(super) fn is_quiet(&self, p: &ViewPrim) -> bool {
        let Some(site) = &self.site else { return false };
        match p {
            ViewPrim::Edge { table, element, .. } => {
                matches!(*table, "mep_run" | "elec_circuit" | "elec_cable") || site.contains(&(*table, *element))
            }
            ViewPrim::SectionCut { table, element, .. } => *table == "mep_run" || *table == "comp" && site.contains(&(*table, *element)),
            _ => false,
        }
    }

    /// The viewport scale 1:`denom` the view is drawn at.
    pub fn with_scale(mut self, denom: f64) -> ViewStyle {
        if denom.is_finite() && denom > 0.0 {
            self.denom = denom;
        }
        self
    }

    fn denom_u32(&self) -> u32 {
        self.denom.round().clamp(1.0, f64::from(u32::MAX)) as u32
    }

    /// What tells the element of `p` from its neighbours in this view: its graphics, and whether it stood before.
    pub(super) fn look_of(&self, p: &ViewPrim) -> u64 {
        use std::hash::{Hash, Hasher};
        let Some((t, id)) = prim_ref(p) else { return 0 };
        let mut h = std::hash::DefaultHasher::new();
        self.paint.elem(t, id).map(|e| format!("{e:?}")).hash(&mut h);
        (t == "wall" && self.kept.contains(&id)).hash(&mut h);
        h.finish()
    }

    pub(super) fn paint_of(&self, p: &ViewPrim) -> Option<ElemPaint> {
        let (t, id) = prim_ref(p)?;
        self.paint.elem(t, id)
    }

    /// The material's pattern was taken off by hand: nothing is drawn over its cut, at any detail.
    pub(super) fn hatch_off(&self, material: &str) -> bool {
        self.hatches.get(material).is_some_and(|h| h == "lib:-")
    }

    /// The pattern [`Self::hatch`] draws a cut of `material` with; `None` at coarse detail, which draws none.
    pub(super) fn hatch_key(&self, material: &str, built: bool) -> Option<&str> {
        if self.paint.detail == DetailLevel::Coarse {
            return None;
        }
        let key = self
            .hatches
            .get(material)
            .map_or_else(|| material_default_hatch(material), String::as_str);
        // a row made without a pattern takes the one of the class its name says
        Some(match key {
            "none" | "" if built => ddc_model::material_hatch::default_hatch(material),
            k => k,
        })
    }

    /// Section hatching with the material pattern; absent at coarse detail, as on screen.
    pub(super) fn hatch(
        &self,
        pen: &mut Pen<'_>,
        rs: &[Vec<[f64; 2]>],
        material: &str,
        built: bool,
        weight: f64,
        k: f64,
    ) {
        let Some(key) = self.hatch_key(material, built) else {
            return;
        };
        // a cut wall or slab of a material nobody knows is still cut: wide plain strokes
        if built && key == "none" && !ddc_model::material_hatch::names_a_class(material) {
            for s in hatch_rings(rs, 45.0, NEUTRAL_STEP * k) {
                pen.line(s.to_vec(), false, weight, HATCH);
            }
            return;
        }
        if is_lib_hatch(key) {
            self.lib_hatch(pen, rs, &key[LIB_HATCH_PREFIX.len()..], weight);
            return;
        }
        // (angle, step mm) of the lines and the step of the dot rows, as the screen draws each
        // key (`view_gfx_ui::paint_hatch`); the sheet has y up, so 45 degrees there is 135 here
        let (lines, dots): (&[(f64, f64)], Option<f64>) = match key {
            "diagonal" => (&[(135.0, 1.5)], None),
            "back_diagonal" => (&[(45.0, 2.1)], None),
            "cross" => (&[(45.0, 2.5), (135.0, 2.5)], None),
            "dots" => (&[], Some(DOTS_STEP)),
            "steel" => (&[(135.0, 0.675)], None),
            "glass" => (&[(135.0, 3.0)], None),
            "water" => (&[(0.0, 1.5)], None),
            "stone" => (&[(0.0, 1.95), (90.0, 2.4)], None),
            "earth" => (&[(135.0, 1.5)], Some(2.25)),
            "stipple" => (&[], Some(2.1)),
            _ => return,
        };
        for (deg, step) in lines {
            for s in hatch_rings(rs, *deg, *step * k) {
                pen.line(s.to_vec(), false, weight, HATCH);
            }
        }
        if let Some(step) = dots.map(|s| s * k).filter(|s| dots_fit(rs, *s)) {
            let dash = [DOTS_DASH[0], step - DOTS_DASH[0]];
            for s in hatch_rings(rs, 0.0, step) {
                for d in dashed(s[0], s[1], &dash) {
                    pen.line(d.to_vec(), false, weight, HATCH);
                }
            }
        }
    }

    /// Library hatch: the pattern works in model metres, the rings are paper mm.
    fn lib_hatch(&self, pen: &mut Pen<'_>, rs: &[Vec<[f64; 2]>], name: &str, weight: f64) {
        let Some(p) = self.look.hatches.get(name) else {
            return;
        };
        let k = self.denom / 1000.0;
        let rings: Vec<Vec<(f64, f64)>> = rs
            .iter()
            .map(|r| r.iter().map(|q| (q[0] * k, q[1] * k)).collect())
            .collect();
        // too dense or invalid: nothing, as on screen where the region stays plain
        let Ok(segs) = p.strokes(&rings, self.denom) else {
            return;
        };
        for (a, b) in segs {
            pen.line(vec![[a.0 / k, a.1 / k], [b.0 / k, b.1 / k]], false, weight, HATCH);
        }
    }

    /// Pen weight, pattern, colour and halftone of the view's cut and projection style for the
    /// marks of one primitive. Only categories with an override of their own are touched.
    fn apply_look(
        &self,
        marks: &mut Vec<(Option<usize>, Mark)>,
        first: usize,
        p: &ViewPrim,
        over_line: bool,
        thin: bool,
        wt: &Weights,
    ) {
        let Some((cat, band)) = prim_class(p) else {
            return;
        };
        if !self.look.styles.contains_key(cat) {
            return;
        }
        let rl = self.look.line(cat, band, self.denom_u32());
        let pat = self.look.patterns.get_or_solid(&rl.pattern);
        let own = rl.color.map(rgb_of);
        let ink = |rgb: Option<[u8; 3]>| {
            if !rl.halftone {
                return rgb;
            }
            let c = rgb.map_or(0, |c| {
                (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2])
            });
            Some(rgb_of(halftone(c, 0xFFFFFF, HALFTONE_K)))
        };
        let tail: Vec<(Option<usize>, Mark)> = marks.drain(first..).collect();
        for (vp, m) in tail {
            match m {
                Mark::Line {
                    pts,
                    closed,
                    weight,
                    rgb,
                    layer,
                } => {
                    let hatch = layer == HATCH;
                    let rgb = ink(if over_line { rgb } else { own.or(rgb) });
                    let mut w = if hatch { weight } else { f64::from(rl.mm) };
                    if thin {
                        w = w.min(wt.thin);
                    }
                    if hatch || pat.solid() || !pat.readable(PATTERN_PX_PER_MM) {
                        marks.push((vp, Mark::Line { pts, closed, weight: w, rgb, layer }));
                        continue;
                    }
                    let mut path: Vec<(f64, f64)> = pts.iter().map(|q| (q[0], q[1])).collect();
                    if closed {
                        if let Some(&f) = path.first() {
                            path.push(f);
                        }
                    }
                    for piece in pat.stroke(&path, PATTERN_PX_PER_MM) {
                        let pts = piece.iter().map(|q| [q.0, q.1]).collect();
                        marks.push((
                            vp,
                            Mark::Line { pts, closed: false, weight: w, rgb, layer },
                        ));
                    }
                }
                Mark::Fill {
                    rings,
                    gray,
                    rgb,
                    layer,
                } if rl.halftone => {
                    let rgb = ink(rgb.or(Some([gray; 3])));
                    marks.push((vp, Mark::Fill { rings, gray, rgb, layer }));
                }
                other => marks.push((vp, other)),
            }
        }
    }

    /// Applies graphics to the marks of the just-drawn primitive, starting at `first`.
    pub(super) fn restyle(
        &self,
        marks: &mut Vec<(Option<usize>, Mark)>,
        first: usize,
        p: &ViewPrim,
        e: Option<ElemPaint>,
        wt: &Weights,
    ) {
        let over = e.map(|e| e.over).unwrap_or_default();
        let thin = self.paint.thin_lines;
        let styled = prim_class(p).is_some_and(|(c, _)| self.look.styles.contains_key(c));
        if over.is_empty() && !thin && !styled {
            return;
        }
        self.apply_look(marks, first, p, over.line.is_some(), thin, wt);
        let marks = &mut marks[first..];
        let line = over.line.map(rgb_of);
        let fill = over.fill.map(|c| over_paper(c, over.transparency));
        let width = over.line_weight.map(|w| f64::from(w) * PX_MM);
        for (_, m) in marks.iter_mut() {
            match m {
                Mark::Line {
                    weight, rgb, layer, ..
                }
                | Mark::Arc {
                    weight, rgb, layer, ..
                } => {
                    if line.is_some() {
                        *rgb = line;
                    }
                    if let (Some(w), true) = (width, *layer != HATCH) {
                        *weight = w;
                    }
                    if thin {
                        *weight = weight.min(wt.thin);
                    }
                }
                Mark::Fill { rgb, .. } => {
                    if fill.is_some() {
                        *rgb = fill;
                    }
                }
                Mark::Text { .. } => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::drawq::{HatchFamily, HatchPattern, LineStyle, StyleOverride};

    #[test]
    fn the_close_hatch_follows_the_pattern_drawn_not_the_material_name() {
        use super::super::line_roles::core_step;
        let mut style = styled(StyleOverride::default());
        style.hatches.insert("Concrete".into(), "dots".into());
        assert_eq!(core_step(50.0, style.hatch_key("Concrete", true)), Some(0.7));
        style.hatches.insert("Concrete".into(), "diagonal".into());
        assert_eq!(core_step(50.0, style.hatch_key("Concrete", true)), None);
    }

    #[test]
    fn prims_map_to_categories_and_bands() {
        let cut = ViewPrim::Cut {
            wall: 1,
            layer: 0,
            material: String::new(),
            ring: vec![],
        };
        assert_eq!(prim_class(&cut), Some(("wall", Band::Cut)));
        let leaf = ViewPrim::DoorLeaf {
            opening: 1,
            a: (0.0, 0.0),
            b: (1.0, 0.0),
        };
        assert_eq!(prim_class(&leaf), Some(("door", Band::Seen)));
        let win = ViewPrim::WindowLine {
            opening: 1,
            a: (0.0, 0.0),
            b: (1.0, 0.0),
        };
        assert_eq!(prim_class(&win), Some(("window", Band::Seen)));
        assert_eq!(category_of("slab"), Some("slab"));
        assert_eq!(category_of("nonsense"), None);
    }

    fn styled(ov: StyleOverride) -> ViewStyle {
        let mut look = DrawLook::default();
        look.styles.insert("wall".into(), ov);
        ViewStyle {
            paint: Arc::new(ViewPaint::default()),
            hatches: HashMap::new(),
            look,
            denom: 100.0,
            site: None,
            kept: HashSet::new(),
            rooms: vec![],
        }
    }

    fn wall_cut() -> ViewPrim {
        ViewPrim::Cut {
            wall: 1,
            layer: 0,
            material: String::new(),
            ring: vec![],
        }
    }

    fn weights() -> Weights {
        crate::sheets::weights("iso", 100.0).unwrap()
    }

    fn line40() -> Vec<(Option<usize>, Mark)> {
        vec![(
            None,
            Mark::Line {
                pts: vec![[0.0, 0.0], [40.0, 0.0]],
                closed: false,
                weight: 0.1,
                rgb: None,
                layer: crate::sheets::CUT,
            },
        )]
    }

    #[test]
    fn cut_style_sets_weight_and_splits_a_dashed_line() {
        let st = styled(StyleOverride {
            cut: Some(LineStyle::new("bold", "dash")),
            ..Default::default()
        });
        let mut marks = line40();
        st.restyle(&mut marks, 0, &wall_cut(), None, &weights());
        assert!(marks.len() > 1, "dashes are separate pieces");
        let want = f64::from(st.look.line("wall", Band::Cut, 100).mm);
        for (_, m) in &marks {
            let Mark::Line { weight, .. } = m else {
                panic!("only lines")
            };
            assert!((weight - want).abs() < 1e-9);
        }
    }

    #[test]
    fn halftone_lightens_the_ink_and_other_categories_stay() {
        let st = styled(StyleOverride {
            halftone: true,
            ..Default::default()
        });
        let mut marks = line40();
        st.restyle(&mut marks, 0, &wall_cut(), None, &weights());
        let Mark::Line { rgb, .. } = &marks[0].1 else {
            panic!()
        };
        let g = rgb.expect("lightened")[0];
        assert!(g > 100 && g < 200, "{g}");
        // a slab has no override: its marks are untouched
        let slab = ViewPrim::Edge {
            table: "slab",
            element: 1,
            class: ddc_model::LineClass::Projection,
            a: (0.0, 0.0),
            b: (1.0, 0.0),
        };
        let mut marks = line40();
        st.restyle(&mut marks, 0, &slab, None, &weights());
        assert_eq!(marks.len(), 1);
        assert!(matches!(&marks[0].1, Mark::Line { rgb: None, weight, .. } if *weight == 0.1));
    }

    #[test]
    fn marks_before_the_primitive_are_left_alone() {
        let st = styled(StyleOverride {
            halftone: true,
            ..Default::default()
        });
        let mut marks = line40();
        marks.extend(line40());
        st.restyle(&mut marks, 1, &wall_cut(), None, &weights());
        assert!(matches!(&marks[0].1, Mark::Line { rgb: None, .. }));
        assert!(matches!(&marks[1].1, Mark::Line { rgb: Some(_), .. }));
    }

    /// An imported wall names a material the library does not know: the cut still reads as one. A
    /// class drawn plain, and a cut that is no part of the building, stay plain.
    #[test]
    fn a_cut_of_an_unknown_material_gets_a_neutral_hatch() {
        let mut st = styled(StyleOverride::default());
        st.hatches.insert("zzz unknown".into(), "none".into());
        st.hatches.insert("stone_sand-lime".into(), "none".into());
        let ring = [vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]]];
        let lines = |m: &str, built: bool| {
            let mut out = vec![];
            st.hatch(&mut Pen { out: &mut out, vp: None }, &ring, m, built, 0.1, 1.0);
            out.len()
        };
        assert!(lines("zzz unknown", true) > 3 && lines("", true) > 3);
        assert_eq!((lines("zzz unknown", false), lines("", false)), (0, 0));
        assert!(lines("Brick", true) > 0);
        assert!(lines("stone_sand-lime", true) > 3, "the pattern of the class its name says");
        assert_eq!(lines("Polyethylene Vapour Membrane", true), 0);
        // a slab of a hundred kilometres covers no sheet: its marks stay few
        let far = [vec![[0.0, 0.0], [1e7, 0.0], [1e7, 1e7], [0.0, 1e7]]];
        for m in ["Brick", "concrete", "zzz unknown"] {
            let mut out = vec![];
            st.hatch(&mut Pen { out: &mut out, vp: None }, &far, m, true, 0.1, 1.0);
            assert!(out.len() < 50_000, "{m}: {} strokes", out.len());
        }
        assert_eq!(super::super::dashed([0.0, 0.0], [1e9, 0.0], &[8.0, 2.0]).len(), 1);
    }

    /// Every built-in material hatch prints as it shows on screen: none of them leaves a cut
    /// blank, and each draws its own pattern.
    #[test]
    fn every_material_hatch_prints_its_own_pattern() {
        let keys = ddc_model::MATERIAL_HATCHES
            .iter()
            .chain(ddc_model::material_hatch::EXTRA_HATCHES.iter())
            .filter(|k| **k != "none");
        let ring = vec![vec![[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]]];
        let mut seen: Vec<(String, Vec<String>)> = vec![];
        for k in keys {
            let mut st = styled(StyleOverride::default());
            st.hatches.insert("m".into(), (*k).to_string());
            let mut out = vec![];
            st.hatch(&mut Pen { out: &mut out, vp: None }, &ring, "m", true, 0.1, 1.0);
            assert!(out.len() >= 10, "{k}: {} strokes", out.len());
            assert!(out.iter().all(|m| matches!(&m.1, Mark::Line { layer: HATCH, .. })), "{k}");
            let shape: Vec<String> = out
                .iter()
                .map(|m| match &m.1 {
                    Mark::Line { pts, .. } => format!("{:.2?}", pts),
                    _ => String::new(),
                })
                .collect();
            let same = seen.iter().find(|s| s.1 == shape).map(|s| s.0.clone());
            assert!(same.is_none(), "{k} draws as {same:?}");
            seen.push((k.to_string(), shape));
        }
        assert_eq!(seen.len(), 10);
    }

    #[test]
    fn library_hatch_fills_a_region_at_its_spacing() {
        let mut st = styled(StyleOverride::default());
        let mut p = HatchPattern {
            name: "wide".into(),
            families: vec![HatchFamily {
                angle: 0.0,
                origin: (0.0, 0.0),
                shift: 0.0,
                spacing: 5.0,
                dashes: vec![],
            }],
            model: false,
        };
        assert!(st.look.hatches.set(p.clone()));
        let ring = vec![vec![[0.0, 0.0], [50.0, 0.0], [50.0, 50.0], [0.0, 50.0]]];
        let mut out = vec![];
        st.lib_hatch(&mut Pen { out: &mut out, vp: None }, &ring, "wide", 0.1);
        let wide = out.len();
        assert!((8..=11).contains(&wide), "{wide}");
        p.families[0].spacing = 2.5;
        assert!(st.look.hatches.set(p));
        let mut out = vec![];
        st.lib_hatch(&mut Pen { out: &mut out, vp: None }, &ring, "wide", 0.1);
        assert!(out.len() > wide);
        let mut none = vec![];
        st.lib_hatch(&mut Pen { out: &mut none, vp: None }, &ring, "missing", 0.1);
        assert!(none.is_empty());
    }

    #[test]
    fn transparency_blends_with_the_paper() {
        assert_eq!(over_paper(0xFF0000, None), [255, 0, 0]);
        assert_eq!(over_paper(0x00FF00, Some(50)), [128, 255, 128]);
        assert_eq!(over_paper(0x123456, Some(100)), [255, 255, 255]);
    }
}
