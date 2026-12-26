#pragma once
#include <d3d11_1.h>
#include <array>
#include "transform.h"
#include "shutter.h"
#include "preview_sender.h"
#include "clip_image.h"
#include "tone.h"

// One owned input in the acquisition control. The paced path adds a lookahead slot.
// Encoder outputs are independent. The caller must reclaim a slot before reuse.
class Conversion {
    winrt::com_ptr<ID3D11VideoContext1> video;
    winrt::com_ptr<ID3D11DeviceContext> context;
    winrt::com_ptr<ID3D11VideoProcessor> processor;
    std::array<winrt::com_ptr<ID3D11Texture2D>, 3> input;
    std::array<winrt::com_ptr<ID3D11Texture2D>, 8> output;
    std::array<winrt::com_ptr<ID3D11VideoProcessorInputView>, 3> src;
    std::array<winrt::com_ptr<ID3D11VideoProcessorOutputView>, 8> dst;
    winrt::com_ptr<ID3D11Query> complete;
    D3D11_BOX box{};
    unsigned submitted = 0;
    std::unique_ptr<FusedScale> scale;
    std::unique_ptr<GpuTimes> timings;
    bool rgbOutput = false;
    PreviewSender* preview{};
    Shutter* shutter=nullptr;
    PreviewSender* live{}; PreviewSender* air{};
    std::unique_ptr<ClipImage> image;
    // Only for a source on an HDR screen.
    std::unique_ptr<ToneMap> tone;
    RECT crop{};
public:
    // Point both viewers at this source once its first frame is encoded.
    void present(bool desktop) {
        const LONG w=box.right, h=box.bottom;
        if (preview) preview->reshape(w,h,crop,desktop);
        if (live) live->reshape(w,h,{0,0,w,h},desktop);
        if (air) air->reshape(w,h,{0,0,w,h},desktop);
    }
    void subscribeLive(PreviewSender& sender) { live=&sender; }
    void subscribeAir(PreviewSender& sender) { air=&sender; }
    void subscribe(PreviewSender& sender) { preview=&sender; }
    void attach(Shutter& camera) { shutter=&camera; }
    bool rgbInputToEncoder() const { return rgbOutput; }
    void report() const { if (timings) timings->report(context.get()); }
    ID3D11Texture2D* convertedTexture(unsigned slot = 0) const { return output.at(slot).get(); }
#ifdef VESPER_OFFLINE_CHART
    void uploadChart(const void* pixels, UINT pitch) {
        context->UpdateSubresource(input[0].get(), 0, nullptr, pixels, pitch, 0);
    }
#endif
    Conversion(winrt::com_ptr<ID3D11Device> const& device, UINT width, UINT height, bool paced,
               unsigned slots = 1, unsigned mode = 0, unsigned timedSeconds = 0, bool buffered = false,
               unsigned hz = 120, std::array<int,4> layout = {0,100,50,50},
               const std::filesystem::path& logo = {}, const Conversion* shared = nullptr,
               bool adaptive = false, std::optional<HdrScreen> hdr = {}, Canvas canvas = {}) {
        const Framing frame(width,height,layout[0],layout[1],layout[2],layout[3],canvas);
        crop = frame.source;
        using winrt::check_hresult;
        auto vd = device.as<ID3D11VideoDevice>();
        device->GetImmediateContext(context.put());
        rgbOutput = mode == 1;
        if (mode == 8 || mode == 16) {
            if (!adaptive && ((width|height)&1)) throw std::runtime_error("Compute probe needs even dimensions");
            scale = std::make_unique<FusedScale>(device.get(),mode,frame,width+(width&1),height,canvas);
        }
        if (timedSeconds) timings = std::make_unique<GpuTimes>(device.get(),timedSeconds);
        video = context.as<ID3D11VideoContext1>();
        D3D11_VIDEO_PROCESSOR_CONTENT_DESC desc{};
        desc.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
        desc.InputFrameRate = desc.OutputFrameRate = {hz, 1};
        // Replicate a final odd column in owned RGB storage. The transform
        // uses the original visible crop, never the capture pool padding.
        desc.InputWidth = width + (width & 1);
        desc.InputHeight = height;
        desc.OutputWidth = canvas.w;
        desc.OutputHeight = canvas.h;
        desc.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
        winrt::com_ptr<ID3D11VideoProcessorEnumerator> formats;
        check_hresult(vd->CreateVideoProcessorEnumerator(&desc, formats.put()));
        const auto rgb = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
        const auto outColor = rgbOutput ? rgb : DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
        const auto outFormat = rgbOutput ? DXGI_FORMAT_B8G8R8A8_UNORM : DXGI_FORMAT_NV12;
        BOOL supported = FALSE;
        check_hresult(formats.as<ID3D11VideoProcessorEnumerator1>()->CheckVideoProcessorFormatConversion(
            DXGI_FORMAT_B8G8R8A8_UNORM, rgb, outFormat, outColor, &supported));
        if (!supported && !scale) throw std::runtime_error("Unsupported Rec.709 conversion");
        check_hresult(vd->CreateVideoProcessor(formats.get(), 0, processor.put()));
        D3D11_TEXTURE2D_DESC texture{};
        texture.Width = desc.InputWidth;
        texture.Height = height;
        texture.MipLevels = texture.ArraySize = texture.SampleDesc.Count = 1;
        texture.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        texture.Usage = D3D11_USAGE_DEFAULT;
        texture.BindFlags = scale ? D3D11_BIND_SHADER_RESOURCE : D3D11_BIND_RENDER_TARGET;
        if (!logo.empty()) {
            image=std::make_unique<ClipImage>(device.get(),frame,logo);
            texture.BindFlags|=D3D11_BIND_RENDER_TARGET;
        }
        if (hdr) {
            tone=std::make_unique<ToneMap>(device.get(),*hdr,width,height);
            texture.BindFlags|=D3D11_BIND_RENDER_TARGET;
        }
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC in{};
        in.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
        for (int i = 0; i < (buffered ? 3 : paced ? 2 : 1); ++i) {
            check_hresult(device->CreateTexture2D(&texture, nullptr, input[i].put()));
            if (image) image->bind(device.get(),i,input[i].get());
            if (tone) tone->bind(device.get(),i,input[i].get());
            if (scale) scale->input(device.get(),i,input[i].get());
            else check_hresult(vd->CreateVideoProcessorInputView(input[i].get(), formats.get(), &in, src[i].put()));
        }
        texture.Width = canvas.w;
        texture.Height = canvas.h;
        texture.Format = outFormat;
        if (scale) texture.BindFlags = D3D11_BIND_UNORDERED_ACCESS;
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC out{};
        out.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
        for (unsigned i=0; i<slots; ++i) {
            // Every source of one session writes to the textures the encoder registered.
            if (shared) output.at(i) = shared->output.at(i);
            else check_hresult(device->CreateTexture2D(&texture, nullptr, output.at(i).put()));
            if (scale) scale->output(device.get(),i,output[i].get());
            else check_hresult(vd->CreateVideoProcessorOutputView(output[i].get(), formats.get(), &out, dst[i].put()));
        }
        box = {0, 0, 0, width, height, 1};
        RECT target{0,0,canvas.w,canvas.h};
        auto* p = processor.get();
        video->VideoProcessorSetStreamFrameFormat(p, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        video->VideoProcessorSetStreamAutoProcessingMode(p, 0, FALSE);
        video->VideoProcessorSetStreamSourceRect(p, 0, TRUE, &frame.source);
        video->VideoProcessorSetStreamDestRect(p, 0, TRUE, &frame.target);
        if (!frame.identity) {
            D3D11_VIDEO_COLOR black{};
            black.RGBA.A=1.f;
            video->VideoProcessorSetOutputBackgroundColor(p,FALSE,&black);
        }
        video->VideoProcessorSetOutputTargetRect(p, TRUE, &target);
        video->VideoProcessorSetStreamColorSpace1(p, 0, rgb);
        video->VideoProcessorSetOutputColorSpace1(p, outColor);
        D3D11_QUERY_DESC query{D3D11_QUERY_EVENT, 0};
        check_hresult(device->CreateQuery(&query, complete.put()));
    }

    void copy(cap::Direct3D11CaptureFrame const& frame, unsigned index) {
        auto access = frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
        winrt::com_ptr<ID3D11Texture2D> surface;
        winrt::check_hresult(access->GetInterface(__uuidof(ID3D11Texture2D), surface.put_void()));
        D3D11_TEXTURE2D_DESC actual{};
        surface->GetDesc(&actual);
        if (actual.Width < box.right || actual.Height < box.bottom ||
            actual.Format != (tone ? DXGI_FORMAT_R16G16B16A16_FLOAT : DXGI_FORMAT_B8G8R8A8_UNORM) ||
            actual.SampleDesc.Count != 1)
            throw std::runtime_error("Unexpected WGC texture");
        if (tone) {
            tone->draw(context.get(),surface.get(),index,box.right+(box.right&1),box.bottom);
            if (image) image->copied(index);
            return;
        }
        context->CopySubresourceRegion(input.at(index).get(), 0, 0, 0, 0, surface.get(), 0, &box);
        if (image) image->copied(index);
        if (box.right & 1) {
            auto edge = box;
            edge.left = box.right - 1;
            context->CopySubresourceRegion(input.at(index).get(), 0, box.right, 0, 0, surface.get(), 0, &edge);
        }
    }

    void submit(unsigned index, unsigned slot = 0) {
        const bool sample = timings && submitted%16 == 0;
        if (sample) timings->start(context.get());
        if (image) {
            // The clip logo mutates this retained input. Never send a repeat
            // to the independent Live scene once the logo has been drawn.
            if (live && image->pristine(index)) live->send(context.get(),input[index].get());
            if (air && image->pristine(index)) air->send(context.get(),input[index].get());
            image->draw(context.get(),index);
        }
        if (scale) scale->run(context.get(),index,slot);
        else {
            D3D11_VIDEO_PROCESSOR_STREAM stream{};
            stream.Enable = TRUE;
            stream.pInputSurface = src.at(index).get();
            winrt::check_hresult(video->VideoProcessorBlt(processor.get(), dst.at(slot).get(), submitted, 1, &stream));
        }
        if (sample) timings->end(context.get());
        ++submitted;
    }

    void publishPreview(unsigned index) noexcept {
        if (live && !image) live->send(context.get(),input[index].get());
        if (air && !image) air->send(context.get(),input[index].get());
        if (preview) preview->send(context.get(),input[index].get());
        if (shutter) shutter->poll(context.get(),input[index].get());
    }

    unsigned finish() {
        if (timings) timings->finish(context.get());
        context->End(complete.get());
        context->Flush();
        const auto expires = GetTickCount64() + 2000;
        for (;;) {
            BOOL done = FALSE;
            const HRESULT hr = context->GetData(complete.get(), &done, sizeof(done), 0);
            winrt::check_hresult(hr);
            if (hr == S_OK && done) return submitted;
            if (GetTickCount64() >= expires) throw std::runtime_error("GPU completion timeout");
            Sleep(1);
        }
    }
};
