// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Console of the release build on Windows. The program is a window program there, so a start
//! from the desktop opens no console; a start with flags from a terminal writes to that terminal.
//! Redirected output (a file, a pipe) is never touched.

/// Flags that only set how the window opens.
const DISPLAY: [&str; 2] = ["--safe-graphics", "--layout"];

/// Whether the arguments ask for command line work: any flag but the display ones. A bare start
/// or a file to open is the window: closing the terminal it came from must not close it.
pub fn wanted(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| a.starts_with('-') && !DISPLAY.contains(&a.as_str()))
}

/// Connects the standard streams that lead nowhere to the terminal of the parent process.
/// Nothing happens without a parent terminal, and in a build that has its own console.
pub fn attach(args: &[String]) {
    if wanted(args) {
        imp::attach();
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn attach() {}
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::io::IntoRawHandle;

    // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE and the console device of each
    const STREAMS: [(u32, &str); 3] = [(-10i32 as u32, "CONIN$"), (-11i32 as u32, "CONOUT$"), (-12i32 as u32, "CONOUT$")];

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn SetStdHandle(which: u32, h: *mut c_void) -> i32;
        fn GetFileType(h: *mut c_void) -> u32;
    }

    /// A handle to a file, a pipe or a device.
    pub(super) fn live(h: *mut c_void) -> bool {
        // SAFETY: GetFileType only looks the handle up and gives 0 (unknown) for a bad one.
        !h.is_null() && h as isize != -1 && unsafe { GetFileType(h) } != 0
    }

    pub fn attach() {
        // SAFETY: plain calls without pointers of ours. The handles are read before the attach,
        // which may replace them, and put back after it.
        unsafe {
            let before = STREAMS.map(|(which, _)| GetStdHandle(which));
            // ATTACH_PARENT_PROCESS; fails without a parent console or when there is one already
            if AttachConsole(u32::MAX) == 0 {
                return;
            }
            for ((which, device), old) in STREAMS.into_iter().zip(before) {
                if live(old) {
                    SetStdHandle(which, old);
                } else if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(device) {
                    // the stream keeps the handle until the process ends
                    SetStdHandle(which, f.into_raw_handle());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_a_start_with_flags_takes_the_terminal() {
        assert!(!wanted(&args(&["ddc-app.exe"])));
        assert!(!wanted(&args(&["ddc-app.exe", r"C:\work\house.ddc"])));
        assert!(!wanted(&args(&["--odd-program-name"])), "the program name is no flag");
        for a in [&["ddc-app", "--help"][..], &["ddc-app", "-h"], &["ddc-app", "--file", "a.ifc"], &["ddc-app", "--safe-graphics", "--file", "a.ifc"]] {
            assert!(wanted(&args(a)), "{a:?}");
        }
    }

    /// Attached, the editor would end with the terminal it was started from.
    #[test]
    fn display_flags_leave_the_editor_free_of_the_terminal() {
        for a in [&["ddc-app", "--safe-graphics"][..], &["ddc-app", "a.ddc", "--safe-graphics"], &["ddc-app", "--layout", "classic", "--safe-graphics"]] {
            assert!(!wanted(&args(a)), "{a:?}");
        }
    }

    #[test]
    fn the_release_program_opens_no_console_window_and_attaches_before_any_output() {
        let src = include_str!("main.rs");
        assert!(src.contains("#![cfg_attr(not(debug_assertions), windows_subsystem = \"windows\")]"));
        let main = &src[src.find("fn main()").unwrap()..];
        let at = main.find("ddc_app::console::attach(").expect("main attaches");
        for out in ["handle_cli(", "println!", "print!", "std::process::exit("] {
            assert!(at < main.find(out).unwrap(), "{out} comes before the attach");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_missing_stream_is_told_from_a_redirected_one() {
        use std::os::windows::io::AsRawHandle;
        assert!(!imp::live(std::ptr::null_mut()));
        assert!(!imp::live(-1isize as *mut _));
        let p = std::env::temp_dir().join(format!("ddc-console-{}.txt", std::process::id()));
        let f = std::fs::File::create(&p).unwrap();
        assert!(imp::live(f.as_raw_handle()), "output sent to a file stays there");
        drop(f);
        let _ = std::fs::remove_file(&p);
    }
}
