// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One DXF export behind File > Export (a run with its window) and the assistant's `export_dxf`.

use std::path::PathBuf;

use super::*;
use crate::wall_tool::{Event, Mode};
use ddc_geom::v2;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-dxf-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Four walls of a 6 x 4 m room.
fn room() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.set_mode(Mode::Rect);
    ed.handle(Event::Press(v2(0.0, 0.0)));
    ed.handle(Event::Release(v2(6.0, 4.0)));
    ed.set_mode(Mode::Select);
    ed
}

/// Steps the run as the window does, the window already drawn, until it ends.
fn finish(r: &mut Run, ed: &mut Editor) -> End {
    for _ in 0..4000 {
        if r.finished() {
            break;
        }
        r.step(ed, true);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    r.end.take().expect("the run ended")
}

#[test]
fn the_menu_run_and_the_assistant_write_the_same_file() {
    let d = dir("same");
    let mut ed = room();
    let mcp = d.join("mcp.dxf");
    // the assistant's export_dxf calls this
    let r = crate::mesh_io::write(&mut ed, "p", &mcp, crate::mesh_io::Fmt::Dxf, Units::Millimetre, None).unwrap();
    assert_eq!(r.parts, 4);
    let mut run = Run::start("p".into(), Units::Millimetre, None, d.join("menu.dxf"));
    let w = match finish(&mut run, &mut ed) {
        End::Done(w) => w,
        End::Failed(e) => panic!("failed: {e}"),
        End::Cancelled => panic!("cancelled"),
    };
    let (a, b) = (std::fs::read(&mcp).unwrap(), std::fs::read(&w.path).unwrap());
    assert!(String::from_utf8_lossy(&b).contains("ENTITIES"));
    assert_eq!(a, b);
    assert_eq!(w.bytes, b.len() as u64);
    assert_eq!(w.report.parts, 4);
    // CI opens this file with an independent parser (tools/dxf_ezdxf_check.py)
    if let Some(keep) = std::env::var_os("DDC_DXF_OUT") {
        let keep = PathBuf::from(keep).join("app");
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::copy(&w.path, keep.join("menu_and_assistant.dxf")).unwrap();
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn nothing_is_gathered_before_the_window_is_up() {
    let mut ed = room();
    let mut run = Run::start("p".into(), Units::Metre, None, dir("wait").join("w.dxf"));
    run.step(&mut ed, false);
    assert_eq!(run.phase(), "dxf.stage.gather");
    assert!(!run.finished());
}

#[test]
fn cancel_writes_no_file() {
    let d = dir("cancel");
    let mut ed = room();
    let mut run = Run::start("p".into(), Units::Metre, None, d.join("c.dxf"));
    run.cancel();
    assert!(run.is_cancelling());
    assert!(matches!(finish(&mut run, &mut ed), End::Cancelled));
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0, "no file, no staging leftover");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_cancelled_writer_keeps_the_old_file() {
    let d = dir("keep");
    let path = d.join("k.dxf");
    std::fs::write(&path, b"old").unwrap();
    let p = prepare(&mut room(), "p", Units::Metre, None).unwrap();
    let e = p.write(&path, || true).err().expect("cancelled");
    assert_eq!(e, CANCELLED);
    assert_eq!(std::fs::read(&path).unwrap(), b"old");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_empty_model_fails_with_a_reason() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut run = Run::start("p".into(), Units::Metre, None, dir("empty").join("e.dxf"));
    match finish(&mut run, &mut ed) {
        End::Failed(e) => assert!(e.contains("no 3D body"), "{e}"),
        _ => panic!("an empty model has nothing to draw"),
    }
}
