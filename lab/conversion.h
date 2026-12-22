#pragma once
#include <d3d11_1.h>
#include <array>

// One owned input in the acquisition control. The paced path adds a lookahead slot.
// The same immediate context orders all accesses. No encoder or concurrent reader.
class Conversion {
    winrt::com_ptr<ID3D11VideoContext1> video;
    winrt::com_ptr<ID3D11DeviceContext> context;
    winrt::com_ptr<ID3D11VideoProcessor> processor;
    std::array<winrt::com_ptr<ID3D11Texture2D>, 2> input;
    winrt::com_ptr<ID3D11Texture2D> output;
    std::array<winrt::com_ptr<ID3D11VideoProcessorInputView>, 2> src;
    winrt::com_ptr<ID3D11VideoProcessorOutputView> dst;
    winrt::com_ptr<ID3D11Query> complete;
    D3D11_BOX box{};
    unsigned submitted = 0;
public:
    ID3D11Texture2D* convertedTexture() const { return output.get(); }
    Conversion(winrt::com_ptr<ID3D11Device> const& device, UINT width, UINT height, bool paced) {
        using winrt::check_hresult;
        auto vd = device.as<ID3D11VideoDevice>();
        device->GetImmediateContext(context.put());
        video = context.as<ID3D11VideoContext1>();
        D3D11_VIDEO_PROCESSOR_CONTENT_DESC desc{};
        desc.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
        desc.InputFrameRate = desc.OutputFrameRate = {120, 1};
        // Replicate a final odd column in owned RGB storage. The transform
        // uses the original visible crop, never the capture pool padding.
        desc.InputWidth = width + (width & 1);
        desc.InputHeight = height;
        desc.OutputWidth = 1920;
        desc.OutputHeight = 1080;
        desc.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
        winrt::com_ptr<ID3D11VideoProcessorEnumerator> formats;
        check_hresult(vd->CreateVideoProcessorEnumerator(&desc, formats.put()));
        const auto rgb = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
        const auto yuv = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
        BOOL supported = FALSE;
        check_hresult(formats.as<ID3D11VideoProcessorEnumerator1>()->CheckVideoProcessorFormatConversion(
            DXGI_FORMAT_B8G8R8A8_UNORM, rgb, DXGI_FORMAT_NV12, yuv, &supported));
        if (!supported) throw std::runtime_error("No BGRA to NV12 Rec.709 conversion");
        check_hresult(vd->CreateVideoProcessor(formats.get(), 0, processor.put()));
        D3D11_TEXTURE2D_DESC texture{};
        texture.Width = desc.InputWidth;
        texture.Height = height;
        texture.MipLevels = texture.ArraySize = texture.SampleDesc.Count = 1;
        texture.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        texture.Usage = D3D11_USAGE_DEFAULT;
        texture.BindFlags = D3D11_BIND_RENDER_TARGET;
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC in{};
        in.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
        for (int i = 0; i < (paced ? 2 : 1); ++i) {
            check_hresult(device->CreateTexture2D(&texture, nullptr, input[i].put()));
            check_hresult(vd->CreateVideoProcessorInputView(input[i].get(), formats.get(), &in, src[i].put()));
        }
        texture.Width = 1920;
        texture.Height = 1080;
        texture.Format = DXGI_FORMAT_NV12;
        check_hresult(device->CreateTexture2D(&texture, nullptr, output.put()));
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC out{};
        out.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
        check_hresult(vd->CreateVideoProcessorOutputView(output.get(), formats.get(), &out, dst.put()));
        box = {0, 0, 0, width, height, 1};
        RECT source{0, 0, LONG(width), LONG(height)}, target{0, 0, 1920, 1080};
        auto* p = processor.get();
        video->VideoProcessorSetStreamFrameFormat(p, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        video->VideoProcessorSetStreamAutoProcessingMode(p, 0, FALSE);
        video->VideoProcessorSetStreamSourceRect(p, 0, TRUE, &source);
        video->VideoProcessorSetStreamDestRect(p, 0, TRUE, &target);
        video->VideoProcessorSetOutputTargetRect(p, TRUE, &target);
        video->VideoProcessorSetStreamColorSpace1(p, 0, rgb);
        video->VideoProcessorSetOutputColorSpace1(p, yuv);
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
            actual.Format != DXGI_FORMAT_B8G8R8A8_UNORM || actual.SampleDesc.Count != 1)
            throw std::runtime_error("Unexpected WGC texture");
        context->CopySubresourceRegion(input.at(index).get(), 0, 0, 0, 0, surface.get(), 0, &box);
        if (box.right & 1) {
            auto edge = box;
            edge.left = box.right - 1;
            context->CopySubresourceRegion(input.at(index).get(), 0, box.right, 0, 0, surface.get(), 0, &edge);
        }
    }

    void submit(unsigned index) {
        D3D11_VIDEO_PROCESSOR_STREAM stream{};
        stream.Enable = TRUE;
        stream.pInputSurface = src.at(index).get();
        winrt::check_hresult(video->VideoProcessorBlt(processor.get(), dst.get(), submitted, 1, &stream));
        ++submitted;
    }

    unsigned finish() {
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
