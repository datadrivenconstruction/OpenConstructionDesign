// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The name of an undo step made of journal entries: what was touched and what happened to it,
//! read from the kind of the entry (`wall_add`, `phase_rename`).

/// (start of the kind, i18n key of what it touches); the first match wins, so a longer start
/// stands before a shorter one.
const WHAT: &[(&str, &str)] = &[
    ("ai_option", "options.title"),
    ("ai_revert", "rail.model"),
    ("analytical", "rebar.an.title"),
    ("an_override", "rebar.an.title"),
    ("anno_drafting", "drafting_view.default_name"),
    ("anno_legend", "annot_text.legend.default_name"),
    ("anno_", "tab.view"),
    ("attachment", "hist.n_attach"),
    ("beam_", "tool.beam"),
    ("calc_", "hist.n_calc"),
    ("precise_sources", "hist.n_calc"),
    ("depth_settings", "hist.n_calc"),
    ("dependent_view", "tab.view"),
    ("norm_", "hist.n_calc"),
    ("category_", "cmd.data.classify"),
    ("ceiling_", "tool.ceiling"),
    ("check_rule", "hist.n_rule"),
    ("clash_status", "hist.n_clash"),
    ("clash_", "clash.title"),
    ("click_edit", "rail.model"),
    ("col_", "tool.column"),
    ("comp_", "tool.component"),
    ("mate_connectors", "tool.component"),
    ("constraint_", "hist.n_constraint"),
    ("country_value", "hvac_values.title"),
    ("hvac_", "hvac_values.title"),
    ("curtain_panel", "curtain_props.cw.panel"),
    ("curtain_", "e3d.cat.curtain"),
    ("datum_", "tool.grid"),
    ("default_views", "tab.view"),
    ("dim_", "fe.cons.dim"),
    ("doc_texts", "hist.n_doc"),
    ("drawing_set", "dset.dlg.title"),
    ("drawq_", "view_gfx.styles.title"),
    ("draw_", "dlg.dw.filter"),
    ("el_", "gen.pin.action"),
    ("elec_", "rgroup.elec"),
    ("elem_depth", "rail.model"),
    ("elem_type", "why.type"),
    ("family_", "fam_swap.row"),
    ("find_", "find_replace.title"),
    ("footing_", "rebar.host.footing"),
    ("freeform_", "elem.solid.one"),
    ("gap_rule", "hist.n_gap_rule"),
    ("grid_", "tool.grid"),
    ("group_", "sketch_edit.p_group"),
    ("host_opening", "e3d.cat.opening"),
    ("joint_", "joint.which"),
    ("level_", "sb.level"),
    ("load_", "struct_loads.title"),
    ("mass_", "elem.mass.one"),
    ("material_", "sp.material"),
    ("measure_", "scope.measure"),
    ("member_brace", "tool.brace"),
    ("member_truss", "tool.truss"),
    ("member_gridshell", "tool.gridshell"),
    ("member_system", "tool.beam_system"),
    ("member_", "why.type"),
    ("mep_", "v3d.cat.mep"),
    ("mesh_", "hist.n_mesh"),
    ("object_style", "view_gfx.styles.title"),
    ("opening_", "e3d.cat.opening"),
    ("option_", "options.title"),
    ("panel_system", "curtain_props.cw.panel"),
    ("param_", "fe.tab.params"),
    ("pparam_", "fe.tab.params"),
    ("phase_", "why.phase"),
    ("point_cloud", "hist.n_cloud"),
    ("project_", "data_export.info.title"),
    ("prop_", "props.title"),
    ("props_", "props.title"),
    ("purge_", "hist.n_unused"),
    ("railing_", "tool.railing"),
    ("ramp_", "tool.ramp"),
    ("rebar_", "rebar.title"),
    ("recipe_", "hist.n_recipe"),
    ("ref_plane", "tool.refplane"),
    ("requirements", "req.x.reqs"),
    ("roof_", "tool.roof"),
    ("room_", "tool.room"),
    ("saved_filters", "schm.ui.filters"),
    ("sched", "schv.browser"),
    ("scope_", "shv.scope"),
    ("shaft_", "tool.shaft"),
    ("sheet_", "shv.sheets"),
    ("shell_", "cmd.mass.shell"),
    ("site_", "rgroup.site"),
    ("slab_", "tool.floor"),
    ("soffit_", "cmd.arch.soffit"),
    ("solid_", "elem.solid.one"),
    ("src_", "rgroup.source"),
    ("trace_", "rgroup.source"),
    ("stair_", "tool.stair"),
    ("steel_", "hist.n_steel"),
    ("survey_point", "cmd.site.survey_point"),
    ("sweep_", "fe.solid.sweep"),
    ("tag_", "hist.n_tag"),
    ("taper_", "gen.rule.massing.taper.title"),
    ("topo_", "topo.default_name"),
    ("value_", "pe.value"),
    ("view_", "tab.view"),
    ("view3d_", "tab.view"),
    ("wall_opening", "e3d.cat.opening"),
    ("wall_option", "options.title"),
    ("wall_type", "xlc.wtype"),
    ("wall_", "xlc.wall"),
    ("work_planes", "snap.work_plane"),
    ("zone_", "tool.zone"),
];

/// The step name for a journal kind, `None` for a kind the table does not know.
pub(crate) fn of_kind(kind: &str) -> Option<String> {
    let (_, what) = WHAT.iter().find(|(start, _)| kind.starts_with(start))?;
    let verb = if kind.contains("_add") || kind.contains("_dup") {
        "hist.tool_add"
    } else if kind.contains("_delete") || kind.contains("_remove") {
        "hist.op_deleted"
    } else {
        "hist.op_changed"
    };
    Some(crate::tr(verb, &[("what", &crate::tr(what, &[]))]))
}

#[cfg(test)]
mod tests {
    /// Every kind the model writes to its journal has a name of its own: a new one turns this red.
    #[test]
    fn every_journal_kind_has_a_name() {
        let mut bad = vec![];
        let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../model/src")];
        let mut seen = 0;
        while let Some(dir) = dirs.pop() {
            for f in std::fs::read_dir(dir).unwrap() {
                let path = f.unwrap().path();
                let name = path.to_string_lossy().replace('\\', "/");
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if !name.ends_with(".rs") || name.ends_with("tests.rs") || name.contains("/tests") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let text = text.replace('\r', "");
                let code = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default();
                for call in [".op(", ".atomic("] {
                    for rest in code.split(call).skip(1) {
                        let Some(rest) = rest.trim_start().strip_prefix('"') else { continue };
                        let kind = rest.split('"').next().unwrap_or_default();
                        seen += 1;
                        if super::of_kind(kind).is_none() {
                            bad.push(format!("{name}: {kind}"));
                        }
                    }
                }
            }
        }
        assert!(seen > 300, "the scan found {seen} journal writes");
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
