// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every way back over random editing commands: undo step by step, redo, a jump, save and
//! reopen, a stop in the middle, a crash before the commit, a merge. After each the content of
//! the tables (by key, not rowid) is the recorded one and the derived tables are what a full
//! recompute gives. Seeds are fixed and named in every failure.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ddc_geom::cancel::{self, Token};
use ddc_model::{
    BeamJoin, BeamSpec, CeilingSpec, ColumnSpec, CompSpec, Error, LayerSpec, Model, OpeningSpec,
    RoofKind, RoofSpec, RoomSpec, SepSpec, ShaftSpec, SlabSpec, Spacing, StairSpec, Target,
    WallSpec,
};
use rusqlite::types::Value;

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn f(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next() % 10_000) as f64 / 10_000.0
    }
    /// A point on a one-metre grid: walls often meet and close rooms.
    fn node(&mut self) -> (f64, f64) {
        (self.below(13) as f64 - 6.0, self.below(13) as f64 - 6.0)
    }
}

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str, seed: u64) -> Dir {
        let p = std::env::temp_dir().join(format!("ddc-ways-{name}-{seed}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    fn file(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(p: &Path) -> Model {
    Model::open(p.to_str().unwrap()).unwrap()
}

/// What a process killed now would leave on disk.
fn crash_copy(from: &Path, to: &Path) {
    for side in ["", "-wal", "-journal"] {
        let a = PathBuf::from(format!("{}{side}", from.display()));
        if a.exists() {
            std::fs::copy(&a, format!("{}{side}", to.display())).unwrap();
        }
    }
}

struct Base {
    l1: i64,
    l2: i64,
    wt: i64,
    st: i64,
    ct: i64,
    bt: i64,
    comp: i64,
}

const FAMILY: &str = r#"{"name":"Block","unit":"mm",
 "params":[{"name":"W","type":"length","unit":"mm","default":200}],
 "parts":[{"use":"box","name":"Body","w":"W","d":200,"h":80}],
 "types":[{"name":"A","values":{"W":200}}]}"#;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

fn wall(b: &Base, level: i64, a: (f64, f64), z: (f64, f64)) -> WallSpec {
    WallSpec {
        a,
        b: z,
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: b.wt,
        offset0: None,
    }
}

fn layers(t: f64) -> Vec<LayerSpec> {
    vec![
        LayerSpec {
            material: "Concrete".into(),
            thickness: t,
        },
        LayerSpec {
            material: "Plaster".into(),
            thickness: 0.02,
        },
    ]
}

/// One closed room, so room figures, joins and hosts have something to hang on.
fn base(path: &Path) -> (Model, Base) {
    let mut m = open(path);
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let wt = m.add_wall_type("W", &layers(0.2)).unwrap();
    let st = m.add_slab_type("S", &layers(0.2)).unwrap();
    let ct = m.add_catalog_member_type("R 400x400").unwrap();
    let bt = m.add_catalog_member_type("IPE 300").unwrap();
    let (family, _) = m.define_family_json(FAMILY).unwrap().unwrap();
    let comp = m.comp_types(family).unwrap()[0].0;
    let b = Base {
        l1,
        l2,
        wt,
        st,
        ct,
        bt,
        comp,
    };
    let r = rect(0.0, 0.0, 5.0, 4.0);
    for i in 0..4 {
        m.add_wall(&wall(&b, l1, r[i], r[(i + 1) % 4])).unwrap();
    }
    m.add_room(&RoomSpec {
        level: l1,
        name: "Hall".into(),
        number: "1".into(),
        point: (2.0, 2.0),
        height: 3.0,
    })
    .unwrap();
    (m, b)
}

#[derive(Clone, Debug)]
enum Cmd {
    Walls(Vec<WallSpec>),
    DelWall(i64),
    Axis(i64, (f64, f64), (f64, f64)),
    Split(i64, f64),
    Move(Vec<Target>, (f64, f64)),
    Copy(Vec<Target>, (f64, f64)),
    Rotate(Vec<Target>, (f64, f64), bool),
    Mirror(Vec<Target>, bool),
    Array(Vec<Target>, (f64, f64)),
    Layers(i64, f64),
    Level(i64, f64),
    AddLevel(String, f64),
    LevelInto(i64, i64),
    Opening(i64, OpeningSpec),
    DelOpening(i64),
    Room(RoomSpec),
    DelRoom(i64),
    Sep(SepSpec),
    Slab(SlabSpec),
    DelSlab(i64),
    Ceiling(CeilingSpec),
    DelCeiling(i64),
    Shaft(ShaftSpec),
    DelShaft(i64),
    Column(ColumnSpec),
    DelColumn(i64),
    Beam(BeamSpec),
    DelBeam(i64),
    Roof(RoofSpec),
    DelRoof(i64),
    Stair(StairSpec),
    DelStair(i64),
    Comp(CompSpec),
    DelComp(i64),
    Group(String, Vec<i64>),
    Place(i64, i64, f64, f64),
    Ungroup(i64),
    DelGroup(i64),
    Prop(i64, i64),
    /// Several commands as one undo step.
    Step(Vec<Cmd>),
}

fn apply(m: &mut Model, c: &Cmd) -> Result<(), Error> {
    match c {
        Cmd::Walls(w) => m.add_walls(w).map(drop),
        Cmd::DelWall(i) => m.delete_wall(*i),
        Cmd::Axis(i, a, b) => m.set_wall_axis(*i, *a, *b),
        Cmd::Split(i, t) => m.split_wall(*i, *t).map(drop),
        Cmd::Move(t, v) => m.move_elements(t, *v),
        Cmd::Copy(t, v) => m.copy_elements(t, &[*v]).map(drop),
        Cmd::Rotate(t, at, copy) => m
            .rotate_elements(t, *at, std::f64::consts::FRAC_PI_2, *copy)
            .map(drop),
        Cmd::Mirror(t, copy) => m
            .mirror_elements(t, (7.0, -7.0), (7.0, 7.0), *copy)
            .map(drop),
        Cmd::Array(t, v) => m.array_linear(t, 3, Spacing::Step(*v)).map(drop),
        Cmd::Layers(i, t) => m.set_wall_type_layers(*i, "W", &layers(*t)),
        Cmd::Level(i, z) => m.update_level(*i, "L2", *z),
        Cmd::AddLevel(n, z) => m.add_level(n, *z).map(drop),
        Cmd::LevelInto(i, to) => m.delete_level_into(*i, *to),
        Cmd::Opening(w, s) => m.add_opening(*w, s).map(drop),
        Cmd::DelOpening(i) => m.delete_opening(*i),
        Cmd::Room(s) => m.add_room(s).map(drop),
        Cmd::DelRoom(i) => m.delete_room(*i),
        Cmd::Sep(s) => m.add_room_sep(s).map(drop),
        Cmd::Slab(s) => m.add_slab(s).map(drop),
        Cmd::DelSlab(i) => m.delete_slab(*i),
        Cmd::Ceiling(s) => m.add_ceiling(s).map(drop),
        Cmd::DelCeiling(i) => m.delete_ceiling(*i),
        Cmd::Shaft(s) => m.add_shaft(s).map(drop),
        Cmd::DelShaft(i) => m.delete_shaft(*i),
        Cmd::Column(s) => m.add_column(s).map(drop),
        Cmd::DelColumn(i) => m.delete_column(*i),
        Cmd::Beam(s) => m.add_beam(s).map(drop),
        Cmd::DelBeam(i) => m.delete_beam(*i),
        Cmd::Roof(s) => m.add_roof(s).map(drop),
        Cmd::DelRoof(i) => m.delete_roof(*i),
        Cmd::Stair(s) => m.add_stair(s).map(drop),
        Cmd::DelStair(i) => m.delete_stair(*i),
        Cmd::Comp(s) => m.add_component(s).map(drop),
        Cmd::DelComp(i) => m.delete_component(*i),
        Cmd::Group(n, walls) => {
            let items: Vec<(&str, i64)> = walls.iter().map(|w| ("wall", *w)).collect();
            m.group_create(n, &items).map(drop)
        }
        Cmd::Place(g, level, x, y) => m.group_place(*g, *level, *x, *y).map(drop),
        Cmd::Ungroup(i) => m.group_ungroup(*i),
        Cmd::DelGroup(g) => m.group_delete(*g),
        Cmd::Prop(w, v) => m.set_prop("wall", *w, "Note", Some((Value::Integer(*v), ""))),
        Cmd::Step(list) => m
            .step(|m| list.iter().try_for_each(|c| apply(m, c)))
            .map(drop),
    }
}

fn ids(m: &Model, table: &str) -> Vec<i64> {
    let Ok(mut st) = m
        .sql()
        .prepare(&format!("SELECT id FROM {table} ORDER BY id"))
    else {
        return vec![];
    };
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn pick(r: &mut Rng, m: &Model, table: &str) -> Option<i64> {
    let v = ids(m, table);
    (!v.is_empty()).then(|| v[r.below(v.len())])
}

fn targets(r: &mut Rng, m: &Model) -> Option<Vec<Target>> {
    let mut t = vec![Target::Wall(pick(r, m, "wall")?)];
    if r.below(2) == 0 {
        if let Some(s) = pick(r, m, "slab") {
            t.push(Target::Slab(s));
        }
    }
    if r.below(3) == 0 {
        if let Some(w) = pick(r, m, "wall").filter(|w| t[0] != Target::Wall(*w)) {
            t.push(Target::Wall(w));
        }
    }
    Some(t)
}

fn gen(r: &mut Rng, m: &Model, b: &Base) -> Cmd {
    loop {
        let level = if r.below(4) == 0 { b.l2 } else { b.l1 };
        let c = match r.below(42) {
            0 | 1 => {
                let a = r.node();
                let len = (2 + r.below(6)) as f64;
                let z = if r.below(2) == 0 {
                    (a.0 + len, a.1)
                } else {
                    (a.0, a.1 + len)
                };
                Some(Cmd::Walls(vec![wall(b, level, a, z)]))
            }
            2 => pick(r, m, "wall").map(Cmd::DelWall),
            3 => pick(r, m, "wall").map(|w| Cmd::Axis(w, r.node(), r.node())),
            4 => pick(r, m, "wall").map(|w| Cmd::Split(w, r.f(0.3, 0.7))),
            5 => targets(r, m).map(|t| Cmd::Move(t, (r.f(-1.0, 1.0), r.f(-1.0, 1.0)))),
            6 => targets(r, m).map(|t| Cmd::Copy(t, (8.0, r.f(-3.0, 3.0)))),
            7 => targets(r, m).map(|t| Cmd::Rotate(t, r.node(), r.below(2) == 0)),
            8 => targets(r, m).map(|t| Cmd::Mirror(t, r.below(2) == 0)),
            9 => targets(r, m).map(|t| Cmd::Array(t, (0.0, r.f(5.0, 9.0)))),
            10 => Some(Cmd::Layers(b.wt, r.f(0.1, 0.4))),
            11 => Some(Cmd::Level(b.l2, r.f(2.5, 4.0))),
            12 => Some(Cmd::AddLevel(format!("A{}", r.below(100_000)), r.f(6.0, 30.0))),
            13 => pick(r, m, "level")
                .filter(|l| *l != b.l1 && *l != b.l2)
                .map(|l| Cmd::LevelInto(l, b.l1)),
            14 => pick(r, m, "wall").map(|w| {
                Cmd::Opening(
                    w,
                    OpeningSpec {
                        along: r.f(0.3, 1.5),
                        width: r.f(0.6, 1.0),
                        sill: if r.below(2) == 0 { 0.0 } else { 0.9 },
                        height: 1.2,
                        kind: if r.below(2) == 0 { "door" } else { "window" }.into(),
                    },
                )
            }),
            15 => pick(r, m, "opening").map(Cmd::DelOpening),
            16 => Some(Cmd::Room(RoomSpec {
                level,
                name: "Room".into(),
                number: format!("{}", r.below(100_000)),
                point: (r.f(-5.0, 5.0), r.f(-5.0, 5.0)),
                height: 3.0,
            })),
            17 => pick(r, m, "room").map(Cmd::DelRoom),
            18 => Some(Cmd::Sep(SepSpec {
                level,
                a: r.node(),
                b: r.node(),
            })),
            19 => {
                let (x, y) = r.node();
                Some(Cmd::Slab(SlabSpec {
                    level,
                    slab_type: b.st,
                    offset: 0.0,
                    outer: rect(x, y, r.f(2.0, 6.0), r.f(2.0, 6.0)),
                    holes: vec![],
                }))
            }
            20 => pick(r, m, "slab").map(Cmd::DelSlab),
            21 => {
                let (x, y) = r.node();
                Some(Cmd::Ceiling(CeilingSpec {
                    level,
                    slab_type: b.st,
                    height: 2.7,
                    outer: rect(x, y, r.f(2.0, 5.0), r.f(2.0, 5.0)),
                    holes: vec![],
                }))
            }
            22 => pick(r, m, "ceiling").map(Cmd::DelCeiling),
            23 => {
                let (x, y) = r.node();
                Some(Cmd::Shaft(ShaftSpec {
                    level: b.l1,
                    top_level: b.l2,
                    base_offset: 0.0,
                    top_offset: 0.0,
                    ring: rect(x, y, r.f(0.8, 2.0), r.f(0.8, 2.0)),
                }))
            }
            24 => pick(r, m, "shaft").map(Cmd::DelShaft),
            25 => Some(Cmd::Column(ColumnSpec {
                level: b.l1,
                top_level: Some(b.l2),
                member_type: b.ct,
                structural: r.below(2) == 0,
                at: r.node(),
                base_offset: 0.0,
                top_offset: 0.0,
                rotation: 0.0,
                top_at: None,
            })),
            26 => pick(r, m, "col").map(Cmd::DelColumn),
            27 => {
                let a = r.node();
                Some(Cmd::Beam(BeamSpec {
                    top_level: None,
                    level: b.l2,
                    member_type: b.bt,
                    a: (a.0, a.1, 0.0),
                    b: (a.0 + r.f(1.0, 6.0), a.1, 0.0),
                    bulge: 0.0,
                    yjust: Default::default(),
                    zjust: Default::default(),
                    rotation: 0.0,
                    start_ext: 0.0,
                    end_ext: 0.0,
                    join_start: BeamJoin::Auto,
                    join_end: BeamJoin::Auto,
                }))
            }
            28 => pick(r, m, "beam").map(Cmd::DelBeam),
            29 => {
                let (x, y) = r.node();
                Some(Cmd::Roof(RoofSpec {
                    level: b.l2,
                    slab_type: b.st,
                    offset: 0.0,
                    overhang: 0.3,
                    fascia: 0.0,
                    kind: RoofKind::Footprint {
                        ring: rect(x, y, r.f(3.0, 8.0), r.f(3.0, 8.0)),
                        slopes: vec![Some(0.5), None, Some(0.5), None],
                        mansard: None,
                    },
                }))
            }
            30 => pick(r, m, "roof").map(Cmd::DelRoof),
            31 => Some(Cmd::Stair(StairSpec::straight(
                b.l1,
                b.l2,
                r.node(),
                0.0,
            ))),
            32 => pick(r, m, "stair").map(Cmd::DelStair),
            33 => {
                let (x, y) = r.node();
                Some(Cmd::Comp(CompSpec::at(level, b.comp, x, y)))
            }
            34 => pick(r, m, "comp").map(Cmd::DelComp),
            35 => targets(r, m).map(|t| {
                let walls = t
                    .iter()
                    .filter_map(|t| match t {
                        Target::Wall(w) => Some(*w),
                        _ => None,
                    })
                    .collect();
                Cmd::Group(format!("G{}", r.below(100_000)), walls)
            }),
            36 | 37 => pick(r, m, "el_group").map(|g| {
                let (x, y) = r.node();
                Cmd::Place(g, level, x + 14.0, y)
            }),
            38 => pick(r, m, "group_inst").map(Cmd::Ungroup),
            39 => pick(r, m, "el_group").map(Cmd::DelGroup),
            _ => pick(r, m, "wall").map(|w| Cmd::Prop(w, r.below(9) as i64)),
        };
        if let Some(c) = c {
            return c;
        }
    }
}

type Dump = BTreeMap<String, Vec<String>>;

/// The journal, id counters and caches keyed by history: not content.
const NOT_CONTENT: [&str; 10] = [
    "op",
    "gid_gen",
    "mesh_geo",
    "mesh_proto",
    "comp_thumb",
    "mass_cache",
    "join_cache",
    "value_src",
    "calc_run",
    "calc_blob",
];
/// `meta` keys about the file and the view, not the building.
const FILE_KEYS: [&str; 5] = [
    "writer_",
    "content_checksum",
    "min_reader",
    "view",
    "project_uid",
];

fn cell(v: Value) -> String {
    match v {
        // a partial recompute may differ from the recorded one in the last bits
        Value::Real(x) => format!("{:.6}", if x.abs() < 5e-7 { 0.0 } else { x }),
        o => format!("{o:?}"),
    }
}

/// Rows of every table as a sorted set; an empty table counts as absent.
fn dump(m: &Model) -> Dump {
    let db = m.sql();
    let names: Vec<String> = db
        .prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' \
             AND sql NOT LIKE 'CREATE VIRTUAL%'",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = Dump::new();
    for t in names {
        if NOT_CONTENT.contains(&t.as_str()) || t.starts_with("ai_") {
            continue;
        }
        let mut st = db.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let n = st.column_count();
        let mut q = st.query([]).unwrap();
        let mut rows = vec![];
        while let Some(row) = q.next().unwrap() {
            if t == "meta" {
                let key: String = row.get(0).unwrap();
                if FILE_KEYS.iter().any(|k| key.starts_with(k)) {
                    continue;
                }
            }
            let cells: Vec<String> = (0..n).map(|i| cell(row.get(i).unwrap())).collect();
            rows.push(cells.join("|"));
        }
        rows.sort();
        if !rows.is_empty() {
            out.insert(t, rows);
        }
    }
    out
}

#[track_caller]
fn same(now: &Dump, want: &Dump, what: &str) {
    if now == want {
        return;
    }
    let mut msg = String::new();
    let none = vec![];
    for t in now.keys().chain(want.keys().filter(|t| !now.contains_key(*t))) {
        let (a, b) = (now.get(t).unwrap_or(&none), want.get(t).unwrap_or(&none));
        if a != b {
            let extra: Vec<&String> = a.iter().filter(|x| !b.contains(x)).take(4).collect();
            let lost: Vec<&String> = b.iter().filter(|x| !a.contains(x)).take(4).collect();
            msg += &format!(
                "\n[{t}] {} rows, want {}; extra {extra:?}; missing {lost:?}",
                a.len(),
                b.len()
            );
        }
    }
    panic!("{what}: tables differ{msg}");
}

#[track_caller]
fn figures(m: &Model, what: &str) {
    let ok = m
        .worker_copy()
        .unwrap()
        .derived_current(&mut || true)
        .unwrap();
    assert!(ok, "{what}: derived tables differ from a full recompute");
}

fn len(m: &Model) -> usize {
    m.journal_len().unwrap()
}

/// A file with its history: `states[k]` is the content after `done[k-1]`, each with the number
/// of journal records it wrote.
struct Run {
    states: Vec<Dump>,
    done: Vec<(Cmd, usize)>,
}

impl Run {
    fn new(m: &Model) -> Run {
        Run {
            states: vec![dump(m)],
            done: vec![],
        }
    }

    fn last(&self) -> &Dump {
        &self.states[self.states.len() - 1]
    }

    /// After a command that returned `Ok` with `before` journal records.
    #[track_caller]
    fn record(&mut self, m: &Model, c: Cmd, before: usize, what: &str) {
        let n = len(m) - before;
        if n == 0 {
            same(&dump(m), self.last(), &format!("{what}: {c:?} wrote no record"));
            return;
        }
        self.states.push(dump(m));
        self.done.push((c, n));
    }

    #[track_caller]
    fn command(&mut self, m: &mut Model, c: Cmd, what: &str) {
        let before = len(m);
        match apply(m, &c) {
            Ok(()) => self.record(m, c, before, what),
            Err(e) => same(&dump(m), self.last(), &format!("{what}: refused {c:?} ({e})")),
        }
    }

    #[track_caller]
    fn undo_all(&self, m: &mut Model, what: &str) {
        for k in (0..self.done.len()).rev() {
            let at = format!("{what}: undo of {k} {:?}", self.done[k].0);
            for _ in 0..self.done[k].1 {
                m.undo().unwrap_or_else(|e| panic!("{at}: {e}"));
            }
            same(&dump(m), &self.states[k], &at);
            figures(m, &at);
        }
    }

    #[track_caller]
    fn redo_all(&self, m: &mut Model, what: &str) {
        for (k, (c, _)) in self.done.iter().enumerate() {
            let at = format!("{what}: redo of {k} {c:?}");
            apply(m, c).unwrap_or_else(|e| panic!("{at}: {e}"));
            same(&dump(m), &self.states[k + 1], &at);
        }
        figures(m, &format!("{what}: after redo"));
    }
}

fn random_run(seed: u64, steps: usize) {
    let dir = Dir::new("run", seed);
    let path = dir.file("a.ddc");
    let (mut m, b) = base(&path);
    let mut r = Rng::new(seed);
    let mut run = Run::new(&m);
    let start = m.op_top().unwrap();
    for i in 0..steps {
        let what = format!("seed {seed} step {i}");
        match r.below(12) {
            // several commands, one undo step
            0 => {
                let before = len(&m);
                let mut list = vec![];
                m.step(|m| {
                    for _ in 0..4 {
                        let c = gen(&mut r, m, &b);
                        if apply(m, &c).is_ok() {
                            list.push(c);
                        }
                    }
                    Ok(())
                })
                .unwrap_or_else(|e| panic!("{what}: step {e}"));
                run.record(&m, Cmd::Step(list), before, &what);
            }
            // a step that fails at its end leaves nothing
            1 => {
                let before = len(&m);
                let res: Result<((), bool), Error> = m.step(|m| {
                    for _ in 0..3 {
                        let c = gen(&mut r, m, &b);
                        let _ = apply(m, &c);
                    }
                    Err(Error::Invalid("given up".into()))
                });
                assert!(res.is_err());
                assert_eq!(len(&m), before, "{what}: failed step left records");
                same(&dump(&m), run.last(), &format!("{what}: failed step"));
                figures(&m, &format!("{what}: failed step"));
            }
            // a stop somewhere inside the command
            2..=4 => {
                let c = gen(&mut r, &m, &b);
                let before = len(&m);
                cancel::trip_at(Some(cancel::checks() + 1 + r.below(60) as u64));
                let res = cancel::scope(&Token::new(), || apply(&mut m, &c));
                cancel::trip_at(None);
                let at = format!("{what}: stopped {c:?}");
                match res {
                    Ok(()) => run.record(&m, c, before, &at),
                    Err(_) => {
                        assert_eq!(len(&m), before, "{at}: left records");
                        same(&dump(&m), run.last(), &at);
                    }
                }
                figures(&m, &at);
            }
            _ => {
                let c = gen(&mut r, &m, &b);
                run.command(&mut m, c, &what);
            }
        }
    }
    let what = format!("seed {seed}");
    let issues = m.check_integrity().unwrap();
    assert!(issues.is_empty(), "{what}: {issues:?}");
    figures(&m, &format!("{what}: forward"));

    run.undo_all(&mut m, &what);
    run.redo_all(&mut m, &what);
    drop(m);
    let mut m = open(&path);
    same(&dump(&m), run.last(), &format!("{what}: reopened"));
    figures(&m, &format!("{what}: reopened"));
    run.undo_all(&mut m, &format!("{what} reopened"));
    drop(m);
    let mut m = open(&path);
    same(&dump(&m), &run.states[0], &format!("{what}: reopened undone"));

    // many records back in one transaction with one recompute
    run.redo_all(&mut m, &format!("{what} second"));
    m.rollback_to(start).unwrap();
    same(&dump(&m), &run.states[0], &format!("{what}: jump back"));
    figures(&m, &format!("{what}: jump back"));
}

#[test]
fn every_way_back_seed_1() {
    random_run(1, 30);
}

#[test]
fn every_way_back_seed_2() {
    random_run(2, 30);
}

#[test]
fn every_way_back_seed_3() {
    random_run(3, 30);
}

#[test]
fn every_way_back_seed_4() {
    random_run(4, 30);
}

#[test]
fn every_way_back_seed_5() {
    random_run(5, 30);
}

#[test]
fn every_way_back_seed_6() {
    random_run(6, 30);
}

/// The process dies with a transaction written but not committed.
#[test]
fn a_crash_before_the_commit_leaves_the_last_committed_state() {
    for seed in [11, 12] {
        let dir = Dir::new("crash", seed);
        let path = dir.file("a.ddc");
        let (mut m, b) = base(&path);
        let mut r = Rng::new(seed);
        let mut run = Run::new(&m);
        for i in 0..5 {
            for _ in 0..4 {
                let c = gen(&mut r, &m, &b);
                run.command(&mut m, c, &format!("seed {seed} round {i}"));
            }
            let what = format!("seed {seed} crash {i}");
            let dead = dir.file(&format!("dead{i}.ddc"));
            let res: Result<(), Error> = m.atomic("wall_crash", |m| {
                for _ in 0..4 {
                    let c = gen(&mut r, m, &b);
                    let _ = apply(m, &c);
                }
                crash_copy(&path, &dead);
                Err(Error::Invalid("crash".into()))
            });
            assert!(res.is_err());
            same(&dump(&m), run.last(), &format!("{what}: rolled back"));
            figures(&m, &format!("{what}: rolled back"));
            let d = open(&dead);
            same(&dump(&d), run.last(), &format!("{what}: the file left behind"));
            figures(&d, &format!("{what}: the file left behind"));
        }
        run.undo_all(&mut m, &format!("seed {seed}"));
    }
}

/// The process dies after commands were committed and before their one recompute.
#[test]
fn a_crash_before_the_held_recompute_is_made_good_on_opening() {
    for seed in [21, 22, 23] {
        let dir = Dir::new("held", seed);
        let path = dir.file("a.ddc");
        let dead = dir.file("dead.ddc");
        let (mut m, b) = base(&path);
        let start = dump(&m);
        let top = m.op_top().unwrap();
        let mut r = Rng::new(seed);
        m.hold_derived();
        for _ in 0..10 {
            let c = gen(&mut r, &m, &b);
            let _ = apply(&mut m, &c);
        }
        crash_copy(&path, &dead);
        m.settle_derived().unwrap();
        let what = format!("seed {seed}");
        figures(&m, &format!("{what}: settled"));
        let mut d = open(&dead);
        same(&dump(&d), &dump(&m), &format!("{what}: opened after the crash"));
        figures(&d, &format!("{what}: opened after the crash"));
        d.rollback_to(top).unwrap();
        same(&dump(&d), &start, &format!("{what}: undo after the crash"));
        figures(&d, &format!("{what}: undo after the crash"));
        while m.op_top().unwrap() > top {
            m.undo().unwrap();
            figures(&m, &format!("{what}: single undo of held work"));
        }
        same(&dump(&m), &start, &format!("{what}: undo of held work"));
    }
}

fn merge_run(seed: u64) {
    let dir = Dir::new("merge", seed);
    let path = dir.file("mine.ddc");
    let other = dir.file("theirs.ddc");
    let (mut m, b) = base(&path);
    let mut run = Run::new(&m);
    let mut r = Rng::new(seed);
    m.snapshot_to(&other).unwrap();
    {
        let mut t = open(&other);
        let mut tr = Rng::new(seed + 1000);
        for _ in 0..10 {
            let c = gen(&mut tr, &t, &b);
            let _ = apply(&mut t, &c);
        }
    }
    for i in 0..8 {
        let c = gen(&mut r, &m, &b);
        run.command(&mut m, c, &format!("seed {seed} step {i}"));
    }
    let what = format!("seed {seed}: merge");
    let p = ddc_model::merge::prepare_merge(
        &m.merge_lineage().unwrap(),
        &other,
        &dir.file("work"),
    )
    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
    let merge = |m: &mut Model| -> Result<(), Error> {
        let plan = m.merge_preview(&p)?;
        m.merge_apply(&p, &plan, &[]).map(drop)
    };
    let before = run.last().clone();
    let records = len(&m);
    merge(&mut m).unwrap_or_else(|e| panic!("{what}: {e}"));
    let n = len(&m) - records;
    let after = dump(&m);
    let issues = m.check_integrity().unwrap();
    assert!(issues.is_empty(), "{what}: {issues:?}");
    figures(&m, &what);
    for round in 0..2 {
        for _ in 0..n {
            m.undo().unwrap();
        }
        same(&dump(&m), &before, &format!("{what}: undo {round}"));
        figures(&m, &format!("{what}: undo {round}"));
        if n > 0 {
            merge(&mut m).unwrap_or_else(|e| panic!("{what}: redo {round} {e}"));
        }
        same(&dump(&m), &after, &format!("{what}: redo {round}"));
        figures(&m, &format!("{what}: redo {round}"));
        drop(m);
        m = open(&path);
        same(&dump(&m), &after, &format!("{what}: reopen {round}"));
    }
    for _ in 0..n {
        m.undo().unwrap();
    }
    run.undo_all(&mut m, &what);
}

#[test]
fn a_merge_goes_back_and_again_seed_31() {
    merge_run(31);
}

#[test]
fn a_merge_goes_back_and_again_seed_32() {
    merge_run(32);
}
