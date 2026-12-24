// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Does D3D12 refuse DXIL whose hash is wrong, and take what dxcompiler.dll alone signed?
#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#include <dxcapi.h>
#include <wrl/client.h>
#include <cstdio>
#include <vector>
using Microsoft::WRL::ComPtr;
typedef std::vector<unsigned char> Bytes;

static void must(HRESULT hr, const char *what) {
    if (FAILED(hr)) { printf("sign: %s failed 0x%08lx\n", what, hr); exit(2); }
}
static Bytes bytes(IDxcBlob *b) {
    const unsigned char *p = (const unsigned char *)b->GetBufferPointer();
    return Bytes(p, p + b->GetBufferSize());
}
static void show(const char *name, const Bytes &b) {
    printf("sign: %s hash ", name);
    for (int i = 4; i < 20; i++) printf("%02x", b[i]);
    printf("\n");
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 2) return 2;
    HMODULE dll = LoadLibraryW(argv[1]);
    if (!dll) { printf("sign: cannot load the library\n"); return 2; }
    auto create = (DxcCreateInstanceProc)GetProcAddress(dll, "DxcCreateInstance");
    ComPtr<IDxcCompiler3> compiler;
    ComPtr<IDxcValidator> validator;
    must(create(CLSID_DxcCompiler, IID_PPV_ARGS(&compiler)), "compiler");
    must(create(CLSID_DxcValidator, IID_PPV_ARGS(&validator)), "validator of dxcompiler.dll");

    const char *src = "[numthreads(1,1,1)] void main() {}";
    DxcBuffer buf = { src, strlen(src), DXC_CP_UTF8 };
    // -Vd as wgpu 25 passes it: the validator call below is what signs
    const wchar_t *args[] = { L"-E", L"main", L"-T", L"cs_6_0", L"-Vd" };
    ComPtr<IDxcResult> res;
    must(compiler->Compile(&buf, args, _countof(args), nullptr, IID_PPV_ARGS(&res)), "compile");
    HRESULT status;
    must(res->GetStatus(&status), "status");
    must(status, "shader");
    ComPtr<IDxcBlob> blob;
    must(res->GetOutput(DXC_OUT_OBJECT, IID_PPV_ARGS(&blob), nullptr), "object");
    Bytes unsigned_ = bytes(blob.Get());
    ComPtr<IDxcOperationResult> val;
    must(validator->Validate(blob.Get(), DxcValidatorFlags_InPlaceEdit, &val), "validate");
    must(val->GetStatus(&status), "validate status");
    must(status, "validation");
    Bytes good = bytes(blob.Get());
    Bytes zeroed = good, flipped = good;
    for (int i = 4; i < 20; i++) zeroed[i] = 0;
    flipped[4] ^= 1;
    show("as compiled", unsigned_);
    show("after Validate", good);

    ComPtr<ID3D12Device> device;
    must(D3D12CreateDevice(nullptr, D3D_FEATURE_LEVEL_11_0, IID_PPV_ARGS(&device)), "device");
    ComPtr<IDXGIFactory4> factory;
    must(CreateDXGIFactory1(IID_PPV_ARGS(&factory)), "factory");
    ComPtr<IDXGIAdapter1> adapter;
    LUID luid = device->GetAdapterLuid();
    must(factory->EnumAdapterByLuid(luid, IID_PPV_ARGS(&adapter)), "adapter");
    DXGI_ADAPTER_DESC1 desc;
    adapter->GetDesc1(&desc);
    printf("sign: adapter %ls\n", desc.Description);

    D3D12_ROOT_SIGNATURE_DESC rs = {};
    ComPtr<ID3DBlob> rsBlob, err;
    must(D3D12SerializeRootSignature(&rs, D3D_ROOT_SIGNATURE_VERSION_1, &rsBlob, &err), "serialize");
    ComPtr<ID3D12RootSignature> root;
    must(device->CreateRootSignature(0, rsBlob->GetBufferPointer(), rsBlob->GetBufferSize(), IID_PPV_ARGS(&root)), "root");

    int wrong = 0;
    // the refused ones first: nothing accepted can be in a cache yet
    struct Case { const char *name; const Bytes *dxil; bool take; } cases[] = {
        { "zeroed hash", &zeroed, false }, { "one bit of the hash flipped", &flipped, false },
        { "as compiled, never validated", &unsigned_, false }, { "signed by dxcompiler.dll", &good, true } };
    for (const Case &c : cases) {
        D3D12_COMPUTE_PIPELINE_STATE_DESC pso = {};
        pso.pRootSignature = root.Get();
        pso.CS = { c.dxil->data(), c.dxil->size() };
        ComPtr<ID3D12PipelineState> state;
        HRESULT hr = device->CreateComputePipelineState(&pso, IID_PPV_ARGS(&state));
        bool ok = SUCCEEDED(hr) == c.take;
        wrong += !ok;
        printf("sign: %s: %s (0x%08lx) %s\n", c.name, SUCCEEDED(hr) ? "taken" : "refused", hr, ok ? "as expected" : "UNEXPECTED");
    }
    return wrong ? 1 : 0;
}
