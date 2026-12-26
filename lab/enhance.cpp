// Finish raw frames on the GPU: motion blur from real movement, resizing with
// RTX Video Super Resolution where the driver offers it, sharpening and a
// colour grade. NV12 frames in on stdin, NV12 frames out on stdout.
#define NOMINMAX
#include <d3d11_4.h>
#include <d3dcompiler.h>
#include <dxgi1_6.h>
#include <fcntl.h>
#include <io.h>
#include <winrt/base.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <condition_variable>
#include <cstdio>
#include <deque>
#include <map>
#include <mutex>
#include <string>
#include <thread>
#include <vector>
#include "enhance.hlsl.h"
using winrt::check_hresult;
using winrt::com_ptr;

struct Args {
    float source[2], out[2], crop[4], level[2], coarse[2];
    float first, step; int count; float total;
    float sharpen; int lut, depth; float noise;
};
struct Tex {
    com_ptr<ID3D11Texture2D> t;
    com_ptr<ID3D11ShaderResourceView> srv;
    com_ptr<ID3D11UnorderedAccessView> uav;
    UINT w = 0, h = 0;
};
constexpr int kLevels = 6;
struct Frame {
    Tex color, luma[kLevels];
};
struct Pair { Tex ahead, behind; };

struct Gpu {
    com_ptr<ID3D11Device> device;
    com_ptr<ID3D11DeviceContext> context;
    com_ptr<ID3D11Buffer> buffer;
    com_ptr<ID3D11SamplerState> smooth;
    std::map<std::string, com_ptr<ID3D11ComputeShader>> shaders;
    Args args{};
    Gpu() {
        D3D_FEATURE_LEVEL wanted = D3D_FEATURE_LEVEL_11_1;
        com_ptr<IDXGIFactory6> factory;
        com_ptr<IDXGIAdapter1> adapter;
        check_hresult(CreateDXGIFactory1(IID_PPV_ARGS(factory.put())));
        check_hresult(factory->EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                                          IID_PPV_ARGS(adapter.put())));
        check_hresult(D3D11CreateDevice(adapter.get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT, &wanted, 1, D3D11_SDK_VERSION, device.put(), nullptr, context.put()));
        // Games keep the graphics card when both want it.
        if (auto dxgi = device.try_as<IDXGIDevice>()) dxgi->SetGPUThreadPriority(-7);
        D3D11_BUFFER_DESC b{sizeof(Args), D3D11_USAGE_DEFAULT, D3D11_BIND_CONSTANT_BUFFER};
        check_hresult(device->CreateBuffer(&b, nullptr, buffer.put()));
        D3D11_SAMPLER_DESC s{};
        s.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR;
        s.AddressU = s.AddressV = s.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
        s.MaxLOD = D3D11_FLOAT32_MAX;
        check_hresult(device->CreateSamplerState(&s, smooth.put()));
    }
    ID3D11ComputeShader* shader(const char* name) {
        auto& found = shaders[name];
        if (!found) {
            com_ptr<ID3DBlob> code, errors;
            if (FAILED(D3DCompile(kShaders, sizeof(kShaders)-1, name, nullptr, nullptr, name, "cs_5_0",
                                  D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, code.put(), errors.put()))) {
                fprintf(stderr, "%s\n", errors ? static_cast<char*>(errors->GetBufferPointer()) : name);
                throw winrt::hresult_error(E_FAIL);
            }
            check_hresult(device->CreateComputeShader(code->GetBufferPointer(), code->GetBufferSize(), nullptr,
                                                      found.put()));
        }
        return found.get();
    }
    Tex texture(UINT w, UINT h, DXGI_FORMAT format) {
        Tex x;
        x.w = w; x.h = h;
        D3D11_TEXTURE2D_DESC d{w, h, 1, 1, format, {1, 0}, D3D11_USAGE_DEFAULT,
                               D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS};
        check_hresult(device->CreateTexture2D(&d, nullptr, x.t.put()));
        check_hresult(device->CreateShaderResourceView(x.t.get(), nullptr, x.srv.put()));
        check_hresult(device->CreateUnorderedAccessView(x.t.get(), nullptr, x.uav.put()));
        return x;
    }
    void run(const char* name, std::initializer_list<ID3D11ShaderResourceView*> in,
             std::initializer_list<ID3D11UnorderedAccessView*> out, UINT w, UINT h) {
        context->UpdateSubresource(buffer.get(), 0, nullptr, &args, 0, 0);
        ID3D11Buffer* b = buffer.get();
        ID3D11SamplerState* s = smooth.get();
        context->CSSetConstantBuffers(0, 1, &b);
        context->CSSetSamplers(0, 1, &s);
        context->CSSetShader(shader(name), nullptr, 0);
        context->CSSetShaderResources(0, static_cast<UINT>(in.size()), in.begin());
        context->CSSetUnorderedAccessViews(0, static_cast<UINT>(out.size()), out.begin(), nullptr);
        context->Dispatch((w+7)/8, (h+7)/8, 1);
        std::array<ID3D11ShaderResourceView*, 4> none{};
        std::array<ID3D11UnorderedAccessView*, 2> nothing{};
        context->CSSetShaderResources(0, 4, none.data());
        context->CSSetUnorderedAccessViews(0, 2, nothing.data(), nullptr);
    }
};

/// The driver's video scaler. It takes NV12 and gives RGB.
struct Scaler {
    com_ptr<ID3D11VideoDevice> device;
    com_ptr<ID3D11VideoContext1> context;
    com_ptr<ID3D11VideoProcessorEnumerator> list;
    com_ptr<ID3D11VideoProcessor> processor;
    com_ptr<ID3D11Texture2D> input;
    com_ptr<ID3D11UnorderedAccessView> y, c;
    com_ptr<ID3D11VideoProcessorInputView> from;
    com_ptr<ID3D11VideoProcessorOutputView> to;
    Tex output;
    bool super = false;
    Scaler(Gpu& gpu, UINT w, UINT h, const float* crop, UINT ow, UINT oh, bool want) {
        device = gpu.device.as<ID3D11VideoDevice>();
        context = gpu.context.as<ID3D11VideoContext1>();
        D3D11_VIDEO_PROCESSOR_CONTENT_DESC d{D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, {60, 1}, w, h, {60, 1}, ow, oh,
                                             D3D11_VIDEO_USAGE_OPTIMAL_QUALITY};
        check_hresult(device->CreateVideoProcessorEnumerator(&d, list.put()));
        check_hresult(device->CreateVideoProcessor(list.get(), 0, processor.put()));
        D3D11_TEXTURE2D_DESC t{w, h, 1, 1, DXGI_FORMAT_NV12, {1, 0}, D3D11_USAGE_DEFAULT, D3D11_BIND_UNORDERED_ACCESS};
        check_hresult(gpu.device->CreateTexture2D(&t, nullptr, input.put()));
        for (auto [view, format] : {std::pair{&y, DXGI_FORMAT_R8_UNORM}, std::pair{&c, DXGI_FORMAT_R8G8_UNORM}}) {
            CD3D11_UNORDERED_ACCESS_VIEW_DESC u(D3D11_UAV_DIMENSION_TEXTURE2D, format);
            check_hresult(gpu.device->CreateUnorderedAccessView(input.get(), &u, view->put()));
        }
        output.w = ow; output.h = oh;
        t = {ow, oh, 1, 1, DXGI_FORMAT_R8G8B8A8_UNORM, {1, 0}, D3D11_USAGE_DEFAULT,
             D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE};
        check_hresult(gpu.device->CreateTexture2D(&t, nullptr, output.t.put()));
        check_hresult(gpu.device->CreateShaderResourceView(output.t.get(), nullptr, output.srv.put()));
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC iv{0, D3D11_VPIV_DIMENSION_TEXTURE2D, {}};
        check_hresult(device->CreateVideoProcessorInputView(input.get(), list.get(), &iv, from.put()));
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC ov{D3D11_VPOV_DIMENSION_TEXTURE2D, {}};
        check_hresult(device->CreateVideoProcessorOutputView(output.t.get(), list.get(), &ov, to.put()));
        RECT part{lround(crop[0]), lround(crop[1]), lround(crop[0]+crop[2]), lround(crop[1]+crop[3])};
        RECT all{0, 0, static_cast<LONG>(ow), static_cast<LONG>(oh)};
        auto p = processor.get();
        context->VideoProcessorSetStreamFrameFormat(p, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        context->VideoProcessorSetStreamAutoProcessingMode(p, 0, FALSE);
        context->VideoProcessorSetStreamSourceRect(p, 0, TRUE, &part);
        context->VideoProcessorSetStreamDestRect(p, 0, TRUE, &all);
        context->VideoProcessorSetOutputTargetRect(p, TRUE, &all);
        context->VideoProcessorSetStreamColorSpace1(p, 0, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
        context->VideoProcessorSetOutputColorSpace1(p, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
        // The switch browsers and video players use for RTX Video.
        const GUID nvidia{0xd43ce1b3, 0x1f4b, 0x48ac, {0xba, 0xee, 0xc3, 0xc2, 0x53, 0x75, 0xe6, 0xf7}};
        struct { UINT version, method, enable; } info{1, 2, want ? 1u : 0u};
        super = SUCCEEDED(context->VideoProcessorSetStreamExtension(p, 0, &nvidia, sizeof info, &info)) && want;
    }
    void run() {
        D3D11_VIDEO_PROCESSOR_STREAM s{};
        s.Enable = TRUE;
        s.pInputSurface = from.get();
        check_hresult(context->VideoProcessorBlt(processor.get(), to.get(), 0, 1, &s));
    }
};

/// A few whole frames between a pipe thread and the GPU thread.
struct Belt {
    std::mutex lock;
    std::condition_variable changed;
    std::deque<std::vector<BYTE>> full, empty;
    bool ended = false;
    Belt(size_t count, size_t bytes) { for (size_t i = 0; i < count; i++) empty.emplace_back(bytes); }
    bool take(std::deque<std::vector<BYTE>>& from, std::vector<BYTE>& to) {
        std::unique_lock held(lock);
        changed.wait(held, [&] { return !from.empty() || ended; });
        if (from.empty()) return false;
        to = std::move(from.front());
        from.pop_front();
        return true;
    }
    void give(std::deque<std::vector<BYTE>>& to, std::vector<BYTE>&& value) {
        { std::lock_guard held(lock); to.push_back(std::move(value)); }
        changed.notify_all();
    }
    void end() {
        { std::lock_guard held(lock); ended = true; }
        changed.notify_all();
    }
};

// `kick` in ui/src/edit.rs, line for line. `t` is in seconds.
static std::array<double, 4> kicked(std::array<double, 4> v, int kick, double t) {
    const auto ease = [](double p) { p = std::clamp(p, 0., 1.); return p*p*(3-2*p); };
    const double end = 1-ease((t-0.6)/0.3);
    const double punch = kick&1 ? 0.24*ease(t/0.07)*std::exp(-5*std::max(t-0.07, 0.))*end : 0;
    const double shake = kick&2 ? 0.03*std::exp(-3.5*t)*end : 0;
    const double turn = 6.283185307179586*t, zoom = 1+punch+2.2*shake;
    const double w = v[2]/zoom, h = v[3]/zoom;
    return {v[0]+(v[2]-w)/2+shake*std::sin(9.5*turn)*w, v[1]+(v[3]-h)/2+0.8*shake*std::sin(12.5*turn+0.9)*h, w, h};
}

// Ordinary NV12 frames in, HDR frames out as P010. RTX Video guesses how bright
// light really was. The same switch as in Chromium's swap_chain_presenter.cc.
// NVIDIA's app can make the driver write "RTX HDR" into the top right corner.
// So the picture gets a strip above it, which takes the label and is cut off.
// With `white` in nits the frames are twice as high, and their lower half tells
// how bright the light really was. White there means that nobody knows.
// Without RTX Video, `gain` is how many times brighter than white a lamp gets.
static int brighten(UINT w, UINT h, bool plain, float white, float gain) {
    const UINT strip = white > 0 ? 0 : (h/8+15)/16*16, tall = white > 0 ? 2*h : h+strip;
    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    setvbuf(stdin, nullptr, _IONBF, 0);
    setvbuf(stdout, nullptr, _IONBF, 0);
    Gpu gpu;
    const auto device = gpu.device.as<ID3D11VideoDevice>();
    const auto context = gpu.context.as<ID3D11VideoContext1>();
    com_ptr<ID3D11VideoProcessorEnumerator> list;
    com_ptr<ID3D11VideoProcessor> processor;
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC d{D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, {60, 1}, w, tall, {60, 1}, w, tall,
                                         D3D11_VIDEO_USAGE_OPTIMAL_QUALITY};
    check_hresult(device->CreateVideoProcessorEnumerator(&d, list.put()));
    check_hresult(device->CreateVideoProcessor(list.get(), 0, processor.put()));
    const auto p = processor.get();
    const GUID nvidia{0xfdd62bb4, 0x620b, 0x4fd7, {0x9a, 0xb3, 0x1e, 0x59, 0xd0, 0xd5, 0x44, 0xb3}};
    UINT able = 0;
    if (white > 0 || FAILED(context->VideoProcessorGetStreamExtension(p, 0, &nvidia, sizeof able, &able)) || able != 1) plain = true;
    struct { UINT version, method, enable; } info{4, 3, 1};
    if (!plain && FAILED(context->VideoProcessorSetStreamExtension(p, 0, &nvidia, sizeof info, &info))) plain = true;
    com_ptr<ID3D11Texture2D> input;
    // The video processor refuses a texture that only shaders can read.
    D3D11_TEXTURE2D_DESC t{w, tall, 1, 1, DXGI_FORMAT_NV12, {1, 0}, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET};
    check_hresult(gpu.device->CreateTexture2D(&t, nullptr, input.put()));
    Tex shown;
    t.Format = DXGI_FORMAT_R10G10B10A2_UNORM;
    t.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
    check_hresult(gpu.device->CreateTexture2D(&t, nullptr, shown.t.put()));
    check_hresult(gpu.device->CreateShaderResourceView(shown.t.get(), nullptr, shown.srv.put()));
    com_ptr<ID3D11VideoProcessorInputView> from;
    com_ptr<ID3D11VideoProcessorOutputView> to;
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC iv{0, D3D11_VPIV_DIMENSION_TEXTURE2D, {}};
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC ov{D3D11_VPOV_DIMENSION_TEXTURE2D, {}};
    check_hresult(device->CreateVideoProcessorInputView(input.get(), list.get(), &iv, from.put()));
    check_hresult(device->CreateVideoProcessorOutputView(shown.t.get(), list.get(), &ov, to.put()));
    const RECT all{0, 0, LONG(w), LONG(tall)};
    context->VideoProcessorSetStreamFrameFormat(p, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
    context->VideoProcessorSetStreamAutoProcessingMode(p, 0, FALSE);
    context->VideoProcessorSetStreamSourceRect(p, 0, TRUE, &all);
    context->VideoProcessorSetStreamDestRect(p, 0, TRUE, &all);
    context->VideoProcessorSetOutputTargetRect(p, TRUE, &all);
    context->VideoProcessorSetStreamColorSpace1(p, 0, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
    context->VideoProcessorSetOutputColorSpace1(p, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
    const auto convert = [&](UINT number) {
        D3D11_VIDEO_PROCESSOR_STREAM s{};
        s.Enable = TRUE;
        s.pInputSurface = from.get();
        check_hresult(context->VideoProcessorBlt(p, to.get(), number, 1, &s));
    };
    // The driver does this for one program at a time. It accepts the wish of
    // every other one too, and then leaves its pictures as they are. So look
    // at what becomes of a grey one, and wait a little for a turn.
    const auto works = [](UINT pixel) {
        // 469 is this grey in HDR's own scale and no brighter than before,
        // which is what the others get. 906 has not even that. Lifted it is
        // near 660.
        const int value = pixel & 1023;
        return std::abs(value-469) > 25 && std::abs(value-906) > 25;
    };
    const D3D11_TEXTURE2D_DESC one{1, 1, 1, 1, DXGI_FORMAT_R10G10B10A2_UNORM, {1, 0}, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ};
    const auto lifted = [&] {
        std::vector<BYTE> grey(size_t(w)*tall*3/2, 128);
        std::fill_n(grey.begin(), size_t(w)*tall, BYTE(210));
        gpu.context->UpdateSubresource(input.get(), 0, nullptr, grey.data(), w, 0);
        convert(0);
        com_ptr<ID3D11Texture2D> pixel;
        check_hresult(gpu.device->CreateTexture2D(&one, nullptr, pixel.put()));
        const D3D11_BOX middle{w/2, tall/2, 0, w/2+1, tall/2+1, 1};
        gpu.context->CopySubresourceRegion(pixel.get(), 0, 0, 0, 0, shown.t.get(), 0, &middle);
        D3D11_MAPPED_SUBRESOURCE m;
        check_hresult(gpu.context->Map(pixel.get(), 0, D3D11_MAP_READ, 0, &m));
        const UINT value = *static_cast<const UINT*>(m.pData);
        gpu.context->Unmap(pixel.get(), 0);
        return works(value);
    };
    if (!plain) {
        const auto until = GetTickCount64()+12000;
        while (!lifted()) {
            if (GetTickCount64() > until || FAILED(context->VideoProcessorSetStreamExtension(p, 0, &nvidia, sizeof info, &info))) {
                plain = true;
                break;
            }
            Sleep(200);
        }
        if (plain) {
            info.enable = 0;
            context->VideoProcessorSetStreamExtension(p, 0, &nvidia, sizeof info, &info);
        }
    }
    fprintf(stderr, "hdr=%s\n", white > 0 ? "real" : plain ? "plain" : "rtx");
    Tex y = gpu.texture(w, h, DXGI_FORMAT_R16_UNORM), c = gpu.texture(w/2, h/2, DXGI_FORMAT_R16G16_UNORM);
    gpu.args.out[0] = float(w); gpu.args.out[1] = float(h);
    gpu.args.count = white > 0 ? 2 : plain;
    gpu.args.step = gain;
    gpu.args.first = float(strip);
    // What Vesper's own way knows about the picture, in blocks.
    const bool own = plain;
    const int side = std::max(2, int(std::lround(std::min(w, h)/270.)));
    const UINT bw = (w+side-1)/side, bh = (h+side-1)/side;
    gpu.args.depth = side;
    gpu.args.noise = 1;
    gpu.args.level[0] = float(bw); gpu.args.level[1] = float(bh);
    const auto map = [&] { return own ? gpu.texture(bw, bh, DXGI_FORMAT_R16G16B16A16_FLOAT) : Tex{}; };
    std::array<Tex, 2> survey{map(), map()}, held{map(), map()};
    Tex half = map(), near_by = map(), lift;
    if (own) lift = gpu.texture(bw, bh, DXGI_FORMAT_R16_FLOAT);
    Tex raised = gpu.texture(w, h, DXGI_FORMAT_R16G16B16A16_FLOAT);
    std::vector<BYTE> spots, before;
    struct Slot { com_ptr<ID3D11Texture2D> y, c, mark; };
    std::array<Slot, 3> slots;
    // The driver can give its turn to another program later on. A small patch
    // of that grey in the strip, away from the label, tells.
    const bool marked = !plain && strip >= 32;
    if (marked) for (auto& s : slots) check_hresult(gpu.device->CreateTexture2D(&one, nullptr, s.mark.put()));
    for (auto& s : slots) for (auto [made, src] : {std::pair{&s.y, &y}, std::pair{&s.c, &c}}) {
        src->t->GetDesc(&t);
        t.Usage = D3D11_USAGE_STAGING; t.BindFlags = 0; t.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        check_hresult(gpu.device->CreateTexture2D(&t, nullptr, made->put()));
    }
    std::vector<BYTE> in(size_t(w)*tall*3/2), out(size_t(w)*h*3);
    // The strip mirrors the picture, so it does not change how that is judged.
    const auto fill = [&](size_t at, UINT rows, UINT above) {
        BYTE* top = in.data()+at;
        if (fread(top+size_t(above)*w, 1, size_t(rows)*w, stdin) != size_t(rows)*w) return false;
        for (UINT r = 0; r < above; r++) memcpy(top+size_t(r)*w, top+size_t(2*above-1-r)*w, w);
        return true;
    };
    long long made = 0, sent = 0;
    const auto collect = [&] {
        Slot& s = slots[sent++%slots.size()];
        BYTE* at = out.data();
        if (marked) {
            D3D11_MAPPED_SUBRESOURCE m;
            check_hresult(gpu.context->Map(s.mark.get(), 0, D3D11_MAP_READ, 0, &m));
            const UINT value = *static_cast<const UINT*>(m.pData);
            gpu.context->Unmap(s.mark.get(), 0);
            if (!works(value)) throw std::runtime_error("RTX Video went to another program");
        }
        for (auto [tex, rows] : {std::pair{s.y.get(), h}, std::pair{s.c.get(), h/2}}) {
            D3D11_MAPPED_SUBRESOURCE m;
            check_hresult(gpu.context->Map(tex, 0, D3D11_MAP_READ, 0, &m));
            for (UINT r = 0; r < rows; r++, at += size_t(w)*2) memcpy(at, static_cast<BYTE*>(m.pData)+size_t(r)*m.RowPitch, size_t(w)*2);
            gpu.context->Unmap(tex, 0);
        }
        if (fwrite(out.data(), 1, out.size(), stdout) != out.size()) ExitProcess(4);
    };
    const UINT rows = tall-strip;
    while (fill(0, rows, strip) && fill(size_t(w)*tall, rows/2, strip/2)) {
        if (marked) for (UINT r = 0; r < 24; r++) {
            memset(in.data()+size_t(r)*w, 210, 24);
            if (r%2 == 0) memset(in.data()+size_t(tall+r/2)*w, 128, 24);
        }
        gpu.context->UpdateSubresource(input.get(), 0, nullptr, in.data(), w, 0);
        convert(UINT(made));
        if (own) {
            // A cut changes nearly everything at once.
            spots.clear();
            for (UINT r = strip+8; r < strip+h; r += h/36) for (UINT x = 8; x < w; x += w/64) spots.push_back(in[size_t(r)*w+x]);
            size_t other = 0, moved = 0;
            for (size_t i = 0; i < before.size(); i++) {
                const int by = std::abs(int(spots[i])-int(before[i]));
                other += by > 24;
                moved += by > 2;
            }
            const bool cut = before.empty() || other*2 > spots.size();
            before = spots;
            const auto &now = survey[made%2], &last = survey[(made+1)%2], &old = held[(made+1)%2], &fresh = held[made%2];
            gpu.run("Survey", {shown.srv.get()}, {now.uav.get()}, bw, bh);
            gpu.args.noise = cut;
            gpu.args.step = before.empty() ? 0 : std::clamp((float(moved)/float(spots.size())-.15f)/.25f, 0.f, 1.f);
            gpu.args.total = 0;
            gpu.run("Spread", {now.srv.get(), cut ? now.srv.get() : last.srv.get()}, {half.uav.get()}, bw, bh);
            gpu.args.total = 1;
            gpu.run("Spread", {half.srv.get(), nullptr}, {near_by.uav.get()}, bw, bh);
            gpu.run("Judge", {now.srv.get(), cut ? now.srv.get() : last.srv.get(), old.srv.get(), near_by.srv.get()}, {fresh.uav.get()}, bw, bh);
            gpu.run("Allow", {nullptr, nullptr, fresh.srv.get(), near_by.srv.get()}, {nullptr, lift.uav.get()}, bw, bh);
            gpu.args.noise = 1;
            gpu.args.step = gain;
        }
        gpu.args.total = white;
        gpu.run("Raise", {shown.srv.get(), lift.srv.get()}, {raised.uav.get()}, w, h);
        gpu.run("TallPack", {raised.srv.get()}, {y.uav.get()}, w, h);
        gpu.run("TallColor", {raised.srv.get()}, {nullptr, c.uav.get()}, w/2, h/2);
        if (made-sent == static_cast<long long>(slots.size())) collect();
        Slot& slot = slots[made++%slots.size()];
        gpu.context->CopyResource(slot.y.get(), y.t.get());
        gpu.context->CopyResource(slot.c.get(), c.t.get());
        if (marked) {
            const D3D11_BOX middle{12, 12, 0, 13, 13, 1};
            gpu.context->CopySubresourceRegion(slot.mark.get(), 0, 0, 0, 0, shown.t.get(), 0, &middle);
        }
        gpu.context->Flush();
    }
    while (sent < made) collect();
    fflush(stdout);
    return made ? 0 : 3;
}

int main(int argc, char** argv) try {
    std::map<std::string, std::string> given;
    for (int i = 1; i+1 < argc; i += 2) given[argv[i]] = argv[i+1];
    auto number = [&](const char* name, double usual) { return given.count(name) ? atof(given[name].c_str()) : usual; };
    auto list = [&](const char* name) {
        std::vector<double> v;
        for (const char* s = given[name].c_str(); *s;) {
            char* end;
            v.push_back(strtod(s, &end));
            if (end == s) break;
            s = *end ? end+1 : end;
        }
        return v;
    };
    const auto in = list("in"), out = list("out");
    if (const auto size = list("in"); !given["hdr"].empty() && size.size() == 2) {
        const UINT w = UINT(size[0]), h = UINT(size[1]);
        if (w%2 || h%2 || w < 64 || h < 64 || w > 4096 || h > 4096) return 2;
// Lamps reach nine tenths of the screen's peak at full strength.
        const double peak = std::clamp(number("peak", 1000), 300., 1000.), strength = std::clamp(number("strength", 100), 0., 100.);
        return brighten(w, h, given["hdr"] == "plain", float(number("white", 0)), float((peak*.9/203-1)*strength/100));
    }
    if (in.size() != 2 || out.size() != 2) {
        fprintf(stderr, "enhance in W,H out W,H [crop X,Y,W,H] [step N] [shutter N] [cuts A,B] [frames N] [sharpen 0..1] [lut FILE] [scaler rtx|clean]\n");
        return 2;
    }
    const UINT w = UINT(in[0]), h = UINT(in[1]), ow = UINT(out[0]), oh = UINT(out[1]);
    if (w%2 || h%2 || ow%2 || oh%2 || w < 64 || h < 64 || w > 4096 || h > 4096 || ow < 64 || oh < 64 || ow > 8192 || oh > 8192) return 2;
    auto crop = list("crop");
    if (crop.size() != 4) crop = {0, 0, double(w), double(h)};
    // One output frame covers this many source frames, and the shutter is
    // open for this many of them.
    const double step = number("step", 1), shutter = number("shutter", 0);
    const long long frames = static_cast<long long>(number("frames", 1e12));
    const auto cuts = list("cuts");
    // Pieces with their own pace and view: frames, step, view, and whether the
    // view glides over from the piece before. Then its kick, as in edit.rs,
    // and the output frames for which its first one stands still.
    struct Piece { double from, to, first, step; std::array<double, 4> view; bool glide; int kick; double still; };
    std::vector<Piece> pieces;
    const double glide = number("glide", 1);
    bool views = false;
    if (const auto v = list("pieces"); !v.empty()) {
        if (v.size()%9) return 2;
        double from = 0, first = 0;
        for (size_t i = 0; i < v.size(); i += 9) {
            Piece p{from, from+v[i], first, v[i+1], {v[i+2], v[i+3], v[i+4], v[i+5]}, v[i+6] != 0 && i > 0, int(v[i+7]), v[i+8]};
            if (!(v[i] >= 1) || !(p.step > 0.001 && p.step < 1000) || !(p.view[2] >= 16) || !(p.view[3] >= 16)) return 2;
            views = views || p.kick || (i > 0 && p.view != pieces.back().view);
            from = p.to; first += p.still+v[i]/p.step;
            pieces.push_back(p);
        }
        for (int i = 0; i < 4; i++) crop[i] = pieces[0].view[i];
    }
    const bool same = !views && crop[0] == 0 && crop[1] == 0 && crop[2] == w && crop[3] == h && ow == w && oh == h;

    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    setvbuf(stdin, nullptr, _IONBF, 0);
    setvbuf(stdout, nullptr, _IONBF, 0);
    Gpu gpu;
    auto& a = gpu.args;
    a = {{float(w), float(h)}, {float(ow), float(oh)}, {float(crop[0]), float(crop[1]), float(crop[2]), float(crop[3])}};
    a.sharpen = float(number("sharpen", 0));

    com_ptr<ID3D11ShaderResourceView> lut;
    if (!given["lut"].empty()) {
        // Raw floats, red fastest.
        FILE* file = nullptr;
        if (fopen_s(&file, given["lut"].c_str(), "rb") || !file) return 2;
        std::vector<float> v(65*65*65*3);
        const size_t got = fread(v.data(), sizeof(float), v.size(), file)/3;
        fclose(file);
        const UINT n = UINT(std::lround(std::cbrt(double(got))));
        if (n < 2 || size_t(n)*n*n != got) return 2;
        std::vector<float> rgba(got*4, 1.f);
        for (size_t i = 0; i < got; i++) std::copy_n(&v[i*3], 3, &rgba[i*4]);
        D3D11_TEXTURE3D_DESC d{n, n, n, 1, DXGI_FORMAT_R32G32B32A32_FLOAT, D3D11_USAGE_IMMUTABLE, D3D11_BIND_SHADER_RESOURCE};
        D3D11_SUBRESOURCE_DATA data{rgba.data(), n*16, n*n*16};
        com_ptr<ID3D11Texture3D> t;
        check_hresult(gpu.device->CreateTexture3D(&d, &data, t.put()));
        check_hresult(gpu.device->CreateShaderResourceView(t.get(), nullptr, lut.put()));
        a.lut = 1;
    }

    Tex inY = gpu.texture(w, h, DXGI_FORMAT_R8_UNORM), inC = gpu.texture(w/2, h/2, DXGI_FORMAT_R8G8_UNORM);
    Tex shown = gpu.texture(w, h, DXGI_FORMAT_R16G16B16A16_FLOAT);
    com_ptr<ID3D11Buffer> light;
    com_ptr<ID3D11ShaderResourceView> lightIn;
    com_ptr<ID3D11UnorderedAccessView> lightOut;
    {
        D3D11_BUFFER_DESC d{w*h*16, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS, 0,
                            D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, 16};
        check_hresult(gpu.device->CreateBuffer(&d, nullptr, light.put()));
        check_hresult(gpu.device->CreateShaderResourceView(light.get(), nullptr, lightIn.put()));
        check_hresult(gpu.device->CreateUnorderedAccessView(light.get(), nullptr, lightOut.put()));
    }
    Tex sized = gpu.texture(ow, oh, DXGI_FORMAT_R16G16B16A16_FLOAT), styled = gpu.texture(ow, oh, DXGI_FORMAT_R16G16B16A16_FLOAT);
    Tex outY = gpu.texture(ow, oh, DXGI_FORMAT_R8_UNORM), outC = gpu.texture(ow/2, oh/2, DXGI_FORMAT_R8G8_UNORM);
    std::unique_ptr<Scaler> scaler;
    const bool larger = crop[2]*1.05 < ow || crop[3]*1.05 < oh;
    // The driver's scaler only knows whole pixels, which would make a moving
    // view tremble.
    if (larger && !views && given["scaler"] != "clean") {
        try {
            scaler = std::make_unique<Scaler>(gpu, w, h, a.crop, ow, oh, given["scaler"] != "plain");
            if (!scaler->super && given["scaler"] != "plain") scaler.reset();
        } catch (const winrt::hresult_error&) { scaler.reset(); }
    }
    fprintf(stderr, "scaler=%s\n", same ? "none" : !scaler ? "clean" : scaler->super ? "rtx" : "plain");

    // Frames that the shutter can still reach.
    const bool moving = shutter > 0 || !pieces.empty() || std::abs(step-std::round(step)) > 1e-9;
    std::map<long long, Frame> kept;
    std::map<long long, Pair> pairs;
    std::vector<Frame> spare;
    std::vector<Pair> spares;
    Tex blocks[2][kLevels], before[2], rough[kLevels];
    auto flows = [&](int l) {
        const UINT bw = ((w>>(l+1))+3)/4, bh = ((h>>(l+1))+3)/4;
        return gpu.texture(bw, bh, DXGI_FORMAT_R16G16_FLOAT);
    };
    if (moving) for (int d = 0; d < 2; d++) {
        for (int l = 0; l < kLevels; l++) blocks[d][l] = flows(l);
        before[d] = flows(0);
    }
    if (moving) for (int l = 0; l < kLevels; l++) rough[l] = flows(l);
    auto cut = [&](long long i) { return std::find(cuts.begin(), cuts.end(), double(i+1)) != cuts.end(); };
    auto size = [&](float* to, const Tex& t) { to[0] = float(t.w); to[1] = float(t.h); };
    auto load = [&](const BYTE* data) {
        Frame f;
        if (!spare.empty()) { f = std::move(spare.back()); spare.pop_back(); }
        else {
            f.color = gpu.texture(w, h, DXGI_FORMAT_R16G16B16A16_FLOAT);
            if (moving) for (int l = 0; l < kLevels; l++)
                f.luma[l] = gpu.texture(std::max(1u, w>>(l+1)), std::max(1u, h>>(l+1)), DXGI_FORMAT_R16_FLOAT);
        }
        gpu.context->UpdateSubresource(inY.t.get(), 0, nullptr, data, w, 0);
        gpu.context->UpdateSubresource(inC.t.get(), 0, nullptr, data+size_t(w)*h, w, 0);
        gpu.run("Load", {inY.srv.get(), inC.srv.get()}, {f.color.uav.get()}, w, h);
        if (moving) for (int l = 0; l < kLevels; l++) {
            size(a.level, f.luma[l]);
            gpu.run(l ? "Shrink" : "Half", {l ? f.luma[l-1].srv.get() : f.color.srv.get()},
                    {nullptr, f.luma[l].uav.get()}, f.luma[l].w, f.luma[l].h);
        }
        return f;
    };
    // Movement from frame i to the next one, and back.
    auto connect = [&](long long i) -> Pair& {
        auto found = pairs.find(i);
        if (found != pairs.end()) return found->second;
        Pair p;
        if (!spares.empty()) { p = std::move(spares.back()); spares.pop_back(); }
        else {
            p.ahead = gpu.texture(w/2, h/2, DXGI_FORMAT_R16G16_FLOAT);
            p.behind = gpu.texture(w/2, h/2, DXGI_FORMAT_R16G16_FLOAT);
        }
        for (int d = 0; d < 2; d++) {
            const Frame &x = kept.at(i+d), &y = kept.at(i+1-d);
            for (int l = kLevels-1; l >= 0; l--) {
                const Tex& to = blocks[d][l];
                const Tex& coarse = blocks[d][std::min(l+1, kLevels-1)];
                a.depth = l;
                size(a.level, x.luma[l]);
                size(a.coarse, coarse);
                gpu.run("Match", {x.luma[l].srv.get(), y.luma[l].srv.get(), l+1 < kLevels ? coarse.srv.get() : nullptr,
                                  l ? nullptr : before[d].srv.get()}, {rough[l].uav.get()}, to.w, to.h);
                size(a.coarse, to);
                gpu.run("Settle", {rough[l].srv.get()}, {to.uav.get()}, to.w, to.h);
            }
            size(a.level, x.luma[0]);
            size(a.coarse, blocks[d][0]);
            const Tex& fine = d ? p.behind : p.ahead;
            gpu.run("Refine", {x.luma[0].srv.get(), y.luma[0].srv.get(), blocks[d][0].srv.get()}, {fine.uav.get()}, fine.w, fine.h);
            gpu.context->CopyResource(before[d].t.get(), blocks[d][0].t.get());
        }
        return pairs[i] = std::move(p);
    };

    const size_t inBytes = size_t(w)*h*3/2, outBytes = size_t(ow)*oh*3/2;
    Belt reading(6, inBytes), writing(4, outBytes);
    std::thread reader([&] {
        std::vector<BYTE> v;
        while (reading.take(reading.empty, v)) {
            if (fread(v.data(), 1, inBytes, stdin) != inBytes) break;
            reading.give(reading.full, std::move(v));
        }
        reading.end();
    });
    std::thread writer([&] {
        std::vector<BYTE> v;
        while (writing.take(writing.full, v)) {
            // The encoder has gone, so nothing here is needed any more.
            if (fwrite(v.data(), 1, outBytes, stdout) != outBytes) ExitProcess(4);
            writing.give(writing.empty, std::move(v));
        }
        fflush(stdout);
    });

    struct Slot { com_ptr<ID3D11Texture2D> y, c; };
    std::array<Slot, 3> slots;
    for (auto& s : slots) for (auto [t, src] : {std::pair{&s.y, &outY}, std::pair{&s.c, &outC}}) {
        D3D11_TEXTURE2D_DESC d;
        src->t->GetDesc(&d);
        d.Usage = D3D11_USAGE_STAGING; d.BindFlags = 0; d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        check_hresult(gpu.device->CreateTexture2D(&d, nullptr, t->put()));
    }
    long long made = 0, sent = 0;
    auto collect = [&] {
        Slot& s = slots[sent%slots.size()];
        std::vector<BYTE> v;
        writing.take(writing.empty, v);
        BYTE* to = v.data();
        for (auto [t, rows] : {std::pair{s.y.get(), oh}, std::pair{s.c.get(), oh/2}}) {
            D3D11_MAPPED_SUBRESOURCE m;
            check_hresult(gpu.context->Map(t, 0, D3D11_MAP_READ, 0, &m));
            for (UINT r = 0; r < rows; r++, to += ow) memcpy(to, static_cast<BYTE*>(m.pData)+size_t(r)*m.RowPitch, ow);
            gpu.context->Unmap(t, 0);
        }
        writing.give(writing.full, std::move(v));
        sent++;
    };
    auto finish = [&](ID3D11ShaderResourceView* picture) {
        if (!same) {
            if (scaler) {
                a.noise = 0;
                const float keep[2]{a.out[0], a.out[1]};
                a.out[0] = float(w); a.out[1] = float(h);
                gpu.run("Pack", {picture}, {scaler->y.get()}, w, h);
                gpu.run("PackColor", {picture}, {nullptr, scaler->c.get()}, w/2, h/2);
                a.out[0] = keep[0]; a.out[1] = keep[1];
                scaler->run();
                picture = scaler->output.srv.get();
            } else {
                gpu.run("Resize", {picture}, {sized.uav.get()}, ow, oh);
                picture = sized.srv.get();
            }
        }
        if (a.lut || a.sharpen > 0) {
            gpu.run("Style", {picture, lut.get()}, {styled.uav.get()}, ow, oh);
            picture = styled.srv.get();
        }
        a.noise = 1;
        gpu.run("Pack", {picture}, {outY.uav.get()}, ow, oh);
        gpu.run("PackColor", {picture}, {nullptr, outC.uav.get()}, ow/2, oh/2);
        if (made-sent == static_cast<long long>(slots.size())) collect();
        Slot& s = slots[made%slots.size()];
        gpu.context->CopyResource(s.y.get(), outY.t.get());
        gpu.context->CopyResource(s.c.get(), outC.t.get());
        gpu.context->Flush();
        made++;
    };

    long long have = 0;
    bool more = true;
    size_t piece = 0;
    while (made < frames) {
        double at = made*step, blur = shutter;
        if (!pieces.empty()) {
            while (piece+1 < pieces.size() && double(made) >= pieces[piece+1].first-1e-6) piece++;
            const Piece& p = pieces[piece];
            const double since = std::max(0., made-p.first);
            at = std::min(p.from+std::max(0., since-p.still)*p.step, p.to-1);
            // `shutter` is a part of each output frame here.
            blur = since < p.still ? 0 : shutter*p.step;
            if (views) {
                double t = p.glide ? std::clamp(since/glide, 0., 1.) : 1;
                t = t*t*(3-2*t);
                std::array<double, 4> view{};
                for (int i = 0; i < 4; i++) view[i] = t < 1 ? pieces[piece-1].view[i]*(1-t)+p.view[i]*t : p.view[i];
                if (p.kick) view = kicked(view, p.kick, since*0.35/glide);
                for (int i = 0; i < 4; i++) a.crop[i] = float(view[i]);
            }
        }
        const double open = at-blur/2, close = at+blur/2;
        const long long last = static_cast<long long>(std::ceil(close-1e-9));
        while (more && have <= last) {
            std::vector<BYTE> v;
            if (!reading.take(reading.full, v)) { more = false; break; }
            kept[have++] = load(v.data());
            reading.give(reading.empty, std::move(v));
        }
        if (!have || (!more && std::llround(at) >= have)) break;
        // Everything before the shutter opens is finished with.
        const long long oldest = std::min(static_cast<long long>(std::floor(open)), have-1);
        while (kept.begin()->first < oldest) { spare.push_back(std::move(kept.begin()->second)); kept.erase(kept.begin()); }
        while (!pairs.empty() && pairs.begin()->first < oldest) { spares.push_back(std::move(pairs.begin()->second)); pairs.erase(pairs.begin()); }
        const long long newest = have-1, home = std::clamp<long long>(std::llround(at), 0, newest);
        // Never look past a cut in the edit.
        long long from = home, to = home;
        while (from > std::floor(open) && from > kept.begin()->first && !cut(from-1)) from--;
        while (to < last && to < newest && !cut(to)) to++;
        if (from == to || (blur <= 0 && std::abs(at-home) < 1e-6)) {
            finish(kept.at(home).color.srv.get());
            continue;
        }
        const UINT dark[4]{};
        gpu.context->ClearUnorderedAccessViewUint(lightOut.get(), dark);
        const double lo = std::clamp(open, double(from), double(to)), hi = std::clamp(close, double(from), double(to));
        const int moments = blur > 0 ? std::clamp(int(std::ceil((hi-lo)*16)), 1, 96) : 1;
        // Spread the moments over the frames they fall between.
        const double each = (hi-lo)/moments;
        for (int i = 0; i < moments;) {
            const double t = lo+(i+.5)*each;
            const long long k = std::clamp<long long>(static_cast<long long>(std::floor(t)), from, to-1);
            int n = 1;
            while (i+n < moments && lo+(i+n+.5)*each < k+1) n++;
            a.first = float(lo+i*each-k);
            a.step = float(each);
            a.count = n;
            Pair& p = connect(k);
            gpu.run("Expose", {kept.at(k).color.srv.get(), kept.at(k+1).color.srv.get(), p.ahead.srv.get(), p.behind.srv.get()},
                    {lightOut.get()}, w, h);
            i += n;
        }
        gpu.run("Develop", {lightIn.get()}, {shown.uav.get()}, w, h);
        finish(shown.srv.get());
    }
    while (sent < made) collect();
    writing.end();
    writer.join();
    fprintf(stderr, "frames=%lld of %lld\n", made, have);
    // The reader may still wait for input that is not needed.
    fflush(stderr);
    ExitProcess(0);
} catch (const winrt::hresult_error& e) {
    fprintf(stderr, "failed %08x %ls\n", unsigned(e.code()), e.message().c_str());
    ExitProcess(5);
} catch (const std::exception& e) {
    fprintf(stderr, "failed %s\n", e.what());
    ExitProcess(5);
}
