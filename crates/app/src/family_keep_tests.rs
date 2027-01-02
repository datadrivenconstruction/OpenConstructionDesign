// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family on its way between projects and My library, by the real buttons of the library window.
use super::*;
use crate::layout_contract::{app_in, driven_ctx, pass_on, Probe};
use ddc_model::CompSpec;
use egui::{Event, Modifiers, PointerButton};

const SHELF: &str = "family Slim Shelf\ncategory furniture\nhost floor\nparam Width length type 1200mm\ntype \"Wide\" Width=1200mm\ntype \"Small\" Width=600mm\nextrude Board rect(0, 0, Width, 300mm) z(0, 40mm) mat(\"Oak\")\nsymbol rect(0, 0, Width, 300mm)\n";
const NAME: &str = "Slim Shelf";

struct Hand {
    a: EditorApp,
    ctx: egui::Context,
    th: Theme,
    dir: PathBuf,
    screen: (f32, f32),
}

impl Drop for Hand {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn load(a: &mut EditorApp, text: &str) -> i64 {
    a.ed.model.load_family_def(text, true).unwrap();
    a.ed.model.family_id(NAME).unwrap().unwrap()
}

impl Hand {
    /// A project with the shelf and an empty own library.
    fn new(name: &str) -> Hand {
        crate::layout_contract::own_folder();
        let dir = std::env::temp_dir().join(format!("ddc-keep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        complib::TEST_DIR.with(|d| *d.borrow_mut() = Some(dir.clone()));
        let (ctx, th) = driven_ctx();
        let mut a = app_in(Lang::En);
        load(&mut a, SHELF);
        Hand { a, ctx, th, dir, screen: (1600.0, 1000.0) }
    }

    fn id(&self) -> i64 {
        self.a.ed.model.family_id(NAME).unwrap().unwrap()
    }

    fn state(&self) -> Kept {
        state(&self.a.ed, self.id())
    }

    fn frame(&mut self, events: Vec<Event>) -> Probe {
        let id = egui::Id::new(("ddc.dialog", "component_library"));
        let a = &mut self.a;
        let mut draw = |c: &egui::Context| browser::windows(c, a);
        pass_on(&self.ctx, &mut self.th, id, self.screen, events, &mut draw)
    }

    fn settle(&mut self) -> Probe {
        for _ in 0..5 {
            self.frame(vec![]);
        }
        self.frame(vec![])
    }

    fn shows(&mut self, key: &str) -> bool {
        let head: String = self.a.sh.cat.t(key).chars().take(24).collect();
        self.settle().text.iter().any(|t| t.contains(&head))
    }

    fn click(&mut self, key: &str) {
        let label = self.a.sh.cat.t(key);
        let p = self.settle();
        let c = p.controls.iter().find(|c| c.label == label && !c.clipped_out);
        let pos = c.unwrap_or_else(|| panic!("no {label:?}: {:?}", p.text)).rect.center();
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
        self.frame(vec![]);
    }

    fn library(&self) -> Vec<(String, String)> {
        complib::user_families(&self.dir).0.into_iter().map(|(f, text, _)| (f.name, text)).collect()
    }

    /// The width of "Small" changed in the project, as the parameters window does it.
    fn change(&mut self, mm: f64) {
        let ty = self.a.ed.model.comp_types(self.id()).unwrap().into_iter().find(|t| t.1 == "Small").unwrap().0;
        self.a.ed.model.set_comp_type_values(ty, &[("Width".into(), Value::Num(mm))]).unwrap();
    }

    fn open(&mut self) {
        browser::open_library_family(NAME);
    }
}

#[test]
fn a_family_goes_from_project_to_library_and_on_to_the_next_project() {
    let mut h = Hand::new("way");
    h.open();
    assert_eq!(h.state(), Kept::No);
    h.click("family_keep.keep");
    assert_eq!(h.library().len(), 1);
    assert_eq!(h.state(), Kept::Same);
    assert!(h.shows("family_keep.same"));
    // changed in the project: nothing is replaced before the click
    h.change(700.0);
    assert_eq!(h.state(), Kept::ProjectNewer);
    let v = view(&h.a.ed, NAME).unwrap();
    assert_eq!((v.diff.base, v.diff.values.as_slice()), (false, &["Small".to_string()][..]));
    let id = h.id();
    keep(&mut h.a, id);
    let old = h.library()[0].1.clone();
    assert!(h.shows("family_keep.project_newer"), "keep opens the choice");
    assert_eq!(h.library()[0].1, old);
    h.click("family_keep.replace");
    assert_eq!(h.library().len(), 1);
    assert_ne!(h.library()[0].1, old);
    assert_eq!(h.state(), Kept::Same);
    let aside: Vec<_> = std::fs::read_dir(h.dir.join(EARLIER)).unwrap().flatten().collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(std::fs::read_to_string(aside[0].path()).unwrap(), old, "the replaced text is still there");
    // the next project gets the changed width
    let mut next = app_in(Lang::En);
    let def: Arc<str> = complib::def_of(&next.ed.model, NAME).expect("in every project").into();
    let cat = Catalog::new(Lang::En);
    assert!(browser::load_family_def(&mut next.ed, NAME, def, &cat));
    let f = next.ed.model.family_id(NAME).unwrap().unwrap();
    assert_eq!(state(&next.ed, f), Kept::Same);
}

#[test]
fn a_change_in_the_library_comes_into_the_project_as_one_step_and_keeps_its_types() {
    let mut h = Hand::new("take");
    h.open();
    h.click("family_keep.keep");
    let own = in_library(&h.dir, NAME).unwrap();
    let new = SHELF.replace("300mm", "350mm");
    complib::change_in_user_dir(&h.dir, &own.path, NAME, Some(&new)).unwrap();
    changed();
    assert_eq!(h.state(), Kept::LibraryNewer);
    let id = h.id();
    let mine = h.a.ed.model.add_comp_type(id, "Mine", &[("Width".into(), Value::Num(900.0))]).unwrap();
    let level = h.a.ed.level;
    h.a.ed.model.add_component(&CompSpec::at(level, mine, 50.0, 50.0)).unwrap();
    let v = view(&h.a.ed, NAME).unwrap();
    assert_eq!(v.kept, Kept::Differ, "both sides changed");
    assert_eq!((v.diff.base, v.diff.placed), (true, 1));
    assert_eq!(v.diff.only_project, ["Mine"]);
    h.click("family_keep.take");
    let text = |h: &Hand| project_text(&h.a.ed.model, NAME).unwrap().1;
    assert!(text(&h).contains("350mm") && text(&h).contains("Mine"), "{}", text(&h));
    assert_eq!(h.state(), Kept::Differ, "the type Mine was never in both");
    h.a.ed.undo();
    assert!(!text(&h).contains("350mm") && text(&h).contains("Mine"), "one step back");
}

#[test]
fn keep_both_leaves_the_librarys_version_and_adds_another_name() {
    let mut h = Hand::new("both");
    complib::keep_in_user_dir(&h.dir, &SHELF.replace("300mm", "500mm")).unwrap();
    h.open();
    assert_eq!(h.state(), Kept::Differ, "nothing is known about a common state");
    h.click("family_keep.both");
    let all = h.library();
    let mut names: Vec<&str> = all.iter().map(|f| f.0.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, [NAME, "Slim Shelf 2"]);
    assert!(all.iter().find(|f| f.0 == NAME).unwrap().1.contains("500mm"));
    assert!(all.iter().find(|f| f.0 != NAME).unwrap().1.contains("300mm"));
    // once more adds nothing and names the copy that is there
    h.click("family_keep.both");
    assert_eq!(h.library().len(), 2);
    let said = h.a.sh.cat.tf("family_keep.kept", &[("name", "Slim Shelf 2")]);
    assert_eq!(h.a.ed.status.as_deref(), Some(said.as_str()));
    h.change(700.0);
    h.click("family_keep.both");
    assert_eq!(h.library().len(), 3, "another content is another copy");
}

#[test]
fn in_the_smallest_window_the_pinned_buttons_are_still_reached() {
    let mut h = Hand::new("small");
    h.screen = (800.0, 520.0);
    complib::keep_in_user_dir(&h.dir, &SHELF.replace("300mm", "500mm")).unwrap();
    h.open();
    assert_eq!(h.state(), Kept::Differ);
    h.click("family_keep.both");
    assert_eq!(h.library().len(), 2);
}

#[test]
fn the_library_is_read_again_only_after_a_change() {
    let h = Hand::new("memo");
    let path = complib::keep_in_user_dir(&h.dir, SHELF).unwrap();
    let first = complib::own_families();
    assert!(std::rc::Rc::ptr_eq(&first, &complib::own_families()), "nothing changed, nothing read");
    // by another program
    std::fs::write(&path, SHELF.replace("300mm", "1300mm")).unwrap();
    assert!(complib::own_families()[0].1.contains("1300mm"));
    complib::change_in_user_dir(&h.dir, &path, NAME, None).unwrap();
    assert!(complib::own_families().is_empty());
}

#[test]
fn without_a_sound_common_state_nothing_is_called_newer() {
    let mut h = Hand::new("list");
    let id = h.id();
    keep(&mut h.a, id);
    h.change(700.0);
    assert_eq!(h.state(), Kept::ProjectNewer);
    let list = h.dir.join(COMMON);
    let good = std::fs::read_to_string(&list).unwrap();
    for bad in ["", "{", "[]", "{\"1\":3}", &good.replace("\"stamp\":", "\"stamp\":1")] {
        std::fs::write(&list, bad).unwrap();
        changed();
        assert_eq!(h.state(), Kept::Differ, "{bad}");
    }
    std::fs::remove_file(&list).unwrap();
    changed();
    assert_eq!(h.state(), Kept::Differ);
    // another project with the same family knows nothing of this one's state
    std::fs::write(&list, &good).unwrap();
    changed();
    let mut other = app_in(Lang::En);
    let f = load(&mut other, &SHELF.replace("300mm", "310mm"));
    assert_eq!(state(&other.ed, f), Kept::Differ);
}

#[test]
fn a_file_with_a_taken_name_asks_and_the_same_family_is_no_clash() {
    let mut h = Hand::new("file");
    let entry = |text: &str| Entry::new(Family::parse(text).unwrap(), Source::User, text.into(), None);
    complib::keep_in_user_dir(&h.dir, SHELF).unwrap();
    let m = &h.a.ed.model;
    let same = [entry(&format!("# from a colleague\n{SHELF}"))];
    assert!(clashes(&same).is_empty());
    assert_eq!(take_in(m, &h.dir, &same, None).unwrap(), [NAME]);
    let other = [entry(&SHELF.replace("300mm", "450mm"))];
    assert_eq!(clashes(&other), [NAME]);
    assert_eq!(take_in(m, &h.dir, &other, None), Err(FileRefusal::Exists(NAME.into())));
    assert!(h.library()[0].1.contains("300mm"));
    // the preview of a real file, answered by its button
    let file = h.dir.join("from.fam");
    std::fs::write(&file, &*other[0].def).unwrap();
    crate::file_pick::script_picks(vec![file.clone()]);
    browser::open_library_window();
    h.click("ux_library.from_file");
    let t = web_time::Instant::now();
    let label = h.a.sh.cat.t("family_keep.replace");
    while !h.settle().controls.iter().any(|c| c.label == label) {
        assert!(t.elapsed().as_secs() < 60, "no preview of the file");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    crate::file_pick::clear_script();
    std::fs::remove_file(&file).unwrap();
    h.click("family_keep.replace");
    assert_eq!(h.library().len(), 1);
    assert!(h.library()[0].1.contains("450mm"));
}

#[test]
fn a_built_in_family_is_called_so_until_it_is_changed() {
    let mut h = Hand::new("builtin");
    let id = h.a.ed.model.load_library_family("Table").unwrap();
    assert_eq!(state(&h.a.ed, id), Kept::BuiltIn);
    keep(&mut h.a, id);
    assert!(h.library().is_empty());
    let ty = h.a.ed.model.comp_types(id).unwrap()[0].clone();
    h.a.ed.model.add_comp_type(id, "Mine", &[]).unwrap();
    assert_eq!(state(&h.a.ed, id), Kept::No, "{ty:?}");
    keep(&mut h.a, id);
    assert_eq!(h.library()[0].0, "Table");
    let next = Model::open(":memory:").unwrap();
    assert!(complib::def_of(&next, "Table").unwrap().contains("Mine"), "the person's version goes first");
    let labels = complib::type_labels(&next);
    assert_eq!(labels.iter().filter(|l| *l == "Table : Mine").count(), 1);
}

#[test]
fn without_a_library_folder_the_card_offers_a_file() {
    let v = compare(&{
        let mut m = Model::open(":memory:").unwrap();
        m.load_family(SHELF).unwrap();
        m
    }, None, NAME);
    assert_eq!(v.unwrap().kept, Kept::NoFolder);
}

/// This thread's page storage, gone with the test.
struct Page;

impl Page {
    fn new() -> Page {
        crate::web_files::play(true);
        crate::web_local::TEST.with(|t| *t.borrow_mut() = Some((BTreeMap::new(), true)));
        Page
    }
    fn full(&self) {
        crate::web_local::TEST.with(|t| t.borrow_mut().as_mut().unwrap().1 = false);
    }
    fn stored() -> Option<String> {
        crate::web_local::get(web_library::WEB_KEY)
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        crate::web_files::play(false);
        crate::web_local::TEST.with(|t| *t.borrow_mut() = None);
    }
}

#[test]
fn the_browser_stores_a_family_on_the_click_only_and_deletes_it_for_good() {
    let page = Page::new();
    let mut h = Hand::new("web");
    h.open();
    assert!(h.shows("family_keep.browser"));
    assert_eq!(Page::stored(), None, "opening stores nothing");
    h.click("family_keep.keep");
    let text = Page::stored().expect("kept");
    assert!(text.contains(NAME) && !text.contains("print"), "{text}");
    assert!(!h.dir.join(COMMON).exists(), "no list of projects in the browser");
    // the next visit: only the storage is left
    std::fs::remove_dir_all(&h.dir).unwrap();
    std::fs::create_dir_all(&h.dir).unwrap();
    web_library::refresh(&h.dir);
    assert_eq!(h.library()[0].0, NAME);
    h.change(700.0);
    // another tab changed the family meanwhile: the first click only compares again
    let other = text.replace("300mm", "310mm");
    assert_ne!(other, text);
    assert!(crate::web_local::try_put(web_library::WEB_KEY, &other));
    h.click("family_keep.replace");
    assert_eq!(Page::stored().unwrap(), other);
    h.click("family_keep.replace");
    assert!(!Page::stored().unwrap().contains("310mm"));
    let own = in_library(&h.dir, NAME).unwrap();
    complib::change_in_user_dir(&h.dir, &own.path, NAME, None).unwrap();
    assert_eq!(Page::stored(), None, "the last deleted family takes the key away");
    // a storage that takes nothing is said, and nothing seems kept
    page.full();
    let id = h.id();
    keep(&mut h.a, id);
    assert!(h.library().is_empty());
    let why = h.a.sh.cat.t("family_keep.browser_refused");
    assert!(h.a.ed.status.clone().unwrap().contains(&why));
}
