#pragma once
#include "preview_link.h"
#include <d3d11_1.h>

// Only the capture owner touches this device. Skip a busy consumer instead
// of waiting for it. A dead UI loses its lease even if it never unsubscribes.
class PreviewSender {
    PreviewMap map;
    winrt::com_ptr<ID3D11Device1> device;
    winrt::com_ptr<ID3D11Texture2D> image;
    winrt::com_ptr<IDXGIKeyedMutex> mutex;
    LONG64 current{}, next{}, freq{};
    D3D11_BOX box{};
    void detach() noexcept {
        mutex=nullptr;
        image=nullptr;
        current=0;
    }
    bool attach(LONG64 token) {
        detach();
        auto name=map.texture(token);
        if (FAILED(device->OpenSharedResourceByName(name.c_str(),DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,
            __uuidof(ID3D11Texture2D), image.put_void()))) return false;
        D3D11_TEXTURE2D_DESC d{};
        image->GetDesc(&d);
        if (d.Width!=box.right-box.left || d.Height!=box.bottom-box.top ||
            d.Format!=DXGI_FORMAT_B8G8R8A8_UNORM || d.SampleDesc.Count!=1 ||
            d.ArraySize!=1 || d.MipLevels!=1) return false;
        mutex=image.as<IDXGIKeyedMutex>();
        current=token;
        return true;
    }
public:
    bool init(const std::wstring& prefix,ID3D11Device* gpu, LONG w,LONG h, RECT crop) noexcept {
        try {
            if (!map.connect(prefix+L"-"+std::to_wstring(GetCurrentProcessId()),true) ||
                FAILED(gpu->QueryInterface(IID_PPV_ARGS(device.put())))) return false;
            LARGE_INTEGER f;
            QueryPerformanceFrequency(&f);
            freq=f.QuadPart;
            box={UINT(crop.left),UINT(crop.top),0,UINT(crop.right),UINT(crop.bottom),1};
            map.link->width=w;
            map.link->height=h;
            return true;
        } catch (...) { return false; }
    }
    // The viewer notices the new shape and reopens with a matching texture.
    void reshape(LONG w,LONG h,RECT crop,bool desktop) noexcept {
        const auto link=map.link;
        if (link->width==w && link->height==h && link->desktop==LONG(desktop)) return;
        detach();
        box={UINT(crop.left),UINT(crop.top),0,UINT(crop.right),UINT(crop.bottom),1};
        link->width=w;
        link->height=h;
        link->desktop=desktop;
        next=0;
    }
    void send(ID3D11DeviceContext* ctx, ID3D11Texture2D* source) noexcept {
        const auto link=map.link;
        const auto token=InterlockedCompareExchange64(&link->token,0,0);
        if (!token) {
            if (current) detach();
            return;
        }
        LARGE_INTEGER t;
        QueryPerformanceCounter(&t);
        if (t.QuadPart<next) return;
        const auto rate=link->rate;
        const auto period=freq/(rate==60 ? 60 : rate==15 ? 15 : 30);
        next=(t.QuadPart-next>period/2 ? t.QuadPart : next)+period;
        if (GetTickCount64()-InterlockedCompareExchange64(&link->heartbeat,0,0)>650) {
            detach();
            return;
        }
        try {
            if (current!=token && !attach(token)) {
                detach();
                next=t.QuadPart+freq/2;
                return;
            }
            const auto hr=mutex->AcquireSync(0,0);
            if (hr==WAIT_TIMEOUT) return;
            if (hr!=S_OK) { detach(); next=t.QuadPart+freq/2; return; }
            ctx->CopySubresourceRegion(image.get(),0,0,0,0,source,0,&box);
            if (FAILED(mutex->ReleaseSync(1))) { detach(); next=t.QuadPart+freq/2; }
        } catch (...) {
            detach();
            next=t.QuadPart+freq/2;
        }
    }
};
