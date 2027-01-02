// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hint table: the keys of the current step and the values they use, from one table.
//! The card, the AI answer «what can I do now» and the tests read `hint_rows`/`value_rows`/
//! `describe`; a session lists its own `hints()`, the old tools are described by `TABLE`
//! through the scope.
use super::input::{Key, Mods};
use super::scope::{ModOp, Scope, ScopeKind};
use super::session::Cx;
use super::Interaction;
use crate::editor::Editor;
use ddc_ui::hint_card::{HintRow, ValueRow};

/// An input the user can give at a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chord {
    Click,
    DblClick,
    Drag,
    Key(Key, Mods),
    Digits,
    Tab,
    Space,
    Esc,
    Enter,
    /// A letter only the running step knows.
    Letter(&'static str),
}

impl Chord {
    /// i18n key of the words for chords that are not a letter.
    pub fn label_key(self) -> Option<&'static str> {
        Some(match self {
            Chord::Click => "ix.chord.click",
            Chord::DblClick => "ix.chord.dblclick",
            Chord::Drag => "ix.chord.drag",
            Chord::Digits => "ix.chord.digits",
            Chord::Tab => "ix.chord.tab",
            Chord::Space => "ix.chord.space",
            Chord::Esc => "ix.chord.esc",
            Chord::Enter => "ix.chord.enter",
            Chord::Key(..) | Chord::Letter(_) => return None,
        })
    }

    /// The chord as the user reads it («Click», «Ctrl+A»).
    pub fn label(self) -> String {
        if let Some(k) = self.label_key() {
            return crate::tr(k, &[]);
        }
        let (k, m) = match self {
            Chord::Key(k, m) => (k, m),
            Chord::Letter(l) => return l.to_string(),
            _ => return String::new(),
        };
        let name = match k {
            Key::Enter => crate::tr("ix.chord.enter", &[]),
            Key::Escape => crate::tr("ix.chord.esc", &[]),
            Key::Backspace => "Backspace".to_string(),
            Key::Tab => crate::tr("ix.chord.tab", &[]),
            Key::Close => "C".to_string(),
            Key::Arc => "A".to_string(),
        };
        let mut s = String::new();
        for (on, w) in [(m.ctrl, "Ctrl+"), (m.shift, "Shift+"), (m.alt, "Alt+")] {
            if on {
                s.push_str(w);
            }
        }
        s + &name
    }
}

/// One line of the card: a chord, what it does (`ix.hint.*`) and when it applies.
#[derive(Clone, Copy, Debug)]
pub struct Hint {
    pub chord: Chord,
    pub action_key: &'static str,
    pub when: Option<fn(&Cx) -> bool>,
}

impl Hint {
    pub const fn new(chord: Chord, action_key: &'static str) -> Self {
        Self { chord, action_key, when: None }
    }

    pub const fn when(mut self, f: fn(&Cx) -> bool) -> Self {
        self.when = Some(f);
        self
    }

    fn applies(&self, cx: &Cx) -> bool {
        self.when.map_or(true, |f| f(cx))
    }
}

/// A value the step reads: «Snap: end».
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HintValue {
    pub label_key: &'static str,
    pub value: String,
}

pub(crate) const ESC_CANCEL: Hint = Hint::new(Chord::Esc, "ix.hint.cancel");
pub(crate) const ESC_EXIT: Hint = Hint::new(Chord::Esc, "ix.hint.exit");
pub(super) const ESC_POINT: Hint = Hint::new(Chord::Esc, "ix.hint.cancel_point");

const WALL_FIRST: &[Hint] = &[
    Hint::new(Chord::Click, "ix.hint.first_point"),
    Hint::new(Chord::Key(Key::Arc, Mods::NONE), "ix.hint.arc"),
    NEXT_TYPE,
    ESC_EXIT,
];
const WALL_NEXT: &[Hint] = &[
    Hint::new(Chord::Click, "ix.hint.next_point"),
    Hint::new(Chord::Digits, "ix.hint.length").when(straight),
    Hint::new(Chord::Digits, "ix.hint.value").when(curved),
    Hint::new(Chord::Tab, "ix.snap.angle").when(|cx| next_field(cx, "ix.snap.angle")),
    Hint::new(Chord::Tab, "opt.height").when(|cx| next_field(cx, "opt.height")),
    Hint::new(Chord::Tab, "opt.wall_offset").when(|cx| next_field(cx, "opt.wall_offset")),
    Hint::new(Chord::Tab, "props.length").when(|cx| next_field(cx, "props.length")),
    NEXT_TYPE,
    Hint::new(Chord::Space, "annot_text.opt.flip").when(two_sided),
    Hint::new(Chord::Key(Key::Arc, Mods::NONE), "ix.hint.arc"),
    Hint::new(Chord::Letter("T"), "sketch_edit.sk_arc3").when(leaves_smoothly),
    Hint::new(Chord::Key(Key::Close, Mods::NONE), "ix.hint.close").when(closes),
    Hint::new(Chord::Enter, "ix.hint.finish").when(esc_finishes),
    Hint::new(Chord::Esc, "ix.hint.finish").when(esc_finishes),
    ESC_POINT.when(esc_takes_point),
];
const NEXT_TYPE: Hint = Hint::new(Chord::Letter("W"), "opt.type").when(two_sided);
const DRAFT: &[Hint] = &[
    Hint::new(Chord::Click, "ix.hint.next_point"),
    Hint::new(Chord::Digits, "ix.hint.value"),
    Hint::new(Chord::Enter, "ix.hint.finish"),
    ESC_CANCEL,
];
/// Tab steps through the snaps under the cursor. A tool that snaps keeps the row, blank while
/// there is nothing to step through, so the card does not jump; other tools have none.
pub(super) const NEXT_SNAP: Hint = Hint::new(Chord::Tab, TAB_KEY).when(snapping);
const TAB_KEY: &str = "ix.hint.next_snap";
pub(super) const TURN: Hint = Hint::new(Chord::Space, "ix.hint.turn").when(turns);
const CLICK_SELECT: Hint = Hint::new(Chord::Click, "ix.hint.select");
const PLACE: &[Hint] = &[
    Hint::new(Chord::Click, "ix.hint.place"),
    TURN,
    NEXT_SNAP,
    ESC_EXIT,
];
/// The first point of a run or an outline: nothing to finish and nothing to measure from yet.
const FIRST: &[Hint] = &[Hint::new(Chord::Click, "ix.hint.first_point"), NEXT_SNAP, ESC_EXIT];
/// The last point of a tool of two or three clicks.
const END: &[Hint] = &[
    Hint::new(Chord::Click, "ix.hint.next_point"),
    Hint::new(Chord::Digits, "ix.hint.value"),
    NEXT_SNAP,
    ESC_CANCEL,
];
/// A click takes an element, a line or a room.
const PICK_ONE: &[Hint] = &[CLICK_SELECT, ESC_EXIT];
const PICK_MANY: &[Hint] = &[CLICK_SELECT, Hint::new(Chord::Enter, "ix.hint.finish"), ESC_CANCEL];
/// A detail line, region or cloud: points until it is finished.
const OUTLINE: &[Hint] = &[
    Hint::new(Chord::Click, "ix.hint.next_point"),
    Hint::new(Chord::Digits, "ix.hint.length"),
    Hint::new(Chord::Enter, "ix.hint.finish"),
    Hint::new(Chord::Key(Key::Close, Mods::NONE), "ix.hint.close"),
    NEXT_SNAP,
    ESC_POINT,
];
/// Text, a detail component, a chain across a wall: the click is the whole step.
const NOTE: &[Hint] = &[Hint::new(Chord::Click, "ix.hint.place"), ESC_EXIT];
/// A leader or a spot mark: the point, then its label.
const NOTE_PAIR: &[Hint] = &[Hint::new(Chord::Click, "ix.hint.next_point"), ESC_POINT];
/// The words of a note are typed: a plain Enter starts a new line.
const NOTE_TYPE: &[Hint] =
    &[Hint::new(Chord::Key(Key::Enter, Mods { shift: false, ctrl: true, alt: false }), "ix.hint.finish"), ESC_CANCEL];

/// The armed tool refreshes `tool.snaps` as the pointer moves; for others the list is stale.
fn snapping(cx: &Cx) -> bool {
    let ed = cx.ed;
    ed.model_tool().is_some()
        || crate::solid_tools::armed_command(ed).is_some()
        || matches!(ed.topo.tool, Some(crate::topo::Tool::Survey))
        || crate::annot_text::armed_command().is_some_and(|c| c != "ann.dim_chain")
}

/// The Tab row with fewer than two snaps to step through: its place, not its words.
fn idle(h: &Hint, ed: &Editor) -> bool {
    h.action_key == TAB_KEY && ed.tool.snaps.len() < 2
}

const IDLE: &[Hint] = &[
    Hint::new(Chord::Click, "ix.hint.select"),
    Hint::new(Chord::Drag, "ix.hint.box_select"),
    Hint::new(Chord::DblClick, "ix.hint.edit"),
];
const MOVING: &[Hint] = &[
    Hint::new(Chord::Click, "ix.hint.drop"),
    Hint::new(Chord::Digits, "ix.hint.distance"),
    ESC_CANCEL,
];
const GRIP: &[Hint] = &[
    Hint::new(Chord::Drag, "ix.hint.drag_grip"),
    Hint::new(Chord::Digits, "ix.hint.exact_value"),
    Hint::new(Chord::Enter, "ix.hint.apply"),
    ESC_CANCEL,
];
const RESHAPE: &[Hint] = &[
    Hint::new(Chord::Drag, "ix.hint.move_vertex"),
    Hint::new(Chord::DblClick, "ix.hint.add_vertex"),
    Hint::new(Chord::Enter, "ix.hint.finish"),
    ESC_CANCEL,
];
const BOX: &[Hint] = &[Hint::new(Chord::Drag, "ix.hint.box_select"), ESC_CANCEL];
const PAINT: &[Hint] = &[Hint::new(Chord::Click, "ix.hint.paint"), ESC_EXIT];
const MEASURE: &[Hint] = &[Hint::new(Chord::Click, "ix.hint.measure_point"), ESC_EXIT];
const POINT: &[Hint] = &[Hint::new(Chord::Click, "ix.hint.pick_point"), ESC_CANCEL];
/// A curtain wall has no sides to turn.
fn two_sided(cx: &Cx) -> bool {
    !cx.ed.tool.curtain
}

/// Tab goes to that value of the wall now.
fn next_field(cx: &Cx, key: &str) -> bool {
    cx.ed.next_field_key() == Some(key)
}

fn straight(cx: &Cx) -> bool {
    !(cx.ed.tool.arc || cx.ed.tool.spline)
}

fn curved(cx: &Cx) -> bool {
    !straight(cx)
}

/// The arc may leave the last wall smoothly or go through a point.
fn leaves_smoothly(cx: &Cx) -> bool {
    cx.ed.tool.arc && cx.ed.wall_draft().tangent.is_some()
}

/// The chain has a start to come back to.
fn closes(cx: &Cx) -> bool {
    let d = cx.ed.wall_draft();
    d.start.is_some() || (straight(cx) && d.points.len() > 2)
}

fn esc_takes_point(cx: &Cx) -> bool {
    cx.ed.tool.esc_takes_point(cx.ed.wall_draft())
}

fn esc_finishes(cx: &Cx) -> bool {
    !esc_takes_point(cx)
}

/// The placed element has a direction that Space turns.
fn turns(cx: &Cx) -> bool {
    use crate::tools::{Kind, Shape};
    let still = [Kind::Room, Kind::Zone, Kind::Connect, Kind::Disconnect];
    cx.ed.model_tool().is_some_and(|a| matches!(a.kind.shape(), Shape::Point) && !still.contains(&a.kind))
}

struct Row {
    kind: ScopeKind,
    tool: Option<&'static str>,
    step: Option<&'static str>,
    hints: &'static [Hint],
}

const fn row(kind: ScopeKind, tool: Option<&'static str>, step: Option<&'static str>, hints: &'static [Hint]) -> Row {
    Row { kind, tool, step, hints }
}

/// The one table. Rows are ordered specific first: tool and step, then the kind's general row.
static TABLE: &[Row] = &[
    row(ScopeKind::Drafting, Some("arch.wall"), Some("first"), WALL_FIRST),
    row(ScopeKind::Drafting, Some("arch.wall"), Some("next"), WALL_NEXT),
    row(ScopeKind::Placing, Some("ann.region"), None, OUTLINE),
    row(ScopeKind::Placing, Some("ann.detail_line"), None, OUTLINE),
    row(ScopeKind::Placing, Some("ann.cloud"), None, OUTLINE),
    row(ScopeKind::Drafting, Some("ann.text"), Some("type"), NOTE_TYPE),
    row(ScopeKind::Placing, Some("ann.text"), None, NOTE),
    row(ScopeKind::Placing, Some("ann.detail"), None, NOTE),
    row(ScopeKind::Placing, Some("ann.dim_chain"), None, NOTE),
    row(ScopeKind::Placing, Some("ann.leader"), None, NOTE_PAIR),
    row(ScopeKind::Placing, Some("ann.spot_elev"), None, NOTE_PAIR),
    row(ScopeKind::Placing, Some("ann.spot_coord"), None, NOTE_PAIR),
    row(ScopeKind::Idle, None, None, IDLE),
    row(ScopeKind::Drafting, Some("sketch"), Some("pick"), PICK_MANY),
    row(ScopeKind::Drafting, None, Some("first"), FIRST),
    row(ScopeKind::Drafting, None, Some("made"), FIRST),
    row(ScopeKind::Drafting, None, Some("pick"), PICK_ONE),
    row(ScopeKind::Drafting, None, Some("walls"), PICK_MANY),
    row(ScopeKind::Drafting, Some("arch.wall_pick"), None, PICK_ONE),
    row(ScopeKind::Drafting, None, Some("one"), PICK_ONE),
    row(ScopeKind::Drafting, None, Some("more"), PICK_ONE),
    row(ScopeKind::Drafting, None, Some("end"), END),
    row(ScopeKind::Drafting, None, Some("corner"), END),
    row(ScopeKind::Drafting, None, Some("side"), END),
    row(ScopeKind::Placing, Some("mod.match"), None, PICK_ONE),
    row(ScopeKind::Placing, Some("arch.zone"), None, PICK_MANY),
    row(ScopeKind::Drafting, None, None, DRAFT),
    row(ScopeKind::Placing, None, None, PLACE),
    row(ScopeKind::Moving, None, None, MOVING),
    row(ScopeKind::GripDrag, None, None, GRIP),
    row(ScopeKind::Reshaping, None, None, RESHAPE),
    row(ScopeKind::BoxSelect, None, None, BOX),
    row(ScopeKind::Painting, None, None, PAINT),
    row(ScopeKind::Measuring, None, None, MEASURE),
    row(ScopeKind::Pointing, None, None, POINT),
];

/// Hints of a scope from the table; never empty (every kind has a general row).
pub fn for_scope(s: &Scope) -> &'static [Hint] {
    let (tool, step) = match s {
        Scope::Drafting { tool, step } => (Some(tool.0), Some(*step)),
        Scope::Placing { tool } => (Some(tool.0), None),
        _ => (None, None),
    };
    let k = s.kind();
    let hit = |r: &&Row| r.kind == k && (r.tool.is_none() || r.tool == tool) && (r.step.is_none() || r.step == step);
    TABLE.iter().find(hit).map_or(&[], |r| r.hints)
}

/// Every action, chord and value key the table can show (the translation test reads it).
pub fn all_keys() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = TABLE.iter().flat_map(|r| r.hints.iter().map(|h| h.action_key)).collect();
    v.extend(super::hint_steps::KEYS);
    v.extend(["ix.help.title", "ix.now", "ix.val.snap", "ix.val.units", "ix.units.metric", "ix.units.imperial"]);
    for c in [
        Chord::Click,
        Chord::DblClick,
        Chord::Drag,
        Chord::Digits,
        Chord::Tab,
        Chord::Space,
        Chord::Esc,
        Chord::Enter,
    ] {
        v.extend(c.label_key());
    }
    v.sort_unstable();
    v.dedup();
    v
}

/// Values the old tools show: the snap under the cursor and the units of typed numbers.
fn legacy_values(ed: &Editor, s: &Scope) -> Vec<HintValue> {
    let mut v = vec![];
    if matches!(s, Scope::Drafting { .. } | Scope::Placing { .. } | Scope::Moving { .. }) {
        if let Some(sn) = ed.tool.snaps.get(ed.tool.snap_idx) {
            let dbg = format!("{:?}", sn.kind);
            let base = dbg.split('(').next().unwrap_or("").to_lowercase();
            let key = format!("ix.snap.{base}");
            let t = crate::tr(&key, &[]);
            v.push(HintValue { label_key: "ix.val.snap", value: if t == key { base } else { t } });
        }
        let u = match ed.tool.units {
            crate::units::Units::Metric => "ix.units.metric",
            crate::units::Units::Imperial => "ix.units.imperial",
        };
        v.push(HintValue { label_key: "ix.val.units", value: crate::tr(u, &[]) });
    }
    v
}

impl Interaction {
    fn cx<'a>(&self, ed: &'a Editor) -> Cx<'a> {
        Cx { ed, now_ms: self.now_ms }
    }

    /// Hints of the current step that do something now.
    pub fn hints(&self, ed: &Editor) -> Vec<Hint> {
        self.listed(ed).into_iter().filter(|h| !idle(h, ed)).collect()
    }

    /// The rows of the current step, the blank ones too: the session's own, else the armed
    /// tool's step, else the table through the scope.
    fn listed(&self, ed: &Editor) -> Vec<Hint> {
        let cx = self.cx(ed);
        let all: Vec<Hint> = match &self.session {
            // a session that names no hints of its own (the wall bridge) shows its scope's rows
            Some(s) if !s.hints().is_empty() => s.hints().to_vec(),
            s => match (&self.scope, s) {
                (Scope::Moving { op }, Some(s)) if super::sessions::modify::running(ed) => {
                    super::hint_steps::modify_step(*op, s.step())
                }
                // the 3D mirror picks its wall, the 3D array its points; a drag drops
                (Scope::Moving { op: op @ (ModOp::Mirror | ModOp::Array) }, _)
                    if super::sessions::view3d::running(ed) =>
                {
                    super::hint_steps::modify_step(*op, if *op == ModOp::Mirror { "pick" } else { "first" })
                }
                _ => super::hint_steps::rows(ed, &self.scope).unwrap_or_else(|| for_scope(&self.scope).to_vec()),
            },
        };
        all.into_iter().filter(|h| h.applies(&cx)).collect()
    }

    pub fn hint_values(&self, ed: &Editor) -> Vec<HintValue> {
        match &self.session {
            Some(s) => s.values(&self.cx(ed)),
            None => legacy_values(ed, &self.scope),
        }
    }

    /// Rows for the card in the current language.
    pub fn hint_rows(&self, ed: &Editor) -> Vec<HintRow> {
        self.listed(ed)
            .iter()
            .map(|h| HintRow { chord_label: h.chord.label(), text: crate::tr(h.action_key, &[]), idle: idle(h, ed) })
            .collect()
    }

    pub fn value_rows(&self, ed: &Editor) -> Vec<ValueRow> {
        self.hint_values(ed)
            .into_iter()
            .map(|v| ValueRow { label: crate::tr(v.label_key, &[]), value: v.value })
            .collect()
    }

    /// The last refusal in words, in the current language.
    pub fn refusal_text(&self) -> Option<String> {
        let r = self.last_refusal.as_ref()?;
        let args: Vec<(&str, &str)> = r.args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        Some(crate::tr(r.msg_key, &args))
    }

    /// What the AI reads for «what can I do now»: data only.
    pub fn describe(&self, ed: &Editor) -> serde_json::Value {
        let (tool, step) = match &self.scope {
            Scope::Drafting { tool, step } => (Some(tool.0), Some(*step)),
            Scope::Placing { tool } => (Some(tool.0), None),
            _ => (None, None),
        };
        let hints: Vec<_> = self
            .hints(ed)
            .iter()
            .map(|h| {
                serde_json::json!({
                    "chord": h.chord.label(),
                    "action": h.action_key,
                    "text": crate::tr(h.action_key, &[]),
                })
            })
            .collect();
        let values: Vec<_> = self
            .hint_values(ed)
            .iter()
            .map(|v| {
                serde_json::json!({
                    "label": v.label_key,
                    "text": crate::tr(v.label_key, &[]),
                    "value": v.value,
                })
            })
            .collect();
        serde_json::json!({
            "scope": format!("{:?}", self.scope.kind()),
            "tool": tool,
            "step": step,
            "hints": hints,
            "values": values,
        })
    }
}

/// F1 topic for the running tool, built from the same table (id `help.tool.<tool>`).
pub fn help_topic(ed: &Editor) -> Option<ddc_ui::help::Topic> {
    let tool = ed.ix.scope().tool()?.0;
    let rows = ed.ix.hint_rows(ed);
    let mut md = format!("# {}
@tags keys, tool

## keys
", crate::tr("ix.help.title", &[("tool", tool)]));
    for r in rows.iter().filter(|r| !r.idle) {
        md.push_str(&format!("- `{}` - {}
", r.chord_label.replace('`', ""), r.text));
    }
    let vals = ed.ix.value_rows(ed);
    if !vals.is_empty() {
        md.push_str("
## tips
");
        for v in &vals {
            md.push_str(&format!("- {}: {}
", v.label, v.value));
        }
    }
    ddc_ui::help::parse(&format!("help.tool.{tool}"), &md).ok()
}

/// Rows of the Ctrl+K section «Now»: keys of the running step (key `@now:`, a no-op when picked).
pub fn palette_rows(ed: &Editor) -> Vec<ddc_ui::widgets::palette::Extra> {
    if *ed.ix.scope() == Scope::Idle {
        return vec![];
    }
    let now = crate::tr("ix.now", &[]);
    ed.ix
        .hint_rows(ed)
        .into_iter()
        .filter(|r| !r.idle)
        .map(|r| ddc_ui::widgets::palette::Extra {
            key: "@now:".into(),
            label: format!("{} - {}", r.chord_label, r.text),
            detail: now.clone(),
            icon: String::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interact::script::{parse, run};

    fn ix_scripts() -> Vec<(String, String)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ix");
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "ixs"))
            .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(p).unwrap()))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn every_kind_has_a_general_row() {
        for k in ScopeKind::ALL {
            assert!(
                TABLE.iter().any(|r| r.kind == k && r.tool.is_none() && r.step.is_none()),
                "no general hints for {k:?}"
            );
        }
    }

    /// Every scope any script reaches (every tool and step of the scenarios) has
    /// hints, and a way out unless it is idle.
    #[test]
    fn every_step_of_every_session_has_hints() {
        let mut seen = std::collections::BTreeSet::new();
        for (name, src) in ix_scripts() {
            let script = parse(&src).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut ed = Editor::new_in_memory().unwrap();
            let rep = run(&mut ed, &script);
            assert!(!rep.scopes.is_empty(), "{name}: no scopes recorded");
            for s in rep.scopes {
                let h = for_scope(&s);
                assert!(!h.is_empty(), "{name}: {s:?} has no hints");
                if s != Scope::Idle {
                    assert!(
                        h.iter().any(|x| matches!(x.chord, Chord::Esc | Chord::Enter)),
                        "{name}: {s:?} has no way out"
                    );
                }
                seen.insert(format!("{:?}", s.kind()));
            }
        }
        assert!(seen.len() >= 3, "scripts reached only {seen:?}");
    }

    /// The card says what the click does at this step of a running modify operation.
    #[test]
    fn the_card_follows_the_step_of_the_tool() {
        let keys = |ed: &Editor| ed.ix.hints(ed).iter().map(|h| h.action_key).collect::<Vec<_>>();
        let mut ed = Editor::new_in_memory().unwrap();
        let tool = crate::modify_tools::ModTool::new(ModOp::Align, &[]);
        crate::interact::sessions::modify::begin(&mut ed, tool);
        assert_eq!(keys(&ed), ["ix.hint.pick_line", "ix.hint.cancel"]);
        for (op, step, first) in [
            (ModOp::Move, "first", "ix.hint.pick_point"),
            (ModOp::Move, "second", "ix.hint.drop"),
            (ModOp::Rotate, "first", "ix.hint.pick_point"),
            (ModOp::Offset, "pick", "ix.hint.pick_wall"),
        ] {
            let rows = super::super::hint_steps::modify_step(op, step);
            assert_eq!(rows[0].action_key, first, "{op:?} {step}");
        }
        let region = for_scope(&Scope::Placing { tool: super::super::ToolId("ann.region") });
        assert_eq!(region[0].action_key, "ix.hint.next_point");
        assert!(region.iter().any(|h| h.chord == Chord::Enter));
        assert!(ed.tool.snaps.len() < 2 && !NEXT_SNAP.applies(&Cx { ed: &ed, now_ms: 0 }));
    }

    #[test]
    fn hint_keys_translated_ru_en() {
        for k in all_keys() {
            for ru in [true, false] {
                let t = crate::tr_lang(ru, k, &[]);
                assert!(t != k && !t.is_empty(), "{k} is not translated (ru={ru})");
            }
        }
    }

    #[test]
    fn wall_card_matches_the_scenario() {
        let s = Scope::Drafting { tool: super::super::ToolId("arch.wall"), step: "next" };
        let keys: Vec<_> = for_scope(&s).iter().map(|h| h.action_key).collect();
        assert_eq!(
            keys,
            [
                "ix.hint.next_point",
                "ix.hint.length",
                "ix.hint.value",
                "ix.snap.angle",
                "opt.height",
                "opt.wall_offset",
                "props.length",
                "opt.type",
                "annot_text.opt.flip",
                "ix.hint.arc",
                "sketch_edit.sk_arc3",
                "ix.hint.close",
                "ix.hint.finish",
                "ix.hint.finish",
                "ix.hint.cancel_point"
            ]
        );
        // what Esc does is said as it is: a straight chain is kept, an arc gives up its point
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Polyline);
        let click = |ed: &mut Editor, x: f64, y: f64| ed.handle(crate::wall_tool::Event::Click(ddc_geom::v2(x, y)));
        let shown = |ed: &Editor| ed.ix.hints(ed).iter().map(|h| (h.chord, h.action_key)).collect::<Vec<_>>();
        click(&mut ed, 0.0, 0.0);
        click(&mut ed, 4.0, 0.0);
        let k = shown(&ed);
        assert!(k.contains(&(Chord::Esc, "ix.hint.finish")) && !k.iter().any(|h| h.1 == "ix.hint.close"), "{k:?}");
        // the Tab row names the value it goes to
        let tab = |ed: &Editor| shown(ed).into_iter().filter(|h| h.0 == Chord::Tab).map(|h| h.1).collect::<Vec<_>>();
        assert!(tab(&ed).is_empty());
        "20".chars().for_each(|c| ed.handle(crate::wall_tool::Event::Char(c)));
        for want in ["ix.snap.angle", "opt.height", "opt.wall_offset", "props.length"] {
            assert_eq!(tab(&ed), [want]);
            ed.handle(crate::wall_tool::Event::Key(Key::Tab));
        }
        ed.handle(crate::wall_tool::Event::Key(Key::Escape));
        ed.handle(crate::wall_tool::Event::Key(Key::Arc));
        let k = shown(&ed);
        assert!(k.contains(&(Chord::Letter("T"), "sketch_edit.sk_arc3")) && k.iter().any(|h| h.1 == "ix.hint.close"), "{k:?}");
        ed.handle(crate::wall_tool::Event::Char('t'));
        click(&mut ed, 5.0, 2.0);
        assert!(shown(&ed).contains(&(Chord::Esc, "ix.hint.cancel_point")));
        // a slab outline: Esc gives up one point, C closes from the third on; Space turns a beam
        crate::tools::arm(&mut ed, crate::tools::Kind::Floor, ddc_ui::i18n::Lang::En);
        click(&mut ed, 0.0, 10.0);
        click(&mut ed, 4.0, 10.0);
        let k = shown(&ed);
        assert!(k.contains(&(Chord::Esc, "ix.hint.cancel_point")) && !k.iter().any(|h| h.1 == "ix.hint.close"), "{k:?}");
        click(&mut ed, 4.0, 13.0);
        assert!(shown(&ed).iter().any(|h| h.1 == "ix.hint.close"));
        crate::tools::arm(&mut ed, crate::tools::Kind::Beam, ddc_ui::i18n::Lang::En);
        click(&mut ed, 0.0, 20.0);
        assert!(shown(&ed).contains(&(Chord::Space, "annot_text.opt.flip")));
        assert_eq!(Chord::Key(Key::Close, Mods::NONE).label(), "C");
        assert_eq!(Chord::Key(Key::Arc, Mods { ctrl: true, ..Mods::NONE }).label(), "Ctrl+A");
    }

    /// The card promises only what the running step takes.
    #[test]
    fn the_card_says_what_the_step_takes() {
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        let mut keys = |cmd: &str| {
            a.ed.set_mode(crate::wall_tool::Mode::Select);
            a.ed.selection.clear();
            a.run(cmd);
            let k: Vec<_> = a.ed.ix.hints(&a.ed).iter().map(|h| h.action_key.trim_start_matches("ix.hint.")).collect();
            (k, a.ed.ix.scope().kind())
        };
        for (cmd, want) in [
            ("arch.column", &["place", "turn", "exit"][..]),
            ("arch.room", &["inside_loop", "exit"]),
            ("arch.grid", &["first_point", "exit"]),
            ("arch.wall_pick", &["pick_line", "exit"]),
            ("ann.region", &["first_point", "length", "finish", "close", "cancel_point"]),
            ("ann.dim_chain", &["pick_wall", "exit"]),
            ("mod.align", &["pick_line", "cancel"]),
        ] {
            assert_eq!(keys(cmd).0, want, "{cmd}");
        }
        let (k, kind) = keys("mod.move");
        assert_eq!((k[0], kind), ("select", ScopeKind::Moving), "nothing is dropped before it is picked");
        assert_eq!(super::super::hint_steps::modify_step(ModOp::Move, "first")[0].action_key, "ix.hint.pick_point");
        assert_eq!(super::super::hint_steps::modify_step(ModOp::Move, "second")[0].action_key, "ix.hint.drop");
        for cmd in ["arch.ceiling", "arch.floor"] {
            let k = keys(cmd).0;
            assert!(!k.contains(&"finish") && !k.contains(&"value"), "{cmd}: {k:?}");
        }
    }

    /// The card of an annotation tool names what its clicks and keys do, and no variants.
    #[test]
    fn annotation_cards_fit_their_tools() {
        let keys = |s: Scope| for_scope(&s).iter().map(|h| h.action_key).collect::<Vec<_>>();
        let placing = |t| keys(Scope::Placing { tool: super::super::ToolId(t) });
        for t in ["ann.detail_line", "ann.region", "ann.cloud"] {
            let want = ["next_point", "length", "finish", "close", "next_snap", "cancel_point"].map(|k| format!("ix.hint.{k}"));
            assert_eq!(placing(t), want, "{t}");
        }
        for t in ["ann.leader", "ann.spot_elev", "ann.spot_coord"] {
            assert_eq!(placing(t), ["ix.hint.next_point", "ix.hint.cancel_point"], "{t}");
        }
        for t in ["ann.text", "ann.detail", "ann.dim_chain"] {
            assert_eq!(placing(t), ["ix.hint.place", "ix.hint.exit"], "{t}");
        }
        let typing = Scope::Drafting { tool: super::super::ToolId("ann.text"), step: "type" };
        assert_eq!(keys(typing), ["ix.hint.finish", "ix.hint.cancel"]);
        assert!(for_scope(&typing)[0].chord.label().starts_with("Ctrl+"));
    }

    #[test]
    fn help_topic_and_palette_rows_follow_the_table() {
        let mut ed = Editor::new_as_app().unwrap();
        assert!(help_topic(&ed).is_none() && palette_rows(&ed).is_empty());
        let rep = run(&mut ed, &parse("tool(WA) → scope=Drafting
").unwrap());
        assert!(rep.ok(), "{:?}", rep.failures);
        let t = help_topic(&ed).expect("topic");
        assert_eq!(t.id, "help.tool.arch.wall");
        assert!(!t.blocks.is_empty());
        assert_eq!(palette_rows(&ed).len(), ed.ix.hint_rows(&ed).len());
    }

    #[test]
    fn describe_is_data_for_the_ai() {
        let mut ed = Editor::new_as_app().unwrap();
        let rep = run(&mut ed, &parse("tool(WA) → scope=Drafting\n").unwrap());
        assert!(rep.ok(), "{:?}", rep.failures);
        let d = ed.ix.describe(&ed);
        assert_eq!(d["scope"], "Drafting");
        assert_eq!(d["tool"], "arch.wall");
        assert_eq!(d["step"], "first");
        assert!(d["hints"].as_array().unwrap().len() >= 2);
    }

    #[test]
    fn building_the_rows_is_cheap() {
        let ed = Editor::new_in_memory().unwrap();
        let n = 400u32;
        let t = web_time::Instant::now();
        for _ in 0..n {
            std::hint::black_box((ed.ix.hint_rows(&ed), ed.ix.value_rows(&ed)));
        }
        let us = t.elapsed().as_secs_f64() * 1e6 / f64::from(n);
        // 50 us in release; a debug build runs this code about 20x slower
        let budget = if cfg!(debug_assertions) { 1000.0 } else { 50.0 };
        assert!(us <= budget, "{us:.1} us per card, budget {budget}");
    }
}
