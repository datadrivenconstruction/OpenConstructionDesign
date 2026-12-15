// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Revisions and their differences: how they are read, listed and coloured, where they show,
//! and that nobody is contacted before the person agreed.

use super::fetch::RevStatus;
use super::*;
use crate::modify_tools::tests::walls;
use ddc_ui::{Catalog, Lang};
use serde_json::{json, Value};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-erp-revs-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rev(n: u32) -> Revision {
    Revision {
        revision_id: format!("r{n}"),
        number: n,
        status: RevStatus::Shared,
        created_at: "2026-11-18T08:00:00Z".into(),
        message: None,
        added: None,
        changed: None,
        removed: None,
        cost: None,
    }
}

/// Added: the first wall. Changed: the second. Removed: one that is gone.
fn told(n: u32) -> Revision {
    let one = |k: &str| Some(vec![k.to_string()]);
    Revision {
        added: one("wall/ext#1"),
        changed: one("wall/ext#2"),
        removed: one("gone#9"),
        ..rev(n)
    }
}

fn wait(app: &mut EditorApp) {
    let ctx = egui::Context::default();
    for _ in 0..1000 {
        frame(app, &ctx);
        if app.erp_revs.job.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the worker did not come back");
}

/// Everything on the whole screen with its place, and the room the views keep.
fn items(app: &mut EditorApp, w: f32) -> (Vec<(String, egui::Rect)>, egui::Rect) {
    let ctx = crate::layout_contract::font_ctx();
    ctx.enable_accesskit();
    app.sh.theme.reduced_motion = true;
    let (mut out, mut view) = (vec![], egui::Rect::NOTHING);
    for _ in 0..5 {
        let size = egui::vec2(w, 1080.0);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            predicted_dt: 1.0 / 60.0,
            ..Default::default()
        };
        let seen = ctx.run(raw, |c| {
            app.ui(c, None);
            view = c.available_rect();
        });
        let nodes = seen.platform_output.accesskit_update.map(|u| u.nodes);
        out.clear();
        for (_, n) in nodes.unwrap_or_default() {
            let Some(text) = n.label().or_else(|| n.value()) else {
                continue;
            };
            let Some(b) = n.bounds() else { continue };
            let at = egui::pos2(b.x0 as f32, b.y0 as f32);
            let to = egui::pos2(b.x1 as f32, b.y1 as f32);
            out.push((text.to_string(), egui::Rect::from_min_max(at, to)));
        }
    }
    (out, view)
}

fn texts(app: &mut EditorApp) -> Vec<String> {
    items(app, 1280.0).0.into_iter().map(|(t, _)| t).collect()
}

fn uid_of(ed: &Editor) -> i64 {
    crate::link::erp::project_uid(ed.model.sql()).expect("a project has its number")
}

/// A model in the work folder of an ERP at `base`.
fn linked_app(dir: &Path, base: &str) -> EditorApp {
    let (mut ed, _) = house();
    let project = "00000000-0000-4000-8000-000000000002";
    let link = json!({"erp_url": base, "project_id": project, "project_uid": uid_of(&ed)});
    std::fs::write(dir.join("link.json"), link.to_string()).unwrap();
    ed.save_project_as(&dir.join("House.ddc")).unwrap();
    let mut app = app_of(ed);
    app.prefs.erp_link = true;
    wait(&mut app);
    app
}

/// Two walls; the ERP knows them under these keys.
fn house() -> (Editor, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(
        &mut ed,
        &[((0.0, 0.0), (6.0, 0.0)), ((0.0, 3.0), (6.0, 3.0))],
    );
    let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    for (id, key) in ids.iter().zip(["wall/ext#1", "wall/ext#2"]) {
        let v = rusqlite::types::Value::Text(key.into());
        ed.model
            .set_prop("wall", *id, ddc_model::KEY_PROP, Some((v, "")))
            .unwrap();
    }
    (ed, ids)
}

fn app_of(ed: Editor) -> EditorApp {
    crate::layout_contract::own_folder();
    view_state::forget();
    let mut app = EditorApp::new(ed, None, "test".into());
    app.sh.cat = Catalog::new(Lang::En);
    app
}

struct Fixed(Vec<Revision>, Result<Option<Vec<u8>>, String>);

impl fetch::Source for Fixed {
    fn revisions(&self) -> Result<Vec<Revision>, String> {
        Ok(self.0.clone())
    }
    fn diff(&self, _: &str) -> Result<Option<Vec<u8>>, String> {
        self.1.clone()
    }
}

#[test]
fn differences_of_a_revision_are_read_from_diff_json() {
    let revs = vec![rev(2), rev(3)];
    let diff = include_bytes!("../../../io/contract/examples/diff.json").to_vec();
    let src = Fixed(revs, Ok(Some(diff.clone())));
    let list = fetch::list(&src).unwrap();
    assert_eq!(
        list.iter().map(|r| r.number).collect::<Vec<_>>(),
        [3, 2],
        "newest first"
    );
    let r = fetch::with_diff(&src, list[0].clone()).unwrap();
    let n = |v: &Option<Vec<String>>| v.as_ref().unwrap().len();
    assert_eq!((n(&r.added), n(&r.changed), n(&r.removed)), (1, 1, 3));
    let told = lines_of(Some(&r)).unwrap();
    assert_eq!(
        told.iter().map(|l| l.class).collect::<Vec<_>>(),
        [0, 1, 2, 2, 2]
    );
    // no diff.json: the revision stays as it was; another format is refused
    let none = fetch::with_diff(&Fixed(vec![], Ok(None)), list[1].clone()).unwrap();
    assert_eq!(none, list[1]);
    let mut v: Value = serde_json::from_slice(&diff).unwrap();
    v["schema"] = json!("ddc-diff/2");
    assert!(fetch::with_diff(
        &Fixed(vec![], Ok(Some(v.to_string().into_bytes()))),
        list[0].clone()
    )
    .is_err());
    assert!(fetch::with_diff(&Fixed(vec![], Ok(Some(b"{}".to_vec()))), list[0].clone()).is_err());
}

#[test]
fn revisions_read_again_keep_the_differences_already_known() {
    let mut s = State::default();
    s.take_revisions(vec![told(3), rev(2)]);
    s.take_revisions(vec![rev(4), rev(3), rev(2)]);
    assert_eq!(s.revisions[1], told(3));
    assert_eq!(
        s.revision().unwrap().number,
        3,
        "the picked one stays picked"
    );
    s.take_revisions(vec![]);
    assert!(s.read && s.revision().is_none());
}

#[test]
fn the_address_comes_from_the_work_folder_and_only_as_a_plain_one() {
    let dir = tmp("base");
    let model = dir.join("m.ddc");
    let base = |url: &str| {
        let link = json!({"erp_url": url, "project_id": "p"}).to_string();
        std::fs::write(dir.join("link.json"), link).unwrap();
        fetch::linked_base(&model)
    };
    let good = Some("https://erp.example".to_string());
    assert_eq!(base("https://erp.example/"), good);
    for bad in ["javascript:alert(1)", "https://a@elsewhere.example", "erp"] {
        assert_eq!(base(bad), None, "{bad}");
    }
    std::fs::write(dir.join("link.json"), "{").unwrap();
    assert_eq!(fetch::linked_base(&model), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_changes_of_a_revision_are_listed_by_kind() {
    let mut s = State::default();
    s.take_revisions(vec![told(3), rev(2)]);
    s.refresh();
    assert_eq!(s.shown.counts, [1, 1, 1]);
    assert_eq!(s.lines().as_deref().unwrap()[0].key, "wall/ext#1");
    s.off[0] = true;
    s.touch();
    s.refresh();
    assert_eq!((s.shown.visible.len(), s.shown.counts), (2, [1, 1, 1]));
    // a revision told without differences is not one without changes
    assert_eq!(lines_of(Some(&rev(2))), None);
    let none = Revision {
        added: Some(vec![]),
        changed: Some(vec![]),
        removed: Some(vec![]),
        ..rev(2)
    };
    assert_eq!(lines_of(Some(&none)), Some(vec![]));
}

#[test]
fn ten_thousand_lines_are_made_once() {
    let mut s = State::default();
    let many = (0..10_000).map(|i| format!("k{i}")).collect();
    s.take_revisions(vec![Revision {
        added: Some(many),
        ..rev(1)
    }]);
    s.refresh();
    let first = s.lines();
    assert_eq!(
        (s.shown.visible.len(), s.shown.counts),
        (10_000, [10_000, 0, 0])
    );
    s.refresh();
    assert!(
        Rc::ptr_eq(&first, &s.lines()),
        "not made again without a change"
    );
}

#[test]
fn the_views_take_the_colours_and_give_them_back() {
    let (ed, ids) = house();
    let mut app = app_of(ed);
    wait(&mut app);
    let mut s = std::mem::take(&mut app.erp_revs);
    s.take_revisions(vec![told(3), rev(2)]);
    s.tint = true;
    retint(&mut app, &mut s);
    let lg = view_state::legend().expect("coloured");
    let rows: Vec<(&str, usize)> = lg
        .rows
        .iter()
        .map(|r| (r.value.as_str(), r.keys.len()))
        .collect();
    assert_eq!(&rows[..2], &[("+ added", 1), ("~ changed", 1)]);
    assert_eq!(lg.rows[0].keys[0].id, ids[0]);
    // a filter change keeps the camera where the person put it
    app.plan.scale = 77.0;
    s.off[0] = true;
    s.touch();
    retint(&mut app, &mut s);
    assert_eq!(app.plan.scale, 77.0);
    let now = view_state::legend().unwrap();
    assert!(now.rows.iter().all(|r| r.value != "+ added"));
    s.off[0] = false;
    // showing a line selects its element, and the model is not edited
    show(
        &mut app,
        &mut s,
        &["wall/ext#1".to_string(), "gone#9".to_string()],
    );
    assert_eq!(app.ed.selection, vec![crate::editor::Sel::Wall(ids[0])]);
    // Reset view turns the switch off
    view_state::reset(&mut app);
    follow_view(&mut s);
    assert!(!s.tint && s.mine.is_none());
    // only the listed ones stay; a revision that lists none hides nothing
    s.only = true;
    retint(&mut app, &mut s);
    follow_view(&mut s);
    assert!(s.only && s.isolated && view_state::legend().is_none());
    s.revision = Some("r2".into());
    s.touch();
    retint(&mut app, &mut s);
    follow_view(&mut s);
    assert!(!s.isolated && !s.only && !view_state::active());
    s.revision = Some("r3".into());
    s.touch();
    // our own switch takes the colours off
    s.tint = true;
    retint(&mut app, &mut s);
    assert!(view_state::legend().is_some());
    s.tint = false;
    retint(&mut app, &mut s);
    assert!(view_state::legend().is_none());
    view_state::forget();
}

/// With the link off or a model of no ERP the page has no trace of it; there is no command.
#[test]
fn the_part_is_absent_without_a_link() {
    let dir = tmp("absent");
    let mut app = linked_app(&dir, "https://erp.example");
    crate::erp_panel::show(&mut app);
    let has = |app: &mut EditorApp, t: &str| texts(app).iter().any(|x| x == t);
    assert!(has(&mut app, "Get revisions"));
    assert!(
        !has(&mut app, "Get differences"),
        "no revision is listed yet"
    );
    app.erp_revs.take_revisions(vec![told(3), rev(2)]);
    assert!(has(&mut app, "+ added (1)"));
    assert!(!has(&mut app, "Get differences"), "they are known");
    app.erp_revs.revision = Some("r2".into());
    app.erp_revs.touch();
    assert!(has(&mut app, "Get differences") && !has(&mut app, "+ added (0)"));
    app.prefs.erp_link = false;
    assert!(!has(&mut app, "Get revisions"));
    app.prefs.erp_link = true;
    assert!(has(&mut app, "Get revisions"));
    app.erp_revs.base = None;
    assert!(!has(&mut app, "Get revisions"));
    assert!(app.sh.reg.all().iter().all(|c| c.id != "erp.answer"));
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What was read for one project does not stay under another one, also of the same ERP.
#[test]
fn another_address_or_project_takes_the_list_away() {
    let (dir, other) = (tmp("here"), tmp("other"));
    for (base, project) in [
        (
            "https://elsewhere.example",
            "00000000-0000-4000-8000-000000000002",
        ),
        (
            "https://erp.example",
            "00000000-0000-4000-8000-000000000003",
        ),
    ] {
        let mut app = linked_app(&dir, "https://erp.example");
        app.erp_revs.take_revisions(vec![told(3)]);
        let uid = uid_of(&app.ed);
        let link = json!({"erp_url": base, "project_id": project, "project_uid": uid});
        std::fs::write(other.join("link.json"), link.to_string()).unwrap();
        app.ed.save_project_as(&other.join("House.ddc")).unwrap();
        wait(&mut app);
        let s = &app.erp_revs;
        assert!(s.revisions.is_empty() && !s.read, "{base} {project}");
        assert_eq!(s.base.as_deref(), Some(base));
        drop(app);
        for f in [&dir, &other] {
            let _ = std::fs::remove_file(f.join("House.ddc"));
        }
    }
    for d in [dir, other] {
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// The folder of an ERP project says which project it is for: a model of another number, or a
/// folder without a number, gets no list, also after the file is opened again.
#[test]
fn a_model_saved_into_a_linked_folder_gets_no_list_of_it() {
    let dir = tmp("foreign");
    let model = dir.join("House.ddc");
    let (mut ed, _) = house();
    ed.save_project_as(&model).unwrap();
    let uid = uid_of(&ed);
    drop(ed);
    for (number, want) in [
        (json!(uid), true),
        (json!(uid + 1), false),
        (Value::Null, false),
    ] {
        let link =
            json!({"erp_url": "https://erp.example", "project_id": "p", "project_uid": number});
        std::fs::write(dir.join("link.json"), link.to_string()).unwrap();
        let mut ed = Editor::new_in_memory().unwrap();
        ed.open_project(&model).unwrap();
        let mut app = app_of(ed);
        app.prefs.erp_link = true;
        wait(&mut app);
        assert!(app.erp_revs.path.is_some(), "{number}");
        assert_eq!(linked(&app, &app.erp_revs), want, "{number}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The link writes the number after its model was opened: the list comes without opening it again.
#[test]
fn the_list_comes_when_the_link_writes_the_number() {
    let dir = tmp("late");
    let mut app = linked_app(&dir, "https://erp.example");
    let uid = uid_of(&app.ed);
    crate::link::erp::bind_work(&dir, uid + 1).unwrap();
    app.erp_revs.path = None;
    wait(&mut app);
    assert!(!linked(&app, &app.erp_revs));
    crate::link::erp::bind_work(&dir, uid).unwrap();
    // stands for the start of the session
    app.erp_revs.session = !app.erp_revs.session;
    wait(&mut app);
    assert!(linked(&app, &app.erp_revs));
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The ERP was asked and has none: the page says so and the button is gone.
#[test]
fn a_revision_without_differences_in_the_erp_is_told_so() {
    let dir = tmp("without");
    let mut app = linked_app(&dir, "https://erp.example");
    crate::erp_panel::show(&mut app);
    app.erp_revs.take_revisions(vec![rev(1)]);
    let (tx, rx) = mpsc::channel();
    tx.send(Msg::Revision(Ok(rev(1)))).unwrap();
    let model = app.erp_revs.model;
    app.erp_revs.job = Some(Job { model, rx });
    wait(&mut app);
    let seen = texts(&mut app);
    let has = |k: &str| seen.contains(&Catalog::new(Lang::En).t(k));
    assert!(has("erp_revs.without") && !has("erp_revs.untold") && !has("erp_revs.ask_diff"));
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every state of the part, in every language of the page: whole, in the dock, nothing covered.
#[test]
fn no_state_leaves_the_dock_or_covers_a_neighbour() {
    let dir = tmp("layout");
    let mut app = linked_app(&dir, "https://erp.example");
    let long = "a long text of a person, with room to break it ".repeat(4);
    let long_label = "Außenwände aus Kalksandstein, verputzt ".repeat(4);
    let many = Revision {
        message: Some(long),
        added: Some((0..10_000).map(|i| format!("wall/ext#{i}")).collect()),
        ..told(3)
    };
    for lang in [Lang::Ar, Lang::De, Lang::En, Lang::Es, Lang::Ja] {
        app.sh.cat = Catalog::new(lang);
        let c = Catalog::new(lang);
        for state in ["fresh", "failed", "none", "told", "untold", "priced"] {
            let s = &mut app.erp_revs;
            (s.failed, s.read, s.revision, s.pick) = (None, false, None, None);
            s.revisions.clear();
            match state {
                "failed" => s.failed = Some("a reason without room to break it".repeat(3)),
                "none" => s.take_revisions(vec![]),
                "told" => s.take_revisions(vec![many.clone(), rev(2)]),
                "untold" => s.take_revisions(vec![rev(2), many.clone()]),
                "priced" => s.take_revisions(vec![priced(3, &long_label)]),
                _ => {}
            }
            s.touch();
            let mut own = vec!["erp_revs.ask"];
            match state {
                "told" => own.extend(["erp_revs.prev", "erp_revs.next", "erp_revs.show"]),
                "untold" => own.push("erp_revs.ask_diff"),
                _ => {}
            }
            for (w, theme) in [(1024.0, "light"), (1280.0, "dark"), (1920.0, "light")] {
                app.prefs.theme = theme.into();
                // a narrow window folds the dock in its first frame
                items(&mut app, w);
                crate::erp_panel::show(&mut app);
                let (seen, view) = items(&mut app, w);
                let tag = format!("{state}, {lang:?}, {w}");
                let mut at = vec![];
                for k in &own {
                    let t = c.t(k);
                    assert_ne!(t, *k, "{tag}: no text");
                    // the wide texts of a page may repeat a name elsewhere; ours is in the dock
                    let dock = |r: &egui::Rect| {
                        r.right() <= view.left() + 1.0 || r.left() >= view.right() - 1.0
                    };
                    let found = seen.iter().find(|(x, r)| *x == t && dock(r));
                    let Some((_, r)) = found else {
                        panic!("{tag}: {t:?} is not in the dock");
                    };
                    assert!(
                        r.is_positive() && r.left() >= 0.0 && r.right() <= w,
                        "{tag}: {t:?} {r:?}"
                    );
                    assert!(r.height() < 30.0, "{tag}: {t:?} breaks into lines, {r:?}");
                    at.push((t, *r));
                }
                for (i, (t, r)) in at.iter().enumerate() {
                    for (u, q) in &at[i + 1..] {
                        let x = r.intersect(*q);
                        assert!(
                            x.width() <= 1.0 || x.height() <= 1.0,
                            "{tag}: {t:?} and {u:?} overlap"
                        );
                    }
                }
            }
        }
    }
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

fn drawn(shape: &egui::Shape, out: &mut Vec<(String, bool)>) {
    match shape {
        egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.galley.elided)),
        egui::Shape::Vec(v) => v.iter().for_each(|s| drawn(s, out)),
        _ => {}
    }
}

/// In a dock of ordinary width, in every state of a revision and every language of the page.
#[test]
fn no_text_is_cut_and_arabic_is_joined() {
    let dir = tmp("cut");
    let mut app = linked_app(&dir, "https://erp.example");
    for lang in [Lang::Ar, Lang::De, Lang::En, Lang::Es, Lang::Ja] {
        app.sh.cat = Catalog::new(lang);
        for status in [
            RevStatus::Shared,
            RevStatus::Published,
            RevStatus::Rejected,
            RevStatus::Archived,
        ] {
            for list in [
                vec![Revision { status, ..told(3) }],
                vec![Revision { status, ..rev(2) }],
                vec![Revision { status, ..priced(3, "Außenwände") }],
                vec![],
            ] {
                app.erp_revs.revision = None;
                app.erp_revs.take_revisions(list);
                app.erp_revs.pick = Some(0);
                let ctx = crate::layout_contract::font_ctx();
                let mut seen = vec![];
                for _ in 0..4 {
                    let size = egui::vec2(crate::ui_kit::PROPS_W, 1400.0);
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    let out = ctx.run(raw, |c| {
                        egui::CentralPanel::default().show(c, |ui| win::section(ui, &mut app));
                    });
                    seen.clear();
                    out.shapes.iter().for_each(|s| drawn(&s.shape, &mut seen));
                }
                let tag = format!("{lang:?} {status:?}");
                assert!(seen.len() >= 3, "{tag}: the part is drawn");
                for (text, cut) in &seen {
                    assert!(!cut, "{tag}: {text:?} is cut");
                    // a letter between two others is joined, so it is no longer the basic letter
                    let basic =
                        |c: &char| ('\u{0628}'..='\u{064A}').contains(c) && *c != '\u{0640}';
                    let raw = text.chars().filter(basic).count();
                    assert_eq!(raw, 0, "{tag}: {text:?} is not joined");
                }
            }
        }
    }
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whether anybody connected since the last look.
fn knocked(l: &std::net::TcpListener) -> bool {
    std::iter::from_fn(|| l.accept().ok()).count() > 0
}

/// A bare listener stands for the ERP: it counts connections, also those that send nothing.
#[test]
fn nobody_is_contacted_before_the_person_agrees_to_the_address() {
    use crate::link::ask;
    use ddc_link::{store_id, ErpUrl, MemoryTokens, Secret, TokenStore};

    let project = "00000000-0000-4000-8000-000000000002";
    let dir = tmp("ask");
    let model = dir.join("House.ddc");
    let erp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    erp.set_nonblocking(true).unwrap();
    let base = format!("http://{}", erp.local_addr().unwrap());
    let (mut ed, _) = house();
    let link = json!({"erp_url": base, "project_id": project, "project_uid": uid_of(&ed)});
    std::fs::write(dir.join("link.json"), link.to_string()).unwrap();
    let keys = MemoryTokens::new();
    let id = store_id(&ErpUrl::parse(&base).unwrap(), project);
    keys.set(&id, &Secret::new("test")).unwrap();

    ed.save_project_as(&model).unwrap();
    let mut app = app_of(ed);
    app.prefs.erp_link = true;
    app.erp_revs.keys = Some(Arc::new(keys));
    wait(&mut app);
    let idle = |app: &mut EditorApp, why: &str| {
        for _ in 0..20 {
            wait(app);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!knocked(&erp), "{why}");
    };
    let press = |app: &mut EditorApp| {
        let s = std::mem::take(&mut app.erp_revs);
        assert!(linked(app, &s));
        ask_erp(app, &s, None);
        app.erp_revs = s;
    };
    idle(&mut app, "a linked model is open");
    crate::erp_panel::show(&mut app);
    assert!(texts(&mut app).iter().any(|t| t == "Get revisions"));
    idle(&mut app, "its page was drawn");
    press(&mut app);
    let shown = ask::asked(&app);
    assert_eq!(shown, Some(base.as_str()), "the address is shown");
    idle(&mut app, "the question is on screen");
    ask::answer(&mut app, false);
    idle(&mut app, "the person said no");

    // a question about another address than the one of the model now
    press(&mut app);
    app.erp_revs.base = Some("http://127.0.0.1:9".into());
    ask::answer(&mut app, true);
    idle(&mut app, "the address changed under the question");
    app.erp_revs.base = Some(base.clone());
    press(&mut app);
    let was = app.erp_revs.project.replace("another".into());
    ask::answer(&mut app, true);
    idle(&mut app, "the project changed under the question");
    app.erp_revs.project = was;

    press(&mut app);
    ask::answer(&mut app, true);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !knocked(&erp) {
        assert!(std::time::Instant::now() < until, "a yes connects");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The contract example: one priced position on the first wall, one without a price on a gone one.
fn impact(id: &str, label: &str) -> ddc_link::Impact {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../io/contract/examples/impact.json")).unwrap();
    v["revision_id"] = json!(id);
    v["rows"][0]["label"] = json!(label);
    v["rows"][0]["cost_delta"] = json!("56.0000");
    v["rows"][0]["elements"]["added"] = json!(["wall/ext#1"]);
    let mut two = v["rows"][0].clone();
    two["label"] = json!("Fenster");
    two["cost_delta"] = json!("-120.5000");
    two["flags"] = json!(["unpriced"]);
    two["elements"] = json!({"added": [], "removed": ["gone#9"]});
    v["rows"].as_array_mut().unwrap().push(two);
    v["totals"] = json!({"current": "1200.0000", "after": "1135.5000", "delta": "-64.5000", "unpriced_positions": 1});
    serde_json::from_value(v).unwrap()
}

fn priced(n: u32, label: &str) -> Revision {
    let r = told(n);
    let i = impact(&r.revision_id, label);
    fetch::with_cost(&Priced(Ok(Some(i))), r)
}

struct Priced(Result<Option<ddc_link::Impact>, String>);

impl fetch::Source for Priced {
    fn revisions(&self) -> Result<Vec<Revision>, String> {
        Ok(vec![])
    }
    fn diff(&self, _: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
    fn impact(&self, _: &str) -> Result<Option<ddc_link::Impact>, String> {
        self.0.clone()
    }
}

#[test]
fn the_estimate_change_is_read_largest_first_and_kept() {
    let r = priced(3, "Außenwände");
    let Some(fetch::Cost::Told(i)) = &r.cost else { panic!("{:?}", r.cost) };
    let labels: Vec<&str> = i.rows.iter().map(|x| x.label.as_str()).collect();
    assert_eq!(labels, ["Fenster", "Außenwände"], "largest change of cost first");
    // an ERP without the route, or one that fails, leaves the differences as they are
    let old = fetch::with_cost(&Fixed(vec![], Ok(None)), told(3));
    assert_eq!(old.cost, Some(fetch::Cost::NoRoute));
    assert_eq!(old.added, told(3).added);
    let bad = fetch::with_cost(&Priced(Err("bad".into())), told(3));
    assert_eq!(bad.cost, Some(fetch::Cost::Failed("bad".into())));
    let mut s = State::default();
    s.take_revisions(vec![r.clone(), rev(2)]);
    s.take_revisions(vec![rev(3), rev(2)]);
    assert_eq!(s.revisions[0].cost, r.cost, "read again, the estimate stays");
}

/// Every text the part paints in a dock of ordinary width.
fn painted(app: &mut EditorApp) -> Vec<String> {
    let ctx = crate::layout_contract::font_ctx();
    let mut seen = vec![];
    for _ in 0..4 {
        let size = egui::vec2(crate::ui_kit::PROPS_W, 1400.0);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let out = ctx.run(raw, |c| {
            egui::CentralPanel::default().show(c, |ui| win::section(ui, app));
        });
        seen.clear();
        out.shapes.iter().for_each(|s| drawn(&s.shape, &mut seen));
    }
    seen.into_iter().map(|(t, _)| t).collect()
}

#[test]
fn the_estimate_change_is_shown_and_leads_to_its_elements() {
    let dir = tmp("cost");
    let mut app = linked_app(&dir, "https://erp.example");
    let c = Catalog::new(Lang::En);
    app.erp_revs.take_revisions(vec![priced(3, "Außenwände")]);
    let seen = painted(&mut app);
    let has = |seen: &[String], t: &str| seen.iter().any(|x| x.contains(t));
    let total = c.tf("erp_revs.cost.total", &[("now", "1,200.00"), ("after", "1,135.50"), ("delta", "\u{2212}64.50")]);
    assert!(has(&seen, &total), "{seen:?}");
    assert!(has(&seen, &c.tf("erp_revs.cost.unpriced", &[("n", "1")])));
    assert!(has(&seen, &c.t("erp_revs.cost.no_price")) && has(&seen, "+56.00"));
    assert!(has(&seen, "330.001 Außenwände"));
    // another revision already asked stands beside it as a variant
    let mut other = priced(2, "Außenwände");
    if let Some(fetch::Cost::Told(i)) = &mut other.cost {
        i.totals.as_mut().unwrap().after = "1000.0000".into();
    }
    app.erp_revs.take_revisions(vec![priced(3, "Außenwände"), other]);
    let v = c.tf("erp_revs.cost.variant", &[("n", "2"), ("after", "1,000.00"), ("delta", "\u{2212}135.50")]);
    assert!(has(&painted(&mut app), &v));
    // the unpriced line names only an element that is gone
    app.erp_revs.cost_pick = Some(0);
    assert!(has(&painted(&mut app), &c.t("erp_revs.cost.not_here")));
    app.erp_revs.cost_pick = Some(1);
    let seen = painted(&mut app);
    assert!(!has(&seen, &c.t("erp_revs.cost.not_here")));
    let line = [("name", "Außenwände"), ("qty", "0.00"), ("unit", "m2"), ("rate", "10.00")];
    assert!(has(&seen, &c.tf("erp_revs.cost.line", &line)), "{seen:?}");
    let mut s = std::mem::take(&mut app.erp_revs);
    win::run(&mut app, &mut s, win::Act::ShowKeys(vec!["wall/ext#1".into()]));
    app.erp_revs = s;
    let wall = app.ed.walls[0].id;
    assert_eq!(app.ed.selection, vec![crate::editor::Sel::Wall(wall)], "the wall is picked and brought into view");
    // an older ERP, and a project without an estimate, say so
    let mut r = told(3);
    r.cost = Some(fetch::Cost::NoRoute);
    app.erp_revs.take_revisions(vec![r.clone()]);
    assert!(has(&painted(&mut app), &c.t("erp_revs.cost.no_route")));
    let mut i = impact(&r.revision_id, "x");
    (i.estimate, i.totals, i.rows) = (false, None, vec![]);
    r.cost = Some(fetch::Cost::Told(i));
    app.erp_revs.take_revisions(vec![rev(2)]);
    app.erp_revs.take_revisions(vec![r]);
    assert!(has(&painted(&mut app), &c.t("erp_revs.cost.no_estimate")));
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
