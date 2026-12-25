// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not for merge: what choosing the DX12 compiler costs at the start. DDC_DXC_DIR names the library.
#![cfg(windows)]
use ddc_render::wgpu;
use std::time::Instant;

fn instance(c: &wgpu::Dx12Compiler) -> wgpu::Instance {
    let mut d = wgpu::InstanceDescriptor { backends: wgpu::Backends::DX12, flags: wgpu::InstanceFlags::empty(), ..Default::default() };
    d.backend_options.dx12.shader_compiler = c.clone();
    wgpu::Instance::new(&d)
}

fn listed(c: &wgpu::Dx12Compiler) -> usize {
    instance(c).enumerate_adapters(wgpu::Backends::DX12).len()
}

fn trial(c: &wgpu::Dx12Compiler) {
    let adapter = instance(c)
        .enumerate_adapters(wgpu::Backends::DX12)
        .into_iter()
        .find(|a| a.get_info().device_type != wgpu::DeviceType::Cpu)
        .expect("hardware adapter");
    let (device, _queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("device");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl("@compute @workgroup_size(1) fn main() {}".into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
}

#[test]
fn start_cost_probe() {
    let Some(dir) = std::env::var_os("DDC_DXC_DIR") else { return println!("probe: DDC_DXC_DIR not set") };
    let path = std::path::Path::new(&dir).join("dxcompiler.dll").to_string_lossy().into_owned();
    let dxc = wgpu::Dx12Compiler::DynamicDxc { dxc_path: path.clone(), dxil_path: path, max_shader_model: wgpu::DxcShaderModel::V6_5 };
    let fxc = wgpu::Dx12Compiler::Fxc;
    // what the program opens anyway, first, so the rest is not charged with loading D3D12
    let t = Instant::now();
    let n = listed(&fxc);
    println!("probe: first instance and list: {} ms, {n} adapters", t.elapsed().as_millis());
    let mut steps = |what: &str, f: &dyn Fn()| {
        let t = Instant::now();
        f();
        println!("probe: {what}: {} ms", t.elapsed().as_millis());
    };
    steps("list with DXC", &|| drop(listed(&dxc)));
    steps("list with FXC again", &|| drop(listed(&fxc)));
    steps("trial pipeline with DXC", &|| trial(&dxc));
}
