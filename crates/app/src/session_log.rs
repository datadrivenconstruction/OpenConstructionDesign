// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Session journal: `<data dir>/logs/session-YYYY-MM-DD.log` (UTC dates), appended by every run of
//! that day; the newest `KEEP` day files stay. Lines: `HH:MM:SS.mmmZ [pid] event: text`.
//! A run keeps `session-<pid>.open` until its exit line, so the next start can tell a run that
//! was terminated from outside (Stop-Process, taskkill /F, out-of-memory abort, power loss).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Day files kept by the rotation.
pub const KEEP: usize = 14;
/// `startup.log` is moved to `startup.1.log` beyond this size instead of being cut at each start.
pub const STARTUP_MAX: u64 = 256 * 1024;

const PREFIX: &str = "session-";
const MARK_EXT: &str = ".open";

struct Journal {
    dir: PathBuf,
    pid: u32,
}

static LOG: Mutex<Option<Journal>> = Mutex::new(None);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// `YYYY-MM-DD` of Unix milliseconds, UTC.
pub fn day_of(ms: i64) -> String {
    let (y, m, d, ..) = crate::ai::ui::logic::civil_utc(ms.div_euclid(1000));
    format!("{y:04}-{m:02}-{d:02}")
}

fn clock_of(ms: i64) -> String {
    let (.., h, mi) = crate::ai::ui::logic::civil_utc(ms.div_euclid(1000));
    let s = ms.div_euclid(1000).rem_euclid(60);
    format!("{h:02}:{mi:02}:{s:02}.{:03}Z", ms.rem_euclid(1000))
}

pub fn file_for(dir: &Path, ms: i64) -> PathBuf {
    dir.join(format!("{PREFIX}{}.log", day_of(ms)))
}

fn mark_for(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("{PREFIX}{pid}{MARK_EXT}"))
}

fn line(pid: u32, ms: i64, event: &str, text: &str) -> String {
    // one event, one line: a file name or an error text never splits the journal
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    format!("{} [{pid}] {event}: {text}\n", clock_of(ms))
}

fn append(dir: &Path, pid: u32, ms: i64, event: &str, text: &str) {
    let f = fs::OpenOptions::new().create(true).append(true).open(file_for(dir, ms));
    if let Ok(mut f) = f {
        let _ = f.write_all(line(pid, ms, event, text).as_bytes());
    }
}

/// Day files beyond the newest `keep` are removed; other files in the folder are left alone.
pub fn rotate(dir: &Path, keep: usize) {
    // WITHOUT: no rotation
    if keep > 0 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut days: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(PREFIX) && n.ends_with(".log") && n.len() == PREFIX.len() + 14)
        .collect();
    days.sort();
    let n = days.len().saturating_sub(keep);
    for old in &days[..n] {
        let _ = fs::remove_file(dir.join(old));
    }
}

/// Runs whose marker is left while their process is gone: `(pid, marker text)`.
pub fn orphans(dir: &Path, own: u32, alive: &dyn Fn(u32) -> bool) -> Vec<(u32, String)> {
    // WITHOUT: a killed run is not noticed
    if own > 0 {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(u32, String)> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            let pid: u32 = n.strip_prefix(PREFIX)?.strip_suffix(MARK_EXT)?.parse().ok()?;
            (pid != own && !alive(pid)).then(|| (pid, fs::read_to_string(e.path()).unwrap_or_default()))
        })
        .collect();
    out.sort();
    out
}

/// What the journal says about a run that left no exit line.
pub fn orphan_text(pid: u32, mark: &str) -> String {
    let mark = mark.trim().replace('\n', "; ");
    format!(
        "run {pid} ({mark}) ended without an exit line: terminated from outside \
         (Stop-Process, taskkill /F, Task Manager), aborted (out of memory) or power loss"
    )
}

/// Starts the journal of this run in `dir`: rotation, reports of earlier runs that left no exit
/// line, then the start line. Returns the journal file.
pub fn start_at(dir: &Path, pid: u32, head: &str, alive: &dyn Fn(u32) -> bool) -> Option<PathBuf> {
    fs::create_dir_all(dir).ok()?;
    let ms = now_ms();
    for (old, mark) in orphans(dir, pid, alive) {
        append(dir, pid, ms, "previous", &orphan_text(old, &mark));
        let _ = fs::remove_file(mark_for(dir, old));
    }
    let _ = fs::write(mark_for(dir, pid), format!("started {} {}", day_of(ms), clock_of(ms)));
    append(dir, pid, ms, "start", head);
    rotate(dir, KEEP);
    if let Ok(mut g) = LOG.lock() {
        *g = Some(Journal { dir: dir.to_path_buf(), pid });
    }
    Some(file_for(dir, ms))
}

/// The journal of the interactive window in `<data dir>/logs`.
pub fn start(args: &[String]) -> Option<PathBuf> {
    let dir = crate::gfx::data_dir()?.join("logs");
    let commit = option_env!("DDC_BUILD_COMMIT").unwrap_or("dev");
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let head = format!(
        "{} {} build {commit}, {} {}, exe {exe}, args {}",
        crate::brand::PRODUCT,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        args.iter().skip(1).count()
    );
    start_at(&dir, std::process::id(), &head, &process_alive)
}

/// One event line; nothing happens before `start` (tests, the command line tool).
pub fn note(event: &str, text: &str) {
    let Ok(g) = LOG.lock() else { return };
    if let Some(j) = g.as_ref() {
        append(&j.dir, j.pid, now_ms(), event, text);
    }
}

/// From the panic hook: a panic inside `note` must not wait for its own lock.
pub fn note_nowait(event: &str, text: &str) {
    if let Ok(g) = LOG.try_lock() {
        if let Some(j) = g.as_ref() {
            append(&j.dir, j.pid, now_ms(), event, text);
        }
    }
}

/// The exit line; the run's marker goes, so the next start does not report it.
pub fn exit(reason: &str) {
    let Ok(mut g) = LOG.lock() else { return };
    if let Some(j) = g.take() {
        append(&j.dir, j.pid, now_ms(), "exit", reason);
        let _ = fs::remove_file(mark_for(&j.dir, j.pid));
    }
}

/// Why the window is asked to close, from the window messages seen before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseCause {
    /// Close button, Alt+F4, taskbar or system menu: a WM_SYSCOMMAND SC_CLOSE came first.
    User,
    /// A bare WM_CLOSE: another program (CloseMainWindow, taskkill without /F, a launcher).
    Message { sent: bool },
    /// The session ends or the Restart Manager (installers) asks the app to close.
    EndSession { flags: u32 },
}

pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const SC_CLOSE: usize = 0xF060;
pub const ENDSESSION_CLOSEAPP: u32 = 0x1;
pub const ENDSESSION_CRITICAL: u32 = 0x4000_0000;
pub const ENDSESSION_LOGOFF: u32 = 0x8000_0000;

/// Window messages in, close causes out.
#[derive(Default)]
pub struct CloseWatch {
    sys_close: bool,
}

impl CloseWatch {
    /// `sent`: the message came by SendMessage from another thread (InSendMessageEx).
    pub fn on_message(&mut self, msg: u32, wparam: usize, lparam: isize, sent: bool) -> Option<CloseCause> {
        // WITHOUT: no window-message watch
        if msg > 0 {
            return None;
        }
        match msg {
            WM_SYSCOMMAND if wparam & 0xFFF0 == SC_CLOSE => {
                self.sys_close = true;
                None
            }
            WM_CLOSE => Some(if std::mem::take(&mut self.sys_close) {
                CloseCause::User
            } else {
                CloseCause::Message { sent }
            }),
            WM_QUERYENDSESSION => Some(CloseCause::EndSession { flags: lparam as u32 }),
            WM_ENDSESSION if wparam != 0 => Some(CloseCause::EndSession { flags: lparam as u32 }),
            _ => None,
        }
    }
}

/// The journal text of a close cause; `fg` is the foreground process at that moment.
pub fn cause_text(c: &CloseCause, fg: Option<(u32, String)>) -> String {
    let fg = fg.map_or_else(|| "unknown".to_owned(), |(pid, name)| format!("{name} (pid {pid})"));
    match c {
        CloseCause::User => "WM_CLOSE after SC_CLOSE: close button, Alt+F4, taskbar or system menu".into(),
        CloseCause::Message { sent } => format!(
            "WM_CLOSE without a user gesture ({}) from another program, e.g. CloseMainWindow or \
             taskkill without /F; foreground process: {fg}",
            if *sent { "sent from another thread" } else { "posted" }
        ),
        CloseCause::EndSession { flags } => {
            let why = if flags & ENDSESSION_CLOSEAPP != 0 {
                "Restart Manager asks to close the app (an installer or updater replaces files in use)"
            } else if flags & ENDSESSION_LOGOFF != 0 {
                "user logs off"
            } else {
                "Windows shuts down or restarts"
            };
            let crit = if flags & ENDSESSION_CRITICAL != 0 { ", forced" } else { "" };
            format!("end of session: {why}{crit} (flags {flags:#x}); foreground process: {fg}")
        }
    }
}

/// Startup log of this run: appended, so earlier runs stay readable; one older copy is kept.
pub fn open_startup(path: &Path) -> Option<fs::File> {
    fs::create_dir_all(path.parent()?).ok()?;
    if fs::metadata(path).is_ok_and(|m| m.len() > STARTUP_MAX) {
        let _ = fs::rename(path, path.with_extension("1.log"));
    }
    // WITHOUT: cut at each start, as before
    let mut f = fs::OpenOptions::new().create(true).write(true).truncate(true).open(path).ok()?;
    let ms = now_ms();
    let _ = writeln!(f, "--- {} {} pid {}", day_of(ms), clock_of(ms), std::process::id());
    Some(f)
}

#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(h: *mut c_void, code: *mut u32) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
    }
    const QUERY_LIMITED: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    let h = unsafe { OpenProcess(QUERY_LIMITED, 0, pid) };
    if h.is_null() {
        return false;
    }
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(h, &mut code) } != 0;
    unsafe { CloseHandle(h) };
    ok && code == STILL_ACTIVE
}

#[cfg(not(windows))]
pub fn process_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Window-message watch on the main window (Windows): every close request is journalled with
/// its cause before the app decides whether to close.
#[cfg(all(windows, feature = "gui"))]
pub mod watch {
    use super::{cause_text, note, CloseWatch};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    type Hwnd = *mut c_void;
    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(tid: u32, f: extern "system" fn(Hwnd, isize) -> i32, l: isize) -> i32;
        fn GetClassNameW(h: Hwnd, buf: *mut u16, n: i32) -> i32;
        fn GetWindow(h: Hwnd, cmd: u32) -> Hwnd;
        fn GetForegroundWindow() -> Hwnd;
        fn GetWindowThreadProcessId(h: Hwnd, pid: *mut u32) -> u32;
        fn InSendMessageEx(reserved: *mut c_void) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn QueryFullProcessImageNameW(h: *mut c_void, flags: u32, buf: *mut u16, n: *mut u32) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
    }
    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(h: Hwnd, f: SubProc, id: usize, data: usize) -> i32;
        fn DefSubclassProc(h: Hwnd, msg: u32, w: usize, l: isize) -> isize;
    }
    type SubProc = extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;

    static DONE: AtomicBool = AtomicBool::new(false);
    static WATCH: Mutex<CloseWatch> = Mutex::new(CloseWatch { sys_close: false });

    fn foreground() -> Option<(u32, String)> {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
        if pid == 0 {
            return None;
        }
        let h = unsafe { OpenProcess(0x1000, 0, pid) };
        let mut name = String::from("?");
        if !h.is_null() {
            let mut buf = [0u16; 520];
            let mut n = buf.len() as u32;
            if unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) } != 0 {
                name = String::from_utf16_lossy(&buf[..n as usize]);
            }
            unsafe { CloseHandle(h) };
        }
        Some((pid, name))
    }

    extern "system" fn proc_(h: Hwnd, msg: u32, w: usize, l: isize, _: usize, _: usize) -> isize {
        use super::{WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION, WM_SYSCOMMAND};
        if !matches!(msg, WM_CLOSE | WM_QUERYENDSESSION | WM_ENDSESSION | WM_SYSCOMMAND) {
            return unsafe { DefSubclassProc(h, msg, w, l) };
        }
        // ISMEX_SEND: sent by another thread; a posted WM_CLOSE (CloseMainWindow) is not
        let sent = unsafe { InSendMessageEx(std::ptr::null_mut()) } & 1 != 0;
        let cause = WATCH.lock().ok().and_then(|mut w2| w2.on_message(msg, w, l, sent));
        if let Some(c) = cause {
            note("close-request", &cause_text(&c, foreground()));
        }
        unsafe { DefSubclassProc(h, msg, w, l) }
    }

    extern "system" fn pick(h: Hwnd, out: isize) -> i32 {
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) };
        // winit's class; owned windows (tool tips, IME) are not the main window
        if String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "Window Class"
            && unsafe { GetWindow(h, 4) }.is_null()
        {
            unsafe { *(out as *mut Hwnd) = h };
            return 0;
        }
        1
    }

    /// Called from the UI thread on each early frame until the main window is found.
    pub fn install() {
        if DONE.load(Ordering::Relaxed) {
            return;
        }
        let mut found: Hwnd = std::ptr::null_mut();
        unsafe { EnumThreadWindows(GetCurrentThreadId(), pick, &mut found as *mut Hwnd as isize) };
        if !found.is_null() && unsafe { SetWindowSubclass(found, proc_, 0xDDC, 0) } != 0 {
            DONE.store(true, Ordering::Relaxed);
            note("watch", "window messages watched (close, end of session)");
        }
    }
}

#[cfg(not(all(windows, feature = "gui")))]
pub mod watch {
    pub fn install() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc_sesslog_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn session_log_rotation_keeps_the_newest_days_only() {
        let d = tmp("rot");
        for day in 1..=20 {
            fs::write(d.join(format!("session-2026-11-{day:02}.log")), "x").unwrap();
        }
        fs::write(d.join("startup.log"), "keep").unwrap();
        fs::write(d.join("session-77.open"), "keep").unwrap();
        rotate(&d, KEEP);
        let mut left: Vec<String> =
            fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left.len(), KEEP + 2, "{left:?}");
        assert_eq!(left[0], "session-2026-11-07.log");
        assert!(left.contains(&"startup.log".to_owned()) && left.contains(&"session-77.open".to_owned()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn session_log_day_and_clock_are_utc() {
        // 2026-12-09 08:38:05.123 UTC
        let ms = 1_796_805_485_123;
        assert_eq!(day_of(ms), "2026-12-09");
        assert_eq!(clock_of(ms), "08:38:05.123Z");
        assert_eq!(line(7, ms, "open", "a\nb.ddc"), "08:38:05.123Z [7] open: a b.ddc\n");
    }

    #[test]
    fn session_log_stop_process_and_close_main_window_leave_different_records() {
        let d = tmp("kill");
        // run 1: killed (Stop-Process): start line, marker, no exit line
        start_at(&d, 101, "v1", &|_| false).unwrap();
        // run 2 starts after run 1 is gone: the journal names the lost run
        start_at(&d, 102, "v1", &|_| false).unwrap();
        // run 2: CloseMainWindow posts a bare WM_CLOSE, then the window closes normally
        let mut w = CloseWatch::default();
        let c = w.on_message(WM_CLOSE, 0, 0, false).unwrap();
        note("close-request", &cause_text(&c, Some((555, "C:/x/erp-setup.exe".into()))));
        exit("window closed");
        let text = fs::read_to_string(file_for(&d, now_ms())).unwrap();
        let has = |s: &str| text.lines().any(|l| l.contains(s));
        assert!(has("[102] previous: run 101 (started"), "{text}");
        assert!(has("ended without an exit line: terminated from outside (Stop-Process"), "{text}");
        assert!(has("[102] close-request: WM_CLOSE without a user gesture (posted)"), "{text}");
        assert!(has("foreground process: C:/x/erp-setup.exe (pid 555)"), "{text}");
        assert!(has("[102] exit: window closed"), "{text}");
        assert!(!mark_for(&d, 101).exists() && !mark_for(&d, 102).exists());
        // a run that is still alive is no orphan
        let _ = fs::write(mark_for(&d, 103), "started");
        assert!(orphans(&d, 104, &|p| p == 103).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn session_log_close_causes_tell_user_window_message_and_installer() {
        let mut w = CloseWatch::default();
        assert_eq!(w.on_message(WM_SYSCOMMAND, SC_CLOSE | 0x2, 0, false), None);
        assert_eq!(w.on_message(WM_CLOSE, 0, 0, false), Some(CloseCause::User));
        // the gesture is used up: a later bare WM_CLOSE is foreign again
        assert_eq!(w.on_message(WM_CLOSE, 0, 0, true), Some(CloseCause::Message { sent: true }));
        let rm = w.on_message(WM_QUERYENDSESSION, 0, ENDSESSION_CLOSEAPP as isize, true).unwrap();
        assert!(cause_text(&rm, None).contains("Restart Manager"));
        let off = w.on_message(WM_ENDSESSION, 1, ENDSESSION_LOGOFF as u32 as isize, true).unwrap();
        assert!(cause_text(&off, None).contains("logs off"));
        assert_eq!(w.on_message(WM_ENDSESSION, 0, 0, true), None, "end of session cancelled");
    }

    #[test]
    fn startup_log_is_appended_not_overwritten() {
        let d = tmp("startup");
        let p = d.join("startup.log");
        writeln!(open_startup(&p).unwrap(), "run one").unwrap();
        writeln!(open_startup(&p).unwrap(), "run two").unwrap();
        let t = fs::read_to_string(&p).unwrap();
        assert!(t.contains("run one") && t.contains("run two"), "{t}");
        assert_eq!(t.matches("--- ").count(), 2);
        // a large log moves aside once, nothing is lost silently
        fs::write(&p, vec![b'x'; STARTUP_MAX as usize + 1]).unwrap();
        writeln!(open_startup(&p).unwrap(), "run three").unwrap();
        assert!(d.join("startup.1.log").exists());
        assert!(fs::read_to_string(&p).unwrap().contains("run three"));
        let _ = fs::remove_dir_all(&d);
    }
}
