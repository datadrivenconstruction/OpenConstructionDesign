// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the press matrix does not reach: the controls inside opened windows, the ones out of view
//! until scrolled to, and text fields, number boxes and sliders.
//! `DDC_MATRIX_LANG=de|ar|ru` runs any of it in that language; one language per process.
use super::*;
use ddc_ui::i18n::Lang;
use std::sync::Mutex;

/// One part of the commands, so that a run stays short.
const PARTS: usize = 6;

/// A command to run (empty: none, the panels of the state), then clicks that lead further in.
#[derive(Clone, Debug)]
struct Win {
    cmd: String,
    via: Vec<Ctl>,
}

#[derive(Clone, Debug)]
struct Ctl {
    role: Role,
    label: String,
    /// Its centre from the corner of the window.
    at: egui::Vec2,
}

impl Ctl {
    fn name(&self, w: &Win) -> String {
        let via: String = w.via.iter().map(|c| format!("{:?} > ", c.label)).collect();
        format!("{}: {via}{:?} {:?} at {:.0},{:.0}", w.cmd, self.role, self.label, self.at.x, self.at.y)
    }
}

struct Open {
    r: Rig,
    /// Controls that were there before the window.
    before: BTreeSet<u64>,
    /// The windows the command opened.
    names: Vec<String>,
    rect: Rect,
}

fn language() -> Lang {
    match std::env::var("DDC_MATRIX_LANG").as_deref() {
        Ok("de") => Lang::De,
        Ok("ar") => Lang::Ar,
        Ok("ru") => Lang::Ru,
        _ => Lang::En,
    }
}

fn rig_in(st: St, lang: Lang) -> Rig {
    let mut r = Rig::at(st);
    if lang != Lang::En {
        r.a.set_lang(lang);
        r.rest();
    }
    r
}

fn bounds(n: &Node) -> Option<Rect> {
    let b = n.bounds()?;
    Some(Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)))
}

fn node<'a>(r: &'a Rig, id: u64) -> Option<&'a Node> {
    r.nodes.iter().find(|(k, _)| *k == id).map(|(_, n)| n)
}

fn label_of(n: &Node) -> String {
    n.label().filter(|s| !s.trim().is_empty()).or(n.value()).unwrap_or("").to_string()
}

fn label_of_field(n: &Node) -> String {
    n.label().unwrap_or("").to_string()
}

fn field_role(role: Role) -> bool {
    use Role::*;
    matches!(role, TextInput | MultilineTextInput | SpinButton | Slider)
}

/// The controls of `o` that `of` takes, those out of view included.
fn inside(o: &Open, of: fn(Role) -> bool) -> Vec<(u64, Ctl)> {
    let found = o.r.nodes.iter().filter(|(id, n)| of(n.role()) && !o.before.contains(id));
    // beside the window is another surface: a list scrolls up and down, not sideways
    let beside = |r: &Rect| !o.names.is_empty() && !o.rect.expand(48.0).x_range().contains(r.center().x);
    found
        .filter_map(|(id, n)| {
            let rect = bounds(n).filter(Rect::is_positive).filter(|r| !beside(r))?;
            Some((*id, Ctl { role: n.role(), label: label_of(n), at: rect.center() - o.rect.min }))
        })
        .collect()
}

fn find(o: &Open, want: &Ctl) -> Option<u64> {
    let like = inside(o, |r| clickable(r) || field_role(r));
    let like = like.into_iter().filter(|(_, c)| c.role == want.role && (c.label == want.label || field_role(c.role)));
    like.min_by(|a, b| (a.1.at - want.at).length().total_cmp(&(b.1.at - want.at).length())).map(|(id, _)| id)
}

fn hover(r: &mut Rig, id: u64, at: Pos2) -> bool {
    r.frame(0.05, vec![Event::PointerMoved(at)]);
    r.frame(0.05, vec![]);
    r.ctx.interaction_snapshot(|s| s.contains_pointer.iter().any(|w| w.value() == id))
}

/// Where the pointer reaches the control, scrolling to it as a person would.
fn reach(o: &mut Open, id: u64) -> Option<Pos2> {
    let view = o.rect;
    'turn: for _ in 0..24 {
        let at = node(&o.r, id).and_then(bounds)?.center();
        if hover(&mut o.r, id, at) {
            o.r.frame(0.05, vec![Event::PointerGone]);
            return Some(at);
        }
        let inner = view.shrink(24.0);
        let over = pos2(at.x.clamp(inner.left(), inner.right()), at.y.clamp(inner.top(), inner.bottom()));
        // a panel has no rect of its own: the pointer stands level with the middle of the screen
        let over = if view.size() == SIZE { pos2(at.x.clamp(8.0, SIZE.x - 8.0), SIZE.y * 0.5) } else { over };
        let mut delta = over - at;
        if delta == egui::Vec2::ZERO {
            // a list inside the window clips its rows: turn it towards them
            delta = egui::vec2(0.0, view.center().y - at.y);
        }
        // the list may end above a footer: try the pointer higher up until something turns
        for up in [0.0, 60.0, 130.0, 220.0, 320.0] {
            let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers: Modifiers::NONE };
            o.r.frame(0.05, vec![Event::PointerMoved(over - egui::vec2(0.0, up))]);
            o.r.frame(0.05, vec![wheel]);
            o.r.rest();
            if node(&o.r, id).and_then(bounds).is_some_and(|b| (b.center() - at).length() >= 0.5) {
                continue 'turn;
            }
        }
        break;
    }
    o.r.frame(0.05, vec![Event::PointerGone]);
    None
}

/// The app in `st` with the windows of `w` open; `None` when the command opens none.
fn open(st: St, w: &Win, lang: Lang) -> Option<Open> {
    let mut r = rig_in(st, lang);
    let screen = Rect::from_min_size(Pos2::ZERO, SIZE);
    let mut before: BTreeSet<u64> = r.nodes.iter().map(|(id, _)| *id).collect();
    let was = r.windows.clone();
    let mut names = vec![];
    if w.cmd.is_empty() {
        before.clear();
    } else {
        r.a.run(&w.cmd);
        r.rest();
        names = r.windows.difference(&was).filter(|n| *n != "<menu>").cloned().collect();
        if names.is_empty() {
            return None;
        }
    }
    let rect = names.iter().find_map(|name| {
        let win = r.nodes.iter().find(|(_, n)| n.role() == Role::Window && n.label() == Some(name));
        win.and_then(|(_, n)| bounds(n))
    });
    let mut o = Open { r, before, names, rect: rect.unwrap_or(screen) };
    for c in &w.via {
        let id = find(&o, c)?;
        let at = reach(&mut o, id)?;
        o.r.click(at, PointerButton::Primary);
        o.r.rest();
    }
    Some(o)
}

/// Controls and texts that do not fit: past a side of the window, or a text cut or shortened.
fn cut(o: &Open) -> Vec<String> {
    let mut bad = vec![];
    let screen = Rect::from_min_size(Pos2::ZERO, SIZE);
    // a modal has no window node: what is behind it is not its own
    if o.names.is_empty() || o.names.iter().all(|n| n == "<modal>") {
        return bad;
    }
    if !screen.expand(1.0).contains_rect(o.rect) {
        bad.push(format!("the window reaches past the screen: {:.0?}", o.rect));
    }
    for (id, c) in inside(o, |r| clickable(r) || field_role(r)) {
        let Some(b) = node(&o.r, id).and_then(bounds) else { continue };
        // a ribbon or panel button that appeared with the command is not the window's
        if !o.rect.expand(48.0).intersects(b) || !o.rect.y_range().contains(b.center().y) {
            continue;
        }
        if b.left() < o.rect.left() - 1.0 || b.right() > o.rect.right() + 1.0 {
            bad.push(format!("{:?} {:?} is cut by the side of the window", c.role, c.label));
        }
    }
    for s in &o.r.shapes {
        let egui::Shape::Text(t) = &s.shape else { continue };
        let b = s.shape.visual_bounding_rect();
        let seen = s.clip_rect.intersect(o.rect);
        if !o.rect.expand(1.0).contains_rect(s.clip_rect) || !o.rect.contains(t.pos) || !seen.y_range().contains(b.center().y) {
            continue;
        }
        let text: String = t.galley.text().chars().take(40).collect();
        if t.galley.elided {
            bad.push(format!("the text {text:?} is shortened"));
        } else if !text.contains("floor(") && !text.trim().is_empty() && (b.left() < seen.left() - 2.0 || b.right() > seen.right() + 2.0) {
            bad.push(format!("the text {text:?} is cut at the side"));
        }
    }
    bad
}

fn raw_keys(o: &Open) -> Vec<String> {
    let said = |n: &Node| [n.label().map(String::from), n.value().map(String::from)];
    let new = o.r.nodes.iter().filter(|(id, _)| !o.before.contains(id));
    let words = new.flat_map(|(_, n)| said(n)).flatten();
    let key = |s: &String| s.contains('.') && !s.contains(' ') && o.r.a.sh.cat.t(s) != **s;
    words.filter(key).map(|s| format!("raw key {s}")).collect()
}

/// The windows still open that Esc should have closed: a panel belongs to the workspace and stays.
fn left_open<'a>(o: &'a Open) -> Vec<&'a String> {
    let panel = |name: &String| {
        let mut titles = ddc_app::shell::panel_fold::PANELS.iter().filter(|d| !d.name_key.is_empty());
        titles.any(|d| o.r.a.sh.cat.t(d.name_key) == **name)
    };
    o.names.iter().filter(|n| o.r.windows.contains(*n) && !panel(n)).collect()
}

/// What can be said of an open window before anything in it is pressed.
fn look_at(st: St, w: &Win, lang: Lang) -> Option<(String, Vec<(Win, Ctl)>, Vec<(Win, Ctl)>, Row)> {
    let mut o = open(st, w, lang)?;
    let name = o.names.join(" + ");
    let mut row = Row { state: st.name(), what: format!("{}: the window {name:?}", w.cmd), ..Default::default() };
    row.seen.push("opens".into());
    row.faults.extend(cut(&o));
    row.faults.extend(raw_keys(&o));
    let jobs = |of| inside(&o, of).into_iter().map(|(_, c)| (w.clone(), c)).collect::<Vec<_>>();
    let (presses, fields) = (jobs(clickable as fn(Role) -> bool), jobs(field_role as fn(Role) -> bool));
    if !o.names.is_empty() {
        o.r.esc();
        o.r.rest();
        let left = left_open(&o);
        if !left.is_empty() && left.len() == o.names.iter().filter(|n| *n != "<modal>").count().max(1) && !listed(STAYS, &w.cmd, st) && !listed(SECOND_ESC, &w.cmd, st) {
            row.faults.push(format!("one Esc leaves {left:?} open"));
        }
    }
    Some((name, presses, fields, row))
}

/// Windows that rightly need a second Esc.
const SECOND_ESC: &[(&str, &str, &str)] = &[
    ("app.where_is", "*", "the search field has the keys: the first Esc leaves the field"),
    ("data.query", "*", "the query field has the keys: the first Esc leaves the field"),
    ("mgr.family_new", "*", "the first Esc closes the name question, the second the editor"),
];

/// Number fields of a draft: letters stay, marked red with the reason, and OK refuses them.
const DRAFT_NUMBERS: &[(&str, &str, &str)] = &[("mgr.params", "*", "checked on OK with the error line")];

/// Controls met while pressing that were not there before: a tab, an unfolded part, a further window.
static FURTHER: Mutex<Vec<(Win, Ctl)>> = Mutex::new(Vec::new());

fn press_in_window(job: &(Win, Ctl), st: St) -> Option<Row> {
    let (w, want) = job;
    let mut row = Row { state: st.name(), what: want.name(w), ..Default::default() };
    let mut o = open(st, w, language())?;
    let Some(id) = find(&o, want) else {
        row.faults.push("the control is not there on a second look".into());
        return Some(row);
    };
    let n = node(&o.r, id)?.clone();
    let base = o.r.a.ed.model.check_integrity().unwrap_or_default();
    let quiet = o.r.labels();
    let Some(at) = reach(&mut o, id) else {
        if o.names.iter().any(|w| w == "<modal>") {
            return None;
        }
        let b = bounds(&n);
        row.faults.push(format!("cannot be reached even by scrolling: {b:.0?} in {:.0?}", o.rect));
        return Some(row);
    };
    if want.label.trim().is_empty() {
        row.faults.push("a control without a name".into());
    }
    if n.is_disabled() {
        hover(&mut o.r, id, at);
        for _ in 0..4 {
            o.r.frame(0.5, vec![]);
        }
        let tip: Vec<String> = o.r.labels().difference(&quiet).filter(|s| **s != want.label).cloned().collect();
        let over = o.r.nodes.iter().find(|(_, m)| {
            m.role() == Role::Label && bounds(m).is_some_and(|b| b.contains(at)) && label_of(m).trim().contains(' ')
        });
        let why = n.description().map(String::from).or_else(|| over.map(|(_, m)| label_of(m)));
        let why = why.unwrap_or_else(|| tip.join(" "));
        if !why.trim().contains(' ') {
            row.faults.push(format!("off without a reason: {why:?}"));
        }
        row.off = format!("off: {why}");
        return Some(row);
    }
    o.r.rest();
    let was = o.r.look();
    let had: BTreeSet<(String, String)> =
        o.r.nodes.iter().map(|(_, n)| (format!("{:?}", n.role()), label_of(n))).collect();
    o.r.sent = false;
    o.r.click(at, PointerButton::Primary);
    o.r.rest();
    // a picture made on a worker the task list does not show takes real time
    for _ in 0..500 {
        if o.r.next.as_secs_f64() >= 1.0 {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(10));
        o.r.frame(0.05, vec![]);
    }
    if w.via.is_empty() && o.r.a.ed.model.content_hash().unwrap() == was.content {
        let deeper = Win { cmd: w.cmd.clone(), via: vec![want.clone()] };
        let new = inside(&o, |r| clickable(r) || field_role(r)).into_iter().filter(|(id, c)| {
            node(&o.r, *id).is_some() && !had.contains(&(format!("{:?}", c.role), c.label.clone()))
        });
        // a press may change a view behind the window: those controls are the matrix's, not ours
        let rects: Vec<Rect> = o.r.nodes.iter()
            .filter(|(_, n)| n.role() == Role::Window && n.label().is_some_and(|l| o.names.iter().any(|w| w == l) || !was.windows.contains(l)))
            .filter_map(|(_, n)| bounds(n))
            .collect();
        let ours = |c: &Ctl| o.names.is_empty() || rects.iter().any(|r| r.expand(2.0).contains(o.rect.min + c.at));
        FURTHER.lock().unwrap().extend(new.filter(|(_, c)| ours(c)).map(|(_, c)| (deeper.clone(), c)));
    }
    let on = n.is_selected() == Some(true)
        || (want.role != Role::CheckBox && n.toggled() == Some(egui::accesskit::Toggled::True));
    let mut found = Row::default();
    judge(&mut o.r, &was, st, &want.label, &base, &mut found);
    if on {
        found.faults.retain(|f| f != "nothing to see");
        row.off = "already on".into();
    }
    if found.faults.iter().any(|f| f.contains(" Esc ")) || !left_open(&o).is_empty() {
        o.r.esc();
        o.r.rest();
        if o.r.labels().contains(&o.r.a.sh.cat.t("type_layers.unsaved.discard")) {
            found.faults.retain(|f| !f.contains(" Esc leave"));
            row.faults.extend(found.faults);
            (row.seen, row.esc, row.undo) = (found.seen, "asks", found.undo);
            return Some(row);
        }
    }
    row.faults.extend(found.faults);
    (row.seen, row.esc, row.undo) = (found.seen, found.esc, found.undo);
    let left = left_open(&o);
    if !left.is_empty() && !listed(STAYS, &w.cmd, st) {
        row.faults.push(format!("{ESC} Esc after the press leave {left:?} open"));
    }
    Some(row)
}

fn key(r: &mut Rig, key: egui::Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        let ev = Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        r.frame(0.05, vec![ev]);
    }
}

fn shown(r: &Rig, id: u64) -> String {
    let Some(n) = node(r, id) else { return "<gone>".into() };
    match (n.value(), n.numeric_value()) {
        (Some(v), _) => v.to_string(),
        (None, Some(x)) => x.to_string(),
        _ => String::new(),
    }
}

/// How a person finishes typing.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Enter,
    Tab,
    Esc,
}

struct Typed {
    was: String,
    now: String,
    changed: bool,
    said: bool,
    open: bool,
    focused: bool,
}

/// Types `text` over the field and ends it with `end`; a change of the model must be one undo step.
fn typed(st: St, w: &Win, want: &Ctl, text: &str, end: End, bad: &mut Vec<String>) -> Option<Typed> {
    let mut o = open(st, w, language())?;
    let id = find(&o, want)?;
    let at = reach(&mut o, id)?;
    o.r.rest();
    let base = o.r.a.ed.model.check_integrity().unwrap_or_default();
    let (was_look, was) = (o.r.look(), shown(&o.r, id));
    let named = node(&o.r, id).map(label_of_field);
    let had = o.r.labels();
    o.r.click(at, PointerButton::Primary);
    o.r.rest();
    let focus = o.r.ctx.memory(|m| m.focused());
    key(&mut o.r, egui::Key::A, Modifiers::COMMAND);
    o.r.frame(0.05, vec![Event::Text(text.into())]);
    let k = match end {
        End::Enter => egui::Key::Enter,
        End::Tab => egui::Key::Tab,
        End::Esc => egui::Key::Escape,
    };
    key(&mut o.r, k, Modifiers::NONE);
    o.r.rest();
    let now_look = o.r.look();
    let t = Typed {
        was,
        now: shown(&o.r, id),
        changed: now_look.content != was_look.content,
        // a refused value stands in the field's name with its reason
        said: now_look.said != was_look.said
            || node(&o.r, id).is_some_and(|n| Some(label_of_field(n)) != named)
            || o.r.labels().difference(&had).any(|s| s.trim().contains(' ')),
        open: o.names.iter().all(|n| o.r.windows.contains(n)) && node(&o.r, id).is_some(),
        focused: focus.is_some() && focus == o.r.ctx.memory(|m| m.focused()),
    };
    if t.changed {
        one_step(&mut o.r, &was_look, &base, text, bad);
    }
    Some(t)
}

fn one_step(r: &mut Rig, was: &Look, base: &[ddc_model::Issue], what: &str, bad: &mut Vec<String>) {
    integrity(&r.a.ed.model, base, what, bad);
    let steps = r.a.ed.undo_len() as i64 - was.steps as i64;
    if steps != 1 {
        bad.push(format!("{what}: {steps} undo steps"));
    }
    r.a.run("edit.undo");
    r.rest();
    if r.a.ed.model.content_hash().unwrap() != was.content {
        bad.push(format!("{what}: one undo does not bring the content back"));
    }
}

fn drag(st: St, w: &Win, want: &Ctl, bad: &mut Vec<String>) -> Option<()> {
    let mut o = open(st, w, language())?;
    let id = find(&o, want)?;
    let from = reach(&mut o, id)?;
    o.r.rest();
    let base = o.r.a.ed.model.check_integrity().unwrap_or_default();
    let (was_look, was) = (o.r.look(), shown(&o.r, id));
    let button = PointerButton::Primary;
    let ev = |pos, pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
    o.r.frame(0.05, vec![Event::PointerMoved(from)]);
    o.r.frame(0.05, vec![ev(from, true)]);
    let mut to = from;
    for _ in 0..5 {
        to.x += 8.0;
        o.r.frame(0.05, vec![Event::PointerMoved(to)]);
    }
    o.r.frame(0.05, vec![ev(to, false)]);
    o.r.frame(0.05, vec![Event::PointerGone]);
    o.r.rest();
    let now = o.r.look();
    if shown(&o.r, id) == was && now.content == was_look.content && now.said == was_look.said {
        bad.push(format!("dragging leaves {was:?} without a word"));
    }
    if now.content != was_look.content {
        one_step(&mut o.r, &was_look, &base, "drag", bad);
    }
    Some(())
}

fn number(s: &str) -> bool {
    let first = s.trim().trim_start_matches(['-', '+']).chars().next();
    first.is_some_and(|c| c.is_ascii_digit())
}

fn try_field(job: &(Win, Ctl), st: St) -> Option<Row> {
    let (w, want) = job;
    let mut row = Row { state: st.name(), what: want.name(w), ..Default::default() };
    let mut o = open(st, w, language())?;
    let id = find(&o, want)?;
    let n = node(&o.r, id)?.clone();
    if n.label().is_none_or(|l| l.trim().is_empty()) && n.labelled_by().is_empty() {
        row.faults.push("a field without a name".into());
    }
    if reach(&mut o, id).is_none() {
        if o.names.iter().any(|w| w == "<modal>") {
            return None;
        }
        row.faults.push(format!("cannot be reached even by scrolling: {:.0?}", bounds(&n)));
        return Some(row);
    }
    if n.is_disabled() || n.is_read_only() {
        row.off = "off".into();
        return Some(row);
    }
    let in_window = !o.names.is_empty();
    let mut bad = vec![];
    let attempt = |text: &'static str, end: End, bad: &mut Vec<String>| {
        let (w, want) = (w.clone(), want.clone());
        let run = on_thread(format!("type:{text}"), move || {
            let mut bad = vec![];
            (typed(st, &w, &want, text, end, &mut bad), bad)
        });
        let (t, faults) = run.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
        bad.extend(faults);
        t
    };
    let enter = attempt("7", End::Enter, &mut bad);
    if let Some(t) = &enter {
        row.seen.push(format!("{:?} -> {:?}", t.was, t.now));
        if t.now == t.was && !t.changed && !t.said && t.open && t.was != "7" {
            bad.push(format!("7 and Enter: keeps {:?} without a word", t.was));
        }
    }
    if let Some(t) = attempt("zq", End::Enter, &mut bad) {
        if number(&t.was) && (t.changed || t.now.contains("zq")) && !t.said && (t.changed || !t.focused) && !listed(DRAFT_NUMBERS, &w.cmd, st) {
            bad.push(format!("letters in a number field are taken: {:?} -> {:?}", t.was, t.now));
        }
    }
    if let Some(t) = attempt("7", End::Esc, &mut bad) {
        if t.changed {
            bad.push("Esc after typing changes the model".into());
        }
        if t.open && t.now != t.was {
            bad.push(format!("Esc keeps the typed text: {:?} -> {:?}", t.was, t.now));
        }
    }
    if let (Some(e), Some(t)) = (&enter, attempt("7", End::Tab, &mut bad)) {
        // in a dialog Enter may press its main button; a panel field takes both alike
        if (t.changed && !e.changed) || (!in_window && e.changed && !t.changed) {
            bad.push(format!("Enter changes the model: {}, Tab: {}", e.changed, t.changed));
        }
        if t.focused && want.role != Role::MultilineTextInput {
            bad.push("Tab does not leave the field".into());
        }
    }
    if matches!(want.role, Role::SpinButton | Role::Slider) {
        let (w, want) = (w.clone(), want.clone());
        let run = on_thread("drag".into(), move || {
            let mut bad = vec![];
            drag(st, &w, &want, &mut bad);
            bad
        });
        bad.extend(run.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
    }
    row.faults.extend(bad);
    Some(row)
}

/// The windows the commands of part `k` open in `st`, each once: rows about the windows
/// themselves, the presses in them and their fields.
#[allow(clippy::type_complexity)]
fn found(st: St, k: usize, lang: Lang) -> (Vec<Row>, Vec<(Win, Ctl)>, Vec<(Win, Ctl)>) {
    let cmds: Vec<String> = swept().into_iter().enumerate().filter(|(i, _)| i % PARTS == k).map(|(_, c)| c).collect();
    let (mut rows, mut presses, mut fields, mut met) = (vec![], vec![], vec![], BTreeSet::new());
    for chunk in cmds.chunks(PAR) {
        let runs: Vec<_> = chunk
            .iter()
            .map(|cmd| {
                let w = Win { cmd: cmd.clone(), via: vec![] };
                (cmd, on_thread(format!("look:{cmd}"), move || look_at(st, &w, lang)))
            })
            .collect();
        for (cmd, h) in runs {
            match h.join() {
                Ok(Some((name, p, f, row))) => {
                    if met.insert(name) {
                        rows.push(row);
                        presses.extend(p);
                        fields.extend(f);
                    }
                }
                Ok(None) => {}
                Err(e) => rows.push(Row {
                    state: st.name(),
                    what: cmd.clone(),
                    faults: vec![format!("panicked: {}", panic_text(&*e))],
                    ..Default::default()
                }),
            }
        }
    }
    (rows, presses, fields)
}

fn print_rows(rows: &[Row]) -> Vec<String> {
    use std::io::Write;
    let out: String = rows.iter().map(Row::line).collect();
    let _ = std::io::stderr().lock().write_all(out.as_bytes());
    let bad = rows.iter().filter(|r| !r.faults.is_empty());
    bad.map(|r| format!("{} [{}]: {}", r.state, r.what, r.faults.join("; "))).collect()
}

/// `matrix` over the jobs, its faults handed back instead of stopping the test; in small lots, so
/// that a run that is cut short still shows what it pressed.
fn run(st: St, jobs: Vec<(Win, Ctl)>, press: fn(&(Win, Ctl), St) -> Option<Row>) -> Option<String> {
    let mut bad = vec![];
    for lot in jobs.chunks(40) {
        let lot: Vec<_> = lot.iter().map(|j| (j.1.name(&j.0), j.clone())).collect();
        let done = std::panic::catch_unwind(move || matrix(st, lot, press));
        bad.extend(done.err().map(|e| panic_text(&*e)));
    }
    (!bad.is_empty()).then(|| bad.join("\n"))
}

fn all_clear(bad: Vec<String>) {
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The windows themselves (fit, Esc) and every button, box, list and tab in them.
fn window_presses(k: usize) {
    isolate();
    let st = St::Project;
    let (rows, presses, _) = found(st, k, language());
    let mut bad = print_rows(&rows);
    bad.extend(run(st, presses, press_in_window));
    let mut met = BTreeSet::new();
    let further: Vec<(Win, Ctl)> = std::mem::take(&mut *FURTHER.lock().unwrap())
        .into_iter()
        .filter(|(w, c)| met.insert((w.cmd.clone(), format!("{:?}", c.role), c.label.clone())))
        .collect();
    bad.extend(run(st, further, press_in_window));
    FURTHER.lock().unwrap().clear();
    all_clear(bad);
}

fn window_fields(k: usize) {
    isolate();
    let st = St::Project;
    let (_, _, fields) = found(st, k, language());
    all_clear(run(st, fields, try_field).into_iter().collect());
}

macro_rules! parts {
    ($($presses:ident $fields:ident $k:expr;)*) => { $(
        #[test] fn $presses() { window_presses($k); }
        #[test] fn $fields() { window_fields($k); }
    )* };
}

parts! {
    window_presses_1 window_fields_1 0;
    window_presses_2 window_fields_2 1;
    window_presses_3 window_fields_3 2;
    window_presses_4 window_fields_4 3;
    window_presses_5 window_fields_5 4;
    window_presses_6 window_fields_6 5;
}

/// Fields and sliders of the panels, and the controls there that only scrolling brings into view.
fn panels(st: St) {
    isolate();
    let lang = language();
    let w = Win { cmd: String::new(), via: vec![] };
    let seen = on_thread(format!("look:{}", st.name()), move || {
        let mut o = open(st, &w, lang).expect("the state itself");
        let fields: Vec<_> = inside(&o, field_role).into_iter().map(|(_, c)| (w.clone(), c)).collect();
        let mut hidden = vec![];
        for (id, c) in inside(&o, clickable) {
            let at = c.at.to_pos2();
            if !hover(&mut o.r, id, at) {
                hidden.push((w.clone(), c));
            }
        }
        (fields, hidden)
    });
    let (fields, hidden) = seen.join().unwrap();
    let mut bad: Vec<String> = run(st, fields, try_field).into_iter().collect();
    bad.extend(run(st, hidden, press_in_window));
    all_clear(bad);
}

macro_rules! panel_tests {
    ($($name:ident $st:expr;)*) => { $(#[test] fn $name() { panels($st); })* };
}

panel_tests! {
    panel_fields_on_a_plan St::Project;
    panel_fields_on_one_wall St::One("wall");
    panel_fields_on_one_opening St::One("opening");
    panel_fields_on_one_room St::One("room");
    panel_fields_on_one_component St::One("comp");
    panel_fields_on_the_3d_view St::D3;
    panel_fields_on_a_sheet St::Sheet;
    panel_fields_on_a_schedule St::Schedule;
}

/// Every window and the panels in German, Arabic and Russian: nothing cut, no raw key.
/// The language is one for the whole process, so this runs alone.
#[test]
#[ignore = "sets the language of the whole process: run alone with --ignored"]
fn windows_fit_in_other_languages() {
    isolate();
    let mut bad = vec![];
    for lang in [Lang::De, Lang::Ar, Lang::Ru] {
        for k in 0..PARTS {
            let (rows, ..) = found(St::Project, k, lang);
            let faults = print_rows(&rows);
            bad.extend(faults.into_iter().map(|f| format!("{lang:?} {f}")));
        }
    }
    all_clear(bad);
}
