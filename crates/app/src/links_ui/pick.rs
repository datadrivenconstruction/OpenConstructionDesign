// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Read-only pick of one element of a linked model in 3D. It is kept beside the selection
//! (`Editor::link_pick`): no edit command reaches it, only hide and isolate do.

use std::collections::{BTreeSet, HashSet};

use ddc_geom::math::v3;
use ddc_geom::mesh_dist::closest_on_triangle;
use ddc_render::glam::Vec3;

use super::State;
use crate::editor::Editor;
use crate::isolate::{LinkEl, Vis};
use crate::shell::EditorApp;

/// Colour of the picked element (0xRRGGBB).
pub const COLOR: u32 = 0x2F_80_ED;
/// How far the clicked point may be from the body it was seen on, m (a scene is f32).
const NEAR: f64 = 0.02;

/// The shown link element whose body holds the scene point `p`.
pub fn at(st: &State, ed: &Editor, vis: &Vis, p: Vec3) -> Option<LinkEl> {
    let world = ed.scene_origin().to_world(p);
    let mut best: Option<(f64, LinkEl)> = None;
    for l in st.list.iter().filter(|l| l.visible) {
        let Some(ld) = st.loaded.get(&l.id) else { continue };
        let q = l.xf.inverse(world);
        for (i, (e, [lo, hi])) in ld.data.elems.iter().zip(&ld.data.boxes).enumerate() {
            let el = (ld.data.source.serial, i as u32);
            let near = (0..3).all(|k| lo[k] - NEAR <= q[k] && q[k] <= hi[k] + NEAR);
            if !near || !vis.link_visible(el) {
                continue;
            }
            let at = v3(q[0], q[1], q[2]);
            let c = |i: u32| {
                let v = e.body.pos[i as usize];
                v3(v[0], v[1], v[2])
            };
            for t in &e.body.tri {
                let d = (closest_on_triangle(at, c(t[0]), c(t[1]), c(t[2])) - at).len();
                if d <= NEAR && best.is_none_or(|b| d < b.0) {
                    best = Some((d, el));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// The link's name and the element's name, for the status line.
pub fn name(st: &State, el: LinkEl) -> Option<(String, String)> {
    let (id, ld) = st.loaded.iter().find(|(_, d)| d.data.source.serial == el.0)?;
    let link = st.list.iter().find(|l| l.id == *id)?;
    Some((link.name.clone(), ld.data.elems.get(el.1 as usize)?.name.clone()))
}

/// Why an element of a linked file does not change here, and what to do instead.
pub fn why_not_here(ru: bool) -> String {
    let cmd = crate::tr_lang(ru, "cmd.mgr.link_reload", &[]);
    crate::tr_lang(ru, "links.not_here", &[("cmd", &cmd)])
}

/// The picked link element in the properties, where its values would be; true: reload the links.
pub fn note(ui: &mut egui::Ui, st: &State, ed: &Editor) -> bool {
    let Some(el) = ed.link_pick.filter(|_| ed.selection.is_empty()) else {
        return false;
    };
    let ru = crate::ui_lang_now();
    let th = ddc_ui::theme::of(ui.ctx());
    if let Some((link, name)) = name(st, el) {
        ui.add(egui::Label::new(egui::RichText::new(format!("{link} · {name}")).strong()).wrap());
    }
    ui.add(egui::Label::new(why_not_here(ru)).wrap());
    let label = crate::tr_lang(ru, "cmd.mgr.link_reload", &[]);
    ddc_ui::widgets::Button::secondary(&label).show(ui, &th).clicked()
}

/// Two walls of a linked file beside the model, the first of them picked (for pictures).
pub(crate) fn demo(app: &mut EditorApp) -> Result<(), String> {
    let e = |x: ddc_model::Error| x.to_string();
    let mut other = Editor::new_in_memory().map_err(e)?;
    let (level, wall_type) = (other.level, other.current_type().ok_or("no wall type")?.id);
    for (a, b) in [((14.0, 0.0), (20.0, 0.0)), ((20.0, 0.0), (20.0, 6.0))] {
        let spec = ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        other.model.add_wall(&spec).map_err(e)?;
    }
    let dir = ddc_model::temp_dir().join(format!("ddc-link-demo-{}", ddc_model::process_id()));
    std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
    let path = dir.join("site.ifc");
    std::fs::write(&path, ddc_io::ifc::export_ifc(&other.model).map_err(|x| x.to_string())?).map_err(|x| x.to_string())?;
    let id = app.ed.model.add_link(&path.to_string_lossy(), "site", Default::default()).map_err(e)?;
    let data = super::load::build(other.model).map_err(e)?;
    let el = (data.source.serial, 0);
    app.ed.reload().map_err(e)?;
    app.ed.selection.clear();
    let st = &mut app.links;
    st.list = app.ed.model.links().map_err(e)?;
    // loaded already: not read a second time from the file
    st.tried.insert(id);
    st.loaded.insert(id, super::Loaded::new(data));
    st.rev3d += 1;
    app.ed.link_pick = Some(el);
    app.plan.fit(&app.ed);
    Ok(())
}

/// A link element as another run of the program finds it again. The number of a load is its
/// own, and places in it move when the file changes.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Named {
    link: i64,
    /// GlobalId in the source, '' if the element has none.
    guid: String,
    kind: String,
    name: String,
    /// Body box, link world: tells apart what the GlobalId does not.
    lo: [f64; 3],
    hi: [f64; 3],
}

impl State {
    /// The elements of `set` that are in a loaded link.
    pub(crate) fn names(&self, set: &HashSet<LinkEl>) -> Vec<Named> {
        let named = |&(serial, i): &LinkEl| {
            let (link, ld) = self.loaded.iter().find(|(_, l)| l.data.source.serial == serial)?;
            let (e, [lo, hi]) = (ld.data.elems.get(i as usize)?, *ld.data.boxes.get(i as usize)?);
            Some(Named { link: *link, guid: e.guid.clone(), kind: e.kind.into(), name: e.name.clone(), lo, hi })
        };
        set.iter().filter_map(named).collect()
    }

    /// [`State::names`] back to elements of the links as they are loaded here, and the links
    /// that no longer have one of them; nothing stands in for a lost element.
    pub(crate) fn find(&self, named: &[Named]) -> (HashSet<LinkEl>, BTreeSet<String>) {
        let (mut found, mut lost) = (HashSet::new(), BTreeSet::new());
        for n in named {
            let mut hit = false;
            if let Some(ld) = self.loaded.get(&n.link) {
                // without a GlobalId the name is a number in the file, so the body must agree too
                let same: Vec<usize> = (0..ld.data.elems.len())
                    .filter(|&i| {
                        let e = &ld.data.elems[i];
                        e.kind == n.kind && e.guid == n.guid && (!n.guid.is_empty() || e.name == n.name)
                    })
                    .collect();
                let alone = !n.guid.is_empty() && same.len() == 1;
                for i in same {
                    let [lo, hi] = ld.data.boxes[i];
                    if alone || (0..3).all(|k| (lo[k] - n.lo[k]).abs() < 1e-6 && (hi[k] - n.hi[k]).abs() < 1e-6) {
                        found.insert((ld.data.source.serial, i as u32));
                        hit = true;
                    }
                }
            }
            if !hit {
                // a link switched off is not drawn, so nothing of it is missed
                let link = self.list.iter().find(|l| l.id == n.link && l.visible);
                lost.extend(link.map(|l| l.name.clone()));
            }
        }
        (found, lost)
    }

    /// Kind and body box of every element of a loaded link.
    #[cfg(test)]
    pub(crate) fn bodies_of(&self, link: i64) -> Vec<(LinkEl, &'static str, [[f64; 3]; 2])> {
        let Some(ld) = self.loaded.get(&link) else { return vec![] };
        let each = ld.data.elems.iter().zip(&ld.data.boxes).enumerate();
        each.map(|(i, (e, b))| ((ld.data.source.serial, i as u32), e.kind, *b)).collect()
    }
}

/// Takes the last click of the 3D view; a selection in this model or an unloaded link ends the pick.
pub fn frame(a: &mut EditorApp) {
    if let Some(click) = a.view.e3.link_click.take() {
        a.ed.link_pick = click.and_then(|p| at(&a.links, &a.ed, &a.plan.b.vis, p));
        if let Some((link, elem)) = a.ed.link_pick.and_then(|e| name(&a.links, e)) {
            let tag = a.sh.cat.t("project.read_only_tag");
            a.ed.say(crate::status::Severity::Info, format!("{link}: {elem} ({tag})"));
        }
    }
    if let Some(e) = a.ed.link_pick {
        if !a.ed.selection.is_empty() || name(&a.links, e).is_none() {
            a.ed.link_pick = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout_contract::{app_in, driven_ctx, own_folder, pass_on, Probe};

    /// A picked wall of a linked file says why it does not change here and how it does.
    #[test]
    fn a_linked_element_is_refused_with_the_way_out() {
        own_folder();
        let mut a = app_in(ddc_ui::Lang::En);
        let (ctx, mut th) = driven_ctx();
        crate::links_ui::link_walls(&mut a, &ctx, &[((0.0, 2.0), (4.0, 2.0))], 0.0);
        let serial = a.links.loaded.values().next().expect("the link is loaded").data.source.serial;
        a.ed.selection.clear();
        let tip = |a: &EditorApp, cmd: &str| crate::modify_tools::select_first_tip(&a.ed, cmd, false);
        assert_eq!(tip(&a, "mod.delete").as_deref(), Some("Select elements first"));
        a.ed.link_pick = Some((serial, 0));
        let said = tip(&a, "mod.delete").unwrap();
        assert!(said.contains("linked file") && said.contains("Reload links"), "{said}");
        assert_eq!(tip(&a, "mod.hide"), None, "hiding works on a linked element");
        let mut p = Probe::default();
        for _ in 0..4 {
            let mut hit = false;
            p = pass_on(&ctx, &mut th, egui::Id::new("link_note"), (500.0, 600.0), vec![], &mut |c: &egui::Context| {
                egui::CentralPanel::default().show(c, |ui| hit |= note(ui, &a.links, &a.ed));
            });
            assert!(!hit);
        }
        assert!(p.text.iter().any(|t| t.contains("site")), "whose it is: {:?}", p.text);
        assert!(p.controls.iter().any(|c| c.label == "Reload links"), "{:?}", p.text);
    }
}
