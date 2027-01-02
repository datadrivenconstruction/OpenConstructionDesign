// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc run` with several scripts: one open and one save, skipping what is unchanged,
//! replacing what a changed script built, and what a failing script leaves behind.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::Model;
use serde_json::Value;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-run-many-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ddc(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1")
        .args(args)
        .arg("--quiet")
        .output()
        .unwrap()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn script(dir: &Path, name: &str, src: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, src).unwrap();
    p
}

/// Members along x at height `y`, one per name.
fn rows(names: &[&str], y: f64) -> String {
    let mut s = String::from("local p = profile.rect(0.2, 0.2)\n");
    for (i, n) in names.iter().enumerate() {
        s += &format!("part('{n}', extrude(p, vec3({i} * 3, {y}, 0), vec3({i} * 3 + 2, {y}, 0)))\n");
    }
    s
}

/// (part name, id) of every solid, by name. A solid is named "<part> <section>"; the section is dropped.
fn solids(file: &Path) -> Vec<(String, i64)> {
    let m = Model::open(s(file)).unwrap();
    let part = |n: String| {
        let s = n.strip_suffix(" 200x200").or_else(|| n.strip_suffix(" 100x100"));
        s.map_or(n.clone(), str::to_string)
    };
    let mut v: Vec<(String, i64)> = m.solids(None).unwrap().into_iter().map(|(id, sd)| (part(sd.name), id)).collect();
    v.sort();
    v
}

fn names(file: &Path) -> Vec<String> {
    solids(file).into_iter().map(|x| x.0).collect()
}

fn id_of(file: &Path, name: &str) -> i64 {
    solids(file).into_iter().find(|x| x.0 == name).unwrap().1
}

fn run(args: &[&str]) -> (i32, Value) {
    let mut all = args.to_vec();
    all.push("--json");
    let o = ddc(&all);
    let v = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("not json ({e}): {}", text(&o)));
    (o.status.code().unwrap(), v)
}

fn statuses(v: &Value) -> Vec<&str> {
    v["scripts"].as_array().unwrap().iter().map(|x| x["status"].as_str().unwrap()).collect()
}

#[test]
fn several_scripts_run_in_order_with_one_save() {
    let d = tmp("order");
    let a = script(&d, "a.lua", &rows(&["a1", "a2"], 0.0));
    let b = script(&d, "b.lua", &rows(&["b1"], 4.0));
    let out = d.join("m.ddc");
    let o = ddc(&["run", "--new", s(&a), s(&b), "--out", s(&out)]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("[1/2]") && t.contains("a.lua: 2 elements created (") && t.contains("b.lua: 1 elements created ("), "{t}");
    assert!(t.find("a.lua").unwrap() < t.find("b.lua").unwrap(), "{t}");
    assert_eq!(names(&out), ["a1", "a2", "b1"]);
    let m = Model::open(s(&out)).unwrap();
    let recipes: Vec<String> = m.recipes().unwrap().into_iter().map(|r| r.name).collect();
    assert_eq!(recipes, ["run a.lua", "run b.lua"]);
}

#[test]
fn an_update_skips_unchanged_scripts_and_replaces_a_changed_one() {
    let d = tmp("update");
    let a = script(&d, "a.lua", &rows(&["a1", "a2"], 0.0));
    let b = script(&d, "b.lua", &rows(&["b1", "b2"], 4.0));
    let out = d.join("m.ddc");
    let args = ["run", "--new", s(&a), s(&b), "--out", s(&out), "--update"];
    let (code, v) = run(&args);
    assert_eq!(code, 0, "{v}");
    let first = solids(&out);
    let bytes = std::fs::read(&out).unwrap();

    let (code, v) = run(&args);
    assert_eq!(code, 0, "{v}");
    assert_eq!(statuses(&v), ["unchanged", "unchanged"], "{v}");
    assert_eq!(v["saved"], false, "{v}");
    assert_eq!(std::fs::read(&out).unwrap(), bytes, "an unchanged model is not rewritten");

    script(&d, "b.lua", &rows(&["b1", "b3"], 4.0));
    let (code, v) = run(&args);
    assert_eq!(code, 0, "{v}");
    assert_eq!(statuses(&v), ["unchanged", "replaced"], "{v}");
    assert_eq!(names(&out), ["a1", "a2", "b1", "b3"], "replaced, not doubled");
    for n in ["a1", "a2", "b1"] {
        let was = first.iter().find(|x| x.0 == n).unwrap().1;
        assert_eq!(id_of(&out, n), was, "{n} keeps its id");
    }

    let (code, v) = run(&["run", "--new", s(&a), s(&b), "--out", s(&out), "--update", "--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(statuses(&v), ["replaced", "replaced"], "--force builds every script again: {v}");
    assert_eq!(names(&out), ["a1", "a2", "b1", "b3"]);
}

#[test]
fn elements_changed_or_deleted_by_hand_are_kept_and_named() {
    let d = tmp("hand");
    let a = script(&d, "a.lua", &rows(&["a1", "a2", "a3"], 0.0));
    let out = d.join("m.ddc");
    let args = ["run", "--new", s(&a), "--out", s(&out), "--update"];
    assert_eq!(run(&args).0, 0);
    let (mine, dropped) = (id_of(&out, "a1"), id_of(&out, "a2"));
    {
        let mut m = Model::open(s(&out)).unwrap();
        let mut sd = m.solids(None).unwrap().into_iter().find(|x| x.0 == mine).unwrap().1;
        sd.name = "mine".into();
        m.update_solid(mine, &sd).unwrap();
        m.delete_solid(dropped).unwrap();
    }
    // unchanged script: nothing is rebuilt, and what was touched is still reported
    let (_, v) = run(&args);
    assert_eq!(statuses(&v), ["unchanged"], "{v}");
    assert_eq!(v["scripts"][0]["held_edited"][0], "a1", "{v}");
    assert_eq!(v["scripts"][0]["held_removed"][0], "a2", "{v}");

    script(&d, "a.lua", &rows(&["a1", "a2", "a3", "a4"], 1.0));
    let o = ddc(&args);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(t.contains("kept as changed by hand (1): a1"), "{t}");
    assert!(t.contains("deleted by hand, not made again (1): a2"), "{t}");
    assert_eq!(names(&out), ["a3", "a4", "mine"]);
    assert_eq!(id_of(&out, "mine"), mine);

    let (code, v) = run(&["run", "--new", s(&a), "--out", s(&out), "--update", "--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(names(&out), ["a3", "a4", "mine"], "--force keeps hand work too: {v}");
}

#[test]
fn a_failing_script_saves_nothing_unless_asked_to_keep_the_ones_before_it() {
    let d = tmp("fail");
    let a = script(&d, "a.lua", &rows(&["a1"], 0.0));
    let b = script(&d, "b.lua", "part('x', nil_form)\n");
    let c = script(&d, "c.lua", &rows(&["c1"], 8.0));
    let out = d.join("m.ddc");
    let o = ddc(&["run", "--new", s(&a), s(&b), s(&c), "--out", s(&out)]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(2), "{t}");
    assert!(t.contains("b.lua: failed") && t.contains("c.lua: not run") && t.contains("nothing saved"), "{t}");
    assert!(!out.exists());

    let (code, v) = run(&["run", "--new", s(&a), s(&b), s(&c), "--out", s(&out), "--keep-done"]);
    assert_eq!(code, 2, "{v}");
    assert_eq!(statuses(&v), ["created", "failed", "not_run"], "{v}");
    assert_eq!(v["saved"], true, "{v}");
    assert!(v["script_error"]["file"].as_str().unwrap().ends_with("b.lua"), "{v}");
    assert_eq!(names(&out), ["a1"]);

    // mended: the next update runs only what is left
    script(&d, "b.lua", &rows(&["b1"], 4.0));
    let (code, v) = run(&["run", "--new", s(&a), s(&b), s(&c), "--out", s(&out), "--update"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(statuses(&v), ["unchanged", "created", "created"], "{v}");
    assert_eq!(names(&out), ["a1", "b1", "c1"]);
}

/// A script that reads the model must not see what it built itself the last time.
#[test]
fn a_script_that_reads_the_model_does_not_see_its_own_earlier_output() {
    let d = tmp("world");
    let src = "local n = #model.elements{cat = 'beam'}
member('m', vec3(0, 0, 3), vec3(4, 0, 3), 'CHS 88.9x5', 'beam')
part('count' .. n, extrude(profile.rect(0.1, 0.1), vec3(0, 2, 0), vec3(n + 1, 2, 0)))
";
    let a = script(&d, "a.lua", src);
    let out = d.join("m.ddc");
    let args = ["run", "--new", s(&a), "--out", s(&out), "--update"];
    assert_eq!(run(&args).0, 0);
    let (code, v) = run(&args);
    assert_eq!(code, 0, "{v}");
    assert_eq!(statuses(&v), ["unchanged"], "{v}");

    let (code, v) = run(&["run", "--new", s(&a), "--out", s(&out), "--update", "--force"]);
    assert_eq!(code, 0, "{v}");
    let m = Model::open(s(&out)).unwrap();
    let level = m.solids(None).unwrap()[0].1.level;
    assert_eq!(m.beams_on(level).unwrap().len(), 1, "the beam is replaced, not doubled: {v}");
    assert_eq!(names(&out), ["count0"]);
}

#[test]
fn append_adds_beside_and_two_files_of_one_name_are_refused() {
    let d = tmp("append");
    let a = script(&d, "a.lua", &rows(&["a1"], 0.0));
    let out = d.join("m.ddc");
    assert_eq!(run(&["run", "--new", s(&a), "--out", s(&out), "--update"]).0, 0);
    assert_eq!(run(&["run", "--new", s(&a), "--out", s(&out), "--update", "--append"]).0, 0);
    assert_eq!(names(&out), ["a1", "a1"]);

    let sub = d.join("other");
    std::fs::create_dir_all(&sub).unwrap();
    let twin = script(&sub, "a.lua", &rows(&["z"], 1.0));
    let o = ddc(&["run", "--new", s(&a), s(&twin), "--out", s(&d.join("x.ddc"))]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("share the file name"), "{}", text(&o));
}

#[test]
fn a_shared_param_reaches_the_scripts_that_declare_it() {
    let d = tmp("param");
    let a = script(&d, "a.lua", "local n = param('n', 1, {min = 1, max = 5})\nfor i = 1, n do part('a'..i, extrude(profile.rect(0.2, 0.2), vec3(0, i, 0), vec3(1, i, 0))) end\n");
    let b = script(&d, "b.lua", &rows(&["b1"], 9.0));
    let out = d.join("m.ddc");
    let (code, v) = run(&["run", "--new", s(&a), s(&b), "--out", s(&out), "--param", "n=3"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(names(&out), ["a1", "a2", "a3", "b1"]);
    let (code, v) = run(&["run", "--new", s(&a), s(&b), "--out", s(&out), "--param", "nn=3", "--force"]);
    assert_eq!(code, 2, "a misspelt name is not silently ignored: {v}");
}

#[test]
fn a_script_with_walls_is_not_built_a_second_time() {
    let d = tmp("walls");
    let house = "local w = wall{a = vec3(0, 0, 0), b = vec3(6, 0, 0)}\ndoor{wall = w, at = 2}\n";
    let a = script(&d, "a.lua", house);
    let out = d.join("m.ddc");
    let (code, v) = run(&["run", "--new", s(&a), "--out", s(&out)]);
    assert_eq!(code, 0, "{v}");
    let walls = || -> i64 { Model::open(s(&out)).unwrap().sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap() };
    assert_eq!(walls(), 1);
    // unchanged: skipped, no error
    let (code, v) = run(&["run", "--new", s(&a), "--out", s(&out), "--update"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(statuses(&v), ["unchanged"], "{v}");
    let (code, v) = run(&["run", "--new", s(&a), "--out", s(&out), "--update", "--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(walls(), 1, "linked walls are changed in place, not made twice");
}

#[test]
fn a_mistyped_param_is_an_error_also_when_a_script_is_unchanged() {
    let d = tmp("typo");
    let a = script(&d, "a.lua", &rows(&["a1"], 0.0));
    let b = script(&d, "b.lua", &rows(&["b1"], 4.0));
    let out = d.join("m.ddc");
    let args = ["run", "--new", s(&a), s(&b), "--out", s(&out), "--update"];
    assert_eq!(run(&args).0, 0);
    let mut typo = args.to_vec();
    typo.extend(["--param", "widht=2"]);
    let o = ddc(&typo);
    assert_ne!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains("is not a parameter of any of the scripts"), "{}", text(&o));
}

#[test]
fn max_ops_raises_the_operations_limit_within_a_bound() {
    let d = tmp("max_ops");
    let long = script(
        &d,
        "long.lua",
        &format!("local x = 0\nfor i = 1, 300000 do\n  x = x + 1\nend\n{}", rows(&["a"], 0.0)),
    );
    let out = d.join("out.ddc");
    let run = |extra: &[&str]| {
        let mut args = vec!["run", "--new", s(&long), "--out", s(&out), "--force"];
        args.extend(extra);
        ddc(&args)
    };
    let o = run(&[]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("operations limit of 200000") && text(&o).contains("--max-ops"), "{}", text(&o));
    let o = run(&["--max-ops", "250000"]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("operations limit of 250000"), "{}", text(&o));
    let o = run(&["--max-ops", "1000000"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(names(&out), ["a"]);
    for bad in ["0", "many", "20000001"] {
        let o = run(&["--max-ops", bad]);
        assert_ne!(o.status.code(), Some(0));
        assert!(text(&o).contains("20000000"), "{bad}: {}", text(&o));
    }
}

#[test]
fn a_full_revolve_builds() {
    let d = tmp("ring");
    let sc = script(&d, "ring.lua", "part('ring', revolve(profile.rect(0.2, 0.2), vec3(0, 0, 0), 3, deg(360)))\n");
    let out = d.join("out.ddc");
    let o = ddc(&["run", "--new", s(&sc), "--out", s(&out)]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(solids(&out).len(), 1);
}

/// A script changes only what the project lets agents change; the person's flag overrides it.
#[test]
fn a_script_honours_the_setting_of_the_project() {
    let d = tmp("kinds");
    let base = d.join("base.ddc");
    let m = Model::open(":memory:").unwrap();
    m.set_ai_policy(ddc_model::access::KEY, &ddc_model::access::Kind::ALL.map(|k| k.code()).join(",")).unwrap();
    m.save_project_to(&base, &mut |_, _| Ok(())).unwrap();
    let a = script(&d, "a.lua", &rows(&["A"], 0.0));
    let out = d.join("out.ddc");
    let o = ddc(&["run", s(&base), s(&a), "--out", s(&out)]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("may not change"), "{}", text(&o));
    assert!(!out.exists());
    let o = ddc(&["run", s(&base), s(&a), "--out", s(&out), "--ignore-ai-access"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(names(&out), ["A"]);
}
