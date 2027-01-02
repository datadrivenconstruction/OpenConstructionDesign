// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type dialog: Family · Type · Rename · parameter table
//! (Name | Value | Formula | Unit) · "Structure…" for multilayer types · preview · OK/Cancel/Apply.
//! Editing a wall type produces an `Edit` batch (one model operation, one undo step).
use crate::off_why::Why as _;
use crate::ui_kit::GridExt as _;
use crate::editor::{Editor, OpFn};
use crate::ui_kit as kit;
use crate::units::{display_length, edit_length, parse_edit_length, Units};
use ddc_model::{Edit, LayerSpec, MemberShape, MepResize, Model};
use ddc_ui::theme::{layout, space, Role};
use ddc_ui::widgets;
use ddc_ui::Theme;
use egui::{self, RichText};
use super::layer_draft::{self, Slot};
use super::wall_type_editor::{type_list, LIST_W};
use std::sync::Arc;

/// System type family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fam {
    Wall,
    Slab,
    Member,
    Mep,
}

pub const FAMS: [Fam; 4] = [Fam::Wall, Fam::Slab, Fam::Member, Fam::Mep];

impl Fam {
    pub fn label(self, ru: bool) -> &'static str {
        crate::tr_str(
            ru,
            match self {
                Fam::Wall => "type_dialog.fam.wall",
                Fam::Slab => "type_dialog.fam.slab",
                Fam::Member => "type_dialog.fam.member",
                Fam::Mep => "type_dialog.fam.mep",
            },
        )
    }
    /// Structure (layers) is editable only for walls; for floors it is view-only.
    pub fn layered(self) -> bool {
        matches!(self, Fam::Wall | Fam::Slab)
    }

    /// The kind the layer editor opens for this family.
    pub fn layered_kind(self) -> Option<ddc_model::type_facts::Layered> {
        use ddc_model::type_facts::Layered;
        match self {
            Fam::Wall => Some(Layered::Wall),
            Fam::Slab => Some(Layered::Slab),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub pos: i64,
    pub material: String,
    /// Thickness as text in project units (before OK).
    pub thickness: String,
    /// Position the layer had when the type was loaded; None for an added layer.
    pub from: Option<i64>,
}

/// Type parameter table row: name, value, formula (none for system types), unit.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamLine {
    pub name: String,
    pub value: String,
    pub unit: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeDraft {
    pub fam: Fam,
    pub id: i64,
    pub name: String,
    pub layers: Vec<Layer>,
    orig_name: String,
    orig: Vec<(String, f64)>,
    /// Loaded thicknesses by layer position, and member dimensions, as stored.
    was: Vec<(i64, f64)>,
    member_was: Vec<f64>,
    /// Material of a member as stored; its field shows the word.
    member_mat: String,
    /// Names of the materials of the project, for a typed one.
    project_mats: Vec<String>,
    pub structure: bool,
    pub error: Option<String>,
    /// Editable values: member — material and section dimensions; routes — size per group.
    pub vals: Vec<String>,
    porig: Vec<String>,
    /// Member: section kind; routes: groups (domain, shape, w, h).
    kind: String,
    groups: Vec<(String, String, f64, f64)>,
    /// Units the texts were loaded in (dirty detection compares numbers, not strings).
    u: Units,
    /// Another type asked for from outside (picker, browser) while this draft had edits.
    want: Option<(Fam, i64)>,
    list: MemberList,
    /// Apply waits for the answer about pinned elements; true: close once answered.
    pub ask_pinned: Option<bool>,
    pinned_ok: bool,
    /// What was asked for when Save ran into the pinned question.
    after: Option<Target>,
}

/// The section types beside the fields: read at one revision of the model.
#[derive(Clone, Debug, PartialEq)]
struct MemberList {
    types: Vec<ddc_model::TypeEntry>,
    at: Option<u64>,
    query: String,
    /// The list scrolls to the edited type in its next frame.
    reveal: bool,
}

impl Default for MemberList {
    fn default() -> Self {
        MemberList { types: vec![], at: None, query: String::new(), reveal: true }
    }
}

impl MemberList {
    fn refresh(&mut self, ed: &Editor) {
        if self.at == Some(ed.revision) {
            return;
        }
        self.types = ed.model.type_catalog(ddc_model::TypeKind::Member).unwrap_or_default();
        self.types.sort_by(|a, b| crate::schedule::natural(&a.name, &b.name).then(a.id.cmp(&b.id)));
        self.at = Some(ed.revision);
    }
}

/// The elements Apply would change, the pinned ones among them and the others.
#[derive(Default)]
pub struct Impact {
    pub all: usize,
    pub pinned: usize,
    loose: Vec<(&'static str, i64)>,
}

/// Opens `d` in the dialog slot. A draft with unsaved edits is never replaced from outside:
/// the request waits in `want` and the dialog asks the unsaved-changes question first.
pub fn open_in(slot: &mut Option<TypeDraft>, d: TypeDraft, m: &Model) {
    match slot {
        Some(cur) if cur.dirty(m) => {
            if (cur.fam, cur.id) != (d.fam, d.id) {
                cur.want = Some((d.fam, d.id));
            }
        }
        _ => *slot = Some(d),
    }
}

/// Most layers a type may have in the editor.
pub const MAX_LAYERS: usize = 24;
/// Thickness of a freshly inserted layer, in model units.
const NEW_LAYER_T: f64 = 0.01;

/// The "unsaved changes" rule and answers are shared with the library and style windows.
pub use crate::unsaved::{decide_switch, Choice, Switch};

/// Where the dialog goes once the question is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Type(Fam, i64),
    /// A copy of the saved type, then edit the copy.
    Copy,
    Close,
}

fn mep_groups(m: &Model, sys: i64) -> Vec<(String, String, f64, f64, i64)> {
    let Ok(mut st) = m.sql().prepare(
        "SELECT domain, shape, w, h, count(*) FROM mep_run WHERE system=?1 \
         GROUP BY domain, shape, w, h ORDER BY domain, w, h",
    ) else {
        return vec![];
    };
    st.query_map([sys], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })
    .map(|it| it.flatten().collect())
    .unwrap_or_default()
}

/// Route size text in project units: "Ø200" or "300×200".
pub(super) fn size_text(shape: &str, w: f64, h: f64, u: Units) -> String {
    if shape == "round" {
        format!("Ø{}", edit_length(w, u))
    } else {
        format!("{}×{}", edit_length(w, u), edit_length(h, u))
    }
}

/// Inverse of [`size_text`]: (w, h); for round sections h = w.
pub fn parse_size(s: &str, round: bool, u: Units) -> Option<(f64, f64)> {
    let s = s.trim().trim_start_matches(['Ø', 'ø']).trim();
    let ok = |x: &f64| x.is_finite() && *x > 0.0;
    if round {
        return parse_edit_length(s, u).filter(ok).map(|w| (w, w));
    }
    let (a, b) = s.split_once(['×', 'x', 'X', '*'])?;
    let w = parse_edit_length(a.trim(), u).filter(ok)?;
    let h = parse_edit_length(b.trim(), u).filter(ok)?;
    Some((w, h))
}

/// Family types: (id, name).
pub fn types_of(m: &Model, fam: Fam) -> Vec<(i64, String)> {
    let q = match fam {
        Fam::Wall => "SELECT id, name FROM wall_type ORDER BY id",
        Fam::Slab => "SELECT id, name FROM slab_type ORDER BY id",
        Fam::Member => "SELECT id, name FROM member_type ORDER BY id",
        Fam::Mep => "SELECT id, name FROM mep_system ORDER BY id",
    };
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

/// [`types_of`] as a list shows them: by name, 200 before 1000.
pub fn types_by_name(m: &Model, fam: Fam) -> Vec<(i64, String)> {
    let mut v = types_of(m, fam);
    v.sort_by(|a, b| crate::schedule::natural(&a.1, &b.1));
    v
}

fn layers_of(m: &Model, fam: Fam, id: i64) -> Vec<(i64, String, f64)> {
    let q = match fam {
        Fam::Wall => {
            "SELECT pos, material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos"
        }
        Fam::Slab => {
            "SELECT pos, material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos"
        }
        _ => return vec![],
    };
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

/// Layer function by material: the thickest non-insulation layer is the structural one.
pub fn layer_function(layers: &[(String, f64)], i: usize, ru: bool) -> &'static str {
    let m = layers[i].0.to_lowercase();
    let core = layers
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.0.to_lowercase().contains("insul"))
        .max_by(|a, b| a.1 .1.total_cmp(&b.1 .1))
        .map(|(k, _)| k);
    crate::tr_str(
        ru,
        match (
            core == Some(i),
            m.contains("insul") || m.contains("\u{443}\u{442}\u{435}\u{43f}\u{43b}"),
        ) {
            (true, _) => "type_dialog.layer.structure",
            (_, true) => "type_dialog.layer.thermal",
            _ => "type_dialog.layer.finish",
        },
    )
}

impl TypeDraft {
    pub fn load(m: &Model, fam: Fam, id: i64, u: Units) -> Self {
        let name = types_of(m, fam)
            .into_iter()
            .find(|t| t.0 == id)
            .map(|t| t.1)
            .unwrap_or_default();
        let ls = layers_of(m, fam, id);
        let (mut vals, mut kind, mut groups) = (vec![], String::new(), vec![]);
        let (mut member_was, mut member_mat) = (vec![], String::new());
        match fam {
            Fam::Member => {
                if let Ok((s, mat)) = m.sql().query_row(
                    "SELECT shape, material FROM member_type WHERE id=?1",
                    [id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                ) {
                    let mut it = s.split_whitespace();
                    kind = it.next().unwrap_or("").to_string();
                    vals.push(material_word(&mat));
                    member_mat = mat;
                    member_was = it.map(|x| x.parse().unwrap_or(0.0)).collect();
                    vals.extend(member_was.iter().map(|&x| edit_length(x, u)));
                }
            }
            Fam::Mep => {
                for (d, sh, w, h, _) in mep_groups(m, id) {
                    vals.push(size_text(&sh, w, h, u));
                    groups.push((d, sh, w, h));
                }
            }
            _ => {}
        }
        TypeDraft {
            porig: vals.clone(),
            vals,
            kind,
            groups,
            fam,
            id,
            orig_name: name.clone(),
            name,
            layers: ls
                .iter()
                .map(|(pos, mat, t)| Layer {
                    pos: *pos,
                    material: mat.clone(),
                    thickness: edit_length(*t, u),
                    from: Some(*pos),
                })
                .collect(),
            was: ls.iter().map(|(pos, _, t)| (*pos, *t)).collect(),
            member_was,
            member_mat,
            project_mats: match fam {
                Fam::Member => m.materials().unwrap_or_default().into_iter().map(|x| x.spec.name).collect(),
                _ => vec![],
            },
            orig: ls.into_iter().map(|(_, m, t)| (m, t)).collect(),
            // a layered type shows its layers on open; folding them is the person's choice
            structure: fam.layered(),
            error: None,
            u,
            want: None,
            list: MemberList::default(),
            ask_pinned: None,
            pinned_ok: false,
            after: None,
        }
    }

    /// Another type in the window; its search and place in the list stay.
    fn turn_to(&mut self, new: TypeDraft) {
        let list = std::mem::take(&mut self.list);
        *self = new;
        self.list = MemberList { reveal: false, ..list };
    }

    /// True when the draft differs from what the model holds for this type now.
    pub fn dirty(&self, m: &Model) -> bool {
        if !self.editable() {
            return false;
        }
        let base = TypeDraft::load(m, self.fam, self.id, self.u);
        if self.name.trim() != base.name.trim()
            || self.layers.len() != base.layers.len()
            || self.vals.len() != base.vals.len()
        {
            return true;
        }
        let same_num = |a: &str, b: &str| {
            a.trim() == b.trim()
                || matches!(
                    (parse_edit_length(a, self.u), parse_edit_length(b, self.u)),
                    (Some(x), Some(y)) if (x - y).abs() < 1e-9
                )
        };
        let layers = self.layers.iter().zip(&base.layers).any(|(a, b)| {
            a.material.trim() != b.material.trim() || !same_num(&a.thickness, &b.thickness)
        });
        let vals = self.vals.iter().zip(&base.vals).enumerate().any(|(i, (a, b))| {
            // member material (first value) is text, every other value a length or size
            if self.fam == Fam::Member && i == 0 {
                a.trim() != b.trim()
            } else if self.fam == Fam::Member {
                !same_num(a, b)
            } else {
                a.trim() != b.trim()
            }
        });
        layers || vals
    }

    /// The edit reaches the elements of the type, not only its name.
    fn shapes(&self, u: Units) -> bool {
        match self.fam {
            Fam::Wall | Fam::Slab => {
                self.layers.len() != self.orig.len()
                    || self.reordered()
                    || self.layers.iter().zip(&self.orig).any(|(l, o)| {
                        l.material.trim() != o.0 || self.layer_thickness(l, u).is_some_and(|t| (t - o.1).abs() > 1e-9)
                    })
            }
            Fam::Member | Fam::Mep => self.vals != self.porig,
        }
    }

    fn kind_of(&self) -> Option<ddc_model::TypeKind> {
        match self.fam {
            Fam::Wall => Some(ddc_model::TypeKind::Wall),
            Fam::Slab => Some(ddc_model::TypeKind::Slab),
            Fam::Member => Some(ddc_model::TypeKind::Member),
            Fam::Mep => None,
        }
    }

    pub fn impact(&self, m: &Model, u: Units) -> Impact {
        if !self.editable() || !self.shapes(u) {
            return Impact::default();
        }
        let all: Vec<(&'static str, i64)> = match self.kind_of() {
            Some(kind) => m.instances_of(ddc_model::TypeRef::new(kind, self.id)).unwrap_or_default(),
            // the runs whose size group changed
            None => self
                .vals
                .iter()
                .zip(&self.porig)
                .zip(&self.groups)
                .filter(|((v, o), _)| v.trim() != o.trim())
                .flat_map(|(_, (d, sh, w, h))| {
                    let mut ids: Vec<i64> = vec![];
                    if let Ok(mut st) = m
                        .sql()
                        .prepare("SELECT id FROM mep_run WHERE system=?1 AND domain=?2 AND shape=?3 AND w=?4 AND h=?5")
                    {
                        if let Ok(rows) = st.query_map(rusqlite::params![self.id, d, sh, w, h], |r| r.get::<_, i64>(0)) {
                            ids.extend(rows.flatten());
                        }
                    }
                    ids.into_iter().map(|id| ("mep_run", id))
                })
                .collect(),
        };
        let n = all.len();
        let loose: Vec<(&'static str, i64)> =
            all.into_iter().filter(|(t, id)| !m.is_pinned(t, *id).unwrap_or(false)).collect();
        Impact { all: n, pinned: n - loose.len(), loose }
    }

    /// The edit on a copy of the type, which only `loose` move to: one operation.
    fn copy_op(&self, u: Units, ru: bool, name: String, loose: Vec<(&'static str, i64)>) -> Result<OpFn, String> {
        let kind = self.kind_of().ok_or("a route system cannot be copied")?;
        let from: Vec<Option<i64>> = self.layers.iter().map(|l| l.from).collect();
        let layers = if self.fam == Fam::Member { vec![] } else { self.layer_specs(u, ru)? };
        let member = if self.fam == Fam::Member { Some(self.member_edit(u, ru)?) } else { None };
        let id = self.id;
        let mut by: std::collections::BTreeMap<&'static str, Vec<i64>> = Default::default();
        for (table, x) in loose {
            by.entry(table).or_default().push(x);
        }
        Ok(OpFn(Arc::new(move |m: &mut Model| {
            let t = m.duplicate_type_ref(ddc_model::TypeRef::new(kind, id), &name)?;
            match &member {
                Some((shape, mat)) => m.set_member_type(t.id, &name, shape, mat)?,
                None if kind == ddc_model::TypeKind::Wall => m.set_wall_type_layers_from(t.id, &name, &layers, &from)?,
                None => {
                    let ed = slab_edit(name.clone(), &layers);
                    let target = crate::elem::type_edit::Target::Type(t);
                    let c = crate::elem::type_edit::check(m, target, &ed).map_err(ddc_model::Error::Invalid)?;
                    crate::elem::type_edit::apply(m, &c).map(|_| ())?;
                }
            }
            for (table, ids) in &by {
                m.set_elements_type(table, ids, t.id)?;
            }
            Ok(())
        })))
    }

    /// The material a typed name means: one of the project, whatever its letters, then a usual one
    /// by its word. A project holds the usual ones too: its own of the same name goes first.
    fn material_typed(&self, text: String) -> String {
        let low = text.to_lowercase();
        let usual = |m: &&String| ddc_model::BUILTIN_MATERIALS.contains(&m.as_str());
        let (usual, own): (Vec<&String>, Vec<&String>) = self.project_mats.iter().partition(usual);
        for of in [own, usual] {
            let same = of.iter().find(|m| ***m == text);
            if let Some(m) = same.or_else(|| of.iter().find(|m| m.to_lowercase() == low)) {
                return (*m).clone();
            }
        }
        MATERIALS.iter().find(|m| material_word(m) == text).map_or(text, |m| m.to_string())
    }

    fn member_edit(&self, u: Units, ru: bool) -> Result<(MemberShape, String), String> {
        let bad = |what: &str| crate::tr_lang(ru, "type_dialog.typedial.bad_value", &[("what", what)]);
        let mat = self.vals.first().map(|s| s.trim().to_string()).unwrap_or_default();
        if mat.is_empty() {
            return Err(bad(crate::tr_str(ru, "type_dialog.typedial.material")));
        }
        let mat = if self.vals.first() == self.porig.first() {
            self.member_mat.clone()
        } else {
            self.material_typed(mat)
        };
        let mut text = self.kind.clone();
        for (i, v) in self.vals.iter().enumerate().skip(1) {
            let was = self.member_was.get(i - 1).copied();
            let x = crate::units::kept(v, was, |x| edit_length(x, self.u))
                .or_else(|| parse_edit_length(v, u))
                .filter(|x| x.is_finite() && *x > 0.0)
                .ok_or_else(|| bad(v))?;
            text.push_str(&format!(" {x}"));
        }
        let shape = MemberShape::parse(&text).ok_or_else(|| bad(&text))?;
        shape.check()?;
        Ok((shape, mat))
    }

    /// Insert a layer below `i` (same material, 10 mm); false when out of range or full.
    pub fn insert_layer(&mut self, i: usize) -> bool {
        if i >= self.layers.len() || self.layers.len() >= MAX_LAYERS {
            return false;
        }
        let l = Layer {
            pos: 0,
            material: self.layers[i].material.clone(),
            thickness: edit_length(NEW_LAYER_T, self.u),
            from: None,
        };
        self.layers.insert(i + 1, l);
        self.renumber();
        true
    }

    /// Remove layer `i`; the only layer stays (a type needs one).
    pub fn delete_layer(&mut self, i: usize) -> bool {
        if i >= self.layers.len() || self.layers.len() <= 1 {
            return false;
        }
        self.layers.remove(i);
        self.renumber();
        true
    }

    /// A layer sits at another position than it was loaded at, or was added.
    fn reordered(&self) -> bool {
        self.layers.iter().enumerate().any(|(i, l)| l.from != Some(i as i64))
    }

    fn renumber(&mut self) {
        for (k, l) in self.layers.iter_mut().enumerate() {
            l.pos = k as i64;
        }
    }

    /// Why value `i` of `vals` cannot be applied (None: fine or not checked).
    pub fn val_problem(&self, i: usize, ru: bool) -> Option<String> {
        let v = self.vals.get(i)?;
        let bad = || crate::tr_str(ru, "type_layers.value.bad").to_string();
        match self.fam {
            Fam::Member if i == 0 => v
                .trim()
                .is_empty()
                .then(|| crate::tr_str(ru, "type_layers.value.required").to_string()),
            Fam::Member => parse_edit_length(v, self.u)
                .filter(|x| x.is_finite() && *x > 0.0)
                .is_none()
                .then(bad),
            Fam::Mep => {
                let round = self.groups.get(i).is_some_and(|g| g.1 == "round");
                parse_size(v, round, self.u).is_none().then(bad)
            }
            _ => None,
        }
    }

    /// Why layer `i` cannot be applied (None: fine).
    pub fn layer_problem(&self, i: usize, ru: bool) -> Option<String> {
        let l = self.layers.get(i)?;
        match parse_edit_length(&l.thickness, self.u) {
            Some(t) if t > 0.0 => None,
            _ => Some(crate::tr_str(ru, "type_layers.value.bad").to_string()),
        }
    }

    /// First family type (or an empty draft).
    pub fn first(m: &Model, fam: Fam, u: Units) -> Self {
        let id = types_of(m, fam).first().map_or(0, |t| t.0);
        Self::load(m, fam, id, u)
    }

    pub fn editable(&self) -> bool {
        self.id > 0
    }

    /// The type's name as the model holds it (the draft may be renaming it).
    pub fn stored_name(&self) -> &str {
        &self.orig_name
    }

    /// Index into `vals` for a parameter table row (`None` — read-only row).
    pub fn val_index(&self, row: usize) -> Option<usize> {
        let i = match self.fam {
            Fam::Member => row.checked_sub(1)?,
            Fam::Mep => row,
            _ => return None,
        };
        (i < self.vals.len()).then_some(i)
    }

    /// Metres of a layer's thickness text; an untouched one is the stored value, not its rounding.
    fn layer_thickness(&self, l: &Layer, u: Units) -> Option<f64> {
        let was = l.from.and_then(|p| self.was.iter().find(|w| w.0 == p)).map(|w| w.1);
        crate::units::kept(&l.thickness, was, |t| edit_length(t, self.u)).or_else(|| parse_edit_length(&l.thickness, u))
    }

    fn layer_specs(&self, u: Units, ru: bool) -> Result<Vec<LayerSpec>, String> {
        self.layers
            .iter()
            .map(|l| {
                let t = self
                    .layer_thickness(l, u)
                    .filter(|t| *t > 0.0)
                    .ok_or_else(|| {
                        crate::tr_lang(ru, "type_dialog.typedial.bad_layer_thickness", &[("m", l.material.as_str())])
                    })?;
                let mat = l.material.trim();
                if mat.is_empty() {
                    return Err(crate::tr_str(ru, "type_dialog.typedial.empty_layer_material")
                    .into());
                }
                Ok(LayerSpec {
                    material: mat.into(),
                    thickness: t,
                })
            })
            .collect()
    }

    /// Model operation for floors, members and routes (`None` — no changes).
    pub fn op(&self, u: Units, ru: bool) -> Result<Option<OpFn>, String> {
        let name = self.name.trim().to_string();
        if name.is_empty() {
            return Err(crate::tr_str(ru, "type_dialog.typedial.empty_type_name")
            .into());
        }
        let id = self.id;
        let bad = |what: &str| -> String {
            crate::tr_lang(ru, "type_dialog.typedial.bad_value", &[("what", what)])
        };
        let f: OpFn = match self.fam {
            // same layers in place: per-layer edits (see `edits`); added, removed or moved layers replace the set
            Fam::Wall if self.layers.len() == self.orig.len() && !self.reordered() => return Ok(None),
            Fam::Wall => {
                let ls = self.layer_specs(u, ru)?;
                let from: Vec<Option<i64>> = self.layers.iter().map(|l| l.from).collect();
                OpFn(Arc::new(move |m: &mut Model| {
                    m.set_wall_type_layers_from(id, &name, &ls, &from)
                }))
            }
            Fam::Slab => {
                let ls = self.layer_specs(u, ru)?;
                let same = name == self.orig_name
                    && ls.len() == self.orig.len()
                    && ls
                        .iter()
                        .zip(&self.orig)
                        .all(|(a, b)| a.material == b.0 && (a.thickness - b.1).abs() < 1e-9);
                if same {
                    return Ok(None);
                }
                // the same path as the AI tool `edit_type`
                let ed = slab_edit(name, &ls);
                let t = crate::elem::type_edit::Target::Type(ddc_model::TypeRef::new(ddc_model::TypeKind::Slab, id));
                OpFn(Arc::new(move |m: &mut Model| {
                    let c = crate::elem::type_edit::check(m, t, &ed).map_err(ddc_model::Error::Invalid)?;
                    crate::elem::type_edit::apply(m, &c).map(|_| ())
                }))
            }
            Fam::Member => {
                if name == self.orig_name && self.vals == self.porig {
                    return Ok(None);
                }
                let (shape, mat) = self.member_edit(u, ru)?;
                OpFn(Arc::new(move |m: &mut Model| {
                    m.set_member_type(id, &name, &shape, &mat)
                }))
            }
            Fam::Mep => {
                let mut ch = vec![];
                for ((v, o), (d, sh, w, h)) in self.vals.iter().zip(&self.porig).zip(&self.groups) {
                    if v.trim() == o.trim() {
                        continue;
                    }
                    let (nw, nh) = parse_size(v, sh == "round", u).ok_or_else(|| bad(v))?;
                    // the side left as shown stays exact
                    let same = |n: f64, was: f64| if edit_length(n, u) == edit_length(was, u) { was } else { n };
                    let (nw, nh) = (same(nw, *w), same(nh, *h));
                    ch.push(MepResize {
                        domain: d.clone(),
                        shape: sh.clone(),
                        w: *w,
                        h: *h,
                        nw,
                        nh,
                    });
                }
                let renamed = name != self.orig_name;
                if ch.is_empty() && !renamed {
                    return Ok(None);
                }
                OpFn(Arc::new(move |m: &mut Model| {
                    // one step of the caller: a refused size leaves the name too
                    if renamed {
                        m.rename_mep_system(id, &name)?;
                    }
                    if ch.is_empty() {
                        return Ok(());
                    }
                    m.set_mep_sizes(id, &ch).map(|_| ())
                }))
            }
        };
        Ok(Some(f))
    }

    /// Layer `i` swaps with its neighbour (`up` — toward the start).
    pub fn move_layer(&mut self, i: usize, up: bool) {
        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
        if let Some(j) = j.filter(|&j| j < self.layers.len()) {
            // positions stay in place, the contents move
            let (a, b) = (self.layers[i].clone(), self.layers[j].clone());
            self.layers[i] = Layer { pos: a.pos, ..b };
            self.layers[j] = Layer { pos: b.pos, ..a };
        }
    }

    pub fn total(&self, u: Units) -> Option<f64> {
        self.layers
            .iter()
            .map(|l| parse_edit_length(&l.thickness, u))
            .sum()
    }

    /// Edit batch relative to the loaded type (empty — no changes).
    pub fn edits(&self, u: Units, ru: bool) -> Result<Vec<Edit>, String> {
        if self.fam != Fam::Wall || !self.editable() {
            return Ok(vec![]);
        }
        let mut out = vec![];
        let name = self.name.trim();
        if name.is_empty() {
            return Err(crate::tr_str(ru, "type_dialog.typedial.empty_type_name")
            .into());
        }
        if name != self.orig_name {
            out.push(Edit::WallType {
                id: self.id,
                name: name.into(),
            });
        }
        for (l, o) in self.layers.iter().zip(&self.orig) {
            let t = self
                .layer_thickness(l, u)
                .filter(|t| *t > 0.0)
                .ok_or_else(|| {
                    crate::tr_lang(ru, "type_dialog.typedial.bad_layer_thickness", &[("m", l.material.as_str())])
                })?;
            let mat = l.material.trim();
            if mat.is_empty() {
                return Err(crate::tr_str(ru, "type_dialog.typedial.empty_layer_material")
                .into());
            }
            if mat != o.0 || (t - o.1).abs() > 1e-9 {
                out.push(Edit::Layer {
                    wtype: self.id,
                    pos: l.pos,
                    layer: LayerSpec {
                        material: mat.into(),
                        thickness: t,
                    },
                });
            }
        }
        Ok(out)
    }

    /// Type parameters for the table.
    pub fn params(&self, m: &Model, u: Units, ru: bool) -> Vec<ParamLine> {
        let l = |n: &str, v: String, unit: &str| ParamLine {
            name: n.into(),
            value: v,
            unit: unit.into(),
        };
        let lu = crate::units::unit_label_in(u, crate::units::lang_of(ru));
        match self.fam {
            Fam::Wall | Fam::Slab => {
                let tot = self.total(u).map_or("—".into(), |t| edit_length(t, u));
                vec![
                    l(crate::tr_str(ru, "type_dialog.panels.thickness"), tot, lu),
                    l(
                        crate::tr_str(ru, "type_dialog.panels.layers"),
                        self.layers.len().to_string(),
                        "",
                    ),
                ]
            }
            Fam::Member => {
                let shape: Option<(String, String)> = m
                    .sql()
                    .query_row(
                        "SELECT shape, material FROM member_type WHERE id=?1",
                        [self.id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .ok();
                let Some((s, mat)) = shape else {
                    return vec![];
                };
                let Some(section) = MemberShape::parse(&s) else {
                    return vec![];
                };
                let names = crate::layer_type_ui::size_names(&section);
                let mut v = vec![
                    l(
                        crate::tr_str(ru, "type_dialog.typedial.section"),
                        crate::tr_str(ru, section_key(&section)).to_string(),
                        "",
                    ),
                    l(crate::tr_str(ru, "type_dialog.typedial.material"), material_word(&mat), ""),
                ];
                for (n, x) in names.iter().zip(s.split_whitespace().skip(1)) {
                    let x: f64 = x.parse().unwrap_or(0.0);
                    v.push(l(crate::tr_str(ru, n), edit_length(x, u), lu));
                }
                v
            }
            Fam::Mep => {
                let Ok(mut st) = m.sql().prepare(
                    "SELECT domain, shape, w, h, count(*) FROM mep_run WHERE system=?1 \
                     GROUP BY domain, shape, w, h ORDER BY domain, w, h",
                ) else {
                    return vec![];
                };
                let rows: Vec<(String, String, f64, f64, i64)> = st
                    .query_map([self.id], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                    })
                    .map(|it| it.flatten().collect())
                    .unwrap_or_default();
                rows.into_iter()
                    .map(|(d, s, w, h, n)| {
                        let size = if s == "round" {
                            format!("Ø{}", display_length(w, u))
                        } else {
                            format!("{}×{}", edit_length(w, u), display_length(h, u))
                        };
                        let dn = crate::tr_str(
                            ru,
                            match d.as_str() {
                                "duct" => "type_dialog.run.duct",
                                "pipe" => "type_dialog.run.pipe",
                                "cable_tray" => "type_dialog.run.cable_tray",
                                "conduit" => "type_dialog.run.conduit",
                                _ => "type_dialog.run.run",
                            },
                        );
                        l(dn, size, &format!("×{n}"))
                    })
                    .collect()
            }
        }
    }
}

fn slab_edit(name: String, ls: &[LayerSpec]) -> crate::elem::type_edit::TypeEdit {
    let layer = |l: &LayerSpec| crate::elem::type_edit::LayerIn {
        material: l.material.clone(),
        thickness_mm: l.thickness * 1000.0,
        function: None,
        wrap: None,
    };
    crate::elem::type_edit::TypeEdit {
        name: Some(name),
        layers: Some(ls.iter().map(layer).collect()),
        // the dialog asks about pinned elements before it gets here
        allow_pinned: true,
        ..Default::default()
    }
}

/// Applies the draft to a copy of the type that the unpinned elements move to.
fn apply_loose(ed: &mut Editor, d: &mut TypeDraft, ru: bool) -> bool {
    let u = ed.tool.units;
    let loose = d.impact(&ed.model, u).loose;
    let n = loose.len();
    let taken = types_of(&ed.model, d.fam);
    let free = |x: &str| taken.iter().all(|t| t.1 != x);
    let typed = d.name.trim().to_string();
    // a copy of a rolled section with other sizes says them
    let own = match (d.fam, d.member_edit(u, ru)) {
        (Fam::Member, Ok((shape, _))) => ed.model.section_name(None, &typed, &shape).ok().filter(|n| *n != typed),
        _ => None,
    };
    let name = if let Some(own) = own {
        own
    } else if free(&typed) {
        typed
    } else {
        (2..).map(|i| format!("{typed} {i}")).find(|x| free(x)).unwrap_or_else(|| typed.clone())
    };
    let pushes = ed.pushes;
    let r = d.copy_op(u, ru, name.clone(), loose).and_then(|f| ed.run_op(f).map_err(|e| e.to_string()));
    match r {
        Ok(_) => {
            ed.status = Some(format!(
                "{} · {}",
                crate::tr_lang(ru, "fam_params.changed", &[("n", &n.to_string())]),
                crate::tr_lang(ru, "fam_params.new_type", &[("name", &name)])
            ));
            ed.undo_offer = ed.entry_since(pushes);
            if let Some(id) = types_of(&ed.model, d.fam).iter().find(|t| t.1 == name).map(|t| t.0) {
                let st = d.structure;
                *d = TypeDraft::load(&ed.model, d.fam, id, u);
                d.structure = st;
                flash(ed, d.fam, id);
            }
            true
        }
        Err(e) => {
            d.error = Some(e);
            false
        }
    }
}

/// Marks the elements of the changed type for a moment.
fn flash(ed: &Editor, fam: Fam, id: i64) {
    let row = match fam {
        Fam::Mep => super::browser::Act::System(id),
        _ => super::browser::Act::Type(fam, id),
    };
    crate::shell::highlight::flash(ed, vec![row]);
}

/// Apply the draft: one model operation; the draft is reloaded from the model.
pub fn apply(ed: &mut Editor, d: &mut TypeDraft, ru: bool) -> bool {
    let u = ed.tool.units;
    // pinned elements are not moved without being asked about
    if !std::mem::take(&mut d.pinned_ok) && d.impact(&ed.model, u).pinned > 0 {
        d.ask_pinned = Some(false);
        return false;
    }
    d.ask_pinned = None;
    let pushes = ed.pushes;
    if d.fam != Fam::Wall || d.layers.len() != d.orig.len() || d.reordered() {
        let r = d.op(u, ru).and_then(|f| match f {
            None => Ok(false),
            Some(f) => ed.run_op(f).map(|_| true).map_err(|e| e.to_string()),
        });
        return match r {
            Ok(changed) => {
                if changed {
                    ed.status = Some(crate::tr_lang(ru, "type_dialog.typedial.type_changed", &[("name", d.name.trim())]));
                    if d.fam == Fam::Member {
                        let t = ddc_model::TypeRef::new(ddc_model::TypeKind::Member, d.id);
                        crate::layer_type_ui::say_own_name(ed, t, &d.name, ru);
                    }
                    ed.undo_offer = ed.entry_since(pushes);
                    let st = d.structure;
                    *d = TypeDraft::load(&ed.model, d.fam, d.id, u);
                    d.structure = st;
                    flash(ed, d.fam, d.id);
                }
                d.error = None;
                true
            }
            Err(e) => {
                d.error = Some(e);
                false
            }
        };
    }
    match d.edits(u, ru) {
        Ok(e) if e.is_empty() => {
            d.error = None;
            true
        }
        Ok(e) => match ed.apply_xlsx(e, "") {
            Ok(()) => {
                ed.status = Some(crate::tr_lang(ru, "type_dialog.typedial.type_changed", &[("name", d.name.trim())]));
                ed.undo_offer = ed.entry_since(pushes);
                let st = d.structure;
                *d = TypeDraft::load(&ed.model, d.fam, d.id, u);
                d.structure = st;
                flash(ed, d.fam, d.id);
                true
            }
            Err(e) => {
                d.error = Some(e);
                false
            }
        },
        Err(e) => {
            d.error = Some(e);
            false
        }
    }
}

/// Built-in material ids offered by the layer picker (names: i18n `mat.<id>`).
pub const MATERIALS: [&str; 12] = [
    "concrete",
    "masonry",
    "brick",
    "insulation",
    "plaster",
    "render",
    "gypsum",
    "glass",
    "wood",
    "steel",
    "membrane",
    "other",
];

/// Name of a material in the language of the interface; one of the user as typed.
pub(crate) fn material_word(id: &str) -> String {
    let key = format!("mat.{id}");
    Some(crate::tr(&key, &[])).filter(|s| *s != key).unwrap_or_else(|| id.to_owned())
}

/// Catalog key of the word for the form of a section.
pub(crate) fn section_key(s: &MemberShape) -> &'static str {
    match s {
        MemberShape::Rect { .. } => "sch.val.rect",
        MemberShape::Circle { .. } => "sch.val.round",
        MemberShape::I { .. } => "fam_params.sec_i",
        MemberShape::Channel { .. } => "fam_params.sec_channel",
        MemberShape::Angle { .. } => "fam_params.sec_angle",
        MemberShape::Tee { .. } => "fam_params.sec_tee",
        MemberShape::Tube { .. } => "fam_params.sec_tube",
        MemberShape::Pipe { .. } => "fam_params.sec_pipe",
        MemberShape::Poly(_) => "fam_params.sec_free",
    }
}

/// Localized material name; unknown (user) ids are shown as typed.
pub fn material_label(cat: &ddc_ui::Catalog, lang: ddc_ui::Lang, id: &str) -> String {
    let key = format!("mat.{id}");
    let s = cat.t_in(lang, &key);
    if s == key {
        id.to_owned()
    } else {
        s
    }
}

fn mat_color(th: &Theme, m: &str) -> egui::Color32 {
    let k = crate::section_view::mat_class(m);
    th.c(&format!("canvas.mat.{}", crate::ui_kit::MAT_CLASSES[k]))
}

/// Preview: cross-section of layers across the wall (thicknesses to scale).
fn preview(ui: &mut egui::Ui, th: &Theme, d: &TypeDraft, u: Units) {
    let (r, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 64.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, th.radius("sm"), th.c("canvas.paper"));
    let ts: Vec<f64> = d
        .layers
        .iter()
        .map(|l| parse_edit_length(&l.thickness, u).unwrap_or(0.0).max(0.0))
        .collect();
    let tot: f64 = ts.iter().sum();
    if tot <= 0.0 {
        return;
    }
    let inner = r.shrink2(egui::vec2(12.0, 10.0));
    let mut x = inner.left();
    for (l, t) in d.layers.iter().zip(&ts) {
        let w = (*t / tot) as f32 * inner.width();
        let band =
            egui::Rect::from_min_size(egui::pos2(x, inner.top()), egui::vec2(w, inner.height()));
        p.rect_filled(band, 0.0, mat_color(th, &l.material));
        p.rect_stroke(
            band,
            0.0,
            egui::Stroke::new(1.0, th.c("canvas.cut")),
            egui::StrokeKind::Inside,
        );
        x += w;
    }
}

fn caption(ui: &mut egui::Ui, th: &Theme, s: &str) {
    ui.label(
        RichText::new(s)
            .font(th.font(Role::Label))
            .color(th.c("text.secondary")),
    );
}

/// Longest type name shown in the window title.
const TITLE_NAME_MAX: usize = 40;

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
    t.push('\u{2026}');
    t
}

fn has_digit(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_digit())
}

/// Width of the shared key column: the widest key of the language, within the kit limits.
fn key_width(ui: &egui::Ui, th: &Theme, keys: &[(&str, Role)]) -> f32 {
    let w = keys
        .iter()
        .map(|(k, role)| {
            // measured only, never drawn: the placeholder colour
            let c = egui::Color32::PLACEHOLDER;
            ui.fonts(|f| f.layout_no_wrap((*k).to_owned(), th.font(*role), c).size().x)
        })
        .fold(0.0_f32, f32::max);
    // a little air so the widest key is never cut by rounding
    (w + 1.0).clamp(layout::PROP_KEY_MIN, layout::PROP_KEY_MAX)
}

/// Key cell of the shared grid: one line in a fixed width, full text on hover when cut.
fn key_cell(ui: &mut egui::Ui, th: &Theme, role: Role, text: &str, w: f32, turned: bool) {
    let color = if role == Role::Label {
        th.c("text.secondary")
    } else {
        ui.visuals().text_color()
    };
    let layout = match turned {
        true => egui::Layout::right_to_left(egui::Align::Center),
        false => egui::Layout::left_to_right(egui::Align::Center),
    };
    let r = ui.allocate_ui_with_layout(
        egui::vec2(w, th.d().control),
        layout,
        |ui| {
            ui.set_width(w);
            widgets::elided_label(ui, text, th.font(role), color);
        },
    );
    note_cell(ui, text, r.response.rect, 'k');
}

/// Read-only value in the editable fields' geometry: number right-aligned at the field's text
/// edge, muted unit after it (text without digits stays left). Returns the cell rect.
fn readonly_value(ui: &mut egui::Ui, th: &Theme, w: f32, value: &str, unit: &str) -> egui::Rect {
    let d = th.d();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, d.control), egui::Sense::hover());
    let muted = th.c("text.secondary");
    let color = ui.visuals().text_color();
    let mut right = rect.right() - d.pad_x;
    if !unit.is_empty() {
        let g = ui.painter().layout_no_wrap(unit.to_owned(), th.font(Role::Body), muted);
        let at = egui::pos2(right - g.size().x, rect.center().y - g.size().y / 2.0);
        right = at.x - space::XS;
        ui.painter().galley(at, g, muted);
    }
    let numeric = has_digit(value);
    let font = th.font(if numeric { Role::Numeric } else { Role::Body });
    let g = widgets::elide(ui, value, font, color, (right - rect.left() - d.pad_x).max(1.0));
    let x = if numeric { right - g.size().x } else { rect.left() + d.pad_x };
    ui.painter().galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    rect
}

/// Test hook: (key, rect, kind) of every cell drawn since the log was cleared. Kinds: k key,
/// h value header, d dropdown, t text field, e numeric field (right-aligned), r read-only
/// number, l read-only text.
#[cfg(test)]
pub(crate) type CellRow = (String, egui::Rect, char);

#[cfg(test)]
pub(crate) fn cell_log_id() -> egui::Id {
    egui::Id::new("ddc.td.cells")
}

#[cfg(test)]
fn note_cell(ui: &egui::Ui, key: &str, rect: egui::Rect, kind: char) {
    ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<CellRow>>(cell_log_id()).push((key.to_owned(), rect, kind))
    });
}

#[cfg(not(test))]
fn note_cell(_ui: &egui::Ui, _key: &str, _rect: egui::Rect, _kind: char) {}

/// Dialog window; `false` — close.
pub fn window(
    ctx: &egui::Context,
    th: &Theme,
    cat: &ddc_ui::Catalog,
    ru: bool,
    ed: &mut Editor,
    d: &mut TypeDraft,
) -> bool {
    let u = ed.tool.units;
    let mut keep = true;
    let mut open = true;
    let mut switch: Option<Target> = None;
    let mut close = false;
    let (mut ok, mut apply_now, mut dup) = (false, false, false);
    let (member, on, mut picked) = (d.fam == Fam::Member, d.id, None);
    let mut list = std::mem::take(&mut d.list);
    if member {
        list.refresh(ed);
    }
    let (mut all, mut loose, mut keep_editing) = (false, false, false);
    let impact = counted(ctx, ed, d, u);
    // OK writes what Apply writes, so it names the same count, and closes
    let ok_text = match impact.all {
        0 => "OK".to_owned(),
        n => crate::tr_lang(ru, "type_dialog.typedial.ok_n", &[("n", n.to_string().as_str())]),
    };
    // the full name stays in the Name field below; a long one must not widen the title bar
    let title = format!(
        "{} — {}: {}",
        crate::tr_str(ru, "type_dialog.typedial.type_properties"),
        d.fam.label(ru),
        shorten(&d.name, TITLE_NAME_MAX)
    );
    kit::Dialog::new("type_properties", title, kit::DialogSize::Wide)
        .open(&mut open)
        .show(ctx, |ui| {
            let mut fields = |ui: &mut egui::Ui| {
                let fam_items: Vec<&str> = FAMS.iter().map(|f| f.label(ru)).collect();
                let types = types_by_name(&ed.model, d.fam);
                let type_items: Vec<&str> = types.iter().map(|t| t.1.as_str()).collect();
                let vw = layout::PROP_VALUE * 2.0;
                let lu = crate::units::unit_label_in(u, crate::units::lang_of(ru));
                let rows = d.params(&ed.model, u, ru);
                let (l_fam, l_type, l_name) = (
                    crate::tr_str(ru, "type_dialog.typedial.family"),
                    crate::tr_str(ru, "type_dialog.panels.type"),
                    crate::tr_str(ru, "type_dialog.typedial.name"),
                );
                let (h_par, h_val) = (
                    crate::tr_str(ru, "type_dialog.typedial.h_param"),
                    crate::tr_str(ru, "type_dialog.typedial.h_value"),
                );
                let mut keys: Vec<(&str, Role)> =
                    [l_fam, l_type, l_name, h_par].into_iter().map(|k| (k, Role::Label)).collect();
                keys.extend(rows.iter().map(|p| (p.name.as_str(), Role::Body)));
                let kw = key_width(ui, th, &keys);
                // one grid for the head and the parameters: keys, values and the Duplicate button
                // each keep one column, so every row starts and ends at the same x
                // a form: read right to left its cells run button, value, name
                let turned = ui.layout().prefer_right_to_left();
                let lead = |ui: &mut egui::Ui, role: Role, text: &str| {
                    if turned {
                        ui.allocate_space(egui::Vec2::ZERO);
                    } else {
                        key_cell(ui, th, role, text, kw, false);
                    }
                };
                let tail = |ui: &mut egui::Ui, role: Role, text: &str| {
                    if turned {
                        key_cell(ui, th, role, text, kw, true);
                    }
                };
                egui::Grid::new("c.td.grid")
                    .num_columns(3)
                    .min_col_width(0.0)
                    .min_row_height(th.d().control)
                    .spacing([space::MD, space::SM])
                    .show_sided(ui, "c.td.grid", |ui| {
                        lead(ui, Role::Label, l_fam);
                        let mut fi = FAMS.iter().position(|f| *f == d.fam).unwrap_or(0);
                        let r = ddc_ui::widgets::field::in_row_named(l_fam, || widgets::dropdown(ui, th, "c.td.fam", &mut fi, &fam_items, Some(vw)));
                        note_cell(ui, l_fam, r.rect, 'd');
                        if r.changed() {
                            switch = Some(Target::Type(FAMS[fi], -1));
                        }
                        tail(ui, Role::Label, l_fam);
                        ui.end_row();
                        let hook = crate::tr_str(ru, "type_dialog.typedial.systems_are_created_in");
                        let en = d.editable() && d.fam != Fam::Mep;
                        let mut duplicate = |ui: &mut egui::Ui| {
                            let r = ui
                                .add_enabled_ui(en, |ui| {
                                    widgets::Button::secondary(crate::tr_str(ru, "type_dialog.typedial.duplicate"))
                                        .show(ui, th)
                                })
                                .inner;
                            if r.why_hover(hook).clicked() {
                                dup = true;
                            }
                        };
                        if turned {
                            duplicate(ui);
                        } else {
                            key_cell(ui, th, Role::Label, l_type, kw, false);
                        }
                        let mut ti = types.iter().position(|t| t.0 == d.id).unwrap_or(0);
                        let r = ddc_ui::widgets::field::in_row_named(l_type, || widgets::dropdown(ui, th, "c.td.type", &mut ti, &type_items, Some(vw)));
                        note_cell(ui, l_type, r.rect, 'd');
                        if r.changed() {
                            switch = Some(Target::Type(d.fam, types[ti].0));
                        }
                        if turned {
                            key_cell(ui, th, Role::Label, l_type, kw, true);
                        } else {
                            duplicate(ui);
                        }
                        ui.end_row();
                        lead(ui, Role::Label, l_name);
                        let out = crate::off_why::gate(ui, d.editable(), "locked", |ui| {
                                widgets::TextField::new(&mut d.name)
                                    .id_salt("c.td.name")
                                    .width(vw)
                                    .labelled_by(egui::Id::new("c.td.name.lbl"), l_name)
                                    .show(ui, th)
                            })
                            .inner;
                        note_cell(ui, l_name, out.rect, 't');
                        tail(ui, Role::Label, l_name);
                        ui.end_row();
                        // a grid cannot advance its cursor: the gap is a cell of its own
                        ui.allocate_space(egui::vec2(0.0, space::XS));
                        ui.end_row();
                        lead(ui, Role::Label, h_par);
                        let (hr, _) = ui.allocate_exact_size(
                            egui::vec2(vw, th.d().control),
                            egui::Sense::hover(),
                        );
                        let hg = widgets::elide(
                            ui,
                            h_val,
                            th.font(Role::Label),
                            th.c("text.secondary"),
                            vw - 2.0 * th.d().pad_x,
                        );
                        let at = egui::pos2(
                            hr.right() - th.d().pad_x - hg.size().x,
                            hr.center().y - hg.size().y / 2.0,
                        );
                        ui.painter().galley(at, hg, th.c("text.secondary"));
                        note_cell(ui, h_val, hr, 'h');
                        tail(ui, Role::Label, h_par);
                        ui.end_row();
                        for (row, p) in rows.into_iter().enumerate() {
                            lead(ui, Role::Body, &p.name);
                            match d.val_index(row) {
                                Some(i) => {
                                    let problem = d.val_problem(i, ru);
                                    // member material is plain text; the rest are lengths or sizes
                                    let text = d.fam == Fam::Member && i == 0;
                                    let unit = if text {
                                        ""
                                    } else if d.fam == Fam::Member {
                                        lu
                                    } else {
                                        p.unit.as_str()
                                    };
                                    crate::ui_kit::column(ui, |ui| {
                                        ui.set_max_width(vw);
                                        let mut f = widgets::TextField::new(&mut d.vals[i])
                                            .id_salt(("c.td.val", i))
                                            .width(vw)
                                            .unit(unit)
                                            .error(problem.is_some())
                                            .labelled_by(egui::Id::new(("c.td.val.lbl", i)), &p.name);
                                        if !text {
                                            f = f.right_aligned();
                                        }
                                        let out = f.show(ui, th);
                                        note_cell(ui, &p.name, out.rect, if text { 't' } else { 'e' });
                                        if let Some(msg) = &problem {
                                            problem_note(ui, th, msg);
                                        }
                                    });
                                }
                                None => {
                                    let (n, un) = match kit::split_unit(&p.value) {
                                        (n, un) if p.unit.is_empty() && !un.is_empty() => (n, un),
                                        _ => (p.value.as_str(), p.unit.as_str()),
                                    };
                                    let r = readonly_value(ui, th, vw, n, un);
                                    note_cell(ui, &p.name, r, if has_digit(n) { 'r' } else { 'l' });
                                }
                            }
                            tail(ui, Role::Body, &p.name);
                            ui.end_row();
                        }
                    });
                if d.fam.layered() {
                    ui.add_space(space::SM);
                    let mut open_s = d.structure;
                    widgets::section_header(ui, th, crate::tr_str(ru, "type_dialog.typedial.structure"), &mut open_s);
                    d.structure = open_s;
                    if d.structure {
                        let extra = crate::view_gfx_ui::project_materials(ed);
                        structure(ui, th, cat, d, ru, &extra, u);
                        layer_draft::note(ui, th, ru, Slot::Dialog);
                    }
                    ui.add_space(space::SM);
                    caption(ui, th, crate::tr_str(ru, "type_dialog.typedial.preview"));
                    preview(ui, th, d, u);
                }
            };
            // the sections of the project beside the fields, as in the window of the layers
            if member && ui.available_width() >= LIST_W + layout::PROP_VALUE * 4.5 {
                let (h, side) = (layout::DIALOG_WIDE_H * 0.6, kit::text_side(ui));
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(egui::vec2(LIST_W, h), egui::Layout::top_down(side), |ui| {
                        ui.set_min_size(egui::vec2(LIST_W, h));
                        picked = type_list(ui, th, ru, &ed.model, &list.types, &mut list.query, &mut list.reveal, on);
                    });
                    ui.separator();
                    let w = ui.available_width();
                    ui.allocate_ui_with_layout(egui::vec2(w, h), egui::Layout::top_down(side), |ui| {
                        ui.set_width(w);
                        fields(ui);
                    });
                });
            } else {
                fields(ui);
            }
            if let Some(e) = &d.error {
                kit::error_note(ui, e);
            }
            if d.ask_pinned.is_some() && impact.pinned > 0 {
                ui.label(crate::tr_lang(ru, "fam_params.pinned", &[("n", &impact.pinned.to_string())]));
                ui.horizontal_wrapped(|ui| {
                    let mut choice = |ui: &mut egui::Ui, key: &'static str| {
                        widgets::Button::secondary(crate::tr_str(ru, key)).show(ui, th).clicked()
                    };
                    all = choice(ui, "fam_params.pinned_all");
                    if d.fam != Fam::Mep && !impact.loose.is_empty() {
                        loose = choice(ui, "fam_params.pinned_skip");
                    }
                    keep_editing = choice(ui, "pe.keep");
                });
            }
            kit::dialog_footer(ui, |ui| {
                ok = kit::primary_action_table(ui, ok_text.as_str(), None);
                if kit::cancel_button(ui, crate::tr_str(ru, "type_dialog.typedial.cancel")).clicked() {
                    close = true;
                }
                let r = ui
                    .add_enabled_ui(d.editable(), |ui| {
                        // the count stands on the button before anything changes
                        let label = if impact.all > 0 {
                            crate::tr_lang(ru, "pe.apply_n", &[("n", &impact.all.to_string())])
                        } else {
                            crate::tr_str(ru, "type_dialog.typedial.apply").to_string()
                        };
                        widgets::Button::secondary(&label).show(ui, th)
                    })
                    .inner;
                apply_now = r
                    .why_hover(crate::tr_str(ru, "type_dialog.typedial.this_type_cannot_be"))
                    .clicked();
            });
        });
    d.list = list;
    if let Some(id) = picked.filter(|id| *id != on) {
        switch = Some(Target::Type(d.fam, id));
    }
    if !open {
        close = true;
    }
    if ok || apply_now {
        let done = apply(ed, d, ru);
        if ok && done {
            keep = false;
        }
        if ok && !done {
            d.ask_pinned = d.ask_pinned.map(|_| true);
        }
    }
    if keep_editing || impact.pinned == 0 {
        d.ask_pinned = d.ask_pinned.filter(|_| ok || apply_now);
    }
    if keep_editing || impact.pinned == 0 {
        d.after = None;
    }
    if all || loose {
        let then_close = d.ask_pinned.take() == Some(true);
        // the draft is reloaded by the apply
        let after = d.after.take();
        let done = if all {
            d.pinned_ok = true;
            apply(ed, d, ru)
        } else {
            apply_loose(ed, d, ru)
        };
        if done && then_close {
            keep = false;
        }
        if done {
            switch = after.or(switch);
        }
    }
    if dup {
        // made in `leave`: unsaved edits are settled before the model gets the copy
        switch = Some(Target::Copy);
    }
    if switch.is_none() {
        if let Some((f, id)) = d.want.take() {
            switch = Some(Target::Type(f, id));
        }
    }
    if close && keep {
        switch = Some(Target::Close);
    }
    if !keep {
        set_pending(ctx, None);
        return false;
    }
    // an open question keeps being asked until it is answered
    if let Some(t) = switch.or_else(|| pending(ctx)) {
        keep = leave(ctx, th, ru, ed, d, t, u);
    }
    // the views were drawn before this window
    if keep && outline(ed, d, u) {
        ctx.request_repaint();
    }
    keep
}

/// [`TypeDraft::impact`], counted once per edit: every element of the type is asked for its pin.
fn counted(ctx: &egui::Context, ed: &Editor, d: &TypeDraft, u: Units) -> Arc<Impact> {
    type Key = (i64, &'static str, bool, Vec<bool>, (u64, u64));
    let changed = d.vals.iter().zip(&d.porig).map(|(a, b)| a != b).collect();
    let key: Key = (d.id, d.fam.label(false), d.shapes(u), changed, ed.cache_key());
    let at = egui::Id::new("ddc.type_dialog.impact");
    if let Some(x) = ctx.data(|c| c.get_temp::<(Key, Arc<Impact>)>(at)).filter(|x| x.0 == key) {
        return x.1;
    }
    let x = Arc::new(d.impact(&ed.model, u));
    ctx.data_mut(|c| c.insert_temp(at, (key, x.clone())));
    x
}

/// Outlines the unsaved layers over the model; true when the picture changed.
fn outline(ed: &Editor, d: &TypeDraft, u: Units) -> bool {
    let new: Option<Vec<f64>> =
        d.layers.iter().map(|l| parse_edit_length(&l.thickness, u).filter(|t| *t > 0.0)).collect();
    // the loaded texts are rounded
    let same = |a: &[f64]| a.len() == d.orig.len() && a.iter().zip(&d.orig).all(|(a, b)| (a - b.1).abs() < 5e-4);
    let Some(thick) = new.filter(|t| d.fam.layered() && !t.is_empty() && !same(t)) else {
        return layer_draft::clear(Slot::Dialog);
    };
    match d.fam {
        // this window leaves the offsets of placed walls as they are
        Fam::Wall => layer_draft::walls(ed, Slot::Dialog, d.id, &thick, 0, |off| off),
        Fam::Slab => layer_draft::slabs(ed, Slot::Dialog, d.id, &thick),
        _ => false,
    }
}

fn pending_id() -> egui::Id {
    egui::Id::new("ddc.ux48a.pending")
}

fn pending(ctx: &egui::Context) -> Option<Target> {
    ctx.data(|d| d.get_temp::<Target>(pending_id()))
}

fn set_pending(ctx: &egui::Context, t: Option<Target>) {
    ctx.data_mut(|d| {
        match t {
            Some(t) => d.insert_temp(pending_id(), t),
            None => {
                d.remove::<Target>(pending_id());
            }
        };
    });
}

/// Moves to `t` (another type, or closing). Unsaved edits are never dropped silently: the
/// question is asked first and the draft stays as it is until it is answered. Returns `keep`.
fn leave(
    ctx: &egui::Context,
    _th: &Theme,
    ru: bool,
    ed: &mut Editor,
    d: &mut TypeDraft,
    t: Target,
    u: Units,
) -> bool {
    // Esc that opened the question must not answer it in the same frame
    let asked_before = pending(ctx).is_some();
    let dirty = d.dirty(&ed.model);
    let choice = if dirty {
        ask(ctx, ru, d, asked_before)
    } else {
        None
    };
    let go = match decide_switch(dirty, choice) {
        Switch::Now | Switch::DiscardThenGo => true,
        Switch::ApplyThenGo => {
            let done = apply(ed, d, ru);
            if !done && d.ask_pinned.is_some() {
                d.after = Some(t);
            }
            done
        }
        Switch::Ask => {
            set_pending(ctx, Some(t));
            return true;
        }
        Switch::Stay => false,
    };
    set_pending(ctx, None);
    if !go {
        return true;
    }
    match t {
        Target::Close => false,
        Target::Copy => {
            if let Some(id) = duplicate(ed, d, ru) {
                let f = d.fam;
                d.turn_to(TypeDraft::load(&ed.model, f, id, u));
                d.structure = f.layered();
            }
            true
        }
        Target::Type(f, id) => {
            d.turn_to(if id < 0 { TypeDraft::first(&ed.model, f, u) } else { TypeDraft::load(&ed.model, f, id, u) });
            d.structure = f.layered();
            true
        }
    }
}

/// The "Unsaved changes" question; Esc is Cancel. None while unanswered.
fn ask(ctx: &egui::Context, ru: bool, d: &TypeDraft, esc_cancels: bool) -> Option<Choice> {
    crate::unsaved::ask(
        ctx,
        ru,
        "type_layers.unsaved",
        d.name.trim(),
        &crate::tr_str(ru, "type_layers.unsaved.body"),
        &crate::tr_str(ru, "type_dialog.typedial.apply"),
        esc_cancels,
    )
}

fn problem_note(ui: &mut egui::Ui, th: &Theme, s: &str) {
    ui.label(
        RichText::new(s)
            .font(th.font(Role::Caption))
            .color(ui.visuals().error_fg_color),
    );
}

/// Copy of the current type with the first free name "<name> 2", "<name> 3"…; returns the copy's id.
pub fn duplicate(ed: &mut Editor, d: &mut TypeDraft, ru: bool) -> Option<i64> {
    let kind = match d.fam {
        Fam::Wall => ddc_model::TypeKind::Wall,
        Fam::Slab => ddc_model::TypeKind::Slab,
        Fam::Member => ddc_model::TypeKind::Member,
        Fam::Mep => return None,
    };
    let taken: Vec<String> = types_of(&ed.model, d.fam)
        .into_iter()
        .map(|t| t.1)
        .collect();
    let base = d.orig_name.clone();
    let name = (2..)
        .map(|k| format!("{base} {k}"))
        .find(|n| !taken.contains(n))?;
    let (id, nm) = (d.id, name.clone());
    // the same path as the AI tool `edit_type`
    let t = crate::elem::type_edit::Target::Type(ddc_model::TypeRef::new(kind, id));
    let te = crate::elem::type_edit::TypeEdit { duplicate_as: Some(nm), ..Default::default() };
    let f = OpFn(Arc::new(move |m: &mut Model| {
        let c = crate::elem::type_edit::check(m, t, &te).map_err(ddc_model::Error::Invalid)?;
        crate::elem::type_edit::apply(m, &c).map(|_| ())
    }));
    match ed.run_op(f) {
        Ok(()) => {
            ed.status = Some(crate::tr_lang(ru, "type_dialog.typedial.type_created", &[("name", name.as_str())]));
            types_of(&ed.model, d.fam)
                .into_iter()
                .find(|t| t.1 == name)
                .map(|t| t.0)
        }
        Err(e) => {
            d.error = Some(crate::said(&e));
            None
        }
    }
}

/// Width of everything in the layer table but the material list: number, function, swatch,
/// thickness, the four row buttons and the gaps.
fn fixed_w(
    ui: &egui::Ui,
    th: &Theme,
    ru: bool,
    n: usize,
    functions: &[&str],
    unit: &str,
) -> f32 {
    let width = |s: &str, font| ui.painter().layout_no_wrap(s.to_owned(), font, th.sem().text_primary).size().x;
    let head = |key| width(crate::tr_str(ru, key), th.font(Role::Caption));
    let body = |s: &str| width(s, egui::TextStyle::Body.resolve(ui.style()));
    let num = head("type_dialog.typedial.h_num").max(body(&n.to_string()));
    let function = functions.iter().map(|f| body(f)).fold(head("type_dialog.typedial.h_function"), f32::max);
    let gap = ui.spacing().item_spacing.x;
    let thick = head("type_dialog.typedial.h_thickness").max(layout::PROP_VALUE + gap + body(unit));
    let buttons = 4.0 * (th.d().control + 4.0) + 3.0 * gap;
    num + function + space::MD + gap + thick + buttons + 4.0 * space::MD
}

fn structure(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &ddc_ui::Catalog,
    d: &mut TypeDraft,
    ru: bool,
    extra: &[String],
    u: Units,
) {
    let edit = d.editable();
    let mut mv: Option<(usize, bool)> = None;
    let mut ins: Option<usize> = None;
    let mut del: Option<usize> = None;
    let n = d.layers.len();
    let problems: Vec<Option<String>> = (0..n).map(|i| d.layer_problem(i, ru)).collect();
    let cur: Vec<(String, f64)> = d
        .layers
        .iter()
        .map(|l| (l.material.clone(), parse_edit_length(&l.thickness, u).unwrap_or(0.0)))
        .collect();
    let lu = crate::units::unit_label_in(u, crate::units::lang_of(ru));
    let avail = ui.available_width();
    // what the estimate of the other columns missed last pass comes off the material column
    let over_id = egui::Id::new("c.td.layers.over");
    let over = ui.ctx().data(|m| m.get_temp::<f32>(over_id)).unwrap_or(0.0);
    let frame = egui::Frame::new()
        .fill(th.c("bg.sunken"))
        .corner_radius(th.radius("md"))
        .inner_margin(egui::Margin::same(space::SM as i8))
        .show(ui, |ui| {
            ui.set_min_width(avail - 2.0 * space::SM);
            // every cell of a row centres in one line of this height, from the row's top: a
            // second line (free-text material, a problem) pushes nothing off it
            let row_h = ui.spacing().interact_size.y.max(th.d().control + 4.0);
            let line = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
                crate::ui_kit::column(ui, |ui| {
                    let (size, centre) = (egui::vec2(0.0, row_h), egui::Layout::left_to_right(egui::Align::Center));
                    ui.allocate_ui_with_layout(size, centre, |ui| add(ui));
                });
            };
            let functions: Vec<&str> = (0..n).map(|i| layer_function(&cur, i, ru)).collect();
            // the material column takes what the other columns leave, never under 170 px
            let mat_w = (ui.available_width() - fixed_w(ui, th, ru, n, &functions, lu) - over).max(170.0);
            let lang = crate::flag_lang(ru);
            egui::Grid::new("c.td.layers")
                .num_columns(5)
                .spacing([space::MD, space::XS])
                .show_sided(ui, "c.td.layers", |ui| {
                    for h in [
                        crate::tr_str(ru, "type_dialog.typedial.h_num"),
                        crate::tr_str(ru, "type_dialog.typedial.h_function"),
                        crate::tr_str(ru, "type_dialog.typedial.h_material"),
                        crate::tr_str(ru, "type_dialog.typedial.h_thickness"),
                        "",
                    ] {
                        caption(ui, th, h);
                    }
                    ui.end_row();
                    for (i, l) in d.layers.iter_mut().enumerate() {
                        line(ui, &mut |ui| {
                            ui.label(format!("{}", i + 1));
                        });
                        line(ui, &mut |ui| {
                            ui.label(functions[i]);
                        });
                        crate::ui_kit::column(ui, |ui| {
                            let mut ids: Vec<String> =
                                MATERIALS.iter().map(|m| (*m).to_owned()).collect();
                            for m in extra {
                                if !ids.contains(m) {
                                    ids.push(m.clone());
                                }
                            }
                            let labels: Vec<String> =
                                ids.iter().map(|m| material_label(cat, lang, m)).collect();
                            let other = cat.t("td.mat.custom");
                            let mut items: Vec<&str> = labels.iter().map(String::as_str).collect();
                            items.push(other.as_str());
                            let other_ix = ids.len();
                            // free-text material: chosen with "Other", or any id the list lacks
                            let flag = egui::Id::new(("c.td.mat.custom", i));
                            let custom = ui.data(|dd| dd.get_temp::<bool>(flag)).unwrap_or(false)
                                || !ids.contains(&l.material);
                            let mut sel = if custom {
                                other_ix
                            } else {
                                ids.iter().position(|m| *m == l.material).unwrap_or(0)
                            };
                            line(ui, &mut |ui| {
                                let (sw, _) = ui.allocate_exact_size(
                                    egui::vec2(space::MD, space::MD),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(
                                    sw,
                                    ddc_ui::theme::radius::SM,
                                    mat_color(th, &l.material),
                                );
                                let r = crate::off_why::gate(ui, edit, "locked", |ui| {
                                        ddc_ui::widgets::field::in_row_named(&crate::tr("wall_type.wt.h_material", &[]), || widgets::dropdown(
                                            ui,
                                            th,
                                            ("c.td.mat", i),
                                            &mut sel,
                                            &items,
                                            Some(mat_w),
                                        ))
                                    })
                                    .inner;
                                if r.changed() {
                                    let to_custom = sel == other_ix;
                                    ui.data_mut(|dd| dd.insert_temp(flag, to_custom));
                                    if let Some(id) = ids.get(sel) {
                                        l.material = id.clone();
                                    }
                                }
                            });
                            if custom {
                                crate::off_why::gate(ui, edit, "locked", |ui| {
                                    widgets::TextField::new(&mut l.material)
                                        .id_salt(("c.td.mat.text", i))
                                        .width(mat_w)
                                        .labelled_by(
                                            egui::Id::new(("c.td.mat.lbl", i)),
                                            crate::tr_str(ru, "type_dialog.typedial.h_material"),
                                        )
                                        .show(ui, th);
                                });
                            }
                        });
                        crate::ui_kit::column(ui, |ui| {
                            line(ui, &mut |ui| {
                                crate::off_why::gate(ui, edit, "locked", |ui| {
                                    widgets::TextField::new(&mut l.thickness)
                                        .id_salt(("c.td.th", i))
                                        .width(layout::PROP_VALUE)
                                        .unit(lu)
                                        .right_aligned()
                                        .error(problems[i].is_some())
                                        .labelled_by(
                                            egui::Id::new(("c.td.th.lbl", i)),
                                            crate::tr_str(ru, "type_dialog.typedial.h_thickness"),
                                        )
                                        .show(ui, th);
                                });
                            });
                            if let Some(msg) = &problems[i] {
                                problem_note(ui, th, msg);
                            }
                        });
                        line(ui, &mut |ui| {
                            if widgets::glyph_button(ui, "move-up", edit && i > 0, &cat.t("rebar_list.move_up"))
                                .why_off(if edit { "end" } else { "locked" })
                                .clicked()
                            {
                                mv = Some((i, true));
                            }
                            if widgets::glyph_button(ui, "move-down", edit && i + 1 < n, &cat.t("rebar_list.move_down"))
                                .why_off(if edit { "end" } else { "locked" })
                                .clicked()
                            {
                                mv = Some((i, false));
                            }
                            let can_ins = edit && n < MAX_LAYERS;
                            if widgets::glyph_button(ui, "plus", can_ins, &cat.t("type_layers.layer.insert"))
                                .clicked()
                            {
                                ins = Some(i);
                            }
                            let del_tip = if n > 1 {
                                cat.t("type_layers.layer.delete")
                            } else {
                                cat.t("type_layers.layer.delete_last")
                            };
                            if widgets::glyph_button(ui, "delete", edit && n > 1, &del_tip).clicked() {
                                del = Some(i);
                            }
                        });
                        ui.end_row();
                    }
                });
            if !edit {
                ui.label(
                    RichText::new(crate::tr_str(ru, "type_dialog.typedial.layers_of_this_family"))
                    .font(th.font(Role::Caption))
                    .color(th.c("text.secondary")),
                );
            }
        });
    let excess = frame.response.rect.width() - avail;
    if excess > 0.5 {
        ui.ctx().data_mut(|m| m.insert_temp(over_id, over + excess));
    }
    if let Some((i, up)) = mv {
        d.move_layer(i, up);
    }
    if let Some(i) = ins {
        d.insert_layer(i);
    }
    if let Some(i) = del {
        d.delete_layer(i);
    }
}

/// Type shown by `layout_probe`.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Case {
    Wall,
    WallLong,
    Member,
    MemberLong,
}

/// The dialog drawn headless in an explicit language: the layout probe and the cells of the
/// last frame.
#[cfg(test)]
pub(crate) fn layout_probe(ru: bool, case: Case) -> (crate::layout_contract::Probe, Vec<CellRow>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let u = ed.tool.units;
    let long = matches!(case, Case::WallLong | Case::MemberLong);
    let name = if long { "Long type name ".repeat(8) } else { "Type A".to_owned() };
    let (fam, id) = match case {
        Case::Wall | Case::WallLong => {
            let lay = LayerSpec { material: "Brick".into(), thickness: 0.2 };
            (Fam::Wall, ed.model.add_wall_type(&name, &[lay]).unwrap())
        }
        Case::Member | Case::MemberLong => {
            let shape = MemberShape::Rect { b: 0.4, h: 0.4 };
            (Fam::Member, ed.model.add_member_type(&name, &shape, "Concrete").unwrap())
        }
    };
    let mut d = TypeDraft::load(&ed.model, fam, id, u);
    let th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
    let cat = ddc_ui::Catalog::new(crate::flag_lang(ru));
    let mut cells = Vec::new();
    let p = crate::layout_contract::probe("type_properties", |ctx| {
        ctx.data_mut(|m| m.remove::<Vec<CellRow>>(cell_log_id()));
        window(ctx, &th, &cat, ru, &mut ed, &mut d);
        cells = ctx.data(|m| m.get_temp::<Vec<CellRow>>(cell_log_id())).unwrap_or_default();
    });
    (p, cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_mep_system_is_stored_as_one_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let id = ed.model.add_mep_system("Supply", ddc_model::SystemKind::parse("supply_air").unwrap()).unwrap();
        let mut d = TypeDraft::load(&ed.model, Fam::Mep, id, ed.tool.units);
        d.name = "Supply east".into();
        assert!(apply(&mut ed, &mut d, false), "{:?}", d.error);
        assert_eq!(ed.model.mep_systems().unwrap()[0].name, "Supply east");
        assert!(!d.dirty(&ed.model));
        ed.undo();
        assert_eq!(ed.model.mep_systems().unwrap()[0].name, "Supply");
    }

    fn ed() -> Editor {
        Editor::new_in_memory().unwrap()
    }

    const CASES: [Case; 4] = [Case::Wall, Case::WallLong, Case::Member, Case::MemberLong];

    fn of(cells: &[CellRow], kind: char) -> Vec<&CellRow> {
        cells.iter().filter(|c| c.2 == kind).collect()
    }

    #[test]
    fn keys_and_values_share_one_grid_in_both_languages() {
        for ru in [false, true] {
            for case in CASES {
                let (_, cells) = layout_probe(ru, case);
                let tag = format!("{case:?} ru={ru}");
                let keys = of(&cells, 'k');
                assert!(keys.len() >= 6, "{tag}: {} key cells", keys.len());
                let (kl, kr) = (keys[0].1.left(), keys[0].1.right());
                for k in &keys {
                    assert!((k.1.left() - kl).abs() < 0.5, "{tag}: key {:?} left", k.0);
                    assert!((k.1.right() - kr).abs() < 0.5, "{tag}: key {:?} width", k.0);
                }
                // every value cell (dropdown, field, read-only, header) has one left and right x
                let vals: Vec<&CellRow> = cells.iter().filter(|c| c.2 != 'k').collect();
                assert!(vals.len() >= 6, "{tag}: {} value cells", vals.len());
                let (vl, vr) = (vals[0].1.left(), vals[0].1.right());
                for v in &vals {
                    assert!((v.1.left() - vl).abs() < 0.5, "{tag}: value {:?} left {} vs {vl}", v.0, v.1.left());
                    assert!((v.1.right() - vr).abs() < 0.5, "{tag}: value {:?} right {} vs {vr}", v.0, v.1.right());
                }
                assert!(vl > kr, "{tag}: values start right of the keys");
            }
        }
    }

    #[test]
    fn a_click_in_the_list_of_sections_opens_that_section() {
        let mut ed = ed();
        let shape = MemberShape::Rect { b: 0.3, h: 0.6 };
        let a = ed.model.add_member_type("Aaa 300", &shape, "Concrete").unwrap();
        let b = ed.model.add_member_type("Aaa 400", &shape, "Concrete").unwrap();
        let u = ed.tool.units;
        let mut d = TypeDraft::load(&ed.model, Fam::Member, a, u);
        let mut th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut pass = |d: &mut TypeDraft, events: Vec<egui::Event>| {
            let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
            let raw = egui::RawInput { screen_rect: Some(area), events, ..Default::default() };
            let _ = ctx.run(raw, |ctx| {
                let _ = th.apply(ctx);
                window(ctx, &th, &cat, false, &mut ed, d);
            });
        };
        for _ in 0..4 {
            pass(&mut d, vec![]);
        }
        let row = super::super::wall_type_editor::row_id(b).with("member");
        let pos = ctx.read_response(row).expect("the row is drawn").rect.center();
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![press(true)], vec![press(false)], vec![]] {
            pass(&mut d, events);
        }
        assert_eq!((d.id, d.name.as_str()), (b, "Aaa 400"));
        assert!(!d.list.types.is_empty() && !d.list.reveal, "the list stays where it was");
    }

    #[test]
    fn numbers_are_right_aligned_and_text_is_not() {
        for ru in [false, true] {
            let (_, wall) = layout_probe(ru, Case::Wall);
            assert!(!of(&wall, 'r').is_empty(), "wall: read-only numbers");
            assert!(of(&wall, 'e').is_empty(), "wall has no editable numbers");
            let (_, member) = layout_probe(ru, Case::Member);
            // section (text) read-only, material (text) editable, b and h numeric
            assert_eq!(of(&member, 'l').len(), 1, "member: read-only text");
            assert_eq!(of(&member, 't').len(), 2, "member: name and material are text fields");
            assert!(of(&member, 'e').len() >= 2, "member: b and h are right-aligned fields");
        }
    }

    #[test]
    fn long_names_keep_the_window_and_footer_inside() {
        for ru in [false, true] {
            for case in [Case::WallLong, Case::MemberLong] {
                let (p, cells) = layout_probe(ru, case);
                crate::layout_contract::assert_contract(&format!("{case:?} ru={ru}"), &p, false);
                let win = p.inner.expect("window drawn");
                assert!(
                    win.width() <= layout::DIALOG_WIDE + 40.0,
                    "{case:?}: a long name widened the window to {}",
                    win.width()
                );
                let title = shorten(&"Long type name ".repeat(8), TITLE_NAME_MAX);
                assert_eq!(title.chars().count(), TITLE_NAME_MAX);
                assert!(title.ends_with('\u{2026}'));
                assert!(cells.iter().all(|c| c.1.right() <= win.right() + 0.5), "{case:?}: cell past the window");
            }
        }
    }

    #[test]
    fn short_name_is_not_cut() {
        assert_eq!(shorten("Type A", TITLE_NAME_MAX), "Type A");
    }

    #[test]
    fn dialog_source_has_no_literal_size() {
        let src = include_str!("type_dialog.rs");
        let body = &src[..src.find("#[cfg(test)]\nmod tests").unwrap()];
        for bad in [".size([", ".min_size(["] {
            assert!(!body.contains(bad), "type dialog sets {bad}..: use DialogSize");
        }
        assert!(body.contains("DialogSize::Wide"));
    }

    #[test]
    fn duplicate_with_unsaved_edits_asks_before_copying() {
        fn text_at(s: &egui::Shape, want: &str) -> Option<egui::Rect> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == want => Some(t.visual_bounding_rect()),
                egui::Shape::Vec(v) => v.iter().find_map(|s| text_at(s, want)),
                _ => None,
            }
        }
        let mut e = ed();
        let u = e.tool.units;
        let id = types_of(&e.model, Fam::Wall)[0].0;
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        d.name = "Unsaved name".into();
        let before = types_of(&e.model, Fam::Wall).len();
        let th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let cat = ddc_ui::Catalog::new(crate::flag_lang(false));
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut frame = |events: Vec<egui::Event>, e: &mut Editor, d: &mut TypeDraft| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0));
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            ctx.run(input, |ctx| {
                window(ctx, &th, &cat, false, e, d);
            })
        };
        for _ in 0..3 {
            frame(vec![], &mut e, &mut d);
        }
        let out = frame(vec![], &mut e, &mut d);
        let label = crate::tr_str(false, "type_dialog.typedial.duplicate");
        let at = out.shapes.iter().find_map(|c| text_at(&c.shape, label)).expect("Duplicate button").center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(at)], &mut e, &mut d);
        frame(vec![button(true)], &mut e, &mut d);
        frame(vec![button(false)], &mut e, &mut d);
        frame(vec![], &mut e, &mut d);
        assert_eq!(types_of(&e.model, Fam::Wall).len(), before, "a copy was made before the question was answered");
        assert_eq!(d.name, "Unsaved name");
        assert_eq!(pending(&ctx), Some(Target::Copy));
    }

    #[test]
    fn both_buttons_say_how_many_elements() {
        fn has(s: &egui::Shape, want: &str) -> bool {
            match s {
                egui::Shape::Text(t) => t.galley.text() == want,
                egui::Shape::Vec(v) => v.iter().any(|s| has(s, want)),
                _ => false,
            }
        }
        crate::with_test_locale(ddc_ui::i18n::Lang::En, || {
            let mut e = ed();
            let u = e.tool.units;
            crate::modify_tools::tests::walls(&mut e, &[((0.0, 0.0), (4.0, 0.0))]);
            let id: i64 = e.model.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
            let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
            let th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
            let cat = ddc_ui::Catalog::new(ddc_ui::i18n::Lang::En);
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            d.layers[0].thickness = edit_length(0.5, u);
            let mut out = None;
            for _ in 0..4 {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0));
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                out = Some(ctx.run(input, |ctx| {
                    window(ctx, &th, &cat, false, &mut e, &mut d);
                }));
            }
            let shapes = out.unwrap().shapes;
            for want in ["OK (elements: 1)", "Apply (elements: 1)"] {
                assert!(shapes.iter().any(|c| has(&c.shape, want)), "no button {want:?}");
            }
        });
    }

    #[test]
    fn tests_use_the_kit_for_units() {
        assert_eq!(kit::split_unit("380 mm"), ("380", "mm"));
    }

    #[test]
    fn a_pinned_wall_is_asked_about_and_left_with_its_type_by_the_button() {
        use egui::{Event, Modifiers, PointerButton};
        crate::set_ui_lang(ddc_ui::i18n::Lang::En);
        let mut e = ed();
        let u = e.tool.units;
        let wt = types_of(&e.model, Fam::Wall)[0].0;
        let level = e.level;
        let walls: Vec<i64> = [0.0, 3.0, 6.0]
            .into_iter()
            .map(|y| {
                let w = ddc_model::WallSpec { a: (0.0, y), b: (4.0, y), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
                e.model.add_wall(&w).unwrap()
            })
            .collect();
        e.model.pin(&[("wall", walls[0])]).unwrap();
        let mut d = TypeDraft::load(&e.model, Fam::Wall, wt, u);
        d.layers[0].thickness = edit_length(0.5, u);
        let cat = ddc_ui::Catalog::new(crate::flag_lang(false));
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let kept = std::cell::Cell::new(true);
        let mut frame = |e: &mut Editor, d: &mut TypeDraft, events: Vec<Event>| {
            let theme = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
            let id = egui::Id::new("type_properties");
            crate::layout_contract::pass_on(&ctx, &mut th, id, (1366.0, 900.0), events, &mut |ctx: &egui::Context| {
                kept.set(window(ctx, &theme, &cat, false, e, d));
            })
        };
        let mut click = |e: &mut Editor, d: &mut TypeDraft, label: &str| -> bool {
            for _ in 0..4 {
                frame(e, d, vec![]);
            }
            let p = frame(e, d, vec![]);
            let found = p.controls.iter().find(|c| c.label == label && !c.clipped_out);
            let pos = found.unwrap_or_else(|| panic!("no {label:?}: {:?}", p.text)).rect.center();
            let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            frame(e, d, vec![Event::PointerMoved(pos)]);
            frame(e, d, vec![btn(true)]);
            frame(e, d, vec![btn(false)]);
            kept.get()
        };
        let type_of = |e: &Editor, w: i64| -> i64 {
            e.model.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap()
        };
        click(&mut e, &mut d, "Apply (elements: 3)");
        assert!(d.ask_pinned.is_some(), "nothing is written before the question");
        assert!(d.dirty(&e.model));
        crate::shell::highlight::clear();
        click(&mut e, &mut d, "Without pinned");
        assert!(crate::shell::highlight::active(), "the moved walls flash");
        assert!(e.undo_offer.is_some() && e.undo_offer == e.top_entry(), "the message offers Undo");
        assert_eq!(type_of(&e, walls[0]), wt, "the pinned wall keeps its type");
        let copy = type_of(&e, walls[1]);
        assert!(copy != wt && type_of(&e, walls[2]) == copy, "the others moved to one copy");
        e.undo();
        assert_eq!(walls.iter().map(|&w| type_of(&e, w)).collect::<Vec<_>>(), vec![wt; 3], "one undo step");

        // closing, saving the edits and then answering about the pinned wall still closes
        let mut d = TypeDraft::load(&e.model, Fam::Wall, wt, u);
        d.layers[0].thickness = edit_length(0.6, u);
        click(&mut e, &mut d, "Cancel");
        click(&mut e, &mut d, "Apply");
        assert!(d.ask_pinned.is_some() && d.after == Some(Target::Close));
        assert!(!click(&mut e, &mut d, "Without pinned"), "the window closes as asked");
    }

    #[test]
    fn swap_and_rename_is_one_undo_step() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let id = types_of(&e.model, Fam::Wall)
            .into_iter()
            .find(|t| t.1 == crate::app2_fx::fx("td_exterior_380"))
            .unwrap()
            .0;
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        assert_eq!(d.layers.len(), 4);
        d.move_layer(1, true);
        d.layers[3].thickness = edit_length(0.03, u);
        d.name = "Exterior 390".into();
        let edits = d.edits(u, true).unwrap();
        assert_eq!(
            edits.len(),
            4,
            "rename + 2 swapped + 1 thickness: {edits:?}"
        );
        assert!(apply(&mut e, &mut d, true));
        let after = layers_of(&e.model, Fam::Wall, id);
        assert_eq!(after[0].1, "insulation");
        assert_eq!(after[1].1, "render");
        assert!((after[3].2 - 0.03).abs() < 1e-9);
        assert_eq!(d.name, "Exterior 390");
        let t = e.types.iter().find(|t| t.id == id).unwrap();
        assert!((t.thickness() - 0.39).abs() < 1e-9, "{}", t.thickness());
        e.undo();
        let back = layers_of(&e.model, Fam::Wall, id);
        assert_eq!(back[0].1, "render");
        assert!((back[3].2 - 0.02).abs() < 1e-9);
        assert!(types_of(&e.model, Fam::Wall)
            .iter()
            .any(|t| t.1 == crate::app2_fx::fx("td_exterior_380")));
        assert!(!e.can_undo());
        e.redo();
        assert_eq!(layers_of(&e.model, Fam::Wall, id)[0].1, "insulation");
    }

    #[test]
    fn a_rename_in_feet_leaves_untouched_thicknesses_exact() {
        let mut e = ed();
        let u = Units::Imperial;
        e.tool.units = u;
        let id = types_of(&e.model, Fam::Wall)[0].0;
        let before = layers_of(&e.model, Fam::Wall, id);
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        d.name = "Renamed".into();
        let edits = d.edits(u, false).unwrap();
        assert_eq!(edits.len(), 1, "only the name: {edits:?}");
        assert!(apply(&mut e, &mut d, false));
        assert_eq!(layers_of(&e.model, Fam::Wall, id), before);
    }

    #[test]
    fn bad_input_is_rejected_without_model_change() {
        let mut e = ed();
        let u = e.tool.units;
        let mut d = TypeDraft::first(&e.model, Fam::Wall, u);
        d.layers[0].thickness = "abc".into();
        assert!(!apply(&mut e, &mut d, true));
        assert!(d.error.as_deref().unwrap().contains(&crate::app2_fx::fx("td_thickness")));
        assert!(!e.can_undo());
        let mut d = TypeDraft::first(&e.model, Fam::Wall, u);
        assert!(d.edits(u, true).unwrap().is_empty());
        d.name = "  ".into();
        assert!(d.edits(u, true).is_err());
    }

    #[test]
    fn layers_show_on_open_and_stay_after_apply() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let d = wall_draft(&e);
        assert!(d.structure && !d.layers.is_empty(), "a wall type opens with its layers shown");
        let sid = types_of(&e.model, Fam::Slab)[0].0;
        assert!(TypeDraft::load(&e.model, Fam::Slab, sid, u).structure);
        let mid = e
            .model
            .add_member_type("Col 300", &ddc_model::MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete")
            .unwrap();
        assert!(!TypeDraft::load(&e.model, Fam::Member, mid, u).structure, "a member has no layers");
        // a per-layer edit applied in place keeps the layers in view
        let mut d = wall_draft(&e);
        d.layers[0].thickness = edit_length(0.03, u);
        assert!(apply(&mut e, &mut d, true));
        assert!(d.structure, "Apply folded the layers away");
        // a folded section stays folded after Apply
        d.structure = false;
        d.layers[0].thickness = edit_length(0.04, u);
        assert!(apply(&mut e, &mut d, true));
        assert!(!d.structure);
    }

    #[test]
    fn layer_functions() {
        let ls: Vec<(String, f64)> = [("plaster", 0.02), ("masonry", 0.25), ("insulation", 0.1)]
            .iter()
            .map(|(m, t)| (m.to_string(), *t))
            .collect();
        assert_eq!(layer_function(&ls, 1, true), crate::app2_fx::fx("td_structural"));
        assert_eq!(layer_function(&ls, 2, true), crate::app2_fx::fx("td_insulation"));
        assert_eq!(layer_function(&ls, 0, false), "Finish");
    }

    #[test]
    fn member_and_mep_params() {
        let mut e = ed();
        let u = e.tool.units;
        let mid = e
            .model
            .add_member_type(
                "Column 400×400",
                &ddc_model::MemberShape::Rect { b: 0.4, h: 0.4 },
                "Concrete",
            )
            .unwrap();
        let d = TypeDraft::load(&e.model, Fam::Member, mid, u);
        let p = d.params(&e.model, u, true);
        assert_eq!(p[0].value, crate::tr_str(true, "sch.val.rect"));
        assert_eq!(p.len(), 4);
        assert_eq!(p[2].name, crate::tr_str(true, "props.width"));
        assert!(d.edits(u, true).unwrap().is_empty());
        assert!(d.op(u, true).unwrap().is_none());
    }

    #[test]
    fn a_built_in_material_is_shown_in_words_and_stored_as_before() {
        crate::with_test_locale(ddc_ui::i18n::Lang::De, built_in_material);
    }

    #[test]
    fn a_typed_material_of_the_project_is_that_material() {
        let mut e = ed();
        let u = e.tool.units;
        let own = ddc_model::MaterialSpec { density: Some(7000.0), ..ddc_model::material_defaults("Steel") };
        e.model.add_material(&own).unwrap();
        e.model.add_material(&ddc_model::material_defaults("Oak")).unwrap();
        let shape = ddc_model::MemberShape::Rect { b: 0.4, h: 0.4 };
        let id = e.model.add_member_type("Col", &shape, "Oak").unwrap();
        let mut d = TypeDraft::load(&e.model, Fam::Member, id, u);
        for (typed, want) in [("Steel", "Steel"), ("oak", "Oak"), (" steel ", "Steel")] {
            d.vals[0] = typed.into();
            assert!(apply(&mut e, &mut d, false), "{typed}");
            let now = e.model.member_types().unwrap().into_iter().find(|t| t.0 == id).unwrap().3;
            assert_eq!(now, want, "{typed}");
        }
    }

    fn built_in_material() {
        let mut e = ed();
        let u = e.tool.units;
        let shape = ddc_model::MemberShape::Rect { b: 0.4, h: 0.4 };
        let id = e.model.add_member_type("Col", &shape, "steel").unwrap();
        let stored = |e: &Editor| e.model.member_types().unwrap().into_iter().find(|t| t.0 == id).unwrap().3;
        let mut d = TypeDraft::load(&e.model, Fam::Member, id, u);
        assert_eq!(d.vals[0], "Stahl");
        d.vals[1] = edit_length(0.5, u);
        assert!(apply(&mut e, &mut d, false));
        assert_eq!(stored(&e), "steel", "untouched");
        d.vals[0] = "Holz".into();
        assert!(apply(&mut e, &mut d, false));
        assert_eq!(stored(&e), "wood");
        d.vals[0] = "Mein Holz".into();
        assert!(apply(&mut e, &mut d, false));
        assert_eq!(stored(&e), "Mein Holz");
    }

    #[test]
    fn member_profile_edit_and_duplicate_undo_redo() {
        let mut e = ed();
        let u = e.tool.units;
        let mid = e
            .model
            .add_member_type(
                "Column 400×400",
                &ddc_model::MemberShape::Rect { b: 0.4, h: 0.4 },
                "Concrete",
            )
            .unwrap();
        let shape = |e: &Editor| -> String {
            e.model
                .sql()
                .query_row("SELECT shape FROM member_type WHERE id=?1", [mid], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        let before = shape(&e);
        let mut d = TypeDraft::load(&e.model, Fam::Member, mid, u);
        d.vals[1] = edit_length(0.5, u);
        assert!(apply(&mut e, &mut d, true));
        assert_ne!(shape(&e), before);
        assert!(e.undo_offer.is_some() && e.undo_offer == e.top_entry(), "the message offers Undo");
        e.undo();
        assert_eq!(shape(&e), before);
        e.redo();
        assert_ne!(shape(&e), before);
        d.vals[1] = "abc".into();
        assert!(!apply(&mut e, &mut d, true));
        let n = types_of(&e.model, Fam::Member).len();
        let mut d = TypeDraft::load(&e.model, Fam::Member, mid, u);
        let new = duplicate(&mut e, &mut d, true).unwrap();
        assert_eq!(types_of(&e.model, Fam::Member).len(), n + 1);
        assert!(types_of(&e.model, Fam::Member)
            .iter()
            .any(|t| t.0 == new && t.1 == "Column 400×400 2"));
        e.undo();
        assert_eq!(types_of(&e.model, Fam::Member).len(), n);
    }

    #[test]
    fn a_rolled_section_resized_in_the_window_gets_a_name_of_its_own() {
        let mut e = ed();
        let u = e.tool.units;
        let mid = e.model.add_catalog_member_type("IPE 300").unwrap();
        let named = |e: &Editor| types_of(&e.model, Fam::Member).into_iter().find(|t| t.0 == mid).unwrap().1;
        let mut d = TypeDraft::load(&e.model, Fam::Member, mid, u);
        d.vals[1] = edit_length(0.32, u);
        assert!(apply(&mut e, &mut d, false));
        let own = "IPE 300 (320\u{d7}150\u{d7}7.1\u{d7}10.7)";
        assert_eq!((named(&e).as_str(), d.name.as_str()), (own, own));
        assert!(e.status.as_deref().is_some_and(|s| s.contains(own)), "{:?}", e.status);
        e.undo();
        assert_eq!(named(&e), "IPE 300", "one step");
    }

    #[test]
    fn slab_layers_edit_is_one_undo_step() {
        let mut e = ed();
        let u = e.tool.units;
        let mut d = TypeDraft::first(&e.model, Fam::Slab, u);
        if d.id <= 0 {
            let id = e
                .model
                .add_slab_type(
                    "Slab",
                    &[LayerSpec {
                        material: "concrete".into(),
                        thickness: 0.2,
                    }],
                )
                .unwrap();
            d = TypeDraft::load(&e.model, Fam::Slab, id, u);
        }
        let id = d.id;
        let tot =
            |e: &Editor| -> f64 { layers_of(&e.model, Fam::Slab, id).iter().map(|l| l.2).sum() };
        let t0 = tot(&e);
        d.layers[0].thickness = edit_length(0.3, u);
        assert!(apply(&mut e, &mut d, true));
        assert!((tot(&e) - t0).abs() > 1e-6);
        e.undo();
        assert!((tot(&e) - t0).abs() < 1e-9);
        e.redo();
        assert!((tot(&e) - t0).abs() > 1e-6);
    }

    #[test]
    fn mep_size_text_round_trips() {
        let u = Units::default();
        let t = size_text("rect", 0.3, 0.2, u);
        let (w, h) = parse_size(&t, false, u).unwrap();
        assert!((w - 0.3).abs() < 1e-9 && (h - 0.2).abs() < 1e-9);
        let t = size_text("round", 0.16, 0.16, u);
        assert!((parse_size(&t, true, u).unwrap().0 - 0.16).abs() < 1e-9);
        assert!(parse_size("0×5", false, u).is_none());
    }

    fn wall_draft(e: &Editor) -> TypeDraft {
        let u = e.tool.units;
        let id = types_of(&e.model, Fam::Wall)
            .into_iter()
            .find(|t| t.1 == crate::app2_fx::fx("td_exterior_380"))
            .unwrap()
            .0;
    TypeDraft::load(&e.model, Fam::Wall, id, u)
    }

    #[test]
    fn dirty_follows_edits_and_apply() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let mut d = wall_draft(&e);
        assert!(!d.dirty(&e.model), "clean after load");
        let stored = d.layers[0].thickness.clone();
        d.layers[0].thickness = edit_length(0.123, u);
        assert!(d.dirty(&e.model), "thickness edit");
        d.layers[0].thickness = stored;
        assert!(!d.dirty(&e.model), "back to the stored value");
        d.name.push('x');
        assert!(d.dirty(&e.model), "rename");
        d.name.pop();
        assert!(d.insert_layer(0));
        assert!(d.dirty(&e.model), "layer count");
        assert!(apply(&mut e, &mut d, true));
        assert!(!d.dirty(&e.model), "clean after apply");
        let mid = e
            .model
            .add_member_type(
                "Col 400",
                &ddc_model::MemberShape::Rect { b: 0.4, h: 0.4 },
                "Concrete",
            )
            .unwrap();
        let mut d = TypeDraft::load(&e.model, Fam::Member, mid, u);
        assert!(!d.dirty(&e.model));
        d.vals[0].push('z');
        assert!(d.dirty(&e.model), "member material");
    }

    #[test]
    fn layer_insert_delete_bounds() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let e = ed();
        let mut d = wall_draft(&e);
        let n = d.layers.len();
        assert!(!d.insert_layer(n), "past the end");
        assert!(!d.delete_layer(n), "past the end");
        assert!(d.insert_layer(n - 1));
        assert_eq!(d.layers.len(), n + 1);
        assert_eq!(d.layers[n].material, d.layers[n - 1].material, "same material");
        let t = parse_edit_length(&d.layers[n].thickness, d.u).unwrap();
        assert!((t - NEW_LAYER_T).abs() < 1e-9);
        let pos: Vec<i64> = d.layers.iter().map(|l| l.pos).collect();
        assert_eq!(pos, (0..=n as i64).collect::<Vec<_>>());
        while d.layers.len() > 1 {
            assert!(d.delete_layer(0));
        }
        assert!(!d.delete_layer(0), "the last layer stays");
        assert_eq!(d.layers.len(), 1);
        while d.insert_layer(0) {}
        assert_eq!(d.layers.len(), MAX_LAYERS);
        // moving at the ends changes nothing
        let before = d.layers.clone();
        d.move_layer(0, true);
        d.move_layer(MAX_LAYERS - 1, false);
        assert_eq!(d.layers, before);
    }

    #[test]
    fn insert_and_delete_layers_is_one_undo_step() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let mut d = wall_draft(&e);
        let id = d.id;
        let before = layers_of(&e.model, Fam::Wall, id);
        assert!(d.insert_layer(1));
        assert!(d.insert_layer(1));
        assert!(d.delete_layer(0));
        assert_eq!(d.layers.len(), before.len() + 1);
        assert!(apply(&mut e, &mut d, true));
        let after = layers_of(&e.model, Fam::Wall, id);
        assert_eq!(after.len(), before.len() + 1);
        assert!(after.iter().enumerate().all(|(k, l)| l.0 == k as i64));
        assert!(d.error.is_none());
        e.undo();
        assert_eq!(layers_of(&e.model, Fam::Wall, id), before);
        assert!(!e.can_undo(), "one step for the whole edit");
        e.redo();
        assert_eq!(layers_of(&e.model, Fam::Wall, id).len(), before.len() + 1);
    }

    #[test]
    fn slab_layer_insert_applies() {
        let mut e = ed();
        let u = e.tool.units;
        let id = e
            .model
            .add_slab_type(
                "Plate",
                &[LayerSpec {
                    material: "concrete".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let mut d = TypeDraft::load(&e.model, Fam::Slab, id, u);
        assert!(!d.delete_layer(0));
        assert!(d.insert_layer(0));
        assert!(apply(&mut e, &mut d, true));
        assert_eq!(layers_of(&e.model, Fam::Slab, id).len(), 2);
    }

    #[test]
    fn switch_rule_keeps_draft_until_confirmed() {
        assert_eq!(decide_switch(false, None), Switch::Now);
        assert_eq!(decide_switch(false, Some(Choice::Cancel)), Switch::Now);
        assert_eq!(decide_switch(true, None), Switch::Ask);
        assert_eq!(decide_switch(true, Some(Choice::Apply)), Switch::ApplyThenGo);
        assert_eq!(decide_switch(true, Some(Choice::Discard)), Switch::DiscardThenGo);
        assert_eq!(decide_switch(true, Some(Choice::Cancel)), Switch::Stay);
    }

    #[test]
    fn unsaved_edits_survive_switch_and_close_until_answered() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let mut d = wall_draft(&e);
        d.layers[0].thickness = edit_length(0.05, u);
        d.name = "Edited".into();
        let kept = d.clone();
        // switch or close with unsaved edits: ask first, draft untouched
        assert_eq!(decide_switch(d.dirty(&e.model), None), Switch::Ask);
        // cancel keeps the edits
        assert_eq!(decide_switch(d.dirty(&e.model), Some(Choice::Cancel)), Switch::Stay);
        assert_eq!(d.name, kept.name);
        assert_eq!(d.layers, kept.layers);
        assert!(d.dirty(&e.model));
        // discard: the other type loads clean, the model is unchanged
        let other = types_of(&e.model, Fam::Wall)
            .into_iter()
            .find(|t| t.0 != d.id)
            .unwrap()
            .0;
        assert!(!e.can_undo());
        let n = TypeDraft::load(&e.model, Fam::Wall, other, u);
        assert!(!n.dirty(&e.model));
        assert!(!e.can_undo(), "discard writes nothing");
        // apply then go: one undo step, then clean
        assert_eq!(decide_switch(true, Some(Choice::Apply)), Switch::ApplyThenGo);
        assert!(apply(&mut e, &mut d, true));
        assert!(!d.dirty(&e.model));
        e.undo();
        assert!(!e.can_undo());
    }

    #[test]
    fn opening_another_type_from_outside_never_drops_edits() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let e = ed();
        let u = e.tool.units;
        let mut d = wall_draft(&e);
        let other = types_of(&e.model, Fam::Wall)
            .into_iter()
            .find(|t| t.0 != d.id)
            .unwrap()
            .0;
        // clean draft: replaced at once
        let mut slot = Some(d.clone());
        open_in(&mut slot, TypeDraft::load(&e.model, Fam::Wall, other, u), &e.model);
        assert_eq!(slot.as_ref().unwrap().id, other);
        // dirty draft: kept with its edits, the request waits for the question
        d.name = "Edited".into();
        let mut slot = Some(d.clone());
        open_in(&mut slot, TypeDraft::load(&e.model, Fam::Wall, other, u), &e.model);
        let s = slot.unwrap();
        assert_eq!((s.id, s.name.as_str()), (d.id, "Edited"));
        assert_eq!(s.want, Some((Fam::Wall, other)));
        // the same type again keeps the edits and asks nothing
        let mut slot = Some(d.clone());
        open_in(&mut slot, TypeDraft::load(&e.model, Fam::Wall, d.id, u), &e.model);
        let s = slot.unwrap();
        assert_eq!((s.name.as_str(), s.want), ("Edited", None));
    }

    #[test]
    fn bad_layer_value_is_reported_per_field() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let e = ed();
        let mut d = wall_draft(&e);
        assert!(d.layer_problem(0, true).is_none());
        d.layers[0].thickness = "abc".into();
        assert!(d.layer_problem(0, true).is_some());
        d.layers[0].thickness = "0".into();
        assert!(d.layer_problem(0, false).is_some());
        assert!(d.layer_problem(99, true).is_none());
    }

    #[test]
    fn dialog_uses_kit_widgets_only() {
        let src = include_str!("type_dialog.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        for raw in ["ComboBox", "selectable_label", "egui::Button", "TextEdit"] {
            assert!(!code.contains(raw), "{raw} in type_dialog.rs");
        }
    }

    /// The fixture type with a chosen function on every layer: (id, material -> function).
    fn typed(e: &mut Editor) -> (i64, Vec<(String, ddc_model::wall_types::LayerFn)>) {
        use ddc_model::wall_types::{Align, LayerFn, TypeLayer};
        let id = types_of(&e.model, Fam::Wall)
            .into_iter()
            .find(|t| t.1 == crate::app2_fx::fx("td_exterior_380"))
            .unwrap()
            .0;
        let fns = [LayerFn::Finish1, LayerFn::Structure, LayerFn::Insulation, LayerFn::Finish2];
        let ls: Vec<TypeLayer> = e
            .model
            .wall_type_layers_full(id)
            .unwrap()
            .iter()
            .zip(fns)
            .map(|(l, f)| TypeLayer::new(&l.material, l.thickness, f))
            .collect();
        let name = types_of(&e.model, Fam::Wall).into_iter().find(|t| t.0 == id).unwrap().1;
        e.model.edit_wall_type(id, &name, &ls, Align::Core).unwrap();
        (id, ls.into_iter().map(|l| (l.material, l.function)).collect())
    }

    fn stored(e: &Editor, id: i64) -> Vec<(i64, Option<String>)> {
        let mut st = e
            .model
            .sql()
            .prepare("SELECT pos, function FROM wall_layer_flag WHERE wtype=?1 ORDER BY pos")
            .unwrap();
        let v = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect();
        v
    }

    fn shown(e: &Editor, id: i64) -> Vec<(String, ddc_model::wall_types::LayerFn)> {
        e.model
            .wall_type_layers_full(id)
            .unwrap()
            .into_iter()
            .map(|l| (l.material, l.function))
            .collect()
    }

    #[test]
    fn removed_layer_takes_its_function_row_along() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let (id, want) = typed(&mut e);
        let before = stored(&e, id);
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        assert!(d.delete_layer(0));
        assert!(apply(&mut e, &mut d, true));
        assert_eq!(shown(&e, id), want[1..], "each layer keeps its own function");
        assert_eq!(stored(&e, id).len(), 3, "the removed layer's row is gone");
        e.undo();
        assert_eq!(shown(&e, id), want);
        assert_eq!(stored(&e, id), before, "one undo restores the rows");
    }

    #[test]
    fn added_layer_has_no_stored_function() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let (id, want) = typed(&mut e);
        let before = stored(&e, id);
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        assert!(d.insert_layer(0));
        assert!(apply(&mut e, &mut d, true));
        let got = shown(&e, id);
        assert_eq!(got.len(), 5);
        assert_eq!([&got[0], &got[2], &got[3], &got[4]], [&want[0], &want[1], &want[2], &want[3]]);
        let rows = stored(&e, id);
        assert!(rows.iter().all(|r| r.0 != 1), "no row for the new layer: {rows:?}");
        assert_eq!(rows.iter().filter(|r| r.1.is_some()).count(), 4);
        e.undo();
        assert_eq!(stored(&e, id), before);
    }

    #[test]
    fn moved_layer_takes_its_function_along() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let (id, want) = typed(&mut e);
        let before = stored(&e, id);
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        d.move_layer(1, true);
        assert!(apply(&mut e, &mut d, true));
        let mut exp = want.clone();
        exp.swap(0, 1);
        assert_eq!(shown(&e, id), exp, "functions moved with their layers");
        e.undo();
        assert_eq!(shown(&e, id), want);
        assert_eq!(stored(&e, id), before);
    }

    #[test]
    fn replaced_last_layer_does_not_inherit_the_function() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let (id, _) = typed(&mut e);
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        assert!(d.delete_layer(3));
        assert!(d.insert_layer(2));
        assert!(apply(&mut e, &mut d, true));
        let rows = stored(&e, id);
        assert!(rows.iter().all(|r| r.0 != 3), "the new last layer has no row: {rows:?}");
    }

    /// Marks layer 1 with a region that ends at 2 m and one above it (the topmost region of a
    /// layer is always read up to the wall height); returns the id of the type.
    fn with_region(e: &mut Editor) -> i64 {
        let (id, _) = typed(e);
        let mut st = e.model.wall_structure(id, 3.0).unwrap();
        let k = st.regions.iter().position(|r| r.layer == 1).unwrap();
        st.regions[k].z1 = 2.0;
        let upper = ddc_geom::wall_edit::Region { z0: 2.0, z1: 3.0, ..st.regions[k] };
        st.regions.push(upper);
        e.model.set_wall_structure(id, &st).unwrap();
        id
    }

    fn marked_layer(e: &Editor, id: i64) -> Option<usize> {
        let st = e.model.wall_structure(id, 3.0).unwrap();
        st.regions.iter().find(|r| (r.z1 - 2.0).abs() < 1e-9).map(|r| r.layer)
    }

    #[test]
    fn region_follows_its_layer_when_moved() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let id = with_region(&mut e);
        assert_eq!(marked_layer(&e, id), Some(1));
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        d.move_layer(1, true);
        assert!(apply(&mut e, &mut d, true));
        assert_eq!(marked_layer(&e, id), Some(0));
        e.undo();
        assert_eq!(marked_layer(&e, id), Some(1));
    }

    #[test]
    fn region_follows_its_layer_when_another_is_removed_or_added() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = ed();
        let u = e.tool.units;
        let id = with_region(&mut e);
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        assert!(d.delete_layer(0));
        assert!(apply(&mut e, &mut d, true));
        assert_eq!(marked_layer(&e, id), Some(0));
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        assert!(d.insert_layer(0));
        assert!(apply(&mut e, &mut d, true));
        assert_eq!(marked_layer(&e, id), Some(0), "the new layer is below the marked one");
        let mut d = TypeDraft::load(&e.model, Fam::Wall, id, u);
        assert!(d.insert_layer(0));
        d.move_layer(1, true);
        assert!(apply(&mut e, &mut d, true));
        assert_eq!(marked_layer(&e, id), Some(1), "a layer added above pushes it down");
    }
}
