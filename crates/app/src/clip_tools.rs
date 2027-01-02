// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Clipboard, match properties, join, pin and groups: commands and the paste ghost.
//! The snapshot lives in the process and in the system clipboard, so it survives a project switch
//! and reaches another app instance. Each action is one `run_op`.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ddc_geom::{v2, V2};
use ddc_model::{
    AnnoBatchItem, AnnoView, Clip, ClipText, Error, GroupInfo, Model, PasteOpts, PasteReport, PlaceLevel, CLIP_TEXT_MAX,
    NOTHING_PLACED, SAME_LEVEL, SKIP_HEIGHT, SKIP_NO_LEVEL, SKIP_ROOMS,
};

use crate::edit3d::pick::{Cat, Target as Pick};
use crate::editor::bodies::BodyKind;
use crate::editor::{Editor, OpFn, Sel};
use crate::shell::EditorApp;
use crate::wall_tool::{Event, Key, Mode};

#[path = "clip_twin.rs"]
mod twin;

/// Above this size the snapshot is not put on the system clipboard, only a marker: paste takes it from the process.
const OS_TEXT_MAX: usize = 8 * 1024 * 1024;
/// A ghost with many segments is drawn thinned out: it follows the cursor every frame.
const GHOST_PAINT: usize = 4_000;

/// Process snapshot: shared by all projects of this app instance.
#[cfg(not(test))]
static CLIP: Mutex<Option<Arc<Clip>>> = Mutex::new(None);
/// Text for the system clipboard from the background thread of one copy.
type Outbox = Arc<Mutex<Option<String>>>;
/// Number of the latest copy, for its mark.
static GEN: AtomicU64 = AtomicU64::new(0);

pub(crate) type Items = Vec<(String, i64)>;

enum Dialog {
    Levels(Vec<(i64, String, bool)>),
    GroupName(String),
    GroupPlace(Vec<GroupInfo>),
    GroupDelete(Vec<GroupInfo>),
}

/// Where the last click landed: Ctrl+C/X/V arrive as events, not keys, with no area attached.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Focus {
    #[default]
    Canvas,
    Table,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ClipEv {
    Copy,
    Cut,
    Paste,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Model,
    TableCopy,
    TablePaste,
    Ignore,
}

/// The table has focus (Ctrl+D and other table keys).
pub fn table_focused() -> bool {
    with(|s| s.focus == Focus::Table)
}

/// Over a window or in a table, cut and paste never touch model elements.
fn route(focus: Focus, over_window: bool, ev: ClipEv) -> Route {
    if over_window {
        return Route::Ignore;
    }
    match (focus, ev) {
        (Focus::Canvas, _) => Route::Model,
        (Focus::Table, ClipEv::Copy) => Route::TableCopy,
        (Focus::Table, ClipEv::Paste) => Route::TablePaste,
        (Focus::Table, _) => Route::Ignore,
    }
}

/// Text from the system clipboard at paste time.
#[derive(Debug, PartialEq)]
enum Incoming {
    Use(Box<Clip>),
    /// Marker of this process: the snapshot is already here.
    Own,
    TooBig,
    Foreign,
    Damaged,
    /// Copied from a program of a newer format: the refusal in words.
    Newer(String),
}

fn incoming(text: &str, own: &str) -> Incoming {
    match Clip::parse(text) {
        Ok(ClipText::Foreign) => Incoming::Foreign,
        Ok(ClipText::Marker(tag)) if tag.starts_with(own) && !tag.is_empty() => Incoming::Own,
        Ok(ClipText::Marker(_)) => Incoming::TooBig,
        Ok(ClipText::Clip(c)) => Incoming::Use(c),
        Err(_) if text.len() > CLIP_TEXT_MAX => Incoming::TooBig,
        Err(e @ Error::NewerVersion { .. }) => Incoming::Newer(crate::fault::model(&e)),
        Err(_) => Incoming::Damaged,
    }
}

fn own_tag() -> String {
    static TAG: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TAG.get_or_init(|| {
        let now = web_time::SystemTime::now().duration_since(web_time::SystemTime::UNIX_EPOCH);
        tag(ddc_model::process_id(), now.map_or(0, |d| d.as_nanos()))
    })
    .clone()
}

/// A page has no process number: the time it first copied tells two tabs apart.
fn tag(process: u32, now: u128) -> String {
    match process {
        0 => format!("p{now:x}-"),
        n => format!("{n}-"),
    }
}

fn text_mark(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// What is waiting for a click in the plan.
enum Armed {
    Paste(Arc<Clip>),
    /// The source and which holder of its number it is.
    Match((String, i64), i64),
    /// The group, its name and the ghost.
    Place(i64, String, Arc<Clip>),
}

#[derive(Default)]
struct State {
    armed: Option<Armed>,
    /// Where the ghost stands: the cursor after snaps.
    cursor: Option<V2>,
    /// The cursor itself.
    raw: Option<V2>,
    /// The point the ghost is held by.
    snap: Option<crate::snap::Snap>,
    /// Typed distance or `dx;dy` from the place of the original.
    input: String,
    dialog: Option<Dialog>,
    /// The system clipboard text is still being prepared: paste uses the process snapshot, not the stale text.
    /// A newer copy waits on a box of its own: the text of an older one is dropped with its box.
    pending: Option<Outbox>,
    /// Marks of the texts a page handed to the browser, newest last.
    written: Vec<u64>,
    /// The browser does not say whether it took the newest one, and no paste has shown it yet.
    unconfirmed: bool,
    /// An instance is being edited: members added and removed before it is finished.
    editing: Option<(i64, Items, Items)>,
    /// Steps made before the edit began: cancelling takes back the later ones.
    since: u64,
    /// Which element each of those numbers meant when it was added or removed.
    picked: Vec<((String, i64), i64)>,
    /// What stood on the members beside the group when the edit began, and which holders of their
    /// numbers: it stays beside the group.
    apart: Vec<((String, i64), i64)>,
    /// The highest number of each table of [`DRAWN`] then: what is above was drawn in the edit.
    tops: Vec<i64>,
    focus: Focus,
    /// Table rectangle from the last frame.
    table_rect: Option<egui::Rect>,
    project: Option<(String, u64)>,
    notes: Option<Notes>,
}

/// The notes of one view as they were copied: they go into another view, whose id no clip row can take.
struct Notes {
    project: String,
    roots: Items,
    from: AnnoView,
    items: Vec<AnnoBatchItem>,
    /// The dimension style of each item.
    dims: Vec<Option<i64>>,
    /// Where they were pasted last, and by what shift.
    last: Option<(AnnoView, V2)>,
}

/// Refusal of an operation that would lay a copy on the same elements; from a paste to levels
/// with their numbers behind it.
const TAKEN: &str = "clip.why.taken";

fn taken_error(levels: &[i64]) -> Error {
    let on: Vec<String> = levels.iter().map(i64::to_string).collect();
    Error::Invalid(if on.is_empty() { TAKEN.into() } else { format!("{TAKEN}: {}", on.join(", ")) })
}

/// The levels a refusal [`TAKEN`] names; `None` for any other error.
fn taken_on(e: &Error) -> Option<Vec<i64>> {
    let Error::Invalid(m) = e else { return None };
    let list = m.strip_prefix(TAKEN)?.trim_start_matches(": ");
    Some(list.split(", ").filter_map(|x| x.parse().ok()).collect())
}

/// `put` as a part of the running operation. When all it made stands there already, `look` sees
/// it and it is taken back with [`TAKEN`]: one paste both checks and writes. What it noted for the
/// status line goes with it; the notes of the parts before it stay.
fn unless_there<T>(
    m: &mut Model,
    put: impl FnOnce(&mut Model) -> Result<(T, Items), Error>,
    look: impl FnOnce(&Model, &[(String, i64)]) -> Result<(), Error>,
) -> Result<T, Error> {
    let noted = m.notes_aside();
    let kept = m.step(|m| {
        let (r, made) = put(m)?;
        match twin::all_stand(m, &made) {
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Ok(true) => look(m, &made).and(Err(taken_error(&[]))),
            _ => Ok(r),
        }
    });
    m.notes_back(noted, kept.is_err());
    Ok(kept?.0)
}

/// A copy made by `copy`, taken back with [`TAKEN`] when all of it stands there already.
pub(crate) fn copy_unless_there(
    m: &mut Model,
    copy: impl FnOnce(&mut Model) -> Result<Vec<ddc_model::Target>, Error>,
) -> Result<(), Error> {
    rows_unless_there(m, |m| Ok(copy(m)?.into_iter().map(ddc_model::Target::row).collect()))
}

/// [`copy_unless_there`] for a copy that makes annotations too: tables and ids of what it made.
pub(crate) fn rows_unless_there(
    m: &mut Model,
    copy: impl FnOnce(&mut Model) -> Result<Vec<(&'static str, i64)>, Error>,
) -> Result<(), Error> {
    let put = |m: &mut Model| -> Result<((), Items), Error> {
        let made = copy(m)?;
        Ok(((), made.into_iter().map(|(k, id)| (k.to_string(), id)).collect()))
    };
    unless_there(m, put, |_, _| Ok(()))
}

/// Is it the refusal [`TAKEN`]?
pub(crate) fn is_taken(e: &Error) -> bool {
    taken_on(e).is_some()
}

/// Where [`lay`] puts a copy.
#[derive(Clone, Copy)]
enum To {
    At(PasteOpts),
    /// At home on this level.
    Level(i64),
}

/// One paste of `clip`, taken back when the same stands there.
fn lay(
    m: &mut Model,
    clip: &Clip,
    to: To,
    look: impl FnOnce(&Model, &[(String, i64)]) -> Result<(), Error>,
) -> Result<PasteReport, Error> {
    #[cfg(test)]
    tests::note_paste(clip);
    let put = |m: &mut Model| -> Result<(PasteReport, Items), Error> {
        let r = match to {
            To::At(o) => m.clip_paste(clip, &o),
            To::Level(l) => m.clip_paste_levels(clip, &[l]),
        }?;
        let made = r.created.clone();
        Ok((r, made))
    };
    unless_there(m, put, look)
}

/// Pastes onto the levels that do not have the copy yet; those that have it go to `there`.
fn lay_on_levels(m: &mut Model, clip: &Clip, levels: &[i64], there: &mut Vec<i64>) -> Result<PasteReport, Error> {
    let (mut all, mut none) = (PasteReport::default(), None);
    for (k, l) in levels.iter().enumerate() {
        match ddc_model::tick_part(k, levels.len(), || lay(m, clip, To::Level(*l), |_, _| Ok(()))) {
            Ok(r) => join_reports(&mut all, r),
            Err(e) if taken_on(&e).is_some() => there.push(*l),
            // the floor of the original, or one that takes nothing of it
            Err(Error::Invalid(why)) if why == SAME_LEVEL || why.starts_with(NOTHING_PLACED) => {
                all.skipped.extend(left_out(clip, &why));
                none = none.or(Some(Error::Invalid(why)));
            }
            Err(e) => return Err(e),
        }
    }
    if !all.created.is_empty() {
        return Ok(all);
    }
    match none {
        _ if !there.is_empty() => Err(taken_error(there)),
        Some(e) => Err(e),
        None => m.clip_paste_levels(clip, levels),
    }
}

/// The elements of the copy a refusal [`NOTHING_PLACED`] gives reasons for.
fn left_out(clip: &Clip, why: &str) -> Vec<(String, i64, String)> {
    let Some(list) = why.strip_prefix(NOTHING_PLACED) else { return vec![] };
    let list = list.trim_start_matches(": ").split(", ").filter_map(|x| x.split_once('/'));
    let of = |(t, w): (&str, &str)| {
        let mut ids: Vec<i64> = clip.roots.iter().filter(|r| r.0 == t).map(|r| r.1).collect();
        if ids.is_empty() {
            // an area of the storey is no element of the copy
            ids.push(0);
        }
        ids.into_iter().map(|id| (t.to_string(), id, w.to_string())).collect::<Vec<_>>()
    };
    list.flat_map(of).collect()
}

fn join_reports(all: &mut PasteReport, r: PasteReport) {
    all.created.extend(r.created);
    all.skipped.extend(r.skipped);
    for (dst, src) in [(&mut all.phases_missing, r.phases_missing), (&mut all.demolition_dropped, r.demolition_dropped)] {
        for (name, n) in src {
            match dst.iter_mut().find(|p| p.0 == name) {
                Some(p) => p.1 += n,
                None => dst.push((name, n)),
            }
        }
    }
    for (dst, src) in [(&mut all.materials_created, r.materials_created), (&mut all.materials_differ, r.materials_differ)] {
        for n in src {
            if !dst.contains(&n) {
                dst.push(n);
            }
        }
    }
}

/// Names the levels where the same copy already stands, with the reason.
fn on_levels(ed: &Editor, levels: &[i64]) -> String {
    let rows = level_rows(&ed.model);
    let names: Vec<&str> = levels.iter().filter_map(|l| rows.iter().find(|r| r.0 == *l)).map(|r| r.1.as_str()).collect();
    format!("{}: {}", names.join(", "), t("clip.why.same_level"))
}

impl State {
    /// What waits for a click now; the typed value and the snap belonged to the one before.
    fn arm(&mut self, a: Option<Armed>) {
        self.armed = a;
        self.input.clear();
        self.snap = None;
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn t(key: &str) -> String {
    crate::tr(key, &[])
}

/// `f` on the clipboard of the app.
#[cfg(not(test))]
fn with_clip<T>(f: impl FnOnce(&mut Option<Arc<Clip>>) -> T) -> Option<T> {
    CLIP.lock().ok().map(|mut c| f(&mut c))
}

/// Tests run side by side in one process: each thread is an app with a clipboard of its own.
#[cfg(test)]
fn with_clip<T>(f: impl FnOnce(&mut Option<Arc<Clip>>) -> T) -> Option<T> {
    thread_local! {
        static CLIP: RefCell<Option<Arc<Clip>>> = const { RefCell::new(None) };
    }
    Some(CLIP.with(|c| f(&mut c.borrow_mut())))
}

/// Elements are on the clipboard: paste has something to place.
pub(crate) fn has_elements() -> bool {
    clip_now().is_some()
}

fn clip_now() -> Option<Arc<Clip>> {
    with_clip(|c| c.clone()).flatten()
}

fn set_clip(c: Clip) -> Arc<Clip> {
    let c = Arc::new(c);
    with_clip(|g| *g = Some(c.clone()));
    c
}

/// Serializing a 20k-element snapshot must not hold up the frame.
fn publish(c: Arc<Clip>) {
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let out = Outbox::default();
    with(|s| s.pending = Some(out.clone()));
    let lost = out.clone();
    // serializes a snapshot copy; the clipboard of the app itself is untouched
    let work = move || {
        let text = c.to_text();
        let text = if text.len() > OS_TEXT_MAX {
            c.marker_for(&format!("{}{gen}", own_tag()))
        } else {
            text
        };
        if let Ok(mut g) = out.lock() {
            *g = Some(text);
        }
    };
    // a page has no threads: the text is made at once, or the clipboard would never get it
    if crate::web_files::in_browser() {
        return work();
    }
    let _ = crate::jobs::spawn_guarded(
        "clip-publish",
        work,
        // the same marker as for an oversized snapshot: pending is cleared, nothing is lost
        move |_| {
            if let Ok(mut g) = lost.lock() {
                *g = Some(Clip::marker(&format!("{}{gen}", own_tag())));
            }
        },
    );
}

/// Data-table rectangle for the next clipboard event dispatch.
pub(crate) fn note_table(rect: egui::Rect) {
    with(|s| s.table_rect = Some(rect));
}

/// Test only: the last press was in the table.
#[cfg(test)]
pub(crate) fn focus_table() {
    with(|s| s.focus = Focus::Table);
}

/// Clears everything waiting for a click: another command cancels paste and match, but not a group edit.
pub fn reset() {
    with(|s| s.arm(None));
}

/// Command of what waits for a click, while `handle` would take it (`interact::Scope`).
pub fn armed_command(ed: &Editor) -> Option<&'static str> {
    if !alive(ed) {
        return None;
    }
    with(|s| match s.armed {
        Some(Armed::Paste(_)) => Some("edit.paste"),
        Some(Armed::Match(..)) => Some("mod.match"),
        Some(Armed::Place(..)) => Some("mod.group_place"),
        None => None,
    })
}

/// Selection codes for rebar and analytical tracks: the table does not match the structural kind.
const EXT_TABLES: [(u16, &str); 3] = [
    (0x1B10, "rebar_set"),
    (0x1B11, "analytical_adj"),
    (crate::scene_ids::EXT_TOPO, "toposolid"),
];

pub(crate) fn sel_item(s: Sel) -> Option<(String, i64)> {
    let (k, id): (&str, i64) = match s {
        Sel::Wall(i) => ("wall", i),
        Sel::Opening(i) => ("opening", i),
        Sel::Curtain(i) | Sel::Panel(i, _) => ("curtain_wall", i),
        Sel::Slab(i) => ("slab", i),
        Sel::Room(i) => ("room", i),
        Sel::Mass(i) => ("mass", i),
        Sel::Mep(i) => ("mep_run", i),
        Sel::Comp(i) => ("comp", i),
        Sel::Anno(i) => ("anno", i),
        Sel::Body(k, i) => (k.table(), i),
        Sel::Ext(c, i) => {
            if c == crate::scene_ids::EXT_SOLID {
                ("solid", i)
            } else if let Some(x) = EXT_TABLES.iter().find(|x| x.0 == c) {
                (x.1, i)
            } else {
                (struct_table(crate::editor::structx::kind_of(c)?), i)
            }
        }
    };
    Some((k.to_string(), id))
}

fn struct_table(kind: &'static str) -> &'static str {
    if kind == "footing" {
        "iso_footing"
    } else {
        kind
    }
}

pub(crate) fn pick_item(p: Pick) -> Option<(String, i64)> {
    if let Some(s) = p.sel() {
        return sel_item(s);
    }
    let k = match p.cat {
        Cat::Roof => "roof",
        Cat::Stair => "stair",
        Cat::Railing => "railing",
        Cat::Ceiling => "ceiling",
        Cat::Column => "col",
        Cat::Beam => "beam",
        Cat::Mesh => "mesh",
        _ => return None,
    };
    Some((k.to_string(), p.id))
}

fn edge_items(a: &EditorApp) -> Items {
    crate::roof_edge_scene::selected(a)
        .into_iter()
        .map(|e| {
            let k = if e.kind() == "taper" {
                "roof_taper"
            } else {
                e.kind()
            };
            (k.to_string(), e.id())
        })
        .collect()
}

/// What Delete takes from the 3D selection. Unlike `items`, a panel stays a sub-element.
pub(crate) fn delete_extra(a: &EditorApp) -> crate::editor::delete::Extra {
    let mut x = crate::editor::delete::Extra::default();
    for p in &a.view.e3.sel {
        if let Some(s @ Sel::Panel(..)) = p.sel() {
            x.panels.push(s);
            continue;
        }
        let item = match p.cat {
            Cat::Ext(c) => sel_item(Sel::Ext(c, p.id)),
            _ => pick_item(*p),
        };
        match item {
            Some(i) => x.items.push(i),
            None if p.cat == Cat::Ext(crate::scene_ids::EXT_ROOF_EDGE) => {}
            None => x.refused += 1,
        }
    }
    x.items.extend(edge_items(a));
    x
}

/// Everything selected in the plan and in a 3D view on screen: (table, id) without repeats.
pub(crate) fn items(a: &EditorApp) -> Items {
    let mut out: Items = a.ed.selection.iter().filter_map(|s| sel_item(*s)).collect();
    out.extend(crate::view_cmds::sel_3d(a).iter().filter_map(|p| pick_item(*p)));
    out.extend(edge_items(a));
    let mut seen = std::collections::HashSet::new();
    out.retain(|x| seen.insert(x.clone()));
    out
}

pub(crate) fn refs(v: &[(String, i64)]) -> Vec<(&str, i64)> {
    v.iter().map(|x| (x.0.as_str(), x.1)).collect()
}

pub(crate) fn sel_of(table: &str, id: i64) -> Option<Sel> {
    Some(match table {
        "wall" => Sel::Wall(id),
        "opening" => Sel::Opening(id),
        "curtain_wall" => Sel::Curtain(id),
        "slab" => Sel::Slab(id),
        "room" => Sel::Room(id),
        "mass" => Sel::Mass(id),
        "mep_run" => Sel::Mep(id),
        "comp" => Sel::Comp(id),
        "anno" => Sel::Anno(id),
        "iso_footing" => return crate::editor::structx::sel("footing", id),
        "strip_footing" | "raft" | "brace" | "truss" | "beam_system" | "ramp" | "zone" | "roof"
        | "shaft" | "stair" | "railing" | "grid" | "ref_plane" => {
            return crate::editor::structx::sel(table, id)
        }
        "solid" => Sel::Ext(crate::scene_ids::EXT_SOLID, id),
        // an axis is selected by its member, not by the row of its adjustment
        "analytical_adj" => return None,
        t => match BodyKind::from_table(t) {
            Some(k) => Sel::Body(k, id),
            None => return crate::elem::by_table(t)?.sel(id),
        },
    })
}

/// Key of the sentence for an element a paste left out.
fn why_key(table: &str, reason: &str) -> &'static str {
    match (table, reason) {
        (_, SKIP_NO_LEVEL) => "clip.why.no_level",
        (_, SKIP_ROOMS) => "clip.why.rooms",
        (_, SKIP_HEIGHT) => "clip.why.height",
        (_, "view") => "clip.why.view",
        (_, "refs") => "clip.why.refs",
        (ddc_model::SKIPPED_AREA, _) => "clip.why.area",
        ("rebar_set", _) => "clip.why.rebar",
        ("analytical_adj", _) => "clip.why.axis",
        ("opening" | "comp", _) => "clip.why.opening",
        _ => "clip.why.host",
    }
}

/// Each reason once, in the user's language.
pub(crate) fn why_text<'a>(reasons: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut keys: Vec<&str> = vec![];
    for (table, reason) in reasons {
        let k = why_key(table, reason);
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    keys.into_iter().map(t).collect::<Vec<_>>().join(". ")
}

/// A refused paste in the user's language; `None` for any other error.
fn paste_refusal(e: &Error) -> Option<String> {
    let Error::Invalid(m) = e else { return None };
    if m == SAME_LEVEL {
        return Some(t("clip.why.same_level"));
    }
    let list = m.strip_prefix(NOTHING_PLACED)?.trim_start_matches(": ");
    let why = why_text(list.split(", ").filter_map(|x| x.split_once('/')));
    let head = t("clip.why.nothing");
    Some(if why.is_empty() { head } else { format!("{head}. {why}") })
}

fn report(ed: &mut Editor, e: &Error) {
    if let Some(levels) = taken_on(e) {
        let why = if levels.is_empty() { crate::modify_tools::already_there() } else { on_levels(ed, &levels) };
        ed.say(crate::status::Severity::Refusal, why);
        return;
    }
    match paste_refusal(e) {
        Some(s) => ed.status = Some(s),
        None if matches!(e, Error::Cancelled) => ed.status = Some(t("job.cancelled")),
        None => crate::constraints_ui::show(ed, e),
    }
}

/// The selection is editable only in select mode: another tool clears the click wait.
fn alive(ed: &Editor) -> bool {
    !ed.tool_armed()
}

/// Runs the action as one undo step and writes the result to the status line.
pub(crate) fn run(
    ed: &mut Editor,
    ok: &str,
    f: impl Fn(&mut Model) -> Result<(), Error> + Send + Sync + 'static,
) -> bool {
    match ed.run_op(OpFn(Arc::new(f))) {
        Ok(()) => {
            ed.status = Some(t(ok));
            true
        }
        Err(e) => {
            report(ed, &e);
            false
        }
    }
}

/// Selection with whole group instances; while an instance is being edited, its members are taken one by one.
fn expanded(a: &EditorApp) -> Items {
    let list = items(a);
    if with(|s| s.editing.is_some()) {
        return list;
    }
    let got = a.ed.model.group_expand(&refs(&list));
    got.unwrap_or(list)
}

/// `c` as notes, when it holds nothing else and all stand in one view.
fn notes_of(ed: &Editor, c: &Clip) -> Option<Notes> {
    let mut from = None;
    let (mut items, mut dims) = (vec![], vec![]);
    for (kind, id) in &c.roots {
        let n = (kind == "anno").then(|| ed.model.anno(*id).ok()).flatten()?;
        if *from.get_or_insert(n.view) != n.view {
            return None;
        }
        dims.push(n.dim.as_ref().map(|s| s.id));
        items.push(AnnoBatchItem {
            shape: n.shape,
            text: n.text_style.map(|_| n.text),
            line: n.line_style.map(|_| n.line),
        });
    }
    Some(Notes { project: c.project.clone(), roots: c.roots.clone(), from: from?, items, dims, last: None })
}

/// The view on screen a paste puts the copied notes in; None: the clipboard holds something else,
/// or a click in the plan places it.
pub(crate) fn notes_view(a: &EditorApp) -> Option<AnnoView> {
    use crate::view_cmds::ViewTab;
    let view = match crate::view_cmds::view_tabs(a).1 {
        ViewTab::Plan => AnnoView::Plan(a.ed.level),
        ViewTab::Section(id) => AnnoView::Section(id),
        ViewTab::Drafting(id) => AnnoView::Drafting(id),
        ViewTab::D3 | ViewTab::Sheet(_) => return None,
    };
    let clip = clip_now()?;
    with(|s| {
        let n = s.notes.as_ref().filter(|n| n.project == clip.project && n.roots == clip.roots)?;
        let by_click = matches!((n.from, view), (AnnoView::Plan(_), AnnoView::Plan(_)));
        (!by_click).then_some(view)
    })
}

/// Pastes the copied notes into `view`: in the middle of it, or beside the ones that stand there.
fn paste_notes(a: &mut EditorApp, view: AnnoView) {
    let mid = match view {
        AnnoView::Section(_) => a.section_view_mut().map(|v| v.center),
        AnnoView::Drafting(_) => Some(crate::drafting_view::center()),
        _ => Some(a.plan.center),
    };
    let step = a.ed.model.anno_scale(view).unwrap_or(100.0) * 0.01;
    let found = with(|s| {
        let n = s.notes.as_ref()?;
        let aside = v2(step, -step);
        let by = match n.last {
            Some((v, was)) if v == view => was + aside,
            _ if n.from == view => aside,
            _ => {
                let pts: Vec<(f64, f64)> = n.items.iter().flat_map(|i| i.shape.grips()).collect();
                let lo = pts.iter().fold(v2(f64::MAX, f64::MAX), |m, p| v2(m.x.min(p.0), m.y.min(p.1)));
                let hi = pts.iter().fold(v2(f64::MIN, f64::MIN), |m, p| v2(m.x.max(p.0), m.y.max(p.1)));
                if pts.is_empty() { aside } else { mid? - (lo + hi) * 0.5 }
            }
        };
        let moved = |i: &AnnoBatchItem| AnnoBatchItem { shape: i.shape.translated((by.x, by.y)), ..i.clone() };
        Some((by, n.items.iter().map(moved).collect::<Vec<_>>(), n.dims.clone()))
    });
    let Some((by, list, dims)) = found else { return };
    let n = list.len();
    let ids = Arc::new(Mutex::new(vec![]));
    let out = ids.clone();
    a.ed.set_mode(Mode::Select);
    let f = move |m: &mut Model| {
        let new = m.add_annos_dressed(view, &list, Some(&dims))?;
        if let Ok(mut g) = out.lock() {
            *g = new;
        }
        Ok(())
    };
    if !run(&mut a.ed, "clip.pasted", f) {
        return;
    }
    let ids = ids.lock().map(|g| g.clone()).unwrap_or_default();
    a.ed.selection = ids.into_iter().map(Sel::Anno).collect();
    a.ed.status = Some(crate::tr("clip.pasted", &[("n", &n.to_string()), ("skipped", "0")]));
    with(|s| {
        if let Some(n) = &mut s.notes {
            n.last = Some((view, by));
        }
    });
}

fn copy(a: &mut EditorApp) -> bool {
    let list = expanded(a);
    if list.is_empty() {
        a.ed.status = Some(t("clip.nothing_selected"));
        return false;
    }
    // an axis is drawn from its member and has no row to copy; a copied member brings its own
    let all = list.len();
    let list: Items = list.into_iter().filter(|x| x.0 != "analytical_adj").collect();
    if list.is_empty() {
        a.ed.status = Some(t("clip.why.axis"));
        return false;
    }
    match a.ed.model.clip_copy_at(&refs(&list), a.ed.level) {
        Ok(c) => {
            let n = list.len() - c.unsupported.len();
            let skipped = all - n;
            let notes = notes_of(&a.ed, &c);
            with(|s| s.notes = notes);
            publish(set_clip(c));
            a.ed.status = Some(if skipped == 0 {
                crate::tr("clip.copied", &[("n", &n.to_string())])
            } else {
                crate::tr(
                    "clip.copied_partial",
                    &[("n", &n.to_string()), ("skipped", &skipped.to_string())],
                )
            });
            true
        }
        Err(e) => {
            report(&mut a.ed, &e);
            false
        }
    }
}

fn cut(a: &mut EditorApp) {
    // a panel is selected as its curtain wall: cutting would remove the whole wall
    let panel = |s: Option<Sel>| matches!(s, Some(Sel::Panel(..)));
    if a.ed.selection.iter().any(|s| panel(Some(*s)))
        || crate::view_cmds::sel_3d(a).iter().any(|p| panel(p.sel()))
    {
        a.ed.status = Some(t("clip.cut_panel"));
        return;
    }
    let list = expanded(a);
    if list.is_empty() {
        a.ed.status = Some(t("clip.nothing_selected"));
        return;
    }
    // as in `copy`: an axis carries the number of its member, not of a row of its own
    let all = list.len();
    let list: Items = list.into_iter().filter(|x| x.0 != "analytical_adj").collect();
    if list.is_empty() {
        a.ed.status = Some(t("clip.why.axis"));
        return;
    }
    let clip = match a.ed.model.clip_copy_at(&refs(&list), a.ed.level) {
        Ok(c) => c,
        Err(e) => {
            report(&mut a.ed, &e);
            return;
        }
    };
    // anything not captured in the snapshot is not deleted: there would be no way to restore it
    let gone: Items = list
        .into_iter()
        .filter(|x| !clip.unsupported.contains(x))
        .collect();
    let n = gone.len();
    let kept = all - n;
    let notes = notes_of(&a.ed, &clip);
    // the buffer changes only after the delete: a refusal on a pinned element does not lose it
    let cut_done = move |ed: &mut Editor| {
        with(|s| s.notes = notes);
        publish(set_clip(clip));
        ed.selection.clear();
        if kept > 0 {
            let part = crate::tr("clip.copied_partial", &[("n", &n.to_string()), ("skipped", &kept.to_string())]);
            ed.status = Some(format!("{}. {part}", t("clip.cut_done")));
        }
    };
    if crate::ai::apply_job::take_offload() {
        let op = OpFn(Arc::new(move |m: &mut Model| m.delete_items("wall_cut", &refs(&gone))));
        let then: crate::ai::apply_job::Then = Box::new(move |ed, r| match r {
            Ok(()) => {
                ed.status = Some(t("clip.cut_done"));
                cut_done(ed);
                ed.offer_undo();
                crate::view_gfx_ui::prune_later();
            }
            Err(e) => report(ed, &e),
        });
        crate::ai::apply_job::request_op(&mut a.ed, "cmd.edit.cut", op, then);
        return;
    }
    let ok = run(&mut a.ed, "clip.cut_done", move |m| {
        m.delete_items("wall_cut", &refs(&gone))
    });
    if ok {
        cut_done(&mut a.ed);
        a.view.e3.sel.clear();
    }
}

fn select_created(ed: &mut Editor, r: &PasteReport) {
    let sel: Vec<Sel> = r.created.iter().filter_map(|c| sel_of(&c.0, c.1)).collect();
    if !sel.is_empty() {
        ed.selection = sel;
    }
}

/// What became of a paste.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Put {
    /// Written: how many it made and left out.
    Done(usize, usize),
    /// Long: the worker writes it, starting with the next frame.
    Queued,
    Refused,
}

/// Paste as one undo step; replaying the operation reproduces the same ids. False: refused.
fn commit(ed: &mut Editor, clip: Arc<Clip>, o: Option<PasteOpts>, levels: Vec<i64>) -> bool {
    commit_then(ed, clip, o, levels, |_, _| {}) != Put::Refused
}

/// Same as [`commit`]; (created, skipped) on success, `None` too for a paste long enough to wait
/// for the worker ([`crate::ai::apply_job::long`]).
#[cfg(test)]
pub(crate) fn commit_n(
    ed: &mut Editor,
    clip: Arc<Clip>,
    o: Option<PasteOpts>,
    levels: Vec<i64>,
) -> Option<(usize, usize)> {
    match commit_then(ed, clip, o, levels, |_, _| {}) {
        Put::Done(made, skipped) => Some((made, skipped)),
        Put::Queued | Put::Refused => None,
    }
}

/// [`commit`] with what follows it, done or refused: at once or when the worker is ready.
fn commit_then(
    ed: &mut Editor,
    clip: Arc<Clip>,
    o: Option<PasteOpts>,
    levels: Vec<i64>,
    after: impl FnOnce(&mut Editor, &Result<(usize, usize), Error>) + 'static,
) -> Put {
    let places = if o.is_some() { 1 } else { levels.len() };
    let full: Arc<Mutex<Vec<i64>>> = Arc::default();
    let slot = full.clone();
    let paste = move |m: &mut Model, clip: &Clip| {
        if let Some(o) = o {
            return lay(m, clip, To::At(o), |_, _| Ok(()));
        }
        // of several levels only the free ones are filled, and the others are named
        let mut there = vec![];
        let r = lay_on_levels(m, clip, &levels, &mut there);
        if let Ok(mut g) = slot.lock() {
            *g = there;
        }
        r
    };
    let told = move |ed: &mut Editor, made: &Result<(usize, usize), Error>| {
        let there = full.lock().map(|g| g.clone()).unwrap_or_default();
        if made.is_ok() && !there.is_empty() {
            let done = ed.status.take().unwrap_or_default();
            let msg = format!("{done}. {}", on_levels(ed, &there));
            ed.say(crate::status::Severity::Warning, msg);
        }
        after(ed, made);
    };
    commit_by(ed, clip, places, paste, told)
}

/// A 3D copy whose rise ends on another level is the plan's copy to that level, shifted in plan.
/// Whether it was put; `None`: no level there, or a kind the clipboard does not take. The copy is
/// selected, with `keep` the originals stay so.
pub(crate) fn copy_to_storey(ed: &mut Editor, picked: &[(String, i64)], by: (f64, f64, f64), keep: bool) -> Option<bool> {
    let all = ed.model.group_expand(&refs(picked)).ok()?;
    let clip = ed.model.clip_copy_at(&refs(&all), ed.level).ok()?;
    let to = ed.model.level_by_step(clip.base_level?, by.2).ok()??;
    if !clip.unsupported.is_empty() {
        return None;
    }
    let was = keep.then(|| ed.selection.clone());
    let back = move |ed: &mut Editor, _: &Result<(usize, usize), Error>| {
        if let Some(was) = was {
            ed.selection = was;
        }
    };
    let put = commit_by(ed, Arc::new(clip), 1, move |m, clip| {
        let put = |m: &mut Model| -> Result<(PasteReport, Items), Error> {
            let r = m.clip_paste_storey(clip, to, (by.0, by.1))?;
            let made = r.created.clone();
            Ok((r, made))
        };
        unless_there(m, put, |_, _| Ok(()))
    }, back);
    Some(!matches!(put, Put::Refused | Put::Done(0, _)))
}

fn commit_by(
    ed: &mut Editor,
    clip: Arc<Clip>,
    places: usize,
    paste: impl Fn(&mut Model, &Clip) -> Result<PasteReport, ddc_model::Error> + Send + Sync + 'static,
    after: impl FnOnce(&mut Editor, &Result<(usize, usize), Error>) + 'static,
) -> Put {
    let made = clip.roots.len() * places;
    let out: Arc<Mutex<Option<PasteReport>>> = Arc::new(Mutex::new(None));
    let slot = out.clone();
    let from = clip.clone();
    let op = OpFn(Arc::new(move |m: &mut Model| {
        let r = paste(m, &clip)?;
        if let Ok(mut g) = slot.lock() {
            *g = Some(r);
        }
        Ok(())
    }));
    let finish = move |ed: &mut Editor, res: Result<(), Error>| {
        let n = say_pasted(ed, res, &from, &out);
        after(ed, &n);
        n.ok()
    };
    if crate::ai::apply_job::long(ed, made) {
        // another long edit is under way: this one is refused at once
        let put = if crate::ai::apply_job::busy() { Put::Refused } else { Put::Queued };
        let then = Box::new(move |ed: &mut Editor, r| {
            finish(ed, r);
        });
        crate::ai::apply_job::request_op(ed, "clip.paste_action", op, then);
        return put;
    }
    let res = ed.run_op(op);
    finish(ed, res).map_or(Put::Refused, |n| Put::Done(n.0, n.1))
}

/// Selects what a paste made and says its count and what it left out.
fn say_pasted(
    ed: &mut Editor,
    res: Result<(), Error>,
    from: &Clip,
    out: &Mutex<Option<PasteReport>>,
) -> Result<(usize, usize), Error> {
    match res {
        Ok(()) => {
            let r = out.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
            select_created(ed, &r);
            let mut msg = crate::tr(
                "clip.pasted",
                &[
                    ("n", &r.created.len().to_string()),
                    ("skipped", &r.skipped.len().to_string()),
                ],
            );
            let left = from.skip_reasons(&r);
            if !left.is_empty() {
                msg.push_str(". ");
                msg.push_str(&why_text(left.iter().map(|x| (x.0.as_str(), x.1.as_str()))));
            }
            if !r.materials_differ.is_empty() {
                msg.push_str(". ");
                msg.push_str(&differ_note(&r.materials_differ));
            }
            if !r.phases_missing.is_empty() {
                msg.push_str(". ");
                msg.push_str(&phases_note("clip.phases_missing", &r.phases_missing));
            }
            if !r.demolition_dropped.is_empty() {
                msg.push_str(". ");
                msg.push_str(&phases_note("clip.demolition_dropped", &r.demolition_dropped));
            }
            ed.status = Some(msg);
            Ok((r.created.len(), r.skipped.len()))
        }
        Err(e) => {
            report(ed, &e);
            Err(e)
        }
    }
}

/// Grid step of the 3D paste fallback, m.
const PASTE_STEP: f64 = 1.0;

/// Paste shift in 3D: to the cursor point when the copies then clear the originals, else
/// aside by whole grid steps. Returns the shift and whether it follows the cursor.
pub(crate) fn paste_shift3d(
    bbox: Option<(f64, f64, f64, f64)>,
    center: (f64, f64),
    cursor: Option<(f64, f64)>,
    step: f64,
) -> ((f64, f64), bool) {
    let Some((x0, y0, x1, y1)) = bbox else {
        return ((step, step), false);
    };
    if let Some(c) = cursor {
        let (dx, dy) = (c.0 - center.0, c.1 - center.1);
        let clear = x0 + dx >= x1 || x1 + dx <= x0 || y0 + dy >= y1 || y1 + dy <= y0;
        if clear {
            return ((dx, dy), true);
        }
    }
    let w = x1 - x0 + step;
    (((w / step).ceil() * step, 0.0), false)
}

fn paste(a: &mut EditorApp) {
    let Some(c) = clip_now() else {
        a.ed.status = Some(t("clip.clip_empty"));
        return;
    };
    if let Some(view) = notes_view(a) {
        paste_notes(a, view);
        return;
    }
    // 3D: at the point under the cursor, else aside by whole grid steps; never on the originals
    if a.view3d {
        paste_in_3d(a, c);
        return;
    }
    // Ctrl+V comes here past the command: the click would belong to a plan that is not shown
    if let Some(views) = crate::view_cmds::not_here(a, "edit.paste") {
        let name = t("cmd.edit.paste");
        let msg = crate::tr("view_cmds.not_here", &[("name", &name), ("views", &views)]);
        a.ed.say(crate::status::Severity::Refusal, msg);
        return;
    }
    a.ed.set_mode(Mode::Select);
    a.ed.status = Some(t("clip.paste_hint"));
    with(|s| {
        s.arm(Some(Armed::Paste(c)));
    });
}

fn paste_in_3d(a: &mut EditorApp, c: Arc<Clip>) {
    let zero = a.ed.scene_origin();
    let cur = a.view.e3.cursor_pt.map(|p| zero.to_world(p)).map(|p| (p[0], p[1]));
    let level = PlaceLevel::Base(a.ed.level);
    let (first, at_cursor) = paste_shift3d(c.bbox, c.center(), cur, PASTE_STEP);
    let aside = paste_shift3d(c.bbox, c.center(), None, PASTE_STEP).0;
    let moved = Arc::new(AtomicBool::new(false));
    let slot = moved.clone();
    let paste = move |m: &mut Model, clip: &Clip| {
        let (mut to, mut k) = (first, u32::from(!at_cursor));
        loop {
            let mut next = None;
            // a copy stands there already: the next free place aside
            let look = |m: &Model, made: &[(String, i64)]| -> Result<(), Error> {
                let places = (k + 1..).map(|k| (k, (aside.0 * f64::from(k), aside.1 * f64::from(k))));
                let shifts = places.map(|(k, p)| ((k, p), (p.0 - to.0, p.1 - to.1)));
                next = twin::next_free(m, made, shifts)?;
                Ok(())
            };
            let r = lay(m, clip, To::At(PasteOpts { dx: to.0, dy: to.1, level }), look);
            match next {
                Some(n) if r.as_ref().is_err_and(|e| taken_on(e).is_some()) => (k, to) = n,
                _ => {
                    slot.store(k > 0, Ordering::Relaxed);
                    return r;
                }
            }
        }
    };
    commit_by(&mut a.ed, c, 1, paste, move |ed, made| {
        let Ok((n, skipped)) = *made else { return };
        // a report that says more than the count stays next to the placement note
        let count = crate::tr("clip.pasted", &[("n", &n.to_string()), ("skipped", "0")]);
        let rep = ed.status.take().filter(|r| skipped > 0 || *r != count);
        let key = if moved.load(Ordering::Relaxed) {
            "edit3d.paste.offset"
        } else {
            "edit3d.paste.placed"
        };
        let s = crate::tr(key, &[("n", &n.to_string())]);
        ed.status = Some(rep.map_or(s.clone(), |r| format!("{s}; {r}")));
    });
}

fn paste_aligned(a: &mut EditorApp) {
    let Some(c) = clip_now() else {
        a.ed.status = Some(t("clip.clip_empty"));
        return;
    };
    // what was copied on one floor lands on the floor in view
    let level = a.ed.level;
    if a.ed.model.clip_goes_to(&c, level).unwrap_or(false) {
        commit(&mut a.ed, c, None, vec![level]);
        return;
    }
    let o = PasteOpts {
        dx: 0.0,
        dy: 0.0,
        level: PlaceLevel::Same,
    };
    commit(&mut a.ed, c, Some(o), vec![]);
}

fn level_rows(m: &Model) -> Vec<(i64, String, f64)> {
    let Ok(mut st) = m
        .sql()
        .prepare("SELECT id,name,elevation FROM level ORDER BY elevation DESC")
    else {
        return vec![];
    };
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, f64>(2)?,
        ))
    });
    let out = match rows {
        Ok(v) => v.filter_map(Result::ok).collect(),
        Err(_) => vec![],
    };
    out
}

fn paste_levels(a: &mut EditorApp) {
    if clip_now().is_none() {
        a.ed.status = Some(t("clip.clip_empty"));
        return;
    }
    let list = level_rows(&a.ed.model)
        .into_iter()
        .map(|(id, n, _)| (id, n, false))
        .collect();
    with(|s| s.dialog = Some(Dialog::Levels(list)));
}

/// Which holder of its number the element is now; -1: none.
fn holder(ed: &Editor, x: &(String, i64)) -> i64 {
    ed.model.id_generation(&x.0, x.1).unwrap_or(-1)
}

fn group_named(ed: &Editor, group: i64) -> Option<(String, String)> {
    let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?));
    ed.model.sql().query_row("SELECT name, def FROM el_group WHERE id=?1", [group], row).ok()
}

fn match_cmd(a: &mut EditorApp) {
    let list = items(a);
    match list.as_slice() {
        [] => a.ed.status = Some(t("clip.match_need_sample")),
        [one] => {
            let sample = one.clone();
            a.ed.set_mode(Mode::Select);
            a.ed.status = Some(t("clip.match_hint"));
            let gen = holder(&a.ed, &sample);
            with(|s| s.arm(Some(Armed::Match(sample, gen))));
        }
        [first, rest @ ..] => {
            let (k, id) = first.clone();
            let targets = rest.to_vec();
            let n = targets.len().to_string();
            let done = run(&mut a.ed, "clip.match_done", move |m| {
                m.match_properties((k.as_str(), id), &refs(&targets))
                    .map(|_| ())
            });
            // the first selected is the source: the line says which one
            if done {
                let id = id.to_string();
                a.ed.status = Some(crate::tr("lnp.match_from", &[("id", &id), ("n", &n)]));
            }
        }
    }
}

fn need_two(a: &mut EditorApp) -> Option<Items> {
    let list = items(a);
    if list.len() < 2 {
        a.ed.status = Some(t("clip.join_need_two"));
        return None;
    }
    Some(list)
}

fn join(a: &mut EditorApp) {
    let Some(list) = need_two(a) else { return };
    let joined = a.ed.model.joins().unwrap_or_default();
    let inside = |p: &(String, i64)| list.contains(p);
    let some = joined.iter().any(|(x, y)| inside(x) && inside(y));
    // what still meets is joined first; only a selection with nothing left to join comes apart
    let apart = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = apart.clone();
    let ok = run(&mut a.ed, "clip.joined", move |m| {
        let r = match m.join_selected(&refs(&list)) {
            Err(Error::Invalid(k)) if some && k.starts_with("join: no intersecting") => {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
                m.unjoin_selected(&refs(&list))
            }
            r => r,
        };
        r.map(|_| ())
    });
    if ok && apart.load(std::sync::atomic::Ordering::Relaxed) {
        a.ed.status = Some(t("clip.unjoined"));
    }
}

fn unjoin(a: &mut EditorApp) {
    let Some(list) = need_two(a) else { return };
    run(&mut a.ed, "clip.unjoined", move |m| {
        m.unjoin_selected(&refs(&list)).map(|_| ())
    });
}

fn switch_join(a: &mut EditorApp) {
    let Some(list) = need_two(a) else { return };
    run(&mut a.ed, "clip.join_switched", move |m| {
        m.switch_joins(&refs(&list)).map(|_| ())
    });
}

/// Wall pieces of one line or circle made one wall; what else is selected stays as it is.
fn unite(a: &mut EditorApp) {
    let walls: Vec<i64> = items(a).into_iter().filter(|x| x.0 == "wall").map(|x| x.1).collect();
    if walls.len() < 2 {
        a.ed.status = Some(t("clip.join_need_two"));
        return;
    }
    run(&mut a.ed, "clip.united", move |m| m.unite_walls(&walls).map(|_| ()));
}

fn pin(a: &mut EditorApp) {
    let list = items(a);
    if list.is_empty() {
        a.ed.status = Some(t("clip.nothing_selected"));
        return;
    }
    let all = list
        .iter()
        .all(|x| a.ed.model.is_pinned(&x.0, x.1).unwrap_or(false));
    if all {
        run(&mut a.ed, "clip.unpinned", move |m| {
            m.unpin(&refs(&list)).map(|_| ())
        });
        return;
    }
    let (can, cannot): (Items, Items) = list.into_iter().partition(|x| a.ed.model.can_pin(&x.0));
    // an analysis axis has no element of its own to select, but it has a name
    let named = |x: &(String, i64)| sel_of(&x.0, x.1).or_else(|| crate::elem::by_table(&x.0)?.sel(x.1));
    let kinds: Vec<Sel> = cannot.iter().filter_map(named).collect();
    if can.is_empty() {
        crate::show_subject::offer(&kinds);
        a.ed.status = Some(t("clip.pin_none"));
        return;
    }
    let left = match kinds.as_slice() {
        [] => cannot.len().to_string(),
        k => crate::elem::panel_rule::kinds(&a.ed, k),
    };
    let ok = run(&mut a.ed, "clip.pinned_done", move |m| {
        m.pin(&refs(&can)).map(|_| ())
    });
    if ok && !cannot.is_empty() {
        crate::show_subject::offer(&kinds);
        a.ed.status = Some(crate::tr(
            "clip.pinned_partial",
            &[("skipped", &left)],
        ));
    }
}

fn unpin(a: &mut EditorApp) {
    let list = items(a);
    if list.is_empty() {
        a.ed.status = Some(t("clip.nothing_selected"));
        return;
    }
    // only what is pinned: the model refuses to unpin a free element
    let pinned: Items = list
        .into_iter()
        .filter(|x| a.ed.model.is_pinned(&x.0, x.1).unwrap_or(false))
        .collect();
    if pinned.is_empty() {
        a.ed.status = Some(t("cmd_buttons.unpin.none"));
        return;
    }
    run(&mut a.ed, "clip.unpinned", move |m| {
        m.unpin(&refs(&pinned)).map(|_| ())
    });
}

/// Instances the selection belongs to.
fn instances(a: &EditorApp) -> Vec<i64> {
    let mut out = vec![];
    for (k, id) in items(a) {
        if let Ok(Some(i)) = a.ed.model.group_of(&k, id) {
            if !out.contains(&i) {
                out.push(i);
            }
        }
    }
    out
}

thread_local! {
    static EDIT_OFFER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True once per refusal; the shell turns the status into a toast with "Edit group".
pub(crate) fn take_edit_offer() -> bool {
    EDIT_OFFER.with(|c| c.replace(false))
}

/// A member moved or deleted alone outside group editing would leave its instance unlike the
/// others: the sentence to refuse with.
pub(crate) fn lone_member(ed: &Editor, picked: &[(String, i64)]) -> Option<String> {
    if with(|s| s.editing.is_some()) {
        return None;
    }
    for (kind, id) in picked {
        let Ok(Some(inst)) = ed.model.group_of(kind, *id) else {
            continue;
        };
        let members = ed.model.group_members(inst).unwrap_or_default();
        // a member nothing can select must not block the whole group
        let left = |m: &(String, i64)| sel_of(&m.0, m.1).is_some() && !picked.contains(m);
        if members.iter().any(left) {
            EDIT_OFFER.with(|c| c.set(true));
            return Some(t("clip.lone_member"));
        }
    }
    None
}

pub(crate) fn lone_selected(ed: &Editor, sel: &[Sel]) -> Option<String> {
    let picked: Items = sel.iter().filter_map(|&s| sel_item(s)).collect();
    lone_member(ed, &picked)
}

fn ungroup(a: &mut EditorApp) {
    let list = instances(a);
    if list.is_empty() {
        a.ed.status = Some(t("clip.no_group"));
        return;
    }
    run(&mut a.ed, "clip.ungrouped", move |m| {
        m.group_ungroup_many(&list)
    });
}

fn group_select(a: &mut EditorApp) {
    if instances(a).is_empty() {
        a.ed.status = Some(t("clip.no_group"));
        return;
    }
    let list = expanded(a);
    let sel: Vec<Sel> = list.iter().filter_map(|x| sel_of(&x.0, x.1)).collect();
    if !sel.is_empty() {
        a.ed.selection = sel;
        a.ed.revision += 1;
    }
}

/// The instance all selected elements belong to.
pub(crate) fn whole_instance(ed: &Editor) -> Option<i64> {
    let mut insts = ed.selection.iter().map(|s| {
        let (kind, id) = sel_item(*s)?;
        ed.model.group_of(&kind, id).ok().flatten()
    });
    let first = insts.next()??;
    insts.all(|i| i == Some(first)).then_some(first)
}

/// Elements that stand for themselves; what hangs on a member joins it without being named.
const DRAWN: [&str; 16] = [
    "wall", "curtain_wall", "col", "beam", "brace", "slab", "ceiling", "roof", "stair", "ramp", "iso_footing", "strip_footing",
    "raft", "solid", "mass", "mep_run",
];

fn tops(m: &Model) -> Vec<i64> {
    let top = |t: &&str| m.sql().query_row(&format!("SELECT coalesce(max(id),0) FROM {t}"), [], |r| r.get(0)).unwrap_or(0);
    DRAWN.iter().map(top).collect()
}

/// Elements drawn since `tops` that are in no group.
fn drawn_since(m: &Model, tops: &[i64]) -> Items {
    let mut out = vec![];
    for (table, top) in DRAWN.iter().zip(tops) {
        let sql = format!(
            "SELECT id FROM {table} WHERE id>?1 \
             AND NOT EXISTS(SELECT 1 FROM group_member g WHERE g.kind='{table}' AND g.ref={table}.id) ORDER BY id"
        );
        // a table made on first use holds nothing yet
        let Ok(mut st) = m.sql().prepare(&sql) else { continue };
        let Ok(ids) = st.query_map([top], |r| r.get::<_, i64>(0)) else { continue };
        out.extend(ids.flatten().filter(|id| sel_of(table, *id).is_some()).map(|id| (table.to_string(), id)));
    }
    out
}

fn group_edit(a: &mut EditorApp) {
    if with(|s| s.editing.is_some()) {
        a.ed.status = Some(t("clip.already_editing"));
        return;
    }
    let list = instances(a);
    let [inst] = list.as_slice() else {
        a.ed.status = Some(t("clip.one_group"));
        return;
    };
    let inst = *inst;
    // a nudge of the edit must not join the nudges before it
    a.ed.grip.burst = None;
    let since = a.ed.undo_entries().0;
    let apart = a.ed.model.loose_hosted(inst).unwrap_or_default();
    let held = |x: (String, i64)| {
        let holder = a.ed.model.id_generation(&x.0, x.1).unwrap_or(-1);
        (x, holder)
    };
    let apart: Vec<_> = apart.into_iter().map(held).collect();
    let tops = tops(&a.ed.model);
    with(|s| {
        (s.editing, s.picked, s.since) = (Some((inst, vec![], vec![])), vec![], since);
        (s.apart, s.tops) = (apart, tops);
    });
    a.ed.model.edit_group(Some(inst));
    let members = a.ed.model.group_members(inst).unwrap_or_default();
    a.ed.selection = members.iter().filter_map(|x| sel_of(&x.0, x.1)).collect();
    a.ed.revision += 1;
    a.ed.status = Some(t("clip.edit_hint"));
}

pub(crate) fn group_editing() -> bool {
    with(|s| s.editing.is_some())
}

fn group_add_member(a: &mut EditorApp, add: bool) {
    let list = items(a);
    if with(|s| s.editing.is_none()) {
        a.ed.status = Some(t("clip.not_editing"));
        return;
    }
    if list.is_empty() {
        a.ed.status = Some(t("clip.nothing_selected"));
        return;
    }
    let meant: Vec<_> = list
        .iter()
        .map(|x| (x.clone(), a.ed.model.id_generation(&x.0, x.1).unwrap_or(-1)))
        .collect();
    with(|s| {
        s.picked.retain(|p| !list.contains(&p.0));
        s.picked.extend(meant);
        if let Some((_, adds, removes)) = &mut s.editing {
            for x in list {
                let (to, from) = if add {
                    (&mut *adds, &mut *removes)
                } else {
                    (&mut *removes, &mut *adds)
                };
                from.retain(|y| *y != x);
                if !to.contains(&x) {
                    to.push(x);
                }
            }
        }
    });
    a.ed.status = Some(t(if add {
        "clip.member_added"
    } else {
        "clip.member_removed"
    }));
}

fn group_finish(a: &mut EditorApp) {
    let Some((inst, mut adds, mut removes)) = with(|s| s.editing.clone()) else {
        a.ed.status = Some(t("clip.not_editing"));
        return;
    };
    // a deleted pick is dropped; its number may already be another element's
    let picked = with(|s| s.picked.clone());
    let same = |x: &(String, i64)| {
        let now = a.ed.model.id_generation(&x.0, x.1).unwrap_or(-1);
        picked.iter().any(|p| p.0 == *x && p.1 == now)
    };
    adds.retain(same);
    removes.retain(same);
    let (apart, tops) = with(|s| (s.apart.clone(), s.tops.clone()));
    for x in a.ed.model.loose_hosted(inst).unwrap_or_default() {
        let holder = a.ed.model.id_generation(&x.0, x.1).unwrap_or(-1);
        if apart.contains(&(x.clone(), holder)) && !adds.contains(&x) && !removes.contains(&x) {
            removes.push(x);
        }
    }
    // a refused edit stays open with its list
    if run(&mut a.ed, "clip.group_updated", move |m| {
        m.group_finish_edit(inst, &refs(&adds), &refs(&removes)).map(|_| ())
    }) {
        with(|s| s.editing = None);
        a.ed.model.edit_group(None);
        let drawn = drawn_since(&a.ed.model, &tops).into_iter().map(|x| (inst, x)).collect();
        crate::group_notes::offer(a, drawn, "clip.drawn_beside");
    }
}

/// Abandon the instance edit: the project is as it was when the edit began.
fn group_cancel(a: &mut EditorApp) {
    if with(|s| s.editing.is_none()) {
        a.ed.status = Some(t("clip.not_editing"));
        return;
    }
    // a tool in hand takes back its own picks first and would stop the walk
    a.ed.ix.end(crate::interact::End::Cancel);
    crate::interact::sessions::select::reset(&mut a.ed);
    if !a.ed.undo_since(with(|s| s.since)) {
        return;
    }
    with(|s| s.editing = None);
    a.ed.model.edit_group(None);
    a.ed.status = Some(t("clip.group_cancelled"));
}

/// Deletes a definition with no instances; if instances exist, the model explains the refusal.
fn group_delete_cmd(a: &mut EditorApp) {
    let g = a.ed.model.groups().unwrap_or_default();
    if g.is_empty() {
        a.ed.status = Some(t("clip.no_groups"));
        return;
    }
    with(|s| s.dialog = Some(Dialog::GroupDelete(g)));
}

/// Default name "Group N" (localized), free in the model.
fn free_group_name(m: &Model) -> String {
    let have = m.groups().unwrap_or_default();
    let base = t("clip.group_default");
    let mut n = have.len() + 1;
    loop {
        let name = format!("{base} {n}");
        if !have.iter().any(|g| g.name == name) {
            return name;
        }
        n += 1;
    }
}

fn group_cmd(a: &mut EditorApp) {
    if items(a).is_empty() {
        a.ed.status = Some(t("clip.nothing_selected"));
        return;
    }
    // refused before a name is asked for
    if !instances(a).is_empty() {
        report(&mut a.ed, &Error::Invalid("group: an element already belongs to a group".into()));
        return;
    }
    let name = free_group_name(&a.ed.model);
    with(|s| s.dialog = Some(Dialog::GroupName(name)));
}

/// Makes the group; a refused name stays in the window to be changed.
fn name_group(ed: &mut Editor, name: String, list: Items) {
    let typed = name.clone();
    let ok = run(ed, "clip.grouped", move |m| {
        m.group_create(&name, &refs(&list)).map(|_| ())
    });
    if !ok {
        with(|s| s.dialog = Some(Dialog::GroupName(typed)));
    }
}

/// Takes the name the group window offers, as its button does.
#[cfg(test)]
pub(crate) fn accept_group_name(a: &mut EditorApp) {
    let Some(Dialog::GroupName(name)) = with(|s| s.dialog.take()) else { panic!("no name is asked: {:?}", a.ed.status) };
    let list = expanded(a);
    name_group(&mut a.ed, name, list);
}

fn group_place_cmd(a: &mut EditorApp) {
    let g = a.ed.model.groups().unwrap_or_default();
    if g.is_empty() {
        a.ed.status = Some(t("clip.no_groups"));
        return;
    }
    with(|s| s.dialog = Some(Dialog::GroupPlace(g)));
}

pub(crate) fn arm_place(a: &mut EditorApp, group: i64) {
    let found = group_named(&a.ed, group).and_then(|(name, def)| Some((name, Clip::from_text(&def)?)));
    let Some((name, c)) = found else {
        a.ed.status = Some(t("clip.no_groups"));
        return;
    };
    a.ed.set_mode(Mode::Select);
    a.ed.status = Some(t("clip.place_hint"));
    with(|s| s.arm(Some(Armed::Place(group, name, Arc::new(c)))));
    // a 3D view asks the scope of the armed tool before it draws the ghost or takes the click
    crate::interact::Interaction::refresh(&mut a.ed);
}

pub fn register(app: &mut EditorApp) {
    app.register_command("edit.copy", |a| {
        copy(a);
    });
    app.register_command("edit.cut", cut);
    app.register_command("edit.paste", paste);
    app.register_command("edit.paste_aligned", paste_aligned);
    app.register_command("edit.paste_levels", paste_levels);
    app.register_command("mod.match", match_cmd);
    app.register_command("mod.join", join);
    app.register_command("mod.unjoin", unjoin);
    app.register_command("mod.switch_join", switch_join);
    app.register_command("mod.unite", unite);
    app.register_command("mod.pin", pin);
    app.register_command("mod.unpin", unpin);
    app.register_command("mod.group", group_cmd);
    app.register_command("mod.ungroup", ungroup);
    app.register_command("mod.group_select", group_select);
    app.register_command("mod.group_edit", group_edit);
    app.register_command("mod.group_add", |a| group_add_member(a, true));
    app.register_command("mod.group_remove", |a| group_add_member(a, false));
    app.register_command("mod.group_finish", group_finish);
    app.register_command("mod.group_place", group_place_cmd);
    app.register_command("mod.group_delete", group_delete_cmd);
    app.register_command("mod.group_cancel", group_cancel);
}

/// Element under a plan point: the top candidate.
fn hit(ed: &Editor, p: V2) -> Option<(String, i64)> {
    let c = crate::selection::candidates(ed, p, ed.tool.radius, |_| true);
    c.first().and_then(|g| g.first()).and_then(|s| sel_item(*s))
}

/// Plan events. Motion is only recorded, so it does not interfere with hover and snaps.
pub fn handle(ed: &mut Editor, e: Event) -> bool {
    if let Event::Move(p) = e {
        aim(ed, p);
        return false;
    }
    if with(|s| s.armed.is_none()) {
        return false;
    }
    if !alive(ed) {
        reset();
        return false;
    }
    match e {
        Event::Key(Key::Escape) => {
            reset();
            ed.status = None;
            true
        }
        Event::Key(Key::Enter) => {
            if with(|s| !s.input.is_empty()) {
                place_typed(ed);
                return true;
            }
            let at = with(|s| s.cursor);
            match at {
                Some(p) if with(|s| matches!(s.armed, Some(Armed::Paste(_)))) => click(ed, p),
                _ => {
                    reset();
                    ed.status = None;
                }
            }
            true
        }
        Event::Click(p) => {
            aim(ed, p);
            if with(|s| !s.input.is_empty()) {
                place_typed(ed);
            } else {
                click(ed, with(|s| s.cursor).unwrap_or(p));
            }
            true
        }
        Event::Char(c) if with(|s| matches!(s.armed, Some(Armed::Paste(_)))) => {
            let known = with(|s| crate::units::typed_char(&s.input, c));
            if known {
                with(|s| s.input.push(c));
                if let Some(p) = with(|s| s.raw) {
                    aim(ed, p);
                }
            }
            known
        }
        Event::Key(Key::Backspace) if with(|s| s.input.pop().is_some()) => {
            if let Some(p) = with(|s| s.raw) {
                aim(ed, p);
            }
            true
        }
        _ => false,
    }
}

/// Ends of the ghost that look for a snap of their own.
const SNAP_ENDS: usize = 64;

/// Puts the ghost where a click at `p` would: by the typed value, else by a snap at the cursor
/// (its centre) or at one of its ends, else at the cursor.
fn aim(ed: &Editor, p: V2) {
    let (clip, input) = with(|s| {
        let c = match &s.armed {
            Some(Armed::Paste(c)) | Some(Armed::Place(_, _, c)) => Some(c.clone()),
            _ => None,
        };
        (c, s.input.clone())
    });
    let (mut at, mut mark) = (p, None);
    if let Some(c) = clip {
        let center = v2(c.center().0, c.center().1);
        if let Some(q) = typed_place(ed, &input, center, p).and_then(Result::ok) {
            at = q;
        } else {
            let r = ed.tool.radius;
            let list = |q: V2| crate::snap_refine::gate(ed.snap_list(q, None, r, None), q, ed.tool.no_snap);
            let own = list(p).first().copied();
            let binds = |s: &crate::snap::Snap| {
                use crate::snap::SnapKind::{Center, Endpoint, Intersection, Midpoint, Quadrant};
                matches!(s.kind, Endpoint | Midpoint | Intersection | Center | Quadrant)
            };
            let held = own.filter(binds).map(|s| (s.p, s)).or_else(|| {
                let mut ends: Vec<V2> = c.ghost.iter().flat_map(|g| [v2(g[0], g[1]), v2(g[2], g[3])]).collect();
                if ends.len() > SNAP_ENDS {
                    // the outermost ones: they meet what stands around
                    ends.select_nth_unstable_by(SNAP_ENDS, |a, b| (*b - center).len().total_cmp(&(*a - center).len()));
                    ends.truncate(SNAP_ENDS);
                }
                ends.iter().filter_map(|&e| {
                    let q = p + (e - center);
                    let s = list(q).first().copied().filter(binds)?;
                    Some((p + (s.p - q), s))
                })
                .min_by(|a, b| (a.0 - p).len().total_cmp(&(b.0 - p).len()))
            });
            match (held, own) {
                (Some((q, s)), _) => (at, mark) = (q, Some(s)),
                (None, Some(s)) => (at, mark) = (s.p, Some(s).filter(|_| crate::angle_aid::binding(s.kind))),
                _ => {}
            }
        }
    }
    with(|s| {
        s.raw = Some(p);
        s.cursor = Some(at);
        s.snap = mark;
    });
}

/// The place the typed text names, counted from the original; `None` without text.
fn typed_place(ed: &Editor, text: &str, from: V2, toward: V2) -> Option<Result<V2, String>> {
    if text.is_empty() {
        return None;
    }
    let mark = crate::units::ui_decimal_mark();
    Some(match crate::units::parse_typed(text, ed.tool.units, mark) {
        Ok(v) => crate::wall_tool::typed_target(v, from, toward)
            .ok_or_else(|| crate::modify_tools::bad_length_text(&crate::units::InputError::Empty, text, mark)),
        Err(e) => Err(crate::modify_tools::bad_length_text(&e, text, mark)),
    })
}

/// Pastes at the typed place; text that names none is refused and the ghost stays.
fn place_typed(ed: &mut Editor) {
    let (clip, raw) = with(|s| {
        let c = match &s.armed {
            Some(Armed::Paste(c)) => Some(c.clone()),
            _ => None,
        };
        (c, s.raw)
    });
    let text = with(|s| std::mem::take(&mut s.input));
    let Some(c) = clip else { return };
    let center = v2(c.center().0, c.center().1);
    match typed_place(ed, &text, center, raw.unwrap_or(center)) {
        Some(Ok(q)) => click(ed, q),
        Some(Err(why)) => ed.say(crate::status::Severity::Refusal, why),
        None => {}
    }
}

fn click(ed: &mut Editor, p: V2) {
    let armed = with(|s| s.armed.take());
    match armed {
        Some(Armed::Paste(c)) => {
            let center = c.center();
            let o = PasteOpts {
                dx: p.x - center.0,
                dy: p.y - center.1,
                level: PlaceLevel::Base(ed.level),
            };
            // refused, also by the worker later: the copy stays at the cursor for another place
            let again = c.clone();
            let back = move |ed: &mut Editor, r: &Result<(usize, usize), Error>| {
                if r.as_ref().is_err_and(|e| taken_on(e).is_some()) && alive(ed) {
                    with(|s| {
                        if s.armed.is_none() {
                            s.arm(Some(Armed::Paste(again)));
                        }
                    });
                }
            };
            if commit_then(ed, c.clone(), Some(o), vec![], back) == Put::Refused {
                with(|s| s.armed = Some(Armed::Paste(c)));
            }
        }
        Some(Armed::Match(sample, gen)) => {
            // a deleted source is not replaced by the element that took its number
            if holder(ed, &sample) != gen {
                ed.say(crate::status::Severity::Refusal, t("clip.match_need_sample"));
                return;
            }
            let target = hit(ed, p);
            if let Some(x) = target {
                let (k, id) = sample.clone();
                run(ed, "clip.match_done", move |m| {
                    m.match_properties((k.as_str(), id), &[(x.0.as_str(), x.1)])
                        .map(|_| ())
                });
            } else {
                ed.say(crate::status::Severity::Refusal, t("clip.match_hint"));
            }
            // the sample is kept until Esc: matching usually targets several elements
            with(|s| s.armed = Some(Armed::Match(sample, gen)));
        }
        Some(Armed::Place(group, name, c)) => {
            if group_named(ed, group).is_none_or(|g| g.0 != name) {
                ed.say(crate::status::Severity::Refusal, t("clip.place_prompt"));
                return;
            }
            let level = ed.level;
            let (x, y) = (p.x, p.y);
            let put = move |m: &mut Model| -> Result<((), Items), Error> {
                let inst = m.group_place(group, level, x, y)?;
                Ok(((), m.group_members(inst)?))
            };
            run(ed, "clip.placed", move |m| unless_there(m, put, |_, _| Ok(())));
            with(|s| s.armed = Some(Armed::Place(group, name, c)));
        }
        None => {}
    }
}

/// Lines of the armed paste or group instance where a click would put it.
pub(crate) fn ghost_lines() -> Vec<(V2, V2)> {
    let (c, cur) = with(|s| {
        let c = match &s.armed {
            Some(Armed::Paste(c)) | Some(Armed::Place(_, _, c)) => Some(c.clone()),
            _ => None,
        };
        (c, s.cursor)
    });
    let (Some(c), Some(cur)) = (c, cur) else {
        return vec![];
    };
    let d = cur - v2(c.center().0, c.center().1);
    c.ghost
        .iter()
        .step_by((c.ghost.len() / GHOST_PAINT).max(1))
        .map(|g| (v2(g[0], g[1]) + d, v2(g[2], g[3]) + d))
        .collect()
}

/// Paste ghost at the cursor.
pub fn paint(p: &egui::Painter, t: &crate::ui_kit::Tokens, to_s: &dyn Fn(V2) -> egui::Pos2) {
    let armed = with(|s| matches!(s.armed, Some(Armed::Paste(_) | Armed::Place(..))));
    let (true, Some(cur)) = (armed, with(|s| s.cursor)) else {
        return;
    };
    let stroke = egui::Stroke::new(1.5, t.accent);
    for (a, b) in ghost_lines() {
        p.line_segment([to_s(a), to_s(b)], stroke);
    }
    let (snap, input) = with(|s| (s.snap, s.input.clone()));
    if let Some(sn) = snap {
        crate::plan_view::snap_marker(p, to_s, sn, &[sn], 0, None, t.ov());
    }
    if !input.is_empty() {
        let font = egui::FontId::proportional(ddc_ui::theme::type_size::LABEL);
        crate::modify_tools::text_chip(p, to_s(cur) + egui::vec2(16.0, 16.0), &input, t, font);
    }
}

/// Clipboard events (they do not arrive as keys), output to the system clipboard and windows. Every frame.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    project_changed(a);
    track_focus(ctx);
    if !crate::shell::pane_focus::keys_taken(ctx) || crate::schedule::ui::grid_focused(ctx) {
        let (events, shift) = ctx.input(|i| (i.events.clone(), i.modifiers.shift));
        let focus = with(|s| s.focus);
        let over = with(|s| s.dialog.is_some()) || over_window(ctx);
        for ev in events {
            match ev {
                egui::Event::Copy => match route(focus, over, ClipEv::Copy) {
                    Route::Model => {
                        copy(a);
                    }
                    Route::TableCopy => {
                        a.table_copy = true;
                        ctx.request_repaint();
                    }
                    Route::TablePaste | Route::Ignore => {}
                },
                egui::Event::Cut => {
                    if route(focus, over, ClipEv::Cut) == Route::Model && !a.defer_step("edit.cut") {
                        cut(a);
                    }
                }
                egui::Event::Paste(text) => {
                    match route(focus, over, ClipEv::Paste) {
                        Route::Model => os_paste(a, &text, shift),
                        Route::TablePaste => {
                            a.table_paste = Some(text);
                            ctx.request_repaint();
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    hand_over(ctx);
    if with(|s| s.pending.is_some()) {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    let armed = with(|s| matches!(s.armed, Some(Armed::Paste(_)) | Some(Armed::Place(..))));
    if armed && ctx.input(|i| !i.events.is_empty()) {
        ctx.request_repaint();
    }
    dialogs(a, ctx);
    let (asked, rev) = (a.ed.pending_delete.is_some(), a.ed.revision);
    crate::editor::delete_deps::dialog(&mut a.ed, ctx);
    if asked && a.ed.revision != rev {
        crate::view_gfx_ui::prune_3d_sel(a);
    }
}

/// A different project: the click wait and instance edit referred to ids of the previous model.
fn project_changed(a: &EditorApp) {
    let (path, no) = (a.ed.model.sql().path().unwrap_or(""), a.ed.project.model_no());
    let changed = with(|s| {
        let same = s.project.as_ref().is_some_and(|(p, n)| p == path && *n == no);
        let changed = s.project.is_some() && !same;
        if !same {
            s.project = Some((path.to_string(), no));
        }
        changed
    });
    if changed {
        with(|s| {
            s.arm(None);
            s.editing = None;
            s.notes = None;
        });
    }
}

/// A press in a table routes the clipboard to it; a press elsewhere in the window routes it back to the drawing.
fn track_focus(ctx: &egui::Context) {
    let press = ctx.input(|i| {
        if i.pointer.any_pressed() {
            i.pointer.press_origin()
        } else {
            None
        }
    });
    let rect = with(|s| s.table_rect.take());
    let over = press.is_some_and(|p| {
        ctx.layer_id_at(p)
            .is_some_and(|l| l.order != egui::Order::Background)
    });
    with(|s| {
        if let Some(p) = press.filter(|_| !over) {
            s.focus = if rect.is_some_and(|r| r.contains(p)) {
                Focus::Table
            } else {
                Focus::Canvas
            };
        }
        // the table was closed: focus has nowhere to stay
        if rect.is_none() {
            s.focus = Focus::Canvas;
        }
    });
}

/// Pointer over a popup, menu or list: the clipboard belongs to them, not the model.
fn over_window(ctx: &egui::Context) -> bool {
    let at = ctx.pointer_latest_pos().and_then(|p| ctx.layer_id_at(p));
    at.is_some_and(|l| l.order != egui::Order::Background)
}

/// The prepared text goes to the system clipboard.
fn hand_over(ctx: &egui::Context) {
    let out = with(|s| s.pending.clone());
    if let Some(text) = out.and_then(|o| o.lock().ok().and_then(|mut g| g.take())) {
        if crate::web_files::in_browser() {
            let mark = text_mark(&text);
            with(|s| {
                if s.written.len() >= 16 {
                    s.written.remove(0);
                }
                s.written.push(mark);
                s.unconfirmed = true;
            });
        }
        ctx.copy_text(text);
        with(|s| s.pending = None);
    }
}

/// Whether the clipboard may still hold what it held before the newest copy of this page (the
/// browser can refuse a write without saying): then the own snapshot is what gets pasted.
fn not_sent(text: &str) -> bool {
    let mark = text_mark(text);
    let (newest, older) = with(|s| match s.written.last() {
        Some(&last) if s.unconfirmed => {
            s.unconfirmed = last != mark;
            (last == mark, s.written.contains(&mark))
        }
        _ => (true, false),
    });
    !newest && (older || matches!(incoming(text, &own_tag()), Incoming::Foreign | Incoming::Damaged))
}

/// Paste from the system clipboard. Foreign or corrupt text does not activate the old snapshot.
fn os_paste(a: &mut EditorApp, text: &str, shift: bool) {
    // our own text has not reached the system clipboard yet: it still holds the previous content
    if with(|s| s.pending.is_none()) && !not_sent(text) {
        match incoming(text, &own_tag()) {
            Incoming::Use(c) => {
                set_clip(*c);
            }
            Incoming::Own => {}
            Incoming::TooBig => {
                a.ed.status = Some(t("clip.clip_too_big"));
                return;
            }
            Incoming::Foreign => {
                a.ed.status = Some(t("clip.clip_foreign"));
                return;
            }
            Incoming::Damaged => {
                a.ed.status = Some(t("clip.clip_bad"));
                return;
            }
            Incoming::Newer(why) => {
                a.ed.status = Some(why);
                return;
            }
        }
    }
    reset();
    if shift {
        if !a.defer_step("edit.paste_aligned") {
            paste_aligned(a);
        }
    } else {
        paste(a);
    }
}

/// The window's one primary button; Enter runs it through the dialog scaffold.
fn primary(ui: &mut egui::Ui, label: &str) -> bool {
    crate::ui_kit::primary_action(ui, label, None)
}

fn dialogs(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut d) = with(|s| s.dialog.take()) else {
        return;
    };
    let mut open = true;
    let mut accept = false;
    let mut chosen: Option<i64> = None;
    let delete = matches!(d, Dialog::GroupDelete(_));
    let title = match &d {
        Dialog::Levels(_) => t("cmd.edit.paste_levels"),
        Dialog::GroupName(_) => t("cmd.mod.group"),
        Dialog::GroupPlace(_) => t("cmd.mod.group_place"),
        Dialog::GroupDelete(_) => t("cmd.mod.group_delete"),
    };
    let class = if matches!(d, Dialog::GroupName(_)) {
        crate::ui_kit::DialogSize::Form
    } else {
        crate::ui_kit::DialogSize::Confirm
    };
    crate::ui_kit::Dialog::new("clip.dialog", title, class)
        .open(&mut open)
        .show(ctx, |ui| match &mut d {
            Dialog::Levels(list) => {
                ui.label(t("clip.levels_prompt"));
                for (_, name, on) in list.iter_mut() {
                    ui.checkbox(on, name.as_str());
                }
                ui.add_space(6.0);
                accept = primary(ui, &t("clip.paste_action"));
            }
            Dialog::GroupName(name) => {
                ui.label(t("clip.group_prompt"));
                let r = ui.text_edit_singleline(name);
                // focus once: a field that takes it back every frame keeps Esc from closing the window
                let fid = egui::Id::new("clip.group_name.focused");
                if !ui.data(|d| d.get_temp::<bool>(fid)).unwrap_or(false) {
                    r.request_focus();
                    ui.data_mut(|d| d.insert_temp(fid, true));
                }
                ui.add_space(6.0);
                accept = primary(ui, &t("clip.group_action"));
            }
            Dialog::GroupPlace(list) | Dialog::GroupDelete(list) => {
                ui.label(t(if delete {
                    "clip.group_delete_prompt"
                } else {
                    "clip.place_prompt"
                }));
                for g in list.iter() {
                    let label = crate::tr(
                        "clip.group_row",
                        &[("name", g.name.as_str()), ("n", &g.instances.to_string())],
                    );
                    if ui.button(label).clicked() {
                        chosen = Some(g.id);
                    }
                }
            }
        });
    if !open || accept || chosen.is_some() {
        ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("clip.group_name.focused")));
    }
    if !open {
        return;
    }
    if let Some(g) = chosen {
        if delete {
            run(&mut a.ed, "clip.group_deleted", move |m| m.group_delete(g));
        } else {
            arm_place(a, g);
        }
        return;
    }
    if !accept {
        with(|s| s.dialog = Some(d));
        return;
    }
    match d {
        Dialog::Levels(list) => {
            let levels: Vec<i64> = list.iter().filter(|x| x.2).map(|x| x.0).collect();
            match (clip_now(), levels.is_empty()) {
                (Some(c), false) => {
                    commit(&mut a.ed, c, None, levels);
                }
                _ => a.ed.status = Some(t("clip.levels_none")),
            }
        }
        Dialog::GroupName(name) => {
            let list = expanded(a);
            name_group(&mut a.ed, name, list);
        }
        Dialog::GroupPlace(_) | Dialog::GroupDelete(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notes copied in a section go into a drafting view and back beside themselves, a step each.
    #[test]
    fn copied_notes_are_pasted_into_another_view() {
        use ddc_model::{AnnoShape, TextNote};
        let mut a = EditorApp::new(editor().0, None, "test".into());
        let s = crate::editor::sec::spec_from("S", v2(0.0, 0.0), v2(6.0, 0.0), Some(v2(3.0, 2.0)));
        let sec = a.ed.add_view(&s.unwrap()).unwrap();
        a.ed.model.add_drafting("Detail", 10.0).unwrap();
        let draft = a.ed.model.draftings().unwrap()[0].id;
        let (section, detail) = (AnnoView::Section(sec), AnnoView::Drafting(draft));
        let note = AnnoShape::Text(TextNote::new((3.0, 1.0), "Seal"));
        let id = a.ed.model.add_anno(section, &note, None, None).unwrap();
        a.open_view(sec);
        a.ed.selection = vec![Sel::Anno(id)];
        assert!(copy(&mut a), "{:?}", a.ed.status);

        crate::drafting_view::open(draft);
        assert!(a.run("edit.paste"));
        let at = |a: &EditorApp, view| -> Vec<(f64, f64)> {
            a.ed.model.annos(view).unwrap().iter().map(|n| n.shape.grips()[0]).collect()
        };
        let mid = crate::drafting_view::center();
        assert_eq!(at(&a, detail), vec![(mid.x, mid.y)], "{:?}", a.ed.status);
        assert_eq!(a.ed.selection, vec![Sel::Anno(a.ed.model.annos(detail).unwrap()[0].id)]);
        a.ed.undo();
        assert!(at(&a, detail).is_empty(), "one step");

        a.open_view(sec);
        assert!(a.run("edit.paste"));
        assert!(a.run("edit.paste"));
        let pts = at(&a, section);
        assert_eq!(pts.len(), 3);
        assert!(pts[0] != pts[1] && pts[1] != pts[2] && pts[0] != pts[2], "{pts:?}");
        crate::drafting_view::deactivate();
    }

    /// A copied chain keeps the dimension style it has, not the one chosen since; without one it stays plain.
    #[test]
    fn a_pasted_chain_keeps_its_dimension_style() {
        use ddc_model::{AnnoShape, DimStyle};
        let mut a = EditorApp::new(editor().0, None, "test".into());
        let s = crate::editor::sec::spec_from("S", v2(0.0, 0.0), v2(6.0, 0.0), Some(v2(3.0, 2.0)));
        let sec = a.ed.add_view(&s.unwrap()).unwrap();
        let section = AnnoView::Section(sec);
        let chain = |y: f64| AnnoShape::Dims { pts: vec![(0.0, y), (2.0, y)], at: (0.0, y + 1.0) };
        let plain = a.ed.model.add_anno(section, &chain(5.0), None, None).unwrap();
        let worn = a.ed.model.add_anno(section, &chain(0.0), None, None).unwrap();
        let style = |name: &str| DimStyle { name: name.into(), ..Default::default() };
        let own = a.ed.model.add_dim_style(&style("Own"), &[], &[worn]).unwrap();
        a.ed.model.add_dim_style(&style("Later"), &[], &[]).unwrap();
        a.open_view(sec);
        for (id, want) in [(worn, Some(own)), (plain, None)] {
            a.ed.selection = vec![Sel::Anno(id)];
            assert!(copy(&mut a), "{:?}", a.ed.status);
            assert!(a.run("edit.paste"));
            let [Sel::Anno(new)] = a.ed.selection[..] else { panic!("{:?}", a.ed.selection) };
            assert_ne!(new, id);
            assert_eq!(a.ed.model.anno(new).unwrap().dim.map(|s| s.id), want);
        }
    }

    /// A cut written by the worker keeps its notes too: they go into another view, not the ones copied before.
    #[test]
    fn notes_cut_by_the_worker_are_pasted_into_another_view() {
        use ddc_model::{AnnoShape, TextNote};
        let mut a = EditorApp::new(editor().0, None, "test".into());
        let s = crate::editor::sec::spec_from("S", v2(0.0, 0.0), v2(6.0, 0.0), Some(v2(3.0, 2.0)));
        let sec = a.ed.add_view(&s.unwrap()).unwrap();
        a.ed.model.add_drafting("Detail", 10.0).unwrap();
        let draft = a.ed.model.draftings().unwrap()[0].id;
        let (section, detail) = (AnnoView::Section(sec), AnnoView::Drafting(draft));
        let [old, new] = ["Seal", "Gap"].map(|s| {
            let note = AnnoShape::Text(TextNote::new((3.0, 1.0), s));
            a.ed.model.add_anno(section, &note, None, None).unwrap()
        });
        a.open_view(sec);
        a.ed.selection = vec![Sel::Anno(old)];
        assert!(copy(&mut a), "{:?}", a.ed.status);
        a.ed.selection = vec![Sel::Anno(new)];
        crate::ai::apply_job::offload(|| cut(&mut a));
        long_done(&mut a);
        assert_eq!(a.ed.model.annos(section).unwrap().len(), 1, "{:?}", a.ed.status);

        crate::drafting_view::open(draft);
        assert!(a.run("edit.paste"));
        let made = a.ed.model.annos(detail).unwrap();
        assert!(matches!(&made[..], [n] if matches!(&n.shape, AnnoShape::Text(t) if t.text == "Gap")), "{:?}", a.ed.status);
        crate::drafting_view::deactivate();
    }

    /// Every paste laid by any test: the address of its copy and the thread it ran on.
    static PASTES: Mutex<Vec<(usize, std::thread::ThreadId)>> = Mutex::new(vec![]);

    fn address(clip: &Clip) -> usize {
        std::ptr::from_ref(clip) as usize
    }

    pub(super) fn note_paste(clip: &Clip) {
        PASTES.lock().unwrap().push((address(clip), std::thread::current().id()));
    }

    /// The pastes of `clip` since the last call: whether each ran on this thread, the window's.
    fn pastes(clip: &Clip) -> Vec<bool> {
        let (at, here) = (address(clip), std::thread::current().id());
        let mut all = PASTES.lock().unwrap();
        let own = all.iter().filter(|p| p.0 == at).map(|p| p.1 == here).collect();
        all.retain(|p| p.0 != at);
        own
    }

    /// What `put` would place stands there already.
    fn taken(ed: &mut Editor, put: impl FnOnce(&mut Model) -> Result<Items, Error>) -> bool {
        let stands = ed.model.trial(|m| {
            let made = put(m)?;
            twin::all_stand(m, &made)
        });
        stands.unwrap_or(false)
    }

    /// The same for a copy: with `o` where it says, else at home on `level`.
    fn clip_taken(ed: &mut Editor, clip: &Clip, o: Option<&PasteOpts>, level: Option<i64>) -> bool {
        taken(ed, |m| match (o, level) {
            (Some(o), _) => m.clip_paste(clip, o).map(|r| r.created),
            (None, Some(l)) => m.clip_paste_levels(clip, &[l]).map(|r| r.created),
            (None, None) => Ok(vec![]),
        })
    }

    /// One paste both checks and writes: on the worker when it is long, never before on the
    /// thread of the window. A refused or cancelled one leaves nothing.
    #[test]
    fn a_long_paste_is_laid_once_and_only_by_the_worker() {
        use crate::ai::apply_job;
        let (mut a, clip) = many(200);
        let up = a.ed.model.add_level("Upper", 20.0).unwrap();
        a.ed.reload().unwrap();
        pastes(&clip);
        let state = |a: &EditorApp| (walls(&a.ed), a.ed.undo_len(), a.ed.model.op_top().unwrap());
        let beside = PasteOpts { dx: 0.0, dy: 300.0, level: PlaceLevel::Base(a.ed.level) };
        for (o, levels) in [(Some(beside), vec![]), (None, vec![up])] {
            let was = state(&a);
            assert!(commit(&mut a.ed, clip.clone(), o, levels.clone()));
            assert!(apply_job::busy() && pastes(&clip).is_empty(), "laid before the worker had it");
            long_done(&mut a);
            assert_eq!(pastes(&clip), [false], "{:?}", a.ed.status);
            let now = state(&a);
            assert_eq!((now.0, now.1), (was.0 + 200, was.1 + 1));

            assert!(commit(&mut a.ed, clip.clone(), o, levels.clone()));
            assert!(pastes(&clip).is_empty());
            long_done(&mut a);
            assert_eq!(pastes(&clip), [false]);
            assert_eq!(state(&a), now, "it stands there: {:?}", a.ed.status);
            let why = if o.is_some() { t("clip.why.taken") } else { on_levels(&a.ed, &levels) };
            assert_eq!(a.ed.status, Some(why));
        }
        // 3D: at most one paste more than the one that is kept, however many copies stand there
        a.view.e3.cursor_pt = None;
        for n in [1, 2, 2, 2] {
            let was = state(&a);
            paste_in_3d(&mut a, clip.clone());
            assert!(apply_job::busy() && pastes(&clip).is_empty());
            long_done(&mut a);
            assert_eq!(pastes(&clip), vec![false; n], "{:?}", a.ed.status);
            assert_eq!((walls(&a.ed), a.ed.undo_len()), (was.0 + 200, was.1 + 1));
            assert_eq!(a.ed.status, Some(crate::tr("edit3d.paste.offset", &[("n", "200")])));
        }
        a.ed.undo();
        let was = state(&a);
        let (go, wait) = std::sync::mpsc::channel();
        apply_job::HOLD.with(|h| *h.borrow_mut() = Some(wait));
        paste_in_3d(&mut a, clip);
        assert!(apply_job::step(&mut a).is_some());
        apply_job::cancel();
        go.send(()).unwrap();
        long_done(&mut a);
        assert_eq!((state(&a), a.ed.status.clone()), (was, Some(t("job.cancelled"))));
        // a stop also ends the comparison
        let made: Items = a.ed.walls.iter().map(|w| ("wall".to_string(), w.id)).collect();
        let tok = ddc_geom::cancel::Token::new();
        tok.cancel();
        let r = ddc_geom::cancel::scope(&tok, || twin::all_stand(&a.ed.model, &made));
        assert!(matches!(r, Err(Error::Cancelled)));
        reset();
    }

    /// The next free place in 3D is found from the points of walls, outlines and bodies.
    #[test]
    fn the_next_free_place_in_3d_takes_one_paste_more() {
        let (mut ed, w) = editor();
        let level = ed.level;
        let ty = ed.model.default_slab_type().unwrap().0;
        let outer = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
        let slab = ddc_model::SlabSpec { level, slab_type: ty, offset: 0.0, outer, holes: vec![] };
        let slab = ed.model.add_slab(&slab).unwrap();
        let at = |x: f64, y: f64, z: f64| ddc_geom::v3(x, y, z);
        let body = ddc_geom::mesh::Mesh {
            positions: vec![at(1.0, 0.0, 0.0), at(3.0, 0.0, 0.0), at(1.0, 2.0, 0.0), at(1.0, 0.0, 1.0)],
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
            face_of: vec![0, 1, 2, 3],
        };
        let mesh = ed.model.add_mesh(Some(level), "proxy", "Body", &body).unwrap();
        ed.reload().unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.ed.bg = false;
        a.view.e3.cursor_pt = None;
        for (kind, id) in [("wall", w), ("slab", slab), ("mesh", mesh)] {
            let clip = Arc::new(a.ed.model.clip_copy(&[(kind, id)]).unwrap());
            pastes(&clip);
            let count = format!("SELECT count(*) FROM {kind}");
            for (k, n) in [1, 2, 2].into_iter().enumerate() {
                paste_in_3d(&mut a, clip.clone());
                assert_eq!(pastes(&clip).len(), n, "{kind} {k}: {:?}", a.ed.status);
                let there: usize = a.ed.model.sql().query_row(&count, [], |r| r.get(0)).unwrap();
                assert_eq!(there, k + 2, "{kind}: {:?}", a.ed.status);
            }
        }
    }

    /// A wall left picked in a 3D view that is no longer shown is not copied, cut, pinned or
    /// grouped with the plan selection; with 3D on screen, alone or beside the plan, it is.
    #[test]
    fn a_pick_left_in_a_hidden_3d_view_is_not_taken() {
        use crate::edit3d::pick::Target;
        let app = |beside: bool| {
            let (mut ed, old) = editor();
            let mut spec = crate::edit3d::grips::wall_spec(&ed.model, old).unwrap();
            (spec.a, spec.b) = ((0.0, 5.0), (5.0, 5.0));
            let new = ed.model.add_wall(&spec).unwrap();
            ed.reload().unwrap();
            let mut a = EditorApp::new(ed, None, "test".into());
            a.ed.selection = vec![Sel::Wall(new)];
            a.view.e3.sel = vec![Target::from_sel(Sel::Wall(old)).unwrap()];
            let r = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
            crate::view_cmds::note_rects(r, if beside { r } else { egui::Rect::NOTHING });
            (a, old, new)
        };
        let roots = || {
            let mut r = clip_now().map(|c| c.roots.clone()).unwrap_or_default();
            r.sort();
            r
        };
        let item = |id: i64| ("wall".to_string(), id);

        let (mut a, old, new) = app(false);
        assert_eq!(items(&a), vec![item(new)]);
        assert!(copy(&mut a));
        assert_eq!(roots(), vec![item(new)]);
        cut(&mut a);
        assert_eq!(a.ed.walls.iter().map(|w| w.id).collect::<Vec<_>>(), vec![old], "{:?}", a.ed.status);
        a.ed.undo();
        a.ed.selection = vec![Sel::Wall(new)];
        a.view.e3.sel = vec![Target::from_sel(Sel::Wall(old)).unwrap()];
        pin(&mut a);
        assert_eq!(a.ed.model.pinned().unwrap(), vec![item(new)]);
        // a panel left there does not stop a cut of the plan selection either
        a.ed.undo();
        a.view.e3.sel = vec![Target { cat: Cat::Panel, id: 1, sub: 3 }];
        cut(&mut a);
        assert_eq!(a.ed.walls.len(), 1, "{:?}", a.ed.status);
        // nothing selected on the plan: nothing is copied
        a.view.e3.sel = vec![Target::from_sel(Sel::Wall(old)).unwrap()];
        a.ed.selection.clear();
        assert!(!copy(&mut a));
        cut(&mut a);
        assert_eq!(a.ed.walls.len(), 1);

        let (mut a, old, new) = app(true);
        assert!(copy(&mut a));
        assert_eq!(roots(), vec![item(old), item(new)]);
        cut(&mut a);
        assert!(a.ed.walls.is_empty(), "{:?}", a.ed.status);

        let (mut a, old, new) = app(false);
        a.view3d = true;
        assert_eq!(items(&a), vec![item(new), item(old)]);
        cut(&mut a);
        assert!(a.ed.walls.is_empty(), "{:?}", a.ed.status);
        crate::view_cmds::note_rects(egui::Rect::NOTHING, egui::Rect::NOTHING);
    }

    /// Of several levels only those without the copy are filled; the others are named.
    #[test]
    fn a_paste_to_levels_skips_the_ones_that_have_it_and_names_them() {
        let (mut ed, w) = editor();
        let [first, second] = [("First", 3.0), ("Second", 6.0)].map(|(n, z)| ed.model.add_level(n, z).unwrap());
        ed.reload().unwrap();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        assert!(commit(&mut ed, clip.clone(), None, vec![first]));
        let on = |ed: &Editor, l: i64| {
            ed.model.sql().query_row("SELECT count(*) FROM wall WHERE level=?1", [l], |r| r.get::<_, i64>(0)).unwrap()
        };
        let depth = ed.undo_depth();
        assert!(commit(&mut ed, clip.clone(), None, vec![first, second]));
        assert_eq!((on(&ed, first), on(&ed, second), ed.undo_depth()), (1, 1, depth + 1));
        let why = t("clip.why.same_level");
        let said = ed.status.clone().unwrap_or_default();
        assert!(said.ends_with(&format!(". First: {why}")), "{said}");
        assert!(!commit(&mut ed, clip.clone(), None, vec![first, second]));
        assert_eq!((on(&ed, first), on(&ed, second), ed.undo_depth()), (1, 1, depth + 1));
        let said = ed.status.clone().unwrap_or_default();
        assert!(said.contains("First") && said.contains("Second") && said.contains(&why), "{said}");
        ed.undo();
        assert!(commit(&mut ed, clip, None, vec![second]));
        assert_eq!((on(&ed, first), on(&ed, second)), (1, 1));
    }

    /// What stands there decides, not what was done last: another edit between two pastes changes
    /// nothing, and a copy that was moved away or changed leaves its place free.
    #[test]
    fn a_paste_looks_at_what_stands_there_not_at_the_last_step() {
        let (mut ed, w) = editor();
        let up = ed.model.add_level("Upper", 3.0).unwrap();
        let door = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        ed.model.add_opening(w, &door).unwrap();
        ed.reload().unwrap();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        let edit = |ed: &mut Editor| {
            let name = format!("L{}", ed.undo_depth());
            let at = 20.0 + ed.undo_depth() as f64;
            ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.add_level(&name, at).map(|_| ())))).unwrap();
        };
        let aside = PasteOpts { dx: 0.0, dy: 4.0, level: PlaceLevel::Base(ed.level) };
        for (o, levels) in [(None, vec![up]), (Some(aside), vec![])] {
            assert!(commit(&mut ed, clip.clone(), o, levels.clone()), "{:?}", ed.status);
            let Some(Sel::Wall(copy)) = ed.selection.iter().find(|s| matches!(s, Sel::Wall(_))).copied() else {
                panic!("{:?}", ed.selection)
            };
            edit(&mut ed);
            let (n, steps) = (walls(&ed), ed.undo_depth());
            assert!(!commit(&mut ed, clip.clone(), o, levels.clone()), "doubled: {:?}", ed.status);
            assert_eq!((walls(&ed), ed.undo_depth()), (n, steps));
            // another type is another wall
            let old: i64 = ed.model.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [copy], |r| r.get(0)).unwrap();
            let lay = LayerSpec { material: "Brick".into(), thickness: 0.3 };
            let other = ed.model.add_wall_type(&format!("Other {copy}"), &[lay]).unwrap();
            ed.model.set_wall_type(copy, other).unwrap();
            let on = if o.is_some() { ed.level } else { up };
            assert!(!clip_taken(&mut ed, &clip, o.as_ref(), Some(on)));
            ed.model.set_wall_type(copy, old).unwrap();
            // moved away, the place is free
            ed.model.move_elements(&[ddc_model::Target::Wall(copy)], (0.0, 30.0)).unwrap();
            ed.reload().unwrap();
            assert!(commit(&mut ed, clip.clone(), o, levels), "{:?}", ed.status);
            assert_eq!(walls(&ed), n + 1);
        }
        // in place on the original
        let same = PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Same };
        let n = walls(&ed);
        assert!(!commit(&mut ed, clip, Some(same), vec![]), "{:?}", ed.status);
        assert_eq!(ed.status, Some(t("clip.why.taken")));
        assert_eq!(walls(&ed), n);
    }

    /// What the paste looks at must be there now: not what is demolished or not yet built in the
    /// current phase, and not what belongs to another option.
    #[test]
    fn other_phases_and_other_options_leave_the_place_free() {
        let same = Some(PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Same });
        let (mut ed, w) = editor();
        let ph: Vec<i64> = ed.model.phases().unwrap().iter().map(|p| p.id).collect();
        let (first, last) = (ph[0], *ph.last().unwrap());
        assert_ne!(first, last);
        ed.model.set_current_phase(last).unwrap();
        for (created, demolished) in [(first, None), (last, None), (first, Some(last))] {
            ed.model.set_element_phases(&[("wall", w)], Some(created), Some(demolished)).unwrap();
            ed.reload().unwrap();
            let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
            let n = walls(&ed);
            assert_eq!(commit(&mut ed, clip.clone(), same, vec![]), demolished.is_some(), "{:?}", ed.status);
            assert!(!commit(&mut ed, clip, same, vec![]), "now it stands there");
            assert_eq!(walls(&ed), n + i64::from(demolished.is_some()));
        }
        let (mut ed, w) = editor();
        ed.model.set_element_phases(&[("wall", w)], Some(last), Some(None)).unwrap();
        ed.model.set_current_phase(first).unwrap();
        ed.reload().unwrap();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        assert!(commit(&mut ed, clip, same, vec![]), "not yet built: {:?}", ed.status);

        // the same wall in options A and B; the one of A is cut and put back
        let (mut ed, a) = editor();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", a)]).unwrap());
        let b = ed.model.clip_paste(&clip, &PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Same }).unwrap().created;
        let b = b.iter().find(|x| x.0 == "wall").unwrap().1;
        let (set, oa) = ed.model.add_option_set("Set", "A").unwrap();
        let ob = ed.model.add_option(set, "B").unwrap();
        ed.model.add_to_option(oa, &[("wall".into(), a)]).unwrap();
        ed.model.add_to_option(ob, &[("wall".into(), b)]).unwrap();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", a)]).unwrap());
        ed.model.delete_wall(a).unwrap();
        ed.reload().unwrap();
        assert!(commit(&mut ed, clip.clone(), same, vec![]), "{:?}", ed.status);
        let n = walls(&ed);
        assert!(!commit(&mut ed, clip, same, vec![]), "it stands there again");
        assert_eq!(walls(&ed), n);
    }

    /// A copy of two storeys is found on both, and a door by the wall that holds it.
    #[test]
    fn a_copy_of_two_storeys_is_not_laid_on_itself() {
        let (mut ed, w) = editor();
        let up = ed.model.add_level("Upper", 3.0).unwrap();
        let door = |along: f64| ddc_model::OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        ed.model.add_opening(w, &door(1.0)).unwrap();
        ed.reload().unwrap();
        let one = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        assert!(commit(&mut ed, one, None, vec![up]), "{:?}", ed.status);
        let ids = |ed: &Editor, sql: &str| -> Vec<i64> {
            ed.model.sql().prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        let both = ids(&ed, "SELECT id FROM wall ORDER BY id");
        assert_eq!(both.len(), 2);
        let clip = Arc::new(ed.model.clip_copy(&[("wall", both[0]), ("wall", both[1])]).unwrap());
        let same = Some(PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Same });
        let steps = ed.undo_depth();
        assert!(!commit(&mut ed, clip.clone(), same, vec![]), "laid on the originals");
        assert_eq!((ids(&ed, "SELECT id FROM wall ORDER BY id"), ed.undo_depth()), (both.clone(), steps));
        // a door taken with its wall is looked up in the wall that stands there
        let doors = ids(&ed, "SELECT id FROM opening ORDER BY wall");
        assert_eq!(doors.len(), 2);
        let all = [("wall", both[0]), ("wall", both[1]), ("opening", doors[0]), ("opening", doors[1])];
        let clip = ed.model.clip_copy(&all).unwrap();
        assert!(clip_taken(&mut ed, &clip, same.as_ref(), clip.base_level));
        ed.model.sql().execute("UPDATE opening SET along=3.0 WHERE id=?1", [doors[1]]).unwrap();
        assert!(!clip_taken(&mut ed, &clip, same.as_ref(), clip.base_level), "the upper door stands elsewhere");
    }

    /// Bodies are compared to the last point, roofs by the overhang of each edge.
    #[test]
    fn bodies_and_the_overhangs_of_roof_edges_are_compared() {
        let (mut ed, _) = editor();
        let level = ed.level;
        let same = PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Same };
        let at = |x: f64, y: f64, z: f64| ddc_geom::v3(x, y, z);
        let body = |h: f64| ddc_geom::mesh::Mesh {
            positions: vec![at(-0.0, 0.0, 0.0), at(2.0, 0.0, 0.0), at(0.0, 2.0, 0.0), at(0.0, 0.0, h)],
            triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
            face_of: vec![0, 1, 2, 3],
        };
        let mesh = ed.model.add_mesh(Some(level), "proxy", "Body", &body(1.0)).unwrap();
        let ty = ed.model.default_slab_type().unwrap().0;
        let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let kind = ddc_model::RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
        let spec = ddc_model::RoofSpec { level, slab_type: ty, offset: 3.0, overhang: 0.3, fascia: 0.0, kind };
        let roof = ed.model.add_roof(&spec).unwrap();
        for (kind, id) in [("mesh", mesh), ("roof", roof)] {
            let clip = ed.model.clip_copy(&[(kind, id)]).unwrap();
            assert!(clip_taken(&mut ed, &clip, Some(&same), Some(level)), "{kind}");
            if kind == "roof" {
                ed.model.set_roof_edge_overhangs(id, &[Some(0.8), None, None, None]).unwrap();
            } else {
                ed.model.delete_mesh(id).unwrap();
                ed.model.add_mesh(Some(level), "proxy", "Body", &body(1.5)).unwrap();
            }
            assert!(!clip_taken(&mut ed, &clip, Some(&same), Some(level)), "{kind}: another one stands there");
        }
    }

    /// A slab and a floor of other corners are told apart, and a level that got nothing is not filled.
    #[test]
    fn outlines_are_compared_and_an_empty_paste_fills_no_level() {
        let (mut ed, _) = editor();
        let level = ed.level;
        let ty = ed.model.default_slab_type().unwrap().0;
        let add = |ed: &mut Editor, w: f64, x: f64| {
            let outer = vec![(x, 0.0), (x + w, 0.0), (x + w, 3.0), (x, 3.0)];
            let spec = ddc_model::SlabSpec { level, slab_type: ty, offset: 0.0, outer, holes: vec![] };
            ed.model.add_slab(&spec).unwrap()
        };
        let a = add(&mut ed, 4.0, 0.0);
        add(&mut ed, 5.0, 20.0);
        ed.reload().unwrap();
        let clip = Arc::new(ed.model.clip_copy(&[("slab", a)]).unwrap());
        let o = |dx: f64| Some(PasteOpts { dx, dy: 0.0, level: PlaceLevel::Base(level) });
        assert!(commit(&mut ed, clip.clone(), o(20.0), vec![]), "another outline stands there: {:?}", ed.status);
        assert!(!commit(&mut ed, clip.clone(), o(20.0), vec![]));
        assert!(!twin::all_stand(&ed.model, &[]).unwrap());
        assert!(!taken(&mut ed, |_| Ok(vec![])), "nothing placed is not a copy that stands there");
        assert!(!clip_taken(&mut ed, &clip, None, Some(level)), "the model skips the floor of the original");
    }

    /// Pin names the kinds it had to leave: the analysis axis of a member has no pin.
    #[test]
    fn pin_names_the_kinds_it_leaves() {
        let (ed, w) = editor();
        let axis = Sel::Ext(crate::scene_ids::EXT_ANALYTICAL, 7);
        let mut a = EditorApp::new(ed, None, "test".into());
        a.ed.selection = vec![Sel::Wall(w), axis];
        pin(&mut a);
        assert_eq!(a.ed.model.pinned().unwrap(), vec![("wall".to_string(), w)]);
        let kind = crate::elem::panel_rule::kinds(&a.ed, &[axis]);
        assert!(!kind.is_empty() && kind.parse::<usize>().is_err(), "{kind}");
        assert_eq!(a.ed.status, Some(crate::tr("clip.pinned_partial", &[("skipped", &kind)])));
        // alone it is refused, and nothing is written
        let steps = a.ed.undo_depth();
        a.ed.selection = vec![axis];
        pin(&mut a);
        assert_eq!((a.ed.status.clone(), a.ed.undo_depth()), (Some(t("clip.pin_none")), steps));
    }

    #[test]
    fn a_taken_group_name_stays_in_the_window_and_a_member_opens_none() {
        let (ed, w) = editor();
        let mut a = EditorApp::new(ed, None, "test".into());
        let o = PasteOpts { dx: 0.0, dy: 4.0, level: PlaceLevel::Base(a.ed.level) };
        let clip = Arc::new(a.ed.model.clip_copy(&[("wall", w)]).unwrap());
        assert!(commit(&mut a.ed, clip, Some(o), vec![]));
        let Sel::Wall(other) = a.ed.selection[0] else { panic!("a wall was pasted") };
        name_group(&mut a.ed, "Bay".into(), vec![("wall".into(), w)]);
        assert!(with(|s| s.dialog.is_none()), "{:?}", a.ed.status);
        let steps = a.ed.undo_depth();
        name_group(&mut a.ed, "Bay".into(), vec![("wall".into(), other)]);
        assert!(with(|s| matches!(s.dialog.take(), Some(Dialog::GroupName(n)) if n == "Bay")));
        assert_eq!(a.ed.undo_depth(), steps);
        for (id, asks) in [(w, false), (other, true)] {
            a.ed.selection = vec![Sel::Wall(id)];
            a.ed.status = None;
            group_cmd(&mut a);
            assert_eq!(with(|s| s.dialog.take().is_some()), asks);
            assert_eq!(a.ed.status.is_some(), !asks, "{:?}", a.ed.status);
        }
    }

    /// Join on a selection where only some are joined joins the rest; the next press parts them all.
    #[test]
    fn join_takes_the_ones_left_before_it_parts_the_joined() {
        let (mut ed, w) = editor();
        ed.commit_walls(vec![(v2(1.0, -1.0), v2(1.0, 1.0)), (v2(4.0, -1.0), v2(4.0, 1.0))]);
        let new: Vec<i64> = ed.walls.iter().map(|w| w.id).filter(|id| *id != w).collect();
        let mut a = EditorApp::new(ed, None, "test".into());
        project_changed(&a);
        // the crossing walls may have been joined on their own when drawn
        let own: Vec<_> = a.ed.model.joins().unwrap();
        if !own.is_empty() {
            let all: Vec<(&str, i64)> = [w, new[0], new[1]].map(|id| ("wall", id)).to_vec();
            a.ed.model.unjoin_selected(&all).unwrap();
        }
        let mut press = |ids: &[i64], left: usize, said: &str| {
            a.ed.selection = ids.iter().map(|id| Sel::Wall(*id)).collect();
            let n = a.ed.undo_depth();
            assert!(a.run("mod.join"));
            assert_eq!((a.ed.model.joins().unwrap().len(), a.ed.undo_depth()), (left, n + 1), "{:?}", a.ed.status);
            assert_eq!(a.ed.status, Some(t(said)));
        };
        press(&[w, new[0]], 1, "clip.joined");
        press(&[w, new[0], new[1]], 2, "clip.joined");
        press(&[w, new[0], new[1]], 0, "clip.unjoined");
        reset();
    }

    /// Elements that do not touch have nothing to join: the button says so and changes nothing.
    #[test]
    fn join_of_elements_apart_is_refused_in_words() {
        let (mut ed, w) = editor();
        ed.commit_walls(vec![(v2(0.0, 9.0), v2(4.0, 9.0))]);
        let far = ed.walls.iter().map(|x| x.id).find(|id| *id != w).unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        project_changed(&a);
        a.ed.selection = vec![Sel::Wall(w), Sel::Wall(far)];
        let n = a.ed.undo_depth();
        assert!(a.run("mod.join"));
        assert_eq!((a.ed.undo_depth(), a.ed.status.clone()), (n, Some(t("clip.join_none"))));
        reset();
    }

    /// A paste taken back says nothing of what it did on the way; the notes of the parts before
    /// it are still told.
    #[test]
    fn a_paste_taken_back_leaves_no_notes() {
        let (mut ed, w) = editor();
        ed.model.copy_elements(&[ddc_model::Target::Wall(w)], &[(0.0, 9.0)]).unwrap();
        let twin: i64 = ed.model.sql().query_row("SELECT max(id) FROM wall", [], |r| r.get(0)).unwrap();
        let (level, ty) = (ed.level, ed.model.default_slab_type().unwrap().0);
        let m = &mut ed.model;
        // a slab with a railing on its lower edge: the other outline takes that edge away
        let mut railed = |x: f64| {
            let outer = vec![(x, 20.0), (x + 4.0, 20.0), (x + 4.0, 24.0), (x, 24.0)];
            let slab = ddc_model::SlabSpec { level, slab_type: ty, offset: 0.0, outer, holes: vec![] };
            let slab = m.add_slab(&slab).unwrap();
            let on = m.railing_edge("slab", slab, 0, Some([(x + 1.0, 20.0), (x + 3.0, 20.0)])).unwrap();
            (slab, m.add_railing(&ddc_model::RailingSpec::new(level, on)).unwrap(), x)
        };
        let (first, second) = (railed(0.0), railed(10.0));
        let free = |m: &mut Model, (slab, _, x): (i64, i64, f64)| {
            m.set_slab_boundary(slab, &[(x + 6.0, 20.0), (x + 10.0, 16.0), (x + 10.0, 24.0)], &[])
        };
        let m = &mut ed.model;
        ddc_model::take_loose_railings();
        free(m, first).unwrap();
        // what it lays stands there when the second wall comes onto the first
        let r = unless_there(
            m,
            |m| {
                free(m, second)?;
                m.move_elements(&[ddc_model::Target::Wall(twin)], (0.0, -9.0))?;
                Ok(((), vec![("wall".into(), twin)]))
            },
            |_, _| Ok(()),
        );
        assert_eq!(taken_on(&r.unwrap_err()), Some(vec![]), "wall {w}");
        assert_eq!(ddc_model::take_loose_railings(), [first.1]);
    }

    /// The pieces of a divided wall are one wall again in one step; a wall elsewhere is refused by name.
    #[test]
    fn unite_makes_the_pieces_one_wall_and_says_why_not() {
        let (ed, w) = editor();
        let mut a = EditorApp::new(ed, None, "test".into());
        project_changed(&a);
        let axis = |a: &EditorApp, id: i64| -> [f64; 4] {
            let q = "SELECT ax, ay, bx, by FROM wall WHERE id=?1";
            a.ed.model.sql().query_row(q, [id], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).unwrap()
        };
        let whole = axis(&a, w);
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.split_wall_at(w, (2.0, 0.0)).map(|_| ())))).unwrap();
        let both: Vec<Sel> = a.ed.walls.iter().map(|x| Sel::Wall(x.id)).collect();
        assert_eq!(both.len(), 2);
        let n = a.ed.undo_depth();
        a.ed.selection = both[..1].to_vec();
        assert!(a.run("mod.unite"));
        assert_eq!((a.ed.undo_depth(), a.ed.status.clone()), (n, Some(t("clip.join_need_two"))));
        a.ed.selection = both;
        assert!(a.run("mod.unite"));
        assert_eq!((a.ed.undo_depth(), a.ed.status.clone()), (n + 1, Some(t("clip.united"))));
        let left: Vec<i64> = a.ed.walls.iter().map(|x| x.id).collect();
        assert_eq!(left.len(), 1, "{left:?}");
        assert_eq!(a.ed.selection, [Sel::Wall(left[0])]);
        let now = axis(&a, left[0]);
        assert!(now.iter().zip(&whole).all(|(p, q)| (p - q).abs() < 1e-9), "{now:?}, not {whole:?}");
        a.ed.commit_walls(vec![(v2(0.0, 3.0), v2(5.0, 3.0))]);
        let other = a.ed.walls.iter().map(|x| x.id).find(|id| *id != left[0]).unwrap();
        a.ed.selection = vec![Sel::Wall(left[0]), Sel::Wall(other)];
        let n = a.ed.undo_depth();
        assert!(a.run("mod.unite"));
        let name = format!("{} {other}", crate::level_ask::kind_name(crate::ui_lang_now(), "wall"));
        let why = crate::tr("modify_ops.line.unite_line", &[("what", &name)]);
        assert_eq!((a.ed.undo_depth(), a.ed.status.clone()), (n, Some(why)));
        reset();
    }

    /// Buttons that act on the selection need no point: in a section each does its work in one step.
    #[test]
    fn selection_buttons_work_in_a_section() {
        let (ed, w) = editor();
        let mut a = EditorApp::new(ed, None, "test".into());
        project_changed(&a);
        a.section = Some(1);
        let step = |a: &mut EditorApp, cmd: &str| {
            a.ed.selection = vec![Sel::Wall(w)];
            let n = a.ed.undo_depth();
            assert!(a.run(cmd), "{cmd}");
            if with(|s| matches!(s.dialog, Some(Dialog::GroupName(_)))) {
                with(|s| s.dialog = None);
                let list = items(a);
                name_group(&mut a.ed, "G".into(), list);
            }
            assert_eq!(a.ed.undo_depth(), n + 1, "{cmd}: {:?}", a.ed.status);
        };
        step(&mut a, "mod.pin");
        assert!(a.ed.model.is_pinned("wall", w).unwrap());
        step(&mut a, "mod.pin");
        assert!(!a.ed.model.is_pinned("wall", w).unwrap());
        step(&mut a, "mod.group");
        assert_eq!(instances(&a).len(), 1);
        step(&mut a, "mod.ungroup");
        a.ed.selection = vec![Sel::Wall(w)];
        assert!(instances(&a).is_empty());
        step(&mut a, "mod.delete");
        assert_eq!(walls(&a.ed), 0);
        a.ed.undo();
        assert_eq!(walls(&a.ed), 1, "one undo step");
        reset();
    }

    /// A paste, a paste in 3D and a group instance put twice at one place are there once.
    #[test]
    fn nothing_is_put_twice_at_one_place() {
        let (mut ed, w) = editor();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        let n = ed.undo_depth();
        // plan: the refused copy stays at the cursor and goes to the next place
        for (y, left) in [(3.0, 2), (3.0, 2), (6.0, 3)] {
            if with(|s| s.armed.is_none()) {
                with(|s| s.arm(Some(Armed::Paste(clip.clone()))));
            }
            click(&mut ed, v2(2.5, y));
            assert_eq!(walls(&ed), left, "{y}: {:?}", ed.status);
        }
        assert_eq!(ed.undo_depth(), n + 2);
        // taken back, the place is free again
        ed.undo();
        with(|s| s.arm(Some(Armed::Paste(clip.clone()))));
        click(&mut ed, v2(2.5, 6.0));
        assert_eq!(walls(&ed), 3, "{:?}", ed.status);
        // and it stays free when another edit follows the undo
        ed.undo();
        ed.run_op(OpFn(Arc::new(|m: &mut Model| m.add_level("U", 9.0).map(|_| ())))).unwrap();
        with(|s| s.arm(Some(Armed::Paste(clip.clone()))));
        click(&mut ed, v2(2.5, 6.0));
        assert_eq!(walls(&ed), 3, "{:?}", ed.status);
        reset();

        let (ed, w) = editor();
        let mut a = EditorApp::new(ed, None, "test".into());
        project_changed(&a);
        set_clip(a.ed.model.clip_copy(&[("wall", w)]).unwrap());
        a.view3d = true;
        for _ in 0..3 {
            paste(&mut a);
        }
        // 5 m long, by steps of 1 m aside: 6 m each
        let mut xs: Vec<i64> = a.ed.walls.iter().map(|w| (w.a.x * 1000.0).round() as i64).collect();
        xs.sort_unstable();
        assert_eq!(xs, vec![0, 6000, 12000, 18000], "{:?}", a.ed.status);

        let (mut ed, w) = editor();
        let (group, _) = ed.model.group_create("G", &[("wall", w)]).unwrap();
        ed.reload().unwrap();
        with(|s| s.arm(Some(Armed::Place(group, "G".into(), clip.clone()))));
        for (y, left) in [(4.0, 2), (4.0, 2), (8.0, 3), (4.0, 3)] {
            click(&mut ed, v2(2.5, y));
            assert_eq!(walls(&ed), left, "{y}: {:?}", ed.status);
        }
        reset();
    }

    /// T2.3: the group-name window closes on Esc; its field does not take the focus back every frame.
    #[test]
    fn the_group_name_window_closes_on_esc() {
        use ddc_ui::Lang;
        let mut a = crate::layout_contract::app_in(Lang::En);
        with(|s| s.dialog = Some(Dialog::GroupName("Group 1".into())));
        let ctx = ddc_ui::theme::headless_ctx();
        ctx.set_fonts(ddc_ui::theme::font_definitions());
        // press and release: a second press while the key is still down is a repeat to egui
        let esc: Vec<egui::Event> = [true, false]
            .map(|pressed| egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .to_vec();
        let mut open_after = vec![];
        for events in [vec![], vec![], esc.clone(), vec![], esc] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |c| dialogs(&mut a, c));
            open_after.push(with(|s| s.dialog.is_some()));
        }
        assert!(open_after[2], "the first Esc only leaves the name field");
        assert!(with(|s| s.dialog.is_none()), "two Esc presses close the window");
    }
    use ddc_model::{LayerSpec, WallSpec};

    fn editor() -> (Editor, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let lay = LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        let wt = ed.model.add_wall_type("Test wall", &[lay]).unwrap();
        let level = ed.level;
        let w = ed
            .model
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (5.0, 0.0),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: Some(0.0),
            })
            .unwrap();
        ed.reload().unwrap();
        ed.set_mode(Mode::Select);
        (ed, w)
    }

    fn walls(ed: &Editor) -> i64 {
        ed.model
            .sql()
            .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn paste3d_no_overlap() {
        let bb = Some((0.0, 0.0, 5.0, 0.2));
        let c = (2.5, 0.1);
        let over = |(dx, dy): (f64, f64)| {
            0.0 + dx < 5.0 && 5.0 + dx > 0.0 && 0.0 + dy < 0.2 && 0.2 + dy > 0.0
        };
        // no cursor, cursor on the original, cursor far away
        for cur in [None, Some((2.5, 0.1)), Some((2.5, 10.1))] {
            let (d, at) = paste_shift3d(bb, c, cur, PASTE_STEP);
            assert!(!over(d), "{cur:?}");
            assert_eq!(at, cur.is_some_and(|p| p.1 > 5.0));
        }
        let (ed_, w) = editor();
        let mut ed = ed_;
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        let (d, _) = paste_shift3d(clip.bbox, clip.center(), None, PASTE_STEP);
        let o = PasteOpts {
            dx: d.0,
            dy: d.1,
            level: PlaceLevel::Base(ed.level),
        };
        assert_eq!(commit_n(&mut ed, clip, Some(o), vec![]), Some((1, 0)));
        assert_eq!(walls(&ed), 2);
    }

    /// In 3D the status names the place of the copies and keeps what else the paste has to say.
    #[test]
    fn a_paste_in_3d_keeps_what_the_report_says_beyond_the_count() {
        let (ed, w) = editor();
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        a.ed = ed;
        a.view3d = true;
        a.view.e3.cursor_pt = None;
        let placed = crate::tr("edit3d.paste.offset", &[("n", "1")]);
        let plain = Arc::new(a.ed.model.clip_copy(&[("wall", w)]).unwrap());
        paste_in_3d(&mut a, plain);
        assert_eq!((walls(&a.ed), a.ed.status.clone()), (2, Some(placed.clone())));

        let ph = a.ed.model.phases().unwrap();
        let last = ph[ph.len() - 1].id;
        a.ed.model.rename_phase(last, "Strip out").unwrap();
        a.ed.model.set_element_phases(&[("wall", w)], Some(ph[0].id), Some(Some(last))).unwrap();
        let gone = Arc::new(a.ed.model.clip_copy(&[("wall", w)]).unwrap());
        paste_in_3d(&mut a, gone);
        let said = a.ed.status.clone().unwrap();
        assert_eq!(walls(&a.ed), 3);
        assert!(said.starts_with(&format!("{placed}; ")) && said.contains("Strip out (1)"), "{said}");
    }

    #[test]
    fn a_lone_group_member_is_not_deleted_and_the_whole_group_is() {
        let (mut ed, w) = editor();
        let clip = ed.model.clip_copy(&[("wall", w)]).unwrap();
        let o = PasteOpts {
            dx: 0.0,
            dy: 4.0,
            level: PlaceLevel::Base(ed.level),
        };
        assert!(commit(&mut ed, Arc::new(clip), Some(o), vec![]));
        let Sel::Wall(second) = ed.selection[0] else {
            panic!("a wall was pasted")
        };
        ed.model.group_create("G", &[("wall", w), ("wall", second)]).unwrap();
        ed.selection = vec![Sel::Wall(w)];
        ed.delete_selection();
        assert_eq!(walls(&ed), 2);
        assert!(take_edit_offer());
        ed.selection = vec![Sel::Wall(w), Sel::Wall(second)];
        ed.delete_selection();
        assert_eq!(walls(&ed), 0);
        assert!(!take_edit_offer());
    }

    /// 50 walls pasted onto 4 levels are 200 elements: the worker writes them behind the card.
    #[test]
    fn a_long_paste_runs_behind_the_card_and_a_cancel_leaves_nothing() {
        use crate::ai::apply_job;
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        a.ed.commit_walls((0..50).map(|k| (v2(0.0, f64::from(k)), v2(3.0, f64::from(k)))).collect());
        let levels: Vec<i64> =
            (1..5).map(|k| a.ed.model.add_level(&format!("U{k}"), 20.0 + 3.0 * f64::from(k)).unwrap()).collect();
        a.ed.reload().unwrap();
        let ids: Vec<(&str, i64)> = a.ed.walls.iter().map(|w| ("wall", w.id)).collect();
        assert_eq!(ids.len(), 50);
        let clip = Arc::new(a.ed.model.clip_copy_at(&ids, a.ed.level).unwrap());
        let frames = |a: &mut EditorApp| {
            let t = web_time::Instant::now();
            while apply_job::step(a).is_some() {
                assert!(t.elapsed().as_secs() < 60, "the paste did not come back");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        a.ed.bg = true;
        let (steps, top) = (a.ed.undo_len(), a.ed.model.op_top().unwrap());
        let (go, wait) = std::sync::mpsc::channel();
        apply_job::HOLD.with(|h| *h.borrow_mut() = Some(wait));
        assert!(commit(&mut a.ed, clip.clone(), None, levels.clone()));
        assert!(apply_job::busy() && !apply_job::away(), "the rest of the frame keeps the model");
        assert_eq!(walls(&a.ed), 50);
        assert!(apply_job::step(&mut a).is_some());
        let v = apply_job::view().expect("the card shows the paste");
        assert!(v.cancellable && v.title == "clip.paste_action");
        apply_job::cancel();
        go.send(()).unwrap();
        frames(&mut a);
        assert_eq!((walls(&a.ed), a.ed.undo_len(), a.ed.model.op_top().unwrap()), (50, steps, top));
        assert_eq!(a.ed.status, Some(t("job.cancelled")));

        assert!(commit(&mut a.ed, clip, None, levels));
        frames(&mut a);
        assert_eq!((walls(&a.ed), a.ed.undo_len()), (250, steps + 1));
        let said = crate::tr("clip.pasted", &[("n", "200"), ("skipped", "0")]);
        assert!(a.ed.status.as_deref().is_some_and(|s| s.starts_with(&said)), "{:?}", a.ed.status);
        a.ed.undo();
        assert_eq!(walls(&a.ed), 50);
    }

    fn long_done(a: &mut EditorApp) {
        let t = web_time::Instant::now();
        while crate::ai::apply_job::step(a).is_some() {
            assert!(t.elapsed().as_secs() < 60, "the paste did not come back");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// `n` walls of 3 m along x, one metre apart.
    fn many(n: usize) -> (EditorApp, Arc<Clip>) {
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        a.ed.commit_walls((0..n).map(|k| (v2(0.0, k as f64), v2(3.0, k as f64))).collect());
        a.ed.reload().unwrap();
        let ids: Vec<(&str, i64)> = a.ed.walls.iter().map(|w| ("wall", w.id)).collect();
        assert_eq!(ids.len(), n);
        let clip = Arc::new(a.ed.model.clip_copy_at(&ids, a.ed.level).unwrap());
        reset();
        a.ed.bg = true;
        (a, clip)
    }

    /// 200 walls wait for the worker: the click that queued them is over, only a refused one waits
    /// for another place.
    #[test]
    fn a_queued_click_paste_does_not_arm_itself_again() {
        let (mut a, clip) = many(200);
        let (cx, cy) = clip.center();
        let at = |dx: f64| v2(cx + dx, cy);
        let arm = || with(|s| s.arm(Some(Armed::Paste(clip.clone()))));
        let waits = || with(|s| s.armed.is_some());
        arm();
        click(&mut a.ed, at(10.0));
        assert!(crate::ai::apply_job::busy() && !waits());
        // a second long one meanwhile is refused and stays at the cursor
        arm();
        click(&mut a.ed, at(20.0));
        assert!(waits());
        reset();
        long_done(&mut a);
        assert_eq!(walls(&a.ed), 400, "{:?}", a.ed.status);
        // the place is taken: the worker says so and the copy is at the cursor again
        arm();
        click(&mut a.ed, at(10.0));
        assert!(crate::ai::apply_job::busy() && !waits());
        long_done(&mut a);
        assert!(waits() && !crate::ai::apply_job::busy());
        assert_eq!((walls(&a.ed), a.ed.status.clone()), (400, Some(t("clip.why.taken"))));
        reset();
    }

    /// 50 walls to 5 levels, one of which has them: 200 go behind the card, the full level is named after.
    #[test]
    fn a_queued_paste_to_levels_names_the_level_that_has_the_copy() {
        let (mut a, clip) = many(50);
        let levels: Vec<i64> =
            (1..6).map(|k| a.ed.model.add_level(&format!("U{k}"), 20.0 + 3.0 * f64::from(k)).unwrap()).collect();
        a.ed.reload().unwrap();
        assert!(commit(&mut a.ed, clip.clone(), None, vec![levels[0]]));
        assert_eq!(walls(&a.ed), 100);
        assert!(commit(&mut a.ed, clip, None, levels.clone()));
        assert!(crate::ai::apply_job::busy());
        long_done(&mut a);
        assert_eq!(walls(&a.ed), 300);
        let named = on_levels(&a.ed, &levels[..1]);
        assert!(named.starts_with("U1: ") && a.ed.status.as_deref().is_some_and(|s| s.ends_with(&named)), "{:?}", a.ed.status);
        reset();
    }

    #[test]
    fn commit_is_one_undo_step_and_selects_the_copy() {
        let (mut ed, w) = editor();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        let level = ed.level;
        let o = PasteOpts {
            dx: 0.0,
            dy: 4.0,
            level: PlaceLevel::Base(level),
        };
        assert!(commit(&mut ed, clip, Some(o), vec![]));
        assert_eq!(walls(&ed), 2);
        assert_eq!(ed.selection.len(), 1);
        assert_ne!(ed.selection[0], Sel::Wall(w));
        ed.undo();
        assert_eq!(walls(&ed), 1);
        ed.redo();
        assert_eq!(walls(&ed), 2);
    }

    #[test]
    fn selection_kinds_map_to_tables_and_back() {
        for (k, id) in [
            ("wall", 1),
            ("opening", 2),
            ("slab", 3),
            ("comp", 4),
            ("col", 5),
            ("beam", 6),
            ("mesh", 7),
        ] {
            let s = sel_of(k, id).unwrap();
            assert_eq!(sel_item(s), Some((k.to_string(), id)));
        }
        assert_eq!(
            sel_item(Sel::Panel(9, 2)),
            Some(("curtain_wall".to_string(), 9))
        );
    }

    /// A wait for a click or an open group edit does not outlive its project: match, place and
    /// edit hold ids of the old model, which name other elements in the new one.
    #[test]
    fn nothing_waits_in_another_unsaved_project() {
        let (ed, w) = editor();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        let mut bad = vec![];
        for what in ["paste", "match", "place"] {
            let wait = match what {
                "paste" => Armed::Paste(clip.clone()),
                "match" => Armed::Match(("wall".into(), w), 0),
                _ => Armed::Place(1, "G".into(), clip.clone()),
            };
            project_changed(&a);
            with(|s| s.armed = Some(wait));
            project_changed(&a);
            assert!(with(|s| s.armed.is_some()), "{what}: the same project keeps it");
            a.ed.project.detach(&a.ed.model);
            project_changed(&a);
            if handle(&mut a.ed, Event::Click(v2(1.0, 1.0))) {
                bad.push(what);
            }
            reset();
        }
        with(|s| s.editing = Some((1, vec![], vec![])));
        a.ed.project.detach(&a.ed.model);
        project_changed(&a);
        group_finish(&mut a);
        if a.ed.status != Some(t("clip.not_editing")) {
            bad.push("group edit");
        }
        assert!(bad.is_empty(), "carried into another project: {bad:?}");
    }

    /// The database gives the number of a deleted last wall to the next one.
    #[test]
    fn match_does_not_take_a_new_wall_for_the_deleted_source() {
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        let (ed, target) = editor();
        a.ed = ed;
        let add = |ed: &mut Editor, y: f64, height: f64| {
            let wall_type = ed.walls[0].wall_type;
            let spec = WallSpec {
                a: (0.0, y),
                b: (5.0, y),
                level: ed.level,
                base_offset: 0.0,
                height,
                wall_type,
                offset0: Some(0.0),
            };
            let id = ed.model.add_wall(&spec).unwrap();
            ed.reload().unwrap();
            id
        };
        let height = |ed: &Editor| ed.walls.iter().find(|w| w.id == target).unwrap().height;
        let source = add(&mut a.ed, 4.0, 2.4);
        a.ed.selection = vec![Sel::Wall(source)];
        match_cmd(&mut a);
        assert!(handle(&mut a.ed, Event::Click(v2(2.5, 0.0))));
        assert_eq!(height(&a.ed), 2.4, "the source itself is matched");
        a.ed.undo();
        assert_eq!(height(&a.ed), 3.0);
        a.ed.model.delete_walls(&[source]).unwrap();
        assert_eq!(add(&mut a.ed, 8.0, 5.0), source, "else the test says nothing");
        assert!(handle(&mut a.ed, Event::Click(v2(2.5, 0.0))));
        assert_eq!(height(&a.ed), 3.0, "matched to a wall nobody picked");
        assert!(armed_command(&a.ed).is_none(), "the source is gone: the tool ends");
        reset();
    }

    #[test]
    fn a_group_that_got_the_number_of_a_deleted_one_is_not_placed() {
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        let (ed, w) = editor();
        a.ed = ed;
        let group = |ed: &mut Editor, name: &str| {
            let (g, inst) = ed.model.group_create(name, &[("wall", w)]).unwrap();
            ed.model.group_ungroup(inst).unwrap();
            g
        };
        let first = group(&mut a.ed, "First");
        arm_place(&mut a, first);
        a.ed.model.group_delete(first).unwrap();
        assert_eq!(group(&mut a.ed, "Second"), first, "else the test says nothing");
        assert!(handle(&mut a.ed, Event::Click(v2(9.0, 9.0))));
        assert_eq!(walls(&a.ed), 1, "a group nobody chose is placed");
        reset();
    }

    #[test]
    fn a_new_app_starts_with_no_tool_waiting() {
        with(|s| s.armed = Some(Armed::Match(("wall".into(), 1), 0)));
        let _a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        assert!(with(|s| s.armed.is_none()));
    }

    #[test]
    fn armed_paste_commits_on_click_and_cancels_on_escape() {
        let (mut ed, w) = editor();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        with(|s| s.armed = Some(Armed::Paste(clip.clone())));
        assert!(handle(&mut ed, Event::Key(Key::Escape)));
        assert!(with(|s| s.armed.is_none()));
        assert_eq!(walls(&ed), 1);
        with(|s| s.armed = Some(Armed::Paste(clip)));
        assert!(!handle(&mut ed, Event::Move(v2(9.0, 9.0))));
        assert!(handle(&mut ed, Event::Click(v2(2.5, 6.0))));
        assert_eq!(walls(&ed), 2);
        let y: f64 = ed
            .model
            .sql()
            .query_row("SELECT ay FROM wall ORDER BY id DESC LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(
            (y - 6.0).abs() < 1e-9,
            "center of the copy lands under the cursor"
        );
        assert!(with(|s| s.armed.is_none()));
    }

    /// A paste the model refuses stays at the cursor, and its lines are where the click was.
    #[test]
    fn a_refused_paste_waits_for_another_place() {
        let (mut ed, w) = editor();
        let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
        with(|s| s.armed = Some(Armed::Paste(clip)));
        handle(&mut ed, Event::Move(v2(2.5, 6.0)));
        let lines = ghost_lines();
        assert!(!lines.is_empty());
        assert!(lines.iter().all(|l| (l.0.y - 6.0).abs() < 0.3), "{lines:?}");
        let level = std::mem::replace(&mut ed.level, 987_654);
        assert!(handle(&mut ed, Event::Click(v2(2.5, 6.0))));
        ed.level = level;
        assert_eq!(walls(&ed), 1);
        assert!(with(|s| matches!(s.armed, Some(Armed::Paste(_)))), "the copy is lost");
        handle(&mut ed, Event::Click(v2(2.5, 6.0)));
        assert_eq!(walls(&ed), 2, "{:?}", ed.status);
    }

    #[test]
    fn match_on_an_empty_spot_says_what_to_click() {
        let (mut ed, w) = editor();
        with(|s| s.armed = Some(Armed::Match(("wall".into(), w), 0)));
        ed.status = None;
        assert!(handle(&mut ed, Event::Click(v2(50.0, 50.0))));
        assert_eq!(ed.status, Some(t("clip.match_hint")));
        assert!(with(|s| s.armed.is_some()), "the sample is kept");
        with(|s| s.armed = None);
    }

    #[test]
    fn select_group_without_a_group_says_so() {
        let (ed, w) = editor();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.ed.selection = vec![Sel::Wall(w)];
        a.ed.status = None;
        group_select(&mut a);
        assert_eq!(a.ed.status, Some(t("clip.no_group")));
        assert_eq!(a.ed.selection, vec![Sel::Wall(w)]);
    }

    /// What a cut cannot take stays, and the message counts it.
    #[test]
    fn a_cut_that_leaves_something_says_how_much() {
        let (ed, w) = editor();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.ed.selection = vec![Sel::Wall(w), Sel::Ext(0x1B11, 5)];
        cut(&mut a);
        assert_eq!(walls(&a.ed), 0, "{:?}", a.ed.status);
        let part = crate::tr("clip.copied_partial", &[("n", "1"), ("skipped", "1")]);
        assert!(a.ed.status.as_deref().is_some_and(|s| s.contains(&part)), "{:?}", a.ed.status);
        a.ed.selection = vec![Sel::Ext(0x1B11, 5)];
        let steps = a.ed.undo_len();
        cut(&mut a);
        assert_eq!((a.ed.status.clone(), a.ed.undo_len()), (Some(t("clip.why.axis")), steps));
    }

    #[test]
    fn clipboard_events_follow_the_focused_area() {
        assert_eq!(route(Focus::Canvas, false, ClipEv::Cut), Route::Model);
        assert_eq!(route(Focus::Canvas, false, ClipEv::Paste), Route::Model);
        assert_eq!(route(Focus::Table, false, ClipEv::Copy), Route::TableCopy);
        assert_eq!(route(Focus::Table, false, ClipEv::Cut), Route::Ignore);
        assert_eq!(route(Focus::Table, false, ClipEv::Paste), Route::TablePaste);
        for ev in [ClipEv::Copy, ClipEv::Cut, ClipEv::Paste] {
            assert_eq!(route(Focus::Canvas, true, ev), Route::Ignore);
        }
    }

    #[test]
    fn clipboard_text_is_classified_before_use() {
        let (ed, w) = editor();
        let clip = ed.model.clip_copy(&[("wall", w)]).unwrap();
        assert!(matches!(incoming(&clip.to_text(), "7-"), Incoming::Use(_)));
        assert_eq!(incoming("plain text", "7-"), Incoming::Foreign);
        let next = ddc_model::SCHEMA_VERSION + 1;
        let newer = Clip { schema: next, ..clip.clone() }.to_text();
        match incoming(&newer, "7-") {
            Incoming::Newer(why) => assert!(why.contains(&crate::collab::newer_words(next)), "{why}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(incoming(&Clip::marker("7-3"), "7-"), Incoming::Own);
        assert_eq!(incoming(&Clip::marker("8-3"), "7-"), Incoming::TooBig);
        assert_eq!(incoming(&Clip::marker(""), "7-"), Incoming::TooBig);
        assert_eq!(
            incoming("DDC-CLIP/1\n{\"tables\":", "7-"),
            Incoming::Damaged
        );
    }

    #[test]
    fn nothing_armed_passes_events_through() {
        let (mut ed, _) = editor();
        reset();
        assert!(!handle(&mut ed, Event::Click(v2(0.0, 0.0))));
    }

    #[test]
    fn match_of_two_or_more_names_the_first_as_source() {
        let (mut ed, w) = editor();
        let spec = ed.walls.iter().find(|x| x.id == w).map(|x| x.wall_type).unwrap();
        let w2 = ed
            .model
            .add_wall(&WallSpec {
                a: (0.0, 3.0),
                b: (5.0, 3.0),
                level: ed.level,
                base_offset: 0.0,
                height: 2.5,
                wall_type: spec,
                offset0: Some(0.0),
            })
            .unwrap();
        ed.reload().unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.ed.selection = vec![Sel::Wall(w), Sel::Wall(w2)];
        reset();
        match_cmd(&mut a);
        let want = crate::tr("lnp.match_from", &[("id", &w.to_string()), ("n", "1")]);
        assert_eq!(a.ed.status.as_deref(), Some(want.as_str()));
        assert!(crate::tr_str(true, "lnp.match_from").contains("{id}"));
        assert!(crate::tr_str(false, "lnp.match_from").contains("{n}"));
    }
}

#[cfg(test)]
#[path = "group_cancel_tests.rs"]
mod group_cancel_tests;

#[cfg(test)]
#[path = "group_ops_tests.rs"]
mod group_ops_tests;

#[cfg(test)]
mod group_pick_tests {
    use super::*;

    /// The sample is deleted and a wall of another type takes its number: a click changes nothing
    /// and asks for a sample; an untouched sample still matches.
    #[test]
    fn a_deleted_sample_does_not_hand_over_the_wall_that_took_its_number() {
        let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
        let mut kind = |name: &str| {
            let lay = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
            a.ed.model.add_wall_type(name, &[lay]).unwrap()
        };
        let (t1, t2, t3) = (kind("One"), kind("Two"), kind("Three"));
        let level = a.ed.level;
        let wall = |y: f64, wall_type: i64| ddc_model::WallSpec {
            a: (0.0, y),
            b: (5.0, y),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: Some(0.0),
        };
        let target = a.ed.model.add_wall(&wall(0.0, t1)).unwrap();
        let sample = a.ed.model.add_wall(&wall(3.0, t2)).unwrap();
        a.ed.reload().unwrap();
        let of = |a: &EditorApp| -> i64 {
            a.ed.model.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [target], |r| r.get(0)).unwrap()
        };
        reset();
        a.ed.selection = vec![Sel::Wall(sample)];
        match_cmd(&mut a);
        a.ed.model.delete_walls(&[sample]).unwrap();
        assert_eq!(a.ed.model.add_wall(&wall(6.0, t3)).unwrap(), sample, "else the test says nothing");
        a.ed.reload().unwrap();
        click(&mut a.ed, v2(2.0, 0.1));
        assert_eq!((of(&a), a.ed.status.clone()), (t1, Some(t("clip.match_need_sample"))));
        assert!(with(|s| s.armed.is_none()));
        a.ed.selection = vec![Sel::Wall(sample)];
        match_cmd(&mut a);
        click(&mut a.ed, v2(2.0, 0.1));
        assert_eq!(of(&a), t3);
        reset();
    }

    #[test]
    fn a_deleted_group_pick_does_not_bring_in_the_next_wall_with_its_number() {
        let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
        let lay = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
        let wt = a.ed.model.add_wall_type("Pick wall", &[lay]).unwrap();
        let level = a.ed.level;
        let wall = |y: f64| ddc_model::WallSpec {
            a: (0.0, y),
            b: (5.0, y),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: Some(0.0),
        };
        let first = a.ed.model.add_wall(&wall(0.0)).unwrap();
        let (_, inst) = a.ed.model.group_create("G", &[("wall", first)]).unwrap();
        with(|s| (s.editing, s.picked) = (Some((inst, vec![], vec![])), vec![]));
        let picked = a.ed.model.add_wall(&wall(3.0)).unwrap();
        a.ed.selection = [Sel::Wall(picked)].into_iter().collect();
        group_add_member(&mut a, true);
        a.ed.model.delete_walls(&[picked]).unwrap();
        assert_eq!(a.ed.model.add_wall(&wall(6.0)).unwrap(), picked, "else the test says nothing");
        group_finish(&mut a);
        assert_eq!(a.ed.model.group_members(inst).unwrap().len(), 1);
    }
}

#[cfg(test)]
#[path = "level_create_tests.rs"]
mod level_create_tests;

/// Which pasted materials kept this project's content, by name.
fn differ_note(names: &[String]) -> String {
    let n = names.len().to_string();
    let more = if names.len() > 5 { ", …" } else { "" };
    let list = names.iter().take(5).map(String::as_str).collect::<Vec<_>>().join(", ");
    format!("{} ({list}{more})", crate::tr("clip.materials_differ", &[("n", &n)]))
}

/// The text `key` with a list of phases, each with its number of pasted elements.
fn phases_note(key: &str, phases: &[(String, usize)]) -> String {
    let list = phases.iter().map(|(name, n)| format!("{name} ({n})")).collect::<Vec<_>>().join(", ");
    crate::tr(key, &[("list", &list)])
}

#[cfg(test)]
mod differ_note_tests {
    #[test]
    fn the_missing_phases_are_named_with_their_elements() {
        for key in ["clip.phases_missing", "clip.demolition_dropped"] {
            let note = super::phases_note(key, &[("Strip out".into(), 2), ("Stage 2".into(), 1)]);
            assert!(note.contains("Strip out (2), Stage 2 (1)"), "{note}");
        }
    }

    #[test]
    fn the_materials_that_differ_are_named() {
        let names: Vec<String> = (1..=7).map(|i| format!("M{i}")).collect();
        assert!(super::differ_note(&names).ends_with("(M1, M2, M3, M4, M5, …)"));
        assert!(super::differ_note(&names[..1]).ends_with("(M1)"));
    }
}

#[cfg(test)]
mod page_clipboard_tests {
    use super::*;

    #[test]
    fn a_copy_in_a_page_has_its_clipboard_text_at_once() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        crate::modify_tools::tests::walls(&mut a.ed, &[((0.0, 0.0), (5.0, 0.0))]);
        a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
        crate::web_files::play(true);
        let _ = crate::jobs::threads_asked();
        assert!(copy(&mut a));
        crate::web_files::play(false);
        assert!(!crate::jobs::threads_asked().iter().any(|n| n == "clip-publish"));
        let out = with(|s| s.pending.clone()).unwrap();
        assert!(out.lock().unwrap().is_some());
    }

    #[test]
    fn a_page_pastes_its_own_copy_when_the_browser_did_not_take_it() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        crate::modify_tools::tests::walls(&mut a.ed, &[((0.0, 0.0), (5.0, 0.0))]);
        a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
        crate::web_files::play(true);
        assert!(copy(&mut a));
        let out = with(|s| s.pending.clone()).unwrap();
        let sent = out.lock().unwrap().clone().unwrap();
        hand_over(&egui::Context::default());
        crate::web_files::play(false);
        // the clipboard still holds what was there before
        os_paste(&mut a, "a line from another program", false);
        assert!(with(|s| matches!(s.armed, Some(Armed::Paste(_)))));
        reset();
        // once the clipboard has shown the copy, other text is other text again
        os_paste(&mut a, &sent, false);
        reset();
        os_paste(&mut a, "a line from another program", false);
        assert!(!with(|s| matches!(s.armed, Some(Armed::Paste(_)))));
        assert_eq!(a.ed.status, Some(t("clip.clip_foreign")));
    }

    #[test]
    fn two_pages_do_not_take_each_other_for_themselves() {
        assert_ne!(tag(0, 1), tag(0, 2));
        assert_eq!(tag(7, 1), "7-");
    }
}
