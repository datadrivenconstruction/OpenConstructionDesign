// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Dimension arrows on the one selected family instance. An instance parameter changes this one;
//! a type parameter of a shared type asks: all placed, or a new type for this one.

use ddc_geom::component::Value;
use ddc_model::TypeScope as Scope;
use ddc_render::glam::Vec3;
use ddc_ui::widgets::Button;
use egui::Rect;

use crate::dim_drag::DimDrag;
use crate::dim_look::{paint_outline, paint_shape};
use crate::editor::{Editor, OpFn};
use crate::family_make::t;
use crate::family_part_ask::{button, name_off, new_type_name, this_one};
use crate::ui_kit::dialog::{Dialog, DialogSize};
use crate::viewport::Viewport;

#[derive(Default)]
pub struct CompDims {
    pub dims: DimDrag,
    /// A type value waiting for "all or this one": instance, parameter, value, new type name.
    pub pending: Option<(i64, String, f64, String)>,
    /// The instance and revision the arrows are made from, to read the model once per change.
    seen: (i64, u64),
    key: String,
    /// What was put in the status line, to take it back when it no longer holds.
    said: Option<String>,
}

impl CompDims {
    /// While a size is dragged or asked about, the old body leaves the scene, so that the new
    /// shape is read alone; its outline is drawn instead.
    pub fn hide_into(&self, vis: &mut crate::isolate::Vis) {
        if (self.dims.dragging() || self.pending.is_some()) && self.dims.shape().is_some() {
            vis.hidden.insert(crate::editor::Sel::Comp(self.seen.0));
        }
    }
}

/// Writes one dragged value as one undo step; `Ok(false)`: a shared type, to be asked.
pub fn write(ed: &mut Editor, id: i64, name: &str, v: f64, scope: Scope) -> Result<bool, ddc_model::Error> {
    // elem_set reads a family length as a stored number of metres
    let (param, text) = (name.to_string(), format!("{v}"));
    let r = ed.run_op(OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| m.elem_set("comp", id, &param, &text, &scope))));
    match r {
        Ok(()) => {
            ed.revision += 1;
            Ok(true)
        }
        Err(ddc_model::Error::SharedType { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

type Source = (ddc_geom::component::Family, Vec<(String, Value)>, Vec<(String, Value)>);

fn source(ed: &Editor, id: i64) -> Option<Source> {
    let spec = ed.model.component(id).ok()?;
    let family: i64 = ed.model.sql().query_row("SELECT family FROM comp_type WHERE id=?1", [spec.ctype], |r| r.get(0)).ok()?;
    Some((ed.model.family(family).ok()?, ed.model.comp_type_values(spec.ctype).ok()?, spec.values))
}

/// Arrows and the preview of the new shape over the 3D view. `z0`: elevation of the scene origin.
pub fn show(ui: &mut egui::Ui, c: &mut CompDims, view: &Viewport, ed: &mut Editor, id: Option<i64>, rect: Rect) {
    let Some(id) = id else {
        say(c, ed, None);
        *c = CompDims::default();
        return;
    };
    if c.seen != (id, ed.revision) {
        if c.seen.0 != id {
            say(c, ed, None);
            *c = CompDims::default();
        }
        c.seen = (id, ed.revision);
        let q = "SELECT f.def || t.vals || c.vals FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE c.id=?1";
        c.key = format!("{id} {}", ed.model.sql().query_row(q, [id], |r| r.get::<_, String>(0)).unwrap_or_default());
    }
    let key = c.key.clone();
    c.dims.follow(&key, || source(ed, id));
    let Ok(q) = ed.model.component_quantities(id) else { return };
    let (Some(frame), z0) = (view.ray_at(rect.center()), ed.elevation) else { return };
    let dir: Vec3 = frame.dir;
    let project = |p: ddc_geom::V3| {
        let w = q.placement.apply((p.x, p.y, p.z));
        let s = Vec3::new(w.0 as f32, w.1 as f32, (w.2 - z0) as f32);
        view.screen_of(s).map(|at| (at, s.dot(dir)))
    };
    if c.dims.dragging() || c.pending.is_some() {
        if let Some(b) = c.dims.shape() {
            // the old body is out of the scene meanwhile: the new one is the main one
            let th = ddc_ui::theme::of(ui.ctx());
            let painter = ui.painter_at(rect);
            paint_shape(&painter, b, c.dims.edges(), &project, th.c("accent"), th.c("text.primary"));
            paint_outline(&painter, c.dims.base_edges(), &project, th.c("text.primary").gamma_multiply(0.45));
        }
    }
    if c.pending.is_none() {
        if let Some((name, v)) = c.dims.show(ui, ui.id().with("comp_dims"), rect, &project, ed.tool.units) {
            match write(ed, id, &name, v, Scope::Auto) {
                Ok(true) => {}
                Ok(false) => c.pending = Some((id, name, v, new_type_name(&ed.model, id))),
                Err(e) => ed.status = Some(e.to_string()),
            }
        }
    }
    // the arrows are not drawn while the scope is asked: nothing of them to keep off then
    if c.pending.is_none() {
        for r in c.dims.covers() {
            crate::keep_clear::note(ui.ctx(), crate::keep_clear::Mark::Dim, *r);
        }
    }
    let why = c.dims.unplaced().map(|w| w.replace('\n', ": "));
    say(c, ed, why);
    ask(ui.ctx(), c, ed);
    publish(ui.ctx(), c, id);
}

/// What Properties says about the dragged instance; it is drawn before the 3D view.
#[derive(Clone, Copy, PartialEq)]
pub struct Note {
    comp: i64,
    pass: u64,
    /// Nothing of the family can be dragged.
    pub no_arrows: bool,
    /// Set while a size is dragged or asked about: the preview volume, when there is one.
    pub changing: Option<Option<f64>>,
}

fn note_id() -> egui::Id {
    egui::Id::new("comp_dims_note")
}

fn publish(ctx: &egui::Context, c: &CompDims, comp: i64) {
    let changing = (c.dims.dragging() || c.pending.is_some()).then(|| c.dims.preview_volume());
    let new = Note { comp, pass: ctx.cumulative_pass_nr(), no_arrows: c.dims.no_arrows(), changing };
    let old: Option<Note> = ctx.data(|d| d.get_temp(note_id()));
    if old.is_none_or(|o| Note { pass: new.pass, ..o } != new) {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(note_id(), new));
}

/// The note of instance `comp`, while the 3D view still shows it.
pub fn note(ctx: &egui::Context, comp: i64) -> Option<Note> {
    let now = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<Note>(note_id())).filter(|n| n.comp == comp && n.pass + 1 >= now)
}

/// Keeps the note of the arrows in the status line only while it holds.
fn say(c: &mut CompDims, ed: &mut Editor, why: Option<String>) {
    // written once, so that newer messages are not hidden
    if why == c.said {
        return;
    }
    if why.is_some() {
        ed.status = why.clone();
    } else if ed.status == c.said {
        ed.status = None;
    }
    c.said = why;
}

pub(crate) fn ask(ctx: &egui::Context, c: &mut CompDims, ed: &mut Editor) {
    let Some((id, name, v, new_name)) = c.pending.as_mut() else { return };
    let (id, v) = (*id, *v);
    let users = ed.model.elem_type_users("comp", id).unwrap_or(0).to_string();
    let th = ddc_ui::theme::of(ctx);
    let mut shown = true;
    let mut chosen: Option<Scope> = None;
    let mut back = false;
    Dialog::new("dim_drag", t("fam_part.title"), DialogSize::Tool).open(&mut shown).scroll_body().show(ctx, |ui| {
        ui.label(crate::tr("fam_part.ask_scope", &[("n", &users)]));
        if button(ui, &th, Button::primary(&t("fam_part.all")), &t("fam_part.tip_all"), None) {
            chosen = Some(Scope::All);
        }
        let off = name_off(&ed.model, id, true, new_name);
        if this_one(ui, &th, off, new_name) {
            chosen = Some(Scope::NewType(new_name.clone()));
        }
        if button(ui, &th, Button::quiet(&t("fam_part.back")), &t("fam_part.tip_back"), None) {
            back = true;
        }
    });
    if let Some(scope) = chosen {
        let name = name.clone();
        c.pending = None;
        if let Err(e) = write(ed, id, &name, v, scope) {
            ed.status = Some(e.to_string());
        }
        // the same key would keep the dragged shape when the write failed
        c.seen.1 = u64::MAX;
    } else if back || !shown {
        c.pending = None;
        c.key.clear();
        c.dims = DimDrag::default();
        c.seen.1 = u64::MAX;
    }
}

/// A shared type size waiting for its answer, for the layout contract.
#[cfg(test)]
pub(crate) fn test_pending(ed: &mut Editor) -> CompDims {
    let lv = ed.level;
    let fam = ed.model.load_family(tests::F).unwrap();
    let t = ed.model.comp_types(fam).unwrap()[0].0;
    let a = ed.model.add_component(&ddc_model::CompSpec::at(lv, t, 0.0, 0.0)).unwrap();
    ed.model.add_component(&ddc_model::CompSpec::at(lv, t, 2.0, 0.0)).unwrap();
    let name = new_type_name(&ed.model, a);
    CompDims { pending: Some((a, "W".into(), 0.7, name)), ..CompDims::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::CompSpec;

    pub(super) const F: &str = "family Cab\ncategory furniture\nparam W length type 600mm\nparam H length instance 800mm\nextrude B rect(0mm, 0mm, W, 400mm) z(0mm, H)\ntype \"A\" W=600mm\n";

    fn width(ed: &Editor, id: i64) -> Option<Value> {
        let t = ed.model.component(id).unwrap().ctype;
        ed.model.comp_type_values(t).unwrap().into_iter().find(|x| x.0 == "W").map(|x| x.1)
    }

    #[test]
    fn a_type_size_of_two_placed_asks_and_an_instance_size_does_not() {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.level;
        let fam = ed.model.load_family(F).unwrap();
        let t = ed.model.comp_types(fam).unwrap()[0].0;
        let a = ed.model.add_component(&CompSpec::at(lv, t, 0.0, 0.0)).unwrap();
        let b = ed.model.add_component(&CompSpec::at(lv, t, 2.0, 0.0)).unwrap();
        assert!(write(&mut ed, a, "H", 1.0, Scope::Auto).unwrap());
        assert_eq!(ed.model.component(a).unwrap().values, vec![("H".to_string(), Value::Num(1.0))]);
        assert!(ed.model.component(b).unwrap().values.is_empty());
        assert!(!write(&mut ed, a, "W", 0.7, Scope::Auto).unwrap(), "a shared type asks");
        assert_eq!(width(&ed, a), Some(Value::Num(0.6)));
        assert!(write(&mut ed, a, "W", 0.7, Scope::NewType("Wide".into())).unwrap());
        assert_eq!((width(&ed, a), width(&ed, b)), (Some(Value::Num(0.7)), Some(Value::Num(0.6))));
    }
}
