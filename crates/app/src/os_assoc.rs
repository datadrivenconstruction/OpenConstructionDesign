// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! File associations for the current user (no admin rights): `.ddc` is claimed, the other formats
//! are listed under "Open with", and IFC, RVT and RFA become the default only when asked.
//! Nothing here runs by itself: it is a user action (Settings, an installer option, or
//! `ddc-app --register-files [--default-models]` / `--unregister-files` typed by hand).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Req {
    /// `true` registers, `false` removes what registering wrote.
    pub register: bool,
    /// Also make the editor the default program for IFC, RVT and RFA.
    pub default_models: bool,
}

const PROJECT_ID: &str = "DDC.Project";
const FILE_ID: &str = "DDC.File";
/// ERP link file (`.ddclink`): claimed only by a build with the link.
const LINK_ID: &str = "DDC.Link";
const CLASSES: &str = r"HKCU\Software\Classes";
/// Listed under "Open with" only.
const OPEN_WITH: [&str; 8] = ["ifc", "ifczip", "rvt", "rfa", "dwg", "dxf", "pdf", "xlsx"];
/// Become the default only on request.
const MODEL_DEFAULT: [&str; 4] = ["ifc", "ifczip", "rvt", "rfa"];

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn prog_id(id: &str, label: &str, exe: &str) -> Vec<Vec<String>> {
    let key = format!(r"{CLASSES}\{id}");
    let command = format!("\"{exe}\" \"%1\"");
    let icon = format!("\"{exe}\",0");
    vec![
        args(&["add", &key, "/ve", "/d", label, "/f"]),
        args(&[
            "add",
            &format!(r"{key}\DefaultIcon"),
            "/ve",
            "/d",
            &icon,
            "/f",
        ]),
        args(&[
            "add",
            &format!(r"{key}\shell\open\command"),
            "/ve",
            "/d",
            &command,
            "/f",
        ]),
    ]
}

/// The `reg` argument lists that register, in order.
pub fn register_plan(exe: &str, default_models: bool) -> Vec<Vec<String>> {
    let mut v = prog_id(PROJECT_ID, "OpenConstructionDesign project", exe);
    v.extend(prog_id(FILE_ID, crate::brand::PRODUCT, exe));
    v.push(args(&[
        "add",
        &format!(r"{CLASSES}\.ddc"),
        "/ve",
        "/d",
        PROJECT_ID,
        "/f",
    ]));
    if cfg!(feature = "link") {
        v.extend(prog_id(LINK_ID, "OpenConstructionDesign ERP link", exe));
        v.push(args(&["add", &format!(r"{CLASSES}\.ddclink"), "/ve", "/d", LINK_ID, "/f"]));
    }
    for e in OPEN_WITH {
        let key = format!(r"{CLASSES}\.{e}\OpenWithProgids");
        v.push(args(&["add", &key, "/v", FILE_ID, "/t", "REG_NONE", "/f"]));
    }
    if default_models {
        for e in MODEL_DEFAULT {
            v.push(args(&[
                "add",
                &format!(r"{CLASSES}\.{e}"),
                "/ve",
                "/d",
                FILE_ID,
                "/f",
            ]));
        }
    }
    v
}

/// The `reg` argument lists that remove it. A default is removed only when it is still ours:
/// the caller runs `owns_default` queries first.
pub fn remove_plan(owned_defaults: &[&str]) -> Vec<Vec<String>> {
    let mut v = vec![
        args(&["delete", &format!(r"{CLASSES}\{PROJECT_ID}"), "/f"]),
        args(&["delete", &format!(r"{CLASSES}\{FILE_ID}"), "/f"]),
        args(&["delete", &format!(r"{CLASSES}\.ddc"), "/f"]),
    ];
    // a build with the link registered these; removing missing keys is a no-op
    v.push(args(&["delete", &format!(r"{CLASSES}\{LINK_ID}"), "/f"]));
    v.push(args(&["delete", &format!(r"{CLASSES}\.ddclink"), "/f"]));
    for e in OPEN_WITH {
        let key = format!(r"{CLASSES}\.{e}\OpenWithProgids");
        v.push(args(&["delete", &key, "/v", FILE_ID, "/f"]));
    }
    for e in owned_defaults {
        v.push(args(&["delete", &format!(r"{CLASSES}\.{e}"), "/ve", "/f"]));
    }
    v
}

/// One registry step of a plan, done through the registry API (no `reg.exe` is started).
#[derive(Debug, PartialEq, Eq)]
pub enum Op {
    /// The default value (`name: None`) or a named value; REG_SZ text or an empty REG_NONE.
    Set { key: String, name: Option<String>, data: Option<String> },
    /// The key and everything under it.
    DeleteKey { key: String },
    DeleteValue { key: String, name: Option<String> },
    /// Read the default value.
    Query { key: String },
}

/// Reads a `reg` argument list of the plans; `None` for any form the plans never make.
pub fn op_of(a: &[String]) -> Option<Op> {
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    let key = a.get(1)?.strip_prefix(r"HKCU\")?.to_string();
    match a.as_slice() {
        ["add", _, "/ve", "/d", d, "/f"] => Some(Op::Set { key, name: None, data: Some(d.to_string()) }),
        ["add", _, "/v", n, "/t", "REG_NONE", "/f"] if false => Some(Op::Set { key, name: Some(n.to_string()), data: None }),
        ["delete", _, "/f"] => Some(Op::DeleteKey { key }),
        ["delete", _, "/ve", "/f"] => Some(Op::DeleteValue { key, name: None }),
        ["delete", _, "/v", n, "/f"] => Some(Op::DeleteValue { key, name: Some(n.to_string()) }),
        ["query", _, "/ve"] => Some(Op::Query { key }),
        _ => None,
    }
}

#[cfg(windows)]
mod win {
    use super::{op_of, Op};

    #[link(name = "advapi32")]
    extern "system" {
        fn RegSetKeyValueW(key: isize, sub: *const u16, name: *const u16, kind: u32, data: *const u8, len: u32) -> i32;
        fn RegDeleteTreeW(key: isize, sub: *const u16) -> i32;
        fn RegDeleteKeyValueW(key: isize, sub: *const u16, name: *const u16) -> i32;
        fn RegGetValueW(
            key: isize,
            sub: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut u16,
            len: *mut u32,
        ) -> i32;
    }
    const HKCU: isize = 0x8000_0001u32 as i32 as isize;
    const REG_NONE: u32 = 0;
    const REG_SZ: u32 = 1;
    const RRF_RT_REG_SZ: u32 = 0x2;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn check(r: i32, what: &str) -> Result<(), String> {
        if r == 0 { Ok(()) } else { Err(format!("registry {what}: error {r}")) }
    }

    /// Runs one plan step; a query answers the default value.
    pub fn reg(a: &[String]) -> Result<String, String> {
        let op = op_of(a).ok_or_else(|| format!("unknown registry step: {}", a.join(" ")))?;
        let name_ptr = |n: &Option<Vec<u16>>| n.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        // SAFETY (all calls): NUL-terminated UTF-16 strings and buffers of the given byte length
        match op {
            Op::Set { key, name, data } => {
                let (sub, name) = (wide(&key), name.as_deref().map(wide));
                let r = match data {
                    Some(d) => {
                        let d = wide(&d);
                        unsafe { RegSetKeyValueW(HKCU, sub.as_ptr(), name_ptr(&name), REG_SZ, d.as_ptr().cast(), (d.len() * 2) as u32) }
                    }
                    None => unsafe { RegSetKeyValueW(HKCU, sub.as_ptr(), name_ptr(&name), REG_NONE, std::ptr::null(), 0) },
                };
                check(r, "write").map(|_| String::new())
            }
            Op::DeleteKey { key } => {
                let sub = wide(&key);
                check(unsafe { RegDeleteTreeW(HKCU, sub.as_ptr()) }, "delete").map(|_| String::new())
            }
            Op::DeleteValue { key, name } => {
                let (sub, name) = (wide(&key), name.as_deref().map(wide));
                check(unsafe { RegDeleteKeyValueW(HKCU, sub.as_ptr(), name_ptr(&name)) }, "delete").map(|_| String::new())
            }
            Op::Query { key } => {
                let (sub, empty) = (wide(&key), wide(""));
                let mut buf = vec![0u16; 1024];
                let mut len = (buf.len() * 2) as u32;
                let r = unsafe {
                    RegGetValueW(HKCU, sub.as_ptr(), empty.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr(), &mut len)
                };
                check(r, "read")?;
                let n = (len as usize / 2).min(buf.len());
                Ok(String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string())
            }
        }
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHChangeNotify(
            event: i32,
            flags: u32,
            a: *const core::ffi::c_void,
            b: *const core::ffi::c_void,
        );
    }

    /// Explorer re-reads associations.
    pub fn notify() {
        // SHCNE_ASSOCCHANGED, SHCNF_IDLIST
        unsafe { SHChangeNotify(0x0800_0000, 0, core::ptr::null(), core::ptr::null()) }
    }
}

/// Runs the request. Registering stops at the first failure; removing ignores missing keys.
#[cfg(windows)]
pub fn apply(req: &Req) -> Result<(), String> {
    if req.register {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe = exe.to_string_lossy().into_owned();
        for a in register_plan(&exe, req.default_models) {
            win::reg(&a)?;
        }
    } else {
        let mut owned = Vec::new();
        for e in MODEL_DEFAULT {
            let q = args(&["query", &format!(r"{CLASSES}\.{e}"), "/ve"]);
            if win::reg(&q).is_ok_and(|s| s.contains(FILE_ID)) {
                owned.push(e);
            }
        }
        for a in remove_plan(&owned) {
            let _ = win::reg(&a);
        }
    }
    win::notify();
    Ok(())
}

#[cfg(not(windows))]
pub fn apply(_: &Req) -> Result<(), String> {
    Err("file associations are set up for Windows only".into())
}

/// The ERP link already opens `.ddclink` with `exe`: `read` gives a default value under
/// `HKCU\Software\Classes` (key without the prefix).
pub fn link_matches(read: impl Fn(&str) -> Option<String>, exe: &str) -> bool {
    let command = format!("\"{exe}\" \"%1\"");
    read(".ddclink").as_deref() == Some(LINK_ID)
        && read(&format!(r"{LINK_ID}\shell\open\command")).is_some_and(|c| c.eq_ignore_ascii_case(&command))
}

/// The link registration of this exe is in place, read without starting any program.
#[cfg(windows)]
pub fn link_current() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let read = |key: &str| win::reg(&args(&["query", &format!(r"{CLASSES}\{key}"), "/ve"])).ok();
    link_matches(read, &exe.to_string_lossy())
}

#[cfg(not(windows))]
pub fn link_current() -> bool {
    false
}

/// `--register-files [--default-models]` and `--unregister-files`: the exit code, or `None` for
/// a normal start.
pub fn handle_cli(argv: &[String]) -> Option<i32> {
    let has = |f: &str| argv.iter().skip(1).any(|a| a == f);
    let register = has("--register-files");
    if !register && !has("--unregister-files") {
        return None;
    }
    let req = Req {
        register,
        default_models: register && has("--default-models"),
    };
    Some(match apply(&req) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Program Files\DDC\ddc-app.exe";

    fn text(plan: &[Vec<String>]) -> String {
        plan.iter()
            .map(|a| a.join(" "))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn registering_claims_ddc_and_lists_the_rest() {
        let t = text(&register_plan(EXE, false));
        assert!(t.contains(r"HKCU\Software\Classes\.ddc /ve /d DDC.Project"));
        assert!(t.contains(r"\shell\open\command /ve /d "));
        assert!(t.contains("\"C:\\Program Files\\DDC\\ddc-app.exe\" \"%1\""));
        for e in OPEN_WITH {
            assert!(
                t.contains(&format!(r".{e}\OpenWithProgids /v DDC.File")),
                "{e}"
            );
        }
    }

    #[test]
    fn other_defaults_only_when_asked() {
        let quiet = text(&register_plan(EXE, false));
        for e in MODEL_DEFAULT {
            assert!(!quiet.contains(&format!(r"Classes\.{e} /ve")), "{e}");
        }
        let asked = text(&register_plan(EXE, true));
        for e in MODEL_DEFAULT {
            assert!(
                asked.contains(&format!(r"Classes\.{e} /ve /d DDC.File")),
                "{e}"
            );
        }
        for e in ["pdf", "xlsx", "dwg", "dxf"] {
            assert!(
                !asked.contains(&format!(r"Classes\.{e} /ve")),
                "{e} is never claimed"
            );
        }
    }

    #[test]
    fn removing_touches_only_our_keys() {
        let t = text(&remove_plan(&["ifc"]));
        assert!(t.contains(r"delete HKCU\Software\Classes\DDC.Project /f"));
        assert!(t.contains(r"Classes\.ifc /ve /f"));
        assert!(
            !t.contains(r"Classes\.rvt /ve"),
            "a default that is not ours stays"
        );
        assert!(!t.contains(r"delete HKCU\Software\Classes\.pdf /f"));
    }

    #[test]
    fn ddclink_claimed_only_with_the_link() {
        let t = text(&register_plan(EXE, false));
        assert_eq!(t.contains(r"Classes\.ddclink /ve /d DDC.Link"), cfg!(feature = "link"));
        assert_eq!(t.contains(r"Classes\DDC.Link\shell\open\command"), cfg!(feature = "link"));
        let r = text(&remove_plan(&[]));
        assert!(r.contains(r"delete HKCU\Software\Classes\.ddclink /f"));
        assert!(r.contains(r"delete HKCU\Software\Classes\DDC.Link /f"));
    }

    #[test]
    fn a_link_already_pointing_at_this_exe_needs_no_rewrite() {
        let ok = |k: &str| match k {
            ".ddclink" => Some(LINK_ID.to_string()),
            r"DDC.Link\shell\open\command" => Some(format!("\"{EXE}\" \"%1\"")),
            _ => None,
        };
        assert!(link_matches(ok, EXE));
        assert!(!link_matches(ok, r"D:\new\ddc-app.exe"), "a moved exe is registered again");
        assert!(!link_matches(|_| None, EXE), "nothing registered yet");
    }

    #[test]
    fn every_step_of_both_plans_goes_through_the_registry_api() {
        let q = args(&["query", r"HKCU\Software\Classes\.ifc", "/ve"]);
        let plans = [register_plan(EXE, true), register_plan(EXE, false), remove_plan(&MODEL_DEFAULT)];
        for a in plans.iter().flatten().chain([&q]) {
            assert!(op_of(a).is_some(), "no API form for: {}", a.join(" "));
        }
        assert_eq!(
            op_of(&args(&["add", r"HKCU\Software\Classes\.ddc", "/ve", "/d", PROJECT_ID, "/f"])),
            Some(Op::Set { key: r"Software\Classes\.ddc".into(), name: None, data: Some(PROJECT_ID.into()) })
        );
        assert_eq!(
            op_of(&args(&["add", r"HKCU\Software\Classes\.ifc\OpenWithProgids", "/v", FILE_ID, "/t", "REG_NONE", "/f"])),
            Some(Op::Set { key: r"Software\Classes\.ifc\OpenWithProgids".into(), name: Some(FILE_ID.into()), data: None })
        );
        assert!(!include_str!("os_assoc.rs").contains(concat!("Command::new(", "\"reg\")")), "no reg.exe child");
    }

    #[test]
    fn cli_flags() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(handle_cli(&a(&["exe"])), None);
        assert_eq!(handle_cli(&a(&["exe", "x.ddc"])), None);
    }
}
