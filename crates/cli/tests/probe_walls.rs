// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::path::Path;
use std::process::Command;

/// PROBE: what the walls-in-one-place check says about a finished model.
fn probe_walls(name: &str, m: &ddc_model::Model) {
    use std::io::Write as _;
    let rule = ddc_model::checks::rules().iter().find(|r| r.id() == "duplicates").unwrap();
    let mut out = vec![];
    let t = std::time::Instant::now();
    rule.run(m, &ddc_model::checks::CheckScope::All, &mut out).unwrap();
    let ms = t.elapsed().as_millis();
    let row = |id: i64| -> String {
        m.sql()
            .query_row(
                "SELECT printf('L%d a %.3f,%.3f b %.3f,%.3f z %.3f h %.3f bulge %.3f t %.3f', w.level, w.ax, w.ay, w.bx, w.by, l.elevation+w.base_offset, w.height, w.bulge, (SELECT sum(thickness) FROM wall_type_layer y WHERE y.wtype=w.wtype)) FROM wall w JOIN level l ON l.id=w.level WHERE w.id=?1",
                [id],
                |r| r.get(0),
            )
            .unwrap_or_default()
    };
    let door = |id: i64| -> String {
        m.sql()
            .query_row("SELECT printf('door wall %d along %.3f w %.3f sill %.3f h %.3f', wall, along, width, sill, height) FROM opening WHERE id=?1", [id], |r| r.get(0))
            .unwrap_or_default()
    };
    let walls: i64 = m.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
    let mine: Vec<_> = out.iter().filter(|f| f.msg_key.starts_with("ai.check.wall_")).collect();
    let _ = writeln!(std::io::stderr(), "WALLS {name}: {} walls, {} findings, {ms} ms", walls, mine.len());
    for f in mine.iter().take(25) {
        let mut parts = vec![f.msg_key.to_string()];
        for (table, id) in &f.elements {
            if table == "wall" {
                parts.push(format!("wall {id} [{}]", row(*id)));
            } else {
                let host: i64 = m.sql().query_row("SELECT wall FROM opening WHERE id=?1", [*id], |r| r.get(0)).unwrap_or(0);
                parts.push(format!("{table} {id} [{}] host [{}]", door(*id), row(host)));
            }
        }
        let _ = writeln!(std::io::stderr(), "WALLS {name}: {}", parts.join(" | "));
    }
}

#[test]
fn probe_walls_example_scripts() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("lua") {
            continue;
        }
        let name = p.file_stem().unwrap().to_string_lossy().into_owned();
        let out = std::env::temp_dir().join(format!("probe_walls_{name}_{}.ddc", std::process::id()));
        let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(["run", "--new"]).arg(&p).arg("--out").arg(&out).args(["--json"]).output().unwrap();
        if o.status.success() {
            probe_walls(&name, &ddc_model::Model::open(out.to_str().unwrap()).unwrap());
        } else {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "WALLS {name}: script failed");
        }
        let _ = std::fs::remove_file(&out);
    }
}
