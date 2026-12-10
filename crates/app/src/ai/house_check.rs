// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sanity checks for a house the AI built in one request, independent of the norm pack: room
//! sizes inside sane bounds, stair rise, going and headroom, and a stair joining every storey
//! that has rooms. Metres and square metres.

use ddc_model::checks::norm_kinds::PlanFacts;
use ddc_model::checks::norm_pack::NormPack;
use ddc_model::Model;

type ElKey = (String, i64);

/// Smallest area of any room, and of the kinds that people live in.
pub const AREA_MIN: f64 = 2.0;
pub const KIND_AREA_MIN: [(&str, f64); 3] = [("bedroom", 6.0), ("living", 10.0), ("kitchen", 4.0)];
/// Largest single room a house plausibly has.
pub const AREA_MAX: f64 = 120.0;
pub const HEIGHT_MIN: f64 = 2.2;
pub const HEIGHT_MAX: f64 = 6.0;
pub const RISER: (f64, f64) = (0.12, 0.21);
pub const TREAD: (f64, f64) = (0.22, 0.35);
/// Step rule 2 x riser + tread.
pub const PACE: (f64, f64) = (0.55, 0.70);
pub const HEADROOM_MIN: f64 = 2.0;
/// Elevations closer than this are one storey.
const EPS: f64 = 1e-3;

#[derive(Clone, Debug, PartialEq)]
pub struct RoomF {
    pub key: ElKey,
    pub name: String,
    pub kind: String,
    pub area: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StairF {
    pub key: ElKey,
    pub riser: Option<f64>,
    pub tread: Option<f64>,
    pub headroom: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HouseF {
    pub rooms: Vec<RoomF>,
    pub stairs: Vec<StairF>,
    /// (elevation, level name, room) for every room.
    pub storeys: Vec<(f64, String, ElKey)>,
    /// (bottom, top) elevations every stair spans.
    pub spans: Vec<(f64, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub rule: &'static str,
    pub hard: bool,
    /// Elements the note is about.
    pub keys: Vec<ElKey>,
    /// For two storeys no stair joins: `keys[..k]` are the rooms below, `keys[k..]` above.
    pub split: Option<usize>,
    pub text: String,
}

impl Note {
    /// Whether the note is about what `mine` owns: one of its elements, or for unjoined storeys
    /// a room on each of the two, so a later call on one storey is not told about the house.
    pub fn touches(&self, mine: impl Fn(&[ElKey]) -> bool) -> bool {
        match self.split {
            Some(k) => mine(&self.keys[..k]) && mine(&self.keys[k..]),
            None => mine(&self.keys),
        }
    }
}

fn label(r: &RoomF) -> String {
    let name = if r.name.is_empty() {
        String::new()
    } else {
        format!(" ({})", r.name)
    };
    format!("room#{}{name}", r.key.1)
}

/// Every finding, rooms first, then stairs, then storeys no stair joins.
pub fn findings(h: &HouseF) -> Vec<Note> {
    let mut out = vec![];
    let mut note = |rule, hard, keys: Vec<ElKey>, text: String| {
        out.push(Note {
            rule,
            hard,
            keys,
            split: None,
            text,
        })
    };
    for r in &h.rooms {
        let (min, what) = KIND_AREA_MIN
            .iter()
            .find(|k| k.0 == r.kind)
            .map_or((AREA_MIN, "a room".to_string()), |k| {
                (k.1, format!("a {}", k.0))
            });
        if r.area < min {
            note(
                "room.area_min",
                false,
                vec![r.key.clone()],
                format!(
                    "{} is {:.1} m2, small for {what} (at least {min:.1} m2)",
                    label(r),
                    r.area
                ),
            );
        } else if r.area > AREA_MAX {
            note(
                "room.area_max",
                false,
                vec![r.key.clone()],
                format!(
                    "{} is {:.1} m2, large for one room of a house (at most {AREA_MAX:.0} m2)",
                    label(r),
                    r.area
                ),
            );
        }
        if r.height > 0.0 && !(HEIGHT_MIN..=HEIGHT_MAX).contains(&r.height) {
            note(
                "room.height",
                false,
                vec![r.key.clone()],
                format!(
                    "{} is {:.2} m high, outside {HEIGHT_MIN:.2}..{HEIGHT_MAX:.2} m",
                    label(r),
                    r.height
                ),
            );
        }
    }
    for s in &h.stairs {
        let id = format!("stair#{}", s.key.1);
        if let Some(x) = s.riser.filter(|x| !(RISER.0..=RISER.1).contains(x)) {
            note(
                "stair.riser",
                true,
                vec![s.key.clone()],
                format!(
                    "{id} riser {x:.3} m, outside {:.2}..{:.2} m",
                    RISER.0, RISER.1
                ),
            );
        }
        if let Some(x) = s.tread.filter(|x| !(TREAD.0..=TREAD.1).contains(x)) {
            note(
                "stair.tread",
                true,
                vec![s.key.clone()],
                format!(
                    "{id} tread {x:.3} m, outside {:.2}..{:.2} m",
                    TREAD.0, TREAD.1
                ),
            );
        }
        if let (Some(r), Some(t)) = (s.riser, s.tread) {
            let p = 2.0 * r + t;
            if !(PACE.0..=PACE.1).contains(&p) {
                note(
                    "stair.pace",
                    false,
                    vec![s.key.clone()],
                    format!(
                        "{id} 2 x riser + tread is {p:.3} m, outside {:.2}..{:.2} m",
                        PACE.0, PACE.1
                    ),
                );
            }
        }
        if let Some(x) = s.headroom.filter(|x| *x < HEADROOM_MIN) {
            note(
                "stair.headroom",
                true,
                vec![s.key.clone()],
                format!("{id} headroom {x:.2} m, under {HEADROOM_MIN:.2} m"),
            );
        }
    }
    // (elevation, name, rooms) of every storey with rooms, lowest first
    let mut st: Vec<(f64, String, Vec<ElKey>)> = vec![];
    for (z, name, key) in &h.storeys {
        match st.iter_mut().find(|s| (s.0 - z).abs() < EPS) {
            Some(s) => s.2.push(key.clone()),
            None => st.push((*z, name.clone(), vec![key.clone()])),
        }
    }
    st.sort_by(|a, b| a.0.total_cmp(&b.0));
    for w in st.windows(2) {
        if !h
            .spans
            .iter()
            .any(|s| s.0 <= w[0].0 + EPS && s.1 >= w[1].0 - EPS)
        {
            let keys: Vec<ElKey> = w[0].2.iter().chain(&w[1].2).cloned().collect();
            out.push(Note {
                rule: "stair.storeys",
                hard: true,
                keys,
                split: Some(w[0].2.len()),
                text: format!("no stair joins levels {:?} and {:?}", w[0].1, w[1].1),
            });
        }
    }
    out
}

/// The house facts of the model; room kinds come from `pack`.
pub fn facts(m: &Model, pack: &NormPack) -> Option<HouseF> {
    let f = PlanFacts::from_model(m, pack).ok()?;
    let mut q = m
        .sql()
        .prepare("SELECT id, name, elevation FROM level")
        .ok()?;
    let levels: Vec<(i64, String, f64)> = q
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, f64>(2)?,
            ))
        })
        .ok()?
        .filter_map(Result::ok)
        .collect();
    let mut q = m
        .sql()
        .prepare("SELECT a.elevation, b.elevation FROM stair s JOIN level a ON a.id=s.level JOIN level b ON b.id=s.top_level")
        .ok()?;
    let spans: Vec<(f64, f64)> = q
        .query_map([], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    let mut storeys = vec![];
    for r in &f.rooms {
        if let Some(l) = levels.iter().find(|l| l.0 == r.level) {
            storeys.push((l.2, l.1.clone(), r.key.clone()));
        }
    }
    Some(HouseF {
        rooms: f
            .rooms
            .iter()
            .map(|r| RoomF {
                key: r.key.clone(),
                name: r.name.clone(),
                kind: r.kind.clone(),
                area: r.area,
                height: r.height,
            })
            .collect(),
        stairs: f
            .stairs
            .iter()
            .map(|s| StairF {
                key: s.key.clone(),
                riser: s.vals.get("riser").copied(),
                tread: s.vals.get("tread").copied(),
                headroom: s.vals.get("headroom").copied(),
            })
            .collect(),
        storeys,
        spans,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: i64, kind: &str, area: f64, height: f64) -> RoomF {
        RoomF {
            key: ("room".into(), id),
            name: format!("R{id}"),
            kind: kind.into(),
            area,
            height,
        }
    }

    fn stair(id: i64, riser: f64, tread: f64, headroom: Option<f64>) -> StairF {
        StairF {
            key: ("stair".into(), id),
            riser: Some(riser),
            tread: Some(tread),
            headroom,
        }
    }

    /// Two storeys, sound rooms, one comfortable stair joining them.
    fn good() -> HouseF {
        HouseF {
            rooms: vec![
                room(1, "living", 24.0, 2.7),
                room(2, "kitchen", 9.0, 2.7),
                room(3, "bedroom", 13.0, 2.6),
                room(4, "", 4.5, 2.6),
            ],
            stairs: vec![stair(10, 0.175, 0.27, Some(2.3))],
            storeys: vec![
                (0.0, "Ground".into(), ("room".into(), 1)),
                (0.0, "Ground".into(), ("room".into(), 2)),
                (3.0, "Upper".into(), ("room".into(), 3)),
                (3.0, "Upper".into(), ("room".into(), 4)),
            ],
            spans: vec![(0.0, 3.0)],
        }
    }

    fn rules(h: &HouseF) -> Vec<&'static str> {
        findings(h).iter().map(|n| n.rule).collect()
    }

    #[test]
    fn a_sound_two_storey_house_has_no_findings() {
        assert_eq!(findings(&good()), vec![]);
    }

    #[test]
    fn a_tiny_bedroom_and_a_hall_sized_room_are_named() {
        let mut h = good();
        h.rooms[2].area = 4.0;
        h.rooms[0].area = 180.0;
        let n = findings(&h);
        assert_eq!(
            n.iter().map(|n| n.rule).collect::<Vec<_>>(),
            ["room.area_max", "room.area_min"]
        );
        assert_eq!(n[1].keys, vec![("room".to_string(), 3)]);
        assert!(
            n[1].text.contains("bedroom") && n[1].text.contains("6.0"),
            "{}",
            n[1].text
        );
        h.rooms[3].area = 1.0;
        assert_eq!(
            rules(&h).iter().filter(|r| **r == "room.area_min").count(),
            2
        );
    }

    #[test]
    fn a_room_too_low_or_too_high_is_named() {
        let mut h = good();
        h.rooms[1].height = 1.9;
        h.rooms[2].height = 7.5;
        assert_eq!(rules(&h), ["room.height", "room.height"]);
    }

    #[test]
    fn a_steep_stair_fires_riser_tread_and_pace() {
        let mut h = good();
        h.stairs[0] = stair(10, 0.24, 0.36, Some(2.3));
        assert_eq!(rules(&h), ["stair.riser", "stair.tread", "stair.pace"]);
        assert!(findings(&h)
            .iter()
            .all(|n| n.keys == vec![("stair".to_string(), 10)]));
    }

    #[test]
    fn low_headroom_is_hard_and_no_slab_over_is_quiet() {
        let mut h = good();
        h.stairs[0].headroom = Some(1.8);
        let n = findings(&h);
        assert_eq!(n.len(), 1);
        assert!(n[0].hard && n[0].rule == "stair.headroom", "{n:?}");
        h.stairs[0].headroom = None;
        assert_eq!(findings(&h), vec![]);
    }

    #[test]
    fn every_storey_needs_a_stair_from_the_one_below() {
        let mut h = good();
        h.storeys.push((6.0, "Attic".into(), ("room".into(), 5)));
        let n = findings(&h);
        assert_eq!(n.len(), 1, "{n:?}");
        assert_eq!(n[0].rule, "stair.storeys");
        assert!(
            n[0].hard && n[0].text.contains("\"Upper\" and \"Attic\""),
            "{}",
            n[0].text
        );
        let key = |i: i64| ("room".to_string(), i);
        assert_eq!(n[0].keys, vec![key(3), key(4), key(5)]);
        assert_eq!(n[0].split, Some(2));
        // a call that built rooms on both storeys hears of it; one on a single storey does not
        assert!(n[0].touches(|els: &[ElKey]| els.contains(&key(4)) || els.contains(&key(5))));
        assert!(!n[0].touches(|els: &[ElKey]| els.contains(&key(5))));
        assert!(!n[0].touches(|els: &[ElKey]| els.contains(&key(1))));
        h.spans.push((3.0, 6.0));
        assert_eq!(findings(&h), vec![]);
        h.spans = vec![(0.0, 6.0)];
        assert_eq!(
            findings(&h),
            vec![],
            "one stair through both storeys joins them"
        );
        h.spans.clear();
        assert_eq!(rules(&h), ["stair.storeys", "stair.storeys"]);
    }

    #[test]
    fn a_one_storey_house_needs_no_stair() {
        let mut h = good();
        h.storeys.retain(|s| s.0 == 0.0);
        h.stairs.clear();
        h.spans.clear();
        assert_eq!(findings(&h), vec![]);
    }
}
