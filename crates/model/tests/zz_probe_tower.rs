// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Diagnostic only: every brace end of the 300 m tower the connection search leaves out.
use ddc_geom::steel::lattice::MemRole;
use ddc_geom::steel::tower;
use ddc_model::Model;

#[test]
fn probe_tower_conn_skips() {
    let f = tower::lattice_tower_300(&tower::TowerParams::default()).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let ids = m.add_steel_frame(lv, &f).unwrap();
    let column = |r: MemRole, a: ddc_geom::V3, b: ddc_geom::V3| {
        (matches!(r, MemRole::Column) || (matches!(r, MemRole::Chord) && f.chords_are_columns)) && (a.z - b.z).abs() > 1e-3
    };
    let braces: Vec<_> = f
        .members
        .iter()
        .filter(|x| {
            let (a, b) = (f.nodes[x.a as usize], f.nodes[x.b as usize]);
            !column(x.role, a, b) && !matches!(x.role, MemRole::Beam | MemRole::Girder)
        })
        .collect();
    let mut out = String::new();
    for s in m.steel_conn_audit().unwrap() {
        let who = ids.braces.iter().position(|i| *i == s.member.1).map(|k| {
            let x = braces[k];
            format!("{:?} {} {:?}->{:?}", x.role, f.sections[x.sec as usize], f.nodes[x.a as usize], f.nodes[x.b as usize])
        });
        out += &format!("SKIP {:?} {who:?} host {:?} at {:?} : {}
", s.member, s.host, s.at, s.reason);
        if let Some(("brace", h)) = s.host.as_ref().map(|h| (h.0.as_str(), h.1)) {
            if let Some(k) = ids.braces.iter().position(|i| *i == h) {
                let x = braces[k];
                out += &format!("   HOST {:?} {:?}->{:?}
", x.role, f.nodes[x.a as usize], f.nodes[x.b as usize]);
            }
        }
        let at = ddc_geom::V3 { x: s.at[0], y: s.at[1], z: s.at[2] };
        for x in f.members.iter().filter(|x| (f.nodes[x.a as usize] - at).len() < 1e-3 || (f.nodes[x.b as usize] - at).len() < 1e-3) {
            out += &format!("   AT {:?} {} {:?}->{:?} n {:?}
", x.role, f.sections[x.sec as usize], f.nodes[x.a as usize], f.nodes[x.b as usize], x.n);
        }
    }
    assert!(out.is_empty(), "{out}");
}
