// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Adapter of the kernel under test. The only file that knows it.

use crate::hist::{Kind, Op, Tool};
use crate::solid::*;
use crate::vec::*;
use kernel_a::blend;
use kernel_a::boolean;
use kernel_a::check;
use kernel_a::codec;
use kernel_a::edit::{self, Wall};
use kernel_a::math::{Frame, Vec2, Vec3};
use kernel_a::measure;
use kernel_a::mesh::{self, MeshOptions};
use kernel_a::pick::faces_named;
use kernel_a::primitive;
use kernel_a::profile::{NamedSegment, Profile};
use kernel_a::sweep::{self, Helix};
use kernel_a::topo::{Brep, FaceId};
use kernel_a::Error;
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub struct A(pub Brep);

fn v(p: P) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn frame(f: &Fr) -> Result<Frame, Fail> {
    Frame::new(v(f.o), v(f.z), v(f.x)).map_err(fail)
}

fn fail(e: Error) -> Fail {
    match e {
        Error::Unsupported(m) => Fail::Unsupported(m),
        other => Fail::Refused(other.to_string()),
    }
}

impl ExactSolid for A {
    fn tool(t: &Tool, name: &str) -> Result<A, Fail> {
        let f = frame(&t.f)?;
        let b = match t.k {
            Kind::Block(s) => primitive::block(&f, v(s), name),
            Kind::Cyl { r, h } => primitive::cylinder(&f, r, h, name),
            Kind::Cone { a, b, h } => primitive::cone(&f, a, b, h, name),
            Kind::Ball(r) => primitive::sphere(&f, r, name),
            Kind::Slot { l, r, h } => {
                let p = Profile::outline(vec![
                    NamedSegment::line(Vec2::new(0.0, -r), Vec2::new(l, -r), "v_min"),
                    NamedSegment::arc(Vec2::new(l, 0.0), r, -FRAC_PI_2, PI, "right"),
                    NamedSegment::line(Vec2::new(l, r), Vec2::new(0.0, r), "v_max"),
                    NamedSegment::arc(Vec2::new(0.0, 0.0), r, FRAC_PI_2, PI, "left"),
                ]);
                sweep::extrude(&p, &f, h, name)
            }
        };
        b.map(A).map_err(fail)
    }

    fn combine(&self, o: &A, op: Op) -> Result<A, Fail> {
        match op {
            Op::Add => boolean::union(&self.0, &o.0),
            Op::Cut => boolean::difference(&self.0, &o.0),
            Op::Keep => boolean::intersection(&self.0, &o.0),
        }
        .map(A)
        .map_err(fail)
    }

    fn round(&self, edges: &[Pair], r: f64) -> Result<A, Fail> {
        blend::fillet(&self.0, edges, r, "round").map(A).map_err(fail)
    }

    fn chamfer(&self, edges: &[Pair], d: f64) -> Result<A, Fail> {
        blend::chamfer(&self.0, edges, d, "bevel").map(A).map_err(fail)
    }

    fn shell(&self, open: &[&str], wall: f64) -> Result<A, Fail> {
        let picked: BTreeSet<FaceId> = open.iter().flat_map(|n| faces_named(&self.0, n)).collect();
        let picked: Vec<FaceId> = picked.into_iter().collect();
        edit::shell(&self.0, &picked, wall, Wall::Inward, "shell").map(A).map_err(fail)
    }

    fn screw(&self, s: &Screw, op: Op) -> Result<A, Fail> {
        // the flanks run on past the wall, into the air of a groove or the body under a ridge
        let run = 0.1 * (s.tip - s.wall).abs();
        let out = (s.tip - s.wall).signum();
        let slope = (s.at_wall - s.at_tip) / (s.tip - s.wall).abs();
        let (r0, w0) = (s.wall - out * run, s.at_wall + slope * run);
        let mut pts = [Vec2::new(r0, -w0), Vec2::new(s.tip, -s.at_tip), Vec2::new(s.tip, s.at_tip), Vec2::new(r0, w0)];
        if out < 0.0 {
            pts.reverse();
        }
        let p = Profile::polygon(&pts, &["low", "tip", "high", "foot"]);
        let radial = Vec3::new(0.8, 0.6, 0.0);
        let f = Frame::new(Vec3::new(0.0, 0.0, s.from), radial.cross(Vec3::Z), radial).map_err(fail)?;
        let h = Helix { origin: Vec3::ZERO, axis: Vec3::Z, rise: s.pitch / TAU, sign: if s.left { -1.0 } else { 1.0 } };
        let thread = sweep::helix(&p, &f, &h, s.turns * TAU, "thread").map_err(fail)?;
        self.combine(&A(thread), op)
    }

    fn volume(&self) -> f64 {
        measure::volume(&self.0)
    }

    fn area(&self) -> f64 {
        measure::area(&self.0)
    }

    fn centre(&self) -> P {
        measure::mass_properties(&self.0).centre.to_array()
    }

    fn faces(&self) -> usize {
        self.0.face_count()
    }

    fn faults(&self) -> Vec<String> {
        check::check(&self.0).iter().map(|i| i.to_string()).collect()
    }

    fn tris(&self, linear: f64, angular: f64) -> Result<Tris, Fail> {
        let m = mesh::tessellate(&self.0, &MeshOptions::new(linear, angular)).map_err(fail)?;
        Ok(Tris { p: m.positions.iter().map(|q| q.to_array()).collect(), t: m.triangles })
    }

    fn bytes(&self) -> Vec<u8> {
        codec::to_bytes(std::slice::from_ref(&self.0))
    }
}
