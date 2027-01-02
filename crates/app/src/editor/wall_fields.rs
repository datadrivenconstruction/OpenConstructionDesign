// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The values typed while walls are drawn, in plan and 3D alike: Tab goes from the length to the
//! angle, the height and the offset and back; W takes the next wall type. A height or an offset
//! holds at once, so the draft shows it, and stays as in the option bar.
use super::Editor;
use crate::interact::sessions::arch;
use crate::status::Severity;
use crate::units::{parse_typed_signed, sized, typed_error_text, typed_reading, typed_unfinished, DecimalMark, PAIR_SEP};
use crate::wall_tool::{Event, Key, Mode, Side, SideField};

/// (floor, limit) of a wall height and of its offset from the drawn line, m.
pub const HEIGHT: (f64, f64) = (0.1, 100.0);
pub const OFFSET: (f64, f64) = (-10.0, 10.0);

impl SideField {
    pub fn label_key(self) -> &'static str {
        match self {
            SideField::Height => "opt.height",
            SideField::Offset => "opt.wall_offset",
        }
    }

    fn range(self) -> (f64, f64) {
        match self {
            SideField::Height => HEIGHT,
            SideField::Offset => OFFSET,
        }
    }
}

impl Editor {
    fn side_slot(&mut self, f: SideField) -> &mut f64 {
        match f {
            SideField::Height => &mut self.height,
            SideField::Offset => &mut self.wall_offset,
        }
    }

    fn side_value(&self, s: &Side) -> Result<f64, String> {
        let (u, mark) = (self.tool.units, self.tool.mark);
        let v = parse_typed_signed(&s.text, u, mark).map_err(|e| typed_error_text(&e, &s.text, mark == DecimalMark::Comma))?;
        let v = sized(&s.text, v, u)?;
        let (lo, hi) = s.field.range();
        if (lo..=hi).contains(&v) {
            return Ok(v);
        }
        let n = |v: f64| crate::units::format_length(v, u);
        Err(format!("{}: {} \u{2026} {}", crate::tr(s.field.label_key(), &[]), n(lo), n(hi)))
    }

    /// The value at work with its name, and whether it cannot be read as it stands.
    pub(super) fn side_label(&self) -> Option<(String, bool)> {
        let s = self.wall_draft().side.as_ref()?;
        let name = crate::tr(s.field.label_key(), &[]);
        if s.text.is_empty() {
            let now = crate::units::format_length(s.was, self.tool.units);
            return Some((format!("{name} {now}\u{258f}"), false));
        }
        let bad = self.side_value(s).is_err() && !typed_unfinished(&s.text);
        Some((format!("{name} {}", typed_reading(&s.text, self.tool.units, self.tool.mark)), bad))
    }

    /// What Tab goes to now, as the key of its name; `None` while it steps through the snaps.
    pub(crate) fn next_field_key(&self) -> Option<&'static str> {
        let dr = self.wall_draft();
        let line = self.wall_mode() == Mode::Polyline && !self.tool.arc;
        Some(match &dr.side {
            Some(s) if s.field == SideField::Height && !self.tool.curtain => SideField::Offset.label_key(),
            Some(_) if line => "props.length",
            Some(_) => "ix.hint.value",
            None if dr.typed().is_empty() => return None,
            None if line && (!dr.tail.is_empty() || !dr.input.contains(['<', PAIR_SEP])) => "ix.snap.angle",
            None => SideField::Height.label_key(),
        })
    }

    fn open_side(&mut self, field: SideField) {
        let was = *self.side_slot(field);
        self.wall_draft_mut().side = Some(Side { field, text: String::new(), was });
    }

    /// The typed height or offset holds while it can be read, else the one before it.
    fn side_live(&mut self) {
        let Some(s) = self.wall_draft().side.clone() else { return };
        *self.side_slot(s.field) = self.side_value(&s).unwrap_or(s.was);
    }

    /// Ends the value at work; one that cannot be read stays and says why.
    fn close_side(&mut self) -> bool {
        let Some(s) = self.wall_draft().side.clone() else { return true };
        if !s.text.trim().is_empty() {
            if let Err(why) = self.side_value(&s) {
                self.say(Severity::Refusal, why);
                return false;
            }
        }
        self.wall_draft_mut().side = None;
        true
    }

    /// Gives up the value at work; one set elsewhere meanwhile, as in the option bar, stays.
    pub(crate) fn drop_side(&mut self) {
        if let Some(s) = self.wall_draft_mut().side.take() {
            let typed = self.side_value(&s).unwrap_or(s.was);
            let slot = self.side_slot(s.field);
            if *slot == typed {
                *slot = s.was;
            }
        }
    }

    fn next_field(&mut self) -> bool {
        let line = self.wall_mode() == Mode::Polyline && !self.tool.arc;
        if let Some(f) = self.wall_draft().side.as_ref().map(|s| s.field) {
            if self.close_side() {
                if f == SideField::Height && !self.tool.curtain {
                    self.open_side(SideField::Offset);
                } else if line {
                    // back at the length, with the angle kept behind it
                    let dr = self.wall_draft_mut();
                    if let Some(i) = dr.input.find('<') {
                        dr.tail = dr.input.split_off(i);
                    }
                }
            }
            return true;
        }
        let dr = self.wall_draft_mut();
        if dr.typed().is_empty() {
            return false;
        }
        if line && !dr.tail.is_empty() {
            dr.input = dr.typed();
            dr.tail.clear();
        } else if line && !dr.input.contains(['<', PAIR_SEP]) {
            dr.input.push('<');
        } else {
            while dr.input.ends_with('<') {
                dr.input.pop();
            }
            self.open_side(SideField::Height);
        }
        true
    }

    /// The next wall type standing on the level, the other way the next one of the whole list.
    fn next_wall_type(&mut self, any: bool) {
        let n = self.types.len();
        let Some(now) = self.current_type().map(|t| t.id) else { return };
        let used = |id: i64| any || self.walls.iter().any(|w| w.wall_type == id) || self.wall_draft().looks.iter().any(|l| l.ty == id);
        let from = self.current_type;
        let order = || (1..n).map(|k| (from + k) % n);
        let to = order().find(|&i| used(self.types[i].id)).or_else(|| order().next());
        if let Some(i) = to.filter(|&i| self.types[i].id != now) {
            self.current_type = i;
            self.status = Some(format!("{}: {}", crate::tr("opt.type", &[]), self.types[i].name));
        }
    }

    /// An event of the values beside the length; `true` when nothing is left of it for the tool.
    pub(super) fn wall_field(&mut self, e: Event) -> bool {
        let mode = self.wall_mode();
        let other_line = mode == Mode::PickLine && self.tool.lp.kind != crate::line_pick::LineKind::Wall;
        if arch::wall_kind(self).is_none() || mode == Mode::Select || other_line {
            return false;
        }
        let side = self.wall_draft().side.is_some();
        match e {
            Event::Char(c) if side => {
                if let Some(s) = self.wall_draft_mut().side.as_mut().filter(|s| !c.is_control() && s.text.len() < 64) {
                    s.text.push(c);
                }
                self.side_live();
            }
            // the same key on the Cyrillic layout gives the second letter
            Event::Char(c @ ('w' | 'W' | '\u{446}' | '\u{426}')) if !self.tool.curtain && self.wall_draft().typed().is_empty() => {
                self.next_wall_type(c.is_uppercase());
            }
            // a picked line has its length: what is typed is how far the wall stands off it
            Event::Char(c) if mode == Mode::PickLine && (c.is_ascii_digit() || c == '-') => {
                self.open_side(SideField::Offset);
                return self.wall_field(e);
            }
            Event::Key(Key::Backspace) if side => {
                if self.wall_draft_mut().side.as_mut().and_then(|s| s.text.pop()).is_some() {
                    self.side_live();
                } else {
                    self.drop_side();
                }
            }
            Event::Key(Key::Escape) if side => self.drop_side(),
            Event::Key(Key::Arc | Key::Close) if side => {}
            Event::Key(Key::Tab) => return self.next_field(),
            Event::Key(Key::Enter) if side => return !self.close_side() || self.wall_draft().typed().is_empty(),
            Event::Click(_) | Event::Press(_) if side => return !self.close_side(),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::Editor;
    use crate::wall_tool::{Event, Key, Mode};
    use ddc_geom::v2;

    fn editor() -> Editor {
        let mut e = Editor::new_in_memory().unwrap();
        e.set_mode(Mode::Polyline);
        e.tool.grid_on = false;
        e
    }

    /// `|` is Tab, `~` is Enter, `!` is Esc.
    fn keys(e: &mut Editor, s: &str) {
        for c in s.chars() {
            e.handle(match c {
                '|' => Event::Key(Key::Tab),
                '~' => Event::Key(Key::Enter),
                '!' => Event::Key(Key::Escape),
                c => Event::Char(c),
            });
        }
    }

    fn click(e: &mut Editor, x: f64, y: f64) {
        e.handle(Event::Move(v2(x, y)));
        e.handle(Event::Click(v2(x, y)));
    }

    /// 4 m at 30 degrees ends at (3.4641, 2); 2.5 m high, its centre line 0.3 off the drawn one.
    #[test]
    fn tab_goes_through_length_angle_height_and_offset() {
        let mut e = editor();
        click(&mut e, 0.0, 0.0);
        e.handle(Event::Move(v2(2.0, 0.1)));
        keys(&mut e, "4000|30|2500");
        // the draft shows every value before it is taken
        assert_eq!(e.preview_plan().len(), 1);
        assert!((e.height - 2.5).abs() < 1e-9, "{}", e.height);
        let (_, b) = *e.draft_preview().last().unwrap();
        assert!((b - v2(12f64.sqrt(), 2.0)).len() < 1e-6, "{b:?}");
        assert!(e.typed_label().unwrap().0.contains("2500"));
        keys(&mut e, "|300~~");
        let w = &e.walls[0];
        assert_eq!(e.walls.len(), 1);
        assert!((w.b - v2(12f64.sqrt(), 2.0)).len() < 1e-6 && (w.height - 2.5).abs() < 1e-9);
        let t = e.current_type().unwrap().thickness();
        assert!((w.offset0.unwrap() - e.wall_line.offset0(t, 0.3).unwrap()).abs() < 1e-9);
    }

    /// Tab past the last value comes back to the length with the angle kept: 4.5 m becomes
    /// 4.505 m, still straight up.
    #[test]
    fn the_length_can_be_mended_after_the_angle() {
        let mut e = editor();
        click(&mut e, 0.0, 0.0);
        keys(&mut e, "4500|90|||");
        assert_eq!((e.wall_draft().input.as_str(), e.wall_draft().tail.as_str()), ("4500", "<90"));
        e.handle(Event::Key(Key::Backspace));
        keys(&mut e, "5~");
        let p = e.wall_draft().points[1];
        assert!((p - v2(0.0, 4.505)).len() < 1e-6, "{p:?}");
        assert!(e.wall_draft().typed().is_empty(), "nothing is left for the next wall");
    }

    #[test]
    fn a_value_out_of_reach_is_refused_and_esc_gives_the_old_one_back() {
        let mut e = editor();
        let h = e.height;
        click(&mut e, 0.0, 0.0);
        e.handle(Event::Move(v2(3.0, 0.0)));
        keys(&mut e, "4000||200000");
        assert!(e.typed_label().unwrap().1, "marked while it is typed");
        assert_eq!(e.height, h);
        click(&mut e, 3.0, 0.0);
        assert_eq!(e.wall_draft().points.len(), 1, "the click waits for a value that holds");
        e.handle(Event::Key(Key::Escape));
        assert!(e.wall_draft().side.is_none() && e.height == h);
        keys(&mut e, "~");
        assert!((e.wall_draft().points[1] - v2(4.0, 0.0)).len() < 1e-6);
    }

    /// "250" on the way to 2500 is 0.25 m: a tool change, Ctrl+Z or a typed command gives the
    /// height before it back, a finished height stays.
    #[test]
    fn a_height_left_half_typed_is_not_kept() {
        let half = |points: usize| {
            let mut e = editor();
            for i in 0..points {
                click(&mut e, 4.0 * i as f64, 0.0);
            }
            keys(&mut e, "4000||250");
            assert!((e.height - 0.25).abs() < 1e-9, "{}", e.height);
            e
        };
        let was = editor().height;
        let mut e = half(1);
        e.set_mode(Mode::Rect);
        assert!(e.height == was && e.wall_draft().side.is_none(), "{}", e.height);
        for points in [1, 2] {
            let mut e = half(points);
            e.undo();
            assert!(e.height == was && e.wall_draft().side.is_none(), "{points}: {}", e.height);
        }
        let mut e = half(1);
        e.switch_wall_curve(false);
        assert!(e.height == was && e.wall_draft().side.is_none(), "{}", e.height);
        let mut e = half(1);
        crate::cmdline::feed(&mut e, &crate::cmdline::Feed::Typed("3000<0".into()));
        assert_eq!((e.height, e.wall_draft().points.len()), (was, 2), "{:?}", e.status);
        let mut e = half(1);
        keys(&mut e, "0~");
        e.set_mode(Mode::Rect);
        assert!((e.height - 2.5).abs() < 1e-9, "{}", e.height);
        let mut e = half(1);
        e.height = 2.7;
        e.set_mode(Mode::Rect);
        assert_eq!(e.height, 2.7, "set in the option bar");
    }

    /// Tab opens the angle; left empty it asks for nothing.
    #[test]
    fn an_angle_left_empty_does_not_hold_up_the_click() {
        let mut e = editor();
        click(&mut e, 0.0, 0.0);
        e.handle(Event::Move(v2(3.0, 0.0)));
        keys(&mut e, "4000|");
        click(&mut e, 3.0, 0.0);
        assert!((e.wall_draft().points[1] - v2(4.0, 0.0)).len() < 1e-6, "{:?}", e.status);
    }

    /// Without a typed value Tab still steps through the snaps.
    #[test]
    fn tab_alone_leaves_the_values_closed() {
        let mut e = editor();
        click(&mut e, 0.0, 0.0);
        keys(&mut e, "|");
        assert!(e.wall_draft().side.is_none() && e.wall_draft().input.is_empty());
    }

    /// A length typed before the first point waits for it: one click and Enter give the wall.
    #[test]
    fn a_size_typed_first_waits_for_the_first_point() {
        let mut e = editor();
        keys(&mut e, "4000<90");
        click(&mut e, 1.0, 1.0);
        keys(&mut e, "~~");
        assert_eq!(e.walls.len(), 1);
        assert!((e.walls[0].b - v2(1.0, 5.0)).len() < 1e-6, "{:?}", e.walls[0].b);
        e.set_mode(Mode::Rect);
        keys(&mut e, "6000;4000");
        click(&mut e, 10.0, 0.0);
        keys(&mut e, "~");
        assert_eq!(e.walls.len(), 5, "{:?}", e.status);
        let far = e.walls.iter().map(|w| w.b.x.max(w.a.x)).fold(0.0, f64::max);
        assert!((far - 16.0).abs() < 1e-6, "{far}");
    }

    #[test]
    fn w_takes_the_next_type_of_the_level_and_shift_w_any() {
        let mut e = editor();
        assert!(e.types.len() > 2, "three types to choose from");
        let id = |e: &Editor| e.current_type().unwrap().id;
        e.current_type = 0;
        let first = id(&e);
        click(&mut e, 0.0, 0.0);
        click(&mut e, 4.0, 0.0);
        keys(&mut e, "WW");
        let third = e.types[2].id;
        assert_eq!(id(&e), third);
        click(&mut e, 4.0, 3.0);
        keys(&mut e, "w");
        assert_eq!(id(&e), first, "only the two drawn so far");
        keys(&mut e, "w");
        assert_eq!(id(&e), third);
        keys(&mut e, "~");
        let mut ty: Vec<_> = e.walls.iter().map(|w| (w.id, w.wall_type)).collect();
        ty.sort_unstable();
        assert_eq!(ty.iter().map(|t| t.1).collect::<Vec<_>>(), [first, third]);
    }

    /// A flat of 10 x 8 m: four outer walls, a bearing wall, three partitions and four doors take
    /// 39 clicks and keys, a command counted as its two letters and Esc before the next one.
    #[test]
    fn a_flat_of_three_thicknesses_takes_39_clicks_and_keys() {
        let mut e = editor();
        let mut n = 0;
        let mut tap = |e: &mut Editor, s: &str| {
            keys(e, s);
            n += s.chars().count();
        };
        e.set_mode(Mode::Rect);
        tap(&mut e, "W10000;8000");
        click(&mut e, 0.0, 0.0);
        tap(&mut e, "~");
        assert_eq!(e.walls.len(), 4, "{:?}", e.status);
        tap(&mut e, "!");
        assert_eq!(e.wall_mode(), Mode::Select);
        e.set_mode(Mode::Polyline);
        tap(&mut e, "W");
        for [a, b, c, d] in [[0.0, 4.0, 5.0, 4.0], [5.0, 3.0, 10.0, 3.0], [7.0, 3.0, 7.0, 0.0]] {
            click(&mut e, a, b);
            click(&mut e, c, d);
            tap(&mut e, "~");
        }
        tap(&mut e, "W");
        click(&mut e, 5.0, 0.0);
        click(&mut e, 5.0, 8.0);
        tap(&mut e, "~!");
        assert_eq!(e.wall_mode(), Mode::Select);
        e.start_opening(crate::opening_tool::OpeningType::door());
        for (x, y) in [(2.5, 0.0), (5.0, 6.0), (2.5, 4.0), (8.5, 3.0)] {
            click(&mut e, x, y);
        }
        // the clicks above and the letters of three commands
        assert_eq!(n + 13 + 6, 39);
        let count = |sql: &str| e.model.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT count(*) FROM wall"), 8);
        assert_eq!(count("SELECT count(*) FROM opening"), 4);
        let mut by: Vec<i64> = e.types.iter().map(|t| e.walls.iter().filter(|w| w.wall_type == t.id).count() as i64).collect();
        by.sort_unstable();
        assert_eq!(by, [1, 3, 4]);
    }

    #[test]
    fn digits_on_a_picked_line_are_its_offset() {
        let mut e = editor();
        e.set_mode(Mode::PickLine);
        keys(&mut e, "-250");
        assert!((e.wall_offset + 0.25).abs() < 1e-9, "{}", e.wall_offset);
        keys(&mut e, "~");
        assert!(e.wall_draft().side.is_none() && (e.wall_offset + 0.25).abs() < 1e-9);
    }
}
