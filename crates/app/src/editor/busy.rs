// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Whether the editor is busy with input: a tool (including structural (`model_tool`), terrain, roof edges,
//! bodies), a drag, number entry, sketch and mass modes.
//! Space/Enter quick commands fire only when it is not busy.
use super::Editor;

impl Editor {
    /// A drawing tool holds the plan input (a click places, it does not select). Every reader
    /// asks this, not the wall tool's mode: `WallSession` changes only this body.
    pub fn tool_armed(&self) -> bool {
        self.ix.draws()
    }

    /// The wall tool's drawing mode (`Select` when none is armed): the wall session's kind.
    /// Another drawing session draws a chain: `Polyline` (options and previews follow it).
    pub fn wall_mode(&self) -> crate::wall_tool::Mode {
        use crate::wall_tool::Mode;
        if let Some(m) = crate::interact::sessions::arch::wall_kind(self) {
            return m;
        }
        match self.tool.mode {
            Mode::Select if self.tool_armed() => Mode::Polyline,
            m => m,
        }
    }

    /// The draft the wall engine draws on (chain, typed input, rectangle corner): the drawing
    /// session's (`Interaction::draft`), empty when none draws.
    pub fn wall_draft(&self) -> &crate::wall_tool::WallDraft {
        self.ix.draft()
    }

    pub fn wall_draft_mut(&mut self) -> &mut crate::wall_tool::WallDraft {
        self.ix.draft_mut()
    }

    /// No chain, typed number or corner in the drawing session.
    pub fn wall_idle(&self) -> bool {
        self.tool.is_idle_in(self.ix.draft())
    }

    /// The point the wall engine places now (snap, ortho, angle lock of the draft).
    pub fn wall_snapped(&self) -> ddc_geom::V2 {
        self.tool.snapped_in(self.ix.draft())
    }

    /// The text typed on the canvas and whether it cannot be read as it stands.
    pub fn typed_text(&self) -> Option<(&str, bool)> {
        use crate::units::{parse_typed, typed_unfinished};
        let (u, mark) = (self.tool.units, self.tool.mark);
        let (s, bad) = if self.opening_mode {
            (self.otool.input.as_str(), self.otool.typed_bad())
        } else if let Some(t) = &self.mass {
            (t.input.as_str(), t.refusal().is_some())
        } else if let Some(tool) = self.topo.tool {
            let s = self.topo.input.as_str();
            (s, crate::topo::typed_value(tool, s, u).is_err())
        } else {
            let dr = self.wall_draft();
            if let Some(s) = dr.side.as_ref().filter(|s| !s.text.is_empty() || dr.input.is_empty()) {
                return (!s.text.is_empty()).then(|| (s.text.as_str(), self.side_label().is_some_and(|l| l.1)));
            }
            (dr.input.as_str(), parse_typed(&dr.typed(), u, mark).is_err())
        };
        (!s.is_empty()).then(|| (s, bad && !typed_unfinished(s)))
    }

    /// The typed text with what it is read as, for the cursor and the status line: a length also
    /// in project units, a pair or an angle as typed.
    pub fn typed_label(&self) -> Option<(String, bool)> {
        let dr = self.wall_draft();
        if let Some((side, bad)) = self.side_label() {
            let line = dr.typed();
            return Some((if line.is_empty() { side } else { format!("{line} \u{b7} {side}") }, bad));
        }
        if !dr.tail.is_empty() {
            let bad = self.typed_text().is_some_and(|t| t.1);
            return Some((format!("{}\u{258f}{}", dr.input, dr.tail), bad));
        }
        let (s, bad) = self.typed_text()?;
        if let (false, Some(t)) = (self.opening_mode, &self.mass) {
            return t.typed_label().map(|l| (l, bad));
        }
        if let (false, Some(l)) = (self.opening_mode, crate::topo::typed_label(self)) {
            return Some((l, bad));
        }
        let (u, mark) = (self.tool.units, if self.opening_mode { self.otool.mark } else { self.tool.mark });
        let length = crate::units::parse_typed_signed(s, u, mark).is_ok();
        Some((if length { crate::units::typed_reading(s, u, mark) } else { format!("{s}\u{258f}") }, bad))
    }

    /// Does Esc still have something to take back inside the drawing tool: the typed text, the
    /// held angle, a point, an outline? Only after that it leaves the tool.
    pub fn esc_steps(&self) -> bool {
        self.typed_text().is_some()
            || self.wall_draft().side.is_some()
            || !self.wall_draft().tail.is_empty()
            || self.wall_draft().lock_angle.is_some()
            || self.tool.esc_takes_point(self.wall_draft())
            || self.model_tool().is_some_and(|t| !t.pts.is_empty() || !t.picked.is_empty())
            || crate::interact::sessions::modify::tool(self).is_some_and(|t| t.esc_takes())
            || self.mass.as_ref().is_some_and(|t| !t.pts.is_empty())
            || (self.topo.tool.is_some() && !self.topo.pts.is_empty())
            || crate::annot_text::drawn()
            || crate::solid_tools::drawn()
    }

    /// The text a running tool holds: a drawing tool's or that of Move, Copy, Rotate and the like.
    pub fn value_text(&self) -> Option<&str> {
        let modify = || crate::interact::sessions::modify::tool(self).map(|t| t.input.as_str());
        self.typed_text().map(|t| t.0).or_else(modify).filter(|s| !s.is_empty())
    }

    /// A value is being typed: its letters are units, never the start of a command.
    pub fn typing_value(&self) -> bool {
        self.value_text().is_some()
            || self.grip.typing.as_ref().is_some_and(|t| !t.1.is_empty())
            || crate::sel_dims::typing_in(self).is_some_and(|t| !t.1.is_empty())
    }

    /// A tool holds something begun, which a click on a list row must not drop or disturb.
    pub(crate) fn draft_begun(&self) -> bool {
        !self.wall_idle() || self.esc_steps() || self.sketch.is_some() || self.shape.is_some()
    }

    /// Would a digit typed now begin a value?
    pub fn takes_value(&self) -> bool {
        self.is_busy() || self.grip.active.is_some() || self.grip.typing.is_some() || crate::sel_dims::typing_in(self).is_some()
    }

    /// A half-typed distance or grip value ends when something else is selected (plan, browser,
    /// tree, 3D): it was meant for the element it was opened on.
    pub fn drop_left_values(&mut self) {
        if crate::sel_dims::typing().is_some() && crate::sel_dims::typing_in(self).is_none() {
            crate::sel_dims::set_typing(None);
        }
        if self.grip.typing.is_some() && self.grip.active.is_none() && self.grip.last.is_some() && !crate::grips::last_here(self) {
            self.grip.typing = None;
        }
    }

    /// Input is in progress inside the editor (Enter/Space belong to it, not to quick commands).
    pub fn is_busy(&self) -> bool {
        self.tool_armed()
            || self.opening_mode
            || self.section_tool().is_some()
            || self.model_tool().is_some()
            || self.grip.typing.is_some()
            || self.drag.is_some()
            || self.vdrag.is_some()
            || self.mass.is_some()
            || self.sketch.is_some()
            || self.shape.is_some()
            || self.topo.tool.is_some()
            || crate::roof_edge_tools::armed()
            || crate::solid_tools::busy()
            || crate::annot_text::busy()
            || self.ix.session_id().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wall_tool::Mode;

    #[test]
    fn esc_in_an_idle_tool_returns_to_select() {
        use crate::wall_tool::{Event, Key};
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Polyline);
        ed.handle(Event::Key(Key::Escape));
        assert_eq!(ed.wall_mode(), Mode::Select);
        // with a chain in progress the first Esc only finishes it
        ed.set_mode(Mode::Polyline);
        ed.handle(Event::Click(ddc_geom::v2(0.0, 0.0)));
        assert!(!ed.wall_idle());
        ed.handle(Event::Key(Key::Escape));
        assert_eq!(ed.wall_mode(), Mode::Polyline);
        ed.handle(Event::Key(Key::Escape));
        assert_eq!(ed.wall_mode(), Mode::Select);
    }

    #[test]
    fn opening_a_model_leaves_the_drawing_tool() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Polyline);
        ed.replace_model(ddc_model::Model::open(":memory:").unwrap())
            .unwrap();
        assert_eq!(ed.wall_mode(), Mode::Select);
        assert!(!ed.is_busy());
    }

    #[test]
    fn busy_in_tools_and_modes() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Select);
        assert!(!ed.is_busy());
        ed.set_mode(Mode::Polyline);
        assert!(ed.is_busy());
        ed.set_mode(Mode::Select);
        assert!(!ed.is_busy());
        ed.opening_mode = true;
        assert!(ed.is_busy());
        ed.opening_mode = false;
        ed.grip.typing = Some((0, "12".into()));
        assert!(ed.is_busy());
        ed.grip.typing = None;
        assert!(!ed.is_busy());
        ed.topo.tool = Some(crate::topo::Tool::Points);
        assert!(ed.is_busy());
        ed.topo.tool = None;
        assert!(!ed.is_busy());
    }
}
