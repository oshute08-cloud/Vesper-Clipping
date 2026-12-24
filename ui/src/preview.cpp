#define NOMINMAX
#include "../../lab/preview_link.h"
#include <d3d11_1.h>
#include <wrl/client.h>
#include <memory>
using Microsoft::WRL::ComPtr;
#include "live_surface.h"

extern "C" int vesper_preview_covered(HWND, HWND);

// The child owns its timer on the window thread. No GUI-wide redraw is needed
// for each video frame. No D3D work runs on a background UI thread.
struct Viewer {
    PreviewMap map;
    std::unique_ptr<LiveSurface> live;
    HWND owner{}, source{}, window{};
    LONG64 token{};
    LONG width{}, height{}, desktop{};
    HANDLE shared{};
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> ctx;
    ComPtr<ID3D11Texture2D> image;
    ComPtr<IDXGIKeyedMutex> mutex;
    ComPtr<IDXGISwapChain1> chain;
    ULONGLONG last{}, check{};
    RECT placed{};
    int rate{};
    bool hidden{}, shown{}, failed{};
    ~Viewer() {
        if (token) InterlockedCompareExchange64(&map.link->token,0,token);
        if (window) {
            KillTimer(window,1);
            SetWindowLongPtrW(window,GWLP_USERDATA,0);
        }
        live.reset();
        chain.Reset();
        if (window) DestroyWindow(window);
        if (shared) CloseHandle(shared);
    }
    static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
        auto* self=reinterpret_cast<Viewer*>(GetWindowLongPtrW(hwnd,GWLP_USERDATA));
        if (msg==WM_NCHITTEST) return HTTRANSPARENT;
        if (msg==WM_ERASEBKGND) return 1;
        if (msg==WM_TIMER && self) {
            if (!self->tick()) {
                self->failed=true;
                InterlockedCompareExchange64(&self->map.link->token,0,self->token);
                KillTimer(hwnd,1);
                ShowWindow(hwnd,SW_HIDE);
            }
            return 0;
        }
        if (msg==WM_NCDESTROY && self) { self->window=nullptr; self->failed=true; }
        return DefWindowProcW(hwnd,msg,wp,lp);
    }
    bool start(UINT w,UINT h) {
        if (!w || !h || w>16384 || h>16384) return false;
        WNDCLASSW wc{};
        wc.lpfnWndProc=proc;
        wc.hInstance=GetModuleHandleW(nullptr);
        wc.lpszClassName=L"VesperCaptureSurface";
        if (!RegisterClassW(&wc) && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS) return false;
        window=CreateWindowExW(WS_EX_NOACTIVATE,wc.lpszClassName,nullptr,WS_CHILD|WS_DISABLED,
            0,0,1,1,owner,nullptr,wc.hInstance,nullptr);
        if (!window || FAILED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,&device,nullptr,&ctx))) return false;
        ComPtr<IDXGIDevice> dx;
        ComPtr<IDXGIAdapter> adapter;
        ComPtr<IDXGIFactory2> factory;
        if (FAILED(device.As(&dx)) || FAILED(dx->GetAdapter(&adapter)) ||
            FAILED(adapter->GetParent(IID_PPV_ARGS(&factory)))) return false;
        dx->SetGPUThreadPriority(-1);
        DXGI_SWAP_CHAIN_DESC1 sc{};
        sc.Width=live?1920:w; sc.Height=live?1080:h; sc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
        sc.SampleDesc.Count=1;
        sc.BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT;
        sc.BufferCount=2;
        sc.Scaling=DXGI_SCALING_STRETCH;
        sc.SwapEffect=DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
        if (FAILED(factory->CreateSwapChainForHwnd(device.Get(),window,&sc,nullptr,nullptr,&chain))) return false;
        factory->MakeWindowAssociation(owner,DXGI_MWA_NO_ALT_ENTER);
        D3D11_TEXTURE2D_DESC d{};
        d.Width=w; d.Height=h; d.Format=sc.Format;
        d.ArraySize=d.MipLevels=d.SampleDesc.Count=1;
        d.BindFlags=D3D11_BIND_SHADER_RESOURCE|D3D11_BIND_RENDER_TARGET;
        d.MiscFlags=D3D11_RESOURCE_MISC_SHARED_NTHANDLE|D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
        ComPtr<IDXGIResource1> resource;
        if (FAILED(device->CreateTexture2D(&d,nullptr,&image)) || FAILED(image.As(&mutex)) ||
            FAILED(image.As(&resource))) return false;
        if (live && !live->init(device.Get(),chain.Get(),image.Get())) return false;
        LARGE_INTEGER stamp;
        QueryPerformanceCounter(&stamp);
        token=stamp.QuadPart;
        if (FAILED(resource->CreateSharedHandle(nullptr,DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,
            map.texture(token).c_str(),&shared))) return false;
        SetWindowLongPtrW(window,GWLP_USERDATA,reinterpret_cast<LONG_PTR>(this));
        last=GetTickCount64();
        InterlockedExchange64(&map.link->heartbeat,last);
        InterlockedExchange64(&map.link->token,token);
        return true;
    }
    bool tick() {
        const auto now=GetTickCount64();
        if (now>=check) {
            check=now+150;
            hidden=IsIconic(owner) || !IsWindowVisible(owner) || vesper_preview_covered(owner,source);
            if (hidden) {
                InterlockedCompareExchange64(&map.link->token,0,token);
            } else {
                InterlockedExchange64(&map.link->heartbeat,now);
                InterlockedCompareExchange64(&map.link->token,token,0);
            }
        }
        if (hidden) { last=now; return true; }
        if (now-last>1800) return false;
        const HRESULT hr=mutex->AcquireSync(1,0);
        if (hr==WAIT_TIMEOUT) return true;
        if (hr!=S_OK) return false;
        ComPtr<ID3D11Texture2D> buffer;
        const auto got=live?S_OK:chain->GetBuffer(0,IID_PPV_ARGS(&buffer));
        if (live) live->draw(ctx.Get());
        else if (SUCCEEDED(got)) ctx->CopyResource(buffer.Get(),image.Get());
        if (FAILED(mutex->ReleaseSync(0)) || FAILED(got)) return false;
        auto result=chain->Present(0,DXGI_PRESENT_DO_NOT_WAIT);
        if (result==DXGI_ERROR_WAS_STILL_DRAWING) return true;
        if (FAILED(result)) return false;
        last=now;
        if (!shown) { shown=true; ShowWindow(window,SW_SHOWNOACTIVATE); }
        return true;
    }
};

extern "C" Viewer* vesper_view_open(HWND owner,HWND source,const wchar_t* prefix,LONG* width,LONG* height,LONG* desktop) noexcept try {
    auto v=std::make_unique<Viewer>();
    if (!v->map.connect(prefix,false)) return nullptr;
    *width=v->map.link->width;
    *height=v->map.link->height;
    if (*width<1 || *height<1 || *width>16384 || *height>16384) return nullptr;
    *desktop=v->map.link->desktop;
    v->width=*width; v->height=*height; v->desktop=*desktop;
    v->owner=owner;
    v->source=source;
    return v.release();
} catch (...) { return nullptr; }

extern "C" int vesper_view_place(Viewer* v,UINT w,UINT h,int x,int y,int width,int height,int rate) noexcept try {
    if (width<=0 || height<=0) return 0;
    // Capture moved between the game and the desktop. Ask for a new viewer.
    const auto link=v->map.link;
    if (link->width!=v->width || link->height!=v->height || link->desktop!=v->desktop) return -1;
    if (v->failed) return 0;
    if (!v->window && !v->start(w,h)) return 0;
    if (v->rate!=rate) {
        if (!SetTimer(v->window,1,rate==15?32:15,nullptr)) return 0;
        InterlockedExchange(&v->map.link->rate,rate);
        v->rate=rate;
    }
    const RECT bounds{x,y,x+width,y+height};
    if (EqualRect(&bounds,&v->placed)) return 1;
    v->placed=bounds;
    return SetWindowPos(v->window,HWND_TOP,x,y,width,height,SWP_NOACTIVATE) ? 1 : 0;
} catch (...) { return 0; }

extern "C" void vesper_view_close(Viewer* v) { delete v; }

extern "C" int vesper_live_place(Viewer* v,UINT w,UINT h,int x,int y,int width,int height,
    int mode,const float* rect,const BYTE* data,UINT cw,UINT ch,UINT64 generation,int mirror,int rate) noexcept try {
    if (!v->live) v->live=std::make_unique<LiveSurface>();
    if (const int placed=vesper_view_place(v,w,h,x,y,width,height,rate); placed!=1) return placed;
    return v->live->update(v->device.Get(),v->ctx.Get(),mode,rect,data,cw,ch,generation,mirror!=0);
} catch (...) { return 0; }
