// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Schedule views: stored, listed, laid out on sheets, deleted with their placements.

use super::*;
use crate::schedule::ui::View;
use crate::sheet_view::{self, Payload};
use ddc_model::SheetDef;
use ddc_ui::i18n::Lang;

/// The test room: four walls, 6 000 and 4 000 mm long twice.
fn room() -> Editor {
    let mut e = Editor::new_in_memory().unwrap();
    crate::schedule::test_room(&mut e);
    assert_eq!(e.walls.len(), 4);
    e
}

/// The walls tab of the table, long walls first, only walls over 5 m, three columns.
fn long_walls(e: &Editor) -> MultiDef {
    let tb = crate::schedule::build_in(e, Cat::Walls, Lang::En);
    let p = Preset {
        cat: Cat::Walls,
        columns: vec!["id".into(), "type".into(), "len".into()],
        group: vec![],
        sort: Some(("len".into(), false)),
        filters: vec![("len".into(), ">5000".into())],
        subtotals: true,
        scope: Default::default(),
    };
    def_of_preset(&p, &tb, "Long walls")
}

fn sheet(e: &mut Editor) -> i64 {
    let id = e.model.add_sheet(&SheetDef::new("A-101", "Schedules")).unwrap();
    e.reload().unwrap();
    id
}

fn places(e: &Editor, s: i64) -> Vec<String> {
    e.model.schedule_places(s).unwrap().into_iter().map(|p| p.1.schedule).collect()
}

#[test]
fn a_table_tab_saved_as_a_view_is_numbered_named_and_one_undo_step() {
    let mut e = room();
    let mut v = View::default();
    v.lang = Lang::En;
    v.sync(&e);
    let def = v.tab_def("Walls").expect("the walls tab");
    assert_eq!(def.cats, vec![Cat::Walls]);
    assert!(def.columns.len() >= 3, "every shown column: {:?}", def.columns);
    let u0 = e.undo_len();
    let a = create(&mut e, def.clone()).unwrap();
    assert_eq!(e.undo_len(), u0 + 1, "one undo step");
    assert_eq!((a.id, a.name.as_str()), (1, "Walls"));
    let b = create(&mut e, def).unwrap();
    assert_eq!((b.id, b.name.as_str()), (2, "Walls 2"), "a free name, the next number");
    let keys: Vec<String> = list(&e).iter().map(key).collect();
    assert_eq!(keys, vec!["sched:1", "sched:2"]);
    assert_eq!(find(&e, "sched:2").map(|d| d.name), Some("Walls 2".into()));
    e.undo();
    assert_eq!(list(&e).len(), 1, "undo takes the second view back");
}

#[test]
fn a_view_reopens_in_the_table_as_it_was_stored() {
    let mut e = room();
    let lw = long_walls(&e);
    let d = create(&mut e, lw).unwrap();
    let p = preset_of_def(&d).expect("one category, plain columns");
    let mut v = View::default();
    v.lang = Lang::En;
    v.apply_preset(&e, &p);
    v.sync(&e);
    assert_eq!(v.ord.len(), 2, "the filter of the view: two walls over 5 m");
    let back = v.tab_def(&d.name).unwrap();
    assert_eq!(back.columns, d.columns, "the shown columns");
    assert_eq!((back.sort, back.filters, back.totals), (d.sort.clone(), d.filters.clone(), d.totals));
    // several categories or a formula column: the project schedules window, not the table
    let mut multi_cat = d.clone();
    multi_cat.cats.push(Cat::Doors);
    assert!(preset_of_def(&multi_cat).is_none());
    let mut with_formula = d;
    with_formula.columns.push(ColSpec::Formula { name: "Twice".into(), expr: "len * 2".into() });
    assert!(preset_of_def(&with_formula).is_none());
}

#[test]
fn a_view_on_a_sheet_draws_its_columns_filter_sort_and_total() {
    let mut e = room();
    let lw = long_walls(&e);
    let d = create(&mut e, lw).unwrap();
    let t = sheet_view::schedule_table(&e, &key(&d)).expect("a view key is a sheet table");
    // a key without a scope is one placed before: the levels it showed then
    assert_eq!(t.title, format!("Long walls ({})", e.level_name()));
    assert_eq!(t.header.len(), 3, "no category column on a one-category view: {:?}", t.header);
    assert_eq!(t.rows.len(), 3, "two walls and the total: {:?}", t.rows);
    let len = |r: &Vec<String>| r[2].replace(|c: char| !c.is_ascii_digit(), "");
    assert_eq!(len(&t.rows[0]), "6000");
    assert_eq!(len(&t.rows[2]), "12000", "the total of the shown rows");
    assert_eq!(sheet_view::item_title(&e, &key(&d), false), "Long walls");
    assert!(sheet_view::schedule_table(&e, "sched:9").is_none(), "a deleted view draws nothing");
}

#[test]
fn a_view_placed_on_a_sheet_and_deleted_takes_its_placements_in_one_step() {
    let mut e = room();
    let lw = long_walls(&e);
    let d = create(&mut e, lw).unwrap();
    let s = sheet(&mut e);
    sheet_view::place(&mut e, s, &Payload::Schedule(key(&d)), (100.0, 100.0), 0.0).unwrap();
    sheet_view::place(&mut e, s, &Payload::Schedule("walls".into()), (200.0, 100.0), 0.0).unwrap();
    assert_eq!(places(&e, s), vec!["sched:1~all", "walls"]);
    let u0 = e.undo_len();
    assert_eq!(remove(&mut e, "sched:1").unwrap(), "Long walls");
    assert_eq!(e.undo_len(), u0 + 1, "the view and its placement go in one step");
    assert!(list(&e).is_empty());
    assert_eq!(places(&e, s), vec!["walls"], "the category schedule stays");
    e.undo();
    assert_eq!(list(&e).len(), 1);
    assert_eq!(places(&e, s), vec!["sched:1~all", "walls"]);
    assert!(remove(&mut e, "sched:7").is_err(), "an unknown view is refused");
}

#[test]
fn a_view_stored_without_a_number_gets_one_when_placed() {
    let mut e = room();
    let mut d = long_walls(&e);
    d.name = "Old".into();
    multi::save(&mut e, std::slice::from_ref(&d)).unwrap();
    let k = key(&list(&e)[0]);
    assert_eq!(k, "sched:n:Old");
    let s = sheet(&mut e);
    let u0 = e.undo_len();
    sheet_view::place(&mut e, s, &Payload::Schedule(k), (100.0, 100.0), 0.0).unwrap();
    assert_eq!(e.undo_len(), u0 + 1, "number and placement in one step");
    assert_eq!(list(&e)[0].id, 1);
    assert_eq!(places(&e, s), vec!["sched:1~all"]);
    assert_eq!(sheet_view::item_title(&e, "sched:1~all", false), "Old");
}

#[test]
fn updating_a_view_keeps_its_name_and_number() {
    let mut e = room();
    let lw = long_walls(&e);
    let d = create(&mut e, lw).unwrap();
    let mut changed = d.clone();
    changed.name = "ignored".into();
    changed.sort = Some(("len".into(), true));
    let (k, wrote) = update(&mut e, &key(&d), &changed).unwrap();
    assert!(wrote);
    assert_eq!(k, "sched:1");
    let now = find(&e, &k).unwrap();
    assert_eq!((now.name.as_str(), now.sort.clone()), ("Long walls", Some(("len".into(), true))));
    assert!(!update(&mut e, &k, &changed).unwrap().1, "the same layout writes nothing");
}

#[test]
fn free_names_and_keys() {
    let d = |id: u32, n: &str| MultiDef { id, name: n.into(), ..Default::default() };
    let defs = vec![d(3, "Doors"), d(0, "Doors 2"), d(1, "Rooms")];
    assert_eq!(free_name(&defs, "Doors"), "Doors 3");
    assert_eq!(free_name(&defs, " Walls "), "Walls");
    assert_eq!(next_id(&defs), 4);
    assert_eq!(find_key(&defs, "sched:3").map(|x| x.name.as_str()), Some("Doors"));
    assert_eq!(find_key(&defs, "sched:n:Doors 2").map(|x| x.id), Some(0));
    assert!(find_key(&defs, "sched:0").is_none());
    assert!(find_key(&defs, "walls").is_none());
}

/// The table's headers are in the interface language, not English beside German tabs.
#[test]
fn table_headers_follow_the_interface_language() {
    let e = room();
    for lang in [Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
        let mut v = View::default();
        v.lang = lang;
        v.sync(&e);
        let tb = v.table.as_ref().unwrap();
        let ty = tb.cols.iter().find(|c| c.key == "type").unwrap();
        let want = crate::schedule::tl(lang, "sched.col.type");
        assert_eq!(ty.title, want, "{lang:?}");
        assert_ne!(ty.title, crate::schedule::tl(Lang::En, "sched.col.type"), "{lang:?} has its own word");
    }
    // the sheet's "place" list names the category schedules in the interface language too
    let de = crate::with_test_locale(Lang::De, || sheet_view::item_title(&e, "walls", false));
    // a key placed without a scope lists the current level and says which
    assert_eq!(de, format!("{} ({})", Cat::Walls.title_in(Lang::De), e.level_name()));
    assert_ne!(de, Cat::Walls.title_in(Lang::En));
}

#[test]
fn a_category_schedule_on_a_sheet_has_one_row_per_element() {
    let e = room();
    let t = sheet_view::schedule_table(&e, &sheet_view::schedule_key(Cat::Walls)).expect("walls are a sheet table");
    // the sheet adds its own total line where it prints one; the table itself is the elements
    assert_eq!(t.rows.len(), 4, "four walls: {:?}", t.rows);
    let tb = crate::schedule::build_building_in(&e, Cat::Walls, Lang::En);
    let len = tb.cols.iter().position(|c| c.key == "len").unwrap();
    let mm: u64 = t.rows.iter().map(|r| r[len].replace(|c: char| !c.is_ascii_digit(), "").parse::<u64>().unwrap()).sum();
    assert_eq!(mm, 20000, "{:?}", t.rows);
}

#[test]
fn a_category_schedule_printed_on_a_sheet_has_a_footer_with_its_sums() {
    let e = room();
    let key = sheet_view::schedule_key(Cat::Walls);
    let rows = sheet_view::schedule_table(&e, &key).unwrap().rows;
    let t = sheet_view::printed_table(&e, &key).expect("walls are a sheet table");
    assert_eq!(&t.rows[..4], &rows[..], "the elements, then the footer");
    assert_eq!(t.rows.len(), 5, "{:?}", t.rows);
    let tb = crate::schedule::build_building_in(&e, Cat::Walls, Lang::En);
    let len = tb.cols.iter().position(|c| c.key == "len").unwrap();
    let last = t.rows.last().unwrap();
    assert!(last[0].contains('4'), "the label counts the rows: {last:?}");
    assert_eq!(last[len].replace(|c: char| !c.is_ascii_digit(), ""), "20000", "{last:?}");
}

#[test]
fn a_placed_schedule_lists_the_levels_of_its_scope_and_says_which() {
    use crate::schedule::{split_scope, Scope};
    let mut e = Editor::new_in_memory().unwrap();
    let ground = e.level;
    let first = e.model.add_level("First", 3.0).unwrap();
    let second = e.model.add_level("Second", 6.0).unwrap();
    // one wall on the ground, two on the first floor, three on the second
    for (n, level) in [ground, first, second].into_iter().enumerate() {
        for k in 0..=n {
            let q = "INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height,bulge) VALUES(?1,1,0,?2,4,?2,0,3,0)";
            e.model.sql().execute(q, [level as f64, k as f64]).unwrap();
        }
    }
    e.reload().unwrap();
    e.level = first;
    e.reload().unwrap();
    let rows = |e: &Editor, key: &str| sheet_view::schedule_table(e, key).unwrap().rows.len();
    let title = |e: &Editor, key: &str| sheet_view::schedule_table(e, key).unwrap().title;
    assert_eq!(rows(&e, "walls~all"), 6);
    assert!(title(&e, "walls~all").ends_with("(whole building)"), "{}", title(&e, "walls~all"));
    assert_eq!(rows(&e, &format!("walls~{second}")), 3);
    assert!(title(&e, &format!("walls~{second}")).ends_with("(Second)"));
    assert_eq!(rows(&e, &format!("walls~{ground}+{second}")), 4);
    // placed before there was a scope: the level the project opens on, not the one on screen
    assert_eq!(rows(&e, "walls"), 1);
    assert!(!title(&e, "walls").ends_with("(First)"), "{}", title(&e, "walls"));
    assert_eq!(split_scope("walls~all"), ("walls", Some(Scope::Building)));
    // a new placement is offered for the whole building, curtain walls included
    let offered: Vec<String> = sheet_view::place_items(&e, false)
        .into_iter()
        .filter_map(|i| match i.0 {
            Payload::Schedule(k) => Some(k),
            _ => None,
        })
        .collect();
    for key in ["walls~all", "slabs~all", "curtains~all"] {
        assert!(offered.iter().any(|k| k == key), "{key}: {offered:?}");
    }
    let s = sheet(&mut e);
    sheet_view::place(&mut e, s, &Payload::Schedule("walls~all".into()), (100.0, 100.0), 0.0).unwrap();
    let id = e.model.schedule_places(s).unwrap()[0].0;
    e.model.set_schedule_place_key(id, &format!("walls~{ground}")).unwrap();
    assert_eq!(places(&e, s), vec![format!("walls~{ground}")]);
    assert_eq!(rows(&e, &places(&e, s)[0]), 1);
}

#[test]
fn the_window_its_files_and_a_view_follow_the_scope_of_a_three_level_house() {
    use crate::schedule::{apply_edit, export_file, order, Scope};
    let mut e = Editor::new_in_memory().unwrap();
    let ground = e.level;
    let first = e.model.add_level("First", 3.0).unwrap();
    let second = e.model.add_level("Second", 6.0).unwrap();
    for (n, level) in [ground, first, second].into_iter().enumerate() {
        for k in 0..=n {
            let q = "INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height,bulge) VALUES(?1,1,0,?2,4,?2,0,3,0)";
            e.model.sql().execute(q, [level as f64, k as f64]).unwrap();
        }
    }
    e.level = first;
    e.reload().unwrap();
    let mut v = View::default();
    v.sync(&e);
    let listed = |v: &View| v.table.as_ref().unwrap().rows.len();
    assert_eq!((listed(&v), v.counts[Cat::Walls.index()]), (6, 6), "a new window lists the whole building");
    v.scope = Scope::Levels(vec![second]);
    v.sync(&e);
    assert_eq!((listed(&v), v.counts[Cat::Walls.index()]), (3, 3));
    v.scope = Scope::Building;
    v.sync(&e);

    // the book and the text file say the scope, and the book reads back without a change
    let tb = v.table.as_ref().unwrap();
    let ord = order(tb, &[], None, e.tool.units);
    let cols: Vec<usize> = (0..tb.cols.len()).collect();
    let file = |ext: &str| std::env::temp_dir().join(format!("ddc_scope_{}.{ext}", std::process::id()));
    let (csv, book) = (file("csv"), file("xlsx"));
    export_file(None, tb, &ord, &cols, e.tool.units, &csv, &[]).unwrap();
    assert!(std::fs::read_to_string(&csv).unwrap().contains("Scope: whole building"));
    export_file(Some(&e.model), tb, &ord, &cols, e.tool.units, &book, &[]).unwrap();
    let (name, grid) = ddc_io::xlsx::read_sheet_cells(&book, None).unwrap();
    let plan = crate::schedule::xlsx_in::plan(&e, tb, e.tool.units, &name, &grid).unwrap();
    assert_eq!((plan.rows, plan.cells.len(), plan.unknown_ids, plan.bad), (6, 0, 0, 0));
    let _ = (std::fs::remove_file(csv), std::fs::remove_file(book));

    // a row of another level is edited from the window, and the editor stays where it was
    let height = tb.cols.iter().position(|c| c.key == "h").unwrap();
    let row = tb.rows.iter().position(|r| tb.levels[&r.id] == ground).unwrap();
    let id = tb.rows[row].id;
    let stored = |e: &Editor| e.model.sql().query_row("SELECT height FROM wall WHERE id=?1", [id], |r| r.get::<_, f64>(0)).unwrap();
    apply_edit(&mut e, tb, row, height, "2500");
    assert!(stored(&e) < 3.0, "{} {:?}", stored(&e), e.status);
    assert_eq!(e.level, first);

    // a view says its levels on the sheet; a placement may pick others
    let def = MultiDef { name: "All walls".into(), cats: vec![Cat::Walls], columns: vec![crate::schedule::multi::ColSpec::Param("len".into())], ..Default::default() };
    let d = create(&mut e, def).unwrap();
    let sheet_of = |e: &Editor, key: &str| sheet_view::schedule_table(e, key).unwrap();
    // placed before there was a scope: the level the project opens on, whichever is on screen
    for level in [second, first] {
        e.level = level;
        e.reload().unwrap();
        let old = sheet_of(&e, &key(&d));
        assert_eq!((old.title.as_str(), old.rows.len()), ("All walls (Level 1)", 1));
    }
    // a placement made now keeps the whole building
    let s = sheet(&mut e);
    sheet_view::place(&mut e, s, &Payload::Schedule(key(&d)), (100.0, 100.0), 0.0).unwrap();
    let placed = places(&e, s);
    assert_eq!(placed, vec![format!("{}~all", key(&d))]);
    let all = sheet_of(&e, &placed[0]);
    assert_eq!((all.title.as_str(), all.rows.len()), ("All walls (whole building)", 6));
    let one = sheet_of(&e, &format!("{}~{second}", key(&d)));
    assert_eq!((one.title.as_str(), one.rows.len()), ("All walls (Second)", 3));
}

#[test]
fn a_view_keeps_the_levels_it_names() {
    let mut e = room();
    let mut d = long_walls(&e);
    d.levels = vec![e.level];
    let d = create(&mut e, d).unwrap();
    assert_eq!(find(&e, &key(&d)).map(|x| x.levels), Some(vec![e.level]));
    let s = sheet(&mut e);
    sheet_view::place(&mut e, s, &Payload::Schedule(key(&d)), (100.0, 100.0), 0.0).unwrap();
    assert_eq!(places(&e, s), vec![format!("{}~{}", key(&d), e.level)]);
}

/// What the editor places names its levels: a bare key would print whatever level is open.
#[test]
fn every_category_schedule_the_editor_places_names_its_levels() {
    let mut e = Editor::new_in_memory().unwrap();
    let s = sheet(&mut e);
    let keys: Vec<String> = sheet_view::place_items(&e, false)
        .into_iter()
        .filter_map(|i| match i.0 {
            Payload::Schedule(k) => Some(k),
            _ => None,
        })
        .collect();
    for c in Cat::ALL.into_iter().filter(|c| c.of_level()) {
        let want = format!("{}~all", sheet_view::schedule_key(c));
        assert!(keys.contains(&want), "{want}: {keys:?}");
        sheet_view::place(&mut e, s, &Payload::Schedule(want.clone()), (100.0, 100.0), 0.0).unwrap();
        assert!(places(&e, s).contains(&want), "{want}");
    }
}
/// A level holding one component, one above holding two walls.
fn walls_above_furniture() -> (Editor, i64, i64) {
    let mut e = Editor::new_in_memory().unwrap();
    let ground = e.level;
    let upper = e.model.add_level("Upper", 3.0).unwrap();
    let def = "family Stool\ncategory furniture\nhost none\ntype \"P\"\n\
               extrude Body rect(-200mm, -200mm, 200mm, 200mm) z(0mm, 400mm)\n";
    let fam = e.model.load_family(def).unwrap();
    let ct = e.model.comp_types(fam).unwrap()[0].0;
    e.model.add_component(&ddc_model::CompSpec::at(ground, ct, 1.0, 1.0)).unwrap();
    let q = "INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height,bulge) VALUES(?1,1,0,?2,4,?2,0,3,0)";
    for y in [0.0, 1.0] {
        e.model.sql().execute(q, [upper as f64, y]).unwrap();
    }
    e.reload().unwrap();
    (e, ground, upper)
}

/// A bare key with nothing on the level a project opens on lists the building and says so.
#[test]
fn a_bare_schedule_of_an_empty_level_lists_the_building_and_says_so() {
    let (e, ..) = walls_above_furniture();
    let t = sheet_view::schedule_table(&e, "walls").unwrap();
    assert_eq!(t.rows.len(), 2);
    let all = crate::schedule::Scope::Building.words(&e, Lang::En);
    assert!(t.title.ends_with(&format!("({all})")), "{}", t.title);
    let name = sheet_view::item_title(&e, "walls", false);
    assert!(name.ends_with(&format!("({all})")), "{name}");
}

/// The sheet does not follow the level the person has open.
#[test]
fn switching_the_open_level_leaves_a_bare_schedule_unchanged() {
    let (mut e, ground, upper) = walls_above_furniture();
    let q = "INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height,bulge) VALUES(?1,1,0,5,4,5,0,3,0)";
    e.model.sql().execute(q, [ground]).unwrap();
    e.reload().unwrap();
    let seen = |e: &Editor| {
        let t = sheet_view::schedule_table(e, "walls").unwrap();
        (t.title, t.rows, sheet_view::item_title(e, "walls", false))
    };
    let on_ground = seen(&e);
    assert_eq!(on_ground.1.len(), 1);
    e.level = upper;
    e.reload().unwrap();
    assert_eq!(seen(&e), on_ground);
}

/// The sheet tree names a placed schedule every frame: the level is looked up once, and again
/// after each change of the model.
#[test]
fn the_level_of_a_bare_schedule_is_looked_up_once_and_follows_the_model() {
    use crate::schedule::Scope;
    let (mut e, ground, upper) = walls_above_furniture();
    let lookups = |e: &Editor| e.placed_memo.lock().unwrap().lookups;
    let level = |e: &Editor| {
        let first = Scope::placed(e, Cat::Walls);
        let n = lookups(e);
        for _ in 0..100 {
            sheet_view::item_title(e, "walls", false);
            assert_eq!(Scope::placed(e, Cat::Walls), first);
        }
        assert_eq!(lookups(e), n, "looked up again with nothing changed");
        first
    };
    let sql = |e: &mut Editor, q: &str, id: i64| {
        e.model.sql().execute(q, [id]).unwrap();
        e.reload().unwrap();
    };
    // the ground holds furniture only: the whole building
    assert_eq!(level(&e), Scope::Building);
    // added
    let q = "INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height,bulge) VALUES(?1,1,0,5,4,5,0,3,0)";
    sql(&mut e, q, ground);
    assert_eq!(level(&e), Scope::Levels(vec![ground]));
    // a level moved below ground: the one above is what the project opens on
    sql(&mut e, "UPDATE level SET elevation=-3 WHERE id=?1", ground);
    assert_eq!(level(&e), Scope::Levels(vec![upper]));
    // deleted
    sql(&mut e, "DELETE FROM wall WHERE level=?1", upper);
    assert_eq!(level(&e), Scope::Levels(vec![ground]));
    // a change through the editor, then its undo
    let op = crate::editor::OpFn(std::sync::Arc::new(|m: &mut ddc_model::Model| {
        m.add_level("Plinth", 0.0).map(|_| ())
    }));
    e.run_op(op).unwrap();
    assert_eq!(level(&e), Scope::Levels(vec![ground]));
    let before = lookups(&e);
    e.undo();
    assert_eq!(level(&e), Scope::Levels(vec![ground]));
    assert!(lookups(&e) > before, "undo did not renew the level");
    // another project
    let (other, ..) = walls_above_furniture();
    e.replace_model(other.model.worker_copy().unwrap().open().unwrap()).unwrap();
    assert_eq!(level(&e), Scope::Building);
}
