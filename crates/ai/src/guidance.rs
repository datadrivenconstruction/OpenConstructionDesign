// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How an agent works on a model, said once for every way in: the MCP server's instructions,
//! `ddc tool help workflow`, `ddc tool list` and the answers of write calls on the command line
//! all use these texts, so the quality of a model does not depend on how the agent reached it.

/// The working method, in the words of the tools that exist in every way in.
pub const STAGES: &str = "Work in stages and look at every result before the next stage. \
1. Cut the work into stages of one concern each (shell, openings, rooms, services), a few elements at a time, never the whole building in one call. \
2. Do one stage with one write call, or one batch of related writes. \
3. Check it at once: run_checks, and check_layout or check_drawings where they apply. \
4. Look at it: render_3d and render_plan give a picture; on the command line `ddc render <project>` writes one without a window. Do not go on before you have looked at the picture. \
5. Correct what the picture or the checks show with the same tools (move, resize, delete), then start the next stage. \
A model built in one pass without looking at it is worse than one built in steps with pictures. \
From a floor plan drawing take everything it shows, not only walls, openings and rooms: the hinge and swing of every door (hinge, opens_into), furniture and sanitary ware (place_fixtures), stairs, terraces, porches and railings (curved edges with {\"arc\": [x, y]} points, curved walls with bulge). \
Then compare: check_layout with inventory and expect (the room schedule), and place_underlay with compare true; do not say done before you told the person the differences it lists.";

/// The same method on the command line, where a stage is a project file.
pub const STAGES_CLI: &str = "On the command line a stage is a project file. \
Write: ddc tool <tool> '<json>' --project stage1.ddc --out stage2.ddc (several related writes: ddc tool --batch calls.json --project ... --out ...). \
Check: ddc tool run_checks --project stage2.ddc. \
Look: ddc render stage2.ddc (3D) and ddc render stage2.ddc --plan \"Level 1\" (plan) write a PNG without a window; open the PNG and look at it. \
Correct with the same tools into stage3.ddc. Never write the next stage before you have checked and looked at this one.";

/// What to do after a write that was saved to `out`: the check, the pictures and the next stage.
pub fn next_steps(out: &str) -> Vec<String> {
    vec![
        format!("check: ddc tool run_checks --project {out}"),
        format!("look: ddc render {out}   (and ddc render {out} --plan \"<level>\"), then open the PNG and look at it"),
        format!("next stage: correct what you saw, or add the next part: ddc tool <tool> '<json>' --project {out} --out <next>.ddc"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_method_names_the_check_the_picture_and_the_correction() {
        for t in [STAGES, STAGES_CLI] {
            assert!(t.contains("run_checks"), "{t}");
            assert!(t.to_lowercase().contains("look"), "{t}");
        }
        assert!(STAGES.contains("render_3d") && STAGES.contains("ddc render"));
        assert!(STAGES_CLI.contains("ddc render"));
    }

    #[test]
    fn next_steps_use_the_saved_file() {
        let s = next_steps("house2.ddc").join("\n");
        assert!(s.contains("run_checks --project house2.ddc"));
        assert!(s.contains("ddc render house2.ddc"));
    }
}
