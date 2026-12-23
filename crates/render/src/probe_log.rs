// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Probe only, never merged: what the graphics layer says before wgpu's lock guard hides it.

struct Log;

impl log::Log for Log {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Warn
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            eprintln!("PROBE {} {}: {}", r.level(), r.target(), r.args());
        }
    }
    fn flush(&self) {}
}

pub(crate) fn device(info: &wgpu::AdapterInfo, device: &wgpu::Device) {
    static LOG: Log = Log;
    if log::set_logger(&LOG).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
    eprintln!("PROBE adapter {} / {:?} / {:?} / driver {} {}", info.name, info.backend, info.device_type, info.driver, info.driver_info);
    device.on_uncaptured_error(Box::new(|e| panic!("PROBE uncaptured: {e}")));
    device.set_device_lost_callback(|reason, msg| eprintln!("PROBE device lost: {reason:?} {msg}"));
}
