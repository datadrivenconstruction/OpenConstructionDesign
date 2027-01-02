// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Modelling guides an agent reads before it works: plain text served as MCP resources
//! `ddc://skills/<id>`. No code runs from a guide; the texts live in `skills/` at the repo root.

/// The scheme of every guide address.
pub const URI_PREFIX: &str = "ddc://skills/";
/// A guide longer than this costs the agent more context than it saves.
pub const MAX_BYTES: usize = crate::limits::SKILL_BYTES.us();
pub const MIME: &str = "text/markdown";

pub struct Skill {
    pub id: &'static str,
    pub title: &'static str,
    /// What the agent sees in `resources/list` and chooses by: when this guide applies.
    pub description: &'static str,
    pub text: &'static str,
}

pub static SKILLS: &[Skill] = &[
    Skill {
        id: "structure",
        title: "Load-bearing structures",
        description: "Read first when drafting a structural system of members: lattice towers, masts, trusses, space frames, gridshells, arches, bridges, frames with connections.",
        text: include_str!("../../../skills/structure.md"),
    },
    Skill {
        id: "mep",
        title: "Building services networks",
        description: "Read first when drafting ducts, pipes, trays or the equipment they serve: ventilation, heating and cooling, water, drainage, sprinklers, process piping.",
        text: include_str!("../../../skills/mep.md"),
    },
    Skill {
        id: "safe_edits",
        title: "Safe edits of an existing model",
        description: "Read first when changing a model that already has content: add to it, move, resize, replace types, delete or fix findings without touching the rest.",
        text: include_str!("../../../skills/safe_edits.md"),
    },
];

impl Skill {
    pub fn uri(&self) -> String {
        format!("{URI_PREFIX}{}", self.id)
    }
}

pub fn find(id: &str) -> Option<&'static Skill> {
    SKILLS.iter().find(|s| s.id == id)
}

/// The guide an address names; `None` for any other address.
pub fn by_uri(uri: &str) -> Option<&'static Skill> {
    uri.strip_prefix(URI_PREFIX).and_then(find)
}

/// The guide an agent read first among the resource reads of one request, in their order:
/// the trigger oracle. Reads of other addresses do not count.
pub fn first_read<'a>(uris: impl IntoIterator<Item = &'a str>) -> Option<&'static str> {
    uris.into_iter().find_map(by_uri).map(|s| s.id)
}

/// Whether one trigger case held: a "yes" prompt must make its guide the first one read, a "no"
/// prompt must not.
pub fn trigger_holds(skill: &str, expect_yes: bool, first: Option<&str>) -> bool {
    (first == Some(skill)) == expect_yes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guides_are_small_and_complete() {
        for s in SKILLS {
            assert!(
                s.text.len() <= MAX_BYTES,
                "{}: {} bytes",
                s.id,
                s.text.len()
            );
            assert!(s.text.starts_with("# "), "{}: no title", s.id);
            for part in [
                "## When to use",
                "## Order of tools",
                "## Refusals and what to do",
            ] {
                assert!(s.text.contains(part), "{}: no {part}", s.id);
            }
            // the order the guides teach: read, propose in a group, check after it, look
            let at = |t: &str| s.text.find(t).unwrap_or_else(|| panic!("{}: no {t}", s.id));
            let last_check = s.text.rfind("`run_checks`").unwrap_or(0);
            assert!(at("query_elements") < at("changeset_begin"), "{}", s.id);
            assert!(at("changeset_begin") < at("changeset_commit"), "{}", s.id);
            assert!(
                at("changeset_commit") < last_check,
                "{}: no check after the writes",
                s.id
            );
            assert!(
                last_check < s.text.rfind("`view_snapshot`").unwrap_or(0),
                "{}",
                s.id
            );
            assert!(
                !s.description.is_empty() && s.description.len() <= 240,
                "{}",
                s.id
            );
        }
    }

    #[test]
    fn guides_name_only_tools_that_exist() {
        for s in SKILLS {
            for quoted in s.text.split('`').skip(1).step_by(2) {
                let name = quoted.split([' ', ':']).next().unwrap_or("");
                let snake =
                    name.contains('_') && name.chars().all(|c| c.is_ascii_lowercase() || c == '_');
                if snake || name == "clash" {
                    assert!(
                        crate::mcp::tools::find(name).is_some(),
                        "{}: `{name}` is no tool",
                        s.id
                    );
                }
            }
        }
        // `request_apply` takes no arguments: a guide must not ask for one
        let asks = crate::mcp::tools::find(crate::mcp::tools::REQUEST_APPLY).unwrap();
        assert!(crate::mcp::tools::validate(asks.name, &serde_json::json!({"note": "x"})).is_err());
        // the title and reason of a write are taken off where a tool has none
        assert_eq!(crate::mcp::tools::validate(asks.name, &serde_json::json!({"title": "x"})), Ok(()));
        assert!(SKILLS
            .iter()
            .all(|s| !s.text.contains("`request_apply` with")));
    }

    #[test]
    fn addresses_resolve() {
        for s in SKILLS {
            assert_eq!(by_uri(&s.uri()).map(|x| x.id), Some(s.id));
        }
        assert!(by_uri("ddc://skills/none").is_none());
        assert!(by_uri("file:///etc/passwd").is_none());
        assert_eq!(
            first_read([
                "ddc://other/x",
                "ddc://skills/mep",
                "ddc://skills/structure"
            ]),
            Some("mep")
        );
        assert!(trigger_holds("mep", true, Some("mep")));
        assert!(!trigger_holds("mep", true, Some("structure")));
        assert!(!trigger_holds("mep", false, Some("mep")));
        assert!(trigger_holds("mep", false, None));
    }
}

/// The English user manual, searched by `docs_lookup` beside the guides. A test keeps the list
/// equal to the folder.
pub static HELP: &[(&str, &str)] = &[
    ("ai_assistant", include_str!("../../ui/data/help/en/ai_assistant.md")),
    ("autosave", include_str!("../../ui/data/help/en/autosave.md")),
    ("big_files", include_str!("../../ui/data/help/en/big_files.md")),
    ("ceilings", include_str!("../../ui/data/help/en/ceilings.md")),
    ("checks_compare", include_str!("../../ui/data/help/en/checks_compare.md")),
    ("clash", include_str!("../../ui/data/help/en/clash.md")),
    ("cli_mcp", include_str!("../../ui/data/help/en/cli_mcp.md")),
    ("clipboard", include_str!("../../ui/data/help/en/clipboard.md")),
    ("columns_beams", include_str!("../../ui/data/help/en/columns_beams.md")),
    ("command_palette", include_str!("../../ui/data/help/en/command_palette.md")),
    ("components", include_str!("../../ui/data/help/en/components.md")),
    ("coordinates", include_str!("../../ui/data/help/en/coordinates.md")),
    ("curtain_walls", include_str!("../../ui/data/help/en/curtain_walls.md")),
    ("detailing", include_str!("../../ui/data/help/en/detailing.md")),
    ("dimensions", include_str!("../../ui/data/help/en/dimensions.md")),
    ("doors_windows", include_str!("../../ui/data/help/en/doors_windows.md")),
    ("edit_annotations", include_str!("../../ui/data/help/en/edit_annotations.md")),
    ("electrical", include_str!("../../ui/data/help/en/electrical.md")),
    ("erp_link", include_str!("../../ui/data/help/en/erp_link.md")),
    ("export", include_str!("../../ui/data/help/en/export.md")),
    ("families", include_str!("../../ui/data/help/en/families.md")),
    ("files_projects", include_str!("../../ui/data/help/en/files_projects.md")),
    ("first_start", include_str!("../../ui/data/help/en/first_start.md")),
    ("floors", include_str!("../../ui/data/help/en/floors.md")),
    ("getting_started", include_str!("../../ui/data/help/en/getting_started.md")),
    ("grids", include_str!("../../ui/data/help/en/grids.md")),
    ("groups_pins", include_str!("../../ui/data/help/en/groups_pins.md")),
    ("import_cad", include_str!("../../ui/data/help/en/import_cad.md")),
    ("import_ifc", include_str!("../../ui/data/help/en/import_ifc.md")),
    ("import_pdf", include_str!("../../ui/data/help/en/import_pdf.md")),
    ("import_rvt", include_str!("../../ui/data/help/en/import_rvt.md")),
    ("interface", include_str!("../../ui/data/help/en/interface.md")),
    ("levels", include_str!("../../ui/data/help/en/levels.md")),
    ("linked_models", include_str!("../../ui/data/help/en/linked_models.md")),
    ("mass_booleans", include_str!("../../ui/data/help/en/mass_booleans.md")),
    ("mass_by_face", include_str!("../../ui/data/help/en/mass_by_face.md")),
    ("masses", include_str!("../../ui/data/help/en/masses.md")),
    ("materials", include_str!("../../ui/data/help/en/materials.md")),
    ("measuring_3d", include_str!("../../ui/data/help/en/measuring_3d.md")),
    ("mep", include_str!("../../ui/data/help/en/mep.md")),
    ("mep_equipment", include_str!("../../ui/data/help/en/mep_equipment.md")),
    ("mep_systems", include_str!("../../ui/data/help/en/mep_systems.md")),
    ("modify", include_str!("../../ui/data/help/en/modify.md")),
    ("navigation_2d", include_str!("../../ui/data/help/en/navigation_2d.md")),
    ("navigation_3d", include_str!("../../ui/data/help/en/navigation_3d.md")),
    ("openings_shafts", include_str!("../../ui/data/help/en/openings_shafts.md")),
    ("parameters", include_str!("../../ui/data/help/en/parameters.md")),
    ("phases", include_str!("../../ui/data/help/en/phases.md")),
    ("plumbing", include_str!("../../ui/data/help/en/plumbing.md")),
    ("printing", include_str!("../../ui/data/help/en/printing.md")),
    ("query_bulk", include_str!("../../ui/data/help/en/query_bulk.md")),
    ("roofs", include_str!("../../ui/data/help/en/roofs.md")),
    ("rooms_areas", include_str!("../../ui/data/help/en/rooms_areas.md")),
    ("schedules", include_str!("../../ui/data/help/en/schedules.md")),
    ("scripts", include_str!("../../ui/data/help/en/scripts.md")),
    ("section_box", include_str!("../../ui/data/help/en/section_box.md")),
    ("section_face", include_str!("../../ui/data/help/en/section_face.md")),
    ("sections_elevations", include_str!("../../ui/data/help/en/sections_elevations.md")),
    ("selection", include_str!("../../ui/data/help/en/selection.md")),
    ("shape_edit", include_str!("../../ui/data/help/en/shape_edit.md")),
    ("sheets", include_str!("../../ui/data/help/en/sheets.md")),
    ("shortcuts", include_str!("../../ui/data/help/en/shortcuts.md")),
    ("snaps", include_str!("../../ui/data/help/en/snaps.md")),
    ("stairs_railings", include_str!("../../ui/data/help/en/stairs_railings.md")),
    ("structure", include_str!("../../ui/data/help/en/structure.md")),
    ("tags_text", include_str!("../../ui/data/help/en/tags_text.md")),
    ("topography", include_str!("../../ui/data/help/en/topography.md")),
    ("undo_history", include_str!("../../ui/data/help/en/undo_history.md")),
    ("units", include_str!("../../ui/data/help/en/units.md")),
    ("views_3d", include_str!("../../ui/data/help/en/views_3d.md")),
    ("visibility", include_str!("../../ui/data/help/en/visibility.md")),
    ("wall_joins", include_str!("../../ui/data/help/en/wall_joins.md")),
    ("wall_layers", include_str!("../../ui/data/help/en/wall_layers.md")),
    ("wall_profile", include_str!("../../ui/data/help/en/wall_profile.md")),
    ("walls", include_str!("../../ui/data/help/en/walls.md")),
    ("warnings", include_str!("../../ui/data/help/en/warnings.md")),
    ("web_editor", include_str!("../../ui/data/help/en/web_editor.md")),
    ("whats_new", include_str!("../../ui/data/help/en/whats_new.md")),
    ("whats_new_2", include_str!("../../ui/data/help/en/whats_new_2.md")),
    ("workspaces", include_str!("../../ui/data/help/en/workspaces.md")),
    ("xlsx_sync", include_str!("../../ui/data/help/en/xlsx_sync.md")),
];
