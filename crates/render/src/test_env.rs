// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a picture test may leave out. A machine without a graphics adapter skips such a test,
//! which then reads as passed; the CI jobs that have an adapter set the variables below, and
//! there the same skip is a failure. Not gated by `cfg(test)`: the tests of ddc-app use it too.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Set where a graphics adapter is present: a test that finds none fails.
pub const REQUIRE_GPU: &str = "DDC_REQUIRE_GPU";
/// Set where the reference pictures are checked out: a missing one fails.
pub const REQUIRE_GOLDEN: &str = "DDC_GOLDEN_REQUIRE";
/// Set to `1` where the Khronos validation layer is installed: a test that needs it fails without.
pub const REQUIRE_VALIDATION: &str = "DDC_REQUIRE_VALIDATION";

static SKIPS: AtomicUsize = AtomicUsize::new(0);

#[track_caller]
fn skip(what: &str, why: &str, var: &str, required: bool) {
    let n = SKIPS.fetch_add(1, Ordering::Relaxed) + 1;
    eprintln!("SKIP ({what}, #{n}): {why}");
    assert!(!required, "{what}, and {var} is set: {why}");
}

fn is_set(var: &str) -> bool {
    std::env::var_os(var).is_some()
}

/// The test drew nothing: no adapter, no device, or the picture failed.
#[track_caller]
pub fn gpu_skipped(why: &str) {
    skip("no GPU", why, REQUIRE_GPU, is_set(REQUIRE_GPU));
}

/// The Vulkan validation layer did not load, so nothing was validated.
#[track_caller]
pub fn validation_skipped(why: &str) {
    let required = std::env::var_os(REQUIRE_VALIDATION).is_some_and(|v| v == "1");
    skip("no validation layer", why, REQUIRE_VALIDATION, required);
}

/// The picture has no reference file to be compared with.
#[track_caller]
pub fn golden_missing(file: &str) {
    skip("no golden reference", file, REQUIRE_GOLDEN, is_set(REQUIRE_GOLDEN));
}

/// The value; without one the test is skipped, or fails as above.
#[track_caller]
pub fn gpu_or_skip<T>(r: Result<T, String>) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(e) => {
            gpu_skipped(&e);
            None
        }
    }
}

/// Tests open their devices one at a time: many at once on the software Vulkan driver crashed in
/// `vkGetDeviceProcAddr`. Held from the instance to the device, never while drawing. `None` on
/// Windows: `soft_device::hold` is taken inside, and a thread that has one would deadlock.
#[cfg(test)]
pub(crate) fn one_device_at_a_time() -> Option<std::sync::MutexGuard<'static, ()>> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    (!cfg!(windows)).then(|| LOCK.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skip_passes_where_nothing_is_required() {
        skip("no GPU", "none", REQUIRE_GPU, false);
    }

    #[test]
    #[should_panic(expected = "DDC_REQUIRE_GPU is set: none")]
    fn a_missing_adapter_fails_where_one_is_required() {
        skip("no GPU", "none", REQUIRE_GPU, true);
    }

    #[test]
    #[should_panic(expected = "DDC_GOLDEN_REQUIRE is set: a.rgba")]
    fn a_missing_golden_fails_where_the_files_are_required() {
        skip("no golden reference", "a.rgba", REQUIRE_GOLDEN, true);
    }

    /// The public helpers follow the variables of this very run.
    #[test]
    fn the_helpers_read_their_variables() {
        let fails = |f: fn()| std::panic::catch_unwind(f).is_err();
        assert_eq!(fails(|| gpu_skipped("probe")), is_set("DDC_REQUIRE_GPU"));
        assert_eq!(fails(|| golden_missing("probe")), is_set("DDC_GOLDEN_REQUIRE"));
        assert_eq!(gpu_or_skip(Ok(7)), Some(7));
    }
}
