// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One "Edit" for the selection: which command takes over the element the person points at.
//! The menu, the ribbon, the context bar and a double click in the plan all ask here.

use crate::editor::{bodies::BodyKind, structx, Sel};
use ddc_model::SketchHost;

/// The outline sketch of the first selected floor, roof, ceiling or shaft.
pub fn boundary_host(sel: &[Sel]) -> Option<SketchHost> {
    sel.iter().find_map(|s| match s {
        Sel::Slab(id) => Some(SketchHost::Slab(*id)),
        Sel::Body(BodyKind::Ceiling, id) => Some(SketchHost::Ceiling(*id)),
        Sel::Ext(c, id) => match structx::kind_of(*c) {
            Some("roof") => Some(SketchHost::Roof(*id)),
            Some("shaft") => Some(SketchHost::Shaft(*id)),
            _ => None,
        },
        _ => None,
    })
}

/// Opens or focuses the properties panel wherever it is docked (agreed with the panels owner).
pub const PROPS_SHOW: &str = "ui.panel.props_show";

/// The command a double click on the selected element runs: one element, nothing armed.
pub fn dbl_command(sel: &[Sel]) -> Option<&'static str> {
    let [one] = sel else { return None };
    if boundary_host(sel).is_some() {
        return Some("ctx.floor.sketch");
    }
    match one {
        Sel::Wall(_) => Some("ctx.wall.profile"),
        // the stair and its railing are edited in the properties: show them, never toggle them away
        Sel::Ext(c, _) if matches!(structx::kind_of(*c), Some("stair" | "railing")) => Some(PROPS_SHOW),
        Sel::Curtain(_) => Some("mod.curtain_edit"),
        Sel::Comp(_) => Some("mod.family_edit"),
        _ => None,
    }
}

/// The command a double click in the drawing runs: a member of a group opens the whole instance,
/// and inside the open one each element has its own.
pub fn dbl_here(ed: &crate::editor::Editor) -> Option<&'static str> {
    match crate::clip_tools::whole_instance(ed) {
        Some(inst) if ed.model.edited_group() != Some(inst) => Some(GROUP),
        _ => dbl_command(&ed.selection),
    }
}

const GROUP: &str = "mod.group_edit";

/// A double click on the selection. `third`: the third click of a run, which does nothing more
/// when its second one opened a group.
pub fn double(ctx: &egui::Context, ed: &crate::editor::Editor, third: bool) {
    let opened = egui::Id::new("ddc.dbl_group");
    if third && ctx.data(|d| d.get_temp::<bool>(opened)).unwrap_or(false) {
        return;
    }
    let cmd = dbl_here(ed);
    ctx.data_mut(|d| d.insert_temp(opened, cmd == Some(GROUP)));
    if let Some(cmd) = cmd {
        request(ctx, cmd);
    }
}

/// 3D: a double click opens the group of the selection; other elements have no command there.
pub fn double_3d(ctx: &egui::Context, ed: &crate::editor::Editor) {
    if let Some(cmd) = dbl_here(ed).filter(|c| *c == GROUP) {
        request(ctx, cmd);
    }
}

fn dbl_id() -> egui::Id {
    egui::Id::new("ddc.plan.dbl_edit")
}

/// Plan: a double click asks the shell to run the element's edit command.
pub fn request(ctx: &egui::Context, cmd: &'static str) {
    ctx.data_mut(|d| d.insert_temp(dbl_id(), cmd));
}

/// Shell frame: the command a double click asked for.
pub fn take(ctx: &egui::Context) -> Option<&'static str> {
    ctx.data_mut(|d| d.remove_temp::<&'static str>(dbl_id()))
}

fn view_id() -> egui::Id {
    egui::Id::new("ddc.plan.dbl_view")
}

/// Plan: a double click on the mark of a section or elevation asks the shell for that view.
pub fn request_view(ctx: &egui::Context, id: i64) {
    ctx.data_mut(|d| d.insert_temp(view_id(), id));
}

/// Shell frame: the view a double click asked for.
pub fn take_view(ctx: &egui::Context) -> Option<i64> {
    ctx.data_mut(|d| d.remove_temp::<i64>(view_id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_outline_host_has_an_edit() {
        let roof = crate::editor::structx::ROOF_CODE;
        assert_eq!(boundary_host(&[Sel::Slab(3)]), Some(SketchHost::Slab(3)));
        assert_eq!(boundary_host(&[Sel::Body(BodyKind::Ceiling, 4)]), Some(SketchHost::Ceiling(4)));
        assert_eq!(boundary_host(&[Sel::Ext(roof, 5)]), Some(SketchHost::Roof(5)));
        assert_eq!(boundary_host(&[Sel::Wall(1)]), None);
        assert_eq!(boundary_host(&[Sel::Body(BodyKind::Beam, 1)]), None);
    }

    #[test]
    fn double_click_needs_exactly_one_element() {
        assert_eq!(dbl_command(&[Sel::Slab(1)]), Some("ctx.floor.sketch"));
        assert_eq!(dbl_command(&[Sel::Slab(1), Sel::Slab(2)]), None);
        assert_eq!(dbl_command(&[Sel::Wall(1)]), Some("ctx.wall.profile"));
        assert_eq!(dbl_command(&[Sel::Opening(1)]), None);
        assert_eq!(dbl_command(&[Sel::Ext(structx::STAIR_CODE, 1)]), Some(PROPS_SHOW));
        assert_eq!(dbl_command(&[]), None);
    }
}
