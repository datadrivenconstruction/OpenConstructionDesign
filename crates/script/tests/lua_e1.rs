// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Script entry points and plain-word errors: file encodings, error text with file and cause,
//! profile frames in every direction, and booleans on parts that have a material.

use ddc_ops::{Cat, Form, GeoOp, Op, Ref};
use ddc_script::{decode_source, ErrorKind, GeoScript, RunOpts, Sandbox, ScriptError, ScriptRun};
use serde_json::json;

fn run(src: &str) -> Result<ScriptRun, ScriptError> {
    Sandbox.run(src, &RunOpts::new(Ref::name(Cat::Level, "Level 1"), json!({})))
}

fn ops(r: &ScriptRun) -> Vec<&Op> {
    r.env.groups.iter().flat_map(|g| g.ops.iter()).collect()
}

const OK: &str = "part('a', extrude(profile.rect(0.1, 0.1), vec3(0,0,0), vec3(0,0,1)))\n";

#[test]
fn script_files_in_utf8_bom_and_utf16_run_like_plain_text() {
    let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain(OK.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let bom: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(OK.bytes()).collect();
    let want = run(OK).unwrap().hash;
    for bytes in [&le, &bom, &OK.as_bytes().to_vec()] {
        let text = decode_source(bytes).unwrap();
        assert_eq!(run(&text).unwrap().hash, want);
    }
    // a BOM that stays in a string (a paste, a string API) does not break the first line
    assert_eq!(run(&format!("\u{feff}{OK}")).unwrap().hash, want);
}

#[test]
fn errors_name_file_line_and_cause_in_plain_words() {
    let e = run("local w = 2\nlocal t = 'x' .. depth\n").unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Runtime, 2), "{e}");
    assert!(e.hint.contains("`depth`") && e.hint.contains("nil"), "{e}");
    assert!(e.in_file("a/b.lua").starts_with("a/b.lua, line 2"), "{}", e.in_file("a/b.lua"));

    let e = run("local n = 5\nn()\n").unwrap_err();
    assert!(e.hint.contains("`n`") && e.hint.contains("not a function"), "{e}");

    let e = run("local n = nil\nlocal m = n.x\n").unwrap_err();
    assert!(e.hint.contains("`n`") && e.hint.contains("no fields"), "{e}");

    let e = run("local n = 1 < 'a'\n").unwrap_err();
    assert!(e.hint.contains("compared"), "{e}");

    let e = run("for i = 1, nope do end\n").unwrap_err();
    assert!(e.hint.contains("for loop"), "{e}");
}

fn extrude_x(r: &ScriptRun) -> [f64; 3] {
    match ops(r)[0] {
        Op::Geometry(GeoOp::Solid { form: Form::Extrude { frame, .. }, .. }) => [frame.x.x, frame.x.y, frame.x.z],
        o => panic!("{o:?}"),
    }
}

#[test]
fn profile_is_never_mirrored_in_any_direction() {
    // looking along the member with up above, profile x points to the right: z cross up
    let dirs: [([f64; 3], [f64; 3]); 7] = [
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [-1.0, 0.0, 0.0]),
        ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([1.0, 1.0, 0.0], [std::f64::consts::FRAC_1_SQRT_2, -std::f64::consts::FRAC_1_SQRT_2, 0.0]),
        ([0.0, 1.0, 0.3], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ];
    for (z, want) in dirs {
        let src = format!(
            "part('a', extrude(profile.rect(0.1, 0.2), vec3(0,0,0), vec3({}, {}, {})))",
            z[0] * 2.0, z[1] * 2.0, z[2] * 2.0
        );
        let x = extrude_x(&run(&src).unwrap());
        for i in 0..3 {
            assert!((x[i] - want[i]).abs() < 1e-6, "direction {z:?}: x {x:?}, want {want:?}");
        }
    }
    // a member that leans a little off vertical keeps the vertical frame (no half turn)
    let x = extrude_x(&run("part('a', extrude(profile.rect(0.1, 0.2), vec3(0,0,0), vec3(0,0.01,2)))").unwrap());
    assert!(x[0] > 0.99, "{x:?}");
}

#[test]
fn boolean_cut_works_on_a_part_with_a_material() {
    let r = run(
        "local a = part('a', extrude(profile.rect(0.4, 0.4), vec3(0,0,0), vec3(0,0,2)), 'steel')\n\
         boolean('cut', a, extrude(profile.rect(0.1, 0.1), vec3(0,0,0.5), vec3(0,0,1.5)))",
    )
    .unwrap();
    let o = ops(&r);
    assert!(matches!(o[0], Op::Geometry(GeoOp::Mass { .. })), "{o:?}");
    assert!(matches!(o[1], Op::Geometry(GeoOp::Paint { material, .. }) if material == "steel"), "{o:?}");
    assert!(matches!(o[2], Op::Geometry(GeoOp::Boolean { .. })), "{o:?}");
    assert!(r.env.check().is_empty());
}
