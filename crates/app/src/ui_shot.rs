// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc-app --ui-shot script.txt`: the whole editor UI rendered offscreen, driven by a script of
//! app commands and egui input fed straight into the context. No window, no OS input, no focus.
//!
//! One step per line, `#` starts a comment. Steps run strictly in order, each in its own passes
//! (a `tap` is finished before the next `type` is fed). Setup lines come before the first action:
//!   size 1600x1000 · scale 1 · lang en|ru · theme light|dark · open project.ddc
//! `open` may also come between actions: it loads another project and keeps the plan and 3D view.
//! Actions:
//!   level NAME        plan of that level          fit             fit the plan to the model
//!   reveal [zones] [N]  play the build-up in the window, paused on frame N when given
//!   view X,Y,PX       plan centre (m) and px/m    quiet           dismiss the toasts on screen
//!   run CMD           a command id (arch.wall)    mode select|wall|rect
//!   at X,Y            click the plan at model metres, through the canvas
//!   hover X,Y         move the pointer there      tap X,Y         click at screen points
//!   press [#N] TEXT [>]   click the text TEXT where it is drawn (`#N`: the N-th one from the top), `>`: the
//!                     value beside it in the same row
//!   dbl X,Y           double click the plan at model metres
//!   ribbon CMD [menu] click a ribbon button (`menu`: its caret)  pick-search TEXT, pick-cat NAME  the family picker's filters
//!   point X,Y         move the pointer to screen points (no click; hover in any view)
//!   type TEXT         text into the focused field key enter|escape|tab|backspace
//!   close             as the window's close button
//!   fold SPEC         as `--fold`                 settings PAGE   as `--settings-page`
//!   ai-attach FILE    a file the next `ai-tool` calls carry, as attached to the chat (ids from 1)
//!   ai-tool NAME {JSON}  one tool call of the assistant on the open project, applied; a refusal fails
//!   shot out.png ai [N]  the N-th picture that call returned to the assistant
//!   ai-mode chat|build|review                     select-room NUMBER
//!   click-demo roof|walls|mixed|wall|stair  a small house, that selected  focus NAME  the bar's value field
//!   ui-mode ribbon|rail|minimal  the interface mode (not saved)
//!   icon-style lines|solid|classic       the icon style of the toolbar (not saved)
//!   ai-demo chat|build|steps|grow|ask|ask-long|stream|error|empty|restored|cost-warn|cost-stop|stopped|scene:NAME  a scripted conversation in the AI panel (no network; NAME from ai/ui/demo_buildings.json or demo_frames.json, NAME+services with its building services)
//!   ai-state after-clean|after-error|after-remarks|meter|details|cost-settings|cost-edit|settings-simple|settings-local|settings-advanced  a state of the finished demo turn (after `ai-apply` for after-*)
//!   mcp-on            the agent server on, its token in memory only and not shown
//!   motion-demo       a door, a sliding panel and a post, the clash window with the path check running
//!   ids-demo report|fails|colour|editor  the Checks tab with the sample IDS (tests/shots/ids-pro/house.ids) kept and checked; `colour`: the views coloured by result
//!   task-demo open|export  a long task in progress: the loading window of an IFC open, or the export card
//!   ai-ask just_do|balanced|ask_more[:pin]  the AI ask level (`:pin` keeps it for the project)
//!   frames N          passes before each shot     shot out.png    write the frame
//!   onboard STEP      the first-start wizard on that step (0-based)
//!   density compact|normal|comfortable|touch  the interface density (not saved)
//!   dock browser|props left|right|bottom|float  where that panel stands (not saved)
//!   ui-tour STEP      the interface tour on that step (1-8)
//!   sheet-demo canvas|active|print|props|sets     demo sheets with a title block
//!   library-demo simple|advanced|all|type2|turn  the library window with a family picked, words joined by +; ai-door|ai-empty|ai-made|ai-none: a family made from words
//!   update-demo toast|start|dialog|news|card|mark|hidden|first|note  a newer release announced, or a new user
//!   issues-demo list|detail|form|bad   issues with assignees and due dates in the issues window
//!   coord-demo list|accepted|group|card  three models checked against each other, the checks window on the first clash
//!   versions-demo list|named|compare|ghosts  a project with a named version, its history or its comparison
//!   sleep MS          real time for background jobs, then two passes (at most a minute)
//!   open-sheet N      the project's N-th sheet (1-based) in the view area
//!   sample-demo house|block|office|hall|school  a whole building: layers, roof, footings, site, structure, services
//!                     (`drawing-set` takes a STAGE: basic|permit|construction)
//!   turn DEG          the whole `sample-demo` building turned in plan, before the drawing set is made
//!   set-pdf FILE      every sheet of the project in one PDF; `{lang}` in the name is the language code
//!   set-dxf PREFIX    every sheet as PREFIX_<n>.dxf, and the model as PREFIX_model.dxf
//!   issue TEXT        a revision of that text on every sheet, the next free mark
//!   sched-dump PREFIX every category schedule with rows as PREFIX_<category>.xlsx, .csv, .pdf and .tsv
//!   import FILE [underlay]  a DXF or DWG into the project, or placed under the active level
//!   mep-line-demo     joined pipes on three levels, marked for one size
//!   loads-demo [form|window]  loads on the slabs and walls of the model, shown in the views; the slabs selected
//!   office-demo [bare]  a two-storey office with unmarked doors and windows; `bare`: without axes
//!   drawing-set       the whole drawing set of the model, as the assistant's `create_drawing_set` builds it
//!   doc-house         the sample house with services, footings and project data, for the text documents
//!   doc-demo [N]      the description and the specification on new sheets, the N-th of them open, and every text document as a PDF and a Word file (house-*, documents-*) beside the script
//!   look-demo NAME [coarse|medium|fine]  library family NAME alone on the floor at that 3D detail level
//!   site-demo [window] a made-up hill with a ground picture and the neighbours of the demo answer, no network; `window` opens the Site window, `crs <search text or code>` its coordinate system (`crs loading <code>`: the download)
//!   area-demo         four rooms with DIN 277 categories, the level shown as an area plan
//!   pc-demo WORDS     a scanned 8 x 6 m room as a point cloud; words: window plan levels dev rot pick busy go0 go1 (see pointcloud::demo)
//!   dim-demo family|plain|model|small|hold family|model NAME MM  the dimension arrows of a demo family
//!   joint-demo family|model door|slide | hold family|model SHARE  joints of a demo family shown moved
//!   table-demo [N]    the family editor on a size table of N sizes (40 when left out) with a row picked; 0: no table yet
//!   names-demo params|types|solids  the family editor on names of several scripts and part colours
//!   range-demo N      product N (1-based) of the family range set alone, hosted as its family asks
//!   coverage-demo N   object N (1-based) of the family coverage set alone, hosted as its family asks
//!   frame-comps       the 3D view fitted to the components only (not their host), same direction
//!   panel-demo NAME [ARG]  the browser, the properties, the library or a type window in a state: fill, frame, big N, width browser|props N|min,
//!                     shelves [none], pins [none], feet, expand, find TEXT, find-prop, select-wall, select walls|slab|board|column|beam, params, link, wall-type, member-type, replace, replace-pinned, names, drag,
//!                     library cards|size|fav|recent, close
//!   window-demo NAME  dwg|dwg-ask|tags|tags-ask|share|numbers|dimstyle|dimstyle-ask|scheme|scheme-ask: that window,
//!                     panel or card on made-up data; `-ask`: at its question before something is lost
//!   area-plan         the active level's area plan on/off, as the level's menu in the browser
//!   area-cat KEY|none the DIN 277 category (NUF2, TF, VF...) of the selected rooms
//!   area-sheet [print]  the demo sheet with the DIN 277 schedule on it; `print`: the print window open
//!   sched-demo save|show|changed|sheet|browser|colours|colours-form   the walls tab as a schedule
//!                     view, rows selected, a changed sort, the view on a new sheet, two views in the
//!                     browser, or colour rules in the table and in the project schedules window
//!   book-demo         the import window on the project's own workbook with one wall missing in it
//!   damaged-demo checking|good|bad  the dialog of a damaged project with that state of its copies
//!   error TEXT        an error toast with that text (a literal \n starts its details)
//!   reset             a fresh editor on the same setup (scenes of one script stay apart)
//!   key ctrl+K        a key with modifiers (ctrl, shift, alt), e.g. ctrl+k for the palette
//!   zoom F            the 3D view F times closer (F < 1: farther)
//!   eye X,Y,Z         the 3D eye at model metres, looking at the current target
//!   target X,Y,Z      the 3D target at model metres, the eye stays
//!   cam EX,EY,EZ TX,TY,TZ   the 3D eye and target at model metres in one step
//!   scroll X,Y DX,DY  mouse wheel at screen points (DY > 0 moves the content down)
//!   drag X,Y DX,DY [STEPS [l|m|r [1]]]   press, move in STEPS, release (screen points, 1 = a frame per move)
//!   grip WHICH BY [hold]   drag a section handle as the pointer does: x- x+ y- y+ z- z+ of the box,
//!                     `active` (the section plane's face), `plane` or `turn` of a face plane; BY: DX,DY in
//!                     screen points, `in:F` F of the way to the opposite face, `n:PX` PX against the
//!                     plane's normal; `hold`: the button stays down   drop: release it
//!   tap3d X,Y,Z       click where that model point is drawn in 3D
//!   box X1,Y1 X2,Y2   drag a selection box on the plan, model metres
//!   drag-at X,Y X2,Y2 [STEPS]   press and drag between two plan points, model metres (a tag, a dimension)
//!   `shift+`, `ctrl+`, `alt+` before the first argument of at, tap, drag, box, scroll hold the key
//!   key delete        any egui key name in any case: delete, F5, arrowleft, a
//!   nav pro|game|classic|first|changed   the mouse scheme; `first`: the first-start card, `changed`: the note for old users
//!   hide-cats A B    these categories hidden in 3D, as `report-shot --hide-cat` names them; none: all shown
//!   sky PRESET|off    daylight of the realistic 3D style: morning, noon, evening, overcast
//!   material-card [NAME]  the materials window on that card (the frame's first material), at its values for calculations
//!   material-values [NAME] {JSON}   values given for a material (all of the frame without NAME)
//!   scene NAME        an acceptance scene (`shot_scenes`: tower, complib, all3d...) built in the editor
//!   seq DIR           numbered frames f00000.png... go to DIR (ai-wait, shots, drag ... 1)
//!   shots N [EXTRA]   N frames into the sequence      ai-wait [MAXSEC [EVERYSEC]]  until the assistant settles
//!   ai-apply [optional] [as-is]  review and apply the plan of the assistant; `optional`: nothing to apply
//!                     or a blocked plan is a note, not a failure; `as-is`: also apply a plan a limit cut short     save FILE.ddc   write the project
//!   assert KIND [>=|<=]N   selected, walls, doors, windows, slabs, rooms, curtains; a miss exits non-zero
//!   mark NAME  /  assert same|changed NAME  the model content against the mark  ·  assert no-dangling
use crate::shell::EditorApp;
use crate::RenderState;
use eframe::egui;
use std::path::{Path, PathBuf};

mod panels_demo;
mod windows_demo;

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub line: usize,
    pub verb: String,
    pub arg: String,
}

const SETUP: [&str; 5] = ["size", "scale", "lang", "theme", "open"];
const ACTIONS: &[&str] = &[
    "nav",
    "cam",
    "sky",
    "render",
    "hide-cats",
    "error",
    "scroll",
    "drag",
    "drag-at",
    "grip",
    "drop",
    "assert-grips",
    "assert-no-hover",
    "away",
    "assert-face",
    "mark-plane",
    "assert-plane",
    "tap3d",
    "box",
    "seq",
    "shots",
    "ai-wait",
    "ai-apply",
    "ai-attach",
    "ai-tool",
    "save",
    "reveal",
    "zoom",
    "frame-comps",
    "eye",
    "target",
    "open-sheet",
    "country",
    "country-values",
    "room-loads",
    "modes-still",
    "material-card",
    "material-values",
    "drawing-set",
    "set-pdf",
    "set-dxf",
    "issue",
    "sched-dump",
    "sample-demo",
    "turn",
    "erp-status-demo",
    "doc-demo",
    "doc-house",
    "office-demo",
    "loads-demo",
    "mep-line-demo",
    "import",
    "onboard",
    "density",
    "dock",
    "ui-tour",
    "sheet-demo",
    "issues-demo",
    "coord-demo",
    "versions-demo",
    "sleep",
    "close",
    "update-demo",
    "library-demo",
    "sched-demo",
    "book-demo",
    "reset",
    "level",
    "storey",
    "fit",
    "view",
    "quiet",
    "run",
    "tab",
    "mode",
    "at",
    "dbl",
    "hover",
    "tap",
    "press",
    "ribbon",
    "pick-search",
    "pick-cat",
    "point",
    "type",
    "key",
    "fold",
    "settings",
    "ai-mode",
    "ai-demo",
    "motion-demo",
    "mcp-on",
    "ai-state",
    "task-demo",
    "ai-ask",
    "ids-demo",
    "select-room",
    "click-demo",
    "area-demo",
    "site-demo",
    "scene",
    "damaged-demo",
    "look-demo",
    "table-demo",
    "dim-demo",
    "joint-demo",
    "names-demo",
    "pc-demo",
    "coverage-demo",
    "range-demo",
    "fidelity-demo",
    "area-plan",
    "window-demo",
    "panel-demo",
    "area-cat",
    "area-sheet",
    "focus",
    "ui-mode",
    "icon-style",
    "frames",
    "shot",
    "wait",
    "assert",
    "mark",
];

/// Lines into steps; an unknown verb or a setup line after an action is an error with its line.
pub fn parse(text: &str) -> Result<Vec<Step>, String> {
    let mut out: Vec<Step> = vec![];
    for (i, raw) in text.lines().enumerate() {
        let l = raw.split_once(" #").map_or(raw, |(a, _)| a).trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let (verb, arg) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let s = Step {
            line: i + 1,
            verb: verb.to_string(),
            arg: arg.trim().to_string(),
        };
        if SETUP.contains(&verb) {
            if verb != "open" && out.iter().any(|p| ACTIONS.contains(&p.verb.as_str())) {
                return Err(format!(
                    "line {}: {verb} must come before the first action",
                    s.line
                ));
            }
        } else if !ACTIONS.contains(&verb) {
            return Err(format!("line {}: unknown step {verb}", s.line));
        }
        if verb == "area-cat" {
            area_cat(&s.arg).map_err(|e| format!("line {}: {e}", s.line))?;
        }
        if verb == "ai-apply" {
            apply_args(&s.arg).map_err(|e| format!("line {}: {e}", s.line))?;
        }
        out.push(s);
    }
    if !out.iter().any(|s| s.verb == "shot") {
        return Err("the script writes no shot".into());
    }
    Ok(out)
}

/// `area-cat`'s argument: a DIN 277 key, or `none` to clear the category.
fn area_cat(arg: &str) -> Result<Option<ddc_model::Din277>, String> {
    if arg.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    ddc_model::Din277::parse(arg).map(Some).ok_or_else(|| format!("area-cat NUF1..NUF7|TF|VF|none, not '{arg}'"))
}

/// The demo sheet with the DIN 277 schedule placed beside its plan, above the doors schedule
/// (sheet mm, y up); the sheet stays open.
fn area_sheet(app: &mut EditorApp, arg: &str) -> Result<(), String> {
    match arg {
        "" => crate::sheet_view::demo(app, "canvas")?,
        "print" => crate::sheet_view::demo(app, "print")?,
        _ => return Err("area-sheet [print]".into()),
    }
    let sheet = app.ed.model.sheets().map_err(|e| e.to_string())?.first().map(|s| s.0).ok_or("no sheet")?;
    let d = app.ed.model.sheet(sheet).map_err(|e| e.to_string())?;
    let (w, h) = ddc_io::sheets::paper_size(&d.paper, d.landscape).map_err(|e| e.to_string())?;
    let table = crate::sheet_view::Payload::Schedule(ddc_io::sheets::AREA_PLAN.into());
    crate::sheet_view::place(&mut app.ed, sheet, &table, (w * 0.58, h * 0.85), 0.0)
}

/// The orbit camera looking from `eye` at `target` (scene metres).
fn look(cam: &mut ddc_render::OrbitCamera, eye: ddc_render::glam::Vec3, target: ddc_render::glam::Vec3) {
    let d = eye - target;
    let len = d.length().max(0.05);
    cam.target = target;
    cam.distance = len;
    cam.yaw = d.y.atan2(d.x);
    cam.pitch = (d.z / len).clamp(-1.0, 1.0).asin();
}

/// `X,Y,Z` in model metres as a scene point (the scene sits `elevation` below the model's z).
fn point3(s: &Step, elevation: f64) -> Result<ddc_render::glam::Vec3, String> {
    let v: Vec<f64> = s.arg.split(',').filter_map(|t| t.trim().parse().ok()).collect();
    match v[..] {
        [x, y, z] => Ok(ddc_render::glam::Vec3::new(x as f32, y as f32, (z - elevation) as f32)),
        _ => Err(format!("line {}: {} X,Y,Z", s.line, s.verb)),
    }
}

/// Why a project did not open, in words: a damaged or foreign file is not a database error.
fn open_msg(p: &Path, e: &ddc_model::ProjectError) -> String {
    use ddc_model::ProjectError as E;
    match e {
        E::Damaged(d) => format!("{}: the file is damaged or is not a project file ({d})", p.display()),
        e => format!("{}: {e}", p.display()),
    }
}

/// `shift+ctrl+` in front of an argument: the modifiers held and the rest.
fn split_mods(arg: &str) -> (egui::Modifiers, &str) {
    let mut m = egui::Modifiers::NONE;
    let mut rest = arg.trim_start();
    loop {
        let head = rest.find('+').map_or("", |i| &rest[..=i]);
        match head.to_ascii_lowercase().as_str() {
            "ctrl+" => (m.ctrl, m.command) = (true, true),
            "shift+" => m.shift = true,
            "alt+" => m.alt = true,
            _ => return (m, rest),
        }
        rest = rest[head.len()..].trim_start();
    }
}

fn pair(s: &Step) -> Result<(f64, f64), String> {
    pair_of(s, &s.arg)
}

fn pair_of(s: &Step, arg: &str) -> Result<(f64, f64), String> {
    let bad = || format!("line {}: {} wants X,Y", s.line, s.verb);
    let (a, b) = arg.split_once(',').ok_or_else(bad)?;
    // num-lint: script coordinates, never typed into the UI
    let x = a.trim().parse::<f64>().map_err(|_| bad())?;
    // num-lint: script coordinates, never typed into the UI
    let y = b.trim().parse::<f64>().map_err(|_| bad())?;
    Ok((x, y))
}

/// The screen way from a box handle to the opposite face, along the axis its arrow shows.
fn inward(v: &crate::viewport::Viewport, which: &str) -> Option<egui::Vec2> {
    let mut c = which.chars();
    let axis = "xyz".find(c.next()?)?;
    let sign = if c.next()? == '+' { -1.0 } else { 1.0 };
    let b = v.section_box()?;
    let h = v.boxed.placed.iter().find(|h| h.face.axis == axis && (h.face.hi == (sign < 0.0)))?;
    Some(h.axis_px * (sign * (b.max[axis] - b.min[axis])))
}

/// Where the named section handle is drawn in the 3D view of the last frame.
fn grip_at(v: &crate::viewport::Viewport, which: &str) -> Option<egui::Pos2> {
    let rect = v.frame_rect()?;
    let aspect = rect.width() / rect.height();
    match which {
        "boxturn" => None,
        "plane" => crate::view3d::free_plane::pull_at(v, rect, aspect),
        "turn" => crate::view3d::free_plane::knob_at(v, rect, aspect),
        _ => {
            let mut c = which.chars();
            let axis = "xyz".find(c.next()?)?;
            let hi = c.next()? == '+';
            let face = crate::view3d::boxdrag::Face { axis, hi };
            let b = v.section_box()?;
            v.section_box()?;
            v.boxed.placed.iter().find(|h| h.face == face).map(|h| h.screen)
        }
    }
}

fn btn(at: egui::Pos2, pressed: bool) -> egui::Event {
    btn_with(at, pressed, egui::PointerButton::Primary, egui::Modifiers::NONE)
}

fn btn_with(at: egui::Pos2, pressed: bool, button: egui::PointerButton, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::PointerButton { pos: at, button, pressed, modifiers }
}

fn key(k: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    let e = |pressed| egui::Event::Key {
        key: k,
        physical_key: Some(k),
        pressed,
        repeat: false,
        modifiers,
    };
    vec![e(true), e(false)]
}

/// `ctrl+shift+k`, `enter`, `escape`: the key and its modifiers.
fn chord(spec: &str) -> Option<(egui::Key, egui::Modifiers)> {
    let mut m = egui::Modifiers::NONE;
    let mut parts: Vec<&str> = spec.split('+').map(str::trim).collect();
    let name = parts.pop()?;
    for p in parts {
        match p.to_ascii_lowercase().as_str() {
            "ctrl" => (m.ctrl, m.command) = (true, true),
            "shift" => m.shift = true,
            "alt" => m.alt = true,
            _ => return None,
        }
    }
    let k = match name.to_ascii_lowercase().as_str() {
        "enter" => egui::Key::Enter,
        "escape" => egui::Key::Escape,
        "tab" => egui::Key::Tab,
        "backspace" => egui::Key::Backspace,
        "esc" => egui::Key::Escape,
        "return" => egui::Key::Enter,
        "del" => egui::Key::Delete,
        n => egui::Key::ALL.iter().copied().find(|k| k.name().eq_ignore_ascii_case(n) || format!("{k:?}").eq_ignore_ascii_case(n))?,
    };
    Some((k, m))
}

/// The numbered frames of `seq DIR`.
#[derive(Default)]
struct Seq {
    dir: Option<PathBuf>,
    n: usize,
}

impl Seq {
    fn save(&mut self, r: &Run, px: &[u8]) -> Result<(), String> {
        let d = self.dir.as_ref().ok_or("seq DIR must come first")?;
        crate::shot::save_png(&d.join(format!("f{:05}.png", self.n)), r.size, px)?;
        self.n += 1;
        Ok(())
    }
}

struct Run<'a> {
    rs: &'a RenderState,
    ctx: egui::Context,
    size: (u32, u32),
    scale: f32,
    frames: usize,
    clock: std::cell::Cell<f64>,
    mods: std::cell::Cell<egui::Modifiers>,
    /// The texts drawn, kept while `press` looks for one.
    seen: std::cell::RefCell<Option<Texts>>,
}

type Texts = Vec<(String, egui::Rect)>;

/// The texts painted so far in this pass, each where it can be seen.
fn painted(ctx: &egui::Context) -> Texts {
    fn of(s: &egui::Shape, clip: egui::Rect, out: &mut Texts) {
        match s {
            egui::Shape::Text(t) => {
                let r = egui::Rect::from_min_size(t.pos, t.galley.size()).intersect(clip);
                if r.is_positive() {
                    out.push((t.galley.text().to_string(), r));
                }
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| of(s, clip, out)),
            _ => {}
        }
    }
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    let mut out = vec![];
    ctx.graphics(|g| {
        for s in layers.into_iter().filter_map(|l| g.get(l)).flat_map(|l| l.all_entries()) {
            of(&s.shape, s.clip_rect, &mut out);
        }
    });
    out
}

/// Where `press` clicks for its argument.
fn place_of(seen: &Texts, arg: &str) -> Result<egui::Pos2, String> {
    let (arg, beside) = arg.strip_suffix(" >").map_or((arg, false), |a| (a, true));
    let numbered = arg.strip_prefix('#').and_then(|a| a.split_once(' '));
    let (n, text) = numbered.and_then(|(n, t)| Some((n.parse::<usize>().ok()?, t))).unwrap_or((1, arg));
    let mut hits: Vec<egui::Rect> = seen.iter().filter(|s| s.0 == text).map(|s| s.1).collect();
    hits.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let at = *hits.get(n.max(1) - 1).ok_or_else(|| format!("no text {text:?} number {n} is drawn"))?;
    if !beside {
        return Ok(at.center());
    }
    let row = seen.iter().map(|s| s.1).filter(|r| r.left() >= at.right() && (r.center().y - at.center().y).abs() < 8.0);
    let value = row.min_by(|a, b| a.left().total_cmp(&b.left()));
    value.map(|r| r.center()).ok_or_else(|| format!("nothing stands beside {text:?}"))
}

impl Run<'_> {
    /// Passes with `evs[i]` fed on pass `i`, then two settling passes; returns the last frame.
    fn pass(&self, app: &mut EditorApp, evs: Vec<Vec<egui::Event>>, extra: usize) -> Vec<u8> {
        let n = evs.len() + extra.max(2);
        let rs = self.rs;
        let guard = crate::plan_view::tab_guard_on(app, &self.ctx);
        let t0 = self.clock.get();
        self.clock.set(t0 + n as f64 * 0.016 + 1.0);
        crate::shot::frame_ev_at(
            rs,
            &self.ctx,
            self.size,
            self.scale,
            n,
            t0,
            self.mods.get(),
            |c, i| {
                let mut e = evs.get(i).cloned().unwrap_or_default();
                crate::plan_view::tab_strip(c, guard, &mut e);
                e
            },
            |c, _| {
                app.ui(c, Some(rs));
                if let Some(seen) = self.seen.borrow_mut().as_mut() {
                    *seen = painted(c);
                }
            },
        )
    }
}

/// Runs the script; returns the PNGs written. Relative paths are taken from `base`.
pub fn run(
    rs: &RenderState,
    backend: String,
    text: &str,
    base: &Path,
) -> Result<Vec<PathBuf>, String> {
    let steps = parse(text)?;
    let path = |a: &str| {
        let p = PathBuf::from(a);
        if p.is_absolute() {
            p
        } else {
            base.join(p)
        }
    };
    let mut r = Run {
        rs,
        ctx: egui::Context::default(),
        size: (1600, 1000),
        scale: 1.0,
        frames: 10,
        clock: std::cell::Cell::new(0.0),
        mods: std::cell::Cell::new(egui::Modifiers::NONE),
        seen: Default::default(),
    };
    let mut seq = Seq::default();
    // where a `grip ... hold` left the button down
    let mut held = None;
    let mut marked: Option<ddc_view::section::FreePlane> = None;
    let mut tools = crate::ai::shot_tool::Calls::default();
    let mut marks: std::collections::HashMap<String, u64> = Default::default();
    let (mut theme, mut lang, mut open) = ("light".to_string(), None, None);
    let mut i = 0;
    while let Some(s) = steps.get(i).filter(|s| SETUP.contains(&s.verb.as_str())) {
        match s.verb.as_str() {
            "size" => {
                let (w, h) = s
                    .arg
                    .split_once('x')
                    .ok_or(format!("line {}: size WxH", s.line))?;
                r.size = (
                    w.parse().map_err(|_| format!("line {}: size", s.line))?,
                    h.parse().map_err(|_| format!("line {}: size", s.line))?,
                );
            }
            "scale" => {
                r.scale = s
                    .arg
                    .parse()
                    .map_err(|_| format!("line {}: scale", s.line))?
            }
            "lang" => lang = Some(ddc_ui::i18n::Lang::from_code(&s.arg)),
            "theme" => theme = s.arg.clone(),
            _ => open = Some(path(&s.arg)),
        }
        i += 1;
    }
    // a script without a `lang` line takes the `--lang` of the command line, as the window does
    let cli_lang = std::env::args().skip_while(|a| a != "--lang").nth(1);
    let lang = lang.or(cli_lang.map(|c| ddc_ui::i18n::Lang::from_code(&c)));
    if let Some(l) = lang {
        crate::set_ui_lang(l);
    }
    // boxed: a debug build keeps a slot of this big value for every move
    let fresh = || -> Result<Box<EditorApp>, String> {
        let span = crate::shot_timing::span("open");
        let ed = match &open {
            Some(p) => {
                let mut ed = crate::editor::Editor::start_project().map_err(|e| e.to_string())?;
                ed.open_project(p).map_err(|e| open_msg(p, &e))?;
                ed
            }
            None => crate::editor::Editor::new_in_memory().map_err(|e| e.to_string())?,
        };
        drop(span);
        let _span = crate::shot_timing::span("app.init");
        let mut app = Box::new(EditorApp::new(ed, Some(rs), backend.clone()));
        app.ed.status = None;
        app.prefs.theme = theme.clone();
        app.chrome.onboard.quiet = true;
        if let Some(l) = lang {
            app.set_lang(l);
        }
        app.plan.fit(&app.ed);
        Ok(app)
    };
    let mut app = fresh()?;
    r.pass(&mut app, vec![], 2);
    let mut out = vec![];
    for s in &steps[i..] {
        let err = |m: &str| format!("line {}: {m}", s.line);
        match s.verb.as_str() {
            "level" => {
                let id = app
                    .ed
                    .levels()
                    .into_iter()
                    .find(|l| l.1 == s.arg)
                    .ok_or_else(|| err("no such level"))?
                    .0;
                app.ed.set_level(id);
                app.plan.fit(&app.ed);
            }
            // a storey of the services view by its place from below, `all` for the whole model
            "storey" => {
                let id = match s.arg.as_str() {
                    "all" => None,
                    n => {
                        let i: usize = n.parse().map_err(|_| err("storey <number from 1>|all"))?;
                        let at = i.checked_sub(1).and_then(|i| app.view.nav.focus_info.storeys.get(i));
                        Some(at.ok_or_else(|| err("no such storey"))?.id)
                    }
                };
                let model = app.view.nav.deco.base_bounds.or(app.scene.bounds);
                crate::view3d::focus::set_storey(&mut app.view, id, model);
            }
            "fit" => app.plan.fit(&app.ed),
            "open" => {
                let (c, sc, cam, fitted) = (
                    app.plan.center,
                    app.plan.scale,
                    app.view.camera.clone(),
                    !app.view.needs_fit(),
                );
                let p = path(&s.arg);
                app.ed.open_project(&p).map_err(|e| err(&open_msg(&p, &e)))?;
                (app.plan.center, app.plan.scale, app.view.camera) = (c, sc, cam);
                if fitted {
                    app.view.keep_camera();
                }
            }
            "zoom" | "eye" | "target" => {
                if app.view.needs_fit() {
                    return Err(err("the 3D view is not shown yet (run view.3d, wait 2)"));
                }
                let cam = &mut app.view.camera;
                if s.verb == "zoom" {
                    let f: f32 = s.arg.parse().ok().filter(|f: &f32| *f > 0.0).ok_or_else(|| err("zoom F"))?;
                    cam.distance = (cam.distance / f).clamp(0.05, 1.0e6);
                } else {
                    let p = point3(s, app.ed.elevation).map_err(|e| e.to_string())?;
                    let (eye, tgt) = if s.verb == "eye" { (p, cam.target) } else { (cam.eye(), p) };
                    look(cam, eye, tgt);
                }
            }
            "view" => {
                let v: Vec<f64> = s
                    .arg
                    .split(',')
                    .filter_map(|t| t.trim().parse().ok())
                    .collect();
                let [x, y, px] = v[..] else {
                    return Err(err("view X,Y,PX"));
                };
                (app.plan.center, app.plan.scale) = (ddc_geom::v2(x, y), px);
            }
            "reveal" => {
                let mut w = s.arg.split_whitespace().peekable();
                let order = if w.peek() == Some(&"zones") {
                    w.next();
                    crate::reveal::Order::Zones
                } else {
                    crate::reveal::Order::Creation
                };
                let seek = w.next().map(|n| n.parse::<u32>().map_err(|_| err("reveal [zones] [frame]"))).transpose()?;
                app.reveal_boot = Some((order, seek));
                r.pass(&mut app, vec![], 6);
            }
            "quiet" => {
                r.pass(&mut app, vec![], 2);
                while let Some(&t) = app.sh.toasts.visible_idx().first() {
                    app.sh.toasts.dismiss(t);
                }
            }
            "damaged-demo" => crate::project_ui::damaged::demo(&mut app, &s.arg),
            "error" => {
                let (text, details) = s.arg.split_once("\\n").unwrap_or((&s.arg, ""));
                let details = details.replace("\\n", "\n");
                app.sh.toasts.push_details(ddc_ui::notify::Level::Error, text, details);
            }
            "tab" => app.sh.ribbon.tab = s.arg.clone(),
            // the window's close button: the question about unsaved work, as a person gets it
            "close" => {
                crate::project_ui::close_requested(&mut app);
                r.pass(&mut app, vec![], 4);
            }
            "run" => {
                if !app.run(&s.arg) {
                    return Err(err("not a command"));
                }
                // the tool takes its first frame before the next click, as it does for a person
                r.pass(&mut app, vec![], 3);
            }
            "mode" => app.ed.set_mode(match s.arg.as_str() {
                "wall" => crate::wall_tool::Mode::Polyline,
                "rect" => crate::wall_tool::Mode::Rect,
                "select" => crate::wall_tool::Mode::Select,
                _ => return Err(err("mode select|wall|rect")),
            }),
            "at" | "hover" | "dbl" => {
                let (m, a) = split_mods(&s.arg);
                let (x, y) = pair_of(s, a)?;
                let p = app
                    .plan
                    .screen_of(ddc_geom::v2(x, y))
                    .ok_or_else(|| err("the plan is not on screen"))?;
                let b = egui::PointerButton::Primary;
                let mut evs = vec![vec![egui::Event::PointerMoved(p)]];
                let clicks = match s.verb.as_str() {
                    "at" => 1,
                    "dbl" => 2,
                    _ => 0,
                };
                for _ in 0..clicks {
                    evs.push(vec![btn_with(p, true, b, m)]);
                    evs.push(vec![btn_with(p, false, b, m)]);
                }
                r.mods.set(m);
                r.pass(&mut app, evs, 2);
                r.mods.set(egui::Modifiers::NONE);
            }
            "point" => {
                let (x, y) = pair(s)?;
                let p = egui::pos2(x as f32, y as f32);
                r.pass(&mut app, vec![vec![egui::Event::PointerMoved(p)]], 2);
            }
            "tap" => {
                let (m, a) = split_mods(&s.arg);
                let (x, y) = pair_of(s, a)?;
                let p = egui::pos2(x as f32, y as f32);
                r.mods.set(m);
                let b = egui::PointerButton::Primary;
                r.pass(
                    &mut app,
                    vec![
                        vec![egui::Event::PointerMoved(p)],
                        vec![btn_with(p, true, b, m)],
                        vec![btn_with(p, false, b, m)],
                    ],
                    2,
                );
                r.mods.set(egui::Modifiers::NONE);
            }
            "press" => {
                *r.seen.borrow_mut() = Some(vec![]);
                r.pass(&mut app, vec![], 4);
                let seen = r.seen.borrow_mut().take().unwrap_or_default();
                let p = place_of(&seen, &s.arg).map_err(|e| err(&e))?;
                let b = egui::PointerButton::Primary;
                let m = egui::Modifiers::NONE;
                let evs = vec![
                    vec![egui::Event::PointerMoved(p)],
                    vec![btn_with(p, true, b, m)],
                    vec![btn_with(p, false, b, m)],
                ];
                r.pass(&mut app, evs, 2);
            }
            "ribbon" => {
                // `ribbon CMD` starts the tool by its button, `ribbon CMD menu` opens its list
                let (cmd, menu) = s
                    .arg
                    .split_once(' ')
                    .map_or((s.arg.as_str(), false), |(c, w)| (c, w == "menu"));
                let rect = ddc_ui::widgets::ribbon::button_rect(&r.ctx, cmd)
                    .ok_or_else(|| err("no such ribbon button"))?;
                // a small button (one text line high) has its caret at the trailing side
                let p = egui::pos2(
                    match (menu && rect.height() < 40.0, ddc_ui::i18n::rtl()) {
                        (true, false) => rect.right() - 6.0,
                        (true, true) => rect.left() + 6.0,
                        _ => rect.center().x,
                    },
                    match (menu, rect.height() < 40.0) {
                        (true, false) => rect.bottom() - 6.0,
                        (true, true) => rect.center().y,
                        _ => rect.top() + 12.0_f32.min(rect.height() / 2.0),
                    },
                );
                let (b, m) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
                r.pass(
                    &mut app,
                    vec![
                        vec![egui::Event::PointerMoved(p)],
                        vec![btn_with(p, true, b, m)],
                        vec![btn_with(p, false, b, m)],
                    ],
                    4,
                );
            }
            // the text of the family picker's search field
            "pick-cat" => r.ctx.data_mut(|d| d.insert_temp(egui::Id::new("fam_pick.cat"), s.arg.clone())),
            "pick-search" => r
                .ctx
                .data_mut(|d| d.insert_temp(egui::Id::new("fam_pick.query"), s.arg.clone())),
            "scroll" => {
                let (m, a) = split_mods(&s.arg);
                let (at, d) = a.split_once(char::is_whitespace).ok_or_else(|| err("scroll X,Y DX,DY"))?;
                let (x, y) = pair_of(s, at)?;
                let (dx, dy) = pair_of(s, d)?;
                let p = egui::pos2(x as f32, y as f32);
                let wheel = egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(dx as f32, dy as f32),
                    modifiers: m,
                };
                r.mods.set(m);
                r.pass(&mut app, vec![vec![egui::Event::PointerMoved(p)], vec![wheel]], 2);
                r.mods.set(egui::Modifiers::NONE);
            }
            "grip" => {
                let mut w = s.arg.split_whitespace();
                let (which, by) = (w.next().unwrap_or(""), w.next().ok_or_else(|| err("grip WHICH BY [hold]"))?);
                let which = match (which, app.view.section_plane) {
                    ("active", Some(c)) => format!("{}{}", ["x", "y", "z"][c.face.axis], if c.face.hi { "+" } else { "-" }),
                    _ => which.to_string(),
                };
                let turn_field = || r.ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("layout.v3d_turn"))).map(|f| f.center());
                let from = if which == "boxturn" { turn_field() } else { grip_at(&app.view, &which) };
                let from = from.ok_or_else(|| err("that handle is not on the view"))?;
                let to = if let Some(f) = by.strip_prefix("in:") {
                    // num-lint: script numbers, never typed into the UI
                    let f = f.parse::<f32>().map_err(|_| err("in:F"))?;
                    from + inward(&app.view, &which).ok_or_else(|| err("no box handle"))? * f
                } else if let Some(px) = by.strip_prefix("n:") {
                    // num-lint: script numbers, never typed into the UI
                    let px = px.parse::<f32>().map_err(|_| err("n:PX"))?;
                    let dir = app.view.free.and_then(|p| Some(app.view.screen_of(p.grip() - p.n)? - app.view.screen_of(p.grip())?));
                    from + dir.ok_or_else(|| err("no face plane"))?.normalized() * px
                } else {
                    let (dx, dy) = pair_of(s, by)?;
                    from + egui::vec2(dx as f32, dy as f32)
                };
                let before = app.view.section_box();
                r.pass(&mut app, vec![vec![egui::Event::PointerMoved(from)], vec![btn(from, true)]], 2);
                for k in 1..=12 {
                    let p = from + (to - from) * (k as f32 / 12.0);
                    r.pass(&mut app, vec![vec![egui::Event::PointerMoved(p)]], 1);
                }
                if which.len() == 2 && app.view.boxed.active().is_none() {
                    return Err(err(&format!("the press at {from:?} did not take the {which} handle")));
                }
                let hold = w.next() == Some("hold");
                if !hold && by.starts_with("in:") && which.len() == 2 && app.view.section_box() == before {
                    return Err(err(&format!("the pull of the {which} handle moved nothing")));
                }
                if hold {
                    held = Some(to);
                } else {
                    r.pass(&mut app, vec![vec![btn(to, false)]], 2);
                }
            }
            "tap3d" => {
                let at = app.view.screen_of(point3(s, app.ed.elevation)?).ok_or_else(|| err("that point is not in the 3D view"))?;
                r.pass(&mut app, vec![vec![egui::Event::PointerMoved(at)], vec![btn(at, true)], vec![btn(at, false)]], 2);
            }
            // the pointer leaves the window: nothing is hovered in the next picture
            "away" => {
                r.pass(&mut app, vec![vec![egui::Event::PointerGone]], 3);
            }
            "assert-face" => {
                let (which, want) = s.arg.split_once(' ').ok_or_else(|| err("assert-face z+ METRES"))?;
                // num-lint: script numbers, never typed into the UI
                let (below, want) = want.trim().strip_prefix('<').map_or((false, want.trim()), |w| (true, w));
                // num-lint: script numbers, never typed into the UI
                let want = want.parse::<f32>().map_err(|_| err("assert-face z+ [<]METRES"))?;
                let b = app.view.section_box().ok_or_else(|| err("no section box"))?;
                let axis = "xyz".find(&which[..1]).ok_or_else(|| err("assert-face z+ METRES"))?;
                let got = if which.ends_with('+') { b.max[axis] } else { b.min[axis] };
                if if below { got >= want } else { (got - want).abs() > 1e-3 } {
                    return Err(err(&format!("the {which} face stands at {got}, not {want}")));
                }
            }
            // the face plane as it stands, with its handle out of the picture
            "mark-plane" => {
                let p = app.view.free.ok_or_else(|| err("no face plane"))?;
                let rect = app.view.frame_rect().ok_or_else(|| err("no 3D view"))?;
                if app.view.screen_of(p.grip()).is_some_and(|q| rect.shrink(22.0).contains(q)) {
                    return Err(err("the handle of the plane is inside the picture"));
                }
                marked = Some(p);
            }
            "assert-plane" => {
                let (was, now) = marked.zip(app.view.free).ok_or_else(|| err("mark-plane first"))?;
                let slid = (now.offset - was.offset).abs();
                let turned = now.n.angle_between(was.n).to_degrees();
                if s.arg == "moved" {
                    if slid < 1e-3 && turned < 0.1 {
                        return Err(err("the press did not take the handle: the plane never moved"));
                    }
                } else {
                    let (m, deg) = pair_of(s, &s.arg)?;
                    if slid > m as f32 || turned > deg as f32 {
                        return Err(err(&format!("the plane jumped: {slid} m, {turned} degrees")));
                    }
                }
                marked = Some(now);
            }
            "assert-no-hover" => {
                if app.view.hovered.is_some() || app.view.e3.hover.is_some() {
                    return Err(err("something is hovered while a cut handle is held"));
                }
            }
            "assert-grips" => {
                let rect = app.view.frame_rect().ok_or_else(|| err("no 3D view"))?;
                let placed = &app.view.boxed.placed;
                if placed.len() != 6 {
                    return Err(err(&format!("{} of 6 box handles", placed.len())));
                }
                for (k, h) in placed.iter().enumerate() {
                    let apart = placed.iter().skip(k + 1).all(|o| o.screen.distance(h.screen) >= 30.0);
                    if !apart || !crate::view3d::boxdrag::free_spot(&r.ctx, rect, h.screen) {
                        return Err(err(&format!("the {:?} handle at {:?} is covered", h.face, h.screen)));
                    }
                    let arrow = egui::Rect::from_center_size(h.screen, egui::Vec2::splat(crate::view3d::boxdrag::ARROW_REACH_PX * 2.0));
                    let hint = r.ctx.data(|d| d.get_temp::<egui::Rect>(crate::view3d::boxdrag::hint_id()));
                    if hint.or(app.view.nav.strip).is_some_and(|t| t.intersects(arrow.shrink(0.1))) {
                        return Err(err(&format!("the hint lies on the {:?} handle", h.face)));
                    }
                }
            }
            "drop" => {
                let at = held.take().ok_or_else(|| err("nothing is held"))?;
                r.pass(&mut app, vec![vec![btn(at, false)]], 2);
            }
            "drag" | "box" | "drag-at" => {
                let (m, a) = split_mods(&s.arg);
                let w: Vec<&str> = a.split_whitespace().collect();
                let usage = match s.verb.as_str() {
                    "box" => "box X1,Y1 X2,Y2",
                    "drag-at" => "drag-at X,Y X2,Y2 [STEPS]",
                    _ => "drag X,Y DX,DY [STEPS [l|m|r [1]]]",
                };
                let (&p0, &p1) = (w.first().ok_or_else(|| err(usage))?, w.get(1).ok_or_else(|| err(usage))?);
                let (a0, a1) = (pair_of(s, p0)?, pair_of(s, p1)?);
                let (from, to, steps, button, shoot) = if s.verb == "box" || s.verb == "drag-at" {
                    let on = |q: (f64, f64)| {
                        app.plan.screen_of(ddc_geom::v2(q.0, q.1)).ok_or_else(|| err("the plan is not on screen"))
                    };
                    // drag-at: both ends in model metres, as a person drags a tag or a dimension on the plan
                    let steps = if s.verb == "box" { Ok(8) } else { w.get(2).map_or(Ok(20), |t| t.parse::<usize>()) };
                    (on(a0)?, on(a1)?, steps.map_err(|_| err(usage))?, egui::PointerButton::Primary, false)
                } else {
                    let from = egui::pos2(a0.0 as f32, a0.1 as f32);
                    let button = match w.get(3).copied().unwrap_or("l") {
                        "l" => egui::PointerButton::Primary,
                        "m" => egui::PointerButton::Middle,
                        "r" => egui::PointerButton::Secondary,
                        _ => return Err(err(usage)),
                    };
                    let steps = w.get(2).map_or(Ok(20), |t| t.parse::<usize>()).map_err(|_| err(usage))?;
                    (from, from + egui::vec2(a1.0 as f32, a1.1 as f32), steps.max(1), button, w.get(4) == Some(&"1"))
                };
                r.mods.set(m);
                r.pass(&mut app, vec![vec![egui::Event::PointerMoved(from)], vec![btn_with(from, true, button, m)]], 2);
                for k in 1..=steps {
                    let p = from + (to - from) * (k as f32 / steps as f32);
                    let px = r.pass(&mut app, vec![vec![egui::Event::PointerMoved(p)]], 1);
                    if shoot {
                        seq.save(&r, &px).map_err(|e| err(&e))?;
                    }
                }
                r.pass(&mut app, vec![vec![btn_with(to, false, button, m)]], 2);
                r.mods.set(egui::Modifiers::NONE);
            }
            "cam" => {
                if app.view.needs_fit() {
                    return Err(err("the 3D view is not shown yet (run view.3d, wait 2)"));
                }
                let (e, t) = s.arg.split_once(char::is_whitespace).ok_or_else(|| err("cam EX,EY,EZ TX,TY,TZ"))?;
                let at = |a: &str| point3(&Step { arg: a.trim().to_string(), ..s.clone() }, app.ed.elevation);
                let (eye, tgt) = (at(e)?, at(t)?);
                look(&mut app.view.camera, eye, tgt);
            }
            "nav" => {
                use crate::nav_scheme as ns;
                match s.arg.as_str() {
                    a @ ("pro" | "game" | "classic") => {
                        app.prefs.nav_scheme = ns::Scheme::parse(a).unwrap_or_default();
                        ns::set(app.prefs.nav_scheme);
                    }
                    a @ ("first" | "changed") => {
                        app.prefs.nav_seen = false;
                        app.prefs.nav_existing = a == "changed";
                        ns::set_notice(false, a == "changed");
                    }
                    _ => return Err(err("nav pro|game|classic|first|changed")),
                }
            }
            "hide-cats" => {
                let cats = step_cats(&s.arg).map_err(|e| err(&e))?;
                app.view.nav.temp = (!cats.is_empty()).then_some(crate::view3d::TempCats::Hide(cats));
            }
            "sky" => {
                app.view.sky = match s.arg.as_str() {
                    "off" => None,
                    k => Some(ddc_render::SkyPreset::parse(k).ok_or_else(|| err("sky morning|noon|evening|overcast|off"))?),
                };
            }
            "render" => {
                let now = app.ed.model.view_gfx(ddc_model::ViewKey::ThreeD).map(|g| g.effective.render).unwrap_or_default();
                let r = crate::render_look::parse_words(&now, &s.arg).map_err(|e| err(&e))?;
                let op = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| m.set_view_render(ddc_model::ViewKey::ThreeD, r.clone())));
                app.ed.run_op(op).map_err(|e| err(&e.to_string()))?;
            }
            "seq" => {
                let d = path(&s.arg);
                std::fs::create_dir_all(&d).map_err(|e| err(&format!("{}: {e}", d.display())))?;
                seq.dir = Some(d);
            }
            "shots" => {
                let v: Vec<usize> = s.arg.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                let (n, extra) = (v.first().copied().unwrap_or(1), v.get(1).copied().unwrap_or(2));
                for _ in 0..n {
                    let px = r.pass(&mut app, vec![], extra);
                    seq.save(&r, &px).map_err(|e| err(&e))?;
                }
            }
            "ai-attach" => {
                // a committed script runs from a copy: its files are then named from the repository
                let mut p = path(&s.arg);
                if !p.exists() {
                    p = PathBuf::from(&s.arg);
                }
                tools.attach(&p).map_err(|e| err(&e))?;
            }
            "ai-tool" => tools.call(&mut app.ed, &s.arg).map_err(|e| err(&e))?,
            "ai-wait" => {
                let v: Vec<f64> = s.arg.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                let (max, every) = (v.first().copied().unwrap_or(3600.0), v.get(1).copied().unwrap_or(5.0));
                let (t0, mut last, mut calm) = (web_time::Instant::now(), f64::NEG_INFINITY, 0);
                loop {
                    let px = r.pass(&mut app, vec![], 2);
                    let el = t0.elapsed().as_secs_f64();
                    if seq.dir.is_some() && el - last >= every {
                        last = el;
                        seq.save(&r, &px).map_err(|e| err(&e))?;
                    }
                    let settled = crate::ai::session::with_session(|x| x.as_ref().is_none_or(|u| u.is_settled()));
                    calm = if settled { calm + 1 } else { 0 };
                    if (calm >= 20 && el > 8.0) || el > max {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
            }
            "ai-apply" => {
                let (optional, as_is) = apply_args(&s.arg).map_err(|e| err(&e))?;
                let skip = |why: &str| not_applied(optional, why).map_err(|e| err(&e));
                let planned = crate::ai::session::with_session(|x| {
                    x.as_mut().map(|u| {
                        let rev = u.plan_rev();
                        u.review(Some(rev));
                    })
                });
                if planned.is_none() {
                    skip("no assistant session")?;
                    continue;
                }
                r.pass(&mut app, vec![], 20);
                let can = || crate::ai::session::with_session(|x| x.as_ref().is_some_and(|u| u.can_apply()));
                // a settled session whose plan cannot be applied: waiting longer changes nothing
                let why = || {
                    crate::ai::session::with_session(|x| {
                        x.as_ref()
                            .filter(|u| u.is_settled())
                            .and_then(|u| nothing_to_apply(u.plan().map(|p| &**p)))
                    })
                };
                if !can() {
                    crate::ai::session::with_session(|x| x.as_mut().map(|u| u.allow_large(true)));
                    let mut calm = 0;
                    for _ in 0..600 {
                        r.pass(&mut app, vec![], 2);
                        calm = if why().is_some() { calm + 1 } else { 0 };
                        if can() || calm >= 15 {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                    if let Some(w) = why().filter(|_| !can()) {
                        skip(w)?;
                        continue;
                    }
                }
                let before = app.ed.model.op_top().unwrap_or(0);
                if !crate::ai::ui::card_on_screen() {
                    // the first call only opens the card
                    app.run("ai.apply");
                    r.pass(&mut app, vec![], 20);
                }
                if as_is {
                    crate::ai::ui::apply_as_is(&mut app);
                } else {
                    app.run("ai.apply");
                }
                r.pass(&mut app, vec![], 20);
                if app.ed.model.op_top().unwrap_or(0) == before {
                    return Err(err("the plan was not applied"));
                }
            }
            "mark" => {
                let h = app.ed.model.content_hash().map_err(|e| err(&e.to_string()))?;
                marks.insert(s.arg.clone(), h);
            }
            "assert" => check(&app, &marks, &s.arg).map_err(|e| err(&e))?,
            "save" => {
                let p = path(&s.arg);
                app.ed.save_project_as(&p).map_err(|e| err(&format!("{}: {e}", p.display())))?;
            }
            "type" => {
                r.pass(&mut app, vec![vec![egui::Event::Text(s.arg.clone())]], 2);
            }
            "key" => {
                let (k, m) = chord(&s.arg).ok_or_else(|| err("key [ctrl+|shift+|alt+]NAME"))?;
                r.mods.set(m);
                r.pass(&mut app, vec![key(k, m)], 2);
                r.mods.set(egui::Modifiers::NONE);
            }
            "dock" => {
                let bad = || err("dock browser|props left|right|bottom|float");
                let (who, at) = s.arg.split_once(' ').ok_or_else(bad)?;
                let spot = crate::shell::dock_place::Spot::parse(at).ok_or_else(bad)?;
                match who {
                    "browser" => app.prefs.browser_place = spot.key().into(),
                    "props" => app.prefs.props_place = spot.key().into(),
                    _ => return Err(bad()),
                }
            }
            "density" => {
                if !ddc_ui::looks::DENSITIES.contains(&s.arg.as_str()) {
                    return Err(err("density compact|normal|comfortable|touch"));
                }
                app.prefs.density = s.arg.clone();
            }
            "ui-tour" => {
                let n: usize = s.arg.parse().map_err(|_| err("ui-tour STEP (1-8)"))?;
                crate::help::ui_tour::open_at(n.max(1) - 1);
            }
            "onboard" => {
                let n = s.arg.parse().map_err(|_| err("onboard STEP"))?;
                app.open_onboarding(n);
            }
            "sheet-demo" => crate::sheet_view::demo(&mut app, &s.arg)?,
            "issues-demo" => crate::issues_ui::demo(&mut app, &s.arg)?,
            "coord-demo" => crate::links_ui::coord::window::demo(&mut app, &s.arg)?,
            "versions-demo" => crate::collab::versions_win::demo(&mut app, &s.arg)?,
            "open-sheet" => {
                let n: usize = s.arg.parse().map_err(|_| err("open-sheet N"))?;
                let all = app.ed.model.sheets().map_err(|e| err(&e.to_string()))?;
                let id = all.get(n.max(1) - 1).ok_or_else(|| err("no such sheet"))?.0;
                crate::sheet_view::open(id);
            }
            "loads-demo" => crate::loads_ui::demo(&mut app.ed, &s.arg).map_err(|e| err(&e))?,
            "mep-line-demo" => crate::mep_panel::demo(&r.ctx, &mut app.ed).map_err(|e| err(&e))?,
            "office-demo" => {
                let m = &mut app.ed.model;
                let made = ddc_io::sheets::dset_fixture::build_unmarked_into(m, 2)
                    .map_err(|e| err(&e.to_string()))?;
                if s.arg == "bare" {
                    for g in m.grids().map_err(|e| err(&e.to_string()))? {
                        m.delete_grid(g.id).map_err(|e| err(&e.to_string()))?;
                    }
                }
                app.ed.reload().map_err(|e| err(&e.to_string()))?;
                // a seed level named in another language stays beside the building's own
                app.ed.set_level(made.levels[0]);
                app.plan.fit(&app.ed);
            }
            #[cfg(feature = "link")]
            "erp-status-demo" => crate::erp_demo::run(&mut app, &r.ctx, &s.arg).map_err(|e| err(&e))?,
            "sample-demo" => {
                let kind = ddc_io::sheets::dset_samples::Sample::parse(&s.arg).ok_or_else(|| err("sample-demo house|block|office|hall|school"))?;
                ddc_io::sheets::dset_samples::sample_into(&mut app.ed.model, kind).map_err(|e| err(&e.to_string()))?;
                app.ed.reload().map_err(|e| err(&e.to_string()))?;
                app.plan.fit(&app.ed);
            }
            "turn" => {
                // num-lint: script value, never typed into the UI
                let deg: f64 = s.arg.trim().parse().map_err(|_| err("turn DEG"))?;
                ddc_io::sheets::dset_samples::turn(&mut app.ed.model, deg).map_err(|e| err(&e.to_string()))?;
                app.ed.reload().map_err(|e| err(&e.to_string()))?;
                app.plan.fit(&app.ed);
            }
            "import" => {
                let (file, under) = match s.arg.strip_suffix(" underlay") {
                    Some(f) => (path(f.trim()), true),
                    None => (path(&s.arg), false),
                };
                if under {
                    let u = crate::drawing::read_underlay(&file, None, 100.0, 0);
                    let level = crate::shell::drawing_win::LevelPick::Existing(app.ed.level);
                    if let Ok((u, _)) = &u {
                        println!("import {}: not drawn {:?}, pictures {}", s.arg, u.unknown, u.images.len());
                    }
                    app.place_read(vec![(file, level, u)]);
                } else {
                    let doc = crate::drawing::read_drawing(&file).map_err(|e| err(&e))?;
                    let rep = ddc_io::dxf::import_into(&mut app.ed.model, &doc).map_err(|e| err(&e.to_string()))?;
                    println!("import {}: solids {}, not imported {:?}", s.arg, rep.solids, rep.dropped_types);
                    app.ed.reload().map_err(|e| err(&e.to_string()))?;
                }
                app.plan.fit(&app.ed);
            }
            // the project's country, as the project settings choose it: norms and drawing standard
            "country" => {
                app.ed.model.set_project_country(s.arg.trim()).map_err(|e| err(&e.to_string()))?;
            }
            // the country values window on the structures topic (the seismic fields and their hints)
            "country-values" => {
                crate::country_values::open_on(&mut app, 0);
            }
            // room loads of the rooms drawn, the Design values window open on them; words: `checked`
            // marks them checked, `run` adds a structural run row, `modes` one with mode shapes
            "room-loads" => {
                let e = |x: ddc_model::Error| err(&x.to_string());
                for (k, v) in [
                    ("outdoor.heating_temp", -10.0),
                    ("indoor.heating_temp", 20.0),
                    ("outdoor.cooling_temp", 32.0),
                    ("indoor.cooling_temp", 24.0),
                ] {
                    app.ed.model.set_hvac_value(k, Some(v)).map_err(e)?;
                }
                let r = crate::room_loads::run(&mut app.ed, None);
                app.hvac_values.loads = Some((app.ed.revision, r));
                app.hvac_values.open = true;
                app.hvac_values.seek_loads = 12;
                if s.arg.contains("checked") {
                    let h = app.ed.model.heating_result_hash().map_err(e)?.unwrap_or_default();
                    app.ed.model.review_mark(ddc_model::SCOPE_HEATING, "A. Engineer", "2026-12-20", &h).map_err(e)?;
                    app.ed.model.sync_heating_review().map_err(e)?;
                }
                if s.arg.contains("run") {
                    let run = ddc_model::CalcRun {
                        id: 0,
                        created: 0,
                        input_hash: "shot".into(),
                        fem_version: "shot".into(),
                        status: "ok".into(),
                        stats: serde_json::json!({}),
                        pinned: false,
                        src: "manual".into(),
                        note: String::new(),
                    };
                    app.ed.model.add_calc_run(&run, &[]).map_err(e)?;
                }
                // `modes`: a stand-in modal run on the analytical model, its shape drawn still in 3D
                if s.arg.contains("modes") {
                    let a = app.ed.model.analytical().map_err(e)?;
                    let (blob, stats) = crate::mode_shapes::shot_run(&a);
                    let run = ddc_model::CalcRun {
                        id: 0,
                        created: 0,
                        input_hash: "shot-modes".into(),
                        fem_version: "shot".into(),
                        status: "ok".into(),
                        stats,
                        pinned: false,
                        src: "manual".into(),
                        note: String::new(),
                    };
                    app.ed.model.add_calc_run(&run, &[("modes", &blob)]).map_err(e)?;
                    crate::mode_shapes::with(|v| {
                        v.on = true;
                        v.playing = false;
                        v.amp = 1.0;
                    });
                }
            }
            // the materials window on the card of NAME (the frame's first material without it), at
            // its values for calculations
            "material-card" => {
                let first = || app.ed.model.frame_materials().ok()?.into_keys().next();
                let name = Some(s.arg.trim().to_string()).filter(|n| !n.is_empty()).or_else(first);
                if !name.is_some_and(|n| crate::view_gfx_ui::materials_win::open_at_values(&app.ed, &n)) {
                    return Err(err("material-card [NAME of the project]"));
                }
            }
            // values given for every material of the frame, or for NAME: `material-values [NAME] {JSON}`
            "material-values" => {
                let at = s.arg.find('{').ok_or_else(|| err("material-values [NAME] {JSON}"))?;
                let e = |x: ddc_model::Error| err(&x.to_string());
                let v = serde_json::from_str(&s.arg[at..]).map_err(|x| err(&x.to_string()))?;
                let set = ddc_model::material_values_from_json(&v).map_err(e)?;
                let names: Vec<String> = match s.arg[..at].trim() {
                    "" => app.ed.model.frame_materials().map_err(e)?.into_keys().collect(),
                    n => vec![n.to_string()],
                };
                if names.is_empty() {
                    return Err(err("the frame has no material"));
                }
                app.ed
                    .run_op(crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
                        names.iter().try_for_each(|n| m.set_material_values(n, &set))
                    })))
                    .map_err(e)?;
            }
            // the mode shape shown still at its extreme with amplitude A metres: `modes-still A`
            "modes-still" => {
                let amp: f64 = s.arg.trim().parse().map_err(|_| err("modes-still AMPLITUDE_M"))?;
                crate::mode_shapes::with(|v| {
                    v.on = true;
                    v.playing = false;
                    v.amp = amp;
                });
            }
            "drawing-set" => {
                crate::sheet_view::drawing_set_at(&mut app.ed, &s.arg, app.sh.cat.lang).map_err(|e| err(&e))?;
            }
            "set-pdf" => {
                let ids: Vec<i64> = app.ed.model.sheets().map_err(|e| err(&e.to_string()))?.into_iter().map(|s| s.0).collect();
                let print = crate::sheet_view::Print::new(None);
                let ru = app.sh.cat.lang == ddc_ui::Lang::Ru;
                app.ed.underlays = app.plan.drawings.on_sheets(app.ed.project_id());
                crate::sheet_view::print_to(&app.ed, ru, &print, &ids, &path(&s.arg.replace("{lang}", app.sh.cat.lang.code()))).map_err(|e| err(&e))?;
            }
            "set-dxf" => {
                #[cfg(not(feature = "dxf-export"))]
                return Err(err("set-dxf needs a build with dxf-export"));
                #[cfg(feature = "dxf-export")]
                {
                    app.ed.underlays = app.plan.drawings.on_sheets(app.ed.project_id());
                    for (i, (id, _)) in app.ed.model.sheets().map_err(|e| err(&e.to_string()))?.into_iter().enumerate() {
                        let c = crate::sheet_view::compose_doc(&app.ed, id).map_err(|e| err(&e))?;
                        ddc_io::dxf::write_file(&c.drawing.to_dxf(), &path(&format!("{}_{}.dxf", s.arg, i + 1))).map_err(|e| err(&e.to_string()))?;
                    }
                    let doc = ddc_io::dxf::export_from(&app.ed.model).map_err(|e| err(&e.to_string()))?;
                    ddc_io::dxf::write_file(&doc, &path(&format!("{}_model.dxf", s.arg))).map_err(|e| err(&e.to_string()))?;
                }
            }
            "issue" => {
                let ids: Vec<i64> = app.ed.model.sheets().map_err(|e| err(&e.to_string()))?.into_iter().map(|s| s.0).collect();
                let rev = ddc_model::Revision { mark: String::new(), date: "29.12.26".into(), description: s.arg.clone(), author: "AB".into() };
                app.ed
                    .run_op(crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| m.issue_revision(&ids, &rev))))
                    .map_err(|e| err(&e.to_string()))?;
            }
            "sched-dump" => {
                let u = app.ed.tool.units;
                for c in crate::schedule::Cat::ALL {
                    let tb = crate::schedule::build_building_in(&app.ed, c, app.sh.cat.lang);
                    if tb.rows.is_empty() {
                        continue;
                    }
                    let ord = crate::schedule::order(&tb, &[], None, u);
                    let cols: Vec<usize> = (0..tb.cols.len()).collect();
                    let stem = format!("{}_{}", s.arg, c.title_in(ddc_ui::Lang::En).to_lowercase().replace(' ', "_"));
                    crate::schedule::export_xlsx(&tb, &ord, &cols, u, &path(&format!("{stem}.xlsx"))).map_err(|e| err(&e))?;
                    crate::schedule::export_file(None, &tb, &ord, &cols, u, &path(&format!("{stem}.csv")), &[]).map_err(|e| err(&e))?;
                    crate::schedule::export_file(None, &tb, &ord, &cols, u, &path(&format!("{stem}.pdf")), &[]).map_err(|e| err(&e))?;
                    std::fs::write(path(&format!("{stem}.tsv")), crate::schedule::tsv(&tb, &ord, &cols, u)).map_err(|e| err(&e.to_string()))?;
                }
            }
            "doc-house" => {
                crate::shot_scenes::doc_house(&mut app.ed, app.sh.cat.lang).map_err(|e| err(&e))?;
                app.plan.fit(&app.ed);
            }
            "doc-demo" => {
                let n: usize = if s.arg.is_empty() { 1 } else { s.arg.parse().map_err(|_| err("doc-demo [N]"))? };
                let ids = crate::doc_export::place_on_sheets(&mut app.ed).map_err(|e| err(&e))?;
                let id = ids.get(n.max(1) - 1).ok_or_else(|| err("no such document sheet"))?;
                let of = if text.lines().any(|l| l.trim() == "doc-house") { "house" } else { "documents" };
                for key in ddc_io::sheets::documents(&app.ed.model).map_err(|e| err(&e.0))? {
                    let pdf = crate::doc_export::pdf(&app.ed, &[key.as_str()]).map_err(|e| err(&e))?;
                    let word = crate::doc_export::docx(&app.ed, &[key.as_str()]).map_err(|e| err(&e))?;
                    for (ending, bytes) in [("pdf", pdf), ("docx", word)] {
                        let name = format!("{of}-{}-{}.{ending}", key.replace(':', "-"), app.sh.cat.lang.code());
                        std::fs::write(path(&name), bytes).map_err(|e| err(&e.to_string()))?;
                    }
                }
                crate::sheet_view::open(*id);
            }
            "update-demo" => crate::update::demo(&mut app, &s.arg).map_err(|e| err(&e))?,
            "library-demo" => crate::shell::panels::browser::library_demo(&s.arg).map_err(|e| err(&e))?,
            "sched-demo" => app.sched_demo(&s.arg).map_err(|e| err(&e))?,
            "book-demo" => book_demo(&mut app).map_err(|e| err(&e))?,
            "reset" => {
                crate::update::demo_reset();
                crate::sheet_view::with(|st| *st = Default::default());
                // the old editor lets go of the project before it is opened again
                let blank = crate::editor::Editor::new_in_memory().map_err(|e| e.to_string())?;
                *app = EditorApp::new(blank, Some(rs), backend.clone());
                app = fresh()?;
                r.pass(&mut app, vec![], 2);
            }
            "fold" => crate::shot::apply_fold(&mut app, &["--fold".to_string(), s.arg.clone()])
                .map_err(|e| err(&e))?,
            "settings" => {
                let n = crate::shell::settings_win::page_from_args(&[
                    "--settings-page".to_string(),
                    s.arg.clone(),
                ])
                .ok_or_else(|| err("no such settings page"))?;
                app.open_settings(n);
            }
            "ai-mode" => {
                let m = crate::shot::ai_mode(&["--ai-mode".to_string(), s.arg.clone()])
                    .ok_or_else(|| err("ai-mode chat|build|review"))?;
                crate::ai::ui::modes::enter(&mut app, m);
            }
            "motion-demo" => crate::shell::clash_win::motion_demo(&mut app).map_err(|e| err(&e))?,
            "mcp-on" => crate::ai::mcp_bridge::demo_on().map_err(|e| err(&e))?,
            "ai-demo" => crate::ai::ui::demo::seed(&mut app, &s.arg).map_err(|e| err(&e))?,
            "ai-state" => {
                crate::ai::ui::demo::state(&mut app, &s.arg).map_err(|e| err(&e))?;
                if s.arg == "details" {
                    egui::Popup::open_id(&r.ctx, egui::Id::new("ddc.ai.details.menu"));
                }
                if s.arg == "cost-edit" {
                    egui::Popup::open_id(&r.ctx, egui::Id::new("ddc.ai.cost_cap.edit"));
                }
            }
            // a long task in progress: `open` (the loading window) or `export` (the task card)
            "task-demo" => match s.arg.as_str() {
                "open" => crate::open::build::demo_open(&mut app, "tower_final.ifc"),
                "export" => crate::export_job::demo(&mut app, "tower_final.glb"),
                _ => return Err(err("task-demo open|export")),
            },
            "click-demo" => {
                crate::click_edit::demo(&mut app.ed, &s.arg).map_err(|e| err(&e.to_string()))?;
                app.plan.fit(&app.ed);
            }
            "scene" => {
                if !crate::shot_scenes::build(&mut app.ed, &s.arg).map_err(|e| err(&e))? {
                    return Err(err("no such scene"));
                }
                app.plan.fit(&app.ed);
            }
            "look-demo" => {
                let (name, lod) = s.arg.rsplit_once(' ').filter(|(_, l)| matches!(*l, "coarse" | "medium" | "fine")).unwrap_or((s.arg.as_str(), "medium"));
                crate::shot_scenes::look_family(&mut app.ed, name.trim(), lod).map_err(|e| err(&e))?;
                app.plan.fit(&app.ed);
            }
            "dim-demo" => crate::dim_drag::demo(&mut app, s.arg.trim()).map_err(|e| err(&e))?,
            "joint-demo" => crate::edit3d::joint_view::demo(&mut app, s.arg.trim()).map_err(|e| err(&e))?,
            "table-demo" => crate::family_editor::size_tables::demo(s.arg.trim().parse().unwrap_or(40)).map_err(|e| err(&e))?,
            "names-demo" => crate::family_editor::tabs::demo_names(s.arg.trim()).map_err(|e| err(&e))?,
            "area-demo" => {
                crate::shot_scenes::area_floor(&mut app.ed).map_err(|e| err(&e))?;
                app.plan.fit(&app.ed);
            }
            "site-demo" => {
                crate::site_map::demo_load(&mut app.ed).map_err(|e| err(&e))?;
                let crs = s.arg.trim().strip_prefix("crs ");
                app.ed.topo.window_open = s.arg.trim() == "window" || crs.is_some();
                if let Some(t) = crs {
                    app.ed.crs.demo(t.trim());
                }
                app.ed.topo.lang = Some(app.sh.cat.lang);
                app.ed.topo.site_buf = None;
                if let Some(m) = crate::site_ctx::middle(&mut app.ed) {
                    (app.plan.center, app.plan.scale) = (ddc_geom::v2(m[0], m[1]), 3.2);
                }
            }
            "frame-comps" => {
                if app.view.needs_fit() {
                    return Err(err("the 3D view is not shown yet (run view.3d, wait 2)"));
                }
                let m = &app.ed.model;
                let mut bb: Option<[(f64, f64, f64); 2]> = None;
                for id in m.components(None).map_err(|e| err(&e.to_string()))? {
                    let q = m.component_quantities(id).map_err(|e| err(&e.to_string()))?.bbox;
                    bb = Some(match bb {
                        None => q,
                        Some(b) => [
                            (b[0].0.min(q[0].0), b[0].1.min(q[0].1), b[0].2.min(q[0].2)),
                            (b[1].0.max(q[1].0), b[1].1.max(q[1].1), b[1].2.max(q[1].2)),
                        ],
                    });
                }
                let b = bb.ok_or_else(|| err("frame-comps: no components"))?;
                let c = ddc_render::glam::Vec3::new(
                    ((b[0].0 + b[1].0) / 2.0) as f32,
                    ((b[0].1 + b[1].1) / 2.0) as f32,
                    ((b[0].2 + b[1].2) / 2.0 - app.ed.elevation) as f32,
                );
                let r = (((b[1].0 - b[0].0).powi(2) + (b[1].1 - b[0].1).powi(2) + (b[1].2 - b[0].2).powi(2)).sqrt() / 2.0) as f32;
                let cam = &mut app.view.camera;
                cam.target = c;
                // the bounding sphere fills about eight tenths of the frame height
                cam.distance = (r.max(0.02) / (cam.fov_y / 2.0).tan() * 1.25).clamp(0.05, 1.0e6);
                // a side to look from; `close` comes to the upper front right corner, where small parts are
                let (yaw, pitch, near) = match s.arg.trim() {
                    "" => (cam.yaw, cam.pitch, 1.0),
                    "front" => (-std::f32::consts::FRAC_PI_2, 0.0, 1.0),
                    "side" => (0.0, 0.0, 1.0),
                    "top" => (-std::f32::consts::FRAC_PI_2, 1.55, 1.0),
                    "close" => (-1.1, 0.45, 0.45),
                    x => return Err(err(&format!("frame-comps [front|side|top|close], not {x}"))),
                };
                (cam.yaw, cam.pitch, cam.distance) = (yaw, pitch, cam.distance * near);
                if near < 1.0 {
                    let up = ddc_render::glam::Vec3::new((b[1].0 - b[0].0) as f32 / 4.0, -(b[1].1 - b[0].1) as f32 / 4.0, (b[1].2 - b[0].2) as f32 / 4.0);
                    cam.target = c + up;
                }
            }
            "coverage-demo" => {
                let k = s.arg.trim().parse().map_err(|_| err("coverage-demo N"))?;
                crate::shot_scenes::coverage_family(&mut app.ed, k).map_err(|e| err(&e))?;
                app.plan.fit(&app.ed);
            }
            "range-demo" => {
                let k = s.arg.trim().parse().map_err(|_| err("range-demo N"))?;
                crate::shot_scenes::range_family(&mut app.ed, k).map_err(|e| err(&e))?;
                app.plan.fit(&app.ed);
            }
            "fidelity-demo" => {
                let k = s.arg.trim().parse().map_err(|_| err("fidelity-demo N"))?;
                crate::shot_scenes::fidelity_family(&mut app.ed, k).map_err(|e| err(&e))?;
                app.plan.fit(&app.ed);
            }
            "pc-demo" => {
                crate::pointcloud::demo(&mut app, &s.arg).map_err(|e| err(&e))?;
                app.plan.fit(&app.ed);
            }
            "window-demo" => windows_demo::open(&mut app, &r.ctx, s.arg.trim()).map_err(|e| err(&e))?,
            "panel-demo" => panels_demo::open(&mut app, &r.ctx, s.arg.trim()).map_err(|e| err(&e))?,
            "area-plan" => app.ed.toggle_area_plan().map_err(|e| err(&e.to_string()))?,
            "area-cat" => {
                app.ed.set_area_category(area_cat(&s.arg)?).map_err(|e| err(&e.to_string()))?;
            }
            "area-sheet" => area_sheet(&mut app, &s.arg).map_err(|e| err(&e))?,
            "ui-mode" => app.prefs.ui_mode = s.arg.clone(),
            "icon-style" => {
                let id = ddc_ui::icons::styles().iter().find(|x| x.id == s.arg).ok_or_else(|| err("icon-style lines|solid|classic"))?;
                app.prefs.icon_set = id.id.into();
            }
            "focus" => r.ctx.memory_mut(|m| m.request_focus(crate::shell::ui_mode::click_bar::field_id(&s.arg))),
            "ai-ask" => crate::ai::ui::demo::ask(&mut app, &s.arg).map_err(|e| err(&e))?,
            "ids-demo" => crate::ai::ui::ids::demo(&mut app, &s.arg).map_err(|e| err(&e))?,
            "select-room" => {
                let id = app
                    .ed
                    .rooms
                    .iter()
                    .find(|x| x.number == s.arg)
                    .ok_or_else(|| err("no such room on this level"))?
                    .id;
                app.ed.selection = vec![crate::editor::Sel::Room(id)];
            }
            "frames" => r.frames = s.arg.parse().map_err(|_| err("frames N"))?,
            "wait" => {
                r.pass(&mut app, vec![], s.arg.parse().map_err(|_| err("wait N"))?);
            }
            // background jobs (comparisons, ghosts) run in real time, not in passes
            "sleep" => {
                let ms: u64 = s.arg.parse().map_err(|_| err("sleep MS"))?;
                if cfg!(target_arch = "wasm32") {
                    return Err(err(&format!("sleep {ms}: the browser build cannot block")));
                }
                #[cfg(not(target_arch = "wasm32"))]
                std::thread::sleep(std::time::Duration::from_millis(ms.min(60_000)));
                r.pass(&mut app, vec![], 2);
            }
            _ => {
                if let Some((file, n)) = s.arg.split_once(" ai") {
                    let p = path(file.trim_end());
                    tools.save_picture(n.trim(), &p).map_err(|e| err(&e))?;
                    out.push(p);
                    continue;
                }
                // `shot FILE canvas`: the drawing area alone, the pointer taken away so nothing is lit
                let (file, canvas) = match s.arg.strip_suffix(" canvas") {
                    Some(f) => (f.trim_end(), true),
                    None => (s.arg.as_str(), false),
                };
                // as the model's own pictures: no cube, view toolbar, buttons or hint over it
                let _bare = canvas.then(crate::ai::render_off::CaptureGuard::on);
                if canvas {
                    r.pass(&mut app, vec![vec![egui::Event::PointerGone]], 2);
                }
                let mut px = r.pass(&mut app, vec![], r.frames);
                // a still realistic view gathers one sample per painted frame: paint until it has them all
                // whether a pane still gathers, and the frames drawn so far
                let state = || {
                    let egui = r.rs.renderer.read();
                    egui.callback_resources.get::<ddc_render::Renderer>().map_or((false, 0), |x| (x.accumulating_any(), x.redraws()))
                };
                for _ in 0..512 {
                    let (gathering, drawn) = state();
                    if !gathering {
                        break;
                    }
                    px = r.pass(&mut app, vec![], 2);
                    // a pane closed half-way through its samples is never drawn again
                    if state().1 == drawn {
                        break;
                    }
                }
                let mut size = r.size;
                if canvas {
                    let at = crate::ai::session::view_rect().ok_or_else(|| err("shot canvas: no drawing area on screen"))?;
                    let at = if app.chrome_clean() { at } else { crate::report_shot::below_tabs(at) };
                    let px_rect = egui::Rect::from_min_max((at.min.to_vec2() * r.scale).to_pos2(), (at.max.to_vec2() * r.scale).to_pos2());
                    (px, size) = crate::report_shot::crop(&px, size, px_rect);
                    if size.0 == 0 || size.1 == 0 {
                        return Err(err("shot canvas: the drawing area is empty"));
                    }
                }
                let p = path(file);
                crate::shot::save_png(&p, size, &px)?;
                out.push(p);
            }
        }
    }
    Ok(out)
}

/// `ai-apply` takes `optional` and `as-is` in any order: (optional, as_is).
fn apply_args(arg: &str) -> Result<(bool, bool), String> {
    let mut r = (false, false);
    for w in arg.split_whitespace() {
        match w {
            "optional" => r.0 = true,
            "as-is" => r.1 = true,
            _ => return Err(format!("ai-apply [optional] [as-is], not '{arg}'")),
        }
    }
    Ok(r)
}

/// Why the plan on the card cannot be applied however long the step waits.
fn nothing_to_apply(p: Option<&crate::ai::plan::PlanView>) -> Option<&'static str> {
    match p {
        None => Some("the assistant has no plan to apply"),
        Some(p) if p.blocked() || p.main_gate_blocks() => Some("the plan is blocked"),
        Some(p) if p.compiled.steps.is_empty() => Some("the plan has nothing to apply"),
        Some(_) => None,
    }
}

/// A plan that cannot be applied: the reason on stderr for an optional step, else the failure.
fn not_applied(optional: bool, why: &str) -> Result<(), String> {
    if optional {
        eprintln!("ui-shot: ai-apply skipped: {why}");
        Ok(())
    } else {
        Err(why.to_string())
    }
}

/// `assert KIND N` or `assert KIND >=N` / `<=N`; KIND is `selected` or a model total
/// (`walls doors windows slabs rooms curtains`). A miss is an error, so the run exits non-zero.
fn check(app: &EditorApp, marks: &std::collections::HashMap<String, u64>, arg: &str) -> Result<(), String> {
    if arg == "no-dangling" {
        return dangling(&app.ed.model);
    }
    let (kind, want) = arg.split_once(char::is_whitespace).ok_or("assert KIND [>=|<=]N")?;
    if kind == "same" || kind == "changed" {
        let was = marks.get(want.trim()).ok_or_else(|| format!("assert {kind}: no mark {want}"))?;
        let now = app.ed.model.content_hash().map_err(|e| e.to_string())?;
        return match (kind, *was == now) {
            ("same", false) => Err(format!("assert failed: the model differs from mark {want}")),
            ("changed", true) => Err(format!("assert failed: the model is the same as at mark {want}")),
            _ => Ok(()),
        };
    }
    let want = want.trim();
    let t = app.ed.model.model_totals().map_err(|e| e.to_string())?;
    let got = match kind {
        "selected" => app.ed.selection.len(),
        "walls" => t.walls,
        "doors" => t.doors,
        "windows" => t.windows,
        "slabs" => t.slabs,
        "rooms" => t.rooms,
        "curtains" => t.curtains,
        _ => return Err(format!("assert: unknown kind {kind}")),
    };
    compare(kind, got, want)
}

/// No reference to a missing row, no corner gap, no opening outside its wall.
fn dangling(m: &ddc_model::Model) -> Result<(), String> {
    let mut all = m.check_integrity().map_err(|e| e.to_string())?;
    all.extend(m.geometry_issues().map_err(|e| e.to_string())?);
    if all.is_empty() {
        return Ok(());
    }
    let first: Vec<String> = all.iter().take(3).map(|i| format!("{} {}: {}", i.table, i.id, i.problem)).collect();
    Err(format!("assert failed: {} integrity issues, e.g. {}", all.len(), first.join("; ")))
}

fn compare(kind: &str, got: usize, want: &str) -> Result<(), String> {
    let (op, n) = want.strip_prefix(">=").map_or_else(
        || want.strip_prefix("<=").map_or(("==", want), |n| ("<=", n)),
        |n| (">=", n),
    );
    let n: usize = n.trim().parse().map_err(|_| format!("assert {kind}: bad number {want}"))?;
    let ok = match op {
        ">=" => got >= n,
        "<=" => got <= n,
        _ => got == n,
    };
    if ok { Ok(()) } else { Err(format!("assert failed: {kind} is {got}, wanted {op} {n}")) }
}

fn book_demo(app: &mut EditorApp) -> Result<(), String> {
    use ddc_io::xlsx;
    let id = app.ed.walls.first().ok_or("no wall")?.id;
    let path = ddc_model::temp_dir().join(format!("ddc_ui_shot_book_{}.xlsx", ddc_model::process_id()));
    xlsx::export_xlsx_units(&app.ed.model, &path, xlsx::Units::Metric).map_err(|e| e.to_string())?;
    // the window watches the file, so it stays in the temp folder
    let mut pv = crate::shell::xlsx_win::XlsxPreview::load(&mut app.ed.model, &path, true)?;
    pv.synced = false;
    pv.report.no_base = false;
    pv.report.removed.push(xlsx::Removed { sheet: "Walls".into(), id });
    app.xlsx = Some(pv);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assert_compares_and_a_miss_is_an_error() {
        assert!(compare("walls", 4, "4").is_ok());
        assert!(compare("walls", 4, ">=3").is_ok());
        assert!(compare("walls", 4, "<=3").unwrap_err().contains("walls is 4"));
        assert!(compare("walls", 0, "4").is_err());
        assert!(compare("walls", 1, "x").unwrap_err().contains("bad number"));
        let app = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "t".into());
        let mut marks = std::collections::HashMap::new();
        assert!(check(&app, &marks, "walls 0").is_ok());
        assert!(check(&app, &marks, "walls 1").is_err());
        assert!(check(&app, &marks, "selected 0").is_ok());
        assert!(check(&app, &marks, "bogus 1").unwrap_err().contains("unknown kind"));
        assert!(check(&app, &marks, "no-dangling").is_ok());
        assert!(check(&app, &marks, "same a").unwrap_err().contains("no mark"));
        marks.insert("a".to_string(), app.ed.model.content_hash().unwrap());
        assert!(check(&app, &marks, "same a").is_ok());
        marks.insert("a".to_string(), 1);
        assert!(check(&app, &marks, "same a").unwrap_err().contains("differs"));
        assert!(check(&app, &marks, "changed a").is_ok());
        marks.insert("a".to_string(), app.ed.model.content_hash().unwrap());
        assert!(check(&app, &marks, "changed a").unwrap_err().contains("same as"));
        assert!(parse("assert walls 0
shot a.png").is_ok());
    }

    #[test]
    fn press_finds_a_text_or_the_value_beside_it() {
        let at = |x: f32, y: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(40.0, 10.0));
        let seen: Texts = vec![
            ("Width".into(), at(0.0, 50.0)),
            ("900".into(), at(90.0, 51.0)),
            ("mm".into(), at(140.0, 51.0)),
            ("Width".into(), at(0.0, 10.0)),
        ];
        assert_eq!(place_of(&seen, "Width"), Ok(at(0.0, 10.0).center()));
        assert_eq!(place_of(&seen, "#2 Width >"), Ok(at(90.0, 51.0).center()));
        assert!(place_of(&seen, "Width >").is_err() && place_of(&seen, "Height").is_err());
    }

    #[test]
    fn parse_keeps_setup_first_and_wants_a_shot() {
        let s = parse("size 800x500\n# note\nrun arch.wall  # arm\nshot a.png\n").unwrap();
        assert_eq!(
            s.iter().map(|x| x.verb.as_str()).collect::<Vec<_>>(),
            ["size", "run", "shot"]
        );
        assert_eq!(s[1].arg, "arch.wall");
        assert!(parse("run arch.wall\nsize 800x500\nshot a.png")
            .unwrap_err()
            .contains("line 2"));
        assert!(parse("jump 1\nshot a.png")
            .unwrap_err()
            .contains("unknown step jump"));
        assert!(parse("size 800x500").is_err());
    }

    #[test]
    fn the_material_scripts_parse() {
        for t in [
            include_str!("../../../tests/shots/material-values/card.txt"),
            include_str!("../../../tests/shots/material-values/outdated.txt"),
        ] {
            assert!(parse(t).unwrap().iter().any(|x| x.verb == "material-values" && x.arg.contains('{')));
        }
    }

    #[test]
    fn the_ids_scripts_parse_and_the_demo_names_are_checked() {
        for t in [
            include_str!("../../../tests/shots/ids-pro/report.txt"),
            include_str!("../../../tests/shots/ids-pro/fails.txt"),
            include_str!("../../../tests/shots/ids-pro/editor.txt"),
            include_str!("../../../tests/shots/ids-pro/colour.txt"),
        ] {
            let s = parse(t).unwrap();
            assert!(s.iter().any(|x| x.verb == "ids-demo" && !x.arg.is_empty()));
        }
        let mut app = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "t".into());
        assert!(crate::ai::ui::ids::demo(&mut app, "nope").unwrap_err().contains("ids-demo"));
    }

    #[test]
    fn key_names_ignore_case_and_know_delete() {
        for n in ["delete", "Delete", "DELETE", "del"] {
            assert_eq!(chord(n).map(|c| c.0), Some(egui::Key::Delete), "{n}");
        }
        assert_eq!(chord("ArrowLeft").map(|c| c.0), Some(egui::Key::ArrowLeft));
        assert_eq!(chord("f5").map(|c| c.0), Some(egui::Key::F5));
        assert_eq!(chord("a").map(|c| c.0), Some(egui::Key::A));
        let (k, m) = chord("Ctrl+Shift+z").unwrap();
        assert!(k == egui::Key::Z && m.ctrl && m.shift && !m.alt);
        assert!(chord("nokey").is_none());
    }

    #[test]
    fn modifier_prefixes_split_off_the_arguments() {
        let (m, rest) = split_mods("shift+ctrl+1,2 3,4");
        assert!(m.shift && m.ctrl && !m.alt);
        assert_eq!(rest, "1,2 3,4");
        let (m, rest) = split_mods("5,6");
        assert!(m == egui::Modifiers::NONE && rest == "5,6");
        assert_eq!(split_mods("ALT+7,8").1, "7,8");
    }

    #[test]
    fn a_damaged_file_gets_a_plain_message() {
        let p = std::env::temp_dir().join(format!("ddc_ui_shot_bad_{}.ddc", std::process::id()));
        std::fs::write(&p, vec![0x5au8; 4096]).unwrap();
        let mut ed = crate::editor::Editor::start_project().unwrap();
        let e = ed.open_project(&p).unwrap_err();
        let msg = open_msg(&p, &e);
        std::fs::remove_file(&p).ok();
        assert!(msg.contains("damaged or is not a project file"), "{msg}");
        assert!(!msg.contains("SqliteFailure"), "{msg}");
    }

    /// The site demo loads the made-up place: the hill as terrain, a ground picture, the neighbours of the demo answer, an answer for the probe.
    #[test]
    fn site_demo_loads_terrain_ground_neighbours_and_the_probe_answer() {
        crate::editor::ops_run::set_thread_exec(Some(std::sync::Arc::new(crate::ops_exec::ModelExec)));
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        crate::site_map::demo_load(&mut ed).unwrap();
        let layers = ed.model.site_layers().unwrap();
        assert_eq!(layers.len(), 2, "{layers:?}");
        assert!(layers.iter().any(|l| l.n_items == 9) && layers.iter().any(|l| l.n_items >= 48));
        assert!(ed.model.toposolids().unwrap().iter().any(|t| t.1.starts_with(ddc_io::site::web::MAP_TERRAIN)));
        let a = ed.map.probe.answer.as_ref().unwrap();
        assert!(a.nearest.as_ref().is_some_and(|n| n.1 < 60.0), "a neighbour within 60 m of the middle");
        let (lit, free, n) = a.sun.expect("the import placed the project on the map");
        assert!(free > 8.0 && lit < free - 0.25 && n >= 3, "{lit} {free} {n}");
        let credit = ddc_io::site::web::project_attribution(&ed.model);
        assert!(credit.contains("OpenStreetMap") && credit.contains("Kartverket"));
        assert!(parse("site-demo window\nshot a.png").is_ok());
    }

    #[test]
    fn area_plan_steps_parse_and_a_bad_category_names_its_line() {
        let s = parse("area-demo
area-plan
select-room 2
area-cat nuf 4
area-cat none
area-sheet
shot a.png
").unwrap();
        assert_eq!(s.len(), 7);
        assert_eq!(area_cat("TF").unwrap(), Some(ddc_model::Din277::Tf));
        assert_eq!(area_cat("None").unwrap(), None);
        assert!(parse("area-cat XYZ
shot a.png").unwrap_err().contains("line 1"));
    }

    /// The fixture's four rooms are closed: each fills in the area plan, the toggle turns it off.
    #[test]
    fn area_demo_fills_four_closed_rooms_and_the_toggle_turns_the_plan_off() {
        // per thread: a process-wide link would reach the unlinked-executor test in the same binary
        crate::editor::ops_run::set_thread_exec(Some(std::sync::Arc::new(crate::ops_exec::ModelExec)));
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let rooms = crate::shot_scenes::area_floor(&mut ed).unwrap();
        let shown = ed.area_plan.clone().expect("the level is an area plan");
        assert_eq!(shown.fills.len(), 4, "{:?}", shown.fills);
        assert!(rooms.iter().all(|r| shown.fills.iter().any(|f| f.0 == *r)));
        let areas: Vec<f64> = ed.model.area_rooms(Some(ed.level)).unwrap().iter().map(|r| r.area).collect();
        assert!(areas.iter().all(|a| *a > 5.0), "{areas:?}");
        assert!(shown.totals.tf() > 5.0 && shown.totals.vf() > 20.0 && shown.totals.nuf() > 20.0);
        ed.toggle_area_plan().unwrap();
        assert!(ed.area_plan.is_none());
    }

    /// Every object of the family coverage set places alone, doors and windows in a wall opening.
    #[test]
    fn coverage_demo_places_each_object_of_the_set() {
        crate::editor::ops_run::set_thread_exec(Some(std::sync::Arc::new(crate::ops_exec::ModelExec)));
        let n = ddc_model::family_coverage::SET.len();
        for k in 1..=n {
            let mut ed = crate::editor::Editor::new_in_memory().unwrap();
            crate::shot_scenes::coverage_family(&mut ed, k).unwrap_or_else(|e| panic!("{k}: {e}"));
            assert_eq!(ed.model.components(None).unwrap().len(), 1, "{k}");
        }
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        assert!(crate::shot_scenes::coverage_family(&mut ed, n + 1).is_err());
        assert!(parse("coverage-demo 3\nrun view.3d\nshot a.png\n").is_ok());
    }

    /// Every product of the family range set places alone too.
    #[test]
    fn range_demo_places_each_product_of_the_set() {
        crate::editor::ops_run::set_thread_exec(Some(std::sync::Arc::new(crate::ops_exec::ModelExec)));
        let n = ddc_model::family_range::SET.len();
        let mut bad = vec![];
        for k in 1..=n {
            let mut ed = crate::editor::Editor::new_in_memory().unwrap();
            match crate::shot_scenes::range_family(&mut ed, k) {
                Ok(()) => assert_eq!(ed.model.components(None).unwrap().len(), 1, "{k}"),
                Err(e) => bad.push(format!("{k}: {e}")),
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
        assert!(parse("range-demo 3\nrun view.3d\nshot a.png\n").is_ok());
    }

    #[test]
    fn presentation_and_ai_steps_parse() {
        let s = parse("seq out\ndrag 1,2 3,4 5 l 1\nbox 0,0 1,1\nscroll 5,5 0,-40\ncam 1,2,3 0,0,0\nai-wait 60 5\nai-apply\nsave a.ddc\nshots 2\nshot a.png\n").unwrap();
        assert_eq!(s.len(), 10);
    }

    #[test]
    fn ai_apply_may_be_optional_and_nothing_to_apply_is_named() {
        assert_eq!(parse("ai-apply optional
shot a.png").unwrap()[0].arg, "optional");
        assert!(parse("ai-apply maybe
shot a.png").unwrap_err().contains("line 1"));
        assert_eq!(apply_args("").unwrap(), (false, false));
        assert_eq!(apply_args("as-is optional").unwrap(), (true, true));
        assert!(apply_args("cut").is_err());
        assert!(not_applied(true, "the plan is blocked").is_ok());
        assert_eq!(not_applied(false, "the plan is blocked").unwrap_err(), "the plan is blocked");
        assert_eq!(nothing_to_apply(None), Some("the assistant has no plan to apply"));
    }

    #[test]
    fn open_may_come_between_actions_other_setup_may_not() {
        let s = parse("open a.ddc
shot a.png
open b.ddc
zoom 2
shot b.png
").unwrap();
        assert_eq!(s.iter().filter(|x| x.verb == "open").count(), 2);
        assert!(parse("shot a.png
lang en
shot b.png").unwrap_err().contains("line 2"));
    }

    #[test]
    fn look_places_the_eye_where_asked() {
        use ddc_render::glam::Vec3;
        let mut cam = ddc_render::OrbitCamera::default();
        let (eye, tgt) = (Vec3::new(8.0, -3.0, 5.0), Vec3::new(1.0, 2.0, 0.5));
        look(&mut cam, eye, tgt);
        assert!((cam.eye() - eye).length() < 1e-3 && (cam.target - tgt).length() < 1e-6);
        let (old, t2) = (cam.eye(), Vec3::new(0.0, 0.0, 1.0));
        look(&mut cam, old, t2);
        assert!((cam.eye() - old).length() < 1e-3 && (cam.target - t2).length() < 1e-6);
        let s = Step { line: 4, verb: "eye".into(), arg: "1, 2, 13".into() };
        assert_eq!(point3(&s, 3.0).unwrap(), Vec3::new(1.0, 2.0, 10.0));
        assert!(point3(&Step { arg: "1,2".into(), ..s }, 0.0).unwrap_err().contains("line 4"));
    }

    #[test]
    fn a_canvas_shot_is_smaller_than_the_window_and_has_no_hover() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        // the device is shared with the picture tests beside this one
        let _one = crate::ai::render_off::one_picture();
        let dir = std::env::temp_dir().join(format!("ddc_ui_canvas_{}", std::process::id()));
        // a wall, then the same view with the pointer away from it and resting on it
        let draw = "size 900x600\nmode wall\nat 0,0\nat 6,0\nkey escape\nwait 3\n";
        let text = format!("{draw}shot away.png canvas\nhover 3,0\nshot over.png canvas\nshot window.png\n");
        let out = run(&rs, "test".into(), &text, &dir).unwrap();
        let read = |p: &std::path::Path| {
            let mut r = png::Decoder::new(std::fs::File::open(p).unwrap()).read_info().unwrap();
            let mut buf = vec![0; r.output_buffer_size()];
            let i = r.next_frame(&mut buf).unwrap();
            ((i.width, i.height), buf)
        };
        let (away, over, window) = (read(&out[0]), read(&out[1]), read(&out[2]));
        assert!(away.0 .0 < 900 && away.0 .1 < 600, "{:?}", away.0);
        assert_eq!(window.0, (900, 600));
        assert_eq!(away.0, over.0);
        let changed = away.1.chunks(4).zip(over.1.chunks(4)).filter(|(a, b)| a != b).count();
        assert!(changed < 40, "{changed} pixels differ: the pointer left a mark");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_canvas_shot_holds_the_model_picture_only() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        // the device is shared with the picture tests beside this one
        let _one = crate::ai::render_off::one_picture();
        let dir = std::env::temp_dir().join(format!("ddc_ui_bare_{}", std::process::id()));
        // an empty project: ground, grid and sky are light, every control and hint has dark ink
        let out = run(&rs, "test".into(), "size 900x600\nrun view.3d\nwait 3\nshot c.png canvas\nshot w.png\n", &dir).unwrap();
        let dark = |p: &std::path::Path| {
            let mut r = png::Decoder::new(std::fs::File::open(p).unwrap()).read_info().unwrap();
            let mut buf = vec![0; r.output_buffer_size()];
            r.next_frame(&mut buf).unwrap();
            buf.chunks(4).filter(|p| p[0].max(p[1]).max(p[2]) < 100).count()
        };
        let (canvas, window) = (dark(&out[0]), dark(&out[1]));
        assert!(window > 500, "the window shot has its controls: {window} dark pixels");
        assert!(canvas < 20, "{canvas} dark pixels: something is drawn over the model");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn pixels(p: &std::path::Path) -> Vec<u8> {
        let mut r = png::Decoder::new(std::fs::File::open(p).unwrap()).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size()];
        r.next_frame(&mut buf).unwrap();
        buf
    }

    fn differ(a: &std::path::Path, b: &std::path::Path) -> usize {
        let (a, b) = (pixels(a), pixels(b));
        a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(*y).any(|(x, y)| x.abs_diff(*y) > 24)).count()
    }

    /// Runs `body` on a 6 x 4 m room in the 3D view and returns its canvas pictures.
    fn on_room(name: &str, body: &str) -> Option<(Vec<PathBuf>, PathBuf)> {
        let rs = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu())?;
        let _one = crate::ai::render_off::one_picture();
        let dir = std::env::temp_dir().join(format!("ddc_ui_{name}_{}", std::process::id()));
        let room = "size 1200x800\nmode rect\nat 0,0\nat 6,4\nkey escape\nmode select\nrun view.3d\nwait 3\nquiet\n";
        let out = run(&rs, "test".into(), &format!("{room}{body}"), &dir).unwrap();
        Some((out, dir))
    }

    #[test]
    fn every_box_handle_pulled_by_the_pointer_cuts_the_picture() {
        let faces = ["x-", "x+", "y-", "y+", "z-", "z+"];
        let mut body = String::from("run view.section_box\nwait 4\ngrip x- in:0.6\nwait 4\nrun edit.undo\naway\nwait 4\nshot on.png canvas\n");
        for (k, f) in faces.iter().enumerate() {
            body += &format!("grip {f} in:0.6\naway\nwait 4\nshot p{k}.png canvas\nrun edit.undo\naway\nwait 4\nshot u{k}.png canvas\n");
        }
        let Some((out, dir)) = on_room("handles", &body) else { return };
        for (k, f) in faces.iter().enumerate() {
            assert!(differ(&out[0], &out[1 + 2 * k]) > 1500, "{f}: the pull cut {} pixels", differ(&out[0], &out[1 + 2 * k]));
            assert!(differ(&out[0], &out[2 + 2 * k]) < 300, "{f}: undo left {} pixels cut", differ(&out[0], &out[2 + 2 * k]));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_section_plane_a_face_plane_and_a_typed_distance_cut_the_picture() {
        let body = "shot whole.png canvas\n\
            run view.section_plane\nwait 4\nshot plane.png canvas\n\
            run view.section_flip\nwait 4\nshot flipped.png canvas\n\
            run view.section_plane\nwait 4\nshot off.png canvas\n\
            run view.section_face\ntap3d 3,0,1.5\naway\nwait 4\nshot face.png canvas\n\
            grip plane n:120\nwait 4\nshot face_pulled.png canvas\n\
            run view.section_face\nwait 4\nshot face_off.png canvas\n\
            run view.section_box\nwait 4\ngrip z+ in:0.05 hold\ntype 2500\nsleep 1500\nshot typed.png canvas\nkey enter\ndrop\nsleep 1500\nassert-face z+ 0.8\naway\nshot kept.png canvas\n";
        let Some((out, dir)) = on_room("planes", body) else { return };
        let cut = |a: usize, b: usize| differ(&out[a], &out[b]);
        assert!(cut(0, 1) > 1500, "section plane: {}", cut(0, 1));
        assert!(cut(1, 2) > 1500, "flip: {}", cut(1, 2));
        assert!(cut(0, 3) < 300, "plane off: {}", cut(0, 3));
        assert!(cut(0, 4) < 1500, "a plane laid on a face keeps that face: {}", cut(0, 4));
        assert!(cut(4, 5) > 500, "face plane pulled: {}", cut(4, 5));
        assert!(cut(0, 6) < 300, "face plane off: {}", cut(0, 6));
        assert!(cut(0, 7) > 1500, "typed distance: {}", cut(0, 7));
        assert!(cut(0, 8) > 1500, "Enter keeps the cut: {}", cut(0, 8));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plane_handle_at_the_edge_takes_a_press_without_a_jump() {
        let body = "run view.section_face\ntap3d 3,0,1.5\naway\nwait 4\ntarget 3,0,5\nzoom 5\nwait 4\n\
            mark-plane\ngrip plane n:4\nassert-plane 0.25,1\ngrip plane n:80\nassert-plane moved\n\
            run edit.undo\nrun edit.undo\nwait 4\n\
            mark-plane\ngrip turn 4,0\nassert-plane 0.25,5\ngrip turn 60,0\nassert-plane moved\nshot end.png canvas\n";
        let Some((_, dir)) = on_room("edge_grip", body) else { return };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn section_box_from_the_plan_takes_what_is_selected_there() {
        // 3D was open with nothing selected; the south wall is then picked in the plan
        let body = "run view.plan\nwait 3\nat 3,0\nrun view.section_box\nwait 4\nassert-face y+ <2\nshot end.png canvas\n";
        let Some((_, dir)) = on_room("plan_box", body) else { return };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_box_handle_lies_under_a_panel_at_laptop_size() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let _one = crate::ai::render_off::one_picture();
        let dir = std::env::temp_dir().join(format!("ddc_ui_clear_{}", std::process::id()));
        let script = "size 1366x768\nmode rect\nat 0,0\nat 8,5\nkey escape\nmode select\nrun view.3d\nwait 3\n\
            run view.section_box\nwait 4\nassert-grips\nzoom 2.5\nwait 4\nassert-grips\nshot end.png canvas\n";
        run(&rs, "test".into(), script, &dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turned_box_and_a_reopened_project_still_cut_by_the_pointer() {
        let file = std::env::temp_dir().join(format!("ddc_ui_reopen_{}.ddc", std::process::id()));
        let at = file.to_string_lossy().replace('\\', "/");
        let body = format!(
            "run view.section_box\nwait 4\ngrip x+ in:0.5\nwait 4\nshot cut.png canvas\n\
             grip boxturn 40,0\nwait 4\nshot turned.png canvas\nrun view.section_box\nsave {at}\nopen {at}\nrun view.3d\nwait 4\nquiet\n\
             shot again.png canvas\nrun view.section_box\nwait 4\ngrip z+ in:0.6\nwait 4\nshot recut.png canvas\n"
        );
        let Some((out, dir)) = on_room("reopen", &body) else { return };
        assert!(differ(&out[0], &out[1]) > 800, "turning the box changes the cut: {}", differ(&out[0], &out[1]));
        assert!(differ(&out[2], &out[3]) > 1500, "after reopening the box cuts: {}", differ(&out[2], &out[3]));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn nothing_is_hovered_while_a_cut_handle_is_held() {
        let body = "run view.section_box\nwait 4\ngrip x- in:0.5 hold\nwait 4\nassert-no-hover\ndrop\nshot end.png canvas\n";
        let Some((_, dir)) = on_room("nohover", body) else { return };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plane_laid_on_a_face_draws_no_fill_over_it() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let _one = crate::ai::render_off::one_picture();
        for theme in ["light", "dark"] {
            let dir = std::env::temp_dir().join(format!("ddc_ui_onface_{theme}_{}", std::process::id()));
            let script = format!(
                "theme {theme}\nsize 1200x800\nmode rect\nat 0,0\nat 6,4\nkey escape\nmode select\nrun view.3d\nwait 3\nquiet\n\
                 run view.section_face\ntap3d 3,0,1.5\naway\nwait 4\nsleep 1500\nshot fills.png canvas\n\
                 run view.section_caps\nwait 4\nsleep 1500\nshot plain.png canvas\n"
            );
            let out = run(&rs, "test".into(), &script, &dir).unwrap();
            let over = differ(&out[0], &out[1]);
            assert!(over < 100, "{theme}: {over} pixels of fill lie over the face");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A selected wall puts its own grips and toolbar behind the arrows; the panel stands beside
    /// them. Every arrow still takes the first press: a script pull fails if it moves nothing.
    #[test]
    fn every_arrow_takes_the_first_press_over_a_selected_wall_and_beside_the_panel() {
        let Some(rs) = ddc_render::test_env::gpu_or_skip(crate::ai::render_off::gpu()) else { return };
        let _one = crate::ai::render_off::one_picture();
        for size in ["1366x768", "1000x700", "1600x1000"] {
            let dir = std::env::temp_dir().join(format!("ddc_ui_press_{size}_{}", std::process::id()));
            let mut script = format!(
                "size {size}\nmode rect\nat 0,0\nat 6,4\nkey escape\nmode select\nrun view.3d\nwait 3\nquiet\n\
                 tap3d 3,0,1.5\nrun view.section_box\nwait 4\nassert-grips\n"
            );
            for f in ["x-", "x+", "y-", "y+", "z-", "z+"] {
                script += &format!("grip {f} in:0.4\nwait 4\nrun edit.undo\nwait 4\n");
            }
            script += "shot end.png canvas\n";
            run(&rs, "test".into(), &script, &dir).unwrap_or_else(|e| panic!("{size}: {e}"));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_pull_moves_in_whole_steps_by_zoom() {
        use crate::view3d::boxdrag::{pull_step, stepped};
        assert_eq!(pull_step(0.0004), 0.001);
        assert_eq!(pull_step(0.004), 0.01);
        assert_eq!(pull_step(0.03), 0.1);
        assert!((stepped(2.609_224, 0.01) - 2.61).abs() < 1e-6);
        assert!((stepped(8.400_001, 0.001) - 8.4).abs() < 1e-6);
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn two_step_script_writes_two_pngs() {
        let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
            .expect("graphics adapter");
        let rs = crate::shot::render_state(pick).unwrap();
        let dir = std::env::temp_dir().join(format!("ddc_ui_shot_{}", std::process::id()));
        let text = "size 640x400\nmode wall\nat 0,0\nat 6,0\nshot one.png\nkey escape\nrun view.3d\nshot two.png\n";
        let out = run(&rs, desc, text, &dir).unwrap();
        assert_eq!(out.len(), 2);
        for p in &out {
            let len = std::fs::metadata(p).unwrap().len();
            assert!(len > 1000, "{} is {len} bytes", p.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The argument of `hide-cats`: spaces or commas, the names `--hide-cat` takes; a name the view
/// does not know stops the run instead of hiding nothing.
fn step_cats(arg: &str) -> Result<std::collections::BTreeSet<String>, String> {
    let list = arg.split_whitespace().collect::<Vec<_>>().join(",");
    if list.is_empty() || list == "none" {
        return Ok(Default::default());
    }
    Ok(crate::report_shot::hide_cats(&list)?.into_iter().collect())
}

#[cfg(test)]
mod hide_cats_tests {
    #[test]
    fn a_step_names_categories_as_people_write_them() {
        let got = super::step_cats("roofs, walls pipe").unwrap();
        assert_eq!(got.into_iter().collect::<Vec<_>>(), ["mep", "roof", "wall"]);
        assert!(super::step_cats("none").unwrap().is_empty());
        assert!(super::step_cats("teapot").is_err());
    }
}
