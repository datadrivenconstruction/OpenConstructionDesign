// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What `define_family` answers about the family it has just built: measured facts and findings
//! (`ddc_geom::component::facts`) and, for a model that sees pictures, one small picture of it
//! from four sides. The model judges its own work in the same call.

use super::fmt;
use super::session::{encode_png, Core, Done};
use ddc_ai::ImageData;
use ddc_geom::cancel;
use ddc_geom::component::facts::{facts, Facts, PartFact};
use ddc_geom::component::thumb;
use ddc_geom::component::{Family, Hosting, Lod};
use ddc_geom::math::v3;
use serde_json::{json, Value as J};
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// One of the four views, pixels.
pub const VIEW_PX: u32 = 224;
/// Parts listed with their boxes; further ones are counted.
const PARTS_LISTED: usize = 40;
/// Types listed with the parts that differ from the first type.
const TYPES_LISTED: usize = 4;
/// Time the measuring may take, and then the picture; the family is finished before and stays.
const MEASURE: Duration = Duration::from_secs(8);
const PICTURE: Duration = Duration::from_secs(4);
/// Room the facts leave in the reply.
const SPARE: usize = 200;

const TINTS: [[u8; 3]; 9] = [
    [196, 178, 152],
    [120, 142, 168],
    [172, 108, 92],
    [132, 152, 112],
    [214, 190, 110],
    [142, 120, 160],
    [104, 156, 154],
    [202, 142, 112],
    [150, 150, 150],
];

fn mm(v: f64) -> J {
    let x = (v * 1e4).round() / 10.0;
    if x.fract() == 0.0 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

fn size(bx: &[[f64; 3]; 2]) -> J {
    json!([
        mm(bx[1][0] - bx[0][0]),
        mm(bx[1][1] - bx[0][1]),
        mm(bx[1][2] - bx[0][2])
    ])
}

fn litres(v: f64) -> J {
    fmt::qty(v * 1e3)
}

/// The facts as the reply carries them; `keep` 2: all, 1: without the parts of further types,
/// 0: findings and sizes only.
pub fn to_json(f: &Facts, keep: u8) -> J {
    let mut o = json!({"side": f.side, "check": f.check.iter().map(|c| fmt::clip(c, 400)).collect::<Vec<_>>()});
    if !f.skipped.is_empty() {
        o["not_measured"] = json!(format!(
            "the limit of time or work was reached before: {}. The family itself is complete",
            fmt::clip(&f.skipped.join("; "), 400)
        ));
    }
    if f.check_more > 0 {
        o["check_more"] = json!(f.check_more);
    }
    let types: Vec<J> = f
        .types
        .iter()
        .map(|t| match &t.broken {
            Some(e) => json!({"type": fmt::text(&t.name), "breaks": fmt::clip(e, 300)}),
            None => {
                json!({"type": fmt::text(&t.name), "size": size(&t.bx), "litres": litres(t.volume)})
            }
        })
        .collect();
    o["types"] = json!(types);
    if f.types_more > 0 {
        o["types_more"] = json!(f.types_more);
    }
    let Some(first) = f.types.iter().find(|t| t.broken.is_none()) else {
        return o;
    };
    if keep == 0 {
        return o;
    }
    let row = |p: &PartFact| {
        let [a, b] = p.bx;
        json!([
            fmt::text(&p.name),
            p.copies,
            mm(a[0]),
            mm(b[0]),
            mm(a[1]),
            mm(b[1]),
            mm(a[2]),
            mm(b[2]),
            litres(p.volume)
        ])
    };
    o["parts"] = json!({
        "type": fmt::text(&first.name),
        "cols": "name, copies, x from, x to, y from, y to, z from, z to, litres; copies together, mm",
        "rows": first.parts.iter().take(PARTS_LISTED).map(row).collect::<Vec<_>>(),
    });
    if first.parts.len() > PARTS_LISTED {
        o["parts"]["more"] = json!(first.parts.len() - PARTS_LISTED);
    }
    if keep > 1 {
        let mut other = serde_json::Map::new();
        for t in f
            .types
            .iter()
            .filter(|t| t.name != first.name && t.broken.is_none())
            .take(TYPES_LISTED)
        {
            let mut d = serde_json::Map::new();
            for p in t.parts.iter().take(PARTS_LISTED) {
                let same = first.parts.iter().any(|q| {
                    q.name == p.name && q.copies == p.copies && size(&q.bx) == size(&p.bx)
                });
                if !same {
                    let s = size(&p.bx);
                    let v = if p.copies > 1 {
                        json!([s, format!("{} copies", p.copies)])
                    } else {
                        s
                    };
                    d.insert(fmt::text(&p.name), v);
                }
            }
            other.insert(fmt::text(&t.name), J::Object(d));
        }
        if !other.is_empty() {
            o["parts_changed"] = J::Object(other);
        }
    }
    o
}

/// Four views of the first type in one picture, 2 by 2, and what they are.
pub fn four_sides(f: &Family) -> Option<(Vec<u8>, u32, u32, String)> {
    let vals = f
        .types
        .first()
        .map(|t| t.values.clone())
        .unwrap_or_default();
    let r = f.resolve(&vals, &[]).ok()?;
    let (b, coarse) = f.build_view(&r, Lod::Fine).ok()?;
    if b.mesh.triangles.is_empty() {
        return None;
    }
    let mut names: Vec<&str> = vec![];
    let tint: Vec<([u8; 3], bool)> = b
        .parts
        .iter()
        .map(|p| {
            let k = names
                .iter()
                .position(|n| *n == p.material)
                .unwrap_or_else(|| {
                    names.push(&p.material);
                    names.len() - 1
                });
            let low = p.material.to_lowercase();
            let clear = low.contains("glass") && !low.contains("black") && !low.contains("opal");
            (
                if clear {
                    [170, 205, 225]
                } else {
                    TINTS[k % TINTS.len()]
                },
                clear,
            )
        })
        .collect();
    let paint = |k: u32| tint.get(k as usize).copied().unwrap_or((TINTS[0], false));
    // a product on a wall shows its face to the room, y > 0
    let room = f.hosting == Hosting::Wall && !f.solids.iter().any(|s| f.opens_wall(s));
    let s = if room { -1.0 } else { 1.0 };
    let looks = [
        v3(0.0, s, 0.0),
        v3(-1.0, 0.0, 0.0),
        v3(0.0, 0.0, -1.0),
        v3(-s, s, -0.8),
    ];
    let n = VIEW_PX as usize;
    let w = 2 * n;
    let mut img = vec![0u8; w * w * 4];
    for (i, look) in looks.into_iter().enumerate() {
        let cell = thumb::render_along(&b.mesh, VIEW_PX, look, &paint);
        super::self_check::paint_cell(
            &mut img,
            w,
            ((i % 2) * n, (i / 2) * n),
            n,
            Some(&cell),
            false,
        );
    }
    let text = if room {
        "four views of the first type: top left front (from the room, y > 0), top right from the side (from x > 0: the wall is at the left), bottom left from above (the wall is at the bottom), bottom right 3D from the room; each fitted on its own, one colour per material"
    } else {
        "four views of the first type: top left from y < 0, top right from x > 0, bottom left from above (y up), bottom right 3D; each fitted on its own, one colour per material"
    };
    let mut text = text.to_string();
    if coarse {
        text += "; too many triangles for the fine level, so this picture and the 3D view show it coarser: round parts have fewer sides and parts of the finer levels are left out; the model and its exports keep them";
    }
    Some((img, w as u32, w as u32, text))
}

/// `run` on a time of its own inside the call's: when that runs out only `run` stops.
fn apart<R>(time: Duration, run: impl FnOnce() -> R) -> (R, bool) {
    let t = cancel::current()
        .unwrap_or_default()
        .part(Instant::now() + time);
    let r = cancel::scope(&t, run);
    (r, !t.heard())
}

/// Adds the facts of the family just drafted, and its picture, to the reply.
/// `expect`: what the request measures (`facts::expect`); each miss is told so the model mends it.
pub(super) fn add(c: &Core, name: &str, done: &mut Done, expect: Option<&J>) {
    add_in(c, name, done, MEASURE, PICTURE, expect);
}

/// Most misses of `expect` told at once.
const MISSES_TOLD: usize = 12;

fn expect_json(f: &Family, spec: &J, measure: Duration) -> J {
    match apart(measure, || {
        ddc_geom::component::facts::expect::check(f, spec)
    }) {
        (s, true) => {
            let told: Vec<String> = s
                .misses
                .iter()
                .take(MISSES_TOLD)
                .map(|m| m.chars().take(160).collect())
                .collect();
            let mut j = json!({"met": s.met, "of": s.total, "misses": told});
            if s.misses.len() > MISSES_TOLD {
                j["more"] = json!(s.misses.len() - MISSES_TOLD);
            }
            j
        }
        (_, false) => json!("not checked: no time left; send the family again to check it"),
    }
}

/// What the views leave out of the ridges of a helix, and how to see them; None without one.
fn ridges(m: &ddc_model::Model, f: &Family) -> Option<J> {
    let vals = f
        .types
        .first()
        .map(|t| t.values.clone())
        .unwrap_or_default();
    let r = f.resolve(&vals, &[]).ok()?;
    if !f.build_check(&r, Lod::Coarse).ok()?.helix {
        return None;
    }
    let mut l: Vec<String> = f
        .build_view(&r, Lod::Fine)
        .ok()?
        .0
        .notes
        .iter()
        .take(4)
        .map(|(s, m)| format!("{s}: {m}").chars().take(240).collect())
        .collect();
    if m.view_lod(ddc_model::ViewKey::ThreeD)
        .unwrap_or(Lod::Medium)
        != Lod::Fine
    {
        l.push("threads are drawn plain below the fine level: set the view to fine (set_view_props, view 3d, detail fine) to see them".into());
    }
    (!l.is_empty()).then(|| json!(l))
}

fn add_in(
    c: &Core,
    name: &str,
    done: &mut Done,
    measure: Duration,
    picture: Duration,
    expect: Option<&J>,
) {
    let m = &c.ed.model;
    let Some(f) = m
        .family_id(name)
        .ok()
        .flatten()
        .and_then(|id| m.family(id).ok())
    else {
        return;
    };
    let fx = apart(measure, || facts(&f)).0;
    let shown = apart(measure, || ridges(m, &f))
        .0
        .map_or(String::new(), |j| format!(",\"shown\":{j}"));
    let room = c
        .max_chars
        .saturating_sub(done.reply.text.chars().count() + shown.chars().count() + SPARE);
    let Some(facts) = (0..=2u8)
        .rev()
        .map(|k| to_json(&fx, k))
        .find(|j| j.to_string().chars().count() <= room)
    else {
        return;
    };
    let mut tail = format!("\"facts\":{facts}{shown}");
    if let Some(e) = expect {
        tail += &format!(",\"expect\":{}", expect_json(&f, e, measure));
    }
    if c.images && c.allow_snapshots.load(std::sync::atomic::Ordering::Relaxed) {
        match apart(picture, || four_sides(&f)) {
            (_, false) => tail += ",\"picture\":\"none: no time left to draw it\"",
            (Some((rgba, w, h, what)), true) => {
                if let Ok(png) = encode_png(&rgba, w, h) {
                    done.images.push(ImageData {
                        mime: "image/png",
                        bytes: Arc::new(png),
                        width: w,
                        height: h,
                    });
                    tail += &format!(",\"picture\":{}", json!(what));
                }
            }
            (None, true) => {}
        }
    }
    let t = done.reply.text.trim_end();
    if let Some(head) = t.strip_suffix('}') {
        let sep = if head.trim_end().ends_with('{') {
            ""
        } else {
            ","
        };
        done.reply.text = format!("{head}{sep}{tail}}}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fam(src: &str) -> Family {
        Family::parse(src).unwrap()
    }

    #[test]
    fn the_tool_answers_with_the_facts_and_names_a_body_behind_the_wall() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "fam_facts");
        let def = |y0: &str, y1: &str| {
            json!({"title": "Shelf", "family": {"name": format!("FactShelf{y1}"), "category": "equipment", "host": "wall", "unit": "mm",
                "params": [{"name": "W", "type": "length", "default": 800}],
                "forms": [{"name": "Board", "extrude": {"rect": [0, y0, "W", y1]}, "z": [1000, 1030]}],
                "sizes": {"params": ["W"], "rows": {"Small": [600], "Large": [1200]}}}})
        };
        let o = run.call("define_family", &def("-300mm", "0mm"));
        assert!(!o.is_error, "{}", o.text);
        let j: J = serde_json::from_str(&o.text).unwrap();
        let check = j["facts"]["check"].to_string();
        assert!(
            check.contains("behind the wall") && check.contains("y must be >= 0"),
            "{}",
            o.text
        );
        // types come in the order of their names
        assert_eq!(
            j["facts"]["types"][1]["size"],
            json!([600, 300, 30]),
            "{}",
            o.text
        );
        assert_eq!(
            j["facts"]["parts"]["rows"][0],
            json!(["Board", 1, 0, 1200, -300, 0, 1000, 1030, 10.8]),
            "{}",
            o.text
        );
        assert_eq!(
            j["facts"]["parts_changed"]["Small"]["Board"],
            json!([600, 300, 30])
        );
        let o = run.call("define_family", &def("0mm", "300mm"));
        let j: J = serde_json::from_str(&o.text).unwrap();
        assert_eq!(j["facts"]["check"], json!([]), "{}", o.text);
        let seen = !o.images.is_empty();
        assert_eq!(seen, j["picture"].is_string(), "a picture is always named");
    }

    #[test]
    fn the_answer_to_a_thread_says_how_to_see_it() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "fam_facts");
        let def = |len: u32| {
            json!({"title": "Rod", "family": {"name": format!("FactRod{len}"), "category": "generic", "unit": "mm",
                "params": [{"name": "D", "type": "length", "default": 10}, {"name": "P", "type": "length", "default": 1.5}, {"name": "L", "type": "length", "default": len}],
                "forms": [{"name": "Rod", "sweep": {"poly": [["0.4 * D", 0], ["D / 2", "0.44 * P"], ["D / 2", "0.56 * P"], ["0.4 * D", "P"]]},
                    "helix": "P", "z": [0, "L"], "core": "0.4 * D"}]}})
        };
        let mut shown = |len: u32| {
            let o = run.call("define_family", &def(len));
            assert!(!o.is_error, "{}", o.text);
            let j: J = serde_json::from_str(&o.text).unwrap();
            assert!(j["facts"].is_object(), "{}", o.text);
            j["shown"].to_string()
        };
        let s = shown(60);
        assert!(
            s.contains("set the view to fine") && !s.contains("too many"),
            "{s}"
        );
        let s = shown(3000);
        assert!(
            s.contains("2000 turns are too many to draw") && s.contains("those of the ridges"),
            "{s}"
        );
    }

    #[test]
    fn what_the_request_measures_is_checked_and_each_miss_told() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "fam_facts");
        let def = json!({"title": "Bench", "family": {"name": "FactBench", "category": "furniture", "unit": "mm",
            "params": [{"name": "W", "type": "length", "default": 1200}],
            "forms": [{"name": "Seat", "extrude": {"rect": [0, 0, "W", 400]}, "z": [430, 450], "material": "Oak"},
                {"name": "Legs", "extrude": {"rect": [0, 0, 40, 40]}, "z": [0, 430], "material": "Oak", "pattern": "array(3, 580mm, 0, 0)"}],
            "expect": {"size": [1200, 400, 450], "parts": {"leg": {"count": 4}}, "touch": [["leg", "seat"]],
                "drives": [{"set": {"W": 1500}, "size": [1500, 400, 450]}]}}});
        let o = run.call("define_family", &def);
        assert!(!o.is_error, "{}", o.text);
        let j: J = serde_json::from_str(&o.text).unwrap();
        let e = &j["expect"];
        assert_eq!(
            e["misses"],
            json!(["3 leg copies, the request says 4"]),
            "{}",
            o.text
        );
        assert_eq!(
            (e["met"].as_u64(), e["of"].as_u64()),
            (Some(10), Some(11)),
            "{}",
            o.text
        );
        // the spec is no part of the family
        assert!(!j.to_string().contains("refused"), "{}", o.text);
    }

    #[test]
    fn the_model_hears_where_a_declared_range_breaks() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "fam_range");
        let o = run.call("define_family", &json!({"title": "Block", "family": {"name": "FactRange", "category": "equipment", "unit": "mm",
            "params": [{"name": "W", "type": "length", "default": 1000, "min": 500, "max": 1500}],
            "forms": [{"name": "Body", "extrude": {"rect": [0, 0, "1500mm - W", 300]}, "z": [0, 400]}]}}));
        assert!(!o.is_error, "{}", o.text);
        assert!(
            o.text
                .contains("parameter W breaks inside its range 500 mm to 1500 mm: at 1500 mm"),
            "{}",
            o.text
        );
    }

    #[test]
    fn a_stop_in_the_measuring_keeps_the_family() {
        use ddc_geom::cancel::{checks, trip_at};
        let fx = crate::geom_props::tests::fixture();
        let def = json!({"title": "Sieve", "family": {"name": "FactSieve", "category": "equipment", "unit": "mm",
            "params": [{"name": "W", "type": "length", "default": 1000}],
            "forms": [{"name": "Plate", "extrude": {"rect": [0, 0, "W", 500]}, "z": [0, 5]},
                {"name": "Holes", "extrude": {"circle": [50, 50, 10]}, "z": [0, 5], "void": true, "pattern": "grid(10, 4, 90mm, 90mm)"}]}});
        let mut first = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "fam_stop_a");
        let n = checks();
        let whole = first.call("define_family", &def);
        let total = checks() - n;
        assert!(
            !whole.is_error && !whole.text.contains("not_measured"),
            "{}",
            whole.text
        );
        // the same call stopped at points all along: in the building it is refused and leaves
        // nothing, in the measuring the family stays and the rest is named
        let mut cut_short = 0;
        for k in 0..8 {
            let mut run =
                crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, &format!("fam_stop_{k}"));
            trip_at(Some(checks() + 1 + total * k / 8));
            let o = run.call("define_family", &def);
            trip_at(None);
            assert_eq!(
                run.items(),
                usize::from(!o.is_error),
                "stop {k}: {}",
                o.text
            );
            if o.text.contains("not_measured") {
                cut_short += 1;
                assert!(
                    o.text.contains("parameters that")
                        && o.text.contains("The family itself is complete"),
                    "{}",
                    o.text
                );
            }
        }
        assert!(cut_short > 0, "no stop fell into the measuring");
    }

    #[test]
    fn a_family_sent_again_replaces_its_draft_and_what_stands_on_it_follows() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "fam_again");
        let def = |w: i64, z: &str| {
            json!({"title": "Block", "family": {"name": "FactBlock", "category": "equipment", "unit": "mm",
                "params": [{"name": "W", "type": "length", "default": w}],
                "forms": [{"name": "Body", "extrude": {"rect": [0, 0, "W", 300]}, "z": [0, z]}]}})
        };
        let o = run.call("define_family", &def(500, "400mm"));
        assert!(!o.is_error, "{}", o.text);
        let o = run.call("create_type", &json!({"title": "Type", "cat": "comp", "name": "Std", "fields": {"family": "FactBlock"}}));
        assert!(!o.is_error, "{}", o.text);
        assert_eq!(run.items(), 2);
        // a refused one leaves the draft as it was
        assert!(run.call("define_family", &def(500, "0mm")).is_error);
        let o = run.call("define_family", &def(900, "400mm"));
        let j: J = serde_json::from_str(&o.text).unwrap();
        assert!(
            !o.is_error && j["replaced"] == json!(true) && j["unticked"].is_null(),
            "{}",
            o.text
        );
        assert_eq!(
            j["facts"]["types"][0]["size"],
            json!([900, 300, 400]),
            "{}",
            o.text
        );
        assert_eq!(run.items(), 2, "no second item");
    }

    #[test]
    fn a_picture_coarser_than_the_family_says_so() {
        let of = |t: &str| four_sides(&fam(t)).unwrap().3;
        let heavy =
            of("family Heavy\nextrude P circle(0, 0, 0.3m) z(0, 1m) grid(30, 20, 1m, 1m)\n");
        assert!(heavy.contains("too many triangles"), "{heavy}");
        let plain = of("family Plain\nextrude P circle(0, 0, 0.3m) z(0, 1m)\n");
        assert!(!plain.contains("too many triangles"), "{plain}");
    }

    #[test]
    fn four_sides_show_four_different_views() {
        let f = fam("family L\nextrude A rect(0, 0, 1m, 0.2m) z(0, 0.1m) mat(\"Oak\")\nextrude B rect(0, 0, 0.1m, 0.2m) z(0, 0.6m) mat(\"Steel\")\n");
        let (img, w, h, _) = four_sides(&f).unwrap();
        assert_eq!(
            (w, h, img.len()),
            (2 * VIEW_PX, 2 * VIEW_PX, (w * h * 4) as usize)
        );
        let n = VIEW_PX as usize;
        let cell = |cx: usize, cy: usize| -> Vec<u8> {
            (0..n)
                .flat_map(|y| {
                    let o = ((cy * n + y) * w as usize + cx * n) * 4;
                    img[o..o + n * 4].to_vec()
                })
                .collect()
        };
        let all = [cell(0, 0), cell(1, 0), cell(0, 1), cell(1, 1)];
        for i in 0..4 {
            for j in i + 1..4 {
                assert_ne!(all[i], all[j], "{i} {j}");
            }
        }
    }

    #[test]
    fn a_small_reply_keeps_the_findings_first() {
        let f = facts(&fam(
            "family P\nparam Idle length type 1m\nextrude A rect(0, 0, 1m, 1m) z(0, 1m)\n",
        ));
        let (all, few) = (to_json(&f, 2), to_json(&f, 0));
        assert!(few["parts"].is_null() && !all["parts"].is_null());
        assert_eq!(all["check"], few["check"]);
        assert!(few["check"].to_string().contains("Idle"));
    }
}
