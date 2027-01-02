// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Severity of a status line, set by the code that raises it instead of guessed from its words.
use crate::editor::{Editor, Sel};
use ddc_ui::notify::Level;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Plain news.
    Info,
    /// Done in part, or done with a caveat.
    Warning,
    /// The action was declined before it changed anything.
    Refusal,
    /// The action failed.
    Error,
}

impl Severity {
    fn rank(self) -> u8 {
        match self {
            Severity::Info => 0,
            Severity::Warning => 1,
            Severity::Refusal => 2,
            Severity::Error => 3,
        }
    }

    pub fn level(self) -> Level {
        match self {
            Severity::Info => Level::Info,
            Severity::Warning | Severity::Refusal => Level::Warning,
            Severity::Error => Level::Error,
        }
    }
}

/// Railings set free, told by the next settle and, when the caller then replaces the status,
/// once more by the one after it.
#[derive(Default)]
pub(crate) struct Kept {
    n: usize,
    told: bool,
}

impl Kept {
    pub(crate) fn new(n: usize) -> Kept {
        Kept { n, told: false }
    }
}

/// Railings whose edge is gone, as a sentence; None when there are none.
pub fn loose_text(n: usize) -> Option<String> {
    (n > 0).then(|| crate::tr("railing.edge_gone", &[("n", &n.to_string())]))
}

/// Command of the toast button that selects what [`left_open_text`] tells of.
pub const SELECT_LEFT: &str = "edit.select_left";

/// Open corners a message names one by one; the others are counted.
const LEFT_NAMED: usize = 3;

/// The open corners and pinned beams a wall move or a pulled end left, as a sentence; None when there are none.
pub fn left_open_text(left: &[(i64, ddc_model::Stayed)]) -> Option<String> {
    use ddc_model::Stayed;
    let text = left.iter().take(LEFT_NAMED).map(|&(wall, why)| {
        let key = match why {
            Stayed::Pinned => "edit_status.corner.pinned",
            Stayed::JoinOff => "edit_status.corner.join_off",
            Stayed::NoRoom => "edit_status.corner.no_room",
            Stayed::PinnedHosted => "edit_status.corner.pinned_hosted",
            Stayed::Curved => "edit_status.corner.curved",
            Stayed::PinnedBeam => "edit_status.corner.pinned_beam",
            Stayed::Grouped => "edit_status.corner.grouped",
            Stayed::GroupedBeam => "edit_status.corner.grouped_beam",
            Stayed::AboveTop => "edit_status.opening.above_top",
            Stayed::OffEnd => "edit_status.corner.off_end",
        };
        crate::tr(key, &[("id", wall.to_string().as_str())])
    });
    let rest = left.len().saturating_sub(LEFT_NAMED);
    let more = (rest > 0).then(|| crate::tr("req.more", &[("n", &rest.to_string())]));
    (!left.is_empty()).then(|| text.chain(more).collect::<Vec<_>>().join("; "))
}

fn left_sel(&(id, why): &(i64, ddc_model::Stayed)) -> Option<Sel> {
    use ddc_model::Stayed;
    let table = match why {
        Stayed::PinnedBeam | Stayed::GroupedBeam => "beam",
        Stayed::AboveTop => "opening",
        _ => "wall",
    };
    crate::section_view::sel_of(table, id)
}

/// The elements the last message about open corners was of, without those deleted since.
fn still_left(ed: &Editor) -> Vec<Sel> {
    let there = |s: &Sel| {
        crate::clip_tools::sel_item(*s).is_some_and(|(table, id)| {
            let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)");
            ed.model.sql().query_row(&sql, [id], |r| r.get(0)).unwrap_or(false)
        })
    };
    ed.corner_left.iter().copied().filter(there).collect()
}

fn select_left(a: &mut crate::shell::EditorApp) {
    let left = still_left(&a.ed);
    if left.is_empty() {
        a.ed.status = Some(crate::tr("clip.nothing_selected", &[]));
        return;
    }
    a.ed.selection = left;
}

pub fn register(a: &mut crate::shell::EditorApp) {
    a.register_command(SELECT_LEFT, select_left);
}

impl Editor {
    /// Keeps what an edit left open for the next status line, its toast with the button to select it.
    pub(crate) fn note_corners(&mut self, left: &[(i64, ddc_model::Stayed)]) {
        self.corner_note = left_open_text(left).map(|t| (t, false));
        if !left.is_empty() {
            self.corner_left = left.iter().filter_map(left_sel).collect();
        }
    }

    /// Sets the status line with an explicit severity. Saying the same text again still toasts.
    pub fn say(&mut self, sev: Severity, msg: impl Into<String>) {
        let mut m = msg.into();
        let mut sev = sev;
        // a room warning of this step that is not yet in the line joins the new text
        if let Some(rooms) = self.room_watch.take_pending() {
            (m, sev) = fold_rooms(m, sev, &rooms);
            self.room_watch.remember_written(rooms);
        }
        self.status_sev = Some((sev, m.clone()));
        self.status = Some(m);
        self.status_seq += 1;
        self.refused += u64::from(sev.rank() >= Severity::Refusal.rank());
    }

    /// End of a step: a room warning that a plain `status` assignment replaced or cleared is put
    /// back, never lost and never below Warning. Also puts back, once, the note the previous
    /// settle wrote when the caller replaced the status after it.
    pub fn settle_status(&mut self) {
        self.settle_rooms();
        if let Some(text) = loose_text(self.loose_rails.n) {
            self.loose_rails = Kept { n: if self.loose_rails.told { 0 } else { self.loose_rails.n }, told: true };
            self.put_note(text);
        }
        let left = self.model.take_gap_copy().left.len();
        if left > 0 {
            self.gaps_left = Kept::new(left);
        }
        if self.gaps_left.n > 0 {
            let text = crate::tr("gap_rule.left", &[("n", &self.gaps_left.n.to_string())]);
            self.gaps_left = Kept { n: if self.gaps_left.told { 0 } else { self.gaps_left.n }, told: true };
            self.put_note(text);
        }
        if let Some((text, told)) = self.corner_note.take() {
            if !told {
                self.corner_note = Some((text.clone(), true));
            }
            self.status_cmd = self.status_cmd.or(Some(SELECT_LEFT));
            self.put_note(text);
        }
    }

    fn put_note(&mut self, text: String) {
        let cur = self.status_severity().unwrap_or(Severity::Info);
        let sev = if cur.rank() > Severity::Warning.rank() { cur } else { Severity::Warning };
        let m = match self.status.take() {
            Some(s) if s.contains(&text) => s,
            Some(s) if !s.is_empty() => format!("{s} \u{b7} {text}"),
            _ => text,
        };
        self.status_sev = Some((sev, m.clone()));
        self.status = Some(m);
    }

    fn settle_rooms(&mut self) {
        // a note put back from `written` is not remembered again: the chrome settles every frame
        let (rooms, fresh) = match self.room_watch.take_pending() {
            Some(r) => (r, true),
            None => match self.room_watch.take_written() {
                Some(r) => (r, false),
                None => return,
            },
        };
        let sev = self.status_severity().unwrap_or(Severity::Info);
        let (m, sev) = match self.status.take() {
            Some(cur) => fold_rooms(cur, sev, &rooms),
            None => (crate::tr("room_status.open", &[("room", &rooms)]), Severity::Warning),
        };
        self.status_sev = Some((sev, m.clone()));
        self.status = Some(m);
        if fresh {
            self.room_watch.remember_written(rooms);
        }
    }

    /// Marks the status line as the result of the op just committed, so its toast offers Undo
    /// for that history entry. Call right after the op; nothing on top, nothing offered.
    pub fn offer_undo(&mut self) {
        self.undo_offer = self.top_entry();
    }

    /// Severity set for the current status text; a later plain assignment drops it.
    pub fn status_severity(&self) -> Option<Severity> {
        match (&self.status_sev, &self.status) {
            (Some((s, t)), Some(cur)) if t == cur => Some(*s),
            _ => None,
        }
    }
}

/// `text` with the room note appended unless it already says so; severity at least Warning.
fn fold_rooms(text: String, sev: Severity, rooms: &str) -> (String, Severity) {
    let open = crate::tr("room_status.open", &[("room", rooms)]);
    let note = crate::tr("room_status.fold", &[("room", rooms)]);
    let sev = if sev.rank() > Severity::Warning.rank() {
        sev
    } else {
        Severity::Warning
    };
    if text.contains(&open) || text.contains(&note) {
        return (text, sev);
    }
    if text.is_empty() {
        return (open, sev);
    }
    (format!("{text} \u{b7} {note}"), sev)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deleted_room_editor() -> Editor {
        let (mut e, walls, _) = crate::room_watch::tests::square_room();
        e.selection = vec![crate::editor::Sel::Wall(walls[0])];
        e.delete_selection();
        e
    }

    /// A wall named in a message and deleted after it is not selected by its button.
    #[test]
    fn the_button_selects_only_what_is_still_there() {
        let (mut e, walls, _) = crate::room_watch::tests::square_room();
        let why = ddc_model::Stayed::Pinned;
        e.note_corners(&[(walls[0], why), (walls[1], why)]);
        assert_eq!(still_left(&e), vec![Sel::Wall(walls[0]), Sel::Wall(walls[1])]);
        e.selection = vec![Sel::Wall(walls[0])];
        e.delete_selection();
        assert_eq!(still_left(&e), vec![Sel::Wall(walls[1])]);
        e.undo();
        assert_eq!(still_left(&e).len(), 2);
    }

    fn fold_note() -> String {
        crate::tr("room_status.fold", &[("room", "101")])
    }

    #[test]
    fn room_warning_shown_when_status_empty() {
        let mut e = deleted_room_editor();
        e.status = None;
        e.settle_status();
        let s = e.status.clone().unwrap();
        assert!(s.contains("101"), "{s}");
        assert_eq!(e.status_severity(), Some(Severity::Warning));
    }

    #[test]
    fn replaced_info_status_gets_the_note() {
        let mut e = deleted_room_editor();
        e.status = Some("moved".into());
        e.settle_status();
        let s = e.status.clone().unwrap();
        assert!(s.starts_with("moved") && s.contains(&fold_note()), "{s}");
        assert_eq!(e.status_severity(), Some(Severity::Warning));
    }

    #[test]
    fn error_status_keeps_error_and_room_note() {
        let mut e = deleted_room_editor();
        e.status = Some("boom".into());
        e.status_sev = Some((Severity::Error, "boom".into()));
        e.settle_status();
        let s = e.status.clone().unwrap();
        assert!(s.starts_with("boom") && s.contains(&fold_note()), "{s}");
        assert_eq!(e.status_severity(), Some(Severity::Error));
    }

    #[test]
    fn folded_plain_error_not_downgraded() {
        let mut e = deleted_room_editor();
        e.say(Severity::Error, "boom");
        e.room_watch.set_pending_for_test("101");
        e.settle_status();
        assert_eq!(e.status_severity(), Some(Severity::Error));
        assert!(e.status.clone().unwrap().contains(&fold_note()));
    }

    #[test]
    fn next_say_takes_the_pending_warning() {
        let mut e = deleted_room_editor();
        // the delete's own line took the note; a later reload of the step leaves it pending
        e.room_watch.set_pending_for_test("101");
        // no settle: a headless run
        e.say(Severity::Info, "next");
        let s = e.status.clone().unwrap();
        assert!(s.contains(&fold_note()), "{s}");
        assert_eq!(e.status_severity(), Some(Severity::Warning));
        assert!(e.room_watch.take_pending().is_none());
    }

    #[test]
    fn note_written_by_settle_returns_once_after_a_replaced_status() {
        let mut e = deleted_room_editor();
        e.room_watch.set_pending_for_test("101");
        e.status = Some("moved".into());
        e.settle_status();
        e.status = Some("later".into());
        e.settle_status();
        let s = e.status.clone().unwrap();
        assert!(s.starts_with("later") && s.contains(&fold_note()), "{s}");
        e.status = Some("again".into());
        e.settle_status();
        assert_eq!(e.status.as_deref(), Some("again"));
    }

    #[test]
    fn a_new_edit_forgets_the_old_note() {
        let (mut e, walls, _) = crate::room_watch::tests::square_room();
        e.selection = vec![crate::editor::Sel::Wall(walls[0])];
        e.delete_selection();
        e.status = Some("moved".into());
        e.settle_status();
        e.undo();
        e.status = Some("undone".into());
        e.settle_status();
        assert_eq!(e.status.as_deref(), Some("undone"));
    }

    #[test]
    fn severity_maps_to_toast_level() {
        assert_eq!(Severity::Info.level(), Level::Info);
        assert_eq!(Severity::Warning.level(), Level::Warning);
        assert_eq!(Severity::Refusal.level(), Level::Warning);
        assert_eq!(Severity::Error.level(), Level::Error);
    }

    #[test]
    fn say_sets_text_severity_and_bumps_the_counter() {
        let mut ed = Editor::new_in_memory().unwrap();
        let n = ed.status_seq;
        ed.say(Severity::Refusal, "x");
        assert_eq!(ed.status.as_deref(), Some("x"));
        assert_eq!(ed.status_severity(), Some(Severity::Refusal));
        ed.say(Severity::Refusal, "x");
        assert_eq!(ed.status_seq, n + 2);
    }

    #[test]
    fn a_plain_assignment_drops_the_stale_severity() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.say(Severity::Error, "boom");
        ed.status = Some("other".into());
        assert_eq!(ed.status_severity(), None);
    }
}
