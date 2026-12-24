// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every command, run on the shell drawn headless at 1280x720 and 1920x1080 in both languages:
//! whatever it opens, no control leaves the screen sideways (below it only inside a scroll
//! area) and no label is elided that the idle shell did not already elide. Explicit catalogs and fonts; the global language is never touched.
//! `DDC_QAL_ONLY=mod.,edit.` limits the sweep to id prefixes (local debugging).

use crate::layout_contract::{app_in, driven_ctx, pass_on, viewport_clip, Probe};
use crate::shell::{fold, EditorApp};
use ddc_ui::{Lang, Registry};
use eframe::egui;
use std::collections::BTreeSet;

const EPS: f32 = 0.5;
/// One command's frames take seconds; past this it waits on something that never comes.
const CMD_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);
/// Passes a bar takes to fold (`pass_on` steps 1/60 s), and one that draws the result.
const FOLD_FRAMES: usize = (fold::ANIM_S * 60.0) as usize + 2;
/// Commands that cannot run headless (network, process-wide language swap).
const SKIP: &[&str] = &["help.check_update", "set.lang"];

fn isolate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("ddc_qal_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("APPDATA", &dir);
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        crate::shot_press::set_screenshot_mode(true);
    });
    crate::update::set_freq(crate::update::Freq::Never);
}

/// Wheel events over `at`, as a mouse sends them.
fn wheel(at: egui::Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -240.0),
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn step(
    app: &mut EditorApp,
    ctx: &egui::Context,
    th: &mut ddc_ui::Theme,
    screen: (f32, f32),
    events: Vec<egui::Event>,
) -> Probe {
    pass_on(ctx, th, egui::Id::new("qa_app_layout"), screen, events, &mut |c| {
        app.ui(c, None);
    })
}

/// Problems of one drawn shell: elided texts, controls outside the screen, and controls in a
/// scroll area that scrolling does not bring into view.
fn problems(lang: Lang, screen: (f32, f32), id: Option<&str>) -> BTreeSet<String> {
    let mut app: EditorApp = app_in(lang);
    let (ctx, mut th) = driven_ctx();
    let mut p = step(&mut app, &ctx, &mut th, screen, vec![]);
    let shown = |a: &EditorApp| fold::shown(&a.prefs, a.chrome.fold.clean, screen.0);
    let before = shown(&app);
    if let Some(id) = id {
        app.run(id);
    }
    // only a command that folds or unfolds a bar waits for the end of that motion
    if shown(&app) != before {
        for _ in 0..FOLD_FRAMES {
            p = step(&mut app, &ctx, &mut th, screen, vec![]);
        }
    }
    for _ in 0..3 {
        p = step(&mut app, &ctx, &mut th, screen, vec![]);
    }
    let mut out = BTreeSet::new();
    for t in &p.elided {
        let boxed = p.spans.iter().find(|(s, _)| s == t).map(|(_, r)| r.width());
        match boxed {
            Some(w) => out.insert(format!("elided {t:?} (box {w:.0} px)")),
            None => out.insert(format!("elided {t:?}")),
        };
    }
    // the bottom-most control of each scroll viewport: if scrolling reaches it, all above do
    let mut deepest: Vec<(egui::Rect, u64, String, egui::Rect)> = vec![];
    for c in &p.controls {
        let r = c.rect;
        // a bar that scrolls sideways reaches its far controls by scrolling
        let by_scroll = p.hscrolls.iter().any(|h| {
            h.is_positive()
                && h.left() >= -EPS
                && h.right() <= screen.0 + EPS
                && h.y_range().contains(r.center().y)
        });
        if (r.left() < -EPS || r.right() > screen.0 + EPS) && !by_scroll {
            out.insert(format!("{:?} {:?} leaves the screen sideways", c.label, r));
        }
        if r.bottom() <= screen.1 + EPS {
            continue;
        }
        // a row its scroll culls paints nothing: it belongs to the scroll viewport above it
        let culled = || {
            p.scrolls
                .iter()
                .filter(|v| v.x_range().contains(r.center().x) && v.bottom() <= r.top() + EPS)
                .max_by(|a, b| a.bottom().total_cmp(&b.bottom()))
                .copied()
        };
        // a control its scroll hides paints nothing: the clips painted over its place (the bars
        // at the screen's foot) are not its own, so it belongs to the viewport above it
        let clip = if c.clipped_out {
            culled().or_else(|| viewport_clip(&p, r))
        } else {
            viewport_clip(&p, r)
        };
        // nested clips can meet upside down (a row's clip below the viewport's bottom): the
        // area that scrolls is then the recorded viewport that ends on that bottom
        let clip = clip.map(|k| {
            if k.height() > 0.0 {
                return k;
            }
            p.scrolls
                .iter()
                .find(|v| v.x_range().contains(r.center().x) && (v.bottom() - k.bottom()).abs() <= 1.0)
                .copied()
                .unwrap_or(k)
        });
        match clip {
            None => {
                out.insert(format!(
                    "{:?} {:?} is below the screen outside a scroll area",
                    c.label, r
                ));
            }
            Some(clip) => match deepest.iter_mut().find(|d| d.0 == clip) {
                Some(d) if d.3.bottom() >= r.bottom() => {}
                Some(d) => *d = (clip, c.id, c.label.clone(), r),
                None => deepest.push((clip, c.id, c.label.clone(), r)),
            },
        }
    }
    for (clip, cid, label, r0) in deepest {
        let on_screen = |p: &Probe| {
            p.controls.iter().find(|c| c.id == cid).is_some_and(|c| {
                let v = c.rect.intersect(clip);
                v.is_positive() && c.rect.bottom() <= screen.1 + EPS && v.height() >= c.rect.height() - 1.0
            })
        };
        let mut seen = false;
        // the wheel goes where a person puts it: the centre, or else the first point of the
        // viewport where the control's own layer is on top (no window of the command over it)
        let own = p.controls.iter().position(|c| c.id == cid).and_then(|i| p.ctl_layer.get(i).copied().flatten());
        let inner = clip.shrink(4.0);
        let mut points = vec![clip.center()];
        for i in 0..5 {
            for j in 0..5 {
                let (fx, fy) = ((i as f32 + 0.5) / 5.0, (j as f32 + 0.5) / 5.0);
                points.push(egui::pos2(inner.left() + inner.width() * fx, inner.top() + inner.height() * fy));
            }
        }
        let at = match own {
            None => Some(clip.center()),
            Some(l) => points.into_iter().find(|pt| ctx.layer_id_at(*pt) == Some(l)),
        };
        // a window the command opened lies over the whole viewport: nothing there to scroll,
        // but the skip is reported with the window, so a dialog wrongly over a panel shows
        // a viewport that lies below the screen is reached through a viewport above it that does:
        // the ancestor scrolls it into view
        let ancestors: Vec<egui::Pos2> = ancestor_points(clip, &p.scrolls, screen)
            .into_iter()
            .filter(|pt| own.is_none() || ctx.layer_id_at(*pt) == own)
            .collect();
        let Some(first) = at.or_else(|| ancestors.first().copied()) else {
            let cover = ctx.layer_id_at(clip.center());
            if cover.is_none() {
                // nothing is drawn there and no viewport above can bring it in: cut off
                out.insert(format!("{label:?} {r0:?} cannot be scrolled into view inside {clip:?}"));
                continue;
            }
            let who = p
                .controls
                .iter()
                .zip(&p.ctl_layer)
                .find(|(_, l)| l.is_some() && **l == cover)
                .map_or_else(|| format!("{cover:?}"), |(c, _)| format!("{:?} ({cover:?})", c.label));
            out.insert(format!("{SKIPPED}{label:?} in {clip:?} covered by {who}"));
            continue;
        };
        let mut targets = vec![first];
        targets.extend(ancestors.iter().copied().filter(|pt| *pt != first));
        'reach: for (n, at) in targets.into_iter().enumerate() {
            for _ in 0..200 {
                p = step(&mut app, &ctx, &mut th, screen, wheel(at));
                // the first target is the control's own viewport; an ancestor moves that
                // viewport, so the control is judged by the viewports as they stand now
                let ok = if n == 0 && ancestors.first() != Some(&first) {
                    on_screen(&p)
                } else {
                    shown_in_a_viewport(&p, cid, screen)
                };
                if ok {
                    seen = true;
                    break 'reach;
                }
            }
        }
        if !seen {
            let end = p.controls.iter().find(|c| c.id == cid).map(|c| (c.rect, c.clipped_out));
            let named: Vec<_> = p.controls.iter().filter(|c| c.label == label).map(|c| c.rect).collect();
            out.insert(format!(
                "{label:?} {r0:?} cannot be scrolled into view inside {clip:?} (wheel at {first:?}, \
                 on top {:?}, own {own:?}; ends at {end:?}, same label {named:?}, areas {:?})",
                ctx.layer_id_at(first),
                p.scrolls
            ));
        }
    }
    out
}

/// Wheel points over the viewports above `clip` that are on screen and share its columns: the
/// nearest first. A nested area below the screen is scrolled into view by one of these.
fn ancestor_points(clip: egui::Rect, scrolls: &[egui::Rect], screen: (f32, f32)) -> Vec<egui::Pos2> {
    let on = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(screen.0, screen.1));
    let mut above: Vec<egui::Rect> = scrolls
        .iter()
        .copied()
        .filter(|v| {
            *v != clip
                && v.is_positive()
                && v.x_range().contains(clip.center().x)
                && v.bottom() <= clip.top() + EPS
                && on.contains(v.center())
        })
        .collect();
    above.sort_by(|a, b| b.bottom().total_cmp(&a.bottom()));
    above.into_iter().map(|v| v.center()).collect()
}

/// The control is whole on screen and inside a viewport that holds it, as they stand now.
fn shown_in_a_viewport(p: &Probe, cid: u64, screen: (f32, f32)) -> bool {
    p.controls.iter().find(|c| c.id == cid).is_some_and(|c| {
        !c.clipped_out
            && c.rect.bottom() <= screen.1 + EPS
            && c.rect.top() >= -EPS
            && p.scrolls.iter().any(|v| v.expand(1.0).contains_rect(c.rect))
    })
}

/// Prefix of a scroll area the check could not reach because a window covers it: reported, not
/// counted as a problem.
const SKIPPED: &str = "skipped: ";

fn sweep(lang: Lang, screen: (f32, f32)) {
    isolate();
    let only: Vec<String> = std::env::var("DDC_QAL_ONLY")
        .map(|s| s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let idle = problems(lang, screen, None);
    let ids: Vec<String> = Registry::builtin()
        .all()
        .iter()
        .map(|c| c.id.clone())
        .filter(|id| !SKIP.contains(&id.as_str()))
        .filter(|id| only.is_empty() || only.iter().any(|p| id.starts_with(p.as_str())))
        .collect();
    let mut skipped: Vec<String> = vec![];
    let idle: BTreeSet<String> = idle
        .into_iter()
        .filter(|s| {
            let skip = s.starts_with(SKIPPED);
            if skip {
                skipped.push(format!("[idle] {s}"));
            }
            !skip
        })
        .collect();
    let mut bad: Vec<String> = idle.iter().map(|s| format!("[idle] {s}")).collect();
    for id in &ids {
        let (id2, l) = (id.clone(), lang);
        let (tx, rx) = std::sync::mpsc::channel();
        crate::jobs::spawn_guarded_sized(
            &format!("qal:{id}"),
            Some(16 << 20),
            move || {
                let _ = tx.send(problems(l, screen, Some(&id2)));
            },
            |_| {},
        )
        .unwrap();
        // a command that never returns is named and the sweep goes on (its thread is left)
        match rx.recv_timeout(CMD_LIMIT) {
            Ok(set) => {
                for s in set.difference(&idle) {
                    if s.starts_with(SKIPPED) {
                        skipped.push(format!("[{id}] {s}"));
                    } else {
                        bad.push(format!("[{id}] {s}"));
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                eprintln!("qa layout {lang:?} {screen:?}: [{id}] hung");
                bad.push(format!("[{id}] hung over {} s", CMD_LIMIT.as_secs()));
            }
            Err(_) => bad.push(format!("[{id}] panicked")),
        }
    }
    eprintln!(
        "qa layout {lang:?} {screen:?}: {} commands, idle {} notes, {} skipped",
        ids.len(),
        idle.len(),
        skipped.len()
    );
    for s in &skipped {
        eprintln!("{s}");
    }
    assert!(
        bad.is_empty(),
        "{} problems ({} skipped):\n{}\n{}",
        bad.len(),
        skipped.len(),
        bad.join("\n"),
        skipped.join("\n")
    );
}

#[test]
fn qa_layout_en_1280() {
    sweep(Lang::En, (1280.0, 720.0));
}

#[test]
fn qa_layout_ru_1280() {
    sweep(Lang::Ru, (1280.0, 720.0));
}

#[test]
fn qa_layout_en_1920() {
    sweep(Lang::En, (1920.0, 1080.0));
}

#[test]
fn qa_layout_ru_1920() {
    sweep(Lang::Ru, (1920.0, 1080.0));
}

/// The links of the start page are links for screen readers while they are on screen.
#[test]
fn start_page_links_are_links_at_1080() {
    on_big_stack(|| {
        isolate();
        let mut a: EditorApp = app_in(Lang::En);
        a.open_start();
        let (ctx, mut th) = driven_ctx();
        let mut p = Probe::default();
        for _ in 0..4 {
            p = step(&mut a, &ctx, &mut th, (1920.0, 1080.0), vec![]);
        }
        let skip = a.sh.cat.t("start.skip");
        for name in [skip.as_str(), "OpenConstructionERP", "OpenConstructionAcademy"] {
            let on = p.controls.iter().any(|c| {
                c.label == name && c.role == egui::accesskit::Role::Link && !c.clipped_out
            });
            assert!(on, "{name:?} is no visible link in {:?}", p.controls.iter().map(|c| (&c.label, c.role)).collect::<Vec<_>>());
        }
    });
}

/// The schedule in a 1280x720 window: a wheel over the table brings the action of an empty one
/// into view at once. The frame times go to the real stderr, past the capture of a passed test.
#[test]
fn schedule_scrolls_at_once_at_1280() {
    on_big_stack(|| {
        use std::io::Write as _;
        isolate();
        let screen = (1280.0, 720.0);
        let mut steps = None;
        let mut whole_at_end = false;
        for rows in [false, true] {
            let mut a: EditorApp = app_in(Lang::En);
            if rows {
                crate::layout_contract::select_room_walls(&mut a);
            }
            let (ctx, mut th) = driven_ctx();
            step(&mut a, &ctx, &mut th, screen, vec![]);
            a.run("view.schedule");
            let mut p = Probe::default();
            for _ in 0..4 {
                p = step(&mut a, &ctx, &mut th, screen, vec![]);
            }
            let label = crate::tr("empty.schedule.action", &[]);
            let pane = *p
                .scrolls
                .iter()
                .filter(|v| v.width() > 700.0 && v.top() < screen.1)
                .max_by(|x, y| x.top().total_cmp(&y.top()))
                .unwrap_or_else(|| panic!("no table area in {:?}", p.scrolls));
            let at = egui::pos2(pane.center().x, pane.top() + 8.0);
            let mut ms = vec![];
            for n in 0..60 {
                let t = web_time::Instant::now();
                p = step(&mut a, &ctx, &mut th, screen, wheel(at));
                ms.push(t.elapsed().as_secs_f64() * 1e3);
                let shown = p.controls.iter().any(|c| {
                    c.label == label && !c.clipped_out && c.rect.top() >= pane.top() - EPS
                        && c.rect.bottom() <= pane.bottom() + EPS
                });
                if !rows {
                    whole_at_end = shown;
                }
                if !rows && shown && steps.is_none() {
                    steps = Some(n + 1);
                }
            }
            ms.sort_by(f64::total_cmp);
            let (med, max) = (ms[ms.len() / 2], ms[ms.len() - 1]);
            let _ = writeln!(
                std::io::stderr(),
                "schedule 1280x720 rows={rows}: frame median {med:.1} ms, max {max:.1} ms, action after {steps:?} wheel frames"
            );
        }
        assert!(whole_at_end, "scrolled to its end, the empty schedule cuts its action");
        assert!(steps.is_some_and(|n| n <= 30), "the empty schedule's action after {steps:?} wheel frames");
    });
}

/// Runs `f` on a thread with the stack a whole shell frame needs.
fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    let h = crate::jobs::spawn_guarded_sized("qa big stack", Some(16 << 20), f, |_| {}).unwrap();
    assert!(h.join().unwrap().is_some(), "the test body panicked, see above");
}

/// What a command said: the status line and the toasts.
fn said(a: &EditorApp) -> (Option<String>, Vec<String>) {
    (a.ed.status.clone(), a.sh.toasts.live.iter().map(|t| t.text.clone()).collect())
}

/// With nothing selected, a Modify tool that would only say so is dimmed with that reason: it
/// says something else once walls are selected, so the message was about the selection.
#[test]
fn ribbon_dims_tools_that_only_ask_for_a_selection() {
    on_big_stack(|| {
        isolate();
        let screen = (1920.0, 1080.0);
        let reg = Registry::builtin();
        let ids: Vec<String> = reg
            .all()
            .iter()
            .filter(|c| c.on("R"))
            .filter(|c| {
                (c.tab.as_deref() == Some("modify") && ddc_ui::widgets::ribbon::group_name(c) == "modify")
                    || c.context.iter().any(|k| k == "*")
            })
            .map(|c| c.id.clone())
            .collect();
        let mut bad = vec![];
        let mut dead = 0;
        // why a command is no dead end, for the message below
        let mut why: std::collections::BTreeMap<String, Vec<&str>> = Default::default();
        for id in &ids {
            let mut a: EditorApp = app_in(Lang::En);
            let (ctx, mut th) = driven_ctx();
            step(&mut a, &ctx, &mut th, screen, vec![]);
            let live = a.sh.ribbon.enabled(&reg, id);
            a.ed.status = None;
            let (before, rev) = (said(&a), a.ed.revision);
            a.run(id);
            let empty = said(&a);
            let skip = if empty == before {
                Some("silent".to_string())
            } else if let Some(c) = a.active_command() {
                Some(format!("runs {c}"))
            } else if a.ed.revision != rev {
                Some("writes".to_string())
            } else {
                (!a.ed.selection.is_empty()).then(|| "selects".to_string())
            };
            if let Some(s) = skip {
                why.entry(s).or_default().push(id);
                continue;
            }
            let mut b: EditorApp = app_in(Lang::En);
            crate::layout_contract::select_room_walls(&mut b);
            let (ctx, mut th) = driven_ctx();
            step(&mut b, &ctx, &mut th, screen, vec![]);
            b.ed.status = None;
            let base = said(&b).1;
            b.run(id);
            let picked = said(&b);
            let picked = (picked.0, picked.1.into_iter().filter(|t| !base.contains(t)).collect::<Vec<_>>());
            let empty = (empty.0, empty.1.into_iter().filter(|t| !before.1.contains(t)).collect::<Vec<_>>());
            if picked == empty {
                let s = format!("same words, {} walls, {} selected: {picked:?}", b.ed.walls.len(), b.ed.selection.len());
                why.entry(s).or_default().push(id);
                continue;
            }
            dead += 1;
            if live {
                bad.push(format!("{id}: says {empty:?} with nothing selected, yet it is not dimmed"));
            }
        }
        assert!(dead >= 5, "only {dead} selection dead ends found: {why:#?}");
        assert!(bad.is_empty(), "{} tools:\n{}", bad.len(), bad.join("\n"));
    });
}

/// The tools folded into the tab row run what their buttons run: the type editor from Manage,
/// the schedule layout from View.
#[test]
fn ribbon_strip_icons_open_their_windows() {
    on_big_stack(|| {
        isolate();
        let screen = (1920.0, 1080.0);
        let mut bad = vec![];
        for (tab, id) in [("manage", "mgr.types"), ("view", "view.schedule")] {
            let mut a: EditorApp = app_in(Lang::De);
            let (ctx, mut th) = driven_ctx();
            step(&mut a, &ctx, &mut th, screen, vec![]);
            a.sh.ribbon.collapsed = true;
            a.sh.ribbon.peek = false;
            a.sh.ribbon.tab = tab.into();
            let mut p = Probe::default();
            for _ in 0..3 {
                p = step(&mut a, &ctx, &mut th, screen, vec![]);
            }
            let label = a.sh.cat.t(&format!("cmd.{id}"));
            let Some(at) = p
                .controls
                .iter()
                .filter(|c| c.label == label || c.label.starts_with(&format!("{label} (")))
                .min_by(|x, y| x.rect.top().total_cmp(&y.rect.top()))
                .map(|c| c.rect.center())
            else {
                bad.push(format!("{tab}: no {label:?} in the tab row"));
                continue;
            };
            a.sh.palette.recent.clear();
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            step(&mut a, &ctx, &mut th, screen, vec![egui::Event::PointerMoved(at)]);
            step(&mut a, &ctx, &mut th, screen, vec![press(true)]);
            step(&mut a, &ctx, &mut th, screen, vec![press(false)]);
            for _ in 0..3 {
                step(&mut a, &ctx, &mut th, screen, vec![]);
            }
            let opened = a.sh.palette.recent.first().map(String::as_str) == Some(id);
            if !opened {
                bad.push(format!("{tab}: a click on {label:?} at {at:?} opened nothing"));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    });
}

/// Texts the shell painted, with a model on screen, that still hold Arabic letters in logical
/// order: some draw path skipped `rtl::display` and the end-of-pass net did not catch it.
fn unshaped_texts(lang: Lang, screen: (f32, f32), ids: &[&str]) -> BTreeSet<String> {
    let mut app: EditorApp = app_in(lang);
    app.ed.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.0)]);
    unshaped_in(&mut app, screen, ids)
}

fn unshaped_in(app: &mut EditorApp, screen: (f32, f32), ids: &[&str]) -> BTreeSet<String> {
    let (ctx, mut th) = driven_ctx();
    step(app, &ctx, &mut th, screen, vec![]);
    for id in ids {
        app.run(id);
    }
    let mut out = BTreeSet::new();
    for _ in 0..3 {
        let p = step(app, &ctx, &mut th, screen, vec![]);
        out.extend(p.text.iter().filter(|t| ddc_ui::rtl_pass::unshaped(t)).cloned());
    }
    out
}

/// Every command in Arabic: whatever it opens (dialogs, panels, hints, tooltips of the idle
/// shell), no text is drawn unjoined and mirrored. All offenders in one failure.
#[test]
fn qa_rtl_every_command_draws_arabic_shaped() {
    isolate();
    let screen = (1280.0, 720.0);
    let mut bad: Vec<String> =
        unshaped_texts(Lang::Ar, screen, &[]).into_iter().map(|t| format!("[idle] {t}")).collect();
    let ids: Vec<String> = Registry::builtin()
        .all()
        .iter()
        .map(|c| c.id.clone())
        .filter(|id| !SKIP.contains(&id.as_str()))
        .collect();
    for id in &ids {
        let id2 = id.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        crate::jobs::spawn_guarded_sized(
            &format!("qar:{id}"),
            Some(16 << 20),
            move || {
                let _ = tx.send(unshaped_texts(Lang::Ar, screen, &[&id2]));
            },
            |_| {},
        )
        .unwrap();
        match rx.recv_timeout(CMD_LIMIT) {
            Ok(set) => bad.extend(set.into_iter().map(|t| format!("[{id}] {t}"))),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => bad.push(format!("[{id}] hung")),
            Err(_) => bad.push(format!("[{id}] panicked")),
        }
    }
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{} unshaped texts:\n{}", bad.len(), bad.join("\n"));
}

/// The 3D navigation hint in Arabic reads right to left, and with the section box panel open
/// the two plates do not overlap, on a wide and a narrow window.
#[test]
fn qa_rtl_3d_hint_is_shaped_and_clears_the_section_box() {
    isolate();
    let want = ddc_ui::rtl::display_for(&ddc_ui::Catalog::new(Lang::Ar).t_in(Lang::Ar, crate::nav_scheme::hint_key()), true)
        .into_owned();
    let mut bad = vec![];
    for screen in [(1366.0, 800.0), (1280.0, 720.0), (1024.0, 700.0)] {
        let mut app: EditorApp = app_in(Lang::Ar);
        app.ed.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(8.0, 0.0), 0.0)]);
        let (ctx, mut th) = driven_ctx();
        step(&mut app, &ctx, &mut th, screen, vec![]);
        app.run("view.3d");
        let mut p = step(&mut app, &ctx, &mut th, screen, vec![]);
        app.run("view.section_box");
        for _ in 0..4 {
            p = step(&mut app, &ctx, &mut th, screen, vec![]);
        }
        // wrapped right-to-left lines read from the bottom of the string up
        let whole = |t: &String| t.split('\n').rev().collect::<Vec<_>>().join(" ") == want;
        if !p.text.iter().any(whole) {
            bad.push(format!("{screen:?}: hint not drawn as {want:?}"));
        }
        let get = |k: &str| ctx.data(|d| d.get_temp::<Option<egui::Rect>>(egui::Id::new(k))).flatten();
        let view = app.chrome.fold.canvas.expect("the view area was drawn");
        if let Some(h) = get("layout.v3d_hint").filter(|h| !view.expand(0.5).contains_rect(*h)) {
            bad.push(format!("{screen:?}: hint {h:?} leaves the view {view:?}"));
        }
        match (get("layout.v3d_hint"), get("layout.v3d_box")) {
            (Some(h), Some(b)) if h.intersects(b) => bad.push(format!("{screen:?}: hint {h:?} over box {b:?}")),
            (Some(_), Some(_)) => {}
            (h, b) => {
                let why = ctx.data(|d| d.get_temp::<String>(egui::Id::new("layout.v3d_hint_why")));
                bad.push(format!("{screen:?}: hint {h:?} box {b:?} not both drawn; {why:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// With a selection that leaves no room for one line the 3D hint wraps, and stays painted frame
/// after frame.
#[test]
fn qa_3d_hint_wraps_beside_a_large_selection_and_stays() {
    isolate();
    let want = ddc_ui::Catalog::new(Lang::De).t_in(Lang::De, crate::nav_scheme::hint_key());
    let mut bad = vec![];
    for screen in [(1366.0, 800.0), (1280.0, 720.0), (1024.0, 700.0)] {
        let mut app: EditorApp = app_in(Lang::De);
        app.ed.add_curtains(&[(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(8.0, 0.0), 0.0)]);
        let (ctx, mut th) = driven_ctx();
        step(&mut app, &ctx, &mut th, screen, vec![]);
        app.run("view.3d");
        step(&mut app, &ctx, &mut th, screen, vec![]);
        app.run("view.section_box");
        for _ in 0..10 {
            step(&mut app, &ctx, &mut th, screen, vec![]);
        }
        let place = |ctx: &egui::Context| {
            ctx.data(|d| d.get_temp::<Option<egui::Rect>>(egui::Id::new("layout.v3d_hint"))).flatten()
        };
        let settled = place(&ctx);
        for frame in 0..3 {
            let pass = ctx.cumulative_pass_nr();
            let p = step(&mut app, &ctx, &mut th, screen, vec![]);
            // only painted shapes are in the probe: a sizing pass leaves no text there
            if !p.text.iter().any(|t| t.contains('\n') && t.replace('\n', " ") == want) {
                bad.push(format!("{screen:?} frame {frame}: the wrapped hint is not painted"));
            }
            if settled.is_none() || place(&ctx) != settled {
                bad.push(format!("{screen:?} frame {frame}: the hint moved: {settled:?} then {:?}", place(&ctx)));
            }
            let passes = ctx.cumulative_pass_nr() - pass;
            if passes != 1 {
                bad.push(format!("{screen:?} frame {frame}: {passes} passes, a measuring pass is still asked for"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The start card of an empty model has its own text path (tiles, lead, hints, recent rows):
/// in Arabic none of it is drawn unjoined and mirrored.
#[test]
fn qa_rtl_start_card_is_shaped() {
    isolate();
    for screen in [(1366.0, 900.0), (1280.0, 720.0)] {
        let mut app: EditorApp = app_in(Lang::Ar);
        app.prefs.recent = vec!["C:/projects/مشروع تجريبي.ocd".into()];
        let bad = unshaped_in(&mut app, screen, &[]);
        assert!(app.plan.welcome, "{screen:?}: the start card is up");
        assert!(bad.is_empty(), "{screen:?}: start card text not shaped: {bad:#?}");
    }
}

/// The probe's reach: a nested area below the screen counts as reachable when a viewport above it
/// is on screen and can scroll it in; one with no such viewport is cut off.
#[test]
fn qa_probe_reaches_a_nested_area_through_its_parent() {
    let screen = (1280.0, 720.0);
    let r = |x0, y0, x1, y1| egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
    let nested = r(56.0, 782.0, 892.0, 1065.0);
    let parent = r(56.0, 160.0, 900.0, 600.0);
    let beside = r(960.0, 160.0, 1200.0, 600.0);
    // the parent is on screen, over the nested area's columns: the wheel goes there
    let through = ancestor_points(nested, &[parent, beside, nested], screen);
    assert_eq!(through, vec![parent.center()]);
    // only a viewport in other columns, or one below it, or none: cut off
    assert!(ancestor_points(nested, &[beside, nested], screen).is_empty());
    assert!(ancestor_points(nested, &[nested, r(56.0, 900.0, 800.0, 1000.0)], screen).is_empty());
    // a parent that is itself below the screen reaches nothing
    assert!(ancestor_points(nested, &[r(56.0, 740.0, 900.0, 770.0)], screen).is_empty());
}

/// Left click at `at`: move, press, release, one frame each, then one that shows the result.
fn click(app: &mut EditorApp, ctx: &egui::Context, th: &mut ddc_ui::Theme, screen: (f32, f32), at: egui::Pos2) -> Probe {
    let b = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for ev in [egui::Event::PointerMoved(at), b(true), b(false)] {
        step(app, ctx, th, screen, vec![ev]);
    }
    step(app, ctx, th, screen, vec![])
}

/// Screens and languages every check of a user-reported fault runs on.
const SEEN_ON: [(f32, f32); 2] = [(1280.0, 720.0), (1440.0, 900.0)];

/// The key hints of a running tool lie on the plan and take no click: a door goes into the wall
/// under them, like into the wall beside them.
#[test]
fn a_tool_works_under_its_hint_card() {
    on_big_stack(|| {
        isolate();
        for screen in SEEN_ON {
            for lang in [Lang::En, Lang::De, Lang::Ar] {
                let mut a: EditorApp = app_in(lang);
                a.prefs.hint_card = true;
                crate::layout_contract::select_room_walls(&mut a);
                a.ed.selection.clear();
                let (ctx, mut th) = driven_ctx();
                step(&mut a, &ctx, &mut th, screen, vec![]);
                assert!(a.run("arch.door"));
                for _ in 0..4 {
                    step(&mut a, &ctx, &mut th, screen, vec![]);
                }
                let card = ddc_ui::z::on_view_rect(&ctx, egui::Id::new("ix_hint_card")).expect("the card is drawn");
                // the middle of the lower wall comes to lie under the middle of the card
                let mid = ddc_geom::v2(3.0, 0.0);
                let now = a.plan.screen_of(mid).expect("the plan is drawn");
                let d = card.center() - now;
                let (c, s) = (a.plan.center, a.plan.scale);
                a.plan.center = ddc_geom::v2(c.x - f64::from(d.x) / s, c.y + f64::from(d.y) / s);
                step(&mut a, &ctx, &mut th, screen, vec![]);
                let at = a.plan.screen_of(mid).unwrap();
                let card = ddc_ui::z::on_view_rect(&ctx, egui::Id::new("ix_hint_card")).unwrap();
                assert!(card.shrink(4.0).contains(at), "{lang:?} {screen:?}: {at:?} is under {card:?}");
                assert!(a.ed.openings.is_empty());
                click(&mut a, &ctx, &mut th, screen, at);
                assert_eq!(a.ed.openings.len(), 1, "{lang:?} {screen:?}: the click at {at:?} placed the door, {:?}", a.ed.status);
            }
        }
    });
}

/// A new empty level of a project with walls shows its plan, not the start card; an empty
/// project still starts with the card.
#[test]
fn the_start_card_is_for_an_empty_project_only() {
    on_big_stack(|| {
        isolate();
        for screen in SEEN_ON {
            let mut a: EditorApp = app_in(Lang::De);
            let (ctx, mut th) = driven_ctx();
            step(&mut a, &ctx, &mut th, screen, vec![]);
            assert!(a.plan.welcome, "{screen:?}: an empty project has the card");
            crate::layout_contract::select_room_walls(&mut a);
            a.ed.selection.clear();
            a.ed.add_level("OG", 3.0).unwrap();
            let mut p = Probe::default();
            for _ in 0..3 {
                p = step(&mut a, &ctx, &mut th, screen, vec![]);
            }
            let lead = a.sh.cat.t("welcome.lead");
            assert!(!a.plan.welcome && !p.text.contains(&lead), "{screen:?}: the start card lies over the new level");
        }
    });
}

/// A window the person works in keeps the keys: select all and the two-letter codes do not reach
/// the model behind it. The same keys work again once the window is closed.
#[test]
fn keys_typed_in_a_window_do_not_edit_the_model_behind_it() {
    on_big_stack(|| {
        isolate();
        let ev = |key, modifiers, pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
        // pressed and let go, as typed: a key still down is a held key, not a new press
        let key = |key, m| [ev(key, m, true), ev(key, m, false)];
        for screen in SEEN_ON {
            for lang in [Lang::En, Lang::De, Lang::Ar] {
                let mut a: EditorApp = app_in(lang);
                let (ctx, mut th) = driven_ctx();
                crate::layout_contract::select_room_walls(&mut a);
                a.ed.selection.clear();
                crate::family_editor::with(|s| *s = Default::default());
                crate::family_editor::open_for_layout(&mut a);
                for _ in 0..4 {
                    step(&mut a, &ctx, &mut th, screen, vec![]);
                }
                let win = crate::family_editor::with(|s| s.win).expect("the editor is open").0;
                click(&mut a, &ctx, &mut th, screen, win.center_top() + egui::vec2(0.0, 16.0));
                let typed = || [key(egui::Key::A, egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE }), key(egui::Key::W, egui::Modifiers::NONE), key(egui::Key::A, egui::Modifiers::NONE)].concat();
                step(&mut a, &ctx, &mut th, screen, typed());
                let at = format!("{screen:?} {lang:?}");
                assert!(a.ed.selection.is_empty(), "{at}: Ctrl+A in the editor selected the model");
                assert!(!a.ed.tool_armed(), "{at}: letters typed in the editor started a tool");
                crate::family_editor::with(|s| *s = Default::default());
                for _ in 0..3 {
                    step(&mut a, &ctx, &mut th, screen, vec![]);
                }
                step(&mut a, &ctx, &mut th, screen, typed());
                assert!(!a.ed.selection.is_empty() || a.ed.tool_armed(), "{at}: the keys work again without the window");
            }
        }
    });
}

/// The description on the Arabic start card is broken into lines before it is ordered for the
/// screen: its first words stand in the first line.
#[test]
fn the_arabic_start_card_reads_from_its_first_line() {
    on_big_stack(|| {
        isolate();
        for screen in SEEN_ON {
            let mut a: EditorApp = app_in(Lang::Ar);
            let (ctx, mut th) = driven_ctx();
            assert!(a.run("ui.start"));
            let mut p = Probe::default();
            for _ in 0..4 {
                p = step(&mut a, &ctx, &mut th, screen, vec![]);
            }
            let text = a.sh.cat.t("start.ai.sub");
            let mut words = text.split(' ').map(|w| ddc_ui::rtl::display_for(w, true).into_owned());
            let first = words.next().unwrap();
            let last = words.last().unwrap();
            let l = p.lines.iter().find(|l| l.text.contains(&first) && l.text.contains(&last));
            let l = l.unwrap_or_else(|| panic!("{screen:?}: {text:?} is not drawn: {:?}", p.text));
            let rows: Vec<&str> = l.text.split('\n').collect();
            assert_eq!(rows.len(), l.rows, "{screen:?}: lines broken after the text was ordered: {rows:?}");
            assert!(rows[0].contains(&first) && rows[rows.len() - 1].contains(&last), "{screen:?}: {rows:?}");
        }
    });
}

/// With a sheet open and nothing selected, Properties is about the sheet, not about the plan of
/// the level that was open before it.
#[test]
fn properties_follow_the_open_sheet() {
    on_big_stack(|| {
        isolate();
        for screen in SEEN_ON {
            let mut a: EditorApp = app_in(Lang::En);
            let (ctx, mut th) = driven_ctx();
            crate::layout_contract::select_room_walls(&mut a);
            a.ed.selection.clear();
            let id = a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-9", "Plans")).unwrap();
            a.ed.reload().unwrap();
            let title = |name: &str| a.sh.cat.tf("view_props.title", &[("name", name)]).to_lowercase();
            let sheet = title("A-9 Plans");
            let plan = title(&a.sh.cat.tf("view_gfx.view.plan", &[("name", &a.ed.level_name())]));
            let mut seen = |a: &mut EditorApp| {
                let mut p = Probe::default();
                for _ in 0..4 {
                    p = step(a, &ctx, &mut th, screen, vec![]);
                }
                p.text.iter().map(|t| t.to_lowercase()).collect::<Vec<_>>()
            };
            let before = seen(&mut a);
            assert!(before.contains(&plan), "{screen:?}: the plan's settings show on the plan: {before:?}");
            crate::sheet_view::open(id);
            let on_sheet = seen(&mut a);
            crate::sheet_view::deactivate();
            assert!(on_sheet.contains(&sheet) && !on_sheet.contains(&plan), "{screen:?}: {on_sheet:?}");
        }
    });
}

/// The toposolid tool panel as drawn stays over the Properties dock and cuts no text.
#[test]
fn qa_topo_tool_panel_stays_over_the_properties_dock() {
    use crate::topo::Tool;
    isolate();
    let mut bad = vec![];
    for lang in [Lang::En, Lang::De, Lang::Ru] {
        for screen in [(1400.0, 900.0), (1600.0, 1000.0), (1920.0, 1080.0)] {
            for tool in [Tool::Points, Tool::Region, Tool::Pad] {
                let mut app: EditorApp = app_in(lang);
                let (ctx, mut th) = driven_ctx();
                let mut idle = step(&mut app, &ctx, &mut th, screen, vec![]);
                for _ in 0..2 {
                    idle = step(&mut app, &ctx, &mut th, screen, vec![]);
                }
                app.ed.topo.tool = Some(tool);
                let mut p = step(&mut app, &ctx, &mut th, screen, vec![]);
                for _ in 0..3 {
                    p = step(&mut app, &ctx, &mut th, screen, vec![]);
                }
                let id = egui::Id::new(("ddc.dialog", "topo_tool"));
                let tag = format!("{lang:?} {screen:?} {tool:?}");
                let Some(r) = ctx.memory(|m| m.area_rect(id)) else {
                    bad.push(format!("{tag}: no panel"));
                    continue;
                };
                let view = app.chrome.fold.canvas.expect("the view area was drawn");
                if r.left() < view.right() - 30.5 || r.right() > screen.0 + 0.5 {
                    bad.push(format!("{tag}: panel {r:?} beside view {view:?}"));
                }
                let cut: Vec<_> = p.elided.iter().filter(|t| !idle.elided.contains(t)).collect();
                if !cut.is_empty() {
                    bad.push(format!("{tag}: cut {cut:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
