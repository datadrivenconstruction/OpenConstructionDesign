// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Switches of a diagnostic branch, never merged.

use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Mutex;

/// Roof engine of the plate skeleton: 0 current, 1 v2.1.0, 2 at 9fbe67acf, 3 at 3985de061.
pub static ROOF: AtomicUsize = AtomicUsize::new(0);
pub static NO_EAST: AtomicBool = AtomicBool::new(false);
/// Ring and skeleton faces of every plate skeleton built.
pub static FACES: Mutex<Vec<(Vec<(f64, f64)>, Vec<Vec<(f64, f64)>>)>> = Mutex::new(Vec::new());
/// Every skeleton that failed: roof engine, ring, error.
pub static FAILS: Mutex<Vec<(usize, Vec<(f64, f64)>, String)>> = Mutex::new(Vec::new());
