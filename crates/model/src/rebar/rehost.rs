// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Bar sets on another host: move or copy. The layout must suit the host kind, the cover is the
//! new host's own, and a host the bars do not fit into refuses with nothing written.

use super::*;

/// Start of a refusal's text; a reason code follows (an issue code of the set, or one of
/// `same_host`, `not_host`, `host_missing`, `layout`, `free_axes`, `neighbour`, `set_missing`).
const REFUSED: &str = "rebar host: ";

/// Issues that leave a set without its bars.
const HARD: [&str; 6] = [
    "too_small",
    "too_short",
    "empty",
    "host_shape",
    "host_missing",
    "too_many",
];

fn no<T>(code: &str) -> Result<T, Error> {
    Err(Error::Invalid(format!("{REFUSED}{code}")))
}

/// Reason code of a refused move or copy of bars; None for other errors.
pub fn rebar_host_refusal(e: &Error) -> Option<&str> {
    match e {
        Error::Invalid(s) => s.strip_prefix(REFUSED),
        _ => None,
    }
}

/// Free bars keep their ends in the host's axes: only hosts with axes of one sense can trade them.
fn axes(kind: &str) -> u8 {
    match kind {
        "column" | "beam" | "pile" => 0,
        "wall" => 1,
        _ => 2,
    }
}

/// Lower left corner of a plate host in its own axes.
fn corner(db: &Connection, kind: &str, id: i64) -> Result<Option<V2>, Error> {
    let g = match kind {
        "wall" => wall_host(db, &mut crate::cuts::Shapes::default(), id)?,
        "slab" => slab_host(db, id)?,
        "raft" => raft_host(db, id)?,
        "footing" => footing_host(db, id)?,
        // its axes start at the corner
        "strip_footing" => return Ok(Some(v2(0.0, 0.0))),
        _ => return Ok(None),
    };
    let Ok((_, _, Geo::Plate { rings, .. })) = g else {
        return Ok(None);
    };
    let min = |p: V2, q: &V2| v2(p.x.min(q.x), p.y.min(q.y));
    let mut pts = rings.iter().flatten();
    Ok(pts.next().map(|first| pts.fold(*first, min)))
}

fn set_of(db: &Connection, id: i64) -> Result<RebarSetSpec, Error> {
    let row = db
        .query_row(
            &format!("SELECT id,{SET_COLS} FROM rebar_set WHERE id=?1"),
            [id],
            read_set,
        )
        .optional()?;
    row.map_or_else(|| no("set_missing"), |r| Ok(r.1))
}

/// The set as it would stand on the host; a free bar keeps its place relative to the host's corner.
fn place(db: &Connection, s: &RebarSetSpec, kind: &str, host: i64) -> Result<RebarSetSpec, Error> {
    if s.host_kind == kind && s.host == host {
        return no("same_host");
    }
    let Some((_, table)) = host_table(kind) else {
        return no("not_host");
    };
    if count(
        db,
        &format!("SELECT count(*) FROM {table} WHERE id=?1"),
        [host],
    )? == 0
    {
        return no("host_missing");
    }
    if !layout_fits(&s.layout, kind) {
        return no("layout");
    }
    let mut out = s.clone();
    out.host_kind = kind.into();
    out.host = host;
    if let RebarLayout::Free { a, b, .. } = &mut out.layout {
        if axes(&s.host_kind) != axes(kind) {
            return no("free_axes");
        }
        let from = corner(db, &s.host_kind, s.host)?;
        if let (Some(p), Some(q)) = (from, corner(db, kind, host)?) {
            let d = q - p;
            *a = (a.0 + d.x, a.1 + d.y, a.2);
            *b = (b.0 + d.x, b.1 + d.y, b.2);
        }
    }
    check(db, &out)?;
    Ok(out)
}

/// Refuses when a placed set (`new id -> set it came from`) cannot be built on its host, or when
/// it spoils a set that was already there.
fn judge(
    before: &[(i64, &'static str)],
    after: &[(i64, &'static str)],
    placed: &HashMap<i64, i64>,
    neighbours: &HashSet<i64>,
) -> Result<(), Error> {
    let had: HashSet<(i64, &str)> = before.iter().copied().collect();
    for &(id, code) in after {
        if matches!(code, "mark_conflict" | "type_missing") {
            continue;
        }
        match placed.get(&id) {
            Some(src) if HARD.contains(&code) || !had.contains(&(*src, code)) => return no(code),
            None if neighbours.contains(&id) && !had.contains(&(id, code)) => {
                return no("neighbour");
            }
            _ => {}
        }
    }
    Ok(())
}

fn neighbours(db: &Connection, hosts: &[(String, i64)]) -> Result<HashSet<i64>, Error> {
    Ok(all_sets(db)?
        .into_iter()
        .filter(|(_, s)| hosts.iter().any(|(k, h)| *k == s.host_kind && *h == s.host))
        .map(|(id, _)| id)
        .collect())
}

fn unique(ids: &[i64]) -> Vec<i64> {
    let mut seen = HashSet::new();
    ids.iter().copied().filter(|i| seen.insert(*i)).collect()
}

impl Model {
    /// Why these sets cannot go to the host (reason code), as far as it shows without building
    /// the bars; None when the host may take them.
    pub fn rebar_host_block(&self, ids: &[i64], kind: &str, host: i64) -> Option<String> {
        ids.iter().find_map(|&id| {
            let r = set_of(&self.db, id).and_then(|s| place(&self.db, &s, kind, host));
            r.err()
                .map(|e| rebar_host_refusal(&e).unwrap_or("layout").to_string())
        })
    }

    /// Moves a set to another host (one undo step); the id, the type and an own mark stay.
    pub fn rehost_rebar_set(&mut self, id: i64, kind: &str, host: i64) -> Result<(), Error> {
        self.rehost_rebar_sets(&[id], kind, host)
    }

    /// [`Self::rehost_rebar_set`] for several sets: all of them or none.
    pub fn rehost_rebar_sets(&mut self, ids: &[i64], kind: &str, host: i64) -> Result<(), Error> {
        let ids = unique(ids);
        if ids.is_empty() {
            return no("set_missing");
        }
        let before = self.rebar_built()?;
        self.op("rebar_edit", |db| {
            let beside = neighbours(db, &[(kind.to_string(), host)])?;
            let mut inv = Inv::default();
            for &id in &ids {
                let s = place(db, &set_of(db, id)?, kind, host)?;
                if crate::groups::is_pinned_in(db, "rebar_set", id)? {
                    return Err(Error::Invalid(crate::groups::PINNED_MSG.into()));
                }
                inv = inv.restore(db, "rebar_set", "id", id)?;
                let (a, b) = match s.layout {
                    RebarLayout::Free { a, b, .. } => (Some(a), Some(b)),
                    _ => (None, None),
                };
                db.execute(
                    "UPDATE rebar_set SET host_kind=?2, host=?3, ax=?4, ay=?5, az=?6, bx=?7, \
                     by=?8, bz=?9 WHERE id=?1",
                    params![
                        id,
                        kind,
                        host,
                        a.map(|p| p.0),
                        a.map(|p| p.1),
                        a.map(|p| p.2),
                        b.map(|p| p.0),
                        b.map(|p| p.1),
                        b.map(|p| p.2),
                    ],
                )?;
            }
            let built = build(db)?;
            let placed = ids.iter().map(|&id| (id, id)).collect();
            judge(&before.issues, &built.issues, &placed, &beside)?;
            Ok(((), ids[0], inv.then(register_fresh(db, &built)?)))
        })
    }

    /// Copies a set to another host (one undo step); returns the new set.
    pub fn copy_rebar_set(&mut self, id: i64, kind: &str, host: i64) -> Result<i64, Error> {
        let v = self.copy_rebar_sets(&[id], &[(kind.to_string(), host)])?;
        v.first().copied().map_or_else(|| no("set_missing"), Ok)
    }

    /// [`Self::copy_rebar_set`] for several sets and hosts: all of them or none. An own mark is
    /// kept unless the bars of the copy differ from the bars that carry it.
    pub fn copy_rebar_sets(
        &mut self,
        ids: &[i64],
        hosts: &[(String, i64)],
    ) -> Result<Vec<i64>, Error> {
        let ids = unique(ids);
        if ids.is_empty() {
            return no("set_missing");
        }
        if hosts.is_empty() {
            return no("not_host");
        }
        let before = self.rebar_built()?;
        self.op("rebar_add", |db| {
            let beside = neighbours(db, hosts)?;
            let (mut inv, mut made) = (Inv::default(), vec![]);
            let mut placed = HashMap::new();
            for (kind, host) in hosts {
                for &id in &ids {
                    let copy = put(db, None, &place(db, &set_of(db, id)?, kind, *host)?)?;
                    inv = inv.delete("rebar_set", "id", copy);
                    placed.insert(copy, id);
                    made.push(copy);
                }
            }
            let mut built = build(db)?;
            judge(&before.issues, &built.issues, &placed, &beside)?;
            let clash: Vec<i64> = built
                .issues
                .iter()
                .filter(|(id, code)| *code == "mark_conflict" && placed.contains_key(id))
                .map(|i| i.0)
                .collect();
            if !clash.is_empty() {
                for id in clash {
                    db.execute("UPDATE rebar_set SET mark=NULL WHERE id=?1", [id])?;
                }
                built = build(db)?;
            }
            let first = made[0];
            Ok((made, first, inv.then(register_fresh(db, &built)?)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BeamJoin, BeamSpec, Just, LayerSpec, SlabSpec};

    struct Fx {
        m: Model,
        level: i64,
    }

    fn fx() -> Fx {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        Fx { m, level }
    }

    impl Fx {
        /// A straight beam of section `b` x `h` along x at plan y.
        fn beam(&mut self, name: &str, (b, h): (f64, f64), y: f64, len: f64) -> i64 {
            let t = self
                .m
                .add_member_type(name, &Shape::Rect { b, h }, "Concrete")
                .unwrap();
            let spec = BeamSpec {
                top_level: None,
                level: self.level,
                member_type: t,
                a: (0.0, y, 3.0),
                b: (len, y, 3.0),
                bulge: 0.0,
                yjust: Just::Center,
                zjust: Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            };
            self.m.add_beam(&spec).unwrap()
        }

        fn slab(&mut self, stype: i64, (x, y): (f64, f64), (w, d): (f64, f64)) -> i64 {
            let outer = vec![(x, y), (x + w, y), (x + w, y + d), (x, y + d)];
            let s = SlabSpec {
                level: self.level,
                slab_type: stype,
                offset: 0.0,
                outer,
                holes: vec![],
            };
            self.m.add_slab(&s).unwrap()
        }

        fn slab_type(&mut self, thickness: f64) -> i64 {
            let layer = LayerSpec {
                material: "Concrete".into(),
                thickness,
            };
            self.m
                .add_slab_type(&format!("RC {thickness}"), &[layer])
                .unwrap()
        }

        fn rtype(&self, mm: i64) -> i64 {
            let all = self.m.rebar_types().unwrap();
            all.iter()
                .find(|t| (t.d * 1000.0).round() as i64 == mm)
                .unwrap()
                .id
        }

        fn set(&mut self, kind: &str, host: i64, mm: i64, layout: RebarLayout) -> i64 {
            let rtype = self.rtype(mm);
            let s = RebarSetSpec {
                host_kind: kind.into(),
                host,
                rtype,
                layout,
                mark: None,
            };
            self.m.add_rebar_sets(&[s]).unwrap()[0]
        }

        fn bars(&self, set: i64) -> Vec<RebarBar> {
            let all = self.m.rebar_bars(None).unwrap();
            all.into_iter().filter(|b| b.set == set).collect()
        }

        fn state(&self) -> (u64, u64) {
            (self.m.content_hash().unwrap(), self.m.change_head())
        }

        /// The action is refused with the code, and the model is as it was.
        fn refused<T: std::fmt::Debug>(
            &mut self,
            code: &str,
            f: impl FnOnce(&mut Model) -> Result<T, Error>,
        ) {
            let before = self.state();
            let e = f(&mut self.m).expect_err(code);
            assert_eq!(rebar_host_refusal(&e), Some(code), "{e}");
            assert_eq!(self.state(), before, "{code}: the model changed");
        }
    }

    fn ties() -> RebarLayout {
        RebarLayout::Stirrup {
            rule: PathLayout::MaxSpacing(0.2),
            hook: Hook::None,
        }
    }

    fn long(count: usize) -> RebarLayout {
        RebarLayout::Long {
            pos: LongPos::Bottom,
            count,
            shape: ShapeCode::Straight,
            hooks: (Hook::None, Hook::None),
            leg: 0.0,
        }
    }

    fn mesh(minor_type: i64) -> RebarLayout {
        RebarLayout::Area {
            faces: Faces::Both,
            angle: 0.0,
            spacing: 0.2,
            minor_type,
            minor_spacing: 0.2,
        }
    }

    #[test]
    fn a_moved_set_is_rebuilt_in_the_new_host_with_its_cover() {
        let mut f = fx();
        let (from, to) = (
            f.beam("A", (0.3, 0.5), 0.0, 6.0),
            f.beam("B", (0.3, 0.5), 10.0, 4.0),
        );
        f.m.set_rebar_covers(&[("beam".into(), to)], &[("side".into(), 0.05)])
            .unwrap();
        let set = f.set("beam", from, 8, ties());
        assert_eq!(f.bars(set).len(), 31);
        assert!((f.bars(set)[0].dims[0] - 0.24).abs() < 1e-9);
        let before = f.m.content_hash().unwrap();

        f.m.rehost_rebar_set(set, "beam", to).unwrap();
        let bars = f.bars(set);
        assert!(bars
            .iter()
            .all(|b| b.host == to && (b.bar.o.y - 10.0).abs() < 0.2));
        // 4 m less 2 x 34 mm: 19.66 steps of 200 mm, so 20 steps and 21 stirrups
        assert_eq!(bars.len(), 21);
        assert!(
            (bars[0].dims[0] - 0.2).abs() < 1e-9,
            "side cover 50 mm: {:?}",
            bars[0].dims
        );
        assert!(f.m.rebar_sets_of("beam", Some(from)).unwrap().is_empty());

        f.m.undo().unwrap();
        assert_eq!(f.m.content_hash().unwrap(), before);
        assert_eq!(f.bars(set).len(), 31);
    }

    #[test]
    fn a_copy_leaves_the_source_and_reaches_every_host_in_one_undo() {
        let mut f = fx();
        let from = f.beam("A", (0.3, 0.5), 0.0, 6.0);
        let to = [
            f.beam("B", (0.3, 0.5), 10.0, 6.0),
            f.beam("C", (0.4, 0.6), 20.0, 5.0),
        ];
        let sets = [
            f.set("beam", from, 8, ties()),
            f.set("beam", from, 16, long(3)),
        ];
        let before = f.m.content_hash().unwrap();
        let hosts = to.map(|h| ("beam".to_string(), h));

        let made = f.m.copy_rebar_sets(&sets, &hosts).unwrap();
        assert_eq!(made.len(), 4);
        assert_eq!(f.m.rebar_sets_of("beam", Some(from)).unwrap().len(), 2);
        for h in to {
            assert_eq!(f.m.rebar_sets_of("beam", Some(h)).unwrap().len(), 2);
        }
        assert!(made.iter().all(|s| !f.bars(*s).is_empty()));
        assert!(f.m.rebar_issues().unwrap().is_empty());

        f.m.undo().unwrap();
        assert_eq!(f.m.content_hash().unwrap(), before);
    }

    #[test]
    fn a_host_that_cannot_take_the_bars_refuses_and_nothing_changes() {
        let mut f = fx();
        let st = f.slab_type(0.2);
        let (a, small) = (
            f.beam("A", (0.3, 0.5), 0.0, 6.0),
            f.beam("S", (0.06, 0.06), 10.0, 6.0),
        );
        let (s1, s2) = (
            f.slab(st, (0.0, 20.0), (4.0, 3.0)),
            f.slab(st, (10.0, 20.0), (4.0, 3.0)),
        );
        let tie = f.set("beam", a, 8, ties());
        let minor = f.rtype(10);
        let net = f.set("slab", s1, 10, mesh(minor));
        let free = RebarLayout::Free {
            a: (0.5, 0.0, 0.0),
            b: (2.5, 0.0, 0.0),
            hooks: (Hook::None, Hook::None),
        };
        let bar = f.set("beam", a, 12, free);

        f.refused("same_host", |m| m.rehost_rebar_set(tie, "beam", a));
        f.refused("host_missing", |m| m.rehost_rebar_set(tie, "beam", 9999));
        f.refused("not_host", |m| m.rehost_rebar_set(tie, "roof", 1));
        f.refused("set_missing", |m| m.rehost_rebar_set(9999, "beam", small));
        f.refused("layout", |m| m.rehost_rebar_set(tie, "slab", s1));
        f.refused("layout", |m| m.copy_rebar_set(net, "beam", a));
        f.refused("free_axes", |m| m.rehost_rebar_set(bar, "slab", s1));
        f.refused("too_small", |m| m.rehost_rebar_set(tie, "beam", small));
        f.refused("too_small", |m| m.copy_rebar_set(tie, "beam", small));
        // one bad host of two: none gets a copy
        f.refused("layout", |m| {
            m.copy_rebar_sets(&[net], &[("slab".into(), s2), ("beam".into(), a)])
        });

        f.m.pin(&[("rebar_set", tie)]).unwrap();
        let before = f.state();
        let e = f.m.rehost_rebar_set(tie, "beam", small).unwrap_err();
        assert!(e.to_string().contains(crate::groups::PINNED_MSG), "{e}");
        assert_eq!(f.state(), before);

        assert_eq!(
            f.m.rebar_host_block(&[tie], "slab", s1).as_deref(),
            Some("layout")
        );
        assert_eq!(f.m.rebar_host_block(&[net], "slab", s2), None);
    }

    #[test]
    fn thick_stirrups_do_not_push_out_the_bars_already_there() {
        let mut f = fx();
        let (a, narrow) = (
            f.beam("A", (0.3, 0.5), 0.0, 6.0),
            f.beam("N", (0.102, 0.102), 10.0, 6.0),
        );
        let there = f.set("beam", narrow, 40, long(1));
        assert_eq!(f.bars(there).len(), 1);
        let tie = f.set("beam", a, 6, ties());
        f.refused("neighbour", |m| m.rehost_rebar_set(tie, "beam", narrow));
        assert_eq!(f.bars(there).len(), 1);
    }

    #[test]
    fn a_free_bar_keeps_its_place_from_the_corner_of_the_slab() {
        let mut f = fx();
        let st = f.slab_type(0.2);
        let (s1, s2) = (
            f.slab(st, (0.0, 0.0), (4.0, 3.0)),
            f.slab(st, (10.0, 5.0), (4.0, 3.0)),
        );
        let free = RebarLayout::Free {
            a: (1.0, 1.0, 0.1),
            b: (3.0, 1.0, 0.1),
            hooks: (Hook::None, Hook::None),
        };
        let set = f.set("slab", s1, 12, free);
        let o = f.bars(set)[0].bar.o;
        f.m.rehost_rebar_set(set, "slab", s2).unwrap();
        let d = f.bars(set)[0].bar.o - o;
        assert!((d - v3(10.0, 5.0, 0.0)).len() < 1e-6, "{d:?}");
    }

    #[test]
    fn a_free_bar_moved_to_a_strip_footing_lies_along_it() {
        let mut f = fx();
        let st = f.slab_type(0.2);
        let slab = f.slab(st, (10.0, 5.0), (4.0, 3.0));
        // 5 m long, 1.2 m wide, along (0.6, 0.8) from (1, 1), bottom at -1.0
        let strip = crate::StripFootingSpec {
            level: f.level,
            wall: None,
            a: (1.0, 1.0),
            b: (4.0, 5.0),
            bulge: 0.0,
            width: 1.2,
            depth: 0.4,
            ecc: 0.0,
            top_offset: -0.6,
            material: "Concrete".into(),
        };
        let strip = f.m.add_strip_footings(&[strip]).unwrap()[0];
        // 1 m along and 0.6 m across from the corner of the slab: the middle of the strip
        let free = RebarLayout::Free {
            a: (11.0, 5.6, 0.1),
            b: (13.0, 5.6, 0.1),
            hooks: (Hook::None, Hook::None),
        };
        let set = f.set("slab", slab, 12, free);
        f.m.rehost_rebar_set(set, "strip_footing", strip).unwrap();
        let all = f.m.rebar_meshes(None, Some(12)).unwrap();
        let pts: Vec<V3> = all.into_iter().filter(|x| x.0 == set).flat_map(|x| x.1.positions).collect();
        assert!(!pts.is_empty());
        for q in pts {
            let (x, y) = (q.x - 1.0, q.y - 1.0);
            let (u, v) = (0.6 * x + 0.8 * y, 0.6 * y - 0.8 * x);
            assert!(u > 0.98 && u < 4.02 && v.abs() < 0.01, "{q:?}");
            assert!((q.z + 0.9).abs() < 0.01, "{q:?}");
        }
    }

    #[test]
    fn an_own_mark_goes_with_a_copy_only_when_the_bars_are_the_same() {
        let mut f = fx();
        let a = f.beam("A", (0.3, 0.5), 0.0, 6.0);
        let (same, longer) = (
            f.beam("B", (0.3, 0.5), 10.0, 6.0),
            f.beam("C", (0.3, 0.5), 20.0, 8.0),
        );
        let set = f.set("beam", a, 16, long(2));
        let mut spec = f.m.rebar_set(set).unwrap().unwrap();
        spec.mark = Some("B1".into());
        f.m.update_rebar_set(set, &spec).unwrap();
        let mark = |f: &Fx, id| f.m.rebar_set(id).unwrap().unwrap().mark;
        let c1 = f.m.copy_rebar_set(set, "beam", same).unwrap();
        let c2 = f.m.copy_rebar_set(set, "beam", longer).unwrap();
        assert_eq!(mark(&f, c1).as_deref(), Some("B1"));
        assert_eq!(mark(&f, c2), None);
        assert!(f.m.rebar_issues().unwrap().is_empty());
    }
}
