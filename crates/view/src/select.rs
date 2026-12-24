// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Selection rules that do not depend on what is being selected.

/// Box mode by on-screen drag direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxMode {
    Window,
    Crossing,
}

impl BoxMode {
    /// Left-to-right is window, right-to-left is crossing.
    pub fn from_drag(x0: f32, x1: f32) -> Self {
        if x1 >= x0 {
            BoxMode::Window
        } else {
            BoxMode::Crossing
        }
    }
}

/// Ctrl adds to the selection, Shift removes, otherwise replaces.
pub fn combine<T: Copy + PartialEq>(cur: &[T], new: &[T], ctrl: bool, shift: bool) -> Vec<T> {
    if shift {
        return cur.iter().copied().filter(|s| !new.contains(s)).collect();
    }
    let mut v = if ctrl { cur.to_vec() } else { vec![] };
    for s in new {
        if !v.contains(s) {
            v.push(*s);
        }
    }
    v
}
