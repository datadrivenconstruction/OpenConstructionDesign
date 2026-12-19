// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

fn built(text: &str) -> Result<Built, FamilyError> {
    let f = Family::parse(text)?;
    let r = f.resolve(&[], &[])?;
    f.build(&r, Lod::Fine)
}

fn refused(text: &str) -> String {
    built(text).map(|b| b.parts.len()).unwrap_err().to_string()
}

#[track_caller]
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6, "{a} vs {b}");
}

/// Signed volume of the mesh: positive while every triangle faces out of a closed body.
fn signed(b: &Built) -> f64 {
    let p = |i: u32| b.mesh.positions[i as usize];
    b.mesh.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum()
}

/// Boxes of the bodies of one part, in order.
fn boxes(b: &Built, part: &str) -> Vec<[f64; 6]> {
    let at: Vec<u32> = (0..b.parts.len() as u32).filter(|k| b.parts[*k as usize].name == part).collect();
    at.iter()
        .map(|k| {
            let mut q = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
            for (t, _) in b.mesh.triangles.iter().zip(&b.mesh.face_of).filter(|(_, f)| *f == k) {
                for v in t.map(|i| b.mesh.positions[i as usize]) {
                    for (j, x) in [v.x, v.y, v.z].into_iter().enumerate() {
                        q[j] = q[j].min(x);
                        q[j + 3] = q[j + 3].max(x);
                    }
                }
            }
            q
        })
        .collect()
}

#[track_caller]
fn same_box(a: [f64; 6], b: [f64; 6]) {
    assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6), "{a:?} vs {b:?}");
}

const LEAF: &str = "family Leaf
param Open angle type 90deg
extrude Panel rect(0, 0, 1m, 40mm) z(0, 2m)
extrude Grip rect(900mm, -60mm, 950mm, 0) z(1m, 1.1m)
symbol Edge line(0, 0, 1m, 0)
";

#[test]
fn a_group_turns_and_mirrors_its_members_as_one() {
    let shut = built(LEAF).unwrap();
    let b = built(&format!("{LEAF}group Door parts(Panel, Grip, Edge) turn(Open, 0, 0) mirror(x, -1m)\n")).unwrap();
    near(b.volume, 2.0 * shut.volume);
    near(signed(&b), b.volume);
    let (p, g) = (boxes(&b, "Panel"), boxes(&b, "Grip"));
    same_box(p[0], [-0.04, 0.0, 0.0, 0.0, 1.0, 2.0]);
    same_box(g[0], [0.0, 0.9, 1.0, 0.06, 0.95, 1.1]);
    same_box(p[1], [-2.0, 0.0, 0.0, -1.96, 1.0, 2.0]);
    same_box(g[1], [-2.06, 0.9, 1.0, -2.0, 0.95, 1.1]);
    // the plan line of the symbol goes with them
    let has = |x: f64| b.plan.iter().any(|(a, e)| (a.x - x).abs() < 1e-9 && (e.x - x).abs() < 1e-9 && (e.y - a.y).abs() > 0.99);
    assert!(has(0.0) && has(-2.0), "{:?}", b.plan);
}

#[test]
fn flip_leaves_the_image_only_and_groups_nest() {
    let t = format!("{LEAF}group Right parts(Panel, Grip) flip(x, 0)\ngroup Up parts(Right) move(0, 0, 3m) array(2, 0, 1m, 0)\n");
    let b = built(&t).unwrap();
    let p = boxes(&b, "Panel");
    assert_eq!(p.len(), 2);
    same_box(p[0], [-1.0, 0.0, 3.0, 0.0, 0.04, 5.0]);
    same_box(p[1], [-1.0, 1.0, 3.0, 0.0, 1.04, 5.0]);
    near(signed(&b), b.volume);
}

#[test]
fn a_copy_number_drives_place_and_size() {
    // a stair round a post: each tread turned and raised by its own number
    let b = built("family Stair
param N number type 14
param Rise length type = 2.8m / N
extrude Tread rect(0.1m, -0.1m, 0.8m, 0.1m) z(-40mm, 0) each(i, N) turn(i * 360deg / N, 0, 0) move(0, 0, (i + 1) * Rise)
extrude Rod circle(0.75m, 0, 8mm) z(Rise * (i + 1), 2.8m + 0.9m) each(i, N) when(mod(i, 2) == 0) turn(i * 360deg / N, 0, 0)
").unwrap();
    let t = boxes(&b, "Tread");
    assert_eq!(t.len(), 14);
    for (i, q) in t.iter().enumerate() {
        near(q[5], (i + 1) as f64 * 0.2);
    }
    let rods = boxes(&b, "Rod");
    assert_eq!(rods.len(), 7);
    near(rods[3][2], 1.4);
    assert!(rods.iter().all(|r| (r[5] - 3.7).abs() < 1e-9));
    near(b.parts.iter().filter(|p| p.name == "Tread").map(|p| p.volume).sum(), 14.0 * 0.7 * 0.2 * 0.04);
}

#[test]
fn a_list_gives_uneven_steps() {
    let b = built("family Rack
extrude Shelf rect(0, 0, 1m, 0.3m) z(0, choose(i, 20mm, 30mm, 40mm)) each(i, 3) move(0, 0, choose(i, 0, 250mm, 700mm))
").unwrap();
    let q = boxes(&b, "Shelf");
    for (q, (lo, hi)) in q.iter().zip([(0.0, 0.02), (0.25, 0.28), (0.7, 0.74)]) {
        near(q[2], lo);
        near(q[5], hi);
    }
    near(b.volume, 0.3 * 0.09);
    let m = refused("family Rack\nextrude S rect(0, 0, 1m, 1m) z(0, choose(i, 1m, 2m)) each(i, 3)\n");
    assert!(m.contains("the list has values 0 to 1"), "{m}");
}

#[test]
fn nested_parts_mirror_tilt_and_take_values_by_copy() {
    let t = "family Row
param N number type 3
nest Leg Post at(0.2m, 0, 0) set(H = 1m + i * 0.5m) each(i, N) move(0, i * 1m, 0) mirror(x, 0)
nest Arm Post at(0, 0, 0) set(H = 1m) turn(90deg, 0, 0, y)
begin
family Post
param H length type 1m
extrude Body rect(0, 0, 0.1m, 0.1m) z(0, H)
end
";
    let b = built(t).unwrap();
    let legs = boxes(&b, "Leg/Body");
    assert_eq!(legs.len(), 6);
    same_box(legs[0], [0.2, 0.0, 0.0, 0.3, 0.1, 1.0]);
    same_box(legs[1], [-0.3, 0.0, 0.0, -0.2, 0.1, 1.0]);
    same_box(legs[4], [0.2, 2.0, 0.0, 0.3, 2.1, 2.0]);
    // a positive turn about y goes from +x to +z
    same_box(boxes(&b, "Arm/Body")[0], [-1.0, 0.0, 0.0, 0.0, 0.1, 0.1]);
    near(b.volume, 0.01 * (2.0 * (1.0 + 1.5 + 2.0) + 1.0));
    near(signed(&b), b.volume);
    // a mirrored copy cannot become an element of its own
    let f = Family::parse(t).unwrap();
    let m = f.ext.nest_places(&f.resolve(&[], &[]).unwrap()).unwrap_err().to_string();
    assert!(m.contains("mirrored or tilted"), "{m}");
}

#[test]
fn a_grouped_void_cuts_where_the_group_puts_it() {
    const PLATE: &str = "family Plate
extrude Slab rect(-1m, -1m, 1m, 1m) z(0, 0.1m)
extrude Slot rect(0.5m, -0.1m, 0.7m, 0.1m) z(0, 0.1m) void
group Slots parts(Slot) polar(4, 0, 0)
";
    let b = built(PLATE).unwrap();
    near(b.volume, (4.0 - 4.0 * 0.04) * 0.1);
    // `build` leaves the display whole, `build_shown` cuts it
    let f = Family::parse(PLATE).unwrap();
    let shown = f.build_shown(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap();
    assert!((signed(&shown) - b.volume).abs() < 1e-6, "{} {}", signed(&shown), b.volume);
}

#[test]
fn a_hidden_group_hides_its_members() {
    let t = format!("{LEAF}param Second yesno type false\nextrude Post rect(2m, 0, 2.1m, 0.1m) z(0, 2m)\ngroup Door parts(Panel, Grip, Edge) turn(Open, 0, 0)\nvisible Door Second\n");
    let b = built(&t).unwrap();
    assert_eq!(b.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Post"]);
}

#[test]
fn refusals_say_what_to_write() {
    let p = "family P\nparam N number type 3\nextrude A rect(0, 0, 1m, 1m) z(0, 1m)\nextrude B rect(0, 0, 1m, 1m) z(0, 1m)\n";
    let is = |tail: &str, want: &str| {
        let m = refused(&format!("{p}{tail}\n"));
        assert!(m.contains(want), "{tail}: {m}");
    };
    is("group G parts(A, C) move(1m, 0, 0)", "no body, nested part, connector, symbol or group C");
    is("group G parts(A) move(1m, 0, 0)\ngroup H parts(A) move(1m, 0, 0)", "already in a group");
    is("group G parts(H) move(1m, 0, 0)\ngroup H parts(G) move(1m, 0, 0)", "holds itself");
    is("group G parts(A, B)", "does nothing");
    is("group A parts(B) move(1m, 0, 0)", "name used twice");
    is("group G parts(A) each(N, 3)", "name N is taken");
    is("group G parts(A) each(i, 2.5)", "whole number");
    is("group G parts(A) each(i, 2001)", "more than 2000 copies");
    is("group G parts(A) each(i, 50) array(50, 1m, 0, 0)", "more than 2000 copies");
    is("group G parts(A) mirror(1m)", "mirror(x|y|z, at)");
    is("group G parts(A) move(j * 1m, 0, 0)", "unknown name 'j'");
    is("group G parts(A) spin(90deg)", "unexpected 'spin'");
}

#[test]
fn copies_spread_along_a_path() {
    // a post 20 x 10 mm drawn at the origin, 1 m high
    let post = "family P\nparam N number type 5\nextrude Post rect(-10mm, -5mm, 10mm, 5mm) z(0, 1m)";
    let at = |b: &Built| boxes(b, "Post").iter().map(|x| [(x[0] + x[3]) / 2.0, (x[1] + x[4]) / 2.0, x[2]]).collect::<Vec<_>>();
    // up a slope: evenly, both ends, upright
    let b = built(&format!("{post} along(N, 0, 0, 0, 4m, 0, 2m)\n")).unwrap();
    for (k, p) in at(&b).iter().enumerate() {
        near(p[0], k as f64);
        near(p[2], k as f64 / 2.0);
    }
    near(b.volume, 5.0 * 0.02 * 0.01);
    near(signed(&b), b.volume);
    // round a corner the post turns with the path
    let b = built(&format!("{post} along(N, 0, 0, 0, 1m, 0, 0, 1m, 1m, 0)\n")).unwrap();
    let wide = |x: &[f64; 6]| [x[3] - x[0], x[4] - x[1]];
    let w: Vec<_> = boxes(&b, "Post").iter().map(wide).collect();
    near(w[0][0], 0.02);
    near(w[4][0], 0.01);
    near(w[4][1], 0.02);
    // a closed ring has no double copy
    let b = built(&format!("{post} along(4, 1m, 0, 0, arc(360deg, 0, 0))\n")).unwrap();
    let p = at(&b);
    assert_eq!(p.len(), 4);
    for (q, want) in p.iter().zip([[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]]) {
        assert!((q[0] - want[0]).abs() < 1e-4 && (q[1] - want[1]).abs() < 1e-4, "{q:?}");
    }
    assert!(refused(&format!("{post} along(N, 0, 0, 0)\n")).contains("n copies spread over the path"));
    assert!(refused(&format!("{post} along(N, 0, 0, 0, 0, 0, 0)\n")).contains("length"));
}

#[test]
fn a_connector_stands_with_its_group() {
    let t = "family V\nparam Turn angle type 90deg\nextrude Arm circle(0, 0, 20mm) z(0, 300mm) dir(x)\nconnector Out pipe at(300mm, 0, 0) dir(1, 0, 0) size(20mm)\n";
    let ports = |tail: &str| {
        let f = Family::parse(&format!("{t}{tail}\n")).unwrap();
        f.ports(&f.resolve(&[], &[]).unwrap()).unwrap()
    };
    assert_eq!(ports("").len(), 1);
    let p = ports("group Spout parts(Arm, Out) turn(Turn, 0, 0) move(0, 0, 1m)");
    near(p[0].at.x, 0.0);
    near(p[0].at.y, 0.3);
    near(p[0].at.z, 1.0);
    near(p[0].dir.y, 1.0);
    let p = ports("group Spout parts(Arm, Out) mirror(x, -100mm)");
    assert_eq!(p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Out", "Out_2"]);
    near(p[1].at.x, -0.5);
    near(p[1].dir.x, -1.0);
    assert!(ports("param On yesno type false\ngroup Spout parts(Arm, Out) move(1m, 0, 0)\nvisible Spout On").is_empty());
}
