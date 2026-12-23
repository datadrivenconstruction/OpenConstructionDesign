// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc run` again on walls and doors a script made: the same elements change, hand changes stay.

use std::process::Command;

use ddc_model::{Model, OpeningSpec, Target};

const SCRIPT: &str = "local n = param('n', 3)
local h = param('h', 3)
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
