// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The person's name in the lock of a project on a shared folder: written only after they said
//! so, asked once in a quiet strip, changed or taken back in the settings.

use std::path::Path;

use ddc_ui::theme::{layout, space, stroke};
use ddc_ui::widgets::field::TextField;
use egui::{self, RichText};
use web_time::{Duration, Instant};

use crate::prefs::Prefs;
use crate::shell::EditorApp;
use crate::ui_kit as kit;

/// A share that refused the write is not asked again in every frame.
const RETRY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct State {
    /// The question is up; the text is its field.
    ask: Option<String>,
    retry_at: Option<Instant>,
}

/// The name colleagues may see; empty until the person said so.
pub(super) fn given(p: &Prefs) -> String {
    if p.lock_name_show == Some(true) {
        p.lock_name.trim().to_string()
    } else {
        String::new()
    }
}

/// The answer of the strip or of the settings; an empty name is filled with the account's.
pub(crate) fn choose(p: &mut Prefs, show: bool) {
    p.lock_name_show = Some(show);
    if show && p.lock_name.trim().is_empty() {
        p.lock_name = crate::collab::versions_win::author();
    }
}

/// After an open or a save: asks once, for a project somebody else could want to open.
pub(super) fn consider(a: &mut EditorApp) {
    let p = &a.ed.project;
    let ask = a.prefs.lock_name_show.is_none() && !p.read_only() && p.path().is_some_and(on_shared_folder);
    if !ask {
        a.project_ui.lock_name.ask = None;
    } else if a.project_ui.lock_name.ask.is_none() {
        a.project_ui.lock_name.ask = Some(crate::collab::versions_win::author());
    }
}

pub(super) fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    strip(a, ctx);
    // a name being typed goes out once, finished; taking it back never waits
    let name = given(&a.prefs);
    if name.is_empty() || !ctx.wants_keyboard_input() {
        apply(a, &name);
    }
}

fn apply(a: &mut EditorApp, name: &str) {
    let st = &mut a.project_ui.lock_name;
    if st.retry_at.is_some_and(|t| Instant::now() < t) {
        return;
    }
    let done = a.ed.project.name_person(name);
    st.retry_at = (!done).then(|| Instant::now() + RETRY);
}

fn answer(a: &mut EditorApp, name: String, show: bool) {
    if show {
        a.prefs.lock_name = name.trim().to_string();
    }
    choose(&mut a.prefs, show);
    a.prefs.save();
    a.project_ui.lock_name.ask = None;
}

fn strip(a: &mut EditorApp, ctx: &egui::Context) {
    // answered in the settings meanwhile, or another project is open
    if a.prefs.lock_name_show.is_some() || a.ed.project.path().is_none() {
        a.project_ui.lock_name.ask = None;
    }
    // one strip at a time, and none under a question that blocks
    if a.autosave.banner.is_some() || a.project_ui.modal() {
        return;
    }
    let Some(mut name) = a.project_ui.lock_name.ask.take() else {
        return;
    };
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let s = th.sem();
    let canvas = a.chrome.fold.canvas;
    let bar = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("layout.v3d_bar"))).filter(|_| a.view3d);
    let mut top = crate::source_watch::strip_anchor(canvas, bar);
    if !a.src.watch.items.is_empty() {
        let other = ctx.memory(|m| m.area_rect(egui::Id::new("src_watch_strip")));
        top = other.map_or(top, |r| r.bottom().max(top) + space::SM);
    }
    let cx = canvas.map_or_else(|| ctx.screen_rect().center().x, |r| r.center().x);
    let mut said = None;
    egui::Area::new(egui::Id::new("lock_name_strip"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(egui::pos2(cx, top))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(s.bg_elevated)
                .stroke(egui::Stroke::new(stroke::HAIRLINE, s.border_subtle))
                .corner_radius(th.radius("lg"))
                .inner_margin(egui::Margin::symmetric(space::MD as i8, space::SM as i8))
                .show(ui, |ui| {
                    ui.set_width(layout::DIALOG_FORM);
                    ui.label(c.t("lock_name.ask"));
                    ui.label(RichText::new(c.t("lock_name.note")).color(th.c("text.secondary")));
                    ui.horizontal_wrapped(|ui| {
                        let id = egui::Id::new("lock_name.field");
                        TextField::new(&mut name)
                            .id(id)
                            .labelled_by(id.with("lbl"), &c.t("lock_name.field"))
                            .width(layout::DIALOG_FORM / 3.0)
                            .show(ui, th);
                        let ready = !name.trim().is_empty();
                        let show = crate::off_why::gate(ui, ready, "name", |ui| kit::secondary_button(ui, c.t("lock_name.show")));
                        if show.inner.clicked() {
                            said = Some(true);
                        }
                        if kit::secondary_button(ui, c.t("lock_name.hide")).clicked() {
                            said = Some(false);
                        }
                    });
                });
        });
    match said {
        Some(show) => answer(a, name, show),
        None => a.project_ui.lock_name.ask = Some(name),
    }
}

/// The folder of `path` lies on another computer. A folder a program keeps in step between
/// computers looks like any other here: there the settings are the way.
fn on_shared_folder(path: &Path) -> bool {
    #[cfg(test)]
    if let Some(shared) = SHARED.with(std::cell::Cell::get) {
        return shared;
    }
    remote(path)
}

#[cfg(test)]
thread_local! {
    static SHARED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(windows)]
fn remote(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    const DRIVE_REMOTE: u32 = 4;
    let Ok(full) = std::path::absolute(path) else {
        return false;
    };
    let Some(Component::Prefix(p)) = full.components().next() else {
        return false;
    };
    match p.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
            let root = [u16::from(d), u16::from(b':'), u16::from(b'\\'), 0];
            // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
            let kind = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
            kind == DRIVE_REMOTE
        }
        _ => false,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn remote(path: &Path) -> bool {
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let list = mounts.lines().filter_map(|l| {
        let mut w = l.split(' ');
        let (_, at, kind) = (w.next()?, w.next()?, w.next()?);
        Some((at.replace("\\040", " "), kind.to_string()))
    });
    std::path::absolute(path).is_ok_and(|p| remote_in(list, &p))
}

#[cfg(target_os = "macos")]
fn remote(path: &Path) -> bool {
    let out = std::process::Command::new("mount").output();
    let mounts = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    // "//anna@server/projects on /Volumes/projects (smbfs, nodev, nosuid)"
    let list = mounts.lines().filter_map(|l| {
        let (head, options) = l.rsplit_once(" (")?;
        let (_, at) = head.split_once(" on ")?;
        let kind = options.split([',', ')']).next()?;
        Some((at.to_string(), kind.to_string()))
    });
    std::path::absolute(path).is_ok_and(|p| remote_in(list, &p))
}

#[cfg(not(any(windows, unix)))]
fn remote(_: &Path) -> bool {
    false
}

/// The innermost mount that holds `path` is of a kind that comes from another computer.
#[cfg(any(unix, test))]
fn remote_in(mounts: impl Iterator<Item = (String, String)>, path: &Path) -> bool {
    const KINDS: [&str; 10] =
        ["nfs", "nfs4", "cifs", "smb3", "smbfs", "afpfs", "webdav", "davfs", "fuse.sshfs", "fuse.davfs2"];
    let holds = mounts.filter(|(at, _)| path.starts_with(at));
    holds.max_by_key(|(at, _)| at.len()).is_some_and(|(_, kind)| KINDS.contains(&kind.as_str()))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, wait_for_job};
    use super::super::{start_open, start_save};
    use super::*;

    fn lock_lines(p: &Path) -> Vec<String> {
        let t = std::fs::read_to_string(format!("{}.lock.host", p.display())).unwrap();
        t.lines().map(str::to_string).collect()
    }

    fn draw(a: &mut EditorApp) {
        let ctx = ddc_ui::theme::headless_ctx();
        let _ = ctx.run(egui::RawInput::default(), |ctx| frame(a, ctx));
    }

    /// Nothing before the answer, nothing after "Don't show", gone again once switched off.
    #[test]
    fn the_name_is_in_the_lock_only_while_the_person_wants_it() {
        let (mut a, d) = app("lockname");
        let p = d.join("house.ddc");
        a.prefs.lock_name_show = None;
        SHARED.with(|s| s.set(Some(true)));
        assert!(start_save(&mut a, Some(p.clone())));
        wait_for_job(&mut a);
        draw(&mut a);
        assert!(a.project_ui.lock_name.ask.is_some(), "asked");
        assert!(!a.project_ui.modal(), "and nothing is blocked");
        assert_eq!(lock_lines(&p).len(), 3, "no name before the answer");
        assert!(!a.prefs.text().contains("lock_name"));

        answer(&mut a, "Anna".into(), false);
        draw(&mut a);
        assert!(a.project_ui.lock_name.ask.is_none());
        assert_eq!(lock_lines(&p).len(), 3, "no name after the refusal");
        assert!(!a.prefs.text().contains("Anna"));
        start_open(&mut a, p.clone(), false);
        wait_for_job(&mut a);
        draw(&mut a);
        assert!(a.project_ui.lock_name.ask.is_none(), "not asked again");
        assert_eq!(lock_lines(&p).len(), 3);

        a.prefs.lock_name = "Anna".into();
        choose(&mut a.prefs, true);
        draw(&mut a);
        assert_eq!(lock_lines(&p)[3], "Anna");
        choose(&mut a.prefs, false);
        draw(&mut a);
        assert_eq!(lock_lines(&p).len(), 3, "gone from the lock of the open project");
        SHARED.with(|s| s.set(None));
        drop(a);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_folder_of_this_computer_asks_nothing() {
        let (mut a, d) = app("locknamelocal");
        a.prefs.lock_name_show = None;
        SHARED.with(|s| s.set(Some(false)));
        assert!(start_save(&mut a, Some(d.join("house.ddc"))));
        wait_for_job(&mut a);
        draw(&mut a);
        assert!(a.project_ui.lock_name.ask.is_none());
        SHARED.with(|s| s.set(None));
        drop(a);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_innermost_mount_decides() {
        let list = || [("/", "ext4"), ("/mnt/team", "cifs"), ("/mnt/team/disk", "ext4")];
        let at = |p: &str| remote_in(list().into_iter().map(|(a, k)| (a.into(), k.into())), Path::new(p));
        assert!(at("/mnt/team/house.ddc"));
        assert!(!at("/mnt/team/disk/house.ddc") && !at("/mnt/teams/house.ddc") && !at("/home/house.ddc"));
    }
}
