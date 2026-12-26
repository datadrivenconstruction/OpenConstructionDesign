// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc run` again on walls and doors a script made: the same elements change, hand changes stay.

use std::process::Command;

use ddc_model::{Model, OpeningSpec, SystemKind, Target};

const SCRIPT: &str = "local n = param('n', 3)
local h = param('h', 3.0)
for i = 1, n do
  local w = wall{a = vec3(0, i * 4, 0), b = vec3(6, i * 4, 0), height = h}
  door{wall = w, at = 3}
end
";

/// (id, ay, height) of every wall and (id, wall) of every door, by id.
type State = (Vec<(i64, f64, f64)>, Vec<(i64, i64)>);

fn state(file: &str) -> State {
    let m = Model::open(file).unwrap();
    let mut st = m.sql().prepare("SELECT id, ay, height FROM wall ORDER BY id").unwrap();
    let walls = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    let mut st = m.sql().prepare("SELECT id, wall FROM opening ORDER BY id").unwrap();
    let doors = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    (walls, doors)
}

#[test]
fn a_rerun_of_walls_and_doors_keeps_ids_and_hand_changes() {
    let d = std::env::temp_dir().join(format!("ddc-run-rebuild-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let (lua, out) = (d.join("w.lua"), d.join("m.ddc"));
    std::fs::write(&lua, SCRIPT).unwrap();
    let out = out.to_str().unwrap();
    let run = |n: u32, h: f64| {
        let o = Command::new(env!("CARGO_BIN_EXE_ddc"))
            .args(["run", "--new", lua.to_str().unwrap(), "--out", out, "--update", "--quiet"])
            .args(["--param", &format!("n={n}"), "--param", &format!("h={h}")])
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success(), "n={n} h={h}: {text}");
        state(out)
    };

    let first = run(3, 3.0);
    assert_eq!((first.0.len(), first.1.len()), (3, 3));
    assert_eq!(run(3, 3.0), first, "the same params change nothing");

    let grown = run(4, 3.5);
    assert_eq!((grown.0.len(), grown.1.len()), (4, 4));
    assert!(grown.0.iter().all(|w| w.2 == 3.5), "{grown:?}");
    assert_eq!(grown.0[..3].iter().map(|w| w.0).collect::<Vec<_>>(), first.0.iter().map(|w| w.0).collect::<Vec<_>>());
    assert_eq!(grown.1[..3], first.1[..], "the doors are the same rows on the same walls");

    let shrunk = run(2, 3.5);
    assert_eq!(shrunk.0, grown.0[..2]);
    assert_eq!(shrunk.1, grown.1[..2]);

    // the person moves the first wall and puts a door of their own into the second
    let (moved, hosting) = (shrunk.0[0].0, shrunk.0[1].0);
    {
        let mut m = Model::open(out).unwrap();
        m.move_elements(&[Target::Wall(moved)], (0.0, -10.0)).unwrap();
        m.add_opening(hosting, &OpeningSpec { along: 0.5, width: 0.8, sill: 0.0, height: 2.0, kind: "door".into() }).unwrap();
    }
    let after = run(2, 4.0);
    assert_eq!(after.0[0], (moved, -6.0, 3.5), "the moved wall stays where the person put it");
    assert_eq!(after.0[1], (hosting, 8.0, 4.0));

    let last = run(1, 4.0);
    assert_eq!(last.0.iter().map(|w| w.0).collect::<Vec<_>>(), [moved, hosting], "a wall with their door is not deleted");
    assert_eq!(last.1.len(), 2, "the script's second door goes, theirs stays: {last:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Runs `script` with `--param`s into `out`; the exit status and everything printed.
fn ddc(dir: &str, name: &str, script: &str, args: &[&str]) -> (bool, String) {
    let d = std::env::temp_dir().join(format!("ddc-run-rebuild-{}-{dir}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let lua = d.join(name);
    std::fs::write(&lua, script).unwrap();
    let out = d.join("m.ddc");
    let mut c = Command::new(env!("CARGO_BIN_EXE_ddc"));
    c.args(["run", "--new", lua.to_str().unwrap(), "--out", out.to_str().unwrap(), "--update", "--quiet"]);
    for a in args {
        match a.starts_with("--") {
            true => c.arg(a),
            false => c.args(["--param", a]),
        };
    }
    let o = c.output().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

fn file(dir: &str) -> String {
    let d = std::env::temp_dir().join(format!("ddc-run-rebuild-{}-{dir}", std::process::id()));
    d.join("m.ddc").to_str().unwrap().to_string()
}

fn ids(file: &str, table: &str) -> Vec<i64> {
    let m = Model::open(file).unwrap();
    let mut st = m.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id")).unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

#[test]
fn a_wall_made_shorter_moves_its_door_with_it_and_force_makes_nothing_twice() {
    const S: &str = "local l = param('l', 6)
local w = wall{a = vec3(0, 0, 0), b = vec3(l, 0, 0), height = 3}
door{wall = w, at = l - 1}
";
    let (ok, log) = ddc("short", "s.lua", S, &["l=6"]);
    assert!(ok, "{log}");
    let f = file("short");
    let was = (ids(&f, "wall"), ids(&f, "opening"));
    for l in ["l=4", "l=8"] {
        let (ok, log) = ddc("short", "s.lua", S, &[l]);
        assert!(ok, "{l}: {log}");
        assert_eq!((ids(&f, "wall"), ids(&f, "opening")), was, "{l}");
    }
    Model::open(&f)
        .unwrap()
        .add_opening(was.0[0], &OpeningSpec { along: 1.0, width: 0.8, sill: 0.0, height: 2.0, kind: "door".into() })
        .unwrap();
    let (ok, log) = ddc("short", "s.lua", S, &["l=8", "--force"]);
    assert!(ok, "{log}");
    assert_eq!((ids(&f, "wall"), ids(&f, "opening").len()), (was.0, 2), "no second wall, both doors");
}

#[test]
fn a_recipe_without_element_links_is_refused_with_the_way_out() {
    const S: &str = "local h = param('h', 3)\nwall{a = vec3(0, 0, 0), b = vec3(6, 0, 0), height = h}\n";
    let (ok, log) = ddc("legacy", "s.lua", S, &["h=3"]);
    assert!(ok, "{log}");
    let f = file("legacy");
    Model::open(&f).unwrap().sql().execute("DELETE FROM recipe_part", []).unwrap();
    for args in [&["h=4"][..], &["h=4", "--force"]] {
        let (ok, log) = ddc("legacy", "s.lua", S, args);
        assert!(!ok && log.contains("--append"), "{log}");
        assert_eq!(ids(&f, "wall").len(), 1, "{log}");
    }
}

#[test]
fn a_roof_a_table_and_a_pipe_keep_their_ids_and_a_connected_pipe_stays() {
    const S: &str = "local x = param('x', 4)
wall{a = vec3(0, -5, 0), b = vec3(x, -5, 0), height = 3}
if param('on', 0) == 1 then
  roof{outline = {vec3(0, 0, 0), vec3(x, 0, 0), vec3(x, 4, 0), vec3(0, 4, 0)}, slope = deg(30)}
  place_family{family = 'Table', at = vec3(x, 1, 0)}
  pipe{system = 'Test water', path = {vec3(0, 2, 1), vec3(x, 2, 1)}, size = 0.02}
end
";
    let (ok, log) = ddc("mixed", "s.lua", S, &["x=4", "on=0"]);
    assert!(ok, "{log}");
    let f = file("mixed");
    {
        let mut m = Model::open(&f).unwrap();
        m.load_library_family("Table").unwrap();
        m.add_mep_system("Test water", SystemKind::ColdWater).unwrap();
    }
    let (ok, log) = ddc("mixed", "s.lua", S, &["x=4", "on=1"]);
    assert!(ok, "{log}");
    let all = |f: &str| (ids(f, "roof"), ids(f, "comp"), ids(f, "mep_run"));
    let was = all(&f);
    assert_eq!((was.0.len(), was.1.len(), was.2.len()), (1, 1, 1), "{log}");
    let end = |f: &str| Model::open(f).unwrap().mep_run(was.2[0]).unwrap().points[1].0;

    let (ok, log) = ddc("mixed", "s.lua", S, &["x=5", "on=1"]);
    assert!(ok, "{log}");
    assert_eq!(all(&f), was, "{log}");
    assert_eq!(end(&f), 5.0);

    // the person draws on from the end of the pipe: it is not moved away from their run
    {
        let mut m = Model::open(&f).unwrap();
        let mut own = m.mep_run(was.2[0]).unwrap();
        own.points = vec![(5.0, 2.0, 1.0), (5.0, 6.0, 1.0)];
        m.add_mep_run(&own).unwrap();
    }
    let (ok, log) = ddc("mixed", "s.lua", S, &["x=7", "on=1"]);
    assert!(ok, "{log}");
    assert_eq!(end(&f), 5.0, "{log}");
    assert_eq!(ids(&f, "mep_run").len(), 2, "{log}");
}
