// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc ai-photo`: the pass PNGs land next to each other, the dry-run sends nothing, and
//! sending is refused without --yes and without a key.
#![cfg(feature = "ai")]

use std::process::Command;

fn ddc(args: &[&str], key: Option<&str>) -> (String, String, i32) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ddc"));
    c.args(args).env_remove("DDC_AI_PHOTO_KEY");
    if let Some(k) = key {
        c.env("DDC_AI_PHOTO_KEY", k);
    }
    let o = c.output().unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
        o.status.code().unwrap_or(-1),
    )
}

fn project(dir: &std::path::Path) -> String {
    let p = dir.join("house.ddc").to_string_lossy().into_owned();
    let args = r#"{"title":"Walls","cat":"wall","items":[{"a":[0,0],"b":[8,0]},{"a":[8,0],"b":[8,6]},{"a":[8,6],"b":[0,6]},{"a":[0,6],"b":[0,0]}]}"#;
    let (o, e, c) = ddc(&["tool", "create_elements", args, "--out", &p], None);
    assert_eq!(c, 0, "{o}{e}");
    p
}

fn dims(f: &std::path::Path) -> (u32, u32) {
    let r = png::Decoder::new(std::fs::File::open(f).unwrap()).read_info().unwrap();
    (r.info().width, r.info().height)
}

#[test]
fn passes_are_written_aligned_and_the_dry_run_sends_nothing() {
    let d = std::env::temp_dir().join(format!("ddc-ai-photo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = project(&d);
    let out = d.join("out");
    let o = out.to_string_lossy().into_owned();
    let (so, se, code) = ddc(&["ai-photo", &p, "--out", &o, "--size", "160", "--model", "vendor/image-model"], None);
    assert_eq!(code, 0, "{so}{se}");
    assert!(so.contains("nothing was sent") && so.contains("AI-enhanced, details may be invented"), "{so}");
    assert!(se.contains("casting rows 100/100,"), "progress with count and elapsed time: {se}");
    let oq = d.join("quiet").to_string_lossy().into_owned();
    let (_, qe, _) = ddc(&["ai-photo", &p, "--out", &oq, "--size", "64", "--model", "m/x", "--quiet"], None);
    assert!(!qe.contains("casting rows"), "{qe}");
    let sizes: Vec<(u32, u32)> = ["depth", "normal", "mask", "edges"].iter().map(|r| dims(&out.join(format!("view_{r}.png")))).collect();
    assert!(sizes.iter().all(|s| *s == (160, 100)), "{sizes:?}");
    assert!(!out.join("view_ai.png").exists());
    // the walls are in the mask: not every pixel is empty
    let mut r = png::Decoder::new(std::fs::File::open(out.join("view_mask.png")).unwrap()).read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size()];
    r.next_frame(&mut buf).unwrap();
    assert!(buf.chunks_exact(4).any(|p| p[..3] != [0, 0, 0]));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn sending_needs_yes_and_a_key_and_never_prints_the_key() {
    let d = std::env::temp_dir().join(format!("ddc-ai-photo-send-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = project(&d);
    let o = d.join("out").to_string_lossy().into_owned();
    let (so, se, code) = ddc(&["ai-photo", &p, "--out", &o, "--size", "64", "--model", "m/x", "--send"], Some("FAKEKEYsecretsecret"));
    assert_eq!(code, 2, "{so}{se}");
    assert!(so.contains("--yes") || se.contains("--yes"), "{so}{se}");
    let (so, se, code) = ddc(&["ai-photo", &p, "--out", &o, "--size", "64", "--model", "m/x", "--send", "--yes"], None);
    assert_eq!(code, 2, "{so}{se}");
    assert!(format!("{so}{se}").contains("DDC_AI_PHOTO_KEY") || format!("{so}{se}").contains("--features ai-photo"), "{so}{se}");
    assert!(!format!("{so}{se}").contains("secretsecret"));
    assert!(!std::path::Path::new(&o).join("view_ai.png").exists());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn bad_arguments_are_refused() {
    for a in [&["ai-photo"][..], &["ai-photo", "a.ddc"], &["ai-photo", "a.ddc", "--out", "x", "--model", "m", "--size", "big"], &["ai-photo", "a.ddc", "--out", "x", "--bogus"]] {
        assert_eq!(ddc(a, None).2, 2, "{a:?}");
    }
    let (so, _, code) = ddc(&["ai-photo", "--help"], None);
    assert_eq!(code, 0);
    assert!(so.contains("ddc ai-photo"));
}
