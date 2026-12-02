// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Errors that say where, what and why: prints survive, called functions are named, columns
//! point at the token, hints say new things, and every op knows the script line that made it.

use ddc_ops::{Cat, Ref};
use ddc_script::{ErrorKind, GeoScript, RunOpts, Sandbox, ScriptError, ScriptRun};
use serde_json::json;

fn run(src: &str) -> Result<ScriptRun, ScriptError> {
    Sandbox.run(
        src,
        &RunOpts::new(Ref::name(Cat::Level, "Level 1"), json!({})),
    )
}

#[test]
fn prints_before_an_error_are_kept() {
    let e = run("print('one')\nprint('two', 3)\nlocal x = nil + 1\n").unwrap_err();
    assert_eq!(e.log, vec!["one".to_string(), "two\t3".to_string()], "{e}");
    // also for the limit and the empty-script errors
    let e = run("print('start')\nwhile true do end\n").unwrap_err();
    assert!(
        matches!(e.kind, ErrorKind::Limit(_)) && e.log == ["start"],
        "{e:?}"
    );
    let e = run("print('only a print')\n").unwrap_err();
    assert_eq!(e.log, vec!["only a print".to_string()], "{e}");
}

#[test]
fn a_refused_argument_names_the_function_and_the_column() {
    let e = run("local p = extrude(1, 2, 3)\n").unwrap_err();
    assert!(e.message.starts_with("bad argument #1 to 'extrude'"), "{e}");
    assert_eq!((e.line, e.col), (1, 11), "{e}");
    let e = run("local p = profile.rect('a', 2)\n").unwrap_err();
    assert!(
        e.message.starts_with("bad argument #1 to 'profile.rect'"),
        "{e}"
    );
    assert_eq!(e.col, 11, "{e}");
    // a function in a variable and one called through pcall are named too
    let e = run("local f = extrude\nlocal p = f(1)\n").unwrap_err();
    assert!(e.message.contains("to 'extrude'"), "{e}");
    let e = run("local ok, m = pcall(extrude, 1, 2, 3)\nerror(m)\n").unwrap_err();
    assert!(e.message.contains("to 'extrude'"), "{e}");
}

#[test]
fn columns_point_at_the_operator_or_name() {
    let e = run("local a = 1\nlocal b = a + nope\n").unwrap_err();
    assert_eq!((e.line, e.col), (2, 15), "{e}");
    let e = run("local n = 1 < 'a'\n").unwrap_err();
    assert_eq!(e.col, 13, "{e}");
    let e = run("local s = 'x' .. {}\n").unwrap_err();
    assert_eq!(e.col, 15, "{e}");
}

#[test]
fn the_hint_does_not_repeat_the_message() {
    let e = run("local p = extrude(1, 2, 3)\n").unwrap_err();
    assert!(e.message.contains("expected"), "{e}");
    assert!(
        !e.message.contains("  "),
        "no source indentation in a message: {e}"
    );
    assert!(e.hint.contains("argument 1 of `extrude`"), "{e}");
    assert!(
        !e.hint.contains("profile.rect") && !e.hint.contains("vec3"),
        "{e}"
    );
}

#[test]
fn plain_words_for_the_standard_interpreter_errors() {
    let e = run("local w = 2\nlocal t = 'x' .. depth\n").unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Runtime, 2), "{e}");
    assert!(e.hint.contains("`depth`") && e.hint.contains("nil"), "{e}");
    assert!(
        e.in_file("a/b.lua").starts_with("a/b.lua, line 2"),
        "{}",
        e.in_file("a/b.lua")
    );
    let e = run("local n = 5\nn()\n").unwrap_err();
    assert!(
        e.hint.contains("`n`") && e.hint.contains("not a function"),
        "{e}"
    );
    let e = run("local n = nil\nlocal m = n.x\n").unwrap_err();
    assert!(
        e.hint.contains("`n`") && e.hint.contains("no fields"),
        "{e}"
    );
    let e = run("local n = 1 < 'a'\n").unwrap_err();
    assert!(e.hint.contains("compared"), "{e}");
    let e = run("for i = 1, nope do end\n").unwrap_err();
    assert!(e.hint.contains("for loop"), "{e}");
}

#[test]
fn every_op_knows_the_script_line_that_made_it() {
    let r = run("local p = profile.rect(0.1, 0.1)\n\
         part('a', extrude(p, vec3(0,0,0), vec3(0,0,1)))\n\
         \n\
         for i = 1, 2 do\n\
         part('b' .. i, extrude(p, vec3(i,0,0), vec3(i,0,1)))\n\
         end\n")
    .unwrap();
    let n: usize = r.env.groups.iter().map(|g| g.ops.len()).sum();
    assert_eq!(n, 3, "{:?}", r.op_lines);
    assert_eq!(
        (r.line_of_op(0), r.line_of_op(1), r.line_of_op(2)),
        (Some(2), Some(5), Some(5)),
        "{:?}",
        r.op_lines
    );
    assert_eq!(r.line_of_op(3), None);
}
