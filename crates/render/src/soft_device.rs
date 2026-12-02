// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One offscreen software device at a time. The Windows software adapter (d3d10warp) can read out
//! of bounds in its own shader compiler threads while two devices of a process draw in parallel.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::sync::{Mutex, MutexGuard, PoisonError};

static ONE: Mutex<()> = Mutex::new(());

thread_local! {
    static HELD: RefCell<Option<MutexGuard<'static, ()>>> = const { RefCell::new(None) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Held for the life of a device; a thread may hold several. Must drop after the device, so it is
/// the last field of a struct and is declared before the device in a function.
pub(crate) struct Hold(PhantomData<*const ()>);

/// Waits until no other thread has a software device open. `None` unless it is
/// the DX12 software adapter.
pub(crate) fn hold(info: &wgpu::AdapterInfo) -> Option<Hold> {
    if info.device_type != wgpu::DeviceType::Cpu || info.backend != wgpu::Backend::Dx12 {
        return None;
    }
    if DEPTH.get() == 0 {
        let g = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        HELD.with(|h| *h.borrow_mut() = Some(g));
    }
    DEPTH.set(DEPTH.get() + 1);
    Some(Hold(PhantomData))
}

impl Drop for Hold {
    fn drop(&mut self) {
        let left = DEPTH.get() - 1;
        DEPTH.set(left);
        if left == 0 {
            HELD.with(|h| *h.borrow_mut() = None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn info(device_type: wgpu::DeviceType, backend: wgpu::Backend) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo {
            name: String::new(),
            vendor: 0,
            device: 0,
            device_type,
            driver: String::new(),
            driver_info: String::new(),
            backend,
        }
    }

    #[test]
    fn software_devices_of_threads_never_overlap() {
        let warp = info(wgpu::DeviceType::Cpu, wgpu::Backend::Dx12);
        let (open, most) = (AtomicU32::new(0), AtomicU32::new(0));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let first = hold(&warp);
                    let second = hold(&warp);
                    drop(first);
                    most.fetch_max(open.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    open.fetch_sub(1, Ordering::SeqCst);
                    drop(second);
                });
            }
        });
        assert_eq!(most.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn hardware_devices_do_not_wait() {
        assert!(hold(&info(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Dx12)).is_none());
        assert!(hold(&info(wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan)).is_none());
    }
}
