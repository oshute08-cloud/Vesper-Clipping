#pragma once
#include <d3d11.h>
#include <wincodec.h>
#include <winrt/base.h>
#include <cstdio>
#include <filesystem>
#include <string>
#include <thread>
#include <vector>

// Saves one captured picture as PNG at the size of the game. The copy is read
// on a later frame, once the GPU is done, so the capture loop never waits.
class Shutter {
    winrt::handle request;
    std::filesystem::path folder;
    winrt::com_ptr<ID3D11Texture2D> copy;
    UINT width=0, height=0;
    std::thread writer;
    std::atomic<bool> writing{false};

    static void png(const std::filesystem::path& file, UINT w, UINT h, std::vector<BYTE>& bgr) {
        auto wic = winrt::create_instance<IWICImagingFactory>(CLSID_WICImagingFactory);
        winrt::com_ptr<IWICStream> stream;
        winrt::check_hresult(wic->CreateStream(stream.put()));
        winrt::check_hresult(stream->InitializeFromFilename(file.c_str(),GENERIC_WRITE));
        winrt::com_ptr<IWICBitmapEncoder> encoder;
        winrt::check_hresult(wic->CreateEncoder(GUID_ContainerFormatPng,nullptr,encoder.put()));
        winrt::check_hresult(encoder->Initialize(stream.get(),WICBitmapEncoderNoCache));
        winrt::com_ptr<IWICBitmapFrameEncode> frame;
        winrt::check_hresult(encoder->CreateNewFrame(frame.put(),nullptr));
        winrt::check_hresult(frame->Initialize(nullptr));
        winrt::check_hresult(frame->SetSize(w,h));
        auto format = GUID_WICPixelFormat24bppBGR;
        winrt::check_hresult(frame->SetPixelFormat(&format));
        if (format != GUID_WICPixelFormat24bppBGR) throw winrt::hresult_error(E_FAIL);
        winrt::check_hresult(frame->WritePixels(h,w*3,UINT(bgr.size()),bgr.data()));
        winrt::check_hresult(frame->Commit());
        winrt::check_hresult(encoder->Commit());
    }
    void save(std::vector<BYTE> pixels, UINT w, UINT h) noexcept {
        SetThreadPriority(GetCurrentThread(),THREAD_PRIORITY_BELOW_NORMAL);
        const bool com = SUCCEEDED(CoInitializeEx(nullptr,COINIT_MULTITHREADED));
        try {
            // Three bytes a pixel. The window's alpha means nothing here.
            const size_t count = size_t(w)*h;
            for (size_t i=0; i<count; ++i)
                for (int c=0; c<3; ++c) pixels[i*3+c]=pixels[i*4+c];
            pixels.resize(count*3);
            std::filesystem::create_directories(folder);
            SYSTEMTIME t;
            GetLocalTime(&t);
            wchar_t name[80];
            swprintf_s(name,L"Screenshot %04d-%02d-%02d %02d%02d%02d-%03d",t.wYear,t.wMonth,t.wDay,
                       t.wHour,t.wMinute,t.wSecond,t.wMilliseconds);
            const auto part = folder/(std::wstring(name)+L".partial"), done = folder/(std::wstring(name)+L".png");
            try {
                png(part,w,h,pixels);
                std::filesystem::rename(part,done);
            } catch (...) {
                std::error_code ignored;
                std::filesystem::remove(part,ignored);
                throw;
            }
            fprintf(stderr,"SHOT\n");
        } catch (...) {
            fprintf(stderr,"SHOT_FAILED\n");
        }
        if (com) CoUninitialize();
        writing=false;
    }
public:
    bool init(const std::wstring& prefix) {
        wchar_t root[32768];
        const DWORD n = GetEnvironmentVariableW(L"VESPER_CLIP_DIR",root,32768);
        if (!n || n>=32768) return false;
        folder = std::filesystem::path(root)/L"Screenshots";
        request.attach(CreateEventW(nullptr,FALSE,FALSE,(prefix+L"-shot").c_str()));
        return bool(request);
    }
    ~Shutter() { if (writer.joinable()) writer.join(); }
    void poll(ID3D11DeviceContext* context, ID3D11Texture2D* picture) noexcept {
        if (copy) {
            D3D11_MAPPED_SUBRESOURCE map{};
            const HRESULT hr = context->Map(copy.get(),0,D3D11_MAP_READ,D3D11_MAP_FLAG_DO_NOT_WAIT,&map);
            if (hr==DXGI_ERROR_WAS_STILL_DRAWING) return;
            bool taken = false;
            if (SUCCEEDED(hr)) {
                try {
                    std::vector<BYTE> pixels(size_t(width)*height*4);
                    for (UINT y=0; y<height; ++y)
                        memcpy(pixels.data()+size_t(y)*width*4,static_cast<BYTE*>(map.pData)+size_t(y)*map.RowPitch,size_t(width)*4);
                    if (writer.joinable()) writer.join();
                    writing=taken=true;
                    writer=std::thread(&Shutter::save,this,std::move(pixels),width,height);
                } catch (...) { writing=taken=false; }
                context->Unmap(copy.get(),0);
            }
            copy=nullptr;
            if (!taken) fprintf(stderr,"SHOT_FAILED\n");
            return;
        }
        // One at a time. A second press waits for the first picture.
        if (writing || WaitForSingleObject(request.get(),0)!=WAIT_OBJECT_0) return;
        D3D11_TEXTURE2D_DESC desc{};
        picture->GetDesc(&desc);
        winrt::com_ptr<ID3D11Device> device;
        context->GetDevice(device.put());
        width=desc.Width; height=desc.Height;
        desc.Usage=D3D11_USAGE_STAGING;
        desc.BindFlags=desc.MiscFlags=0;
        desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        if (desc.Format!=DXGI_FORMAT_B8G8R8A8_UNORM || desc.SampleDesc.Count!=1
            || FAILED(device->CreateTexture2D(&desc,nullptr,copy.put()))) {
            copy=nullptr;
            fprintf(stderr,"SHOT_FAILED\n");
            return;
        }
        context->CopyResource(copy.get(),picture);
    }
};
