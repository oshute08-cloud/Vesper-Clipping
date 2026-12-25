// A strip of light brighter than white, for hdr_check.py. Takes no focus.
#define NOMINMAX
#include <windows.h>
#include <unknwn.h>
#include <winrt/base.h>
#include "tone.h"
#include <d3d11_1.h>
#include <cstdio>
// With a height it is a window like a game's, and stays for a minute.
int main(int argc, char** argv) {
    const int tall=argc>1 ? atoi(argv[1]) : 0;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    const auto screen=hdrScreen(MonitorFromPoint({0,0},MONITOR_DEFAULTTOPRIMARY)).value_or(HdrScreen{});
    // Times white. The last two are a bright orange and a bright blue.
    const float light[8][3]={{.5f,.5f,.5f},{1,1,1},{1.5f,1.5f,1.5f},{2,2,2},{3,3,3},{4,4,4},{3,1.5f,.3f},{.3f,.6f,3}};
    constexpr int SIDE=110;
    const int high=tall ? tall : SIDE;
    HWND window=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOPMOST|(tall ? 0 : WS_EX_TOOLWINDOW),L"STATIC",L"Vesper HDR strip",WS_POPUP|WS_VISIBLE,
                                0,0,SIDE*8,high,nullptr,nullptr,nullptr,nullptr);
    winrt::com_ptr<ID3D11Device> device;
    winrt::com_ptr<ID3D11DeviceContext> context;
    winrt::check_hresult(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,nullptr,0,D3D11_SDK_VERSION,device.put(),nullptr,context.put()));
    winrt::com_ptr<IDXGIAdapter> adapter;
    winrt::com_ptr<IDXGIFactory2> factory;
    winrt::check_hresult(device.as<IDXGIDevice>()->GetAdapter(adapter.put()));
    winrt::check_hresult(adapter->GetParent(IID_PPV_ARGS(factory.put())));
    DXGI_SWAP_CHAIN_DESC1 d{SIDE*8,UINT(high),DXGI_FORMAT_R16G16B16A16_FLOAT,FALSE,{1,0},DXGI_USAGE_RENDER_TARGET_OUTPUT,2,
                            DXGI_SCALING_NONE,DXGI_SWAP_EFFECT_FLIP_DISCARD};
    winrt::com_ptr<IDXGISwapChain1> chain;
    winrt::check_hresult(factory->CreateSwapChainForHwnd(device.get(),window,&d,nullptr,nullptr,chain.put()));
    winrt::check_hresult(chain.as<IDXGISwapChain3>()->SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709));
    printf("%llu %.3f %.3f\n",reinterpret_cast<unsigned long long>(window),screen.white,screen.peak);
    fflush(stdout);
    const auto draw=context.as<ID3D11DeviceContext1>();
    for (const auto end=GetTickCount64()+(tall ? 60000 : 20000);GetTickCount64()<end;) {
        MSG m;
        while (PeekMessageW(&m,nullptr,0,0,PM_REMOVE)) DispatchMessageW(&m);
        winrt::com_ptr<ID3D11Texture2D> back;
        winrt::com_ptr<ID3D11RenderTargetView> view;
        winrt::check_hresult(chain->GetBuffer(0,IID_PPV_ARGS(back.put())));
        winrt::check_hresult(device->CreateRenderTargetView(back.get(),nullptr,view.put()));
        for (int i=0;i<8;++i) {
            const float c[4]={light[i][0]*screen.white,light[i][1]*screen.white,light[i][2]*screen.white,1};
            const D3D11_RECT area{i*SIDE,0,(i+1)*SIDE,high};
            draw->ClearView(view.get(),c,&area,1);
        }
        chain->Present(1,0);
    }
}
