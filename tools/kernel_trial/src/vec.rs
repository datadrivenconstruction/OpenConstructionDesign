// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plain vectors and frames of the trial, independent of the kernel under test. Unit: millimetre.

pub type P = [f64; 3];

pub fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: P, b: P) -> P {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}
pub fn unit(a: P) -> P {
    mul(a, 1.0 / len(a))
}

/// Orthonormal right-handed frame.
#[derive(Clone, Copy, Debug)]
pub struct Fr {
    pub o: P,
    pub x: P,
    pub y: P,
    pub z: P,
}

impl Fr {
    pub const WORLD: Fr = Fr { o: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] };

    pub fn at(o: P) -> Fr {
        Fr { o, ..Fr::WORLD }
    }
    pub fn new(o: P, z: P, x: P) -> Fr {
        let z = unit(z);
        let x = unit(sub(x, mul(z, dot(x, z))));
        Fr { o, x, y: cross(z, x), z }
    }
    pub fn dir(&self, l: P) -> P {
        add(add(mul(self.x, l[0]), mul(self.y, l[1])), mul(self.z, l[2]))
    }
    pub fn world(&self, l: P) -> P {
        add(self.o, self.dir(l))
    }
    pub fn dir_in(&self, d: P) -> P {
        [dot(d, self.x), dot(d, self.y), dot(d, self.z)]
    }
    pub fn local(&self, p: P) -> P {
        self.dir_in(sub(p, self.o))
    }
    /// This frame, given in the coordinates of `m`, in world coordinates.
    pub fn moved(&self, m: &Fr) -> Fr {
        Fr { o: m.world(self.o), x: m.dir(self.x), y: m.dir(self.y), z: m.dir(self.z) }
    }
}

/// Generator with integer state: the same numbers on every machine.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d);
        r.next();
        r.next();
        r
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    /// 0..n
    pub fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 33) % n
    }
    /// a..=b in steps of one half.
    pub fn half(&mut self, a: i64, b: i64) -> f64 {
        a as f64 + 0.5 * self.below((2 * (b - a) + 1) as u64) as f64
    }
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}
