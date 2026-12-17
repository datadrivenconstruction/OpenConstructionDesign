// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use std::path::Path;

fn rd(fmt: Format, d: &[u8]) -> Cloud {
    read_bytes(fmt, d, &mut ()).unwrap()
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3)
}

#[test]
fn format_comes_from_the_extension() {
    assert_eq!(
        Format::from_path(Path::new("a/scan.E57")),
        Some(Format::E57)
    );
    assert_eq!(Format::from_path(Path::new("x.laz")), Some(Format::Laz));
    assert_eq!(Format::from_path(Path::new("x.csv")), Some(Format::Xyz));
    assert_eq!(Format::from_path(Path::new("x.rcp")), None);
    assert!(read_path(Path::new("x.rcp"), &mut ()).is_err());
}

#[test]
fn xyz_keeps_survey_coordinates_to_the_millimetre() {
    let c = rd(Format::Xyz, b"X,Y,Z\n500000.001,5400000.002,101.5\n500010.5;5400001;100\n\n# note\n500001 5400000 99.999\n");
    assert_eq!(c.len(), 3);
    assert!(
        near(c.world(0), [500000.001, 5400000.002, 101.5]),
        "{:?}",
        c.world(0)
    );
    assert!(near(c.world(2), [500001.0, 5400000.0, 99.999]));
    assert!(c.rgb.is_empty() && c.intensity.is_empty());
}

#[test]
fn xyz_columns_give_intensity_and_color() {
    let c = rd(Format::Xyz, b"0 0 0 0.5 255 0 10\n1 0 0 10 20 30\n");
    assert_eq!(c.rgb, vec![[255, 0, 10], [10, 20, 30]]);
    assert_eq!(c.intensity.len(), 2);
    assert_eq!(c.intensity[0], 32768);
}

#[test]
fn xyz_any_column_count_from_3_up_reads() {
    // x y z intensity class: 5 columns used to slice past the end
    let c = rd(Format::Xyz, b"0 0 0 0.5 2\n1 0 0 255 6\n");
    assert_eq!(c.len(), 2);
    assert!(c.rgb.is_empty());
    assert_eq!(c.intensity, vec![32768, 65535]);
    let c = rd(Format::Xyz, b"0 0 0 1 10 20 30 0.1 0.2 0.9 7\n");
    assert_eq!(c.rgb, vec![[10, 20, 30]]);
}

#[test]
fn xyz_reports_the_bad_line() {
    let e = read_bytes(Format::Xyz, b"0 0 0\n1 2 oops\n", &mut ()).unwrap_err();
    assert!(e.contains("line 2"), "{e}");
}

#[test]
fn pts_skips_the_count_line_and_maps_intensity() {
    let c = rd(Format::Pts, b"2\n1 2 3 -2048 10 20 30\n4 5 6 2047 1 2 3\n");
    assert_eq!(c.len(), 2);
    assert_eq!(c.intensity, vec![0, 65535]);
    assert_eq!(c.rgb[1], [1, 2, 3]);
}

#[test]
fn reading_can_be_cancelled() {
    let mut no = |_: u64, _: u64| false;
    assert_eq!(
        read_bytes(Format::Xyz, b"0 0 0\n", &mut no).unwrap_err(),
        CANCELLED
    );
}

#[test]
fn ply_ascii_ignores_faces() {
    let d = b"ply\nformat ascii 1.0\ncomment x\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 255 0 0\n1 0 0 0 255 0\n0 1 2.5 0 0 255\n3 0 1 2\n";
    let c = rd(Format::Ply, d);
    assert_eq!(c.len(), 3);
    assert!(near(c.world(2), [0.0, 1.0, 2.5]));
    assert_eq!(c.rgb[1], [0, 255, 0]);
}

fn ply_bin(be: bool) -> Vec<u8> {
    let enc = if be {
        "binary_big_endian"
    } else {
        "binary_little_endian"
    };
    // a face element first, so the reader must skip a list it does not use
    let mut d = format!("ply\r\nformat {enc} 1.0\r\nelement face 1\r\nproperty list uchar int vertex_indices\r\nelement vertex 2\r\nproperty double x\r\nproperty double y\r\nproperty double z\r\nproperty float intensity\r\nend_header\r\n").into_bytes();
    d.push(3);
    for i in [0i32, 1, 2] {
        d.extend(if be { i.to_be_bytes() } else { i.to_le_bytes() });
    }
    for (p, inten) in [([1.0f64, 2.0, 3.0], 0.25f32), ([-4.0, 5.5, 6.0], 1.0)] {
        for v in p {
            d.extend(if be { v.to_be_bytes() } else { v.to_le_bytes() });
        }
        d.extend(if be {
            inten.to_be_bytes()
        } else {
            inten.to_le_bytes()
        });
    }
    d
}

#[test]
fn ply_binary_both_byte_orders() {
    for be in [false, true] {
        let c = rd(Format::Ply, &ply_bin(be));
        assert_eq!(c.len(), 2, "be={be}");
        assert!(
            near(c.world(1), [-4.0, 5.5, 6.0]),
            "be={be} {:?}",
            c.world(1)
        );
        assert_eq!(c.intensity, vec![16384, 65535]);
    }
}

#[test]
fn ply_truncated_is_an_error_not_a_panic() {
    let mut d = ply_bin(false);
    d.truncate(d.len() - 5);
    assert!(read_bytes(Format::Ply, &d, &mut ()).is_err());
}

/// LAS header + records of point format 2 (xyz, intensity, rgb); `minor` 2 or 4.
fn las_file(
    minor: u8,
    pts: &[([i32; 3], u16, [u16; 3])],
    laz_vlr: Option<&laz::LazVlr>,
) -> (Vec<u8>, Vec<u8>) {
    let hsize: u16 = if minor >= 4 { 375 } else { 227 };
    let mut vlr = Vec::new();
    if let Some(v) = laz_vlr {
        let mut body = Vec::new();
        v.write_to(&mut body).unwrap();
        vlr.extend([0u8, 0]);
        let mut user = *b"laszip encoded\0\0";
        user[14] = 0;
        vlr.extend(user);
        vlr.extend(22204u16.to_le_bytes());
        vlr.extend((body.len() as u16).to_le_bytes());
        vlr.extend([0u8; 32]);
        vlr.extend(body);
    }
    let mut h = vec![0u8; hsize as usize];
    h[..4].copy_from_slice(b"LASF");
    h[24] = 1;
    h[25] = minor;
    h[94..96].copy_from_slice(&hsize.to_le_bytes());
    h[96..100].copy_from_slice(&(hsize as u32 + vlr.len() as u32).to_le_bytes());
    h[100..104].copy_from_slice(&(laz_vlr.is_some() as u32).to_le_bytes());
    h[104] = 2 | if laz_vlr.is_some() { 0x80 } else { 0 };
    h[105..107].copy_from_slice(&26u16.to_le_bytes());
    if minor >= 4 {
        h[247..255].copy_from_slice(&(pts.len() as u64).to_le_bytes());
    } else {
        h[107..111].copy_from_slice(&(pts.len() as u32).to_le_bytes());
    }
    for (k, s) in [0.001f64, 0.001, 0.01].iter().enumerate() {
        h[131 + 8 * k..139 + 8 * k].copy_from_slice(&s.to_le_bytes());
    }
    for (k, o) in [400000.0f64, 5000000.0, 0.0].iter().enumerate() {
        h[155 + 8 * k..163 + 8 * k].copy_from_slice(&o.to_le_bytes());
    }
    h.extend(vlr);
    let mut recs = Vec::new();
    for (p, i, c) in pts {
        let mut r = vec![0u8; 26];
        for k in 0..3 {
            r[4 * k..4 * k + 4].copy_from_slice(&p[k].to_le_bytes());
        }
        r[12..14].copy_from_slice(&i.to_le_bytes());
        for k in 0..3 {
            r[20 + 2 * k..22 + 2 * k].copy_from_slice(&c[k].to_le_bytes());
        }
        recs.extend(r);
    }
    (h, recs)
}

fn las_pts() -> Vec<([i32; 3], u16, [u16; 3])> {
    (0..1000)
        .map(|i| {
            (
                [i * 7, -i, i % 50],
                i as u16,
                [(i * 60 % 65536) as u16, 65535, 0],
            )
        })
        .collect()
}

#[test]
fn las_applies_scale_offset_and_16_bit_color() {
    for minor in [2, 4] {
        let (mut h, r) = las_file(minor, &las_pts(), None);
        h.extend(r);
        let c = rd(Format::Las, &h);
        assert_eq!(c.len(), 1000, "1.{minor}");
        assert!(
            near(c.world(10), [400000.07, 4999999.99, 0.1]),
            "{:?}",
            c.world(10)
        );
        assert_eq!(c.rgb[10], [(600u16 >> 8) as u8, 255, 0]);
        assert_eq!(c.intensity[999], 999);
    }
}

#[test]
fn las_rejects_garbage() {
    assert!(read_bytes(Format::Las, b"LASX0000", &mut ()).is_err());
    let (h, _) = las_file(2, &las_pts(), None);
    // header says 1000 points but none follow: an empty cloud, no panic
    assert!(rd(Format::Las, &h).is_empty());
}

#[test]
fn laz_decodes_like_las() {
    let vlr = laz::LazVlrBuilder::default()
        .with_point_format(2, 0)
        .unwrap()
        .build();
    let (h, recs) = las_file(2, &las_pts(), Some(&vlr));
    let mut cur = std::io::Cursor::new(h);
    cur.set_position(cur.get_ref().len() as u64);
    laz::compress_buffer(&mut cur, &recs, vlr).unwrap();
    let laz_bytes = cur.into_inner();
    let (mut plain, r) = las_file(2, &las_pts(), None);
    plain.extend(r);
    assert_eq!(rd(Format::Laz, &laz_bytes), rd(Format::Las, &plain));
}

fn laz_bytes(minor: u8) -> Vec<u8> {
    let vlr = laz::LazVlrBuilder::default()
        .with_point_format(2, 0)
        .unwrap()
        .build();
    let (h, recs) = las_file(minor, &las_pts(), Some(&vlr));
    let mut cur = std::io::Cursor::new(h);
    cur.set_position(cur.get_ref().len() as u64);
    laz::compress_buffer(&mut cur, &recs, vlr).unwrap();
    cur.into_inner()
}

#[test]
fn laz_with_a_damaged_point_count_is_an_error_not_a_huge_allocation() {
    let mut d = laz_bytes(4);
    // 2^40 points: the old reader asked for 26 TB before decoding and the process aborted
    d[247..255].copy_from_slice(&(1u64 << 40).to_le_bytes());
    let e = read_bytes(Format::Laz, &d, &mut ()).unwrap_err();
    assert!(e.contains("damaged"), "{e}");
}

#[test]
fn a_file_over_the_point_cap_keeps_every_kth_point() {
    let (mut plain, r) = las_file(2, &las_pts(), None);
    plain.extend(r);
    let full = rd(Format::Las, &plain);
    assert_eq!(full.file_points, 0);
    for d in [plain, laz_bytes(2)] {
        let mut ticks = 0;
        let mut prog = |_: u64, _: u64| {
            ticks += 1;
            true
        };
        let c = las::read_capped(&d, &mut prog, 300).unwrap();
        assert!(ticks >= 2);
        // 1000 points, at most 300: every 4th, evenly over the file
        assert_eq!((c.len(), c.file_points), (250, 1000));
        assert!(near(c.world(1), full.world(4)), "{:?}", c.world(1));
        assert!(near(c.world(249), full.world(996)));
        assert_eq!(c.intensity[249], 996);
    }
}

#[test]
fn an_e57_header_claiming_too_many_points_is_an_error_not_a_huge_allocation() {
    // 2^40 points in a 10 kB file: the old reader reserved for the claim before reading
    let e = e57_budget(1 << 40, 10_000, MAX_POINTS).unwrap_err();
    assert!(e.contains("damaged"), "{e}");
    let (every, reserve) = e57_budget(200, 10_000, 50).unwrap();
    assert_eq!((every, reserve), (4, 50));
    // a claim the file can hold but memory cannot: thinned, the reserve stays small
    let (every, reserve) = e57_budget(600_000_000, 1 << 30, MAX_POINTS).unwrap();
    assert_eq!(every, 8);
    assert!(reserve <= MAX_POINTS as usize);
}

#[test]
fn e57_reads_every_scan() {
    use e57::{E57Writer, Record, RecordValue as V};
    let path = std::env::temp_dir().join(format!("ddc-pc-{}.e57", std::process::id()));
    let mut w = E57Writer::from_file(&path, "file-guid").unwrap();
    for s in 0..2 {
        let proto = vec![
            Record::CARTESIAN_X_F64,
            Record::CARTESIAN_Y_F64,
            Record::CARTESIAN_Z_F64,
            Record::COLOR_RED_U8,
            Record::COLOR_GREEN_U8,
            Record::COLOR_BLUE_U8,
        ];
        let mut pc = w.add_pointcloud(&format!("scan-{s}"), proto).unwrap();
        for i in 0..100 {
            let f = i as f64 + 1000.0 * s as f64;
            pc.add_point(vec![
                V::Double(f),
                V::Double(-f),
                V::Double(2.0),
                V::Integer(255),
                V::Integer(0),
                V::Integer(s),
            ])
            .unwrap();
        }
        pc.finalize().unwrap();
    }
    w.finalize().unwrap();
    drop(w);
    let c = read_path(&path, &mut ()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    // over the cap: every k-th point, evenly over both scans
    let thin = read_e57_capped(std::io::Cursor::new(&bytes), &mut (), 50).unwrap();
    assert_eq!((thin.len(), thin.file_points), (50, 200));
    assert!(near(thin.world(30), c.world(120)), "{:?}", thin.world(30));
    assert_eq!(c.len(), 200);
    assert!(
        near(c.world(150), [1050.0, -1050.0, 2.0]),
        "{:?}",
        c.world(150)
    );
    assert_eq!(c.rgb[150], [255, 0, 1]);
}

fn grid(n: usize) -> Vec<[f32; 3]> {
    let mut v = Vec::with_capacity(n * n * n);
    for x in 0..n {
        for y in 0..n {
            for z in 0..n {
                v.push([x as f32 * 0.1, y as f32 * 0.1, z as f32 * 0.05]);
            }
        }
    }
    v
}

#[test]
fn octree_holds_every_point_once() {
    let pts = grid(40);
    let t = Octree::build(&pts, 4096);
    let mut seen = vec![0u8; pts.len()];
    for &i in &t.order {
        seen[i as usize] += 1;
    }
    assert!(seen.iter().all(|&s| s == 1));
    assert!(t.nodes.len() > 8);
    assert!(t.nodes.iter().all(|n| n.len as usize <= 4096));
    for (k, n) in t.nodes.iter().enumerate() {
        assert!(t
            .points_of(k as u32)
            .iter()
            .all(|&i| n.bounds.contains(pts[i as usize])));
    }
}

#[test]
fn octree_select_keeps_the_budget_and_starts_coarse() {
    let pts = grid(40);
    let t = Octree::build(&pts, 4096);
    let s = t.select([2.0, 2.0, 10.0], 20_000, None);
    assert!(s.points <= 20_000 && s.points > 10_000, "{}", s.points);
    assert_eq!(s.nodes[0], 0);
    let all = t.select([0.0; 3], usize::MAX, None);
    assert_eq!(all.points, pts.len());
    assert!(t.select([0.0; 3], 0, None).nodes.is_empty());
}

#[test]
fn octree_select_prefers_what_is_near_the_eye() {
    let pts = grid(40);
    let t = Octree::build(&pts, 2048);
    let s = t.select([0.0, 0.0, 0.0], 12_000, None);
    let near_pts = t
        .visible(&s, &pts, None)
        .filter(|&i| pts[i as usize][0] < 1.0)
        .count();
    let far_pts = t
        .visible(&s, &pts, None)
        .filter(|&i| pts[i as usize][0] > 3.0)
        .count();
    assert!(near_pts > far_pts, "near {near_pts} far {far_pts}");
}

#[test]
fn section_box_clips_nodes_and_points() {
    let pts = grid(40);
    let t = Octree::build(&pts, 4096);
    let bx = Aabb {
        min: [1.0, 1.0, 0.0],
        max: [2.0, 2.0, 0.5],
    };
    let s = t.select([1.5, 1.5, 5.0], usize::MAX, Some(&bx));
    assert!(s.clip_points);
    let vis: Vec<u32> = t.visible(&s, &pts, Some(&bx)).collect();
    assert!(!vis.is_empty());
    assert!(vis.iter().all(|&i| bx.contains(pts[i as usize])));
    let inside = pts.iter().filter(|p| bx.contains(**p)).count();
    assert_eq!(vis.len(), inside);
    // a level band far above the cloud shows nothing
    let band = Aabb {
        min: [-1e9, -1e9, 50.0],
        max: [1e9, 1e9, 53.0],
    };
    assert!(t.select([0.0; 3], usize::MAX, Some(&band)).nodes.is_empty());
}

#[test]
fn octree_of_one_spot_does_not_loop() {
    let pts = vec![[1.0f32, 1.0, 1.0]; 10_000];
    let t = Octree::build(&pts, 100);
    assert_eq!(t.order.len(), 10_000);
    assert!(t.nodes.iter().all(|n| n.depth <= 20));
    assert!(Octree::build(&[], 10).nodes.is_empty());
}

#[test]
fn reference_round_trips_and_places_points() {
    let mut r = PointCloudRef::new("scans/site.e57");
    assert_eq!(r.name, "site");
    r.offset = [-500000.0, -5400000.0, 0.0];
    r.rotation_deg = 90.0;
    let j = serde_json::to_string(&r).unwrap();
    let back: PointCloudRef = serde_json::from_str(&j).unwrap();
    assert_eq!(back, r);
    let old: PointCloudRef = serde_json::from_str(r#"{"name":"a","path":"a.las"}"#).unwrap();
    assert!(old.visible && old.point_px == 2.0 && old.color == ColorMode::Rgb);
    assert!(near(r.place([1.0, 0.0, 3.0]), [-500000.0, -5399999.0, 3.0]));
}

#[test]
fn a_budget_inside_one_node_takes_an_even_part_of_it() {
    let pts = grid(30);
    let t = Octree::build(&pts, 100_000);
    assert_eq!(t.nodes.len(), 1);
    let s = t.select([0.0; 3], 1000, None);
    assert_eq!(s.points, 1000);
    let vis: Vec<u32> = t.visible(&s, &pts, None).collect();
    assert_eq!(vis.len(), 1000);
    // spread over the whole cloud, not the first rows of the file
    let far = vis.iter().filter(|&&i| pts[i as usize][0] > 2.0).count();
    assert!(far > 200, "{far}");
}

#[test]
fn a_clipped_budget_is_spent_on_points_inside_the_box() {
    let pts = grid(40);
    let t = Octree::build(&pts, 4096);
    // a thin band: every node crosses it, few points lie in it
    let band = Aabb {
        min: [0.0, 0.0, 0.9],
        max: [4.0, 4.0, 1.0],
    };
    let inside = pts.iter().filter(|p| band.contains(**p)).count();
    let budget = inside / 2;
    let s = t.select_clipped(&pts, [2.0, 2.0, 5.0], budget, Some(&band));
    let drawn = t.visible(&s, &pts, Some(&band)).count();
    assert_eq!(drawn, s.points);
    assert_eq!(s.points, budget, "the whole budget is drawn");
    let all = t.select_clipped(&pts, [2.0, 2.0, 5.0], usize::MAX, Some(&band));
    assert_eq!(t.visible(&all, &pts, Some(&band)).count(), inside);
    // the node-level selection charges cut points too and draws fewer
    let coarse = t.select([2.0, 2.0, 5.0], budget, Some(&band));
    assert!(t.visible(&coarse, &pts, Some(&band)).count() < budget);
}
