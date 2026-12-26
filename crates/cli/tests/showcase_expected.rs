// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The showcase scripts pass `ddc check`, apart from the findings listed here by name.

use std::collections::BTreeSet;
use std::io::Write;
use std::process::Command;

use ddc_model::Model;
use serde_json::Value;

const BENT: &str = "ai.realism.bent_straight";
const FLOATING: &str = "ai.realism.floating";

/// Allowed findings of one view: finding kind and element name; `None` allows any name.
type Allowed = &'static [(&'static str, Option<&'static str>)];

/// Script under examples/showcase, its parameter, and what may be left.
const VIEWS: &[(&str, &str, Allowed)] = &[
    // the seal lip is a moulded rubber ring revolved with the cut cover, not a bent section
    ("gearbox/gearbox", "", &[(BENT, Some("Cover 3B revolve")), (BENT, Some("Cover 3B seal lip polygon"))]),
    // built in eight runs on one project
    ("plant/plant_room", "stage=1..8", &[]),
    (
        "plant/plant_room",
        "scene=1",
        &[
            (BENT, Some("suction nozzle polygon")),
            (BENT, Some("volute casing polygon")),
            (BENT, Some("fan cowl polygon")),
        ],
    ),
    ("steel/steel_hall", "scene=1", &[]),
    ("steel/steel_hall", "scene=3", &[]),
    ("timber/timber_hall", "scene=hall", &[]),
    ("timber/timber_hall", "scene=node", &[]),
    ("timber/timber_hall", "scene=exploded", &[(FLOATING, None)]),
    ("tower/tower", "view=tower", &[]),
    // the site on top of the tower, a second run on one project
    ("tower/tower", "view=tower+site", &[]),
    ("tower/tower", "view=joint", &[]),
];

/// Name prefixes the finished plant room must hold: its pipes and its pumps.
const PLANT: &[&str] = &["cladding", "volute casing", "suction nozzle"];

/// What is wrong with the findings of one view: an element not listed, or a listed one that is gone.
fn judge(allowed: Allowed, found: &[(String, String, Vec<String>)]) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut used = BTreeSet::new();
    for (severity, kind, names) in found {
        if severity == "info" {
            continue;
        }
        let unnamed = [String::new()];
        let names = if names.is_empty() { &unnamed[..] } else { names };
        for name in names {
            let hit = allowed.iter().position(|a| a.0 == kind && a.1.is_none_or(|n| n == name));
            match hit {
                Some(i) => _ = used.insert(i),
                None => wrong.push(format!("{kind}: {name}")),
            }
        }
    }
    for (i, a) in allowed.iter().enumerate() {
        if !used.contains(&i) {
            wrong.push(format!("listed but no longer found: {}: {}", a.0, a.1.unwrap_or("any")));
        }
    }
    wrong
}

#[test]
fn a_name_outside_the_list_or_a_stale_entry_fails() {
    let found = |kind: &str, name: &str| ("error".to_string(), kind.to_string(), vec![name.to_string()]);
    let list: Allowed = &[(BENT, Some("Cover 3B revolve"))];
    assert!(judge(list, &[found(BENT, "Cover 3B revolve")]).is_empty());
    assert_eq!(judge(list, &[found(BENT, "Cover 3B revolve"), found(BENT, "Cover 2B revolve")]).len(), 1);
    assert_eq!(judge(list, &[found(BENT, "Cover 3B revolve"), found(FLOATING, "Cover 3B revolve")]).len(), 1);
    assert_eq!(judge(list, &[]).len(), 1, "a listed name that is gone is reported");
}

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
    (text.into_owned(), o.status.code().unwrap_or(-1))
}

fn name_of(m: &Model, element: &Value) -> String {
    let raw = element.as_str().map_or_else(|| element.to_string(), str::to_string);
    let parts = raw.trim_matches(['(', ')', '[', ']']).split_once(',');
    let name = parts.and_then(|(table, id)| {
        let (table, id) = (table.trim().trim_matches('"'), id.trim());
        let sql = format!("SELECT name FROM \"{table}\" WHERE id={id}");
        m.sql().query_row(&sql, [], |r| r.get::<_, String>(0)).ok()
    });
    name.unwrap_or(raw)
}

#[test]
fn showcase_scripts_leave_only_the_listed_findings() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/showcase");
    let dir = std::env::temp_dir().join(format!("ddc-showcase-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut wrong = Vec::new();
    for (i, (script, param, allowed)) in VIEWS.iter().enumerate() {
        let path = format!("{root}/{script}.lua");
        if !std::path::Path::new(&path).exists() {
            eprintln!("not in this tree, not checked: {script}.lua");
            continue;
        }
        let file = dir.join(format!("v{i}.ddc"));
        let file = file.to_str().unwrap();
        let params: Vec<String> = match *param {
            "stage=1..8" => (1..=8).map(|n| format!("stage={n}")).collect(),
            "view=tower+site" => vec!["view=tower".to_string(), "view=site".to_string()],
            p => vec![p.to_string()],
        };
        let mut before: Option<String> = None;
        let mut file = String::new();
        for (step, param) in params.iter().enumerate() {
            file = dir.join(format!("v{i}-{step}.ddc")).to_str().unwrap().to_string();
            let mut args = vec!["run"];
            match &before {
                // without it a second run replaces what the first one built
                Some(b) => args.extend([b.as_str(), "--append"]),
                None => args.push("--new"),
            }
            args.extend([path.as_str(), "--out", &file, "--allow-many", "--quiet"]);
            if !param.is_empty() {
                args.extend(["--param", param]);
            }
            let (out, code) = ddc(&args);
            assert_eq!(code, 0, "{script} {param}: {out}");
            before = Some(file.clone());
        }
        let file = file.as_str();
        let old = std::time::Instant::now();
        Command::new(env!("CARGO_BIN_EXE_ddc")).args(["check", file, "--json", "--quiet"]).env("DDC_OLD_GAPS", "1").output().unwrap();
        _ = writeln!(std::io::stderr(), "COUNT {script} {param}: old rule checked in {:.1?}", old.elapsed());
        let started = std::time::Instant::now();
        let (out, _) = ddc(&["check", file, "--json", "--quiet"]);
        _ = writeln!(std::io::stderr(), "COUNT {script} {param}: checked in {:.1?}", started.elapsed());
        let v: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{script} {param}: {e}: {out}"));
        let m = Model::open(file).unwrap();
        let text = |f: &Value, k: &str| f[k].as_str().unwrap_or_default().to_string();
        let found: Vec<_> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let names: Vec<String> = f["elements"].as_array().into_iter().flatten().map(|e| name_of(&m, e)).collect();
                (text(f, "severity"), text(f, "message"), names)
            })
            .collect();
        let total: i64 = m.sql().query_row("SELECT count(*) FROM solid", [], |r| r.get(0)).unwrap();
        _ = writeln!(std::io::stderr(), "COUNT {script} {param}: {total} solids");
        if *param == "stage=1..8" {
            for part in PLANT {
                let sql = format!("SELECT count(*) FROM solid WHERE name LIKE '{part}%'");
                let n: i64 = m.sql().query_row(&sql, [], |r| r.get(0)).unwrap();
                _ = writeln!(std::io::stderr(), "COUNT {script} {param}: {part} x{n}");
                if n == 0 {
                    wrong.push(format!("{script} {param}: no {part}"));
                }
            }
        }
        let mut kinds = std::collections::BTreeMap::<String, Vec<String>>::new();
        for (severity, kind, names) in &found {
            kinds.entry(format!("{severity} {kind}")).or_default().push(names.join(" + "));
        }
        _ = writeln!(std::io::stderr(), "COUNT {script} {param}: {}", v["counts"]);
        for (kind, list) in kinds {
            _ = writeln!(std::io::stderr(), "COUNT   {kind} x{}: {}", list.len(), list[..list.len().min(20)].join("; "));
        }
        for w in judge(allowed, &found).into_iter().take(20) {
            wrong.push(format!("{script} {param}: {w}"));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Probe: the commands in the script headers, taken from the file and run in its folder.
#[test]
fn header_commands_run_as_written() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/showcase");
    let sets: [(&str, &str, Vec<usize>, &str); 2] = [
        ("plant", "plant_room.lua", (8..=15).chain([17]).collect(), "plant_8.ddc"),
        ("tower", "tower.lua", (4..=8).collect(), "tower.ddc"),
    ];
    let mut failed = Vec::new();
    for (folder, script, lines, checked) in sets {
        let dir = format!("{root}/{folder}");
        let text = std::fs::read_to_string(format!("{dir}/{script}")).unwrap();
        let mut commands: Vec<String> = lines
            .iter()
            .map(|n| text.lines().nth(n - 1).unwrap().trim_start_matches('-').split("  (").next().unwrap().trim().to_string())
            .collect();
        commands.push(format!("ddc check {checked}"));
        for command in commands {
            assert!(command.starts_with("ddc "), "{script}: not a command: {command}");
            let started = std::time::Instant::now();
            let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(command.split_whitespace().skip(1)).current_dir(&dir).output().unwrap();
            let code = o.status.code().unwrap_or(-1);
            _ = writeln!(std::io::stderr(), "HEADER exit {code} in {:.1?}: {command}", started.elapsed());
            let out = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
            let lines: Vec<&str> = out.lines().collect();
            let keep = if command.starts_with("ddc check") { 40 } else { 3 };
            for l in &lines[lines.len().saturating_sub(keep)..] {
                _ = writeln!(std::io::stderr(), "HEADER   {l}");
            }
            if code != 0 && !command.starts_with("ddc check") {
                failed.push(format!("{command}: {code}"));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
