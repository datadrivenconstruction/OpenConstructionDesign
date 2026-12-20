// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Placement bench: chat requests that put library families into a small project through the
//! universal `place_fixtures`, each checked for count, position within tolerance, host and
//! clashes. Every case prints one `PLACE_BENCH` line (plan boxes of what was placed) for the
//! before/after pictures; run with `--nocapture` to see them.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use ddc_model::{CeilingSpec, GridSpec, LayerSpec, Model, OpeningSpec, SlabSpec};
use serde_json::{json, Value as J};

const TOL: f64 = 0.03;

/// Level 1, 12 x 8 m: office 1.01 west of a wall at x = 6, meeting room 1.02 east of it, doors
/// in the south wall at x 2.0-2.9 and 8.0-8.9, a window in the north wall at x 8.8-10.0 (sill
/// 0.9), grid lines x = 3, 9 and y = 2, 6, a slab under all, a ceiling at 2.7 over 1.01 only.
struct Fx {
    ed: Editor,
    s: i64,
    e: i64,
    n: i64,
    w: i64,
    mid: i64,
    th: f64,
}

fn fx() -> Fx {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    let p = [(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)];
    let ws: Vec<i64> = (0..4).map(|i| add_wall(&mut ed, l, p[i], p[(i + 1) % 4])).collect();
    let mid = add_wall(&mut ed, l, (6.0, 0.0), (6.0, 8.0));
    add_door(&mut ed, ws[0], 2.0);
    add_door(&mut ed, ws[0], 8.0);
    let win = OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() };
    ed.model.add_opening(ws[2], &win).unwrap();
    for (name, number, x) in [("Office", "1.01", 3.0), ("Meeting", "1.02", 9.0)] {
        ed.model.add_room(&ddc_model::RoomSpec { level: l, name: name.into(), number: number.into(), point: (x, 4.0), height: 2.8 }).unwrap();
    }
    for (name, a, b) in [("1", (3.0, -1.0), (3.0, 9.0)), ("2", (9.0, -1.0), (9.0, 9.0)), ("A", (-1.0, 2.0), (13.0, 2.0)), ("B", (-1.0, 6.0), (13.0, 6.0))] {
        ed.model.add_grid(&GridSpec::line(name, a, b)).unwrap();
    }
    let st = ed.model.add_slab_type("Floor", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let all = vec![(-0.2, -0.2), (12.2, -0.2), (12.2, 8.2), (-0.2, 8.2)];
    ed.model.add_slab(&SlabSpec { level: l, slab_type: st, offset: 0.0, outer: all, holes: vec![] }).unwrap();
    let office = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 8.0), (0.0, 8.0)];
    ed.model.add_ceiling(&CeilingSpec { level: l, slab_type: st, height: 2.7, outer: office, holes: vec![] }).unwrap();
    ed.reload().unwrap();
    let th: f64 = ed
        .model
        .sql()
        .query_row("SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=(SELECT wtype FROM wall LIMIT 1)", [], |r| r.get::<_, Option<f64>>(0))
        .unwrap()
        .unwrap_or(0.0);
    Fx { ed, s: ws[0], e: ws[1], n: ws[2], w: ws[3], mid, th }
}

/// A placed instance: family, world centre, world turn, plan box, hosts.
#[derive(Debug, Clone)]
struct Got {
    id: i64,
    fam: String,
    c: (f64, f64, f64),
    rot: f64,
    lo: (f64, f64),
    hi: (f64, f64),
    wall: Option<i64>,
    slab: Option<i64>,
    ceiling: Option<i64>,
}

fn placed(m: &Model) -> Vec<Got> {
    let q = "SELECT c.id, f.name, q.wx, q.wy, q.wz, q.wrot, q.x0, q.y0, q.x1, q.y1, c.host_wall, c.host_slab, c.host_ceiling \
             FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family JOIN comp_qty q ON q.comp=c.id ORDER BY c.id";
    let mut st = m.sql().prepare(q).unwrap();
    let rows = st
        .query_map([], |r| {
            Ok(Got {
                id: r.get(0)?,
                fam: r.get(1)?,
                c: (r.get(2)?, r.get(3)?, r.get(4)?),
                rot: r.get(5)?,
                lo: (r.get(6)?, r.get(7)?),
                hi: (r.get(8)?, r.get(9)?),
                wall: r.get(10)?,
                slab: r.get(11)?,
                ceiling: r.get(12)?,
            })
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// The direction a family's front (local -y) looks after the turn `rot`.
fn front(rot: f64) -> (f64, f64) {
    (rot.sin(), -rot.cos())
}

fn looks_at(g: &Got, t: (f64, f64)) -> bool {
    let (u, f) = ((t.0 - g.c.0, t.1 - g.c.1), front(g.rot));
    let l = u.0.hypot(u.1);
    l > 1e-6 && (u.0 * f.0 + u.1 * f.1) / l > 3f64.to_radians().cos()
}

fn mid(g: &Got) -> (f64, f64) {
    ((g.lo.0 + g.hi.0) / 2.0, (g.lo.1 + g.hi.1) / 2.0)
}

/// The front of `a` looks straight at the box of `t`: a ray along it runs into the box.
fn faces_box(a: &Got, t: &Got) -> bool {
    let f = front(a.rot);
    let straight = f.0.abs() < 0.02 || f.1.abs() < 0.02;
    straight && (1..=40).any(|k| {
        let p = (a.c.0 + f.0 * 0.05 * k as f64, a.c.1 + f.1 * 0.05 * k as f64);
        p.0 > t.lo.0 && p.0 < t.hi.0 && p.1 > t.lo.1 && p.1 < t.hi.1
    })
}

fn boxes_clash(a: &Got, b: &Got) -> bool {
    a.lo.0 + TOL < b.hi.0 && b.lo.0 + TOL < a.hi.0 && a.lo.1 + TOL < b.hi.1 && b.lo.1 + TOL < a.hi.1
}

/// One request: the calls, applied when all were accepted; the replies with their refusal flag.
fn ask(f: &mut Fx, calls: Vec<J>) -> Vec<(String, bool)> {
    let script = calls.into_iter().map(|c| tool("place_fixtures", c)).collect();
    let (mut s, p) = run(&mut f.ed, script);
    let r = tool_results(&p);
    if r.iter().any(|x| !x.1) {
        apply_and_check(&mut s, &mut f.ed);
    }
    r
}

/// The type a person picks for each family of the bench (several families have several).
const TYPES: &[(&str, &str)] = &[
    ("Armchair", "750x800"),
    ("Bed", "Double 1600x2000"),
    ("Ceiling Light", "Round 600"),
    ("Chair", "450x500"),
    ("Desk", "1400x700"),
    ("Kitchen Base Cabinet", "500"),
    ("Planter", "H0"),
    ("Radiator", "1000x500"),
    ("Socket Outlet", "Single"),
    ("Table", "1600x800"),
    ("Wardrobe", "1000x600x2100"),
    ("Washbasin", "600"),
    ("Whiteboard", "1800x1200"),
];

fn items(mut v: J) -> J {
    for o in v.as_array_mut().into_iter().flatten() {
        let fam = o["family"].as_str().unwrap_or_default().to_string();
        if let Some((_, ty)) = TYPES.iter().find(|x| x.0 == fam) {
            o["type"] = json!(ty);
        }
    }
    json!({"title": "Place", "level": "Level 1", "items": v})
}

fn report(case: &str, f: &Fx, ok: bool, why: &str) {
    let b: Vec<J> = placed(&f.ed.model)
        .iter()
        .map(|g| json!([g.fam, g.lo.0, g.lo.1, g.hi.0, g.hi.1, g.rot, g.wall.is_some() as u8 + 2 * g.ceiling.is_some() as u8]))
        .collect();
    println!("PLACE_BENCH {}", json!({"case": case, "ok": ok, "why": why, "boxes": b}));
}

/// The [x, y] a refusal offers as the free spot.
fn spot_in(text: &str) -> Option<(f64, f64)> {
    let i = text.find("free spot is at [")? + "free spot is at [".len();
    let rest = &text[i..];
    let j = rest.find(']')?;
    let mut it = rest[..j].split(',').map(|s| s.trim().parse::<f64>().ok());
    Some((it.next()??, it.next()??))
}

type Case = fn(&mut Fx) -> Result<(), String>;

fn check(c: bool, why: impl Into<String>) -> Result<(), String> {
    if c {
        Ok(())
    } else {
        Err(why.into())
    }
}

fn one(f: &Fx, fam: &str) -> Result<Got, String> {
    let v: Vec<Got> = placed(&f.ed.model).into_iter().filter(|g| g.fam == fam).collect();
    match v.as_slice() {
        [g] => Ok(g.clone()),
        _ => Err(format!("{} {fam} placed, want 1", v.len())),
    }
}

fn wall_item_on_its_room_side(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Washbasin", "at": [3.0, 7.6], "z": 0}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Washbasin")?;
    check(g.wall == Some(f.n), format!("host {:?}, want wall:{}", g.wall, f.n))?;
    check(g.hi.1 <= 8.0 - f.th / 2.0 + TOL && g.lo.1 > 6.0, format!("body {:?}..{:?} not in the room at the north wall", g.lo, g.hi))
}

fn wall_item_on_the_east_face_of_a_partition(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Socket Outlet", "at": [6.3, 4.0, 0.3]}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Socket Outlet")?;
    check(g.wall == Some(f.mid), format!("host {:?}", g.wall))?;
    check(g.lo.0 >= 6.0 + f.th / 2.0 - TOL, format!("on the east face: {:?}", g.lo))
}

fn face_family_touching_a_wall_hosts_on_it(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Generic Box", "at": [f.th / 2.0 + 0.1, 4.0, 1.2]}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Generic Box")?;
    check(g.wall == Some(f.w), format!("host wall {:?}, want wall:{}", g.wall, f.w))
}

fn face_family_in_the_open_stands_on_the_slab(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Generic Box", "at": [3.0, 4.0]}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Generic Box")?;
    check(g.slab.is_some() && g.wall.is_none(), format!("hosts {:?} {:?}", g.slab, g.wall))
}

fn face_family_lifted_to_the_ceiling_hangs_on_it(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Generic Box", "at": [3.0, 4.0, 2.7]}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Generic Box")?;
    check(g.ceiling.is_some(), format!("host ceiling {:?}", g.ceiling))
}

fn ceiling_light_hosts_or_hangs_at_room_height(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Ceiling Light", "at": [3.0, 3.0]}, {"family": "Ceiling Light", "at": [9.0, 3.0]}]))]);
    check(!r[0].1, &r[0].0)?;
    let v: Vec<Got> = placed(&f.ed.model);
    check(v.len() == 2, format!("{} placed", v.len()))?;
    check(v[0].ceiling.is_some(), "the office light is on its ceiling")?;
    check(v[1].c.2 > 2.0, format!("the meeting light hangs high: z {}", v[1].c.2))
}

fn snap_to_the_nearest_grid_crossing(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Planter", "at": [3.4, 2.3], "snap": "grid"}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Planter")?;
    check((g.c.0 - 3.0).abs() < TOL && (g.c.1 - 2.0).abs() < TOL, format!("at {:?}, want [3, 2]", g.c))
}

fn snap_to_the_room_centre(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Table", "at": [7.0, 1.5], "snap": "room_center"}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Table")?;
    // 1.02 inside the walls: x from 6 + th/2 to 12 - th/2
    check((g.c.0 - 9.0).abs() < 0.1 && (g.c.1 - 4.0).abs() < 0.1, format!("at {:?}, want about [9, 4]", g.c))
}

fn snap_back_against_a_wall(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Wardrobe", "at": [3.0, 7.0], "snap": "wall"}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Wardrobe")?;
    check((g.hi.1 - (8.0 - f.th / 2.0)).abs() < TOL, format!("back {} at the wall face {}", g.hi.1, 8.0 - f.th / 2.0))?;
    check(looks_at(&g, (g.c.0, 0.0)), format!("front {:?} looks into the room", front(g.rot)))
}

fn turn_to_face_the_door(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Desk", "at": [3.0, 5.0], "face": "door"}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Desk")?;
    check(looks_at(&g, (2.45, 0.0)), format!("front {:?} from {:?} to the door at [2.45, 0]", front(g.rot), g.c))
}

fn first_table(f: &mut Fx) -> Result<Got, String> {
    let r = ask(f, vec![items(json!([{"family": "Table", "at": [9.0, 4.0]}]))]);
    check(!r[0].1, &r[0].0)?;
    one(f, "Table")
}

fn turn_to_face_an_element(f: &mut Fx) -> Result<(), String> {
    let t = first_table(f)?;
    let r = ask(f, vec![items(json!([{"family": "Armchair", "at": [11.0, 4.0], "face": format!("comp:{}", t.id)}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Armchair")?;
    check(looks_at(&g, mid(&t)), format!("front {:?} looks at the table", front(g.rot)))
}

fn six_seats_around_a_table(f: &mut Fx) -> Result<(), String> {
    let t = first_table(f)?;
    let r = ask(f, vec![items(json!([{"family": "Chair", "around": format!("comp:{}", t.id), "count": 6}]))]);
    check(!r[0].1, &r[0].0)?;
    let v: Vec<Got> = placed(&f.ed.model).into_iter().filter(|g| g.fam == "Chair").collect();
    check(v.len() == 6, format!("{} chairs", v.len()))?;
    for (i, a) in v.iter().enumerate() {
        check(faces_box(a, &t), format!("chair {i} looks at the table: {:?} from {:?}", front(a.rot), a.c))?;
        check(!boxes_clash(a, &t), format!("chair {i} {:?}..{:?} overlaps the table", a.lo, a.hi))?;
        check(v[i + 1..].iter().all(|b| !boxes_clash(a, b)), format!("chair {i} overlaps another"))?;
        check(a.lo.0 > 6.0 && a.hi.0 < 12.0 && a.lo.1 > 0.0 && a.hi.1 < 8.0, "inside 1.02")?;
    }
    Ok(())
}

fn too_many_seats_are_refused_with_the_number_that_fits(f: &mut Fx) -> Result<(), String> {
    let t = first_table(f)?;
    let r = ask(f, vec![items(json!([{"family": "Chair", "around": format!("comp:{}", t.id), "count": 60}]))]);
    check(r[0].1 && r[0].0.contains("fit at most"), &r[0].0)
}

fn sockets_along_a_wall_clear_of_its_doors(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Socket Outlet", "along": format!("wall:{}", f.s), "count": 4, "at": [3.0, 1.0, 0.3]}]))]);
    check(!r[0].1, &r[0].0)?;
    let v: Vec<Got> = placed(&f.ed.model);
    check(v.len() == 4, format!("{} sockets", v.len()))?;
    for g in &v {
        check(g.wall == Some(f.s), format!("host {:?}", g.wall))?;
        check(g.lo.1 >= f.th / 2.0 - TOL, format!("on the room side: {:?}", g.lo))?;
        check(!(g.hi.0 > 2.0 && g.lo.0 < 2.9) && !(g.hi.0 > 8.0 && g.lo.0 < 8.9), format!("in a door: {:?}..{:?}", g.lo, g.hi))?;
    }
    Ok(())
}

fn cabinets_in_a_row_against_a_wall(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Kitchen Base Cabinet", "along": format!("wall:{}", f.e), "count": 3}]))]);
    check(!r[0].1, &r[0].0)?;
    let v: Vec<Got> = placed(&f.ed.model);
    check(v.len() == 3, format!("{} cabinets", v.len()))?;
    for (i, g) in v.iter().enumerate() {
        check((g.hi.0 - (12.0 - f.th / 2.0)).abs() < TOL, format!("cabinet {i} back {} at the face {}", g.hi.0, 12.0 - f.th / 2.0))?;
        check(looks_at(g, (0.0, g.c.1)), format!("cabinet {i} looks into the room"))?;
        check(v[i + 1..].iter().all(|b| !boxes_clash(g, b)), format!("cabinet {i} overlaps another"))?;
    }
    Ok(())
}

fn a_desk_in_a_wall_is_refused_with_a_free_spot_that_works(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Desk", "at": [6.05, 4.0]}]))]);
    check(r[0].1 && r[0].0.contains(&format!("wall:{}", f.mid)), format!("refused for the wall: {}", r[0].0))?;
    check(placed(&f.ed.model).is_empty(), "nothing placed")?;
    let p = spot_in(&r[0].0).ok_or_else(|| format!("no free spot named: {}", r[0].0))?;
    let r = ask(f, vec![items(json!([{"family": "Desk", "at": [p.0, p.1]}]))]);
    check(!r[0].1, format!("the free spot is taken: {}", r[0].0))?;
    one(f, "Desk").map(|_| ())
}

fn a_body_reaching_into_a_wall_is_placed_with_a_warning_and_a_free_spot(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Wardrobe", "at": [3.0, 7.75 - f.th / 2.0]}]))]);
    check(!r[0].1, format!("placed as the hand tool would: {}", r[0].0))?;
    check(r[0].0.contains(&format!("reaches into wall:{}", f.n)) && spot_in(&r[0].0).is_some(), format!("named with a free spot: {}", r[0].0))?;
    one(f, "Wardrobe").map(|_| ())
}

fn a_bed_on_a_table_is_refused(f: &mut Fx) -> Result<(), String> {
    let t = first_table(f)?;
    let r = ask(f, vec![items(json!([{"family": "Bed", "at": [9.0, 4.0]}]))]);
    check(r[0].1 && r[0].0.contains(&format!("comp:{}", t.id)) && spot_in(&r[0].0).is_some(), &r[0].0)?;
    check(placed(&f.ed.model).len() == 1, "only the table")
}

fn two_desks_on_one_spot_in_one_call_are_refused(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Desk", "at": [3.0, 4.0]}, {"family": "Desk", "at": [3.1, 4.1]}]))]);
    check(r[0].1 && r[0].0.contains("item 0"), &r[0].0)?;
    check(placed(&f.ed.model).is_empty(), "nothing placed")
}

fn a_door_swing_is_named_with_a_free_spot(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Wardrobe", "at": [2.45, 0.6]}]))]);
    check(!r[0].1 && r[0].0.contains("swing of the door") && spot_in(&r[0].0).is_some(), &r[0].0)
}

fn a_radiator_is_not_hung_in_a_door(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Radiator", "at": [2.45, 0.3, 0.15]}]))]);
    check(r[0].1 && r[0].0.contains("door opening"), &r[0].0)
}

fn under_a_window_yes_across_it_no(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Radiator", "at": [9.4, 7.7, 0.15]}]))]);
    check(!r[0].1, format!("a radiator under the sill: {}", r[0].0))?;
    let r = ask(f, vec![items(json!([{"family": "Whiteboard", "at": [9.4, 7.7, 1.0]}]))]);
    check(r[0].1 && r[0].0.contains("window"), &r[0].0)
}

fn a_socket_on_a_curved_wall_sits_on_its_face(f: &mut Fx) -> Result<(), String> {
    f.ed.model.set_wall_bulge(f.w, 0.2).unwrap();
    f.ed.reload().unwrap();
    let ax = ddc_geom::arc::ArcAxis::new(ddc_geom::v2(0.0, 8.0), ddc_geom::v2(0.0, 0.0), 0.2, ddc_geom::Tol::default()).unwrap();
    let mid = ax.point_at(ax.length() / 2.0);
    // the room side of the bow: towards the partition at x = 6
    let n = ax.tangent_at(ax.length() / 2.0);
    let inward = if -n.y > 0.0 { (-n.y, n.x) } else { (n.y, -n.x) };
    let at = (mid.x + inward.0 * 0.3, mid.y + inward.1 * 0.3);
    let r = ask(f, vec![items(json!([{"family": "Socket Outlet", "at": [at.0, at.1, 0.3]}]))]);
    check(!r[0].1, &r[0].0)?;
    let g = one(f, "Socket Outlet")?;
    check(g.wall == Some(f.w), format!("host {:?}, want the curved wall:{}", g.wall, f.w))?;
    let d = (g.c.0 - ax.center.x).hypot(g.c.1 - ax.center.y);
    check((d - ax.radius).abs() - f.th / 2.0 < TOL && (d - ax.radius).abs() > f.th / 2.0 - TOL, format!("{} m from the axis, the face is at {}", (d - ax.radius).abs(), f.th / 2.0))
}

fn two_sockets_in_one_place_are_refused_with_a_spot_on_the_wall(f: &mut Fx) -> Result<(), String> {
    let r = ask(f, vec![items(json!([{"family": "Socket Outlet", "at": [3.0, 7.7, 0.3]}, {"family": "Socket Outlet", "at": [3.02, 7.7, 0.3]}]))]);
    check(r[0].1 && r[0].0.contains("item 0") && r[0].0.contains(&format!("wall:{}", f.n)) && spot_in(&r[0].0).is_some(), &r[0].0)?;
    check(placed(&f.ed.model).is_empty(), "nothing placed")?;
    let r = ask(f, vec![items(json!([{"family": "Socket Outlet", "at": [3.0, 7.7, 0.3]}, {"family": "Socket Outlet", "at": [3.02, 7.7, 1.2]}]))]);
    check(!r[0].1, format!("one above the other is fine: {}", r[0].0))
}

fn a_batch_is_one_undo_step(f: &mut Fx) -> Result<(), String> {
    let v: Vec<J> = (0..10).map(|i| json!({"family": "Chair", "at": [1.0 + 0.9 * (i % 5) as f64, 3.0 + 1.2 * (i / 5) as f64]})).collect();
    let r = ask(f, vec![items(J::Array(v))]);
    check(!r[0].1, &r[0].0)?;
    let n = placed(&f.ed.model).len();
    check(n == 10, format!("{n} chairs"))?;
    let v = placed(&f.ed.model);
    check(v.iter().enumerate().all(|(i, a)| v[i + 1..].iter().all(|b| !boxes_clash(a, b))), "chairs overlap")?;
    f.ed.undo();
    check(placed(&f.ed.model).is_empty(), "one undo removes all ten")
}

#[test]
fn placement_bench() {
    let cases: &[(&str, Case)] = &[
        ("wall_item_on_its_room_side", wall_item_on_its_room_side),
        ("wall_item_on_the_east_face_of_a_partition", wall_item_on_the_east_face_of_a_partition),
        ("face_family_touching_a_wall_hosts_on_it", face_family_touching_a_wall_hosts_on_it),
        ("face_family_in_the_open_stands_on_the_slab", face_family_in_the_open_stands_on_the_slab),
        ("face_family_lifted_to_the_ceiling_hangs_on_it", face_family_lifted_to_the_ceiling_hangs_on_it),
        ("ceiling_light_hosts_or_hangs_at_room_height", ceiling_light_hosts_or_hangs_at_room_height),
        ("snap_to_the_nearest_grid_crossing", snap_to_the_nearest_grid_crossing),
        ("snap_to_the_room_centre", snap_to_the_room_centre),
        ("snap_back_against_a_wall", snap_back_against_a_wall),
        ("turn_to_face_the_door", turn_to_face_the_door),
        ("turn_to_face_an_element", turn_to_face_an_element),
        ("six_seats_around_a_table", six_seats_around_a_table),
        ("too_many_seats_are_refused_with_the_number_that_fits", too_many_seats_are_refused_with_the_number_that_fits),
        ("sockets_along_a_wall_clear_of_its_doors", sockets_along_a_wall_clear_of_its_doors),
        ("cabinets_in_a_row_against_a_wall", cabinets_in_a_row_against_a_wall),
        ("a_desk_in_a_wall_is_refused_with_a_free_spot_that_works", a_desk_in_a_wall_is_refused_with_a_free_spot_that_works),
        ("a_body_reaching_into_a_wall_is_placed_with_a_warning_and_a_free_spot", a_body_reaching_into_a_wall_is_placed_with_a_warning_and_a_free_spot),
        ("a_bed_on_a_table_is_refused", a_bed_on_a_table_is_refused),
        ("two_desks_on_one_spot_in_one_call_are_refused", two_desks_on_one_spot_in_one_call_are_refused),
        ("a_door_swing_is_named_with_a_free_spot", a_door_swing_is_named_with_a_free_spot),
        ("a_radiator_is_not_hung_in_a_door", a_radiator_is_not_hung_in_a_door),
        ("under_a_window_yes_across_it_no", under_a_window_yes_across_it_no),
        ("a_socket_on_a_curved_wall_sits_on_its_face", a_socket_on_a_curved_wall_sits_on_its_face),
        ("two_sockets_in_one_place_are_refused_with_a_spot_on_the_wall", two_sockets_in_one_place_are_refused_with_a_spot_on_the_wall),
        ("a_batch_is_one_undo_step", a_batch_is_one_undo_step),
    ];
    let mut failed = vec![];
    for (name, case) in cases {
        let mut f = fx();
        let got = case(&mut f);
        let why = got.as_ref().err().cloned().unwrap_or_default();
        report(name, &f, got.is_ok(), &why);
        if let Err(e) = got {
            failed.push(format!("{name}: {e}"));
        }
    }
    println!("PLACE_BENCH_SUM {} of {} pass", cases.len() - failed.len(), cases.len());
    assert!(failed.is_empty(), "{} of {} placement cases fail:\n{}", failed.len(), cases.len(), failed.join("\n"));
}
